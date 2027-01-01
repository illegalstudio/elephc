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
    module: &mut Module, label: &str, name: &str, signature: &FunctionSig, strict_php: bool,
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
    lower_builtin_callable_body(module, label, &internal_signature, strict_php, vec![branch])
}

/// Lowers a boxed usort wrapper through the same checked body boundary as a direct PHP call.
pub(crate) fn lower_boxed_usort_callable(
    module: &mut Module,
    label: &str,
    signature: &FunctionSig,
    strict_php: bool,
) -> Function {
    let span = Span::dummy();
    let call = Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("usort"),
        args: signature.params.iter().map(|(name, _)| {
            Expr::new(ExprKind::Variable(name.clone()), span)
        }).collect(),
    }, span);
    lower_builtin_callable_body(
        module, label, signature, strict_php,
        vec![Stmt::new(StmtKind::Return(Some(call)), span)],
    )
}

/// Merges the callable's argument pack: two arrays go straight to the two-operand merge, and any
/// other pack is unpacked into `array_merge()`, which refuses names and non-arrays.
pub(crate) fn lower_array_merge_callable(
    module: &mut Module,
    label: &str,
    signature: &FunctionSig,
    strict_php: bool,
) -> Function {
    let span = Span::dummy();
    let arguments = Expr::new(ExprKind::Variable(
        signature.variadic.clone().expect("array_merge callable has a variadic pack"),
    ), span);
    let merge = |args| Stmt::new(StmtKind::Return(Some(Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("array_merge"), args,
    }, span))), span);
    let count = Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified("count"), args: vec![arguments.clone()],
    }, span);
    let pair = (0..2).map(|index| Expr::new(ExprKind::ArrayAccess {
        array: Box::new(arguments.clone()),
        index: Box::new(Expr::new(ExprKind::IntLiteral(index), span)),
    }, span)).collect();
    let both_arrays = (0..2).fold(
        Expr::new(ExprKind::BinaryOp {
            left: Box::new(count), op: BinOp::StrictEq,
            right: Box::new(Expr::new(ExprKind::IntLiteral(2), span)),
        }, span),
        |condition, index| {
            let element = Expr::new(ExprKind::NullCoalesce {
                value: Box::new(Expr::new(ExprKind::ArrayAccess {
                    array: Box::new(arguments.clone()),
                    index: Box::new(Expr::new(ExprKind::IntLiteral(index), span)),
                }, span)),
                default: Box::new(Expr::new(ExprKind::Null, span)),
            }, span);
            let is_array = Expr::new(ExprKind::FunctionCall {
                name: Name::unqualified("is_array"), args: vec![element],
            }, span);
            Expr::new(ExprKind::BinaryOp {
                left: Box::new(condition), op: BinOp::And, right: Box::new(is_array),
            }, span)
        },
    );
    let branch = Stmt::new(StmtKind::If {
        condition: both_arrays,
        then_body: vec![merge(pair)],
        elseif_clauses: Vec::new(),
        else_body: None,
    }, span);
    let unpacked = vec![Expr::new(ExprKind::Spread(Box::new(arguments)), span)];
    lower_builtin_callable_body(
        module, label, signature, strict_php,
        vec![branch, merge(unpacked)],
    )
}

/// Applies ordinary parameter ownership and exceptional cleanup to a synthetic callable body.
pub(in crate::ir_lower) fn lower_builtin_callable_body(
    module: &mut Module,
    label: &str,
    signature: &FunctionSig,
    strict_php: bool,
    statements: Vec<Stmt>,
) -> Function {
    let source_mode = if strict_php {
        crate::source::SourceMode::Php
    } else {
        crate::source::SourceMode::Lfc
    };
    lower_callable_body_with_mode(module, label, signature, source_mode, statements)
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
    lower_callable_body_with_mode(
        module,
        label,
        signature,
        crate::source::SourceMode::Internal,
        statements,
    )
}

/// Applies ownership and cleanup to one synthetic body in the requested source mode.
fn lower_callable_body_with_mode(
    module: &mut Module,
    label: &str,
    signature: &FunctionSig,
    source_mode: crate::source::SourceMode,
    mut statements: Vec<Stmt>,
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
