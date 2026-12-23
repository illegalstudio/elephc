//! Purpose:
//! Provides type-directed load, store, branch, jump, conversion, and refcount helpers for result values.
//! Normalizes scalar, string, array, object, and Mixed value movement across emitters.
//!
//! Called from:
//! - `crate::codegen`, runtime helpers, and shared wrapper emitters.
//!
//! Key details:
//! - Refcounted values require balanced retain/release behavior around borrowed and owned temporaries.
//! - Local reference-cell retirement must finish freeing the cell before a payload destructor escapes.

use crate::codegen_support::callable_descriptor;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::types::PhpType;

use super::calls::{emit_call_label, emit_pop_reg, emit_push_reg};
use super::frame::{load_at_offset, store_at_offset};
use super::immediate::{aarch64_int_load_plan, A64IntLoad};
use super::registers::{float_result_reg, int_result_reg, string_result_regs};
use crate::codegen_support::sentinels::tagged_scalar_tag_reg;

/// Stores the current result value (in result registers) of the given type at a stack frame offset.
///
/// For `PhpType::Str`, calls `__rt_str_persist` to copy the string into owned heap storage,
/// then stores the pointer and length as separate values. For `PhpType::Void`/`Never`, stores
/// a null sentinel. Refcounted types (array, object, etc.) are stored directly without
/// incrementing the refcount—the caller owns the result register value.
pub fn emit_store(emitter: &mut Emitter, ty: &PhpType, offset: usize) {
    match ty {
        PhpType::Bool | PhpType::False | PhpType::Int | PhpType::Resource(_) | PhpType::Narrow(_) => {
            store_at_offset(emitter, int_result_reg(emitter), offset); // store scalar integer-like value to stack
        }
        PhpType::Float => {
            store_at_offset(emitter, float_result_reg(emitter), offset); // store float to stack
        }
        PhpType::Str => {
            emit_call_label(emitter, "__rt_str_persist"); // copy the current string payload into owned heap storage when needed
            let (ptr_reg, len_reg) = string_result_regs(emitter);
            store_at_offset(emitter, ptr_reg, offset); // store string pointer
            store_at_offset(emitter, len_reg, offset - 8); // store string length
        }
        PhpType::Void | PhpType::Never => {
            store_at_offset(emitter, int_result_reg(emitter), offset); // store null sentinel
        }
        PhpType::TaggedScalar => {
            store_at_offset(emitter, int_result_reg(emitter), offset); // store tagged scalar payload word
            store_at_offset(emitter, tagged_scalar_tag_reg(emitter), offset - 8);
            // store tagged scalar tag word
        }
        PhpType::Iterable
        | PhpType::Mixed | PhpType::DeclaredCallable
        | PhpType::Union(_)
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Buffer(_)
        | PhpType::Callable
        | PhpType::Object(_)
        | PhpType::Packed(_)
        | PhpType::Pointer(_) => {
            store_at_offset(emitter, int_result_reg(emitter), offset); // store array/callable/object/pointer value
        }
    }
}

/// Retains a refcounted result value before it is reused or overwritten.
///
/// If `ty` is a refcounted heap value or callable descriptor, emits a retain call after
/// preserving the heap pointer in a temporary slot. The target architecture dictates
/// register preservation conventions: AArch64 uses a pre-decrement stack store, while
/// x86_64 uses a 16-byte aligned push/pop pair to maintain SysV ABI alignment.
pub fn emit_incref_if_refcounted(emitter: &mut Emitter, ty: &PhpType) {
    if matches!(ty, PhpType::Callable) {
        callable_descriptor::emit_retain_current_descriptor(emitter);
        return;
    }
    if ty.is_refcounted() {
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction("str x0, [sp, #-16]!");                     // preserve heap pointer across incref helper call
                emitter.instruction("bl __rt_incref");                          // retain shared heap value before creating a new owner
                emitter.instruction("ldr x0, [sp], #16");                       // restore original heap pointer after incref
            }
            Arch::X86_64 => {
                emit_push_reg(emitter, "rax"); // preserve the heap pointer in a 16-byte temporary slot to keep the SysV stack aligned across the helper call
                emitter.instruction("call __rt_incref");                        // retain shared heap value before creating a new owner
                emit_pop_reg(emitter, "rax"); // restore the original heap pointer after the aligned incref helper call
            }
        }
    }
}

