//! Commands that touch real coins or reputation: wallet, collateral, spend, wot.
//!
//! Anything that moves money or publishes a signature over money only shows a
//! preview unless `--confirm` is given. An agent must show the preview to its
//! user and get a clear yes before running it again with `--confirm`.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use clap::Subcommand;
use nostr_sdk::prelude::*;
use pls_core::contract::Contract;
use pls_core::keys::{normalize_pubkey, to_npub};
use pls_core::protocol::{
    self, KIND_SPEND_REQUEST, KIND_SPEND_REQUEST_STORED, KIND_WOT_RATING, WOT_LABEL,
};
use pls_core::spend::{self, Plan, PsbtMetadata, SpendRequestPayload, Summary};
use pls_core::wallet::{self, SendAmount};
use serde_json::{json, Value};

use crate::esplora::Esplora;
use crate::identity;
use crate::relay::Relays;

type Out = (Value, String);

const NETWORK_HELP: &str =
    "bitcoin_testnet (Testnet3, web-app compatible), bitcoin_signet (Mutinynet, 30s blocks), bitcoin (mainnet), or bitcoin_regtest";

pub fn network_info(network: &str) -> (&'static str, Option<&'static str>) {
    match network {
        "bitcoin_testnet" => (
            "Bitcoin Testnet3 (compatible with pls-bjp web app)",
            Some(
                "Send Bitcoin Testnet3 coins only (faucets: https://coinfaucet.eu/en/btc-testnet/ or https://bitcoinfaucet.uo1.net/). \
                 Do NOT send Testnet4 or Signet coins here: they share the tb1p prefix, so coins from another test chain will stay at 0 sats. \
                 For fast 30s CLI-only practice blocks, pass --network bitcoin_signet (faucet: https://faucet.mutinynet.com).",
            ),
        ),
        "bitcoin_signet" => (
            "Bitcoin Signet / Mutinynet (30s blocks, CLI-only)",
            Some(
                "Fund at https://faucet.mutinynet.com using this tb1p address (30s blocks). \
                 Note: the pls-bjp web app uses bitcoin_testnet.",
            ),
        ),
        "bitcoin" => ("Bitcoin Mainnet (real money)", None),
        "bitcoin_regtest" => ("Bitcoin Regtest (local chain)", None),
        _ => ("Custom network", None),
    }
}

