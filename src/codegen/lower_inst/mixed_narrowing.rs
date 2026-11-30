//! Purpose:
//! Lowers declared-boundary narrowing ops that verify a dynamically-typed value with
//! PHP's coercive-mode rules instead of silently truncating it, and the strict narrowing a
//! fixed-layout `float`, `f32` or `bool` field applies to a boxed value before its store.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - A float fits a PHP `int` boundary iff it is ordered (not NaN) and inside
//!   `[-2^63, 2^63)` — `ZEND_DOUBLE_FITS_LONG`'s exact comparison; everything outside
//!   throws `TypeError`, never wraps.
//! - A typed `int` local (`TypedLocalCheckedToInt`) binds like an `int` parameter: coercive
//!   mode accepts a fitting float, `declare(strict_types=1)` and an `array<int>` element
//!   (strict like eval's generic contracts) refuse every float, even one that would fit.
//! - Shares the unbox/tag-dispatch/throw helpers with `EnumBackingMixedToInt`, whose
//!   coercions (float truncation, null-to-0) are intentionally NOT reused here.
//! - A fixed-layout field narrowing accepts only the tags its field can hold (a float field
//!   also widens an int); it never casts, so the field gets a raw payload or a `TypeError`.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::ir::Instruction;
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::enums::{
    emit_mixed_tag_branch, emit_move_reg, emit_string_result_to_int_checked,
    emit_throw_int_arg_type_error,
};
use super::store_if_result;
use crate::codegen::{CodegenIrError, Result};

/// IEEE-754 bit pattern of `(double)2^63`, the first double a PHP `int` cannot hold.
const F64_TWO_POW_63_BITS: i64 = 0x43E0000000000000;
/// IEEE-754 bit pattern of `(double)-2^63`, the smallest double a PHP `int` can hold.
const F64_NEG_TWO_POW_63_BITS: i64 = 0xC3E0_0000_0000_0000_u64 as i64;

