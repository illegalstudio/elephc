//! Purpose:
//! Integration tests for the compiler and Magician joins over the shared
//! builtin contract catalog.
//!
//! Called from:
//! - `cargo test --test integration builtin_parity_tests::` through Rust's test harness.
//!
//! Key details:
//! - Backend coverage and signature profiles come from `elephc-builtin-contract`.
//! - No independent static-only, eval-only, or signature-extension allowlist exists here.

use std::collections::BTreeSet;

use elephc_builtin_contract::{
    aot_signature_profile, aot_support, contracts, eval_execution, eval_signature,
    eval_signature_profile, eval_support, Area, AotSignatureOverrideReason,
    BackendImplementation, BackendSupport, BuiltinContract, BuiltinKind, BuiltinSignature,
    EvalAdapterReason, EvalExecution,
};

/// PHP-visible `curl_*` contracts the shared catalog publishes in this configuration.
///
/// `elephc-builtin-contract` compiles `catalog_curl.rs` only under its own `curl`
/// feature, and the root package's `curl` feature is the relay that turns it on for
/// this test binary together with Magician's `ext/curl` eval bindings (see the root
/// `Cargo.toml`). Feature-off the number is zero and every assertion below reduces to
/// "the surface is absent"; feature-on it is the complete surface, and the curl
/// contracts are audited by exactly the same machinery as every other builtin.
const CURL_SURFACE_LEN: usize = if cfg!(feature = "curl") { 35 } else { 0 };

/// Prelude-provided contracts outside `ext/curl` — the one bucket below that routinely moves.
///
/// Named rather than inlined because it is the number a landing prelude family changes, and a
/// bare literal in the middle of five assertions gives no clue which of them is the live one.
/// See the derivation note at its use site. 365 = 357 + `addcslashes` + the four
/// `sodium_crypto_box_*` wrappers `sodium_prelude` declares + `preg_filter` and
/// `preg_replace_callback_array` (`preg_array_prelude`) + `get_class_vars`
/// (`class_vars_prelude`) + the 34 prelude surfaces the no-interpreter Symfony work added
/// (`array_*` comparators, `password_*`, `proc_*`, `strtok`, `version_compare`, ...), measured
/// as 399 when this was re-derived.
// The merged tree measures 519 + 123 (pgsql) + 137 + 19 prelude surfaces: the FTP, readline,
// hash and PostgreSQL families plus the prelude surfaces the no-interpreter Symfony work added.
// The catalog merge reconciles main's `catalog_data` split with the branch's additions, so the
// number is re-derived from the merged catalog rather than copied from either side.
const PRELUDE_PROVIDED_NON_CURL: usize = 519 + 123 + 137 + 19;

/// The two curl contracts whose eval route needs caller-addressable storage.
///
/// `curl_multi_exec` writes its running-transfer count and `curl_multi_info_read` its
/// queue depth back through a by-reference parameter; every other curl contract is an
/// ordinary prelude-provided surface.
const CURL_BY_REF_CONTRACTS: &[&str] = &["curl_multi_exec", "curl_multi_info_read"];

