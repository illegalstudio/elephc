//! Purpose:
//! Materializes AOT global constant inventories from the prescanned module metadata.
//!
//! Called from:
//! - `super::lower_core_builtin()` for `get_defined_constants()`.
//!
//! Key details:
//! - Flat and categorized results share recursive scalar/array constant materialization.
//! - Hash entries own boxed Mixed cells whose payload types match the constant declarations.

use std::collections::HashSet;

use crate::codegen::platform::Arch;
use crate::codegen::{abi, emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed};
use crate::ir::Instruction;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use crate::codegen::{CodegenIrError, Result};

/// Returns every prescanned global constant, optionally grouped by origin.
pub(super) fn lower_get_defined_constants(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let categorize = super::expect_operand(inst, 0)?;
    let categorized = ctx.next_label("get_defined_constants_categorized");
    let done = ctx.next_label("get_defined_constants_done");
    ctx.load_value_to_result(categorize)?;
    emit_branch_if_nonzero(ctx, &categorized);
    let entries = sorted_constant_entries(ctx);
    emit_constant_hash(ctx, &entries)?;
    append_compiled_defines(ctx);
    crate::codegen::lower_inst::builtins::append_eval_inventory(ctx, true)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&categorized);
    emit_categorized_constants(ctx, &entries)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Branches when the current integer result is truthy.
fn emit_branch_if_nonzero(ctx: &mut FunctionContext<'_>, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // test the categorized boolean argument
            ctx.emitter.instruction(&format!("b.ne {label}"));                  // select the categorized inventory when true
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // test the categorized boolean argument
            ctx.emitter.instruction(&format!("jnz {label}"));                   // select the categorized inventory when true
        }
    }
}

/// Returns a stable copy of constant metadata so emission can mutate the data section.
fn sorted_constant_entries(ctx: &FunctionContext<'_>) -> Vec<(String, ExprKind, PhpType)> {
    let mut entries = ctx
        .module
        .global_constants
        .iter()
        .filter(|(name, _)| !ctx.module.runtime_defines.contains(*name))
        .map(|(name, (value, ty))| (name.clone(), value.clone(), ty.clone()))
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries
}

/// Builds the categorized outer hash with independent Core and user maps.
fn emit_categorized_constants(
    ctx: &mut FunctionContext<'_>,
    entries: &[(String, ExprKind, PhpType)],
) -> Result<()> {
    let user_names = ctx
        .module
        .user_defined_constants
        .iter()
        .cloned()
        .collect::<HashSet<_>>();
    let has_pgsql = crate::codegen::linked_extensions().iter().any(|name| name == "pgsql");
    let pgsql_constant = |name: &str| has_pgsql && elephc_builtin_contract::lookup_constant(name)
        .is_some_and(|constant| constant.module == elephc_builtin_contract::PhpModule::Pgsql);
    let core = entries
        .iter()
        .filter(|(name, _, _)| !user_names.contains(name) && !pgsql_constant(name))
        .cloned()
        .collect::<Vec<_>>();
    let user = entries
        .iter()
        .filter(|(name, _, _)| user_names.contains(name) && !pgsql_constant(name))
        .cloned()
        .collect::<Vec<_>>();

    allocate_mixed_hash(ctx, 2);
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    emit_constant_hash(ctx, &core)?;
    box_owned_mixed_hash(ctx);
    insert_boxed_hash_value(ctx, "Core");
    if has_pgsql {
        let pgsql = elephc_builtin_contract::PGSQL_CONSTANTS.iter().filter_map(|c| {
            let (value, ty) = ctx.module.global_constants.get(c.name)?;
            Some((c.name.to_owned(), value.clone(), ty.clone()))
        }).collect::<Vec<_>>();
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        emit_constant_hash(ctx, &pgsql)?;
        box_owned_mixed_hash(ctx);
        insert_boxed_hash_value(ctx, "pgsql");
    }
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    emit_constant_hash(ctx, &user)?;
    append_compiled_defines(ctx);
    crate::codegen::lower_inst::builtins::append_eval_inventory(ctx, true)?;
    box_owned_mixed_hash(ctx);
    insert_boxed_hash_value(ctx, "user");
    Ok(())
}

