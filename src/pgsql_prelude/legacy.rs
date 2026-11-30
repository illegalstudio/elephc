//! Purpose:
//! Adapts the PHP 8.0 entry points to the native resource ABI.
//!
//! Called from:
//! - The prelude builder when compiling for PHP 8.0.
//!
//! Key details:
//! - PHP resources retain the native handle owner across assignments.

use super::build::{error, native, when};
use crate::magic_constants::walker::{walk_program, Pass};
use crate::names::Name;
use crate::parser::ast::{BinOp, Expr, ExprKind, MagicConstant, Program, Stmt, StmtKind, TypeExpr};
use crate::span::Span;
use crate::synthetic_class::*;

/// The native owners stay in a compiler-private namespace for this profile.
const OWNERS: &str = "__ElephcPg80";

/// Rebinds calls inside the compiled extension so they operate on native owners.
struct NativeNames;
impl Pass for NativeNames {
    fn transform_magic(&self, _: Span, value: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(value)
    }
    fn transform_function_reference(&self, name: Name) -> Name {
        if public_name(name.as_str()) {
            Name::unqualified(private_function(name.as_str()))
        } else {
            name
        }
    }
    fn transform_class_reference(&self, name: Name, _: Span) -> Name {
        owner_name(name)
    }
    fn transform_instanceof_reference(&self, name: Name) -> Name {
        owner_name(name)
    }
    fn transform_type(&self, ty: TypeExpr, span: Span) -> TypeExpr {
        match ty {
            TypeExpr::Named(name) => TypeExpr::Named(owner_name(name)),
            TypeExpr::Nullable(inner) => TypeExpr::Nullable(Box::new(self.transform_type(*inner, span))),
            TypeExpr::Union(types) => {
                TypeExpr::Union(types.into_iter().map(|t| self.transform_type(t, span)).collect())
            }
            ty => ty,
        }
    }
    fn transform_stmt(&self, mut stmt: Stmt) -> Stmt {
        match &mut stmt.kind {
            StmtKind::FunctionDecl { name, .. } if public_name(name) => *name = private_function(name),
            StmtKind::NamespaceBlock { name: Some(name), .. } if name.as_str().eq_ignore_ascii_case("PgSql") => {
                *name = Name::unqualified(OWNERS)
            }
            _ => {}
        }
        stmt
    }
}

/// Only transforms actual ext/pgsql functions, including aliases.
fn public_name(name: &str) -> bool {
    name.starts_with("pg_")
        && elephc_builtin_contract::lookup(name)
            .is_some_and(|contract| contract.module == elephc_builtin_contract::PhpModule::Pgsql)
}

/// Names the ordinary object-based implementation behind a PHP 8.0 wrapper.
fn private_function(name: &str) -> String {
    format!("__elephc_pg80_{name}")
}

/// Rewrites fully qualified and namespace-relative references to a backing class.
fn owner_name(name: Name) -> Name {
    if name.parts.len() == 2 && name.parts[0].eq_ignore_ascii_case("PgSql") {
        return class_name(&format!("\\{OWNERS}\\{}", name.parts[1]));
    }
    name
}

/// Returns the runtime subtype for functions returning a PostgreSQL handle.
fn result_kind(ty: Option<&TypeExpr>, persistent: bool) -> Option<i64> {
    match ty? {
        TypeExpr::Named(name) => match name.as_str().to_ascii_lowercase().as_str() {
            "pgsql\\connection" => Some(if persistent { 12 } else { 11 }),
            "pgsql\\result" => Some(13),
            "pgsql\\lob" => Some(14),
            _ => None,
        },
        TypeExpr::Union(parts) => parts.iter().find_map(|p| result_kind(Some(p), persistent)),
        TypeExpr::Nullable(inner) => result_kind(Some(inner), persistent),
        _ => None,
    }
}

/// Emits one typed boundary conversion on a boxed value.
fn convert(value: Expr, mode: i64) -> Expr {
    e_call("__elephc_pg_legacy_handle", vec![value, e_int(mode)])
}

