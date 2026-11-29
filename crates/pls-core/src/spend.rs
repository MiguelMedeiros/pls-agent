//! Spending the collateral, as the web app's multisig/start and
//! multisig/continue pages do.
//!
//! The collateral is a Taproot address whose leaves are the ways to spend it:
//! both clients together, or one client plus a quorum of arbitrators. Whoever
//! starts builds one PSBT per leaf that contains their key, signs each, and
//! publishes the set. Each next signer keeps only the PSBTs that contain their
//! key and signs them. When one PSBT is left and every key in its leaf has
//! signed, the transaction is final.
//!
//! Before signing, always show the user `summarize()`: where the money goes
//! and the fee. A signature cannot be taken back.

use std::collections::BTreeSet;
use std::str::FromStr;

use anyhow::{anyhow, bail, Context, Result};
use bitcoin::absolute::LockTime;
use bitcoin::hashes::Hash;
use bitcoin::key::{Keypair, Secp256k1};
use bitcoin::psbt::Psbt;
use bitcoin::secp256k1::{Message, SecretKey, XOnlyPublicKey};
use bitcoin::sighash::{Prevouts, SighashCache, TapSighashType};
use bitcoin::taproot::TapLeafHash;
use bitcoin::{Address, Amount, OutPoint, Transaction, TxOut, Txid, Witness};
use pls_bitcoin_lib::{Multisig, SpendingData, Utxo as LibUtxo};
use serde::{Deserialize, Serialize};

use crate::contract::UnsignedContract;
use crate::keys::encode_hex;
use crate::multisig::{self, btc_network};
use crate::wallet::Utxo;

/// One PSBT and the keys of its leaf ('02' + x-only hex, as the web app writes).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PsbtMetadata {
    #[serde(rename = "psbtHex")]
    pub psbt_hex: String,
    pub pubkeys: Vec<String>,
}

/// Content of a kind 26980 event. Sent in clear text, like the web app does.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpendRequestPayload {
    #[serde(rename = "psbtsMetadata")]
    pub psbts_metadata: Vec<PsbtMetadata>,
}

/// Where the money goes.
pub struct Plan {
    /// Fixed payments.
    pub pay: Vec<(Address, u64)>,
    /// Gets what is left after payments and the fee.
    pub rest_to: Option<Address>,
    /// sat/vB, used only with `rest_to`.
    pub fee_rate: f64,
    pub lock_time: Option<LockTime>,
    /// The spend is refused when the fee is a larger share of the collateral than this.
    pub max_fee_percent: f64,
}

/// A fee above this share of the collateral usually means money left without an output.
pub const DEFAULT_MAX_FEE_PERCENT: f64 = 10.0;

/// Standard Bitcoin relay dust floor enforced across all spend outputs.
pub const DUST_FLOOR_SATS: u64 = 546;

/// Rejects any output below 546 sats or below its scriptPubKey's minimal non-dust threshold.
pub fn check_output_dust(spk: &bitcoin::ScriptBuf, sats: u64) -> Result<()> {
    let min_sats = DUST_FLOOR_SATS.max(spk.minimal_non_dust().to_sat());
    if sats < min_sats {
        bail!("dust_amount: output of {sats} sats is below the {min_sats}-sat dust minimum");
    }
    Ok(())
}

/// Rejects non-standard / anyone-can-spend output scripts (such as BIP-431 `P2A` or unknown witness versions)
/// and enforces the dust floor.
fn check_output_script(
    spk: &bitcoin::ScriptBuf,
    network: bitcoin::Network,
    sats: u64,
) -> Result<()> {
    let addr = Address::from_script(spk, network).map_err(|e| {
        anyhow!("unsupported_address_type: output script is not a standard address: {e}")
    })?;
    if !crate::wallet::is_allowed_payout_address_type(addr.address_type()) {
        bail!(
            "unsupported_address_type: output address {addr} must be P2PKH, P2SH, P2WPKH, P2WSH, or P2TR"
        );
    }
    check_output_dust(spk, sats)
}