/// Lowers `Op::ReturnBoundaryMixedToInt`: verifies a value reaching a DECLARED `int`
/// return with PHP's coercive rules. int/bool forward the payload, a numeric string
/// coerces, an in-range float truncates, and every other runtime shape — including a
/// float outside `[-2^63, 2^63)`, which the plain int coercion would silently wrap —
/// throws a catchable `TypeError` built from the message prefix plus the runtime type
/// word (an object's class name, as PHP reports it) and `" returned"`.
pub(in crate::codegen::lower_inst) fn lower_return_boundary_mixed_to_int(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let input = *inst.operands.first().ok_or_else(|| {
        CodegenIrError::unsupported("return_boundary_mixed_to_int without operand".to_string())
    })?;
    let Some(crate::ir::Immediate::Data(data_id)) = inst.immediate else {
        return Err(CodegenIrError::unsupported(
            "return_boundary_mixed_to_int without a TypeError message prefix".to_string(),
        ));
    };
    let encoded = ctx
        .module
        .data
        .strings
        .get(data_id.as_raw() as usize)
        .cloned()
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data_id.as_raw()))?;
    // A marked operand is an owned temporary no cleanup root covers: the boxed path's refusal
    // tail publishes it as an unwind owner, so the unwinder releases it after the `TypeError`
    // is raised. The marker is fixed at lowering, so the operand's current ownership is checked
    // again here in case a pass rewired it, and a frame-local numeric cell (`stack_numeric`),
    // reached directly or through transparent forwards, owns no heap storage.
    let (prefix, owned) = match encoded.strip_prefix(crate::ir::RETURN_INT_RELEASE_ON_REFUSAL) {
        Some(prefix) => (
            prefix.to_string(),
            ctx.value_ownership(input)?.may_require_release()
                && !crate::codegen::stack_numeric::is_stack_value(
                    ctx.function,
                    &ctx.numeric_cell_offsets,
                    input,
                ),
        ),
        None => (encoded, false),
    };
    let done = ctx.next_label("ret_boundary_int_done");
    let l_float_fail = ctx.next_label("ret_boundary_int_float_fail");
    let loaded_ty = ctx.load_value_to_result(input)?.codegen_repr();
    // Constant folding runs AFTER lowering and can retype the operand under the op: a
    // checker-Mixed value becomes a raw I64 or F64. The op must be total over every
    // post-fold representation — unboxing a raw scalar as a pointer is a segfault.
    if matches!(
        loaded_ty,
        crate::types::PhpType::Int | crate::types::PhpType::Bool
    ) {
        // Already the integer word; nothing to verify.
        return store_if_result(ctx, inst);
    }
    if matches!(loaded_ty, crate::types::PhpType::Float) {
        // A raw F64 (the promoted overflow result) without a box; the float-result
        // register already holds it.
        emit_float_result_fits_i64_or_jump(ctx, &l_float_fail);
        abi::emit_jump(ctx.emitter, &done);
        ctx.emitter.label(&l_float_fail);
        // The same bytes the boxed refusal tail concatenates (`emit_throw_with_name`).
        let (prefix_label, prefix_len) = ctx.data.add_string(prefix.as_bytes());
        emit_throw_int_arg_type_error(ctx, &prefix_label, prefix_len, "float returned");
        ctx.emitter.label(&done);
        return store_if_result(ctx, inst);
    }
    // Unbox the Mixed cell. `__rt_mixed_unbox` returns tag in the int-result register and the
    // payload lo/hi in target-specific registers (AArch64: x1/x2; x86_64: rdi/rdx).
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let tag_reg = abi::int_result_reg(ctx.emitter);
    let (lo_reg, hi_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rdx"),
    };
    let l_scalar = ctx.next_label("ret_boundary_int_scalar");
    let l_float = ctx.next_label("ret_boundary_int_float");
    let l_string = ctx.next_label("ret_boundary_int_string");
    let l_refuse = ctx.next_label("ret_boundary_int_refuse");
    // Tag values: 0 int, 1 string, 2 float, 3 bool; every other tag (array, object, null,
    // resource, callable; 7 nested is peeled by `__rt_mixed_unbox`) is refused.
    emit_mixed_tag_branch(ctx, tag_reg, elephc_memoir::ValueTag::INT, &l_scalar);
    emit_mixed_tag_branch(ctx, tag_reg, elephc_memoir::ValueTag::BOOL, &l_scalar);
    emit_mixed_tag_branch(ctx, tag_reg, elephc_memoir::ValueTag::FLOAT, &l_float);
    emit_mixed_tag_branch(ctx, tag_reg, elephc_memoir::ValueTag::STRING, &l_string);
    abi::emit_jump(ctx.emitter, &l_refuse);
    // int / bool: the payload is already the integer value.
    ctx.emitter.label(&l_scalar);
    emit_move_reg(ctx, tag_reg, lo_reg);
    abi::emit_jump(ctx.emitter, &done);
    // float: verify the PHP int range before truncating — out of range is a TypeError,
    // exactly where the silent path used to wrap around.
    ctx.emitter.label(&l_float);
    emit_float_bits_to_float_result(ctx, lo_reg);
    emit_float_result_fits_i64_or_jump(ctx, &l_refuse);
    abi::emit_jump(ctx.emitter, &done);
    // string: move the payload ptr/len into the string-result regs, then coerce strictly.
    ctx.emitter.label(&l_string);
    // A float-form string raises PHP's precision deprecation at the return's line, and a
    // throwing handler must still release a marked owned temporary: link it for the
    // conversion, then unbox it again because linking reloads the result registers.
    super::core_builtins::publish_diagnostic_site(ctx, inst);
    ctx.alloc_site_line = None;
    let protected = if owned { &inst.operands[..1] } else { &[] };
    super::scalar_param_guard::emit_link_operand_owners(ctx, protected)?;
    if owned {
        ctx.load_value_to_result(input)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    }
    let (string_ptr_reg, string_len_reg) = abi::string_result_regs(ctx.emitter);
    emit_move_reg(ctx, string_ptr_reg, lo_reg);
    emit_move_reg(ctx, string_len_reg, hi_reg);
    let string_invalid = ctx.next_label("ret_boundary_int_string_invalid");
    emit_string_result_to_int_checked(ctx, &string_invalid);
    super::scalar_param_guard::emit_unlink_operand_owners(ctx, protected.len());
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&string_invalid);
    super::scalar_param_guard::emit_unlink_operand_owners(ctx, protected.len());
    // -- refusal: one shared tail names the value as PHP does (`array`, `null`, the object's
    // class, `Closure`, ...) and throws the TypeError --
    ctx.emitter.label(&l_refuse);
    if owned {
        // A marked owned temporary is published as an unwind owner, so the unwinder releases
        // it after the TypeError is raised (its destructor then chains that TypeError).
        super::scalar_param_guard::emit_link_operand_owners(ctx, &inst.operands[..1])?;
    }
    let null_label = ctx.next_label("ret_boundary_int_null");
    super::scalar_param_guard::emit_rejected_type_name(ctx, input, &null_label)?;
    super::scalar_param_guard::emit_throw_with_name(ctx, &prefix, " returned", &[], false)?;
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Moves raw double bits from a general-purpose register into the float-result register.
pub(in crate::codegen::lower_inst) fn emit_float_bits_to_float_result(ctx: &mut FunctionContext<'_>, bits_reg: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("fmov d0, {}", bits_reg));         // reinterpret the boxed payload as a double
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("movq xmm0, {}", bits_reg));       // reinterpret the boxed payload as a double
        }
    }
}

