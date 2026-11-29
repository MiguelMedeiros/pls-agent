//! `pls`: Private Law Society contracts from the command line.
//!
//! Every command accepts `--json` and then prints one JSON object on stdout,
//! so an AI agent can drive the whole flow. Errors in JSON mode are
//! `{"ok": false, "error": "..."}` with exit code 1.

mod demo;
mod esplora;
mod flow;
mod ghostly;
mod identity;
mod money;
mod onboarding;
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

    /// Coordination transport: nostr (default) or ghostly (WISP 208 E2EE cards & buttons).
    #[arg(
        long = "transport",
        visible_alias = "via",
        global = true,
        default_value = "nostr",
        env = "PLS_TRANSPORT"
    )]
    transport: String,

    /// Ghostly 1:1 chat or 3-party group id when using `--via ghostly`.
    #[arg(long, global = true, env = "PLS_GHOSTLY_CHAT")]
    chat: Option<String>,

    /// Dedicated 1:1 Ghostly chat with the human owner for WISP 406 spend/sign confirmation.
    #[arg(long, global = true, env = "PLS_OWNER_CHAT")]
    owner_chat: Option<String>,

    /// Sats threshold below which `--owner-chat` auto-approves without prompting (default 0: always prompt).
    #[arg(
        long,
        global = true,
        default_value_t = 0,
        env = "PLS_AUTO_APPROVE_SATS"
    )]
    auto_approve_sats: u64,

    /// Seconds to wait for owner WISP 406 button press in `--owner-chat` (0 returns pending_owner_approval).
    #[arg(
        long,
        global = true,
        default_value_t = 120,
        env = "PLS_APPROVAL_TIMEOUT"
    )]
    approval_timeout: u64,

    /// Path to the `ghostly` CLI binary.
    #[arg(long, global = true, default_value = "ghostly", env = "GHOSTLY_BIN")]
    ghostly_bin: String,

    /// Ghostly profile name passed as `--profile` to `ghostly`.
    #[arg(long, global = true, env = "GHOSTLY_PROFILE")]
    ghostly_profile: Option<String>,

    /// Ghostly home directory passed as `--home` to `ghostly`.
    #[arg(long, global = true, env = "GHOSTLY_HOME")]
    ghostly_home: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check setup readiness, auto-detect Ghostly P2P, and optionally initialize your key (`--init`).
    Status(onboarding::StatusArgs),
    /// Generate a zero-jargon invite message + AI prompt to forward on any chat app (WhatsApp, Telegram, Ghostly, email).
    Invite(onboarding::InviteArgs),
    /// Run a complete 3-party practice deal (You, Ana, and Leo) in seconds, no counterparty needed.
    Demo(demo::DemoArgs),
    /// Propose a WISP 208 2-of-3 Taproot escrow card + Join buttons in a Ghostly chat or group.
    Propose(ghostly::ProposeArgs),
    /// Join a Ghostly escrow as Seller or Arbitrator, verify the Taproot safe locally, and sign.
    Join(ghostly::JoinArgs),
    /// Fund a verified Ghostly 2-of-3 Taproot escrow safe (Testnet/Signet only).
    Fund(ghostly::FundArgs),
    /// Watch Esplora confirmations and WISP 406 button presses, updating the Ghostly card in place.
    Watch(ghostly::WatchArgs),
    /// Cooperatively release Ghostly escrow collateral to Seller (1/2 propose or 2/2 broadcast).
    Release(ghostly::ReleaseArgs),
    /// Cooperatively refund Ghostly escrow collateral to Buyer (1/2 propose or 2/2 broadcast).
    Refund(ghostly::RefundArgs),
    /// Open a Ghostly escrow dispute with SHA-256 pinned evidence attachments.
    Dispute(ghostly::DisputeArgs),
    /// Arbitrate a disputed Ghostly escrow (award Buyer, award Seller, or custom split).
    Arbitrate(ghostly::ArbitrateArgs),
    /// Internal loopback Ghostly CLI simulator used by `pls demo --via ghostly`.
    #[command(name = "__mock-ghostly", hide = true)]
    MockGhostly {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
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
    let raw_argv: Vec<String> = std::env::args().collect();
    if raw_argv.get(1).map(|s| s.as_str()) == Some("__mock-ghostly") {
        match ghostly::mock_ghostly_exec(&raw_argv[2..]) {
            Ok(v) => println!("{}", serde_json::to_string(&v).unwrap()),
            Err(e) => {
                println!(
                    "{}",
                    json!({ "error": { "code": "bad_request", "message": format!("{e:#}") } })
                );
                std::process::exit(1);
            }
        }
        return;
    }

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
    let transport = cli.transport.trim().to_ascii_lowercase();
    if !matches!(transport.as_str(), "nostr" | "ghostly") {
        bail!("unknown --transport / --via `{transport}`; expected `nostr` or `ghostly`");
    }
    let via_ghostly = transport == "ghostly";
    let gcfg = ghostly::GhostlyConfig {
        bin: cli.ghostly_bin,
        profile: cli.ghostly_profile,
        ghostly_home: cli.ghostly_home,
        chat: cli.chat,
        owner_chat: cli.owner_chat,
        auto_approve_sats: cli.auto_approve_sats,
        approval_timeout_secs: cli.approval_timeout,
    };

    match cli.command {
        Command::Status(args) => onboarding::status(args, via_ghostly, &gcfg)
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Invite(args) => onboarding::invite(args, &gcfg)
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Demo(args) => demo::run(
            args,
            via_ghostly,
            &gcfg,
            &cli.relays,
            cli.esplora.as_deref(),
        )
        .await
        .map(|(d, t)| Output { data: d, text: t }),
        Command::Propose(args) => ghostly::propose(args, &gcfg)
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Join(args) => ghostly::join(args, &gcfg, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Fund(args) => ghostly::fund(args, &gcfg, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Watch(args) => ghostly::watch(args, &gcfg, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Release(args) => ghostly::release(args, &gcfg, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Refund(args) => ghostly::refund(args, &gcfg, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Dispute(args) => ghostly::dispute(args, &gcfg)
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Arbitrate(args) => ghostly::arbitrate(args, &gcfg, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::MockGhostly { args } => {
            let v = ghostly::mock_ghostly_exec(&args)?;
            out(v.clone(), serde_json::to_string(&v)?)
        }
        Command::Keys(cmd) => keys(cmd),
        Command::Doc(DocCmd::Hash { file }) => {
            let h = file_hash(&file)?;
            out(json!({ "file": file, "fileHash": h }), h)
        }
        Command::Contract(cmd) => {
            if via_ghostly
                && matches!(
                    cmd,
                    ContractCmd::Request { .. }
                        | ContractCmd::Fetch { .. }
                        | ContractCmd::Approve { .. }
                )
            {
                bail!(
                    "public Nostr relays are disabled when --via ghostly is set; use `pls --via ghostly --chat <chat> propose`, `join`, and `watch`"
                );
            }
            contract(cmd, &cli.relays, cli.esplora.as_deref()).await
        }
        Command::Wallet(cmd) => money::wallet(cmd, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Collateral(cmd) => money::collateral(cmd, cli.esplora.as_deref())
            .await
            .map(|(d, t)| Output { data: d, text: t }),
        Command::Spend(cmd) => {
            if via_ghostly {
                bail!(
                    "public Nostr relays are disabled when --via ghostly is set; use `pls --via ghostly --chat <chat> release`, `refund`, `dispute`, or `arbitrate`"
                );
            }
            money::spend(cmd, &cli.relays, cli.esplora.as_deref())
                .await
                .map(|(d, t)| Output { data: d, text: t })
        }
        Command::Wot(cmd) => {
            if via_ghostly {
                bail!("wot uses public Nostr relays, which are disabled when --via ghostly is set");
            }
            money::wot(cmd, &cli.relays)
                .await
                .map(|(d, t)| Output { data: d, text: t })
        }
        Command::Msg(cmd) => {
            if via_ghostly {
                bail!(
                    "Nostr NIP-04 DMs are disabled when --via ghostly is set; Ghostly chats carry terms and attachments natively"
                );
            }
            social::msg(cmd, &cli.relays)
                .await
                .map(|(d, t)| Output { data: d, text: t })
        }
        Command::Market(cmd) => {
            if via_ghostly {
                return ghostly::market(cmd, &gcfg)
                    .await
                    .map(|(d, t)| Output { data: d, text: t });
            }
            social::market(cmd, &cli.relays)
                .await
                .map(|(d, t)| Output { data: d, text: t })
        }
    }
}

fn keys(cmd: KeysCmd) -> Result<Output> {
    match cmd {
        KeysCmd::Init => {
            let (id_opt, created) = onboarding::load_or_init_identity(true)?;
            let id = id_opt.expect("load_or_init_identity(true) returns Some");
            let pk = id.pubkey_hex();
            if !created {
                out(
                    json!({
                        "created": false,
                        "pubkey": pk,
                        "npub": to_npub(&pk)?,
                        "home": identity::home()?,
                        "next": "Existing key ready. Keep npub and hex internal unless the user asks. For first-time setup or practice, run `pls --json demo` right away; only ask the user to run `pls keys backup --reveal` in their own terminal right before locking or receiving real value."
                    }),
                    "Existing key ready. Run `pls demo` to see a 3-party practice deal, or `pls invite` to start a deal with someone.",
                )
            } else {
                let path = identity::home()?.join("identity.json");
                out(
                    json!({
                        "created": true,
                        "pubkey": pk,
                        "npub": to_npub(&pk)?,
                        "saved_to": path,
                        "next": "New key ready. Do not dump npub or 12-word backup homework during setup or practice: run `pls --json demo` right away, and only ask the user to run `pls keys backup --reveal` in their own terminal right before locking or receiving real value."
                    }),
                    format!(
                        "Key initialized at {}\nNext: run `pls demo` for a 3-party practice deal, or `pls invite --deal \"...\"` to invite someone.",
                        path.display()
                    ),
                )
            }
        }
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
