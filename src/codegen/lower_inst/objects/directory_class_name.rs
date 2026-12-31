//! Purpose:
//! Lowers the run-time tests that a dynamic class name names the internal `Directory`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_calls` for `RuntimeCallTarget::DirectoryClassName`
//!   and `RuntimeCallTarget::DirectoryRefuseNew`.
//!
//! Key details:
//! - php-src's `get_constructor` handler for `Directory` throws before `new $class(...)` evaluates
//!   an argument and before `ReflectionClass::newInstance*()` constructs anything, so EIR
//!   lowering asks one of these tests first.
//! - Only a string names a class here: any other value passes and keeps the diagnostic of the
//!   construction path. PHP drops one leading backslash from a class name.
//! - The name is read, never released: it stays owned by the construction that follows, and a
//!   refusal leaves it to the unwinder through the owner the construction registered.

use super::*;

/// Answers 1 when the operand is a string naming `Directory` or `\Directory` in any case, else 0.
pub(in crate::codegen::lower_inst) fn lower_directory_class_name(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let other_label = ctx.next_label("directory_class_name_other");
    let matched_label = ctx.next_label("directory_class_name_matched");
    let done_label = ctx.next_label("directory_class_name_done");
    let result_reg = abi::int_result_reg(ctx.emitter);
    emit_branch_if_directory_class_name(ctx, inst, &matched_label, &other_label)?;
    ctx.emitter.label(&matched_label);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 1);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&other_label);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Throws php-src's `Cannot directly construct Directory` `Error` at the instruction's line when
/// the operand names `Directory`, and falls through otherwise.
pub(in crate::codegen::lower_inst) fn lower_directory_refuse_new(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let refused_label = ctx.next_label("directory_new_refused");
    let accepted_label = ctx.next_label("directory_new_accepted");
    // PHP 8.0 to 8.4 allow `new Directory()`: no refusal is emitted under those profiles (#3282).
    if crate::types::checker::builtin_directory::directory_direct_construction_allowed() {
        ctx.emitter.label(&accepted_label);
        return Ok(());
    }
    emit_branch_if_directory_class_name(ctx, inst, &refused_label, &accepted_label)?;
    ctx.emitter.label(&refused_label);
    let location = ctx
        .module
        .source_path
        .clone()
        .map(|file| (file, inst.span.map_or(0, |span| span.line)));
    super::super::exceptions::emit_error_at(
        ctx,
        crate::types::checker::builtin_directory::CONSTRUCTION_ERROR,
        location,
    );
    ctx.emitter.label(&accepted_label);
    Ok(())
}

/// Jumps to `matched_label` when operand 0 is a string naming `Directory` or `\Directory` in any
/// case, and to `other_label` for any other value; the temporary stack is balanced on both.
fn emit_branch_if_directory_class_name(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    matched_label: &str,
    other_label: &str,
) -> Result<()> {
    let class_name_value = expect_operand(inst, 0)?;
    let compared_label = ctx.next_label("directory_class_name_compared");
    if !emit_generic_dynamic_new_class_string(ctx, class_name_value, other_label)? {
        abi::emit_jump(ctx.emitter, other_label);
        return Ok(());
    }
    abi::emit_push_result_value(ctx.emitter, &PhpType::Str);
    emit_branch_if_saved_class_string_matches(ctx, "Directory", &compared_label);
    emit_branch_if_saved_class_string_matches(ctx, "\\Directory", &compared_label);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    abi::emit_jump(ctx.emitter, other_label);
    ctx.emitter.label(&compared_label);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    abi::emit_jump(ctx.emitter, matched_label);
    Ok(())
}
