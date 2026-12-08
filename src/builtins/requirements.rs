//! Purpose:
//! Resolves fixed and source-dependent runtime/linker requirements for builtin calls.
//!
//! Called from:
//! - `crate::builtins::semantics::BuiltinSemantics` and the builtin checker dispatcher.
//!
//! Key details:
//! - Resolvers inspect normalized source expressions without mutating checker state.
//! - Platform-specific libraries remain tagged until the checker applies the target policy.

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

/// Resolves libraries needed by `file_get_contents()` from its filename expression.
pub fn file_get_contents_requirements(
    input: &BuiltinRequirementInput<'_>,
) -> Vec<BuiltinRequirement> {
    match input.args.first().map(|arg| &arg.kind) {
        Some(ExprKind::StringLiteral(url))
            if url.starts_with("https://") || url.starts_with("ftps://") =>
        {
            vec![BuiltinRequirement::Bridge("elephc_tls")]
        }
        // A literal `zip://` URL reads through the bridge at RUN time, so — unlike a literal
        // `phar://` URL, whose entry is extracted during lowering — it really does need the
        // bridge linked in. It needs nothing else: a ZIP entry is inflated inside the bridge.
        Some(ExprKind::StringLiteral(url)) if url.starts_with("zip://") => {
            vec![BuiltinRequirement::Bridge("elephc_phar")]
        }
        // A `compress.*://` URL decompresses through the same opener `fopen()` uses, so it needs
        // the same library. It used to need nothing because the read never reached that opener —
        // it opened the URL as a filename and failed — so making the read work is what makes the
        // requirement real.
        Some(ExprKind::StringLiteral(url)) if url.starts_with("compress.zlib://") => {
            vec![BuiltinRequirement::SystemLibrary("z")]
        }
        Some(ExprKind::StringLiteral(url)) if url.starts_with("compress.bzip2://") => {
            vec![BuiltinRequirement::SystemLibrary("bz2")]
        }
        Some(ExprKind::StringLiteral(_)) => Vec::new(),
        _ => vec![
            BuiltinRequirement::Bridge("elephc_tls"),
            BuiltinRequirement::Bridge("elephc_phar"),
            BuiltinRequirement::SystemLibrary("z"),
            BuiltinRequirement::SystemLibrary("bz2"),
        ],
    }
}

/// Resolves libraries needed by `file()` from a filename that is a literal URL.
///
/// Unlike `file_get_contents()`, `file()` is the local-line reader the testing runtime uses
/// with a path that is only known at run time. Treating every non-literal path as a possible
/// `https://` or `compress.*://` URL made every `elephc test` binary link the TLS, PHAR,
/// zlib and bzip2 libraries, which fails on hosts without libbz2. A literal URL still links
/// what it needs; a computed URL is covered by [`compression_url_library`] when its literal
/// prefix appears in the source, and otherwise stays a local path.
pub fn file_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    let Some(ExprKind::StringLiteral(url)) = input.args.first().map(|arg| &arg.kind) else {
        return Vec::new();
    };
    match url {
        url if url.starts_with("https://") || url.starts_with("ftps://") => {
            vec![BuiltinRequirement::Bridge("elephc_tls")]
        }
        url if url.starts_with("zip://") => vec![BuiltinRequirement::Bridge("elephc_phar")],
        url if url.starts_with("compress.zlib://") => {
            vec![BuiltinRequirement::SystemLibrary("z")]
        }
        url if url.starts_with("compress.bzip2://") => {
            vec![BuiltinRequirement::SystemLibrary("bz2")]
        }
        _ => Vec::new(),
    }
}

/// Returns the compression library a literal `compress.*://` URL needs, if any.
///
/// `file()` cannot require every compression library for a path it only knows at run time:
/// that is exactly the path the testing runtime passes. A source may still spell the URL's
/// literal prefix in an interpolated string or a concatenation, so the checker records the
/// library when it sees that prefix anywhere. The requirement is deliberately limited to the
/// compression schemes; TLS and PHAR stay tied to a literal argument at the call site.
pub fn compression_url_library(value: &str) -> Option<&'static str> {
    if value.starts_with("compress.zlib://") {
        Some("z")
    } else if value.starts_with("compress.bzip2://") {
        Some("bz2")
    } else {
        None
    }
}

