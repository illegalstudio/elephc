//! Purpose:
//! Resolves fixed and source-dependent runtime/linker requirements for builtin calls.
//!
//! Called from:
//! - `crate::builtins::semantics::BuiltinSemantics` and the builtin checker dispatcher.
//!
//! Key details:
//! - Resolvers inspect normalized source expressions without mutating checker state.
//! - Platform-specific libraries remain tagged until the checker applies the target policy.
//! - The file resolvers treat a path literal holding a NUL byte like a dynamic path
//!   (`first_path_kind`): its EIR operand is the NUL-byte guard, not a plain `ConstStr`.

use crate::parser::ast::{Expr, ExprKind};

/// Explicit runtime or linker requirement declared by builtin semantics.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinRequirement {
    /// Link a bridge/static library on demand.
    Bridge(&'static str),
    /// Link a bridge only so its PHP extension is reported as loaded.
    ///
    /// The call itself may lower natively, so this alone never enables the bridge's
    /// runtime lifecycle; EIR feature discovery adds that when a bridge call survives.
    BridgeIdentity(&'static str),
    /// Link a target-neutral system library on demand.
    SystemLibrary(&'static str),
    /// Link a macOS-only system library while Linux resolves the API from libc.
    MacOsLibrary(&'static str),
    /// Enable a named runtime feature collected from the final EIR module.
    RuntimeFeature(&'static str),
}

/// Source-level inputs used to resolve conditional runtime and linker requirements.
pub struct BuiltinRequirementInput<'a> {
    /// Source-order argument expressions after common call normalization.
    pub args: &'a [Expr],
}

/// Resolver for argument-dependent runtime and linker requirements.
pub type RequirementsFn = for<'a> fn(&BuiltinRequirementInput<'a>) -> Vec<BuiltinRequirement>;

/// Declares fixed or source-dependent runtime and linker requirements.
#[derive(Clone, Copy)]
pub enum BuiltinRequirements {
    /// Requirements that apply to every call of the builtin.
    Static(&'static [BuiltinRequirement]),
    /// Requirements selected from normalized source arguments.
    Shared(RequirementsFn),
}

/// Returns the first argument's expression kind, or `None` for a literal holding a NUL byte.
///
/// A path literal with a NUL byte is refused at run time (php's null-byte rule), and its EIR
/// operand is the refusing guard rather than a plain `ConstStr`, so backend lowering takes the
/// run-time-dispatch route. The resolvers must therefore request the libraries of a dynamic
/// path, never the narrower set of a local literal.
fn first_path_kind<'a>(input: &BuiltinRequirementInput<'a>) -> Option<&'a ExprKind> {
    input
        .args
        .first()
        .map(|arg| &arg.kind)
        .filter(|kind| !matches!(kind, ExprKind::StringLiteral(text) if text.contains('\0')))
}

/// Resolves libraries needed by `file_get_contents()` from its filename expression.
///
/// `file()` and `readfile()` read their path through the same run-time dispatch, so their
/// resolver (`file_reader_requirements`) reaches the same libraries.
pub fn file_get_contents_requirements(
    input: &BuiltinRequirementInput<'_>,
) -> Vec<BuiltinRequirement> {
    path_reader_requirements(first_path_kind(input))
}

/// Resolves libraries needed by `hash_file()`: the crypto bridge its digest runs through, plus
/// the path-reader libraries for its filename, the second argument.
pub fn hash_file_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    let path = input
        .args
        .get(1)
        .map(|arg| &arg.kind)
        .filter(|kind| !matches!(kind, ExprKind::StringLiteral(text) if text.contains('\0')));
    let mut requirements = crate::ir::RuntimeFnId::HashFile.requirements().to_vec();
    requirements.extend(compiler_path_reader_requirements(path));
    requirements
}

/// Resolves libraries needed by `file()` and `readfile()` from their filename expression.
pub fn file_reader_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    compiler_path_reader_requirements(first_path_kind(input))
}

