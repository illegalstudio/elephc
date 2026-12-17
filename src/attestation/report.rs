//! Purpose:
//! Renders the human-facing attestation summaries and the one next-action hint
//! printed after every failure: terminal-aware status symbols, digest/id
//! abbreviation, the multi-line verify/sign/keygen summaries and the failure
//! hint classifier.
//!
//! Called from:
//! - `crate::attestation::{cli, attest, verify, external, keygen}` and
//!   `crate::pipeline` when reporting an attestation success or failure.
//!
//! Key details:
//! - Glyphs (`✓`/`✗`/`!`) are used only when the destination stream is a terminal and
//!   `NO_COLOR` is unset or empty; otherwise `OK`/`FAIL`/`WARN` keep captured output plain.
//! - `--json` never uses this module: the machine-readable objects are unchanged.
//! - Digests and key ids abbreviate as the first 8 and last 7 hex characters.
//! - The hint classifier is pure so every failure class can be unit-tested.

use std::io::{self, IsTerminal};
use std::path::Path;

use super::settings::TrustOrigin;
use super::{EXIT_ARTIFACT, EXIT_RECORD, EXIT_SIGNATURE, EXIT_SOURCE};

/// Hint shown when no signing key is configured anywhere.
pub(crate) const MISSING_SIGNING_KEY_HINT: &str =
    "run `elephc attest keygen`, then set [attestation] key in elephc.toml or ELEPHC_SIGNING_KEY";

/// Hint shown when no trusted key is configured anywhere or none verifies.
pub(crate) const MISSING_TRUST_HINT: &str =
    "pass --trust <public.pem>, or configure [attestation] trust / ELEPHC_TRUST; compare ids with `elephc attest key-id <public.pem>`";

/// The trust hint historically embedded in JSON `error` values.
///
/// The machine-readable object is byte-for-byte stable, so this suffix must stay in
/// the JSON message; the human error line strips it and prints the hint separately.
pub(crate) const EMBEDDED_TRUST_HINT: &str =
    "pass --trust <public.pem>, set ELEPHC_TRUST, or add `trust = [\"…\"]` under [attestation] in elephc.toml";

/// Returns the human error line without the JSON-only embedded trust hint.
pub(crate) fn human_message(message: &str) -> &str {
    message
        .strip_suffix(EMBEDDED_TRUST_HINT)
        .and_then(|prefix| prefix.strip_suffix("; "))
        .unwrap_or(message)
}

/// Hint shown when the attestation sidecar is missing or unreadable.
pub(crate) const MISSING_ATTESTATION_HINT: &str =
    "run `elephc attest sign <bin>` or build with `elephc build --sign`";

/// Hint shown when the artifact bytes changed after signing.
pub(crate) const ARTIFACT_MISMATCH_HINT: &str =
    "the binary changed after signing (strip, codesign, notarization?); re-run `elephc attest sign <bin>` on the final bytes";

/// Hint shown when the artifact itself is missing or unreadable.
pub(crate) const MISSING_ARTIFACT_HINT: &str =
    "build the artifact first with `elephc build`, then sign the final bytes with `elephc attest sign`";

/// Hint shown when the embedded or external record is inconsistent.
pub(crate) const RECORD_MISMATCH_HINT: &str =
    "regenerate the record with `elephc build --emit-record`; do not reformat the .build.json bytes before signing";

/// Hint shown when a source or config input differs from the record.
pub(crate) const SOURCE_MISMATCH_HINT: &str =
    "re-run from the exact source tree that was built, or rebuild and re-sign";

/// Hint shown when a retired SHA-256 key id is encountered.
pub(crate) const RETIRED_KEY_ID_HINT: &str =
    "compute the new id with `elephc attest key-id <public.pem>`";

/// Hint shown when a keyring window or revocation policy rejects the signer.
pub(crate) const KEY_POLICY_HINT: &str =
    "pass `--at <when>` to verify inside the keyring window, or update its not_before/not_after/revoked policy";