/// Resolves PHAR and compression libraries needed by `file_put_contents()` from its filename.
///
/// A `compress.zlib://` filename compresses through libz exactly as `fopen()` does, so it needs
/// the same `-lz` the fopen route already asks for. Without this the deflate symbols the write
/// route emits reach the linker unresolved.
pub fn file_put_contents_requirements(
    input: &BuiltinRequirementInput<'_>,
) -> Vec<BuiltinRequirement> {
    match input.args.first().map(|arg| &arg.kind) {
        Some(ExprKind::StringLiteral(url)) if url.starts_with("phar://") => vec![
            BuiltinRequirement::Bridge("elephc_phar"),
            BuiltinRequirement::Bridge("elephc_crypto"),
        ],
        Some(ExprKind::StringLiteral(url)) if url.starts_with("compress.zlib://") => {
            vec![BuiltinRequirement::SystemLibrary("z")]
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
    let Some(ExprKind::StringLiteral(filename)) = input.args.first().map(|arg| &arg.kind) else {
        return vec![
            BuiltinRequirement::Bridge("elephc_tls"),
            BuiltinRequirement::Bridge("elephc_phar"),
            BuiltinRequirement::Bridge("elephc_crypto"),
            BuiltinRequirement::SystemLibrary("z"),
            BuiltinRequirement::SystemLibrary("bz2"),
        ];
    };
    let mut requirements = Vec::new();
    if filename.starts_with("https://") || filename.starts_with("ftps://") {
        requirements.push(BuiltinRequirement::Bridge("elephc_tls"));
    }
    if filename.starts_with("compress.zlib://") {
        requirements.push(BuiltinRequirement::SystemLibrary("z"));
    }
    if filename.starts_with("compress.bzip2://") {
        requirements.push(BuiltinRequirement::SystemLibrary("bz2"));
    }
    let write_mode = matches!(
        input.args.get(1).map(|arg| &arg.kind),
        Some(ExprKind::StringLiteral(mode))
            if matches!(mode.as_bytes().first(), Some(b'w') | Some(b'a') | Some(b'c') | Some(b'x'))
    );
    if filename.starts_with("phar://") && write_mode {
        requirements.push(BuiltinRequirement::Bridge("elephc_phar"));
        requirements.push(BuiltinRequirement::Bridge("elephc_crypto"));
    }
    // A literal `zip://` open reads its archive at run time through the bridge, in EVERY mode:
    // the read modes to serve the entry, and the refused write modes because the lowering still
    // publishes the bridge pointer before the runtime gate turns the open down.
    if filename.starts_with("zip://") {
        requirements.push(BuiltinRequirement::Bridge("elephc_phar"));
    }
    requirements
}

/// Resolves the PHAR bridge needed by `unlink()` from its filename expression.
pub fn unlink_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    match input.args.first().map(|arg| &arg.kind) {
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

/// Resolves libraries needed by a stream filter name.
///
/// A name that is not a literal reaches the compression filters too: the lowering emits every
/// inline-shape attach sequence at the call site and picks between them by comparing the run-time
/// name, because those filters install a per-fd handle no run-time name table can reconstruct.
/// Those sequences reference `deflate`, `BZ2_bzCompress` and `iconv_open` whichever branch runs,
/// so all three libraries have to be linked — asking for none left the symbols unresolved at
/// link time.
pub fn stream_filter_requirements(
    input: &BuiltinRequirementInput<'_>,
) -> Vec<BuiltinRequirement> {
    let Some(ExprKind::StringLiteral(filter)) = input.args.get(1).map(|arg| &arg.kind) else {
        return vec![
            BuiltinRequirement::SystemLibrary("z"),
            BuiltinRequirement::SystemLibrary("bz2"),
            BuiltinRequirement::MacOsLibrary("iconv"),
        ];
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
        let dynamic = [Expr::new(
            ExprKind::Variable("path".to_string()),
            Span::dummy(),
        )];
        assert_eq!(file_get_contents_requirements(&input(&dynamic)).len(), 4);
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

    /// Verifies a runtime `fopen` path conservatively links every reachable wrapper dependency.
    #[test]
    fn dynamic_fopen_requirements_cover_tls_phar_crypto_and_compression() {
        let dynamic = [Expr::new(
            ExprKind::Variable("path".to_string()),
            Span::dummy(),
        )];
        assert_eq!(
            fopen_requirements(&input(&dynamic)),
            vec![
                BuiltinRequirement::Bridge("elephc_tls"),
                BuiltinRequirement::Bridge("elephc_phar"),
                BuiltinRequirement::Bridge("elephc_crypto"),
                BuiltinRequirement::SystemLibrary("z"),
                BuiltinRequirement::SystemLibrary("bz2"),
            ]
        );
    }
}
