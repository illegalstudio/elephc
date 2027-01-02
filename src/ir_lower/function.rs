//! Purpose:
//! Builds EIR function bodies from AST function-like declarations and main code.
//!
//! Called from:
//! - `crate::ir_lower::program` while assembling an EIR module.
//!
//! Key details:
//! - Function parameters are represented as metadata plus initialized PHP local
//!   slots; the Phase 03 EIR contract keeps PHP locals addressable.
//! - Every lowered function leaves all blocks terminated before validation.

use crate::ir::{
    Builder, Function, FunctionFlags, FunctionParam, Immediate, IrType, Module,
    Op, Ownership, Terminator,
};
use crate::ir_lower::context::{
    return_ir_type, type_expr_to_php_type, value_ir_type, ClosureCapture, LoweringContext,
    StaticCallableBinding,
};
use crate::ir_lower::effects_lookup;
use crate::names::php_symbol_key;
use crate::parser::ast::{
    AttributeGroup, BinOp, CastType, ClassMethod, Expr, ExprKind, Program, Stmt, StmtKind,
    TypeExpr,
};
use crate::names::Name;
use crate::span::Span;
use crate::types::{
    collect_attribute_args, collect_attribute_names, CheckResult, ClassInfo, FunctionSig,
    PackedClassInfo, PhpType, ReturnArgAlias, TypeEnv,
};

mod builtin_wrappers;
pub(in crate::ir_lower) use builtin_wrappers::lower_builtin_callable_body;
mod closure_defaults;
pub(crate) use crate::types::deferred_defaults::contains_deferred_error;
mod object_comparisons;
pub(super) use object_comparisons::lower_object_comparison_dispatch;
mod user_wrapper_context;
pub(super) use user_wrapper_context::lower_user_wrapper_context_dispatch;
pub(crate) use builtin_wrappers::{lower_array_merge_callable, lower_boxed_usort_callable, lower_prepared_builtin_callable};
mod interface_adapters;
pub(crate) use interface_adapters::lower_optional_interface_adapters;
mod destructor_discard_adapters;
pub(crate) use destructor_discard_adapters::lower_destructor_discard_adapters;
mod narrowed_vtable_adapters;
pub(crate) use narrowed_vtable_adapters::lower_narrowed_vtable_adapters;

/// AST parameter tuple shape used by function, method, and closure declarations.
type AstParams = [(
    String,
    Option<TypeExpr>,
    Option<crate::parser::ast::Expr>,
    bool,
)];

/// Scope handle a scope-aware AOT eval fragment receives by value.
///
/// Both spellings live in `crate::names` so the EIR producer here and every backend
/// exact-name lookup read one definition, and so both carry the generated-local marker
/// that keeps them out of the fragment's `get_defined_vars()`.
const EVAL_AOT_SCOPE_PARAM: &str = crate::names::EVAL_AOT_SCOPE_LOCAL;

/// Compile-time callable binding to seed for a self-recursive closure capture.
struct RecursiveClosureBinding {
    local_name: String,
    closure_name: String,
    signature: FunctionSig,
    captures: Vec<(String, bool)>,
    return_alias: ReturnArgAlias,
}

/// Lowers the top-level statement list as the synthetic `{main}` EIR function.
pub(crate) fn lower_main(
    program: &Program,
    module: &mut Module,
    check_result: &CheckResult,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) {
    let web = module.web;
    let mut function = Function::new(
        crate::ir::MAIN_FUNCTION_NAME.to_string(),
        IrType::Void,
        PhpType::Void,
    );
    function.flags.is_main = true;
    let all_global_var_names = collect_global_var_names(program);
    let mut function_global_names =
        crate::ir_lower::program::collect_function_global_names(program);
    crate::ir_lower::program::close_function_global_names_over_calls(
        &mut function_global_names,
        &module.functions,
        &module.data.function_names,
    );
    let top_level_env = web_gated_global_env(&check_result.global_env, web);
    let closures = lower_body_into_function(
        &mut function,
        None,
        &mut module.data,
        program,
        top_level_env.clone(),
        top_level_env,
        &check_result.functions,
        &check_result.extern_functions,
        &check_result.extern_globals,
        &check_result.callable_param_sigs,
        &check_result.return_alias_summaries,
        fiber_return_sigs,
        &module.class_infos,
        &check_result.enums,
        &check_result.interfaces,
        &module.declared_trait_names,
        &module.declared_trait_methods,
        &module.declared_trait_properties,
        &check_result.packed_classes,
        &check_result.extern_classes,
        &check_result.throw_access_sites,
        &check_result.builtin_call_types,
        &check_result.closure_generator_spans,
        &check_result.scalar_guard_arg_sites,
        &check_result.array_push_property_plans,
        &check_result.member_receiver_types,
        &check_result.array_append_element_types,
        &check_result.element_value_views,
        &check_result.local_value_read_types,

        &check_result.boxed_reference_promotion_sites,
        &check_result.first_class_builtin_call_types,
        &check_result.generic_call_sites,
        &check_result.loop_storage_types,
        &check_result.string_incdec_locals,
        &check_result.typed_scalar_store_sites,
        &check_result.local_bind_kill_sites,
        &check_result.local_ref_detach_sites,
        &check_result.local_retype_sites,
        &check_result.mixed_storage_store_sites,
        &check_result.sparse_key_write_sites,
        &check_result.array_layout_change_sites,
        &check_result.promotable_arrays,
        crate::types::TOP_LEVEL_SCOPE.to_string(),
        constants,
        None,
        PhpType::Void,
        false,
        &[],
        None,
        true,
        all_global_var_names,
        collect_global_write_names(program),
        Some(function_global_names),
        module.source_path.clone(),
        None,
        web,
    );
    add_closures(module, closures);
    module.add_function(function);
}

/// Returns `global_env` with request-superglobal entries removed unless `web`.
///
/// `check_result.global_env` (the checker's top-level environment) always
/// carries the fixed `AssocArray{Str, Mixed}` type for `$_SERVER`/`$_SESSION`/…
/// because the checker seeds every scope so PHP source can read/write them
/// without a `global` declaration. Only `--web` builds pre-initialize the
/// shared `_eir_global_*` storage those types imply; a non-web `main`/function
/// env must not inherit the seeded type, or a bare read dereferences a
/// zeroed (never-initialized) global as if it were a live Hash pointer and
/// crashes. Stripping the entries here makes the env-derived type lookups
/// fall back to `Mixed`, matching `env_from_signature`'s web gate.
fn web_gated_global_env(global_env: &TypeEnv, web: bool) -> TypeEnv {
    if web {
        return global_env.clone();
    }
    let mut env = global_env.clone();
    for name in crate::superglobals::SUPERGLOBALS {
        env.remove(*name);
    }
    env
}

/// Collects PHP variable names that any function-like STATEMENT body declares with `global`.
///
/// Shared with the CHECKER (`crate::global_decls`), which vetoes ending a top-level binding of one
/// of these names for the same reason lowering refuses to abandon its slot: `global $x;` in some
/// other body reaches the very storage the top-level name uses. One walk keeps the two sides
/// identical, blind spots included — and the blind spots are load-bearing here. This set decides
/// STORAGE CLASS: a name in it moves out of main's frame slot into the `_eir_global_*` symbol,
/// which types it `Mixed`, and the array builtins have pre-existing `Mixed`-array backend gaps, so
/// widening the walk to closure bodies or enum methods broke programs that compile and print PHP's
/// output today (`implode` crashed, `array_sum`/`sort`/`in_array` and friends became a hard backend
/// error). `crate::global_decls`' preamble carries those measurements, the matching reason the
/// checker's veto must not be widened on its own either, and the pre-existing closure-`global`
/// write loss both sides preserve.
fn collect_global_var_names(statements: &[Stmt]) -> std::collections::HashSet<String> {
    crate::global_decls::collect_global_var_names(statements)
}

/// Collects the literal `$GLOBALS['name']` write targets in one body.
fn collect_global_write_names(statements: &[Stmt]) -> std::collections::HashSet<String> {
    crate::global_decls::collect_global_write_names(statements)
}

/// Returns the program-wide global write set extended with one body's own writes.
///
/// Literal eval fragments are not part of the outer program AST, so their `$GLOBALS`
/// assignments have to be merged into the shared set before the fragment is lowered.
fn merged_global_write_names(module: &Module, body: &[Stmt]) -> std::collections::HashSet<String> {
    let mut names = module.program_global_write_names.clone();
    names.extend(collect_global_write_names(body));
    names
}

/// Collects `static` declarations from one callable body in source order.
///
/// Nested functions and classes own their own statics, so the walk stays inside the callable's
/// own control-flow blocks. PHP registers a static variable at compile time even when its
/// declaration sits in an untaken branch, which is why the scan ignores reachability.
fn collect_static_variables(statements: &[Stmt]) -> Vec<crate::ir::StaticVariableInfo> {
    let mut output = Vec::new();
    let mut seen = std::collections::HashSet::new();
    collect_static_variables_into(statements, &mut output, &mut seen);
    output
}

/// Recursively appends the static declarations found in one statement list.
fn collect_static_variables_into(
    statements: &[Stmt],
    output: &mut Vec<crate::ir::StaticVariableInfo>,
    seen: &mut std::collections::HashSet<String>,
) {
    for statement in statements {
        match &statement.kind {
            StmtKind::StaticVar { name, init } => {
                if seen.insert(name.clone()) {
                    output.push(crate::ir::StaticVariableInfo {
                        name: name.clone(),
                        initializer: init.clone(),
                    });
                }
            }
            StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                collect_static_variables_into(then_body, output, seen);
                for (_, body) in elseif_clauses {
                    collect_static_variables_into(body, output, seen);
                }
                if let Some(body) = else_body {
                    collect_static_variables_into(body, output, seen);
                }
            }
            StmtKind::IfDef {
                then_body,
                else_body,
                ..
            } => {
                collect_static_variables_into(then_body, output, seen);
                if let Some(body) = else_body {
                    collect_static_variables_into(body, output, seen);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Foreach { body, .. } => {
                collect_static_variables_into(body, output, seen);
            }
            StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    collect_static_variables_into(body, output, seen);
                }
                if let Some(body) = default {
                    collect_static_variables_into(body, output, seen);
                }
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                collect_static_variables_into(try_body, output, seen);
                for catch in catches {
                    collect_static_variables_into(&catch.body, output, seen);
                }
                if let Some(body) = finally_body {
                    collect_static_variables_into(body, output, seen);
                }
            }
            StmtKind::Synthetic(body) | StmtKind::IncludeOnceGuard { body, .. } => {
                collect_static_variables_into(body, output, seen);
            }
            _ => {}
        }
    }
}

/// Lowers one user-defined function declaration into an EIR function.
pub(crate) fn lower_user_function(
    name: &str,
    is_internal: bool,
    params: &AstParams,
    return_type: Option<&TypeExpr>,
    attributes: &[AttributeGroup],
    body: &[Stmt],
    declaration_span: crate::span::Span,
    module: &mut Module,
    check_result: &CheckResult,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) {
    let web = module.web;
    let fallback = signature_from_ast(params, return_type);
    let signature = check_result.functions.get(name).unwrap_or(&fallback);
    let mut eir_signature =
        eir_signature_with_php_param_contracts(name, signature, &check_result.callable_param_sigs);
    // The body builds a `[null]` it returns with boxed slots, as every caller reads it
    // (`caller_visible_return_type`).
    eir_signature.return_type =
        crate::types::dynamic_params::null_only_container_return_storage(&eir_signature.return_type);
    // A generator's compiled body is a coroutine that returns the value passed
    // to `return` (Mixed, read back via `Generator::getReturn()`), not the
    // `Generator` object itself. The public signature stays `Generator` for
    // callers; only the EIR body return type becomes Mixed so `return $x`
    // lowers to a plain boxed Mixed return instead of a Generator coercion.
    let body_return_type = if is_null_only_return_type(return_type) {
        // A declared `null` return shares EIR's Void storage in the public signature, but its
        // implicit end is PHP's runtime `TypeError`, not a plain void return. Lower the body as
        // Mixed so `terminate_open_block` can emit that throw; callers still ignore the result.
        PhpType::Mixed
    } else {
        generator_body_return_type(body, &eir_signature.return_type, signature.is_generator)
    };
    let body_signature = logical_object_reference_body_signature(signature, &eir_signature);
    let mut function = Function::new(
        name.to_string(),
        return_ir_type(&body_return_type),
        body_return_type.clone(),
    );
    function.declaration_span = Some(declaration_span);
    function.params = function_params(&eir_signature);
    function.flags.is_internal = is_internal;
    function.flags.is_synthetic = is_internal && crate::ftp_prelude::is_private_function(name);
    function.flags.by_ref_return = signature.by_ref_return;
    function.flags.is_null_return = is_null_only_return_type(return_type);
    // A typed promotable clone is the original function to PHP: backtraces and introspection
    // name the original, and `function_exists()` never lists the clone. So is the hidden function
    // the resolver declares for one of an included file.
    function.source_name = crate::generics::promotable_clones::promotable_clone_source_name(name)
        .map(str::to_string)
        .or_else(|| crate::ir_lower::expr::variant_public_name(name));
    function.source_signature = Some(source_signature(name, &eir_signature));
    function.signature = Some(eir_runtime_metadata_signature(&eir_signature));
    function.source_defaults = params.iter().map(|(_, _, default, _)| default.clone()).collect();
    function.static_variables = collect_static_variables(body);
    function.attribute_names = check_result
        .function_attribute_names
        .get(name)
        .cloned()
        .unwrap_or_else(|| collect_attribute_names(attributes));
    function.attribute_args = check_result
        .function_attribute_args
        .get(name)
        .cloned()
        .unwrap_or_else(|| collect_attribute_args(attributes));
    mark_generator_if_needed(
        &mut function,
        body,
        signature.is_generator,
    );
    let closures = lower_body_into_function(
        &mut function,
        None,
        &mut module.data,
        body,
        env_from_signature(&body_signature, web),
        web_gated_global_env(&check_result.global_env, web),
        &check_result.functions,
        &check_result.extern_functions,
        &check_result.extern_globals,
        &check_result.callable_param_sigs,
        &check_result.return_alias_summaries,
        fiber_return_sigs,
        &module.class_infos,
        &check_result.enums,
        &check_result.interfaces,
        &module.declared_trait_names,
        &module.declared_trait_methods,
        &module.declared_trait_properties,
        &check_result.packed_classes,
        &check_result.extern_classes,
        &check_result.throw_access_sites,
        &check_result.builtin_call_types,
        &check_result.closure_generator_spans,
        &check_result.scalar_guard_arg_sites,
        &check_result.array_push_property_plans,
        &check_result.member_receiver_types,
        &check_result.array_append_element_types,
        &check_result.element_value_views,
        &check_result.local_value_read_types,

        &check_result.boxed_reference_promotion_sites,
        &check_result.first_class_builtin_call_types,
        &check_result.generic_call_sites,
        &check_result.loop_storage_types,
        &check_result.string_incdec_locals,
        &check_result.typed_scalar_store_sites,
        &check_result.local_bind_kill_sites,
        &check_result.local_ref_detach_sites,
        &check_result.local_retype_sites,
        &check_result.mixed_storage_store_sites,
        &check_result.sparse_key_write_sites,
        &check_result.array_layout_change_sites,
        &check_result.promotable_arrays,
        name.to_string(),
        constants,
        None,
        body_return_type.clone(),
        signature.declared_return,
        &eir_signature.params,
        None,
        false,
        collect_global_var_names(body),
        module.program_global_write_names.clone(),
        None,
        module.source_path.clone(),
        None,
        web,
    );
    add_closures(module, closures);
    module.add_function(function);
}

