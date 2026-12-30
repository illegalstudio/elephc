//! Purpose:
//! Renders the deterministic C header emitted beside an Elephc native library.
//!
//! Called from:
//! - `crate::pipeline::backend` after a cdylib or staticlib is produced successfully.
//!
//! Key details:
//! - Scalar export prototypes preserve their original C signatures exactly.
//! - Every string return uses status plus caller-owned output parameters.
//! - Export ordering and include-guard normalization are deterministic.

use std::collections::HashSet;
use std::fmt::Write as _;

use elephc_core::value_model::PhpType;

use super::{is_string_return_signature, ExportedFunction};

/// Public ABI version returned by `elephc_abi_version()` and written to generated headers.
pub use elephc_core::exports::ELEPHC_ABI_VERSION;

/// Renders one complete C header for `library_stem` and the resolved exports.
pub fn render_c_header(library_stem: &str, exports: &[&ExportedFunction]) -> String {
    let guard = include_guard(library_stem);
    let mut sorted = exports.to_vec();
    sorted.sort_by(|left, right| left.c_name.cmp(&right.c_name));

    let mut out = String::new();
    writeln!(out, "#ifndef {guard}").unwrap();
    writeln!(out, "#define {guard}").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "#include <stddef.h>").unwrap();
    writeln!(out, "#include <stdint.h>").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "#define ELEPHC_ABI_VERSION UINT32_C({ELEPHC_ABI_VERSION})").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "#define ELEPHC_STATUS_OK INT32_C(0)").unwrap();
    writeln!(out, "#define ELEPHC_STATUS_INVALID_ARGUMENT INT32_C(1)").unwrap();
    writeln!(out, "#define ELEPHC_STATUS_PHP_EXCEPTION INT32_C(2)").unwrap();
    writeln!(out, "#define ELEPHC_STATUS_ALLOCATION_FAILURE INT32_C(3)").unwrap();
    writeln!(out, "#define ELEPHC_STATUS_RUNTIME_FAILURE INT32_C(4)").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "#ifdef __cplusplus").unwrap();
    writeln!(out, "extern \"C\" {{").unwrap();
    writeln!(out, "#endif").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "uint32_t elephc_abi_version(void);").unwrap();
    writeln!(out, "int32_t elephc_init(void);").unwrap();
    writeln!(out, "void elephc_shutdown(void);").unwrap();
    writeln!(out, "/* Status recorded by the most recent exported call. */").unwrap();
    writeln!(out, "int32_t elephc_last_status(void);").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "/* Borrowed, NUL-terminated diagnostic; NULL means no recorded error.").unwrap();
    writeln!(out, " * A recorded empty message is a non-NULL pointer to an empty string.").unwrap();
    writeln!(out, " * Valid until the next exported call or lifecycle reset; never free. */").unwrap();
    writeln!(out, "const char *elephc_last_error(void);").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "/* Releases an owned export result. Passing NULL is safe. */").unwrap();
    writeln!(out, "void elephc_free(void *ptr);").unwrap();

    for export in sorted {
        writeln!(out).unwrap();
        render_export(&mut out, export);
    }

    writeln!(out).unwrap();
    writeln!(out, "#ifdef __cplusplus").unwrap();
    writeln!(out, "}}").unwrap();
    writeln!(out, "#endif").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "#endif /* {guard} */").unwrap();
    out
}

