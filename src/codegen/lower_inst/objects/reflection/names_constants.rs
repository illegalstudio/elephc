//! Purpose:
//! Class-like names, constant evaluation, and empty metadata construction.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::reflection`.
//!
//! Key details:
//! - Preserves compile-time metadata, target-aware object layout, and ownership.
//! - Numeric operators delegate to the shared PHP-equivalent arithmetic folder.

use super::*;

#[cfg(test)]
#[path = "interface_method_names_tests.rs"]
mod interface_method_names_tests;

/// Returns the `__construct` member object metadata when the reflected class-like symbol has one.
pub(super) fn reflection_constructor_member(
    method_members: &[ReflectionListedMember],
) -> Option<ReflectionListedMember> {
    method_members
        .iter()
        .find(|member| php_symbol_key(&member.name) == "__construct")
        .cloned()
}

/// Returns the `__construct` member a class inherits from an ancestor that declares it PRIVATE.
///
/// A private method is not inherited, so the descendant's own method list — which is what
/// `getMethods()` and `method_exists()` answer from, and which PHP also reports as empty here —
/// carries no `__construct`. PHP's `getConstructor()` nevertheless returns a `ReflectionMethod`
/// on the DECLARING class, and `isInstantiable()` is `false` because that constructor is not
/// public. Both were wrong without this fallback: `getConstructor()` answered `null` and
/// `isInstantiable()` answered `true` (issue #869).
///
/// Built from the OWNER's `ClassInfo`, so the member's declaring class, visibility flags,
/// parameters and source lines are the ancestor's, exactly as PHP reports them. Returns `None`
/// for a class with no constructor anywhere in its chain, and for one whose own list already
/// carried the entry — that caller checks first.
pub(super) fn inherited_private_constructor_member(
    ctx: &FunctionContext<'_>,
    class_name: &str,
) -> Result<Option<ReflectionListedMember>> {
    let Some((owner_name, owner_info)) =
        crate::types::constructor_owner(&ctx.module.class_infos, class_name)
    else {
        return Ok(None);
    };
    if php_symbol_key(owner_name) == php_symbol_key(class_name) {
        return Ok(None);
    }
    // The failure is PROPAGATED, not swallowed into `None`. Building a member resolves the
    // owner's prototype and parameter defaults, and either can fail; answering "no constructor"
    // instead would turn a real metadata error into a silently wrong `isInstantiable() == true`,
    // where the ordinary method-member path reports it. `?` here matches that path.
    reflection_class_method_member(ctx, owner_name, owner_info, "__construct")
}

/// Builds common ReflectionMethod/ReflectionProperty predicate flags.
pub(super) fn reflection_member_flags(
    is_static: bool,
    visibility: &Visibility,
    is_final: bool,
    is_abstract: bool,
    is_readonly: bool,
    is_promoted: bool,
) -> ReflectionMemberFlags {
    ReflectionMemberFlags {
        is_static,
        is_public: visibility == &Visibility::Public,
        is_protected: visibility == &Visibility::Protected,
        is_private: visibility == &Visibility::Private,
        is_final,
        is_abstract,
        is_readonly,
        is_promoted,
        is_virtual: false,
        is_inherited: false,
    }
}

/// Returns interface method keys in PHP declaration order, followed by inherited methods.
pub(super) fn reflection_interface_method_names(
    ctx: &FunctionContext<'_>,
    interface_name: &str,
) -> Vec<String> {
    let Some(interface_name) = resolve_reflection_interface(ctx, interface_name) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    let mut visited = crate::fast_hash::FastSet::default();
    collect_reflection_interface_method_names(
        &ctx.module.interface_infos, interface_name, &mut names, &mut seen, &mut visited,
    );
    names
}

/// Visits each interface once, preserving depth-first declaration order across shared ancestors.
fn collect_reflection_interface_method_names(
    interfaces: &crate::fast_hash::FastMap<String, InterfaceInfo>,
    interface_name: &str,
    names: &mut Vec<String>,
    seen: &mut crate::fast_hash::FastSet<String>,
    visited: &mut crate::fast_hash::FastSet<String>,
) {
    if !visited.insert(php_symbol_key(interface_name.trim_start_matches('\\'))) {
        return;
    }
    let Some(info) = interfaces.get(interface_name) else {
        return;
    };
    push_unique_method_names(info.method_decls.iter().map(|method| &method.name), names, seen);
    for parent in &info.parents {
        collect_reflection_interface_method_names(interfaces, parent, names, seen, visited);
    }
    // Injected interfaces can carry signatures without source declarations.
    push_unique_method_names(info.method_order.iter(), names, seen);
    push_unique_method_names(info.static_method_order.iter(), names, seen);
    let mut remaining = info.methods.keys().chain(info.static_methods.keys()).collect::<Vec<_>>();
    remaining.sort_unstable();
    push_unique_method_names(remaining.into_iter(), names, seen);
}

