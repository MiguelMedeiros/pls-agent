//! Native Ghostly P2P/group transport (`--via ghostly`) implementing WISP 208
//! (`pls-escrow/1` frames, in-place `kind: "escrow"` status cards, WISP 406
//! action buttons, human-in-the-loop `ownerChat` confirmation, and `pls-market/1`
//! signed marketplace listings).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::str::FromStr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use bitcoin::{Address, OutPoint, Txid};
use clap::Args;
use nostr_sdk::prelude::Keys;
use pls_core::contract::UnsignedContract;
use pls_core::keys::{encode_hex, normalize_pubkey, to_npub};
use pls_core::social::ListingType;
use pls_core::spend::{self, Plan};
use pls_core::wallet;
use pls_core::wisp208::{
    buttons_for_state, generate_escrow_id, generate_market_id, generate_proposal_id,
    is_unpinned_peer, is_valid_escrow_id, is_valid_market_id, is_z32_key, network_display_label,
    normalize_escrow_network, parse_pls_market_message, reduce_market_envelopes, sign_dispute,
    sign_payout_bind, sign_role_bind, sign_settled, status_card_text, to_pls_network, to_z32,
    verify_card_for_funding, ActiveProposal, CardLink, EscrowCard, EscrowFrame, EscrowOp,
    EscrowOutputSpec, EscrowRecord, EscrowRole, EscrowState, EvidenceRef, GhostlyMarketEnvelope,
    ProposedRoleSlot, ProposedRoles, RequestedSplit, SpendIntent, Wisp406Button,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::esplora::Esplora;
use crate::file_hash;
use crate::identity::{self, Identity};
use crate::social::MarketCmd;

type Out = (Value, String);

const HISTORY_PAGE_SIZE: usize = 200;
const MAX_HISTORY_PAGES: usize = 50;

pub fn validate_cli_token<'a>(raw: &'a str, label: &str) -> Result<&'a str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("invalid {label}: value must not be empty");
    }
    if trimmed.len() > 256 {
        bail!("invalid {label}: exceeds 256 characters");
    }
    if trimmed.starts_with('-') {
        bail!("invalid {label} `{trimmed}`: must not start with `-`");
    }
    if trimmed.chars().any(|c| c.is_control()) {
        bail!("invalid {label}: control characters are not allowed");
    }
    Ok(trimmed)
}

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
        let raw = override_chat
            .or(self.chat.as_deref())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                anyhow!("Ghostly transport requires --chat <CHAT_OR_GROUP> (or PLS_GHOSTLY_CHAT)")
            })?;
        validate_cli_token(raw, "chat/group target")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Chat,
    Group,
}

#[derive(Debug, Clone)]
pub struct PeerContext {
    pub my_peer: Option<String>,
    pub remote_peer: Option<String>,
    pub my_label: String,
}

pub struct GhostlyCli<'a> {
    pub cfg: &'a GhostlyConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ButtonPressEvent {
    pub reply_id: String,
    pub message_id: String,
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

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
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