/// Lowers one class-like method body into an EIR class-method function.
pub(crate) fn lower_class_method(
    class_name: &str,
    method_name: &str,
    is_static: bool,
    params: &AstParams,
    return_type: Option<&TypeExpr>,
    body: &[Stmt],
    declaration_span: crate::span::Span,
    module: &mut Module,
    check_result: &CheckResult,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) {
    let web = module.web;
    let fallback = signature_from_ast(params, return_type);
    let signature = module
        .class_infos
        .get(class_name)
        .and_then(|class| method_signature(class, method_name, is_static))
        .cloned()
        .unwrap_or(fallback);
    let name = format!("{}::{}", class_name, method_name);
    // Generator methods lower their body as a Mixed-returning coroutine; see
    // `generator_body_return_type`.
    let method_body_return_type = if is_null_only_return_type(return_type) {
        PhpType::Mixed
    } else {
        generator_body_return_type(body, &signature.return_type, signature.is_generator)
    };
    let mut function = Function::new(
        name.clone(),
        return_ir_type(&method_body_return_type),
        method_body_return_type.clone(),
    );
    function.declaration_span = Some(declaration_span);
    function.lexical_class = Some(class_name.to_string());
    let ftp_implementation = module.class_infos.get(class_name).is_some_and(|class| {
        crate::ftp_prelude::is_session_class(class_name, class)
            || crate::ftp_prelude::is_connection_factory(class_name, &crate::names::php_symbol_key(method_name), class)
    });
    function.flags = FunctionFlags {
        is_method: true,
        is_static,
        is_synthetic: ftp_implementation,
        by_ref_return: signature.by_ref_return,
        is_null_return: is_null_only_return_type(return_type),
        ..FunctionFlags::default()
    };
    function.source_signature = Some(source_signature(&name, &signature));
    function.signature = Some(eir_runtime_metadata_signature(&signature));
    function.static_variables = collect_static_variables(body);
    let mut env = env_from_signature(&signature, web);
    let mut body_params = signature.params.clone();
    if is_static {
        // The hidden late-static-binding argument keeps its leading position and its `Int`
        // type; only the NAME is the marked one from `crate::names`, so the slot stays
        // invisible to `get_defined_vars()` and to eval scope synchronization.
        let hidden_called_class =
            (crate::names::CALLED_CLASS_ID_LOCAL.to_string(), PhpType::Int);
        function.params.push(FunctionParam {
            name: hidden_called_class.0.clone(),
            ir_type: value_ir_type(&hidden_called_class.1),
            php_type: hidden_called_class.1.clone(),
            by_ref: false,
            variadic: false,
        });
        env.insert(hidden_called_class.0.clone(), hidden_called_class.1.clone());
        body_params.insert(0, hidden_called_class);
    } else {
        let this_type = PhpType::Object(class_name.to_string());
        function.params.push(FunctionParam {
            name: "this".to_string(),
            ir_type: value_ir_type(&this_type),
            php_type: this_type.clone(),
            by_ref: false,
            variadic: false,
        });
        env.insert("this".to_string(), this_type.clone());
        body_params.insert(0, ("this".to_string(), this_type));
    }
    function.params.extend(function_params(&signature));
    mark_generator_if_needed(
        &mut function,
        body,
        signature.is_generator,
    );
    let closures = lower_body_into_function(
        &mut function,
        None,
        &mut module.data,
        body,
        env,
        web_gated_global_env(&check_result.global_env, web),
        &check_result.functions,
        &check_result.extern_functions,
        &check_result.extern_globals,
        &check_result.callable_param_sigs,
        &check_result.return_alias_summaries,
        fiber_return_sigs,
        &module.class_infos,
        &check_result.enums,
        &check_result.interfaces,
        &module.declared_trait_names,
        &module.declared_trait_methods,
        &module.declared_trait_properties,
        &check_result.packed_classes,
        &check_result.extern_classes,
        &check_result.throw_access_sites,
        &check_result.builtin_call_types,
        &check_result.closure_generator_spans,
        &check_result.scalar_guard_arg_sites,
        &check_result.array_push_property_plans,
        &check_result.member_receiver_types,
        &check_result.array_append_element_types,
        &check_result.element_value_views,
        &check_result.local_value_read_types,

        &check_result.boxed_reference_promotion_sites,
        &check_result.first_class_builtin_call_types,
        &check_result.generic_call_sites,
        &check_result.loop_storage_types,
        &check_result.string_incdec_locals,
        &check_result.typed_scalar_store_sites,
        &check_result.local_bind_kill_sites,
        &check_result.local_ref_detach_sites,
        &check_result.local_retype_sites,
        &check_result.mixed_storage_store_sites,
        &check_result.sparse_key_write_sites,
        &check_result.array_layout_change_sites,
        &check_result.promotable_arrays,
        name.clone(),
        constants,
        Some(class_name.to_string()),
        method_body_return_type.clone(),
        signature.declared_return,
        &body_params,
        None,
        false,
        collect_global_var_names(body),
        module.program_global_write_names.clone(),
        None,
        module.source_path.clone(),
        None,
        web,
    );
    add_closures(module, closures);
    module.class_methods.push(function);
}

/// Returns the local-binding decision maps an eval-AOT fragment lowers against: all three EMPTY.
///
/// A fragment is parsed from a string literal, so every span in it is measured from line 1 of
/// THAT string. Those spans live in a space of their own that no pass over the program ever
/// visits: the ambiguity tally (`checker::binding_decision_ambiguity`) counts the nodes of
/// `program` only, so it cannot see a fragment node and cannot report a collision with one.
///
/// A key that matched anyway would therefore be an ACCIDENT — two unrelated nodes at the same line
/// and column — and acting on it is never right: the fragment's code was never CHECKED, so no
/// decision in these maps was ever made about it. Handing over empty maps is the structural
/// statement of that, and it is observable: the outer program's marked `$b` recorded a store site
/// at 2:1, an eval string's own `$b = 9;` sat at 2:1 of that string, and the mixed pre-declare gave
/// the fragment's unrelated local boxed storage nothing had asked for.
fn eval_aot_decision_maps() -> (
    std::collections::HashMap<Span, std::collections::HashSet<String>>,
    std::collections::HashMap<Span, std::collections::HashSet<String>>,
    std::collections::HashMap<Span, std::collections::HashSet<String>>,
    std::collections::HashMap<Span, std::collections::HashSet<String>>,
    std::collections::HashMap<Span, std::collections::HashSet<String>>,
    std::collections::HashMap<(String, Span), std::collections::HashSet<String>>,
) {
    (
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
        std::collections::HashMap::new(),
    )
}

/// Lowers one no-scope literal eval fragment as an internal EIR function.
pub(crate) fn lower_eval_aot_function(
    name: &str,
    body: &[Stmt],
    module: &mut Module,
    check_result: &CheckResult,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) {
    let return_type = PhpType::Mixed;
    let signature = FunctionSig {
        params: Vec::new(),
        param_type_exprs: Vec::new(),
        param_attributes: Vec::new(),
        defaults: Vec::new(),
        return_type: return_type.clone(),
        declared_return: false,
        by_ref_return: false,
        ref_params: Vec::new(),
        declared_params: Vec::new(),
        variadic: None,
        deprecation: None,
        is_generator: false,
    };
    let mut function = Function::new(
        name.to_string(),
        return_ir_type(&return_type),
        return_type.clone(),
    );
    function.source_signature = Some(source_signature(name, &signature));
    function.signature = Some(eir_runtime_metadata_signature(&signature));
    let (
        bind_kill_sites,
        ref_detach_sites,
        retype_sites,
        mixed_storage_store_sites,
        sparse_key_write_sites,
        boxed_reference_promotion_sites,
    ) = eval_aot_decision_maps();
    let array_layout_change_sites = std::collections::HashMap::new();
    // An eval fragment was never checked, so no promotion decision exists for its locals.
    let promotable_arrays = crate::types::PromotableArrays::default();
    let global_write_names = merged_global_write_names(module, body);
    let closures = lower_body_into_function(
        &mut function,
        None,
        &mut module.data,
        body,
        TypeEnv::new(),
        check_result.global_env.clone(),
        &check_result.functions,
        &check_result.extern_functions,
        &check_result.extern_globals,
        &check_result.callable_param_sigs,
        &check_result.return_alias_summaries,
        fiber_return_sigs,
        &module.class_infos,
        &check_result.enums,
        &check_result.interfaces,
        &module.declared_trait_names,
        &module.declared_trait_methods,
        &module.declared_trait_properties,
        &check_result.packed_classes,
        &check_result.extern_classes,
        &check_result.throw_access_sites,
        &check_result.builtin_call_types,
        &check_result.closure_generator_spans,
        &check_result.scalar_guard_arg_sites,
        &check_result.array_push_property_plans,
        &check_result.member_receiver_types,
        &check_result.array_append_element_types,
        &check_result.element_value_views,
        &check_result.local_value_read_types,

        &boxed_reference_promotion_sites,
        &check_result.first_class_builtin_call_types,
        &check_result.generic_call_sites,
        &check_result.loop_storage_types,
        &check_result.string_incdec_locals,
        &check_result.typed_scalar_store_sites,
        &bind_kill_sites,
        &ref_detach_sites,
        &retype_sites,
        &mixed_storage_store_sites,
        &sparse_key_write_sites,
        &array_layout_change_sites,
        &promotable_arrays,
        crate::types::TOP_LEVEL_SCOPE.to_string(),
        constants,
        None,
        return_type,
        signature.declared_return,
        &[],
        None,
        false,
        collect_global_var_names(body),
        global_write_names.clone(),
        None,
        module.source_path.clone(),
        None,
        module.web,
    );
    add_closures(module, closures);
    module.add_function(function);
}

/// Lowers one literal eval fragment as an internal scope-aware EIR function.
pub(crate) fn lower_eval_aot_scope_function(
    name: &str,
    body: &[Stmt],
    scope_reads: &std::collections::BTreeSet<String>,
    scope_direct_writes: &std::collections::BTreeSet<String>,
    scope_flush_writes: &std::collections::BTreeSet<String>,
    module: &mut Module,
    check_result: &CheckResult,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) {
    let return_type = PhpType::Mixed;
    let use_read_params =
        !scope_reads.is_empty() && scope_direct_writes.is_empty() && scope_flush_writes.is_empty();
    let params = if use_read_params {
        scope_reads
            .iter()
            .map(|name| (name.clone(), PhpType::Mixed))
            .collect::<Vec<_>>()
    } else {
        vec![(EVAL_AOT_SCOPE_PARAM.to_string(), PhpType::Int)]
    };
    let signature = FunctionSig {
        params,
        param_type_exprs: Vec::new(),
        param_attributes: Vec::new(),
        defaults: Vec::new(),
        return_type: return_type.clone(),
        declared_return: false,
        by_ref_return: false,
        ref_params: vec![
            false;
            if use_read_params {
                scope_reads.len()
            } else {
                1
            }
        ],
        declared_params: vec![
            false;
            if use_read_params {
                scope_reads.len()
            } else {
                1
            }
        ],
        variadic: None,
        deprecation: None,
        is_generator: false,
    };
    let mut function = Function::new(
        name.to_string(),
        return_ir_type(&return_type),
        return_type.clone(),
    );
    function.params = function_params(&signature);
    function.source_signature = Some(source_signature(name, &signature));
    function.signature = Some(eir_runtime_metadata_signature(&signature));
    let mut env = TypeEnv::new();
    for (param_name, param_type) in &signature.params {
        env.insert(param_name.clone(), param_type.clone());
    }
    let eval_scope_reads = (!use_read_params).then(|| {
        (
            EVAL_AOT_SCOPE_PARAM.to_string(),
            scope_reads.iter().cloned().collect(),
            scope_direct_writes.iter().cloned().collect(),
            scope_flush_writes.clone(),
        )
    });
    let (
        bind_kill_sites,
        ref_detach_sites,
        retype_sites,
        mixed_storage_store_sites,
        sparse_key_write_sites,
        boxed_reference_promotion_sites,
    ) = eval_aot_decision_maps();
    let array_layout_change_sites = std::collections::HashMap::new();
    // An eval fragment was never checked, so no promotion decision exists for its locals.
    let promotable_arrays = crate::types::PromotableArrays::default();
    let global_write_names = merged_global_write_names(module, body);
    let closures = lower_body_into_function(
        &mut function,
        None,
        &mut module.data,
        body,
        env,
        check_result.global_env.clone(),
        &check_result.functions,
        &check_result.extern_functions,
        &check_result.extern_globals,
        &check_result.callable_param_sigs,
        &check_result.return_alias_summaries,
        fiber_return_sigs,
        &module.class_infos,
        &check_result.enums,
        &check_result.interfaces,
        &module.declared_trait_names,
        &module.declared_trait_methods,
        &module.declared_trait_properties,
        &check_result.packed_classes,
        &check_result.extern_classes,
        &check_result.throw_access_sites,
        &check_result.builtin_call_types,
        &check_result.closure_generator_spans,
        &check_result.scalar_guard_arg_sites,
        &check_result.array_push_property_plans,
        &check_result.member_receiver_types,
        &check_result.array_append_element_types,
        &check_result.element_value_views,
        &check_result.local_value_read_types,

        &boxed_reference_promotion_sites,
        &check_result.first_class_builtin_call_types,
        &check_result.generic_call_sites,
        &check_result.loop_storage_types,
        &check_result.string_incdec_locals,
        &check_result.typed_scalar_store_sites,
        &bind_kill_sites,
        &ref_detach_sites,
        &retype_sites,
        &mixed_storage_store_sites,
        &sparse_key_write_sites,
        &array_layout_change_sites,
        &promotable_arrays,
        crate::types::TOP_LEVEL_SCOPE.to_string(),
        constants,
        None,
        return_type,
        signature.declared_return,
        &signature.params,
        None,
        false,
        collect_global_var_names(body),
        global_write_names.clone(),
        None,
        module.source_path.clone(),
        eval_scope_reads,
        module.web,
    );
    add_closures(module, closures);
    module.add_function(function);
}

/// Builds fallback method signature metadata from parsed class-like method syntax.
///
/// Trait reflection reads this signature, so it keeps the declaration's `function &m()`
/// flag for `ReflectionMethod::returnsReference()`.
pub(crate) fn method_signature_from_ast(method: &ClassMethod) -> FunctionSig {
    let mut signature = signature_from_ast_with_variadic(
        &method.params,
        method.return_type.as_ref(),
        method.variadic.as_deref(),
        method.variadic_by_ref,
    );
    signature.by_ref_return = method.by_ref_return;
    if !method.variadic_by_ref {
        if let Some(variadic_type) = &method.variadic_type {
            if let Some((_, php_type)) = signature.params.last_mut() {
                *php_type = type_expr_to_php_type(variadic_type);
            }
            if let Some(declared) = signature.declared_params.last_mut() {
                *declared = true;
            }
        }
    }
    signature
}

/// Lowers a synthetic `_class_propinit_<id>` function for dynamic by-name allocation.
pub(crate) fn lower_property_init_thunk(
    class_name: &str,
    class_info: &ClassInfo,
    module: &mut Module,
    check_result: &CheckResult,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) {
    if !super::property_initializers::needs_initializer(class_info) {
        return;
    }
    let web = module.web;
    let function_name = format!("_class_propinit_{}", class_info.class_id);
    let this_type = PhpType::Object(class_name.to_string());
    let mut function = Function::new(function_name.clone(), IrType::Void, PhpType::Void);
    function.flags.is_synthetic = true;
    function.params.push(FunctionParam {
        name: "this".to_string(),
        ir_type: value_ir_type(&this_type),
        php_type: this_type.clone(),
        by_ref: false,
        variadic: false,
    });
    let sig = FunctionSig {
        params: vec![("this".to_string(), this_type.clone())],
        param_type_exprs: vec![None],
        param_attributes: Vec::new(),
        defaults: vec![None],
        return_type: PhpType::Void,
        declared_return: false,
        by_ref_return: false,
        ref_params: vec![false],
        declared_params: vec![false],
        variadic: None,
        deprecation: None,
        is_generator: false,
    };
    function.source_signature = Some(source_signature(&function_name, &sig));
    function.signature = Some(eir_runtime_metadata_signature(&sig));
    let mut env = TypeEnv::new();
    env.insert("this".to_string(), this_type.clone());
    let params = vec![("this".to_string(), this_type)];
    let closures = lower_body_into_function(
        &mut function,
        Some(class_info),
        &mut module.data,
        &[],
        env,
        web_gated_global_env(&check_result.global_env, web),
        &check_result.functions,
        &check_result.extern_functions,
        &check_result.extern_globals,
        &check_result.callable_param_sigs,
        &check_result.return_alias_summaries,
        fiber_return_sigs,
        &module.class_infos,
        &check_result.enums,
        &check_result.interfaces,
        &module.declared_trait_names,
        &module.declared_trait_methods,
        &module.declared_trait_properties,
        &check_result.packed_classes,
        &check_result.extern_classes,
        &check_result.throw_access_sites,
        &check_result.builtin_call_types,
        &check_result.closure_generator_spans,
        &check_result.scalar_guard_arg_sites,
        &check_result.array_push_property_plans,
        &check_result.member_receiver_types,
        &check_result.array_append_element_types,
        &check_result.element_value_views,
        &check_result.local_value_read_types,

        &check_result.boxed_reference_promotion_sites,
        &check_result.first_class_builtin_call_types,
        &check_result.generic_call_sites,
        &check_result.loop_storage_types,
        &check_result.string_incdec_locals,
        &check_result.typed_scalar_store_sites,
        &check_result.local_bind_kill_sites,
        &check_result.local_ref_detach_sites,
        &check_result.local_retype_sites,
        &check_result.mixed_storage_store_sites,
        &check_result.sparse_key_write_sites,
        &check_result.array_layout_change_sites,
        &check_result.promotable_arrays,
        function_name.clone(),
        constants,
        Some(class_name.to_string()),
        PhpType::Void,
        false,
        &params,
        None,
        false,
        std::collections::HashSet::new(),
        std::collections::HashSet::new(),
        None,
        module.source_path.clone(),
        None,
        web,
    );
    add_closures(module, closures);
    module.add_function(function);
}