/// Returns PHP case-sensitive property names declared by an interface and its parents.
pub(super) fn reflection_interface_property_names(
    ctx: &FunctionContext<'_>,
    interface_name: &str,
) -> Vec<String> {
    let Some(interface_name) = resolve_reflection_interface(ctx, interface_name) else {
        return Vec::new();
    };
    let Some(info) = ctx.module.interface_infos.get(interface_name) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    for property in info.properties.keys() {
        push_unique_property_name(property, &mut names, &mut seen);
    }
    names
}

/// Returns PHP case-sensitive constant names declared by an interface and its parents.
pub(super) fn reflection_interface_constant_names(
    ctx: &FunctionContext<'_>,
    interface_name: &str,
) -> Vec<String> {
    let Some(interface_name) = resolve_reflection_interface(ctx, interface_name) else {
        return Vec::new();
    };
    let Some(info) = ctx.module.interface_infos.get(interface_name) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut seen = crate::fast_hash::FastSet::default();
    for constant in declared_then_remaining(&info.constant_order, info.constants.keys()) {
        push_unique_constant_name(constant, &mut names, &mut seen);
    }
    names
}

/// Returns PHP case-insensitive direct method names declared by a trait.
pub(super) fn reflection_trait_method_names(ctx: &FunctionContext<'_>, trait_name: &str) -> Vec<String> {
    ctx.module
        .declared_trait_method_names
        .get(trait_name)
        .cloned()
        .unwrap_or_default()
}

/// Returns PHP case-sensitive direct property names declared by a trait.
pub(super) fn reflection_trait_property_names(ctx: &FunctionContext<'_>, trait_name: &str) -> Vec<String> {
    ctx.module
        .declared_trait_property_names
        .get(trait_name)
        .cloned()
        .unwrap_or_default()
}

/// Returns PHP case-sensitive direct constant names declared by a trait.
pub(super) fn reflection_trait_constant_names(ctx: &FunctionContext<'_>, trait_name: &str) -> Vec<String> {
    ctx.module
        .declared_trait_constant_names
        .get(trait_name)
        .cloned()
        .unwrap_or_default()
}

/// Appends lower-case method names while preserving first-seen order.
pub(super) fn push_unique_method_names<'a>(
    method_names: impl Iterator<Item = &'a String>,
    names: &mut Vec<String>,
    seen: &mut crate::fast_hash::FastSet<String>,
) {
    for method_name in method_names {
        let key = php_symbol_key(method_name);
        if seen.insert(key.clone()) {
            names.push(key);
        }
    }
}

/// Appends one case-sensitive property name while preserving first-seen order.
pub(super) fn push_unique_property_name(
    property_name: &str,
    names: &mut Vec<String>,
    seen: &mut crate::fast_hash::FastSet<String>,
) {
    if seen.insert(property_name.to_string()) {
        names.push(property_name.to_string());
    }
}

/// Appends one case-sensitive class constant name while preserving first-seen order.
pub(super) fn push_unique_constant_name(
    constant_name: &str,
    names: &mut Vec<String>,
    seen: &mut crate::fast_hash::FastSet<String>,
) {
    if seen.insert(constant_name.to_string()) {
        names.push(constant_name.to_string());
    }
}

/// Appends one constant metadata member while preserving first-seen order.
pub(super) fn push_unique_constant_member(
    constant_name: &str,
    value: ReflectionConstantValue,
    members: &mut Vec<ReflectionConstantMember>,
    seen: &mut crate::fast_hash::FastSet<String>,
) {
    if seen.insert(constant_name.to_string()) {
        members.push(ReflectionConstantMember {
            name: constant_name.to_string(),
            value,
        });
    }
}

