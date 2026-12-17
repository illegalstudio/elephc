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
//! - `keyid` is the algorithm name plus SHA-384 of the encoded public key:
//!   `ML-DSA-87:SHA384:<hex>`.
//! - Signing is the hedged (randomized) FIPS 204 variant and always takes an
//!   explicit context string; no call site can fall back to the empty context.

use std::fs;
use std::path::Path;

use pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use ml_dsa::common::getrandom::SysRng;
use ml_dsa::{
    Generate, Keypair, MlDsa87, Signature, SignatureEncoding, SigningKey, VerifyingKey,
};
use zeroize::Zeroizing;

use super::record::sha384_hex;

/// Algorithm label used in key ids, statements and docs.
pub(crate) const ALGORITHM: &str = "ML-DSA-87";

/// Prefix of the authoritative key id: algorithm plus a SHA-384 digest.
pub(crate) const KEY_ID_PREFIX: &str = "ML-DSA-87:SHA384:";

/// Retired key-id prefix from the SHA-256 digest era.
pub(crate) const LEGACY_KEY_ID_PREFIX: &str = "ML-DSA-87:SHA256:";

/// Returns whether `name` is an algorithm this verifier can check today.
///
/// A statement may declare several algorithms so a later hybrid signature can
/// add a second primitive without a schema bump; only the algorithms listed
/// here are accepted during parsing.
pub(crate) fn is_supported_algorithm(name: &str) -> bool {
    name == ALGORITHM
}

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

    /// Signs one message under an explicit FIPS 204 context string and returns
    /// the encoded ML-DSA signature bytes.
    ///
    /// Uses the hedged (randomized) variant with fresh operating-system
    /// randomness rather than the crate's deterministic `Signer` implementation.
    pub(crate) fn sign(&self, message: &[u8], context: &[u8]) -> Result<Vec<u8>, String> {
        let mut rng = SysRng;
        self.key
            .expanded_key()
            .sign_randomized(message, context, &mut rng)
            .map(|signature| signature.to_bytes().to_vec())
            .map_err(|error| format!("cannot sign with ML-DSA-87: {error}"))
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

    /// Returns the signature algorithm this key verifies.
    ///
    /// Verification reads the algorithm from the key rather than hard-coding
    /// `crypto::ALGORITHM`, so a later key enum can report a second primitive.
    pub(crate) fn algorithm(&self) -> &'static str {
        ALGORITHM
    }

    /// Verifies one message against encoded ML-DSA signature bytes under an
    /// explicit FIPS 204 context string.
    pub(crate) fn verify(&self, message: &[u8], signature: &[u8], context: &[u8]) -> bool {
        let Ok(signature) = Signature::<MlDsa87>::try_from(signature) else {
            return false;
        };
        self.key.verify_with_context(message, context, &signature)
    }
}

