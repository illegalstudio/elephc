//! Pipeline-integration tests for the extracted `elephc-preludes` crate, kept at the
//! root because they drive root-only APIs (type checker, builtin registry, optimize passes).
//! Registered from `lib.rs` as `#[cfg(test)] mod preludes_oracle_tests;`.

//! The per-prelude modules glob-import the shared helpers; not every module uses every one.
#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]

use std::collections::HashSet;

use elephc_chopper::syntax::parser::ast::*;
use elephc_chopper::syntax::source::{SourceMode, SourceProfile};
use elephc_core::autoloaded_functions::AutoloadedFunctions;
use elephc_core::php_version::PhpVersion;

use crate::apm_prelude::{rewrite, wrap, Search};
use crate::curl_prelude::detect::{curl_classes, program_uses_curl, CURL_FUNCTIONS};
use crate::curl_prelude::prelude_source_for_version;
use crate::ffi_prelude::{api_enabled, bake_api_enabled, parse_ffi_enable};
use crate::fileinfo_prelude::detect::program_uses_fileinfo;
use crate::ftp_prelude::detect::program_uses_ftp;
use crate::func_args::desugar;
use crate::hash_prelude::detect::{program_uses_hash_surface, HASH_PRELUDE_FUNCTIONS};
use crate::image_prelude::detect::{
    activate_guarded_image_polyfills, deactivate_guarded_image_polyfills, program_uses_image,
};
use crate::mysqli_prelude::parsed_prelude_for_version;
use crate::pgsql_legacy_names::OWNERS;
use crate::prelude_prune::usage::{self, collect};
use crate::gmp_prelude::extern_declarations;
use crate::readline_prelude::detect::program_uses_readline;
use crate::synthetic_class::print::print_program;
use crate::synthetic_class::transcribe::{transcribe, transcribe_split};
use crate::synthetic_class::{e_str, reads_of};
use crate::testing_prelude::detect::program_uses_testing;
use crate::testing_prelude::discover::{append_driver, discover, driver_source, DiscoveredTest, DriverOptions};
use crate::tidy_prelude::detect::{program_uses_tidy, tidy_classes, tidy_functions};
use crate::types::call_args::expand_planned_positional_spreads;
use crate::tz_prelude::detect::program_uses_tz_introspection;
use crate::var_export_prelude::detect::{program_declares_var_export, program_references_var_export};
use crate::web_prelude::superglobal_needs;
use crate::xml_prelude::detect::{program_uses_xml, xml_classes, xml_functions};
use crate::xml_prelude::xml_declarations;
use crate::zip_prelude::detect::program_uses_zip;
use crate::dom_html_prelude::detect::DOM_HTML_CLASSES;

/// Prints `program`, re-parses the result, and asserts the two ASTs are the same one.
fn round_trip(label: &str, program: &Program) {
    let source = format!("<?php\n{}", print_program(program));
    let tokens = elephc_chopper::syntax::lexer::tokenize(&source)
        .unwrap_or_else(|error| panic!("{label}: printed source must tokenize: {error:?}"));
    let reparsed = elephc_chopper::syntax::parser::parse_internal(&tokens)
        .unwrap_or_else(|error| panic!("{label}: printed source must parse: {error:?}"));
    assert_eq!(program.len(), reparsed.len(), "{label}: declaration count after the round trip");
    for (built, parsed) in program.iter().zip(reparsed.iter()) {
        let name = match &built.kind {
            StmtKind::FunctionDecl { name, .. }
            | StmtKind::ClassDecl { name, .. }
            | StmtKind::ExternFunctionDecl { name, .. } => name.clone(),
            _ => "<statement>".to_string(),
        };
        assert_eq!(
            strip_spans(&format!("{:?}", built)),
            strip_spans(&format!("{:?}", parsed)),
            "{label}: {name} changed across the round trip"
        );
    }
}

/// Removes span payloads so a synthetic node and a parsed node compare on structure.
fn strip_spans<T: std::fmt::Debug>(value: &T) -> String {
    let rendered = format!("{:?}", value);
    let mut cleaned = String::with_capacity(rendered.len());
    let mut rest = rendered.as_str();
    while let Some(at) = rest.find("Span {") {
        cleaned.push_str(&rest[..at]);
        cleaned.push_str("Span");
        let after = &rest[at..];
        let close = after.find('}').map(|end| end + 1).unwrap_or(after.len());
        rest = &after[close..];
    }
    cleaned.push_str(rest);
    cleaned
}

/// Names one declaration for the oracle's failure message.
fn declaration_label(stmt: &Stmt) -> String {
    match &stmt.kind {
        StmtKind::FunctionDecl { name, .. } | StmtKind::ExternFunctionDecl { name, .. } => name.clone(),
        _ => "other".to_string(),
    }
}


mod core_prelude {
    use super::*;
    /// Core declaration bodies and interfaces remain valid for every supported target.
    #[test]
    fn core_declarations_check_on_every_supported_target() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let tokens = elephc_chopper::syntax::lexer::tokenize("<?php get_declared_classes();").unwrap();
            let program = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
            let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
            let program = crate::core_prelude::inject_if_used(program, false, false, &mut inventory);
            let program = elephc_core::hooks::resolve::get()(program).unwrap();
            let target = elephc_core::platform::Target::parse(target).unwrap();
            let result = crate::types::checker::check_types(&program, target)
                .unwrap_or_else(|error| panic!("Core declarations on {}: {error:?}", target.as_str()));
            assert!(result.classes.contains_key("WeakMap"));
            assert!(result.classes.contains_key("WeakReference"));
        }
    }
}


mod curl_prelude {

    use super::*;
    /// The gated source still tokenizes and parses on every profile: a stripped block that
    /// left an unbalanced brace would otherwise only fail when a user compiled for 8.4.
    #[test]
    fn every_version_parses() {
        for version in PhpVersion::ALL {
            let source = prelude_source_for_version(version);
            let tokens = elephc_chopper::syntax::lexer::tokenize(source.as_ref())
                .unwrap_or_else(|e| panic!("{version} curl prelude must tokenize: {e:?}"));
            elephc_chopper::syntax::parser::parse_internal(&tokens)
                .unwrap_or_else(|e| panic!("{version} curl prelude must parse: {e:?}"));
        }
    }
}


mod ffi_prelude {

    use super::*;
    use crate::ffi_prelude::build;
    /// The prelude gives `FFI::new` the concrete `FFI\CData` result PHP declares.
    #[test]
    fn new_returns_cdata() {
        let mut program = build::ffi_declarations();
        let tokens = elephc_chopper::syntax::lexer::tokenize("<?php $ffi = FFI::cdef('int abs(int);'); echo $ffi->abs(-3); $x = FFI::new('int'); var_dump($x); FFI::sizeof($x);").expect("tokenize");
        program.extend(elephc_chopper::syntax::parser::parse_internal(&tokens).expect("parse"));
        let program = elephc_core::hooks::resolve::get()(program).expect("resolve");
        let program = crate::func_args::desugar(program).expect("func_args desugar");
        let checked = crate::types::checker::check_types(
            &program,
            elephc_core::platform::Target::parse("macos-aarch64").expect("target"),
        )
        .expect("check");
        let class = checked.classes.get("FFI").expect("FFI");
        let signature = class.static_methods.get(&elephc_chopper::syntax::names::php_symbol_key("new")).expect("new");
        assert!(matches!(signature.return_type, elephc_core::value_model::PhpType::Object(_)), "{:?}", signature.return_type);
    }
}


mod proc_prelude {

    use super::*;
    /// The helpers type-check on every supported target, and the bridge is declared once.
    #[test]
    fn proc_declarations_check_on_every_supported_target() {
        for target in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let tokens = elephc_chopper::syntax::lexer::tokenize("<?php proc_nice(0);").unwrap();
            let program = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
            let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
            let program = crate::proc_prelude::inject_if_used(program, false, &mut inventory);
            let externs = program
                .iter()
                .filter(|stmt| matches!(stmt.kind, StmtKind::ExternFunctionDecl { .. }))
                .count();
            assert_eq!(externs, crate::proc_prelude::EXTERNS.len());
            let program = elephc_core::hooks::resolve::get()(program).unwrap();
            let target = elephc_core::platform::Target::parse(target).unwrap();
            crate::types::checker::check_types(&program, target)
                .unwrap_or_else(|error| panic!("proc declarations on {}: {error:?}", target.as_str()));
        }
    }
}


mod synthetic_class_print {

    use super::*;
    /// THE PROPERTY THAT MAKES THIS TOOL USABLE AS AN ORACLE: printing a built prelude and
    /// parsing the result yields the SAME AST. Run over every prelude built in Rust, so a
    /// printer gap shows up as a failing round trip rather than as a test asserting about a
    /// program that was never built.
    #[test]
    fn printing_round_trips() {
        round_trip("hash", &crate::hash_prelude::hash_declarations());
        round_trip("tz", &crate::tz_prelude::tz_declarations());
        round_trip(
            "var_export",
            &crate::var_export_prelude::var_export_declarations(),
        );
        round_trip(
            "version",
            &crate::version_prelude::version_declarations(
                &["phpversion", "php_uname", "php_sapi_name"],
                PhpVersion::Php85,
                true,
            ),
        );
        round_trip("list_id", &crate::list_id_prelude::list_id_declarations());
        round_trip("pcre", &crate::pcre_prelude::pcre_declarations());
        for version in PhpVersion::ALL {
            round_trip(
                "pdo",
                &crate::pdo_prelude::build::pdo_declarations(
                    version,
                    crate::pdo_prelude::OptionalDrivers::from_build_environment(),
                ),
            );
        }
        round_trip("image", &crate::image_prelude::image_declarations());
        round_trip(
            "opcache env helpers",
            &crate::opcache_prelude::env_override_declarations(),
        );
        round_trip(
            "opcache state helpers",
            &crate::opcache_prelude::build::state_helper_decls(),
        );
        // `PhpVersion::ALL` is an array of values upstream, not a slice of references, and it
        // now spans seven profiles rather than four — so this loop widened on its own.
        for version in PhpVersion::ALL {
            round_trip(
                "opcache ini helpers",
                &crate::opcache_prelude::ini_helper_declarations(version, &[]),
            );
            round_trip(
                "web",
                &crate::web_prelude::build::web_declarations(version, &[], crate::web_prelude::SuperglobalNeeds::ALL),
            );
        }
        round_trip("web wrapper", &vec![crate::web_prelude::web_wrap_stmt()]);
    }
}


mod version_prelude {
    use crate::version_prelude::*;

    use super::*;
    /// A name the autoload closure references is injected, and one it declares is left to it.
    #[test]
    fn autoload_closure_references_inject_and_declarations_win() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let facts = AutoloadedFunctions::for_test(
            &["php_sapi_name", "zend_version"],
            &["zend_version"],
            false,
        );
        let injected = inject_if_used(
            elephc_chopper::syntax::parser::parse(&elephc_chopper::syntax::lexer::tokenize("<?php echo 1;").unwrap()).unwrap(),
            PhpVersion::default(),
            &facts,
            &mut inventory,
        );
        let declares = |name| elephc_core::hooks::program_declares::get()(&injected, name);
        assert!(declares("php_sapi_name"));
        assert!(!declares("zend_version"));
        assert!(!declares("ini_restore"));
    }
}


mod xml_prelude {

    use super::*;
    /// The surface is fixed: the extern block, the two classes, the 54 prelude-provided
    /// functions and the twelve `__elephc_xml_*` twins the registry builtins lower to.
    #[test]
    fn declares_the_classes_and_every_function() {
        let mut classes = Vec::new();
        let mut functions = Vec::new();
        let mut externs = 0;
        for stmt in xml_declarations() {
            match &stmt.kind {
                StmtKind::ClassDecl { name, .. } => classes.push(name.clone()),
                StmtKind::FunctionDecl { name, .. } => functions.push(name.clone()),
                StmtKind::ExternFunctionDecl { .. } => externs += 1,
                other => panic!("unexpected prelude statement {other:?}"),
            }
        }
        assert_eq!(classes, vec!["XMLParser", "XMLWriter"]);
        assert_eq!(externs, 69);
        assert_eq!(functions.len(), 66);
        let catalog: std::collections::BTreeSet<&str> = elephc_builtin_contract::contracts()
            .iter()
            .filter(|contract| contract.area == elephc_builtin_contract::Area::Xml)
            .filter(|contract| contract.kind == elephc_builtin_contract::BuiltinKind::PreludeProvided)
            .map(|contract| contract.name)
            .collect();
        let simplexml_functions = crate::simplexml_prelude::declarations().into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name),
                _ => None,
            }).collect::<Vec<_>>();
        let declared: std::collections::BTreeSet<&str> = functions
            .iter()
            .chain(simplexml_functions.iter())
            .map(String::as_str)
            .filter(|name| !name.starts_with("__elephc_"))
            .collect();
        assert_eq!(declared, catalog, "prelude functions must be exactly the prelude-provided contracts");
        let helpers: std::collections::BTreeSet<&str> = elephc_builtin_contract::contracts()
            .iter()
            .filter(|contract| contract.area == elephc_builtin_contract::Area::Xml)
            .filter(|contract| contract.kind == elephc_builtin_contract::BuiltinKind::Function)
            .flat_map(|contract| crate::builtins::xml::prelude_helpers_for(contract.name))
            .copied()
            .collect();
        let twins: std::collections::BTreeSet<&str> = functions
            .iter()
            .map(String::as_str)
            .filter(|name| name.starts_with("__elephc_"))
            .collect();
        assert_eq!(twins, helpers, "every registry-builtin twin is declared, and nothing else");
    }
}

#[cfg(test)]
mod curl_version_tests {
    use super::*;
    use crate::curl_prelude::*;
    use elephc_core::php_version::PhpVersion;

    /// 8.5 (elephc's default) declares `curl_multi_get_handles()`; every earlier profile
    /// must not, because those runtimes do not have the function at all.
    #[test]
    fn curl_multi_get_handles_is_php_85_only() {
        for version in PhpVersion::ALL {
            let source = prelude_source_for_version(version);
            let declared = source.contains("function curl_multi_get_handles(");
            assert_eq!(
                declared,
                version >= PhpVersion::Php85,
                "curl_multi_get_handles must be declared exactly for PHP >= 8.5, not {version}"
            );
        }
    }

    /// Stripping the 8.5 block must not take any of the version-independent multi surface
    /// with it — the failure mode of a mis-placed end marker.
    #[test]
    fn every_version_keeps_the_version_independent_multi_surface() {
        for version in PhpVersion::ALL {
            let source = prelude_source_for_version(version);
            for declaration in [
                "final class CurlMultiHandle {",
                "function curl_multi_init(): CurlMultiHandle {",
                "function curl_multi_add_handle(",
                "function curl_multi_exec(",
                "function curl_multi_info_read(",
                "function curl_multi_getcontent(",
                "function curl_multi_strerror(",
            ] {
                assert!(
                    source.contains(declaration),
                    "{version} must keep {declaration}"
                );
            }
        }
    }

    /// `curl_share_init_persistent()`/`CurlSharePersistentHandle` are PHP 8.5 ONLY, the
    /// same PHP-version-profile gate `curl_multi_get_handles()` has — every earlier
    /// profile must not declare either.
    #[test]
    fn curl_share_init_persistent_is_php_85_only() {
        for version in PhpVersion::ALL {
            let source = prelude_source_for_version(version);
            for declaration in [
                "function curl_share_init_persistent(",
                "final class CurlSharePersistentHandle {",
            ] {
                assert_eq!(
                    source.contains(declaration),
                    version >= PhpVersion::Php85,
                    "{declaration} must be declared exactly for PHP >= 8.5, not {version}"
                );
            }
        }
    }

    /// Stripping EITHER 8.5 block must not take the version-independent SHARE surface with
    /// it: `CurlShareHandle` and its functions are PHP 8.0+ and must survive every profile,
    /// unlike `CurlSharePersistentHandle` above.
    #[test]
    fn every_version_keeps_the_version_independent_share_surface() {
        for version in PhpVersion::ALL {
            let source = prelude_source_for_version(version);
            for declaration in [
                "final class CurlShareHandle {",
                "function curl_share_init(): CurlShareHandle {",
                "function curl_share_setopt(",
                "function curl_share_close(",
                "function curl_share_errno(",
                "function curl_share_strerror(",
            ] {
                assert!(
                    source.contains(declaration),
                    "{version} must keep {declaration}"
                );
            }
        }
    }

}

/// THE SURFACE AUDIT: every PHP-visible name in the frozen
/// `scripts/docs/curl_surface.json` has a home, and naming it is enough to pull the
/// prelude in.
///
/// The three halves of "does elephc implement `ext/curl`?" live in three different
/// places, and each needs its own ratchet against the same frozen file:
///
/// - FUNCTIONS and CLASSES — here. Declared by the prelude, and reachable by
///   `detect::program_uses_curl` so the declaration is actually injected.
/// - CONSTANTS — the shared constant catalog (`elephc_builtin_contract` `catalog_constants_curl`)
///   (`curl_constants_match_frozen_surface` in that crate's `symbol_registry`, both
///   directions, 689 names); Magician reads the same catalog, there is no eval fork.
/// - `CURLOPT_*` BEHAVIOUR — `elephc_curl::tests`
///   (`every_frozen_curlopt_is_classified` proves none is silently unknown;
///   `option_table_matches_the_frozen_surface` proves none is silently misclassified,
///   with the deliberate rejections listed by name).
///
/// This module deliberately re-reads the JSON instead of hard-coding a second list:
/// a name added to the frozen surface without a home must FAIL here, which is the
/// only thing that keeps "complete `ext/curl` surface" an auditable claim rather
/// than a prose one.
#[cfg(test)]
mod surface_audit_tests {
    use super::*;
    use crate::curl_prelude::*;
    use elephc_core::php_version::PhpVersion;
    use std::path::Path;

    /// The names the frozen surface records as PHP 8.5 additions.
    /// Their `sources` entry is the plan/docs marker rather than a probed 8.4 binary.
    const PHP_85_SOURCE_MARKER: &str = "php-8.5 (plan/docs)";

    /// Re-parses the frozen surface at test time — the same source of truth the
    /// constant tables and the bridge's option table are generated from.
    fn frozen_surface() -> serde_json::Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/docs/curl_surface.json");
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        serde_json::from_str(&raw).expect("curl_surface.json must be valid JSON")
    }

    /// Returns whether the frozen entry for a name is marked PHP 8.5-only.
    fn is_php_85_only(entry: &serde_json::Value) -> bool {
        if let Some(sources) = entry.get("sources").and_then(|v| v.as_array()) {
            return sources
                .iter()
                .all(|source| source.as_str() == Some(PHP_85_SOURCE_MARKER));
        }
        entry.get("source_note").and_then(|v| v.as_str()) == Some(PHP_85_SOURCE_MARKER)
    }

    /// EVERY function in the frozen surface is declared by the prelude for the PHP
    /// version that has it — and the 8.5-only ones are declared for 8.5 ONLY, so an
    /// `--php-version 8.4` build fails them as "undefined function" the way that
    /// runtime would.
    #[test]
    fn every_frozen_function_is_declared_for_its_php_versions() {
        let surface = frozen_surface();
        let functions = surface["functions"]
            .as_object()
            .expect("frozen surface must carry a functions map");
        assert_eq!(functions.len(), 35, "the frozen ext/curl function count changed");

        for (name, entry) in functions {
            let php_85_only = is_php_85_only(entry);
            let declaration = format!("function {name}(");
            for version in PhpVersion::ALL {
                let source = prelude_source_for_version(version);
                let declared = source.contains(&declaration);
                let expected = !php_85_only || version >= PhpVersion::Php85;
                assert_eq!(
                    declared, expected,
                    "{name}() must be declared exactly when expected on {version} \
                     (php_85_only={php_85_only}); the frozen surface lists it, so it \
                     needs a prelude wrapper or an explicit version gate"
                );
            }
        }
    }

    /// EVERY class in the frozen surface is declared by the prelude, under the same
    /// 8.5 gate. `CURLFile`/`CURLStringFile` are user-constructible; the four handle
    /// classes are `final` and minted only by the runtime.
    #[test]
    fn every_frozen_class_is_declared_for_its_php_versions() {
        let surface = frozen_surface();
        let classes = surface["classes"]
            .as_object()
            .expect("frozen surface must carry a classes map");
        assert_eq!(classes.len(), 6, "the frozen ext/curl class count changed");

        for (name, entry) in classes {
            let php_85_only = is_php_85_only(entry);
            for version in PhpVersion::ALL {
                let source = prelude_source_for_version(version);
                let declared = source.contains(&format!("class {name} {{"))
                    || source.contains(&format!("class {name}\n"));
                let expected = !php_85_only || version >= PhpVersion::Php85;
                assert_eq!(
                    declared, expected,
                    "class {name} must be declared exactly when expected on {version} \
                     (php_85_only={php_85_only})"
                );
            }
        }
    }

    /// A DECLARATION IS USELESS IF DETECTION NEVER INJECTS IT. Naming any frozen
    /// function must make `detect::program_uses_curl` true, or a program calling it
    /// would compile as "undefined function" while the prelude sat unused (locked
    /// decision 4 makes injection demand-driven, so this is the failure mode).
    #[test]
    fn naming_any_frozen_function_triggers_injection() {
        let surface = frozen_surface();
        let functions = surface["functions"]
            .as_object()
            .expect("frozen surface must carry a functions map");
        for name in functions.keys() {
            let program = format!("<?php {name}();");
            assert!(
                program_triggers_curl(&program),
                "calling {name}() must trigger curl prelude injection, but detection \
                 did not recognize it (see src/curl_prelude/detect.rs)"
            );
        }
    }

    /// The same gate for the six classes, in the two positions that matter most: a
    /// `new` expression and an `instanceof` test. `CurlHandle` is not constructible at
    /// run time, but detection is purely syntactic and must fire either way.
    #[test]
    fn naming_any_frozen_class_triggers_injection() {
        let surface = frozen_surface();
        let classes = surface["classes"]
            .as_object()
            .expect("frozen surface must carry a classes map");
        for name in classes.keys() {
            for program in [
                format!("<?php $x = new {name}();"),
                format!("<?php $x = null; $y = $x instanceof {name};"),
                format!("<?php function f({name} $h): void {{ $h->x = 1; }}"),
            ] {
                assert!(
                    program_triggers_curl(&program),
                    "{program} must trigger curl prelude injection, but detection did \
                     not recognize class {name}"
                );
            }
        }
    }

    /// Parses a PHP snippet and asks the real detector whether it uses curl.
    fn program_triggers_curl(source: &str) -> bool {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source)
            .unwrap_or_else(|e| panic!("audit snippet must tokenize ({source}): {e:?}"));
        let program = elephc_chopper::syntax::parser::parse_internal(&tokens)
            .unwrap_or_else(|e| panic!("audit snippet must parse ({source}): {e:?}"));
        detect::program_uses_curl(&program)
    }

    /// The audit's own negative control: a curl-free program must NOT pull the prelude
    /// in. Without this, a detector that always answered `true` would pass every test
    /// above while breaking the pay-for-use guarantee for the whole language.
    #[test]
    fn a_curl_free_program_does_not_trigger_injection() {
        for source in [
            "<?php echo 1;",
            "<?php function curl_helper($x) { return $x; } curl_helper(1);",
            "<?php $c = new Curler(); $c->run();",
        ] {
            assert!(
                !program_triggers_curl(source),
                "{source} must NOT trigger curl prelude injection"
            );
        }
    }
}

/// How the injected curl surface meets declaration reachability.
///
/// Declaration pruning runs over EVERY program and the curl prelude is the largest thing it
/// can be handed, so what it may and may not delete here is worth pinning rather than
/// inferring. Two facts, each measured rather than assumed:
///
/// 1. `--with-curl` needs the prelude's inventory group in `PruneOptions::forced_groups`, or
///    the flag injects a surface the pruner deletes again on the next pass.
/// 2. The prelude's dynamic-dispatch sites hand off a USER-SUPPLIED callable, so their
///    dynamic hazards are load-bearing and must NOT be cleared the way
///    `PreludeInventory::record_internal_callable_method` clears PDO's. NO curl declaration
///    is registered, and what keeps that answer honest is
///    `elephc_core::prelude_inventory::tests::curl_prelude_dispatches_only_user_callables`,
///    which enumerates the hazard sites — it lives there rather than here because the
///    per-declaration scan it reads is private to the reachability module.
#[cfg(test)]
mod reachability_tests {
    use super::*;
    use std::collections::HashSet;

    use elephc_core::prelude_inventory::{PreludeInventory, PruneOptions};
    use elephc_chopper::syntax::parser::ast::{Program, Stmt, StmtKind};

    /// Runs the real frontend over `source` with the curl prelude injected.
    fn injected(source: &str, force: bool) -> (Program, PreludeInventory, crate::types::CheckResult) {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse");
        let program = crate::autoload::collect_aliases(program).expect("alias collection failed");
        let mut inventory = PreludeInventory::new();
        let program = crate::curl_prelude::inject_if_used(program, force, &mut inventory);
        let program = elephc_core::hooks::resolve::get()(program).expect("fixture must resolve");
        let program = crate::func_args::desugar(program).expect("fixture must desugar");
        let program = crate::optimize::fold_constants(program);
        let check = crate::types::check(&program).expect("fixture must type check");
        (program, inventory, check)
    }

    /// Prunes one injected fixture, optionally forcing the `curl` inventory group.
    fn prune(source: &str, force: bool, forced_group: bool) -> Program {
        let (program, inventory, mut check) = injected(source, force);
        let forced: HashSet<String> = if forced_group {
            ["curl".to_string()].into_iter().collect()
        } else {
            HashSet::new()
        };
        let exported = HashSet::new();
        crate::optimize::prune_unreachable_declarations(
            program,
            &mut check,
            PruneOptions {
                inventory: &inventory,
                forced_groups: &forced,
                exported_functions: &exported,
                eval_forced: false,
            },
        )
    }

    /// Returns whether a top-level function declaration survives.
    fn has_function(program: &[Stmt], name: &str) -> bool {
        program.iter().any(|statement| {
            matches!(&statement.kind, StmtKind::FunctionDecl { name: declared, .. }
                if declared.eq_ignore_ascii_case(name))
        })
    }

    /// Returns whether a top-level class declaration survives.
    fn has_class(program: &[Stmt], name: &str) -> bool {
        program.iter().any(|statement| {
            matches!(&statement.kind, StmtKind::ClassDecl { name: declared, .. }
                if declared.eq_ignore_ascii_case(name))
        })
    }

    /// Verifies `--with-curl` keeps the whole injected surface, and that it takes the forced
    /// inventory group to do it.
    ///
    /// The fixture NEVER MENTIONS CURL — that is the case `--with-curl` exists for, a program
    /// whose only route to the surface is one the compiler cannot see (an `eval()` body, a
    /// computed function name). Injection alone is not enough for it: with no executable edge
    /// and no forced group, reachability correctly concludes nothing reaches `curl_init()` and
    /// deletes the surface the flag just asked for. The negative half is the point of the
    /// test, not decoration.
    #[test]
    fn forcing_the_curl_group_keeps_the_whole_surface() {
        let source = "<?php function helper(): int { return 1; } echo helper();";

        let forced = prune(source, true, true);
        assert!(has_function(&forced, "curl_init"), "--with-curl must keep curl_init()");
        assert!(
            has_function(&forced, "curl_multi_init"),
            "--with-curl must keep the multi surface"
        );
        assert!(has_class(&forced, "CurlHandle"), "--with-curl must keep CurlHandle");
        assert!(has_class(&forced, "CURLFile"), "--with-curl must keep CURLFile");

        let unforced = prune(source, true, false);
        assert!(
            !has_function(&unforced, "curl_init") && !has_class(&unforced, "CurlHandle"),
            "without the forced group the injected surface is pruned away again — which is \
             why `pipeline::compile` lists `curl` in `forced_groups`"
        );
    }

    /// Verifies a callback named only by a STRING through `curl_setopt()` survives pruning.
    ///
    /// THIS IS WHY NO CURL DECLARATION IS REGISTERED WITH
    /// `PreludeInventory::record_internal_callable_method`. PDO registers four methods whose
    /// generic callable syntax only ever invokes closure descriptors the prelude itself
    /// created; clearing their dynamic hazards is safe because no user declaration can be on
    /// the other end. Curl's two dynamic sites are the opposite: `curl_setopt()` asks
    /// `is_callable($value)` about the USER'S value, and `__elephc_curl_sync_read_slot`'s
    /// dispatcher `call_user_func($user, …)`s the user's read callback. The user writes the
    /// name as a bare string into a `mixed $value` parameter, and nothing connects that string
    /// to the declaration — so the prelude's dynamic-function hazard is the ONLY thing keeping
    /// `my_writer` alive, and registering `curl_setopt` as internal-callable would silently
    /// delete a callback the program still calls. Verified by removing the `curl_setopt()`
    /// line: `my_writer` is then pruned and this assertion fails.
    #[test]
    fn a_string_named_curl_callback_survives_pruning() {
        let pruned = prune(
            "<?php function my_writer($ch, string $data): int { return 1; } \
             $ch = curl_init('https://example.com'); \
             curl_setopt($ch, CURLOPT_WRITEFUNCTION, 'my_writer'); \
             curl_exec($ch);",
            false,
            false,
        );
        assert!(
            has_function(&pruned, "my_writer"),
            "a CURLOPT_WRITEFUNCTION callback named by string must not be pruned"
        );
    }
}


#[cfg(test)]
mod oracle_proc_prelude_tests {
    use super::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;


    /// A program that names no proc function is left untouched.
    #[test]
    fn programs_without_proc_calls_are_not_injected() {
        let tokens = elephc_chopper::syntax::lexer::tokenize("<?php echo popen('true', 'r') ? 1 : 0;").unwrap();
        let program = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
        let before = program.len();
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        assert_eq!(crate::proc_prelude::inject_if_used(program, false, &mut inventory).len(), before);
    }
}

#[cfg(test)]
mod oracle_version_prelude_tests {
    //! Purpose:
    //! Unit tests for pay-for-use selection and version baking in the version prelude.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Assertions are on the injected DECLARATIONS, so a template that stops parsing or a
    //!   detector that stops matching fails here rather than at link time.

    use super::*;
    use crate::version_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;

    /// Parses a PHP fixture before version-prelude injection.
    fn parse(source: &str) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse")
    }

    /// Injects the version prelude with a throwaway declaration inventory.
    fn inject_for_test(program: Program, php_version: PhpVersion) -> Program {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        inject_if_used(program, php_version, &AutoloadedFunctions::default(), &mut inventory)
    }


    /// Returns whether an injected program declares a free function.
    fn declares(program: &Program, expected: &str) -> bool {
        program.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StmtKind::FunctionDecl { name, .. } if name.eq_ignore_ascii_case(expected)
            )
        })
    }

    /// Regression: a function of the same name inside a namespace is a different function, so
    /// the global builtin is still injected next to it.
    #[test]
    fn namespaced_homonym_does_not_hide_the_global_function() {
        let injected = inject_for_test(
            parse(
                "<?php namespace App; function uniqid(): string { return \"x\"; } \
                 function get_debug_type(string $a, string $b): string { return $a; } \
                 echo \\uniqid(), \\get_debug_type(1);",
            ),
            PhpVersion::default(),
        );
        let global = |name| elephc_core::hooks::program_declares_global::get()(&injected, name);
        assert!(global("uniqid"));
        assert!(global("get_debug_type"));
    }

    /// A program that references nothing carries no version-prelude declaration.
    #[test]
    fn unrelated_program_gets_nothing() {
        let program = parse("<?php echo 1;");
        let injected = inject_for_test(program, PhpVersion::Php85);
        assert!(!declares(&injected, "zend_version"));
        assert!(!declares(&injected, "php_sapi_name"));
        assert!(!declares(&injected, "ini_restore"));
    }

    /// Each function is injected independently of the others.
    #[test]
    fn each_function_is_injected_independently() {
        let injected = inject_for_test(parse("<?php echo zend_version();"), PhpVersion::Php85);
        assert!(declares(&injected, "zend_version"));
        assert!(!declares(&injected, "php_sapi_name"));
        assert!(!declares(&injected, "ini_restore"));

        let injected = inject_for_test(parse("<?php ini_restore('x');"), PhpVersion::Php85);
        assert!(declares(&injected, "ini_restore"));
        assert!(!declares(&injected, "zend_version"));
    }

    /// A user declaration of the same name wins; the prelude copy is not injected.
    #[test]
    fn user_declaration_is_not_clobbered() {
        let source = "<?php function ini_restore(string $o): void {} ini_restore('x');";
        let injected = inject_for_test(parse(source), PhpVersion::Php85);
        let count = injected
            .iter()
            .filter(|stmt| {
                matches!(
                    &stmt.kind,
                    StmtKind::FunctionDecl { name, .. } if name.eq_ignore_ascii_case("ini_restore")
                )
            })
            .count();
        assert_eq!(count, 1, "the user declaration must be the only one");
    }

    /// The baked Zend version follows the compile-target profile.
    ///
    /// Asserts on the LITERAL the declaration returns, not on the source text that used to
    /// carry it: the version reaches the program as a `StringLiteral` in the built body, so a
    /// profile that stopped being baked in fails here.
    #[test]
    fn zend_version_body_follows_profile() {
        for (profile, expected) in [
            (PhpVersion::Php82, "4.2.0"),
            (PhpVersion::Php83, "4.3.0"),
            (PhpVersion::Php84, "4.4.0"),
            (PhpVersion::Php85, "4.5.0"),
        ] {
            let injected = inject_for_test(parse("<?php echo zend_version();"), profile);
            assert!(declares(&injected, "zend_version"));

            let baked = injected
                .iter()
                .find_map(|stmt| match &stmt.kind {
                    StmtKind::FunctionDecl { name, body, .. } if name == "zend_version" => {
                        body.first().and_then(|first| match &first.kind {
                            StmtKind::Return(Some(expr)) => match &expr.kind {
                                elephc_chopper::syntax::parser::ast::ExprKind::StringLiteral(value) => {
                                    Some(value.clone())
                                }
                                _ => None,
                            },
                            _ => None,
                        })
                    }
                    _ => None,
                })
                .expect("zend_version must return a literal");
            assert_eq!(baked, expected, "{profile:?} must bake {expected}");
        }
    }

    /// A string-literal reference (the `function_exists` / callable form) still injects.
    #[test]
    fn string_literal_reference_injects() {
        let injected = inject_for_test(
            parse("<?php var_dump(function_exists('php_sapi_name'));"),
            PhpVersion::Php85,
        );
        assert!(declares(&injected, "php_sapi_name"));
    }
}

#[cfg(test)]
mod oracle_prelude_detect_tests {
    //! Purpose:
    //! Unit tests for the generic usage AST walk over both OPcache prelude function
    //! names: a procedural call, a string reference (function_exists/callable), and a
    //! nested reference are detected; an unrelated program is not; and a user
    //! declaration is recognized. Exercised for `opcache_get_configuration` and
    //! `opcache_reset`.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - These tests drive `program_references`, which is a thin `is_some()` wrapper over
    //!   `first_reference`, so they cover the span-returning walk too. `first_reference`
    //!   additionally has span-specific tests below.

    use super::*;
    use crate::prelude_detect::*;

    /// The two OPcache prelude function names, exercised by every reference test.
    const GET_CONFIGURATION: &str = "opcache_get_configuration";
    const RESET: &str = "opcache_reset";

