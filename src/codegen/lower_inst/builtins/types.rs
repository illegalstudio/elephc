//! Purpose:
//! Lowers PHP type/reflection builtins for the EIR backend.
//! Handles local retyping, class-name lookup against static metadata, and runtime object class ids.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::lower_language_construct_call()`.
//!
//! Key details:
//! - Dynamic object lookups use the same dense `_class_name_*` runtime tables
//!   emitted for codegen, preserving concrete subclasses.

use crate::codegen::abi;
use crate::codegen::{emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed};
use crate::codegen::platform::Arch;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Immediate, Instruction, LocalSlotId, Op, ValueDef, ValueId};
use crate::names::php_symbol_key;
use crate::types::{ClassInfo, PhpType};

use super::super::super::context::FunctionContext;
use super::{expect_operand, load_value_to_first_int_arg, store_if_result};

mod class_string_relation;

/// Lowers `intval($value, $base)`, PHP's two-argument integer conversion.
///
/// Reference PHP honors `$base` only when `$value` is a string, so the subject's checker type
/// picks the path: a known string goes straight to `__rt_str_to_int_base`, a boxed `Mixed`
/// goes to `__rt_mixed_intval_base` (which repeats that test at run time against the cell's
/// tag), and every other scalar keeps the ordinary integer cast with the base discarded —
/// `intval(42.9, 8) === 42`, not `34`.
pub(crate) fn lower_intval_base(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "intval", 2)?;
    let value = expect_operand(inst, 0)?;
    let base = expect_operand(inst, 1)?;
    match ctx.value_php_type(value)?.codegen_repr() {
        PhpType::Str => lower_intval_base_from_string(ctx, value, base)?,
        PhpType::Mixed => lower_intval_base_from_mixed(ctx, value, base)?,
        _ => super::strings::load_as_explicit_int(ctx, value, "intval")?,
    }
    store_if_result(ctx, inst)
}

/// Materializes a known-string `intval()` subject and parses it in the requested base.
///
/// The subject is staged first because materializing `$base` may itself need the result
/// register, and the string pair is restored only after the base has reached its own
/// argument register.
fn lower_intval_base_from_string(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    base: ValueId,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            super::strings::load_value_as_string_to_regs(ctx, value, "intval", "x1", "x2")?;
            ctx.emitter.instruction("stp x1, x2, [sp, #-16]!");                 // preserve the subject string while the base is materialized
            super::strings::load_as_int(ctx, base, "intval base")?;
            ctx.emitter.instruction("mov x3, x0");                              // pass the requested base as the parser's third argument
            ctx.emitter.instruction("ldp x1, x2, [sp], #16");                   // restore the subject into the parser's string argument pair
        }
        Arch::X86_64 => {
            super::strings::load_value_as_string_to_regs(ctx, value, "intval", "rax", "rdx")?;
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            super::strings::load_as_int(ctx, base, "intval base")?;
            ctx.emitter.instruction("mov r8, rax");                             // park the requested base while the subject is restored
            abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi");                  // restore the subject into the parser's SysV string arguments
            ctx.emitter.instruction("mov rdx, r8");                             // pass the requested base as the parser's third argument
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_str_to_int_base");
    Ok(())
}

/// Materializes a boxed `Mixed` `intval()` subject and defers the string test to run time.
///
/// The cell pointer stays in the canonical integer result register, which is exactly where
/// `__rt_mixed_intval_base` and the `__rt_mixed_cast_int` it falls back to expect it.
fn lower_intval_base_from_mixed(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    base: ValueId,
) -> Result<()> {
    let cell_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(value)?;
    abi::emit_push_reg(ctx.emitter, cell_reg);
    super::strings::load_as_int(ctx, base, "intval base")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x3, x0");                              // pass the requested base as the helper's second argument
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rcx, rax");                            // pass the requested base as the helper's second argument
        }
    }
    abi::emit_pop_reg(ctx.emitter, cell_reg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_intval_base");
    Ok(())
}

/// Lowers `settype($local, "type")` by mutating the resolved local slot and returning true.
pub(crate) fn lower_settype(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "settype", 2)?;
    let value = expect_operand(inst, 0)?;
    let type_name = expect_operand(inst, 1)?;
    let Some(target_ty) = settype_target_type(&const_string_operand(ctx, type_name)?) else {
        emit_bool_result(ctx, true);
        return store_if_result(ctx, inst);
    };
    let slot = super::super::local_slot_for_loaded_value(ctx, value)?;
    emit_settype_conversion(ctx, value, &target_ty)?;
    if ctx.local_stores_ref_cell_pointer(slot) {
        // The operand is a `load_ref_cell` view, so the slot holds the cell pointer rather than
        // the value. Storing the converted scalar into the slot would overwrite that pointer.
        // Publish through the cell instead; the property/parameter temporary is boxed Mixed.
        let payload = ctx.ref_cell_payload_type(slot)?.codegen_repr();
        if payload == PhpType::Mixed {
            if target_ty.codegen_repr() == PhpType::Str {
                // Integer, float, boolean and scalar-to-string conversions can leave the
                // bytes in `_concat_buf`, which a later string operation overwrites. A boxed
                // source conversion reports its ownership in the PHP return flag; persist a
                // borrowed result, transfer an owned one.
                let raw = ctx.raw_value_php_type(value)?.codegen_repr();
                if matches!(raw, PhpType::Mixed | PhpType::Union(_)) {
                    let owned = ctx.next_label("settype_string_owned");
                    let boxed = ctx.next_label("settype_string_boxed");
                    abi::emit_branch_if_php_return_owned(ctx.emitter, &owned);
                    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
                    abi::emit_jump(ctx.emitter, &boxed);
                    ctx.emitter.label(&owned);
                    emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Str);
                    ctx.emitter.label(&boxed);
                } else {
                    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
                }
            } else {
                emit_box_current_owned_value_as_mixed(ctx.emitter, &target_ty);
            }
            crate::codegen::lower_inst::local_stores::publish_current_ref_cell_value(
                ctx,
                slot,
                &PhpType::Mixed,
                crate::codegen::lower_inst::local_stores::RefCellStorePrevious::Retire,
            )?;
        } else if payload == target_ty.codegen_repr() {
            // The cell already has the requested representation, so the conversion is a no-op
            // for the caller's storage. Publish the converted value through the cell instead of
            // rejecting a typed reference parameter (`settype($intRef, "int")`).
            crate::codegen::lower_inst::local_stores::publish_current_ref_cell_value(
                ctx,
                slot,
                &payload,
                crate::codegen::lower_inst::local_stores::RefCellStorePrevious::Retire,
            )?;
        } else {
            return Err(CodegenIrError::unsupported(format!(
                "settype() cannot retype a native reference with {payload:?} payload"
            )));
        }
    } else {
        store_settype_local_result(ctx, slot, &target_ty)?;
    }
    emit_bool_result(ctx, true);
    store_if_result(ctx, inst)
}

/// Lowers the defensive `class_alias()` fallback that remains after AOT alias extraction.
pub(crate) fn lower_class_alias(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count_between(inst, "class_alias", 2, 3)?;
    emit_bool_result(ctx, false);
    store_if_result(ctx, inst)
}

/// Rejects `unset()` calls that were not converted into direct EIR unbind operations.
///
/// Reaching this lowering means `crate::ir_lower::expr` could not turn the target
/// into a slot clear, a hash/array removal, an `offsetUnset()` call, a `__unset()`
/// call or a dynamic-property removal, so the message lists the shapes that do lower
/// directly and then names the one shape users hit most.
///
/// Fixed untyped slots selected by reachable property `unset()` operations are widened to
/// boxed `Mixed` and lowered through `PropUnset`, so they do not reach this fallback. Packed
/// fields, borrowed or untyped reference-property slots, and dynamic shapes whose magic behavior depends on
/// runtime state remain deliberately unsupported.
///
/// A BY-REFERENCE INDEXED ARRAY is the shape named here. `unset()` removes a key without
/// renumbering, so a packed list has to become a hash — and a callee cannot retype the
/// caller's slot, which still reads `array<T>`. The associative form has no such problem
/// and lowers directly (issue #677), so the message names the difference rather than
/// leaving "array/hash elements" looking like a blanket promise.
///
/// Property array elements lower directly for a declared `array` property, an associative
/// property and a declared `array` static property (issue #750). The two property shapes that
/// are refused on purpose, a packed-list property and an untyped static array, are reported by
/// EIR lowering with a source span before this fallback is reached.
pub(super) fn lower_unset_builtin(
    _ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    Err(CodegenIrError::unsupported(format!(
        "unset target shape with {} lowered operands (supported: variables, \
         array/hash elements, elements of declared `array` or associative object \
         properties and of declared `array` static properties, ArrayAccess offsets, \
         __unset()-backed properties, declared fixed object properties, and dynamic \
         object properties). \
         Packed fields, borrowed or untyped reference-property slots, and runtime-dependent magic \
         property shapes are not supported. An element of a by-reference INDEXED array \
         (`function f(array &$a) {{ unset($a[1]); }}`) would leave a key hole, so the \
         local must become a hash, and the caller's slot still says `array<T>`; the \
         associative form (`unset($a[\"k\"])`) is supported",
        inst.operands.len()
    )))
}

/// Returns the concrete PHP type requested by a supported `settype()` type name.
fn settype_target_type(name: &str) -> Option<PhpType> {
    match php_symbol_key(name).as_str() {
        "int" | "integer" => Some(PhpType::Int),
        "float" | "double" => Some(PhpType::Float),
        "string" => Some(PhpType::Str),
        "bool" | "boolean" => Some(PhpType::Bool),
        _ => None,
    }
}

/// Emits conversion from the current operand type into the requested `settype()` target type.
fn emit_settype_conversion(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    target_ty: &PhpType,
) -> Result<()> {
    match target_ty.codegen_repr() {
        PhpType::Int => emit_settype_int_conversion(ctx, value),
        PhpType::Float => emit_settype_float_conversion(ctx, value),
        PhpType::Str => emit_settype_string_conversion(ctx, value),
        PhpType::Bool => emit_settype_bool_conversion(ctx, value),
        other => Err(CodegenIrError::unsupported(format!(
            "settype target PHP type {:?}",
            other
        ))),
    }
}

/// Emits PHP integer conversion for a `settype(..., "int"|"integer")` mutation.
fn emit_settype_int_conversion(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let raw_ty = ctx.raw_value_php_type(value)?;
    if matches!(raw_ty, PhpType::Resource(_)) {
        ctx.load_value_to_result(value)?;
        emit_resource_display_id_to_int(ctx);
        return Ok(());
    }
    match raw_ty.codegen_repr() {
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_result(value)?;
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
            super::strings::emit_explicit_float_result_to_int(ctx);
        }
        PhpType::Str => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_str_to_int");
        }
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            super::super::predicates::emit_array_truthiness(ctx, value)?;
        }
        _ => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
    }
    Ok(())
}

