//! Purpose:
//! Resolves `parent::$property::get()` and `parent::$property::set($value)` written in a
//! property hook, which the parser turns into a call of the parent's hook method.
//!
//! Called from:
//! - `crate::types::checker` when it infers a static method call.
//! - `crate::ir_lower::expr` when it lowers one.
//!
//! Key details:
//! - A parent property without that hook is a plain one: the call reads or writes the backing
//!   slot, which the child shares and which its own hooks reach through `$this`.
//! - Both callers ask with the same class metadata, so inference and lowering agree.

use std::collections::HashMap;

use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, StaticReceiver};
use crate::span::Span;
use crate::types::ClassInfo;

/// Returns the plain property access a parent hook call stands for, or `None` when `method` is
/// not a hook call or the parent of `current_class` declares that hook.
pub(crate) fn plain_parent_access(
    classes: &HashMap<String, ClassInfo>,
    current_class: Option<&str>,
    receiver: &StaticReceiver,
    method: &str,
    args: &[Expr],
    span: Span,
) -> Option<Expr> {
    if !matches!(receiver, StaticReceiver::Parent) {
        return None;
    }
    let (property, writes) = match (method.strip_prefix("__propget_"), method.strip_prefix("__propset_")) {
        (Some(property), _) => (property, false),
        (_, Some(property)) => (property, true),
        _ => return None,
    };
    let parent = classes.get(classes.get(current_class?)?.parent.as_deref()?)?;
    if parent.methods.contains_key(&php_symbol_key(method)) || args.len() != usize::from(writes) {
        return None;
    }
    let access = Expr::new(
        ExprKind::PropertyAccess {
            object: Box::new(Expr::new(ExprKind::This, span)),
            property: property.to_string(),
        },
        span,
    );
    let Some(value) = args.first() else {
        return Some(access);
    };
    Some(Expr::new(
        ExprKind::Assignment {
            target: Box::new(access),
            value: Box::new(value.clone()),
            result_target: None,
            prelude: Vec::new(),
            conditional_value_temp: None,
        },
        span,
    ))
}
