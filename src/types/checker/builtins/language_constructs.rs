//! Purpose:
//! Type-checks compiler-resident PHP language constructs with lazy or l-value operands.
//!
//! Called from:
//! - `crate::types::checker::builtins::check_builtin()`
//!
//! Key details:
//! - These constructs cannot use ordinary eager registry call normalization.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{PhpType, TypeEnv};

use super::super::null_probe::null_probe_env;
use super::super::Checker;

/// Type-checks compiler-resident PHP language constructs.
///
/// Validates arity, eager subexpressions, and non-reading property probes while
/// preserving the lazy semantics that prevent ordinary registry normalization.
///
/// ## Supported builtins
/// - Control: `exit`, `die`, `empty`
/// - Property/local probes: `isset`, `unset`
///
/// ## Arguments
/// - `checker`: mutable checker state for inference
/// - `name`: lowercase builtin name (case-insensitive lookup is handled by caller)
/// - `args`: parsed argument expressions
/// - `span`: source span for error reporting
/// - `env`: current type environment
///
/// ## Returns
/// Returns the inferred type or a source diagnostic for an invalid construct.
pub(super) fn check(
    checker: &mut Checker,
    name: &str,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    match name {
        "exit" | "die" => {
            if args.len() > 1 {
                return Err(CompileError::new(span, "exit() takes 0 or 1 arguments"));
            }
            if let Some(arg) = args.first() {
                let ty = checker.infer_type(arg, env)?;
                // PHP declares `string|int` and applies its weak scalar coercions to bool,
                // float and null. A boxed or nullable scalar value dispatches on its runtime
                // tag; static unsupported values keep a clear frontend diagnostic.
                let supported = matches!(
                    ty,
                    PhpType::Int
                        | PhpType::Str
                        | PhpType::Bool
                        | PhpType::False
                        | PhpType::Float
                        | PhpType::Void
                        | PhpType::Mixed
                        | PhpType::Object(_)
                        | PhpType::Array(_)
                        | PhpType::AssocArray { .. }
                ) || (matches!(ty, PhpType::Union(_))
                    && matches!(
                        ty.codegen_repr(),
                        PhpType::Mixed | PhpType::TaggedScalar
                    ));
                if !supported {
                    return Err(CompileError::new(span, "exit() argument must be string or integer"));
                }
            }
            Ok(PhpType::Void)
        }
        "empty" => {
            if args.len() != 1 {
                return Err(CompileError::new(span, "empty() takes exactly 1 argument"));
            }
            // `empty($never)` is legal PHP and answers `true`; the tolerated root is bound
            // to `null` for the operand only (see `null_probe`). An object property is the
            // same silent probe as for `isset()`: `empty($o->private)` from outside the class
            // answers `true` (or asks `__isset`), where the ordinary read refused it at compile time.
            check_isset_arg(checker, &args[0], env)?;
            Ok(PhpType::Bool)
        }
        "unset" => {
            if args.is_empty() {
                return Err(CompileError::new(span, "unset() takes at least 1 argument"));
            }
            for arg in args {
                check_unset_arg(checker, arg, env)?;
                // The binding is gone from here on: a later read may find it missing.
                if let ExprKind::Variable(name) = &arg.kind {
                    checker.definitely_bound_locals.remove(name);
                }
            }
            Ok(PhpType::Void)
        }
        "isset" => {
            if args.is_empty() {
                return Err(CompileError::new(span, "isset() takes at least 1 argument"));
            }
            for arg in args {
                check_isset_arg(checker, arg, env)?;
            }
            Ok(PhpType::Bool)
        }
        _ => unreachable!("non-language construct reached language construct checker"),
    }
}

