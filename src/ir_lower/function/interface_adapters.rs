//! Purpose:
//! Builds EIR interface adapters for optional parameters and added reference returns.
//!
//! Called from:
//! - `crate::ir_lower::program` after class-like methods and constructor thunks.
//! - `crate::ir_lower::function::narrowed_vtable_adapters`, for retired class-vtable slots.
//!
//! Key details:
//! - Default expressions and reference arguments use ordinary method-call lowering.
//! - The adapter has the interface ABI and returns through ordinary ownership cleanup.
//! - Reference results are forwarded through a managed local cell, never as payload values.
//! - `#[ReturnTypeWillChange]` lets an override of a builtin method return a type its ancestor's
//!   callers cannot hold at all; such an adapter runs the override, then throws a `TypeError`.

use super::*;
use crate::codegen_support::source_method_adapters::{plan_method_abi, MethodAbiPlan};

/// Adds deterministic interface entries that need source-call or return adaptation.
pub(crate) fn lower_optional_interface_adapters(module: &mut Module) {
    let mut adapters = Vec::new();
    for class in module.class_infos.values() {
        for interface_name in &class.interfaces {
            let Some(interface) = module.interface_infos.get(interface_name) else { continue; };
            for method in &interface.method_order {
                let Some(owner) = class.method_impl_classes.get(method) else { continue; };
                let Some(actual) = module.class_infos.get(owner).and_then(|info| info.methods.get(method)) else { continue; };
                let Some(caller) = interface.methods.get(method) else { continue; };
                if plan_method_abi(caller, actual) != Ok(MethodAbiPlan::OptionalDefaults) { continue; }
                let name = crate::names::interface_method_wrapper_symbol(
                    class.class_id, interface.interface_id, method,
                );
                adapters.push((name, owner.clone(), method.clone(), caller.clone()));
            }
        }
    }
    adapters.sort_by(|left, right| left.0.cmp(&right.0));
    for (name, owner, method, caller) in adapters {
        let function = lower_method_adapter(module, &name, &owner, &method, &caller, false);
        module.add_function(function);
    }
}