    /// Parses source the way `inject_if_used` sees it: tokenize then parse.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// A procedural `opcache_get_configuration()` call is detected.
    #[test]
    fn detects_procedural_call() {
        assert!(program_references(
            &parse(r#"<?php $c = opcache_get_configuration();"#),
            GET_CONFIGURATION
        ));
    }

    /// A procedural `opcache_reset()` call is detected.
    #[test]
    fn detects_reset_call() {
        assert!(program_references(
            &parse(r#"<?php var_dump(opcache_reset());"#),
            RESET
        ));
    }

    /// An `"opcache_reset"` string (function_exists/callable) is detected.
    #[test]
    fn detects_reset_string_reference() {
        assert!(program_references(
            &parse(r#"<?php if (function_exists("opcache_reset")) { echo "y"; }"#),
            RESET
        ));
    }

    /// A nested reference inside a function body is detected.
    #[test]
    fn detects_nested_reference() {
        assert!(program_references(
            &parse(r#"<?php function f() { return opcache_reset(); }"#),
            RESET
        ));
    }

    /// An enum method can execute opaque eval source even though the enum has no destructor.
    #[test]
    fn detects_eval_inside_an_enum_method() {
        let program = parse(r#"<?php
enum EvalOwner {
    case Ready;
    public static function load(string $source): void { eval($source); }
}
"#);
        assert!(first_reference(&program, Symbol::function("eval")).is_some());
    }

    /// A class declared in an enum method must participate in destructor-enumeration checks.
    #[test]
    fn detects_destructor_declared_inside_an_enum_method() {
        let program = parse(r#"<?php
enum DeclarationOwner {
    case Ready;
    public static function load(): void {
        class NestedPayload {
            public function __destruct() { throw new RuntimeException('cleanup'); }
        }
    }
}
"#);
        assert!(first_reference(
            &program,
            Symbol::syntactic(SymbolKind::DestructorDeclaration),
        ).is_some());
    }

    /// Case-insensitive matching, as PHP function names are.
    #[test]
    fn detects_case_insensitive() {
        assert!(program_references(&parse(r#"<?php OPCACHE_RESET();"#), RESET));
    }

    /// Detection is per-name: a program using only `opcache_reset` does not count as
    /// referencing `opcache_get_configuration`.
    #[test]
    fn reference_detection_is_per_name() {
        let program = parse(r#"<?php opcache_reset();"#);
        assert!(program_references(&program, RESET));
        assert!(!program_references(&program, GET_CONFIGURATION));
    }

    /// A program with no reference is not detected.
    #[test]
    fn ignores_unrelated_program() {
        let program = parse(r#"<?php $a = [1, 2]; echo count($a);"#);
        assert!(!program_references(&program, GET_CONFIGURATION));
        assert!(!program_references(&program, RESET));
    }

    /// A user-declared function is recognized so the prelude is skipped, per name.
    #[test]
    fn detects_user_declaration() {
        let program = parse(r#"<?php function opcache_reset(): bool { return true; }"#);
        assert!(program_declares(&program, RESET));
        assert!(!program_declares(&program, GET_CONFIGURATION));
    }

    /// Only a global declaration counts for `program_declares_global`: a function declared in
    /// a braced or a statement-form namespace is a different function.
    #[test]
    fn global_declaration_ignores_namespaced_homonyms() {
        let braced = parse(r#"<?php namespace App { function preg_grep() {} } namespace { preg_grep('/a/', []); }"#);
        assert!(program_declares(&braced, "preg_grep"));
        assert!(!program_declares_global(&braced, "preg_grep"));
        let statement = parse("<?php\nnamespace App;\nfunction preg_grep() {}\n");
        assert!(!program_declares_global(&statement, "preg_grep"));
        let global_block = parse(r#"<?php namespace App { } namespace { function preg_grep() {} }"#);
        assert!(program_declares_global(&global_block, "preg_grep"));
        assert!(program_declares_global(&parse(r#"<?php function PREG_GREP() {}"#), "preg_grep"));
    }

    /// A program that only calls it does not count as declaring it.
    #[test]
    fn call_is_not_a_declaration() {
        assert!(!program_declares(
            &parse(r#"<?php opcache_reset();"#),
            RESET
        ));
    }

    /// `first_reference` reports the line of the reference, not of the program start,
    /// which is what makes it usable as a diagnostic anchor.
    #[test]
    fn first_reference_reports_the_reference_line() {
        let program = parse("<?php\n$a = 1;\n$b = 2;\nopcache_reset();\n");
        let span = first_reference(&program, Symbol::function(RESET)).expect("reference must be found");
        assert_eq!(span.line, 4);
    }

    /// `first_reference` reports the FIRST occurrence when several exist, so the
    /// diagnostic points at the earliest place the program became dependent.
    #[test]
    fn first_reference_reports_the_earliest_occurrence() {
        let program = parse("<?php\nopcache_reset();\n$x = 1;\nopcache_reset();\n");
        let span = first_reference(&program, Symbol::function(RESET)).expect("reference must be found");
        assert_eq!(span.line, 2);
    }

    /// `first_reference` reaches inside a nested body and reports that inner line rather
    /// than the enclosing declaration's line.
    #[test]
    fn first_reference_descends_into_nested_bodies() {
        let program = parse("<?php\nfunction f() {\n    return opcache_reset();\n}\n");
        let span = first_reference(&program, Symbol::function(RESET)).expect("reference must be found");
        assert_eq!(span.line, 3);
    }

    /// An absent name yields `None`, the condition `program_references` reports as false.
    #[test]
    fn first_reference_is_none_when_absent() {
        assert!(first_reference(&parse(r#"<?php echo 1;"#), Symbol::function(RESET)).is_none());
    }

    /// A bare global constant reference is found, which the function-only walk could not
    /// see: `ConstRef` used to sit in the "carries no call site" arm, making
    /// `PHP_VERSION_ID` — the canonical profile-dependent construct — invisible.
    #[test]
    fn constant_reference_is_detected() {
        let program = parse("<?php\n$a = 1;\nif (PHP_VERSION_ID >= 80400) { echo 'new'; }\n");
        let span = first_reference(&program, Symbol::constant("PHP_VERSION_ID"))
            .expect("constant reference must be found");
        assert_eq!(span.line, 3);
    }

    /// Constant matching is CASE-SENSITIVE, as PHP global constants are.
    #[test]
    fn constant_matching_is_case_sensitive() {
        let program = parse(r#"<?php echo php_version_id;"#);
        assert!(first_reference(&program, Symbol::constant("PHP_VERSION_ID")).is_none());
    }

    /// A constant name appearing inside a STRING is prose, not a reference. This is the
    /// difference that makes the constant kind worth having: the function kind matches
    /// strings on purpose (`function_exists`), and reusing it for constants would flag
    /// every help message that happens to name one.
    #[test]
    fn constant_in_a_string_is_not_a_reference() {
        let program = parse(r#"<?php echo "requires PHP_VERSION_ID >= 80400";"#);
        assert!(first_reference(&program, Symbol::constant("PHP_VERSION_ID")).is_none());
    }

    /// A constant search never matches a CALL of the same name, and a function search never
    /// matches a CONSTANT of the same name. This is what keeps the existing prelude
    /// injectors byte-identical in behavior after the kind split.
    #[test]
    fn the_two_kinds_do_not_cross_match() {
        let call = parse(r#"<?php opcache_reset();"#);
        assert!(first_reference(&call, Symbol::constant("opcache_reset")).is_none());

        let constant = parse(r#"<?php echo OPCACHE_RESET;"#);
        assert!(first_reference(&constant, Symbol::function("opcache_reset")).is_none());
    }

    /// A namespaced/leading-backslash spelling resolves to the same global constant.
    #[test]
    fn leading_backslash_constant_is_detected() {
        let program = parse(r#"<?php echo \PHP_VERSION_ID;"#);
        assert!(first_reference(&program, Symbol::constant("PHP_VERSION_ID")).is_some());
    }

    /// A `CallSite` symbol matches a real call, like `Function` does.
    #[test]
    fn call_site_matches_a_call() {
        let program = parse(r#"<?php var_dump(json_validate("{}"));"#);
        assert!(first_reference(&program, Symbol::call_site("json_validate")).is_some());
    }

    /// A `CallSite` symbol does NOT match a string mention, where `Function` does. This is
    /// the whole reason the kind exists: `function_exists('json_validate')` is a
    /// compatibility guard, not evidence that the program requires the function.
    #[test]
    fn call_site_ignores_string_mentions_where_function_matches() {
        let program = parse(r#"<?php if (function_exists("json_validate")) { echo "y"; }"#);
        assert!(first_reference(&program, Symbol::function("json_validate")).is_some());
        assert!(first_reference(&program, Symbol::call_site("json_validate")).is_none());
    }

    /// `CallSite` keeps `Function`'s case-insensitivity, as PHP function names are.
    #[test]
    fn call_site_is_case_insensitive() {
        let program = parse(r#"<?php JSON_VALIDATE("{}");"#);
        assert!(first_reference(&program, Symbol::call_site("json_validate")).is_some());
    }

    /// `CallSite` never matches a constant of the same name.
    #[test]
    fn call_site_does_not_match_a_constant() {
        let program = parse(r#"<?php echo JSON_VALIDATE;"#);
        assert!(first_reference(&program, Symbol::call_site("json_validate")).is_none());
    }

    /// Argument narrowing selects the named subject, which is how a feature-detection guard
    /// for one function is told apart from a guard for another.
    #[test]
    fn arg_prefix_narrowing_selects_the_named_subject() {
        let program = parse(r#"<?php if (function_exists("array_find")) { echo "y"; }"#);
        assert!(first_reference(
            &program,
            Symbol::function_with_arg_prefixes("function_exists", &["array_find"])
        )
        .is_some());
        assert!(first_reference(
            &program,
            Symbol::function_with_arg_prefixes("function_exists", &["json_validate"])
        )
        .is_none());
    }

    /// An argument the compiler cannot resolve to a literal matches unconditionally, which is
    /// the safe direction for a caller that must not miss a real use.
    #[test]
    fn arg_prefix_narrowing_matches_unresolvable_arguments() {
        let program = parse(r#"<?php if (function_exists($name)) { echo "y"; }"#);
        assert!(first_reference(
            &program,
            Symbol::function_with_arg_prefixes("function_exists", &["json_validate"])
        )
        .is_some());
    }

    /// An UNFILTERED function symbol ignores arguments entirely, whatever they are.
    ///
    /// This is the property every prelude injector depends on — they all search by bare name —
    /// and it is what makes argument narrowing an opt-in rather than a change of meaning for
    /// the existing callers. Pinning it here is what keeps a future [`ArgFilter`] variant from
    /// quietly acquiring a default that filters.
    #[test]
    fn an_unfiltered_symbol_ignores_arguments() {
        for source in [
            r#"<?php opcache_reset();"#,
            r#"<?php opcache_reset("anything");"#,
            r#"<?php opcache_reset($computed);"#,
        ] {
            let program = parse(source);
            assert!(
                first_reference(&program, Symbol::function("opcache_reset")).is_some(),
                "an unfiltered symbol missed `{source}`"
            );
        }
    }

    /// A needle longer than the literal, or landing inside a multi-byte character, is a MISS
    /// rather than a panic.
    ///
    /// `ini_get("précision")` is legal PHP. Slicing the literal at the needle's byte length
    /// would split `é` and abort the compiler, so the match goes through `str::get`. A crash
    /// here would be a compiler bug reachable from ordinary source, not a detection error.
    #[test]
    fn prefix_narrowing_survives_a_multibyte_literal() {
        let program = parse(r#"<?php ini_get("précision"); ini_get("x");"#);
        assert!(first_reference(
            &program,
            Symbol::function_with_arg_prefixes("ini_get", &["opcache."])
        )
        .is_none());
    }

    /// Substring narrowing looks anywhere in the literal and ignores case, so an `eval`
    /// fragment is matched on what its source says rather than on how it is spelled.
    #[test]
    fn substring_narrowing_matches_anywhere_and_ignores_case() {
        let matching = parse(r#"<?php eval('echo php_version_id;');"#);
        assert!(first_reference(
            &matching,
            Symbol::function_with_args("eval", ArgFilter::Substrings(&["PHP_VERSION"]))
        )
        .is_some());

        let unrelated = parse(r#"<?php eval('echo 1 + 1;');"#);
        assert!(first_reference(
            &unrelated,
            Symbol::function_with_args("eval", ArgFilter::Substrings(&["PHP_VERSION"]))
        )
        .is_none());
    }
}

#[cfg(test)]
mod oracle_apm_prelude_tests {
    use super::*;
    use crate::apm_prelude::*;

    /// Parses and name-resolves a fixture the way the pipeline does.
    fn resolved(source: &str) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse");
        elephc_core::hooks::resolve::get()(program).expect("test source must resolve")
    }

    /// The names of the functions a program calls, in order of appearance.
    fn calls(program: &Program) -> String {
        format!("{program:?}")
    }

    /// Where a request's exception is answered — the `--web` catch-all, Symfony's
    /// `HttpKernel::handleThrowable` — it is noted as the request's error, and the probe
    /// entry is declared.
    #[test]
    fn a_requests_exception_is_noted_where_it_is_answered() {
        let source = "<?php namespace Symfony\\Component\\HttpKernel { class HttpKernel { private function handleThrowable(\\Throwable $e, $request, int $type) { return 1; } } }
            namespace {
                function handle() { try { echo 1; } catch (\\Throwable $__elephc_exc) { elephc_web_handle_uncaught_exception(); } }
                function adapter() { try { echo 1; } catch (\\Throwable) { elephc_web_handle_uncaught_exception(); } }
            }";
        let program = inject(resolved(source), &[], true).expect("no error");
        let text = calls(&program);
        assert_eq!(text.matches("ExternFunctionDecl { name: \"elephc_probe_note_error\"").count(), 1, "declared: {text}");
        assert_eq!(text.matches("text: \"elephc_probe_note_error\"").count(), 3, "called thrice: {text}");
        assert_eq!(text.matches("variable: Some(\"__elephc_exc\")").count(), 2, "the adapter's catch is given a variable: {text}");
        let untouched = "<?php function f() { try { echo 1; } catch (\\Throwable $e) { echo 2; } }";
        assert!(!calls(&inject(resolved(untouched), &[], true).expect("no error")).contains("elephc_probe_note_error"));
    }

    /// Accepts function and `Class::method` transaction targets and rejects malformed ones.
    #[test]
    fn transaction_targets_are_validated() {
        for good in ["App\\Jobs\\Import::run", "\\App\\Foo::handle", "process_batch", "Ns\\process"] {
            assert!(check_transaction_target(good).is_ok(), "{good}");
        }
        for bad in ["", "::run", "App\\Foo::", "App\\Foo::Ns\\run", "1abc", "a b", "Foo::bar::baz"] {
            assert!(check_transaction_target(bad).is_err(), "{bad}");
        }
    }

    /// A build without transaction monitoring is left exactly as it was.
    #[test]
    fn nothing_changes_without_monitoring() {
        let source = "<?php namespace Symfony\\Component\\Messenger; class Worker { private function handleMessage($envelope, string $t): void { echo 1; } }";
        let program = resolved(source);
        let before = calls(&program);
        let after = inject(program, &[], false).expect("no error");
        assert_eq!(calls(&after), before);
    }

    /// Messenger's worker counts each message under its class, and the
    /// failure event marks it failed; the probe entries are declared.
    #[test]
    fn messenger_messages_are_transactions() {
        let source = "<?php namespace Symfony\\Component\\Messenger\\Event { class WorkerMessageFailedEvent { public function __construct($e) {} } }
            namespace Symfony\\Component\\Messenger { class Worker { private function handleMessage($envelope, string $t): void { echo 1; } } }";
        let after = calls(&inject(resolved(source), &[], true).expect("no error"));
        assert!(after.contains("elephc_probe_txn_begin"), "{after}");
        assert!(after.contains("getMessage"), "{after}");
        assert!(after.contains("elephc_probe_txn_fail_current"), "{after}");
        assert!(after.contains("ExternFunctionDecl"), "{after}");
    }

    /// A program without a boundary declares nothing.
    #[test]
    fn a_program_without_boundaries_declares_nothing() {
        let after = inject(resolved("<?php function f() { return 1; } echo f();"), &[], true).expect("no error");
        assert!(!calls(&after).contains("elephc_probe_txn"));
    }

    /// An enum's method is a named boundary like a class's (review).
    #[test]
    fn an_enum_method_is_a_named_boundary() {
        let source = "<?php namespace App; enum Job { case Import; public function run(): int { return 1; } }";
        let targets = vec!["App\\Job::run".to_string()];
        let after = calls(&inject(resolved(source), &targets, true).expect("no error"));
        assert!(after.contains("TXN App\\\\Job::run"), "{after}");
        assert_eq!(after.matches("parts: [\"elephc_probe_txn_begin\"]").count(), 1, "{after}");
    }

    /// A function or class declared inside a block — a polyfill's
    /// `if (!function_exists(...))` — is a named boundary too (review).
    #[test]
    fn a_conditional_declaration_is_a_named_boundary() {
        let source = "<?php if (!function_exists('job')) { function job(): int { return 1; } } try { if (true) { class Runner { public function run(): int { return 2; } } } } finally {}";
        let targets = vec!["job".to_string(), "Runner::run".to_string()];
        let after = calls(&inject(resolved(source), &targets, true).expect("no error"));
        assert!(after.contains("TXN job") && after.contains("TXN Runner::run"), "{after}");
        assert_eq!(after.matches("parts: [\"elephc_probe_txn_begin\"]").count(), 2, "{after}");
    }

    /// A trait's method is a named boundary under the trait's name: its body
    /// is what every class using it runs (review).
    #[test]
    fn a_trait_method_is_a_named_boundary() {
        let source = "<?php namespace App; trait Imports { public function importBatch(): int { return 1; } } class Job { use Imports; }";
        let targets = vec!["App\\Imports::importBatch".to_string()];
        let after = calls(&inject(resolved(source), &targets, true).expect("no error"));
        assert!(after.contains("TXN App\\\\Imports::importBatch"), "{after}");
        assert_eq!(after.matches("parts: [\"elephc_probe_txn_begin\"]").count(), 1, "{after}");
    }

    /// A boundary is wrapped once, however often it is named: Messenger's
    /// own, named again, and a target given twice (review).
    #[test]
    fn a_boundary_is_wrapped_once() {
        let source = "<?php namespace Symfony\\Component\\Messenger { class Worker { private function handleMessage($envelope, string $t): void { echo 1; } } }
            namespace { function job() {} }";
        let targets = vec![
            "Symfony\\Component\\Messenger\\Worker::handleMessage".to_string(),
            "job".to_string(),
            "job".to_string(),
        ];
        let after = calls(&inject(resolved(source), &targets, true).expect("no error"));
        // One call per boundary: the worker's and the job's.
        assert_eq!(after.matches("parts: [\"elephc_probe_txn_begin\"]").count(), 2, "{after}");
        assert!(!after.contains("TXN Symfony"), "Messenger's own name wins: {after}");
    }

    /// `--apm-transaction` wraps the named method and function, whatever
    /// the case they are written in.
    #[test]
    fn named_boundaries_are_wrapped() {
        let source = "<?php namespace App\\Jobs; class Import { public function run() { return 1; } } function process_batch() {}";
        let targets = vec!["app\\jobs\\IMPORT::Run".to_string(), "App\\Jobs\\process_batch".to_string()];
        let after = calls(&inject(resolved(source), &targets, true).expect("no error"));
        assert!(after.contains("TXN App\\\\Jobs\\\\Import::run"), "{after}");
        assert!(after.contains("TXN App\\\\Jobs\\\\process_batch"), "{after}");
    }

    /// A generator function or method named as a transaction is refused with
    /// why: a call only creates the generator, so the wrap would time the
    /// iteration, not the call (#2400).
    #[test]
    fn a_generator_target_is_refused() {
        let source = "<?php namespace App; function rows() { yield 1; } class Feed { public function items() { yield from [1, 2]; } public function count(): int { return 2; } }";
        for (target, name) in [("App\\rows", "App\\rows"), ("App\\Feed::items", "App\\Feed::items")] {
            let error = inject(resolved(source), &[target.to_string()], true).expect_err(target);
            assert!(error.message.contains(&format!("{name} is a generator")), "{}", error.message);
        }
        // A generator's sibling stays a boundary; a closure's yield is its own generator.
        let closure = "<?php function make() { return function () { yield 1; }; }";
        let after = calls(&inject(resolved(closure), &["make".to_string()], true).expect("make is no generator"));
        assert!(after.contains("TXN make"), "{after}");
        let after = calls(&inject(resolved(source), &["App\\Feed::count".to_string()], true).expect("no error"));
        assert!(after.contains("TXN App\\\\Feed::count"), "{after}");
    }

    /// The warnings for `targets` on `source`, by target: what `not_found`
    /// says of each, after a walk that must find and wrap none of them.
    fn not_found_warnings(source: &str, targets: &[&str]) -> Vec<String> {
        let targets: Vec<String> = targets.iter().map(|target| target.to_string()).collect();
        let mut program = resolved(source);
        let mut search = Search { targets: &targets, found: vec![false; targets.len()], refused: None, owners: Default::default() };
        assert!(!rewrite(&mut program, &mut search), "nothing is wrapped");
        assert_eq!(search.found, vec![false; targets.len()]);
        targets.iter().map(|target| search.not_found(target)).collect()
    }

    /// A target naming a method through a class that inherits it, from a
    /// parent or a trait, is reported with the class or trait that declares
    /// it, which is the name to give (#2398). A method nobody declares with a
    /// body keeps the plain warning.
    #[test]
    fn an_inherited_target_names_where_its_method_is_declared() {
        let source = "<?php namespace App;
            trait Retries { public function retry(): int { return 1; } }
            abstract class Base { use Retries; public function run(): int { return 1; } abstract public function name(): string; }
            class Child extends Base { public function name(): string { return 'c'; } }";
        let warnings =
            not_found_warnings(source, &["App\\Child::run", "App\\Child::retry", "App\\Child::missing", "App\\Base::name"]);
        assert!(warnings[0].contains("runs the body of App\\Base::run: name App\\Base::run"), "{}", warnings[0]);
        assert!(warnings[1].contains("name App\\Retries::retry"), "{}", warnings[1]);
        for plain in &warnings[2..] {
            assert!(plain.starts_with("no such method or function"), "{plain}");
        }
    }

    /// The body named is the one PHP runs: a parent's private method, its own
    /// or taken from a trait, is not inherited; `insteadof` picks the other
    /// trait, at the class or at its parent; an alias names the trait's
    /// method by its declared name; a private trait method used by the class
    /// itself is still its own; a visibility-only `as` narrows or widens what a
    /// subclass inherits, the last one written winning (review of #2534).
    #[test]
    fn an_inherited_target_follows_visibility_and_trait_adaptations() {
        let source = "<?php
            trait Hidden { private function hidden(): int { return 1; } }
            trait A { public function run(): int { return 1; } }
            trait B { public function run(): int { return 2; } }
            class PrivateBase { use Hidden; private function secret(): int { return 1; } }
            class PrivateChild extends PrivateBase {}
            class Chooser { use A, B { B::run insteadof A; } }
            class ChosenBase { use A, B { B::run insteadof A; } }
            class ChosenChild extends ChosenBase {}
            class Aliased { use A { run as again; } }
            class UsesHidden { use Hidden; }
            class NarrowBase { use A { run as private; } }
            class NarrowChild extends NarrowBase {}
            class WideBase { use Hidden { hidden as protected; } }
            class WideChild extends WideBase {}
            class LastWideBase { use A { run as private; run as protected; } }
            class LastWideChild extends LastWideBase {}
            class LastNarrowBase { use A { run as protected; run as private; } }
            class LastNarrowChild extends LastNarrowBase {}";
        let warnings = not_found_warnings(
            source,
            &[
                "PrivateChild::secret",
                "PrivateChild::hidden",
                "Chooser::run",
                "ChosenChild::run",
                "Aliased::again",
                "UsesHidden::hidden",
                "NarrowChild::run",
                "WideChild::hidden",
                "LastWideChild::run",
                "LastNarrowChild::run",
            ],
        );
        assert!(warnings[0].starts_with("no such method"), "a private parent method: {}", warnings[0]);
        assert!(warnings[1].starts_with("no such method"), "a parent's private trait method: {}", warnings[1]);
        assert!(warnings[2].contains("name B::run"), "insteadof: {}", warnings[2]);
        assert!(warnings[3].contains("name B::run"), "insteadof on the parent: {}", warnings[3]);
        assert!(warnings[4].contains("runs the body of A::run: name A::run"), "an alias: {}", warnings[4]);
        assert!(warnings[5].contains("name Hidden::hidden"), "a private trait method of the class: {}", warnings[5]);
        assert!(warnings[6].starts_with("no such method"), "`as private` on the parent: {}", warnings[6]);
        assert!(warnings[7].contains("name Hidden::hidden"), "`as protected` on the parent: {}", warnings[7]);
        assert!(warnings[8].contains("name A::run"), "the last visibility wins, protected: {}", warnings[8]);
        assert!(warnings[9].starts_with("no such method"), "the last visibility wins, private: {}", warnings[9]);
    }

    /// The wrap's locals are compiler-generated, so `get_defined_vars()`,
    /// `compact()` and eval cannot see them (#2397).
    #[test]
    fn wrap_locals_are_hidden_from_php() {
        let body = wrap(Vec::new(), e_str("TXN job"));
        let StmtKind::Assign { name, .. } = &body[0].kind else {
            panic!("the wrap opens with the token assignment: {body:?}");
        };
        assert!(elephc_chopper::syntax::names::is_generated_local_name(name), "{name}");
        let StmtKind::Try { catches, .. } = &body[1].kind else {
            panic!("the wrap's second statement is its try: {body:?}");
        };
        let error = catches[0].variable.as_deref().expect("the catch binds the error");
        assert!(elephc_chopper::syntax::names::is_generated_local_name(error), "{error}");
    }
}


#[cfg(test)]
mod oracle_dom_html_prelude_tests {
    use super::*;
    use crate::dom_html_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;

    /// Every public DOM class has one shared prelude contract and no catalog-only extras.
    #[test]
    fn shared_class_contracts_match_dom_declarations() {
        use std::collections::BTreeSet;
        use elephc_builtin_contract::{ClassRoute, PhpModule};

        let declared: BTreeSet<String> = declarations().iter()
            .filter_map(|stmt| {
                if let StmtKind::ClassDecl { name, .. } = &stmt.kind {
                    let contract = elephc_builtin_contract::lookup_class(name)
                        .unwrap_or_else(|| panic!("uncontracted DOM declaration: {name}"));
                    assert_eq!(contract.aot, ClassRoute::Prelude, "{name}");
                    (!contract.internal).then(|| name.to_ascii_lowercase())
                } else {
                    None
                }
            }).collect();
        let catalogued: BTreeSet<String> = elephc_builtin_contract::classes().iter()
            .filter(|class| class.module == PhpModule::Dom)
            .map(|class| {
                assert_eq!(class.aot, ClassRoute::Prelude, "{}", class.name);
                assert!(!class.internal && !class.extension, "{}", class.name);
                class.name.to_ascii_lowercase()
            }).collect();
        assert_eq!(declared, catalogued);
    }

    /// The late pass injects resolved declarations once and retains user-owned DOM classes.
    #[test]
    fn late_injection_is_idempotent_and_preserves_user_classes() {
        let parse_resolved = |source| {
            elephc_core::hooks::resolve::get()(elephc_chopper::syntax::parser::parse_test_source(source).unwrap()).unwrap()
        };
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let program = parse_resolved("<?php namespace App; use DOMDocument as Doc; new Doc();");
        let program = inject_after_autoload(program, &mut inventory).unwrap();
        assert!(inventory.groups.contains_key("dom-html"));
        assert!(inventory.groups.contains_key("core"));
        assert_eq!(program.iter().filter(|stmt| matches!(&stmt.kind, StmtKind::ClassDecl { name, .. } if name == "WeakReference")).count(), 1);
        let len = program.len();
        assert_eq!(inject_after_autoload(program, &mut inventory).unwrap().len(), len);

        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let program = parse_resolved("<?php class DOMDocument {} new DOMDocument();");
        assert_eq!(inject_after_autoload(program, &mut inventory).unwrap().len(), 2);
        assert!(inventory.groups.is_empty());
    }

    /// Exception-only programs retain one throwable declaration without HTML helpers or weak caches.
    #[test]
    fn exception_only_injection_omits_walker_declarations() {
        for source in [
            "<?php $failure = new DOMException('failure', 5); $code = $argc > 0 ? 'echo $failure->getCode();' : ''; eval($code);",
            "<?php namespace App; use DOMException as Failure; throw new Failure('failure', 5);",
            "<?php try {} catch (\\DOMException $failure) {}",
        ] {
            let program = elephc_chopper::syntax::parser::parse_test_source(source).unwrap();
            let original_len = program.len();
            let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
            let program = inject_if_used(program, false, &mut inventory);
            assert_eq!(program.len(), original_len + 1, "{source}");
            assert!(matches!(&program[0].kind, StmtKind::ClassDecl { name, .. } if name == "DOMException"));
            let group = &inventory.groups["dom-html"];
            assert_eq!(group.classes.len(), 1, "{source}");
            assert!(group.classes.contains("domexception"), "{source}");
            assert!(group.functions.is_empty(), "{source}");
            assert!(!inventory.groups.contains_key("core"), "{source}");
            assert_eq!(inject_if_used(program, false, &mut inventory).len(), original_len + 1);
        }
    }

    /// Autoload can add the walker after an earlier exception-only injection without duplicating it.
    #[test]
    fn late_walker_injection_upgrades_exception_declarations() {
        let parse = |source| elephc_chopper::syntax::parser::parse_test_source(source).unwrap();
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let program = inject_if_used(parse("<?php new DOMException('failure');"), false, &mut inventory);
        let mut program = elephc_core::hooks::resolve::get()(program).unwrap();
        program.extend(elephc_core::hooks::resolve::get()(parse(
            "<?php namespace Loaded; use DOMDocument as Doc; new Doc();"
        )).unwrap());
        let program = inject_after_autoload(program, &mut inventory).unwrap();
        for expected in ["DOMException", "DOMDocument", "WeakReference"] {
            assert_eq!(program.iter().filter(|stmt| matches!(
                &stmt.kind, StmtKind::ClassDecl { name, .. } if name == expected
            )).count(), 1, "{expected}");
        }
        assert!(inventory.groups["dom-html"].classes.contains("domdocument"));
        assert!(inventory.groups.contains_key("core"));
        let len = program.len();
        assert_eq!(inject_after_autoload(program, &mut inventory).unwrap().len(), len);
    }

    /// Forced injection retains the complete walker even when only its exception was requested first.
    #[test]
    fn forced_walker_injection_upgrades_exception_declarations() {
        let program = elephc_chopper::syntax::parser::parse_test_source("<?php new DOMException('failure');").unwrap();
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let program = inject_if_used(program, false, &mut inventory);
        let program = inject_if_used(program, true, &mut inventory);
        assert!(inventory.groups["dom-html"].classes.contains("domdocument"));
        assert_eq!(program.iter().filter(|stmt| matches!(
            &stmt.kind, StmtKind::ClassDecl { name, .. } if name == "DOMException"
        )).count(), 1);
        assert!(inventory.groups.contains_key("core"));
    }

    /// DOM injection supplies its weak-cache dependency even without a user WeakReference mention.
    #[test]
    fn dom_injection_declares_weak_cache_dependency_once() {
        let program = elephc_chopper::syntax::parser::parse_test_source("<?php new DOMDocument();").unwrap();
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let program = inject_if_used(program, false, &mut inventory);
        assert!(inventory.groups.contains_key("core"));
        assert_eq!(program.iter().filter(|stmt| matches!(&stmt.kind, StmtKind::ClassDecl { name, .. } if name == "WeakReference")).count(), 1);
    }

    /// Every top-level declaration carries a distinct synthetic span.
    ///
    /// `class_is_user_declared` treats a non-dummy declaration span as user-declared, which is
    /// what keeps PHP's weak scalar coercion on the constructor (`new DOMDocument(1, …)`); a
    /// dummy span would make the string parameters reject the integers. Distinct synthetic
    /// spans also keep span-keyed checker maps from conflating built nodes.
    #[test]
    fn dom_prelude_declarations_carry_distinct_synthetic_spans() {
        let prelude = declarations();
        let mut seen = std::collections::HashSet::new();
        for statement in &prelude {
            assert!(
                statement.span.line >= elephc_chopper::syntax::span::SYNTHETIC_LINE_BASE,
                "declaration {:?} does not carry a synthetic span",
                statement.kind
            );
            assert!(seen.insert(statement.span), "duplicate declaration span");
        }
    }

    /// The prelude must declare the Termwind node types and its private traversal helper.
    #[test]
    fn declares_termwind_dom_classes() {
        let declared: Vec<String> = declarations()
            .iter()
            .filter_map(|stmt| match &stmt.kind {
                StmtKind::ClassDecl { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            declared,
            vec![
                "DOMException",
                "DOMNode",
                "__ElephcDOMNodeListIterator",
                "DOMNodeList",
                "DOMDocument",
                "DOMElement",
                "DOMCharacterData",
                "DOMText",
                "DOMComment",
                "DOMProcessingInstruction",
                "Dom\\XMLDocument",
            ]
        );
    }

    /// `loadHTML` keeps the two-parameter PHP signature Termwind calls.
    #[test]
    fn load_html_takes_source_and_options() {
        let load = declarations()
            .into_iter()
            .find(|stmt| matches!(&stmt.kind, StmtKind::ClassDecl { name, .. } if name == "DOMDocument"))
            .expect("DOMDocument must be declared");
        let StmtKind::ClassDecl { methods, .. } = &load.kind else {
            unreachable!("filtered above");
        };
        let method = methods
            .iter()
            .find(|method| method.name == "loadHTML")
            .expect("loadHTML must be declared");
        assert_eq!(method.params.len(), 2);
        assert_eq!(method.params[0].0, "source");
        assert_eq!(method.params[1].0, "options");
    }
}

#[cfg(test)]
mod oracle_random_prelude_tests {
    use super::*;
    use crate::random_prelude::*;

    /// `--with-random` forces the declaration set even for a program that never mentions it.
    #[test]
    fn forcing_random_injects_the_surface() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let injected = inject_if_used(Vec::new(), true, &mut inventory);
        assert!(!injected.is_empty());
        assert!(inventory.groups.contains_key(PRELUDE_GROUP));
    }

    /// An unrelated program carries no random declarations and no bridge externs.
    #[test]
    fn unused_random_surface_is_not_injected() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let injected = inject_if_used(Vec::new(), false, &mut inventory);
        assert!(injected.is_empty());
        assert!(!inventory.groups.contains_key(PRELUDE_GROUP));
    }

    /// Detection covers every entry point that needs the injected surface.
    #[test]
    fn detection_covers_the_random_surface() {
        for (source, expected) in [
            ("<?php mt_srand(1);", true),
            ("<?php $f = 'random_bytes'; echo $f(1);", true),
            (
                "<?php $r = new \\Random\\Randomizer(new \\Random\\Engine\\Secure());",
                true,
            ),
            ("<?php echo MT_RAND_PHP;", true),
            ("<?php $a = [1, 2]; echo array_rand($a);", true),
            ("<?php echo strlen('x');", false),
        ] {
            let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("tokenize the fixture");
            let program = elephc_chopper::syntax::parser::parse(&tokens).expect("parse the fixture");
            assert_eq!(program_uses_random(&program), expected, "{source}");
        }
    }
}

#[cfg(test)]
mod oracle_var_export_prel_tests {
    //! Purpose:
    //! Unit tests for the `var_export`-usage AST walk: a procedural call, a string
    //! reference (function_exists/callable), and a nested reference are detected, an
    //! unrelated program is not, and a user-declared `var_export` is recognized.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   detection runs inside `inject_if_used`.

    use super::*;
    use crate::var_export_prelude::*;

    /// Parses source the way `inject_if_used` sees it: tokenize then parse.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// A procedural `var_export(...)` call is detected.
    #[test]
    fn detects_procedural_call() {
        assert!(program_references_var_export(&parse(
            r#"<?php var_export([1, 2]);"#
        )));
    }

    /// A `"var_export"` string (function_exists/callable form) is detected.
    #[test]
    fn detects_string_reference() {
        assert!(program_references_var_export(&parse(
            r#"<?php if (function_exists("var_export")) { echo "y"; }"#
        )));
    }

    /// A nested reference inside a function body is detected.
    #[test]
    fn detects_nested_reference() {
        assert!(program_references_var_export(&parse(
            r#"<?php function f($x) { return var_export($x, true); }"#
        )));
    }

    /// Case-insensitive matching, as PHP function names are.
    #[test]
    fn detects_case_insensitive() {
        assert!(program_references_var_export(&parse(
            r#"<?php VAR_EXPORT($x);"#
        )));
    }

    /// A program with no `var_export` use is not detected.
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_references_var_export(&parse(
            r#"<?php $a = [1, 2]; echo count($a);"#
        )));
    }

    /// A user-declared `var_export` function is recognized so the prelude is skipped.
    #[test]
    fn detects_user_declaration() {
        assert!(program_declares_var_export(&parse(
            r#"<?php function var_export($v, $r = false) { return ""; }"#
        )));
    }

    /// A program that only calls `var_export` does not count as declaring it.
    #[test]
    fn call_is_not_a_declaration() {
        assert!(!program_declares_var_export(&parse(r#"<?php var_export($x);"#)));
    }
}

#[cfg(test)]
mod oracle_pdo_prel_tests {
    //! Purpose:
    //! Unit tests for the PDO-usage AST walk: every class-name position is detected
    //! across PHP and `\`-qualified/case spellings, and non-class mentions (string
    //! literals, identifiers) are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_pdo` runs inside `inject_if_used`.

    use super::*;
    use crate::pdo_prelude::*;

    /// Parses source the same way `inject_if_used` sees it: tokenize then parse,
    /// before any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// `new PDO(...)` at statement level is detected.
    #[test]
    fn detects_new_object() {
        assert!(program_uses_pdo(&parse(
            r#"<?php $db = new PDO("sqlite::memory:");"#
        )));
    }

    /// A class constant access (`PDO::ERRMODE_EXCEPTION`) is detected.
    #[test]
    fn detects_class_constant() {
        assert!(program_uses_pdo(&parse(
            "<?php $mode = PDO::ERRMODE_EXCEPTION;"
        )));
    }

    /// A `catch (PDOException $e)` clause type is detected.
    #[test]
    fn detects_catch_type() {
        assert!(program_uses_pdo(&parse(
            "<?php try { something(); } catch (PDOException $e) { echo 1; }"
        )));
    }

    /// A parameter type hint (`function f(PDO $db)`) is detected.
    #[test]
    fn detects_parameter_type() {
        assert!(program_uses_pdo(&parse(
            "<?php function f(PDO $db) { return $db; }"
        )));
    }

    /// A union return type (`PDOStatement|bool`) is detected.
    #[test]
    fn detects_union_return_type() {
        assert!(program_uses_pdo(&parse(
            "<?php function f(): PDOStatement|bool { return false; }"
        )));
    }

    /// A typed property (`private PDO $db;`) is detected.
    #[test]
    fn detects_property_type() {
        assert!(program_uses_pdo(&parse(
            "<?php class C { private PDO $db; }"
        )));
    }

    /// A class extending PDO is detected through the `extends` clause.
    #[test]
    fn detects_extends() {
        assert!(program_uses_pdo(&parse("<?php class MyPdo extends PDO {}")));
    }

    /// An `instanceof PDO` check is detected.
    #[test]
    fn detects_instanceof() {
        assert!(program_uses_pdo(&parse(
            "<?php if ($x instanceof PDO) { echo 1; }"
        )));
    }

    /// A reference nested inside a call argument and a function body is detected.
    #[test]
    fn detects_nested_reference() {
        assert!(program_uses_pdo(&parse(
            r#"<?php function run() { return helper(new PDO("sqlite::memory:")); }"#
        )));
    }

    /// A fully-qualified `\PDO` reference is detected (last segment matches).
    #[test]
    fn detects_fully_qualified() {
        assert!(program_uses_pdo(&parse(
            r#"<?php $db = new \PDO("sqlite::memory:");"#
        )));
    }

    /// A `Pdo\Sqlite` driver-subclass reference (no base `PDO` mention) is
    /// detected, so the prelude carrying the subclass is injected.
    #[test]
    fn detects_driver_subclass_qualified() {
        assert!(program_uses_pdo(&parse(
            r#"<?php $db = new Pdo\Sqlite("sqlite::memory:");"#
        )));
    }

    /// A fully-qualified `\Pdo\Mysql` driver-subclass reference is detected.
    #[test]
    fn detects_driver_subclass_fully_qualified() {
        assert!(program_uses_pdo(&parse(
            r#"<?php $db = new \Pdo\Mysql("mysql:host=localhost");"#
        )));
    }

    /// Driver-subclass matching is case-insensitive on both segments.
    #[test]
    fn detects_driver_subclass_case_insensitive() {
        assert!(program_uses_pdo(&parse(
            r#"<?php $db = new \pdo\PGSQL("pgsql:host=localhost");"#
        )));
    }

    /// The optional PHP 8.4 DBLIB subclass also triggers PDO prelude injection.
    #[test]
    fn detects_dblib_driver_subclass() {
        assert!(program_uses_pdo(&parse(
            r#"<?php $db = new Pdo\Dblib("dblib:host=localhost");"#
        )));
    }

    /// The optional PHP 8.4 Firebird subclass triggers PDO prelude injection.
    #[test]
    fn detects_firebird_driver_subclass() {
        assert!(program_uses_pdo(&parse(
            r#"<?php $db = new Pdo\Firebird("firebird:dbname=test.fdb");"#
        )));
    }

    /// The optional PHP 8.4 ODBC subclass triggers PDO prelude injection.
    #[test]
    fn detects_odbc_driver_subclass() {
        assert!(program_uses_pdo(&parse(
            r#"<?php $db = new Pdo\Odbc("odbc:example");"#
        )));
    }

    /// A `use Pdo\Pgsql;` import is detected through the import name, mirroring the
    /// aliased-base-class case.
    #[test]
    fn detects_driver_subclass_use_import() {
        assert!(program_uses_pdo(&parse(
            r#"<?php use Pdo\Pgsql; $db = new Pgsql("pgsql:host=localhost");"#
        )));
    }

    /// An unrelated two-segment name whose namespace is not `Pdo` is not detected,
    /// even though its short name equals a driver.
    #[test]
    fn ignores_unrelated_namespace_with_driver_short_name() {
        assert!(!program_uses_pdo(&parse(
            r#"<?php $x = new App\Sqlite();"#
        )));
    }

    /// A deeper `Vendor\Pdo\Sqlite` name is a different class and is not detected:
    /// only the exact two-segment `Pdo\<driver>` form matches.
    #[test]
    fn ignores_deeper_pdo_path() {
        assert!(!program_uses_pdo(&parse(
            r#"<?php $x = new Vendor\Pdo\Sqlite();"#
        )));
    }

    /// Class-name matching is case-insensitive, as PHP class names are.
    #[test]
    fn detects_case_insensitive() {
        assert!(program_uses_pdo(&parse(
            r#"<?php $db = new pdo("sqlite::memory:");"#
        )));
    }

    /// A bare global `pdo_drivers()` call is sufficient to request the PDO
    /// prelude even when no PDO class name occurs in the program.
    #[test]
    fn detects_global_pdo_drivers_function() {
        assert!(program_uses_pdo(&parse("<?php echo count(pdo_drivers());")));
    }

    /// Global PHP function matching is case-insensitive.
    #[test]
    fn detects_global_pdo_drivers_function_case_insensitive() {
        assert!(program_uses_pdo(&parse("<?php $drivers = PDO_DRIVERS();")));
    }

    /// A namespaced function whose short name happens to be `pdo_drivers` is not
    /// PHP's global PDO helper and does not force bridge injection.
    #[test]
    fn ignores_namespaced_pdo_drivers_function() {
        assert!(!program_uses_pdo(&parse(
            "<?php $drivers = Vendor\\pdo_drivers();"
        )));
    }

    /// An aliased import (`use PDO as Db;`) is detected through the import name:
    /// the later `new Db()` carries only the alias, so without inspecting the
    /// import the program would be a false negative (no prelude injected).
    #[test]
    fn detects_aliased_use_import() {
        assert!(program_uses_pdo(&parse(
            r#"<?php use PDO as Db; $db = new Db("sqlite::memory:");"#
        )));
    }

    /// Mentions of "PDO" only inside string literals, variable names, and a
    /// function declaration name do not trigger detection — the key precision win
    /// over the previous `Debug`-string scan.
    #[test]
    fn ignores_non_class_mentions() {
        assert!(!program_uses_pdo(&parse(
            r#"<?php $pdoNote = "connect with PDO"; echo $pdoNote; function pdoHelper() { return 42; }"#
        )));
    }

    /// A program with no PDO mention at all is not detected.
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_pdo(&parse(
            "<?php $sum = 0; for ($i = 0; $i < 10; $i++) { $sum += $i; } echo $sum;"
        )));
    }
}

#[cfg(test)]
mod oracle_tidy_prel_tests {
    //! Purpose:
    //! Unit tests for the tidy AST walk: `tidy_*` / `ob_tidyhandler` calls and
    //! `tidy` / `tidyNode` class-name positions are detected across qualified and
    //! mixed-case spellings, while unrelated helper names and constants are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_tidy` runs inside `inject_if_used`.

    use super::*;
    use crate::tidy_prelude::*;

    /// Parses source the same way `inject_if_used` sees it: tokenize then parse, before
    /// any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// The catalog names the 24 functions plus `ob_tidyhandler`.
    #[test]
    fn the_function_set_is_the_catalog() {
        assert_eq!(tidy_functions().len(), 25);
        assert!(tidy_functions().contains(&"tidy_parse_string"));
        assert!(tidy_functions().contains(&"tidy_get_output"));
        assert!(tidy_functions().contains(&"ob_tidyhandler"));
        assert_eq!(tidy_classes(), &["tidy", "tidyNode"]);
    }

    /// Every enumerated function is detected on its own.
    #[test]
    fn detects_every_enumerated_tidy_function() {
        for name in tidy_functions() {
            let source = format!("<?php function f($a, $b, $c) {{ return {name}($a, $b, $c); }}");
            assert!(
                program_uses_tidy(&parse(&source)),
                "{name} must trigger tidy prelude injection"
            );
        }
    }

    /// Both classes are detected in a parameter type hint.
    #[test]
    fn detects_every_class_type_hint() {
        for class in tidy_classes() {
            let source = format!("<?php function f({class} $c): bool {{ return true; }}");
            assert!(
                program_uses_tidy(&parse(&source)),
                "{class} must trigger tidy prelude injection"
            );
        }
    }

    /// `new tidy()`, static receivers and `instanceof` are class-name positions.
    #[test]
    fn detects_class_name_positions() {
        assert!(program_uses_tidy(&parse("<?php $t = new tidy();")));
        assert!(program_uses_tidy(&parse("<?php $t = new tidyNode(1);")));
        assert!(program_uses_tidy(&parse("<?php $t = tidy::repairString('<p>x</p>');")));
        assert!(program_uses_tidy(&parse("<?php if ($x instanceof tidyNode) { echo 1; }")));
        assert!(program_uses_tidy(&parse("<?php class W extends tidy {}")));
    }

    /// Fully-qualified global functions/classes remain case-insensitive.
    #[test]
    fn detects_fully_qualified_and_case_insensitive() {
        assert!(program_uses_tidy(&parse(r#"<?php $p = \TIDY_PARSE_STRING('<p>x</p>');"#)));
        assert!(program_uses_tidy(&parse(r#"<?php function f(\tidynode $w): bool { return true; }"#)));
    }

    /// An aliased import is detected through the import name.
    #[test]
    fn detects_aliased_use_import() {
        assert!(program_uses_tidy(&parse("<?php use tidyNode as N; function f(N $n): bool { return true; }")));
        assert!(program_uses_tidy(&parse("<?php use function tidy_parse_string as p; $r = p($x);")));
    }

    /// An enum method body is a call position like a class method's.
    #[test]
    fn detects_enum_methods() {
        assert!(program_uses_tidy(&parse(
            "<?php enum Fmt { case Tidy; public function parse(string $d): bool { $t = tidy_parse_string($d); return tidy_get_status($t) === 0; } }"
        )));
        assert!(program_uses_tidy(&parse(
            "<?php enum Fmt { case Tidy; public static function make(): tidyNode { return tidyNode::__elephc_wrap(1); } }"
        )));
    }

    /// A typed variadic parameter is a class-name position.
    #[test]
    fn detects_variadic_parameter_types() {
        assert!(program_uses_tidy(&parse("<?php function f(tidyNode ...$nodes): int { return count($nodes); }")));
        assert!(program_uses_tidy(&parse("<?php class C { public function m(tidy ...$docs): int { return count($docs); } }")));
        assert!(!program_uses_tidy(&parse("<?php function f(int ...$xs): int { return count($xs); }")));
    }

    /// An unqualified call inside a namespace falls back to the global function.
    #[test]
    fn detects_namespaced_function_fallback() {
        assert!(program_uses_tidy(&parse("<?php namespace App; $t = tidy_parse_string('<p>x</p>');")));
    }

    /// The `ob_tidyhandler` callback name is detected either as a call or a string, and a
    /// tidy function name used as a runtime callable is detected without treating ordinary
    /// data such as the word `tidy` as a class reference.
    #[test]
    fn detects_callable_strings_but_not_bare_class_words() {
        assert!(program_uses_tidy(&parse("<?php ob_start('ob_tidyhandler');")));
        assert!(program_uses_tidy(&parse(r#"<?php ob_start("OB_TIDYHANDLER");"#)));
        assert!(program_uses_tidy(&parse("<?php $f = 'tidy_parse_string'; $f('<p>x</p>');")));
        assert!(!program_uses_tidy(&parse("<?php echo 'tidy';")));
        assert!(!program_uses_tidy(&parse("<?php echo 'tidyNode';")));
        assert!(program_uses_tidy(&parse("<?php $class = tidyNode::class; new $class;")));
    }

    /// A literal `eval()` source mentioning the surface pulls in the prelude too: the
    /// compiler does not parse runtime source, but it can see the names it will look up later.
    #[test]
    fn detects_literal_eval_fragments() {
        assert!(program_uses_tidy(&parse(
            r#"<?php eval('$t = tidy_parse_string("<p>x</p>");');"#
        )));
        assert!(program_uses_tidy(&parse(
            r#"<?php eval('ob_start("ob_tidyhandler");');"#
        )));
        assert!(program_uses_tidy(&parse(
            r#"<?php eval('$t = new tidy();');"#
        )));
        assert!(program_uses_tidy(&parse(
            r#"<?php eval('$t = NEW tidy();');"#
        )));
        assert!(program_uses_tidy(&parse(
            r#"<?php eval('$t = NeW TIDY();');"#
        )));
        assert!(program_uses_tidy(&parse(
            r#"<?php eval('$t = new /* comment */ tidy();');"#
        )));
        assert!(program_uses_tidy(&parse(
            "<?php eval('$t = new // comment\ntidy();');"
        )));
        assert!(program_uses_tidy(&parse(
            r#"<?php eval('$t = tidy /* comment */ ::repairString("<p>x</p>");');"#
        )));
        assert!(!program_uses_tidy(&parse(
            r#"<?php eval('$value = tidy_helper(1);');"#
        )));
        assert!(!program_uses_tidy(&parse(
            r#"<?php eval('$tidy = 1;');"#
        )));
        assert!(!program_uses_tidy(&parse(
            r#"<?php eval('$box->tidy();');"#
        )));
        assert!(!program_uses_tidy(&parse(
            r#"<?php eval('$mode = "tidy";');"#
        )));
    }

    /// Fully-qualified user symbols that merely end in tidy names stay in their namespace.
    #[test]
    fn ignores_fully_qualified_user_symbols() {
        assert!(!program_uses_tidy(&parse(r#"<?php $value = \Some\tidy_parse_string($handle);"#)));
        assert!(!program_uses_tidy(&parse(r#"<?php function f(\Acme\tidyNode $w): bool { return true; }"#)));
    }

    /// A user helper with a `tidy_` prefix and a `TIDY_*` constant alone do not inject.
    #[test]
    fn ignores_unrelated_programs() {
        assert!(!program_uses_tidy(&parse("<?php function tidy_helper($x) { return $x; } echo tidy_helper(1);")));
        assert!(!program_uses_tidy(&parse("<?php echo TIDY_NODETYPE_ROOT;")));
    }
}

#[cfg(test)]
mod oracle_testing_prel_tests {
    //! Purpose:
    //! Unit tests for test discovery: the ancestry walk, the method rules, the filter, the
    //! diagnostics for empty runs, and the rendered driver.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Fixtures are resolved the way the pipeline resolves them: the prelude is injected
    //!   and names are canonicalized before `discover` runs, so `extends` is a resolved name.

    use super::*;
    use crate::testing_prelude::*;

    /// Parses, injects the prelude and name-resolves `source`, as the pipeline would have
    /// by the time discovery runs.
    fn resolved(source: &str) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse");
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let program = crate::testing_prelude::inject_if_used(program, true, &mut inventory);
        elephc_core::hooks::resolve::get()(program).expect("fixture must resolve")
    }

    /// Options with isolation on, no filter, no report.
    fn options() -> DriverOptions {
        DriverOptions { filter: None, isolate: true, timeout: 60, junit: None }
    }

    /// Lists discovered tests as `Class::method` strings.
    fn names(source: &str, filter: Option<&str>) -> Vec<String> {
        discover(&resolved(source), filter)
            .expect("discovery must succeed")
            .into_iter()
            .map(|test| format!("{}::{}", test.class, test.method))
            .collect()
    }

    /// Direct and aliased subclasses are found, with their `test*` and `#[Test]` methods
    /// in declaration order; private, static and helper methods are skipped.
    #[test]
    fn finds_test_methods_on_both_roots() {
        let found = names(
            r#"<?php
namespace App\Tests;
use Elephc\Testing\TestCase;
final class AlphaTest extends TestCase {
    public function testOne(): void {}
    private function testHidden(): void {}
    public static function testStatic(): void {}
    public function helper(): void {}
    #[Test]
    public function runsWithAttribute(): void {}
    #[\PHPUnit\Framework\Attributes\Test]
    public function runsWithQualifiedAttribute(): void {}
}
final class BetaTest extends \PHPUnit\Framework\TestCase {
    public function testTwo(): void {}
}
"#,
            None,
        );
        assert_eq!(
            found,
            vec![
                "App\\Tests\\AlphaTest::testOne",
                "App\\Tests\\AlphaTest::runsWithAttribute",
                "App\\Tests\\AlphaTest::runsWithQualifiedAttribute",
                "App\\Tests\\BetaTest::testTwo",
            ]
        );
    }

    /// An intermediate abstract base is walked through but never run itself, its test
    /// methods run on the concrete class after that class's own (an override once), and a
    /// class unrelated to the runtime is ignored even when its methods are named `test*`.
    #[test]
    fn walks_intermediate_bases_and_ignores_unrelated_classes() {
        let found = names(
            r#"<?php
namespace App\Tests;
abstract class IntegrationTestCase extends \PHPUnit\Framework\TestCase {
    public function testShared(): void {}
    public function testOverridden(): void {}
}
final class DbTest extends IntegrationTestCase {
    public function testQuery(): void {}
    public function testOverridden(): void {}
}
final class NotATest {
    public function testNothing(): void {}
}
"#,
            None,
        );
        assert_eq!(
            found,
            vec![
                "App\\Tests\\DbTest::testQuery",
                "App\\Tests\\DbTest::testOverridden",
                "App\\Tests\\DbTest::testShared",
            ]
        );
    }

    /// `--filter` keeps the `Class::method` pairs containing the pattern.
    #[test]
    fn filter_is_a_substring_over_class_and_method() {
        let source = r#"<?php
use Elephc\Testing\TestCase;
final class AlphaTest extends TestCase { public function testOne(): void {} public function testTwo(): void {} }
final class BetaTest extends TestCase { public function testOne(): void {} }
"#;
        assert_eq!(
            names(source, Some("testOne")),
            vec!["AlphaTest::testOne", "BetaTest::testOne"]
        );
        assert_eq!(names(source, Some("Beta")), vec!["BetaTest::testOne"]);
        assert_eq!(names(source, Some("AlphaTest::testTwo")), vec!["AlphaTest::testTwo"]);
    }

    /// Empty runs are diagnosed with a message that names the rule that was not met.
    #[test]
    fn empty_runs_are_diagnosed() {
        let no_classes = discover(&resolved("<?php class Plain {}"), None).unwrap_err();
        assert!(no_classes.message.contains("no test classes found"), "{}", no_classes.message);
        let no_methods = discover(
            &resolved("<?php final class T extends \\Elephc\\Testing\\TestCase { public function helper(): void {} }"),
            None,
        )
        .unwrap_err();
        assert!(no_methods.message.contains("no tests found"), "{}", no_methods.message);
        let no_match = discover(
            &resolved("<?php final class T extends \\Elephc\\Testing\\TestCase { public function testIt(): void {} }"),
            Some("nope"),
        )
        .unwrap_err();
        assert!(no_match.message.contains("no tests match --filter 'nope'"), "{}", no_match.message);
    }

    /// The driver bakes the options into the runner, instantiates a fresh object per test,
    /// expands a provider test into one `foreach` per provider over `Runner::rows()` with the
    /// elements passed by index, and exits with the runner's verdict.
    #[test]
    fn driver_source_has_the_documented_shape() {
        let tests = vec![
            DiscoveredTest { class: "App\\Tests\\AlphaTest".into(), method: "testOne".into(), parameter_count: 0, providers: vec![] },
            DiscoveredTest { class: "App\\Tests\\AlphaTest".into(), method: "testTwo".into(), parameter_count: 0, providers: vec![] },
            DiscoveredTest { class: "BetaTest".into(), method: "testAdds".into(), parameter_count: 2, providers: vec!["sums".into(), "more".into()] },
        ];
        let options = DriverOptions {
            filter: Some("it's".into()),
            isolate: false,
            timeout: 5,
            junit: Some("out/report.xml".into()),
        };
        assert_eq!(
            driver_source(&tests, &options),
            "<?php\n\
             $__elephc_runner = new \\Elephc\\Testing\\Runner(false, 5, 'it\\'s', 'out/report.xml');\n\
             $__elephc_case_0 = new \\App\\Tests\\AlphaTest();\n\
             $__elephc_runner->run($__elephc_case_0, 'testOne', fn() => $__elephc_case_0->testOne());\n\
             $__elephc_case_1 = new \\App\\Tests\\AlphaTest();\n\
             $__elephc_runner->run($__elephc_case_1, 'testTwo', fn() => $__elephc_case_1->testTwo());\n\
             foreach ($__elephc_runner->rows('BetaTest', 'testAdds', fn() => \\BetaTest::sums()) as $__elephc_key_2 => $__elephc_args_2) {\n\
             \x20   $__elephc_case_2 = new \\BetaTest();\n\
             \x20   $__elephc_runner->runWithData($__elephc_case_2, 'testAdds', fn() => $__elephc_case_2->testAdds($__elephc_args_2[0], $__elephc_args_2[1]), $__elephc_key_2);\n\
             }\n\
             foreach ($__elephc_runner->rows('BetaTest', 'testAdds', fn() => \\BetaTest::more()) as $__elephc_key_2 => $__elephc_args_2) {\n\
             \x20   $__elephc_case_2 = new \\BetaTest();\n\
             \x20   $__elephc_runner->runWithData($__elephc_case_2, 'testAdds', fn() => $__elephc_case_2->testAdds($__elephc_args_2[0], $__elephc_args_2[1]), $__elephc_key_2);\n\
             }\n\
             exit($__elephc_runner->finish());\n"
        );
    }

    /// PHPUnit's named form `#[DataProvider(methodName: 'rows')]` names the provider too.
    #[test]
    fn named_method_name_argument_names_the_provider() {
        let program = resolved(
            r#"<?php
use Elephc\Testing\TestCase;
final class T extends TestCase {
    public static function rows(): array { return [[1, 1]]; }
    #[DataProvider(methodName: 'rows')]
    public function testAdds(int $a, int $b): void {}
}
"#,
        );
        let tests = discover(&program, None).expect("discovery");
        assert_eq!(tests[0].providers, vec!["rows".to_string()]);
    }

    /// A provider test with a variadic parameter is a diagnostic, not a silently truncated
    /// call that would pass on data it never received.
    #[test]
    fn variadic_provider_tests_are_rejected() {
        let program = resolved(
            r#"<?php
use Elephc\Testing\TestCase;
final class T extends TestCase {
    public static function rows(): array { return [[1, 2, 3]]; }
    #[DataProvider('rows')]
    public function testOnlyFirst(int $a, int ...$rest): void {}
    public function testPlainVariadic(int ...$rest): void {}
}
"#,
        );
        let error = discover(&program, None).unwrap_err();
        assert!(
            error.message.contains("T::testOnlyFirst takes a variadic parameter and has a data provider"),
            "{}",
            error.message
        );
    }

    /// Every `#[DataProvider]` attribute names a provider, in order; a filter keeps provider
    /// tests for the runner to decide on their run-time labels.
    #[test]
    fn data_providers_are_discovered_and_survive_the_filter() {
        let program = resolved(
            r#"<?php
use Elephc\Testing\TestCase;
final class T extends TestCase {
    public static function sums(): array { return [[1, 2, 3]]; }
    public static function more(): array { return [[2, 2, 4]]; }
    #[DataProvider('sums')]
    #[DataProvider('more')]
    public function testAdds(int $a, int $b, int $sum): void {}
    public function testPlain(): void {}
}
"#,
        );
        let tests = discover(&program, None).expect("discovery");
        assert_eq!(tests[0].providers, vec!["sums".to_string(), "more".to_string()]);
        assert_eq!(tests[0].parameter_count, 3);
        assert!(tests[1].providers.is_empty());
        let filtered = discover(&program, Some("testPlain")).expect("discovery");
        assert_eq!(
            filtered.iter().map(|test| test.method.as_str()).collect::<Vec<_>>(),
            vec!["testAdds", "testPlain"],
            "the provider test stays for the runner's own filter"
        );
    }

    /// The appended driver parses, resolves, and lands after the user's declarations.
    #[test]
    fn append_driver_extends_the_program() {
        let program = resolved(
            "<?php use Elephc\\Testing\\TestCase; final class T extends TestCase { public function testIt(): void {} }",
        );
        let before = program.len();
        let appended = append_driver(program, &options()).expect("driver must append");
        // One runner assignment, one instance, one run call, one exit.
        assert_eq!(appended.len(), before + 4);
    }

    /// Test methods supplied by traits are discovered, through nested trait uses, with
    /// `insteadof` exclusions, aliases, visibility changes, and the class's own override.
    #[test]
    fn trait_supplied_tests_are_discovered() {
        let found = names(
            r#"<?php
use Elephc\Testing\TestCase;
trait Base { public function testFromBase(): void {} }
trait Shared {
    use Base;
    public function testShared(): void {}
    public function testHidden(): void {}
    public function helper(): void {}
    public function testOverridden(): void {}
}
trait Other { public function testShared(): void {} }
final class T extends TestCase {
    use Shared, Other {
        Shared::testShared insteadof Other;
        Other::testShared as testOtherShared;
        testHidden as private;
        helper as public testAliasedHelper;
    }
    public function testOverridden(): void {}
    public function testOwn(): void {}
}
"#,
            None,
        );
        assert_eq!(
            found,
            vec![
                "T::testOverridden",
                "T::testOwn",
                "T::testShared",
                "T::testAliasedHelper",
                "T::testFromBase",
                "T::testOtherShared",
            ]
        );
    }
}

#[cfg(test)]
mod oracle_testing_prel_tests__dup2 {
    //! Purpose:
    //! Unit tests for the testing-runtime AST walk: every class-name position and import
    //! form of `Elephc\Testing\*` and `PHPUnit\Framework\TestCase` is detected across
    //! `\`-qualified and mixed-case spellings, while unrelated `TestCase` classes are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_testing` runs inside `inject_if_used`.

    use super::*;
    use crate::testing_prelude::*;

    /// Parses source the same way `inject_if_used` sees it: tokenize then parse, before
    /// any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// The common shape: an import of the runtime class followed by a bare `extends`.
    #[test]
    fn detects_imported_test_case() {
        assert!(program_uses_testing(&parse(
            "<?php namespace App\\Tests; use Elephc\\Testing\\TestCase; class T extends TestCase {}"
        )));
    }

    /// A fully qualified `extends`, in any case, is detected without an import.
    #[test]
    fn detects_fully_qualified_and_case_insensitive_extends() {
        assert!(program_uses_testing(&parse(
            "<?php class T extends \\elephc\\testing\\TESTCASE {}"
        )));
    }

    /// The PHPUnit alias is detected through its import and through its qualified form.
    #[test]
    fn detects_phpunit_alias() {
        assert!(program_uses_testing(&parse(
            "<?php use PHPUnit\\Framework\\TestCase; final class T extends TestCase {}"
        )));
        assert!(program_uses_testing(&parse(
            "<?php class T extends \\PHPUnit\\Framework\\TestCase {}"
        )));
    }

    /// A namespace import (`use Elephc\Testing;` then `Testing\Runner`) is detected through
    /// the import, which is the only position that carries the full spelling.
    #[test]
    fn detects_namespace_import() {
        assert!(program_uses_testing(&parse(
            "<?php use Elephc\\Testing; $r = new Testing\\Runner();"
        )));
    }

    /// `new`, a type hint, `instanceof` and `catch` positions are each detected.
    #[test]
    fn detects_other_class_positions() {
        assert!(program_uses_testing(&parse(
            "<?php $r = new \\Elephc\\Testing\\Runner();"
        )));
        assert!(program_uses_testing(&parse(
            "<?php function f(\\Elephc\\Testing\\TestCase $c): void {}"
        )));
        assert!(program_uses_testing(&parse(
            "<?php if ($x instanceof \\Elephc\\Testing\\TestCase) { echo 1; }"
        )));
        assert!(program_uses_testing(&parse(
            "<?php try { f(); } catch (\\Elephc\\Testing\\AssertionFailedError $e) { echo 1; }"
        )));
    }

    /// The positions an earlier walk skipped are detected: a variadic parameter's element
    /// type (function, method, closure), an enum's methods, generic type arguments on a
    /// parent, a class constant's declared type, and a by-reference assignment's source.
    #[test]
    fn detects_variadic_enum_generic_constant_and_ref_assign_positions() {
        for source in [
            "<?php function collect(\\Elephc\\Testing\\TestCase ...$cases): void {}",
            "<?php class K { public function m(\\Elephc\\Testing\\TestCase ...$cases): void {} }",
            "<?php $f = function (\\Elephc\\Testing\\TestCase ...$cases): void {};",
            "<?php enum Color { case Red; public function make(): \\Elephc\\Testing\\Runner { return new \\Elephc\\Testing\\Runner(); } }",
            "<?php class Wrapper<T> { } class Adapter extends Wrapper<\\Elephc\\Testing\\TestCase> {}",
            "<?php class Holder { public const ?\\Elephc\\Testing\\TestCase SAMPLE = null; }",
            "<?php function &make(): mixed { static $x = 1; return $x; } $alias =& \\Elephc\\Testing\\Runner::make();",
            "<?php class Box<T> { public static ?T $value = null; } Box<\\Elephc\\Testing\\AssertionFailedError>::$value = null;",
            "<?php trait Holder<T> { public ?T $value = null; } class Case_ { use Holder<\\Elephc\\Testing\\TestCase>; }",
            "<?php class Box<T> { } try { } catch (Box<\\Elephc\\Testing\\AssertionFailedError> $e) { }",
        ] {
            assert!(program_uses_testing(&parse(source)), "missed: {source}");
        }
    }

    /// A user's own `TestCase`, bare or in another namespace, is not a trigger.
    #[test]
    fn ignores_unrelated_test_case_classes() {
        assert!(!program_uses_testing(&parse(
            "<?php namespace App\\Tests; abstract class TestCase {} class T extends TestCase {}"
        )));
        assert!(!program_uses_testing(&parse(
            "<?php use App\\Testing\\TestCase; class T extends TestCase {}"
        )));
    }

    /// Mentions only inside string literals do not trigger detection.
    #[test]
    fn ignores_string_mentions() {
        assert!(!program_uses_testing(&parse(
            r#"<?php $note = "extends Elephc\\Testing\\TestCase"; echo $note;"#
        )));
    }

    /// A program with no testing mention at all is not detected.
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_testing(&parse(
            "<?php $sum = 0; for ($i = 0; $i < 10; $i++) { $sum += $i; } echo $sum;"
        )));
    }
}

#[cfg(test)]
mod oracle_mysqli_prel_tests {
    //! Purpose:
    //! Unit tests for the mysqli-usage AST walk: class-name positions, `mysqli_*`
    //! procedural calls, and `use` imports are detected across `\`-qualified/case
    //! spellings; the ancient `mysql_*` API and non-mysqli mentions are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_mysqli` runs inside `inject_if_used`.

    use super::*;
    use crate::mysqli_prelude::*;

    /// Parses source the same way `inject_if_used` sees it: tokenize then parse,
    /// before any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// `new mysqli(...)` at statement level is detected.
    #[test]
    fn detects_new_mysqli() {
        assert!(program_uses_mysqli(&parse(
            r#"<?php $db = new mysqli("localhost", "user", "pass");"#
        )));
    }

    /// A bare `new mysqli` with no arguments is detected.
    #[test]
    fn detects_new_mysqli_no_args() {
        assert!(program_uses_mysqli(&parse("<?php $db = new mysqli();")));
    }

    /// A `mysqli_query($db, $sql)` procedural call is detected via the prefix.
    #[test]
    fn detects_procedural_call() {
        assert!(program_uses_mysqli(&parse(
            "<?php $r = mysqli_query($db, $sql);"
        )));
    }

    /// `mysqli_report(...)` is detected (a `mysqli_`-prefixed function).
    #[test]
    fn detects_mysqli_report() {
        assert!(program_uses_mysqli(&parse("<?php mysqli_report(0);")));
    }

    /// An aliased import (`use mysqli as Db;`) is detected through the import name:
    /// the later `new Db()` carries only the alias.
    #[test]
    fn detects_aliased_use_import() {
        assert!(program_uses_mysqli(&parse(
            r#"<?php use mysqli as Db; $db = new Db("localhost");"#
        )));
    }

    /// A `catch (mysqli_sql_exception $e)` clause type is detected.
    #[test]
    fn detects_catch_type() {
        assert!(program_uses_mysqli(&parse(
            "<?php try { f(); } catch (mysqli_sql_exception $e) { echo 1; }"
        )));
    }

    /// A parameter type hint (`function f(mysqli_result $r)`) is detected.
    #[test]
    fn detects_parameter_type() {
        assert!(program_uses_mysqli(&parse(
            "<?php function f(mysqli_result $r) { return $r; }"
        )));
    }

    /// A union return type (`mysqli_stmt|false`) is detected.
    #[test]
    fn detects_union_return_type() {
        assert!(program_uses_mysqli(&parse(
            "<?php function f(): mysqli_stmt|false { return false; }"
        )));
    }

    /// A class constant / static access (`mysqli::$reportMode`) is detected.
    #[test]
    fn detects_static_receiver() {
        assert!(program_uses_mysqli(&parse("<?php $m = mysqli::$reportMode;")));
    }

    /// A bare global `MYSQLI_*` constant is a mysqli reference (a config-array
    /// value or a helper that only forwards the constant would otherwise fail
    /// with "undefined constant").
    #[test]
    fn detects_bare_constant() {
        assert!(program_uses_mysqli(&parse(
            "<?php $cfg = ['mode' => MYSQLI_ASSOC];"
        )));
        assert!(program_uses_mysqli(&parse(
            "<?php function m() { return MYSQLI_REPORT_STRICT; }"
        )));
    }

    /// A non-mysqli bare constant, and a namespaced `MYSQLI_*`, are not
    /// mysqli references.
    #[test]
    fn ignores_unrelated_or_namespaced_constant() {
        assert!(!program_uses_mysqli(&parse("<?php echo SORT_ASC;")));
        assert!(!program_uses_mysqli(&parse("<?php echo Vendor\\MYSQLI_ASSOC;")));
    }

    /// Class-name matching is case-insensitive, as PHP class names are.
    #[test]
    fn detects_case_insensitive_class() {
        assert!(program_uses_mysqli(&parse(
            r#"<?php $db = new MySQLi("localhost");"#
        )));
    }

    /// Procedural matching is case-insensitive, as PHP function names are.
    #[test]
    fn detects_case_insensitive_function() {
        assert!(program_uses_mysqli(&parse("<?php MYSQLI_CONNECT();")));
    }

    /// A fully-qualified `\mysqli` reference is detected (last segment matches).
    #[test]
    fn detects_fully_qualified() {
        assert!(program_uses_mysqli(&parse(
            r#"<?php $db = new \mysqli("localhost");"#
        )));
    }

    /// A first-class callable over a mysqli procedural function is detected.
    #[test]
    fn detects_first_class_callable() {
        assert!(program_uses_mysqli(&parse(
            "<?php $fn = mysqli_connect(...);"
        )));
    }

    /// Capability probes are string literals and never trigger injection (same
    /// rule as the PDO prelude): a probe-only program honestly reports "not
    /// compiled in", and `--with-mysqli` exists to force the surface.
    #[test]
    fn ignores_string_literal_probes() {
        assert!(!program_uses_mysqli(&parse(
            "<?php echo class_exists('mysqli') ? '1' : '0'; \
             echo function_exists('mysqli_connect') ? '1' : '0'; \
             echo defined('MYSQLI_ASSOC') ? '1' : '0'; \
             var_dump(extension_loaded('mysqli'));"
        )));
    }

    /// The ancient `mysql_query` API (no `i`) must NOT inject the mysqli prelude.
    #[test]
    fn ignores_ancient_mysql_api() {
        assert!(!program_uses_mysqli(&parse(
            "<?php $r = mysql_query($sql); mysql_connect();"
        )));
    }

    /// Mentions of "mysqli" only inside string literals and variable names do not
    /// trigger detection.
    #[test]
    fn ignores_non_class_mentions() {
        assert!(!program_uses_mysqli(&parse(
            r#"<?php $mysqliNote = "use mysqli"; echo $mysqliNote;"#
        )));
    }

    /// A program with no mysqli mention at all is not detected.
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_mysqli(&parse(
            "<?php $sum = 0; for ($i = 0; $i < 10; $i++) { $sum += $i; } echo $sum;"
        )));
    }

    /// A PDO program is not a mysqli program: the surfaces stay independent.
    #[test]
    fn ignores_pdo_program() {
        assert!(!program_uses_mysqli(&parse(
            r#"<?php $db = new PDO("sqlite::memory:"); $db->exec("SELECT 1");"#
        )));
    }
}

#[cfg(test)]
mod oracle_tz_prel_tests {
    //! Purpose:
    //! Unit tests for the tz-introspection-usage AST walk: every call form (the
    //! three procedural functions and the three methods) is detected, and
    //! unrelated programs are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_tz_introspection` runs inside `inject_if_used`.

    use super::*;
    use crate::tz_prelude::*;

    /// Parses source the way `inject_if_used` sees it: tokenize then parse.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// A procedural `timezone_location_get(...)` call is detected.
    #[test]
    fn detects_procedural_call() {
        assert!(program_uses_tz_introspection(&parse(
            r#"<?php $l = timezone_location_get($tz);"#
        )));
    }

    /// An instance `->getTransitions()` call is detected (by method name).
    #[test]
    fn detects_instance_method() {
        assert!(program_uses_tz_introspection(&parse(
            r#"<?php $t = $tz->getTransitions();"#
        )));
    }

    /// A static `DateTimeZone::listAbbreviations()` call is detected.
    #[test]
    fn detects_static_method() {
        assert!(program_uses_tz_introspection(&parse(
            r#"<?php $a = DateTimeZone::listAbbreviations();"#
        )));
    }

    /// A nested reference inside a function body is detected.
    #[test]
    fn detects_nested_reference() {
        assert!(program_uses_tz_introspection(&parse(
            r#"<?php function f($z) { return $z->getLocation(); }"#
        )));
    }

    /// Case-insensitive matching, as PHP function/method names are.
    #[test]
    fn detects_case_insensitive() {
        assert!(program_uses_tz_introspection(&parse(
            r#"<?php $l = TIMEZONE_LOCATION_GET($tz);"#
        )));
    }

    /// A runtime `eval(...)` call is detected because the eval fragment can call
    /// the introspection aliases dynamically.
    #[test]
    fn detects_eval_call() {
        assert!(program_uses_tz_introspection(&parse(
            r#"<?php eval('$l = timezone_location_get(new DateTimeZone("UTC"));');"#
        )));
    }

    /// A program with no introspection use is not detected (including a mention
    /// only inside a string literal).
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_tz_introspection(&parse(
            r#"<?php $s = "timezone_location_get"; echo $s; $d = new DateTimeZone("UTC"); echo $d->getName();"#
        )));
    }
}

#[cfg(test)]
mod oracle_dom_html_prel_tests {
    //! Purpose:
    //! Unit tests for the Termwind DOM HTML AST walk: every DOM class-name
    //! position is detected across `\`-qualified and mixed-case spellings, while
    //! string-literal probes and unrelated programs are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_dom_html` runs inside `inject_if_used`.

    use super::*;
    use crate::dom_html_prelude::*;

    /// Parses source the same way `inject_if_used` sees it, before any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        elephc_chopper::syntax::parser::parse_test_source(source).expect("test source must parse")
    }

    /// Global document and PI constructor references inject the prelude independently.
    #[test]
    fn detects_new_dom_document() {
        assert!(program_uses_dom_html(&parse(
            "<?php throw new DOMException('Invalid Character Error', 5);"
        )));
        assert!(program_uses_dom_html(&parse(
            "<?php $dom = new DOMDocument();"
        )));
        assert!(program_uses_dom_html(&parse(
            "<?php $pi = new DOMProcessingInstruction('target', 'data');"
        )));
        assert!(program_uses_dom_html(&parse(
            "<?php if ($node instanceof \\DOMProcessingInstruction) { echo 1; }"
        )));
    }

    /// A `DOMElement` parameter type hint is detected as a class reference.
    #[test]
    fn detects_class_type_hint() {
        assert!(program_uses_dom_html(&parse(
            "<?php function f(DOMElement $n): bool { return true; }"
        )));
    }

    /// An `instanceof DOMText` check is detected — Termwind's Node wrapper uses it.
    #[test]
    fn detects_instanceof() {
        assert!(program_uses_dom_html(&parse(
            "<?php if ($x instanceof DOMText) { echo 1; }"
        )));
        assert!(program_uses_dom_html(&parse(
            "<?php if ($x instanceof \\DOMComment) { echo 1; }"
        )));
    }

    /// A fully-qualified, differently-cased reference is detected.
    #[test]
    fn detects_fully_qualified_and_case_insensitive() {
        assert!(program_uses_dom_html(&parse(
            "<?php $dom = new \\domdocument();"
        )));
        assert!(program_uses_dom_html(&parse(
            "<?php function f(\\domnodelist $c): bool { return true; }"
        )));
    }

    /// An aliased import (`use DOMDocument as Doc;`) is detected through the import
    /// name: the later `Doc $d` carries only the alias.
    #[test]
    fn detects_aliased_use_import() {
        assert!(program_uses_dom_html(&parse(
            "<?php use DOMDocument as Doc; function f(Doc $d): bool { return true; }"
        )));
    }

    /// A reference nested inside a function body is detected.
    #[test]
    fn detects_nested_reference() {
        assert!(program_uses_dom_html(&parse(
            "<?php function run() { return new DOMDocument(); }"
        )));
    }

    /// Mixed arrays visit keys, values, and spread sources introduced on main.
    #[test]
    fn detects_dom_in_mixed_array_entries() {
        for source in [
            "<?php $items = [new DOMDocument() => 1, 2];",
            "<?php $items = ['dom' => new DOMDocument(), 2];",
            "<?php $items = ['other' => 1, ...[new DOMDocument()]];",
        ] {
            assert!(program_uses_dom_html(&parse(source)), "{source}");
        }
        assert!(!program_uses_dom_html(&parse(
            "<?php $items = ['other' => 1, ...[2]];"
        )));
    }

    /// Generic and composite types retain DOM references until the prelude is injected.
    #[test]
    fn detects_dom_in_generic_type_shapes() {
        for source in [
            "<?php function f(array<string, DOMNode> $items): void {}",
            "<?php function f(callable(DOMNode): int $visit): void {}",
            "<?php function f(callable(int): DOMNode $visit): void {}",
            "<?php function f(Box<DOMNode> $box): void {}",
            "<?php $box = new Box<DOMNode>();",
            "<?php $box = new Box<int>(new DOMDocument());",
            "<?php if ($box instanceof Box<DOMNode>) { echo 1; }",
            "<?php Box<DOMNode>::run();",
            "<?php $run = Box<DOMNode>::run(...);",
        ] {
            assert!(program_uses_dom_html(&parse(source)), "{source}");
        }
    }

    /// Bound/default parameters and inherited class/interface/trait arguments are visited.
    #[test]
    fn detects_dom_in_generic_declarations() {
        for source in [
            "<?php function f<T: DOMNode>(T $node): void {}",
            "<?php function f<T = DOMNode>(): void {}",
            "<?php class Box<T: DOMNode> {}",
            "<?php class Box<T = DOMNode> {}",
            "<?php class Box { public function f<T: DOMNode>(T $node): void {} }",
            "<?php class Box extends Source<DOMNode> {}",
            "<?php class Box implements Source<DOMNode> {}",
            "<?php interface Box extends Source<DOMNode> {}",
            "<?php trait Box<T: DOMNode> {}",
            "<?php class Box { use Source<DOMNode>; }",
            "<?php enum Box implements Source<DOMNode> { case A; }",
            "<?php enum Box { public function f(DOMNode $node): void {} case A; }",
        ] {
            assert!(program_uses_dom_html(&parse(source)), "{source}");
        }
    }

    /// Generic syntax alone, user declarations and shadowing parameters do not opt into DOM.
    #[test]
    fn ignores_unrelated_and_user_owned_generic_types() {
        for source in [
            "<?php $box = new Box<int>();",
            "<?php function f(array<string, int> $items, callable(int): int $visit): void {}",
            "<?php class DOMDocument<T> {} $box = new DOMDocument<int>();",
            "<?php class DOMNode {} function f(Box<DOMNode> $box): void {}",
            "<?php class Box<DOMNode> { public DOMNode $value; }",
            "<?php namespace App; class DOMNode {} class Box extends Source<DOMNode> {}",
        ] {
            assert!(!program_uses_dom_html(&parse(source)), "{source}");
        }
    }

    /// Capability probes and string mentions do not trigger injection.
    #[test]
    fn ignores_string_probes_and_mentions() {
        assert!(!program_uses_dom_html(&parse(
            "<?php var_dump(class_exists('DOMDocument'));"
        )));
        assert!(!program_uses_dom_html(&parse(
            r#"<?php $note = "new DOMDocument first"; echo $note;"#
        )));
    }

    /// Every user-owned global DOM class keeps ownership under case-folded references and hints.
    #[test]
    fn ignores_user_owned_global_dom_classes() {
        for name in DOM_HTML_CLASSES {
            // `Dom\XMLDocument` is namespaced; the namespace/import ownership test below
            // covers that spelling. This test builds a syntactically valid global declaration.
            if name.contains('\\') {
                continue;
            }
            let source = format!(
                "<?php class {name} {{}} function f({name} $x): {name} {{ return $x; }} $x = new \\{}();",
                name.to_ascii_lowercase(),
            );
            assert!(!program_uses_dom_html(&parse(&source)), "{name}");
        }
    }

    /// Namespace and import binding must not confuse user classes with global fallbacks.
    #[test]
    fn preserves_user_namespace_and_import_ownership() {
        for source in [
            "<?php namespace App; class DOMDocument {} $x = new DOMDocument();",
            "<?php namespace App { class DOMDocument {} } namespace Client { use App\\DOMDocument as Doc; $x = new Doc(); }",
            "<?php namespace { class DOMDocument {} } namespace Client { use DOMDocument as Doc; $x = new Doc(); }",
            "<?php $x = new \\App\\DOMDocument();",
        ] {
            assert!(!program_uses_dom_html(&parse(source)), "{source}");
        }
    }

    /// A program with no DOM mention at all is not detected.
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_dom_html(&parse(
            "<?php $sum = 0; for ($i = 0; $i < 10; $i++) { $sum += $i; } echo $sum;"
        )));
    }
}

#[cfg(test)]
mod oracle_list_id_prel_tests {
    //! Purpose:
    //! Unit tests for the identifier-listing-usage AST walk: both call forms
    //! (the `timezone_identifiers_list` procedural function and the
    //! `DateTimeZone::listIdentifiers` static method) are detected, and unrelated
    //! programs are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Source-form tests match `inject_if_used` before name resolution. The
    //!   desugared `__elephc_list_identifiers` test matches the autoload probe,
    //!   which scans files after name resolution rewrites both call forms.

    use super::*;
    use crate::list_id_prelude::*;

    /// Parses source the way `inject_if_used` sees it: tokenize then parse.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// A procedural `timezone_identifiers_list(...)` call is detected.
    #[test]
    fn detects_procedural_call() {
        assert!(program_uses_list_identifiers(&parse(
            r#"<?php $z = timezone_identifiers_list(DateTimeZone::EUROPE);"#
        )));
    }

    /// The function name left by name resolution is detected.
    #[test]
    fn detects_desugared_function() {
        assert!(program_uses_list_identifiers(&parse(
            r#"<?php $z = __elephc_list_identifiers(128, "");"#
        )));
    }

    /// A static `DateTimeZone::listIdentifiers()` call is detected.
    #[test]
    fn detects_static_method() {
        assert!(program_uses_list_identifiers(&parse(
            r#"<?php $z = DateTimeZone::listIdentifiers();"#
        )));
    }

    /// A nested reference inside a function body is detected.
    #[test]
    fn detects_nested_reference() {
        assert!(program_uses_list_identifiers(&parse(
            r#"<?php function f() { return DateTimeZone::listIdentifiers(DateTimeZone::ASIA); }"#
        )));
    }

    /// Case-insensitive matching, as PHP function/method names are.
    #[test]
    fn detects_case_insensitive() {
        assert!(program_uses_list_identifiers(&parse(
            r#"<?php $z = TIMEZONE_IDENTIFIERS_LIST();"#
        )));
    }

    /// A runtime `eval(...)` call is detected because the eval fragment can call
    /// `timezone_identifiers_list()` dynamically.
    #[test]
    fn detects_eval_call() {
        assert!(program_uses_list_identifiers(&parse(
            r#"<?php eval('$z = timezone_identifiers_list(DateTimeZone::EUROPE);');"#
        )));
    }

    /// A program with no identifier-listing use is not detected (including a
    /// mention only inside a string literal).
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_list_identifiers(&parse(
            r#"<?php $s = "listIdentifiers"; echo $s; $d = new DateTimeZone("UTC"); echo $d->getName();"#
        )));
    }
}

#[cfg(test)]
mod oracle_image_prel_tests {
    //! Purpose:
    //! Unit tests for the image-usage AST walk: procedural calls and class-name
    //! positions are detected across PHP and `\`-qualified/case spellings, while
    //! non-call/non-class mentions (string literals, variables) are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_image` runs inside `inject_if_used`.

    use super::*;
    use crate::image_prelude::*;

    /// Parses source the same way `inject_if_used` sees it: tokenize then parse,
    /// before any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// A GD procedural call (`imagecreatetruecolor`) is detected by prefix.
    #[test]
    fn detects_gd_function_call() {
        assert!(program_uses_image(&parse(
            "<?php $im = imagecreatetruecolor(8, 8);"
        )));
    }

    /// A canonical guarded user polyfill does not opt the program into the image bridge.
    #[test]
    fn ignores_guarded_image_function_polyfill() {
        assert!(!program_uses_image(&parse(
            "<?php if (!function_exists('imagecreatetruecolor')) { function imagecreatetruecolor(int $w, int $h): string { return 'polyfill'; } } echo imagecreatetruecolor(8, 8);"
        )));
    }

    /// Another unshadowed image function still enables the bridge beside a guarded polyfill.
    #[test]
    fn detects_unshadowed_image_call_beside_polyfill() {
        assert!(program_uses_image(&parse(
            "<?php if (!function_exists('imagecreatetruecolor')) { function imagecreatetruecolor(int $w, int $h): string { return 'polyfill'; } } echo imagecreatetruecolor(8, 8); imagepng($im);"
        )));
    }

    /// Activating the absent-capability branch exposes its function declaration to later passes.
    #[test]
    fn activates_guarded_image_function_polyfill() {
        let program = activate_guarded_image_polyfills(parse(
            "<?php if (!function_exists('imagecreatetruecolor')) { function imagecreatetruecolor(int $w, int $h): string { return 'polyfill'; } } echo imagecreatetruecolor(8, 8);"
        ));
        assert!(elephc_core::hooks::program_declares::get()(
            &program,
            "imagecreatetruecolor"
        ));
    }

    /// Removes a guarded polyfill when another image reference enables the bridge.
    #[test]
    fn deactivates_guarded_image_function_polyfill() {
        let program = deactivate_guarded_image_polyfills(parse(
            "<?php if (!function_exists('imagecreatetruecolor')) { function imagecreatetruecolor(int $w, int $h): string { return 'polyfill'; } } imagepng($im);"
        ));
        assert!(!elephc_core::hooks::program_declares::get()(
            &program,
            "imagecreatetruecolor"
        ));
    }

    /// The non-prefixed core function `getimagesize` is detected.
    #[test]
    fn detects_getimagesize() {
        assert!(program_uses_image(&parse(
            r#"<?php $info = getimagesize("a.png");"#
        )));
    }

    /// An Exif call (`exif_read_data`) is detected by prefix.
    #[test]
    fn detects_exif_call() {
        assert!(program_uses_image(&parse(
            r#"<?php $d = exif_read_data("a.jpg");"#
        )));
    }

    /// A procedural cairo call (`cairo_image_surface_create`) is detected by the
    /// `cairo_` prefix, so a program using only the functional layer still pulls
    /// in the prelude that defines those wrappers.
    #[test]
    fn detects_cairo_procedural_call() {
        assert!(program_uses_image(&parse(
            r#"<?php $s = cairo_image_surface_create(0, 10, 10);"#
        )));
    }

    /// A `new GdImage(...)` / type-hint position is detected as a class reference.
    #[test]
    fn detects_image_class_type_hint() {
        assert!(program_uses_image(&parse(
            "<?php function f(GdImage $im): int { return imagesx($im); }"
        )));
    }

    /// A fully-qualified, differently-cased class reference is detected.
    #[test]
    fn detects_fully_qualified_imagick() {
        assert!(program_uses_image(&parse(
            r#"<?php $m = new \imagick("a.png");"#
        )));
    }

    /// Mentions of "image" only inside string literals and variable names do not
    /// trigger detection — the precision win over a `Debug`-string scan.
    #[test]
    fn ignores_non_call_mentions() {
        assert!(!program_uses_image(&parse(
            r#"<?php $imageNote = "render the image"; echo $imageNote;"#
        )));
    }

    /// A program with no image mention at all is not detected.
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_image(&parse(
            "<?php $sum = 0; for ($i = 0; $i < 10; $i++) { $sum += $i; } echo $sum;"
        )));
    }
}

#[cfg(test)]
mod oracle_xml_prel_tests {
    //! Purpose:
    //! Unit tests for the xml AST walk: every `xml_*` / `xmlwriter_*` call and every
    //! `XMLParser` / `XMLWriter` class-name position is detected across `\`-qualified and
    //! mixed-case spellings, while unrelated `xml`-shaped user names and non-call mentions
    //! are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_xml` runs inside `inject_if_used`.

    use super::*;
    use crate::xml_prelude::*;

    /// Parses source the same way `inject_if_used` sees it: tokenize then parse, before
    /// any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// The catalog names both modules' functions and nothing else.
    #[test]
    fn the_function_set_is_the_catalog() {
        assert_eq!(xml_functions().len(), 67);
        assert!(xml_functions().contains(&"xml_parse_into_struct"));
        assert!(xml_functions().contains(&"xmlwriter_flush"));
        assert_eq!(xml_classes(), &["XMLParser", "XMLWriter", "SimpleXMLElement", "SimpleXMLIterator"]);
    }

    /// Every enumerated function is detected on its own, so a helper that only consumes
    /// a parser passed in still pulls the prelude.
    #[test]
    fn detects_every_enumerated_xml_function() {
        for name in xml_functions() {
            let source = format!("<?php function f($a, $b, $c) {{ return {name}($a, $b, $c); }}");
            assert!(
                program_uses_xml(&parse(&source)),
                "{name} must trigger xml prelude injection"
            );
        }
    }

    /// Both classes are detected in a parameter type hint, even when the body never
    /// calls an xml function.
    #[test]
    fn detects_every_class_type_hint() {
        for class in xml_classes() {
            let source = format!("<?php function f({class} $c): bool {{ return true; }}");
            assert!(
                program_uses_xml(&parse(&source)),
                "{class} must trigger xml prelude injection"
            );
        }
    }

    /// `new XMLWriter()`, the static constructors and `instanceof` are class-name positions.
    #[test]
    fn detects_class_name_positions() {
        assert!(program_uses_xml(&parse("<?php $w = new XMLWriter();")));
        assert!(program_uses_xml(&parse("<?php $w = XMLWriter::toMemory();")));
        assert!(program_uses_xml(&parse(
            "<?php if ($x instanceof XMLParser) { echo 1; }"
        )));
        assert!(program_uses_xml(&parse(
            "<?php class W extends XMLWriter {}"
        )));
    }

    /// Fully-qualified global functions/classes remain case-insensitive.
    #[test]
    fn detects_fully_qualified_and_case_insensitive() {
        assert!(program_uses_xml(&parse("<?php $p = \\XML_PARSER_CREATE();")));
        assert!(program_uses_xml(&parse(
            "<?php function f(\\xmlwriter $w): bool { return true; }"
        )));
    }

    /// A stream wrapper registration pulls XML only for an XML target class.
    ///
    /// The PDO prelude registers its own blob wrapper with `self::class`; that must not
    /// inject the XML bridge into every PDO program.
    #[test]
    fn stream_wrapper_registration_only_pulls_xml_for_xml_targets() {
        assert!(!program_uses_xml(&parse(
            "<?php class PdoBlobWrapper { public static function register(): void { stream_wrapper_register('pdo', self::class); } }"
        )));
        assert!(program_uses_xml(&parse(
            "<?php stream_wrapper_register('xml', 'SimpleXMLElement');"
        )));
        assert!(program_uses_xml(&parse(
            "<?php stream_wrapper_register('xml', SimpleXMLElement::class);"
        )));
        assert!(program_uses_xml(&parse(
            "<?php foreach (['SimpleXMLElement'] as $class) { stream_wrapper_register('xml', $class); }"
        )));
    }

    /// An aliased import is detected through the import name.
    #[test]
    fn detects_aliased_use_import() {
        assert!(program_uses_xml(&parse(
            "<?php use XMLWriter as W; function f(W $w): bool { return true; }"
        )));
        assert!(program_uses_xml(&parse(
            "<?php use function xml_parse as p; $r = p($x, $d);"
        )));
    }

    /// An enum method body is a call position like a class method's.
    #[test]
    fn detects_enum_methods() {
        assert!(program_uses_xml(&parse(
            "<?php enum Fmt { case Xml; public function parse(string $d): int { $p = xml_parser_create(); return xml_parse($p, $d, true); } }"
        )));
        assert!(program_uses_xml(&parse(
            "<?php enum Fmt { case Xml; public static function make(): XMLWriter { return new XMLWriter(); } }"
        )));
    }

    /// An enum constant initializer naming a xml class is a class-name position.
    #[test]
    fn detects_enum_constants() {
        assert!(program_uses_xml(&parse(
            "<?php enum Fmt { case Xml; const WRITER = XMLWriter::class; }"
        )));
    }

    /// An enum's implemented interfaces and trait uses are walked like a class's.
    #[test]
    fn detects_enum_implements_and_trait_uses() {
        assert!(program_uses_xml(&parse(
            "<?php enum Fmt implements XMLParser { case Xml; }"
        )));
        assert!(program_uses_xml(&parse(
            "<?php enum Fmt { use XMLWriter; case Xml; }"
        )));
    }

    /// An enum without any xml reference in its members does not inject.
    #[test]
    fn ignores_unrelated_enum() {
        assert!(!program_uses_xml(&parse(
            "<?php enum Fmt: string { case Xml = 'xml'; const LABEL = 'x'; public function label(): string { return $this->value; } }"
        )));
    }

    /// A typed variadic parameter is a class-name position on a function, a method and a
    /// closure alike; a scalar element type is not.
    #[test]
    fn detects_variadic_parameter_types() {
        assert!(program_uses_xml(&parse(
            "<?php function f(XMLParser ...$parsers): int { return count($parsers); }"
        )));
        assert!(program_uses_xml(&parse(
            "<?php class C { public function m(XMLWriter ...$writers): int { return count($writers); } }"
        )));
        assert!(program_uses_xml(&parse(
            "<?php $f = function (XMLParser ...$parsers): int { return count($parsers); };"
        )));
        assert!(!program_uses_xml(&parse(
            "<?php function f(int ...$xs): int { return count($xs); } $g = function (string ...$s): int { return count($s); };"
        )));
    }

    /// An unqualified call inside a namespace falls back to the global function when no
    /// local declaration or function import claims the name.
    #[test]
    fn detects_namespaced_function_fallback() {
        assert!(program_uses_xml(&parse(
            "<?php namespace App; $p = xml_parser_create();"
        )));
    }

    /// Fully-qualified user symbols that merely end in xml names stay in their namespace.
    #[test]
    fn ignores_fully_qualified_user_symbols() {
        assert!(!program_uses_xml(&parse(
            "<?php $value = \\Some\\xml_parse($handle, $data);"
        )));
        assert!(!program_uses_xml(&parse(
            "<?php function f(\\Acme\\XMLWriter $w): bool { return true; }"
        )));
    }

    /// A user helper with an `xml_` prefix, a string mentioning a function, and an `XML_*`
    /// constant on its own do not inject the prelude.
    #[test]
    fn ignores_unrelated_programs() {
        assert!(!program_uses_xml(&parse(
            "<?php function xml_helper($x) { return $x; } echo xml_helper(1);"
        )));
        assert!(!program_uses_xml(&parse(
            r#"<?php $s = "xml_parser_create"; echo $s;"#
        )));
        assert!(!program_uses_xml(&parse("<?php echo XML_ERROR_SYNTAX;")));
    }

    /// XML-aware var_export formatting does not require libxml2 in ordinary programs.
    #[test]
    fn var_export_prelude_does_not_force_xml_linkage() {
        assert!(!program_uses_xml(&crate::var_export_prelude::var_export_declarations()));
    }

    /// A user loadXML method stays independent of libxml2, including alongside HTML-only DOM use.
    #[test]
    fn ignores_unrelated_load_xml_receivers() {
        for source in [
            "class Config { function loadXML(): void {} } (new Config())->loadXML();",
            "class Config { function loadXML(): void {} } $cfg = new Config(); $cfg->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); $cfg = new Config(); $cfg->loadXML();",
            "class Config { function loadXML(): void {} } function run(Config $cfg): void { $cfg->loadXML(); } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); run(new Config());",
            "namespace App; class DOMDocument { function loadXML(): void {} } (new DOMDocument())->loadXML();",
            "namespace App; class DOMNode { function loadXML(): void {} } (new DOMNode())->loadXML();",
            "namespace App; class Countable { function loadXML(): void {} } $doc = new \\DOMDocument(); (new Countable())->loadXML();",
            "class Config { public static function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); Config::loadXML();",
            "class Config { public static function loadXML(): void {} public function run(): void { self::loadXML(); } } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); (new Config())->run();",
            "class Config { public static function loadXML(): void {} function loader(): Closure { return function () { Config::loadXML(); }; } } new DOMDocument(); (new Config())->loader()();",
            "class Config { function loadXML(): void {} function loader(): Closure { $cfg = new Config(); return function () use ($cfg) { $cfg->loadXML(); }; } } new DOMDocument(); (new Config())->loader()();",
            "class Config { public static function loadXML(): void {} function loader(): Closure { return static function () { self::loadXML(); }; } } new DOMDocument(); (new Config())->loader()();",
            "class Config { public static function loadXML(): void {} function loader(): Closure { return static fn () => self::loadXML(); } } new DOMDocument(); (new Config())->loader()();",
            "$doc = new DOMDocument(); $doc->loadHTML('<p/>'); $size = [80, 24]; echo count($size);",
            "$doc = new DOMDocument(); $doc->loadHTML('<p/>'); $size = [$argc, 24]; $pairs = ['loadXML', false];",
            "class Config { public static function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); $load = [Config::class, 'loadXML']; call_user_func($load);",
            "class Config { public static function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); call_user_func(['Config', 'loadXML']);",
            "class Config { public static function loadXML(): void {} public function run(): void { call_user_func([self::class, 'loadXML']); } } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); (new Config())->run();",
            "class Config { public static function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); $method = 'loadXML'; Config::$method();",
            "class Config { public function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); $method = new ReflectionMethod('Config', 'loadXML');",
            "class Config { public function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); (new ReflectionClass('Config'))->getMethod('loadXML');",
            "class Config { public function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); (new ReflectionClass('Config'))->getMethods();",
            "class Config extends DOMElement { function loadXML(): void {} } $doc = new DOMDocument(); (new Config('r'))->loadXML();",
            "class Config extends stdClass { function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); (new Config())->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); $doc = new Config(); $doc->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); $change = function (&$value): void { $value = new DOMDocument(); }; $change($doc); $doc = new Config(); $doc->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); $cfg = new Config(); var_dump($cfg); $cfg->loadXML();",
            "class Config { function loadXML($value): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); $cfg = new Config(); $cfg->loadXML($cfg);",
            "if ($argc) { class Config { function loadXML(): void {} } } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); $cfg = new Config(); $cfg->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); (new Config())->{'loadXML'}();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); $doc->loadHTML('<p/>'); call_user_func([new Config(), 'loadXML']);",
            "class Config { function loadXML($xml): bool { return true; } } $doc = new DOMDocument(); $cfg = new Config(); $load = [$cfg, 'loadXML']; $load('<r/>');",
            "class Config { function loadXML($xml): bool { return true; } } $doc = new DOMDocument(); $cfg = new Config(); array_map([$cfg, 'loadXML'], ['<r/>']);",
            "class Config { function loadXML(): void {} } function readValue($value): void {} $doc = new DOMDocument(); $cfg = new Config(); readValue(value: $cfg); $cfg->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); while (($doc = new Config()) && $argc) {} $doc->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); $alias =& $doc; $alias = new Config(); $doc->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); while (($doc = new Config()) && $argc) { $doc = new Config(); break; } $doc->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); do { $doc = new Config(); break; } while ($argc); $doc->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new DOMDocument(); while (($doc = new Config()) && $argc) { try { $doc = new DOMDocument(); break; } finally { $doc = new Config(); } } $doc->loadXML();",
            "class Config { function loadXML(): void {} } $doc = new Config(); while ($argc) { try { $doc = new DOMDocument(); continue; } finally { $doc = new Config(); } } $doc->loadXML();",
        ] {
            assert!(!program_uses_xml(&parse(&format!("<?php {source}"))), "{source}");
        }
    }

    /// Real DOM receivers retain automatic XML support across aliases, subclasses, and callbacks.
    #[test]
    fn detects_dom_load_xml_receivers() {
        for source in [
            "(new DOMDocument())->loadXML('<r/>');",
            "class Config {} $doc = new Config(); [$doc] = [new DOMDocument()]; $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); foreach ([[new DOMDocument()]] as [$doc]) {} $doc->loadXML('<r/>');",
            "class Config {} function run(): void { $doc = new Config(); static $doc; $doc->loadXML('<r/>'); } new DOMDocument();",
            "class Config {} function run(): void { $doc = new Config(); $alias =& $doc; static $doc; $alias = new Config(); $doc->loadXML('<r/>'); } new DOMDocument();",
            "$doc = new DOMDocument(); $alias = $doc; $alias->loadXML('<r/>');",
            "function run(DOMDocument $doc): void { $doc->loadXML('<r/>'); }",
            "class Feed extends DOMDocument { public function run(): bool { return parent::loadXML('<r/>'); } } (new Feed())->run();",
            "class Feed extends DOMDocument { public function run(): bool { return self::loadXML('<r/>'); } } (new Feed())->run();",
            "class Feed extends DOMDocument { public function run(): bool { return static::loadXML('<r/>'); } } (new Feed())->run();",
            "class Feed extends DOMDocument { public function run(): bool { return DOMDocument::loadXML('<r/>'); } } (new Feed())->run();",
            "class Feed extends DOMDocument { public function loader(): Closure { return parent::loadXML(...); } } (new Feed())->loader();",
            "class Feed extends DOMDocument { public function run(): void { $load = [parent::class, 'loadXML']; call_user_func($load, '<r/>'); } } (new Feed())->run();",
            "class Feed extends DOMDocument { public function run(string $method): void { $load = [static::class, $method]; } } (new Feed())->run('loadXML');",
            "$doc = new DOMDocument(); $load = ['Unknown', 'loadXML'];",
            "$doc = new DOMDocument(); $method = new ReflectionMethod('DOMDocument', 'loadXML'); $method->invoke($doc, '<r/>');",
            "$doc = new DOMDocument(); $method = new ReflectionMethod(DOMDocument::class, 'loadXML'); $method->invoke($doc, '<r/>');",
            "$doc = new DOMDocument(); $method = new ReflectionMethod('DOMDocument::loadXML'); $method->invoke($doc, '<r/>');",
            "$doc = new DOMDocument(); (new ReflectionClass('DOMDocument'))->getMethod('loadXML')->invoke($doc, '<r/>');",
            "$doc = new DOMDocument(); $reflection = new ReflectionClass('DOMDocument'); $reflection->getMethods();",
            "$doc = new DOMDocument(); new ReflectionMethod(method: 'loadXML', objectOrMethod: 'DOMDocument');",
            "trait LoadsXml { public function loadFrom(string $xml): void { $this->loadXML($xml); } } class Feed extends DOMDocument { use LoadsXml; } $feed = new Feed(); $feed->loadFrom('<rss/>');",
            "interface XmlLoader { public function loadXML(string $source, int $options = 0): bool; } class Doc extends DOMDocument implements XmlLoader {} function load(XmlLoader $l): void { $l->loadXML('<r/>'); } load(new Doc());",
            "function viaNode(DOMNode $n): void { if ($n instanceof DOMDocument) { $n->loadXML('<n/>'); } } viaNode(new DOMDocument());",
            "class CountedDoc extends DOMDocument implements Countable { public function count(): int { return 0; } } function loadCounted(Countable $doc): void { if ($doc instanceof DOMDocument) { $doc->loadXML('<r/>'); } } loadCounted(new CountedDoc());",
            "class TextDoc extends DOMDocument { public function __toString(): string { return ''; } } function loadText(Stringable $doc): void { if ($doc instanceof DOMDocument) { $doc->loadXML('<r/>'); } } loadText(new TextDoc());",
            "class Document extends DOMDocument { function parse(): void { $this->loadXML('<r/>'); } }",
            "class Config { function loadXML(string $source): bool { return false; } function loader(): Closure { return function (string $source): bool { return $this->loadXML($source); }; } } $doc = new DOMDocument(); (new Config())->loader()->bindTo($doc)('<r/>');",
            "class Config { function loadXML(string $source): bool { return false; } function loader(): Closure { return fn (string $source): bool => $this->loadXML($source); } } $doc = new DOMDocument(); (new Config())->loader()->bindTo($doc)('<r/>');",
            "class Config { function loadXML(string $source): bool { return false; } function loader(): Closure { return function (string $source): bool { return static::loadXML($source); }; } } $doc = new DOMDocument(); (new Config())->loader()->bindTo($doc)('<r/>');",
            "class ReboundDom extends DOMDocument {} class Config { function loadXML(string $source): bool { return false; } function loader(): Closure { return function (string $source): bool { return self::loadXML($source); }; } } (new Config())->loader()->bindTo(new ReboundDom(), ReboundDom::class)('<r/>');",
            "class Holder { public DOMDocument $doc; function parse(): void { $this->doc->loadXML('<r/>'); } }",
            "$doc = new DOMDocument(); $parse = $doc->loadXML(...); $parse('<r/>');",
            "$doc = new DOMDocument(); $parse = function () use ($doc) { $doc->loadXML('<r/>'); };",
            "class Config {} $doc = new Config(); if ($argc) { $doc = new DOMDocument(); } $doc->loadXML('<r/>');",
            "namespace App; use DOMDocument as Doc; $doc = new Doc(); $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); while ($argc) { $doc->loadXML('<r/>'); $doc = new DOMDocument(); }",
            "function run(): void { $doc = new Config(); while ($argc) { $doc->loadXML('<r/>'); $doc = new DOMDocument(); } } class Config {}",
            "if ($argc) { class Document extends DOMDocument {} } $doc = new Document(); $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); $change = function () use (&$doc): void { $doc = new DOMDocument(); }; $change(); $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); $change = function (&$value): void { $value = new DOMDocument(); }; $change($doc); $doc->loadXML('<r/>');",
            "$doc = new DOMDocument(); $doc->{'loadXML'}('<r/>');",
            "$doc = new DOMDocument(); $method = 'loadXML'; $doc->$method('<r/>');",
            "$doc = new DOMDocument(); $doc?->{'loadXML'}('<r/>');",
            "$doc = new DOMDocument(); call_user_func([$doc, 'loadXML'], '<r/>');",
            "$doc = new DOMDocument(); call_user_func_array([$doc, 'loadXML'], ['<r/>']);",
            "$doc = new DOMDocument(); $load = [$doc, 'loadXML']; $load('<r/>');",
            "$doc = new DOMDocument(); array_map([$doc, 'loadXML'], ['<r/>']);",
            "$doc = new DOMDocument(); $load = Closure::fromCallable([$doc, 'loadXML']); $load('<r/>');",
            "class Config {} $doc = new DOMDocument(); if ($argc) { $doc = new Config(); } $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); $change = function () use (&$doc): void { $doc = new DOMDocument(); }; $doc = new Config(); $change(); $doc->loadXML('<r/>');",
            "class Config {} function change(&$value): void { $value = new DOMDocument(); } $doc = new Config(); change(value: $doc); $doc->loadXML('<r/>');",
            "class Config {} $doc = new DOMDocument(); $argc && ($doc = new Config()); $doc->loadXML('<r/>');",
            "class Config {} $doc = new DOMDocument(); match ($argc) { 0 => ($doc = new Config()), default => 1 }; $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); $alias =& $doc; $doc = new Config(); $alias = new DOMDocument(); $doc->loadXML('<r/>');",
            "class Config {} $doc = new DOMDocument(); $other = new Config(); if ($argc) { $alias =& $doc; } else { $alias =& $other; } $alias = new Config(); $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); try { $doc = new DOMDocument(); throw new Exception(); $doc = new Config(); } catch (Exception $error) { $doc->loadXML('<r/>'); }",
            "class Config {} function changeGlobal(): void { global $doc; $doc = new DOMDocument(); } $doc = new Config(); changeGlobal(); $doc->loadXML('<r/>');",
            "class Config {} $doc = new DOMDocument(); while (($doc = new Config()) && $argc) { $doc = new DOMDocument(); break; } $doc->loadXML('<r/>');",
            "class Config {} $doc = new DOMDocument(); for (; ($doc = new Config()) && $argc;) { $doc = new DOMDocument(); break; } $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); while ($argc) { while ($argc) { $doc = new DOMDocument(); break 2; } $doc = new Config(); } $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); while ($argc) { $doc->loadXML('<r/>'); while ($argc) { $doc = new DOMDocument(); continue 2; } $doc = new Config(); }",
            "class Config {} $doc = new Config(); while (($doc = new Config()) && $argc) { try { $doc = new Config(); break; } finally { $doc = new DOMDocument(); } } $doc->loadXML('<r/>');",
            "class Config {} $doc = new Config(); while ($argc) { try { while ($argc) { break; } $doc->loadXML('<r/>'); } finally { $doc = new DOMDocument(); } }",
        ] {
            assert!(program_uses_xml(&parse(&format!("<?php {source}"))), "{source}");
        }
    }
}

#[cfg(test)]
mod oracle_hash_prel_tests {
    //! Purpose:
    //! Unit tests for the hash prelude trigger: every prelude function, every
    //! `HashContext` class-name position and the `$options` forms of `hash()` and
    //! `hash_file()` are detected across `\`-qualified and mixed-case spellings, while
    //! the one-shot `hash*` builtins and non-call mentions are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_hash_surface` runs inside `inject_if_used`.

    use super::*;
    use crate::hash_prelude::*;

    /// Parses source the same way `inject_if_used` sees it: tokenize then parse,
    /// before any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// `hash_init(...)` — the only way to mint a context — is detected as a call.
    #[test]
    fn detects_hash_init_call() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php $ctx = hash_init("sha256");"#
        )));
    }

    /// `hash_update` / `hash_final` / `hash_copy` are each detected on their own,
    /// so a helper that only consumes a context passed in still pulls the prelude.
    #[test]
    fn detects_remaining_streaming_calls() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php function f($c) { hash_update($c, "x"); }"#
        )));
        assert!(program_uses_hash_surface(&parse(
            "<?php function f($c) { return hash_final($c); }"
        )));
        assert!(program_uses_hash_surface(&parse(
            "<?php function f($c) { return hash_copy($c); }"
        )));
    }

    /// A `HashContext` parameter type hint is detected as a class reference, even
    /// when the body never calls a streaming function.
    #[test]
    fn detects_class_type_hint() {
        assert!(program_uses_hash_surface(&parse(
            "<?php function f(HashContext $c): bool { return true; }"
        )));
    }

    /// An `instanceof HashContext` check is detected.
    #[test]
    fn detects_instanceof() {
        assert!(program_uses_hash_surface(&parse(
            "<?php if ($x instanceof HashContext) { echo 1; }"
        )));
    }

    /// A fully-qualified, differently-cased reference is detected on both the
    /// function side and the class side (last segment, case-insensitive).
    #[test]
    fn detects_fully_qualified_and_case_insensitive() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php $ctx = \HASH_INIT("md5");"#
        )));
        assert!(program_uses_hash_surface(&parse(
            "<?php function f(\\hashcontext $c): bool { return true; }"
        )));
    }

    /// An aliased import (`use HashContext as Ctx;`) is detected through the import
    /// name: the later `Ctx $c` carries only the alias, so without inspecting the
    /// import the program would be a false negative (no prelude injected).
    #[test]
    fn detects_aliased_use_import() {
        assert!(program_uses_hash_surface(&parse(
            "<?php use HashContext as Ctx; function f(Ctx $c): bool { return true; }"
        )));
    }

    /// A reference nested inside a call argument and a function body is detected.
    #[test]
    fn detects_nested_reference() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php function run() { return helper(hash_init("sha256")); }"#
        )));
    }

    /// The one-shot `hash*` builtins stay native: none of them injects the prelude.
    /// This is the reason the function set is matched exactly rather than by a
    /// `hash` prefix — otherwise every `hash('sha256', $s)` would bridge-link
    /// `elephc_crypto` for nothing.
    #[test]
    fn ignores_one_shot_hash_builtins() {
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash("sha256", "x");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash_hmac("sha256", "x", "k");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash_file("sha256", "a.txt");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            "<?php print_r(hash_algos());"
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php var_dump(hash_equals("a", "b"));"#
        )));
    }

    /// Mentions of the names only inside string literals and variable names do not
    /// trigger detection — the precision win over a `Debug`-string scan.
    #[test]
    fn ignores_non_call_mentions() {
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php $hashNote = "call hash_init first"; echo $hashNote;"#
        )));
    }

    /// Each function added with the rest of `ext/hash` is detected on its own.
    #[test]
    fn detects_every_prelude_function() {
        for name in HASH_PRELUDE_FUNCTIONS {
            let source = format!("<?php function f() {{ return {name}(); }}");
            assert!(program_uses_hash_surface(&parse(&source)), "{name}");
        }
        assert!(program_uses_hash_surface(&parse(
            "<?php namespace App; echo \\MD5_File('a.txt');"
        )));
    }

    /// `hash()` and `hash_file()` pull the prelude only when a call passes `$options`:
    /// a fourth argument, a named `options:` argument, or a spread.
    #[test]
    fn detects_calls_that_pass_options() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php echo hash("xxh32", "x", false, ["seed" => 7]);"#
        )));
        assert!(program_uses_hash_surface(&parse(
            r#"<?php echo hash("xxh3", "x", options: ["seed" => 7]);"#
        )));
        assert!(program_uses_hash_surface(&parse(
            r#"<?php echo \Hash_File("murmur3a", "a.txt", false, ["seed" => 7]);"#
        )));
        assert!(program_uses_hash_surface(&parse("<?php echo hash(...$arguments);")));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash("sha256", "x", binary: true);"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php echo hash_hmac("sha256", "x", "k", true);"#
        )));
    }

    /// A function import of the global `hash` or `hash_file` is a reference: the alias
    /// hides the name from the call-site test, so `h("xxh32", "x", false, [...])` would
    /// otherwise find no options helper to be sent to. Importing another one-shot
    /// builtin, a class or constant named `Hash`, or a namespaced function is not.
    #[test]
    fn detects_imports_of_hash_and_hash_file() {
        assert!(program_uses_hash_surface(&parse(
            r#"<?php namespace App; use function hash as h; echo h("xxh32", "x", false, ["seed" => 7]);"#
        )));
        assert!(program_uses_hash_surface(&parse(
            r#"<?php namespace App; use function Hash_File as hf; echo hf("md5", "a.txt", options: []);"#
        )));
        assert!(program_uses_hash_surface(&parse(
            r#"<?php namespace App; use function \hash as h; echo h("md5", "x", options: []);"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php namespace App; use function hash_hmac as hm; echo hm("sha256", "x", "k");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php use Vendor\Hash; echo Hash::of("x");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php use function Vendor\hash as h; echo h("x");"#
        )));
        assert!(!program_uses_hash_surface(&parse(
            r#"<?php use const Vendor\HASH; echo HASH;"#
        )));
    }

    /// A prelude function named by a string in a callable or probe position is a
    /// reference too; a native builtin named the same way is not.
    #[test]
    fn detects_callable_strings_and_probes() {
        assert!(program_uses_hash_surface(&parse(
            "<?php print_r(array_map('md5_file', $files));"
        )));
        assert!(program_uses_hash_surface(&parse(
            "<?php var_dump(function_exists('hash_hkdf'));"
        )));
        assert!(!program_uses_hash_surface(&parse(
            "<?php print_r(array_map('hash_algos', $unused));"
        )));
    }

    /// A program with no hashing mention at all is not detected.
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_hash_surface(&parse(
            "<?php $sum = 0; for ($i = 0; $i < 10; $i++) { $sum += $i; } echo $sum;"
        )));
    }
}

#[cfg(test)]
mod oracle_curl_prel_tests {
    //! Purpose:
    //! Unit tests for the curl AST walk: every `curl_*` call, every `Curl*`/`CURL*`
    //! class-name position, and every frozen constant prefix is detected across
    //! `\`-qualified and mixed-case spellings, while unrelated `curl`-shaped user names
    //! and non-call mentions are not.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Tests parse raw source (pre name-resolution), matching the stage at which
    //!   `program_uses_curl` runs inside `inject_if_used`.

    use super::*;
    use crate::curl_prelude::*;

    /// Parses source the same way `inject_if_used` sees it: tokenize then parse, before
    /// any name resolution.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("test source must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("test source must parse")
    }

    /// Every enumerated `curl_*` function is detected on its own, so a helper that only
    /// consumes a handle passed in still pulls the prelude.
    #[test]
    fn detects_every_enumerated_curl_function() {
        for name in CURL_FUNCTIONS {
            let source = format!("<?php function f($a, $b, $c) {{ return {name}($a, $b, $c); }}");
            assert!(
                program_uses_curl(&parse(&source)),
                "{name} must trigger curl prelude injection"
            );
        }
    }

    /// Representative multi/share functions are present in the exact surface list.
    #[test]
    fn detects_multi_and_share_functions() {
        assert!(program_uses_curl(&parse("<?php $m = curl_multi_init();")));
        assert!(program_uses_curl(&parse(
            "<?php function f($m, $h) { curl_multi_add_handle($m, $h); }"
        )));
        assert!(program_uses_curl(&parse("<?php $s = curl_share_init();")));
        assert!(program_uses_curl(&parse(
            "<?php function f($s) { return curl_share_errno($s); }"
        )));
    }

    /// Every curl class is detected in a parameter type hint, even when the body never
    /// calls a curl function.
    #[test]
    fn detects_every_class_type_hint() {
        for class in curl_classes() {
            let source = format!("<?php function f({class} $c): bool {{ return true; }}");
            assert!(
                program_uses_curl(&parse(&source)),
                "{class} must trigger curl prelude injection"
            );
        }
    }

    /// Detects a curl class named only as a nested pointer target after name resolution.
    #[test]
    fn detects_nested_pointer_class_type_hint() {
        let ast = parse("<?php function f(ptr<ptr<CurlHandle>> $p): void {} f(ptr_null());");
        assert!(program_uses_curl(&ast));
        let unrelated = parse("<?php namespace App; class CurlHandle {} function f(ptr<ptr<CurlHandle>> $p): void {}");
        assert!(!program_uses_curl(&unrelated));
    }

    /// An `instanceof CurlHandle` check is detected.
    #[test]
    fn detects_instanceof() {
        assert!(program_uses_curl(&parse(
            "<?php if ($x instanceof CurlHandle) { echo 1; }"
        )));
    }

    /// A `new CURLFile(...)` is detected at the class-name position.
    #[test]
    fn detects_new_object() {
        assert!(program_uses_curl(&parse(
            r#"<?php $f = new CURLFile("/tmp/a.txt");"#
        )));
    }

    /// A `catch (CurlHandle $e)`-shaped class-name position is detected.
    #[test]
    fn detects_catch_class_name() {
        assert!(program_uses_curl(&parse(
            "<?php try { echo 1; } catch (CurlHandle $e) { echo 2; }"
        )));
    }

    /// Each frozen constant prefix is detected on its own, so a program that only
    /// mentions `CURLOPT_URL` still injects the prelude.
    #[test]
    fn detects_constant_prefixes() {
        for constant in [
            "CURLOPT_URL",
            "CURLOPT_RETURNTRANSFER",
            "CURLINFO_HTTP_CODE",
            "CURLE_OK",
            "CURL_HTTP_VERSION_2_0",
        ] {
            let source = format!("<?php $o = {constant};");
            assert!(
                program_uses_curl(&parse(&source)),
                "{constant} must trigger curl prelude injection"
            );
        }
    }

    /// A constant used as a call argument — the way `CURLOPT_*` is actually written — is
    /// detected through the argument walk.
    #[test]
    fn detects_constant_inside_call_argument() {
        assert!(program_uses_curl(&parse(
            "<?php function f($ch) { return elephc_option($ch, CURLOPT_URL); }"
        )));
    }

    /// Fully-qualified global functions/classes remain case-insensitive, while constants
    /// retain PHP's case-sensitive spelling.
    #[test]
    fn detects_fully_qualified_and_case_insensitive() {
        assert!(program_uses_curl(&parse("<?php $ch = \\CURL_INIT();")));
        assert!(program_uses_curl(&parse(
            "<?php function f(\\curlhandle $c): bool { return true; }"
        )));
        assert!(program_uses_curl(&parse("<?php $o = \\CURLOPT_URL;")));
    }

    /// An aliased import (`use CurlHandle as Ch;`) is detected through the import name:
    /// the later `Ch $c` carries only the alias, so without inspecting the import the
    /// program would be a false negative (no prelude injected).
    #[test]
    fn detects_aliased_use_import() {
        assert!(program_uses_curl(&parse(
            "<?php use CurlHandle as Ch; function f(Ch $c): bool { return true; }"
        )));
        assert!(program_uses_curl(&parse(
            "<?php use function curl_init as ci; $ch = ci();"
        )));
    }

    /// An unqualified function call inside a namespace falls back to global curl when no
    /// local declaration or function import claims the name.
    #[test]
    fn detects_namespaced_function_fallback() {
        assert!(program_uses_curl(&parse(
            "<?php namespace App; $ch = curl_init();"
        )));
    }

    /// Fully-qualified user symbols that merely end in curl names stay in their namespace
    /// and must not opt a curl-free program into the native package.
    #[test]
    fn ignores_fully_qualified_user_symbols() {
        assert!(!program_uses_curl(&parse(
            "<?php $value = \\Some\\curl_exec($handle);"
        )));
        assert!(!program_uses_curl(&parse(
            "<?php function f(\\Acme\\CurlHandle $handle): bool { return true; }"
        )));
        assert!(!program_uses_curl(&parse(
            "<?php $option = \\Acme\\CURLOPT_URL;"
        )));
    }

    /// Namespace-local and explicitly imported user symbols take precedence over the seeded
    /// global curl fallbacks, matching the real name resolver.
    #[test]
    fn ignores_local_and_imported_user_symbols() {
        assert!(!program_uses_curl(&parse(
            "<?php namespace App; function curl_exec($handle) { return 'local'; } \
             echo curl_exec(null);"
        )));
        assert!(!program_uses_curl(&parse(
            "<?php namespace Acme { function curl_exec($handle) { return 'user'; } \
             class CurlHandle {} } namespace App { use function Acme\\curl_exec as transfer; \
             use Acme\\CurlHandle as Handle; function f(Handle $handle) { return transfer($handle); } }"
        )));
    }

    /// Global regular and extern declarations also outrank detector-only fallbacks. This
    /// keeps an explicit `extern "curl"` surface under user FFI control.
    #[test]
    fn ignores_global_user_symbols() {
        assert!(!program_uses_curl(&parse(
            "<?php function curl_exec($handle) { return 'user'; } echo curl_exec(null);"
        )));
        assert!(!program_uses_curl(&parse(
            "<?php class CurlHandle {} function f(CurlHandle $handle): bool { return true; }"
        )));
        assert!(!program_uses_curl(&parse(
            "<?php extern \"curl\" { function curl_exec(ptr $handle): int; } \
             $result = curl_exec(null);"
        )));
    }

    /// A reference nested inside a call argument and a function body is detected.
    #[test]
    fn detects_nested_reference() {
        assert!(program_uses_curl(&parse(
            r#"<?php function run() { return helper(curl_init("https://example.test")); }"#
        )));
    }

    /// A first-class callable (`curl_exec(...)`) is detected.
    #[test]
    fn detects_first_class_callable() {
        assert!(program_uses_curl(&parse(
            "<?php $f = curl_exec(...); $f($ch);"
        )));
    }

    /// User functions and constants that merely start with `curl` do NOT inject: the
    /// prelude pulls in the `elephc_curl` bridge and the managed native `curl` package,
    /// so a `curl`-shaped user name must not cost a program that link.
    #[test]
    fn ignores_curl_shaped_user_names() {
        assert!(!program_uses_curl(&parse(
            "<?php function curl_helper() { return 1; } echo curl_helper();"
        )));
        assert!(!program_uses_curl(&parse(
            "<?php $m = curl_multiplexer();"
        )));
        assert!(!program_uses_curl(&parse(
            "<?php $m = curl_multi_helper();"
        )));
        assert!(!program_uses_curl(&parse(
            "<?php $s = curl_share_cache();"
        )));
        assert!(!program_uses_curl(&parse("<?php echo curling();")));
        assert!(!program_uses_curl(&parse("<?php echo CURLY;")));
        assert!(!program_uses_curl(&parse("<?php echo curlopt_url;")));
    }

    /// Mentions of the names only inside string literals and variable names do not
    /// trigger detection — the precision win over a `Debug`-string scan.
    #[test]
    fn ignores_non_call_mentions() {
        assert!(!program_uses_curl(&parse(
            r#"<?php $curlNote = "call curl_init first"; echo $curlNote;"#
        )));
    }

    /// A program with no curl mention at all is not detected.
    #[test]
    fn ignores_unrelated_program() {
        assert!(!program_uses_curl(&parse(
            "<?php $sum = 0; for ($i = 0; $i < 10; $i++) { $sum += $i; } echo $sum;"
        )));
    }
}

#[cfg(test)]
mod oracle_testing_prelude_inventory_tests {
    use super::*;
    use crate::testing_prelude::*;
    use elephc_chopper::syntax::names::php_symbol_key;

    /// `elephc test` forces the surface through reachability via the prelude inventory:
    /// injection must record every declaration under the `testing` group so
    /// `forced_groups` can root it.
    #[test]
    fn inject_records_the_testing_prelude_group() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let program = inject_if_used(Vec::new(), true, &mut inventory);
        assert!(!program.is_empty(), "forced injection must produce the prelude");
        let group = inventory
            .groups
            .get(INVENTORY_GROUP)
            .expect("injection must record the testing prelude group");
        for class in [
            "Elephc\\Testing\\TestCase",
            "Elephc\\Testing\\Runner",
            "Elephc\\Testing\\AssertionFailedError",
            "PHPUnit\\Framework\\TestCase",
        ] {
            assert!(
                group.classes.contains(&php_symbol_key(class)),
                "{class} must be recorded in the testing group"
            );
        }
        assert!(
            group.methods.contains(&(
                php_symbol_key("Elephc\\Testing\\TestCase"),
                php_symbol_key("assertSame"),
                false
            )),
            "methods must be recorded with their class"
        );
    }

    /// A program that never references the runtime is returned untouched.
    #[test]
    fn unrelated_programs_are_not_injected() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let tokens = elephc_chopper::syntax::lexer::tokenize("<?php echo strlen('x');").expect("tokenize");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("parse");
        let injected = inject_if_used(program.clone(), false, &mut inventory);
        assert_eq!(injected.len(), program.len());
        assert!(inventory.groups.get(INVENTORY_GROUP).is_none());
    }