/// Verifies all contract surfaces outside the ordinary AOT registry have typed routes.
#[test]
fn non_registry_surfaces_have_complete_backend_contracts() {
    let exceptional = contracts()
        .iter()
        .filter(|contract| {
            !matches!(
                aot_support(contract),
                BackendSupport::Implemented(BackendImplementation::Registry)
            )
        })
        .collect::<Vec<_>>();

    // The prelude-provided `curl_*` contracts are counted separately so the fixed
    // totals below stay about the non-curl surface in both configurations; the curl
    // surface's own per-contract audit is `curl_php_surface_is_a_full_parity_citizen`.
    let (curl_surface, exceptional): (Vec<&BuiltinContract>, Vec<&BuiltinContract>) = exceptional
        .into_iter()
        .partition(|contract| matches!(contract.area, Area::Curl));
    assert_eq!(
        curl_surface.len(),
        CURL_SURFACE_LEN,
        "the curl PHP surface is published all-or-nothing by the `curl` feature"
    );
    for contract in &curl_surface {
        assert_eq!(
            aot_support(contract),
            BackendSupport::Implemented(BackendImplementation::Prelude),
            "{} must reach AOT through the curl prelude",
            contract.name
        );
    }

    // Read before the loop below consumes `exceptional`. The merged registry measures the
    // prelude-provided functions outside `ext/curl` (including XML, SimpleXML, fileinfo, tidy,
    // the tokenizer surface, the random surface, the full mysqli procedural surface, `pack`,
    // `preg_grep`, the filter surface, and the ten deprecated procedural zip functions), the
    // FTP, readline and PostgreSQL preludes, the thirteen ext/hash functions the hash prelude
    // provides beyond the incremental four, the version prelude's `uniqid`, `get_debug_type`
    // and deprecated `socket_set_timeout`, the ini prelude's `ini_alter`, five language
    // constructs, one dedicated-syntax surface, three compiler transforms and the 54 rewritten
    // date/calendar functions; the sum asserted below derives the total instead of pasting the
    // number.
    let pgsql = elephc_builtin_contract::pgsql_functions();
    assert_eq!(pgsql.len(), 123, "the complete ext/pgsql PHP surface");
    let exceptional_len = exceptional.len();
    assert_eq!(exceptional_len, 582 + pgsql.len() + 137 + 19);

    let mut language_constructs = 0;
    let mut dedicated_syntax = 0;
    let mut compiler_transforms = BTreeSet::new();
    let mut preludes = BTreeSet::new();
    let mut rewrites = 0;
    let mut unsupported = 0;
    for contract in exceptional {
        match aot_support(contract) {
            BackendSupport::Implemented(BackendImplementation::LanguageConstruct) => {
                language_constructs += 1;
            }
            BackendSupport::Implemented(BackendImplementation::DedicatedSyntax) => {
                dedicated_syntax += 1;
            }
            BackendSupport::Implemented(BackendImplementation::CompilerTransform) => {
                compiler_transforms.insert(contract.name);
            }
            BackendSupport::Implemented(BackendImplementation::Prelude) => {
                preludes.insert(contract.name);
            }
            BackendSupport::Implemented(BackendImplementation::NameResolverRewrite) => {
                rewrites += 1;
            }
            BackendSupport::Unsupported(_) => unsupported += 1,
            BackendSupport::Implemented(
                BackendImplementation::Registry
                | BackendImplementation::CheckerInjected
                | BackendImplementation::LanguageIntrinsic
                | BackendImplementation::Interpreter
                | BackendImplementation::RuntimeBridge,
            ) => unreachable!("{} is a function contract", contract.name),
        }
    }
    // WHAT EACH NUMBER COUNTS, so the next person can re-derive it instead of pasting
    // whatever the failure message reported.
    //
    // `exceptional` is every contract whose `aot_support()` is not
    // `Implemented(Registry)`, minus the `curl_*` surface partitioned off above. That is
    // exhaustively the six buckets below (the compiler transforms are the sixth) — `aot_support` maps each `BuiltinKind` to one
    // `BackendImplementation` and has no further answer — so the TOTAL is not an independent
    // fact and is asserted as the sum rather than as a second literal. A standalone
    // `assert_eq!(exceptional.len(), 410)` used to sit above the loop; it went stale the
    // moment a prelude family landed and failed every run while the per-bucket numbers
    // right here said exactly which bucket had moved.
    //
    // - `language_constructs` — compiled as syntax, not calls (`isset` and friends).
    // - `dedicated_syntax` — the one surface with its own parser production.
    // - `unsupported` — 0: `AOT_IMPLEMENTATION_PENDING` in `support.rs` is empty after the
    //   merge; `register_tick_function` and `unregister_tick_function` have registry bindings
    //   on both backends, and the eval-only reflection list is gone (`get_called_class`,
    //   `get_class_methods` and `get_class_vars` are all compiled now, the last through
    //   `crate::class_vars_prelude`, which moved it to `preludes`).
    // - `rewrites` — the date/calendar names the name resolver rewrites.
    // - `preludes` — every PHP-declared prelude function outside `ext/curl`. To re-derive:
    //   count `BuiltinKind::PreludeProvided` contracts whose `area` is not `Area::Curl`
    //   across `catalog_data.rs`, `catalog_xml.rs` and `catalog_surfaces.rs`. It moves
    //   whenever a prelude family lands, which is the ONLY number here that routinely does.
    assert_eq!(language_constructs, 5);
    assert_eq!(dedicated_syntax, 1);
    assert_eq!(unsupported, 0);
    assert_eq!(
        compiler_transforms,
        BTreeSet::from(["func_get_arg", "func_get_args", "func_num_args"])
    );
    assert_eq!(rewrites, 54);
    assert_eq!(preludes.len(), 519 + pgsql.len() + 137 + 19);
    for contract in pgsql {
        assert!(
            preludes.contains(contract.name),
            "{} must use the FTP and PostgreSQL preludes",
            contract.name
        );
    }
    assert_eq!(preludes.len(), PRELUDE_PROVIDED_NON_CURL);
    assert_eq!(
        exceptional_len,
        language_constructs
            + dedicated_syntax
            + compiler_transforms.len()
            + unsupported
            + rewrites
            + preludes.len(),
        "every non-registry contract lands in exactly one of the six buckets"
    );
    for name in [
        "hash_copy",
        "hash_final",
        "hash_hkdf",
        "hash_init",
        "hash_pbkdf2",
        "hash_update",
        "hash_update_stream",
        "md5_file",
        "mhash",
        "preg_grep",
        "zend_version",
    ] {
        assert!(preludes.contains(name), "{name} must keep its prelude route");
    }

    let hash_init = contracts()
        .iter()
        .find(|contract| contract.name == "hash_init")
        .expect("hash_init contract must exist");
    let profile = aot_signature_profile(hash_init);
    assert_eq!(profile.signature.params.len(), 4);
    assert_eq!(profile.override_reason, None);

    let hash = contracts()
        .iter()
        .find(|contract| contract.name == "hash")
        .expect("hash contract must exist");
    let profile = aot_signature_profile(hash);
    assert_eq!(profile.signature.params.len(), 3);
    assert_eq!(
        profile.override_reason,
        Some(AotSignatureOverrideReason::PreludeRoutedParameters)
    );
}