/// Lowers one interface-to-concrete call with the interface's explicit parameters.
///
/// `crate::ir_lower::function::narrowed_vtable_adapters` reuses it with a retired class-vtable
/// slot's signature in place of the interface's. The adapter of a static slot receives the
/// called class instead of an object and forwards it through a `static::` call.
pub(super) fn lower_method_adapter(
    module: &mut Module, name: &str, owner: &str, method: &str, caller: &FunctionSig, is_static: bool,
) -> Function {
    let span = Span::dummy();
    let (receiver_name, receiver_type) = if is_static {
        (crate::names::CALLED_CLASS_ID_LOCAL.to_string(), PhpType::Int)
    } else {
        (crate::names::generated_local_name("__elephc_interface_receiver"), PhpType::Object(owner.to_string()))
    };
    let mut signature = caller.clone();
    let physical = override_sig(module, owner, method, is_static);
    let forwards_collector = physical.is_some_and(|physical| shares_source_collector(caller, physical));
    let forwarded_collector = crate::ir_lower::expr::forwarded_collector_local();
    if forwards_collector {
        let index = crate::types::signatures::variadic_param_index(caller).expect("shared collector exists");
        signature.params[index].0 = forwarded_collector.clone();
        signature.variadic = Some(forwarded_collector.clone());
    }
    signature.params.insert(0, (receiver_name.clone(), receiver_type));
    signature.param_type_exprs.insert(0, None);
    signature.param_attributes.insert(0, Vec::new());
    signature.defaults.insert(0, None);
    signature.ref_params.insert(0, false);
    signature.declared_params.insert(0, true);
    let forwarded = caller.params.iter().filter(|(name, _)| name != crate::func_args::HIDDEN_ARGC_PARAM)
            .map(|(name, _)| {
                let value = Expr::new(ExprKind::Variable(name.clone()), span);
                if caller.variadic.as_deref() != Some(name.as_str()) { return value; }
                let value = if forwards_collector {
                    Expr::new(ExprKind::Variable(forwarded_collector.clone()), span)
                } else { value };
                let value = if crate::func_args::sig_collects_optional_arg_count(caller) {
                    Expr::new(ExprKind::FunctionCall {
                        name: crate::names::Name::unqualified("array_slice"),
                        args: vec![value, Expr::new(ExprKind::IntLiteral(1), span)],
                    }, span)
                } else { value };
                Expr::new(ExprKind::Spread(Box::new(value)), span)
            }).collect();
    let call = Expr::new(if is_static {
        ExprKind::StaticMethodCall {
            receiver: crate::parser::ast::StaticReceiver::Static, method: method.to_string(), args: forwarded,
        }
    } else {
        ExprKind::MethodCall {
            object: Box::new(Expr::new(ExprKind::Variable(receiver_name), span)),
            method: method.to_string(), args: forwarded,
        }
    }, span);
    let source_name = module.class_infos.get(owner)
        .and_then(|info| info.method_decls.iter().find(|decl| crate::names::php_symbol_key(&decl.name) == method))
        .map_or(method, |decl| decl.name.as_str());
    let mismatch = physical
        .filter(|physical| !caller.by_ref_return && result_has_no_conversion(caller, physical))
        .map(|physical| format!(
            "{owner}::{source_name}(): Return value must be of type {}, {} returned",
            crate::types::diagnostic_names::php_type_name(&caller.return_type),
            crate::types::diagnostic_names::php_type_name(&physical.return_type),
        ));
    let mismatch = mismatch.as_deref();
    let mut body = adapter_return_body(caller, call.clone(), mismatch, span);
    // The caller already filled its own defaults. When it also says how many arguments were
    // really passed, forward only those, so the callee applies its defaults and counts right.
    let actual_count = if crate::func_args::sig_collects_optional_arg_count(caller) {
        Some(Expr::new(ExprKind::ArrayAccess {
            array: Box::new(Expr::new(ExprKind::Variable(crate::func_args::HIDDEN_ARGS_PARAM.into()), span)),
            index: Box::new(Expr::new(ExprKind::IntLiteral(0), span)),
        }, span))
    } else if crate::func_args::sig_has_hidden_argc_param(caller)
        && caller.params.iter().zip(&caller.defaults).any(|((name, _), default)| {
            default.is_some() && name != crate::func_args::HIDDEN_ARGC_PARAM
        })
    {
        Some(Expr::new(ExprKind::Variable(crate::func_args::HIDDEN_ARGC_PARAM.into()), span))
    } else { None };
    if let Some(count) = actual_count {
        let (ExprKind::MethodCall { args, .. } | ExprKind::StaticMethodCall { args, .. }) = &call.kind else { unreachable!() };
        // Every counting signature ends in a variadic, which `args` forwards as its last spread.
        let regular = args.len() - 1;
        let counts_source_variadic = !crate::func_args::sig_collects_surplus_args(caller);
        let override_defaults = physical
            .filter(|sig| crate::types::call_args::regular_param_count(sig) == regular)
            .map(|sig| (0..regular).map(|index| sig.defaults.get(index).cloned().flatten()).collect::<Vec<_>>());
        // A caller cannot supply fewer than its required parameters.
        let required = caller.defaults.iter().take(regular).rposition(Option::is_none).map_or(0, |last| last + 1);
        let mut branches = Vec::new();
        for supplied in required..=regular {
            let equals = |left: Expr, right: usize| Expr::new(ExprKind::BinaryOp {
                left: Box::new(left), op: crate::parser::ast::BinOp::Eq,
                right: Box::new(Expr::new(ExprKind::IntLiteral(right as i64), span)),
            }, span);
            let mut condition = equals(count.clone(), supplied);
            let mut supplied_call = call.clone();
            let (ExprKind::MethodCall { args: forwarded, .. } | ExprKind::StaticMethodCall { args: forwarded, .. }) =
                &mut supplied_call.kind else { unreachable!() };
            *forwarded = args[..supplied].to_vec();
            // The count covers positions only: a source variadic may still hold unknown named
            // arguments (`f(7, extra: 9)`). Forward the collector whole when both methods share
            // it. One that has to be unpacked would bind the names to the shortened positions,
            // so the call beside names spells out the override's own defaults instead.
            if forwards_collector {
                forwarded.extend(args.last().cloned());
            } else if let Some(variadic) = caller.variadic.as_ref()
                .filter(|_| counts_source_variadic)
            {
                // Truthiness, not `count()`: a collector known to hold names is typed `iterable`.
                let named = Expr::new(ExprKind::Variable(variadic.clone()), span);
                condition = Expr::new(ExprKind::BinaryOp {
                    left: Box::new(condition), op: crate::parser::ast::BinOp::And,
                    right: Box::new(Expr::new(ExprKind::Not(Box::new(named)), span)),
                }, span);
            }
            branches.push((condition, adapter_return_body(caller, supplied_call, mismatch, span)));
            if forwards_collector || !counts_source_variadic { continue; }
            // The branch above took an empty collector, so this one holds names.
            let Some(defaults) = &override_defaults else { continue; };
            let Some(omitted) = defaults[supplied..].iter().cloned().collect::<Option<Vec<_>>>() else { continue; };
            if omitted.is_empty() { continue; }
            let mut named_call = call.clone();
            let (ExprKind::MethodCall { args: forwarded, .. } | ExprKind::StaticMethodCall { args: forwarded, .. }) =
                &mut named_call.kind else { unreachable!() };
            forwarded.splice(supplied..regular, omitted);
            branches.push((equals(count.clone(), supplied), adapter_return_body(caller, named_call, mismatch, span)));
        }
        let (condition, then_body) = branches.remove(0);
        body = vec![Stmt::new(StmtKind::If {
            condition, then_body, elseif_clauses: branches, else_body: Some(body),
        }, span)];
    }
    // Unpacking the collector would count its names, so the forwarded call reads the caller's count.
    if !forwards_collector && crate::func_args::sig_has_hidden_argc_param(caller) {
        body.insert(0, Stmt::new(StmtKind::Assign {
            name: crate::func_args::FORWARDED_ARGC_LOCAL.to_string(),
            value: Expr::new(ExprKind::Variable(crate::func_args::HIDDEN_ARGC_PARAM.into()), span),
        }, span));
    }
    let return_type = signature.return_type.clone();
    let mut function = Function::new(name.to_string(), return_ir_type(&return_type), return_type.clone());
    function.params = function_params(&signature);
    function.signature = Some(signature.clone());
    function.flags.is_internal = true;
    // Not a PHP frame: backtraces go from the override straight to its caller.
    function.flags.is_synthetic = true;
    function.flags.by_ref_return = signature.by_ref_return;
    let closures = lower_body_into_function(
        &mut function, None, &mut module.data, &body,
        env_from_signature(&signature, module.web), TypeEnv::new(),
        &Default::default(), &Default::default(), &module.extern_globals,
        &module.callable_param_sigs, &Default::default(), &Default::default(),
        &module.class_infos, &module.enum_infos, &module.interface_infos,
        &module.declared_trait_names, &module.declared_trait_methods,
        &module.declared_trait_properties, &module.packed_class_infos,
        &module.extern_class_infos,
        &Default::default(), // throw access sites
        &Default::default(), // builtin call types
        &Default::default(), // source generator closure spans
        &Default::default(), // synthesized bodies record no scalar guard argument sites
        &Default::default(), // array_push property plans
        &Default::default(), // checked member receiver types
        &Default::default(), // checked declared-array append elements
        &Default::default(), // checked element value views
        &Default::default(), // checked integer read sites
        &Default::default(), // boxed reference promotions
        &Default::default(), // first-class builtin call types
        &Default::default(), // synthesized calls have no written generic arguments
        &Default::default(), // loop storage types
        &Default::default(), // string increment/decrement locals
        &Default::default(), // typed scalar local stores
        &Default::default(), // killed binding sites
        &Default::default(), // detached reference sites
        &Default::default(), // retyped binding sites
        &Default::default(), // mixed storage store sites
        &Default::default(), // sparse key write sites
        &Default::default(), // key-sort promotion sites
        &Default::default(), // promotable arrays
        name.to_string(), &module.global_constants,
        Some(owner.to_string()), return_type, signature.declared_return,
        &signature.params, None, false, Default::default(), Default::default(), None,
        module.source_path.clone(), None, module.web,
    );
    debug_assert!(closures.is_empty(), "interface defaults must not create closures");
    function
}

