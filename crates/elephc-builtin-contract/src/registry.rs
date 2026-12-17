//! Purpose:
//! Validates and indexes the canonical shared builtin contract catalog.
//!
//! Called from:
//! - Compiler and Magician backend registries when joining implementation bindings.
//! - Documentation and parity audits that enumerate the shared PHP surface.
//!
//! Key details:
//! - Duplicate names, duplicate IDs, non-canonical names, hash mismatches, and
//!   unstable source ordering fail before the catalog is exposed.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::{BuiltinContract, BuiltinId};

/// Validated lookup indexes over the static contract data.
struct Registry {
    /// Case-normalized PHP name to contract.
    by_name: HashMap<&'static str, &'static BuiltinContract>,
    /// Stable builtin ID to contract.
    by_id: HashMap<BuiltinId, &'static BuiltinContract>,
}

/// Process-wide shared contract indexes initialized on first lookup.
static REGISTRY: OnceLock<Registry> = OnceLock::new();

/// Returns every canonical contract in stable name order.
pub fn contracts() -> &'static [BuiltinContract] {
    static CONTRACTS: OnceLock<Vec<BuiltinContract>> = OnceLock::new();
    CONTRACTS
        .get_or_init(|| {
            #[cfg(feature = "curl")]
            let curl_capacity = crate::catalog_curl::CURL_CONTRACTS.len();
            #[cfg(not(feature = "curl"))]
            let curl_capacity = 0;
            let mut contracts = Vec::with_capacity(
                crate::catalog_data::contract_count()
                    + crate::catalog_filter::CONTRACTS.len()
                    + crate::catalog_ftp::CONTRACTS.len()
                    + crate::catalog_gmp::CONTRACTS.len()
                    + crate::catalog_intl::CONTRACTS.len()
                    + crate::catalog_data_additional::CONTRACTS.len()
                    + crate::catalog_locale::CONTRACTS.len()
                    + crate::catalog_sodium::CONTRACTS.len()
                    + crate::catalog_password::CONTRACTS.len()
                    + crate::catalog_mbstring::CONTRACTS.len()
                    + crate::catalog_pcntl::CONTRACTS.len()
                    + crate::catalog_proc::CONTRACTS.len()
                    + crate::catalog_readline::CONTRACTS.len()
                    + crate::catalog_tidy::CONTRACTS.len()
                    + crate::catalog_xml::CONTRACTS.len()
                    + crate::catalog_pgsql::CONTRACTS.len()
                    + crate::catalog_sysv::CONTRACTS.len()
                    + crate::catalog_zip::CONTRACTS.len()
                    + crate::catalog_surfaces::SURFACE_CONTRACTS.len()
                    + curl_capacity,
            );
            for group in crate::catalog_data::GROUPS {
                contracts.extend_from_slice(group);
            }
            contracts.extend_from_slice(crate::catalog_filter::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_ftp::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_gmp::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_intl::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_data_additional::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_locale::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_sodium::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_password::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_mbstring::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_pcntl::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_proc::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_readline::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_tidy::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_xml::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_pgsql::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_sysv::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_zip::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_surfaces::SURFACE_CONTRACTS);
            #[cfg(feature = "curl")]
            contracts.extend_from_slice(crate::catalog_curl::CURL_CONTRACTS);
            for contract in &mut contracts {
                contract.requirements = crate::requirements::fixed_requirements(contract.id);
            }
            contracts.sort_unstable_by_key(|contract| contract.name);
            contracts
        })
        .as_slice()
}

/// Finds one contract by a PHP-style case-insensitive name.
pub fn lookup(name: &str) -> Option<&'static BuiltinContract> {
    let canonical = name.trim_start_matches('\\').to_ascii_lowercase();
    registry().by_name.get(canonical.as_str()).copied()
}

/// Finds one contract by its stable backend-neutral identity.
pub fn lookup_id(id: BuiltinId) -> Option<&'static BuiltinContract> {
    registry().by_id.get(&id).copied()
}

/// Builds and returns the validated lookup indexes.
fn registry() -> &'static Registry {
    REGISTRY.get_or_init(build_registry)
}

