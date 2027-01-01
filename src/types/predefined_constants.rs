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

use crate::codegen_support::platform::Target;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

/// Returns every constant the compiler registers for every program: the predefined ones and
/// the runtime-defined `Dynamic` ones (`SID`), in catalog order. Prelude-declared constants
/// (`MYSQLI_*`, `IMG_*`) are excluded: they arrive with their prelude's declarations.
pub(crate) fn registered_constants() -> impl Iterator<Item = &'static ConstantContract> {
    constants()
        .iter()
        .filter(|constant| is_registered_route(constant.route))
}

/// Returns the constants the compiler registers for a program built for `target`: those of
/// [`registered_constants`] whose contract does not limit them to other targets. The
/// `nl_langinfo()` items Apple's libc lacks are left out on the Apple targets, as PHP built
/// there leaves them undefined, so a mention is the checker's `Undefined constant` error.
pub(crate) fn registered_constants_on(target: Target) -> impl Iterator<Item = &'static ConstantContract> {
    registered_constants().filter(move |constant| is_defined_on(constant, target))
}

/// Returns whether `constant`'s contract makes it available on `target`.
pub(crate) fn is_defined_on(constant: &ConstantContract, target: Target) -> bool {
    constant.target_support.is_none_or(|targets| targets.contains(&target.as_str()))
}

/// Returns whether `name` (case-sensitive, optional leading `\`) is a constant the compiler
/// registers for every program.
pub(crate) fn is_registered_constant(name: &str) -> bool {
    lookup_constant(name).is_some_and(|constant| is_registered_route(constant.route))
}

/// Returns the fixed integer value of a predefined constant, if `name` is one.
pub(crate) fn int_constant_value(name: &str) -> Option<i64> {
    match lookup_constant(name)?.value {
        ConstValue::Int(value) => Some(value),
        _ => None,
    }
}

/// Returns the checker type of a catalogued constant value.
pub(crate) fn php_type_of(value: ConstValue) -> PhpType {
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
pub(crate) fn literal_of(value: ConstValue) -> Option<ExprKind> {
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

    /// Type-checks `source` for `target`, answering the error message when it fails.
    fn check_for(source: &str, target: &str) -> Result<(), String> {
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let program = crate::parser::parse(&tokens).expect("parse");
        crate::types::checker::check_types(&program, Target::parse(target).expect("target"))
            .map(|_| ())
            .map_err(|error| error.message)
    }

    /// Verifies an `nl_langinfo()` item Apple's libc lacks is undefined when compiling for an
    /// Apple target, directly and through `constant()`, as PHP built there leaves it, while
    /// the glibc targets define it and an item both libcs have stays defined everywhere.
    #[test]
    fn a_constant_limited_to_other_targets_is_undefined() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let glibc = target.starts_with("linux");
            for source in ["<?php echo ERA_YEAR;", "<?php echo constant(\"ERA_YEAR\");"] {
                let result = check_for(source, target);
                if glibc {
                    assert_eq!(result, Ok(()), "{source} on {target}");
                } else {
                    assert_eq!(result, Err("Undefined constant: ERA_YEAR".to_string()), "{source} on {target}");
                }
            }
            assert_eq!(check_for("<?php echo ABDAY_1, CODESET;", target), Ok(()), "{target}");
            let lookup = lookup_constant("ERA_YEAR").expect("catalogued");
            let on_target = Target::parse(target).expect("target");
            assert_eq!(is_defined_on(lookup, on_target), glibc, "{target}");
            assert_eq!(registered_constants_on(on_target).any(|constant| constant.name == "ERA_YEAR"), glibc);
        }
    }

    /// Verifies a property default naming an item the target's libc lacks takes the lazy
    /// `Undefined constant` throw an unknown name gets, instead of reading an unwritten global
    /// slot as 0, for instance, static and folded defaults on the Apple targets.
    #[test]
    fn a_property_default_naming_an_absent_item_throws_lazily() {
        let source = "<?php class C { public $a = ERA_YEAR; public $b = ERA_YEAR + 1; \
                      public static $c = ERA_YEAR; } var_dump((new C)->a, C::$c);";
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let on_target = Target::parse(target).expect("target");
            let tokens = crate::lexer::tokenize(source).expect("tokenize");
            let program = crate::parser::parse(&tokens).expect("parse");
            let checked = crate::types::check_with_target(&program, on_target).expect("check");
            let module = crate::ir_lower::lower_program(&program, &checked, on_target, false).expect("lower");
            let ir = crate::ir::print_module(&module);
            let throws = ir.contains("Undefined constant \\\"ERA_YEAR\\\"");
            let reads_slot = ir.lines().any(|line| line.contains("load_global") && line.contains(":\"ERA_YEAR\"]"));
            if target.starts_with("linux") {
                assert!(!throws, "{target} must read the glibc item");
            } else {
                assert!(throws && !reads_slot, "{target} must throw lazily:\n{ir}");
            }
        }
    }
}

/// Recognizes an executable-path constant alias without folding the runtime-owned path.
pub(crate) fn is_executable_path_alias(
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
