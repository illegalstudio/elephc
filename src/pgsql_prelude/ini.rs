//! Purpose:
//! Extends the shared INI surfaces with the linked pgsql module.
//!
//! Called from:
//! - The pgsql injector and the pipeline after CLI or web declares its INI functions.
//!
//! Key details:
//! - Startup overrides initialize the bridge before user code can open a connection.

use super::build::{external, native, when};
use crate::optimize::reachability::PreludeInventory;
use crate::parser::ast::{BinOp, CType, Program, StmtKind};
use crate::synthetic_class::*;

const SETTINGS: [(&str, &str); 6] = [
    ("pgsql.allow_persistent", "1"),
    ("pgsql.max_links", "-1"),
    ("pgsql.max_persistent", "-1"),
    ("pgsql.auto_reset_persistent", "0"),
    ("pgsql.ignore_notice", "0"),
    ("pgsql.log_notice", "0"),
];

/// Builds the hidden INI accessors and the request bootstrap for a linked pgsql module.
pub(super) fn declarations(overrides: &[(String, String)]) -> Program {
    use CType::{Int, NullableStr, Str};
    let mut out = vec![
        external("log_next", &[], NullableStr),
        external(
            "ini_boot",
            &[
                ("allow", Str),
                ("links", Str),
                ("persistent", Str),
                ("reset", Str),
                ("ignore", Str),
                ("log", Str),
            ],
            Int,
        ),
        external(
            "ini_limits",
            &[("links", Int), ("persistent", Int), ("reset", Int)],
            Int,
        ),
        external("ini_integer", &[("index", Int)], Int),
        external("ini_value", &[("index", Int), ("startup", Int)], Str),
        external("ini_change", &[("index", Int), ("value", NullableStr)], Int),
    ];
    out.extend(super::ini_accessors::declarations());
    let values: Vec<String> = SETTINGS
        .iter()
        .map(|(name, default)| {
            let configured = overrides
                .iter()
                .rev()
                .find(|(key, _)| key.as_str() == *name)
                .map_or(*default, |(_, v)| v.as_str());
            match configured.to_ascii_lowercase().as_str() {
                "on" | "yes" | "true" => "1".to_owned(),
                "off" | "no" | "false" | "none" | "null" => String::new(),
                _ => configured.to_owned(),
            }
        })
        .collect();
    out.push(s_expr(native(
        "ini_boot",
        values.iter().map(|s| e_str(s)).collect(),
    )));
    let quantities = values[1..4]
        .iter()
        .map(|value| e_int(crate::opcache::directives::parse_ini_quantity(value).0))
        .collect();
    out.push(s_expr(native("ini_limits", quantities)));
    out
}

/// Routes linked programs through the pgsql accessors once every SAPI has declared its INI functions.
pub(crate) fn route(mut program: Program, inventory: &mut PreludeInventory) -> Program {
    let mut original = Vec::new();
    for stmt in &mut program {
        let StmtKind::FunctionDecl { name, .. } = &stmt.kind else {
            continue;
        };
        if !inventory
            .groups
            .values()
            .any(|group| group.functions.contains(name))
        {
            continue;
        }
        let name = name.clone();
        if name == "ini_get_all" {
            let mut fallback = stmt.clone();
            if let StmtKind::FunctionDecl { name, .. } = &mut fallback.kind {
                *name = "__elephc_pg_other_ini_all".into();
            }
            original.push(fallback);
        }
        let StmtKind::FunctionDecl { body, .. } = &mut stmt.kind else {
            continue;
        };
        if name == "ini_get_all" {
            *body = vec![
                when(
                    e_binop(e_var("extension"), BinOp::StrictEq, e_str("pgsql")),
                    vec![s_return(e_call(
                        "__elephc_pg_ini_all",
                        vec![e_var("details")],
                    ))],
                ),
                s_assign(
                    "_other",
                    e_call(
                        "__elephc_pg_other_ini_all",
                        vec![e_var("extension"), e_var("details")],
                    ),
                ),
                when(
                    e_binop(
                        e_binop(e_var("extension"), BinOp::StrictNotEq, e_null()),
                        BinOp::Or,
                        e_not(e_call("is_array", vec![e_var("_other")])),
                    ),
                    vec![s_return(e_var("_other"))],
                ),
                s_assign(
                    "_combined",
                    e_call(
                        "array_merge",
                        vec![
                            e_var("_other"),
                            e_call("__elephc_pg_ini_all", vec![e_var("details")]),
                        ],
                    ),
                ),
                // php's `ini_key_compare()` ignores case, as `shared_ini_prelude::all_result` does.
                s_expr(e_call("ksort", vec![
                    e_var("_combined"),
                    e_binop(e_const("SORT_STRING"), BinOp::BitOr, e_const("SORT_FLAG_CASE")),
                ])),
                s_return(e_var("_combined")),
            ];
        } else {
            let handled = match name.as_str() {
                "ini_get" => vec![s_return(native(
                    "ini_value",
                    vec![e_var("_pg_ini"), e_int(0)],
                ))],
                "ini_set" => vec![s_return(e_call(
                    "__elephc_pg_ini_set",
                    vec![e_var("_pg_ini"), e_var("value")],
                ))],
                "ini_restore" => vec![
                    s_expr(native("ini_change", vec![e_var("_pg_ini"), e_null()])),
                    s_return_void(),
                ],
                _ => continue,
            };
            body.splice(
                0..0,
                [
                    s_assign(
                        "_pg_ini",
                        e_call("__elephc_pg_ini_index", vec![e_var("option")]),
                    ),
                    when(e_binop(e_var("_pg_ini"), BinOp::GtEq, e_int(0)), handled),
                ],
            );
        }
    }
    inventory.record_program("pgsql", &original);
    program.extend(original);
    program
}
