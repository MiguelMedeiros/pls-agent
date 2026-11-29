//! `pls`: Private Law Society contracts from the command line.
//!
//! Every command accepts `--json` and then prints one JSON object on stdout,
//! so an AI agent can drive the whole flow. Errors in JSON mode are
//! `{"ok": false, "error": "..."}` with exit code 1.

mod demo;
mod esplora;
mod flow;
mod identity;
mod money;
mod relay;
mod social;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use nostr_sdk::prelude::{EventId, ToBech32};
use pls_core::contract::{Contract, NewContract, UnsignedContract};
use pls_core::keys::{encode_hex, to_npub};
use pls_core::protocol::WEB_JOIN_URL;
use pls_core::{hash, multisig};
use serde_json::{json, Value};

#[derive(Parser)]
#[command(
    name = "pls",
    version,
    about = "Private Law Society contracts: Bitcoin collateral, chosen arbitrators, Nostr coordination"
)]
struct Cli {
    /// Print one JSON object on stdout (for scripts and AI agents).
    #[arg(long, global = true)]
    json: bool,

    /// Folder for your key and inbox. Defaults to ~/.pls. Use separate folders to run multiple personas.
    #[arg(long, global = true, env = "PLS_HOME")]
    home: Option<PathBuf>,

    /// Nostr relay to use; repeat for more. Defaults to the web app's relays.
    #[arg(
        long = "relay",
        global = true,
        env = "PLS_RELAYS",
        value_delimiter = ','
    )]
    relays: Vec<String>,

    /// Esplora API URL. Defaults to public explorers with automatic fallback.
    #[arg(long, global = true, env = "PLS_ESPLORA")]
    esplora: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a complete 3-party practice deal (You, Ana, and Leo) in seconds, no counterparty needed.
    Demo(demo::DemoArgs),
    /// Your identity: one key for Nostr, signing and collateral (override secret via $PLS_NSEC).
    #[command(subcommand)]
    Keys(KeysCmd),
    /// The contract document (any file: txt, pdf...).
    #[command(subcommand)]
    Doc(DocCmd),
    /// Create, sign and check contracts.
    #[command(subcommand)]
    Contract(ContractCmd),
    /// Your own Bitcoin address, to receive coins and fund collateral.
    #[command(subcommand)]
    Wallet(money::WalletCmd),
    /// A contract's collateral: balance and deposit.
    #[command(subcommand)]
    Collateral(money::CollateralCmd),
    /// Move the collateral: settle (both clients) or resolve a dispute (one client + arbitrators).
    #[command(subcommand)]
    Spend(money::SpendCmd),
    /// Web of Trust: rate people and read their reputation.
    #[command(subcommand)]
    Wot(money::WotCmd),
    /// Encrypted messages with attachments, to send documents and contract files.
    #[command(subcommand)]
    Msg(social::MsgCmd),
    /// Marketplace: offers, requests and arbitrators (NIP-99 listings).
    #[command(subcommand)]
    Market(social::MarketCmd),
}

#[derive(Subcommand)]
enum KeysCmd {
    /// Show your existing key, or create a new 12-word key if none exists yet.
    Init,
    /// Create a new key from a fresh 12-word mnemonic.
    New {
        #[arg(long)]
        force: bool,
    },
    /// Import a mnemonic, nsec or hex secret, read from stdin.
    Import {
        #[arg(long)]
        force: bool,
    },
    /// Show your public key (safe to share).
    Show,
    /// Print your secret words or nsec. Only for the user to write down.
    Backup {
        /// Required: confirms the secret will be shown on screen.
        #[arg(long)]
        reveal: bool,
    },
}

#[derive(Subcommand)]
enum DocCmd {
    /// SHA-256 of the document, as stored in the contract.
    Hash { file: PathBuf },
}