/// Returns whether `physical` can receive `caller`'s source variadic collector whole: the same
/// position, by-value elements that keep their storage or become boxed, and a hidden actual count
/// on both sides or neither. Boxing goes through `Op::ArrayToMixed`, which also takes a collector
/// that named arguments turned into a hash.
fn shares_source_collector(caller: &FunctionSig, physical: &FunctionSig) -> bool {
    use crate::func_args::{sig_collects_surplus_args, sig_has_hidden_argc_param};
    let (Some(from), Some(to)) = (
        crate::types::signatures::variadic_param_index(caller), crate::types::signatures::variadic_param_index(physical),
    ) else { return false; };
    let boxes_elements = matches!(
        (caller.params[from].1.codegen_repr(), physical.params[to].1.codegen_repr()),
        (PhpType::Array(_), PhpType::Array(element)) if element.codegen_repr() == PhpType::Mixed
    );
    from == to
        && !sig_collects_surplus_args(caller)
        && !sig_collects_surplus_args(physical)
        && sig_has_hidden_argc_param(caller) == sig_has_hidden_argc_param(physical)
        && !caller.ref_params.get(from).copied().unwrap_or(false)
        && !physical.ref_params.get(to).copied().unwrap_or(false)
        && (boxes_elements || caller.params[from].1.reference_payload_compatible(&physical.params[to].1))
}

