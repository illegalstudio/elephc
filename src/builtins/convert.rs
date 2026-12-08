//! Purpose:
//! Conversion helpers that bridge `BuiltinSpec` fields (`TypeSpec`, `DefaultSpec`)
//! into the compiler's rich runtime types (`PhpType`, `Expr`).
//!
//! Called from:
//! - `crate::builtins::registry` when deriving checker signatures from each definition.
//!
//! Key details:
//! - `type_spec_to_php` is the authoritative conversion from registry types to checker types.
//! - `default_spec_to_expr` produces default argument expressions with `Span::dummy()`.
//! - Only variants that exist in `TypeSpec`/`DefaultSpec` are handled; no speculative
//!   mappings are added (YAGNI).
//! - This module is intentionally private (`mod convert;` without `pub`).

use crate::builtins::spec::{DefaultSpec, TypeSpec};
use crate::names::{Name, NameKind};
use crate::parser::ast::{Expr, ExprKind, StaticReceiver};
use crate::span::Span;
use crate::types::PhpType;

/// Converts a `TypeSpec` descriptor into the corresponding `PhpType`.
///
/// The mapping is one-to-one for the registry's scalar variants. `Void` maps to
/// `PhpType::Void` for functions that do not return a value.
pub fn type_spec_to_php(ty: &TypeSpec) -> PhpType {
    match ty {
        TypeSpec::Int => PhpType::Int,
        TypeSpec::Float => PhpType::Float,
        TypeSpec::Str => PhpType::Str,
        TypeSpec::Bool | TypeSpec::True => PhpType::Bool,
        TypeSpec::Class(name) => PhpType::Object((*name).to_owned()),
        TypeSpec::Untyped => PhpType::Mixed,
        // The checker model records object types by concrete class name. A neutral `object`
        // declaration therefore remains open until a builtin check hook can refine it.
        TypeSpec::Object => PhpType::Mixed,
        TypeSpec::False => PhpType::False,
        TypeSpec::Null => PhpType::Void,
        TypeSpec::Union(members) => PhpType::Union(members.iter().map(type_spec_to_php).collect()),
        TypeSpec::Mixed => PhpType::Mixed,
        TypeSpec::Void => PhpType::Void,
        TypeSpec::Ptr => PhpType::Pointer(None),
        TypeSpec::Callable => PhpType::Callable,
        TypeSpec::Array => PhpType::Array(Box::new(PhpType::Mixed)),
        // The checker's type model carries nullability through flow narrowing rather than a
        // type constructor, so a nullable declaration converts to its inner type. Builtins whose
        // lowering tells a written `null` apart opt into the union through
        // `builtin_param_php_type`.
        TypeSpec::Nullable(inner) => type_spec_to_php(inner),
    }
}

/// Converts one fixed parameter of `spec` for the checker and argument lowering.
///
/// php's `?T` is `T|null`, and for the stream layer the difference is behaviour, not typing:
/// `stream_select($r, $w, $e, null)` blocks forever where `0` returns at once, and
/// `fgets($h, null)` reads a line where `0` is a `ValueError`. The I/O area's lowering handles
/// the null itself, so its parameters keep the union — as do the builtins that preserve their
/// values for a shared runtime. Everywhere else the inner type stands, as `type_spec_to_php`
/// gives it.
pub(crate) fn builtin_param_php_type(spec: &crate::builtins::spec::BuiltinSpec, ty: &TypeSpec) -> PhpType {
    // `touch`'s lowering reads its `?int` time arguments as plain integers; the tagged
    // nullable union would reach it as TaggedScalar, which that helper cannot unbox.
    if (spec.area == crate::builtins::spec::Area::Io && spec.name != "touch")
        || matches!(
            spec.semantics.argument_lowering,
            crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues
        )
    {
        type_spec_to_php_preserving_null(ty)
    } else {
        type_spec_to_php(ty)
    }
}

/// Converts nullable builtin parameters without discarding null in their runtime representation.
pub(crate) fn type_spec_to_php_preserving_null(ty: &TypeSpec) -> PhpType {
    match ty {
        TypeSpec::Nullable(inner) => PhpType::Union(vec![type_spec_to_php_preserving_null(inner), PhpType::Void]),
        TypeSpec::Union(members) => PhpType::Union(members.iter().map(type_spec_to_php_preserving_null).collect()),
        _ => type_spec_to_php(ty),
    }
}

