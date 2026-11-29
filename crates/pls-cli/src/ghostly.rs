//! Native Ghostly P2P/group transport (`--via ghostly`) implementing WISP 208
//! (`pls-escrow/1` frames, in-place `kind: "escrow"` status cards, WISP 406
//! action buttons, and human-in-the-loop `ownerChat` confirmation).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use clap::Args;
use pls_core::keys::{encode_hex, normalize_pubkey};
use pls_core::spend::{self, Plan};
use pls_core::wallet;
use pls_core::wisp208::{
    buttons_for_state, generate_escrow_id, generate_proposal_id, is_valid_escrow_id,
    network_display_label, normalize_escrow_network, sign_role_bind, status_card_text,
    to_pls_network, verify_card_for_funding, ActiveProposal, CardLink, EscrowCard, EscrowFrame,
    EscrowOp, EscrowOutputSpec, EscrowRecord, EscrowRole, EscrowState, EvidenceRef,
    ProposedRoleSlot, ProposedRoles, RequestedSplit, SpendIntent, Wisp406Button,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::esplora::Esplora;
use crate::file_hash;
use crate::identity::{self, Identity};

type Out = (Value, String);

#[derive(Debug, Clone)]
pub struct GhostlyConfig {
    pub bin: String,
    pub profile: Option<String>,
    pub ghostly_home: Option<PathBuf>,
    pub chat: Option<String>,
    pub owner_chat: Option<String>,
    pub auto_approve_sats: u64,
    pub approval_timeout_secs: u64,
}

impl GhostlyConfig {
    pub fn require_chat<'a>(&'a self, override_chat: Option<&'a str>) -> Result<&'a str> {
        override_chat
            .or(self.chat.as_deref())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                anyhow!("Ghostly transport requires --chat <CHAT_OR_GROUP> (or PLS_GHOSTLY_CHAT)")
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Chat,
    Group,
}

pub struct GhostlyCli<'a> {
    pub cfg: &'a GhostlyConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ButtonPressEvent {
    pub reply_id: String,
    pub button: String,
    pub from: String,
    pub member: Option<String>,
    pub nick: Option<String>,
}

#[derive(Debug, Clone)]
struct ChatSnapshot {
    target_kind: TargetKind,
    record: EscrowRecord,
    latest_card: Option<EscrowCard>,
    button_presses: Vec<ButtonPressEvent>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn format_card_message(card: &EscrowCard) -> Result<String> {
    card.check_bounds()?;
    let card_json = serde_json::to_string(card)?;
    Ok(format!(
        "{}\n```pls-escrow-card\n{}\n```",
        status_card_text(card),
        card_json
    ))
}

pub fn format_frame_message(summary: &str, frame: &EscrowFrame) -> Result<String> {
    let wire = frame.to_wire_json()?;
    Ok(format!("{summary}\n```pls-escrow\n{wire}\n```"))
}

pub fn extract_fenced_blocks(text: &str, fence_tag: &str) -> Vec<String> {
    let open = format!("```{fence_tag}");
    let mut out = Vec::new();
    let mut collecting = false;
    let mut buf = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !collecting {
            if trimmed == open {
                collecting = true;
                buf.clear();
            }
        } else if trimmed == "```" {
            collecting = false;
            out.push(buf.join("\n"));
        } else {
            buf.push(line);
        }
    }
    out
}

impl<'a> GhostlyCli<'a> {
    pub fn new(cfg: &'a GhostlyConfig) -> Self {
        Self { cfg }
    }

    pub fn run_json(&self, args: &[&str]) -> Result<Value> {
        let mut cmd = ProcessCommand::new(&self.cfg.bin);
        if let Some(p) = &self.cfg.profile {
            if !p.trim().is_empty() {
                cmd.arg("--profile").arg(p);
            }
        }
        if let Some(h) = &self.cfg.ghostly_home {
            cmd.arg("--home").arg(h);
        }
        cmd.args(args);
        let output = cmd
            .output()
            .with_context(|| format!("failed to run ghostly binary `{}`", self.cfg.bin))?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !output.status.success() {
            if let Ok(v) = serde_json::from_str::<Value>(&stdout) {
                if let Some(msg) = v["error"]["message"].as_str() {
                    let code = v["error"]["code"].as_str().unwrap_or("error");
                    bail!("ghostly {code}: {msg}");
                }
            }
            bail!(
                "ghostly {} exited with {}: {}",
                args.first().copied().unwrap_or(""),
                output.status,
                if !stderr.is_empty() { stderr } else { stdout }
            );
        }
        if stdout.is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_str(&stdout)
            .with_context(|| format!("ghostly returned non-JSON output: {stdout}"))
    }

    pub fn detect_target(&self, target: &str) -> Result<TargetKind> {
        if let Ok(groups) = self.run_json(&["group", "list"]) {
            if let Some(arr) = groups["groups"].as_array() {
                if arr
                    .iter()
                    .any(|g| g["id"].as_str() == Some(target) || g["name"].as_str() == Some(target))
                {
                    return Ok(TargetKind::Group);
                }
            }
        }
        if self
            .run_json(&["chat", "history", target, "--limit", "1"])
            .is_ok()
        {
            return Ok(TargetKind::Chat);
        }
        if self
            .run_json(&["group", "history", target, "--limit", "1"])
            .is_ok()
        {
            return Ok(TargetKind::Group);
        }
        Ok(TargetKind::Chat)
    }

    pub fn my_peer_and_label(&self, target: &str, kind: TargetKind) -> Result<(String, String)> {
        let status = self.run_json(&["status"]).unwrap_or_else(|_| json!({}));
        let profile = status["profile"].as_str().unwrap_or("default").to_string();
        let label = status["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&profile)
            .to_string();
        if let Some(peer) = status["peer"].as_str().filter(|s| !s.is_empty()) {
            return Ok((peer.to_string(), label));
        }
        if kind == TargetKind::Group {
            if let Ok(groups) = self.run_json(&["group", "list"]) {
                if let Some(arr) = groups["groups"].as_array() {
                    for g in arr {
                        if g["id"].as_str() == Some(target) || g["name"].as_str() == Some(target) {
                            if let Some(members) = g["members"].as_array() {
                                if let Some(me) =
                                    members.iter().find(|m| m["me"].as_bool() == Some(true))
                                {
                                    if let Some(k) = me["key"].as_str() {
                                        return Ok((k.to_string(), label));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok((format!("peer:{profile}"), label))
    }

    pub fn send_text_or_buttons(
        &self,
        target: &str,
        kind: TargetKind,
        text: &str,
        buttons: &[Wisp406Button],
        buttons_id: Option<&str>,
        once: bool,
    ) -> Result<String> {
        let mut owned: Vec<String> = match kind {
            TargetKind::Chat => vec!["send".into(), target.into(), "--".into(), text.into()],
            TargetKind::Group => {
                vec![
                    "group".into(),
                    "send".into(),
                    target.into(),
                    "--".into(),
                    text.into(),
                ]
            }
        };
        // Note: in Ghostly's CLI parser (`args.ts`), `--` ends option parsing, so options must come BEFORE `--`!
        owned.clear();
        match kind {
            TargetKind::Chat => {
                owned.push("send".into());
                owned.push(target.into());
            }
            TargetKind::Group => {
                owned.push("group".into());
                owned.push("send".into());
                owned.push(target.into());
            }
        }
        owned.push("--force".into());
        if !buttons.is_empty() {
            for b in buttons {
                owned.push("--button".into());
                owned.push(format!("{}:{}", b.id, b.label));
            }
            for b in buttons {
                if let Some(st) = &b.style {
                    owned.push("--style".into());
                    owned.push(format!("{}={st}", b.id));
                }
            }
            if once {
                owned.push("--once".into());
            }
            if let Some(bid) = buttons_id {
                owned.push("--id".into());
                owned.push(bid.into());
            }
        }
        owned.push("--".into());
        owned.push(text.into());

        let refs: Vec<&str> = owned.iter().map(|s| s.as_str()).collect();
        let resp = self.run_json(&refs)?;
        resp["messageId"]
            .as_str()
            .or_else(|| resp["id"].as_str())
            .map(String::from)
            .ok_or_else(|| anyhow!("ghostly send did not return messageId: {resp}"))
    }

    pub fn edit_in_place(
        &self,
        target: &str,
        kind: TargetKind,
        message_id: &str,
        new_text: &str,
        close_buttons: bool,
    ) -> Result<bool> {
        if close_buttons {
            let args = [
                "button", "update", target, message_id, "--close", "--force", "--text", new_text,
            ];
            if self.run_json(&args).is_ok() {
                return Ok(true);
            }
        }
        let res = match kind {
            TargetKind::Chat => {
                self.run_json(&["edit", target, message_id, "--force", "--text", new_text])
            }
            TargetKind::Group => self.run_json(&[
                "group", "edit", target, message_id, "--force", "--text", new_text,
            ]),
        };
        Ok(res.is_ok())
    }

    pub fn send_file_best_effort(
        &self,
        target: &str,
        kind: TargetKind,
        path: &Path,
    ) -> Option<String> {
        let p = path.to_str()?;
        let res = match kind {
            TargetKind::Chat => self.run_json(&["file", "send", target, p]),
            TargetKind::Group => self
                .run_json(&["group", "file", "send", target, p])
                .or_else(|_| self.run_json(&["file", "send", target, p])),
        };
        let v = res.ok()?;
        v["fileId"]
            .as_str()
            .or_else(|| v["file"]["id"].as_str())
            .or_else(|| v["messageId"].as_str())
            .map(String::from)
    }

    pub fn history(&self, target: &str, kind: TargetKind, limit: usize) -> Result<Vec<Value>> {
        let lim = limit.to_string();
        let v = match kind {
            TargetKind::Chat => self.run_json(&["chat", "history", target, "--limit", &lim])?,
            TargetKind::Group => self.run_json(&["group", "history", target, "--limit", &lim])?,
        };
        Ok(v["messages"].as_array().cloned().unwrap_or_default())
    }
}

// ---------- Local cache & chat synchronization ----------

fn escrow_store_path(escrow_id: &str) -> Result<PathBuf> {
    if !is_valid_escrow_id(escrow_id) {
        bail!("invalid escrow id {escrow_id}");
    }
    let dir = identity::home()?.join("escrows");
    fs::create_dir_all(&dir)?;
    Ok(dir.join(format!("{escrow_id}.json")))
}

fn save_local_record(rec: &EscrowRecord) -> Result<()> {
    let path = escrow_store_path(&rec.id)?;
    fs::write(path, serde_json::to_string_pretty(rec)?)?;
    Ok(())
}

fn sync_escrow_from_chat(
    g: &GhostlyCli<'_>,
    chat_or_group: &str,
    escrow_id: &str,
) -> Result<ChatSnapshot> {
    if !is_valid_escrow_id(escrow_id) {
        bail!("invalid escrow id {escrow_id}");
    }
    let kind = g.detect_target(chat_or_group)?;
    let msgs = g.history(chat_or_group, kind, 200)?;

    let mut frames = Vec::new();
    let mut latest_card: Option<EscrowCard> = None;
    for m in &msgs {
        if let Some(card_obj) = m.get("card") {
            if card_obj["kind"].as_str() == Some("escrow")
                && card_obj["id"].as_str() == Some(escrow_id)
            {
                if let Ok(c) = serde_json::from_value::<EscrowCard>(card_obj.clone()) {
                    latest_card = Some(c);
                }
            }
        }
        let Some(text) = m["text"].as_str() else {
            continue;
        };
        for raw_card in extract_fenced_blocks(text, "pls-escrow-card") {
            if let Ok(c) = serde_json::from_str::<EscrowCard>(&raw_card) {
                if c.id == escrow_id {
                    latest_card = Some(c);
                }
            }
        }
        for raw_frame in extract_fenced_blocks(text, "pls-escrow") {
            let f = EscrowFrame::from_wire_json(&raw_frame)?;
            if f.contract_id() == escrow_id {
                frames.push(f);
            }
        }
    }

    if frames.is_empty() {
        bail!(
            "escrow {escrow_id} not found in Ghostly {} {chat_or_group}",
            if kind == TargetKind::Group {
                "group"
            } else {
                "chat"
            }
        );
    }

    let first_propose_idx = frames
        .iter()
        .position(|f| matches!(f.op, EscrowOp::Propose { .. }))
        .ok_or_else(|| anyhow!("missing escrow.propose frame for {escrow_id}"))?;
    let mut record = EscrowRecord::from_propose(chat_or_group, &frames[first_propose_idx])?;
    for (idx, frame) in frames.iter().enumerate() {
        if idx == first_propose_idx {
            continue;
        }
        record.apply_frame(frame)?;
    }

    // Collect WISP 406 button presses replying to cardMsgId (or naming known escrow button IDs).
    let known_buttons = [
        "join_seller",
        "join_arbitrator",
        "fund",
        "release",
        "refund",
        "dispute",
        "cosign_release",
        "cosign_refund",
        "arbitrate_buyer",
        "arbitrate_seller",
        "cancel",
    ];
    let mut presses = Vec::new();
    let mut seen_replies = std::collections::BTreeSet::new();
    for m in &msgs {
        let reply_id = m["id"].as_str().unwrap_or_default().to_string();
        if reply_id.is_empty() {
            continue;
        }
        let target_msg = m["replyTo"]["id"].as_str();
        let pressed_btn = m["press"]
            .as_str()
            .or_else(|| m["replyTo"]["button"].as_str())
            .map(String::from)
            .or_else(|| {
                let _ = target_msg?;
                let txt = m["text"].as_str()?.trim().to_ascii_lowercase();
                known_buttons
                    .iter()
                    .find(|&&b| b == txt || txt == b.replace('_', " "))
                    .map(|&b| b.to_string())
            });
        if let Some(btn) = pressed_btn {
            if known_buttons.contains(&btn.as_str()) && seen_replies.insert(reply_id.clone()) {
                presses.push(ButtonPressEvent {
                    reply_id,
                    button: btn,
                    from: m["from"].as_str().unwrap_or("peer").to_string(),
                    member: m["member"].as_str().map(String::from),
                    nick: m["nick"].as_str().map(String::from),
                });
            }
        }
    }

    save_local_record(&record)?;
    Ok(ChatSnapshot {
        target_kind: kind,
        record,
        latest_card,
        button_presses: presses,
    })
}

fn my_role_in(rec: &EscrowRecord, me_xonly: &str) -> Option<EscrowRole> {
    if rec.buyer.xonly.as_deref() == Some(me_xonly) {
        Some(EscrowRole::Buyer)
    } else if rec.seller.xonly.as_deref() == Some(me_xonly) {
        Some(EscrowRole::Seller)
    } else if rec.arbitrator.xonly.as_deref() == Some(me_xonly) {
        Some(EscrowRole::Arbitrator)
    } else {
        None
    }
}

fn update_card_best_effort(
    g: &GhostlyCli<'_>,
    snap: &ChatSnapshot,
    explorer_link: Option<CardLink>,
) -> Result<EscrowCard> {
    let card = snap.record.to_card(explorer_link);
    let body = format_card_message(&card)?;
    let terminal = matches!(
        snap.record.state,
        EscrowState::Settled | EscrowState::Cancelled
    );
    if let Some(msg_id) = &snap.record.card_msg_id {
        let _ = g.edit_in_place(
            &snap.record.chat_or_group,
            snap.target_kind,
            msg_id,
            &body,
            terminal,
        );
    }
    Ok(card)
}

// ---------- Human-in-the-loop WISP 406 owner approval gate (section 2.4) ----------

enum GateOutcome {
    PreviewOnly,
    PendingAsync {
        owner_chat: String,
        owner_msg_id: String,
    },
    Approved,
}

#[allow(clippy::too_many_arguments)]
async fn check_owner_gate(
    g: &GhostlyCli<'_>,
    escrow_chat: &str,
    escrow_id: &str,
    action_name: &str,
    role: EscrowRole,
    network: &str,
    amount_sats: u64,
    fee_sats: u64,
    destination_summary: &str,
    confirm_or_yes: bool,
) -> Result<GateOutcome> {
    if confirm_or_yes {
        return Ok(GateOutcome::Approved);
    }
    let Some(owner_chat) = g.cfg.owner_chat.as_deref().filter(|s| !s.trim().is_empty()) else {
        return Ok(GateOutcome::PreviewOnly);
    };
    if owner_chat.trim() == escrow_chat.trim() {
        bail!("refused (unsafe_owner_chat): --owner-chat must be your private chat with your human owner, never the escrow counterparty or group chat");
    }
    if amount_sats <= g.cfg.auto_approve_sats {
        return Ok(GateOutcome::Approved);
    }

    let owner_kind = g.detect_target(owner_chat)?;
    if owner_kind != TargetKind::Chat {
        bail!("refused (unsafe_owner_chat): --owner-chat must be a 1:1 paired owner chat, not a group");
    }

    let prompt_text = format!(
        "🔒 PLS Escrow Approval Needed ({escrow_id})\n\
         Action: {action_name} (as {})\n\
         Network: {}\n\
         Amount: {amount_sats} test sats (miner fee: {fee_sats} sats)\n\
         Destination: {destination_summary}\n\
         Tap Approve or Reject (or reply approve / reject).",
        role.as_str(),
        network_display_label(network)
    );
    let buttons = vec![
        Wisp406Button {
            id: "approve".into(),
            label: "Approve".into(),
            style: Some("primary".into()),
        },
        Wisp406Button {
            id: "reject".into(),
            label: "Reject".into(),
            style: Some("danger".into()),
        },
    ];
    let bid = format!("pls-ok-{}", &escrow_id[4..12.min(escrow_id.len())]);
    let owner_msg_id = g.send_text_or_buttons(
        owner_chat,
        TargetKind::Chat,
        &prompt_text,
        &buttons,
        Some(&bid),
        true,
    )?;

    if g.cfg.approval_timeout_secs == 0 {
        return Ok(GateOutcome::PendingAsync {
            owner_chat: owner_chat.to_string(),
            owner_msg_id,
        });
    }

    let deadline = Instant::now() + Duration::from_secs(g.cfg.approval_timeout_secs);
    loop {
        let msgs = g.history(owner_chat, TargetKind::Chat, 50)?;
        for m in &msgs {
            if m["from"].as_str() != Some("peer") {
                continue;
            }
            let reply_to = m["replyTo"]["id"].as_str();
            if reply_to != Some(owner_msg_id.as_str()) {
                continue;
            }
            let choice = m["press"]
                .as_str()
                .or_else(|| m["replyTo"]["button"].as_str())
                .or_else(|| m["text"].as_str())
                .map(|s| s.trim().to_ascii_lowercase());
            match choice.as_deref() {
                Some("approve") => {
                    let _ = g.run_json(&[
                        "button",
                        "update",
                        owner_chat,
                        &owner_msg_id,
                        "--chosen",
                        "approve",
                        "--close",
                        "--force",
                    ]);
                    return Ok(GateOutcome::Approved);
                }
                Some("reject") => {
                    let _ = g.run_json(&[
                        "button",
                        "update",
                        owner_chat,
                        &owner_msg_id,
                        "--chosen",
                        "reject",
                        "--close",
                        "--force",
                    ]);
                    bail!("refused (owner_rejected): owner rejected {action_name} for {escrow_id}");
                }
                _ => {}
            }
        }
        if Instant::now() >= deadline {
            bail!(
                "pending_owner_approval: timed out waiting for owner button press on message {owner_msg_id} in {owner_chat}"
            );
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

// ---------- CLI Argument Structs ----------

#[derive(Args, Debug, Clone)]
pub struct ProposeArgs {
    /// Short title shown on the Ghostly escrow card.
    #[arg(long)]
    pub title: String,
    /// Buyer collateral amount in test sats.
    #[arg(long)]
    pub amount: u64,
    /// Optional seller guarantee bond in test sats.
    #[arg(long, default_value_t = 0)]
    pub seller_bond: u64,
    /// Contract terms file (sent and pinned by exact SHA-256).
    #[arg(long)]
    pub document: PathBuf,
    /// Test network: mutinynet (default, 30s blocks), signet, testnet, testnet4, or regtest.
    #[arg(long, default_value = "mutinynet")]
    pub network: String,
    /// Collateral script profile: taproot-v0 (default) or taproot-csv-v1.
    #[arg(long, default_value = "taproot-v0")]
    pub collateral_type: String,
    /// Optional unilateral buyer CSV recovery timelock in blocks (requires taproot-csv-v1).
    #[arg(long, default_value_t = 0)]
    pub timelock_blocks: u32,
    /// Confirmations required before work starts.
    #[arg(long, default_value_t = 1)]
    pub min_confirmations: u32,
    /// Optional pinned Ghostly peer/member key for Seller (`*` allows any chat/group member to claim).
    #[arg(long, default_value = "*")]
    pub seller_peer: String,
    /// Optional pinned Ghostly peer/member key for Arbitrator (`*` allows any chat/group member to claim).
    #[arg(long, default_value = "*")]
    pub arbitrator_peer: String,
    /// Optional buyer refund address (defaults to your PLS Taproot wallet address).
    #[arg(long)]
    pub payout_address: Option<String>,
    /// Override target Ghostly chat or group id.
    #[arg(long)]
    pub target_chat: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct JoinArgs {
    /// Escrow contract id (`esc_...`).
    #[arg(long)]
    pub escrow: String,
    /// Role to bind and sign: seller, arbitrator, or buyer (to attach final contractSig).
    #[arg(long)]
    pub role: EscrowRole,
    /// Contract terms file (verified byte-for-byte against termsHash).
    #[arg(long)]
    pub document: PathBuf,
    /// Optional payout address for seller/buyer (defaults to your PLS wallet address).
    #[arg(long)]
    pub payout_address: Option<String>,
    /// Save the canonical PLS `contract.json` once all 3 signatures are present.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Allow joining even if the Taproot address already holds UTXOs on Esplora.
    #[arg(long)]
    pub shared_address: bool,
}

#[derive(Args, Debug, Clone)]
pub struct FundArgs {
    /// Escrow contract id (`esc_...`).
    #[arg(long)]
    pub escrow: String,
    /// Optional explicit amount in sats (defaults to amountSats for buyer or sellerBondSats for seller).
    #[arg(long)]
    pub amount: Option<u64>,
    /// Optional fee rate in sat/vB.
    #[arg(long)]
    pub fee_rate: Option<f64>,
    /// Confirm and broadcast (or trigger ownerChat WISP 406 prompt when --owner-chat is used).
    #[arg(long)]
    pub confirm: bool,
    /// Alias for --confirm when approved interactively by the human owner.
    #[arg(long)]
    pub yes: bool,
}

#[derive(Args, Debug, Clone)]
pub struct WatchArgs {
    /// Escrow contract id (`esc_...`).
    #[arg(long)]
    pub escrow: String,
    /// Stop as soon as the escrow reaches at least this state (`joined`, `funded_mempool`, `funded_confirmed`, `settling`, `disputed`, `settled`).
    #[arg(long)]
    pub until: Option<EscrowState>,
    /// Stop as soon as a new WISP 406 button press arrives.
    #[arg(long)]
    pub stop_on_button: bool,
    /// Maximum seconds to watch (0 performs a single immediate check and returns).
    #[arg(long, default_value_t = 0)]
    pub timeout: u64,
    /// Poll interval in milliseconds while waiting.
    #[arg(long, default_value_t = 1500)]
    pub poll_ms: u64,
}

#[derive(Args, Debug, Clone)]
pub struct ReleaseArgs {
    /// Escrow contract id (`esc_...`).
    #[arg(long)]
    pub escrow: String,
    /// Optional deliverable file to send and pin by SHA-256 (`deliveryDigest`).
    #[arg(long)]
    pub delivery: Option<PathBuf>,
    #[arg(long)]
    pub fee_rate: Option<f64>,
    #[arg(long, default_value_t = spend::DEFAULT_MAX_FEE_PERCENT)]
    pub max_fee_percent: f64,
    #[arg(long)]
    pub confirm: bool,
    #[arg(long)]
    pub yes: bool,
}

#[derive(Args, Debug, Clone)]
pub struct RefundArgs {
    /// Escrow contract id (`esc_...`).
    #[arg(long)]
    pub escrow: String,
    #[arg(long)]
    pub fee_rate: Option<f64>,
    #[arg(long, default_value_t = spend::DEFAULT_MAX_FEE_PERCENT)]
    pub max_fee_percent: f64,
    #[arg(long)]
    pub confirm: bool,
    #[arg(long)]
    pub yes: bool,
}

#[derive(Args, Debug, Clone)]
pub struct DisputeArgs {
    /// Escrow contract id (`esc_...`).
    #[arg(long)]
    pub escrow: String,
    /// Clear factual reason referencing the contract terms.
    #[arg(long)]
    pub reason: String,
    /// Evidence files to attach and pin by SHA-256.
    #[arg(long = "evidence")]
    pub evidence: Vec<PathBuf>,
}

#[derive(Args, Debug, Clone)]
pub struct ArbitrateArgs {
    /// Escrow contract id (`esc_...`).
    #[arg(long)]
    pub escrow: String,
    /// Award the entire collateral (minus fee) to `buyer` or `seller`.
    #[arg(long, conflicts_with_all = ["pay", "rest_to"])]
    pub award: Option<EscrowRole>,
    /// Custom split fixed outputs (`ADDRESS:SATS`), repeatable.
    #[arg(long = "pay")]
    pub pay: Vec<String>,
    /// Custom split remainder output address (deducts miner fee automatically).
    #[arg(long)]
    pub rest_to: Option<String>,
    #[arg(long)]
    pub fee_rate: Option<f64>,
    #[arg(long, default_value_t = spend::DEFAULT_MAX_FEE_PERCENT)]
    pub max_fee_percent: f64,
    #[arg(long)]
    pub confirm: bool,
    #[arg(long)]
    pub yes: bool,
}

// ---------- Command Implementations ----------

pub async fn propose(args: ProposeArgs, gcfg: &GhostlyConfig) -> Result<Out> {
    let id = identity::load()?;
    propose_as(&id, args, gcfg).await
}

pub async fn propose_as(id: &Identity, args: ProposeArgs, gcfg: &GhostlyConfig) -> Result<Out> {
    let norm_net = normalize_escrow_network(&args.network)?.to_string();
    let pls_net = to_pls_network(&norm_net)?;
    let chat = gcfg.require_chat(args.target_chat.as_deref())?;
    let g = GhostlyCli::new(gcfg);
    let kind = g.detect_target(chat)?;
    let (my_peer, my_label) = g.my_peer_and_label(chat, kind)?;

    let terms_hash = file_hash(&args.document)?;
    let payout = match &args.payout_address {
        Some(a) => wallet::parse_address(a, pls_net)?.to_string(),
        None => wallet::address(&id.secret_bytes(), pls_net)?.to_string(),
    };

    let escrow_id = generate_escrow_id();
    let bind_sig = sign_role_bind(
        &id.secret_bytes(),
        &escrow_id,
        EscrowRole::Buyer,
        &my_peer,
        &terms_hash,
    )?;

    let terms_file_id = g.send_file_best_effort(chat, kind, &args.document);
    let ts = now_ms();

    let draft_frame = EscrowFrame::new(EscrowOp::Propose {
        id: escrow_id.clone(),
        ts,
        card_msg_id: None,
        title: args.title.clone(),
        network: norm_net.clone(),
        collateral_type: args.collateral_type.clone(),
        amount_sats: args.amount,
        seller_bond_sats: args.seller_bond,
        min_confirmations: args.min_confirmations.max(1),
        timelock_blocks: args.timelock_blocks,
        deadline_at: None,
        terms_hash: terms_hash.clone(),
        terms_file_id: terms_file_id.clone(),
        quorum: 1,
        roles: Box::new(ProposedRoles {
            buyer: ProposedRoleSlot {
                peer: my_peer.clone(),
                label: Some(my_label.clone()),
                xonly: Some(id.pubkey_hex()),
                payout_address: Some(payout.clone()),
                role_bind_sig: Some(bind_sig.clone()),
                fee_sats: None,
            },
            seller: ProposedRoleSlot {
                peer: args.seller_peer.clone(),
                ..Default::default()
            },
            arbitrator: ProposedRoleSlot {
                peer: args.arbitrator_peer.clone(),
                fee_sats: Some(0),
                ..Default::default()
            },
        }),
    });

    let mut rec = EscrowRecord::from_propose(chat, &draft_frame)?;
    let card = rec.to_card(None);
    let card_text = format_card_message(&card)?;
    let buttons = buttons_for_state(EscrowState::Proposed, None);
    let card_msg_id =
        g.send_text_or_buttons(chat, kind, &card_text, &buttons, Some(&escrow_id), false)?;
    rec.card_msg_id = Some(card_msg_id.clone());

    // Now publish the canonical `escrow.propose` frame referencing `cardMsgId`.
    let final_frame = EscrowFrame::new(EscrowOp::Propose {
        id: escrow_id.clone(),
        ts,
        card_msg_id: Some(card_msg_id.clone()),
        title: args.title,
        network: norm_net.clone(),
        collateral_type: args.collateral_type,
        amount_sats: args.amount,
        seller_bond_sats: args.seller_bond,
        min_confirmations: args.min_confirmations.max(1),
        timelock_blocks: args.timelock_blocks,
        deadline_at: None,
        terms_hash: terms_hash.clone(),
        terms_file_id,
        quorum: 1,
        roles: Box::new(ProposedRoles {
            buyer: ProposedRoleSlot {
                peer: my_peer,
                label: Some(my_label),
                xonly: Some(id.pubkey_hex()),
                payout_address: Some(payout),
                role_bind_sig: Some(bind_sig),
                fee_sats: None,
            },
            seller: ProposedRoleSlot {
                peer: args.seller_peer,
                ..Default::default()
            },
            arbitrator: ProposedRoleSlot {
                peer: args.arbitrator_peer,
                fee_sats: Some(0),
                ..Default::default()
            },
        }),
    });
    let frame_msg = format_frame_message(
        &format!("📝 [{escrow_id}] Proposed 2-of-3 Taproot escrow ({norm_net})"),
        &final_frame,
    )?;
    g.send_text_or_buttons(chat, kind, &frame_msg, &[], None, false)?;
    save_local_record(&rec)?;

    Ok((
        json!({
            "escrow_id": escrow_id,
            "chat": chat,
            "card_msg_id": card_msg_id,
            "state": rec.state,
            "network": norm_net,
            "terms_hash": terms_hash,
            "card": card,
            "next": "Ask Seller and Arbitrator to run `pls --via ghostly --chat <chat> join --escrow <id> --role seller|arbitrator --document deal.txt` (or tap Join on the card)."
        }),
        format!(
            "Escrow proposed in {chat}: {escrow_id}\nCard message: {card_msg_id}\nWaiting for Seller and Arbitrator to join."
        ),
    ))
}

async fn publish_join_for_identity(
    g: &GhostlyCli<'_>,
    snap: &mut ChatSnapshot,
    id: &Identity,
    role: EscrowRole,
    payout_address: Option<String>,
    esplora_url: Option<&str>,
    shared_address: bool,
) -> Result<()> {
    let (my_peer, my_label) = g.my_peer_and_label(&snap.record.chat_or_group, snap.target_kind)?;
    let xonly = id.pubkey_hex();
    let effective_peer = {
        let cur = &snap.record.role_ref(role).peer;
        if !cur.is_empty() && cur != "*" {
            cur.clone()
        } else {
            my_peer
        }
    };
    let bind_sig = sign_role_bind(
        &id.secret_bytes(),
        &snap.record.id,
        role,
        &effective_peer,
        &snap.record.terms_hash,
    )?;

    // Tentatively see if all 3 xonly keys are now present so we can compute `recomputedAddress` + `contractSig`.
    let mut probe = snap.record.clone();
    probe.role_mut(role).xonly = Some(xonly.clone());
    let (recomputed_address, contract_sig) = if probe.buyer.xonly.is_some()
        && probe.seller.xonly.is_some()
        && probe.arbitrator.xonly.is_some()
    {
        let uc = probe.unsigned_contract()?;
        let addr = uc.collateral.multisig_address.clone();
        if !shared_address {
            if let Ok(esp) = Esplora::new(&probe.network, esplora_url) {
                if let Ok(bal) = esp.balance(&addr).await {
                    if bal.confirmed + bal.unconfirmed > 0 && probe.utxos.is_empty() {
                        bail!(
                            "refused (address_in_use): Taproot address {addr} already holds {} sats from another open contract; settle it first or pass --shared-address",
                            bal.confirmed + bal.unconfirmed
                        );
                    }
                }
            }
        }
        let (_, sig) = uc.sign(&id.secret_bytes())?;
        (Some(addr), Some(sig))
    } else {
        (None, None)
    };

    let join_frame = EscrowFrame::new(EscrowOp::Join {
        id: snap.record.id.clone(),
        ts: now_ms(),
        role,
        peer: Some(effective_peer),
        label: Some(my_label),
        xonly,
        payout_address,
        role_bind_sig: bind_sig,
        recomputed_address,
        contract_sig,
    });
    snap.record.apply_frame(&join_frame)?;
    let summary = format!(
        "🔑 [{}] {} bound key{}",
        snap.record.id,
        role.as_str(),
        if snap.record.role_ref(role).contract_sig.is_some() {
            " and signed 2-of-3 contract"
        } else {
            " (awaiting remaining role keys)"
        }
    );
    let msg = format_frame_message(&summary, &join_frame)?;
    g.send_text_or_buttons(
        &snap.record.chat_or_group,
        snap.target_kind,
        &msg,
        &[],
        None,
        false,
    )?;
    save_local_record(&snap.record)?;
    Ok(())
}

pub async fn join(args: JoinArgs, gcfg: &GhostlyConfig, esplora_url: Option<&str>) -> Result<Out> {
    let id = identity::load()?;
    join_as(&id, args, gcfg, esplora_url).await
}

pub async fn join_as(
    id: &Identity,
    args: JoinArgs,
    gcfg: &GhostlyConfig,
    esplora_url: Option<&str>,
) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    let mut snap = sync_escrow_from_chat(&g, chat, &args.escrow)?;

    let doc_hash = file_hash(&args.document)?;
    if !doc_hash.eq_ignore_ascii_case(&snap.record.terms_hash) {
        bail!(
            "document SHA-256 ({doc_hash}) does not match escrow termsHash ({})",
            snap.record.terms_hash
        );
    }

    let pls_net = to_pls_network(&snap.record.network)?;
    let payout = match (&args.payout_address, args.role) {
        (Some(a), _) => Some(wallet::parse_address(a, pls_net)?.to_string()),
        (None, EscrowRole::Buyer | EscrowRole::Seller) => Some(
            snap.record
                .role_ref(args.role)
                .payout_address
                .clone()
                .unwrap_or_else(|| {
                    wallet::address(&id.secret_bytes(), pls_net)
                        .unwrap()
                        .to_string()
                }),
        ),
        (None, EscrowRole::Arbitrator) => None,
    };

    publish_join_for_identity(
        &g,
        &mut snap,
        id,
        args.role,
        payout,
        esplora_url,
        args.shared_address,
    )
    .await?;

    let card = update_card_best_effort(&g, &snap, None)?;
    let mut saved_contract = None;
    if let Some(out_path) = &args.out {
        if snap.record.all_roles_fully_signed() {
            let c = snap.record.to_pls_contract()?;
            fs::write(out_path, c.to_file_string()?)?;
            saved_contract = Some(out_path.clone());
        }
    }

    let missing_sigs: Vec<&str> = [
        ("buyer", &snap.record.buyer),
        ("seller", &snap.record.seller),
        ("arbitrator", &snap.record.arbitrator),
    ]
    .into_iter()
    .filter_map(|(name, r)| r.contract_sig.is_none().then_some(name))
    .collect();

    Ok((
        json!({
            "escrow_id": snap.record.id,
            "role": args.role,
            "state": snap.record.state,
            "recomputed_address": snap.record.recomputed_address,
            "all_signed": snap.record.all_roles_fully_signed(),
            "missing_contract_sigs": missing_sigs,
            "saved_contract": saved_contract,
            "card": card,
        }),
        format!(
            "Joined {} as {} (state: {}{})",
            snap.record.id,
            args.role.as_str(),
            snap.record.state.as_str(),
            snap.record
                .recomputed_address
                .as_deref()
                .map(|a| format!(", safe: {a}"))
                .unwrap_or_default()
        ),
    ))
}

pub async fn fund(args: FundArgs, gcfg: &GhostlyConfig, esplora_url: Option<&str>) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    let mut snap = sync_escrow_from_chat(&g, chat, &args.escrow)?;
    let id = identity::load()?;
    let me_x = id.pubkey_hex();

    // Auto-complete our own contractSig first if all 3 keys are bound and ours was waiting.
    if let Some(role) = my_role_in(&snap.record, &me_x) {
        if snap.record.buyer.xonly.is_some()
            && snap.record.seller.xonly.is_some()
            && snap.record.arbitrator.xonly.is_some()
            && snap.record.role_ref(role).contract_sig.is_none()
        {
            let existing_payout = snap.record.role_ref(role).payout_address.clone();
            publish_join_for_identity(
                &g,
                &mut snap,
                &id,
                role,
                existing_payout,
                esplora_url,
                false,
            )
            .await?;
        }
    }

    // If the chat still holds only the initial `Proposed` card (address: None) and no peer
    // posted a spoofed address, refresh our own card to `Joined` now before verifying.
    let card_to_check = match &snap.latest_card {
        Some(c) if c.state == EscrowState::Proposed && c.address.is_none() => {
            update_card_best_effort(&g, &snap, None)?
        }
        Some(c) => c.clone(),
        None => snap.record.to_card(None),
    };
    let verified_addr = verify_card_for_funding(&card_to_check, &snap.record)?;

    let role = my_role_in(&snap.record, &me_x).ok_or_else(|| {
        anyhow!(
            "refused (unauthorized_role): your key is not a party to {}",
            snap.record.id
        )
    })?;
    let default_sats = match role {
        EscrowRole::Buyer => snap.record.amount_sats,
        EscrowRole::Seller if snap.record.seller_bond_sats > 0 => snap.record.seller_bond_sats,
        _ => bail!(
            "refused (unauthorized_role): only buyer (or seller when sellerBondSats > 0) may fund collateral"
        ),
    };
    let sats = args.amount.unwrap_or(default_sats);

    let pls_net = to_pls_network(&snap.record.network)?;
    let esplora = Esplora::new(&snap.record.network, esplora_url)?;
    let from_addr = wallet::address(&id.secret_bytes(), pls_net)?;
    let bal = esplora.balance(&from_addr.to_string()).await?;
    let rate = match args.fee_rate {
        Some(r) => r,
        None => esplora.fee_rate(6).await?,
    };
    let to_addr = wallet::parse_address(&verified_addr, pls_net)?;
    let signed = wallet::send(
        &id.secret_bytes(),
        pls_net,
        &bal.utxos,
        &to_addr,
        wallet::SendAmount::Sats(sats),
        rate,
    )?;

    match check_owner_gate(
        &g,
        chat,
        &snap.record.id,
        "fund escrow",
        role,
        &snap.record.network,
        signed.sent,
        signed.fee,
        &verified_addr,
        args.confirm || args.yes,
    )
    .await?
    {
        GateOutcome::PreviewOnly => {
            return Ok((
                json!({
                    "escrow_id": snap.record.id,
                    "broadcast": false,
                    "preview": {
                        "from": from_addr.to_string(),
                        "to_verified_safe": verified_addr,
                        "sats": signed.sent,
                        "fee_sats": signed.fee,
                        "network": snap.record.network,
                    },
                    "next": "Show this preview to the user; re-run with --confirm (or --owner-chat) after approval."
                }),
                format!(
                    "Preview deposit to verified safe {verified_addr}: {} sats (fee {} sats). Add --confirm to broadcast.",
                    signed.sent, signed.fee
                ),
            ));
        }
        GateOutcome::PendingAsync {
            owner_chat,
            owner_msg_id,
        } => {
            return Ok((
                json!({
                    "escrow_id": snap.record.id,
                    "status": "pending_owner_approval",
                    "broadcast": false,
                    "owner_chat": owner_chat,
                    "owner_message_id": owner_msg_id,
                }),
                format!(
                    "Waiting for human owner approval in {owner_chat} (message {owner_msg_id})."
                ),
            ));
        }
        GateOutcome::Approved => {}
    }

    let b = esplora
        .broadcast(&bitcoin::consensus::encode::serialize_hex(&signed.tx))
        .await?;

    let tx_frame = EscrowFrame::new(EscrowOp::TxStatus {
        id: snap.record.id.clone(),
        ts: now_ms(),
        utxos: vec![pls_core::wisp208::EscrowUtxoStatus {
            txid: b.txid.clone(),
            vout: 0,
            sats: signed.sent,
            confirmations: 0,
        }],
    });
    snap.record.apply_frame(&tx_frame)?;
    snap.record.state = EscrowState::FundedMempool;
    let msg = format_frame_message(
        &format!("⛓️ [{}] Collateral broadcast: {}", snap.record.id, b.txid),
        &tx_frame,
    )?;
    let stage_buttons = buttons_for_state(EscrowState::FundedMempool, None);
    let action_msg_id =
        g.send_text_or_buttons(chat, snap.target_kind, &msg, &stage_buttons, None, false)?;
    let card = update_card_best_effort(
        &g,
        &snap,
        Some(CardLink {
            url: b.explorer_url.clone(),
            label: Some("Funding TX".into()),
        }),
    )?;
    save_local_record(&snap.record)?;

    Ok((
        json!({
            "escrow_id": snap.record.id,
            "broadcast": true,
            "txid": b.txid,
            "explorer": b.explorer_url,
            "action_msg_id": action_msg_id,
            "state": snap.record.state,
            "card": card,
        }),
        format!(
            "Collateral broadcast ({} sats): {}\n{}",
            signed.sent, b.txid, b.explorer_url
        ),
    ))
}

fn state_rank(s: EscrowState) -> u8 {
    match s {
        EscrowState::Proposed => 1,
        EscrowState::Joined => 2,
        EscrowState::FundedMempool => 3,
        EscrowState::FundedConfirmed => 4,
        EscrowState::Settling | EscrowState::Disputed => 5,
        EscrowState::Settled | EscrowState::Cancelled => 6,
    }
}

pub async fn watch(
    args: WatchArgs,
    gcfg: &GhostlyConfig,
    esplora_url: Option<&str>,
) -> Result<Out> {
    let me = identity::load().ok();
    watch_as(me.as_ref(), args, gcfg, esplora_url).await
}

pub async fn watch_as(
    me: Option<&Identity>,
    args: WatchArgs,
    gcfg: &GhostlyConfig,
    esplora_url: Option<&str>,
) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    let deadline = Instant::now() + Duration::from_secs(args.timeout);
    let mut initial_press_count: Option<usize> = None;

    loop {
        let mut snap = sync_escrow_from_chat(&g, chat, &args.escrow)?;
        if initial_press_count.is_none() {
            initial_press_count = Some(snap.button_presses.len());
        }

        // Auto-attach our contractSig once all 3 xonly keys appear in chat.
        if let Some(id) = me {
            if let Some(role) = my_role_in(&snap.record, &id.pubkey_hex()) {
                if snap.record.buyer.xonly.is_some()
                    && snap.record.seller.xonly.is_some()
                    && snap.record.arbitrator.xonly.is_some()
                    && snap.record.role_ref(role).contract_sig.is_none()
                {
                    let payout = snap.record.role_ref(role).payout_address.clone();
                    publish_join_for_identity(&g, &mut snap, id, role, payout, esplora_url, true)
                        .await?;
                }
            }
        }

        let mut explorer_link = None;
        let prev_state = snap.record.state;

        if snap.record.all_roles_fully_signed()
            && !matches!(
                snap.record.state,
                EscrowState::Settled | EscrowState::Cancelled
            )
        {
            if let Some(addr) = snap.record.recomputed_address.clone() {
                if let Ok(esplora) = Esplora::new(&snap.record.network, esplora_url) {
                    // Check if a known collateral UTXO has been spent on-chain.
                    let mut spent_by = None;
                    for u in &snap.record.utxos {
                        if let Ok(Some(stxid)) = esplora.outspend(&u.txid, u.vout).await {
                            spent_by = Some(stxid);
                            break;
                        }
                    }
                    if let Some(stxid) = spent_by {
                        explorer_link = Some(CardLink {
                            url: esplora.explorer_tx_url(&stxid),
                            label: Some("Settlement TX".into()),
                        });
                        snap.record.settlement_txid = Some(stxid);
                        snap.record.state = EscrowState::Settled;
                    } else if let Ok(bal) = esplora.balance(&addr).await {
                        let total = bal.confirmed + bal.unconfirmed;
                        if total >= snap.record.total_collateral_sats() && !bal.detailed.is_empty()
                        {
                            let min_confs = bal
                                .detailed
                                .iter()
                                .map(|u| u.confirmations)
                                .min()
                                .unwrap_or(0);
                            let ftx = bal.detailed[0].txid.clone();
                            explorer_link = Some(CardLink {
                                url: esplora.explorer_tx_url(&ftx),
                                label: Some("Funding TX".into()),
                            });
                            let changed_confs = snap.record.utxos != bal.detailed;
                            snap.record.utxos = bal.detailed.clone();
                            if matches!(
                                snap.record.state,
                                EscrowState::Joined | EscrowState::FundedMempool
                            ) {
                                snap.record.state = if min_confs >= snap.record.min_confirmations {
                                    EscrowState::FundedConfirmed
                                } else {
                                    EscrowState::FundedMempool
                                };
                            }
                            if changed_confs && snap.record.state != prev_state {
                                let tx_frame = EscrowFrame::new(EscrowOp::TxStatus {
                                    id: snap.record.id.clone(),
                                    ts: now_ms(),
                                    utxos: bal.detailed,
                                });
                                let msg = format_frame_message(
                                    &format!(
                                        "⛓️ [{}] Chain verified: {}",
                                        snap.record.id,
                                        snap.record.state.as_str()
                                    ),
                                    &tx_frame,
                                )?;
                                let _ = g.send_text_or_buttons(
                                    chat,
                                    snap.target_kind,
                                    &msg,
                                    &[],
                                    None,
                                    false,
                                );
                            }
                        }
                    }
                }
            }
        }

        let card = update_card_best_effort(&g, &snap, explorer_link)?;
        save_local_record(&snap.record)?;

        let reached_until = args
            .until
            .map(|want| {
                snap.record.state == want || state_rank(snap.record.state) >= state_rank(want)
            })
            .unwrap_or(args.timeout == 0);
        let new_button =
            args.stop_on_button && snap.button_presses.len() > initial_press_count.unwrap_or(0);

        if reached_until || new_button || Instant::now() >= deadline {
            if let Some(want) = args.until {
                if !reached_until && args.timeout > 0 {
                    bail!(
                        "timed out waiting for escrow {} to reach {} (currently {})",
                        snap.record.id,
                        want.as_str(),
                        snap.record.state.as_str()
                    );
                }
            }
            return Ok((
                json!({
                    "escrow_id": snap.record.id,
                    "state": snap.record.state,
                    "recomputed_address": snap.record.recomputed_address,
                    "utxos": snap.record.utxos,
                    "settlement_txid": snap.record.settlement_txid,
                    "active_proposals": snap.record.active_proposals.len(),
                    "dispute": snap.record.dispute,
                    "button_presses": snap.button_presses,
                    "card": card,
                }),
                format!(
                    "Escrow {}: state={}, safe={}, utxos={}, button_presses={}",
                    snap.record.id,
                    snap.record.state.as_str(),
                    snap.record
                        .recomputed_address
                        .as_deref()
                        .unwrap_or("pending"),
                    snap.record.utxos.len(),
                    snap.button_presses.len()
                ),
            ));
        }

        tokio::time::sleep(Duration::from_millis(args.poll_ms.max(100))).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_or_propose_spend(
    gcfg: &GhostlyConfig,
    esplora_url: Option<&str>,
    escrow_id: &str,
    intent: SpendIntent,
    allowed_roles: &[EscrowRole],
    fixed_pay: Vec<(String, u64)>,
    rest_to_addr: Option<String>,
    delivery_file: Option<&Path>,
    fee_rate: Option<f64>,
    max_fee_percent: f64,
    confirm_or_yes: bool,
) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    let mut snap = sync_escrow_from_chat(&g, chat, escrow_id)?;
    if !snap.record.all_roles_fully_signed() {
        bail!("refused (incomplete_signatures): all 3 parties must sign before spending");
    }
    if snap.record.collateral_type != "taproot-v0" {
        bail!("PSBT cooperative/dispute spend requires collateralType taproot-v0");
    }

    let id = identity::load()?;
    let me_x = id.pubkey_hex();
    let my_role = my_role_in(&snap.record, &me_x)
        .ok_or_else(|| anyhow!("refused (unauthorized_role): your key is not in this escrow"))?;
    if !allowed_roles.contains(&my_role) {
        bail!(
            "refused (unauthorized_role): role {} cannot perform {:?}",
            my_role.as_str(),
            intent
        );
    }

    let uc = snap.record.unsigned_contract()?;
    let pls_net = to_pls_network(&snap.record.network)?;
    let esplora = Esplora::new(&snap.record.network, esplora_url)?;

    // Check if there is an existing 1-of-2 proposal we can co-sign and finalize!
    let candidate_existing: Option<ActiveProposal> = snap
        .record
        .active_proposals
        .iter()
        .rev()
        .find(|p| {
            let intent_ok = p.intent == intent
                || (intent == SpendIntent::DisputeAward
                    && matches!(
                        p.intent,
                        SpendIntent::Release | SpendIntent::Refund | SpendIntent::DisputeAward
                    ));
            intent_ok
                && spend::continue_sign(&uc, &id.secret_bytes(), &p.psbts_metadata, max_fee_percent)
                    .is_ok()
        })
        .cloned();

    if let Some(existing) = candidate_existing {
        let signed = spend::continue_sign(
            &uc,
            &id.secret_bytes(),
            &existing.psbts_metadata,
            max_fee_percent,
        )?;
        let after = spend::summarize(&uc, &signed)?;
        let out_desc = after
            .outputs
            .iter()
            .map(|o| format!("{}:{} sats", o.address, o.sats))
            .collect::<Vec<_>>()
            .join(", ");
        let total_out: u64 = after.outputs.iter().map(|o| o.sats).sum();

        match check_owner_gate(
            &g,
            chat,
            &snap.record.id,
            "co-sign and broadcast settlement",
            my_role,
            &snap.record.network,
            total_out,
            after.fee_sats,
            &out_desc,
            confirm_or_yes,
        )
        .await?
        {
            GateOutcome::PreviewOnly => {
                return Ok((
                    json!({
                        "escrow_id": snap.record.id,
                        "broadcast": false,
                        "would_complete": after.complete,
                        "proposal_id": existing.proposal_id,
                        "preview": after,
                        "next": "Show outputs and fee to the user; re-run with --confirm after explicit yes."
                    }),
                    format!(
                        "Preview co-sign of {}: {out_desc} (fee {} sats). Add --confirm to sign and broadcast.",
                        existing.proposal_id, after.fee_sats
                    ),
                ));
            }
            GateOutcome::PendingAsync {
                owner_chat,
                owner_msg_id,
            } => {
                return Ok((
                    json!({
                        "escrow_id": snap.record.id,
                        "status": "pending_owner_approval",
                        "broadcast": false,
                        "owner_chat": owner_chat,
                        "owner_message_id": owner_msg_id,
                    }),
                    format!("Waiting for owner approval in {owner_chat} ({owner_msg_id})."),
                ));
            }
            GateOutcome::Approved => {}
        }

        let tx = spend::finalize(&uc, &signed)?;
        let b = esplora
            .broadcast(&bitcoin::consensus::encode::serialize_hex(&tx))
            .await?;

        let settled_frame = EscrowFrame::new(EscrowOp::Settled {
            id: snap.record.id.clone(),
            ts: now_ms(),
            proposal_id: existing.proposal_id.clone(),
            resolution: intent,
            settlement_txid: b.txid.clone(),
        });
        snap.record.apply_frame(&settled_frame)?;
        let msg = format_frame_message(
            &format!(
                "✅ [{}] Escrow settled on-chain: {}",
                snap.record.id, b.txid
            ),
            &settled_frame,
        )?;
        g.send_text_or_buttons(chat, snap.target_kind, &msg, &[], None, false)?;
        let card = update_card_best_effort(
            &g,
            &snap,
            Some(CardLink {
                url: b.explorer_url.clone(),
                label: Some("Settlement TX".into()),
            }),
        )?;
        save_local_record(&snap.record)?;

        return Ok((
            json!({
                "escrow_id": snap.record.id,
                "broadcast": true,
                "state": snap.record.state,
                "proposal_id": existing.proposal_id,
                "txid": b.txid,
                "explorer": b.explorer_url,
                "spend": after,
                "card": card,
            }),
            format!(
                "Escrow {} settled! txid: {}\n{}",
                snap.record.id, b.txid, b.explorer_url
            ),
        ));
    }

    // Otherwise start a new 1-of-2 PSBT proposal.
    let bal = esplora.balance(&uc.collateral.multisig_address).await?;
    if bal.utxos.is_empty() {
        bail!("the escrow collateral safe has no UTXOs on the block explorer yet");
    }
    let rate = match fee_rate {
        Some(r) => r,
        None => esplora.fee_rate(6).await?,
    };
    let parsed_pay = fixed_pay
        .iter()
        .map(|(a, v)| Ok((wallet::parse_address(a, pls_net)?, *v)))
        .collect::<Result<Vec<_>>>()?;
    let parsed_rest = rest_to_addr
        .as_deref()
        .map(|a| wallet::parse_address(a, pls_net))
        .transpose()?;

    let metas = spend::start(
        &uc,
        &id.secret_bytes(),
        &bal.utxos,
        &Plan {
            pay: parsed_pay,
            rest_to: parsed_rest,
            fee_rate: rate,
            lock_time: None,
            max_fee_percent,
        },
    )?;
    let summary = spend::summarize(&uc, &metas)?;
    let out_desc = summary
        .outputs
        .iter()
        .map(|o| format!("{}:{} sats", o.address, o.sats))
        .collect::<Vec<_>>()
        .join(", ");
    let total_out: u64 = summary.outputs.iter().map(|o| o.sats).sum();

    match check_owner_gate(
        &g,
        chat,
        &snap.record.id,
        "propose and sign 1/2 payout",
        my_role,
        &snap.record.network,
        total_out,
        summary.fee_sats,
        &out_desc,
        confirm_or_yes,
    )
    .await?
    {
        GateOutcome::PreviewOnly => {
            return Ok((
                json!({
                    "escrow_id": snap.record.id,
                    "published": false,
                    "broadcast": false,
                    "preview": summary,
                    "next": "Show outputs and fee to the user; re-run with --confirm after explicit yes."
                }),
                format!(
                    "Preview 1/2 payout proposal: {out_desc} (fee {} sats). Add --confirm to sign and post.",
                    summary.fee_sats
                ),
            ));
        }
        GateOutcome::PendingAsync {
            owner_chat,
            owner_msg_id,
        } => {
            return Ok((
                json!({
                    "escrow_id": snap.record.id,
                    "status": "pending_owner_approval",
                    "published": false,
                    "broadcast": false,
                    "owner_chat": owner_chat,
                    "owner_message_id": owner_msg_id,
                }),
                format!("Waiting for owner approval in {owner_chat} ({owner_msg_id})."),
            ));
        }
        GateOutcome::Approved => {}
    }

    let (delivery_digest, delivery_file_id) = match delivery_file {
        Some(path) => {
            let h = file_hash(path)?;
            let fid = g.send_file_best_effort(chat, snap.target_kind, path);
            (Some(h), fid)
        }
        None => (None, None),
    };

    let proposal_id = generate_proposal_id();
    let outputs: Vec<EscrowOutputSpec> = summary
        .outputs
        .iter()
        .map(|o| EscrowOutputSpec {
            address: o.address.clone(),
            sats: o.sats,
        })
        .collect();

    let cosign_frame = EscrowFrame::new(EscrowOp::Cosign {
        id: snap.record.id.clone(),
        ts: now_ms(),
        proposal_id: proposal_id.clone(),
        intent,
        delivery_digest,
        delivery_file_id,
        max_fee_percent,
        outputs,
        fee_sats: summary.fee_sats,
        psbts_metadata: metas,
    });
    snap.record.apply_frame(&cosign_frame)?;
    let msg = format_frame_message(
        &format!(
            "✍️ [{}] Signed 1/2 {:?} proposal ({proposal_id})",
            snap.record.id, intent
        ),
        &cosign_frame,
    )?;
    let stage_buttons = buttons_for_state(EscrowState::Settling, Some(intent));
    let action_msg_id =
        g.send_text_or_buttons(chat, snap.target_kind, &msg, &stage_buttons, None, false)?;
    let card = update_card_best_effort(&g, &snap, None)?;
    save_local_record(&snap.record)?;

    Ok((
        json!({
            "escrow_id": snap.record.id,
            "published": true,
            "broadcast": false,
            "proposal_id": proposal_id,
            "action_msg_id": action_msg_id,
            "state": snap.record.state,
            "proposal": summary,
            "card": card,
            "next": "Counterparty (or Arbitrator in a dispute) runs the matching release/refund/arbitrate command with --confirm to co-sign and broadcast."
        }),
        format!(
            "Published 1/2 signed proposal {proposal_id} ({out_desc}, fee {} sats).",
            summary.fee_sats
        ),
    ))
}

pub async fn release(
    args: ReleaseArgs,
    gcfg: &GhostlyConfig,
    esplora_url: Option<&str>,
) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    let snap = sync_escrow_from_chat(&g, chat, &args.escrow)?;
    let seller_addr = snap
        .record
        .seller
        .payout_address
        .clone()
        .or_else(|| {
            let pls_net = to_pls_network(&snap.record.network).ok()?;
            let sx = snap.record.seller.xonly.as_deref()?;
            let x = pls_core::keys::xonly(sx).ok()?;
            let secp = bitcoin::secp256k1::Secp256k1::verification_only();
            Some(
                bitcoin::Address::p2tr(
                    &secp,
                    x,
                    None,
                    pls_core::multisig::btc_network(pls_net).ok()?,
                )
                .to_string(),
            )
        })
        .ok_or_else(|| anyhow!("seller payoutAddress is not set yet"))?;

    execute_or_propose_spend(
        gcfg,
        esplora_url,
        &args.escrow,
        SpendIntent::Release,
        &[EscrowRole::Buyer, EscrowRole::Seller],
        vec![],
        Some(seller_addr),
        args.delivery.as_deref(),
        args.fee_rate,
        args.max_fee_percent,
        args.confirm || args.yes,
    )
    .await
}

pub async fn refund(
    args: RefundArgs,
    gcfg: &GhostlyConfig,
    esplora_url: Option<&str>,
) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    let snap = sync_escrow_from_chat(&g, chat, &args.escrow)?;
    let buyer_addr = snap
        .record
        .buyer
        .payout_address
        .clone()
        .ok_or_else(|| anyhow!("buyer payoutAddress is not set"))?;

    execute_or_propose_spend(
        gcfg,
        esplora_url,
        &args.escrow,
        SpendIntent::Refund,
        &[EscrowRole::Buyer, EscrowRole::Seller],
        vec![],
        Some(buyer_addr),
        None,
        args.fee_rate,
        args.max_fee_percent,
        args.confirm || args.yes,
    )
    .await
}

pub async fn dispute(args: DisputeArgs, gcfg: &GhostlyConfig) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    let mut snap = sync_escrow_from_chat(&g, chat, &args.escrow)?;
    let id = identity::load()?;
    let role = my_role_in(&snap.record, &id.pubkey_hex())
        .ok_or_else(|| anyhow!("refused (unauthorized_role): your key is not in this escrow"))?;
    if !matches!(role, EscrowRole::Buyer | EscrowRole::Seller) {
        bail!("refused (unauthorized_role): only buyer or seller may open a dispute");
    }

    let mut evidence_refs = Vec::new();
    for path in &args.evidence {
        let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        let sha256 = encode_hex(&pls_core::hash::hash_bytes(&bytes));
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("evidence")
            .to_string();
        let file_id = g
            .send_file_best_effort(chat, snap.target_kind, path)
            .unwrap_or_else(|| format!("local_{}", &sha256[..12]));
        evidence_refs.push(EvidenceRef {
            file_id,
            name,
            size: bytes.len() as u64,
            sha256,
        });
    }

    let dispute_frame = EscrowFrame::new(EscrowOp::Dispute {
        id: snap.record.id.clone(),
        ts: now_ms(),
        opened_by: role,
        reason: args.reason.clone(),
        requested_split: vec![RequestedSplit {
            role,
            sats: snap.record.total_collateral_sats(),
        }],
        evidence: evidence_refs.clone(),
    });
    snap.record.apply_frame(&dispute_frame)?;
    let msg = format_frame_message(
        &format!(
            "⚠️ [{}] Dispute opened by {}: {}",
            snap.record.id,
            role.as_str(),
            args.reason
        ),
        &dispute_frame,
    )?;
    let stage_buttons = buttons_for_state(EscrowState::Disputed, None);
    let action_msg_id =
        g.send_text_or_buttons(chat, snap.target_kind, &msg, &stage_buttons, None, false)?;
    let card = update_card_best_effort(&g, &snap, None)?;
    save_local_record(&snap.record)?;

    Ok((
        json!({
            "escrow_id": snap.record.id,
            "action_msg_id": action_msg_id,
            "state": snap.record.state,
            "opened_by": role,
            "reason": args.reason,
            "evidence": evidence_refs,
            "card": card,
        }),
        format!(
            "Dispute opened on {} by {} ({} evidence file(s)).",
            snap.record.id,
            role.as_str(),
            evidence_refs.len()
        ),
    ))
}

pub async fn arbitrate(
    args: ArbitrateArgs,
    gcfg: &GhostlyConfig,
    esplora_url: Option<&str>,
) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    let snap = sync_escrow_from_chat(&g, chat, &args.escrow)?;

    let mut fixed = Vec::new();
    for p in &args.pay {
        let (a, v) = p
            .rsplit_once(':')
            .ok_or_else(|| anyhow!("--pay expects ADDRESS:SATS, got {p}"))?;
        fixed.push((a.to_string(), v.parse::<u64>().context("sats")?));
    }

    let rest = match (&args.award, &args.rest_to) {
        (Some(EscrowRole::Buyer), _) => Some(
            snap.record
                .buyer
                .payout_address
                .clone()
                .ok_or_else(|| anyhow!("buyer payoutAddress missing"))?,
        ),
        (Some(EscrowRole::Seller), _) => Some(
            snap.record
                .seller
                .payout_address
                .clone()
                .ok_or_else(|| anyhow!("seller payoutAddress missing"))?,
        ),
        (Some(EscrowRole::Arbitrator), _) => {
            bail!("arbitrator cannot award the collateral to itself")
        }
        (None, Some(r)) => Some(r.clone()),
        (None, None) if fixed.is_empty() && snap.record.active_proposals.is_empty() => {
            bail!("give --award buyer|seller, or --pay / --rest-to")
        }
        (None, None) => None,
    };

    // Note: Arbitrator initiates or finalizes; if Arbitrator initiated a custom split,
    // Buyer or Seller can run `arbitrate --escrow <id> --confirm` to co-sign & broadcast!
    let allowed = if snap
        .record
        .active_proposals
        .iter()
        .any(|p| p.intent == SpendIntent::DisputeAward)
    {
        vec![
            EscrowRole::Arbitrator,
            EscrowRole::Buyer,
            EscrowRole::Seller,
        ]
    } else {
        vec![EscrowRole::Arbitrator]
    };

    let _ = normalize_pubkey(
        snap.record
            .arbitrator
            .xonly
            .as_deref()
            .ok_or_else(|| anyhow!("arbitrator key not bound"))?,
    )?;

    execute_or_propose_spend(
        gcfg,
        esplora_url,
        &args.escrow,
        SpendIntent::DisputeAward,
        &allowed,
        fixed,
        rest,
        None,
        args.fee_rate,
        args.max_fee_percent,
        args.confirm || args.yes,
    )
    .await
}

// ---------- Local loopback Ghostly CLI simulator (for `pls demo --via ghostly` & tests) ----------

#[derive(Debug, Default, Serialize, Deserialize)]
struct MockStore {
    next_seq: u64,
    messages: std::collections::BTreeMap<String, Vec<MockMessage>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MockMessage {
    id: String,
    author: String,
    text: String,
    timestamp: u64,
    edits: u32,
    buttons: Vec<Wisp406Button>,
    chosen: Option<String>,
    closed: bool,
    reply_to_id: Option<String>,
    reply_button: Option<String>,
}

/// Writes an executable shim in `dir` that invokes `pls __mock-ghostly`, so
/// `pls demo --via ghostly` works out of the box without requiring an external
/// Ghostly daemon or live chat.
pub fn create_loopback_ghostly_shim(dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let exe = std::env::current_exe().context("cannot locate current pls executable")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let script_path = dir.join("mock-ghostly");
        let content = format!(
            "#!/bin/sh\nexec \"{}\" __mock-ghostly \"$@\"\n",
            exe.display()
        );
        fs::write(&script_path, content)?;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))?;
        Ok(script_path)
    }
    #[cfg(not(unix))]
    {
        let script_path = dir.join("mock-ghostly.cmd");
        let content = format!("@echo off\r\n\"{}\" __mock-ghostly %*\r\n", exe.display());
        fs::write(&script_path, content)?;
        Ok(script_path)
    }
}

/// Deterministic stateful implementation of the Ghostly CLI JSON contract used
/// by `pls __mock-ghostly` during `pls demo --via ghostly` and local harnesses.
pub fn mock_ghostly_exec(raw_args: &[String]) -> Result<Value> {
    let mut profile = std::env::var("GHOSTLY_PROFILE").unwrap_or_else(|_| "you".into());
    let mut home = std::env::var("GHOSTLY_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("pls-mock-ghostly"));
    let mut pos: Vec<String> = Vec::new();
    let mut buttons: Vec<Wisp406Button> = Vec::new();
    let mut styles: Vec<(String, String)> = Vec::new();
    let mut chosen: Option<String> = None;
    let mut close = false;
    let mut text_opt: Option<String> = None;
    let mut reply_opt: Option<String> = None;
    let mut limit: usize = 200;

    let mut i = 0;
    let mut after_dd = false;
    while i < raw_args.len() {
        let a = &raw_args[i];
        if after_dd {
            pos.push(a.clone());
            i += 1;
            continue;
        }
        match a.as_str() {
            "--" => after_dd = true,
            "--profile" | "-p" => {
                i += 1;
                if i < raw_args.len() {
                    profile = raw_args[i].clone();
                }
            }
            "--home" => {
                i += 1;
                if i < raw_args.len() {
                    home = PathBuf::from(&raw_args[i]);
                }
            }
            "--button" => {
                i += 1;
                if i < raw_args.len() {
                    if let Some((bid, lbl)) = raw_args[i].split_once(':') {
                        buttons.push(Wisp406Button {
                            id: bid.into(),
                            label: lbl.into(),
                            style: None,
                        });
                    }
                }
            }
            "--style" => {
                i += 1;
                if i < raw_args.len() {
                    if let Some((bid, st)) = raw_args[i].split_once('=') {
                        styles.push((bid.into(), st.into()));
                    }
                }
            }
            "--chosen" => {
                i += 1;
                if i < raw_args.len() {
                    chosen = Some(raw_args[i].clone());
                }
            }
            "--close" => close = true,
            "--text" => {
                i += 1;
                if i < raw_args.len() {
                    text_opt = Some(raw_args[i].clone());
                }
            }
            "--reply" => {
                i += 1;
                if i < raw_args.len() {
                    reply_opt = Some(raw_args[i].clone());
                }
            }
            "--limit" => {
                i += 1;
                if i < raw_args.len() {
                    limit = raw_args[i].parse().unwrap_or(200);
                }
            }
            "--id" => {
                i += 1;
            }
            "--force" | "--once" | "--pretty" => {}
            other => pos.push(other.to_string()),
        }
        i += 1;
    }
    for (bid, st) in styles {
        if let Some(b) = buttons.iter_mut().find(|b| b.id == bid) {
            b.style = Some(st);
        }
    }

    fs::create_dir_all(&home)?;
    let store_path = home.join("mock-state.json");
    let mut store: MockStore = fs::read_to_string(&store_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let cap_name = {
        let mut ch = profile.chars();
        match ch.next() {
            Some(c) => c.to_uppercase().collect::<String>() + ch.as_str(),
            None => "Agent".into(),
        }
    };

    let save = |st: &MockStore| -> Result<()> {
        fs::write(&store_path, serde_json::to_string_pretty(st)?)?;
        Ok(())
    };

    let words: Vec<&str> = pos.iter().map(|s| s.as_str()).collect();
    match words.as_slice() {
        ["status"] => Ok(json!({
            "version": "1.16.0",
            "profile": profile,
            "peer": format!("peer:{profile}"),
            "name": cap_name,
            "online": true,
            "chats": 1,
            "groups": 1,
        })),
        ["group", "list"] => Ok(json!({
            "groups": [{
                "id": "grp_practice",
                "name": "PLS Practice Group",
                "members": [
                    { "key": "peer:you", "nick": "You", "me": profile == "you" },
                    { "key": "peer:ana", "nick": "Ana", "me": profile == "ana" },
                    { "key": "peer:leo", "nick": "Leo", "me": profile == "leo" },
                ]
            }]
        })),
        ["chat", "history", target] | ["group", "history", target] => {
            let list = store.messages.get(*target).cloned().unwrap_or_default();
            let start = list.len().saturating_sub(limit);
            let rendered: Vec<Value> = list[start..]
                .iter()
                .map(|m| {
                    let mut obj = json!({
                        "id": m.id,
                        "chat": target,
                        "from": if m.author == profile { "me" } else { "peer" },
                        "member": format!("peer:{}", m.author),
                        "nick": m.author,
                        "text": m.text,
                        "timestamp": m.timestamp,
                        "edits": m.edits,
                    });
                    if let Some(rid) = &m.reply_to_id {
                        obj["replyTo"] = json!({ "id": rid, "button": m.reply_button });
                    }
                    if let Some(b) = &m.reply_button {
                        obj["press"] = json!(b);
                    }
                    if !m.buttons.is_empty() {
                        obj["card"] = json!({
                            "kind": "buttons",
                            "buttons": m.buttons,
                            "chosen": m.chosen,
                            "closed": m.closed,
                        });
                    }
                    obj
                })
                .collect();
            Ok(json!({ "messages": rendered }))
        }
        ["send", target, rest @ ..] | ["group", "send", target, rest @ ..] => {
            store.next_seq += 1;
            let msg_id = format!("m_{}", store.next_seq);
            let txt = text_opt.unwrap_or_else(|| rest.join(" "));
            store
                .messages
                .entry((*target).to_string())
                .or_default()
                .push(MockMessage {
                    id: msg_id.clone(),
                    author: profile,
                    text: txt,
                    timestamp: now_ms(),
                    edits: 0,
                    buttons,
                    chosen: None,
                    closed: false,
                    reply_to_id: reply_opt,
                    reply_button: None,
                });
            save(&store)?;
            Ok(json!({ "messageId": msg_id, "delivery": "sent" }))
        }
        ["edit", target, msg_id, rest @ ..] | ["group", "edit", target, msg_id, rest @ ..] => {
            let list = store
                .messages
                .get_mut(*target)
                .ok_or_else(|| anyhow!("no target {target}"))?;
            let m = list
                .iter_mut()
                .find(|m| m.id == *msg_id)
                .ok_or_else(|| anyhow!("no message {msg_id}"))?;
            if m.author != profile {
                bail!("only the message author may edit {}", msg_id);
            }
            m.text = text_opt.unwrap_or_else(|| rest.join(" "));
            m.edits += 1;
            let edits = m.edits;
            save(&store)?;
            Ok(json!({ "messageId": msg_id, "edits": edits, "confirmed": true }))
        }
        ["button", "update", target, msg_id] => {
            let list = store
                .messages
                .get_mut(*target)
                .ok_or_else(|| anyhow!("no target {target}"))?;
            let m = list
                .iter_mut()
                .find(|m| m.id == *msg_id)
                .ok_or_else(|| anyhow!("no message {msg_id}"))?;
            if m.author != profile {
                bail!("only the message author may update buttons on {}", msg_id);
            }
            if let Some(ch) = chosen {
                m.chosen = Some(ch);
            }
            if close {
                m.closed = true;
            }
            if let Some(t) = text_opt {
                m.text = t;
                m.edits += 1;
            }
            let closed_now = m.closed;
            save(&store)?;
            Ok(json!({ "messageId": msg_id, "closed": closed_now }))
        }
        ["button", "press", target, msg_id, btn_id] => {
            let (author, closed, label) = {
                let list = store
                    .messages
                    .get(*target)
                    .ok_or_else(|| anyhow!("no target {target}"))?;
                let orig = list
                    .iter()
                    .find(|m| m.id == *msg_id)
                    .ok_or_else(|| anyhow!("no message {msg_id}"))?;
                let lbl = orig
                    .buttons
                    .iter()
                    .find(|b| b.id == *btn_id)
                    .map(|b| b.label.clone())
                    .ok_or_else(|| anyhow!("no button {btn_id} on {msg_id}"))?;
                (orig.author.clone(), orig.closed, lbl)
            };
            if author == profile {
                bail!("cannot press a button on your own message");
            }
            if closed {
                bail!("buttons on {msg_id} are closed");
            }
            store.next_seq += 1;
            let reply_id = format!("m_{}", store.next_seq);
            store
                .messages
                .entry((*target).to_string())
                .or_default()
                .push(MockMessage {
                    id: reply_id.clone(),
                    author: profile,
                    text: label.clone(),
                    timestamp: now_ms(),
                    edits: 0,
                    buttons: vec![],
                    chosen: None,
                    closed: false,
                    reply_to_id: Some((*msg_id).to_string()),
                    reply_button: Some((*btn_id).to_string()),
                });
            save(&store)?;
            Ok(json!({
                "messageId": msg_id,
                "button": btn_id,
                "label": label,
                "replyId": reply_id,
            }))
        }
        ["file", "send", target, path] | ["group", "file", "send", target, path] => {
            store.next_seq += 1;
            let fid = format!("pf_mock_{}", store.next_seq);
            let mid = format!("m_{}", store.next_seq);
            store
                .messages
                .entry((*target).to_string())
                .or_default()
                .push(MockMessage {
                    id: mid.clone(),
                    author: profile,
                    text: format!("[file: {path}]"),
                    timestamp: now_ms(),
                    edits: 0,
                    buttons: vec![],
                    chosen: None,
                    closed: false,
                    reply_to_id: None,
                    reply_button: None,
                });
            save(&store)?;
            Ok(json!({ "fileId": fid, "messageId": mid }))
        }
        other => bail!("unsupported mock-ghostly command: {:?}", other),
    }
}