/// Adds the constants whose compiled `define()` has run to the hash in the result register.
fn append_compiled_defines(ctx: &mut FunctionContext<'_>) {
    let result = abi::int_result_reg(ctx.emitter);
    for name in crate::codegen::lower_inst::builtins::compiled_define_names(ctx) {
        let (flag, cell) =
            crate::codegen::lower_inst::builtins::define_storage_symbols(ctx, &name);
        let missing = ctx.next_label("defined_constant_missing");
        let done = ctx.next_label("defined_constant_done");
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_load_symbol_to_reg(ctx.emitter, result, &flag, 0);
        abi::emit_branch_if_int_result_zero(ctx.emitter, &missing);
        abi::emit_load_symbol_to_reg(ctx.emitter, result, &cell, 0);
        abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        insert_boxed_hash_value(ctx, &name);
        abi::emit_jump(ctx.emitter, &done);
        ctx.emitter.label(&missing);
        abi::emit_pop_reg(ctx.emitter, result);
        ctx.emitter.label(&done);
    }
}

/// Boxes the current owned string-to-Mixed hash as one Mixed value.
fn box_owned_mixed_hash(ctx: &mut FunctionContext<'_>) {
    emit_box_current_owned_value_as_mixed(
        ctx.emitter,
        &PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Mixed),
        },
    );
}

/// Builds one string-keyed Mixed hash from static constant values.
fn emit_constant_hash(
    ctx: &mut FunctionContext<'_>,
    entries: &[(String, ExprKind, PhpType)],
) -> Result<()> {
    allocate_mixed_hash(ctx, entries.len().saturating_mul(2).max(16));
    for (name, value, ty) in entries {
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        if name == "PHP_BINARY" {
            abi::emit_call_label(ctx.emitter, "__rt_php_binary");
            emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Str);
        } else {
            emit_boxed_constant_value(ctx, value, ty)?;
        }
        insert_boxed_hash_value(ctx, name);
    }
    Ok(())
}

/// Allocates a string-keyed hash whose entries are owned boxed Mixed cells.
fn allocate_mixed_hash(ctx: &mut FunctionContext<'_>, capacity: usize) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", capacity.max(1) as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x1", 7);
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdi", capacity.max(1) as i64);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", 7);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_new");
}

