//! Purpose:
//! Verifies a detached raw Ed25519 signature over an exported in-toto
//! statement. This is the external-tool path, separate from the DSSE
//! attestation envelope.
//!
//! Called from:
//! - `crate::attestation::cli::run_verify_statement`.
//!
//! Key details:
//! - The signature is exactly 64 raw Ed25519 bytes over the exact statement
//!   bytes, so OpenSSL or another Ed25519 tool can produce it without knowing
//!   DSSE.
//! - `cosign`, `minisign` and `ssh-keygen` have their own signature containers;
//!   their native blobs are not accepted as this raw format.

use std::fs;
use std::path::Path;

use super::crypto::{self, PublicKey};
use super::{EXIT_OK, EXIT_SIGNATURE, EXIT_USAGE};

/// Verifies one detached statement signature and returns its process exit code.
pub(crate) fn run(statement: &str, signature: &str, key: &str, json: bool) -> i32 {
    let statement_bytes = match fs::read(statement) {
        Ok(bytes) => bytes,
        Err(error) => {
            return fail(
                json,
                EXIT_USAGE,
                &format!("cannot read statement '{statement}': {error}"),
            );
        }
    };
    let signature_bytes = match fs::read(signature) {
        Ok(bytes) => bytes,
        Err(error) => {
            return fail(
                json,
                EXIT_USAGE,
                &format!("cannot read signature '{signature}': {error}"),
            );
        }
    };
    let public = match crypto::load_public_key(Path::new(key)) {
        Ok(public) => public,
        Err(error) => return fail(json, EXIT_USAGE, &error),
    };
    if !verify_bytes(&statement_bytes, &signature_bytes, &public) {
        return fail(
            json,
            EXIT_SIGNATURE,
            "detached Ed25519 signature does not verify for this statement and key",
        );
    }
    let statement_hash = super::record::sha256_hex(&statement_bytes);
    if json {
        println!(
            "{}",
            serde_json::json!({
                "valid": true,
                "statement_sha256": statement_hash,
                "key_id": public.key_id(),
            })
        );
    } else {
        println!(
            "Verified statement '{}' (key {}, statement sha256 {})",
            statement,
            public.key_id(),
            statement_hash
        );
    }
    EXIT_OK
}

/// Verifies exact statement bytes against one raw 64-byte signature.
pub(crate) fn verify_bytes(statement: &[u8], signature: &[u8], public: &PublicKey) -> bool {
    signature.len() == 64 && public.verify(statement, signature)
}

/// Reports a detached-signature failure in human or JSON form.
fn fail(json: bool, code: i32, message: &str) -> i32 {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "valid": false,
                "code": code,
                "error": message,
            })
        );
    } else {
        eprintln!("error: {message}");
    }
    code
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins detached statement verification against the committed OpenSSL
    //! fixture and its tamper/wrong-key cases.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;

    const STATEMENT: &[u8] =
        include_bytes!("../../tests/fixtures/attestation/statement.json");
    const SIGNATURE: &[u8] =
        include_bytes!("../../tests/fixtures/attestation/statement.sig");
    const PUBLIC: &str =
        include_str!("../../tests/fixtures/attestation/ed25519-v1-a.pub.pem");
    const OTHER_PUBLIC: &str =
        include_str!("../../tests/fixtures/attestation/ed25519-v1-b.pub.pem");

    /// Verifies the OpenSSL-produced fixture signature.
    #[test]
    fn openssl_fixture_statement_verifies() {
        let public = crypto::parse_public_key(PUBLIC).expect("public key");
        assert!(verify_bytes(STATEMENT, SIGNATURE, &public));
    }

    /// Verifies a one-byte change is rejected.
    #[test]
    fn tampered_statement_is_rejected() {
        let public = crypto::parse_public_key(PUBLIC).expect("public key");
        let mut tampered = STATEMENT.to_vec();
        tampered[0] ^= 1;
        assert!(!verify_bytes(&tampered, SIGNATURE, &public));
    }

    /// Verifies a different key is rejected.
    #[test]
    fn wrong_statement_key_is_rejected() {
        let public = crypto::parse_public_key(OTHER_PUBLIC).expect("other public key");
        assert!(!verify_bytes(STATEMENT, SIGNATURE, &public));
    }

    /// Verifies a non-64-byte signature is rejected without panicking.
    #[test]
    fn wrong_signature_length_is_rejected() {
        let public = crypto::parse_public_key(PUBLIC).expect("public key");
        assert!(!verify_bytes(STATEMENT, &SIGNATURE[..63], &public));
    }
}
