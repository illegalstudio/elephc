//! Purpose:
//! Dispatches AST expression nodes into EIR values while preserving source-order
//! evaluation.
//!
//! Called from:
//! - `crate::ir_lower::stmt` and nested expression lowering.
//!
//! Key details:
//! - Simple scalar operations lower to concrete EIR arithmetic/string opcodes.
//! - Complex PHP runtime behavior lowers to high-level EIR opcodes with
//!   conservative effects until Phase 04 gives them target-specific meaning.

use crate::ir::{
    BlockId, CmpPredicate, Effects, Immediate, IrHeapKind, IrType, LocalKind, LocalSlotId,
    MixedNumericOp, Op, Ownership, PropertyFetchMode, Terminator, ValueId,
};
use crate::ir_lower::context::{
    value_ir_type, ClosureCapture, LoweredValue, LoweringContext, StaticCallableBinding,
};
use crate::ir_lower::effects_lookup;
use crate::ir_lower::function;
use crate::names::{php_symbol_key, property_hook_get_method, Name};
use crate::parser::ast::{
    is_compound_assignment_self_read, BinOp, CallableTarget, CastType, Expr, ExprKind,
    InstanceOfTarget, MagicConstant, StaticReceiver, Stmt, StmtKind, TypeExpr, Visibility,
};
use crate::span::Span;
use crate::types::checker::builtins::canonical_builtin_function_name;
use crate::types::{
    checker::infer_expr_type_syntactic, merge_array_key_types, normalized_array_key_type,
    ExternFunctionSig, FunctionSig, PhpType, ReturnArgAlias, ThrowAccessKind,
};
use std::collections::HashSet;

mod constants;
mod dynamic_callable_factory;
mod array_merge_values;
use array_merge_values::lower_array_value_for_merge;
mod nullsafe_chain;
mod ref_place_args;
mod boxed_user_sort;
mod exact_array_builtins;
pub(crate) mod declared_callables;
mod scalar_literals;
mod element_values;
pub(crate) use element_values::{container_element_type, project_element_value};
mod local_values;
use local_values::lower_local_value;
mod numeric_binary;
mod prepared_binary;
mod declared_scalar_locals;
pub(crate) use declared_scalar_locals::{
    bind_declared_scalar_local, declared_scalar_literal,
};
mod integer_destinations;
pub(crate) use integer_destinations::{
    narrow_checked_integer_for_int_local, narrow_checked_integer_for_int_property,
    narrow_to_typed_local_int,
};
pub(crate) use merge_temps::fallback_expr_type;
use integer_destinations::lower_expr_for_parameter;
pub(crate) mod object_operators;
mod string_concat;
mod comparisons;
mod unary_logic;
mod branch_conditions;
mod lazy_branches;
mod pipe;
mod assignments;
mod ordinary_property_incdec;
mod ordinary_prefix_storage;
mod native_xml_updates;
mod static_dimension_incdec;
mod instance_dimension_incdec;
pub(crate) use native_xml_updates::lower_statement as lower_native_xml_property_update;
mod string_offset_assign;
mod assignment_rhs_capture;
mod weak_map_places;
mod static_property_updates;
use static_property_updates::{finish_static_compound_receiver, guard_static_compound_property_read};
mod function_calls;
mod forward_static_calls;
mod eval_barriers;
mod lazy_isset;
mod native_isset;
mod native_dimension_probes;
mod unset_access_errors;
use unset_access_errors::{is_unset_closure, require_unset_array_access, reject_unset_closure_property};
mod native_xml_empty;
mod callable_probes;
mod descriptor_invoke;
pub(crate) mod call_operand_owners;
mod pending_owners;
mod descriptor_args;
mod shutdown_functions;
mod tick_functions;
pub(crate) mod assert_callback;
mod descriptor_unpack;
mod static_array_callbacks;
mod callable_tracking;
mod callable_resolution;
mod unset;
pub(crate) use unset::lower_unset_property_access;
mod unset_collection;
mod array_builtin_args;
mod array_push_spread;
mod borrowed_string_args;
mod boxed_iterable_source;
mod preg_match_args;
mod weak_string_unions;
mod builtin_special_args;
mod call_arg_coercion;
mod scalar_param_guards;
pub(crate) use scalar_param_guards::{emit_scalar_guard, variant_public_name, ScalarGuardEmit};
pub(crate) use unary_logic::lower_truthy_bool;
mod positional_spreads;
mod dynamic_spreads;
mod dynamic_constructors;
use dynamic_constructors::*;
mod named_args;
mod named_spreads;
mod variadic_args;
mod variadic_builtin_spread;
pub(crate) use variadic_args::expand_static_call_spread_args;
mod call_return_types;
mod indexed_array_literals;
mod int_keyed_hash_adapters;
pub(in crate::ir_lower) use indexed_array_literals::box_tagged_scalar_element;
mod object_element_join;
pub(crate) use object_element_join::{merge_ir_literal_element_type, object_class_is_a};
mod array_cast_source;
mod assoc_array_literals;
mod match_expr;
/// Scoped stored-cell leases for compiler-generated compound append updates.
mod append_updates;
pub(crate) use append_updates::store_alias as store_append_update_cell;
mod array_access;
mod string_offset_owners;
mod array_access_types;
mod ternary_cast;
mod missing_string;
pub(crate) use missing_string::loop_region_missing_string_names;
mod closures;

pub(crate) use self::closures::{expr_contains_eval_call, expr_writes_local};
mod closure_calls;
mod descriptor_calls;
mod descriptor_native_selections;
mod object_construction;
mod property_access;
mod property_probes;
mod reference_returns;
use reference_returns::{
    begin_reference_return_call, finish_reference_return_call, finish_reference_return_value,
};
mod property_fetch_for_write;
mod method_calls;
pub(crate) use method_calls::clear_descendant_cache;
mod closure_binding;
mod member_receivers;
mod enum_interface_calls;
mod selected_method_arguments;
mod selected_native_methods;
mod magic_method_calls;
pub(crate) mod enum_argument_guards;
mod enum_method_args;
mod enum_static_args;
mod enum_ref_args;
mod reflection_class_calls;
mod reflection_method_calls;
mod reflection_property_calls;
mod reflection_filters;
mod reflection_constructors;
mod reflection_static_properties;
mod reflection_current_statics;
mod class_introspection;
mod class_introspection_mixed;
mod core_introspection;
mod reflection_new_instance;
mod nullable_method_calls;
mod packed_builtin_args;
mod method_metadata;
mod static_method_calls;
mod private_late_static_calls;
mod scoped_values;
mod buffer_length;
mod generators;
mod instanceof_coercions;
mod merge_temps;
mod array_splice;