/// Lowers a synthetic `_class_ctor_<id>_<argc>` thunk that pads a constructor call with defaults.
///
/// `new $c(…)` names its class in a string, so the checker cannot pad the call with the
/// constructor's default arguments the way it does when the class is written down — it does not
/// know which constructor it is. Codegen dispatches on the class at run time and therefore knows,
/// but by then the arguments are materialized SSA values and a default expression is not one.
///
/// The thunk closes that gap where expressions can still be lowered: it takes `$this` plus the
/// arguments the site actually passed, and calls the real constructor with those followed by the
/// declared defaults, spliced in as ordinary AST. Codegen then calls one symbol and needs to know
/// nothing about defaults.
///
/// Without it every class whose constructor has an optional parameter was refused as a candidate
/// on a strict arity comparison and fell to the generic allocation path, which produces an object
/// with no constructor run at all: `new $c(["a" => 1])` on `ArrayObject` answered
/// `ArrayObject|0|` where PHP answers `ArrayObject|1|1`.
/// Builds `if (<not coercible>) { throw new TypeError(...); }` for one overflow argument.
///
/// php COERCES a scalar into a typed variadic collector — `"7"` and `1.5` both reach an
/// `int ...$r` — and raises a `TypeError` only for a value it cannot read as one. Casting without
/// this guard would turn that TypeError into a silent `(int)"x" === 0`, which is the failure this
/// whole path exists to stop.
///
/// The predicate is per target: a numeric target takes anything numeric, plus booleans, which php
/// converts but `is_numeric()` reports false for. A string or bool target takes any scalar.
///
/// The message names the class and the argument position — both known while this is built — and
/// asks `gettype()` for the part that is only known at run time. It does NOT carry php's
/// `called in FILE on line N` clause: this thunk is shared by every site of the same arity, so it
/// has no single call line to name, and inventing one would be worse than omitting it.
fn coercible_or_throw_stmt(
    class_name: &str,
    variable: &Expr,
    argument: usize,
    target: CastType,
    span: Span,
) -> Stmt {
    let predicate = |name: &str| {
        Expr::new(
            ExprKind::FunctionCall {
                name: Name::unqualified(name),
                args: vec![variable.clone()],
            },
            span,
        )
    };
    let accepted = match target {
        CastType::Int | CastType::Float => Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(predicate("is_numeric")),
                op: BinOp::Or,
                right: Box::new(predicate("is_bool")),
            },
            span,
        ),
        _ => predicate("is_scalar"),
    };
    let expected = match target {
        CastType::Int => "int",
        CastType::Float => "float",
        CastType::String => "string",
        _ => "bool",
    };
    let concat = |left: Expr, right: Expr| {
        Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(left),
                op: BinOp::Concat,
                right: Box::new(right),
            },
            span,
        )
    };
    let literal = |text: String| Expr::new(ExprKind::StringLiteral(text), span);
    let message = concat(
        literal(format!(
            "{}::__construct(): Argument #{} expects {}, ",
            class_name, argument, expected
        )),
        concat(predicate("gettype"), literal(" given".to_string())),
    );
    Stmt::new(
        StmtKind::If {
            condition: Expr::new(ExprKind::Not(Box::new(accepted)), span),
            then_body: vec![Stmt::new(
                StmtKind::Throw(Expr::new(
                    ExprKind::NewObject {
                        class_name: Name::unqualified("TypeError"),
                        args: vec![message],
                    },
                    span,
                )),
                span,
            )],
            elseif_clauses: Vec::new(),
            else_body: None,
        },
        span,
    )
}

/// Lowers the thunk that `new $class(...)` calls when the class is only known
/// at run time.
///
/// The thunk pads the call with the constructor's declared defaults for the
/// arguments the site did not provide, which a dynamic call site cannot know.
pub(crate) fn lower_dynamic_constructor_thunk(
    class_name: &str,
    class_info: &ClassInfo,
    provided_args: usize,
    module: &mut Module,
    check_result: &CheckResult,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) {
    let function_name = dynamic_constructor_thunk_name(class_info.class_id, provided_args);
    if module
        .functions
        .iter()
        .any(|function| function.name == function_name)
    {
        return;
    }
    // A runtime-selected descendant of a private constructor carries no `__construct` entry of
    // its own; PHP still runs the ancestor's. Resolve the owner here too, otherwise the child has
    // no thunk and `new $class()` falls back to constructor-less allocation despite an allowed
    // scope.
    let Some((constructor_class_name, constructor_class_info)) =
        crate::types::constructor_owner(&module.class_infos, class_name)
    else {
        return;
    };
    let constructor_class_name = constructor_class_name.to_string();
    let Some(constructor) = constructor_class_info
        .methods
        .get(&php_symbol_key("__construct"))
        .cloned()
    else {
        return;
    };
    let regular = crate::types::call_args::regular_param_count(&constructor);
    let is_variadic = constructor.variadic.is_some();
    if is_variadic {
        // A VARIADIC constructor needs a thunk at EVERY arity, including its declared one. The
        // site passes N separate arguments; the lowered callee takes the collector as ONE array
        // (`int ...$r` becomes a single `array<int>` parameter), so there is no arity at which the
        // site's frame already matches. Without the thunk the class dropped out of the ladder and
        // `new $c(...)` allocated by name with the constructor never run — measured wrong at 11 of
        // 12 shape/arity combinations, against a STATIC `new V(...)` that works.
        //
        // Only the omitted REGULAR parameters need a default to splice. The collector is padded
        // with nothing: the thunk body simply passes fewer arguments and the call lowering builds
        // the empty collection, exactly as it does for a static `new V()`.
        if provided_args < regular
            && constructor.defaults[provided_args..regular]
                .iter()
                .any(|default| default.is_none())
        {
            return;
        }
    } else {
        // Only the padding case: an exact arity needs no thunk, and a site passing MORE arguments
        // than a non-collecting constructor declares calls it directly with the declared prefix
        // (`ConstructorCallTarget::declared_args` in codegen) while the IR releases the surplus.
        if provided_args >= constructor.params.len() {
            return;
        }
        // Every omitted parameter must have a default to splice. One without is a call PHP would
        // reject too, so there is nothing to build.
        if constructor.defaults[provided_args..]
            .iter()
            .any(|default| default.is_none())
        {
            return;
        }
    }
    // A by-reference parameter would have to carry the callee's write back out through the thunk,
    // and no builtin constructor declares one, so that path has never been exercised. Refusing
    // leaves the site on the behaviour it had before padding existed rather than risking a write
    // that silently goes nowhere. The collector's own flag counts too, since `&...$out` would have
    // the same problem for every argument that lands in it.
    if constructor
        .ref_params
        .iter()
        .take(provided_args.min(regular))
        .any(|&by_ref| by_ref)
    {
        return;
    }
    if is_variadic
        && provided_args > regular
        && constructor.ref_params.get(regular).copied().unwrap_or(false)
    {
        return;
    }
    // A TYPED collector is NOT refused here. Whether an overflow argument can safely land in it
    // depends on what the SITE passes, which only codegen knows — `new $c(7)` on `int ...$r` is
    // exactly right and must keep working — so that check lives in
    // `codegen::…::dynamic_new_candidate`, next to the site's argument types.
    // Names the thunk's own parameters. Past the regular ones there is no declared name to reuse,
    // so the overflow slots are numbered; they are the thunk's locals and nothing reads them by
    // name. The TYPE comes from the shared `positional_param_type`, which codegen also uses to
    // materialize the matching arguments — the two must describe the same frame.
    let slot_name = |index: usize| -> String {
        if index < regular {
            constructor.params[index].0.clone()
        } else {
            format!("__variadic_arg{}", index)
        }
    };
    let slot_type = |index: usize| -> Option<PhpType> {
        crate::types::call_args::positional_param_type(&constructor, index)
    };
    if (0..provided_args).any(|index| slot_type(index).is_none()) {
        return;
    }
    // What the collector declares one element to be. `None` means it collects anything, and the
    // overflow is passed through untouched.
    let element = crate::types::call_args::variadic_element_type(&constructor);
    let cast = match element.as_ref().map(PhpType::codegen_repr) {
        None | Some(PhpType::Mixed) => None,
        Some(PhpType::Int) => Some(CastType::Int),
        Some(PhpType::Float) => Some(CastType::Float),
        Some(PhpType::Str) => Some(CastType::String),
        Some(PhpType::Bool) => Some(CastType::Bool),
        // A collector of objects or arrays has no cast that means what php means, so the class
        // stays out of the ladder and `dynamic_new_mixed_refusals` reports the site instead.
        Some(_) => return,
    };

    let span = Span::dummy();
    let this_type = PhpType::Object(constructor_class_name.clone());
    let mut args = Vec::with_capacity(provided_args.max(constructor.params.len()));
    let mut guards = Vec::new();
    for index in 0..provided_args {
        let variable = Expr::new(ExprKind::Variable(slot_name(index)), span);
        let overflow = is_variadic && index >= regular;
        match cast.clone().filter(|_| overflow) {
            None => args.push(variable),
            Some(target) => {
                // php COERCES at this boundary, so the thunk does too — in PHP, where the rules
                // can be spelled out, rather than in two architectures of hand-written assembly.
                // `new $c("7")` and `new $c(1.5)` construct here exactly as they do in php.
                //
                // The guard is what keeps that from becoming a silent `(int)"x" === 0`: php raises
                // a TypeError for a value it cannot read as a number, and so does this.
                guards.push(coercible_or_throw_stmt(
                    &constructor_class_name,
                    &variable,
                    index + 1,
                    target.clone(),
                    span,
                ));
                args.push(Expr::new(
                    ExprKind::Cast {
                        target,
                        expr: Box::new(variable),
                    },
                    span,
                ));
            }
        }
    }
    // Pad only up to the last REGULAR parameter. For a collecting signature the entry beyond that
    // is the collector, which takes what is passed rather than a default.
    let pad_upto = if is_variadic {
        regular
    } else {
        constructor.params.len()
    };
    // A constructor that counts its arguments must not count the defaults: the call adds them.
    if provided_args < pad_upto && !crate::func_args::sig_collects_surplus_args(&constructor) {
        for default in &constructor.defaults[provided_args..pad_upto] {
            args.push(default.clone().expect("padding requires a default"));
        }
    }
    let mut body = guards;
    body.push(Stmt::new(
        StmtKind::ExprStmt(Expr::new(
            ExprKind::MethodCall {
                object: Box::new(Expr::new(ExprKind::This, span)),
                method: "__construct".to_string(),
                args,
            },
            span,
        )),
        span,
    ));

    let mut function = Function::new(function_name.clone(), IrType::Void, PhpType::Void);
    function.flags.is_synthetic = true;
    let mut params = vec![("this".to_string(), this_type.clone())];
    function.params.push(FunctionParam {
        name: "this".to_string(),
        ir_type: value_ir_type(&this_type),
        php_type: this_type.clone(),
        by_ref: false,
        variadic: false,
    });
    for index in 0..provided_args {
        let name = slot_name(index);
        let php_type = slot_type(index).expect("slot types were checked above");
        params.push((name.clone(), php_type.clone()));
        function.params.push(FunctionParam {
            name,
            ir_type: value_ir_type(&php_type),
            php_type,
            by_ref: constructor.ref_params.get(index).copied().unwrap_or(false),
            variadic: false,
        });
    }
    let sig = FunctionSig {
        params: params.clone(),
        param_type_exprs: vec![None; params.len()],
        param_attributes: Vec::new(),
        defaults: vec![None; params.len()],
        return_type: PhpType::Void,
        declared_return: false,
        by_ref_return: false,
        ref_params: vec![false; params.len()],
        declared_params: vec![false; params.len()],
        variadic: None,
        deprecation: None,
        is_generator: false,
    };
    function.source_signature = Some(source_signature(&function_name, &sig));
    function.signature = Some(eir_runtime_metadata_signature(&sig));
    let mut env = TypeEnv::new();
    for (name, php_type) in &params {
        env.insert(name.clone(), php_type.clone());
    }
    let web = module.web;
    let closures = lower_body_into_function(
        &mut function,
        None,
        &mut module.data,
        &body,
        env,
        web_gated_global_env(&check_result.global_env, web),
        &check_result.functions,
        &check_result.extern_functions,
        &check_result.extern_globals,
        &check_result.callable_param_sigs,
        &check_result.return_alias_summaries,
        fiber_return_sigs,
        &module.class_infos,
        &check_result.enums,
        &check_result.interfaces,
        &module.declared_trait_names,
        &module.declared_trait_methods,
        &module.declared_trait_properties,
        &check_result.packed_classes,
        &check_result.extern_classes,
        &check_result.throw_access_sites,
        &check_result.builtin_call_types,
        &check_result.closure_generator_spans,
        &check_result.scalar_guard_arg_sites,
        &check_result.array_push_property_plans,
        &check_result.member_receiver_types,
        &check_result.array_append_element_types,
        &check_result.element_value_views,
        &check_result.local_value_read_types,

        &check_result.boxed_reference_promotion_sites,
        &check_result.first_class_builtin_call_types,
        &check_result.generic_call_sites,
        &check_result.loop_storage_types,
        &check_result.string_incdec_locals,
        &check_result.typed_scalar_store_sites,
        &check_result.local_bind_kill_sites,
        &check_result.local_ref_detach_sites,
        &check_result.local_retype_sites,
        &check_result.mixed_storage_store_sites,
        &check_result.sparse_key_write_sites,
        &check_result.array_layout_change_sites,
        &check_result.promotable_arrays,
        function_name.clone(),
        constants,
        Some(class_name.to_string()),
        PhpType::Void,
        false,
        &params,
        None,
        false,
        std::collections::HashSet::new(),
        std::collections::HashSet::new(),
        None,
        module.source_path.clone(),
        None,
        web,
    );
    add_closures(module, closures);
    module.add_function(function);
}

/// Lowers one synthetic function belonging to the PHP 8.5 `clone()` override engine.
///
/// Both shapes go through here: the per-`(runtime class, invocation scope)` applicator, whose
/// parameters are `(this: Object(<clone class>), __elephc_clone_overrides: mixed)`, and the
/// per-`(declaring class, property)` scoped setter helper, whose `this` is typed with the
/// ancestor that owns the private slot the scope selects.
///
/// `scope` becomes the body's lexical class, so property-slot resolution, set-hook routing and
/// `__set()` selection inside the body see the PHP scope the statements were synthesized for.
/// Visibility itself is decided BEFORE lowering, in `crate::ir_lower::clone_overrides::arms`,
/// and is already baked into the statements as explicit assignment or denial arms.
///
/// The statements carry `Span::dummy()`. `CheckResult::throw_access_sites` is keyed by source
/// span, so the checker's statically decided readonly REFUSAL never applies to these
/// engine-owned stores, which is exactly the reinitialization `clone()` is specified to
/// perform, while no process-global or fiber-visible allowance state is introduced anywhere.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_clone_override_function(
    function_name: &str,
    params: &[(String, PhpType)],
    scope: Option<&str>,
    body: &[Stmt],
    module: &mut Module,
    check_result: &CheckResult,
    functions: &std::collections::HashMap<String, FunctionSig>,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) -> FunctionSig {
    lower_scoped_synthetic_function(
        function_name, params, PhpType::Void, scope, body, module, check_result, functions,
        constants, fiber_return_sigs,
    )
}

/// Lowers one compiler-written function whose body sees `scope` as its lexical class.
///
/// A parameter named `this` types the receiver. A non-void `return_type` counts as declared,
/// so a body that falls off its end is a compiler bug rather than a silent null. The function is
/// added to `module.functions` unless the module already defines `function_name`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_scoped_synthetic_function(
    function_name: &str,
    params: &[(String, PhpType)],
    return_type: PhpType,
    scope: Option<&str>,
    body: &[Stmt],
    module: &mut Module,
    check_result: &CheckResult,
    functions: &std::collections::HashMap<String, FunctionSig>,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) -> FunctionSig {
    let sig = FunctionSig {
        params: params.to_vec(),
        param_type_exprs: vec![None; params.len()],
        param_attributes: Vec::new(),
        defaults: vec![None; params.len()],
        return_type: return_type.clone(),
        declared_return: return_type != PhpType::Void,
        by_ref_return: false,
        ref_params: vec![false; params.len()],
        declared_params: vec![false; params.len()],
        variadic: None,
        deprecation: None,
        is_generator: false,
    };
    if module
        .functions
        .iter()
        .any(|function| function.name == function_name)
    {
        return sig;
    }
    let mut function = Function::new(function_name.to_string(), return_ir_type(&return_type), return_type.clone());
    function.flags.is_synthetic = true;
    // The body is lowered AS IF it were written inside `scope`, so the EIR function has to carry
    // that scope too. Leaving `lexical_class` at `None` made a nested `clone($o, [...])` inside an
    // applicator or a scoped setter resolve its own invocation scope as global scope, both when
    // `collect_sites` plans the candidate scopes and when the backend picks the applicator arm.
    function.lexical_class = scope.map(str::to_string);
    for (name, php_type) in params {
        function.params.push(FunctionParam {
            name: name.clone(),
            ir_type: value_ir_type(php_type),
            php_type: php_type.clone(),
            by_ref: false,
            variadic: false,
        });
    }
    function.source_signature = Some(source_signature(function_name, &sig));
    function.signature = Some(eir_runtime_metadata_signature(&sig));
    let mut env = TypeEnv::new();
    for (name, php_type) in params {
        env.insert(name.clone(), php_type.clone());
    }
    let web = module.web;
    let closures = lower_body_into_function(
        &mut function,
        None,
        &mut module.data,
        body,
        env,
        web_gated_global_env(&check_result.global_env, web),
        functions,
        &check_result.extern_functions,
        &check_result.extern_globals,
        &check_result.callable_param_sigs,
        &check_result.return_alias_summaries,
        fiber_return_sigs,
        &module.class_infos,
        &check_result.enums,
        &check_result.interfaces,
        &module.declared_trait_names,
        &module.declared_trait_methods,
        &module.declared_trait_properties,
        &check_result.packed_classes,
        &check_result.extern_classes,
        &check_result.throw_access_sites,
        &check_result.builtin_call_types,
        &check_result.closure_generator_spans,
        &check_result.scalar_guard_arg_sites,
        &check_result.array_push_property_plans,
        &check_result.member_receiver_types,
        &check_result.array_append_element_types,
        &check_result.element_value_views,
        &check_result.local_value_read_types,
        &check_result.boxed_reference_promotion_sites,
        &check_result.first_class_builtin_call_types,
        &check_result.generic_call_sites,
        &check_result.loop_storage_types,
        &check_result.string_incdec_locals,
        &check_result.typed_scalar_store_sites,
        &check_result.local_bind_kill_sites,
        &check_result.local_ref_detach_sites,
        &check_result.local_retype_sites,
        &check_result.mixed_storage_store_sites,
        &check_result.sparse_key_write_sites,
        &check_result.array_layout_change_sites,
        &check_result.promotable_arrays,
        function_name.to_string(),
        constants,
        scope.map(str::to_string),
        return_type.clone(),
        return_type != PhpType::Void,
        params,
        None,
        false,
        std::collections::HashSet::new(),
        std::collections::HashSet::new(),
        None,
        module.source_path.clone(),
        None,
        web,
    );
    add_closures(module, closures);
    module.add_function(function);
    sig
}