/// Releases a refcounted result value held in `x0`.
///
/// Dispatches to the appropriate runtime helper based on the PHP type:
/// - `Mixed`/`Union` → `__rt_decref_mixed`
/// - `Array` → `__rt_decref_array`
/// - `AssocArray` → `__rt_decref_hash`
/// - `Object` → `__rt_decref_object`
/// - `Iterable` → `__rt_decref_any` (inspects heap kind)
/// - `Callable` → `__rt_callable_descriptor_release`
/// - Non-refcounted types → no-op
pub fn emit_decref_if_refcounted(emitter: &mut Emitter, ty: &PhpType) {
    if let Some(entry) = refcount_release_helper(ty) {
        emit_call_label(emitter, entry);
    }
}

/// Releases a typed owner without escaping cleanup, leaving the newly-caught flag in the result.
///
/// Objects, arrays, hashes and Mixed cells usually have another owner, so they go through the
/// routine that only pays for the exception boundary when this release is the last one.
/// Iterable and callable entries always take the boundary.
pub fn emit_decref_preserving_exception(emitter: &mut Emitter, ty: &PhpType) {
    let Some(entry) = refcount_release_helper(ty) else {
        return;
    };
    let routine = match ty {
        PhpType::Mixed
        | PhpType::Union(_)
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Object(_) => "__rt_cleanup_preserve_exception_unless_shared",
        _ => "__rt_cleanup_preserve_exception",
    };
    emit_unary_cleanup_call(emitter, routine, entry, int_result_reg(emitter));
}

/// Calls unary cleanup, accumulating its exception and returning whether this call caught one.
pub fn emit_unary_cleanup_preserving_exception(emitter: &mut Emitter, entry: &str, payload: &str) {
    emit_unary_cleanup_call(emitter, "__rt_cleanup_preserve_exception", entry, payload);
}

/// Materializes a release entry and its payload as C arguments and calls a cleanup routine.
fn emit_unary_cleanup_call(emitter: &mut Emitter, routine: &str, entry: &str, payload: &str) {
    let arg0 = super::int_arg_reg_name(emitter.target, 0);
    let arg1 = super::int_arg_reg_name(emitter.target, 1);
    super::emit_reg_move(emitter, arg1, payload);
    super::emit_symbol_address(emitter, arg0, entry);
    emit_call_label(emitter, routine);
}

/// Selects the unary release helper for one concrete or boxed heap representation.
pub(crate) fn refcount_release_helper(ty: &PhpType) -> Option<&'static str> {
    match ty {
        PhpType::Mixed | PhpType::Union(_) => Some("__rt_decref_mixed"),
        PhpType::Array(_) => Some("__rt_decref_array"),
        PhpType::AssocArray { .. } => Some("__rt_decref_hash"),
        PhpType::Object(_) => Some("__rt_decref_object"),
        PhpType::Iterable => Some("__rt_decref_any"),
        PhpType::Callable => Some("__rt_callable_descriptor_release"),
        _ => None,
    }
}

/// Releases one tracked local reference-cell owner and its payload when ownership ends.
///
/// The runtime contains payload exceptions, frees the cell, then propagates the exception.
/// Scalar payloads use a null release entry; strings and heap values use their typed helper.
pub fn emit_release_local_ref_cell(emitter: &mut Emitter, cell_reg: &str, value_ty: &PhpType) {
    emit_local_ref_cell_cleanup(emitter, cell_reg, value_ty, false);
}