use array_splice::lower_array_splice_args;

use scalar_literals::*;
use numeric_binary::*;
use string_concat::*;
use comparisons::*;
pub(in crate::ir_lower) use comparisons::release_binary_operand_temporary;
use unary_logic::*;
use lazy_branches::*;
use pipe::*;
use assignments::*;
use string_offset_assign::*;
use function_calls::*;
use eval_barriers::*;
use lazy_isset::*;
use native_isset::*;
pub(crate) use native_isset::{ir_can_access_member, property_is_accessible_for_ir};
use callable_probes::*;
use descriptor_invoke::*;
use call_operand_owners::*;
use descriptor_args::*;
use shutdown_functions::*;
use tick_functions::*;
use descriptor_unpack::*;
use static_array_callbacks::*;
use callable_tracking::*;
use callable_resolution::*;

/// Resolves the statically known receiver class for sibling statement lowering.
pub(in crate::ir_lower) fn instance_object_class_for_ir(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
) -> Option<String> {
    callable_resolution::instance_callable_object_class(ctx, object)
}
use unset::*;
use array_builtin_args::*;
use weak_string_unions::*;
use builtin_special_args::*;
use call_arg_coercion::*;
pub(crate) use call_arg_coercion::coerce_scalar_arg_to_param_storage;
pub(crate) use constants::{
    constant_deprecations_suppressed, emit_constant_deprecation,
    emit_constant_deprecation_with_line, emit_mt_rand_php_deprecation,
    with_constant_deprecations_suppressed,
};
use positional_spreads::*;
use packed_builtin_args::*;
use named_args::*;
use named_spreads::*;
use variadic_args::*;
use indexed_array_literals::*;
use assoc_array_literals::*;
use match_expr::*;
use array_access::*;
use array_access_types::*;
use ternary_cast::*;
use closures::*;
use closure_calls::*;
use descriptor_calls::*;
use object_construction::*;
use property_access::*;
pub(crate) use property_access::lower_property_write_receiver;
pub(crate) use property_access::lower_ref_assign_program_global;
pub(crate) use property_access::defer_native_property_write_receiver;
pub(crate) use property_access::lower_native_dimension_write_select;
pub(crate) use property_access::lower_native_dimension_incdec_select_from_values;
use property_probes::*;
use method_calls::*;
use closure_binding::*;
use member_receivers::{checked_member_receiver_type, lower_member_receiver, refine_member_receiver};
pub(crate) use member_receivers::refine_member_receiver_at_span;
use reflection_class_calls::*;
use reflection_method_calls::*;
use reflection_property_calls::*;
use reflection_filters::*;
use reflection_constructors::*;
use reflection_static_properties::*;
use class_introspection::*;
use core_introspection::*;
use reflection_new_instance::*;
use nullable_method_calls::*;
use method_metadata::*;
pub(in crate::ir_lower) use method_metadata::method_signature;
use static_method_calls::*;
use scoped_values::*;
use generators::*;
use instanceof_coercions::*;
use merge_temps::*;

pub(crate) use callable_resolution::{
    is_bound_closure_assignment_shape, lower_bound_closure_for_assignment,
};
pub(in crate::ir_lower) use callable_resolution::call_returns_by_reference;
pub(crate) use pending_owners::lower_with_pending_owners;
pub(crate) use branch_conditions::lower_condition;
pub(crate) use call_operand_owners::{
    is_in_flight_owner, pin_in_flight_owners, pinned_transfer_owner, register_owned_call_operand, retire_owned_call_operand,
    root_call_operand, root_owned_call_operand, root_value_for_later_use, unpin_in_flight_owners, unregister_owned_call_operand,
    PinnedInFlightOwner,
};
pub(crate) use property_access::singular_object_class;
pub(crate) use enum_argument_guards::{
    guard_declared_callable_return, guard_declared_callable_value,
    bind_declared_scalar_variadic_entry, guard_declared_callable_variadic_entry,
    guard_reference_argument_value, guard_reference_parameter_entry,
    reference_parameter_needs_entry_guard,
};
pub(crate) use property_access::class_extends_class;
pub(crate) use reflection_new_instance::constructor_signature_for_class_name;
pub(crate) use property_access::packed_receiver_class;
pub(crate) use property_access::extern_receiver_class;
pub(crate) use callable_tracking::{
    lower_callable_array_for_assignment, reflection_arg_array_binding_for_expr,
    reflection_class_binding_for_expr, reflection_function_binding_for_expr,
    reflection_method_binding_for_expr, reflection_property_binding_for_expr,
    static_callable_binding_for_expr,
};
#[allow(unused_imports)]
pub(crate) use callable_tracking::LoweredCallableArrayAssignment;
pub(crate) use closures::{body_contains_eval_call, lower_closure_for_assignment};
pub(crate) use indexed_array_literals::{
    array_literal_type_for_ir, is_pointer_array_destination, lower_array_literal_with_expected_type,
    lower_expr_for_destination,
};
pub(crate) use array_access::{
    array_access_element_result_type, index_expr_key_type,
    lower_array_access_from_lowered_receiver,
    lower_by_ref_foreach_element_source,
};
pub(crate) use array_access_types::type_satisfies_array_access_for_ir;
pub(crate) use assignments::lower_null_coalesce_update_stmt;
pub(crate) use assignments::lower_null_coalesce_update_stmt_to;
pub(crate) use weak_map_places::lower_weak_map_incdec_stmt;
pub(crate) use weak_map_places::lower_weak_map_append;
pub(crate) use weak_map_places::lower_weak_map_denied_append;
use weak_map_places::lower_weak_map_incdec_expression;
pub(crate) use instanceof_coercions::{
    coerce_array_key_to_int_at_span, coerce_to_int_at_span, coerce_to_string_at_span,
};
pub(crate) use merge_temps::emit_bool_literal;
pub(in crate::ir_lower) use merge_temps::{store_value_into_temp, take_owned_temp};
pub(crate) use prepared_binary::lower_prepared_binary;
pub(crate) use array_access::lower_array_access_from_values;
pub(crate) use property_access::{
    borrow_native_xml_property_receiver,
    coerce_runtime_property_name,
    lower_property_get_from_value, lower_dynamic_property_fetch_from_operands,
    lower_native_xml_property_write_fetch,
    lower_owned_ref_assign_array_elem, lower_ref_assign_array_elem, lower_ref_assign_call,
    lower_ref_assign_property, lower_ref_assign_static_property,
    prepare_scoped_addressable_ref_array_receiver, static_property_result_type,
};
pub(crate) use property_fetch_for_write::{
    is_static_property_write_chain, lower_static_property_write_chain,
    lower_static_property_write_chain_with_operands,
    by_ref_foreach_property_source_is_addressable, lower_by_ref_foreach_property_source,
    lower_nested_assignment_property_source, nested_property_has_boxed_root,
};
pub(crate) use string_concat::string_value_needs_persistence;
pub(crate) use string_concat::persist_pending_string;
pub(super) use assoc_array_literals::{
    array_access_expr_value_type_for_ir, method_call_expr_type_for_ir,
    property_access_expr_type_for_ir,
};
pub(super) use call_return_types::call_return_type;
pub(super) use scalar_param_guards::install_param_decl_lines;
pub(crate) use scalar_param_guards::GuardDispatch;
pub(super) use call_return_types::eir_user_function_return_type;
pub(super) use method_metadata::closure_return_method_call_type;
pub(super) use nullsafe_chain::result_storage_type as nullsafe_chain_result_storage_type;
pub(super) use merge_temps::coerce_container_to_mixed_payload;
pub(super) use nullable_method_calls::lower_dynamic_method_call_with_receiver;
pub(super) use static_method_calls::static_method_call_expr_type_for_ir;
pub(crate) use static_method_calls::static_receiver_class_name;

