//! Purpose:
//! AST-built `DateTime(Immutable)::__serialize()` method.
//!
//! Called from:
//! - DateTime and DateTimeImmutable declaration injection.
//!
//! Key details:
//! - php serializes the object's own properties first (a subclass's declared and dynamic ones,
//!   mangled keys included), then `["date" => "Y-m-d H:i:s.u", "timezone_type" => 1|2|3,
//!   "timezone" => name]` (type 1 for an offset zone, 2 for an abbreviation, 3 for an
//!   identifier, measured with `php -n` 8.5). The private backing slots are not properties php
//!   has, so they are left out of the first part.
//! - `__unserialize()` lives in `basics.rs` (`datetime_unserialize`): it takes that shape and
//!   also elephc's own backing properties (`timestamp`, `timezone_name`, `microsecond`, plain or
//!   mangled), which is what `(array) $date` yields here: symfony/clock's
//!   `DatePoint::__construct()` ends with `$this->__unserialize((array) $now)`, and without the
//!   method the whole class was interpreted. The leftover properties it restores are exactly the
//!   ones this method writes first.

use super::*;
use crate::parser::ast::{BinOp, CastType};
use crate::synthetic_class::{
    e_array, e_binop, e_call, e_cast, e_method_call, e_str, e_this_prop, e_var, s_array_assign,
    s_assign, s_continue, s_foreach, s_if,
};

fn array_mixed() -> TypeExpr {
    TypeExpr::Array(Box::new(TypeExpr::Named(Name::unqualified("mixed"))))
}

/// `__serialize(): array` -- the object's own properties, then php 8.2's three-entry shape.
pub(super) fn datetime_serialize(class_name: &str) -> ClassMethod {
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
            // An abbreviation zone (`CET`, `CEST`) is timelib type 2; only an identifier is 3.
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
    let mut is_backing = None;
    for property in ["timestamp", "timezone_name", "microsecond", "__elephc_fixed_zone"] {
        let test = e_binop(
            e_var("key"),
            BinOp::StrictEq,
            e_str(&format!("\0{class_name}\0{property}")),
        );
        is_backing = Some(match is_backing {
            Some(previous) => e_binop(previous, BinOp::Or, test),
            None => test,
        });
    }
    let statements = vec![
        s_assign("out", e_array(Vec::new())),
        s_foreach(
            e_cast(CastType::Array, crate::synthetic_class::e_this()),
            Some("key"),
            "value",
            vec![
                s_if(
                    is_backing.expect("backing slots are listed"),
                    vec![s_continue(1)],
                    Vec::new(),
                    None,
                ),
                s_array_assign("out", e_var("key"), e_var("value")),
            ],
        ),
        s_array_assign(
            "out",
            e_str("date"),
            e_method_call(crate::synthetic_class::e_this(), "format", vec![e_str("Y-m-d H:i:s.u")]),
        ),
        s_array_assign("out", e_str("timezone_type"), zone_type),
        s_array_assign("out", e_str("timezone"), zone),
        return_expr(e_var("out")),
    ];
    method("__serialize", Vec::new(), Some(array_mixed()), statements)
}
