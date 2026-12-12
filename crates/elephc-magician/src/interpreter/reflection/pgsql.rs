//! Purpose:
//! Adapts the shared PostgreSQL declarations to eval's reflection values.
//!
//! Called from:
//! - Magician when reflecting a PostgreSQL function or handle class.
//!
//! Key details:
//! - The shared catalog owns public signatures independently of the bridge ABI.

use super::*;
use elephc_builtin_contract::{PgsqlSignature, DefaultSpec, ParamSpec, TypeSpec};

/// Retains the exact PHP spelling independently of the compiled call's storage layout.
pub(super) fn pgsql_type(ty: TypeSpec) -> Option<EvalReflectionParameterTypeMetadata> {
    let named = |ty: TypeSpec, allows_null| EvalReflectionNamedTypeMetadata {
        name: ty.to_string(), allows_null, is_builtin: !matches!(ty, TypeSpec::Class(_)),
    };
    let kind = match ty {
        TypeSpec::Untyped => return None,
        TypeSpec::Union(members) => EvalReflectionParameterTypeKind::Union(EvalReflectionUnionTypeMetadata {
            types: members.iter().filter(|m| **m != TypeSpec::Null).map(|&m| named(m, false)).collect(),
            allows_null: members.contains(&TypeSpec::Null),
        }),
        TypeSpec::Nullable(inner) => EvalReflectionParameterTypeKind::Named(named(*inner, true)),
        _ => EvalReflectionParameterTypeKind::Named(named(ty, ty == TypeSpec::Mixed)),
    };
    Some(EvalReflectionParameterTypeMetadata { kind })
}

/// Builds reflectors for overloaded PHP slots without altering eval invocation and its defaults.
pub(super) fn pgsql_parameters(contract: &PgsqlSignature, attributes: &[EvalAttribute]) -> Vec<EvalReflectionParameterMetadata> {
    let owner = EvalReflectionDeclaringFunctionMetadata {
        name: contract.name.to_owned(), declaring_class_name: None,
        magic_scope: Some(eval_reflection_function_parameter_magic_scope(contract.name)),
        attributes: attributes.to_vec(), flags: if contract.is_deprecated { EVAL_REFLECTION_CALLABLE_FLAG_DEPRECATED } else { 0 },
        required_parameter_count: contract.required_param_count(),
    };
    contract.params.iter().enumerate().map(|(position, parameter)| {
        let ParamSpec { name, ty, default, by_ref, .. } = *parameter;
        let type_metadata = pgsql_type(ty);
        let default_value = default.and_then(pgsql_default);
        EvalReflectionParameterMetadata {
            name: name.to_owned(), position, declaring_class_name: None, declaring_function: Some(owner.clone()),
            attributes: vec![], native_default_factory: None,
            is_optional: default.is_some(), is_variadic: false, is_passed_by_reference: by_ref, is_promoted: false,
            has_type: type_metadata.is_some(),
            allows_null: eval_reflection_parameter_allows_null(type_metadata.is_some(), type_metadata.as_ref(), default_value.as_ref()),
            is_array_type: ty == TypeSpec::Array, is_callable_type: ty == TypeSpec::Callable,
            type_metadata, default_value,
            default_value_constant_name: match default {
                Some(DefaultSpec::Constant(name)) => Some(name.to_owned()), _ => None,
            },
        }
    }).collect()
}

/// Materializes the literal or integer constant reported by ReflectionParameter.
fn pgsql_default(value: DefaultSpec) -> Option<EvalExpr> {
    Some(match value {
        DefaultSpec::Int(n) => EvalExpr::Const(EvalConst::Int(n)),
        DefaultSpec::Bool(b) => EvalExpr::Const(EvalConst::Bool(b)),
        DefaultSpec::Str(s) => EvalExpr::Const(EvalConst::String(s.to_owned())),
        DefaultSpec::Null => EvalExpr::Const(EvalConst::Null),
        DefaultSpec::EmptyArray => EvalExpr::Array(vec![]),
        DefaultSpec::Constant(name) => {
            let constant = elephc_builtin_contract::lookup_constant(name)?;
            let elephc_builtin_contract::ConstValue::Int(value) = constant.value else { return None };
            EvalExpr::Const(EvalConst::Int(value))
        }
        _ => return None,
    })
}