/// Truncates the double in the float-result register into the int-result register when it
/// fits a PHP `int`, or jumps to `fail_label`. The fit test is `ZEND_DOUBLE_FITS_LONG`'s:
/// ordered (not NaN), `< 2^63`, and `>= -2^63` — `-2^63` itself is representable.
pub(in crate::codegen::lower_inst) fn emit_float_result_fits_i64_or_jump(
    ctx: &mut FunctionContext<'_>,
    fail_label: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("fcmp d0, d0");                             // NaN compares unordered with itself
            ctx.emitter.instruction(&format!("b.vs {}", fail_label));           // NaN never fits an int boundary
            abi::emit_load_int_immediate(ctx.emitter, "x9", F64_TWO_POW_63_BITS);
            ctx.emitter.instruction("fmov d1, x9");                             // materialize (double)2^63 without a data load
            ctx.emitter.instruction("fcmp d0, d1");                             // compare against the exclusive upper bound
            ctx.emitter.instruction(&format!("b.ge {}", fail_label));           // d >= 2^63 exceeds PHP_INT_MAX
            abi::emit_load_int_immediate(ctx.emitter, "x9", F64_NEG_TWO_POW_63_BITS);
            ctx.emitter.instruction("fmov d1, x9");                             // materialize (double)-2^63
            ctx.emitter.instruction("fcmp d0, d1");                             // compare against the inclusive lower bound
            ctx.emitter.instruction(&format!("b.lt {}", fail_label));           // d < -2^63 is below PHP_INT_MIN
            ctx.emitter.instruction("fcvtzs x0, d0");                           // in-range: exact truncation toward zero
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("ucomisd xmm0, xmm0");                      // NaN compares unordered with itself
            ctx.emitter.instruction(&format!("jp {}", fail_label));             // NaN never fits an int boundary
            abi::emit_load_int_immediate(ctx.emitter, "r10", F64_TWO_POW_63_BITS);
            ctx.emitter.instruction("movq xmm1, r10");                          // materialize (double)2^63 without a data load
            ctx.emitter.instruction("ucomisd xmm0, xmm1");                      // compare against the exclusive upper bound
            ctx.emitter.instruction(&format!("jae {}", fail_label));            // d >= 2^63 exceeds PHP_INT_MAX
            abi::emit_load_int_immediate(ctx.emitter, "r10", F64_NEG_TWO_POW_63_BITS);
            ctx.emitter.instruction("movq xmm1, r10");                          // materialize (double)-2^63
            ctx.emitter.instruction("ucomisd xmm0, xmm1");                      // compare against the inclusive lower bound
            ctx.emitter.instruction(&format!("jb {}", fail_label));             // d < -2^63 is below PHP_INT_MIN
            ctx.emitter.instruction("cvttsd2si rax, xmm0");                     // in-range: exact truncation toward zero
        }
    }
}

