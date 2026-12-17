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
//! - An `--in-toto` destination is preflighted before any verification work: a
//!   symlink, non-regular file, protected input or non-export existing file is
//!   refused, and the write stays after success. The preflight's verdict is bound
//!   to the write: an absent destination is created no-clobber, and an existing
//!   previous export must still be the same regular file right before the rename.
//! - The signing key is resolved only for an `--in-toto` export, so a plain
//!   verify never reads the signing-key configuration.
//! - Exit codes are stable: 0 valid, 1 signature/key, 2 artifact, 3 record,
//!   4 source, 5 usage/I/O.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::attest::Statement;
use super::crypto;
use super::dsse::{self, Envelope, PAYLOAD_TYPE};
use super::keyring::{self, TrustedKey};
use super::record::{self, BuildRecord};
use super::report;
use super::settings;
use super::{EXIT_ARTIFACT, EXIT_OK, EXIT_RECORD, EXIT_SIGNATURE, EXIT_SOURCE, EXIT_USAGE};

/// The in-toto Statement v1 `_type` this command writes.
const IN_TOTO_STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";

/// The elephc build predicate type carried by every exported statement.
const IN_TOTO_PREDICATE_TYPE: &str = "https://elephc.dev/attestation/build/v3";

/// Reported when no trusted, policy-valid key verifies a detached statement signature.
///
/// The message names the statement and the trust/policy requirement without naming the DSSE
/// envelope, so a `verify-statement` failure never reads like an `attest verify` failure.
pub(crate) const STATEMENT_SIGNATURE_MISMATCH: &str =
    "the detached signature does not verify this statement under any trusted, policy-valid key";

