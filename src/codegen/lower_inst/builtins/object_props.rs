//! Purpose:
//! Lowers the four internal `__elephc_object_*` introspection builtins the injected
//! `var_export` prelude uses to walk an object: `__elephc_object_is_enum`,
//! `__elephc_object_prop_count`, `__elephc_object_prop_name` and
//! `__elephc_object_prop_value`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::runtime_functions` dispatch, through
//!   the `RuntimeFnId::ElephcObject*` targets declared by the builtin registry.
//!
//! Key details:
//! - Every one of them starts by materializing a RAW OBJECT POINTER (or 0) in the
//!   integer result register, so the runtime helpers never have to know whether the
//!   caller had a statically typed object or a boxed `Mixed`. `Mixed` operands are
//!   unboxed here and a non-object payload collapses to 0, which each helper
//!   already treats as "no object".
//! - The helpers themselves live in
//!   `codegen_support::runtime::objects::{enum_debug, export_props}` and read the
//!   same `_class_prop_desc_*` rows `print_r` and `var_dump` walk.
//! - There is no target-specific behavior beyond register naming; both supported
//!   architectures go through the same sequence.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::codegen::Result;
use crate::ir::{Instruction, ValueId};
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use super::{expect_operand, store_if_result};

/// Lowers `__elephc_object_is_enum(value)` to a bounded per-class table probe.
///
/// Returns PHP `true` only for an instance whose class is an enum; a non-object
/// value, a null instance and an unknown class id all report `false`.
pub(crate) fn lower_object_is_enum(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_object_is_enum", 1)?;
    ctx.emitter.blank();
    ctx.emitter.comment("__elephc_object_is_enum()");
    emit_object_pointer_from_operand(ctx, expect_operand(inst, 0)?)?;
    let skip_label = ctx.next_label("obj_is_enum_not_object");
    let done_label = ctx.next_label("obj_is_enum_done");
    emit_branch_if_result_zero(ctx, &skip_label);
    emit_object_argument(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_obj_enum_kind");
    // The kind is 0 for a plain class and 1/2/3 for a pure / int-backed /
    // string-backed enum, so PHP's boolean is "kind is non-zero".
    emit_normalize_result_to_bool(ctx);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&skip_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_object_forget_handle(value)`: returns the object's PHP handle to the
/// pool through `__rt_object_handle_release` (a non-object is a no-op), then yields `true`.
pub(crate) fn lower_object_forget_handle(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_object_forget_handle", 1)?;
    ctx.emitter.blank();
    ctx.emitter.comment("__elephc_object_forget_handle()");
    emit_object_pointer_from_operand(ctx, expect_operand(inst, 0)?)?;
    let skip_label = ctx.next_label("obj_forget_handle_not_object");
    emit_branch_if_result_zero(ctx, &skip_label);
    emit_object_argument(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_object_handle_release");
    ctx.emitter.label(&skip_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_object_prop_count(value)` to `__rt_obj_prop_count`.
///
/// A non-object operand reaches the helper as a null pointer, which reports 0.
pub(crate) fn lower_object_prop_count(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_object_prop_count", 1)?;
    ctx.emitter.blank();
    ctx.emitter.comment("__elephc_object_prop_count()");
    emit_object_pointer_from_operand(ctx, expect_operand(inst, 0)?)?;
    emit_object_argument(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_obj_prop_count");
    store_if_result(ctx, inst)
}

/// Moves a materialized object result into the runtime helper's first argument register.
fn emit_object_argument(ctx: &mut FunctionContext<'_>) {
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the object through the helper's SysV argument register
    }
}

/// Lowers `__elephc_object_prop_name(value, index)` to `__rt_obj_prop_name`.
///
/// The result is the platform string result pair; an absent or uninitialized
/// property yields a zero-length string.
pub(crate) fn lower_object_prop_name(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_object_prop_name", 2)?;
    ctx.emitter.blank();
    ctx.emitter.comment("__elephc_object_prop_name()");
    emit_object_and_index_arguments(ctx, inst)?;
    abi::emit_call_label(ctx.emitter, "__rt_obj_prop_name");
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_object_prop_value(value, index)` to `__rt_obj_prop_value`.
///
/// The helper always returns a freshly allocated Mixed cell (boxed PHP null when
/// there is no such property), matching the `Fresh` ownership the registry
/// declares for this target.
pub(crate) fn lower_object_prop_value(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_object_prop_value", 2)?;
    ctx.emitter.blank();
    ctx.emitter.comment("__elephc_object_prop_value()");
    emit_object_and_index_arguments(ctx, inst)?;
    abi::emit_call_label(ctx.emitter, "__rt_obj_prop_value");
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_unserialize_store_property(object, key, value)` to the decoder's
/// `__rt_obj_store_prop` helper.
///
/// A non-object operand reports `false` without calling the helper. The value is
/// coerced to an owned `Mixed` box first, then handed to the property store, which
/// applies the same mangled-key, visibility and declared-type checks as ordinary
/// unserialize injection.
pub(crate) fn lower_unserialize_store_property(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_unserialize_store_property", 3)?;
    ctx.emitter.blank();
    ctx.emitter.comment("__elephc_unserialize_store_property()");
    let object = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let value = expect_operand(inst, 2)?;
    let missing = ctx.next_label("unser_store_property_not_object");
    let done = ctx.next_label("unser_store_property_done");
    let arm = ctx.emitter.target.arch == Arch::AArch64;
    emit_object_pointer_from_operand(ctx, object)?;
    emit_branch_if_result_zero(ctx, &missing);
    if arm {
        abi::emit_push_reg(ctx.emitter, "x0");
        ctx.load_string_value_to_regs(key, "x1", "x2")?;
        abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
        let loaded = ctx.load_value_to_result(value)?;
        super::super::coerce_loaded_local_to_result_type(ctx, &loaded, &PhpType::Mixed)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");                  // detach the value from the caller's $data hash
        ctx.emitter.instruction("mov x3, x0");                                  // bridge arg 3 = owned boxed value
        abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");                        // restore the key pointer and length
        abi::emit_pop_reg(ctx.emitter, "x0");                                   // restore the object receiver
        abi::emit_call_label(ctx.emitter, "__rt_obj_store_prop");
        abi::emit_load_int_immediate(ctx.emitter, "x0", 1);
    } else {
        abi::emit_push_reg(ctx.emitter, "rax");
        ctx.load_string_value_to_regs(key, "rsi", "rdx")?;
        abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
        let loaded = ctx.load_value_to_result(value)?;
        super::super::coerce_loaded_local_to_result_type(ctx, &loaded, &PhpType::Mixed)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");                  // detach the value from the caller's $data hash
        ctx.emitter.instruction("mov rcx, rax");                                // bridge arg 3 = owned boxed value
        abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");                      // restore the key pointer and length
        abi::emit_pop_reg(ctx.emitter, "rdi");                                  // restore the object receiver
        abi::emit_call_label(ctx.emitter, "__rt_obj_store_prop");
        abi::emit_load_int_immediate(ctx.emitter, "rax", 1);
    }
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&missing);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Populates a newly allocated row in its own class scope, before the constructor runs.
/// Fields without a matching non-public slot use ordinary writes unless the row
/// has the propertyless, setter-free layout to which PHP attaches the field hash.
pub(crate) fn lower_pgsql_hydrate_property(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "__elephc_pg_hydrate_property", 4)?;
    let object = expect_operand(inst, 0)?;
    let name = expect_operand(inst, 1)?;
    let value = expect_operand(inst, 2)?;
    let direct = expect_operand(inst, 3)?;
    let fallback = ctx.next_label("pgsql_hydrate_normal_write");
    let stored = ctx.next_label("pgsql_hydrate_stored");
    let done = ctx.next_label("pgsql_hydrate_done");
    emit_object_pointer_from_operand(ctx, object)?;
    emit_branch_if_result_zero(ctx, &fallback);
    super::super::objects::emit_pgsql_scoped_property_store(ctx, inst, name, value, &stored)?;
    ctx.load_value_to_result(direct)?;
    emit_branch_if_result_zero(ctx, &fallback);
    emit_object_pointer_from_operand(ctx, object)?;

    // Payloads contain one class-id word, 16 bytes per declared field, and
    // an optional hash word. Exactly 16 bytes is the propertyless hash layout.
    let target = ctx.emitter.target;
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // read the receiver's physical class id
            abi::emit_symbol_address(ctx.emitter, "x10", "_class_gc_desc_count");
            ctx.emitter.instruction("ldr x10, [x10]");                          // read the class table extent
            ctx.emitter.instruction("cmp x9, x10");                             // identify dynamic or unregistered class ids
            ctx.emitter.instruction(&format!("b.hs {fallback}"));               // route unknown layouts through the normal property handler
            abi::emit_symbol_address(ctx.emitter, "x10", "_class_object_payload_sizes");
            ctx.emitter.instruction("ldr x10, [x10, x9, lsl #3]");              // look up the payload size of this class
            ctx.emitter.instruction("cmp x10, #16");                            // a class-id word and a dynamic-hash word are required
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // read the receiver's physical class id
            abi::emit_symbol_address(ctx.emitter, "r11", "_class_gc_desc_count");
            ctx.emitter.instruction("cmp r10, QWORD PTR [r11]");                // compare the class id against the table extent
            ctx.emitter.instruction(&format!("jae {fallback}"));                // route unknown layouts through the normal property handler
            abi::emit_symbol_address(ctx.emitter, "r11", "_class_object_payload_sizes");
            ctx.emitter.instruction("cmp QWORD PTR [r11 + r10*8], 16");         // a class-id word and a dynamic-hash word are required
        }
    }
    abi::emit_branch_if_not_equal_wide(ctx.emitter, &fallback);

    let result = abi::int_result_reg(ctx.emitter);
    let object_arg = abi::int_arg_reg_name(target, 0);
    let key_arg = abi::int_arg_reg_name(target, 1);
    let length_arg = abi::int_arg_reg_name(target, 2);
    let value_arg = abi::int_arg_reg_name(target, 3);
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_string_value_to_regs(name, key_arg, length_arg)?;
    abi::emit_push_reg_pair(ctx.emitter, key_arg, length_arg);
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    if matches!(value_ty, PhpType::Mixed | PhpType::Union(_)) {
        ctx.load_value_to_result(value)?;
        // A builtin operand is borrowed. The property keeps its own copy after
        // the result row and the foreach variable release their cells.
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
    } else {
        super::super::objects::materialize_dynamic_property_mixed_value(ctx, value, &value_ty)?;
    }
    abi::emit_reg_move(ctx.emitter, value_arg, result);
    abi::emit_pop_reg_pair(ctx.emitter, key_arg, length_arg);
    abi::emit_pop_reg(ctx.emitter, object_arg);
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_set");
    ctx.emitter.label(&stored);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&fallback);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Materializes the object pointer in the first argument register and the property