/// Lowers `Op::PropertyBoundaryCheckedToInt` and `Op::TypedLocalCheckedToInt`: narrows a
/// checked add/sub/mul result stored into a DECLARED `int` property, or into a declared `int`
/// local or `array<int>` local element. The operand only ever holds an int or the float its
/// overflow promoted, so an int forwards. A property applies PHP's coercive rule: a float inside
/// `[-2^63, 2^63)` truncates (such a float is always integral, so PHP emits no precision
/// deprecation) and every other float throws. A typed local carries an `IntBoundary`: a
/// coercive one binds like the property, a strict one (`declare(strict_types=1)`, or an
/// `array<int>` element) throws for every float. The `TypeError` text is the complete message.
/// Any other runtime tag cannot reach this op; it fails closed through the same throw.
///
/// Unlike the guard on a boxed store, this op only READS the cell and forwards a raw word, so
/// the frame-cell planner may keep the checked producer out of the heap entirely.
pub(in crate::codegen::lower_inst) fn lower_property_boundary_checked_to_int(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let op_name = inst.op.name();
    let input = *inst.operands.first().ok_or_else(|| {
        CodegenIrError::unsupported(format!("{op_name} without operand"))
    })?;
    let (data_id, strict) = match inst.immediate {
        Some(crate::ir::Immediate::Data(data_id)) => (data_id, false),
        Some(crate::ir::Immediate::IntBoundary(boundary)) => (boundary.message, boundary.strict),
        _ => {
            return Err(CodegenIrError::unsupported(format!(
                "{op_name} without a TypeError message"
            )));
        }
    };
    let encoded = ctx
        .module
        .data
        .strings
        .get(data_id.as_raw() as usize)
        .cloned()
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data_id.as_raw()))?;
    // A marked operand is an owned temporary the lowering releases after this op; the refusal
    // never reaches that release, so it publishes the cell as an unwind owner instead. As for
    // the return boundary, a frame-local numeric cell (`stack_numeric`) owns no heap storage.
    let (message, owned) = match encoded.strip_prefix(crate::ir::RETURN_INT_RELEASE_ON_REFUSAL) {
        Some(message) => (
            message.to_string(),
            ctx.value_ownership(input)?.may_require_release()
                && !crate::codegen::stack_numeric::is_stack_value(
                    ctx.function,
                    &ctx.numeric_cell_offsets,
                    input,
                ),
        ),
        None => (encoded, false),
    };
    let done = ctx.next_label("prop_boundary_int_done");
    let l_fail = ctx.next_label("prop_boundary_int_fail");
    let loaded_ty = ctx.load_value_to_result(input)?.codegen_repr();
    match loaded_ty {
        // Constant folding can leave the raw integer word behind; nothing to verify.
        PhpType::Int | PhpType::Bool => return store_if_result(ctx, inst),
        // A folded overflow leaves a raw F64 in the float-result register.
        PhpType::Float if strict => abi::emit_jump(ctx.emitter, &l_fail),
        PhpType::Float => emit_float_result_fits_i64_or_jump(ctx, &l_fail),
        _ => {
            // `__rt_mixed_unbox` returns the tag in the int-result register and the payload
            // in a target-specific register (AArch64: x1; x86_64: rdi).
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            let tag_reg = abi::int_result_reg(ctx.emitter);
            let lo_reg = match ctx.emitter.target.arch {
                Arch::AArch64 => "x1",
                Arch::X86_64 => "rdi",
            };
            let l_int = ctx.next_label("prop_boundary_int_int");
            emit_mixed_tag_branch(ctx, tag_reg, elephc_memoir::ValueTag::INT, &l_int);
            if strict {
                abi::emit_jump(ctx.emitter, &l_fail);
            } else {
                let l_float = ctx.next_label("prop_boundary_int_float");
                emit_mixed_tag_branch(ctx, tag_reg, elephc_memoir::ValueTag::FLOAT, &l_float);
                abi::emit_jump(ctx.emitter, &l_fail);
                ctx.emitter.label(&l_float);
                emit_float_bits_to_float_result(ctx, lo_reg);
                emit_float_result_fits_i64_or_jump(ctx, &l_fail);
                abi::emit_jump(ctx.emitter, &done);
            }
            ctx.emitter.label(&l_int);
            emit_move_reg(ctx, tag_reg, lo_reg);
        }
    }
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&l_fail);
    if owned && loaded_ty != PhpType::Float {
        super::scalar_param_guard::emit_link_operand_owners(ctx, &inst.operands[..1])?;
    }
    super::exceptions::emit_type_error(ctx, &message);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// The scalar a fixed-layout field narrowing produces from a boxed `Mixed` value.
