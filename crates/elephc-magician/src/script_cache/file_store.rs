//! Purpose:
//! The on-disk half of `opcache.file_cache`: stores a script's parsed segments under the
//! configured directory so a process that starts cold can skip the read, the `<?php` scan
//! and the parse. php-src's file cache does the same for its opcodes.
//!
//! Called from:
//! - `crate::script_cache::store` on a fill (write) and on a miss (read).
//! - `crate::script_cache::file_cache` for the `opcache_is_script_cached_in_file_cache()`
//!   answer.
//!
//! Key details:
//! - WHY IT PAYS, measured rather than assumed (`super::format_bench`): bincode decoding is
//!   3.5–5x faster than re-parsing at ~1.8x the source size. `serde_json`, the format this
//!   crate already had, decodes a small script SLOWER than parsing it — which is why the
//!   dependency exists.
//! - ENTRIES ARE NEVER TRUSTED BLIND. Three independent checks must all pass before one is
//!   used: the [`SYSTEM_ID`] directory (so a different build never reads another's IR), the
//!   header's magic and format version, and the source's own mtime, size and canonical path.
//!   Any mismatch — or any deserialization error — is treated as a miss, never as an error:
//!   a cache that cannot be read is a cache that is not there.
//! - The canonical path lives in the HEADER, not only in the file name. The name is a
//!   64-bit hash, so two paths can collide; verifying the path on read makes a collision a
//!   miss instead of a wrong script.
//! - Every filesystem failure is swallowed. A cache is an optimisation, so a full disk or a
//!   read-only mount must degrade to "no cache", never to a failed include.

use super::config::ScriptCacheConfig;
use super::segments::ScriptSegment;
use bincode::Options;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Bumped whenever the stored shape changes in a way an older file could not be read as.
///
/// THIS IS A CORRECTNESS SWITCH, not a label. bincode is not self-describing: a payload
/// written by a different eval-IR shape can decode into plausible-looking garbage rather
/// than failing, and the result would be executed. `super::format_guard` fails the build's
/// tests when the IR changes without this moving, so the bump is not left to memory.
///
/// BUMPED TO 3 BY HAND for a HEADER change the IR fingerprint cannot see: `CacheFile` gained
/// `revalidate`. `format_guard` fingerprints the eval IR, not this struct, so an entry written
/// as version 2 would decode its `segments` from the wrong offset if this did not move.
///
/// BUMPED TO 4 because `format_guard` fingerprints `segments.rs`'s SOURCE, and round 12 changed
/// it — the close-tag search, not the `ScriptSegment` shape. The guard's rule is to bump on any
/// fingerprint change from an IR file rather than judge which ones matter; an unneeded bump
/// costs one cold parse per cached script.
///
/// BUMPED TO 5 for the same reason, one round later: the close-tag search learned to skip
/// `{$...}` interpolation, which again moved `segments.rs`'s source and so the fingerprint.
///
/// BUMPED TO 6 likewise: that interpolation skip learned to treat a comment inside `{$...}` as
/// inert.
///
/// Briefly 7, for a doc comment added to `segments.rs`, and put back to 6: `format_guard` no
/// longer hashes comment lines, and every version-6 build had the same code lines.
///
/// BUMPED TO 8, skipping 7, when main was merged in: main changed the eval IR, a real shape
/// change. 7 is not reused because a build published as 7 wrote entries in the PRE-merge
/// shape, and a directory named for 7 must never be read as this shape.
///
/// BUMPED TO 9 on the next rebase: main added `EvalProgram::cli_superglobals`, which the store
/// now carries by name, and moved more of the eval IR.
///
/// BUMPED TO 10 when an included file became ONE parsed program instead of alternating
/// output and code segments: `ScriptSegment::Output` is gone, so the enum's variant indexes
/// moved and a version-9 entry would decode its code as the wrong variant.
///
/// BUMPED TO 11 when the open-tag separator test moved into `is_open_tag_separator`, shared
/// with the eval lexer. The accepted bytes did not change; the guard counts code lines, not
/// shapes, and 10 was never released, so the bump orphans no published cache.
/// BUMPED TO 12 because direct call names retain source spelling. Older parsed entries
/// discarded that spelling, so reusing them would keep producing lowercase diagnostics.
/// BUMPED TO 13 because first-class function callable names now also retain source
/// spelling. Version-12 entries still discarded capitalization on this expression path.
/// BUMPED TO 14 for retained generic declarations, structural signatures, and typed locals,
/// combined with source-spelling preservation from main and qualified PHPDoc inheritance.
/// Both prior layouts must be refused.
/// BUMPED TO 15 because native class-like keyword casing now preserves member PHPDoc types.
/// Stored declarations parsed with the earlier annotation rewrite must be refused.
/// BUMPED TO 16 because class-reference type-list lookahead now preserves PHP comparisons.
/// Previously stored parse failures for those valid expressions must be reparsed.
/// BUMPED TO 17 to combine generic declarations with native deferred-default Error metadata.
/// Neither branch's earlier serialized layout describes this merged enum shape.
/// BUMPED TO 18 to combine generic declarations with effective readonly setter metadata
/// and retained abstract setter contracts. Format 17 already identifies the separate
/// native deferred-default expression layout, so it cannot identify this branch as well.
/// BUMPED TO 19 to combine retained readonly setter contracts with main's conservative
/// caller-scope access mask. Neither earlier branch layout may read this combined format.
/// BUMPED TO 20 to combine deferred-default errors with main's caller-scope access mask.
/// BUMPED TO 21 to combine those deferred-default errors with retained readonly setter
/// contracts, generic declarations, and caller-scope access masks from both branches.
/// BUMPED TO 22 because retained generic token streams now include ReservedNameHead.
/// Older token variant indexes must not be decoded as this layout.
/// Format 23 on the SimpleXML branch added array casts to EvalIR.
/// Format 24 retained method reference-return flags and dimension-write statements.
/// Format 23 on main added assignment expressions. Format 25 combines those distinct
/// serialized layouts, so neither branch's earlier entries can decode as this build.
/// Format 26 adds property update expressions and preserves computed property name staging.
/// Format 27 combines SimpleXML property updates with native variable increment statements.
/// Format 28 records bytecode-backed function metadata in the conservative source guard,
/// even though serde omits the executable cache from the stored payload.
/// Format 29 adds `goto` and label statements, and the parse failure for an invalid jump.
/// Format 31 records each eval function, method, and generic template's defining
/// `strict_types` mode, which changes the serialized callable layout.
/// Format 32 rejects a `declare(strict_types=...)` that follows another eval statement.
/// Format 33 reparses cached scripts and parse failures with the shared Chopper frontend.
/// Format 34 records the `as final` flag of a trait alias adaptation.
/// Format 35 adds the `@` and `throw` expressions, `const` statements, the `@` token, and the
/// by-reference return flag of eval functions and closures.
/// Format 36 adds the enum-case receiver check of property fetches in `const` initializers.
/// Format 38 combines the profiled Chopper payload with the rebased AST,
/// including the ignored parameter modifiers retained by Chopper.
pub(crate) const FORMAT_VERSION: u32 = 38;

