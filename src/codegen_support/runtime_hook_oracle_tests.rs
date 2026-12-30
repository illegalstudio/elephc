//! Root-side tests for the extracted `codegen_support::runtime` modules that need
//! root-installed hooks (runtime generation, EIR lowering, builtin registry).
//! Relocated from the elephc-codegen-support crate (split step 53) because the
//! crate's own test binary never installs the root hooks.

#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]

use elephc_abi::emit::Emitter;
use std::collections::HashMap;
use elephc_core::php_version::PhpVersion;
use elephc_core::platform::Arch;
use elephc_builtin_contract::RuntimeBuiltinId;

use elephc_core::platform::Target;
use elephc_codegen_support::RuntimeFeatures;
use elephc_codegen_support::runtime_hooks::{
    all_supported_builtin_function_names, supported_builtin_function_names_for_profile,
};


mod curl_mod {
    use super::*;
    use crate::codegen_support::runtime::curl::*;


    use elephc_core::platform::Target;
    use elephc_codegen_support::RuntimeFeatures;

    /// Every `__rt_curl_*` entry point the lowerings and `__rt_mixed_free_deep` call.
    const CURL_RUNTIME_LABELS: &[&str] = &[
        "__rt_curl_easy_init",
        "__rt_curl_easy_setopt_long",
        "__rt_curl_easy_setopt_str",
        "__rt_curl_easy_setopt_slist",
        "__rt_curl_easy_perform",
        "__rt_curl_easy_errno",
        "__rt_curl_easy_error",
        "__rt_curl_strerror",
        "__rt_curl_easy_copy",
        "__rt_curl_easy_reset",
        "__rt_curl_easy_pause",
        "__rt_curl_easy_upkeep",
        "__rt_curl_easy_getinfo_long",
        "__rt_curl_easy_getinfo_double",
        "__rt_curl_easy_str_op",
        "__rt_curl_easy_body",
        "__rt_curl_version",
        "__rt_curl_easy_free",
        "__rt_curl_easy_set_callback",
        "__rt_curl_invoke_callback",
        "__rt_curl_rethrow_pending",
        "__rt_curl_warn_unsupported_option",
        "__rt_curl_option_kind",
        "__rt_curl_multi_init",
        "__rt_curl_multi_add",
        "__rt_curl_multi_remove",
        "__rt_curl_multi_exec",
        "__rt_curl_multi_select",
        "__rt_curl_multi_info_read",
        "__rt_curl_multi_setopt",
        "__rt_curl_multi_errno",
        "__rt_curl_multi_strerror",
        "__rt_curl_multi_free",
        "__rt_curl_multi_warn_unsupported_option",
        "__rt_curl_share_init",
        "__rt_curl_share_setopt",
        "__rt_curl_share_errno",
        "__rt_curl_share_strerror",
        "__rt_curl_easy_set_share",
        "__rt_curl_share_init_persistent",
        "__rt_curl_share_free",
        "__rt_curl_mime_new",
        "__rt_curl_mime_add_part",
        "__rt_curl_mime_part_field",
        "__rt_curl_mime_post",
        "__rt_curl_mime_abort",
    ];

    /// Renders the shared runtime object's assembly for one supported target.
    fn runtime_for(target_name: &str) -> String {
        let target = Target::parse(target_name).expect("supported target");
        elephc_codegen_support::runtime_hooks::generate_runtime_with_features(
            8_388_608,
            target,
            RuntimeFeatures::none(),
        )
    }

    /// Every helper and every bridge slot is emitted on every supported target.
    #[test]
    fn curl_runtime_is_emitted_for_all_supported_targets() {
        for target_name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let asm = runtime_for(target_name);
            for label in CURL_RUNTIME_LABELS {
                assert!(
                    asm.contains(&format!("{label}:\n")),
                    "{label} must be emitted for {target_name}"
                );
            }
            for (_, slot) in crate::codegen_support::runtime::curl::slots::CURL_ABI_SLOTS {
                assert!(
                    asm.contains(slot),
                    "{slot} must be declared for {target_name}"
                );
            }
        }
    }

    /// The runtime object never names an `elephc_curl_*` symbol: the bridge is reached
    /// only through the null-by-default slots, which a curl-free program never publishes.
    ///
    /// Matches WHOLE IDENTIFIERS, not substrings. The earlier version asked that every
    /// occurrence of a C name be followed immediately by `_fn`, which is false whenever
    /// one C name is a textual PREFIX of another: `elephc_curl_share_init` occurs inside
    /// the slot symbol `_elephc_curl_share_init_persistent_fn` followed by `_persistent_fn`,
    /// so a perfectly legal slot declaration read as a bridge reference. That fragility is
    /// why `crates/elephc-curl/src/share.rs` names its persistent entry point
    /// `elephc_curl_share_persistent_init` rather than `..._init_persistent`; the name is
    /// kept (renaming a published C symbol is churn for no gain) but the test no longer
    /// depends on it. Expanding each hit to its full identifier and comparing against the
    /// declared slot symbols is also STRICTER: a typo'd or stale `elephc_curl_*` name with
    /// no slot at all now fails, where the substring check never looked for one.
    #[test]
    fn the_shared_runtime_never_references_the_curl_bridge() {
        /// Expands `asm[start..start + len]` to the full `[A-Za-z0-9_]` identifier
        /// surrounding it.
        fn identifier_at(asm: &str, start: usize, len: usize) -> &str {
            let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
            let bytes = asm.as_bytes();
            let mut begin = start;
            while begin > 0 && is_ident(bytes[begin - 1]) {
                begin -= 1;
            }
            let mut end = start + len;
            while end < bytes.len() && is_ident(bytes[end]) {
                end += 1;
            }
            &asm[begin..end]
        }

        let allowed: std::collections::HashSet<&str> = crate::codegen_support::runtime::curl::slots::CURL_ABI_SLOTS
            .iter()
            .map(|(_, slot)| *slot)
            .collect();

        for target_name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let asm = runtime_for(target_name);
            // One scan for the whole family rather than one per row: any identifier that
            // mentions the bridge at all must be exactly a declared slot symbol.
            for (offset, needle) in asm.match_indices("elephc_curl_") {
                let identifier = identifier_at(&asm, offset, needle.len());
                assert!(
                    allowed.contains(identifier),
                    "{target_name} runtime names {identifier}, which is not one of the \
                     declared curl ABI slot symbols — the shared runtime must reach the \
                     bridge only through its null-by-default slots"
                );
            }
        }
    }

    /// Returns the emitted body of one runtime helper: from its label to the next
    /// `.globl` directive, which is where the following helper begins.
    fn helper_body<'a>(asm: &'a str, label: &str) -> &'a str {
        let start = asm
            .find(&format!("{label}:\n"))
            .unwrap_or_else(|| panic!("{label} must be emitted"));
        let rest = &asm[start..];
        match rest.find("\n.globl ") {
            Some(end) => &rest[..end],
            None => rest,
        }
    }

    /// The helpers whose bridge entry point returns a C `int32_t` and then reads a
    /// stack out-parameter must branch on the 32-BIT register, because both ABIs leave
    /// the upper half of the return register unspecified.
    ///
    /// This is pinned rather than merely commented because the failure is silent and
    /// nasty: `__rt_curl_easy_error` would take its SUCCESS path on a failed call and
    /// persist the out-parameter's length, reading past its 256-byte stack buffer into a
    /// PHP string; `__rt_curl_easy_getinfo_long` would do the same with whatever garbage
    /// its zeroed 8-byte out-parameter slot held. The sibling forwarders in
    /// `easy_scalar.rs` widen the answer explicitly instead, which is why only these
    /// three need the narrow branch.
    #[test]
    fn int32_bridge_returns_are_branched_at_32_bit_width() {
        for label in [
            "__rt_curl_easy_error",
            "__rt_curl_strerror",
            "__rt_curl_easy_getinfo_long",
            "__rt_curl_easy_getinfo_double",
            "__rt_curl_easy_str_op",
            "__rt_curl_version",
            "__rt_curl_multi_strerror",
            "__rt_curl_share_strerror",
        ] {
            for target_name in ["macos-aarch64", "linux-aarch64"] {
                let asm = runtime_for(target_name);
                let body = helper_body(&asm, label);
                assert!(
                    body.contains("cbz w0,"),
                    "{label} must branch on the 32-bit result on {target_name}:\n{body}"
                );
                assert!(
                    !body.contains("cbz x0,"),
                    "{label} must not branch on the full 64-bit result on {target_name}:\n{body}"
                );
            }
            let asm = runtime_for("linux-x86_64");
            let body = helper_body(&asm, label);
            assert!(
                body.contains("test eax, eax"),
                "{label} must branch on the 32-bit result on linux-x86_64:\n{body}"
            );
            assert!(
                !body.contains("test rax, rax"),
                "{label} must not branch on the full 64-bit result on linux-x86_64:\n{body}"
            );
        }
    }

    /// The unsupported-option warning goes through the shared diagnostic channel
    /// (`__rt_diag_warning`) and both halves of its message, so PHP's `display_errors`
    /// handling applies to it exactly as it does to every other warning. A direct stderr
    /// write here would bypass that, which is the shape this pins against.
    #[test]
    fn the_unsupported_option_warning_uses_the_shared_diagnostic_channel() {
        for target_name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let asm = runtime_for(target_name);
            let body = helper_body(&asm, "__rt_curl_warn_unsupported_option");
            assert!(
                body.contains("__rt_diag_warning"),
                "the warning must go through the shared channel on {target_name}:\n{body}"
            );
            for symbol in [
                "_diag_curl_setopt_unsupported_prefix",
                "_diag_curl_setopt_unsupported_suffix",
            ] {
                assert!(
                    body.contains(symbol),
                    "the warning must emit {symbol} on {target_name}:\n{body}"
                );
            }
            assert!(
                body.contains("__rt_itoa"),
                "the warning must format the option number on {target_name}:\n{body}"
            );
        }
    }

    /// `__rt_mixed_free_deep` routes resource kind 6 to the EASY destructor, kind 7 to the
    /// MULTI one, and kind 8 to the SHARE one, which is what makes a `CurlHandle`/
    /// `CurlMultiHandle`/`CurlShareHandle`/`CurlSharePersistentHandle` object's teardown
    /// release its libcurl handle.
    ///
    /// The branch target is matched by NAME rather than as a whole line, because local
    /// labels carry a platform-specific prefix (`L...` on macOS) that is not part of the
    /// contract being pinned.
    #[test]
    fn mixed_free_deep_routes_the_curl_kinds_to_their_destructors() {
        for (target_name, mnemonic, easy_compare, multi_compare, share_compare) in [
            ("macos-aarch64", "b.eq", "cmp x9, #6", "cmp x9, #7", "cmp x9, #8"),
            ("linux-aarch64", "b.eq", "cmp x9, #6", "cmp x9, #7", "cmp x9, #8"),
            ("linux-x86_64", "je", "cmp r9, 6", "cmp r9, 7", "cmp r9, 8"),
        ] {
            let asm = runtime_for(target_name);
            for (compare, arm, destructor, kind) in [
                (
                    easy_compare,
                    "__rt_mixed_free_deep_resource_curl",
                    "__rt_curl_easy_free",
                    6,
                ),
                (
                    multi_compare,
                    "__rt_mixed_free_deep_resource_curl_multi",
                    "__rt_curl_multi_free",
                    7,
                ),
                (
                    share_compare,
                    "__rt_mixed_free_deep_resource_curl_share",
                    "__rt_curl_share_free",
                    8,
                ),
            ] {
                assert!(
                    asm.contains(&format!("    {compare}\n")),
                    "{target_name} must test the resource kind against {kind}"
                );
                assert!(
                    asm.lines().any(|line| {
                        let line = line.trim();
                        line.starts_with(&format!("{mnemonic} ")) && line.ends_with(arm)
                    }),
                    "{target_name} must branch to {arm}"
                );
                assert!(
                    asm.contains(&format!("{arm}:\n")),
                    "{target_name} must define {arm}"
                );
                assert!(
                    asm.lines().any(|line| line.trim().ends_with(destructor)),
                    "{target_name} destructor arm must call {destructor}"
                );
            }
        }
    }


}

mod data_fixed {
    use super::*;

    use crate::codegen_support::runtime::data::fixed::*;
    use elephc_core::platform::{Arch, Platform};

    /// Each range of the builtin callable table is sorted by `__rt_strcasecmp` order, which the
    /// binary search in `__rt_is_callable_string` relies on, and the strict range comes first.
    #[test]
    fn callable_builtin_table_ranges_are_sorted_for_binary_search() {
        let strict = supported_builtin_function_names_for_profile(true);
        let order = callable_builtin_table_order();
        let (head, tail) = order.split_at(strict.len());
        assert!(head.iter().all(|name| strict.contains(name)));
        for range in [head, tail] {
            for pair in range.windows(2) {
                let key = |name: &str| name.to_ascii_lowercase().into_bytes();
                assert!(key(pair[0]) < key(pair[1]), "{} must sort before {}", pair[0], pair[1]);
            }
        }
    }

    /// Every common symbol carries at least 8-byte alignment, while the heap keeps its
    /// allocator-wide 16-byte granule alignment.
    ///
    /// This is a whole-section sweep rather than a spot check because the failure is silent at
    /// assembly time and only shows up at link time, once per program rather than once per
    /// symbol: `.comm sym, N, 3` means 8-byte alignment to Mach-O's assembler and 3-byte
    /// alignment to GNU as. An ELF build of an under-aligned symbol assembles fine and then
    /// fails to link with `relocation truncated to fit: R_AARCH64_LDST64_ABS_LO12_NC`, because
    /// that relocation encodes its displacement pre-shifted by 3 and cannot name an address
    /// that is not 8-byte aligned. `_stack_limit` took out every linux-aarch64 link this way.
    #[test]
    fn test_runtime_common_symbols_are_aligned_for_each_object_format() {
        for (platform, arch, expected, heap_expected) in [
            (Platform::MacOS, Arch::AArch64, "3", "4"),
            (Platform::Linux, Arch::AArch64, "8", "16"),
            (Platform::Linux, Arch::X86_64, "8", "16"),
        ] {
            let target = Target::new(platform, arch);
            let asm = emit_runtime_data_fixed(8_388_608, target, PhpVersion::Php85, elephc_codegen_support::RuntimeFeatures::all());

            let mut seen = 0usize;
            for line in asm.lines().filter(|line| line.starts_with(".comm ")) {
                seen += 1;
                let alignment = line.rsplit(',').next().unwrap().trim();
                let expected = if line.starts_with(".comm _heap_buf,") {
                    heap_expected
                } else {
                    expected
                };
                assert_eq!(
                    alignment, expected,
                    "{:?}/{:?} emitted `{}`, whose alignment operand is not the expected {}",
                    platform, arch, line, expected
                );
            }
            assert!(
                seen > 100,
                "expected the fixed runtime data to declare its usual common symbols, saw {}",
                seen
            );
        }
    }

