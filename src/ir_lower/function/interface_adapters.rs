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
//! - A static adapter receives the called-class id in place of `$this` and forwards it.
//! - A by-reference argument whose cell the implementation reads in another representation is
//!   copied into a cell of the implementation's type and copied back when the call ends, also
//!   when it throws. A value the caller's storage cannot hold raises a `TypeError`.
//! - Arguments that arrive in one cell (`$o->m($x, $x)`) share one converted cell too.
//! - An array is rebuilt in the caller's element layout before it is stored; one whose
//!   entries carry their own type tags is handed over, so references in them survive.

use super::*;
use crate::ir::CmpPredicate;
use crate::ir_lower::context::LoweredValue;
use crate::ir_lower::expr::lower_expr;
use crate::codegen_support::source_method_adapters::{plan_method_abi, MethodAbiPlan, MethodKind};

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
        let function =
            lower_interface_adapter(module, &name, &owner, &method, &caller, MethodKind::Instance);
        module.add_function(function);
    }
}

/// Lowers one interface-to-concrete call with the interface's explicit parameters.
///
/// `crate::ir_lower::function::narrowed_vtable_adapters` reuses it with a retired class-vtable
/// slot's signature in place of the interface's. `kind` selects the implicit first argument:
/// the receiver object, or the late-static called-class id a static method takes.
pub(super) fn lower_interface_adapter(
    module: &mut Module, name: &str, owner: &str, method: &str, caller: &FunctionSig,
    kind: MethodKind,
) -> Function {
    let span = Span::dummy();
    let receiver_name = crate::names::generated_local_name("__elephc_interface_receiver");
    let mut signature = caller.clone();
    let implicit = match kind {
        MethodKind::Instance => (receiver_name.clone(), PhpType::Object(owner.to_string())),
        MethodKind::Static => (crate::names::CALLED_CLASS_ID_LOCAL.to_string(), PhpType::Int),
    };
    let ref_copies = ref_argument_copies(module, owner, method, caller, kind);
    signature.params.insert(0, implicit);
    signature.param_type_exprs.insert(0, None);
    signature.param_attributes.insert(0, Vec::new());
    signature.defaults.insert(0, None);
    signature.ref_params.insert(0, false);
    signature.declared_params.insert(0, true);
    // PHP drops surplus arguments that the implementation neither declares nor collects.
    let accepts_surplus = implementation_signature(module, owner, method, kind)
        .is_none_or(|physical| physical.variadic.is_some());
    let args: Vec<Expr> = caller.params.iter()
            .filter(|(name, _)| name != crate::func_args::HIDDEN_ARGC_PARAM)
            .filter(|(name, _)| accepts_surplus || caller.variadic.as_deref() != Some(name.as_str()))
            .map(|(name, _)| {
                let passed = ref_copies.iter().find(|copy| copy.param == *name)
                    .map_or(name, |copy| &copy.local);
                let value = Expr::new(ExprKind::Variable(passed.clone()), span);
                if caller.variadic.as_deref() != Some(name.as_str()) { return value; }
                let value = if crate::func_args::sig_collects_optional_arg_count(caller) {
                    Expr::new(ExprKind::FunctionCall {
                        name: crate::names::Name::unqualified("array_slice"),
                        args: vec![value, Expr::new(ExprKind::IntLiteral(1), span)],
                    }, span)
                } else { value };
                Expr::new(ExprKind::Spread(Box::new(value)), span)
            }).collect();
    let call_with = |args: Vec<Expr>| Expr::new(match kind {
        MethodKind::Instance => ExprKind::MethodCall {
            object: Box::new(Expr::new(ExprKind::Variable(receiver_name.clone()), span)),
            method: method.to_string(),
            args,
        },
        // `self::` in an internal static function forwards its called class to the lexical
        // class's own method; see `lower_static_method_call()`.
        MethodKind::Static => ExprKind::StaticMethodCall {
            receiver: crate::parser::ast::StaticReceiver::Self_,
            method: method.to_string(),
            args,
        },
    }, span);
    let forward = |args: Vec<Expr>| {
        let call = call_with(args);
        if caller.by_ref_return && !ref_copies.is_empty() {
            return return_uncopied_reference(&ref_copies, call, owner, method, span);
        }
        adapter_return_body(caller, call, span)
    };
    let mut body = forward(args.clone());
    if crate::func_args::sig_collects_optional_arg_count(caller) {
        let count = Expr::new(ExprKind::ArrayAccess {
            array: Box::new(Expr::new(ExprKind::Variable(crate::func_args::HIDDEN_ARGS_PARAM.into()), span)),
            index: Box::new(Expr::new(ExprKind::IntLiteral(0), span)),
        }, span);
        let regular = crate::types::call_args::regular_param_count(caller);
        // A caller always supplies the required arguments, so only longer counts can occur.
        let required = caller.defaults.iter().take(regular)
            .rposition(|default| default.is_none()).map_or(0, |last| last + 1);
        let mut branches = Vec::new();
        for supplied in required..=regular {
            let condition = Expr::new(ExprKind::BinaryOp {
                left: Box::new(count.clone()), op: crate::parser::ast::BinOp::Eq,
                right: Box::new(Expr::new(ExprKind::IntLiteral(supplied as i64), span)),
            }, span);
            branches.push((condition, forward(args[..supplied].to_vec())));
        }
        let (condition, then_body) = branches.remove(0);
        body = vec![Stmt::new(StmtKind::If {
            condition, then_body, elseif_clauses: branches, else_body: Some(body),
        }, span)];
    }
    if !ref_copies.is_empty() {
        body = copy_ref_arguments(&ref_copies, body, owner, method, span);
    }
    let return_type = signature.return_type.clone();
    let mut function = Function::new(name.to_string(), return_ir_type(&return_type), return_type.clone());
    function.params = function_params(&signature);
    function.signature = Some(signature.clone());
    function.flags.is_internal = true;
    function.flags.is_static = kind == MethodKind::Static;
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

/// Returns the signature of the method that `owner`'s adapter forwards to.
fn implementation_signature<'a>(
    module: &'a Module, owner: &str, method: &str, kind: MethodKind,
) -> Option<&'a FunctionSig> {
    let info = module.class_infos.get(owner)?;
    match kind {
        MethodKind::Instance => info.methods.get(method),
        MethodKind::Static => info.static_methods.get(method),
    }
}