/// Emits PHP float conversion for a `settype(..., "float"|"double")` mutation.
fn emit_settype_float_conversion(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let raw_ty = ctx.raw_value_php_type(value)?;
    if matches!(raw_ty, PhpType::Resource(_)) {
        ctx.load_value_to_result(value)?;
        emit_resource_display_id_to_int(ctx);
        abi::emit_int_result_to_float_result(ctx.emitter);
        return Ok(());
    }
    match raw_ty.codegen_repr() {
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
        }
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_result(value)?;
            abi::emit_int_result_to_float_result(ctx.emitter);
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            abi::emit_int_result_to_float_result(ctx.emitter);
        }
        PhpType::Str => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_str_to_number");
        }
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            super::super::predicates::emit_array_truthiness(ctx, value)?;
            abi::emit_int_result_to_float_result(ctx.emitter);
        }
        _ => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            abi::emit_int_result_to_float_result(ctx.emitter);
        }
    }
    Ok(())
}

/// Emits PHP string conversion for a `settype(..., "string")` mutation.
fn emit_settype_string_conversion(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let raw_ty = ctx.raw_value_php_type(value)?;
    if matches!(raw_ty, PhpType::Resource(_)) {
        ctx.load_value_to_result(value)?;
        abi::emit_call_label(ctx.emitter, "__rt_resource_to_string");
        return Ok(());
    }
    match raw_ty.codegen_repr() {
        PhpType::Str => {
            ctx.load_value_to_result(value)?;
        }
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
            crate::codegen::lower_inst::predicates::emit_nan_string_coercion_probe(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_ftoa");
        }
        PhpType::Int => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_itoa");
        }
        PhpType::Bool => {
            ctx.load_value_to_result(value)?;
            emit_loaded_bool_to_string(ctx);
        }
        PhpType::Void | PhpType::Never => {
            emit_string_result(ctx, b"");
        }
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            emit_string_result(ctx, b"Array");
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "settype string conversion from PHP type {:?}",
                other
            )))
        }
    }
    Ok(())
}

/// Emits PHP boolean conversion for a `settype(..., "bool"|"boolean")` mutation.
fn emit_settype_bool_conversion(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let raw_ty = ctx.raw_value_php_type(value)?;
    if matches!(raw_ty, PhpType::Resource(_)) {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        return Ok(());
    }
    match raw_ty.codegen_repr() {
        PhpType::Bool | PhpType::Int => {
            ctx.load_value_to_result(value)?;
            emit_int_result_nonzero_bool(ctx);
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
            emit_float_result_nonzero_bool(ctx);
        }
        PhpType::Str => {
            super::super::predicates::emit_string_truthiness(ctx, value)?;
        }
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            super::super::predicates::emit_array_truthiness(ctx, value)?;
        }
        _ => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
    }
    Ok(())
}

/// Stores the converted `settype()` payload into the local slot's storage representation.
fn store_settype_local_result(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    target_ty: &PhpType,
) -> Result<()> {
    let storage_ty = ctx.local_php_type(slot)?.codegen_repr();
    let target_ty = target_ty.codegen_repr();
    if storage_ty == PhpType::Mixed && target_ty != PhpType::Mixed {
        emit_box_current_value_as_mixed(ctx.emitter, &target_ty);
        let offset = ctx.local_offset(slot)?;
        abi::emit_store(ctx.emitter, &PhpType::Mixed, offset);
        return Ok(());
    }
    let offset = ctx.local_offset(slot)?;
    abi::emit_store(ctx.emitter, &target_ty, offset);
    Ok(())
}

/// Converts the loaded boolean payload into PHP string result registers.
fn emit_loaded_bool_to_string(ctx: &mut FunctionContext<'_>) {
    let false_label = ctx.next_label("settype_bool_string_false");
    let done_label = ctx.next_label("settype_bool_string_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {}", false_label));       // false stringifies to an empty string
            abi::emit_call_label(ctx.emitter, "__rt_itoa");
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the empty-string fallback after true conversion
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // test whether the boolean payload is false
            ctx.emitter.instruction(&format!("je {}", false_label));            // false stringifies to an empty string
            abi::emit_call_label(ctx.emitter, "__rt_itoa");
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the empty-string fallback after true conversion
        }
    }
    ctx.emitter.label(&false_label);
    emit_string_result(ctx, b"");
    ctx.emitter.label(&done_label);
}

/// Converts the loaded integer result register into a canonical bool.
fn emit_int_result_nonzero_bool(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // compare the scalar payload against zero for PHP truthiness
            ctx.emitter.instruction("cset x0, ne");                             // normalize non-zero payloads to true
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // compare the scalar payload against zero for PHP truthiness
            ctx.emitter.instruction("setne al");                                // normalize non-zero payloads to true
            ctx.emitter.instruction("movzx rax, al");                           // widen the normalized boolean byte
        }
    }
}

/// Converts the loaded float result register into a canonical bool.
///
/// This is `settype($x, "bool")`'s own copy of float truthiness; it must agree with
/// `predicates::emit_float_result_nonzero_bool` on every value, NAN included — PHP settypes a
/// NAN to `true`. See that function for why the x86_64 arm needs a parity fixup and the
/// AArch64 arm does not.
fn emit_float_result_nonzero_bool(ctx: &mut FunctionContext<'_>) {
    super::super::predicates::emit_nan_bool_coercion_probe(ctx);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fmov d1, #0.0");                           // materialize 0.0 for PHP float truthiness
            ctx.emitter.instruction("fcmp d0, d1");                             // compare the float payload against zero
            ctx.emitter.instruction("cset x0, ne");                             // normalize non-zero floats to true
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("xorpd xmm1, xmm1");                        // materialize 0.0 for PHP float truthiness
            ctx.emitter.instruction("ucomisd xmm0, xmm1");                      // compare the float payload against zero
            ctx.emitter.instruction("setne al");                                // normalize ordered non-zero floats to true
            ctx.emitter.instruction("setp r10b");                               // materialize whether the comparison was unordered (a NAN)
            ctx.emitter.instruction("or al, r10b");                             // PHP settypes a NAN to true, so merge the unordered case in
            ctx.emitter.instruction("movzx rax, al");                           // widen the normalized boolean byte
        }
    }
}

/// Converts the loaded resource payload into PHP's resource id.
///
/// Answers from the resource-id registry (`runtime::resource_ids`) rather than
/// from the payload itself; see the twin helper in `lower_inst::conversions` for
/// why `payload + 1` was not a numbering scheme.
fn emit_resource_display_id_to_int(ctx: &mut FunctionContext<'_>) {
    abi::emit_call_label(ctx.emitter, "__rt_resource_id_of");
}

/// Lowers `get_class()` and `get_parent_class()` through static or dynamic class metadata.
pub(crate) fn lower_class_name_lookup(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
) -> Result<()> {
    // `$value::class` lowers to get_class() with a hidden literal `true` second operand, so a
    // non-object reports `Cannot use "::class" on <type>` rather than get_class()'s message.
    super::ensure_arg_count_between(inst, name, 0, 2)?;
    if inst.operands.is_empty() {
        emit_no_arg_class_name_lookup(ctx, name);
        return store_if_result(ctx, inst);
    }
    let class_constant = name == "get_class" && inst.operands.len() == 2;

    let value = expect_operand(inst, 0)?;
    let value_ty = ctx.value_php_type(value)?;
    match &value_ty {
        // A statically typed slot can still hold an eval-declared subclass, which owns no
        // generated class id and would otherwise report its nearest emitted ancestor. Magician
        // answers from dynamic-owner metadata first and falls back to the same class-name table.
        PhpType::Object(_) if super::has_eval_context(ctx) => {
            return super::lower_eval_object_class_name(ctx, inst, value, name);
        }
        PhpType::Object(_) => {
            ctx.load_value_to_result(value)?;
            emit_dynamic_object_class_name(ctx, name);
        }
        PhpType::Callable => {
            // An invokable object converted to a callable is that object, not a Closure.
            let invokable = ctx.next_label("get_class_callable_invokable");
            let done = ctx.next_label("get_class_callable_done");
            let result_reg = abi::int_result_reg(ctx.emitter);
            ctx.load_value_to_reg(value, result_reg)?;
            emit_implicit_callable_class_lookup_errors(ctx, name, result_reg, class_constant);
            emit_branch_to_invokable_receiver(ctx, result_reg, &invokable);
            let result = if name == "get_class" {
                b"Closure".as_slice()
            } else {
                b"".as_slice()
            };
            emit_string_result(ctx, result);
            abi::emit_jump(ctx.emitter, &done);
            ctx.emitter.label(&invokable);
            abi::emit_reg_move(ctx.emitter, result_reg, match ctx.emitter.target.arch {
                Arch::AArch64 => "x1",
                Arch::X86_64 => "rdi",
            });
            emit_dynamic_object_class_name(ctx, name);
            ctx.emitter.label(&done);
        }
        PhpType::Mixed | PhpType::Union(_) if super::has_eval_context(ctx) => {
            // The eval bridge names an object (tag 6, which an eval-declared class or closure is)
            // and answers "" for anything else. Every other value takes the native lookup: it
            // names a callable descriptor's Closure or invokable class, and get_class() and
            // `::class` reject any other non-object (a declared callable keeps its string or
            // array) with PHP's TypeError. get_parent_class() accepts a class name, which may
            // name an eval-declared class, so only a callable descriptor leaves the bridge there.
            let eval_object = ctx.next_label("get_class_mixed_eval_object");
            let done = ctx.next_label("get_class_mixed_eval_done");
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("cmp x0, #6");                      // runtime tag 6 is an object, native or eval-declared
                    ctx.emitter.instruction(&format!("b.eq {eval_object}"));    // the eval bridge knows every object's class
                    if name != "get_class" {
                        ctx.emitter.instruction("cmp x0, #10");                 // runtime tag 10 is a callable descriptor
                        ctx.emitter.instruction(&format!("b.ne {eval_object}")); // a class name may name an eval-declared class
                    }
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("cmp rax, 6");                      // runtime tag 6 is an object, native or eval-declared
                    ctx.emitter.instruction(&format!("je {eval_object}"));      // the eval bridge knows every object's class
                    if name != "get_class" {
                        ctx.emitter.instruction("cmp rax, 10");                 // runtime tag 10 is a callable descriptor
                        ctx.emitter.instruction(&format!("jne {eval_object}")); // a class name may name an eval-declared class
                    }
                }
            }
            ctx.load_value_to_result(value)?;
            emit_mixed_object_class_name(ctx, name, class_constant);
            if inst.result_php_type.codegen_repr() == PhpType::Mixed {
                emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
            }
            store_if_result(ctx, inst)?;
            abi::emit_jump(ctx.emitter, &done);
            ctx.emitter.label(&eval_object);
            super::lower_eval_object_class_name(ctx, inst, value, name)?;
            ctx.emitter.label(&done);
            return Ok(());
        }
        PhpType::Mixed | PhpType::Union(_) => {
            ctx.load_value_to_result(value)?;
            emit_mixed_object_class_name(ctx, name, class_constant);
        }
        PhpType::Str if name == "get_parent_class" => {
            let class_name = const_string_operand(ctx, value)?;
            if let Some(parent) = parent_of_existing(ctx, &class_name) {
                emit_string_result(ctx, parent.as_bytes());
            } else {
                emit_class_lookup_type_error(ctx, name, "string");
            }
        }
        PhpType::Int
        | PhpType::Float
        | PhpType::Str
        | PhpType::Bool
        | PhpType::False
        | PhpType::Void
        | PhpType::Never
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Resource(_) => {
            emit_static_class_lookup_type_error(ctx, name, value, &value_ty)?;
        }
        _ => {
            ctx.load_value_to_result(value)?;
            emit_string_result(ctx, b"");
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `get_object_vars()` to a fresh public-property hash projection.
pub(crate) fn lower_get_object_vars(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "get_object_vars", 1)?;
    let value = expect_operand(inst, 0)?;
    let scope_class_id = lexical_object_vars_scope_class_id(ctx);
    emit_object_hash_projection(ctx, value, false, scope_class_id)?;
    store_if_result(ctx, inst)
}