#[derive(Args)]
struct Terms {
    /// The contract document.
    #[arg(long)]
    document: PathBuf,
    /// A client (party): npub or hex. Give exactly two.
    #[arg(long = "client", required = true, num_args = 1)]
    clients: Vec<String>,
    /// An arbitrator: npub or hex. Give one or more.
    #[arg(long = "arbitrator", required = true, num_args = 1)]
    arbitrators: Vec<String>,
    /// How many arbitrators must join one client to move the collateral.
    #[arg(long)]
    quorum: u32,
    /// bitcoin_testnet (default, web-app compatible), bitcoin_signet (Mutinynet, 30s blocks), bitcoin, or bitcoin_regtest.
    #[arg(long, default_value = "bitcoin_testnet")]
    network: String,
}

#[derive(Subcommand)]
enum ContractCmd {
    /// Build an unsigned contract file offline.
    New {
        #[command(flatten)]
        terms: Terms,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Add your signature to a contract file.
    Sign {
        file: PathBuf,
        /// Write here instead of updating the file in place.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Check a contract file: address, document and every signature.
    Verify {
        file: PathBuf,
        #[arg(long)]
        document: Option<PathBuf>,
    },
    /// Show the collateral address for some terms.
    Address {
        #[command(flatten)]
        terms: Terms,
    },
    /// Publish a contract request on Nostr for the parties to sign.
    Request {
        #[command(flatten)]
        terms: Terms,
        /// Go ahead even if the collateral address already holds coins.
        #[arg(long)]
        shared_address: bool,
    },
    /// Fetch a request and its signatures from Nostr.
    Fetch {
        /// Event id from `pls contract request` or the web app's join link.
        #[arg(long)]
        event: String,
        #[arg(long)]
        document: PathBuf,
        /// Save the contract, once every party has signed. This is the file
        /// everyone must keep: spends are matched by its exact bytes.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Save to --out even if signatures are missing.
        #[arg(long)]
        incomplete: bool,
        /// Keep checking for up to this many seconds until every party has signed.
        #[arg(long, default_value_t = 0)]
        wait: u64,
    },
    /// Sign a request and send your signature to every party.
    Approve {
        #[arg(long)]
        event: String,
        #[arg(long)]
        document: PathBuf,
        /// Go ahead even if the collateral address already holds coins.
        #[arg(long)]
        shared_address: bool,
    },
}

/// What a command returns: data for `--json`, text for people.
struct Output {
    data: Value,
    text: String,
}

fn out(data: Value, text: impl Into<String>) -> Result<Output> {
    Ok(Output {
        data,
        text: text.into(),
    })
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let json = cli.json;
    match run(cli).await {
        Ok(o) => {
            if json {
                let mut data = o.data;
                if let Value::Object(map) = &mut data {
                    map.insert("ok".into(), Value::Bool(true));
                }
                println!("{}", serde_json::to_string_pretty(&data).unwrap());
            } else {
                println!("{}", o.text);
            }
        }
        Err(e) => {
            if json {
                println!("{}", json!({ "ok": false, "error": format!("{e:#}") }));
            } else {
                eprintln!("error: {e:#}");
            }
            std::process::exit(1);
        }
    }
}

async fn run(cli: Cli) -> Result<Output> {
    if let Some(h) = cli.home {
        identity::set_home(h);
    }
    match cli.command {
        Command::Demo(args) => demo::run(args, &cli.relays, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Keys(cmd) => keys(cmd),
        Command::Doc(DocCmd::Hash { file }) => {
            let h = file_hash(&file)?;
            out(json!({ "file": file, "fileHash": h }), h)
        }
        Command::Contract(cmd) => contract(cmd, &cli.relays, cli.esplora.as_deref()).await,
        Command::Wallet(cmd) => money::wallet(cmd, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Collateral(cmd) => money::collateral(cmd, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Spend(cmd) => money::spend(cmd, &cli.relays, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Wot(cmd) => money::wot(cmd, &cli.relays)
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Msg(cmd) => social::msg(cmd, &cli.relays)
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Market(cmd) => social::market(cmd, &cli.relays)
            .await
            .map(|(d, t)| Output { data: d, text: t }),
    }
}

fn keys(cmd: KeysCmd) -> Result<Output> {
    match cmd {
        KeysCmd::Init => match identity::load() {
            Ok(id) => {
                let pk = id.pubkey_hex();
                out(
                    json!({
                        "created": false,
                        "pubkey": pk,
                        "npub": to_npub(&pk)?,
                        "home": identity::home()?,
                        "next": "Existing key loaded. If the user has not backed it up yet, tell them to run `pls keys backup --reveal` in their own terminal."
                    }),
                    format!(
                        "Existing key loaded.\nnpub: {}\nhex:  {}",
                        to_npub(&pk)?,
                        pk
                    ),
                )
            }
            Err(_) => {
                let id = identity::generate()?;
                let path = identity::save(&id, false)?;
                let pk = id.pubkey_hex();
                out(
                    json!({
                        "created": true,
                        "pubkey": pk,
                        "npub": to_npub(&pk)?,
                        "saved_to": path,
                        "next": "Ask the user to run `pls keys backup --reveal` in their own terminal and write the 12 words down."
                    }),
                    format!(
                        "New key saved to {}\nnpub: {}\nBack it up now: pls keys backup --reveal",
                        path.display(),
                        to_npub(&pk)?
                    ),
                )
            }
        },
        KeysCmd::New { force } => {
            let id = identity::generate()?;
            let path = identity::save(&id, force)?;
            let pk = id.pubkey_hex();
            out(
                json!({ "pubkey": pk, "npub": to_npub(&pk)?, "saved_to": path,
                        "next": "Ask the user to run `pls keys backup --reveal` in their own terminal and write the words down." }),
                format!(
                    "New key saved to {}\nnpub: {}\nBack it up now: pls keys backup --reveal",
                    path.display(),
                    to_npub(&pk)?
                ),
            )
        }
        KeysCmd::Import { force } => {
            let mut secret = String::new();
            std::io::stdin().read_to_string(&mut secret)?;
            let id = identity::from_secret(&secret)?;
            let path = identity::save(&id, force)?;
            let pk = id.pubkey_hex();
            out(
                json!({ "pubkey": pk, "npub": to_npub(&pk)?, "saved_to": path }),
                format!(
                    "Key imported to {}\nnpub: {}",
                    path.display(),
                    to_npub(&pk)?
                ),
            )
        }
        KeysCmd::Show => {
            let id = identity::load()?;
            let pk = id.pubkey_hex();
            out(
                json!({ "pubkey": pk, "npub": to_npub(&pk)?, "home": identity::home()? }),
                format!("npub: {}\nhex:  {}", to_npub(&pk)?, pk),
            )
        }
        KeysCmd::Backup { reveal } => {
            if !reveal {
                bail!("this prints your secret; run `pls keys backup --reveal` yourself, never paste the output into a chat");
            }
            let id = identity::load()?;
            let nsec = id.keys.secret_key().to_bech32()?;
            out(
                json!({ "mnemonic": id.mnemonic, "nsec": nsec }),
                match &id.mnemonic {
                    Some(m) => format!(
                        "Write these 12 recovery words down and keep them offline:\n\n{m}\n\nSecret key for Nostr web apps (such as pls-bjp): {nsec}\n"
                    ),
                    None => format!("This key has no mnemonic. Keep this offline:\n\n{nsec}\n"),
                },
            )
        }
    }
}

/// Contracts with the same clients, arbitrators and quorum share one collateral
/// address (the document is not part of it). If that address already holds
/// coins, another contract is still open there, and a spend from either would
/// take both. Refuses unless `allow`; returns a warning when it cannot check.
async fn guard_shared_address(
    network: &str,
    address: &str,
    esplora: Option<&str>,
    allow: bool,
) -> Result<Option<String>> {
    if allow {
        return Ok(None);
    }
    let checked = async {
        esplora::Esplora::new(network, esplora)?
            .balance(address)
            .await
    }
    .await;
    match checked {
        Ok(b) if b.confirmed + b.unconfirmed > 0 => anyhow::bail!(
            "the collateral address {address} already holds {} sats, probably from another open contract with the same \
             clients, arbitrators and quorum. Those contracts share one address, so a spend from either would take both. \
             Settle the other contract first, or change an arbitrator or the quorum. Pass --shared-address to go ahead anyway",
            b.confirmed + b.unconfirmed
        ),
        Ok(_) => Ok(None),
        Err(e) => Ok(Some(format!("could not check whether the collateral address is already in use: {e:#}"))),
    }
}

async fn contract(
    cmd: ContractCmd,
    relays: &[String],
    esplora_url: Option<&str>,
) -> Result<Output> {
    match cmd {
        ContractCmd::New { terms, out: path } => {
            let c = terms_to_contract(&terms)?;
            let file = Contract {
                body: c,
                signatures: Default::default(),
            };
            let text = file.to_file_string()?;
            if let Some(p) = &path {
                fs::write(p, &text)?;
            }
            let digest = encode_hex(&file.body.digest()?);
            out(
                json!({ "contract": file, "digest": digest, "saved_to": path,
                        "multisigAddress": file.body.collateral.multisig_address }),
                match &path {
                    Some(p) => format!("Contract saved to {}\nCollateral address: {}\nEach party signs with: pls contract sign {}",
                        p.display(), file.body.collateral.multisig_address, p.display()),
                    None => text,
                },
            )
        }
        ContractCmd::Sign { file, out: path } => {
            let mut c = Contract::from_json(&fs::read_to_string(&file)?)?;
            let id = identity::load()?;
            let (me, sig) = c.body.sign(&id.secret_bytes())?;
            c.signatures.insert(me.clone(), sig.clone());
            let dest = path.unwrap_or(file);
            fs::write(&dest, c.to_file_string()?)?;
            let v = c.verify(None)?;
            out(
                json!({ "signer": me, "signature": sig, "saved_to": dest, "missing": v.missing, "complete": v.complete }),
                format!(
                    "Signed as {}. Still missing: {}",
                    to_npub(&me)?,
                    v.missing.len()
                ),
            )
        }
        ContractCmd::Verify { file, document } => {
            let c = Contract::from_json(&fs::read_to_string(&file)?)?;
            let doc_hash = document.as_deref().map(file_hash).transpose()?;
            let v = c.verify(doc_hash.as_deref())?;
            if !v.valid {
                bail!("contract is not valid: {}", v.problems.join("; "));
            }
            let text = format!(
                "valid: {}\ncomplete: {}\nsigned: {}/{}\nproblems: none",
                v.valid,
                v.complete,
                v.signed.len(),
                v.signed.len() + v.missing.len() + v.invalid.len(),
            );
            out(serde_json::to_value(&v)?, text)
        }
        ContractCmd::Address { terms } => {
            let c = terms_to_contract(&terms)?;
            let a = c.collateral.multisig_address;
            out(
                json!({ "multisigAddress": a, "network": c.collateral.network }),
                a,
            )
        }
        ContractCmd::Request {
            terms,
            shared_address,
        } => {
            let c = terms_to_contract(&terms)?;
            let warning = guard_shared_address(
                &c.collateral.network,
                &c.collateral.multisig_address,
                esplora_url,
                shared_address,
            )
            .await?;
            let relays = relay::Relays::connect(relays).await?;
            let res = flow::request(&relays, &c).await;
            relays.close().await;
            let (id, sent) = res?;
            let link = format!("{WEB_JOIN_URL}{}", id.to_hex());
            out(
                json!({ "event_id": id.to_hex(), "join_url": link, "sent": sent, "warning": warning,
                        "multisigAddress": c.collateral.multisig_address, "contract": c,
                        "next": "Send every party the event id and the exact document file. Each runs `pls contract approve` or opens join_url." }),
                format!("Request published.\nEvent id: {}\nWeb link: {}\nSend each party this id and the exact document file.", id.to_hex(), link),
            )
        }
        ContractCmd::Fetch {
            event,
            document,
            out: path,
            incomplete,
            wait,
        } => {
            let id = identity::load()?;
            let event_id = parse_event_id(&event)?;
            let h = file_hash(&document)?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(wait);
            let relays = relay::Relays::connect(relays).await?;
            let res = async {
                loop {
                    let f = flow::fetch(&relays, &id, &event_id, &h).await?;
                    let file = Contract {
                        body: f.contract.clone(),
                        signatures: f.signatures.clone(),
                    };
                    let v = file.verify(Some(&h))?;
                    if v.complete || std::time::Instant::now() >= deadline {
                        return anyhow::Ok((f, file, v));
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                }
            }
            .await;
            relays.close().await;
            let (f, file, v) = res?;
            let path = match path {
                Some(p) if v.complete || incomplete => {
                    fs::write(&p, file.to_file_string()?)?;
                    Some(p)
                }
                Some(_) => {
                    eprintln!(
                        "not saved: still waiting for {} signature(s); run fetch again later",
                        v.missing.len()
                    );
                    None
                }
                None => None,
            };
            let next = if v.complete {
                "Every party signed. Keep the saved file exactly as it is; compare `pls doc hash` of it with the other parties."
            } else {
                "Not every party has signed yet. Ask the missing ones to run `pls contract approve`, then fetch again (use --wait)."
            };
            out(
                json!({ "complete": v.complete, "saved": path.is_some(), "saved_to": path, "missing": v.missing, "next": next,
                        "contract": file, "verification": v, "bad_signatures": f.bad_signatures }),
                format!(
                    "Collateral: {} on {} ({} of {} arbitrators with one client)\nSigned: {}\nMissing: {}",
                    file.body.collateral.multisig_address, file.body.collateral.network,
                    file.body.collateral.arbitrators_quorum, file.body.document.pubkeys.arbitrators.len(),
                    v.signed.len(), v.missing.len()
                ),
            )
        }
        ContractCmd::Approve {
            event,
            document,
            shared_address,
        } => {
            let id = identity::load()?;
            let event_id = parse_event_id(&event)?;
            let h = file_hash(&document)?;
            let relays = relay::Relays::connect(relays).await?;
            let res = async {
                let f = flow::fetch(&relays, &id, &event_id, &h).await?;
                let col = &f.contract.collateral;
                let warning = guard_shared_address(
                    &col.network,
                    &col.multisig_address,
                    esplora_url,
                    shared_address,
                )
                .await?;
                let mut sent = flow::approve(&relays, &id, &event_id, &f.contract).await?;
                sent["warning"] = json!(warning);
                anyhow::Ok(sent)
            }
            .await;
            relays.close().await;
            let sent = res?;
            let n = sent["delivered_to"].as_u64().unwrap_or(0);
            out(sent, format!("Signature delivered to all {n} parties."))
        }
    }
}

fn terms_to_contract(t: &Terms) -> Result<UnsignedContract> {
    if !multisig::NETWORKS.contains(&t.network.as_str()) {
        multisig::btc_network(&t.network)?;
    }
    UnsignedContract::new(NewContract {
        file_hash: file_hash(&t.document)?,
        clients: t.clients.clone(),
        arbitrators: t.arbitrators.clone(),
        quorum: t.quorum,
        network: t.network.clone(),
    })
}

pub(crate) fn file_hash(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    Ok(encode_hex(&hash::hash_bytes(&bytes)))
}

/// Accepts a hex id, `note1`/`nevent1`, or a web join link.
pub(crate) fn parse_event_id(input: &str) -> Result<EventId> {
    let s = input.trim();
    let s = s.rsplit("eventId=").next().unwrap_or(s);
    EventId::parse(s).with_context(|| format!("not an event id: {input}"))
}
