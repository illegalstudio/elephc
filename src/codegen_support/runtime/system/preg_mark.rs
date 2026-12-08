//! Purpose:
//! Emits `__rt_preg_capture_mark`, which adds PHP's `MARK` entry to the `$matches` array of
//! a `preg_match()` whose match passed a `(*MARK:name)` verb.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::system`, with the regex runtime.
//! - The single-match mode of the generated `__rt_preg_match_all_capture`, which serves
//!   the boxed `array<mixed>` form of `preg_match()`, right after it finishes the row.
//!
//! Key details:
//! - `MARK` is a string key, so the packed capture array is rebuilt as hash storage
//!   through `__rt_array_to_hash`, which keeps the numbered groups as integer keys in
//!   order, and `MARK` is inserted last, like php-src's `populate_subpat_array()`. A match
//!   that passed no mark keeps the packed array unchanged.
//! - Only a boxed `array<mixed>` may hold hash storage behind its indexed static type
//!   (its consumers dispatch on the heap kind), so the checker selects that form for
//!   every `preg_match()` whose pattern may report a mark
//!   (`crate::builtins::preg_match_uses_boxed_capture()`), and the typed `array<string>`
//!   helper never needs this one.
//! - The mark is stored as a boxed Mixed string, like the other cells of the row. It
//!   stays a plain string under `PREG_OFFSET_CAPTURE` and `PREG_UNMATCHED_AS_NULL`, like
//!   PHP.
//! - The name is read from the compiled pattern, so the caller must run this before
//!   `elephc_pcre2_v1_free()`.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use elephc_memoir::{ValueTag, emit_load_value_tag};

/// Symbol of the `MARK` key literal in the fixed runtime data.
const MARK_KEY_SYMBOL: &str = "_preg_mark_key";
/// The key PHP stores the mark name under.
const MARK_KEY: &str = "MARK";

/// Emits the `MARK` key literal read by `__rt_preg_capture_mark`.
pub(crate) fn emit_preg_mark_data() -> String {
    format!(".globl {MARK_KEY_SYMBOL}\n{MARK_KEY_SYMBOL}:\n    .ascii \"{MARK_KEY}\"\n")
}

/// Emits `__rt_preg_capture_mark` for the active target.
///
/// Input: ARM64 `x0` = live compiled regex handle, `x1` = owned packed matches array of
/// boxed Mixed cells; x86_64 `rdi`, `rsi`.
/// Output: `x0` / `rax` = the owned matches container: the same array when the match
/// passed no mark, otherwise a new hash that replaces it (the array is released).
pub(crate) fn emit_preg_capture_mark(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_capture_mark ---");
    emitter.label_global("__rt_preg_capture_mark");
    match emitter.target.arch {
        Arch::AArch64 => emit_preg_capture_mark_arm64(emitter),
        Arch::X86_64 => emit_preg_capture_mark_linux_x86_64(emitter),
    }
}

/// Emits the ARM64 body of `__rt_preg_capture_mark`.
fn emit_preg_capture_mark_arm64(emitter: &mut Emitter) {
    let container_off = 0;
    let hash_off = 8;
    let mark_ptr_off = 16;
    let mark_len_off = 24;
    let save_off = 32;
    let stack_size = 48;

    // -- set up stack frame and ask the shim for the mark of the last match --
    emitter.instruction(&format!("sub sp, sp, #{}", stack_size));               // allocate the mark helper stack frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", save_off));         // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_off));                // set new frame pointer
    emitter.instruction(&format!("str x1, [sp, #{}]", container_off));          // save the owned packed matches array
    emitter.instruction(&format!("add x1, sp, #{}", mark_ptr_off));             // receive the mark name pointer
    emitter.instruction(&format!("add x2, sp, #{}", mark_len_off));             // receive the mark name length
    emitter.bl_c("elephc_pcre2_v1_last_mark");                                  // read the last mark the match passed
    emitter.instruction("cbnz w0, __rt_preg_capture_mark_done");                // no mark keeps the packed array

    // -- rebuild the packed array as a hash, since MARK is a string key --
    emitter.instruction(&format!("ldr x0, [sp, #{}]", container_off));          // pass the packed matches array
    emitter.instruction("bl __rt_array_to_hash");                               // copy the numbered groups under integer keys
    emitter.instruction(&format!("str x0, [sp, #{}]", hash_off));               // save the owned hash across the release
    emitter.instruction(&format!("ldr x0, [sp, #{}]", container_off));          // reload the packed array the hash replaces
    emitter.instruction("bl __rt_decref_array");                                // release the packed matches array
    emitter.instruction(&format!("ldr x0, [sp, #{}]", hash_off));               // reload the owned hash
    emitter.instruction(&format!("str x0, [sp, #{}]", container_off));          // the hash is the matches container from here on

    // -- box the mark name like the other cells of the row --
    emit_load_value_tag(emitter, "x0", ValueTag::STRING);                       // box a string payload
    emitter.instruction(&format!("ldr x1, [sp, #{}]", mark_ptr_off));           // load the mark name pointer
    emitter.instruction(&format!("ldr x2, [sp, #{}]", mark_len_off));           // load the mark name length
    emitter.instruction("bl __rt_mixed_from_value");                            // persist the name into an owned Mixed cell
    emitter.instruction("mov x3, x0");                                          // value_lo = owned Mixed cell
    emitter.instruction("mov x4, #0");                                          // boxed values have no high word
    emit_load_value_tag(emitter, "x5", ValueTag::MIXED);                        // value tag = boxed Mixed

    // -- insert MARK after the numbered groups --
    emitter.instruction(&format!("ldr x0, [sp, #{}]", container_off));          // reload the matches hash
    abi::emit_symbol_address(emitter, "x1", MARK_KEY_SYMBOL);
    emitter.instruction(&format!("mov x2, #{}", MARK_KEY.len()));               // length of "MARK"
    emitter.instruction("bl __rt_hash_set");                                    // insert "MARK" → name, the hash owns the value
    emitter.instruction(&format!("str x0, [sp, #{}]", container_off));          // save the possibly-grown matches hash

    emitter.label("__rt_preg_capture_mark_done");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", container_off));          // return the owned matches container
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));         // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", stack_size));               // deallocate the mark helper stack frame
    emitter.instruction("ret");                                                 // return to the capture helper
}