/// What a set of PSBTs does, for the user to read before signing.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub inputs_sats: u64,
    pub outputs: Vec<OutputView>,
    pub fee_sats: u64,
    pub lock_time: u32,
    pub paths: Vec<PathView>,
    /// The transaction, once every key of the last path has signed.
    pub complete: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputView {
    pub address: String,
    pub sats: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PathView {
    /// x-only hex.
    pub keys: Vec<String>,
    pub signed_by: Vec<String>,
}

fn contract_multisig(c: &UnsignedContract) -> Result<Multisig> {
    let col = &c.collateral;
    let m = multisig::build(
        &col.pubkeys.clients,
        &col.pubkeys.arbitrators,
        col.arbitrators_quorum,
        &col.network,
    )?;
    if m.address().to_string() != col.multisig_address {
        bail!("contract multisig address does not match its keys");
    }
    Ok(m)
}

fn xonly_of(secret: &[u8; 32]) -> Result<(Keypair, XOnlyPublicKey)> {
    let secp = Secp256k1::new();
    let kp = Keypair::from_secret_key(&secp, &SecretKey::from_slice(secret)?);
    let x = kp.x_only_public_key().0;
    Ok((kp, x))
}

fn meta_keys(meta: &PsbtMetadata) -> Result<Vec<XOnlyPublicKey>> {
    meta.pubkeys
        .iter()
        .map(|k| {
            let hex = k.strip_prefix("02").filter(|h| h.len() == 64).unwrap_or(k);
            XOnlyPublicKey::from_str(hex).map_err(|e| anyhow!("bad key {k}: {e}"))
        })
        .collect()
}

fn to_meta(psbt: &Psbt, keys: &[XOnlyPublicKey]) -> PsbtMetadata {
    PsbtMetadata {
        psbt_hex: encode_hex(&psbt.serialize()),
        pubkeys: keys.iter().map(|k| format!("02{k}")).collect(),
    }
}

pub fn parse_psbt(hex: &str) -> Result<Psbt> {
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("zz"), 16))
        .collect::<Result<Vec<u8>, _>>()
        .map_err(|_| anyhow!("PSBT is not hex"))?;
    Psbt::deserialize(&bytes).context("invalid PSBT")
}

/// Estimated vsize of a spend through `psbt`'s leaf, from its real script and control block.
fn estimate_vsize(psbt: &Psbt, outputs: &[TxOut]) -> f64 {
    let mut weight = (4 + 4 + 1 + 1) as f64 * 4.0 + 2.0; // version, locktime, counts, segwit marker
    for out in outputs {
        weight += (8 + 1 + out.script_pubkey.len()) as f64 * 4.0;
    }
    for input in &psbt.inputs {
        weight += 41.0 * 4.0;
        let (cb, (script, _)) = input
            .tap_scripts
            .iter()
            .next()
            .expect("PSBT from pls-bitcoin-lib has a leaf");
        let n_keys = script
            .instructions()
            .filter(
                |i| matches!(i, Ok(bitcoin::script::Instruction::PushBytes(b)) if b.len() == 32),
            )
            .count();
        weight += 1.0 + n_keys as f64 * 65.0 + (script.len() + 3) as f64 + (cb.size() + 1) as f64;
    }
    weight / 4.0
}

fn lib_utxos(utxos: &[Utxo]) -> Result<Vec<LibUtxo>> {
    utxos
        .iter()
        .map(|u| {
            Ok(LibUtxo {
                outpoint: OutPoint {
                    txid: Txid::from_str(&u.txid)?,
                    vout: u.vout,
                },
                value: Amount::from_sat(u.value),
            })
        })
        .collect()
}