/// Distinguishes a handle from a dynamic overload's scalar alternatives.
fn input(name: &str, ty: Option<&TypeExpr>) -> bool {
    matches!(name, "connection" | "result" | "lob") || result_kind(ty, false).is_some()
}

/// Reports PHP 8.0 resource diagnostics for parameters with a fixed resource kind.
fn validate_handle(function: &str, index: usize, parameter: &str, ty: &TypeExpr, owner: &str) -> Option<Stmt> {
    let (class, label) = match result_kind(Some(ty), false)? {
        11 => ("Connection", "link"),
        13 => ("Result", "result"),
        14 => ("Lob", "large object"),
        _ => return None,
    };
    let value = || e_var(parameter);
    let nullable = matches!(ty, TypeExpr::Nullable(_));
    let mut invalid = e_not(e_instance_of(e_var(owner), &format!("{OWNERS}\\{class}")));
    if nullable {
        invalid = e_binop(
            e_binop(value(), BinOp::StrictNotEq, e_null()),
            BinOp::And,
            invalid,
        );
    }
    let resource = e_binop(
        e_call("is_resource", vec![value()]),
        BinOp::Or,
        e_binop(
            e_call("gettype", vec![value()]),
            BinOp::StrictEq,
            e_str("resource (closed)"),
        ),
    );
    let expected = if nullable { "resource or null" } else { "resource" };
    let prefix = format!(
        "{function}(): Argument #{} (${parameter}) must be of type {expected}, ",
        index + 1
    );
    Some(when(
        invalid,
        vec![
            when(
                resource,
                vec![error(
                    "TypeError",
                    &format!("{function}(): supplied resource is not a valid PostgreSQL {label} resource"),
                )],
            ),
            s_throw(e_new_fq(
                "TypeError",
                vec![e_concat_all(vec![
                    e_str(&prefix),
                    super::relational::value_type(parameter),
                    e_str(" given"),
                ])],
            )),
        ],
    ))
}