/// Reads a PKCS#8 private key file into a zeroizing buffer.
pub(crate) fn read_private_key(path: &Path) -> Result<Zeroizing<String>, String> {
    super::input::read_regular_secret(path)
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
    let pem = super::input::read_regular_string(path)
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
///
/// The digest is SHA-384 over the encoded FIPS 204 verifying key, matching the
/// authoritative digest used by the rest of the v3 attestation.
pub(crate) fn key_id(key: &VerifyingKey<MlDsa87>) -> String {
    let encoded = key.encode();
    format!("{ALGORITHM}:SHA384:{}", sha384_hex(encoded.as_ref()))
}

/// Returns a clear error when `id` is a retired SHA-256 key id.
///
/// SHA-256 key ids were replaced by `ML-DSA-87:SHA384:` ids; accepting the old
/// prefix silently would make a pin that can never match look like a bad key.
pub(crate) fn legacy_key_id_error(id: &str) -> Option<String> {
    id.starts_with(LEGACY_KEY_ID_PREFIX).then(|| {
        format!(
            "key id '{id}' uses the retired '{LEGACY_KEY_ID_PREFIX}' prefix; SHA-256 key ids were replaced by SHA-384 ids ('{KEY_ID_PREFIX}')"
        )
    })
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
                    "{} private key '{}' has permissions {mode:o}, more permissive than 0600",
                    super::report::stderr_label(super::report::Status::Warning),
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
    //! Pins ML-DSA-87 generation, PEM round-trips, sign/verify, key ids,
    //! permission checks and the committed NIST ACVP FIPS 204 vectors.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;
    use ml_dsa::{EncodedVerifyingKey, Seed};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A stable test context string used by the signing tests.
    const TEST_CONTEXT: &[u8] = b"elephc-test-context";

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
        let signature = parsed_private
            .sign(message, TEST_CONTEXT)
            .expect("sign message");
        assert!(parsed_public.verify(message, &signature, TEST_CONTEXT));
        assert!(!parsed_public.verify(b"other message", &signature, TEST_CONTEXT));
    }

    /// Pins the `ML-DSA-87:SHA384:` key-id shape and its 96 hex digits.
    #[test]
    fn key_id_uses_sha384() {
        let private = PrivateKey::generate();
        let id = private.key_id();
        let hex = id
            .strip_prefix(KEY_ID_PREFIX)
            .unwrap_or_else(|| panic!("key id lacks the SHA-384 prefix: {id}"));
        assert_eq!(hex.len(), 96, "SHA-384 key ids carry 96 hex digits");
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    /// Verifies retired SHA-256 key ids produce an actionable error.
    #[test]
    fn legacy_sha256_key_id_is_reported() {
        let legacy = format!("{LEGACY_KEY_ID_PREFIX}deadbeef");
        let error = legacy_key_id_error(&legacy).expect("legacy id must be refused");
        assert!(error.contains("SHA-384"), "{error}");
        assert!(error.contains("replaced"), "{error}");
        assert!(legacy_key_id_error("ML-DSA-87:SHA384:abc").is_none());
        assert!(legacy_key_id_error("bogus").is_none());
    }

    /// Verifies the FIPS 204 context string is part of the signed message.
    #[test]
    fn signature_context_is_bound() {
        let private = PrivateKey::generate();
        let public = parse_public_key(&private.to_public_key_pem().expect("public pem"))
            .expect("parse public");
        let message = b"dsse payload";
        let empty = private.sign(message, b"").expect("empty-context signature");
        let contextual = private
            .sign(message, TEST_CONTEXT)
            .expect("contextual signature");
        assert!(public.verify(message, &empty, b""));
        assert!(!public.verify(message, &empty, TEST_CONTEXT));
        assert!(public.verify(message, &contextual, TEST_CONTEXT));
        assert!(!public.verify(message, &contextual, b""));
    }

    /// Verifies a different key cannot verify the first key's signature.
    #[test]
    fn wrong_key_does_not_verify() {
        let first = PrivateKey::generate();
        let second = PrivateKey::generate();
        let signature = first.sign(b"message", TEST_CONTEXT).expect("sign message");
        let public_pem = second.to_public_key_pem().expect("public pem");
        let public = parse_public_key(&public_pem).expect("parse public");
        assert!(!public.verify(b"message", &signature, TEST_CONTEXT));
    }

    /// Verifies malformed signatures fail without panicking.
    #[test]
    fn malformed_signature_is_rejected() {
        let private = PrivateKey::generate();
        let public_pem = private.to_public_key_pem().expect("public pem");
        let public = parse_public_key(&public_pem).expect("parse public");
        assert!(!public.verify(b"message", &[], TEST_CONTEXT));
        assert!(!public.verify(b"message", &[0u8; 17], TEST_CONTEXT));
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

    /// Decodes an ACVP hex string into its byte representation.
    fn hex_decode(text: &str) -> Vec<u8> {
        assert!(text.len() % 2 == 0, "hex string has an odd length");
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).expect("valid hex digit"))
            .collect()
    }

    /// Encodes bytes as lowercase hex for comparison with ACVP vectors.
    fn hex_encode(bytes: &[u8]) -> String {
        use std::fmt::Write as _;
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            write!(&mut out, "{byte:02x}").expect("write to a String");
        }
        out
    }

    /// Loads the committed ML-DSA-87 ACVP fixture.
    fn acvp_fixture() -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/attestation/ml_dsa_87_acvp.json");
        let text = fs::read_to_string(&path).expect("read ACVP fixture");
        serde_json::from_str(&text).expect("parse ACVP fixture")
    }

    /// Verifies the FIPS 204 `ML-DSA.KeyGen_internal` seed-to-key derivation
    /// against the committed NIST ACVP ML-DSA-87 keyGen vectors, checking both
    /// the encoded public key and the expanded private key byte for byte.
    #[test]
    fn acvp_ml_dsa_87_keygen_vectors() {
        let fixture = acvp_fixture();
        let cases = fixture["keyGen"].as_array().expect("keyGen cases");
        assert!(!cases.is_empty(), "the fixture must carry keyGen cases");
        for case in cases {
            let tc_id = case["tcId"].as_u64().expect("keyGen tcId");
            let seed_bytes = hex_decode(case["seed"].as_str().expect("keyGen seed"));
            let seed = Seed::try_from(seed_bytes.as_slice()).expect("32-byte keyGen seed");
            let signing_key = SigningKey::<MlDsa87>::from_seed(&seed);
            let encoded_public = signing_key.verifying_key().encode();
            assert!(
                hex_encode(encoded_public.as_ref())
                    .eq_ignore_ascii_case(case["pk"].as_str().expect("keyGen pk")),
                "keyGen tcId {tc_id}: derived public key does not match the ACVP vector"
            );
            #[allow(deprecated)]
            let encoded_private = signing_key.expanded_key().to_expanded();
            assert!(
                hex_encode(encoded_private.as_ref())
                    .eq_ignore_ascii_case(case["sk"].as_str().expect("keyGen sk")),
                "keyGen tcId {tc_id}: expanded private key does not match the ACVP vector"
            );
        }
    }

    /// Verifies the FIPS 204 pure/external `ML-DSA.Verify` path against the
    /// committed NIST ACVP ML-DSA-87 sigVer vectors, including positive and
    /// negative cases with empty and non-empty contexts.
    #[test]
    fn acvp_ml_dsa_87_sigver_vectors() {
        let fixture = acvp_fixture();
        let cases = fixture["sigVer"].as_array().expect("sigVer cases");
        assert!(!cases.is_empty(), "the fixture must carry sigVer cases");
        let mut saw_pass = false;
        let mut saw_fail = false;
        let mut saw_empty_context = false;
        for case in cases {
            let tc_id = case["tcId"].as_u64().expect("sigVer tcId");
            let public_bytes = hex_decode(case["pk"].as_str().expect("sigVer pk"));
            let encoded_public =
                EncodedVerifyingKey::<MlDsa87>::try_from(public_bytes.as_slice())
                    .expect("ML-DSA-87 public key length");
            let public = PublicKey {
                key: VerifyingKey::<MlDsa87>::decode(&encoded_public),
            };
            let message = hex_decode(case["message"].as_str().expect("sigVer message"));
            let signature = hex_decode(case["signature"].as_str().expect("sigVer signature"));
            let context = hex_decode(case["context"].as_str().unwrap_or(""));
            let expected = case["testPassed"].as_bool().expect("sigVer testPassed");
            saw_pass |= expected;
            saw_fail |= !expected;
            saw_empty_context |= context.is_empty();
            assert_eq!(
                public.verify(&message, &signature, &context),
                expected,
                "sigVer tcId {tc_id}: verification result does not match the ACVP vector"
            );
        }
        assert!(saw_pass, "the fixture must include a passing signature");
        assert!(saw_fail, "the fixture must include a rejected signature");
        assert!(
            saw_empty_context,
            "the fixture must include an empty-context case"
        );
    }
}