/// Lowers an explicit object-to-array cast to a fresh all-property hash projection.
pub(crate) fn lower_object_array_cast(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    emit_object_hash_projection(ctx, value, true, -1)?;
    store_if_result(ctx, inst)
}

/// Materializes an object pointer and invokes the shared target-aware projection helper.
fn emit_object_hash_projection(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    cast_mode: bool,
    scope_class_id: i64,
) -> Result<()> {
    let source_ty = ctx.raw_value_php_type(value)?.codegen_repr();
    ctx.load_value_to_result(value)?;
    match source_ty {
        PhpType::Object(_) => {}
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    let object_label = ctx.next_label("object_hash_mixed_object");
                    ctx.emitter.instruction("cmp x0, #6");                      // require the boxed Mixed object tag
                    ctx.emitter
                        .instruction(&format!("b.eq {}", object_label));         // branch to the object payload extraction path
                    emit_dynamic_non_object_projection_fatal(ctx, cast_mode);
                    ctx.emitter.label(&object_label);
                    ctx.emitter.instruction("mov x0, x1");                      // move the unboxed object pointer into the helper input
                }
                Arch::X86_64 => {
                    let object_label = ctx.next_label("object_hash_mixed_object_x");
                    ctx.emitter.instruction("cmp rax, 6");                      // require the boxed Mixed object tag
                    ctx.emitter
                        .instruction(&format!("je {}", object_label));           // branch to the object payload extraction path
                    emit_dynamic_non_object_projection_fatal(ctx, cast_mode);
                    ctx.emitter.label(&object_label);
                    ctx.emitter.instruction("mov rax, rdi");                    // move the unboxed object pointer into the helper input
                }
            }
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "object property projection from PHP type {:?}",
                other
            )))
        }
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x1", i64::from(cast_mode));
            abi::emit_load_int_immediate(ctx.emitter, "x2", scope_class_id);
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdx", i64::from(cast_mode));
            abi::emit_load_int_immediate(ctx.emitter, "rcx", scope_class_id);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_object_to_hash");
    Ok(())
}

/// Projects every object property with PHP visibility-mangled keys and boxes the fresh hash.
pub(crate) fn emit_mangled_object_vars(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    emit_object_hash_projection(ctx, value, true, -1)?;
    Ok(())
}

/// Resolves the EIR function's lexical class id, using `-1` for global scopes.
fn lexical_object_vars_scope_class_id(ctx: &FunctionContext<'_>) -> i64 {
    let Some(class_name) = ctx.lexical_class() else {
        return -1;
    };
    ctx.module
        .class_infos
        .get(class_name)
        .map_or(-1, |class| class.class_id as i64)
}

/// Emits an explicit fatal instead of silently projecting a runtime non-object as empty.
fn emit_dynamic_non_object_projection_fatal(ctx: &mut FunctionContext<'_>, cast_mode: bool) {
    let message = if cast_mode {
        b"Fatal error: elephc cannot cast this runtime-typed non-object value to array\n".as_slice()
    } else {
        b"Fatal error: get_object_vars(): Argument #1 ($object) must be of type object\n".as_slice()
    };
    let (label, len) = ctx.data.add_string(message);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #2");                              // select stderr for the dynamic projection fatal diagnostic
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);       // pass the exact dynamic projection diagnostic byte length
            ctx.emitter.syscall(4);
            abi::emit_exit(ctx.emitter, 1);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov edi, 2");                              // select stderr for the dynamic projection fatal diagnostic
            abi::emit_symbol_address(ctx.emitter, "rsi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", len as i64);      // pass the exact dynamic projection diagnostic byte length
            ctx.emitter.instruction("mov eax, 1");                              // select the Linux write syscall for the diagnostic
            ctx.emitter.instruction("syscall");                                 // write the dynamic projection diagnostic before exiting
            abi::emit_exit(ctx.emitter, 1);
        }
    }
}

/// Lowers `is_a()` and `is_subclass_of()` for object operands and literal targets.
pub(crate) fn lower_is_a_relation(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
) -> Result<()> {
    super::ensure_arg_count_between(inst, name, 2, 3)?;
    for value in &inst.operands {
        ctx.load_value_to_result(*value)?;
    }

    let object = expect_operand(inst, 0)?;
    let target = expect_operand(inst, 1)?;
    let exclude_self = name == "is_subclass_of";
    if matches!(ctx.value_php_type(object)?, PhpType::Str) {
        match optional_const_string_operand(ctx, target)? {
            // `Closure` has no class-info entry for the static walk, so even a literal name
            // takes the runtime comparison (`is_a('Closure', 'Closure', true)`).
            Some(target_class) if optional_const_string_operand(ctx, object)?.is_none()
                || super::super::objects::is_closure_class_name(&target_class) =>
            {
                return class_string_relation::lower(ctx, inst, object, &target_class, exclude_self);
            }
            _ => {}
        }
    }
    // A target known only at runtime (`is_a($name, $name, true)`) cannot be folded: the static
    // walk below needs a literal target and answered `false` for every such call.
    if matches!(ctx.value_php_type(target)?, PhpType::Str)
        && optional_const_string_operand(ctx, target)?.is_none()
    {
        if matches!(
            ctx.value_php_type(object)?,
            PhpType::Str | PhpType::Object(_) | PhpType::Callable | PhpType::Mixed | PhpType::Union(_)
        ) {
            return class_string_relation::lower_runtime_target(ctx, inst, object, target, exclude_self);
        }
    }
    // A boxed subject with a literal target can hold an object, a closure or a class NAME, so it
    // takes the runtime-target path, which dispatches on the runtime tag; the literal target
    // prunes its ancestor table to the related class-likes. The object-only paths below
    // answered `false` for a name (`is_a($mixed, 'Foo', true)`) and for is_subclass_of().
    let object_ty = ctx.value_php_type(object)?;
    if matches!(object_ty, PhpType::Mixed | PhpType::Union(_))
        && matches!(object_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        && matches!(ctx.value_php_type(target)?, PhpType::Str)
        && optional_const_string_operand(ctx, target)?.is_some()
    {
        return class_string_relation::lower_runtime_target(ctx, inst, object, target, exclude_self);
    }
    // `Closure` has no class-info entry, so the walks below answered `false` for every closure.
    // It is final and implements nothing: is_a() matches exactly a Closure object (a native
    // closure, or an eval closure through the eval bridge), and is_subclass_of() never matches.
    if matches!(object_ty, PhpType::Callable | PhpType::Mixed | PhpType::Union(_)) {
        if let Some(target_class) = optional_const_string_operand(ctx, target)? {
            if super::super::objects::is_closure_class_name(&target_class) {
                if exclude_self {
                    emit_bool_result(ctx, false);
                    return store_if_result(ctx, inst);
                }
                return super::super::objects::lower_closure_class_check(ctx, inst, object);
            }
        }
    }
    if matches!(ctx.value_php_type(object)?, PhpType::Mixed | PhpType::Union(_)) {
        if let Some(target_class) = optional_const_string_operand(ctx, target)? {
            if ctx.module.required_runtime_features.eval_bridge {
                return super::lower_eval_object_is_a(ctx, inst, object, &target_class, exclude_self);
            }
            if !exclude_self {
                return super::super::objects::lower_mixed_is_a_literal_target(
                    ctx, inst, object, &target_class,
                );
            }
        }
    }
    // `$allow_string` decides whether a string first operand names a class, and the two builtins
    // disagree on its default: `is_subclass_of` takes names unless told otherwise, `is_a` only
    // when told to. Measured, `is_a("Derived", "Base")` is false and `is_a("Derived", "Base",
    // true)` is true.
    let literal_flag = match inst.operands.get(2) {
        Some(flag) => const_bool_operand(ctx, *flag)?,
        None => Some(exclude_self),
    };
    let subject_is_object = matches!(ctx.value_php_type(object)?, PhpType::Object(_));
    if let Some(allow_string_subject) = literal_flag {
        let result =
            static_relation_holds(ctx, object, target, exclude_self, allow_string_subject)?;
        emit_bool_result(ctx, result);
        return store_if_result(ctx, inst);
    }
    if subject_is_object {
        // The flag only governs a STRING subject; an object never consults it, so its runtime
        // value cannot change this answer.
        let result = static_relation_holds(ctx, object, target, exclude_self, false)?;
        emit_bool_result(ctx, result);
        return store_if_result(ctx, inst);
    }
    // A literal name with a RUNTIME flag. Substituting the builtin's default here answered `y`
    // for `is_subclass_of("Derived", "Base", $false)`, where PHP answers `n` — a wrong answer
    // this lowering did not produce before it learned to read names at all. The result is simply
    // `$allow_string && relation`, so when the relation holds the flag IS the answer.
    let holds = static_relation_holds(ctx, object, target, exclude_self, true)?;
    if !holds {
        emit_bool_result(ctx, false);
        return store_if_result(ctx, inst);
    }
    let flag = expect_operand(inst, 2)?;
    if matches!(ctx.value_php_type(flag)?, PhpType::Bool) {
        ctx.load_value_to_result(flag)?;
        return store_if_result(ctx, inst);
    }
    // The declared signature is `bool $allow_string`, but coercive mode admits any scalar and the
    // argument lowering does not cast it, so an `int`, `string` or `float` flag reaches here.
    // Answering `false` made `$flag = 1; is_subclass_of("Derived", "Base", $flag)` report `n`
    // where PHP reports `y`. The relation already holds at this point, so the answer is exactly
    // the flag's PHP truthiness.
    super::super::predicates::emit_value_truthiness(ctx, flag, name)?;
    store_if_result(ctx, inst)
}

/// Lowers `get_declared_classes/interfaces/traits()` using the shared declaration registry.
pub(crate) fn lower_get_declared_names(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
) -> Result<()> {
    super::ensure_arg_count(inst, name, 0)?;
    let names = declared_names(ctx, name)?;
    emit_string_array(ctx, &names)?;
    store_if_result(ctx, inst)
}

/// Lowers `get_loaded_extensions($zend_extensions)` as a string array.
///
/// The optional flag selects between the regular extension list (default / `false`) and the Zend
/// extension list (`true`). BOTH lists are known at compile time, so a literal flag bakes exactly
/// one of them into the emitted array; a dynamic flag emits both behind a runtime branch (see
/// [`lower_dynamic_get_loaded_extensions`]) rather than failing the compile.
///
/// The regular (non-Zend) list is the always-present core set followed by the canonical names of
/// the bridges actually linked into this compilation (`crate::codegen::linked_extensions()`, e.g.
/// `PDO`/`hash`), de-duplicated case-insensitively. The Zend list is unaffected: bridges are
/// ordinary (non-Zend) extensions.
pub(crate) fn lower_get_loaded_extensions(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count_between(inst, "get_loaded_extensions", 0, 1)?;
    let flag = inst.operands.first().copied();
    let constant_flag = match flag {
        Some(value) => const_bool_operand(ctx, value)?,
        None => Some(false),
    };
    match (constant_flag, flag) {
        (Some(zend_extensions), _) => {
            emit_string_array(ctx, &loaded_extension_names(zend_extensions))?
        }
        (None, Some(value)) => lower_dynamic_get_loaded_extensions(ctx, value)?,
        (None, None) => unreachable!("a missing flag always folds to false"),
    }
    store_if_result(ctx, inst)
}

/// Returns the extension-name list `get_loaded_extensions($zend_extensions)` reports.
///
/// Single source of truth for the const-folded and the runtime-selected forms, so they can never
/// report different sets.
fn loaded_extension_names(zend_extensions: bool) -> Vec<String> {
    if zend_extensions {
        return super::ZEND_LOADED_EXTENSIONS
            .iter()
            .map(|name| (*name).to_string())
            .collect();
    }
    let mut names: Vec<String> = super::CORE_LOADED_EXTENSIONS
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    for extension in crate::codegen::linked_extensions() {
        if !names.iter().any(|name| name.eq_ignore_ascii_case(&extension)) {
            names.push(extension);
        }
    }
    names
}

/// Lowers `get_loaded_extensions($flag)` for a flag that is only known at runtime.
///
/// Both candidate lists are compile-time constants, so the emitted code just picks between two
/// fully baked arrays with a PHP-truthiness test on the flag. Each branch runs the same
/// [`emit_string_array`] sequence and leaves an `Array<Str>` pointer in the integer result
/// register, so the two arms agree in shape as well as in type — nothing observes a different
/// representation depending on which branch ran.
fn lower_dynamic_get_loaded_extensions(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
) -> Result<()> {
    let flag_type = ctx.value_php_type(value)?.codegen_repr();
    if !matches!(flag_type, PhpType::Bool | PhpType::False | PhpType::Int) {
        return Err(CodegenIrError::unsupported(format!(
            "get_loaded_extensions with a {:?} flag argument",
            flag_type
        )));
    }
    ctx.load_value_to_result(value)?;
    let zend_label = ctx.next_label("get_loaded_extensions_zend");
    let done_label = ctx.next_label("get_loaded_extensions_done");
    let flag_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #0", flag_reg));          // did the caller ask for the Zend extension list?
            ctx.emitter.instruction(&format!("b.ne {}", zend_label));           // a truthy flag selects the Zend list
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("test {}, {}", flag_reg, flag_reg));      // did the caller ask for the Zend extension list?
            ctx.emitter.instruction(&format!("jne {}", zend_label));            // a truthy flag selects the Zend list
        }
    }
    emit_string_array(ctx, &loaded_extension_names(false))?;
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&zend_label);
    emit_string_array(ctx, &loaded_extension_names(true))?;

    ctx.emitter.label(&done_label);
    Ok(())
}