/// The symbol a dynamic-new candidate calls when it has to pad the constructor with defaults.
pub(crate) fn dynamic_constructor_thunk_name(class_id: u64, provided_args: usize) -> String {
    format!("_class_ctor_{}_{}", class_id, provided_args)
}

/// Returns the internal function name that materializes one native eval parameter default.
pub(crate) fn eval_native_default_helper_name(
    class_id: u64,
    is_static: bool,
    method_name: &str,
    param_index: usize,
) -> String {
    format!(
        "__elephc_eval_default\\{}\\{}\\{}\\{}",
        class_id,
        if is_static { "static" } else { "instance" },
        method_name,
        param_index,
    )
}

/// Lowers native deferred defaults, eval-safe deep literals, and defaults that read a
/// deprecated constant into zero-argument EIR helpers.
///
/// Compact eval metadata deliberately has a recursion bound. A finite source literal beyond that
/// bound is still safe for the compiler to lower normally, so the binder calls one of these
/// helpers when no compact value was registered. Deferred-error helpers run only on native
/// callable and reflection paths. Eval receives those trees as owned data, never as callbacks
/// that could unwind through interpreter-owned Rust frames. A default that reads a deprecated
/// constant (`DATE_RFC7231`, an `RFC7231` class constant) gets a helper too, for functions,
/// methods, and closures alike, so a dynamic call raises the notice on first use instead of
/// materializing a value folded at compile time.
pub(crate) fn lower_eval_native_default_helpers(
    module: &mut Module,
    check_result: &CheckResult,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
) {
    let uses_eval = super::program::all_lowered_functions(module).any(|function| {
        function.locals.iter().any(|local| {
            matches!(
                local.kind,
                crate::ir::LocalKind::EvalContext
                    | crate::ir::LocalKind::EvalScope
                    | crate::ir::LocalKind::EvalGlobalScope
            )
        })
    });
    let mut specs = Vec::new();
    let tables = super::initializer_reads::ConstantTables {
        classes: &module.class_infos,
        interfaces: &check_result.interfaces,
    };
    let mut classes = module.class_infos.iter().collect::<Vec<_>>();
    classes.sort_by_key(|(_, info)| info.class_id);
    for (class_name, class_info) in classes {
        for (is_static, methods) in [
            (false, &class_info.methods),
            (true, &class_info.static_methods),
        ] {
            let mut methods = methods.iter().collect::<Vec<_>>();
            methods.sort_by_key(|(name, _)| name.as_str());
            for (method_name, signature) in methods {
                for (param_index, default) in signature.defaults.iter().enumerate() {
                    let Some(default) = default else { continue };
                    if contains_deferred_error(default)
                        && !matches!(default.kind, ExprKind::Throw(_))
                        || (uses_eval && eval_native_default_helper_literal(&default.kind)
                            && crate::types::signatures::literal_default_exceeds_compact_depth(default))
                        || super::initializer_reads::default_reaches_deprecated_read(
                            &tables, Some(class_name.as_str()), default,
                        )
                    {
                        let scope = if is_static {
                            class_info.static_method_impl_classes.get(method_name)
                        } else { class_info.method_impl_classes.get(method_name) }
                            .cloned().unwrap_or_else(|| class_name.clone());
                        specs.push((eval_native_default_helper_name(
                            class_info.class_id, is_static, method_name, param_index,
                        ), Some(scope), default.clone()));
                    }
                }
            }
        }
    }
    let mut functions = check_result.functions.iter().collect::<Vec<_>>();
    functions.sort_by_key(|(name, _)| name.as_str());
    for (name, signature) in functions {
        for (index, default) in signature.defaults.iter().enumerate() {
            let Some(default) = default else { continue; };
            if contains_deferred_error(default) && !matches!(default.kind, ExprKind::Throw(_))
                || super::initializer_reads::default_reaches_deprecated_read(
                    &tables, None, default,
                )
            {
                specs.push((format!("__elephc_eval_default\\function\\{name}\\{index}"),
                    None, default.clone()));
            }
        }
    }
    // A closure's descriptor invoker fills an omitted default from a value folded at compile
    // time. A default that reads a deprecated constant must raise its notice on first use
    // instead, so it is evaluated through a helper like a deferred-error default.
    for closure in &module.closures {
        let Some(signature) = &closure.signature else { continue };
        for (index, default) in signature.defaults.iter().enumerate() {
            let Some(default) = default else { continue };
            if super::initializer_reads::default_reaches_deprecated_read(
                &tables, closure.lexical_class.as_deref(), default,
            ) {
                specs.push((
                    format!("__elephc_eval_default\\closure\\{}\\{index}", closure.name),
                    closure.lexical_class.clone(),
                    default.clone(),
                ));
            }
        }
    }
    // `ReflectionParameter::getDefaultValue()` evaluates a fresh copy of the default on every
    // call, at the caller's line, and leaves the parameter's own once flags alone. It gets a
    // twin of each helper whose default reads a deprecated constant.
    let reflection_specs: Vec<_> = specs
        .iter()
        .filter(|(_, scope, default)| {
            super::initializer_reads::default_reaches_deprecated_read(&tables, scope.as_deref(), default)
        })
        .map(|(name, scope, default)| (reflection_default_helper_name(name), scope.clone(), default.clone()))
        .collect();
    let specs: Vec<_> = specs
        .into_iter()
        .map(|(name, scope, default)| (name, scope, default, false))
        .chain(reflection_specs.into_iter().map(|(name, scope, default)| (name, scope, default, true)))
        .collect();
    for (function_name, default_scope, default, for_reflection) in specs {
        if module.functions.iter().any(|function| function.name == function_name) {
            continue;
        }
        let mut function = Function::new(
            function_name.clone(),
            value_ir_type(&PhpType::Mixed),
            PhpType::Mixed,
        );
        function.flags.is_synthetic = true;
        function.lexical_class = default_scope.clone();
        function.callable_default = Some(default.clone());
        let signature = FunctionSig {
            params: Vec::new(),
            param_type_exprs: Vec::new(),
            param_attributes: Vec::new(),
            defaults: Vec::new(),
            return_type: PhpType::Mixed,
            declared_return: true,
            by_ref_return: false,
            ref_params: Vec::new(),
            declared_params: Vec::new(),
            variadic: None,
            deprecation: None,
        is_generator: false,
        };
        function.source_signature = Some(source_signature(&function_name, &signature));
        function.signature = Some(eir_runtime_metadata_signature(&signature));
        let frame = for_reflection.then(|| {
            super::initializer_evaluation::InitializerFrame::top_unfolded(
                default_scope.is_some(),
                super::initializer_evaluation::LineSource::Caller,
                &default,
                None,
            )
        });
        let body = [Stmt::new(StmtKind::Return(Some(default)), Span::dummy())];
        // The helper inherits class scope through `current_class` below. It must not enter the
        // separate property-initializer path, which skips `body` and expects an object receiver.
        let lower = || lower_body_into_function(
            &mut function,
            None,
            &mut module.data,
            &body,
            TypeEnv::new(),
            web_gated_global_env(&check_result.global_env, module.web),
            &check_result.functions,
            &check_result.extern_functions,
            &check_result.extern_globals,
            &check_result.callable_param_sigs,
            &check_result.return_alias_summaries,
            fiber_return_sigs,
            &module.class_infos,
            &check_result.enums,
            &check_result.interfaces,
            &module.declared_trait_names,
            &module.declared_trait_methods,
            &module.declared_trait_properties,
            &check_result.packed_classes,
            &check_result.extern_classes,
            &check_result.throw_access_sites,
            &check_result.builtin_call_types,
            &check_result.closure_generator_spans,
            &check_result.scalar_guard_arg_sites,
            &check_result.array_push_property_plans,
            &check_result.member_receiver_types,
            &check_result.array_append_element_types,
            &check_result.element_value_views,
            &check_result.local_value_read_types,
            &check_result.boxed_reference_promotion_sites,
            &check_result.first_class_builtin_call_types,
            &check_result.generic_call_sites,
            &check_result.loop_storage_types,
            &check_result.string_incdec_locals,
            &check_result.typed_scalar_store_sites,
            &check_result.local_bind_kill_sites,
            &check_result.local_ref_detach_sites,
            &check_result.local_retype_sites,
            &check_result.mixed_storage_store_sites,
            &check_result.sparse_key_write_sites,
            &check_result.array_layout_change_sites,
            &check_result.promotable_arrays,
            function_name.clone(),
            constants,
            default_scope,
            PhpType::Mixed,
            true,
            &[],
            None,
            false,
            std::collections::HashSet::new(),
            std::collections::HashSet::new(),
            None,
            module.source_path.clone(),
            None,
            module.web,
        );
        let closures = match frame {
            Some(frame) => super::initializer_evaluation::with_frame(frame, lower),
            None => lower(),
        };
        add_closures(module, closures);
        module.add_function(function);
    }
}

/// Returns the name of the reflection twin of default helper `helper`.
fn reflection_default_helper_name(helper: &str) -> String {
    format!("__elephc_reflection_default\\{helper}")
}

/// Reports whether `name` is a reflection twin made by [`reflection_default_helper_name`].
pub(crate) fn is_reflection_default_helper(name: &str) -> bool {
    name.starts_with("__elephc_reflection_default\\")
}

/// Returns whether a default is a finite, side-effect-free literal tree.
fn eval_native_default_helper_literal(expr: &ExprKind) -> bool {
    match expr {
        ExprKind::Null
        | ExprKind::BoolLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::StringLiteral(_) => true,
        ExprKind::Negate(inner) => matches!(
            &inner.kind,
            ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
        ),
        ExprKind::ArrayLiteral(items) => items
            .iter()
            .all(|item| eval_native_default_helper_literal(&item.kind)),
        ExprKind::ArrayLiteralAssoc(items) => items.iter().all(|(key, value)| {
            eval_native_default_helper_literal(&key.kind)
                && eval_native_default_helper_literal(&value.kind)
        }),
        _ => false,
    }
}

/// How a closure body receives its by-value variadic collector.
#[derive(Clone, Default)]
pub(crate) struct ClosureCollector {
    /// The body was checked against PHP's exact `array`, so the raw argument is boxed on entry.
    pub(crate) boxed: bool,
    /// The declared scalar (or nullable scalar) each element is converted to on entry.
    pub(crate) element: Option<PhpType>,
}

/// Lowers one closure literal into an EIR function plus any nested closure functions.
pub(crate) fn lower_closure_function(
    parent: &mut LoweringContext<'_, '_>,
    name: &str,
    params: &AstParams,
    variadic: Option<&str>,
    variadic_by_ref: bool,
    return_type: Option<&TypeExpr>,
    body: &[Stmt],
    captures: &[(String, PhpType, bool)],
    logical_captures: &[(String, PhpType, bool)],
    signature_captures: &[(String, PhpType, bool)],
    self_ref_callable_capture: Option<&str>,
    by_ref_return: bool,
    loop_storage_scope: String,
    source_is_generator: bool,
    declaration_span: crate::span::Span,
    collector: ClosureCollector,
) -> FunctionSig {
    let mut signature = closure_signature_from_ast(
        params,
        variadic,
        variadic_by_ref,
        return_type,
        body,
        signature_captures,
        parent,
        source_is_generator,
        collector.boxed,
    );
    signature.by_ref_return = by_ref_return;
    lower_closure_function_with_signature(
        parent,
        name,
        params,
        signature,
        body,
        captures,
        logical_captures,
        self_ref_callable_capture,
        loop_storage_scope,
        declaration_span,
        None,
        collector,
    )
}

/// Lowers one closure literal using contextual types for unannotated parameters and, when the
/// binding context supplies one, for an undeclared result type.
///
/// The contextual result is applied BEFORE the body is lowered, because the body's `return`
/// statements are lowered against the signature's return type: a by-reference `return
/// $this->prop` decides there which payload representation it publishes to the caller. It is
/// only a default: a closure that declares its own return type keeps it, so an explicit
/// declaration is never silently overridden by the binding.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lower_closure_function_with_context(
    parent: &mut LoweringContext<'_, '_>,
    name: &str,
    params: &AstParams,
    variadic: Option<&str>,
    variadic_by_ref: bool,
    return_type: Option<&TypeExpr>,
    body: &[Stmt],
    captures: &[(String, PhpType, bool)],
    logical_captures: &[(String, PhpType, bool)],
    signature_captures: &[(String, PhpType, bool)],
    contextual_arg_types: &[PhpType],
    contextual_return_type: Option<&PhpType>,
    self_ref_callable_capture: Option<&str>,
    by_ref_return: bool,
    loop_storage_scope: String,
    source_is_generator: bool,
    declaration_span: crate::span::Span,
    collector: ClosureCollector,
) -> FunctionSig {
    let mut signature = closure_signature_from_ast(
        params,
        variadic,
        variadic_by_ref,
        return_type,
        body,
        signature_captures,
        parent,
        source_is_generator,
        collector.boxed,
    );
    signature.by_ref_return = by_ref_return;
    if let Some(contextual_return_type) = contextual_return_type {
        if !signature.declared_return {
            signature.return_type = contextual_return_type.clone();
        }
    }
    for (idx, (_, type_ann, _, is_ref)) in params.iter().enumerate() {
        if type_ann.is_none() && !is_ref {
            if let Some(contextual_ty) = contextual_arg_types.get(idx) {
                if let Some((_, param_ty)) = signature.params.get_mut(idx) {
                    *param_ty = contextual_ty.clone();
                }
            }
        }
    }
    lower_closure_function_with_signature(
        parent,
        name,
        params,
        signature,
        body,
        captures,
        logical_captures,
        self_ref_callable_capture,
        loop_storage_scope,
        declaration_span,
        None,
        collector,
    )
}

/// Lowers one closure function from an already-built signature.
fn lower_closure_function_with_signature(
    parent: &mut LoweringContext<'_, '_>,
    name: &str,
    params: &AstParams,
    signature: FunctionSig,
    body: &[Stmt],
    captures: &[(String, PhpType, bool)],
    logical_captures: &[(String, PhpType, bool)],
    self_ref_callable_capture: Option<&str>,
    loop_storage_scope: String,
    declaration_span: crate::span::Span,
    callable_default: Option<Expr>,
    collector: ClosureCollector,
) -> FunctionSig {
    closure_defaults::lower_helpers(parent, name, &signature);
    // Closure descriptors adapt boxed eval reference markers to the declared payload slot.
    // Keep the closure body on that same concrete ABI so descriptor and callee agree.
    // Generator closures lower their body as a Mixed-returning coroutine; see
    // `generator_body_return_type`.
    let closure_body_return_type = generator_body_return_type(body, &signature.return_type, signature.is_generator);
    let mut function = Function::new(
        name.to_string(),
        return_ir_type(&closure_body_return_type),
        closure_body_return_type.clone(),
    );
    function.lexical_class = parent.current_class.clone();
    function.declaration_span = Some(declaration_span);
    function.static_variables = collect_static_variables(body);
    function.callable_default = callable_default;
    function.closure_variadic_element = collector.element;
    function.display_name = parent.take_closure_display_name(name);
    function.flags = FunctionFlags {
        is_closure: true,
        binds_receiver: parent.take_receiver_closure(name),
        is_synthetic: function.callable_default.is_some(),
        by_ref_return: signature.by_ref_return,
        boxes_variadic_collector: collector.boxed,
        ..FunctionFlags::default()
    };
    function.params = function_params(&signature);
    function.params.extend(closure_capture_params(captures));
    function.source_signature = Some(source_signature(name, &signature));
    function.signature = Some(eir_runtime_metadata_signature(&signature));
    mark_generator_if_needed(
        &mut function,
        body,
        signature.is_generator,
    );
    let env = env_with_closure_captures(&signature, logical_captures, parent.web);
    let lowered_params = params_with_closure_captures(&signature, logical_captures);
    let recursive_binding = self_ref_callable_capture.map(|local_name| RecursiveClosureBinding {
        local_name: local_name.to_string(),
        closure_name: name.to_string(),
        signature: signature.clone(),
        captures: logical_captures
            .iter()
            .map(|(capture_name, _, by_ref)| (capture_name.clone(), *by_ref))
            .collect(),
        // The DECLARED parameters, with their hints: the alias summary needs to know which
        // are spelled `string`, the one slot shape a `(string)` cast passes through (#700).
        return_alias: crate::types::summarize_callable_return_alias(
            params
                .iter()
                .map(|(name, hint, _, _)| (name.as_str(), hint.as_ref())),
            None,
            signature.by_ref_return,
            // Closures keep the conservative summary.
            None,
            body,
        ),
    });
    let closures = lower_body_into_function(
        &mut function,
        None,
        parent.data,
        body,
        env,
        parent.top_level_env.clone(),
        parent.functions,
        parent.extern_functions,
        parent.extern_globals,
        parent.callable_param_sigs,
        parent.return_alias_summaries,
        parent.fiber_return_sigs,
        parent.classes,
        parent.enums,
        parent.interfaces,
        parent.declared_trait_names,
        parent.declared_trait_methods,
        parent.declared_trait_properties,
        parent.packed_classes,
        parent.extern_classes,
        parent.throw_access_sites,
        parent.builtin_call_types,
        parent.closure_generator_spans,
        parent.scalar_guard_arg_sites,
        parent.array_push_property_plans,
        parent.member_receiver_types,
        parent.array_append_element_types,
        parent.element_value_views,
        parent.local_value_read_types,

        parent.boxed_reference_promotion_sites,
        parent.first_class_builtin_call_types,
        parent.generic_call_sites,
        parent.loop_storage_types,
        parent.string_incdec_locals,
        parent.typed_scalar_store_sites,
        parent.bind_kill_sites,
        parent.ref_detach_sites,
        parent.retype_sites,
        parent.mixed_storage_store_sites,
        parent.sparse_key_write_sites,
        parent.array_layout_change_sites,
        parent.promotable_arrays,
        loop_storage_scope,
        &parent.constants,
        parent.current_class.clone(),
        closure_body_return_type.clone(),
        signature.declared_return,
        &lowered_params,
        recursive_binding,
        false,
        collect_global_var_names(body),
        parent.global_write_names.clone(),
        None,
        parent.source_path().map(str::to_string),
        None,
        parent.web,
    );
    parent.extend_closures(std::iter::once(function).chain(closures));
    signature
}