#[cfg(test)]
thread_local! {
    /// Constant evaluations `class_constant_value` did not answer from its cache.
    pub(crate) static CLASS_CONSTANT_EVALUATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `reflection_constant_value` of the constant `constant` that `class` declares as `expr`,
/// evaluated once per module.
///
/// The Reflection metadata of every class walks up its ancestors and evaluates each inherited
/// constant again, in two member lists: a parent's constant arrays were folded once per
/// descendant and list (about 500 samples of a sampled one-core Symfony demo build). The value
/// depends only on the declaring class and the constant, so it is kept in the codegen state.
pub(super) fn class_constant_value(
    ctx: &FunctionContext<'_>,
    class: &str,
    info: Option<&crate::types::ClassInfo>,
    constant: &str,
    expr: &Expr,
) -> Result<ReflectionConstantValue> {
    let key = (class.to_string(), constant.to_string(), info.is_some());
    let cached = ctx.shared.reflection_constant_values.borrow().get(&key).map(|stored| {
        stored
            .as_ref()
            .and_then(|value| value.downcast_ref::<ReflectionConstantValue>())
            .cloned()
    });
    match cached {
        Some(Some(value)) => return Ok(value),
        // A failure is evaluated again for its error, which callers report or skip.
        Some(None) => return reflection_constant_value(ctx, class, info, expr, 0),
        None => {}
    }
    #[cfg(test)]
    CLASS_CONSTANT_EVALUATIONS.with(|count| count.set(count.get() + 1));
    let value = reflection_constant_value(ctx, class, info, expr, 0);
    let stored = value
        .as_ref()
        .ok()
        .map(|value| Box::new(value.clone()) as Box<dyn std::any::Any + Send>);
    ctx.shared.reflection_constant_values.borrow_mut().insert(key, stored);
    value
}

/// Evaluates one class/interface/trait constant expression for static Reflection metadata.
pub(super) fn reflection_constant_value(
    ctx: &FunctionContext<'_>,
    current_class: &str,
    current_info: Option<&crate::types::ClassInfo>,
    expr: &Expr,
    depth: usize,
) -> Result<ReflectionConstantValue> {
    // `depth` counts hops from one constant to another (`self::A`, `Foo::B`, a global
    // constant), which is where a self-referencing cycle loops; operators and array elements
    // pass it unchanged, since a flag set `self::F0 | ... | self::F23` or a long concatenation
    // nests one binary node per term and is finite by construction.
    if depth > 64 {
        return Err(CodegenIrError::unsupported(
            "deep recursive ReflectionClass constant metadata",
        ));
    }
    match &expr.kind {
        ExprKind::IntLiteral(value) => Ok(ReflectionConstantValue::Int(*value)),
        ExprKind::BoolLiteral(value) => Ok(ReflectionConstantValue::Bool(*value)),
        ExprKind::FloatLiteral(value) => Ok(ReflectionConstantValue::Float(*value)),
        ExprKind::StringLiteral(value) => Ok(ReflectionConstantValue::Str(value.clone())),
        ExprKind::Null => Ok(ReflectionConstantValue::Null),
        ExprKind::Negate(inner) => {
            match reflection_constant_value(ctx, current_class, current_info, inner, depth)? {
                ReflectionConstantValue::Int(value) => Ok(value.checked_neg()
                    .map(ReflectionConstantValue::Int)
                    .unwrap_or_else(|| ReflectionConstantValue::Float(-(value as f64)))),
                ReflectionConstantValue::Float(value) => Ok(ReflectionConstantValue::Float(-value)),
                other => Err(unsupported_reflection_constant_value(other)),
            }
        }
        ExprKind::BitNot(inner) => {
            match reflection_constant_value(ctx, current_class, current_info, inner, depth)? {
                ReflectionConstantValue::Int(value) => Ok(ReflectionConstantValue::Int(!value)),
                other => Err(unsupported_reflection_constant_value(other)),
            }
        }
        // php evaluates the chosen arm only, so an arm this evaluator cannot decide never
        // matters when the other one is taken.
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            let condition =
                reflection_constant_value(ctx, current_class, current_info, condition, depth)?;
            let chosen = if reflection_constant_condition(&condition)? { then_expr } else { else_expr };
            reflection_constant_value(ctx, current_class, current_info, chosen, depth)
        }
        ExprKind::ShortTernary { value, default } => {
            let value = reflection_constant_value(ctx, current_class, current_info, value, depth)?;
            if reflection_constant_condition(&value)? {
                Ok(value)
            } else {
                reflection_constant_value(ctx, current_class, current_info, default, depth)
            }
        }
        ExprKind::Not(inner) => {
            let value = reflection_constant_value(ctx, current_class, current_info, inner, depth)?;
            Ok(ReflectionConstantValue::Bool(!reflection_constant_condition(&value)?))
        }
        ExprKind::NullCoalesce { value, default } => {
            match reflection_constant_value(ctx, current_class, current_info, value, depth)? {
                ReflectionConstantValue::Null => {
                    reflection_constant_value(ctx, current_class, current_info, default, depth)
                }
                value => Ok(value),
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            let array = reflection_constant_value(ctx, current_class, current_info, array, depth)?;
            let index = reflection_constant_value(ctx, current_class, current_info, index, depth)?;
            let key = super::constant_arrays::reflection_constant_array_key(&index);
            key.and_then(|key| {
                reflection_array_entries(&array)
                    .into_iter()
                    .find(|entry| entry.key == key)
                    .map(|entry| entry.value)
            })
            .ok_or_else(|| {
                CodegenIrError::unsupported(format!(
                    "ReflectionClass constant metadata element of a {} value by a {} key",
                    reflection_constant_value_kind(&array),
                    reflection_constant_value_kind(&index)
                ))
            })
        }
        ExprKind::Cast { target, expr: inner } => {
            let value = reflection_constant_value(ctx, current_class, current_info, inner, depth)?;
            super::constant_operators::reflection_cast_constant_value(target, &value, expr.span)
                .ok_or_else(|| {
                    CodegenIrError::unsupported(format!(
                        "ReflectionClass constant metadata cast of a {} value",
                        reflection_constant_value_kind(&value)
                    ))
                })
        }
        ExprKind::BinaryOp { left, op, right } => reflection_binary_constant_value(
            ctx,
            current_class,
            current_info,
            left,
            op,
            right,
            depth + 1,
        ).or_else(|error| super::constant_resolved::reflection_resolved_constant_value(
            ctx, current_class, expr,
        ).ok_or(error)),
        ExprKind::ClassConstant { receiver } => {
            let class_name =
                reflection_static_receiver_name(current_class, current_info, receiver)?;
            Ok(ReflectionConstantValue::Str(crate::names::class_name_literal(&class_name)))
        }
        ExprKind::ScopedConstantAccess { receiver, name } => reflection_scoped_constant_value(
            ctx,
            current_class,
            current_info,
            receiver,
            name,
            depth + 1,
        ),
        // php 8.2: an enum case's `->value` / `->name` in a constant expression
        // (monolog's `const DEBUG = Level::Debug->value`).
        ExprKind::PropertyAccess { object, property }
            if matches!(property.as_str(), "value" | "name") =>
        {
            let case = reflection_constant_value(ctx, current_class, current_info, object, depth + 1)?;
            let ReflectionConstantValue::EnumCase { enum_name, case_name } = &case else {
                return Err(CodegenIrError::unsupported(format!(
                    "ReflectionClass constant metadata property ->{} of a {} value",
                    property,
                    reflection_constant_value_kind(&case)
                )));
            };
            if property == "name" {
                return Ok(ReflectionConstantValue::Str(case_name.clone()));
            }
            let backing = ctx
                .module
                .enum_infos
                .get(enum_name)
                .and_then(|info| info.cases.iter().find(|candidate| &candidate.name == case_name))
                .and_then(|case| case.value.clone());
            match backing {
                Some(crate::types::EnumCaseValue::Int(value)) => Ok(ReflectionConstantValue::Int(value)),
                Some(crate::types::EnumCaseValue::Str(value)) => Ok(ReflectionConstantValue::Str(value)),
                None => Err(CodegenIrError::unsupported(format!(
                    "ReflectionClass constant metadata ->value of pure enum case {enum_name}::{case_name}"
                ))),
            }
        }
        ExprKind::ConstRef(name) => {
            reflection_global_constant_value(ctx, name, expr.span, depth)
        }
        ExprKind::ArrayLiteral(elements) => {
            // A bare list may carry spread elements, which the parser leaves as `...source`
            // expressions; normalize to the entry list and share the entry fold.
            let entries: Vec<crate::parser::ast::ArrayEntry> = elements
                .iter()
                .map(|element| match &element.kind {
                    ExprKind::Spread(_) => {
                        crate::parser::ast::ArrayEntry::Spread(element.clone())
                    }
                    _ => crate::parser::ast::ArrayEntry::Value(element.clone()),
                })
                .collect();
            reflection_constant_array_entries_fold(
                ctx,
                current_class,
                current_info,
                &entries,
                depth,
            )
        }
        ExprKind::ArrayLiteralAssoc(pairs) => {
            let entries: Vec<crate::parser::ast::ArrayEntry> = pairs
                .iter()
                .map(|(key, value)| {
                    crate::parser::ast::ArrayEntry::Keyed(key.clone(), value.clone())
                })
                .collect();
            reflection_constant_array_entries_fold(
                ctx,
                current_class,
                current_info,
                &entries,
                depth,
            )
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            reflection_constant_array_entries_fold(
                ctx,
                current_class,
                current_info,
                entries,
                depth,
            )
        }
        // Projections, branch selectors and coalescing share the property-default folder.
        other => super::constant_resolved::reflection_resolved_constant_value(ctx, current_class, expr)
            .ok_or_else(|| CodegenIrError::unsupported(format!(
                "ReflectionClass constant metadata expression {:?}",
                other
            ))),
    }
}

/// The key/value entries of a constant array value, in order (a list's keys are its positions).
fn reflection_array_entries(value: &ReflectionConstantValue) -> Vec<ReflectionConstantAssocEntry> {
    match value {
        ReflectionConstantValue::Array(elements) => elements
            .iter()
            .enumerate()
            .map(|(index, element)| ReflectionConstantAssocEntry {
                key: ReflectionDefaultArrayKey::Int(index as i64),
                value: element.clone(),
            })
            .collect(),
        ReflectionConstantValue::AssocArray(entries) => entries.clone(),
        _ => Vec::new(),
    }
}

/// php's `$left + $right` on two constant arrays: every left entry, then each right entry whose
/// key the left does not hold. A result keyed `0..n` in order is a list again.
fn reflection_array_union(
    left: &ReflectionConstantValue,
    right: &ReflectionConstantValue,
) -> ReflectionConstantValue {
    let mut entries = reflection_array_entries(left);
    for entry in reflection_array_entries(right) {
        if !entries.iter().any(|existing| existing.key == entry.key) {
            entries.push(entry);
        }
    }
    let is_list = entries
        .iter()
        .enumerate()
        .all(|(index, entry)| entry.key == ReflectionDefaultArrayKey::Int(index as i64));
    if is_list {
        ReflectionConstantValue::Array(entries.into_iter().map(|entry| entry.value).collect())
    } else {
        ReflectionConstantValue::AssocArray(entries)
    }
}

/// Answers `left === right` for two scalar (or null) constant values, or `None` when either
/// side is not a scalar the evaluator decides (arrays, enum cases, undefined constants).
fn reflection_scalar_identity(
    left: &ReflectionConstantValue,
    right: &ReflectionConstantValue,
) -> Option<bool> {
    use ReflectionConstantValue as V;
    let scalar = |value: &V| matches!(value, V::Int(_) | V::Bool(_) | V::Float(_) | V::Str(_) | V::Null);
    if !scalar(left) || !scalar(right) {
        return None;
    }
    Some(match (left, right) {
        (V::Int(a), V::Int(b)) => a == b,
        (V::Bool(a), V::Bool(b)) => a == b,
        (V::Float(a), V::Float(b)) => a == b,
        (V::Str(a), V::Str(b)) => a == b,
        (V::Null, V::Null) => true,
        _ => false,
    })
}

/// php's truthiness of an evaluated constant, or the unsupported-value error for one it cannot
/// decide.
fn reflection_constant_condition(value: &ReflectionConstantValue) -> Result<bool> {
    super::constant_operators::reflection_constant_truthiness(value).ok_or_else(|| {
        CodegenIrError::unsupported(format!(
            "ReflectionClass constant metadata condition on a {} value",
            reflection_constant_value_kind(value)
        ))
    })
}

/// Evaluates one supported binary operator in a static Reflection constant expression.
pub(super) fn reflection_binary_constant_value(
    ctx: &FunctionContext<'_>,
    current_class: &str,
    current_info: Option<&crate::types::ClassInfo>,
    left: &Expr,
    op: &BinOp,
    right: &Expr,
    depth: usize,
) -> Result<ReflectionConstantValue> {
    let span = left.span;
    let left = reflection_constant_value(ctx, current_class, current_info, left, depth)?;
    let right = reflection_constant_value(ctx, current_class, current_info, right, depth)?;
    match (&left, op, &right) {
        (
            ReflectionConstantValue::Str(left),
            BinOp::Concat,
            ReflectionConstantValue::Str(right),
        ) => Ok(ReflectionConstantValue::Str(format!("{}{}", left, right))),
        (
            ReflectionConstantValue::Str(_) | ReflectionConstantValue::Int(_),
            BinOp::Concat,
            ReflectionConstantValue::Str(_) | ReflectionConstantValue::Int(_),
        ) => {
            let text = |value: &ReflectionConstantValue| match value {
                ReflectionConstantValue::Int(value) => value.to_string(),
                ReflectionConstantValue::Str(value) => value.clone(),
                _ => unreachable!(),
            };
            Ok(ReflectionConstantValue::Str(format!("{}{}", text(&left), text(&right))))
        }
        // Flag constants (`const ALL = self::A | self::B`, `1 << 3`).
        (
            ReflectionConstantValue::Int(left),
            BinOp::BitOr | BinOp::BitAnd | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight,
            ReflectionConstantValue::Int(right),
        ) if !matches!(op, BinOp::ShiftLeft | BinOp::ShiftRight) || (0..64).contains(right) => {
            Ok(ReflectionConstantValue::Int(match op {
                BinOp::BitOr => *left | *right,
                BinOp::BitAnd => *left & *right,
                BinOp::BitXor => *left ^ *right,
                BinOp::ShiftLeft => left.wrapping_shl(*right as u32),
                _ => *left >> *right,
            }))
        }
        // Array union (`self::OPTIONS_DEFAULTS + ['auth_ntlm' => null]` in symfony/http-client):
        // the left array's entries, then the right's entries under keys the left lacks. Before
        // the arithmetic arm, which answers `+` for numbers only.
        (
            ReflectionConstantValue::Array(_) | ReflectionConstantValue::AssocArray(_),
            BinOp::Add,
            ReflectionConstantValue::Array(_) | ReflectionConstantValue::AssocArray(_),
        ) => Ok(reflection_array_union(&left, &right)),
        (
            left,
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow,
            right,
        ) => super::constant_arithmetic::reflection_numeric_binary_constant_value(
            left, op, right, span,
        ).ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "ReflectionClass constant metadata binary value {:?} {:?} {:?}",
                reflection_constant_value_kind(left),
                op,
                reflection_constant_value_kind(right)
            ))
        }),
        // Identity of two scalars (`const IsWindows = PHP_OS_FAMILY === 'Windows'` in
        // nette/utils): php compares type and value, so `1 === 1.0` is false.
        (left, BinOp::StrictEq | BinOp::StrictNotEq, right)
            if reflection_scalar_identity(left, right).is_some() =>
        {
            let identical = reflection_scalar_identity(left, right).unwrap_or(false);
            Ok(ReflectionConstantValue::Bool(if matches!(op, BinOp::StrictEq) {
                identical
            } else {
                !identical
            }))
        }
        // Counts past the integer width: php shifts every bit out (`1 << 64` is 0, `-1 >> 64`
        // is -1); a negative count throws at run time and is left unsupported.
        (
            ReflectionConstantValue::Int(left),
            BinOp::ShiftLeft | BinOp::ShiftRight,
            ReflectionConstantValue::Int(right),
        ) if *right >= 64 => Ok(ReflectionConstantValue::Int(
            if matches!(op, BinOp::ShiftRight) && *left < 0 { -1 } else { 0 },
        )),
        // Comparison, logical operators and the string conversion of a float, bool or null
        // (`'x' . 1.5`): PHP's own rules, through the shared folder.
        (left, _, right) => super::constant_operators::reflection_operator_constant_value(
            left, op, right, span,
        )
        .ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "ReflectionClass constant metadata binary value {:?} {:?} {:?} in {}",
                reflection_constant_value_kind(left),
                op,
                reflection_constant_value_kind(right),
                current_class,
            ))
        }),
    }
}