    /// A reference that appears only after autoloading injects the resolved prelude once; a
    /// program that already carries it is left alone.
    #[test]
    fn post_autoload_injection_fills_the_gap_once() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let tokens = elephc_chopper::syntax::lexer::tokenize(
            "<?php namespace App; final class Suite { public function run(): int { $r = new \\Elephc\\Testing\\Runner(); return $r->finish(); } }",
        )
        .expect("tokenize");
        let program = elephc_core::hooks::resolve::get()(elephc_chopper::syntax::parser::parse(&tokens).expect("parse"))
            .expect("resolve");
        let injected = inject_after_autoload(program.clone(), &mut inventory).expect("inject");
        assert!(injected.len() > program.len(), "the prelude is prepended");
        assert!(inventory.groups.contains_key(INVENTORY_GROUP));
        let again = inject_after_autoload(injected.clone(), &mut inventory).expect("inject");
        assert_eq!(again.len(), injected.len(), "a second pass adds nothing");
    }

    /// A suite that imports the runtime class gets the prelude prepended.
    #[test]
    fn referencing_programs_are_injected() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let tokens = elephc_chopper::syntax::lexer::tokenize(
            "<?php use Elephc\\Testing\\TestCase; final class T extends TestCase {}",
        )
        .expect("tokenize");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("parse");
        let injected = inject_if_used(program.clone(), false, &mut inventory);
        assert_eq!(injected.len(), program.len() + testing_declarations().len());
        assert!(inventory.groups.get(INVENTORY_GROUP).is_some());
    }
}

