//! Purpose:
//! Folds representable PHP default expressions into one resolved constant value tree.
//! Owns the single definition of which defaults the backend can materialize at all.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::eval` default registration.
//! - `crate::codegen::runtime_callable_invoker::defaults` descriptor invoker metadata.
//! - Reflection property-default metadata folding and ReflectionClass constant metadata.
//! - Static property initialization and runtime class-name retention for static defaults.
//!
//! Key details:
//! - Resolution is PURE. Global constants come from `Module::global_constants`, which already
//!   holds the builtin catalog, and class-like constants follow PHP class, interface and trait
//!   ancestry. Executable-path defaults retain a runtime marker rather than a host path.
//! - The resolved tree is target-neutral. Enum results retain evaluated singleton reads when
//!   a projection or branch fold discards its source; property consumers preserve their order.
//!   Compact callable metadata excludes those reads because its ABI has no enum value tag.
//! - Constant recursion is bounded by `MAX_CONST_DEFAULT_DEPTH`, so a self-referential constant
//!   declines instead of recursing forever.
//! - Numeric values reuse the PHP-equivalent AST arithmetic folder, including integer division and power.

use crate::names::php_symbol_key;
use crate::ir::Module;
use crate::parser::ast::{BinOp, Expr, ExprKind, StaticReceiver};
use crate::types::{ClassInfo, InterfaceInfo};

mod arrays;
pub(in crate::codegen) use arrays::{resolve_array_const_default, resolve_literal_array_const_default_key};

#[cfg(test)]
mod tests;

/// Compact scalar kind for PHP `null` in a resolved default.
pub(in crate::codegen) const CONST_DEFAULT_NULL: i64 = 0;
/// Compact scalar kind for a PHP bool in a resolved default.
pub(in crate::codegen) const CONST_DEFAULT_BOOL: i64 = 1;
/// Compact scalar kind for a PHP int in a resolved default.
pub(in crate::codegen) const CONST_DEFAULT_INT: i64 = 2;
/// Compact scalar kind for a PHP float in a resolved default, carried as raw `f64` bits.
pub(in crate::codegen) const CONST_DEFAULT_FLOAT: i64 = 3;
/// Compact scalar kind for the empty PHP array in a resolved default.
pub(in crate::codegen) const CONST_DEFAULT_EMPTY_ARRAY: i64 = 4;
/// Runtime string default materialized from the generated program's executable path.
pub(in crate::codegen) const CONST_DEFAULT_EXECUTABLE_PATH: i64 = elephc_builtin_contract::EXECUTABLE_PATH_DEFAULT_KIND as i64;

/// Largest constructor argument count an object-valued default may carry.
pub(in crate::codegen) const MAX_CONST_DEFAULT_OBJECT_ARGS: usize = u8::MAX as usize;
/// Recursion bound for constant-backed default resolution.
pub(in crate::codegen) const MAX_CONST_DEFAULT_DEPTH: usize =
    crate::types::signatures::COMPACT_NATIVE_DEFAULT_MAX_DEPTH;

/// One fully resolved PHP default value.
#[derive(Clone, PartialEq)]
pub(in crate::codegen) enum ConstDefaultValue {
    Scalar {
        kind: i64,
        payload: i64,
    },
    String(String),
    EnumCase { enum_name: String, case_name: String },
    Evaluated { value: Box<ConstDefaultValue>, enum_cases: Vec<(String, String)> },
    Array(Vec<ConstDefaultArrayElement>),
    Object {
        class_name: String,
        args: Vec<ConstDefaultObjectArg>,
    },
}

/// A selected enum singleton and the ordered case reads required to evaluate its default.
#[derive(Clone)]
pub(in crate::codegen) struct EnumCaseDefault {
    pub(in crate::codegen) enum_name: String,
    pub(in crate::codegen) case_name: String,
    pub(in crate::codegen) evaluated: Vec<(String, String)>,
}

/// One element of an array-valued resolved default.
#[derive(Clone, PartialEq)]
pub(in crate::codegen) struct ConstDefaultArrayElement {
    pub(in crate::codegen) key: Option<ConstDefaultArrayKey>,
    pub(in crate::codegen) default: ConstDefaultValue,
}

/// Static PHP array key retained for an array-valued resolved default.
#[derive(Clone, PartialEq)]
pub(in crate::codegen) enum ConstDefaultArrayKey {
    Int(i64),
    String(String),
}

/// One constructor argument of an object-valued resolved default.
#[derive(Clone, PartialEq)]
pub(in crate::codegen) struct ConstDefaultObjectArg {
    pub(in crate::codegen) name: Option<String>,
    pub(in crate::codegen) default: ConstDefaultValue,
}

/// Scope a default expression resolves in: the module plus the enclosing class, if any.
#[derive(Clone, Copy)]
pub(in crate::codegen) struct ConstDefaultContext<'a> {
    pub(in crate::codegen) module: &'a Module,
    pub(in crate::codegen) current_class: Option<&'a str>,
    literal_only: bool,
}

impl<'a> ConstDefaultContext<'a> {
    /// Builds a resolution context for a global or class-like declaration.
    pub(in crate::codegen) fn new(module: &'a Module, current_class: Option<&'a str>) -> Self {
        Self { module, current_class, literal_only: false }
    }

