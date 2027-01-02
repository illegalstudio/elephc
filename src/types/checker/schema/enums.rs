//! Purpose:
//! Validates schema enums declarations for the checker.
//! Turns parsed declarations into canonical metadata and rejects invalid contracts before code generation.
//!
//! Called from:
//! - `crate::types::checker::schema`
//!
//! Key details:
//! - Declaration metadata must align with name resolution, inheritance flattening, and runtime/codegen expectations.
//! - A backed case value of the wrong type or repeating an earlier case's value is an
//!   `EnumBuildError::CaseValue`: PHP only evaluates the cases when the enum is first used, so
//!   it is returned only when the rest of the declaration, `implements` list included, is valid,
//!   and the driver reports it after every declaration error.

use std::collections::{HashMap, HashSet};

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{ClassMethod, ExprKind, TypeExpr, Visibility};
use crate::types::{ClassInfo, EnumCaseInfo, EnumCaseValue, EnumInfo, FunctionSig, PhpType};

use super::super::Checker;
use super::classes::{
    collect_attribute_args, collect_attribute_names, resolve_lexical_class_value,
    validate_method_shape,
};
use super::const_expr_forms::validate_constant_expression;
use super::enum_backing::{fold_backing_value, FoldedBacking};
use super::repeated_interfaces::reject_repeated_interface;
use super::validation::build_method_sig;

/// Propagates concrete return types from overrides to their abstract parent declarations.
///
/// Iterates classes in reverse class-ID order so that subclasses override before their parents.
/// For each instance and static method in a class, walks up the inheritance chain until it finds
/// a parent that does NOT have an implementation for that method — the abstract declaration that
/// needs the return type filled in. Skips parents that already have explicit implementations.
///
/// An override reached through a return adapter leaves the declaration alone: the adapter converts
/// to the declaration's own type, which every other override shares.
///
/// Inputs:
/// - `checker.classes`: populated class metadata including methods, static_methods, parent chain
///
/// Side effects: Mutates `parent_sig.return_type` on abstract method signatures in checker.classes.
pub(crate) fn propagate_abstract_return_types(checker: &mut Checker) {
    let mut sorted_classes: Vec<(String, u64)> = checker
        .classes
        .iter()
        .map(|(name, info)| (name.clone(), info.class_id))
        .collect();
    sorted_classes.sort_by_key(|(_, class_id)| std::cmp::Reverse(*class_id));

    for (class_name, _) in sorted_classes {
        let Some(class_info) = checker.classes.get(&class_name).cloned() else {
            continue;
        };

        for (method_name, sig) in &class_info.methods {
            if returns_through_adapter(&class_info, method_name, sig, false) {
                continue;
            }
            let mut parent_name = class_info.parent.clone();
            while let Some(name) = parent_name {
                let Some(parent_info) = checker.classes.get(&name).cloned() else {
                    break;
                };
                if !parent_info.methods.contains_key(method_name) {
                    break;
                }
                if parent_info.method_impl_classes.contains_key(method_name) {
                    break;
                }
                if let Some(parent_mut) = checker.classes.get_mut(&name) {
                    if let Some(parent_sig) = parent_mut.methods.get_mut(method_name) {
                        // The call site converts a reference result for a by-value declaration.
                        if parent_sig.by_ref_return || !sig.by_ref_return {
                            parent_sig.return_type = sig.return_type.clone();
                        }
                    }
                }
                parent_name = parent_info.parent.clone();
            }
        }

        for (method_name, sig) in &class_info.static_methods {
            if returns_through_adapter(&class_info, method_name, sig, true) {
                continue;
            }
            let mut parent_name = class_info.parent.clone();
            while let Some(name) = parent_name {
                let Some(parent_info) = checker.classes.get(&name).cloned() else {
                    break;
                };
                if !parent_info.static_methods.contains_key(method_name) {
                    break;
                }
                if parent_info
                    .static_method_impl_classes
                    .contains_key(method_name)
                {
                    break;
                }
                if let Some(parent_mut) = checker.classes.get_mut(&name) {
                    if let Some(parent_sig) = parent_mut.static_methods.get_mut(method_name) {
                        // The call site converts a reference result for a by-value declaration.
                        if parent_sig.by_ref_return || !sig.by_ref_return {
                            parent_sig.return_type = sig.return_type.clone();
                        }
                    }
                }
                parent_name = parent_info.parent.clone();
            }
        }
    }
}