/// One by-reference parameter forwarded through a local cell in the implementation's type.
struct RefArgumentCopy {
    /// The adapter parameter bound to the caller's cell.
    param: String,
    /// The storage type of the caller's cell.
    param_type: PhpType,
    /// The generated local passed to the implementation.
    local: String,
    /// The declared type giving the local the storage the implementation reads and writes, unless
    /// `raw` names that storage.
    local_type: TypeExpr,
    /// The unboxed container storage the implementation reads. Assignment does not convert to it,
    /// so the value is boxed and rebuilt on its way in and out.
    raw: Option<PhpType>,
}

/// Finds the by-reference parameters whose cell `owner`'s implementation reads differently.
///
/// A by-reference variadic is excluded: its array already holds one shared cell per argument.
fn ref_argument_copies(
    module: &Module, owner: &str, method: &str, caller: &FunctionSig, kind: MethodKind,
) -> Vec<RefArgumentCopy> {
    let Some(physical) = implementation_signature(module, owner, method, kind) else {
        return Vec::new();
    };
    let visible = |sig: &FunctionSig| sig.params.iter().enumerate()
        .filter(|(_, (name, _))| name != crate::func_args::HIDDEN_ARGS_PARAM
            && name != crate::func_args::HIDDEN_ARGC_PARAM
            && sig.variadic.as_deref() != Some(name.as_str()))
        .map(|(index, (name, ty))| {
            (name.clone(), ty.clone(), sig.ref_params.get(index).copied().unwrap_or(false))
        }).collect::<Vec<_>>();
    // An override may only widen, so its cell is a nullable integer, a wider container or boxed.
    let cell_type = |ty: &PhpType| match ty.codegen_repr() {
        PhpType::TaggedScalar => TypeExpr::Nullable(Box::new(TypeExpr::Int)),
        _ => TypeExpr::Named(crate::names::Name::unqualified("mixed")),
    };
    visible(caller).into_iter().zip(visible(physical)).enumerate()
        .filter(|(_, ((_, caller_type, caller_ref), (_, physical_type, physical_ref)))| {
            *caller_ref && *physical_ref && !caller_type.reference_payload_compatible(physical_type)
        })
        .map(|(index, ((param, param_type, _), (_, physical_type, _)))| RefArgumentCopy {
            param,
            param_type,
            local: crate::names::generated_local_name(&format!("__elephc_adapted_ref_{index}")),
            local_type: cell_type(&physical_type),
            raw: Some(physical_type.codegen_repr()).filter(|repr| matches!(repr,
                PhpType::Iterable | PhpType::Array(_) | PhpType::AssocArray { .. })),
        }).collect()
}

