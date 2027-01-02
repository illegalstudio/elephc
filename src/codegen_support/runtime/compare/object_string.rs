//! Purpose:
//! Emits `__rt_object_string_compare`, PHP's ordering of an object beside a string: an object
//! with `__toString()` converts and the two strings compare, any other object ranks above the
//! string, and an enum case is not comparable at all.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::compare`.
//! - The object-versus-string arms of `__rt_mixed_loose_eq` and `__rt_php_compare`.
//!
//! Key details:
//! - `__toString()` is PHP code: it can throw, and it can overwrite the variables that hold the
//!   compared values. Both operands are therefore copied into cells this frame owns, and cleanup
//!   records release the cells when the method throws.
//! - An eval-declared class can carry its compiled parent's class id, so with the eval bridge
//!   linked the bridge is asked before the class-id table.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

// Frame slots, as distances below the frame pointer.
const OBJECT: usize = 8;
const STRING: usize = 16;
const STRING_LEN: usize = 24;
const TEXT: usize = 32;
const TEXT_LEN: usize = 40;
const OBJECT_CELL: usize = 48;
const STRING_CELL: usize = 56;
const RESULT: usize = 64;
/// The 48-byte cleanup records that publish the two cells while `__toString()` runs.
const OBJECT_GUARD: usize = 112;
const STRING_GUARD: usize = 160;
const FRAME: usize = 176;

/// Runtime value tags of the two cells.
const TAG_STRING: i64 = 1;
const TAG_OBJECT: i64 = 6;

/// Emits `__rt_object_string_compare(object, string, length)`.
///
/// The operands stay borrowed. The integer result register holds `-1`, `0` or `1`, the object's
/// place relative to the string, and AArch64 `x1` / x86_64 `rdx` holds 1 when the two are not
/// comparable (an enum case), the flag `__rt_php_compare` reports for unordered operands.
pub fn emit_object_string_compare(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.blank();
    emitter.comment("--- runtime: object_string_compare ---");
    emitter.label_global("__rt_object_string_compare");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_osc");
    let [t0, t1, ..] = a.t;
    let (ret, flag) = (a.ret, a.unboxed[if a.ret == "rax" { 2 } else { 1 }]);
    for (index, slot) in [OBJECT, STRING, STRING_LEN].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }

    a.note("-- an object converts when its class has a __toString() --");
    if eval_bridge {
        a.load(t0, OBJECT);
        abi::emit_eval_object_has_to_string(a.e, t0);
        a.bri(Cond::Ne, ret, 0, "convert");
    }
    a.load(t1, OBJECT);
    a.load_word(t0, t1, 0);
    a.symbol(t1, "_class_tostring_count");
    a.load_word(t1, t1, 0);
    a.br(Cond::Hs, t0, t1, "opaque");
    a.symbol(t1, "_class_tostring_ptrs");
    a.shl(t0, 3);
    a.add(t1, t0);
    a.load_word(t1, t1, 0);
    a.bri(Cond::Ne, t1, 0, "convert");

    a.label("opaque");
    a.note("-- an enum case is not comparable; any other object ranks above a string --");
    let object = a.arg(0);
    a.load(object, OBJECT);
    a.call("__rt_obj_is_enum");
    let plain = a.local("plain");
    a.branch_const(Cond::Eq, ret, 0, &plain);
    a.li(ret, 1);
    a.li(flag, 1);
    a.jmp("return");
    a.bind(&plain);
    a.li(ret, 1);
    a.li(flag, 0);
    a.jmp("return");

    a.label("convert");
    a.note("-- own both operands while PHP code runs --");
    let [tag, low, high] = a.boxed;
    a.load(low, OBJECT);
    a.li(high, 0);
    a.li(tag, TAG_OBJECT);
    a.call("__rt_mixed_from_value");
    a.store(ret, OBJECT_CELL);
    a.load(low, STRING);
    a.load(high, STRING_LEN);
    a.li(tag, TAG_STRING);
    a.call("__rt_mixed_from_value");
    a.store(ret, STRING_CELL);
    let guards = [(OBJECT_CELL, OBJECT_GUARD), (STRING_CELL, STRING_GUARD)];
    let owner = abi::tertiary_scratch_reg(a.e);
    for (cell, guard) in guards {
        a.area(owner, cell);
        abi::emit_link_call_operand_owner_in_frame(a.e, owner, guard);
    }
    a.load(ret, OBJECT_CELL);
    a.call("__rt_mixed_cast_string");
    let [pointer, length] = a.text;
    a.store(pointer, TEXT);
    a.store(length, TEXT_LEN);
    for (_, guard) in guards.into_iter().rev() {
        abi::emit_unlink_call_operand_owner_in_frame(a.e, guard);
    }

    a.note("-- compare the text with the owned copy of the string --");
    a.load(ret, STRING_CELL);
    a.call("__rt_mixed_unbox");
    let [_, low, high] = a.unboxed;
    a.store(low, STRING);
    a.store(high, STRING_LEN);
    let first = usize::from(ret == "x0");
    for (index, slot) in [TEXT, TEXT_LEN, STRING, STRING_LEN].into_iter().enumerate() {
        let argument = a.arg(first + index);
        a.load(argument, slot);
    }
    a.call("__rt_str_smart_cmp");
    a.store(ret, RESULT);

    a.load(ret, TEXT);
    a.call("__rt_heap_free_safe");
    for cell in [STRING_CELL, OBJECT_CELL] {
        a.load(ret, cell);
        a.call("__rt_decref_mixed");
    }
    a.load(ret, RESULT);
    a.li(flag, 0);
    a.label("return");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target converts through the shared cast with both operands guarded, and asks the
    /// eval bridge only when the runtime links it.
    #[test]
    fn conversion_is_guarded_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for eval_bridge in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emit_object_string_compare(&mut emitter, eval_bridge);
                let asm = emitter.output();
                let cast = asm.find("__rt_mixed_cast_string").expect("the conversion");
                let guarded = asm.find("publish pending reference return owner").expect("a guard");
                assert!(guarded < cast, "{name}: {asm}");
                assert_eq!(asm.matches("publish pending reference return owner").count(), 2, "{name}");
                assert_eq!(asm.contains("__elephc_eval_dynamic_object_has_to_string"), eval_bridge, "{name}");
            }
        }
    }
}
