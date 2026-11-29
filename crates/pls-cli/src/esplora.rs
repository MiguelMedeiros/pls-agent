//! Esplora block explorer client with automatic multi-endpoint fallback.

use std::time::Duration;

use anyhow::{bail, Result};
use pls_core::wallet::Utxo;
use pls_core::wisp208::EscrowUtxoStatus;
use serde::Deserialize;

pub struct Esplora {
    bases: Vec<String>,
    http: reqwest::Client,
}

/// Ordered Esplora endpoints for each network (accepts both `pls-core` names
/// and WISP 208 names). When one endpoint times out or returns 5xx/429, the
/// client falls back automatically to the next public explorer.
pub fn default_urls(network: &str) -> Result<&'static [&'static str]> {
    Ok(match network {
        "bitcoin" => &[
            "https://mempool.space/api",
            "https://blockstream.info/api",
            "https://mempool.emzy.de/api",
        ],
        "bitcoin_testnet" | "testnet" => &[
            "https://blockstream.info/testnet/api",
            "https://mempool.space/testnet/api",
        ],
        "testnet4" => &["https://mempool.space/testnet4/api"],
        "bitcoin_signet" | "signet" | "mutinynet" => &[
            "https://mutinynet.com/api",
            "https://mempool.space/signet/api",
        ],
        "bitcoin_regtest" | "regtest" => {
            bail!("regtest needs --esplora (for example http://127.0.0.1:30000 with nigiri)")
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
    block_height: Option<u32>,
}

#[derive(Deserialize)]
struct OutspendResp {
    spent: bool,
    txid: Option<String>,
}

pub struct Balance {
    pub utxos: Vec<Utxo>,
    pub detailed: Vec<EscrowUtxoStatus>,
    pub confirmed: u64,
    pub unconfirmed: u64,
}

pub struct BroadcastResult {
    pub txid: String,
    pub explorer_url: String,
}

fn is_localhost_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://localhost")
        || lower.starts_with("http://127.0.0.1")
        || lower.starts_with("http://[::1]")
        || lower.starts_with("https://localhost")
        || lower.starts_with("https://127.0.0.1")
}

impl Esplora {
    pub fn new(network: &str, url: Option<&str>) -> Result<Self> {
        let bases = match url {
            Some(u) => {
                if matches!(network, "regtest" | "bitcoin_regtest") && !is_localhost_url(u) {
                    bail!("regtest Esplora URL must point to localhost or 127.0.0.1, got {u}");
                }
                vec![u.trim_end_matches('/').to_string()]
            }
            None => default_urls(network)?
                .iter()
                .map(|u| u.to_string())
                .collect(),
        };
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(10))
            .user_agent("pls-cli")
            .build()?;
        Ok(Self { bases, http })
    }

    async fn tip_height(&self, base: &str) -> Option<u32> {
        let res = self
            .http
            .get(format!("{base}/blocks/tip/height"))
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        res.text().await.ok()?.trim().parse().ok()
    }

    pub async fn balance(&self, address: &str) -> Result<Balance> {
        let mut errors = Vec::new();
        for base in &self.bases {
            let url = format!("{base}/address/{address}/utxo");
            let res = match self.http.get(&url).send().await {
                Ok(r) => r,
                Err(e) => {
                    errors.push(format!("{base}: {e}"));
                    continue;
                }
            };
            if let Err(e) = res.error_for_status_ref() {
                errors.push(format!("{base}: {e}"));
                continue;
            }
            match res.json::<Vec<RawUtxo>>().await {
                Ok(raw) => {
                    let tip = if raw.iter().any(|u| u.status.confirmed) {
                        self.tip_height(base).await
                    } else {
                        None
                    };
                    let mut b = Balance {
                        utxos: vec![],
                        detailed: vec![],
                        confirmed: 0,
                        unconfirmed: 0,
                    };
                    for u in raw {
                        let confs = if u.status.confirmed {
                            b.confirmed += u.value;
                            match (tip, u.status.block_height) {
                                (Some(t), Some(h)) if t >= h => t - h + 1,
                                _ => 1,
                            }
                        } else {
                            b.unconfirmed += u.value;
                            0
                        };
                        b.detailed.push(EscrowUtxoStatus {
                            txid: u.txid.clone(),
                            vout: u.vout,
                            sats: u.value,
                            confirmations: confs,
                        });
                        b.utxos.push(Utxo {
                            txid: u.txid,
                            vout: u.vout,
                            value: u.value,
                        });
                    }
                    return Ok(b);
                }
                Err(e) => errors.push(format!("{base}: invalid JSON ({e})")),
            }
        }
        bail!(
            "cannot reach the block explorer ({}); pass --esplora <URL> or set PLS_ESPLORA",
            errors.join("; ")
        )
    }

    /// Checks whether outpoint `txid:vout` has been spent, returning the spending `txid` if so.
    pub async fn outspend(&self, txid: &str, vout: u32) -> Result<Option<String>> {
        let mut errors = Vec::new();
        for base in &self.bases {
            let url = format!("{base}/tx/{txid}/outspend/{vout}");
            let res = match self.http.get(&url).send().await {
                Ok(r) => r,
                Err(e) => {
                    errors.push(format!("{base}: {e}"));
                    continue;
                }
            };
            if let Err(e) = res.error_for_status_ref() {
                errors.push(format!("{base}: {e}"));
                continue;
            }
            if let Ok(parsed) = res.json::<OutspendResp>().await {
                if parsed.spent {
                    return Ok(Some(parsed.txid.unwrap_or_else(|| "spent".to_string())));
                }
                return Ok(None);
            }
        }
        if errors.is_empty() {
            Ok(None)
        } else {
            bail!(
                "cannot check outspend on block explorer ({})",
                errors.join("; ")
            )
        }
    }

    /// Fetches and consensus-decodes a raw transaction by `txid` (`GET /tx/{txid}/hex`).
    pub async fn fetch_tx(&self, txid: &str) -> Result<Option<bitcoin::Transaction>> {
        let mut errors = Vec::new();
        for base in &self.bases {
            let url = format!("{base}/tx/{txid}/hex");
            let res = match self.http.get(&url).send().await {
                Ok(r) => r,
                Err(e) => {
                    errors.push(format!("{base}: {e}"));
                    continue;
                }
            };
            if res.status().as_u16() == 404 {
                return Ok(None);
            }
            if let Err(e) = res.error_for_status_ref() {
                errors.push(format!("{base}: {e}"));
                continue;
            }
            if let Ok(hex_str) = res.text().await {
                let tx = bitcoin::consensus::encode::deserialize_hex::<bitcoin::Transaction>(
                    hex_str.trim(),
                )?;
                return Ok(Some(tx));
            }
        }
        if errors.is_empty() {
            Ok(None)
        } else {
            bail!(
                "cannot fetch tx {txid} on block explorer ({})",
                errors.join("; ")
            )
        }
    }

    pub fn explorer_tx_url(&self, txid: &str) -> String {
        let base = self
            .bases
            .first()
            .map(|s| s.as_str())
            .unwrap_or("https://mutinynet.com/api");
        tx_url_for(base, txid)
    }

    /// sat/vB for confirmation in about `blocks` blocks; 1.0 when unknown (regtest).
    pub async fn fee_rate(&self, blocks: u32) -> Result<f64> {
        for base in &self.bases {
            let Ok(res) = self.http.get(format!("{base}/fee-estimates")).send().await else {
                continue;
            };
            if !res.status().is_success() {
                continue;
            }
            let Ok(map) = res.json::<std::collections::HashMap<String, f64>>().await else {
                continue;
            };
            let rate = map
                .iter()
                .filter_map(|(k, v)| k.parse::<u32>().ok().map(|b| (b, *v)))
                .filter(|(b, _)| *b <= blocks)
                .max_by_key(|(b, _)| *b)
                .map(|(_, v)| v)
                .unwrap_or(1.0);
            return Ok(rate.max(1.0));
        }
        Ok(1.0)
    }

    /// Broadcasts a raw transaction; returns its txid and block explorer link.
    pub async fn broadcast(&self, tx_hex: &str) -> Result<BroadcastResult> {
        let mut errors = Vec::new();
        for base in &self.bases {
            let res = match self
                .http
                .post(format!("{base}/tx"))
                .body(tx_hex.to_string())
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    errors.push(format!("{base}: {e}"));
                    continue;
                }
            };
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            if status.is_success() {
                let txid = text.trim().to_string();
                return Ok(BroadcastResult {
                    explorer_url: tx_url_for(base, &txid),
                    txid,
                });
            }
            // HTTP 400 from Esplora is a real mempool/consensus rejection; surface it immediately.
            if status.as_u16() == 400 {
                bail!("the network rejected the transaction: {text}");
            }
            errors.push(format!("{base}: HTTP {status} {text}"));
        }
        bail!(
            "cannot reach the block explorer to broadcast ({}); pass --esplora <URL> or set PLS_ESPLORA",
            errors.join("; ")
        )
    }
}

fn tx_url_for(base: &str, txid: &str) -> String {
    let web = base.trim_end_matches("/api");
    format!("{web}/tx/{txid}")
}
