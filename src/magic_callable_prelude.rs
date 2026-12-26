//! Purpose:
//! Injects `__elephc_magic_callable()`, which turns a callable that names no declared method into a
//! closure over the class's `__call()` or `__callStatic()`, and `__elephc_magic_refuses()`, which
//! tells the names `__callStatic()` does not answer.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness, after `autoload::run`.
//! - `crate::codegen::lower_inst::callables::magic`, which emits the call wherever a runtime
//!   callable matched no method, and calls the second helper after `is_callable()` said yes.
//!
//! Key details:
//! - Only a program that declares `__call` or `__callStatic` carries the helper; without it the
//!   backend keeps its ordinary not-callable path.
//! - The declaration is not recorded as a prelude: like a user function, it goes away when nothing
//!   selects a callable at run time.
//! - PHP never hands an instance method the caller can access to `__callStatic()`: naming it
//!   without an object is an error. Which ones those are depends on the calling class, so the
//!   backend passes them as `$refused`, a list of `;class::method;` entries.
//! - `$open` tells `$f(...)`, whose signature is `mixed ...$arguments`, from
//!   `Closure::fromCallable()`, which reports no parameter. Only reflection reads it, through the
//!   captures, whose order `__elephc_refl_closure_target` relies on.

use crate::errors::CompileError;
use crate::opcache_prelude::detect;
use crate::parser::ast::{BinOp, Expr, ExprKind, Program, Stmt, StmtKind, TypeExpr};
use crate::synthetic_class::{
    closure, e_array, e_binop, e_bool, e_call, e_closure_call, e_concat_all, e_index, e_int, e_method_call, e_not, e_null,
    e_static_call, e_str, e_var, function, internal_declarations, s_assign, s_if, s_return, t_bool, t_mixed,
};

/// The function the backend calls when a runtime callable names no declared method.
pub(crate) const HELPER: &str = "__elephc_magic_callable";

/// The function that tells whether a class-name callable names an instance method.
pub(crate) const REFUSES: &str = "__elephc_magic_refuses";

/// Builds `if ($condition) { return null; }`.
fn refuse_if(condition: Expr) -> Stmt {
    s_if(condition, vec![s_return(e_null())], vec![], None)
}

/// Builds `is_callable([$target, $method])`, which needs a public `$method`.
fn has_method(method: &str) -> Expr {
    e_call("is_callable", vec![e_array(vec![e_var("target"), e_str(method)])])
}

/// Builds `static function (mixed ...$arguments) use ($target, $method, $open, ...) { return $call; }`.
fn wrapper(extra: Option<&str>, call: Expr) -> Expr {
    let mut builder = closure().captures("target").captures("method").captures("open");
    if let Some(name) = extra {
        builder = builder.captures(name);
    }
    let mut built = builder.body(vec![s_return(call)]).build();
    if let ExprKind::Closure { variadic, variadic_type, is_static, .. } = &mut built.kind {
        *variadic = Some("arguments".to_string());
        *variadic_type = Some(t_mixed());
        *is_static = true;
    }
    built
}

/// Builds the test of `[$class, $method]` or `'Class::method'` against the `$refused` list.
///
/// Any other value, an object's method included, is not refused.
fn refusal() -> Stmt {
    let part = |index: i64| e_index(e_var("source"), e_int(index));
    let is_string = |value: Expr| e_call("is_string", vec![value]);
    let keep_if = |condition: Expr| s_if(condition, vec![s_return(e_bool(false))], vec![], None);
    function(REFUSES)
        .param("source", t_mixed())
        .param("refused", TypeExpr::Str)
        .returns(t_bool())
        .body(vec![
            s_assign("name", e_var("source")),
            s_if(
                e_call("is_array", vec![e_var("source")]),
                vec![
                    keep_if(e_binop(e_call("count", vec![e_var("source")]), BinOp::StrictNotEq, e_int(2))),
                    keep_if(e_not(e_binop(is_string(part(0)), BinOp::And, is_string(part(1))))),
                    s_assign("name", e_concat_all(vec![part(0), e_str("::"), part(1)])),
                ],
                vec![],
                None,
            ),
            keep_if(e_not(is_string(e_var("name")))),
            s_assign("entry", e_concat_all(vec![
                e_str(";"),
                e_call("ltrim", vec![e_var("name"), e_str("\\")]),
                e_str(";"),
            ])),
            s_return(e_binop(
                e_call("stripos", vec![e_var("refused"), e_var("entry")]),
                BinOp::StrictNotEq,
                e_bool(false),
            )),
        ])
        .build()
}

