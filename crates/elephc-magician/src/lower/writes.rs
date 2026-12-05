//! Purpose:
//! Converts source-level write operands to Magician's statement IR.
//!
//! Called from:
//! - AST-to-EvalIR lowering for runtime writes.
//!
//! Key details:
//! - Static and computed receivers retain the same interpreter write forms.
//! - A reference bind picks its statement family from the target's storage shape.

use std::sync::atomic::{AtomicUsize, Ordering};

use elephc_chopper::syntax::parser::ast::{Expr, RuntimeWrite};

use crate::{
    errors::EvalParseError,
    eval_ir::{EvalBinOp, EvalConst, EvalExpr, EvalStmt},
};

use super::{Scope, lower_bin_op, lower_expression};

/// Lowers a source mutation without applying native assignment rewrites.
pub(super) fn lower_write(
    scope: &Scope<'_>,
    target: Expr,
    write: RuntimeWrite,
    statements: &mut Vec<EvalStmt>,
) -> Option<()> {
    let target = lower_expression(scope, target)?;
    let stmt = match write {
        RuntimeWrite::NullCoalesce(default) => EvalStmt::Expr(EvalExpr::NullCoalesceAssign {
            target: Box::new(target),
            default: Box::new(lower_expression(scope, default)?),
        }),
        RuntimeWrite::Assign { op, value } => {
            let op = match op {
                Some(op) => Some(lower_bin_op(op)?),
                None => None,
            };
            let value = lower_expression(scope, value)?;
            match target {
                // Elements of `$GLOBALS` are global variables: only the expression path writes
                // through to them (a `DimensionWrite` would write a local array).
                target if is_globals_rooted(&target) && !matches!(&target, EvalExpr::ArrayGet { array, .. } if matches!(**array, EvalExpr::LoadVar(_)) && op.is_none()) => {
                    EvalStmt::Expr(match op {
                        None => EvalExpr::Assign { target: Box::new(target), value: Box::new(value) },
                        Some(op) => EvalExpr::CompoundAssign { target: Box::new(target), op, value: Box::new(value) },
                    })
                }
                EvalExpr::DynamicVar(_) => EvalStmt::Expr(match op {
                    None => EvalExpr::Assign { target: Box::new(target), value: Box::new(value) },
                    Some(op) => EvalExpr::CompoundAssign { target: Box::new(target), op, value: Box::new(value) },
                }),
                EvalExpr::ArrayGet { array, index } if op.is_none() && matches!(*array, EvalExpr::LoadVar(_)) => {
                    let EvalExpr::LoadVar(name) = *array else { unreachable!() };
                    EvalStmt::ArraySetVar { name, index: *index, value }
                }
                EvalExpr::ArrayAppendSlot { target: base } => match op {
                    None => EvalStmt::Expr(EvalExpr::ArrayAppendAssign { target: base, value: Box::new(value) }),
                    Some(_) => return None,
                },
                target => property_assignment_stmt(target, op, value).ok()?,
            }
        }
        RuntimeWrite::Append(value) => {
            let value = lower_expression(scope, value)?;
            match target {
                target if is_globals_rooted(&target) => {
                    EvalStmt::Expr(EvalExpr::ArrayAppendAssign { target: Box::new(target), value: Box::new(value) })
                }
                EvalExpr::LoadVar(name) => EvalStmt::ArrayAppendVar { name, value },
                _ => property_array_append_stmt(target, value).ok()?,
            }
        }
        RuntimeWrite::BindReference(source) => {
            let source = lower_expression(scope, source)?;
            return reference_bind_statements(target, source, statements);
        }
        RuntimeWrite::IncDec { increment, .. } => match property_inc_dec_stmt(target.clone(), increment) {
            Ok(stmt) => stmt,
            // An element or any other lvalue updates in place like a compound assignment.
            Err(_) => EvalStmt::Expr(inc_dec_update(target, increment)),
        },
    };
    statements.push(stmt);
    Some(())
}

/// Returns whether an element chain is rooted in `$GLOBALS`.
fn is_globals_rooted(expr: &EvalExpr) -> bool {
    let mut root = expr;
    while let EvalExpr::ArrayGet { array, .. } = root {
        root = array;
    }
    !std::ptr::eq(root, expr) && matches!(root, EvalExpr::LoadVar(name) if name == "GLOBALS")
}