/// Returns whether callers typed as an ancestor get `method_name`'s result converted to the
/// ancestor's return type by a retired vtable slot.
///
/// A `never` override has no result to convert, and must not make its siblings' callers `never`.
fn returns_through_adapter(
    class_info: &ClassInfo,
    method_name: &str,
    sig: &FunctionSig,
    is_static: bool,
) -> bool {
    matches!(sig.return_type, PhpType::Never)
        || class_info
            .narrowed_slots(is_static)
            .values()
            .any(|slot| slot.method == method_name)
}

/// Why `build_enum_info` rejected an enum declaration.
#[derive(Debug)]
pub(crate) enum EnumBuildError {
    /// An error PHP raises while it compiles or declares the enum.
    Declaration(CompileError),
    /// A backed case value of the wrong type, or repeating an earlier case's value, which PHP
    /// only raises when the enum's cases are first used (`Duplicate value in enum E for cases A
    /// and B`), after every declaration error.
    CaseValue(CompileError),
}

impl From<CompileError> for EnumBuildError {
    /// Wraps an error raised while declaring the enum.
    fn from(error: CompileError) -> Self {
        Self::Declaration(error)
    }
}

/// Validates and builds metadata for a single enum declaration.
///
/// Checks for duplicate class/enum/interface names, validates backing type (int or string only),
/// ensures pure enums have no case values and backed enums require values, rejects duplicate
/// case names, duplicate backing values, forbidden magic methods, and invalid `UnitEnum`/`BackedEnum` implementations, and
/// constructs the `EnumInfo` plus a parallel `ClassInfo` with synthesized `cases()`, `from()`, and
/// `tryFrom()` static methods.
///
/// Inputs:
/// - `name`: enum identifier
/// - `backing_type`: optional `TypeExpr` for backed enums
/// - `cases`: parsed enum case declarations
/// - `user_methods`: flattened methods and imported trait requirements
/// - `declared_methods`: raw enum declarations, excluding imported trait requirements
/// - `user_constants`: flattened constants, including trait imports
/// - `declared_constants`: constants written directly in the enum, for reflection order
/// - `span`: source location for error reporting
/// - `is_internal`: whether compiler-generated source declared the enum (`ClassInfo::is_internal`)
/// - `used_traits` / `trait_aliases`: flattened direct enum trait-use metadata
/// - `attributes`: the declaration's own attribute groups, recorded for reflection
/// - `global_constants`: source `const` declarations, used to fold constant-expression case values
/// - `checker`: type checker state (classes, interfaces, enums, resolve_type_expr)
/// - `next_class_id`: incrementing class ID counter
///
/// Returns: `Ok(())` on success, `EnumBuildError` for an invalid declaration or case value.
///
/// Side effects:
/// - Inserts `ClassInfo` into `checker.classes` with synthesized methods
/// - Inserts `EnumInfo` into `checker.enums`
/// - Increments `*next_class_id`
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_enum_info(
    name: &str,
    backing_type: Option<&crate::parser::ast::TypeExpr>,
    cases: &[crate::parser::ast::EnumCaseDecl],
    implements: &[crate::names::Name],
    user_methods: &[crate::parser::ast::ClassMethod],
    declared_methods: &[crate::parser::ast::ClassMethod],
    user_constants: &[crate::parser::ast::ClassConst],
    declared_constants: &[crate::parser::ast::ClassConst],
    used_traits: &[String],
    trait_aliases: &[(String, String)],
    attributes: &[crate::parser::ast::AttributeGroup],
    span: crate::span::Span,
    is_internal: bool,
    global_constants: &HashMap<String, crate::parser::ast::Expr>,
    checker: &mut Checker,
    next_class_id: &mut u64,
) -> Result<(), EnumBuildError> {
    let enum_key = php_symbol_key(name);
    if checker
        .classes
        .keys()
        .any(|existing| php_symbol_key(existing) == enum_key)
        || checker
            .interfaces
            .keys()
            .any(|existing| php_symbol_key(existing) == enum_key)
        || checker
            .enums
            .keys()
            .any(|existing| php_symbol_key(existing) == enum_key)
    {
        return Err(CompileError::new(
            span,
            &format!("Duplicate class or enum declaration: {}", name),
        ).into());
    }

    for method in user_methods {
        validate_method_shape(name, method)?;
    }
    if let Some(method) = declared_methods.iter().find(|method| method.is_abstract)
        .or_else(|| user_methods.iter().find(|method| method.is_abstract
            && !(backing_type.is_some() && method.is_static
                && matches!(php_symbol_key(&method.name).as_str(), "from" | "tryfrom"))))
    {
        return Err(CompileError::new(
            method.span,
            &format!("Enum method {}::{} cannot be abstract", name, method.name),
        ).into());
    }

    let resolved_backing = match backing_type {
        Some(backing_type) => {
            let resolved = checker.resolve_type_expr(backing_type, span)?;
            match resolved {
                PhpType::Int | PhpType::Str => Some(resolved),
                _ => {
                    return Err(CompileError::new(
                        span,
                        "Enum backing type must be int or string",
                    ).into())
                }
            }
        }
        None => None,
    };

    let mut seen_case_names = HashSet::new();
    // Each backing value maps to the first case that declared it, for PHP's
    // "Duplicate value in enum E for cases A and B".
    let mut seen_int_values: HashMap<i64, String> = HashMap::new();
    let mut seen_string_values: HashMap<String, String> = HashMap::new();
    let mut enum_cases = Vec::new();
    // The first case value error waits until the declaration is otherwise valid: PHP reports
    // every body and interface error at compile time, and a case value only at first use.
    let mut case_value_error: Option<CompileError> = None;
    for case in cases {
        if !seen_case_names.insert(case.name.clone()) {
            return Err(CompileError::new(
                case.span,
                &format!("Duplicate enum case: {}::{}", name, case.name),
            ).into());
        }

        let mut deprecated_mt_rand_php = false;
        if let (Some(_), Some(expr)) = (&resolved_backing, &case.value) {
            validate_constant_expression(expr)?;
        }
        let value = match (&resolved_backing, &case.value) {
            (None, None) => None,
            (None, Some(_)) => {
                return Err(CompileError::new(
                    case.span,
                    "Pure enum cases cannot declare a backing value",
                ).into())
            }
            (Some(_), None) => {
                return Err(CompileError::new(
                    case.span,
                    "Backed enum cases must declare a value",
                ).into())
            }
            (Some(PhpType::Int), Some(expr))
                if matches!(&expr.kind, ExprKind::ConstRef(reference)
                    if reference.as_str().trim_start_matches('\\') == "MT_RAND_PHP") =>
            {
                // php-src accepts the deprecated constant as an int backing value and
                // raises `E_DEPRECATED` when the case is first fetched.
                if let Some(first) = seen_int_values.insert(1, case.name.clone()) {
                    case_value_error.get_or_insert_with(|| duplicate_backing_value(name, &first, case));
                    continue;
                }
                deprecated_mt_rand_php = true;
                Some(EnumCaseValue::Int(1))
            }
            (Some(PhpType::Int), Some(expr)) => match fold_backing_value(
                checker, global_constants, name, expr,
            ) {
                Some(FoldedBacking::Int(value)) => {
                    if let Some(first) = seen_int_values.insert(value, case.name.clone()) {
                        case_value_error.get_or_insert_with(|| duplicate_backing_value(name, &first, case));
                        continue;
                    }
                    Some(EnumCaseValue::Int(value))
                }
                folded => {
                    case_value_error.get_or_insert_with(|| mismatched_backing_value(name, case, folded, "int"));
                    continue;
                }
            },
            (Some(PhpType::Str), Some(expr)) => match fold_backing_value(
                checker, global_constants, name, expr,
            ) {
                Some(FoldedBacking::Str(value)) => {
                    if let Some(first) = seen_string_values.insert(value.clone(), case.name.clone()) {
                        case_value_error.get_or_insert_with(|| duplicate_backing_value(name, &first, case));
                        continue;
                    }
                    Some(EnumCaseValue::Str(value))
                }
                folded => {
                    case_value_error.get_or_insert_with(|| mismatched_backing_value(name, case, folded, "string"));
                    continue;
                }
            },
            _ => unreachable!("enum backing type already validated"),
        };

        enum_cases.push(EnumCaseInfo {
            name: case.name.clone(),
            value,
            span: Some(case.span),
            deprecated_mt_rand_php,
            attribute_names: collect_attribute_names(&case.attributes),
            attribute_args: collect_attribute_args(&case.attributes),
        });
    }

    for constant in user_constants {
        if seen_case_names.contains(&constant.name) {
            return Err(CompileError::new(
                constant.span,
                &format!("Enum constant {}::{} conflicts with enum case", name, constant.name),
            ).into());
        }
    }

    // PHP compiles the enum body before linking its interfaces.
    validate_enum_interface_names(name, implements, resolved_backing.is_some(), span, checker)?;
    if let Some(error) = case_value_error {
        // This enum never reaches the driver's own call, and PHP reports the method first.
        reject_forbidden_magic_methods(name, user_methods)?;
        return Err(EnumBuildError::CaseValue(error));
    }

    insert_enum_metadata(
        name,
        resolved_backing,
        enum_cases,
        implements,
        user_methods,
        user_constants,
        used_traits,
        trait_aliases,
        span,
        is_internal,
        checker,
        next_class_id,
    )?;
    // PHP keeps cases and constants in one table, in declaration order: `case B; const X;
    // case A;` reflects as B, X, A. The parser keeps them in two lists, so their source spans
    // are what interleaves them back.
    let mut declared: Vec<(crate::span::Span, String)> = cases
        .iter()
        .map(|case| (case.span, case.name.clone()))
        .chain(declared_constants.iter().map(|constant| (constant.span, constant.name.clone())))
        .collect();
    declared.sort_by_key(|(span, _)| (span.line, span.col));
    if let Some(class_info) = checker.classes.get_mut(name) {
        class_info.constant_order = declared.into_iter().map(|(_, name)| name).collect();
        // Trait constants follow the enum's own declarations, regardless of their original spans.
        for constant in user_constants {
            if !class_info.constant_order.contains(&constant.name) {
                class_info.constant_order.push(constant.name.clone());
            }
        }
        // The declaration's own attributes (`#[A] enum E {}`), which `ReflectionEnum` and
        // `ReflectionClass` report like a class's.
        class_info.attribute_names = collect_attribute_names(attributes);
        class_info.attribute_args = collect_attribute_args(attributes);
    }
    Ok(())
}

