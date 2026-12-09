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

use crate::fast_hash::FastSet as HashSet;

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
    coerce_container_to_mixed_payload, coerce_to_int_at_span,
    coerce_to_string_at_span, emit_bool_literal,
    index_expr_key_type, lowered_index_expr_key_type, lower_array_access_from_lowered_receiver,
    lower_by_ref_foreach_element_source, lower_by_ref_foreach_property_source,
    lower_callable_array_for_assignment,
    lower_array_literal_with_expected_type, lower_array_reference_or_value,
    lower_closure_for_assignment, lower_condition, lower_expr,
    property_access_expr_type_for_ir, store_value_into_temp,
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
pub(in crate::ir_lower) mod conditionals;
mod loops;
mod array_write_core;
mod element_write_order;
mod element_write_late_fetch;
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
mod nested_unset;
mod array_write_storage;
mod typed_foreach;
mod foreach_bindings;
mod switches;
mod includes;
mod exceptions;
mod control_exit;
mod declarations;
mod instance_property_writes;
mod readonly_receiver_guard;
mod static_property_writes;
pub(in crate::ir_lower) mod property_array_writes;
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
pub(in crate::ir_lower) mod repr_fixpoint;
mod static_property_helpers;
mod string_offset_writes;

/// Appends below an already rewritten target (a WeakMap entry alias) on the plain nested path.
pub(crate) fn lower_nested_append_stmt(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, value: &Expr, span: Span,
) {
    nested_plain_writes::lower_append(ctx, target, value, span);
}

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
    lower_throw_access_class_expr, lower_throw_access_class_expr_as, lower_throw_access_error, lower_throw_access_error_expr,
    lower_throw_access_error_expr_as, lower_throw_access_exception, lower_throw_access_exception_expr_as,
    lower_throw_access_error_message, throw_lowered_exception,
};
pub(crate) use control_exit::terminate_return;
pub(crate) use exceptions::{begin_unwind_cleanup, end_unwind_cleanup};
// Shared with `crate::ir_lower::expr::unset`, which needs the same runtime-subclass accessor peel
// for `__unset` that the write path needs for `__set`.
pub(crate) use instance_property_writes::{
    borrow_receiver_as_runtime_class, emit_receiver_instanceof, magic_accessor_subclasses,
    lower_native_dynamic_property_set, begin_runtime_name_unset_guard,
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
pub(in crate::ir_lower) use array_write_core::release_persisted_string_operand;
pub(in crate::ir_lower) use nested_unset::{
    lower_nested_local_hash_unset, lower_nested_property_hash_unset,
    lower_nested_static_property_hash_unset, nested_local_hash_unset_supported,
    nested_property_hash_unset_supported, nested_static_property_hash_unset_supported,
};
pub(in crate::ir_lower) use property_array_writes::release_rewritten_property_value_after_retaining_store;
pub(in crate::ir_lower) use instance_property_writes::lower_raw_property_assign;
pub(in crate::ir_lower) use static_property_helpers::{dynamic_static_property_label, object_property_type, static_property_ref_data, store_static_property};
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
        let previous_strict_types =
            std::mem::replace(&mut ctx.php_strict_types, stmt.strict_types);
        if !ctx.builder.insertion_block_is_terminated() {
            let loop_markers = crate::ir_lower::local_definedness::loop_entry_markers(ctx, stmt);
            repr_fixpoint::lower_stmt_at_type_fixpoint(ctx, stmt);
            crate::ir_lower::local_definedness::define_after_statement(ctx, stmt);
            if let Some(known) = loop_markers {
                crate::ir_lower::local_definedness::restore_loop_markers(ctx, stmt, known);
            }
        }
        ctx.php_strict_types = previous_strict_types;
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

/// Spells the stable non-local place a statement binds to a new value, if it is one.
///
/// php's internal pointer lives in the array, so the place's frame cursor (and those of the
/// places nested in it) must start over; a plain local rewinds through `store_local` instead.
fn assigned_place_spelling(ctx: &LoweringContext<'_, '_>, stmt: &Stmt) -> Option<String> {
    use crate::ir_lower::expr::{
        stable_place_key_spelling, stable_place_spelling, static_place_class_spelling,
    };
    match &stmt.kind {
        StmtKind::PropertyAssign { object, property, .. } => {
            Some(format!("{}->{property}", stable_place_spelling(ctx, object)?))
        }
        StmtKind::StaticPropertyAssign { receiver, property, .. } => {
            Some(format!("{}::${property}", static_place_class_spelling(ctx, receiver)?))
        }
        StmtKind::ArrayAssign { array, index, .. } => {
            Some(format!("${array}[{}]", stable_place_key_spelling(index)?))
        }
        StmtKind::NestedArrayAssign { target, .. } => stable_place_spelling(ctx, target),
        StmtKind::PropertyArrayAssign { object, property, index, .. } => Some(format!(
            "{}->{property}[{}]",
            stable_place_spelling(ctx, object)?,
            stable_place_key_spelling(index)?
        )),
        StmtKind::StaticPropertyArrayAssign { receiver, property, index, .. } => Some(format!(
            "{}::${property}[{}]",
            static_place_class_spelling(ctx, receiver)?,
            stable_place_key_spelling(index)?
        )),
        _ => None,
    }
}

/// Whether `$name = $name ?? [];` is the parser's vivification of a reference root and `$name`
/// holds an object, so the statement has nothing to do.
fn is_object_reference_root_vivify(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    value: &crate::parser::ast::Expr,
) -> bool {
    use crate::parser::ast::ExprKind;
    let ExprKind::NullCoalesce { value: read, default } = &value.kind else {
        return false;
    };
    matches!(&read.kind, ExprKind::Variable(read_name) if read_name == name)
        && matches!(&default.kind, ExprKind::ArrayLiteral(items) if items.is_empty())
        && matches!(ctx.local_type_fact(name), Some(PhpType::Object(_)))
}

/// Lowers one statement exactly once against the current local representations.
///
/// The terminated-block guard that used to live here now sits in `lower_stmt`, above the
/// representation fixpoint that drives this function.
fn lower_stmt_once(ctx: &mut LoweringContext<'_, '_>, stmt: &Stmt) {
    crate::mem_stats::site("stmt", ctx.owner_name(), stmt.span.line, ctx.is_speculating());
    lower_statement_concat_reset(ctx, stmt.span);
    predeclare_loop_array_pointer_cursors(ctx, stmt);
    match &stmt.kind {
        StmtKind::Echo(expr) => lower_echo(ctx, expr, stmt.span),
        StmtKind::Assign { name, value } if is_object_reference_root_vivify(ctx, name, value) => {
            // The `$root = $root ?? [];` the parser puts before `&$root[...]` has nothing to do
            // for a local that holds an object (a WeakMap): lowering it would turn the local
            // into an array-or-object union and lose the object's element-reference lowering.
        }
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
            lower_array_assign(ctx, array, index, value, stmt.span);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            lower_nested_array_assign(ctx, target, value, stmt.span);
        }
        StmtKind::ArrayPush { array, value } => lower_array_push(ctx, array, value, stmt.span),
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
        StmtKind::IncludeOnceMark { source_path } => lower_include_once_mark(ctx, source_path, stmt.span),
        StmtKind::IncludeOnceGuard {
            source_path,
            required,
            body,
        } => {
            lower_include_once_guard(ctx, source_path, *required, body, stmt.span);
        }
        StmtKind::Throw(expr) => lower_throw(ctx, expr),
        // `$obj->prop = &$param` on an escaping by-reference parameter: bind the property to the
        // caller's cell instead of re-pointing the parameter (`bind_property_to_param_ref_cell`).
        StmtKind::Synthetic(_)
            if crate::parser::ast::visit::param_property_reference_pair(stmt).is_some_and(
                |(object, property, param)| {
                    ctx.bind_property_to_param_ref_cell(object, property, param, Some(stmt.span))
                },
            ) => {}
        // Nested appends are parser-generated read/push/write-back groups. Fuse the recognized
        // shape so a missing inner bucket is auto-vivified and a local bucket can be detached
        // before mutation; every other synthetic group keeps ordinary block lowering.
        StmtKind::Synthetic(body) => {
            if let Some(boundary) = super::scoped_writes::begin_group(ctx, body) {
                // A WeakMap append keeps its captures' scope but must still reach the entry
                // alias: the generic read/push/write-back would drop the entry's reference cell.
                match nested_append::recognize_weak_map(ctx, body) {
                    Some(group) => nested_append::lower(ctx, &group, stmt.span),
                    None => lower_block(ctx, body),
                }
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
            // A discarded `$x++` on a boxed Mixed local (a widened by-ref cell) is the pre-form:
            // the post-form retains the old box to return it, and that second owner keeps
            // `__rt_mixed_inc_dec` off its in-place path, so each step allocated a fresh cell.
            // Its result is dropped, so the boxed local is not re-read afterwards either.
            let discarded_step = match &expr.kind {
                ExprKind::PostIncrement(name) | ExprKind::PreIncrement(name)
                    if matches!(ctx.local_type(name).codegen_repr(), PhpType::Mixed) =>
                {
                    Some((name.clone(), true))
                }
                ExprKind::PostDecrement(name) | ExprKind::PreDecrement(name)
                    if matches!(ctx.local_type(name).codegen_repr(), PhpType::Mixed) =>
                {
                    Some((name.clone(), false))
                }
                _ => None,
            };
            let value = match &discarded_step {
                Some((name, increment)) => {
                    crate::ir_lower::expr::lower_discarded_inc_dec(ctx, name, *increment, expr)
                }
                None => lower_expr(ctx, expr),
            };
            if !ctx.builder.insertion_block_is_terminated() {
                release_expr_statement_result(ctx, value, expr.span);
            }
            super::scoped_writes::finish(ctx, boundary, expr.span);
            // The checker's twin narrowing (`assert()` throws when false).
            if let Some(condition) = crate::types::asserted_instanceof_condition(expr) {
                conditionals::apply_instanceof_branch_narrowing(ctx, condition, true);
            }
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
        StmtKind::ClassLikeActivate { name, kind, source_path, starts_inactive } => {
            lower_class_like_activation(ctx, name, *kind, source_path, *starts_inactive, stmt.span);
        }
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
        } => {
            // `$o->p = &$source` copies the source's current value into the property before it
            // re-binds `$source` to the property's cell; the parser gives that copy the
            // statement's own span. php's address-of creates an undefined source as NULL
            // without a warning, so that one read is a quiet probe.
            let reference_copy = matches!(value.kind, ExprKind::Variable(_)) && value.span == stmt.span;
            if reference_copy {
                ctx.begin_quiet_undefined_reads(value);
            }
            lower_property_assign(ctx, object, property, value, stmt.span);
            if reference_copy {
                ctx.end_quiet_undefined_reads();
            }
            // A new array starts at its first element: php keeps the pointer in the array.
            let cursor = crate::parser::ast::array_pointer_cursor_property(property);
            let has_cursor = matches!(object.kind, ExprKind::This)
                && ctx.current_class.as_deref().is_some_and(|class| {
                    ctx.classes
                        .get(class)
                        .is_some_and(|info| info.properties.iter().any(|(name, _)| *name == cursor))
                });
            if has_cursor {
                // Not the statement's span: the checker records the written property's readonly
                // violation under it, and the hidden cursor (an ordinary, always initialized
                // property) would re-enter that guard and throw on a legal first write.
                let span = crate::span::Span::dummy();
                let zero = Expr::new(ExprKind::IntLiteral(0), span);
                lower_property_assign(ctx, object, &cursor, &zero, span);
            }
        }
        StmtKind::PropertyRefAssign {
            object,
            property,
            source,
        } => lower_property_ref_assign(ctx, object, property, source, stmt.span),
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
        StmtKind::StaticPropertyElementRefAssign {
            receiver,
            property,
            index,
            source,
        } => lower_static_property_element_ref_assign(
            ctx,
            receiver,
            property,
            index,
            source,
            stmt.span,
        ),
        StmtKind::DynamicStaticPropertyWrite {
            receiver,
            property,
            index,
            append,
            value,
        } => lower_dynamic_static_property_write(
            ctx,
            receiver,
            property,
            index.as_ref(),
            *append,
            value,
            stmt.span,
        ),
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
    if !ctx.place_array_pointer_cursors.is_empty() && !ctx.builder.insertion_block_is_terminated() {
        let place = assigned_place_spelling(ctx, stmt);
        crate::ir_lower::expr::reset_place_array_pointer_cursors(ctx, place);
    }
    // The shared termination analysis already proves statically infinite loops without a matching
    // `break` cannot reach their synthetic exit. Preserve that loop-specific fact in EIR itself.
    // Relying on branch simplification is insufficient because it deliberately skips any function
    // with exception handlers; a loop containing `try` would otherwise leave its exit block open
    // and `terminate_open_block` would fabricate a zero-operand heap return placeholder.
    if matches!(
        stmt.kind,
        StmtKind::While { .. } | StmtKind::DoWhile { .. } | StmtKind::For { .. }
    ) && crate::termination::stmt_guarantees_termination(stmt)
        && !ctx.builder.insertion_block_is_terminated()
    {
        ctx.builder.terminate(Terminator::Unreachable);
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
