//! Purpose:
//! Builds the internal comparator behind the `$flags` argument of `sort()`, `rsort()`,
//! `asort()` and `arsort()`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays::sort_flags`, the first time a flagged sort
//!   is emitted.
//!
//! Key details:
//! - The comparator is ordinary compiled PHP, so casts run `__toString()`, raise PHP's
//!   warnings and errors, and clean up exactly as they do in user code.
//! - It is emitted only for programs that lower a flagged sort, including the descriptor
//!   wrappers of first-class and runtime callables, which codegen builds after lowering.
//! - The operands are references, so the second one is read after the first is converted, as
//!   PHP does when a `__toString()` writes through it. Each is copied to a local before its
//!   conversion, which keeps the value alive while user code replaces the storage.
//! - `SORT_REGULAR` never reaches it: the backend keeps the native comparison for it.
//! - After a throw the sort runs on with bit 256 set in `$flags`, and no object is converted.

use super::*;
use crate::parser::ast::{BinOp, CastType, Expr, Stmt};
use crate::synthetic_class::*;

/// PHP-level name of the flagged value comparator.
const SORT_FLAG_COMPARATOR: &str = "__elephc_internal_sort_flag_compare";

/// Flag bit the sort runtime adds once a comparison of the running sort has thrown.
const THREW: i64 = 256;

/// Builds the comparator `(mixed &$left, mixed &$right, int $flags): int`.
pub(crate) fn lower_sort_flag_comparator(module: &mut Module) -> Function {
    let signature = FunctionSig {
        params: vec![
            ("left".into(), PhpType::Mixed),
            ("right".into(), PhpType::Mixed),
            ("flags".into(), PhpType::Int),
        ],
        param_type_exprs: vec![Some(t_mixed()), Some(t_mixed()), Some(t_int())],
        param_attributes: vec![Vec::new(); 3],
        defaults: vec![None; 3], return_type: PhpType::Int, declared_return: true,
        by_ref_return: false, ref_params: vec![true, true, false], declared_params: vec![true; 3],
        variadic: None, deprecation: None, is_generator: false,
    };
    let body = comparator_body(&float_castable_classes(module));
    let mut function = super::builtin_wrappers::lower_builtin_callable_body(
        module, SORT_FLAG_COMPARATOR, &signature, false, body,
    );
    function.flags.is_internal = true;
    function.flags.is_synthetic = true;
    function
}

/// Returns the module's internal classes that PHP converts to a float through their own
/// cast handler, such as `GMP` and `SimpleXMLElement`.
fn float_castable_classes(module: &Module) -> Vec<&'static str> {
    let mut names = module
        .class_infos
        .keys()
        .filter_map(|name| elephc_builtin_contract::lookup_class(name))
        .filter(|class| {
            crate::types::object_operators::cast_method(
                class,
                crate::types::object_operators::ObjectCast::Float,
            )
            .is_some()
        })
        .map(|class| class.name)
        .collect::<Vec<_>>();
    names.sort_unstable();
    names.dedup();
    names
}

/// Returns the comparator's statements, following php-src's `php_get_data_compare_func`.
fn comparator_body(castable: &[&str]) -> Vec<Stmt> {
    let mode_is = |mode: i64| e_binop(e_var("mode"), BinOp::StrictEq, e_int(mode));
    let folds_case = || e_binop(e_var("flags"), BinOp::BitAnd, e_int(8));
    let sign = |call: Expr| s_return(e_binop(call, BinOp::Spaceship, e_int(0)));
    let strings = |function: &str| sign(e_call(function, vec![e_var("a"), e_var("b")]));
    let numeric = vec![
        // PHP compares both operands as doubles, two large integers included.
        s_assign("l", e_var("left")),
        // The retry of a comparison whose right operand threw reuses the left number.
        s_if(
            e_binop(e_var("kept_number"), BinOp::StrictEq, e_null()),
            vec![numeric_value("x", "l", castable)],
            Vec::new(),
            Some(vec![s_assign("x", e_var("kept_number"))]),
        ),
        s_assign("kept_number", e_null()),
        s_assign("r", e_var("right")),
        s_try(
            vec![numeric_value("y", "r", castable)],
            vec![(
                vec!["Throwable"],
                Some("error"),
                vec![s_assign("kept_number", e_var("x")), s_throw(e_var("error"))],
            )],
            None,
        ),
        s_return(e_binop(e_var("x"), BinOp::Spaceship, e_var("y"))),
    ];
    // After a throw PHP converts no object: one reads as the empty string, except the left
    // operand of the comparison that threw, whose string PHP already had.
    let unconverted = |source: &str, object: Expr| {
        e_ternary(
            e_call("is_object", vec![e_var(source)]),
            object,
            e_cast(CastType::String, e_var(source)),
        )
    };
    let after_throw = vec![
        s_assign("l", e_var("left")),
        s_assign("a", unconverted("l", e_var("kept"))),
        s_assign("kept", e_str("")),
        s_assign("r", e_var("right")),
        s_assign("b", unconverted("r", e_str(""))),
    ];
    // `kept` is set only when the right operand throws, so only the retry of that comparison
    // reads it, whatever sorts ran inside the conversion.
    let convert = vec![
        s_assign("l", e_var("left")),
        s_assign("a", e_cast(CastType::String, e_var("l"))),
        s_assign("r", e_var("right")),
        s_try(
            vec![s_assign("b", e_cast(CastType::String, e_var("r")))],
            vec![(
                vec!["Throwable"],
                Some("error"),
                vec![s_assign("kept", e_var("a")), s_throw(e_var("error"))],
            )],
            None,
        ),
    ];
    vec![
        s_static("kept", e_str("")),
        s_static("kept_number", e_null()),
        s_assign("mode", e_binop(e_var("flags"), BinOp::BitAnd, e_int(!(8 | THREW)))),
        s_if(mode_is(1), numeric, Vec::new(), None),
        s_if(e_binop(e_var("flags"), BinOp::BitAnd, e_int(THREW)), after_throw, Vec::new(), Some(convert)),
        s_if(mode_is(5), vec![strings("strcoll")], Vec::new(), None),
        s_if(mode_is(6), vec![
            s_if(folds_case(), vec![strings("strnatcasecmp")], Vec::new(), None),
            strings("strnatcmp"),
        ], Vec::new(), None),
        s_if(folds_case(), vec![strings("strcasecmp")], Vec::new(), None),
        strings("strcmp"),
    ]
}

/// Assigns `target` the double `SORT_NUMERIC` compares for the operand in `source`.
///
/// PHP casts an object without a numeric cast handler to 1.0 with a warning, which elephc's
/// own `(float)` cast of a boxed object does not do yet. The `castable` classes keep their
/// own conversion.
fn numeric_value(target: &str, source: &str, castable: &[&str]) -> Stmt {
    let message = e_binop(
        e_binop(e_str("Object of class "), BinOp::Concat, e_call("get_class", vec![e_var(source)])),
        BinOp::Concat,
        e_str(" could not be converted to float"),
    );
    let plain_object = castable.iter().fold(
        e_call("is_object", vec![e_var(source)]),
        |condition, class| {
            let other = e_not(e_instance_of(e_var(source), class));
            e_binop(condition, BinOp::And, other)
        },
    );
    s_if(
        plain_object,
        vec![
            s_expr(e_call("__elephc_builtin_warning", vec![message])),
            s_assign(target, e_float(1.0)),
        ],
        Vec::new(),
        Some(vec![s_assign(target, e_cast(CastType::Float, e_var(source)))]),
    )
}
