//! Purpose:
//! Structural parity gates for registry visibility, extension classification,
//! strict-PHP behavior, and compiler prelude usage.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (unit test module).
//!
//! Key details:
//! - Registry signatures are authoritative; no parallel name-based golden table exists.
//! - Extension and internal visibility derive from shared contracts.

use crate::builtins::registry;
use elephc_builtin_contract::{
    aot_signature_profile, aot_support, Area, BackendImplementation, BackendSupport,
    BuiltinContract, DefaultSpec, PhpModule, TypeSpec,
};

/// Keeps variadic passing modes in the AOT signature aligned with the shared contract.
#[test]
fn builtin_variadic_reference_modes_match_contracts() {
    for name in registry::names() {
        let def = registry::lookup(name).expect("registered builtin");
        if def.spec.variadic.is_some() {
            assert_eq!(def.ref_params.last().copied(), Some(def.spec.variadic_by_ref),
                "{name} variadic passing mode");
        }
    }
}

/// Returns the PHP-visible extension builtins a prelude must never call directly.
fn php_visible_extension_builtins() -> Vec<String> {
    let mut names: Vec<String> = vec!["buffer_new".to_string()];
    for name in registry::names() {
        let def = registry::lookup(name).expect("names() yields registered builtins");
        if def.spec.extension && !def.spec.internal {
            names.push(def.name.to_string());
        }
    }
    names
}

/// Returns the sodium mutators whose by-reference storage stays untyped for php-src's own checks.
fn sodium_by_ref_storage(name: &str) -> bool {
    matches!(
        name,
        "sodium_add"
            | "sodium_crypto_generichash_final"
            | "sodium_crypto_generichash_update"
            | "sodium_crypto_secretstream_xchacha20poly1305_pull"
            | "sodium_crypto_secretstream_xchacha20poly1305_push"
            | "sodium_crypto_secretstream_xchacha20poly1305_rekey"
            | "sodium_increment"
            | "sodium_memzero"
    )
}

/// Every injected prelude's declarations, as the AST the pipeline really injects.
///
/// All are built in Rust except `curl_prelude`, which still tokenizes and parses PHP text
/// at injection time; this function parses it exactly as the pipeline does so both kinds of
/// surface sit inside the same structural audits.
fn injected_prelude_programs() -> Vec<(&'static str, crate::parser::ast::Program)> {
    let mut built = vec![
        ("bcmath_prelude", crate::bcmath_prelude::bcmath_declarations()),
        ("sodium_prelude", crate::sodium_prelude::declarations()),
        ("password_prelude", crate::password_prelude::declarations()),
        ("hash_prelude", crate::hash_prelude::hash_declarations()),
        ("core_prelude", crate::core_prelude::core_declarations()),
        (
            "parse_str_prelude",
            crate::parse_str_prelude::parse_str_declarations(&Default::default()),
        ),
        ("pack_prelude", crate::pack_prelude::pack_declarations()),
        ("locale_prelude", crate::locale_prelude::locale_declarations()),
        ("random_prelude", crate::random_prelude::random_declarations()),
        ("tz_prelude", crate::tz_prelude::tz_declarations()),
        (
            "var_export_prelude",
            crate::var_export_prelude::var_export_declarations(),
        ),
        (
            "list_id_prelude",
            crate::list_id_prelude::list_id_declarations(),
        ),
        (
            "locale_prelude",
            crate::locale_prelude::locale_declarations(),
        ),
        (
            "pdo_prelude",
            crate::pdo_prelude::build::pdo_declarations(
                crate::php_version::PhpVersion::default(),
                crate::pdo_prelude::OptionalDrivers::from_build_environment(),
            ),
        ),
        ("image_prelude", crate::image_prelude::image_declarations()),
        ("intl_prelude", crate::intl::declaration_program()),
        ("curl_prelude", parsed_curl_prelude()),
        ("xml_prelude", crate::xml_prelude::xml_declarations()),
        ("simplexml_prelude", crate::simplexml_prelude::declarations()),
        ("dom_html_prelude", crate::dom_html_prelude::declarations()),
        ("tidy_prelude", crate::tidy_prelude::tidy_declarations()),
        (
            "filter_prelude",
            crate::filter_prelude::filter_declarations(
                crate::filter_prelude::request::FilterDefault::default(),
                true,
                false,
            ),
        ),
        (
            "pgsql_prelude",
            crate::pgsql_prelude::inject(
                vec![], crate::php_version::PhpVersion::Php86, &[],
                &mut crate::optimize::reachability::PreludeInventory::new(),
            ),
        ),
        ("sysv_prelude", crate::sysv_prelude::declarations("", 10000)),
        ("fileinfo_prelude", crate::fileinfo_prelude::fileinfo_declarations()),
        ("ftp_prelude", crate::ftp_prelude::ftp_declarations()),
        ("readline_prelude", crate::readline_prelude::readline_declarations()),
        ("tokenizer_prelude", crate::tokenizer_prelude::tokenizer_declarations(134_217_728, crate::tokenizer_prelude::IniMemorySource::None)),
        ("zip_prelude", crate::zip_prelude::zip_declarations()),
        ("testing_prelude", crate::testing_prelude::testing_declarations()),
        (
            "version_prelude",
            crate::version_prelude::version_declarations(
                &["zend_version", "php_sapi_name", "ini_restore", "uniqid", "get_debug_type", "socket_set_timeout"],
                crate::web_prelude::PhpVersion::Php85,
                true,
            ),
        ),
        ("pcre_prelude", crate::pcre_prelude::pcre_declarations()),
        (
            "opcache_prelude(env)",
            crate::opcache_prelude::env_override_declarations(),
        ),
        (
            "opcache_prelude(ini)",
            crate::opcache_prelude::ini_helper_declarations(
                crate::web_prelude::PhpVersion::Php85,
                &[],
            ),
        ),
        (
            "opcache_prelude(state)",
            crate::opcache_prelude::build::state_helper_decls(),
        ),
        ("opcache_prelude(api)", opcache_api_program()),
        (
            "opcache_prelude(cli-ini)",
            vec![
                crate::opcache_prelude::build::cli_ini_get_decl(),
                crate::opcache_prelude::build::cli_ini_set_decl(),
                crate::shared_ini_prelude::alter_declaration(),
            ],
        ),
        (
            "web_prelude",
            crate::web_prelude::build::web_declarations(
                crate::web_prelude::PhpVersion::Php85,
                &[],
                crate::web_prelude::SuperglobalNeeds::ALL,
            ),
        ),
        ("web_prelude(wrap)", vec![crate::web_prelude::web_wrap_stmt()]),
        ("web_application", crate::web_prelude::application::declarations()),
        ("strtok_prelude", crate::strtok_prelude::declarations()),
        (
            "proc_prelude",
            crate::proc_prelude::declarations(),
        ),
        ("csv_prelude", crate::csv_prelude::declarations()),
        ("exec_prelude", crate::exec_prelude::declarations()),
        ("stream_select_prelude", crate::stream_select_prelude::declarations()),
        ("min_max_prelude", crate::min_max_prelude::declarations()),
        ("count_recursive_prelude", crate::count_recursive_prelude::declarations()),
        (
            "numeric_string_arg_prelude",
            crate::numeric_string_arg_prelude::declarations(),
        ),
        (
            "array_fill_keys_prelude",
            crate::array_fill_keys_prelude::declarations(),
        ),
        (
            "version_compare_prelude",
            crate::version_compare_prelude::declarations(),
        ),
        // Built from the program's classes; an empty program still declares the entry points.
        ("implode_prelude", crate::implode_prelude::declarations()),
        ("array_sum_prelude", crate::array_sum_prelude::declarations()),
        ("array_pad_prelude", crate::array_pad_prelude::declarations()),
        ("dynamic_define_prelude", crate::dynamic_define_prelude::declarations()),
        ("preg_array_prelude", crate::preg_array_prelude::declarations()),
        ("parse_ini_prelude", crate::parse_ini_prelude::declarations()),
        ("array_edge_prelude", crate::array_edge_prelude::declarations()),
        ("array_gradual_prelude", crate::array_gradual_prelude::declarations()),
        ("array_ucompare_prelude", crate::array_ucompare_prelude::declarations()),
    ];
    // The mysqli prelude is a second bridge surface built as Rust AST like the others; the
    // gate must cover its `__elephc_*` internal-alias discipline too. The shared `elephc_pdo`
    // extern block declares only symbols and calls nothing, and the PDO build above already
    // carries it, so it needs no separate entry. The NEWEST profile is audited: the mysqli
    // surface only ever grows (`mysqli_quote_string` is PHP 8.6+), so it declares every
    // contracted function.
    built.push((
        "mysqli_prelude",
        crate::mysqli_prelude::build::mysqli_declarations(crate::php_version::PhpVersion::Php86),
    ));
    built
}