/// Wraps an adapter body so each copied reference enters and leaves through its local cell.
fn copy_ref_arguments(
    copies: &[RefArgumentCopy], body: Vec<Stmt>, owner: &str, method: &str, span: Span,
) -> Vec<Stmt> {
    let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let type_error = || crate::names::Name::unqualified("TypeError");
    let reject = |copy: &RefArgumentCopy| {
        let message = format!(
            "{owner}::{method}(): value assigned to by-reference parameter ${} does not fit the caller's {} variable",
            copy.param, copy.param_type,
        );
        Stmt::new(StmtKind::Throw(Expr::new(ExprKind::NewObject {
            class_name: type_error(),
            args: vec![Expr::new(ExprKind::StringLiteral(message.into()), span)],
        }, span)), span)
    };
    let boxed = |name: &str, value: &str| Stmt::new(StmtKind::TypedAssign {
        type_expr: TypeExpr::Named(crate::names::Name::unqualified("mixed")),
        name: name.to_string(), value: variable(value),
    }, span);
    let mut wrapped = Vec::new();
    for copy in copies {
        if let Some(raw) = &copy.raw {
            let entering = format!("{}_in", copy.local);
            wrapped.push(boxed(&entering, &copy.param));
            wrapped.extend(rebuild_value(raw, &entering, &copy.local, &reject(copy), span));
        } else {
            wrapped.push(Stmt::new(StmtKind::TypedAssign {
                type_expr: copy.local_type.clone(),
                name: copy.local.clone(),
                value: variable(&copy.param),
            }, span));
        }
    }
    // Two arguments bound to one caller cell must stay one variable for the implementation.
    for (index, copy) in copies.iter().enumerate() {
        let mut branches = copies[..index].iter()
            .filter(|earlier| earlier.param_type == copy.param_type && earlier.local_type == copy.local_type
                && earlier.raw == copy.raw)
            .map(|earlier| (
                call_expr(SAME_REF_CELL, vec![variable(&earlier.param), variable(&copy.param)], span),
                vec![Stmt::new(StmtKind::RefAssign {
                    target: copy.local.clone(), source: variable(&earlier.local),
                }, span)],
            )).collect::<Vec<_>>();
        if branches.is_empty() { continue; }
        let (condition, then_body) = branches.remove(0);
        wrapped.push(Stmt::new(StmtKind::If {
            condition, then_body, elseif_clauses: branches, else_body: None,
        }, span));
    }
    // An argument that does not fit must not stop the others, so with several of them each error
    // is held until all have been written back. The first one is then thrown.
    let failure = crate::names::generated_local_name("__elephc_write_back_failure");
    let caught = crate::names::generated_local_name("__elephc_write_back_error");
    let failure_is = |op| Expr::new(ExprKind::BinaryOp {
        left: Box::new(variable(&failure)), op, right: Box::new(Expr::new(ExprKind::Null, span)),
    }, span);
    let mut write_backs = Vec::new();
    for copy in copies {
        let mut write_back = Vec::new();
        let reject = reject(copy);
        let source = if copy.raw.is_some() {
            let leaving = format!("{}_out", copy.local);
            write_back.push(boxed(&leaving, &copy.local));
            leaving
        } else { copy.local.clone() };
        let mut stored = source.clone();
        let storage = copy.param_type.codegen_repr();
        if storage == PhpType::Mixed {
            if let Some(accepts) = stored_type_test(&copy.param_type, &variable(&source), span) {
                write_back.push(reject_unless(accepts, &reject, span));
            }
        } else {
            stored = format!("{}_stored", copy.local);
            write_back.extend(rebuild_value(&storage, &source, &stored, &reject, span));
        }
        if matches!(storage, PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable) {
            // The value handed back may be the one the caller's cell still holds. Storing a
            // pointer over itself keeps the extra owner, so empty the cell before publishing.
            write_back.push(Stmt::new(StmtKind::Assign {
                name: copy.param.clone(), value: Expr::new(ExprKind::ArrayLiteral(Vec::new()), span),
            }, span));
        }
        let publish = Stmt::new(StmtKind::Assign {
            name: copy.param.clone(), value: variable(&stored),
        }, span);
        // A closure cell has no empty value to pass through, so an unchanged one is not stored.
        write_back.push(if storage == PhpType::Callable {
            Stmt::new(StmtKind::If {
                condition: Expr::new(ExprKind::BinaryOp {
                    left: Box::new(variable(&stored)), op: crate::parser::ast::BinOp::StrictNotEq,
                    right: Box::new(variable(&copy.param)),
                }, span),
                then_body: vec![publish], elseif_clauses: Vec::new(), else_body: None,
            }, span)
        } else { publish });
        write_backs.push(write_back);
    }
    let write_back = if write_backs.len() == 1 { write_backs.remove(0) } else {
        let mut all = vec![Stmt::new(StmtKind::TypedAssign {
            type_expr: TypeExpr::Nullable(Box::new(TypeExpr::Named(type_error()))),
            name: failure.clone(), value: Expr::new(ExprKind::Null, span),
        }, span)];
        all.extend(write_backs.into_iter().map(|write_back| Stmt::new(StmtKind::Try {
            try_body: write_back,
            catches: vec![crate::parser::ast::CatchClause {
                exception_types: vec![type_error()],
                exception_type_args: Vec::new(),
                variable: Some(caught.clone()),
                body: vec![Stmt::new(StmtKind::If {
                    condition: failure_is(crate::parser::ast::BinOp::StrictEq),
                    then_body: vec![Stmt::new(StmtKind::Assign {
                        name: failure.clone(), value: variable(&caught),
                    }, span)],
                    elseif_clauses: Vec::new(), else_body: None,
                }, span)],
            }],
            finally_body: None,
        }, span)));
        all.push(Stmt::new(StmtKind::If {
            condition: failure_is(crate::parser::ast::BinOp::StrictNotEq),
            then_body: vec![Stmt::new(StmtKind::Throw(variable(&failure)), span)],
            elseif_clauses: Vec::new(), else_body: None,
        }, span));
        all
    };
    wrapped.push(Stmt::new(StmtKind::Try {
        try_body: body, catches: Vec::new(), finally_body: Some(write_back),
    }, span));
    wrapped
}

