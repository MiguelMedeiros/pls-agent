//! Talking and trading between people and agents: encrypted messages with
//! attachments (so both sides hold byte-identical files), and a marketplace
//! of offers, requests and arbitrators.

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use nostr::prelude::{nip04, Event, EventBuilder, FinalizeEvent, Keys, Kind, PublicKey, Tag};
use serde::{Deserialize, Serialize};

// ---------- messages (NIP-04, kind 4) ----------

/// Total attachment size allowed in one message. Relays reject large events.
pub const MAX_ATTACHMENTS: usize = 40_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    /// Base64 of the exact bytes.
    pub data: String,
}

/// What a PLS message carries. Plain Nostr clients show the JSON as text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Message {
    pub pls_msg: u8,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Attachment>,
}

impl Attachment {
    pub fn from_bytes(name: &str, bytes: &[u8]) -> Self {
        Self {
            name: safe_name(name),
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
        }
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        Ok(base64::engine::general_purpose::STANDARD.decode(&self.data)?)
    }
}

/// Keeps only a plain file name, so a received name cannot write outside a folder.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("file");
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let clean = clean.trim_start_matches('.').to_string();
    if clean.is_empty() {
        "file".into()
    } else {
        clean
    }
}

pub fn build_message(me: &Keys, to: &PublicKey, msg: &Message) -> Result<Event> {
    let size: usize = msg.files.iter().map(|f| f.data.len()).sum();
    if size > MAX_ATTACHMENTS {
        bail!("attachments are {size} bytes after encoding; the limit is {MAX_ATTACHMENTS}. Send a hash and share the file another way");
    }
    let content = nip04::encrypt(me.secret_key(), to, serde_json::to_string(msg)?)?;
    Ok(EventBuilder::new(Kind::EncryptedDirectMessage, content)
        .tags([Tag::parse(["p", &to.to_hex()])?])
        .finalize(me)?)
}

/// Decrypts a kind 4 message sent to `me`. Plain text from other clients is kept as text.
pub fn open_message(me: &Keys, event: &Event) -> Result<Message> {
    let text = nip04::decrypt(me.secret_key(), &event.pubkey, event.content.clone())
        .context("cannot decrypt")?;
    Ok(serde_json::from_str::<Message>(&text).unwrap_or(Message {
        pls_msg: 0,
        text,
        files: vec![],
    }))
}

// ---------- marketplace (NIP-99 classified listings, kind 30402) ----------

pub const KIND_LISTING: u16 = 30402;
pub const MARKET_TAG: &str = "pls";

/// What a listing is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListingType {
    /// Someone offers a product or service.
    Offer,
    /// Someone wants a product or service.
    Request,
    /// Someone offers to arbitrate contracts.
    Arbitrator,
}

impl ListingType {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Offer => "pls-offer",
            Self::Request => "pls-request",
            Self::Arbitrator => "pls-arbitrator",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Listing {
    pub id: String,
    pub kind: ListingType,
    pub title: String,
    pub summary: String,
    pub description: String,
    /// Price in sats, if any.
    pub price_sats: Option<u64>,
    /// "active" or "sold" (NIP-99).
    pub status: String,
}

pub fn build_listing(me: &Keys, l: &Listing, created_at_secs: u64) -> Result<Event> {
    if l.title.trim().is_empty() {
        bail!("a listing needs a title");
    }
    let mut tags = vec![
        Tag::parse(["d", &l.id])?,
        Tag::parse(["title", &l.title])?,
        Tag::parse(["summary", &l.summary])?,
        Tag::parse(["published_at", &created_at_secs.to_string()])?,
        Tag::parse(["t", MARKET_TAG])?,
        Tag::parse(["t", l.kind.tag()])?,
        Tag::parse(["status", &l.status])?,
    ];
    if let Some(p) = l.price_sats {
        tags.push(Tag::parse(["price", &p.to_string(), "SAT"])?);
    }
    Ok(
        EventBuilder::new(Kind::Custom(KIND_LISTING), l.description.clone())
            .tags(tags)
            .finalize(me)?,
    )
}

/// Reads a listing event; `None` if it is not a PLS listing.
pub fn open_listing(event: &Event) -> Option<Listing> {
    let get = |name: &str| {
        event
            .tags
            .iter()
            .map(|t| t.as_slice())
            .find(|t| t.len() >= 2 && t[0] == name)
            .map(|t| t[1].clone())
    };
    let topics: Vec<String> = event
        .tags
        .iter()
        .map(|t| t.as_slice())
        .filter(|t| t.len() >= 2 && t[0] == "t")
        .map(|t| t[1].clone())
        .collect();
    if !topics.iter().any(|t| t == MARKET_TAG) {
        return None;
    }
    let kind = [
        ListingType::Offer,
        ListingType::Request,
        ListingType::Arbitrator,
    ]
    .into_iter()
    .find(|k| topics.iter().any(|t| t == k.tag()))?;
    let price_sats = event
        .tags
        .iter()
        .map(|t| t.as_slice())
        .find(|t| t.len() >= 3 && t[0] == "price" && t[2].eq_ignore_ascii_case("SAT"))
        .and_then(|t| t[1].parse().ok());
    Some(Listing {
        id: get("d")?,
        kind,
        title: get("title").unwrap_or_default(),
        summary: get("summary").unwrap_or_default(),
        description: event.content.clone(),
        price_sats,
        status: get("status").unwrap_or_else(|| "active".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_with_file_roundtrip() {
        let (a, b) = (Keys::generate(), Keys::generate());
        let doc = b"exact bytes \x00\xff\n".to_vec();
        let msg = Message {
            pls_msg: 1,
            text: "here is the deal".into(),
            files: vec![Attachment::from_bytes("../../deal.txt", &doc)],
        };
        let ev = build_message(&a, &b.public_key(), &msg).unwrap();
        let got = open_message(&b, &ev).unwrap();
        assert_eq!(got.files[0].name, "deal.txt", "path parts are dropped");
        assert_eq!(got.files[0].bytes().unwrap(), doc);
        assert!(open_message(&Keys::generate(), &ev).is_err());
    }

    #[test]
    fn listing_roundtrip() {
        let me = Keys::generate();
        let l = Listing {
            id: "logo-1".into(),
            kind: ListingType::Offer,
            title: "Logo design".into(),
            summary: "A logo in 3 days".into(),
            description: "Vector files included.".into(),
            price_sats: Some(50_000),
            status: "active".into(),
        };
        let got = open_listing(&build_listing(&me, &l, 1_764_000_000).unwrap()).unwrap();
        assert_eq!(
            (got.kind, got.price_sats, got.title.as_str()),
            (ListingType::Offer, Some(50_000), "Logo design")
        );
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("..\\x\\.bashrc"), "bashrc");
        assert_eq!(safe_name("con trato (1).pdf"), "contrato1.pdf");
    }
}