/// Resolves and evaluates one scoped class/interface/trait constant value.
pub(super) fn reflection_scoped_constant_value(
    ctx: &FunctionContext<'_>,
    current_class: &str,
    current_info: Option<&crate::types::ClassInfo>,
    receiver: &StaticReceiver,
    constant_name: &str,
    depth: usize,
) -> Result<ReflectionConstantValue> {
    let class_name = reflection_static_receiver_name(current_class, current_info, receiver)?;
    if let Some((resolved_name, info)) = resolve_reflection_class(ctx, &class_name) {
        if let Some(value_expr) = info.constants.get(constant_name) {
            return reflection_constant_value(ctx, resolved_name, Some(info), value_expr, depth);
        }
        for interface_name in &info.interfaces {
            if let Some(value_expr) =
                reflection_interface_constant_expr(ctx, interface_name, constant_name)
            {
                return reflection_constant_value(ctx, interface_name, None, &value_expr, depth);
            }
        }
        // An inherited default (`protected string $sep = self::SEP` declared on an ancestor) is
        // evaluated in the descendant's scope: look the constant up through the ancestors.
        let mut ancestor = info.parent.clone();
        let mut hops = 0;
        while let Some(parent_name) = ancestor {
            hops += 1;
            if hops > 64 {
                break;
            }
            let Some((resolved_parent, parent_info)) = resolve_reflection_class(ctx, &parent_name)
            else {
                break;
            };
            if let Some(value_expr) = parent_info.constants.get(constant_name) {
                return reflection_constant_value(
                    ctx,
                    resolved_parent,
                    Some(parent_info),
                    value_expr,
                    depth,
                );
            }
            ancestor = parent_info.parent.clone();
        }
    }
    if let Some(interface_name) = resolve_reflection_interface(ctx, &class_name) {
        if let Some(value_expr) =
            reflection_interface_constant_expr(ctx, interface_name, constant_name)
        {
            return reflection_constant_value(ctx, interface_name, None, &value_expr, depth);
        }
    }
    if let Some(trait_name) = resolve_reflection_trait(ctx, &class_name) {
        if let Some(value_expr) = ctx
            .module
            .declared_trait_constants
            .get(trait_name)
            .and_then(|constants| constants.get(constant_name))
        {
            return reflection_constant_value(ctx, trait_name, None, value_expr, depth);
        }
    }
    if ctx
        .module
        .enum_infos
        .get(&class_name)
        .is_some_and(|info| info.cases.iter().any(|case| case.name == constant_name))
    {
        return Ok(ReflectionConstantValue::EnumCase {
            enum_name: class_name,
            case_name: constant_name.to_string(),
        });
    }
    Err(CodegenIrError::unsupported(format!(
        "ReflectionClass constant metadata for {}::{}",
        current_class, constant_name
    )))
}

