//! Purpose:
//! Unit tests for `src/cli.rs`: top-level dispatch, help routing, build/check
//! parsing, and configuration mapping.
//!
//! Called from:
//! - `cargo test --lib` through the `cli::tests` module.
//!
//! Key details:
//! - These are child-module tests, so they may call `super::*` private helpers.
//! - Process-level CLI behavior lives in `tests/cli_tests.rs`.

use super::*;

/// `--with-<name>` must not offer the two mechanism names by another door.
///
/// `instrument` and `probe` are ordinary bridges, and the accepted set is
/// derived from the bridge table — so without an explicit exclusion the CLI
/// keeps accepting `--with-instrument` and, worse, *advertises* both names in
/// the error text every user sees after a typo. That is the surface the
/// single `--with-monitoring` flag exists to replace, reachable by a route
/// nobody thought to check.
#[test]
fn the_with_surface_offers_the_capability_not_its_mechanisms() {
    let names = super::with_flag_names();
    for hidden in super::MONITORING_BRIDGES {
        assert!(
            !names.contains(&hidden),
            "--with-{hidden} is still offered; the accepted set is what the \
             error text advertises"
        );
        assert!(
            !super::with_flag_is_known(hidden),
            "--with-{hidden} is still accepted"
        );
    }
    assert!(
        names.contains(&"monitoring"),
        "the capability that replaced them must be listed"
    );
    // The exclusion must be surgical: every other bridge stays offered.
    assert!(names.contains(&"pdo") && names.contains(&"tls"));
}

use crate::codegen::platform::{AppleVariant, Arch, Platform};

/// Preserves repeated constant names and both CLI spellings for producer selection.
#[test]
fn phpext_constant_selection_accepts_repeated_flags() {
    let args = ["elephc", "--emit", "phpext", "--export-constant", "Demo\\VERSION",
        "--export-constant=LIMIT", "module.php"].map(str::to_string);
    let config = compile_config(&args);
    assert_eq!(config.export_constants, ["Demo\\VERSION", "LIMIT"]);
    assert_eq!(config.emit, Emit::Phpext);
}

/// Extracts the compile configuration returned for an explicit build.
fn compile_config(args: &[String]) -> CliConfig {
    let mut build_args = vec![args[0].clone(), "build".into()];
    build_args.extend_from_slice(&args[1..]);
    let Command::Build(config) = parse_args(&build_args) else {
        panic!("expected build command");
    };
    config
}

/// Verifies the symbol table is stripped unless the invocation asks to keep it.
///
/// The default is the load-bearing part: stripping removes about a quarter of every linked
/// executable, so a regression that silently flipped this back would cost that on every build
/// while breaking nothing a test would otherwise notice.
#[test]
fn symbols_are_stripped_unless_kept() {
    let default = compile_config(&["elephc".to_string(), "app.php".to_string()]);
    assert!(!default.keep_symbols, "stripping is the default");

    let kept = compile_config(&[
        "elephc".to_string(),
        "--keep-symbols".to_string(),
        "app.php".to_string(),
    ]);
    assert!(kept.keep_symbols, "--keep-symbols must keep the symbol table");
}

/// Verifies `--debug-info` and `--keep-symbols` are independent flags.
///
/// They are consumed together at link time — either one keeps the names — but each must parse
/// on its own, so that reading one out of the config cannot be mistaken for the other.
#[test]
fn debug_info_and_keep_symbols_parse_independently() {
    let debug = compile_config(&[
        "elephc".to_string(),
        "--debug-info".to_string(),
        "app.php".to_string(),
    ]);
    assert!(debug.emit_debug_info);
    assert!(!debug.keep_symbols, "--debug-info is not --keep-symbols");

    let both = compile_config(&[
        "elephc".to_string(),
        "--debug-info".to_string(),
        "--keep-symbols".to_string(),
        "app.php".to_string(),
    ]);
    assert!(both.emit_debug_info && both.keep_symbols);
}

/// Verifies `--keep-symbols` appears in the build/check reference.
///
/// `docs/compiling/cli-reference.md` is authoritative and must stay in sync with this file; a
/// flag missing from the scoped help is the first way those two drift apart.
#[test]
fn keep_symbols_is_documented_in_help() {
    assert!(COMPILE_HELP.contains("--keep-symbols"));
}

/// Verifies an empty or flag-like `--define` symbol is rejected, matching the
/// `--define=` form, so the two spellings no longer behave inconsistently.
#[test]
fn empty_or_flag_like_define_symbol_is_rejected() {
    assert!(validate_define_symbol("").is_err());
    assert!(validate_define_symbol("--strict-php").is_err());
    assert!(validate_define_symbol("=FOO").is_err());
}

/// Verifies a normal `--define` symbol is accepted.
#[test]
fn non_empty_define_symbol_is_accepted() {
    assert!(validate_define_symbol("FEATURE").is_ok());
}

/// Verifies the canonical `--emit` spellings parse to the expected `Emit` variants.
#[test]
fn emit_kind_parses_canonical_spellings() {
    assert_eq!(parse_emit("executable"), Emit::Executable);
    assert_eq!(parse_emit("cdylib"), Emit::Cdylib);
    assert_eq!(parse_emit("staticlib"), Emit::Staticlib);
    assert_eq!(parse_emit("phpext"), Emit::Phpext);
}

/// Verifies the accepted aliases map to their canonical variants so users coming
/// from cargo (`cdylib`/`dylib`) and unix toolchains (`shared`, `bin`) all work.
#[test]
fn emit_kind_accepts_aliases() {
    assert_eq!(parse_emit("exe"), Emit::Executable);
    assert_eq!(parse_emit("bin"), Emit::Executable);
    assert_eq!(parse_emit("dylib"), Emit::Cdylib);
    assert_eq!(parse_emit("shared"), Emit::Cdylib);
    assert_eq!(parse_emit("static"), Emit::Staticlib);
    assert_eq!(parse_emit("lib"), Emit::Staticlib);
}

/// Verifies `lib` is advertised as a static-library alias rather than being
/// mistaken for the dynamic-library family.
#[test]
fn help_identifies_lib_as_a_staticlib_alias() {
    assert!(COMPILE_HELP.contains("static/lib (`lib` is staticlib)"));
}