/// Rejects repeated `implements` names and names that conflict with the enum's implicit interfaces.
///
/// PHP appends `UnitEnum`, then `BackedEnum` for a backed enum, to the `implements` list and
/// rejects duplicates across the whole list before any interface handler runs. `BackedEnum`'s
/// handler then rejects a pure enum, whether it names the interface or inherits it.
fn validate_enum_interface_names(
    name: &str,
    implements: &[crate::names::Name],
    is_backed: bool,
    span: crate::span::Span,
    checker: &Checker,
) -> Result<(), CompileError> {
    // The implicit interfaces come last in PHP's list, so a repeated user name is found first.
    reject_repeated_interface(
        "Enum",
        name,
        &implements.iter().map(|interface| interface.as_str()).collect::<Vec<_>>(),
        &[],
        |interface| checker.interfaces.contains_key(interface),
        span,
    )?;
    let names_interface = |interface_key: &str| {
        implements
            .iter()
            .any(|interface| php_symbol_key(interface.as_str()) == interface_key)
    };
    let redeclared_interface = if names_interface("unitenum") {
        Some("UnitEnum")
    } else if is_backed && names_interface("backedenum") {
        Some("BackedEnum")
    } else {
        None
    };
    if let Some(interface) = redeclared_interface {
        return Err(CompileError::new(
            span,
            &format!(
                "Enum {} cannot implement previously implemented interface {}",
                name, interface,
            ),
        ));
    }
    let requires_backing = names_interface("backedenum")
        || implements
            .iter()
            .any(|interface| checker.interface_extends_interface(interface.as_str(), "BackedEnum"));
    if !is_backed && requires_backing {
        return Err(CompileError::new(
            span,
            &format!("Non-backed enum {} cannot implement interface BackedEnum", name),
        ));
    }
    Ok(())
}