/// Resolves and evaluates one global constant reference for static Reflection metadata.
///
/// The stored table carries no span of its own, so the synthesized expression takes
/// `span`, the reference site. Nested expressions inside the stored kind keep their
/// definition-site spans; only failures attributed to the top-level expression point at
/// the reference.
pub(super) fn reflection_global_constant_value(
    ctx: &FunctionContext<'_>,
    name: &crate::names::Name,
    span: crate::span::Span,
    depth: usize,
) -> Result<ReflectionConstantValue> {
    let Some(expr_kind) = ctx
        .module
        .global_constants
        .get(name.as_str())
        .or_else(|| ctx.module.global_constants.get(name.as_str().trim_start_matches('\\')))
        .map(|(expr_kind, _)| expr_kind.clone())
    else {
        // A `define()` the lowering folds into each read (one in a branch or a function) leaves no
        // entry in the global table; its value expression is the one the checker recorded.
        let bare = name.as_str().trim_start_matches('\\');
        if let Some(defined) = ctx.module.runtime_define_values.get(bare) {
            let expr = crate::parser::ast::Expr::new(defined.clone(), span);
            return reflection_constant_value(ctx, "", None, &expr, depth + 1);
        }
        // php resolves a class constant's initializer lazily: an undefined name fails only
        // when the value is materialized, which is where this variant raises php's `Error`.
        return Ok(ReflectionConstantValue::Undefined(
            name.as_str().trim_start_matches('\\').to_string(),
        ));
    };
    let expr = crate::parser::ast::Expr::new(expr_kind, span);
    reflection_constant_value(ctx, "", None, &expr, depth + 1)
}