/// Forwards a by-reference result, refusing one that aliases a converted argument cell.
///
/// The caller's own cell stores another representation, so no reference can join the two. Handing
/// out the converted cell would silently detach the caller's variable from later writes. Without
/// an override the same return is refused at compile time (`lower_reference_return`); here the
/// returned cell is only known once the call has run.
fn return_uncopied_reference(
    copies: &[RefArgumentCopy], call: Expr, owner: &str, method: &str, span: Span,
) -> Vec<Stmt> {
    let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let result = crate::names::generated_local_name("__elephc_adapted_ref_result");
    let mut body = vec![Stmt::new(StmtKind::RefAssign { target: result.clone(), source: call }, span)];
    for copy in copies {
        let message = format!(
            "{owner}::{method}(): cannot return by-reference parameter ${} by reference to a caller whose variable is {}",
            copy.param, copy.param_type,
        );
        body.push(Stmt::new(StmtKind::If {
            condition: call_expr(SAME_REF_CELL, vec![variable(&result), variable(&copy.local)], span),
            then_body: vec![Stmt::new(StmtKind::Throw(Expr::new(ExprKind::NewObject {
                class_name: crate::names::Name::unqualified("Error"),
                args: vec![Expr::new(ExprKind::StringLiteral(message.into()), span)],
            }, span)), span)],
            elseif_clauses: Vec::new(), else_body: None,
        }, span));
    }
    body.push(Stmt::new(StmtKind::Return(Some(variable(&result))), span));
    body
}