    /// Builds a resolution context for a class-like member default.
    pub(in crate::codegen) fn for_class(module: &'a Module, class_name: &'a str) -> Self {
        Self::new(module, Some(class_name))
    }
}

/// Resolves one PHP default expression into a materializable constant value.
pub(in crate::codegen) fn resolve_const_default(
    expr: &Expr,
    context: &ConstDefaultContext<'_>,
) -> Option<ConstDefaultValue> {
    resolve_const_default_at(expr, context, 0)
}

/// Evaluates literal expressions, stopping at a reached constant read or object construction.
pub(in crate::codegen) fn resolve_literal_expression(
    expr: &Expr,
    module: &Module,
    current_class: Option<&str>,
) -> Option<ExprKind> {
    let context = ConstDefaultContext { module, current_class, literal_only: true };
    resolve_const_default(expr, &context).and_then(resolved_scalar_literal)
}

/// Resolves scalar global producers while preserving compound and opaque consumer contracts.
pub(in crate::codegen) fn materialized_global_constant(module: &Module, value: &Expr) -> Expr {
    let context = ConstDefaultContext::new(module, None);
    resolve_const_default(value, &context).and_then(resolved_scalar_literal)
        .map(|kind| value.with_kind(kind)).unwrap_or_else(|| value.clone())
}

/// Resolves an enum singleton default through bounded aliases in their declaration scope.
pub(in crate::codegen) fn resolve_enum_case_default(
    expr: &Expr, context: &ConstDefaultContext<'_>,
) -> Option<EnumCaseDefault> {
    let value = resolve_const_default(expr, context)?;
    let mut evaluated = Vec::new();
    collect_enum_reads(&value, &mut evaluated);
    match without_enum_effects(value) {
        ConstDefaultValue::EnumCase { enum_name, case_name } => {
            let selected = (enum_name.clone(), case_name.clone());
            if evaluated.last() != Some(&selected) { evaluated.push(selected); }
            Some(EnumCaseDefault { enum_name, case_name, evaluated })
        }
        _ => None,
    }
}

/// Resolves a scalar default whose evaluation reads enum singletons it then discards.
///
/// `E::A ? 1 : 2` folds to `1`, but PHP still materializes `E::A` first. Reflection keeps the
/// ordered reads beside the scalar literal; defaults without such reads return `None`.
pub(in crate::codegen) fn resolve_enum_read_scalar_default(
    expr: &Expr, context: &ConstDefaultContext<'_>,
) -> Option<(ExprKind, Vec<(String, String)>)> {
    let value = resolve_const_default(expr, context)?;
    let mut evaluated = Vec::new();
    collect_enum_reads(&value, &mut evaluated);
    if evaluated.is_empty() { return None; }
    resolved_scalar_literal(without_enum_effects(value)).map(|literal| (literal, evaluated))
}

/// Records first singleton accesses in PHP order; later cached reads have no creation effects.
fn collect_enum_reads(value: &ConstDefaultValue, reads: &mut Vec<(String, String)>) {
    match value {
        ConstDefaultValue::EnumCase { enum_name, case_name } => {
            let case = (enum_name.clone(), case_name.clone());
            if !reads.contains(&case) { reads.push(case); }
        }
        ConstDefaultValue::Evaluated { value, enum_cases } => {
            for case in enum_cases {
                if !reads.contains(case) { reads.push(case.clone()); }
            }
            collect_enum_reads(value, reads);
        }
        ConstDefaultValue::Array(elements) => {
            for element in elements { collect_enum_reads(&element.default, reads); }
        }
        ConstDefaultValue::Object { args, .. } => {
            for arg in args { collect_enum_reads(&arg.default, reads); }
        }
        _ => {}
    }
}

/// Retains evaluated enum reads when a fold discards their original expression tree.
fn with_enum_reads(value: ConstDefaultValue, enum_cases: Vec<(String, String)>) -> ConstDefaultValue {
    if enum_cases.is_empty() { value }
    else { ConstDefaultValue::Evaluated { value: Box::new(value), enum_cases } }
}

/// Extracts a folded value after its enum reads have been retained by the caller.
fn without_enum_effects(value: ConstDefaultValue) -> ConstDefaultValue {
    match value {
        ConstDefaultValue::Evaluated { value, .. } => without_enum_effects(*value),
        value => value,
    }
}

/// Keeps singleton lookups outside compact callable metadata that has no enum value tag.
pub(in crate::codegen) fn const_default_contains_enum(value: &ConstDefaultValue) -> bool {
    match value {
        ConstDefaultValue::EnumCase { .. } | ConstDefaultValue::Evaluated { .. } => true,
        ConstDefaultValue::Array(elements) => elements.iter().any(|element| const_default_contains_enum(&element.default)),
        ConstDefaultValue::Object { args, .. } => args.iter().any(|arg| const_default_contains_enum(&arg.default)),
        _ => false,
    }
}

