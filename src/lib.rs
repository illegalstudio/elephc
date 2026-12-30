//! Purpose:
//! The crate root: the stable library API ([`Compiler`], [`CompileOptions`], [`Source`] and
//! their result types), plus the compiler modules integration tests use.
//!
//! Called from:
//! - Rust programs that compile PHP through `elephc::Compiler`.
//! - The `elephc` binary (`entry::run`) and the Rust integration tests.
//!
//! Key details:
//! - Only the re-exports of `api` are covered by semantic versioning. The other public modules
//!   are compiler internals, public for the integration tests and the binary, and may change in
//!   any release; each is `#[doc(hidden)]` so the published documentation shows the API alone.

#[doc(hidden)]
pub use elephc_chopper::syntax::{compiler_stack, lexer, names, parser, span};

/// The stable library API; its items are re-exported at the crate root.
pub mod api;
pub use api::{
    ArtifactKind, BridgeBundle, Bridges, CompileFailure, CompileOptions, CompileOutput, Compiler,
    Diagnostic, FailureKind, Instrument, Mode, Preflight, Recovery, Severity, Source, Target,
    ToolCheck, WebIsolation,
};

#[doc(hidden)]
pub use elephc_resolver::autoload;
/// Local Cargo source inputs shared by bridge discovery and integration-test builders.
#[doc(hidden)]
pub use elephc_core::bridge_sources;
/// Builtin catalog and signature metadata snapshots.
#[doc(hidden)]
pub mod builtin_metadata;
/// Single-source builtin registry: catalog, signatures, type-check, and lowering dispatch.
#[doc(hidden)]
pub mod builtins;
/// Canonical EIR-consuming assembly backend and public codegen helpers.
#[doc(hidden)]
pub mod codegen;
/// Shared target/runtime support used by the EIR backend.
#[doc(hidden)]
pub mod codegen_support;
/// The stack depth a compiler run needs, and the wrapper that supplies it.
/// Conditional compilation directives.
#[doc(hidden)]
pub use elephc_core::conditional;
/// Shared trailing-timezone parsing for date builtins and the optimizer.
pub use elephc_core::date_time_zone;
/// `ext/curl` easy-handle standard-library prelude injection (`CurlHandle` + `curl_*`).
#[doc(hidden)]
pub use elephc_preludes::curl_prelude;
/// Termwind-facing DOM HTML subset (`DOMDocument::loadHTML` and node walk).
#[doc(hidden)]
pub use elephc_preludes::dom_html_prelude;
/// Applies `zend.assertions` to the direct `assert()` calls of a program.
pub use elephc_resolver::assertions;
/// Error and warning reporting.
#[doc(hidden)]
pub use elephc_core::errors;
pub use elephc_resolver::eval_aot;
/// `#[Export]` attribute scan for cdylib emission.
#[doc(hidden)]
pub use elephc_codegen_support::exports;
/// PHP variadic-argument introspection (`func_num_args`/`func_get_args`/`func_get_arg`) desugaring.
/// PHPStan/Psalm generic annotations read out of doc comments.
#[doc(hidden)]
pub use elephc_core::docblock;
#[doc(hidden)]
pub use elephc_core::func_args;
/// Monomorphization support for generic function declarations.
#[doc(hidden)]
pub use elephc_resolver::generics;
/// Lowers `goto` and its labels into structured control flow right after parsing.
#[doc(hidden)]
pub use elephc_core::goto_lowering;
/// The program-wide set of names some body declares `global`, shared by the checker and lowering.
/// Bridge bundles: per-target bridge archives published with a release, fetched and cached.
pub use elephc_codegen_support::bundles;
pub(crate) use elephc_codegen_support::doctor;
pub(crate) use elephc_codegen_support::init;
pub use elephc_core::progress;
/// Semantic terminal palette, color capability detection, and glyph fallbacks.
pub(crate) use elephc_core::terminal_style;
/// PHP `ext/filter` standard-library prelude injection.
#[doc(hidden)]
pub use elephc_preludes::filter_prelude;
/// Fast non-cryptographic hash-map aliases for the compiler's internal keying.
pub use elephc_core::fast_hash;
/// Immutable BCMath Number standard-library prelude injection.
#[doc(hidden)]
pub use elephc_preludes::bcmath_prelude;
/// PHP ext/gmp standard-library prelude injection.
#[doc(hidden)]
pub use elephc_preludes::gmp_prelude;
#[doc(hidden)]
pub use elephc_preludes::sodium_prelude;
#[doc(hidden)]
pub use elephc_preludes::password_prelude;
#[doc(hidden)]
pub use elephc_preludes::parse_str_prelude;
#[doc(hidden)]
pub use elephc_preludes::proc_prelude;
#[doc(hidden)]
pub use elephc_preludes::random_prelude;
#[doc(hidden)]
pub use elephc_preludes::uri_prelude;
pub use elephc_resolver::uri_prelude_reflection;
/// Incremental hashing standard-library prelude injection.
#[doc(hidden)]
pub use elephc_preludes::hash_prelude;
/// Core attribute and sensitive-value class declarations.
#[doc(hidden)]
pub use elephc_preludes::core_prelude;
/// Image (GD/Exif/Imagick/Gmagick/Cairo) standard-library prelude injection.
#[doc(hidden)]
pub use elephc_preludes::image_prelude;
/// Intrinsic call handling.
pub use elephc_core::intrinsics;
/// Intermediate representation used by the EIR backend track.
#[doc(hidden)]
pub use elephc_ir as ir;
#[cfg(test)]
#[cfg(test)]
mod preludes_oracle_tests;
#[cfg(test)]
#[cfg(test)]
mod ir_oracle_tests;
#[cfg(test)]
mod ir_lower_oracle_tests;
#[cfg(test)]
mod codegen_eval_oracle_tests;
/// AST-to-EIR lowering pass used by `--emit-ir` diagnostics.
#[doc(hidden)]
pub mod ir_lower;
/// IR-level analyses and transforms (liveness, intervals, register allocation).
#[doc(hidden)]
pub use elephc_ir_passes::ir_passes;
#[cfg(test)]
#[cfg(test)]
mod return_alias_oracle_tests;
#[cfg(test)]
#[cfg(test)]
mod signatures_oracle_tests;
#[cfg(test)]
#[cfg(test)]
mod php_ext_headers_oracle_tests;
#[cfg(test)]
#[cfg(test)]
mod builtin_classes_oracle_tests;
#[cfg(test)]
mod builtins_parity_oracle_tests;
mod optimize_oracle_reachability_tests;
mod optimize_oracle_simplexml_tests;
mod optimize_oracle_target_guards;
mod optimize_oracle_visibility_catches;
mod optimize_oracle_scalar_guard_catches;
mod optimize_oracle_default_prefix_catches;
mod optimize_oracle_invalidation;
#[cfg(test)]
#[cfg(test)]
mod ir_passes_oracle_tests;
/// Ordered typed final-link inputs shared with integration-test providers.
#[doc(hidden)]
pub use elephc_codegen_support::link_plan;
/// Lexer for tokenizing PHP source.
/// Shared mbstring and Core INI startup argument resolution.
#[doc(hidden)]
pub use elephc_core::mbstring_startup;
/// Conditionally-injected `DateTimeZone::listIdentifiers` filtering prelude.
#[doc(hidden)]
pub use elephc_preludes::list_id_prelude;
/// PHP `setlocale` standard-library prelude injection.
#[doc(hidden)]
pub use elephc_preludes::locale_prelude;
/// Magic constant substitution.
#[doc(hidden)]
pub use elephc_core::magic_constants;
/// Curated project-native dependency management and artifact resolution.
#[doc(hidden)]
pub use elephc_core::native_deps;
/// Namespace and use resolution.
#[doc(hidden)]
pub use elephc_resolver::name_resolver;
#[cfg(test)]
#[cfg(test)]
mod name_resolver_oracle_tests;
#[cfg(test)]
mod opcache_prelude_tests;
#[cfg(test)]
#[cfg(test)]
mod assertions_oracle_tests;
#[cfg(test)]
#[cfg(test)]
mod generics_oracle_tests;
#[cfg(test)]
mod autoload_prelude_probe_tests;
#[cfg(test)]
#[cfg(test)]
mod resolver_oracle_tests;
/// Name resolution and mangling.
/// Compile-time implementation of PHP's numeric-string grammar.
/// Compile-time OPcache introspection data (directive matrix).
#[doc(hidden)]
pub use elephc_core::opcache;
/// `opcache_get_configuration()` standard-library prelude injection.
#[doc(hidden)]
pub use elephc_resolver::opcache_prelude;
#[doc(hidden)]
pub use elephc_preludes::shared_ini_prelude;
/// PHP `(object)` cast standard-library prelude injection.
#[doc(hidden)]
pub use elephc_preludes::object_cast_prelude;
/// Transaction boundaries outside HTTP for transaction monitoring.
#[doc(hidden)]
pub use elephc_preludes::apm_prelude;
/// Optimizer passes.
#[doc(hidden)]
pub mod optimize;
/// Parser for PHP syntax.
/// Selected PHP compatibility version for version-sensitive compiler surfaces.
#[doc(hidden)]
pub use elephc_core::php_version;
/// PDO (SQLite) standard-library prelude injection.
#[doc(hidden)]
pub use elephc_preludes::prelude_build;
pub use elephc_preludes::prelude_detect;
pub use elephc_preludes::pdo_prelude;
/// mysqli (MySQL / MariaDB over the elephc_pdo bridge) prelude injection.
#[doc(hidden)]
pub use elephc_preludes::mysqli_prelude;

