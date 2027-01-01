//! Purpose:
//! Describes where a compiled `define()` keeps its value and how a read types it.
//!
//! Called from:
//! - `crate::types::checker::schema::property_default_selectors` classifies every constant.
//! - `crate::builtins::system::define` records the type reads load the cell at.
//! - `crate::codegen_support::prescan` keeps such a constant a reference inside another one.
//! - `crate::ir_lower::expr::constants` picks the read each constant needs.
//!
//! Key details:
//! - `define()` evaluates its value once. A value that calls a function or reads a variable must
//!   be read back from the cell the call filled, never evaluated again at the read.
//! - The cell is always a boxed `Mixed`; the recorded type only says what a read may unbox to.

use crate::parser::ast::{BinOp, Expr, ExprKind, StaticReceiver};
use crate::types::PhpType;

/// Where the reads of one `define()`d constant take its value from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefineStorage {
    /// Every call stores the same literal expression: a read may evaluate it in place.
    Inline,
    /// One runtime value: a read loads the cell and unboxes it to the checked type.
    Cell,
    /// Several calls store different values: a read loads the boxed cell as `mixed`.
    MixedCell,
}

/// Returns whether evaluating `value` again gives the value `define()` stored.
pub(crate) fn is_repeatable_value(value: &ExprKind) -> bool {
    let repeatable = |expr: &Expr| is_repeatable_value(&expr.kind);
    match value {
        ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_)
        | ExprKind::BoolLiteral(_) | ExprKind::Null | ExprKind::ConstRef(_)
        | ExprKind::MagicConstant(_) => true,
        ExprKind::ScopedConstantAccess { receiver, .. } => {
            // `self`, `parent` and `static` name another class where the constant is read.
            matches!(receiver, StaticReceiver::Named(_))
        }
        // The name resolver's marker around a deprecated constant read reports once, at the call.
        ExprKind::FunctionCall { name, args } => {
            crate::names::php_symbol_key(name.as_str().trim_start_matches('\\'))
                == "__elephc_builtin_deprecated"
                && args.iter().all(repeatable)
        }
        ExprKind::Negate(value) | ExprKind::Not(value) | ExprKind::BitNot(value)
        | ExprKind::Cast { expr: value, .. } => repeatable(value),
        ExprKind::BinaryOp { left, right, .. } => repeatable(left) && repeatable(right),
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            repeatable(value) && repeatable(default)
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            repeatable(condition) && repeatable(then_expr) && repeatable(else_expr)
        }
        ExprKind::ArrayAccess { array, index } => repeatable(array) && repeatable(index),
        ExprKind::ArrayLiteral(items) => items.iter().all(repeatable),
        ExprKind::ArrayLiteralAssoc(items) => {
            items.iter().all(|(key, value)| repeatable(key) && repeatable(value))
        }
        ExprKind::ArrayLiteralMixed(items) => items.iter().all(|item| {
            !matches!(
                item,
                crate::parser::ast::ArrayEntry::Reference(_)
                    | crate::parser::ast::ArrayEntry::KeyReference(_, _)
            ) && item.exprs().all(repeatable)
        }),
        _ => false,
    }
}

/// Returns the type a read of a cell-backed constant unboxes to.
///
/// Container elements widen to `mixed`, the one element contract that reads every runtime
/// layout. An `int` that arithmetic or a variable produced stays boxed, because PHP turns an
/// overflowing `int` into a `float` the static type does not show.
pub fn cell_read_type(value: &ExprKind, checked: &PhpType) -> PhpType {
    match checked {
        PhpType::Str | PhpType::Float | PhpType::Bool => checked.clone(),
        PhpType::Int if !may_overflow(value) => PhpType::Int,
        PhpType::Array(_) => PhpType::Array(Box::new(PhpType::Mixed)),
        PhpType::AssocArray { key, .. } => PhpType::AssocArray {
            key: key.clone(),
            value: Box::new(PhpType::Mixed),
        },
        PhpType::Object(_) => checked.clone(),
        _ => PhpType::Mixed,
    }
}

/// Returns whether an `int`-typed expression can hold an overflowed `float` at run time.
fn may_overflow(value: &ExprKind) -> bool {
    match value {
        ExprKind::IntLiteral(_) | ExprKind::Cast { .. } | ExprKind::FunctionCall { .. } => false,
        ExprKind::BinaryOp { left, op, right } => {
            !matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Mod)
                || may_overflow(&left.kind)
                || may_overflow(&right.kind)
        }
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            may_overflow(&then_expr.kind) || may_overflow(&else_expr.kind)
        }
        _ => true,
    }
}