/// Starts a spend: one signed PSBT per leaf that contains the signer's key.
pub fn start(
    contract: &UnsignedContract,
    secret: &[u8; 32],
    utxos: &[Utxo],
    plan: &Plan,
) -> Result<Vec<PsbtMetadata>> {
    if utxos.is_empty() {
        bail!("the collateral address has no coins");
    }
    let m = contract_multisig(contract)?;
    let (_, me) = xonly_of(secret)?;
    let leaves: Vec<_> = m
        .scripts()
        .into_iter()
        .filter(|s| s.combination.contains(&me))
        .collect();
    if leaves.is_empty() {
        bail!("your key is not in this contract's multisig");
    }
    if !(plan.max_fee_percent > 0.0 && plan.max_fee_percent <= 100.0) {
        bail!("--max-fee-percent must be above 0 and at most 100");
    }
    let net = btc_network(&contract.collateral.network)?;
    let total: u64 = utxos.iter().map(|u| u.value).sum();
    let fixed: u64 = plan.pay.iter().map(|(_, v)| v).sum();

    let mut outs: Vec<TxOut> = Vec::with_capacity(plan.pay.len() + 1);
    for (a, v) in &plan.pay {
        let spk = a.script_pubkey();
        check_output_script(&spk, net, *v)?;
        outs.push(TxOut {
            value: Amount::from_sat(*v),
            script_pubkey: spk,
        });
    }

    if let Some(rest) = &plan.rest_to {
        let rest_spk = rest.script_pubkey();
        // Size with the largest leaf, so every PSBT carries the same outputs.
        let mut probe = outs.clone();
        probe.push(TxOut {
            value: Amount::from_sat(0),
            script_pubkey: rest_spk.clone(),
        });
        let mut vsize: f64 = 0.0;
        for leaf in &leaves {
            let p = m.start_tx_spending(SpendingData {
                redeem_script: leaf.leaf.clone(),
                utxos: lib_utxos(utxos)?,
                outs: probe.clone(),
                lock_time: plan.lock_time,
            })?;
            vsize = vsize.max(estimate_vsize(&p, &probe));
        }
        let fee = (vsize * plan.fee_rate).ceil() as u64;
        let left = total.checked_sub(fixed + fee).ok_or_else(|| {
            anyhow!("collateral {total} sats does not cover payments {fixed} plus fee {fee}")
        })?;
        check_output_script(&rest_spk, net, left)?;
        outs.push(TxOut {
            value: Amount::from_sat(left),
            script_pubkey: rest_spk,
        });
    } else if fixed > total {
        bail!("payments {fixed} sats exceed the collateral {total} sats");
    }
    if outs.is_empty() {
        bail!("say where the money goes (--pay or --rest-to)");
    }

    let mut metas = Vec::new();
    let mut max_vsize: f64 = 0.0;
    for leaf in leaves {
        let mut psbt = m.start_tx_spending(SpendingData {
            redeem_script: leaf.leaf.clone(),
            utxos: lib_utxos(utxos)?,
            outs: outs.clone(),
            lock_time: plan.lock_time,
        })?;
        max_vsize = max_vsize.max(estimate_vsize(&psbt, &outs));
        sign_psbt(&mut psbt, secret)?;
        metas.push(to_meta(&psbt, &leaf.combination));
    }
    check_fee(
        &summarize(contract, &metas)?,
        max_vsize.ceil() as u64,
        plan.max_fee_percent,
    )?;
    Ok(metas)
}

/// Refuses a fee below 1 sat/vB (which nodes reject on broadcast) or above
/// `max_percent` of the collateral (which usually means a forgotten output).
fn check_fee(s: &Summary, min_fee_sats: u64, max_percent: f64) -> Result<()> {
    if !(max_percent > 0.0 && max_percent <= 100.0) {
        bail!("--max-fee-percent must be above 0 and at most 100");
    }
    if s.fee_sats < min_fee_sats {
        let short = min_fee_sats - s.fee_sats;
        bail!(
            "fee would be {} sats, below the minimum network relay fee (~{} sats at 1 sat/vB), so Bitcoin nodes would reject the transaction. Use --rest-to <ADDRESS> to deduct the fee automatically, or leave at least {} more sats unassigned in --pay",
            s.fee_sats,
            min_fee_sats,
            short
        );
    }
    let percent = s.fee_sats as f64 * 100.0 / s.inputs_sats.max(1) as f64;
    if percent > max_percent {
        bail!(
            "fee would be {} sats ({:.1}% of the collateral), above the {}% limit. Check --pay and --rest-to: money not assigned to an output goes to miners. If the fee is right, raise --max-fee-percent",
            s.fee_sats,
            percent,
            max_percent
        );
    }
    Ok(())
}

/// Adds the signer's tapscript signature to every input.
fn sign_psbt(psbt: &mut Psbt, secret: &[u8; 32]) -> Result<()> {
    let secp = Secp256k1::new();
    let (kp, me) = xonly_of(secret)?;
    let prevouts: Vec<TxOut> = psbt
        .inputs
        .iter()
        .map(|i| {
            i.witness_utxo
                .clone()
                .ok_or_else(|| anyhow!("PSBT input without witness_utxo"))
        })
        .collect::<Result<_>>()?;
    let mut sigs = Vec::new();
    {
        let mut cache = SighashCache::new(&psbt.unsigned_tx);
        for (i, input) in psbt.inputs.iter().enumerate() {
            let (_, (script, ver)) = input
                .tap_scripts
                .iter()
                .next()
                .ok_or_else(|| anyhow!("PSBT input without a leaf"))?;
            let leaf = TapLeafHash::from_script(script, *ver);
            let hash = cache.taproot_script_spend_signature_hash(
                i,
                &Prevouts::All(&prevouts),
                leaf,
                TapSighashType::Default,
            )?;
            let sig =
                secp.sign_schnorr_no_aux_rand(&Message::from_digest(hash.to_byte_array()), &kp);
            sigs.push((leaf, sig));
        }
    }
    for (input, (leaf, sig)) in psbt.inputs.iter_mut().zip(sigs) {
        input.tap_script_sigs.insert(
            (me, leaf),
            bitcoin::taproot::Signature {
                signature: sig,
                sighash_type: TapSighashType::Default,
            },
        );
    }
    Ok(())
}