/// The eight PHP-visible `opcache_*` declarations, obtained by injecting the OPcache prelude
/// into a program that references every one of them (the injector declares on demand, so
/// no single builder returns the whole surface).
fn opcache_api_program() -> crate::parser::ast::Program {
    let source = "<?php opcache_get_configuration(); opcache_reset(); opcache_get_status(); \
                  opcache_is_script_cached('a.php'); opcache_invalidate('a.php'); \
                  opcache_compile_file('a.php'); opcache_is_script_cached_in_file_cache('a.php'); \
                  opcache_jit_blacklist(null);";
    let tokens = crate::lexer::tokenize(source).expect("opcache probe must tokenize");
    let program = crate::parser::parse(&tokens).expect("opcache probe must parse");
    let mut inventory = crate::optimize::reachability::PreludeInventory::new();
    let (program, _sites) = crate::opcache_prelude::inject_if_used(
        program,
        crate::php_version::PhpVersion::Php85,
        false,
        None,
        &[],
        &[],
        None,
        false,
        false,
        &crate::opcache_prelude::AutoloadedFunctions::default(),
        &mut inventory,
    );
    // Keep the injected declarations only: the probe's own call statements are not prelude
    // code and must not enter the call-site audits.
    program
        .into_iter()
        .filter(|stmt| {
            matches!(
                stmt.kind,
                crate::parser::ast::StmtKind::FunctionDecl { .. }
                    | crate::parser::ast::StmtKind::Synthetic(_)
            )
        })
        .collect()
}

/// Parses `CURL_PRELUDE_SRC` exactly as `curl_prelude::inject_if_used_for_version` does.
fn parsed_curl_prelude() -> crate::parser::ast::Program {
    let tokens = crate::lexer::tokenize(crate::curl_prelude::CURL_PRELUDE_SRC)
        .expect("curl prelude must tokenize");
    crate::parser::parse_internal(&tokens).expect("curl prelude must parse")
}

/// Every injected prelude rendered back to PHP source, for the two audits that read
/// DECLARATION TEXT rather than call sites.
///
/// The signature audits compare a declared parameter's type spelling and its default
/// EXPRESSION against the catalog, and `crate::synthetic_class::print` is the faithful
/// rendering of a built program — `printing_round_trips` re-parses its output and compares
/// node for node over every built prelude, so an assertion made against this text is as
/// strong as one made against hand-written source. The curl prelude contributes its real
/// source, which is the artifact in its case.
///
/// `prelude_contracts_match_their_injected_signatures` requires each
/// `BackendImplementation::Prelude` contract to be declared by exactly one of these, so a
/// second prelude quietly redeclaring a name is a failure, not a coin toss.
fn prelude_sources() -> Vec<(&'static str, String)> {
    injected_prelude_programs()
        .into_iter()
        .map(|(name, program)| {
            let source = if name == "curl_prelude" {
                crate::curl_prelude::CURL_PRELUDE_SRC.to_string()
            } else if name == "pgsql_prelude" {
                // The runtime accepts boxed handles and validates them against these
                // declarations when the PHP function is called.
                let public = crate::pgsql_prelude::public_declarations(
                    crate::php_version::PhpVersion::Php86, &[],
                );
                crate::synthetic_class::print::print_program(&public)
            } else if name == "web_application" {
                // The source is already PHP and includes an explicitly global namespace block.
                // The built-prelude printer deliberately does not model that parsed construct.
                format!("{}\n{}", crate::web_prelude::application::CONTRACT_SOURCE,
                    crate::web_prelude::application::ADAPTER_SOURCE.replacen("<?php", "", 1))
            } else {
                crate::synthetic_class::print::print_program(&program)
            };
            (name, source)
        })
        .collect()
}