pub fn format_market_message(summary: &str, env: &GhostlyMarketEnvelope) -> Result<String> {
    let wire = env.to_wire_json()?;
    Ok(format!("{summary}\n```pls-market\n{wire}\n```"))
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

fn extract_pressed_button(m: &Value) -> Option<(Option<&str>, String)> {
    if let Some(press_obj) = m.get("press").filter(|v| v.is_object()) {
        let btn = press_obj["button"].as_str()?.trim().to_ascii_lowercase();
        let mid = press_obj["messageId"]
            .as_str()
            .or_else(|| m["replyTo"]["id"].as_str());
        return Some((mid, btn));
    }
    if let Some(btn_str) = m["press"]
        .as_str()
        .or_else(|| m["replyTo"]["button"].as_str())
    {
        let mid = m["replyTo"]["id"].as_str();
        return Some((mid, btn_str.trim().to_ascii_lowercase()));
    }
    None
}

impl<'a> GhostlyCli<'a> {
    pub fn new(cfg: &'a GhostlyConfig) -> Self {
        Self { cfg }
    }

    pub fn run_json(&self, args: &[&str]) -> Result<Value> {
        self.run_json_with_stdin(args, None)
    }

    pub fn run_json_with_stdin(&self, args: &[&str], stdin_body: Option<&str>) -> Result<Value> {
        let mut cmd = ProcessCommand::new(&self.cfg.bin);
        if let Some(p) = &self.cfg.profile {
            if !p.trim().is_empty() {
                let valid_p = validate_cli_token(p, "ghostly-profile")?;
                cmd.arg("--profile").arg(valid_p);
            }
        }
        if let Some(h) = &self.cfg.ghostly_home {
            cmd.arg("--home").arg(h);
        }
        cmd.args(args);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        if stdin_body.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to run ghostly binary `{}`", self.cfg.bin))?;
        if let Some(body) = stdin_body {
            if let Some(mut child_in) = child.stdin.take() {
                child_in
                    .write_all(body.as_bytes())
                    .context("failed to write message body to ghostly stdin")?;
            }
        }
        let output = child
            .wait_with_output()
            .with_context(|| format!("failed waiting on ghostly binary `{}`", self.cfg.bin))?;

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
        let target = validate_cli_token(target, "chat/group target")?;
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

    pub fn peer_context(
        &self,
        target: &str,
        kind: TargetKind,
        local_xonly: Option<&str>,
    ) -> Result<PeerContext> {
        let target = validate_cli_token(target, "chat/group target")?;
        let status = self.run_json(&["status"]).unwrap_or_else(|_| json!({}));
        let profile = status["profile"].as_str().unwrap_or("default").to_string();
        let my_label = status["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&profile)
            .to_string();

        if kind == TargetKind::Group {
            if let Ok(groups) = self.run_json(&["group", "list"]) {
                if let Some(arr) = groups["groups"].as_array() {
                    for g in arr {
                        if g["id"].as_str() == Some(target) || g["name"].as_str() == Some(target) {
                            if let Some(me_key) = g["me"].as_str().filter(|s| !s.is_empty()) {
                                return Ok(PeerContext {
                                    my_peer: Some(me_key.to_string()),
                                    remote_peer: None,
                                    my_label,
                                });
                            }
                            if let Some(members) = g["members"].as_array() {
                                if let Some(me) =
                                    members.iter().find(|m| m["me"].as_bool() == Some(true))
                                {
                                    if let Some(k) = me["key"].as_str().filter(|s| !s.is_empty()) {
                                        return Ok(PeerContext {
                                            my_peer: Some(k.to_string()),
                                            remote_peer: None,
                                            my_label,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
            return Ok(PeerContext {
                my_peer: local_xonly.map(|x| format!("xonly:{x}")),
                remote_peer: None,
                my_label,
            });
        }

        let mut remote_peer = self.run_json(&["chat", "show", target]).ok().and_then(|v| {
            v["peer"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
        });
        let mut my_peer = None;
        if let Ok(st) = self.run_json(&["engine", "getState"]) {
            if let Some(links) = st["links"].as_array() {
                for l in links {
                    let matches_target = l["id"].as_str() == Some(target)
                        || l["label"].as_str() == Some(target)
                        || l["peerNick"].as_str() == Some(target)
                        || (remote_peer.is_some()
                            && l["peerPubKeyZ32"].as_str() == remote_peer.as_deref());
                    if matches_target {
                        if let Some(mine) = l["myPubKeyZ32"].as_str().filter(|s| !s.is_empty()) {
                            my_peer = Some(mine.to_string());
                        }
                        if remote_peer.is_none() {
                            remote_peer = l["peerPubKeyZ32"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .map(String::from);
                        }
                        break;
                    }
                }
            }
        }
        if my_peer.is_none() {
            my_peer = local_xonly.map(|x| format!("xonly:{x}"));
        }
        Ok(PeerContext {
            my_peer,
            remote_peer,
            my_label,
        })
    }

    pub fn my_peer_and_label(
        &self,
        target: &str,
        kind: TargetKind,
        local_xonly: &str,
    ) -> Result<(String, String)> {
        let pctx = self.peer_context(target, kind, Some(local_xonly))?;
        let peer = pctx
            .my_peer
            .unwrap_or_else(|| format!("xonly:{local_xonly}"));
        Ok((peer, pctx.my_label))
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
        let target = validate_cli_token(target, "chat/group target")?;
        let mut owned: Vec<String> = match kind {
            TargetKind::Chat => vec!["send".into(), target.into()],
            TargetKind::Group => vec!["group".into(), "send".into(), target.into()],
        };
        owned.push("--stdin".into());
        owned.push("--force".into());
        if !buttons.is_empty() {
            for b in buttons {
                validate_cli_token(&b.id, "button id")?;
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
                let valid_bid = validate_cli_token(bid, "buttons card id")?;
                owned.push("--id".into());
                owned.push(valid_bid.into());
            }
        }

        let refs: Vec<&str> = owned.iter().map(|s| s.as_str()).collect();
        let resp = self.run_json_with_stdin(&refs, Some(text))?;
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
        let target = validate_cli_token(target, "chat/group target")?;
        let message_id = validate_cli_token(message_id, "message id")?;
        let edit_res = match kind {
            TargetKind::Chat => self.run_json_with_stdin(
                &["edit", target, message_id, "--stdin", "--force"],
                Some(new_text),
            ),
            TargetKind::Group => self.run_json_with_stdin(
                &["group", "edit", target, message_id, "--stdin", "--force"],
                Some(new_text),
            ),
        };
        if close_buttons {
            let _ = self.run_json(&["button", "update", target, message_id, "--close", "--force"]);
        }
        Ok(edit_res.is_ok())
    }

    pub fn send_file_best_effort(&self, target: &str, path: &Path) -> Option<String> {
        let target = validate_cli_token(target, "chat/group target").ok()?;
        let p = path.to_str()?;
        let v = self.run_json(&["file", "send", target, "--", p]).ok()?;
        v["fileId"]
            .as_str()
            .or_else(|| v["file"]["id"].as_str())
            .or_else(|| v["messageId"].as_str())
            .map(String::from)
    }

    pub fn history_page(
        &self,
        target: &str,
        kind: TargetKind,
        limit: usize,
        before: Option<&str>,
    ) -> Result<(Vec<Value>, bool)> {
        let target = validate_cli_token(target, "chat/group target")?;
        let lim = limit.to_string();
        let mut args: Vec<&str> = match kind {
            TargetKind::Chat => vec!["chat", "history", target, "--limit", &lim],
            TargetKind::Group => vec!["group", "history", target, "--limit", &lim],
        };
        let validated_before = match before {
            Some(b) => Some(validate_cli_token(b, "before cursor")?),
            None => None,
        };
        if let Some(b) = validated_before {
            args.push("--before");
            args.push(b);
        }
        let v = self.run_json(&args)?;
        let msgs = v["messages"].as_array().cloned().unwrap_or_default();
        let more = v["more"].as_bool().unwrap_or(false);
        Ok((msgs, more))
    }

    pub fn history(&self, target: &str, kind: TargetKind, limit: usize) -> Result<Vec<Value>> {
        Ok(self.history_page(target, kind, limit, None)?.0)
    }
}

fn sender_peer_of(m: &Value, kind: TargetKind, pctx: &PeerContext) -> Option<String> {
    match kind {
        TargetKind::Group => m["member"].as_str().map(String::from).or_else(|| {
            (m["from"].as_str() == Some("me"))
                .then(|| pctx.my_peer.clone())
                .flatten()
        }),
        TargetKind::Chat => match m["from"].as_str() {
            Some("me") => pctx.my_peer.clone(),
            Some("peer") => pctx.remote_peer.clone(),
            _ => None,
        },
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

fn load_local_record(escrow_id: &str, chat_or_group: &str) -> Option<EscrowRecord> {
    let path = escrow_store_path(escrow_id).ok()?;
    let raw = fs::read_to_string(path).ok()?;
    let rec: EscrowRecord = serde_json::from_str(&raw).ok()?;
    if rec.id == escrow_id && rec.chat_or_group == chat_or_group {
        Some(rec)
    } else {
        None
    }
}

fn save_local_record(rec: &EscrowRecord) -> Result<()> {
    let path = escrow_store_path(&rec.id)?;
    fs::write(path, serde_json::to_string_pretty(rec)?)?;
    Ok(())
}

fn page_has_cached_origin_propose(
    page: &[Value],
    kind: TargetKind,
    pctx: &PeerContext,
    chat_or_group: &str,
    cached: &EscrowRecord,
) -> bool {
    for m in page {
        let Some(sp) = sender_peer_of(m, kind, pctx) else {
            continue;
        };
        let Some(text) = m["text"].as_str() else {
            continue;
        };
        for raw_frame in extract_fenced_blocks(text, "pls-escrow") {
            let Ok(f) = EscrowFrame::from_wire_json(&raw_frame) else {
                continue;
            };
            if f.contract_id() == cached.id && matches!(f.op, EscrowOp::Propose { .. }) {
                if let Ok(rec) =
                    EscrowRecord::from_propose_authenticated(chat_or_group, &f, Some(&sp))
                {
                    if rec.buyer.peer == cached.buyer.peer
                        && rec.buyer.xonly == cached.buyer.xonly
                        && rec.terms_hash == cached.terms_hash
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn fetch_history_for_escrow(
    g: &GhostlyCli<'_>,
    chat_or_group: &str,
    kind: TargetKind,
    pctx: &PeerContext,
    cached: Option<&EscrowRecord>,
) -> Result<Vec<Value>> {
    let mut pages: Vec<Vec<Value>> = Vec::new();
    let mut before_cursor: Option<String> = None;

    for _ in 0..MAX_HISTORY_PAGES {
        let (page, more) = g.history_page(
            chat_or_group,
            kind,
            HISTORY_PAGE_SIZE,
            before_cursor.as_deref(),
        )?;
        if page.is_empty() {
            break;
        }
        let found_verified_origin = cached
            .map(|c| page_has_cached_origin_propose(&page, kind, pctx, chat_or_group, c))
            .unwrap_or(false);
        let oldest_id = page
            .first()
            .and_then(|m| m["id"].as_str())
            .filter(|s| !s.is_empty())
            .map(String::from);
        pages.push(page);
        if found_verified_origin || !more || oldest_id.is_none() || oldest_id == before_cursor {
            break;
        }
        before_cursor = oldest_id;
    }

    pages.reverse();
    let mut seen_ids = BTreeSet::new();
    let mut all = Vec::new();
    for page in pages {
        for m in page {
            if let Some(id) = m["id"].as_str() {
                if !id.is_empty() && !seen_ids.insert(id.to_string()) {
                    continue;
                }
            }
            all.push(m);
        }
    }
    Ok(all)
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
    let local_xonly = identity::load().ok().map(|id| id.pubkey_hex());
    let pctx = g.peer_context(chat_or_group, kind, local_xonly.as_deref())?;
    let cached = load_local_record(escrow_id, chat_or_group);
    let msgs = fetch_history_for_escrow(g, chat_or_group, kind, &pctx, cached.as_ref())?;

    let mut frames_with_sender: Vec<(String, String, EscrowFrame)> = Vec::new();
    let mut latest_card: Option<EscrowCard> = None;
    let mut escrow_msg_ids: BTreeSet<String> = BTreeSet::new();

    for m in &msgs {
        let msg_id = m["id"].as_str().unwrap_or_default().to_string();
        let sender_peer = sender_peer_of(m, kind, &pctx);

        if let Some(card_obj) = m.get("card") {
            if card_obj["kind"].as_str() == Some("escrow")
                && card_obj["id"].as_str() == Some(escrow_id)
            {
                if let Ok(c) = serde_json::from_value::<EscrowCard>(card_obj.clone()) {
                    if !msg_id.is_empty() {
                        escrow_msg_ids.insert(msg_id.clone());
                    }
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
                    if !msg_id.is_empty() {
                        escrow_msg_ids.insert(msg_id.clone());
                    }
                    latest_card = Some(c);
                }
            }
        }
        for raw_frame in extract_fenced_blocks(text, "pls-escrow") {
            let Some(sp) = sender_peer.as_deref() else {
                eprintln!(
                    "warning: skipping pls-escrow block in message {msg_id} with unauthenticated sender"
                );
                continue;
            };
            let f = match EscrowFrame::from_wire_json(&raw_frame) {
                Ok(parsed) => parsed,
                Err(err) => {
                    eprintln!(
                        "warning: skipping malformed pls-escrow block in message {msg_id}: {err:#}"
                    );
                    continue;
                }
            };
            if f.contract_id() == escrow_id {
                frames_with_sender.push((msg_id.clone(), sp.to_string(), f));
            }
        }
    }

    let mut record_opt: Option<EscrowRecord> = None;
    let mut start_idx = 0usize;
    for (idx, (msg_id, sender_peer, frame)) in frames_with_sender.iter().enumerate() {
        if matches!(frame.op, EscrowOp::Propose { .. }) {
            match EscrowRecord::from_propose_authenticated(
                chat_or_group,
                frame,
                Some(sender_peer.as_str()),
            ) {
                Ok(rec) => {
                    if let Some(c) = &cached {
                        if rec.buyer.peer != c.buyer.peer
                            || rec.buyer.xonly != c.buyer.xonly
                            || rec.terms_hash != c.terms_hash
                        {
                            eprintln!(
                                "warning: ignoring conflicting escrow.propose in message {msg_id} (does not match cached origin)"
                            );
                            continue;
                        }
                    }
                    if !msg_id.is_empty() {
                        escrow_msg_ids.insert(msg_id.clone());
                    }
                    record_opt = Some(rec);
                    start_idx = idx + 1;
                    break;
                }
                Err(err) => {
                    eprintln!(
                        "warning: skipping invalid escrow.propose in message {msg_id}: {err:#}"
                    );
                }
            }
        }
    }

    let mut record = match record_opt {
        Some(rec) => rec,
        None => cached.clone().ok_or_else(|| {
            anyhow!(
                "escrow {escrow_id} not found in Ghostly {} {chat_or_group}",
                if kind == TargetKind::Group {
                    "group"
                } else {
                    "chat"
                }
            )
        })?,
    };

    for (msg_id, sender_peer, frame) in frames_with_sender.iter().skip(start_idx) {
        match record.apply_frame_authenticated(frame, Some(sender_peer.as_str())) {
            Ok(()) => {
                if !msg_id.is_empty() {
                    escrow_msg_ids.insert(msg_id.clone());
                }
            }
            Err(err) => {
                eprintln!(
                    "warning: ignoring rejected pls-escrow frame in message {msg_id}: {err:#}"
                );
            }
        }
    }

    if let Some(c) = cached {
        for aid in c.action_msg_ids {
            if !record.action_msg_ids.contains(&aid) {
                record.action_msg_ids.push(aid);
            }
        }
        if record.utxos.is_empty()
            && c.recomputed_address.is_some()
            && c.recomputed_address == record.recomputed_address
        {
            record.utxos = c.utxos;
        }
    }

    if let Some(cmid) = &record.card_msg_id {
        escrow_msg_ids.insert(cmid.clone());
    }
    for aid in &record.action_msg_ids {
        escrow_msg_ids.insert(aid.clone());
    }

    // Collect WISP 406 button presses strictly replying to this escrow's card or stage messages.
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
    let mut seen_replies = BTreeSet::new();
    for m in &msgs {
        let reply_id = m["id"].as_str().unwrap_or_default().to_string();
        if reply_id.is_empty() {
            continue;
        }
        let parsed = extract_pressed_button(m).or_else(|| {
            let target_id = m["replyTo"]["id"].as_str()?;
            let txt = m["text"].as_str()?.trim().to_ascii_lowercase();
            let btn = known_buttons
                .iter()
                .find(|&&b| b == txt || txt == b.replace('_', " "))
                .map(|&b| b.to_string())?;
            Some((Some(target_id), btn))
        });
        if let Some((Some(target_msg_id), btn)) = parsed {
            if escrow_msg_ids.contains(target_msg_id)
                && known_buttons.contains(&btn.as_str())
                && seen_replies.insert(reply_id.clone())
            {
                presses.push(ButtonPressEvent {
                    reply_id,
                    message_id: target_msg_id.to_string(),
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

fn validate_owner_chat_target<'a>(
    g: &GhostlyCli<'_>,
    escrow_chat: &str,
    raw_owner_opt: Option<&'a str>,
) -> Result<Option<&'a str>> {
    let Some(raw_owner) = raw_owner_opt.filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let owner_chat = validate_cli_token(raw_owner, "owner-chat")?;
    let escrow_trimmed = validate_cli_token(escrow_chat, "chat/group target")?;
    if owner_chat == escrow_trimmed {
        bail!("refused (unsafe_owner_chat): --owner-chat must be your private chat with your human owner, never the escrow counterparty or group chat");
    }
    let owner_kind = g.detect_target(owner_chat)?;
    if owner_kind != TargetKind::Chat {
        bail!("refused (unsafe_owner_chat): --owner-chat must be a 1:1 paired owner chat, not a group");
    }
    let owner_info = g.run_json(&["chat", "show", owner_chat]).map_err(|e| {
        anyhow!(
            "refused (unsafe_owner_chat): --owner-chat {owner_chat} is not a valid 1:1 paired chat: {e:#}"
        )
    })?;
    let owner_id = owner_info["id"].as_str();
    let owner_peer = owner_info["peer"].as_str();
    if owner_id == Some(escrow_trimmed) {
        bail!("refused (unsafe_owner_chat): --owner-chat resolves to the same 1:1 chat as --chat");
    }
    if let Ok(escrow_info) = g.run_json(&["chat", "show", escrow_trimmed]) {
        if (owner_id.is_some() && owner_id == escrow_info["id"].as_str())
            || (owner_peer.is_some() && owner_peer == escrow_info["peer"].as_str())
        {
            bail!("refused (unsafe_owner_chat): --owner-chat resolves to the same 1:1 chat or peer as --chat");
        }
    }
    Ok(Some(owner_chat))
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
    // Always enforce `--owner-chat` / `PLS_OWNER_CHAT` first so `--confirm` cannot bypass it.
    if let Some(owner_chat) =
        validate_owner_chat_target(g, escrow_chat, g.cfg.owner_chat.as_deref())?
    {
        if amount_sats <= g.cfg.auto_approve_sats {
            if confirm_or_yes || g.cfg.auto_approve_sats > 0 {
                return Ok(GateOutcome::Approved);
            }
            return Ok(GateOutcome::PreviewOnly);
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
        let nonce = &Keys::generate().public_key().to_hex()[..8];
        let bid = format!("pls-ok-{}-{nonce}", &escrow_id[4..12.min(escrow_id.len())]);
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
                let pressed = extract_pressed_button(m);
                let target_mid = pressed
                    .as_ref()
                    .and_then(|(mid, _)| *mid)
                    .or_else(|| m["replyTo"]["id"].as_str());
                if target_mid != Some(owner_msg_id.as_str()) {
                    continue;
                }
                let choice = pressed
                    .map(|(_, btn)| btn)
                    .or_else(|| m["text"].as_str().map(|s| s.trim().to_ascii_lowercase()));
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
                        bail!(
                            "refused (owner_rejected): owner rejected {action_name} for {escrow_id}"
                        );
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

    if confirm_or_yes {
        Ok(GateOutcome::Approved)
    } else {
        Ok(GateOutcome::PreviewOnly)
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
    /// Optional pinned Ghostly peer/member key for Seller (`open:seller` or `*` allows any member to claim).
    #[arg(long, default_value = "open:seller")]
    pub seller_peer: String,
    /// Optional pinned Ghostly peer/member key for Arbitrator (`open:arbitrator` or `*` allows any member to claim).
    #[arg(long, default_value = "open:arbitrator")]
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
    /// Allow funding even if the Taproot safe already holds unrelated UTXOs on Esplora.
    #[arg(long)]
    pub shared_address: bool,
    /// Confirm and broadcast (when --owner-chat is set, still requires owner WISP 406 approval above threshold).
    #[arg(long)]
    pub confirm: bool,
    /// Alias for --confirm when approved interactively without --owner-chat.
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
    /// Allow auto-completing contractSig even if the Taproot safe already holds UTXOs on Esplora.
    #[arg(long)]
    pub shared_address: bool,
}

#[derive(Args, Debug, Clone)]
pub struct ReleaseArgs {
    /// Escrow contract id (`esc_...`).
    #[arg(long)]
    pub escrow: String,
    /// Optional deliverable file to send and pin by SHA-256 (`deliveryDigest`).
    #[arg(long)]
    pub delivery: Option<PathBuf>,
    /// Optional explicit proposal id (`sp_...`) to co-sign.
    #[arg(long)]
    pub proposal: Option<String>,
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
    /// Optional explicit proposal id (`sp_...`) to co-sign.
    #[arg(long)]
    pub proposal: Option<String>,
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
    /// Explicit arbitrator proposal id (`sp_...`) when co-signing a custom split.
    #[arg(long)]
    pub proposal: Option<String>,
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
    let me_x = id.pubkey_hex();
    let (my_peer, my_label) = g.my_peer_and_label(chat, kind, &me_x)?;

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
    let payout_sig = sign_payout_bind(
        &id.secret_bytes(),
        &escrow_id,
        EscrowRole::Buyer,
        &payout,
        &terms_hash,
    )?;

    let seller_peer_norm = if args.seller_peer.trim() == "*" || args.seller_peer.trim().is_empty() {
        "open:seller".to_string()
    } else {
        args.seller_peer.trim().to_string()
    };
    let arb_peer_norm =
        if args.arbitrator_peer.trim() == "*" || args.arbitrator_peer.trim().is_empty() {
            "open:arbitrator".to_string()
        } else {
            args.arbitrator_peer.trim().to_string()
        };

    let terms_file_id = g.send_file_best_effort(chat, &args.document);
    let ts = now_ms();

    let make_roles = || {
        Box::new(ProposedRoles {
            buyer: ProposedRoleSlot {
                peer: my_peer.clone(),
                label: Some(my_label.clone()),
                xonly: Some(me_x.clone()),
                payout_address: Some(payout.clone()),
                payout_bind_sig: Some(payout_sig.clone()),
                role_bind_sig: Some(bind_sig.clone()),
                fee_sats: None,
            },
            seller: ProposedRoleSlot {
                peer: seller_peer_norm.clone(),
                ..Default::default()
            },
            arbitrator: ProposedRoleSlot {
                peer: arb_peer_norm.clone(),
                fee_sats: Some(0),
                ..Default::default()
            },
        })
    };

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
        roles: make_roles(),
    });

    let mut rec = EscrowRecord::from_propose_authenticated(chat, &draft_frame, Some(&my_peer))?;
    let card = rec.to_card(None);
    let card_text = format_card_message(&card)?;
    let buttons = buttons_for_state(EscrowState::Proposed, None);
    let card_msg_id =
        g.send_text_or_buttons(chat, kind, &card_text, &buttons, Some(&escrow_id), false)?;
    rec.card_msg_id = Some(card_msg_id.clone());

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
        roles: make_roles(),
    });
    let frame_msg = format_frame_message(
        &format!("📝 [{escrow_id}] Proposed 2-of-3 Taproot escrow ({norm_net})"),
        &final_frame,
    )?;
    let propose_msg_id = g.send_text_or_buttons(chat, kind, &frame_msg, &[], None, false)?;
    rec.action_msg_ids.push(propose_msg_id);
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
    let xonly = id.pubkey_hex();
    let (my_peer, my_label) =
        g.my_peer_and_label(&snap.record.chat_or_group, snap.target_kind, &xonly)?;
    {
        let cur = &snap.record.role_ref(role).peer;
        if !is_unpinned_peer(cur) && cur != &my_peer {
            bail!(
                "refused (unauthorized_peer): role {} is pinned to Ghostly peer {cur}, cannot join as {my_peer}",
                role.as_str()
            );
        }
    }
    let bind_sig = sign_role_bind(
        &id.secret_bytes(),
        &snap.record.id,
        role,
        &my_peer,
        &snap.record.terms_hash,
    )?;
    let payout_bind_sig = match &payout_address {
        Some(pa) => Some(sign_payout_bind(
            &id.secret_bytes(),
            &snap.record.id,
            role,
            pa,
            &snap.record.terms_hash,
        )?),
        None => None,
    };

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
        peer: Some(my_peer.clone()),
        label: Some(my_label),
        xonly,
        payout_address,
        payout_bind_sig,
        role_bind_sig: bind_sig,
        recomputed_address,
        contract_sig,
    });
    snap.record
        .apply_frame_authenticated(&join_frame, Some(&my_peer))?;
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
    let join_msg_id = g.send_text_or_buttons(
        &snap.record.chat_or_group,
        snap.target_kind,
        &msg,
        &[],
        None,
        false,
    )?;
    snap.record.action_msg_ids.push(join_msg_id);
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

    let me_x = id.pubkey_hex();
    let already_signed_as_me = snap.record.role_ref(args.role).xonly.as_deref() == Some(&me_x)
        && snap.record.role_ref(args.role).contract_sig.is_some();

    if !already_signed_as_me {
        let pls_net = to_pls_network(&snap.record.network)?;
        let own_bound_payout = (snap.record.role_ref(args.role).xonly.as_deref() == Some(&me_x))
            .then(|| snap.record.role_ref(args.role).payout_address.clone())
            .flatten();
        let payout = match (&args.payout_address, args.role) {
            (Some(a), _) => Some(wallet::parse_address(a, pls_net)?.to_string()),
            (None, EscrowRole::Buyer | EscrowRole::Seller) => Some(match own_bound_payout {
                Some(pa) => pa,
                None => wallet::address(&id.secret_bytes(), pls_net)?.to_string(),
            }),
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
    } else if let Some(explicit_pa) = &args.payout_address {
        let pls_net = to_pls_network(&snap.record.network)?;
        let norm_pa = wallet::parse_address(explicit_pa, pls_net)?.to_string();
        if snap.record.role_ref(args.role).payout_address.as_deref() != Some(norm_pa.as_str()) {
            bail!(
                "refused (payout_address_immutable): {} payoutAddress is already locked",
                args.role.as_str()
            );
        }
    }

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
    validate_owner_chat_target(&g, chat, gcfg.owner_chat.as_deref())?;
    let mut snap = sync_escrow_from_chat(&g, chat, &args.escrow)?;
    let id = identity::load()?;
    let me_x = id.pubkey_hex();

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
                args.shared_address,
            )
            .await?;
        }
    }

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

    if !args.shared_address {
        let safe_bal = esplora.balance(&verified_addr).await?;
        if (safe_bal.confirmed + safe_bal.unconfirmed) > 0 && snap.record.utxos.is_empty() {
            bail!(
                "refused (address_in_use): Taproot safe {verified_addr} already holds {} sats on the block explorer; settle the existing contract first or pass --shared-address",
                safe_bal.confirmed + safe_bal.unconfirmed
            );
        }
    }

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

    let funded_vout = signed
        .tx
        .output
        .iter()
        .position(|o| o.script_pubkey == to_addr.script_pubkey())
        .unwrap_or(0) as u32;
    let verified_utxo = pls_core::wisp208::EscrowUtxoStatus {
        txid: b.txid.clone(),
        vout: funded_vout,
        sats: signed.sent,
        confirmations: 0,
    };
    let tx_frame = EscrowFrame::new(EscrowOp::TxStatus {
        id: snap.record.id.clone(),
        ts: now_ms(),
        utxos: vec![verified_utxo.clone()],
    });
    snap.record.apply_frame(&tx_frame)?;
    snap.record.utxos = vec![verified_utxo];
    snap.record.state = EscrowState::FundedMempool;
    let msg = format_frame_message(
        &format!("⛓️ [{}] Collateral broadcast: {}", snap.record.id, b.txid),
        &tx_frame,
    )?;
    let stage_buttons = buttons_for_state(EscrowState::FundedMempool, None);
    let action_msg_id =
        g.send_text_or_buttons(chat, snap.target_kind, &msg, &stage_buttons, None, false)?;
    snap.record.action_msg_ids.push(action_msg_id.clone());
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

fn candidate_collateral_outpoints(rec: &EscrowRecord) -> Vec<(String, u32)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for u in rec.utxos.iter().chain(rec.claimed_utxos.iter()) {
        let txid = u.txid.trim().to_ascii_lowercase();
        if pls_core::keys::decode_hex32(&txid).is_err() {
            continue;
        }
        if seen.insert((txid.clone(), u.vout)) {
            out.push((txid, u.vout));
        }
    }
    for prop in &rec.active_proposals {
        if let Some(meta) = prop.psbts_metadata.first() {
            if let Ok(psbt) = spend::parse_psbt(&meta.psbt_hex) {
                for inp in &psbt.unsigned_tx.input {
                    let key = (
                        inp.previous_output.txid.to_string(),
                        inp.previous_output.vout,
                    );
                    if seen.insert(key.clone()) {
                        out.push(key);
                    }
                }
            }
        }
    }
    out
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

        if let Some(id) = me {
            if let Some(role) = my_role_in(&snap.record, &id.pubkey_hex()) {
                if snap.record.buyer.xonly.is_some()
                    && snap.record.seller.xonly.is_some()
                    && snap.record.arbitrator.xonly.is_some()
                    && snap.record.role_ref(role).contract_sig.is_none()
                {
                    let payout = snap.record.role_ref(role).payout_address.clone();
                    publish_join_for_identity(
                        &g,
                        &mut snap,
                        id,
                        role,
                        payout,
                        esplora_url,
                        args.shared_address,
                    )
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
                    if let Ok(bal) = esplora.balance(&addr).await {
                        let total = bal.confirmed + bal.unconfirmed;
                        if total >= snap.record.total_collateral_sats() && !bal.detailed.is_empty()
                        {
                            // Collateral is currently unspent on `recomputed_address`: never mark Settled!
                            snap.record.cancel_pending = false;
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
                                if let Ok(mid) = g.send_text_or_buttons(
                                    chat,
                                    snap.target_kind,
                                    &msg,
                                    &[],
                                    None,
                                    false,
                                ) {
                                    snap.record.action_msg_ids.push(mid);
                                }
                            }
                        } else {
                            // Collateral is not unspent on `recomputed_address`: verify via `GET /tx/{txid}/hex`
                            // that candidate outpoint(s) genuinely paid `collateral_spk` (`>= total_collateral_sats`)
                            // before trusting `esplora.outspend` to transition to `Settled`.
                            let pls_net = to_pls_network(&snap.record.network)?;
                            let collateral_spk =
                                wallet::parse_address(&addr, pls_net)?.script_pubkey();
                            let mut verified_outpoints: Vec<(String, u32)> = Vec::new();
                            let mut verified_sats_sum: u64 = 0;
                            for (txid, vout) in candidate_collateral_outpoints(&snap.record) {
                                if let Ok(Some(raw_tx)) = esplora.fetch_tx(&txid).await {
                                    if let Some(tx_out) = raw_tx.output.get(vout as usize) {
                                        if tx_out.script_pubkey == collateral_spk {
                                            verified_sats_sum = verified_sats_sum
                                                .saturating_add(tx_out.value.to_sat());
                                            verified_outpoints.push((txid, vout));
                                        }
                                    }
                                }
                            }
                            let mut spent_by = None;
                            if verified_sats_sum >= snap.record.total_collateral_sats() {
                                for (txid, vout) in &verified_outpoints {
                                    if let Ok(Some(stxid)) = esplora.outspend(txid, *vout).await {
                                        spent_by = Some(stxid);
                                        break;
                                    }
                                }
                            }
                            if let Some(stxid) = spent_by {
                                explorer_link = Some(CardLink {
                                    url: esplora.explorer_tx_url(&stxid),
                                    label: Some("Settlement TX".into()),
                                });
                                snap.record.cancel_pending = false;
                                snap.record.settlement_txid = Some(stxid);
                                snap.record.state = EscrowState::Settled;
                            } else if snap.record.cancel_pending
                                && total == 0
                                && verified_outpoints.is_empty()
                                && snap.record.utxos.is_empty()
                            {
                                snap.record.cancel_pending = false;
                                snap.record.state = EscrowState::Cancelled;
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
                    "claimed_settlement_txid": snap.record.claimed_settlement_txid,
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

fn proposal_matches_expected_plan(
    uc: &UnsignedContract,
    prop: &ActiveProposal,
    expected_utxos: &[pls_core::wallet::Utxo],
    fixed_pay: &[(Address, u64)],
    rest_to: Option<&Address>,
) -> Result<bool> {
    let parsed = spend::validate(uc, &prop.psbts_metadata)?;
    let summary = spend::summarize(uc, &prop.psbts_metadata)?;
    let tx = &parsed[0].0.unsigned_tx;

    if !expected_utxos.is_empty() {
        let actual_ins: BTreeSet<OutPoint> = tx.input.iter().map(|i| i.previous_output).collect();
        let expected_ins: BTreeSet<OutPoint> = expected_utxos
            .iter()
            .filter_map(|u| {
                Some(OutPoint {
                    txid: Txid::from_str(&u.txid).ok()?,
                    vout: u.vout,
                })
            })
            .collect();
        if actual_ins != expected_ins {
            return Ok(false);
        }
    }

    let expected_len = fixed_pay.len() + usize::from(rest_to.is_some());
    if tx.output.len() != expected_len {
        return Ok(false);
    }
    for (idx, (addr, sats)) in fixed_pay.iter().enumerate() {
        if tx.output[idx].script_pubkey != addr.script_pubkey()
            || tx.output[idx].value.to_sat() != *sats
        {
            return Ok(false);
        }
    }
    if let Some(rest_addr) = rest_to {
        let fixed_sum: u64 = fixed_pay.iter().map(|(_, v)| *v).sum();
        let Some(expected_rest_sats) = summary
            .inputs_sats
            .checked_sub(fixed_sum + summary.fee_sats)
        else {
            return Ok(false);
        };
        let last = &tx.output[fixed_pay.len()];
        if last.script_pubkey != rest_addr.script_pubkey()
            || last.value.to_sat() != expected_rest_sats
        {
            return Ok(false);
        }
    }
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
async fn execute_or_propose_spend(
    gcfg: &GhostlyConfig,
    esplora_url: Option<&str>,
    escrow_id: &str,
    intent: SpendIntent,
    allowed_roles: &[EscrowRole],
    explicit_proposal_id: Option<&str>,
    fixed_pay: Vec<(String, u64)>,
    rest_to_addr: Option<String>,
    delivery_file: Option<&Path>,
    fee_rate: Option<f64>,
    max_fee_percent: f64,
    confirm_or_yes: bool,
) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    validate_owner_chat_target(&g, chat, gcfg.owner_chat.as_deref())?;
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
    let chain_bal = esplora.balance(&uc.collateral.multisig_address).await?;

    let parsed_pay = fixed_pay
        .iter()
        .map(|(a, v)| Ok((wallet::parse_address(a, pls_net)?, *v)))
        .collect::<Result<Vec<_>>>()?;
    let parsed_rest = rest_to_addr
        .as_deref()
        .map(|a| wallet::parse_address(a, pls_net))
        .transpose()?;
    let has_expected_plan = !parsed_pay.is_empty() || parsed_rest.is_some();

    let candidate_existing: Option<ActiveProposal> = if let Some(pid) = explicit_proposal_id {
        let p = snap
            .record
            .active_proposals
            .iter()
            .rev()
            .find(|p| p.proposal_id == pid)
            .ok_or_else(|| anyhow!("proposal `{pid}` not found in escrow {escrow_id}"))?;
        let intent_ok = p.intent == intent
            || (intent == SpendIntent::DisputeAward
                && my_role == EscrowRole::Arbitrator
                && matches!(
                    p.intent,
                    SpendIntent::Release | SpendIntent::Refund | SpendIntent::DisputeAward
                ));
        if !intent_ok {
            bail!(
                "refused (intent_mismatch): proposal `{pid}` has intent {:?}, expected {:?}",
                p.intent,
                intent
            );
        }
        if intent == SpendIntent::DisputeAward
            && my_role != EscrowRole::Arbitrator
            && p.proposer_role != Some(EscrowRole::Arbitrator)
        {
            bail!(
                "refused (unauthorized_role): proposal `{pid}` was not signed by the bound arbitrator"
            );
        }
        if has_expected_plan
            && !proposal_matches_expected_plan(
                &uc,
                p,
                &chain_bal.utxos,
                &parsed_pay,
                parsed_rest.as_ref(),
            )?
        {
            bail!(
                "refused (mismatched_psbt_outputs): proposal `{pid}` outputs ({:?}) do not match expected payout plan",
                p.outputs
            );
        }
        Some(p.clone())
    } else {
        if !has_expected_plan {
            bail!(
                "refused (missing_payout_plan): pass --award buyer|seller, --pay/--rest-to, or --proposal <PROPOSAL_ID> after inspecting the proposal outputs"
            );
        }
        let mut matched: Option<ActiveProposal> = None;
        for p in snap.record.active_proposals.iter().rev() {
            let intent_ok = p.intent == intent
                || (intent == SpendIntent::DisputeAward
                    && my_role == EscrowRole::Arbitrator
                    && matches!(
                        p.intent,
                        SpendIntent::Release | SpendIntent::Refund | SpendIntent::DisputeAward
                    ));
            if !intent_ok {
                continue;
            }
            if intent == SpendIntent::DisputeAward
                && my_role != EscrowRole::Arbitrator
                && p.proposer_role != Some(EscrowRole::Arbitrator)
            {
                continue;
            }
            if spend::continue_sign(&uc, &id.secret_bytes(), &p.psbts_metadata, max_fee_percent)
                .is_err()
            {
                continue;
            }
            if proposal_matches_expected_plan(
                &uc,
                p,
                &chain_bal.utxos,
                &parsed_pay,
                parsed_rest.as_ref(),
            )? {
                matched = Some(p.clone());
                break;
            } else if p.intent == intent {
                bail!(
                    "refused (mismatched_psbt_outputs): active {:?} proposal `{}` pays {:?}, which does not match expected recipient payout; refusing blind co-sign",
                    p.intent,
                    p.proposal_id,
                    p.outputs
                );
            }
        }
        matched
    };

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

        let ts = now_ms();
        let settled_sig = sign_settled(
            &id.secret_bytes(),
            &snap.record.id,
            ts,
            my_role,
            &existing.proposal_id,
            intent,
            &b.txid,
        )?;
        let settled_frame = EscrowFrame::new(EscrowOp::Settled {
            id: snap.record.id.clone(),
            ts,
            by: my_role,
            proposal_id: existing.proposal_id.clone(),
            resolution: intent,
            settlement_txid: b.txid.clone(),
            sig: settled_sig,
        });
        snap.record.apply_frame(&settled_frame)?;
        // `esplora.broadcast` just confirmed acceptance on-chain, so mark local state `Settled`.
        snap.record.settlement_txid = Some(b.txid.clone());
        snap.record.state = EscrowState::Settled;
        let msg = format_frame_message(
            &format!(
                "✅ [{}] Escrow settled on-chain: {}",
                snap.record.id, b.txid
            ),
            &settled_frame,
        )?;
        let settled_msg_id =
            g.send_text_or_buttons(chat, snap.target_kind, &msg, &[], None, false)?;
        snap.record.action_msg_ids.push(settled_msg_id);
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

    if intent == SpendIntent::DisputeAward && my_role != EscrowRole::Arbitrator {
        bail!(
            "refused (unauthorized_role): only the bound arbitrator may initiate a new dispute_award proposal"
        );
    }

    if chain_bal.utxos.is_empty() {
        bail!("the escrow collateral safe has no UTXOs on the block explorer yet");
    }
    let rate = match fee_rate {
        Some(r) => r,
        None => esplora.fee_rate(6).await?,
    };

    let metas = spend::start(
        &uc,
        &id.secret_bytes(),
        &chain_bal.utxos,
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
            let fid = g.send_file_best_effort(chat, path);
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
    snap.record.action_msg_ids.push(action_msg_id.clone());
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
            "next": "Counterparty (or Arbitrator in a dispute) runs the matching release/refund/arbitrate command with --confirm (and --proposal <id> for custom splits) to co-sign and broadcast."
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
        args.proposal.as_deref(),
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
        args.proposal.as_deref(),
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
            .send_file_best_effort(chat, path)
            .unwrap_or_else(|| format!("local_{}", &sha256[..12]));
        evidence_refs.push(EvidenceRef {
            file_id,
            name,
            size: bytes.len() as u64,
            sha256,
        });
    }

    let ts = now_ms();
    let sig = sign_dispute(
        &id.secret_bytes(),
        &snap.record.id,
        ts,
        role,
        &args.reason,
        &evidence_refs,
    )?;
    let dispute_frame = EscrowFrame::new(EscrowOp::Dispute {
        id: snap.record.id.clone(),
        ts,
        opened_by: role,
        reason: args.reason.clone(),
        requested_split: vec![RequestedSplit {
            role,
            sats: snap.record.total_collateral_sats(),
        }],
        evidence: evidence_refs.clone(),
        sig,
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
    snap.record.action_msg_ids.push(action_msg_id.clone());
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
        (None, None) if fixed.is_empty() && args.proposal.is_none() => {
            bail!(
                "refused (missing_payout_plan): pass --award buyer|seller, --pay/--rest-to, or --proposal <PROPOSAL_ID>"
            )
        }
        (None, None) => None,
    };

    // Only allow Buyer/Seller to co-sign when a genuine Arbitrator-signed DisputeAward proposal exists.
    let has_arb_signed_award = snap.record.active_proposals.iter().any(|p| {
        p.intent == SpendIntent::DisputeAward && p.proposer_role == Some(EscrowRole::Arbitrator)
    });
    let allowed = if has_arb_signed_award {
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
        args.proposal.as_deref(),
        fixed,
        rest,
        None,
        args.fee_rate,
        args.max_fee_percent,
        args.confirm || args.yes,
    )
    .await
}

// ---------- Native Ghostly Marketplace (`pls --via ghostly --chat <c> market ...`) ----------

fn listing_type_str(t: ListingType) -> &'static str {
    match t {
        ListingType::Offer => "offer",
        ListingType::Request => "request",
        ListingType::Arbitrator => "arbitrator",
    }
}

fn fetch_all_market_messages(
    g: &GhostlyCli<'_>,
    chat_or_group: &str,
    kind: TargetKind,
) -> Result<Vec<Value>> {
    let mut pages: Vec<Vec<Value>> = Vec::new();
    let mut before_cursor: Option<String> = None;

    for _ in 0..MAX_HISTORY_PAGES {
        let (page, more) = g.history_page(
            chat_or_group,
            kind,
            HISTORY_PAGE_SIZE,
            before_cursor.as_deref(),
        )?;
        if page.is_empty() {
            break;
        }
        let oldest_id = page
            .first()
            .and_then(|m| m["id"].as_str())
            .filter(|s| !s.is_empty())
            .map(String::from);
        pages.push(page);
        if !more || oldest_id.is_none() || oldest_id == before_cursor {
            break;
        }
        before_cursor = oldest_id;
    }

    pages.reverse();
    let mut seen_ids = BTreeSet::new();
    let mut all = Vec::new();
    for page in pages {
        for m in page {
            if let Some(id) = m["id"].as_str() {
                if !id.is_empty() && !seen_ids.insert(id.to_string()) {
                    continue;
                }
            }
            all.push(m);
        }
    }
    Ok(all)
}

fn collect_verified_market_listings(
    g: &GhostlyCli<'_>,
    chat_or_group: &str,
    kind: TargetKind,
    pctx: &PeerContext,
) -> Result<Vec<GhostlyMarketEnvelope>> {
    let msgs = fetch_all_market_messages(g, chat_or_group, kind)?;
    let mut verified_raw = Vec::new();

    for m in &msgs {
        let msg_id = m["id"].as_str().unwrap_or_default();
        let sender_peer = sender_peer_of(m, kind, pctx);
        let Some(text) = m["text"].as_str() else {
            continue;
        };
        let env = match parse_pls_market_message(text) {
            Ok(Some(parsed)) => parsed,
            Ok(None) => continue,
            Err(err) => {
                eprintln!("warning: skipping invalid pls-market message {msg_id}: {err:#}");
                continue;
            }
        };
        if let Some(claimed_peer) = env.ghostly_peer.as_deref() {
            if sender_peer.as_deref() != Some(claimed_peer) {
                eprintln!(
                    "warning: skipping pls-market listing {} in message {msg_id}: ghostlyPeer `{claimed_peer}` != authenticated sender `{:?}`",
                    env.id, sender_peer
                );
                continue;
            }
        }
        verified_raw.push(env);
    }

    Ok(reduce_market_envelopes(verified_raw))
}

pub async fn market(cmd: MarketCmd, gcfg: &GhostlyConfig) -> Result<Out> {
    let chat = gcfg.require_chat(None)?;
    let g = GhostlyCli::new(gcfg);
    let kind = g.detect_target(chat)?;
    let local_xonly = identity::load().ok().map(|id| id.pubkey_hex());
    let pctx = g.peer_context(chat, kind, local_xonly.as_deref())?;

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
            let me_x = me.pubkey_hex();
            let (my_peer, _) = g.my_peer_and_label(chat, kind, &me_x)?;
            let wire_peer = is_z32_key(&my_peer).then_some(my_peer);
            let listing_id = match id {
                Some(explicit) => {
                    if !is_valid_market_id(&explicit) {
                        bail!(
                            "invalid market listing id `{explicit}`; expected pls-<4..48 lowercase alphanumeric, _, or - chars>"
                        );
                    }
                    explicit
                }
                None => generate_market_id(),
            };
            let lt_str = listing_type_str(r#type.into());
            let env = GhostlyMarketEnvelope::sign_new(
                &me.secret_bytes(),
                listing_id.clone(),
                lt_str,
                title,
                summary,
                description,
                price_sats,
                "active",
                wire_peer,
                now_secs(),
            )?;
            let price_label = env
                .price_sats
                .map(|s| format!(" · {s} test sats"))
                .unwrap_or_default();
            let header = format!(
                "📢 [{}] {}: {}{}",
                env.id,
                env.listing_type.to_uppercase(),
                env.title,
                price_label
            );
            let body = format_market_message(&header, &env)?;
            let msg_id = g.send_text_or_buttons(chat, kind, &body, &[], None, false)?;
            let author_npub = to_npub(&env.author_xonly)?;
            Ok((
                json!({
                    "id": env.id,
                    "chat": chat,
                    "message_id": msg_id,
                    "author": author_npub,
                    "author_npub": author_npub,
                    "author_xonly": env.author_xonly,
                    "ghostly_peer": env.ghostly_peer,
                    "listing": {
                        "id": env.id,
                        "type": env.listing_type,
                        "title": env.title,
                        "summary": env.summary,
                        "description": env.description,
                        "price_sats": env.price_sats,
                        "status": env.status,
                    },
                    "envelope": env,
                }),
                format!("Listed \"{}\" in {chat} (id {})", env.title, env.id),
            ))
        }
        MarketCmd::List {
            r#type,
            search,
            by,
            limit,
        } => {
            let want_type = r#type.map(|t| listing_type_str(t.into()));
            let want_by_xonly = match &by {
                Some(b) => normalize_pubkey(b).ok(),
                None => None,
            };
            let words: Vec<String> = search
                .map(|s| {
                    s.to_lowercase()
                        .split_whitespace()
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();

            let entries = collect_verified_market_listings(&g, chat, kind, &pctx)?;
            let mut list = Vec::new();
            let mut text = String::new();

            for env in entries {
                if env.status != "active" {
                    continue;
                }
                if let Some(wt) = want_type {
                    if env.listing_type != wt {
                        continue;
                    }
                }
                if let Some(raw_by) = &by {
                    let matches_by = want_by_xonly
                        .as_deref()
                        .map(|wx| wx == env.author_xonly)
                        .unwrap_or(false)
                        || env.ghostly_peer.as_deref() == Some(raw_by.as_str());
                    if !matches_by {
                        continue;
                    }
                }
                let hay =
                    format!("{} {} {}", env.title, env.summary, env.description).to_lowercase();
                if !words.iter().all(|w| hay.contains(w)) {
                    continue;
                }
                let author_npub = to_npub(&env.author_xonly)?;
                text.push_str(&format!(
                    "{}: {}{}\n  {}\n  by {} (xonly: {}, peer: {}, id: {})\n",
                    env.listing_type,
                    env.title,
                    env.price_sats
                        .map(|p| format!(" - {p} sats"))
                        .unwrap_or_default(),
                    env.summary,
                    author_npub,
                    env.author_xonly,
                    env.ghostly_peer.as_deref().unwrap_or("unpinned"),
                    env.id
                ));
                list.push(json!({
                    "author": author_npub,
                    "author_npub": author_npub,
                    "author_xonly": env.author_xonly,
                    "ghostly_peer": env.ghostly_peer,
                    "created_at": env.created_at,
                    "listing": {
                        "id": env.id,
                        "type": env.listing_type,
                        "title": env.title,
                        "summary": env.summary,
                        "description": env.description,
                        "price_sats": env.price_sats,
                        "status": env.status,
                    },
                }));
                if list.len() >= limit {
                    break;
                }
            }
            if list.is_empty() {
                text = "No listings found.".into();
            }
            Ok((json!({ "chat": chat, "listings": list }), text))
        }
        MarketCmd::Close { id } => {
            if !is_valid_market_id(&id) {
                bail!("invalid market listing id `{id}`");
            }
            let me = identity::load()?;
            let me_x = me.pubkey_hex();
            let (my_peer, _) = g.my_peer_and_label(chat, kind, &me_x)?;
            let wire_peer = is_z32_key(&my_peer).then_some(my_peer);
            let entries = collect_verified_market_listings(&g, chat, kind, &pctx)?;
            let existing = entries
                .into_iter()
                .find(|e| e.author_xonly == me_x && e.id == id)
                .ok_or_else(|| anyhow!("no listing of yours with id `{id}` in {chat}"))?;

            let closed_at = now_secs().max(existing.created_at + 1);
            let closed_env = GhostlyMarketEnvelope::sign_new(
                &me.secret_bytes(),
                id.clone(),
                &existing.listing_type,
                existing.title.clone(),
                existing.summary,
                existing.description,
                existing.price_sats,
                "closed",
                wire_peer,
                closed_at,
            )?;
            let msg = format_market_message(
                &format!("🔒 [{id}] Closed listing: {}", closed_env.title),
                &closed_env,
            )?;
            let msg_id = g.send_text_or_buttons(chat, kind, &msg, &[], None, false)?;
            Ok((
                json!({
                    "id": id,
                    "chat": chat,
                    "message_id": msg_id,
                    "status": "closed",
                }),
                format!("Closed listing {id}"),
            ))
        }
    }
}

// ---------- Local loopback Ghostly CLI simulator (for `pls demo --via ghostly` & tests) ----------

#[derive(Debug, Default, Serialize, Deserialize)]
struct MockStore {
    next_seq: u64,
    messages: BTreeMap<String, Vec<MockMessage>>,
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

/// Deterministic canonical 52-char Ghostly z-base-32 peer key for a mock profile name.
pub fn mock_z32_for_profile(profile: &str) -> String {
    to_z32(&pls_core::hash::hash_bytes(
        format!("mock-ghostly-peer:{profile}").as_bytes(),
    ))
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

fn canonical_mock_chat_id(target: &str) -> &str {
    match target {
        "alias_you_ana" => "chat_you_ana",
        "alias_owner_miguel" => "chat_owner_miguel",
        other => other,
    }
}

fn mock_chat_z32_pair(target: &str, profile: &str) -> (String, String) {
    let canonical = canonical_mock_chat_id(target);
    let my_z32 = mock_z32_for_profile(profile);
    let rest = canonical.strip_prefix("chat_").unwrap_or(canonical);
    let parts: Vec<&str> = rest.split('_').filter(|p| !p.is_empty()).collect();
    let other = parts
        .iter()
        .copied()
        .find(|&p| p != profile && p != "owner")
        .unwrap_or("peer");
    (my_z32, mock_z32_for_profile(other))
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
    let mut use_stdin = false;
    let mut reply_opt: Option<String> = None;
    let mut before_opt: Option<String> = None;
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
            "--stdin" => use_stdin = true,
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
            "--before" => {
                i += 1;
                if i < raw_args.len() {
                    before_opt = Some(raw_args[i].clone());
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
            "--force" | "--once" | "--pretty" | "--json" => {}
            other => pos.push(other.to_string()),
        }
        i += 1;
    }
    if use_stdin {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        text_opt = Some(buf);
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
        // Matches real `ghostly status` (`packages/cli/src/api.ts:148`): NO `"peer"` field!
        ["status"] => Ok(json!({
            "version": "1.16.0",
            "profile": profile,
            "mode": "daemon",
            "name": cap_name,
            "online": true,
            "chats": 1,
            "groups": 1,
        })),
        ["group", "list"] => {
            let roster = || {
                json!([
                    { "key": mock_z32_for_profile("you"), "name": "You", "me": profile == "you" },
                    { "key": mock_z32_for_profile("ana"), "name": "Ana", "me": profile == "ana" },
                    { "key": mock_z32_for_profile("leo"), "name": "Leo", "me": profile == "leo" },
                    { "key": mock_z32_for_profile("mallory"), "name": "Mallory", "me": profile == "mallory" },
                ])
            };
            Ok(json!({
                "groups": [
                    {
                        "id": "grp_practice",
                        "name": "PLS Practice Group",
                        "me": mock_z32_for_profile(&profile),
                        "members": roster(),
                    },
                    {
                        "id": "grp_market",
                        "name": "PLS Marketplace",
                        "me": mock_z32_for_profile(&profile),
                        "members": roster(),
                    }
                ]
            }))
        }
        ["chat", "show", target] => {
            if target.starts_with("grp_") {
                bail!("no 1:1 chat {target}");
            }
            let canonical = canonical_mock_chat_id(target);
            let (_mine, remote) = mock_chat_z32_pair(canonical, &profile);
            Ok(json!({
                "id": canonical,
                "name": target,
                "peer": remote,
                "live": true,
            }))
        }
        ["engine", "getState"] => {
            let mut links = Vec::new();
            for k in store.messages.keys() {
                if !k.starts_with("grp_") {
                    let canonical = canonical_mock_chat_id(k);
                    let (mine, remote) = mock_chat_z32_pair(canonical, &profile);
                    links.push(json!({
                        "id": canonical,
                        "label": k,
                        "myPubKeyZ32": mine,
                        "peerPubKeyZ32": remote,
                    }));
                }
            }
            // Always expose standard 1:1 test links even before first message.
            for (k, alias) in [
                ("chat_owner_miguel", "alias_owner_miguel"),
                ("chat_you_ana", "alias_you_ana"),
            ] {
                if !links.iter().any(|l| l["id"].as_str() == Some(k)) {
                    let (mine, remote) = mock_chat_z32_pair(k, &profile);
                    links.push(json!({
                        "id": k,
                        "label": alias,
                        "myPubKeyZ32": mine,
                        "peerPubKeyZ32": remote,
                    }));
                }
            }
            Ok(json!({ "links": links }))
        }
        ["chat", "history", target] => {
            if target.starts_with("grp_") {
                bail!("no 1:1 chat {target}");
            }
            let canonical = canonical_mock_chat_id(target);
            let list = store
                .messages
                .get(canonical)
                .or_else(|| store.messages.get(*target))
                .cloned()
                .unwrap_or_default();
            let end = match &before_opt {
                Some(bid) => list
                    .iter()
                    .position(|m| &m.id == bid)
                    .ok_or_else(|| anyhow!("No message {bid}"))?,
                None => list.len(),
            };
            let start = end.saturating_sub(limit);
            let more = start > 0;
            let rendered: Vec<Value> = list[start..end]
                .iter()
                .map(|m| {
                    let mut obj = json!({
                        "id": m.id,
                        "chat": canonical,
                        "from": if m.author == profile { "me" } else { "peer" },
                        "text": m.text,
                        "timestamp": m.timestamp,
                        "edits": m.edits,
                    });
                    if let Some(rid) = &m.reply_to_id {
                        obj["replyTo"] = json!({ "id": rid, "button": m.reply_button });
                        if let Some(b) = &m.reply_button {
                            obj["press"] = json!({
                                "messageId": rid,
                                "button": b,
                                "label": m.text,
                            });
                        }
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
            Ok(json!({ "messages": rendered, "more": more }))
        }
        ["group", "history", target] => {
            let list = store.messages.get(*target).cloned().unwrap_or_default();
            let end = match &before_opt {
                Some(bid) => list
                    .iter()
                    .position(|m| &m.id == bid)
                    .ok_or_else(|| anyhow!("No message {bid}"))?,
                None => list.len(),
            };
            let start = end.saturating_sub(limit);
            let more = start > 0;
            let rendered: Vec<Value> = list[start..end]
                .iter()
                .map(|m| {
                    let mut obj = json!({
                        "id": m.id,
                        "group": target,
                        "from": if m.author == profile { "me" } else { "peer" },
                        "member": mock_z32_for_profile(&m.author),
                        "nick": m.author,
                        "text": m.text,
                        "timestamp": m.timestamp,
                        "edits": m.edits,
                    });
                    if let Some(rid) = &m.reply_to_id {
                        obj["replyTo"] = json!({ "id": rid, "button": m.reply_button });
                        if let Some(b) = &m.reply_button {
                            obj["press"] = json!({
                                "messageId": rid,
                                "button": b,
                                "label": m.text,
                            });
                        }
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
            Ok(json!({ "messages": rendered, "more": more }))
        }
        ["send", target, rest @ ..] | ["group", "send", target, rest @ ..] => {
            let canonical = canonical_mock_chat_id(target);
            store.next_seq += 1;
            let msg_id = format!("m_{}", store.next_seq);
            let txt = text_opt.unwrap_or_else(|| rest.join(" "));
            store
                .messages
                .entry(canonical.to_string())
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
            let canonical = canonical_mock_chat_id(target);
            let list = store
                .messages
                .get_mut(canonical)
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
            let canonical = canonical_mock_chat_id(target);
            let list = store
                .messages
                .get_mut(canonical)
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
            let canonical = canonical_mock_chat_id(target);
            let (author, closed, label) = {
                let list = store
                    .messages
                    .get(canonical)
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
                .entry(canonical.to_string())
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
        ["file", "send", target, path] => {
            let canonical = canonical_mock_chat_id(target);
            store.next_seq += 1;
            let fid = format!("pf_mock_{}", store.next_seq);
            let mid = format!("m_{}", store.next_seq);
            store
                .messages
                .entry(canonical.to_string())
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
