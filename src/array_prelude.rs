//! Purpose:
//! Injects PHP-level array helpers that are implemented as compiler preludes.
//!
//! Called from:
//! - `crate::pipeline::compile()` through `inject_if_used`.
//!
//! Key details:
//! - `array_change_key_case` preserves integer keys and folds string keys with
//!   `strtolower`/`strtoupper`; duplicate folded keys keep the first position with the
//!   last value, matching PHP's `zend_symtable_update`.
//! - PHP 8.6 validates `$case` with a `ValueError`; earlier profiles treat any non-zero
//!   value as `CASE_UPPER`, matching PHP 8.5.

use crate::parser::ast::{BinOp, Program, TypeExpr};
use crate::synthetic_class::{
    e_array, e_binop, e_bool, e_call, e_const, e_int, e_new_fq, e_str, e_ternary, e_var, function,
    s_array_assign, s_assign, s_foreach, s_if, s_return, s_throw, t_array, t_mixed,
};

/// Returns the `array_change_key_case` prelude declaration.
pub(crate) fn array_change_key_case_declarations() -> Program {
    let validate_case = s_if(
        e_binop(
            e_bool(
                crate::codegen_support::compile_php_version()
                    >= crate::php_version::PhpVersion::Php86,
            ),
            BinOp::And,
            e_binop(
                e_binop(e_var("case"), BinOp::StrictNotEq, e_int(0)),
                BinOp::And,
                e_binop(e_var("case"), BinOp::StrictNotEq, e_int(1)),
            ),
        ),
        vec![s_throw(e_new_fq(
            "\\ValueError",
            vec![e_str(
                "array_change_key_case(): Argument #2 ($case) must be either CASE_LOWER or CASE_UPPER",
            )],
        ))],
        vec![],
        None,
    );
    let body = vec![
        validate_case,
        s_assign(
            "upper",
            e_binop(e_var("case"), BinOp::StrictNotEq, e_int(0)),
        ),
        s_assign("result", e_array(vec![])),
        s_foreach(
            e_var("array"),
            Some("key"),
            "value",
            vec![
                s_assign("newKey", e_var("key")),
                s_if(
                    e_call("\\is_string", vec![e_var("key")]),
                    vec![s_assign(
                        "newKey",
                        e_ternary(
                            e_var("upper"),
                            e_call("\\strtoupper", vec![e_var("key")]),
                            e_call("\\strtolower", vec![e_var("key")]),
                        ),
                    )],
                    vec![],
                    None,
                ),
                s_array_assign("result", e_var("newKey"), e_var("value")),
            ],
        ),
        s_return(e_var("result")),
    ];
    vec![function("array_change_key_case")
        .param("array", t_array())
        .param_default("case", TypeExpr::Int, e_const("CASE_LOWER"))
        .returns(t_mixed())
        .body(body)
        .build()]
}

/// Prepends the array prelude when the program references `array_change_key_case`.
pub fn inject_if_used(
    program: Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    let usage = crate::prelude_prune::usage::collect(&program);
    if !usage.references("array_change_key_case")
        && !usage.literals.contains("array_change_key_case")
    {
        return program;
    }
    let mut declarations = array_change_key_case_declarations();
    inventory.record_program("array_change_key_case", &declarations);
    declarations.extend(program);
    declarations
}
