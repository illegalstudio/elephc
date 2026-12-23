//! Purpose:
//! Decides which arguments of a builtin call must be bound at run time by PHP's
//! internal-function rules: a plain `int`/`float`/`string`/`bool` parameter that receives a value
//! PHP refuses, deprecates (`null`) or converts with a diagnostic.
//!
//! Called from:
//! - `crate::types::checker::builtins` (records the argument, so the AST optimizer keeps the call
//!   and its `catch`).
//! - `crate::optimize::effects::calls` (a builtin's first-class callable used as a callback).
//! - `crate::ir_lower::expr::builtin_arg_binding` (emits the check).
//!
//! Key details:
//! - Types come from the contract's `TypeSpec`: the derived signature erases `?T` to `T`.
//! - Only parameters declared as one plain scalar are bound. By-reference, variadic, nullable,
//!   union and `mixed` parameters are not, and neither are builtins whose runtime parses its own
//!   arguments, elephc extensions, or parameters PHP declares wider than the contract does.
//! - Calls compiled from injected prelude source are never bound: the prelude's own code must not
//!   raise diagnostics PHP does not raise.
//! - Both callers share these predicates, so the checker and lowering agree.

use crate::builtins::registry::BuiltinDef;
use crate::builtins::semantics::BuiltinArgumentLowering;
use crate::builtins::spec::{DefaultSpec, TypeSpec};
use crate::types::PhpType;

/// Parameters whose contract narrows the type PHP declares (`round(int|float $num)` is a `float`
/// here, `mktime(?int $minute)` an `int`). Checking them against the contract would refuse values
/// PHP accepts, so they keep the backend's own conversion.
const WIDER_IN_PHP: &[(&str, &[usize])] = &[
    ("bcround", &[2]),
    ("ceil", &[0]),
    ("chgrp", &[1]),
    ("chown", &[1]),
    ("file_put_contents", &[1]),
    ("floor", &[0]),
    ("gmmktime", &[1, 2, 3, 4, 5]),
    ("htmlentities", &[2]),
    ("htmlspecialchars", &[2]),
    ("lchgrp", &[1]),
    ("lchown", &[1]),
    ("localtime", &[0]),
    ("mktime", &[1, 2, 3, 4, 5]),
    ("number_format", &[2, 3]),
    ("pcntl_async_signals", &[0]),
    ("pcntl_getpriority", &[0]),
    ("pcntl_setpriority", &[1]),
    ("pcntl_signal", &[2]),
    ("pcntl_waitid", &[1]),
    ("preg_replace", &[0, 1, 2]),
    ("preg_replace_callback", &[0, 2]),
    ("round", &[0, 2]),
    ("str_ireplace", &[0, 1, 2]),
    ("str_replace", &[0, 1, 2]),
    ("stream_select", &[3, 4]),
    ("substr_replace", &[0, 1, 2]),
];

/// Parameters PHP declares `int` whose contract is `mixed`, because the backend converts any value.
const INT_IN_PHP: &[(&str, &[usize])] = &[
    ("array_chunk", &[1]),
    ("array_fill", &[0, 1]),
    ("array_pad", &[1]),
    ("array_slice", &[1]),
];

/// Whether `table` lists parameter `index` of builtin `name` (matched case-insensitively).
fn lists(table: &[(&str, &[usize])], name: &str, index: usize) -> bool {
    table.iter().any(|(builtin, params)| name.eq_ignore_ascii_case(builtin) && params.contains(&index))
}

/// Returns the plain scalar type PHP binds parameter `index` of `def` to, or `None` when that
/// parameter is not bound by the shared run-time check.
pub(crate) fn bound_scalar_param(def: &BuiltinDef, index: usize) -> Option<PhpType> {
    if def.spec.extension
        || def.spec.internal
        || matches!(
            def.spec.semantics.argument_lowering,
            BuiltinArgumentLowering::PreserveValues | BuiltinArgumentLowering::PreserveUncoerced
        )
    {
        return None;
    }
    let param = def.spec.params.get(index)?;
    if param.by_ref || matches!(param.default, Some(DefaultSpec::Null)) {
        return None;
    }
    let declared = match param.ty {
        TypeSpec::Int => PhpType::Int,
        TypeSpec::Float => PhpType::Float,
        TypeSpec::Str => PhpType::Str,
        TypeSpec::Bool => PhpType::Bool,
        TypeSpec::Mixed if lists(INT_IN_PHP, def.name, index) => PhpType::Int,
        _ => return None,
    };
    (!lists(WIDER_IN_PHP, def.name, index)).then_some(declared)
}