/// Converts a resolved scalar to its PHP literal without changing its numeric type.
pub(in crate::codegen) fn resolved_scalar_literal(value: ConstDefaultValue) -> Option<ExprKind> {
    match value {
        ConstDefaultValue::String(value) => Some(ExprKind::StringLiteral(value)),
        ConstDefaultValue::Scalar { kind, payload } => match kind {
            CONST_DEFAULT_NULL => Some(ExprKind::Null),
            CONST_DEFAULT_BOOL => Some(ExprKind::BoolLiteral(payload != 0)),
            CONST_DEFAULT_INT => Some(ExprKind::IntLiteral(payload)),
            CONST_DEFAULT_FLOAT => Some(ExprKind::FloatLiteral(f64::from_bits(payload as u64))),
            _ => None,
        },
        _ => None,
    }
}

/// Restores resolved scalar and array trees for literal property storage without eager branches.
pub(in crate::codegen) fn resolved_literal_default(value: ConstDefaultValue) -> Option<ExprKind> {
    let elements = match value {
        ConstDefaultValue::Evaluated { .. } => return None,
        ConstDefaultValue::EnumCase { enum_name, case_name } =>
            return Some(ExprKind::ScopedConstantAccess {
                receiver: StaticReceiver::Named(enum_name.into()), name: case_name,
            }),
        ConstDefaultValue::Scalar { kind: CONST_DEFAULT_EMPTY_ARRAY, .. } =>
            return Some(ExprKind::ArrayLiteral(Vec::new())),
        ConstDefaultValue::Array(elements) => elements,
        value => return resolved_scalar_literal(value),
    };
    let span = crate::span::Span::synthetic();
    if elements.iter().all(|element| element.key.is_none()) {
        let items = elements.into_iter().map(|element|
            Some(Expr::new(resolved_literal_default(element.default)?, span)))
            .collect::<Option<Vec<_>>>()?;
        Some(ExprKind::ArrayLiteral(items))
    } else {
        let items = elements.into_iter().map(|element| {
            let key = match element.key? {
                ConstDefaultArrayKey::Int(value) => ExprKind::IntLiteral(value),
                ConstDefaultArrayKey::String(value) => ExprKind::StringLiteral(value),
            };
            Some((Expr::new(key, span), Expr::new(resolved_literal_default(element.default)?, span)))
        }).collect::<Option<Vec<_>>>()?;
        Some(ExprKind::ArrayLiteralAssoc(items))
    }
}

/// Folds `Enum::Case->value` / `Enum::Case->name` leaves in a default into their literals.
///
/// Static property initializers and reflection metadata consume literal defaults directly, so
/// the projections must be materialized before those paths run. Other expressions keep their
/// structure for the regular resolver and lowering. Only `ScopedConstantAccess` receivers are
/// folded; a dynamic property read is left untouched and declines literal materialization.
/// Returns the enum case reads performed by the folded path, in evaluation order, so callers
/// can materialize the same singletons php-src lazily creates.
pub(in crate::codegen) fn fold_enum_case_property_accesses(
    expr: &mut Expr,
    context: &ConstDefaultContext<'_>,
) -> Vec<(String, String)> {
    let mut reads = Vec::new();
    fold_enum_case_property_accesses_at(expr, context, 0, &mut reads);
    reads
}