/// Hint shown when verified signers exist but none matches the `--require-key` pins.
pub(crate) const REQUIRE_KEY_HINT: &str =
    "check the --require-key / [attestation] require_key pins against `elephc attest key-id <public.pem>`";

/// Hint shown when the attestation or statement is malformed for this artifact.
pub(crate) const RESIGN_HINT: &str =
    "re-sign the artifact with `elephc attest sign <bin>` (the statement is malformed or belongs to another build)";

/// Hint shown when declared or required algorithms do not match.
pub(crate) const ALGORITHM_HINT: &str =
    "check the statement's declared algorithms and the --require-algorithm / [attestation] require_algorithm pins";

/// Hint shown when `--sources` names an unreadable directory.
pub(crate) const SOURCES_DIR_HINT: &str =
    "point `--sources` at the source root the build recorded (usually the project directory)";

/// Hint shown when an `--in-toto` destination cannot be written as a statement.
pub(crate) const IN_TOTO_DESTINATION_HINT: &str =
    "choose a different --in-toto path: the destination must be absent or a previous elephc in-toto export that is not one of the attested inputs";

/// Fallback hint for a usage/I/O failure without a more specific class.
pub(crate) const GENERIC_USAGE_HINT: &str =
    "run `elephc attest --help` for the accepted flags and check the named path";

/// One status prefix, independent of whether glyphs are enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    /// The operation succeeded.
    Verified,
    /// The operation failed.
    Failed,
    /// The operation completed with a warning.
    Warning,
}

impl Status {
    /// Returns the ASCII prefix used when glyphs are disabled.
    fn ascii(self) -> &'static str {
        match self {
            Self::Verified => "OK",
            Self::Failed => "FAIL",
            Self::Warning => "WARN",
        }
    }

    /// Returns the Unicode prefix used in an interactive terminal.
    fn glyph(self) -> &'static str {
        match self {
            Self::Verified => "✓",
            Self::Failed => "✗",
            Self::Warning => "!",
        }
    }
}

/// Decides whether one stream should print Unicode status glyphs.
///
/// Glyphs require a terminal and a `NO_COLOR` value that is unset or empty.
pub(crate) fn symbols_enabled(is_terminal: bool, no_color: Option<&str>) -> bool {
    is_terminal && no_color.is_none_or(str::is_empty)
}

/// Returns the status prefix for one stream.
pub(crate) fn status_label(
    status: Status,
    is_terminal: bool,
    no_color: Option<&str>,
) -> &'static str {
    if symbols_enabled(is_terminal, no_color) {
        status.glyph()
    } else {
        status.ascii()
    }
}

/// Returns the current `NO_COLOR` value, keeping an empty value distinct from unset.
fn no_color_env() -> Option<String> {
    std::env::var("NO_COLOR").ok()
}

/// Returns whether stdout should use glyphs.
pub(crate) fn stdout_symbols() -> bool {
    symbols_enabled(io::stdout().is_terminal(), no_color_env().as_deref())
}

/// Returns the status prefix for stdout, honouring the terminal and `NO_COLOR`.
pub(crate) fn stdout_label(status: Status) -> &'static str {
    status_label(status, io::stdout().is_terminal(), no_color_env().as_deref())
}

/// Returns the status prefix for stderr, honouring the terminal and `NO_COLOR`.
pub(crate) fn stderr_label(status: Status) -> &'static str {
    status_label(status, io::stderr().is_terminal(), no_color_env().as_deref())
}

/// Returns the status prefix for an already-decided glyph setting.
fn prefix(status: Status, glyphs: bool) -> &'static str {
    if glyphs {
        status.glyph()
    } else {
        status.ascii()
    }
}

/// Returns whether stderr should use glyphs.
pub(crate) fn stderr_symbols() -> bool {
    symbols_enabled(io::stderr().is_terminal(), no_color_env().as_deref())
}