/// Returns the type a refusal of parameter `index` of builtin `name` prints. PHP parses
/// `number_format()`'s declared `float` as a number, so its refusal alone says `int|float`.
pub(crate) fn refused_type_name(name: &str, index: usize, declared: &PhpType) -> String {
    if name == "number_format" && index == 0 {
        return "int|float".to_string();
    }
    crate::types::diagnostic_names::php_type_name(declared)
}

/// Returns whether an argument of static type `actual` can hold a value PHP does not bind
/// silently to the builtin parameter type `declared`.
///
/// Under `strict_types=1` that is every type but the declared one (and `int` for `float`). In
/// coercive mode it is `null`, any non-scalar, a string bound to a number, and a float bound to
/// `int` (the precision deprecation). A static object bound to a coercive `string` is left to the
/// ordinary conversion, which knows whether its class is `Stringable`.
pub(crate) fn scalar_binding_needed(declared: &PhpType, actual: &PhpType, strict: bool) -> bool {
    match actual {
        PhpType::Mixed | PhpType::DeclaredCallable | PhpType::TaggedScalar => true,
        PhpType::Union(members) => {
            members.iter().any(|member| scalar_binding_needed(declared, member, strict))
        }
        PhpType::Int => strict && !matches!(declared, PhpType::Int | PhpType::Float),
        PhpType::Bool | PhpType::False => strict && *declared != PhpType::Bool,
        PhpType::Float => match declared {
            PhpType::Float => false,
            PhpType::Int => true,
            _ => strict,
        },
        PhpType::Str => match declared {
            PhpType::Str => false,
            PhpType::Int | PhpType::Float => true,
            _ => strict,
        },
        PhpType::Object(_) => strict || *declared != PhpType::Str,
        PhpType::Void
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Iterable
        | PhpType::Callable
        | PhpType::Resource(_) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looks up a registered builtin's binding type for one parameter.
    fn bound(name: &str, index: usize) -> Option<PhpType> {
        bound_scalar_param(crate::builtins::registry::lookup(name).expect("registered builtin"), index)
    }

    /// Only parameters PHP declares as one plain scalar are bound.
    #[test]
    fn binds_plain_scalar_parameters_only() {
        assert_eq!(bound("chr", 0), Some(PhpType::Int));
        assert_eq!(bound("strtoupper", 0), Some(PhpType::Str));
        assert_eq!(bound("sqrt", 0), Some(PhpType::Float));
        assert_eq!(bound("microtime", 0), Some(PhpType::Bool));
        assert_eq!(bound("array_fill", 1), Some(PhpType::Int), "PHP declares int");
        assert_eq!(bound("round", 0), None, "PHP declares int|float");
        assert_eq!(bound("var_dump", 0), None, "mixed");
        assert_eq!(bound("implode", 0), None, "parses its own arguments");
        assert_eq!(bound("substr", 2), None, "nullable");
        assert_eq!(bound("chr", 1), None, "no such parameter");
    }

    /// Every exempt parameter names a registered builtin's plain scalar, so a contract that is
    /// later widened to PHP's own type leaves no stale entry behind.
    #[test]
    fn exemptions_name_plain_scalar_parameters() {
        for (name, params) in WIDER_IN_PHP {
            let def = crate::builtins::registry::lookup(name).expect("registered builtin");
            for index in *params {
                assert!(
                    matches!(def.spec.params[*index].ty,
                        TypeSpec::Int | TypeSpec::Float | TypeSpec::Str | TypeSpec::Bool),
                    "{name} parameter {index} no longer needs its exemption",
                );
            }
        }
    }

    /// Statically well-typed arguments need no check, in either mode.
    #[test]
    fn well_typed_arguments_need_no_binding() {
        for ty in [PhpType::Int, PhpType::Float, PhpType::Str, PhpType::Bool] {
            assert!(!scalar_binding_needed(&ty, &ty, false));
            assert!(!scalar_binding_needed(&ty, &ty, true));
        }
        assert!(!scalar_binding_needed(&PhpType::Float, &PhpType::Int, true), "int widens");
        assert!(!scalar_binding_needed(&PhpType::Str, &PhpType::Int, false), "int casts silently");
        assert!(scalar_binding_needed(&PhpType::Str, &PhpType::Int, true));
        assert!(scalar_binding_needed(&PhpType::Int, &PhpType::Str, false));
        let nullable = PhpType::Union(vec![PhpType::Str, PhpType::Void]);
        assert!(scalar_binding_needed(&PhpType::Str, &nullable, false), "null is deprecated");
    }
}