/// Retires a local reference cell during unwinding and leaves destructor exceptions pending.
pub fn emit_release_local_ref_cell_preserving_exception(
    emitter: &mut Emitter,
    cell_reg: &str,
    value_ty: &PhpType,
) {
    emit_local_ref_cell_cleanup(emitter, cell_reg, value_ty, true);
}

/// Stages the release entry, cell owner and propagation mode for one bounded cell retirement.
fn emit_local_ref_cell_cleanup(emitter: &mut Emitter, cell_reg: &str, value_ty: &PhpType, defer_throw: bool) {
    let entry = match value_ty.codegen_repr() {
        PhpType::Str => Some("__rt_heap_free_safe"),
        ty => refcount_release_helper(&ty),
    };
    let arg0 = super::int_arg_reg_name(emitter.target, 0);
    let arg1 = super::int_arg_reg_name(emitter.target, 1);
    super::emit_reg_move(emitter, arg1, cell_reg);
    emit_load_int_immediate(emitter, super::int_arg_reg_name(emitter.target, 2), i64::from(defer_throw));
    if let Some(entry) = entry {
        super::emit_symbol_address(emitter, arg0, entry);
    } else {
        emit_load_int_immediate(emitter, arg0, 0);
    }
    emit_call_label(emitter, "__rt_local_ref_cell_release");
}

/// Loads a value of the given type from a stack frame offset into result registers.
///
/// For `PhpType::Str`, loads both the string pointer and length. For scalar types (bool, int,
/// float, resource), loads into the appropriate result register. For void/never, loads a null
/// sentinel. For compound types (array, object, callable, pointer, etc.), loads the heap pointer.
pub fn emit_load(emitter: &mut Emitter, ty: &PhpType, offset: usize) {
    match ty {
        PhpType::Bool | PhpType::False | PhpType::Int | PhpType::Resource(_) | PhpType::Narrow(_) => {
            load_at_offset(emitter, int_result_reg(emitter), offset); // load scalar integer-like value from stack
        }
        PhpType::Float => {
            load_at_offset(emitter, float_result_reg(emitter), offset); // load float from stack
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = string_result_regs(emitter);
            load_at_offset(emitter, ptr_reg, offset); // load string pointer
            load_at_offset(emitter, len_reg, offset - 8); // load string length
        }
        PhpType::Void | PhpType::Never => {
            load_at_offset(emitter, int_result_reg(emitter), offset); // load null sentinel
        }
        PhpType::TaggedScalar => {
            load_at_offset(emitter, int_result_reg(emitter), offset); // load tagged scalar payload word
            load_at_offset(emitter, tagged_scalar_tag_reg(emitter), offset - 8);
            // load tagged scalar tag word
        }
        PhpType::Iterable
        | PhpType::Mixed | PhpType::DeclaredCallable
        | PhpType::Union(_)
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Buffer(_)
        | PhpType::Callable
        | PhpType::Object(_)
        | PhpType::Packed(_)
        | PhpType::Pointer(_) => {
            load_at_offset(emitter, int_result_reg(emitter), offset); // load array/callable/object/pointer value
        }
    }
}

/// Branches to `label` when the integer result register is zero (coerced truthiness).
///
/// AArch64: inverse `cbnz` over an unconditional `b`; x86_64: `test` + `je`.
/// The two-instruction AArch64 sequence gives the destination `b` its +/-128 MiB range instead
/// of `cbz`'s +/-1 MiB range, which large generated PDO/class functions can exceed.
/// The integer result represents a coerced PHP truthiness value used in conditional contexts.
pub fn emit_branch_if_int_result_zero(emitter: &mut Emitter, label: &str) {
    let register = int_result_reg(emitter);
    emit_branch_if_zero_wide(emitter, register, label);
}

