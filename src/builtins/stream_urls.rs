//! Purpose:
//! Works out what a literal `compress.zlib://`, `compress.bzip2://` or `php://filter` URL reads
//! through at run time, so the builtin's link requirements and the code generator's decoder
//! publishing agree without the builtin layer depending on the backend.
//!
//! Called from:
//! - `crate::builtins::requirements` (`file_get_contents()`, `fopen()` and `parse_ini_file()`
//!   link requirements).
//! - `crate::codegen::lower_inst::builtins::io::phar_read::publish_literal_stream_decoders` and
//!   the `parse_ini_file()` lowering.
//!
//! Key details:
//! - Nested wrappers and url-escaped names count: the URL is lowercased and url-decoded as
//!   php_url_decode() would, then searched for the schemes and filter names it can reach.
//! - The answer may over-approximate, which only links a library the program does not use.

/// What a literal stream URL needs linked and published to read at run time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LiteralStreamUrlNeeds {
    /// libz, for `compress.zlib://` and the `zlib.inflate` filter.
    pub(crate) zlib: bool,
    /// libbz2, for `compress.bzip2://` and the `bzip2.decompress` filter.
    pub(crate) bz2: bool,
    /// The `elephc_tls` bridge, for an inner `https://` or `ftps://` resource.
    pub(crate) tls: bool,
    /// The `elephc_phar` bridge, for an inner `phar://` resource.
    pub(crate) phar: bool,
}

/// Decoders and bridges a literal stream URL reads through at run time.
///
/// Covers `compress.zlib://`, `compress.bzip2://` and `php://filter/` URLs, nested ones
/// included, and names written with url escapes. It may over-approximate (scheme and filter
/// names are matched without regard to case), which only links a library unused.
pub(crate) fn literal_stream_url_needs(url: &str) -> LiteralStreamUrlNeeds {
    let lower = url.to_ascii_lowercase();
    let wrapped = ["compress.zlib://", "compress.bzip2://", "php://filter/"]
        .iter()
        .any(|prefix| lower.starts_with(prefix));
    if !wrapped {
        return LiteralStreamUrlNeeds::default();
    }
    let decoded = url_decode_lossy(&lower);
    LiteralStreamUrlNeeds {
        zlib: decoded.contains("compress.zlib://") || decoded.contains("zlib.inflate"),
        bz2: decoded.contains("compress.bzip2://") || decoded.contains("bzip2.decompress"),
        tls: decoded.contains("https://") || decoded.contains("ftps://"),
        phar: decoded.contains("phar://"),
    }
}

/// Decoders and bridges an include-style open of a literal name reads through at run time
/// (`parse_ini_file()`): never TLS, as an include refuses every URL wrapper
/// (`allow_url_include=0`), and the phar bridge whenever the name can reach a phar entry.
pub(crate) fn literal_include_url_needs(url: &str) -> LiteralStreamUrlNeeds {
    let mut needs = literal_stream_url_needs(url);
    needs.tls = false;
    needs.phar |= include_may_reach_phar(url);
    needs
}

/// Whether an include-style open of `url` can read a phar entry: a `phar://` name, a relative
/// name `php_resolve_path()` may try under a `phar://` `include_path` entry, or a
/// `compress.*://` or `php://filter/` URL, whose inner resource opens the same way.
fn include_may_reach_phar(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if ["phar://", "compress.zlib://", "compress.bzip2://", "php://filter/"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }
    if url.starts_with('/') || url.starts_with("./") || url.starts_with("../") {
        return false;
    }
    // php's scheme grammar: two or more of `[A-Za-z0-9+.-]`, then `://`.
    let scheme = url
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
        .count();
    !(scheme > 1 && url[scheme..].starts_with("://"))
}

/// Decodes `%XX` escapes and `+` the way php's `php_url_decode()` does.
fn url_decode_lossy(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let hex = |at: usize| bytes.get(at).and_then(|digit| (*digit as char).to_digit(16));
        match (byte, hex(index + 1), hex(index + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                index += 3;
            }
            (b'+', _, _) => {
                out.push(b' ');
                index += 1;
            }
            _ => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Literal URLs link the decoders and bridges they can reach, through nesting and url
    /// escapes.
    #[test]
    fn literal_stream_url_needs_follow_nesting_and_escapes() {
        let needs = |zlib, bz2, tls, phar| LiteralStreamUrlNeeds { zlib, bz2, tls, phar };
        assert_eq!(literal_stream_url_needs("compress.zlib://a.gz"), needs(true, false, false, false));
        assert_eq!(literal_stream_url_needs("COMPRESS.BZIP2://a.bz2"), needs(false, true, false, false));
        assert_eq!(
            literal_stream_url_needs("php://filter/read=zlib%2Einflate/resource=compress.bzip2://x"),
            needs(true, true, false, false),
        );
        assert_eq!(
            literal_stream_url_needs("php://filter/read=string.rot13/resource=a"),
            needs(false, false, false, false),
        );
        assert_eq!(
            literal_stream_url_needs("compress.zlib://HTTPS://example.test/a.gz"),
            needs(true, false, true, false),
        );
        assert_eq!(
            literal_stream_url_needs("php://filter/resource=phar%3A//app.phar/a.txt"),
            needs(false, false, false, true),
        );
        assert_eq!(literal_stream_url_needs("a/zlib.inflate"), needs(false, false, false, false));
        assert_eq!(literal_stream_url_needs("https://example.test/"), needs(false, false, false, false));
    }

    /// An include-style open links the phar bridge for a name that can reach a phar entry,
    /// through `include_path` included, and never the TLS bridge.
    #[test]
    fn literal_include_url_needs_reach_phar_through_include_path() {
        let needs = |zlib, bz2, tls, phar| LiteralStreamUrlNeeds { zlib, bz2, tls, phar };
        assert_eq!(literal_include_url_needs("phar://app.phar/a.ini"), needs(false, false, false, true));
        assert_eq!(literal_include_url_needs("PHAR://app.phar/a.ini"), needs(false, false, false, true));
        assert_eq!(literal_include_url_needs("config/app.ini"), needs(false, false, false, true));
        assert_eq!(literal_include_url_needs("compress.zlib://a.ini.gz"), needs(true, false, false, true));
        assert_eq!(
            literal_include_url_needs("compress.zlib://https://example.test/a.gz"),
            needs(true, false, false, true),
        );
        assert_eq!(literal_include_url_needs("/etc/app.ini"), needs(false, false, false, false));
        assert_eq!(literal_include_url_needs("./app.ini"), needs(false, false, false, false));
        assert_eq!(literal_include_url_needs("../app.ini"), needs(false, false, false, false));
        assert_eq!(literal_include_url_needs("php://temp"), needs(false, false, false, false));
        assert_eq!(literal_include_url_needs("https://example.test/a.ini"), needs(false, false, false, false));
        assert_eq!(literal_include_url_needs("a b://x.ini"), needs(false, false, false, true));
    }
}
