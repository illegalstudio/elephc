//! Purpose:
//! Renders the v4 ABI scaffolding: the frozen value layout, public tags, statuses,
//! capability flags and lifecycle declarations for C and Rust hosts.
//!
//! Called from:
//! - `crate::exports` once `--emit-abi 4` is wired to library emission.
//! - Unit tests that compile the generated C header and Rust module.
//!
//! Key details:
//! - The layout and constants come from `elephc-host-abi`, the shared contract crate.
//! - No export prototypes are rendered yet: v4 export entry points land with the
//!   rich-value and object work, so this module stays a pure scaffolding surface.

use std::fmt::Write as _;

use elephc_host_abi::{feature, status, tag, ABI_VERSION, LAYOUT_HASH, VALUE_ALIGN, VALUE_SIZE};

use super::header::{include_guard, render_export};
use super::ExportedFunction;

/// ABI version carried by a library built with `--emit-abi 4`.
pub const ELEPHC_V4_ABI_VERSION: u32 = ABI_VERSION;

/// Renders the v4 C header for `library_stem` and the resolved exports.
#[allow(dead_code)] // Wired to `--emit-abi 4` in a follow-up task.
pub fn render_c_header_v4(library_stem: &str, exports: &[&ExportedFunction]) -> String {
    let guard = include_guard(library_stem);
    let mut out = String::new();
    writeln!(out, "#ifndef {guard}").unwrap();
    writeln!(out, "#define {guard}").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "#include <stddef.h>").unwrap();
    writeln!(out, "#include <stdint.h>").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "#define ELEPHC_ABI_VERSION UINT32_C({ABI_VERSION})").unwrap();
    writeln!(
        out,
        "#define ELEPHC_ABI_LAYOUT_HASH UINT64_C(0x{LAYOUT_HASH:016x})"
    )
    .unwrap();
    writeln!(out).unwrap();
    render_status_macros(&mut out);
    writeln!(out).unwrap();
    render_feature_macros(&mut out);
    writeln!(out).unwrap();
    render_tag_macros(&mut out);
    writeln!(out).unwrap();
    writeln!(out, "typedef struct elephc_context elephc_context;").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "/* One host-visible PHP value. The layout is frozen for ABI v4. */").unwrap();
    writeln!(out, "typedef struct {{").unwrap();
    writeln!(out, "    uint64_t handle; /* scalar bits, or a handle into the owning context */").unwrap();
    writeln!(out, "    uint32_t tag;").unwrap();
    writeln!(out, "    uint32_t flags; /* reserved, must be zero */").unwrap();
    writeln!(out, "}} elephc_value;").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "#if defined(__cplusplus)").unwrap();
    writeln!(
        out,
        "static_assert(sizeof(elephc_value) == {VALUE_SIZE}, \"elephc_value must stay {VALUE_SIZE} bytes\");"
    )
    .unwrap();
    writeln!(
        out,
        "static_assert(alignof(elephc_value) == {VALUE_ALIGN}, \"elephc_value must stay {VALUE_ALIGN}-byte aligned\");"
    )
    .unwrap();
    writeln!(out, "extern \"C\" {{").unwrap();
    writeln!(out, "#elif defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L").unwrap();
    writeln!(
        out,
        "_Static_assert(sizeof(elephc_value) == {VALUE_SIZE}, \"elephc_value must stay {VALUE_SIZE} bytes\");"
    )
    .unwrap();
    writeln!(
        out,
        "_Static_assert(_Alignof(elephc_value) == {VALUE_ALIGN}, \"elephc_value must stay {VALUE_ALIGN}-byte aligned\");"
    )
    .unwrap();
    writeln!(out, "#endif").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "uint32_t elephc_abi_version(void);").unwrap();
    writeln!(out, "uint64_t elephc_abi_layout_hash(void);").unwrap();
    writeln!(out, "uint64_t elephc_feature_flags(void);").unwrap();
    writeln!(out, "elephc_context *elephc_context_default(void);").unwrap();
    writeln!(out).unwrap();
    writeln!(out, "/* ABI v4 value surface. Handles are valid only in their context;").unwrap();
    writeln!(out, " * rich results are owned and released with elephc_value_release. */").unwrap();
    writeln!(out, "int32_t elephc_value_type(elephc_context *ctx, const elephc_value *value, uint32_t *out_tag);").unwrap();
    writeln!(out, "int32_t elephc_value_retain(elephc_context *ctx, const elephc_value *value);").unwrap();
    writeln!(out, "int32_t elephc_value_release(elephc_context *ctx, const elephc_value *value);").unwrap();
    writeln!(out, "int32_t elephc_string_new(elephc_context *ctx, const char *ptr, uint64_t len, elephc_value *out);").unwrap();
    writeln!(out, "int32_t elephc_string_view(elephc_context *ctx, const elephc_value *value, const char **out_ptr, uint64_t *out_len);").unwrap();
    let mut sorted = exports.to_vec();
    sorted.sort_by(|left, right| left.c_name.cmp(&right.c_name));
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