/// Returns an interface constant expression, including inherited parent interfaces.
pub(super) fn reflection_interface_constant_expr(
    ctx: &FunctionContext<'_>,
    interface_name: &str,
    constant_name: &str,
) -> Option<Expr> {
    let mut visited = crate::fast_hash::FastSet::default();
    let mut queue = vec![interface_name.to_string()];
    while let Some(name) = queue.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        if let Some(info) = ctx.module.interface_infos.get(&name) {
            if let Some(value) = info.constants.get(constant_name) {
                return Some(value.clone());
            }
            queue.extend(info.parents.iter().cloned());
        }
    }
    None
}

/// Resolves a static receiver against the current reflected declaration.
pub(super) fn reflection_static_receiver_name(
    current_class: &str,
    current_info: Option<&crate::types::ClassInfo>,
    receiver: &StaticReceiver,
) -> Result<String> {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Dynamic(_) => Err(CodegenIrError::unsupported(
            "dynamic class receiver in reflection constant metadata",
        )),
        StaticReceiver::Named(name) => Ok(name.as_str().trim_start_matches('\\').to_string()),
        StaticReceiver::Self_ | StaticReceiver::Static => Ok(current_class.to_string()),
        StaticReceiver::Parent => current_info
            .and_then(|info| info.parent.clone())
            .ok_or_else(|| {
                CodegenIrError::unsupported(format!(
                    "ReflectionClass constant metadata parent receiver in {}",
                    current_class
                ))
            }),
    }
}