/// Hosting support for real PHP extensions (surface derivation from stubs).
#[doc(hidden)]
pub use elephc_codegen_support::php_ext;
/// Producer-side SDK validation and registration for real PHP hosts.
#[doc(hidden)]
pub mod phpext;
/// PHP language-profile selection and profile-dependence analysis.
#[doc(hidden)]
pub use elephc_preludes::php_profile;
/// Reachability pruning of injected prelude declarations.
pub use elephc_preludes::prelude_prune;
pub use elephc_preludes::resolve_memo;
/// Resolution of includes.
#[doc(hidden)]
pub use elephc_resolver::resolver;
/// Physical source-file classification and per-file language profiles.
#[doc(hidden)]
pub use elephc_preludes::source;
/// Source span tracking.
/// `--strict-php` mode state and PHP-compatibility audit pass.
#[doc(hidden)]
pub use elephc_core::strict_php;
#[doc(hidden)]
pub use elephc_chopper::syntax::string_bytes;
/// Canonical HTTP-request superglobal set and shared type helper.
#[doc(hidden)]
pub use elephc_preludes::superglobals;
/// Rust builder for the synthetic PHP class surfaces the compiler injects itself.
#[doc(hidden)]
pub use elephc_preludes::synthetic_class;
/// Termination and exit handling.
#[doc(hidden)]
pub use elephc_core::termination;
#[doc(hidden)]
pub use elephc_preludes::testing_prelude;
/// Type system and checking.
#[doc(hidden)]
pub mod types;
/// Conditionally-injected timezone-introspection prelude (extern + marshalling).
#[doc(hidden)]
pub use elephc_preludes::tz_prelude;
#[doc(hidden)]
pub use elephc_preludes::xml_prelude;
/// Managed ICU-backed `ext/intl` synthetic AST surface.
#[doc(hidden)]
pub use elephc_preludes::intl;
pub use elephc_preludes::simplexml_prelude;
#[doc(hidden)]
pub use elephc_preludes::tidy_prelude;
#[doc(hidden)]
pub use elephc_preludes::sysv_prelude;
#[doc(hidden)]
pub use elephc_preludes::fileinfo_prelude;
#[doc(hidden)]
pub use elephc_preludes::ftp_prelude;
#[doc(hidden)]
pub use elephc_preludes::readline_prelude;
#[doc(hidden)]
pub use elephc_preludes::zip_prelude;
#[doc(hidden)]
pub use elephc_preludes::pgsql_prelude;
pub(crate) use elephc_preludes::pgsql_legacy_names;
#[doc(hidden)]
pub mod prelude_hooks;
#[doc(hidden)]
pub use elephc_preludes::pack_prelude;
#[doc(hidden)]
pub use elephc_preludes::ffi_prelude;
#[doc(hidden)]
pub use elephc_preludes::tokenizer_prelude;
/// TOKEN_PARSE validation through the compiler AST parser.
#[doc(hidden)]
pub use elephc_chopper::syntax::tokenizer_validation;
/// Conditionally-injected `var_export` prelude (elephc-PHP rendering function).
#[doc(hidden)]
pub use elephc_preludes::var_export_prelude;
/// Conditionally-injected `preg_grep()` prelude.
#[doc(hidden)]
pub use elephc_preludes::pcre_prelude;
/// Conditionally-injected PHP version-surface prelude (`zend_version`, `php_sapi_name`,
/// `ini_restore`).
#[doc(hidden)]
pub use elephc_preludes::version_prelude;
/// Conditionally-injected `--web` request prelude (extern declarations for bridge getters).
#[doc(hidden)]
pub use elephc_preludes::web_prelude;