/// Reads a literal boolean operand produced by a constant instruction, or `None` when non-literal.
///
/// Accepts `ConstBool`, integer, float, null, and string const instructions using PHP truthiness so
/// any literal the frontend folds into the flag operand resolves at compile time.
fn const_bool_operand(ctx: &FunctionContext<'_>, value: ValueId) -> Result<Option<bool>> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    match (inst_ref.op, inst_ref.immediate.as_ref()) {
        (Op::ConstBool, Some(Immediate::Bool(value))) => Ok(Some(*value)),
        (Op::ConstI64, Some(Immediate::I64(value))) => Ok(Some(*value != 0)),
        (Op::ConstF64, Some(Immediate::F64(value))) => Ok(Some(*value != 0.0)),
        (Op::ConstNull, _) => Ok(Some(false)),
        (Op::ConstStr, Some(Immediate::Data(data))) => {
            let value = ctx
                .module
                .data
                .strings
                .get(data.as_raw() as usize)
                .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))?;
            Ok(Some(!value.is_empty() && value != "0"))
        }
        _ => Ok(None),
    }
}

/// Lowers `is_resource(value)` for static resources and boxed Mixed resource cells.
pub(crate) fn lower_is_resource(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "is_resource", 1)?;
    let value = expect_operand(inst, 0)?;
    emit_resource_is_open(ctx, value)?;
    store_if_result(ctx, inst)
}

/// Lowers `get_resource_type(resource)` from the live registry kind.
pub(crate) fn lower_get_resource_type(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "get_resource_type", 1)?;
    let value = expect_operand(inst, 0)?;
    // A proc_open() process is a minted id with Mixed high word 15, not a registry
    // handle, so the registry-kind path below would report it as a stream. PHP names it
    // `process` while open and `Unknown` once the closed sentinel replaced the id.
    let process_label = ctx.next_label("resource_type_process");
    let not_process_label = ctx.next_label("resource_type_not_process");
    let unknown_label = ctx.next_label("resource_type_unknown");
    if matches!(ctx.raw_value_php_type(value)?, PhpType::Mixed | PhpType::Union(_)) {
        use crate::codegen_support::runtime::PROCESS_RESOURCE_KIND;
        ctx.load_value_to_result(value)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("cmp x0, #9");                          // is the boxed value a resource?
                ctx.emitter.instruction(&format!("b.ne {not_process_label}"));  // non-resources keep the registry path
                ctx.emitter.instruction(&format!("cmp x2, #{PROCESS_RESOURCE_KIND}")); // proc_open() resources carry the process kind
                ctx.emitter.instruction(&format!("b.ne {not_process_label}"));  // every other kind stays on the registry path
                ctx.emitter.instruction(&format!("tbnz x1, #63, {unknown_label}")); // a closed process renders Unknown
                ctx.emitter.instruction(&format!("b {process_label}"));         // branch to {process_label}
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("cmp rax, 9");                          // is the boxed value a resource?
                ctx.emitter.instruction(&format!("jne {not_process_label}"));   // non-resources keep the registry path
                ctx.emitter.instruction(&format!("cmp rdx, {PROCESS_RESOURCE_KIND}")); // proc_open() resources carry the process kind
                ctx.emitter.instruction(&format!("jne {not_process_label}"));   // every other kind stays on the registry path
                ctx.emitter.instruction("test rdi, rdi");                       // inspect the process id's sign
                ctx.emitter.instruction(&format!("js {unknown_label}"));        // a closed process renders Unknown
                ctx.emitter.instruction(&format!("jmp {process_label}"));       // branch to {process_label}
            }
        }
        ctx.emitter.label(&not_process_label);
    }
    emit_resource_kind_if_open(ctx, value)?;
    let context_label = ctx.next_label("resource_type_context");
    let filter_label = ctx.next_label("resource_type_filter");
    let done_label = ctx.next_label("resource_type_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {}", unknown_label));     // stale or closed resources have PHP type Unknown
            ctx.emitter.instruction("cmp x0, #2");                              // registry kind 2 identifies stream contexts
            ctx.emitter.instruction(&format!("b.eq {}", context_label));        // contexts use PHP's stream-context resource label
            ctx.emitter.instruction("cmp x0, #3");                              // registry kind 3 identifies stream filters
            ctx.emitter.instruction(&format!("b.eq {}", filter_label));         // filters use PHP's "stream filter" resource label
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // did the handle resolve to a live registry entry?
            ctx.emitter.instruction(&format!("jz {}", unknown_label));          // stale or closed resources have PHP type Unknown
            ctx.emitter.instruction("cmp rax, 2");                              // registry kind 2 identifies stream contexts
            ctx.emitter.instruction(&format!("je {}", context_label));          // contexts use PHP's stream-context resource label
            ctx.emitter.instruction("cmp rax, 3");                              // registry kind 3 identifies stream filters
            ctx.emitter.instruction(&format!("je {}", filter_label));           // filters use PHP's "stream filter" resource label
        }
    }
    emit_string_result(ctx, b"stream");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the context and unknown labels for live streams
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the context and unknown labels for live streams
        }
    }
    ctx.emitter.label(&filter_label);
    emit_string_result(ctx, b"stream filter");
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("b {}", done_label)), // branch to {}
        Arch::X86_64 => ctx.emitter.instruction(&format!("jmp {}", done_label)), // branch to {}
    }
    ctx.emitter.label(&context_label);
    emit_string_result(ctx, b"stream-context");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip Unknown after materializing the context label
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip Unknown after materializing the context label
        }
    }
    ctx.emitter.label(&process_label);
    emit_string_result(ctx, b"process");
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("b {}", done_label)), // branch to {}
        Arch::X86_64 => ctx.emitter.instruction(&format!("jmp {}", done_label)), // branch to {}
    }
    ctx.emitter.label(&unknown_label);
    emit_string_result(ctx, b"Unknown");
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Leaves a live registry kind in the result register, using kind one for legacy resources.
fn emit_resource_kind_if_open(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let raw_type = ctx.raw_value_php_type(value)?;
    ctx.load_value_to_result(value)?;
    match raw_type {
        PhpType::Resource(_) => {
            if matches!(ctx.emitter.target.arch, Arch::X86_64) {
                ctx.emitter.instruction("mov rdi, rax");                        // pass the statically typed opaque handle to registry kind lookup
            }
            abi::emit_call_label(ctx.emitter, "__rt_resource_kind_if_open");
        }
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            let tag_ok_label = ctx.next_label("resource_kind_tag_ok");
            let registry_label = ctx.next_label("resource_kind_registry");
            let legacy_label = ctx.next_label("resource_kind_legacy");
            let done_label = ctx.next_label("resource_kind_done");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("cmp x0, #9");                      // require a boxed resource before reading its ownership marker
                    ctx.emitter.instruction(&format!("b.eq {}", tag_ok_label)); // continue only for a boxed PHP resource
                    ctx.emitter.instruction("mov x0, #0");                      // non-resource Mixed values have no resource kind
                    ctx.emitter.instruction(&format!("b {}", done_label));      // skip resource marker dispatch
                    ctx.emitter.label(&tag_ok_label);
                    // Marker 0 is what `emit_box_current_value_as_mixed` writes when a
                    // statically Resource-typed value is boxed at a value boundary, and on
                    // this branch such a value IS a registry handle — a stream context taken
                    // through an untyped parameter reported "stream" while a filter (boxed by
                    // the legacy fd path with marker 3) reported correctly. Legacy raw
                    // descriptors never reach here with 0: they are boxed by
                    // `box_stream_fd_or_false_result_kind`, which writes 1, 3 or 4.
                    for marker in [0_u64, 1, 3, 4, 9] {
                        ctx.emitter.instruction(&format!("cmp x2, #{}", marker)); // compare a registry ownership marker
                        ctx.emitter.instruction(&format!("b.eq {}", registry_label)); // registry resources resolve their authoritative kind
                    }
                    ctx.emitter.instruction(&format!("b {}", legacy_label));    // unmigrated tagged resources retain the legacy stream label
                    ctx.emitter.label(&registry_label);
                    ctx.emitter.instruction("mov x0, x1");                      // pass the opaque registry handle to kind lookup
                    abi::emit_call_label(ctx.emitter, "__rt_resource_kind_if_open");
                    ctx.emitter.instruction(&format!("b {}", done_label));      // preserve the registry kind result
                    ctx.emitter.label(&legacy_label);
                    ctx.emitter.instruction("mov x0, #1");                      // legacy live resources use the transitional stream kind
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("cmp rax, 9");                      // require a boxed resource before reading its ownership marker
                    ctx.emitter.instruction(&format!("je {}", tag_ok_label));   // continue only for a boxed PHP resource
                    ctx.emitter.instruction("xor eax, eax");                    // non-resource Mixed values have no resource kind
                    ctx.emitter.instruction(&format!("jmp {}", done_label));    // skip resource marker dispatch
                    ctx.emitter.label(&tag_ok_label);
                    for marker in [0_u64, 1, 3, 4, 9] {
                        // __rt_mixed_unbox returns tag in rax, payload low in rdi and the
                        // ownership marker in RDX on x86_64 — rsi holds nothing of ours.
                        // Comparing rsi never matched, so every boxed resource fell to the
                        // legacy arm: `is_resource()` stayed true after fclose() and
                        // get_resource_type() answered "stream" for everything.
                        ctx.emitter.instruction(&format!("cmp rdx, {}", marker)); // compare a registry ownership marker
                        ctx.emitter.instruction(&format!("je {}", registry_label)); // registry resources resolve their authoritative kind
                    }
                    ctx.emitter.instruction(&format!("jmp {}", legacy_label));  // unmigrated tagged resources retain the legacy stream label
                    ctx.emitter.label(&registry_label);
                    abi::emit_call_label(ctx.emitter, "__rt_resource_kind_if_open");
                    ctx.emitter.instruction(&format!("jmp {}", done_label));    // preserve the registry kind result
                    ctx.emitter.label(&legacy_label);
                    ctx.emitter.instruction("mov eax, 1");                      // legacy live resources use the transitional stream kind
                }
            }
            ctx.emitter.label(&done_label);
        }
        _ => emit_bool_result(ctx, false),
    }
    Ok(())
}

