//! Purpose:
//! Verifies a detached raw ML-DSA-87 signature over an exported in-toto
//! statement for `attest verify-statement`. This is the external-tool path,
//! separate from the DSSE attestation envelope.
//!
//! Called from:
//! - `crate::attestation::cli::run_verify_statement`.
//!
//! Key details:
//! - The signature is the encoded ML-DSA-87 signature over the exact statement
//!   bytes under the EMPTY FIPS 204 context string
//!   (`dsse::EXTERNAL_STATEMENT_CONTEXT`), so another FIPS 204 tool can produce
//!   it without knowing DSSE. DSSE attestations use a non-empty context.
//! - Both inputs are bounded: the statement with
//!   [`super::input::MAX_STATEMENT_FILE_BYTES`] (it embeds the record as base64)
//!   and the signature with [`super::input::MAX_SIGNATURE_FILE_BYTES`] (a raw
//!   ML-DSA-87 signature is 4627 bytes).
//! - `cosign`, `minisign` and `ssh-keygen` have their own signature containers;
//!   their native blobs are not accepted as this raw format.

use std::path::{Path, PathBuf};

use super::crypto::PublicKey;
use super::dsse;
use super::report;
use super::settings;
use super::{EXIT_OK, EXIT_SIGNATURE, EXIT_USAGE};

/// Verifies one detached statement signature and returns its process exit code.
pub(crate) fn run(
    statement: &str,
    signature: &str,
    trusts: &[String],
    require_keys: &[String],
    at: Option<u64>,
    json: bool,
) -> i32 {
    let environment = settings::Environment::from_process();
    let project = match settings::current_project() {
        Ok(project) => project,
        Err(error) => return fail(json, EXIT_USAGE, &error),
    };
    let (table, root) = match &project {
        Some(found) => (Some(&found.settings), Some(found.root.as_path())),
        None => (None, None),
    };
    let settings::ResolvedTrust {
        paths: trusts,
        origin: trust_origin,
    } = match settings::resolve_trust(
        trusts,
        environment.trust.as_deref(),
        table.and_then(|table| table.trust.as_ref()),
        root,
    ) {
        Ok(trust) => trust,
        Err(error) => return fail(json, EXIT_USAGE, &error),
    };
    let require_keys = match settings::resolve_required_keys(
        require_keys,
        table.and_then(|table| table.require_key.as_ref()),
        root,
    ) {
        Ok(keys) => keys,
        Err(error) => return fail(json, EXIT_USAGE, &error),
    };
    if trusts.is_empty() {
        return fail(
            json,
            EXIT_USAGE,
            &format!(
                "at least one --trust is required; {}",
                report::EMBEDDED_TRUST_HINT
            ),
        );
    }
    let statement_bytes = match super::input::read_regular_statement(Path::new(statement)) {
        Ok(bytes) => bytes,
        Err(error) => {
            return fail(
                json,
                EXIT_USAGE,
                &format!("cannot read statement '{statement}': {error}"),
            );
        }
    };
    let signature_bytes = match super::input::read_regular_signature(Path::new(signature)) {
        Ok(bytes) => bytes,
        Err(error) => {
            return fail(
                json,
                EXIT_USAGE,
                &format!("cannot read signature '{signature}': {error}"),
            );
        }
    };
    let (candidates, _trust_files) = match super::verify::load_trusted(&trusts) {
        Ok(loaded) => loaded,
        Err(error) => return fail(json, EXIT_USAGE, &error),
    };
    let candidates: Vec<super::keyring::TrustedKey> = candidates.into_values().collect();
    if candidates.is_empty() {
        return fail(
            json,
            EXIT_USAGE,
            &format!("no trusted keys were loaded; {}", report::EMBEDDED_TRUST_HINT),
        );
    }
    let at = at.unwrap_or_else(super::keyring::now_unix);
    let public = match super::verify::select_verified_statement_key(
        &candidates,
        &statement_bytes,
        &signature_bytes,
        at,
        &require_keys,
    ) {
        Ok(public) => public,
        Err(message) => return fail(json, EXIT_SIGNATURE, &message),
    };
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
        let key_id = public.key_id();
        let key_source = candidates
            .iter()
            .find(|candidate| candidate.id == key_id)
            .and_then(|candidate| candidate.paths.first());
        let summary = report::StatementSummary {
            statement,
            algorithm: public.algorithm(),
            key_id: &key_id,
            key_source: key_source.map(PathBuf::as_path),
            trust_origin: &trust_origin,
            statement_sha256: &statement_hash,
        };
        println!(
            "{}",
            report::render_statement_verified(&summary, report::stdout_symbols())
        );
    }
    EXIT_OK
}

/// Verifies exact statement bytes against one encoded ML-DSA signature under
/// the empty FIPS 204 context string external tools use.
pub(crate) fn verify_bytes(statement: &[u8], signature: &[u8], public: &PublicKey) -> bool {
    public.verify(statement, signature, dsse::EXTERNAL_STATEMENT_CONTEXT)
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
        let message = report::human_message(message);
        let hint = report::hint_for_failure(code, message);
        report::print_failure(message, &hint, &[]);
    }
    code
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins detached ML-DSA-87 statement verification and its tamper/wrong-key
    //! cases.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::super::crypto;
    use super::*;

    const STATEMENT: &[u8] = b"{\"_type\":\"https://in-toto.io/Statement/v1\"}";

    /// Returns a generated key pair and a signature over the statement.
    fn fixture() -> (crypto::PrivateKey, PublicKey) {
        let private = crypto::PrivateKey::generate();
        let public_pem = private.to_public_key_pem().expect("public pem");
        let public = crypto::parse_public_key(&public_pem).expect("public key");
        (private, public)
    }

    /// Verifies a generated signature over the exact statement bytes.
    #[test]
    fn statement_signature_verifies() {
        let (private, public) = fixture();
        let signature = private
            .sign(STATEMENT, dsse::EXTERNAL_STATEMENT_CONTEXT)
            .expect("sign statement");
        assert!(verify_bytes(STATEMENT, &signature, &public));
    }

    /// Verifies a one-byte change is rejected.
    #[test]
    fn tampered_statement_is_rejected() {
        let (private, public) = fixture();
        let signature = private
            .sign(STATEMENT, dsse::EXTERNAL_STATEMENT_CONTEXT)
            .expect("sign statement");
        let mut tampered = STATEMENT.to_vec();
        tampered[0] ^= 1;
        assert!(!verify_bytes(&tampered, &signature, &public));
    }

    /// Verifies a different key is rejected.
    #[test]
    fn wrong_statement_key_is_rejected() {
        let (private, _) = fixture();
        let (_, public) = fixture();
        let signature = private
            .sign(STATEMENT, dsse::EXTERNAL_STATEMENT_CONTEXT)
            .expect("sign statement");
        assert!(!verify_bytes(STATEMENT, &signature, &public));
    }

    /// Verifies a truncated signature is rejected without panicking.
    #[test]
    fn wrong_signature_length_is_rejected() {
        let (private, public) = fixture();
        let signature = private
            .sign(STATEMENT, dsse::EXTERNAL_STATEMENT_CONTEXT)
            .expect("sign statement");
        assert!(!verify_bytes(STATEMENT, &signature[..signature.len() - 1], &public));
    }

    /// Verifies a statement signed with the DSSE context is not accepted.
    #[test]
    fn dsse_context_statement_signature_is_rejected() {
        let (private, public) = fixture();
        let signature = private
            .sign(STATEMENT, dsse::SIGNATURE_CONTEXT)
            .expect("sign statement");
        assert!(!verify_bytes(STATEMENT, &signature, &public));
    }
}