/// Abbreviates a hex digest as the first 8 and last 7 characters.
///
/// A value no longer than the abbreviation window is returned unchanged.
pub(crate) fn abbreviate(value: &str) -> String {
    if value.chars().count() <= 16 {
        return value.to_string();
    }
    let first: String = value.chars().take(8).collect();
    let last: String = value
        .chars()
        .rev()
        .take(7)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{first}…{last}")
}

/// Abbreviates the hex part of a `ML-DSA-87:SHA384:<hex>` key id.
pub(crate) fn abbreviate_key_id(id: &str) -> String {
    match id.rsplit_once(':') {
        Some((prefix, hex)) => format!("{prefix}:{}", abbreviate(hex)),
        None => abbreviate(id),
    }
}

/// Renders one singular or plural noun count (`1 file`, `2 files`).
fn count_noun(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("{count} {singular}")
    } else {
        format!("{count} {plural}")
    }
}

/// Everything one successful `attest verify` summary needs.
pub(crate) struct VerifiedSummary<'a> {
    /// The binary path as the user named it.
    pub(crate) binary: &'a str,
    /// The algorithms the statement declares, already joined.
    pub(crate) algorithms: &'a str,
    /// The verified signer's key id.
    pub(crate) key_id: &'a str,
    /// The trust file the verifying key came from, when known.
    pub(crate) key_source: Option<&'a Path>,
    /// Which precedence source supplied the trusted-key list.
    pub(crate) trust_origin: &'a TrustOrigin,
    /// The SHA-384 digest of the artifact.
    pub(crate) artifact_sha384: &'a str,
    /// The artifact size in bytes.
    pub(crate) artifact_size: u64,
    /// The record's compiler version.
    pub(crate) compiler_version: &'a str,
    /// The record's target triple label.
    pub(crate) target: &'a str,
    /// The record's emit kind.
    pub(crate) emit: &'a str,
    /// How many source inputs were re-hashed.
    pub(crate) sources_checked: usize,
    /// How many config inputs were re-hashed.
    pub(crate) config_checked: usize,
    /// The `--sources` root, or `None` when sources were not checked.
    pub(crate) sources_root: Option<&'a str>,
}

/// Returns the one-line provenance suffix naming where a verified key came from.
///
/// The trust source is named alongside the key file, so a reader can tell an explicit
/// `--trust` from `ELEPHC_TRUST` or from the invoking project's `elephc.toml`.
fn provenance_suffix(key_source: Option<&Path>, origin: &TrustOrigin) -> String {
    let Some(path) = key_source else {
        return String::new();
    };
    let origin = origin.describe();
    if origin.is_empty() {
        format!(" (from {})", path.display())
    } else {
        format!(" (from {} {origin})", path.display())
    }
}

/// Renders the multi-line `attest verify` success summary.
pub(crate) fn render_verified(summary: &VerifiedSummary<'_>, glyphs: bool) -> String {
    let mut lines = Vec::with_capacity(5);
    lines.push(format!(
        "{} Verified {}",
        prefix(Status::Verified, glyphs),
        summary.binary
    ));
    let source = provenance_suffix(summary.key_source, summary.trust_origin);
    lines.push(format!(
        "  {:<10} {}, key {}{source}",
        "signature",
        summary.algorithms,
        abbreviate_key_id(summary.key_id)
    ));
    lines.push(format!(
        "  {:<10} sha384 {}, {} bytes",
        "artifact",
        abbreviate(summary.artifact_sha384),
        summary.artifact_size
    ));
    lines.push(format!(
        "  {:<10} elephc {}, {}, {}",
        "record", summary.compiler_version, summary.target, summary.emit
    ));
    let sources = match summary.sources_root {
        Some(root) => format!(
            "{} and {} re-hashed under {root}",
            count_noun(summary.sources_checked, "file", "files"),
            count_noun(summary.config_checked, "config", "configs")
        ),
        None => "not checked (pass --sources DIR)".to_string(),
    };
    lines.push(format!("  {:<10} {sources}", "sources"));
    lines.join("\n")
}