/// The path-reader requirements of `file()`, `readfile()` and `hash_file()`, except that a path
/// known only at run time in compiler-injected code (`SourceMode::Internal`, such as the
/// `elephc test` runner reading its own temporary result file) links nothing: that code reads
/// only the plain files it names itself, and its lowering takes the plain read
/// (`prepare_path_reader`). `file_get_contents()` keeps the full set, because the preludes pass
/// user paths to it (`md5_file()`).
fn compiler_path_reader_requirements(path: Option<&ExprKind>) -> Vec<BuiltinRequirement> {
    let dynamic = !matches!(path, Some(ExprKind::StringLiteral(_)));
    if dynamic && crate::strict_php::current_source_mode() == crate::source::SourceMode::Internal {
        return Vec::new();
    }
    path_reader_requirements(path)
}

/// Reports whether a builtin named only by a possible callable literal (a string in a spread or
/// projection that may be ordinary text) still gets its wrapper, linking its requirements as a
/// path known only at run time does.
///
/// `file()` and `readfile()` link nothing for themselves: their requirements are the optional
/// readers of the shared path dispatch (TLS, phar, zlib, bzip2), and their wrappers were
/// recorded this way before those readers existed.
pub fn possible_callable_links_conservatively(key: &str) -> bool {
    matches!(key, "file" | "readfile")
}

/// Resolves the libraries a path read through `__rt_path_read_contents` may need: a literal
/// `https://`/`ftps://` URL links TLS, a literal stream URL the decoders it reaches, and a path
/// known only at run time every bridge the run-time dispatch can read through.
fn path_reader_requirements(path: Option<&ExprKind>) -> Vec<BuiltinRequirement> {
    match path {
        Some(ExprKind::StringLiteral(url)) => {
            needs_requirements(crate::builtins::stream_urls::path_reader_url_needs(url))
        }
        _ => vec![
            BuiltinRequirement::Bridge("elephc_tls"),
            BuiltinRequirement::Bridge("elephc_phar"),
            BuiltinRequirement::SystemLibrary("z"),
            BuiltinRequirement::SystemLibrary("bz2"),
        ],
    }
}

/// Resolves the libraries `parse_ini_file()` may read through. php opens the name as an include,
/// which refuses every URL wrapper (`allow_url_include=0`), so only a `compress.*://` or
/// `php://filter` name needs a decoder, and the phar bridge serves a `phar://` name or any
/// relative one an `include_path` `phar://` entry can reach: a literal links what it can reach,
/// any other name all three.
pub fn parse_ini_file_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    match first_path_kind(input) {
        Some(ExprKind::StringLiteral(url)) => {
            needs_requirements(crate::builtins::stream_urls::literal_include_url_needs(url))
        }
        _ => vec![
            BuiltinRequirement::Bridge("elephc_phar"),
            BuiltinRequirement::SystemLibrary("z"),
            BuiltinRequirement::SystemLibrary("bz2"),
        ],
    }
}

/// Resolves the decoder libraries and bridges a literal `compress.*://` or `php://filter` URL
/// reads through, its inner resource included.
fn stream_decoder_requirements(url: &str) -> Vec<BuiltinRequirement> {
    needs_requirements(crate::builtins::stream_urls::literal_stream_url_needs(url))
}

/// Maps what a literal stream URL reads through to the libraries and bridges it links.
fn needs_requirements(needs: crate::builtins::stream_urls::LiteralStreamUrlNeeds) -> Vec<BuiltinRequirement> {
    let mut requirements = Vec::new();
    if needs.zlib {
        requirements.push(BuiltinRequirement::SystemLibrary("z"));
    }
    if needs.bz2 {
        requirements.push(BuiltinRequirement::SystemLibrary("bz2"));
    }
    if needs.tls {
        requirements.push(BuiltinRequirement::Bridge("elephc_tls"));
    }
    if needs.phar {
        requirements.push(BuiltinRequirement::Bridge("elephc_phar"));
    }
    requirements
}

