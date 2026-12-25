//! Purpose:
//! Classifies a folded `include` / `require` path that names a stream URL, decodes the
//! `compress.zlib://` and `compress.bzip2://` sources the resolver inlines, and builds the
//! run-time warnings PHP raises for a URL wrapper `allow_url_include=0` refuses.
//!
//! Called from:
//! - `crate::resolver::engine_includes::resolve_include_stmt()`.
//! - `crate::resolver::discovery::includes::discover_include()`.
//! - `crate::resolver::files::parse_file()` (source decoding).
//!
//! Key details:
//! - Includes are resolved at compile time, so a URL is supported only when it names a local
//!   file: `file://` (also `file://localhost/`) and the compress wrappers over such a file. Like
//!   PHP, the included file's `__FILE__`, its `include_once` key and its directory are those of
//!   the inner file.
//! - Scheme names match without regard to ASCII case, as PHP's wrapper lookup does; `data:`
//!   without `//` matches only in lowercase, as in php-src.
//! - The wrappers PHP refuses under its default `allow_url_include=0` (`http`, `https`, `ftp`,
//!   `ftps`, `data`) keep PHP's behavior: `include` warns three times at run time and yields
//!   `false`, `require` is a compile error (PHP's fatal "Failed opening required").
//! - Other built-in wrappers (`php://`, `phar://`) cannot be read at compile time and are a
//!   compile error rather than the silent skip a missing file gets. Unknown schemes stay plain
//!   paths, as before.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::names::{Name, NameKind};
use crate::parser::ast::{BinOp, Expr, ExprKind, Stmt, StmtKind};
use crate::source::{SourceMode, SourceProfile};
use crate::span::Span;

use super::files::resolve_path;

/// How an included file's bytes become PHP source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IncludeCodec {
    /// The file is the source.
    Plain,
    /// `compress.zlib://`: gzip members decode in order; input without a gzip header passes
    /// through unchanged, as `gzread()` reads it.
    Zlib,
    /// `compress.bzip2://`: the first bzip2 stream decodes; anything else reads empty.
    Bzip2,
}

/// What a folded include path names.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum IncludeTarget {
    /// A local file, read through `codec`.
    File(PathBuf, IncludeCodec),
    /// A URL PHP refuses for inclusion; the payload holds the warnings PHP raises before its
    /// closing "Failed opening" one, without their `include(): ` prefix.
    Refused(Vec<String>),
    /// A stream URL elephc cannot read at compile time; the payload is the compile error.
    Unsupported(String),
}

/// PHP's open failure for a wrapper that found no usable stream.
const NO_WRAPPER: &str = "Failed to open stream: no suitable wrapper could be found";

/// PHP's open failure for a compress wrapper whose inner stream did not open.
const OPERATION_FAILED: &str = "Failed to open stream: operation failed";

/// Classifies `path` (already folded to a string) relative to `base_dir`.
pub(super) fn include_target(path: &str, base_dir: &Path) -> IncludeTarget {
    let Some((scheme, rest)) = split_scheme(path) else {
        return IncludeTarget::File(resolve_path(path, base_dir), IncludeCodec::Plain);
    };
    let lower = scheme.to_ascii_lowercase();
    match lower.as_str() {
        "file" => file_url_target(path, rest),
        "compress.zlib" | "compress.bzip2" => {
            let codec = if lower == "compress.zlib" { IncludeCodec::Zlib } else { IncludeCodec::Bzip2 };
            match include_target(rest, base_dir) {
                IncludeTarget::File(inner, IncludeCodec::Plain) => IncludeTarget::File(inner, codec),
                // The inner open fails quietly; the compress wrapper reports the failure.
                IncludeTarget::Refused(_) => {
                    IncludeTarget::Refused(vec![OPERATION_FAILED.to_string()])
                }
                _ => IncludeTarget::Unsupported(format!(
                    "include of '{}' is not supported: a {}:// include must name a local file",
                    path, lower
                )),
            }
        }
        "http" | "https" | "ftp" | "ftps" | "data" => IncludeTarget::Refused(vec![
            format!("{scheme}:// wrapper is disabled in the server configuration by allow_url_include=0"),
            NO_WRAPPER.to_string(),
        ]),
        "php" | "phar" => IncludeTarget::Unsupported(format!(
            "include of '{}' is not supported: includes are resolved at compile time, and only \
             file://, compress.zlib:// and compress.bzip2:// URLs over a local file can be read then",
            path
        )),
        _ => IncludeTarget::File(resolve_path(path, base_dir), IncludeCodec::Plain),
    }
}