    /// The per-fd `convert.iconv` write-filter option table exists only on Apple targets,
    /// whose iconv shares `//TRANSLIT` and `//IGNORE` per charset pair (#811).
    #[test]
    fn test_iconv_write_options_table_is_apple_only() {
        for (target, expected) in [
            (Target::new(Platform::MacOS, Arch::AArch64), true),
            (
                Target::new_apple(Arch::AArch64, elephc_core::platform::AppleVariant::IOS),
                true,
            ),
            (Target::new(Platform::Linux, Arch::AArch64), false),
            (Target::new(Platform::Linux, Arch::X86_64), false),
        ] {
            let asm = emit_runtime_data_fixed(8_388_608, target, PhpVersion::Php85, elephc_codegen_support::RuntimeFeatures::all());
            assert_eq!(asm.contains("_iconv_write_options"), expected, "{target:?}");
        }
    }

    /// Pins the stack-guard symbols in `.data`, aligned, rather than in `.comm`.
    ///
    /// A large `--heap-size` pushes the end of the common block past AArch64's ±4 GiB
    /// `ADRP` window; every compiled prologue reads `_stack_limit`, so it must stay near
    /// the text. Under-alignment previously broke linux-aarch64 linking.
    #[test]
    fn test_stack_limit_symbols_live_in_aligned_data() {
        let asm = emit_runtime_data_fixed(
            8_388_608,
            Target::new(Platform::Linux, Arch::AArch64),
            PhpVersion::Php85,
            elephc_codegen_support::RuntimeFeatures::all(),
        );

        assert!(asm.contains(".p2align 3\n.globl _stack_limit\n_stack_limit:\n    .quad 0\n"));
        assert!(asm.contains(
            ".p2align 3\n.globl _stack_limit_main\n_stack_limit_main:\n    .quad 0\n"
        ));
        assert!(!asm.contains(".comm _stack_limit,"));
    }

    /// Verifies the initial reporting mask follows PHP's version-specific `E_ALL` value.
    #[test]
    fn test_error_reporting_mask_tracks_php_profile() {
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let php84 = emit_runtime_data_fixed(8_388_608, target, PhpVersion::Php84, elephc_codegen_support::RuntimeFeatures::all());
        let php85 = emit_runtime_data_fixed(8_388_608, target, PhpVersion::Php85, elephc_codegen_support::RuntimeFeatures::all());

        assert!(php84.contains("_php_error_reporting:\n    .quad 32767\n"));
        assert!(php85.contains("_php_error_reporting:\n    .quad 30719\n"));
    }

    /// The function-pointer slots a *Rust* bridge crate resolves must be spelled with the
    /// platform's C-ABI mangling, not a hardcoded Mach-O underscore.
    ///
    /// Most common symbols here are private to the emitted assembly, so their name is
    /// self-consistent whatever it is. These six are different: `elephc-pdo` and
    /// `elephc-web` declare them as `extern "C" { static … }`, so the linker looks for
    /// `_name` on Mach-O and `name` on ELF. Emitting `_name` everywhere assembles fine on
    /// both and then fails every ELF link with `undefined reference to 'elephc_probe_route_fn'`
    /// — which is how a `--web` or PDO binary stopped linking on linux-aarch64 while every
    /// macOS job stayed green. Same silent-until-link shape as the alignment sweep above.
    #[test]
    fn test_bridge_resolved_slots_use_the_platform_c_abi_mangling() {
        // Derived from the bridge crates rather than pinned here: a hand-kept list would
        // silently stop covering the seventh slot someone adds. Reading the sources at
        // test time follows the same approach as the sentinel scans in `sentinels.rs`.
        let bridge_slots = declared_bridge_slots();
        assert!(
            bridge_slots.len() >= 6,
            "expected the bridge crates to declare their runtime slots, found {bridge_slots:?}"
        );
        for (platform, arch, prefix) in [
            (Platform::MacOS, Arch::AArch64, "_"),
            (Platform::Linux, Arch::AArch64, ""),
            (Platform::Linux, Arch::X86_64, ""),
        ] {
            let target = Target::new(platform, arch);
            let asm = emit_runtime_data_fixed(8_388_608, target, PhpVersion::Php85, elephc_codegen_support::RuntimeFeatures::all());
            for slot in &bridge_slots {
                let wanted = format!(".comm {prefix}{slot}, 8, ");
                assert!(
                    asm.contains(&wanted),
                    "{platform:?}/{arch:?} never declares `{wanted}…`; the bridge crate that \
                     resolves `{slot}` will fail to link"
                );
                // And the other spelling must be absent, or the wrong one satisfies the link
                // on one platform while the right one is missing on the other.
                let unwanted = if prefix.is_empty() {
                    format!(".comm _{slot}, ")
                } else {
                    format!(".comm {slot}, ")
                };
                assert!(
                    !asm.contains(&unwanted),
                    "{platform:?}/{arch:?} still declares `{unwanted}…`, the other platform's \
                     spelling of {slot}"
                );
            }
        }
    }

    /// Every `elephc_*` runtime slot a bridge crate resolves through the C ABI, read from
    /// the crates themselves so the check cannot fall behind them.
    ///
    /// Matches a declaration — `static elephc_x: usize;` — and not a definition, which is
    /// how the `#[cfg(test)]` stubs that give those crates their own zero slots
    /// (`static elephc_instr_io_fn: usize = 0;`) stay out of the list: a crate that
    /// defines the symbol itself constrains nothing about the runtime's spelling.
    fn declared_bridge_slots() -> Vec<String> {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("crates");
        let mut found = Vec::new();
        collect_extern_statics(&crates, &mut found);
        found.sort();
        found.dedup();
        found
    }

    /// Collects every runtime `.comm` symbol the bridge crates declare, by
    /// reading their sources — the test that holds the emitted set and the
    /// declared set to each other.
    fn collect_extern_statics(dir: &std::path::Path, found: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_extern_statics(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let Ok(body) = std::fs::read_to_string(&path) else {
                    continue;
                };
                for line in body.lines() {
                    let line = line.trim();
                    let Some(rest) = line.strip_prefix("static elephc_") else {
                        continue;
                    };
                    // A declaration ends at the type; a definition carries `= …`.
                    if line.contains('=') {
                        continue;
                    }
                    if let Some((name, _)) = rest.split_once(':') {
                        found.push(format!("elephc_{}", name.trim()));
                    }
                }
            }
        }
    }


}

mod emitters_tests {
    use super::*;

use crate::codegen_support::runtime::emitters::*;
use elephc_core::platform::{AppleVariant, Arch, Platform, Target};
use elephc_codegen_support::runtime::{arrays, buffers, pointers};

/// Full and native-only eval runtimes define scope APIs once and gate every Rust scope dependency.
#[test]
fn eval_scope_exports_are_unique_and_native_fragments_do_not_require_rust() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        for bridge in [false, true] {
            let mut emitter = Emitter::new(target);
            emit_runtime(&mut emitter, RuntimeFeatures {
                eval_scope: true,
                eval_bridge: bridge,
                ..RuntimeFeatures::none()
            });
            let asm = emitter.output();
            for entry in ["__elephc_eval_scope_free", "__elephc_eval_scope_set"] {
                let label = format!("{}:", target.extern_symbol(entry));
                assert_eq!(asm.lines().filter(|line| *line == label).count(), 1,
                    "{name}, bridge={bridge}: duplicate or missing {entry}");
            }
            for entry in ["__elephc_eval_scope_free_v2", "__elephc_eval_scope_set_v2", "__elephc_eval_scope_unset_v2", "__elephc_eval_context_free_v2"] {
                assert_eq!(asm.contains(&target.extern_symbol(entry)), bridge,
                    "{name}, bridge={bridge}: wrong dependency on {entry}");
            }
        }
    }
}

/// Independently discovered clone and handler dependencies emit their native helper families.
#[test]
fn generated_wrapper_dependencies_emit_native_runtime_helpers() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures {
            handler_state: true,
            object_clone: true,
            ..RuntimeFeatures::none()
        });
        let asm = emitter.output();
        for symbol in [
            "__rt_object_clone_shallow_boxed",
            "__rt_core_error_handler_pop",
            "__rt_core_exception_handler_pop",
        ] {
            assert!(
                asm.contains(&format!("{symbol}:")),
                "{name}: generated-wrapper runtime is missing {symbol}"
            );
        }
        assert!(
            !asm.contains("__elephc_eval_value_object_clone_shallow"),
            "{name}: native wrapper dependencies must not emit eval bridge exports"
        );
    }
}

/// Verifies that AArch64 runtime emits fiber routines.
#[test]
fn test_aarch64_runtime_emits_fiber_routines() {
    let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
    emit_runtime(&mut emitter, RuntimeFeatures::all());
    let asm = emitter.output();

    for sym in [
        "__rt_fiber_alloc_stack",
        "__rt_fiber_free_stack",
        "__rt_fiber_switch",
        "__rt_fiber_entry",
        "__rt_fiber_construct",
        "__rt_fiber_start",
        "__rt_fiber_resume",
        "__rt_fiber_suspend",
        "__rt_fiber_throw",
        "__rt_fiber_get_current",
        "__rt_fiber_get_return",
        "__rt_fiber_state_eq",
    ] {
        assert!(
            asm.contains(&format!(".globl {}\n", sym)),
            "fiber runtime missing global symbol {}",
            sym
        );
    }
}

/// Verifies optional regex helpers are omitted when the program does not reference them.
#[test]
fn test_runtime_can_omit_regex_helpers() {
    let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
    emit_runtime(&mut emitter, RuntimeFeatures::none());
    let asm = emitter.output();

    assert!(!asm.contains("__rt_preg_match:"));
    assert!(!asm.contains("__rt_preg_replace:"));
    assert!(!asm.contains("__rt_preg_split:"));
}

/// Verifies `addcslashes()` only pays for its helper when lowered code or the descriptor
/// invoker can reference it.
#[test]
fn test_runtime_can_gate_addcslashes_helper() {
    for target in [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ] {
        let mut omitted = Emitter::new(target);
        emit_runtime(&mut omitted, RuntimeFeatures::none());
        assert!(!omitted.output().contains("__rt_addcslashes:"), "{target:?}");

        let mut included = Emitter::new(target);
        emit_runtime(
            &mut included,
            RuntimeFeatures {
                addcslashes: true,
                ..RuntimeFeatures::none()
            },
        );
        assert!(included.output().contains("__rt_addcslashes:"), "{target:?}");
    }
}

/// Verifies the native UTF-8 case helpers are emitted only for programs that map case
/// without the mbstring bridge.
#[test]
fn test_runtime_can_gate_mb_case_helpers() {
    for target in [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ] {
        let mut omitted = Emitter::new(target);
        emit_runtime(&mut omitted, RuntimeFeatures::none());
        let omitted = omitted.output();
        assert!(!omitted.contains("__rt_mb_case_utf8:"), "{target:?}");
        assert!(!omitted.contains("__rt_mb_stripos_utf8:"), "{target:?}");

        let mut included = Emitter::new(target);
        emit_runtime(
            &mut included,
            RuntimeFeatures {
                mb_case: true,
                ..RuntimeFeatures::none()
            },
        );
        let included = included.output();
        assert!(included.contains("__rt_mb_case_utf8:"), "{target:?}");
        assert!(included.contains("__rt_mb_stripos_utf8:"), "{target:?}");
    }
}

/// Verifies the shared mbstring helper is omitted when neither AOT nor eval requires it.
#[test]
fn test_runtime_can_gate_mbstring_helpers() {
    let target = Target::new(Platform::MacOS, Arch::AArch64);
    let mut omitted = Emitter::new(target);
    emit_runtime(&mut omitted, RuntimeFeatures::none());
    assert!(!omitted.output().contains("__rt_mbstring_native:"));

    let mut included = Emitter::new(target);
    emit_runtime(
        &mut included,
        RuntimeFeatures {
            mbstring: true,
            ..RuntimeFeatures::none()
        },
    );
    assert!(included.output().contains("__rt_mbstring_native:"));
}

/// Verifies that Linux x86_64 uses the shared runtime surface.
#[test]
fn test_linux_x86_64_runtime_uses_shared_surface() {
    let mut emitter = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
    emit_runtime(&mut emitter, RuntimeFeatures::all());
    let asm = emitter.output();

    for sym in [
        "__rt_hash_count",
        "__rt_gc_note_child_ref",
        "__rt_incref",
        "__rt_decref_array",
        "__rt_json_encode_assoc",
        "__rt_preg_match",
        "__rt_fiber_alloc_stack",
    ] {
        assert!(
            asm.contains(&format!(".globl {}\n", sym)),
            "linux x86_64 shared runtime missing global symbol {}",
            sym
        );
    }
}