/// Tests a raw integer register with a short inverse branch around a wide AArch64 transfer.
pub fn emit_branch_if_zero_wide(emitter: &mut Emitter, register: &str, label: &str) {
    match emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => {
            emitter.instruction(&format!("cbnz {register}, 1f"));               // skip the long transfer when the tested register is nonzero
            emitter.instruction(&format!("b {}", label));                       // branch with the wider unconditional range when the result is zero
            emitter.label("1");
        }
        crate::codegen_support::platform::Arch::X86_64 => {
            emitter.instruction(&format!(                                       // test whether the integer result is zero
                "test {}, {}",
                register,
                register
            ));
            emitter.instruction(&format!("je {}", label));                      // branch when the coerced integer truthiness result is zero
        }
    }
}

/// Uses a wide AArch64 transfer when the caller's previous comparison was unequal.
pub fn emit_branch_if_not_equal_wide(emitter: &mut Emitter, label: &str) {
    match emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => {
            emitter.instruction("b.eq 1f");                                     // skip the transfer when the preceding comparison was equal
            emitter.instruction(&format!("b {label}"));                         // take the unequal edge with the wider branch range
            emitter.label("1");                                                // resume after the conditional transfer
        }
        crate::codegen_support::platform::Arch::X86_64 => {
            emitter.instruction(&format!("jne {label}"));                       // x86_64 conditional transfers already span the generated helper
        }
    }
}

/// Branches to `label` when the integer result register is non-zero (coerced truthiness).
///
/// AArch64: inverse `cbz` over an unconditional `b`; x86_64: `test` + `jne`.
/// The two-instruction AArch64 sequence gives the destination `b` its +/-128 MiB range instead
/// of `cbnz`'s +/-1 MiB range, which large generated PDO/class functions can exceed.
/// The integer result represents a coerced PHP truthiness value used in conditional contexts.
pub fn emit_branch_if_int_result_nonzero(emitter: &mut Emitter, label: &str) {
    match emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => {
            emitter.instruction(&format!("cbz {}, 1f", int_result_reg(emitter))); // skip the long branch when the coerced truthiness result is zero
            emitter.instruction(&format!("b {}", label));                       // branch with the wider unconditional range when the result is nonzero
            emitter.label("1");
        }
        crate::codegen_support::platform::Arch::X86_64 => {
            emitter.instruction(&format!(                                       // test whether the integer result is nonzero
                "test {}, {}",
                int_result_reg(emitter),
                int_result_reg(emitter)
            ));
            emitter.instruction(&format!("jne {}", label));                     // branch when the coerced integer truthiness result is non-zero
        }
    }
}

/// Branches to the target when the previous compare was equal, using the wider unconditional
/// AArch64 branch range instead of the ±1 MiB conditional-branch range.
pub fn emit_branch_if_equal_wide(emitter: &mut Emitter, label: &str) {
    match emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => {
            emitter.instruction("b.ne 1f");                                     // skip the transfer when the previous compare was unequal
            emitter.instruction(&format!("b {label}"));                         // take the equal edge with the wider branch range
            emitter.label("1");                                                // resume after the conditional transfer
        }
        crate::codegen_support::platform::Arch::X86_64 => {
            emitter.instruction(&format!("je {label}"));                        // x86_64 conditional branches already cover the generated function size
        }
    }
}

/// Unconditionally jumps to `label` for control flow transfer.
///
/// AArch64 uses `b label`. x86_64 uses `jmp label`.
pub fn emit_jump(emitter: &mut Emitter, label: &str) {
    match emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => {
            emitter.instruction(&format!("b {}", label));                       // jump unconditionally to the target label
        }
        crate::codegen_support::platform::Arch::X86_64 => {
            emitter.instruction(&format!("jmp {}", label));                     // jump unconditionally to the target label
        }
    }
}

/// Promotes the integer result register value to the floating-point result register.
///
/// AArch64: `scvtf` (signed convert to floating). x86_64: `cvtsi2sd` (signed integer to scalar double).
/// Used when a PHP int must be coerced to a float in mixed arithmetic contexts.
pub fn emit_int_result_to_float_result(emitter: &mut Emitter) {
    match emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => {
            let inst = format!(
                "scvtf {}, {}",
                float_result_reg(emitter),
                int_result_reg(emitter)
            );
            emitter.instruction(&inst);                                         // promote the integer result into the floating-point result register
        }
        crate::codegen_support::platform::Arch::X86_64 => {
            let inst = format!(
                "cvtsi2sd {}, {}",
                float_result_reg(emitter),
                int_result_reg(emitter)
            );
            emitter.instruction(&inst);                                         // promote the integer result into the floating-point result register
        }
    }
}