/// Leaves whether a value is a currently open PHP resource in the integer result register.
///
/// Registry-owned stream markers (`high=1/3/4`) validate the opaque handle and
/// its Live state. Legacy resource kinds stay tag-based until their dedicated
/// ContextState and FilterState migrations move them into the same registry.
fn emit_resource_is_open(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let raw_type = ctx.raw_value_php_type(value)?;
    // `?int`/`?float`/`?bool` carry a PHP Union type but TaggedScalar STORAGE. Unboxing that
    // storage as a Mixed cell dereferenced the inline payload (`is_resource(-3)` crashed at
    // address 0xfffffffffffffffd). A tagged scalar is never a resource.
    if matches!(ctx.value_ir_type(value)?, crate::ir::IrType::TaggedScalar) {
        return Ok(emit_bool_result(ctx, false));
    }
    ctx.load_value_to_result(value)?;
    match raw_type {
        PhpType::Resource(_) => {
            if matches!(ctx.emitter.target.arch, Arch::X86_64) {
                ctx.emitter.instruction("mov rdi, rax");                        // pass the statically typed resource handle to the registry
            }
            abi::emit_call_label(ctx.emitter, "__rt_resource_is_open");
        }
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            let tag_ok_label = ctx.next_label("resource_tag_ok");
            let registry_label = ctx.next_label("resource_registry_check");
            let true_label = ctx.next_label("resource_legacy_live");
            let done_label = ctx.next_label("resource_live_done");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("cmp x0, #9");                      // require the Mixed resource tag before inspecting its payload
                    ctx.emitter.instruction(&format!("b.eq {}", tag_ok_label)); // continue only for a boxed PHP resource
                    ctx.emitter.instruction("mov x0, #0");                      // non-resource Mixed values answer false
                    ctx.emitter.instruction(&format!("b {}", done_label));      // skip resource marker dispatch
                    ctx.emitter.label(&tag_ok_label);
                    for marker in [0_u64, 1, 3, 4, 9] {
                        ctx.emitter.instruction(&format!("cmp x2, #{}", marker)); // compare the transitional registry ownership marker
                        ctx.emitter.instruction(&format!("b.eq {}", registry_label)); // registry-owned streams validate their generation
                    }
                    ctx.emitter.instruction(&format!("b {}", true_label));      // legacy tagged resources remain live by tag for now
                    ctx.emitter.label(&registry_label);
                    ctx.emitter.instruction("mov x0, x1");                      // pass the opaque registry handle to the liveness helper
                    abi::emit_call_label(ctx.emitter, "__rt_resource_is_open");
                    ctx.emitter.instruction(&format!("b {}", done_label));      // preserve the registry liveness result
                    ctx.emitter.label(&true_label);
                    ctx.emitter.instruction("mov x0, #1");                      // an unmigrated resource tag remains a live resource
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("cmp rax, 9");                      // require the Mixed resource tag before inspecting its payload
                    ctx.emitter.instruction(&format!("je {}", tag_ok_label));   // continue only for a boxed PHP resource
                    ctx.emitter.instruction("xor eax, eax");                    // non-resource Mixed values answer false
                    ctx.emitter.instruction(&format!("jmp {}", done_label));    // skip resource marker dispatch
                    ctx.emitter.label(&tag_ok_label);
                    for marker in [0_u64, 1, 3, 4, 9] {
                        // __rt_mixed_unbox returns tag in rax, payload low in rdi and the
                        // ownership marker in RDX on x86_64 — rsi holds nothing of ours.
                        // Comparing rsi never matched, so every boxed resource fell to the
                        // legacy arm: `is_resource()` stayed true after fclose() and
                        // get_resource_type() answered "stream" for everything.
                        ctx.emitter.instruction(&format!("cmp rdx, {}", marker)); // compare the transitional registry ownership marker
                        ctx.emitter.instruction(&format!("je {}", registry_label)); // registry-owned streams validate their generation
                    }
                    ctx.emitter.instruction(&format!("jmp {}", true_label));    // legacy tagged resources remain live by tag for now
                    ctx.emitter.label(&registry_label);
                    abi::emit_call_label(ctx.emitter, "__rt_resource_is_open");
                    ctx.emitter.instruction(&format!("jmp {}", done_label));    // preserve the registry liveness result
                    ctx.emitter.label(&true_label);
                    ctx.emitter.instruction("mov eax, 1");                      // an unmigrated resource tag remains a live resource
                }
            }
            ctx.emitter.label(&done_label);
        }
        _ => emit_bool_result(ctx, false),
    }
    Ok(())
}

/// Lowers `get_resource_id(resource)` from the opaque registry handle.
pub(crate) fn lower_get_resource_id(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "get_resource_id", 1)?;
    let value = expect_operand(inst, 0)?;
    super::io::load_any_resource_payload_to_result(ctx, value, "get_resource_id")?;
    emit_resource_display_id_to_int(ctx);
    store_if_result(ctx, inst)
}

/// Emits a static no-argument class-name result for the current method scope.
fn emit_no_arg_class_name_lookup(ctx: &mut FunctionContext<'_>, name: &str) {
    let class_name = current_method_class(ctx).unwrap_or_default();
    let result = if name == "get_parent_class" {
        parent_of(ctx, class_name)
    } else {
        crate::types::visible_class_name(&ctx.module.class_infos, class_name).to_string()
    };
    emit_string_result(ctx, result.as_bytes());
}

/// Emits dynamic class-name lookup for an object pointer already loaded in the result register.
pub(in crate::codegen::lower_inst) fn emit_dynamic_object_class_name(ctx: &mut FunctionContext<'_>, name: &str) {
    let empty_label = ctx.next_label("get_class_empty");
    let done_label = ctx.next_label("get_class_done");
    if ctx.module.required_runtime_features.eval_bridge {
        let fallback_label = ctx.next_label("get_class_aot_fallback");
        super::eval::emit_context_free_object_class_name(
            ctx,
            if name == "get_class" { 0 } else { 1 },
            &fallback_label,
            &done_label,
        );
        ctx.emitter.label(&fallback_label);
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => emit_dynamic_object_class_name_aarch64(ctx, name, &empty_label, &done_label),
        Arch::X86_64 => emit_dynamic_object_class_name_x86_64(ctx, name, &empty_label, &done_label),
    }
}

/// Throws PHP's TypeError when the callable descriptor in `descriptor_reg` is an implicit
/// callable, which PHP still sees as the string or array it came from: get_class() rejects it
/// (`get_class(): Argument #1 ($object) must be of type object, string given`), and so does
/// `::class` (`Cannot use "::class" on string`). Falls through for a Closure or an invokable
/// object. get_parent_class() keeps its existing answer.
fn emit_implicit_callable_class_lookup_errors(
    ctx: &mut FunctionContext<'_>, name: &str, descriptor_reg: &str, class_constant: bool,
) {
    if name != "get_class" {
        return;
    }
    let string_error = ctx.next_label("get_class_callable_string");
    let array_error = ctx.next_label("get_class_callable_array");
    let null_error = ctx.next_label("get_class_callable_null");
    let object = ctx.next_label("get_class_callable_object");
    // A missed read leaves null in the slot, not a descriptor whose words could be read.
    crate::codegen_support::callable_descriptor::emit_branch_if_missing_descriptor(
        ctx.emitter, descriptor_reg, &null_error,
    );
    crate::codegen_support::callable_descriptor::emit_branch_on_descriptor_origin(
        ctx.emitter, descriptor_reg, &string_error, &array_error,
    );
    abi::emit_jump(ctx.emitter, &object);
    for (label, type_name) in [(&string_error, "string"), (&array_error, "array"), (&null_error, "null")] {
        ctx.emitter.label(label);
        if class_constant {
            super::super::exceptions::emit_type_error(
                ctx, &format!("Cannot use \"::class\" on {type_name}"),
            );
        } else {
            emit_class_lookup_type_error(ctx, name, type_name);
        }
        abi::emit_jump(ctx.emitter, &object);
    }
    ctx.emitter.label(&object);
}

