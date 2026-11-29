//! Collateral multisig, built with the same `pls-bitcoin-lib` the web app uses.

use anyhow::{anyhow, bail, Result};
use bitcoin::secp256k1::PublicKey;
use bitcoin::Network as BtcNetwork;
use indexmap::IndexSet;
use pls_bitcoin_lib::{Multisig, MultisigData};

use crate::keys::xonly;

/// Hardcoded internal key from pls-bjp (`internalPubkey`).
///
/// It is meant to be a point with no known private key, so the key path can
/// never be used. It must stay identical, or addresses stop matching the web app.
pub const INTERNAL_PUBKEY: &str =
    "0250929b74c1a04954b78b4b6035e97a5e078a5a0f28ec96d547bfee9ace803ac0";

/// Network names as they appear in contract JSON.
///
/// `bitcoin_signet` and `bitcoin_regtest` exist only in this CLI, for practice
/// and local tests. The web app knows `bitcoin` and `bitcoin_testnet`.
pub const NETWORKS: [&str; 4] = [
    "bitcoin",
    "bitcoin_testnet",
    "bitcoin_signet",
    "bitcoin_regtest",
];

pub fn btc_network(name: &str) -> Result<BtcNetwork> {
    match name {
        "bitcoin" => Ok(BtcNetwork::Bitcoin),
        "bitcoin_testnet" => Ok(BtcNetwork::Testnet),
        "bitcoin_signet" => Ok(BtcNetwork::Signet),
        "bitcoin_regtest" => Ok(BtcNetwork::Regtest),
        "liquid" | "liquid_testnet" => {
            bail!("Liquid collateral is not supported yet; use bitcoin, bitcoin_testnet, or bitcoin_signet")
        }
        other => bail!("unknown network {other}; use one of {NETWORKS:?}"),
    }
}

/// Builds the multisig for a contract.
pub fn build(
    clients: &[String],
    arbitrators: &[String],
    quorum: u32,
    network: &str,
) -> Result<Multisig> {
    let parts: IndexSet<_> = clients.iter().map(|k| xonly(k)).collect::<Result<_>>()?;
    let arbs: IndexSet<_> = arbitrators
        .iter()
        .map(|k| xonly(k))
        .collect::<Result<_>>()?;
    if parts.len() != clients.len() || arbs.len() != arbitrators.len() {
        bail!("the same public key appears twice");
    }
    let internal_pubkey: PublicKey = INTERNAL_PUBKEY.parse()?;
    Multisig::new(MultisigData {
        parts,
        arbitrators: arbs,
        quorum: quorum as usize,
        internal_pubkey,
        network: btc_network(network)?,
    })
    .map_err(|e| anyhow!("invalid multisig: {e}"))
}

/// The collateral address for a contract.
pub fn address(
    clients: &[String],
    arbitrators: &[String],
    quorum: u32,
    network: &str,
) -> Result<String> {
    Ok(build(clients, arbitrators, quorum, network)?
        .address()
        .to_string())
}