/// Builds the function that describes a generator's frame before the body runs, for
/// `ReflectionGenerator`.
///
/// It takes the generator's own parameters and answers its own `debug_backtrace()` entry, so the
/// receiver, references, omitted defaults, variadics and sensitive arguments read exactly as they
/// do in the frame of a started generator. It never validates the arguments again.
fn generator_initial_frame_helper(generator: &Function, body: &[Stmt]) -> (Function, Vec<Stmt>, PhpType) {
    let span = crate::span::Span::synthetic();
    let int = |value| Expr::new(ExprKind::IntLiteral(value), span);
    let trace = Expr::new(ExprKind::FunctionCall {
        name: crate::names::Name::from("debug_backtrace"),
        args: vec![int(1), int(1)],
    }, span);
    let frame = Expr::new(ExprKind::ArrayAccess { array: Box::new(trace), index: Box::new(int(0)) }, span);
    // A declared variadic reaches the trace through the snapshot the body starts with.
    let mut frame_body = body.iter().filter(|stmt| crate::func_args::is_variadic_snapshot(stmt)).cloned()
        .collect::<Vec<_>>();
    frame_body.push(Stmt::new(StmtKind::Return(Some(frame)), span));
    let mut helper = Function::new(
        crate::names::generator_initial_frame_name(&generator.name),
        return_ir_type(&PhpType::Mixed),
        PhpType::Mixed,
    );
    helper.source_name = Some(generator.display_name().to_string());
    helper.display_name = generator.display_name.clone();
    helper.lexical_class = generator.lexical_class.clone();
    helper.params = generator.params.clone();
    helper.flags = FunctionFlags {
        is_static: generator.flags.is_static,
        binds_receiver: generator.flags.binds_receiver,
        boxes_variadic_collector: generator.flags.boxes_variadic_collector,
        is_synthetic: true,
        // Its arguments stay with the coroutine, as those of the validator stay with the caller.
        is_eager_parameter_validator: true,
        describes_generator_frame: true,
        ..FunctionFlags::default()
    };
    helper.signature = generator.signature.clone();
    if let Some(signature) = &mut helper.signature {
        signature.is_generator = false;
        signature.return_type = PhpType::Mixed;
        signature.declared_return = false;
        signature.by_ref_return = false;
    }
    (helper, frame_body, PhpType::Mixed)
}

/// Lowers the supplied statements into `function` and appends a default terminator if needed.
fn lower_body_into_function(
    function: &mut Function,
    property_initializers: Option<&ClassInfo>,
    data: &mut crate::ir::DataPool,
    body: &[Stmt],
    env: TypeEnv,
    top_level_env: TypeEnv,
    functions: &std::collections::HashMap<String, FunctionSig>,
    extern_functions: &std::collections::HashMap<String, crate::types::ExternFunctionSig>,
    extern_globals: &std::collections::HashMap<String, PhpType>,
    callable_param_sigs: &std::collections::HashMap<(String, String), FunctionSig>,
    return_alias_summaries: &crate::types::ReturnAliasSummaries,
    fiber_return_sigs: &std::collections::HashMap<String, FunctionSig>,
    classes: &std::collections::HashMap<String, crate::types::ClassInfo>,
    enums: &std::collections::HashMap<String, crate::types::EnumInfo>,
    interfaces: &std::collections::HashMap<String, crate::types::InterfaceInfo>,
    declared_trait_names: &[String],
    declared_trait_methods: &std::collections::HashMap<
        String,
        std::collections::HashMap<String, crate::ir::TraitMethodInfo>,
    >,
    declared_trait_properties: &std::collections::HashMap<String, Vec<crate::parser::ast::ClassProperty>>,
    packed_classes: &std::collections::HashMap<String, PackedClassInfo>,
    extern_classes: &std::collections::HashMap<String, crate::types::ExternClassInfo>,
    throw_access_sites: &std::collections::HashMap<
        (String, Span),
        crate::types::ThrowAccessInfo,
    >,
    builtin_call_types: &std::collections::HashMap<Span, PhpType>,
    closure_generator_spans: &std::collections::HashSet<Span>,
    scalar_guard_arg_sites: &std::collections::HashSet<Span>,
    array_push_property_plans: &std::collections::HashMap<(String, Span), crate::types::ArrayPushPropertyPlan>,
    member_receiver_types: &std::collections::HashMap<(String, Span), Option<PhpType>>,
    array_append_element_types: &std::collections::HashMap<(String, Span), Option<PhpType>>,
    element_value_views: &crate::types::ElementValueViews,
    local_value_read_types: &crate::types::LocalValueReadTypes,

    boxed_reference_promotion_sites: &std::collections::HashMap<
        (String, Span),
        std::collections::HashSet<String>,
    >,
    first_class_builtin_call_types: &std::collections::HashMap<Span, PhpType>,
    generic_call_sites: &std::collections::HashMap<(String, Span), String>,
    loop_storage_types: &crate::types::LoopStorageTypes,
    string_incdec_locals: &std::collections::HashSet<(String, String)>,
    typed_scalar_store_sites: &std::collections::HashMap<(String, Span), PhpType>,
    bind_kill_sites: &std::collections::HashMap<Span, std::collections::HashSet<String>>,
    ref_detach_sites: &std::collections::HashMap<Span, std::collections::HashSet<String>>,
    retype_sites: &std::collections::HashMap<Span, std::collections::HashSet<String>>,
    mixed_storage_store_sites: &std::collections::HashMap<
        Span,
        std::collections::HashSet<String>,
    >,
    sparse_key_write_sites: &std::collections::HashMap<Span, std::collections::HashSet<String>>,
    array_layout_change_sites: &std::collections::HashMap<Span, std::collections::HashSet<String>>,
    promotable_arrays: &crate::types::PromotableArrays,
    loop_storage_scope: String,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
    current_class: Option<String>,
    return_php_type: PhpType,
    return_type_is_declared: bool,
    params: &[(String, PhpType)],
    recursive_closure_binding: Option<RecursiveClosureBinding>,
    in_main: bool,
    all_global_var_names: std::collections::HashSet<String>,
    global_write_names: std::collections::HashSet<String>,
    function_global_names: Option<
        std::collections::HashMap<String, Option<std::collections::HashSet<String>>>,
    >,
    source_path: Option<String>,
    eval_scope_reads: Option<(
        String,
        std::collections::HashSet<String>,
        std::collections::HashSet<String>,
        std::collections::BTreeSet<String>,
    )>,
    web: bool,
) -> Vec<Function> {
    // The constructor calls this ordinary EIR function before allocating a coroutine.
    // Reuse full lowering so reference/collector validation and exception cleanup stay shared.
    let mut generator_helpers = Vec::new();
    if function.flags.is_generator && function.signature.as_ref().is_some_and(|signature|
        function.closure_variadic_element.is_some()
            || super::object_boundaries::needs_parameter_guards(signature, classes, interfaces)) {
        // A closure's declared scalar variadic is converted here, before the call returns. The
        // constructor captures the collector this function returns in place of the argument.
        let converted = function.closure_variadic_element.as_ref()
            .and_then(|_| function.signature.as_ref()?.variadic.clone());
        let validator_return = if converted.is_some() { PhpType::Mixed } else { PhpType::Void };
        let validator_body = converted.map(|name| {
            let span = crate::span::Span::synthetic();
            Stmt::new(StmtKind::Return(Some(Expr::new(ExprKind::Variable(name), span))), span)
        }).into_iter().collect::<Vec<_>>();
        let mut validator = Function::new(crate::names::generator_parameter_guard_name(&function.name),
            return_ir_type(&validator_return), validator_return.clone());
        validator.params = function.params.clone();
        validator.lexical_class = function.lexical_class.clone();
        validator.display_name = Some(function.display_name.clone().unwrap_or_else(|| function.name.clone()));
        validator.flags.is_internal = true;
        validator.flags.is_synthetic = true;
        validator.flags.is_eager_parameter_validator = true;
        // Converting an exact `array` keeps a list a list, which a body that reads the raw
        // collector relies on.
        validator.flags.boxes_variadic_collector = function.flags.boxes_variadic_collector
            || function.closure_variadic_element.is_some();
        validator.closure_variadic_element = function.closure_variadic_element.clone();
        validator.signature = function.signature.clone();
        if let Some(signature) = &mut validator.signature {
            signature.is_generator = false;
            signature.return_type = validator_return.clone();
            signature.declared_return = false;
            signature.by_ref_return = false;
        }
        generator_helpers.push((validator, validator_body, validator_return));
    }
    if function.flags.is_generator && classes.contains_key("ReflectionGenerator") {
        generator_helpers.push(generator_initial_frame_helper(function, body));
    }
    let mut lowered_helpers = Vec::new();
    for (mut helper, helper_body, helper_return) in generator_helpers {
        lowered_helpers.extend(lower_body_into_function(
            &mut helper, None, data, &helper_body, env.clone(), top_level_env.clone(), functions,
            extern_functions, extern_globals, callable_param_sigs, return_alias_summaries,
            fiber_return_sigs, classes, enums, interfaces, declared_trait_names,
            declared_trait_methods, declared_trait_properties, packed_classes, extern_classes,
            throw_access_sites, builtin_call_types, closure_generator_spans, scalar_guard_arg_sites,
            array_push_property_plans, member_receiver_types, array_append_element_types, element_value_views,
            local_value_read_types,
            boxed_reference_promotion_sites, first_class_builtin_call_types, generic_call_sites,
            loop_storage_types, string_incdec_locals, typed_scalar_store_sites, bind_kill_sites,
            ref_detach_sites,
            retype_sites, mixed_storage_store_sites, sparse_key_write_sites, array_layout_change_sites,
            promotable_arrays,
            loop_storage_scope.clone(), constants,
            current_class.clone(), helper_return, false, params, None, false,
            all_global_var_names.clone(), global_write_names.clone(), None, source_path.clone(), None, web,
        ));
        lowered_helpers.push(helper);
    }
    let owner_name = function.name.clone();
    let eager_parameters = function.flags.is_generator;
    // Its arguments were checked when the generator was created.
    let checks_parameters = !function.flags.describes_generator_frame;
    let binds_startup_assert_callback = function.flags.is_main;
    let resolves_assert_callback = crate::ir_lower::assert_resolvers::is_resolver_name(&function.name);
    let function_by_ref_return = function.flags.by_ref_return;
    let by_ref_params = function
        .params
        .iter()
        .map(|param| param.by_ref)
        .collect::<Vec<_>>();
    // By-reference parameters of a union of null, arrays and objects are checked on entry,
    // after the caller evaluated every argument (php's RECV order).
    let mut callable_variadic_guard: Option<(String, usize, String, PhpType)> = None;
    let reference_entry_guards = {
        let display = function
            .display_name
            .clone()
            .or_else(|| function.source_name.clone())
            .unwrap_or_else(|| function.name.clone());
        let mut position = 0;
        let mut guards = Vec::new();
        for (index, (name, php_type)) in params.iter().enumerate() {
            // Hidden ABI parameters (the receiver, a static method's late-static-binding class
            // id, func_get_args() state) are not PHP arguments and take no position.
            if name == "this"
                || name == crate::names::CALLED_CLASS_ID_LOCAL
                || name == crate::func_args::HIDDEN_ARGC_PARAM
                || name == crate::func_args::HIDDEN_ARGS_PARAM
            {
                continue;
            }
            position += 1;
            let by_ref = by_ref_params.get(index).copied().unwrap_or(false);
            let variadic = function
                .signature
                .as_ref()
                .is_some_and(|signature| signature.variadic.as_deref() == Some(name.as_str()));
            if variadic {
                // A variadic's storage need not carry its declared element type: a by-reference
                // collector is `array<mixed>` and one a descriptor or named arguments can fill is
                // promoted to an iterable container. The source hint keeps the contract, so a
                // `callable ...$xs` / `callable &...$xs` checks each value on entry from it.
                let callable_element = function
                    .signature
                    .as_ref()
                    .and_then(crate::types::signatures::variadic_source_element_type_expr)
                    .filter(|hint| crate::types::checker::type_expr_declares_callable(hint))
                    .map(crate::ir_lower::context::type_expr_to_php_type);
                if let Some(element) = callable_element {
                    callable_variadic_guard = Some((display.clone(), position, name.clone(), element));
                    continue;
                }
            }
            if by_ref && crate::ir_lower::expr::reference_parameter_needs_entry_guard(php_type) {
                guards.push((display.clone(), position, name.clone(), php_type.clone()));
            } else if !variadic && php_type.declares_callable() {
                // A declared `callable` keeps the PHP value it received, so PHP's binding
                // check (`must be of type callable, T given`) runs here, on entry. A by-reference
                // parameter checks the referenced value.
                guards.push((display.clone(), position, name.clone(), php_type.clone()));
            } else if let (true, false, PhpType::Array(element)) = (variadic, by_ref, php_type) {
                if element.declares_callable() {
                    callable_variadic_guard =
                        Some((display.clone(), position, name.clone(), (**element).clone()));
                }
            }
        }
        guards
    };
    let boxed_collector = function.flags.boxes_variadic_collector
        .then(|| function.signature.as_ref()?.variadic.clone())
        .flatten();
    // Hidden ABI parameters take no PHP argument position; a closure has no other leading ones.
    // A generator's collector arrives converted by its eager validator.
    let scalar_collector = function.closure_variadic_element.clone().filter(|_| !eager_parameters)
        .and_then(|element| {
        let signature = function.signature.as_ref()?;
        let index = crate::types::signatures::variadic_param_index(signature)?;
        let position = 1 + signature.params[..index].iter().filter(|(name, _)| {
            name != crate::func_args::HIDDEN_ARGC_PARAM && name != crate::func_args::HIDDEN_ARGS_PARAM
        }).count();
        let display = function.display_name.clone().unwrap_or_else(|| function.name.clone());
        Some((display, position, signature.params[index].0.clone(), element))
    });
    let reference_variadic = function.signature.as_ref().and_then(|signature| {
        let name = signature.variadic.as_ref()?;
        let index = signature.params.iter().position(|(candidate, _)| candidate == name)?;
        signature.ref_params.get(index).copied().unwrap_or(false).then(|| name.clone())
    });
    let mut builder = Builder::new(function);
    let entry = builder.create_named_block("entry", Vec::new());
    builder.set_entry(entry);
    builder.position_at_end(entry);
    let mut ctx = LoweringContext::new(
        builder,
        data,
        env,
        functions,
        extern_functions,
        extern_globals,
        callable_param_sigs,
        return_alias_summaries,
        fiber_return_sigs,
        classes,
        enums,
        interfaces,
        declared_trait_names,
        declared_trait_methods,
        declared_trait_properties,
        packed_classes,
        extern_classes,
        throw_access_sites,
        builtin_call_types,
        closure_generator_spans,
        scalar_guard_arg_sites,
        array_push_property_plans,
        member_receiver_types,
        array_append_element_types,
        element_value_views,
        local_value_read_types,

        boxed_reference_promotion_sites,
        first_class_builtin_call_types,
        generic_call_sites,
        loop_storage_types,
        string_incdec_locals,
        typed_scalar_store_sites,
        bind_kill_sites,
        ref_detach_sites,
        retype_sites,
        mixed_storage_store_sites,
        sparse_key_write_sites,
        array_layout_change_sites,
        promotable_arrays,
        loop_storage_scope,
        constants,
        top_level_env,
        current_class,
        owner_name,
        return_php_type,
        in_main,
        all_global_var_names,
        global_write_names,
        source_path,
        web,
    );
    if let Some(function_global_names) = function_global_names {
        ctx.set_function_global_names(function_global_names);
    }
    ctx.this_storage_stays_concrete = {
        let flags = &ctx.builder.function().flags;
        flags.is_method && !flags.is_static && !flags.is_closure
            && property_initializers.is_none() && !body.is_empty()
            && !crate::ir_lower::body_contains_eval_call(body)
    };
    ctx.eval_reference_snapshots = crate::ir_lower::body_contains_eval_call(body)
        || eval_scope_reads.is_some() || property_initializers.is_some();
    ctx.by_ref_return = function_by_ref_return;
    ctx.return_type_is_declared = return_type_is_declared;
    if let Some((scope_param, read_names, write_names, flush_names)) = eval_scope_reads {
        ctx.enable_eval_scope_access(scope_param, read_names, write_names, flush_names);
    }
    for (index, (name, php_type)) in params.iter().enumerate() {
        ctx.declare_local(name, php_type.clone());
        ctx.mark_local_initialized(name);
        if by_ref_params.get(index).copied().unwrap_or(false) {
            ctx.mark_ref_bound_local(name);
        }
    }
    // Parameter slots must remain the contiguous ABI prefix before hidden owners are appended.
    for (index, (name, _)) in params.iter().enumerate() {
        let incoming_cell = ctx.builder.function().params.get(index)
            .is_some_and(|parameter| parameter.by_ref && !parameter.variadic);
        if incoming_cell { ctx.retain_incoming_ref_cell(name); }
    }
    if let Some(name) = reference_variadic {
        ctx.mark_reference_marker_array_local(&name);
    }
    // PHP passes arrays BY VALUE. The call site hands the callee a `+0` borrow of the caller's
    // array, so `__rt_array_ensure_unique` (which only splits at refcount >= 2) stayed inert and
    // every write in the callee landed in the CALLER's storage. Re-bind each by-value container
    // parameter to an owning shadow slot, which restores the refcount the copy-on-write split
    // depends on. Exact PHP `array` parameters carry a boxed Mixed cell, so the shadow clones that
    // wrapper as well as retaining its payload. This one site is the single funnel for free
    // functions, methods, static methods and closures, so every call flavour, including
    // `call_user_func`, dynamic `$f(...)` and recursion, is covered without per-flavour code.
    //
    // Mixed parameters also need an owning cell: native return values must outlive an eval
    // caller's temporary arguments, and a boxed array mutation must not replace the caller's
    // cell payload. The resource-aware clone preserves shared resource identity.
    // By-reference parameters are excluded by definition: `array &$a` must alias, not copy.
    // `$this` is excluded because it is an object, never a container.
    for (index, (name, php_type)) in params.iter().enumerate() {
        if name == "this" {
            continue;
        }
        if !FunctionSig::parameter_needs_owned_shadow(
            php_type, by_ref_params.get(index).copied().unwrap_or(false),
        ) {
            continue;
        }
        if boxed_collector.as_deref() == Some(name.as_str()) {
            ctx.privatize_boxed_collector_param(name);
        } else {
            ctx.privatize_container_param(name, php_type, None);
        }
    }
    seed_recursive_closure_binding(&mut ctx, recursive_closure_binding);
    ctx.lower_with_final_string_storage(|ctx| {
        if !eager_parameters && checks_parameters {
            super::object_boundaries::guard_parameters(ctx, &reference_entry_guards);
            if let Some((display, position, name, element)) = &callable_variadic_guard {
                crate::ir_lower::expr::guard_declared_callable_variadic_entry(
                    ctx, display, *position, name, element,
                );
            }
        }
        if let Some((display, position, name, element)) = &scalar_collector {
            crate::ir_lower::expr::bind_declared_scalar_variadic_entry(
                ctx, display, *position, name, element,
            );
        }
        if let Some(class) = property_initializers {
            super::property_initializers::lower(ctx, class);
        } else if !super::throwable_constructors::lower(ctx)
            && !super::throwable_to_string::lower(ctx)
            && !super::core_methods::lower(ctx, body) {
            if eager_parameters {
                // Generators check their parameters eagerly elsewhere; these keep their
                // place at the start of the body. A declared `callable` is checked once, at
                // the call, by the generator's eager validator: checking it again here would
                // read a by-reference binding the caller may have changed since.
                for (display, position, name, php_type) in &reference_entry_guards {
                    if php_type.declares_callable() {
                        continue;
                    }
                    crate::ir_lower::expr::guard_reference_parameter_entry(ctx, display, *position, name, php_type);
                }
            }
            if binds_startup_assert_callback {
                crate::ir_lower::expr::assert_callback::bind_startup(ctx);
            }
            if resolves_assert_callback {
                crate::ir_lower::expr::assert_callback::bind_for_failure(ctx);
            }
            crate::ir_lower::reflection_deprecations::emit_pending_prologue(ctx);
            crate::ir_lower::numeric_storage::lower_body(ctx, body);
        }
    });
    terminate_open_block(&mut ctx);
    // Cleanup-only loads must follow the final frame representation after every
    // source-order store has had a chance to widen its local slot.
    ctx.builder.repair_owned_local_cleanup_load_types();
    // Final storage types are now known: erase deferred loop-store releases that
    // guard slots which never widened to lifetime-tracked storage (issue #534).
    ctx.builder.prune_untracked_release_local_slot_ops();
    // Pointer by-reference bindings need a pointer-word slot, which only the final storage shows.
    ctx.refuse_pointer_reference_bindings();
    // A typed by-reference parameter likewise needs a slot no statement of the body boxed.
    ctx.refuse_boxed_typed_reference_bindings();
    // Likewise, erase provisional releases for concrete local loads unless a
    // later store widened their final frame slot to Mixed (issue #538).
    ctx.builder.prune_borrowed_local_load_release_ops();
    // Provisional exception guards obey the same final-storage boundary. A
    // concrete slot remains the owner and must survive a throwing call.
    ctx.builder.prune_borrowed_local_load_guard_ops();
    // Publish the lowering-time ownership proof after provisional local-load
    // releases have been pruned, so codegen can consume EIR metadata instead of
    // maintaining a second producer allow-list (issue #595).
    ctx.finalize_value_ownership_metadata();
    let mut closures = ctx.into_closures();
    closures.extend(lowered_helpers);
    closures
}