/// Branches to `receiver_label` with the receiver object in the second payload register (`x1` /
/// `rdi`) when the callable descriptor in `descriptor_reg` is an invokable object converted to a
/// callable (kind `ObjectInvoke`); falls through otherwise.
pub(super) fn emit_branch_to_invokable_receiver(ctx: &mut FunctionContext<'_>, descriptor_reg: &str, receiver_label: &str) {
    use crate::codegen_support::callable_descriptor as desc;
    let invoke = desc::CALLABLE_DESC_KIND_OBJECT_INVOKE;
    let receiver = desc::CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET;
    let skip = ctx.next_label("get_class_not_invokable");
    // A missed read leaves no descriptor whose kind could be read.
    desc::emit_branch_if_missing_descriptor(ctx.emitter, descriptor_reg, &skip);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr x9, [{descriptor_reg}]"));    // load the callable descriptor kind
            ctx.emitter.instruction(&format!("cmp x9, #{invoke}"));             // is this an invokable object's descriptor?
            ctx.emitter.instruction(&format!("b.ne {skip}"));                   // any other callable reports Closure
            ctx.emitter.instruction(&format!("ldr x1, [{descriptor_reg}, #{receiver}]")); // load the captured receiver object
            ctx.emitter.instruction(&format!("b {receiver_label}"));            // report the receiver object's class
            ctx.emitter.label(&skip);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp QWORD PTR [{descriptor_reg}], {invoke}")); // is this an invokable object's descriptor?
            ctx.emitter.instruction(&format!("jne {skip}"));                    // any other callable reports Closure
            ctx.emitter.instruction(&format!("mov rdi, QWORD PTR [{descriptor_reg} + {receiver}]")); // load the captured receiver object
            ctx.emitter.instruction(&format!("jmp {receiver_label}"));          // report the receiver object's class
            ctx.emitter.label(&skip);
        }
    }
}

/// Emits class-name lookup for a boxed Mixed value that may contain an object.
///
/// With `class_constant` (`$value::class`), a non-object throws `Cannot use "::class" on <type>`
/// rather than get_class()'s argument TypeError.
fn emit_mixed_object_class_name(ctx: &mut FunctionContext<'_>, name: &str, class_constant: bool) {
    let object_label = ctx.next_label("get_class_mixed_object");
    let closure_label = ctx.next_label("get_class_mixed_closure");
    let string_label = ctx.next_label("get_parent_class_mixed_string");
    let bool_label = ctx.next_label("get_class_mixed_bool");
    let false_label = ctx.next_label("get_class_mixed_false");
    let true_label = ctx.next_label("get_class_mixed_true");
    let fallback_error_label = ctx.next_label("get_class_mixed_type_error");
    let done_label = ctx.next_label("get_class_mixed_done");
    let mut error_labels = vec![
        (0_u64, "int", ctx.next_label("get_class_mixed_type_error")),
        (2, "float", ctx.next_label("get_class_mixed_type_error")),
        (4, "array", ctx.next_label("get_class_mixed_type_error")),
        (5, "array", ctx.next_label("get_class_mixed_type_error")),
        (8, "null", ctx.next_label("get_class_mixed_type_error")),
        (9, "resource", ctx.next_label("get_class_mixed_type_error")),
    ];
    if name == "get_class" {
        error_labels.push((1, "string", ctx.next_label("get_class_mixed_type_error")));
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #6");                              // runtime tag 6 identifies boxed object payloads
            ctx.emitter.instruction(&format!("b.eq {}", object_label));         // resolve a valid object's concrete class metadata
            ctx.emitter.instruction("cmp x0, #10");                             // runtime tag 10 identifies boxed Closure values
            ctx.emitter.instruction(&format!("b.eq {}", closure_label));        // closures are objects for both lookup builtins
            if name == "get_parent_class" {
                ctx.emitter.instruction("cmp x0, #1");                          // runtime tag 1 identifies a possible class-name string
                ctx.emitter.instruction(&format!("b.eq {}", string_label));     // validate and resolve the dynamic class name
            }
            ctx.emitter.instruction("cmp x0, #3");                              // runtime tag 3 identifies a boolean payload
            ctx.emitter.instruction(&format!("b.eq {}", bool_label));           // PHP names the rejected boolean value
            for (tag, _, label) in &error_labels {
                ctx.emitter.instruction(&format!("cmp x0, #{}", tag));          // identify the rejected Mixed payload kind
                ctx.emitter.instruction(&format!("b.eq {}", label));            // throw the TypeError naming that payload kind
            }
            ctx.emitter.instruction(&format!("b {}", fallback_error_label));    // reject every remaining non-object runtime tag
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 6");                              // runtime tag 6 identifies boxed object payloads
            ctx.emitter.instruction(&format!("je {}", object_label));           // resolve a valid object's concrete class metadata
            ctx.emitter.instruction("cmp rax, 10");                             // runtime tag 10 identifies boxed Closure values
            ctx.emitter.instruction(&format!("je {}", closure_label));          // closures are objects for both lookup builtins
            if name == "get_parent_class" {
                ctx.emitter.instruction("cmp rax, 1");                          // runtime tag 1 identifies a possible class-name string
                ctx.emitter.instruction(&format!("je {}", string_label));       // validate and resolve the dynamic class name
            }
            ctx.emitter.instruction("cmp rax, 3");                              // runtime tag 3 identifies a boolean payload
            ctx.emitter.instruction(&format!("je {}", bool_label));             // PHP names the rejected boolean value
            for (tag, _, label) in &error_labels {
                ctx.emitter.instruction(&format!("cmp rax, {}", tag));          // identify the rejected Mixed payload kind
                ctx.emitter.instruction(&format!("je {}", label));              // throw the TypeError naming that payload kind
            }
            ctx.emitter.instruction(&format!("jmp {}", fallback_error_label));  // reject every remaining non-object runtime tag
        }
    }

    ctx.emitter.label(&object_label);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // expose the unboxed object pointer to the object lookup path
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdi");                            // expose the unboxed object pointer to the object lookup path
        }
    }
    emit_dynamic_object_class_name(ctx, name);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&closure_label);
    // An invokable object converted to a callable is that object: report its receiver's class.
    let payload = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    };
    emit_implicit_callable_class_lookup_errors(ctx, name, payload, class_constant);
    emit_branch_to_invokable_receiver(ctx, payload, &object_label);
    if name == "get_class" {
        emit_string_result(ctx, b"Closure");
    } else {
        emit_string_result(ctx, b"");
    }
    abi::emit_jump(ctx.emitter, &done_label);

    if name == "get_parent_class" {
        ctx.emitter.label(&string_label);
        emit_dynamic_parent_class_name(ctx, &done_label);
    }

    ctx.emitter.label(&bool_label);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x1, {}", false_label));       // a zero boolean payload is PHP false
            ctx.emitter.instruction(&format!("b {}", true_label));              // every non-zero boolean payload is PHP true
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rdi, rdi");                           // inspect the unboxed boolean payload
            ctx.emitter.instruction(&format!("jz {}", false_label));            // a zero boolean payload is PHP false
            ctx.emitter.instruction(&format!("jmp {}", true_label));            // every non-zero boolean payload is PHP true
        }
    }
    ctx.emitter.label(&false_label);
    emit_mixed_class_lookup_type_error(ctx, name, "false", class_constant);
    ctx.emitter.label(&true_label);
    emit_mixed_class_lookup_type_error(ctx, name, "true", class_constant);
    for (_, type_name, label) in &error_labels {
        ctx.emitter.label(label);
        emit_mixed_class_lookup_type_error(ctx, name, type_name, class_constant);
    }
    ctx.emitter.label(&fallback_error_label);
    emit_mixed_class_lookup_type_error(ctx, name, "unknown", class_constant);

    ctx.emitter.label(&done_label);
}

/// Throws the TypeError for a non-object `Mixed` payload: get_class()'s argument error, or, for
/// `$value::class`, `Cannot use "::class" on <type>`, where PHP names a boolean `bool`.
fn emit_mixed_class_lookup_type_error(
    ctx: &mut FunctionContext<'_>, name: &str, type_name: &str, class_constant: bool,
) {
    if class_constant {
        let type_name = if matches!(type_name, "true" | "false") { "bool" } else { type_name };
        super::super::exceptions::emit_type_error(ctx, &format!("Cannot use \"::class\" on {type_name}"));
    } else {
        emit_class_lookup_type_error(ctx, name, type_name);
    }
}

/// Resolves an unboxed dynamic class-name string for `get_parent_class()`.
///
/// The string pair is still in the Mixed-unbox payload registers. It is matched
/// case-insensitively against deterministic AOT class metadata; unknown names
/// raise the same catchable `TypeError` as reference PHP.
fn emit_dynamic_parent_class_name(ctx: &mut FunctionContext<'_>, done_label: &str) {
    let mut metadata = ctx
        .module
        .class_infos
        .iter()
        .map(|(name, info)| (name.clone(), info.parent.clone().unwrap_or_default()))
        .collect::<Vec<_>>();
    metadata.sort_by(|left, right| left.0.cmp(&right.0));
    let candidates = metadata
        .into_iter()
        .map(|(name, parent)| {
            (
                name,
                parent,
                ctx.next_label("get_parent_class_mixed_match"),
            )
        })
        .collect::<Vec<_>>();

    match ctx.emitter.target.arch {
        Arch::AArch64 => abi::emit_push_reg_pair(ctx.emitter, "x1", "x2"),
        Arch::X86_64 => abi::emit_push_reg_pair(ctx.emitter, "rdi", "rdx"),
    }
    for (candidate, _, label) in &candidates {
        super::member_queries::emit_branch_if_dynamic_class_like_exists_candidate(
            ctx,
            candidate,
            label,
        );
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    emit_class_lookup_type_error(ctx, "get_parent_class", "string");

    for (_, parent, label) in candidates {
        ctx.emitter.label(&label);
        abi::emit_release_temporary_stack(ctx.emitter, 16);
        emit_string_result(ctx, parent.as_bytes());
        abi::emit_jump(ctx.emitter, done_label);
    }
}

/// Throws the lookup builtin's PHP-compatible `TypeError` for a static argument.
fn emit_static_class_lookup_type_error(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    if matches!(value_ty, PhpType::Bool) {
        ctx.load_value_to_result(value)?;
        let false_label = ctx.next_label("get_class_static_false");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbz x0, {}", false_label));   // a zero boolean argument is PHP false
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // inspect the static boolean argument
                ctx.emitter.instruction(&format!("jz {}", false_label));        // a zero boolean argument is PHP false
            }
        }
        emit_class_lookup_type_error(ctx, name, "true");
        ctx.emitter.label(&false_label);
        emit_class_lookup_type_error(ctx, name, "false");
        return Ok(());
    }
    let type_name = match value_ty {
        PhpType::Int => "int",
        PhpType::Float => "float",
        PhpType::Str => "string",
        PhpType::False => "false",
        PhpType::Void | PhpType::Never => "null",
        PhpType::Array(_) | PhpType::AssocArray { .. } => "array",
        PhpType::Resource(_) => "resource",
        _ => "unknown",
    };
    emit_class_lookup_type_error(ctx, name, type_name);
    Ok(())
}