/// Every injected prelude, each with whether this build's catalog publishes its PHP surface.
///
/// The shared catalog claims every prelude's PHP-visible functions (hash, curl, mysqli, PDO,
/// web, image, OPcache, tz, var_export, version), so all of them are audited. The one
/// exception is configuration-bound: the curl slice is feature-gated (`catalog_curl.rs`), so
/// with the root `curl` feature off the catalog does not claim the curl prelude's surface at
/// all and "declared implies contracted" is not an invariant of that configuration —
/// asserting it there would fail on all thirty-five names for no defect.
fn catalog_hosted_preludes() -> Vec<(&'static str, String, bool)> {
    prelude_sources()
        .into_iter()
        .map(|(name, source)| {
            let published = name != "curl_prelude" || cfg!(feature = "curl");
            (name, source, published)
        })
        .collect()
}

/// PHP-visible functions a prelude declares to SHADOW a registry builtin, with the reason the
/// contract's non-prelude AOT route is the correct one.
///
/// A shadowing declaration is not a second implementation of the same thing: the registry
/// binding is what an ordinary compile calls, and the prelude replaces it only in the mode
/// that needs different behaviour. The contract records the route that survives everywhere.
const PRELUDE_SHADOWED_REGISTRY_BUILTINS: &[(&str, &str)] = &[(
    "error_log",
    "the registry builtin (`src/builtins/system/error_log.rs` + `__rt_error_log`) writes the      message to stderr and ignores `$message_type`, which is right for the one-argument call      and wrong for every other. `crate::error_handling_prelude` declares a PHP `error_log()`      that implements PHP's `message_type` routing (mail/file/SAPI) on top of it and shadows      the builtin — in BOTH SAPIs now (it used to be `--web` only, so a CLI      `error_log($m, 3, $file)` logged to the console), and pay-for-use: a program that never      spells `error_log` keeps the direct runtime call. `Implemented(Registry)` is the route      every compile has; the prelude one is added by the injection gate.",
),
    (
        "error_get_last",
        "`crate::error_handling_prelude` declares the PHP reader over the runtime \
         last-diagnostic record and shadows the registry builtin \
         (`src/builtins/system/error_get_last.rs`); the contract keeps the registry route \
         every compile has.",
    ),
    (
        "error_clear_last",
        "`crate::error_handling_prelude` declares the PHP clearer over the runtime \
         last-diagnostic record and shadows the registry builtin \
         (`src/builtins/system/error_clear_last.rs`); the contract keeps the registry route \
         every compile has.",
    ),
    (
        "register_shutdown_function",
        "`crate::error_handling_prelude` declares the pay-for-use shutdown queue and shadows \
         the direct-only registry builtin (`src/builtins/system/register_shutdown_function.rs`); \
         the contract keeps the registry route every compile has.",
    ),
    (
        "strtok",
        "the registry builtin (`src/builtins/string/strtok.rs` + `__rt_strtok`) keeps the \
         tokenizer state in the request-scoped runtime slot; `crate::strtok_prelude` declares a \
         PHP `strtok()` whose state lives in its own `static` locals. The prelude wins where it \
         is injected (the branch's Symfony work), so the contract keeps the registry route every \
         other compile takes.",
    ),
    (
        "version_compare",
        "`crate::version_compare_prelude` declares the PHP helper the branch injects for the \
         operator form; the registry builtin (`lower_version_compare`) is what a compile that \
         does not inject the prelude calls. `Implemented(Registry)` is the route every compile \
         has.",
    ),
    (
        "get_debug_type",
        "`crate::version_prelude` declares `get_debug_type()` as a pay-for-use PHP function, \
         matching PHP 8.5's names for scalars, arrays, objects and resources. The registry \
         builtin (`src/builtins/types/get_debug_type.rs`) is the route a compile without the \
         prelude takes.",
    ),
];

/// PHP-visible functions a catalog-hosted prelude declares WITHOUT a shared contract,
/// with the reason each exclusion is correct rather than an oversight.
const UNCONTRACTED_PRELUDE_DECLARATIONS: &[(&str, &str)] = &[
    (
        "request_parse_body",
        "a --web-only function (php 8.4): the web prelude implements it over the worker's \
         request state, which only exists in a --web build, so there is no CLI builtin for a \
         contract to describe and no eval binding. A contract would publish it to programs that \
         cannot call it.",
    ),
    (
        "ob_tidyhandler",
        "the output-buffering callback registered by ob_start('ob_tidyhandler'). php-src \
         exposes it as an output-handler alias, not as a function in ext/tidy's stub, so \
         the shared builtin catalog has no row for it. The tidy prelude declares it so the \
         handler string resolves at compile time and eval() sees the same name.",
    ),
];

