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
    let mut body = adapter_return_body(caller, call.clone(), span);
    if crate::func_args::sig_collects_optional_arg_count(caller) {
        let count = Expr::new(ExprKind::ArrayAccess {
            array: Box::new(Expr::new(ExprKind::Variable(crate::func_args::HIDDEN_ARGS_PARAM.into()), span)),
            index: Box::new(Expr::new(ExprKind::IntLiteral(0), span)),
        }, span);
        let (ExprKind::MethodCall { args, .. } | ExprKind::StaticMethodCall { args, .. }) = &call.kind else { unreachable!() };
        let regular = crate::types::call_args::regular_param_count(caller);
        let mut branches = Vec::new();
        for supplied in 0..=regular {
            let condition = Expr::new(ExprKind::BinaryOp {
                left: Box::new(count.clone()), op: crate::parser::ast::BinOp::Eq,
                right: Box::new(Expr::new(ExprKind::IntLiteral(supplied as i64), span)),
            }, span);
            let mut supplied_call = call.clone();
            let (ExprKind::MethodCall { args: forwarded, .. } | ExprKind::StaticMethodCall { args: forwarded, .. }) =
                &mut supplied_call.kind else { unreachable!() };
            *forwarded = args[..supplied].to_vec();
            branches.push((condition, adapter_return_body(caller, supplied_call, span)));
        }
        let (condition, then_body) = branches.remove(0);
        body = vec![Stmt::new(StmtKind::If {
            condition, then_body, elseif_clauses: branches, else_body: Some(body),
        }, span)];
    } else if let Some(branches) =
        omitted_argument_branches(caller, override_sig(module, owner, method, is_static), &call, span)
    {
        body.splice(0..0, branches);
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

/// Returns the signature of the method an adapter forwards to.
fn override_sig<'a>(
    module: &'a Module, owner: &str, method: &str, is_static: bool,
) -> Option<&'a FunctionSig> {
    let class = module.class_infos.get(owner)?;
    if is_static { &class.static_methods } else { &class.methods }.get(method)
}

/// Returns early calls that leave out the optional arguments a source variadic's caller omitted.
///
/// Such a caller passes its argument count next to default-filled parameters. Forwarding only the
/// supplied ones keeps `func_num_args()` and lets the override apply its own defaults. A tail that
/// is not empty then holds names only: the call spells out the defaults of `target`, the override,
/// before it, and `FORWARDED_ARGC_LOCAL` keeps the names out of the forwarded count.
fn omitted_argument_branches(
    caller: &FunctionSig, target: Option<&FunctionSig>, call: &Expr, span: Span,
) -> Option<Vec<Stmt>> {
    let variadic = caller.variadic.as_ref()?;
    let argc = crate::func_args::HIDDEN_ARGC_PARAM;
    if !caller.params.iter().any(|(name, _)| name == argc) { return None; }
    let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let visible: Vec<_> = caller.params.iter().enumerate()
        .filter(|(_, (name, _))| name != argc && name != variadic)
        .map(|(index, _)| caller.defaults.get(index).is_some_and(Option::is_some))
        .collect();
    let required = visible.iter().rposition(|optional| !optional).map_or(0, |last| last + 1);
    let branch = |supplied: usize, supplied_call: Expr| Stmt::new(StmtKind::If {
        condition: Expr::new(ExprKind::BinaryOp {
            left: Box::new(variable(argc)),
            op: crate::parser::ast::BinOp::Eq,
            right: Box::new(Expr::new(ExprKind::IntLiteral(supplied as i64), span)),
        }, span),
        then_body: adapter_return_body(caller, supplied_call, span),
        elseif_clauses: Vec::new(), else_body: None,
    }, span);
    let mut without_tail = Vec::new();
    let mut with_names = Vec::new();
    for supplied in required..visible.len() {
        let mut short = call.clone();
        let mut named = call.clone();
        let (ExprKind::MethodCall { args: short_args, .. } | ExprKind::StaticMethodCall { args: short_args, .. },
            ExprKind::MethodCall { args: named_args, .. } | ExprKind::StaticMethodCall { args: named_args, .. }) =
            (&mut short.kind, &mut named.kind) else { unreachable!() };
        short_args.truncate(supplied);
        without_tail.push(branch(supplied, short));
        let defaults: Option<Vec<Expr>> = target
            .filter(|sig| crate::types::call_args::regular_param_count(sig)
                == crate::types::call_args::regular_param_count(caller))
            .and_then(|sig| (supplied..visible.len())
                .map(|index| sig.defaults.get(index).cloned().flatten()).collect());
        if let Some(defaults) = defaults {
            named_args.splice(supplied..visible.len(), defaults);
            with_names.push(branch(supplied, named));
        }
    }
    Some(vec![
        Stmt::new(StmtKind::Assign {
            name: crate::func_args::FORWARDED_ARGC_LOCAL.to_string(), value: variable(argc),
        }, span),
        Stmt::new(StmtKind::If {
            condition: variable(variadic), then_body: with_names,
            elseif_clauses: Vec::new(), else_body: Some(without_tail),
        }, span),
    ])
}

/// Returns one concrete call through the adapter's existing value or managed-reference contract.
fn adapter_return_body(caller: &FunctionSig, call: Expr, span: Span) -> Vec<Stmt> {
    if matches!(caller.return_type, PhpType::Void | PhpType::Never) {
        vec![Stmt::new(StmtKind::ExprStmt(call), span), Stmt::new(StmtKind::Return(None), span)]
    } else if caller.by_ref_return {
        let result = crate::names::generated_local_name("__elephc_interface_result");
        vec![
            Stmt::new(StmtKind::RefAssign { target: result.clone(), source: call }, span),
            Stmt::new(StmtKind::Return(Some(Expr::new(ExprKind::Variable(result), span))), span),
        ]
    } else { vec![Stmt::new(StmtKind::Return(Some(call)), span)] }
}