/// Throws the selected class-name builtin's catchable PHP `TypeError`.
fn emit_class_lookup_type_error(ctx: &mut FunctionContext<'_>, name: &str, type_name: &str) {
    let expected = if name == "get_parent_class" {
        "an object or a valid class name"
    } else {
        "of type object"
    };
    super::super::exceptions::emit_type_error(
        ctx,
        &format!(
            "{}(): Argument #1 (${parameter}) must be {}, {} given",
            name,
            expected,
            type_name,
            parameter = if name == "get_parent_class" {
                "object_or_class"
            } else {
                "object"
            },
        ),
    );
}

/// Emits AArch64 runtime object class-name lookup for `get_class()` and `get_parent_class()`.
fn emit_dynamic_object_class_name_aarch64(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    empty_label: &str,
    done_label: &str,
) {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.emitter.instruction(&format!("cbz x0, {}", empty_label));               // null object pointers produce an empty class name
    ctx.emitter.instruction("ldr x9, [x0]");                                    // load the object's concrete runtime class id
    if name == "get_class" {
        let incomplete_label = ctx.next_label("get_class_incomplete");
        ctx.emitter.instruction("cmn x9, #2");                                  // reserved id -2 denotes an incomplete unserialized object
        ctx.emitter.instruction(&format!("b.eq {}", incomplete_label));         // expose PHP's required incomplete-class name
        // The ordinary class lookup below remains the only path for real ids.
        abi::emit_symbol_address(ctx.emitter, "x10", "_class_name_count");
        ctx.emitter.instruction("ldr x10, [x10]");                              // load dense class-name lookup bound
        ctx.emitter.instruction("cmp x9, x10");                                 // validate the object class id before indexing metadata
        ctx.emitter.instruction(&format!("b.hs {}", empty_label));              // invalid ids produce an empty class name
        abi::emit_symbol_address(ctx.emitter, "x11", "_class_name_entries");
        ctx.emitter.instruction("lsl x12, x9, #4");                             // scale class id by the 16-byte metadata row
        ctx.emitter.instruction("add x11, x11, x12");                           // select the class-name metadata row
        ctx.emitter.instruction(&format!("ldr {}, [x11]", ptr_reg));            // load the real class-name pointer
        ctx.emitter.instruction(&format!("ldr {}, [x11, #8]", len_reg));        // load the real class-name length
        ctx.emitter.instruction(&format!("b {}", done_label));                  // skip empty fallback after successful lookup
        ctx.emitter.label(&incomplete_label);
        abi::emit_symbol_address(ctx.emitter, ptr_reg, "_incomplete_class_name");
        abi::emit_load_int_immediate(ctx.emitter, len_reg, 22);
        ctx.emitter.instruction(&format!("b {}", done_label));                  // incomplete class name is final
    }
    abi::emit_symbol_address(ctx.emitter, "x10", "_class_name_count");
    ctx.emitter.instruction("ldr x10, [x10]");                                  // load the number of dense class-name lookup rows
    if name == "get_parent_class" {
        ctx.emitter.instruction("cmp x9, x10");                                 // validate the object class id before reading its parent id
        ctx.emitter.instruction(&format!("b.hs {}", empty_label));              // reject unknown object class ids as parentless
        abi::emit_symbol_address(ctx.emitter, "x11", "_class_parent_ids");
        ctx.emitter.instruction("lsl x12, x9, #3");                             // scale the class id to a parent-id table byte offset
        ctx.emitter.instruction("ldr x9, [x11, x12]");                          // replace the class id with its parent class id
        ctx.emitter.instruction("mov x13, #-1");                                // materialize the parentless class sentinel
        ctx.emitter.instruction("cmp x9, x13");                                 // check whether the runtime class has no parent
        ctx.emitter.instruction(&format!("b.eq {}", empty_label));              // parentless runtime classes produce an empty string
    }
    ctx.emitter.instruction("cmp x9, x10");                                     // validate the class id before indexing class-name metadata
    ctx.emitter.instruction(&format!("b.hs {}", empty_label));                  // invalid class ids produce an empty class name
    abi::emit_symbol_address(ctx.emitter, "x11", "_class_name_entries");
    ctx.emitter.instruction("lsl x12, x9, #4");                                 // scale the class id by the 16-byte class-name row size
    ctx.emitter.instruction("add x11, x11, x12");                               // point at the selected class-name metadata row
    ctx.emitter.instruction(&format!("ldr {}, [x11]", ptr_reg));                // load the concrete class-name string pointer
    ctx.emitter.instruction(&format!("ldr {}, [x11, #8]", len_reg));            // load the concrete class-name string length
    ctx.emitter.instruction(&format!("b {}", done_label));                      // skip the empty-string fallback after a successful lookup

    ctx.emitter.label(empty_label);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, "_class_name_missing");
    abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);

    ctx.emitter.label(done_label);
}

/// Emits x86_64 runtime object class-name lookup for `get_class()` and `get_parent_class()`.
fn emit_dynamic_object_class_name_x86_64(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    empty_label: &str,
    done_label: &str,
) {
    ctx.emitter.instruction("test rax, rax");                                   // test whether the object pointer is null
    ctx.emitter.instruction(&format!("je {}", empty_label));                    // null object pointers produce an empty class name
    ctx.emitter.instruction("mov r8, QWORD PTR [rax]");                         // load the object's concrete runtime class id
    if name == "get_class" {
        let incomplete_label = ctx.next_label("get_class_incomplete_x");
        ctx.emitter.instruction("cmp r8, -2");                                  // reserved id -2 denotes an incomplete unserialized object
        ctx.emitter.instruction(&format!("je {}", incomplete_label));           // expose PHP's required incomplete-class name
        ctx.emitter.instruction("mov r9, QWORD PTR [rip + _class_name_count]"); // load dense class-name lookup bound
        ctx.emitter.instruction("cmp r8, r9");                                  // validate the object class id before indexing metadata
        ctx.emitter.instruction(&format!("jae {}", empty_label));               // invalid ids produce an empty class name
        ctx.emitter.instruction("lea r10, [rip + _class_name_entries]");        // materialize class-name metadata table base
        ctx.emitter.instruction("shl r8, 4");                                   // scale class id by 16-byte row size
        ctx.emitter.instruction("mov rax, QWORD PTR [r10 + r8]");               // load the real class-name pointer
        ctx.emitter.instruction("mov rdx, QWORD PTR [r10 + r8 + 8]");           // load the real class-name length
        ctx.emitter.instruction(&format!("jmp {}", done_label));                // skip empty fallback after successful lookup
        ctx.emitter.label(&incomplete_label);
        ctx.emitter.instruction("lea rax, [rip + _incomplete_class_name]");     // return PHP incomplete-class name
        ctx.emitter.instruction("mov rdx, 22");                                 // byte length of __PHP_Incomplete_Class
        ctx.emitter.instruction(&format!("jmp {}", done_label));                // incomplete class name is final
    }
    ctx.emitter.instruction("mov r9, QWORD PTR [rip + _class_name_count]");     // load the number of dense class-name lookup rows
    if name == "get_parent_class" {
        ctx.emitter.instruction("cmp r8, r9");                                  // validate the object class id before reading its parent id
        ctx.emitter.instruction(&format!("jae {}", empty_label));               // reject unknown object class ids as parentless
        ctx.emitter.instruction("lea r10, [rip + _class_parent_ids]");          // materialize the runtime parent-id table base pointer
        ctx.emitter.instruction("mov r8, QWORD PTR [r10 + r8 * 8]");            // replace the class id with its parent class id
        ctx.emitter.instruction("cmp r8, -1");                                  // check whether the runtime class has no parent
        ctx.emitter.instruction(&format!("je {}", empty_label));                // parentless runtime classes produce an empty string
    }
    ctx.emitter.instruction("cmp r8, r9");                                      // validate the class id before indexing class-name metadata
    ctx.emitter.instruction(&format!("jae {}", empty_label));                   // invalid class ids produce an empty class name
    ctx.emitter.instruction("lea r10, [rip + _class_name_entries]");            // materialize the class-name metadata table base pointer
    ctx.emitter.instruction("shl r8, 4");                                       // scale the class id by the 16-byte class-name row size
    ctx.emitter.instruction("mov rax, QWORD PTR [r10 + r8]");                   // load the concrete class-name string pointer
    ctx.emitter.instruction("mov rdx, QWORD PTR [r10 + r8 + 8]");               // load the concrete class-name string length
    ctx.emitter.instruction(&format!("jmp {}", done_label));                    // skip the empty-string fallback after a successful lookup

    ctx.emitter.label(empty_label);
    ctx.emitter.instruction("lea rax, [rip + _class_name_missing]");            // return the shared empty class-name string pointer
    ctx.emitter.instruction("xor edx, edx");                                    // return zero bytes for the empty class name

    ctx.emitter.label(done_label);
}

/// Emits `bytes` as the current string result register pair.
fn emit_string_result(ctx: &mut FunctionContext<'_>, bytes: &[u8]) {
    let (label, len) = ctx.data.add_string(bytes);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
}

/// Emits `value` as the current boolean result.
fn emit_bool_result(ctx: &mut FunctionContext<'_>, value: bool) {
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        i64::from(value),
    );
}

