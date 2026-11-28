//! Public keys and the contract pubkey tweak.
//!
//! PLS uses one secp256k1 key per person: the Nostr key. The same x-only key
//! identifies the person on Nostr, signs the contract and goes into the multisig.

use anyhow::{anyhow, bail, Context, Result};
use bitcoin::key::{Parity, Secp256k1};
use bitcoin::secp256k1::{Keypair, Message, Scalar, SecretKey, XOnlyPublicKey};
use nostr::nips::nip19::FromBech32;

/// Accepts `npub1...`, 64-char x-only hex, or 66-char compressed hex.
/// Returns the 64-char x-only hex the web app stores (`pubkey.slice(-64)`).
pub fn normalize_pubkey(input: &str) -> Result<String> {
    let input = input.trim();
    let hex = if input.starts_with("npub1") {
        nostr::key::PublicKey::from_bech32(input)
            .with_context(|| format!("invalid npub: {input}"))?
            .to_hex()
    } else if input.len() == 66 && (input.starts_with("02") || input.starts_with("03")) {
        input[2..].to_lowercase()
    } else if input.len() == 64 {
        input.to_lowercase()
    } else {
        bail!("not a public key (want npub, 64 or 66 hex chars): {input}");
    };
    xonly(&hex)?;
    Ok(hex)
}

/// Parses 64-char x-only hex.
pub fn xonly(hex: &str) -> Result<XOnlyPublicKey> {
    hex.parse::<XOnlyPublicKey>()
        .map_err(|e| anyhow!("invalid x-only public key {hex}: {e}"))
}

/// `npub1...` for a 64-char hex key, for display.
pub fn to_npub(hex: &str) -> Result<String> {
    use nostr::nips::nip19::ToBech32;
    Ok(nostr::key::PublicKey::from_hex(hex)?.to_bech32()?)
}

/// Port of `tweakContractPubkey` in pls-bjp.
///
/// Adds the document hash to the person's key. The result goes into Nostr `h`
/// tags, so only someone holding the same document can find the events.
///
/// The web app writes the parity byte inverted (`parity ? 0x02 : 0x03`). This is
/// copied as is: changing it would stop matching events the web app publishes.
pub fn tweak_contract_pubkey(file_hash_hex: &str, pubkey_hex: &str) -> Result<String> {
    let secp = Secp256k1::verification_only();
    let key = xonly(pubkey_hex)?;
    let tweak_bytes: [u8; 32] = decode_hex32(file_hash_hex).context("file hash")?;
    let tweak =
        Scalar::from_be_bytes(tweak_bytes).map_err(|_| anyhow!("file hash out of range"))?;
    let (tweaked, parity) = key
        .add_tweak(&secp, &tweak)
        .map_err(|e| anyhow!("cannot tweak public key: {e}"))?;
    let prefix = match parity {
        Parity::Odd => "02",
        Parity::Even => "03",
    };
    Ok(format!("{prefix}{tweaked}"))
}

/// BIP-340 signature over a 32-byte digest, as `ECPair.signSchnorr` does.
pub fn sign_digest(secret: &[u8; 32], digest: &[u8; 32]) -> Result<String> {
    let secp = Secp256k1::new();
    let sk = SecretKey::from_slice(secret)?;
    let keypair = Keypair::from_secret_key(&secp, &sk);
    let sig = secp.sign_schnorr_no_aux_rand(&Message::from_digest(*digest), &keypair);
    Ok(sig.to_string())
}

/// Checks a BIP-340 signature made by `pubkey_hex` over `digest`.
pub fn verify_digest(pubkey_hex: &str, digest: &[u8; 32], sig_hex: &str) -> bool {
    let secp = Secp256k1::verification_only();
    let (Ok(key), Ok(sig)) = (
        xonly(pubkey_hex),
        sig_hex.parse::<bitcoin::secp256k1::schnorr::Signature>(),
    ) else {
        return false;
    };
    secp.verify_schnorr(&sig, &Message::from_digest(*digest), &key)
        .is_ok()
}

/// x-only public key hex for a secret key.
pub fn pubkey_of(secret: &[u8; 32]) -> Result<String> {
    let secp = Secp256k1::new();
    let sk = SecretKey::from_slice(secret)?;
    Ok(Keypair::from_secret_key(&secp, &sk)
        .x_only_public_key()
        .0
        .to_string())
}

pub fn decode_hex32(hex: &str) -> Result<[u8; 32]> {
    let hex = hex.trim();
    if hex.len() != 64 {
        bail!("want 64 hex chars, got {}", hex.len());
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)
            .map_err(|_| anyhow!("invalid hex: {hex}"))?;
    }
    Ok(out)
}

pub fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