/// Lowers an expression and returns its EIR value.
pub(crate) fn lower_expr(ctx: &mut LoweringContext<'_, '_>, expr: &Expr) -> LoweredValue {
    // The callback and the arguments of a `forward_static_call*()` call whose binding is
    // lowered coercively are evaluated in the calling file's own mode.
    if let Some(strict_types) = ctx.caller_argument_strict_types.take() {
        let profile = crate::source::SourceProfile {
            mode: crate::source::current_parse_mode(),
            strict_types,
        };
        let value = crate::source::with_parse_mode(profile, || lower_expr(ctx, expr));
        ctx.caller_argument_strict_types = Some(strict_types);
        return value;
    }
    ctx.expression_depth += 1;
    let value = lower_expr_inner(ctx, expr);
    ctx.expression_depth -= 1;
    value
}

/// Returns whether the process entry point has already populated the named storage.
fn entry_initialized_local(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    (ctx.in_main && matches!(name, "argc" | "argv"))
        || crate::superglobals::is_superglobal(name)
        || ctx.extern_globals.contains_key(name)
}

/// Reads an undefined variable as `null` and emits PHP 8's E_WARNING at this call site.
fn lower_undefined_variable_read(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    expr: &Expr,
) -> LoweredValue {
    // `isset()` and the left operand of `??` are PHP's silent probes: they name storage that
    // may never have been declared, and answer null/false without an Undefined variable warning.
    if ctx.suppresses_undefined_reads(name, expr.span) {
        return lower_null(ctx, expr);
    }
    let message = format!("Warning: Undefined variable ${name}\n");
    let data = ctx.intern_string(&message);
    let warning = ctx.emit_value(
        Op::ConstStr,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Str,
        Op::ConstStr.default_effects(),
        Some(expr.span),
    );
    ctx.emit_void(
        Op::RuntimeCall,
        vec![warning.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::WriteDiagnostic)),
        crate::ir::Effects::all(),
        Some(expr.span),
    );
    lower_null(ctx, expr)
}

/// Reads a prepared conditional global through its runtime definedness flag, warning like
/// PHP when the declaration or an assignment has not executed on this path.
fn lower_dynamic_global_read(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    expr: &Expr,
) -> LoweredValue {
    let Some(flag_name) = ctx.dynamic_global_flag(name) else {
        return lower_local_value(ctx, name, expr.span);
    };
    let flag = ctx.load_local(&flag_name, Some(expr.span));
    let defined_block = ctx
        .builder
        .create_named_block("dynamic_global.defined", Vec::new());
    let missing_block = ctx
        .builder
        .create_named_block("dynamic_global.missing", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("dynamic_global.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: flag.value,
        then_target: defined_block,
        then_args: Vec::new(),
        else_target: missing_block,
        else_args: Vec::new(),
    });
    let result_type = ctx.local_type(name);
    let temp_name = ctx.declare_owned_hidden_temp(result_type.clone());
    let split_initialized = ctx.initialized_slots_snapshot();
    let mut join = crate::ir_lower::stmt::ExprBranchJoin::at_split(ctx);

    ctx.builder.position_at_end(defined_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    join.enter_arm(ctx);
    let value = lower_local_value(ctx, name, expr.span);
    store_value_into_temp(ctx, &temp_name, result_type.clone(), value, expr.span);
    let defined_reachable = !ctx.builder.insertion_block_is_terminated();
    let defined_initialized = ctx.initialized_slots_snapshot();
    join.leave_arm(ctx);

    ctx.builder.position_at_end(missing_block);
    ctx.restore_initialized_slots(split_initialized.clone());
    join.enter_arm(ctx);
    let missing = if ctx.suppresses_undefined_reads(name, expr.span) {
        lower_null(ctx, expr)
    } else {
        lower_undefined_variable_read(ctx, name, expr)
    };
    store_value_into_temp(ctx, &temp_name, result_type, missing, expr.span);
    let missing_reachable = !ctx.builder.insertion_block_is_terminated();
    let missing_initialized = ctx.initialized_slots_snapshot();
    join.leave_arm(ctx);

    join.finish(ctx, merge, expr.span);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(
        &split_initialized,
        defined_initialized,
        defined_reachable,
        missing_initialized,
        missing_reachable,
    ));
    take_owned_temp(ctx, &temp_name, expr.span)
}