/// Statically evaluates an object/class relation against a literal target class name.
fn static_relation_holds(
    ctx: &FunctionContext<'_>,
    object: ValueId,
    target: ValueId,
    exclude_self: bool,
    allow_string_subject: bool,
) -> Result<bool> {
    // PHP takes a class NAME as readily as an object here, and answering `false` for the name
    // form is a silent wrong answer rather than a refusal (issue #1113). A literal name is as
    // decidable as a typed object: the parent and interface walks below need a class name, and
    // do not care which operand shape it arrived in.
    let object_class = match ctx.value_php_type(object)? {
        PhpType::Object(class_name) => class_name,
        _ if allow_string_subject => {
            let Some(name) = optional_const_string_operand(ctx, object)? else {
                return Ok(false);
            };
            let subject = name.trim_start_matches('\\');
            // An interface name is a legal subject and is reachable ONLY this way — there is no
            // instance of an interface to pass, so the object form can never ask the question.
            // `interface J extends I {}` makes `is_subclass_of("J", "I")` true in PHP.
            if lookup_class(ctx, subject).is_none() {
                // A name that is neither a class nor an interface resolves to nothing, and PHP
                // answers `false` for it — including for `is_a("Ghost", "Ghost", true)`, where
                // the self-check must not fire before the name is known to exist.
                if super::class_relations::lookup_interface(ctx, subject).is_none() {
                    return Ok(false);
                }
                let Some(target_class) = optional_const_string_operand(ctx, target)? else {
                    return Ok(false);
                };
                let target_key = php_symbol_key(target_class.trim_start_matches('\\'));
                // `is_a` counts the subject itself, `is_subclass_of` does not — the same
                // asymmetry the class path applies below.
                if !exclude_self && php_symbol_key(subject) == target_key {
                    return Ok(true);
                }
                // The transitive parent walk is `class_implements()`'s own, shared rather than
                // copied: two walks over the same tables are how `is_subclass_of("J","I")` and
                // `class_implements("J")` come to disagree.
                let mut parents = Vec::new();
                super::class_relations::collect_interface_parents(ctx, subject, &mut parents);
                return Ok(parents
                    .iter()
                    .any(|parent| php_symbol_key(parent.trim_start_matches('\\')) == target_key));
            }
            name
        }
        _ => return Ok(false),
    };
    let Some(target_class) = optional_const_string_operand(ctx, target)? else {
        return Ok(false);
    };
    let object_class = object_class.trim_start_matches('\\');
    let target_class = target_class.trim_start_matches('\\');
    let target_key = php_symbol_key(target_class);
    if exclude_self && super::class_relations::reflection_hidden_interface(ctx, target_class) {
        // `Box` names a generic class template, and php-src's `Box` is the one class every
        // instantiation stands for: `is_subclass_of` holds for a class EXTENDING an
        // instantiation, never for the instantiation itself.
        return Ok(lookup_class(ctx, object_class)
            .and_then(|info| info.parent.clone())
            .is_some_and(|parent| {
                class_interfaces_contain(ctx, parent.trim_start_matches('\\'), &target_key)
            }));
    }
    if !exclude_self && php_symbol_key(object_class) == target_key {
        return Ok(true);
    }
    if parent_chain_contains(ctx, object_class, &target_key) {
        return Ok(true);
    }
    Ok(class_interfaces_contain(ctx, object_class, &target_key))
}

/// Returns true when an object's parent chain contains the target PHP symbol key.
fn parent_chain_contains(
    ctx: &FunctionContext<'_>,
    object_class: &str,
    target_key: &str,
) -> bool {
    let mut current = object_class.to_string();
    while let Some(info) = lookup_class(ctx, &current) {
        let Some(parent) = &info.parent else {
            return false;
        };
        let parent = parent.trim_start_matches('\\');
        if php_symbol_key(parent) == target_key {
            return true;
        }
        current = parent.to_string();
    }
    false
}

/// Returns true when an object's implemented interface set contains the target PHP symbol key.
fn class_interfaces_contain(
    ctx: &FunctionContext<'_>,
    object_class: &str,
    target_key: &str,
) -> bool {
    lookup_class(ctx, object_class).is_some_and(|info| {
        info.interfaces.iter().any(|name| {
            elephc_builtin_contract::interface_is_php_visible(object_class, name)
                && php_symbol_key(name.trim_start_matches('\\')) == target_key
        })
    })
}

/// Returns declaration names from EIR order metadata, falling back to legacy registries.
fn declared_names(ctx: &FunctionContext<'_>, name: &str) -> Result<Vec<String>> {
    let mut names = match name {
        "get_declared_classes" => ctx.module.declared_class_names.clone(),
        "get_declared_interfaces" => ctx.module.declared_interface_names.clone(),
        "get_declared_traits" => ctx.module.declared_trait_names.clone(),
        _ => {
            return Err(CodegenIrError::unsupported(format!(
                "declared-name builtin {}",
                name
            )));
        }
    };
    if names.is_empty() {
        names = match name {
            "get_declared_classes" => crate::codegen::declared_class_names(),
            "get_declared_interfaces" => crate::codegen::declared_interface_names(),
            "get_declared_traits" => crate::codegen::declared_trait_names(),
            _ => unreachable!(),
        };
    }
    if names.is_empty() {
        names = match name {
            "get_declared_classes" => ctx
                .module
                .class_table
                .names
                .iter()
                .filter(|name| !super::is_internal_synthetic_class_name(name))
                .cloned()
                .collect(),
            "get_declared_interfaces" => ctx.module.interface_table.names.clone(),
            "get_declared_traits" => ctx.module.trait_table.names.clone(),
            _ => unreachable!(),
        };
    }
    if name == "get_declared_interfaces" {
        // A class template's marker interface is not an interface php-src would declare.
        names.retain(|interface| !super::class_relations::reflection_hidden_interface(ctx, interface));
    }
    Ok(names)
}

/// Allocates an indexed string array and appends every declaration name.
pub(in crate::codegen::lower_inst) fn emit_string_array(
    ctx: &mut FunctionContext<'_>,
    names: &[String],
) -> Result<()> {
    let capacity = names.len().max(1);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", capacity as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x1", 16);
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdi", capacity as i64);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", 16);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_new");
    if names.is_empty() {
        return Ok(());
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => emit_string_array_fill_aarch64(ctx, names),
        Arch::X86_64 => emit_string_array_fill_x86_64(ctx, names),
    }
    Ok(())
}

/// Appends declaration names to the current result array on AArch64.
fn emit_string_array_fill_aarch64(ctx: &mut FunctionContext<'_>, names: &[String]) {
    ctx.emitter.instruction("str x0, [sp, #-16]!");                             // park the declared-name array while appending names
    for name in names {
        let (label, len) = ctx.data.add_string(name.as_bytes());
        ctx.emitter.instruction("ldr x0, [sp]");                                // reload the declared-name array for this append
        abi::emit_symbol_address(ctx.emitter, "x1", &label);
        abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
        abi::emit_call_label(ctx.emitter, "__rt_array_push_str");
        ctx.emitter.instruction("str x0, [sp]");                                // preserve the possibly-grown declared-name array
    }
    ctx.emitter.instruction("ldr x0, [sp], #16");                               // restore the final declared-name array as the result
}

/// Appends declaration names to the current result array on x86_64.
fn emit_string_array_fill_x86_64(ctx: &mut FunctionContext<'_>, names: &[String]) {
    ctx.emitter.instruction("push rax");                                        // park the declared-name array while appending names
    ctx.emitter.instruction("sub rsp, 8");                                      // keep stack alignment stable across append helper calls
    for name in names {
        let (label, len) = ctx.data.add_string(name.as_bytes());
        ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 8]");                // reload the declared-name array for this append
        abi::emit_symbol_address(ctx.emitter, "rsi", &label);
        abi::emit_load_int_immediate(ctx.emitter, "rdx", len as i64);
        abi::emit_call_label(ctx.emitter, "__rt_array_push_str");
        ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rax");                // preserve the possibly-grown declared-name array
    }
    ctx.emitter.instruction("add rsp, 8");                                      // drop the temporary alignment slot
    ctx.emitter.instruction("pop rax");                                         // restore the final declared-name array as the result
}

/// Looks up a class by PHP-style case-insensitive name.
///
/// The written name of a PHPDoc template resolves to the instantiation that owns it
/// (`ClassInfo::owns_php_name`) when no class is compiled under that name.
fn lookup_class<'a>(ctx: &'a FunctionContext<'_>, name: &str) -> Option<&'a ClassInfo> {
    let clean = name.trim_start_matches('\\');
    let key = php_symbol_key(clean);
    ctx.module
        .class_infos
        .iter()
        .find(|(candidate, _)| php_symbol_key(candidate.trim_start_matches('\\')) == key)
        .or_else(|| {
            ctx.module.class_infos.iter().find(|(_, info)| {
                info.owns_php_name
                    && info.php_name.as_deref().is_some_and(|php_name| php_symbol_key(php_name) == key)
            })
        })
        .map(|(_, info)| info)
}

/// Returns the lexical class name encoded in an EIR method function name.
fn current_method_class<'a>(ctx: &'a FunctionContext<'_>) -> Option<&'a str> {
    ctx.function
        .name
        .rsplit_once("::")
        .map(|(class_name, _)| class_name)
}

/// Returns the parent class name for a known class, or an empty string when unavailable.
fn parent_of(ctx: &FunctionContext<'_>, class_name: &str) -> String {
    if class_name.is_empty() {
        return String::new();
    }
    ctx.module
        .class_infos
        .get(class_name.trim_start_matches('\\'))
        .and_then(|info| info.parent.as_deref())
        .map(|parent| crate::types::visible_class_name(&ctx.module.class_infos, parent).to_string())
        .unwrap_or_default()
}

/// Returns a known class's parent, distinguishing parentless from invalid names.
fn parent_of_existing(ctx: &FunctionContext<'_>, class_name: &str) -> Option<String> {
    lookup_class(ctx, class_name).map(|info| {
        info.parent
            .as_deref()
            .map(|parent| crate::types::visible_class_name(&ctx.module.class_infos, parent).to_string())
            .unwrap_or_default()
    })
}

/// Returns a string literal value defined by a `ConstStr` operand.
fn const_string_operand(ctx: &FunctionContext<'_>, value: ValueId) -> Result<String> {
    optional_const_string_operand(ctx, value)?.ok_or_else(|| {
        CodegenIrError::unsupported("builtin requires a compile-time string operand")
    })
}

/// Returns a `ConstStr` operand value, or `None` when the operand is not a literal string.
fn optional_const_string_operand(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<String>> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    if !matches!(inst_ref.op, Op::ConstStr | Op::ConstClassName) {
        return Ok(None);
    }
    let Some(Immediate::Data(data)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(
            "string literal operand has no data id",
        ));
    };
    let values = if inst_ref.op == Op::ConstClassName {
        &ctx.module.data.class_names
    } else {
        &ctx.module.data.strings
    };
    Ok(Some(values
        .get(data.as_raw() as usize)
        .cloned()
        .map(|value| if inst_ref.op == Op::ConstStr {
            crate::names::literal_symbol_name(&value).unwrap_or(value)
        } else { value })
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))?))
}