/// Checks that PSBTs really spend this contract's collateral through its own
/// leaves, all to the same outputs. Returns them parsed.
pub fn validate(
    contract: &UnsignedContract,
    metas: &[PsbtMetadata],
) -> Result<Vec<(Psbt, Vec<XOnlyPublicKey>)>> {
    if metas.is_empty() {
        bail!("no PSBTs");
    }
    let m = contract_multisig(contract)?;
    let collateral_spk = m.address().script_pubkey();
    let leaves = m.scripts();
    let secp = Secp256k1::verification_only();
    let mut out = Vec::new();
    for meta in metas {
        let psbt = parse_psbt(&meta.psbt_hex)?;
        let keys = meta_keys(meta)?;
        let mut prevouts = Vec::with_capacity(psbt.inputs.len());
        for input in &psbt.inputs {
            let wu = input
                .witness_utxo
                .as_ref()
                .ok_or_else(|| anyhow!("input without witness_utxo"))?;
            if wu.script_pubkey != collateral_spk {
                bail!("a PSBT spends coins that are not this contract's collateral");
            }
            if input.tap_scripts.len() != 1 {
                bail!("a PSBT input does not name exactly one leaf");
            }
            let (_, (script, _)) = input.tap_scripts.iter().next().unwrap();
            let leaf = leaves
                .iter()
                .find(|l| &l.leaf == script)
                .ok_or_else(|| anyhow!("a PSBT uses a script that is not in this contract"))?;
            if leaf.combination != keys {
                bail!("a PSBT's listed keys do not match its script");
            }
            prevouts.push(wu.clone());
        }
        if psbt.inputs.is_empty() {
            bail!("PSBT has no inputs");
        }
        let mut cache = SighashCache::new(&psbt.unsigned_tx);
        for (i, input) in psbt.inputs.iter().enumerate() {
            let (_, (script, ver)) = input.tap_scripts.iter().next().unwrap();
            let leaf = TapLeafHash::from_script(script, *ver);
            let sighash = cache.taproot_script_spend_signature_hash(
                i,
                &Prevouts::All(&prevouts),
                leaf,
                TapSighashType::Default,
            )?;
            let msg = Message::from_digest(sighash.to_byte_array());
            for ((sig_key, sig_leaf), tap_sig) in &input.tap_script_sigs {
                if *sig_leaf != leaf || !keys.contains(sig_key) {
                    bail!("a PSBT carries a signature for a key or leaf outside its path");
                }
                if tap_sig.sighash_type != TapSighashType::Default {
                    bail!("only TapSighashType::Default (0x00) is permitted in PSBT signatures");
                }
                secp.verify_schnorr(&tap_sig.signature, &msg, sig_key)
                    .map_err(|_| anyhow!("invalid tapscript signature from {sig_key}"))?;
            }
        }
        out.push((psbt, keys));
    }
    let net = btc_network(&contract.collateral.network)?;
    let first = &out[0].0.unsigned_tx;
    if first.output.is_empty() {
        bail!("PSBT has no outputs");
    }
    for tx_out in &first.output {
        check_output_script(&tx_out.script_pubkey, net, tx_out.value.to_sat())?;
    }
    for (p, _) in &out {
        let t = &p.unsigned_tx;
        if t.output != first.output || t.lock_time != first.lock_time {
            bail!("the PSBTs pay different outputs. This is a bug or an attack: do not sign");
        }
        let ins: BTreeSet<_> = t.input.iter().map(|i| i.previous_output).collect();
        let first_ins: BTreeSet<_> = first.input.iter().map(|i| i.previous_output).collect();
        if ins != first_ins {
            bail!("the PSBTs spend different coins. Do not sign");
        }
    }
    Ok(out)
}

