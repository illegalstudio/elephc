//! Purpose:
//! Validates and indexes the shared class and constant catalogs, mirroring what
//! `crate::registry` does for function contracts.
//!
//! Called from:
//! - Compiler and Magician registries when proving every catalogued class-like and constant
//!   is provided, and when resolving a predefined constant's value.
//! - Documentation exporters that enumerate the shared PHP surface.
//!
//! Key details:
//! - Duplicate names, duplicate IDs, non-canonical ordering, and ID/name mismatches fail before
//!   either catalog is exposed.
//! - Class lookups are case-insensitive like PHP; constant lookups are case-sensitive.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::{BuiltinId, ClassContract, ConstantContract};

/// Returns every shared class-like contract in canonical (lowercase) name order.
pub fn classes() -> &'static [ClassContract] {
    static CLASSES: OnceLock<Vec<ClassContract>> = OnceLock::new();
    CLASSES
        .get_or_init(|| {
            let mut classes = Vec::new();
            classes.extend_from_slice(crate::catalog_classes::CLASSES);
            classes.sort_unstable_by_key(|class| class.canonical_name());
            classes
        })
        .as_slice()
}

/// Returns every shared global constant contract in name order.
pub fn constants() -> &'static [ConstantContract] {
    static CONSTANTS: OnceLock<Vec<ConstantContract>> = OnceLock::new();
    CONSTANTS
        .get_or_init(|| {
            let mut constants = Vec::new();
            constants.extend_from_slice(crate::catalog_constants::CONSTANTS);
            constants.extend_from_slice(crate::catalog_constants::PGSQL_CONSTANTS);
            constants.extend_from_slice(crate::catalog_constants_locale::CONSTANTS);
            constants.extend_from_slice(crate::catalog_constants_tokenizer::CONSTANTS);
            constants.extend_from_slice(crate::catalog_constants_curl::CURL_CONSTANTS);
            constants.sort_unstable_by_key(|constant| constant.name);
            constants
        })
        .as_slice()
}

/// Finds one class-like contract by PHP-style case-insensitive name.
pub fn lookup_class(name: &str) -> Option<&'static ClassContract> {
    let canonical = name.trim_start_matches('\\').to_ascii_lowercase();
    class_index().get(canonical.as_str()).copied()
}

/// Whether `name` names a catalogued class with internal operator handlers (`GMP`,
/// `BcMath\Number`), the same answer as `lookup_class(name)` with `operators` set.
///
/// Without allocating or hashing: lowering and the checker ask it for every declared class on
/// every binary operator, and the `lookup_class` form (a lowercased copy plus a SipHash probe per
/// class name) was the top lowering frame on Symfony. Names of the wrong length are rejected on
/// the length alone.
pub fn is_operator_class_name(name: &str) -> bool {
    let name = name.trim_start_matches('\\');
    operator_class_names()
        .iter()
        .any(|candidate| candidate.len() == name.len() && candidate.eq_ignore_ascii_case(name))
}

/// The catalogued classes with internal operator handlers, built once.
fn operator_class_names() -> &'static [&'static str] {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    NAMES
        .get_or_init(|| classes().iter().filter(|class| class.operators.is_some()).map(|class| class.name).collect())
        .as_slice()
}

/// Finds a global constant, honoring PHP's case-insensitive true, false, and null names.
pub fn lookup_constant(name: &str) -> Option<&'static ConstantContract> {
    constant_index().get(canonical_constant_name(name)).copied()
}

/// Normalizes literal constants and a leading separator without folding ordinary names.
pub fn canonical_constant_name(name: &str) -> &str {
    let name = name.trim_start_matches('\\');
    if name.eq_ignore_ascii_case("true") {
        "TRUE"
    } else if name.eq_ignore_ascii_case("false") {
        "FALSE"
    } else if name.eq_ignore_ascii_case("null") {
        "NULL"
    } else {
        name
    }
}