/// Splits `scheme://rest` (or php-src's special `data:rest`) when `path` names a stream wrapper
/// the way php-src's `php_stream_locate_url_wrapper()` recognises one.
fn split_scheme(path: &str) -> Option<(&str, &str)> {
    let bytes = path.as_bytes();
    let colon = bytes
        .iter()
        .position(|&b| !(b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.'))?;
    if bytes[colon] != b':' || colon < 2 {
        return None;
    }
    if bytes[colon + 1..].starts_with(b"//") {
        return Some((&path[..colon], &path[colon + 3..]));
    }
    // php-src compares `data:` byte for byte when it is not followed by `//`.
    (&path[..colon] == "data").then(|| (&path[..colon], &path[colon + 1..]))
}

/// Resolves the part after `file://`: an absolute path, `localhost/...`, or another host,
/// which PHP's plain-files wrapper refuses.
fn file_url_target(url: &str, rest: &str) -> IncludeTarget {
    let local = if rest.starts_with('/') {
        Some(rest)
    } else if rest.as_bytes().get(..10).is_some_and(|head| head.eq_ignore_ascii_case(b"localhost/")) {
        // The ten bytes are ASCII, so byte 9 is a character boundary.
        Some(&rest[9..])
    } else {
        None
    };
    match local {
        Some(path) => IncludeTarget::File(PathBuf::from(path), IncludeCodec::Plain),
        None => IncludeTarget::Refused(vec![
            format!("Remote host file access not supported, {url}"),
            NO_WRAPPER.to_string(),
        ]),
    }
}

/// Reads an included file's bytes and decodes them through `codec`.
///
/// `Ok(None)` is a stream that fails to open, as PHP's include sees it: the decoder fails
/// before producing a byte. For bzip2 that is any error (plain, empty, truncated or corrupt
/// input); for zlib it is a data error, while a stream that merely ends early (a lone gzip
/// header) reads empty, and input without a gzip header passes through. Once a byte has
/// decoded, a later error keeps what decoded.
pub(super) fn read_include_source(path: &Path, codec: IncludeCodec) -> std::io::Result<Option<Vec<u8>>> {
    let raw = std::fs::read(path)?;
    Ok(decode_include_bytes(raw, codec))
}

/// Decodes an included file's raw bytes through `codec`; see [`read_include_source`].
fn decode_include_bytes(raw: Vec<u8>, codec: IncludeCodec) -> Option<Vec<u8>> {
    match codec {
        IncludeCodec::Plain => Some(raw),
        IncludeCodec::Zlib if raw.starts_with(&[0x1f, 0x8b]) => read_decoded(
            flate2::read::MultiGzDecoder::new(raw.as_slice()),
            |kind| kind != std::io::ErrorKind::UnexpectedEof,
        ),
        IncludeCodec::Zlib => Some(raw),
        // libbz2 reports empty input as an unexpected end, which PHP's read treats as an error.
        IncludeCodec::Bzip2 if raw.is_empty() => None,
        IncludeCodec::Bzip2 => read_decoded(bzip2_rs::DecoderReader::new(raw.as_slice()), |_| true),
    }
}

/// Reads `reader` to its end. An error for which `fails_open` holds, before any byte decoded,
/// is a failed open (`None`); otherwise the bytes decoded before the error are kept (a
/// truncated or corrupt stream keeps what decoded, as PHP's wrappers do).
fn read_decoded(mut reader: impl Read, fails_open: impl Fn(std::io::ErrorKind) -> bool) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => return Some(out),
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(error) if out.is_empty() && fails_open(error.kind()) => return None,
            Err(_) => return Some(out),
        }
    }
}