/// Builds a call to the global function `name`.
fn call_expr(name: &str, args: Vec<Expr>, span: Span) -> Expr {
    Expr::new(ExprKind::FunctionCall { name: crate::names::Name::unqualified(name), args }, span)
}

/// Runs `reject` when `accepts` is false.
fn reject_unless(accepts: Expr, reject: &Stmt, span: Span) -> Stmt {
    Stmt::new(StmtKind::If {
        condition: Expr::new(ExprKind::Not(Box::new(accepts)), span),
        then_body: vec![reject.clone()], elseif_clauses: Vec::new(), else_body: None,
    }, span)
}

/// Copies the boxed local `source` into the new local `target` with the storage of `ty`, running
/// `reject` for a value `ty` does not hold.
///
/// A packed array of raw elements, or one of nested arrays or objects, is rebuilt element by
/// element: the boxed array may use another slot layout, or be a hash where the caller reads a
/// packed list. Arrays whose entries describe themselves are checked and handed over instead.
fn rebuild_value(ty: &PhpType, source: &str, target: &str, reject: &Stmt, span: Span) -> Vec<Stmt> {
    let variable = |name: &str| Expr::new(ExprKind::Variable(name.to_string()), span);
    let type_expr = match ty {
        PhpType::TaggedScalar => Some(TypeExpr::Nullable(Box::new(TypeExpr::Int))),
        _ => crate::generics::type_expr_for_php_type(ty),
    };
    let Some(type_expr) = type_expr else { return vec![reject.clone()]; };
    let declare = |value: Expr| Stmt::new(StmtKind::TypedAssign {
        type_expr: type_expr.clone(), name: target.to_string(), value,
    }, span);
    let (key_type, element) = match ty {
        PhpType::Array(element) => (None, element),
        PhpType::AssocArray { key, value } => (Some(key), value),
        _ => {
            let mut body = stored_type_test(ty, &variable(source), span)
                .map(|accepts| reject_unless(accepts, reject, span))
                .into_iter().collect::<Vec<_>>();
            if *ty == PhpType::TaggedScalar {
                // Declaring the pair from the box directly would strand the box.
                body.push(declare(Expr::new(ExprKind::Null, span)));
                body.push(Stmt::new(StmtKind::If {
                    condition: call_expr("is_int", vec![variable(source)], span),
                    then_body: vec![Stmt::new(StmtKind::Assign {
                        name: target.to_string(),
                        value: Expr::new(ExprKind::Cast {
                            target: crate::parser::ast::CastType::Int, expr: Box::new(variable(source)),
                        }, span),
                    }, span)],
                    elseif_clauses: Vec::new(), else_body: None,
                }, span));
                return body;
            }
            body.push(match ty {
                // These cells hold a raw pointer that ordinary assignment does not unbox.
                PhpType::Iterable | PhpType::Callable => Stmt::new(StmtKind::Assign {
                    name: target.to_string(),
                    value: call_expr(unbox_function(ty), vec![variable(source)], span),
                }, span),
                _ => declare(variable(source)),
            });
            return body;
        }
    };
    let (key, value, item) =
        (format!("{target}_key"), format!("{target}_value"), format!("{target}_item"));
    let mut body = vec![reject_unless(call_expr("is_array", vec![variable(source)], span), reject, span)];
    if key_type.is_none() {
        body.push(reject_unless(call_expr("array_is_list", vec![variable(source)], span), reject, span));
    }
    body.push(declare(Expr::new(ExprKind::ArrayLiteral(Vec::new()), span)));
    // Boxed elements need no conversion, and hash entries carry their own type tags. Handing over
    // such an array itself, once checked, keeps references stored in its entries, and the packed
    // or hash storage the caller's variable already uses.
    let boxed = element.codegen_repr() == PhpType::Mixed;
    let tagged = matches!(element.codegen_repr(),
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str);
    if boxed || (key_type.is_some() && tagged) {
        let checks = key_type.and_then(|key_type| stored_type_test(key_type, &variable(&key), span))
            .into_iter()
            .chain(stored_type_test(element, &variable(&value), span))
            .map(|accepts| reject_unless(accepts, reject, span))
            .collect::<Vec<_>>();
        if !checks.is_empty() {
            body.push(Stmt::new(StmtKind::Foreach {
                array: variable(source),
                key_var: key_type.is_some().then_some(key),
                value_var: value,
                value_by_ref: false,
                body: checks,
            }, span));
        }
        body.push(Stmt::new(StmtKind::Assign {
            name: target.to_string(),
            value: call_expr(UNBOX_ARRAY, vec![variable(source), variable(target)], span),
        }, span));
        return body;
    }
    if key_type.is_some() {
        // Converting the entries of a copy, instead of filling an empty hash, keeps the next
        // automatic key, which can lie beyond the keys still present.
        body.push(Stmt::new(StmtKind::Assign {
            name: target.to_string(),
            value: call_expr(UNBOX_ARRAY, vec![variable(source), variable(target)], span),
        }, span));
    }
    let mut each = rebuild_value(element, &value, &item, reject, span);
    let store = match key_type {
        None => Stmt::new(StmtKind::ArrayPush { array: target.to_string(), value: variable(&item) }, span),
        Some(key_type) => {
            let typed_key = format!("{target}_typed_key");
            each.extend(rebuild_value(key_type, &key, &typed_key, reject, span));
            Stmt::new(StmtKind::ArrayAssign {
                array: target.to_string(), index: variable(&typed_key), value: variable(&item),
            }, span)
        }
    };
    each.push(store);
    body.push(Stmt::new(StmtKind::Foreach {
        array: variable(source),
        key_var: key_type.is_some().then(|| key.clone()),
        value_var: value,
        value_by_ref: false,
        body: each,
    }, span));
    body
}

