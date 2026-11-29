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

/// Returns true when `ty` is one of the 5 standard script/key-locked Bitcoin address types
/// (`P2PKH`, `P2SH`, `P2WPKH`, `P2WSH`, `P2TR`), rejecting anyone-can-spend BIP-431 `P2A`
/// and unassigned/non-standard witness programs (`None`).
pub fn is_allowed_payout_address_type(ty: Option<bitcoin::AddressType>) -> bool {
    matches!(
        ty,
        Some(
            bitcoin::AddressType::P2pkh
                | bitcoin::AddressType::P2sh
                | bitcoin::AddressType::P2wpkh
                | bitcoin::AddressType::P2wsh
                | bitcoin::AddressType::P2tr
        )
    )
}

/// Parses an address, checks it is for `network`, and enforces standard non-anyone-can-spend types.
pub fn parse_address(s: &str, network: &str) -> Result<Address> {
    let addr = Address::from_str(s.trim())
        .map_err(|e| anyhow!("invalid address {s}: {e}"))?
        .require_network(btc_network(network)?)
        .map_err(|_| anyhow!("address {s} is not for {network}"))?;
    if !is_allowed_payout_address_type(addr.address_type()) {
        bail!("unsupported_address_type: address {s} must be P2PKH, P2SH, P2WPKH, P2WSH, or P2TR");
    }
    Ok(addr)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{NewContract, UnsignedContract};
    use crate::keys::{encode_hex, pubkey_of};
    use crate::spend::{self, Plan};
    use bitcoin::{Network, WitnessProgram, WitnessVersion};

    #[test]
    fn rejects_bip431_p2a_witness_v2_and_non32_v1_in_parse_start_and_validate() {
        assert!(parse_address("tb1pfeesnyr2tx", "bitcoin_signet").is_err());
        let p2a_addr = Address::from_script(
            &ScriptBuf::new_witness_program(&WitnessProgram::p2a()),
            Network::Signet,
        )
        .unwrap();
        assert_eq!(p2a_addr.address_type(), Some(bitcoin::AddressType::P2a));
        let p2a = p2a_addr.to_string();
        assert!(p2a.starts_with("tb1pfees"), "{p2a}");

        let wp_v2 = WitnessProgram::new(WitnessVersion::V2, &[0x11; 32]).unwrap();
        let addr_v2 =
            Address::from_script(&ScriptBuf::new_witness_program(&wp_v2), Network::Signet).unwrap();
        assert!(addr_v2.to_string().starts_with("tb1z"), "{addr_v2}");

        let wp_v1_20 = WitnessProgram::new(WitnessVersion::V1, &[0x22; 20]).unwrap();
        let addr_v1_20 =
            Address::from_script(&ScriptBuf::new_witness_program(&wp_v1_20), Network::Signet)
                .unwrap();
        assert!(addr_v1_20.to_string().starts_with("tb1p"), "{addr_v1_20}");

        for bad_str in [p2a.clone(), addr_v2.to_string(), addr_v1_20.to_string()] {
            let err = parse_address(&bad_str, "bitcoin_signet")
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("unsupported_address_type"),
                "expected unsupported_address_type for {bad_str}, got {err}"
            );
        }

        // Standard Signet P2TR, P2WPKH, P2WSH, P2SH, P2PKH remain accepted.
        let s1 = [0x31u8; 32];
        let s2 = [0x32u8; 32];
        let s3 = [0x33u8; 32];
        let valid_p2tr = address(&s2, "bitcoin_signet").unwrap();
        assert_eq!(
            parse_address(&valid_p2tr.to_string(), "bitcoin_signet").unwrap(),
            valid_p2tr
        );

        let uc = UnsignedContract::new(NewContract {
            file_hash: "aa".repeat(32),
            clients: vec![pubkey_of(&s1).unwrap(), pubkey_of(&s2).unwrap()],
            arbitrators: vec![pubkey_of(&s3).unwrap()],
            quorum: 1,
            network: "bitcoin_signet".into(),
        })
        .unwrap();
        let utxos = [Utxo {
            txid: "bb".repeat(32),
            vout: 0,
            value: 50_000,
        }];

        // `spend::start` rejects P2A, witness v2, and non-32-byte v1 even if constructed directly as `Address`.
        for bad_addr in [p2a_addr.clone(), addr_v2.clone(), addr_v1_20.clone()] {
            let err = spend::start(
                &uc,
                &s1,
                &utxos,
                &Plan {
                    pay: vec![(bad_addr.clone(), 10_000)],
                    rest_to: Some(valid_p2tr.clone()),
                    fee_rate: 2.0,
                    lock_time: None,
                    max_fee_percent: 10.0,
                },
            )
            .unwrap_err()
            .to_string();
            assert!(err.contains("unsupported_address_type"), "{err}");

            let err_rest = spend::start(
                &uc,
                &s1,
                &utxos,
                &Plan {
                    pay: vec![],
                    rest_to: Some(bad_addr),
                    fee_rate: 2.0,
                    lock_time: None,
                    max_fee_percent: 10.0,
                },
            )
            .unwrap_err()
            .to_string();
            assert!(err_rest.contains("unsupported_address_type"), "{err_rest}");
        }

        // `spend::validate` rejects raw `psbtsMetadata` mutated on the wire to pay P2A / v2 / non-32-byte v1.
        let valid_metas = spend::start(
            &uc,
            &s1,
            &utxos,
            &Plan {
                pay: vec![],
                rest_to: Some(valid_p2tr),
                fee_rate: 2.0,
                lock_time: None,
                max_fee_percent: 10.0,
            },
        )
        .unwrap();
        for bad_spk in [
            p2a_addr.script_pubkey(),
            addr_v2.script_pubkey(),
            addr_v1_20.script_pubkey(),
        ] {
            let mut tampered = valid_metas.clone();
            for m in &mut tampered {
                let mut psbt = spend::parse_psbt(&m.psbt_hex).unwrap();
                psbt.unsigned_tx.output[0].script_pubkey = bad_spk.clone();
                psbt.inputs[0].tap_script_sigs.clear();
                m.psbt_hex = encode_hex(&psbt.serialize());
            }
            let err = spend::validate(&uc, &tampered).unwrap_err().to_string();
            assert!(err.contains("unsupported_address_type"), "{err}");
        }
    }
}
