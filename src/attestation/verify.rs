//! Purpose:
//! Verifies a DSSE attestation offline: signature, artifact subject, embedded
//! record, and optional source-tree hashes.
//!
//! Called from:
//! - `crate::attestation::cli::run_verify`.
//!
//! Key details:
//! - The artifact is never executed.
//! - `record_b64` is decoded as opaque canonical bytes; the verifier never
//!   re-canonicalizes it.
//! - Exit codes are stable: 0 valid, 1 signature/key, 2 artifact, 3 record,
//!   4 source, 5 usage/I/O.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::attest::Statement;
use super::crypto;
use super::dsse::{self, Envelope, PAYLOAD_TYPE};
use super::keyring::{self, TrustedKey};
use super::record::{self, BuildRecord};
use super::{EXIT_ARTIFACT, EXIT_OK, EXIT_RECORD, EXIT_SIGNATURE, EXIT_SOURCE, EXIT_USAGE};

/// Verifies one artifact against one attestation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    binary: &str,
    attestation: Option<&str>,
    keys: &[String],
    keyring_path: Option<&str>,
    require_keys: &[String],
    record_path: Option<&str>,
    source_root: Option<&str>,
    at: Option<u64>,
    export_in_toto: Option<&str>,
    json: bool,
) -> i32 {
    if keys.is_empty() && keyring_path.is_none() {
        return fail(
            json,
            EXIT_USAGE,
            "at least one --key or --keyring is required",
            Vec::new(),
        );
    }
    let attestation_path = attestation
        .map(PathBuf::from)
        .unwrap_or_else(|| record::attestation_path(Path::new(binary)));
    let attestation_bytes = match fs::read(&attestation_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return fail(
                json,
                EXIT_USAGE,
                &format!(
                    "cannot read attestation '{}': {error}",
                    attestation_path.display()
                ),
                Vec::new(),
            );
        }
    };
    let envelope = match Envelope::from_slice(&attestation_bytes) {
        Ok(envelope) => envelope,
        Err(error) => {
            return fail(
                json,
                EXIT_SIGNATURE,
                &format!("invalid attestation envelope: {error}"),
                Vec::new(),
            );
        }
    };
    if envelope.payload_type != PAYLOAD_TYPE {
        return fail(
            json,
            EXIT_SIGNATURE,
            &format!(
                "unexpected DSSE payload type '{}'; expected '{PAYLOAD_TYPE}'",
                envelope.payload_type
            ),
            Vec::new(),
        );
    }
    let payload = match dsse::base64_decode(&envelope.payload) {
        Ok(payload) => payload,
        Err(error) => {
            return fail(
                json,
                EXIT_SIGNATURE,
                &format!("invalid attestation payload base64: {error}"),
                Vec::new(),
            );
        }
    };
    let pae = dsse::pae(PAYLOAD_TYPE, &payload);

    let mut candidates: Vec<TrustedKey> = Vec::new();
    for key_path in keys {
        match crypto::load_public_key(Path::new(key_path)) {
            Ok(public) => {
                let id = public.key_id();
                candidates.push(TrustedKey {
                    public,
                    id,
                    not_before: None,
                    not_after: None,
                    revoked: false,
                });
            }
            Err(error) => {
                return fail(json, EXIT_USAGE, &error, Vec::new());
            }
        }
    }
    if let Some(path) = keyring_path {
        match keyring::load(Path::new(path)) {
            Ok(keys) => candidates.extend(keys),
            Err(error) => {
                return fail(json, EXIT_USAGE, &error, Vec::new());
            }
        }
    }
    if candidates.is_empty() {
        return fail(
            json,
            EXIT_USAGE,
            "no trusted keys were loaded",
            Vec::new(),
        );
    }
    let at = at.unwrap_or_else(keyring::now_unix);
    let mut verified: Option<String> = None;
    let mut policy_error: Option<String> = None;
    'keys: for candidate in &candidates {
        for signature in &envelope.signatures {
            let signature_bytes = match dsse::base64_decode(&signature.sig) {
                Ok(bytes) => bytes,
                Err(error) => {
                    return fail(
                        json,
                        EXIT_SIGNATURE,
                        &format!("invalid signature base64: {error}"),
                        Vec::new(),
                    );
                }
            };
            if candidate.public.verify(&pae, &signature_bytes) {
                match candidate.check_valid_at(at) {
                    Ok(()) => {
                        verified = Some(candidate.id.clone());
                        break 'keys;
                    }
                    Err(error) => {
                        policy_error = Some(error);
                        break;
                    }
                }
            }
        }
    }
    let Some(key_id) = verified else {
        return fail(
            json,
            EXIT_SIGNATURE,
            policy_error
                .as_deref()
                .unwrap_or("no provided public key verifies this attestation"),
            Vec::new(),
        );
    };
    if !require_keys.is_empty() && !require_keys.iter().any(|required| required == &key_id) {
        return fail(
            json,
            EXIT_SIGNATURE,
            &format!(
                "verified key {key_id} is not one of the required keys: {}",
                require_keys.join(", ")
            ),
            Vec::new(),
        );
    }

    let statement = match Statement::parse(&payload) {
        Ok(statement) => statement,
        Err(error) => {
            return fail(json, EXIT_SIGNATURE, &error, Vec::new());
        }
    };
    let artifact = match fs::read(binary) {
        Ok(bytes) => bytes,
        Err(error) => {
            return fail(
                json,
                EXIT_USAGE,
                &format!("cannot read artifact '{binary}': {error}"),
                Vec::new(),
            );
        }
    };
    let artifact_hash = record::sha256_hex(&artifact);
    if artifact_hash != statement.subject.sha256 || artifact.len() as u64 != statement.subject.size {
        return fail(
            json,
            EXIT_ARTIFACT,
            &format!(
                "artifact does not match the attested subject (expected {} bytes {}, found {} bytes {})",
                statement.subject.size,
                statement.subject.sha256,
                artifact.len(),
                artifact_hash
            ),
            Vec::new(),
        );
    }

    let record_bytes = match dsse::base64_decode(&statement.record_b64) {
        Ok(bytes) => bytes,
        Err(error) => {
            return fail(
                json,
                EXIT_RECORD,
                &format!("invalid record_b64: {error}"),
                Vec::new(),
            );
        }
    };
    let record_hash = record::sha256_hex(&record_bytes);
    if record_hash != statement.record_sha256 {
        return fail(
            json,
            EXIT_RECORD,
            "record_sha256 does not match the embedded record bytes",
            Vec::new(),
        );
    }
    let build_record = match BuildRecord::parse_canonical(&record_bytes) {
        Ok(record) => record,
        Err(error) => {
            return fail(json, EXIT_RECORD, &error, Vec::new());
        }
    };
    if !record::schema_is_supported(&build_record.schema) {
        return fail(
            json,
            EXIT_RECORD,
            "embedded record schema is unsupported",
            Vec::new(),
        );
    }
    if let Some(path) = record_path {
        match fs::read(path) {
            Ok(external) => {
                if external != record_bytes {
                    return fail(
                        json,
                        EXIT_RECORD,
                        "external --record bytes differ from the embedded record",
                        Vec::new(),
                    );
                }
            }
            Err(error) => {
                return fail(
                    json,
                    EXIT_USAGE,
                    &format!("cannot read external record '{path}': {error}"),
                    Vec::new(),
                );
            }
        }
    }

    let mut mismatches: Vec<String> = Vec::new();
    let mut sources_checked = 0usize;
    let mut config_checked = 0usize;
    if let Some(root) = source_root {
        let root = match fs::canonicalize(root) {
            Ok(root) => root,
            Err(error) => {
                return fail(
                    json,
                    EXIT_USAGE,
                    &format!("cannot canonicalize --source-root '{root}': {error}"),
                    Vec::new(),
                );
            }
        };
        if !build_record
            .sources
            .iter()
            .any(|source| source.path == build_record.entry)
        {
            return fail(
                json,
                EXIT_RECORD,
                "embedded record has no source entry matching its entry path",
                Vec::new(),
            );
        }
        for input in &build_record.sources {
            sources_checked += 1;
            if let Err(error) = verify_input(&root, input) {
                mismatches.push(error);
            }
        }
        for input in &build_record.config {
            config_checked += 1;
            if let Err(error) = verify_input(&root, input) {
                mismatches.push(error);
            }
        }
        if !mismatches.is_empty() {
            return fail(json, EXIT_SOURCE, "source inputs differ from the record", mismatches);
        }
    }

    if let Some(path) = export_in_toto {
        let in_toto = json!({
            "_type": "https://in-toto.io/Statement/v1",
            "subject": [{
                "name": &statement.subject.name,
                "digest": {"sha256": &statement.subject.sha256},
            }],
            "predicateType": "https://elephc.dev/attestation/build/v1",
            "predicate": {
                "record_b64": &statement.record_b64,
                "record_sha256": &statement.record_sha256,
                "created_at_unix": statement.created_at_unix,
                "key_id": &key_id,
            },
        });
        let bytes = match serde_json::to_vec_pretty(&in_toto) {
            Ok(bytes) => bytes,
            Err(error) => {
                return fail(
                    json,
                    EXIT_USAGE,
                    &format!("cannot serialize in-toto statement: {error}"),
                    Vec::new(),
                );
            }
        };
        if let Err(error) = crate::pipeline::write_artifact(Path::new(path), &bytes) {
            return fail(
                json,
                EXIT_USAGE,
                &format!("cannot write in-toto statement '{path}': {error}"),
                Vec::new(),
            );
        }
    }

    if json {
        println!(
            "{}",
            json!({
                "valid": true,
                "artifact_sha256": artifact_hash,
                "record_sha256": record_hash,
                "key_id": key_id,
                "sources_checked": sources_checked,
                "config_checked": config_checked,
                "mismatches": [],
            })
        );
    } else {
        println!(
            "Verified '{}' (key {}, artifact sha256 {}, record sha256 {}, sources {})",
            binary, key_id, artifact_hash, record_hash, sources_checked
        );
    }
    EXIT_OK
}

