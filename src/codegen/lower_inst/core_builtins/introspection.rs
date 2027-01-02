//! Purpose:
//! Materializes AOT Core function and include inventories from compiler metadata.
//!
//! Called from:
//! - `super::lower_core_builtin()` for declaration and extension introspection.
//!
//! Key details:
//! - Internal and user function lists are derived independently and de-duplicated.
//! - Included-file order comes from the compile-time resolver and autoload manifest.

use std::collections::HashSet;

use elephc_builtin_contract::{aot_support, contracts, BackendSupport, BuiltinKind};

use crate::codegen::platform::Arch;
use crate::codegen::{abi, emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed};
use crate::ir::Instruction;
use crate::names::php_symbol_key;
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use crate::codegen::{CodegenIrError, Result};
use crate::codegen_support::data_section::DataWord;

/// Returns whether the sodium prelude's hidden helpers are present in this module.
fn sodium_surface_is_linked(ctx: &FunctionContext<'_>) -> bool {
    ctx.module
        .functions
        .iter()
        .any(|function| function.name.starts_with("__elephc_sodium_"))
}

/// Returns the canonical functions exposed by the Core extension or PHP false.
pub(super) fn lower_get_extension_funcs(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let extension = super::expect_operand(inst, 0)?;
    let pgsql = crate::codegen::linked_extensions().iter().any(|name| name == "pgsql").then(|| {
        let profile = crate::codegen::compile_php_version();
        elephc_builtin_contract::pgsql_functions().iter().filter(|c| c.since.is_none_or(|min| min <= profile)).map(|c| c.name).collect::<Vec<_>>()
    });
    if let Some(name) = crate::codegen::lower_inst::builtins::maybe_const_string_operand(ctx, extension)? {
        if name.eq_ignore_ascii_case("core") {
            emit_boxed_static_string_array(ctx, elephc_builtin_contract::CORE_FUNCTION_NAMES)?;
        } else if name.eq_ignore_ascii_case("sodium") && sodium_surface_is_linked(ctx) {
            emit_boxed_static_string_array(ctx, elephc_builtin_contract::SODIUM_FUNCTIONS)?;
        } else if let Some(names) = pgsql.as_ref().filter(|_| name.eq_ignore_ascii_case("pgsql")) {
            emit_boxed_static_string_array(ctx, names)?;
        } else {
            emit_boxed_false(ctx);
        }
        return Ok(());
    }

    if ctx.value_php_type(extension)?.codegen_repr() != PhpType::Str {
        return Err(CodegenIrError::unsupported(
            "get_extension_funcs with non-string dynamic extension name",
        ));
    }
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(extension, ptr_reg, len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    let core_matched = ctx.next_label("get_extension_funcs_core");
    let sodium_matched = ctx.next_label("get_extension_funcs_sodium");
    let done = ctx.next_label("get_extension_funcs_done");
    crate::codegen::lower_inst::builtins::emit_branch_if_saved_string_matches_ci(
        ctx,
        b"Core",
        &core_matched,
    );
    if sodium_surface_is_linked(ctx) {
        crate::codegen::lower_inst::builtins::emit_branch_if_saved_string_matches_ci(
            ctx,
            b"sodium",
            &sodium_matched,
        );
    }
    let pgsql_label = ctx.next_label("get_extension_funcs_pgsql");
    if pgsql.is_some() {
        crate::codegen::lower_inst::builtins::emit_branch_if_saved_string_matches_ci(ctx, b"pgsql", &pgsql_label);
    }
    emit_boxed_false(ctx);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&core_matched);
    emit_boxed_static_string_array(ctx, elephc_builtin_contract::CORE_FUNCTION_NAMES)?;
    abi::emit_jump(ctx.emitter, &done);
    if sodium_surface_is_linked(ctx) {
        ctx.emitter.label(&sodium_matched);
        emit_boxed_static_string_array(ctx, elephc_builtin_contract::SODIUM_FUNCTIONS)?;
    }
    if let Some(names) = pgsql {
        abi::emit_jump(ctx.emitter, &done);
        ctx.emitter.label(&pgsql_label);
        emit_boxed_static_string_array(ctx, &names)?;
    }
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// Returns every canonical PHP file compiled into this AOT module.
pub(super) fn lower_get_included_files(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let mut names = ctx.module.included_files.clone();
    if names.is_empty() {
        if let Some(source_path) = &ctx.module.source_path {
            names.push(source_path.clone());
        }
    }
    crate::codegen::lower_inst::builtins::types::emit_string_array(ctx, &names)
}

/// Builds PHP's `internal` and `user` inventories after validating the accepted flag operand.
pub(super) fn lower_get_defined_functions(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let _exclude_disabled = super::expect_operand(inst, 0)?;
    let mut internal = internal_function_names();
    let internal_keys = internal
        .iter()
        .map(|name| php_symbol_key(name.trim_start_matches('\\')))
        .collect::<HashSet<_>>();
    let groups = crate::ir::function_variants::collect_dispatch_groups(ctx.module);
    let variant_keys = groups
        .iter()
        .flat_map(|group| group.variants.iter())
        .map(|name| php_symbol_key(name.trim_start_matches('\\')))
        .collect::<HashSet<_>>();
    let mut user = ctx
        .module
        .functions
        .iter()
        .filter(|function| !function.flags.is_synthetic && !function.flags.is_main)
        .filter(|function| {
            let key = php_symbol_key(function.name.trim_start_matches('\\'));
            !internal_keys.contains(&key)
                && !variant_keys.contains(&key)
                && !key.starts_with("__elephc")
        })
        .map(|function| php_symbol_key(function.name.trim_start_matches('\\')))
        .collect::<Vec<_>>();
    user.extend(
        groups
            .into_iter()
            .map(|group| php_symbol_key(group.name.trim_start_matches('\\'))),
    );
    sort_php_function_names(&mut internal);
    sort_php_function_names(&mut user);
    emit_defined_functions_hash(ctx, &internal, &user)
}

/// Returns every PHP-visible function-like contract available to AOT callers.
fn internal_function_names() -> Vec<String> {
    contracts()
        .iter()
        .filter(|contract| !contract.internal && !contract.extension)
        .filter(|contract| {
            matches!(contract.kind, BuiltinKind::Function | BuiltinKind::PreludeProvided)
                || matches!(contract.name, "die" | "exit")
        })
        .filter(|contract| matches!(aot_support(contract), BackendSupport::Implemented(_)))
        .map(|contract| contract.name.to_string())
        .collect()
}

/// Sorts names by PHP's case-insensitive symbol key and removes duplicate aliases.
fn sort_php_function_names(names: &mut Vec<String>) {
    names.sort_by_key(|name| php_symbol_key(name.trim_start_matches('\\')));
    names.dedup_by(|left, right| {
        php_symbol_key(left.trim_start_matches('\\'))
            == php_symbol_key(right.trim_start_matches('\\'))
    });
}

/// Allocates and boxes an indexed array containing owned copies of static strings.
fn emit_boxed_static_string_array(
    ctx: &mut FunctionContext<'_>,
    names: &[&str],
) -> Result<()> {
    let owned = names.iter().map(|name| (*name).to_string()).collect::<Vec<_>>();
    emit_boxed_string_array(ctx, &owned)
}

/// Allocates and boxes an indexed string array.
fn emit_boxed_string_array(ctx: &mut FunctionContext<'_>, names: &[String]) -> Result<()> {
    crate::codegen::lower_inst::builtins::types::emit_string_array(ctx, names)?;
    emit_box_current_owned_value_as_mixed(
        ctx.emitter,
        &PhpType::Array(Box::new(PhpType::Str)),
    );
    Ok(())
}

/// Boxes PHP false as a Mixed result.
fn emit_boxed_false(ctx: &mut FunctionContext<'_>) {
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
}

/// Builds the two-key associative array returned by `get_defined_functions()`.
fn emit_defined_functions_hash(
    ctx: &mut FunctionContext<'_>,
    internal: &[String],
    user: &[String],
) -> Result<()> {
    allocate_string_array_hash(ctx, 2);
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    crate::codegen::lower_inst::builtins::types::emit_string_array(ctx, internal)?;
    insert_string_array_hash_value(ctx, "internal");
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    crate::codegen::lower_inst::builtins::types::emit_string_array(ctx, user)?;
    crate::codegen::lower_inst::builtins::append_eval_inventory(ctx, false)?;
    insert_string_array_hash_value(ctx, "user");
    Ok(())
}

/// Allocates a string-keyed hash whose values are indexed string arrays.
fn allocate_string_array_hash(ctx: &mut FunctionContext<'_>, capacity: usize) {
    let value_tag = crate::codegen::runtime_value_tag(&PhpType::Array(Box::new(PhpType::Str)));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", capacity.max(1) as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x1", value_tag as i64);
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdi", capacity.max(1) as i64);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", value_tag as i64);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_new");
}

