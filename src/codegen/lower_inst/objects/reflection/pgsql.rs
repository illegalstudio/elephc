//! Purpose:
//! PHP-visible PostgreSQL signatures have overloaded and untyped slots independent of the native ABI.
//!
//! Called from:
//! - The compiled reflection object emitter.
//!
//! Key details:
//! - Parameter types and defaults come from the profile-specific extension contract.

use super::*;
use elephc_builtin_contract::{PgsqlSignature, DefaultSpec, ParamSpec, TypeSpec};

/// Builds a ReflectionType directly from the shared PHP declaration.
pub(super) fn pgsql_type(ty: TypeSpec) -> Option<ReflectionParameterTypeMetadata> {
    match ty {
        TypeSpec::Untyped => None,
        TypeSpec::Union(members) => {
            let types = members.iter().filter(|m| **m != TypeSpec::Null)
                .map(|&member| named(member, false)).collect();
            Some(ReflectionParameterTypeMetadata::Union(ReflectionUnionTypeMetadata {
                types, allows_null: members.contains(&TypeSpec::Null),
            }))
        }
        TypeSpec::Nullable(inner) => Some(ReflectionParameterTypeMetadata::Named(named(*inner, true))),
        _ => Some(ReflectionParameterTypeMetadata::Named(named(ty, ty == TypeSpec::Mixed))),
    }
}

/// Keeps declared class spelling, including the casing reported by PHP.
fn named(ty: TypeSpec, allows_null: bool) -> ReflectionNamedTypeMetadata {
    ReflectionNamedTypeMetadata {
        name: ty.to_string(),
        allows_null,
        is_builtin: !matches!(ty, TypeSpec::Class(_)),
    }
}

/// Constructs every PHP parameter, including optional parameters with an unavailable default.
pub(super) fn pgsql_parameters(
    contract: &PgsqlSignature,
    function: Option<ReflectionDeclaringFunctionMember>,
) -> Vec<ReflectionParameterMember> {
    contract.params.iter().enumerate().map(|(position, parameter)| {
        let ParamSpec { name, ty, default, by_ref } = *parameter;
        let type_metadata = pgsql_type(ty);
        let default_value = default.and_then(reflection_default);
        let default_constant = match default {
            Some(DefaultSpec::Constant(name)) => Some(name.to_owned()),
            _ => None,
        };
        ReflectionParameterMember {
            name: name.to_owned(), position: position as i64,
            declaring_class_name: None, declaring_function: function.clone(),
            doc_comment: None,
            attr_names: vec![], attr_args: vec![],
            is_optional: default.is_some(), is_variadic: false,
            is_passed_by_reference: by_ref, is_promoted: false,
            has_type: type_metadata.is_some(), is_array_type: ty == TypeSpec::Array,
            is_callable_type: ty == TypeSpec::Callable,
            allows_null: reflection_parameter_allows_null(type_metadata.is_some(), type_metadata.as_ref(), default_value.as_ref()),
            type_metadata, default_value,
            default_value_export: default_constant.clone(),
            default_value_constant_name: default_constant,
        }
    }).collect()
}

/// Converts pgsql's constrained default forms, including its symbolic mode constants.
fn reflection_default(value: DefaultSpec) -> Option<ReflectionParameterDefaultValue> {
    use ReflectionParameterDefaultValue as Value;
    Some(match value {
        DefaultSpec::Int(n) => Value::Int(n),
        DefaultSpec::Bool(b) => Value::Bool(b),
        DefaultSpec::Str(s) => Value::Str(s.to_owned()),
        DefaultSpec::Null => Value::Null,
        DefaultSpec::EmptyArray => Value::Array(vec![]),
        DefaultSpec::Expr("UNKNOWN") => return None,
        DefaultSpec::Constant(name) => {
            let constant = elephc_builtin_contract::lookup_constant(name)?;
            let elephc_builtin_contract::ConstValue::Int(value) = constant.value else { return None };
            Value::Int(value)
        }
        _ => return None,
    })
}