/// Verifies iOS code generation produces host-consumable libraries rather
/// than a CLI executable that cannot be installed as an iOS application.
#[test]
fn ios_rejects_executable_artifacts_but_allows_analysis_and_libraries() {
    for target in [
        Target::new_apple(Arch::AArch64, AppleVariant::IOS),
        Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
    ] {
        assert!(validate_target_output(target, Emit::Executable, false, false).is_err());
        assert!(validate_target_output(target, Emit::Staticlib, false, false).is_ok());
        assert!(validate_target_output(target, Emit::Cdylib, false, false).is_ok());
        assert!(validate_target_output(target, Emit::Phpext, false, false).is_err());
        assert!(validate_target_output(target, Emit::Executable, true, false).is_ok());
        assert!(validate_target_output(target, Emit::Executable, false, true).is_ok());
    }
    assert!(
        validate_target_output(
            Target::new(Platform::MacOS, Arch::AArch64),
            Emit::Executable,
            false,
            false,
        )
        .is_ok()
    );
}

/// Verifies the canonical `--ir-opt=` spellings toggle the EIR optimization
/// pass driver, with `on` enabling it and `off` disabling it.
#[test]
fn ir_opt_parses_on_and_off() {
    assert!(parse_ir_opt("on"));
    assert!(!parse_ir_opt("off"));
}

/// Verifies the register-allocator toggle parses its canonical spellings.
#[test]
fn regalloc_parses_linear_and_stack() {
    assert!(parse_regalloc("linear"));
    assert!(!parse_regalloc("stack"));
}

/// Verifies `--web` sets the web flag on the parsed config.
#[test]
fn web_flag_sets_web() {
    let args = vec!["elephc".into(), "--web".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.web);
    assert_eq!(config.web_isolation, WebIsolation::Worker);
    assert!(!config.web_application);
}

/// Both lifecycle spellings retain request semantics unless application is explicit.
#[test]
fn web_lifecycle_selects_application_explicitly() {
    for (value, expected) in [("request", false), ("application", true)] {
        for flags in [vec![format!("--web-lifecycle={value}")], vec!["--web-lifecycle".into(), value.into()]] {
            let mut args = vec!["elephc".into(), "--web".into()];
            args.extend(flags);
            args.push("app.php".into());
            assert_eq!(compile_config(&args).web_application, expected);
        }
    }
}

/// Verifies all explicit web-isolation spellings select their compile-time model.
#[test]
fn web_isolation_parses_all_modes() {
    for (value, expected) in [
        ("worker", WebIsolation::Worker),
        ("pool", WebIsolation::Pool),
        ("request", WebIsolation::Request),
    ] {
        let args = vec![
            "elephc".into(),
            "--web".into(),
            format!("--web-isolation={value}"),
            "app.php".into(),
        ];
        assert_eq!(compile_config(&args).web_isolation, expected);
    }
}

/// Verifies the split spelling selects the same mode as the equals spelling.
#[test]
fn web_isolation_accepts_split_form() {
    let args = vec![
        "elephc".into(),
        "--web".into(),
        "--web-isolation".into(),
        "pool".into(),
        "app.php".into(),
    ];
    assert_eq!(compile_config(&args).web_isolation, WebIsolation::Pool);
}

