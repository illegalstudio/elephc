//! Purpose:
//! Emits the `__rt_stream_context_set_option_4` runtime helper used by
//! the 4-arg form of `stream_context_set_option($ctx, $wrapper, $opt,
//! $value)`. The helper navigates the nested
//! `_stream_context_options[wrapper][option] = value` structure,
//! creating intermediate sub-hashes as needed.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - The `stream_context_set_option` builtin emitter when the call has
//!   four args.
//!
//! Key details:
//! - The value is always treated as a string (runtime tag 1). PHP allows
//!   any scalar value, but the dominant use case is string options
//!   (`method`, `header`, `content`, `peer_name`, …). Non-string values
//!   should round-trip through `(string)$value` at the call site by the
//!   caller until full Mixed-tag handling lands.
//! - The sub-hash is re-inserted into the top-level hash after every
//!   mutation so a `__rt_hash_set` growth doesn't leave a stale pointer.
//! - On a top-level hash relocation, `_stream_context_options` is
//!   updated to the new pointer.

use crate::codegen_support::emit::Emitter;

/// Emits the string-valued legacy stream context option store.
pub fn emit_stream_context_set_option_4(emitter: &mut Emitter) {
    elephc_memoir::buffers::stream_context_owners::emit_nested_option_store(
        emitter, elephc_memoir::ValueTag::STRING,
    );
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Emitter-level regressions for the `__rt_incref` input register used by
    //! `stream_context_set_option_4`.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - `__rt_incref` reads its pointer from `rax` on linux-x86_64 (see
    //!   `runtime/arrays/incref.rs`), not from the SysV `rdi`. #1707 fixed the same
    //!   bug in other helpers; these pin the top-level and nested-hash retains here.

    use super::*;
    use crate::codegen_support::platform::Target;

    /// Strips instruction comments and blank lines so adjacency can be asserted.
    fn instructions(target: &str) -> Vec<String> {
        let target = Target::parse(target).unwrap();
        let mut emitter = Emitter::new(target);
        emit_stream_context_set_option_4(&mut emitter);
        emitter
            .output()
            .lines()
            .map(|line| line.split("//").next().unwrap().trim().to_string())
            .filter(|line| !line.is_empty())
            .collect()
    }

    /// linux-x86_64 retains pass the pointer in `__rt_incref`'s input register (`rax`),
    /// never in the SysV argument register `rdi`, for both the top-level and nested
    /// sub-hash retain sites.
    #[test]
    fn test_stream_context_set_option_4_x86_64_retains_use_incref_input_register() {
        let assembly = instructions("linux-x86_64");
        let call = "call __rt_incref";
        let calls = assembly.iter().filter(|line| *line == call).count();
        assert!(calls >= 2, "expected both retain sites, found {calls}");
        assert!(
            assembly
                .windows(2)
                .any(|pair| pair[0] == "mov rax, QWORD PTR [rbp - 64]" && pair[1] == call),
            "nested-hash retain must load the pointer into rax before {call}"
        );
        for pair in assembly.windows(2) {
            assert!(
                !(pair[0].starts_with("mov rdi,") && pair[1] == call),
                "a retain site sets up {call} from rdi: {}",
                pair[0]
            );
        }
    }

    /// aarch64 retains keep passing the pointer in `x0`, matching `__rt_incref`'s
    /// AArch64 input register.
    #[test]
    fn test_stream_context_set_option_4_aarch64_retains_use_x0() {
        for name in ["macos-aarch64", "linux-aarch64"] {
            let assembly = instructions(name);
            let call = "bl __rt_incref";
            let calls = assembly.iter().filter(|line| *line == call).count();
            assert!(calls >= 2, "{name}: expected both retain sites, found {calls}");
            assert!(
                assembly
                    .windows(2)
                    .any(|pair| pair[0] == "ldr x0, [sp, #56]" && pair[1] == call),
                "{name}: nested-hash retain must load the pointer into x0 before {call}"
            );
        }
    }
}