/// Type-checks one `isset()` operand without forcing an observable property read.
///
/// A never-declared chain root is bound to `null` for the duration of the operand (see
/// [`null_probe_env`]): probing storage that may not exist is exactly what `isset()` is for, and
/// PHP answers `false` rather than warning.
fn check_isset_arg(checker: &mut Checker, arg: &Expr, env: &TypeEnv) -> Result<(), CompileError> {
    let probed = null_probe_env(checker, arg, env);
    let env = probed.as_ref().unwrap_or(env);
    if let ExprKind::PropertyAccess { object, .. }
    | ExprKind::NullsafePropertyAccess { object, .. } = &arg.kind
    {
        let object_ty = checker.infer_null_probe_operand(object, env)?;
        checker.record_member_receiver_type(arg.span, &object_ty);
        if isset_object_receiver_type(checker, &object_ty) {
            return Ok(());
        }
    }
    checker.infer_null_probe_operand(arg, env).map(|_| ())
}

/// Returns whether an `isset()` receiver can use non-reading property semantics.
fn isset_object_receiver_type(checker: &Checker, ty: &PhpType) -> bool {
    match ty {
        PhpType::Object(_) | PhpType::Mixed => true,
        PhpType::Union(members) => {
            checker.union_single_object_class(ty).is_some()
                || members.iter().any(|member| matches!(member, PhpType::Mixed))
        }
        _ => false,
    }
}

/// Type-checks one `unset()` operand while preserving PHP's non-reading property semantics.
///
/// Like `isset()`, `unset()` accepts a never-declared chain root (PHP's `unset($never)`
/// is a silent no-op), so the root is bound to `null` for the operand.
fn check_unset_arg(checker: &mut Checker, arg: &Expr, env: &TypeEnv) -> Result<(), CompileError> {
    if unset_operand_is_short_circuited(arg) {
        return Err(CompileError::new(
            arg.span,
            "Can't use nullsafe operator in write context",
        ));
    }
    let probed = null_probe_env(checker, arg, env);
    let env = probed.as_ref().unwrap_or(env);
    if let ExprKind::PropertyAccess { object, property }
    | ExprKind::NullsafePropertyAccess { object, property } = &arg.kind
    {
        let object_ty = checker.infer_null_probe_operand(object, env)?;
        checker.record_member_receiver_type(arg.span, &object_ty);
        crate::types::checker::clone_override_storage::record_property_unset_destination(
            checker,
            &object_ty,
            Some(property),
        );
        if unset_object_property_probe_is_valid(checker, &object_ty, property, arg)? {
            return Ok(());
        }
    }
    // `unset($o->items[$k])` rewrites the property it indexes: the shortened array is stored back
    // through the receiver's slot. A boxed receiver cannot prove the slot's refined shape, so the
    // named property's untyped slot takes the same widening a whole-property `unset()` records.
    if let ExprKind::ArrayAccess { .. } = &arg.kind {
        let mut base = arg;
        while let ExprKind::ArrayAccess { array, .. } = &base.kind {
            base = array;
        }
        if let ExprKind::PropertyAccess { object, property }
        | ExprKind::NullsafePropertyAccess { object, property } = &base.kind
        {
            if let Ok(object_ty) = checker.infer_null_probe_operand(object, env) {
                crate::types::checker::clone_override_storage::record_property_unset_destination(
                    checker,
                    &object_ty,
                    Some(property),
                );
            }
        }
        // `unset($o->$name[$k])` stores the shortened array back by a name known only at run
        // time, so every untyped slot that name can address needs the boxed storage the store
        // requires: a literal name selects its slot, any other name selects them all.
        if let ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } = &base.kind
        {
            if let Ok(object_ty) = checker.infer_null_probe_operand(object, env) {
                let name = match &property.kind {
                    ExprKind::StringLiteral(name) => Some(name.as_str()),
                    _ => None,
                };
                crate::types::checker::clone_override_storage::record_property_unset_destination(
                    checker,
                    &object_ty,
                    name,
                );
            }
        }
    }
    if let ExprKind::DynamicPropertyAccess { object, property }
    | ExprKind::NullsafeDynamicPropertyAccess { object, property } = &arg.kind
    {
        let object_ty = checker.infer_null_probe_operand(object, env)?;
        checker.record_member_receiver_type(arg.span, &object_ty);
        let property_name = match &property.kind {
            ExprKind::StringLiteral(name) => Some(name.as_str()),
            _ => None,
        };
        crate::types::checker::clone_override_storage::record_property_unset_destination(
            checker,
            &object_ty,
            property_name,
        );
    }
    checker.infer_null_probe_operand(arg, env).map(|_| ())
}