/// Reads an undefined program global as `null` and emits PHP 8's `Undefined global variable`
/// warning at this call site.
pub(super) fn lower_undefined_global_read(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    expr: &Expr,
) -> LoweredValue {
    let message = format!("Warning: Undefined global variable ${name}\n");
    let data = ctx.intern_string(&message);
    let warning = ctx.emit_value(
        Op::ConstStr,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Str,
        Op::ConstStr.default_effects(),
        Some(expr.span),
    );
    ctx.emit_void(
        Op::RuntimeCall,
        vec![warning.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::WriteDiagnostic)),
        crate::ir::Effects::all(),
        Some(expr.span),
    );
    lower_null(ctx, expr)
}

/// Dispatches one expression while its reference-call context remains distinct from nested operands.
fn lower_expr_inner(ctx: &mut LoweringContext<'_, '_>, expr: &Expr) -> LoweredValue {
    if let Some(value) = nullsafe_chain::lower(ctx, expr) {
        return value;
    }

    match &expr.kind {
        ExprKind::Runtime(_) => unreachable!("runtime fragment syntax must be lowered by Magician"),
        ExprKind::Reference(inner) => lower_expr(ctx, inner),
        // `IncludeValue` is a transient parser node fully expanded by the resolver;
        // it can never reach this pass.
        ExprKind::IncludeValue { .. } => unreachable!(
            "ExprKind::IncludeValue must be expanded by the resolver"
        ),
        ExprKind::StringLiteral(value) => lower_string_literal(ctx, value, expr),
        ExprKind::IntLiteral(value) => lower_int_literal(ctx, *value, expr),
        ExprKind::FloatLiteral(value) => lower_float_literal(ctx, *value, expr),
        ExprKind::BoolLiteral(value) => lower_bool_literal(ctx, *value, expr),
        ExprKind::Null => lower_null(ctx, expr),
        ExprKind::Variable(name) if name == "GLOBALS" => lower_globals_read(ctx, expr),
        ExprKind::Variable(name) => super::scoped_writes::take_value(ctx, name, expr.span)
            .unwrap_or_else(|| {
                // A slot created by an earlier store, or one of the names the process entry
                // point pre-populates, is a real local. A name the checker only learned from
                // a later assignment has no storage yet, so it takes PHP's undefined-variable
                // warning path instead of reading an uninitialized frame slot.
                // An eval-scope read has no frame slot by design; its storage lives in the
                // active eval scope, so it is initialized even when `has_local_slot` is false.
                // A read the checker typed as anything but null is a loop-carried binding whose
                // store (a `for` update, for example) has not been lowered yet. Allocate its
                // slot from that typed read instead of warning: the checker already decided the
                // assignment reaches every read that matters.
                if ctx.dynamic_global_flag(name).is_some() {
                    return lower_dynamic_global_read(ctx, name, expr);
                }
                let checker_read = ctx.local_value_read_types.get(&(
                    ctx.loop_storage_scope.clone(),
                    expr.span,
                    name.to_string(),
                ));
                if ctx.has_local_slot(name)
                    || ctx.reads_from_eval_scope(name)
                    || ctx.has_eval_barrier()
                    || entry_initialized_local(ctx, name)
                    || checker_read.is_some_and(|ty| *ty != PhpType::Void)
                {
                    lower_local_value(ctx, name, expr.span)
                } else {
                    lower_undefined_variable_read(ctx, name, expr)
                }
            }),
        ExprKind::BinaryOp { left, op, right } => lower_binary(ctx, left, op, right, expr),
        ExprKind::InstanceOf { value, target } => lower_instanceof(ctx, value, target, expr),
        ExprKind::Negate(inner) => lower_numeric_unary(ctx, inner, Op::INeg, Op::FNeg, expr),
        ExprKind::Not(inner) => lower_not(ctx, inner, expr),
        ExprKind::BitNot(inner) => lower_int_unary(ctx, inner, Op::IBitNot, expr),
        ExprKind::Throw(inner) => lower_throw_expr(ctx, inner, expr),
        ExprKind::ErrorSuppress(inner) => lower_error_suppress(ctx, inner, expr),
        ExprKind::Print(inner) => lower_print(ctx, inner, expr),
        ExprKind::NullCoalesce { value, default } => {
            lower_null_coalesce(ctx, value, default, expr)
        }
        ExprKind::Pipe { value, callable } => lower_pipe(ctx, value, callable, expr),
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            conditional_value_temp,
        } => lower_assignment_expr(
            ctx,
            target,
            value,
            result_target.as_deref(),
            prelude,
            conditional_value_temp.as_deref(),
            expr,
        ),
        ExprKind::PreIncrement(name) => lower_inc_dec(ctx, name, true, false, expr),
        ExprKind::PostIncrement(name) => lower_inc_dec(ctx, name, true, true, expr),
        ExprKind::PreDecrement(name) => lower_inc_dec(ctx, name, false, false, expr),
        ExprKind::PostDecrement(name) => lower_inc_dec(ctx, name, false, true, expr),
        ExprKind::FunctionCall { name, args } => lower_function_call(ctx, name, args, expr),
        ExprKind::ArrayLiteral(items) => lower_array_literal(ctx, items, expr),
        ExprKind::ArrayLiteralAssoc(pairs) => lower_assoc_array_literal(ctx, pairs, expr),
        ExprKind::ArrayLiteralMixed(entries) => lower_mixed_array_literal(ctx, entries, expr),
        ExprKind::Match { subject, arms, default } => lower_match(ctx, subject, arms, default.as_deref(), expr),
        ExprKind::ArrayAccess { array, index } => lower_array_access(ctx, array, index, expr),
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            lower_ternary(ctx, condition, then_expr, else_expr, expr)
        }
        ExprKind::ShortTernary { value, default } => {
            lower_short_ternary(ctx, value, default, expr)
        }
        ExprKind::Cast { target, expr: inner } => lower_cast(ctx, target, inner, expr),
        ExprKind::Closure {
            params,
            variadic,
            variadic_by_ref,
            return_type,
            body,
            captures,
            capture_refs,
            is_static,
            ..
        } => lower_closure(
            ctx,
            params,
            variadic.as_deref(),
            *variadic_by_ref,
            return_type.as_ref(),
            body,
            captures,
            capture_refs,
            expr,
            *is_static,
        ),
        ExprKind::NamedArg { value, .. } => lower_expr(ctx, value),
        ExprKind::Spread(inner) => lower_expr(ctx, inner),
        ExprKind::ClosureCall { var, args } => lower_closure_call(ctx, var, args, expr),
        ExprKind::ExprCall { callee, args } => lower_expr_call(ctx, callee, args, expr),
        ExprKind::ConstRef(name) => constants::lower_const_ref(ctx, name, expr),
        // `new Box<int>()` is rewritten to a `NewObject` naming the instantiated class long
        // before lowering; a template has no storage layout to construct.
        ExprKind::NewGeneric { .. } => unreachable!(
            "ExprKind::NewGeneric must be instantiated by generics::classes"
        ),
        ExprKind::NewObject { class_name, args } => lower_new_object(ctx, class_name, args, expr),
        ExprKind::Clone(inner) => lower_clone(ctx, inner, expr),
        ExprKind::NewDynamic { name_expr, args } => {
            lower_new_dynamic(ctx, name_expr, args, expr)
        }
        ExprKind::NewDynamicObject { class_name, fallback_class, required_parent, args } => {
            lower_new_dynamic_object(ctx, class_name, fallback_class, required_parent, args, expr)
        }
        ExprKind::PropertyAccess { object, property } => lower_property_get(ctx, object, property, Op::PropGet, expr),
        ExprKind::DynamicPropertyAccess { object, property } => lower_dynamic_property_get(ctx, object, property, expr),
        ExprKind::NullsafePropertyAccess { object, property } => {
            lower_property_get(ctx, object, property, Op::NullsafePropGet, expr)
        }
        ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            lower_dynamic_property_get(ctx, object, property, expr)
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            lower_static_property_get(ctx, receiver, property, expr)
        }
        ExprKind::MethodCall {
            object,
            method,
            args,
        } => lower_method_call(ctx, object, method, args, Op::MethodCall, expr, false),
        ExprKind::NullsafeMethodCall {
            object,
            method,
            args,
        } => lower_nullsafe_method_call(ctx, object, method, args, expr),
        ExprKind::NullsafeDynamicMethodCall { .. } => {
            unreachable!("nullsafe dynamic method calls are lowered as a nullsafe postfix chain")
        }
        ExprKind::StaticMethodCall {
            receiver,
            method,
            args,
        } => lower_static_method_call(ctx, receiver, method, args, expr),
        ExprKind::FirstClassCallable(target) => lower_first_class_callable(ctx, target, expr),
        ExprKind::This => ctx.load_local("this", Some(expr.span)),
        ExprKind::PtrCast { target_type, expr: inner } => lower_ptr_cast(ctx, target_type, inner, expr),
        ExprKind::BufferNew { element_type, len } => lower_buffer_new(ctx, element_type, len, expr),
        ExprKind::ClassConstant { receiver } => lower_class_constant(ctx, receiver, expr),
        ExprKind::ObjectClassName { object } => lower_object_class_name(ctx, object, expr),
        ExprKind::ScopedConstantAccess { receiver, name } => {
            lower_scoped_constant(ctx, receiver, name, expr)
        }
        ExprKind::NewScopedObject { receiver, args } => lower_new_scoped_object(ctx, receiver, args, expr),
        ExprKind::MagicConstant(kind) => lower_magic_constant(ctx, kind, expr),
        ExprKind::Yield { key, value } => lower_yield(ctx, key.as_deref(), value.as_deref(), expr),
        ExprKind::YieldFrom(inner) => lower_yield_from(ctx, inner, expr),
    }
}