/// Every process-fatal buffer, pointer-null, and container-capacity helper named by
/// cdylib safety review must unwind an active boundary on all supported targets.
#[test]
fn test_remaining_runtime_fatals_escape_cdylib_boundaries() {
    let fatal_emitters: [(&str, fn(&mut Emitter)); 7] = [
        ("buffer bounds", buffers::emit_buffer_bounds_fail),
        ("buffer allocation size", buffers::emit_buffer_new),
        ("buffer registry exhaustion", buffers::emit_buffer_registry_fail),
        ("buffer use-after-free", buffers::emit_buffer_use_after_free),
        ("pointer null", pointers::emit_ptr_check_nonnull),
        ("array capacity", arrays::emit_array_new),
        ("hash capacity", arrays::emit_hash_new),
    ];
    for target in [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new(Platform::Linux, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ] {
        for (name, emit) in fatal_emitters {
            let mut emitter = Emitter::new_cdylib(target);
            emit(&mut emitter);
            let asm = emitter.output();
            assert!(
                asm.contains(elephc_codegen_support::cdylib::BOUNDARY_ACTIVE),
                "{name} omits the active-boundary check on {target:?}:\n{asm}"
            );
            assert!(
                asm.contains(elephc_codegen_support::cdylib::BOUNDARY_STATUS),
                "{name} omits runtime-failure status on {target:?}:\n{asm}"
            );
            assert!(
                asm.contains("__rt_throw_current"),
                "{name} cannot unwind to the host boundary on {target:?}:\n{asm}"
            );
        }
    }
}

/// Verifies PDO Tier-D callback adapters are emitted under `pdo_udf` on both targets.
#[test]
fn test_runtime_emits_pdo_call_collation_when_pdo_udf() {
    for (platform, arch) in [
        (Platform::MacOS, Arch::AArch64),
        (Platform::Linux, Arch::X86_64),
    ] {
        let mut emitter = Emitter::new(Target::new(platform, arch));
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();
        for sym in [
            "__rt_pdo_call_collation",
            "__rt_pdo_call_scalar",
            "__rt_pdo_call_agg_step",
            "__rt_pdo_call_agg_final",
        ] {
            assert!(
                asm.contains(&format!(".globl {}\n", sym)),
                "pdo_udf runtime missing {} for {:?}/{:?}",
                sym,
                platform,
                arch
            );
        }
    }
}

/// Verifies PDO Tier-D adapters are omitted when `pdo_udf` is not requested.
#[test]
fn test_runtime_omits_pdo_call_collation_without_pdo_udf() {
    let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
    emit_runtime(&mut emitter, RuntimeFeatures::none());
    let asm = emitter.output();
    assert!(!asm.contains("__rt_pdo_call_collation:"));
    assert!(!asm.contains(".globl __rt_pdo_call_collation\n"));
    assert!(!asm.contains("__rt_pdo_call_scalar:"));
    assert!(!asm.contains(".globl __rt_pdo_call_scalar\n"));
    assert!(!asm.contains(".globl __rt_pdo_call_agg_step\n"));
    assert!(!asm.contains(".globl __rt_pdo_call_agg_final\n"));
}

/// Verifies the full macOS AArch64 runtime still assembles once per-symbol
/// dead stripping is enabled. The real codegen path renames internal labels
/// to `L`-locals and appends a `.subsections_via_symbols` footer; under that
/// mode the Mach-O assembler rejects any conditional branch whose target is
/// another atom (another helper) or a non-local label. Assembling the
/// all-features runtime catches every such cross-helper conditional branch
/// at build time rather than letting it slip into a miscompiled binary.
#[test]
#[cfg(target_os = "macos")]
fn test_macos_dead_strip_runtime_assembles() {
    // Use the real runtime generation path (pic = false → macOS executable),
    // so the assembly is exactly what is linked, including label localization.
    let asm = elephc_codegen_support::runtime_hooks::generate_runtime_with_features_pic(
        8 * 1024 * 1024,
        Target::new(Platform::MacOS, Arch::AArch64),
        RuntimeFeatures::all(),
        false,
    );

    let dir = std::env::temp_dir().join(format!(
        "elephc_deadstrip_asm_{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let asm_path = dir.join("runtime.s");
    let obj_path = dir.join("runtime.o");
    std::fs::write(&asm_path, &asm).expect("write asm");

    let output = std::process::Command::new("as")
        .args(["-arch", "arm64", "-o"])
        .arg(&obj_path)
        .arg(&asm_path)
        .output()
        .expect("run as");
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        output.status.success(),
        "macOS dead-strip runtime failed to assemble:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Guards the atom invariant the assemble-only test cannot see: under macOS
/// `-dead_strip` an internal helper label is renamed to an `L`-local, which
/// is not a symbol, so a reference to it from *another* atom (helper) is not
/// a relocation the linker can follow. The target atom is then stripped even
/// though a live atom still branches into it, miscompiling silently — this is
/// the bug that made `foreach` over an associative array crash in
/// `__rt_mixed_unbox`. A cross-helper helper must instead use `label_shared`
/// (`.alt_entry`) so it stays a real symbol inside its atom.
///
/// This parses the real dead-strip runtime and asserts every `L__rt_*`
/// reference resolves within its defining atom. `.alt_entry` labels stay bare
/// (not `L`-localized) so they are correctly excluded; numeric local labels
/// never start an atom and are ignored.
#[test]
fn test_macos_dead_strip_no_cross_atom_internal_refs() {
    let asm = elephc_codegen_support::runtime_hooks::generate_runtime_with_features_pic(
        8 * 1024 * 1024,
        Target::new(Platform::MacOS, Arch::AArch64),
        RuntimeFeatures::all(),
        false,
    );

    // A token is an internal helper label iff it is an `L`-localized `__rt_*`
    // name (what `label()` produces under dead stripping). `.alt_entry`
    // helpers stay bare `__rt_*`, so they never match here.
    /// Returns whether an assembly token names a dead-strip-local runtime helper.
    fn is_internal(tok: &str) -> bool {
        tok.starts_with("L__rt_")
    }
    // True when `s` is a bare label definition body (no whitespace, label
    // characters only, not purely numeric → not an assembler-local `N:`).
    /// Returns whether a token can be a non-numeric assembly label definition.
    fn is_label_name(s: &str) -> bool {
        !s.is_empty()
            && !s.bytes().all(|b| b.is_ascii_digit())
            && s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.'))
    }

    let mut current_atom: &str = "<root>";
    let mut prev_alt_entry: Option<&str> = None;
    let mut owner: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    let mut refs: Vec<(&str, &str)> = Vec::new();

    for raw in asm.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if let Some(rest) = line.strip_prefix(".alt_entry ") {
            prev_alt_entry = Some(rest.trim());
            continue;
        }
        // Label definition: a single `name:` token on the line.
        if let Some(name) = line.strip_suffix(':') {
            if is_label_name(name) {
                if is_internal(name) {
                    owner.insert(name, current_atom);
                } else if prev_alt_entry != Some(name) {
                    // A real global symbol starts a new atom; an `.alt_entry`
                    // label stays inside the current atom (not a boundary).
                    current_atom = name;
                }
            }
            prev_alt_entry = None;
            continue;
        }
        prev_alt_entry = None;
        // Reference scan: collect `L__rt_*` tokens used as operands.
        for tok in line
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.')))
        {
            if is_internal(tok) {
                refs.push((current_atom, tok));
            }
        }
    }

    let mut violations: Vec<String> = refs
        .iter()
        .filter_map(|(atom, tok)| match owner.get(tok) {
            Some(def_atom) if def_atom != atom => {
                Some(format!("{tok} defined in {def_atom} but referenced from {atom}"))
            }
            _ => None,
        })
        .collect();
    violations.sort();
    violations.dedup();
    assert!(
        violations.is_empty(),
        "cross-atom references to internal `__rt_*` labels would be stripped \
         under -dead_strip (use label_shared/.alt_entry for cross-helper \
         targets):\n{}",
        violations.join("\n")
    );
}


/// `__rt_hash_slice` is emitted for EVERY supported target, and walks the source through the
/// insertion-order iterator rather than addressing it by key.
///
/// The helper exists because `array_slice()`'s `$offset`/`$length` count POSITIONS, which a hash
/// cannot answer without a walk (issue #683). The executable codegen shards run on
/// `macos-aarch64`, `linux-aarch64` and `linux-x86_64`; the two iOS targets are covered by
/// emission tests like this one, so a helper that silently stopped being emitted on one of them
/// would otherwise only surface as a wrong answer on a device.
///
/// The two calls asserted inside the body are the ones that make it a hash slice rather than a
/// clone: `__rt_hash_iter_next` is what gives positions their meaning, and `__rt_hash_new` is
/// what makes the result a table of its own instead of a view into the source.
#[test]
fn test_hash_slice_is_emitted_for_every_supported_target() {
    let targets = [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new_apple(Arch::AArch64, AppleVariant::IOS),
        Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
        Target::new(Platform::Linux, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ];

    for target in targets {
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();

        assert!(
            asm.contains(".globl __rt_hash_slice\n"),
            "{} did not emit __rt_hash_slice",
            target.as_str()
        );

        // The helper's own body: from its global directive to the next helper's.
        let start = asm
            .find(".globl __rt_hash_slice\n")
            .unwrap_or_else(|| panic!("{}: no __rt_hash_slice body", target.as_str()));
        let rest = &asm[start + ".globl __rt_hash_slice\n".len()..];
        let body = rest.find(".globl ").map_or(rest, |end| &rest[..end]);
        for callee in ["__rt_hash_iter_next", "__rt_hash_new", "__rt_hash_insert_owned"] {
            assert!(
                body.contains(callee),
                "{} must reach {callee} from __rt_hash_slice",
                target.as_str()
            );
        }
    }
}


/// `__rt_array_slice_str` is emitted for EVERY supported target, with the 16-byte slot the
/// string layout needs.
///
/// The helper exists because an indexed `array<string>` stores 16-byte `{pointer, length}` slots
/// while the shared slice helpers copy 8 bytes per element (issue #675). The executable codegen
/// shards run on `macos-aarch64`, `linux-aarch64` and `linux-x86_64`; the two iOS targets are
/// covered by emission tests like this one, so a helper that silently stopped being emitted —
/// or that asked `__rt_array_new` for the wrong slot width on one of them — would otherwise only
/// surface as a wrong answer on a device.
///
/// The slot width is asserted rather than assumed because it is the one number that makes this
/// helper different from its 8-byte siblings: get it wrong and the copy still runs, reading half
/// of each pair.
#[test]
fn test_array_slice_str_is_emitted_for_every_supported_target() {
    let targets = [
        Target::new(Platform::MacOS, Arch::AArch64),
        Target::new_apple(Arch::AArch64, AppleVariant::IOS),
        Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
        Target::new(Platform::Linux, Arch::AArch64),
        Target::new(Platform::Linux, Arch::X86_64),
    ];

    for target in targets {
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();

        assert!(
            asm.contains(".globl __rt_array_slice_str\n"),
            "{} did not emit __rt_array_slice_str",
            target.as_str()
        );

        // The helper's own body: from its global directive to the next helper's.
        let start = asm
            .find(".globl __rt_array_slice_str\n")
            .unwrap_or_else(|| panic!("{}: no __rt_array_slice_str body", target.as_str()));
        let rest = &asm[start + ".globl __rt_array_slice_str\n".len()..];
        let body = rest.find(".globl ").map_or(rest, |end| &rest[..end]);
        let slot_request = match target.arch {
            Arch::AArch64 => "mov x1, #16",
            Arch::X86_64 => "mov rsi, 16",
        };
        assert!(
            body.contains(slot_request),
            "{} must allocate the slice destination with 16-byte string slots ({slot_request})",
            target.as_str()
        );
        assert!(
            body.contains("__rt_array_push_str"),
            "{} must copy through the persisting string append helper",
            target.as_str()
        );
    }
}

/// The incremental JSON and serialize encoders write through the growable `__rt_strbuf_*`
/// output buffer (which reserves room before every append and moves to the heap past the
/// scratch arena) and keep each target's instruction set out of the other target's output.
///
/// A misplaced instruction is not cosmetic: an x86 `mov rdi, ...` line inside the AArch64
/// runtime makes every program that uses `serialize()` fail to assemble, so this pins both the
/// buffer protocol and the target split for the three encoders that write incrementally.
#[test]
fn serialize_and_json_encoders_emit_the_capacity_guard_for_their_own_architecture() {
    for name in ["macos-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let aarch64 = name.contains("aarch64");
        let mut object = Emitter::new(target);
        elephc_codegen_support::runtime::system::emit_json_encode_object(&mut object);
        let object = object.output();
        let mut array = Emitter::new(target);
        elephc_codegen_support::runtime::system::emit_json_encode_array_dynamic(&mut array);
        let array = array.output();
        let mut serialize = Emitter::new(target);
        elephc_codegen_support::runtime::system::emit_serialize(&mut serialize);
        let serialize = serialize.output();
        for (what, asm) in [("json object", object), ("json array", array), ("serialize", serialize)] {
            assert!(
                asm.contains("__rt_strbuf_"),
                "{name} {what}: encoder never goes through the growable output buffer"
            );
            if aarch64 {
                assert!(
                    !asm.contains("QWORD PTR") && !asm.contains("rbp"),
                    "{name} {what}: x86 instruction leaked into AArch64 output: {}",
                    asm.lines().find(|line| line.contains("QWORD PTR") || line.contains("rbp")).unwrap_or("")
                );
            } else {
                assert!(
                    !asm.contains(" x11") && !asm.contains("x29"),
                    "{name} {what}: AArch64 instruction leaked into x86_64 output"
                );
            }
        }
    }
}

/// The capacity guard and its fatal exit are emitted for every supported architecture.
#[test]
fn concat_headroom_guard_is_emitted_for_every_architecture() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();
        assert!(asm.contains("__rt_concat_headroom:"), "{name}: missing headroom guard");
        assert!(asm.contains("__rt_concat_overflow:"), "{name}: missing capacity fatal exit");
        assert!(asm.contains("_concat_overflow_msg"), "{name}: missing capacity diagnostic");
    }
}

/// The complete x86_64 runtime must cross-assemble after the growable string, C-string, and
/// callback-output changes. This catches Intel-syntax, register, and relocation mistakes that
/// the AArch64-only local executables cannot exercise.
#[test]
fn x86_64_runtime_cross_assembles() {
    let target = Target::parse("linux-x86_64").unwrap();
    // The all-features build covers every gated helper; the empty build covers the
    // fallback arms (notably the user-wrapper-disabled `__rt_fopen` path).
    for (label, features) in [
        ("all", RuntimeFeatures::all()),
        ("none", RuntimeFeatures::none()),
    ] {
        let mut emitter = Emitter::new(target);
        emitter.concat_capacity = 8 * 1024 * 1024;
        emitter.emit_text_prelude();
        emit_runtime(&mut emitter, features);
        let mut asm = emitter.output();
        asm.push('\n');
        asm.push_str(&elephc_codegen_support::runtime::emit_runtime_data_fixed(
            8 * 1024 * 1024,
            target,
            elephc_core::php_version::PhpVersion::Php85,
            features,
        ));
        // CI's linux-aarch64 runner does not install clang; the test still runs on
        // linux-x86_64 and macOS. Skip rather than turn a missing cross tool into a
        // failure that hides the runtime defects this test is meant to catch.
        let clang_available = std::process::Command::new("clang")
            .arg("--version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false);
        if !clang_available {
            eprintln!("clang unavailable; skipping x86_64 runtime cross-assembly");
            return;
        }
        let dir = std::env::temp_dir().join(format!(
            "elephc-x86-asm-{}-{label}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("rt.s");
        let obj = dir.join("rt.o");
        std::fs::write(&src, asm).unwrap();
        let status = std::process::Command::new("clang")
            .args(["-target", "x86_64-unknown-linux-gnu", "-c"])
            .arg(&src)
            .arg("-o")
            .arg(&obj)
            .status()
            .expect("clang available");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            status.success(),
            "x86_64 runtime must cross-assemble with {label} features"
        );
    }
}

/// x86_64 heap-backed transient reservations must carry the full ELPH kind word.
#[test]
fn x86_heap_transient_stamps_use_the_full_heap_magic() {
    let target = Target::parse("linux-x86_64").unwrap();
    let asm = elephc_codegen_support::runtime_hooks::generate_runtime_with_features(
        8_388_608,
        target,
        elephc_codegen_support::RuntimeFeatures::all(),
    );
    let magic = elephc_codegen_support::sentinels::x86_64_heap_kind_word(
        elephc_codegen_support::sentinels::CONCAT_TEMP_HEAP_KIND,
    );
    for label in ["__rt_json_decode:", "__rt_grapheme_strrev:"] {
        let start = asm.find(label).unwrap_or_else(|| panic!("missing {label}"));
        let section = &asm[start..];
        assert!(
            section.contains(&format!("mov r8, {magic}")),
            "{label} must stamp the full x86_64 transient heap kind word"
        );
    }
}

/// `preg_match` capture rejects the removed `/e` modifier before PCRE2 compilation.
///
/// `__rt_preg_strip` marks `/e` with bit 30. The POSIX wrapper accepts that bit, so every
/// capture helper — including the iOS AArch64 emitters — must branch to the false sentinel
/// first. Count-only helpers reject the same bit.
#[test]
fn preg_match_capture_rejects_removed_e_modifier_before_compile() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_runtime(
            &mut emitter,
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            },
        );
        let asm = emitter.output();
        let (reject, fail_sentinel) = match target.arch {
            Arch::AArch64 => (
                "tbnz x3, #30, __rt_preg_match_capture_compile_fail",
                "mov x0, #-1",
            ),
            Arch::X86_64 => (
                "jc __rt_preg_match_capture_compile_fail_linux_x86_64",
                "mov rax, -1",
            ),
        };
        let body = helper_body(&asm, "__rt_preg_match_capture");
        let reject_at = body.find(reject).unwrap_or_else(|| {
            panic!("{name}: capture helper does not reject the /e marker ({reject})")
        });
        let compile_at = body.find("elephc_pcre2_v1_compile").unwrap_or_else(|| {
            panic!("{name}: capture helper does not compile")
        });
        assert!(
            reject_at < compile_at,
            "{name}: /e rejection must run before PCRE2 compilation"
        );
        assert!(
            body.contains(fail_sentinel),
            "{name}: capture failure must return the -1 false sentinel"
        );
        let count = helper_body(&asm, "__rt_preg_match");
        let count_reject = match target.arch {
            Arch::AArch64 => "tbnz x3, #30, __rt_preg_match_fail",
            Arch::X86_64 => "jc __rt_preg_match_fail_linux_x86_64",
        };
        assert!(
            count.contains(count_reject),
            "{name}: count-only preg_match must reject /e"
        );
    }
}

/// `__rt_preg_strip` records PHP's `/r` modifier as the shim's private
/// `PCRE2_EXTRA_CASELESS_RESTRICT` bit on every supported target.
#[test]
fn preg_strip_records_caseless_restrict_modifier() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_runtime(
            &mut emitter,
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            },
        );
        let asm = emitter.output();
        let body = helper_body(&asm, "__rt_preg_strip");
        let (compare, materialize, record) = match target.arch {
            Arch::AArch64 => ("cmp w9, #114", "mov x12, #0x80000", "orr x3, x3, x12"),
            Arch::X86_64 => ("cmp r8d, 114", "or rcx, 0x80000", "or rcx, 0x80000"),
        };
        assert!(
            body.contains(compare),
            "{name}: __rt_preg_strip does not inspect the /r modifier"
        );
        assert!(
            body.contains(materialize),
            "{name}: __rt_preg_strip does not materialize the /r compile flag"
        );
        assert!(
            body.contains(record),
            "{name}: __rt_preg_strip does not record PCRE2_EXTRA_CASELESS_RESTRICT"
        );
    }
}

