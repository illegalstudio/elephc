//! Purpose:
//! Lowers `Op::StrNulGuard` and `Op::StrNulToEmpty`, the checks that keep a PHP string with an
//! embedded NUL byte from reaching libc as a C string (php's null-byte-injection refusal for
//! paths and commands).
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction`.
//!
//! Key details:
//! - The operand is a `Str`; the result is the same string. The hot path is a short inline byte
//!   scan; the refusal lives in the function's out-of-line cold section
//!   (`FunctionContext::emit_cold_path`), so the guard adds no EIR basic block.
//! - `StrNulGuard` carries the message in its immediate and throws a catchable `ValueError` with
//!   it verbatim (the text is built once, from the neutral contract's function and parameter
//!   names, by `crate::builtins::semantics`). `StrNulToEmpty` publishes the canonical empty
//!   string instead, so the read-only query it feeds (`file_exists`, `is_file`, `filesize`, ...)
//!   answers `false` like php.
//! - A `ConstStr` operand without a NUL byte needs no scan at all: the guard folds to a plain
//!   forward of the operand, so literal paths cost nothing at run time. A literal that does
//!   contain a NUL still takes the runtime path and behaves like php.
//! - Registers are free to clobber: later instructions reload their operands, and the only
//!   value the instruction leaves is its own result.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Immediate, Instruction, Op, ValueDef, ValueId};

use super::super::context::FunctionContext;
use super::{expect_operand, require_string, store_if_result};

/// Lowers one NUL-byte guard: inline scan, refusal out of line.
pub(in crate::codegen::lower_inst) fn lower_str_nul_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let throws = inst.op == Op::StrNulGuard;
    let message = if throws {
        let Some(Immediate::Data(data_id)) = inst.immediate else {
            return Err(CodegenIrError::unsupported(
                "str_nul_guard without a message immediate".to_string(),
            ));
        };
        ctx.module
            .data
            .strings
            .get(data_id.as_raw() as usize)
            .cloned()
            .ok_or_else(|| CodegenIrError::missing_entry("data string", data_id.as_raw()))?
    } else {
        String::new()
    };
    let loaded = ctx.load_value_to_result(value)?;
    require_string(loaded, inst)?;
    if literal_without_nul(ctx, value) {
        return store_if_result(ctx, inst);
    }

    let cold = ctx.next_label("str_nul_guard_cold");
    let done = ctx.next_label("str_nul_guard_done");
    let scan = ctx.next_label("str_nul_guard_scan");
    emit_nul_scan(ctx, &scan, &cold, &done);
    ctx.emitter.label(&done);
    ctx.emit_cold_path(|ctx| {
        ctx.emitter.label(&cold);
        if throws {
            super::exceptions::emit_value_error(ctx, &message);
        } else {
            super::strings::emit_canonical_empty_string(ctx);
            abi::emit_jump(ctx.emitter, &done);
        }
        Ok(())
    })?;
    store_if_result(ctx, inst)
}

/// Emits the byte scan over the string result registers; a NUL byte branches to `cold`.
pub(in crate::codegen::lower_inst) fn emit_nul_scan(ctx: &mut FunctionContext<'_>, scan: &str, cold: &str, done: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x9, x1");                              // start the scan at the string pointer
            ctx.emitter.instruction("add x10, x1, x2");                         // compute the end of the string bytes
            ctx.emitter.label(scan);
            ctx.emitter.instruction("cmp x9, x10");                             // stop once every byte has been inspected
            ctx.emitter.instruction(&format!("b.hs {done}"));                   // no NUL byte found: the string is a valid C path
            ctx.emitter.instruction("ldrb w11, [x9], #1");                      // load the next byte and advance the cursor
            ctx.emitter.instruction(&format!("cbnz w11, {scan}"));              // a non-NUL byte keeps the scan going
            ctx.emitter.instruction(&format!("b {cold}"));                      // an embedded NUL byte leaves for the refusal path
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("xor ecx, ecx");                            // start the scan at byte offset zero
            ctx.emitter.label(scan);
            ctx.emitter.instruction("cmp rcx, rdx");                            // stop once every byte has been inspected
            ctx.emitter.instruction(&format!("jae {done}"));                    // no NUL byte found: the string is a valid C path
            ctx.emitter.instruction("cmp BYTE PTR [rax + rcx], 0");             // test the current byte against NUL
            ctx.emitter.instruction(&format!("je {cold}"));                     // an embedded NUL byte leaves for the refusal path
            ctx.emitter.instruction("inc rcx");                                 // advance to the next byte
            ctx.emitter.instruction(&format!("jmp {scan}"));                    // keep scanning
        }
    }
}

/// Resolves a value to the string a throwing NUL guard forwards.
///
/// `guard_path_operands` hands a builtin the `StrNulGuard` result instead of the operand, yet the
/// guard returns the very same string. A lowering that inspects the DEFINITION of a path operand
/// (a literal prefix such as `zip://`, to pick a wrapper route or to accept a `$context`) calls
/// this first so the guard stays transparent to it. `StrNulToEmpty` is deliberately NOT looked
/// through: it may replace the string by an empty one, so its result is not the operand.
pub(in crate::codegen::lower_inst) fn str_nul_guard_source(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> ValueId {
    let Some(value_ref) = ctx.function.value(value) else {
        return value;
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return value;
    };
    match ctx.function.instruction(inst) {
        Some(def) if def.op == Op::StrNulGuard => def.operands.first().copied().unwrap_or(value),
        _ => value,
    }
}

/// Returns whether `value` is a `ConstStr` whose bytes contain no NUL, so the scan can fold away.
fn literal_without_nul(ctx: &FunctionContext<'_>, value: ValueId) -> bool {
    let Some(value) = ctx.function.value(value) else {
        return false;
    };
    let ValueDef::Instruction { inst, .. } = value.def else {
        return false;
    };
    let Some(def) = ctx.function.instruction(inst) else {
        return false;
    };
    if def.op != Op::ConstStr {
        return false;
    }
    let data = match def.immediate {
        Some(Immediate::Data(data)) | Some(Immediate::ProfiledData { data, .. }) => data,
        _ => return false,
    };
    ctx.module
        .data
        .strings
        .get(data.as_raw() as usize)
        .is_some_and(|text| !text.contains('\0'))
}
