//! WISP 208 (`pls-escrow/1`) Taproot escrow frames, status cards, role-binding
//! proofs, and deterministic state verification for Ghostly transport.

use std::collections::BTreeMap;

use anyhow::{anyhow, bail, Context, Result};
use bitcoin::blockdata::opcodes::all::{
    OP_CHECKSIG, OP_CHECKSIGADD, OP_CSV, OP_DROP, OP_NUMEQUAL, OP_PUSHNUM_2,
};
use bitcoin::blockdata::script::Builder as ScriptBuilder;
use bitcoin::secp256k1::Secp256k1;
use bitcoin::taproot::TaprootBuilder;
use bitcoin::Address;
use nostr::prelude::Keys;
use serde::{Deserialize, Serialize};

use crate::contract::{Contract, NewContract, UnsignedContract};
use crate::hash;
use crate::keys::{decode_hex32, encode_hex, normalize_pubkey, sign_digest, verify_digest, xonly};
use crate::multisig::{self, btc_network, INTERNAL_PUBKEY};
use crate::spend::{self, PsbtMetadata};

pub const CAPABILITY_PLS_ESCROW: &str = "pls-escrow/1";
pub const CAPABILITY_PAYMENT_ESCROW: &str = "payments.escrow.taproot/1";

/// Mainnet escrow is locked off by policy in WISP 208 v1.16.
pub const ESCROW_MAINNET_ENABLED: bool = false;

pub const ALLOWED_ESCROW_NETWORKS: [&str; 5] =
    ["signet", "mutinynet", "testnet", "testnet4", "regtest"];

pub const MAX_ESCROW_FRAME_BYTES: usize = 32 * 1024;
pub const MAX_ESCROW_CARD_BYTES: usize = 8 * 1024;
pub const MAX_TIMELOCK_BLOCKS: u32 = 52_560;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EscrowRole {
    Buyer,
    Seller,
    Arbitrator,
}

impl EscrowRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Buyer => "buyer",
            Self::Seller => "seller",
            Self::Arbitrator => "arbitrator",
        }
    }
}

impl std::str::FromStr for EscrowRole {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "buyer" => Ok(Self::Buyer),
            "seller" => Ok(Self::Seller),
            "arbitrator" | "referee" => Ok(Self::Arbitrator),
            other => bail!("unknown escrow role {other}; expected buyer, seller, or arbitrator"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscrowState {
    Proposed,
    Joined,
    FundedMempool,
    FundedConfirmed,
    Settling,
    Disputed,
    Settled,
    Cancelled,
}

impl EscrowState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Joined => "joined",
            Self::FundedMempool => "funded_mempool",
            Self::FundedConfirmed => "funded_confirmed",
            Self::Settling => "settling",
            Self::Disputed => "disputed",
            Self::Settled => "settled",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn badge(self, confirmations: u32, min_confirmations: u32) -> String {
        match self {
            Self::Proposed => "Proposed (awaiting signatures)".into(),
            Self::Joined => "Ready to Fund".into(),
            Self::FundedMempool => format!("In Mempool (0/{min_confirmations} conf)"),
            Self::FundedConfirmed => {
                format!("Confirmed ({confirmations}/{min_confirmations} conf)")
            }
            Self::Settling => "Settling (1/2 signed)".into(),
            Self::Disputed => "Disputed (awaiting referee)".into(),
            Self::Settled => "Settled".into(),
            Self::Cancelled => "Cancelled".into(),
        }
    }
}

impl std::str::FromStr for EscrowState {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "proposed" => Ok(Self::Proposed),
            "joined" => Ok(Self::Joined),
            "funded_mempool" | "mempool" => Ok(Self::FundedMempool),
            "funded_confirmed" | "confirmed" => Ok(Self::FundedConfirmed),
            "settling" => Ok(Self::Settling),
            "disputed" => Ok(Self::Disputed),
            "settled" => Ok(Self::Settled),
            "cancelled" | "canceled" => Ok(Self::Cancelled),
            other => bail!(
                "unknown escrow state {other}; expected proposed, joined, funded_mempool, funded_confirmed, settling, disputed, settled, or cancelled"
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpendIntent {
    Release,
    Refund,
    DisputeAward,
}

impl SpendIntent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Refund => "refund",
            Self::DisputeAward => "dispute_award",
        }
    }
}

pub fn is_unpinned_peer(peer: &str) -> bool {
    let t = peer.trim();
    t.is_empty() || t == "*" || t.starts_with("open:")
}

const Z32_ALPHABET: &[u8; 32] = b"ybndrfg8ejkmcpqxot1uwisza345h769";

