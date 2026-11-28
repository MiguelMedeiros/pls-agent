//! Nostr events used by the pls-bjp web app.
//!
//! These kinds are not in any NIP; the web app made them up. They are copied
//! as is so the CLI and the web app can sign the same contract together.

use serde::{Deserialize, Serialize};

/// Maker to takers: "here is a contract, please sign". Signed by a one-time key.
pub const KIND_CONTRACT_REQUEST: u16 = 1970;
/// A party's signature, sent encrypted to every other party.
pub const KIND_CONTRACT_APPROVAL: u16 = 1971;
/// PSBTs to spend the collateral, as the web app sends them.
///
/// 26980 is in the ephemeral range (20000-29999): relays pass it to whoever is
/// listening and do not store it. A party who is offline never sees it.
pub const KIND_SPEND_REQUEST: u16 = 26980;
/// The same spend request in the regular range, so relays keep it.
/// CLI-only for now; proposed upstream as a protocol change.
pub const KIND_SPEND_REQUEST_STORED: u16 = 1972;
/// Web of Trust rating (NIP-78 app data).
pub const KIND_WOT_RATING: u16 = 30078;

/// Default relays: the web app's live ones first, so it sees what the CLI sends.
pub const DEFAULT_RELAYS: [&str; 7] = [
    // Read by the web app (its other relays were offline in Nov 2026).
    "wss://relay.damus.io",
    "wss://nos.lol",
    "wss://offchain.pub",
    // Accept DMs, listings and PLS kinds from new keys.
    "wss://relay.primal.net",
    "wss://nostr.mom",
    "wss://relay.nostr.net",
    "wss://relay.snort.social",
];

/// Where people open a contract request in the web app.
pub const WEB_JOIN_URL: &str = "https://pls-bjp.vercel.app/contract/join?eventId=";

/// Encrypted content of a kind 1970 event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractRequestPayload {
    #[serde(rename = "arbitratorPubkeys")]
    pub arbitrator_pubkeys: Vec<String>,
    #[serde(rename = "arbitratorsQuorum")]
    pub arbitrators_quorum: u32,
    #[serde(rename = "clientPubkeys")]
    pub client_pubkeys: Vec<String>,
    #[serde(rename = "fileHash")]
    pub file_hash: String,
    pub network: String,
}

/// Encrypted content of a kind 1971 event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContractApprovalPayload {
    pub signature: String,
    #[serde(rename = "fileHash")]
    pub file_hash: String,
}

use anyhow::{bail, Context, Result};
use nostr::prelude::{nip04, Event, EventBuilder, FinalizeEvent, Keys, Kind, PublicKey, Tag};

use crate::contract::{NewContract, UnsignedContract};
use crate::keys::tweak_contract_pubkey;

fn pubkey(hex: &str) -> Result<PublicKey> {
    Ok(PublicKey::from_hex(hex)?)
}

/// Builds a kind 1970 request, as step 5 of the web app's "create" page.
///
/// A one-time key signs it. The terms are encrypted to that key, and its secret
/// is encrypted to every party, so only the parties can read the terms. The
/// `h` and `secret` tags use the tweaked keys, so only someone with the same
/// document can find the event.
pub fn build_request(contract: &UnsignedContract) -> Result<Event> {
    let doc = &contract.document;
    let payload = ContractRequestPayload {
        arbitrator_pubkeys: doc.pubkeys.arbitrators.clone(),
        arbitrators_quorum: contract.collateral.arbitrators_quorum,
        client_pubkeys: doc.pubkeys.clients.clone(),
        file_hash: doc.file_hash.clone(),
        network: contract.collateral.network.clone(),
    };

    let one_time = Keys::generate();
    let content = nip04::encrypt(
        one_time.secret_key(),
        &one_time.public_key(),
        serde_json::to_string(&payload)?,
    )?;

    let parties = contract.signers();
    let mut tags = Vec::new();
    for party in &parties {
        tags.push(Tag::parse([
            "h",
            &tweak_contract_pubkey(&doc.file_hash, party)?,
        ])?);
    }
    for party in &parties {
        let secret = nip04::encrypt(
            one_time.secret_key(),
            &pubkey(party)?,
            one_time.secret_key().to_secret_hex(),
        )?;
        tags.push(Tag::parse([
            "secret".to_string(),
            tweak_contract_pubkey(&doc.file_hash, party)?,
            secret,
        ])?);
    }

    Ok(
        EventBuilder::new(Kind::Custom(KIND_CONTRACT_REQUEST), content)
            .tags(tags)
            .finalize(&one_time)?,
    )
}

