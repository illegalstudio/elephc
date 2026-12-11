//! Purpose:
//! Builds the DSSE statement for one final artifact, signs it with an
//! ML-DSA-87 private key, and writes the attestation sidecar.
//!
//! Called from:
//! - `crate::attestation::cli::run_attest`.
//!
//! Key details:
//! - The artifact hash is computed on the bytes present at attestation time,
//!   after strip/codesign.
//! - The record is embedded as exact canonical bytes in `record_b64`; it is
//!   never re-serialized into the statement.
//! - The record path must be a regular file and is read without following a
//!   final-component symbolic link.
//! - A record is refused above [`super::input::MAX_INPUT_FILE_BYTES`], and the
//!   serialized envelope is refused above
//!   [`super::input::MAX_ATTESTATION_FILE_BYTES`], so elephc always writes an
//!   attestation it can read back — including from `build --sign`.
//! - No `signer` field exists in P0; the key id identifies the signer.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::crypto::{self, check_private_key_permissions};
use super::dsse::{self, Envelope, Signature, PAYLOAD_TYPE};
use super::record::{self, BuildRecord};
use super::report;
use super::settings::SigningKeySource;
use super::{EXIT_OK, EXIT_RECORD, EXIT_SIGNATURE, EXIT_USAGE};

/// The attestation statement schema.
pub(crate) const STATEMENT_SCHEMA: &str = "elephc.attestation/v3";

/// The artifact the attestation is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Subject {
    pub(crate) name: String,
    pub(crate) sha256: String,
    pub(crate) sha384: String,
    pub(crate) size: u64,
}

/// The signed payload inside the DSSE envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Statement {
    pub(crate) schema: String,
    pub(crate) algorithms: Vec<String>,
    pub(crate) subject: Subject,
    pub(crate) record_b64: String,
    pub(crate) record_sha256: String,
    pub(crate) record_sha384: String,
    pub(crate) created_at_unix: u64,
}

impl Statement {
    /// Serializes the statement to its canonical compact bytes.
    pub(crate) fn canonical_bytes(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(self)
            .map_err(|error| format!("cannot serialize attestation statement: {error}"))
    }

    /// Parses a statement from its exact payload bytes.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let statement: Self = serde_json::from_slice(bytes)
            .map_err(|error| format!("invalid attestation statement JSON: {error}"))?;
        if statement.schema != STATEMENT_SCHEMA {
            return Err(format!(
                "unsupported attestation schema '{}'; expected '{STATEMENT_SCHEMA}'",
                statement.schema
            ));
        }
        if statement.algorithms.is_empty() {
            return Err("attestation statement declares no signature algorithms".to_string());
        }
        if statement
            .algorithms
            .windows(2)
            .any(|pair| pair[0] > pair[1])
        {
            return Err(format!(
                "attestation algorithms must be sorted: {}",
                statement.algorithms.join(", ")
            ));
        }
        if statement
            .algorithms
            .windows(2)
            .any(|pair| pair[0] == pair[1])
        {
            return Err(format!(
                "attestation algorithms must not repeat: {}",
                statement.algorithms.join(", ")
            ));
        }
        if let Some(unsupported) = statement
            .algorithms
            .iter()
            .find(|algorithm| !crypto::is_supported_algorithm(algorithm))
        {
            return Err(format!(
                "unsupported attestation algorithm '{unsupported}'; supported: '{}'",
                crypto::ALGORITHM
            ));
        }
        Ok(statement)
    }
}

/// Validates a signing key before an expensive build starts.
///
/// Returns the same exit-code classification as `attest`: unreadable keys are
/// usage/I/O (5), while malformed or over-permissive keys are signature/key
/// failures (1). An inline PEM has no file to inspect, so it skips the permission
/// check.
pub(crate) fn preflight_key(
    key: &SigningKeySource,
    allow_insecure: bool,
) -> Result<(), (i32, String)> {
    let pem = key.read_pem().map_err(|error| (EXIT_USAGE, error))?;
    crypto::parse_private_key(&pem).map_err(|error| {
        (
            EXIT_SIGNATURE,
            format!("cannot load private key {}: {error}", key.label()),
        )
    })?;
    match key.path() {
        Some(path) => check_private_key_permissions(path, allow_insecure)
            .map(|_| ())
            .map_err(|error| (EXIT_SIGNATURE, error)),
        None => Ok(()),
    }
}

