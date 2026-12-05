//! Purpose:
//! Dispatches AST statement nodes into EIR instructions and CFG terminators.
//!
//! Called from:
//! - `crate::ir_lower::function` for main, user functions, and methods.
//!
//! Key details:
//! - Every `StmtKind` variant has an explicit lowering branch.
//! - Structured control flow creates EIR blocks; complex PHP runtime behavior
//!   uses high-level opcodes with conservative effects.

use std::collections::HashSet;

use crate::ir::{
    BlockId, CmpPredicate, Immediate, IrType, LocalKind, LocalSlotId, Op, Ownership, SwitchCase,
    RuntimeCallTarget, Terminator,
};
use crate::ir_lower::context::{
    FinallyFrame, LoopCleanup, LoopFrame, LoweredValue, LoweringContext,
};
use crate::ir_lower::effects_lookup;
use crate::ir_lower::expr::{
    array_access_element_result_type, coerce_array_key_to_int_at_span,
    coerce_container_to_mixed_payload, coerce_to_int_at_span, coerce_to_string_at_span,
    index_expr_key_type, lower_array_access_from_lowered_receiver,
    lower_by_ref_foreach_element_source, lower_by_ref_foreach_property_source,
    lower_callable_array_for_assignment,
    lower_array_literal_with_expected_type,
    lower_closure_for_assignment, lower_condition, lower_expr,
    reflection_arg_array_binding_for_expr, reflection_class_binding_for_expr,
    reflection_function_binding_for_expr, reflection_method_binding_for_expr,
    reflection_property_binding_for_expr, static_callable_binding_for_expr,
    persist_pending_string, string_value_needs_persistence, type_satisfies_array_access_for_ir,
};
use crate::names::{php_symbol_key, property_hook_set_method};
use crate::parser::ast::{
    is_compound_assignment_self_read, CatchClause, Expr, ExprKind, StaticReceiver, Stmt, StmtKind,
};
use crate::span::Span;
use crate::types::{PhpType, ThrowAccessKind};

mod statement_basics;
mod local_assignments;
mod string_append;
mod conditionals;
mod loops;
mod array_write_core;
mod dimension_incdec_results;
pub(crate) use dimension_incdec_results::{ValueIncDecLocals, value_incdec_locals, publish_value_incdec};
mod buffer_element_updates;
mod nested_array_writes;
mod nested_property_updates;
mod nested_runtime_property_updates;
pub(crate) use nested_property_updates::lower_nested_property_compound_expression;
mod nested_write_guards;
mod nested_scalar_writes;
mod static_false_parent;
mod array_write_storage;
mod typed_foreach;
mod foreach_bindings;
mod switches;
mod includes;
mod exceptions;
mod control_exit;
mod declarations;
mod globals_nested;
mod instance_property_writes;
mod readonly_receiver_guard;
mod static_property_writes;
mod property_array_writes;
mod native_dimension_append;
mod native_reference_mutations;
pub(in crate::ir_lower) use native_reference_mutations::lower as lower_native_reference_mutation;
mod native_dimension_incdec;
pub(crate) mod property_write_receiver;
mod metadata_control;
mod nested_append;
mod nested_write_sources;
mod nested_plain_writes;
mod nested_spl_writes;
mod nested_false_errors;
mod return_coercions;
mod repr_fixpoint;
mod static_property_helpers;
mod string_offset_writes;

use statement_basics::*;
use local_assignments::*;
pub(super) use local_assignments::lower_ref_assign;
pub(super) use local_assignments::retype_value_for_pointer_local;
pub(super) use local_assignments::union_local_storage_type;
pub(super) use local_assignments::box_value_for_mixed_store_site;
pub(in crate::ir_lower) use conditionals::join_pointer_arm_types;
use conditionals::*;
pub(crate) use conditionals::ExprBranchJoin;
use loops::*;
use array_write_core::*;
use nested_array_writes::*;
use array_write_storage::*;
use typed_foreach::*;
use switches::*;
use includes::*;
use exceptions::*;
use control_exit::*;
use declarations::*;
use instance_property_writes::*;
use static_property_writes::*;
use property_array_writes::*;
pub(crate) use property_array_writes::{
    guard_property_dimension_fetch, PropertyDimensionFetchMode, with_dimension_incdec_value,
};
use metadata_control::*;
use return_coercions::*;
use static_property_helpers::*;