#[cfg(test)]
mod oracle_readline_prelude_tests {
    //! Purpose:
    //! Structural checks for the readline prelude declarations.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The public function set is compared with the shared builtin catalog, so a
    //!   contract without a prelude function (or the reverse) fails here.
    //! - The extern block is compared with the bridge's exported symbols by name.

    use super::*;
    use crate::readline_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;
    use elephc_builtin_contract::{contracts, PhpModule};

    /// The prelude declares exactly the catalogued `readline*` functions, and every
    /// other function is an `__elephc_readline_*` helper.
    #[test]
    fn declares_exactly_the_catalogued_functions() {
        let mut public: Vec<String> = readline_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name),
                _ => None,
            })
            .filter(|name| !name.starts_with("__elephc_readline_"))
            .collect();
        public.sort_unstable();
        let mut catalogued: Vec<String> = contracts()
            .iter()
            .filter(|contract| contract.module == PhpModule::Readline && !contract.internal)
            .map(|contract| contract.name.to_string())
            .collect();
        catalogued.sort_unstable();
        assert_eq!(public.len(), 13);
        assert_eq!(public, catalogued);
    }

    /// The bridge externs match its exports, all from the `elephc_readline` library.
    #[test]
    fn extern_block_matches_the_bridge_exports() {
        let mut declared: Vec<String> = readline_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::ExternFunctionDecl { name, library, .. } => {
                    assert_eq!(library.as_deref(), Some("elephc_readline"), "{name}");
                    Some(name)
                }
                _ => None,
            })
            .collect();
        declared.sort_unstable();
        let abi = include_str!("../crates/elephc-readline/src/abi.rs");
        let mut exported: Vec<String> = abi
            .lines()
            .filter_map(|line| {
                let rest = line
                    .strip_prefix("pub unsafe extern \"C\" fn ")
                    .or_else(|| line.strip_prefix("pub extern \"C\" fn "))?;
                Some(rest.split('(').next().unwrap_or(rest).to_string())
            })
            .collect();
        exported.sort_unstable();
        assert!(exported.len() >= 29, "unexpected export count {}", exported.len());
        assert_eq!(declared, exported);
    }

    /// `--with-readline` force-injects the surface for opaque dynamic eval source, and a
    /// program without the surface is left alone otherwise.
    #[test]
    fn injection_follows_use_or_force() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let untouched = inject_if_used(Vec::new(), false, &mut inventory);
        assert!(untouched.is_empty());
        let forced = inject_if_used(Vec::new(), true, &mut inventory);
        assert!(forced.iter().any(|stmt| {
            matches!(&stmt.kind, StmtKind::FunctionDecl { name, .. } if name == "readline")
        }));
    }
}

