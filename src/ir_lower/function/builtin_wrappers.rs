//! Purpose:
//! Builds builtin callable bodies that require the full semantic EIR lowering context.
//!
//! Called from:
//! - The codegen runtime-wrapper factory for boxed array descriptor entries.
//!
//! Key details:
//! - Reuses direct-call reference capture, COW publication and exceptional cleanup.
//! - Variadic adapters validate their supported arity before indexing the argument pack.
//! - No PHP source is reparsed.
//! - Source-sensitive wrappers branch on the caller's frame-owned profile, not creation scope.

use super::*;

/// Gives a registry argument strategy the same rooted EIR path as a direct builtin call.
pub(crate) fn lower_prepared_builtin_callable(
    module: &mut Module, label: &str, name: &str, signature: &FunctionSig, php_only: bool,
    reports_deprecation: bool,
) -> Function {
    let span = Span::dummy();
    let call = Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified(name),
        args: signature.params.iter().map(|(name, _)|
            Expr::new(ExprKind::Variable(name.clone()), span)).collect(),
    }, span);
    let mut internal_signature = signature.clone();
    internal_signature.params.push(("__elephc_invocation_scope".to_string(), PhpType::Int));
    internal_signature.defaults.push(None);
    internal_signature.ref_params.push(false);
    internal_signature.declared_params.push(true);
    internal_signature.param_type_exprs.push(Some(TypeExpr::Int));
    internal_signature.param_attributes.push(Vec::new());
    if module.semantic_profile.contains(elephc_semantics::StrictFeature::Comparisons) {
        if let Some(policy @ elephc_builtin_contract::ComparisonPolicy::ComparatorRequired { .. }) =
            crate::builtins::registry::lookup(name).and_then(|definition| definition.spec.comparison_policy())
        {
            // Rejection has no builtin call to lower, including unsupported variadic storage.
            let failure = Stmt::new(StmtKind::Throw(Expr::new(ExprKind::NewObject {
                class_name: Name::unqualified("TypeError"),
                args: vec![Expr::new(ExprKind::StringLiteral(policy.message(name)), span)],
            }, span)), span);
            return lower_builtin_callable_body(module, label, &internal_signature, php_only, reports_deprecation, vec![failure]);
        }
    }
    let mut strict_return = Stmt::new(StmtKind::Return(Some(call.clone())), span);
    strict_return.strict_types = true;
    let mut weak_return = Stmt::new(StmtKind::Return(Some(call)), span);
    weak_return.strict_types = false;
    let branch = Stmt::new(StmtKind::If {
        condition: Expr::new(ExprKind::BinaryOp {
            left: Box::new(Expr::new(ExprKind::Variable("__elephc_invocation_scope".to_string()), span)),
            op: BinOp::Lt,
            right: Box::new(Expr::new(ExprKind::IntLiteral(-1), span)),
        }, span),
        then_body: vec![strict_return], elseif_clauses: Vec::new(),
        else_body: Some(vec![weak_return]),
    }, span);
    lower_builtin_callable_body(module, label, &internal_signature, php_only, reports_deprecation, vec![branch])
}

/// Lowers a boxed usort wrapper through the same checked body boundary as a direct PHP call.
pub(crate) fn lower_boxed_usort_callable(
    module: &mut Module,
    label: &str,
    signature: &FunctionSig,
    php_only: bool,
) -> Function {
    let span = Span::dummy();
    let call = Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("usort"),
        args: signature.params.iter().map(|(name, _)| {
            Expr::new(ExprKind::Variable(name.clone()), span)
        }).collect(),
    }, span);
    lower_builtin_callable_body(
        module, label, signature, php_only, true,
        vec![Stmt::new(StmtKind::Return(Some(call)), span)],
    )
}

/// Expands the callable argument pack into the two operands supported by the merge backend.
pub(crate) fn lower_array_merge_callable(
    module: &mut Module,
    label: &str,
    signature: &FunctionSig,
    php_only: bool,
) -> Function {
    let span = Span::dummy();
    let arguments = Expr::new(ExprKind::Variable(
        signature.variadic.clone().expect("array_merge callable has a variadic pack"),
    ), span);
    let count = Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("count"), args: vec![arguments.clone()],
    }, span);
    let guard = Stmt::new(StmtKind::If {
        condition: Expr::new(ExprKind::BinaryOp {
            left: Box::new(count), op: BinOp::NotEq,
            right: Box::new(Expr::new(ExprKind::IntLiteral(2), span)),
        }, span),
        then_body: vec![Stmt::new(StmtKind::Throw(Expr::new(ExprKind::NewObject {
            class_name: Name::unqualified("ArgumentCountError"),
            args: vec![Expr::new(ExprKind::StringLiteral(
                "array_merge() takes exactly 2 arguments".to_string(),
            ), span)],
        }, span)), span)],
        elseif_clauses: Vec::new(),
        else_body: None,
    }, span);
    let merge = Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("array_merge"),
        args: (0..2).map(|index| Expr::new(ExprKind::ArrayAccess {
            array: Box::new(arguments.clone()),
            index: Box::new(Expr::new(ExprKind::IntLiteral(index), span)),
        }, span)).collect(),
    }, span);
    lower_builtin_callable_body(
        module, label, signature, php_only, true,
        vec![guard, Stmt::new(StmtKind::Return(Some(merge)), span)],
    )
}