/// Renders one public export prototype using its resolved PHP signature.
fn render_export(out: &mut String, export: &ExportedFunction) {
    if is_string_return_signature(&export.source_sig) {
        writeln!(out, "/* On success, *output_ptr is caller-owned and must be released with").unwrap();
        writeln!(out, " * elephc_free(); output_len is authoritative and excludes the optional").unwrap();
        writeln!(out, " * trailing NUL byte. Failure leaves both outputs NULL/zero. */").unwrap();
        write!(out, "int32_t {}(", export.c_name).unwrap();
        let mut parameters = c_export_parameters(export, &["output_ptr", "output_len"]);
        parameters.push("char **output_ptr".to_string());
        parameters.push("size_t *output_len".to_string());
        writeln!(out, "{});", parameters.join(", ")).unwrap();
        return;
    }

    let return_type = c_scalar_return_type(&export.source_sig.return_type);
    write!(out, "{return_type} {}(", export.c_name).unwrap();
    let parameters = c_export_parameters(export, &[]);
    if parameters.is_empty() {
        write!(out, "void").unwrap();
    } else {
        write!(out, "{}", parameters.join(", ")).unwrap();
    }
    writeln!(out, ");").unwrap();
}

/// Flattens validated PHP parameters into their public C declaration fragments.
fn c_export_parameters(export: &ExportedFunction, reserved: &[&str]) -> Vec<String> {
    let mut parameters = Vec::new();
    let names = c_parameter_names(&export.source_sig.params, reserved);
    for ((_, php_type), name) in export.source_sig.params.iter().zip(names) {
        match php_type {
            PhpType::Str => {
                parameters.push(format!("const char *{name}_ptr"));
                parameters.push(format!("size_t {name}_len"));
            }
            PhpType::Float => parameters.push(format!("double {name}")),
            PhpType::Int | PhpType::Bool => parameters.push(format!("int64_t {name}")),
            other => unreachable!("validated export parameter reached header rendering: {other:?}"),
        }
    }
    parameters
}

/// Maps a validated scalar return type to its stable C spelling.
fn c_scalar_return_type(php_type: &PhpType) -> &'static str {
    match php_type {
        PhpType::Void => "void",
        PhpType::Float => "double",
        PhpType::Int | PhpType::Bool => "int64_t",
        other => unreachable!("validated export return reached scalar header rendering: {other:?}"),
    }
}

/// Builds a deterministic include guard from the conventional library stem.
fn include_guard(library_stem: &str) -> String {
    let normalized = library_stem
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch.to_ascii_uppercase() } else { '_' })
        .collect::<String>();
    format!("ELEPHC_{normalized}_H")
}

/// Normalizes a PHP parameter name into a conservative C identifier.
fn c_identifier(name: &str) -> String {
    let mut normalized = name
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' })
        .collect::<String>();
    if normalized.is_empty() {
        normalized.push_str("arg");
    }
    if normalized.as_bytes()[0].is_ascii_digit() {
        normalized.insert(0, '_');
    }
    if c_or_cpp_keyword(&normalized)
        || normalized.starts_with("__")
        || normalized
            .strip_prefix('_')
            .and_then(|rest| rest.as_bytes().first())
            .is_some_and(u8::is_ascii_uppercase)
    {
        normalized.insert_str(0, "php_");
    }
    normalized
}

/// Produces collision-free C parameter bases, accounting for expanded string pairs.
fn c_parameter_names(params: &[(String, PhpType)], reserved: &[&str]) -> Vec<String> {
    let mut used = reserved
        .iter()
        .map(|name| (*name).to_string())
        .collect::<HashSet<_>>();
    let mut names = Vec::with_capacity(params.len());
    for (raw, ty) in params {
        let base = c_identifier(raw);
        let mut suffix = 1usize;
        loop {
            let candidate = if suffix == 1 {
                base.clone()
            } else {
                format!("{base}_{suffix}")
            };
            let emitted = match ty {
                PhpType::Str => vec![format!("{candidate}_ptr"), format!("{candidate}_len")],
                _ => vec![candidate.clone()],
            };
            if emitted.iter().all(|name| !used.contains(name)) {
                used.extend(emitted);
                names.push(candidate);
                break;
            }
            suffix += 1;
        }
    }
    names
}

