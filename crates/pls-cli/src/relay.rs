//! Publishing and fetching PLS events on Nostr relays.

use std::time::Duration;

use anyhow::{bail, Result};
use nostr_sdk::prelude::*;
use pls_core::protocol::DEFAULT_RELAYS;
use serde_json::{json, Value};

pub struct Relays {
    client: Client,
}

impl Relays {
    pub async fn connect(urls: &[String]) -> Result<Self> {
        let urls: Vec<String> = if urls.is_empty() {
            DEFAULT_RELAYS.iter().map(|s| s.to_string()).collect()
        } else {
            urls.to_vec()
        };
        let client = Client::new();
        for url in &urls {
            if let Err(e) = client.add_relay(url.as_str()).await {
                eprintln!("warning: skipping relay {url}: {e}");
            }
        }
        client.connect().and_wait(Duration::from_secs(5)).await;
        Ok(Self { client })
    }

    /// Sends an event; fails only if no relay accepted it.
    pub async fn publish(&self, event: &Event) -> Result<Value> {
        let out = self.client.send_event(event).await?;
        let ok: Vec<String> = out.success.keys().map(|u| u.to_string()).collect();
        let failed: Vec<Value> = out
            .failed
            .iter()
            .map(|(u, e)| json!({ "relay": u.to_string(), "error": e }))
            .collect();
        if ok.is_empty() {
            bail!("no relay accepted the event: {}", Value::from(failed));
        }
        Ok(json!({ "accepted_by": ok, "rejected_by": failed }))
    }

    pub async fn fetch(&self, filter: Filter, timeout: Duration) -> Result<Vec<Event>> {
        let events = self.client.fetch_events(filter).timeout(timeout).await?;
        Ok(events.into_iter().collect())
    }

    pub async fn close(self) {
        self.client.shutdown().await;
    }
}