/// Applies ordinary parameter ownership and exceptional cleanup to a synthetic callable body.
fn lower_builtin_callable_body(
    module: &mut Module,
    label: &str,
    signature: &FunctionSig,
    php_only: bool,
    reports_deprecation: bool,
    statements: Vec<Stmt>,
) -> Function {
    let source_mode = if php_only {
        crate::source::SourceMode::Php
    } else {
        crate::source::SourceMode::Lfc
    };
    lower_callable_body(module, label, signature, source_mode, Some(reports_deprecation), statements)
}

/// Retains the caller's operator policy without creating a public builtin invocation boundary.
pub(in crate::ir_lower) fn lower_operator_callable_body(
    module: &mut Module, label: &str, signature: &FunctionSig,
    source_mode: crate::source::SourceMode, statements: Vec<Stmt>,
) -> Function {
    lower_callable_body(module, label, signature, source_mode, None, statements)
}

/// Lowers a compiler-generated body under the privileged internal source mode.
///
/// Internal bodies may call hidden `__elephc_*` helpers and the native methods behind
/// `FFI\CData`; ordinary source must keep the user-visible method-call refusal.
pub(in crate::ir_lower) fn lower_internal_callable_body(
    module: &mut Module,
    label: &str,
    signature: &FunctionSig,
    statements: Vec<Stmt>,
) -> Function {
    lower_callable_body(
        module,
        label,
        signature,
        crate::source::SourceMode::Internal,
        None,
        statements,
    )
}

/// Shares parameter ownership and exceptional cleanup while keeping invocation contracts explicit.
fn lower_callable_body(
    module: &mut Module, label: &str, signature: &FunctionSig,
    source_mode: crate::source::SourceMode, builtin_deprecation: Option<bool>, mut statements: Vec<Stmt>,
) -> Function {
    for statement in &mut statements {
        statement.source_mode = source_mode;
    }
    let return_type = signature.return_type.codegen_repr();
    let mut function = Function::new(
        label.to_string(), return_ir_type(&return_type), return_type.clone(),
    );
    function.params = function_params(signature);
    function.signature = Some(signature.clone());
    function.flags.is_builtin_contract_wrapper = builtin_deprecation.is_some();
    function.flags.suppress_builtin_deprecation = builtin_deprecation == Some(false);
    // Prefer the emitted signatures so a call into an injected prelude helper also sees the
    // hidden `func_args` ABI slots `capture_all_frames` appended to it. Without this map the
    // builtin lowering at the bottom of this wrapper cannot tell the helper needs a collector.
    let function_signatures = module
        .functions
        .iter()
        .filter_map(|function| {
            function
                .signature
                .clone()
                .map(|signature| (function.name.clone(), signature))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let closures = lower_body_into_function(
        module.semantic_profile,
        &mut function,
        None,
        &mut module.data,
        &statements,
        env_from_signature(signature, false),
        TypeEnv::new(),
        &function_signatures,
        &Default::default(),
        &module.extern_globals,
        &module.callable_param_sigs,
        &Default::default(),
        &Default::default(),
        &module.class_infos,
        &module.enum_infos,
        &module.interface_infos,
        &module.declared_trait_names,
        &module.declared_trait_methods,
        &module.declared_trait_properties,
        &module.packed_class_infos,
        &module.extern_class_infos,
        &Default::default(), // throw access sites
        &Default::default(), // builtin call types
        &Default::default(), // source generator closure spans
        &Default::default(), // synthesized bodies record no scalar guard argument sites
        &Default::default(), // array_push property plans
        &Default::default(), // checked member receiver types are absent in synthesized bodies
        &Default::default(), // checked declared-array append elements
        &Default::default(), // checked element value views
        &Default::default(), // synthesized bodies have no checked integer read sites
        &Default::default(), // synthesized bodies have no declared local store contracts
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &Default::default(), // synthesized bodies declare no typed scalar locals
        &Default::default(),
        &Default::default(),
        // One more empty site map: the merge with core-align left this wrapper lowering with two
        // independent site tables to forward, and a builtin wrapper has neither.
        &Default::default(),
        &Default::default(),
        &Default::default(), // sparse key write sites
        &Default::default(), // key-sort promotion sites
        &Default::default(), // promotable arrays
        label.to_string(),
        &module.global_constants,
        None,
        return_type,
        signature.declared_return,
        &signature.params,
        None,
        false,
        Default::default(),
        Default::default(),
        None,
        module.source_path.clone(),
        None,
        false,
    );
    debug_assert!(closures.is_empty(), "a descriptor wrapper must not synthesize closure declarations");
    function
}
