//! `pls msg` and `pls market`: how people and agents find each other and
//! exchange the files a contract needs.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::{Subcommand, ValueEnum};
use nostr_sdk::prelude::*;
use pls_core::keys::{normalize_pubkey, to_npub};
use pls_core::social::{self, Attachment, Listing, ListingType, Message, KIND_LISTING, MARKET_TAG};
use serde_json::{json, Value};

use crate::identity;
use crate::relay::Relays;

type Out = (Value, String);

#[derive(Subcommand)]
pub enum MsgCmd {
    /// Send an encrypted message, with files if needed (contract document, contract file).
    Send {
        /// npub or hex.
        #[arg(long)]
        to: String,
        #[arg(long, default_value = "")]
        text: String,
        /// File to attach, sent byte for byte. Repeat for more.
        #[arg(long = "attach")]
        attach: Vec<PathBuf>,
    },
    /// Messages sent to you, newest first. Attachments are saved to --save-dir.
    Inbox {
        /// Only from this person.
        #[arg(long)]
        from: Option<String>,
        /// Only messages from the last N hours.
        #[arg(long, default_value_t = 72)]
        hours: u64,
        /// Folder for attachments. Defaults to $PLS_HOME/inbox.
        #[arg(long)]
        save_dir: Option<PathBuf>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Only messages not shown by an earlier `inbox --new`.
        #[arg(long)]
        new: bool,
        /// Wait up to this many seconds for at least one message (with --new: a new one).
        #[arg(long, default_value_t = 0)]
        wait: u64,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Type {
    Offer,
    Request,
    Arbitrator,
}

impl From<Type> for ListingType {
    fn from(t: Type) -> Self {
        match t {
            Type::Offer => ListingType::Offer,
            Type::Request => ListingType::Request,
            Type::Arbitrator => ListingType::Arbitrator,
        }
    }
}

#[derive(Subcommand)]
pub enum MarketCmd {
    /// Publish a listing (NIP-99). Posting again with the same --id replaces it.
    Post {
        #[arg(long, value_enum)]
        r#type: Type,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        summary: String,
        /// Full description: terms, delivery, what collateral you expect.
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long)]
        price_sats: Option<u64>,
        /// Stable id, to update or close it later. Defaults to a new one.
        #[arg(long)]
        id: Option<String>,
    },
    /// Browse listings, newest first.
    List {
        #[arg(long, value_enum)]
        r#type: Option<Type>,
        /// Words that must appear in the title, summary or description.
        #[arg(long)]
        search: Option<String>,
        /// Only listings by this person.
        #[arg(long)]
        by: Option<String>,
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Mark one of your listings as closed (NIP-99 status "sold").
    Close {
        #[arg(long)]
        id: String,
    },
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

pub async fn msg(cmd: MsgCmd, relay_urls: &[String]) -> Result<Out> {
    let id = identity::load()?;
    match cmd {
        MsgCmd::Send { to, text, attach } => {
            let to_hex = normalize_pubkey(&to)?;
            let mut files = Vec::new();
            for path in &attach {
                let bytes =
                    fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                files.push(Attachment::from_bytes(name, &bytes));
            }
            if text.is_empty() && files.is_empty() {
                bail!("nothing to send: give --text or --attach");
            }
            let msg = Message {
                pls_msg: 1,
                text,
                files,
            };
            let event = social::build_message(&id.keys, &PublicKey::from_hex(&to_hex)?, &msg)?;
            let relays = Relays::connect(relay_urls).await?;
            let res = relays.publish(&event).await;
            relays.close().await;
            let sent = res?;
            let names: Vec<_> = msg.files.iter().map(|f| f.name.clone()).collect();
            Ok((
                json!({ "event_id": event.id.to_hex(), "to": to_npub(&to_hex)?, "files": names, "sent": sent }),
                format!(
                    "Sent to {}{}",
                    to_npub(&to_hex)?,
                    if names.is_empty() {
                        String::new()
                    } else {
                        format!(" with {}", names.join(", "))
                    }
                ),
            ))
        }
        MsgCmd::Inbox {
            from,
            hours,
            save_dir,
            limit,
            new,
            wait,
        } => {
            let mut filter = Filter::new()
                .kind(Kind::EncryptedDirectMessage)
                .pubkey(id.keys.public_key())
                .since(Timestamp::from_secs(now().saturating_sub(hours * 3600)))
                .limit(limit);
            if let Some(f) = &from {
                filter = filter.author(PublicKey::from_hex(&normalize_pubkey(f)?)?);
            }
            let seen_path = identity::home()?.join("inbox-seen.txt");
            let seen: std::collections::HashSet<String> = if new {
                fs::read_to_string(&seen_path)
                    .unwrap_or_default()
                    .lines()
                    .map(String::from)
                    .collect()
            } else {
                Default::default()
            };
            let deadline = std::time::Instant::now() + Duration::from_secs(wait);
            let relays = Relays::connect(relay_urls).await?;
            let res = async {
                loop {
                    let mut events = relays
                        .fetch(filter.clone(), Duration::from_secs(10))
                        .await?;
                    events.retain(|e| !seen.contains(&e.id.to_hex()));
                    if !events.is_empty() || std::time::Instant::now() >= deadline {
                        return anyhow::Ok(events);
                    }
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
            }
            .await;
            relays.close().await;
            let mut events = res?;
            events.sort_by_key(|e| std::cmp::Reverse(e.created_at));
            events.truncate(limit);
            if new && !events.is_empty() {
                let mut f = fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&seen_path)?;
                for e in &events {
                    use std::io::Write;
                    writeln!(f, "{}", e.id.to_hex())?;
                }
            }

            let dir = match save_dir {
                Some(d) => d,
                None => identity::home()?.join("inbox"),
            };
            let mut list = Vec::new();
            let mut text = String::new();
            for e in &events {
                let Ok(m) = social::open_message(&id.keys, e) else {
                    continue;
                };
                let mut saved = Vec::new();
                if !m.files.is_empty() {
                    let folder = dir.join(e.id.to_hex());
                    fs::create_dir_all(&folder)?;
                    for f in &m.files {
                        let path = folder.join(social::safe_name(&f.name));
                        fs::write(&path, f.bytes()?)?;
                        saved.push(path);
                    }
                }
                let sender = to_npub(&e.pubkey.to_hex())?;
                text.push_str(&format!(
                    "[{}] {}: {}\n",
                    e.created_at.as_secs(),
                    sender,
                    m.text
                ));
                for p in &saved {
                    text.push_str(&format!("    file: {}\n", p.display()));
                }
                list.push(json!({ "event_id": e.id.to_hex(), "from": sender, "created_at": e.created_at.as_secs(), "text": m.text, "files": saved }));
            }
            if list.is_empty() {
                text = if new {
                    "No new messages.".into()
                } else {
                    "No messages.".into()
                };
            }
            Ok((json!({ "messages": list }), text))
        }
    }
}

pub async fn market(cmd: MarketCmd, relay_urls: &[String]) -> Result<Out> {
    match cmd {
        MarketCmd::Post {
            r#type,
            title,
            summary,
            description,
            price_sats,
            id,
        } => {
            let me = identity::load()?;
            let listing = Listing {
                id: id.unwrap_or_else(|| {
                    format!("pls-{}", &Keys::generate().public_key().to_hex()[..16])
                }),
                kind: r#type.into(),
                title,
                summary,
                description,
                price_sats,
                status: "active".into(),
            };
            let event = social::build_listing(&me.keys, &listing, now())?;
            let relays = Relays::connect(relay_urls).await?;
            let res = relays.publish(&event).await;
            relays.close().await;
            let sent = res?;
            Ok((
                json!({ "id": listing.id, "event_id": event.id.to_hex(), "listing": listing, "sent": sent }),
                format!("Listed \"{}\" (id {})", listing.title, listing.id),
            ))
        }
        MarketCmd::List {
            r#type,
            search,
            by,
            limit,
        } => {
            let mut filter = Filter::new()
                .kind(Kind::Custom(KIND_LISTING))
                .hashtag(match r#type {
                    Some(t) => ListingType::from(t).tag(),
                    None => MARKET_TAG,
                })
                .limit(limit * 3);
            if let Some(b) = &by {
                filter = filter.author(PublicKey::from_hex(&normalize_pubkey(b)?)?);
            }
            let relays = Relays::connect(relay_urls).await?;
            let res = relays.fetch(filter, Duration::from_secs(10)).await;
            relays.close().await;
            let mut events = res?;
            events.sort_by_key(|e| std::cmp::Reverse(e.created_at));

            let words: Vec<String> = search
                .map(|s| {
                    s.to_lowercase()
                        .split_whitespace()
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let mut seen = std::collections::BTreeSet::new();
            let mut list = Vec::new();
            let mut text = String::new();
            for e in &events {
                let Some(l) = social::open_listing(e) else {
                    continue;
                };
                // Newest version of each (author, id) only, and only active ones.
                if !seen.insert((e.pubkey, l.id.clone())) || l.status != "active" {
                    continue;
                }
                let hay = format!("{} {} {}", l.title, l.summary, l.description).to_lowercase();
                if !words.iter().all(|w| hay.contains(w)) {
                    continue;
                }
                let author = to_npub(&e.pubkey.to_hex())?;
                text.push_str(&format!(
                    "{:?}: {}{}\n  {}\n  by {} (id {})\n",
                    l.kind,
                    l.title,
                    l.price_sats
                        .map(|p| format!(" - {p} sats"))
                        .unwrap_or_default(),
                    l.summary,
                    author,
                    l.id
                ));
                list.push(
                    json!({ "author": author, "created_at": e.created_at.as_secs(), "listing": l }),
                );
                if list.len() >= limit {
                    break;
                }
            }
            if list.is_empty() {
                text = "No listings found.".into();
            }
            Ok((json!({ "listings": list }), text))
        }
        MarketCmd::Close { id } => {
            let me = identity::load()?;
            let filter = Filter::new()
                .kind(Kind::Custom(KIND_LISTING))
                .author(me.keys.public_key())
                .identifier(id.clone());
            let relays = Relays::connect(relay_urls).await?;
            let res = async {
                let events = relays.fetch(filter, Duration::from_secs(10)).await?;
                let newest = events
                    .iter()
                    .max_by_key(|e| e.created_at)
                    .context("no listing of yours with that id")?;
                let mut l = social::open_listing(newest).context("not a PLS listing")?;
                l.status = "sold".into();
                // A replaceable event only wins if it is strictly newer.
                let at = now().max(newest.created_at.as_secs() + 1);
                let event = social::build_listing(&me.keys, &l, at)?;
                relays.publish(&event).await
            }
            .await;
            relays.close().await;
            res?;
            Ok((
                json!({ "id": id, "status": "sold" }),
                format!("Closed listing {id}"),
            ))
        }
    }
}