/// Resolves PHAR libraries needed by `file_put_contents()` from its filename expression.
pub fn file_put_contents_requirements(
    input: &BuiltinRequirementInput<'_>,
) -> Vec<BuiltinRequirement> {
    match first_path_kind(input) {
        // Any letter case: php finds the phar wrapper without regard to case.
        Some(ExprKind::StringLiteral(url))
            if crate::builtins::stream_urls::has_scheme(url, "phar://") =>
        {
            vec![
                BuiltinRequirement::Bridge("elephc_phar"),
                BuiltinRequirement::Bridge("elephc_crypto"),
            ]
        }
        Some(ExprKind::StringLiteral(_)) => Vec::new(),
        _ => vec![BuiltinRequirement::Bridge("elephc_phar")],
    }
}

/// Resolves the TLS bridge needed by `fsockopen()`.
///
/// `fsockopen("tls://host", 443)` opens a TLS-wrapped stream exactly like
/// `stream_socket_client("tls://…")`; a non-literal host is treated conservatively because the
/// scheme is only known at run time.
pub fn fsockopen_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    match input.args.first().map(|arg| &arg.kind) {
        Some(ExprKind::StringLiteral(host))
            if host.starts_with("tls://") || host.starts_with("ssl://") =>
        {
            vec![BuiltinRequirement::Bridge("elephc_tls")]
        }
        Some(ExprKind::StringLiteral(_)) => Vec::new(),
        _ => vec![BuiltinRequirement::Bridge("elephc_tls")],
    }
}

/// Resolves transport, compression, and PHAR libraries needed by `fopen()`.
pub fn fopen_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    let Some(ExprKind::StringLiteral(filename)) = first_path_kind(input) else {
        // A run-time URL can wrap an https:// or ftps:// resource, as in
        // compress.zlib://https://..., so it links the TLS bridge like file_get_contents().
        return vec![
            BuiltinRequirement::Bridge("elephc_tls"),
            BuiltinRequirement::Bridge("elephc_phar"),
            BuiltinRequirement::SystemLibrary("z"),
            BuiltinRequirement::SystemLibrary("bz2"),
        ];
    };
    let mut requirements = Vec::new();
    if filename.starts_with("https://") || filename.starts_with("ftps://") {
        requirements.push(BuiltinRequirement::Bridge("elephc_tls"));
    }
    requirements.extend(stream_decoder_requirements(filename));
    let write_mode = matches!(
        input.args.get(1).map(|arg| &arg.kind),
        Some(ExprKind::StringLiteral(mode))
            if matches!(mode.as_bytes().first(), Some(b'w') | Some(b'a') | Some(b'c') | Some(b'x'))
    );
    // A phar:// literal spelled in another case opens through the run-time dispatch, which
    // may write whatever mode the call passes, so it links the write bridge whatever the mode.
    let runtime_phar = crate::builtins::stream_urls::runtime_spelled_scheme(filename, "phar://");
    if (filename.starts_with("phar://") && write_mode) || runtime_phar {
        requirements.push(BuiltinRequirement::Bridge("elephc_phar"));
        requirements.push(BuiltinRequirement::Bridge("elephc_crypto"));
    }
    requirements
}

/// Resolves the PHAR bridge needed by `unlink()` from its filename expression.
pub fn unlink_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    match first_path_kind(input) {
        Some(ExprKind::StringLiteral(filename)) if filename.starts_with("phar://") => {
            vec![BuiltinRequirement::Bridge("elephc_phar")]
        }
        Some(ExprKind::StringLiteral(_)) => Vec::new(),
        _ => vec![BuiltinRequirement::Bridge("elephc_phar")],
    }
}

/// Resolves how `mb_check_encoding()` needs the mbstring bridge from its encoding literal.
///
/// A positional subject checked against a literal `UTF-8`/`UTF8` can lower to the native
/// validator, so the bridge is required only for extension identity. Whether the call really
/// stays native also depends on the subject's type, which EIR feature discovery decides.
pub fn mb_check_encoding_requirements(
    input: &BuiltinRequirementInput<'_>,
) -> Vec<BuiltinRequirement> {
    let native_shape = matches!(input.args, [subject, encoding]
        if !matches!(subject.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. })
            && matches!(&encoding.kind, ExprKind::StringLiteral(name)
                if name.eq_ignore_ascii_case("UTF-8") || name.eq_ignore_ascii_case("UTF8")));
    if native_shape {
        vec![BuiltinRequirement::BridgeIdentity("elephc_mbstring")]
    } else {
        vec![BuiltinRequirement::Bridge("elephc_mbstring")]
    }
}