/// Converts the double in the float result register to a PHP `int` in `int_reg`.
///
/// This is the single shared PHP `float`→`int` conversion. Every `(int)` cast, `intval()`,
/// float array key, Mixed unboxing, and numeric-argument coercion must go through it so the
/// supported targets can never diverge again.
///
/// Raw hardware truncation is *not* PHP-equivalent and is not even consistent across the
/// supported matrix: AArch64 `fcvtzs` saturates (NaN → 0, out of range → `INT64_MIN`/`INT64_MAX`)
/// while x86_64 `cvttsd2si` returns `INT64_MIN` for every invalid input. Reference PHP 8.4
/// (`zend_dval_to_lval`) maps NaN and ±INF to `0` and reduces any other out-of-range finite
/// double modulo 2^64. `__rt_php_float_to_int` implements exactly that with integer instructions
/// on both targets.
///
/// The helper returns its value in the symbol scratch register (`x9` / `r11`) and preserves
/// every other register — including the int result register and the floating-point file — so
/// call sites that still hold live values can request any destination register.
pub fn emit_php_float_to_int(emitter: &mut Emitter, int_reg: &str) {
    emit_call_label(emitter, "__rt_php_float_to_int");
    let helper_result_reg = match emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r11",
    };
    if int_reg != helper_result_reg {
        emitter.instruction(&format!("mov {}, {}", int_reg, helper_result_reg)); // move the PHP integer conversion result into the requested register
    }
}

/// Converts the float result register to a PHP `int` in the integer result register.
///
/// Thin wrapper over [`emit_php_float_to_int`] for the common "result register to result
/// register" coercion; see that function for the PHP semantics and the register contract.
pub fn emit_float_result_to_int_result(emitter: &mut Emitter) {
    emit_php_float_to_int(emitter, int_result_reg(emitter));
}

/// Loads a 64-bit immediate integer `value` into `reg`.
///
/// AArch64 `x` registers: uses `mov` for values in [−65536, 65535]; otherwise the shortest of a
/// single wide move, a single bitmask `mov`, or a `movz`/`movn` + `movk` chain (one step per
/// non-zero / non-0xffff halfword). Other AArch64 register names keep the plain `movz` + `movk`
/// sequence.
/// x86_64: a single `mov` instruction handles any immediate since x86_64 immediates are 32-bit
/// sign-extended to 64-bit.
pub fn emit_load_int_immediate(emitter: &mut Emitter, reg: &str, value: i64) {
    emitter.row_capture_enter();
    emit_load_int_immediate_uncaptured(emitter, reg, value);
    emitter.row_capture_value(reg, None, value);
}

/// Body of [`emit_load_int_immediate`] without the inventory row-capture bookkeeping.
fn emit_load_int_immediate_uncaptured(emitter: &mut Emitter, reg: &str, value: i64) {
    match emitter.target.arch {
        Arch::AArch64 => {
            if (0..=65535).contains(&value) {
                emitter.instruction(&format!("mov {}, #{}", reg, value));       // load a small non-negative immediate directly into the target register
            } else if (-65536..0).contains(&value) {
                emitter.instruction(&format!("mov {}, #{}", reg, value));       // load a small negative immediate directly into the target register
            } else if reg.starts_with('x') && reg != "xzr" {
                emit_aarch64_wide_immediate(emitter, reg, value);
            } else {
                let uval = value as u64;
                emitter.instruction(&format!("movz {}, #0x{:x}", reg, uval & 0xFFFF)); // seed the low 16 bits of the wider immediate value
                if (uval >> 16) & 0xFFFF != 0 {
                    emitter.instruction(&format!(                               // patch bits 16-31 of the wider immediate value
                        "movk {}, #0x{:x}, lsl #16",
                        reg,
                        (uval >> 16) & 0xFFFF
                    ));
                }
                if (uval >> 32) & 0xFFFF != 0 {
                    emitter.instruction(&format!(                               // patch bits 32-47 of the wider immediate value
                        "movk {}, #0x{:x}, lsl #32",
                        reg,
                        (uval >> 32) & 0xFFFF
                    ));
                }
                if (uval >> 48) & 0xFFFF != 0 {
                    emitter.instruction(&format!(                               // patch bits 48-63 of the wider immediate value
                        "movk {}, #0x{:x}, lsl #48",
                        reg,
                        (uval >> 48) & 0xFFFF
                    ));
                }
            }
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {}, {}", reg, value));            // load the immediate directly into the native x86_64 register
        }
    }
}