/// Identifies the writer, so one build never reads another's entries.
///
/// php-src calls this the `system_id` and derives it from the PHP version, extension set
/// and build flags. The analogue here is the crate version plus the format version: the
/// eval IR travels inside this crate, so a released change to it moves the former and a
/// development change moves the latter.
fn system_id() -> String {
    format!("{}-{}", env!("CARGO_PKG_VERSION"), FORMAT_VERSION)
}

/// What one cache file holds. The header fields are all validated before the segments are
/// used, so this struct is the contract rather than a convenience wrapper.
#[derive(serde::Serialize, serde::Deserialize, Debug)]
struct CacheFile {
    // The leading magic and format fields remain first for the bounded raw-header check.
    /// Guards against reading a file that is not one of ours at all.
    magic: u64,
    /// Guards against an older or newer stored shape. See [`FORMAT_VERSION`].
    format_version: u32,
    /// The neutral semantic ABI and exact parser policy which produced these segments.
    semantics_abi: u32,
    semantic_bits: u64,
    /// The canonical source path, so a file-name hash collision is a miss, not a mix-up.
    ///
    /// Its BYTES, as the filesystem names the file (see [`path_bytes`]). It was a lossy
    /// `String`, which maps every invalid UTF-8 byte to U+FFFD. No `FORMAT_VERSION` bump:
    /// bincode writes a `String` and a `Vec<u8>` identically (a `u64` length, then the bytes),
    /// and an older entry's lossy path still equals the raw bytes of every UTF-8 path. For a
    /// non-UTF-8 path it no longer matches, so that entry is a miss.
    path: Vec<u8>,
    /// The source's mtime when the entry was written.
    mtime: Option<i64>,
    /// The source's length when the entry was written.
    size: u64,
    /// The revalidation deadline the writer recorded (`0` when it did not validate). php-src
    /// serializes `dynamic_members.revalidate` with the script, and a reader keeps it.
    revalidate: i64,
    /// The parsed script.
    segments: Vec<ScriptSegment>,
}

/// `elephc opcache file cache`, as a little-endian tag. Any other leading bytes are foreign.
const MAGIC: u64 = 0x454C_5048_435F_4F46;

/// Returns the directory this build's entries live in, or `None` when caching is off.
///
/// Answers `None` for an unconfigured `opcache.file_cache`, which is php-src's default and
/// the state in which the whole feature is inert.
fn cache_dir(config: &ScriptCacheConfig) -> Option<PathBuf> {
    let file_cache = super::file_cache::file_cache_config();
    if !config.enabled || file_cache.path.is_empty() {
        return None;
    }
    Some(Path::new(&file_cache.path).join(system_id()))
}

/// Returns the file one script-and-profile entry is stored in.
///
/// The name combines a 64-bit hash of the canonical path with the semantic ABI and exact
/// profile. A path can be longer than a file name may be and can contain separators, while
/// different eval contexts must retain independent saved scripts. The complete identity is
/// still carried in the header, so a hash collision remains a miss rather than wrong code.
fn entry_path_with_semantics(
    dir: &Path,
    canonical: &Path,
    profile: elephc_semantics::SemanticProfile,
) -> PathBuf {
    dir.join(format!(
        "{:016x}-{:08x}-{:016x}.bin",
        stable_hash(path_bytes(canonical)),
        elephc_semantics::SEMANTICS_ABI_VERSION,
        profile.bits()
    ))
}

/// Returns the permissive entry path used by format-focused tests.
#[cfg(test)]
fn entry_path(dir: &Path, canonical: &Path) -> PathBuf {
    entry_path_with_semantics(dir, canonical, elephc_semantics::SemanticProfile::PERMISSIVE)
}

/// The bytes that identify a script: the path exactly as the filesystem names it.
///
/// NOT `to_string_lossy()`, which is what the entry name and the stored path used to be
/// built from. It turns every invalid UTF-8 byte into U+FFFD, so two files that differ only
/// there (`a\xff.php`, `a\xfe.php`) got ONE entry name and a stored path that passed the
/// identity check for both. With `opcache.validate_timestamps=0` the second include ran the
/// first file's script. A path is bytes on Unix, and the include path now reaches the cache
/// as bytes; its identity has to be bytes too.
fn path_bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_encoded_bytes()
}