///
/// Packed class fields and extern struct fields reached through `ptr<T>` store raw bits, so a
/// value lowering still carries boxed is narrowed before the store: the tags the field can
/// hold pass, and every other one throws a catchable `TypeError`. `int` fields keep their own
/// `Op::PackedFieldMixedToInt` lowering.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::codegen::lower_inst) enum FixedFieldScalar {
    /// A `float` or `f32` field: a float passes and an int widens to the nearest double, the
    /// conversion PHP applies to an int written to a float.
    Float,
    /// A `bool` field: only a bool passes.
    Bool,
}

/// The runtime tags `__rt_mixed_unbox` reports and the word a refused one names in the
/// `TypeError`. Tag 7 (nested) is peeled by the helper; a tag outside the table is an object.
const FIXED_FIELD_TAGS: [(elephc_memoir::ValueTag, &str); 9] = [
    (elephc_memoir::ValueTag::INT, "int given"),
    (elephc_memoir::ValueTag::STRING, "string given"),
    (elephc_memoir::ValueTag::FLOAT, "float given"),
    (elephc_memoir::ValueTag::BOOL, "bool given"),
    (elephc_memoir::ValueTag::INDEXED_ARRAY, "array given"),
    (elephc_memoir::ValueTag::ASSOC_ARRAY, "array given"),
    (elephc_memoir::ValueTag::NULL, "null given"),
    (elephc_memoir::ValueTag::RESOURCE, "resource given"),
    (elephc_memoir::ValueTag::CALLABLE, "Closure given"),
];