#[derive(Subcommand)]
pub enum WalletCmd {
    /// Your receive address (Taproot, from your PLS key).
    Address {
        #[arg(long, default_value = "bitcoin_testnet", help = NETWORK_HELP)]
        network: String,
    },
    /// Your balance.
    Balance {
        #[arg(long, default_value = "bitcoin_testnet", help = NETWORK_HELP)]
        network: String,
    },
    /// Send coins from your address. Preview only, unless --confirm.
    Send {
        #[arg(long)]
        to: String,
        /// Sats, or "all".
        #[arg(long)]
        amount: String,
        #[arg(long, default_value = "bitcoin_testnet", help = NETWORK_HELP)]
        network: String,
        /// sat/vB. Defaults to the explorer's estimate.
        #[arg(long)]
        fee_rate: Option<f64>,
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Subcommand)]
pub enum CollateralCmd {
    /// Balance of the contract's collateral address.
    Status { contract: PathBuf },
    /// Send collateral from your wallet to the contract. Preview only, unless --confirm.
    Deposit {
        contract: PathBuf,
        /// Sats.
        #[arg(long)]
        amount: u64,
        #[arg(long)]
        fee_rate: Option<f64>,
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Subcommand)]
pub enum SpendCmd {
    /// Propose where the collateral goes and sign it. Preview only, unless --confirm (then it is published).
    Start {
        contract: PathBuf,
        /// ADDRESS:SATS, repeat for more outputs.
        #[arg(long = "pay")]
        pay: Vec<String>,
        /// Gets whatever is left after --pay and the fee.
        #[arg(long)]
        rest_to: Option<String>,
        #[arg(long)]
        fee_rate: Option<f64>,
        /// Refuse when the fee is a larger share of the collateral than this (percent).
        /// Raise it only for a very small contract, where a normal fee is a big share.
        #[arg(long, default_value_t = spend::DEFAULT_MAX_FEE_PERCENT)]
        max_fee_percent: f64,
        /// The transaction cannot be mined before this many days from now.
        #[arg(long)]
        locktime_days: Option<u32>,
        /// Also save the signed PSBTs here (the web app's "copy" format).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Do not publish on Nostr; pass the --out file to the others yourself.
        #[arg(long)]
        no_publish: bool,
        #[arg(long)]
        confirm: bool,
    },
    /// Spend proposals for this contract on Nostr, newest first.
    List { contract: PathBuf },
    /// Sign a proposal. Preview only, unless --confirm. Broadcasts when it is the last signature.
    Sign {
        contract: PathBuf,
        /// Proposal event id. Defaults to the newest one.
        #[arg(long)]
        event: Option<String>,
        /// Read the proposal from a file instead of Nostr (web app "copy" format).
        #[arg(long, conflicts_with = "event")]
        file: Option<PathBuf>,
        /// Also save the result here.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Refuse to sign when the fee is a larger share of the collateral than this (percent).
        #[arg(long, default_value_t = spend::DEFAULT_MAX_FEE_PERCENT)]
        max_fee_percent: f64,
        /// Do not publish on Nostr.
        #[arg(long)]
        no_publish: bool,
        #[arg(long)]
        confirm: bool,
    },
    /// Broadcast a fully signed proposal (if the last signer did not).
    Broadcast {
        contract: PathBuf,
        #[arg(long)]
        event: Option<String>,
        #[arg(long, conflicts_with = "event")]
        file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub enum WotCmd {
    /// Publish a rating of someone. Replaces your earlier rating of them.
    Rate {
        /// npub or hex of the person rated.
        #[arg(long)]
        to: String,
        /// Positive rating. Without it the rating is negative.
        #[arg(long)]
        positive: bool,
        /// You already did business with this person.
        #[arg(long)]
        done_business: bool,
        #[arg(long, default_value = "")]
        text: String,
    },
    /// Ratings others gave this person.
    Show {
        /// npub or hex of the person to check.
        #[arg(required_unless_present = "to")]
        who: Option<String>,
        /// Same as positional <WHO>, matching `wot rate --to`.
        #[arg(long, conflicts_with = "who")]
        to: Option<String>,
    },
}

// ---------- wallet ----------

pub async fn wallet(cmd: WalletCmd, esplora_url: Option<&str>) -> Result<Out> {
    let id = identity::load()?;
    let secret = id.secret_bytes();
    match cmd {
        WalletCmd::Address { network } => {
            let a = wallet::address(&secret, &network)?.to_string();
            let (label, hint) = network_info(&network);
            let mut data = json!({
                "address": a,
                "network": network,
                "network_label": label,
            });
            let mut text = format!("{a}\nnetwork: {label}");
            if let Some(h) = hint {
                data["faucet_hint"] = json!(h);
                text.push_str(&format!("\n{h}"));
            }
            Ok((data, text))
        }
        WalletCmd::Balance { network } => {
            let a = wallet::address(&secret, &network)?.to_string();
            let b = Esplora::new(&network, esplora_url)?.balance(&a).await?;
            let (label, hint) = network_info(&network);
            let mut data = json!({
                "address": a,
                "network": network,
                "network_label": label,
                "confirmed_sats": b.confirmed,
                "unconfirmed_sats": b.unconfirmed,
                "utxos": b.utxos,
            });
            let mut text = format!(
                "{a}\nnetwork: {label}\nconfirmed: {} sats\nunconfirmed: {} sats",
                b.confirmed, b.unconfirmed
            );
            if b.confirmed + b.unconfirmed == 0 {
                if let Some(h) = hint {
                    data["faucet_hint"] = json!(h);
                    text.push_str(&format!("\n{h}"));
                }
            }
            Ok((data, text))
        }
        WalletCmd::Send {
            to,
            amount,
            network,
            fee_rate,
            confirm,
        } => {
            let to = wallet::parse_address(&to, &network)?;
            let amount = if amount == "all" {
                SendAmount::All
            } else {
                SendAmount::Sats(amount.parse().context("amount must be sats or \"all\"")?)
            };
            send_from_wallet(
                &secret,
                &network,
                esplora_url,
                &to,
                amount,
                fee_rate,
                confirm,
                None,
            )
            .await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn send_from_wallet(
    secret: &[u8; 32],
    network: &str,
    esplora_url: Option<&str>,
    to: &bitcoin::Address,
    amount: SendAmount,
    fee_rate: Option<f64>,
    confirm: bool,
    label: Option<&str>,
) -> Result<Out> {
    let esplora = Esplora::new(network, esplora_url)?;
    let from = wallet::address(secret, network)?.to_string();
    let bal = esplora.balance(&from).await?;
    let rate = match fee_rate {
        Some(r) => r,
        None => esplora.fee_rate(6).await?,
    };
    let signed = wallet::send(secret, network, &bal.utxos, to, amount, rate)?;
    let what = label.unwrap_or("payment");
    let preview = json!({
        "from": from, "to": to.to_string(), "sats": signed.sent, "fee_sats": signed.fee,
        "change_sats": signed.change, "fee_rate": rate, "network": network,
    });
    if !confirm {
        return Ok((
            json!({ "preview": preview, "broadcast": false, "next": "Show this to the user. Run again with --confirm only after a clear yes." }),
            format!("Preview of {what}: {} sats to {to}, fee {} sats. Nothing sent. Add --confirm to send.", signed.sent, signed.fee),
        ));
    }
    let b = esplora
        .broadcast(&bitcoin::consensus::encode::serialize_hex(&signed.tx))
        .await?;
    Ok((
        json!({ "sent": preview, "broadcast": true, "txid": b.txid, "explorer": b.explorer_url }),
        format!(
            "Sent {} sats to {to}. txid {}\n{}",
            signed.sent, b.txid, b.explorer_url
        ),
    ))
}

// ---------- collateral ----------

struct LoadedContract {
    contract: Contract,
    file_tag: String,
}

fn load_contract(path: &PathBuf, require_complete: bool) -> Result<LoadedContract> {
    let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let contract = Contract::from_json(std::str::from_utf8(&bytes)?)?;
    let v = contract.verify(None)?;
    if !v.valid {
        bail!("contract file is not valid: {}", v.problems.join("; "));
    }
    if require_complete && !v.complete {
        bail!(
            "contract is missing {} signature(s); do not fund or spend until everyone has signed",
            v.missing.len()
        );
    }
    Ok(LoadedContract {
        contract,
        file_tag: spend::contract_file_tag(&bytes),
    })
}

pub async fn collateral(cmd: CollateralCmd, esplora_url: Option<&str>) -> Result<Out> {
    match cmd {
        CollateralCmd::Status { contract } => {
            let c = load_contract(&contract, false)?.contract;
            let col = &c.body.collateral;
            let b = Esplora::new(&col.network, esplora_url)?
                .balance(&col.multisig_address)
                .await?;
            let signed = c.verify(None)?.complete;
            Ok((
                json!({ "address": col.multisig_address, "network": col.network, "confirmed_sats": b.confirmed,
                        "unconfirmed_sats": b.unconfirmed, "utxos": b.utxos, "contract_fully_signed": signed }),
                format!(
                    "{}\nconfirmed: {} sats\nunconfirmed: {} sats\ncontract fully signed: {signed}",
                    col.multisig_address, b.confirmed, b.unconfirmed
                ),
            ))
        }
        CollateralCmd::Deposit {
            contract,
            amount,
            fee_rate,
            confirm,
        } => {
            let c = load_contract(&contract, true)?.contract;
            let col = &c.body.collateral;
            let id = identity::load()?;
            let to = wallet::parse_address(&col.multisig_address, &col.network)?;
            send_from_wallet(
                &id.secret_bytes(),
                &col.network,
                esplora_url,
                &to,
                SendAmount::Sats(amount),
                fee_rate,
                confirm,
                Some("collateral deposit"),
            )
            .await
        }
    }
}

// ---------- spend ----------

fn summary_text(s: &Summary) -> String {
    let mut t = String::new();
    for o in &s.outputs {
        t.push_str(&format!("  pays {} sats to {}\n", o.sats, o.address));
    }
    t.push_str(&format!(
        "  fee {} sats (collateral {} sats)\n",
        s.fee_sats, s.inputs_sats
    ));
    if s.lock_time != 0 {
        t.push_str(&format!("  locked until {}\n", s.lock_time));
    }
    for p in &s.paths {
        t.push_str(&format!(
            "  path {} keys, signed by {}\n",
            p.keys.len(),
            p.signed_by.len()
        ));
    }
    t
}

fn named(s: &Summary) -> Value {
    let mut v = serde_json::to_value(s).unwrap();
    if let Some(paths) = v["paths"].as_array_mut() {
        for p in paths {
            for field in ["keys", "signed_by"] {
                if let Some(keys) = p[field].as_array_mut() {
                    for k in keys {
                        if let Some(hex) = k.as_str() {
                            *k = json!(to_npub(hex).unwrap_or_else(|_| hex.to_string()));
                        }
                    }
                }
            }
        }
    }
    v
}

struct Proposal {
    event_id: EventId,
    author: String,
    created_at: u64,
    metas: Vec<PsbtMetadata>,
    summary: Summary,
    /// Ids of every copy of this proposal (kinds 26980 and 1972).
    aliases: Vec<EventId>,
}

async fn proposals(relays: &Relays, lc: &LoadedContract) -> Result<Vec<Proposal>> {
    let filter = Filter::new()
        .kinds([
            Kind::Custom(KIND_SPEND_REQUEST),
            Kind::Custom(KIND_SPEND_REQUEST_STORED),
        ])
        .custom_tag(
            SingleLetterTag::from_char('h').unwrap(),
            lc.file_tag.clone(),
        );
    let mut events = relays.fetch(filter, Duration::from_secs(6)).await?;
    // Newest first; for the same proposal, the stored copy (1972) first, so its
    // id, the one `spend start` prints, is the one listed.
    events.sort_by_key(|e| {
        (
            std::cmp::Reverse(e.created_at),
            e.kind != Kind::Custom(KIND_SPEND_REQUEST_STORED),
        )
    });
    let parties = lc.contract.body.signers();
    let mut out: Vec<Proposal> = Vec::new();
    let mut seen = std::collections::BTreeMap::new();
    for e in events {
        // The same proposal arrives as kind 26980 and 1972 (some relays keep both).
        if let Some(&i) = seen.get(&(e.pubkey, e.content.clone())) {
            let p: &mut Proposal = &mut out[i];
            p.aliases.push(e.id);
            continue;
        }
        let author = e.pubkey.to_hex();
        if !parties.contains(&author) {
            continue;
        }
        let Ok(payload) = serde_json::from_str::<SpendRequestPayload>(&e.content) else {
            continue;
        };
        let Ok(summary) = spend::summarize(&lc.contract.body, &payload.psbts_metadata) else {
            continue;
        };
        seen.insert((e.pubkey, e.content.clone()), out.len());
        out.push(Proposal {
            event_id: e.id,
            author,
            created_at: e.created_at.as_secs(),
            metas: payload.psbts_metadata,
            summary,
            aliases: vec![e.id],
        });
    }
    Ok(out)
}

/// Reads the web app's copy format (an array) or a full payload object.
fn read_metas(path: &PathBuf) -> Result<Vec<PsbtMetadata>> {
    let text =
        fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    if let Ok(list) = serde_json::from_str::<Vec<PsbtMetadata>>(&text) {
        return Ok(list);
    }
    Ok(serde_json::from_str::<SpendRequestPayload>(&text)
        .context("not a PSBT list")?
        .psbts_metadata)
}

fn write_metas(path: &Option<PathBuf>, metas: &[PsbtMetadata]) -> Result<()> {
    if let Some(p) = path {
        fs::write(p, serde_json::to_string(metas)?)?;
    }
    Ok(())
}

fn pick<'a>(list: &'a [Proposal], event: &Option<String>) -> Result<&'a Proposal> {
    match event {
        Some(e) => {
            let id = crate::parse_event_id(e)?;
            list.iter()
                .find(|p| p.aliases.contains(&id))
                .ok_or_else(|| anyhow!("proposal {e} not found"))
        }
        None => {
            let first = list.first().ok_or_else(|| anyhow!("no spend proposals for this contract yet. Every party must use the exact same contract file"))?;
            let same = |p: &Proposal| {
                p.summary
                    .outputs
                    .iter()
                    .map(|o| (&o.address, o.sats))
                    .eq(first.summary.outputs.iter().map(|o| (&o.address, o.sats)))
                    && p.summary.lock_time == first.summary.lock_time
            };
            if !list.iter().all(same) {
                bail!("there are proposals with different payouts; run `pls spend list` and pass --event to choose one");
            }
            // Same payout everywhere: take the one furthest along.
            let signatures = |p: &Proposal| {
                p.summary
                    .paths
                    .iter()
                    .map(|x| x.signed_by.len())
                    .sum::<usize>()
            };
            Ok(list
                .iter()
                .min_by_key(|p| {
                    (
                        p.summary.paths.len(),
                        std::cmp::Reverse(signatures(p)),
                        std::cmp::Reverse(p.created_at),
                    )
                })
                .unwrap())
        }
    }
}

/// Publishes both copies. Returns the stored copy's id (the one others can fetch later).
async fn publish_proposal(
    relays: &Relays,
    me: &Keys,
    lc: &LoadedContract,
    metas: Vec<PsbtMetadata>,
) -> Result<(EventId, Value)> {
    let [live, stored] = protocol::build_spend_request(
        me,
        &lc.file_tag,
        &SpendRequestPayload {
            psbts_metadata: metas,
        },
    )?;
    let sent = relays.publish(&stored).await?;
    // Best effort: only reaches web app users who are online right now.
    let _ = relays.publish(&live).await;
    Ok((stored.id, sent))
}

pub async fn spend(cmd: SpendCmd, relay_urls: &[String], esplora_url: Option<&str>) -> Result<Out> {
    match cmd {
        SpendCmd::Start {
            contract,
            pay,
            rest_to,
            fee_rate,
            max_fee_percent,
            locktime_days,
            out,
            no_publish,
            confirm,
        } => {
            let lc = load_contract(&contract, true)?;
            let col = lc.contract.body.collateral.clone();
            let id = identity::load()?;
            let esplora = Esplora::new(&col.network, esplora_url)?;
            let utxos = esplora.balance(&col.multisig_address).await?.utxos;
            let pay = pay
                .iter()
                .map(|p| {
                    let (a, v) = p
                        .rsplit_once(':')
                        .ok_or_else(|| anyhow!("--pay wants ADDRESS:SATS, got {p}"))?;
                    Ok((
                        wallet::parse_address(a, &col.network)?,
                        v.parse::<u64>().context("sats")?,
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            let rest_to = rest_to
                .map(|a| wallet::parse_address(&a, &col.network))
                .transpose()?;
            let rate = match fee_rate {
                Some(r) => r,
                None => esplora.fee_rate(6).await?,
            };
            let lock_time = locktime_days
                .map(|d| {
                    let t = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as u32
                        + d * 86_400;
                    bitcoin::absolute::LockTime::from_time(t).map_err(|e| anyhow!("locktime: {e}"))
                })
                .transpose()?;
            let metas = spend::start(
                &lc.contract.body,
                &id.secret_bytes(),
                &utxos,
                &Plan {
                    pay,
                    rest_to,
                    fee_rate: rate,
                    lock_time,
                    max_fee_percent,
                },
            )?;
            let summary = spend::summarize(&lc.contract.body, &metas)?;
            if !confirm {
                return Ok((
                    json!({ "preview": named(&summary), "published": false, "next": "Show this to the user. Run again with --confirm only after a clear yes." }),
                    format!(
                        "Preview, nothing published:\n{}Add --confirm to sign and publish.",
                        summary_text(&summary)
                    ),
                ));
            }
            write_metas(&out, &metas)?;
            if no_publish {
                return Ok((
                    json!({ "published": false, "saved_to": out, "proposal": named(&summary) }),
                    format!(
                        "Signed, not published. Send the file to the others.\n{}",
                        summary_text(&summary)
                    ),
                ));
            }
            let relays = Relays::connect(relay_urls).await?;
            let res = publish_proposal(&relays, &id.keys, &lc, metas).await;
            relays.close().await;
            let (eid, sent) = res?;
            Ok((
                json!({ "event_id": eid.to_hex(), "proposal": named(&summary), "sent": sent,
                        "next": "Ask the other party (to settle) or the arbitrators (in a dispute) to run `pls spend sign`." }),
                format!(
                    "Proposal published: {}\n{}The others sign with: pls spend sign <contract>",
                    eid.to_hex(),
                    summary_text(&summary)
                ),
            ))
        }
        SpendCmd::List { contract } => {
            let lc = load_contract(&contract, false)?;
            let relays = Relays::connect(relay_urls).await?;
            let res = proposals(&relays, &lc).await;
            relays.close().await;
            let list = res?;
            let data: Vec<Value> = list
                .iter()
                .map(|p| json!({ "event_id": p.event_id.to_hex(), "author": to_npub(&p.author).unwrap_or_default(), "created_at": p.created_at, "summary": named(&p.summary) }))
                .collect();
            let text = if list.is_empty() {
                "No spend proposals yet.".to_string()
            } else {
                list.iter()
                    .map(|p| {
                        format!(
                            "{} by {}\n{}",
                            p.event_id.to_hex(),
                            to_npub(&p.author).unwrap_or_default(),
                            summary_text(&p.summary)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            Ok((json!({ "proposals": data }), text))
        }
        SpendCmd::Sign {
            contract,
            event,
            file,
            out,
            max_fee_percent,
            no_publish,
            confirm,
        } => {
            let lc = load_contract(&contract, true)?;
            let id = identity::load()?;
            let relays = Relays::connect(relay_urls).await?;
            let res = async {
                let (source, metas) = match &file {
                    Some(f) => (f.display().to_string(), read_metas(f)?),
                    None => {
                        let list = proposals(&relays, &lc).await?;
                        let p = pick(&list, &event)?;
                        (p.event_id.to_hex(), p.metas.clone())
                    }
                };
                let signed = spend::continue_sign(
                    &lc.contract.body,
                    &id.secret_bytes(),
                    &metas,
                    max_fee_percent,
                )?;
                let after = spend::summarize(&lc.contract.body, &signed)?;
                if !confirm {
                    return Ok((
                        json!({ "preview": named(&after), "from_proposal": source, "would_complete": after.complete, "published": false,
                                "next": "Show this to the user. Run again with --confirm only after a clear yes." }),
                        format!("Preview, nothing signed or sent:\n{}{}Add --confirm to sign.", summary_text(&after),
                            if after.complete { "Your signature completes it: it will be broadcast.\n" } else { "" }),
                    ));
                }
                write_metas(&out, &signed)?;
                if after.complete {
                    let tx = spend::finalize(&lc.contract.body, &signed)?;
                    let esplora = Esplora::new(&lc.contract.body.collateral.network, esplora_url)?;
                    let b = esplora.broadcast(&bitcoin::consensus::encode::serialize_hex(&tx)).await?;
                    // Publish the final set too, so anyone can re-broadcast.
                    if !no_publish {
                        let _ = publish_proposal(&relays, &id.keys, &lc, signed).await;
                    }
                    return Ok((
                        json!({ "broadcast": true, "txid": b.txid, "explorer": b.explorer_url, "spend": named(&after) }),
                        format!("Collateral spent. txid {}\n{}\n{}", b.txid, b.explorer_url, summary_text(&after)),
                    ));
                }
                if no_publish {
                    return Ok((
                        json!({ "broadcast": false, "published": false, "saved_to": out, "proposal": named(&after) }),
                        format!("Signed, not published. More signatures needed.\n{}", summary_text(&after)),
                    ));
                }
                let (eid, sent) = publish_proposal(&relays, &id.keys, &lc, signed).await?;
                Ok((
                    json!({ "broadcast": false, "event_id": eid.to_hex(), "proposal": named(&after), "sent": sent,
                            "next": "More signatures are needed; the next signer runs `pls spend sign`." }),
                    format!("Signed and published {}. More signatures needed.\n{}", eid.to_hex(), summary_text(&after)),
                ))
            }
            .await;
            relays.close().await;
            res
        }
        SpendCmd::Broadcast {
            contract,
            event,
            file,
        } => {
            let lc = load_contract(&contract, true)?;
            let metas = match &file {
                Some(f) => read_metas(f)?,
                None => {
                    let relays = Relays::connect(relay_urls).await?;
                    let res = proposals(&relays, &lc).await;
                    relays.close().await;
                    let list = res?;
                    let p = match &event {
                        Some(_) => pick(&list, &event)?,
                        None => list
                            .iter()
                            .find(|p| p.summary.complete)
                            .ok_or_else(|| anyhow!("no fully signed proposal yet"))?,
                    };
                    p.metas.clone()
                }
            };
            let tx = spend::finalize(&lc.contract.body, &metas)?;
            let esplora = Esplora::new(&lc.contract.body.collateral.network, esplora_url)?;
            let b = esplora
                .broadcast(&bitcoin::consensus::encode::serialize_hex(&tx))
                .await?;
            Ok((
                json!({ "txid": b.txid, "explorer": b.explorer_url }),
                format!("Broadcast. txid {}", b.txid),
            ))
        }
    }
}

// ---------- web of trust ----------

pub async fn wot(cmd: WotCmd, relay_urls: &[String]) -> Result<Out> {
    match cmd {
        WotCmd::Rate {
            to,
            positive,
            done_business,
            text,
        } => {
            let id = identity::load()?;
            let to_hex = normalize_pubkey(&to)?;
            if to_hex == id.pubkey_hex() {
                bail!("you cannot rate yourself");
            }
            let event = protocol::build_rating(&id.keys, &to_hex, positive, done_business, &text)?;
            let relays = Relays::connect(relay_urls).await?;
            let res = relays.publish(&event).await;
            relays.close().await;
            let sent = res?;
            Ok((
                json!({ "event_id": event.id.to_hex(), "to": to_npub(&to_hex)?, "positive": positive, "sent": sent }),
                format!(
                    "Rated {} {}.",
                    to_npub(&to_hex)?,
                    if positive { "positive" } else { "negative" }
                ),
            ))
        }
        WotCmd::Show { who, to } => {
            let target = who.or(to).expect("clap enforces who or --to");
            let hex = normalize_pubkey(&target)?;
            let filter = Filter::new()
                .kind(Kind::Custom(KIND_WOT_RATING))
                .custom_tag(SingleLetterTag::from_char('l').unwrap(), WOT_LABEL)
                .custom_tag(
                    SingleLetterTag::from_char('d').unwrap(),
                    protocol::wot_d_tag(&hex),
                );
            let relays = Relays::connect(relay_urls).await?;
            let res = relays.fetch(filter, Duration::from_secs(6)).await;
            relays.close().await;
            let mut events = res?;
            events.sort_by_key(|e| std::cmp::Reverse(e.created_at));
            // Keep the newest rating per author.
            let mut seen = std::collections::BTreeSet::new();
            let ratings: Vec<_> = events
                .iter()
                .filter_map(|e| protocol::open_rating(e).map(|r| (e, r)))
                .filter(|(_, r)| r.to == hex && seen.insert(r.from.clone()))
                .collect();
            let pos = ratings.iter().filter(|(_, r)| r.score).count();
            let list: Vec<Value> = ratings
                .iter()
                .map(|(e, r)| json!({ "from": to_npub(&r.from).unwrap_or_default(), "positive": r.score, "done_business": r.business_already_done, "text": r.description, "created_at": e.created_at.as_secs() }))
                .collect();
            Ok((
                json!({ "who": to_npub(&hex)?, "positive": pos, "negative": ratings.len() - pos, "ratings": list }),
                format!(
                    "{}: {} positive, {} negative",
                    to_npub(&hex)?,
                    pos,
                    ratings.len() - pos
                ),
            ))
        }
    }
}