/// Verifies the PHP-visible curl surface is audited like every other builtin.
///
/// Feature-off this proves the surface is wholly absent — no `curl_*` contract and no
/// Magician binding claiming one. Feature-on it applies, per contract, every check the
/// shared machinery can express for a `PreludeProvided` entry:
///
/// - catalog classification: `Area::Curl`, `BuiltinKind::PreludeProvided`, neither
///   `internal` nor `extension`, and a `curl_` PHP name;
/// - the AOT route (`Prelude`) with no deliberate signature divergence;
/// - the eval route (`Registry`) with no deliberate signature divergence, plus the
///   documented `EvalExecution` classification each contract must carry;
/// - that Magician actually EXPOSES a binding whose metadata is the contract's signature
///   — see the note below on what that can and cannot prove;
/// - both backends' public name sets: a prelude-routed name is deliberately absent from
///   the compiler's registry-derived name set and present in Magician's.
///
/// WHAT THE EVAL SIGNATURE COMPARISON IS, PRECISELY. It is an existence-and-derivation
/// check, NOT a drift detector, and calling it the latter would overstate this suite.
/// `eval_builtin!` submits only a contract ID, and `EvalBuiltinSpec::from_binding`
/// builds params, by-reference markers, required count and variadic name straight out of
/// `eval_signature(contract)` — so `assert_signature_shape` compares the contract with
/// itself, and a catalog signature change moves both sides together. That is main's
/// single-source-of-truth architecture working as designed, not a hole: it makes eval
/// signature drift unrepresentable rather than merely detected. What the comparison still
/// proves is that a binding exists for the name, resolves its contract, and survives
/// `from_binding`'s own audits.
///
/// STRUCTURALLY INAPPLICABLE, and why. There is no AOT *registry* signature to compare
/// against: a prelude-provided contract has no `builtin!` binding by definition, so
/// `elephc::builtin_metadata::builtin_signature_metadata` answers `None`. This is not a
/// curl exemption — `backend_signature_shapes_derive_from_shared_contracts` skips the
/// four `hash_*` prelude contracts for exactly the same reason, and has since the
/// shared-contract migration. It also means the substantive signature parity for this
/// surface is NOT here: the compiler side of a prelude contract is the PHP function the
/// prelude injects, which is genuinely written by hand and can genuinely drift, and it is
/// compared against the catalog — names, types, by-reference markers and DEFAULT VALUES —
/// by `builtins::parity_tests::prelude_contracts_match_their_injected_signatures`, a lib
/// test rather than one here because the prelude sources are `pub(crate)`.
#[test]
fn curl_php_surface_is_a_full_parity_citizen() {
    let curl_surface = contracts()
        .iter()
        .filter(|contract| matches!(contract.area, Area::Curl) && !contract.internal)
        .collect::<Vec<_>>();
    assert_eq!(
        curl_surface.len(),
        CURL_SURFACE_LEN,
        "PHP-visible curl contract count"
    );

    let aot_names = elephc::builtin_metadata::php_visible_builtin_names()
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    let eval_names = elephc_magician::builtin_metadata::php_visible_builtin_names()
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();

    for contract in &curl_surface {
        let name = contract.name;
        assert!(name.starts_with("curl_"), "{name} is not a curl PHP name");
        assert_eq!(contract.kind, BuiltinKind::PreludeProvided, "{name} kind");
        assert!(!contract.extension, "{name} is not a strict-PHP extension");
        assert_eq!(
            aot_support(contract),
            BackendSupport::Implemented(BackendImplementation::Prelude),
            "{name} AOT route"
        );
        assert_eq!(
            aot_signature_profile(contract).override_reason,
            None,
            "{name} must not diverge from the canonical AOT signature"
        );
        assert_eq!(
            eval_support(contract),
            BackendSupport::Implemented(BackendImplementation::Registry),
            "{name} eval route"
        );
        assert_eq!(
            eval_signature_profile(contract).override_reason,
            None,
            "{name} must not diverge from the canonical eval signature"
        );

        let expected_reason = if CURL_BY_REF_CONTRACTS.contains(&name) {
            EvalAdapterReason::ByReferenceOrLvalue
        } else {
            EvalAdapterReason::DynamicLanguageSurface
        };
        assert_eq!(
            eval_execution(contract),
            Some(EvalExecution::Adapter {
                runtime_builtin: None,
                reason: expected_reason,
            }),
            "{name} eval execution route"
        );

        let actual = elephc_magician::builtin_metadata::builtin_signature_metadata(name)
            .unwrap_or_else(|| panic!("missing eval signature for {name}"));
        assert_signature_shape(
            name,
            eval_signature(contract),
            &actual.params,
            actual.required_param_count,
            actual.default_param_count,
            actual.variadic.as_deref(),
            &actual.by_ref_params,
            contract.variadic_by_ref,
        );

        assert!(
            !aot_names.contains(name),
            "{name} reaches AOT through the prelude, not the builtin registry"
        );
        assert!(eval_names.contains(name), "{name} missing from Magician");
    }

    let by_ref_seen = curl_surface
        .iter()
        .filter(|contract| contract.params.iter().any(|param| param.by_ref))
        .map(|contract| contract.name)
        .collect::<BTreeSet<_>>();
    let expected_by_ref = if CURL_SURFACE_LEN == 0 {
        BTreeSet::new()
    } else {
        CURL_BY_REF_CONTRACTS.iter().copied().collect::<BTreeSet<_>>()
    };
    assert_eq!(by_ref_seen, expected_by_ref, "curl by-reference surface");

    let stray = eval_names
        .iter()
        .filter(|name| name.starts_with("curl_"))
        .count();
    assert_eq!(
        stray, CURL_SURFACE_LEN,
        "Magician must expose exactly the curl contracts the catalog publishes"
    );
}