/// Magic methods PHP forbids in an enum, in the order it looks for them. `__call`, `__callStatic`
/// and `__invoke` are allowed. Magician keeps the same set for enums declared in `eval()`.
const FORBIDDEN_ENUM_MAGIC_METHODS: [&str; 14] = [
    "__construct",
    "__destruct",
    "__clone",
    "__get",
    "__set",
    "__unset",
    "__isset",
    "__toString",
    "__debugInfo",
    "__serialize",
    "__unserialize",
    "__sleep",
    "__wakeup",
    "__set_state",
];

/// Rejects the magic methods PHP forbids in an enum, whether declared there or imported from a
/// trait. With several, the one PHP looks for first is named, not the first one declared.
///
/// PHP runs this once the enum's interfaces are linked, so the driver calls it after the
/// interface contracts hold: a missing interface method is reported first.
pub(crate) fn reject_forbidden_magic_methods(name: &str, methods: &[ClassMethod]) -> Result<(), CompileError> {
    for forbidden in FORBIDDEN_ENUM_MAGIC_METHODS {
        if let Some(method) =
            methods.iter().find(|method| method.name.eq_ignore_ascii_case(forbidden))
        {
            return Err(CompileError::new(
                method.span,
                &format!("Enum {} cannot include magic method {}", name, forbidden),
            ));
        }
    }
    Ok(())
}

