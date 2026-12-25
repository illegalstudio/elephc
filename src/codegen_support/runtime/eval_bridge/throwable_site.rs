//! Purpose:
//! Lets interpreted code give a Throwable its creation line, its file and its stack trace.
//!
//! Called from:
//! - Both architecture arms of `super::emit_eval_bridge_runtime()`.
//!
//! Key details:
//! - Objects the interpreter allocates carry no line, and neither do errors the runtime raises
//!   inside a builtin that the interpreter calls. A line recorded with a trace is never replaced;
//!   one without a trace was copied from the published call site, without its file.
//! - The query answers false for every value that is not a Throwable, so callers need no class test.
//! - The cell and the text are borrowed; the runtime copies the text into the Throwable.

use super::*;

/// Emits the query, the setter and the shared runtime helper behind the setter.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_query(emitter);
    emit_setter(emitter);
    crate::codegen_support::runtime::exceptions::emit_adopt_site(emitter);
}

/// Emits `__elephc_eval_throwable_lacks_site(cell)`: one for a Throwable whose
/// origin, line and trace, is not recorded.
fn emit_query(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_throwable_lacks_site");
    abi::emit_frame_prologue(emitter, 16);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_call_label(emitter, "__rt_mixed_unbox"); // x0 = runtime tag, x1 = payload low word
            emitter.instruction("cmp x0, #6");                                  // runtime tag 6 = object
            emitter.instruction("csel x0, x1, xzr, eq");                        // any other value carries no metadata
            abi::emit_call_label(emitter, "__rt_throwable_word_address");
            emitter.instruction("cbz x0, __elephc_eval_throwable_lacks_site_done"); // not a Throwable
            emitter.instruction("ldr x9, [x0]");                                // creation line, trace reference and scanned flag
            emitter.instruction("mov w10, w9");                                 // the low half is the line
            emitter.instruction("ubfx x11, x9, #32, #31");                      // the trace reference sits above it
            emitter.instruction("cmp x11, #0");                                 // was a trace recorded with the line?
            emitter.instruction("csel x10, xzr, x10, eq");                      // an untraced line is only the bridge's published call site
            emitter.instruction("cmp x10, #0");                                 // is any origin left?
            emitter.instruction("cset x0, eq");                                 // report a Throwable without an origin
            emitter.instruction("cmp x9, #0");                                  // the sign bit marks a scanned source
            emitter.instruction("csel x0, x0, xzr, ge");                        // which is a known origin of its own
        }
        Arch::X86_64 => {
            emitter.instruction("mov rax, rdi");                                // the unbox helper reads its cell from rax
            abi::emit_call_label(emitter, "__rt_mixed_unbox"); // rax = runtime tag, rdi = payload low word
            emitter.instruction("cmp rax, 6");                                  // runtime tag 6 = object
            emitter.instruction("mov eax, 0");                                  // any other value carries no metadata
            emitter.instruction("cmove rax, rdi");                              // select the object payload
            abi::emit_call_label(emitter, "__rt_throwable_word_address");
            emitter.instruction("test rax, rax");                               // is the value a Throwable?
            emitter.instruction("jz __elephc_eval_throwable_lacks_site_done");  // no metadata word to fill
            emitter.instruction("mov r10, QWORD PTR [rax]");                    // creation line, trace reference and scanned flag
            emitter.instruction("xor eax, eax");                                // assume a known origin
            emitter.instruction("test r10, r10");                               // the sign bit marks a scanned source
            emitter.instruction("js __elephc_eval_throwable_lacks_site_done");  // which is a known origin of its own
            emitter.instruction("test r10d, r10d");                             // does the word hold a line?
            emitter.instruction("sete al");                                     // report a Throwable without an origin
            emitter.instruction("mov r11, r10");                                // keep the word while isolating its trace reference
            emitter.instruction("shr r11, 32");                                 // the trace reference sits above the line
            emitter.instruction("jnz __elephc_eval_throwable_lacks_site_done"); // a recorded trace belongs to the recorded line
            emitter.instruction("mov eax, 1");                                  // an untraced line is only the bridge's published call site
        }
    }
    emitter.label("__elephc_eval_throwable_lacks_site_done");
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Emits `__elephc_eval_throwable_adopt_site(cell, line, text, length)`.
fn emit_setter(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_throwable_adopt_site");
    abi::emit_frame_prologue(emitter, 48);
    let arguments: Vec<_> =
        (1..4).map(|index| (abi::int_arg_reg_name(emitter.target, index), index * 8)).collect();
    for (register, slot) in &arguments {
        abi::store_at_offset(emitter, register, *slot);
    }
    // The runtime helper takes the object in the integer result register.
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_call_label(emitter, "__rt_mixed_unbox"); // x1 = object payload
            emitter.instruction("mov x0, x1");                                  // pass the Throwable itself
            for (register, slot) in &arguments {
                abi::load_at_offset(emitter, register, *slot);
            }
        }
        Arch::X86_64 => {
            emitter.instruction("mov rax, rdi");                                // the unbox helper reads its cell from rax
            abi::emit_call_label(emitter, "__rt_mixed_unbox"); // rdi = object payload
            emitter.instruction("mov rax, rdi");                                // pass the Throwable itself
            for (register, slot) in [("rdi", 8), ("rsi", 16), ("rdx", 24)] {
                abi::load_at_offset(emitter, register, slot);
            }
        }
    }
    abi::emit_call_label(emitter, "__rt_throwable_adopt_site");
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target exports the pair Magician links against and the shared helper.
    #[test]
    fn site_helpers_exist_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit(&mut emitter);
            let mut symbols = vec!["__rt_throwable_adopt_site".to_string()];
            for symbol in ["__elephc_eval_throwable_lacks_site", "__elephc_eval_throwable_adopt_site"] {
                symbols.push(emitter.target.extern_symbol(symbol));
            }
            let assembly = emitter.output();
            for symbol in symbols {
                assert!(assembly.contains(&format!(".globl {symbol}\n")), "{name}: {symbol}");
            }
        }
    }
}