/// Returns the text of one runtime helper, from its label through the next global symbol.
fn helper_body<'a>(asm: &'a str, name: &str) -> &'a str {
    let marker = format!("{name}:\n");
    let start = asm
        .find(&marker)
        .unwrap_or_else(|| panic!("missing helper {name}"));
    let rest = &asm[start + marker.len()..];
    rest.find(".globl ").map_or(rest, |end| &rest[..end])
}

/// Every runtime routine that allocates and throws an exception reserves the whole Throwable
/// payload and initializes its metadata word, which creation then replaces with a trace cell.
#[test]
fn runtime_raise_sites_initialize_the_whole_throwable_payload() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut emitter = Emitter::new(Target::parse(name).unwrap());
        emit_runtime(&mut emitter, RuntimeFeatures::all());
        let asm = emitter.output();
        let lines: Vec<&str> = asm.lines().map(str::trim).collect();
        let is_call = |line: &str, symbol: &str| {
            ["bl ", "call ", "b ", "jmp "].iter().any(|call| {
                line.strip_prefix(call).and_then(|rest| rest.split_whitespace().next())
                    .is_some_and(|target| target.trim_start_matches('_') == symbol)
            })
        };
        let mut sites = 0;
        let mut faults: Vec<String> = Vec::new();
        let mut allocation = None;
        for (index, line) in lines.iter().enumerate() {
            if is_call(line, "rt_heap_alloc") {
                allocation = Some(index);
            } else if line.starts_with("ret") {
                allocation = None;
            } else if is_call(line, "rt_throw_current") {
                let Some(start) = allocation.take() else { continue };
                let site = &lines[start.saturating_sub(4)..=index];
                if !site.iter().any(|line| line.contains("_exc_value")) { continue; }
                // Class -3 marks the forced unwind of a coroutine, which PHP code never receives.
                let unwinds_coroutine = site.iter().any(|line| {
                    let code = ["//", ";", " # "].iter().fold(*line, |code, mark| code.split(mark).next().unwrap_or(code));
                    let code = code.trim_end();
                    code.ends_with(", #-3") || code.ends_with("[rax], -3")
                });
                if unwinds_coroutine { continue; }
                sites += 1;
                let text = site.join("\n");
                let size = site[..4].iter().any(|line| {
                    ["mov x0, #56", "mov rax, 56", "mov eax, 56"].iter().any(|size| line.starts_with(size))
                });
                if !size { faults.push(format!("{name}: a thrown object is smaller than a Throwable:\n{text}")); }
                let word = site.iter().any(|line| {
                    (line.starts_with("str ") && line.contains(", #32]"))
                        || (line.starts_with("mov QWORD PTR") && line.contains("+ 32],"))
                });
                if !word { faults.push(format!("{name}: the metadata word stays uninitialized:\n{text}")); }
            }
        }
        assert!(faults.is_empty(), "{}", faults.join("\n\n"));
        assert!(sites > 20, "{name}: only {sites} raise sites were recognized");
    }
}

}

mod eval_bridge_runtime_builtin_dispatch {
    use super::*;

    use crate::codegen_support::runtime::eval_bridge::runtime_builtin_dispatch::*;
    use elephc_core::platform::{Arch, Platform, Target};

    /// Emits the version-one runtime dispatcher for one target.
    fn emit_for(target: Target) -> String {
        let mut emitter = Emitter::new(target);
        match target.arch {
            Arch::AArch64 => emit_aarch64_runtime_builtin_dispatch(&mut emitter, RuntimeFeatures::all()),
            Arch::X86_64 => emit_x86_64_runtime_builtin_dispatch(&mut emitter, RuntimeFeatures::all()),
        }
        emitter.output()
    }

    /// Verifies both target backends export the versioned typed dispatcher and fail closed.
    #[test]
    fn runtime_builtin_dispatch_is_emitted_for_all_supported_architectures() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::parse("ios-arm64").unwrap(),
            Target::parse("ios-sim-arm64").unwrap(),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            let symbol = target.extern_symbol("__elephc_runtime_builtin_call_v1");
            assert!(asm.contains(&format!("{symbol}:")), "{target:?}:\n{asm}");
            assert!(asm.contains("runtime_builtin_v1_unsupported"), "{target:?}:\n{asm}");
        }
    }

    /// Routes registered capture IDs through the V4 host on every supported target.
    #[test]
    fn runtime_builtin_dispatch_routes_capture_references() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let asm = emit_for(Target::parse(name).unwrap());
            for id in [RuntimeBuiltinId::MbEreg, RuntimeBuiltinId::MbEregi] {
                assert!(asm.contains(&format!("__elephc_runtime_builtin_v1_mbstring_{}", id.as_u32())),
                    "{name}: registered capture binding must have a boxed dispatch route");
            }
            assert!(asm.contains(&format!("__elephc_runtime_builtin_v1_mbstring_{}", RuntimeBuiltinId::MbEregMatch.as_u32())));
            assert!(asm.contains("__rt_mbstring_capture_invoke"), "{name}");
        }
    }

    /// Assembles capture dispatch with and without its native provider on all supported targets.
    #[test]
    #[ignore = "requires clang with ELF AArch64/x86_64 and Apple AArch64 assembler support"]
    fn runtime_builtin_dispatch_assembles_mbstring_capture_targets() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!("mbstring-eval-capture-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        for (name, triple) in [
            ("linux-x86_64", "x86_64-linux-gnu"), ("linux-aarch64", "aarch64-linux-gnu"),
            ("macos-aarch64", "arm64-apple-macos11"), ("ios-arm64", "arm64-apple-ios13"),
            ("ios-sim-arm64", "arm64-apple-ios13-simulator"),
        ] {
            for mbregex in [false, true] {
                let target = Target::parse(name).unwrap();
                let mut emitter = Emitter::new(target);
                if target.arch == Arch::X86_64 { emitter.raw(".intel_syntax noprefix"); }
                emitter.raw(".text");
                let features = RuntimeFeatures { mbregex, ..RuntimeFeatures::all() };
                match target.arch {
                    Arch::AArch64 => emit_aarch64_runtime_builtin_dispatch(&mut emitter, features),
                    Arch::X86_64 => emit_x86_64_runtime_builtin_dispatch(&mut emitter, features),
                }
                let assembly = emitter.output();
                assert_eq!(assembly.contains("__rt_mbstring_capture_invoke"), mbregex, "{name}");
                let input = directory.join(format!("{name}-{mbregex}.s"));
                std::fs::write(&input, assembly).unwrap();
                let output = std::process::Command::new("clang").args(["-target", triple, "-c"]).arg(&input)
                    .arg("-o").arg(input.with_extension("o")).output().expect("clang is required for this explicit target check");
                assert!(output.status.success(), "{name}, mbregex={mbregex}: {}", String::from_utf8_lossy(&output.stderr));
            }
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// Verifies representative types, math, strings, arrays, and I/O IDs have dispatch arms.
    #[test]
    fn runtime_builtin_dispatch_covers_each_migrated_family() {
        let asm = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        for label in [
            "runtime_builtin_v1_boolval_x86",
            "runtime_builtin_v1_abs_x86",
            "runtime_builtin_v1_strrev_x86",
            "runtime_builtin_v1_array_key_exists_x86",
            "runtime_builtin_v1_ob_get_level_x86",
        ] {
            assert!(asm.contains(label), "missing {label}:\n{asm}");
        }
    }

    /// Verifies the generated runtime preserves PHP's false sentinel for
    /// `ob_get_length()` when no output buffer is active on both architectures.
    #[test]
    fn ob_get_length_boxes_false_without_an_active_buffer() {
        for (target, label, exit_branch, zero_instruction) in [
            (
                Target::new(Platform::Linux, Arch::AArch64),
                "__elephc_runtime_builtin_v1_ob_length_false:\n",
                "b __elephc_runtime_builtin_v1_result",
                "mov x0, #0",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "__elephc_runtime_builtin_v1_ob_length_false_x86:\n",
                "jmp __elephc_runtime_builtin_v1_result_x86",
                "xor edi, edi",
            ),
        ] {
            let asm = emit_for(target);
            let false_arm = asm
                .split(label)
                .nth(1)
                .unwrap_or_else(|| panic!("missing false arm for {target:?}:\n{asm}"))
                .split_once(exit_branch)
                .expect("false arm must exit through the shared result branch")
                .0;
            let bool_boxer = target.extern_symbol("__elephc_eval_value_bool");
            let null_boxer = target.extern_symbol("__elephc_eval_value_null");
            assert!(
                false_arm.contains(zero_instruction),
                "false arm must materialize zero for {target:?}:\n{false_arm}"
            );
            assert!(
                false_arm.contains(&bool_boxer),
                "false arm must use the boolean boxer for {target:?}:\n{false_arm}"
            );
            assert!(
                !false_arm.contains(&null_boxer),
                "false arm must not use the null boxer for {target:?}:\n{false_arm}"
            );
        }
    }


}

mod filter_regex {
    use super::*;

    use crate::codegen_support::runtime::filter_regex::*;
    use elephc_core::platform::{Platform, Target};

    /// The filter helpers are emitted only for programs that inject the filter prelude.
    #[test]
    fn filter_regex_symbol_is_emitted_with_the_filter_feature() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = elephc_codegen_support::runtime_hooks::generate_runtime_with_features(
                8_388_608,
                target,
                elephc_codegen_support::RuntimeFeatures {
                    filter: true,
                    ..elephc_codegen_support::RuntimeFeatures::none()
                },
            );
            assert!(asm.contains("filter_pcre2_compile_check"), "{target:?}");
            assert!(asm.contains("filter_preg_match"), "{target:?}");
        }
    }

    /// The bridge references these symbols only when it is linked.
    #[test]
    fn filter_regex_symbols_are_absent_without_filter() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = elephc_codegen_support::runtime_hooks::generate_runtime_with_features(
                8_388_608,
                target,
                elephc_codegen_support::RuntimeFeatures::none(),
            );
            assert!(!asm.contains("filter_pcre2_compile_check"), "{target:?}");
            assert!(!asm.contains("filter_preg_match"), "{target:?}");
        }
    }

    /// The matching entry point calls the shared PCRE2 runtime when regex is enabled.
    #[test]
    fn filter_preg_match_calls_shared_runtime_with_regex() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = elephc_codegen_support::runtime_hooks::generate_runtime_with_features(
                8_388_608,
                target,
                elephc_codegen_support::RuntimeFeatures {
                    filter: true,
                    regex: true,
                    ..elephc_codegen_support::RuntimeFeatures::none()
                },
            );
            assert!(asm.contains("filter_preg_match"), "{target:?}");
            assert!(asm.contains("__rt_preg_match"), "{target:?}");
            assert!(asm.contains("_preg_last_error"), "{target:?}");
            assert!(asm.contains("_preg_exec_error"), "{target:?}");
        }
    }


}