/// Refuses to replace an existing attestation destination that is not an elephc
/// DSSE attestation envelope.
///
/// Re-signing over a previous elephc attestation is the normal case and stays
/// allowed. Any other existing file — a public key, a source file, a record, a
/// directory or a symlink — is refused instead of being destroyed by
/// `--attestation`. The destination is read through the bounded attestation path, so an
/// unrelated oversized file is refused instead of loaded.
pub(crate) fn ensure_replaceable_output(path: &Path) -> Result<(), String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "cannot inspect the attestation destination '{}': {error}",
                path.display()
            ))
        }
    };
    if !metadata.file_type().is_file() {
        return Err(format!(
            "refusing to replace '{}': the attestation destination is not a regular file",
            path.display()
        ));
    }
    let bytes = super::input::read_regular_attestation(path).map_err(|error| {
        format!(
            "cannot read the existing attestation '{}': {error}",
            path.display()
        )
    })?;
    let replaceable = Envelope::from_slice(&bytes)
        .is_ok_and(|envelope| envelope.payload_type == PAYLOAD_TYPE);
    if replaceable {
        return Ok(());
    }
    Err(format!(
        "refusing to replace '{}': it is not an elephc DSSE attestation; choose a different --attestation path",
        path.display()
    ))
}

/// Reads the build record only when it is a regular file, never through a symbolic link.
///
/// `fs::read` follows a symlink at the record path, so a link planted beside a fresh
/// binary would let `attest sign` pair it with an older build's record. The destination is
/// inspected with `symlink_metadata` first, and the bytes are then read through the shared
/// bounded input path, which re-checks the opened handle and refuses a record larger than
/// `input::MAX_INPUT_FILE_BYTES` instead of loading an arbitrary file into memory.
fn read_record_bytes(path: &str) -> Result<Vec<u8>, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot read build record '{path}': {error}"))?;
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "refusing to sign through '{path}': the build record is a symbolic link; \
             regenerate it with `elephc build --emit-record`"
        ));
    }
    if !metadata.file_type().is_file() {
        return Err(format!(
            "refusing to sign '{path}': the build record is not a regular file; \
             regenerate it with `elephc build --emit-record`"
        ));
    }
    super::input::read_regular_no_follow_limited(Path::new(path))
        .map_err(|error| format!("cannot read build record '{path}': {error}"))
}

/// Refuses a build record whose bytes exceed [`super::input::MAX_INPUT_FILE_BYTES`].
///
/// The shared record read already refuses an oversize file from disk, but the bound belongs
/// to the signing boundary too: the statement embeds the record as base64, so an oversize
/// record would produce an envelope that elephc itself refuses to read. The diagnostic names
/// the path and the cap, like every other bounded attestation input.
fn ensure_record_fits(path: &str, len: u64) -> Result<(), String> {
    if len <= super::input::MAX_INPUT_FILE_BYTES {
        return Ok(());
    }
    Err(format!(
        "cannot sign '{path}': the build record is {len} bytes, larger than the \
         {}-byte limit for an attestation input; regenerate it with \
         `elephc build --emit-record`",
        super::input::MAX_INPUT_FILE_BYTES
    ))
}

/// Refuses to write an attestation envelope larger than
/// [`super::input::MAX_ATTESTATION_FILE_BYTES`].
///
/// The cap is derived from the record cap so this can only fire for a corrupted or
/// hand-built statement; it still guards the write so elephc never emits a sidecar it would
/// refuse to verify.
fn ensure_envelope_fits(path: &Path, len: u64) -> Result<(), String> {
    if len <= super::input::MAX_ATTESTATION_FILE_BYTES {
        return Ok(());
    }
    Err(format!(
        "cannot write '{}': the attestation envelope is {len} bytes, larger than the \
         {}-byte limit for an attestation sidecar; regenerate the record with \
         `elephc build --emit-record`",
        path.display(),
        super::input::MAX_ATTESTATION_FILE_BYTES
    ))
}