/// Seeds a self-recursive closure capture as a static callable local inside its body.
fn seed_recursive_closure_binding(
    ctx: &mut LoweringContext<'_, '_>,
    binding: Option<RecursiveClosureBinding>,
) {
    let Some(binding) = binding else {
        return;
    };
    let captures = binding
        .captures
        .iter()
        .map(|(capture_name, by_ref)| ClosureCapture {
            value: ctx.load_local(capture_name, None).value,
            by_ref_local: by_ref.then(|| capture_name.clone()),
        })
        .collect();
    ctx.bind_static_callable_local(
        &binding.local_name,
        StaticCallableBinding::Closure {
            name: binding.closure_name,
            signature: binding.signature,
            captures,
            return_alias: binding.return_alias,
            loop_guarded: false,
            numeric_loop_guarded: false,
        },
    );
}

/// Appends lowered closure functions to the module with stable closure-table ids.
fn add_closures(module: &mut Module, closures: Vec<Function>) {
    for closure in closures {
        module.add_closure(closure);
    }
}

/// Marks a function as a generator using its signature classification and remaining yield tokens.
fn mark_generator_if_needed(
    function: &mut Function,
    body: &[Stmt],
    is_generator: bool,
) {
    // Named functions and methods pass the checker's source-body bit as `is_generator`.
    // Closures preserve the checker's source-body classification by literal span.
    // Retaining a true classification matters for two separate reasons:
    //
    // - Scanning `body` alone answers `false` once a pass has pruned the last `yield`, which is
    //   what made a folded generator compile to a plain function returning null and hang its
    //   `foreach` (issue #673).
    // - Falling back to `return_type == Generator`, as this did, conflates a generator with a
    //   FACTORY: `function f(): Generator { return inner(); }` declares and returns a Generator
    //   without being one. That made its `return` lower to `Generator::getReturn()` and its
    //   `foreach` yield nothing (issue #1086).
    //
    // The body scan stays as a second chance for callables whose signature this path cannot
    // reach, but it can only ever ADD generator-ness, never withhold it.
    if !is_generator && !crate::types::checker::yield_validation::body_contains_yield(body) {
        return;
    }
    function.flags.is_generator = true;
}

/// Returns whether the source hint is PHP's standalone `null` return type.
fn is_null_only_return_type(return_type: Option<&TypeExpr>) -> bool {
    matches!(return_type, Some(TypeExpr::Named(name)) if name.as_str().eq_ignore_ascii_case("null"))
}

/// Returns the EIR return type to lower a function body with.
///
/// For a generator the compiled body is a coroutine whose `return` produces the value later
/// read by `Generator::getReturn()`, so the body return type is `Mixed`. For every other
/// function it is the declared signature return type.
///
/// `is_generator` comes from source-body checker metadata for named callables and closures.
/// The additional body scan can only add
/// generator-ness, never withhold it. A declared `: Generator` return is
/// deliberately NOT consulted, because a factory declares one without being one.
fn generator_body_return_type(
    body: &[Stmt],
    signature_return: &PhpType,
    is_generator: bool,
) -> PhpType {
    if is_generator || crate::types::checker::yield_validation::body_contains_yield(body) {
        PhpType::Mixed
    } else {
        signature_return.clone()
    }
}

/// Adds a default function terminator when the current block can still fall through.
fn terminate_open_block(ctx: &mut LoweringContext<'_, '_>) {
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    if matches!(ctx.return_php_type, PhpType::Never) {
        let message = format!(
            "{}(): never-returning function must not implicitly return",
            crate::ir_lower::object_boundaries::callable_label(ctx),
        );
        crate::ir_lower::stmt::lower_throw_access_exception(
            ctx,
            "TypeError",
            &message,
            crate::span::Span::dummy(),
        );
        return;
    }
    if ctx.return_type_is_declared
        && !matches!(ctx.return_php_type, PhpType::Void)
        && !ctx.builder.function().flags.is_generator
    {
        let type_name = if ctx.builder.function().flags.is_null_return {
            "null".to_string()
        } else {
            crate::types::diagnostic_names::php_type_name(&ctx.return_php_type)
        };
        let message = format!(
            "{}(): Return value must be of type {}, none returned",
            crate::ir_lower::object_boundaries::callable_label(ctx),
            type_name,
        );
        crate::ir_lower::stmt::lower_throw_access_exception(
            ctx,
            "TypeError",
            &message,
            crate::span::Span::dummy(),
        );
        return;
    }
    if ctx.return_type == IrType::Void {
        ctx.emit_eval_scope_finalizer(None);
        ctx.builder.terminate(Terminator::Return { value: None });
        return;
    }
    if ctx.by_ref_return {
        // A by-reference result is a raw CELL ADDRESS the caller dereferences and may alias.
        // A fallthrough has no accepted reference to transport, and the default placeholder
        // would be a null or zero word the caller would read as a cell, so this path fails
        // closed with the same catchable `Error` the run-time provenance guard raises.
        crate::ir_lower::stmt::lower_throw_access_error(
            ctx,
            "Cannot return a reference from a path that has no by-reference return",
            crate::span::Span::dummy(),
        );
        return;
    }
    ctx.emit_eval_scope_finalizer(None);
    let value = emit_default_return_value(ctx);
    ctx.builder
        .terminate(Terminator::Return { value: Some(value) });
}

/// Emits a placeholder value compatible with the function return storage type.
fn emit_default_return_value(ctx: &mut LoweringContext<'_, '_>) -> crate::ir::ValueId {
    match ctx.return_type {
        IrType::I64 => ctx
            .builder
            .emit_with_effects(
                Op::ConstNull,
                Vec::new(),
                None,
                IrType::I64,
                PhpType::Void,
                Ownership::NonHeap,
                Op::ConstNull.default_effects(),
                None,
            )
            .expect("const_null produces a value"),
        IrType::F64 => ctx
            .builder
            .emit_with_effects(
                Op::ConstF64,
                Vec::new(),
                Some(Immediate::F64(0.0)),
                IrType::F64,
                PhpType::Float,
                Ownership::NonHeap,
                Op::ConstF64.default_effects(),
                None,
            )
            .expect("const_f64 produces a value"),
        IrType::Str => {
            let data = ctx.intern_string("");
            ctx.builder
                .emit_with_effects(
                    Op::ConstStr,
                    Vec::new(),
                    Some(Immediate::Data(data)),
                    IrType::Str,
                    PhpType::Str,
                    Ownership::Persistent,
                    Op::ConstStr.default_effects(),
                    None,
                )
                .expect("const_str produces a value")
        }
        IrType::TaggedScalar => ctx
            .builder
            .emit_with_effects(
                Op::ConstNull,
                Vec::new(),
                None,
                IrType::TaggedScalar,
                PhpType::TaggedScalar,
                Ownership::NonHeap,
                Op::ConstNull.default_effects(),
                None,
            )
            .expect("const_null produces a tagged scalar value"),
        IrType::Heap(_) if ctx.return_php_type.codegen_repr() == PhpType::Mixed => {
            // A Mixed-returning body that falls through yields PHP null. This is
            // how a generator with no explicit `return` produces the value later
            // read by `Generator::getReturn()`. Mirror the `return null;` path
            // (`coerce_to_return_type`): a null scalar boxed into a Mixed cell.
            let null_value = ctx
                .builder
                .emit_with_effects(
                    Op::ConstNull,
                    Vec::new(),
                    None,
                    IrType::I64,
                    PhpType::Void,
                    Ownership::NonHeap,
                    Op::ConstNull.default_effects(),
                    None,
                )
                .expect("const_null produces a value");
            // A fresh null is non-refcounted: there is no producer reference to
            // release, so this boxes directly rather than via box_value_as_mixed
            // (issue #484).
            ctx.emit_value(
                Op::MixedBox,
                vec![null_value],
                None,
                ctx.return_php_type.clone(),
                Op::MixedBox.default_effects(),
                None,
            )
            .value
        }
        IrType::Heap(_) => {
            let lowered = ctx.emit_value(
                Op::RuntimeCall,
                Vec::new(),
                None,
                ctx.return_php_type.clone(),
                effects_lookup::runtime_effects(),
                None,
            );
            lowered.value
        }
        IrType::Void => unreachable!("void returns do not materialize values"),
    }
}

/// Converts a checker signature into EIR parameter metadata.
fn function_params(signature: &FunctionSig) -> Vec<FunctionParam> {
    signature
        .params
        .iter()
        .enumerate()
        .map(|(index, (name, php_type))| FunctionParam {
            name: name.clone(),
            ir_type: value_ir_type(php_type),
            php_type: php_type.clone(),
            by_ref: signature.ref_params.get(index).copied().unwrap_or(false),
            variadic: signature.variadic.as_deref() == Some(name.as_str()),
        })
        .collect()
}

/// Returns an EIR ABI signature with boxed dynamic and object-reference parameters.
pub(crate) fn eir_signature_with_php_param_contracts(
    owner_name: &str,
    signature: &FunctionSig,
    callable_param_sigs: &std::collections::HashMap<(String, String), FunctionSig>,
) -> FunctionSig {
    let mut eir_signature = eir_signature_with_object_reference_contracts(signature);
    let mut has_dynamic_untyped_param = false;
    for (index, (name, php_type)) in eir_signature.params.iter_mut().enumerate() {
        let declared = signature
            .declared_params
            .get(index)
            .copied()
            .unwrap_or(false);
        let by_ref = signature.ref_params.get(index).copied().unwrap_or(false);
        let variadic = signature.variadic.as_deref() == Some(name.as_str());
        if by_ref {
            continue;
        }
        if index == 1
            && owner_name.rsplit_once("::").is_some_and(|(_, method)|
                php_symbol_key(method) == "__call")
        {
            // Runtime-selected magic calls can carry any PHP argument tags and string keys.
            // Call-site specialization must not become the hook body's physical array ABI.
            *php_type = PhpType::Mixed;
            has_dynamic_untyped_param = true;
            continue;
        }
        if declared && index == 1
            && owner_name.rsplit_once("::").is_some_and(|(_, method)|
                php_symbol_key(method) == "__callstatic")
            && matches!(php_type, PhpType::Array(element)
                if matches!(element.as_ref(), PhpType::Never | PhpType::Void))
        {
            // Eval-only static hooks still require materialized mixed array elements.
            *php_type = PhpType::Array(Box::new(PhpType::Mixed));
        }
        if !declared && !by_ref && !variadic {
            if preserve_untyped_eir_param_contract(
                owner_name,
                index,
                name,
                php_type,
                callable_param_sigs,
            ) {
                continue;
            }
            *php_type = PhpType::Mixed;
            has_dynamic_untyped_param = true;
        }
    }
    if has_dynamic_untyped_param && !signature.declared_return {
        eir_signature.return_type = if owner_name.rsplit_once("::")
            .is_some_and(|(_, method)| php_symbol_key(method) == "__call")
        {
            // An untyped hook can forward a boxed argument selected only at runtime.
            PhpType::Mixed
        } else {
            crate::types::dynamic_params::dynamic_param_container_return_type(&eir_signature.return_type)
        };
    }
    eir_signature
}

/// Returns a user function's signature with the parameter storage its call sites must produce.
///
/// The checker specializes an untyped by-value parameter from the calls it has seen, but the
/// compiled body receives it as a boxed Mixed cell (`eir_signature_with_php_param_contracts`).
/// Arguments have to be coerced to that cell, not to the specialized type: a recursive
/// `depth($v)` whose `mixed` value was unboxed to the `array` an outer call passes handed the
/// body an integer as an array pointer. Method tables are normalized before lowering
/// (`program::metadata::normalize_method_map_for_eir`); this is the same rule for functions.
///
/// Only parameters change. The return type stays the checker's, because callers derive their
/// view of it with `types::dynamic_params::caller_visible_return_type`.
pub(crate) fn user_function_call_signature(
    name: &str,
    signature: &FunctionSig,
    callable_param_sigs: &std::collections::HashMap<(String, String), FunctionSig>,
) -> FunctionSig {
    let mut call_signature = signature.clone();
    for (index, (param_name, php_type)) in call_signature.params.iter_mut().enumerate() {
        let declared = signature.declared_params.get(index).copied().unwrap_or(false);
        let by_ref = signature.ref_params.get(index).copied().unwrap_or(false);
        let variadic = signature.variadic.as_deref() == Some(param_name.as_str());
        if !declared
            && !by_ref
            && !variadic
            && !preserve_untyped_eir_param_contract(
                name,
                index,
                param_name,
                php_type,
                callable_param_sigs,
            )
        {
            *php_type = PhpType::Mixed;
        }
    }
    call_signature
}