/// Returns the signature of the method an adapter forwards to.
fn override_sig<'a>(
    module: &'a Module, owner: &str, method: &str, is_static: bool,
) -> Option<&'a FunctionSig> {
    let class = module.class_infos.get(owner)?;
    if is_static { &class.static_methods } else { &class.methods }.get(method)
}

/// Returns true when the override's result has no representation in the caller's return type:
/// one is a container and the other a plain scalar.
///
/// Ordinary override checks reject such a pair, so only a tentative builtin return type
/// replaced under `#[ReturnTypeWillChange]` reaches it.
fn result_has_no_conversion(caller: &FunctionSig, physical: &FunctionSig) -> bool {
    let is_array = |ty: &PhpType| matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. });
    let is_scalar = |ty: &PhpType| {
        matches!(ty, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str | PhpType::Void)
    };
    let expected = caller.return_type.codegen_repr();
    let returned = physical.return_type.codegen_repr();
    (is_array(&expected) && is_scalar(&returned))
        || (is_scalar(&expected) && expected != PhpType::Void && is_array(&returned))
}

/// Returns one concrete call through the adapter's existing value or managed-reference contract.
fn adapter_return_body(
    caller: &FunctionSig, call: Expr, mismatch: Option<&str>, span: Span,
) -> Vec<Stmt> {
    if let Some(message) = mismatch {
        let error = Expr::new(ExprKind::NewObject {
            class_name: crate::names::Name::unqualified("TypeError"),
            args: vec![Expr::string_lit(message.to_string())],
        }, span);
        vec![Stmt::new(StmtKind::ExprStmt(call), span), Stmt::new(StmtKind::Throw(error), span)]
    } else if matches!(caller.return_type, PhpType::Void | PhpType::Never) {
        vec![Stmt::new(StmtKind::ExprStmt(call), span), Stmt::new(StmtKind::Return(None), span)]
    } else if caller.by_ref_return {
        let result = crate::names::generated_local_name("__elephc_interface_result");
        vec![
            Stmt::new(StmtKind::RefAssign { target: result.clone(), source: call }, span),
            Stmt::new(StmtKind::Return(Some(Expr::new(ExprKind::Variable(result), span))), span),
        ]
    } else { vec![Stmt::new(StmtKind::Return(Some(call)), span)] }
}