mod io_user_wrapper_unbox {
    use super::*;

    use crate::codegen_support::runtime::io::user_wrapper_unbox::*;
    use elephc_core::platform::{Platform, Target};
    use elephc_codegen_support::runtime::emit_runtime;
    use elephc_codegen_support::RuntimeFeatures;

    /// Every helper that reads a wrapper result as a raw scalar must route through the
    /// conversion, on BOTH architectures.
    ///
    /// Two of those families have no behavioural reproducer: no wrapper body written so
    /// far makes `stream_open` or the path ops infer a `Mixed` return, so their mask bit
    /// is never set and removing their conversion changes no observable output. That is
    /// exactly why they need a structural check — a behavioural test cannot tell whether
    /// their wiring is present or has rotted away.
    #[test]
    fn every_scalar_reading_helper_routes_through_the_unbox_conversion() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(Target::new(platform, arch));
            emitter.emit_text_prelude();
            emit_runtime(&mut emitter, RuntimeFeatures::all());
            let asm = emitter.output();
            let call = if arch == Arch::X86_64 {
                "call __rt_wrapper_unbox_int"
            } else {
                "bl __rt_wrapper_unbox_int"
            };
            let sites = asm.matches(call).count();
            assert!(
                sites >= 11,
                "{arch:?}: only {sites} call sites convert a boxed scalar result; the seven \
                 stream slots plus stream_open, dir_opendir, the path ops and rename should \
                 all be wired"
            );
            assert!(
                asm.contains("__rt_wrapper_unbox_int:"),
                "{arch:?}: the conversion helper itself must be emitted"
            );
        }
    }


}

mod reference_cells_mixed_payload {
    use super::*;

    use crate::codegen_support::runtime::reference_cells::mixed_payload::*;
    use elephc_core::platform::Target;

    /// Every target owns a promoted Mixed constructor cell and retires its replaced placeholder.
    #[test]
    fn promoted_mixed_constructor_reference_ownership_on_every_target() {
        let source = "<?php class OwnedMixedConstructor { \
            public function __construct(public mixed &$value = 'default') {} } \
            class OwnedMixedChild extends OwnedMixedConstructor {} \
            class OwnedPrivateMixedConstructor { \
                public function __construct(private mixed &$value) {} } \
            class OwnedPrivateMixedShadow extends OwnedPrivateMixedConstructor { \
                public string $value = 'shadow'; } \
            function makeOwnedMixed(mixed $value): OwnedMixedChild { \
                return new OwnedMixedChild($value); } \
            function makeFreshOwnedMixed(): OwnedMixedConstructor { \
                return new OwnedMixedConstructor($fresh); } \
            function makeDynamicOwnedMixed(string $class): mixed { \
                $value = 'before'; $object = new $class($value); \
                $value = 'after'; return $object; } \
            $object = makeOwnedMixed('initial'); $object->value = 'updated'; \
            $freshObject = makeFreshOwnedMixed();";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let module = elephc_codegen_support::runtime_hooks::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."), target,
            );
            for class in ["OwnedMixedConstructor", "OwnedMixedChild", "OwnedPrivateMixedConstructor", "OwnedPrivateMixedShadow"] {
                assert!(module.class_infos[class].property_slot_owns_reference(0), "{name}: {class}");
            }
            let dynamic = module.functions.iter().find(|function| function.name == "makeDynamicOwnedMixed").unwrap();
            assert_eq!(dynamic.instructions.iter().filter(|inst| inst.op == elephc_ir::Op::ObjectNew).count(), 4,
                "{name}: inherited constructors retain normalization beneath private property shadows");
            let user = elephc_codegen_support::runtime_hooks::generate_user_asm_from_ir(&module, false, false).unwrap();
            assert!(user.contains("__rt_reference_cell_retain_mixed"), "{name}: constructor retains its binding");
            assert!(user.contains("__rt_reference_cell_release"), "{name}: placeholder owner retires");
            let mut emitter = Emitter::new(target);
            emit_retain_mixed(&mut emitter);
            let runtime = emitter.output();
            assert!(runtime.contains("__rt_reference_cell_owner"), "{name}: reuse exact managed owners");
            assert!(runtime.contains("__rt_reference_cell_promote_mixed"), "{name}: borrowed slots share a persistent wrapper");
            assert!(!runtime.contains("__rt_mixed_clone"), "{name}: keep the original PHP reference identity");
        }
    }


}

mod reference_cells_property_payload {
    use super::*;
    use crate::codegen_support::runtime::reference_cells::property_payload::*;

    use elephc_core::platform::Target;
    use elephc_codegen_support::sentinels::{SERPROP_REFERENCE_PROPERTY_FLAG,
        SERPROP_MIXED_REFERENCE_PROPERTY_FLAG, CANONICAL_SCALAR_PROPERTY_FLAG};

    /// Serialization rows retain each logical tag independently of native cell indirection.
    fn verify_native_reference_serialization_metadata(name: &str) {
        let source = "<?php class SerializationCellLayout { public string $text = 'text'; \
            public mixed $value = 1; public mixed $missing; public int|string $choice = 1; \
            public function &textRef(): string { return $this->text; } \
            public function &choiceRef(): int|string { return $this->choice; } } \
            class BorrowedSerializationCell { public function __construct(public string &$text) {} } \
            $code = $argc > 0 ? '' : 'echo 1;'; eval($code);";
        let target = Target::parse(name).unwrap();
        let module = elephc_codegen_support::runtime_hooks::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."), target,
        );
        let class = &module.class_infos["SerializationCellLayout"];
        let assembly = elephc_codegen_support::runtime_hooks::generate_user_asm_from_ir(&module, false, false).unwrap();
        let marker = format!("_class_serprop_{}:\n", class.class_id);
        let rows = assembly.split_once(&marker).unwrap().1
            .split_once(".globl _class_serprop_declaring_").unwrap().0;
        assert_eq!(rows.matches(&format!("    .quad {}\n", SERPROP_REFERENCE_PROPERTY_FLAG | SERPROP_MIXED_REFERENCE_PROPERTY_FLAG | 7)).count(), 2,
            "{name}: Mixed value and uninitialized slots remain distinct from their cell pointers");
        assert_eq!(rows.matches(&format!("    .quad {}\n", SERPROP_REFERENCE_PROPERTY_FLAG | 7)).count(), 1,
            "{name}: the constrained union keeps its existing payload representation");
        let scalar_tag = SERPROP_REFERENCE_PROPERTY_FLAG | CANONICAL_SCALAR_PROPERTY_FLAG | 1;
        assert!(rows.contains(&format!("    .quad {scalar_tag}\n")),
            "{name}: owned scalar metadata authenticates physical shape without changing the logical tag");
        let borrowed_class = &module.class_infos["BorrowedSerializationCell"];
        let marker = format!("_class_serprop_{}:\n", borrowed_class.class_id);
        let borrowed = assembly.split_once(&marker).unwrap().1
            .split_once(".globl _class_serprop_declaring_").unwrap().0;
        assert!(borrowed.contains(&format!("    .quad {}\n", SERPROP_REFERENCE_PROPERTY_FLAG | 1)),
            "{name}: borrowed constructor slots must never grant header access");
        let marker = format!("_class_vd_desc_{}:\n", class.class_id);
        let dump = assembly.split_once(&marker).unwrap().1
            .split_once(".globl _class_prop_desc_").unwrap().0;
        assert_eq!(dump.matches(&format!("    .quad {}\n", SERPROP_REFERENCE_PROPERTY_FLAG | 7)).count(), 3,
            "{name}: dump and serialization agree on Mixed cell indirection");
        assert!(dump.contains(&format!("    .quad {scalar_tag}\n")),
            "{name}: dump preserves the raw string's logical tag");
    }

    /// Schedules the fixture once per supported target.
    mod native_reference_serialization_metadata_on_every_target {
        use super::*;
        /// Verifies the fixture on macos-aarch64.
        #[test]
        fn macos_aarch64() { verify_native_reference_serialization_metadata("macos-aarch64"); }
        /// Verifies the fixture on ios-arm64.
        #[test]
        fn ios_arm64() { verify_native_reference_serialization_metadata("ios-arm64"); }
        /// Verifies the fixture on ios-sim-arm64.
        #[test]
        fn ios_sim_arm64() { verify_native_reference_serialization_metadata("ios-sim-arm64"); }
        /// Verifies the fixture on linux-aarch64.
        #[test]
        fn linux_aarch64() { verify_native_reference_serialization_metadata("linux-aarch64"); }
        /// Verifies the fixture on linux-x86_64.
        #[test]
        fn linux_x86_64() { verify_native_reference_serialization_metadata("linux-x86_64"); }
    }


}

mod reference_cells_property_unset {
    use super::*;

    use crate::codegen_support::runtime::reference_cells::property_unset::*;
    use elephc_core::platform::Target;
    use std::path::Path;

    /// Selected runtimes move the physical type source before the displaced cell can run PHP.
    #[test]
    fn native_reference_unset_rebinds_before_retiring_the_old_cell() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_property_unset(&mut emitter, true);
            let assembly = emitter.output();
            let publish = if target.arch == Arch::AArch64 { "str x0, [x10]" }
                else { "mov QWORD PTR [r10], rax" };
            let rebound = assembly.find("__elephc_reference_sources_rebind_v1").unwrap();
            let associated = assembly.find("__rt_reference_source_associate_native").unwrap();
            let release = assembly.find("__rt_decref_any").unwrap();
            assert!(assembly.find(publish).unwrap() < rebound && rebound < associated && associated < release,
                "{name}: the old wrapper loses this binding before a destructor can assign through it");
            let mut emitter = Emitter::new(target);
            emit_property_unset(&mut emitter, false);
            assert!(!emitter.output().contains("__elephc_reference_sources"),
                "{name}: ordinary runtimes must not gain a native registry dependency");
        }
    }

    /// Every ABI detaches the object's cell before a release can execute a destructor.
    #[test]
    fn owned_reference_unset_publishes_before_release_on_every_target() {
        let source = "<?php class ReferenceUnsetTarget { public string $value = 'old'; \
            public function &valueRef(): string { return $this->value; } } \
            $object = new ReferenceUnsetTarget(); $alias =& $object->valueRef(); unset($object->value);";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let module = elephc_codegen_support::runtime_hooks::lower_source_at_for_target(
                source, Path::new("main.php"), Path::new("."), target,
            );
            let user = elephc_codegen_support::runtime_hooks::generate_user_asm_from_ir(&module, false, false).unwrap();
            assert!(user.contains("__rt_reference_property_unset"), "{name}: native detach call");
            let mut emitter = Emitter::new(target);
            emit_property_unset(&mut emitter, false);
            let runtime = emitter.output();
            let publish = if target.arch == Arch::AArch64 { "str x0, [x10]" }
                else { "mov QWORD PTR [r10], rax" };
            let release = runtime.find("__rt_decref_any").unwrap();
            assert!(runtime.find(publish).is_some_and(|position| position < release), "{name}: detach before destructor");
        }
    }


}

mod reference_cells_static_cells {
    use super::*;

    use crate::codegen_support::runtime::reference_cells::static_cells::*;
    use elephc_core::platform::Target;

    /// Every supported ABI allocates a real cell and detaches its binding before PHP retirement.
    #[test]
    fn static_mixed_reference_cells_transfer_and_retire_on_every_target() {
        assert_eq!(BINDING_BYTES, 24);
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(elephc_core::platform::Target::parse(name).unwrap());
            emit(&mut emitter);
            let assembly = emitter.output();
            let (promote, release) = assembly.split_once("__rt_reference_static_mixed_release:").unwrap();
            assert!(promote.find("__rt_reference_cell_new").unwrap()
                < promote.find("__rt_reference_cell_promote_mixed").unwrap(), "{name}: allocate before canonical promotion");
            assert!(!promote.contains("__rt_reference_cell_owner"), "{name}: a BSS binding has no heap header");
            let detached = release.find(if name == "linux-x86_64" {
                "mov QWORD PTR [r10 + 16], 0"
            } else { "str xzr, [x10, #16]" }).unwrap();
            let unbind = release.find("__elephc_reference_sources_unbind_v1").unwrap();
            let retire = release.find("__rt_reference_cell_release").unwrap();
            assert!(detached < unbind && unbind < retire, "{name}: detachment and weak metadata precede PHP cleanup");
        }
    }

    /// Native and Reflection reads share a borrowed payload, while main cleanup retires the binding.
    #[test]
    fn static_mixed_reference_readers_and_main_cleanup_cover_every_target() {
        let source = r#"<?php
class StaticCellReadBase { public static mixed $value = 41; }
class StaticCellReadChild extends StaticCellReadBase {}
function staticCellReadViews(): void {
    echo StaticCellReadBase::$value, '|', StaticCellReadChild::$value, '|';
    $class = new ReflectionClass(StaticCellReadChild::class);
    echo $class->getStaticPropertyValue('value'), '|';
    $values = $class->getStaticProperties(); echo $values['value'], '|';
}
staticCellReadViews();
"#;
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut module = elephc_codegen_support::runtime_hooks::lower_source_at_for_target(
                source, std::path::Path::new("main.php"), std::path::Path::new("."), target,
            );
            elephc_codegen_support::runtime_hooks::enable_native_reference_validation(&mut module).unwrap();
            elephc_ir::validate_module(&module).unwrap();
            let assembly = elephc_codegen_support::runtime_hooks::generate_user_asm_from_ir(&module, false, false).unwrap();
            assert!(assembly.matches("__rt_reference_static_mixed_payload").count() >= 4,
                "{name}: native, inherited and both Reflection views resolve the binding");
            assert!(assembly.contains("__rt_reference_static_mixed_release"),
                "{name}: main cleanup must release the managed cell rather than its child box");
            assert!(assembly.contains("__rt_cleanup_preserve_exception"),
                "{name}: a throwing child cannot skip later static owners");
        }
    }



}