/// Re-hashes one relative source/config input under the canonical root.
fn verify_input(root: &Path, input: &record::InputFile) -> Result<(), String> {
    record::validate_relative_path(&input.path)?;
    let path = root.join(&input.path);
    let path = fs::canonicalize(&path).map_err(|error| {
        format!("input '{}' cannot be resolved: {error}", input.path)
    })?;
    if !path.starts_with(root) {
        return Err(format!(
            "input '{}' resolves outside the source root",
            input.path
        ));
    }
    let bytes = fs::read(&path).map_err(|error| {
        format!("input '{}' cannot be read: {error}", input.path)
    })?;
    let hash = record::sha256_hex(&bytes);
    if hash != input.sha256 || bytes.len() as u64 != input.size {
        return Err(format!(
            "input '{}' changed (expected {} bytes / {}, found {} bytes / {})",
            input.path,
            input.size,
            input.sha256,
            bytes.len(),
            hash
        ));
    }
    Ok(())
}

/// Reports a failure in human or JSON form and returns its stable exit code.
fn fail(json: bool, code: i32, message: &str, mismatches: Vec<String>) -> i32 {
    if json {
        println!(
            "{}",
            json!({
                "valid": false,
                "code": code,
                "error": message,
                "mismatches": mismatches,
            })
        );
    } else {
        eprintln!("error: {message}");
        for mismatch in &mismatches {
            eprintln!("  - {mismatch}");
        }
    }
    code
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the statement schema and source-path verification helpers.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;

    /// Verifies a source symlink cannot make verification read outside the root.
    #[cfg(unix)]
    #[test]
    fn source_symlink_cannot_escape_the_root() {
        use std::os::unix::fs::symlink;

        let dir = std::env::temp_dir().join(format!(
            "elephc_verify_symlink_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let root = dir.join("root");
        let outside = dir.join("outside.php");
        fs::create_dir_all(&root).expect("create root");
        fs::write(&outside, "<?php echo 1;").expect("write outside");
        symlink(&outside, root.join("linked.php")).expect("create symlink");
        let bytes = fs::read(&outside).expect("read outside");
        let input = record::InputFile {
            path: "linked.php".to_string(),
            sha256: record::sha256_hex(&bytes),
            size: bytes.len() as u64,
        };
        let error = verify_input(&root, &input).expect_err("escape must fail");
        assert!(error.contains("outside the source root"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies the statement round-trips through its canonical bytes.
    #[test]
    fn statement_round_trips() {
        let statement = Statement {
            schema: crate::attestation::attest::STATEMENT_SCHEMA.to_string(),
            subject: super::super::attest::Subject {
                name: "app".to_string(),
                sha256: "abc".to_string(),
                size: 3,
            },
            record_b64: dsse::base64_encode(b"record"),
            record_sha256: record::sha256_hex(b"record"),
            created_at_unix: 1,
        };
        let bytes = statement.canonical_bytes().expect("serialize");
        assert_eq!(Statement::parse(&bytes).expect("parse"), statement);
    }
}