/// Boxes declared object-reference parameters while retaining their source type metadata.
fn eir_signature_with_object_reference_contracts(signature: &FunctionSig) -> FunctionSig {
    let mut eir_signature = signature.clone();
    for (index, (_, php_type)) in eir_signature.params.iter_mut().enumerate() {
        if signature.ref_params.get(index).copied().unwrap_or(false)
            && matches!(php_type, PhpType::Object(_))
        {
            *php_type = PhpType::Mixed;
        }
    }
    eir_signature
}

/// Restores declared object-reference views for the body while retaining its boxed entry ABI.
fn logical_object_reference_body_signature(
    source_signature: &FunctionSig,
    eir_signature: &FunctionSig,
) -> FunctionSig {
    let mut body_signature = eir_signature.clone();
    for (index, (_, php_type)) in body_signature.params.iter_mut().enumerate() {
        let Some((_, source_type)) = source_signature.params.get(index) else {
            continue;
        };
        if source_signature
            .ref_params
            .get(index)
            .copied()
            .unwrap_or(false)
            && matches!(source_type.codegen_repr(), PhpType::Object(_))
        {
            *php_type = source_type.clone();
        }
    }
    body_signature
}

/// Marks boxed ABI parameters as materialization targets for reused runtime invokers.
fn eir_runtime_metadata_signature(signature: &FunctionSig) -> FunctionSig {
    let mut signature = signature.clone();
    for (index, (_, php_type)) in signature.params.iter().enumerate() {
        if matches!(php_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
            if let Some(declared) = signature.declared_params.get_mut(index) {
                *declared = true;
            }
        }
    }
    signature
}

/// Returns true when an inferred untyped parameter has an EIR-safe concrete ABI contract.
fn preserve_untyped_eir_param_contract(
    owner_name: &str,
    param_index: usize,
    param_name: &str,
    php_type: &PhpType,
    callable_param_sigs: &std::collections::HashMap<(String, String), FunctionSig>,
) -> bool {
    magic_method_param_keeps_eir_contract(owner_name, param_index, php_type)
        || matches!(php_type.codegen_repr(), PhpType::Callable)
        || callable_param_sigs.contains_key(&(owner_name.to_string(), param_name.to_string()))
}

/// Returns whether a checker-patched magic-method parameter must keep its real ABI type.
fn magic_method_param_keeps_eir_contract(
    owner_name: &str,
    param_index: usize,
    php_type: &PhpType,
) -> bool {
    let Some((_, method_name)) = owner_name.rsplit_once("::") else {
        return false;
    };
    let method_key = php_symbol_key(method_name);
    match method_key.as_str() {
        "__get" | "__isset" | "__unset" => {
            param_index == 0 && matches!(php_type.codegen_repr(), PhpType::Str)
        }
        "__set" => {
            param_index == 0 && matches!(php_type.codegen_repr(), PhpType::Str)
        }
        "__call" | "__callstatic" => {
            // The $args array keeps its contract only once call sites have
            // specialized the element type. The checker seeds it as
            // Array<Never>; eval-only magic calls never specialize it, and a
            // Never or normalized Void element would lower every $args[N] read to an empty
            // constant, so those fall back to the boxed Mixed widening.
            (param_index == 0 && matches!(php_type.codegen_repr(), PhpType::Str))
                || (param_index == 1
                    && matches!(php_type.codegen_repr(), PhpType::Array(_))
                    // Check the raw element type: codegen_repr normalizes the
                    // Never seed to Void and would hide it.
                    && !matches!(
                        php_type,
                        PhpType::Array(elem) if matches!(elem.as_ref(), PhpType::Never | PhpType::Void)
                    ))
        }
        _ => false,
    }
}

/// Converts closure captures into hidden EIR ABI parameters.
fn closure_capture_params(captures: &[(String, PhpType, bool)]) -> Vec<FunctionParam> {
    captures
        .iter()
        .map(|(name, php_type, by_ref)| FunctionParam {
            name: name.clone(),
            ir_type: value_ir_type(php_type),
            php_type: php_type.clone(),
            by_ref: *by_ref,
            variadic: false,
        })
        .collect()
}

/// Creates an initial local type environment from a function signature.
///
/// Under `--web`, request superglobals (`$_SERVER`/`$_GET`/`$_POST`/`$_SESSION`/…)
/// are seeded here so `local_type` returns their fixed `AssocArray{Str, Mixed}`
/// type inside function bodies. Without this, `$_SESSION = []` in a function
/// contextualizes as a scalar `Array(Never)` instead of a hash and crashes the
/// runtime when the store targets the shared `_eir_global__u_SESSION` slot.
/// `or_insert` never clobbers a parameter that happens to share a superglobal
/// name.
///
/// Outside `--web` nothing pre-initializes that shared global storage, so the
/// seeding is skipped: `local_type` falls back to `Mixed` for these names,
/// matching pre-superglobal-support behavior and avoiding a read/index-write
/// that dereferences a never-initialized (zeroed) global as a live Hash
/// pointer. See `crate::ir_lower::context::LoweringContext::global_alias_type`
/// for the matching gate on the fallback lookup path.
fn env_from_signature(signature: &FunctionSig, web: bool) -> TypeEnv {
    let mut env: TypeEnv = signature
        .params
        .iter()
        .map(|(name, php_type)| (name.clone(), php_type.clone()))
        .collect();
    if web {
        for name in crate::superglobals::SUPERGLOBALS {
            env.entry((*name).to_string())
                .or_insert_with(crate::superglobals::superglobal_type);
        }
    }
    env
}

/// Creates a closure environment that includes hidden captured locals.
fn env_with_closure_captures(
    signature: &FunctionSig,
    captures: &[(String, PhpType, bool)],
    web: bool,
) -> TypeEnv {
    let mut env = env_from_signature(signature, web);
    for (name, php_type, _) in captures {
        env.insert(name.clone(), php_type.clone());
    }
    env
}

/// Returns visible params followed by hidden closure capture params for slot setup.
fn params_with_closure_captures(
    signature: &FunctionSig,
    captures: &[(String, PhpType, bool)],
) -> Vec<(String, PhpType)> {
    let mut params = signature.params.clone();
    params.extend(
        captures
            .iter()
            .map(|(name, php_type, _)| (name.clone(), php_type.clone())),
    );
    params
}

/// Builds a fallback function signature from AST syntax when checker metadata is unavailable.
fn signature_from_ast(params: &AstParams, return_type: Option<&TypeExpr>) -> FunctionSig {
    signature_from_ast_with_variadic(params, return_type, None, false)
}

/// Builds an EIR closure signature and infers fallthrough-only closures as `void`.
fn closure_signature_from_ast(
    params: &AstParams,
    variadic: Option<&str>,
    variadic_by_ref: bool,
    return_type: Option<&TypeExpr>,
    body: &[Stmt],
    captures: &[(String, PhpType, bool)],
    ctx: &LoweringContext<'_, '_>,
    source_is_generator: bool,
    boxed_collector: bool,
) -> FunctionSig {
    let mut signature =
        signature_from_ast_with_variadic(params, return_type, variadic, variadic_by_ref);
    let owner = ctx.current_class.as_deref();
    let parent = owner.and_then(|owner| ctx.classes.get(owner))
        .and_then(|class| class.parent.as_deref());
    for default in &mut signature.defaults {
        *default = crate::types::checker::normalize_lexical_callable_default(default, owner, parent)
            .expect("closure defaults passed lexical validation before EIR lowering");
    }
    signature.is_generator = source_is_generator
        || crate::types::checker::yield_validation::body_contains_yield(body);
    if signature.is_generator {
        signature.return_type = PhpType::Object("Generator".to_string());
        return signature;
    }
    if return_type.is_none() {
        // A returned collector has the type the body reads it with, not its ABI storage.
        let mut body_params = signature.params.clone();
        if let (true, Some(index)) =
            (boxed_collector, crate::types::signatures::variadic_param_index(&signature))
        {
            body_params[index].1 = PhpType::php_array();
        }
        if let Some(return_ty) =
            direct_closure_return_type(
                body,
                captures,
                &body_params,
                ctx,
            )
        {
            signature.return_type = return_ty;
        } else if !body_contains_value_return(body) {
            signature.return_type = PhpType::Void;
        }
    }
    signature
}

/// Infers a closure return type for the no-fallthrough `return <expr>;` shape.
fn direct_closure_return_type(
    body: &[Stmt],
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
    ctx: &LoweringContext<'_, '_>,
) -> Option<PhpType> {
    let [stmt] = body else {
        return None;
    };
    let StmtKind::Return(Some(expr)) = &stmt.kind else {
        return None;
    };
    Some(direct_closure_return_expr_type(
        expr,
        captures,
        params,
        ctx,
    ))
}

/// Joins the types of two alternative arms of a directly returned closure expression: equal
/// types stay, any disagreement is the boxed `mixed` every arm can be stored in.
fn join_closure_return_arms(left: PhpType, right: PhpType) -> PhpType {
    if left == right { left } else { PhpType::Mixed }
}

/// Returns a direct closure return expression type, consulting capture and parameter
/// metadata first. A bare `return $x` where `$x` is a parameter must adopt the parameter's
/// declared type (e.g. `mixed`) rather than falling back to the syntactic integer default,
/// which would otherwise coerce a boxed Mixed argument to an integer on return. A
/// `return $obj->prop` where `$obj` is a captured/parameter object of a known class adopts
/// the property's declared type, so a `fn &() => $o->items` closure returns the array type
/// rather than the syntactic integer default. An array literal built out of those same
/// variables and scoped constants resolves its element/value slots the same way (see
/// `direct_closure_return_array_type`). A call resolves through the same metadata ordinary
/// call lowering uses, and a call whose callee is only known at runtime is boxed `Mixed`.
fn direct_closure_return_expr_type(
    expr: &crate::parser::ast::Expr,
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
    ctx: &LoweringContext<'_, '_>,
) -> PhpType {
    if matches!(expr.kind, ExprKind::Null) {
        return PhpType::Mixed;
    }
    // A postfix chain holding `?->` is lowered as one lazy unit whose short-circuit and success
    // paths share one boxed result, so that box is what the body returns.
    if let Some(storage) = crate::ir_lower::expr::nullsafe_chain_result_storage_type(expr) {
        return storage;
    }
    // The checker types these wrappers from what they wrap, so this re-derivation must look
    // through them too: `fn() => @filesize($p)` fell to the syntactic fallback, which knows
    // `filesize` only as `int`, and lost the `false` of the checked `int|false`.
    match &expr.kind {
        ExprKind::ErrorSuppress(inner) | ExprKind::Clone(inner) => {
            return direct_closure_return_expr_type(inner, captures, params, ctx);
        }
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            return join_closure_return_arms(
                direct_closure_return_expr_type(then_expr, captures, params, ctx),
                direct_closure_return_expr_type(else_expr, captures, params, ctx),
            );
        }
        ExprKind::ShortTernary { value, default } | ExprKind::NullCoalesce { value, default } => {
            return join_closure_return_arms(
                direct_closure_return_expr_type(value, captures, params, ctx),
                direct_closure_return_expr_type(default, captures, params, ctx),
            );
        }
        ExprKind::Match { arms, default, .. } => {
            let mut joined: Option<PhpType> = None;
            for arm in arms.iter().map(|(_, arm)| arm).chain(default.as_deref()) {
                let arm_ty = direct_closure_return_expr_type(arm, captures, params, ctx);
                joined = Some(match joined {
                    Some(previous) => join_closure_return_arms(previous, arm_ty),
                    None => arm_ty,
                });
            }
            if let Some(joined) = joined {
                return joined;
            }
        }
        _ => {}
    }
    if let ExprKind::FunctionCall { name, .. } = &expr.kind {
        if let Some(ty) = ctx.builtin_call_types.get(&expr.span) {
            return ty.clone();
        }
        // A USER function is not in `builtin_call_types` -- that map only records builtin call
        // results -- so without this the call fell all the way to the syntactic fallback at the
        // end of this function, whose `FunctionCall` arm answers `Int` for anything it does not
        // recognize. `$f = function ($v) { return tag($v); }` therefore returned a declared
        // `: string` through an int slot and printed 0, with no diagnostic (issue #1028). The
        // checker gets this right; only this re-derivation did not.
        // Through the caller rule, NOT the raw signature type, because that is what ordinary
        // call lowering hands back and the two have to agree. A callee with an untyped by-value
        // parameter receives it as a boxed Mixed, so a container it builds out of that parameter
        // has Mixed elements whatever the signature's inferred element type says. Copying the
        // raw type here stamped `array<string>` on a call that really produces `array<mixed>`,
        // and the caller then read the boxed element with the wrong layout: the element came
        // back as its own pointer printed as an integer. Raised in review.
        // The rule is read before the boxed storage of a callee returning only `null`s
        // (`caller_visible_checker_return_type`), so such a closure keeps `array<void>`, as on
        // main: its `StaticCallableBinding` signature is all a `?:` or `??` merge of `$f()` can
        // read, and beside a pointer array that arm must join into `?ptr<T>` (task 1539dae5
        // tracks closures and methods).
        if let Some(sig) = ctx.functions.get(name.as_str()) {
            return crate::types::dynamic_params::caller_visible_checker_return_type(sig);
        }
    }
    // The other call shapes fell to the same syntactic fallback, whose answer for a call it does
    // not recognize is `Int`: `function () use ($o) { return $o->name(); }` returned a string
    // through an int slot and printed 0 (issue #1269), and a captured closure, an expression
    // call or a pipe did the same (issue #1272). Methods resolve through the metadata their call
    // lowering reads; a callee chosen at runtime hands back a boxed result.
    match &expr.kind {
        ExprKind::MethodCall { object, method, .. } => {
            let receiver_ty = match &object.kind {
                ExprKind::This => captures
                    .iter()
                    .find(|(capture_name, _, _)| capture_name == "this")
                    .map(|(_, ty, _)| ty.clone())
                    .unwrap_or(PhpType::Mixed),
                _ => direct_closure_return_expr_type(object, captures, params, ctx),
            };
            return crate::ir_lower::expr::closure_return_method_call_type(
                ctx,
                &receiver_ty,
                method,
                expr,
            );
        }
        ExprKind::StaticMethodCall { receiver, method, .. } => {
            return crate::ir_lower::expr::static_method_call_expr_type_for_ir(
                ctx, receiver, method,
            )
            .unwrap_or(PhpType::Mixed);
        }
        ExprKind::ClosureCall { .. }
        | ExprKind::ExprCall { .. }
        | ExprKind::Pipe { .. }
        | ExprKind::NullsafeDynamicMethodCall { .. } => return PhpType::Mixed,
        _ => {}
    }
    // An array literal returned directly is stamped with this inferred type and its elements
    // are coerced into it by `lower_return_expr`, so its slots must be resolved against the
    // closure signature instead of the syntactic integer default.
    if let ExprKind::ArrayLiteral(items) = &expr.kind {
        if !items.is_empty() {
            return direct_closure_return_array_type(
                items,
                captures,
                params,
                ctx,
            );
        }
    }
    if let ExprKind::ArrayLiteralAssoc(pairs) = &expr.kind {
        if !pairs.is_empty() {
            return direct_closure_return_assoc_literal_type(
                pairs,
                captures,
                params,
                ctx,
            );
        }
    }
    if let ExprKind::ArrayLiteralMixed(entries) = &expr.kind {
        return direct_closure_return_mixed_literal_type(
            entries,
            captures,
            params,
            ctx,
        );
    }
    if let ExprKind::ScopedConstantAccess { receiver, name } = &expr.kind {
        // A descendant can override static::CONST with a different storage type.
        if matches!(receiver, crate::parser::ast::StaticReceiver::Static) {
            return PhpType::Mixed;
        }
        if let Some(class_name) =
            crate::ir_lower::expr::static_receiver_class_name(ctx, receiver)
        {
            if ctx.enums.get(&class_name).is_some_and(|enum_info| {
                enum_info.cases.iter().any(|case| case.name.as_str() == name.as_str())
            }) {
                return PhpType::Mixed;
            }
            if let Some(value) = ctx.scoped_constant_value(&class_name, name) {
                return direct_closure_return_expr_type(&value, captures, params, ctx);
            }
        }
    }
    if let ExprKind::Variable(name) = &expr.kind {
        if let Some((_, php_type, _)) = captures
            .iter()
            .find(|(capture_name, _, _)| capture_name == name)
        {
            return php_type.clone();
        }
        if let Some((_, php_type)) = params.iter().find(|(param_name, _)| param_name == name) {
            return php_type.clone();
        }
    }
    // The syntactic fallback answers `int` for a step and truncated a float operand.
    if let ExprKind::PreIncrement(name)
    | ExprKind::PostIncrement(name)
    | ExprKind::PreDecrement(name)
    | ExprKind::PostDecrement(name) = &expr.kind
    {
        let operand = captures
            .iter()
            .find(|(capture_name, _, _)| capture_name == name)
            .map(|(_, ty, _)| ty)
            .or_else(|| params.iter().find(|(param_name, _)| param_name == name).map(|(_, ty)| ty));
        return crate::ir_lower::expr::step_result_type(expr, operand.unwrap_or(&PhpType::Mixed));
    }
    if let ExprKind::BinaryOp { left, op, right } = &expr.kind {
        let left_ty = direct_closure_return_expr_type(left, captures, params, ctx);
        let right_ty = direct_closure_return_expr_type(right, captures, params, ctx);
        if let Some(plan) = crate::types::object_operators::binary_plan(op, &left_ty, &right_ty) {
            return plan.result_type(op);
        }
    }
    if let ExprKind::PropertyAccess { object, property } = &expr.kind {
        let receiver_name = match &object.kind {
            ExprKind::Variable(name) => Some(name.as_str()),
            ExprKind::This => Some("this"),
            _ => None,
        };
        if let Some(receiver_name) = receiver_name {
            let receiver_ty = captures
                .iter()
                .find(|(capture_name, _, _)| capture_name == receiver_name)
                .map(|(_, ty, _)| ty)
                .or_else(|| {
                    params
                        .iter()
                        .find(|(param_name, _)| param_name == receiver_name)
                        .map(|(_, ty)| ty)
                });
            match receiver_ty {
                Some(PhpType::Object(class)) => {
                    if let Some(info) = ctx.classes.get(class.trim_start_matches('\\')) {
                        if let Some((_, ty)) =
                            info.properties.iter().find(|(name, _)| name == property)
                        {
                            return ty.clone();
                        }
                    }
                    if receiver_name == "this" {
                        // A method-defined closure may later be rebound to an unrelated class.
                        // Its signature keeps the enclosing `$this` type so ordinary known
                        // properties remain precise, but a property absent from that class is
                        // resolved against the eventual bound receiver and must stay boxed.
                        return PhpType::Mixed;
                    }
                }
                Some(receiver_ty) if receiver_ty.codegen_repr() == PhpType::Mixed => {
                    // A runtime-shaped receiver makes the property runtime-shaped too. Falling
                    // through to syntactic inference stamps an otherwise unknown property read
                    // as `int`; a later scoped `Closure::bind` clone can then find a string slot
                    // correctly but coerce that string through the stale integer signature.
                    return PhpType::Mixed;
                }
                _ => {}
            }
        } else if let PhpType::Object(class) = direct_closure_return_expr_type(object, captures, params, ctx) {
            // `(new P)->name`: the receiver's own expression names its class.
            let declared = ctx.classes.get(class.trim_start_matches('\\'));
            if let Some((_, ty)) =
                declared.and_then(|info| info.properties.iter().find(|(name, _)| name == property))
            {
                return ty.clone();
            }
        }
    }
    guessed_closure_return_expr_type(expr, captures, params, ctx)
        .unwrap_or_else(|| crate::types::checker::infer_expr_type_syntactic(expr))
}