/// Verifies one artifact against one attestation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    binary: &str,
    attestation: Option<&str>,
    trust_paths: &[String],
    require_keys: &[String],
    require_algorithms: &[String],
    record_path: Option<&str>,
    sources: Option<&str>,
    at: Option<u64>,
    in_toto: Option<&str>,
    json: bool,
) -> i32 {
    let environment = settings::Environment::from_process();
    let project = match settings::current_project() {
        Ok(project) => project,
        Err(error) => return fail(json, EXIT_USAGE, &error, Vec::new()),
    };
    let (table, root) = match &project {
        Some(found) => (Some(&found.settings), Some(found.root.as_path())),
        None => (None, None),
    };
    let settings::ResolvedTrust {
        paths: trust_paths,
        origin: trust_origin,
    } = match settings::resolve_trust(
        trust_paths,
        environment.trust.as_deref(),
        table.and_then(|table| table.trust.as_ref()),
        root,
    ) {
        Ok(trust) => trust,
        Err(error) => return fail(json, EXIT_USAGE, &error, Vec::new()),
    };
    let require_keys = match settings::resolve_required_keys(
        require_keys,
        table.and_then(|table| table.require_key.as_ref()),
        root,
    ) {
        Ok(keys) => keys,
        Err(error) => return fail(json, EXIT_USAGE, &error, Vec::new()),
    };
    let require_algorithms = settings::resolve_required_algorithms(
        require_algorithms,
        table
            .and_then(|table| table.require_algorithm.as_deref()),
    );
    if trust_paths.is_empty() {
        return fail(
            json,
            EXIT_USAGE,
            &format!(
                "at least one --trust is required; {}",
                report::EMBEDDED_TRUST_HINT
            ),
            Vec::new(),
        );
    }
    let attestation_path = attestation
        .map(PathBuf::from)
        .unwrap_or_else(|| record::attestation_path(Path::new(binary)));
    let attestation_bytes = match super::input::read_regular_attestation(&attestation_path) {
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
    if let Some(message) = envelope
        .signatures
        .first()
        .and_then(|first| crypto::legacy_key_id_error(&first.keyid))
        .filter(|_| {
            envelope
                .signatures
                .iter()
                .all(|signature| crypto::legacy_key_id_error(&signature.keyid).is_some())
        })
    {
        return fail(json, EXIT_SIGNATURE, &message, Vec::new());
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

    let (candidates, trust_files) = match load_trusted(&trust_paths) {
        Ok(loaded) => loaded,
        Err(error) => {
            return fail(json, EXIT_USAGE, &error, Vec::new());
        }
    };
    let candidates: Vec<TrustedKey> = candidates.into_values().collect();
    if candidates.is_empty() {
        return fail(
            json,
            EXIT_USAGE,
            &format!("no trusted keys were loaded; {}", report::EMBEDDED_TRUST_HINT),
            Vec::new(),
        );
    }
    // The in-toto destination is validated before any signature, artifact, record or
    // source is verified: a checked source, a trust file or the signing key must never be
    // destroyed after a successful check. Only the write itself stays after verification.
    // The returned token is what the write may touch; resolving the destination again by
    // name would approve a file that was never inspected here.
    let export_destination = match in_toto {
        Some(destination) => {
            let destination = Path::new(destination);
            // Only an export preflight names the signing key as a protected input, so the
            // key is resolved here and nowhere else: a plain verify must not read the
            // signing-key configuration or warn about an in-project key it will never use.
            let signing_key = settings::resolve_signing_key(
                None,
                environment.signing_key.as_ref().map(|value| value.as_str()),
                table.and_then(|table| table.key.as_deref()),
                root,
            )
            .ok()
            .flatten();
            let checked = match preflight_export_destination(&ExportPreflight {
                path: destination,
                binary: Path::new(binary),
                attestation: &attestation_path,
                external_record: record_path,
                trust_files: &trust_files,
                trusted_keys: &candidates,
                signing_key: signing_key.as_ref().and_then(settings::SigningKeySource::path),
            }) {
                Ok(checked) => checked,
                Err(error) => return fail(json, EXIT_USAGE, &error, Vec::new()),
            };
            if let Some(root) = sources {
                if let Some(embedded) = embedded_record_for_preflight(&payload) {
                    if let Err(error) =
                        refuse_recorded_input_destination(destination, root, &embedded)
                    {
                        return fail(json, EXIT_USAGE, &error, Vec::new());
                    }
                }
            }
            Some(checked)
        }
        None => None,
    };
    let at = at.unwrap_or_else(keyring::now_unix);
    let verified = collect_verified_signers(&candidates, &envelope, &pae, at);
    let key_id = match select_verified_key(&verified, &require_keys) {
        Ok(key_id) => key_id,
        Err(message) => return fail(json, EXIT_SIGNATURE, &message, Vec::new()),
    };
    let key_source = candidates
        .iter()
        .find(|candidate| candidate.id == key_id)
        .and_then(|candidate| candidate.paths.first());
    let statement = match Statement::parse(&payload) {
        Ok(statement) => statement,
        Err(error) => {
            return fail(json, EXIT_SIGNATURE, &error, Vec::new());
        }
    };
    let missing_declared = missing_declared_algorithms(&statement.algorithms, &verified.signers);
    if !missing_declared.is_empty() {
        return fail(
            json,
            EXIT_SIGNATURE,
            &format!(
                "statement declares algorithm(s) with no valid signature: {}",
                missing_declared.join(", ")
            ),
            Vec::new(),
        );
    }
    let missing_required =
        missing_required_algorithms(&require_algorithms, &statement.algorithms, &verified.signers);
    if !missing_required.is_empty() {
        return fail(
            json,
            EXIT_SIGNATURE,
            &format!(
                "required algorithm(s) are not declared and verified by this attestation: {}",
                missing_required.join(", ")
            ),
            Vec::new(),
        );
    }
    let artifact = match super::input::read_regular(Path::new(binary)) {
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
    let artifact_hash384 = record::sha384_hex(&artifact);
    if artifact_hash != statement.subject.sha256
        || artifact_hash384 != statement.subject.sha384
        || artifact.len() as u64 != statement.subject.size
    {
        let message = format!(
            "artifact does not match the attested subject (expected {} bytes {} / {}, found {} bytes {} / {})",
            statement.subject.size,
            statement.subject.sha256,
            statement.subject.sha384,
            artifact.len(),
            artifact_hash,
            artifact_hash384
        );
        let human = report::artifact_mismatch(
            statement.subject.size,
            &statement.subject.sha384,
            artifact.len() as u64,
            &artifact_hash384,
        );
        return fail_with(json, EXIT_ARTIFACT, &message, Some(&human), Vec::new(), None);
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
    let record_hash384 = record::sha384_hex(&record_bytes);
    if record_hash != statement.record_sha256 || record_hash384 != statement.record_sha384 {
        return fail(
            json,
            EXIT_RECORD,
            "record SHA-256/SHA-384 does not match the embedded record bytes",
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
        match super::input::read_regular_limited(Path::new(path)) {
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
    let mut human_mismatches: Vec<String> = Vec::new();
    let mut sources_checked = 0usize;
    let mut config_checked = 0usize;
    if let Some(root) = sources {
        let root = match fs::canonicalize(root) {
            Ok(root) => root,
            Err(error) => {
                return fail(
                    json,
                    EXIT_USAGE,
                    &format!("cannot canonicalize --sources '{root}': {error}"),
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
                human_mismatches.push(error.human);
                mismatches.push(error.json);
            }
        }
        for input in &build_record.config {
            config_checked += 1;
            if let Err(error) = verify_input(&root, input) {
                human_mismatches.push(error.human);
                mismatches.push(error.json);
            }
        }
        if !mismatches.is_empty() {
            return fail_with(
                json,
                EXIT_SOURCE,
                "source inputs differ from the record",
                None,
                mismatches,
                Some(human_mismatches),
            );
        }
    }

    if let Some(destination) = export_destination.as_ref() {
        let in_toto = json!({
            "_type": IN_TOTO_STATEMENT_TYPE,
            "subject": [{
                "name": &statement.subject.name,
                "digest": {
                    "sha256": &statement.subject.sha256,
                    "sha384": &statement.subject.sha384,
                },
            }],
            "predicateType": IN_TOTO_PREDICATE_TYPE,
            "predicate": {
                "algorithms": &statement.algorithms,
                "record_b64": &statement.record_b64,
                "record_sha256": &statement.record_sha256,
                "record_sha384": &statement.record_sha384,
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
        if let Err(error) = write_export_statement(destination, &bytes) {
            return fail(json, EXIT_USAGE, &error, Vec::new());
        }
    }

    if json {
        println!(
            "{}",
            json!({
                "valid": true,
                "artifact_sha256": artifact_hash,
                "artifact_sha384": artifact_hash384,
                "record_sha256": record_hash,
                "record_sha384": record_hash384,
                "key_id": key_id,
                "algorithms": &statement.algorithms,
                "sources_checked": sources_checked,
                "config_checked": config_checked,
                "mismatches": [],
            })
        );
    } else {
        let algorithms = statement.algorithms.join(", ");
        let summary = report::VerifiedSummary {
            binary,
            algorithms: &algorithms,
            key_id: &key_id,
            key_source: key_source.map(PathBuf::as_path),
            trust_origin: &trust_origin,
            artifact_sha384: &artifact_hash384,
            artifact_size: artifact.len() as u64,
            compiler_version: &build_record.compiler.version,
            target: &build_record.target,
            emit: &build_record.emit,
            sources_checked,
            config_checked,
            sources_root: sources,
        };
        println!("{}", report::render_verified(&summary, report::stdout_symbols()));
    }
    EXIT_OK
}

/// Loads every `--trust` value by content: an SPKI public key PEM or a TOML keyring.
///
/// Returns the merged candidates by key id plus every trust file that was
/// loaded, so an output path can never overwrite one of them.
pub(crate) fn load_trusted(
    paths: &[String],
) -> Result<(BTreeMap<String, TrustedKey>, Vec<PathBuf>), String> {
    let mut candidates: BTreeMap<String, TrustedKey> = BTreeMap::new();
    let mut loaded = Vec::with_capacity(paths.len());
    for path in paths {
        let text = super::input::read_regular_string(Path::new(path))
            .map_err(|error| format!("cannot read --trust '{path}': {error}"))?;
        loaded.push(PathBuf::from(path));
        if text
            .trim_start()
            .starts_with("-----BEGIN PUBLIC KEY-----")
        {
            let public = crypto::load_public_key(Path::new(path))?;
            let id = public.key_id();
            merge_candidate(
                &mut candidates,
                TrustedKey {
                    public,
                    id,
                    paths: vec![PathBuf::from(path)],
                    not_before: None,
                    not_after: None,
                    revoked: false,
                },
            );
            continue;
        }
        let keys = keyring::load(Path::new(path))?;
        for candidate in keys {
            merge_candidate(&mut candidates, candidate);
        }
    }
    Ok((candidates, loaded))
}

/// A trusted key whose signature verifies and whose policy allows it at `--at`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct VerifiedSigner {
    /// Recomputed id of the key that verified the signature.
    key_id: String,
    /// Algorithm the verifying key reports.
    algorithm: &'static str,
}

/// One signature that verified but whose keyring policy refused it at `--at`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PolicyFailure {
    /// The key whose signature verified.
    key_id: String,
    /// The policy refusal, naming that key.
    message: String,
}

/// Every verified signer plus the diagnostics needed for a focused failure.
struct VerifiedSigners {
    signers: Vec<VerifiedSigner>,
    /// Keys whose signature verified but whose policy refused them, in discovery order.
    policy_failures: Vec<PolicyFailure>,
    signature_error: Option<String>,
}

impl VerifiedSigners {
    /// Returns the first policy failure whose key one of the `require_keys` pins names.
    fn pinned_policy_failure(&self, require_keys: &[String]) -> Option<&PolicyFailure> {
        self.policy_failures.iter().find(|failure| {
            require_keys
                .iter()
                .any(|required| required == &failure.key_id)
        })
    }
}

/// Collects every policy-valid signer whose signature verifies under the DSSE
/// context, remembering each policy refusal and the first signature-encoding failure.
fn collect_verified_signers(
    candidates: &[TrustedKey],
    envelope: &Envelope,
    pae: &[u8],
    at: u64,
) -> VerifiedSigners {
    let mut collected = VerifiedSigners {
        signers: Vec::new(),
        policy_failures: Vec::new(),
        signature_error: None,
    };
    for candidate in candidates {
        let mut verified = false;
        for signature in &envelope.signatures {
            let signature_bytes = match dsse::base64_decode(&signature.sig) {
                Ok(bytes) => bytes,
                Err(error) => {
                    collected
                        .signature_error
                        .get_or_insert_with(|| format!("invalid signature base64: {error}"));
                    continue;
                }
            };
            if candidate
                .public
                .verify(pae, &signature_bytes, dsse::SIGNATURE_CONTEXT)
            {
                verified = true;
                break;
            }
        }
        if !verified {
            continue;
        }
        match candidate.check_valid_at(at) {
            Ok(()) => collected.signers.push(VerifiedSigner {
                key_id: candidate.id.clone(),
                algorithm: candidate.public.algorithm(),
            }),
            Err(error) => collected.policy_failures.push(PolicyFailure {
                key_id: candidate.id.clone(),
                message: error,
            }),
        }
    }
    collected
        .signers
        .sort_by(|left, right| left.key_id.cmp(&right.key_id));
    collected
}

/// Selects the first verified signer satisfying the required-key pins.
///
/// `--require-key` is any-of: the search keeps going until a verified signer
/// matches any pin, and the reported id is that signer's recomputed key id.
///
/// When no signer is selected, the most specific failure wins: a pinned key that
/// actually verified but failed policy (revoked, expired) is reported as that
/// policy error, then a set of verified signers none of which is pinned is
/// reported as the pin mismatch, and only when nothing verified at all do the
/// signature/encoding errors surface.
fn select_verified_key(
    verified: &VerifiedSigners,
    require_keys: &[String],
) -> Result<String, String> {
    let selected = if require_keys.is_empty() {
        verified.signers.first()
    } else {
        verified
            .signers
            .iter()
            .find(|signer| require_keys.iter().any(|required| required == &signer.key_id))
    };
    if let Some(signer) = selected {
        return Ok(signer.key_id.clone());
    }
    if let Some(failure) = verified.pinned_policy_failure(require_keys) {
        return Err(failure.message.clone());
    }
    let required_error = (!require_keys.is_empty() && !verified.signers.is_empty()).then(|| {
        format!(
            "verified key(s) {} are not one of the required keys: {}",
            verified
                .signers
                .iter()
                .map(|signer| signer.key_id.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            require_keys.join(", ")
        )
    });
    Err(required_error
        .or_else(|| verified.policy_failures.first().map(|failure| failure.message.clone()))
        .or_else(|| verified.signature_error.clone())
        .unwrap_or_else(|| "no provided public key verifies this attestation".to_string()))
}

/// Selects the first policy-valid trusted key that verifies one raw detached
/// statement signature, applying the same `--at` and `--require-key` policy as
/// `attest verify`.
///
/// Candidates that are revoked or outside their validity window are skipped and
/// remembered for diagnostics, so a revoked keyring entry can never validate a
/// statement even when its raw signature is otherwise correct.
pub(crate) fn select_verified_statement_key(
    candidates: &[TrustedKey],
    statement: &[u8],
    signature: &[u8],
    at: u64,
    require_keys: &[String],
) -> Result<crypto::PublicKey, String> {
    let mut verified = VerifiedSigners {
        signers: Vec::new(),
        policy_failures: Vec::new(),
        signature_error: None,
    };
    for candidate in candidates {
        if !super::external::verify_bytes(statement, signature, &candidate.public) {
            continue;
        }
        match candidate.check_valid_at(at) {
            Ok(()) => verified.signers.push(VerifiedSigner {
                key_id: candidate.id.clone(),
                algorithm: candidate.public.algorithm(),
            }),
            Err(error) => verified.policy_failures.push(PolicyFailure {
                key_id: candidate.id.clone(),
                message: error,
            }),
        }
    }
    verified
        .signers
        .sort_by(|left, right| left.key_id.cmp(&right.key_id));
    if verified.signers.is_empty() && verified.policy_failures.is_empty() {
        return Err(STATEMENT_SIGNATURE_MISMATCH.to_string());
    }
    let key_id = select_verified_key(&verified, require_keys)?;
    candidates
        .iter()
        .find(|candidate| candidate.id == key_id)
        .map(|candidate| candidate.public.clone())
        .ok_or_else(|| format!("selected key {key_id} is no longer in the trusted set"))
}

/// Returns the declared algorithms that no verified signer covers.
fn missing_declared_algorithms(
    declared: &[String],
    signers: &[VerifiedSigner],
) -> Vec<String> {
    declared
        .iter()
        .filter(|algorithm| {
            !signers
                .iter()
                .any(|signer| signer.algorithm == algorithm.as_str())
        })
        .cloned()
        .collect()
}

/// Returns the requested algorithms not both declared and covered by a signer.
fn missing_required_algorithms(
    required: &[String],
    declared: &[String],
    signers: &[VerifiedSigner],
) -> Vec<String> {
    required
        .iter()
        .filter(|algorithm| {
            !declared.iter().any(|entry| entry == *algorithm)
                || !signers
                    .iter()
                    .any(|signer| signer.algorithm == algorithm.as_str())
        })
        .cloned()
        .collect()
}

/// Merges one candidate by key id, keeping the strictest verifier policy.
fn merge_candidate(candidates: &mut BTreeMap<String, TrustedKey>, candidate: TrustedKey) {
    candidates
        .entry(candidate.id.clone())
        .and_modify(|existing| {
            existing.revoked |= candidate.revoked;
            existing.not_before = stricter_start(existing.not_before, candidate.not_before);
            existing.not_after = stricter_end(existing.not_after, candidate.not_after);
            for path in &candidate.paths {
                if !existing.paths.contains(path) {
                    existing.paths.push(path.clone());
                }
            }
        })
        .or_insert(candidate);
}

/// Returns the stricter lower bound (the later start, or the present one).
fn stricter_start(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

/// Returns the stricter upper bound (the earlier end, or the present one).
fn stricter_end(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

/// One source/config verification failure: the byte-stable JSON text and the
/// human text with abbreviated digests.
struct InputMismatch {
    /// The detail line placed in the JSON `mismatches` array, unchanged.
    json: String,
    /// The human detail line printed after the failure message.
    human: String,
}

impl InputMismatch {
    /// Builds a failure whose human and JSON texts are identical.
    fn shared(message: String) -> Self {
        Self {
            human: message.clone(),
            json: message,
        }
    }
}

/// Re-hashes one relative source/config input under the canonical root.
///
/// The bytes are read through [`super::input::read_regular`], so a FIFO, device or directory
/// recorded at this path is refused immediately instead of blocking the verification until a
/// writer appears. A non-regular input is reported like any other unreadable input — a
/// per-file mismatch naming the path — and the caller keeps the source failure exit code
/// (`EXIT_SOURCE`, 4) instead of the usage/I/O code 5 a command-line argument gets, because
/// this path comes from the signed record and describes the source tree being checked,
/// exactly like a missing or modified source.
///
/// Canonicalization stays path-based on purpose: it resolves the name, and so still catches
/// a symlink escaping the root, without opening the file, so it cannot block. The read is
/// deliberately unbounded: a recorded source's size is legitimate build input, unlike the
/// bounded metadata files read elsewhere through `input`.
fn verify_input(root: &Path, input: &record::InputFile) -> Result<(), InputMismatch> {
    record::validate_relative_path(&input.path).map_err(InputMismatch::shared)?;
    let path = root.join(&input.path);
    let path = fs::canonicalize(&path).map_err(|error| {
        InputMismatch::shared(format!("input '{}' cannot be resolved: {error}", input.path))
    })?;
    if !path.starts_with(root) {
        return Err(InputMismatch::shared(format!(
            "input '{}' resolves outside the source root",
            input.path
        )));
    }
    let bytes = super::input::read_regular(&path).map_err(|error| {
        InputMismatch::shared(format!("input '{}' cannot be read: {error}", input.path))
    })?;
    let hash = record::sha256_hex(&bytes);
    let hash384 = record::sha384_hex(&bytes);
    if hash != input.sha256
        || input
            .sha384
            .as_deref()
            .is_some_and(|expected| hash384 != expected)
        || bytes.len() as u64 != input.size
    {
        let json = format!(
            "input '{}' changed (expected {} bytes / {} / {}, found {} bytes / {} / {})",
            input.path,
            input.size,
            input.sha256,
            input.sha384.as_deref().unwrap_or("-"),
            bytes.len(),
            hash,
            hash384
        );
        let expected = report::InputDigests {
            size: input.size,
            sha256: &input.sha256,
            sha384: input.sha384.as_deref(),
        };
        let found = report::InputDigests {
            size: bytes.len() as u64,
            sha256: &hash,
            sha384: Some(&hash384),
        };
        let human = report::source_mismatch(&input.path, &expected, &found);
        return Err(InputMismatch { json, human });
    }
    Ok(())
}

/// Every path an in-toto export must never replace, and the destination itself.
struct ExportPreflight<'a> {
    /// The `--in-toto` destination.
    path: &'a Path,
    /// The attested artifact.
    binary: &'a Path,
    /// The DSSE attestation that was read.
    attestation: &'a Path,
    /// The explicit `--record` path, when one was given.
    external_record: Option<&'a str>,
    /// Every `--trust`/`ELEPHC_TRUST`/config file that was loaded.
    trust_files: &'a [PathBuf],
    /// Every trusted key that was loaded, including keyring-internal key files.
    trusted_keys: &'a [TrustedKey],
    /// The resolved signing-key file, when the configuration resolves to one.
    signing_key: Option<&'a Path>,
}

/// What the in-toto preflight saw at the export destination, carried to the write.
///
/// Approving a path is not the same as approving the file the write will meet: the
/// verification work between the two takes time, so the write is bound to this verdict
/// instead of re-deriving it from the name.
#[derive(Debug)]
struct ExportDestination {
    /// The destination exactly as the user named it.
    path: PathBuf,
    /// The entry the preflight observed there.
    existing: ExistingExport,
}

/// The entry the preflight observed at an export destination.
#[derive(Debug)]
enum ExistingExport {
    /// Nothing existed: the statement must be created without replacing anything.
    Absent,
    /// A previous elephc in-toto export existed, with the identity seen by the preflight.
    Previous(ExportIdentity),
}

/// The identity of one existing destination, used to notice a swap before the write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExportIdentity {
    /// Device and inode on Unix, where `rename(2)` cannot carry them to another file;
    /// `None` elsewhere, where only the kind and the export shape can be rechecked.
    unix: Option<(u64, u64)>,
}

/// Returns the identity the preflight records for one existing destination.
fn export_identity(metadata: &fs::Metadata) -> ExportIdentity {
    #[cfg(unix)]
    let unix = {
        use std::os::unix::fs::MetadataExt as _;
        Some((metadata.dev(), metadata.ino()))
    };
    #[cfg(not(unix))]
    let unix = {
        let _ = metadata;
        None
    };
    ExportIdentity { unix }
}

/// Refuses an in-toto destination that is unsafe or already carries another file.
///
/// The destination may be created, or replaced only when the existing bytes are a
/// previous elephc in-toto export. A symbolic link, a non-regular entry, the artifact,
/// the attestation, the record, a trust/keyring file or the signing key is refused with
/// a message naming the path. This runs before any verification work and returns what it
/// saw, so [`write_export_statement`] can refuse a destination that changed since.
fn preflight_export_destination(
    preflight: &ExportPreflight<'_>,
) -> Result<ExportDestination, String> {
    let path = preflight.path;
    let existing = match fs::symlink_metadata(path) {
        Ok(metadata) => Some(metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "refusing to write the in-toto statement '{}': its destination could not be \
                 inspected ({error})",
                path.display()
            ))
        }
    };
    if let Some(metadata) = &existing {
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "refusing to write the in-toto statement '{}': it is a symbolic link, and \
                 writing through it would overwrite its target",
                path.display()
            ));
        }
        if !metadata.file_type().is_file() {
            return Err(format!(
                "refusing to write the in-toto statement '{}': it exists and is not a regular file",
                path.display()
            ));
        }
    }
    if record::same_destination(path, preflight.binary) {
        return Err(export_overlap_error(path, "artifact", preflight.binary));
    }
    if record::same_destination(path, preflight.attestation) {
        return Err(export_overlap_error(path, "attestation", preflight.attestation));
    }
    if let Some(record_path) = preflight.external_record {
        if record::same_destination(path, Path::new(record_path)) {
            return Err(export_overlap_error(path, "record", Path::new(record_path)));
        }
    }
    let default_record = record::record_path(preflight.binary);
    if record::same_destination(path, &default_record) {
        return Err(export_overlap_error(path, "default build record", &default_record));
    }
    for trust in preflight.trust_files {
        if record::same_destination(path, trust) {
            return Err(export_overlap_error(path, "trust file", trust));
        }
    }
    for key in preflight.trusted_keys {
        for key_path in &key.paths {
            if record::same_destination(path, key_path) {
                return Err(export_overlap_error(path, "trusted key", key_path));
            }
        }
    }
    if let Some(signing_key) = preflight.signing_key {
        if record::same_destination(path, signing_key) {
            return Err(export_overlap_error(path, "signing key", signing_key));
        }
    }
    let existing = match existing {
        Some(metadata) => {
            if !replaces_previous_export(path)? {
                return Err(format!(
                    "refusing to replace '{}': it is not a previous elephc in-toto export; choose a \
                     different --in-toto path",
                    path.display()
                ));
            }
            ExistingExport::Previous(export_identity(&metadata))
        }
        None => ExistingExport::Absent,
    };
    Ok(ExportDestination {
        path: path.to_path_buf(),
        existing,
    })
}

/// Writes the exported statement, binding the preflight verdict to this exact write.
///
/// A destination that did not exist at preflight is installed with `hard_link`, so a file
/// that appeared since makes the write fail instead of replacing it. A destination that was
/// a previous export has its replacement bytes staged FIRST and is re-inspected only
/// afterwards, immediately before the rename, so the check runs as late as the write can
/// make it: it must still be a regular file with the identity the preflight saw, and still
/// parse as a previous export.
fn write_export_statement(destination: &ExportDestination, bytes: &[u8]) -> Result<(), String> {
    write_export_statement_with(destination, bytes, |_| {})
}

/// Writes the exported statement, running `after_staging` between staging and the recheck.
///
/// The ordering is the point: the bytes are on disk in the destination's own directory
/// before the destination is looked at again, and the staged file is installed with the
/// very next call, so the window in which the path names something else is as short as the
/// path-based calls allow. `after_staging` is the seam a test uses to swap the destination
/// inside that window and prove the recheck refuses it instead of replacing it.
fn write_export_statement_with<F>(
    destination: &ExportDestination,
    bytes: &[u8],
    after_staging: F,
) -> Result<(), String>
where
    F: FnOnce(&Path),
{
    let path = destination.path.as_path();
    match &destination.existing {
        ExistingExport::Absent => {
            let mut staged = crate::pipeline::stage_public_artifact(path, bytes)
                .map_err(|error| cannot_write_export(path, &error))?;
            staged.install_new(path).map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    destination_changed_after_preflight(path, "it appeared after the check")
                } else {
                    cannot_write_export(path, &error)
                }
            })
        }
        ExistingExport::Previous(identity) => {
            let mut staged = crate::pipeline::stage_public_artifact(path, bytes)
                .map_err(|error| cannot_write_export(path, &error))?;
            after_staging(path);
            recheck_previous_export(path, identity)?;
            staged
                .install_replacing(path)
                .map_err(|error| cannot_write_export(path, &error))
        }
    }
}

/// Re-inspects a destination the preflight accepted as a previous export, before the rename.
///
/// The preflight ran before the signature, artifact, record and source checks, so another
/// process could have replaced the approved file in the meantime. Only the same regular
/// file is replaced; a changed kind, a different inode or content that no longer parses as
/// a previous export is refused, so the write cannot destroy a file nobody approved.
///
/// A residual window between this recheck and the `rename(2)` that follows is inherent to
/// path-based POSIX calls. It is bounded by `rename`'s own guarantee that it never follows a
/// destination symlink: the worst case is replacing a regular file swapped in at the last
/// instant, never writing through a link to somewhere else.
fn recheck_previous_export(path: &Path, identity: &ExportIdentity) -> Result<(), String> {
    let file = open_existing_destination(path)
        .map_err(|error| destination_changed_after_preflight(path, &error.to_string()))?;
    let metadata = file
        .metadata()
        .map_err(|error| destination_changed_after_preflight(path, &error.to_string()))?;
    if !metadata.file_type().is_file() {
        return Err(destination_changed_after_preflight(
            path,
            "it is no longer a regular file",
        ));
    }
    if export_identity(&metadata) != *identity {
        return Err(destination_changed_after_preflight(
            path,
            "it was replaced by another file",
        ));
    }
    match read_previous_export(&file, metadata.len()) {
        Ok(PreviousExportRead::Previous) => Ok(()),
        Ok(PreviousExportRead::NotOurs) => Err(destination_changed_after_preflight(
            path,
            "it is no longer a previous elephc in-toto export",
        )),
        Ok(PreviousExportRead::TooLarge) => Err(destination_changed_after_preflight(
            path,
            "it is now larger than the previous-export limit",
        )),
        Err(error) => Err(destination_changed_after_preflight(
            path,
            &error.to_string(),
        )),
    }
}

/// Renders the refusal for a destination that changed between preflight and write.
fn destination_changed_after_preflight(path: &Path, reason: &str) -> String {
    format!(
        "refusing to write the in-toto statement '{}': the destination changed after the \
         preflight check ({reason}); choose a different --in-toto path",
        path.display()
    )
}

/// Renders the I/O failure for one in-toto statement write.
fn cannot_write_export(path: &Path, error: &std::io::Error) -> String {
    format!("cannot write the in-toto statement '{}': {error}", path.display())
}

/// Renders the refusal for an in-toto destination that names a protected input.
fn export_overlap_error(destination: &Path, label: &str, other: &Path) -> String {
    format!(
        "refusing to write the in-toto statement '{}': it is the {label} '{}'; choose a \
         different --in-toto path",
        destination.display(),
        other.display()
    )
}

/// Opens an existing destination for inspection without following a final symlink.
///
/// On Unix `O_NOFOLLOW` makes a symlink planted at the path fail with `ELOOP` instead of
/// being followed, and `O_NONBLOCK` keeps a FIFO from blocking: a read-only open of a FIFO
/// normally waits for a writer, which is a hang an export check must never take. The
/// `metadata()` a caller reads afterwards is the `fstat` of this very handle, so the
/// regular-file requirement and the bounded read describe the object that was opened, not
/// whatever the path happened to name a moment earlier. Other platforms have neither flag:
/// there `symlink_metadata` first refuses a non-regular entry, so a FIFO is never opened
/// and a symlink is not followed, and a link planted between that check and the open is a
/// residual race.
fn open_existing_destination(path: &Path) -> std::io::Result<fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;

        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
    }
    #[cfg(not(unix))]
    {
        if !fs::symlink_metadata(path)?.file_type().is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the destination is not a regular file",
            ));
        }
        fs::File::open(path)
    }
}