/// Writes the status macros shared with the v3 header.
fn render_status_macros(out: &mut String) {
    let statuses = [
        ("OK", status::OK),
        ("INVALID_ARGUMENT", status::INVALID_ARGUMENT),
        ("PHP_EXCEPTION", status::PHP_EXCEPTION),
        ("ALLOCATION_FAILURE", status::ALLOCATION_FAILURE),
        ("RUNTIME_FAILURE", status::RUNTIME_FAILURE),
        ("INVALID_HANDLE", status::INVALID_HANDLE),
        ("WRONG_CONTEXT", status::WRONG_CONTEXT),
        ("UNSUPPORTED_TYPE", status::UNSUPPORTED_TYPE),
        ("BUSY", status::BUSY),
        ("CANCELLED", status::CANCELLED),
        ("CONTEXT_DESTROYED", status::CONTEXT_DESTROYED),
        ("HOST_CALLBACK_FAILED", status::HOST_CALLBACK_FAILED),
    ];
    for (name, value) in statuses {
        writeln!(out, "#define ELEPHC_STATUS_{name} INT32_C({value})").unwrap();
    }
}

/// Writes the capability macros.
fn render_feature_macros(out: &mut String) {
    let features = [
        ("DEFAULT_CONTEXT", feature::DEFAULT_CONTEXT),
        ("MULTI_CONTEXT", feature::MULTI_CONTEXT),
        ("THREADS", feature::THREADS),
        ("TRANSFER", feature::TRANSFER),
        ("HOST_CALLBACKS", feature::HOST_CALLBACKS),
        ("CANCELLATION", feature::CANCELLATION),
    ];
    for (name, bit) in features {
        let shift = bit.trailing_zeros();
        writeln!(out, "#define ELEPHC_FEATURE_{name} (UINT64_C(1) << {shift})").unwrap();
    }
}

/// Writes the public tag macros.
fn render_tag_macros(out: &mut String) {
    let tags = [
        ("NULL", tag::NULL),
        ("BOOL", tag::BOOL),
        ("INT", tag::INT),
        ("FLOAT", tag::FLOAT),
        ("STRING", tag::STRING),
        ("ARRAY", tag::ARRAY),
        ("OBJECT", tag::OBJECT),
        ("EXCEPTION_DETAIL", tag::EXCEPTION_DETAIL),
        ("CALLABLE", tag::CALLABLE),
        ("RESOURCE", tag::RESOURCE),
        ("REFERENCE", tag::REFERENCE),
        ("ITERABLE", tag::ITERABLE),
    ];
    for (name, value) in tags {
        writeln!(out, "#define ELEPHC_TAG_{name} UINT32_C({value})").unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::PhpType;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Creates a unique scratch directory for one generated-artifact test.
    fn scratch(tag: &str) -> std::path::PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "elephc-v4-abi-{tag}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch must be creatable");
        dir
    }

    /// The v4 header carries the frozen layout, tags, statuses and capability bits.
    #[test]
    fn renders_v4_header_scaffolding() {
        let header = render_c_header_v4("libauth", &[]);
        assert!(header.contains("#define ELEPHC_ABI_VERSION UINT32_C(4)"));
        assert!(header.contains("#define ELEPHC_ABI_LAYOUT_HASH UINT64_C(0xe4106603bd2d127d)"));
        assert!(header.contains("typedef struct elephc_context elephc_context;"));
        assert!(header.contains("_Static_assert(sizeof(elephc_value) == 16"));
        assert!(header.contains("_Static_assert(_Alignof(elephc_value) == 8"));
        assert!(header.contains("#define ELEPHC_STATUS_INVALID_HANDLE INT32_C(5)"));
        assert!(header.contains("#define ELEPHC_TAG_NULL UINT32_C(0)"));
        assert!(header.contains("#define ELEPHC_FEATURE_DEFAULT_CONTEXT (UINT64_C(1) << 0)"));
        assert!(header.contains("elephc_context *elephc_context_default(void);"));
        assert!(header.contains("int32_t elephc_string_new(elephc_context *ctx"));
        assert!(!header.contains("Demo_"));
    }

    /// The v4 header keeps the export prototypes beside the value surface.
    #[test]
    fn renders_v4_header_export_prototypes() {
        use crate::span::Span;
        use crate::types::FunctionSig;

        let params = vec![
            ("a".to_string(), PhpType::Int),
            ("b".to_string(), PhpType::Int),
        ];
        let sig = FunctionSig {
            params,
            param_type_exprs: vec![None, None],
            param_attributes: vec![Vec::new(), Vec::new()],
            defaults: vec![None, None],
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false, false],
            declared_params: vec![true, true],
            variadic: None,
            deprecation: None,
            is_generator: false,
        };
        let export = ExportedFunction {
            name: "add_i64".to_string(),
            c_name: "add_i64".to_string(),
            source_sig: sig.clone(),
            internal_sig: sig,
            span: Span::dummy(),
            php_void_return: false,
        };
        let header = render_c_header_v4("libauth", &[&export]);
        assert!(header.contains("int64_t add_i64(int64_t a, int64_t b);"));
    }

    /// The generated C header must satisfy its own static assertions under C11.
    #[test]
    fn generated_v4_header_compiles_as_c11() {
        let dir = scratch("c");
        std::fs::write(dir.join("libauth.h"), render_c_header_v4("libauth", &[]))
            .expect("header must be writable");
        std::fs::write(
            dir.join("probe.c"),
            "#include \"libauth.h\"\nint main(void) { return 0; }\n",
        )
        .expect("probe must be writable");
        let output = Command::new("cc")
            .args(["-std=c11", "-Wall", "-Werror", "-c"])
            .arg(dir.join("probe.c"))
            .arg("-I")
            .arg(&dir)
            .arg("-o")
            .arg(dir.join("probe.o"))
            .output()
            .expect("failed to spawn the system C compiler");
        assert!(
            output.status.success(),
            "generated v4 C header failed to compile:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