/// What the PSBTs do, for the user to read.
pub fn summarize(contract: &UnsignedContract, metas: &[PsbtMetadata]) -> Result<Summary> {
    let parsed = validate(contract, metas)?;
    let network = btc_network(&contract.collateral.network)?;
    let tx = &parsed[0].0.unsigned_tx;
    let inputs_sats: u64 = parsed[0]
        .0
        .inputs
        .iter()
        .map(|i| i.witness_utxo.as_ref().unwrap().value.to_sat())
        .sum();
    let outputs: Vec<OutputView> = tx
        .output
        .iter()
        .map(|o| OutputView {
            address: Address::from_script(&o.script_pubkey, network)
                .map(|a| a.to_string())
                .unwrap_or_else(|_| o.script_pubkey.to_hex_string()),
            sats: o.value.to_sat(),
        })
        .collect();
    let out_total: u64 = outputs.iter().map(|o| o.sats).sum();
    let paths: Vec<PathView> = parsed
        .iter()
        .map(|(p, keys)| PathView {
            keys: keys.iter().map(|k| k.to_string()).collect(),
            signed_by: keys
                .iter()
                .filter(|k| {
                    p.inputs
                        .iter()
                        .all(|i| i.tap_script_sigs.keys().any(|(x, _)| x == *k))
                })
                .map(|k| k.to_string())
                .collect(),
        })
        .collect();
    let complete = paths.len() == 1 && paths[0].signed_by.len() == paths[0].keys.len();
    Ok(Summary {
        inputs_sats,
        fee_sats: inputs_sats.saturating_sub(out_total),
        outputs,
        lock_time: tx.lock_time.to_consensus_u32(),
        paths,
        complete,
    })
}

/// Signs the PSBTs that include the signer's key and drops the others.
pub fn continue_sign(
    contract: &UnsignedContract,
    secret: &[u8; 32],
    metas: &[PsbtMetadata],
    max_fee_percent: f64,
) -> Result<Vec<PsbtMetadata>> {
    let (_, me) = xonly_of(secret)?;
    let parsed = validate(contract, metas)?;
    let mut out = Vec::new();
    let mut max_vsize: f64 = 0.0;
    for (mut psbt, keys) in parsed {
        if !keys.contains(&me) {
            continue;
        }
        max_vsize = max_vsize.max(estimate_vsize(&psbt, &psbt.unsigned_tx.output));
        sign_psbt(&mut psbt, secret)?;
        out.push(to_meta(&psbt, &keys));
    }
    if out.is_empty() {
        bail!("none of these PSBTs need your signature");
    }
    check_fee(
        &summarize(contract, &out)?,
        max_vsize.ceil() as u64,
        max_fee_percent,
    )?;
    Ok(out)
}

/// Builds the final transaction when one path is left and fully signed.
pub fn finalize(contract: &UnsignedContract, metas: &[PsbtMetadata]) -> Result<Transaction> {
    let parsed = validate(contract, metas)?;
    if parsed.len() != 1 {
        bail!(
            "{} spending paths are still open; more signatures are needed",
            parsed.len()
        );
    }
    let (psbt, keys) = parsed.into_iter().next().unwrap();
    let mut tx = psbt.unsigned_tx.clone();
    for (txin, input) in tx.input.iter_mut().zip(&psbt.inputs) {
        let (cb, (script, ver)) = input.tap_scripts.iter().next().unwrap();
        let leaf = TapLeafHash::from_script(script, *ver);
        let mut w = Witness::new();
        // The script checks keys in order, so the first key's signature is on top.
        for k in keys.iter().rev() {
            let sig = input
                .tap_script_sigs
                .get(&(*k, leaf))
                .ok_or_else(|| anyhow!("missing signature from {k}"))?;
            w.push(sig.to_vec());
        }
        w.push(script.as_bytes());
        w.push(cb.serialize());
        txin.witness = w;
    }
    // Self-check every signature before handing the transaction out.
    let secp = Secp256k1::verification_only();
    let prevouts: Vec<TxOut> = psbt
        .inputs
        .iter()
        .map(|i| i.witness_utxo.clone().unwrap())
        .collect();
    let mut cache = SighashCache::new(&psbt.unsigned_tx);
    for (i, input) in psbt.inputs.iter().enumerate() {
        let (_, (script, ver)) = input.tap_scripts.iter().next().unwrap();
        let leaf = TapLeafHash::from_script(script, *ver);
        let hash = cache.taproot_script_spend_signature_hash(
            i,
            &Prevouts::All(&prevouts),
            leaf,
            TapSighashType::Default,
        )?;
        for k in &keys {
            let sig = &input.tap_script_sigs[&(*k, leaf)];
            secp.verify_schnorr(
                &sig.signature,
                &Message::from_digest(hash.to_byte_array()),
                k,
            )
            .map_err(|_| anyhow!("invalid signature from {k}"))?;
        }
    }
    Ok(tx)
}

/// SHA-256 of the contract file's bytes: the `h` tag of spend requests.
pub fn contract_file_tag(bytes: &[u8]) -> String {
    encode_hex(&crate::hash::hash_bytes(bytes))
}
