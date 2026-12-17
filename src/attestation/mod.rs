//! Purpose:
//! Owns signed build attestations: deterministic input records, DSSE envelopes,
//! ML-DSA-87 key generation/signing/verification, and the `elephc attest`
//! command family (`keygen`, `sign`, `verify`, `verify-statement`, `key-id`).
//!
//! Called from:
//! - `crate::entry` for the `attest` command family.
//! - `crate::pipeline` when `build --emit-record` is requested.
//!
//! Key details:
//! - A record describes inputs only; the final artifact digest belongs to the
//!   attestation subject, so post-strip/post-codesign bytes can be signed.
//! - Record bytes are canonical and opaque (`record_b64`); verification never
//!   re-canonicalizes them.
//! - Normal builds never hash sources and never write a sidecar.

pub(crate) mod attest;
pub(crate) mod cli;
pub(crate) mod crypto;
pub(crate) mod dsse;
pub(crate) mod external;
pub(crate) mod input;
pub(crate) mod input_hash;
pub(crate) mod keygen;
pub(crate) mod keyring;
pub(crate) mod location;
pub(crate) mod record;
pub(crate) mod report;
pub(crate) mod settings;
pub(crate) mod verify;

/// Verification accepted the artifact and every requested check.
pub(crate) const EXIT_OK: i32 = 0;
/// Signature, key trust, `--require-key` or malformed attestation failure.
pub(crate) const EXIT_SIGNATURE: i32 = 1;
/// The artifact bytes no longer match the attested subject.
pub(crate) const EXIT_ARTIFACT: i32 = 2;
/// The record is malformed, non-canonical, or inconsistent with its digest.
pub(crate) const EXIT_RECORD: i32 = 3;
/// A source or config input differs from the attested record.
pub(crate) const EXIT_SOURCE: i32 = 4;
/// Usage, I/O, or an unreadable key/file.
pub(crate) const EXIT_USAGE: i32 = 5;