/// What a bounded read of an already-opened destination found.
enum PreviousExportRead {
    /// The bytes parse as a previous elephc in-toto export.
    Previous,
    /// The bytes are readable but are not one of ours.
    NotOurs,
    /// The file is larger than [`super::input::MAX_ATTESTATION_FILE_BYTES`] and was not read.
    TooLarge,
}

/// Reads an already-opened destination, bounded by
/// [`super::input::MAX_ATTESTATION_FILE_BYTES`].
///
/// The caller has already established that the handle is a regular file, and passes the
/// size from the same `fstat`, so a growing file can still only be read up to the cap. The
/// cap is the attestation cap rather than the record cap because an export embeds the
/// record as base64 inside its statement.
fn read_previous_export(file: &fs::File, size: u64) -> std::io::Result<PreviousExportRead> {
    use std::io::Read as _;

    if size > super::input::MAX_ATTESTATION_FILE_BYTES {
        return Ok(PreviousExportRead::TooLarge);
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(super::input::MAX_ATTESTATION_FILE_BYTES)
        .read_to_end(&mut bytes)?;
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Ok(PreviousExportRead::NotOurs);
    };
    let previous = value.get("_type").and_then(serde_json::Value::as_str)
        == Some(IN_TOTO_STATEMENT_TYPE)
        && value
            .get("predicateType")
            .and_then(serde_json::Value::as_str)
            == Some(IN_TOTO_PREDICATE_TYPE);
    Ok(if previous {
        PreviousExportRead::Previous
    } else {
        PreviousExportRead::NotOurs
    })
}

