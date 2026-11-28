//! Esplora API (mempool.space), the same block explorer API the web app uses.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use pls_core::wallet::Utxo;
use serde::Deserialize;

pub struct Esplora {
    base: String,
    http: reqwest::Client,
}

/// The web app's URLs. Regtest needs `--esplora` (for example nigiri's http://localhost:3000).
pub fn default_url(network: &str) -> Result<&'static str> {
    Ok(match network {
        "bitcoin" => "https://mempool.space/api",
        "bitcoin_testnet" => "https://mempool.space/testnet/api",
        "bitcoin_regtest" => {
            bail!("regtest needs --esplora (for example http://localhost:3000 with nigiri)")
        }
        other => bail!("no explorer for network {other}"),
    })
}

#[derive(Deserialize)]
struct RawUtxo {
    txid: String,
    vout: u32,
    value: u64,
    status: Status,
}

#[derive(Deserialize)]
struct Status {
    confirmed: bool,
}

pub struct Balance {
    pub utxos: Vec<Utxo>,
    pub confirmed: u64,
    pub unconfirmed: u64,
}

impl Esplora {
    pub fn new(network: &str, url: Option<&str>) -> Result<Self> {
        let base = match url {
            Some(u) => u.trim_end_matches('/').to_string(),
            None => default_url(network)?.to_string(),
        };
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("pls-cli")
            .build()?;
        Ok(Self { base, http })
    }

    pub async fn balance(&self, address: &str) -> Result<Balance> {
        let raw: Vec<RawUtxo> = self
            .http
            .get(format!("{}/address/{address}/utxo", self.base))
            .send()
            .await
            .context("cannot reach the block explorer")?
            .error_for_status()?
            .json()
            .await?;
        let mut b = Balance {
            utxos: vec![],
            confirmed: 0,
            unconfirmed: 0,
        };
        for u in raw {
            if u.status.confirmed {
                b.confirmed += u.value;
            } else {
                b.unconfirmed += u.value;
            }
            b.utxos.push(Utxo {
                txid: u.txid,
                vout: u.vout,
                value: u.value,
            });
        }
        Ok(b)
    }

    /// sat/vB for confirmation in about `blocks` blocks; 1.0 when unknown (regtest).
    pub async fn fee_rate(&self, blocks: u32) -> Result<f64> {
        let res = self
            .http
            .get(format!("{}/fee-estimates", self.base))
            .send()
            .await;
        let Ok(res) = res else { return Ok(1.0) };
        let map: std::collections::HashMap<String, f64> = res.json().await.unwrap_or_default();
        let rate = map
            .iter()
            .filter_map(|(k, v)| k.parse::<u32>().ok().map(|b| (b, *v)))
            .filter(|(b, _)| *b <= blocks)
            .max_by_key(|(b, _)| *b)
            .map(|(_, v)| v)
            .unwrap_or(1.0);
        Ok(rate.max(1.0))
    }

    /// Broadcasts a raw transaction; returns its txid.
    pub async fn broadcast(&self, tx_hex: &str) -> Result<String> {
        let res = self
            .http
            .post(format!("{}/tx", self.base))
            .body(tx_hex.to_string())
            .send()
            .await
            .context("cannot reach the block explorer")?;
        let status = res.status();
        let text = res.text().await?;
        if !status.is_success() {
            bail!("the network rejected the transaction: {text}");
        }
        Ok(text.trim().to_string())
    }

    pub fn tx_url(&self, txid: &str) -> String {
        let web = self.base.trim_end_matches("/api").to_string();
        format!("{web}/tx/{txid}")
    }
}