/// Returns true when an `unset()` operand's variable chain contains a nullsafe link.
///
/// `unset()` is a write context, and PHP refuses any short-circuiting link in the chain it
/// writes through at compile time (`unset($o?->p)`, `unset($o?->items[$k])`,
/// `unset($o?->m()->items[$k])`) with "Can't use nullsafe operator in write context". The walk
/// follows the same links as php-src's `zend_ast_is_short_circuited`: dimensions, properties
/// and method calls lead to their container, and a nullsafe property or method call answers yes.
fn unset_operand_is_short_circuited(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::NullsafePropertyAccess { .. }
        | ExprKind::NullsafeDynamicPropertyAccess { .. }
        | ExprKind::NullsafeMethodCall { .. }
        | ExprKind::NullsafeDynamicMethodCall { .. } => true,
        ExprKind::ArrayAccess { array, .. } => unset_operand_is_short_circuited(array),
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::DynamicPropertyAccess { object, .. }
        | ExprKind::MethodCall { object, .. } => unset_operand_is_short_circuited(object),
        _ => false,
    }
}

/// Returns true when `unset($object->property)` can be checked without reading the property.
fn unset_object_property_probe_is_valid(
    checker: &mut Checker,
    object_ty: &PhpType,
    property: &str,
    arg: &Expr,
) -> Result<bool, CompileError> {
    match object_ty {
        PhpType::Object(class_name) => {
            unset_property_probe_is_valid_on_class(checker, class_name, property, arg)
        }
        PhpType::Mixed => Ok(true),
        PhpType::Union(members) => {
            if let Some(class_name) = checker.union_single_object_class(object_ty) {
                unset_property_probe_is_valid_on_class(checker, &class_name, property, arg)
            } else {
                Ok(members.iter().any(|member| matches!(member, PhpType::Mixed)))
            }
        }
        _ => Ok(false),
    }
}

/// Checks one known receiver class for PHP `unset($object->property)` magic/no-op legality.
fn unset_property_probe_is_valid_on_class(
    checker: &mut Checker,
    class_name: &str,
    property: &str,
    arg: &Expr,
) -> Result<bool, CompileError> {
    if crate::types::checker::builtin_stdclass::is_stdclass(class_name) {
        return Ok(true);
    }
    // php 7.4 removed shadow properties, so `unset($child->p)` on a strict ancestor's private
    // name is not an access error: it removes the DISTINCT dynamic property of that name, or
    // does nothing when none was created, and the ancestor's slot is untouched either way. The
    // visibility ladder below still answers for that slot under its plain name, so this arm has
    // to come first. Recording the site is what reserves the hash the removal addresses.
    if crate::types::checker::scope_dynamic_storage::mutation_targets_scope_dynamic_name(
        checker, class_name, property,
    ) {
        crate::types::checker::scope_dynamic_storage::record_scope_dynamic_mutation(
            checker, class_name, property, "__unset",
        );
        return Ok(true);
    }
    let Some(class_info) = checker.classes.get(class_name) else {
        return Ok(false);
    };
    if let Some(visibility) = class_info.property_visibilities.get(property) {
        let declaring_class = class_info
            .property_declaring_classes
            .get(property)
            .map(String::as_str)
            .unwrap_or(class_name);
        if !checker.can_access_member(declaring_class, visibility) {
            if class_info.methods.contains_key("__unset") {
                return Ok(true);
            }
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "Cannot access {} property: {}::{}",
                    Checker::visibility_label(visibility),
                    class_name,
                    property
                ),
            ));
        }
        return Ok(false);
    }
    Ok(true)
}
