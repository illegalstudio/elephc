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
                crate::catalog_data::CONTRACTS.len()
                    + crate::catalog_filter::CONTRACTS.len()
                    + crate::catalog_ftp::CONTRACTS.len()
                    + crate::catalog_gmp::CONTRACTS.len()
                    + crate::catalog_intl::CONTRACTS.len()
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
            contracts.extend_from_slice(crate::catalog_data::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_filter::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_ftp::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_gmp::CONTRACTS);
            contracts.extend_from_slice(crate::catalog_intl::CONTRACTS);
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

    /// Verifies the shared catalog validates and exposes every compiler/eval surface.
    #[test]
    fn catalog_is_valid_and_complete_for_all_contract_surfaces() {
        // The PHP-visible `curl_*` surface is published only with the `curl`
        // feature; see `crate::catalog_curl`'s module doc.
        let curl_surface = if cfg!(feature = "curl") { 35 } else { 0 };
        // +11 over main: the `__elephc_opcache_rt_*` runtime script-cache helpers this
        // branch adds (see `support.rs` for the roll-call).
        // +4: the `ptr_read_f32`/`ptr_write_f32`/`ptr_read_f64`/`ptr_write_f64` pointer builtins.
        // +1: `buffer_ptr`, the payload address of a buffer.
        // +5: SimpleXML loaders/import plus internal allocation and diagnostic helpers.
        // +5: native heap usage, peak reset, and allocation/free counters.
        // +8: FileInfo procedures and shared warning/deprecation helpers.
        // +4: internal pointer/zval aliases used by extension hosting.
        // +2: PHP 8.5 array value-edge functions.
        // +23: the rest of the mysqli procedural surface (bind_result/fetch, async poll,
        // statistics, warnings, change_user, ssl_set, statement attributes, and so on).
        // +1: `__elephc_reflection_class_build`, the internal call that runs a compiled
        // per-class `ReflectionClass` builder for `getDeclaringClass()`.
        // +1: `__elephc_eval_reflection_class_build`, its eval twin for the class names
        // eval-built member reflectors store.
        // +24: the `tidy_*` procedures of the tidy prelude.
        // +1: `phpinfo`, the module table the fileinfo php-src corpus inspects.
        // +1: `pack`, the binary formatter shared by the fileinfo corpus.
        // +1: `__elephc_call_strict_types`, the internal strictness reader the random
        // prelude's injected constructor calls.
        // +7: the complete `ctype_*` surface (cntrl/graph/lower/print/punct/upper/xdigit).
        // +2: the PHP-visible setlocale/nl_langinfo contracts declared by the locale prelude.
        // +3: the internal libc setlocale and nl_langinfo helpers it calls.
        // +2: `__elephc_builtin_warning_at` / `__elephc_builtin_deprecated_at`, the tokenizer
        // prelude's line-aware diagnostic helpers.
        // +3: `preg_grep`, `preg_last_error`, and `preg_last_error_msg`.
        // +1: the internal `__elephc_set_memory_limit` runtime setter.
        // +3: the internal compiled-pattern helpers the `preg_grep()` prelude calls.
        // +2: the PHP-visible `addcslashes()` and `parse_str()` contracts.
        // +7: the filter_* prelude contracts.
        // +1: the internal byte-preserving `parse_str()` query parser.
        // +2: the internal `__elephc_unserialize_store_property` and
        // `__elephc_phar_archive_valid` helpers.
        // +7: the ext/posix bridge builtins `posix_kill`, `posix_isatty`, `posix_geteuid`,
        // `posix_getpgrp`, `posix_get_last_error`, `posix_errno` and `posix_strerror`.
        // +10: the deprecated procedural `zip_*` prelude contracts.
        // +110: the PHP-visible sodium_* procedures.
        // +5: the password_* provider functions.
        // +1: the internal `__elephc_str_zero` payload-wipe helper.
        // +4: the internal `__elephc_ptr*` aliases the pack prelude calls.
        // +36: the ext/ftp prelude contracts.
        // +12: the ext/readline prelude contracts (13, `readline` included, which used to
        // be a compiler builtin).
        // PgSql adds its profile-aware catalog, PHP 8.0 resource adapter and internal E_NOTICE; proc adds ten.
        // +1: the internal `__elephc_array_iterator_allocate` ArrayObject iterator allocator.
        // PgSql adds its profile-aware catalog, PHP 8.0 resource adapter and internal E_NOTICE.
        // +3: the internal `__elephc_curl_easy_from_id` / `__elephc_curl_easy_setopt_null`
        // helpers the curl prelude calls, plus the `__elephc_set_display_errors` runtime
        // switch that publishes a live `ini_set('display_errors', …)`.
        // +1: `str_getcsv()`, sharing the `fgetcsv()` record parser.
        // +1: `str_rot13()`, with native and eval bindings.
        // The Intl packet adds its catalog on top of the CSV/pgsql/curl surface.
        // +1: `stristr()`, with AOT and eval bindings.
        // +1: `strpbrk()`, with AOT and eval bindings.
        // +13: the rest of ext/hash (key derivation, file and stream digests,
        // `hash_hmac_algos`, `md5_file`, `sha1_file`, the deprecated `mhash*` family).
        // +13: the eleven ext/standard aliases (`doubleval`, `fputs`, `pos`, `key_exists`,
        // `strchr`, `set_file_buffer`, `diskfreespace`, `socket_get_status`,
        // `socket_set_blocking`, `socket_set_timeout`, `stream_register_wrapper`) and the
        // `uniqid` / `get_debug_type` contracts of the version prelude.
        // +6: `acosh`, `asinh`, `atanh`, `expm1`, `log1p` and PHP 8.4's `fpow`.
        // +1: `array_find_key()`, the key-returning mode of the `array_find()` scan.
        // +1: `array_change_key_case()`.
        // +8: the keyed callback set operations (`array_diff_ukey`,
        // `array_diff_uassoc`, `array_udiff_assoc`, `array_udiff_uassoc` and their
        // `intersect` counterparts).
        // +19: ext/standard string functions (`strrchr`, `strspn`, `strcspn`,
        // `substr_compare`, `str_shuffle`, `soundex`, `levenshtein`, `utf8_encode`,
        // `utf8_decode`, `strnatcmp`, `strnatcasecmp`, `version_compare`, `str_increment`,
        // `str_decrement`, `stripcslashes`, `quoted_printable_decode`,
        // `htmlspecialchars_decode`, `similar_text`, `strtok`).
        // +4: `metaphone`, `hebrev`, `convert_uuencode`, `convert_uudecode`.
        // +1: `strcoll`, which calls libc's function.
        // +3: `http_build_query`, `unpack` and `get_html_translation_table`.
        // +2: `escapeshellarg` and `escapeshellcmd`, which classify bytes with libc `mblen()`.
        // +2: `error_get_last` and `error_clear_last`, on the error the diagnostics record.
        // +1: `dl`, which answers as php-src does with `enable_dl` off.
        // +1: `register_shutdown_function`, which queues callbacks for the end of the run.
        // +7: the ini configuration functions `get_cfg_var`, `get_include_path`,
        // `set_include_path`, `ini_parse_quantity`, `php_ini_loaded_file`,
        // `php_ini_scanned_files` and the `ini_alter` prelude alias.
        // +1: the internal `__elephc_ini_set_include_path` setter the ini wrappers call.
        // +3: `set_time_limit` and the internal `max_execution_time` reader and writer.
        assert_eq!(contracts().len(), 1941 + crate::catalog_sysv::CONTRACTS.len() + curl_surface);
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
}
