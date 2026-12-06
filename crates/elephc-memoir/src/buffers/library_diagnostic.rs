//! Purpose:
//! Owns the fixed diagnostic channel returned by compiled library exports.
//!
//! Called from:
//! - The compiler's cdylib and staticlib boundary emitters.
//!
//! Key details:
//! - Publication copies borrowed bytes into bounded process-lifetime storage.
//! - Clearing preserves every incoming C argument register.
//! - The returned pointer stays valid until the next boundary mutation.

use crate::{Arch, Emitter, abi, data::StaticStorage};

const PRESENT: StaticStorage = StaticStorage { symbol: "_elephc_last_error_present", bytes: 8 };
const LENGTH: StaticStorage = StaticStorage { symbol: "_elephc_last_error_length", bytes: 8 };
const BUFFER: StaticStorage = StaticStorage { symbol: "_elephc_last_error_buffer", bytes: 4_096 };

/// Returns the complete fixed storage inventory in declaration order.
pub const fn storage() -> [StaticStorage; 3] { [PRESENT, LENGTH, BUFFER] }

/// Emits the bounded copy helper that publishes one borrowed diagnostic.
pub fn emit_copy_helper(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- cdylib: copy borrowed diagnostic into stable storage ---");
    emitter.label_global("__rt_cdylib_set_error");
    match emitter.arch() {
        Arch::AArch64 => {
            BUFFER.emit_address(emitter, "x9");
            emitter.instruction(&format!("mov x10, #{}", BUFFER.bytes - 1));   // cap the copied diagnostic to stable buffer capacity
            emitter.instruction("cmp x1, x10");                               // bound the stable diagnostic copy to its recorded length
            emitter.instruction("csel x1, x1, x10, ls");                      // move bounded diagnostic state between source and stable storage
            emitter.instruction("mov x11, #0");                               // move bounded diagnostic state between source and stable storage
            emitter.label("L_cdylib_error_copy_aarch64");
            emitter.instruction("cmp x11, x1");                               // bound the stable diagnostic copy to its recorded length
            emitter.instruction("b.hs L_cdylib_error_copied_aarch64");        // finish when the bounded diagnostic copy reaches its length
            emitter.instruction("ldrb w12, [x0, x11]");                       // load one byte from the borrowed diagnostic
            emitter.instruction("strb w12, [x9, x11]");                       // copy one byte into stable diagnostic storage
            emitter.instruction("add x11, x11, #1");                          // advance the diagnostic copy cursor
            emitter.instruction("b L_cdylib_error_copy_aarch64");             // continue the bounded diagnostic copy loop
            emitter.label("L_cdylib_error_copied_aarch64");
            emitter.instruction("strb wzr, [x9, x1]");                        // NUL-terminate the stable diagnostic storage
            emitter.emit_store_reg_to_symbol("x1", LENGTH.symbol, 0);
            emit_present(emitter, 1);
            emitter.instruction("ret");                                       // return to the current C-ABI caller
        }
        Arch::X86_64 => {
            BUFFER.emit_address(emitter, "r8");
            emitter.instruction(&format!("mov r9, {}", BUFFER.bytes - 1));     // cap the copied diagnostic to stable buffer capacity
            emitter.instruction("cmp rsi, r9");                               // bound the stable diagnostic copy to its recorded length
            emitter.instruction("cmova rsi, r9");                             // move bounded diagnostic state between source and stable storage
            emitter.instruction("xor r10d, r10d");                            // move bounded diagnostic state between source and stable storage
            emitter.label("L_cdylib_error_copy_x86_64");
            emitter.instruction("cmp r10, rsi");                              // bound the stable diagnostic copy to its recorded length
            emitter.instruction("jae L_cdylib_error_copied_x86_64");          // finish when the bounded diagnostic copy reaches its length
            emitter.instruction("movzx r11d, BYTE PTR [rdi + r10]");          // load one byte from the borrowed diagnostic
            emitter.instruction("mov BYTE PTR [r8 + r10], r11b");             // copy one byte into stable diagnostic storage
            emitter.instruction("add r10, 1");                                // advance the diagnostic copy cursor
            emitter.instruction("jmp L_cdylib_error_copy_x86_64");            // continue the bounded diagnostic copy loop
            emitter.label("L_cdylib_error_copied_x86_64");
            emitter.instruction("mov BYTE PTR [r8 + rsi], 0");                // NUL-terminate the stable diagnostic storage
            emitter.emit_store_reg_to_symbol("rsi", LENGTH.symbol, 0);
            emit_present(emitter, 1);
            emitter.instruction("ret");                                       // return to the current C-ABI caller
        }
    }
}

/// Clears diagnostic presence, length and the leading byte without clobbering C arguments.
pub fn emit_clear(emitter: &mut impl Emitter) {
    emit_present(emitter, 0);
    match emitter.arch() {
        Arch::AArch64 => {
            LENGTH.emit_address(emitter, "x9");
            emitter.instruction("str xzr, [x9]");                             // clear the recorded diagnostic length or leading byte
            BUFFER.emit_address(emitter, "x9");
            emitter.instruction("strb wzr, [x9]");                            // clear the recorded diagnostic length or leading byte
        }
        Arch::X86_64 => {
            LENGTH.emit_address(emitter, "r10");
            emitter.instruction("mov QWORD PTR [r10], 0");                    // clear the recorded diagnostic length or leading byte
            BUFFER.emit_address(emitter, "r10");
            emitter.instruction("mov BYTE PTR [r10], 0");                     // clear the recorded diagnostic length or leading byte
        }
    }
}

/// Branches to `none` when no diagnostic is present, otherwise returns its borrowed pointer.
pub fn emit_load_pointer(emitter: &mut impl Emitter, none: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            PRESENT.emit_address(emitter, "x9");
            emitter.instruction("ldr x9, [x9]");                              // load whether a stable diagnostic is currently published
            emitter.instruction(&format!("cbz x9, {none}"));                  // return NULL only when no diagnostic is recorded
            BUFFER.emit_address(emitter, "x0");
        }
        Arch::X86_64 => {
            PRESENT.emit_address(emitter, "r10");
            emitter.instruction("mov r10, QWORD PTR [r10]");                  // load whether a stable diagnostic is currently published
            emitter.instruction("test r10, r10");                             // test whether a diagnostic is recorded
            emitter.instruction(&format!("je {none}"));                       // return NULL only when no diagnostic is recorded
            BUFFER.emit_address(emitter, "rax");
        }
    }
}

/// Stores the diagnostic-presence marker through a scratch register.
fn emit_present(emitter: &mut impl Emitter, value: i64) {
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_int_immediate(emitter, scratch, value);
    emitter.emit_store_reg_to_symbol(scratch, PRESENT.symbol, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The library diagnostic channel remains one marker, one length and one bounded buffer.
    #[test]
    fn storage_inventory_has_stable_shapes() {
        let storage = storage();
        assert_eq!(storage.map(|entry| entry.bytes), [8, 8, 4_096]);
        assert_eq!(storage[2].symbol, "_elephc_last_error_buffer");
    }
}