/// Validates the static catalog and constructs its name and ID maps.
fn build_registry() -> Registry {
    let mut by_name = HashMap::with_capacity(contracts().len());
    let mut by_id = HashMap::with_capacity(contracts().len());
    let mut previous_name: Option<&str> = None;

    for contract in contracts() {
        assert!(!contract.name.is_empty(), "builtin contract names cannot be empty");
        assert_eq!(
            contract.name,
            contract.name.to_ascii_lowercase(),
            "builtin contract name must be canonical lowercase: {}",
            contract.name
        );
        assert!(
            !contract.name.starts_with('\\'),
            "builtin contract name must not have a leading namespace separator: {}",
            contract.name
        );
        if let Some(previous_name) = previous_name {
            assert!(
                previous_name < contract.name,
                "builtin contracts must be strictly sorted: {previous_name} before {}",
                contract.name
            );
        }
        previous_name = Some(contract.name);

        let expected_id = BuiltinId::from_canonical_name(contract.name);
        assert_eq!(
            contract.id, expected_id,
            "builtin contract ID does not match canonical name: {}",
            contract.name
        );
        contract.returns.validate().unwrap_or_else(|error|
            panic!("invalid return type for {}: {error}", contract.name));
        for parameter in contract.params {
            parameter.ty.validate().unwrap_or_else(|error|
                panic!("invalid parameter type for {}::${}: {error}", contract.name, parameter.name));
        }
        let mut callback_names = HashSet::new();
        for callback_name in contract.callback_parameter_names() {
            assert!(
                callback_names.insert(*callback_name),
                "duplicate callback parameter metadata for {}::${callback_name}",
                contract.name
            );
            assert!(
                contract
                    .params
                    .iter()
                    .any(|parameter| parameter.name == *callback_name),
                "callback parameter metadata references unknown parameter {}::${callback_name}",
                contract.name
            );
        }
        assert!(
            by_name.insert(contract.name, contract).is_none(),
            "duplicate builtin contract name: {}",
            contract.name
        );
        if let Some(existing) = by_id.insert(contract.id, contract) {
            panic!(
                "builtin contract ID collision between {} and {}",
                existing.name, contract.name
            );
        }
    }

    Registry { by_name, by_id }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Smallest catalog the registry may expose (the `curl` feature only adds to it). A
    /// change that adds contracts never touches this floor, so two such changes cannot
    /// collide on it; lower it only in the change that deliberately removes contracts.
    const CONTRACT_FLOOR: usize = 1960;

    /// Verifies the catalog has not shrunk and that every contract resolves by name and ID.
    /// Per-contract validity (canonical names, stable IDs, strict order, which also rules
    /// out duplicates) is asserted by `build_registry` on first lookup; a catalog module the
    /// registry forgets to concatenate is an unused static, which the no-warnings gate rejects.
    #[test]
    fn catalog_is_valid_and_complete_for_all_contract_surfaces() {
        assert!(
            contracts().len() >= CONTRACT_FLOOR,
            "the shared catalog shrank to {} contracts (floor {CONTRACT_FLOOR})",
            contracts().len()
        );
        for contract in contracts() {
            assert_eq!(lookup(contract.name).map(|found| found.id), Some(contract.id));
            assert_eq!(lookup_id(contract.id).map(|found| found.name), Some(contract.name));
        }
        assert_eq!(lookup("STRLEN").map(|contract| contract.name), Some("strlen"));
        assert_eq!(lookup("\\parse_url").map(|contract| contract.name), Some("parse_url"));
    }

    /// Array value-edge functions became available in PHP 8.5, after the find/any/all family.
    #[test]
    fn array_edge_value_contracts_match_php_85() {
        for name in ["array_first", "array_last"] {
            let contract = lookup(name).expect("array value-edge contract");
            assert_eq!(contract.since, Some(crate::PhpVersion::Php85), "{name}");
            assert_eq!(contract.signature().required_param_count(), 1, "{name}");
            assert!(!contract.params[0].by_ref, "{name}");
            assert_eq!(contract.returns, crate::TypeSpec::Mixed, "{name}");
        }
    }

    /// Verifies the PHP 8.5 clone function keeps its object and override-array contract.
    #[test]
    fn clone_contract_matches_php_85() {
        let contract = lookup("clone").expect("clone contract");
        assert_eq!(contract.module, crate::PhpModule::Core);
        assert_eq!(contract.since, Some(crate::PhpVersion::Php85));
        assert_eq!(contract.kind, crate::BuiltinKind::Function);
        assert_eq!(contract.params.len(), 2);
        assert_eq!(contract.params[0].name, "object");
        assert_eq!(contract.params[0].ty, crate::TypeSpec::Object);
        assert_eq!(contract.params[1].name, "withProperties");
        assert_eq!(contract.params[1].ty, crate::TypeSpec::Array);
        assert_eq!(
            contract.params[1].default,
            Some(crate::DefaultSpec::EmptyArray)
        );
        assert_eq!(contract.returns, crate::TypeSpec::Object);
        assert_eq!(contract.signature().required_param_count(), 1);
        assert_eq!(contract.signature().params.len(), 2);
    }

    /// Verifies stable IDs resolve to the same contracts as PHP names.
    #[test]
    fn id_and_name_lookup_agree() {
        for contract in contracts() {
            assert!(std::ptr::eq(
                lookup(contract.name).expect("catalog name must resolve"),
                lookup_id(contract.id).expect("catalog ID must resolve")
            ));
        }
    }

    /// Verifies fixed bridge and runtime capabilities are visible on assembled contracts.
    #[test]
    fn assembled_contracts_include_neutral_requirements() {
        assert_eq!(
            lookup("bcadd").expect("bcadd contract").requirements,
            &[crate::BuiltinRequirement::Bridge("elephc_bcmath")]
        );
        assert_eq!(
            lookup("hash").expect("hash contract").requirements,
            &[crate::BuiltinRequirement::Bridge("elephc_crypto")]
        );
        assert_eq!(
            lookup("openssl_encrypt")
                .expect("openssl_encrypt contract")
                .requirements,
            &[crate::BuiltinRequirement::Bridge("elephc_openssl")]
        );
        assert_eq!(
            lookup("preg_match").expect("preg_match contract").requirements,
            &[crate::BuiltinRequirement::RuntimeCapability("pcre2")]
        );
        assert!(lookup("strlen")
            .expect("strlen contract")
            .requirements
            .is_empty());
    }

    /// The case-mapping pair is compiled through the iconv bridge, so its contract must say so
    /// (an earlier `mb_*` list answered first and left the iconv entry unreachable).
    #[test]
    fn mb_case_mapping_names_the_iconv_bridge() {
        for name in ["mb_strtoupper", "mb_strtolower"] {
            let requirements = lookup(name).expect("mb case contract").requirements;
            assert!(requirements.contains(&crate::BuiltinRequirement::Bridge("elephc_iconv")));
            assert!(requirements.contains(&crate::BuiltinRequirement::Bridge("elephc_mbstring")));
        }
    }
}