/// Signs one final artifact and writes `<bin>.attest.json`.
pub(crate) fn run(
    binary: &str,
    record_path: &str,
    key: &SigningKeySource,
    out: Option<&str>,
    allow_insecure_key: bool,
) -> i32 {
    let record_bytes = match read_record_bytes(record_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            report::print_failure(&error, report::RECORD_MISMATCH_HINT, &[]);
            return EXIT_USAGE;
        }
    };
    if let Err(error) = ensure_record_fits(record_path, record_bytes.len() as u64) {
        report::print_failure(&error, report::RECORD_MISMATCH_HINT, &[]);
        return EXIT_USAGE;
    }
    let _build_record = match BuildRecord::parse_canonical(&record_bytes) {
        Ok(record) => record,
        Err(error) => {
            report::print_failure(&error, report::RECORD_MISMATCH_HINT, &[]);
            return EXIT_RECORD;
        }
    };
    let artifact = match super::input::read_regular(Path::new(binary)) {
        Ok(bytes) => bytes,
        Err(error) => {
            let message = format!("cannot read artifact '{binary}': {error}");
            report::print_failure(&message, report::MISSING_ARTIFACT_HINT, &[]);
            return EXIT_USAGE;
        }
    };
    let pem = match key.read_pem() {
        Ok(pem) => pem,
        Err(error) => {
            let hint = report::hint_for_key_failure(EXIT_USAGE, &error, key.path());
            report::print_failure(&error, &hint, &[]);
            return EXIT_USAGE;
        }
    };
    let signing_key = match crypto::parse_private_key(&pem) {
        Ok(key) => key,
        Err(error) => {
            let message = format!("cannot load private key {}: {error}", key.label());
            let hint = report::hint_for_key_failure(EXIT_SIGNATURE, &message, key.path());
            report::print_failure(&message, &hint, &[]);
            return EXIT_SIGNATURE;
        }
    };
    if let Some(path) = key.path() {
        match check_private_key_permissions(path, allow_insecure_key) {
            Ok(Some(warning)) => eprintln!("{warning}"),
            Ok(None) => {}
            Err(error) => {
                let hint = report::hint_for_key_failure(EXIT_SIGNATURE, &error, Some(path));
                report::print_failure(&error, &hint, &[]);
                return EXIT_SIGNATURE;
            }
        }
    }

    let name = Path::new(binary)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("artifact")
        .to_string();
    let subject_hash = record::sha256_hex(&artifact);
    let subject_hash384 = record::sha384_hex(&artifact);
    let record_hash = record::sha256_hex(&record_bytes);
    let record_hash384 = record::sha384_hex(&record_bytes);
    let statement = Statement {
        schema: STATEMENT_SCHEMA.to_string(),
        algorithms: vec![crypto::ALGORITHM.to_string()],
        subject: Subject {
            name,
            sha256: subject_hash.clone(),
            sha384: subject_hash384,
            size: artifact.len() as u64,
        },
        record_b64: dsse::base64_encode(&record_bytes),
        record_sha256: record_hash,
        record_sha384: record_hash384,
        created_at_unix: record::created_at_unix(),
    };
    let payload = match statement.canonical_bytes() {
        Ok(payload) => payload,
        Err(error) => {
            report::print_failure(&error, report::RECORD_MISMATCH_HINT, &[]);
            return EXIT_RECORD;
        }
    };
    let signature = match signing_key.sign(
        &dsse::pae(PAYLOAD_TYPE, &payload),
        dsse::SIGNATURE_CONTEXT,
    ) {
        Ok(signature) => signature,
        Err(error) => {
            report::print_failure(
                &error,
                "regenerate the key pair with `elephc attest keygen` and sign again",
                &[],
            );
            return EXIT_SIGNATURE;
        }
    };
    let envelope = Envelope {
        payload_type: PAYLOAD_TYPE.to_string(),
        payload: dsse::base64_encode(&payload),
        signatures: vec![Signature {
            keyid: signing_key.key_id(),
            sig: dsse::base64_encode(&signature),
        }],
    };
    let envelope_bytes = match envelope.to_pretty_bytes() {
        Ok(bytes) => bytes,
        Err(error) => {
            let message = format!("cannot serialize attestation: {error}");
            report::print_failure(&message, report::RECORD_MISMATCH_HINT, &[]);
            return EXIT_RECORD;
        }
    };
    let output = out
        .map(Path::new)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| record::attestation_path(Path::new(binary)));
    if let Err(error) = ensure_envelope_fits(&output, envelope_bytes.len() as u64) {
        report::print_failure(&error, "choose a smaller build record and sign again", &[]);
        return EXIT_USAGE;
    }
    if record::same_destination(&output, Path::new(binary)) {
        report::print_failure(
            "refusing to overwrite the artifact with its attestation",
            "choose a different --attestation path",
            &[],
        );
        return EXIT_USAGE;
    }
    if record::same_destination(&output, Path::new(record_path))
        || record::same_destination(&output, &record::record_path(Path::new(binary)))
    {
        report::print_failure(
            "refusing to overwrite the build record with the attestation",
            "choose a different --attestation path",
            &[],
        );
        return EXIT_USAGE;
    }
    if let Some(key_path) = key.path() {
        if record::same_destination(&output, key_path) {
            report::print_failure(
                "refusing to overwrite the signing key with the attestation",
                "choose a different --attestation path",
                &[],
            );
            return EXIT_USAGE;
        }
    }
    if let Err(error) = ensure_replaceable_output(&output) {
        report::print_failure(&error, "choose a different --attestation path", &[]);
        return EXIT_USAGE;
    }
    if let Err(error) = crate::pipeline::write_artifact(&output, &envelope_bytes) {
        let message = format!("cannot write '{}': {error}", output.display());
        report::print_failure(
            &message,
            "choose a writable --attestation path and re-run",
            &[],
        );
        return EXIT_USAGE;
    }
    let attestation = output.to_string_lossy();
    let key_id = signing_key.key_id();
    let summary = report::SignedSummary {
        binary,
        attestation: &attestation,
        key_id: &key_id,
        artifact_sha384: &statement.subject.sha384,
        artifact_size: artifact.len() as u64,
    };
    println!("{}", report::render_signed(&summary, report::stdout_symbols()));
    EXIT_OK
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the bounded reads of the build record and an existing attestation destination.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Oversize fixtures are sparse files (`File::set_len`), never real gigabyte writes.
    //! - The sign-side guards are exercised by length, so no maximum record is materialized.

    use super::*;
    use std::path::PathBuf;

    /// Returns a process-unique scratch directory for one bounded-read test.
    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "elephc_attestation_attest_{}_{}",
            label,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch directory");
        dir
    }

    /// Writes a sparse file one byte past the shared metadata cap.
    fn oversized_file(path: &Path) {
        let file = fs::File::create(path).expect("create the sparse fixture");
        file.set_len(crate::attestation::input::MAX_INPUT_FILE_BYTES + 1)
            .expect("extend the sparse fixture");
    }

    /// A record past the cap is refused with the path and the cap in the message.
    #[test]
    fn an_oversized_record_is_refused() {
        let dir = scratch("oversized-record");
        let path = dir.join("main.build.json");
        oversized_file(&path);
        let error = read_record_bytes(
            path.to_str().expect("the scratch path must be valid UTF-8"),
        )
        .expect_err("an oversized record must be refused");
        assert!(error.contains("larger than"), "{error}");
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(
            error.contains(&crate::attestation::input::MAX_INPUT_FILE_BYTES.to_string()),
            "{error}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// An existing attestation destination past the cap is refused, not loaded.
    #[test]
    fn an_oversized_attestation_destination_is_refused() {
        let dir = scratch("oversized-destination");
        let path = dir.join("main.attest.json");
        let file = fs::File::create(&path).expect("create the sparse fixture");
        file.set_len(crate::attestation::input::MAX_ATTESTATION_FILE_BYTES + 1)
            .expect("extend the sparse fixture");
        drop(file);
        let error = ensure_replaceable_output(&path)
            .expect_err("an oversized existing destination must be refused");
        assert!(error.contains("cannot read the existing attestation"), "{error}");
        assert!(error.contains(&path.display().to_string()), "{error}");
        assert!(
            error.contains(&crate::attestation::input::MAX_ATTESTATION_FILE_BYTES.to_string()),
            "{error}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A record exactly at the metadata cap passes the signing bound.
    #[test]
    fn a_record_at_the_metadata_cap_fits_the_signing_bound() {
        assert!(
            ensure_record_fits(
                "main.build.json",
                crate::attestation::input::MAX_INPUT_FILE_BYTES
            )
            .is_ok(),
            "a record at the cap must still be signable"
        );
    }

    /// A record one byte past the cap is refused with the path and the cap.
    #[test]
    fn an_oversized_record_length_is_refused_by_the_signing_bound() {
        let cap = crate::attestation::input::MAX_INPUT_FILE_BYTES;
        let error = ensure_record_fits("main.build.json", cap + 1)
            .expect_err("a record past the cap must be refused");
        assert!(error.contains("main.build.json"), "{error}");
        assert!(error.contains(&cap.to_string()), "{error}");
        assert!(error.contains("larger than"), "{error}");
        assert!(error.contains("--emit-record"), "{error}");
    }

    /// An envelope at the sidecar cap is written; one byte past names the path and the cap.
    #[test]
    fn the_envelope_write_bound_names_the_path_and_the_cap() {
        let cap = crate::attestation::input::MAX_ATTESTATION_FILE_BYTES;
        assert!(
            ensure_envelope_fits(Path::new("main.attest.json"), cap).is_ok(),
            "an envelope at the cap must still be writable"
        );
        let error = ensure_envelope_fits(Path::new("main.attest.json"), cap + 1)
            .expect_err("an envelope past the cap must be refused");
        assert!(error.contains("main.attest.json"), "{error}");
        assert!(error.contains(&cap.to_string()), "{error}");
        assert!(error.contains("larger than"), "{error}");
    }
}
