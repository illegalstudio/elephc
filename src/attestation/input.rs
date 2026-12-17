//! Purpose:
//! One read path for every file the attestation commands consume: artifacts,
//! attestations, statements, signatures, records, trust files, keyring keys and private keys.
//!
//! Called from:
//! - `crate::attestation::{attest, crypto, external, keygen, keyring, verify}`.
//!
//! Key details:
//! - On Unix the file is opened with `O_NONBLOCK`, so a FIFO named where a regular input is
//!   expected cannot block the command waiting for a writer; the handle's `fstat` must then
//!   report a regular file before anything is read.
//! - Inputs are named by the user, so symbolic links are followed. The regular-file decision
//!   comes from the OPENED handle, not a separate path inspection, so a swap between check and
//!   read cannot change what was approved.
//! - Metadata reads that grow with the project are bounded by [`MAX_INPUT_FILE_BYTES`], which
//!   is deliberately generous: elephc's own in-toto export embeds the record as base64, so the
//!   cap only needs to refuse an arbitrary unrelated file, not limit legitimate exports.
//! - An attestation sidecar is bounded by its own larger [`MAX_ATTESTATION_FILE_BYTES`], derived
//!   at compile time from [`MAX_INPUT_FILE_BYTES`]: its DSSE payload is the base64 statement that
//!   itself carries the base64 record, so a maximum record is encoded twice.
//! - The detached `--in-toto` statement embeds the record once and shares that larger cap; a
//!   detached ML-DSA-87 signature is a fixed-size blob and gets its own small
//!   [`MAX_SIGNATURE_FILE_BYTES`].
//! - Artifacts and recorded sources stay unbounded: a native binary and the project's own
//!   sources are hashed in full, so neither has an elephc-side size limit.

use std::fs;
use std::io::{self, Read};
use std::path::Path;

use zeroize::Zeroizing;

/// The largest metadata file (record, previous export, attestation destination) elephc reads.
///
/// The previous 1 MiB cap could refuse elephc's own in-toto export: `record_b64` grows with
/// the number of recorded sources and config files, and a large project can exceed a megabyte
/// while still being a perfectly valid export. 64 MiB is far above any realistic record while
/// still bounding a read of an arbitrary file that was named by mistake or planted.
///
/// Artifacts and detached statements are NOT bounded by this: a native binary can be
/// arbitrarily large and is read in full to hash it.
pub(crate) const MAX_INPUT_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// The largest attestation sidecar (or previous in-toto export) elephc reads.
///
/// The DSSE payload is the statement encoded as base64, and the statement itself embeds the
/// canonical record as base64 in `record_b64`. A record elephc writes is bounded by
/// [`MAX_INPUT_FILE_BYTES`], so the sidecar size is a double base64 encoding of that record:
///
/// ```text
/// statement = base64(MAX_INPUT_FILE_BYTES) + STATEMENT_JSON_OVERHEAD_BYTES
/// sidecar   = base64(statement)            + ENVELOPE_JSON_OVERHEAD_BYTES
/// ```
///
/// The constant is derived from [`MAX_INPUT_FILE_BYTES`] instead of being a second
/// hand-maintained number, so a maximum-size record can never produce an envelope elephc
/// refuses to read back. The previous one-layer cap (`MAX_INPUT_FILE_BYTES / 3 * 4` + 1 MiB,
/// about 86 MiB) sat below the ~114 MiB a maximum record needs and made elephc reject its own
/// attestation. Real records are many orders of magnitude smaller; this limit only needs to
/// refuse an unrelated file that was named by mistake or planted, not bound a project.
pub(crate) const MAX_ATTESTATION_FILE_BYTES: u64 = base64_encoded_len(
    base64_encoded_len(MAX_INPUT_FILE_BYTES) + STATEMENT_JSON_OVERHEAD_BYTES,
) + ENVELOPE_JSON_OVERHEAD_BYTES;