/// Inserts the current owned string array into the hash pointer saved on the stack.
fn insert_string_array_hash_value(ctx: &mut FunctionContext<'_>, key: &str) {
    let (key_label, key_len) = ctx.data.add_string(key.as_bytes());
    let value_tag = crate::codegen::runtime_value_tag(&PhpType::Array(Box::new(PhpType::Str)));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x3, x0");                              // pass the inventory array as the hash value
            ctx.emitter.instruction("mov x4, xzr");                             // indexed arrays do not use a high payload word
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_symbol_address(ctx.emitter, "x1", &key_label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", key_len as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x5", value_tag as i64);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rcx, rax");                            // pass the inventory array as the hash value
            ctx.emitter.instruction("xor r8, r8");                              // indexed arrays do not use a high payload word
            abi::emit_pop_reg(ctx.emitter, "rdi");
            abi::emit_symbol_address(ctx.emitter, "rsi", &key_label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", key_len as i64);
            abi::emit_load_int_immediate(ctx.emitter, "r9", value_tag as i64);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
}

/// Lowers the reference-set identity of an array element selected by position.
pub(super) fn lower_array_reference_id(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let array = super::expect_operand(inst, 0)?;
    let position = super::expect_operand(inst, 1)?;
    let target = ctx.emitter.target;
    // The second load may clobber the first argument register, so the position waits on the stack.
    ctx.load_value_to_result(position)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    ctx.load_value_to_result(array)?;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), abi::int_result_reg(ctx.emitter));
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 1));
    abi::emit_call_label(ctx.emitter, "__rt_array_reference_id");
    Ok(())
}

