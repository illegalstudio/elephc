//! Purpose:
//! Names the built-in stream filters elephc implements and the ids the runtime uses for them,
//! shared by the compile-time filter lowering and the run-time `php://filter` reader.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io::filter_helpers`, which resolves literal and
//!   dynamic `stream_filter_append()`/`stream_filter_prepend()` names.
//! - `crate::codegen_support::runtime::io::stream_php_filter`, which emits the name table the
//!   run-time `php://filter` reader searches.
//!
//! Key details:
//! - Ids 1-3 and 5-9 are the in-place transforms of `__rt_apply_stream_filter`; id 4 was
//!   `string.strip_tags`, which PHP 8.0 removed.
//! - php registers `string.*`, `dechunk` and `consumed` under their exact names, but creates the
//!   `convert.*`, `zlib.*` and `bzip2.*` filters through wildcard factories that compare the rest of
//!   the name without regard to case; `FACTORY_FILTERS` records where that case-blind part starts.

/// Built-in filters `__rt_apply_stream_filter` implements, with their runtime ids.
pub(crate) const BUILTIN_STREAM_FILTERS: &[(&str, u8)] = &[
    ("string.toupper", 1),
    ("string.tolower", 2),
    ("string.rot13", 3),
    ("dechunk", 5),
    ("convert.base64-encode", 6),
    ("convert.base64-decode", 7),
    ("convert.quoted-printable-encode", 8),
    ("convert.quoted-printable-decode", 9),
];

/// `zlib.inflate`, decoded by `__rt_stream_inflate` when the program links libz.
pub(crate) const FILTER_ID_ZLIB_INFLATE: u8 = 64;
/// `bzip2.decompress`, decoded by `__rt_stream_bunzip` when the program links libbz2.
pub(crate) const FILTER_ID_BZIP2_DECOMPRESS: u8 = 65;
/// `consumed`: php's read chain through it yields no bytes.
pub(crate) const FILTER_ID_CONSUMED: u8 = 66;
/// A filter php creates that the run-time `php://filter` reader cannot apply.
pub(crate) const FILTER_ID_UNSUPPORTED: u8 = 67;
/// No filter of that name, under a factory prefix: php says "Unable to create or locate".
pub(crate) const FILTER_ID_FACTORY_MISS: u8 = 255;

/// Filters php creates through a wildcard factory: the name, the length of its case-sensitive
/// factory prefix, and the runtime id.
pub(crate) const FACTORY_FILTERS: &[(&str, u8, u8)] = &[
    ("zlib.inflate", 5, FILTER_ID_ZLIB_INFLATE),
    ("zlib.deflate", 5, FILTER_ID_UNSUPPORTED),
    ("bzip2.decompress", 6, FILTER_ID_BZIP2_DECOMPRESS),
    ("bzip2.compress", 6, FILTER_ID_UNSUPPORTED),
];

/// Factory prefixes that create a filter for any name below them.
pub(crate) const FACTORY_ANY_PREFIXES: &[(&str, u8)] = &[("convert.iconv.", FILTER_ID_UNSUPPORTED)];

/// Factory prefixes whose unknown names make php warn "Unable to create or locate filter".
pub(crate) const FACTORY_PREFIXES: &[&str] = &["convert.", "zlib.", "bzip2."];

/// Every name the run-time `php://filter` reader recognizes, as (name, case-sensitive prefix
/// length, id), in the order the runtime searches them.
pub(crate) fn runtime_filter_names() -> Vec<(&'static str, u8, u8)> {
    let mut names = Vec::new();
    for &(name, id) in BUILTIN_STREAM_FILTERS {
        let exact = if name.starts_with("convert.") { "convert.".len() } else { name.len() };
        names.push((name, exact as u8, id));
    }
    names.push(("consumed", "consumed".len() as u8, FILTER_ID_CONSUMED));
    names.extend_from_slice(FACTORY_FILTERS);
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every runtime name fits the one-byte length field and stores its case-blind part in
    /// lowercase, which the runtime comparison relies on.
    #[test]
    fn runtime_filter_names_fit_the_packed_table() {
        for (name, exact, id) in runtime_filter_names() {
            assert!(name.len() < 256 && (exact as usize) <= name.len() && id != 0, "{name}");
            assert_eq!(name[exact as usize..], name[exact as usize..].to_ascii_lowercase(), "{name}");
        }
    }
}