/// Returns the effect set for one arithmetic opcode, dropping `MAY_THROW` when the right
/// operand is a literal that provably cannot raise PHP's arithmetic errors.
///
/// `Op::default_effects()` is opcode-level and must stay conservative: `/`, `%`, `<<`, and `>>`
/// can all raise a catchable error, so a value produced by them is not removable, hoistable, or
/// CSE-able. That would needlessly pessimize the common `$x << 3` / `$x / 2` shapes, where the
/// literal right operand rules the error out at compile time — the same test the AST effect
/// model (`optimize::effects::binary_op_may_throw`) applies. `MAY_FATAL` is left untouched so
/// the division opcodes keep exactly the impurity they had before the guards existed.
fn arithmetic_effects(op: Op, right: &Expr) -> Effects {
    let cannot_raise = match op {
        Op::IDiv | Op::ISDiv | Op::ISMod | Op::FDiv => matches!(
            &right.kind,
            ExprKind::IntLiteral(value) if *value != 0
        ) || matches!(
            &right.kind,
            ExprKind::FloatLiteral(value) if *value != 0.0
        ),
        Op::IShl | Op::IShrA => matches!(
            &right.kind,
            ExprKind::IntLiteral(value) if *value >= 0
        ),
        _ => false,
    };
    let effects = op.default_effects();
    if cannot_raise {
        effects.difference(Effects::MAY_THROW)
    } else {
        effects
    }
}

/// Lowers PHP's `++` / `--` on a value that may hold a string at runtime.
///
/// The operand is either a concrete `Str` load or a boxed `Mixed` load, and the result is
/// always a boxed `Mixed` cell: PHP's string increment can change the value's type
/// (`"9"++` is `int(10)`, `"az"++` is `"ba"`), so no concrete slot can hold both outcomes.
/// The `i64` immediate is the delta the runtime helper applies (`+1` or `-1`).
fn lower_str_inc_dec(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    increment: bool,
    expr: &Expr,
) -> LoweredValue {
    ctx.emit_value(
        Op::StrIncDec,
        vec![value.value],
        Some(Immediate::I64(if increment { 1 } else { -1 })),
        PhpType::Mixed,
        Op::StrIncDec.default_effects(),
        Some(expr.span),
    )
}

/// Lowers `++`/`--` on a float local as PHP's `$f = $f ± 1.0`.
///
/// PHP never promotes or demotes a float here: the local stays a float and the operator
/// adds or subtracts exactly one. Post-forms return the value loaded before the store,
/// pre-forms re-read the local so the new value is the expression's result.
fn lower_float_inc_dec(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    increment: bool,
    post: bool,
    old: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    let one = lower_float_literal(ctx, 1.0, expr);
    let op = if increment { Op::FAdd } else { Op::FSub };
    let new = ctx
        .builder
        .emit_with_effects(
            op,
            vec![old.value, one.value],
            None,
            IrType::F64,
            PhpType::Float,
            Ownership::NonHeap,
            op.default_effects(),
            Some(expr.span),
        )
        .expect("float inc/dec produces a value");
    let new = LoweredValue { value: new, ir_type: IrType::F64 };
    ctx.store_local(name, new, PhpType::Float, Some(expr.span));
    if post {
        old
    } else {
        ctx.load_local(name, Some(expr.span))
    }
}