/// Builds the statements an `include` of a refused URL runs: PHP's three warnings, then the
/// include's `false` value (as a top-level `return` the include rewrites take as its value).
///
/// `function` is `include` or `include_once`; `warnings` are the wrapper's own warnings. The
/// closing warning quotes the run-time `include_path`, so it reads `get_include_path()`.
pub(super) fn refused_include_stmts(span: Span, function: &str, url: &str, warnings: &[String]) -> Vec<Stmt> {
    // Internal source mode lets the synthesized calls reach the internal warning builtin.
    crate::source::with_parse_mode(SourceProfile::new(SourceMode::Internal), || {
        let at = |col_offset: u32| {
            let start = Span::new_in_source(span.line, span.col, span.source_id());
            // Distinct extents keep each synthesized call's checker entry its own.
            Span::with_end_from(start, Span::new(span.line, span.col + col_offset))
        };
        let text = |value: String| Expr::new(ExprKind::StringLiteral(value), at(0));
        let call = |name: &str, args: Vec<Expr>, offset: u32| {
            Expr::new(ExprKind::FunctionCall { name: Name::from_parts(NameKind::FullyQualified, vec![name.to_string()]), args }, at(offset))
        };
        let concat = |left: Expr, right: Expr| {
            Expr::new(ExprKind::BinaryOp { left: Box::new(left), op: BinOp::Concat, right: Box::new(right) }, at(0))
        };
        let warn = |message: Expr| {
            let message = if crate::codegen_support::html_errors_enabled() {
                call("htmlspecialchars", vec![message], 3)
            } else {
                message
            };
            Stmt::new(StmtKind::ExprStmt(call("__elephc_builtin_warning", vec![message], 1)), span)
        };
        let failed_opening = concat(
            concat(
                text(format!("{function}(): Failed opening '{url}' for inclusion (include_path='")),
                call("get_include_path", Vec::new(), 2),
            ),
            text("')".to_string()),
        );
        let mut body: Vec<Stmt> =
            warnings.iter().map(|warning| warn(text(format!("{function}(): {warning}")))).collect();
        body.push(warn(failed_opening));
        body.push(Stmt::new(StmtKind::Return(Some(Expr::new(ExprKind::BoolLiteral(false), span))), span));
        vec![Stmt::new(StmtKind::NamespaceBlock { name: None, body }, span)]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stream URLs classify by scheme without regard to case; unknown schemes and plain paths
    /// stay files relative to the including directory.
    #[test]
    fn include_targets_follow_php_wrapper_lookup() {
        let base = Path::new("/base");
        let file = |p: &str, codec| IncludeTarget::File(PathBuf::from(p), codec);
        assert_eq!(include_target("a.php", base), file("/base/a.php", IncludeCodec::Plain));
        assert_eq!(include_target("FILE:///x/a.php", base), file("/x/a.php", IncludeCodec::Plain));
        assert_eq!(include_target("file://LocalHost/x/a.php", base), file("/x/a.php", IncludeCodec::Plain));
        assert_eq!(include_target("compress.zlib://a.gz", base), file("/base/a.gz", IncludeCodec::Zlib));
        assert_eq!(
            include_target("Compress.Bzip2://file:///x/a.bz2", base),
            file("/x/a.bz2", IncludeCodec::Bzip2)
        );
        assert_eq!(include_target("foo://a.php", base), file("/base/foo://a.php", IncludeCodec::Plain));
        assert_eq!(include_target("DATA:text", base), file("/base/DATA:text", IncludeCodec::Plain));
        assert_eq!(
            include_target("HTTPS://h/a.php", base),
            IncludeTarget::Refused(vec![
                "HTTPS:// wrapper is disabled in the server configuration by allow_url_include=0".into(),
                NO_WRAPPER.into(),
            ])
        );
        assert_eq!(
            include_target("compress.zlib://http://h/a.gz", base),
            IncludeTarget::Refused(vec![OPERATION_FAILED.into()])
        );
        assert!(matches!(include_target("data:text/plain,x", base), IncludeTarget::Refused(_)));
        assert_eq!(
            include_target("file://host/a.php", base),
            IncludeTarget::Refused(vec![
                "Remote host file access not supported, file://host/a.php".into(),
                NO_WRAPPER.into(),
            ])
        );
        // A host whose tenth byte falls inside a character is still just another host.
        assert!(matches!(include_target("file://aéééééé/x.php", base), IncludeTarget::Refused(_)));
        assert!(matches!(include_target("php://filter/resource=a.php", base), IncludeTarget::Unsupported(_)));
        assert!(matches!(include_target("PHAR:///x/a.phar/b.php", base), IncludeTarget::Unsupported(_)));
        assert!(matches!(include_target("compress.zlib://phar:///a.phar/b", base), IncludeTarget::Unsupported(_)));
    }

    /// Hex-decodes a fixture.
    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    /// A decoder that fails before its first byte is a failed open, as PHP's include sees it:
    /// any bzip2 error, a zlib data error; a gzip stream that only ends early reads empty and
    /// one that decoded a prefix keeps it.
    #[test]
    fn compressed_include_sources_fail_open_like_php() {
        use std::io::Write;
        // `bzip2 -c` of `<?php echo "bz ok\n";` and of empty input.
        let bz = hex("425a68393141592653595953db9d000003db8000105000000c80041a49c010200022869a681b6a8530004d1a50662343275be48f647c5dc914e14241654f6e74");
        let bz_empty = hex("425a683917724538509000000000");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(b"<?php echo 1;").unwrap();
        let gz = gz.finish().unwrap();
        let decode = decode_include_bytes;
        assert_eq!(decode(bz.clone(), IncludeCodec::Bzip2).as_deref(), Some(&b"<?php echo \"bz ok\\n\";\n"[..]));
        let mut junk = bz.clone();
        junk.extend_from_slice(b"trailing");
        assert!(decode(junk, IncludeCodec::Bzip2).is_some());
        assert_eq!(decode(bz_empty, IncludeCodec::Bzip2).as_deref(), Some(&b""[..]));
        assert_eq!(decode(Vec::new(), IncludeCodec::Bzip2), None);
        assert_eq!(decode(b"<?php echo 1;".to_vec(), IncludeCodec::Bzip2), None);
        assert_eq!(decode(bz[..20].to_vec(), IncludeCodec::Bzip2), None);
        assert_eq!(decode(gz.clone(), IncludeCodec::Zlib).as_deref(), Some(&b"<?php echo 1;"[..]));
        assert_eq!(decode(Vec::new(), IncludeCodec::Zlib).as_deref(), Some(&b""[..]));
        assert_eq!(decode(gz[..10].to_vec(), IncludeCodec::Zlib).as_deref(), Some(&b""[..]));
        assert_eq!(decode(hex("1f8b0800000000000003ffffffff"), IncludeCodec::Zlib), None);
    }
}