/// Lowers the read of one fact of a boxed callable value into an owned Mixed cell.
pub(super) fn lower_closure_part(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let callable = super::expect_operand(inst, 0)?;
    let selector = super::expect_operand(inst, 1)?;
    let target = ctx.emitter.target;
    ctx.load_value_to_result(selector)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    ctx.load_value_to_result(callable)?;
    // The helper takes the cell where the unboxing helper does: in the result register.
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 1));
    abi::emit_call_label(ctx.emitter, "__rt_closure_part");
    Ok(())
}

/// Lowers the move of an exception to another line and trace.
pub(super) fn lower_place_throwable(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    for index in 0..4 {
        let ty = ctx.load_value_to_result(super::expect_operand(inst, index)?)?;
        // The runtime consumes the boxes of the text and of the frame.
        if index >= 2 {
            crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &ty);
        }
        abi::emit_push_reg(ctx.emitter, result);
    }
    for index in (0..4).rev() {
        abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, index));
    }
    abi::emit_call_label(ctx.emitter, "__rt_throwable_place");
    Ok(())
}

/// Lowers the read of one fact of a boxed coroutine into an owned Mixed cell.
pub(super) fn lower_coroutine_part(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let coroutine = super::expect_operand(inst, 0)?;
    let selector = super::expect_operand(inst, 1)?;
    let target = ctx.emitter.target;
    let mut rows = Vec::new();
    for wrapper in crate::codegen::block_emit::generator_wrappers(ctx.module)? {
        let (label, length) = ctx.data.add_string(wrapper.name.as_bytes());
        rows.extend([
            DataWord::Symbol(wrapper.entry),
            DataWord::Symbol(label),
            DataWord::U64(length as u64),
            wrapper.initial_frame.map_or(DataWord::U64(0), DataWord::Symbol),
        ]);
    }
    rows.push(DataWord::U64(0));
    let table = ctx.data.add_words(rows);
    ctx.load_value_to_result(selector)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    ctx.load_value_to_result(coroutine)?;
    // The helper takes the cell where the unboxing helper does: in the result register.
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 1));
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 2), &table);
    abi::emit_call_label(ctx.emitter, "__rt_coroutine_part");
    Ok(())
}