/// The largest detached in-toto statement `attest verify-statement` reads.
///
/// The detached statement is not itself base64-encoded, but it still embeds the canonical
/// record as base64 in `record_b64`, so a maximum record fits in
/// `base64_encoded_len(MAX_INPUT_FILE_BYTES) + STATEMENT_JSON_OVERHEAD_BYTES`. That is below
/// the double-encoded sidecar cap, and sharing the single larger cap keeps every attestation
/// input on one boundary instead of adding a third near-identical limit.
pub(crate) const MAX_STATEMENT_FILE_BYTES: u64 = MAX_ATTESTATION_FILE_BYTES;

/// The largest detached ML-DSA-87 signature `attest verify-statement` reads.
///
/// The accepted encoding is the raw FIPS 204 signature, and an ML-DSA-87 signature is 4627
/// bytes. 16 KiB leaves a wide margin for a base64 or whitespace-decorated file some external
/// tooling might write, while still refusing an unrelated file planted at the `--signature`
/// path.
pub(crate) const MAX_SIGNATURE_FILE_BYTES: u64 = 16 * 1024;

/// The JSON fields of a statement, excluding `record_b64`.
///
/// Covers the schema, the algorithm list, the subject name (an artifact file name that may be
/// JSON-escaped), the three hex digests, the size, the timestamp and the object separators.
/// 8 KiB is far above the real bound, which is what a refusal-only limit needs.
const STATEMENT_JSON_OVERHEAD_BYTES: u64 = 8 * 1024;

/// The DSSE envelope fields, excluding the base64 payload.
///
/// Covers `payloadType`, the pretty-printed JSON separators, and one signature entry whose
/// base64 `sig` is already 6172 bytes for an ML-DSA-87 signature. 16 KiB is far above the real
/// bound.
const ENVELOPE_JSON_OVERHEAD_BYTES: u64 = 16 * 1024;

/// Returns the length of `bytes` encoded as standard padded base64: `4 * ceil(bytes / 3)`.
///
/// A `const fn` so the attestation caps above are compile-time constants whose derivation is
/// visible in the type system rather than in a comment.
const fn base64_encoded_len(bytes: u64) -> u64 {
    (bytes + 2) / 3 * 4
}

/// Opens one input and requires the handle to be a regular file.
///
/// On Unix `O_NONBLOCK` keeps a FIFO from blocking the open; the `fstat` taken afterwards is
/// the object that was actually opened. Other platforms have no FIFO to block on and no
/// `O_NONBLOCK`, so the metadata check alone decides.
fn open_regular(path: &Path) -> io::Result<fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;

        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        require_regular(&file, path)?;
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        let file = fs::File::open(path)?;
        require_regular(&file, path)?;
        Ok(file)
    }
}

/// Opens one input without following a final-component symbolic link.
///
/// `O_NOFOLLOW` makes a link planted at the path fail with `ELOOP`; `O_NONBLOCK` keeps the
/// same FIFO protection as [`open_regular`]. The handle must still be a regular file.
fn open_no_follow(path: &Path) -> io::Result<fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;

        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path)?;
        require_regular(&file, path)?;
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        open_regular(path)
    }
}

/// Rejects an opened handle that is not a regular file.
///
/// The diagnostic names the offending path so callers can prefix their own context without
/// losing which input was the special file.
fn require_regular(file: &fs::File, path: &Path) -> io::Result<()> {
    if file.metadata()?.file_type().is_file() {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("'{}' is not a regular file", path.display()),
    ))
}