/// `++`/`--` on an lvalue with no dedicated statement: a compound update by one.
fn inc_dec_update(target: EvalExpr, increment: bool) -> EvalExpr {
    EvalExpr::CompoundAssign {
        target: Box::new(target),
        op: if increment { EvalBinOp::Add } else { EvalBinOp::Sub },
        value: Box::new(EvalExpr::Const(EvalConst::Int(1))),
    }
}

/// Returns a scope name for one hidden reference binding.
///
/// The leading NUL byte cannot appear in a PHP variable name, so the binding stays invisible to
/// user code, like the property aliases the interpreter keeps out of the visible scope.
fn next_reference_binding_name() -> String {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    format!("\0elephc_reference_source:{}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Lowers one `TARGET = &SOURCE` into the statement family that binds it.
///
/// Each target family has its own statement because each resolves its source differently: an
/// element writes through `ArrayReferenceBind`, a plain name aliases symmetrically through
/// `ReferenceAssign`, and a property identifies its source by scope NAME, so a source that is not
/// already a name is bound to a hidden one first.
fn reference_bind_statements(target: EvalExpr, source: EvalExpr, statements: &mut Vec<EvalStmt>) -> Option<()> {
    match target {
        EvalExpr::ArrayAppendSlot { target } => {
            statements.push(EvalStmt::ArrayAppendReferenceBind { target: *target, source });
        }
        target @ EvalExpr::ArrayGet { .. } => {
            statements.push(EvalStmt::Expr(EvalExpr::ReferenceBind {
                target: Box::new(target),
                source: Box::new(source),
            }));
        }
        EvalExpr::LoadVar(name) => statements.push(match source {
            EvalExpr::LoadVar(source) => EvalStmt::ReferenceAssign { target: name, source },
            source => EvalStmt::VarReferenceBind { target: name, source },
        }),
        target => {
            let source = match source {
                EvalExpr::LoadVar(name) => name,
                source => {
                    let alias = next_reference_binding_name();
                    statements.push(EvalStmt::VarReferenceBind { target: alias.clone(), source });
                    alias
                }
            };
            let hidden = source.starts_with('\0').then(|| source.clone());
            statements.push(property_reference_bind_stmt(target, source).ok()?);
            // The hidden name only carried the source to the bind; dropping it releases its
            // reference like php's temporary instead of keeping the value alive to scope end.
            statements.extend(hidden.map(|name| EvalStmt::UnsetVar { name }));
        }
    }
    Some(())
}

/// Lowers a write used where a value is wanted, as in `return $this->rules[] = $r;`.
pub(super) fn lower_write_expression(
    scope: &Scope<'_>,
    target: Expr,
    write: RuntimeWrite,
) -> Option<EvalExpr> {
    let target = lower_expression(scope, target)?;
    let is_property = matches!(target, EvalExpr::PropertyGet { .. } | EvalExpr::DynamicPropertyGet { .. });
    Some(match write {
        RuntimeWrite::NullCoalesce(default) => EvalExpr::NullCoalesceAssign {
            target: Box::new(target),
            default: Box::new(lower_expression(scope, default)?),
        },
        RuntimeWrite::Assign { op: None, value } => {
            let value = Box::new(lower_expression(scope, value)?);
            match target {
                EvalExpr::ArrayAppendSlot { target } => EvalExpr::ArrayAppendAssign { target, value },
                target => EvalExpr::Assign { target: Box::new(target), value },
            }
        }
        RuntimeWrite::Assign { op: Some(op), value } => {
            let (op, value) = (lower_bin_op(op)?, Box::new(lower_expression(scope, value)?));
            match target {
                EvalExpr::PropertyGet { object, property } => EvalExpr::PropertyCompoundAssign {
                    object, property: Box::new(EvalExpr::Const(EvalConst::String(property))), dynamic: false, op, value,
                },
                EvalExpr::DynamicPropertyGet { object, property } => EvalExpr::PropertyCompoundAssign {
                    object, property, dynamic: true, op, value,
                },
                EvalExpr::ArrayAppendSlot { .. } => return None,
                target => EvalExpr::CompoundAssign { target: Box::new(target), op, value },
            }
        }
        RuntimeWrite::Append(value) => EvalExpr::ArrayAppendAssign {
            target: Box::new(target),
            value: Box::new(lower_expression(scope, value)?),
        },
        RuntimeWrite::IncDec { increment, prefix } => match target {
            EvalExpr::PropertyGet { object, property } => EvalExpr::PropertyIncDec {
                object, property: Box::new(EvalExpr::Const(EvalConst::String(property))), dynamic: false, increment, prefix,
            },
            EvalExpr::DynamicPropertyGet { object, property } => EvalExpr::PropertyIncDec {
                object, property, dynamic: true, increment, prefix,
            },
            EvalExpr::ArrayAppendSlot { .. } => return None,
            target if prefix => inc_dec_update(target, increment),
            target => EvalExpr::PostfixIncDec { target: Box::new(target), increment },
        },
        // `TARGET = &SOURCE` as a value: the bound value as a copy, not a second alias.
        RuntimeWrite::BindReference(source) if !matches!(target, EvalExpr::ArrayAppendSlot { .. }) => {
            let _ = is_property;
            EvalExpr::ReferenceBind { target: Box::new(target), source: Box::new(lower_expression(scope, source)?) }
        }
        RuntimeWrite::BindReference(_) => return None,
    })
}

/// Lowers a simple or compound assignment to a member or a dimension.
pub(crate) fn property_assignment_stmt(
    target: EvalExpr,
    op: Option<EvalBinOp>,
    value: EvalExpr,
) -> Result<EvalStmt, EvalParseError> {
    let value = match op {
        Some(op) if matches!(target, EvalExpr::StaticPropertyGet { .. }
            | EvalExpr::DynamicStaticPropertyGet { .. }
            | EvalExpr::DynamicStaticPropertyNameGet { .. }) => EvalExpr::Binary {
            op,
            left: Box::new(target.clone()),
            right: Box::new(value),
        },
        _ => value,
    };
    Ok(match (target, op) {
        (EvalExpr::ArrayGet { array, index }, op) => return property_array_set_stmt(*array, *index, op, value),
        (EvalExpr::PropertyGet { object, property }, None) => EvalStmt::PropertySet {
            object: *object, property, value,
        },
        (EvalExpr::PropertyGet { object, property }, Some(op)) => EvalStmt::PropertyCompoundAssign {
            object: *object, property, op, value,
        },
        (EvalExpr::DynamicPropertyGet { object, property }, None) => EvalStmt::DynamicPropertySet {
            object: *object, property: *property, value,
        },
        (EvalExpr::DynamicPropertyGet { object, property }, Some(op)) => EvalStmt::DynamicPropertyCompoundAssign {
            object: *object, property: *property, op, value,
        },
        (EvalExpr::StaticPropertyGet { class_name, property }, _) => EvalStmt::StaticPropertySet {
            class_name, property, value,
        },
        (EvalExpr::DynamicStaticPropertyGet { class_name, property }, _) => EvalStmt::DynamicStaticPropertySet {
            class_name: *class_name, property, value,
        },
        (EvalExpr::DynamicStaticPropertyNameGet { class_name, property }, _) => EvalStmt::DynamicStaticPropertyNameSet {
            class_name: *class_name, property: *property, value,
        },
        _ => return Err(EvalParseError::UnexpectedToken),
    })
}

/// Builds a property by-reference binding statement from a parsed property target.
pub(crate) fn property_reference_bind_stmt(
    target: EvalExpr,
    source: String,
) -> Result<EvalStmt, EvalParseError> {
    match target {
        EvalExpr::PropertyGet { object, property } => Ok(EvalStmt::PropertyReferenceBind {
            object: *object,
            property,
            source,
        }),
        EvalExpr::DynamicPropertyGet { object, property } => {
            Ok(EvalStmt::DynamicPropertyReferenceBind {
                object: *object,
                property: *property,
                source,
            })
        }
        EvalExpr::StaticPropertyGet { class_name, property } => Ok(EvalStmt::StaticPropertyReferenceBind {
            class_name, property, source,
        }),
        EvalExpr::DynamicStaticPropertyGet {
            class_name,
            property,
        } => Ok(EvalStmt::DynamicStaticPropertyReferenceBind {
            class_name: *class_name,
            property,
            source,
        }),
        EvalExpr::DynamicStaticPropertyNameGet {
            class_name,
            property,
        } => Ok(EvalStmt::DynamicStaticPropertyNameReferenceBind {
            class_name: *class_name,
            property: *property,
            source,
        }),
        _ => Err(EvalParseError::UnexpectedToken),
    }
}

/// Builds an object-property increment/decrement statement from a parsed property target.
pub(crate) fn property_inc_dec_stmt(target: EvalExpr, increment: bool) -> Result<EvalStmt, EvalParseError> {
    match target {
        EvalExpr::PropertyGet { object, property } => Ok(EvalStmt::PropertyIncDec {
            object: *object,
            property,
            increment,
        }),
        EvalExpr::DynamicPropertyGet { object, property } => Ok(EvalStmt::DynamicPropertyIncDec {
            object: *object,
            property: *property,
            increment,
        }),
        EvalExpr::StaticPropertyGet { class_name, property } => Ok(EvalStmt::StaticPropertyIncDec {
            class_name, property, increment,
        }),
        EvalExpr::DynamicStaticPropertyGet {
            class_name,
            property,
        } => Ok(EvalStmt::DynamicStaticPropertyIncDec {
            class_name: *class_name,
            property,
            increment,
        }),
        EvalExpr::DynamicStaticPropertyNameGet {
            class_name,
            property,
        } => Ok(EvalStmt::DynamicStaticPropertyNameIncDec {
            class_name: *class_name,
            property: *property,
            increment,
        }),
        _ => Err(EvalParseError::UnexpectedToken),
    }
}

/// Builds an object-property array append statement from a parsed property target.
pub(crate) fn property_array_append_stmt(target: EvalExpr, value: EvalExpr) -> Result<EvalStmt, EvalParseError> {
    match target {
        EvalExpr::PropertyGet { object, property } => Ok(EvalStmt::PropertyArrayAppend {
            object: *object,
            property,
            value,
        }),
        EvalExpr::DynamicPropertyGet { object, property } => {
            Ok(EvalStmt::DynamicPropertyArrayAppend {
                object: *object,
                property: *property,
                value,
            })
        }
        EvalExpr::StaticPropertyGet { class_name, property } => Ok(EvalStmt::StaticPropertyArrayAppend {
            class_name, property, value,
        }),
        EvalExpr::DynamicStaticPropertyGet {
            class_name,
            property,
        } => Ok(EvalStmt::DynamicStaticPropertyArrayAppend {
            class_name: *class_name,
            property,
            value,
        }),
        EvalExpr::DynamicStaticPropertyNameGet {
            class_name,
            property,
        } => Ok(EvalStmt::DynamicStaticPropertyNameArrayAppend {
            class_name: *class_name,
            property: *property,
            value,
        }),
        array => Ok(EvalStmt::DimensionWrite { array, index: None, op: None, value }),
    }
}

/// Builds an object-property array write statement from a parsed property target.
pub(crate) fn property_array_set_stmt(
    target: EvalExpr,
    index: EvalExpr,
    op: Option<EvalBinOp>,
    value: EvalExpr,
) -> Result<EvalStmt, EvalParseError> {
    match target {
        EvalExpr::PropertyGet { object, property } => Ok(EvalStmt::PropertyArraySet {
            object: *object,
            property,
            index,
            op,
            value,
        }),
        EvalExpr::DynamicPropertyGet { object, property } => Ok(EvalStmt::DynamicPropertyArraySet {
            object: *object,
            property: *property,
            index,
            op,
            value,
        }),
        EvalExpr::StaticPropertyGet { class_name, property } => Ok(EvalStmt::StaticPropertyArraySet {
            class_name, property, index, op, value,
        }),
        EvalExpr::DynamicStaticPropertyGet {
            class_name,
            property,
        } => Ok(EvalStmt::DynamicStaticPropertyArraySet {
            class_name: *class_name,
            property,
            index,
            op,
            value,
        }),
        EvalExpr::DynamicStaticPropertyNameGet {
            class_name,
            property,
        } => Ok(EvalStmt::DynamicStaticPropertyNameArraySet {
            class_name: *class_name,
            property: *property,
            index,
            op,
            value,
        }),
        array => Ok(EvalStmt::DimensionWrite { array, index: Some(index), op, value }),
    }
}
