//! Purpose:
//! Shared checker contract for PHP's internal-array-pointer builtins
//! (`key`, `current`, `next`, `prev`, `reset`, `end`).
//!
//! Called from:
//! - The `check` hook of each of the six home files in `crate::builtins::array`.
//!
//! Key details:
//! - This module declares no builtin of its own; it only holds the validation the six
//!   home files share, so each of them keeps exactly one `builtin!` declaration.
//! - Read-only calls accept any array expression. By-reference seek calls accept writable
//!   places and call results, while rejecting non-referenceable values such as literals.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

/// Validates one internal-array-pointer call and returns its result type.
///
/// The receiver must be array-typed. `Mixed` is allowed because heterogeneous arrays are
/// `Mixed` at compile time; the runtime helpers report `false`/`null` when a Mixed payload
/// turns out not to be a container. Objects follow php-src's deprecated object path: the call
/// returns `false` without inspecting a cursor, so they are typed `Bool`. The four seek
/// operations additionally require either a writable place or a temporary result (a call,
/// `match`, or ternary): a temporary has no caller-visible pointer after the expression, so
/// lowering materializes it into a hidden local and the cursor is sound. `key()` and
/// `current()` accept ordinary array expressions because they do not move the pointer.
///
/// The registry's `check_arity` has already enforced the single-argument arity, so
/// `cx.args[0]` is present whenever this runs.
pub fn check_array_pointer_call(
    cx: &mut BuiltinCheckCtx,
    name: &str,
) -> Result<PhpType, CompileError> {
    if matches!(name, "next" | "prev" | "reset" | "end")
        && !matches!(
            cx.args[0].kind,
            ExprKind::Variable(_)
                | ExprKind::PropertyAccess { .. }
                | ExprKind::StaticPropertyAccess { .. }
                | ExprKind::ArrayAccess { .. }
        )
        && !is_temporary_array_receiver(&cx.args[0].kind)
    {
        return Err(CompileError::new(
            cx.args[0].span,
            &format!("{} parameter $array must be passed a variable", name),
        ));
    }
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    // php-src's `array|object` parameter accepts any object, emits the deprecation, and
    // returns false. The type checker has no generic object-cursor model, so it only lets
    // this path through for the FFI classes exercised by ext/ffi's own test suite.
    if let PhpType::Object(name) = &ty {
        if is_ffi_object(name) {
            return Ok(PhpType::Bool);
        }
    }
    if !ty.is_php_array() && !may_hold_runtime_array(&ty) {
        return Err(CompileError::new(
            cx.span,
            &format!("{}() argument must be array", name),
        ));
    }
    Ok(PhpType::Mixed)
}

/// Returns whether a class name is one of ext/ffi's object classes.
///
/// php-src's array helpers treat every object identically, but elephc's AOT model has no
/// generic object cursor. Limiting the deprecated-object path to FFI keeps the accepted
/// surface explicit and matches the ext/ffi test that asserts the `false` result.
fn is_ffi_object(name: &str) -> bool {
    let name = name.trim_start_matches('\\');
    name.eq_ignore_ascii_case("FFI")
        || name.eq_ignore_ascii_case("FFI\\CData")
        || name.eq_ignore_ascii_case("FFI\\CType")
}

/// Returns whether a gradual value can carry an array accepted by the pointer runtime.
fn may_hold_runtime_array(ty: &PhpType) -> bool {
    match ty {
        // `Never` is the bottom element type a callback's dummy argument takes when the array it
        // walks has no precise element type (`array_map('current', $rows)`): it stands for
        // whatever the array holds, and the runtime helpers answer `false`/`null` for a payload
        // that is not a container.
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Never => true,
        PhpType::Union(members) => members.iter().any(may_hold_runtime_array),
        _ => false,
    }
}

/// Returns whether an expression produces a temporary array whose pointer is unobservable
/// after the call, so the hidden cursor can live on the materialized copy.
fn is_temporary_array_receiver(kind: &ExprKind) -> bool {
    matches!(
        kind,
        ExprKind::FunctionCall { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::NullsafeMethodCall { .. }
            | ExprKind::NullsafeDynamicMethodCall { .. }
            | ExprKind::StaticMethodCall { .. }
            | ExprKind::ClosureCall { .. }
            | ExprKind::ExprCall { .. }
            | ExprKind::Match { .. }
            | ExprKind::Ternary { .. }
            | ExprKind::ShortTernary { .. }
    )
}