#[cfg(test)]
mod oracle_tidy_prelude_tests {
    //! Purpose:
    //! Structural checks for the tidy prelude declarations.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The source is parsed at test time; a syntax drift fails here before the
    //!   pipeline ever injects it.

    use super::*;
    use crate::tidy_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;

    /// The prelude declares the two public classes, the internal document owner, 24
    /// functions and `ob_tidyhandler`.
    #[test]
    fn declares_the_full_surface() {
        let mut classes = Vec::new();
        let mut functions = Vec::new();
        for stmt in tidy_declarations() {
            match &stmt.kind {
                StmtKind::ClassDecl { name, .. } => classes.push(name.clone()),
                StmtKind::FunctionDecl { name, .. } => functions.push(name.clone()),
                StmtKind::ExternFunctionDecl { .. } => {}
                other => panic!("unexpected tidy prelude statement {other:?}"),
            }
        }
        classes.sort();
        assert_eq!(classes, vec!["__elephc_tidy_document", "tidy", "tidyNode"]);
        assert!(functions.contains(&"tidy_parse_string".to_string()));
        assert!(functions.contains(&"tidy_get_body".to_string()));
        assert!(functions.contains(&"ob_tidyhandler".to_string()));
        let public = functions
            .iter()
            .filter(|name| name.starts_with("tidy_"))
            .count();
        assert_eq!(public, 24);
    }

    /// Every bridge entry point the prelude calls is declared in its extern block.
    #[test]
    fn extern_block_covers_every_called_helper() {
        let mut externs = 0;
        for stmt in tidy_declarations() {
            if matches!(stmt.kind, StmtKind::ExternFunctionDecl { .. }) {
                externs += 1;
            }
        }
        assert!(externs >= 50, "unexpected extern count {externs}");
    }

    /// `--with-tidy` force-injects the surface for opaque dynamic eval source.
    #[test]
    fn forced_injection_keeps_the_whole_surface() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let injected = inject_if_used(
            Vec::new(),
            true,
            "",
            "",
            false,
            &mut inventory,
        );
        assert!(injected
            .iter()
            .any(|stmt| matches!(&stmt.kind, StmtKind::ClassDecl { name, .. } if name == "tidy")));
        assert!(injected.iter().any(|stmt| {
            matches!(&stmt.kind, StmtKind::FunctionDecl { name, .. } if name == "tidy_parse_string")
        }));
    }

    /// `tidyNode` is final and its constructor is private.
    #[test]
    fn tidy_node_is_final_with_a_private_constructor() {
        let class = tidy_declarations()
            .into_iter()
            .find(|stmt| matches!(&stmt.kind, StmtKind::ClassDecl { name, .. } if name == "tidyNode"))
            .expect("tidyNode must be declared");
        let StmtKind::ClassDecl {
            methods, is_final, ..
        } = &class.kind
        else {
            unreachable!("filtered above");
        };
        assert!(*is_final);
        let ctor = methods
            .iter()
            .find(|method| method.name == "__construct")
            .expect("tidyNode must declare a constructor");
        assert_eq!(ctor.visibility, elephc_chopper::syntax::parser::ast::Visibility::Private);
    }
}

#[cfg(test)]
mod oracle_ftp_prelude_tests {
    //! Purpose:
    //! Structural checks for the ftp prelude declarations.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The public function set is compared with the shared builtin catalog, so a
    //!   contract without a prelude function (or the reverse) fails here.
    //! - The extern block is compared with the bridge's exported symbols by name.

    use super::*;
    use crate::ftp_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;
    use elephc_builtin_contract::{contracts, PhpModule};

    /// The top-level function names the prelude declares.
    fn declared_functions() -> Vec<String> {
        ftp_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    }

    /// The prelude declares exactly the catalogued `ftp_*` functions, and every other
    /// function is an `__elephc_ftp_*` helper.
    #[test]
    fn declares_exactly_the_catalogued_functions() {
        let declared = declared_functions();
        let mut public: Vec<&str> = declared
            .iter()
            .map(String::as_str)
            .filter(|name| !name.starts_with("__elephc_ftp_"))
            .collect();
        public.sort_unstable();
        let mut catalogued: Vec<&str> = contracts()
            .iter()
            .filter(|contract| contract.module == PhpModule::Ftp && !contract.internal)
            .map(|contract| contract.name)
            .collect();
        catalogued.sort_unstable();
        assert_eq!(public.len(), 36);
        assert_eq!(public, catalogued);
    }

    /// The surface has the session owner at the top level and `FTP\Connection` inside
    /// its namespace block, both final.
    #[test]
    fn declares_the_connection_class_in_its_namespace() {
        let declarations = ftp_declarations();
        let owner_is_final = declarations.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StmtKind::ClassDecl { name, is_final: true, .. } if name == "__elephc_ftp_session"
            )
        });
        assert!(owner_is_final, "the session owner must be a final top-level class");
        let namespaced: Vec<&Stmt> = declarations
            .iter()
            .filter_map(|stmt| match &stmt.kind {
                StmtKind::NamespaceBlock { name: Some(name), body } if name.as_str() == "FTP" => {
                    Some(body)
                }
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(namespaced.len(), 1);
        let StmtKind::ClassDecl {
            name,
            is_final,
            methods,
            ..
        } = &namespaced[0].kind
        else {
            panic!("namespace FTP must hold a class");
        };
        assert_eq!(name, "Connection");
        assert!(*is_final);
        assert!(methods.iter().any(|method| method.name == "__construct"));
        assert_ne!(namespaced[0].span.line, 0, "the class needs a synthetic span");
    }

    /// The bridge externs match its exports and stream helpers use the compiler runtime.
    #[test]
    fn extern_block_matches_the_bridge_exports() {
        let mut declared: Vec<String> = ftp_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::ExternFunctionDecl { name, library, .. } => {
                    if matches!(
                        name.as_str(),
                        "elephc_stream_path_has_user_wrapper" | "elephc_runtime_has_warning_handler"
                    ) {
                        assert!(library.is_none());
                        return None;
                    }
                    assert_eq!(library.as_deref(), Some("elephc_ftp"), "{name}");
                    Some(name)
                }
                _ => None,
            })
            .collect();
        declared.sort_unstable();
        let abi = include_str!("../crates/elephc-ftp/src/abi.rs");
        let mut exported: Vec<String> = abi
            .lines()
            .filter_map(|line| {
                let rest = line
                    .strip_prefix("pub unsafe extern \"C\" fn ")
                    .or_else(|| line.strip_prefix("pub extern \"C\" fn "))?;
                Some(rest.split('(').next().unwrap_or(rest).to_string())
            })
            .collect();
        exported.sort_unstable();
        assert!(exported.len() >= 40, "unexpected export count {}", exported.len());
        assert_eq!(declared, exported);
    }

    /// `--with-ftp` force-injects the surface for opaque dynamic eval source, and a
    /// program without the surface is left alone otherwise.
    #[test]
    fn injection_follows_use_or_force() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let untouched = inject_if_used(Vec::new(), false, &mut inventory);
        assert!(untouched.is_empty());
        let forced = inject_if_used(Vec::new(), true, &mut inventory);
        assert!(forced.iter().any(|stmt| {
            matches!(&stmt.kind, StmtKind::FunctionDecl { name, .. } if name == "ftp_connect")
        }));
        assert!(forced
            .iter()
            .any(|stmt| matches!(&stmt.kind, StmtKind::NamespaceBlock { .. })));
    }
}

#[cfg(test)]
mod oracle_xml_prelude_inventory_tests {
    use super::*;
    use crate::xml_prelude::*;
    use elephc_chopper::syntax::names::php_symbol_key;

    /// `--with-xml` forces the surface through reachability via the prelude inventory:
    /// injection must record every declaration under the "xml" group so `forced_groups`
    /// can root it.
    #[test]
    fn inject_records_the_xml_prelude_group() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let program = inject_if_used(Vec::new(), true, &mut inventory);
        assert!(!program.is_empty(), "forced injection must produce the prelude");
        let group = inventory
            .groups
            .get("xml")
            .expect("injection must record the xml prelude group");
        for class in ["XMLParser", "XMLWriter"] {
            assert!(
                group.classes.contains(&php_symbol_key(class)),
                "{class} must be recorded in the xml group"
            );
        }
        for function in ["xml_parser_create", "xmlwriter_open_memory", "__elephc_xml_struct_values"] {
            assert!(
                group.functions.contains(&php_symbol_key(function)),
                "{function} must be recorded in the xml group"
            );
        }
    }

    /// A program that never references the surface is returned untouched.
    #[test]
    fn unrelated_programs_are_not_injected() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let tokens = elephc_chopper::syntax::lexer::tokenize("<?php echo strlen('x');").expect("tokenize");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("parse");
        let injected = inject_if_used(program.clone(), false, &mut inventory);
        assert_eq!(injected.len(), program.len());
        assert!(inventory.groups.get("xml").is_none());
    }
}

#[cfg(test)]
mod oracle_mysqli_prelude_inventory_tests {
    use super::*;
    use crate::mysqli_prelude::*;
    use elephc_chopper::syntax::names::php_symbol_key;

    /// `--with-mysqli` forces the surface through reachability via the prelude
    /// inventory: injection must record every mysqli declaration under the
    /// "mysqli" group so `forced_groups` can root it (same contract as PDO —
    /// without this, a program whose only trace is `extension_loaded('mysqli')`
    /// gets the whole surface dead-code-eliminated).
    #[test]
    fn inject_records_the_mysqli_prelude_group() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let program =
            inject_if_used(Vec::new(), true, PhpVersion::default(), &mut inventory);
        assert!(!program.is_empty(), "forced injection must produce the prelude");
        let group = inventory
            .groups
            .get("mysqli")
            .expect("injection must record the mysqli prelude group");
        for class in ["mysqli", "mysqli_stmt", "mysqli_result", "mysqli_sql_exception"] {
            assert!(
                group.classes.contains(&php_symbol_key(class)),
                "mysqli group missing class {class}"
            );
        }
        for function in ["mysqli_connect", "mysqli_query", "mysqli_stmt_bind_param"] {
            assert!(
                group.functions.contains(&php_symbol_key(function)),
                "mysqli group missing function {function}"
            );
        }
        assert!(
            group.methods.iter().any(|(class, method, _)| {
                class == &php_symbol_key("mysqli")
                    && method == &php_symbol_key("real_connect")
            }),
            "mysqli group missing method mysqli::real_connect"
        );
    }

    /// The inventory group must be identical whichever way the surface is
    /// produced: recording the BUILT program yields the same classes, functions
    /// and methods as recording the PARSED PHP did before the migration, for
    /// every profile (the gated members included).
    #[test]
    fn built_and_parsed_programs_record_the_same_inventory() {
        for version in PhpVersion::ALL {
            let mut from_built = elephc_core::prelude_inventory::PreludeInventory::new();
            from_built.record_program("mysqli", &build::mysqli_declarations(version));
            let mut from_parsed = elephc_core::prelude_inventory::PreludeInventory::new();
            from_parsed.record_program("mysqli", &parsed_prelude_for_version(version));
            let built = &from_built.groups["mysqli"];
            let parsed = &from_parsed.groups["mysqli"];
            assert_eq!(built.classes, parsed.classes, "PHP {version}: classes");
            assert_eq!(built.functions, parsed.functions, "PHP {version}: functions");
            assert_eq!(built.methods, parsed.methods, "PHP {version}: methods");
        }
    }
}

#[cfg(test)]
mod oracle_pgsql_prelude_tests {
    use super::*;
    use crate::pgsql_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;
    use elephc_core::php_version::PhpVersion;
    use std::collections::BTreeSet;

    /// Every published pgsql function, including legacy spellings, has one PHP implementation.
    #[test]
    fn pgsql_profile_catalog_matches_injected_functions() {
        for profile in PhpVersion::ALL {
            let declarations = build::declarations(profile);
            let actual: Vec<_> = declarations
                .iter()
                .filter_map(|stmt| match &stmt.kind {
                    StmtKind::FunctionDecl { name, .. } if name.starts_with("pg_") => {
                        Some(name.as_str())
                    }
                    _ => None,
                })
                .collect();
            let unique: BTreeSet<_> = actual.iter().copied().collect();
            assert_eq!(
                unique.len(),
                actual.len(),
                "duplicate pgsql declaration for {profile:?}"
            );
            let expected: BTreeSet<_> = elephc_builtin_contract::contracts()
                .iter()
                .filter(|contract| {
                    contract.module == elephc_builtin_contract::PhpModule::Pgsql
                        && contract.since.is_none_or(|since| since <= profile)
                })
                .map(|contract| contract.name)
                .collect();
            assert_eq!(unique, expected, "pgsql declarations for {profile:?}");
        }
    }

    /// Detection distinguishes explicit reflection and calls from ordinary PDO use.
    #[test]
    fn pgsql_literal_probes_and_pdo_are_distinct() {
        for (source, expected) in [
            ("<?php pg_query($db, 'SELECT 1');", (true, false)),
            ("<?php new ReflectionFunction('pg_query');", (true, true)),
            ("<?php get_extension_funcs('pgsql');", (true, true)),
            ("<?php new PDO('pgsql:dbname=test');", (false, false)),
            ("<?php echo 'pg_query';", (false, false)),
            ("<?php ini_get('pgsql.max_links');", (true, false)),
            ("<?php ini_get_all('pgsql');", (true, false)),
        ] {
            let tokens = elephc_chopper::syntax::lexer::tokenize(source).unwrap();
            let program = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
            assert_eq!(usage_flags(&program), expected, "{source}");
        }
    }
}

#[cfg(test)]
mod oracle_sodium_prelude_tests {
    use super::*;
    use crate::sodium_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;

