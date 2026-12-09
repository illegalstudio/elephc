//! Purpose:
//! AST-built `DateTime(Immutable)::__serialize()` method.
//!
//! Called from:
//! - DateTime and DateTimeImmutable declaration injection.
//!
//! Key details:
//! - php 8.2 serializes a date as `["date" => "Y-m-d H:i:s.u", "timezone_type" => 1|3,
//!   "timezone" => name]`; `__serialize()` returns that shape (type 1 for an offset zone, 3 for
//!   an identifier, measured with `php -n` 8.5).
//! - `__unserialize()` lives in `basics.rs` (`datetime_unserialize`): it takes that shape and
//!   also elephc's own backing properties (`timestamp`, `timezone_name`, `microsecond`, plain or
//!   mangled), which is what `(array) $date` yields here: symfony/clock's
//!   `DatePoint::__construct()` ends with `$this->__unserialize((array) $now)`, and without the
//!   method the whole class was interpreted.

use super::*;
use crate::parser::ast::BinOp;
use crate::synthetic_class::{
    e_binop, e_call, e_cast, e_method_call, e_str, e_this, e_this_prop, e_var, s_array_assign,
    s_assign, s_continue, s_foreach, s_if,
};

fn array_mixed() -> TypeExpr {
    TypeExpr::Array(Box::new(TypeExpr::Named(Name::unqualified("mixed"))))
}

/// `__serialize(): array` -- php 8.2's three-entry shape.
pub(super) fn datetime_serialize() -> ClassMethod {
    let zone = e_this_prop("timezone_name");
    let first = e_call("substr", vec![zone.clone(), Expr::new(ExprKind::IntLiteral(0), dummy()), Expr::new(ExprKind::IntLiteral(1), dummy())]);
    let is_offset = e_binop(
        e_binop(first.clone(), BinOp::StrictEq, e_str("+")),
        BinOp::Or,
        e_binop(first, BinOp::StrictEq, e_str("-")),
    );
    let zone_type = Expr::new(
        ExprKind::Ternary {
            condition: Box::new(is_offset),
            then_expr: Box::new(Expr::new(ExprKind::IntLiteral(1), dummy())),
            // An abbreviation zone (`CET`, `EST`) is timelib type 2 and keeps its fixed offset;
            // an identifier is type 3.
            else_expr: Box::new(Expr::new(
                ExprKind::Ternary {
                    condition: Box::new(e_this_prop("__elephc_fixed_zone")),
                    then_expr: Box::new(Expr::new(ExprKind::IntLiteral(2), dummy())),
                    else_expr: Box::new(Expr::new(ExprKind::IntLiteral(3), dummy())),
                },
                dummy(),
            )),
        },
        dummy(),
    );
    let entries = vec![
        (
            e_str("date"),
            e_method_call(crate::synthetic_class::e_this(), "format", vec![e_str("Y-m-d H:i:s.u")]),
        ),
        (e_str("timezone_type"), zone_type),
        (e_str("timezone"), zone),
    ];
    // php appends the object's own properties (a subclass's declared and dynamic ones, with their
    // mangled private/protected keys) after the three date entries. elephc's backing slots are
    // private to `DateTime`/`DateTimeImmutable`, so their mangled keys are the ones to leave out.
    let is_backing_key = e_binop(
        e_call("str_starts_with", vec![e_var("key"), e_str("\0DateTime\0")]),
        BinOp::Or,
        e_call("str_starts_with", vec![e_var("key"), e_str("\0DateTimeImmutable\0")]),
    );
    method(
        "__serialize",
        Vec::new(),
        Some(array_mixed()),
        vec![
            s_assign("out", Expr::new(ExprKind::ArrayLiteralAssoc(entries), dummy())),
            s_foreach(
                e_cast(crate::parser::ast::CastType::Array, e_this()),
                Some("key"),
                "value",
                vec![
                    s_if(
                        e_binop(e_call("is_string", vec![e_var("key")]), BinOp::And, is_backing_key),
                        vec![s_continue(1)],
                        Vec::new(),
                        None,
                    ),
                    s_array_assign("out", e_var("key"), e_var("value")),
                ],
            ),
            return_expr(e_var("out")),
        ],
    )
}
