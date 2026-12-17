//! Purpose:
//! Builds, as AST, the per-property dispatch functions a rewritten `$class::$property` site calls,
//! and the two shared helpers that throw php's errors.
//!
//! Called from:
//! - `crate::dynamic_static_props::rewrite()`, once per scope that has sites.
//!
//! Key details:
//! - Shape of a dispatch function (what a later run-time data table replaces, bodies only):
//!   `__elephc_dsp_<op>_<property>($class_or_object[, $value])`, one `if ($key === 'class')` arm per
//!   class that can name the property, then a throw. The arm is `return Owner::$p;` (get/quiet/ref),
//!   or `Owner::$p = $v; return Owner::$p;` (set). The ref function is declared by-reference.
//! - A class scope gets them as private static methods (called through `self::`), so php's
//!   visibility rule is the checker's own: an arm the scope may not touch throws the access error
//!   (get/set/ref) or yields null (quiet). Global code gets global functions where only public
//!   statics are reachable.
//! - `__elephc_dsp_err` is the one cold helper building every Error; no site and no arm repeats
//!   a message.

use crate::parser::ast::{BinOp, CastType, ClassMethod, Expr, Stmt, StmtKind, TypeExpr, Visibility};
use crate::synthetic_class::{
    e_binop, e_call, e_cast, e_concat_all, e_int, e_method_call, e_new, e_not, e_null, e_self_call, s_try,
    e_static_prop, e_str, e_ternary, e_var, function, method, t_mixed, s_assign, s_if, s_return, s_static_prop_assign,
    s_throw,
};

use super::sites::Op;
use super::table::{ClassTable, Resolution};

/// The scope a function set is generated for.
pub(super) struct Scope<'a> {
    pub table: &'a ClassTable,
    pub class: Option<&'a str>,
    pub in_trait: bool,
}

impl Scope<'_> {
    /// Whether this scope may touch a static `visibility` declared on `owner`.
    fn accessible(&self, visibility: &Visibility, owner: &str) -> bool {
        if matches!(visibility, Visibility::Public) || self.in_trait {
            return true;
        }
        let Some(scope) = self.class else { return false };
        match visibility {
            Visibility::Public => true,
            Visibility::Protected => {
                self.table.is_subclass_of(scope, owner) || self.table.is_subclass_of(owner, scope)
            }
            Visibility::Private => scope.eq_ignore_ascii_case(owner),
        }
    }
}

/// The name of the dispatch function for `op` on `property`.
pub(super) fn function_name(op: Op, property: &str) -> String {
    format!("__elephc_dsp_{}_{}", op.word(), property)
}

/// `throw __elephc_dsp_err($c, 'p', kind);`
fn throw_err(property: &str, kind: i64) -> Stmt {
    s_throw(e_call("__elephc_dsp_err", vec![e_var("c"), e_str(property), e_int(kind)]))
}

/// Builds the body shared by the method and function forms of one dispatch function.
fn body(scope: &Scope<'_>, op: Op, property: &str) -> Vec<Stmt> {
    let key = e_call(
        "strtolower",
        vec![e_call(
            "ltrim",
            vec![
                e_ternary(
                    e_call("is_object", vec![e_var("c")]),
                    e_call("get_class", vec![e_var("c")]),
                    e_cast(CastType::String, e_var("c")),
                ),
                e_str("\\"),
            ],
        )],
    );
    let mut stmts = vec![s_assign("k", key)];
    for Resolution { class, owner, visibility, .. } in scope.table.resolutions(property) {
        let test = e_binop(e_var("k"), BinOp::StrictEq, e_str(&class.trim_start_matches('\\').to_ascii_lowercase()));
        let arm = if scope.accessible(&visibility, &owner) {
            let slot = e_static_prop(&owner, property);
            match op {
                Op::Set => vec![s_static_prop_assign(&owner, property, e_var("v")), s_return(slot)],
                _ => vec![s_return(slot)],
            }
        } else if op == Op::Quiet {
            vec![s_return(e_null())]
        } else {
            vec![throw_err(property, if matches!(visibility, Visibility::Private) { 2 } else { 1 })]
        };
        stmts.push(s_if(test, arm, vec![], None));
    }
    stmts.push(if op == Op::Quiet { s_return(e_null()) } else { throw_err(property, 0) });
    stmts
}

/// The declared type every class naming `property` agrees on, or `None` when any is untyped or
/// they differ.
///
/// A by-reference function returning a slot hands back the slot itself only when its own return
/// type admits the slot's payload, so a uniformly typed property declares that type; a mixed
/// population stays untyped and its typed slots fall to the copying return.
fn common_declared_type(scope: &Scope<'_>, property: &str) -> Option<TypeExpr> {
    let resolutions = scope.table.resolutions(property);
    let first = resolutions.first()?.declared_type.clone()?;
    // Only a scalar slot has a payload the declared return type reproduces: an array, object or
    // union property keeps its boxed storage, and a return type there would stage a copy
    // instead of sharing the slot.
    if !matches!(first, TypeExpr::Int | TypeExpr::Float | TypeExpr::Bool | TypeExpr::Str) {
        return None;
    }
    resolutions
        .iter()
        .all(|resolution| resolution.declared_type.as_ref() == Some(&first))
        .then_some(first)
}