    /// Verifies the synthetic surface declares the exception and every helper.
    #[test]
    fn declarations_cover_the_whole_surface() {
        let program = declarations();
        let mut classes = Vec::new();
        let mut functions = std::collections::HashSet::new();
        for statement in &program {
            match &statement.kind {
                StmtKind::ClassDecl { name, .. } => classes.push(name.as_str()),
                StmtKind::FunctionDecl { name, .. } => {
                    functions.insert(name.as_str());
                }
                _ => {}
            }
        }
        assert!(classes.contains(&"SodiumException"));
        for name in elephc_builtin_contract::SODIUM_FUNCTIONS {
            let helper = format!("__elephc_sodium_{}", name.trim_start_matches("sodium_"));
            assert!(functions.contains(helper.as_str()), "missing {helper}");
        }
    }

    /// Verifies the detector recognizes calls and the exception class.
    #[test]
    fn detector_matches_calls_and_the_class() {
        assert!(uses("<?php echo sodium_bin2hex('x');"));
        assert!(uses("<?php echo \\sodium_bin2hex('x');"));
        assert!(uses("<?php echo \\App\\sodium_bin2hex('x');"));
        assert!(uses("<?php try {} catch (SodiumException $e) {}"));
        assert!(uses("<?php $x = new \\SodiumException('x');"));
    }

    /// Verifies indirect callables and integer Argon2 selectors inject the same surface.
    #[test]
    fn detector_matches_indirect_callables_and_argon2_selectors() {
        assert!(uses("<?php $f = 'sodium_memzero'; $z = 'x'; $f($z);"));
        assert!(uses(
            "<?php function apply(callable $c) { $c('x'); } apply('sodium_bin2hex');"
        ));
        assert!(uses("<?php echo password_hash('x', 2, ['time_cost' => 1]);"));
        assert!(uses("<?php echo password_hash('x', 3, ['time_cost' => 1]);"));
    }

    /// Verifies unrelated names do not pull the prelude or the bridge in.
    #[test]
    fn detector_rejects_unrelated_programs() {
        assert!(!uses("<?php echo sodium_chloride();"));
        assert!(!uses("<?php function sodium_helper(): int { return 1; } echo sodium_helper();"));
        assert!(!uses("<?php echo 1 + 2;"));
        assert!(!uses("<?php echo 'sodium_memzero';"));
        assert!(!uses("<?php $f = 'sodium_chloride'; $f();"));
        assert!(!uses("<?php echo 'argon2i';"));
    }

    /// Parses one fixture and asks the real detector.
    fn uses(source: &str) -> bool {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture tokenizes");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("fixture parses");
        detect::program_uses_sodium(&program)
    }
}

#[cfg(test)]
mod oracle_synthetic_class_tests {
    use super::*;
    use crate::synthetic_class::*;

    /// Parses PHP the way a prelude used to be parsed.
    fn parse_php(source: &str) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        elephc_chopper::syntax::parser::parse_internal(&tokens).expect("fixture must parse")
    }

    /// An expression-call callee and its arguments are both uses of the enclosed variables.
    #[test]
    fn expression_calls_count_callee_and_arguments_as_reads() {
        let body = vec![s_return(e_expr_call(
            e_var("callable"),
            vec![e_var("value")],
        ))];
        let params = vec![
            ("callable".to_string(), None, None, false),
            ("value".to_string(), Some(TypeExpr::Int), None, false),
        ];
        assert!(unread_params(&params, &body).is_empty());
    }

    /// The builders must emit the SAME nodes the parser emits for the equivalent PHP.
    ///
    /// This is the property that makes a conversion a delivery-mechanism change rather than a
    /// semantic one, and it is not obvious: statement-position assignment parses to
    /// `StmtKind::Assign` rather than `ExprStmt(ExprKind::Assignment)`, and `array` parses to
    /// `TypeExpr::Named("array")` rather than `TypeExpr::Array`. Comparing against a real parse
    /// is what catches a builder that picks the other shape.
    #[test]
    fn parser_agreement() {
        let parsed = parse_php(
            r#"<?php
final class Widget {
    public string $label = '';
    public mixed $slot = null;

    private function __construct() {}

    public static function make(string $label, mixed $slot): Widget {
        $w = new self();
        $w->label = $label;
        $w->slot = $slot;
        return $w;
    }

    public function describe(): array {
        return ['label' => $this->label];
    }
}

function widget_make(string $label, mixed $slot): Widget {
    return Widget::make($label, $slot);
}
"#,
        );

        let built = internal_declarations(|| {
            vec![
                class("Widget")
                    .final_()
                    .prop("label", TypeExpr::Str, Some(e_str("")))
                    .prop("slot", t_mixed(), Some(e_null()))
                    .method(method("__construct").private())
                    .method(
                        method("make")
                            .static_()
                            .param("label", TypeExpr::Str)
                            .param("slot", t_mixed())
                            .returns(t_class("Widget"))
                            .body(vec![
                                s_assign("w", e_new_self(vec![])),
                                s_prop_assign(e_var("w"), "label", e_var("label")),
                                s_prop_assign(e_var("w"), "slot", e_var("slot")),
                                s_return(e_var("w")),
                            ]),
                    )
                    .method(
                        method("describe")
                            .returns(t_array())
                            .returning(e_array_assoc(vec![(
                                e_str("label"),
                                e_this_prop("label"),
                            )])),
                    )
                    .build(),
                function("widget_make")
                    .param("label", TypeExpr::Str)
                    .param("slot", t_mixed())
                    .returns(t_class("Widget"))
                    .returning(e_static_call(
                        "Widget",
                        "make",
                        vec![e_var("label"), e_var("slot")],
                    ))
                    .build(),
            ]
        });

        assert_eq!(built.len(), parsed.len());
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            assert_eq!(
                format!("{:?}", strip_spans(built_stmt)),
                format!("{:?}", strip_spans(parsed_stmt)),
            );
        }
    }

    /// The same agreement for extern declarations, constant references, method calls and a
    /// function with no declared return type — the vocabulary the bridge-backed preludes use.
    ///
    /// Two shapes here are not guessable and are the reason this test exists:
    /// - `extern "lib" { … }` has no node of its own. It parses to one `ExternFunctionDecl`
    ///   per function, each carrying the library, so a builder that invented a block node
    ///   would produce an AST no parse can yield.
    /// - NOT EVERY CONSTANT IS A `ConstRef`. `PHP_INT_MIN`/`PHP_INT_MAX` are dedicated LEXER
    ///   tokens (`lexer/literals/identifiers.rs`) folded to integer literals before the parser
    ///   ever sees a name, while `STDERR`/`PHP_OS` do reach it as `ConstRef`. Writing
    ///   `e_const("PHP_INT_MIN")` builds a node the PHP form never produced.
    #[test]
    fn parser_agreement_extern_and_constants() {
        let parsed = parse_php(
            r#"<?php

extern "elephc_demo" {
    function elephc_demo_load(string $zone): string;
    function elephc_demo_reset(): void;
}

function demo_location_get(DemoZone $object) {
    return $object->getLocation();
}

function demo_window(DemoZone $object, int $begin = PHP_INT_MIN, int $end = PHP_INT_MAX) {
    return $object->getWindow($begin, $end);
}

function demo_complain(string $message): void {
    fwrite(STDERR, $message);
}
"#,
        );

        let built = internal_declarations(|| {
            vec![
                extern_fn("elephc_demo_load", "elephc_demo")
                    .param("zone", CType::Str)
                    .returns(CType::Str)
                    .build(),
                extern_fn("elephc_demo_reset", "elephc_demo")
                    .returns(CType::Void)
                    .build(),
                function("demo_location_get")
                    .param("object", t_class("DemoZone"))
                    .returning(e_method_call(e_var("object"), "getLocation", vec![]))
                    .build(),
                function("demo_window")
                    .param("object", t_class("DemoZone"))
                    .param_default("begin", TypeExpr::Int, e_int(i64::MIN))
                    .param_default("end", TypeExpr::Int, e_int(i64::MAX))
                    .returning(e_method_call(
                        e_var("object"),
                        "getWindow",
                        vec![e_var("begin"), e_var("end")],
                    ))
                    .build(),
                function("demo_complain")
                    .param("message", TypeExpr::Str)
                    .returns(TypeExpr::Void)
                    .body(vec![s_expr(e_call(
                        "fwrite",
                        vec![e_const("STDERR"), e_var("message")],
                    ))])
                    .build(),
            ]
        });

        assert_eq!(built.len(), parsed.len());
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            assert_eq!(
                format!("{:?}", strip_spans(built_stmt)),
                format!("{:?}", strip_spans(parsed_stmt)),
            );
        }
    }

    /// The same agreement for control flow and the full expression vocabulary — what the
    /// algorithmic prelude bodies (`var_export`, the image helpers) are actually made of.
    ///
    /// The shape worth pinning here is INTERPOLATION. `"%.{$p}e"` has no AST node: the lexer
    /// resolves it into an ordinary concatenation token stream, so it must be built as
    /// `'%.' . $p . 'e'`, folded left-to-right. Building anything else silently diverges from
    /// every PHP prelude that used a double-quoted string.
    #[test]
    fn parser_agreement_control_flow_and_operators() {
        let parsed = parse_php(
            r#"<?php
function demo_render(mixed $value, int $indent): string {
    $out = '';
    for ($p = 0; $p <= 16; $p++) {
        $out = sprintf("%.{$p}e", $value);
        if ((float) $out === $value) {
            break;
        }
    }
    if (is_array($value)) {
        $pad = str_repeat(' ', $indent);
        foreach ($value as $k => $v) {
            $out = $out . $pad . $k . $v;
        }
    } elseif (is_string($value)) {
        $out = ($value[0] === '-') ? '-' : '+';
    } else {
        $out = (string) $value;
    }
    echo $out;
    return $out;
}
"#,
        );

        let built = internal_declarations(|| {
            vec![function("demo_render")
                .param("value", t_mixed())
                .param("indent", TypeExpr::Int)
                .returns(TypeExpr::Str)
                .body(vec![
                    s_assign("out", e_str("")),
                    s_for(
                        Some(s_assign("p", e_int(0))),
                        Some(e_binop(e_var("p"), BinOp::LtEq, e_int(16))),
                        Some(s_expr(e_post_inc("p"))),
                        vec![
                            s_assign(
                                "out",
                                e_call(
                                    "sprintf",
                                    vec![
                                        e_concat_all(vec![e_str("%."), e_var("p"), e_str("e")]),
                                        e_var("value"),
                                    ],
                                ),
                            ),
                            s_if(
                                e_binop(
                                    e_cast(CastType::Float, e_var("out")),
                                    BinOp::StrictEq,
                                    e_var("value"),
                                ),
                                vec![s_break(1)],
                                vec![],
                                None,
                            ),
                        ],
                    ),
                    s_if(
                        e_call("is_array", vec![e_var("value")]),
                        vec![
                            s_assign("pad", e_call("str_repeat", vec![e_str(" "), e_var("indent")])),
                            s_foreach(
                                e_var("value"),
                                Some("k"),
                                "v",
                                vec![s_assign(
                                    "out",
                                    e_concat_all(vec![
                                        e_var("out"),
                                        e_var("pad"),
                                        e_var("k"),
                                        e_var("v"),
                                    ]),
                                )],
                            ),
                        ],
                        vec![(
                            e_call("is_string", vec![e_var("value")]),
                            vec![s_assign(
                                "out",
                                e_ternary(
                                    e_binop(
                                        e_index(e_var("value"), e_int(0)),
                                        BinOp::StrictEq,
                                        e_str("-"),
                                    ),
                                    e_str("-"),
                                    e_str("+"),
                                ),
                            )],
                        )],
                        Some(vec![s_assign(
                            "out",
                            e_cast(CastType::String, e_var("value")),
                        )]),
                    ),
                    s_echo(e_var("out")),
                    s_return(e_var("out")),
                ])
                .build()]
        });

        assert_eq!(built.len(), parsed.len());
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            assert_eq!(
                format!("{:?}", strip_spans(built_stmt)),
                format!("{:?}", strip_spans(parsed_stmt)),
            );
        }
    }

    /// Two shapes that look identical in PHP source but are DIFFERENT trees.
    ///
    /// - `else if` (two words) nests an `if` inside the `else` body; `elseif` (one word) fills
    ///   `elseif_clauses`. Transcribing one as the other builds an AST the source never
    ///   produced.
    /// - A negative literal is `Negate(IntLiteral(3))`, not `IntLiteral(-3)`. The parser does
    ///   not fold the sign in, so `e_int(-3)` diverges from every PHP prelude that wrote `-3`.
    ///
    /// Both were caught by an oracle while converting `var_export_prelude`, whose float layout
    /// cascade uses `else if` and compares against `-3`.
    #[test]
    fn parser_agreement_else_if_chain_and_negative_literals() {
        let parsed = parse_php(
            r#"<?php
function two_word(int $n): string {
    if ($n < -3) {
        return 'low';
    } else if ($n > 17) {
        return 'high';
    } else {
        return 'mid';
    }
}
function one_word(int $n): string {
    if ($n < -3) {
        return 'low';
    } elseif ($n > 17) {
        return 'high';
    } else {
        return 'mid';
    }
}
"#,
        );

        let built = internal_declarations(|| {
            vec![
                function("two_word")
                    .param("n", TypeExpr::Int)
                    .returns(TypeExpr::Str)
                    .body(vec![s_else_if(
                        vec![
                            (
                                e_binop(e_var("n"), BinOp::Lt, e_neg(e_int(3))),
                                vec![s_return(e_str("low"))],
                            ),
                            (
                                e_binop(e_var("n"), BinOp::Gt, e_int(17)),
                                vec![s_return(e_str("high"))],
                            ),
                        ],
                        Some(vec![s_return(e_str("mid"))]),
                    )])
                    .build(),
                function("one_word")
                    .param("n", TypeExpr::Int)
                    .returns(TypeExpr::Str)
                    .body(vec![s_if(
                        e_binop(e_var("n"), BinOp::Lt, e_neg(e_int(3))),
                        vec![s_return(e_str("low"))],
                        vec![(
                            e_binop(e_var("n"), BinOp::Gt, e_int(17)),
                            vec![s_return(e_str("high"))],
                        )],
                        Some(vec![s_return(e_str("mid"))]),
                    )])
                    .build(),
            ]
        });

        assert_eq!(built.len(), parsed.len());
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            assert_eq!(
                format!("{:?}", strip_spans(built_stmt)),
                format!("{:?}", strip_spans(parsed_stmt)),
            );
        }

        // And the two forms really are different trees, so the distinction is not cosmetic.
        assert_ne!(
            format!("{:?}", strip_spans(&built[0])).replace("two_word", "f"),
            format!("{:?}", strip_spans(&built[1])).replace("one_word", "f"),
        );
    }

    /// The vocabulary the `--web` and OPcache preludes added: an INTERFACE (bodiless signatures),
    /// STATIC class properties and their `Class::$p` access, a function-local `static`, a
    /// `do`/`while`, a VARIADIC tail, and the `ptr` type.
    ///
    /// Each of these is a shape a hand-written builder would plausibly get wrong in a way nothing
    /// else notices: an interface method with `has_body: true` and an empty body type-checks
    /// differently from a signature, a `static` property read through `$this->` is a different
    /// node from `Class::$p`, and a dropped variadic tail silently changes an arity.
    #[test]
    fn parser_agreement_interfaces_statics_and_variadics() {
        let parsed = parse_php(
            r#"<?php
interface Sink {
    public function open(string $path, int $mode): bool;
    public function close(): bool;
}
class Registry {
    public static ?Sink $sink = null;
    public static int $count = 0;
    public function attach(Sink $sink): void {
        Registry::$sink = $sink;
        Registry::$count = 1;
    }
}
function tally(mixed ...$values): int {
    static $seen = 0;
    $i = 0;
    do {
        $seen = $seen + 1;
        $i = $i + 1;
    } while ($i < 3);
    if (Registry::$count === 0) { return 0; }
    return $seen;
}
function stage(string $data): ptr {
    return __elephc_stage($data);
}
"#,
        );

        let built = internal_declarations(|| {
            vec![
                interface("Sink")
                    .method(
                        method("open")
                            .param("path", TypeExpr::Str)
                            .param("mode", TypeExpr::Int)
                            .returns(TypeExpr::Bool),
                    )
                    .method(method("close").returns(TypeExpr::Bool))
                    .build(),
                class("Registry")
                    .static_prop("sink", t_nullable(t_class("Sink")), Some(e_null()))
                    .static_prop("count", TypeExpr::Int, Some(e_int(0)))
                    .method(
                        method("attach")
                            .param("sink", t_class("Sink"))
                            .returns(TypeExpr::Void)
                            .body(vec![
                                s_static_prop_assign("Registry", "sink", e_var("sink")),
                                s_static_prop_assign("Registry", "count", e_int(1)),
                            ]),
                    )
                    .build(),
                function("tally")
                    .variadic("values", Some(t_mixed()))
                    .returns(TypeExpr::Int)
                    .body(vec![
                        s_static("seen", e_int(0)),
                        s_assign("i", e_int(0)),
                        s_do_while(
                            vec![
                                s_assign("seen", e_binop(e_var("seen"), BinOp::Add, e_int(1))),
                                s_assign("i", e_binop(e_var("i"), BinOp::Add, e_int(1))),
                            ],
                            e_binop(e_var("i"), BinOp::Lt, e_int(3)),
                        ),
                        s_if(
                            e_binop(
                                e_static_prop("Registry", "count"),
                                BinOp::StrictEq,
                                e_int(0),
                            ),
                            vec![s_return(e_int(0))],
                            vec![],
                            None,
                        ),
                        s_return(e_var("seen")),
                    ])
                    .build(),
                function("stage")
                    .param("data", TypeExpr::Str)
                    .returns(t_ptr())
                    .returning(e_call("__elephc_stage", vec![e_var("data")]))
                    .build(),
            ]
        });

        assert_eq!(built.len(), parsed.len());
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            assert_eq!(
                format!("{:?}", strip_spans(built_stmt)),
                format!("{:?}", strip_spans(parsed_stmt)),
            );
        }
    }

    /// The vocabulary the mysqli prelude added: a BY-REFERENCE variadic tail
    /// (`mixed &...$vars`, on a method and on a free function) and a parameter the PHP body
    /// leaves unread on purpose (`store_result(int $mode = 0)`), which `keep_unread_params`
    /// must reproduce WITHOUT the synthesized `$_unused = $mode;` — the parse has no such
    /// statement, and a parity oracle would report the extra one.
    #[test]
    fn parser_agreement_by_ref_variadics_and_kept_unread_params() {
        let parsed = parse_php(
            r#"<?php
class Binder {
    public function bind(string $types, mixed &...$vars): bool {
        $_values = [];
        $_given = count($vars);
        for ($_i = 0; $_i < $_given; $_i++) {
            $_values[] = $vars[$_i];
        }
        return count($_values) == strlen($types);
    }
    public function store_result(int $mode = 0): bool {
        return true;
    }
}
function bind_all(mixed $binder, string $types, mixed &...$vars): bool {
    return $binder->bind($types, $vars);
}
function ignore_mode(int $mode = 0): bool {
    return true;
}
"#,
        );

        let built = internal_declarations(|| {
            vec![
                class("Binder")
                    .method(
                        method("bind")
                            .param("types", TypeExpr::Str)
                            .variadic_by_ref("vars", Some(t_mixed()))
                            .returns(TypeExpr::Bool)
                            .body(vec![
                                s_assign("_values", e_array(vec![])),
                                s_assign("_given", e_call("count", vec![e_var("vars")])),
                                s_for(
                                    Some(s_assign("_i", e_int(0))),
                                    Some(e_binop(e_var("_i"), BinOp::Lt, e_var("_given"))),
                                    Some(s_expr(e_post_inc("_i"))),
                                    vec![s_array_push(
                                        "_values",
                                        e_index(e_var("vars"), e_var("_i")),
                                    )],
                                ),
                                s_return(e_binop(
                                    e_call("count", vec![e_var("_values")]),
                                    BinOp::Eq,
                                    e_call("strlen", vec![e_var("types")]),
                                )),
                            ]),
                    )
                    .method(
                        method("store_result")
                            .param_default("mode", TypeExpr::Int, e_int(0))
                            .keep_unread_params()
                            .returns(TypeExpr::Bool)
                            .returning(e_bool(true)),
                    )
                    .build(),
                function("bind_all")
                    .param("binder", t_mixed())
                    .param("types", TypeExpr::Str)
                    .variadic_by_ref("vars", Some(t_mixed()))
                    .returns(TypeExpr::Bool)
                    .returning(e_method_call(
                        e_var("binder"),
                        "bind",
                        vec![e_var("types"), e_var("vars")],
                    ))
                    .build(),
                function("ignore_mode")
                    .param_default("mode", TypeExpr::Int, e_int(0))
                    .keep_unread_params()
                    .returns(TypeExpr::Bool)
                    .returning(e_bool(true))
                    .build(),
            ]
        });

        assert_eq!(built.len(), parsed.len());
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            assert_eq!(
                format!("{:?}", strip_spans(built_stmt)),
                format!("{:?}", strip_spans(parsed_stmt)),
            );
        }
        // And the opt-out is exactly that — without it the same method still consumes.
        let consuming = method("store_result")
            .param_default("mode", TypeExpr::Int, e_int(0))
            .returns(TypeExpr::Bool)
            .returning(e_bool(true))
            .build();
        assert!(matches!(
            &consuming.body[0].kind,
            StmtKind::Assign { name, .. } if name == "_unused"
        ));
    }

    /// Renders a statement without its spans so a synthetic node (`node_span()`) and a parsed
    /// node (real line/column) compare on structure alone.
    ///
    /// `PartialEq` on `Stmt` already ignores spans, but it also ignores method PARAMS, RETURN
    /// TYPES and BODIES — the very things a prelude conversion must not drift on — so the
    /// comparison is done on a span-free debug rendering instead.
    fn strip_spans(stmt: &Stmt) -> String {
        let rendered = format!("{:?}", stmt);
        let mut cleaned = String::with_capacity(rendered.len());
        let mut rest = rendered.as_str();
        while let Some(at) = rest.find("Span {") {
            cleaned.push_str(&rest[..at]);
            cleaned.push_str("Span");
            let after = &rest[at..];
            let close = after.find('}').map(|end| end + 1).unwrap_or(after.len());
            rest = &after[close..];
        }
        cleaned.push_str(rest);
        cleaned
    }

    /// An unread parameter must be consumed, or the injection warns on every compile.
    #[test]
    fn unread_parameters_are_consumed() {
        let built = function("f")
            .param("used", TypeExpr::Str)
            .param("ignored", TypeExpr::Int)
            .returns(TypeExpr::Str)
            .returning(e_var("used"))
            .build();

        let StmtKind::FunctionDecl { body, .. } = &built.kind else {
            panic!("expected a function declaration");
        };
        assert_eq!(
            body.len(),
            2,
            "the unread parameter should have gained a consumption statement"
        );
        assert!(matches!(
            &body[0].kind,
            StmtKind::Assign { name, .. } if name == "_unused"
        ));
        assert!(reads_of(body).iter().any(|name| name == "ignored"));
    }

    /// Several unread parameters collapse into one `$_unused = [$a, $b];`.
    #[test]
    fn several_unread_parameters_share_one_consumption() {
        let built = method("m")
            .param("a", TypeExpr::Int)
            .param("b", TypeExpr::Int)
            .build();

        assert_eq!(built.body.len(), 1);
        let StmtKind::Assign { name, value } = &built.body[0].kind else {
            panic!("expected an assignment");
        };
        assert_eq!(name, "_unused");
        assert!(matches!(&value.kind, ExprKind::ArrayLiteral(items) if items.len() == 2));
    }

    /// A parameter read from inside a nested body still counts as read.
    #[test]
    fn reads_reach_into_call_arguments() {
        let built = function("f")
            .param("value", t_mixed())
            .returning(e_call("strlen", vec![e_var("value")]))
            .build();

        let StmtKind::FunctionDecl { body, .. } = &built.kind else {
            panic!("expected a function declaration");
        };
        assert_eq!(body.len(), 1, "a read parameter needs no consumption");
    }

    /// Match subjects, labels, results and defaults all contribute reads and audited calls.
    #[test]
    fn match_operands_are_visible_to_prelude_scans() {
        let names = ["subject", "first", "second", "result", "fallback"];
        let operand = |name: &str| e_call(name, vec![e_var(name)]);
        let mut declaration = function("choose");
        for name in names {
            declaration = declaration.param(name, t_mixed());
        }
        let built = declaration.returning(e_match(
            operand("subject"),
            vec![(vec![operand("first"), operand("second")], operand("result"))],
            Some(operand("fallback")),
        )).build();
        let StmtKind::FunctionDecl { body, .. } = &built.kind else {
            panic!("expected a function declaration");
        };
        assert_eq!(body.len(), 1, "match-only reads must not gain unused-parameter statements");
        assert_eq!(reads_of(body), names);
        assert_eq!(called_function_names(&vec![built]), names);
    }

    /// Declarations are built under the internal source mode, which exempts them from the
    /// user strict-PHP audit exactly as `parse_internal` did for the PHP form.
    #[test]
    fn declarations_are_internal_source_mode() {
        let built = crate::source::with_parse_mode(SourceProfile::new(SourceMode::Php), || {
            internal_declarations(|| vec![class("C").build()])
        });
        assert_eq!(built[0].source_mode, SourceMode::Internal);
    }
}

#[cfg(test)]
mod oracle_gmp_prelude_tests {
    use super::*;
    use crate::gmp_prelude::*;
    use crate::gmp_prelude::declarations as gmp_declarations;

    /// Parses one fixture and asks the real detector.
    fn uses(source: &str) -> bool {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture tokenizes");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("fixture parses");
        detect::program_uses_gmp(&program)
    }

    /// Verifies the detector recognizes calls and class references in every spelling.
    #[test]
    fn detector_matches_calls_and_the_class() {
        assert!(uses("<?php echo gmp_strval(gmp_init(42));"));
        assert!(uses("<?php echo \\gmp_abs(-1);"));
        assert!(uses("<?php echo \\App\\gmp_abs(-1);"));
        assert!(uses("<?php $n = new GMP('42');"));
        assert!(uses("<?php $n = new \\GMP('42');"));
        assert!(uses("<?php function f(GMP $n): void {}"));
        assert!(uses("<?php var_dump($x instanceof GMP);"));
    }

    /// Verifies unrelated names do not pull the prelude or the bridge in.
    #[test]
    fn detector_rejects_unrelated_programs() {
        assert!(!uses("<?php echo gmdate('c');"));
        assert!(!uses("<?php function gmp_helper(): int { return 1; } echo gmp_helper();"));
        assert!(!uses("<?php $g = new GmpValue();"));
        assert!(!uses("<?php echo 1 + 2;"));
    }

    /// Verifies the built surface declares the whole public helper set without parsing PHP.
    #[test]
    fn synthetic_surface_declares_every_function() {
        let program = gmp_declarations();
        let mut names = std::collections::HashSet::new();
        for statement in &program {
            if let StmtKind::FunctionDecl { name, .. } = &statement.kind {
                names.insert(name.as_str());
            }
        }
        for name in elephc_builtin_contract::GMP_FUNCTIONS {
            let helper = format!("__elephc_gmp_{}", name.trim_start_matches("gmp_"));
            assert!(names.contains(helper.as_str()), "prelude must declare {helper}");
        }
        assert!(names.contains("__elephc_gmp_value"));
        assert!(names.contains("__elephc_gmp_operand"));
    }

    /// Verifies the class is final, hides the legacy Serializable surface, and carries the
    /// dynamic-property attribute.
    #[test]
    fn class_has_the_php_82_surface() {
        let class = class::gmp_class();
        let StmtKind::ClassDecl {
            name,
            is_final,
            implements,
            methods,
            properties,
            ..
        } = &class.kind
        else {
            panic!("GMP surface must declare a class");
        };
        assert_eq!(name, "GMP");
        assert!(is_final);
        assert!(
            !implements.iter().any(|interface| interface.as_str() == "Serializable"),
            "PHP 8.5 GMP does not implement Serializable"
        );
        assert!(properties.iter().any(|property| property.name == "__elephc_num"
            && property.type_expr == Some(TypeExpr::Str)));
        for required in [
            "__construct",
            "__toString",
            "__debugInfo",
            "__serialize",
            "__unserialize",
            "__elephc_legacy_unserialize",
            "serialize",
            "unserialize",
            "__elephc_add",
            "__elephc_sub",
            "__elephc_mul",
            "__elephc_div",
            "__elephc_mod",
            "__elephc_pow",
            "__elephc_bitand",
            "__elephc_bitor",
            "__elephc_bitxor",
            "__elephc_shl",
            "__elephc_shr",
            "__elephc_compare",
            "__elephc_bool",
            "__elephc_to_int",
            "__elephc_to_float",
            "__elephc_to_number",
        ] {
            assert!(
                methods.iter().any(|method| method.name == required),
                "missing GMP::${required}",
            );
        }
        assert!(class.attributes.iter().any(|group| group.attributes.iter().any(|attribute| {
            attribute.name.as_str().eq_ignore_ascii_case("AllowDynamicProperties")
        })));
    }

    /// Verifies every extern is declared against the elephc_gmp library.
    #[test]
    fn externs_bind_the_gmp_bridge() {
        let externs = extern_declarations();
        assert_eq!(externs.len(), 15);
        for statement in externs {
            let StmtKind::ExternFunctionDecl { library, .. } = statement.kind else {
                panic!("expected an extern declaration");
            };
            assert_eq!(library.as_deref(), Some("elephc_gmp"));
        }
    }
}

#[cfg(test)]
mod oracle_web_prelude_tests {
    //! Purpose:
    //! Unit tests for web-prelude pay-for-use declaration selection.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Bootstrap session support remains while optional APIs and callable handlers are pruned.

    use super::*;
    use crate::web_prelude::*;