/// Returns whether an identifier is reserved by either ISO C or C++.
fn c_or_cpp_keyword(identifier: &str) -> bool {
    matches!(
        identifier,
        "alignas"
            | "alignof"
            | "and"
            | "and_eq"
            | "asm"
            | "auto"
            | "bitand"
            | "bitor"
            | "bool"
            | "break"
            | "case"
            | "catch"
            | "char"
            | "char8_t"
            | "char16_t"
            | "char32_t"
            | "class"
            | "compl"
            | "concept"
            | "const"
            | "consteval"
            | "constexpr"
            | "constinit"
            | "const_cast"
            | "continue"
            | "co_await"
            | "co_return"
            | "co_yield"
            | "decltype"
            | "default"
            | "delete"
            | "do"
            | "double"
            | "dynamic_cast"
            | "else"
            | "enum"
            | "explicit"
            | "export"
            | "extern"
            | "false"
            | "float"
            | "for"
            | "friend"
            | "goto"
            | "if"
            | "inline"
            | "int"
            | "long"
            | "mutable"
            | "namespace"
            | "new"
            | "noexcept"
            | "not"
            | "not_eq"
            | "nullptr"
            | "operator"
            | "or"
            | "or_eq"
            | "private"
            | "protected"
            | "public"
            | "register"
            | "reinterpret_cast"
            | "requires"
            | "return"
            | "short"
            | "signed"
            | "sizeof"
            | "static"
            | "static_assert"
            | "static_cast"
            | "struct"
            | "switch"
            | "template"
            | "this"
            | "thread_local"
            | "throw"
            | "true"
            | "try"
            | "typedef"
            | "typeid"
            | "typename"
            | "union"
            | "unsigned"
            | "using"
            | "virtual"
            | "void"
            | "volatile"
            | "wchar_t"
            | "while"
            | "xor"
            | "xor_eq"
            | "_Alignas"
            | "_Alignof"
            | "_Atomic"
            | "_Bool"
            | "_Complex"
            | "_Generic"
            | "_Imaginary"
            | "_Noreturn"
            | "_Static_assert"
            | "_Thread_local"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use elephc_chopper::syntax::span::Span;
    use elephc_core::builtin_semantics::FunctionSig;

    /// Builds a resolved export fixture for deterministic header tests.
    fn export(name: &str, params: Vec<(&str, PhpType)>, return_type: PhpType) -> ExportedFunction {
        let len = params.len();
        let source_sig = FunctionSig {
            params: params.into_iter().map(|(name, ty)| (name.to_string(), ty)).collect(),
            param_type_exprs: vec![None; len],
            param_attributes: vec![Vec::new(); len],
            defaults: vec![None; len],
            return_type,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false; len],
            declared_params: vec![true; len],
            variadic: None,
            deprecation: None,
            is_generator: false,
        };
        ExportedFunction {
            name: name.to_string(),
            c_name: super::super::public_c_name(name),
            source_sig: source_sig.clone(),
            internal_sig: source_sig,
            span: Span::dummy(),
            php_void_return: false,
        }
    }

    /// Adds the internal collector produced when unrelated eval or backtrace code captures frames.
    fn add_internal_collector(export: &mut ExportedFunction) {
        export.internal_sig.params.push((
            elephc_core::func_args::HIDDEN_ARGS_PARAM.to_string(),
            PhpType::Array(Box::new(PhpType::Mixed)),
        ));
        export.internal_sig.param_type_exprs.push(None);
        export.internal_sig.param_attributes.push(Vec::new());
        export.internal_sig.defaults.push(None);
        export.internal_sig.ref_params.push(false);
        export.internal_sig.declared_params.push(false);
        export.internal_sig.variadic = Some(elephc_core::func_args::HIDDEN_ARGS_PARAM.to_string());
    }

    /// Renders every required ABI declaration and owned-string lifetime comment.
    #[test]
    fn renders_complete_binary_safe_header() {
        let roundtrip = export("roundtrip", vec![("input", PhpType::Str)], PhpType::Str);
        let add = export(
            "add_i64",
            vec![("a", PhpType::Int), ("b", PhpType::Int)],
            PhpType::Int,
        );
        let fixed = export("fixed_label", Vec::new(), PhpType::Str);
        let mixed = export(
            "compose",
            vec![
                ("left", PhpType::Str),
                ("count", PhpType::Int),
                ("ratio", PhpType::Float),
                ("enabled", PhpType::Bool),
                ("right", PhpType::Str),
            ],
            PhpType::Str,
        );
        let header = render_c_header(
            "libroundtrip",
            &[&roundtrip, &add, &fixed, &mixed],
        );

        assert!(header.contains("#define ELEPHC_ABI_VERSION UINT32_C(3)"));
        assert!(header.contains("#define ELEPHC_STATUS_PHP_EXCEPTION INT32_C(2)"));
        assert!(header.contains("uint32_t elephc_abi_version(void);"));
        assert!(header.contains("int32_t elephc_last_status(void);"));
        assert!(header.contains("int64_t add_i64(int64_t a, int64_t b);"));
        assert!(header.contains("int32_t roundtrip(const char *input_ptr, size_t input_len, char **output_ptr, size_t *output_len);"));
        assert!(header.contains("int32_t fixed_label(char **output_ptr, size_t *output_len);"));
        assert!(header.contains(
            "int32_t compose(const char *left_ptr, size_t left_len, int64_t count, double ratio, int64_t enabled, const char *right_ptr, size_t right_len, char **output_ptr, size_t *output_len);"
        ));
        assert!(header.contains("must be released with"));
        assert!(header.contains("A recorded empty message is a non-NULL pointer"));
    }

    /// Sorts export prototypes by public symbol regardless of map iteration order.
    #[test]
    fn output_is_deterministic_and_sorted() {
        let zed = export("zed", Vec::new(), PhpType::Void);
        let alpha = export("alpha", Vec::new(), PhpType::Int);
        let first = render_c_header("lib-test", &[&zed, &alpha]);
        let second = render_c_header("lib-test", &[&alpha, &zed]);
        assert_eq!(first, second);
        assert!(first.find("alpha(void)").unwrap() < first.find("zed(void)").unwrap());
        assert!(first.starts_with("#ifndef ELEPHC_LIB_TEST_H\n"));
    }

    /// Emits a valid, documented C prototype for a namespaced PHP export.
    #[test]
    fn renders_namespaced_export_with_c_safe_symbol() {
        let export = export(
            "Demo\\roundtrip",
            vec![("input", PhpType::Str)],
            PhpType::Str,
        );
        let header = render_c_header("namespaced", &[&export]);
        assert!(header.contains("int32_t Demo_roundtrip("));
        assert!(!header.contains("Demo\\roundtrip"));
    }

    /// Avoids C and C++ keywords while keeping expanded parameter names unique.
    #[test]
    fn renders_c_and_cpp_safe_parameter_names() {
        let scalar = export(
            "keywords",
            vec![
                ("class", PhpType::Int),
                ("php_class", PhpType::Int),
                ("new", PhpType::Str),
            ],
            PhpType::Int,
        );
        let header = render_c_header("keywords", &[&scalar]);
        assert!(header.contains(
            "int64_t keywords(int64_t php_class, int64_t php_class_2, const char *php_new_ptr, size_t php_new_len);"
        ));
    }

    /// Keeps an unrelated eval or backtrace collector out of the generated public header.
    #[test]
    fn hides_the_internal_frame_collector_from_the_c_header() {
        let mut export = export(
            "roundtrip",
            vec![("input", PhpType::Str)],
            PhpType::Str,
        );
        add_internal_collector(&mut export);

        let header = render_c_header("collector", &[&export]);
        assert!(header.contains(
            "int32_t roundtrip(const char *input_ptr, size_t input_len, char **output_ptr, size_t *output_len);"
        ));
        assert!(!header.contains(elephc_core::func_args::HIDDEN_ARGS_PARAM));
        assert!(!header.contains("Array"));
    }
}