pub(crate) use control_exit::{
    lower_throw_access_error, lower_throw_access_error_expr, lower_throw_access_error_expr_as,
    lower_throw_access_exception, lower_throw_access_exception_expr_as,
    lower_throw_access_error_message, throw_lowered_exception,
};
pub(crate) use control_exit::terminate_return;
// Shared with `crate::ir_lower::expr::unset`, which needs the same runtime-subclass accessor peel
// for `__unset` that the write path needs for `__set`.
pub(crate) use instance_property_writes::{
    borrow_receiver_as_runtime_class, emit_receiver_instanceof, magic_accessor_subclasses,
    lower_native_dynamic_property_set,
};
pub(super) use typed_foreach::coerce_typed_assign_value;
pub(crate) use typed_foreach::promote_by_ref_foreach_source;
pub(super) use instance_property_writes::contextualize_property_array_value;
pub(super) use property_array_writes::release_property_assignment_source_after_retaining_store;
// Shared with `crate::ir_lower::expr::unset`, which removes property and static-property array
// elements through the same storage paths the element writes use.
pub(crate) use property_array_writes::lower_property_array_unset;
pub(crate) use static_property_helpers::static_property_type;
pub(crate) use static_property_writes::lower_static_property_array_unset;
pub(super) use array_write_core::{
    indexed_array_write_element_type, release_indexed_array_write_operand,
};
pub(crate) use array_write_core::{
    desugared_element_update, lower_array_assign_with_diagnosed_key, ElementUpdate,
};
pub(in crate::ir_lower) use string_offset_writes::{
    local_is_string_offset_target, local_may_hold_boxed_string, lower_boxed_string_offset_write,
    lower_string_offset_write, StringOffsetWriteResult,
};
pub(crate) use property_array_writes::lower_property_array_assign_with_diagnosed_key;
pub(crate) use property_array_writes::reject_null_receiver_before_element_read;
pub(crate) use buffer_element_updates::{guard_property_expression_update, lower_buffer_expression_update, BufferExpressionUpdate};
pub(crate) use static_property_writes::lower_static_property_array_assign_with_diagnosed_key;
pub(crate) use nested_array_writes::lower_nested_array_assign_after_read;
pub(crate) use nested_array_writes::capture_globals_array_target;
pub(super) use array_write_storage::{
    finish_indexed_array_local_write, load_array_local_for_write, prepare_indexed_array_local_write,
    ref_bound_mixed_indexed_array_write,
};

/// Lowers one AST statement into the current EIR insertion block.
pub(crate) fn lower_stmt(ctx: &mut LoweringContext<'_, '_>, stmt: &Stmt) {
    let _profile = crate::source::scoped_parse_mode(stmt.profile());
    crate::strict_php::with_source_mode(stmt.source_mode, || {
        if !ctx.builder.insertion_block_is_terminated() {
            repr_fixpoint::lower_stmt_at_type_fixpoint(ctx, stmt);
        }
    });
}

/// Declares the hidden internal-array-pointer cursor slots used inside a loop body before
/// that body is lowered.
///
/// Only loops need this. Everywhere else lowering order matches execution order, so a
/// store lowered before the variable's first pointer call also runs before it and the
/// entry-block seed of `0` is already the right cursor. A loop body re-executes, so its
/// assignments must be able to rewind a cursor whose first call is lowered later; the
/// rewind lives in `LoweringContext::store_local` and only fires once the slot exists.
fn predeclare_loop_array_pointer_cursors(ctx: &mut LoweringContext<'_, '_>, stmt: &Stmt) {
    let body = match &stmt.kind {
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::Foreach { body, .. } => body,
        _ => return,
    };
    crate::ir_lower::array_pointer_scan::predeclare_loop_cursors(ctx, body);
}