/// Resolves the result type of a builtin reached through a resolved static callable binding.
///
/// A callable binding has already collapsed the source argument list into lowered operands, so the
/// registry descriptor is consulted with an empty AST argument list; builtins whose result type is
/// argument-VALUE dependent therefore fall back to the typed runtime target's
/// representation-safe layout instead of the broad declared `returns` type. Without this, a
/// container-returning builtin invoked as `$f = 'array_slice'; $f($a, 1, 2)` reached the backend
/// typed `mixed` while a direct `array_slice($a, 1, 2)` call reached it typed `array<mixed>`.
///
/// The checker's per-span result map is deliberately NOT consulted here. On this path `span`
/// identifies the DISPATCHING expression — `call_user_func(...)` or `$f(...)` — not this builtin,
/// so the type recorded there is the dispatcher's own result. When the checker cannot resolve the
/// callback statically (a variable holding the name, which constant propagation only turns into a
/// literal after checking) that entry is `call_user_func()`'s runtime-opaque `mixed`, and adopting
/// it labels a raw scalar/array return as a boxed Mixed cell: `$g = 'array_reverse';
/// call_user_func($g, [1, 2, 3])` printed `bool(true)`, and the same shape over a `bool`-returning
/// builtin crashed on the boxed-cell dereference.
fn static_callable_builtin_result_type(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    operands: &[crate::ir::ValueId],
    span: Span,
) -> PhpType {
    // The checker's result for THIS span is authoritative here just as it is for a builtin
    // written out at its own call site: a first-class callable to a builtin resolves to a direct
    // call, so the site has its own argument types and the contract has already answered from
    // them. Passing `None` took the DECLARED return type instead, which for any builtin whose
    // result depends on its arguments is a different type -- `array_slice($assoc, 1, 2)` returns
    // an associative array where the declaration says `array`, and lowering then refused the
    // call outright (issue #1092).
    //
    // Read from the FIRST-CLASS map, never from `builtin_call_types`. That one is keyed by the
    // span of whatever call the checker was inferring, and for `call_user_func($f, ...)` that is
    // the OUTER call: reading it here handed a `bool`-returning builtin's raw result the outer
    // call's `Mixed` label, and the consumer dereferenced it as a pointer.
    let checked = if span.line != 0 {
        ctx.first_class_builtin_call_types
            .get(&span)
            .map(|checked| normalize_value_php_type(checked.clone()))
    } else {
        None
    };
    resolve_registry_builtin_result_type(ctx, name, &[], operands, span, checked)
        .unwrap_or_else(|| call_return_type(ctx, name, operands))
}