/// Verifies the public compiler and Magician name sets match shared support records.
#[test]
fn backend_public_name_sets_derive_from_shared_support() {
    let expected_aot = contracts()
        .iter()
        .filter(|contract| !contract.internal)
        .filter(|contract| {
            matches!(
                aot_support(contract),
                BackendSupport::Implemented(
                    BackendImplementation::Registry
                        | BackendImplementation::LanguageConstruct
                        | BackendImplementation::DedicatedSyntax
                        | BackendImplementation::CompilerTransform
                )
            )
        })
        .map(|contract| contract.name)
        .collect::<BTreeSet<_>>();
    let actual_aot = elephc::builtin_metadata::php_visible_builtin_names()
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    assert_eq!(actual_aot, expected_aot);

    let expected_eval = contracts()
        .iter()
        .filter(|contract| {
            matches!(
                eval_support(contract),
                BackendSupport::Implemented(BackendImplementation::Registry)
            )
        })
        .map(|contract| contract.name)
        .collect::<BTreeSet<_>>();
    let actual_eval = elephc_magician::builtin_metadata::php_visible_builtin_names()
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    assert_eq!(actual_eval, expected_eval);
}

/// Verifies target-filtered metadata follows PCNTL's Linux and macOS availability contracts.
#[test]
fn target_public_name_sets_filter_platform_specific_pcntl_builtins() {
    use elephc::codegen_support::platform::{AppleVariant, Arch, Platform, Target};

    let macos = elephc::builtin_metadata::php_visible_builtin_names_for_target(Target::new(
        Platform::MacOS,
        Arch::AArch64,
    ))
    .into_iter()
    .collect::<BTreeSet<_>>();
    let linux = elephc::builtin_metadata::php_visible_builtin_names_for_target(Target::new(
        Platform::Linux,
        Arch::AArch64,
    ))
    .into_iter()
    .collect::<BTreeSet<_>>();
    let ios = elephc::builtin_metadata::php_visible_builtin_names_for_target(Target::new_apple(
        Arch::AArch64,
        AppleVariant::IOS,
    ))
    .into_iter()
    .collect::<BTreeSet<_>>();
    let ios_sim = elephc::builtin_metadata::php_visible_builtin_names_for_target(
        Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
    )
    .into_iter()
    .collect::<BTreeSet<_>>();

    assert!(macos.contains("pcntl_getqos_class"));
    assert!(macos.contains("pcntl_setqos_class"));
    assert!(!macos.contains("pcntl_getcpu"));
    assert!(!macos.contains("pcntl_unshare"));

    assert!(!linux.contains("pcntl_getqos_class"));
    assert!(!linux.contains("pcntl_setqos_class"));
    assert!(linux.contains("pcntl_getcpu"));
    assert!(linux.contains("pcntl_unshare"));

    for ios_names in [&ios, &ios_sim] {
        assert!(!ios_names.contains("pcntl_fork"));
        assert!(!ios_names.contains("pcntl_exec"));
        assert!(!ios_names.contains("pcntl_wait"));
        assert!(!ios_names.contains("pcntl_waitpid"));
        assert!(!ios_names.contains("pcntl_alarm"));
        assert!(!ios_names.contains("pcntl_signal"));
        assert!(!ios_names.contains("pcntl_daemon"));
        assert!(!ios_names.contains("posix_setpgid"));
        assert!(!ios_names.contains("posix_setsid"));
        assert!(!ios_names.contains("posix_kill"));
        assert!(!ios_names.contains("posix_isatty"));
        assert!(!ios_names.contains("pcntl_getcpu"));
        assert!(!ios_names.contains("pcntl_getqos_class"));
    }
}

