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
pub mod autoload;
/// Local Cargo source inputs shared by bridge discovery and integration-test builders.
#[doc(hidden)]
pub mod bridge_sources;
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
pub mod conditional;
/// Shared trailing-timezone parsing for date builtins and the optimizer.
mod date_time_zone;
/// `ext/curl` easy-handle standard-library prelude injection (`CurlHandle` + `curl_*`).
#[doc(hidden)]
pub mod curl_prelude;
/// Termwind-facing DOM HTML subset (`DOMDocument::loadHTML` and node walk).
#[doc(hidden)]
pub mod dom_html_prelude;
/// Applies `zend.assertions` to the direct `assert()` calls of a program.
pub mod assertions;
/// Error and warning reporting.
#[doc(hidden)]
pub mod errors;
mod eval_aot;
/// `#[Export]` attribute scan for cdylib emission.
#[doc(hidden)]
pub mod exports;
/// PHP variadic-argument introspection (`func_num_args`/`func_get_args`/`func_get_arg`) desugaring.
/// PHPStan/Psalm generic annotations read out of doc comments.
#[doc(hidden)]
pub mod docblock;
#[doc(hidden)]
pub mod func_args;
/// Monomorphization support for generic function declarations.
#[doc(hidden)]
pub mod generics;
/// Lowers `goto` and its labels into structured control flow right after parsing.
#[doc(hidden)]
pub mod goto_lowering;
/// The program-wide set of names some body declares `global`, shared by the checker and lowering.
pub(crate) mod global_decls;
/// Bridge bundles: per-target bridge archives published with a release, fetched and cached.
pub(crate) mod bundles;
mod doctor;
mod init;
mod progress;
/// Semantic terminal palette, color capability detection, and glyph fallbacks.
pub(crate) mod terminal_style;
/// PHP `ext/filter` standard-library prelude injection.
#[doc(hidden)]
pub mod filter_prelude;
/// Fast non-cryptographic hash-map aliases for the compiler's internal keying.
pub mod fast_hash;
/// Immutable BCMath Number standard-library prelude injection.
#[doc(hidden)]
pub mod bcmath_prelude;
/// PHP ext/gmp standard-library prelude injection.
#[doc(hidden)]
pub mod gmp_prelude;
#[doc(hidden)]
pub mod sodium_prelude;
#[doc(hidden)]
pub mod password_prelude;
#[doc(hidden)]
pub mod parse_str_prelude;
#[doc(hidden)]
pub mod proc_prelude;
#[doc(hidden)]
pub mod random_prelude;
#[doc(hidden)]
pub mod uri_prelude;
/// Incremental hashing standard-library prelude injection.
#[doc(hidden)]
pub mod hash_prelude;
/// Core attribute and sensitive-value class declarations.
#[doc(hidden)]
pub mod core_prelude;
/// Image (GD/Exif/Imagick/Gmagick/Cairo) standard-library prelude injection.
#[doc(hidden)]
pub mod image_prelude;
/// Intrinsic call handling.
#[doc(hidden)]
pub mod intrinsics;
/// Intermediate representation used by the EIR backend track.
#[doc(hidden)]
pub mod ir;
/// AST-to-EIR lowering pass used by `--emit-ir` diagnostics.
#[doc(hidden)]
pub mod ir_lower;
/// IR-level analyses and transforms (liveness, intervals, register allocation).
#[doc(hidden)]
pub mod ir_passes;
/// Ordered typed final-link inputs shared with integration-test providers.
#[doc(hidden)]
pub mod link_plan;
/// Lexer for tokenizing PHP source.
/// Shared mbstring and Core INI startup argument resolution.
#[doc(hidden)]
pub mod mbstring_startup;
/// Conditionally-injected `DateTimeZone::listIdentifiers` filtering prelude.
#[doc(hidden)]
pub mod list_id_prelude;
/// PHP `setlocale` standard-library prelude injection.
#[doc(hidden)]
pub mod locale_prelude;
/// Magic constant substitution.
#[doc(hidden)]
pub mod magic_constants;
/// Curated project-native dependency management and artifact resolution.
#[doc(hidden)]
pub mod native_deps;
/// Namespace and use resolution.
#[doc(hidden)]
pub mod name_resolver;
/// Name resolution and mangling.
/// Compile-time implementation of PHP's numeric-string grammar.
pub(crate) mod numeric_string;
/// Compile-time OPcache introspection data (directive matrix).
#[doc(hidden)]
pub mod opcache;
/// `opcache_get_configuration()` standard-library prelude injection.
#[doc(hidden)]
pub mod opcache_prelude;
#[doc(hidden)]
pub mod shared_ini_prelude;
/// PHP `(object)` cast standard-library prelude injection.
#[doc(hidden)]
pub mod object_cast_prelude;
/// Transaction boundaries outside HTTP for transaction monitoring.
#[doc(hidden)]
pub mod apm_prelude;
/// Optimizer passes.
#[doc(hidden)]
pub mod optimize;
/// Parser for PHP syntax.
/// Selected PHP compatibility version for version-sensitive compiler surfaces.
#[doc(hidden)]
pub mod php_version;
/// PDO (SQLite) standard-library prelude injection.
#[doc(hidden)]
pub mod pdo_prelude;
/// mysqli (MySQL / MariaDB over the elephc_pdo bridge) prelude injection.
#[doc(hidden)]
pub mod mysqli_prelude;