/// Builds and validates the case-insensitive class index once, rejecting duplicate names or IDs.
fn class_index() -> &'static HashMap<String, &'static ClassContract> {
    static INDEX: OnceLock<HashMap<String, &'static ClassContract>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut by_name = HashMap::with_capacity(classes().len());
        let mut by_id: HashMap<BuiltinId, &ClassContract> = HashMap::new();
        let mut previous: Option<String> = None;
        for class in classes() {
            let canonical = class.canonical_name();
            assert!(!class.name.is_empty(), "class contract names cannot be empty");
            assert!(
                !class.name.starts_with('\\'),
                "class contract name must not have a leading namespace separator: {}",
                class.name
            );
            if let Some(previous) = &previous {
                assert!(
                    *previous < canonical,
                    "class contracts must be strictly sorted: {previous} before {canonical}"
                );
            }
            assert_eq!(
                class.id,
                BuiltinId::from_canonical_name(&canonical),
                "class contract ID does not match canonical name: {}",
                class.name
            );
            if let Some(existing) = by_id.insert(class.id, class) {
                panic!(
                    "class contract ID collision between {} and {}",
                    existing.name, class.name
                );
            }
            assert!(
                by_name.insert(canonical.clone(), class).is_none(),
                "duplicate class contract name: {}",
                class.name
            );
            previous = Some(canonical);
        }
        by_name
    })
}

/// Builds and validates the exact-name constant index once, rejecting duplicate names or IDs.
fn constant_index() -> &'static HashMap<&'static str, &'static ConstantContract> {
    static INDEX: OnceLock<HashMap<&'static str, &'static ConstantContract>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut by_name = HashMap::with_capacity(constants().len());
        let mut by_id: HashMap<BuiltinId, &ConstantContract> = HashMap::new();
        let mut previous: Option<&str> = None;
        for constant in constants() {
            assert!(!constant.name.is_empty(), "constant contract names cannot be empty");
            assert!(
                !constant.name.starts_with('\\'),
                "constant contract name must not have a leading namespace separator: {}",
                constant.name
            );
            if let Some(previous) = previous {
                assert!(
                    previous < constant.name,
                    "constant contracts must be strictly sorted: {previous} before {}",
                    constant.name
                );
            }
            assert_eq!(
                constant.id,
                BuiltinId::from_canonical_name(constant.name),
                "constant contract ID does not match its name: {}",
                constant.name
            );
            if let Some(existing) = by_id.insert(constant.id, constant) {
                panic!(
                    "constant contract ID collision between {} and {}",
                    existing.name, constant.name
                );
            }
            assert!(
                by_name.insert(constant.name, constant).is_none(),
                "duplicate constant contract name: {}",
                constant.name
            );
            previous = Some(constant.name);
        }
        by_name
    })
}

#[cfg(test)]
mod tests {
    /// Every class-like and constant in the pinned Core baseline has a real shared contract.
    #[test]
    fn core_catalog_covers_the_complete_php_baseline() {
        let baseline: serde_json::Value = serde_json::from_str(include_str!("../../../scripts/docs/php_baseline.json")).unwrap();
        for (name, value) in baseline["classes"].as_object().unwrap() {
            if value["extension"] != "core" { continue; }
            let contract = super::lookup_class(name).unwrap_or_else(|| panic!("missing Core class {name}"));
            assert_eq!(contract.module, crate::PhpModule::Core, "{name}");
        }
        for (name, value) in baseline["constants"].as_object().unwrap() {
            if value["extension"] != "core" { continue; }
            let contract = super::lookup_constant(name).unwrap_or_else(|| panic!("missing Core constant {name}"));
            assert_eq!(contract.module, crate::PhpModule::Core, "{name}");
        }
        assert_eq!(super::lookup_constant("nUlL").unwrap().value.php_type(), crate::ConstType::Null);
        assert_eq!(super::lookup_constant("tRuE").unwrap().value, crate::ConstValue::Bool(true));
        assert!(super::lookup_constant("php_int_size").is_none());
    }

