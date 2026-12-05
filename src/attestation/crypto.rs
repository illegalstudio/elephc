//! Purpose:
//! ML-DSA-87 (FIPS 204) key loading, generation, signing, verification, key ids,
//! and private-key permission checks for build attestations.
//!
//! Called from:
//! - `crate::attestation::{attest, keygen, verify, external}`.
//!
//! Key details:
//! - `ml-dsa` is compiler-only; it is never linked into generated code.
//! - Keys are PKCS#8 private PEM and SPKI public PEM, as emitted by `keygen`.
//! - `keyid` is the algorithm name plus SHA-256 of the encoded public key:
//!   `ML-DSA-87:SHA256:<hex>`.

use std::fs;
use std::path::Path;

use pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use ml_dsa::{
    Generate, Keypair, MlDsa87, Signature, SignatureEncoding, Signer, SigningKey, Verifier,
    VerifyingKey,
};
use zeroize::Zeroizing;

use super::record::sha256_hex;

/// Algorithm label used in key ids, statements and docs.
pub(crate) const ALGORITHM: &str = "ML-DSA-87";

/// A loaded ML-DSA-87 signing key.
pub(crate) struct PrivateKey {
    key: SigningKey<MlDsa87>,
}

/// A loaded ML-DSA-87 verification key.
#[derive(Clone, Debug)]
pub(crate) struct PublicKey {
    key: VerifyingKey<MlDsa87>,
}

impl PrivateKey {
    /// Generates a fresh key pair using the operating system CSPRNG.
    pub(crate) fn generate() -> Self {
        Self {
            key: SigningKey::<MlDsa87>::generate(),
        }
    }

    /// Returns this key's public-key id.
    pub(crate) fn key_id(&self) -> String {
        key_id(&self.key.verifying_key())
    }

    /// Signs one message and returns the encoded ML-DSA signature bytes.
    pub(crate) fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.key.sign(message).to_bytes().to_vec()
    }

    /// Encodes the private key as PKCS#8 PEM.
    pub(crate) fn to_pkcs8_pem(&self) -> Result<Zeroizing<String>, String> {
        self.key
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(|error| format!("cannot encode the private key: {error}"))
    }

    /// Encodes the public key as SPKI PEM.
    pub(crate) fn to_public_key_pem(&self) -> Result<String, String> {
        self.key
            .verifying_key()
            .to_public_key_pem(LineEnding::LF)
            .map_err(|error| format!("cannot encode the public key: {error}"))
    }
}

impl PublicKey {
    /// Returns this key's public-key id.
    pub(crate) fn key_id(&self) -> String {
        key_id(&self.key)
    }

    /// Verifies one message against encoded ML-DSA signature bytes.
    pub(crate) fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
        let Ok(signature) = Signature::<MlDsa87>::try_from(signature) else {
            return false;
        };
        self.key.verify(message, &signature).is_ok()
    }
}

/// Reads a PKCS#8 private key file into a zeroizing buffer.
pub(crate) fn read_private_key(path: &Path) -> Result<Zeroizing<String>, String> {
    fs::read_to_string(path)
        .map(Zeroizing::new)
        .map_err(|error| format!("cannot read private key '{}': {error}", path.display()))
}

/// Parses a PKCS#8 PEM ML-DSA-87 private key.
pub(crate) fn parse_private_key(pem: &str) -> Result<PrivateKey, String> {
    SigningKey::<MlDsa87>::from_pkcs8_pem(pem)
        .map(|key| PrivateKey { key })
        .map_err(|error| error.to_string())
}

/// Loads a SPKI public key from a PEM file.
pub(crate) fn load_public_key(path: &Path) -> Result<PublicKey, String> {
    let pem = fs::read_to_string(path)
        .map_err(|error| format!("cannot read public key '{}': {error}", path.display()))?;
    parse_public_key(&pem)
        .map_err(|error| format!("cannot load public key '{}': {error}", path.display()))
}

/// Parses a SPKI PEM ML-DSA-87 public key.
pub(crate) fn parse_public_key(pem: &str) -> Result<PublicKey, String> {
    VerifyingKey::<MlDsa87>::from_public_key_pem(pem)
        .map(|key| PublicKey { key })
        .map_err(|error| error.to_string())
}

/// Returns the stable key id for a verification key.
pub(crate) fn key_id(key: &VerifyingKey<MlDsa87>) -> String {
    let encoded = key.encode();
    format!("{ALGORITHM}:SHA256:{}", sha256_hex(encoded.as_ref()))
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

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins ML-DSA-87 generation, PEM round-trips, sign/verify, key ids and
    //! permission checks.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    /// Verifies a generated pair signs and verifies through its PEM forms.
    #[test]
    fn generated_pair_signs_and_verifies_through_pem() {
        let private = PrivateKey::generate();
        let public_pem = private.to_public_key_pem().expect("public pem");
        let private_pem = private.to_pkcs8_pem().expect("private pem");
        let parsed_private = parse_private_key(&private_pem).expect("parse private");
        let parsed_public = parse_public_key(&public_pem).expect("parse public");
        assert_eq!(parsed_private.key_id(), parsed_public.key_id());
        let message = b"elephc ML-DSA attestation test";
        let signature = parsed_private.sign(message);
        assert!(parsed_public.verify(message, &signature));
        assert!(!parsed_public.verify(b"other message", &signature));
    }

    /// Verifies a different key cannot verify the first key's signature.
    #[test]
    fn wrong_key_does_not_verify() {
        let first = PrivateKey::generate();
        let second = PrivateKey::generate();
        let signature = first.sign(b"message");
        let public_pem = second.to_public_key_pem().expect("public pem");
        let public = parse_public_key(&public_pem).expect("parse public");
        assert!(!public.verify(b"message", &signature));
    }

    /// Verifies malformed signatures fail without panicking.
    #[test]
    fn malformed_signature_is_rejected() {
        let private = PrivateKey::generate();
        let public_pem = private.to_public_key_pem().expect("public pem");
        let public = parse_public_key(&public_pem).expect("parse public");
        assert!(!public.verify(b"message", &[]));
        assert!(!public.verify(b"message", &[0u8; 17]));
    }

    /// Verifies malformed PEM is rejected.
    #[test]
    fn malformed_pem_is_rejected() {
        assert!(parse_private_key("not a private key").is_err());
        assert!(parse_public_key("not a public key").is_err());
    }

    /// Verifies a private key more permissive than 0600 is refused.
    #[test]
    fn permission_check_rejects_group_access() {
        let dir = scratch("permissions");
        let key = dir.join("build.key");
        fs::write(&key, "secret").expect("write key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&key, fs::Permissions::from_mode(0o644))
                .expect("chmod key");
        }
        assert!(check_private_key_permissions(&key, false).is_err());
        assert!(check_private_key_permissions(&key, true).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }
}
