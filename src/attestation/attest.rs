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
//! - No `signer` field exists in P0; the key id identifies the signer.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::crypto::{self, check_private_key_permissions};
use super::dsse::{self, Envelope, Signature, PAYLOAD_TYPE};
use super::record::{self, BuildRecord};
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
    pub(crate) algorithm: String,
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
        if statement.algorithm != crypto::ALGORITHM {
            return Err(format!(
                "unsupported attestation algorithm '{}'; expected '{}'",
                statement.algorithm,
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
/// failures (1).
pub(crate) fn preflight_key(key_path: &str, allow_insecure: bool) -> Result<(), (i32, String)> {
    let pem = crypto::read_private_key(Path::new(key_path))
        .map_err(|error| (EXIT_USAGE, error))?;
    crypto::parse_private_key(&pem).map_err(|error| {
        (
            EXIT_SIGNATURE,
            format!("cannot load private key '{key_path}': {error}"),
        )
    })?;
    crypto::check_private_key_permissions(Path::new(key_path), allow_insecure)
        .map(|_| ())
        .map_err(|error| (EXIT_SIGNATURE, error))
}

/// Signs one final artifact and writes `<bin>.attest.json`.
pub(crate) fn run(
    binary: &str,
    record_path: &str,
    key_path: &str,
    out: Option<&str>,
    allow_insecure_key: bool,
) -> i32 {
    let record_bytes = match fs::read(record_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("error: cannot read build record '{record_path}': {error}");
            return EXIT_USAGE;
        }
    };
    let _build_record = match BuildRecord::parse_canonical(&record_bytes) {
        Ok(record) => record,
        Err(error) => {
            eprintln!("error: {error}");
            return EXIT_RECORD;
        }
    };
    let artifact = match fs::read(binary) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("error: cannot read artifact '{binary}': {error}");
            return EXIT_USAGE;
        }
    };
    let pem = match crypto::read_private_key(Path::new(key_path)) {
        Ok(pem) => pem,
        Err(error) => {
            eprintln!("error: {error}");
            return EXIT_USAGE;
        }
    };
    let key = match crypto::parse_private_key(&pem) {
        Ok(key) => key,
        Err(error) => {
            eprintln!("error: cannot load private key '{key_path}': {error}");
            return EXIT_SIGNATURE;
        }
    };
    match check_private_key_permissions(Path::new(key_path), allow_insecure_key) {
        Ok(Some(warning)) => eprintln!("{warning}"),
        Ok(None) => {}
        Err(error) => {
            eprintln!("error: {error}");
            return EXIT_SIGNATURE;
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
        algorithm: crypto::ALGORITHM.to_string(),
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
            eprintln!("error: {error}");
            return EXIT_RECORD;
        }
    };
    let signature = key.sign(&dsse::pae(PAYLOAD_TYPE, &payload));
    let envelope = Envelope {
        payload_type: PAYLOAD_TYPE.to_string(),
        payload: dsse::base64_encode(&payload),
        signatures: vec![Signature {
            keyid: key.key_id(),
            sig: dsse::base64_encode(&signature),
        }],
    };
    let envelope_bytes = match envelope.to_pretty_bytes() {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("error: cannot serialize attestation: {error}");
            return EXIT_RECORD;
        }
    };
    let output = out
        .map(Path::new)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| record::attestation_path(Path::new(binary)));
    if record::same_destination(&output, Path::new(binary)) {
        eprintln!("error: refusing to overwrite the artifact with its attestation");
        return EXIT_USAGE;
    }
    if record::same_destination(&output, Path::new(record_path))
        || record::same_destination(&output, &record::record_path(Path::new(binary)))
    {
        eprintln!("error: refusing to overwrite the build record with the attestation");
        return EXIT_USAGE;
    }
    if record::same_destination(&output, Path::new(key_path)) {
        eprintln!("error: refusing to overwrite the signing key with the attestation");
        return EXIT_USAGE;
    }
    if let Err(error) = crate::pipeline::write_artifact(&output, &envelope_bytes) {
        eprintln!("error: cannot write '{}': {error}", output.display());
        return EXIT_USAGE;
    }
    println!(
        "Attested '{}' -> '{}' (key {}, artifact sha256 {})",
        binary,
        output.display(),
        key.key_id(),
        subject_hash
    );
    EXIT_OK
}