/// Encodes raw bytes using Ghostly's z-base-32 alphabet (WISP 02 / `@ghostly/core/bytes.ts`).
pub fn to_z32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let mut bits: u32 = 0;
    let mut value: u32 = 0;
    for &byte in bytes {
        value = (value << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            out.push(Z32_ALPHABET[((value >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
        value &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(Z32_ALPHABET[((value << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Decodes a z-base-32 string into raw bytes (`@ghostly/core/bytes.ts`).
pub fn from_z32(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity((s.len() * 5) / 8);
    let mut bits: u32 = 0;
    let mut value: u32 = 0;
    for ch in s.bytes() {
        let Some(v) = Z32_ALPHABET.iter().position(|&b| b == ch) else {
            bail!("invalid z-base-32 character `{}`", ch as char);
        };
        value = (value << 5) | (v as u32);
        bits += 5;
        if bits >= 8 {
            out.push(((value >> (bits - 8)) & 0xff) as u8);
            bits -= 8;
        }
        value &= (1 << bits) - 1;
    }
    Ok(out)
}

/// Exact match of `@ghostly/core`'s `isZ32Key`: canonical 52-char z-base-32 32-byte key.
pub fn is_z32_key(s: &str) -> bool {
    if s.len() != 52 {
        return false;
    }
    let Ok(bytes) = from_z32(s) else {
        return false;
    };
    bytes.len() == 32 && to_z32(&bytes) == s
}

/// Normalizes a CLI or frame network identifier and enforces the WISP 208
/// Testnet/Signet guardrail (`ESCROW_MAINNET_ENABLED = false`).
pub fn normalize_escrow_network(network: &str) -> Result<&'static str> {
    let n = network.trim().to_ascii_lowercase();
    if matches!(n.as_str(), "bitcoin" | "mainnet" | "bitcoin_mainnet") && !ESCROW_MAINNET_ENABLED {
        bail!("refused (mainnet_disabled): real bitcoin is disabled while ESCROW_MAINNET_ENABLED is false; use mutinynet, signet, or testnet");
    }
    Ok(match n.as_str() {
        "mutinynet" => "mutinynet",
        "signet" | "bitcoin_signet" => "signet",
        "testnet" | "bitcoin_testnet" | "testnet3" => "testnet",
        "testnet4" => "testnet4",
        "regtest" | "bitcoin_regtest" => "regtest",
        other => bail!(
            "unsupported escrow network {other}; allowed: {}",
            ALLOWED_ESCROW_NETWORKS.join(", ")
        ),
    })
}

/// Maps a WISP 208 network identifier to the `pls-core` contract JSON network.
pub fn to_pls_network(escrow_network: &str) -> Result<&'static str> {
    match normalize_escrow_network(escrow_network)? {
        "mutinynet" | "signet" => Ok("bitcoin_signet"),
        "testnet" | "testnet4" => Ok("bitcoin_testnet"),
        "regtest" => Ok("bitcoin_regtest"),
        other => bail!("unsupported escrow network {other}"),
    }
}

pub fn network_display_label(escrow_network: &str) -> &'static str {
    match escrow_network {
        "mutinynet" => "Mutinynet Signet",
        "signet" | "bitcoin_signet" => "Bitcoin Signet",
        "testnet" | "bitcoin_testnet" => "Bitcoin Testnet3",
        "testnet4" => "Bitcoin Testnet4",
        "regtest" | "bitcoin_regtest" => "Bitcoin Regtest",
        _ => "Test Network",
    }
}

/// Checks `^esc_[a-z0-9]{8,48}$` (matching `@ghostly/core/plsEscrow.ts`).
pub fn is_valid_escrow_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("esc_") else {
        return false;
    };
    (8..=48).contains(&rest.len())
        && rest
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

pub fn generate_escrow_id() -> String {
    format!("esc_{}", &Keys::generate().public_key().to_hex()[..16])
}

pub fn generate_proposal_id() -> String {
    format!("sp_{}", &Keys::generate().public_key().to_hex()[..16])
}

/// Computes `SHA256("ghostly-pls-escrow/1 role-bind\n" || contractId || "\n" || role || "\n" || ghostlyPeerKey || "\n" || termsHash)`.
pub fn role_bind_digest(
    contract_id: &str,
    role: EscrowRole,
    ghostly_peer_key: &str,
    terms_hash: &str,
) -> Result<[u8; 32]> {
    if !is_valid_escrow_id(contract_id) {
        bail!("invalid escrow contract id: {contract_id}");
    }
    let peer = ghostly_peer_key.trim();
    if peer.is_empty() {
        bail!("ghostlyPeerKey must not be empty");
    }
    decode_hex32(terms_hash).context("termsHash")?;
    let preimage = format!(
        "ghostly-pls-escrow/1 role-bind\n{contract_id}\n{}\n{peer}\n{}",
        role.as_str(),
        terms_hash.trim().to_ascii_lowercase()
    );
    Ok(hash::hash_bytes(preimage.as_bytes()))
}

pub fn sign_role_bind(
    secret: &[u8; 32],
    contract_id: &str,
    role: EscrowRole,
    ghostly_peer_key: &str,
    terms_hash: &str,
) -> Result<String> {
    let digest = role_bind_digest(contract_id, role, ghostly_peer_key, terms_hash)?;
    sign_digest(secret, &digest)
}

pub fn verify_role_bind(
    xonly_hex: &str,
    contract_id: &str,
    role: EscrowRole,
    ghostly_peer_key: &str,
    terms_hash: &str,
    sig_hex: &str,
) -> bool {
    let Ok(x) = normalize_pubkey(xonly_hex) else {
        return false;
    };
    let Ok(digest) = role_bind_digest(contract_id, role, ghostly_peer_key, terms_hash) else {
        return false;
    };
    verify_digest(&x, &digest, sig_hex)
}

pub fn payout_bind_digest(
    contract_id: &str,
    role: EscrowRole,
    payout_address: &str,
    terms_hash: &str,
) -> Result<[u8; 32]> {
    if !is_valid_escrow_id(contract_id) {
        bail!("invalid escrow contract id: {contract_id}");
    }
    let pa = payout_address.trim();
    if pa.is_empty() {
        bail!("payoutAddress must not be empty");
    }
    decode_hex32(terms_hash).context("termsHash")?;
    let preimage = format!(
        "ghostly-pls-escrow/1 payout-bind\n{contract_id}\n{}\n{pa}\n{}",
        role.as_str(),
        terms_hash.trim().to_ascii_lowercase()
    );
    Ok(hash::hash_bytes(preimage.as_bytes()))
}

pub fn sign_payout_bind(
    secret: &[u8; 32],
    contract_id: &str,
    role: EscrowRole,
    payout_address: &str,
    terms_hash: &str,
) -> Result<String> {
    let digest = payout_bind_digest(contract_id, role, payout_address, terms_hash)?;
    sign_digest(secret, &digest)
}

pub fn verify_payout_bind(
    xonly_hex: &str,
    contract_id: &str,
    role: EscrowRole,
    payout_address: &str,
    terms_hash: &str,
    sig_hex: &str,
) -> bool {
    let Ok(x) = normalize_pubkey(xonly_hex) else {
        return false;
    };
    let Ok(digest) = payout_bind_digest(contract_id, role, payout_address, terms_hash) else {
        return false;
    };
    verify_digest(&x, &digest, sig_hex)
}

pub fn dispute_digest(
    contract_id: &str,
    ts: u64,
    opened_by: EscrowRole,
    reason: &str,
    evidence: &[EvidenceRef],
) -> Result<[u8; 32]> {
    if !is_valid_escrow_id(contract_id) {
        bail!("invalid escrow contract id: {contract_id}");
    }
    let ev_hashes: Vec<String> = evidence
        .iter()
        .map(|e| e.sha256.trim().to_ascii_lowercase())
        .collect();
    let preimage = format!(
        "ghostly-pls-escrow/1 dispute\n{contract_id}\n{ts}\n{}\n{}\n{}",
        opened_by.as_str(),
        reason.trim(),
        ev_hashes.join(",")
    );
    Ok(hash::hash_bytes(preimage.as_bytes()))
}

pub fn sign_dispute(
    secret: &[u8; 32],
    contract_id: &str,
    ts: u64,
    opened_by: EscrowRole,
    reason: &str,
    evidence: &[EvidenceRef],
) -> Result<String> {
    let digest = dispute_digest(contract_id, ts, opened_by, reason, evidence)?;
    sign_digest(secret, &digest)
}

pub fn verify_dispute(
    xonly_hex: &str,
    contract_id: &str,
    ts: u64,
    opened_by: EscrowRole,
    reason: &str,
    evidence: &[EvidenceRef],
    sig_hex: &str,
) -> bool {
    let Ok(x) = normalize_pubkey(xonly_hex) else {
        return false;
    };
    let Ok(digest) = dispute_digest(contract_id, ts, opened_by, reason, evidence) else {
        return false;
    };
    verify_digest(&x, &digest, sig_hex)
}

pub fn settled_digest(
    contract_id: &str,
    ts: u64,
    by: EscrowRole,
    proposal_id: &str,
    resolution: SpendIntent,
    settlement_txid: &str,
) -> Result<[u8; 32]> {
    if !is_valid_escrow_id(contract_id) {
        bail!("invalid escrow contract id: {contract_id}");
    }
    decode_hex32(settlement_txid).context("settlementTxid")?;
    let preimage = format!(
        "ghostly-pls-escrow/1 settled\n{contract_id}\n{ts}\n{}\n{}\n{}\n{}",
        by.as_str(),
        proposal_id.trim(),
        resolution.as_str(),
        settlement_txid.trim().to_ascii_lowercase()
    );
    Ok(hash::hash_bytes(preimage.as_bytes()))
}

#[allow(clippy::too_many_arguments)]
pub fn sign_settled(
    secret: &[u8; 32],
    contract_id: &str,
    ts: u64,
    by: EscrowRole,
    proposal_id: &str,
    resolution: SpendIntent,
    settlement_txid: &str,
) -> Result<String> {
    let digest = settled_digest(
        contract_id,
        ts,
        by,
        proposal_id,
        resolution,
        settlement_txid,
    )?;
    sign_digest(secret, &digest)
}

#[allow(clippy::too_many_arguments)]
pub fn verify_settled(
    xonly_hex: &str,
    contract_id: &str,
    ts: u64,
    by: EscrowRole,
    proposal_id: &str,
    resolution: SpendIntent,
    settlement_txid: &str,
    sig_hex: &str,
) -> bool {
    let Ok(x) = normalize_pubkey(xonly_hex) else {
        return false;
    };
    let Ok(digest) = settled_digest(
        contract_id,
        ts,
        by,
        proposal_id,
        resolution,
        settlement_txid,
    ) else {
        return false;
    };
    verify_digest(&x, &digest, sig_hex)
}

pub fn cancel_digest(contract_id: &str, ts: u64, by: EscrowRole, reason: &str) -> Result<[u8; 32]> {
    if !is_valid_escrow_id(contract_id) {
        bail!("invalid escrow contract id: {contract_id}");
    }
    let preimage = format!(
        "ghostly-pls-escrow/1 cancel\n{contract_id}\n{ts}\n{}\n{}",
        by.as_str(),
        reason.trim()
    );
    Ok(hash::hash_bytes(preimage.as_bytes()))
}

pub fn sign_cancel(
    secret: &[u8; 32],
    contract_id: &str,
    ts: u64,
    by: EscrowRole,
    reason: &str,
) -> Result<String> {
    let digest = cancel_digest(contract_id, ts, by, reason)?;
    sign_digest(secret, &digest)
}

pub fn verify_cancel(
    xonly_hex: &str,
    contract_id: &str,
    ts: u64,
    by: EscrowRole,
    reason: &str,
    sig_hex: &str,
) -> bool {
    let Ok(x) = normalize_pubkey(xonly_hex) else {
        return false;
    };
    let Ok(digest) = cancel_digest(contract_id, ts, by, reason) else {
        return false;
    };
    verify_digest(&x, &digest, sig_hex)
}

#[derive(Debug, Clone)]
pub struct DeriveTaprootParams<'a> {
    pub buyer_xonly: &'a str,
    pub seller_xonly: &'a str,
    pub arbitrator_xonly: &'a str,
    pub quorum: u32,
    pub terms_hash: &'a str,
    pub timelock_blocks: u32,
    pub seller_bond_sats: u64,
    pub collateral_type: &'a str,
    pub network: &'a str,
}

fn two_of_two_leaf(
    a: &bitcoin::secp256k1::XOnlyPublicKey,
    b: &bitcoin::secp256k1::XOnlyPublicKey,
) -> bitcoin::ScriptBuf {
    ScriptBuilder::new()
        .push_x_only_key(a)
        .push_opcode(OP_CHECKSIG)
        .push_x_only_key(b)
        .push_opcode(OP_CHECKSIGADD)
        .push_opcode(OP_PUSHNUM_2)
        .push_opcode(OP_NUMEQUAL)
        .into_script()
}

/// Independently derives the WISP 208 2-of-3 Taproot escrow address (`taproot-v0`
/// or optional `taproot-csv-v1`).
pub fn derive_pls_taproot_address(p: &DeriveTaprootParams<'_>) -> Result<String> {
    decode_hex32(p.terms_hash).context("termsHash")?;
    let pls_net = to_pls_network(p.network)?;
    let buyer = normalize_pubkey(p.buyer_xonly)?;
    let seller = normalize_pubkey(p.seller_xonly)?;
    let arb = normalize_pubkey(p.arbitrator_xonly)?;
    if buyer == seller || buyer == arb || seller == arb {
        bail!("invalid multisig: buyer, seller, and arbitrator must be 3 distinct keys");
    }
    if p.quorum != 1 {
        bail!(
            "WISP 208 3-party profile requires quorum = 1, got {}",
            p.quorum
        );
    }

    match p.collateral_type {
        "taproot-v0" => {
            if p.timelock_blocks != 0 {
                bail!(
                    "taproot-v0 requires timelockBlocks = 0 (use taproot-csv-v1 for CSV timelock)"
                );
            }
            multisig::address(&[buyer, seller], &[arb], p.quorum, pls_net)
        }
        "taproot-csv-v1" => {
            if p.timelock_blocks == 0 || p.timelock_blocks > MAX_TIMELOCK_BLOCKS {
                bail!("taproot-csv-v1 requires 1 <= timelockBlocks <= {MAX_TIMELOCK_BLOCKS}");
            }
            if p.seller_bond_sats != 0 {
                bail!("taproot-csv-v1 unilateral buyer recovery requires sellerBondSats = 0");
            }
            let bx = xonly(&buyer)?;
            let sx = xonly(&seller)?;
            let ax = xonly(&arb)?;
            let l0 = two_of_two_leaf(&bx, &sx);
            let l1 = two_of_two_leaf(&bx, &ax);
            let l2 = two_of_two_leaf(&sx, &ax);
            let csv_leaf = ScriptBuilder::new()
                .push_int(p.timelock_blocks as i64)
                .push_opcode(OP_CSV)
                .push_opcode(OP_DROP)
                .push_x_only_key(&bx)
                .push_opcode(OP_CHECKSIG)
                .into_script();
            let internal_pk: bitcoin::secp256k1::PublicKey = INTERNAL_PUBKEY.parse()?;
            let (internal_xonly, _) = internal_pk.x_only_public_key();
            let secp = Secp256k1::verification_only();
            let spend_info =
                TaprootBuilder::with_huffman_tree(vec![(5, l0), (1, l1), (1, l2), (1, csv_leaf)])
                    .map_err(|e| anyhow!("taproot huffman tree failed: {e:?}"))?
                    .finalize(&secp, internal_xonly)
                    .map_err(|e| anyhow!("taproot finalize failed: {e:?}"))?;
            Ok(Address::p2tr_tweaked(spend_info.output_key(), btc_network(pls_net)?).to_string())
        }
        other => bail!("unsupported collateralType {other}"),
    }
}

/// Returns the three canonical 70-byte hex leaves for `taproot-v0`.
pub fn taproot_v0_leaves_hex(
    buyer_xonly: &str,
    seller_xonly: &str,
    arbitrator_xonly: &str,
) -> Result<[String; 3]> {
    let bx = xonly(&normalize_pubkey(buyer_xonly)?)?;
    let sx = xonly(&normalize_pubkey(seller_xonly)?)?;
    let ax = xonly(&normalize_pubkey(arbitrator_xonly)?)?;
    Ok([
        encode_hex(two_of_two_leaf(&bx, &sx).as_bytes()),
        encode_hex(two_of_two_leaf(&bx, &ax).as_bytes()),
        encode_hex(two_of_two_leaf(&sx, &ax).as_bytes()),
    ])
}

// ---------- Wire frames (`escrow.*`) ----------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedRoleSlot {
    pub peer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xonly: Option<String>,
    #[serde(rename = "payoutAddress", skip_serializing_if = "Option::is_none")]
    pub payout_address: Option<String>,
    #[serde(rename = "payoutBindSig", skip_serializing_if = "Option::is_none")]
    pub payout_bind_sig: Option<String>,
    #[serde(rename = "roleBindSig", skip_serializing_if = "Option::is_none")]
    pub role_bind_sig: Option<String>,
    #[serde(rename = "feeSats", skip_serializing_if = "Option::is_none")]
    pub fee_sats: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedRoles {
    pub buyer: ProposedRoleSlot,
    pub seller: ProposedRoleSlot,
    pub arbitrator: ProposedRoleSlot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscrowUtxoStatus {
    pub txid: String,
    pub vout: u32,
    pub sats: u64,
    pub confirmations: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscrowOutputSpec {
    pub address: String,
    pub sats: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestedSplit {
    pub role: EscrowRole,
    pub sats: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRef {
    #[serde(rename = "fileId")]
    pub file_id: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum EscrowOp {
    #[serde(rename = "escrow.propose")]
    Propose {
        id: String,
        ts: u64,
        #[serde(rename = "cardMsgId", skip_serializing_if = "Option::is_none")]
        card_msg_id: Option<String>,
        title: String,
        network: String,
        #[serde(rename = "collateralType")]
        collateral_type: String,
        #[serde(rename = "amountSats")]
        amount_sats: u64,
        #[serde(rename = "sellerBondSats", default)]
        seller_bond_sats: u64,
        #[serde(rename = "minConfirmations", default = "default_min_confs")]
        min_confirmations: u32,
        #[serde(rename = "timelockBlocks", default)]
        timelock_blocks: u32,
        #[serde(rename = "deadlineAt", skip_serializing_if = "Option::is_none")]
        deadline_at: Option<u64>,
        #[serde(rename = "termsHash")]
        terms_hash: String,
        #[serde(rename = "termsFileId", skip_serializing_if = "Option::is_none")]
        terms_file_id: Option<String>,
        quorum: u32,
        roles: Box<ProposedRoles>,
    },
    #[serde(rename = "escrow.join")]
    Join {
        id: String,
        ts: u64,
        role: EscrowRole,
        #[serde(skip_serializing_if = "Option::is_none")]
        peer: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        xonly: String,
        #[serde(rename = "payoutAddress", skip_serializing_if = "Option::is_none")]
        payout_address: Option<String>,
        #[serde(rename = "payoutBindSig", skip_serializing_if = "Option::is_none")]
        payout_bind_sig: Option<String>,
        #[serde(rename = "roleBindSig")]
        role_bind_sig: String,
        #[serde(rename = "recomputedAddress", skip_serializing_if = "Option::is_none")]
        recomputed_address: Option<String>,
        #[serde(rename = "contractSig", skip_serializing_if = "Option::is_none")]
        contract_sig: Option<String>,
    },
    #[serde(rename = "escrow.tx_status")]
    TxStatus {
        id: String,
        ts: u64,
        utxos: Vec<EscrowUtxoStatus>,
    },
    #[serde(rename = "escrow.cosign")]
    Cosign {
        id: String,
        ts: u64,
        #[serde(rename = "proposalId")]
        proposal_id: String,
        intent: SpendIntent,
        #[serde(rename = "deliveryDigest", skip_serializing_if = "Option::is_none")]
        delivery_digest: Option<String>,
        #[serde(rename = "deliveryFileId", skip_serializing_if = "Option::is_none")]
        delivery_file_id: Option<String>,
        #[serde(rename = "maxFeePercent")]
        max_fee_percent: f64,
        outputs: Vec<EscrowOutputSpec>,
        #[serde(rename = "feeSats")]
        fee_sats: u64,
        #[serde(rename = "psbtsMetadata")]
        psbts_metadata: Vec<PsbtMetadata>,
    },
    #[serde(rename = "escrow.dispute")]
    Dispute {
        id: String,
        ts: u64,
        #[serde(rename = "openedBy")]
        opened_by: EscrowRole,
        reason: String,
        #[serde(rename = "requestedSplit", default)]
        requested_split: Vec<RequestedSplit>,
        #[serde(default)]
        evidence: Vec<EvidenceRef>,
        #[serde(default)]
        sig: String,
    },
    #[serde(rename = "escrow.settled")]
    Settled {
        id: String,
        ts: u64,
        #[serde(default = "default_cancel_by")]
        by: EscrowRole,
        #[serde(
            rename = "proposalId",
            default,
            skip_serializing_if = "String::is_empty"
        )]
        proposal_id: String,
        resolution: SpendIntent,
        #[serde(rename = "settlementTxid")]
        settlement_txid: String,
        #[serde(default)]
        sig: String,
    },
    #[serde(rename = "escrow.cancel")]
    Cancel {
        id: String,
        ts: u64,
        #[serde(default = "default_cancel_by")]
        by: EscrowRole,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        sig: String,
    },
}

fn default_cancel_by() -> EscrowRole {
    EscrowRole::Buyer
}

fn default_min_confs() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EscrowFrame {
    pub t: String,
    pub v: u32,
    #[serde(flatten)]
    pub op: EscrowOp,
}

impl EscrowFrame {
    pub fn new(op: EscrowOp) -> Self {
        Self {
            t: "escrow".into(),
            v: 1,
            op,
        }
    }

    pub fn contract_id(&self) -> &str {
        match &self.op {
            EscrowOp::Propose { id, .. }
            | EscrowOp::Join { id, .. }
            | EscrowOp::TxStatus { id, .. }
            | EscrowOp::Cosign { id, .. }
            | EscrowOp::Dispute { id, .. }
            | EscrowOp::Settled { id, .. }
            | EscrowOp::Cancel { id, .. } => id,
        }
    }

    pub fn to_wire_json(&self) -> Result<String> {
        let s = serde_json::to_string(self)?;
        if s.len() > MAX_ESCROW_FRAME_BYTES {
            bail!(
                "escrow frame exceeds {} bytes ({})",
                MAX_ESCROW_FRAME_BYTES,
                s.len()
            );
        }
        Ok(s)
    }

    pub fn from_wire_json(raw: &str) -> Result<Self> {
        if raw.len() > MAX_ESCROW_FRAME_BYTES {
            bail!("escrow frame exceeds {} bytes", MAX_ESCROW_FRAME_BYTES);
        }
        let f: Self = serde_json::from_str(raw).context("invalid escrow frame JSON")?;
        if f.t != "escrow" || f.v != 1 {
            bail!("unsupported escrow frame header t={} v={}", f.t, f.v);
        }
        if !is_valid_escrow_id(f.contract_id()) {
            bail!("invalid escrow id {}", f.contract_id());
        }
        Ok(f)
    }
}

// ---------- Status Card (`sc` with `kind: "escrow"`, WISP 405 + WISP 406) ----------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardRoleStatus {
    pub label: String,
    pub signed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardRoleMap {
    pub buyer: CardRoleStatus,
    pub seller: CardRoleStatus,
    pub arbitrator: CardRoleStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardLink {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscrowCard {
    pub kind: String,
    pub id: String,
    pub title: String,
    pub state: EscrowState,
    pub network: String,
    #[serde(rename = "collateralType")]
    pub collateral_type: String,
    #[serde(rename = "amountSats")]
    pub amount_sats: u64,
    #[serde(rename = "sellerBondSats")]
    pub seller_bond_sats: u64,
    #[serde(rename = "termsHash")]
    pub terms_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    pub roles: CardRoleMap,
    #[serde(rename = "fundingTxid", skip_serializing_if = "Option::is_none")]
    pub funding_txid: Option<String>,
    #[serde(rename = "fundingVout", skip_serializing_if = "Option::is_none")]
    pub funding_vout: Option<u32>,
    pub confirmations: u32,
    #[serde(rename = "minConfirmations")]
    pub min_confirmations: u32,
    #[serde(rename = "timelockBlocks")]
    pub timelock_blocks: u32,
    #[serde(rename = "deadlineAt", skip_serializing_if = "Option::is_none")]
    pub deadline_at: Option<u64>,
    #[serde(rename = "settlementTxid", skip_serializing_if = "Option::is_none")]
    pub settlement_txid: Option<String>,
    #[serde(rename = "updatedAt")]
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<CardLink>,
}

impl EscrowCard {
    pub fn check_bounds(&self) -> Result<()> {
        if self.kind != "escrow" {
            bail!("card kind must be escrow");
        }
        if !is_valid_escrow_id(&self.id) {
            bail!("invalid card escrow id {}", self.id);
        }
        normalize_escrow_network(&self.network)?;
        let encoded = serde_json::to_string(self)?;
        if encoded.len() > MAX_ESCROW_CARD_BYTES {
            bail!("escrow card exceeds 8 KiB bound ({} bytes)", encoded.len());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wisp406Button {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

pub fn buttons_for_state(
    state: EscrowState,
    pending_intent: Option<SpendIntent>,
) -> Vec<Wisp406Button> {
    let b = |id: &str, label: &str, style: Option<&str>| Wisp406Button {
        id: id.into(),
        label: label.into(),
        style: style.map(String::from),
    };
    match state {
        EscrowState::Proposed => vec![
            b("join_seller", "Join as Seller", Some("primary")),
            b("join_arbitrator", "Join as Arbitrator", Some("primary")),
            b("cancel", "Cancel Escrow", Some("danger")),
        ],
        EscrowState::Joined => vec![
            b("fund", "Fund Escrow", Some("primary")),
            b("cancel", "Cancel Escrow", Some("danger")),
        ],
        EscrowState::FundedMempool | EscrowState::FundedConfirmed => vec![
            b("release", "Release Payment", Some("primary")),
            b("refund", "Request Refund", None),
            b("dispute", "Open Dispute", Some("danger")),
        ],
        EscrowState::Settling => match pending_intent {
            Some(SpendIntent::Refund) => vec![
                b("cosign_refund", "Co-sign Refund", Some("primary")),
                b("dispute", "Open Dispute", Some("danger")),
            ],
            _ => vec![
                b("cosign_release", "Claim & Broadcast", Some("primary")),
                b("dispute", "Open Dispute", Some("danger")),
            ],
        },
        EscrowState::Disputed => vec![
            b("arbitrate_buyer", "Arbitrate to Buyer", Some("primary")),
            b("arbitrate_seller", "Arbitrate to Seller", Some("primary")),
        ],
        EscrowState::Settled | EscrowState::Cancelled => vec![],
    }
}

fn format_sats(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

/// Plain-text fallback matching WISP 208 section 4.3 (`statusCardText`).
pub fn status_card_text(card: &EscrowCard) -> String {
    let total = card.amount_sats + card.seller_bond_sats;
    let short_hash = if card.terms_hash.len() >= 14 {
        format!(
            "{}...{}",
            &card.terms_hash[..8],
            &card.terms_hash[card.terms_hash.len() - 6..]
        )
    } else {
        card.terms_hash.clone()
    };
    let check = |signed: bool| if signed { "ok" } else { "pending" };
    let mut lines = vec![
        format!("🔒 Taproot Escrow · {}", card.title),
        format!(
            "{} · {} test sats · {}",
            card.state.badge(card.confirmations, card.min_confirmations),
            format_sats(total),
            network_display_label(&card.network)
        ),
        format!(
            "Buyer: {} ({}) · Seller: {} ({}) · Referee: {} ({})",
            card.roles.buyer.label,
            check(card.roles.buyer.signed),
            card.roles.seller.label,
            check(card.roles.seller.signed),
            card.roles.arbitrator.label,
            check(card.roles.arbitrator.signed)
        ),
        format!("Terms SHA-256: {short_hash}"),
    ];
    if let Some(addr) = &card.address {
        lines.push(format!("Safe: {addr}"));
    }
    if let Some(link) = card.links.first() {
        lines.push(format!("TX: {}", link.url));
    }
    lines.join("\n")
}

// ---------- Deterministic Escrow Record & State Machine ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoundRole {
    pub peer: String,
    pub label: String,
    pub xonly: Option<String>,
    pub payout_address: Option<String>,
    pub role_bind_sig: Option<String>,
    pub contract_sig: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveProposal {
    pub proposal_id: String,
    pub intent: SpendIntent,
    #[serde(default)]
    pub proposer_role: Option<EscrowRole>,
    pub delivery_digest: Option<String>,
    pub delivery_file_id: Option<String>,
    pub max_fee_percent: f64,
    pub outputs: Vec<EscrowOutputSpec>,
    pub fee_sats: u64,
    pub psbts_metadata: Vec<PsbtMetadata>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisputeRecord {
    pub opened_by: EscrowRole,
    pub reason: String,
    pub requested_split: Vec<RequestedSplit>,
    pub evidence: Vec<EvidenceRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EscrowRecord {
    pub id: String,
    pub chat_or_group: String,
    pub card_msg_id: Option<String>,
    #[serde(default)]
    pub action_msg_ids: Vec<String>,
    pub title: String,
    pub network: String,
    pub collateral_type: String,
    pub amount_sats: u64,
    pub seller_bond_sats: u64,
    pub min_confirmations: u32,
    pub timelock_blocks: u32,
    pub deadline_at: Option<u64>,
    pub terms_hash: String,
    pub terms_file_id: Option<String>,
    pub quorum: u32,
    pub state: EscrowState,
    pub buyer: BoundRole,
    pub seller: BoundRole,
    pub arbitrator: BoundRole,
    pub recomputed_address: Option<String>,
    pub unsigned_digest: Option<String>,
    pub utxos: Vec<EscrowUtxoStatus>,
    #[serde(default)]
    pub claimed_utxos: Vec<EscrowUtxoStatus>,
    pub active_proposals: Vec<ActiveProposal>,
    pub dispute: Option<DisputeRecord>,
    pub settlement_txid: Option<String>,
    #[serde(default)]
    pub claimed_settlement_txid: Option<String>,
    #[serde(default)]
    pub cancel_pending: bool,
    pub updated_at: u64,
}

impl EscrowRecord {
    pub fn total_collateral_sats(&self) -> u64 {
        self.amount_sats + self.seller_bond_sats
    }

    pub fn role_mut(&mut self, role: EscrowRole) -> &mut BoundRole {
        match role {
            EscrowRole::Buyer => &mut self.buyer,
            EscrowRole::Seller => &mut self.seller,
            EscrowRole::Arbitrator => &mut self.arbitrator,
        }
    }

    pub fn role_ref(&self, role: EscrowRole) -> &BoundRole {
        match role {
            EscrowRole::Buyer => &self.buyer,
            EscrowRole::Seller => &self.seller,
            EscrowRole::Arbitrator => &self.arbitrator,
        }
    }

    pub fn from_propose(chat_or_group: &str, frame: &EscrowFrame) -> Result<Self> {
        Self::from_propose_authenticated(chat_or_group, frame, None)
    }

    pub fn from_propose_authenticated(
        chat_or_group: &str,
        frame: &EscrowFrame,
        sender_peer: Option<&str>,
    ) -> Result<Self> {
        let EscrowOp::Propose {
            id,
            ts,
            card_msg_id,
            title,
            network,
            collateral_type,
            amount_sats,
            seller_bond_sats,
            min_confirmations,
            timelock_blocks,
            deadline_at,
            terms_hash,
            terms_file_id,
            quorum,
            roles,
        } = &frame.op
        else {
            bail!("expected escrow.propose frame");
        };
        if !is_valid_escrow_id(id) {
            bail!("invalid escrow id {id}");
        }
        let norm_net = normalize_escrow_network(network)?.to_string();
        let pls_net = to_pls_network(&norm_net)?;
        decode_hex32(terms_hash).context("termsHash")?;
        if *amount_sats < 546 {
            bail!("dust_amount: amountSats ({amount_sats}) is below the 546-sat dust floor");
        }
        if *seller_bond_sats > 0 && *seller_bond_sats < 546 {
            bail!(
                "dust_amount: sellerBondSats ({seller_bond_sats}) is below the 546-sat dust floor"
            );
        }
        if *quorum != 1 {
            bail!("quorum must be 1");
        }

        if let Some(sp) = sender_peer {
            if roles.buyer.peer != sp {
                bail!(
                    "unauthorized_peer: escrow.propose buyer.peer {} does not match authenticated Ghostly sender {sp}",
                    roles.buyer.peer
                );
            }
        }
        if roles.seller.xonly.is_some()
            || roles.seller.role_bind_sig.is_some()
            || roles.seller.payout_address.is_some()
            || roles.seller.payout_bind_sig.is_some()
            || roles.arbitrator.xonly.is_some()
            || roles.arbitrator.role_bind_sig.is_some()
            || roles.arbitrator.payout_address.is_some()
            || roles.arbitrator.payout_bind_sig.is_some()
        {
            bail!(
                "refused (invalid_propose_role_fields): escrow.propose may only bind buyer's own key and payoutAddress; seller and arbitrator must bind via escrow.join"
            );
        }

        // Proposer must bind buyer role with valid roleBindSig.
        let bx = roles
            .buyer
            .xonly
            .as_deref()
            .ok_or_else(|| anyhow!("escrow.propose missing buyer.xonly"))?;
        let bsig = roles
            .buyer
            .role_bind_sig
            .as_deref()
            .ok_or_else(|| anyhow!("escrow.propose missing buyer.roleBindSig"))?;
        if !verify_role_bind(
            bx,
            id,
            EscrowRole::Buyer,
            &roles.buyer.peer,
            terms_hash,
            bsig,
        ) {
            bail!("invalid buyer roleBindSig in escrow.propose");
        }

        let validated_buyer_payout = match &roles.buyer.payout_address {
            Some(pa) => {
                let parsed = crate::wallet::parse_address(pa, pls_net)?;
                let pbs = roles.buyer.payout_bind_sig.as_deref().ok_or_else(|| {
                    anyhow!(
                        "refused (missing_payout_bind_sig): escrow.propose with buyer.payoutAddress requires buyer.payoutBindSig"
                    )
                })?;
                if !verify_payout_bind(bx, id, EscrowRole::Buyer, pa, terms_hash, pbs)
                    && !verify_payout_bind(
                        bx,
                        id,
                        EscrowRole::Buyer,
                        &parsed.to_string(),
                        terms_hash,
                        pbs,
                    )
                {
                    bail!("invalid buyer payoutBindSig in escrow.propose");
                }
                Some(parsed.to_string())
            }
            None => {
                if roles.buyer.payout_bind_sig.is_some() {
                    bail!("buyer payoutBindSig provided without payoutAddress");
                }
                None
            }
        };

        Ok(Self {
            id: id.clone(),
            chat_or_group: chat_or_group.into(),
            card_msg_id: card_msg_id.clone(),
            action_msg_ids: vec![],
            title: title.clone(),
            network: norm_net,
            collateral_type: collateral_type.clone(),
            amount_sats: *amount_sats,
            seller_bond_sats: *seller_bond_sats,
            min_confirmations: (*min_confirmations).max(1),
            timelock_blocks: *timelock_blocks,
            deadline_at: *deadline_at,
            terms_hash: terms_hash.to_ascii_lowercase(),
            terms_file_id: terms_file_id.clone(),
            quorum: *quorum,
            state: EscrowState::Proposed,
            buyer: BoundRole {
                peer: roles.buyer.peer.clone(),
                label: roles.buyer.label.clone().unwrap_or_else(|| "Buyer".into()),
                xonly: Some(normalize_pubkey(bx)?),
                payout_address: validated_buyer_payout,
                role_bind_sig: Some(bsig.to_string()),
                contract_sig: None,
            },
            seller: BoundRole {
                peer: roles.seller.peer.clone(),
                label: roles
                    .seller
                    .label
                    .clone()
                    .unwrap_or_else(|| "Seller".into()),
                xonly: None,
                payout_address: None,
                role_bind_sig: None,
                contract_sig: None,
            },
            arbitrator: BoundRole {
                peer: roles.arbitrator.peer.clone(),
                label: roles
                    .arbitrator
                    .label
                    .clone()
                    .unwrap_or_else(|| "Arbitrator".into()),
                xonly: None,
                payout_address: None,
                role_bind_sig: None,
                contract_sig: None,
            },
            recomputed_address: None,
            unsigned_digest: None,
            utxos: vec![],
            claimed_utxos: vec![],
            active_proposals: vec![],
            dispute: None,
            settlement_txid: None,
            claimed_settlement_txid: None,
            cancel_pending: false,
            updated_at: *ts,
        })
    }

    pub fn unsigned_contract(&self) -> Result<UnsignedContract> {
        let bx = self
            .buyer
            .xonly
            .clone()
            .ok_or_else(|| anyhow!("buyer xonly key not bound yet"))?;
        let sx = self
            .seller
            .xonly
            .clone()
            .ok_or_else(|| anyhow!("seller xonly key not bound yet"))?;
        let ax = self
            .arbitrator
            .xonly
            .clone()
            .ok_or_else(|| anyhow!("arbitrator xonly key not bound yet"))?;
        let pls_net = to_pls_network(&self.network)?.to_string();
        let mut uc = UnsignedContract::new(NewContract {
            file_hash: self.terms_hash.clone(),
            clients: vec![bx.clone(), sx.clone()],
            arbitrators: vec![ax.clone()],
            quorum: self.quorum,
            network: pls_net,
        })?;
        if self.collateral_type != "taproot-v0" {
            let addr = derive_pls_taproot_address(&DeriveTaprootParams {
                buyer_xonly: &bx,
                seller_xonly: &sx,
                arbitrator_xonly: &ax,
                quorum: self.quorum,
                terms_hash: &self.terms_hash,
                timelock_blocks: self.timelock_blocks,
                seller_bond_sats: self.seller_bond_sats,
                collateral_type: &self.collateral_type,
                network: &self.network,
            })?;
            uc.collateral.kind = self.collateral_type.clone();
            uc.collateral.multisig_address = addr;
        }
        Ok(uc)
    }

    pub fn to_pls_contract(&self) -> Result<Contract> {
        let body = self.unsigned_contract()?;
        let mut signatures = BTreeMap::new();
        for r in [&self.buyer, &self.seller, &self.arbitrator] {
            if let (Some(k), Some(s)) = (&r.xonly, &r.contract_sig) {
                signatures.insert(k.clone(), s.clone());
            }
        }
        Ok(Contract { body, signatures })
    }

    pub fn apply_frame(&mut self, frame: &EscrowFrame) -> Result<()> {
        self.apply_frame_authenticated(frame, None)
    }

    pub fn apply_frame_authenticated(
        &mut self,
        frame: &EscrowFrame,
        sender_peer: Option<&str>,
    ) -> Result<()> {
        if frame.contract_id() != self.id {
            bail!(
                "frame escrow id {} does not match {}",
                frame.contract_id(),
                self.id
            );
        }
        if matches!(self.state, EscrowState::Settled | EscrowState::Cancelled) {
            bail!(
                "escrow {} is already terminal ({})",
                self.id,
                self.state.as_str()
            );
        }
        match &frame.op {
            EscrowOp::Propose { .. } => bail!("duplicate escrow.propose for {}", self.id),
            EscrowOp::Join {
                ts,
                role,
                peer,
                label,
                xonly: x_raw,
                payout_address,
                payout_bind_sig,
                role_bind_sig,
                recomputed_address,
                contract_sig,
                ..
            } => {
                if self.state != EscrowState::Proposed || !self.utxos.is_empty() {
                    bail!(
                        "refused (roles_locked): cannot join escrow in state {}",
                        self.state.as_str()
                    );
                }
                if self.role_ref(*role).contract_sig.is_some() {
                    bail!(
                        "refused (role_already_signed): role {} has already signed this contract",
                        role.as_str()
                    );
                }
                let x = normalize_pubkey(x_raw)?;
                if let Some(existing_x) = &self.role_ref(*role).xonly {
                    if existing_x != &x {
                        bail!(
                            "refused (role_already_bound): role {} is already bound to key {}, cannot overwrite with {x}",
                            role.as_str(),
                            existing_x
                        );
                    }
                }
                for other_role in [
                    EscrowRole::Buyer,
                    EscrowRole::Seller,
                    EscrowRole::Arbitrator,
                ] {
                    if other_role != *role && self.role_ref(other_role).xonly.as_deref() == Some(&x)
                    {
                        bail!("duplicate_role_key: {x} is already bound to another role");
                    }
                }
                let effective_peer = {
                    let current = &self.role_ref(*role).peer;
                    if !is_unpinned_peer(current) {
                        if let Some(sp) = sender_peer {
                            if sp != current {
                                bail!(
                                    "refused (unauthorized_peer): role {} is pinned to peer {}, rejected message from {sp}",
                                    role.as_str(),
                                    current
                                );
                            }
                        }
                        if let Some(p) = peer {
                            if p != current {
                                bail!(
                                    "refused (unauthorized_peer): role {} is pinned to peer {}, rejected join from {}",
                                    role.as_str(),
                                    current,
                                    p
                                );
                            }
                        }
                        current.clone()
                    } else {
                        if let (Some(sp), Some(p)) = (sender_peer, peer.as_deref()) {
                            if p != sp {
                                bail!(
                                    "refused (unauthorized_peer): join frame peer {p} does not match authenticated Ghostly sender {sp}"
                                );
                            }
                        }
                        sender_peer
                            .map(String::from)
                            .or_else(|| peer.clone())
                            .unwrap_or_else(|| format!("peer-{}", role.as_str()))
                    }
                };
                for other_role in [
                    EscrowRole::Buyer,
                    EscrowRole::Seller,
                    EscrowRole::Arbitrator,
                ] {
                    let other_peer = &self.role_ref(other_role).peer;
                    if other_role != *role
                        && !is_unpinned_peer(other_peer)
                        && other_peer == &effective_peer
                    {
                        bail!(
                            "duplicate_peer: Ghostly peer {effective_peer} is already bound to {}",
                            other_role.as_str()
                        );
                    }
                }
                if !verify_role_bind(
                    &x,
                    &self.id,
                    *role,
                    &effective_peer,
                    &self.terms_hash,
                    role_bind_sig,
                ) {
                    bail!("invalid roleBindSig for {}", role.as_str());
                }

                let pls_net = to_pls_network(&self.network)?;
                let normalized_payout = match payout_address {
                    Some(pa) => {
                        let parsed = crate::wallet::parse_address(pa, pls_net)?.to_string();
                        if let Some(pbs) = payout_bind_sig {
                            if !verify_payout_bind(&x, &self.id, *role, pa, &self.terms_hash, pbs)
                                && !verify_payout_bind(
                                    &x,
                                    &self.id,
                                    *role,
                                    &parsed,
                                    &self.terms_hash,
                                    pbs,
                                )
                            {
                                bail!("invalid payoutBindSig for {}", role.as_str());
                            }
                        }
                        Some(parsed)
                    }
                    None => {
                        if payout_bind_sig.is_some() {
                            bail!("payoutBindSig provided without payoutAddress");
                        }
                        None
                    }
                };

                {
                    let was_key_bound = self.role_ref(*role).xonly.is_some();
                    let slot = self.role_mut(*role);
                    if let Some(existing_pa) = &slot.payout_address {
                        if let Some(new_pa) = &normalized_payout {
                            if new_pa != existing_pa {
                                bail!(
                                    "refused (payout_address_immutable): {} payoutAddress is already locked to {}, cannot change to {}",
                                    role.as_str(),
                                    existing_pa,
                                    new_pa
                                );
                            }
                        }
                    } else if let Some(new_pa) = normalized_payout {
                        if was_key_bound && payout_bind_sig.is_none() {
                            bail!(
                                "refused (payout_address_immutable): {} payoutAddress cannot be set after initial key binding without payoutBindSig",
                                role.as_str()
                            );
                        }
                        slot.payout_address = Some(new_pa);
                    }
                    slot.peer = effective_peer;
                    if let Some(l) = label {
                        slot.label = l.clone();
                    }
                    slot.xonly = Some(x.clone());
                    slot.role_bind_sig = Some(role_bind_sig.clone());
                }

                // Once all 3 xonly keys are known, recompute the Taproot address and verify any contractSig.
                if self.buyer.xonly.is_some()
                    && self.seller.xonly.is_some()
                    && self.arbitrator.xonly.is_some()
                {
                    let uc = self.unsigned_contract()?;
                    let derived = uc.collateral.multisig_address.clone();
                    if let Some(claimed) = recomputed_address {
                        if *claimed != derived {
                            bail!(
                                "refused (address_mismatch): peer claimed address {claimed}, locally recomputed {derived}"
                            );
                        }
                    }
                    let digest = uc.digest()?;
                    self.recomputed_address = Some(derived);
                    self.unsigned_digest = Some(encode_hex(&digest));
                    if let Some(csig) = contract_sig {
                        if !verify_digest(&x, &digest, csig) {
                            bail!("invalid BIP-340 contractSig for {}", role.as_str());
                        }
                        self.role_mut(*role).contract_sig = Some(csig.clone());
                    }
                } else if contract_sig.is_some() {
                    bail!("cannot verify contractSig before all 3 role keys are known");
                }

                if self.all_roles_fully_signed() {
                    self.state = EscrowState::Joined;
                }
                self.updated_at = *ts;
            }
            EscrowOp::TxStatus { ts, utxos, .. } => {
                // Advisory hint only: never mutates `self.utxos` (which is strictly reserved
                // for Esplora-verified collateral UTXOs so peers cannot DoS Join/Cancel or
                // bypass `address_in_use`).
                self.claimed_utxos = utxos.clone();
                self.updated_at = *ts;
            }
            EscrowOp::Cosign {
                ts,
                proposal_id,
                intent,
                delivery_digest,
                delivery_file_id,
                max_fee_percent,
                outputs,
                fee_sats,
                psbts_metadata,
                ..
            } => {
                if !self.all_roles_fully_signed() {
                    bail!(
                        "refused (incomplete_signatures): cannot cosign before all 3 parties sign"
                    );
                }
                if self.collateral_type != "taproot-v0" {
                    bail!(
                        "refused (invalid_collateral_type): escrow.cosign requires collateralType taproot-v0, got {}",
                        self.collateral_type
                    );
                }
                if *intent == SpendIntent::DisputeAward
                    && self.state != EscrowState::Disputed
                    && self.dispute.is_none()
                {
                    bail!("refused (invalid_transition): dispute_award requires an open dispute");
                }
                if outputs.is_empty() {
                    bail!("cosign outputs must not be empty");
                }
                let pls_net = to_pls_network(&self.network)?;
                for o in outputs {
                    let parsed_addr = crate::wallet::parse_address(&o.address, pls_net)?;
                    spend::check_output_dust(&parsed_addr.script_pubkey(), o.sats)?;
                }

                let uc = self.unsigned_contract()?;
                let summary = spend::summarize(&uc, psbts_metadata)
                    .map_err(|e| anyhow!("mismatched_psbt_outputs or invalid PSBT: {e:#}"))?;
                if summary.fee_sats != *fee_sats {
                    bail!(
                        "cosign feeSats {} does not match PSBT fee {}",
                        fee_sats,
                        summary.fee_sats
                    );
                }
                let actual_outs: Vec<EscrowOutputSpec> = summary
                    .outputs
                    .iter()
                    .map(|o| EscrowOutputSpec {
                        address: o.address.clone(),
                        sats: o.sats,
                    })
                    .collect();
                if actual_outs != *outputs {
                    bail!("mismatched_psbt_outputs: frame outputs do not match PSBT outputs");
                }
                let percent = summary.fee_sats as f64 * 100.0 / summary.inputs_sats.max(1) as f64;
                if percent > *max_fee_percent {
                    bail!(
                        "PSBT fee {:.1}% exceeds maxFeePercent {}%",
                        percent,
                        max_fee_percent
                    );
                }

                // Determine which bound role key(s) signed EVERY candidate PSBT path.
                let bx = self.buyer.xonly.as_deref().unwrap();
                let sx = self.seller.xonly.as_deref().unwrap();
                let ax = self.arbitrator.xonly.as_deref().unwrap();
                let signed_every_path = |rx: &str| {
                    !summary.paths.is_empty()
                        && summary
                            .paths
                            .iter()
                            .all(|p| p.signed_by.iter().any(|k| k == rx))
                };
                let arb_signed = signed_every_path(ax);
                let buyer_signed = signed_every_path(bx);
                let seller_signed = signed_every_path(sx);

                let signer_role = match *intent {
                    SpendIntent::DisputeAward => {
                        if !arb_signed {
                            bail!(
                                "refused (unauthorized_role): dispute_award proposal must be signed by the bound arbitrator"
                            );
                        }
                        EscrowRole::Arbitrator
                    }
                    SpendIntent::Release | SpendIntent::Refund => {
                        if buyer_signed {
                            EscrowRole::Buyer
                        } else if seller_signed {
                            EscrowRole::Seller
                        } else {
                            bail!(
                                "refused (unauthorized_role): {:?} proposal must be signed by buyer or seller",
                                intent
                            );
                        }
                    }
                };
                if let Some(sp) = sender_peer {
                    let expected_peer = &self.role_ref(signer_role).peer;
                    if !is_unpinned_peer(expected_peer) && expected_peer != sp {
                        // Allow 2-of-2 PSBT if the sender is the second signer on that path.
                        let sender_also_signed = [
                            (EscrowRole::Buyer, buyer_signed),
                            (EscrowRole::Seller, seller_signed),
                            (EscrowRole::Arbitrator, arb_signed),
                        ]
                        .into_iter()
                        .any(|(r, ok)| ok && self.role_ref(r).peer == sp);
                        if !sender_also_signed {
                            bail!(
                                "refused (unauthorized_peer): cosign sender {sp} did not sign the PSBT"
                            );
                        }
                    }
                }
                let verified_proposer = Some(signer_role);
                if let Some(existing) = self
                    .active_proposals
                    .iter()
                    .find(|p| p.proposal_id == *proposal_id)
                {
                    if existing.proposer_role != verified_proposer {
                        bail!(
                            "refused (duplicate_proposal_id): proposalId `{proposal_id}` is already owned by {:?}",
                            existing.proposer_role
                        );
                    }
                    if existing.intent == SpendIntent::DisputeAward
                        && *intent != SpendIntent::DisputeAward
                    {
                        bail!(
                            "refused (duplicate_proposal_id): cannot overwrite dispute_award `{proposal_id}` with {:?}",
                            intent
                        );
                    }
                }
                self.active_proposals
                    .retain(|p| p.proposal_id != *proposal_id);
                self.active_proposals.push(ActiveProposal {
                    proposal_id: proposal_id.clone(),
                    intent: *intent,
                    proposer_role: verified_proposer,
                    delivery_digest: delivery_digest.clone(),
                    delivery_file_id: delivery_file_id.clone(),
                    max_fee_percent: *max_fee_percent,
                    outputs: outputs.clone(),
                    fee_sats: *fee_sats,
                    psbts_metadata: psbts_metadata.clone(),
                });
                let has_open_dispute =
                    self.state == EscrowState::Disputed || self.dispute.is_some();
                if !has_open_dispute || *intent == SpendIntent::DisputeAward {
                    self.state = EscrowState::Settling;
                }
                self.updated_at = *ts;
            }
            EscrowOp::Dispute {
                id,
                ts,
                opened_by,
                reason,
                requested_split,
                evidence,
                sig,
            } => {
                if !matches!(
                    self.state,
                    EscrowState::Joined
                        | EscrowState::FundedMempool
                        | EscrowState::FundedConfirmed
                        | EscrowState::Settling
                        | EscrowState::Disputed
                ) {
                    bail!("cannot open dispute in state {}", self.state.as_str());
                }
                if !matches!(opened_by, EscrowRole::Buyer | EscrowRole::Seller) {
                    bail!("only buyer or seller may open a dispute");
                }
                let role_slot = self.role_ref(*opened_by);
                let Some(rx) = role_slot.xonly.as_deref() else {
                    bail!("{} key is not bound", opened_by.as_str());
                };
                if let Some(sp) = sender_peer {
                    if !is_unpinned_peer(&role_slot.peer) && role_slot.peer != sp {
                        bail!(
                            "refused (unauthorized_peer): dispute openedBy {} does not match sender {sp}",
                            opened_by.as_str()
                        );
                    }
                }
                if !verify_dispute(rx, id, *ts, *opened_by, reason, evidence, sig) {
                    bail!(
                        "refused (invalid_signature): invalid or missing BIP-340 signature on escrow.dispute"
                    );
                }
                self.dispute = Some(DisputeRecord {
                    opened_by: *opened_by,
                    reason: reason.clone(),
                    requested_split: requested_split.clone(),
                    evidence: evidence.clone(),
                });
                self.state = EscrowState::Disputed;
                self.updated_at = *ts;
            }
            EscrowOp::Settled {
                id,
                ts,
                by,
                proposal_id,
                resolution,
                settlement_txid,
                sig,
            } => {
                let role_slot = self.role_ref(*by);
                let Some(rx) = role_slot.xonly.as_deref() else {
                    bail!("{} key is not bound", by.as_str());
                };
                if let Some(sp) = sender_peer {
                    if !is_unpinned_peer(&role_slot.peer) && role_slot.peer != sp {
                        bail!(
                            "refused (unauthorized_peer): settled frame by {} does not match sender {sp}",
                            by.as_str()
                        );
                    }
                }
                if !verify_settled(
                    rx,
                    id,
                    *ts,
                    *by,
                    proposal_id,
                    *resolution,
                    settlement_txid,
                    sig,
                ) {
                    bail!(
                        "refused (invalid_signature): invalid or missing BIP-340 signature on escrow.settled"
                    );
                }
                // Advisory hint only (WISP 208 section 2.2.4): never transitions `self.state` to
                // `Settled` until Esplora confirms the collateral outpoint is spent on-chain.
                self.claimed_settlement_txid = Some(settlement_txid.to_ascii_lowercase());
                self.updated_at = *ts;
            }
            EscrowOp::Cancel {
                id,
                ts,
                by,
                reason,
                sig,
            } => {
                if !matches!(self.state, EscrowState::Proposed | EscrowState::Joined)
                    || !self.utxos.is_empty()
                {
                    bail!("cannot cancel escrow in state {}", self.state.as_str());
                }
                if !matches!(by, EscrowRole::Buyer | EscrowRole::Seller) {
                    bail!("only buyer or seller may cancel before funding");
                }
                let role_slot = self.role_ref(*by);
                let Some(rx) = role_slot.xonly.as_deref() else {
                    bail!("{} key is not bound yet", by.as_str());
                };
                if let Some(sp) = sender_peer {
                    if !is_unpinned_peer(&role_slot.peer) && role_slot.peer != sp {
                        bail!(
                            "refused (unauthorized_peer): cancel frame by {} does not match sender {sp}",
                            by.as_str()
                        );
                    }
                }
                if !verify_cancel(rx, id, *ts, *by, reason, sig) {
                    bail!(
                        "refused (invalid_signature): invalid or missing BIP-340 signature on escrow.cancel"
                    );
                }
                if self.state == EscrowState::Proposed {
                    self.state = EscrowState::Cancelled;
                } else {
                    // In `Joined` (3-of-3 signed), require Esplora 0-UTXO verification before honoring `Cancelled`.
                    self.cancel_pending = true;
                }
                self.updated_at = *ts;
            }
        }
        Ok(())
    }

    pub fn all_roles_fully_signed(&self) -> bool {
        [&self.buyer, &self.seller, &self.arbitrator]
            .iter()
            .all(|r| r.xonly.is_some() && r.role_bind_sig.is_some() && r.contract_sig.is_some())
    }

    pub fn to_card(&self, explorer_link: Option<CardLink>) -> EscrowCard {
        let (funding_txid, funding_vout, confirmations) = match self.utxos.first() {
            Some(u) => (Some(u.txid.clone()), Some(u.vout), u.confirmations),
            None => (None, None, 0),
        };
        let mut links = Vec::new();
        if let Some(l) = explorer_link {
            links.push(l);
        }
        EscrowCard {
            kind: "escrow".into(),
            id: self.id.clone(),
            title: self.title.clone(),
            state: self.state,
            network: self.network.clone(),
            collateral_type: self.collateral_type.clone(),
            amount_sats: self.amount_sats,
            seller_bond_sats: self.seller_bond_sats,
            terms_hash: self.terms_hash.clone(),
            address: if self.all_roles_fully_signed() {
                self.recomputed_address.clone()
            } else {
                None
            },
            roles: CardRoleMap {
                buyer: CardRoleStatus {
                    label: self.buyer.label.clone(),
                    signed: self.buyer.contract_sig.is_some(),
                },
                seller: CardRoleStatus {
                    label: self.seller.label.clone(),
                    signed: self.seller.contract_sig.is_some(),
                },
                arbitrator: CardRoleStatus {
                    label: self.arbitrator.label.clone(),
                    signed: self.arbitrator.contract_sig.is_some(),
                },
            },
            funding_txid,
            funding_vout,
            confirmations,
            min_confirmations: self.min_confirmations,
            timelock_blocks: self.timelock_blocks,
            deadline_at: self.deadline_at,
            settlement_txid: self.settlement_txid.clone(),
            updated_at: self.updated_at,
            links,
        }
    }
}

/// Enforces WISP 208 section 2.1 before funding: independently recomputes the
/// Taproot address, checks all 3 role bindings and BIP-340 contract signatures,
/// and refuses any card whose displayed `address` mismatches `recomputedAddress`.
pub fn verify_card_for_funding(card: &EscrowCard, record: &EscrowRecord) -> Result<String> {
    card.check_bounds()?;
    if !record.all_roles_fully_signed() {
        bail!("refused (incomplete_signatures): Address verification failed: do not fund until buyer, seller, and arbitrator have all signed");
    }
    let bx = record.buyer.xonly.as_deref().unwrap();
    let sx = record.seller.xonly.as_deref().unwrap();
    let ax = record.arbitrator.xonly.as_deref().unwrap();

    for (role, slot) in [
        (EscrowRole::Buyer, &record.buyer),
        (EscrowRole::Seller, &record.seller),
        (EscrowRole::Arbitrator, &record.arbitrator),
    ] {
        let ok = verify_role_bind(
            slot.xonly.as_deref().unwrap(),
            &record.id,
            role,
            &slot.peer,
            &record.terms_hash,
            slot.role_bind_sig.as_deref().unwrap(),
        );
        if !ok {
            bail!(
                "refused (invalid_role_bind): {} role binding signature failed",
                role.as_str()
            );
        }
    }

    let recomputed = derive_pls_taproot_address(&DeriveTaprootParams {
        buyer_xonly: bx,
        seller_xonly: sx,
        arbitrator_xonly: ax,
        quorum: record.quorum,
        terms_hash: &record.terms_hash,
        timelock_blocks: record.timelock_blocks,
        seller_bond_sats: record.seller_bond_sats,
        collateral_type: &record.collateral_type,
        network: &record.network,
    })?;

    let uc = record.unsigned_contract()?;
    let digest = uc.digest()?;
    for (role, slot) in [
        (EscrowRole::Buyer, &record.buyer),
        (EscrowRole::Seller, &record.seller),
        (EscrowRole::Arbitrator, &record.arbitrator),
    ] {
        if !verify_digest(
            slot.xonly.as_deref().unwrap(),
            &digest,
            slot.contract_sig.as_deref().unwrap(),
        ) {
            bail!(
                "refused (incomplete_signatures): invalid contract signature for {}",
                role.as_str()
            );
        }
    }

    if card.address.as_deref() != Some(recomputed.as_str()) {
        bail!(
            "refused (address_mismatch): Address verification failed: do not fund (card showed {:?}, recomputed {recomputed})",
            card.address
        );
    }
    Ok(recomputed)
}

// ---------- Ghostly Marketplace Wire Envelope (`pls-market/1`) ----------

pub const CAPABILITY_PLS_MARKET: &str = "pls-market/1";
pub const MAX_MARKET_ENVELOPE_BYTES: usize = 16 * 1024;
pub const MAX_MARKET_TITLE_CHARS: usize = 140;
pub const MAX_MARKET_SUMMARY_CHARS: usize = 280;
pub const MAX_MARKET_DESCRIPTION_CHARS: usize = 2_000;
pub const MAX_MARKET_SATS: u64 = 2_100_000_000_000_000;

/// Checks `^pls-[a-z0-9_-]{4,48}$` (matching `@ghostly/core/plsEscrow.ts`).
pub fn is_valid_market_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("pls-") else {
        return false;
    };
    (4..=48).contains(&rest.len())
        && rest
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub fn generate_market_id() -> String {
    format!("pls-{}", &Keys::generate().public_key().to_hex()[..16])
}

/// Rejects NUL, C0/C1 control chars (except `\n` and `\t` when `allow_multiline` is true),
/// and Unicode bidi overrides/isolates (`U+202A..U+202E`, `U+2066..U+2069`), matching
/// `hasUnsafeMarketText` in `@ghostly/core/plsEscrow.ts`.
pub fn has_unsafe_market_text(text: &str, allow_multiline: bool) -> bool {
    for u in text.encode_utf16() {
        if u < 0x20 {
            if allow_multiline && (u == 0x09 || u == 0x0a) {
                continue;
            }
            return true;
        }
        if (0x7f..=0x9f).contains(&u)
            || (0x202a..=0x202e).contains(&u)
            || (0x2066..=0x2069).contains(&u)
        {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn validate_market_fields(
    id: &str,
    listing_type: &str,
    status: &str,
    price_sats: Option<u64>,
    ghostly_peer: Option<&str>,
    title: &str,
    summary: &str,
    description: &str,
) -> Result<()> {
    if !is_valid_market_id(id) {
        bail!(
            "invalid market listing id `{id}`; expected pls-<4..48 lowercase alphanumeric, _, or - chars>"
        );
    }
    if !matches!(listing_type, "offer" | "request" | "arbitrator") {
        bail!("unsupported listingType `{listing_type}`; expected offer, request, or arbitrator");
    }
    if !matches!(status, "active" | "closed") {
        bail!("unsupported market status `{status}`; expected active or closed");
    }
    let title_units = title.encode_utf16().count();
    if title_units == 0
        || title_units > MAX_MARKET_TITLE_CHARS
        || title.trim().is_empty()
        || has_unsafe_market_text(title, false)
    {
        bail!("invalid pls-market title: must be 1..={MAX_MARKET_TITLE_CHARS} single-line safe chars and non-blank");
    }
    let summary_units = summary.encode_utf16().count();
    if summary_units > MAX_MARKET_SUMMARY_CHARS || has_unsafe_market_text(summary, false) {
        bail!("invalid pls-market summary: must be 0..={MAX_MARKET_SUMMARY_CHARS} single-line safe chars");
    }
    let desc_units = description.encode_utf16().count();
    if desc_units > MAX_MARKET_DESCRIPTION_CHARS || has_unsafe_market_text(description, true) {
        bail!(
            "invalid pls-market description: must be 0..={MAX_MARKET_DESCRIPTION_CHARS} safe chars"
        );
    }
    if let Some(ps) = price_sats {
        if ps > MAX_MARKET_SATS {
            bail!("amount_out_of_range: priceSats ({ps}) exceeds {MAX_MARKET_SATS}");
        }
    }
    if let Some(gp) = ghostly_peer {
        if !is_z32_key(gp) {
            bail!("ghostlyPeer must be a valid 52-character Ghostly z32 peer key");
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GhostlyMarketEnvelope {
    pub kind: String,
    pub id: String,
    #[serde(rename = "listingType")]
    pub listing_type: String,
    pub title: String,
    pub summary: String,
    pub description: String,
    #[serde(rename = "priceSats", default)]
    pub price_sats: Option<u64>,
    pub status: String,
    #[serde(rename = "authorXonly")]
    pub author_xonly: String,
    #[serde(rename = "ghostlyPeer", skip_serializing_if = "Option::is_none")]
    pub ghostly_peer: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: u64,
    pub sig: String,
}

#[allow(clippy::too_many_arguments)]
pub fn market_listing_digest(
    id: &str,
    listing_type: &str,
    status: &str,
    created_at: u64,
    price_sats: Option<u64>,
    author_xonly: &str,
    ghostly_peer: Option<&str>,
    title: &str,
    summary: &str,
    description: &str,
) -> Result<[u8; 32]> {
    validate_market_fields(
        id,
        listing_type,
        status,
        price_sats,
        ghostly_peer,
        title,
        summary,
        description,
    )?;
    let norm_x = normalize_pubkey(author_xonly)?;
    let body_hash = encode_hex(&hash::hash_from_json(&serde_json::json!({
        "description": description,
        "summary": summary,
        "title": title,
    }))?);
    let preimage = format!(
        "ghostly-pls-market/1\n{id}\n{listing_type}\n{status}\n{created_at}\n{}\n{norm_x}\n{}\n{body_hash}",
        price_sats.map(|v| v.to_string()).unwrap_or_default(),
        ghostly_peer.unwrap_or("")
    );
    Ok(hash::hash_bytes(preimage.as_bytes()))
}

impl GhostlyMarketEnvelope {
    #[allow(clippy::too_many_arguments)]
    pub fn sign_new(
        secret: &[u8; 32],
        id: String,
        listing_type: &str,
        title: String,
        summary: String,
        description: String,
        price_sats: Option<u64>,
        status: &str,
        ghostly_peer: Option<String>,
        created_at: u64,
    ) -> Result<Self> {
        let author_xonly = crate::keys::pubkey_of(secret)?;
        let digest = market_listing_digest(
            &id,
            listing_type,
            status,
            created_at,
            price_sats,
            &author_xonly,
            ghostly_peer.as_deref(),
            &title,
            &summary,
            &description,
        )?;
        let sig = sign_digest(secret, &digest)?;
        let env = Self {
            kind: CAPABILITY_PLS_MARKET.into(),
            id,
            listing_type: listing_type.into(),
            title,
            summary,
            description,
            price_sats,
            status: status.into(),
            author_xonly,
            ghostly_peer,
            created_at,
            sig,
        };
        let _ = env.to_wire_json()?;
        Ok(env)
    }

    pub fn to_wire_json(&self) -> Result<String> {
        let s = serde_json::to_string(self)?;
        if s.len() > MAX_MARKET_ENVELOPE_BYTES {
            bail!(
                "pls-market envelope exceeds {} bytes ({})",
                MAX_MARKET_ENVELOPE_BYTES,
                s.len()
            );
        }
        Ok(s)
    }

    pub fn from_wire_json(raw: &str) -> Result<Self> {
        if raw.len() > MAX_MARKET_ENVELOPE_BYTES {
            bail!(
                "pls-market envelope exceeds {} bytes",
                MAX_MARKET_ENVELOPE_BYTES
            );
        }
        let mut env: Self =
            serde_json::from_str(raw).context("invalid pls-market JSON envelope")?;
        if env.kind != CAPABILITY_PLS_MARKET {
            bail!("unsupported market envelope kind `{}`", env.kind);
        }
        if env.author_xonly.len() != 64
            || !env.author_xonly.chars().all(|c| {
                c.is_ascii_lowercase() || (c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            })
        {
            bail!("authorXonly must be 64 lowercase hex characters");
        }
        if env.sig.len() != 128 || !env.sig.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!("sig must be 128 hex characters");
        }
        env.author_xonly = normalize_pubkey(&env.author_xonly)?;
        env.sig = env.sig.to_ascii_lowercase();
        let digest = market_listing_digest(
            &env.id,
            &env.listing_type,
            &env.status,
            env.created_at,
            env.price_sats,
            &env.author_xonly,
            env.ghostly_peer.as_deref(),
            &env.title,
            &env.summary,
            &env.description,
        )?;
        if !verify_digest(&env.author_xonly, &digest, &env.sig) {
            bail!("invalid BIP-340 signature on pls-market listing {}", env.id);
        }
        Ok(env)
    }
}

/// Extracts and verifies at most one ```` ```pls-market ```` block from a chat/group message,
/// matching `parsePlsMarketBlock` in `@ghostly/core/plsEscrow.ts` (rejects >32 KiB messages,
/// unclosed fences, and messages carrying multiple `pls-market` blocks).
pub fn parse_pls_market_message(text: &str) -> Result<Option<GhostlyMarketEnvelope>> {
    if !text.contains("```pls-market") {
        return Ok(None);
    }
    if text.len() > MAX_ESCROW_FRAME_BYTES {
        bail!(
            "pls-market message exceeds {} bytes",
            MAX_ESCROW_FRAME_BYTES
        );
    }
    let mut blocks: Vec<String> = Vec::new();
    let mut in_block = false;
    let mut body_lines: Vec<&str> = Vec::new();
    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if !in_block {
            if line.trim() == "```pls-market" {
                in_block = true;
                body_lines.clear();
            }
            continue;
        }
        let trimmed_end = line.trim_end();
        if trimmed_end.trim_start() == "```" {
            blocks.push(body_lines.join("\n"));
            in_block = false;
            body_lines.clear();
        } else if let Some(prefix) = trimmed_end.strip_suffix("```") {
            body_lines.push(prefix);
            blocks.push(body_lines.join("\n"));
            in_block = false;
            body_lines.clear();
        } else {
            body_lines.push(line);
        }
    }
    if in_block {
        bail!("unclosed ```pls-market fence");
    }
    if blocks.is_empty() {
        return Ok(None);
    }
    if blocks.len() > 1 {
        bail!("multiple ```pls-market blocks in one message are rejected");
    }
    Ok(Some(GhostlyMarketEnvelope::from_wire_json(
        blocks[0].trim(),
    )?))
}

/// Commutatively deduplicates verified `pls-market/1` envelopes by `(author_xonly, id)`,
/// matching `reducePlsMarketListings` in `@ghostly/core/plsEscrow.ts` (`createdAt` wins,
/// `"closed"` beats `"active"` at equal `createdAt`, then lexicographic `sig` tie-break).
pub fn reduce_market_envelopes<I>(envelopes: I) -> Vec<GhostlyMarketEnvelope>
where
    I: IntoIterator<Item = GhostlyMarketEnvelope>,
{
    let mut by_key: BTreeMap<(String, String), GhostlyMarketEnvelope> = BTreeMap::new();
    for cand in envelopes {
        let key = (cand.author_xonly.clone(), cand.id.clone());
        let replace = match by_key.get(&key) {
            None => true,
            Some(prev) => {
                if cand.created_at > prev.created_at {
                    true
                } else if cand.created_at == prev.created_at {
                    if cand.status == "closed" && prev.status != "closed" {
                        true
                    } else {
                        cand.status == prev.status && cand.sig > prev.sig
                    }
                } else {
                    false
                }
            }
        };
        if replace {
            by_key.insert(key, cand);
        }
    }
    let mut out: Vec<GhostlyMarketEnvelope> = by_key.into_values().collect();
    out.sort_by(|a, b| {
        b.created_at.cmp(&a.created_at).then_with(|| {
            format!("{}:{}", a.author_xonly, a.id).cmp(&format!("{}:{}", b.author_xonly, b.id))
        })
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &[u8] = b"PLS test document\n";
    const TERMS_HASH: &str = "2af0626b060567c52ecbaa98afd0c45d70c320b21409d520c7e3690242a8432e";
    const BUYER_X: &str = "b55f16363d70ae5034cc39554e8ce151254ab380bed2029cc7344807c22e6c1b";
    const SELLER_X: &str = "8677177e7ce4f8090f07661ac39636e4ea921bf28f7e45ba24dcf6ea56aa5f97";
    const ARB_X: &str = "017f1ce0d34892be7e930c8eea77f54ce300386dea5e883bf1da60f47d64f547";

    #[test]
    fn golden_vector_wisp_208_section_3_3_matches_byte_for_byte() {
        assert_eq!(encode_hex(&hash::hash_bytes(DOC)), TERMS_HASH);

        let leaves = taproot_v0_leaves_hex(BUYER_X, SELLER_X, ARB_X).unwrap();
        assert_eq!(
            leaves[0],
            "20b55f16363d70ae5034cc39554e8ce151254ab380bed2029cc7344807c22e6c1bac208677177e7ce4f8090f07661ac39636e4ea921bf28f7e45ba24dcf6ea56aa5f97ba529c"
        );
        assert_eq!(
            leaves[1],
            "20b55f16363d70ae5034cc39554e8ce151254ab380bed2029cc7344807c22e6c1bac20017f1ce0d34892be7e930c8eea77f54ce300386dea5e883bf1da60f47d64f547ba529c"
        );
        assert_eq!(
            leaves[2],
            "208677177e7ce4f8090f07661ac39636e4ea921bf28f7e45ba24dcf6ea56aa5f97ac20017f1ce0d34892be7e930c8eea77f54ce300386dea5e883bf1da60f47d64f547ba529c"
        );

        let addr = derive_pls_taproot_address(&DeriveTaprootParams {
            buyer_xonly: BUYER_X,
            seller_xonly: SELLER_X,
            arbitrator_xonly: ARB_X,
            quorum: 1,
            terms_hash: TERMS_HASH,
            timelock_blocks: 0,
            seller_bond_sats: 0,
            collateral_type: "taproot-v0",
            network: "mutinynet",
        })
        .unwrap();
        assert_eq!(
            addr,
            "tb1pszsrfeavu5cauef6sfq0e03mykprtyfrd86p2pecpw4jgvwaf4eqdr7v64"
        );

        let uc = UnsignedContract::new(NewContract {
            file_hash: TERMS_HASH.into(),
            clients: vec![BUYER_X.into(), SELLER_X.into()],
            arbitrators: vec![ARB_X.into()],
            quorum: 1,
            network: "bitcoin_signet".into(),
        })
        .unwrap();
        assert_eq!(
            encode_hex(&uc.digest().unwrap()),
            "b5bf4b6cb0e63c8503b9bd6f1eebb97df16e98800d8bc20197f5ff72637bb061"
        );
    }

    #[test]
    fn mainnet_policy_guard_rejects_bitcoin_and_mainnet() {
        for forbidden in ["bitcoin", "mainnet", "BITCOIN", "bitcoin_mainnet"] {
            let err = normalize_escrow_network(forbidden).unwrap_err().to_string();
            assert!(err.contains("mainnet_disabled"), "{forbidden}: {err}");
        }
    }

    #[test]
    fn tampered_card_address_or_missing_signature_blocks_funding() {
        let buyer = Keys::generate();
        let seller = Keys::generate();
        let arb = Keys::generate();
        let id = "esc_9f4k2m8x1p7q3r5t";

        let b_sec = buyer.secret_key().to_secret_bytes();
        let s_sec = seller.secret_key().to_secret_bytes();
        let a_sec = arb.secret_key().to_secret_bytes();

        let propose = EscrowFrame::new(EscrowOp::Propose {
            id: id.into(),
            ts: 1_796_040_000_000,
            card_msg_id: Some("msg-1".into()),
            title: "Test escrow".into(),
            network: "mutinynet".into(),
            collateral_type: "taproot-v0".into(),
            amount_sats: 50_000,
            seller_bond_sats: 0,
            min_confirmations: 1,
            timelock_blocks: 0,
            deadline_at: None,
            terms_hash: TERMS_HASH.into(),
            terms_file_id: None,
            quorum: 1,
            roles: Box::new(ProposedRoles {
                buyer: ProposedRoleSlot {
                    peer: "peer_buyer".into(),
                    label: Some("Miguel".into()),
                    xonly: Some(buyer.public_key().to_hex()),
                    payout_address: None,
                    payout_bind_sig: None,
                    role_bind_sig: Some(
                        sign_role_bind(&b_sec, id, EscrowRole::Buyer, "peer_buyer", TERMS_HASH)
                            .unwrap(),
                    ),
                    fee_sats: None,
                },
                seller: ProposedRoleSlot {
                    peer: "peer_seller".into(),
                    ..Default::default()
                },
                arbitrator: ProposedRoleSlot {
                    peer: "peer_arb".into(),
                    ..Default::default()
                },
            }),
        });

        let mut rec = EscrowRecord::from_propose("grp_1", &propose).unwrap();
        let incomplete_card = rec.to_card(None);
        let err = verify_card_for_funding(&incomplete_card, &rec)
            .unwrap_err()
            .to_string();
        assert!(err.contains("incomplete_signatures"), "{err}");

        // Seller joins (2/3 keys known, no contractSig yet).
        rec.apply_frame(&EscrowFrame::new(EscrowOp::Join {
            id: id.into(),
            ts: 1_796_040_010_000,
            role: EscrowRole::Seller,
            peer: Some("peer_seller".into()),
            label: Some("Ana".into()),
            xonly: seller.public_key().to_hex(),
            payout_address: None,
            payout_bind_sig: None,
            role_bind_sig: sign_role_bind(
                &s_sec,
                id,
                EscrowRole::Seller,
                "peer_seller",
                TERMS_HASH,
            )
            .unwrap(),
            recomputed_address: None,
            contract_sig: None,
        }))
        .unwrap();

        // Compute the 3-party contract so Arb, Buyer, and Seller can attach contractSig.
        let uc = UnsignedContract::new(NewContract {
            file_hash: TERMS_HASH.into(),
            clients: vec![buyer.public_key().to_hex(), seller.public_key().to_hex()],
            arbitrators: vec![arb.public_key().to_hex()],
            quorum: 1,
            network: "bitcoin_signet".into(),
        })
        .unwrap();
        let expected_addr = uc.collateral.multisig_address.clone();

        rec.apply_frame(&EscrowFrame::new(EscrowOp::Join {
            id: id.into(),
            ts: 1_796_040_020_000,
            role: EscrowRole::Arbitrator,
            peer: Some("peer_arb".into()),
            label: Some("Leo".into()),
            xonly: arb.public_key().to_hex(),
            payout_address: None,
            payout_bind_sig: None,
            role_bind_sig: sign_role_bind(
                &a_sec,
                id,
                EscrowRole::Arbitrator,
                "peer_arb",
                TERMS_HASH,
            )
            .unwrap(),
            recomputed_address: Some(expected_addr.clone()),
            contract_sig: Some(uc.sign(&a_sec).unwrap().1),
        }))
        .unwrap();

        for (role, peer, key, sec) in [
            (EscrowRole::Buyer, "peer_buyer", &buyer, &b_sec),
            (EscrowRole::Seller, "peer_seller", &seller, &s_sec),
        ] {
            rec.apply_frame(&EscrowFrame::new(EscrowOp::Join {
                id: id.into(),
                ts: 1_796_040_025_000,
                role,
                peer: Some(peer.into()),
                label: None,
                xonly: key.public_key().to_hex(),
                payout_address: None,
                payout_bind_sig: None,
                role_bind_sig: sign_role_bind(sec, id, role, peer, TERMS_HASH).unwrap(),
                recomputed_address: Some(expected_addr.clone()),
                contract_sig: Some(uc.sign(sec).unwrap().1),
            }))
            .unwrap();
        }
        assert_eq!(rec.state, EscrowState::Joined);

        let good_card = rec.to_card(None);
        assert_eq!(
            verify_card_for_funding(&good_card, &rec).unwrap(),
            expected_addr
        );

        let mut tampered = good_card.clone();
        let mut bad_addr = expected_addr.clone();
        let replacement = if bad_addr.ends_with('q') { "p" } else { "q" };
        bad_addr.replace_range(bad_addr.len() - 1.., replacement);
        tampered.address = Some(bad_addr);
        let err = verify_card_for_funding(&tampered, &rec)
            .unwrap_err()
            .to_string();
        assert!(err.contains("address_mismatch"), "{err}");
    }

    #[test]
    fn taproot_csv_v1_derives_distinct_valid_signet_address() {
        let v0 = derive_pls_taproot_address(&DeriveTaprootParams {
            buyer_xonly: BUYER_X,
            seller_xonly: SELLER_X,
            arbitrator_xonly: ARB_X,
            quorum: 1,
            terms_hash: TERMS_HASH,
            timelock_blocks: 0,
            seller_bond_sats: 0,
            collateral_type: "taproot-v0",
            network: "signet",
        })
        .unwrap();
        let csv = derive_pls_taproot_address(&DeriveTaprootParams {
            buyer_xonly: BUYER_X,
            seller_xonly: SELLER_X,
            arbitrator_xonly: ARB_X,
            quorum: 1,
            terms_hash: TERMS_HASH,
            timelock_blocks: 144,
            seller_bond_sats: 0,
            collateral_type: "taproot-csv-v1",
            network: "signet",
        })
        .unwrap();
        assert!(csv.starts_with("tb1p"));
        assert_ne!(v0, csv);
    }

    #[test]
    fn golden_spend_tx_matches_slice1_pls_escrow_ts_byte_for_byte() {
        let mut sk1 = [0u8; 32];
        sk1[31] = 1;
        let mut sk2 = [0u8; 32];
        sk2[31] = 2;
        let mut sk3 = [0u8; 32];
        sk3[31] = 3;

        let pk1 = crate::keys::pubkey_of(&sk1).unwrap();
        let pk2 = crate::keys::pubkey_of(&sk2).unwrap();
        let pk3 = crate::keys::pubkey_of(&sk3).unwrap();

        let uc = UnsignedContract::new(NewContract {
            file_hash: TERMS_HASH.into(),
            clients: vec![pk1, pk2],
            arbitrators: vec![pk3],
            quorum: 1,
            network: "bitcoin_signet".into(),
        })
        .unwrap();
        assert_eq!(
            uc.collateral.multisig_address,
            "tb1p0lzvd6emr5uy9rshe7vs2m9nz62aktzlvgk8vvhk84htp4y6hs4s76z62k"
        );

        let dest = crate::wallet::parse_address(
            "tb1pet7ep3czdu9k4wvdlz2fp5p8x2yp7t6ttyqg2c6cmh0lgeuu9lasvfnc28",
            "bitcoin_signet",
        )
        .unwrap();
        let utxos = vec![crate::wallet::Utxo {
            txid: "11".repeat(32),
            vout: 0,
            value: 85_000,
        }];
        let metas = crate::spend::start(
            &uc,
            &sk1,
            &utxos,
            &crate::spend::Plan {
                pay: vec![(dest, 84_820)],
                rest_to: None,
                fee_rate: 1.0,
                lock_time: None,
                max_fee_percent: 10.0,
            },
        )
        .unwrap();
        let done = crate::spend::continue_sign(&uc, &sk2, &metas, 10.0).unwrap();
        let tx = crate::spend::finalize(&uc, &done).unwrap();
        assert_eq!(
            bitcoin::consensus::encode::serialize_hex(&tx),
            "0200000000010111111111111111111111111111111111111111111111111111111111111111110000000000fdffffff01544b010000000000225120cafd90c7026f0b6ab98df89490d02732881f2f4b5900856358dddff4679c2ffb044003e17fc1838916cc2cdf5dac750e2b95de9e15350a4c75bcc7d29e52214afad47d11af15002a1aef3c549b1d86abb51feadcf276ebf48a46b29f6d4b3773c92f405249d472348a29c002751d3773a0f11311719b9075dfeffa3b953526f8463ae56342643dcfbf968bb1b35b6f796422c263f097b4d81fa872a872c27e27b52160462079be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798ac20c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5ba529c41c150929b74c1a04954b78b4b6035e97a5e078a5a0f28ec96d547bfee9ace803ac05cc5bc536143a782563e73fc207cd732356232b972da267a4b75723286d2ab9300000000"
        );
    }

    #[test]
    fn post_bind_key_and_payout_immutability_and_signed_lifecycle_frames() {
        let buyer = Keys::generate();
        let seller = Keys::generate();
        let arb = Keys::generate();
        let attacker = Keys::generate();
        let id = "esc_immutability1234";

        let b_sec = buyer.secret_key().to_secret_bytes();
        let s_sec = seller.secret_key().to_secret_bytes();
        let a_sec = arb.secret_key().to_secret_bytes();
        let atk_sec = attacker.secret_key().to_secret_bytes();

        let buyer_pa = crate::wallet::address(&b_sec, "bitcoin_signet")
            .unwrap()
            .to_string();
        let seller_pa = crate::wallet::address(&s_sec, "bitcoin_signet")
            .unwrap()
            .to_string();
        let attacker_pa = crate::wallet::address(&atk_sec, "bitcoin_signet")
            .unwrap()
            .to_string();

        let propose = EscrowFrame::new(EscrowOp::Propose {
            id: id.into(),
            ts: 1_796_050_000_000,
            card_msg_id: Some("m_card".into()),
            title: "Immutable bind check".into(),
            network: "mutinynet".into(),
            collateral_type: "taproot-v0".into(),
            amount_sats: 40_000,
            seller_bond_sats: 0,
            min_confirmations: 1,
            timelock_blocks: 0,
            deadline_at: None,
            terms_hash: TERMS_HASH.into(),
            terms_file_id: None,
            quorum: 1,
            roles: Box::new(ProposedRoles {
                buyer: ProposedRoleSlot {
                    peer: "peer:buyer".into(),
                    label: Some("Buyer".into()),
                    xonly: Some(buyer.public_key().to_hex()),
                    payout_address: Some(buyer_pa.clone()),
                    payout_bind_sig: Some(
                        sign_payout_bind(&b_sec, id, EscrowRole::Buyer, &buyer_pa, TERMS_HASH)
                            .unwrap(),
                    ),
                    role_bind_sig: Some(
                        sign_role_bind(&b_sec, id, EscrowRole::Buyer, "peer:buyer", TERMS_HASH)
                            .unwrap(),
                    ),
                    fee_sats: None,
                },
                seller: ProposedRoleSlot {
                    peer: "open:seller".into(),
                    ..Default::default()
                },
                arbitrator: ProposedRoleSlot {
                    peer: "open:arbitrator".into(),
                    ..Default::default()
                },
            }),
        });

        let mut rec =
            EscrowRecord::from_propose_authenticated("grp_sec", &propose, Some("peer:buyer"))
                .unwrap();

        // Seller binds first time with seller_pa.
        rec.apply_frame_authenticated(
            &EscrowFrame::new(EscrowOp::Join {
                id: id.into(),
                ts: 1_796_050_001_000,
                role: EscrowRole::Seller,
                peer: Some("peer:seller".into()),
                label: Some("Seller".into()),
                xonly: seller.public_key().to_hex(),
                payout_address: Some(seller_pa.clone()),
                payout_bind_sig: Some(
                    sign_payout_bind(&s_sec, id, EscrowRole::Seller, &seller_pa, TERMS_HASH)
                        .unwrap(),
                ),
                role_bind_sig: sign_role_bind(
                    &s_sec,
                    id,
                    EscrowRole::Seller,
                    "peer:seller",
                    TERMS_HASH,
                )
                .unwrap(),
                recomputed_address: None,
                contract_sig: None,
            }),
            Some("peer:seller"),
        )
        .unwrap();

        // Attacker cannot overwrite Seller's bound xonly key.
        let swap_err = rec
            .apply_frame_authenticated(
                &EscrowFrame::new(EscrowOp::Join {
                    id: id.into(),
                    ts: 1_796_050_002_000,
                    role: EscrowRole::Seller,
                    peer: Some("peer:attacker".into()),
                    label: None,
                    xonly: attacker.public_key().to_hex(),
                    payout_address: Some(attacker_pa.clone()),
                    payout_bind_sig: None,
                    role_bind_sig: sign_role_bind(
                        &atk_sec,
                        id,
                        EscrowRole::Seller,
                        "peer:attacker",
                        TERMS_HASH,
                    )
                    .unwrap(),
                    recomputed_address: None,
                    contract_sig: None,
                }),
                Some("peer:attacker"),
            )
            .unwrap_err()
            .to_string();
        assert!(swap_err.contains("role_already_bound"), "{swap_err}");

        // Even Seller herself cannot mutate payoutAddress once bound.
        let pa_err = rec
            .apply_frame_authenticated(
                &EscrowFrame::new(EscrowOp::Join {
                    id: id.into(),
                    ts: 1_796_050_003_000,
                    role: EscrowRole::Seller,
                    peer: Some("peer:seller".into()),
                    label: None,
                    xonly: seller.public_key().to_hex(),
                    payout_address: Some(attacker_pa.clone()),
                    payout_bind_sig: Some(
                        sign_payout_bind(&s_sec, id, EscrowRole::Seller, &attacker_pa, TERMS_HASH)
                            .unwrap(),
                    ),
                    role_bind_sig: sign_role_bind(
                        &s_sec,
                        id,
                        EscrowRole::Seller,
                        "peer:seller",
                        TERMS_HASH,
                    )
                    .unwrap(),
                    recomputed_address: None,
                    contract_sig: None,
                }),
                Some("peer:seller"),
            )
            .unwrap_err()
            .to_string();
        assert!(pa_err.contains("payout_address_immutable"), "{pa_err}");

        // Complete 3-of-3 join.
        let uc = UnsignedContract::new(NewContract {
            file_hash: TERMS_HASH.into(),
            clients: vec![buyer.public_key().to_hex(), seller.public_key().to_hex()],
            arbitrators: vec![arb.public_key().to_hex()],
            quorum: 1,
            network: "bitcoin_signet".into(),
        })
        .unwrap();
        let safe = uc.collateral.multisig_address.clone();

        for (role, peer, key, sec) in [
            (EscrowRole::Arbitrator, "peer:arb", &arb, &a_sec),
            (EscrowRole::Buyer, "peer:buyer", &buyer, &b_sec),
            (EscrowRole::Seller, "peer:seller", &seller, &s_sec),
        ] {
            rec.apply_frame_authenticated(
                &EscrowFrame::new(EscrowOp::Join {
                    id: id.into(),
                    ts: 1_796_050_010_000,
                    role,
                    peer: Some(peer.into()),
                    label: None,
                    xonly: key.public_key().to_hex(),
                    payout_address: None,
                    payout_bind_sig: None,
                    role_bind_sig: sign_role_bind(sec, id, role, peer, TERMS_HASH).unwrap(),
                    recomputed_address: Some(safe.clone()),
                    contract_sig: Some(uc.sign(sec).unwrap().1),
                }),
                Some(peer),
            )
            .unwrap();
        }
        assert_eq!(rec.state, EscrowState::Joined);

        // Once Joined, any further Join is rejected (roles_locked).
        let locked_err = rec
            .apply_frame_authenticated(
                &EscrowFrame::new(EscrowOp::Join {
                    id: id.into(),
                    ts: 1_796_050_015_000,
                    role: EscrowRole::Seller,
                    peer: Some("peer:seller".into()),
                    label: None,
                    xonly: seller.public_key().to_hex(),
                    payout_address: None,
                    payout_bind_sig: None,
                    role_bind_sig: sign_role_bind(
                        &s_sec,
                        id,
                        EscrowRole::Seller,
                        "peer:seller",
                        TERMS_HASH,
                    )
                    .unwrap(),
                    recomputed_address: Some(safe),
                    contract_sig: Some(uc.sign(&s_sec).unwrap().1),
                }),
                Some("peer:seller"),
            )
            .unwrap_err()
            .to_string();
        assert!(locked_err.contains("roles_locked"), "{locked_err}");

        // Unsigned or forged Cancel, Dispute, and Settled frames are rejected.
        for bad_frame in [
            EscrowFrame::new(EscrowOp::Cancel {
                id: id.into(),
                ts: 1_796_050_020_000,
                by: EscrowRole::Buyer,
                reason: "forged".into(),
                sig: String::new(),
            }),
            EscrowFrame::new(EscrowOp::Dispute {
                id: id.into(),
                ts: 1_796_050_020_000,
                opened_by: EscrowRole::Buyer,
                reason: "forged".into(),
                requested_split: vec![],
                evidence: vec![],
                sig: sign_dispute(
                    &atk_sec,
                    id,
                    1_796_050_020_000,
                    EscrowRole::Buyer,
                    "forged",
                    &[],
                )
                .unwrap(),
            }),
            EscrowFrame::new(EscrowOp::Settled {
                id: id.into(),
                ts: 1_796_050_020_000,
                by: EscrowRole::Seller,
                proposal_id: "sp_1234567890abcdef".into(),
                resolution: SpendIntent::Release,
                settlement_txid: "33".repeat(32),
                sig: String::new(),
            }),
        ] {
            let err = rec.apply_frame(&bad_frame).unwrap_err().to_string();
            assert!(err.contains("invalid_signature"), "{err}");
        }

        // Non-arbitrator cannot spoof a DisputeAward cosign proposal, and dust (< 546) outputs are rejected.
        let utxos = vec![crate::wallet::Utxo {
            txid: "44".repeat(32),
            vout: 0,
            value: 40_000,
        }];
        let sub_dust_err = crate::spend::start(
            &uc,
            &s_sec,
            &utxos,
            &crate::spend::Plan {
                pay: vec![(
                    crate::wallet::parse_address(&seller_pa, "bitcoin_signet").unwrap(),
                    400,
                )],
                rest_to: Some(crate::wallet::parse_address(&buyer_pa, "bitcoin_signet").unwrap()),
                fee_rate: 1.0,
                lock_time: None,
                max_fee_percent: 10.0,
            },
        )
        .unwrap_err()
        .to_string();
        assert!(sub_dust_err.contains("dust_amount"), "{sub_dust_err}");

        let seller_metas = crate::spend::start(
            &uc,
            &s_sec,
            &utxos,
            &crate::spend::Plan {
                pay: vec![],
                rest_to: Some(crate::wallet::parse_address(&seller_pa, "bitcoin_signet").unwrap()),
                fee_rate: 1.0,
                lock_time: None,
                max_fee_percent: 10.0,
            },
        )
        .unwrap();
        let seller_sum = crate::spend::summarize(&uc, &seller_metas).unwrap();
        // Before a dispute is opened, DisputeAward is rejected with invalid_transition.
        let arb_metas = crate::spend::start(
            &uc,
            &a_sec,
            &utxos,
            &crate::spend::Plan {
                pay: vec![],
                rest_to: Some(crate::wallet::parse_address(&buyer_pa, "bitcoin_signet").unwrap()),
                fee_rate: 1.0,
                lock_time: None,
                max_fee_percent: 10.0,
            },
        )
        .unwrap();
        let arb_sum = crate::spend::summarize(&uc, &arb_metas).unwrap();
        let premature_award_err = rec
            .apply_frame(&EscrowFrame::new(EscrowOp::Cosign {
                id: id.into(),
                ts: 1_796_050_024_000,
                proposal_id: "sp_arb_ruling_01".into(),
                intent: SpendIntent::DisputeAward,
                delivery_digest: None,
                delivery_file_id: None,
                max_fee_percent: 10.0,
                outputs: arb_sum
                    .outputs
                    .iter()
                    .map(|o| EscrowOutputSpec {
                        address: o.address.clone(),
                        sats: o.sats,
                    })
                    .collect(),
                fee_sats: arb_sum.fee_sats,
                psbts_metadata: arb_metas.clone(),
            }))
            .unwrap_err()
            .to_string();
        assert!(
            premature_award_err.contains("invalid_transition"),
            "{premature_award_err}"
        );

        // Open a genuine signed dispute from Buyer.
        let disp_ts = 1_796_050_024_500;
        rec.apply_frame_authenticated(
            &EscrowFrame::new(EscrowOp::Dispute {
                id: id.into(),
                ts: disp_ts,
                opened_by: EscrowRole::Buyer,
                reason: "incomplete work".into(),
                requested_split: vec![],
                evidence: vec![],
                sig: sign_dispute(
                    &b_sec,
                    id,
                    disp_ts,
                    EscrowRole::Buyer,
                    "incomplete work",
                    &[],
                )
                .unwrap(),
            }),
            Some("peer:buyer"),
        )
        .unwrap();
        assert_eq!(rec.state, EscrowState::Disputed);

        // Seller still cannot spoof a DisputeAward proposal during a dispute (`unauthorized_role`).
        let spoof_arb_err = rec
            .apply_frame(&EscrowFrame::new(EscrowOp::Cosign {
                id: id.into(),
                ts: 1_796_050_025_000,
                proposal_id: "sp_spoofarb12345678".into(),
                intent: SpendIntent::DisputeAward,
                delivery_digest: None,
                delivery_file_id: None,
                max_fee_percent: 10.0,
                outputs: seller_sum
                    .outputs
                    .iter()
                    .map(|o| EscrowOutputSpec {
                        address: o.address.clone(),
                        sats: o.sats,
                    })
                    .collect(),
                fee_sats: seller_sum.fee_sats,
                psbts_metadata: seller_metas.clone(),
            }))
            .unwrap_err()
            .to_string();
        assert!(
            spoof_arb_err.contains("unauthorized_role"),
            "{spoof_arb_err}"
        );

        // Arbitrator publishes valid DisputeAward `sp_arb_ruling_01`; losing Seller cannot clobber it by reusing `sp_arb_ruling_01`!
        rec.apply_frame_authenticated(
            &EscrowFrame::new(EscrowOp::Cosign {
                id: id.into(),
                ts: 1_796_050_026_000,
                proposal_id: "sp_arb_ruling_01".into(),
                intent: SpendIntent::DisputeAward,
                delivery_digest: None,
                delivery_file_id: None,
                max_fee_percent: 10.0,
                outputs: arb_sum
                    .outputs
                    .iter()
                    .map(|o| EscrowOutputSpec {
                        address: o.address.clone(),
                        sats: o.sats,
                    })
                    .collect(),
                fee_sats: arb_sum.fee_sats,
                psbts_metadata: arb_metas,
            }),
            Some("peer:arb"),
        )
        .unwrap();
        let clobber_err = rec
            .apply_frame_authenticated(
                &EscrowFrame::new(EscrowOp::Cosign {
                    id: id.into(),
                    ts: 1_796_050_027_000,
                    proposal_id: "sp_arb_ruling_01".into(),
                    intent: SpendIntent::Release,
                    delivery_digest: None,
                    delivery_file_id: None,
                    max_fee_percent: 10.0,
                    outputs: seller_sum
                        .outputs
                        .iter()
                        .map(|o| EscrowOutputSpec {
                            address: o.address.clone(),
                            sats: o.sats,
                        })
                        .collect(),
                    fee_sats: seller_sum.fee_sats,
                    psbts_metadata: seller_metas,
                }),
                Some("peer:seller"),
            )
            .unwrap_err()
            .to_string();
        assert!(
            clobber_err.contains("duplicate_proposal_id"),
            "{clobber_err}"
        );
        assert_eq!(rec.active_proposals.len(), 1);
        assert_eq!(rec.active_proposals[0].intent, SpendIntent::DisputeAward);

        // Validly signed Settled frame (even without proposalId on wire) only records `claimed_settlement_txid`.
        let raw_settled_no_prop = serde_json::json!({
            "t": "escrow",
            "v": 1,
            "op": "escrow.settled",
            "id": id,
            "ts": 1_796_050_030_000u64,
            "by": "seller",
            "resolution": "release",
            "settlementTxid": "55".repeat(32),
            "sig": sign_settled(
                &s_sec,
                id,
                1_796_050_030_000,
                EscrowRole::Seller,
                "",
                SpendIntent::Release,
                &"55".repeat(32),
            ).unwrap()
        });
        let settled_no_prop =
            EscrowFrame::from_wire_json(&raw_settled_no_prop.to_string()).unwrap();
        rec.apply_frame_authenticated(&settled_no_prop, Some("peer:seller"))
            .unwrap();
        assert_eq!(rec.state, EscrowState::Settling);
        assert_eq!(
            rec.claimed_settlement_txid.as_deref(),
            Some("55".repeat(32).as_str())
        );
    }

    #[test]
    fn propose_rejects_planted_seller_payout_and_tx_status_never_blocks_join_or_cancel() {
        let buyer = Keys::generate();
        let seller = Keys::generate();
        let b_sec = buyer.secret_key().to_secret_bytes();
        let s_sec = seller.secret_key().to_secret_bytes();
        let buyer_pa = crate::wallet::address(&b_sec, "bitcoin_signet")
            .unwrap()
            .to_string();
        let id = "esc_proposeguard1234";

        // 1. Buyer tries to plant `roles.seller.payoutAddress = buyer_pa` in `escrow.propose` -> rejected!
        let planted = EscrowFrame::new(EscrowOp::Propose {
            id: id.into(),
            ts: 1_796_060_000_000,
            card_msg_id: None,
            title: "Planted seller payout".into(),
            network: "mutinynet".into(),
            collateral_type: "taproot-v0".into(),
            amount_sats: 30_000,
            seller_bond_sats: 0,
            min_confirmations: 1,
            timelock_blocks: 0,
            deadline_at: None,
            terms_hash: TERMS_HASH.into(),
            terms_file_id: None,
            quorum: 1,
            roles: Box::new(ProposedRoles {
                buyer: ProposedRoleSlot {
                    peer: "peer:buyer".into(),
                    label: None,
                    xonly: Some(buyer.public_key().to_hex()),
                    payout_address: Some(buyer_pa.clone()),
                    payout_bind_sig: Some(
                        sign_payout_bind(&b_sec, id, EscrowRole::Buyer, &buyer_pa, TERMS_HASH)
                            .unwrap(),
                    ),
                    role_bind_sig: Some(
                        sign_role_bind(&b_sec, id, EscrowRole::Buyer, "peer:buyer", TERMS_HASH)
                            .unwrap(),
                    ),
                    fee_sats: None,
                },
                seller: ProposedRoleSlot {
                    peer: "open:seller".into(),
                    payout_address: Some(buyer_pa.clone()),
                    ..Default::default()
                },
                arbitrator: ProposedRoleSlot {
                    peer: "open:arbitrator".into(),
                    ..Default::default()
                },
            }),
        });
        let err = EscrowRecord::from_propose_authenticated("grp_1", &planted, Some("peer:buyer"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("invalid_propose_role_fields"), "{err}");

        // 2. Buyer sets `buyer.payoutAddress` without `buyer.payoutBindSig` -> rejected!
        let unsigned_pa = EscrowFrame::new(EscrowOp::Propose {
            id: id.into(),
            ts: 1_796_060_000_000,
            card_msg_id: None,
            title: "Unsigned buyer payout".into(),
            network: "mutinynet".into(),
            collateral_type: "taproot-v0".into(),
            amount_sats: 30_000,
            seller_bond_sats: 0,
            min_confirmations: 1,
            timelock_blocks: 0,
            deadline_at: None,
            terms_hash: TERMS_HASH.into(),
            terms_file_id: None,
            quorum: 1,
            roles: Box::new(ProposedRoles {
                buyer: ProposedRoleSlot {
                    peer: "peer:buyer".into(),
                    label: None,
                    xonly: Some(buyer.public_key().to_hex()),
                    payout_address: Some(buyer_pa.clone()),
                    payout_bind_sig: None,
                    role_bind_sig: Some(
                        sign_role_bind(&b_sec, id, EscrowRole::Buyer, "peer:buyer", TERMS_HASH)
                            .unwrap(),
                    ),
                    fee_sats: None,
                },
                seller: ProposedRoleSlot {
                    peer: "open:seller".into(),
                    ..Default::default()
                },
                arbitrator: ProposedRoleSlot {
                    peer: "open:arbitrator".into(),
                    ..Default::default()
                },
            }),
        });
        let err2 =
            EscrowRecord::from_propose_authenticated("grp_1", &unsigned_pa, Some("peer:buyer"))
                .unwrap_err()
                .to_string();
        assert!(err2.contains("missing_payout_bind_sig"), "{err2}");

        // 3. Unauthenticated `escrow.tx_status` only populates `claimed_utxos` and NEVER blocks `Join` or `Cancel`!
        let clean = EscrowFrame::new(EscrowOp::Propose {
            id: id.into(),
            ts: 1_796_060_000_000,
            card_msg_id: None,
            title: "Clean propose".into(),
            network: "mutinynet".into(),
            collateral_type: "taproot-v0".into(),
            amount_sats: 30_000,
            seller_bond_sats: 0,
            min_confirmations: 1,
            timelock_blocks: 0,
            deadline_at: None,
            terms_hash: TERMS_HASH.into(),
            terms_file_id: None,
            quorum: 1,
            roles: Box::new(ProposedRoles {
                buyer: ProposedRoleSlot {
                    peer: "peer:buyer".into(),
                    label: None,
                    xonly: Some(buyer.public_key().to_hex()),
                    payout_address: Some(buyer_pa.clone()),
                    payout_bind_sig: Some(
                        sign_payout_bind(&b_sec, id, EscrowRole::Buyer, &buyer_pa, TERMS_HASH)
                            .unwrap(),
                    ),
                    role_bind_sig: Some(
                        sign_role_bind(&b_sec, id, EscrowRole::Buyer, "peer:buyer", TERMS_HASH)
                            .unwrap(),
                    ),
                    fee_sats: None,
                },
                seller: ProposedRoleSlot {
                    peer: "open:seller".into(),
                    ..Default::default()
                },
                arbitrator: ProposedRoleSlot {
                    peer: "open:arbitrator".into(),
                    ..Default::default()
                },
            }),
        });
        let mut rec =
            EscrowRecord::from_propose_authenticated("grp_1", &clean, Some("peer:buyer")).unwrap();
        rec.apply_frame_authenticated(
            &EscrowFrame::new(EscrowOp::TxStatus {
                id: id.into(),
                ts: 1_796_060_001_000,
                utxos: vec![EscrowUtxoStatus {
                    txid: "aa".repeat(32),
                    vout: 0,
                    sats: 30_000,
                    confirmations: 1,
                }],
            }),
            Some("peer:mallory"),
        )
        .unwrap();
        assert!(rec.utxos.is_empty());
        assert_eq!(rec.claimed_utxos.len(), 1);

        // Seller can still join cleanly, and Buyer can still cancel cleanly!
        let seller_pa = crate::wallet::address(&s_sec, "bitcoin_signet")
            .unwrap()
            .to_string();
        rec.apply_frame_authenticated(
            &EscrowFrame::new(EscrowOp::Join {
                id: id.into(),
                ts: 1_796_060_002_000,
                role: EscrowRole::Seller,
                peer: Some("peer:seller".into()),
                label: None,
                xonly: seller.public_key().to_hex(),
                payout_address: Some(seller_pa.clone()),
                payout_bind_sig: Some(
                    sign_payout_bind(&s_sec, id, EscrowRole::Seller, &seller_pa, TERMS_HASH)
                        .unwrap(),
                ),
                role_bind_sig: sign_role_bind(
                    &s_sec,
                    id,
                    EscrowRole::Seller,
                    "peer:seller",
                    TERMS_HASH,
                )
                .unwrap(),
                recomputed_address: None,
                contract_sig: None,
            }),
            Some("peer:seller"),
        )
        .unwrap();

        let cancel_ts = 1_796_060_003_000;
        rec.apply_frame_authenticated(
            &EscrowFrame::new(EscrowOp::Cancel {
                id: id.into(),
                ts: cancel_ts,
                by: EscrowRole::Buyer,
                reason: "cancelled".into(),
                sig: sign_cancel(&b_sec, id, cancel_ts, EscrowRole::Buyer, "cancelled").unwrap(),
            }),
            Some("peer:buyer"),
        )
        .unwrap();
        assert_eq!(rec.state, EscrowState::Cancelled);
    }

    #[test]
    fn pls_market_v1_signing_digest_z32_bounds_and_commutative_close() {
        let leo = Keys::generate();
        let attacker = Keys::generate();
        let leo_sec = leo.secret_key().to_secret_bytes();
        let leo_z32 = to_z32(&hash::hash_bytes(b"mock-ghostly-peer:leo"));
        assert_eq!(leo_z32.len(), 52);
        assert!(is_z32_key(&leo_z32));
        assert!(!is_z32_key("peer:leo"));

        // Non-z32 ghostlyPeer is rejected!
        assert!(GhostlyMarketEnvelope::sign_new(
            &leo_sec,
            "pls-leo_arbitrator01".into(),
            "arbitrator",
            "Bitcoin Signet Referee".into(),
            "Fast 2-of-3 dispute resolution".into(),
            "Available daily.".into(),
            Some(1_000),
            "active",
            Some("peer:leo".into()),
            1_795_950_000,
        )
        .is_err());

        // Blank title on `"closed"` or bidi override in summary is rejected!
        assert!(GhostlyMarketEnvelope::sign_new(
            &leo_sec,
            "pls-leo_arbitrator01".into(),
            "arbitrator",
            "   ".into(),
            "".into(),
            "".into(),
            None,
            "closed",
            Some(leo_z32.clone()),
            1_795_950_000,
        )
        .is_err());
        assert!(GhostlyMarketEnvelope::sign_new(
            &leo_sec,
            "pls-leo_arbitrator01".into(),
            "arbitrator",
            "Valid title".into(),
            "Bidi \u{202E} spoof".into(),
            "".into(),
            None,
            "active",
            Some(leo_z32.clone()),
            1_795_950_000,
        )
        .is_err());

        let env = GhostlyMarketEnvelope::sign_new(
            &leo_sec,
            "pls-leo_arbitrator01".into(),
            "arbitrator",
            "Bitcoin Signet Referee".into(),
            "Fast 2-of-3 dispute resolution".into(),
            "Available daily for software delivery escrows.\nLine 2.".into(),
            Some(1_000),
            "active",
            Some(leo_z32.clone()),
            1_795_950_000,
        )
        .unwrap();
        let wire = env.to_wire_json().unwrap();
        let parsed = GhostlyMarketEnvelope::from_wire_json(&wire).unwrap();
        assert_eq!(parsed, env);

        // Multiple ```pls-market blocks in a single message are rejected!
        let two_blocks = format!("```pls-market\n{wire}\n```\n```pls-market\n{wire}\n```");
        assert!(parse_pls_market_message(&two_blocks).is_err());

        // Same-second `"closed"` wins commutatively regardless of arrival order!
        let closed_same_sec = GhostlyMarketEnvelope::sign_new(
            &leo_sec,
            "pls-leo_arbitrator01".into(),
            "arbitrator",
            "Bitcoin Signet Referee".into(),
            "Fast 2-of-3 dispute resolution".into(),
            "Available daily for software delivery escrows.\nLine 2.".into(),
            Some(1_000),
            "closed",
            Some(leo_z32),
            1_795_950_000,
        )
        .unwrap();
        let r1 = reduce_market_envelopes(vec![env.clone(), closed_same_sec.clone()]);
        let r2 = reduce_market_envelopes(vec![closed_same_sec, env.clone()]);
        assert_eq!(r1[0].status, "closed");
        assert_eq!(r2[0].status, "closed");

        // Tamper with authorXonly or priceSats -> signature verification fails.
        let mut bad = env.clone();
        bad.price_sats = Some(0);
        let bad_wire = serde_json::to_string(&bad).unwrap();
        assert!(GhostlyMarketEnvelope::from_wire_json(&bad_wire).is_err());

        let mut spoof = env;
        spoof.author_xonly = attacker.public_key().to_hex();
        let spoof_wire = serde_json::to_string(&spoof).unwrap();
        assert!(GhostlyMarketEnvelope::from_wire_json(&spoof_wire).is_err());
    }
}
