//! Purpose:
//! Checks PHP 8.1+ PostgreSQL object parameters at their public call boundary.
//!
//! Called from:
//! - The prelude builder for PHP 8.1 and later.
//!
//! Key details:
//! - Explicit handles are checked before the adapter enters libpq.

use super::build::{when, CONN};
use super::relational::value_type;
use elephc_chopper::syntax::parser::ast::{BinOp, Program, StmtKind, TypeExpr};
use crate::synthetic_class::*;

/// Recognizes the handle types in public declarations, including optional connections.
fn handle_type(ty: &TypeExpr) -> Option<(&str, bool)> {
    match ty {
        TypeExpr::Named(name)
            if matches!(
                name.as_str(),
                "PgSql\\Connection" | "PgSql\\Result" | "PgSql\\Lob"
            ) =>
        {
            Some((name.as_str(), false))
        }
        TypeExpr::Nullable(inner) => handle_type(inner).map(|(name, _)| (name, true)),
        _ => None,
    }
}

/// Full-arity overloaded calls require the explicit connection in their first slot.
pub fn explicit_connection(index: usize, parameter: &str, ty: Option<&TypeExpr>, arity: usize) -> bool {
    index == 0
        && parameter == "connection"
        && arity >= 2
        && (ty.is_none() || matches!(ty, Some(TypeExpr::Named(name)) if name.as_str()=="mixed"))
}

/// Accepts union-valued caller expressions while preserving the PHP contract and TypeError.
pub fn declarations(mut program: Program) -> Program {
    for stmt in &mut program {
        let StmtKind::FunctionDecl {
            name, params, body, ..
        } = &mut stmt.kind
        else {
            continue;
        };
        if !name.starts_with("pg_") {
            continue;
        }
        let mut guards = Vec::new();
        let arity = params.len();
        for (i, (parameter, ty, _, _)) in params.iter_mut().enumerate() {
            let overloaded = explicit_connection(i, parameter, ty.as_ref(), arity);
            let Some((class, nullable)) = ty
                .as_ref()
                .and_then(handle_type)
                .or_else(|| overloaded.then_some((CONN, false)))
            else {
                continue;
            };
            let mut invalid = e_not(e_instance_of(e_var(parameter), class));
            if overloaded {
                invalid = e_binop(
                    e_binop(
                        e_call("func_num_args", vec![]),
                        BinOp::StrictEq,
                        e_int(arity as i64),
                    ),
                    BinOp::And,
                    invalid,
                );
            }
            if nullable {
                invalid = e_binop(
                    e_binop(e_var(parameter), BinOp::StrictNotEq, e_null()),
                    BinOp::And,
                    invalid,
                );
            }
            let expected = if nullable {
                format!("?{class}")
            } else {
                class.to_owned()
            };
            let prefix = format!(
                "{name}(): Argument #{} (${parameter}) must be of type {expected}, ",
                i + 1
            );
            guards.push(when(
                invalid,
                vec![s_throw(e_new_fq(
                    "TypeError",
                    vec![e_concat_all(vec![
                        e_str(&prefix),
                        value_type(parameter),
                        e_str(" given"),
                    ])],
                ))],
            ));
            *ty = Some(t_mixed());
        }
        guards.append(body);
        *body = guards;
    }
    program
}