// The `elephc` command line. The binary only calls `entry::run`; these modules are
// crate-private so the library's public surface stays the compiler API.

/// Top-level command dispatch the `elephc` binary runs.
#[doc(hidden)]
pub mod entry;
/// The elephc mark, inlined as a `data:` URI for self-contained generated pages.
/// Aggregated PHP-level call-graph rendering for `elephc monitor`.
/// Top-level command parsing, compiler options, and target selection.
pub(crate) mod cli;
/// DWARF debug information for generated user assembly (`--debug-info`).
pub(crate) use elephc_core::debug_info;
/// Ordered typed final-link plans from compiler, runtime, user, and managed inputs.
pub use elephc_codegen_support::link_planning;
/// Assembler/linker facade used by the compiler pipeline.
pub use elephc_codegen_support::linker;
/// The in-tree assembler's driver, for the test harness only (not a stable API).
#[doc(hidden)]
pub mod asm_driver {
    pub use crate::linker::in_tree::{
        applies_to, assemble_text, counters, AsmCounters, AsmMode, AsmOutcome,
    };
}
/// The flat libSystem stub shared by the CLI link and the test harness link (not a stable API).
#[doc(hidden)]
pub mod libsystem {
    pub use crate::linker::libsystem_stub::{
        counters, link_with_stub, plan_allows_stub, StubMode,
    };
}
/// `elephc monitor`: sample a compiled program and render a PHP-level profile.
pub(crate) use elephc_monitor::monitor;
/// Profiled request slices exported as OpenTelemetry spans over OTLP/HTTP.
/// The full PHP source to native binary compilation flow.
pub(crate) mod pipeline;
/// Gzip-compressed pprof `Profile` protobuf encoder.
/// Compile-time build-key material for `--probe`.
pub(crate) use elephc_core::probe_key;
/// The `[ini]` table of the project's `elephc.toml`.
pub(crate) use elephc_core::project_ini;
/// The `[monitoring]` and `[apm]` tables of the project's `elephc.toml`.
pub(crate) mod project_monitoring;
/// `elephc repl`: an eval-backed PHP session from a cached native host.
pub(crate) mod repl;
/// The cached runtime object linked beside generated user code.
pub use elephc_codegen_support::runtime_cache;
#[cfg(test)]
mod runtime_cache_tests;
#[cfg(test)]
#[cfg(test)]
mod codegen_support_oracle_tests;
/// The v2 JSON source map for generated assembly.
pub(crate) use elephc_core::source_map;
/// The `elephc test` subcommand.
pub(crate) mod test_command;
/// Compile-phase durations for CLI timing output.
pub(crate) use elephc_core::timings;

/// Installs the hook slots for the root crate's own unit tests: several oracle
/// suites drive extracted crates that read them in-process.
#[cfg(test)]
#[ctor::ctor]
fn install_root_hooks_for_unit_tests() {
    prelude_hooks::install_prelude_hooks();
    // Install the runtime-fn arity hook that `elephc-ir` consults during
    // validation, without building the full builtin registry.
    builtins::registry::install_runtime_fn_arity_hook();
}