mod strings_mbstring_utf8_case {
    use super::*;
    use crate::codegen_support::runtime::strings::mbstring::utf8_case::*;

    use crate::codegen_support::runtime::strings::mbstring::utf8_case::mb_case_tables;

    /// Marks a compact record whose value is a side-table index, as the generator packs it.
    const SPECIAL: u32 = 0x8000_0000;

    /// Reads one of the mbstring crate's Unicode tables as little-endian words.
    fn bridge_table(name: &str) -> Vec<u32> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("crates/elephc-mbstring/src/unicode/data")
            .join(format!("{name}.bin"));
        let raw = std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert_eq!(raw.len() % 4, 0, "{name}: whole words");
        raw.chunks(4).map(|word| u32::from_le_bytes(word.try_into().unwrap())).collect()
    }

    /// Repacks a bridge case table the way `generate_runtime_case_tables.py` does.
    fn packed_case_table(bridge: &[u32]) -> Vec<u32> {
        let (mut records, mut side) = (Vec::new(), Vec::new());
        for record in bridge.chunks(6) {
            let (code, simple, count) = (record[0], record[1], record[2] as usize);
            let full = &record[3..3 + count];
            if full == [simple] {
                records.extend([code, simple]);
            } else {
                records.extend([code, SPECIAL | (side.len() / 4) as u32]);
                side.push(simple);
                side.extend((0..3).map(|index| full.get(index).copied().unwrap_or(0)));
            }
        }
        let mut packed = vec![(records.len() / 2) as u32, 0];
        packed.extend(records);
        packed.extend(side);
        packed
    }

    /// The runtime's compact tables are derived data: they must be exactly what the
    /// generator makes of the mbstring crate's tables, so a Unicode update that reruns only
    /// `generate_unicode.py` cannot leave the native helpers on the previous version.
    #[test]
    fn runtime_case_tables_match_the_mbstring_tables() {
        for (symbol, table) in mb_case_tables() {
            let name = symbol.trim_start_matches("_mb_case_");
            let actual: Vec<u32> = table.chunks(4)
                .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
                .collect();
            let expected = match name {
                "cased" | "ignorable" => {
                    let file = if name == "cased" { "cased" } else { "case_ignorable" };
                    let bridge = bridge_table(file);
                    let mut packed = vec![(bridge.len() / 2) as u32, 0];
                    packed.extend(bridge);
                    packed
                }
                _ => packed_case_table(&bridge_table(name)),
            };
            assert!(actual == expected,
                "{symbol} is stale: run scripts/mbstring/generate_runtime_case_tables.py");
        }
    }

    /// The helpers binary-search these tables, so sources and range starts must ascend.
    #[test]
    fn runtime_case_tables_are_sorted_for_binary_search() {
        for (symbol, table) in mb_case_tables() {
            let words: Vec<u32> = table.chunks(4)
                .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
                .collect();
            let keys: Vec<u32> = words[2..2 + 2 * words[0] as usize].chunks(2).map(|pair| pair[0]).collect();
            assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{symbol}: unsorted keys");
        }
    }


}

mod system_json_encode_object_reference_tests {
    use super::*;
    use crate::codegen_support::runtime::system::json_encode_object::*;

use elephc_abi::emit::Emitter;
    use elephc_core::platform::{Arch, Target};
use std::path::Path;

/// A native reference slot is followed once and encoded using its original PHP type.
#[test]
fn json_reference_property_metadata_and_payloads_on_every_target() {
    let source = r#"<?php
class NativeJsonReference {
    public string $text = 'value';
    public function &textRef(): string { return $this->text; }
}
$object = new NativeJsonReference();
$alias =& $object->textRef();
echo json_encode($object);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let module = elephc_codegen_support::runtime_hooks::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), target,
        );
        let class = &module.class_infos["NativeJsonReference"];
        assert!(class.owned_reference_properties.contains("text"), "{name}: owned storage");
        let assembly = elephc_codegen_support::runtime_hooks::generate_user_asm_from_ir(&module, false, false).unwrap();
        let marker = format!("_class_json_desc_{}:\n", class.class_id);
        let descriptor = assembly.split_once(&marker).unwrap().1;
        let descriptor = descriptor.split_once(".globl _class_gc_desc_").unwrap().0;
        let tag = elephc_codegen_support::sentinels::JSON_REFERENCE_PROPERTY_FLAG | elephc_codegen_support::sentinels::JSON_DECLARED_PROPERTY_FLAG
            | elephc_codegen_support::sentinels::CANONICAL_SCALAR_PROPERTY_FLAG | 1;
        assert!(descriptor.contains(&format!("    .quad {tag}\n")), "{name}: string tag survives promotion");
        let mut emitter = Emitter::new(target);
        crate::codegen_support::runtime::system::json_encode_object::emit_json_encode_object(&mut emitter);
        let runtime = emitter.output();
        let follow = if target.arch == Arch::AArch64 { "ldr x9, [x9]" }
            else { "mov rax, QWORD PTR [rax]" };
        let payload = runtime.find("__rt_json_obj_direct_payload").unwrap();
        assert!(runtime[payload..].contains(follow), "{name}: follow reference payload before encoding");
    }
}

}

mod system_preg_mark {
    use super::*;
    use crate::codegen_support::runtime::system::preg_mark::*;

    use elephc_core::platform::{Arch, Platform, Target};
    use elephc_codegen_support::RuntimeFeatures;

    /// Returns the assembly of one runtime helper, from its label to the next blank line
    /// followed by a `runtime:` banner.
    fn helper_body<'a>(asm: &'a str, label: &str) -> &'a str {
        let start = asm
            .find(&format!("\n{label}:"))
            .unwrap_or_else(|| panic!("{label} is emitted"));
        let rest = &asm[start + 1..];
        let end = rest.find("--- runtime:").unwrap_or(rest.len());
        &rest[..end]
    }

    /// The boxed capture helper asks for the mark while the compiled pattern, which owns
    /// the name, is still alive, and the typed `array<string>` helper never asks.
    ///
    /// The runtime is emitted separately from user assembly, so this pins the ARM64 and
    /// x86_64 helpers: the boxed one must call `__rt_preg_capture_mark` and must not free
    /// the regex handle on the way from the exec to that call. The typed one must not call
    /// it at all, since no consumer of an `array<string>` expects hash storage.
    #[test]
    fn boxed_capture_helper_reads_the_mark_before_freeing_the_regex() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = elephc_codegen_support::runtime_hooks::generate_runtime_with_features(
                8_388_608,
                target,
                RuntimeFeatures {
                    regex: true,
                    ..RuntimeFeatures::none()
                },
            );
            let body = helper_body(&asm, "__rt_preg_match_all_capture");
            let exec = body
                .find("__rt_preg_exec")
                .unwrap_or_else(|| panic!("{target:?}: the boxed helper executes the regex"));
            let mark = body
                .find("__rt_preg_capture_mark")
                .unwrap_or_else(|| panic!("{target:?}: the boxed helper reads the mark"));
            assert!(exec < mark, "{target:?}: the boxed helper reads the mark after the exec");
            assert!(
                !body[exec..mark].contains("elephc_pcre2_v1_free"),
                "{target:?}: the boxed helper must not free the regex before reading the mark"
            );
            assert!(
                !helper_body(&asm, "__rt_preg_match_capture").contains("__rt_preg_capture_mark"),
                "{target:?}: the typed helper must keep packed array<string> storage"
            );
            let body = helper_body(&asm, "__rt_preg_capture_mark");
            for callee in ["elephc_pcre2_v1_last_mark", "__rt_array_to_hash", "__rt_hash_set"] {
                assert!(body.contains(callee), "{target:?}: the mark helper calls {callee}");
            }
            assert!(asm.contains("_preg_mark_key:"), "{target:?}: the MARK key literal is emitted");
        }
    }


}

mod system_preg_match {
    use super::*;
    use crate::codegen_support::runtime::system::preg_match::*;

    use elephc_core::platform::{Arch, Platform, Target};
    use elephc_codegen_support::RuntimeFeatures;

    /// Every supported `preg_match` ABI compiles patterns through the length-aware shim.
    ///
    /// The runtime is emitted separately from user assembly, so this pins the ARM64 and x86_64
    /// helpers that consume the stripped pattern length instead of a NUL-terminated copy.
    #[test]
    fn preg_match_compiles_patterns_by_explicit_length_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = elephc_codegen_support::runtime_hooks::generate_runtime_with_features(
                8_388_608,
                target,
                RuntimeFeatures {
                    regex: true,
                    ..RuntimeFeatures::none()
                },
            );
            let start = asm
                .find("\n__rt_preg_match:")
                .unwrap_or_else(|| panic!("{target:?}: preg_match helper is emitted"));
            let rest = &asm[start + 1..];
            let end = rest
                .find("\n__rt_preg_match_capture:")
                .map_or(asm.len(), |offset| start + 1 + offset);
            let helper = &asm[start..end];
            assert!(
                helper.contains("elephc_pcre2_v1_compile_len"),
                "{target:?}: the helper must use the length-aware PCRE2 compile entry point"
            );
            let legacy_calls = helper
                .match_indices("elephc_pcre2_v1_compile")
                .filter(|(index, _)| !helper[*index..].starts_with("elephc_pcre2_v1_compile_len"))
                .count();
            assert_eq!(
                legacy_calls, 0,
                "{target:?}: the helper must not fall back to the NUL-terminated compile"
            );
        }
    }


}