/// Internal function testing that two by-reference parameters are bound to one cell.
const SAME_REF_CELL: &str = "__elephc_same_ref_cell";

/// Internal function extracting the array in a boxed first argument, typed as the second local.
const UNBOX_ARRAY: &str = "__elephc_unbox_array_as";

/// Internal function extracting the raw array or `Traversable` pointer of a boxed iterable.
const UNBOX_ITERABLE: &str = "__elephc_unbox_iterable";

/// Internal function extracting the callable descriptor of a boxed closure.
const UNBOX_CLOSURE: &str = "__elephc_unbox_closure";

/// Names the internal function extracting the raw payload stored by an `iterable` or closure cell.
fn unbox_function(ty: &PhpType) -> &'static str {
    if *ty == PhpType::Iterable { UNBOX_ITERABLE } else { UNBOX_CLOSURE }
}

/// Lowers the internal functions that only compiler-built adapters call.
pub(crate) fn lower_adapter_intrinsic(
    ctx: &mut LoweringContext<'_, '_>, name: &str, args: &[Expr], span: Span,
) -> Option<LoweredValue> {
    if !ctx.builder.function().flags.is_internal { return None; }
    match name {
        SAME_REF_CELL => lower_same_ref_cell(ctx, args, span),
        UNBOX_ARRAY => {
            let ExprKind::Variable(target) = &args[1].kind else { return None; };
            let ty = ctx.local_type(target);
            let value = lower_expr(ctx, &args[0]);
            let array = crate::ir_lower::expr::unbox_hash_param_storage(ctx, value, ty.clone(), Some(span));
            // A packed array says nothing about its slots statically here: `[1, 2]` stores raw
            // integers. Box them for a type whose readers and writers expect boxed elements.
            let boxed_slots = matches!(ty.codegen_repr(),
                PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed);
            if !boxed_slots { return Some(array); }
            Some(ctx.emit_value(
                crate::ir::Op::ArrayToMixed, vec![array.value], None, ty,
                crate::ir::Op::ArrayToMixed.default_effects(), Some(span),
            ))
        }
        UNBOX_ITERABLE => {
            let value = lower_expr(ctx, &args[0]);
            Some(crate::ir_lower::expr::unbox_iterable_param_storage(ctx, value, Some(span)))
        }
        UNBOX_CLOSURE => {
            let value = lower_expr(ctx, &args[0]);
            Some(crate::ir_lower::expr::unbox_callable_param_storage(ctx, value, Some(span)))
        }
        _ => None,
    }
}