/// Decrypts a kind 1970 request with the party's own key and rebuilds the
/// contract exactly as the web app's "join" page does.
pub fn open_request(event: &Event, me: &Keys, file_hash: &str) -> Result<UnsignedContract> {
    let tweaked = tweak_contract_pubkey(file_hash, &me.public_key().to_hex())?;
    let secret_tag = event
        .tags
        .iter()
        .map(|t| t.as_slice())
        .find(|t| t.len() >= 3 && t[0] == "secret" && t[1] == tweaked)
        .context("your key is not in this contract's list of parties")?;
    let one_time_secret = nip04::decrypt(me.secret_key(), &event.pubkey, secret_tag[2].clone())
        .context("cannot decrypt the contract key sent to you")?;
    let one_time = Keys::parse(&one_time_secret)?;
    let payload: ContractRequestPayload = serde_json::from_str(&nip04::decrypt(
        one_time.secret_key(),
        &event.pubkey,
        event.content.clone(),
    )?)?;

    if !payload.file_hash.eq_ignore_ascii_case(file_hash) {
        bail!(
            "the request is for a different document (hash {})",
            payload.file_hash
        );
    }

    UnsignedContract::new(NewContract {
        file_hash: payload.file_hash,
        clients: payload.client_pubkeys,
        arbitrators: payload.arbitrator_pubkeys,
        quorum: payload.arbitrators_quorum,
        network: payload.network,
    })
}

/// Builds one kind 1971 approval per party, each encrypted to that party.
pub fn build_approvals(
    me: &Keys,
    request_id: &str,
    contract: &UnsignedContract,
    signature: &str,
) -> Result<Vec<(String, Event)>> {
    let payload = serde_json::to_string(&ContractApprovalPayload {
        signature: signature.to_string(),
        file_hash: contract.document.file_hash.clone(),
    })?;
    let p = &contract.document.pubkeys;
    let mut out = Vec::new();
    for party in p.arbitrators.iter().chain(p.clients.iter()) {
        let content = nip04::encrypt(me.secret_key(), &pubkey(party)?, payload.clone())?;
        let event = EventBuilder::new(Kind::Custom(KIND_CONTRACT_APPROVAL), content)
            .tags([
                Tag::parse([
                    "h",
                    &tweak_contract_pubkey(&contract.document.file_hash, party)?,
                ])?,
                Tag::parse(["d", request_id])?,
            ])
            .finalize(me)?;
        out.push((party.clone(), event));
    }
    Ok(out)
}

/// Reads one kind 1971 approval sent to `me`. Returns (signer, signature).
pub fn open_approval(event: &Event, me: &Keys, file_hash: &str) -> Option<(String, String)> {
    let text = nip04::decrypt(me.secret_key(), &event.pubkey, event.content.clone()).ok()?;
    let approval: ContractApprovalPayload = serde_json::from_str(&text).ok()?;
    approval
        .file_hash
        .eq_ignore_ascii_case(file_hash)
        .then(|| (event.pubkey.to_hex(), approval.signature))
}

// ---- Spend requests (kind 26980) ----

/// A spend request, twice: kind 26980 for the web app's live listeners and
/// kind 1972 so relays store it. Clear-text content, `h` = SHA-256 of the
/// contract file, signed by the person who signed the PSBTs.
pub fn build_spend_request(
    me: &Keys,
    contract_file_tag: &str,
    payload: &crate::spend::SpendRequestPayload,
) -> Result<[Event; 2]> {
    let content = serde_json::to_string(payload)?;
    let make = |kind: u16| -> Result<Event> {
        Ok(EventBuilder::new(Kind::Custom(kind), content.clone())
            .tags([Tag::parse(["h", contract_file_tag])?])
            .finalize(me)?)
    };
    Ok([make(KIND_SPEND_REQUEST)?, make(KIND_SPEND_REQUEST_STORED)?])
}

// ---- Web of Trust ratings (kind 30078) ----

/// A rating, as pls-wot writes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rating {
    pub from: String,
    pub to: String,
    /// true = positive.
    pub score: bool,
    #[serde(rename = "businessAlreadyDone")]
    pub business_already_done: bool,
    pub description: String,
}

pub const WOT_LABEL: &str = "pls-wot-rating";

pub fn wot_d_tag(rated_pubkey: &str) -> String {
    format!("{WOT_LABEL}-{rated_pubkey}")
}

/// Builds a rating event. Replaceable: a new rating of the same person replaces the old one.
pub fn build_rating(
    me: &Keys,
    to: &str,
    score: bool,
    business_already_done: bool,
    description: &str,
) -> Result<Event> {
    if description.chars().count() >= 1000 {
        bail!("rating text must be under 1000 characters");
    }
    let to = crate::keys::normalize_pubkey(to)?;
    let rating = Rating {
        from: me.public_key().to_hex(),
        to: to.clone(),
        score,
        business_already_done,
        description: description.to_string(),
    };
    Ok(EventBuilder::new(
        Kind::Custom(KIND_WOT_RATING),
        serde_json::to_string(&rating)?,
    )
    .tags([
        Tag::parse(["l", WOT_LABEL])?,
        Tag::parse(["d", &wot_d_tag(&to)])?,
    ])
    .finalize(me)?)
}

/// Reads a rating event; `None` if malformed or if `from` is not the author.
pub fn open_rating(event: &Event) -> Option<Rating> {
    let r: Rating = serde_json::from_str(&event.content).ok()?;
    (r.from == event.pubkey.to_hex()).then_some(r)
}
