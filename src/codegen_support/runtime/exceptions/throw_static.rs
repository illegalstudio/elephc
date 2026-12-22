//! Purpose:
//! Emits `__rt_throw_static`, the shared cold path behind every codegen-raised throwable whose
//! message is known at compile time: the uncaught report, the throwable allocation and the throw.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` for the helper emission.
//! - `crate::codegen::lower_inst::exceptions` at each throw site, with a descriptor address.
//!
//! Key details:
//! - The single argument (`x0` / `rdi`) points at a read-only descriptor laid out as
//!   [`STATIC_THROW_CLASS_ID_OFFSET`] and its siblings; the helper never returns to its caller.
//! - A zero fatal length means the site has no short uncaught report: the standard unwinder
//!   reports the throwable with its stack trace.
//! - The helper releases its frame and TAIL-jumps to `__rt_throw_current`, so the unwinder is
//!   entered with exactly the stack, frame pointer and return address an inline
//!   `call __rt_throw_current` at the site would give it.
//! - The uncaught exit goes through `emit_runtime_exit`, which reads the program's exit hook
//!   from `_php_exit_hook` because the runtime object is shared between programs.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::{abi, sentinels};

use super::UNCAUGHT_EXIT_STATUS;

/// Address of the word holding the throwable's class id (`_spl_error_class_id`, …).
pub(crate) const STATIC_THROW_CLASS_ID_OFFSET: usize = 0;
/// Pointer to the message bytes.
pub(crate) const STATIC_THROW_MESSAGE_OFFSET: usize = 8;
/// Message length in bytes.
pub(crate) const STATIC_THROW_MESSAGE_LEN_OFFSET: usize = 16;
/// Pointer to the short uncaught report, or zero when the site has none.
pub(crate) const STATIC_THROW_FATAL_OFFSET: usize = 24;
/// Length of the short uncaught report, or zero when the unwinder reports instead.
pub(crate) const STATIC_THROW_FATAL_LEN_OFFSET: usize = 32;
/// Creation line returned by `getLine()`, zero when unknown.
pub(crate) const STATIC_THROW_LINE_OFFSET: usize = 40;

/// Emits `__rt_throw_static` for the target architecture.
///
/// Without an active handler and with a short report, it drains output buffers, writes the
/// report to the stream `display_errors` selects and exits with PHP's uncaught status.
/// Otherwise it builds the compact 56-byte throwable, publishes it in `_exc_value` and
/// enters `__rt_throw_current`.
pub fn emit_throw_static(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: throw_static ---");
    emitter.label_global("__rt_throw_static");

    // -- keep the descriptor across the helper calls --
    emitter.instruction("sub sp, sp, #32");                                     // reserve the descriptor slot and frame linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save the site's frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // install the helper's frame pointer
    emitter.instruction("str x0, [sp]");                                        // keep the descriptor address

    // -- uncaught: report and exit when the site carries a short report --
    abi::emit_load_symbol_to_reg(emitter, "x9", "_exc_handler_top", 0);
    emitter.instruction("cbnz x9, __rt_throw_static_object");                   // a catch handler is active: throw normally
    emitter.instruction(&format!("ldr x9, [x0, #{STATIC_THROW_FATAL_LEN_OFFSET}]")); // load the short report length
    emitter.instruction("cbz x9, __rt_throw_static_object");                    // no short report: the unwinder prints the full one
    emitter.instruction("bl __rt_ob_flush_all");                                // drain buffered output before the fatal report
    emitter.instruction("ldr x9, [sp]");                                        // reload the descriptor
    emitter.instruction(&format!("ldr x1, [x9, #{STATIC_THROW_FATAL_OFFSET}]")); // report bytes
    emitter.instruction(&format!("ldr x2, [x9, #{STATIC_THROW_FATAL_LEN_OFFSET}]")); // report length
    emitter.instruction("bl __rt_fatal_raw_write");                             // write to the stream display_errors selects (nothing when off)
    abi::emit_runtime_exit(emitter, UNCAUGHT_EXIT_STATUS);

    // -- build the compact throwable: message, code, creation line, previous --
    emitter.label("__rt_throw_static_object");
    emitter.instruction("mov x0, #56");                                         // compact Throwable payload size
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the exception object payload
    emitter.instruction("mov x9, #6");                                          // heap kind 6 = throwable object instance
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp the allocation as a runtime object
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the new object to its PHP object handle
    emitter.instruction("ldr x10, [sp]");                                       // reload the descriptor
    emitter.instruction(&format!("ldr x9, [x10, #{STATIC_THROW_CLASS_ID_OFFSET}]")); // address of this program's class id
    emitter.instruction("ldr x9, [x9]");                                        // load the built-in throwable class id
    emitter.instruction("str x9, [x0]");                                        // store the class id at the object header
    emitter.instruction(&format!("ldr x9, [x10, #{STATIC_THROW_MESSAGE_OFFSET}]")); // static message pointer
    emitter.instruction("str x9, [x0, #8]");                                    // store the exception message pointer
    emitter.instruction(&format!("ldr x9, [x10, #{STATIC_THROW_MESSAGE_LEN_OFFSET}]")); // static message length
    emitter.instruction("str x9, [x0, #16]");                                   // store the exception message length
    emitter.instruction("str xzr, [x0, #24]");                                  // exception code defaults to zero
    emitter.instruction(&format!("ldr x9, [x10, #{STATIC_THROW_LINE_OFFSET}]")); // creation line, zero when unknown
    emitter.instruction(&format!(                                               // record the throwable's creation line
        "str x9, [x0, #{}]",
        sentinels::THROWABLE_CREATION_LINE_OFFSET
    ));                                                                         // getLine() answers from this word
    emitter.instruction("str xzr, [x0, #40]");                                  // previous defaults to null
    abi::emit_store_reg_to_symbol(emitter, "x0", "_exc_value", 0);

    // -- enter the unwinder as the throw site itself would --
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the site's frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("b __rt_throw_current");                                // enter the standard exception unwinder
}