/// Builds a public wrapper with its PHP 8.0 untyped resource parameters.
fn wrapper(stmt: &Stmt) -> Option<Stmt> {
    let StmtKind::FunctionDecl {
        name,
        params,
        return_type,
        ..
    } = &stmt.kind
    else {
        return None;
    };
    if !public_name(name) {
        return None;
    }
    let kind = result_kind(return_type.as_ref(), name == "pg_pconnect");
    let connection = matches!(kind, Some(11 | 12));
    let invalidate = matches!(
        name.as_str(),
        "pg_close" | "pg_free_result" | "pg_freeresult" | "pg_lo_close" | "pg_loclose"
    );
    let mut out = stmt.clone();
    let StmtKind::FunctionDecl {
        params: public_params,
        return_type: public_return,
        body,
        ..
    } = &mut out.kind
    else {
        unreachable!()
    };
    body.clear();
    if connection || name == "pg_close" {
        body.push(s_global("__elephc_pg80_default_resource"));
    }
    if kind.is_some() {
        *public_return = None;
    }
    let mut args = Vec::new();
    for (i, (param, ty, _, _)) in params.iter().enumerate() {
        if input(param, ty.as_ref()) {
            public_params[i].1 = None;
            let local = format!("__elephc_pg80_arg_{i}");
            body.push(s_assign(&local, convert(e_var(param), 0)));
            if let Some(guard) = ty
                .as_ref()
                .and_then(|ty| validate_handle(name, i, param, ty, &local))
            {
                body.push(guard);
            } else if super::handles::explicit_connection(i, param, ty.as_ref(), params.len()) {
                let connection = t_class(super::build::CONN);
                let guard =
                    validate_handle(name, i, param, &connection, &local).expect("connection resource guard");
                body.push(when(
                    e_binop(
                        e_call("func_num_args", vec![]),
                        BinOp::StrictEq,
                        e_int(params.len() as i64),
                    ),
                    vec![guard],
                ));
            }
            args.push(e_var(&local));
        } else {
            args.push(e_var(param));
        }
    }
    let invoke = |count| e_call(&private_function(name), args[..count].to_vec());
    let required = params
        .iter()
        .position(|(_, _, d, _)| d.is_some())
        .unwrap_or(params.len());
    let assign = |count| s_assign("__elephc_pg80_result", invoke(count));
    if required == params.len() {
        body.push(assign(required));
    } else {
        let count_is = |n| e_binop(e_call("func_num_args", vec![]), BinOp::StrictEq, e_int(n as i64));
        body.push(s_if(
            count_is(required),
            vec![assign(required)],
            ((required + 1)..params.len())
                .map(|n| (count_is(n), vec![assign(n)]))
                .collect(),
            Some(vec![assign(params.len())]),
        ));
    }
    if let Some(kind) = kind {
        let operation = if kind == 12 {
            e_ternary(native("ini_integer", vec![e_int(0)]), e_int(12), e_int(11))
        } else {
            e_int(kind)
        };
        body.push(s_assign(
            "__elephc_pg80_return",
            e_call(
                "__elephc_pg_legacy_handle",
                vec![e_var("__elephc_pg80_result"), operation],
            ),
        ));
        if connection {
            body.push(when(
                e_call("is_resource", vec![e_var("__elephc_pg80_return")]),
                vec![s_assign(
                    "__elephc_pg80_default_resource",
                    e_var("__elephc_pg80_return"),
                )],
            ));
        }
        body.push(s_return(e_var("__elephc_pg80_return")));
    } else {
        if invalidate {
            let argument = e_var(&params[0].0);
            body.push(when(
                e_binop(
                    e_var("__elephc_pg80_result"),
                    BinOp::And,
                    e_call("is_resource", vec![argument.clone()]),
                ),
                vec![s_expr(convert(argument.clone(), -1))],
            ));
            if name == "pg_close" {
                let default = e_binop(
                    e_binop(argument.clone(), BinOp::StrictEq, e_null()),
                    BinOp::Or,
                    e_binop(argument, BinOp::StrictEq, e_var("__elephc_pg80_default_resource")),
                );
                body.push(when(
                    default,
                    vec![s_assign("__elephc_pg80_default_resource", e_null())],
                ));
            }
        }
        body.push(s_return(e_var("__elephc_pg80_result")));
    }
    Some(out)
}

/// Applies PHP 8.0 resource boundaries after all extension families and aliases are assembled.
pub(super) fn declarations(program: Program) -> Program {
    let wrappers = program.iter().filter_map(wrapper).collect::<Program>();
    let mut core = walk_program(program, &mut NativeNames);
    core.extend(wrappers);
    core
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The public PHP 8.0 functions return untyped resource values while their implementation
    /// signatures retain the private owner types needed by native calls and automatic cleanup.
    #[test]
    fn pgsql_legacy_profile_wraps_resources_without_exposing_modern_classes() {
        let program = declarations(super::super::build::declarations(
            crate::php_version::PhpVersion::Php80,
        ));
        let public = program
            .iter()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::FunctionDecl {
                    name,
                    return_type,
                    params,
                    ..
                } if name == "pg_query" => Some((return_type, params)),
                _ => None,
            })
            .expect("public pg_query");
        assert!(public.0.is_none());
        assert!(public.1[0].1.is_none());
        assert!(program.iter().any(|stmt| matches!(&stmt.kind,
            StmtKind::NamespaceBlock{name:Some(name),..} if name.as_str()==OWNERS)));
        assert!(program.iter().all(|stmt| !matches!(&stmt.kind,
            StmtKind::NamespaceBlock{name:Some(name),..} if name.as_str().eq_ignore_ascii_case("PgSql"))));
        assert!(program.iter().any(|stmt| matches!(&stmt.kind,
            StmtKind::FunctionDecl{name, return_type:Some(TypeExpr::Union(types)),..}
                if name=="__elephc_pg80_pg_query" && types.iter().any(|ty|
                    matches!(ty, TypeExpr::Named(name) if name.as_str()=="__ElephcPg80\\Result")))));
    }
}
