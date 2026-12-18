//! Purpose:
//! Emits the private compiled PHP return ownership marker on every supported target.
//!
//! Called from:
//! - EIR return lowering, compiled call result boxing and method ABI adapters.
//!
//! Key details:
//! - The marker is caller-saved and must survive adapter cleanup independently of the payload.
//! - Native C intrinsics do not participate in this protocol.

use crate::{Arch, Emitter};

/// Publishes whether this exact EIR return path transfers its result owner.
pub fn emit_php_return_status(emitter: &mut impl Emitter, owned: bool) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(if owned {                                      // publish the exact EIR return-path ownership status
                "mov x15, #1"
            } else {
                "mov x15, xzr"
            });
        }
        Arch::X86_64 => {
            emitter.instruction(if owned {                                      // publish the exact EIR return-path ownership status
                "mov r11d, 1"
            } else {
                "xor r11d, r11d"
            });
        }
    }
}

/// Preserves the internal marker before argument cleanup can issue another call.
pub fn emit_store_php_return_status(emitter: &mut impl Emitter, offset: usize) {
    let status_reg = status_reg(emitter.arch());
    emitter.store_at_offset(status_reg, offset);
}

/// Restores a previously preserved internal marker.
pub fn emit_load_php_return_status(emitter: &mut impl Emitter, offset: usize) {
    let status_reg = status_reg(emitter.arch());
    emitter.load_at_offset(status_reg, offset);
}

/// Keeps a path-specific marker in an aligned temporary slot across shared return cleanup.
pub fn emit_push_php_return_status(emitter: &mut impl Emitter) {
    emitter.emit_push_reg(status_reg(emitter.arch()));
}

/// Restores the marker after shared cleanup without changing the typed result registers.
pub fn emit_pop_php_return_status(emitter: &mut impl Emitter) {
    emitter.emit_pop_reg(status_reg(emitter.arch()));
}

/// Branches when the current compiled PHP return transfers an existing owner.
pub fn emit_branch_if_php_return_owned(emitter: &mut impl Emitter, owned_label: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!(                                       // transfer a result whose EIR return path already owns its storage
                "cbnz x15, {}",
                owned_label
            ));
        }
        Arch::X86_64 => {
            emitter.instruction("test r11, r11");                               // inspect the per-return EIR ownership status from the callable entry
            emitter.instruction(&format!("jne {}", owned_label));               // transfer a result whose EIR return path already owns its storage
        }
    }
}

/// Gives borrowed string bytes an independent owner before another call can overwrite them.
pub fn emit_own_borrowed_string_return(emitter: &mut impl Emitter) {
    let (pointer, _) = emitter.string_result_regs();
    emitter.emit_branch_if_zero_wide(pointer, "973f");
    emit_branch_if_php_return_owned(emitter, "973f");
    emitter.emit_call_label("__rt_str_persist");
    emitter.label("973");
}

/// Returns the private caller-saved register used by the compiled PHP ABI.
fn status_reg(arch: Arch) -> &'static str {
    match arch {
        Arch::AArch64 => "x15",
        Arch::X86_64 => "r11",
    }
}
