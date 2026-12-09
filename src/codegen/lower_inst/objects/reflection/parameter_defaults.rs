//! Purpose:
//! Reflection parameter defaults and ReflectionType metadata conversion.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::reflection`.
//!
//! Key details:
//! - Preserves compile-time metadata, target-aware object layout, and ownership.

use super::*;

#[cfg(test)]
#[path = "parameter_defaults_tests.rs"]
mod parameter_defaults_tests;

#[cfg(test)]
std::thread_local! {
    /// Functions and closures `reflection_parameter_default_value` examined as default helpers.
    static DEFAULT_HELPER_CANDIDATES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Converts a supported parameter default expression into Reflection metadata.
pub(super) fn reflection_parameter_default_value(
    ctx: &FunctionContext<'_>,
    current_class: &str,
    current_info: Option<&crate::types::ClassInfo>,
    default: &Expr,
) -> Result<Option<ReflectionParameterDefaultValue>> {
    if let Some(value) = reflection_deferred_default_value(default) {
        return Ok(Some(value));
    }
    let helper_for_default = |function: &&crate::ir::Function| (function.lexical_class.is_none() && current_class.is_empty()
            || function.lexical_class.as_deref().is_some_and(|scope|
            scope == current_class || current_info.is_some_and(|info|
                info.method_impl_classes.values().chain(info.static_method_impl_classes.values())
                    .any(|owner| owner == scope))))
            && function.callable_default.as_ref()
                .is_some_and(|value| value == default && value.span == default.span);
    // A default that reads a deprecated constant has a reflection twin, which reports on every
    // call at the caller's line instead of consuming the parameter's own once flags. The module
    // indexes the helpers by the default's span, so only those few are examined.
    let helpers = || {
        ctx.module.callable_default_helpers_at(default.span)
            .inspect(|_| {
                #[cfg(test)]
                DEFAULT_HELPER_CANDIDATES.with(|count| count.set(count.get() + 1));
            })
            .filter(helper_for_default)
    };
    // One pass over the helpers at this span: the reflection twin wins, any other match is kept as
    // the fallback, so no candidate is examined twice.
    let mut fallback = None;
    let mut chosen = None;
    for function in helpers() {
        if crate::ir_lower::is_reflection_default_helper(&function.name) {
            chosen = Some(function);
            break;
        }
        fallback.get_or_insert(function);
    }
    if let Some(helper) = chosen.or(fallback) {
        return Ok(Some(ReflectionParameterDefaultValue::EirHelper(helper.name.clone())));
    }
    if let Some(value) =
        reflection_object_parameter_default_value(ctx, current_class, current_info, default)?
    {
        return Ok(Some(value));
    }
    if let Some(value) = reflection_literal_parameter_default_value(default) {
        return Ok(Some(value));
    }
    reflection_constant_parameter_default_value(ctx, current_class, current_info, default, false)
}

/// Retains the message from a compiler-generated lazy default Error without evaluating it.
pub(super) fn reflection_deferred_default_value(default: &Expr) -> Option<ReflectionParameterDefaultValue> {
    let ExprKind::Throw(exception) = &default.kind else { return None; };
    let ExprKind::NewObject { class_name, args } = &exception.kind else { return None; };
    let [Expr { kind: ExprKind::StringLiteral(message), .. }] = args.as_slice() else {
        return None;
    };
    (class_name.as_str() == "Error")
        .then(|| ReflectionParameterDefaultValue::DeferredError(message.clone()))
}

/// Converts a supported non-object parameter default expression into metadata.
pub(super) fn reflection_parameter_default_non_object_value(
    ctx: &FunctionContext<'_>,
    current_class: &str,
    current_info: Option<&crate::types::ClassInfo>,
    default: &Expr,
) -> Result<Option<ReflectionParameterDefaultValue>> {
    if let Some(value) = reflection_literal_parameter_default_non_object_value(default) {
        return Ok(Some(value));
    }
    reflection_constant_parameter_default_value(ctx, current_class, current_info, default, true)
}

/// Resolves class-scoped constants and nested arrays for both default-metadata paths.
///
/// `non_object` is the constructor-argument path, which keeps a literal fold free of objects.
fn reflection_constant_parameter_default_value(
    ctx: &FunctionContext<'_>,
    current_class: &str,
    current_info: Option<&crate::types::ClassInfo>,
    default: &Expr,
    non_object: bool,
) -> Result<Option<ReflectionParameterDefaultValue>> {
    if let Some(class_name) = undefined_constant_receiver(ctx, default) {
        // php evaluates the default only when asked, and a class nobody declares
        // (`NumberFormatter::TYPE_DOUBLE` without ext/intl, Laravel's `Number::parse()`) throws
        // `Class "NumberFormatter" not found` then. The object-default path retains the class
        // name and resolves it with a dynamic `new` at that moment, which throws exactly that.
        return Ok(Some(ReflectionParameterDefaultValue::Object {
            class_name,
            args: Vec::new(),
            written_args: Vec::new(),
        }));
    }
    let context = crate::codegen::const_default_values::ConstDefaultContext {
        module: ctx.module,
        current_class: (!current_class.is_empty()).then_some(current_class),
    };
    if let Some(kind) = crate::codegen::const_default_values::resolve_const_default(default, &context)
        .and_then(crate::codegen::const_default_values::resolved_literal_default)
    {
        let folded = Expr::new(kind, default.span);
        let literal = if non_object {
            reflection_literal_parameter_default_non_object_value(&folded)
        } else {
            reflection_literal_parameter_default_value(&folded)
        };
        // A fold that holds an enum case has no literal form: the constant evaluator below keeps
        // the singleton (`array $values = self::VALUES`, `E $e = E::A`).
        if literal.is_some() {
            return Ok(literal);
        }
    }
    match &default.kind {
        // Unsupported constant forms retain their source export without failing compilation.
        // Representable scalar and array values share the recursive constant evaluator.
        ExprKind::ConstRef(_)
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::ArrayLiteral(_)
        | ExprKind::ArrayLiteralAssoc(_) => Ok(
            reflection_constant_value(ctx, current_class, current_info, default, 0)
                .ok()
                .and_then(reflection_parameter_default_from_constant_value)
        ),
        _ => Ok(None),
    }
}

/// Returns the class a `Named::CONST` default reads when no class-like of that name exists in the
/// program or the selected profile.
fn undefined_constant_receiver(ctx: &FunctionContext<'_>, default: &Expr) -> Option<String> {
    let ExprKind::ScopedConstantAccess {
        receiver: StaticReceiver::Named(name),
        ..
    } = &default.kind
    else {
        return None;
    };
    let class_name = name.as_str().trim_start_matches('\\');
    let known = resolve_reflection_class(ctx, class_name).is_some()
        || resolve_reflection_interface(ctx, class_name).is_some()
        || resolve_reflection_trait(ctx, class_name).is_some()
        || ctx.module.enum_infos.contains_key(class_name)
        || crate::types::builtin_classes::lookup_profile_class(class_name).is_some();
    (!known).then(|| class_name.to_string())
}

/// Converts constructor arguments for object defaults, rejecting nested objects.
pub(super) fn reflection_literal_parameter_default_non_object_value(
    default: &Expr,
) -> Option<ReflectionParameterDefaultValue> {
    let value = reflection_literal_parameter_default_value(default)?;
    if reflection_default_value_contains_object(&value) {
        return None;
    }
    Some(value)
}

/// Returns whether a retained default contains an object value.
pub(super) fn reflection_default_value_contains_object(value: &ReflectionParameterDefaultValue) -> bool {
    match value {
        ReflectionParameterDefaultValue::Object { .. }
        | ReflectionParameterDefaultValue::EnumCase(_)
        // Its singleton reads are object materialization, even when the result is scalar.
        | ReflectionParameterDefaultValue::Evaluated { .. } => true,
        ReflectionParameterDefaultValue::Array(elements) => elements
            .iter()
            .any(reflection_default_value_contains_object),
        ReflectionParameterDefaultValue::AssocArray(entries) => entries
            .iter()
            .any(|entry| reflection_default_value_contains_object(&entry.value)),
        ReflectionParameterDefaultValue::Int(_)
        | ReflectionParameterDefaultValue::Bool(_)
        | ReflectionParameterDefaultValue::Float(_)
        | ReflectionParameterDefaultValue::Str(_)
        | ReflectionParameterDefaultValue::DeferredError(_)
        | ReflectionParameterDefaultValue::EirHelper(_)
        | ReflectionParameterDefaultValue::Null => false,
    }
}

/// Converts a literal parameter/property default expression into Reflection metadata.
pub(super) fn reflection_literal_parameter_default_value(
    default: &Expr,
) -> Option<ReflectionParameterDefaultValue> {
    if let Some(ExprKind::StringLiteral(value)) =
        crate::codegen::literal_defaults::fold_named_class_constant(&default.kind)
    {
        return Some(ReflectionParameterDefaultValue::Str(value));
    }
    if let Some(folded) = crate::types::fold_spreadless_mixed_array_literal(&default.kind, crate::codegen_support::compile_php_version()) {
        return reflection_literal_parameter_default_value(&Expr::new(folded, default.span));
    }
    match &default.kind {
        ExprKind::IntLiteral(value) => Some(ReflectionParameterDefaultValue::Int(*value)),
        ExprKind::BoolLiteral(value) => Some(ReflectionParameterDefaultValue::Bool(*value)),
        ExprKind::FloatLiteral(value) => Some(ReflectionParameterDefaultValue::Float(*value)),
        ExprKind::StringLiteral(value) => Some(ReflectionParameterDefaultValue::Str(value.clone())),
        ExprKind::Null => Some(ReflectionParameterDefaultValue::Null),
        ExprKind::ArrayLiteral(items) => items
            .iter()
            .map(reflection_literal_parameter_default_value)
            .collect::<Option<Vec<_>>>()
            .map(ReflectionParameterDefaultValue::Array),
        ExprKind::ArrayLiteralAssoc(entries) => reflection_assoc_array_default_value(entries),
        ExprKind::Negate(inner) => match &inner.kind {
            ExprKind::IntLiteral(value) => value
                .checked_neg()
                .map(ReflectionParameterDefaultValue::Int),
            ExprKind::FloatLiteral(value) => Some(ReflectionParameterDefaultValue::Float(-value)),
            _ => None,
        },
        _ => None,
    }
}

/// Converts an associative array literal into normalized Reflection default metadata.
pub(super) fn reflection_assoc_array_default_value(
    entries: &[(Expr, Expr)],
) -> Option<ReflectionParameterDefaultValue> {
    entries
        .iter()
        .map(|(key, value)| {
            let key = reflection_default_array_key(key)?;
            let value = reflection_literal_parameter_default_value(value)?;
            Some(ReflectionDefaultAssocEntry { key, value })
        })
        .collect::<Option<Vec<_>>>()
        .map(ReflectionParameterDefaultValue::AssocArray)
}

/// Converts one supported associative-array key expression into PHP-normalized metadata.
pub(super) fn reflection_default_array_key(key: &Expr) -> Option<ReflectionDefaultArrayKey> {
    if let Some(ExprKind::StringLiteral(value)) =
        crate::codegen::literal_defaults::fold_named_class_constant(&key.kind)
    {
        return reflection_default_string_array_key(&value);
    }
    match &key.kind {
        ExprKind::IntLiteral(value) => Some(ReflectionDefaultArrayKey::Int(*value)),
        ExprKind::BoolLiteral(value) => Some(ReflectionDefaultArrayKey::Int(i64::from(*value))),
        ExprKind::FloatLiteral(value) => {
            let key = crate::types::php_float_array_key(*value);
            Some(ReflectionDefaultArrayKey::Int(key))
        }
        ExprKind::StringLiteral(value) => reflection_default_string_array_key(value),
        ExprKind::Null => Some(ReflectionDefaultArrayKey::Str(String::new())),
        ExprKind::Negate(inner) => match &inner.kind {
            ExprKind::IntLiteral(value) => value.checked_neg().map(ReflectionDefaultArrayKey::Int),
            ExprKind::FloatLiteral(value) => {
                let negated = -*value;
                let key = crate::types::php_float_array_key(negated);
                Some(ReflectionDefaultArrayKey::Int(key))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Normalizes a string array key according to PHP integer-string key rules.
pub(super) fn reflection_default_string_array_key(value: &str) -> Option<ReflectionDefaultArrayKey> {
    let bytes = elephc_builtin_contract::string_literal::literal_bytes(value);
    if let Ok(decoded) = std::str::from_utf8(&bytes) {
        if is_php_integer_array_key(decoded) {
            return decoded.parse::<i64>().ok().map(ReflectionDefaultArrayKey::Int);
        }
    }
    Some(ReflectionDefaultArrayKey::Str(value.to_string()))
}

/// Converts scalar/null constant metadata into a parameter default value.
pub(super) fn reflection_parameter_default_from_constant_value(
    value: ReflectionConstantValue,
) -> Option<ReflectionParameterDefaultValue> {
    match value {
        ReflectionConstantValue::Int(value) => Some(ReflectionParameterDefaultValue::Int(value)),
        ReflectionConstantValue::Bool(value) => Some(ReflectionParameterDefaultValue::Bool(value)),
        ReflectionConstantValue::Float(value) => {
            Some(ReflectionParameterDefaultValue::Float(value))
        }
        ReflectionConstantValue::Str(value) => Some(ReflectionParameterDefaultValue::Str(value)),
        ReflectionConstantValue::Null => Some(ReflectionParameterDefaultValue::Null),
        // No static default to hand out: the value only exists as php's `Error`.
        ReflectionConstantValue::Undefined(_) => None,
        // An enum case inside a constant array default (`array $values = self::VALUES`): the
        // singleton is read when the default is materialized, like a bare `Enum::Case` default.
        ReflectionConstantValue::EnumCase { enum_name, case_name } => {
            Some(ReflectionParameterDefaultValue::EnumCase(
                crate::codegen::const_default_values::EnumCaseDefault {
                    evaluated: vec![(enum_name.clone(), case_name.clone())],
                    enum_name,
                    case_name,
                },
            ))
        }
        ReflectionConstantValue::Evaluated { value, enum_cases } => {
            Some(ReflectionParameterDefaultValue::Evaluated {
                value: Box::new(reflection_parameter_default_from_constant_value(*value)?),
                enum_cases,
            })
        }
        ReflectionConstantValue::Array(elements) => elements
            .into_iter()
            .map(reflection_parameter_default_from_constant_value)
            .collect::<Option<Vec<_>>>()
            .map(ReflectionParameterDefaultValue::Array),
        ReflectionConstantValue::AssocArray(entries) => entries
            .into_iter()
            .map(|entry| {
                Some(ReflectionDefaultAssocEntry {
                    key: entry.key,
                    value: reflection_parameter_default_from_constant_value(entry.value)?,
                })
            })
            .collect::<Option<Vec<_>>>()
            .map(ReflectionParameterDefaultValue::AssocArray),
    }
}

/// Returns PHP's constant-name metadata for parameter defaults that name a constant.
pub(super) fn reflection_parameter_default_constant_name(default: &Expr) -> Option<String> {
    match &default.kind {
        ExprKind::ConstRef(name) => Some(name.as_str().trim_start_matches('\\').to_string()),
        _ => crate::types::deferred_defaults::source_constant_name(default),
    }
}

/// Converts a normalized parameter type into a supported `ReflectionType` subset.
pub(super) fn reflection_parameter_type_metadata(
    type_expr: Option<&TypeExpr>,
    ty: &PhpType,
) -> Option<ReflectionParameterTypeMetadata> {
    // A declared type expression is the PHP-visible contract even when the parameter's ABI
    // slot is widened to `mixed` for runtime coercion. Synthetic preludes rely on this:
    // `finfo` and `?string` stay in `param_type_exprs` while their storage is boxed.
    if *ty == PhpType::Mixed {
        if let Some(type_expr) = type_expr {
            // A widened `mixed` ABI slot can still carry the source declaration in
            // `param_type_exprs`; reflection must report the declared syntax, not the
            // storage representation. A genuine `mixed` annotation falls through.
            let declared_mixed = matches!(
                type_expr,
                TypeExpr::Named(name)
                    if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("mixed")
            );
            if !declared_mixed {
                if let Some(metadata) = reflection_declared_type_metadata(type_expr) {
                    return Some(metadata);
                }
            }
        }
    }
    if let Some(TypeExpr::Intersection(members)) = type_expr {
        return reflection_intersection_type_metadata(members);
    }
    match ty {
        PhpType::Union(members) => reflection_union_or_nullable_type_metadata(members),
        _ => reflection_named_type_metadata(ty).map(ReflectionParameterTypeMetadata::Named),
    }
}

/// Converts a retained declared class-constant type into reflection metadata.
pub(super) fn reflection_declared_type_metadata(
    type_expr: &TypeExpr,
) -> Option<ReflectionParameterTypeMetadata> {
    match type_expr {
        TypeExpr::Nullable(inner) => {
            let mut metadata = reflection_named_type_metadata_from_type_expr(inner)?;
            metadata.allows_null = true;
            Some(ReflectionParameterTypeMetadata::Named(metadata))
        }
        TypeExpr::Union(members) => {
            let allows_null = members.iter().any(|member| matches!(member, TypeExpr::Void));
            let types = members
                .iter()
                .filter(|member| !matches!(member, TypeExpr::Void))
                .map(reflection_named_type_metadata_from_type_expr)
                .collect::<Option<Vec<_>>>()?;
            reflection_union_members_metadata(types, allows_null)
        }
        TypeExpr::Intersection(members) => reflection_intersection_type_metadata(members),
        _ => reflection_named_type_metadata_from_type_expr(type_expr)
            .map(ReflectionParameterTypeMetadata::Named),
    }
}

/// Returns a prelude-declared literal return type that the runtime `PhpType` widens.
pub(super) fn reflection_owner_return_type_metadata(
    owner: &str,
) -> Option<ReflectionParameterTypeMetadata> {
    crate::fileinfo_prelude::abi::reflection_return_type(owner)
        .map(|name| ReflectionParameterTypeMetadata::Named(
            reflection_builtin_named_type(name, false),
        ))
}

/// Converts a declared return type into the supported `ReflectionType` subset.
pub(super) fn reflection_return_type_metadata(sig: &FunctionSig) -> Option<ReflectionParameterTypeMetadata> {
    if !sig.declared_return {
        return None;
    }
    match &sig.return_type {
        PhpType::Void => Some(ReflectionParameterTypeMetadata::Named(
            reflection_builtin_named_type("void", false),
        )),
        PhpType::Never => Some(ReflectionParameterTypeMetadata::Named(
            reflection_builtin_named_type("never", false),
        )),
        PhpType::Union(members) => reflection_union_or_nullable_type_metadata(members),
        ty => reflection_named_type_metadata(ty).map(ReflectionParameterTypeMetadata::Named),
    }
}

/// Converts a method return contract while preserving reflection-visible late-bound `static`.
pub(super) fn reflection_method_return_type_metadata(
    sig: &FunctionSig,
    late_static_return: Option<&TypeExpr>,
) -> Option<ReflectionParameterTypeMetadata> {
    if sig.declared_return {
        if let Some(return_type) = late_static_return {
            // The declared-type path already orders the members as php does: named
            // class/interface members, then `static`, then builtins.
            return reflection_declared_type_metadata(return_type);
        }
    }
    reflection_return_type_metadata(sig)
}

/// Converts a normalized non-union parameter type into a simple `ReflectionNamedType`.
pub(super) fn reflection_named_type_metadata(ty: &PhpType) -> Option<ReflectionNamedTypeMetadata> {
    if ty.is_php_array() {
        return Some(reflection_builtin_named_type("array", false));
    }
    match ty {
        PhpType::Int => Some(reflection_builtin_named_type("int", false)),
        PhpType::Float => Some(reflection_builtin_named_type("float", false)),
        PhpType::Str => Some(reflection_builtin_named_type("string", false)),
        PhpType::Bool => Some(reflection_builtin_named_type("bool", false)),
        PhpType::False => Some(reflection_builtin_named_type("false", false)),
        PhpType::Iterable => Some(reflection_builtin_named_type("iterable", false)),
        PhpType::Mixed => Some(reflection_builtin_named_type("mixed", true)),
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            Some(reflection_builtin_named_type("array", false))
        }
        PhpType::Callable | PhpType::DeclaredCallable => {
            Some(reflection_builtin_named_type("callable", false))
        }
        PhpType::Object(name) if name.is_empty() => {
            Some(reflection_builtin_named_type("object", false))
        }
        PhpType::Object(name) => Some(ReflectionNamedTypeMetadata {
            name: name.clone(),
            allows_null: false,
            is_builtin: false,
        }),
        _ => None,
    }
}

/// Builds metadata for one builtin named type.
pub(super) fn reflection_builtin_named_type(name: &str, allows_null: bool) -> ReflectionNamedTypeMetadata {
    ReflectionNamedTypeMetadata {
        name: name.to_string(),
        allows_null,
        is_builtin: true,
    }
}

/// Handles `T|null` as a nullable named type and wider unions as `ReflectionUnionType`.
pub(super) fn reflection_union_or_nullable_type_metadata(
    members: &[PhpType],
) -> Option<ReflectionParameterTypeMetadata> {
    let allows_null = members.iter().any(|member| matches!(member, PhpType::Void));
    let types = members
        .iter()
        .filter(|member| !matches!(member, PhpType::Void))
        .map(reflection_named_type_metadata)
        .collect::<Option<Vec<_>>>()?;
    reflection_union_members_metadata(types, allows_null)
}

/// Builds php's `ReflectionNamedType` or `ReflectionUnionType` view of a union's members.
///
/// php does not keep the declared order: `zend_type_to_string()` and `getTypes()` list class and
/// interface members first (as declared), then `static`, then the builtins in one fixed order,
/// and `null` last -- `int|string|null` reflects as `string|int|null`. Inside a union `iterable`
/// is the alias `Traversable|array`. A nullable union lists `null` among `getTypes()`; a single
/// member with `null` is the nullable named type `?T`. Duplicate members (packed and keyed array
/// storage are one PHP `array`) collapse.
pub(super) fn reflection_union_members_metadata(
    members: Vec<ReflectionNamedTypeMetadata>,
    allows_null: bool,
) -> Option<ReflectionParameterTypeMetadata> {
    let expand_iterable = members.len() > 1;
    let mut types = Vec::<ReflectionNamedTypeMetadata>::new();
    for member in members {
        let expanded = if expand_iterable && member.is_builtin && member.name.eq_ignore_ascii_case("iterable") {
            vec![
                ReflectionNamedTypeMetadata {
                    name: "Traversable".to_string(),
                    allows_null: false,
                    is_builtin: false,
                },
                reflection_builtin_named_type("array", false),
            ]
        } else {
            vec![member]
        };
        for member in expanded {
            if !types.iter().any(|existing| {
                existing.is_builtin == member.is_builtin
                    && existing.name.eq_ignore_ascii_case(&member.name)
            }) {
                types.push(member);
            }
        }
    }
    if types.len() == 1 {
        let mut metadata = types.pop()?;
        metadata.allows_null = allows_null || metadata.allows_null;
        return Some(ReflectionParameterTypeMetadata::Named(metadata));
    }
    if types.is_empty() {
        return None;
    }
    // PHP prints union members in its own rank order, not the declared one; the stable sort keeps
    // the declared order among class and interface members.
    sort_union_members_like_php(&mut types);
    if allows_null {
        types.push(reflection_builtin_named_type("null", true));
    }
    Some(ReflectionParameterTypeMetadata::Union(ReflectionUnionTypeMetadata { types, allows_null }))
}

/// Converts a declared `A&B` type into `ReflectionIntersectionType` metadata.
pub(super) fn reflection_intersection_type_metadata(
    members: &[TypeExpr],
) -> Option<ReflectionParameterTypeMetadata> {
    let types = members
        .iter()
        .map(reflection_named_type_metadata_from_type_expr)
        .collect::<Option<Vec<_>>>()?;
    (!types.is_empty()).then_some(ReflectionParameterTypeMetadata::Intersection(
        ReflectionIntersectionTypeMetadata { types },
    ))
}

/// Converts one declared type atom into `ReflectionNamedType` metadata.
pub(super) fn reflection_named_type_metadata_from_type_expr(
    type_expr: &TypeExpr,
) -> Option<ReflectionNamedTypeMetadata> {
    match type_expr {
        TypeExpr::Int => Some(reflection_builtin_named_type("int", false)),
        TypeExpr::Float => Some(reflection_builtin_named_type("float", false)),
        TypeExpr::Bool => Some(reflection_builtin_named_type("bool", false)),
        TypeExpr::False => Some(reflection_builtin_named_type("false", false)),
        TypeExpr::Str => Some(reflection_builtin_named_type("string", false)),
        TypeExpr::Iterable => Some(reflection_builtin_named_type("iterable", false)),
        TypeExpr::Array(_) => Some(reflection_builtin_named_type("array", false)),
        TypeExpr::Named(name) => {
            let raw_name = name.as_str().trim_start_matches('\\');
            match raw_name.to_ascii_lowercase().as_str() {
                "array" | "callable" | "object" => {
                    Some(reflection_builtin_named_type(raw_name, false))
                }
                "mixed" => Some(reflection_builtin_named_type(raw_name, true)),
                _ => Some(ReflectionNamedTypeMetadata {
                    name: raw_name.to_string(),
                    allows_null: false,
                    is_builtin: false,
                }),
            }
        }
        _ => None,
    }
}

/// Orders a union's members the way PHP prints them, not the way they were declared.
///
/// PHP renders a union from its internal type mask, which has a fixed order, so `int|string`
/// prints as `string|int`. `ReflectionMethod::__toString()` already used this order (issue
/// #1080); the type OBJECT returned by `getType()` kept the declared one, so the same program
/// disagreed with itself:
///
/// ```text
/// echo (string) $p;             // Parameter #0 [ <required> string|int $v ]
/// echo (string) $p->getType();  // int|string
/// ```
///
/// The sort is stable, which is what keeps class names in their declared order among themselves:
/// they all share rank 0.
fn sort_union_members_like_php(types: &mut [ReflectionNamedTypeMetadata]) {
    types.sort_by_key(|member| {
        elephc_builtin_contract::reflection_format::union_member_rank(&member.name)
    });
}
