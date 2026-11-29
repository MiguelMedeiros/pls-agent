//! `pls demo`: a complete 3-party practice walkthrough for solo testing.
//!
//! Supports both Nostr coordination (default, or `--offline`) and native
//! Ghostly WISP 208 P2P/group escrow cards (`pls demo --via ghostly`).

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
use pls_core::wisp208::{normalize_escrow_network, to_pls_network, EscrowRole, EscrowState};
use serde_json::{json, Value};

use crate::esplora::Esplora;
use crate::ghostly::{self, GhostlyCli, GhostlyConfig, JoinArgs, ProposeArgs, WatchArgs};
use crate::identity::{self, Identity};
use crate::relay::Relays;
use crate::{file_hash, flow, money};

#[derive(Args)]
pub struct DemoArgs {
    /// Practice network: bitcoin_testnet (default), bitcoin_signet / mutinynet (30s blocks), or regtest.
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
    via_ghostly: bool,
    gcfg: &GhostlyConfig,
    relay_urls: &[String],
    esplora_url: Option<&str>,
) -> Result<(Value, String)> {
    let pls_network = if via_ghostly {
        let norm = normalize_escrow_network(&args.network)?;
        to_pls_network(norm)?.to_string()
    } else {
        pls_core::multisig::btc_network(&args.network)?;
        args.network.clone()
    };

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
         Work: one original haiku about Bitcoin.\n\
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
        network: pls_network.clone(),
    })?;

    let contract_path = work_dir.join("contract.json");
    let mut nostr_info = json!({ "used": false });
    let mut ghostly_info = json!({ "used": false });
    let mut onchain_info = json!({ "checked": false });

    let sign_locally = || -> Result<Contract> {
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
        Ok(file)
    };
    let mut used_offline_fallback = false;

    let signed_contract = if via_ghostly {
        let escrow_net = normalize_escrow_network(&args.network)?.to_string();
        let loopback = args.offline || gcfg.chat.is_none();
        let mock_dir = work_dir.join("ghostly-loopback");
        if loopback {
            let _ = fs::remove_file(mock_dir.join("mock-state.json"));
        }
        let shim_bin = if loopback {
            ghostly::create_loopback_ghostly_shim(&mock_dir)?
                .to_string_lossy()
                .to_string()
        } else {
            gcfg.bin.clone()
        };
        let target_chat = if loopback {
            "grp_practice".to_string()
        } else {
            gcfg.chat.clone().unwrap()
        };

        let cfg_for = |prof: &str| GhostlyConfig {
            bin: shim_bin.clone(),
            profile: if loopback {
                Some(prof.to_string())
            } else {
                gcfg.profile.clone()
            },
            ghostly_home: if loopback {
                Some(mock_dir.clone())
            } else {
                gcfg.ghostly_home.clone()
            },
            chat: Some(target_chat.clone()),
            owner_chat: None,
            auto_approve_sats: 0,
            approval_timeout_secs: 0,
        };

        let you_cfg = cfg_for("you");
        let ana_cfg = cfg_for("ana");
        let leo_cfg = cfg_for("leo");

        let (prop_val, _) = ghostly::propose_as(
            &you,
            ProposeArgs {
                title: "Original Bitcoin haiku".into(),
                amount: 8_500,
                seller_bond: 5_000,
                document: deal_path.clone(),
                network: escrow_net.clone(),
                collateral_type: "taproot-v0".into(),
                timelock_blocks: 0,
                min_confirmations: 1,
                seller_peer: "*".into(),
                arbitrator_peer: "*".into(),
                payout_address: None,
                target_chat: Some(target_chat.clone()),
            },
            &you_cfg,
        )
        .await?;
        let escrow_id = prop_val["escrow_id"].as_str().unwrap().to_string();
        let card_msg_id = prop_val["card_msg_id"].as_str().unwrap().to_string();

        if loopback {
            let _ = GhostlyCli::new(&ana_cfg).run_json(&[
                "button",
                "press",
                &target_chat,
                &card_msg_id,
                "join_seller",
            ]);
            let _ = GhostlyCli::new(&leo_cfg).run_json(&[
                "button",
                "press",
                &target_chat,
                &card_msg_id,
                "join_arbitrator",
            ]);
        }

        // Use offline esplora_url skip (`Some("http://127.0.0.1:9")` fails gracefully without stalling) when `--offline`.
        let demo_esplora = if args.offline {
            Some("http://127.0.0.1:9")
        } else {
            esplora_url
        };

        ghostly::join_as(
            &ana,
            JoinArgs {
                escrow: escrow_id.clone(),
                role: EscrowRole::Seller,
                document: deal_path.clone(),
                payout_address: None,
                out: None,
                shared_address: true,
            },
            &ana_cfg,
            demo_esplora,
        )
        .await?;

        ghostly::join_as(
            &leo,
            JoinArgs {
                escrow: escrow_id.clone(),
                role: EscrowRole::Arbitrator,
                document: deal_path.clone(),
                payout_address: None,
                out: None,
                shared_address: true,
            },
            &leo_cfg,
            demo_esplora,
        )
        .await?;

        // Ana attaches her 3-party contractSig now that Leo's key is bound.
        ghostly::join_as(
            &ana,
            JoinArgs {
                escrow: escrow_id.clone(),
                role: EscrowRole::Seller,
                document: deal_path.clone(),
                payout_address: None,
                out: None,
                shared_address: true,
            },
            &ana_cfg,
            demo_esplora,
        )
        .await?;

        // Buyer's `watch` auto-attaches Buyer's contractSig and edits the card to `joined` (`Ready to Fund`)!
        let (watch_val, _) = ghostly::watch_as(
            Some(&you),
            WatchArgs {
                escrow: escrow_id.clone(),
                until: Some(EscrowState::Joined),
                stop_on_button: false,
                timeout: 5,
                poll_ms: 200,
                shared_address: true,
            },
            &you_cfg,
            demo_esplora,
        )
        .await?;

        // Export canonical `contract.json` from the verified Ghostly join!
        ghostly::join_as(
            &you,
            JoinArgs {
                escrow: escrow_id.clone(),
                role: EscrowRole::Buyer,
                document: deal_path.clone(),
                payout_address: None,
                out: Some(contract_path.clone()),
                shared_address: true,
            },
            &you_cfg,
            demo_esplora,
        )
        .await?;

        let c = Contract::from_json(&fs::read_to_string(&contract_path)?)?;
        ghostly_info = json!({
            "used": true,
            "loopback": loopback,
            "chat": target_chat,
            "escrow_id": escrow_id,
            "card_msg_id": card_msg_id,
            "state": watch_val["state"],
            "button_presses": watch_val["button_presses"],
            "card": watch_val["card"],
        });
        c
    } else if args.offline {
        sign_locally()?
    } else {
        let live_attempt = tokio::time::timeout(std::time::Duration::from_secs(12), async {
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
            res
        })
        .await;

        match live_attempt {
            Ok(Ok((file, info))) => {
                nostr_info = info;
                match Esplora::new(&pls_network, esplora_url) {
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
            }
            Ok(Err(e)) => {
                used_offline_fallback = true;
                nostr_info = json!({
                    "used": false,
                    "offline_fallback": true,
                    "warning": format!("{e:#}"),
                });
                sign_locally()?
            }
            Err(_) => {
                used_offline_fallback = true;
                nostr_info = json!({
                    "used": false,
                    "offline_fallback": true,
                    "warning": "relay connection timed out; completed locally",
                });
                sign_locally()?
            }
        }
    };

    let verification = signed_contract.verify(Some(&doc_hash))?;
    let contract_hash = file_hash(&contract_path)?;

    let addr_you = wallet::address(&you.secret_bytes(), &pls_network)?;
    let addr_ana = wallet::address(&ana.secret_bytes(), &pls_network)?;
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

    let (net_label, faucet_hint) = money::network_info(&pls_network);
    let multisig_addr = &unsigned.collateral.multisig_address;
    let mode_name = if via_ghostly {
        "ghostly_wisp208"
    } else if args.offline {
        "offline"
    } else if used_offline_fallback {
        "offline_fallback"
    } else {
        "live_nostr"
    };

    let data = json!({
        "mode": mode_name,
        "network": pls_network,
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
        "ghostly": ghostly_info,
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
        "agent_presentation_rule": "Summarize this practice deal in 3 to 4 short lines of plain human language (do NOT dump npub strings, hex digests, or 12-word backup homework). Then ask ONE simple question offering to: (1) roleplay a dispute with Leo stepping in, (2) browse or post in the marketplace, or (3) start a real deal with someone via Ghostly (`--via ghostly`) or a shareable invite (`pls --json invite --deal \"...\"`).",
        "next_options": [
            "Roleplay a dispute solo using `pls --home <dir>/ana ...` and `pls --home <dir>/leo ...`.",
            "Start a deal with a real person without technical IDs: use `pls --via ghostly --chat <chat-or-group> propose ...` in Ghostly, or generate a ready-to-forward message with `pls --json invite --deal \"...\"`.",
            "Browse or post offers and referees in the marketplace (`pls --json market list`).",
        ],
    });

    let transport_line = if via_ghostly {
        format!(
            "Ghostly escrow:   {} (chat/group {}, card {})\n",
            ghostly_info["escrow_id"].as_str().unwrap_or(""),
            ghostly_info["chat"].as_str().unwrap_or(""),
            ghostly_info["card_msg_id"].as_str().unwrap_or("")
        )
    } else {
        nostr_info["join_url"]
            .as_str()
            .map(|u| format!("Web app join URL: {u}\n"))
            .unwrap_or_default()
    };

    let text = format!(
        "Practice deal completed ({net_label}, mode: {mode_name}).\n\n\
         3-key safe signed by all 3 parties:\n\
           You (Buyer), Ana (Seller, --home {}), and Leo (Referee, --home {})\n\
           Agreement:     {} (sha256 {doc_hash})\n\
           Contract file: {} (3/3 signatures verified)\n\
           3-key safe:    {multisig_addr}\n\
         {transport_line}\n\
         Verified 2-of-3 endings (13,500 practice sats, any 2 keys open the safe):\n\
           1. Delivered as agreed (You + Ana): Ana gets {} sats (fee {} sats); Leo never needed\n\
           2. Not delivered (You + Leo):       You get {} sats back (fee {} sats)\n\
           3. Dispute split (You + Leo):       Ana gets 6500 sats, You get {} sats (fee {} sats)\n\n\
         What you can do next:\n\
           - Roleplay a dispute: ask your AI to act as Ana and Leo using `--home`.\n\
           - Invite a real person (no technical IDs needed): run `pls invite --deal \"...\"` or `pls --via ghostly --chat <chat|group> propose ...`.\n\
           - Lock real test coins: send test sats to your wallet ({addr_you}) and run `pls fund` / `pls collateral deposit`.",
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
