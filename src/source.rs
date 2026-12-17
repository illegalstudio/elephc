//! Purpose:
//! Re-exports the syntax crate's source profile, reads physical source bytes without requiring
//! valid UTF-8, and applies physical-file finalization.
//!
//! Called from:
//! - `crate::pipeline::compile()` for the entry source.
//! - `crate::resolver` and `crate::autoload` for additional physical source files.
//!
//! Key details:
//! - Only `.lfc` opts into tagless elephc source; every other path preserves tagged-PHP behavior.
//! - `strict_types` is a per-file directive stamped on every parsed statement.

use crate::fast_hash::FastSet as HashSet;
use std::path::Path;

use crate::errors::CompileError;
use crate::parser::ast::Program;

/// Returns the canonical spelling of one physical source path.
///
/// Falls back to the given spelling when the path no longer resolves (for example a deleted
/// temporary), so a diagnostic still names something.
pub(crate) fn canonical_source_path(path: &std::path::Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

/// Returns the canonical physical file of one span.
///
/// Runtime diagnostics must name the same file as `_script_source_file` and `__FILE__`, which
/// use the canonical entry path even when the CLI named it through a symlink.
pub(crate) fn canonical_span_source_path(span: crate::span::Span) -> Option<String> {
    span.source_path()
        .map(|path| canonical_source_path(std::path::Path::new(&path)))
}

#[allow(unused_imports)]
pub use elephc_chopper::syntax::source::{
    composer_source_stem, current_parse_mode, current_strict_types, declare_strict_types,
    is_composer_source_path, scoped_parse_mode, with_parse_mode, SourceMode, SourceProfile,
};

/// Returns whether static source discovery should inspect a path as PHP/LFC source.
///
/// The syntax crate names this `is_composer_source_path`; callers that discover sources outside
/// Composer use this spelling.
pub fn is_discoverable_source_path(path: &Path) -> bool {
    is_composer_source_path(path)
}

/// Removes the recognized source suffix from one discovered path component.
pub fn discoverable_source_stem(component: &str) -> String {
    composer_source_stem(component)
}

/// Reads PHP source without requiring its byte stream to be valid UTF-8.
///
/// PHP identifiers and string literals are BYTE strings: bytes in `0x80..=0xff` are legal in both,
/// and third-party packages use that. `symfony/cache` declares `class \xA9` -- one non-ASCII byte,
/// no namespace -- and Composer's generated classmap carries the same byte as a key.
///
/// A malformed byte goes through `crate::string_bytes`, the SAME private-use marker range a
/// `\xNN` escape already uses, so a raw source byte and its escaped spelling produce identical
/// runtime bytes. Latin-1 was used here before and is not reversible: byte `0xA9` became
/// `U+00A9`, which re-encodes to TWO bytes, and every byte operation on it was then wrong --
/// measured against php 8.5.10, `strlen("\xA9")` answered 2 against 1, `ord()` 194 against 169,
/// `bin2hex()` `c2a9` against `a9`. Internal coherence was preserved, which is why it went
/// unnoticed: both sides of a comparison were transformed alike, and only the bytes LEAVING the
/// program differed.
pub(crate) fn read_physical_source(path: impl AsRef<Path>) -> std::io::Result<String> {
    read_physical_bytes(path).map(|bytes| decode_physical_source(bytes.to_vec()))
}

/// One file's bytes and what identifies that version of it.
struct RememberedSource {
    len: u64,
    modified: Option<std::time::SystemTime>,
    bytes: std::rc::Rc<[u8]>,
}

thread_local! {
    /// The sources this compile already read. The closure of a Symfony build is walked several
    /// times (the prelude probe, the real load, the preload units), so each of about 30 000 files
    /// was opened three times, and opening was a tenth of the whole build.
    static READ_SOURCES: std::cell::RefCell<crate::fast_hash::FastMap<std::path::PathBuf, RememberedSource>> =
        std::cell::RefCell::new(Default::default());
    /// `canonical` answers of this compile; each one is a `realpath` walking every component.
    static CANONICAL_PATHS: std::cell::RefCell<crate::fast_hash::FastMap<std::path::PathBuf, std::path::PathBuf>> =
        std::cell::RefCell::new(Default::default());
}

#[cfg(test)]
thread_local! {
    /// Files actually opened by [`read_physical_bytes`].
    pub(crate) static SOURCE_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Forgets what this thread read; a compile starts from what is on disk.
pub(crate) fn reset_source_memos() {
    READ_SOURCES.with(|memo| memo.borrow_mut().clear());
    CANONICAL_PATHS.with(|memo| memo.borrow_mut().clear());
}

/// The bytes of a file, read once per version of it (size and modification time).
pub(crate) fn read_physical_bytes(path: impl AsRef<Path>) -> std::io::Result<std::rc::Rc<[u8]>> {
    let path = path.as_ref();
    let metadata = std::fs::metadata(path)?;
    let (len, modified) = (metadata.len(), metadata.modified().ok());
    let known = READ_SOURCES.with(|memo| {
        memo.borrow()
            .get(path)
            .filter(|source| source.len == len && source.modified == modified)
            .map(|source| std::rc::Rc::clone(&source.bytes))
    });
    if let Some(bytes) = known {
        return Ok(bytes);
    }
    #[cfg(test)]
    SOURCE_OPENS.with(|opens| opens.set(opens.get() + 1));
    let bytes: std::rc::Rc<[u8]> = std::fs::read(path)?.into();
    READ_SOURCES.with(|memo| {
        memo.borrow_mut().insert(
            path.to_path_buf(),
            RememberedSource { len, modified, bytes: std::rc::Rc::clone(&bytes) },
        );
    });
    Ok(bytes)
}

/// `Path::canonicalize`, answered once per path during a compile. A failure is not remembered.
pub(crate) fn canonical(path: impl AsRef<Path>) -> std::io::Result<std::path::PathBuf> {
    let path = path.as_ref();
    if let Some(known) = CANONICAL_PATHS.with(|memo| memo.borrow().get(path).cloned()) {
        return Ok(known);
    }
    let resolved = path.canonicalize()?;
    CANONICAL_PATHS.with(|memo| memo.borrow_mut().insert(path.to_path_buf(), resolved.clone()));
    Ok(resolved)
}

/// Converts one physical PHP byte stream into the UTF-8 storage used by the parser.
fn decode_physical_source(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        // A valid UTF-8 source still needs normalising IF it spells a private-use char in the
        // marker range itself, or that char would be indistinguishable from the marker a malformed
        // byte decodes to. The guard keeps the rebuild off the hot path: essentially no real
        // source contains one, and the check is a scan rather than an allocation.
        Ok(source) if !holds_byte_marker(&source) => source,
        Ok(source) => {
            let mut normalised = String::with_capacity(source.len());
            push_source_text(&source, &mut normalised);
            normalised
        }
        Err(error) => decode_mixed_utf8_and_latin1(error.into_bytes()),
    }
}

/// Whether `source` spells a char in the byte-marker range, which only this decode may produce.
///
/// A BYTE scan, not a char walk: every marker in `U+E000..=U+E0FF` encodes as three UTF-8 bytes
/// beginning `0xEE`, so a source without that byte cannot hold one and pays a memchr-shaped pass
/// instead of a full decode. This runs on every source file the compiler reads, and the char walk
/// it replaces was heavy enough to push a cross-process lease test past its timeout.
fn holds_byte_marker(source: &str) -> bool {
    source
        .as_bytes()
        .contains(&0xee)
        .then(|| {
            source
                .chars()
                .any(|ch| ('\u{e000}'..='\u{e0ff}').contains(&ch))
        })
        .unwrap_or(false)
}

/// Appends a VALID UTF-8 span, routing it through the byte-marker encoder.
///
/// Not optional: a source that genuinely spells a private-use char in `U+E000..=U+E0FF` would
/// otherwise be indistinguishable from a marker this decode produced, and
/// `string_bytes::push_literal_char` is exactly the escape hatch for that collision.
fn push_source_text(text: &str, out: &mut String) {
    for ch in text.chars() {
        crate::string_bytes::push_literal_char(ch, out);
    }
}

/// Preserves valid UTF-8 spans while mapping each malformed byte to its byte marker.
fn decode_mixed_utf8_and_latin1(bytes: Vec<u8>) -> String {
    let mut source = String::with_capacity(bytes.len());
    let mut offset = 0;
    while offset < bytes.len() {
        match std::str::from_utf8(&bytes[offset..]) {
            Ok(valid) => {
                push_source_text(valid, &mut source);
                break;
            }
            Err(error) => {
                let valid_end = offset + error.valid_up_to();
                if valid_end > offset {
                    let valid = std::str::from_utf8(&bytes[offset..valid_end])
                        .expect("UTF-8 validator reported a valid prefix");
                    push_source_text(valid, &mut source);
                }
                offset = valid_end;
                let invalid_len = error.error_len().unwrap_or(bytes.len() - offset);
                for byte in &bytes[offset..offset + invalid_len] {
                    crate::string_bytes::push_escaped_byte(*byte, &mut source);
                }
                offset += invalid_len;
            }
        }
    }
    source
}


/// Applies path-dependent post-parse processing shared by every physical source loader.
///
/// Magic constants retain the real path, strict PHP audits the unfiltered physical
/// program, and conditional compilation runs after it so inactive extension syntax in a
/// PHP file cannot evade the audit. `goto` lowering closes the sequence, so no later pass
/// ever sees a jump.
pub fn finalize_physical_program(
    program: Program,
    source: &str,
    path: &Path,
    mode: SourceMode,
    defines: &HashSet<String>,
) -> Result<Program, CompileError> {
    let program = crate::magic_constants::substitute_file_and_scope_constants(program, path);
    crate::strict_php::check_file_with_mode(&program, &path.display().to_string(), mode)?;
    // Generic doc-comment annotations are applied AFTER the strict audit, and that order is the
    // whole point of the surface: a `@template` file is valid PHP — the annotations are
    // comments — so `--strict-php` must keep accepting it. Applying them first made the audit
    // see the injected `<T>` and `array<T>` and reject a file php-src parses happily.
    //
    // Per physical file, because the lexer discards comments and they are recovered from the
    // source text by line: that only means anything while the file is still its own, before
    // include resolution splices every file into one program without rebasing line numbers.
    let program = crate::docblock::erasure::apply_for_file(program, source, path);
    let program = crate::conditional::apply(program, defines);
    // Last, on the statements that survive conditional compilation: a label inside an inactive
    // `ifdef` branch does not exist, and one inside the active branch belongs to the enclosing
    // statement list once the branch is spliced in.
    crate::goto_lowering::lower_program(program, &path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies `.lfc` classification is case-insensitive while other suffixes remain PHP mode.
    #[test]
    fn classifies_only_lfc_as_tagless() {
        assert_eq!(SourceMode::from_path(Path::new("main.lfc")), SourceMode::Lfc);
        assert_eq!(SourceMode::from_path(Path::new("main.LFC")), SourceMode::Lfc);
        assert_eq!(SourceMode::from_path(Path::new("main.php")), SourceMode::Php);
        assert_eq!(SourceMode::from_path(Path::new("bootstrap.inc")), SourceMode::Php);
        assert_eq!(SourceMode::from_path(Path::new("script")), SourceMode::Php);
    }

    /// Verifies directory-based discovery accepts only the two physical source suffixes.
    #[test]
    fn classifies_discoverable_source_paths() {
        assert!(is_discoverable_source_path(Path::new("src/App.php")));
        assert!(is_discoverable_source_path(Path::new("src/App.LFC")));
        assert!(!is_discoverable_source_path(Path::new("src/App.inc")));
        assert_eq!(discoverable_source_stem("App.lfc"), "App");
    }

    /// Verifies physical source keeps valid Unicode while accepting isolated PHP identifier bytes.
    ///
    /// The isolated byte becomes a `string_bytes` MARKER, not the Latin-1 char it used to become.
    /// That is the whole point: a marker decodes back to ONE byte, while `U+00A9` re-encodes to
    /// two and made `strlen`, `ord` and `bin2hex` disagree with php on any source holding a raw
    /// high byte. The valid `é` is untouched, so nothing that was already UTF-8 moves.
    #[test]
    fn decodes_mixed_utf8_and_php_identifier_bytes() {
        let source = decode_physical_source(vec![b'e', 0xc3, 0xa9, b' ', 0xa9, b'!']);
        let mut expected = String::from("eé ");
        crate::string_bytes::push_escaped_byte(0xa9, &mut expected);
        expected.push('!');
        assert_eq!(source, expected);
        assert_eq!(
            crate::string_bytes::literal_bytes(&source),
            vec![b'e', 0xc3, 0xa9, b' ', 0xa9, b'!'],
            "the decode must round-trip to the original bytes"
        );
    }

    /// Verifies a source that spells a marker-range char itself cannot be mistaken for a decoded
    /// raw byte: it is re-encoded, so `literal_bytes` still returns its original UTF-8.
    #[test]
    fn a_private_use_source_char_round_trips_instead_of_colliding_with_a_byte_marker() {
        let original = "x\u{e0a9}y";
        let source = decode_physical_source(original.as_bytes().to_vec());
        assert_ne!(source, original, "the marker-range char must be re-encoded");
        assert_eq!(
            crate::string_bytes::literal_bytes(&source),
            original.as_bytes().to_vec()
        );
    }

    /// Verifies a nested file parse starts coercive and cannot leak its `strict_types` state.
    #[test]
    fn nested_parse_scopes_strict_types_to_one_file() {
        with_parse_mode(SourceProfile::new(SourceMode::Php), || {
            assert!(!current_strict_types());
            declare_strict_types(true);
            assert!(current_strict_types());

            with_parse_mode(SourceProfile::new(SourceMode::Php), || {
                assert!(!current_strict_types());
                declare_strict_types(true);
            });
            assert!(current_strict_types());

            with_parse_mode(SourceProfile::new(SourceMode::Php), || {
                assert!(!current_strict_types());
            });
            assert!(current_strict_types());
        });
        assert!(!current_strict_types());
    }

    /// Verifies a statement-rewriting pass re-installing a profile restores both fields.
    #[test]
    fn reinstalling_a_profile_restores_both_fields() {
        let strict = SourceProfile { mode: SourceMode::Php, strict_types: true };
        with_parse_mode(strict, || {
            assert_eq!(current_parse_mode(), SourceMode::Php);
            assert!(current_strict_types());
        });
        assert_eq!(current_parse_mode(), SourceMode::Internal);
        assert!(!current_strict_types());
    }

    /// Verifies strict PHP applies only to PHP-mode user source.
    #[test]
    fn strict_php_is_source_mode_aware() {
        assert!(SourceMode::Php.strict_php_is_effective(true));
        assert!(!SourceMode::Php.strict_php_is_effective(false));
        assert!(!SourceMode::Lfc.strict_php_is_effective(true));
        assert!(!SourceMode::Internal.strict_php_is_effective(true));
    }

    /// A file walked several times in a compile is opened once.
    #[test]
    fn a_source_is_opened_once_per_compile() {
        let dir = memo_test_dir("opened_once");
        let path = dir.join("a.php");
        std::fs::write(&path, "<?php echo 1;").unwrap();
        reset_source_memos();
        let before = SOURCE_OPENS.with(std::cell::Cell::get);
        for _ in 0..3 {
            assert_eq!(read_physical_source(&path).unwrap(), "<?php echo 1;");
        }
        assert_eq!(SOURCE_OPENS.with(std::cell::Cell::get) - before, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A rewritten file is read again, so a remembered version can never reach a compile.
    #[test]
    fn a_rewritten_source_is_read_again() {
        let dir = memo_test_dir("rewritten");
        let path = dir.join("a.php");
        std::fs::write(&path, "<?php echo 1;").unwrap();
        reset_source_memos();
        assert_eq!(read_physical_source(&path).unwrap(), "<?php echo 1;");
        std::fs::write(&path, "<?php echo 22;").unwrap();
        assert_eq!(read_physical_source(&path).unwrap(), "<?php echo 22;");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A path that does not exist yet is not remembered as missing.
    #[test]
    fn a_failed_canonicalization_is_not_remembered() {
        let dir = memo_test_dir("failed_canonical");
        let path = dir.join("later.php");
        reset_source_memos();
        assert!(canonical(&path).is_err());
        std::fs::write(&path, "<?php").unwrap();
        assert_eq!(canonical(&path).unwrap(), path.canonicalize().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A fresh directory for one memo test.
    fn memo_test_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("elephc-source-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