/// Lowers `Op::PackedFieldMixedToFloat` and `Op::PackedFieldMixedToBool`: narrows a boxed
/// `Mixed` value to the raw payload a fixed-layout field of `target` stores, or throws a
/// catchable `TypeError` built from the message prefix plus the runtime type word.
///
/// Like `PackedFieldMixedToInt`, the op is total over every post-fold representation of its
/// operand: constant folding runs after lowering and can retype the boxed operand to a raw
/// scalar under the op, and unboxing a raw scalar as a cell pointer would crash.
pub(in crate::codegen::lower_inst) fn lower_fixed_field_mixed_narrowing(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: FixedFieldScalar,
) -> Result<()> {
    let op_name = inst.op.name();
    let input = *inst.operands.first().ok_or_else(|| {
        CodegenIrError::unsupported(format!("{} without operand", op_name))
    })?;
    let Some(crate::ir::Immediate::Data(data_id)) = inst.immediate else {
        return Err(CodegenIrError::unsupported(format!(
            "{} without a TypeError message prefix",
            op_name
        )));
    };
    let (prefix_label, prefix_len) = ctx.intern_string_data(data_id)?;
    let loaded_ty = ctx.load_value_to_result(input)?.codegen_repr();
    if loaded_ty != PhpType::Mixed {
        emit_raw_fixed_field_narrowing(ctx, target, &loaded_ty, &prefix_label, prefix_len)?;
        return store_if_result(ctx, inst);
    }
    // Unbox the cell: the tag comes back in the int-result register and the payload low word
    // in the target's unbox payload register.
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let tag_reg = abi::int_result_reg(ctx.emitter);
    let payload_reg = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
    let done = ctx.next_label("fixed_field_narrow_done");
    let arms: Vec<(elephc_memoir::ValueTag, &str, String)> = FIXED_FIELD_TAGS
        .iter()
        .map(|&(tag, refused)| (tag, refused, ctx.next_label("fixed_field_narrow_tag")))
        .collect();
    for (tag, _, label) in &arms {
        emit_mixed_tag_branch(ctx, tag_reg, *tag, label);
    }
    // Any other tag is an object-like value; every refusing arm throws and never falls through.
    emit_throw_int_arg_type_error(ctx, &prefix_label, prefix_len, "object given");
    for (tag, refused, label) in &arms {
        ctx.emitter.label(label);
        if emit_accepted_fixed_field_payload(ctx, target, *tag, payload_reg) {
            abi::emit_jump(ctx.emitter, &done);
        } else {
            emit_throw_int_arg_type_error(ctx, &prefix_label, prefix_len, refused);
        }
    }
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Moves the payload of an accepted runtime tag into the result register `target` stores from
/// and returns `true`, or emits nothing and returns `false` when the field refuses the tag.
fn emit_accepted_fixed_field_payload(
    ctx: &mut FunctionContext<'_>,
    target: FixedFieldScalar,
    tag: elephc_memoir::ValueTag,
    payload_reg: &str,
) -> bool {
    let result_reg = abi::int_result_reg(ctx.emitter);
    match (target, tag) {
        // A float's payload is its IEEE-754 bit pattern.
        (FixedFieldScalar::Float, elephc_memoir::ValueTag::FLOAT) => {
            emit_float_bits_to_float_result(ctx, payload_reg)
        }
        // An int widens to the nearest double, as PHP converts an int stored to a float.
        (FixedFieldScalar::Float, elephc_memoir::ValueTag::INT) => {
            emit_move_reg(ctx, result_reg, payload_reg);
            abi::emit_int_result_to_float_result(ctx.emitter);
        }
        // A bool's payload is already the 0 or 1 the field stores.
        (FixedFieldScalar::Bool, elephc_memoir::ValueTag::BOOL) => {
            emit_move_reg(ctx, result_reg, payload_reg)
        }
        _ => return false,
    }
    true
}

/// Narrows an operand constant folding already unboxed, giving a raw scalar the answer the
/// boxed path gives its runtime tag: the field's own type passes, an int widens into a float
/// field, and any other scalar throws the same `TypeError`.
fn emit_raw_fixed_field_narrowing(
    ctx: &mut FunctionContext<'_>,
    target: FixedFieldScalar,
    loaded_ty: &PhpType,
    prefix_label: &str,
    prefix_len: usize,
) -> Result<()> {
    match (target, loaded_ty) {
        (FixedFieldScalar::Float, PhpType::Float) | (FixedFieldScalar::Bool, PhpType::Bool) => {
            return Ok(());
        }
        (FixedFieldScalar::Float, PhpType::Int) => {
            abi::emit_int_result_to_float_result(ctx.emitter);
            return Ok(());
        }
        _ => {}
    }
    let refused = match loaded_ty {
        PhpType::Int => "int given",
        PhpType::Float => "float given",
        PhpType::Bool => "bool given",
        PhpType::Str => "string given",
        PhpType::Void => "null given",
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "fixed-layout field narrowing of raw PHP type {:?}",
                other
            )));
        }
    };
    emit_throw_int_arg_type_error(ctx, prefix_label, prefix_len, refused);
    Ok(())
}