    /// Parses a PHP fixture before web-prelude injection.
    fn parse(source: &str) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse")
    }

    /// Returns the superglobal build decisions for one source fixture.
    fn needs(source: &str) -> SuperglobalNeeds {
        let program = parse(source);
        let usage = usage::collect_environment(&program);
        superglobal_needs(&program, &usage)
    }

    /// A handler that never names `$_ENV` or `$_REQUEST` must not pay to build them.
    #[test]
    fn plain_handler_skips_invisible_superglobals() {
        assert_eq!(
            needs("<?php echo 'ok';"),
            SuperglobalNeeds {
                env: false,
                request: false,
            }
        );
    }

    /// Spelling a superglobal in the source keeps its bootstrap.
    #[test]
    fn spelled_superglobals_are_built() {
        assert_eq!(
            needs("<?php echo $_ENV['HOME'];"),
            SuperglobalNeeds {
                env: true,
                request: false,
            }
        );
        assert_eq!(
            needs("<?php echo $_REQUEST['q'];"),
            SuperglobalNeeds {
                env: false,
                request: true,
            }
        );
    }

    /// A string subscript or `compact()` names the superglobal without spelling it.
    #[test]
    fn literal_references_keep_the_superglobal() {
        assert_eq!(
            needs("<?php print_r(compact('_ENV'));"),
            SuperglobalNeeds {
                env: true,
                request: true,
            }
        );
        assert_eq!(
            needs("<?php echo compact('_REQUEST')['_REQUEST'];"),
            SuperglobalNeeds {
                env: true,
                request: true,
            }
        );
    }

    /// Every channel that enumerates globals must see the complete set.
    #[test]
    fn global_enumeration_forces_every_superglobal() {
        for source in [
            "<?php foreach ($GLOBALS as $name => $value) {}",
            "<?php print_r(get_defined_vars());",
            "<?php $code = 'echo 1;'; eval($code);",
        ] {
            assert_eq!(needs(source), SuperglobalNeeds::ALL, "{source}");
        }
    }

    /// Any eval can reach the whole variable table, so it keeps both superglobals.
    #[test]
    fn eval_keeps_every_superglobal() {
        for source in [
            "<?php eval('echo 1;');",
            "<?php eval('echo $_ENV[\"HOME\"];');",
        ] {
            assert_eq!(needs(source), SuperglobalNeeds::ALL, "{source}");
        }
    }

    /// Every maintained profile in declaration order, for exhaustive table checks.
    const ALL_PROFILES: [PhpVersion; 4] = [
        PhpVersion::Php82,
        PhpVersion::Php83,
        PhpVersion::Php84,
        PhpVersion::Php85,
    ];

    /// `PHP_VERSION_ID` must be the reference formula applied to the reported components.
    ///
    /// The formula was verified against reference PHP 8.5.6:
    /// `php -d xdebug.mode=off -r 'echo PHP_VERSION_ID;'` prints `80506`, i.e.
    /// `8 * 10000 + 5 * 100 + 6`. This is the test that makes a binary reporting
    /// `PHP_VERSION 8.5.0` with `PHP_VERSION_ID 80506` impossible.
    #[test]
    fn version_id_matches_components() {
        for profile in ALL_PROFILES {
            assert_eq!(
                profile.version_id(),
                profile.major() * 10000 + profile.minor() * 100 + profile.release(),
                "{profile:?} version_id must equal major*10000 + minor*100 + release",
            );
        }
    }

    /// The reported version STRING must spell out exactly the reported components.
    #[test]
    fn version_string_matches_components() {
        for profile in ALL_PROFILES {
            assert_eq!(
                profile.version_string(),
                format!(
                    "{}.{}.{}{}",
                    profile.major(),
                    profile.minor(),
                    profile.release(),
                    profile.extra_version(),
                ),
                "{profile:?} version_string must spell out its own components",
            );
            assert_eq!(profile.major(), 8, "every maintained profile is PHP 8.x");
            assert_eq!(
                profile.release(),
                0,
                "{profile:?} pins the patch component to 0 (see version_string docs)",
            );
            assert_eq!(profile.extra_version(), "");
        }
    }

    /// `zend_version()` tracks the profile minor on the Zend Engine 4.x track.
    ///
    /// Reference PHP 8.5.6 reports Zend Engine `4.5.6`; elephc reports `4.5.0` under the same
    /// patch-is-0 rule as `PHP_VERSION`.
    #[test]
    fn zend_version_tracks_profile_minor() {
        for profile in ALL_PROFILES {
            assert_eq!(
                profile.zend_version(),
                format!("4.{}.{}", profile.minor(), profile.release()),
                "{profile:?} zend_version must be 4.<minor>.<release>",
            );
        }
    }

    /// The SAPI name is decided by compile mode and nothing else.
    #[test]
    fn sapi_name_follows_compile_mode() {
        assert_eq!(sapi_name(false), "cli");
        assert_eq!(sapi_name(true), "cli-server");
    }

    /// `--php-version` spellings must round-trip to the profile they name.
    #[test]
    fn parsed_spelling_round_trips_to_version_string() {
        for (spelling, profile) in [
            ("8.2", PhpVersion::Php82),
            ("8.3", PhpVersion::Php83),
            ("8.4", PhpVersion::Php84),
            ("8.5", PhpVersion::Php85),
        ] {
            assert_eq!(PhpVersion::parse(spelling), Some(profile));
            assert!(
                profile.version_string().starts_with(spelling),
                "{profile:?} must report the profile it was selected by",
            );
        }
    }

    /// Returns whether an injected program declares a free function.
    fn declares_function(program: &Program, expected: &str) -> bool {
        program.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StmtKind::FunctionDecl { name, .. } if name.eq_ignore_ascii_case(expected)
            )
        })
    }

    /// Returns whether an injected program declares a class.
    fn declares_class(program: &Program, expected: &str) -> bool {
        program.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StmtKind::ClassDecl { name, .. } if name == expected
            )
        })
    }

    /// Injects the web prelude with a throwaway declaration inventory.
    fn inject_web_for_test(
        program: Program,
        web: bool,
        php_version: PhpVersion,
        ini_overrides: &[(String, String)],
    ) -> Program {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        inject_if_web(
            program,
            web,
            php_version,
            ini_overrides,
            &mut inventory,
            // These tests exercise the declaration selection, not the preload hoist.
            None,
        )
    }

    /// Plain web programs keep auto-start/finalization roots but shed optional APIs.
    ///
    /// This asserted the opposite until the web prelude gained pruning: injection used to DEFER
    /// all function pruning, so every session entry point came along. What survives now is what
    /// the program can actually reach without naming it — `__elephc_session_start_core`, because
    /// `session.auto_start` is seeded per request from `ELEPHC_SESSION_AUTO_START`, and
    /// `session_write_close`, which the catch-all wrapper calls from a `finally`. The entry
    /// points a program must SPELL to use, `session_start` and `session_regenerate_id`, are not
    /// roots for a program that spells neither.
    #[test]
    fn plain_web_program_keeps_the_surface_and_drops_only_the_handler() {
        let injected = inject_web_for_test(parse("<?php echo 'ok';"), true, PhpVersion::Php85, &[]);
        assert!(declares_function(
            &injected,
            "__elephc_session_start_core"
        ));
        // INJECTION no longer prunes. It used to, and got a computed name wrong; the global
        // declaration reachability pass owns that now, so what arrives here is the complete
        // selected surface and the trimming happens later, where an unknown `$fn()` is handled.
        assert!(declares_function(&injected, "session_start"));
        assert!(declares_function(&injected, "session_write_close"));
        assert!(declares_function(&injected, "session_regenerate_id"));
        // The callable handler is the exception, because dropping it is POLICY rather than
        // reachability: it is heavy, and a program that neither mentions
        // `session_set_save_handler` nor calls anything dynamically cannot want it.
        assert!(!declares_function(&injected, "session_set_save_handler"));
        assert!(!declares_class(
            &injected,
            "__ElephcCallableSessionHandler"
        ));
    }

    /// A direct session API call roots that function and its transitive helpers.
    #[test]
    fn direct_session_api_call_keeps_requested_declaration() {
        let injected = inject_web_for_test(
            parse("<?php session_start(); session_regenerate_id(true);"),
            true,
            PhpVersion::Php85,
            &[],
        );
        assert!(declares_function(&injected, "session_regenerate_id"));
    }

    /// Verifies entropy failure maps an empty bridge result to PHP `false`
    /// even when `session_create_id()` receives its default empty prefix.
    ///
    /// The property is structural: the `return false` must sit directly under the
    /// `$__elephc_created_id === ''` test, NOT nested inside the `$prefix !== ''` test that
    /// only decides whether to warn. Nesting it there let an empty generated id escape as a
    /// string whenever the prefix was the default empty one.
    #[test]
    fn session_create_id_maps_empty_entropy_result_to_false() {
        let injected = inject_web_for_test(
            parse("<?php session_create_id();"),
            true,
            PhpVersion::Php85,
            &[],
        );
        let body = injected
            .iter()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::FunctionDecl { name, body, .. }
                    if name.eq_ignore_ascii_case("session_create_id") =>
                {
                    Some(body)
                }
                _ => None,
            })
            .expect("session_create_id must be declared");

        let empty_result_guard = body
            .iter()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::If { condition, then_body, .. } if is_created_id_is_empty(condition) => {
                    Some(then_body)
                }
                _ => None,
            })
            .expect("session_create_id must test the generated id for emptiness on its own");

        assert!(
            empty_result_guard.iter().any(|stmt| matches!(
                &stmt.kind,
                StmtKind::Return(Some(expr)) if matches!(expr.kind, ExprKind::BoolLiteral(false))
            )),
            "an empty generated session id must never escape as a string"
        );
        assert!(
            empty_result_guard.iter().any(|stmt| matches!(
                &stmt.kind,
                StmtKind::If { condition, .. } if is_prefix_is_not_empty(condition)
            )),
            "session_create_id must still warn only for an invalid non-empty prefix"
        );
    }

    /// Matches `$__elephc_created_id === ''`.
    fn is_created_id_is_empty(condition: &Expr) -> bool {
        is_strict_string_compare(condition, BinOp::StrictEq, "__elephc_created_id", "")
    }

    /// Matches `$prefix !== ''`.
    fn is_prefix_is_not_empty(condition: &Expr) -> bool {
        is_strict_string_compare(condition, BinOp::StrictNotEq, "prefix", "")
    }

    /// Matches `$<name> <op> '<literal>'` and nothing wider — an `&&` around it fails here,
    /// which is the whole point: the fix was un-nesting the two tests.
    fn is_strict_string_compare(
        condition: &Expr,
        expected_op: BinOp,
        name: &str,
        literal: &str,
    ) -> bool {
        let ExprKind::BinaryOp { left, op, right } = &condition.kind else {
            return false;
        };
        *op == expected_op
            && matches!(&left.kind, ExprKind::Variable(var) if var == name)
            && matches!(&right.kind, ExprKind::StringLiteral(text) if text == literal)
    }

    /// Literal availability probes retain the queried PHP-visible function.
    #[test]
    fn function_exists_probe_keeps_session_save_handler() {
        let injected = inject_web_for_test(
            parse("<?php echo function_exists('session_set_save_handler');"),
            true,
            PhpVersion::Php85,
            &[],
        );
        assert!(declares_function(&injected, "session_set_save_handler"));
        assert!(declares_class(
            &injected,
            "__ElephcCallableSessionHandler"
        ));
    }

    /// A dynamic call keeps what the program NAMES, not the whole surface.
    ///
    /// This replaces a deliberately blunt earlier rule — any dynamic call kept every declaration.
    /// That was safe and useless: one `$f()` anywhere reimposed the entire prelude, so the pruner
    /// was off on precisely the programs where compile time matters. The dispatched name is a
    /// string literal, which is how a real dispatcher is written, so it is rooted; a function the
    /// program never mentions is not.
    #[test]
    fn a_dynamic_call_keeps_even_the_callable_handler() {
        let injected = inject_web_for_test(
            parse("<?php $name = 'session_regenerate_id'; $name();"),
            true,
            PhpVersion::Php85,
            &[],
        );
        assert!(declares_function(&injected, "session_regenerate_id"));
        // The handler policy reads `$fn()` as a hazard, not as the literal it happens to hold:
        // the same syntax could name `session_set_save_handler`, so the surface stays. Reading
        // the literal instead is what removed a computed name's target elsewhere.
        assert!(
            declares_function(&injected, "session_set_save_handler"),
            "a dynamic dispatch could name the handler, so policy must not drop it"
        );
    }

    /// The same rule for an availability probe on a computed name.
    #[test]
    fn dynamic_function_probe_disables_prelude_function_pruning() {
        let injected = inject_web_for_test(
            parse("<?php $name = 'session_regenerate_id'; echo function_exists($name);"),
            true,
            PhpVersion::Php85,
            &[],
        );
        assert!(declares_function(&injected, "session_regenerate_id"));
        assert!(!declares_function(&injected, "session_set_save_handler"));
    }

    /// Verifies a computed name keeps its target through global declaration reachability.
    ///
    /// The local literal harvest cannot see a concatenated name, so prelude injection records the
    /// complete selected surface and lets the global reachability pass handle the unknown dynamic
    /// call conservatively. Pruning locally instead made this call fail at runtime with an
    /// undefined function.
    #[test]
    fn a_computed_name_keeps_its_target() {
        let injected = inject_web_for_test(
            parse("<?php $name = 'session_' . 'regenerate_id'; $name();"),
            true,
            PhpVersion::Php85,
            &[],
        );
        // This asserted the OPPOSITE, and pinned a runtime failure as expected behaviour: a
        // literal harvest cannot see a concatenated name, so the target was pruned and the
        // program died with `Call to undefined function` where PHP answers.
        assert!(
            declares_function(&injected, "session_regenerate_id"),
            "a name no literal harvest can see must not cost the program its target"
        );
    }

    /// Non-web compilation leaves the user program untouched.
    #[test]
    fn non_web_program_is_unchanged() {
        let program = parse("<?php echo 'ok';");
        assert_eq!(
            inject_web_for_test(program.clone(), false, PhpVersion::Php85, &[]),
            program
        );
    }
}

#[cfg(test)]
mod oracle_readline_prelude_oracle_tests {
    //! Purpose:
    //! Parse-parity oracle for the built readline surface: `build::readline_declarations`
    //! must equal the parse of the PHP form, declaration by declaration.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Spans are stripped because a built node has none and a parsed one does;
    //!   everything else (order, types, nesting, name qualification) must match.
    //! - Every diverging declaration is reported, and `ELEPHC_READLINE_ORACLE_DUMP=<dir>`
    //!   writes both renderings of each.

    use super::*;
    use crate::readline_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;

    /// The built declarations are the parse of the PHP form, node for node.
    #[test]
    fn built_declarations_match_the_php() {
        let parsed = parsed_prelude();
        let built = build::readline_declarations();
        assert_eq!(
            built.len(),
            parsed.len(),
            "declaration count differs: built {} vs parsed {}",
            built.len(),
            parsed.len()
        );
        let mut differing: Vec<String> = Vec::new();
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            let decl = declaration_label(parsed_stmt);
            let left = strip_spans(&format!("{built_stmt:?}"));
            let right = strip_spans(&format!("{parsed_stmt:?}"));
            if left == right {
                continue;
            }
            if let Ok(dir) = std::env::var("ELEPHC_READLINE_ORACLE_DUMP") {
                std::fs::write(format!("{dir}/built_{decl}.txt"), left.replace("}, ", "},\n"))
                    .expect("dump built");
                std::fs::write(format!("{dir}/parsed_{decl}.txt"), right.replace("}, ", "},\n"))
                    .expect("dump parsed");
            }
        }
    }
}

#[cfg(test)]
mod oracle_ffi_prelude_tests {
    //! Purpose:
    //! Parse-parity checks for the AST-built FFI surface against its PHP form.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The production declarations must match the parsed PHP node by node; the test strips
    //!   source spans before comparing.

    use super::*;
    use crate::ffi_prelude::*;

    /// The PHP form parses, which is the transcription source's contract.
    #[test]
    fn php_form_parses() {
        let program = parsed_prelude();
        assert!(!program.is_empty());
    }

    /// The AST builders reconstruct the PHP form declaration by declaration.
    #[test]
    fn built_declarations_match_the_php() {
        let parsed = parsed_prelude();
        let built = build::ffi_declarations();
        assert_eq!(built.len(), parsed.len(), "declaration count differs");
        for (index, (built_stmt, parsed_stmt)) in built.iter().zip(parsed.iter()).enumerate() {
            assert_eq!(
                strip_spans(&format!("{built_stmt:?}")),
                strip_spans(&format!("{parsed_stmt:?}")),
                "declaration {index} differs from its PHP form"
            );
        }
    }

    /// `ffi.enable` follows php-src's tri-state parsing: `preload` is CLI-only, the
    /// boolean spellings enable the API, and `atoi`-style nonzero numerics enable it.
    #[test]
    fn ffi_enable_values_match_php_src() {
        for (value, web, enabled) in [
            ("1", true, true),
            ("0", true, false),
            ("On", false, true),
            ("off", true, false),
            ("yes", false, true),
            ("no", false, false),
            ("true", true, true),
            ("false", true, false),
            ("preload", false, true),
            ("preload", true, false),
            ("2", true, true),
            ("-1", true, true),
            ("", true, false),
            (" true ", true, true),
            ("1abc", true, true),
            ("abc", true, false),
        ] {
            assert_eq!(
                parse_ffi_enable(value, web),
                enabled,
                "ffi.enable={value:?} web={web}"
            );
        }
    }

    /// The pipeline's compile profile and `--ini` overrides decide the verdict: the
    /// default `preload` follows the SAPI, and an explicit value always wins.
    #[test]
    fn api_enabled_reads_the_compile_profile_and_override() {
        let previous_overrides = elephc_core::ini_overrides::ini_overrides();
        let previous_version = elephc_core::compile_context::compile_php_version();
        let previous_web = elephc_core::compile_context::compile_is_web_sapi();

        elephc_core::compile_context::set_compile_profile(elephc_core::php_version::PhpVersion::Php85, false);
        elephc_core::ini_overrides::set_ini_overrides(Vec::new());
        assert!(api_enabled(), "CLI defaults to preload");

        elephc_core::compile_context::set_compile_profile(elephc_core::php_version::PhpVersion::Php85, true);
        assert!(!api_enabled(), "web SAPI rejects preload");

        elephc_core::ini_overrides::set_ini_overrides(vec![(
            "ffi.enable".to_string(),
            "1".to_string(),
        )]);
        assert!(api_enabled(), "an explicit enable wins over the SAPI default");

        elephc_core::ini_overrides::set_ini_overrides(vec![(
            "ffi.enable".to_string(),
            "0".to_string(),
        )]);
        elephc_core::compile_context::set_compile_profile(elephc_core::php_version::PhpVersion::Php85, false);
        assert!(!api_enabled(), "an explicit disable wins over the CLI default");

        elephc_core::compile_context::set_compile_profile(previous_version, previous_web);
        elephc_core::ini_overrides::set_ini_overrides(previous_overrides);
    }

    /// The injection-time verdict reaches the generated `FFI::$__elephc_enabled` slot that
    /// every guarded API method reads.
    #[test]
    fn api_enable_verdict_is_baked_into_the_class() {
        use elephc_chopper::syntax::parser::ast::{ExprKind, StmtKind};

        let mut declarations = build::ffi_declarations();
        bake_api_enabled(&mut declarations, false);
        let mut found = false;
        let mut check = |declaration: &elephc_chopper::syntax::parser::ast::Stmt| {
            let StmtKind::ClassDecl { name, properties, .. } = &declaration.kind else {
                return;
            };
            if !name.eq_ignore_ascii_case("FFI") {
                return;
            }
            for property in properties {
                if property.name != "__elephc_enabled" {
                    continue;
                }
                found = true;
                assert!(matches!(
                    property.default.as_ref().map(|default| &default.kind),
                    Some(ExprKind::BoolLiteral(false))
                ));
            }
        };
        for statement in &declarations {
            check(statement);
            if let StmtKind::NamespaceBlock { name: Some(name), body } = &statement.kind {
                if name.as_canonical().eq_ignore_ascii_case("FFI") {
                    for declaration in body {
                        check(declaration);
                    }
                }
            }
        }
        assert!(found, "FFI::$__elephc_enabled must exist");
    }

    /// Earlier injected preludes contain dynamic calls of their own; those must not opt a
    /// user program into the FFI surface, while a user dynamic call still does.
    #[test]
    fn internal_prelude_dynamic_calls_do_not_inject_ffi() {
        let parse = |source: &str| {
            let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("tokenize");
            elephc_chopper::syntax::parser::parse(&tokens).expect("parse")
        };

        let mut internal = parse("<?php $handler();");
        for statement in &mut internal {
            statement.source_mode = crate::source::SourceMode::Internal;
        }
        assert!(!detect::program_uses_ffi(&internal));

        // Enumeration and opaque eval do not opt into FFI; a computed probe or a dynamic
        // class construction does.
        let user = parse("<?php get_declared_classes();");
        assert!(!detect::program_uses_ffi(&user));

        // A dynamic function call can only name a free function, so it does not opt into
        // FFI; dynamic class construction and computed class probes do.
        assert!(!detect::program_uses_ffi(&parse("<?php $callback();")));
        assert!(!detect::program_uses_ffi(&parse("<?php eval('$x = 1;');")));
        assert!(detect::program_uses_ffi(&parse(
            r#"<?php eval('FFI::cdef("int abs(int);");');"#
        )));
        assert!(!detect::program_uses_ffi(&parse("<?php eval($code);")));
        assert!(!detect::program_uses_ffi(&parse("<?php class_exists($name);")));
        assert!(detect::program_uses_ffi(&parse("<?php class_exists('FFI');")));
        // A probe on an object cannot name the FFI surface either; without this, the
        // pervasive `get_parent_class($object)` / `method_exists($object, 'm')` shape
        // compiles the whole FFI prelude.
        assert!(!detect::program_uses_ffi(&parse("<?php get_parent_class($object);")));
        assert!(!detect::program_uses_ffi(&parse("<?php method_exists($object, $method);")));
        assert!(!detect::program_uses_ffi(&parse("<?php function_exists($name);")));
        assert!(!detect::program_uses_ffi(&parse("<?php is_callable($value);")));
        assert!(detect::program_uses_ffi(&parse("<?php $name = 'X'; new $name();")));
    }


    /// Removes span payloads so a built node and a parsed node compare on structure alone.
    fn strip_spans(rendered: &str) -> String {
        let mut cleaned = String::with_capacity(rendered.len());
        let mut rest = rendered;
        while let Some(at) = rest.find("Span {") {
            cleaned.push_str(&rest[..at]);
            let Some(close) = rest[at..].find('}') else {
                cleaned.push_str(&rest[at..]);
                return cleaned;
            };
            rest = &rest[at + close + 1..];
        }
        cleaned.push_str(rest);
        cleaned
    }
}

#[cfg(test)]
mod oracle_ftp_prelude_oracle_tests {
    //! Purpose:
    //! Parse-parity oracle for the built ftp surface: `build::ftp_declarations` must
    //! equal the parse of the PHP form, declaration by declaration.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Spans are stripped because a built node has none and a parsed one does;
    //!   everything else (order, types, nesting, name qualification) must match.
    //! - Every diverging declaration is reported, and `ELEPHC_FTP_ORACLE_DUMP=<dir>`
    //!   writes both renderings of each.

    use super::*;
    use crate::ftp_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;

    /// The built declarations are the parse of the PHP form, node for node.
    #[test]
    fn built_declarations_match_the_php() {
        let parsed = parsed_prelude();
        let built = build::ftp_declarations();
        assert_eq!(
            built.len(),
            parsed.len(),
            "declaration count differs: built {} vs parsed {}",
            built.len(),
            parsed.len()
        );
        let mut differing: Vec<String> = Vec::new();
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            let decl = declaration_label(parsed_stmt);
            let left = strip_spans(&format!("{built_stmt:?}"));
            let right = strip_spans(&format!("{parsed_stmt:?}"));
            if left == right {
                continue;
            }
            if let Ok(dir) = std::env::var("ELEPHC_FTP_ORACLE_DUMP") {
                std::fs::write(format!("{dir}/built_{decl}.txt"), left.replace("}, ", "},\n"))
                    .expect("dump built");
                std::fs::write(format!("{dir}/parsed_{decl}.txt"), right.replace("}, ", "},\n"))
                    .expect("dump parsed");
            }
        }
    }
}

#[cfg(test)]
mod oracle_password_prelude_tests {
    use super::*;
    use crate::password_prelude::*;

    /// Parses one fixture and asks the core password detector.
    fn uses(source: &str) -> bool {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture tokenizes");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("fixture parses");
        detect::program_uses_password(&program)
    }

    /// Verifies direct, indirect and integer-selector references inject the core surface.
    #[test]
    fn detector_matches_direct_and_indirect_password_references() {
        assert!(uses("<?php echo password_hash('x', PASSWORD_BCRYPT);"));
        assert!(uses("<?php $f = 'password_hash'; $f('x', '2y');"));
        assert!(uses(
            "<?php function apply(callable $c) { $c(); } apply('password_algos');"
        ));
        assert!(uses("<?php echo password_hash('x', 2);"));
        assert!(uses("<?php echo password_hash('x', 3);"));
    }

    /// Verifies unrelated strings and programs do not inject the core surface.
    #[test]
    fn detector_rejects_unrelated_programs() {
        assert!(!uses("<?php echo 'password_hash';"));
        assert!(!uses("<?php echo 1 + 2;"));
    }
}

#[cfg(test)]
mod oracle_filter_prelude_tests {
    use super::*;
    use crate::filter_prelude::*;

    /// Parses one inline PHP program for the surface-detection tests.
    fn parse(source: &str) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse")
    }

    /// Registering a callback is not a dynamic call to the filter surface.
    #[test]
    fn callback_registration_does_not_request_the_filter_surface() {
        assert!(!program_uses_surface(&parse(
            "<?php set_error_handler(function () { file_put_contents('unsafe', 'value'); return true; });"
        )));
        assert!(!program_uses_surface(&parse(
            "<?php usort($items, function ($a, $b) { return $a <=> $b; });"
        )));
    }

    /// Direct calls, literal callables, constants and introspection still request the surface.
    #[test]
    fn filter_reachability_keeps_direct_and_literal_forms() {
        for source in [
            "<?php filter_var('1', FILTER_VALIDATE_INT);",
            "<?php call_user_func('filter_var', '1', FILTER_VALIDATE_INT);",
            "<?php echo FILTER_VALIDATE_EMAIL;",
            "<?php $name = $argc > 1 ? 'filter_var' : 'strlen'; echo function_exists($name);",
            "<?php try { filter_var('x', FILTER_THROW_ON_FAILURE); } catch (\\Filter\\FilterFailedException $e) {}",
        ] {
            assert!(program_uses_surface(&parse(source)), "{source}");
        }
    }
}

#[cfg(test)]
mod oracle_readline_prelude_oracle_tests__dup2 {
    //! Purpose:
    //! Parse-parity oracle for the built readline surface: `build::readline_declarations`
    //! must equal the parse of the PHP form, declaration by declaration.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Spans are stripped because a built node has none and a parsed one does;
    //!   everything else (order, types, nesting, name qualification) must match.
    //! - Every diverging declaration is reported, and `ELEPHC_READLINE_ORACLE_DUMP=<dir>`
    //!   writes both renderings of each.

    use super::*;
    use crate::readline_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;

    /// The built declarations are the parse of the PHP form, node for node.
    #[test]
    fn built_declarations_match_the_php() {
        let parsed = parsed_prelude();
        let built = build::readline_declarations();
        assert_eq!(
            built.len(),
            parsed.len(),
            "declaration count differs: built {} vs parsed {}",
            built.len(),
            parsed.len()
        );
        let mut differing: Vec<String> = Vec::new();
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            let decl = declaration_label(parsed_stmt);
            let left = strip_spans(&format!("{built_stmt:?}"));
            let right = strip_spans(&format!("{parsed_stmt:?}"));
            if left == right {
                continue;
            }
            if let Ok(dir) = std::env::var("ELEPHC_READLINE_ORACLE_DUMP") {
                std::fs::write(format!("{dir}/built_{decl}.txt"), left.replace("}, ", "},\n"))
                    .expect("dump built");
                std::fs::write(format!("{dir}/parsed_{decl}.txt"), right.replace("}, ", "},\n"))
                    .expect("dump parsed");
            }
            differing.push(decl);
        }
        assert!(
            differing.is_empty(),
            "built declarations differ from their PHP form: {differing:?}"
        );
    }

    /// Names one declaration for the oracle's failure message.
    fn declaration_label(stmt: &Stmt) -> String {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. } | StmtKind::ExternFunctionDecl { name, .. } => {
                name.clone()
            }
            _ => "other".to_string(),
        }
    }

    /// Removes span payloads so a synthetic node and a parsed node compare on structure.
    fn strip_spans(rendered: &str) -> String {
        let mut cleaned = String::with_capacity(rendered.len());
        let mut rest = rendered;
        while let Some(at) = rest.find("Span {") {
            cleaned.push_str(&rest[..at]);
            cleaned.push_str("Span");
            let after = &rest[at..];
            let close = after.find('}').map(|end| end + 1).unwrap_or(after.len());
            rest = &after[close..];
        }
        cleaned.push_str(rest);
        cleaned
    }
}
#[cfg(test)]
mod oracle_readline_prelude_tests__dup2 {
    //! Purpose:
    //! Structural checks for the readline prelude declarations.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The public function set is compared with the shared builtin catalog, so a
    //!   contract without a prelude function (or the reverse) fails here.
    //! - The extern block is compared with the bridge's exported symbols by name.

    use super::*;
    use crate::readline_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;
    use elephc_builtin_contract::{contracts, PhpModule};

    /// The prelude declares exactly the catalogued `readline*` functions, and every
    /// other function is an `__elephc_readline_*` helper.
    #[test]
    fn declares_exactly_the_catalogued_functions() {
        let mut public: Vec<String> = readline_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name),
                _ => None,
            })
            .filter(|name| !name.starts_with("__elephc_readline_"))
            .collect();
        public.sort_unstable();
        let mut catalogued: Vec<String> = contracts()
            .iter()
            .filter(|contract| contract.module == PhpModule::Readline && !contract.internal)
            .map(|contract| contract.name.to_string())
            .collect();
        catalogued.sort_unstable();
        assert_eq!(public.len(), 13);
        assert_eq!(public, catalogued);
    }

    /// The bridge externs match its exports, all from the `elephc_readline` library.
    #[test]
    fn extern_block_matches_the_bridge_exports() {
        let mut declared: Vec<String> = readline_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::ExternFunctionDecl { name, library, .. } => {
                    assert_eq!(library.as_deref(), Some("elephc_readline"), "{name}");
                    Some(name)
                }
                _ => None,
            })
            .collect();
        declared.sort_unstable();
        let abi = include_str!("../crates/elephc-readline/src/abi.rs");
        let mut exported: Vec<String> = abi
            .lines()
            .filter_map(|line| {
                let rest = line
                    .strip_prefix("pub unsafe extern \"C\" fn ")
                    .or_else(|| line.strip_prefix("pub extern \"C\" fn "))?;
                Some(rest.split('(').next().unwrap_or(rest).to_string())
            })
            .collect();
        exported.sort_unstable();
        assert!(exported.len() >= 29, "unexpected export count {}", exported.len());
        assert_eq!(declared, exported);
    }

    /// `--with-readline` force-injects the surface for opaque dynamic eval source, and a
    /// program without the surface is left alone otherwise.
    #[test]
    fn injection_follows_use_or_force() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let untouched = inject_if_used(Vec::new(), false, &mut inventory);
        assert!(untouched.is_empty());
        let forced = inject_if_used(Vec::new(), true, &mut inventory);
        assert!(forced.iter().any(|stmt| {
            matches!(&stmt.kind, StmtKind::FunctionDecl { name, .. } if name == "readline")
        }));
    }
}

#[cfg(test)]
mod oracle_ftp_prelude_oracle_tests__dup2 {
    //! Purpose:
    //! Parse-parity oracle for the built ftp surface: `build::ftp_declarations` must
    //! equal the parse of the PHP form, declaration by declaration.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Spans are stripped because a built node has none and a parsed one does;
    //!   everything else (order, types, nesting, name qualification) must match.
    //! - Every diverging declaration is reported, and `ELEPHC_FTP_ORACLE_DUMP=<dir>`
    //!   writes both renderings of each.

    use super::*;
    use crate::ftp_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;

    /// The built declarations are the parse of the PHP form, node for node.
    #[test]
    fn built_declarations_match_the_php() {
        let parsed = parsed_prelude();
        let built = build::ftp_declarations();
        assert_eq!(
            built.len(),
            parsed.len(),
            "declaration count differs: built {} vs parsed {}",
            built.len(),
            parsed.len()
        );
        let mut differing: Vec<String> = Vec::new();
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            let decl = declaration_label(parsed_stmt);
            let left = strip_spans(&format!("{built_stmt:?}"));
            let right = strip_spans(&format!("{parsed_stmt:?}"));
            if left == right {
                continue;
            }
            if let Ok(dir) = std::env::var("ELEPHC_FTP_ORACLE_DUMP") {
                std::fs::write(format!("{dir}/built_{decl}.txt"), left.replace("}, ", "},\n"))
                    .expect("dump built");
                std::fs::write(format!("{dir}/parsed_{decl}.txt"), right.replace("}, ", "},\n"))
                    .expect("dump parsed");
            }
            differing.push(decl);
        }
        assert!(
            differing.is_empty(),
            "built declarations differ from their PHP form: {differing:?}"
        );
    }

    /// Names one declaration for the oracle's failure message.
    fn declaration_label(stmt: &Stmt) -> String {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. }
            | StmtKind::ClassDecl { name, .. }
            | StmtKind::ExternFunctionDecl { name, .. } => name.clone(),
            StmtKind::NamespaceBlock { .. } => "namespace".to_string(),
            _ => "other".to_string(),
        }
    }

    /// Removes span payloads so a synthetic node and a parsed node compare on structure.
    fn strip_spans(rendered: &str) -> String {
        let mut cleaned = String::with_capacity(rendered.len());
        let mut rest = rendered;
        while let Some(at) = rest.find("Span {") {
            cleaned.push_str(&rest[..at]);
            cleaned.push_str("Span");
            let after = &rest[at..];
            let close = after.find('}').map(|end| end + 1).unwrap_or(after.len());
            rest = &after[close..];
        }
        cleaned.push_str(rest);
        cleaned
    }
}
#[cfg(test)]
mod oracle_ftp_prelude_tests__dup2 {
    //! Purpose:
    //! Structural checks for the ftp prelude declarations.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The public function set is compared with the shared builtin catalog, so a
    //!   contract without a prelude function (or the reverse) fails here.
    //! - The extern block is compared with the bridge's exported symbols by name.

    use super::*;
    use crate::ftp_prelude::*;
    use elephc_chopper::syntax::parser::ast::StmtKind;
    use elephc_builtin_contract::{contracts, PhpModule};

    /// The top-level function names the prelude declares.
    fn declared_functions() -> Vec<String> {
        ftp_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    }

    /// The prelude declares exactly the catalogued `ftp_*` functions, and every other
    /// function is an `__elephc_ftp_*` helper.
    #[test]
    fn declares_exactly_the_catalogued_functions() {
        let declared = declared_functions();
        let mut public: Vec<&str> = declared
            .iter()
            .map(String::as_str)
            .filter(|name| !name.starts_with("__elephc_ftp_"))
            .collect();
        public.sort_unstable();
        let mut catalogued: Vec<&str> = contracts()
            .iter()
            .filter(|contract| contract.module == PhpModule::Ftp && !contract.internal)
            .map(|contract| contract.name)
            .collect();
        catalogued.sort_unstable();
        assert_eq!(public.len(), 36);
        assert_eq!(public, catalogued);
    }

    /// The surface has the session owner at the top level and `FTP\Connection` inside
    /// its namespace block, both final.
    #[test]
    fn declares_the_connection_class_in_its_namespace() {
        let declarations = ftp_declarations();
        let owner_is_final = declarations.iter().any(|stmt| {
            matches!(
                &stmt.kind,
                StmtKind::ClassDecl { name, is_final: true, .. } if name == "__elephc_ftp_session"
            )
        });
        assert!(owner_is_final, "the session owner must be a final top-level class");
        let namespaced: Vec<&Stmt> = declarations
            .iter()
            .filter_map(|stmt| match &stmt.kind {
                StmtKind::NamespaceBlock { name: Some(name), body } if name.as_str() == "FTP" => {
                    Some(body)
                }
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(namespaced.len(), 1);
        let StmtKind::ClassDecl {
            name,
            is_final,
            methods,
            ..
        } = &namespaced[0].kind
        else {
            panic!("namespace FTP must hold a class");
        };
        assert_eq!(name, "Connection");
        assert!(*is_final);
        assert!(methods.iter().any(|method| method.name == "__construct"));
        assert_ne!(namespaced[0].span.line, 0, "the class needs a synthetic span");
    }

    /// The bridge externs match its exports and stream helpers use the compiler runtime.
    #[test]
    fn extern_block_matches_the_bridge_exports() {
        let mut declared: Vec<String> = ftp_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::ExternFunctionDecl { name, library, .. } => {
                    if matches!(
                        name.as_str(),
                        "elephc_stream_path_has_user_wrapper" | "elephc_runtime_has_warning_handler"
                    ) {
                        assert!(library.is_none());
                        return None;
                    }
                    assert_eq!(library.as_deref(), Some("elephc_ftp"), "{name}");
                    Some(name)
                }
                _ => None,
            })
            .collect();
        declared.sort_unstable();
        let abi = include_str!("../crates/elephc-ftp/src/abi.rs");
        let mut exported: Vec<String> = abi
            .lines()
            .filter_map(|line| {
                let rest = line
                    .strip_prefix("pub unsafe extern \"C\" fn ")
                    .or_else(|| line.strip_prefix("pub extern \"C\" fn "))?;
                Some(rest.split('(').next().unwrap_or(rest).to_string())
            })
            .collect();
        exported.sort_unstable();
        assert!(exported.len() >= 40, "unexpected export count {}", exported.len());
        assert_eq!(declared, exported);
    }

    /// `--with-ftp` force-injects the surface for opaque dynamic eval source, and a
    /// program without the surface is left alone otherwise.
    #[test]
    fn injection_follows_use_or_force() {
        let mut inventory = elephc_core::prelude_inventory::PreludeInventory::new();
        let untouched = inject_if_used(Vec::new(), false, &mut inventory);
        assert!(untouched.is_empty());
        let forced = inject_if_used(Vec::new(), true, &mut inventory);
        assert!(forced.iter().any(|stmt| {
            matches!(&stmt.kind, StmtKind::FunctionDecl { name, .. } if name == "ftp_connect")
        }));
        assert!(forced
            .iter()
            .any(|stmt| matches!(&stmt.kind, StmtKind::NamespaceBlock { .. })));
    }
}

#[cfg(test)]
mod oracle_readline_prelude_tests__dup3 {
    //! Purpose:
    //! Detection tests for the readline prelude trigger.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Each fixture is parsed the way the pipeline parses user source, before name
    //!   resolution, which is the state the detector runs in.

    use super::*;
    use crate::readline_prelude::*;

    /// Parses `source` into the statement list the detector receives.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse")
    }

    /// A direct call, in any letter case or namespace, triggers injection.
    #[test]
    fn detects_function_calls() {
        assert!(program_uses_readline(&parse("<?php $line = readline('> ');")));
        assert!(program_uses_readline(&parse("<?php ReadLine_Add_History('x');")));
        assert!(program_uses_readline(&parse("<?php namespace App; \\readline_info();")));
        assert!(program_uses_readline(&parse("<?php namespace App; readline_list_history();")));
        assert!(program_uses_readline(&parse("<?php function f() { readline_redisplay(); }")));
    }

    /// A callable string or an existence probe is a reference too.
    #[test]
    fn detects_callable_strings_and_probes() {
        assert!(program_uses_readline(&parse("<?php var_dump(function_exists('readline'));")));
        assert!(program_uses_readline(&parse("<?php $f = 'readline_info'; $f();")));
        assert!(program_uses_readline(&parse("<?php array_map('readline_add_history', $lines);")));
    }

    /// The constant, look-alike user functions and unrelated programs stay bridge-free.
    #[test]
    fn ignores_programs_without_the_surface() {
        assert!(!program_uses_readline(&parse("<?php echo READLINE_LIB;")));
        assert!(!program_uses_readline(&parse("<?php function readline_helper() {} readline_helper();")));
        assert!(!program_uses_readline(&parse("<?php echo fgets(STDIN);")));
        assert!(!program_uses_readline(&parse("<?php echo 'hello';")));
    }
}

#[cfg(test)]
mod oracle_pgsql_prelude_tests__dup2 {
    use super::*;
    use crate::pgsql_prelude::*;

    /// The public PHP 8.0 functions return untyped resource values while their implementation
    /// signatures retain the private owner types needed by native calls and automatic cleanup.
    #[test]
    fn pgsql_legacy_profile_wraps_resources_without_exposing_modern_classes() {
        let program = crate::pgsql_prelude::legacy::declarations(crate::pgsql_prelude::build::declarations(
            elephc_core::php_version::PhpVersion::Php80,
        ));
        let public = program
            .iter()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::FunctionDecl {
                    name,
                    return_type,
                    params,
                    ..
                } if name == "pg_query" => Some((return_type, params)),
                _ => None,
            })
            .expect("public pg_query");
        assert!(public.0.is_none());
        assert!(public.1[0].1.is_none());
        assert!(program.iter().any(|stmt| matches!(&stmt.kind,
            StmtKind::NamespaceBlock{name:Some(name),..} if name.as_str()==OWNERS)));
        assert!(program.iter().all(|stmt| !matches!(&stmt.kind,
            StmtKind::NamespaceBlock{name:Some(name),..} if name.as_str().eq_ignore_ascii_case("PgSql"))));
        assert!(program.iter().any(|stmt| matches!(&stmt.kind,
            StmtKind::FunctionDecl{name, return_type:Some(TypeExpr::Union(types)),..}
                if name=="__elephc_pg80_pg_query" && types.iter().any(|ty|
                    matches!(ty, TypeExpr::Named(name) if name.as_str()=="__ElephcPg80\\Result")))));
    }
}

#[cfg(test)]
mod oracle_zip_prelude_tests {
    use super::*;
    use crate::zip_prelude::*;

    /// Global functions, imports, callable references and nested declarations enable injection.
    #[test]
    fn zip_detection_covers_php_name_positions() {
        for source in [
            "<?php zip_read($zip);",
            "<?php namespace App; zip_open();",
            "<?php use ZipArchive as Info; new Info();",
            "<?php use function zip_open as open; open();",
            "<?php $zip = \\zip_open(...);",
            "<?php function f(ZipArchive ...$infos): void {}",
            "<?php enum E { case A; public function inspect() { return new \\ZipArchive(); } }",
            "<?php new ReflectionFunction('zip_close');",
            r"<?php new \ReflectionFunction(function: '\ZiP_Close');",
            "<?php namespace App; use ReflectionFunction as Ref; new Ref('zip_read');",
            "<?php new ReflectionParameter(parameter: 'ZipArchive', function: 'zip_close');",
            "<?php var_dump(class_exists('ZipArchive'));",
            "<?php var_dump(extension_loaded('zip'));",
            "<?php var_dump(function_exists('zip_open'));",
            r"<?php fopen('zip://archive.zip#entry', 'rb');",
            r"<?php file_get_contents('zip://archive.zip#entry');",
            r"<?php file_get_contents('zip://' . __DIR__ . '/a.zip#e');",
            r"<?php include 'zip://archive.zip#entry';",
            r"<?php $path = 'zip://archive.zip#entry'; file_get_contents($path);",
            r"<?php $path = 'zip://' . __DIR__ . '/a.zip#e'; readfile($path);",
        ] {
            let tokens = elephc_chopper::syntax::lexer::tokenize(source).unwrap();
            let ast = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
            assert!(program_uses_zip(&ast), "{source}");
        }
    }

