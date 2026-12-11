//! Purpose:
//! Lowers the PHP `http_build_query` builtin onto its runtime walker.
//!
//! Called from:
//! - The HttpBuildQuery runtime-function dispatcher.
//!
//! Key details:
//! - `$data` reaches the walker as a borrowed tag/payload triple on the temporary stack, so
//!   an array of any layout, an object and a boxed value all arrive the same way. A boxed
//!   value that holds neither an array nor an object raises PHP's `TypeError`, which names
//!   the type it holds; the checker hook rejects every other static type.
//! - A null `$arg_separator` selects `&`, php-src's default `arg_separator.output`; an empty
//!   string is a separator of its own. The operand therefore stays boxed until this point.
//! - The walker streams into a buffer of its own, so the text is persisted here and the
//!   result is an owned string. It can raise the NAN coercion warning, so the call site is
//!   published first.

use super::*;
use crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL;
use crate::codegen_support::runtime::HTTP_QUERY_DEFAULT_SEPARATOR;

/// Runtime value tag of an object.
const OBJECT_TAG: i64 = 6;

/// Bytes of the borrowed `$data` triple on the temporary stack.
const BORROWED_BYTES: usize = 32;

/// Validates `$data`, stages the options and returns the walker's persisted text.
pub(crate) fn lower_http_build_query(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "http_build_query";
    if inst.operands.is_empty() || inst.operands.len() > 4 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 to 4 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let data = expect_operand(inst, 0)?;
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    match ctx.value_php_type(data)?.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => {
            let container = ctx.next_label("http_build_query_container");
            crate::codegen::lower_inst::call_operands::load_value_to_first_int_arg(ctx, data)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            emit_branch_if_tag(ctx, result, OBJECT_TAG, &container);
            ctx.load_value_to_result(data)?;
            super::mixed_array_argument_guard::emit_mixed_array_argument_guard(
                ctx,
                name,
                "#1 ($data)",
                result,
            )?;
            ctx.emitter.label(&container);
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_) => {}
        other => {
            return Err(CodegenIrError::invalid_module(format!(
                "{} expects an array, an object or a boxed value, got {:?}",
                name, other
            )));
        }
    }
    abi::emit_reserve_temporary_stack(ctx.emitter, BORROWED_BYTES);
    super::boxed_membership::store_borrowed_cell(ctx, data, 0)?;

    match inst.operands.get(1).copied() {
        Some(prefix) => {
            super::super::strings::load_value_as_string_to_regs(ctx, prefix, name, pointer, length)?
        }
        None => load_default_separator(ctx, 0),
    }
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    load_separator(ctx, inst.operands.get(2).copied(), name)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    match inst.operands.get(3).copied() {
        Some(encoding) => super::super::strings::load_as_int(ctx, encoding, name)?,
        None => abi::emit_load_int_immediate(ctx.emitter, result, 1),
    }
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 5), result);
    abi::emit_pop_reg_pair(ctx.emitter, abi::int_arg_reg_name(target, 3), abi::int_arg_reg_name(target, 4));
    abi::emit_pop_reg_pair(ctx.emitter, abi::int_arg_reg_name(target, 1), abi::int_arg_reg_name(target, 2));
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 0), 0);
    abi::emit_call_label(ctx.emitter, "__rt_http_build_query");
    abi::emit_release_temporary_stack(ctx.emitter, BORROWED_BYTES);
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    store_if_result(ctx, inst)
}

/// Loads the separator into the string result registers: the operand, or `&` when it is
/// omitted or null.
fn load_separator(ctx: &mut FunctionContext<'_>, separator: Option<ValueId>, name: &str) -> Result<()> {
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let Some(separator) = separator else {
        load_default_separator(ctx, HTTP_QUERY_DEFAULT_SEPARATOR.1.len());
        return Ok(());
    };
    match ctx.value_php_type(separator)?.codegen_repr() {
        PhpType::Void | PhpType::Never => {
            load_default_separator(ctx, HTTP_QUERY_DEFAULT_SEPARATOR.1.len());
        }
        PhpType::Mixed | PhpType::Union(_) => {
            let default = ctx.next_label("http_build_query_default_separator");
            let done = ctx.next_label("http_build_query_separator");
            crate::codegen::lower_inst::call_operands::load_value_to_first_int_arg(ctx, separator)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            emit_branch_if_tag(ctx, abi::int_result_reg(ctx.emitter), TAGGED_SCALAR_TAG_NULL, &default);
            super::super::strings::load_value_as_string_to_regs(ctx, separator, name, pointer, length)?;
            abi::emit_jump(ctx.emitter, &done);
            ctx.emitter.label(&default);
            load_default_separator(ctx, HTTP_QUERY_DEFAULT_SEPARATOR.1.len());
            ctx.emitter.label(&done);
        }
        _ => super::super::strings::load_value_as_string_to_regs(ctx, separator, name, pointer, length)?,
    }
    Ok(())
}

/// Loads the first `length` bytes of the default separator into the string result registers;
/// a zero length is the empty numeric prefix.
fn load_default_separator(ctx: &mut FunctionContext<'_>, length: usize) {
    let (pointer, length_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, pointer, HTTP_QUERY_DEFAULT_SEPARATOR.0);
    abi::emit_load_int_immediate(ctx.emitter, length_reg, length as i64);
}

/// Branches to `label` when `register` holds the runtime value tag `tag`.
fn emit_branch_if_tag(ctx: &mut FunctionContext<'_>, register: &str, tag: i64, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {register}, #{tag}"));        // is this the tag the caller asks about?
            ctx.emitter.instruction(&format!("b.eq {label}"));                  // take its arm
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {register}, {tag}"));         // is this the tag the caller asks about?
            ctx.emitter.instruction(&format!("je {label}"));                    // take its arm
        }
    }
}