/// Everything one successful `attest sign` summary needs.
pub(crate) struct SignedSummary<'a> {
    /// The binary path as the user named it.
    pub(crate) binary: &'a str,
    /// The attestation sidecar path that was written.
    pub(crate) attestation: &'a str,
    /// The signing key id.
    pub(crate) key_id: &'a str,
    /// The SHA-384 digest of the artifact.
    pub(crate) artifact_sha384: &'a str,
    /// The artifact size in bytes.
    pub(crate) artifact_size: u64,
}

/// Renders the multi-line `attest sign` success summary.
pub(crate) fn render_signed(summary: &SignedSummary<'_>, glyphs: bool) -> String {
    [
        format!(
            "{} Attested {}",
            prefix(Status::Verified, glyphs),
            summary.binary
        ),
        format!("  {:<10} {}", "attestation", summary.attestation),
        format!(
            "  {:<10} {}",
            "key",
            abbreviate_key_id(summary.key_id)
        ),
        format!(
            "  {:<10} sha384 {}, {} bytes",
            "artifact",
            abbreviate(summary.artifact_sha384),
            summary.artifact_size
        ),
    ]
    .join("\n")
}

/// Everything one successful `attest verify-statement` summary needs.
pub(crate) struct StatementSummary<'a> {
    /// The statement path as the user named it.
    pub(crate) statement: &'a str,
    /// The algorithm the verifying key reports.
    pub(crate) algorithm: &'a str,
    /// The verifying key id.
    pub(crate) key_id: &'a str,
    /// The trust file the verifying key came from, when known.
    pub(crate) key_source: Option<&'a Path>,
    /// Which precedence source supplied the trusted-key list.
    pub(crate) trust_origin: &'a TrustOrigin,
    /// The SHA-256 digest of the statement bytes.
    pub(crate) statement_sha256: &'a str,
}

/// Renders the multi-line detached-statement verification summary.
pub(crate) fn render_statement_verified(summary: &StatementSummary<'_>, glyphs: bool) -> String {
    let source = provenance_suffix(summary.key_source, summary.trust_origin);
    [
        format!(
            "{} Verified statement {}",
            prefix(Status::Verified, glyphs),
            summary.statement
        ),
        format!(
            "  {:<10} {}, key {}{source}",
            "signature",
            summary.algorithm,
            abbreviate_key_id(summary.key_id)
        ),
        format!(
            "  {:<10} sha256 {}",
            "statement",
            abbreviate(summary.statement_sha256)
        ),
    ]
    .join("\n")
}

/// The size and digests recorded for one source/config input.
pub(crate) struct InputDigests<'a> {
    /// The input size in bytes.
    pub(crate) size: u64,
    /// The SHA-256 digest of the input.
    pub(crate) sha256: &'a str,
    /// The SHA-384 digest, when the record carries one.
    pub(crate) sha384: Option<&'a str>,
}

/// Renders the human artifact-subject mismatch line with abbreviated SHA-384 digests.
///
/// The SHA-256 digest stays out of the human line; the JSON `error` value keeps it.
pub(crate) fn artifact_mismatch(
    expected_size: u64,
    expected_sha384: &str,
    found_size: u64,
    found_sha384: &str,
) -> String {
    format!(
        "artifact does not match the attested subject (expected {expected_size} bytes, sha384 {}; found {found_size} bytes, sha384 {})",
        abbreviate(expected_sha384),
        abbreviate(found_sha384)
    )
}

/// Renders one human source/config mismatch line with abbreviated digests.
pub(crate) fn source_mismatch(
    path: &str,
    expected: &InputDigests<'_>,
    found: &InputDigests<'_>,
) -> String {
    format!(
        "input '{path}' changed (expected {} bytes / {} / {}, found {} bytes / {} / {})",
        expected.size,
        abbreviate(expected.sha256),
        expected.sha384.map_or_else(|| "-".to_string(), abbreviate),
        found.size,
        abbreviate(found.sha256),
        found.sha384.map_or_else(|| "-".to_string(), abbreviate),
    )
}

