//! Writes test data for `compat/check.mjs`, which checks it with the web app's
//! own JavaScript libraries. See compat/README.md.
//!
//! Usage: cargo run -p pls-core --example compat_vectors -- contract.json out-dir

use std::collections::BTreeMap;

use pls_core::contract::Contract;
use pls_core::keys::tweak_contract_pubkey;
use pls_core::protocol::build_request;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let contract = Contract::from_json(&std::fs::read_to_string(&args[1])?)?;
    let dir = std::path::Path::new(&args[2]);

    let mut tweaks = BTreeMap::new();
    for party in contract.body.signers() {
        tweaks.insert(
            party.clone(),
            tweak_contract_pubkey(&contract.body.document.file_hash, &party)?,
        );
    }
    std::fs::write(
        dir.join("tweaks.json"),
        serde_json::to_string_pretty(&tweaks)?,
    )?;

    let event = build_request(&contract.body)?;
    std::fs::write(
        dir.join("request.json"),
        serde_json::to_string_pretty(&event)?,
    )?;
    println!(
        "digest {}",
        pls_core::keys::encode_hex(&contract.body.digest()?)
    );
    Ok(())
}