/// Emits the x86_64 variant of `__rt_throw_static`.
///
/// Throw sites may sit inside pushed temporaries, so the helper realigns `rsp` for its own
/// calls and keeps the descriptor relative to `rbp`.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: throw_static ---");
    emitter.label_global("__rt_throw_static");

    // -- keep the descriptor across the helper calls --
    emitter.instruction("push rbp");                                            // preserve the site's frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("push rdi");                                            // keep the descriptor address at [rbp - 8]
    emitter.instruction("and rsp, -16");                                        // align nested calls whatever the site's stack depth

    // -- uncaught: report and exit when the site carries a short report --
    abi::emit_load_symbol_to_reg(emitter, "r10", "_exc_handler_top", 0);
    emitter.instruction("test r10, r10");                                       // is a catch handler active?
    emitter.instruction("jnz __rt_throw_static_object");                        // yes: throw normally
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the descriptor
    emitter.instruction(&format!("cmp QWORD PTR [r10 + {STATIC_THROW_FATAL_LEN_OFFSET}], 0")); // does the site carry a short report?
    emitter.instruction("je __rt_throw_static_object");                         // no: the unwinder prints the full one
    emitter.instruction("call __rt_ob_flush_all");                              // drain buffered output before the fatal report
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the descriptor
    emitter.instruction(&format!("mov rsi, QWORD PTR [r10 + {STATIC_THROW_FATAL_OFFSET}]")); // report bytes
    emitter.instruction(&format!("mov rdx, QWORD PTR [r10 + {STATIC_THROW_FATAL_LEN_OFFSET}]")); // report length
    emitter.instruction("call __rt_fatal_raw_write");                           // write to the stream display_errors selects (nothing when off)
    abi::emit_runtime_exit(emitter, UNCAUGHT_EXIT_STATUS);

    // -- build the compact throwable: message, code, creation line, previous --
    emitter.label("__rt_throw_static_object");
    emitter.instruction("mov rax, 56");                                         // compact Throwable payload size
    emitter.instruction("call __rt_heap_alloc");                                // allocate the exception object payload
    emitter.instruction(&format!("mov r10, 0x{:x}", sentinels::x86_64_heap_kind_word(6))); // canonical x86_64 throwable heap kind
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the allocation as a runtime object
    emitter.instruction("call __rt_object_handle_acquire");                     // bind the new object to its PHP object handle
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the descriptor
    emitter.instruction(&format!("mov r10, QWORD PTR [r11 + {STATIC_THROW_CLASS_ID_OFFSET}]")); // address of this program's class id
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the built-in throwable class id
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store the class id at the object header
    emitter.instruction(&format!("mov r10, QWORD PTR [r11 + {STATIC_THROW_MESSAGE_OFFSET}]")); // static message pointer
    emitter.instruction("mov QWORD PTR [rax + 8], r10");                        // store the exception message pointer
    emitter.instruction(&format!("mov r10, QWORD PTR [r11 + {STATIC_THROW_MESSAGE_LEN_OFFSET}]")); // static message length
    emitter.instruction("mov QWORD PTR [rax + 16], r10");                       // store the exception message length
    emitter.instruction("mov QWORD PTR [rax + 24], 0");                         // exception code defaults to zero
    emitter.instruction(&format!("mov r10, QWORD PTR [r11 + {STATIC_THROW_LINE_OFFSET}]")); // creation line, zero when unknown
    emitter.instruction(&format!(                                               // record the throwable's creation line
        "mov QWORD PTR [rax + {}], r10",
        sentinels::THROWABLE_CREATION_LINE_OFFSET
    ));                                                                         // getLine() answers from this word
    emitter.instruction("mov QWORD PTR [rax + 40], 0");                         // previous defaults to null
    abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);

    // -- enter the unwinder as the throw site itself would --
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the site's frame pointer, leaving its return address
    emitter.instruction("jmp __rt_throw_current");                              // enter the standard exception unwinder
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::localize_internal_labels;
    use crate::codegen_support::platform::Target;
    use std::process::Command;

    /// The helper exists on every supported target and tail-jumps into the unwinder with the
    /// site's linkage restored, never calling it from inside its own frame.
    #[test]
    fn every_target_tail_jumps_into_the_unwinder() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for pic in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emitter.pic_data_refs = pic;
                emit_throw_static(&mut emitter);
                let (restore, jump, call) = if emitter.target.arch == Arch::AArch64 {
                    ("ldp x29, x30, [sp, #16]", "b __rt_throw_current", "bl __rt_throw_current")
                } else {
                    ("pop rbp", "jmp __rt_throw_current", "call __rt_throw_current")
                };
                let asm = emitter.output();
                assert!(asm.contains("__rt_throw_static:"), "{name}, PIC={pic}\n{asm}");
                assert!(asm.find(restore).unwrap() < asm.find(jump).unwrap(), "{name}\n{asm}");
                assert!(!asm.contains(call), "{name}, PIC={pic}\n{asm}");
            }
        }
    }

    /// The helper assembles on every target in each relocation, dead-strip and boundary mode,
    /// including the local label of the cdylib exit escape.
    #[test]
    fn assembles_on_all_targets_and_modes() {
        if Command::new("clang").arg("--version").output().is_err() {
            eprintln!("clang unavailable: cross-assembly check skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("elephc-throw-static-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, triple) in [
            ("macos-aarch64", "arm64-apple-macos11"),
            ("ios-arm64", "arm64-apple-ios13.0"),
            ("ios-sim-arm64", "arm64-apple-ios13.0-simulator"),
            ("linux-aarch64", "aarch64-linux-gnu"),
            ("linux-x86_64", "x86_64-linux-gnu"),
        ] {
            let target = Target::parse(name).unwrap();
            for (pic, dead_strip, boundary) in [(false, false, false), (false, true, false), (true, false, true)] {
                let mut emitter = Emitter::new(target);
                emitter.pic_data_refs = pic;
                emitter.dead_strip = dead_strip;
                emitter.cdylib_boundary = boundary;
                if target.arch == Arch::X86_64 {
                    emitter.raw(".intel_syntax noprefix");
                }
                emitter.raw(".text");
                emit_throw_static(&mut emitter);
                let labels = emitter.take_internal_labels();
                let source = dir.join(format!("{name}-{pic}-{dead_strip}.s"));
                std::fs::write(&source, localize_internal_labels(&emitter.output(), &labels)).unwrap();
                let output = Command::new("clang")
                    .args(["-target", triple, "-c"])
                    .arg(&source)
                    .arg("-o")
                    .arg(source.with_extension("o"))
                    .output()
                    .unwrap();
                assert!(output.status.success(), "{name}, PIC={pic}: {}", String::from_utf8_lossy(&output.stderr));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