/// Renders one failure: the message line, the optional detail lines, then the hint.
pub(crate) fn render_failure(
    message: &str,
    hint: &str,
    mismatches: &[String],
    glyphs: bool,
) -> String {
    let mut lines = Vec::with_capacity(mismatches.len() + 2);
    lines.push(format!("{} {message}", prefix(Status::Failed, glyphs)));
    for mismatch in mismatches {
        lines.push(format!("  - {mismatch}"));
    }
    lines.push(format!("hint: {hint}"));
    lines.join("\n")
}

/// Prints one human failure line, its detail lines and exactly one hint line.
pub(crate) fn print_failure(message: &str, hint: &str, mismatches: &[String]) {
    eprintln!(
        "{}",
        render_failure(message, hint, mismatches, stderr_symbols())
    );
}

/// Classifies a verification or signing failure into its next-action hint.
pub(crate) fn hint_for_failure(code: i32, message: &str) -> String {
    if message.contains(super::crypto::LEGACY_KEY_ID_PREFIX) {
        return RETIRED_KEY_ID_HINT.to_string();
    }
    if code == EXIT_RECORD {
        return RECORD_MISMATCH_HINT.to_string();
    }
    let lower = message.to_ascii_lowercase();
    // An in-toto destination refusal is about where the statement would land, not about the
    // attestation that was just verified: name the flag instead of a re-sign.
    if lower.contains("refusing to write the in-toto statement") {
        return IN_TOTO_DESTINATION_HINT.to_string();
    }
    // A malformed statement, an unsupported schema or an undecodable signature is a re-sign,
    // not a missing trust root.
    if lower.contains("invalid attestation statement json")
        || lower.contains("unsupported attestation schema")
        || lower.contains("invalid signature base64")
    {
        return RESIGN_HINT.to_string();
    }
    // A `--require-key` mismatch names the verified signers, which is more actionable than
    // an unrelated revoked/expired candidate: report the pin mismatch first.
    if lower.contains("not one of the required keys") {
        return REQUIRE_KEY_HINT.to_string();
    }
    if lower.contains("revoked")
        || lower.contains("not valid before")
        || lower.contains("expired")
    {
        return KEY_POLICY_HINT.to_string();
    }
    if lower.contains("no signing key") {
        return MISSING_SIGNING_KEY_HINT.to_string();
    }
    if lower.contains("algorithm") {
        return ALGORITHM_HINT.to_string();
    }
    if lower.contains("envelope") || lower.contains("payload") {
        return RESIGN_HINT.to_string();
    }
    if lower.contains("cannot read artifact") {
        return MISSING_ARTIFACT_HINT.to_string();
    }
    if lower.contains("attestation")
        && (lower.contains("cannot read")
            || lower.contains("no such file")
            || lower.contains("not found"))
    {
        return MISSING_ATTESTATION_HINT.to_string();
    }
    match code {
        EXIT_ARTIFACT => ARTIFACT_MISMATCH_HINT.to_string(),
        EXIT_SOURCE => SOURCE_MISMATCH_HINT.to_string(),
        EXIT_SIGNATURE => MISSING_TRUST_HINT.to_string(),
        _ if lower.contains("trust") || lower.contains("public key") => {
            MISSING_TRUST_HINT.to_string()
        }
        _ if lower.contains("--sources") || lower.contains("source root") => {
            SOURCES_DIR_HINT.to_string()
        }
        _ => GENERIC_USAGE_HINT.to_string(),
    }
}

