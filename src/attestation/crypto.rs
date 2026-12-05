//! Purpose:
//! Ed25519 key loading, signing, verification, key ids, and private-key
//! permission checks for build attestations.
//!
//! Called from:
//! - `crate::attestation::attest` and `crate::attestation::verify`.
//!
//! Key details:
//! - `ed25519-dalek` is compiler-only; it is never linked into generated code.
//! - PKCS#8 v1 and v2 go through the library parser first. A narrow, test-gated
//!   RFC 8410 v1 seed extraction exists only for a library parser regression.
//! - `keyid` is SHA-256 of the raw 32-byte public key, lowercase, `SHA256:`.

use std::fs;
use std::path::Path;

use ed25519_dalek::pkcs8::{DecodePrivateKey, DecodePublicKey};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use zeroize::Zeroizing;

use super::dsse::base64_decode;
use super::record::sha256_hex;

/// A loaded Ed25519 signing key.
pub(crate) struct PrivateKey {
    key: SigningKey,
}

/// A loaded Ed25519 verification key.
#[derive(Clone)]
pub(crate) struct PublicKey {
    key: VerifyingKey,
}

impl PrivateKey {
    /// Returns this key's public-key id.
    pub(crate) fn key_id(&self) -> String {
        key_id(&self.key.verifying_key())
    }

    /// Signs one message and returns the 64 raw signature bytes.
    pub(crate) fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.key.sign(message).to_bytes().to_vec()
    }
}

impl PublicKey {
    /// Returns this key's public-key id.
    pub(crate) fn key_id(&self) -> String {
        key_id(&self.key)
    }

    /// Verifies one message against raw signature bytes.
    pub(crate) fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
        let Ok(bytes) = <[u8; 64]>::try_from(signature) else {
            return false;
        };
        let signature = Signature::from_bytes(&bytes);
        self.key.verify_strict(message, &signature).is_ok()
    }
}

/// Reads a PKCS#8 private key file into a zeroizing buffer.
///
/// Separated from parsing so the caller can classify an unreadable key as a
/// usage/I/O failure and a malformed key as a signature/key failure.
pub(crate) fn read_private_key(path: &Path) -> Result<Zeroizing<String>, String> {
    fs::read_to_string(path)
        .map(Zeroizing::new)
        .map_err(|error| format!("cannot read private key '{}': {error}", path.display()))
}

/// Loads a SPKI public key from a PEM file.
pub(crate) fn load_public_key(path: &Path) -> Result<PublicKey, String> {
    let pem = fs::read_to_string(path).map_err(|error| {
        format!("cannot read public key '{}': {error}", path.display())
    })?;
    parse_public_key(&pem)
        .map_err(|error| format!("cannot load public key '{}': {error}", path.display()))
}

/// Parses a PKCS#8 PEM private key, with the v1 fallback on library failure.
pub(crate) fn parse_private_key(pem: &str) -> Result<PrivateKey, String> {
    match SigningKey::from_pkcs8_pem(pem) {
        Ok(key) => Ok(PrivateKey { key }),
        Err(primary) => {
            let der = pem_der(pem, "PRIVATE KEY").ok_or_else(|| primary.to_string())?;
            let seed = v1_seed(&der).ok_or_else(|| primary.to_string())?;
            Ok(PrivateKey {
                key: SigningKey::from_bytes(&seed),
            })
        }
    }
}

/// Parses a SPKI PEM public key.
pub(crate) fn parse_public_key(pem: &str) -> Result<PublicKey, String> {
    VerifyingKey::from_public_key_pem(pem)
        .map(|key| PublicKey { key })
        .map_err(|error| error.to_string())
}

/// Returns the stable key id for a verification key.
pub(crate) fn key_id(key: &VerifyingKey) -> String {
    format!("SHA256:{}", sha256_hex(&key.to_bytes()))
}