/// Lowers `isset($object->declaredProperty)` for a DECLARED (typed) property slot.
///
/// PHP answers `false` for a typed property that is uninitialized — either because it
/// never got a value or because `unset()` removed it — WITHOUT raising the
/// "must not be accessed before initialization" error that a plain read raises. The
/// slot probe therefore runs first, and the ordinary null-check read is only reached
/// on the initialized branch.
fn lower_initialized_property_isset(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    arg: &Expr,
) -> LoweredValue {
    let temp_name = ctx.declare_hidden_temp(PhpType::Bool);
    let uninitialized_block = ctx
        .builder
        .create_named_block("isset.property.uninitialized", Vec::new());
    let read_block = ctx
        .builder
        .create_named_block("isset.property.read", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("isset.property.merge", Vec::new());
    let data = ctx.intern_string(property);
    let initialized = ctx.emit_value(
        Op::PropInitialized,
        vec![object.value],
        Some(Immediate::Data(data)),
        PhpType::Bool,
        Op::PropInitialized.default_effects(),
        Some(arg.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: initialized.value,
        then_target: read_block,
        then_args: Vec::new(),
        else_target: uninitialized_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(uninitialized_block);
    // The READ arm hands the receiver to `lower_property_get_from_value`, which consumes it. This
    // arm answers without reading, so an OWNING receiver has nowhere to go and leaked one object
    // per call: `isset(mk()->p)` three times reported `allocs=3 frees=0`, where the same program
    // with an INITIALIZED property closed at 3/3.
    //
    // `value_is_owning_temporary` is the gate, the same one the nullsafe chain uses where it
    // diverts past whatever would have consumed its receiver. A type-gated release is NOT enough:
    // a `?C` parameter represents as a boxed Mixed and passes that test while being BORROWED, so
    // releasing it here freed the receiver the next statement still needed —
    // `isset($c->p); $c->p ??= new P();` died with `Attempt to assign property "p" on null`,
    // measured before this gate was added.
    if ctx.value_is_owning_temporary(object) {
        crate::ir_lower::ownership::release_if_owned(ctx, object, Some(arg.span));
    }
    let false_value = emit_bool_literal(ctx, false, Some(arg.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, false_value, arg.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(read_block);
    let read_value = lower_property_get_from_value(ctx, object, property, Op::PropGet, arg);
    let is_set = emit_builtin_call_value(
        ctx,
        "isset",
        vec![read_value.value],
        PhpType::Int,
        arg.span,
        None,
    );
    let is_set = ctx.truthy_consuming(is_set, Some(arg.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, is_set, arg.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp_name, arg.span)
}

/// Lowers `isset(S::$s)` for a DECLARED (typed) STATIC property slot.
///
/// The static twin of `lower_initialized_property_isset`, and needed for the same reason: a
/// typed static property starts uninitialized, PHP answers `false` there without raising, and
/// the ordinary static read carries a fatal guard the lowering could not route around until
/// `Op::StaticPropInitialized` existed.
fn lower_initialized_static_property_isset(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    arg: &Expr,
) -> LoweredValue {
    if let Some(error) = crate::ir_lower::property_default_errors::for_receiver(ctx, receiver, arg.span) {
        return error;
    }
    let temp_name = ctx.declare_hidden_temp(PhpType::Bool);
    let uninitialized_block = ctx
        .builder
        .create_named_block("isset.static_property.uninitialized", Vec::new());
    let read_block = ctx
        .builder
        .create_named_block("isset.static_property.read", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("isset.static_property.merge", Vec::new());
    let name = format!("{}::{}", receiver_name(receiver), property);
    let data = ctx.intern_string(&name);
    let initialized = ctx.emit_value(
        Op::StaticPropInitialized,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Bool,
        Op::StaticPropInitialized.default_effects(),
        Some(arg.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: initialized.value,
        then_target: read_block,
        then_args: Vec::new(),
        else_target: uninitialized_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(uninitialized_block);
    let false_value = emit_bool_literal(ctx, false, Some(arg.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, false_value, arg.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(read_block);
    let read_value = lower_static_property_get(ctx, receiver, property, arg);
    let is_set = emit_builtin_call_value(
        ctx,
        "isset",
        vec![read_value.value],
        PhpType::Int,
        arg.span,
        None,
    );
    let is_set = ctx.truthy_consuming(is_set, Some(arg.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, is_set, arg.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp_name, arg.span)
}

/// Lowers `empty($o->p)` for a DECLARED (typed) INSTANCE property slot.
///
/// The instance twin of `lower_initialized_static_property_empty`, and needed for the same
/// reason: an uninitialized typed slot IS empty in PHP, and the ordinary read that would find
/// that out raises instead. `empty($o->p)` on `class C { public int $p; }` died with
/// `Typed property C::$p must not be accessed before initialization` where PHP answers
/// `bool(true)`. Only the static path probed; this dispatch had no arm for the instance one.
///
/// The uninitialized arm releases an OWNING receiver for the same reason the isset twin does —
/// it answers without the read that would have consumed it — and gates that release on
/// `value_is_owning_temporary`, because a borrowed `?C` receiver represents as a boxed Mixed and
/// a type-gated release frees what the next statement still needs.
fn lower_initialized_property_empty(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    construct: &str,
    arg: &Expr,
) -> LoweredValue {
    let temp_name = ctx.declare_hidden_temp(PhpType::Bool);
    let uninitialized_block = ctx
        .builder
        .create_named_block("empty.property.uninitialized", Vec::new());
    let read_block = ctx
        .builder
        .create_named_block("empty.property.read", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("empty.property.merge", Vec::new());
    let data = ctx.intern_string(property);
    let initialized = ctx.emit_value(
        Op::PropInitialized,
        vec![object.value],
        Some(Immediate::Data(data)),
        PhpType::Bool,
        Op::PropInitialized.default_effects(),
        Some(arg.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: initialized.value,
        then_target: read_block,
        then_args: Vec::new(),
        else_target: uninitialized_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(uninitialized_block);
    if ctx.value_is_owning_temporary(object) {
        crate::ir_lower::ownership::release_if_owned(ctx, object, Some(arg.span));
    }
    let true_value = emit_bool_literal(ctx, true, Some(arg.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, true_value, arg.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(read_block);
    let read_value = lower_property_get_from_value(ctx, object, property, Op::PropGet, arg);
    let empty_value = lazy_isset::lower_empty_of_probed_value(ctx, read_value, construct, arg);
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, empty_value, arg.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp_name, arg.span)
}

/// Lowers `empty(S::$s)` for a DECLARED (typed) STATIC property slot: an uninitialized slot is
/// empty, and saying so must not go through the read whose backend guard is fatal.
fn lower_initialized_static_property_empty(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    construct: &str,
    arg: &Expr,
) -> LoweredValue {
    if let Some(error) = crate::ir_lower::property_default_errors::for_receiver(ctx, receiver, arg.span) {
        return error;
    }
    let temp_name = ctx.declare_hidden_temp(PhpType::Bool);
    let uninitialized_block = ctx
        .builder
        .create_named_block("empty.static_property.uninitialized", Vec::new());
    let read_block = ctx
        .builder
        .create_named_block("empty.static_property.read", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("empty.static_property.merge", Vec::new());
    let name = format!("{}::{}", receiver_name(receiver), property);
    let data = ctx.intern_string(&name);
    let initialized = ctx.emit_value(
        Op::StaticPropInitialized,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Bool,
        Op::StaticPropInitialized.default_effects(),
        Some(arg.span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: initialized.value,
        then_target: read_block,
        then_args: Vec::new(),
        else_target: uninitialized_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(uninitialized_block);
    let true_value = emit_bool_literal(ctx, true, Some(arg.span));
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, true_value, arg.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(read_block);
    let read_value = lower_static_property_get(ctx, receiver, property, arg);
    let empty_value = lazy_isset::lower_empty_of_probed_value(ctx, read_value, construct, arg);
    store_value_into_temp(ctx, &temp_name, PhpType::Bool, empty_value, arg.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    take_owned_temp(ctx, &temp_name, arg.span)
}

/// Chooses how to unset an undeclared name on an `#[AllowDynamicProperties]` class.
///
/// PHP consults `__unset()` for such a name only when the dynamic property is ABSENT at
/// the unset site, and removes the hash entry silently when it is present — a decision
/// that depends on runtime state. A class that declares `__unset()` therefore keeps the
/// explicit unsupported diagnostic instead of silently picking one of the two behaviors;
/// a class without `__unset()` can only ever take the removal path.
fn dynamic_property_unset_action(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
) -> UnsetPropertyAction {
    if class_method_signature(ctx, class_name, &php_symbol_key("__unset")).is_some() {
        return UnsetPropertyAction::Fallback;
    }
    UnsetPropertyAction::RemoveDynamic
}


/// Replaces arguments whose declared-parameter binding is decided by their literal spelling.
///
/// Runs before any argument is lowered so a constant bound to `int`/`float` is emitted already
/// coerced. Callable-name strings are handled at their parameter storage boundary. Positional and
/// named arguments are both handled; a spread makes the positional mapping unknowable, so the
/// remaining arguments are left alone.
///
/// Returns `None` when nothing needed rewriting, which is the overwhelmingly common case.
fn rewrite_literal_param_bindings(sig: &FunctionSig, args: &[Expr]) -> Option<Vec<Expr>> {
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    let mut rewritten: Option<Vec<Expr>> = None;
    let mut positional_idx = 0usize;
    let mut positional_known = true;
    for (arg_idx, arg) in args.iter().enumerate() {
        let (param_idx, value) = match &arg.kind {
            ExprKind::Spread(_) => {
                positional_known = false;
                continue;
            }
            ExprKind::NamedArg { name, value } => {
                let Some(param_idx) = sig
                    .params
                    .iter()
                    .take(regular_param_count)
                    .position(|(param_name, _)| param_name == name)
                else {
                    continue;
                };
                (param_idx, value.as_ref())
            }
            _ => {
                if !positional_known {
                    continue;
                }
                let param_idx = positional_idx;
                positional_idx += 1;
                (param_idx, arg)
            }
        };
        if param_idx >= regular_param_count
            || !sig.declared_params.get(param_idx).copied().unwrap_or(false)
            || sig.ref_params.get(param_idx).copied().unwrap_or(false)
        {
            continue;
        }
        let Some((_, param_ty)) = sig.params.get(param_idx) else {
            continue;
        };
        let Some(bound) = crate::types::param_binding::rewrite_literal_param_binding(param_ty, value)
        else {
            continue;
        };
        let slots = rewritten.get_or_insert_with(|| args.to_vec());
        slots[arg_idx] = match &arg.kind {
            ExprKind::NamedArg { name, .. } => Expr::new(
                ExprKind::NamedArg {
                    name: name.clone(),
                    value: Box::new(bound),
                },
                arg.span,
            ),
            _ => bound,
        };
    }
    rewritten
}

/// Lowers one of PHP's six internal-array-pointer builtins as a cursor-slot operation.
///
/// The builtin is selected through the registry's typed
/// `BuiltinArgumentLowering::ArrayInternalPointer(op)` descriptor, never by matching the
/// PHP name here, so the six stay distinguishable as metadata all the way down.
///
/// The receiver's internal pointer is a hidden `Int` frame slot beside the array local
/// (`LoweringContext::array_pointer_cursor_slot`). A read (`key`/`current`) loads that
/// cursor and boxes the key/value at it; a seek (`next`/`prev`/`reset`/`end`) first calls
/// `ArrayPtrSeek` to compute the new cursor, stores it back, and then boxes the value at
/// the new position — the same two-step shape PHP's own implementations use.
///
/// Returns `None` for anything this path cannot own (named/spread arguments or a wrong
/// argument count) so the generic builtin path still runs. The checker has already rejected
/// addressable receivers such as properties and array elements with a source-level diagnostic
/// (`crate::builtins::array::internal_pointer`); temporary call/match/ternary results reach
/// this path and are materialized into a hidden local above.
fn lower_array_internal_pointer(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let canonical = php_symbol_key(name.trim_start_matches('\\'));
    let op = match crate::builtins::registry::lookup(&canonical)
        .map(|def| def.spec.semantics.argument_lowering)
    {
        Some(crate::builtins::semantics::BuiltinArgumentLowering::ArrayInternalPointer(op)) => op,
        _ => return None,
    };
    if args.len() != 1
        || crate::types::call_args::has_named_args(args)
        || args.iter().any(is_spread_arg)
    {
        return None;
    }
    // php-src accepts any object for these helpers, emits the deprecation, and returns
    // false without moving a cursor. The checker admits the FFI classes; their lowering
    // must not treat the receiver as an array container.
    let object_receiver = match &args[0].kind {
        ExprKind::Variable(variable) => matches!(ctx.local_type(variable), PhpType::Object(_)),
        _ => false,
    };
    if object_receiver {
        let value = lower_expr(ctx, &args[0]);
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(args[0].span));
        return Some(ctx.emit_value(
            Op::ConstBool,
            Vec::new(),
            Some(Immediate::Bool(false)),
            PhpType::Bool,
            Op::ConstBool.default_effects(),
            Some(expr.span),
        ));
    }
    // A non-variable receiver (a call result such as `current($xml->xpath(...))`) has no
    // caller-visible cursor, so materialize its value once into a hidden array local. The
    // cursor then lives beside that local exactly like a source variable's.
    let variable = match &args[0].kind {
        ExprKind::Variable(variable) => variable.clone(),
        _ => {
            let value = lower_expr(ctx, &args[0]);
            let ty = ctx.builder.value_php_type(value.value);
            let temp = ctx.declare_hidden_temp(ty.clone());
            store_value_into_temp(ctx, &temp, ty, value, args[0].span);
            temp
        }
    };
    let container = ctx.load_local(&variable, Some(args[0].span));
    let cursor_slot = ctx.array_pointer_cursor_slot(&variable);
    let cursor = ctx
        .builder
        .emit_load_local(cursor_slot, IrType::I64, PhpType::Int);
    let cursor = match op.seek_mode() {
        None => cursor,
        Some(mode) => {
            let mode = ctx.builder.emit_const_i64(mode);
            let moved = ctx.emit_value(
                Op::RuntimeCall,
                vec![container.value, cursor, mode],
                Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(
                    crate::ir::RuntimeFnId::ArrayPtrSeek,
                ))),
                PhpType::Int,
                effects_lookup::runtime_effects(),
                Some(expr.span),
            );
            ctx.builder.emit_store_local(cursor_slot, moved.value);
            moved.value
        }
    };
    let target = if op.reads_key() {
        crate::ir::RuntimeFnId::ArrayPtrKey
    } else {
        crate::ir::RuntimeFnId::ArrayPtrValue
    };
    let result = ctx.emit_value(
        Op::RuntimeCall,
        vec![container.value, cursor],
        Some(Immediate::RuntimeCall(
            crate::ir::RuntimeCallTarget::Function(target),
        )),
        PhpType::Mixed,
        effects_lookup::runtime_effects(),
        Some(expr.span),
    );
    // A later store (an `if` join boxing the local, say) can widen the slot to Mixed after
    // this load was lowered, which turns the concrete load into an owned unbox. Retire it
    // provisionally; builder finalization prunes the release while the slot stays concrete.
    if ctx.value_needs_release_after_use(container) {
        crate::ir_lower::ownership::release_if_owned(ctx, container, Some(expr.span));
    }
    Some(result)
}

pub(crate) use indexed_array_literals::ir_array_storage_type;
pub(crate) use assoc_array_literals::merge_ir_assoc_value_type;
pub(crate) use indexed_array_literals::merge_ir_indexed_element_type;