/// Classifies a signing-key preflight failure, naming the key file when known.
pub(crate) fn hint_for_key_failure(code: i32, message: &str, path: Option<&Path>) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("permissions") || lower.contains("chmod") {
        let path = path.map_or_else(
            || "<path>".to_string(),
            |path| path.display().to_string(),
        );
        return format!(
            "chmod 600 '{path}' (or pass `--allow-insecure-key-permissions` for a read-only CI mount)"
        );
    }
    if lower.contains("cannot load private key") || lower.contains("pkcs8") {
        return "regenerate the pair with `elephc attest keygen`, or point the key at a PKCS#8 ML-DSA-87 private key".to_string();
    }
    if lower.contains("cannot read private key") {
        return "check that the key path exists, or set ELEPHC_SIGNING_KEY / [attestation] key".to_string();
    }
    hint_for_failure(code, message)
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the symbol/ASCII decision, digest and key-id abbreviation, the summary
    //! shapes and the failure-to-hint classifier.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;

    /// Returns a 96-character hex digest with a recognisable head and tail.
    fn digest() -> String {
        format!("31b7d4e7{}5158f27", "a".repeat(81))
    }

    /// Glyphs require a terminal and an unset or empty `NO_COLOR`.
    #[test]
    fn symbols_need_a_terminal_and_no_color() {
        assert_eq!(status_label(Status::Verified, true, None), "✓");
        assert_eq!(status_label(Status::Verified, true, Some("")), "✓");
        assert_eq!(status_label(Status::Verified, true, Some("1")), "OK");
        assert_eq!(status_label(Status::Verified, false, None), "OK");
        assert_eq!(status_label(Status::Failed, false, None), "FAIL");
        assert_eq!(status_label(Status::Warning, false, Some("1")), "WARN");
        assert_eq!(status_label(Status::Warning, true, None), "!");
    }

    /// The human artifact mismatch shows abbreviated SHA-384 digests only.
    #[test]
    fn artifact_mismatch_abbreviates_sha384_only() {
        let found = format!("6174bc7e{}{}", "b".repeat(81), "08576bd");
        let text = artifact_mismatch(158_456, &digest(), 158_457, &found);
        assert_eq!(
            text,
            "artifact does not match the attested subject (expected 158456 bytes, sha384 31b7d4e7…5158f27; found 158457 bytes, sha384 6174bc7e…08576bd)"
        );
        assert!(!text.contains("sha256"), "{text}");
    }

    /// The human source mismatch abbreviates every digest it prints.
    #[test]
    fn source_mismatch_abbreviates_every_digest() {
        let expected = InputDigests {
            size: 19,
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            sha384: Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        };
        let found = InputDigests {
            size: 20,
            sha256: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            sha384: Some("dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"),
        };
        let text = source_mismatch("main.php", &expected, &found);
        assert_eq!(
            text,
            "input 'main.php' changed (expected 19 bytes / aaaaaaaa…aaaaaaa / bbbbbbbb…bbbbbbb, found 20 bytes / cccccccc…ccccccc / dddddddd…ddddddd)"
        );
    }

    /// Abbreviation keeps the first 8 and last 7 characters of a long digest.
    #[test]
    fn digests_abbreviate_to_head_and_tail() {
        assert_eq!(abbreviate(&digest()), "31b7d4e7…5158f27");
        assert_eq!(abbreviate("short"), "short");
        assert_eq!(
            abbreviate_key_id("ML-DSA-87:SHA384:31b7d4e7aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa5158f27"),
            "ML-DSA-87:SHA384:31b7d4e7…5158f27"
        );
        assert_eq!(abbreviate_key_id("opaque"), "opaque");
    }

    /// The verified-with-sources summary is stable and names the trust file.
    #[test]
    fn verified_summary_lists_every_section() {
        let text = render_verified(
            &VerifiedSummary {
                binary: "main",
                algorithms: "ML-DSA-87",
                key_id: "ML-DSA-87:SHA384:31b7d4e7aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa5158f27",
                key_source: Some(Path::new("release.pub")),
                trust_origin: &TrustOrigin::CommandLine,
                artifact_sha384: &digest(),
                artifact_size: 123_456,
                compiler_version: "0.27.11",
                target: "macos-aarch64",
                emit: "executable",
                sources_checked: 2,
                config_checked: 1,
                sources_root: Some("."),
            },
            false,
        );
        assert_eq!(
            text,
            "OK Verified main\n  signature  ML-DSA-87, key ML-DSA-87:SHA384:31b7d4e7…5158f27 (from release.pub via --trust)\n  artifact   sha384 31b7d4e7…5158f27, 123456 bytes\n  record     elephc 0.27.11, macos-aarch64, executable\n  sources    2 files and 1 config re-hashed under ."
        );
    }

    /// Without `--sources` the summary says the sources were not checked.
    #[test]
    fn verified_summary_reports_unchecked_sources() {
        let text = render_verified(
            &VerifiedSummary {
                binary: "main",
                algorithms: "ML-DSA-87",
                key_id: "ML-DSA-87:SHA384:abc",
                key_source: None,
                trust_origin: &TrustOrigin::Unconfigured,
                artifact_sha384: "abc",
                artifact_size: 1,
                compiler_version: "0.27.11",
                target: "linux-x86_64",
                emit: "executable",
                sources_checked: 0,
                config_checked: 0,
                sources_root: None,
            },
            true,
        );
        assert!(text.starts_with("✓ Verified main\n"), "{text}");
        assert!(
            text.contains("  sources    not checked (pass --sources DIR)"),
            "{text}"
        );
    }

    /// The project manifest that supplied trust is named in the summary.
    #[test]
    fn verified_summary_names_the_config_trust_source() {
        let manifest = Path::new("/project/elephc.toml");
        let text = render_verified(
            &VerifiedSummary {
                binary: "main",
                algorithms: "ML-DSA-87",
                key_id: "ML-DSA-87:SHA384:abc",
                key_source: Some(Path::new("/project/release.pub")),
                trust_origin: &TrustOrigin::Project(manifest.to_path_buf()),
                artifact_sha384: "abc",
                artifact_size: 1,
                compiler_version: "0.27.11",
                target: "linux-x86_64",
                emit: "executable",
                sources_checked: 0,
                config_checked: 0,
                sources_root: None,
            },
            false,
        );
        assert!(
            text.contains("(from /project/release.pub via elephc.toml /project/elephc.toml)"),
            "{text}"
        );
    }

    /// The statement summary names the trust source on its signature line.
    #[test]
    fn statement_summary_names_the_trust_source() {
        let text = render_statement_verified(
            &StatementSummary {
                statement: "statement.json",
                algorithm: "ML-DSA-87",
                key_id: "ML-DSA-87:SHA384:abc",
                key_source: Some(Path::new("release.pub")),
                trust_origin: &TrustOrigin::Environment,
                statement_sha256: "abc",
            },
            false,
        );
        assert!(
            text.contains("key ML-DSA-87:SHA384:abc (from release.pub via ELEPHC_TRUST)"),
            "{text}"
        );
    }

    /// The failure rendering keeps the detail list between the message and the hint.
    #[test]
    fn failure_rendering_ends_with_one_hint() {
        let text = render_failure(
            "source inputs differ from the record",
            "re-run from the exact source tree",
            &["input 'main.php' changed".to_string()],
            false,
        );
        assert_eq!(
            text,
            "FAIL source inputs differ from the record\n  - input 'main.php' changed\nhint: re-run from the exact source tree"
        );
        assert_eq!(text.matches("hint:").count(), 1);
    }

    /// The JSON-only trust suffix is removed from the human error line.
    #[test]
    fn human_message_strips_the_json_trust_suffix() {
        let full = format!("at least one --trust is required; {EMBEDDED_TRUST_HINT}");
        assert_eq!(human_message(&full), "at least one --trust is required");
        assert_eq!(human_message("cannot read attestation"), "cannot read attestation");
    }

    /// Every documented failure class maps to its next action.
    #[test]
    fn failure_classes_map_to_hints() {
        assert_eq!(
            hint_for_failure(1, "key id 'ML-DSA-87:SHA256:deadbeef' uses the retired prefix"),
            RETIRED_KEY_ID_HINT
        );
        assert_eq!(
            hint_for_failure(
                3,
                "record SHA-256/SHA-384 does not match the embedded record bytes"
            ),
            RECORD_MISMATCH_HINT
        );
        assert_eq!(
            hint_for_failure(2, "artifact sha256 abc does not match"),
            ARTIFACT_MISMATCH_HINT
        );
        assert_eq!(
            hint_for_failure(5, "cannot read statement 's.json': No such file"),
            GENERIC_USAGE_HINT
        );
        assert_eq!(
            hint_for_failure(1, "key ML-DSA-87:SHA384:abc expired at 1"),
            KEY_POLICY_HINT
        );
        assert_eq!(
            hint_for_failure(
                1,
                "verified key(s) ML-DSA-87:SHA384:abc are not one of the required keys: \
                 ML-DSA-87:SHA384:def"
            ),
            REQUIRE_KEY_HINT
        );
        assert_eq!(
            hint_for_failure(1, "key ML-DSA-87:SHA384:abc is revoked"),
            KEY_POLICY_HINT
        );
        assert_eq!(
            hint_for_failure(2, "artifact does not match the attested subject"),
            ARTIFACT_MISMATCH_HINT
        );
        assert_eq!(
            hint_for_failure(3, "external --record bytes differ from the embedded record"),
            RECORD_MISMATCH_HINT
        );
        assert_eq!(
            hint_for_failure(4, "source inputs differ from the record"),
            SOURCE_MISMATCH_HINT
        );
        assert_eq!(
            hint_for_failure(1, "no provided public key verifies this attestation"),
            MISSING_TRUST_HINT
        );
        assert_eq!(
            hint_for_failure(5, "at least one --trust is required"),
            MISSING_TRUST_HINT
        );
        assert_eq!(
            hint_for_failure(5, "cannot read attestation 'main.attest.json': No such file"),
            MISSING_ATTESTATION_HINT
        );
        assert_eq!(
            hint_for_failure(5, "cannot read artifact 'main': No such file"),
            MISSING_ARTIFACT_HINT
        );
        assert_eq!(
            hint_for_failure(5, "no signing key is configured"),
            MISSING_SIGNING_KEY_HINT
        );
        assert_eq!(
            hint_for_failure(5, "cannot canonicalize --sources 'nope'"),
            SOURCES_DIR_HINT
        );
        assert_eq!(
            hint_for_failure(1, "invalid attestation envelope: bad json"),
            RESIGN_HINT
        );
        assert_eq!(
            hint_for_failure(1, "required algorithm(s) are not declared: Ed25519"),
            ALGORITHM_HINT
        );
        assert_eq!(
            hint_for_failure(5, "unknown attestation file role"),
            GENERIC_USAGE_HINT
        );
        assert_eq!(
            hint_for_failure(
                1,
                "invalid attestation statement JSON: expected value at line 1 column 1"
            ),
            RESIGN_HINT
        );
        assert_eq!(
            hint_for_failure(
                1,
                "unsupported attestation schema 'elephc.attestation/v2'; expected \
                 'elephc.attestation/v3'"
            ),
            RESIGN_HINT
        );
        assert_eq!(
            hint_for_failure(1, "invalid signature base64: invalid symbol 33, offset 0"),
            RESIGN_HINT
        );
        assert_eq!(
            hint_for_failure(
                5,
                "refusing to write the in-toto statement 'statement.json': it exists and is \
                 not a regular file; choose a different --in-toto path"
            ),
            IN_TOTO_DESTINATION_HINT
        );
    }

    /// A key permission failure names the path and the CI override.
    #[test]
    fn key_permission_hints_name_the_path() {
        let hint = hint_for_key_failure(
            1,
            "private key 'keys/build.key' has permissions 644",
            Some(Path::new("keys/build.key")),
        );
        assert!(hint.starts_with("chmod 600 'keys/build.key'"), "{hint}");
        assert!(hint.contains("--allow-insecure-key-permissions"), "{hint}");
    }
}