/// Builds PHP's error for a backed case that repeats the value of the earlier case `first`:
/// "Duplicate value in enum E for cases A and B".
fn duplicate_backing_value(
    enum_name: &str,
    first: &str,
    case: &crate::parser::ast::EnumCaseDecl,
) -> CompileError {
    CompileError::new(
        case.span,
        &format!("Duplicate value in enum {} for cases {} and {}", enum_name, first, case.name),
    )
}

/// Builds the error for a backed case whose value is not of the enum's `backing` type
/// (`int` or `string`). A value folded to a literal of another type gets PHP's "Enum case type
/// string does not match enum backing type int". A constant expression this pass cannot fold
/// (see `enum_backing`) is reported as such, since its type is not known.
fn mismatched_backing_value(
    enum_name: &str,
    case: &crate::parser::ast::EnumCaseDecl,
    folded: Option<FoldedBacking>,
    backing: &str,
) -> CompileError {
    let actual = match folded {
        Some(FoldedBacking::Int(_)) => "int",
        Some(FoldedBacking::Str(_)) => "string",
        Some(FoldedBacking::OtherType(type_name)) => type_name,
        None => {
            return CompileError::new(
                case.span,
                &format!(
                    "Enum case value {}::{} cannot be evaluated at compile time",
                    enum_name, case.name
                ),
            )
        }
    };
    CompileError::new(
        case.span,
        &format!("Enum case type {} does not match enum backing type {}", actual, backing),
    )
}