/// Lowers [`SAME_REF_CELL`] as a comparison of the two parameters' cell addresses.
fn lower_same_ref_cell(
    ctx: &mut LoweringContext<'_, '_>, args: &[Expr], span: Span,
) -> Option<LoweredValue> {
    let cells = args.iter().map(|arg| {
        let ExprKind::Variable(parameter) = &arg.kind else { return None; };
        let slot = *ctx.local_slots.get(parameter)?;
        Some(ctx.emit_value(
            Op::LoadLocalRefCellPtr, Vec::new(), Some(Immediate::LocalSlot(slot)),
            PhpType::Int, Op::LoadLocalRefCellPtr.default_effects(), Some(span),
        ).value)
    }).collect::<Option<Vec<_>>>()?;
    Some(ctx.emit_value(
        Op::ICmp, cells, Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
        PhpType::Bool, Op::ICmp.default_effects(), Some(span),
    ))
}

/// Builds the runtime test that `value` is of the declared type `stored`, without conversion, or
/// `None` when that type holds any value.
fn stored_type_test(stored: &PhpType, value: &Expr, span: Span) -> Option<Expr> {
    let is = |function: &str| Some(call_expr(function, vec![value.clone()], span));
    let instance_of = |class: &str| Some(Expr::new(ExprKind::InstanceOf {
        value: Box::new(value.clone()),
        target: crate::parser::ast::InstanceOfTarget::Name(crate::names::Name::unqualified(class)),
    }, span));
    let either = |left: Expr, right: Expr| Expr::new(ExprKind::BinaryOp {
        left: Box::new(left), op: crate::parser::ast::BinOp::Or, right: Box::new(right),
    }, span);
    match stored {
        PhpType::Int => is("is_int"),
        PhpType::Float => is("is_float"),
        PhpType::Bool => is("is_bool"),
        PhpType::False => Some(Expr::new(ExprKind::BinaryOp {
            left: Box::new(value.clone()), op: crate::parser::ast::BinOp::StrictEq,
            right: Box::new(Expr::new(ExprKind::BoolLiteral(false), span)),
        }, span)),
        PhpType::Str => is("is_string"),
        PhpType::Void => is("is_null"),
        PhpType::Array(_) | PhpType::AssocArray { .. } => is("is_array"),
        PhpType::Iterable => is("is_iterable"),
        PhpType::Callable => instance_of("Closure"),
        PhpType::DeclaredCallable => is("is_callable"),
        PhpType::Object(class) if class.is_empty() => is("is_object"),
        PhpType::Object(class) => instance_of(class),
        PhpType::TaggedScalar => Some(either(is("is_int")?, is("is_null")?)),
        // One member that holds any value makes the whole union accept it.
        PhpType::Union(members) => members.iter()
            .map(|member| stored_type_test(member, value, span))
            .collect::<Option<Vec<_>>>()?
            .into_iter().reduce(either),
        _ => None,
    }
}
