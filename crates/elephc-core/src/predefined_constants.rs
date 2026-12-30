//! Purpose:
//! The compiler's single view over the shared global-constant catalog
//! (`elephc_builtin_contract::constants()`): which names are registered unconditionally,
//! their PHP types, and their literal values.
//!
//! Called from:
//! - `crate::types::checker::driver::init` when seeding the checker's constant types.
//! - `crate::codegen_support::prescan` when materializing constant literal values.
//! - `crate::name_resolver::names` when deciding whether a bare name is a builtin constant.
//! - Builtin checkers that fold a `JSON_*` / `ARRAY_*` flag from its name.
//!
//! Key details:
//! - There is no compiler-side constant table any more: adding a PHP constant means adding
//!   its contract (name, module, value) to the shared catalog, and every consumer above sees
//!   it. Target- and profile-dependent values (`PHP_OS`, `FNM_*`, `ICONV_IMPL`, ...) are
//!   `ConstValue::TargetDependent` in the catalog and computed by `prescan`, which a test
//!   pins against the catalog so no such name can be silently left without a value.

use elephc_builtin_contract::{
    constants, lookup_constant, ConstType, ConstValue, ConstantContract, ConstantRoute,
};

use elephc_chopper::syntax::parser::ast::ExprKind;
use crate::value_model::PhpType;

/// Returns every constant the compiler registers for every program: the predefined ones and
/// the runtime-defined `Dynamic` ones (`SID`), in catalog order. Prelude-declared constants
/// (`MYSQLI_*`, `IMG_*`) are excluded: they arrive with their prelude's declarations.
pub fn registered_constants() -> impl Iterator<Item = &'static ConstantContract> {
    constants()
        .iter()
        .filter(|constant| is_registered_route(constant.route))
}

/// Returns whether `name` (case-sensitive, optional leading `\`) is a constant the compiler
/// registers for every program.
pub fn is_registered_constant(name: &str) -> bool {
    lookup_constant(name).is_some_and(|constant| is_registered_route(constant.route))
}

/// Returns the fixed integer value of a predefined constant, if `name` is one.
pub fn int_constant_value(name: &str) -> Option<i64> {
    match lookup_constant(name)?.value {
        ConstValue::Int(value) => Some(value),
        _ => None,
    }
}

/// Returns the checker type of a catalogued constant value.
pub fn php_type_of(value: ConstValue) -> PhpType {
    match value {
        ConstValue::StreamResource(_) => PhpType::stream_resource(),
        ConstValue::Null => PhpType::Void,
        other => match other.php_type() {
            ConstType::Null => PhpType::Void,
            ConstType::Int => PhpType::Int,
            ConstType::Float => PhpType::Float,
            ConstType::Str => PhpType::Str,
            ConstType::Bool => PhpType::Bool,
        },
    }
}

/// Returns the literal expression a fixed catalogued value folds to, or `None` for a
/// target-dependent value the caller must compute itself.
pub fn literal_of(value: ConstValue) -> Option<ExprKind> {
    Some(match value {
        ConstValue::Int(value) | ConstValue::StreamResource(value) => ExprKind::IntLiteral(value),
        ConstValue::Float(value) => ExprKind::FloatLiteral(value),
        ConstValue::Str(value) => ExprKind::StringLiteral(value.to_string()),
        ConstValue::Bool(value) => ExprKind::BoolLiteral(value),
        ConstValue::Null => ExprKind::Null,
        ConstValue::TargetDependent(_) => return None,
    })
}

/// Reports whether a constant route uses shared predefined or dynamic registration.
fn is_registered_route(route: ConstantRoute) -> bool {
    matches!(route, ConstantRoute::Predefined | ConstantRoute::Dynamic)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies representative names resolve with the values PHP documents.
    #[test]
    fn catalog_values_match_php() {
        assert_eq!(int_constant_value("JSON_PRETTY_PRINT"), Some(128));
        assert_eq!(int_constant_value("ARRAY_FILTER_USE_KEY"), Some(2));
        assert_eq!(int_constant_value("E_ALL"), None);
        assert_eq!(int_constant_value("CURLOPT_URL"), Some(10002));
        assert_eq!(
            lookup_constant("DATE_ATOM").map(|constant| constant.value),
            Some(ConstValue::Str("Y-m-d\\TH:i:sP"))
        );
        assert_eq!(
            lookup_constant("DATE_RFC7231").map(|constant| constant.value),
            Some(ConstValue::Str("D, d M Y H:i:s \\G\\M\\T"))
        );
        assert_eq!(
            lookup_constant("DATE_ISO8601_EXPANDED").and_then(|constant| constant.since),
            Some(elephc_builtin_contract::PhpVersion::Php82)
        );
        assert!(is_registered_constant("DATE_W3C"));
        assert!(is_registered_constant("\\PHP_EOL"));
        assert!(is_registered_constant("SID"));
        assert!(!is_registered_constant("MYSQLI_ASSOC"), "prelude constants are not predefined");
        assert!(!is_registered_constant("json_pretty_print"), "constants are case-sensitive");
        assert_eq!(php_type_of(ConstValue::StreamResource(0)), PhpType::stream_resource());
    }
}

/// Recognizes an executable-path constant alias without folding the runtime-owned path.
pub fn is_executable_path_alias(
    value: &ExprKind,
    constants: &std::collections::HashMap<String, (ExprKind, PhpType)>,
) -> bool {
    let ExprKind::ConstRef(name) = value else { return false };
    let mut name = name.as_str();
    for _ in 0..=constants.len() {
        if elephc_builtin_contract::canonical_constant_name(name) == "PHP_BINARY" { return true; }
        let Some((ExprKind::ConstRef(next), _)) = constants.get(name) else { return false };
        name = next.as_str();
    }
    false
}

/// Checker carries program-wide type-checking state including function signatures,
/// class/interface/enum definitions, variable environments, and warnings collected
/// during type checking.
/// Returns PHP 8.5's deprecation text for a global constant, when it is deprecated.
///
/// The synthetic Intl prelude declares these constants, so the message lives here rather than
/// in the shared catalog (which only carries compiler-registered constants).
pub fn deprecated_constant_message(name: &str) -> Option<&'static str> {
    match name {
        "U_MULTIPLE_DECIMAL_SEPERATORS" => Some(
            "Constant U_MULTIPLE_DECIMAL_SEPERATORS is deprecated since 8.3, use U_MULTIPLE_DECIMAL_SEPARATORS instead",
        ),
        _ => None,
    }
}

