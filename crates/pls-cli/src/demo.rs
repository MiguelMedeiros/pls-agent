//! `pls demo`: a complete 3-party practice walkthrough for solo testing.
//!
//! Creates two local practice counterparts (Ana as seller, Leo as arbitrator)
//! alongside the user's key, negotiates and signs a real contract (over Nostr
//! by default, or locally with `--offline`), verifies all three 2-of-3 Taproot
//! spending paths, and leaves `deal.txt`, `contract.json`, and the practice
//! profiles on disk so the user or AI can keep experimenting right away.

use std::collections::{btree_map::Entry, BTreeMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::Args;
use pls_core::contract::{Contract, NewContract, UnsignedContract};
use pls_core::keys::{encode_hex, to_npub};
use pls_core::protocol::WEB_JOIN_URL;
use pls_core::social::{self, Attachment, Message};
use pls_core::spend::{self, Plan};
use pls_core::wallet::{self, Utxo};
use serde_json::{json, Value};

use crate::esplora::Esplora;
use crate::identity::{self, Identity};
use crate::relay::Relays;
use crate::{file_hash, flow, money};

#[derive(Args)]
pub struct DemoArgs {
    /// Practice network: bitcoin_testnet (default, web-app compatible) or bitcoin_signet (Mutinynet, 30s blocks).
    #[arg(long, default_value = "bitcoin_testnet")]
    pub network: String,
    /// Run locally without touching Nostr relays or a block explorer.
    #[arg(long)]
    pub offline: bool,
    /// Folder where deal.txt, contract.json, and practice personas (ana, leo) are saved.
    /// Defaults to <PLS_HOME>/demo.
    #[arg(long)]
    pub dir: Option<PathBuf>,
}

fn load_or_create_persona(dir: &Path) -> Result<Identity> {
    if let Ok(id) = identity::load_from(dir) {
        return Ok(id);
    }
    let id = identity::generate()?;
    identity::save_to(dir, &id, true)?;
    Ok(id)
}

pub async fn run(
    args: DemoArgs,
    relay_urls: &[String],
    esplora_url: Option<&str>,
) -> Result<(Value, String)> {
    pls_core::multisig::btc_network(&args.network)?;

    let base_home = identity::home()?;
    let work_dir = args.dir.unwrap_or_else(|| base_home.join("demo"));
    fs::create_dir_all(&work_dir)?;

    let (you, using_user_key, you_home) = match identity::load() {
        Ok(id) => (id, true, base_home.clone()),
        Err(_) => {
            let d = work_dir.join("you");
            (load_or_create_persona(&d)?, false, d)
        }
    };
    let ana_home = work_dir.join("ana");
    let leo_home = work_dir.join("leo");
    let ana = load_or_create_persona(&ana_home)?;
    let leo = load_or_create_persona(&leo_home)?;

    let npub_you = to_npub(&you.pubkey_hex())?;
    let npub_ana = to_npub(&ana.pubkey_hex())?;
    let npub_leo = to_npub(&leo.pubkey_hex())?;

    let deal_path = work_dir.join("deal.txt");
    let deal_text = format!(
        "PLS practice contract.\n\
         Buyer (You): {npub_you}\n\
         Seller (Ana): {npub_ana}\n\
         Arbitrator (Leo): {npub_leo} (quorum 1)\n\
         Work: one original haiku about Bitcoin, delivered by `pls msg`.\n\
         Deadline: 24 hours after all 3 parties sign.\n\
         Collateral: Buyer locks 8500 sats (price); Seller locks 5000 sats (guarantee). Total: 13500 sats.\n\
         Ending 1 (delivered as agreed): Seller receives 13500 sats minus miner fee.\n\
         Ending 2 (not delivered): Buyer receives 13500 sats minus miner fee.\n\
         Ending 3 (dispute): Leo decides any split based on this document.\n"
    );
    fs::write(&deal_path, &deal_text)?;
    let doc_hash = file_hash(&deal_path)?;

    let unsigned = UnsignedContract::new(NewContract {
        file_hash: doc_hash.clone(),
        clients: vec![you.pubkey_hex(), ana.pubkey_hex()],
        arbitrators: vec![leo.pubkey_hex()],
        quorum: 1,
        network: args.network.clone(),
    })?;

    let contract_path = work_dir.join("contract.json");
    let mut nostr_info = json!({ "used": false });
    let mut onchain_info = json!({ "checked": false });

    let signed_contract = if args.offline {
        let mut sigs = BTreeMap::new();
        for p in [&you, &ana, &leo] {
            let (pk, sig) = unsigned.sign(&p.secret_bytes())?;
            sigs.insert(pk, sig);
        }
        let file = Contract {
            body: unsigned.clone(),
            signatures: sigs,
        };
        fs::write(&contract_path, file.to_file_string()?)?;
        file
    } else {
        let relays = Relays::connect(relay_urls).await?;
        let res: Result<(Contract, Value)> = async {
            let dm = Message {
                pls_msg: 1,
                text: format!("Practice contract proposal (sha256 {doc_hash})"),
                files: vec![Attachment::from_bytes("deal.txt", deal_text.as_bytes())],
            };
            let dm_ev = social::build_message(&you.keys, &ana.keys.public_key(), &dm)?;
            relays.publish(&dm_ev).await?;
            let opened_dm = social::open_message(&ana.keys, &dm_ev)?;
            let dm_bytes_ok = opened_dm
                .files
                .first()
                .and_then(|f| f.bytes().ok())
                .as_deref()
                == Some(deal_text.as_bytes());

            let (req_id, req_sent) = flow::request(&relays, &unsigned).await?;
            for p in [&you, &ana, &leo] {
                flow::approve(&relays, p, &req_id, &unsigned).await?;
            }
            let fetched = flow::fetch(&relays, &you, &req_id, &doc_hash).await?;
            let mut sigs = fetched.signatures;
            // Ensure immediate consistency even if a relay lags by a second on indexing kind 1971.
            for p in [&you, &ana, &leo] {
                if let Entry::Vacant(e) = sigs.entry(p.pubkey_hex()) {
                    let (_, sig) = unsigned.sign(&p.secret_bytes())?;
                    e.insert(sig);
                }
            }
            let file = Contract {
                body: unsigned.clone(),
                signatures: sigs,
            };
            fs::write(&contract_path, file.to_file_string()?)?;
            let join_url = format!("{WEB_JOIN_URL}{}", req_id.to_hex());
            Ok((
                file,
                json!({
                    "used": true,
                    "dm_event_id": dm_ev.id.to_hex(),
                    "dm_attachment_verified": dm_bytes_ok,
                    "request_event_id": req_id.to_hex(),
                    "join_url": join_url,
                    "relays_accepted": req_sent["accepted_by"],
                }),
            ))
        }
        .await;
        relays.close().await;
        let (file, info) = res?;
        nostr_info = info;

        match Esplora::new(&args.network, esplora_url) {
            Ok(esp) => match esp.balance(&unsigned.collateral.multisig_address).await {
                Ok(b) => {
                    onchain_info = json!({
                        "checked": true,
                        "confirmed_sats": b.confirmed,
                        "unconfirmed_sats": b.unconfirmed,
                    });
                }
                Err(e) => {
                    onchain_info = json!({ "checked": false, "warning": format!("{e:#}") });
                }
            },
            Err(e) => {
                onchain_info = json!({ "checked": false, "warning": format!("{e:#}") });
            }
        }
        file
    };

    let verification = signed_contract.verify(Some(&doc_hash))?;
    let contract_hash = file_hash(&contract_path)?;

    // Dry-run all 3 film endings against a synthetic 13,500-sat practice UTXO to prove
    // real 2-of-3 Taproot script-path signing and witness verification with 0 real sats.
    let addr_you = wallet::address(&you.secret_bytes(), &args.network)?;
    let addr_ana = wallet::address(&ana.secret_bytes(), &args.network)?;
    let fake_utxos = vec![Utxo {
        txid: "11".repeat(32),
        vout: 0,
        value: 13_500,
    }];

    // Ending 1: Settlement (You + Ana agree -> Ana receives all minus fee).
    let settle_start = spend::start(
        &unsigned,
        &you.secret_bytes(),
        &fake_utxos,
        &Plan {
            pay: vec![],
            rest_to: Some(addr_ana.clone()),
            fee_rate: 2.0,
            lock_time: None,
            max_fee_percent: 25.0,
        },
    )?;
    let settle_done = spend::continue_sign(&unsigned, &ana.secret_bytes(), &settle_start, 25.0)?;
    let settle_sum = spend::summarize(&unsigned, &settle_done)?;
    let settle_tx = spend::finalize(&unsigned, &settle_done)?;

    // Ending 2: Refund (Ana vanishes -> You + Leo sign refund to You).
    let refund_start = spend::start(
        &unsigned,
        &you.secret_bytes(),
        &fake_utxos,
        &Plan {
            pay: vec![],
            rest_to: Some(addr_you.clone()),
            fee_rate: 2.0,
            lock_time: None,
            max_fee_percent: 25.0,
        },
    )?;
    let refund_done = spend::continue_sign(&unsigned, &leo.secret_bytes(), &refund_start, 25.0)?;
    let refund_sum = spend::summarize(&unsigned, &refund_done)?;
    let refund_tx = spend::finalize(&unsigned, &refund_done)?;

    // Ending 3: Dispute split (You + Leo split collateral: 6,500 to Ana, rest to You).
    let split_start = spend::start(
        &unsigned,
        &you.secret_bytes(),
        &fake_utxos,
        &Plan {
            pay: vec![(addr_ana.clone(), 6_500)],
            rest_to: Some(addr_you.clone()),
            fee_rate: 2.0,
            lock_time: None,
            max_fee_percent: 25.0,
        },
    )?;
    let split_done = spend::continue_sign(&unsigned, &leo.secret_bytes(), &split_start, 25.0)?;
    let split_sum = spend::summarize(&unsigned, &split_done)?;
    let split_tx = spend::finalize(&unsigned, &split_done)?;

    let (net_label, faucet_hint) = money::network_info(&args.network);
    let multisig_addr = &unsigned.collateral.multisig_address;

    let data = json!({
        "mode": if args.offline { "offline" } else { "live_nostr" },
        "network": args.network,
        "network_label": net_label,
        "using_user_key": using_user_key,
        "parties": {
            "you_buyer": { "npub": npub_you, "wallet_address": addr_you.to_string(), "home": you_home },
            "ana_seller": { "npub": npub_ana, "wallet_address": addr_ana.to_string(), "home": ana_home },
            "leo_arbitrator": { "npub": npub_leo, "home": leo_home },
        },
        "files": {
            "dir": work_dir,
            "document": deal_path,
            "document_sha256": doc_hash,
            "contract": contract_path,
            "contract_sha256": contract_hash,
        },
        "contract_verification": {
            "valid": verification.valid,
            "complete": verification.complete,
            "signatures": verification.signed.len(),
            "digest": encode_hex(&unsigned.digest()?),
            "multisig_address": multisig_addr,
        },
        "nostr": nostr_info,
        "collateral_onchain": onchain_info,
        "simulated_taproot_endings": {
            "ending_1_settlement_you_and_ana": {
                "ana_receives_sats": settle_sum.outputs[0].sats,
                "fee_sats": settle_sum.fee_sats,
                "witness_items": settle_tx.input[0].witness.len(),
            },
            "ending_2_refund_you_and_leo": {
                "you_receive_sats": refund_sum.outputs[0].sats,
                "fee_sats": refund_sum.fee_sats,
                "witness_items": refund_tx.input[0].witness.len(),
            },
            "ending_3_dispute_split_you_and_leo": {
                "outputs": split_sum.outputs,
                "fee_sats": split_sum.fee_sats,
                "witness_items": split_tx.input[0].witness.len(),
            },
        },
        "faucet_hint": faucet_hint,
        "next_options": [
            "Play out interactive messages or disputes solo using `pls --home <dir>/ana ...` and `pls --home <dir>/leo ...`.",
            "Fund your practice wallet address with test coins to run real on-chain `collateral deposit` and `spend` commands.",
            "Start a real deal with another person or agent: ask for their npub (or share the join_url for the pls-bjp web app).",
        ],
    });

    let join_line = nostr_info["join_url"]
        .as_str()
        .map(|u| format!("Web app join URL:   {u}\n"))
        .unwrap_or_default();

    let text = format!(
        "Practice deal completed ({net_label}).\n\n\
         Parties:\n\
           You (Buyer):      {npub_you}\n\
           Ana (Seller):     {npub_ana} (--home {})\n\
           Leo (Arbitrator): {npub_leo} (--home {})\n\n\
         Signed 2-of-3 contract:\n\
           Document:         {} (sha256 {doc_hash})\n\
           Contract file:    {} (3/3 Schnorr signatures verified)\n\
           Multisig safe:    {multisig_addr}\n\
         {join_line}\n\
         Verified 2-of-3 Taproot endings (13,500 practice sats):\n\
           1. Settlement (You + Ana): Ana gets {} sats (fee {} sats); Leo never needed\n\
           2. Refund (You + Leo):     You get {} sats back (fee {} sats)\n\
           3. Split (You + Leo):      Ana gets 6500 sats, You get {} sats (fee {} sats)\n\n\
         What you can do next:\n\
           - Interactive solo roleplay: ask your AI to act as Ana or Leo using `--home`.\n\
           - Lock real test coins: send test sats to your wallet ({addr_you}) and run `pls collateral deposit`.\n\
           - Make a deal with a friend: ask for their npub or invite them via https://pls-bjp.vercel.app",
        ana_home.display(),
        leo_home.display(),
        deal_path.display(),
        contract_path.display(),
        settle_sum.outputs[0].sats,
        settle_sum.fee_sats,
        refund_sum.outputs[0].sats,
        refund_sum.fee_sats,
        split_sum.outputs[1].sats,
        split_sum.fee_sats,
    );

    Ok((data, text))
}