/// Emits the shortest AArch64 sequence for a 64-bit `x` register immediate outside the small
/// `mov` range, as chosen by [`aarch64_int_load_plan`]: one wide move, one bitmask `mov`, or the
/// shorter `movz`/`movn` + `movk` chain.
fn emit_aarch64_wide_immediate(emitter: &mut Emitter, reg: &str, value: i64) {
    match aarch64_int_load_plan(value) {
        A64IntLoad::SmallMov(small) => {
            emitter.instruction(&format!("mov {}, #{}", reg, small));           // load a small immediate directly into the target register
        }
        A64IntLoad::Bitmask(bits) => {
            emitter.instruction(&format!("mov {}, #0x{:x}", reg, bits));        // load a bitmask immediate with a single logical-immediate move
        }
        A64IntLoad::Chain(steps) => {
            for step in steps {
                let text = if step.shift == 0 {
                    format!("{} {}, #0x{:x}", step.mnemonic, reg, step.operand)
                } else {
                    format!("{} {}, #0x{:x}, lsl #{}", step.mnemonic, reg, step.operand, step.shift)
                };
                emitter.instruction(&text);                                     // materialize one 16-bit chunk of the wide immediate
            }
        }
    }
}

/// Writes a result value of the given PHP type to stdout.
///
/// Dispatches to the appropriate runtime helper:
/// - `Str` → `emit_write_current_string_stdout` directly
/// - `Bool`/`Int` → `__rt_itoa` then `emit_write_current_string_stdout`
/// - `Float` → `__rt_ftoa` then `emit_write_current_string_stdout`
/// - `Pointer`/`Buffer`/`Packed` → `__rt_ptoa` then `emit_write_current_string_stdout`
/// - `Resource` → `__rt_resource_write_stdout`
/// - `Mixed` → `__rt_mixed_write_stdout`
/// - `Iterable` → `__rt_iterable_write_stdout`
/// - Other types (void, array, callable, object) → no-op
pub fn emit_write_stdout(emitter: &mut Emitter, ty: &PhpType) {
    match ty {
        PhpType::Str => {
            emit_write_current_string_stdout(emitter);
        }
        PhpType::Bool | PhpType::False | PhpType::Int | PhpType::Narrow(_) => {
            emit_call_label(emitter, "__rt_itoa");
            emit_write_current_string_stdout(emitter);
        }
        PhpType::TaggedScalar => {
            emit_call_label(emitter, "__rt_itoa"); // convert the tagged scalar payload; callers suppress the null case first
            emit_write_current_string_stdout(emitter);
        }
        PhpType::Resource(_) => {
            emit_call_label(emitter, "__rt_resource_write_stdout");
        }
        PhpType::Float => {
            emit_call_label(emitter, "__rt_ftoa");
            emit_write_current_string_stdout(emitter);
        }
        PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_) => {
            emit_call_label(emitter, "__rt_ptoa");
            emit_write_current_string_stdout(emitter);
        }
        PhpType::Mixed | PhpType::DeclaredCallable | PhpType::Union(_) => {
            emit_call_label(emitter, "__rt_mixed_write_stdout");
        }
        PhpType::Iterable => {
            emit_call_label(emitter, "__rt_iterable_write_stdout"); // dispatch echo iterable through the heap-kind-aware writer instead of the mixed-cell writer
        }
        PhpType::Void
        | PhpType::Never
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Callable
        | PhpType::Object(_) => {}
    }
}

