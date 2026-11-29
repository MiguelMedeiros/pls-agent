//! The user's key, stored on disk.
//!
//! One secp256k1 key is the person's Nostr identity, contract signing key and
//! multisig key, as in the web app. It is derived from a BIP-39 mnemonic with
//! NIP-06, so the same words restore it in any Nostr client.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{bail, Context, Result};
use nostr_sdk::prelude::*;
use serde::{Deserialize, Serialize};

static HOME_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

#[derive(Serialize, Deserialize)]
struct Stored {
    /// Present when the key came from a mnemonic.
    #[serde(skip_serializing_if = "Option::is_none")]
    mnemonic: Option<String>,
    nsec: String,
}

pub struct Identity {
    pub keys: Keys,
    pub mnemonic: Option<String>,
}

impl Identity {
    pub fn pubkey_hex(&self) -> String {
        self.keys.public_key().to_hex()
    }

    pub fn secret_bytes(&self) -> [u8; 32] {
        self.keys.secret_key().to_secret_bytes()
    }
}

/// Sets the `--home` directory passed on the command line.
pub fn set_home(path: PathBuf) {
    let _ = HOME_OVERRIDE.set(path);
}

/// `--home`, `$PLS_HOME`, or `~/.pls`.
pub fn home() -> Result<PathBuf> {
    if let Some(dir) = HOME_OVERRIDE.get() {
        return Ok(dir.clone());
    }
    if let Ok(dir) = std::env::var("PLS_HOME") {
        if !dir.trim().is_empty() {
            return Ok(PathBuf::from(dir));
        }
    }
    Ok(dirs::home_dir().context("no home directory")?.join(".pls"))
}

/// Loads the key: `$PLS_NSEC` first, then the identity file in `home()`.
pub fn load() -> Result<Identity> {
    if let Ok(secret) = std::env::var("PLS_NSEC") {
        if !secret.trim().is_empty() {
            return from_secret(&secret);
        }
    }
    load_from(&home()?)
}

/// Loads an identity from a specific home folder.
pub fn load_from(dir: &Path) -> Result<Identity> {
    let path = dir.join("identity.json");
    let text = fs::read_to_string(&path).with_context(|| {
        format!(
            "no identity yet; run `pls keys init` or `pls keys new` ({})",
            path.display()
        )
    })?;
    let stored: Stored = serde_json::from_str(&text).context("identity file is corrupt")?;
    let keys = Keys::parse(&stored.nsec).context("identity file has an invalid key")?;
    Ok(Identity {
        keys,
        mnemonic: stored.mnemonic,
    })
}

/// Parses a mnemonic, an `nsec1...` or a 64-char hex secret.
pub fn from_secret(input: &str) -> Result<Identity> {
    let input = input.trim();
    if input.split_whitespace().count() >= 12 {
        let words = input.split_whitespace().collect::<Vec<_>>().join(" ");
        let keys = Keys::from_mnemonic(&words, None).context("invalid mnemonic")?;
        return Ok(Identity {
            keys,
            mnemonic: Some(words),
        });
    }
    let keys = Keys::parse(input).context("not a mnemonic, nsec or hex secret key")?;
    Ok(Identity {
        keys,
        mnemonic: None,
    })
}

/// A new key from a fresh 12-word mnemonic.
pub fn generate() -> Result<Identity> {
    let mnemonic = bip39::Mnemonic::generate(12)?.to_string();
    from_secret(&mnemonic)
}

/// Writes the identity file in `home()` with owner-only permissions.
pub fn save(id: &Identity, force: bool) -> Result<PathBuf> {
    save_to(&home()?, id, force)
}

/// Writes the identity file in `dir` with owner-only permissions.
pub fn save_to(dir: &Path, id: &Identity, force: bool) -> Result<PathBuf> {
    let path = dir.join("identity.json");
    if fs::symlink_metadata(&path).is_ok() && !force {
        bail!("an identity already exists at {}; pass --force to replace it (the old key is lost unless backed up)", path.display());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let stored = Stored {
        mnemonic: id.mnemonic.clone(),
        nsec: id.keys.secret_key().to_bech32()?,
    };
    let text = serde_json::to_string_pretty(&stored)?;
    write_private(&path, &text, force)?;
    Ok(path)
}

#[cfg(unix)]
fn write_private(path: &PathBuf, text: &str, force: bool) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).mode(0o600);
    if force {
        opts.create(true).truncate(true);
    } else {
        opts.create_new(true);
    }
    let mut f = opts.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!(
                "an identity already exists at {}; pass --force to replace it (the old key is lost unless backed up)",
                path.display()
            )
        } else {
            e.into()
        }
    })?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

#[cfg(not(unix))]
fn write_private(path: &PathBuf, text: &str, force: bool) -> Result<()> {
    use std::io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.write(true);
    if force {
        opts.create(true).truncate(true);
    } else {
        opts.create_new(true);
    }
    let mut f = opts.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!(
                "an identity already exists at {}; pass --force to replace it (the old key is lost unless backed up)",
                path.display()
            )
        } else {
            e.into()
        }
    })?;
    f.write_all(text.as_bytes())?;
    Ok(())
}