/// Reads one regular input in full.
///
/// Used for artifacts and detached statements, whose size is not bounded by elephc.
pub(crate) fn read_regular(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = open_regular(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Reads one metadata input, refusing a file larger than [`MAX_INPUT_FILE_BYTES`].
///
/// The size is taken from the opened handle, and the read itself is capped one byte past the
/// limit so a file that grows after the `fstat` is still refused instead of truncated.
pub(crate) fn read_regular_limited(path: &Path) -> io::Result<Vec<u8>> {
    read_limited(open_regular(path)?, path, MAX_INPUT_FILE_BYTES)
}

/// Reads one metadata input without following a final-component symbolic link.
///
/// Used by the build record, which is refused through a link: `O_NOFOLLOW` on Unix keeps a
/// link swapped in after the caller's inspection from being followed.
pub(crate) fn read_regular_no_follow_limited(path: &Path) -> io::Result<Vec<u8>> {
    read_limited(open_no_follow(path)?, path, MAX_INPUT_FILE_BYTES)
}

/// Reads one attestation sidecar, refusing a file larger than
/// [`MAX_ATTESTATION_FILE_BYTES`].
///
/// Used for the default or `--attestation` envelope and for an existing `--in-toto`
/// destination, both of which embed the base64 record.
pub(crate) fn read_regular_attestation(path: &Path) -> io::Result<Vec<u8>> {
    read_limited(open_regular(path)?, path, MAX_ATTESTATION_FILE_BYTES)
}

/// Reads one detached statement, refusing a file larger than [`MAX_STATEMENT_FILE_BYTES`].
///
/// Used by `attest verify-statement` for the exported in-toto statement, whose
/// `record_b64` field carries the record as base64.
pub(crate) fn read_regular_statement(path: &Path) -> io::Result<Vec<u8>> {
    read_limited(open_regular(path)?, path, MAX_STATEMENT_FILE_BYTES)
}

/// Reads one detached ML-DSA-87 signature, refusing a file larger than
/// [`MAX_SIGNATURE_FILE_BYTES`].
///
/// The signature is a fixed-size 4627-byte blob, so the cap can be small enough to refuse an
/// unrelated file without risking a legitimate signature.
pub(crate) fn read_regular_signature(path: &Path) -> io::Result<Vec<u8>> {
    read_limited(open_regular(path)?, path, MAX_SIGNATURE_FILE_BYTES)
}

/// Reads one open metadata input, refusing more than `cap` bytes.
///
/// The buffer is preallocated from the `fstat` size, so a read of a normal file does not
/// reallocate; the `take(cap + 1)` bound still refuses a file that grew after that `fstat`.
fn read_limited(file: fs::File, path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    let size = require_size(&file, path, cap)?;
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(too_large(path, bytes.len() as u64, cap));
    }
    Ok(bytes)
}

/// Refuses an opened input whose inspected size is larger than `cap`.
fn require_size(file: &fs::File, path: &Path, cap: u64) -> io::Result<u64> {
    let size = file.metadata()?.len();
    if size > cap {
        return Err(too_large(path, size, cap));
    }
    Ok(size)
}

/// Reads one regular text input (a trust file, keyring or public key).
///
/// Bounded by [`MAX_INPUT_FILE_BYTES`]: a key or keyring is a few kilobytes at most, so the
/// cap only refuses an unrelated file planted at the path.
pub(crate) fn read_regular_string(path: &Path) -> io::Result<String> {
    let bytes = read_regular_limited(path)?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// Reads one private key as text that is zeroized when it is dropped.
///
/// The byte buffer is preallocated from the opened handle's `fstat` size plus one byte, so a
/// normal read does not reallocate intermediate copies; a file that grew past that size can
/// still reallocate while it is read, up to [`MAX_INPUT_FILE_BYTES`]. Only the final buffer
/// and the returned string are zeroized: an intermediate buffer released by a reallocation
/// is left to the allocator.
pub(crate) fn read_regular_secret(path: &Path) -> io::Result<Zeroizing<String>> {
    let file = open_regular(path)?;
    let size = require_size(&file, path, MAX_INPUT_FILE_BYTES)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(size as usize + 1));
    file.take(MAX_INPUT_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INPUT_FILE_BYTES {
        return Err(too_large(path, bytes.len() as u64, MAX_INPUT_FILE_BYTES));
    }
    let text = std::str::from_utf8(bytes.as_slice())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(Zeroizing::new(text.to_string()))
}

/// Builds the refusal for a metadata file past its cap.
fn too_large(path: &Path, size: u64, cap: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "'{}' is {size} bytes, larger than the {cap}-byte limit for an attestation input",
            path.display()
        ),
    )
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the regular-file requirement, the shared size caps and the FIFO non-blocking read.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Oversize fixtures are sparse files (`File::set_len`), never real gigabyte writes.
    //! - The metadata cap covers records, trust files, keyrings and key PEMs; an attestation
    //!   sidecar and a detached statement have their own base64-record cap, and a detached
    //!   signature has a small fixed cap.
    //! - The cap derivation is asserted arithmetically, never by materializing a maximum
    //!   record.
    //! - The FIFO case is Unix-only and must return instead of waiting for a writer.

    use super::*;
    use std::path::PathBuf;

    /// Returns a process-unique scratch directory for one input test.
    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "elephc_attestation_input_{}_{}",
            label,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch directory");
        dir
    }

    /// A sparse file past the cap is refused with the path and the cap in the message.
    #[test]
    fn an_oversized_metadata_input_is_refused() {
        let dir = scratch("oversized");
        let path = dir.join("record.json");
        let file = fs::File::create(&path).expect("create the sparse fixture");
        file.set_len(MAX_INPUT_FILE_BYTES + 1)
            .expect("extend the sparse fixture");
        drop(file);

        let error = read_regular_limited(&path).expect_err("an oversized file must be refused");
        let message = error.to_string();
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(
            message.contains(&MAX_INPUT_FILE_BYTES.to_string()),
            "{message}"
        );
        assert!(message.contains("larger than"), "{message}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// An attestation sidecar uses its own larger double-encoded cap.
    #[test]
    fn an_oversized_attestation_is_refused_with_the_attestation_cap() {
        let dir = scratch("oversized-attestation");
        let path = dir.join("main.attest.json");
        let file = fs::File::create(&path).expect("create the sparse fixture");
        file.set_len(MAX_ATTESTATION_FILE_BYTES + 1)
            .expect("extend the sparse fixture");
        drop(file);

        let error = read_regular_attestation(&path)
            .expect_err("an oversized attestation must be refused");
        let message = error.to_string();
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(
            message.contains(&MAX_ATTESTATION_FILE_BYTES.to_string()),
            "{message}"
        );
        assert!(
            MAX_ATTESTATION_FILE_BYTES > MAX_INPUT_FILE_BYTES,
            "the sidecar cap must leave room for the base64 statement"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The base64 helper is exactly `4 * ceil(bytes / 3)` for every remainder.
    #[test]
    fn the_base64_length_helper_matches_the_formula() {
        assert_eq!(base64_encoded_len(0), 0);
        assert_eq!(base64_encoded_len(1), 4);
        assert_eq!(base64_encoded_len(2), 4);
        assert_eq!(base64_encoded_len(3), 4);
        assert_eq!(base64_encoded_len(4), 8);
        assert_eq!(base64_encoded_len(MAX_INPUT_FILE_BYTES), 89_478_488);
    }

    /// The sidecar cap admits an envelope for a record exactly at the metadata cap, computed
    /// as two base64 layers plus their JSON overhead — never by materializing the record.
    #[test]
    fn the_sidecar_cap_admits_a_double_encoded_maximum_record() {
        let statement =
            base64_encoded_len(MAX_INPUT_FILE_BYTES) + STATEMENT_JSON_OVERHEAD_BYTES;
        let envelope = base64_encoded_len(statement) + ENVELOPE_JSON_OVERHEAD_BYTES;
        assert!(
            envelope <= MAX_ATTESTATION_FILE_BYTES,
            "a maximum record needs {envelope} bytes but the cap is {MAX_ATTESTATION_FILE_BYTES}"
        );
        assert_eq!(envelope, MAX_ATTESTATION_FILE_BYTES);

        // The single-layer cap elephc used before this derivation would have refused the
        // envelope it had just written; that is the regression this cap fixes.
        let one_layer = MAX_INPUT_FILE_BYTES / 3 * 4 + 1024 * 1024;
        assert!(
            one_layer < envelope,
            "the old one-layer cap {one_layer} must not admit {envelope}"
        );
    }

    /// The detached statement embeds the record once, so it fits below the sidecar cap.
    #[test]
    fn the_statement_cap_admits_a_single_encoded_maximum_record() {
        let statement =
            base64_encoded_len(MAX_INPUT_FILE_BYTES) + STATEMENT_JSON_OVERHEAD_BYTES;
        assert!(statement <= MAX_STATEMENT_FILE_BYTES, "{statement}");
        assert_eq!(MAX_STATEMENT_FILE_BYTES, MAX_ATTESTATION_FILE_BYTES);
    }

    /// A detached statement past the statement cap is refused with the path and the cap.
    #[test]
    fn an_oversized_detached_statement_is_refused() {
        let dir = scratch("oversized-statement");
        let path = dir.join("statement.json");
        let file = fs::File::create(&path).expect("create the sparse fixture");
        file.set_len(MAX_STATEMENT_FILE_BYTES + 1)
            .expect("extend the sparse fixture");
        drop(file);

        let error =
            read_regular_statement(&path).expect_err("an oversized statement must be refused");
        let message = error.to_string();
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(
            message.contains(&MAX_STATEMENT_FILE_BYTES.to_string()),
            "{message}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A detached signature past the small fixed cap is refused with the path and the cap.
    #[test]
    fn an_oversized_detached_signature_is_refused() {
        let dir = scratch("oversized-signature");
        let path = dir.join("statement.sig");
        let file = fs::File::create(&path).expect("create the sparse fixture");
        file.set_len(MAX_SIGNATURE_FILE_BYTES + 1)
            .expect("extend the sparse fixture");
        drop(file);

        let error =
            read_regular_signature(&path).expect_err("an oversized signature must be refused");
        let message = error.to_string();
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(
            message.contains(&MAX_SIGNATURE_FILE_BYTES.to_string()),
            "{message}"
        );
        assert!(
            MAX_SIGNATURE_FILE_BYTES < MAX_INPUT_FILE_BYTES,
            "a signature cap must be far below a metadata cap"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The metadata cap also governs trust-style text reads and private-key reads.
    #[test]
    fn text_and_secret_reads_share_the_metadata_cap() {
        let dir = scratch("oversized-text");
        let keyring = dir.join("keys.toml");
        let secret = dir.join("build.key");
        for path in [&keyring, &secret] {
            let file = fs::File::create(path).expect("create the sparse fixture");
            file.set_len(MAX_INPUT_FILE_BYTES + 1)
                .expect("extend the sparse fixture");
            drop(file);
        }

        let text_error =
            read_regular_string(&keyring).expect_err("an oversized keyring must be refused");
        assert!(
            text_error
                .to_string()
                .contains(&MAX_INPUT_FILE_BYTES.to_string()),
            "{text_error}"
        );
        let secret_error =
            read_regular_secret(&secret).expect_err("an oversized private key must be refused");
        assert!(
            secret_error
                .to_string()
                .contains(&MAX_INPUT_FILE_BYTES.to_string()),
            "{secret_error}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The bounded secret read returns exact UTF-8 text and rejects non-UTF-8 bytes.
    #[test]
    fn the_secret_read_returns_text_and_rejects_binary() {
        let dir = scratch("secret-text");
        let path = dir.join("build.key");
        let pem = "-----BEGIN PRIVATE KEY-----\nnot really a key\n-----END PRIVATE KEY-----\n";
        fs::write(&path, pem).expect("write the text fixture");
        let text = read_regular_secret(&path).expect("a UTF-8 secret must be read");
        assert_eq!(text.as_str(), pem);

        let binary = dir.join("binary.key");
        fs::write(&binary, [0xff, 0xfe, 0x00]).expect("write the binary fixture");
        let error = read_regular_secret(&binary).expect_err("non-UTF-8 must be refused");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A directory named where a file input is expected is refused as non-regular.
    #[test]
    fn a_directory_input_is_refused_as_non_regular() {
        let dir = scratch("directory");
        let path = dir.join("attestation.json");
        fs::create_dir(&path).expect("create the directory fixture");
        let error = read_regular(&path).expect_err("a directory must be refused");
        #[cfg(unix)]
        assert!(error.to_string().contains("not a regular file"), "{error}");
        #[cfg(not(unix))]
        let _ = error;
        let _ = fs::remove_dir_all(&dir);
    }

    /// A FIFO is refused as non-regular instead of blocking for a writer.
    #[cfg(unix)]
    #[test]
    fn a_fifo_input_returns_instead_of_blocking() {
        let dir = scratch("fifo");
        let path = dir.join("artifact");
        let created = std::process::Command::new("mkfifo")
            .arg(&path)
            .output()
            .expect("run mkfifo");
        assert!(
            created.status.success(),
            "mkfifo failed: {}",
            String::from_utf8_lossy(&created.stderr)
        );
        let error = read_regular(&path).expect_err("a FIFO must be refused");
        assert!(error.to_string().contains("not a regular file"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }
}