/// Resolves how a UTF-8 case-mapping call needs the mbstring bridge.
///
/// Positional arguments with the encoding at `encoding_index` omitted, `null`, or a literal
/// `UTF-8`/`UTF8` can lower to the native case helpers, so the bridge is required only for
/// extension identity. EIR feature discovery decides whether the call really stays native,
/// from the operand types and from what else the program asks of mbstring.
fn mb_case_requirements(
    input: &BuiltinRequirementInput<'_>,
    encoding_index: usize,
) -> Vec<BuiltinRequirement> {
    let positional = !input.args.is_empty()
        && input.args.len() <= encoding_index + 1
        && !input.args.iter()
            .any(|arg| matches!(arg.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. }));
    let utf8_or_default = match input.args.get(encoding_index).map(|arg| &arg.kind) {
        None | Some(ExprKind::Null) => true,
        Some(ExprKind::StringLiteral(name)) => {
            name.eq_ignore_ascii_case("UTF-8") || name.eq_ignore_ascii_case("UTF8")
        }
        Some(_) => false,
    };
    if positional && utf8_or_default {
        vec![BuiltinRequirement::BridgeIdentity("elephc_mbstring")]
    } else {
        vec![BuiltinRequirement::Bridge("elephc_mbstring")]
    }
}

/// Resolves the bridge need of `mb_strtolower()` and `mb_strtoupper()`: see
/// [`mb_case_requirements`].
pub fn mb_strtocase_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    mb_case_requirements(input, 1)
}

/// Resolves the bridge need of `mb_convert_case()`: see [`mb_case_requirements`].
pub fn mb_convert_case_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    mb_case_requirements(input, 2)
}

/// Resolves the bridge need of `mb_stripos()` and `mb_strripos()`: see
/// [`mb_case_requirements`].
pub fn mb_stripos_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    mb_case_requirements(input, 3)
}

