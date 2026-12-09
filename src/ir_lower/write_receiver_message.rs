//! Purpose:
//! Shares PHP's Error for a property write on a boxed receiver that cannot take it.
//!
//! Called from:
//! - `stmt::property_write_receiver` records an ordinary EIR call at each guarded write.
//! - Program lowering materializes the helper once the source bodies are complete.
//!
//! Key details:
//! - The helper throws the Error itself, or returns for a receiver the backend's own ladders
//!   handle. It carries the outlined-write prefix, so its raises name the calling statement's
//!   line and its frame stays out of backtraces.
//! - The null, scalar, array, resource and Closure classification exists once per module instead
//!   of once per write site, which keeps a site's cost independent of the number of receiver kinds.
//! - The helper is synthetic: absent from PHP declaration and instrumentation inventories.

use crate::ir::Module;
use crate::parser::ast::{Expr, Stmt, StmtKind};
use crate::synthetic_class::*;
use crate::types::{FunctionSig, PhpType};

/// The helper's function name: `(mixed $r, string $name, string $verb): void`.
pub(super) const NAME: &str = "__eir_erased_write@receiver_error";

/// Materializes the helper when a lowered body called it.
pub(super) fn lower_requested(module: &mut Module) {
    if !module.data.function_names.contains(&NAME.to_string()) { return; }
    let params = [("r", PhpType::Mixed, t_mixed()), ("n", PhpType::Str, crate::parser::ast::TypeExpr::Str),
        ("v", PhpType::Str, crate::parser::ast::TypeExpr::Str)];
    let signature = FunctionSig { decl_line: 0,
        params: params.iter().map(|(name, ty, _)| (name.to_string(), ty.clone())).collect(),
        param_type_exprs: params.iter().map(|(_, _, expr)| Some(expr.clone())).collect(),
        param_attributes: vec![Vec::new(); 3], defaults: vec![None; 3],
        return_type: PhpType::Void, declared_return: true, by_ref_return: false,
        ref_params: vec![false; 3], declared_params: vec![true; 3], variadic: None,
        deprecation: None, is_generator: false,
    };
    let mut function = super::function::lower_builtin_callable_body(
        module, NAME, &signature, false, body(),
    );
    function.add_local(Some(crate::names::ERASED_WRITE_SITE_LOCAL.to_string()), crate::ir::IrType::I64,
        PhpType::Int, crate::ir::LocalKind::PhpLocal);
    function.flags.is_internal = true;
    function.flags.is_synthetic = true;
    module.add_function(function);
}

/// `if (is_<kind>($r)) throw new Error("Attempt to $v property \"$n\" on <kind>");` for each kind,
/// then the Closure refusal.
fn body() -> Vec<Stmt> {
    let attempt = |receiver: Expr| e_concat_all(vec![
        e_str("Attempt to "), e_var("v"), e_str(" property \""), e_var("n"), e_str("\" on "), receiver,
    ]);
    let refuse = |condition: Expr, message: Expr| Stmt::new(StmtKind::If {
        condition,
        then_body: vec![Stmt::new(StmtKind::Throw(e_new("Error", vec![message])), crate::span::Span::dummy())],
        elseif_clauses: Vec::new(), else_body: None,
    }, crate::span::Span::dummy());
    let mut statements = vec![refuse(
        e_call("is_bool", vec![e_var("r")]),
        // PHP names the boolean by its value: `on true`, `on false`.
        attempt(e_ternary(e_var("r"), e_str("true"), e_str("false"))),
    )];
    for (predicate, name) in [
        ("is_null", "null"), ("is_int", "int"), ("is_float", "float"), ("is_string", "string"),
        ("is_array", "array"), ("is_resource", "resource"),
    ] {
        statements.push(refuse(e_call(predicate, vec![e_var("r")]), attempt(e_str(name))));
    }
    statements.push(refuse(
        e_instance_of(e_var("r"), "Closure"),
        e_concat_all(vec![e_str("Cannot create dynamic property Closure::$"), e_var("n")]),
    ));
    statements
}