/// Verifies each backend exposes exactly the signature profile selected by the contract.
#[test]
fn backend_signature_shapes_derive_from_shared_contracts() {
    for contract in contracts() {
        if matches!(
            aot_support(contract),
            BackendSupport::Implemented(BackendImplementation::Registry)
        ) {
            let actual = elephc::builtin_metadata::builtin_signature_metadata(contract.name)
                .unwrap_or_else(|| panic!("missing AOT signature for {}", contract.name));
            assert_signature_shape(
                contract.name,
                contract.signature(),
                &actual.params,
                actual.required_param_count,
                actual.default_param_count,
                actual.variadic.as_deref(),
                &actual.by_ref_params,
                contract.variadic_by_ref,
            );
        }

        if matches!(
            eval_support(contract),
            BackendSupport::Implemented(BackendImplementation::Registry)
        ) {
            let actual =
                elephc_magician::builtin_metadata::builtin_signature_metadata(contract.name)
                    .unwrap_or_else(|| panic!("missing eval signature for {}", contract.name));
            assert_signature_shape(
                contract.name,
                eval_signature(contract),
                &actual.params,
                actual.required_param_count,
                actual.default_param_count,
                actual.variadic.as_deref(),
                &actual.by_ref_params,
                contract.variadic_by_ref,
            );
        }
    }
}