    /// The allocation-free operator-class test answers what `lookup_class` answers, for every
    /// catalogued class in every spelling the compiler hands it.
    #[test]
    fn operator_class_name_matches_lookup_class() {
        assert!(!super::operator_class_names().is_empty(), "GMP carries operator handlers");
        for class in super::classes() {
            for spelling in [class.name.to_string(), class.name.to_ascii_uppercase(), format!("\\{}", class.name)] {
                let expected = super::lookup_class(&spelling).is_some_and(|class| class.operators.is_some());
                assert_eq!(super::is_operator_class_name(&spelling), expected, "{spelling}");
            }
        }
        assert!(!super::is_operator_class_name("App\\Gmp"));
        assert!(!super::is_operator_class_name(""));
    }
    use super::*;

    /// Verifies the generated `catalog_constants_curl` table is byte-for-byte the frozen curl
    /// surface (`scripts/docs/curl_surface.json`): same count, every name, every value, in
    /// both directions. Drift between the two is a test failure, not a silent skew. It lives
    /// here rather than in the generated file so regenerating the table cannot drop it.
    #[test]
    fn curl_constants_match_frozen_surface() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/docs/curl_surface.json");
        let text = std::fs::read_to_string(path).expect("read scripts/docs/curl_surface.json");
        let surface: serde_json::Value = serde_json::from_str(&text).expect("surface is JSON");
        let mut expected: Vec<(String, i64)> = surface["constants"]
            .as_object()
            .expect("surface has a constants object")
            .iter()
            .map(|(name, value)| (name.clone(), value.as_i64().expect("int constant")))
            .collect();
        expected.sort_unstable();
        let mut actual: Vec<(String, i64)> = crate::catalog_constants_curl::CURL_CONSTANTS
            .iter()
            .map(|constant| match constant.value {
                crate::ConstValue::Int(value) => (constant.name.to_string(), value),
                other => panic!("{} is not an int: {other:?}", constant.name),
            })
            .collect();
        actual.sort_unstable();
        assert_eq!(actual.len(), 689, "curl surface size changed; regenerate the table");
        assert_eq!(actual, expected, "catalog_constants_curl.rs drifted from curl_surface.json");
        for constant in crate::catalog_constants_curl::CURL_CONSTANTS {
            assert_eq!(constant.module, crate::PhpModule::Curl, "{}", constant.name);
            assert!(lookup_constant(constant.name).is_some(), "{} is published", constant.name);
        }
    }

    /// Verifies the managed PostgreSQL table holds only ext/pgsql constants: the backends
    /// report that table as `get_defined_constants(true)['pgsql']`, so a constant of another
    /// module placed there would be grouped under pgsql.
    #[test]
    fn pgsql_constant_table_holds_only_pgsql_constants() {
        for constant in crate::catalog_constants::PGSQL_CONSTANTS {
            assert_eq!(constant.module, crate::PhpModule::Pgsql, "{}", constant.name);
        }
        assert_eq!(crate::catalog_constants::PGSQL_CONSTANTS.len(), 77);
    }

    /// Verifies both catalogs validate and resolve representative names.
    #[test]
    fn class_and_constant_catalogs_validate_and_resolve() {
        assert!(!classes().is_empty());
        assert!(!constants().is_empty());
        assert_eq!(
            lookup_class("\\arrayiterator").map(|class| class.name),
            Some("ArrayIterator")
        );
        assert_eq!(
            lookup_constant("JSON_PRETTY_PRINT").map(|constant| constant.name),
            Some("JSON_PRETTY_PRINT")
        );
        assert!(lookup_constant("json_pretty_print").is_none());
        for class in classes() {
            assert!(std::ptr::eq(
                lookup_class(class.name).expect("class name resolves"),
                class
            ));
        }
        for constant in constants() {
            assert!(std::ptr::eq(
                lookup_constant(constant.name).expect("constant name resolves"),
                constant
            ));
        }
    }
}
