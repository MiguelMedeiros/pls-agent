//! The web app's contract signing flow over Nostr (kinds 1970 and 1971).
//! Event building and decryption live in `pls_core::protocol`; this file only
//! talks to relays.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{bail, Result};
use nostr_sdk::prelude::*;
use pls_core::contract::UnsignedContract;
use pls_core::keys::{tweak_contract_pubkey, verify_digest};
use pls_core::protocol::{self, KIND_CONTRACT_APPROVAL, KIND_CONTRACT_REQUEST};
use serde_json::{json, Value};

use crate::identity::Identity;
use crate::relay::Relays;

const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

fn tag(letter: char) -> SingleLetterTag {
    SingleLetterTag::from_char(letter).expect("valid tag letter")
}

/// Publishes a contract request. Returns its id and the relay results.
pub async fn request(relays: &Relays, contract: &UnsignedContract) -> Result<(EventId, Value)> {
    let event = protocol::build_request(contract)?;
    let sent = relays.publish(&event).await?;
    Ok((event.id, sent))
}

/// A contract request as seen by one party, with the signatures found so far.
pub struct Fetched {
    pub contract: UnsignedContract,
    pub signatures: BTreeMap<String, String>,
    pub bad_signatures: Vec<String>,
}

/// Finds and decrypts a request, then collects approvals (the "join" page).
pub async fn fetch(
    relays: &Relays,
    me: &Identity,
    event_id: &EventId,
    file_hash: &str,
) -> Result<Fetched> {
    let tweaked = tweak_contract_pubkey(file_hash, &me.pubkey_hex())?;

    let filter = Filter::new()
        .kind(Kind::Custom(KIND_CONTRACT_REQUEST))
        .id(*event_id)
        .custom_tag(tag('h'), tweaked.clone());
    let Some(request) = relays
        .fetch(filter, FETCH_TIMEOUT)
        .await?
        .into_iter()
        .next()
    else {
        bail!(
            "contract request not found. Check the event id and the document file (it must be byte-identical), \
             that your key is a party, and the relays (--relay)"
        );
    };
    let contract = protocol::open_request(&request, &me.keys, file_hash)?;
    let digest = contract.digest()?;
    let signers = contract.signers();

    let filter = Filter::new()
        .kind(Kind::Custom(KIND_CONTRACT_APPROVAL))
        .custom_tag(tag('h'), tweaked)
        .custom_tag(tag('d'), event_id.to_hex());
    let mut approvals = relays.fetch(filter, FETCH_TIMEOUT).await?;
    approvals.sort_by_key(|e| e.created_at);

    let mut signatures = BTreeMap::new();
    let mut bad_signatures = Vec::new();
    for e in &approvals {
        let Some((signer, sig)) = protocol::open_approval(e, &me.keys, file_hash) else {
            continue;
        };
        if !signers.contains(&signer) {
            continue;
        }
        if verify_digest(&signer, &digest, &sig) {
            signatures.insert(signer, sig);
        } else {
            bad_signatures.push(signer);
        }
    }

    Ok(Fetched {
        contract,
        signatures,
        bad_signatures,
    })
}

/// Signs and sends the signature to every party (the "approve" button).
pub async fn approve(
    relays: &Relays,
    me: &Identity,
    event_id: &EventId,
    contract: &UnsignedContract,
) -> Result<Value> {
    let (_, signature) = contract.sign(&me.secret_bytes())?;
    let mut results = Vec::new();
    let mut undelivered = Vec::new();
    for (party, event) in
        protocol::build_approvals(&me.keys, &event_id.to_hex(), contract, &signature)?
    {
        match relays.publish(&event).await {
            Ok(v) => {
                results.push(json!({ "to": party, "event_id": event.id.to_hex(), "result": v }))
            }
            Err(e) => undelivered.push(format!("{party}: {e}")),
        }
    }
    if !undelivered.is_empty() {
        bail!(
            "your signature reached {} of {} parties; no relay accepted it for: {}. Run approve again or try other relays",
            results.len(),
            results.len() + undelivered.len(),
            undelivered.join("; ")
        );
    }
    Ok(json!({ "signature": signature, "delivered_to": results.len(), "sent": results }))
}