/// Materializes one folded scalar or recursively nested array constant as an owned Mixed cell.
fn emit_boxed_constant_value(
    ctx: &mut FunctionContext<'_>,
    value: &ExprKind,
    declared_type: &PhpType,
) -> Result<()> {
    let needs_resolution = match value {
        ExprKind::ArrayLiteralMixed(_) => true,
        ExprKind::ArrayLiteral(items) => items.iter().any(|item| matches!(item.kind, ExprKind::Spread(_))),
        ExprKind::ArrayLiteralAssoc(items) => items.iter().any(|(key, _)| match &key.kind {
            ExprKind::IntLiteral(_) | ExprKind::StringLiteral(_) | ExprKind::BoolLiteral(_)
                | ExprKind::Null => false,
            ExprKind::Negate(inner) => !matches!(inner.kind, ExprKind::IntLiteral(_)),
            _ => true,
        }),
        _ => false,
    };
    if needs_resolution {
        let context = crate::codegen::const_default_values::ConstDefaultContext {
            module: ctx.module, current_class: None,
        };
        let expression = Expr::new(value.clone(), crate::span::Span::synthetic());
        let normalized = crate::codegen::const_default_values::resolve_const_default(&expression, &context)
            .and_then(crate::codegen::const_default_values::resolved_literal_default)
            .ok_or_else(|| unsupported_constant_value(value))?;
        return emit_boxed_constant_value(ctx, &normalized, declared_type);
    }
    match value {
        ExprKind::ConstRef(name) => {
            if elephc_builtin_contract::canonical_constant_name(name.as_str()) == "PHP_BINARY" {
                abi::emit_call_label(ctx.emitter, "__rt_php_binary");
                emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Str);
            } else if !ctx.module.global_constants.contains_key(name.as_str())
                && ctx.module.runtime_defines.iter().any(|define| define == name.as_str())
            {
                emit_define_cell_value(ctx, name.as_str());
            } else {
                let (value, ty) = ctx.module.global_constants.get(name.as_str()).cloned()
                    .ok_or_else(|| unsupported_constant_value(value))?;
                emit_boxed_constant_value(ctx, &value, &ty)?;
            }
        }
        ExprKind::IntLiteral(value) => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                *value,
            );
            emit_box_current_value_as_mixed(ctx.emitter, declared_type);
        }
        ExprKind::BoolLiteral(value) => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                i64::from(*value),
            );
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
        }
        ExprKind::FloatLiteral(value) => {
            let label = ctx.data.add_float(*value);
            abi::emit_load_symbol_to_reg(
                ctx.emitter,
                abi::float_result_reg(ctx.emitter),
                &label,
                0,
            );
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Float);
        }
        ExprKind::StringLiteral(value) => {
            let bytes = elephc_builtin_contract::string_literal::literal_bytes(value);
            let (label, len) = ctx.data.add_string(&bytes);
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
            abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
        }
        ExprKind::Null => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                0x7fff_ffff_ffff_fffe,
            );
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Void);
        }
        ExprKind::Negate(inner) => emit_boxed_negative_constant(ctx, &inner.kind)?,
        ExprKind::ArrayLiteral(items) => {
            emit_boxed_array_constant(ctx, items.iter().enumerate().map(|(index, value)| {
                (ExprKind::IntLiteral(index as i64), value)
            }))?;
        }
        ExprKind::ArrayLiteralAssoc(items) => {
            emit_boxed_array_constant(ctx, items.iter().map(|(key, value)| (key.kind.clone(), value)))?;
        }
        // A constant expression kept unfolded (one reading a deprecated constant, which the
        // compiler never folds so the read still reports) holds the value it evaluates to.
        other => {
            let context = crate::codegen::const_default_values::ConstDefaultContext {
                module: ctx.module, current_class: None,
            };
            let expression = Expr::new(other.clone(), crate::span::Span::synthetic());
            let normalized = crate::codegen::const_default_values::resolve_const_default(&expression, &context)
                .and_then(crate::codegen::const_default_values::resolved_literal_default)
                .filter(|normalized| normalized != other)
                .ok_or_else(|| unsupported_constant_value(other))?;
            return emit_boxed_constant_value(ctx, &normalized, declared_type);
        }
    }
    Ok(())
}

/// Loads an owned reference to the value a compiled `define()` stored, or null before its call.
fn emit_define_cell_value(ctx: &mut FunctionContext<'_>, name: &str) {
    let result = abi::int_result_reg(ctx.emitter);
    let (_, cell) = crate::codegen::lower_inst::builtins::define_storage_symbols(ctx, name);
    let missing = ctx.next_label("define_cell_missing");
    let done = ctx.next_label("define_cell_done");
    abi::emit_load_symbol_to_reg(ctx.emitter, result, &cell, 0);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &missing);
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&missing);
    abi::emit_load_int_immediate(ctx.emitter, result, 0x7fff_ffff_ffff_fffe);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Void);
    ctx.emitter.label(&done);
}