/// Emits the x86_64 body of `__rt_preg_capture_mark`.
fn emit_preg_capture_mark_linux_x86_64(emitter: &mut Emitter) {
    let container = "QWORD PTR [rbp - 8]";
    let hash = "QWORD PTR [rbp - 16]";
    let mark_ptr = "QWORD PTR [rbp - 24]";
    let mark_len = "QWORD PTR [rbp - 32]";

    // -- set up stack frame and ask the shim for the mark of the last match --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the mark helper frame
    emitter.instruction("sub rsp, 32");                                         // reserve aligned slots for the container, hash and mark name
    emitter.instruction(&format!("mov {container}, rsi"));                      // save the owned packed matches array
    emitter.instruction("lea rsi, [rbp - 24]");                                 // receive the mark name pointer
    emitter.instruction("lea rdx, [rbp - 32]");                                 // receive the mark name length
    emitter.bl_c("elephc_pcre2_v1_last_mark");                                  // read the last mark the match passed
    emitter.instruction("test eax, eax");                                       // did the match pass a mark?
    emitter.instruction("jnz __rt_preg_capture_mark_done_linux_x86_64");        // no mark keeps the packed array

    // -- rebuild the packed array as a hash, since MARK is a string key --
    emitter.instruction(&format!("mov rdi, {container}"));                      // pass the packed matches array
    emitter.instruction("call __rt_array_to_hash");                             // copy the numbered groups under integer keys
    emitter.instruction(&format!("mov {hash}, rax"));                           // save the owned hash across the release
    emitter.instruction(&format!("mov rax, {container}"));                      // reload the packed array the hash replaces
    emitter.instruction("call __rt_decref_array");                              // release the packed matches array
    emitter.instruction(&format!("mov rax, {hash}"));                           // reload the owned hash
    emitter.instruction(&format!("mov {container}, rax"));                      // the hash is the matches container from here on

    // -- box the mark name like the other cells of the row --
    emitter.instruction(&format!("mov rdi, {mark_ptr}"));                       // load the mark name pointer
    emitter.instruction(&format!("mov rsi, {mark_len}"));                       // load the mark name length
    emit_load_value_tag(emitter, "rax", ValueTag::STRING);                      // box a string payload
    emitter.instruction("call __rt_mixed_from_value");                          // persist the name into an owned Mixed cell
    emitter.instruction("mov rcx, rax");                                        // value_lo = owned Mixed cell
    emitter.instruction("xor r8d, r8d");                                        // boxed values have no high word
    emit_load_value_tag(emitter, "r9", ValueTag::MIXED);                        // value tag = boxed Mixed

    // -- insert MARK after the numbered groups --
    emitter.instruction(&format!("mov rdi, {container}"));                      // reload the matches hash
    abi::emit_symbol_address(emitter, "rsi", MARK_KEY_SYMBOL);
    emitter.instruction(&format!("mov rdx, {}", MARK_KEY.len()));               // length of "MARK"
    emitter.instruction("call __rt_hash_set");                                  // insert "MARK" → name, the hash owns the value
    emitter.instruction(&format!("mov {container}, rax"));                      // save the possibly-grown matches hash

    emitter.label("__rt_preg_capture_mark_done_linux_x86_64");
    emitter.instruction(&format!("mov rax, {container}"));                      // return the owned matches container
    emitter.instruction("add rsp, 32");                                         // release the mark helper slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the capture helper
}

#[cfg(test)]
mod tests {
    use crate::codegen_support::platform::{Arch, Platform, Target};
    use crate::codegen_support::RuntimeFeatures;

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
    /// it at all, since no consumer of an `array<string>` expects hash storage. The
    /// MARK key and helper both follow the regex feature.
    #[test]
    fn boxed_capture_helper_reads_the_mark_before_freeing_the_regex() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = crate::codegen::generate_runtime_with_features(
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
            let no_regex = crate::codegen::generate_runtime_with_features(
                8_388_608,
                target,
                RuntimeFeatures::none(),
            );
            assert!(!no_regex.contains("_preg_mark_key:"), "{target:?}");
            assert!(!no_regex.contains("__rt_preg_capture_mark:"), "{target:?}");
        }
    }
}