/// Recurses through default constant-expression operands, bounded like the constant resolver.
fn fold_enum_case_property_accesses_at(
    expr: &mut Expr,
    context: &ConstDefaultContext<'_>,
    depth: usize,
    reads: &mut Vec<(String, String)>,
) {
    if depth > MAX_CONST_DEFAULT_DEPTH {
        return;
    }
    match &mut expr.kind {
        ExprKind::PropertyAccess { object, property }
        | ExprKind::NullsafePropertyAccess { object, property } => {
            fold_enum_case_property_accesses_at(object, context, depth + 1, reads);
            if let Some((literal, read)) = enum_case_property_literal(context, &object.kind, property) {
                if !reads.contains(&read) {
                    reads.push(read);
                }
                expr.kind = literal;
            }
        }
        ExprKind::ArrayLiteral(values) => {
            for value in values {
                fold_enum_case_property_accesses_at(value, context, depth + 1, reads);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                fold_enum_case_property_accesses_at(key, context, depth + 1, reads);
                fold_enum_case_property_accesses_at(value, context, depth + 1, reads);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for value in entry.exprs_mut() {
                    fold_enum_case_property_accesses_at(value, context, depth + 1, reads);
                }
            }
        }
        ExprKind::BinaryOp { left, op, right } => {
            fold_enum_case_property_accesses_at(left, context, depth + 1, reads);
            // `&&`, `||`, and `??` skip their right operand when the left one decides.
            let skip_right = matches!(*op, BinOp::And | BinOp::Or | BinOp::NullCoalesce)
                && resolve_const_default(left, context).is_some_and(|resolved| match *op {
                    BinOp::And => const_default_truthy(&resolved) == Some(false),
                    BinOp::Or => const_default_truthy(&resolved) == Some(true),
                    BinOp::NullCoalesce => !const_default_is_null(&resolved),
                    _ => false,
                });
            if !skip_right {
                fold_enum_case_property_accesses_at(right, context, depth + 1, reads);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            fold_enum_case_property_accesses_at(array, context, depth + 1, reads);
            fold_enum_case_property_accesses_at(index, context, depth + 1, reads);
        }
        ExprKind::NullCoalesce { value, default } => {
            fold_enum_case_property_accesses_at(value, context, depth + 1, reads);
            let skip_default = resolve_const_default(value, context)
                .is_some_and(|resolved| !const_default_is_null(&resolved));
            if !skip_default {
                fold_enum_case_property_accesses_at(default, context, depth + 1, reads);
            }
        }
        ExprKind::ShortTernary { value, default } => {
            fold_enum_case_property_accesses_at(value, context, depth + 1, reads);
            let skip_default = resolve_const_default(value, context)
                .and_then(|resolved| const_default_truthy(&resolved))
                .unwrap_or(false);
            if !skip_default {
                fold_enum_case_property_accesses_at(default, context, depth + 1, reads);
            }
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            fold_enum_case_property_accesses_at(condition, context, depth + 1, reads);
            match resolve_const_default(condition, context)
                .and_then(|resolved| const_default_truthy(&resolved))
            {
                Some(true) => {
                    fold_enum_case_property_accesses_at(then_expr, context, depth + 1, reads);
                }
                Some(false) => {
                    fold_enum_case_property_accesses_at(else_expr, context, depth + 1, reads);
                }
                // A non-constant condition cannot select a branch at compile time; fold both
                // so the literal materializers still see every projection.
                None => {
                    fold_enum_case_property_accesses_at(then_expr, context, depth + 1, reads);
                    fold_enum_case_property_accesses_at(else_expr, context, depth + 1, reads);
                }
            }
        }
        ExprKind::Match { subject, arms, default } => {
            fold_enum_case_property_accesses_at(subject, context, depth + 1, reads);
            for (conditions, result) in arms {
                for condition in conditions {
                    fold_enum_case_property_accesses_at(condition, context, depth + 1, reads);
                }
                fold_enum_case_property_accesses_at(result, context, depth + 1, reads);
            }
            if let Some(default) = default {
                fold_enum_case_property_accesses_at(default, context, depth + 1, reads);
            }
        }
        ExprKind::Negate(inner) | ExprKind::Not(inner) | ExprKind::BitNot(inner)
        | ExprKind::Spread(inner) | ExprKind::Cast { expr: inner, .. }
        | ExprKind::NamedArg { value: inner, .. } => {
            fold_enum_case_property_accesses_at(inner, context, depth + 1, reads);
        }
        _ => {}
    }
}

/// Returns the literal a `Enum::Case->value`/`->name` projection denotes and the case it reads.
fn enum_case_property_literal(
    context: &ConstDefaultContext<'_>,
    object: &ExprKind,
    property: &str,
) -> Option<(ExprKind, (String, String))> {
    let ExprKind::ScopedConstantAccess { receiver, name: case_name } = object else {
        return None;
    };
    let class_name = resolve_static_receiver_name(context, receiver)?;
    let (enum_name, info) = context
        .module
        .enum_infos
        .iter()
        .find(|(candidate, _)| php_symbol_key(candidate) == php_symbol_key(&class_name))?;
    let case = info.cases.iter().find(|case| case.name == *case_name)?;
    let literal = match property {
        "name" => ExprKind::StringLiteral(case.name.clone()),
        "value" => match case.value.as_ref()? {
            crate::types::EnumCaseValue::Int(value) => ExprKind::IntLiteral(*value),
            crate::types::EnumCaseValue::Str(value) => ExprKind::StringLiteral(value.clone()),
        },
        _ => return None,
    };
    Some((literal, (enum_name.clone(), case.name.clone())))
}

/// Resolves one PHP default expression while preserving the constant recursion limit.
pub(in crate::codegen) fn resolve_const_default_at(
    expr: &Expr,
    context: &ConstDefaultContext<'_>,
    depth: usize,
) -> Option<ConstDefaultValue> {
    if depth > MAX_CONST_DEFAULT_DEPTH {
        return None;
    }
    if let Some(binding) = expr.producer_binding {
        let mut original = expr.clone();
        original.producer_binding = None;
        let value = crate::optimize::with_expression_semantics(context.module.semantic_profile,
            expr.source_profile, || resolve_const_default_at(&original, context, depth))?;
        return Some(bind_producer_value(value, binding));
    }
    resolve_literal_const_default(expr)
        .or_else(|| resolve_object_const_default(expr, context, depth))
        .or_else(|| resolve_array_const_default(expr, context, depth))
        .or_else(|| resolve_constant_expression_const_default(expr, context, depth))
}

/// Applies the same producer integer widening to compact metadata without changing other kinds.
fn bind_producer_value(value: ConstDefaultValue, binding: crate::parser::ast::ProducerBinding) -> ConstDefaultValue {
    if binding != crate::parser::ast::ProducerBinding::IntegerToFloat { return value; }
    match value {
        ConstDefaultValue::Scalar { kind: CONST_DEFAULT_INT, payload } => ConstDefaultValue::Scalar {
            kind: CONST_DEFAULT_FLOAT, payload: (payload as f64).to_bits() as i64,
        },
        ConstDefaultValue::Evaluated { value, enum_cases } => ConstDefaultValue::Evaluated {
            value: Box::new(bind_producer_value(*value, binding)), enum_cases,
        },
        other => other,
    }
}

/// Resolves representable pure constant expressions into a constant value.
fn resolve_constant_expression_const_default(
    expr: &Expr,
    context: &ConstDefaultContext<'_>,
    depth: usize,
) -> Option<ConstDefaultValue> {
    match &expr.kind {
        ExprKind::ConstRef(name) if !context.literal_only => {
            resolve_global_constant_default(context, name, depth + 1)
        }
        ExprKind::ClassConstant { receiver } => {
            resolve_static_receiver_name(context, receiver)
                .map(|name| ConstDefaultValue::String(crate::names::class_name_literal(&name)))
        }
        ExprKind::ScopedConstantAccess { receiver, name } if !context.literal_only => {
            resolve_scoped_constant_default(context, receiver, name, depth + 1)
        }
        ExprKind::ArrayAccess { array, index } => {
            arrays::resolve_array_offset_default(array, index, context, depth + 1)
        }
        ExprKind::BinaryOp { left, op, right } => {
            resolve_binary_expression_default(left, op, right, context, depth + 1)
        }
        ExprKind::UnaryPlus(inner) => {
            let value = resolve_const_default_at(inner, context, depth + 1)?;
            let mut reads = Vec::new();
            collect_enum_reads(&value, &mut reads);
            let kind = resolved_scalar_literal(without_enum_effects(value))?;
            let number = crate::semantics::numeric::literal_unary_plus(&Expr::new(kind, inner.span))?;
            Some(with_enum_reads(resolve_literal_const_default(&number)?, reads))
        }
        ExprKind::Not(inner) => {
            let value = resolve_const_default_at(inner, context, depth + 1)?;
            let mut reads = Vec::new();
            collect_enum_reads(&value, &mut reads);
            Some(with_enum_reads(const_default_bool(!const_default_truthy(&value)?), reads))
        }
        ExprKind::BitNot(inner) => {
            const_default_int(inner, context, depth + 1).map(|value| const_default_int_value(!value))
        }
        ExprKind::NullCoalesce { value, default } => {
            let value = resolve_const_default_at(value, context, depth + 1)?;
            if const_default_is_null(&value) {
                let mut reads = Vec::new();
                collect_enum_reads(&value, &mut reads);
                Some(with_enum_reads(resolve_const_default_at(default, context, depth + 1)?, reads))
            } else {
                Some(value)
            }
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            let condition = resolve_const_default_at(condition, context, depth + 1)?;
            let mut reads = Vec::new();
            collect_enum_reads(&condition, &mut reads);
            let branch = if const_default_truthy(&condition)? { then_expr } else { else_expr };
            Some(with_enum_reads(resolve_const_default_at(branch, context, depth + 1)?, reads))
        }
        ExprKind::ShortTernary { value, default } => {
            let value = resolve_const_default_at(value, context, depth + 1)?;
            if const_default_truthy(&value)? {
                Some(value)
            } else {
                let mut reads = Vec::new();
                collect_enum_reads(&value, &mut reads);
                Some(with_enum_reads(resolve_const_default_at(default, context, depth + 1)?, reads))
            }
        }
        _ => None,
    }
}

/// Resolves one supported binary constant expression into a constant value.
fn resolve_binary_expression_default(
    left: &Expr,
    op: &BinOp,
    right: &Expr,
    context: &ConstDefaultContext<'_>,
    depth: usize,
) -> Option<ConstDefaultValue> {
    match op {
        BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow => {
            resolve_numeric_binary_default(left, op, right, context, depth + 1)
        }
        BinOp::Concat => {
            let left = const_default_string(left, context, depth + 1)?;
            let right = const_default_string(right, context, depth + 1)?;
            Some(ConstDefaultValue::String(format!("{left}{right}")))
        }
        BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => {
            let left = const_default_int(left, context, depth + 1)?;
            let right = const_default_int(right, context, depth + 1)?;
            let value = match op {
                BinOp::BitAnd => left & right,
                BinOp::BitOr => left | right,
                BinOp::BitXor => left ^ right,
                _ => unreachable!("bitwise default operator was prefiltered"),
            };
            Some(const_default_int_value(value))
        }
        BinOp::ShiftLeft | BinOp::ShiftRight => {
            let left = const_default_int(left, context, depth + 1)?;
            let right = u32::try_from(const_default_int(right, context, depth + 1)?).ok()?;
            let value = match op {
                BinOp::ShiftLeft => left.checked_shl(right),
                BinOp::ShiftRight => left.checked_shr(right),
                _ => unreachable!("shift default operator was prefiltered"),
            }?;
            Some(const_default_int_value(value))
        }
        BinOp::And | BinOp::Or | BinOp::Xor => {
            let left_value = resolve_const_default_at(left, context, depth + 1)?;
            let left = const_default_truthy(&left_value)?;
            let mut reads = Vec::new();
            collect_enum_reads(&left_value, &mut reads);
            if matches!(op, BinOp::And) && !left || matches!(op, BinOp::Or) && left {
                return Some(with_enum_reads(const_default_bool(left), reads));
            }
            let right_value = resolve_const_default_at(right, context, depth + 1)?;
            let right = const_default_truthy(&right_value)?;
            collect_enum_reads(&right_value, &mut reads);
            let value = match op {
                BinOp::And => left && right,
                BinOp::Or => left || right,
                BinOp::Xor => left ^ right,
                _ => unreachable!("logical default operator was prefiltered"),
            };
            Some(with_enum_reads(const_default_bool(value), reads))
        }
        BinOp::NullCoalesce => {
            let left = resolve_const_default_at(left, context, depth + 1)?;
            if const_default_is_null(&left) {
                let mut reads = Vec::new();
                collect_enum_reads(&left, &mut reads);
                Some(with_enum_reads(resolve_const_default_at(right, context, depth + 1)?, reads))
            } else {
                Some(left)
            }
        }
        _ => None,
    }
}

/// Resolves one supported arithmetic expression into a constant value.
fn resolve_numeric_binary_default(
    left: &Expr,
    op: &BinOp,
    right: &Expr,
    context: &ConstDefaultContext<'_>,
    depth: usize,
) -> Option<ConstDefaultValue> {
    let literal = |expr: &Expr| {
        let kind = resolved_scalar_literal(resolve_const_default_at(expr, context, depth + 1)?)?;
        let literal = expr.with_kind(kind);
        if let Some(rule) = crate::semantics::numeric::operand_rule(context.module.semantic_profile, expr.source_profile.mode, op) {
            let actual = crate::types::checker::infer_expr_type_syntactic(&literal, elephc_semantics::SemanticProfile::PERMISSIVE);
            if !rule.domain.allows(crate::semantics::numeric::value_kind(&actual)) { return None; }
        }
        // Full numeric strings, booleans and null normalize without warnings after domain checks.
        crate::semantics::numeric::literal_unary_plus(&literal)
    };
    let expression = Expr::new(ExprKind::BinaryOp {
        left: Box::new(literal(left)?), op: op.clone(), right: Box::new(literal(right)?),
    }, left.span);
    resolve_literal_const_default(&crate::optimize::fold_constant_expression(expression))
}

/// Builds one bool constant value.
pub(in crate::codegen) fn const_default_bool(value: bool) -> ConstDefaultValue {
    ConstDefaultValue::Scalar {
        kind: CONST_DEFAULT_BOOL,
        payload: i64::from(value),
    }
}

/// Builds one int constant value.
pub(in crate::codegen) fn const_default_int_value(value: i64) -> ConstDefaultValue {
    ConstDefaultValue::Scalar {
        kind: CONST_DEFAULT_INT,
        payload: value,
    }
}

/// Builds one float constant value, carried as raw `f64` bits.
pub(in crate::codegen) fn const_default_float(value: f64) -> ConstDefaultValue {
    ConstDefaultValue::Scalar {
        kind: CONST_DEFAULT_FLOAT,
        payload: value.to_bits() as i64,
    }
}

/// Builds the PHP `null` constant value.
pub(in crate::codegen) fn const_default_null() -> ConstDefaultValue {
    ConstDefaultValue::Scalar {
        kind: CONST_DEFAULT_NULL,
        payload: 0,
    }
}

/// Returns true when one resolved constant value is PHP `null`.
pub(in crate::codegen) fn const_default_is_null(default: &ConstDefaultValue) -> bool {
    if let ConstDefaultValue::Evaluated { value, .. } = default {
        return const_default_is_null(value);
    }
    matches!(
        default,
        ConstDefaultValue::Scalar {
            kind: CONST_DEFAULT_NULL,
            ..
        }
    )
}

/// Returns PHP truthiness for one resolved constant value.
pub(in crate::codegen) fn const_default_truthy(default: &ConstDefaultValue) -> Option<bool> {
    match default {
        ConstDefaultValue::Scalar {
            kind: CONST_DEFAULT_NULL,
            ..
        } => Some(false),
        ConstDefaultValue::Scalar {
            kind: CONST_DEFAULT_BOOL,
            payload,
        } => Some(*payload != 0),
        ConstDefaultValue::Scalar {
            kind: CONST_DEFAULT_INT,
            payload,
        } => Some(*payload != 0),
        ConstDefaultValue::Scalar {
            kind: CONST_DEFAULT_FLOAT,
            payload,
        } => Some(f64::from_bits(*payload as u64) != 0.0),
        ConstDefaultValue::Scalar {
            kind: CONST_DEFAULT_EMPTY_ARRAY,
            ..
        } => Some(false),
        ConstDefaultValue::String(value) => Some(!value.is_empty() && value != "0"),
        ConstDefaultValue::EnumCase { .. } => Some(true),
        ConstDefaultValue::Evaluated { value, .. } => const_default_truthy(value),
        ConstDefaultValue::Array(_) | ConstDefaultValue::Object { .. } => None,
        ConstDefaultValue::Scalar { .. } => None,
    }
}

/// Extracts an int value from one resolvable default expression.
fn const_default_int(
    expr: &Expr,
    context: &ConstDefaultContext<'_>,
    depth: usize,
) -> Option<i64> {
    match resolve_const_default_at(expr, context, depth)? {
        ConstDefaultValue::Scalar {
            kind: CONST_DEFAULT_INT,
            payload,
        } => Some(payload),
        _ => None,
    }
}

/// Extracts a string value from one resolvable default expression.
fn const_default_string(
    expr: &Expr,
    context: &ConstDefaultContext<'_>,
    depth: usize,
) -> Option<String> {
    match resolve_const_default_at(expr, context, depth)? {
        ConstDefaultValue::String(value) => Some(value),
        _ => None,
    }
}

/// Resolves scalar, string and empty-array literal defaults without any module lookup.
pub(in crate::codegen) fn resolve_literal_const_default(expr: &Expr) -> Option<ConstDefaultValue> {
    match &expr.kind {
        ExprKind::Null => Some(const_default_null()),
        ExprKind::BoolLiteral(value) => Some(const_default_bool(*value)),
        ExprKind::IntLiteral(value) => Some(const_default_int_value(*value)),
        ExprKind::FloatLiteral(value) => Some(const_default_float(*value)),
        ExprKind::StringLiteral(value) => Some(ConstDefaultValue::String(value.clone())),
        ExprKind::ArrayLiteral(elements) if elements.is_empty() => {
            Some(ConstDefaultValue::Scalar {
                kind: CONST_DEFAULT_EMPTY_ARRAY,
                payload: 0,
            })
        }
        ExprKind::UnaryPlus(inner) => crate::semantics::numeric::literal_unary_plus(inner)
            .and_then(|number| resolve_literal_const_default(&number)),
        ExprKind::Negate(inner) => resolve_negated_literal_default(inner),
        _ => None,
    }
}

/// Resolves a negated numeric literal default.
fn resolve_negated_literal_default(expr: &Expr) -> Option<ConstDefaultValue> {
    match &expr.kind {
        ExprKind::IntLiteral(value) => value.checked_neg().map(const_default_int_value),
        ExprKind::FloatLiteral(value) => Some(const_default_float(-*value)),
        _ => None,
    }
}

/// Resolves supported object-valued defaults into a constant value.
fn resolve_object_const_default(
    expr: &Expr,
    context: &ConstDefaultContext<'_>,
    depth: usize,
) -> Option<ConstDefaultValue> {
    if context.literal_only { return None; }
    let ExprKind::NewObject { class_name, args } = &expr.kind else {
        return None;
    };
    if args.len() > MAX_CONST_DEFAULT_OBJECT_ARGS {
        return None;
    }
    let mut default_args = Vec::with_capacity(args.len());
    for arg in args {
        default_args.push(resolve_object_const_default_arg(arg, context, depth + 1)?);
    }
    Some(ConstDefaultValue::Object {
        class_name: class_name.as_canonical(),
        args: default_args,
    })
}

/// Resolves one object-valued default constructor argument.
fn resolve_object_const_default_arg(
    expr: &Expr,
    context: &ConstDefaultContext<'_>,
    depth: usize,
) -> Option<ConstDefaultObjectArg> {
    match &expr.kind {
        ExprKind::NamedArg { name, value } => Some(ConstDefaultObjectArg {
            name: Some(name.clone()),
            default: resolve_const_default_at(value, context, depth + 1)?,
        }),
        ExprKind::Spread(_) => None,
        _ => Some(ConstDefaultObjectArg {
            name: None,
            default: resolve_const_default_at(expr, context, depth + 1)?,
        }),
    }
}

/// Classifies one string array key under the selected immutable profile.
pub(in crate::codegen) fn const_default_string_array_key(
    value: &str,
    profile: elephc_semantics::SemanticProfile,
) -> Option<ConstDefaultArrayKey> {
    let bytes = elephc_builtin_contract::string_literal::literal_bytes(value);
    if let elephc_semantics::array_keys::StringKey::Integer(value) =
        elephc_semantics::array_keys::classify_string_key(profile, &bytes) {
        return Some(ConstDefaultArrayKey::Int(value));
    }
    Some(ConstDefaultArrayKey::String(value.to_string()))
}

/// Resolves one global constant default expression.
fn resolve_global_constant_default(
    context: &ConstDefaultContext<'_>,
    name: &str,
    depth: usize,
) -> Option<ConstDefaultValue> {
    if elephc_builtin_contract::canonical_constant_name(name) == "PHP_BINARY" {
        return Some(ConstDefaultValue::Scalar { kind: CONST_DEFAULT_EXECUTABLE_PATH, payload: 0 });
    }
    let expr = context
        .module
        .global_constants
        .get(name)
        .or_else(|| {
            context
                .module
                .global_constants
                .get(name.trim_start_matches('\\'))
        })
        // Compact defaults have no resource tag; retain the alias for native resource materializers.
        .filter(|(_, ty)| !matches!(ty, crate::types::PhpType::Resource(_)))
        .map(|(expr, _)| expr.clone())?;
    resolve_const_default_at(&expr, context, depth + 1)
}

/// Resolves one class-like constant default expression.
fn resolve_scoped_constant_default(
    context: &ConstDefaultContext<'_>,
    receiver: &StaticReceiver,
    constant_name: &str,
    depth: usize,
) -> Option<ConstDefaultValue> {
    let class_name = resolve_static_receiver_name(context, receiver)?;
    if let Some((enum_name, _)) = context.module.enum_infos.iter().find(|(candidate, info)|
        php_symbol_key(candidate) == php_symbol_key(&class_name)
            && info.cases.iter().any(|case| case.name == constant_name))
    {
        return Some(ConstDefaultValue::EnumCase {
            enum_name: enum_name.clone(), case_name: constant_name.to_string(),
        });
    }
    if let Some((declaring_name, value)) =
        const_default_class_constant_expr(context.module, &class_name, constant_name)
    {
        let nested = ConstDefaultContext::for_class(context.module, declaring_name);
        return resolve_const_default_at(value, &nested, depth + 1);
    }
    if let Some((declaring_name, value)) =
        const_default_interface_constant_expr(context.module, &class_name, constant_name)
    {
        let nested = ConstDefaultContext::for_class(context.module, declaring_name);
        return resolve_const_default_at(value, &nested, depth + 1);
    }
    if let Some((declaring_name, value)) =
        const_default_trait_constant_expr(context.module, &class_name, constant_name)
    {
        let nested = ConstDefaultContext::for_class(context.module, declaring_name);
        return resolve_const_default_at(value, &nested, depth + 1);
    }
    None
}

/// Resolves `self`, `static`, `parent`, or a named receiver for default constants.
pub(in crate::codegen) fn resolve_static_receiver_name(
    context: &ConstDefaultContext<'_>,
    receiver: &StaticReceiver,
) -> Option<String> {
    match receiver {
        StaticReceiver::Named(name) => {
            Some(name.as_canonical().trim_start_matches('\\').to_string())
        }
        StaticReceiver::Self_ | StaticReceiver::Static => {
            context.current_class.map(str::to_string)
        }
        // A generic receiver is rewritten to its instantiated name before the checker runs, so
        // reaching one here means a template body that is walked and then stripped — it has no
        // constant to resolve.
        StaticReceiver::Generic(_) | StaticReceiver::Dynamic(_) => None,
        StaticReceiver::Parent => {
            let current = context.current_class?;
            resolve_const_default_class(context.module, current)
                .and_then(|(_, class_info)| class_info.parent.clone())
        }
    }
}

/// Looks up a class constant expression, including inherited interfaces and parent classes.
fn const_default_class_constant_expr<'a>(
    module: &'a Module,
    class_name: &str,
    constant_name: &str,
) -> Option<(&'a str, &'a Expr)> {
    let (resolved_name, class_info) = resolve_const_default_class(module, class_name)?;
    if let Some(value) = class_info.constants.get(constant_name) {
        return Some((resolved_name, value));
    }
    for interface_name in &class_info.interfaces {
        if let Some(value) =
            const_default_interface_constant_expr(module, interface_name, constant_name)
        {
            return Some(value);
        }
    }
    if let Some(parent_name) = class_info.parent.as_deref() {
        return const_default_class_constant_expr(module, parent_name, constant_name);
    }
    None
}