/// Builds a PHP array with normalized keys and owned Mixed entries, including nested arrays.
fn emit_boxed_array_constant<'a>(
    ctx: &mut FunctionContext<'_>,
    entries: impl ExactSizeIterator<Item = (ExprKind, &'a Expr)>,
) -> Result<()> {
    allocate_mixed_hash(ctx, entries.len().saturating_mul(2).max(16));
    for (key, value) in entries {
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        // Scalar literals own their PHP tag; nested array children recurse independently.
        emit_boxed_constant_value(ctx, &value.kind, &PhpType::Int)?;
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        emit_constant_array_key(ctx, &key)?;
        let value_reg = abi::int_arg_reg_name(ctx.emitter.target, 3);
        abi::emit_pop_reg(ctx.emitter, value_reg);
        let table_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
        abi::emit_pop_reg(ctx.emitter, table_reg);
        for (arg, value) in [(4, 0), (5, 7)] {
            let reg = abi::int_arg_reg_name(ctx.emitter.target, arg);
            abi::emit_load_int_immediate(ctx.emitter, reg, value);
        }
        abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    }
    box_owned_mixed_hash(ctx);
    Ok(())
}

/// Materializes a folded constant array key through the ordinary PHP key normalizer.
fn emit_constant_array_key(ctx: &mut FunctionContext<'_>, key: &ExprKind) -> Result<()> {
    let lo = abi::int_arg_reg_name(ctx.emitter.target, 1);
    let hi = abi::int_arg_reg_name(ctx.emitter.target, 2);
    let integer = match key {
        ExprKind::IntLiteral(value) => Some(*value),
        ExprKind::BoolLiteral(value) => Some(i64::from(*value)),
        ExprKind::Negate(value) => match &value.kind {
            ExprKind::IntLiteral(value) => Some(value.wrapping_neg()),
            _ => return Err(unsupported_constant_value(key)),
        },
        _ => None,
    };
    if let Some(value) = integer {
        abi::emit_load_int_immediate(ctx.emitter, lo, value);
        abi::emit_load_int_immediate(ctx.emitter, hi, -1);
        return Ok(());
    }
    let bytes = match key {
        ExprKind::StringLiteral(value) => elephc_builtin_contract::string_literal::literal_bytes(value),
        ExprKind::Null => Vec::new(),
        _ => return Err(unsupported_constant_value(key)),
    };
    let (label, len) = ctx.data.add_string(&bytes);
    let (ptr, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr, &label);
    abi::emit_load_int_immediate(ctx.emitter, length, len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_hash_normalize_key");
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rsi, rax");                                // pass the normalized string or integer key to hash_set
    }
    Ok(())
}

/// Materializes a negated integer or float constant as an owned Mixed cell.
fn emit_boxed_negative_constant(
    ctx: &mut FunctionContext<'_>,
    value: &ExprKind,
) -> Result<()> {
    match value {
        ExprKind::IntLiteral(value) => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                value.wrapping_neg(),
            );
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
        }
        ExprKind::FloatLiteral(value) => {
            let label = ctx.data.add_float(-value);
            abi::emit_load_symbol_to_reg(
                ctx.emitter,
                abi::float_result_reg(ctx.emitter),
                &label,
                0,
            );
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Float);
        }
        other => return Err(unsupported_constant_value(other)),
    }
    Ok(())
}

/// Constructs the explicit codegen diagnostic for an unsupported constant expression.
fn unsupported_constant_value(value: &ExprKind) -> CodegenIrError {
    CodegenIrError::unsupported(format!(
        "get_defined_constants value expression {:?}",
        value
    ))
}

/// Inserts the current boxed value into the hash pointer saved on the stack.
fn insert_boxed_hash_value(ctx: &mut FunctionContext<'_>, key: &str) {
    let (key_label, key_len) = ctx.data.add_string(key.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x3, x0");                              // pass the boxed constant value to hash_set
            ctx.emitter.instruction("mov x4, xzr");                             // boxed Mixed cells have no high payload word
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_symbol_address(ctx.emitter, "x1", &key_label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", key_len as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x5", 7);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rcx, rax");                            // pass the boxed constant value to hash_set
            ctx.emitter.instruction("xor r8, r8");                              // boxed Mixed cells have no high payload word
            abi::emit_pop_reg(ctx.emitter, "rdi");
            abi::emit_symbol_address(ctx.emitter, "rsi", &key_label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", key_len as i64);
            abi::emit_load_int_immediate(ctx.emitter, "r9", 7);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
}