/// Returns whether an existing file is a previous elephc in-toto export.
///
/// The destination is opened without following a symlink, the handle must be a regular
/// file, and only then is it read — bounded by
/// [`super::input::MAX_ATTESTATION_FILE_BYTES`], which refuses a larger file. That order is
/// what stops the "is this ours to replace" check from being turned into a symlink-following
/// read, a FIFO hang, or an unbounded allocation.
fn replaces_previous_export(path: &Path) -> Result<bool, String> {
    let file = open_existing_destination(path).map_err(|error| {
        cannot_use_existing_export(path, &format!("the existing file cannot be read ({error})"))
    })?;
    let metadata = file.metadata().map_err(|error| {
        cannot_use_existing_export(
            path,
            &format!("the existing file cannot be inspected ({error})"),
        )
    })?;
    if !metadata.file_type().is_file() {
        return Err(cannot_use_existing_export(path, "it is not a regular file"));
    }
    match read_previous_export(&file, metadata.len()) {
        Ok(PreviousExportRead::Previous) => Ok(true),
        Ok(PreviousExportRead::NotOurs) => Ok(false),
        Ok(PreviousExportRead::TooLarge) => Err(cannot_use_existing_export(
            path,
            &format!(
                "the existing file is {} bytes, larger than the \
                 {}-byte limit for a previous elephc in-toto export",
                metadata.len(),
                super::input::MAX_ATTESTATION_FILE_BYTES
            ),
        )),
        Err(error) => Err(cannot_use_existing_export(
            path,
            &format!("the existing file cannot be read ({error})"),
        )),
    }
}

