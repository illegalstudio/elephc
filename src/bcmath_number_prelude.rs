//! Purpose:
//! Declares php 8.4's `BcMath\Number` class over the `bc*` functions, and the two static helpers
//! the binary-operator lowering calls for its operator overloads.
//!
//! Called from:
//! - `crate::backend_gap_prelude::inject_if_used`, when the program names `BcMath\Number` and
//!   declares no class of that name itself.
//! - `crate::types::checker::inference::ops` and `crate::ir_lower::expr::bcmath_number_ops`, which
//!   route `+ - * / % **` and the comparisons on a `Number` operand to `__elephc_arith()` and
//!   `__elephc_compare()`.
//!
//! Key details:
//! - A `Number` is its decimal string and that string's fractional digit count, both `readonly`.
//!   Every operation computes through the matching `bc*` function at an explicit scale, then builds
//!   a new `Number` from the result, so the scale of the result is the digit count of what bcmath
//!   returned.
//! - The default result scales are php's: the larger operand scale for `add`/`sub`/`mod`/`compare`,
//!   their sum for `mul`, `scale * exponent` for a non-negative `pow`, and for `div`, `sqrt` and a
//!   negative `pow` ten extra digits with the trailing zeros dropped again, never below this
//!   number's own scale (`10/4` is `2.5`, `10.0/2` is `5.0`, `3/0.3` is `10`).
//! - Operator operands follow php's conversions: an int or a well-formed numeric string becomes a
//!   `Number`, a float is truncated to an int, anything else is `TypeError: Unsupported operand
//!   types`. A comparison whose operand cannot be converted is uncomparable, which php answers
//!   with 1, so `<` and `==` are false against it.
//! - Not modelled: `RoundingMode` (no such enum exists here, `round()` takes php's integer
//!   `PHP_ROUND_*` modes), the float-to-int precision-loss deprecation of an operator operand, and
//!   the `false` a zero `Number` casts to.
//! - The declarations are BUILT, never parsed.

use crate::parser::ast::{
    BinOp, Expr, ExprKind, StaticReceiver,
};

/// The class this prelude declares, as php spells it.
pub(crate) const NUMBER_CLASS: &str = "BcMath\\Number";
/// The static helper the lowering calls for `+ - * / % **` with a `Number` operand.
pub(crate) const ARITH_HELPER: &str = "__elephc_arith";
/// The static helper the lowering calls for a comparison with a `Number` operand.
pub(crate) const COMPARE_HELPER: &str = "__elephc_compare";

/// Root-anchored spelling of the class, for the names the declarations spell.
const NUMBER_FQ: &str = "\\BcMath\\Number";

thread_local! {
    /// The operations the checker typed as a `Number` overload (`CheckResult::bcmath_operator_sites`),
    /// published for one program-lowering invocation. The lowering asks this instead of re-deriving
    /// the operand types, so the two cannot disagree about which `+` is a call.
    static OPERATOR_SITES: std::cell::RefCell<crate::fast_hash::FastSet<crate::span::Span>> =
        std::cell::RefCell::new(crate::fast_hash::FastSet::default());
}

/// Restores the enclosing lowering invocation's operator sites on drop.
pub(crate) struct OperatorSitesGuard {
    previous: crate::fast_hash::FastSet<crate::span::Span>,
}

impl Drop for OperatorSitesGuard {
    fn drop(&mut self) {
        let previous = std::mem::take(&mut self.previous);
        OPERATOR_SITES.with(|sites| *sites.borrow_mut() = previous);
    }
}

/// Publishes the checker's `Number` operator sites for one program-lowering invocation.
pub(crate) fn set_operator_sites(
    sites: crate::fast_hash::FastSet<crate::span::Span>,
) -> OperatorSitesGuard {
    let previous = OPERATOR_SITES.with(|set| std::mem::replace(&mut *set.borrow_mut(), sites));
    OperatorSitesGuard { previous }
}

/// Whether the checker typed the operation at `span` as a `Number` overload.
pub(crate) fn is_operator_site(span: crate::span::Span) -> bool {
    OPERATOR_SITES.with(|sites| sites.borrow().contains(&span))
}

/// The operator a binary arithmetic `BinOp` names in php's messages, when `Number` overloads it.
pub(crate) fn arith_operator_symbol(op: &BinOp) -> Option<&'static str> {
    Some(match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Pow => "**",
        _ => return None,
    })
}

/// The expression php evaluates for `-value` on a `Number`: a multiplication by `-1`, whose scale is
/// the operand's (`-$n` of `1.52` is `-1.52`).
pub(crate) fn negated_number_expr(value: &Expr, span: crate::span::Span) -> Expr {
    overloaded_binary_expr(
        value,
        &BinOp::Mul,
        &Expr::new(ExprKind::IntLiteral(-1), crate::span::Span::dummy()),
        span,
    )
    .expect("multiplication is overloaded")
}

/// The expression php evaluates for `left <op> right` with a `Number` operand: a call to one of the
/// static helpers, compared against zero for an ordering. php orders `a > b` as `b < a`, which is
/// what keeps an uncomparable operand false both ways.
pub(crate) fn overloaded_binary_expr(left: &Expr, op: &BinOp, right: &Expr, span: crate::span::Span) -> Option<Expr> {
    let call = |method_name: &str, args: Vec<Expr>| {
        Expr::new(
            ExprKind::StaticMethodCall {
                receiver: StaticReceiver::Named(crate::synthetic_class::class_name(NUMBER_FQ)),
                method: method_name.to_string(),
                args,
            },
            span,
        )
    };
    if let Some(symbol) = arith_operator_symbol(op) {
        return Some(call(
            ARITH_HELPER,
            vec![Expr::new(ExprKind::StringLiteral(symbol.to_string()), span), left.clone(), right.clone()],
        ));
    }
    let compare = |a: &Expr, b: &Expr| call(COMPARE_HELPER, vec![a.clone(), b.clone()]);
    // The comparison against zero is a plain int comparison, and it must not carry the overloaded
    // operation's span: the lowering would take it for that operation again.
    let zero = Expr::new(ExprKind::IntLiteral(0), crate::span::Span::dummy());
    let against_zero = |value: Expr, op: BinOp| {
        Expr::new(
            ExprKind::BinaryOp { left: Box::new(value), op, right: Box::new(zero.clone()) },
            crate::span::Span::dummy(),
        )
    };
    Some(match op {
        BinOp::Spaceship => compare(left, right),
        BinOp::Lt => against_zero(compare(left, right), BinOp::Lt),
        BinOp::LtEq => against_zero(compare(left, right), BinOp::LtEq),
        BinOp::Gt => against_zero(compare(right, left), BinOp::Lt),
        BinOp::GtEq => against_zero(compare(right, left), BinOp::LtEq),
        BinOp::Eq => against_zero(compare(left, right), BinOp::StrictEq),
        BinOp::NotEq => against_zero(compare(left, right), BinOp::StrictNotEq),
        _ => return None,
    })
}