/// Verifies strict-PHP extension visibility is selected by the shared contract.
#[test]
fn extension_builtin_sets_derive_from_shared_contracts() {
    let expected_aot = contracts()
        .iter()
        .filter(|contract| contract.extension && !contract.internal)
        .filter(|contract| {
            matches!(
                aot_support(contract),
                BackendSupport::Implemented(
                    BackendImplementation::Registry | BackendImplementation::DedicatedSyntax
                )
            )
        })
        .map(|contract| contract.name)
        .collect::<BTreeSet<_>>();
    let actual_aot = elephc::builtin_metadata::extension_builtin_names()
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    assert_eq!(actual_aot, expected_aot);

    let expected_eval = contracts()
        .iter()
        .filter(|contract| contract.extension)
        .filter(|contract| {
            matches!(
                eval_support(contract),
                BackendSupport::Implemented(BackendImplementation::Registry)
            )
        })
        .map(|contract| contract.name)
        .collect::<BTreeSet<_>>();
    let actual_eval = elephc_magician::builtin_metadata::extension_builtin_names()
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    assert_eq!(actual_eval, expected_eval);
}

/// Verifies implementation metadata exists exactly when the shared eval support says it must.
#[test]
fn eval_registry_coverage_matches_shared_support_records() {
    for contract in contracts() {
        let registered =
            elephc_magician::builtin_metadata::php_visible_builtin_is_registry_declared(
                contract.name,
            );
        let expected = matches!(
            eval_support(contract),
            BackendSupport::Implemented(BackendImplementation::Registry)
        );
        assert_eq!(registered, expected, "{} eval coverage", contract.name);
    }
}

/// Compares one backend metadata view with a neutral signature profile.
fn assert_signature_shape(
    name: &str,
    expected: BuiltinSignature,
    actual_params: &[String],
    actual_required: usize,
    actual_defaults: usize,
    actual_variadic: Option<&str>,
    actual_by_ref: &[String],
    variadic_by_ref: bool,
) {
    let expected_params = expected
        .params
        .iter()
        .map(|param| param.name)
        .chain(expected.variadic)
        .collect::<Vec<_>>();
    let expected_defaults = expected
        .params
        .iter()
        .filter(|param| param.default.is_some())
        .count()
        + usize::from(expected.variadic.is_some());
    let mut expected_by_ref = expected
        .params
        .iter()
        .filter(|param| param.by_ref)
        .map(|param| param.name)
        .collect::<Vec<_>>();
    if let Some(variadic) = expected.variadic.filter(|_| variadic_by_ref) {
        expected_by_ref.push(variadic);
    }

    assert_eq!(actual_params, expected_params, "{name} parameter names");
    assert_eq!(
        actual_required,
        expected.required_param_count(),
        "{name} required parameter count"
    );
    assert_eq!(actual_defaults, expected_defaults, "{name} default count");
    assert_eq!(
        actual_variadic,
        expected.variadic,
        "{name} variadic name"
    );
    assert_eq!(actual_by_ref, expected_by_ref, "{name} by-reference params");
}