/// Renders the refusal for an existing destination that cannot be replaced.
fn cannot_use_existing_export(path: &Path, reason: &str) -> String {
    format!(
        "refusing to replace '{}': {reason}; choose a different --in-toto path",
        path.display()
    )
}

/// Parses the embedded record before verification, for the source-collision preflight.
///
/// Any malformed bytes are ignored here: the normal verification flow reports them with
/// its own exit code. This helper only feeds a refusal that prevents destroying a source.
fn embedded_record_for_preflight(payload: &[u8]) -> Option<BuildRecord> {
    let statement = Statement::parse(payload).ok()?;
    let bytes = dsse::base64_decode(&statement.record_b64).ok()?;
    BuildRecord::parse_canonical(&bytes).ok()
}

/// Refuses an in-toto destination that is one of the record's inputs under `--sources`.
///
/// The record paths are relative to the build's source root, so they can only be resolved
/// when the caller names that root. An unresolvable root is left to the normal verification
/// error rather than becoming an export refusal.
fn refuse_recorded_input_destination(
    destination: &Path,
    root: &str,
    record: &BuildRecord,
) -> Result<(), String> {
    let Ok(root) = fs::canonicalize(root) else {
        return Ok(());
    };
    for input in record.sources.iter().chain(record.config.iter()) {
        if record::validate_relative_path(&input.path).is_err() {
            continue;
        }
        if record::same_destination(destination, &root.join(&input.path)) {
            return Err(format!(
                "refusing to write the in-toto statement '{}': '{}' is a recorded build input \
                 under '{}'; choose a different --in-toto path",
                destination.display(),
                input.path,
                root.display()
            ));
        }
    }
    Ok(())
}