/// A SPECIFIED 64-bit hash (FNV-1a), used wherever a value has to mean the same thing across
/// processes, toolchains and releases.
///
/// `DefaultHasher` does not qualify and the standard library says so: its algorithm is
/// explicitly unspecified and free to change between Rust versions. That is fine for a
/// `HashMap` living inside one process and wrong for a name written to disk — a toolchain
/// upgrade would silently rename every entry, orphaning the whole cache directory rather than
/// reusing it. It is wrong for the same reason in the format fingerprint, where it would move
/// a guard that is supposed to move only when the format does.
///
/// FNV-1a is chosen for being short enough to read and fixed forever, not for its quality:
/// this only has to spread entries out, and every entry is identity-checked after it is read.
pub(crate) fn stable_hash(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Reads a script's segments from the file cache, if a valid entry is there.
///
/// Returns `None` for every failure mode — absent, foreign, stale, unreadable or corrupt —
/// because each of them means the same thing to the caller: parse the file instead.
#[cfg(test)]
pub(crate) fn load(
    config: &ScriptCacheConfig,
    canonical: &Path,
    mtime: Option<i64>,
    size: u64,
) -> Option<Vec<ScriptSegment>> {
    load_entry(config, canonical, mtime, size).map(|entry| entry.segments)
}

/// One entry read back from disk, with the validation state its writer recorded.
pub(crate) struct DiskEntry {
    pub(crate) segments: Vec<ScriptSegment>,
    /// The recorded timestamp — `0` when the writer did not validate.
    pub(crate) mtime: Option<i64>,
    /// The writer's revalidation deadline. A disk hit KEEPS it rather than opening a new
    /// window: php-src's loader updates `last_used` and leaves `revalidate` as stored.
    pub(crate) revalidate: i64,
}

/// [`load`], also answering the TIMESTAMP THE ENTRY WAS STORED WITH.
///
/// A disk hit carries its own validation timestamp into memory, as php-src's does: the
/// persistent script it deserializes keeps the `timestamp` it was written with. Deriving it
/// from the reader's configuration instead lost it — a reader running with
/// `validate_timestamps=0` recorded none, so once validation was turned back on the entry
/// was never re-checked and a changed source kept running the stored version. MEASURED:
/// reference printed `A B-longer`, elephc `A A`.
#[cfg(test)]
pub(crate) fn load_entry(
    config: &ScriptCacheConfig,
    canonical: &Path,
    mtime: Option<i64>,
    size: u64,
) -> Option<DiskEntry> {
    load_entry_with_semantics(config, canonical, mtime, size, elephc_semantics::SemanticProfile::PERMISSIVE)
}

/// Reads an entry only when its semantic ABI and profile match the requesting context.
pub(crate) fn load_entry_with_semantics(
    config: &ScriptCacheConfig,
    canonical: &Path,
    mtime: Option<i64>,
    size: u64,
    profile: elephc_semantics::SemanticProfile,
) -> Option<DiskEntry> {
    let dir = cache_dir(config)?;
    let entry_path = entry_path_with_semantics(&dir, canonical, profile);
    let bytes = std::fs::read(&entry_path).ok()?;
    // The header is checked on the RAW BYTES, before anything is decoded. The same two fields
    // are re-checked below on the decoded struct, and that is not redundant: the decoded check
    // can only reject what the decoder already agreed to build, so it cannot protect the
    // decode itself. A file whose length prefixes are hostile is consumed before a single
    // identity field has been looked at.
    if !header_is_ours(&bytes) {
        return None;
    }
    // Bounded decode. `bincode::deserialize` is `DefaultOptions` + fixint + trailing bytes with
    // NO byte limit, so a corrupt length prefix asks the allocator for whatever it says. The
    // limit is the file's own size: nothing legitimately decodes to more than it was read from,
    // and it needs no tuning as the format grows. The encoding flags reproduce
    // `bincode::deserialize` exactly — `DefaultOptions` alone is VARINT, which would silently
    // stop reading entries written by `bincode::serialize` on the store side.
    let decoder = bincode::DefaultOptions::new()
        .with_fixint_encoding()
        .allow_trailing_bytes()
        .with_limit(bytes.len() as u64);
    let cached: CacheFile = decoder.deserialize(&bytes).ok()?;
    if cached.magic != MAGIC || cached.format_version != FORMAT_VERSION
        || elephc_semantics::SemanticProfile::from_abi(u64::from(cached.semantics_abi), cached.semantic_bits) != Ok(profile)
    {
        return None;
    }
    // IDENTITY IS UNCONDITIONAL, FRESHNESS IS NOT, and the two were conflated here.
    //
    // The path check stays: entries are keyed by a hash of the canonical path, and a
    // collision must not run one script as another. That is identity, not freshness.
    //
    // The mtime and size checks are freshness, and `opcache.validate_timestamps=0` says not
    // to ask. This used to check them anyway, on the reasoning that the directive "governs
    // how often an in-memory entry is re-checked" and "does not license running a stale file
    // from disk". php-src disagrees, and serving the stored entry is the entire point of the
    // setting in production: the deployment swaps the files and restarts, and until it does,
    // the cache is authoritative. MEASURED across two processes sharing a cache directory
    // with the source rewritten between them — reference runs the STORED version, elephc
    // re-read the new one, which is the opposite of what the directive asks for.
    if cached.path != path_bytes(canonical)
        || !cached.segments.iter().all(|segment| segment.matches_semantic_profile(profile))
    {
        return None;
    }
    // The TIMESTAMP ALONE, for the same reason as the in-memory path: php-src validates a
    // file-cache entry against the source's mtime and nothing else. MEASURED across two
    // processes sharing a cache, with the source rewritten to a different length and its
    // mtime restored: reference replays the stored script, elephc re-read the new one.
    // `size` stays in the stored record but decides nothing here.
    let _ = size;
    if config.validate_timestamps && cached.mtime != mtime {
        // A STALE ENTRY IS REMOVED, not merely skipped. php-src's
        // `zend_file_cache_script_load_ex` unlinks it on the timestamp mismatch unless
        // `file_cache_read_only` is set — and that load is also what a presence query runs.
        // Skipping it left the entry in place for any later read that does not validate:
        // MEASURED, a query rejects version A, then `validate_timestamps` is turned off and
        // the file included — reference runs the new source, elephc resurrected A.
        if !super::file_cache::file_cache_config().read_only {
            let _ = std::fs::remove_file(&entry_path);
        }
        return None;
    }
    Some(DiskEntry {
        segments: cached.segments,
        mtime: cached.mtime,
        revalidate: cached.revalidate,
    })
}

/// Writes a script's segments to the file cache, doing nothing when it cannot.
///
/// Silent by design: `opcache.file_cache_read_only` forbids writing, a missing directory is
/// created if possible, and any I/O failure leaves the caller with a working — merely
/// uncached — include.
///
/// Test-only since round 10: production writes go through [`store_entry_with_semantics`], which also records
/// the revalidation deadline.
#[cfg(test)]
pub(crate) fn store(
    config: &ScriptCacheConfig,
    canonical: &Path,
    mtime: Option<i64>,
    size: u64,
    segments: &[ScriptSegment],
) {
    store_entry(config, canonical, mtime, size, 0, segments);
}

/// [`store`], also recording the writer's revalidation deadline. See [`DiskEntry::revalidate`].
#[cfg(test)]
pub(crate) fn store_entry(
    config: &ScriptCacheConfig,
    canonical: &Path,
    mtime: Option<i64>,
    size: u64,
    revalidate: i64,
    segments: &[ScriptSegment],
) {
    store_entry_with_semantics(config, canonical, mtime, size, revalidate, segments, elephc_semantics::SemanticProfile::PERMISSIVE);
}

/// Persists the parser profile alongside the immutable parsed segments.
pub(crate) fn store_entry_with_semantics(
    config: &ScriptCacheConfig,
    canonical: &Path,
    mtime: Option<i64>,
    size: u64,
    revalidate: i64,
    segments: &[ScriptSegment],
    profile: elephc_semantics::SemanticProfile,
) {
    if super::file_cache::file_cache_config().read_only {
        return;
    }
    let Some(dir) = cache_dir(config) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let payload = CacheFile {
        magic: MAGIC,
        format_version: FORMAT_VERSION,
        semantics_abi: elephc_semantics::SEMANTICS_ABI_VERSION,
        semantic_bits: profile.bits(),
        path: path_bytes(canonical).to_vec(),
        mtime,
        size,
        revalidate,
        segments: segments.to_vec(),
    };
    let Ok(bytes) = bincode::serialize(&payload) else {
        return;
    };
    // Written through a temporary and renamed, so a reader never sees a half-written entry.
    // A crashed write leaves a stray temp file rather than a corrupt cache hit.
    //
    // The temporary is created with `create_new` (`O_CREAT|O_EXCL`), which both refuses to
    // follow a pre-existing symlink at that path and refuses to collide with another worker.
    // `std::fs::write` is `File::create` — `O_TRUNC`, no `O_EXCL`, no `O_NOFOLLOW` — so with a
    // name as predictable as the old `<entry>.tmp<pid>` it would truncate whatever a symlink
    // planted there pointed at. The collision half is not hypothetical even without an
    // attacker: PIDs are reused, and `--web` preforks several workers over one directory.
    let target = entry_path_with_semantics(&dir, canonical, profile);
    let Some((mut file, temp)) = create_temp_entry(&target) else {
        return;
    };
    if file.write_all(&bytes).is_err() {
        drop(file);
        let _ = std::fs::remove_file(&temp);
        return;
    }
    drop(file);
    if std::fs::rename(&temp, &target).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
}

/// Returns whether these bytes even claim to be one of our cache entries.
///
/// `bincode::serialize` writes `CacheFile`'s fields in declaration order with fixed-width
/// little-endian integers, so the first twelve bytes are `magic` then `format_version`.
/// `first_bytes_are_the_header` pins that layout against a real round trip, so this stays
/// honest if the struct is ever reordered.
fn header_is_ours(bytes: &[u8]) -> bool {
    const HEADER_LEN: usize = 12;
    if bytes.len() < HEADER_LEN {
        return false;
    }
    let Ok(magic) = <[u8; 8]>::try_from(&bytes[0..8]) else {
        return false;
    };
    let Ok(version) = <[u8; 4]>::try_from(&bytes[8..12]) else {
        return false;
    };
    u64::from_le_bytes(magic) == MAGIC && u32::from_le_bytes(version) == FORMAT_VERSION
}

/// Creates an exclusive, unguessable temporary next to `target`.
///
/// The nonce only spreads attempts out; `create_new` is what provides the safety, so a weak
/// source of uniqueness costs a retry rather than correctness. Gives up after a few attempts
/// so a directory that refuses every create fails the store instead of spinning.
fn create_temp_entry(target: &Path) -> Option<(std::fs::File, PathBuf)> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    create_temp_entry_named(target, || {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        stable_hash(
            &[
                nanos.to_le_bytes(),
                u64::from(std::process::id()).to_le_bytes(),
                COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes(),
            ]
            .concat(),
        )
    })
}

