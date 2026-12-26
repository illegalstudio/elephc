//! Purpose:
//! Groups the `__rt_curl_*` runtime helpers backing PHP's `ext/curl` easy handle. Each
//! one calls the `elephc_curl` C ABI through a fail-closed function-pointer slot, so the
//! SHARED, CACHED runtime object never names an `elephc_curl_*` symbol and a curl-free
//! program neither references the bridge nor needs `libcurl.a`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//! - `__rt_curl_easy_free` additionally from `__rt_mixed_free_deep`'s resource-kind
//!   ladder (kind 6), which is what makes a `CurlHandle` object's teardown release the
//!   native handle.
//!
//! Key details:
//! - WHY INDIRECT SLOTS AND NOT DIRECT CALLS. These helpers live in the runtime object,
//!   which is built once per (target, heap size, feature set) and reused across programs.
//!   A direct `bl elephc_curl_easy_init` there would make EVERY compiled program carry an
//!   undefined libcurl symbol. The slots (`_elephc_curl_*_fn`, `.comm`-declared in
//!   `runtime::data::fixed`, zero by default) are published by the curl lowerings, which
//!   only ever appear in a program that actually uses curl. Same pattern, and same
//!   reasoning, as `_elephc_crypto_*_fn` (`runtime::strings::hash_context`).
//! - EVERY HELPER FAILS CLOSED on a null slot: it returns curl's own "nothing happened"
//!   answer (`false` / `0` / `""`) rather than branching into an unlinked symbol. A null
//!   slot means the bridge is not linked, which cannot happen on a path that reached a
//!   curl builtin, so these arms are defensive only.
//! - HANDLE IDENTITY: the ABI addresses easy handles by a small positive `i64` id from
//!   the bridge's own table, never by pointer. Id `0` is the bridge's "allocation failed"
//!   answer, so it is also the one id `__rt_curl_easy_init` turns into PHP `false`.

mod callbacks;
mod easy_body;
mod easy_error;
mod easy_free;
mod easy_getinfo;
mod easy_init;
mod easy_scalar;
mod multi;
mod share;
pub(crate) mod slots;
mod str_op;
mod version;
mod warn_option;

pub(crate) use callbacks::{emit_curl_invoke_callback, emit_curl_rethrow_pending};
pub(crate) use easy_body::emit_curl_easy_body;
pub(crate) use easy_error::{emit_curl_easy_error, emit_curl_strerror};
pub(crate) use easy_free::emit_curl_easy_free;
pub(crate) use easy_getinfo::{emit_curl_easy_getinfo_double, emit_curl_easy_getinfo_long};
pub(crate) use easy_init::{emit_curl_easy_copy, emit_curl_easy_from_id, emit_curl_easy_init};
pub(crate) use easy_scalar::emit_curl_easy_scalar_helpers;
pub(crate) use str_op::emit_curl_easy_str_op;
pub(crate) use version::emit_curl_version;
pub(crate) use warn_option::{
    emit_curl_multi_warn_unsupported_option, emit_curl_warn_unsupported_option,
};

/// Emits every `__rt_curl_*` helper for the target.
pub(crate) fn emit_curl(emitter: &mut crate::codegen_support::emit::Emitter) {
    emit_curl_easy_init(emitter);
    emit_curl_easy_copy(emitter);
    emit_curl_easy_from_id(emitter);
    emit_curl_easy_scalar_helpers(emitter);
    emit_curl_easy_body(emitter);
    emit_curl_easy_error(emitter);
    emit_curl_strerror(emitter);
    emit_curl_easy_getinfo_long(emitter);
    emit_curl_easy_getinfo_double(emitter);
    emit_curl_easy_str_op(emitter);
    emit_curl_version(emitter);
    emit_curl_easy_free(emitter);
    emit_curl_invoke_callback(emitter);
    emit_curl_rethrow_pending(emitter);
    emit_curl_warn_unsupported_option(emitter);
    emit_curl_multi_warn_unsupported_option(emitter);
    multi::emit_curl_multi(emitter);
    share::emit_curl_share(emitter);
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the curl runtime's two structural contracts on ALL THREE supported targets:
    //! every helper and slot exists, and the shared runtime object references no
    //! `elephc_curl_*` symbol.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - These are assembly-text assertions rather than execution tests deliberately: the
    //!   two Linux targets cannot be RUN from a macOS developer machine, and "was it
    //!   emitted for linux-x86_64 at all" is exactly the failure an aarch64-only test
    //!   would miss — every target-specific change here must land for all three
    //!   supported targets together, never one at a time.
    //! - The no-`elephc_curl_*`-symbol assertion is the pay-for-use invariant in its most
    //!   direct form: the runtime object is built once and linked into EVERY program, so a
    //!   single direct reference there would make every compiled binary demand libcurl.

    use crate::codegen_support::platform::Target;
    use crate::codegen_support::RuntimeFeatures;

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
        crate::codegen_support::generate_runtime_with_features(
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
            for (_, slot) in super::slots::CURL_ABI_SLOTS {
                assert!(
                    asm.contains(slot),
                    "{slot} must be declared for {target_name}"
                );
            }
        }
    }

    /// The bridge row stride and all three cell words must reach the boxing ABI in order.
    #[test]
    fn curl_bridge_arguments_use_memoir_cell_layout_on_all_targets() {
        let arm = ["mov x12, #24", "mul x13, x9, x12", "add x11, x11, x13",
            "ldr x0, [x11, #0]", "ldr x1, [x11, #8]", "ldr x2, [x11, #16]",
            "bl __rt_mixed_from_value"];
        let x86 = ["imul rax, r9, 24", "add r11, rax", "mov rdi, QWORD PTR [r11 + 8]",
            "mov rsi, QWORD PTR [r11 + 16]", "mov rax, QWORD PTR [r11 + 0]",
            "call __rt_mixed_from_value"];
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let asm = runtime_for(target);
            let body = helper_body(&asm, "__rt_curl_invoke_callback");
            let instructions: Vec<_> = body.lines().map(|line| {
                line.split_once("//").map_or(line, |(instruction, _)| instruction).trim()
            }).collect();
            let expected = if target == "linux-x86_64" { &x86[..] } else { &arm[..] };
            assert!(instructions.windows(expected.len()).any(|window| window == expected), "{target}");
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

        let allowed: std::collections::HashSet<&str> = super::slots::CURL_ABI_SLOTS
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