/// Returns a small label for unsupported constant-value diagnostics.
pub(super) fn reflection_constant_value_kind(value: &ReflectionConstantValue) -> &'static str {
    match value {
        ReflectionConstantValue::Int(_) => "int",
        ReflectionConstantValue::Bool(_) => "bool",
        ReflectionConstantValue::Float(_) => "float",
        ReflectionConstantValue::Str(_) => "string",
        ReflectionConstantValue::Null => "null",
        ReflectionConstantValue::EnumCase { .. } => "enum-case",
        ReflectionConstantValue::Evaluated { value, .. } => reflection_constant_value_kind(value),
        ReflectionConstantValue::Array(_) => "array",
        ReflectionConstantValue::AssocArray(_) => "assoc-array",
        ReflectionConstantValue::Undefined(_) => "undefined-constant",
    }
}

/// Reports an unsupported unary constant value while avoiding large debug output.
pub(super) fn unsupported_reflection_constant_value(value: ReflectionConstantValue) -> CodegenIrError {
    CodegenIrError::unsupported(format!(
        "ReflectionClass constant metadata unary value {}",
        reflection_constant_value_kind(&value)
    ))
}

/// Looks up class-constant metadata by PHP-style class name and case-sensitive constant name.
pub(super) fn resolve_reflection_class_constant<'a>(
    ctx: &'a FunctionContext<'_>,
    class_name: &str,
    constant_name: &str,
) -> Option<(&'a str, &'a crate::types::ClassInfo)> {
    let (resolved_name, info) = resolve_reflection_class(ctx, class_name)?;
    if info.constants.contains_key(constant_name) {
        return Some((resolved_name, info));
    }
    let parent = info.parent.as_deref()?;
    resolve_reflection_class_constant(ctx, parent, constant_name)
}

/// Looks up enum-case metadata by PHP-style enum name and case-sensitive case name.
pub(super) fn resolve_reflection_enum_case<'a>(
    ctx: &'a FunctionContext<'_>,
    enum_name: &str,
    case_name: &str,
) -> Option<(&'a str, &'a crate::types::EnumCaseInfo)> {
    let enum_key = php_symbol_key(enum_name.trim_start_matches('\\'));
    ctx.module
        .enum_infos
        .iter()
        .find(|(candidate, _)| php_symbol_key(candidate.trim_start_matches('\\')) == enum_key)
        .and_then(|(name, info)| {
            info.cases
                .iter()
                .find(|case| case.name == case_name)
                .map(|case| (name.as_str(), case))
        })
}

/// Returns a static Reflection value for a backed enum case, when present.
pub(super) fn reflection_enum_case_backing_value(case: &EnumCaseInfo) -> Option<ReflectionConstantValue> {
    match case.value.as_ref()? {
        EnumCaseValue::Int(value) => Some(ReflectionConstantValue::Int(*value)),
        EnumCaseValue::Str(value) => Some(ReflectionConstantValue::Str(value.clone())),
    }
}