/// The statements of a `refset` body: the `set` function's store, with its TypeError reworded to
/// php's typed-reference text (`... to reference held by property C::$p of type T`).
fn refset_body(scope: &Scope<'_>, property: &str) -> Vec<Stmt> {
    let set = function_name(Op::Set, property);
    let args = vec![e_var("c"), e_var("v")];
    let store = if scope.class.is_some() { e_self_call(&set, args) } else { e_call(&set, args) };
    let reworded = e_call(
        "str_replace",
        vec![
            e_str(" to property "),
            e_str(" to reference held by property "),
            e_method_call(e_var("e"), "getMessage", Vec::new()),
        ],
    );
    vec![s_try(
        vec![s_return(store)],
        vec![(vec!["TypeError"], Some("e"), vec![s_throw(e_new("TypeError", vec![reworded]))])],
        None,
    )]
}

/// Whether `op` takes the stored value as a second parameter.
fn takes_value(op: Op) -> bool {
    matches!(op, Op::Set | Op::RefSet)
}

/// Builds the private static method of `op` on `property` for a class scope.
pub(super) fn method_for(scope: &Scope<'_>, op: Op, property: &str) -> ClassMethod {
    let mut builder = method(&function_name(op, property)).private().static_().param_untyped("c");
    if takes_value(op) {
        builder = builder.param("v", t_mixed());
    }
    if op == Op::Ref {
        if let Some(ty) = common_declared_type(scope, property) {
            builder = builder.returns(ty);
        }
    }
    let stmts = if op == Op::RefSet { refset_body(scope, property) } else { body(scope, op, property) };
    let mut built = builder.body(stmts).build();
    built.by_ref_return = op == Op::Ref;
    built
}

/// Builds the global function of `op` on `property` for global code.
pub(super) fn function_for(scope: &Scope<'_>, op: Op, property: &str) -> Stmt {
    let mut builder = function(&function_name(op, property)).param_untyped("c");
    if takes_value(op) {
        builder = builder.param("v", t_mixed());
    }
    if op == Op::Ref {
        if let Some(ty) = common_declared_type(scope, property) {
            builder = builder.returns(ty);
        }
    }
    let stmts = if op == Op::RefSet { refset_body(scope, property) } else { body(scope, op, property) };
    let mut built = builder.body(stmts).build();
    if let StmtKind::FunctionDecl { by_ref_return, .. } = &mut built.kind {
        *by_ref_return = op == Op::Ref;
    }
    built
}

/// The receiver's class name as php prints it: `(new ReflectionClass($c))->getName()`.
fn printed_name() -> Expr {
    e_method_call(e_new("ReflectionClass", vec![e_var("c")]), "getName", Vec::new())
}

/// Builds the two shared global helpers: `__elephc_dsp_err` (every php Error of a lookup) and
/// `__elephc_dsp_cls` (returns the receiver, or throws `Class "X" not found`).
pub(super) fn helpers() -> Vec<Stmt> {
    let exists = || {
        e_binop(
            e_call("is_object", vec![e_var("c")]),
            BinOp::Or,
            e_call("class_exists", vec![e_var("c")]),
        )
    };
    let member = e_concat_all(vec![e_str("::$"), e_var("p")]);
    let access = |word: &str| {
        s_return(crate::synthetic_class::e_new(
            "Error",
            vec![e_concat_all(vec![
                e_str(&format!("Cannot access {word} property ")),
                printed_name(),
                member.clone(),
            ])],
        ))
    };
    let err = function("__elephc_dsp_err")
        .param_untyped("c")
        .param_untyped("p")
        .param_untyped("k")
        .body(vec![
            s_if(e_binop(e_var("k"), BinOp::StrictEq, e_int(1)), vec![access("protected")], vec![], None),
            s_if(e_binop(e_var("k"), BinOp::StrictEq, e_int(2)), vec![access("private")], vec![], None),
            s_if(
                exists(),
                vec![s_return(e_new(
                    "Error",
                    vec![e_concat_all(vec![
                        e_str("Access to undeclared static property "),
                        printed_name(),
                        member.clone(),
                    ])],
                ))],
                vec![],
                None,
            ),
            s_return(e_new(
                "Error",
                vec![e_concat_all(vec![e_str("Class \""), e_cast(CastType::String, e_var("c")), e_str("\" not found")])],
            )),
        ])
        .build();
    let cls = function("__elephc_dsp_cls")
        .param_untyped("c")
        .body(vec![
            s_if(
                e_not(exists()),
                vec![s_throw(e_call(
                    "__elephc_dsp_err",
                    vec![e_var("c"), e_str(""), e_int(0)],
                ))],
                vec![],
                None,
            ),
            s_return(e_var("c")),
        ])
        .build();
    vec![err, cls]
}