/// Types the closure return shapes that `infer_expr_type_syntactic` cannot see into.
///
/// That function ends in `_ => Int`, so a read or an update it does not recognize came back as
/// an integer whatever it held: `return $x = 2.5;` returned `int(2)`, and `return $names[0];`
/// returned `int(0)`. A shape is given a concrete type here only when its storage is known.
/// Otherwise it is boxed `Mixed`, which holds any PHP value. `None` means that the syntactic
/// answer is a real one.
fn guessed_closure_return_expr_type(
    expr: &crate::parser::ast::Expr,
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
    ctx: &LoweringContext<'_, '_>,
) -> Option<PhpType> {
    match &expr.kind {
        // Negating the smallest int promotes it to a float, so only a float or a literal operand
        // has one static answer.
        ExprKind::Negate(inner) => {
            Some(match direct_closure_return_expr_type(inner, captures, params, ctx) {
                PhpType::Float => PhpType::Float,
                PhpType::Int if matches!(inner.kind, ExprKind::IntLiteral(_)) => PhpType::Int,
                _ => PhpType::Mixed,
            })
        }
        ExprKind::ArrayAccess { array, .. } => {
            Some(match direct_closure_return_expr_type(array, captures, params, ctx) {
                // A buffer read never yields null, and a record element is its raw address.
                PhpType::Buffer(element) => match *element {
                    PhpType::Packed(record) => PhpType::Pointer(Some(record)),
                    element => element,
                },
                PhpType::Array(element) | PhpType::AssocArray { value: element, .. }
                    if matches!(*element, PhpType::Pointer(_) | PhpType::Buffer(_)) =>
                {
                    *element
                }
                PhpType::Str => PhpType::Str,
                // A missing element reads as null, which no unboxed slot can hold.
                _ => PhpType::Mixed,
            })
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            let ty = crate::ir_lower::expr::static_property_result_type(ctx, receiver, property, expr);
            // A slot that only ever holds null is boxed, like a returned `null` literal.
            Some(if matches!(ty, PhpType::Void | PhpType::Never) { PhpType::Mixed } else { ty })
        }
        ExprKind::ConstRef(name) => ctx.constant_value(name.as_str()).map(|(value, _)| {
            let value = crate::parser::ast::Expr::new(value, expr.span);
            direct_closure_return_expr_type(&value, captures, params, ctx)
        }),
        ExprKind::Assignment { .. }
        | ExprKind::PropertyAccess { .. }
        | ExprKind::NullsafePropertyAccess { .. }
        | ExprKind::DynamicPropertyAccess { .. }
        | ExprKind::NullsafeDynamicPropertyAccess { .. }
        | ExprKind::NewDynamic { .. }
        | ExprKind::Cast { target: crate::parser::ast::CastType::Object, .. } => {
            Some(PhpType::Mixed)
        }
        _ => None,
    }
}

/// Returns literal storage for a closure return, resolving elements and spread keys
/// against the closure's captures and parameters.
///
/// This mirrors `crate::ir_lower::expr::array_literal_type_for_ir`, which types the very
/// same literal while lowering the body from `LoweringContext::local_types`. The two must
/// agree: `lower_return_expr` feeds the inferred return element type back into
/// `lower_array_literal_with_expected_type`, so a slot typed `int` here casts a boxed
/// `Mixed` argument to an integer on the way into the array — `function (mixed $a, mixed $b)
/// { return [$a, $b]; }` called as `(1, "z")` produced `[1, 0]`. The syntactic fallback used
/// before this helper existed types every unrecognized item `int`, which also mis-stamped
/// `string`, `float`, `bool`, and `array` parameters.
fn direct_closure_return_array_type(
    items: &[crate::parser::ast::Expr],
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
    ctx: &LoweringContext<'_, '_>,
) -> PhpType {
    let mut has_hash_spread = false;
    let mut item_types = Vec::with_capacity(items.len());
    for item in items {
        if let ExprKind::Spread(inner) = &item.kind {
            has_hash_spread |= matches!(
                direct_closure_return_expr_type(
                    inner,
                    captures,
                    params,
                    ctx,
                )
                .codegen_repr(),
                PhpType::AssocArray { .. } | PhpType::Mixed
            );
        }
        item_types.push(direct_closure_return_array_item_type(
            item,
            captures,
            params,
            ctx,
        ));
    }
    // Only the indexed form joins related classes to their common ancestor, like
    // `array_literal_type_for_ir`; a hash built from a spread keeps the representation widening.
    let elem_ty = item_types.into_iter().fold(PhpType::Never, |elem_ty, item_ty| {
        if has_hash_spread {
            crate::ir_lower::expr::merge_ir_indexed_element_type(elem_ty, item_ty)
        } else {
            crate::ir_lower::expr::merge_ir_literal_element_type(ctx, elem_ty, item_ty)
        }
    });
    if has_hash_spread {
        PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(elem_ty) }
    } else {
        PhpType::Array(Box::new(elem_ty))
    }
}

/// Returns the EIR storage element type contributed by one indexed array-literal item.
///
/// A spread contributes its source array's element type (widened to `Mixed` for an
/// empty/unknown source, since `Void`/`Never` has no array-element representation), matching
/// the `ExprKind::Spread` arm of `array_literal_element_type_for_ir`.
fn direct_closure_return_array_item_type(
    item: &crate::parser::ast::Expr,
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
    ctx: &LoweringContext<'_, '_>,
) -> PhpType {
    if let ExprKind::Spread(inner) = &item.kind {
        let source = direct_closure_return_array_item_type(
            inner,
            captures,
            params,
            ctx,
        );
        return match source.codegen_repr() {
            PhpType::Array(elem) => match elem.codegen_repr() {
                PhpType::Void | PhpType::Never => PhpType::Mixed,
                other => other,
            },
            PhpType::AssocArray { value, .. } => value.codegen_repr(),
            _ => PhpType::Mixed,
        };
    }
    // `null` has no narrower storage than the boxed cell, exactly as the lowering-side
    // `ExprKind::Null` arm decides.
    if matches!(item.kind, ExprKind::Null) {
        return PhpType::Mixed;
    }
    // A literal slot takes the element type of the container it reads, as
    // `array_literal_element_type_for_ir` decides while lowering the body.
    if let ExprKind::ArrayAccess { array, .. } = &item.kind {
        if let PhpType::Array(element) | PhpType::AssocArray { value: element, .. } =
            direct_closure_return_expr_type(array, captures, params, ctx)
        {
            if !matches!(*element, PhpType::Void | PhpType::Never) {
                return crate::ir_lower::expr::ir_array_storage_type(*element);
            }
        }
    }
    crate::ir_lower::expr::ir_array_storage_type(direct_closure_return_expr_type(
        item,
        captures,
        params,
        ctx,
    ))
}

/// Returns the EIR storage type for an associative array literal returned directly from a
/// closure, resolving each value against the closure's captures and parameters.
///
/// Keys keep the syntactic rules (`normalized_array_key_type` / `merge_array_key_types`)
/// used by `assoc_array_literal_type_for_ir`; only the value slots need the signature,
/// since a `function (string $s) { return ['k' => $s]; }` value slot typed `int` made the
/// caller read the string payload back as a raw integer.
fn direct_closure_return_assoc_literal_type(
    pairs: &[(crate::parser::ast::Expr, crate::parser::ast::Expr)],
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
    ctx: &LoweringContext<'_, '_>,
) -> PhpType {
    let mut key_ty = PhpType::Never;
    let mut value_ty = PhpType::Never;
    for (key, value) in pairs {
        let next_key = crate::types::normalized_array_key_type(
            key,
            crate::types::checker::infer_expr_type_syntactic(key),
        );
        let next_value = direct_closure_return_array_item_type(
            value,
            captures,
            params,
            ctx,
        );
        key_ty = if matches!(key_ty, PhpType::Never) {
            next_key
        } else {
            crate::types::merge_array_key_types(key_ty, next_key)
        };
        value_ty = crate::ir_lower::expr::merge_ir_assoc_value_type(value_ty, next_value);
    }
    PhpType::AssocArray {
        key: Box::new(key_ty),
        value: Box::new(value_ty),
    }
}

/// Returns the EIR storage type for a directly returned literal that mixes keys with spreads.
///
/// The lowering (`lower_mixed_array_literal`) always builds a hash, and a spread renumbers the
/// integer keys it contributes, so the KEY slot is `Mixed` regardless of the written keys; the
/// value slot merges every entry's storage type, with a spread contributing its source's.
fn direct_closure_return_mixed_literal_type(
    entries: &[crate::parser::ast::ArrayEntry],
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
    ctx: &LoweringContext<'_, '_>,
) -> PhpType {
    let mut value_ty = PhpType::Never;
    for entry in entries {
        let next_value = match entry {
            crate::parser::ast::ArrayEntry::Spread(source) => {
                direct_closure_return_assoc_spread_entry_types(
                    source,
                    captures,
                    params,
                    ctx,
                )
                .1
            }
            crate::parser::ast::ArrayEntry::Keyed(_, value)
            | crate::parser::ast::ArrayEntry::Value(value)
            | crate::parser::ast::ArrayEntry::Reference(value)
            | crate::parser::ast::ArrayEntry::KeyReference(_, value) => direct_closure_return_array_item_type(
                value,
                captures,
                params,
                ctx,
            ),
        };
        value_ty = crate::ir_lower::expr::merge_ir_assoc_value_type(value_ty, next_value);
    }
    PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(value_ty),
    }
}

/// Returns the `(key, value)` storage types one `...$source` entry of a directly returned literal
/// contributes, resolved against the closure's captures and parameters.
///
/// An indexed source contributes integer keys, a hash source contributes its own key type, and a
/// source this pass cannot name stays `Mixed` on both slots.
fn direct_closure_return_assoc_spread_entry_types(
    inner: &crate::parser::ast::Expr,
    captures: &[(String, PhpType, bool)],
    params: &[(String, PhpType)],
    ctx: &LoweringContext<'_, '_>,
) -> (PhpType, PhpType) {
    let source = direct_closure_return_array_item_type(
        inner,
        captures,
        params,
        ctx,
    );
    match source.codegen_repr() {
        PhpType::Array(elem) => (PhpType::Int, elem.codegen_repr()),
        PhpType::AssocArray { key, value } => (key.codegen_repr(), value.codegen_repr()),
        _ => (PhpType::Mixed, PhpType::Mixed),
    }
}

/// Returns true when a statement list contains a `return <expr>` for its own function body.
fn body_contains_value_return(statements: &[Stmt]) -> bool {
    statements.iter().any(stmt_contains_value_return)
}

/// Returns true when `stmt` can return a value from the currently lowered function body.
fn stmt_contains_value_return(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Return(Some(_)) => true,
        StmtKind::Return(None) => false,
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            body_contains_value_return(then_body)
                || elseif_clauses
                    .iter()
                    .any(|(_, body)| body_contains_value_return(body))
                || else_body
                    .as_ref()
                    .is_some_and(|body| body_contains_value_return(body))
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            body_contains_value_return(then_body)
                || else_body
                    .as_ref()
                    .is_some_and(|body| body_contains_value_return(body))
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => body_contains_value_return(body),
        StmtKind::For {
            init, update, body, ..
        } => {
            init.as_ref()
                .is_some_and(|stmt| stmt_contains_value_return(stmt.as_ref()))
                || update
                    .as_ref()
                    .is_some_and(|stmt| stmt_contains_value_return(stmt.as_ref()))
                || body_contains_value_return(body)
        }
        StmtKind::Switch { cases, default, .. } => {
            cases
                .iter()
                .any(|(_, body)| body_contains_value_return(body))
                || default
                    .as_ref()
                    .is_some_and(|body| body_contains_value_return(body))
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            body_contains_value_return(try_body)
                || catches
                    .iter()
                    .any(|catch| body_contains_value_return(&catch.body))
                || finally_body
                    .as_ref()
                    .is_some_and(|body| body_contains_value_return(body))
        }
        _ => false,
    }
}

/// Builds a fallback function signature from AST syntax and optional variadic metadata.
fn signature_from_ast_with_variadic(
    params: &AstParams,
    return_type: Option<&TypeExpr>,
    variadic: Option<&str>,
    variadic_by_ref: bool,
) -> FunctionSig {
    let mut signature = FunctionSig {
        params: params
            .iter()
            .map(|(name, ty, _, _)| {
                (
                    name.clone(),
                    ty.as_ref()
                        .map(type_expr_to_php_type)
                        .unwrap_or(PhpType::Mixed),
                )
            })
            .collect(),
        param_type_exprs: params
            .iter()
            .map(|(_, type_ann, _, _)| type_ann.clone())
            .collect(),
        param_attributes: Vec::new(),
        defaults: params
            .iter()
            .map(|(_, _, default, _)| default.clone())
            .collect(),
        return_type: return_type
            .map(type_expr_to_php_type)
            .unwrap_or(PhpType::Mixed),
        declared_return: return_type.is_some(),
        by_ref_return: false,
        ref_params: params.iter().map(|(_, _, _, by_ref)| *by_ref).collect(),
        declared_params: params.iter().map(|(_, ty, _, _)| ty.is_some()).collect(),
        variadic: variadic.map(str::to_string),
        deprecation: None,
        is_generator: false,
    };
    append_variadic_param_slot(&mut signature, variadic_by_ref);
    signature
}

/// Adds the variadic `array<mixed>` parameter slot omitted from parsed parameter tuples.
fn append_variadic_param_slot(signature: &mut FunctionSig, variadic_by_ref: bool) {
    let Some(variadic) = signature.variadic.clone() else {
        return;
    };
    if signature.params.iter().any(|(name, _)| name == &variadic) {
        return;
    }
    signature
        .params
        .push((variadic, PhpType::Array(Box::new(PhpType::Mixed))));
    signature.param_type_exprs.push(None);
    signature.defaults.push(None);
    signature.ref_params.push(variadic_by_ref);
    signature.declared_params.push(false);
}

/// Finds a method signature using PHP's case-insensitive method key convention.
fn method_signature<'a>(
    class: &'a crate::types::ClassInfo,
    method_name: &str,
    is_static: bool,
) -> Option<&'a FunctionSig> {
    let methods = if is_static {
        &class.static_methods
    } else {
        &class.methods
    };
    methods
        .get(method_name)
        .or_else(|| methods.get(&method_name.to_ascii_lowercase()))
}

/// Formats a compact source signature string for textual EIR diagnostics.
fn source_signature(name: &str, signature: &FunctionSig) -> String {
    let params = signature
        .params
        .iter()
        .map(|(param, php_type)| format!("{}: {}", param, php_type))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{}({}) -> {}", name, params, signature.return_type)
}