/// Refuses a private key more permissive than `0600` unless explicitly allowed.
///
/// Returns a warning when the caller opted into an insecure mode.
pub(crate) fn check_private_key_permissions(
    path: &Path,
    allow_insecure: bool,
) -> Result<Option<String>, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let metadata = fs::metadata(path).map_err(|error| {
            format!("cannot inspect private key '{}': {error}", path.display())
        })?;
        let mode = metadata.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            if allow_insecure {
                return Ok(Some(format!(
                    "warning: private key '{}' has permissions {mode:o}, more permissive than 0600",
                    path.display()
                )));
            }
            return Err(format!(
                "private key '{}' has permissions {mode:o}; run `chmod 0600 '{}'` (or use --allow-insecure-key-permissions for a non-secret CI key)",
                path.display(),
                path.display()
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = (path, allow_insecure);
    Ok(None)
}

/// Decodes one PEM document's base64 body into DER, zeroizing the intermediate.
fn pem_der(pem: &str, label: &str) -> Option<Zeroizing<Vec<u8>>> {
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let start = pem.find(&begin)? + begin.len();
    let stop = pem[start..].find(&end)? + start;
    let body = Zeroizing::new(
        pem[start..stop]
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect::<String>(),
    );
    base64_decode(&body).ok().map(Zeroizing::new)
}

/// Extracts the seed from the fixed RFC 8410 PKCS#8 v1 Ed25519 layout.
///
/// The document is `SEQUENCE { INTEGER 0, AlgorithmIdentifier(ED25519),
/// OCTET STRING { OCTET STRING (32-byte seed) } }`; the OID is 1.3.101.112 and
/// the total DER length is 48. Anything else is not a v1 Ed25519 key.
fn v1_seed(der: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
    const PREFIX: [u8; 16] = [
        0x30, 0x2e, // SEQUENCE, 46 content bytes
        0x02, 0x01, 0x00, // INTEGER 0 (PKCS#8 v1)
        0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, // AlgorithmIdentifier, OID 1.3.101.112
        0x04, 0x22, 0x04, 0x20, // OCTET STRING(34) { OCTET STRING(32) }
    ];
    if der.len() != 48 || !der.starts_with(&PREFIX) {
        return None;
    }
    let seed: [u8; 32] = der[16..48].try_into().ok()?;
    Some(Zeroizing::new(seed))
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins Ed25519 sign/verify, PKCS#8 v1 loading, key ids, and permission checks.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The fixtures are committed test keys generated by OpenSSL 4.1.0.

    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const V1_KEY_A: &str =
        include_str!("../../tests/fixtures/attestation/ed25519-v1-a.pem");
    const V1_PUB_A: &str =
        include_str!("../../tests/fixtures/attestation/ed25519-v1-a.pub.pem");
    const V1_PUB_B: &str =
        include_str!("../../tests/fixtures/attestation/ed25519-v1-b.pub.pem");
    const V2_KEY_A: &str =
        include_str!("../../tests/fixtures/attestation/ed25519-v2-a.pem");

    /// Returns a process-unique scratch directory.
    fn scratch(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "elephc_attestation_crypto_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Verifies the committed v1 fixture signs and verifies through the public key.
    #[test]
    fn v1_fixture_signs_and_verifies() {
        let private = parse_private_key(V1_KEY_A).expect("private key");
        let public = parse_public_key(V1_PUB_A).expect("public key");
        assert_eq!(private.key_id(), public.key_id());
        let message = b"elephc attestation test";
        let signature = private.sign(message);
        assert_eq!(signature.len(), 64);
        assert!(public.verify(message, &signature));
        assert!(!public.verify(b"other message", &signature));
    }

    /// Verifies the committed v2 fixture (RFC 8410) works through the library parser.
    #[test]
    fn v2_fixture_signs_and_verifies() {
        let private = parse_private_key(V2_KEY_A).expect("v2 private key");
        let public = parse_public_key(V1_PUB_A).expect("public key");
        assert_eq!(private.key_id(), public.key_id());
        let message = b"elephc v2 attestation test";
        let signature = private.sign(message);
        assert!(public.verify(message, &signature));
    }

    /// Verifies a different key cannot verify the first key's signature.
    #[test]
    fn wrong_key_does_not_verify() {
        let private = parse_private_key(V1_KEY_A).expect("private key");
        let other = parse_public_key(V1_PUB_B).expect("other public key");
        let public = parse_public_key(V1_PUB_A).expect("public key");
        let signature = private.sign(b"message");
        assert!(!other.verify(b"message", &signature));
        assert!(public.verify(b"message", &signature));
    }

    /// Verifies the v1 fallback extracts the same seed and public key.
    #[test]
    fn v1_fallback_extracts_the_same_seed() {
        let der = pem_der(V1_KEY_A, "PRIVATE KEY").expect("der");
        let seed = v1_seed(&der).expect("v1 seed");
        let from_seed = SigningKey::from_bytes(&seed);
        let public = parse_public_key(V1_PUB_A).expect("public key");
        assert_eq!(from_seed.verifying_key().to_bytes(), public.key.to_bytes());
    }

    /// Verifies the fallback rejects a document that is not a v1 Ed25519 key.
    #[test]
    fn v1_fallback_rejects_non_v1_documents() {
        assert!(v1_seed(&[0u8; 48]).is_none());
        assert!(v1_seed(b"not a pkcs8 key").is_none());
    }

    /// Verifies key ids are lowercase SHA-256 over the raw public key.
    #[test]
    fn key_id_is_sha256_of_the_raw_public_key() {
        let public = parse_public_key(V1_PUB_A).expect("public key");
        let id = public.key_id();
        assert!(id.starts_with("SHA256:"));
        assert_eq!(id.len(), 7 + 64);
        assert_eq!(id, format!("SHA256:{}", sha256_hex(&public.key.to_bytes())));
    }

    /// Verifies 0600 keys pass, 0644 keys are refused, and the explicit override warns.
    #[test]
    fn private_key_permissions_are_enforced() {
        let dir = scratch("permissions");
        let key = dir.join("key.pem");
        fs::write(&key, V1_KEY_A).expect("write key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).expect("0600");
            assert_eq!(
                check_private_key_permissions(&key, false).expect("0600 passes"),
                None
            );
            fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).expect("0644");
            assert!(check_private_key_permissions(&key, false).is_err());
            let warning = check_private_key_permissions(&key, true).expect("override");
            assert!(warning.expect("warning").contains("0600"));
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