/// Verifies the absence of `--web` leaves the web flag off.
#[test]
fn no_web_flag_defaults_off() {
    let args = vec!["elephc".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(!config.web);
    assert_eq!(config.web_isolation, WebIsolation::Worker);
}

/// Verifies every maintained PHP minor maps to its exact compatibility profile.
#[test]
fn maintained_php_versions_parse() {
    assert_eq!(parse_php_version("8.0").version_id(), 80000);
    assert_eq!(parse_php_version("8.1").version_id(), 80100);
    assert_eq!(parse_php_version("8.2").version_id(), 80200);
    assert_eq!(parse_php_version("8.3").version_id(), 80300);
    assert_eq!(parse_php_version("8.4").version_id(), 80400);
    assert_eq!(parse_php_version("8.5").version_id(), 80500);
    assert_eq!(parse_php_version("8.6").version_id(), 80600);
}

/// Verifies both CLI spellings store the selected PHP compatibility profile.
#[test]
fn php_version_flag_accepts_split_and_equals_forms() {
    let split = vec![
        "elephc".into(),
        "--php-version".into(),
        "8.3".into(),
        "app.php".into(),
    ];
    let equals = vec![
        "elephc".into(),
        "--php-version=8.4".into(),
        "app.php".into(),
    ];
    assert_eq!(compile_config(&split).php_version, crate::web_prelude::PhpVersion::Php83);
    assert_eq!(compile_config(&equals).php_version, crate::web_prelude::PhpVersion::Php84);
}

/// Verifies the compatibility profile defaults to the newest maintained PHP minor.
#[test]
fn php_version_defaults_to_85() {
    let args = vec!["elephc".into(), "app.php".into()];
    let config = compile_config(&args);
    assert_eq!(config.php_version, crate::web_prelude::PhpVersion::Php85);
}

/// Verifies `--with-pdo` records the crate for force-link/prelude forcing
/// without touching the web mode.
#[test]
fn with_pdo_records_forced_crate() {
    let args = vec!["elephc".into(), "--with-pdo".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.with_crates.contains("pdo"));
    assert!(!config.web);
}

/// Verifies `--with-ffi` records the FFI bridge for force-linking and prelude forcing.
#[test]
fn with_ffi_records_forced_crate() {
    let args = vec!["elephc".into(), "--with-ffi".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.with_crates.contains("ffi"));
    assert!(!config.web);
}

/// Verifies `--with-zip` records the archive bridge for force-linking and prelude forcing.
#[test]
fn with_zip_records_forced_crate() {
    let args = vec!["elephc".into(), "--with-zip".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.with_crates.contains("zip"));
    assert!(!config.web);
}

/// Verifies `--with-iconv` records the charset bridge for force-linking.
#[test]
fn with_iconv_records_forced_crate() {
    let args = vec!["elephc".into(), "--with-iconv".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.with_crates.contains("iconv"));
    assert!(!config.web);
}

/// Retains the standalone native reference bridge without enabling eval or web modes.
#[test]
fn with_reference_records_forced_crate() {
    let args = vec!["elephc".into(), "--with-reference".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.with_crates.contains("reference"));
    assert!(!config.with_crates.contains("eval"));
    assert!(!config.web);
}

/// Verifies `--with-regex` records the dynamic-code regex capability without web mode.
#[test]
fn with_regex_records_runtime_capability() {
    let args = vec![
        "elephc".into(),
        "--with-regex".into(),
        "app.php".into(),
    ];
    let config = compile_config(&args);
    assert!(config.with_crates.contains("regex"));
    assert!(!config.web);
}

/// Verifies `--with-mysqli` records the runtime capability that force-injects
/// the mysqli prelude (which links the shared `elephc_pdo` archive), without
/// touching web mode.
#[test]
fn with_mysqli_records_runtime_capability() {
    let args = vec![
        "elephc".into(),
        "--with-mysqli".into(),
        "app.php".into(),
    ];
    let config = compile_config(&args);
    assert!(config.with_crates.contains("mysqli"));
    assert!(!config.web);
}

/// Verifies a project `[ini]` memory_limit added after CLI parsing still grows the
/// default arena, and that a hexadecimal startup quantity is accepted by the same pass.
#[test]
fn merged_project_memory_limit_sizes_the_arena() {
    let args = ["elephc", "app.php"].map(str::to_string);
    let mut config = compile_config(&args);
    config.ini_overrides = vec![("memory_limit".into(), "256M".into())];
    config.heap_size = 134_217_728;
    config.heap_size_explicit = false;
    super::apply_startup_memory_limit(&mut config, false);
    assert_eq!(config.heap_size, 256 * 1024 * 1024);

    config.ini_overrides = vec![("memory_limit".into(), "0x800000".into())];
    config.heap_size = 134_217_728;
    super::apply_startup_memory_limit(&mut config, false);
    assert_eq!(config.heap_size, 134_217_728);
    assert_eq!(
        crate::codegen_support::startup_memory_limit_value("0x800000"),
        Some(8 * 1024 * 1024)
    );
}

/// Verifies multiple `--with-<name>` flags accumulate into the forced set.
#[test]
fn multiple_with_crates_accumulate() {
    let args = vec![
        "elephc".into(),
        "--with-pdo".into(),
        "--with-tls".into(),
        "--with-pcntl".into(),
        "app.php".into(),
    ];
    let config = compile_config(&args);
    assert!(config.with_crates.contains("pdo"));
    assert!(config.with_crates.contains("tls"));
    assert!(config.with_crates.contains("pcntl"));
}

/// `--with` accepts a comma-separated capability list with either spelling, and
/// expands each name exactly like its `--with-<name>` equivalent.
#[test]
fn unified_with_accepts_a_capability_list() {
    let split = compile_config(&[
        "elephc".to_string(),
        "--with".to_string(),
        "pdo, zip,ffi,pcntl".to_string(),
        "app.php".to_string(),
    ]);
    assert!(split.with_crates.contains("pdo"));
    assert!(split.with_crates.contains("zip"));
    assert!(split.with_crates.contains("ffi"));
    assert!(split.with_crates.contains("pcntl"));

    let equals = compile_config(&[
        "elephc".to_string(),
        "--with=tls".to_string(),
        "app.php".to_string(),
    ]);
    assert!(equals.with_crates.contains("tls"));

    let monitoring = compile_config(&[
        "elephc".to_string(),
        "--with=monitoring".to_string(),
        "app.php".to_string(),
    ]);
    assert!(matches!(
        monitoring.instrument,
        crate::codegen::Instrumentation::All
    ));
    assert!(monitoring.with_crates.contains("instrument"));
    assert!(monitoring.with_crates.contains("probe"));

    let web = compile_config(&[
        "elephc".to_string(),
        "--with".to_string(),
        "web".to_string(),
        "app.php".to_string(),
    ]);
    assert!(web.web);
}

/// `--instrument` and `--instrument=NAMES` are the user-facing spellings for
/// the profiling capability, while `--apm` selects transaction monitoring alone.
#[test]
fn instrument_and_apm_are_the_primary_monitoring_flags() {
    let all = compile_config(&[
        "elephc".to_string(),
        "--instrument".to_string(),
        "app.php".to_string(),
    ]);
    assert!(matches!(all.instrument, crate::codegen::Instrumentation::All));
    assert!(all.with_crates.contains("instrument") && all.with_crates.contains("probe"));

    let named = compile_config(&[
        "elephc".to_string(),
        "--instrument=Foo,Bar*".to_string(),
        "app.php".to_string(),
    ]);
    let crate::codegen::Instrumentation::Only(names) = named.instrument else {
        panic!("expected named instrumentation");
    };
    assert_eq!(names, vec!["Foo".to_string(), "Bar*".to_string()]);

    let apm = compile_config(&[
        "elephc".to_string(),
        "--apm".to_string(),
        "app.php".to_string(),
    ]);
    assert!(matches!(apm.instrument, crate::codegen::Instrumentation::Off));
    assert!(apm.with_crates.contains("probe") && !apm.with_crates.contains("instrument"));
}

/// Verifies `--with-web` aliases `--web` (full web mode) instead of being
/// recorded as a plain force-link crate, since elephc_web owns the entry point.
#[test]
fn with_web_aliases_web_mode() {
    let args = vec!["elephc".into(), "--with-web".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.web);
    assert!(config.with_crates.is_empty());
}

/// Verifies the default has no forced crates so non-`--with` builds are unaffected.
#[test]
fn no_with_flag_defaults_empty() {
    let args = vec!["elephc".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.with_crates.is_empty());
}

/// Verifies `--ini KEY=VALUE` splits on the first `=`, trims the key, and preserves a value
/// that itself contains `=`; an empty or `=`-less assignment is rejected.
#[test]
fn ini_assignment_splits_on_first_equals() {
    assert_eq!(
        parse_ini_assignment("opcache.enable_cli=1").unwrap(),
        ("opcache.enable_cli".to_string(), "1".to_string())
    );
    // Value keeps later `=` intact (split on FIRST `=`).
    assert_eq!(
        parse_ini_assignment("opcache.blacklist_filename=a=b").unwrap(),
        ("opcache.blacklist_filename".to_string(), "a=b".to_string())
    );
    // A stray space around the key is trimmed.
    assert_eq!(
        parse_ini_assignment(" opcache.jit =tracing").unwrap(),
        ("opcache.jit".to_string(), "tracing".to_string())
    );
    // PHP's INI scanner strips one pair of surrounding double quotes.
    assert_eq!(
        parse_ini_assignment("open_basedir=\"/tmp\"").unwrap(),
        ("open_basedir".to_string(), "/tmp".to_string())
    );
    assert!(parse_ini_assignment("no_equals_here").is_err());
    assert!(parse_ini_assignment("=value").is_err());
}

/// Verifies repeated `--ini` flags (both split and `=` spellings) accumulate in order, and
/// the default is an empty override list.
#[test]
fn ini_flags_accumulate_in_order() {
    let args = vec![
        "elephc".into(),
        "--ini".into(),
        "opcache.enable_cli=1".into(),
        "--ini=opcache.jit=tracing".into(),
        "app.php".into(),
    ];
    let config = compile_config(&args);
    assert_eq!(
        config.ini_overrides,
        vec![
            ("opcache.enable_cli".to_string(), "1".to_string()),
            ("opcache.jit".to_string(), "tracing".to_string()),
        ]
    );

    let no_ini = compile_config(&["elephc".into(), "app.php".into()]);
    assert!(no_ini.ini_overrides.is_empty());
}

/// Verifies `--strict-php` sets the strict-PHP flag on the parsed config.
#[test]
fn strict_php_flag_sets_strict() {
    let args = vec!["elephc".into(), "--strict-php".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.strict_php);
}

/// Verifies the absence of `--strict-php` leaves strict mode off.
#[test]
fn no_strict_php_flag_defaults_off() {
    let args = vec!["elephc".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(!config.strict_php);
}

/// Verifies strict mode and conditional symbols may coexist for mixed PHP/LFC projects.
#[test]
fn strict_php_with_define_is_accepted() {
    let args = vec![
        "elephc".into(),
        "--strict-php".into(),
        "--define".into(),
        "FEATURE".into(),
        "app.lfc".into(),
    ];
    let config = compile_config(&args);
    assert!(config.strict_php);
    assert!(config.defines.contains("FEATURE"));
}

/// Verifies `--strict-locals` sets the strict_locals flag on the parsed config.
#[test]
fn strict_locals_flag_sets_strict_locals() {
    let args = vec!["elephc".into(), "--strict-locals".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.strict_locals);
}

/// Verifies the absence of `--strict-locals` defaults to permissive local retyping.
#[test]
fn no_strict_locals_flag_defaults_off() {
    let args = vec!["elephc".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(!config.strict_locals);
}

/// Verifies `--quiet` sets the quiet flag.
#[test]
fn quiet_flag_sets_quiet() {
    let args = vec!["elephc".into(), "--quiet".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.quiet);
}

/// Verifies `-q` is accepted as a short alias for `--quiet`.
#[test]
fn short_quiet_flag_sets_quiet() {
    let args = vec!["elephc".into(), "-q".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(config.quiet);
}

/// Verifies quiet defaults to false when not passed.
#[test]
fn quiet_defaults_to_false() {
    let args = vec!["elephc".into(), "app.php".into()];
    let config = compile_config(&args);
    assert!(!config.quiet);
}

/// Verifies `--help` is detected anywhere in the argument list.
#[test]
fn wants_help_detects_long_flag_anywhere() {
    let args = vec![
        "elephc".into(),
        "--check".into(),
        "--help".into(),
        "app.php".into(),
    ];
    assert!(wants_help(&args));
}

/// Verifies `-h` is detected as the short alias for `--help`.
#[test]
fn wants_help_detects_short_flag() {
    let args = vec!["elephc".into(), "-h".into()];
    assert!(wants_help(&args));
}

/// Verifies a normal argument list without `--help`/`-h` is not mistaken for a help request.
#[test]
fn wants_help_false_without_help_flag() {
    let args = vec!["elephc".into(), "app.php".into()];
    assert!(!wants_help(&args));
}

/// Verifies `--version` is detected anywhere in the argument list.
#[test]
fn wants_version_detects_long_flag_anywhere() {
    let args = vec![
        "elephc".into(),
        "--check".into(),
        "--version".into(),
        "app.php".into(),
    ];
    assert!(wants_version(&args));
}

/// Verifies `-V` is detected as the short alias for `--version`.
#[test]
fn wants_version_detects_short_flag() {
    let args = vec!["elephc".into(), "-V".into()];
    assert!(wants_version(&args));
}

/// Verifies normal arguments are not mistaken for a version request.
#[test]
fn wants_version_false_without_version_flag() {
    let args = vec!["elephc".into(), "app.php".into()];
    assert!(!wants_version(&args));
}

/// The report a release probe reads must name every bridge in the table.
///
/// This is the whole mechanism: the probe unpacks a tarball and asks the
/// binary inside it which archives it needs, so a bridge the report omits
/// is a bridge the probe cannot check was packed — silently, and only in
/// the shipped artifact, which is the one place no in-repo test can look.
/// Derived from `crate_flag_names()` so the next bridge is covered by the
/// edit that declares it rather than by anyone remembering this test.
#[test]
fn the_capability_report_names_every_bridge_archive() {
    let report = super::capability_report();
    for flag in crate::linker::crate_flag_names() {
        let archive = crate::linker::archive_filename_for_flag(flag)
            .expect("every bridge flag resolves to an archive");
        assert!(
            report.contains(&archive),
            "--print-capabilities never names `{archive}`, so the release \
             probe cannot check that it was packed beside the binary"
        );
    }
}

/// Returns the tab-separated fields after `<kind>\t<name>` for one capability line.
fn capability_fields(report: &str, name: &str) -> Vec<String> {
    report
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>())
        .find(|fields| fields.get(1) == Some(&name))
        .unwrap_or_else(|| panic!("no capability line for {name} in:\n{report}"))
        .into_iter()
        .skip(2)
        .map(str::to_string)
        .collect()
}

/// Every bridge's managed native packages appear as `native:` fields on its line.
///
/// The release probe adds exactly these packages before `--with-<name>`, so a
/// bridge that gains a package in the linker table is prepared by the probe
/// without anyone editing the script.
#[test]
fn the_capability_report_names_every_bridge_native_package() {
    let report = super::capability_report();
    for flag in super::with_flag_names() {
        let Some(library) = crate::linker::bridge_lib_for_flag(flag) else { continue };
        let fields = capability_fields(&report, flag);
        for package in crate::linker::native_packages_for_libraries(&[library.to_string()]) {
            assert!(
                fields.contains(&format!("native:{package}")),
                "--print-capabilities omits native:{package} for {flag}; fields: {fields:?}"
            );
        }
    }
    assert!(capability_fields(&report, "openssl").contains(&"native:openssl-crypto".to_string()));
    assert!(!capability_fields(&report, "tls").iter().any(|field| field.starts_with("native:")));
}

/// Packages from the runtime features a flag forces are reported, after archives.
#[test]
fn the_capability_report_names_forced_feature_native_packages() {
    let report = super::capability_report();
    let mbstring = capability_fields(&report, "mbstring");
    assert_eq!(
        mbstring,
        ["libelephc_mbstring.a", "native:pcre2", "native:oniguruma"],
        "mbstring line: {mbstring:?}"
    );
    assert_eq!(capability_fields(&report, "regex"), ["native:pcre2"]);
    assert!(capability_fields(&report, "mysqli").is_empty());
}

/// Every accepted `--with-<name>` must be advertised in the build/check reference.
///
/// The list was literal once and drifted: `iconv` was accepted by the
/// parser and absent from help, so the reference text described a smaller
/// compiler than the binary printing it.
#[test]
fn help_advertises_every_accepted_capability() {
    let help = super::compile_help_text();
    assert!(
        !help.contains("{CAPABILITIES}"),
        "the capability placeholder reached the user unsubstituted"
    );
    let start = help.find("--with-NAME").expect("--help documents --with-NAME");
    let section = &help[start..];
    let section = &section[..section.find("\n\n").unwrap_or(section.len())];
    for name in super::with_flag_names() {
        assert!(
            section.contains(name),
            "--help never advertises --with-{name}, which the parser accepts"
        );
    }
}

/// Verifies `--print-capabilities` is detected anywhere in the argument list.
#[test]
fn wants_capabilities_detects_the_flag_anywhere() {
    let args = vec![
        "elephc".into(),
        "app.php".into(),
        "--print-capabilities".into(),
    ];
    assert!(super::wants_capabilities(&args));
    assert!(!super::wants_capabilities(&["elephc".into(), "app.php".into()]));
}

/// Verifies help exposes both the current compiler version and its version flags.
#[test]
fn help_includes_version_and_version_flags() {
    assert!(HELP.contains(&format!("Version: {VERSION}")));
    assert!(HELP.contains("-V, --version"));
}

/// Verifies `--mascotte` is detected anywhere in the argument list.
#[test]
fn wants_mascotte_detects_flag_anywhere() {
    let args = vec![
        "elephc".into(),
        "--check".into(),
        "--mascotte".into(),
        "app.php".into(),
    ];
    assert!(wants_mascotte(&args));
}

/// A `--mascotte` forwarded to a launched program is not the compiler's flag.
#[test]
fn wants_mascotte_stops_at_double_dash() {
    let args: Vec<String> = ["elephc", "run", "app.php", "--", "--mascotte"]
        .map(str::to_string)
        .to_vec();
    assert!(!wants_mascotte(&args));
}

/// Verifies a normal argument list without `--mascotte` is not mistaken for one.
#[test]
fn wants_mascotte_false_without_flag() {
    let args = vec!["elephc".into(), "app.php".into()];
    assert!(!wants_mascotte(&args));
}

/// Verifies a parameter-error message is formatted as `error: <message>`
/// followed by the short usage line and the `--help` hint, so every
/// parsing failure (unknown flag, bad value, missing file) reads the same way.
#[test]
fn format_fail_message_has_error_prefix_usage_and_hint() {
    let msg = format_fail_message("Unknown flag: --bogus");
    assert!(msg.starts_with("error: Unknown flag: --bogus"));
    assert!(msg.contains(USAGE));
    assert!(msg.contains("Run 'elephc build --help' for more information."));
}

/// Verifies only an exact first positional `native` selects the package command family.
#[test]
fn exact_first_native_token_selects_native_command() {
    let args = vec!["elephc".into(), "native".into(), "list".into()];
    assert!(matches!(
        parse_args(&args),
        Command::Native(NativeCommand::List { .. })
    ));

    let explicit_source = vec!["elephc".into(), "build".into(), "./native".into()];
    let Command::Build(config) = parse_args(&explicit_source) else {
        panic!("explicit source path must remain a compile command");
    };
    assert_eq!(config.filename, "./native");
}

/// `build` uses the normal compilation pipeline and accepts its options.
#[test]
fn build_command_parses_source_and_options() {
    let args = vec![
        "elephc".into(),
        "build".into(),
        "--quiet".into(),
        "app.php".into(),
    ];
    let Command::Build(config) = parse_args(&args) else {
        panic!("expected explicit build command");
    };
    assert_eq!(config.filename, "app.php");
    assert!(config.quiet);
    assert!(!config.check_only);
    assert_eq!(config.emit, Emit::Executable);
}

/// Explicit relative paths preserve access to source files named `build`.
#[test]
fn explicit_build_path_remains_a_source_file() {
    let args = vec!["elephc".into(), "build".into(), "./build".into()];
    let Command::Build(config) = parse_args(&args) else {
        panic!("expected a source file");
    };
    assert_eq!(config.filename, "./build");
}

/// A bare `elephc` and `elephc help` both render the short command summary.
#[test]
fn bare_invocation_shows_the_command_summary() {
    let bare = vec!["elephc".to_string()];
    let Command::Help(text) = parse_args(&bare) else {
        panic!("expected help for a bare invocation");
    };
    assert!(text.contains("help [COMMAND]"));
    assert!(text.contains("build <source-file>"));
    for group in ["BUILD:", "OBSERVE:", "MANAGE:", "GLOBAL:", "Examples:"] {
        assert!(text.contains(group), "the summary is missing {group}");
    }
    assert!(!text.contains("--emit"), "the summary must not dump build flags");

    let help = vec!["elephc".to_string(), "help".to_string()];
    let Command::Help(text) = parse_args(&help) else {
        panic!("expected help for `elephc help`");
    };
    assert!(text.contains("help [COMMAND]"));
}

/// `elephc help build` and `elephc build --help` share the full build reference.
#[test]
fn build_help_is_command_scoped() {
    let args = vec!["elephc".to_string(), "help".to_string(), "build".to_string()];
    let Command::Help(text) = parse_args(&args) else {
        panic!("expected build help");
    };
    assert!(text.starts_with("Usage: elephc build [OPTIONS] <source-file>"));
    for flag in ["--emit", "--web", "--target", "--with-", "--timings"] {
        assert!(text.contains(flag), "build help is missing {flag}");
    }
    assert!(text.contains("--with-NAME"));
    let start = text.find("--with-NAME").expect("build help documents --with-NAME");
    let section = &text[start..];
    let section = &section[..section.find("\n\n").unwrap_or(section.len())];
    for name in super::with_flag_names() {
        assert!(section.contains(name), "build help is missing --with-{name}");
    }
}

/// Every command owns a help topic, and an unknown one is rejected.
#[test]
fn help_topics_cover_every_command() {
    for topic in [
        "build",
        "run",
        "check",
        "native",
        "extension",
        "repl",
        "test",
        "monitor",
        "apm",
        "trace",
        "capabilities",
        "doctor",
        "init",
        "attest",
    ] {
        assert!(help_for(Some(topic)).is_some(), "missing help topic {topic}");
    }
    assert!(help_for(Some("build")).unwrap().contains("--emit"));
    assert!(help_for(Some("native")).unwrap().contains("native add"));
    assert!(help_for(Some("extension")).unwrap().contains("extension add"));
    assert!(help_for(Some("apm")).unwrap().contains("monitor --apm"));
    assert!(help_for(Some("trace")).unwrap().contains("monitor --stitch"));
    assert!(help_for(Some("capabilities")).unwrap().contains("--print-capabilities"));
    assert!(help_for(Some("init")).unwrap().contains("--force"));
    assert!(help_for(Some("attest")).unwrap().contains("keygen"));
    assert!(help_for(Some("keygen")).is_none());
    assert!(help_for(Some("verify")).is_none());
    assert!(help_for(Some("verify-statement")).is_none());
    for topic in [
        "build", "run", "check", "native", "extension", "repl", "test", "monitor", "apm",
        "trace", "capabilities", "doctor", "init", "attest",
    ] {
        let default = help_for_with(Some(topic), false).expect("default help");
        let all = help_for_with(Some(topic), true).expect("advanced help");
        assert!(all.contains("Advanced:"), "{topic} has no advanced appendix");
        assert_ne!(all, default, "{topic} --all did not add anything");
    }
    assert!(help_for_with(None, true).unwrap().contains("Advanced:"));
    assert!(help_for(Some("nope")).is_none());
}

/// `run` parses build options before `--` and forwards the program arguments verbatim.
#[test]
fn run_splits_program_arguments() {
    let args: Vec<String> = [
        "elephc",
        "run",
        "--heap-size=65536",
        "app.php",
        "--",
        "input.txt",
        "--flag",
    ]
    .map(str::to_string)
    .to_vec();
    let Command::Run(run) = parse_args(&args) else {
        panic!("expected run command");
    };
    assert_eq!(run.config.filename, "app.php");
    assert_eq!(run.config.heap_size, 65_536);
    assert_eq!(
        run.program_args,
        vec!["input.txt".to_string(), "--flag".to_string()]
    );
}

/// `init` takes one optional path and a force flag; `doctor` takes no arguments.
#[test]
fn init_and_doctor_parse() {
    let args = vec!["elephc".to_string(), "init".to_string(), "config/elephc.toml".to_string(), "--force".to_string()];
    let Command::Init(init) = parse_args(&args) else {
        panic!("expected init command");
    };
    assert_eq!(init.path, "config/elephc.toml");
    assert!(init.force);

    let args = vec!["elephc".to_string(), "doctor".to_string()];
    assert!(matches!(parse_args(&args), Command::Doctor));
}

/// `apm` and `trace stitch` are thin front-ends that reuse the monitor parser.
#[test]
fn apm_and_trace_are_monitor_shorthands() {
    let apm_args = vec!["elephc".to_string(), "apm".to_string(), "127.0.0.1:9411".to_string()];
    let Command::Monitor(apm) = parse_args(&apm_args) else {
        panic!("expected the apm command to parse as monitor");
    };
    assert!(apm.apm);
    assert_eq!(apm.target, "127.0.0.1:9411");

    let trace_args = vec![
        "elephc".to_string(),
        "trace".to_string(),
        "stitch".to_string(),
        "a.log".to_string(),
        "b.log".to_string(),
        "--html".to_string(),
        "trace.html".to_string(),
    ];
    let Command::Monitor(trace) = parse_args(&trace_args) else {
        panic!("expected trace stitch to parse as monitor");
    };
    assert_eq!(trace.stitch, ["a.log", "b.log"]);
    assert_eq!(trace.html_out.as_deref(), Some("trace.html"));

    let trace_args = vec![
        "elephc".to_string(),
        "trace".to_string(),
        "stitch".to_string(),
        "--html".to_string(),
        "before.html".to_string(),
        "a.log".to_string(),
        "b.log".to_string(),
    ];
    let Command::Monitor(trace) = parse_args(&trace_args) else {
        panic!("expected options before trace logs to parse as monitor");
    };
    assert_eq!(trace.stitch, ["a.log", "b.log"]);
    assert_eq!(trace.html_out.as_deref(), Some("before.html"));
}

/// `--heap-size` accepts both the historical `=` spelling and the split form.
#[test]
fn heap_size_accepts_split_and_equals_forms() {
    let split = compile_config(&[
        "elephc".to_string(),
        "--heap-size".to_string(),
        "65536".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(split.heap_size, 65_536);
    assert!(split.heap_size_explicit);

    let equals = compile_config(&[
        "elephc".to_string(),
        "--heap-size=131072".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(equals.heap_size, 131_072);
    assert!(equals.heap_size_explicit);
}

/// `--null-repr`, `--regalloc` and `--ir-opt` accept both value spellings.
#[test]
fn codegen_toggles_accept_split_and_equals_forms() {
    let split = compile_config(&[
        "elephc".to_string(),
        "--null-repr".to_string(),
        "sentinel".to_string(),
        "--regalloc".to_string(),
        "stack".to_string(),
        "--ir-opt".to_string(),
        "off".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(split.null_repr, crate::codegen::NullRepr::Sentinel);
    assert!(!split.regalloc_linear);
    assert!(!split.ir_opt);

    let equals = compile_config(&[
        "elephc".to_string(),
        "--null-repr=tagged".to_string(),
        "--regalloc=linear".to_string(),
        "--ir-opt=on".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(equals.null_repr, crate::codegen::NullRepr::Tagged);
    assert!(equals.regalloc_linear);
    assert!(equals.ir_opt);
}

/// Inspection modes and `--no-ir-opt` reach their fields.
#[test]
fn inspection_modes_reach_the_config() {
    let ir = compile_config(&[
        "elephc".to_string(),
        "--emit-ir".to_string(),
        "app.php".to_string(),
    ]);
    assert!(ir.emit_ir && !ir.emit_asm);
    let asm = compile_config(&[
        "elephc".to_string(),
        "--emit-asm".to_string(),
        "app.php".to_string(),
    ]);
    assert!(asm.emit_asm && !asm.emit_ir);
    let no_opt = compile_config(&[
        "elephc".to_string(),
        "--no-ir-opt".to_string(),
        "app.php".to_string(),
    ]);
    assert!(!no_opt.ir_opt);
}

/// `--emit ir|asm` select inspection stages, and `-o` sets the artifact path.
#[test]
fn emit_stages_and_output_override_parse() {
    let ir = compile_config(&[
        "elephc".to_string(),
        "--emit".to_string(),
        "ir".to_string(),
        "app.php".to_string(),
    ]);
    assert!(ir.emit_ir && !ir.emit_asm);
    assert_eq!(ir.emit, Emit::Executable);

    let asm = compile_config(&[
        "elephc".to_string(),
        "--emit=asm".to_string(),
        "app.php".to_string(),
    ]);
    assert!(asm.emit_asm && !asm.emit_ir);

    let split = compile_config(&[
        "elephc".to_string(),
        "-o".to_string(),
        "out/app".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(split.output.as_deref(), Some("out/app"));

    let equals = compile_config(&[
        "elephc".to_string(),
        "--output=out/app".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(equals.output.as_deref(), Some("out/app"));
}

/// `--define` accepts both spellings and keeps every symbol.
#[test]
fn define_accepts_split_and_equals_forms() {
    let config = compile_config(&[
        "elephc".to_string(),
        "--define".to_string(),
        "DEBUG".to_string(),
        "--define=TRACE".to_string(),
        "-D".to_string(),
        "SHORT".to_string(),
        "-DATTACHED".to_string(),
        "app.php".to_string(),
    ]);
    assert!(config.defines.contains("DEBUG"));
    assert!(config.defines.contains("TRACE"));
    assert!(config.defines.contains("SHORT"));
    assert!(config.defines.contains("ATTACHED"));
}

/// Link inputs accumulate across their long and short spellings.
#[test]
fn link_inputs_accumulate() {
    let config = compile_config(&[
        "elephc".to_string(),
        "--link".to_string(),
        "sqlite3".to_string(),
        "-lz".to_string(),
        "--link-path".to_string(),
        "/opt/lib".to_string(),
        "-L/usr/local/lib".to_string(),
        "--framework".to_string(),
        "Cocoa".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(
        config.extra_link_libs,
        vec!["sqlite3".to_string(), "z".to_string()]
    );
    assert_eq!(
        config.extra_link_paths,
        vec!["/opt/lib".to_string(), "/usr/local/lib".to_string()]
    );
    assert_eq!(config.extra_frameworks, vec!["Cocoa".to_string()]);
}

/// Diagnostic and runtime instrumentation flags reach the config.
#[test]
fn instrumentation_and_diagnostic_flags_reach_the_config() {
    let config = compile_config(&[
        "elephc".to_string(),
        "--gc-stats".to_string(),
        "--counters".to_string(),
        "--heap-debug".to_string(),
        "--strict-opcache".to_string(),
        "--timings".to_string(),
        "--source-map".to_string(),
        "--report-generics".to_string(),
        "--debug-info".to_string(),
        "--keep-symbols".to_string(),
        "app.php".to_string(),
    ]);
    assert!(config.gc_stats && config.counters && config.heap_debug);
    assert!(config.strict_opcache && config.emit_timings && config.emit_source_map);
    assert!(config.report_generics && config.emit_debug_info && config.keep_symbols);
}

/// Collector addresses require a host and a nonzero port.
#[test]
fn collector_addresses_are_validated() {
    for good in ["127.0.0.1:9000", "localhost:1", "host:65535"] {
        assert!(check_collector_address(good).is_ok(), "{good}");
    }
    for (bad, needle) in [
        ("nope", "expected HOST:PORT"),
        (":9000", "host is missing"),
        ("host:0", "not a port"),
        ("host:abc", "not a port"),
    ] {
        let error = check_collector_address(bad).unwrap_err();
        assert!(error.contains(needle), "{bad}: {error}");
    }
}

/// APM build flags record the collector and transaction targets.
#[test]
fn apm_build_flags_reach_the_config() {
    let config = compile_config(&[
        "elephc".to_string(),
        "--apm-collector".to_string(),
        "127.0.0.1:9000".to_string(),
        "--apm-transaction".to_string(),
        "run".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(config.apm_collector.as_deref(), Some("127.0.0.1:9000"));
    assert_eq!(config.apm_transactions, vec!["run".to_string()]);
    assert!(config.with_crates.contains("probe"));

    let equals = compile_config(&[
        "elephc".to_string(),
        "--apm-collector=127.0.0.1:9000".to_string(),
        "--apm-transaction=run".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(equals.apm_collector.as_deref(), Some("127.0.0.1:9000"));
    assert_eq!(equals.apm_transactions, vec!["run".to_string()]);
}

/// `--with-monitoring=@file` reads one name per line and skips blanks and comments.
#[test]
fn monitoring_names_can_come_from_a_file() {
    let path = std::env::temp_dir().join(format!(
        "elephc-monitoring-names-{}.txt",
        std::process::id()
    ));
    std::fs::write(&path, "# comment\nfoo\n\nbar*\n").expect("write names");
    let arg = format!("--with-monitoring=@{}", path.display());
    let config = compile_config(&[
        "elephc".to_string(),
        arg,
        "app.php".to_string(),
    ]);
    std::fs::remove_file(&path).ok();
    let crate::codegen::Instrumentation::Only(names) = config.instrument else {
        panic!("expected named instrumentation");
    };
    assert_eq!(names, vec!["foo".to_string(), "bar*".to_string()]);
}

/// `--with-monitoring`, `--with-apm` and `--with-web` map to their mechanisms.
#[test]
fn monitoring_and_apm_flags_select_their_mechanisms() {
    let all = compile_config(&[
        "elephc".to_string(),
        "--with-monitoring".to_string(),
        "app.php".to_string(),
    ]);
    assert!(matches!(all.instrument, crate::codegen::Instrumentation::All));
    assert!(all.with_crates.contains("instrument") && all.with_crates.contains("probe"));

    let named = compile_config(&[
        "elephc".to_string(),
        "--with-monitoring=foo,bar*".to_string(),
        "app.php".to_string(),
    ]);
    let crate::codegen::Instrumentation::Only(names) = named.instrument else {
        panic!("expected named instrumentation");
    };
    assert_eq!(names, vec!["foo".to_string(), "bar*".to_string()]);

    let apm = compile_config(&[
        "elephc".to_string(),
        "--with-apm".to_string(),
        "app.php".to_string(),
    ]);
    assert!(matches!(apm.instrument, crate::codegen::Instrumentation::Off));
    assert!(apm.with_crates.contains("probe") && !apm.with_crates.contains("instrument"));

    let web = compile_config(&[
        "elephc".to_string(),
        "--with-web".to_string(),
        "app.php".to_string(),
    ]);
    assert!(web.web);
}

/// `check` reuses the build parser with analysis-only mode enabled.
#[test]
fn check_command_enables_check_only() {
    let args = vec!["elephc".into(), "check".into(), "--quiet".into(), "app.php".into()];
    let Command::Build(config) = parse_args(&args) else {
        panic!("expected a check build");
    };
    assert_eq!(config.filename, "app.php");
    assert!(config.check_only);
    assert!(config.quiet);
}

/// Global presentation flags are removed before a command parser sees them,
/// so `build`, `test`, `native`, and the rest accept the same `--color`/`--ascii`.
#[test]
fn global_style_flags_are_stripped_before_dispatch() {
    let args: Vec<String> = [
        "elephc",
        "--color",
        "always",
        "build",
        "--ascii",
        "--color=never",
        "app.php",
    ]
    .map(str::to_string)
    .to_vec();
    assert_eq!(
        strip_global_style_flags(&args, true),
        ["elephc", "build", "app.php"].map(str::to_string)
    );
}

/// A presentation-looking value of another option is not stripped as a global flag.
#[test]
fn style_flags_as_option_values_are_preserved() {
    let args: Vec<String> = ["elephc", "test", "--filter", "--color", "app.php"]
        .map(str::to_string)
        .to_vec();
    assert_eq!(strip_global_style_flags(&args, true), args);

    let args: Vec<String> = ["elephc", "check", "--ini", "--ascii", "app.php"]
        .map(str::to_string)
        .to_vec();
    assert_eq!(strip_global_style_flags(&args, true), args);
}

/// A malformed `--color` is dropped, not fatal, while a help reference is rendered.
#[test]
fn malformed_color_does_not_hide_help() {
    let args: Vec<String> = ["elephc", "build", "--help", "--color=bogus"]
        .map(str::to_string)
        .to_vec();
    assert_eq!(
        strip_global_style_flags(&args, false),
        ["elephc", "build", "--help"].map(str::to_string)
    );

    let args: Vec<String> = ["elephc", "build", "--color"]
        .map(str::to_string)
        .to_vec();
    assert_eq!(
        strip_global_style_flags(&args, false),
        ["elephc", "build"].map(str::to_string)
    );
}

/// A launched program receives its own `--color`/`--ascii` untouched after `--`.
#[test]
fn style_flags_after_double_dash_belong_to_the_program() {
    let args: Vec<String> = ["elephc", "build", "app.php", "--", "--color=always", "--ascii"]
        .map(str::to_string)
        .to_vec();
    assert_eq!(
        strip_global_style_flags(&args, true),
        ["elephc", "build", "app.php", "--", "--color=always", "--ascii"].map(str::to_string)
    );
}

/// `--color` and `--ascii` do not disturb the build configuration they accompany.
#[test]
fn style_flags_keep_the_build_configuration_intact() {
    let plain = compile_config(&["elephc".to_string(), "app.php".to_string()]);
    let styled = compile_config(&[
        "elephc".to_string(),
        "--color=always".to_string(),
        "--ascii".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(styled.filename, plain.filename);
    assert_eq!(styled.emit, plain.emit);
    assert_eq!(styled.quiet, plain.quiet);
}

/// `--sign=KEY` implies the build record and `--attestation` selects its path.
#[test]
fn sign_key_and_attestation_imply_the_record() {
    let config = compile_config(&[
        "elephc".to_string(),
        "--sign=build.key".to_string(),
        "--attestation=signed.json".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(
        config.signing_key.as_ref().and_then(|key| key.path()),
        Some(std::path::Path::new("build.key"))
    );
    assert_eq!(config.sign_out.as_deref(), Some("signed.json"));
    assert!(config.sign_requested);
    assert!(config.emit_record);
}

/// A bare `--sign` is accepted at parse time; the key resolves before the build.
#[test]
fn bare_sign_defers_the_key_to_the_environment_or_project() {
    let config = compile_config(&[
        "elephc".to_string(),
        "--sign".to_string(),
        "app.php".to_string(),
    ]);
    assert!(config.sign_requested);
    assert!(config.signing_key.is_none());
    assert!(config.emit_record);
}

/// `--attestation` and `--allow-insecure-key-permissions` require `--sign`.
#[test]
fn signing_only_flags_require_sign() {
    let error = validate_signing_flags(false, Some("signed.json"), false)
        .expect_err("--attestation requires sign");
    assert!(error.contains("--attestation requires --sign"), "{error}");
    let error = validate_signing_flags(false, None, true)
        .expect_err("--allow-insecure-key-permissions requires sign");
    assert!(
        error.contains("--allow-insecure-key-permissions requires --sign"),
        "{error}"
    );
    assert!(validate_signing_flags(true, Some("signed.json"), true).is_ok());
}

/// `--sign` never consumes the following source file, which stays the positional source.
#[test]
fn sign_without_equals_leaves_the_source_positional() {
    let config = compile_config(&[
        "elephc".to_string(),
        "--sign".to_string(),
        "app.php".to_string(),
    ]);
    assert_eq!(config.filename, "app.php");
    assert!(config.sign_requested && config.signing_key.is_none());
}

/// A legacy compile invocation is answered with the full rewritten `build` command.
#[test]
fn legacy_invocation_suggests_the_build_command() {
    let args: Vec<String> = ["elephc", "--check", "my app.php"].map(str::to_string).to_vec();
    assert!(unknown_command_message(&args)
        .contains("did you mean `elephc build --check 'my app.php'`?"));
    let source: Vec<String> = ["elephc", "main.lfc", "--web"].map(str::to_string).to_vec();
    assert!(unknown_command_message(&source).contains("`elephc build main.lfc --web`"));
    let typo: Vec<String> = ["elephc", "buidl", "app.php"].map(str::to_string).to_vec();
    assert!(!unknown_command_message(&typo).contains("did you mean"));
}