mod sysv_call_alignment {
    use super::*;
    use crate::codegen_support::runtime::sysv_call_alignment::*;

#[test]
fn explicit_stack_alignment_preserves_subsequent_call_checks() {
    for padding in [0, 8, 16, 24] {
        let function = Function {
            name: "fixture".into(),
            body: [
                "fixture:".to_string(), format!("sub rsp, {padding}"),
                "and rsp, -16".into(), "call aligned".into(),
                "sub rsp, 8".into(), "call misaligned".into(), "ret".into(),
            ].into_iter().enumerate().collect(),
        };
        let analysis = analyze(&function);
        assert!(analysis.unanalyzable.is_none(), "{padding}: {:?}", analysis.unanalyzable);
        assert_eq!(analysis.misaligned.len(), 1, "{padding}: {:?}", analysis.misaligned);
        assert_eq!(analysis.misaligned[0].1, "misaligned");
    }
}
#[test]
fn inline_comments_preserve_call_alignment_control_flow() {
    let assembly = ".section .text.fixture\nfixture:\npush rbp # save frame\nmov rbp, rsp\njmp body # same frame\nbody:\ncall aligned # correctly aligned\nsub rsp, 8 # intentional fault\ncall misaligned # must still be rejected\nleave\nret\n";
    let functions = functions_of(assembly);
    assert_eq!(functions.len(), 1);
    let analysis = analyze(&functions[0]);
    assert!(analysis.unanalyzable.is_none(), "{:?}", analysis.unanalyzable);
    assert_eq!(analysis.misaligned.len(), 1, "{:?}", analysis.misaligned);
    assert_eq!(analysis.misaligned[0].1, "misaligned");
}
#[test]
fn leave_restores_entry_stack_offset_before_shared_return() {
    for restore in ["leave", "nop"] {
        let function = Function {
            name: "fixture".into(),
            body: [
                "fixture:", "test rdi, rdi", "jz done", "push rbp", "mov rbp, rsp",
                "sub rsp, 32", "call aligned", restore, "done:", "ret",
            ].into_iter().map(str::to_string).enumerate().collect(),
        };
        let analysis = analyze(&function);
        assert_eq!(analysis.unanalyzable.is_none(), restore == "leave");
        assert!(analysis.misaligned.is_empty());
    }
}
#[test]
fn aligned_dynamic_stack_adjustments_preserve_subsequent_call_checks() {
    for adjustment in ["sub", "add"] {
        let function = Function {
            name: "fixture".into(),
            body: [
                "fixture:".to_string(), "push rbp".into(), "mov rbp, rsp".into(),
                "shl r9, 4".into(), format!("{adjustment} rsp, r9"),
                "call aligned".into(), "sub rsp, 8".into(), "call misaligned".into(),
                "mov rsp, rbp".into(), "pop rbp".into(), "ret".into(),
            ].into_iter().enumerate().collect(),
        };
        let analysis = analyze(&function);
        assert!(analysis.unanalyzable.is_none(), "{adjustment}: {:?}", analysis.unanalyzable);
        assert_eq!(analysis.misaligned.len(), 1, "{adjustment}: {:?}", analysis.misaligned);
        assert_eq!(analysis.misaligned[0].1, "misaligned");
    }
}
#[test]
fn unproven_dynamic_stack_adjustments_remain_unanalyzable() {
    for sizing in [
        vec!["shl r9, 3"],
        vec!["shl r8, 4"],
        vec!["shl r9, 4", "inc r9"],
        vec!["shl r9, 4", "alternate:"],
    ] {
        let mut body = vec!["fixture:", "push rbp"];
        body.extend(sizing);
        body.extend(["sub rsp, r9", "call unknown", "ret"]);
        let function = Function {
            name: "fixture".into(),
            body: body.into_iter().map(str::to_string).enumerate().collect(),
        };
        assert!(analyze(&function).unanalyzable.is_some());
    }
}
#[test]
fn entry_residue_selects_the_correct_call_boundary() {
    for (prologue, aligned_residue) in [
        (&["push rbp", "mov rbp, rsp", "sub rsp, 8"][..], 0),
        (&["push rbp", "mov rbp, rsp"][..], 8),
    ] {
        let mut body = vec!["fixture:"];
        body.extend(prologue);
        body.extend(["call callee", "ud2"]);
        let body: Vec<(usize, String)> =
            body.into_iter().map(str::to_string).enumerate().collect();
        let labels: HashMap<&str, usize> = HashMap::from([("fixture", 0)]);
        for residue in [0, 8] {
            let mut misaligned = Vec::new();
            let reason = walk(&body, &labels, 0, residue, &mut HashMap::new(), &mut misaligned);
            assert!(reason.is_none(), "{prologue:?}/{residue}: {reason:?}");
            assert_eq!(misaligned.is_empty(), residue == aligned_residue, "{prologue:?}/{residue}");
        }
    }
}
#[test]
fn synthetic_ret_entries_land_on_an_aligned_stack() {
    let asm = runtime_asm(RuntimeFeatures::all());
    let functions = functions_of(&asm);
    let body_of = |name: &str| -> Vec<String> {
        functions
            .iter()
            .find(|function| function.name == name)
            .unwrap_or_else(|| panic!("the all-features runtime must emit {name}"))
            .body
            .iter()
            .map(|(_, text)| text.clone())
            .collect()
    };

    for (name, _) in ENTERED_ON_ALIGNED_STACK {
        assert_eq!(*name, "__rt_fiber_entry", "derive the entry residue for {name} here");
        assert!(
            !ALLOWED_MISALIGNED_CALLS.iter().any(|(listed, _)| listed == name),
            "{name} is audited with its real entry residue; it must not also be allowlisted"
        );
        assert!(
            !asm.lines().any(|line| {
                let text = line.split('#').next().unwrap_or_default().trim();
                text == format!("call {name}") || text == format!("jmp {name}")
            }),
            "{name} is entered by a synthetic `ret`; a direct call or jump breaks residue 0"
        );
    }

    // stack_top is aligned down to 16 by the allocator.
    assert!(body_of("__rt_fiber_alloc_stack").iter().any(|text| text == "and rdx, -16"));

    // The constructor carves `frame` bytes below stack_top and stores the trampoline at `slot`.
    let construct = body_of("__rt_fiber_construct");
    let frame: i64 = construct
        .iter()
        .find_map(|text| text.strip_prefix("lea r10, [rdx - ")?.strip_suffix(']')?.parse().ok())
        .expect("__rt_fiber_construct must carve the initial frame below stack_top");
    let store = construct
        .iter()
        .position(|text| text.starts_with("mov QWORD PTR [r10 + ") && text.ends_with("], r11"))
        .expect("__rt_fiber_construct must store the trampoline into the initial frame");
    assert!(construct[store - 1].contains("__rt_fiber_entry"), "{}", construct[store - 1]);
    let slot: i64 = construct[store]
        .trim_start_matches("mov QWORD PTR [r10 + ")
        .trim_end_matches("], r11")
        .parse()
        .expect("the trampoline slot offset is a literal");

    // The switch's restore path pops `pops` registers from saved_sp, then `ret`s.
    let switch = body_of("__rt_fiber_switch");
    let restore = switch
        .iter()
        .position(|text| text == "__rt_fiber_switch_restore:")
        .expect("__rt_fiber_switch must have a restore path");
    let ret = restore
        + switch[restore..]
            .iter()
            .position(|text| text == "ret")
            .expect("the restore path ends in ret");
    assert!(switch[restore + 1..ret].iter().all(|text| text.starts_with("pop ")));
    let pops = (ret - restore - 1) as i64;

    assert_eq!(slot, 8 * pops, "the ret must pop exactly the trampoline slot");
    let entry_rsp_from_top = -frame + 8 * pops + 8;
    assert_eq!(entry_rsp_from_top, 0, "__rt_fiber_entry must start at the aligned stack top");
}
#[test]
fn every_x86_64_runtime_call_site_is_sysv_aligned() {
    let (violations, _, _) = audit();
    let allowed: Vec<&str> = ALLOWED_MISALIGNED_CALLS.iter().map(|(name, _)| *name).collect();
    let mut unexpected: Vec<String> = violations
        .iter()
        .filter(|(name, _)| !allowed.contains(&name.as_str()))
        .map(|(name, calls)| {
            let (line, target, offset) = &calls[0];
            let needed = if ENTERED_ON_ALIGNED_STACK.iter().any(|(listed, _)| listed == name) {
                0
            } else {
                8
            };
            format!(
                "{name} calls {target} at line {line} with rsp {offset} bytes past its entry \
                 ({} mod 16, needs {needed})",
                offset.rem_euclid(16)
            )
        })
        .collect();
    unexpected.sort();
    assert!(
        unexpected.is_empty(),
        "these x86_64 runtime helpers call on a stack System V forbids. Round the frame up \
         to a 16-byte multiple (counting pushes) rather than adding the helper to \
         ALLOWED_MISALIGNED_CALLS — a bridge called from here faults:\n  {}",
        unexpected.join("\n  ")
    );
}
#[test]
fn the_misaligned_call_allowlist_shrinks_only() {
    let (violations, unanalyzable, seen) = audit();
    let mut stale = Vec::new();
    for (name, reason) in ALLOWED_MISALIGNED_CALLS {
        if !seen.iter().any(|emitted| emitted == name) {
            stale.push(format!("{name} is no longer emitted at all ({reason})"));
        } else if !violations.contains_key(*name) && !unanalyzable.contains_key(*name) {
            stale.push(format!("{name} is aligned now — delete it ({reason})"));
        }
    }
    stale.sort();
    assert!(
        stale.is_empty(),
        "ALLOWED_MISALIGNED_CALLS must shrink as helpers are fixed:\n  {}",
        stale.join("\n  ")
    );
}
#[test]
fn the_unanalyzable_allowlist_shrinks_only() {
    let (_, unanalyzable, seen) = audit();
    let mut stale = Vec::new();
    for (name, reason) in NOT_STATICALLY_ANALYZABLE {
        if !seen.iter().any(|emitted| emitted == name) {
            stale.push(format!("{name} is no longer emitted at all ({reason})"));
        } else if !unanalyzable.contains_key(*name) {
            stale.push(format!("{name} is analyzable now — delete it ({reason})"));
        }
    }
    let mut unlisted: Vec<String> = unanalyzable
        .iter()
        .filter(|(name, _)| {
            !NOT_STATICALLY_ANALYZABLE
                .iter()
                .any(|(listed, _)| listed == &name.as_str())
        })
        .map(|(name, reason)| format!("{name}: {reason}"))
        .collect();
    stale.sort();
    unlisted.sort();
    assert!(
        stale.is_empty(),
        "NOT_STATICALLY_ANALYZABLE must shrink:\n  {}",
        stale.join("\n  ")
    );
    assert!(
        unlisted.is_empty(),
        "these helpers defeated the walk and are not named as holes, so \
         every_x86_64_runtime_call_site_is_sysv_aligned silently skipped them:\n  {}",
        unlisted.join("\n  ")
    );
}
#[test]
fn fiber_signal_guard_call_is_sysv_aligned() {
    let asm = runtime_asm(RuntimeFeatures::all());
    let function = functions_of(&asm)
        .into_iter()
        .find(|function| function.name == "__rt_fiber_switch")
        .expect("the all-features runtime must emit the Fiber switch helper");
    let call = function
        .body
        .iter()
        .position(|(_, text)| text == "call __rt_fiber_throw_state_error")
        .expect("the Fiber switch must guard signal-handler context switches");

    assert_eq!(function.body[call - 1].1, "sub rsp, 8");
    assert_eq!(function.body[call + 1].1, "add rsp, 8");
}
#[test]
fn the_curl_release_chain_is_never_allowlisted() {
    for helper in CURL_RELEASE_CHAIN {
        assert!(
            !ALLOWED_MISALIGNED_CALLS.iter().any(|(name, _)| name == helper),
            "{helper} is on the path a CurlHandle takes into the elephc_curl bridge; it must \
             be FIXED, never allowlisted"
        );
        assert!(
            !NOT_STATICALLY_ANALYZABLE.iter().any(|(name, _)| name == helper),
            "{helper} is on the path a CurlHandle takes into the elephc_curl bridge; the \
             audit must keep being able to check it"
        );
    }
}
#[test]
fn library_c_entries_are_sysv_aligned() {
    use elephc_codegen_support::runtime_hooks::fixture_library_asm;
    use elephc_codegen_support::cdylib::LibraryApm;
    use elephc_abi::emit::Emitter;

    let target = Target::parse("linux-x86_64").expect("linux-x86_64 is a supported target");
    let apm = Some(LibraryApm { collector: true, rules: false });
    let mut shims = 0;
    for (flavour, emitter, apm) in [
        ("cdylib", Emitter::new_cdylib(target), None),
        ("staticlib", Emitter::new_staticlib(target), None),
        ("cdylib --with-apm", Emitter::new_cdylib(target), apm),
    ] {
        let asm = fixture_library_asm(emitter, apm);
        for function in functions_of(&asm) {
            let mut labels: HashMap<&str, usize> = HashMap::new();
            for (index, (_, text)) in function.body.iter().enumerate() {
                if let Some(name) = label_of(text) {
                    labels.insert(name, index);
                }
            }
            let body = format!(".L{}_sysv_body", function.name);
            let mut misaligned = Vec::new();
            for entry in [function.name.as_str(), body.as_str()] {
                let Some(&start) = labels.get(entry) else { continue };
                if entry == body {
                    shims += 1;
                }
                let mut walked = HashMap::new();
                let failure =
                    walk(&function.body, &labels, start, 8, &mut walked, &mut misaligned);
                assert!(failure.is_none(), "{flavour} {entry}: {failure:?}");
            }
            assert!(
                misaligned.is_empty(),
                "{flavour} {} calls on a misaligned stack: {misaligned:?}",
                function.name
            );
        }
    }
    assert!(shims > 30, "only {shims} shimmed library entries were walked");
}
}

mod eval_bridge {
    use super::*;

    use crate::codegen_support::runtime::eval_bridge::*;
    use elephc_core::platform::{AppleVariant, Platform, Target};

    /// Emits the whole eval bridge for one target and returns the assembly text.
    fn emit_for(target: Target) -> String {
        let mut emitter = Emitter::new(target);
        emit_eval_bridge_runtime(&mut emitter, RuntimeFeatures::all());
        emitter.output()
    }