/// Verifies no injected compiler prelude calls a PHP-visible extension builtin.
///
/// `--strict-php` hides extension builtins at the catalog level with no notion of code origin,
/// so a prelude calling one (instead of its `internal: true` `__elephc_*` alias) would break
/// strict-mode compiles of programs that trigger that prelude's injection.
///
/// THIS USED TO BE HALF A GATE. Every prelude was PHP text, and the audit was a `grep` for
/// `name(` that tolerated bare mentions in comments and had to reason about the character before
/// the match to tell a call from `elephc_pdo_column_data_ptr(` or `->ptr(`. Now the audit reads
/// the call sites off the AST — and `called_function_names` panics on any node it does not
/// model, so a prelude that grows a construct this audit cannot see fails loudly instead of
/// silently leaving the net.
///
/// `curl_prelude` is parsed rather than built (see `injected_prelude_programs`); it is audited
/// through the same AST path, because the gate is about what a prelude CALLS, not about how
/// its declarations were produced.
///
/// The extension-hosting prelude is audited too, on a sample hosted surface: it depends on the
/// project's installed extensions, and its extern declarations have no PHP text, so it sits
/// outside `injected_prelude_programs`.
#[test]
fn injected_preludes_never_call_php_visible_extension_builtins() {
    let extension_names = php_visible_extension_builtins();

    let mut programs = injected_prelude_programs();
    programs.push(("php_ext_prelude", crate::php_ext::prelude::sample_declarations()));
    let mut violations: Vec<String> = Vec::new();
    for (prelude, program) in &programs {
        let called = crate::synthetic_class::called_function_names(program);
        for name in &extension_names {
            if called.iter().any(|call| call.eq_ignore_ascii_case(name)) {
                violations.push(format!("{prelude} calls {name}()"));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "preludes must call `__elephc_*` internal aliases, not PHP-visible extension builtins:\n{}",
        violations.join("\n"),
    );
}

/// Returns shared extension contracts visible through an AOT PHP call surface.
fn shared_php_visible_extension_contracts(
) -> impl Iterator<Item = &'static BuiltinContract> {
    elephc_builtin_contract::contracts()
        .iter()
        .filter(|contract| contract.extension && !contract.internal)
        .filter(|contract| {
            matches!(
                aot_support(contract),
                BackendSupport::Implemented(
                    BackendImplementation::Registry
                        | BackendImplementation::DedicatedSyntax
                )
            )
        })
}

/// Verifies the AOT registry exposes exactly the shared registry-route extensions.
#[test]
fn extension_builtin_set_matches_shared_contracts() {
    let mut tagged: Vec<&str> = Vec::new();
    for name in registry::names() {
        let def = registry::lookup(name).expect("names() yields registered builtins");
        if def.spec.extension && !def.spec.internal {
            tagged.push(def.name);
        }
    }
    tagged.sort_unstable();
    let expected = shared_php_visible_extension_contracts()
        .filter(|contract| {
            matches!(
                aot_support(contract),
                BackendSupport::Implemented(BackendImplementation::Registry)
            )
        })
        .map(|contract| contract.name)
        .collect::<Vec<_>>();
    assert_eq!(tagged, expected, "AOT extension contract join drifted");
}

/// One PHP parameter exactly as an injected prelude declares it.
#[derive(Debug, PartialEq, Eq)]
struct PreludeParam {
    /// Variable name without the leading `$`.
    name: String,
    /// Declared PHP type, `?` included; empty when the parameter is untyped.
    php_type: String,
    /// Declared `&$name`.
    by_ref: bool,
    /// Declared `...$name`.
    variadic: bool,
    /// PHP source text of the default expression, when one is written.
    default: Option<String>,
}

/// Verifies every prelude-provided contract matches its injected PHP declaration.
///
/// A `BuiltinKind::PreludeProvided` contract deliberately has NO `builtin!` binding, so
/// the cross-backend audit in `tests/builtin_parity_tests.rs` has no AOT registry
/// metadata to compare its catalog signature against — the compiler-side signature such
/// a contract really has is the PHP function its prelude injects. This test reads that
/// declaration and compares it with the catalog (through `aot_signature_profile`, so a
/// documented subset like `hash_init`'s is honoured), closing the one structural hole in
/// prelude parity.
///
/// WHY DEFAULT VALUES AND DECLARED TYPES ARE COMPARED, not just names and arity: these are
/// the fields where prelude drift changes behaviour silently and NOTHING else would catch
/// it. Compiled code executes the PHP default the prelude writes; `eval()` executes the
/// catalog's. A prelude `float $timeout = 5.0` against a catalog `Float(1.0)` leaves both
/// backends' registries, both coverage audits and the generated docs green while
/// `curl_multi_select($mh)` waits five seconds in one backend and one in the other. The
/// catalog side has `builtin_registry.json` as a review backstop (regenerated by CI on the
/// Pull Request and committed by the nightly run); the prelude side has none but this test.
///
/// Covers the four `hash_*` contracts in every configuration and the thirty-five `curl_*`
/// contracts whenever the root `curl` feature publishes them.
#[test]
fn prelude_contracts_match_their_injected_signatures() {
    let sources = prelude_sources();
    let mut checked: Vec<&str> = Vec::new();
    let mut curl_checked = 0usize;
    for contract in elephc_builtin_contract::contracts() {
        if !matches!(
            aot_support(contract),
            BackendSupport::Implemented(BackendImplementation::Prelude)
        ) {
            continue;
        }

        let found = sources
            .iter()
            .filter_map(|(prelude, source)| {
                parse_prelude_declaration(source, contract.name).map(|params| (*prelude, params))
            })
            .collect::<Vec<_>>();
        let declaring = found.iter().map(|(prelude, _)| *prelude).collect::<Vec<_>>();
        assert!(
            !found.is_empty(),
            "{} has a prelude route but no prelude declares it",
            contract.name
        );
        // Mode-exclusive preludes may each declare the same function (`ini_get` in the
        // `--web` prelude and in the OPcache CLI shim); every declaration must then agree.
        for (other, declared) in &found[1..] {
            assert_eq!(
                declared, &found[0].1,
                "{} is declared differently by {} and {other}",
                contract.name, found[0].0
            );
        }
        let _ = &declaring;

        let (prelude, declared) = &found[0];
        let name = contract.name;
        let signature = aot_signature_profile(contract).signature;
        let expected_names = signature
            .params
            .iter()
            .map(|param| param.name)
            .chain(signature.variadic)
            .collect::<Vec<_>>();
        let declared_visible = declared
            .iter()
            .filter(|param| {
                // A compiler-generated variadic is printed as its stem (the `#gen` marker
                // starts a PHP comment), so the reserved prefix also identifies it here.
                !crate::names::is_generated_local_name(&param.name)
                    && !param.name.starts_with("__elephc_")
            })
            .collect::<Vec<_>>();
        let declared_names = declared_visible
            .iter()
            .map(|param| param.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            declared_names, expected_names,
            "{name} parameter names drifted from {prelude}"
        );

        for (param, actual) in signature.params.iter().zip(declared_visible) {
            let at = format!("{name}(${}) in {prelude}", param.name);
            assert_eq!(actual.by_ref, param.by_ref, "{at}: by-reference marker");
            assert!(!actual.variadic, "{at}: fixed parameter declared variadic");
            // Tidy's prelude widens its configuration and encoding parameters to `mixed`
            // so its explicit adapter can reproduce internal Tidy's weak scalar coercion
            // and TypeError ordering. The public contract keeps PHP's documented union
            // types; docs/php/tidy.md records the reflection difference.
            let tidy_adapter = name.starts_with("tidy_")
                && matches!(param.name, "config" | "encoding")
                && actual.php_type == "mixed";
            // The filter prelude widens every non-`mixed` parameter so its explicit adapter
            // can reproduce internal filter's weak coercion and TypeError ordering.
            let filter_adapter = name.starts_with("filter_") && actual.php_type == "mixed";
            // `sodium_memzero()` and the incremental-state functions publish a string
            // reference in the contract, but php-src resets that reference to null. The
            // prelude keeps the storage untyped so the null writeback is representable;
            // the PHP-visible contract and generated docs remain the real string signature.
            let null_reset_storage = sodium_by_ref_storage(name)
                && param.by_ref
                && actual.php_type.is_empty();
            // The compiler cannot yet bind typed by-reference storage from a Mixed/hash-backed
            // local, so the Intl prelude declares some `array &$x` parameters as `mixed &$x`.
            // The neutral contract keeps PHP's `array` for documentation and reflection.
            let intl_by_ref_mixed = contract.module == PhpModule::Intl
                && param.by_ref
                && actual.php_type.trim() == "mixed";
            // These two factories reproduce PHP's internal ZPP wording (`numfmt_create():
            // Argument #1 ($locale) must be of type string, array given`) with an explicit
            // runtime guard, so their prelude parameters are intentionally widened to mixed.
            // The neutral contract keeps the stub's documented parameter types.
            let intl_runtime_zpp = contract.module == PhpModule::Intl
                && matches!(name, "numfmt_create" | "msgfmt_create")
                && actual.php_type.trim() == "mixed";
            let intl_matches = if contract.module == PhpModule::Intl {
                php_type_matches_with_intl_refinements(param.ty, &actual.php_type)
                    || intl_by_ref_mixed
                    || intl_runtime_zpp
            } else {
                php_type_matches(param.ty, &actual.php_type)
            };
            assert!(
                tidy_adapter || filter_adapter || null_reset_storage || intl_matches,
                "{at}: declared type `{}` is not the contract's {:?}",
                actual.php_type,
                param.ty
            );
            match (param.default, actual.default.as_deref()) {
                (None, None) => {}
                (Some(expected), Some(text)) => {
                    // PHP's stubs spell some Intl defaults by name (`ULOC_ACTUAL_LOCALE`,
                    // `IDNA_DEFAULT`, ...) where the neutral contract records the folded
                    // integer, so resolve the named form through the real prelude value.
                    let intl_constant_default = contract.module == PhpModule::Intl
                        && matches!(expected, DefaultSpec::Int(_) | DefaultSpec::IntMax)
                        && match expected {
                            DefaultSpec::Int(value) => {
                                crate::intl::constant_int_value(text) == Some(value)
                            }
                            DefaultSpec::IntMax => {
                                crate::intl::constant_int_value(text) == Some(i64::MAX)
                            }
                            _ => false,
                        };
                    assert!(
                        default_matches(&expected, text) || intl_constant_default,
                        "{at}: default `{text}` is not the contract's `{}`",
                        default_text(&expected)
                    );
                }
                (Some(expected), None) => panic!(
                    "{at}: contract has default `{}`, the prelude declares none",
                    default_text(&expected)
                ),
                // Intl entry points that php validates with ZPP at run time declare their
                // required parameters as `= null` so the checker accepts a short call; the
                // synthetic body then raises php's ArgumentCountError. The neutral contract
                // keeps the stub's required parameter for documentation and reflection.
                (None, Some("null")) if contract.module == PhpModule::Intl => {}
                (None, Some(text)) => {
                    panic!("{at}: prelude declares default `{text}`, the contract has none")
                }
            }
        }

        // A PHP variadic is spelled `...$rest` and never carries `= default`, so it is
        // checked here rather than folded into the fixed-parameter loop above.
        if let Some(variadic) = signature.variadic {
            let actual = declared.last().expect("names matched, so a tail exists");
            let spelling = variadic;
            let at = format!("{name}(...${spelling}) in {prelude}");
            assert!(actual.variadic, "{at}: must be declared `...${spelling}`");
            // The variadic carries its own passing mode now: one collected argument list either
            // binds values or binds writable caller storage, never a mix.
            assert_eq!(
                actual.by_ref,
                contract.variadic_by_ref,
                "{at}: by-reference marker on the variadic"
            );
            assert_eq!(actual.default, None, "{at}: a variadic takes no default");
        }

        checked.push(name);
        if matches!(contract.area, Area::Curl) {
            curl_checked += 1;
        }
    }

    assert!(
        ["hash_copy", "hash_final", "hash_init", "hash_update"]
            .iter()
            .all(|name| checked.contains(name)),
        "the hash prelude contracts must always be audited, saw {checked:?}"
    );
    // The root `curl` feature (see `Cargo.toml`) is what relays
    // `elephc-builtin-contract/curl`; publishing that catalog slice any other way is
    // not a supported configuration.
    assert_eq!(
        curl_checked,
        if cfg!(feature = "curl") { 35 } else { 0 },
        "curl prelude contracts audited"
    );
}

/// Returns the parameters of `function <name>(...)` declared in one prelude source.
///
/// Returns `None` when the prelude does not declare the function at all. A match
/// counts only when nothing but whitespace, or the `extern` keyword of a libc declaration,
/// precedes it on its line, which rejects
/// both a longer identifier (`__elephc_curl_easy_body(` for the contract name
/// `curl_easy_body`) and a prose mention inside a `//` or `*` comment line.
fn parse_prelude_declaration(source: &str, name: &str) -> Option<Vec<PreludeParam>> {
    let needle = format!("function {name}(");
    let start = source
        .match_indices(&needle)
        .find(|(index, _)| {
            let line_start = source[..*index].rfind('\n').map_or(0, |offset| offset + 1);
            // A libc function PHP exposes under the same name is declared `extern function`.
            matches!(source[line_start..*index].trim(), "" | "extern")
        })?
        .0;
    let open = start + needle.len();

    let mut depth = 1usize;
    let mut close = None;
    for (offset, ch) in source[open..].char_indices() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let list = &source[open..close.expect("prelude declaration must close its parameter list")];

    let mut raw_params: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for ch in list.chars() {
        match ch {
            '(' | '[' => {
                depth += 1;
                current.push(ch);
            }
            ')' | ']' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => raw_params.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        raw_params.push(current);
    }

    Some(raw_params.iter().map(|raw| parse_prelude_param(raw, name)).collect())
}

/// Parses one `type &...$name = default` parameter out of a prelude declaration.
fn parse_prelude_param(raw: &str, function: &str) -> PreludeParam {
    let dollar = raw
        .find('$')
        .unwrap_or_else(|| panic!("prelude parameter {raw:?} of {function} has no variable"));

    // Strip the passing markers off the end of the type, in either PHP order
    // (`int &...$rest` and `int ...$rest` both occur; `int ...&$rest` does not).
    let mut head = raw[..dollar].trim();
    let mut by_ref = false;
    let mut variadic = false;
    loop {
        if let Some(rest) = head.strip_suffix("...") {
            variadic = true;
            head = rest.trim_end();
        } else if let Some(rest) = head.strip_suffix('&') {
            by_ref = true;
            head = rest.trim_end();
        } else {
            break;
        }
    }

    let tail = &raw[dollar + 1..];
    let identifier_len = tail
        .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .unwrap_or(tail.len());
    let after = tail[identifier_len..].trim_start();

    PreludeParam {
        name: tail[..identifier_len].to_string(),
        php_type: head.to_string(),
        by_ref,
        variadic,
        default: after
            .strip_prefix('=')
            .map(|value| value.trim().to_string()),
    }
}

/// Returns whether a prelude's declared PHP type is the contract's neutral type.
///
/// `TypeSpec` spells scalars, `object`, `array`, `callable`, `ptr` and `?T` exactly, so each of
/// those must match the declaration; it has no class-specific or union vocabulary, so a class-typed
/// or union surface is `Mixed` in the catalog and the prelude is free to declare
/// `CurlHandle`, `mixed` or a union for it. The check is therefore compatibility, not
/// equality — but it is not vacuous either: a `Mixed` contract must NOT be declared with a
/// spelling the catalog can express (a scalar, `array`, `callable` or `ptr`), because that
/// spelling is precisely what the catalog deliberately did not say. A leading `?` is stripped
/// and a `Nullable` contract compares its inner type: nullability is also carried by the
/// parameter's default, which is compared separately.
fn php_type_matches(expected: TypeSpec, declared: &str) -> bool {
    let declared = declared.trim().trim_start_matches('?').trim();
    let scalar = match expected {
        // An `extern` declaration spells the C width; every C integer is a PHP `int`.
        TypeSpec::Int if matches!(declared, "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "u64") => {
            return true;
        }
        TypeSpec::Int => "int",
        // `NullableInt` is `?int` spelled as one variant; `declared` already lost its `?`.
        TypeSpec::NullableInt => "int",
        TypeSpec::Float => "float",
        TypeSpec::Str => "string",
        TypeSpec::Bool => "bool",
        TypeSpec::Object => "object",
        TypeSpec::Class(name) => return declared.trim_start_matches('\\').eq_ignore_ascii_case(name),
        TypeSpec::Untyped => return declared.is_empty() || declared == "mixed",
        TypeSpec::True => "true",
        TypeSpec::Void => "void",
        // Neither is a PHP scalar, and neither is `Mixed`'s open surface: `Ptr` is elephc's
        // own `ptr` type and `Callable` is the owned descriptor `callable` lowers to. Both
        // have exactly one spelling a prelude may use, so they compare like the scalars
        // rather than like `Mixed`.
        TypeSpec::Ptr => "ptr",
        TypeSpec::Callable => "callable",
        TypeSpec::Array => "array",
        TypeSpec::False => "false",
        TypeSpec::Null => "null",
        TypeSpec::Union(members) => {
            if declared == "iterable" {
                return members.len() == 2
                    && members.contains(&TypeSpec::Array)
                    && members.contains(&TypeSpec::Class("Traversable"));
            }
            let declared_members = declared.split('|').map(str::trim).collect::<Vec<_>>();
            return declared_members.len() == members.len()
                && declared_members.iter().all(|part|
                    members.iter().any(|member| php_type_matches(*member, part)))
                && members.iter().all(|member|
                    declared_members.iter().any(|part| php_type_matches(*member, part)));
        }
        // `declared` already had its `?` stripped above, so compare the inner type.
        TypeSpec::Nullable(inner) => return php_type_matches(*inner, declared),
        TypeSpec::Mixed => {
            return !matches!(
                declared,
                "int" | "float" | "string" | "bool" | "object" | "ptr" | "callable" | "array"
            );
        }
    };
    declared == scalar
}

/// Returns whether one declared PHP type matches a contract type, allowing the Intl
/// synthetic prelude to narrow a neutral `object` member to the concrete class PHP's own
/// signatures name (`Collator`, `IntlTimeZone`, `DateTimeZone`, ...).
fn php_type_matches_with_intl_refinements(expected: TypeSpec, declared: &str) -> bool {
    if php_type_matches(expected, declared) {
        return true;
    }
    match expected {
        TypeSpec::Object => is_intl_object_type(declared),
        TypeSpec::Union(members) => {
            // A neutral `object` member summarizes whatever concrete classes PHP's own
            // signature names, and one contract member may cover several of them
            // (`IntlTimeZone|DateTimeZone` for one `object`).
            let declared_members = declared.split('|').map(str::trim).collect::<Vec<_>>();
            let declared_objects = declared_members
                .iter()
                .filter(|part| is_intl_object_type(part))
                .count();
            let declared_scalars = declared_members
                .iter()
                .copied()
                .filter(|part| !is_intl_object_type(part))
                .collect::<Vec<_>>();
            let contract_scalars = members
                .iter()
                .copied()
                .filter(|member| !matches!(member, TypeSpec::Object))
                .collect::<Vec<_>>();
            let contract_objects = members.len() - contract_scalars.len();
            contract_objects > 0
                && declared_objects > 0
                && declared_scalars.len() == contract_scalars.len()
                && declared_scalars.iter().all(|part| {
                    contract_scalars
                        .iter()
                        .any(|member| php_type_matches_with_intl_refinements(*member, part))
                })
                && contract_scalars.iter().all(|member| {
                    declared_scalars
                        .iter()
                        .any(|part| php_type_matches_with_intl_refinements(*member, part))
                })
        }
        _ => false,
    }
}

/// Returns whether a declared PHP type narrows a neutral `object` to a concrete class.
fn is_intl_object_type(declared: &str) -> bool {
    let declared = declared.trim().trim_start_matches('?');
    crate::intl::is_intl_class(declared)
        || matches!(declared, "DateTime" | "DateTimeImmutable" | "DateTimeInterface" | "DateTimeZone")
}

/// Returns whether a prelude's default expression is the contract's default value.
fn default_matches(expected: &DefaultSpec, declared: &str) -> bool {
    let declared = declared.trim();
    match expected {
        DefaultSpec::Null => declared.eq_ignore_ascii_case("null"),
        DefaultSpec::Bool(value) => {
            declared.eq_ignore_ascii_case(if *value { "true" } else { "false" })
        }
        // Parsed rather than string-compared so `1.0`, `1.00` and `1e0` all agree with
        // `Float(1.0)` while `5.0` does not.
        DefaultSpec::Float(value) => declared.parse::<f64>() == Ok(*value),
        DefaultSpec::Int(value) => declared.parse::<i64>() == Ok(*value),
        DefaultSpec::Str(value) => {
            declared == format!("\"{value}\"")
                || declared == crate::synthetic_class::print::string_literal(value)
        }
        // A built prelude carries the folded literal; PHP text spells the constant.
        DefaultSpec::IntMax => declared == "PHP_INT_MAX" || declared.parse::<i64>() == Ok(i64::MAX),
        DefaultSpec::ErrorAll => declared == "E_ALL",
        DefaultSpec::EmptyArray => declared == "[]" || declared.replace(' ', "") == "array()",
        DefaultSpec::Constant(name) => {
            declared == *name || elephc_builtin_contract::lookup_constant(name).is_some_and(|constant|
                matches!(constant.value, elephc_builtin_contract::ConstValue::Int(value)
                    if declared.parse::<i64>() == Ok(value)))
        }
        DefaultSpec::Expr(source) => {
            declared.split_whitespace().collect::<String>()
                == source.split_whitespace().collect::<String>()
        }
        DefaultSpec::ClassConstant { class, name } => declared
            .rsplit_once("::")
            .is_some_and(|(declared_class, declared_name)| {
                declared_class
                    .trim_start_matches('\\')
                    .eq_ignore_ascii_case(class)
                    && declared_name == *name
            }),
    }
}

/// Renders a contract default the way PHP source spells it, for failure messages.
fn default_text(default: &DefaultSpec) -> String {
    match default {
        DefaultSpec::Null => "null".to_string(),
        DefaultSpec::Bool(value) => value.to_string(),
        DefaultSpec::Int(value) => value.to_string(),
        DefaultSpec::Float(value) => format!("{value:?}"),
        DefaultSpec::Str(value) => format!("\"{value}\""),
        DefaultSpec::IntMax => "PHP_INT_MAX".to_string(),
        DefaultSpec::ErrorAll => "E_ALL".to_string(),
        DefaultSpec::EmptyArray => "[]".to_string(),
        DefaultSpec::Constant(name) => (*name).to_string(),
        DefaultSpec::Expr(source) => (*source).to_string(),
        DefaultSpec::ClassConstant { class, name } => format!("{class}::{name}"),
    }
}

/// Verifies no PHP-visible declaration in a catalog-hosted prelude escapes the catalog.
///
/// `prelude_contracts_match_their_injected_signatures` audits contract -> prelude. This is
/// the inverse: a function the prelude declares but the catalog does not carry is
/// invisible to BOTH parity suites and to the generated documentation, because every one
/// of them iterates `contracts()`. Without this test that omission is silent.
///
/// SCOPE. Every prelude is audited: `var_export`, `imagecreate*`, `setcookie`,
/// `session_*`, `pdo_drivers`, `timezone_*`, `opcache_*` and the rest all carry shared
/// `PreludeProvided` contracts now, so "declared implies contracted" holds for each prelude
/// in `prelude_sources`. The only exclusions are `UNCONTRACTED_PRELUDE_DECLARATIONS` (with a
/// recorded reason) and the curl prelude in a build whose catalog does not publish the curl
/// slice (see `catalog_hosted_preludes`).
#[test]
fn catalog_hosted_preludes_declare_no_uncontracted_php_function() {
    let mut audited = 0usize;
    for (prelude, source, published) in catalog_hosted_preludes() {
        if !published {
            continue;
        }
        audited += 1;
        for name in php_visible_declarations(&source) {
            if let Some(reason) = UNCONTRACTED_PRELUDE_DECLARATIONS
                .iter()
                .find(|(allowed, _)| *allowed == name)
                .map(|(_, reason)| *reason)
            {
                assert!(
                    elephc_builtin_contract::lookup(&name).is_none(),
                    "{name} now has a shared contract; drop it from \
                     UNCONTRACTED_PRELUDE_DECLARATIONS (recorded reason: {reason})"
                );
                continue;
            }
            let contract = elephc_builtin_contract::lookup(&name).unwrap_or_else(|| {
                panic!(
                    "{prelude} declares PHP-visible {name}() with no shared contract, so no \
                     parity suite and no generated page can see it — add a contract, or add \
                     it to UNCONTRACTED_PRELUDE_DECLARATIONS with the reason"
                )
            });
            if let Some(reason) = PRELUDE_SHADOWED_REGISTRY_BUILTINS
                .iter()
                .find(|(allowed, _)| *allowed == name)
                .map(|(_, reason)| *reason)
            {
                assert!(
                    !matches!(
                        aot_support(contract),
                        BackendSupport::Implemented(BackendImplementation::Prelude)
                    ),
                    "{name} now routes through a prelude; drop it from \
                     PRELUDE_SHADOWED_REGISTRY_BUILTINS (recorded reason: {reason})"
                );
                continue;
            }
            assert_eq!(
                aot_support(contract),
                BackendSupport::Implemented(BackendImplementation::Prelude),
                "{name} is declared by {prelude} but its contract claims another AOT route"
            );
        }
    }
    assert!(
        audited >= 12,
        "every injected prelude is catalog-hosted and audited, saw only {audited}"
    );
}

/// Verifies the prelude parameter parser reads every PHP passing form it may meet.
///
/// The catalog has exactly one by-reference variadic prelude contract today
/// (`mysqli_stmt_bind_param(..., mixed &...$vars)`, `variadic_by_ref: true`), so the
/// signature audit exercises that arm through real data once; the remaining forms are
/// pinned here so a parser that silently mis-reads `int &...$rest` as a fixed `$rest`
/// fails for a real reason instead of a confusing one. These are the forms PHP can spell.
#[test]
fn prelude_parameters_parse_every_php_passing_form() {
    let cases: &[(&str, PreludeParam)] = &[
        (
            "CurlHandle $handle",
            PreludeParam {
                name: "handle".to_string(),
                php_type: "CurlHandle".to_string(),
                by_ref: false,
                variadic: false,
                default: None,
            },
        ),
        (
            " ?int $option = null ",
            PreludeParam {
                name: "option".to_string(),
                php_type: "?int".to_string(),
                by_ref: false,
                variadic: false,
                default: Some("null".to_string()),
            },
        ),
        (
            "int &$still_running",
            PreludeParam {
                name: "still_running".to_string(),
                php_type: "int".to_string(),
                by_ref: true,
                variadic: false,
                default: None,
            },
        ),
        (
            "float $timeout = 1.0",
            PreludeParam {
                name: "timeout".to_string(),
                php_type: "float".to_string(),
                by_ref: false,
                variadic: false,
                default: Some("1.0".to_string()),
            },
        ),
        (
            "mixed ...$values",
            PreludeParam {
                name: "values".to_string(),
                php_type: "mixed".to_string(),
                by_ref: false,
                variadic: true,
                default: None,
            },
        ),
        (
            "array &...$rest",
            PreludeParam {
                name: "rest".to_string(),
                php_type: "array".to_string(),
                by_ref: true,
                variadic: true,
                default: None,
            },
        ),
        (
            "$untyped = []",
            PreludeParam {
                name: "untyped".to_string(),
                php_type: String::new(),
                by_ref: false,
                variadic: false,
                default: Some("[]".to_string()),
            },
        ),
    ];
    for (raw, expected) in cases {
        assert_eq!(&parse_prelude_param(raw, "fixture"), expected, "parsing {raw:?}");
    }

    assert!(php_type_matches(TypeSpec::Mixed, "CurlHandle"));
    assert!(php_type_matches(TypeSpec::Int, "?int"));
    assert!(!php_type_matches(TypeSpec::Mixed, "int"));
    assert!(!php_type_matches(TypeSpec::Float, "int"));
    assert!(default_matches(&DefaultSpec::Float(1.0), "1.00"));
    assert!(!default_matches(&DefaultSpec::Float(1.0), "5.0"));
    assert!(default_matches(&DefaultSpec::Null, "NULL"));
    assert!(!default_matches(&DefaultSpec::Bool(false), "true"));
    assert!(default_matches(&DefaultSpec::ErrorAll, "E_ALL"));
}

/// Returns the PHP-visible function names one prelude source declares at top level.
///
/// `__elephc_`-prefixed helpers are the preludes' own internals — they are not PHP
/// surface and carry no contract by design.
fn php_visible_declarations(source: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|line| line.strip_prefix("function "))
        .filter_map(|rest| rest.split('(').next())
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.starts_with("__elephc_"))
        .map(str::to_string)
        .collect()
}