/// Builds the helper: `[$target, $method]` or `'Class::method'` to a closure, or null.
fn declaration() -> Stmt {
    let arguments = || vec![e_var("method"), e_var("arguments")];
    function(HELPER)
        .param("source", t_mixed())
        .param("open", t_bool())
        .param("refused", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_assign("pair", e_var("source")),
            s_if(
                e_call("is_string", vec![e_var("source")]),
                vec![
                    s_assign("at", e_call("strpos", vec![e_var("source"), e_str("::")])),
                    refuse_if(e_binop(e_var("at"), BinOp::StrictEq, e_bool(false))),
                    s_assign("pair", e_array(vec![
                        e_call("substr", vec![e_var("source"), e_int(0), e_var("at")]),
                        e_call("substr", vec![e_var("source"), e_binop(e_var("at"), BinOp::Add, e_int(2))]),
                    ])),
                ],
                vec![],
                None,
            ),
            refuse_if(e_not(e_call("is_array", vec![e_var("pair")]))),
            refuse_if(e_binop(e_call("count", vec![e_var("pair")]), BinOp::StrictNotEq, e_int(2))),
            s_assign("target", e_index(e_var("pair"), e_int(0))),
            s_assign("method", e_index(e_var("pair"), e_int(1))),
            refuse_if(e_not(e_call("is_string", vec![e_var("method")]))),
            s_if(
                e_call("is_object", vec![e_var("target")]),
                vec![
                    refuse_if(e_not(has_method("__call"))),
                    s_return(wrapper(None, e_method_call(e_var("target"), "__call", arguments()))),
                ],
                vec![],
                None,
            ),
            refuse_if(e_not(e_call("is_string", vec![e_var("target")]))),
            refuse_if(e_not(has_method("__callStatic"))),
            refuse_if(e_call(REFUSES, vec![e_var("pair"), e_var("refused")])),
            s_assign("call", e_static_call(
                "Closure",
                "fromCallable",
                vec![e_array(vec![e_var("target"), e_str("__callStatic")])],
            )),
            s_return(wrapper(Some("call"), e_closure_call("call", arguments()))),
        ])
        .build()
}

/// Returns whether a class-like declaration anywhere in `program` has a magic call method.
fn declares_magic_call(program: &[Stmt]) -> bool {
    program.iter().any(|stmt| match &stmt.kind {
        StmtKind::ClassDecl { methods, .. } | StmtKind::TraitDecl { methods, .. } | StmtKind::EnumDecl { methods, .. } => {
            methods.iter().any(|method| {
                matches!(crate::names::php_symbol_key(&method.name).as_str(), "__call" | "__callstatic")
            })
        }
        _ => stmt_bodies(stmt).iter().any(|body| declares_magic_call(body)),
    })
}

/// Returns the statement lists a declaration can be nested in.
fn stmt_bodies(stmt: &Stmt) -> Vec<&[Stmt]> {
    match &stmt.kind {
        StmtKind::NamespaceBlock { body, .. } | StmtKind::FunctionDecl { body, .. } => vec![body],
        StmtKind::Synthetic(body) => vec![body],
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            let mut bodies: Vec<&[Stmt]> = vec![then_body];
            bodies.extend(elseif_clauses.iter().map(|(_, body)| body.as_slice()));
            bodies.extend(else_body.as_deref());
            bodies
        }
        _ => Vec::new(),
    }
}

/// Prepends the helpers to a program that declares `__call` or `__callStatic`.
///
/// Runs under `crate::compiler_stack::with_compiler_stack`, like every whole-program scan an
/// embedder can call without the CLI driver.
pub fn inject_if_used(program: Program) -> Result<Program, CompileError> {
    crate::compiler_stack::with_compiler_stack(|| {
        if !declares_magic_call(&program) {
            return Ok(program);
        }
        for name in [HELPER, REFUSES] {
            if let Some(span) = detect::first_declaration(&program, name) {
                return Err(CompileError::new(
                    span,
                    &format!("Cannot declare {name}(): the name is reserved for the compiler"),
                ));
            }
        }
        let mut combined = crate::name_resolver::resolve(internal_declarations(|| vec![refusal(), declaration()]))?;
        combined.extend(program);
        Ok(combined)
    })
}
