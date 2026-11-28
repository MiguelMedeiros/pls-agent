//! The contract JSON, as the pls-bjp web app writes and reads it.
//!
//! The live app uses `version: 0` and has no `state` field, unlike the PLIP-01
//! draft. This module follows the app so files and signatures work in both.

use std::collections::BTreeMap;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::{hash, keys, multisig};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pubkeys {
    pub clients: Vec<String>,
    pub arbitrators: Vec<String>,
    /// Other roles, such as `mediators`. The web schema allows any extra key.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    #[serde(rename = "fileHash")]
    pub file_hash: String,
    pub pubkeys: Pubkeys,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collateral {
    pub network: String,
    #[serde(rename = "arbitratorsQuorum")]
    pub arbitrators_quorum: u32,
    #[serde(rename = "multisigAddress")]
    pub multisig_address: String,
    pub pubkeys: Pubkeys,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Communication {
    #[serde(rename = "type")]
    pub kind: String,
    pub identifiers: Pubkeys,
}

/// The part of the contract that every party signs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
// Field order matches the web app's export (zod schema order), so a file
// written here can be byte-identical to one the web app writes.
pub struct UnsignedContract {
    pub collateral: Collateral,
    pub communication: Communication,
    pub document: Document,
    pub version: u32,
}

/// A contract file: the signed body plus signatures keyed by x-only pubkey hex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contract {
    #[serde(flatten)]
    pub body: UnsignedContract,
    #[serde(default)]
    pub signatures: BTreeMap<String, String>,
}

/// What a new contract needs.
pub struct NewContract {
    pub file_hash: String,
    pub clients: Vec<String>,
    pub arbitrators: Vec<String>,
    pub quorum: u32,
    pub network: String,
}

impl UnsignedContract {
    /// Builds the contract exactly as the web app's join page does.
    pub fn new(n: NewContract) -> Result<Self> {
        keys::decode_hex32(&n.file_hash).context("document hash")?;
        if n.clients.len() != 2 {
            bail!(
                "a contract needs exactly 2 clients, got {}",
                n.clients.len()
            );
        }
        if n.arbitrators.is_empty() {
            bail!("a contract needs at least 1 arbitrator");
        }
        let clients: Vec<String> = n
            .clients
            .iter()
            .map(|k| keys::normalize_pubkey(k))
            .collect::<Result<_>>()?;
        let arbitrators: Vec<String> = n
            .arbitrators
            .iter()
            .map(|k| keys::normalize_pubkey(k))
            .collect::<Result<_>>()?;
        let address = multisig::address(&clients, &arbitrators, n.quorum, &n.network)?;
        let pubkeys = Pubkeys {
            clients,
            arbitrators,
            extra: BTreeMap::new(),
        };
        Ok(Self {
            version: 0,
            document: Document {
                file_hash: n.file_hash.to_lowercase(),
                pubkeys: pubkeys.clone(),
            },
            collateral: Collateral {
                network: n.network,
                kind: "taproot-v0".into(),
                arbitrators_quorum: n.quorum,
                multisig_address: address,
                pubkeys: pubkeys.clone(),
            },
            communication: Communication {
                kind: "nostr".into(),
                identifiers: pubkeys,
            },
        })
    }

    /// The digest every party signs (`hashFromJSON` of the stripped contract).
    pub fn digest(&self) -> Result<[u8; 32]> {
        hash::hash_from_json(&serde_json::to_value(self)?)
    }

    /// Everyone who must sign: clients, then arbitrators.
    pub fn signers(&self) -> Vec<String> {
        let p = &self.document.pubkeys;
        p.clients
            .iter()
            .chain(p.arbitrators.iter())
            .cloned()
            .collect()
    }

    /// Signs with a secret key. Fails if that key is not a party.
    pub fn sign(&self, secret: &[u8; 32]) -> Result<(String, String)> {
        let me = keys::pubkey_of(secret)?;
        if !self.signers().contains(&me) {
            bail!("your key {me} is not a client or arbitrator in this contract");
        }
        Ok((me, keys::sign_digest(secret, &self.digest()?)?))
    }
}

/// Result of checking a contract file.
#[derive(Debug, Clone, Serialize)]
pub struct Verification {
    pub valid: bool,
    pub complete: bool,
    pub digest: String,
    pub multisig_address_ok: bool,
    pub document_hash_ok: Option<bool>,
    pub pubkeys_consistent: bool,
    pub signed: Vec<String>,
    pub missing: Vec<String>,
    pub invalid: Vec<String>,
    pub problems: Vec<String>,
}

impl Contract {
    /// The file text, as the web app's export writes it:
    /// `JSON.stringify(contract, null, 4)`, no trailing newline.
    ///
    /// Spend requests are found by the SHA-256 of this file, so every party
    /// must keep the exact same file.
    pub fn to_file_string(&self) -> Result<String> {
        use serde::Serialize as _;
        let mut buf = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
        self.serialize(&mut ser)?;
        Ok(String::from_utf8(buf)?)
    }

    pub fn from_json(text: &str) -> Result<Self> {
        let c: Contract = serde_json::from_str(text).context("not a PLS contract file")?;
        Ok(c)
    }

    /// Checks the address, the optional document, and every signature.
    pub fn verify(&self, document_hash: Option<&str>) -> Result<Verification> {
        let b = &self.body;
        let mut problems = Vec::new();

        if b.version != 0 {
            problems.push(format!(
                "version {} is not supported (the web app uses 0)",
                b.version
            ));
        }
        if b.collateral.kind != "taproot-v0" {
            problems.push(format!(
                "collateral type {} is not supported",
                b.collateral.kind
            ));
        }
        if b.document.pubkeys.clients.len() < 2 || b.document.pubkeys.arbitrators.is_empty() {
            problems.push("needs at least 2 clients and 1 arbitrator".into());
        }

        let pubkeys_consistent = b.document.pubkeys == b.collateral.pubkeys
            && b.document.pubkeys == b.communication.identifiers;
        if !pubkeys_consistent {
            problems.push("document, collateral and communication list different keys".into());
        }

        let expected = multisig::address(
            &b.collateral.pubkeys.clients,
            &b.collateral.pubkeys.arbitrators,
            b.collateral.arbitrators_quorum,
            &b.collateral.network,
        );
        let multisig_address_ok = match &expected {
            Ok(addr) => *addr == b.collateral.multisig_address,
            Err(e) => {
                problems.push(format!("cannot rebuild multisig: {e}"));
                false
            }
        };
        if expected.is_ok() && !multisig_address_ok {
            problems.push("multisig address does not match the keys and quorum".into());
        }

        let document_hash_ok = document_hash.map(|h| h.eq_ignore_ascii_case(&b.document.file_hash));
        if document_hash_ok == Some(false) {
            problems.push("the document file does not match fileHash".into());
        }

        let digest = b.digest()?;
        let (mut signed, mut missing, mut invalid) = (vec![], vec![], vec![]);
        for who in b.signers() {
            match self.signatures.get(&who) {
                Some(sig) if keys::verify_digest(&who, &digest, sig) => signed.push(who),
                Some(_) => invalid.push(who),
                None => missing.push(who),
            }
        }
        for who in self.signatures.keys() {
            if !b.signers().contains(who) {
                problems.push(format!("signature from a key that is not a party: {who}"));
            }
        }
        if !invalid.is_empty() {
            problems.push(format!("{} invalid signature(s)", invalid.len()));
        }

        let valid = problems.is_empty();
        Ok(Verification {
            valid,
            complete: valid && missing.is_empty(),
            digest: keys::encode_hex(&digest),
            multisig_address_ok,
            document_hash_ok,
            pubkeys_consistent,
            signed,
            missing,
            invalid,
            problems,
        })
    }
}
