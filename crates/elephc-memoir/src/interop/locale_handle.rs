//! Purpose:
//! Owns the cached native locale handle used by numeric conversion.
//!
//! Called from:
//! - The compiler's locale-independent numeric parsing helper.
//!
//! Key details:
//! - The foreign handle is reused for the lifetime of the program.
//! - A failed allocation leaves the slot empty so later attempts can retry.

use crate::{Arch, Emitter, abi, data::{DataTarget, StaticStorage}};

const NUMERIC_LOCALE: StaticStorage = StaticStorage {
    symbol: "_elephc_c_locale",
    bytes: 8,
};

/// Declares the process-wide locale-handle slot.
pub fn append_storage(out: &mut String, target: &impl DataTarget) {
    NUMERIC_LOCALE.append(out, target);
}

/// Loads or creates the numeric locale handle, returning it in x9/r9.
/// The caller supplies the target's mask and keeps the locale name alive for the call.
pub fn emit_get_or_create(emitter: &mut impl Emitter, mask: i64, name: &str, ready: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    let (result, first, second, third, handle) = if arm {
        ("x0", "x0", "x1", "x2", "x9")
    } else {
        ("rax", "rdi", "rsi", "rdx", "r9")
    };
    abi::emit_load_symbol_to_reg(emitter, handle, NUMERIC_LOCALE.symbol, 0);
    if arm {
        emitter.instruction(&format!("cbnz x9, {ready}"));                      // reuse a published handle
    } else {
        emitter.instruction("test r9, r9");                                     // detect a published handle
        emitter.instruction(&format!("jnz {ready}"));                           // skip allocation once the cache is live
    }
    abi::emit_load_int_immediate(emitter, first, mask);
    abi::emit_symbol_address(emitter, second, name);
    abi::emit_load_int_immediate(emitter, third, 0);
    emitter.bl_c("newlocale");
    abi::emit_store_reg_to_symbol(emitter, result, NUMERIC_LOCALE.symbol, 0);
    emitter.instruction(if arm { "mov x9, x0" } else { "mov r9, rax" });        // deliver the new handle or its null result
    emitter.label(ready);
}