/// Writes the current string result registers to stdout through `__rt_stdout_write`.
///
/// Moves the string pointer/length out of the platform string result registers and
/// into the `__rt_stdout_write` calling convention (byte pointer in `x0`/`rdi`,
/// length in `x1`/`rsi`), then calls the runtime indirection. That routine performs
/// the actual `write(1, ptr, len)` syscall (or, in `--web` builds with capture
/// enabled, hands the bytes to `elephc_web_write`).
///
/// AArch64: string result regs are `(x1, x2)` → set `x0=x1`, `x1=x2`.
/// x86_64: string result regs are `(rax, rdx)` → set `rdi=rax`, `rsi=rdx`.
fn emit_write_current_string_stdout(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            let (ptr_reg, len_reg) = string_result_regs(emitter);
            emitter.instruction(&format!("mov x0, {}", ptr_reg));               // stdout_write ptr arg = current string pointer (copy before x1 is overwritten with the length, since ptr lives in x1)
            emitter.instruction(&format!("mov x1, {}", len_reg));               // stdout_write len arg = current string length
            emit_call_label(emitter, "__rt_stdout_write"); // route the terminal write through the stdout-write indirection
        }
        Arch::X86_64 => {
            let (ptr_reg, len_reg) = string_result_regs(emitter);
            emitter.instruction(&format!("mov rsi, {}", len_reg));              // stdout_write len arg = current string length
            emitter.instruction(&format!("mov rdi, {}", ptr_reg));              // stdout_write ptr arg = current string pointer
            emit_call_label(emitter, "__rt_stdout_write"); // route the terminal write through the stdout-write indirection
        }
    }
}

/// Widens a C integer return of `bits` width in the integer result register to a PHP `int`.
///
/// Both supported ABIs leave the register bits above a narrow return value unspecified, so
/// the callee's leftovers are replaced by sign or zero extension before the value is stored.
/// A 64-bit return is already a PHP `int` and passes through.
pub fn emit_extend_int_result(emitter: &mut Emitter, bits: u8, signed: bool) {
    match (emitter.target.arch, bits, signed) {
        (_, 64, _) => {}
        (Arch::AArch64, 32, true) => {
            emitter.instruction("sxtw x0, w0");                                 // sign-extend the C int32 return into the 64-bit PHP int
        }
        (Arch::AArch64, 32, false) => {
            emitter.instruction("mov w0, w0");                                  // zero-extend the C uint32 return; writing w0 clears the upper half of x0
        }
        (Arch::AArch64, 16, true) => {
            emitter.instruction("sxth x0, w0");                                 // sign-extend the C int16 return into the 64-bit PHP int
        }
        (Arch::AArch64, 16, false) => {
            emitter.instruction("uxth w0, w0");                                 // zero-extend the C uint16 return; writing w0 clears the upper half of x0
        }
        (Arch::AArch64, 8, true) => {
            emitter.instruction("sxtb x0, w0");                                 // sign-extend the C int8 return into the 64-bit PHP int
        }
        (Arch::AArch64, 8, false) => {
            emitter.instruction("uxtb w0, w0");                                 // zero-extend the C uint8 or bool return; writing w0 clears the upper half of x0
        }
        (Arch::X86_64, 32, true) => {
            emitter.instruction("movsxd rax, eax");                             // sign-extend the C int32 return into the 64-bit PHP int
        }
        (Arch::X86_64, 32, false) => {
            emitter.instruction("mov eax, eax");                                // zero-extend the C uint32 return; writing eax clears the upper half of rax
        }
        (Arch::X86_64, 16, true) => {
            emitter.instruction("movsx rax, ax");                               // sign-extend the C int16 return into the 64-bit PHP int
        }
        (Arch::X86_64, 16, false) => {
            emitter.instruction("movzx eax, ax");                               // zero-extend the C uint16 return; writing eax clears the upper half of rax
        }
        (Arch::X86_64, 8, true) => {
            emitter.instruction("movsx rax, al");                               // sign-extend the C int8 return into the 64-bit PHP int
        }
        (Arch::X86_64, 8, false) => {
            emitter.instruction("movzx eax, al");                               // zero-extend the C uint8 or bool return; writing eax clears the upper half of rax
        }
        (_, other, _) => unreachable!("unsupported extern integer width {other}"),
    }
}