/// Resolves libraries needed by a literal stream filter name.
pub fn stream_filter_requirements(
    input: &BuiltinRequirementInput<'_>,
) -> Vec<BuiltinRequirement> {
    let Some(ExprKind::StringLiteral(filter)) = input.args.get(1).map(|arg| &arg.kind) else {
        return Vec::new();
    };
    if matches!(filter.as_str(), "zlib.deflate" | "zlib.inflate") {
        vec![BuiltinRequirement::SystemLibrary("z")]
    } else if filter.starts_with("convert.iconv.") {
        vec![BuiltinRequirement::MacOsLibrary("iconv")]
    } else if matches!(filter.as_str(), "bzip2.compress" | "bzip2.decompress") {
        vec![BuiltinRequirement::SystemLibrary("bz2")]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::Span;

    /// Builds one requirement resolver input with a dummy call-site span.
    fn input(args: &[Expr]) -> BuiltinRequirementInput<'_> {
        BuiltinRequirementInput {
            args,
        }
    }

    /// Keeps the mbstring runtime only for check shapes that cannot lower natively.
    #[test]
    fn mb_check_encoding_requirements_separate_identity_from_runtime() {
        let string = |value: &str| Expr::new(ExprKind::StringLiteral(value.to_string()), Span::dummy());
        let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), Span::dummy());
        let identity = vec![BuiltinRequirement::BridgeIdentity("elephc_mbstring")];
        let runtime = vec![BuiltinRequirement::Bridge("elephc_mbstring")];
        assert_eq!(mb_check_encoding_requirements(&input(&[variable("s"), string("UTF-8")])), identity);
        assert_eq!(mb_check_encoding_requirements(&input(&[variable("s"), string("utf8")])), identity);
        assert_eq!(mb_check_encoding_requirements(&input(&[variable("s"), string("ISO-8859-1")])), runtime);
        assert_eq!(mb_check_encoding_requirements(&input(&[variable("s"), variable("e")])), runtime);
        assert_eq!(mb_check_encoding_requirements(&input(&[variable("s")])), runtime);
        assert_eq!(mb_check_encoding_requirements(&input(&[])), runtime);
    }

    /// Keeps the mbstring runtime for case-mapping shapes the native helpers cannot answer.
    #[test]
    fn mb_case_requirements_separate_identity_from_runtime() {
        let string = |value: &str| Expr::new(ExprKind::StringLiteral(value.to_string()), Span::dummy());
        let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), Span::dummy());
        let null = || Expr::new(ExprKind::Null, Span::dummy());
        let identity = || vec![BuiltinRequirement::BridgeIdentity("elephc_mbstring")];
        let runtime = || vec![BuiltinRequirement::Bridge("elephc_mbstring")];
        assert_eq!(mb_strtocase_requirements(&input(&[variable("s")])), identity());
        assert_eq!(mb_strtocase_requirements(&input(&[variable("s"), null()])), identity());
        assert_eq!(mb_strtocase_requirements(&input(&[variable("s"), string("utf-8")])), identity());
        assert_eq!(mb_strtocase_requirements(&input(&[variable("s"), string("SJIS")])), runtime());
        assert_eq!(mb_strtocase_requirements(&input(&[variable("s"), variable("e")])), runtime());
        // A callable reference has no arguments to inspect and may receive any encoding.
        assert_eq!(mb_strtocase_requirements(&input(&[])), runtime());
        assert_eq!(mb_convert_case_requirements(&input(&[variable("s"), variable("m")])), identity());
        assert_eq!(
            mb_convert_case_requirements(&input(&[variable("s"), variable("m"), string("UTF8")])),
            identity(),
        );
        assert_eq!(
            mb_convert_case_requirements(&input(&[variable("s"), variable("m"), string("EUC-JP")])),
            runtime(),
        );
        assert_eq!(mb_stripos_requirements(&input(&[variable("h"), variable("n")])), identity());
        assert_eq!(
            mb_stripos_requirements(&input(&[variable("h"), variable("n"), variable("o"), null()])),
            identity(),
        );
        assert_eq!(
            mb_stripos_requirements(&input(&[variable("h"), variable("n"), variable("o"), variable("e")])),
            runtime(),
        );
    }

    /// Verifies literal and dynamic file reads select only the libraries they can reach.
    #[test]
    fn file_read_requirements_preserve_literal_precision() {
        let https = [Expr::new(
            ExprKind::StringLiteral("https://example.test".to_string()),
            Span::dummy(),
        )];
        assert_eq!(
            file_get_contents_requirements(&input(&https)),
            vec![BuiltinRequirement::Bridge("elephc_tls")]
        );
        let local = [Expr::new(
            ExprKind::StringLiteral("local.txt".to_string()),
            Span::dummy(),
        )];
        assert!(file_get_contents_requirements(&input(&local)).is_empty());
        let literal = |url: &str| {
            [Expr::new(ExprKind::StringLiteral(url.to_string()), Span::dummy())]
        };
        assert_eq!(
            file_get_contents_requirements(&input(&literal("COMPRESS.ZLIB://a.gz"))),
            vec![BuiltinRequirement::SystemLibrary("z")]
        );
        // A php://filter chain links the decoder each url-decoded name or nested wrapper reaches.
        assert_eq!(
            file_get_contents_requirements(&input(&literal(
                "php://filter/read=bzip2%2Edecompress/resource=compress.zlib://a.gz"
            ))),
            vec![
                BuiltinRequirement::SystemLibrary("z"),
                BuiltinRequirement::SystemLibrary("bz2")
            ]
        );
        assert!(
            file_get_contents_requirements(&input(&literal(
                "php://filter/read=string.toupper/resource=a.txt"
            )))
            .is_empty()
        );
        // An inner https:// or phar:// resource needs its bridge as well.
        assert_eq!(
            file_get_contents_requirements(&input(&literal(
                "php://filter/resource=https://example.test/a.txt"
            ))),
            vec![BuiltinRequirement::Bridge("elephc_tls")]
        );
        assert_eq!(
            fopen_requirements(&input(&literal("compress.zlib://phar://app.phar/a.gz"))),
            vec![
                BuiltinRequirement::SystemLibrary("z"),
                BuiltinRequirement::Bridge("elephc_phar")
            ]
        );
        let dynamic = [Expr::new(
            ExprKind::Variable("path".to_string()),
            Span::dummy(),
        )];
        assert_eq!(file_get_contents_requirements(&input(&dynamic)).len(), 4);
        assert!(fopen_requirements(&input(&dynamic)).contains(&BuiltinRequirement::Bridge("elephc_tls")));
    }

    /// Verifies `fsockopen` links the TLS bridge exactly when the scheme can ask for a handshake.
    #[test]
    fn fsockopen_requirements_follow_the_host_scheme() {
        let tls = [Expr::new(
            ExprKind::StringLiteral("tls://example.test".to_string()),
            Span::dummy(),
        )];
        assert_eq!(
            fsockopen_requirements(&input(&tls)),
            vec![BuiltinRequirement::Bridge("elephc_tls")]
        );
        let ssl = [Expr::new(
            ExprKind::StringLiteral("ssl://example.test".to_string()),
            Span::dummy(),
        )];
        assert_eq!(
            fsockopen_requirements(&input(&ssl)),
            vec![BuiltinRequirement::Bridge("elephc_tls")]
        );
        let plain = [Expr::new(
            ExprKind::StringLiteral("example.test".to_string()),
            Span::dummy(),
        )];
        assert!(fsockopen_requirements(&input(&plain)).is_empty());
        // A run-time host can carry any scheme, so the bridge must be available.
        let dynamic = [Expr::new(
            ExprKind::Variable("host".to_string()),
            Span::dummy(),
        )];
        assert_eq!(
            fsockopen_requirements(&input(&dynamic)),
            vec![BuiltinRequirement::Bridge("elephc_tls")]
        );
    }

    /// A path literal holding a NUL byte is refused at run time, so every file resolver must
    /// request what a dynamic path needs: its operand is the refusing guard, not a plain literal.
    #[test]
    fn nul_byte_path_literal_resolves_like_a_dynamic_path() {
        let nul_literal = [Expr::new(
            ExprKind::StringLiteral("local.txt\0.png".to_string()),
            Span::dummy(),
        )];
        let dynamic = [Expr::new(
            ExprKind::Variable("path".to_string()),
            Span::dummy(),
        )];
        assert_eq!(
            file_get_contents_requirements(&input(&nul_literal)),
            file_get_contents_requirements(&input(&dynamic))
        );
        assert_eq!(
            file_put_contents_requirements(&input(&nul_literal)),
            file_put_contents_requirements(&input(&dynamic))
        );
        assert_eq!(fopen_requirements(&input(&nul_literal)), fopen_requirements(&input(&dynamic)));
        assert_eq!(unlink_requirements(&input(&nul_literal)), unlink_requirements(&input(&dynamic)));
    }

    /// Verifies PHAR writes and known stream filters select their exact bridge libraries.
    #[test]
    fn phar_write_and_filter_requirements_are_argument_driven() {
        let phar_write = [
            Expr::new(
                ExprKind::StringLiteral("phar://archive.phar/file".to_string()),
                Span::dummy(),
            ),
            Expr::new(ExprKind::StringLiteral("wb".to_string()), Span::dummy()),
        ];
        assert_eq!(
            fopen_requirements(&input(&phar_write)),
            vec![
                BuiltinRequirement::Bridge("elephc_phar"),
                BuiltinRequirement::Bridge("elephc_crypto"),
            ]
        );
        let zlib_filter = [
            Expr::new(ExprKind::Null, Span::dummy()),
            Expr::new(
                ExprKind::StringLiteral("zlib.inflate".to_string()),
                Span::dummy(),
            ),
        ];
        assert_eq!(
            stream_filter_requirements(&input(&zlib_filter)),
            vec![BuiltinRequirement::SystemLibrary("z")]
        );
    }
}