/// Reports a failure in human or JSON form and returns its stable exit code.
fn fail(json: bool, code: i32, message: &str, mismatches: Vec<String>) -> i32 {
    fail_with(json, code, message, None, mismatches, None)
}

/// Reports a failure whose human text may differ from the byte-stable JSON text.
fn fail_with(
    json: bool,
    code: i32,
    message: &str,
    human: Option<&str>,
    mismatches: Vec<String>,
    human_mismatches: Option<Vec<String>>,
) -> i32 {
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
        let human = report::human_message(human.unwrap_or(message));
        let hint = report::hint_for_failure(code, human);
        let details = human_mismatches.as_deref().unwrap_or(&mismatches);
        report::print_failure(human, &hint, details);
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

    /// Returns a process-unique scratch directory for one export test.
    fn export_scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "elephc_verify_export_{}_{}",
            label,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch directory");
        dir
    }

    /// Builds a preflight input for one destination with no protected sibling paths.
    fn export_preflight(path: &Path) -> ExportPreflight<'_> {
        ExportPreflight {
            path,
            binary: Path::new("/nonexistent/elephc-artifact"),
            attestation: Path::new("/nonexistent/elephc-attestation"),
            external_record: None,
            trust_files: &[],
            trusted_keys: &[],
            signing_key: None,
        }
    }

    /// Returns the bytes of a previous elephc in-toto export.
    fn previous_export_bytes() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "_type": IN_TOTO_STATEMENT_TYPE,
            "predicateType": IN_TOTO_PREDICATE_TYPE,
            "subject": [],
        }))
        .expect("serialize a previous export")
    }

    /// A destination that appeared after the preflight is refused, not clobbered.
    #[test]
    fn an_export_destination_that_appeared_after_preflight_is_refused() {
        let dir = export_scratch("appeared");
        let path = dir.join("statement.json");
        let checked = preflight_export_destination(&export_preflight(&path))
            .expect("a missing destination must be accepted");
        assert!(matches!(checked.existing, ExistingExport::Absent));
        fs::write(&path, b"planted after the check").expect("plant a file");
        let error = write_export_statement(&checked, b"statement").expect_err("must refuse");
        assert!(error.contains("appeared after the check"), "{error}");
        assert_eq!(
            fs::read(&path).expect("read the planted file"),
            b"planted after the check"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A previous export that changed in place after the preflight is refused.
    #[test]
    fn an_export_destination_changed_after_preflight_is_refused() {
        let dir = export_scratch("changed");
        let path = dir.join("statement.json");
        fs::write(&path, previous_export_bytes()).expect("write a previous export");
        let checked = preflight_export_destination(&export_preflight(&path))
            .expect("a previous export must be accepted");
        fs::write(&path, b"not an export").expect("swap the content in place");
        let error = write_export_statement(&checked, b"statement").expect_err("must refuse");
        assert!(error.contains("changed after the preflight check"), "{error}");
        assert_eq!(fs::read(&path).expect("read the swapped file"), b"not an export");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A destination replaced by another export at a new inode is refused on Unix.
    #[cfg(unix)]
    #[test]
    fn an_export_destination_replaced_by_another_export_is_refused() {
        let dir = export_scratch("swapped");
        let path = dir.join("statement.json");
        let replacement = dir.join("replacement.json");
        fs::write(&path, previous_export_bytes()).expect("write a previous export");
        let checked = preflight_export_destination(&export_preflight(&path))
            .expect("a previous export must be accepted");
        fs::write(&replacement, previous_export_bytes()).expect("write the replacement");
        fs::rename(&replacement, &path).expect("swap the export");
        let error = write_export_statement(&checked, b"statement").expect_err("must refuse");
        assert!(error.contains("replaced by another file"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A destination that was a previous export is replaced normally.
    #[test]
    fn a_previous_export_is_replaced_after_the_preflight() {
        let dir = export_scratch("replace");
        let path = dir.join("statement.json");
        fs::write(&path, previous_export_bytes()).expect("write a previous export");
        let checked = preflight_export_destination(&export_preflight(&path))
            .expect("a previous export must be accepted");
        write_export_statement(&checked, b"fresh statement").expect("replace the export");
        assert_eq!(
            fs::read(&path).expect("read the fresh export"),
            b"fresh statement"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// An existing destination past the read cap is refused instead of loaded.
    ///
    /// The fixture is sparse (`set_len`), so the test proves the cap without writing
    /// megabytes of content.
    #[test]
    fn an_oversized_existing_export_is_refused() {
        let dir = export_scratch("oversized");
        let path = dir.join("statement.json");
        let file = fs::File::create(&path).expect("create the sparse fixture");
        file.set_len(crate::attestation::input::MAX_ATTESTATION_FILE_BYTES + 1)
            .expect("extend the sparse fixture");
        drop(file);
        let error = replaces_previous_export(&path).expect_err("must refuse");
        assert!(error.contains("larger than"), "{error}");
        assert!(
            error.contains(&crate::attestation::input::MAX_ATTESTATION_FILE_BYTES.to_string()),
            "{error}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A destination swapped AFTER the replacement was staged is refused, not replaced.
    ///
    /// This is the ordering item of the fix: staging first means the recheck is the last
    /// thing before `rename(2)`, and a file swapped in after the bytes were staged is still
    /// caught. The seam also proves the staged file already existed when the recheck ran.
    #[cfg(unix)]
    #[test]
    fn a_destination_swapped_after_staging_is_refused() {
        let dir = export_scratch("swap-after-staging");
        let path = dir.join("statement.json");
        let replacement = dir.join("replacement.json");
        fs::write(&path, previous_export_bytes()).expect("write a previous export");
        let checked = preflight_export_destination(&export_preflight(&path))
            .expect("a previous export must be accepted");
        fs::write(&replacement, previous_export_bytes()).expect("write the replacement");

        let error = write_export_statement_with(&checked, b"fresh statement", |destination| {
            let staged: Vec<_> = fs::read_dir(&dir)
                .expect("read the scratch directory")
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".tmp"))
                .collect();
            assert_eq!(
                staged.len(),
                1,
                "the replacement must be staged before the recheck: {staged:?}"
            );
            fs::rename(&replacement, destination).expect("swap the export");
        })
        .expect_err("a destination swapped after staging must be refused");

        assert!(error.contains("replaced by another file"), "{error}");
        assert_eq!(
            fs::read(&path).expect("read the swapped file"),
            previous_export_bytes()
        );
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .expect("read the scratch directory")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "a refused export must not leave a staging file: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A FIFO at the export destination is refused promptly instead of blocking the check.
    ///
    /// A read-only open of a FIFO waits for a writer; `O_NONBLOCK` turns that into a
    /// non-blocking open whose `fstat` then says "not a regular file". Without the flag this
    /// test would hang instead of failing.
    #[cfg(unix)]
    #[test]
    fn a_fifo_at_the_export_destination_is_refused_without_blocking() {
        use std::os::unix::fs::FileTypeExt as _;

        let dir = export_scratch("fifo");
        let path = dir.join("statement.json");
        create_fifo(&path);

        let error = replaces_previous_export(&path).expect_err("a FIFO must be refused");
        assert!(error.contains("not a regular file"), "{error}");
        let error = preflight_export_destination(&export_preflight(&path))
            .expect_err("the preflight must refuse a FIFO");
        assert!(error.contains("not a regular file"), "{error}");
        assert!(
            fs::symlink_metadata(&path)
                .expect("the FIFO must survive")
                .file_type()
                .is_fifo(),
            "the refused FIFO must be left untouched"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A symlink at the export destination is refused instead of followed.
    #[cfg(unix)]
    #[test]
    fn a_symlink_at_the_export_destination_is_not_followed() {
        let dir = export_scratch("symlink-export");
        let target = dir.join("target.json");
        fs::write(&target, previous_export_bytes()).expect("write the target");
        let path = dir.join("statement.json");
        std::os::unix::fs::symlink(&target, &path).expect("create the symlink");

        let error = replaces_previous_export(&path).expect_err("a symlink must be refused");
        assert!(error.contains("cannot be read"), "{error}");
        let error = preflight_export_destination(&export_preflight(&path))
            .expect_err("the preflight must refuse a symlink");
        assert!(error.contains("symbolic link"), "{error}");
        assert_eq!(
            fs::read(&target).expect("read the symlink target"),
            previous_export_bytes()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Creates a FIFO at `path` through libc, for the special-file tests.
    #[cfg(unix)]
    fn create_fifo(path: &Path) {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt as _;

        let raw = CString::new(path.as_os_str().as_bytes()).expect("no interior NUL");
        // SAFETY: `raw` is a valid NUL-terminated filesystem path; `mkfifo` reads it and
        // creates the FIFO entry at that path.
        let created = unsafe { libc::mkfifo(raw.as_ptr(), 0o600) };
        assert_eq!(
            created,
            0,
            "mkfifo failed: {}",
            std::io::Error::last_os_error()
        );
    }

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
            sha384: Some(record::sha384_hex(&bytes)),
            size: bytes.len() as u64,
        };
        let error = verify_input(&root, &input).expect_err("escape must fail");
        assert!(error.json.contains("outside the source root"), "{}", error.json);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies a SHA-384-only input mismatch is rejected.
    #[test]
    fn source_sha384_mismatch_is_rejected() {
        let dir = std::env::temp_dir().join(format!(
            "elephc_verify_sha384_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create root");
        let file = dir.join("main.php");
        let bytes = b"<?php echo 1;";
        fs::write(&file, bytes).expect("write source");
        let input = record::InputFile {
            path: "main.php".to_string(),
            sha256: record::sha256_hex(bytes),
            sha384: Some("0".repeat(96)),
            size: bytes.len() as u64,
        };
        let root = fs::canonicalize(&dir).expect("canonical root");
        let error = verify_input(&root, &input).expect_err("sha384 mismatch must fail");
        assert!(error.json.contains("changed"), "{}", error.json);
        assert!(error.human.contains("…"), "{}", error.human);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies a required key is found even when another valid signer sorts first.
    #[test]
    fn required_key_selects_a_later_valid_signer() {
        let first = crypto::PrivateKey::generate();
        let second = crypto::PrivateKey::generate();
        let payload = b"statement";
        let pae = dsse::pae(dsse::PAYLOAD_TYPE, payload);
        let envelope = Envelope {
            payload_type: dsse::PAYLOAD_TYPE.to_string(),
            payload: dsse::base64_encode(payload),
            signatures: vec![
                dsse::Signature {
                    keyid: first.key_id(),
                    sig: dsse::base64_encode(
                        &first
                            .sign(&pae, dsse::SIGNATURE_CONTEXT)
                            .expect("first signature"),
                    ),
                },
                dsse::Signature {
                    keyid: second.key_id(),
                    sig: dsse::base64_encode(
                        &second
                            .sign(&pae, dsse::SIGNATURE_CONTEXT)
                            .expect("second signature"),
                    ),
                },
            ],
        };
        let mut candidates = vec![
            TrustedKey {
                public: crypto::parse_public_key(&first.to_public_key_pem().expect("first pem"))
                    .expect("first public"),
                id: first.key_id(),
                paths: Vec::new(),
                not_before: None,
                not_after: None,
                revoked: false,
            },
            TrustedKey {
                public: crypto::parse_public_key(&second.to_public_key_pem().expect("second pem"))
                    .expect("second public"),
                id: second.key_id(),
                paths: Vec::new(),
                not_before: None,
                not_after: None,
                revoked: false,
            },
        ];
        candidates.sort_by(|left, right| left.id.cmp(&right.id));
        let required = vec![second.key_id()];
        let verified = collect_verified_signers(&candidates, &envelope, &pae, 0);
        assert_eq!(verified.signers.len(), 2);
        let selected = select_verified_key(&verified, &required).expect("select");
        assert_eq!(selected, second.key_id());
    }

    /// Verifies a DSSE signature made with the empty context is not accepted.
    #[test]
    fn dsse_signature_without_the_context_is_rejected() {
        let private = crypto::PrivateKey::generate();
        let public = crypto::parse_public_key(&private.to_public_key_pem().expect("public pem"))
            .expect("public key");
        let payload = b"statement";
        let pae = dsse::pae(dsse::PAYLOAD_TYPE, payload);
        let envelope = Envelope {
            payload_type: dsse::PAYLOAD_TYPE.to_string(),
            payload: dsse::base64_encode(payload),
            signatures: vec![dsse::Signature {
                keyid: private.key_id(),
                sig: dsse::base64_encode(
                    &private
                        .sign(&pae, dsse::EXTERNAL_STATEMENT_CONTEXT)
                        .expect("empty-context signature"),
                ),
            }],
        };
        let candidates = vec![TrustedKey {
            public,
            id: private.key_id(),
            paths: Vec::new(),
            not_before: None,
            not_after: None,
            revoked: false,
        }];
        let verified = collect_verified_signers(&candidates, &envelope, &pae, 0);
        let error = select_verified_key(&verified, &[])
            .expect_err("empty-context signature must not verify");
        assert!(error.contains("no provided public key"), "{error}");
    }

    /// A detached signature matching no trusted key names the statement, not the attestation.
    #[test]
    fn statement_verification_names_the_statement_on_an_untrusted_signature() {
        let signing = crypto::PrivateKey::generate();
        let trusted = crypto::PrivateKey::generate();
        let statement = b"{\"_type\":\"https://in-toto.io/Statement/v1\"}";
        let signature = signing
            .sign(statement, dsse::EXTERNAL_STATEMENT_CONTEXT)
            .expect("sign statement");
        let candidate = TrustedKey {
            public: crypto::parse_public_key(
                &trusted.to_public_key_pem().expect("trusted pem"),
            )
            .expect("trusted public"),
            id: trusted.key_id(),
            paths: Vec::new(),
            not_before: None,
            not_after: None,
            revoked: false,
        };
        let error = select_verified_statement_key(&[candidate], statement, &signature, 0, &[])
            .expect_err("an untrusted signer must fail");
        assert_eq!(error, STATEMENT_SIGNATURE_MISMATCH);
        assert!(!error.contains("attestation"), "{error}");
    }

    /// A `--require-key` mismatch is preferred over an unrelated revoked/expired candidate.
    #[test]
    fn a_require_key_mismatch_wins_over_a_policy_failure() {
        let verified = VerifiedSigners {
            signers: vec![VerifiedSigner {
                key_id: "ML-DSA-87:SHA384:abc".to_string(),
                algorithm: crypto::ALGORITHM,
            }],
            policy_failures: vec![PolicyFailure {
                key_id: "ML-DSA-87:SHA384:def".to_string(),
                message: "key ML-DSA-87:SHA384:def is revoked".to_string(),
            }],
            signature_error: None,
        };
        let required = vec!["ML-DSA-87:SHA384:not-the-signer".to_string()];
        let error = select_verified_key(&verified, &required).expect_err("pin mismatch");
        assert!(error.contains("not one of the required keys"), "{error}");
        assert!(!error.contains("revoked"), "{error}");
    }

    /// A pinned key that verified but failed policy reports the policy error.
    #[test]
    fn a_pinned_key_policy_failure_is_reported_before_the_pin_mismatch() {
        let pinned = "ML-DSA-87:SHA384:pinned";
        let verified = VerifiedSigners {
            signers: vec![VerifiedSigner {
                key_id: "ML-DSA-87:SHA384:other".to_string(),
                algorithm: crypto::ALGORITHM,
            }],
            policy_failures: vec![PolicyFailure {
                key_id: pinned.to_string(),
                message: format!("key {pinned} is revoked"),
            }],
            signature_error: None,
        };
        let error =
            select_verified_key(&verified, &[pinned.to_string()]).expect_err("policy failure");
        assert!(error.contains("revoked"), "{error}");
        assert!(!error.contains("not one of the required keys"), "{error}");
    }

    /// Nothing verified reports the signature/encoding error, not a pin mismatch.
    #[test]
    fn nothing_verified_reports_the_signature_error() {
        let verified = VerifiedSigners {
            signers: Vec::new(),
            policy_failures: Vec::new(),
            signature_error: Some("invalid signature base64: bad".to_string()),
        };
        let error = select_verified_key(&verified, &["ML-DSA-87:SHA384:pin".to_string()])
            .expect_err("signature error");
        assert!(error.contains("invalid signature base64"), "{error}");
        assert!(!error.contains("required keys"), "{error}");
        let error = select_verified_key(&verified, &[]).expect_err("signature error");
        assert!(error.contains("invalid signature base64"), "{error}");
    }

    /// Verifies the statement round-trips through its canonical bytes.
    #[test]
    fn statement_round_trips() {
        let statement = Statement {
            schema: crate::attestation::attest::STATEMENT_SCHEMA.to_string(),
            algorithms: vec![crypto::ALGORITHM.to_string()],
            subject: super::super::attest::Subject {
                name: "app".to_string(),
                sha256: "abc".to_string(),
                sha384: "def".to_string(),
                size: 3,
            },
            record_b64: dsse::base64_encode(b"record"),
            record_sha256: record::sha256_hex(b"record"),
            record_sha384: record::sha384_hex(b"record"),
            created_at_unix: 1,
        };
        let bytes = statement.canonical_bytes().expect("serialize");
        assert_eq!(Statement::parse(&bytes).expect("parse"), statement);
    }

    /// Builds a syntactically valid statement payload with the given algorithms.
    fn statement_payload(algorithms: serde_json::Value) -> Vec<u8> {
        serde_json::json!({
            "schema": crate::attestation::attest::STATEMENT_SCHEMA,
            "algorithms": algorithms,
            "subject": {"name": "app", "sha256": "abc", "sha384": "def", "size": 3},
            "record_b64": dsse::base64_encode(b"record"),
            "record_sha256": record::sha256_hex(b"record"),
            "record_sha384": record::sha384_hex(b"record"),
            "created_at_unix": 1,
        })
        .to_string()
        .into_bytes()
    }

    /// Rejects a statement that declares no signature algorithms.
    #[test]
    fn statement_parse_rejects_empty_algorithms() {
        let error = Statement::parse(&statement_payload(serde_json::json!([])))
            .expect_err("empty algorithms must fail");
        assert!(error.contains("declares no signature algorithms"), "{error}");
    }

    /// Rejects a statement whose algorithms are not sorted.
    #[test]
    fn statement_parse_rejects_unsorted_algorithms() {
        let error = Statement::parse(&statement_payload(serde_json::json!([
            "SLH-DSA-SHA2-256",
            "ML-DSA-87"
        ])))
        .expect_err("unsorted algorithms must fail");
        assert!(error.contains("must be sorted"), "{error}");
    }

    /// Rejects a statement that repeats an algorithm.
    #[test]
    fn statement_parse_rejects_duplicate_algorithms() {
        let error = Statement::parse(&statement_payload(serde_json::json!([
            "ML-DSA-87",
            "ML-DSA-87"
        ])))
        .expect_err("duplicate algorithms must fail");
        assert!(error.contains("must not repeat"), "{error}");
    }

    /// Rejects a statement that declares an algorithm this verifier cannot check.
    #[test]
    fn statement_parse_rejects_unknown_algorithm() {
        let error = Statement::parse(&statement_payload(serde_json::json!(["Ed25519"])))
            .expect_err("unknown algorithm must fail");
        assert!(error.contains("unsupported attestation algorithm"), "{error}");
    }

    /// Requires a valid signer for every algorithm the statement declares.
    #[test]
    fn declared_algorithm_without_a_signer_is_missing() {
        let declared = vec!["ML-DSA-87".to_string(), "SLH-DSA-SHA2-256".to_string()];
        let signers = vec![VerifiedSigner {
            key_id: "ML-DSA-87:SHA384:abc".to_string(),
            algorithm: crypto::ALGORITHM,
        }];
        assert_eq!(
            missing_declared_algorithms(&declared, &signers),
            vec!["SLH-DSA-SHA2-256".to_string()]
        );
        assert!(missing_declared_algorithms(&declared[..1], &signers).is_empty());
    }

    /// Requires every requested algorithm to be both declared and covered.
    #[test]
    fn required_algorithms_are_all_of_declared_and_covered() {
        let declared = vec!["ML-DSA-87".to_string()];
        let signers = vec![VerifiedSigner {
            key_id: "ML-DSA-87:SHA384:abc".to_string(),
            algorithm: crypto::ALGORITHM,
        }];
        assert!(missing_required_algorithms(
            &["ML-DSA-87".to_string()],
            &declared,
            &signers
        )
        .is_empty());
        assert_eq!(
            missing_required_algorithms(
                &["ML-DSA-87".to_string(), "SLH-DSA-SHA2-256".to_string()],
                &declared,
                &signers
            ),
            vec!["SLH-DSA-SHA2-256".to_string()]
        );
    }
}