/// Migration tool, not an audit: dumps every PHP-visible function each injected prelude
/// declares, with its declared signature, as JSON — the seed for their shared contracts.
///
/// Runs only when `ELEPHC_CONTRACT_SEED_OUT` names the output path, exactly like
/// `synthetic_class::transcribe::tests::dump_prelude_on_request`. Once the contracts exist the
/// two-way prelude audits above own the invariant; this dump is how a new prelude surface gets
/// its first draft without hand-transcribing hundreds of signatures.
#[test]
fn dump_prelude_contract_seed_on_request() {
    let Ok(out) = std::env::var("ELEPHC_CONTRACT_SEED_OUT") else {
        return;
    };
    use crate::parser::ast::{Expr, Stmt, StmtKind, TypeExpr};

    /// Serializes a parsed PHP type into the seed catalog spelling.
    fn type_text(ty: &TypeExpr) -> String {
        match ty {
            // No builtin declares one; rendering it keeps this helper total.
            TypeExpr::CallableSig { params, ret } => format!(
                "callable({}): {}",
                params.iter().map(type_text).collect::<Vec<_>>().join(", "),
                type_text(ret)
            ),
            TypeExpr::Int => "int".to_string(),
            TypeExpr::Float => "float".to_string(),
            TypeExpr::Bool => "bool".to_string(),
            TypeExpr::False => "false".to_string(),
            TypeExpr::Str => "string".to_string(),
            TypeExpr::Void => "void".to_string(),
            TypeExpr::Never => "never".to_string(),
            TypeExpr::Iterable => "iterable".to_string(),
            TypeExpr::Array(_) | TypeExpr::AssocArray { .. } => "array".to_string(),
            TypeExpr::Ptr(_) => "ptr".to_string(),
            TypeExpr::Buffer(_) => "buffer".to_string(),
            TypeExpr::Named(name) => name.as_str().to_string(),
            TypeExpr::GenericClass { name, args } => format!(
                "{}<{}>",
                name.as_str(),
                args.iter().map(type_text).collect::<Vec<_>>().join(", ")
            ),
            TypeExpr::Nullable(inner) => format!("?{}", type_text(inner)),
            TypeExpr::Union(members) => members.iter().map(type_text).collect::<Vec<_>>().join("|"),
            TypeExpr::Intersection(members) => {
                members.iter().map(type_text).collect::<Vec<_>>().join("&")
            }
        }
    }
    /// Serializes one parsed default expression for the catalog seed.
    fn default_text(expr: &Expr) -> String {
        crate::synthetic_class::print::print_expr(expr)
    }
    /// Collects function signatures recursively from the injected prelude statements.
    fn collect(stmts: &[Stmt], prelude: &str, out: &mut Vec<serde_json::Value>) {
        for stmt in stmts {
            match &stmt.kind {
                StmtKind::FunctionDecl {
                    name,
                    params,
                    variadic,
                    variadic_by_ref,
                    variadic_type,
                    return_type,
                    by_ref_return,
                    ..
                } => {
                    let params: Vec<serde_json::Value> = params
                        .iter()
                        .map(|(name, ty, default, by_ref)| {
                            serde_json::json!({
                                "name": name,
                                "type": ty.as_ref().map(type_text),
                                "default": default.as_ref().map(default_text),
                                "by_ref": by_ref,
                            })
                        })
                        .collect();
                    out.push(serde_json::json!({
                        "prelude": prelude,
                        "name": name,
                        "params": params,
                        "variadic": variadic,
                        "variadic_by_ref": variadic_by_ref,
                        "variadic_type": variadic_type.as_ref().map(type_text),
                        "returns": return_type.as_ref().map(type_text),
                        "by_ref_return": by_ref_return,
                    }));
                }
                StmtKind::IncludeOnceGuard { body, .. } | StmtKind::Synthetic(body) => {
                    collect(body, prelude, out);
                }
                _ => {}
            }
        }
    }

    let mut records = Vec::new();
    for (prelude, program) in injected_prelude_programs() {
        collect(&program, prelude, &mut records);
    }
    std::fs::write(
        &out,
        serde_json::to_string_pretty(&records).expect("serialize seed"),
    )
    .expect("write seed");
    eprintln!("wrote {} prelude function declarations to {out}", records.len());
}
