//! A minimal single-key wallet, so a person (or agent) can receive coins and
//! fund a contract's collateral without another app.
//!
//! The address is a key-path-only Taproot address (BIP-86 style, no script
//! tree) of the person's PLS key, the same key as their Nostr identity.

use std::str::FromStr;

use anyhow::{anyhow, bail, Result};
use bitcoin::key::{Keypair, Secp256k1, TapTweak};
use bitcoin::secp256k1::{Message, SecretKey};
use bitcoin::sighash::{Prevouts, SighashCache, TapSighashType};
use bitcoin::transaction::Version;
use bitcoin::{
    absolute::LockTime, Address, Amount, OutPoint, ScriptBuf, Sequence, Transaction, TxIn, TxOut,
    Txid, Witness,
};

use crate::multisig::btc_network;

/// An unspent output, as Esplora reports it.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct Utxo {
    pub txid: String,
    pub vout: u32,
    pub value: u64,
}

/// The person's own receive address.
pub fn address(secret: &[u8; 32], network: &str) -> Result<Address> {
    let secp = Secp256k1::new();
    let kp = Keypair::from_secret_key(&secp, &SecretKey::from_slice(secret)?);
    Ok(Address::p2tr(
        &secp,
        kp.x_only_public_key().0,
        None,
        btc_network(network)?,
    ))
}

/// Parses an address and checks it is for `network`.
pub fn parse_address(s: &str, network: &str) -> Result<Address> {
    Address::from_str(s.trim())
        .map_err(|e| anyhow!("invalid address {s}: {e}"))?
        .require_network(btc_network(network)?)
        .map_err(|_| anyhow!("address {s} is not for {network}"))
}

/// How much to send.
pub enum SendAmount {
    Sats(u64),
    /// Everything, minus the fee.
    All,
}

/// A signed transaction ready to broadcast.
pub struct Signed {
    pub tx: Transaction,
    pub fee: u64,
    pub sent: u64,
    pub change: u64,
}

const DUST: u64 = 330;

/// Builds and signs a key-path spend from the person's own address.
pub fn send(
    secret: &[u8; 32],
    network: &str,
    utxos: &[Utxo],
    to: &Address,
    amount: SendAmount,
    fee_rate: f64,
) -> Result<Signed> {
    if utxos.is_empty() {
        bail!("this wallet has no coins");
    }
    let secp = Secp256k1::new();
    let kp = Keypair::from_secret_key(&secp, &SecretKey::from_slice(secret)?);
    let mine = address(secret, network)?;
    let total: u64 = utxos.iter().map(|u| u.value).sum();

    // vsize: 10.5 overhead, 57.5 per key-path input, 43 per P2TR output.
    let vsize = |outputs: usize| 10.5 + 57.5 * utxos.len() as f64 + 43.0 * outputs as f64;
    let fee_for = |outputs: usize| (vsize(outputs) * fee_rate).ceil() as u64;

    let (sent, change, fee) = match amount {
        SendAmount::All => {
            let fee = fee_for(1);
            let sent = total
                .checked_sub(fee)
                .filter(|v| *v >= DUST)
                .ok_or_else(|| anyhow!("balance {total} sats does not cover the fee {fee}"))?;
            (sent, 0, fee)
        }
        SendAmount::Sats(sats) => {
            if sats < DUST {
                bail!("amount below dust ({DUST} sats)");
            }
            let fee2 = fee_for(2);
            match total.checked_sub(sats + fee2) {
                Some(change) if change >= DUST => (sats, change, fee2),
                _ => {
                    let fee1 = fee_for(1);
                    let rest = total.checked_sub(sats + fee1).ok_or_else(|| {
                        anyhow!("balance {total} sats is not enough for {sats} plus fee {fee1}")
                    })?;
                    // Leftover below dust goes to the fee.
                    (sats, 0, fee1 + rest)
                }
            }
        }
    };

    let mut outputs = vec![TxOut {
        value: Amount::from_sat(sent),
        script_pubkey: to.script_pubkey(),
    }];
    if change > 0 {
        outputs.push(TxOut {
            value: Amount::from_sat(change),
            script_pubkey: mine.script_pubkey(),
        });
    }
    let inputs = utxos
        .iter()
        .map(|u| {
            Ok(TxIn {
                previous_output: OutPoint {
                    txid: Txid::from_str(&u.txid)?,
                    vout: u.vout,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
                witness: Witness::new(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut tx = Transaction {
        version: Version::TWO,
        lock_time: LockTime::ZERO,
        input: inputs,
        output: outputs,
    };

    let prevouts: Vec<TxOut> = utxos
        .iter()
        .map(|u| TxOut {
            value: Amount::from_sat(u.value),
            script_pubkey: mine.script_pubkey(),
        })
        .collect();
    let tweaked = kp.tap_tweak(&secp, None).to_keypair();
    let mut sigs = Vec::new();
    {
        let mut cache = SighashCache::new(&tx);
        for i in 0..utxos.len() {
            let hash = cache.taproot_key_spend_signature_hash(
                i,
                &Prevouts::All(&prevouts),
                TapSighashType::Default,
            )?;
            let msg = Message::from_digest(hash.to_raw_hash().to_byte_array());
            sigs.push(secp.sign_schnorr_no_aux_rand(&msg, &tweaked));
        }
    }
    for (input, sig) in tx.input.iter_mut().zip(sigs) {
        input.witness = Witness::from_slice(&[sig.as_ref().to_vec()]);
    }
    Ok(Signed {
        tx,
        fee,
        sent,
        change,
    })
}

use bitcoin::hashes::Hash as _;