/// Truncates a narrow C integer argument in the integer result register and extends it to 32 bits.
///
/// Apple's arm64 ABI requires the caller to extend arguments narrower than 32 bits, and clang
/// relies on the same convention on every target, so a PHP `int` outside the C range is
/// reduced modulo 2^bits here and then sign- or zero-extended. Arguments of 32 bits or more
/// pass through: the callee reads only the bits it declared.
pub fn emit_normalize_narrow_int_arg(emitter: &mut Emitter, bits: u8, signed: bool) {
    match (emitter.target.arch, bits, signed) {
        (_, 32 | 64, _) => {}
        (Arch::AArch64, 16, true) => {
            emitter.instruction("sxth w0, w0");                                 // truncate the argument to int16 and sign-extend it to 32 bits for the callee
        }
        (Arch::AArch64, 16, false) => {
            emitter.instruction("uxth w0, w0");                                 // truncate the argument to uint16 and zero-extend it to 32 bits for the callee
        }
        (Arch::AArch64, 8, true) => {
            emitter.instruction("sxtb w0, w0");                                 // truncate the argument to int8 and sign-extend it to 32 bits for the callee
        }
        (Arch::AArch64, 8, false) => {
            emitter.instruction("uxtb w0, w0");                                 // truncate the argument to uint8 and zero-extend it to 32 bits for the callee
        }
        (Arch::X86_64, 16, true) => {
            emitter.instruction("movsx eax, ax");                               // truncate the argument to int16 and sign-extend it to 32 bits for the callee
        }
        (Arch::X86_64, 16, false) => {
            emitter.instruction("movzx eax, ax");                               // truncate the argument to uint16 and zero-extend it to 32 bits for the callee
        }
        (Arch::X86_64, 8, true) => {
            emitter.instruction("movsx eax, al");                               // truncate the argument to int8 and sign-extend it to 32 bits for the callee
        }
        (Arch::X86_64, 8, false) => {
            emitter.instruction("movzx eax, al");                               // truncate the argument to uint8 and zero-extend it to 32 bits for the callee
        }
        (_, other, _) => unreachable!("unsupported extern integer width {other}"),
    }
}

/// Widens the IEEE 754 single in the low half of the float result register to the PHP double.
///
/// A C `float` return arrives in `s0` / the low 32 bits of `xmm0` with the upper bits unspecified;
/// the conversion reads only the single.
pub fn emit_float_result_single_to_double(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("fcvt d0, s0");                                 // widen the C float in s0 to the PHP double in d0
        }
        Arch::X86_64 => {
            emitter.instruction("cvtss2sd xmm0, xmm0");                         // widen the C float in the low half of xmm0 to the PHP double
        }
    }
}

/// Rounds the PHP double in the float result register to an IEEE 754 single in its low half.
///
/// A C `float` argument or store reads only the low 32 bits afterwards; rounding is IEEE
/// round-to-nearest and values outside the single range become infinity, as in C.
pub fn emit_float_result_double_to_single(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("fcvt s0, d0");                                 // round the PHP double in d0 to the C float in s0
        }
        Arch::X86_64 => {
            emitter.instruction("cvtsd2ss xmm0, xmm0");                         // round the PHP double to the C float in the low half of xmm0
        }
    }
}