/// Converts a `DefaultSpec` descriptor into the `Expr` node the legacy
/// `src/types/signatures.rs` literal helpers would produce.
///
/// Every variant uses `Span::dummy()` to match the convention used by `null_lit()`,
/// `int_lit()`, `bool_lit()`, `string_lit()`, and the inline array/float literals
/// in the legacy signature table. The result is structurally identical to what
/// those helpers return.
pub fn default_spec_to_expr(d: &DefaultSpec) -> Expr {
    match d {
        DefaultSpec::Null => Expr::new(ExprKind::Null, Span::dummy()),
        DefaultSpec::Int(n) => Expr::new(ExprKind::IntLiteral(*n), Span::dummy()),
        DefaultSpec::Bool(b) => Expr::new(ExprKind::BoolLiteral(*b), Span::dummy()),
        DefaultSpec::Float(f) => Expr::new(ExprKind::FloatLiteral(*f), Span::dummy()),
        DefaultSpec::Str(s) => Expr::new(ExprKind::StringLiteral(s.to_string()), Span::dummy()),
        DefaultSpec::IntMax => Expr::new(ExprKind::IntLiteral(i64::MAX), Span::dummy()),
        DefaultSpec::ErrorAll => Expr::new(
            ExprKind::IntLiteral(crate::php_version::PhpVersion::default().error_reporting_mask()),
            Span::dummy(),
        ),
        DefaultSpec::EmptyArray => Expr::new(ExprKind::ArrayLiteral(Vec::new()), Span::dummy()),
        DefaultSpec::Constant(name) => Expr::new(
            ExprKind::ConstRef(crate::names::Name::from(*name)),
            Span::dummy(),
        ),
        // Only prelude-provided contracts declare a non-literal default, and those have no
        // AOT registry binding: the prelude's own PHP declaration carries the expression.
        DefaultSpec::Expr(source) => panic!(
            "DefaultSpec::Expr({source:?}) reached an AOT registry binding; only \
             prelude-provided contracts may declare a non-literal default"
        ),
        DefaultSpec::ClassConstant { class, name } => Expr::new(
            ExprKind::ScopedConstantAccess {
                receiver: StaticReceiver::Named(Name::from_parts(
                    NameKind::FullyQualified,
                    class.split('\\').map(str::to_string).collect(),
                )),
                name: (*name).to_string(),
            },
            Span::dummy(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtins::spec::{DefaultSpec, TypeSpec};
    use crate::types::PhpType;

    /// Verifies scalar TypeSpec maps to the matching PhpType.
    #[test]
    fn scalar_type_spec_converts() {
        assert_eq!(type_spec_to_php(&TypeSpec::Int), PhpType::Int);
        assert_eq!(type_spec_to_php(&TypeSpec::Str), PhpType::Str);
    }

    /// Verifies a null default lowers to the same Expr the legacy `null_lit()` helper produces.
    #[test]
    fn null_default_converts() {
        let e = default_spec_to_expr(&DefaultSpec::Null);
        assert!(matches!(e.kind, crate::parser::ast::ExprKind::Null));
    }

    /// Verifies remaining scalar TypeSpec variants map to their PhpType equivalents.
    #[test]
    fn all_scalar_type_specs_convert() {
        assert_eq!(type_spec_to_php(&TypeSpec::Float), PhpType::Float);
        assert_eq!(type_spec_to_php(&TypeSpec::Bool), PhpType::Bool);
        assert_eq!(type_spec_to_php(&TypeSpec::Object), PhpType::Mixed);
        assert_eq!(type_spec_to_php(&TypeSpec::Mixed), PhpType::Mixed);
        assert_eq!(type_spec_to_php(&TypeSpec::Void), PhpType::Void);
    }

    /// Verifies the two non-PHP-value specs convert to the types their check hooks return.
    ///
    /// These exist so a builtin can DECLARE a descriptor: while they did not, six builtins
    /// declared `Mixed` while checking as one, and every consumer reading the declaration —
    /// including the result type lowering falls back to when it cannot identify a call — got a
    /// boxed cell for a raw address.
    #[test]
    fn descriptor_type_specs_convert() {
        assert_eq!(type_spec_to_php(&TypeSpec::Ptr), PhpType::Pointer(None));
        assert_eq!(type_spec_to_php(&TypeSpec::Callable), PhpType::Callable);
    }

    /// Verifies integer DefaultSpec produces an IntLiteral expression matching int_lit().
    #[test]
    fn int_default_converts() {
        let e = default_spec_to_expr(&DefaultSpec::Int(42));
        assert!(matches!(e.kind, ExprKind::IntLiteral(42)));
    }

    /// Verifies boolean DefaultSpec produces a BoolLiteral expression matching bool_lit().
    #[test]
    fn bool_default_converts() {
        let e = default_spec_to_expr(&DefaultSpec::Bool(true));
        assert!(matches!(e.kind, ExprKind::BoolLiteral(true)));
    }

    /// Verifies float DefaultSpec produces a FloatLiteral expression.
    #[test]
    fn float_default_converts() {
        let e = default_spec_to_expr(&DefaultSpec::Float(1.5));
        assert!(matches!(e.kind, ExprKind::FloatLiteral(v) if v == 1.5));
    }

    /// Verifies string DefaultSpec produces a StringLiteral expression matching string_lit().
    #[test]
    fn str_default_converts() {
        let e = default_spec_to_expr(&DefaultSpec::Str("hello"));
        assert!(matches!(e.kind, ExprKind::StringLiteral(ref s) if s == "hello"));
    }

    /// Verifies IntMax DefaultSpec produces IntLiteral(i64::MAX), matching the PHP_INT_MAX literal.
    #[test]
    fn int_max_default_converts() {
        let e = default_spec_to_expr(&DefaultSpec::IntMax);
        assert!(matches!(e.kind, ExprKind::IntLiteral(i64::MAX)));
    }

    /// Verifies EmptyArray DefaultSpec produces an empty ArrayLiteral expression.
    #[test]
    fn empty_array_default_converts() {
        let e = default_spec_to_expr(&DefaultSpec::EmptyArray);
        assert!(matches!(e.kind, ExprKind::ArrayLiteral(ref v) if v.is_empty()));
    }
    /// Verifies array/string/null declarations preserve every branch for shared argument planning.
    #[test]
    fn union_type_specs_preserve_all_alternatives() {
        let descriptor = TypeSpec::Union(&[TypeSpec::Array, TypeSpec::Str, TypeSpec::Null]);
        let expected = PhpType::Union(vec![PhpType::Array(Box::new(PhpType::Mixed)), PhpType::Str, PhpType::Void]);
        assert_eq!(type_spec_to_php(&descriptor), expected);
        assert_eq!(type_spec_to_php_preserving_null(&descriptor), expected);
        assert_eq!(type_spec_to_php_preserving_null(&TypeSpec::Nullable(&TypeSpec::Int)),
            PhpType::Union(vec![PhpType::Int, PhpType::Void]));
    }

}