    /// The native clone body is emitted exactly once when native clone or the eval bridge can
    /// reach it, while the C ABI export remains exclusive to the full eval bridge.
    ///
    /// It used to live inside the eval-only class wrappers, so an ordinary `clone()` program
    /// had no adapter to call while an eval-enabled one would now define it twice. Counting the
    /// label definition is what keeps both halves of that move honest.
    #[test]
    fn the_boxed_shallow_clone_adapter_is_defined_once_per_program() {
        use elephc_codegen_support::runtime::emit_runtime;
        use elephc_codegen_support::runtime_features::RuntimeFeatures;

        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            for (features, expected_native, expected_eval_export) in [
                (RuntimeFeatures::none(), 0, 0),
                (
                    RuntimeFeatures {
                        object_clone: true,
                        ..RuntimeFeatures::none()
                    },
                    1,
                    0,
                ),
                (
                    RuntimeFeatures {
                        eval_bridge: true,
                        ..RuntimeFeatures::none()
                    },
                    1,
                    1,
                ),
            ] {
                let mut emitter = Emitter::new(target);
                emit_runtime(&mut emitter, features);
                let asm = emitter.output();
                assert_eq!(
                    asm.matches("__rt_object_clone_shallow_boxed:\n").count(),
                    expected_native,
                    "{target:?}: wrong native clone adapter definition count"
                );
                let eval_export = format!(
                    "{}:\n",
                    target.extern_symbol("__elephc_eval_value_object_clone_shallow")
                );
                assert_eq!(
                    asm.matches(&eval_export).count(),
                    expected_eval_export,
                    "{target:?}: wrong eval clone export definition count"
                );
            }
        }
    }

    /// Magician reaches the native magic-property recursion guard through target-mangled C
    /// exports, while generated assembly continues to call the internal runtime labels.
    #[test]
    fn magic_set_guard_exports_follow_the_c_abi_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            for (wrapper, internal) in [
                ("__elephc_eval_magic_set_guard_push", "__rt_magic_set_guard_push"),
                ("__elephc_eval_magic_set_guard_pop", "__rt_magic_set_guard_pop"),
            ] {
                let export = format!("{}:\n", target.extern_symbol(wrapper));
                assert_eq!(asm.matches(&export).count(), 1, "{target:?}: missing {wrapper}");
                let tail_call = match target.arch {
                    Arch::AArch64 => format!("b {internal}"),
                    Arch::X86_64 => format!("jmp {internal}"),
                };
                assert!(asm.contains(&tail_call), "{target:?}: {wrapper} must tail-call {internal}");
            }
        }
    }

    /// Byte views bypass allocating string casts on both architectures and all Apple variants.
    #[test]
    fn string_byte_views_borrow_existing_payloads_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            let start = format!("{}:\n", target.extern_symbol("__elephc_eval_value_string_bytes"));
            let end = format!("{}:\n", target.extern_symbol("__elephc_eval_value_truthy"));
            let wrapper = asm.split_once(&start).unwrap().1.split_once(&end).unwrap().0;
            let unbox = wrapper.find("__rt_mixed_unbox").unwrap();
            let cast = wrapper.find("__rt_mixed_cast_string").unwrap();
            let store = wrapper.find("__elephc_eval_value_string_bytes_store:").unwrap();
            assert!(unbox < cast && cast < store, "{target:?}: inspect before fallback cast");
            match target.arch {
                Arch::AArch64 => assert!(wrapper.contains("b.eq __elephc_eval_value_string_bytes_store")),
                Arch::X86_64 => {
                    assert!(wrapper.contains("jmp __elephc_eval_value_string_bytes_store"));
                    assert!(wrapper.contains("sub rsp, 32") && wrapper.contains("add rsp, 32"));
                    let borrowed = wrapper.split_once("call __rt_mixed_unbox").unwrap().1
                        .split_once("jmp __elephc_eval_value_string_bytes_store").unwrap().0;
                    assert!(borrowed.contains("mov rax, rdi"), "borrow the unboxed pointer");
                    assert!(!borrowed.contains("mov rdx,"), "preserve the unboxed length in rdx");
                }
            }
        }
    }

    /// String reversal borrows existing bytes and boxes only its result on every supported target.
    #[test]
    fn strrev_borrows_string_inputs_before_scalar_cast_fallback_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let asm = emit_for(target);
            let start = format!("{}:\n", target.extern_symbol("__elephc_eval_value_strrev"));
            let end = format!("{}:\n", target.extern_symbol("__elephc_eval_value_fdiv"));
            let wrapper = asm.split_once(&start).unwrap().1.split_once(&end).unwrap().0;
            let unbox = wrapper.find("__rt_mixed_unbox").unwrap();
            let cast = wrapper.find("__rt_mixed_cast_string").unwrap();
            let reverse = wrapper.find("__elephc_eval_value_strrev_reverse:").unwrap();
            assert!(unbox < cast && cast < reverse, "{name}: inspect before scalar fallback");
            assert_eq!(wrapper.matches("__rt_mixed_from_value").count(), 1, "{name}");
            assert!(!wrapper.contains("__rt_str_persist"), "{name}");
            match target.arch {
                Arch::AArch64 => {
                    assert!(wrapper.contains("b.eq __elephc_eval_value_strrev_reverse"), "{name}");
                    assert!(wrapper.contains("sub sp, sp, #32") && wrapper.contains("add sp, sp, #32"));
                }
                Arch::X86_64 => {
                    assert!(wrapper.contains("mov rax, rdi\n    jmp __elephc_eval_value_strrev_reverse"));
                    assert!(wrapper.contains("sub rsp, 16") && wrapper.contains("add rsp, 16"));
                }
            }
        }
    }

    /// Resource and backtrace inventory adapters export their C ABI on every supported target.
    #[test]
    fn core_inventory_wrappers_apply_platform_c_symbol_mangling() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            for wrapper in [
                "__elephc_eval_resource_inventory",
                "__elephc_eval_resource_state",
                "__elephc_eval_backtrace_entry",
            ] {
                let symbol = target.extern_symbol(wrapper);
                assert!(asm.contains(&format!(".globl {symbol}\n")), "{target:?}: missing export {symbol}");
                assert!(asm.contains(&format!("{symbol}:\n")), "{target:?}: missing label {symbol}");
            }
            assert!(asm.contains("__elephc_eval_resource_state_closed:"), "{target:?}");
        }
    }

    /// Verifies GC bridge exports use the platform C symbol while targeting internal helpers.
    #[test]
    fn gc_lifecycle_wrappers_apply_platform_c_symbol_mangling() {
        for (target, c_prefix, branch) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "_",
                "b",
            ),
            (
                Target::new_apple(Arch::AArch64, AppleVariant::IOS),
                "_",
                "b",
            ),
            (
                Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
                "_",
                "b",
            ),
            (
                Target::new(Platform::Linux, Arch::AArch64),
                "",
                "b",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "",
                "jmp",
            ),
        ] {
            let asm = emit_for(target);
            for (wrapper, internal) in [
                ("__elephc_eval_gc_disable", "__rt_gc_disable"),
                ("__elephc_eval_gc_enable", "__rt_gc_enable"),
                ("__elephc_eval_gc_enabled", "__rt_gc_enabled"),
                ("__elephc_eval_gc_mem_caches", "__rt_gc_mem_caches"),
                ("__elephc_eval_gc_status_metric", "__rt_gc_status_metric"),
            ] {
                let export = format!("{c_prefix}{wrapper}:");
                let tail = format!("{branch} {internal}");
                assert!(asm.contains(&export), "missing {export} on {target:?}:\n{asm}");
                assert!(asm.contains(&tail), "missing {tail} on {target:?}:\n{asm}");
            }
        }
    }

    /// Pins the AArch64 tag-9 arm of `__elephc_eval_value_cast_string`.
    ///
    /// The eval bridge re-implements its own tag dispatch rather than calling
    /// `__rt_mixed_cast_string`, so fixing the boxed-Mixed cast alone left
    /// `strval($r)` inside a runtime-interpreted `eval()` returning the EMPTY string
    /// while PHP 8.5.6 returned `Resource id #5`. Both dispatches must carry the arm.
    #[test]
    fn aarch64_eval_string_cast_renders_resources() {
        let asm = emit_for(Target::new(Platform::MacOS, Arch::AArch64));
        assert!(
            asm.contains("    cmp x0, #9\n    b.eq __elephc_eval_value_cast_string_resource\n"),
            "{asm}"
        );
        assert!(asm.contains("__elephc_eval_value_cast_string_resource:\n"), "{asm}");
        assert!(asm.contains("bl __rt_resource_to_string"), "{asm}");
    }

    /// Pins the same arm on x86_64, so the eval bridge cannot render resources on one
    /// target and empty strings on the other.
    #[test]
    fn x86_64_eval_string_cast_renders_resources() {
        let asm = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        assert!(
            asm.contains("    cmp rax, 9\n    je __elephc_eval_value_cast_string_resource_x86\n"),
            "{asm}"
        );
        assert!(asm.contains("__elephc_eval_value_cast_string_resource_x86:\n"), "{asm}");
        assert!(asm.contains("call __rt_resource_to_string"), "{asm}");
    }

    /// The eval arm hands the borrowed `_concat_buf` scratch straight to
    /// `__rt_mixed_from_value` with tag 1, which PERSISTS the bytes into a fresh boxed
    /// string. That copy is what makes returning scratch safe here: the Rust side owns a
    /// real boxed value and nothing ever frees the concat buffer.
    #[test]
    fn the_eval_resource_arm_boxes_a_persisted_string_on_both_targets() {
        for (target, label, next) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "__elephc_eval_value_cast_string_resource:\n",
                "__elephc_eval_value_cast_string_float:\n",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "__elephc_eval_value_cast_string_resource_x86:\n",
                "__elephc_eval_value_cast_string_float_x86:\n",
            ),
        ] {
            let asm = emit_for(target);
            let arm = asm
                .split(label)
                .nth(1)
                .unwrap_or_else(|| panic!("missing eval resource arm for {target:?}:\n{asm}"));
            let arm = arm.split(next).next().expect("resource arm precedes the float arm");
            assert!(
                arm.contains("__rt_mixed_from_value"),
                "the eval resource arm must box the formatted string ({target:?}):\n{arm}"
            );
            assert!(
                !arm.contains("__rt_heap_free"),
                "the eval resource arm must not free borrowed scratch ({target:?}):\n{arm}"
            );
        }
    }

    /// Pins the whole body of `__elephc_eval_value_hash_context` on AArch64.
    ///
    /// The symbol exists to stamp resource KIND 5 — eval-owned inert handle — into the
    /// high payload word, so `__rt_mixed_from_value` skips `__rt_resource_id_of` and
    /// `__rt_mixed_free_deep` runs no destructor. PHP 8's `hash_init()` returns a
    /// `HashContext` OBJECT and consumes nothing from the resource counter; routing eval's
    /// context through `__elephc_eval_value_resource` (which writes `xzr`, i.e. kind 0)
    /// burned an id and shifted every later `fopen()` in the request.
    ///
    /// The full four-line body is pinned rather than `contains("mov x2, #5")`, which
    /// `mov x2, #50` also satisfies. `mov x2, #5` next to a `b` (never a `bl`) is also the
    /// tail-branch shape this helper needs: it takes no frame and saves no link register.
    #[test]
    fn aarch64_boxes_eval_hash_contexts_as_inert_kind_five() {
        let asm = emit_for(Target::new(Platform::MacOS, Arch::AArch64));
        assert!(
            asm.contains(
                "__elephc_eval_value_hash_context:\n\
                 \x20   mov x1, x0\n\
                 \x20   mov x0, #9\n\
                 \x20   mov x2, #5\n\
                 \x20   b __rt_mixed_from_value\n"
            ),
            "{asm}"
        );
    }

    /// Pins the same body on x86_64, where the key already sits in `rdi` per the SysV ABI
    /// and the internal `__rt_mixed_from_value` contract is tag=rax, lo=rdi, hi=rsi.
    ///
    /// Without this the x86 half could be omitted or left writing `xor esi, esi` and every
    /// aarch64 pin above would still pass — the single-arch blind spot that has already
    /// let a runtime fix be deleted from one target in this tree.
    #[test]
    fn x86_64_boxes_eval_hash_contexts_as_inert_kind_five() {
        let asm = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        assert!(
            asm.contains(
                ".L__elephc_eval_value_hash_context_sysv_body:\n\
                 \x20   mov eax, 9\n\
                 \x20   mov esi, 5\n\
                 \x20   jmp __rt_mixed_from_value\n"
            ),
            "{asm}"
        );
    }

    /// Pins that the hash-context wrapper is DISTINCT from the plain resource wrapper.
    ///
    /// The likeliest silent regression is someone "simplifying" the new symbol into an
    /// alias of `__elephc_eval_value_resource`: the magician side would still compile and
    /// link, every hash digest would still be correct, and the id leak would come back.
    /// The plain wrapper must keep zeroing the kind word (genuine eval resources — fopen,
    /// opendir, popen, sockets — MUST consume ids), and the hash wrapper must not.
    #[test]
    fn the_resource_and_hash_context_wrappers_stamp_different_kinds() {
        for (target, resource_zero, hash_kind) in [
            (Target::new(Platform::MacOS, Arch::AArch64), "mov x2, xzr", "mov x2, #5"),
            (Target::new(Platform::Linux, Arch::X86_64), "xor esi, esi", "mov esi, 5"),
        ] {
            let asm = emit_for(target);
            let resource_body = body_of(&asm, "__elephc_eval_value_resource");
            let hash_body = body_of(&asm, "__elephc_eval_value_hash_context");
            assert!(
                resource_body.contains(resource_zero),
                "genuine eval resources must stay kind 0 and keep consuming ids ({target:?}):\n{resource_body}"
            );
            assert!(
                hash_body.contains(hash_kind),
                "eval hash contexts must be stamped kind 5 ({target:?}):\n{hash_body}"
            );
            assert!(
                !hash_body.contains(resource_zero),
                "the hash-context wrapper must not zero the kind word ({target:?}):\n{hash_body}"
            );
        }
    }

    /// Pins the AArch64 eval key-sort bridge to the shared AOT regular comparator.
    #[test]
    fn aarch64_eval_key_sort_uses_native_regular_comparator() {
        let asm = emit_for(Target::new(Platform::MacOS, Arch::AArch64));
        let body = body_of(&asm, "__elephc_eval_value_regular_key_compare");
        assert!(body.contains("bl __rt_mixed_unbox"), "{body}");
        assert!(body.contains("bl __rt_key_compare_regular"), "{body}");
    }

    /// Pins the x86_64 eval key-sort bridge to the shared AOT regular comparator.
    #[test]
    fn x86_64_eval_key_sort_uses_native_regular_comparator() {
        let asm = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        let body = body_of(&asm, "__elephc_eval_value_regular_key_compare");
        assert!(body.contains("call __rt_mixed_unbox"), "{body}");
        assert!(body.contains("call __rt_key_compare_regular"), "{body}");
    }

    /// Verifies relational and spaceship eval wrappers share PHP's tag-aware ordering ABI.
    #[test]
    fn eval_ordering_wrappers_use_php_compare_on_both_targets() {
        for (target, call, cast) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "bl __rt_php_compare",
                "bl __rt_mixed_cast_float",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "call __rt_php_compare",
                "call __rt_mixed_cast_float",
            ),
        ] {
            let asm = emit_for(target);
            for label in ["__elephc_eval_value_compare", "__elephc_eval_value_spaceship"] {
                let body = body_of(&asm, label);
                let ordering_body = body
                    .split("__elephc_eval_value_compare_eq:")
                    .next()
                    .expect("split yields the ordering wrapper prefix");
                assert!(body.contains(call), "{label} must use PHP ordering on {target:?}:\n{body}");
                assert!(
                    !ordering_body.contains(cast),
                    "{label} must not erase runtime tags through float casting on {target:?}:\n{body}"
                );
            }
        }

        let x86_64 = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        let compare = body_of(&x86_64, "__elephc_eval_value_compare");
        let compare_prefix = compare
            .split("__elephc_eval_value_compare_eq:")
            .next()
            .expect("split yields the x86_64 ordering wrapper prefix");
        assert!(compare.contains("mov r10, rax"), "{compare}");
        assert!(compare.contains("mov rcx, QWORD PTR [rbp - 24]"), "{compare}");
        assert!(
            !compare_prefix.contains("mov r10, QWORD PTR [rbp - 24]"),
            "the x86_64 opcode dispatch must preserve the ordering result:\n{compare}"
        );
    }

    /// Ensures eval fatals bypass warning suppression, write stderr, and exit 255 on each ABI.
    #[test]
    fn eval_fatal_wrapper_terminates_on_both_targets() {
        for (target, stderr_fd, exit_status) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "mov x0, #2",
                "mov x0, #255",
            ),
            (
                Target::new(Platform::Linux, Arch::AArch64),
                "mov x0, #2",
                "mov x0, #255",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "mov edi, 2",
                "mov edi, 255",
            ),
        ] {
            let asm = emit_for(target);
            let body = body_of(&asm, "__elephc_eval_fatal");
            assert!(body.contains(stderr_fd), "fatal must select stderr on {target:?}:\n{body}");
            assert!(
                body.contains(exit_status),
                "fatal must exit with status 255 on {target:?}:\n{body}"
            );
        }
    }

    /// PHP clone and eval register completed native sources before the new box exposes the copy.
    #[test]
    fn boxed_runtime_clone_registers_completed_native_sources_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for enabled in [false, true] {
                let mut emitter = Emitter::new(target);
                emit_object_clone_shallow_runtime(&mut emitter, enabled);
                let asm = emitter.output();
                let bind = asm.find("__rt_reference_sources_bind_object");
                assert_eq!(bind.is_some(), enabled, "{name}: ordinary clones keep no registry dependency");
                if let Some(bind) = bind {
                    let copy = asm.find("__rt_hash_clone_shallow").unwrap();
                    let boxing = if target.arch == Arch::AArch64 { "mov x0, #24" }
                        else { "mov rax, 24" };
                    let boxed = asm[bind..].find(boxing).unwrap() + bind;
                    assert!(copy < bind && bind < boxed, "{name}: register all initialized clone cells");
                }
            }
        }
    }

    /// Returns the instruction lines following `label` up to the next exported helper.
    ///
    /// `label_c_global` emits `.globl <sym>` immediately before each wrapper's label, so
    /// the next `.globl` is where this wrapper's body ends. Splitting on a BLANK line
    /// would not work — the bridge emits none between wrappers — and would silently hand
    /// back the whole remainder of the file, making every negative assertion below
    /// vacuous: `mov x2, xzr` from the very next wrapper would satisfy it.
    fn body_of<'a>(asm: &'a str, label: &str) -> &'a str {
        let marker = format!("{label}:\n");
        let body = asm
            .split(&marker)
            .nth(1)
            .unwrap_or_else(|| panic!("missing {label} in emitted assembly:\n{asm}"));
        let body = body.split("\n.globl ").next().expect("split yields a first segment");
        assert!(
            !body.is_empty(),
            "isolated an empty body for {label}; the emitter's helper separator changed"
        );
        body
    }


}