/// Inserts validated enum metadata and its parallel final readonly class metadata.
///
/// Used by parsed enum declarations and builtin enum injection after case/backing
/// validation has already happened. Synthesizes the static enum methods exposed
/// by PHP, and preserves flattened trait-use metadata for reflection/runtime
/// class-like queries. All enums get `cases()`, while backed enums also get
/// `from()` and `tryFrom()`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn insert_enum_metadata(
    name: &str,
    backing_type: Option<PhpType>,
    enum_cases: Vec<EnumCaseInfo>,
    implements: &[crate::names::Name],
    user_methods: &[ClassMethod],
    user_constants: &[crate::parser::ast::ClassConst],
    used_traits: &[String],
    trait_aliases: &[(String, String)],
    declaration_span: crate::span::Span,
    is_internal: bool,
    checker: &mut Checker,
    next_class_id: &mut u64,
) -> Result<(), CompileError> {
    let mut properties = Vec::new();
    let mut property_offsets = HashMap::new();
    let mut property_declaring_classes = HashMap::new();
    let mut defaults = Vec::new();
    let mut property_visibilities = HashMap::new();
    let mut declared_properties = HashSet::new();
    let mut property_declared_slots = Vec::new();
    let final_properties = HashSet::new();
    let mut readonly_properties = HashSet::new();
    let reference_properties = HashSet::new();
    let mut property_reference_slots = Vec::new();
    if let Some(backing_ty) = &backing_type {
        push_enum_readonly_property(
            "value",
            backing_ty.clone(),
            name,
            &mut properties,
            &mut property_offsets,
            &mut property_declaring_classes,
            &mut defaults,
            &mut property_visibilities,
            &mut declared_properties,
            &mut property_declared_slots,
            &mut readonly_properties,
            &mut property_reference_slots,
        );
    }
    // Append `name` after any backing `value` so backed enums keep `value` at
    // offset 8, matching singleton initialization in codegen.
    push_enum_readonly_property(
        "name",
        PhpType::Str,
        name,
        &mut properties,
        &mut property_offsets,
        &mut property_declaring_classes,
        &mut defaults,
        &mut property_visibilities,
        &mut declared_properties,
        &mut property_declared_slots,
        &mut readonly_properties,
        &mut property_reference_slots,
    );

    let mut static_methods = HashMap::new();
    let mut late_static_static_method_returns = HashMap::new();
    let mut static_method_visibilities = HashMap::new();
    let mut static_method_declaring_classes = HashMap::new();
    let mut static_method_impl_classes = HashMap::new();
    let mut abstract_static_methods = HashSet::new();
    static_methods.insert(
        "cases".to_string(),
        FunctionSig {
            params: Vec::new(),
            param_type_exprs: Vec::new(),
            param_attributes: Vec::new(),
            defaults: Vec::new(),
            return_type: PhpType::Array(Box::new(PhpType::Object(name.to_string()))),
            declared_return: true,
            by_ref_return: false,
            ref_params: Vec::new(),
            declared_params: Vec::new(),
            variadic: None,
            deprecation: None,
            is_generator: false,
        },
    );
    static_method_visibilities.insert("cases".to_string(), Visibility::Public);
    static_method_declaring_classes.insert("cases".to_string(), name.to_string());
    static_method_impl_classes.insert("cases".to_string(), name.to_string());
    if let Some(backing_ty) = &backing_type {
        for method_name in ["from", "tryfrom"] {
            static_methods.insert(
                method_name.to_string(),
                FunctionSig {
                    // PHP declares `string|int` whatever the enum backs onto, and reads the
                    // argument as the backing type; only the declared hint is the union.
                    params: vec![("value".to_string(), backing_ty.clone())],
                    param_type_exprs: vec![Some(TypeExpr::Union(vec![
                        TypeExpr::Int,
                        TypeExpr::Str,
                    ]))],
                    param_attributes: Vec::new(),
                    defaults: vec![None],
                    return_type: if method_name == "from" {
                        PhpType::Object(name.to_string())
                    } else {
                        checker.normalize_union_type(vec![
                            PhpType::Object(name.to_string()),
                            PhpType::Void,
                        ])
                    },
                    declared_return: true,
                    by_ref_return: false,
                    ref_params: vec![false],
                    declared_params: vec![true],
                    variadic: None,
                    deprecation: None,
                    is_generator: false,
                },
            );
            static_method_visibilities.insert(method_name.to_string(), Visibility::Public);
            static_method_declaring_classes.insert(method_name.to_string(), name.to_string());
            static_method_impl_classes.insert(method_name.to_string(), name.to_string());
        }
    }

    // Register the enum as a known class name before building method signatures so that `self`
    // return/parameter types (rewritten to the enum name) resolve while its metadata is in flight.
    checker.declared_classes.insert(name.to_string());

    // User-declared enum methods. Enum cases are singleton objects, so instance methods dispatch
    // on the case like a class. Lexical hints resolve to the enum while return `static` is retained.
    let mut methods = HashMap::new();
    let mut late_static_method_returns = HashMap::new();
    let mut method_decls = Vec::new();
    let mut method_visibilities = HashMap::new();
    let mut method_declaring_classes = HashMap::new();
    let mut method_impl_classes = HashMap::new();
    let mut abstract_methods = HashSet::new();
    let mut final_methods = HashSet::new();
    let mut final_static_methods = HashSet::new();
    let mut method_attribute_names = HashMap::new();
    let mut method_attribute_args = HashMap::new();
    for method in user_methods {
        // An imported abstract factory is validated against the synthesized implementation
        // after enum metadata is complete; it must never replace that implementation.
        if method.is_abstract {
            continue;
        }
        // A generic method is a template with no signature of its own, exactly as on a class
        // (`schema::classes::methods`): its instantiations are ordinary methods of this enum.
        if !method.type_params.is_empty() {
            continue;
        }
        // Clone + rewrite self/static on this enum method (enums have no parent).
        // Must happen before build_method_sig because bare "self" is rejected later.
        let mut method = method.clone();
        method.substitute_relative_class_types(name, None);

        let sig = build_method_sig(checker, &method, name)?;
        let key = php_symbol_key(&method.name);
        // Reflection reads a method's attributes by its key, as it does for a class method.
        method_attribute_names.insert(key.clone(), collect_attribute_names(&method.attributes));
        method_attribute_args.insert(key.clone(), collect_attribute_args(&method.attributes));
        let late_static_return = method
            .return_type
            .as_ref()
            .filter(|return_type| return_type.contains_late_static())
            .cloned();
        if method.is_static {
            if method.is_final {
                final_static_methods.insert(key.clone());
            }
            static_methods.insert(key.clone(), sig);
            if let Some(return_type) = late_static_return {
                late_static_static_method_returns.insert(key.clone(), return_type);
            }
            static_method_visibilities.insert(key.clone(), method.visibility.clone());
            static_method_declaring_classes.insert(key.clone(), name.to_string());
            if method.is_abstract {
                static_method_impl_classes.remove(&key);
                abstract_static_methods.insert(key);
            } else {
                static_method_impl_classes.insert(key.clone(), name.to_string());
                abstract_static_methods.remove(&key);
            }
        } else {
            if method.is_final {
                final_methods.insert(key.clone());
            }
            methods.insert(key.clone(), sig);
            if let Some(return_type) = late_static_return {
                late_static_method_returns.insert(key.clone(), return_type);
            }
            method_visibilities.insert(key.clone(), method.visibility.clone());
            method_declaring_classes.insert(key.clone(), name.to_string());
            if method.is_abstract {
                method_impl_classes.remove(&key);
                abstract_methods.insert(key);
            } else {
                method_impl_classes.insert(key.clone(), name.to_string());
                abstract_methods.remove(&key);
            }
        }
        // Codegen emits both instance and static method bodies from `method_decls`.
        method_decls.push(method);
    }

    // Bind lexical receivers in both direct and imported constants before their values
    // are read outside enum scope, using the same normalization as ordinary classes.
    let mut constants = HashMap::new();
    let mut constant_types = HashMap::new();
    let mut constant_visibilities = HashMap::new();
    let mut final_constants = HashSet::new();
    let mut constant_attribute_names = HashMap::new();
    let mut constant_attribute_args = HashMap::new();
    for constant in user_constants {
        constants.insert(
            constant.name.clone(),
            resolve_lexical_class_value(&constant.value, name, None)?,
        );
        if let Some(type_expr) = &constant.type_expr {
            constant_types.insert(
                constant.name.clone(),
                type_expr.substitute_relative_class_types(name, None),
            );
        }
        constant_visibilities.insert(constant.name.clone(), constant.visibility.clone());
        if constant.is_final {
            final_constants.insert(constant.name.clone());
        }
        constant_attribute_names.insert(
            constant.name.clone(),
            collect_attribute_names(&constant.attributes),
        );
        constant_attribute_args.insert(
            constant.name.clone(),
            collect_attribute_args(&constant.attributes),
        );
    }
    for case in &enum_cases {
        constant_attribute_names.insert(case.name.clone(), case.attribute_names.clone());
        constant_attribute_args.insert(case.name.clone(), case.attribute_args.clone());
    }

    let declared_interfaces: Vec<String> = implements
        .iter()
        .map(|interface| interface.as_str().to_string())
        .chain(std::iter::once("UnitEnum".to_string()))
        .chain(backing_type.as_ref().map(|_| "BackedEnum".to_string()))
        .collect();
    let mut interfaces = declared_interfaces.clone();
    let mut index = 0;
    while index < interfaces.len() {
        if let Some(interface) = checker.interfaces.get(&interfaces[index]) {
            for parent in &interface.parents {
                if !interfaces.contains(parent) {
                    interfaces.push(parent.clone());
                }
            }
        }
        index += 1;
    }

    checker.classes.insert(
        name.to_string(),
        ClassInfo {
            class_id: *next_class_id,
            declaration_span,
            is_internal,
            php_name: None,
            owns_php_name: false,
            parent: None,
            is_abstract: false,
            is_final: true,
            is_readonly_class: true,
            allow_dynamic_properties: false,
            eval_property_storage: false,
            clone_override_property_storage: false,
            scope_dynamic_property_storage: false,
            constants,
            constant_order: user_constants.iter().map(|constant| constant.name.clone()).collect(),
            property_initialization_order: Vec::new(),
            trait_collision_defaults: Vec::new(),
            constant_deprecations: user_constants
                .iter()
                .filter_map(|constant| {
                    crate::types::checker::schema::validation::extract_deprecation(
                        &constant.attributes,
                    )
                    .map(|reason| (constant.name.clone(), reason))
                })
                .collect(),
            constant_types,
            constant_visibilities,
            final_constants,
            attribute_names: Vec::new(),
            attribute_args: Vec::new(),
            method_attribute_names,
            method_attribute_args,
            property_attribute_names: HashMap::new(),
            property_attribute_args: HashMap::new(),
            constant_attribute_names,
            constant_attribute_args,
            used_traits: used_traits.to_vec(),
            trait_aliases: trait_aliases.to_vec(),
            properties,
            property_offsets,
            property_declaring_classes,
            property_spans: HashMap::new(),
            constant_spans: user_constants
                .iter()
                .map(|constant| (constant.name.clone(), constant.span))
                .collect(),
            defaults,
            deferred_property_default_error: None,
            property_visibilities,
            property_set_visibilities: HashMap::new(),
            declared_properties,
            property_declared_slots,
            final_properties,
            readonly_properties,
            reference_properties,
            owned_reference_properties: HashSet::new(),
            owned_reference_property_slots: HashSet::new(),
            promoted_properties: HashSet::new(),
            property_reference_slots,
            abstract_properties: HashSet::new(),
            abstract_property_hooks: HashMap::new(),
            property_hooks: HashMap::new(),
            static_properties: Vec::new(),
            static_defaults: Vec::new(),
            static_property_declaring_classes: HashMap::new(),
            static_property_visibilities: HashMap::new(),
            declared_static_properties: HashSet::new(),
            final_static_properties: HashSet::new(),
            method_decls,
            methods,
            static_methods,
            late_static_method_returns,
            late_static_static_method_returns,
            callable_method_return_sigs: HashMap::new(),
            callable_array_method_return_sigs: HashMap::new(),
            method_visibilities,
            final_methods,
            method_declaring_classes,
            method_impl_classes,
            abstract_methods,
            vtable_methods: Vec::new(),
            vtable_slots: HashMap::new(),
            narrowed_vtable_slots: HashMap::new(),
            static_method_visibilities,
            final_static_methods,
            static_method_declaring_classes,
            static_method_impl_classes,
            abstract_static_methods,
            static_vtable_methods: Vec::new(),
            static_vtable_slots: HashMap::new(),
            narrowed_static_vtable_slots: HashMap::new(),
            declared_interfaces,
            interfaces,
            constructor_param_to_prop: Vec::new(),
        },
    );
    checker.enums.insert(
        name.to_string(),
        EnumInfo {
            backing_type,
            cases: enum_cases,
        },
    );
    *next_class_id += 1;
    Ok(())
}

/// Appends one synthetic public readonly enum case property to class metadata.
fn push_enum_readonly_property(
    property: &str,
    php_type: PhpType,
    enum_name: &str,
    properties: &mut Vec<(String, PhpType)>,
    property_offsets: &mut HashMap<String, usize>,
    property_declaring_classes: &mut HashMap<String, String>,
    defaults: &mut Vec<Option<crate::parser::ast::Expr>>,
    property_visibilities: &mut HashMap<String, Visibility>,
    declared_properties: &mut HashSet<String>,
    property_declared_slots: &mut Vec<bool>,
    readonly_properties: &mut HashSet<String>,
    property_reference_slots: &mut Vec<bool>,
) {
    let offset = 8 + properties.len() * 16;
    let property = property.to_string();
    properties.push((property.clone(), php_type));
    property_offsets.insert(property.clone(), offset);
    property_declaring_classes.insert(property.clone(), enum_name.to_string());
    defaults.push(None);
    property_visibilities.insert(property.clone(), Visibility::Public);
    declared_properties.insert(property.clone());
    property_declared_slots.push(true);
    readonly_properties.insert(property);
    property_reference_slots.push(false);
}