/// index in the second, evaluating the index FIRST so the object pointer is not
/// clobbered by the index load.
fn emit_object_and_index_arguments(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let index = expect_operand(inst, 1)?;
    let index_reg = abi::secondary_scratch_reg(ctx.emitter);
    let index_type = ctx.load_value_to_result(index)?;
    super::super::coerce_loaded_local_to_result_type(ctx, &index_type, &PhpType::Int)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    emit_object_pointer_from_operand(ctx, expect_operand(inst, 0)?)?;
    abi::emit_pop_reg(ctx.emitter, index_reg);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("mov x1, {}", index_reg));                // property index → second helper argument
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // object pointer → SysV first argument register
            ctx.emitter
                .instruction(&format!("mov rsi, {}", index_reg));               // property index → SysV second argument register
        }
    }
    Ok(())
}

/// Leaves a raw object pointer (or 0) in the integer result register.
///
/// A statically typed object operand is already a pointer. A `Mixed` operand is
/// unboxed and only a tag-6 payload survives; every other shape — including PHP
/// null — collapses to 0, which the runtime helpers read as "no object".
pub(super) fn emit_object_pointer_from_operand(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
) -> Result<()> {
    let loaded = ctx.load_value_to_result(value)?.codegen_repr();
    match loaded {
        PhpType::Object(_) => Ok(()),
        PhpType::Mixed | PhpType::Union(_) => {
            let not_object = ctx.next_label("obj_props_not_object");
            let done = ctx.next_label("obj_props_unboxed");
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("cmp x0, #6");                      // only a boxed object payload carries properties
                    ctx.emitter
                        .instruction(&format!("b.ne {}", not_object));          // every other Mixed shape reports "no object"
                    ctx.emitter.instruction("mov x0, x1");                      // unboxed object pointer → integer result register
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("cmp rax, 6");                      // only a boxed object payload carries properties
                    ctx.emitter
                        .instruction(&format!("jne {}", not_object));           // every other Mixed shape reports "no object"
                    ctx.emitter.instruction("mov rax, rdi");                    // unboxed object pointer → integer result register
                }
            }
            abi::emit_jump(ctx.emitter, &done);
            ctx.emitter.label(&not_object);
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            ctx.emitter.label(&done);
            Ok(())
        }
        _ => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            Ok(())
        }
    }
}

/// Branches to `label` when the integer result register holds zero.
fn emit_branch_if_result_zero(ctx: &mut FunctionContext<'_>, label: &str) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cbz {}, {}", result_reg, label));        // a null object pointer takes the caller's empty path
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("test {}, {}", result_reg, result_reg));  // is the object pointer zero?
            ctx.emitter.instruction(&format!("jz {}", label));                  // a null object pointer takes the caller's empty path
        }
    }
}

/// Collapses a non-zero integer result to PHP `true` (1) and zero to `false` (0).
fn emit_normalize_result_to_bool(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // compare the enum kind against zero
            ctx.emitter.instruction("cset x0, ne");                             // any non-zero enum kind is PHP true
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // compare the enum kind against zero
            ctx.emitter.instruction("setne al");                                // any non-zero enum kind is PHP true
            ctx.emitter.instruction("movzx rax, al");                           // widen the boolean to the full result register
        }
    }
}
