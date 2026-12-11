//! Purpose:
//! Loads a trusted-key keyring for `elephc attest verify`: multiple SPKI public
//! keys, optional key-id pins, validity windows and revocation flags.
//!
//! Called from:
//! - `crate::attestation::verify` when a `--trust` file is detected as TOML.
//!
//! Key details:
//! - Paths are resolved relative to the keyring file, so a repository can keep
//!   `keys.toml` and its `.pub` files together.
//! - Windows are verifier policy: `not_before` is inclusive, `not_after` is
//!   exclusive, and the evaluation time is the verifier's `--at` or now.
//! - Key ids are derived from the public key, never trusted from the artifact.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use super::crypto::{self, PublicKey};

/// One trusted key and its verifier policy.
#[derive(Debug)]
pub(crate) struct TrustedKey {
    pub(crate) public: PublicKey,
    pub(crate) id: String,
    /// Every path this key was loaded from, including duplicate aliases.
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) not_before: Option<u64>,
    pub(crate) not_after: Option<u64>,
    pub(crate) revoked: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyringFile {
    #[serde(default)]
    key: Vec<KeyringEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyringEntry {
    path: String,
    id: Option<String>,
    algorithm: Option<String>,
    not_before: Option<u64>,
    not_after: Option<u64>,
    #[serde(default)]
    revoked: bool,
}

impl TrustedKey {
    /// Checks the key's verifier policy at one Unix second.
    pub(crate) fn check_valid_at(&self, at: u64) -> Result<(), String> {
        if self.revoked {
            return Err(format!("key {} is revoked", self.id));
        }
        if let Some(start) = self.not_before {
            if at < start {
                return Err(format!("key {} is not valid before {start}", self.id));
            }
        }
        if let Some(end) = self.not_after {
            if at >= end {
                return Err(format!("key {} expired at {end}", self.id));
            }
        }
        Ok(())
    }
}

/// Loads one TOML keyring file and resolves every key path beside it.
pub(crate) fn load(path: &Path) -> Result<Vec<TrustedKey>, String> {
    let text = super::input::read_regular_string(path)
        .map_err(|error| format!("cannot read keyring '{}': {error}", path.display()))?;
    let file: KeyringFile = toml::from_str(&text)
        .map_err(|error| format!("invalid keyring '{}': {error}", path.display()))?;
    if file.key.is_empty() {
        return Err(format!(
            "keyring '{}' has no [[key]] entries",
            path.display()
        ));
    }
    let base = path.parent().unwrap_or(Path::new("."));
    let mut seen = BTreeSet::new();
    let mut keys = Vec::with_capacity(file.key.len());
    for entry in file.key {
        let key_path = if Path::new(&entry.path).is_absolute() {
            PathBuf::from(&entry.path)
        } else {
            base.join(&entry.path)
        };
        let public = crypto::load_public_key(&key_path)?;
        let id = public.key_id();
        if let Some(expected) = &entry.algorithm {
            if expected != public.algorithm() {
                return Err(format!(
                    "keyring entry '{}' declares algorithm '{expected}', but this verifier expects '{}'",
                    entry.path,
                    public.algorithm()
                ));
            }
        }
        if let Some(expected) = &entry.id {
            if let Some(error) = crypto::legacy_key_id_error(expected) {
                return Err(format!("keyring entry '{}': {error}", entry.path));
            }
            if expected != &id {
                return Err(format!(
                    "keyring entry '{}' pins id {expected}, but the key is {id}",
                    entry.path
                ));
            }
        }
        if let (Some(start), Some(end)) = (entry.not_before, entry.not_after) {
            if start >= end {
                return Err(format!(
                    "keyring entry {id} has an empty validity window ({start}..{end})"
                ));
            }
        }
        if !seen.insert(id.clone()) {
            return Err(format!("keyring repeats key id {id}"));
        }
        keys.push(TrustedKey {
            public,
            id,
            paths: vec![key_path],
            not_before: entry.not_before,
            not_after: entry.not_after,
            revoked: entry.revoked,
        });
    }
    Ok(keys)
}

/// Returns the verifier's current Unix second.
pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins keyring parsing, relative paths, key-id pins, windows and revocation.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Returns a fresh ML-DSA-87 public key in SPKI PEM form.
    fn public_key() -> String {
        crypto::PrivateKey::generate()
            .to_public_key_pem()
            .expect("generate public key")
    }

    /// Returns a process-unique scratch directory.
    fn scratch(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "elephc_attestation_keyring_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Verifies a relative key path and an explicit validity window load.
    #[test]
    fn keyring_loads_relative_keys_and_windows() {
        let dir = scratch("load");
        fs::write(dir.join("release.pub"), public_key()).expect("write public key");
        fs::write(
            dir.join("keys.toml"),
            "[[key]]\npath = \"release.pub\"\nalgorithm = \"ML-DSA-87\"\nnot_before = 10\nnot_after = 20\n",
        )
        .expect("write keyring");
        let keys = load(&dir.join("keys.toml")).expect("load keyring");
        assert_eq!(keys.len(), 1);
        assert!(keys[0].id.starts_with("ML-DSA-87:SHA384:"));
        assert!(keys[0].check_valid_at(10).is_ok());
        assert!(keys[0].check_valid_at(19).is_ok());
        assert!(keys[0].check_valid_at(9).is_err());
        assert!(keys[0].check_valid_at(20).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies a revoked key is refused even inside its window.
    #[test]
    fn revoked_key_is_refused() {
        let dir = scratch("revoked");
        fs::write(dir.join("release.pub"), public_key()).expect("write public key");
        fs::write(
            dir.join("keys.toml"),
            "[[key]]\npath = \"release.pub\"\nrevoked = true\n",
        )
        .expect("write keyring");
        let keys = load(&dir.join("keys.toml")).expect("load keyring");
        assert!(keys[0].check_valid_at(now_unix()).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies a mismatched explicit key id is refused.
    #[test]
    fn wrong_key_id_is_refused() {
        let dir = scratch("wrong-id");
        fs::write(dir.join("release.pub"), public_key()).expect("write public key");
        fs::write(
            dir.join("keys.toml"),
            "[[key]]\npath = \"release.pub\"\nid = \"ML-DSA-87:SHA384:deadbeef\"\n",
        )
        .expect("write keyring");
        assert!(load(&dir.join("keys.toml")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies a retired SHA-256 key-id pin is refused with an actionable error.
    #[test]
    fn legacy_sha256_key_id_pin_is_refused() {
        let dir = scratch("legacy-id");
        fs::write(dir.join("release.pub"), public_key()).expect("write public key");
        fs::write(
            dir.join("keys.toml"),
            "[[key]]\npath = \"release.pub\"\nid = \"ML-DSA-87:SHA256:deadbeef\"\n",
        )
        .expect("write keyring");
        let error = load(&dir.join("keys.toml")).expect_err("legacy id must fail");
        assert!(error.contains("SHA-384"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies an empty keyring is refused rather than silently trusting nothing.
    #[test]
    fn empty_keyring_is_refused() {
        let dir = scratch("empty");
        fs::write(dir.join("keys.toml"), "").expect("write keyring");
        assert!(load(&dir.join("keys.toml")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies a keyring entry with another algorithm is refused.
    #[test]
    fn wrong_algorithm_is_refused() {
        let dir = scratch("wrong-algorithm");
        fs::write(dir.join("release.pub"), public_key()).expect("write public key");
        fs::write(
            dir.join("keys.toml"),
            "[[key]]\npath = \"release.pub\"\nalgorithm = \"Ed25519\"\n",
        )
        .expect("write keyring");
        let error = load(&dir.join("keys.toml")).expect_err("algorithm must fail");
        assert!(error.contains("expects 'ML-DSA-87'"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies malformed TOML and duplicate ids are reported.
    #[test]
    fn malformed_and_duplicate_keyrings_are_refused() {
        let dir = scratch("malformed");
        fs::write(dir.join("release.pub"), public_key()).expect("write public key");
        fs::write(dir.join("bad.toml"), "not toml").expect("write bad keyring");
        assert!(load(&dir.join("bad.toml")).is_err());
        fs::write(
            dir.join("duplicate.toml"),
            "[[key]]\npath = \"release.pub\"\n[[key]]\npath = \"release.pub\"\n",
        )
        .expect("write duplicate keyring");
        assert!(load(&dir.join("duplicate.toml")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