/// The body of [`create_temp_entry`], with the nonce source injected.
///
/// THE SEAM EXISTS SO THE NO-FOLLOW PROPERTY CAN BE TESTED AT ALL. The production nonce is
/// deliberately unguessable, which also means a test cannot plant a symlink at the name the
/// writer is about to choose — and a test that instead opens a path of its own with
/// `create_new` asserts a property of the standard library, not of this function. Replacing
/// the flags here with `create(true).truncate(true)` left such a test entirely green.
fn create_temp_entry_named(
    target: &Path,
    mut nonce: impl FnMut() -> u64,
) -> Option<(std::fs::File, PathBuf)> {
    for _ in 0..8 {
        let temp = target.with_extension(format!("tmp{:016x}", nonce()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(file) => return Some((file, temp)),
            Err(_) => continue,
        }
    }
    None
}

/// Returns whether a usable entry for `canonical` is on disk right now.
///
/// This is what `opcache_is_script_cached_in_file_cache()` answers, so it applies the same
/// validation a read does: reporting an entry that a read would reject would be a lie.
#[cfg(test)]
pub(crate) fn contains(canonical: &Path) -> bool {
    contains_with_semantics(canonical, elephc_semantics::SemanticProfile::PERMISSIVE)
}

/// Answers whether disk has an entry usable under this context's parser policy.
pub(crate) fn contains_with_semantics(canonical: &Path, profile: elephc_semantics::SemanticProfile) -> bool {
    let Ok(metadata) = std::fs::metadata(canonical) else {
        return false;
    };
    let canonical = std::fs::canonicalize(canonical).unwrap_or_else(|_| canonical.to_path_buf());
    let mtime = super::store::mtime_seconds(&metadata);
    load_entry_with_semantics(
        &super::config::config(),
        &canonical,
        mtime,
        metadata.len(),
        profile,
    )
    .is_some()
}

/// Removes `canonical`'s on-disk entry, if the file cache is configured and holds one.
///
/// Returns whether a file was removed. `opcache_invalidate()` is the only caller: php-src's
/// `accel_invalidate` calls `zend_file_cache_invalidate` alongside the in-memory eviction,
/// and leaving the on-disk copy behind is how an invalidated script comes back from the
/// dead in the next process.
///
/// UNLIKE `load`, THIS DOES NOT VALIDATE. `load` refuses an entry whose recorded mtime,
/// size or path no longer match the source, which is right when deciding whether to EXECUTE
/// it and wrong when deciding whether to DELETE it: a stale entry is exactly the one that
/// most needs removing, and validating first would skip it. Every semantic variant of the
/// path is removed. The legacy path-only name is removed too, so upgrading the naming scheme
/// cannot leave an invalidated script behind as dead data.
///
/// A missing directory, a missing entry and a read-only cache are all "nothing to remove"
/// rather than errors — the same posture as `store`, which is silent when it cannot write.
///
/// READ-ONLY IS THE DIRECTIVE, NOT THE FILESYSTEM. This docblock always said a read-only
/// cache removes nothing, and the code never checked: a writable directory under
/// `opcache.file_cache_read_only=1` lost its entry to a forced invalidate. php-src's
/// `zend_file_cache_invalidate` returns early on the directive. MEASURED across two processes
/// sharing a cache: reference kept the entry, elephc deleted it.
pub(crate) fn invalidate(config: &ScriptCacheConfig, canonical: &Path) -> bool {
    if super::file_cache::file_cache_config().read_only {
        return false;
    }
    let Some(dir) = cache_dir(config) else {
        return false;
    };
    let path_hash = stable_hash(path_bytes(canonical));
    let legacy = dir.join(format!("{path_hash:016x}.bin"));
    let mut removed = std::fs::remove_file(legacy).is_ok();
    let prefix = format!("{path_hash:016x}-");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return removed;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(&prefix) && name.ends_with(".bin") {
            removed |= std::fs::remove_file(entry.path()).is_ok();
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the three independent checks an entry must pass, because each of them exists to
    //! stop a WRONG script being executed rather than merely to avoid a miss.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Each test uses its own directory, so they stay independent under the parallel
    //!   harness even though the configuration they read is thread-local.

    use super::super::config::ScriptCacheConfig;
    use super::super::file_cache::{set_file_cache_config, FileCacheConfig};
    use super::super::segments::{segment_script, ParseMode};
    use super::*;

    /// Owns a test-created directory through assertion failures as well as successful reads.
    struct OwnedTestDirectory(PathBuf);

    impl Drop for OwnedTestDirectory {
        /// Removes exactly the directory assigned by this test's configuration helper.
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    /// Points the thread's file cache at a fresh directory and returns it.
    fn configure(name: &str, read_only: bool) -> (ScriptCacheConfig, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "elephc-file-store-{}-{}-{:?}",
            name,
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).expect("cache dir");
        set_file_cache_config(FileCacheConfig {
            path: dir.to_string_lossy().into_owned(),
            read_only,
        });
        let config = ScriptCacheConfig {
            enabled: true,
            ..ScriptCacheConfig::disabled()
        };
        (config, dir)
    }

    /// Verifies a stored script comes back with the same segment shape.
    #[test]
    fn a_stored_script_round_trips() {
        let (config, dir) = configure("roundtrip", false);
        let _owned_directory = OwnedTestDirectory(dir);
        let source = b"<?php $a = 1; ?>tail<?php $b = 2;";
        let segments = segment_script(source, ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-roundtrip.php");

        store(&config, path, Some(42), source.len() as u64, &segments);
        let loaded = load(&config, path, Some(42), source.len() as u64);

        assert_eq!(
            loaded.map(|s| s.len()),
            Some(segments.len()),
            "the entry must come back with every segment"
        );
    }

    /// Serialized interpolation retains its formatting cast instead of becoming an implicit concat.
    #[test]
    fn strict_string_cached_interpolation_preserves_formatting_context() {
        use crate::eval_ir::{EvalBinOp, EvalCastType, EvalExpr, EvalStmt};
        let (config, dir) = configure("string_formatting", false);
        let _owned_directory = OwnedTestDirectory(dir.clone());
        let source = br#"<?php echo "$number";"#;
        let segments = segment_script(source, ParseMode::Fresh);
        let path = dir.join("formatting.php");
        store(&config, &path, Some(42), source.len() as u64, &segments);
        let loaded = load(&config, &path, Some(42), source.len() as u64).expect("cached formatting");
        let ScriptSegment::Code(program) = &loaded[0] else { panic!("cached program"); };
        let EvalStmt::Echo(EvalExpr::Binary { op: EvalBinOp::Concat, right, .. }) =
            &program.statements()[0] else { panic!("interpolation"); };
        assert!(matches!(&**right, EvalExpr::Cast { target: EvalCastType::StringFormat, expr }
            if matches!(&**expr, EvalExpr::LoadVar(name) if name == "number")));
    }

    /// Verifies a source whose TIMESTAMP moved is refused, and one whose size alone moved is
    /// served — php-src's rule for a file-cache entry.
    ///
    /// This test used to pin the opposite on both counts, and both were wrong. It refused a
    /// size change, where `do_validate_timestamps` compares the mtime and nothing else: a
    /// rewrite to a different length under a restored timestamp is fresh to reference, which
    /// MEASURED across two processes replays the stored script. And its docblock called the
    /// check unconditional, where `opcache.validate_timestamps=0` in fact means the stored
    /// entry is served even when the source has moved on — see
    /// `a_disk_entry_is_served_without_validation_when_timestamps_are_off`.
    ///
    /// THE REFUSAL COMES LAST because it is destructive: a read that rejects an entry removes
    /// it, as php-src's does (see `a_stale_entry_is_removed_by_the_read_that_rejects_it`).
    #[test]
    fn a_moved_source_is_refused() {
        let (config, _dir) = configure("stale", false);
        let source = b"<?php $a = 1;";
        let segments = segment_script(source, ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-stale.php");
        store(&config, path, Some(42), source.len() as u64, &segments);

        assert!(
            load(&config, path, Some(42), 999).is_some(),
            "a size change under the same timestamp is fresh to php-src and must be served"
        );
        assert!(
            load(&config, path, Some(42), source.len() as u64).is_some(),
            "unchanged hits"
        );
        assert!(
            load(&config, path, Some(43), source.len() as u64).is_none(),
            "a moved timestamp must refuse the entry"
        );
    }

    /// Verifies `validate_timestamps=0` serves the stored entry even when the source moved.
    ///
    /// Under that directive nothing is re-checked, and serving the stored script IS the
    /// setting's purpose: a deployment swaps files and restarts, and until it does the cache
    /// is authoritative. The path is still compared — identity is unconditional, freshness
    /// is not.
    #[test]
    fn a_disk_entry_is_served_without_validation_when_timestamps_are_off() {
        let (config, _dir) = configure("novalidate", false);
        let config = ScriptCacheConfig {
            validate_timestamps: false,
            ..config
        };
        let source = b"<?php $a = 1;";
        let segments = segment_script(source, ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-novalidate.php");
        store(&config, path, Some(42), source.len() as u64, &segments);

        assert!(
            load(&config, path, Some(9_999), 999).is_some(),
            "with timestamps off, a moved source must still be served from disk"
        );
    }

    /// Verifies another path never reads this one's entry, even on a name-hash collision.
    ///
    /// The file name is a 64-bit hash, so a collision is possible; the canonical path in the
    /// header is what makes one a miss instead of the wrong script.
    #[test]
    fn another_path_never_reads_this_entry() {
        let (config, _dir) = configure("path", false);
        let source = b"<?php $a = 1;";
        let segments = segment_script(source, ParseMode::Fresh);
        let mine = Path::new("/tmp/elephc-file-store-mine.php");
        store(&config, mine, Some(42), source.len() as u64, &segments);

        let theirs = Path::new("/tmp/elephc-file-store-theirs.php");
        assert!(load(&config, theirs, Some(42), source.len() as u64).is_none());
    }

    /// Verifies two paths that differ only in invalid UTF-8 bytes keep separate entries.
    ///
    /// Both used to reduce to the same lossy string, which named ONE entry file and satisfied
    /// the stored-path check for both, so with timestamps off the second include ran the first
    /// file's script. Unix only: that is where a path can hold bytes that are not UTF-8.
    #[cfg(unix)]
    #[test]
    fn paths_differing_only_in_invalid_utf8_keep_separate_entries() {
        use std::os::unix::ffi::OsStrExt;

        let (config, _dir) = configure("non_utf8", false);
        let config = ScriptCacheConfig {
            validate_timestamps: false,
            ..config
        };
        let first_source = b"<?php $a = 1;";
        let first = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/elephc-file-store-\xff.php"));
        let second = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/elephc-file-store-\xfe.php"));
        store(
            &config,
            first,
            Some(42),
            first_source.len() as u64,
            &segment_script(first_source, ParseMode::Fresh),
        );

        assert!(
            load(&config, second, Some(42), first_source.len() as u64).is_none(),
            "a path differing only in an invalid byte must not read another file's entry"
        );
        assert!(
            load(&config, first, Some(42), first_source.len() as u64).is_some(),
            "the path that wrote the entry still reads it"
        );
    }

    /// Verifies an entry written under an older FORMAT_VERSION is refused, not decoded.
    ///
    /// This is what makes a version bump protective. Round 10 added `revalidate` to the header
    /// and bumped the version by hand, because the IR fingerprint cannot see a header change;
    /// an entry written by the previous build would otherwise have decoded `segments` from the
    /// wrong offset.
    #[test]
    fn an_entry_from_an_older_format_version_is_refused() {
        let (config, dir) = configure("old_version", false);
        let _owned_directory = OwnedTestDirectory(dir.clone());
        let source = b"<?php $a = 1;";
        let segments = segment_script(source, ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-old-version.php");
        store(&config, path, Some(42), source.len() as u64, &segments);
        assert!(load(&config, path, Some(42), source.len() as u64).is_some(), "PREMISE");

        let entry = entry_path(&dir.join(system_id()), path);
        let mut bytes = std::fs::read(&entry).expect("the entry is on disk");
        bytes[8..12].copy_from_slice(&(FORMAT_VERSION - 1).to_le_bytes());
        std::fs::write(&entry, &bytes).expect("rewritable");

        assert!(
            load(&config, path, Some(42), source.len() as u64).is_none(),
            "an entry from another format version must never be decoded"
        );
    }

    /// Verifies a read that finds a STALE entry removes it, so no later read can serve it.
    ///
    /// php-src unlinks the entry on the timestamp mismatch. Skipping it left the entry for any
    /// later read that does not validate. MEASURED: a query rejects version A, validation is
    /// turned off, the file is included — reference runs the new source, elephc ran A.
    #[test]
    fn a_stale_entry_is_removed_by_the_read_that_rejects_it() {
        let (config, _dir) = configure("stale_removed", false);
        let source = b"<?php $a = 1;";
        let segments = segment_script(source, ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-stale-removed.php");
        store(&config, path, Some(42), source.len() as u64, &segments);

        assert!(load(&config, path, Some(43), source.len() as u64).is_none(), "stale");

        let unvalidated = ScriptCacheConfig {
            validate_timestamps: false,
            ..config
        };
        assert!(
            load(&unvalidated, path, Some(43), source.len() as u64).is_none(),
            "the rejected entry must be gone, not waiting for a read that does not validate"
        );
    }

    /// Verifies a READ-ONLY cache keeps a stale entry, as it keeps everything else.
    #[test]
    fn a_read_only_cache_keeps_a_stale_entry() {
        let (config, dir) = configure("stale_read_only", false);
        let source = b"<?php $a = 1;";
        let segments = segment_script(source, ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-stale-read-only.php");
        store(&config, path, Some(42), source.len() as u64, &segments);
        set_file_cache_config(FileCacheConfig {
            path: dir.to_string_lossy().into_owned(),
            read_only: true,
        });

        assert!(load(&config, path, Some(43), source.len() as u64).is_none(), "stale");
        assert!(
            load(&config, path, Some(42), source.len() as u64).is_some(),
            "a read-only cache removes nothing, stale or not"
        );
    }

    /// Verifies `opcache.file_cache_read_only` also forbids REMOVING an entry.
    ///
    /// php-src's `zend_file_cache_invalidate` returns early on the directive, so a forced
    /// invalidate in a read-only reader keeps the entry a writer left. This deleted it whenever
    /// the directory itself was writable. MEASURED across two processes: reference kept it.
    #[test]
    fn read_only_invalidates_nothing() {
        let (config, dir) = configure("readonly_invalidate", false);
        let source = b"<?php $a = 1;";
        let segments = segment_script(source, ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-readonly-invalidate.php");
        store(&config, path, Some(42), source.len() as u64, &segments);

        set_file_cache_config(FileCacheConfig {
            path: dir.to_string_lossy().into_owned(),
            read_only: true,
        });

        assert!(!invalidate(&config, path), "a read-only cache removes nothing");
        assert!(
            load(&config, path, Some(42), source.len() as u64).is_some(),
            "the writer's entry must survive the read-only reader"
        );
    }

    /// Verifies `opcache.file_cache_read_only` writes nothing.
    #[test]
    fn read_only_stores_nothing() {
        let (config, dir) = configure("readonly", true);
        let source = b"<?php $a = 1;";
        let segments = segment_script(source, ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-readonly.php");

        store(&config, path, Some(42), source.len() as u64, &segments);

        assert!(load(&config, path, Some(42), source.len() as u64).is_none());
        assert!(
            !dir.join(system_id()).exists(),
            "not even the directory is created"
        );
    }

/// Verifies the raw-byte header check reads the fields it thinks it reads.
    ///
    /// `header_is_ours` asserts a LAYOUT — magic at 0..8, version at 8..12, little-endian —
    /// that no compiler checks, so a reordered struct or a changed bincode configuration would
    /// turn it into a check of the wrong bytes without any build failure. Proving it against a
    /// real `store()` round trip is the only way that assumption stays honest.
    #[test]
    fn first_bytes_are_the_header() {
        let (config, _dir) = configure("header", false);
        let source = b"<?php $a = 1;";
        let segments = segment_script(source, ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-header.php");
        store(&config, path, Some(7), source.len() as u64, &segments);

        let dir = cache_dir(&config).expect("cache dir configured");
        let bytes = std::fs::read(entry_path(&dir, path)).expect("entry written");
        assert!(
            header_is_ours(&bytes),
            "a freshly stored entry must pass its own header check"
        );
        assert_eq!(u64::from_le_bytes(bytes[0..8].try_into().unwrap()), MAGIC);
        assert_eq!(
            u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
            FORMAT_VERSION
        );

        // And the check actually discriminates, rather than accepting everything.
        assert!(!header_is_ours(&[]), "an empty file is not an entry");
        assert!(!header_is_ours(&bytes[..11]), "a truncated header is not an entry");
        let mut foreign = bytes.clone();
        foreign[0] ^= 0xff;
        assert!(!header_is_ours(&foreign), "a foreign magic is not an entry");
    }

    /// Verifies a hostile entry is refused rather than acted on.
    ///
    /// The entry keeps a VALID header — that is the point, since a wrong one is already
    /// rejected a step earlier — and then claims a string far larger than the file.
    ///
    /// MEASURED LIMIT OF THIS TEST, stated because it would otherwise read as proof of
    /// something it does not show: it passes with `with_limit` removed. bincode 1.3 decoding
    /// from a slice bounds byte buffers by the remaining input, and serde caps `Vec`
    /// preallocation, so the "unbounded allocation" half of the review finding does not
    /// reproduce on this reader. The limit is kept as defence in depth — it costs one builder
    /// call and it stops being free only if this ever decodes from a streaming reader, where
    /// the bound disappears — but nothing here demonstrates it is load-bearing today.
    ///
    /// What the test DOES pin is the refusal: a malformed entry returns `None` and the caller
    /// parses the script, rather than half-decoding one into execution.
    #[test]
    fn a_hostile_length_prefix_is_refused_not_allocated() {
        let (config, fixture_dir) = configure("hostile", false);
        let _cleanup = OwnedTestDirectory(fixture_dir);
        let dir = cache_dir(&config).expect("cache dir configured");
        std::fs::create_dir_all(&dir).expect("entry dir");
        let path = Path::new("/tmp/elephc-file-store-hostile.php");

        let mut bytes = Vec::new();
        bytes.extend_from_slice(&MAGIC.to_le_bytes());
        bytes.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        bytes.extend_from_slice(&elephc_semantics::SEMANTICS_ABI_VERSION.to_le_bytes());
        bytes.extend_from_slice(&0_u64.to_le_bytes());
        // A path length of 2^60: the decoder would reserve it before reading a byte of it.
        bytes.extend_from_slice(&(1u64 << 60).to_le_bytes());
        bytes.extend_from_slice(b"short");
        std::fs::write(entry_path(&dir, path), &bytes).expect("hostile entry written");

        assert!(
            load(&config, path, Some(1), 5).is_none(),
            "a hostile entry must be refused"
        );
    }

    /// Verifies the writer itself refuses a path that is already there, symlink included.
    ///
    /// THE NONCE IS FORCED so the test can plant something at the exact name the writer will
    /// try. An earlier version of this test could not do that — the production nonce is
    /// unguessable by design — so it opened a path of its own with `create_new` and asserted
    /// on that instead. PROVEN VACUOUS: changing the production flags to
    /// `create(true).truncate(true)` left every one of its assertions passing, because none
    /// of them ran the writer. It tested the standard library.
    ///
    /// With the seam, the symlink case is the one that matters: the victim must survive, and
    /// the writer must fall through to its next attempt rather than truncate through the
    /// link. The final assertion is what separates "refused" from "gave up": after the
    /// planted name, a fresh nonce must still produce a real temp file.
    #[test]
    fn the_writer_refuses_a_planted_temp_path() {
        let (_config, dir) = configure("symlink", false);
        let victim = dir.join("victim-target.bin");
        std::fs::write(&victim, b"ORIGINAL").expect("victim written");
        let entry = dir.join("entry.bin");

        // The name the writer will try first.
        let planted = entry.with_extension(format!("tmp{:016x}", 0xdead_beefu64));
        #[cfg(unix)]
        std::os::unix::fs::symlink(&victim, &planted).expect("symlink planted");

        // Hand it the planted nonce once, then a different one.
        let mut nonces = [0xdead_beefu64, 0x0bad_c0deu64].into_iter();
        let (file, chosen) =
            create_temp_entry_named(&entry, || nonces.next().unwrap_or(0x5eed)).expect("temp");
        drop(file);

        assert_ne!(
            chosen, planted,
            "the writer opened the planted path instead of skipping it"
        );
        #[cfg(unix)]
        assert_eq!(
            std::fs::read(&victim).expect("victim still readable"),
            b"ORIGINAL",
            "the symlink target was written through"
        );
        assert!(
            chosen.is_file(),
            "the writer gave up instead of trying another name"
        );
    }

    /// Verifies the writer gives up rather than spinning when every attempt collides.
    ///
    /// The retry loop is bounded, and a bound nothing tests is a bound that can silently
    /// become an infinite loop the first time someone edits it.
    #[test]
    fn the_writer_gives_up_after_a_bounded_number_of_collisions() {
        let (_config, dir) = configure("collide", false);
        let entry = dir.join("entry.bin");
        let fixed = entry.with_extension(format!("tmp{:016x}", 0x1234u64));
        std::fs::write(&fixed, b"in the way").expect("blocker written");

        assert!(
            create_temp_entry_named(&entry, || 0x1234).is_none(),
            "a nonce that always collides must end the loop, not spin"
        );
    }

    /// Verifies an unconfigured `opcache.file_cache` is completely inert.
    #[test]
    fn an_unconfigured_directory_stores_nothing() {
        set_file_cache_config(FileCacheConfig::new());
        let config = ScriptCacheConfig {
            enabled: true,
            ..ScriptCacheConfig::disabled()
        };
        let segments = segment_script(b"<?php $a = 1;", ParseMode::Fresh);
        let path = Path::new("/tmp/elephc-file-store-unset.php");

        store(&config, path, Some(42), 13, &segments);

        assert!(load(&config, path, Some(42), 13).is_none());
    }
}