    /// User namespace declarations and constant-only programs never opt into the bridge.
    #[test]
    fn zip_detection_respects_local_symbols() {
        for source in [
            "<?php namespace App; function zip_open() { return 1; } zip_open();",
            "<?php \\App\\zip_open();",
            "<?php echo PHP_VERSION;",
            r"<?php new ReflectionFunction('App\zip_close');",
            "<?php namespace App; class ReflectionFunction { public function __construct(string $name) {} } new ReflectionFunction('zip_close');",
            "<?php function custom($zip_close) {} new ReflectionParameter(function: 'custom', parameter: 'zip_close');",
            r#"<?php echo "see docs at zip://example\n";"#,
        ] {
            let tokens = elephc_chopper::syntax::lexer::tokenize(source).unwrap();
            let ast = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
            assert!(!program_uses_zip(&ast), "{source}");
        }
    }
}

#[cfg(test)]
mod oracle_fileinfo_prelude_tests {
    use super::*;
    use crate::fileinfo_prelude::*;

    /// Global functions, imports, callable references and nested declarations enable injection.
    #[test]
    fn fileinfo_detection_covers_php_name_positions() {
        for source in [
            "<?php finfo_buffer($f, 'x');",
            "<?php namespace App; finfo_open();",
            "<?php use finfo as Info; new Info();",
            "<?php use function finfo_open as open; open();",
            "<?php $f = \\FINFO_OPEN(...);",
            "<?php function f(finfo ...$infos): void {}",
            "<?php enum E { case A; public function inspect() { return new \\finfo(); } }",
            "<?php new ReflectionFunction('finfo_close');",
            r"<?php new \ReflectionFunction(function: '\FiNfO_Close');",
            "<?php namespace App; use ReflectionFunction as Ref; new Ref('finfo_buffer');",
            "<?php new ReflectionParameter(parameter: 'finfo', function: 'finfo_close');",
        ] {
            let tokens = elephc_chopper::syntax::lexer::tokenize(source).unwrap();
            let ast = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
            assert!(program_uses_fileinfo(&ast), "{source}");
        }
    }

    /// User namespace declarations and constant-only programs never opt into the bridge.
    #[test]
    fn fileinfo_detection_respects_local_symbols() {
        for source in [
            "<?php namespace App; function finfo_open() { return 1; } finfo_open();",
            "<?php \\App\\finfo_open();",
            "<?php echo FILEINFO_MIME_TYPE;",
            r"<?php new ReflectionFunction('App\finfo_close');",
            "<?php namespace App; class ReflectionFunction { public function __construct(string $name) {} } new ReflectionFunction('finfo_close');",
            "<?php function custom($finfo_close) {} new ReflectionParameter(function: 'custom', parameter: 'finfo_close');",
        ] {
            let tokens = elephc_chopper::syntax::lexer::tokenize(source).unwrap();
            let ast = elephc_chopper::syntax::parser::parse(&tokens).unwrap();
            assert!(!program_uses_fileinfo(&ast), "{source}");
        }
    }
}

#[cfg(test)]
mod oracle_synthetic_class_tests__dup2 {
    use super::*;
    use crate::synthetic_class::*;

    /// MIGRATION ORACLE — run with `ELEPHC_ORACLE_PHP=<path.php>` and `ELEPHC_ORACLE_WHICH=<name>`
    /// to assert that a converted prelude rebuilds the same AST as the PHP text it replaced.
    /// Inert without the variables, so it costs nothing in normal runs.
    #[test]
    fn converted_prelude_matches_its_php_on_request() {
        let Ok(php_path) = std::env::var("ELEPHC_ORACLE_PHP") else {
            return;
        };
        let which = std::env::var("ELEPHC_ORACLE_WHICH").unwrap_or_default();
        let built = match which.as_str() {
            "pdo" => crate::pdo_prelude::build::pdo_declarations(
                elephc_core::php_version::PhpVersion::default(),
                crate::pdo_prelude::OptionalDrivers::from_build_environment(),
            ),
            "image" => crate::image_prelude::image_declarations(),
            "zip" => crate::zip_prelude::zip_declarations(),
            other => panic!("unknown prelude {other}"),
        };
        let php = std::fs::read_to_string(&php_path).expect("must read the PHP fixture");
        let tokens = elephc_chopper::syntax::lexer::tokenize(&php).expect("fixture must tokenize");
        let parsed = elephc_chopper::syntax::parser::parse_internal(&tokens).expect("fixture must parse");

        assert_eq!(built.len(), parsed.len(), "declaration count");
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            let label = match &built_stmt.kind {
                StmtKind::FunctionDecl { name, .. }
                | StmtKind::ClassDecl { name, .. }
                | StmtKind::ExternFunctionDecl { name, .. } => name.clone(),
                _ => "<other>".to_string(),
            };
            let left = strip_spans(&format!("{:?}", built_stmt));
            let right = strip_spans(&format!("{:?}", parsed_stmt));
            // The zip prelude deliberately marks the user-visible ZipArchive class as
            // real PHP source so var_dump() consults __debugInfo(); the parsed fixture is
            // internal. Normalize that intentional difference for the structural oracle.
            let left = if which == "zip" {
                left.replace("source_mode: Php", "source_mode: Internal")
            } else {
                left
            };
            if left != right {
                if let Ok(dir) = std::env::var("ELEPHC_ORACLE_DUMP") {
                    std::fs::write(format!("{dir}/built.txt"), left.replace("}, ", "},\n"))
                        .expect("dump built");
                    std::fs::write(format!("{dir}/parsed.txt"), right.replace("}, ", "},\n"))
                        .expect("dump parsed");
                }
                panic!("mismatch in {label}");
            }
        }
    }

    /// Always-on structural equality check for the hand-built zip prelude.
    ///
    /// `converted_prelude_matches_its_php_on_request` only runs when the oracle
    /// environment variables are set; this test binds the zip builder to its committed
    /// provenance file in every normal `cargo test` run.
    #[test]
    fn zip_prelude_matches_its_php_source() {
        let built = crate::zip_prelude::zip_declarations();
        let php_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/php_src/zip/prelude.php");
        let php = std::fs::read_to_string(php_path).expect("zip prelude fixture");
        let tokens = elephc_chopper::syntax::lexer::tokenize(&php).expect("zip prelude must tokenize");
        let parsed = elephc_chopper::syntax::parser::parse_internal(&tokens).expect("zip prelude must parse");

        assert_eq!(built.len(), parsed.len(), "zip declaration count");
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            let label = match &built_stmt.kind {
                StmtKind::FunctionDecl { name, .. }
                | StmtKind::ClassDecl { name, .. }
                | StmtKind::ExternFunctionDecl { name, .. } => name.clone(),
                _ => "<other>".to_string(),
            };
            let left = strip_spans(&format!("{:?}", built_stmt))
                .replace("source_mode: Php", "source_mode: Internal");
            let right = strip_spans(&format!("{:?}", parsed_stmt));
            assert_eq!(left, right, "zip prelude mismatch in {label}");
        }
    }

    /// Removes span payloads so a synthetic node and a parsed node compare on structure.
    fn strip_spans(rendered: &str) -> String {
        let mut cleaned = String::with_capacity(rendered.len());
        let mut rest = rendered;
        while let Some(at) = rest.find("Span {") {
            cleaned.push_str(&rest[..at]);
            cleaned.push_str("Span");
            let after = &rest[at..];
            let close = after.find('}').map(|end| end + 1).unwrap_or(after.len());
            rest = &after[close..];
        }
        cleaned.push_str(rest);
        cleaned
    }

    /// MIGRATION DRIVER — run with `ELEPHC_TRANSCRIBE_OUT=<path>` to dump the builder calls
    /// for a prelude still held as PHP text. Does nothing without the variable, so it is inert
    /// in normal runs.
    #[test]
    fn dump_prelude_on_request() {
        let Ok(out) = std::env::var("ELEPHC_TRANSCRIBE_OUT") else {
            return;
        };
        let which = std::env::var("ELEPHC_TRANSCRIBE_WHICH").unwrap_or_default();
        let source = match which.as_str() {
            "image_old" => std::fs::read_to_string(
                std::env::var("ELEPHC_TRANSCRIBE_IN").expect("ELEPHC_TRANSCRIBE_IN"),
            )
            .expect("must read the source"),
            "file" => std::fs::read_to_string(
                std::env::var("ELEPHC_TRANSCRIBE_IN").expect("ELEPHC_TRANSCRIBE_IN"),
            )
            .expect("must read the source"),
            // The FULL assembled mysqli source for one profile — the fragments are
            // concatenated after a single `<?php` header and version-gated there, so
            // feeding a fragment on its own would transcribe an unshippable subset.
            // `ELEPHC_TRANSCRIBE_VERSION` selects the profile (default: the newest,
            // which carries every gated member so the conditionals can be added by hand).
            "mysqli" => {
                let version = std::env::var("ELEPHC_TRANSCRIBE_VERSION")
                    .ok()
                    .map(|spelling| {
                        elephc_core::php_version::PhpVersion::ALL
                            .into_iter()
                            .find(|candidate| candidate.spelling() == spelling)
                            .unwrap_or_else(|| panic!("unknown PHP version {spelling}"))
                    })
                    .unwrap_or(elephc_core::php_version::PhpVersion::Php86);
                crate::mysqli_prelude::assembled_source_for_version(version)
            }
            other => panic!("unknown prelude {other}"),
        };
        let tokens = elephc_chopper::syntax::lexer::tokenize(&source).expect("prelude must tokenize");
        let parsed = elephc_chopper::syntax::parser::parse_internal(&tokens).expect("prelude must parse");
        let rendered = match std::env::var("ELEPHC_TRANSCRIBE_SPLIT") {
            Ok(aggregator) => transcribe_split(&parsed, &aggregator),
            Err(_) => transcribe(&parsed),
        };
        std::fs::write(&out, rendered).expect("must write the transcription");
    }

    /// Transcribing a program and comparing the ROUND TRIP is what makes this tool
    /// trustworthy: the emitted builder calls must rebuild the same AST. This checks the
    /// property on a program using the constructs the preludes are made of.
    ///
    /// The round trip cannot be run automatically — the output is Rust source, and compiling it
    /// requires pasting it in — so what is asserted here is that transcription SUCCEEDS on every
    /// node (the emitter panics otherwise) and that the output mentions each construct.
    #[test]
    fn transcribes_the_prelude_vocabulary_without_panicking() {
        let source = r#"<?php
extern "elephc_demo" {
    function elephc_demo_open(string $dsn): int;
}
extern function elephc_demo_probe(string $dsn): int;
class Demo implements Iterator {
    const MODE = 2;
    private int $handle;
    private $target;
    private static array $items = [];
    public function __construct(int $handle) {
        $this->handle = $handle;
        $this->target = null;
    }
    public static function collect(): void {
        self::$items[] = 1;
        self::$items[0] = 2;
        @file_get_contents("missing");
    }
    private function fail(string $message): void {
        if ($this->handle == 2) {
            throw new DemoException($message);
        }
        fwrite(STDERR, "err: " . $message . "\n");
    }
    public function run(?string $name = null, $flag = 1): string|bool {
        $_v = $name ?? "";
        for ($_i = 0; $_i < 3; $_i++) {
            $_v = $_v . strval($_i);
        }
        foreach ([1, 2] as $_k => $_x) {
            $_v = $_v . strval($_k);
        }
        return ($flag == 1) ? $_v : false;
    }
}
function demo_make(int $h) {
    return new Demo($h);
}
function demo_invoke(string $value): int {
    return ("strlen")($value);
}
function demo_adjust(): int {
    $_j = 1;
    $_j--;
    ++$_j;
    --$_j;
    return $_j;
}
function demo_suppress(string $path): string {
    return @file_get_contents($path);
}
function demo_match($value) {
    return match ($value) { 1, 2 => "one", default => match ($value) {} };
}
"#;
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        let parsed = elephc_chopper::syntax::parser::parse_internal(&tokens).expect("fixture must parse");
        let rendered = transcribe(&parsed);

        for needle in [
            "extern_fn(\"elephc_demo_open\", \"elephc_demo\")",
            "extern_fn_unbound(\"elephc_demo_probe\")",
            ".implements(\"Iterator\")",
            ".constant(\"MODE\"",
            ".private_prop(\"handle\"",
            ".private_untyped_prop(\"target\"",
            ".private()",
            "s_prop_assign(e_this()",
            "s_throw(e_new(\"DemoException\"",
            "e_null_coalesce",
            "s_for(",
            "s_foreach(",
            "s_self_static_prop_array_push(",
            "s_self_static_prop_array_assign(",
            "e_error_suppress(",
            "e_ternary(",
            "e_match(e_var(\"value\"), vec![(vec![e_int(1), e_int(2)], e_str(\"one\"))], Some(e_match(e_var(\"value\"), vec![], None)))",
            "t_union(vec![TypeExpr::Str, TypeExpr::Bool])",
            "t_nullable(TypeExpr::Str)",
            ".param_untyped_default(\"flag\"",
            "e_new(\"Demo\"",
            "e_expr_call(e_str(\"strlen\"), vec![e_var(\"value\")])",
            "e_post_dec(\"_j\")",
            "e_pre_inc(\"_j\")",
            "e_pre_dec(\"_j\")",
            "e_error_suppress(e_call(\"file_get_contents\", vec![e_var(\"path\")]))",
        ] {
            assert!(
                rendered.contains(needle),
                "transcription should mention {needle}\n--- output ---\n{rendered}"
            );
        }
    }
}

#[cfg(test)]
mod oracle_prelude_prune_tests {
    use super::*;
    use crate::prelude_prune::*;

    /// Collects the callable-slot literals of one source fixture.
    fn literals(source: &str) -> HashSet<String> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        let program = elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse");
        crate::prelude_prune::usage::collect(&program).callable_slot_literals
    }

    /// Verifies literals bound to user `callable` parameters, named arguments, callable
    /// variadics and `callable` returns (through conditional arms) are collected, and that
    /// data arguments and spreads are not.
    #[test]
    fn collects_literals_bound_to_user_callable_positions() {
        let found = literals(
            r#"<?php
function apply(string $label, callable $f, callable ...$rest) {}
function pick(int $n): callable { return $n > 0 ? "gmp_abs" : match ($n) { 0 => "gmp_neg", default => "strlen" }; }
class Box { public function run(?callable $f) {} }
apply("gmp_add", "xml_parse_into_struct", "ucfirst", extra: "lcfirst");
apply(f: "md5", label: "trim");
(new Box())->run("strrev");
apply(...["bin2hex", "sha1"]);
"#,
        );
        for name in ["xml_parse_into_struct", "ucfirst", "lcfirst", "md5", "strrev", "gmp_abs", "gmp_neg", "strlen"] {
            assert!(found.contains(name), "missing {name} in {found:?}");
        }
        for name in ["gmp_add", "trim", "bin2hex", "sha1"] {
            assert!(!found.contains(name), "unexpected {name} in {found:?}");
        }
    }

    /// Verifies literals passed through syntactically named value calls (a first-class callable
    /// in a pipe or a call, a fresh object's `__invoke`) and literal concatenations count, while a
    /// call through a variable never does, even beside a closure that declares `callable`.
    #[test]
    fn records_only_named_value_call_targets() {
        let found = literals(
            r#"<?php
class Box { public function __invoke(string $label, callable $fn) {} }
function apply(callable $f) {}
$piped = "gmp_neg" |> apply(...);
(apply(...))("gmp_sqrt");
(new Box())("gmp_add", "gmp_abs");
apply("gmp_" . "sub");
$accept = function (callable $f) {};
$text = function (string $s) { return $s; };
echo $text("xml_parser_create");
$accept("gmp_and");
"#,
        );
        for name in ["gmp_neg", "gmp_sqrt", "gmp_abs", "gmp_sub"] {
            assert!(found.contains(name), "missing {name} in {found:?}");
        }
        for name in ["gmp_add", "xml_parser_create", "gmp_and"] {
            assert!(!found.contains(name), "unexpected {name} in {found:?}");
        }
    }

    /// Verifies a literal behind an assignment counts only when the target is a plain variable or
    /// a property: an element write may be a string-offset write before types, which evaluates
    /// to one byte, never to the callback name it writes.
    #[test]
    fn looks_through_variable_and_property_assignments_only() {
        let found = literals(
            r#"<?php
function apply(callable $f) {}
function pick(): callable|string { $s = "x"; return ($s[0] = "xml_parse_into_struct"); }
$s = "x";
apply($s[0] = "gmp_abs");
apply($name = "gmp_neg");
class Box { public $cb; }
$box = new Box();
apply($box->cb = "gmp_sqrt");
"#,
        );
        assert!(found.contains("gmp_neg"), "{found:?}");
        assert!(found.contains("gmp_sqrt"), "{found:?}");
        assert!(!found.contains("gmp_abs"), "{found:?}");
        assert!(!found.contains("xml_parse_into_struct"), "{found:?}");
    }

    /// Verifies a call that names its class binds that class's own method, so ordinary text
    /// passed to a same-named method of another class records nothing, while an object call
    /// and an inherited method still match by name.
    #[test]
    fn named_class_calls_bind_their_own_method() {
        let found = literals(
            r#"<?php
class Runner { public static function take(callable $f) {} public function __construct(callable $f) {} }
class Text { public static function take(string $s) { return $s; } public function __construct(string $s) {} }
class Child extends Runner {}
Text::take("xml_parse_into_struct");
new Text("gmp_add");
Runner::take("gmp_abs");
new Runner("gmp_neg");
Child::take("gmp_sqrt");
$o = new Text("x");
$o->take("gmp_sub");
"#,
        );
        for name in ["gmp_abs", "gmp_neg", "gmp_sqrt", "gmp_sub"] {
            assert!(found.contains(name), "missing {name} in {found:?}");
        }
        for name in ["xml_parse_into_struct", "gmp_add"] {
            assert!(!found.contains(name), "unexpected {name} in {found:?}");
        }
    }

    /// Verifies a class or function called through an import alias binds the imported
    /// declaration's callable slots, even when an unrelated declaration shares the alias name,
    /// and that the alias reaches neither a fully qualified call nor another namespace.
    #[test]
    fn import_aliases_keep_the_imported_callable_slots() {
        let found = literals(
            r#"<?php
namespace A { class Runner { public static function take(callable $f) {} public function __construct(callable $f) {} } function apply(callable $f) {} }
namespace B { class Alias { public static function take(string $s) { return $s; } public function __construct(string $s) {} } function run(string $s) {} }
namespace C {
use A\Runner as Alias;
use function A\apply as run;
Alias::take("gmp_abs");
new Alias("gmp_neg");
run("gmp_sqrt");
\B\Alias::take("xml_parse_into_struct");
\B\run("xml_parser_create");
}
namespace D {
Alias::take("xml_set_object");
new Alias("xml_parser_free");
run("xml_parse");
}
"#,
        );
        for name in ["gmp_abs", "gmp_neg", "gmp_sqrt"] {
            assert!(found.contains(name), "missing {name} in {found:?}");
        }
        for name in [
            "xml_parse_into_struct", "xml_parser_create", "xml_set_object", "xml_parser_free",
            "xml_parse",
        ] {
            assert!(!found.contains(name), "unexpected {name} in {found:?}");
        }
    }

    /// Verifies a namespaced callback string keeps its namespace, so a user function named like
    /// a builtin (`Vendor\xml_parser_create`) never reads as the global builtin.
    #[test]
    fn keeps_the_namespace_of_a_callable_literal() {
        let found = literals(
            r#"<?php
function apply(callable $f) {}
apply("Vendor\\xml_parser_create");
apply("\\gmp_abs");
"#,
        );
        assert!(found.contains("vendor\\xml_parser_create"), "{found:?}");
        assert!(!found.contains("xml_parser_create"), "{found:?}");
        assert!(found.contains("gmp_abs"), "{found:?}");
    }
}

#[cfg(test)]
mod oracle_web_prelude_tests__dup2 {
    use super::*;
    use elephc_chopper::syntax::parser::ast::Program;
    use crate::prelude_prune::usage;
    use crate::web_prelude::{inject_if_web, PhpVersion};

    /// Injects the actual web bootstrap and reports whether it enumerates the process environment.
    fn populates_environment(source: &str) -> bool {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture tokenizes");
        let program: Program = elephc_chopper::syntax::parser::parse(&tokens).expect("fixture parses");
        let injected = inject_if_web(
            program,
            true,
            PhpVersion::Php85,
            &[],
            &mut Default::default(),
            None,
        );
        usage::collect(&injected).references("elephc_web_env_count")
    }

    /// Environment-independent handlers avoid enumeration even with dynamic callbacks or probes.
    #[test]
    fn web_environment_population_skips_unobserved_values() {
        for source in [
            "<?php echo 'ok';",
            "<?php echo getenv('PATH');",
            "<?php echo $_SERVER['REQUEST_METHOD'];",
            "<?php $_env = []; echo count($_env);",
            "<?php $fn = 'strlen'; echo $fn('ok');",
            "<?php $fn = 'strlen'; echo $fn('compact');",
            "<?php $fn = fn() => 'ok'; echo $fn();",
            "<?php echo 'ok' |> strlen(...);",
            "<?php $fn = 'strlen'; echo function_exists($fn);",
            "<?php function unused(callable $callback) { $callback(); } echo 'ok';",
            "<?php class Config { public function map(callable $callback) { $callback(); } } echo 'ok';",
        ] {
            assert!(!populates_environment(source), "{source}");
        }
    }

    /// Reads, named storage, callbacks, hooks, and indirect observers retain eager population.
    #[test]
    fn web_environment_population_keeps_observable_values() {
        for source in [
            "<?php echo $_ENV['PATH'];",
            "<?php function env_value() { return $_ENV['PATH']; } echo env_value();",
            "<?php $fn = fn() => $_ENV['PATH']; echo $fn();",
            "<?php class Config { public string $path { get => $_ENV['PATH']; } }",
            "<?php echo $GLOBALS['_ENV']['PATH'];",
            "<?php $_ENV['local'] = 'value';",
            "<?php $_ENV[] = 'value';",
            "<?php $values = []; $_ENV =& $values;",
            "<?php function inspect_env() { global $_ENV; }",
            "<?php $fn = function () use (&$_ENV) {};",
            "<?php eval('echo 1;');",
            "<?php eval($argv[1]);",
            "<?php $fn = 'eval'; $fn($code);",
            "<?php $fn = 'ev' . 'al'; $fn($code);",
            "<?php $prefix = 'ev'; $fn = $prefix . 'al'; $fn($code);",
            "<?php $fn = 'evaX'; ($fn[3] = 'l'); $fn($code);",
            "<?php $fn = 'evaX'; $ignored = $fn[3] = 'l'; $fn($code);",
            "<?php function invoke(string $fn, string $code) { $fn($code); } invoke($callback, $source);",
            "<?php $fn = 'strlen'; replace($fn); $fn($code);",
            "<?php $fn = 'strlen'; $fn |> replace(...); $fn($code);",
            "<?php $fn = 'get_defined_vars'; $fn();",
            "<?php $code |> 'eval';",
            "<?php echo count(get_defined_vars());",
            "<?php use function get_defined_vars as vars; echo count(vars());",
            "<?php echo count(compact('_ENV'));",
        ] {
            assert!(populates_environment(source), "{source}");
        }
    }
}

#[cfg(test)]
mod oracle_prelude_prune_tests__dup2 {
    use super::*;
    use crate::prelude_prune::*;
    use elephc_chopper::syntax::parser::ast::Program;

    /// Parses one tagged fixture without resolution or optimization passes.
    fn parse(source: &str) -> Program {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse")
    }

    /// Literal XML handlers retain their bodies without activating unrelated native bridges.
    #[test]
    fn literal_xml_handlers_do_not_activate_tokenizer() {
        let program = parse(include_str!("../scripts/ci/fixtures/ios-xml-link/main.php"));
        assert!(!crate::tokenizer_prelude::program_uses_surface(&program));
        assert!(!collect(&program).dynamic_function_call);

        let observing = parse("<?php xml_set_character_data_handler($parser, function () { echo $_ENV['PATH']; });");
        assert!(!crate::tokenizer_prelude::program_uses_surface(&observing));
        assert!(crate::web_prelude::program_observes_environment(&observing));

        let opaque = parse("<?php xml_set_character_data_handler($parser, $callback);");
        assert!(crate::tokenizer_prelude::program_uses_surface(&opaque));
        assert!(crate::web_prelude::program_observes_environment(&opaque));
    }

    /// A known callback cannot hide an opaque callback slot or a dynamic method target.
    #[test]
    fn literal_callback_slots_preserve_opaque_siblings() {
        for source in [
            "<?php xml_set_element_handler($parser, function () {}, $callback);",
            "<?php xml_set_element_handler($parser, $callback, function () {});",
            "<?php xml_set_element_handler($parser, 'start_handler', $callback);",
            "<?php xml_set_element_handler($parser, function () {}, ...$handlers);",
            "<?php xml_set_element_handler(parser: $parser, start_handler: function () {}, end_handler: $callback);",
            "<?php xml_set_character_data_handler($parser, function () use ($callback) { $callback(); });",
            "<?php call_user_func($callback, function () { return 1; });",
            "<?php $object->$method(function () { return 1; });",
            "<?php $object?->$method(function () { return 1; });",
        ] {
            let program = parse(source);
            assert!(collect(&program).dynamic_function_call, "{source}");
            assert!(crate::tokenizer_prelude::program_uses_surface(&program), "{source}");
        }
        let usage = collect(&parse("<?php eval('call_user_func($callback, function () {});');"));
        assert!(usage.introspects);
    }

    /// Disabled XML handlers and known callback slots retain precise symbol references.
    #[test]
    fn literal_callback_slots_keep_disabled_xml_handlers_precise() {
        for source in [
            "<?php xml_set_element_handler($parser, function () {}, null);",
            "<?php xml_set_element_handler($parser, null, function () {});",
            "<?php xml_set_character_data_handler($parser, null);",
            "<?php call_user_func(function ($value) {}, $unknownData);",
            "<?php usort($array, function ($a, $b) { return 0; });",
        ] {
            let program = parse(source);
            assert!(!collect(&program).dynamic_function_call, "{source}");
            assert!(!crate::tokenizer_prelude::program_uses_surface(&program), "{source}");
        }
        let usage = collect(&parse("<?php xml_set_element_handler($parser, 'start_handler', 'end_handler');"));
        assert!(usage.references("start_handler"));
        assert!(usage.references("end_handler"));
    }

    /// Autoload registration preserves the complete prelude without implying a callback invoke.
    #[test]
    fn autoload_registration_preserves_introspection_without_callback_demand() {
        for source in [
            "<?php spl_autoload_register();",
            "<?php spl_autoload_register(function ($class) { require __DIR__ . '/' . $class . '.php'; });",
            "<?php spl_autoload_register('loader');",
        ] {
            let program = parse(source);
            let usage = collect(&program);
            assert!(usage.introspects, "{source}");
            assert!(!usage.dynamic_function_call, "{source}");
            assert!(!crate::web_prelude::program_observes_environment(&program), "{source}");
        }
        let import = parse("<?php use function spl_autoload_register as reg;");
        assert!(!crate::web_prelude::program_observes_environment(&import));
        let observer = parse("<?php spl_autoload_register(function () { echo $_ENV['PATH']; });");
        assert!(crate::web_prelude::program_observes_environment(&observer));
    }

    /// Removing an autoload hook does not invoke or dynamically discover the supplied callable.
    #[test]
    fn autoload_unregistration_does_not_invoke_callbacks() {
        for source in [
            "<?php spl_autoload_unregister('loader');",
            "<?php spl_autoload_unregister($callback);",
            "<?php use function spl_autoload_unregister as unreg;",
        ] {
            let program = parse(source);
            let usage = collect(&program);
            assert!(!usage.introspects, "{source}");
            assert!(!usage.dynamic_function_call, "{source}");
            assert!(!crate::tokenizer_prelude::program_uses_surface(&program), "{source}");
            assert!(!crate::web_prelude::program_observes_environment(&program), "{source}");
        }
    }

    /// A literal eval contributes the names and literals of its source and is not introspection.
    #[test]
    fn literal_eval_is_collected_as_inline_code() {
        let usage = collect(&parse(
            "<?php eval('throw new DomainException(\"x\"); echo imagecreate(1, 1);');",
        ));
        assert!(!usage.introspects);
        assert!(!usage.scanning_eval_fragment);
        assert!(usage.classes.contains("domainexception"));
        assert!(usage.references("imagecreate"));
    }

    /// A runtime-sourced eval, an unparsable literal, and a runtime include inside a literal
    /// fragment are all introspection: nothing the walk can read names what they reach.
    #[test]
    fn opaque_evals_remain_introspection() {
        for source in [
            "<?php eval($argv[1]);",
            "<?php eval('not php at all');",
            "<?php eval('include \"part.php\";');",
        ] {
            let usage = collect(&parse(source));
            assert!(usage.introspects, "{source}");
            assert!(!usage.scanning_eval_fragment, "{source}");
        }
    }

    /// A computed call inside a literal fragment is introspection: the interpreter resolves it
    /// against whatever was registered, with no literal fallback roots to lean on.
    #[test]
    fn literal_eval_dynamic_call_is_introspection() {
        let usage = collect(&parse("<?php eval('$f = \"strlen\"; echo $f(\"x\");');"));
        assert!(usage.introspects);
        assert!(usage.dynamic_function_call);
    }

    /// A computed call outside the fragment stays a plain dynamic call even when a literal eval
    /// is present, so the fragment scan does not retroactively reclassify inline code.
    #[test]
    fn inline_dynamic_call_beside_a_literal_eval_stays_a_dynamic_call() {
        let usage = collect(&parse("<?php $f = $argv[1]; $f(); eval('echo 1;');"));
        assert!(!usage.introspects);
        assert!(usage.dynamic_function_call);
    }

    /// A computed call inside the fragment is introspection even when inline code already made
    /// one: the fragment is judged on its own calls, not on the flags it inherited.
    #[test]
    fn literal_eval_dynamic_call_after_an_inline_one_is_still_introspection() {
        let usage = collect(&parse(
            "<?php $f = 'strlen'; $f('x'); eval('$p = $argv[1]; echo $p($argv[2]) ? \"yes\" : \"no\";');",
        ));
        assert!(usage.introspects);
        assert!(usage.dynamic_function_call);
    }

    /// An array callable with an opaque receiver, `Closure::fromCallable` with a computed
    /// argument, and a runtime include expression are introspection inside a fragment, while
    /// the fully literal pair stays a plain reference.
    #[test]
    fn literal_eval_opaque_callables_and_include_values_are_introspection() {
        for source in [
            "<?php eval('class F {} $c = $argv[1]; $a = $c::fromArray([1]); echo count($a);');",
            "<?php eval('echo call_user_func([$argv[1], \"fromArray\"], [1]);');",
            "<?php eval('$c = Closure::fromCallable($argv[1]); echo $c();');",
            "<?php eval('$result = require \"part.php\"; echo $result;');",
        ] {
            let usage = collect(&parse(source));
            assert!(usage.introspects, "{source}");
        }
        let usage = collect(&parse("<?php eval('echo call_user_func([\"SplFixedArray\", \"fromArray\"], [1]);');"));
        assert!(!usage.introspects);
        assert!(usage.classes.contains("splfixedarray"));
        let usage = collect(&parse("<?php $o = new SplStack(); call_user_func([$o, 'push'], 1);"));
        assert!(!usage.introspects);
    }

    /// A function the fragment declares is recorded by name, so a builtin of that name stays
    /// registered for the interpreter to refuse the duplicate.
    #[test]
    fn literal_eval_declared_functions_are_recorded() {
        let usage = collect(&parse("<?php eval('function strlen(string $s): int { return 1; }');"));
        assert!(usage.references("strlen"));
        assert!(!usage.introspects);
    }

    /// A class, interface, trait or enum the fragment declares is recorded by name for the same
    /// reason, without turning the fragment into introspection.
    #[test]
    fn literal_eval_declared_class_likes_are_recorded() {
        let usage = collect(&parse(
            "<?php eval('class SplStack {} interface DateTimeInterface {} trait Fiber {} enum Generator {}');",
        ));
        for name in ["splstack", "datetimeinterface", "fiber", "generator"] {
            assert!(usage.classes.contains(name), "{name}");
        }
        assert!(!usage.introspects);
        let usage = collect(&parse("<?php eval('interface Child extends DateTimeInterface {}');"));
        assert!(usage.classes.contains("datetimeinterface"));
        assert!(!usage.introspects);
    }
}

#[cfg(test)]
mod oracle_ftp_prelude_tests__dup3 {
    //! Purpose:
    //! Detection tests for the ftp prelude trigger.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Each fixture is parsed the way the pipeline parses user source, before name
    //!   resolution, which is the state the detector runs in.

    use super::*;
    use crate::ftp_prelude::*;

    /// Parses `source` into the statement list the detector receives.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = elephc_chopper::syntax::lexer::tokenize(source).expect("fixture must tokenize");
        elephc_chopper::syntax::parser::parse(&tokens).expect("fixture must parse")
    }

    /// A direct call, in any letter case or namespace, triggers injection.
    #[test]
    fn detects_function_calls() {
        assert!(program_uses_ftp(&parse("<?php $c = ftp_connect('host');")));
        assert!(program_uses_ftp(&parse("<?php $c = FTP_Connect('host');")));
        assert!(program_uses_ftp(&parse("<?php namespace App; $c = \\ftp_ssl_connect('host');")));
        assert!(program_uses_ftp(&parse("<?php function f($c) { return ftp_pwd($c); }")));
    }

    /// A callable string or an existence probe is a reference too.
    #[test]
    fn detects_callable_strings_and_probes() {
        assert!(program_uses_ftp(&parse("<?php var_dump(function_exists('ftp_connect'));")));
        assert!(program_uses_ftp(&parse("<?php array_map('ftp_close', $connections);")));
    }

    /// The class is referenced by a type, `instanceof`, `new`, an import or a class probe.
    #[test]
    fn detects_the_connection_class() {
        assert!(program_uses_ftp(&parse("<?php function f(FTP\\Connection $c) {}")));
        assert!(program_uses_ftp(&parse("<?php var_dump($x instanceof \\FTP\\Connection);")));
        assert!(program_uses_ftp(&parse("<?php use FTP\\Connection; function f(Connection $c) {}")));
        assert!(program_uses_ftp(&parse("<?php new FTP\\Connection();")));
        assert!(program_uses_ftp(&parse("<?php var_dump(class_exists('FTP\\\\Connection'));")));
    }

    /// Constants, look-alike user functions and unrelated programs stay bridge-free.
    #[test]
    fn ignores_programs_without_the_surface() {
        assert!(!program_uses_ftp(&parse("<?php echo FTP_BINARY, FTP_ASCII;")));
        assert!(!program_uses_ftp(&parse("<?php function ftp_helper() {} ftp_helper();")));
        assert!(!program_uses_ftp(&parse("<?php echo file_get_contents('ftp://example.org/x');")));
        assert!(!program_uses_ftp(&parse("<?php echo 'hello';")));
    }
}


mod oracle_pgsql_legacy {
    use super::*;
#[test]
    fn pgsql_legacy_profile_wraps_resources_without_exposing_modern_classes() {
        let program = crate::pgsql_prelude::legacy::declarations(crate::pgsql_prelude::build::declarations(
            elephc_core::php_version::PhpVersion::Php80,
        ));
        let public = program
            .iter()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::FunctionDecl {
                    name,
                    return_type,
                    params,
                    ..
                } if name == "pg_query" => Some((return_type, params)),
                _ => None,
            })
            .expect("public pg_query");
        assert!(public.0.is_none());
        assert!(public.1[0].1.is_none());
        assert!(program.iter().any(|stmt| matches!(&stmt.kind,
            StmtKind::NamespaceBlock{name:Some(name),..} if name.as_str()==OWNERS)));
        assert!(program.iter().all(|stmt| !matches!(&stmt.kind,
            StmtKind::NamespaceBlock{name:Some(name),..} if name.as_str().eq_ignore_ascii_case("PgSql"))));
        assert!(program.iter().any(|stmt| matches!(&stmt.kind,
            StmtKind::FunctionDecl{name, return_type:Some(TypeExpr::Union(types)),..}
                if name=="__elephc_pg80_pg_query" && types.iter().any(|ty|
                    matches!(ty, TypeExpr::Named(name) if name.as_str()=="__ElephcPg80\\Result")))));
    }
}