/// Hosting support for real PHP extensions (surface derivation from stubs).
#[doc(hidden)]
pub mod php_ext;
/// Producer-side SDK validation and registration for real PHP hosts.
#[doc(hidden)]
pub mod phpext;
/// PHP language-profile selection and profile-dependence analysis.
#[doc(hidden)]
pub mod php_profile;
/// Reachability pruning of injected prelude declarations.
pub(crate) mod prelude_prune;
/// Resolution of includes.
#[doc(hidden)]
pub mod resolver;
/// Physical source-file classification and per-file language profiles.
#[doc(hidden)]
pub mod source;
/// Source span tracking.
/// `--strict-php` mode state and PHP-compatibility audit pass.
#[doc(hidden)]
pub mod strict_php;
#[doc(hidden)]
pub use elephc_chopper::syntax::string_bytes;
/// Canonical HTTP-request superglobal set and shared type helper.
#[doc(hidden)]
pub mod superglobals;
/// Rust builder for the synthetic PHP class surfaces the compiler injects itself.
#[doc(hidden)]
pub mod synthetic_class;
/// Termination and exit handling.
#[doc(hidden)]
pub mod termination;
#[doc(hidden)]
pub mod testing_prelude;
/// Type system and checking.
#[doc(hidden)]
pub mod types;
/// Conditionally-injected timezone-introspection prelude (extern + marshalling).
#[doc(hidden)]
pub mod tz_prelude;
#[doc(hidden)]
pub mod xml_prelude;
/// Managed ICU-backed `ext/intl` synthetic AST surface.
#[doc(hidden)]
pub mod intl;
mod simplexml_prelude;
#[doc(hidden)]
pub mod tidy_prelude;
#[doc(hidden)]
pub mod sysv_prelude;
#[doc(hidden)]
pub mod fileinfo_prelude;
#[doc(hidden)]
pub mod ftp_prelude;
#[doc(hidden)]
pub mod readline_prelude;
#[doc(hidden)]
pub mod zip_prelude;
#[doc(hidden)]
pub mod pgsql_prelude;
mod phpcredits_text;
mod phpinfo_table;
#[doc(hidden)]
pub mod pack_prelude;
#[doc(hidden)]
pub mod ffi_prelude;
#[doc(hidden)]
pub mod tokenizer_prelude;
/// TOKEN_PARSE validation through the compiler AST parser.
#[doc(hidden)]
pub use elephc_chopper::syntax::tokenizer_validation;
/// Conditionally-injected `var_export` prelude (elephc-PHP rendering function).
#[doc(hidden)]
pub mod var_export_prelude;
/// Conditionally-injected `preg_grep()` prelude.
#[doc(hidden)]
pub mod pcre_prelude;
/// Conditionally-injected `preg_replace_callback_array()` prelude.
#[doc(hidden)]
pub mod preg_quote_filter_prelude;
pub mod preg_replace_callback_array_prelude;
/// Conditionally-injected PHP version-surface prelude (`zend_version`, `php_sapi_name`,
/// `ini_restore`).
#[doc(hidden)]
pub mod version_prelude;
/// Conditionally-injected `--web` request prelude (extern declarations for bridge getters).
#[doc(hidden)]
pub mod web_prelude;

// The `elephc` command line. The binary only calls `entry::run`; these modules are
// crate-private so the library's public surface stays the compiler API.

/// Top-level command dispatch the `elephc` binary runs.
#[doc(hidden)]
pub mod entry;
/// The elephc mark, inlined as a `data:` URI for self-contained generated pages.
pub(crate) mod brand;
/// Aggregated PHP-level call-graph rendering for `elephc monitor`.
pub(crate) mod call_graph;
/// Top-level command parsing, compiler options, and target selection.
pub(crate) mod cli;
/// DWARF debug information for generated user assembly (`--debug-info`).
pub(crate) mod debug_info;
/// Ordered typed final-link plans from compiler, runtime, user, and managed inputs.
pub(crate) mod link_planning;
/// Assembler/linker facade used by the compiler pipeline.
pub(crate) mod linker;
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
pub(crate) mod monitor;
/// Profiled request slices exported as OpenTelemetry spans over OTLP/HTTP.
pub(crate) mod otlp;
/// The full PHP source to native binary compilation flow.
pub(crate) mod pipeline;
/// Gzip-compressed pprof `Profile` protobuf encoder.
pub(crate) mod pprof_encode;
/// Compile-time build-key material for `--probe`.
pub(crate) mod probe_key;
/// The `[ini]` table of the project's `elephc.toml`.
pub(crate) mod project_ini;
/// The `[monitoring]` and `[apm]` tables of the project's `elephc.toml`.
pub(crate) mod project_monitoring;
/// `elephc repl`: an eval-backed PHP session from a cached native host.
pub(crate) mod repl;
/// The cached runtime object linked beside generated user code.
pub(crate) mod runtime_cache;
/// The v2 JSON source map for generated assembly.
pub(crate) mod source_map;
/// The `elephc test` subcommand.
pub(crate) mod test_command;
/// Compile-phase durations for CLI timing output.
pub(crate) mod timings;