/// Lowers one statement exactly once against the current local representations.
///
/// The terminated-block guard that used to live here now sits in `lower_stmt`, above the
/// representation fixpoint that drives this function.
fn lower_stmt_once(ctx: &mut LoweringContext<'_, '_>, stmt: &Stmt) {
    lower_statement_concat_reset(ctx, stmt.span);
    predeclare_loop_array_pointer_cursors(ctx, stmt);
    match &stmt.kind {
        StmtKind::Echo(expr) => lower_echo(ctx, expr, stmt.span),
        StmtKind::Assign { name, value } => {
            lower_assign(ctx, name, value, stmt.span);
            super::scoped_writes::register_store(ctx, name, stmt.span);
        }
        StmtKind::RefAssign { target, source } => lower_ref_assign(ctx, target, source, stmt.span),
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => lower_if(
            ctx,
            condition,
            then_body,
            elseif_clauses,
            else_body.as_deref(),
            stmt.span,
        ),
        StmtKind::IfDef {
            symbol,
            then_body,
            else_body,
        } => lower_ifdef(ctx, symbol, then_body, else_body.as_deref(), stmt.span),
        StmtKind::While { condition, body } => lower_while(ctx, condition, body, stmt.span),
        StmtKind::DoWhile { body, condition } => {
            lower_do_while(ctx, body, condition, stmt.span);
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => lower_for(
            ctx,
            init.as_deref(),
            condition.as_ref(),
            update.as_deref(),
            body,
            stmt.span,
        ),
        StmtKind::ArrayAssign {
            array,
            index,
            value,
        } => {
            if array == "GLOBALS" {
                if let ExprKind::StringLiteral(name) = &index.kind {
                    let value = lower_expr(ctx, value);
                    let data = ctx.intern_global_name(name);
                    ctx.emit_void(
                        Op::StoreGlobal,
                        vec![value.value],
                        Some(Immediate::GlobalName(data)),
                        Op::StoreGlobal.default_effects(),
                        Some(stmt.span),
                    );
                } else {
                    let key = lower_expr(ctx, index);
    let key = coerce_to_string_at_span(ctx, key, Some(index.span));
                    let value = lower_expr(ctx, value);
                    ctx.emit_void(
                        Op::StoreGlobalDynamic,
                        vec![key.value, value.value],
                        None,
                        Op::StoreGlobalDynamic.default_effects(),
                        Some(stmt.span),
                    );
                    // The store borrows the key bytes. Release only a value this path owns:
                    // a cast/string cast, a call result, or a concat. A borrowed local/global
                    // load must stay untouched.
                    if ctx.value_is_owning_temporary(key) {
                        crate::ir_lower::ownership::release_if_owned(
                            ctx,
                            key,
                            Some(index.span),
                        );
                    }
                }
            } else {
                lower_array_assign(ctx, array, index, value, stmt.span);
            }
        }
        StmtKind::NestedArrayAssign { target, value } => {
            if write_target_is_globals(target) {
                if !globals_nested::lower_nested_globals_assign(ctx, target, value, stmt.span) {
                    crate::ir_lower::diagnostics::refuse(
                        stmt.span,
                        "Writes through $GLOBALS are not supported yet; assign the top-level variable directly",
                    );
                }
            } else {
                lower_nested_array_assign(ctx, target, value, stmt.span);
            }
        }
        StmtKind::ArrayPush { array, value } => {
            if array == "GLOBALS" {
                crate::ir_lower::diagnostics::refuse(stmt.span, "Cannot append to $GLOBALS");
            } else {
                lower_array_push(ctx, array, value, stmt.span);
            }
        }
        StmtKind::TypedAssign {
            type_expr,
            name,
            value,
        } => lower_typed_assign(ctx, type_expr, name, value, stmt.span),
        StmtKind::Foreach {
            array,
            key_var,
            value_var,
            value_by_ref,
            body,
        } => lower_foreach(
            ctx,
            array,
            key_var.as_deref(),
            value_var,
            *value_by_ref,
            body,
            stmt.span,
        ),
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => lower_switch(ctx, subject, cases, default.as_deref()),
        StmtKind::Include {
            path,
            once,
            required,
        } => lower_include(ctx, path, *once, *required, stmt.span),
        StmtKind::IncludeOnceMark { label } => lower_include_once_mark(ctx, label, stmt.span),
        StmtKind::IncludeOnceGuard { label, body } => {
            lower_include_once_guard(ctx, label, body, stmt.span);
        }
        StmtKind::Throw(expr) => lower_throw(ctx, expr),
        // Nested appends are parser-generated read/push/write-back groups. Fuse the recognized
        // shape so a missing inner bucket is auto-vivified and a local bucket can be detached
        // before mutation; every other synthetic group keeps ordinary block lowering.
        StmtKind::Synthetic(body) => {
            if let Some(boundary) = super::scoped_writes::begin_group(ctx, body) {
                lower_block(ctx, body);
                super::scoped_writes::finish(ctx, Some(boundary), stmt.span);
            } else if !nested_append::try_lower_array_root(ctx, body, stmt.span) {
                match nested_append::recognize(ctx, body) {
                    Some(group) => nested_append::lower(ctx, &group, stmt.span),
                    None => {
                        if !lower_synthetic_readonly_coalesce(ctx, body) {
                            lower_block(ctx, body);
                        }
                    }
                }
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            let callable_snapshot = ctx.static_callable_locals_snapshot();
            let callable_epochs = ctx.static_callable_local_epochs_snapshot();
            lower_try(ctx, try_body, catches, finally_body.as_deref(), stmt.span);
            ctx.restore_unchanged_static_closure_locals(callable_snapshot, &callable_epochs);
        }
        StmtKind::Break(level) => lower_break(ctx, *level),
        StmtKind::Continue(level) => lower_continue(ctx, *level),
        // `crate::goto_lowering` rewrites every jump into structured control flow before the
        // frontend runs. EIR lowering keeps per-local facts along structured joins only, so a
        // jump that arrives here is refused rather than lowered as a bare branch.
        StmtKind::Goto(_) => {
            crate::ir_lower::diagnostics::refuse(
                stmt.span,
                "Internal compiler error: 'goto' reached EIR lowering without being lowered",
            );
            ctx.builder.terminate(Terminator::Unreachable);
        }
        // A label that survives belongs to a file without any `goto`: it emits nothing.
        StmtKind::GotoLabel(_) => {}
        StmtKind::ExprStmt(expr) => {
            let boundary = super::scoped_writes::begin_expression(ctx, expr);
            let value = lower_expr(ctx, expr);
            if !ctx.builder.insertion_block_is_terminated() {
                release_expr_statement_result(ctx, value, expr.span);
            }
            super::scoped_writes::finish(ctx, boundary, expr.span);
        }
        StmtKind::NamespaceDecl { name: _ } => lower_noop(ctx, stmt.span),
        StmtKind::NamespaceBlock { name: _, body } => lower_block(ctx, body),
        StmtKind::UseDecl { imports: _ } => lower_noop(ctx, stmt.span),
        // Reaching a class statement evaluates the defaults of any property that compatibly
        // redeclares a trait property, as php-src's compatibility check does. A class hoisted
        // out of an included file does so at its class-binding mark, an anonymous class at its
        // first `new`.
        StmtKind::ClassDecl { name, .. } | StmtKind::TraitDecl { name, .. } => {
            if !crate::ir_lower::initializer_reads::is_bound_elsewhere(name) {
                crate::ir_lower::property_default_errors::emit_class_statement_deprecations(ctx, name, stmt.span);
            }
            lower_noop(ctx, stmt.span);
        }
        StmtKind::FunctionDecl { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => lower_noop(ctx, stmt.span),
        StmtKind::FunctionVariantGroup { name, variants } => {
            lower_function_variant_group(ctx, name, variants, stmt.span);
        }
        StmtKind::FunctionVariantMark { name, variant } => {
            lower_function_variant_mark(ctx, name, variant, stmt.span);
        }
        StmtKind::Return(value) => lower_return(ctx, value.as_ref(), stmt.span),
        StmtKind::ConstDecl { name, value } => lower_const_decl(ctx, name, value, stmt.span),
        StmtKind::ListUnpack { vars, value } => lower_list_unpack(ctx, vars, value, stmt.span),
        StmtKind::Global { vars } => lower_global(ctx, vars, stmt.span),
        StmtKind::StaticVar { name, init } => lower_static_var(ctx, name, init, stmt.span),
        StmtKind::PropertyAssign {
            object,
            property,
            value,
        } => lower_property_assign(ctx, object, property, value, stmt.span),
        StmtKind::StaticPropertyAssign {
            receiver,
            property,
            value,
        } => lower_static_property_assign(ctx, receiver, property, value, stmt.span),
        StmtKind::StaticPropertyArrayPush {
            receiver,
            property,
            value,
        } => lower_static_property_array_push(ctx, receiver, property, value, stmt.span),
        StmtKind::StaticPropertyArrayAssign {
            receiver,
            property,
            index,
            value,
        } => lower_static_property_array_assign(ctx, receiver, property, index, value, stmt.span),
        StmtKind::PropertyArrayPush {
            object,
            property,
            value,
        } => lower_property_array_push(ctx, object, property, value, stmt.span),
        StmtKind::PropertyArrayAssign {
            object,
            property,
            index,
            value,
        } => lower_property_array_assign(ctx, object, property, index, value, stmt.span),
    }
}

/// Returns whether a local array slot can be converted at the current program point.
pub(in crate::ir_lower) fn local_slot_is_convertible_here(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    repr_fixpoint::local_slot_kind_is_convertible(ctx, name)
        && ctx
            .local_slots
            .get(name)
            .is_some_and(|slot| ctx.slot_is_initialized(*slot))
}

/// Exposes captured writable parent cells to compiler-generated append expressions.
pub(crate) use nested_array_writes::lower_nested_assign_parent;

/// Returns whether a nested assignment target is rooted at the `$GLOBALS` superglobal.
fn write_target_is_globals(target: &Expr) -> bool {
    let mut expr = target;
    loop {
        match &expr.kind {
            ExprKind::ArrayAccess { array, .. } => {
                if matches!(&array.kind, ExprKind::Variable(name) if name == "GLOBALS") {
                    return true;
                }
                expr = array;
            }
            ExprKind::Variable(name) => return name == "GLOBALS",
            _ => return false,
        }
    }
}