/// Looks up an interface constant expression, including inherited interfaces.
fn const_default_interface_constant_expr<'a>(
    module: &'a Module,
    interface_name: &str,
    constant_name: &str,
) -> Option<(&'a str, &'a Expr)> {
    let mut visited = std::collections::HashSet::new();
    let mut queue = vec![interface_name.to_string()];
    while let Some(name) = queue.pop() {
        let Some((resolved_name, interface_info)) = resolve_const_default_interface(module, &name)
        else {
            continue;
        };
        if !visited.insert(php_symbol_key(resolved_name.trim_start_matches('\\'))) {
            continue;
        }
        if let Some(value) = interface_info.constants.get(constant_name) {
            let owner = interface_info.constant_declaring_interfaces.get(constant_name)
                .map(String::as_str).unwrap_or(resolved_name);
            return Some((owner, value));
        }
        queue.extend(interface_info.parents.iter().cloned());
    }
    None
}

/// Looks up a direct trait constant expression by PHP-style trait name.
fn const_default_trait_constant_expr<'a>(
    module: &'a Module,
    trait_name: &str,
    constant_name: &str,
) -> Option<(&'a str, &'a Expr)> {
    let trait_key = php_symbol_key(trait_name.trim_start_matches('\\'));
    let resolved_name = module
        .trait_table
        .names
        .iter()
        .find(|candidate| php_symbol_key(candidate.trim_start_matches('\\')) == trait_key)?;
    let value = module
        .declared_trait_constants
        .get(resolved_name)
        .and_then(|constants| constants.get(constant_name))?;
    Some((resolved_name.as_str(), value))
}

/// Looks up class metadata by PHP-style case-insensitive name.
pub(in crate::codegen) fn resolve_const_default_class<'a>(
    module: &'a Module,
    class_name: &str,
) -> Option<(&'a str, &'a ClassInfo)> {
    let class_key = php_symbol_key(class_name.trim_start_matches('\\'));
    module
        .class_infos
        .iter()
        .find(|(candidate, _)| php_symbol_key(candidate.trim_start_matches('\\')) == class_key)
        .map(|(name, info)| (name.as_str(), info))
}

/// Looks up interface metadata by PHP-style case-insensitive name.
pub(in crate::codegen) fn resolve_const_default_interface<'a>(
    module: &'a Module,
    interface_name: &str,
) -> Option<(&'a str, &'a InterfaceInfo)> {
    let interface_key = php_symbol_key(interface_name.trim_start_matches('\\'));
    module
        .interface_infos
        .iter()
        .find(|(candidate, _)| php_symbol_key(candidate.trim_start_matches('\\')) == interface_key)
        .map(|(name, info)| (name.as_str(), info))
}
