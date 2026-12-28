//! Purpose:
//! The settings of a library compilation (target, artifact kind, output location, PHP profile,
//! capabilities, INI and link options) and their translation into the configuration the
//! command line builds.
//!
//! Called from:
//! - `crate::api::Compiler`, through `CompileOptions::to_cli_config`.
//!
//! Key details:
//! - `to_cli_config` spells out every `CliConfig` field with no `..` filler, so a new command
//!   line setting fails to compile here until the library decides how to expose it.
//! - Option combinations go through `cli::check_build_combination`, the same checks and
//!   messages `elephc build` applies.
//! - The test-harness environment overrides of the command line (`ELEPHC_NULL_REPR`,
//!   `ELEPHC_REGALLOC`, `ELEPHC_IR_OPT`) are not read: a library build depends only on its
//!   options.
//! - The project manifest is read only on request (`project_manifest(true)`): a library
//!   compilation depends on nothing next to the source unless the caller asks for it.
//! - `tests::every_build_flag_has_an_option` pins which command-line flags have an option and
//!   why the others have none.

use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use super::compile::Mode;
use super::diagnostic::{CompileFailure, Diagnostic, FailureKind, Severity};
use crate::cli::{self, BuildCombination, CliConfig};
use crate::codegen::{Emit, Instrumentation, NullRepr};
use crate::semantics::{SemanticProfile, StrictFeature};

/// The heap the command line reserves when no size is given: PHP's default `memory_limit`.
const DEFAULT_HEAP_SIZE: usize = 134_217_728;

/// The platform and architecture a compilation generates code for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target(crate::codegen::platform::Target);

impl Target {
    /// The machine the compiler runs on.
    pub fn host() -> Self {
        Self(crate::codegen::platform::Target::detect_host())
    }

    /// Parses a target name as `--target` accepts it: `macos-aarch64`, `ios-arm64`,
    /// `ios-sim-arm64`, `linux-aarch64`, `linux-x86_64`, or a Rust-style triple such as
    /// `x86_64-unknown-linux-gnu`.
    pub fn parse(name: &str) -> Result<Self, CompileFailure> {
        crate::codegen::platform::Target::parse(name)
            .map(Self)
            .map_err(configuration_failure)
    }

    /// The canonical name, such as `linux-x86_64`.
    pub fn name(&self) -> &'static str {
        self.0.as_str()
    }

    /// The compiler's own target value.
    pub(crate) fn internal(self) -> crate::codegen::platform::Target {
        self.0
    }
}

impl FromStr for Target {
    type Err = CompileFailure;

    /// Parses a target name; see [`Target::parse`].
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::parse(name)
    }
}

impl fmt::Display for Target {
    /// Writes the canonical target name.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// The kind of file a build produces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ArtifactKind {
    /// A standalone program (`--emit exe`).
    #[default]
    Executable,
    /// A static library with a C header for its `#[Export]` functions (`--emit staticlib`).
    StaticLibrary,
    /// A shared library (`.so`, `.dylib`) with a C header (`--emit cdylib`).
    SharedLibrary,
    /// A PHP extension module PHP itself loads (`--emit phpext`).
    PhpExtension,
}

/// Where a build finds the bridge libraries (the Rust archives behind PDO, cURL, XML, hashing
/// and the other optional capabilities) a program needs.
///
/// ```no_run
/// use elephc::{Bridges, CompileOptions};
///
/// // Archives built or unpacked somewhere else, for the compilation's target.
/// let options = CompileOptions::new().bridges(Bridges::directory("/opt/elephc/lib"));
/// // The release bundle from the cache only, for a machine without network access.
/// let offline = CompileOptions::new().bridges(Bridges::Offline);
/// # let _ = (options, offline);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Bridges {
    /// Let the compiler find them: when this compiler was built from its source tree (a
    /// checkout or a git dependency) and the target is the host, the tree's Cargo build
    /// output, built on demand; otherwise [`Bridges::Release`].
    #[default]
    Auto,
    /// The bridge bundle published with this compiler's release for the compilation's target:
    /// from the bundle cache, downloaded and verified the first time a program needs it. Only
    /// a compiler built from the released sources has one.
    Release,
    /// Like [`Bridges::Release`], from the bundle cache only; a bundle that is not cached is a
    /// [`FailureKind::MissingBridge`] failure whose recovery is `elephc bridges fetch`.
    Offline,
    /// Only these directories, in order; each holds archives built for the compilation's
    /// target.
    Directories(Vec<PathBuf>),
    /// No bridge library: a program that needs one fails with [`FailureKind::MissingBridge`].
    Disabled,
}

impl Bridges {
    /// Only `dir`, which holds archives built for the compilation's target.
    pub fn directory(dir: impl Into<PathBuf>) -> Self {
        Self::Directories(vec![dir.into()])
    }

    /// The compiler's locator for this choice, `target` and bundle settings.
    fn locator(
        &self,
        target: crate::codegen::platform::Target,
        settings: crate::bundles::BundleSettings,
    ) -> crate::linker::BridgeLocator {
        use crate::linker::BridgeLocator;
        match self {
            Self::Auto if target == crate::codegen::platform::Target::detect_host()
                && crate::linker::source_tree_has_bridges() =>
            {
                BridgeLocator::SourceTree
            }
            Self::Auto | Self::Release => BridgeLocator::Bundle { target, settings },
            Self::Offline => BridgeLocator::Bundle {
                target,
                settings: crate::bundles::BundleSettings { offline: true, ..settings },
            },
            Self::Disabled => BridgeLocator::Unavailable,
            Self::Directories(directories) => BridgeLocator::Directories(directories.clone()),
        }
    }
}

/// How a web server build (`web(true)`) isolates requests (`--web-isolation`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WebIsolation {
    /// Run PHP inside each prefork worker.
    #[default]
    Worker,
    /// Dispatch requests to a supervised pool of handler processes.
    Pool,
    /// Fork one disposable handler process for every request.
    Request,
}

impl WebIsolation {
    /// The compiler's own isolation value.
    fn internal(self) -> crate::codegen::WebIsolation {
        match self {
            Self::Worker => crate::codegen::WebIsolation::Worker,
            Self::Pool => crate::codegen::WebIsolation::Pool,
            Self::Request => crate::codegen::WebIsolation::Request,
        }
    }
}

/// Which functions a monitored build embeds exact instrumentation for (`--instrument`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Instrument {
    /// No instrumentation (the default).
    Off,
    /// The `{main}` root and every PHP function.
    All,
    /// Only the named functions; a trailing `*` matches by prefix and `{main}` names the
    /// top-level root.
    Only(Vec<String>),
}

impl ArtifactKind {
    /// The compiler's own artifact value.
    fn emit(self) -> Emit {
        match self {
            Self::Executable => Emit::Executable,
            Self::StaticLibrary => Emit::Staticlib,
            Self::SharedLibrary => Emit::Cdylib,
            Self::PhpExtension => Emit::Phpext,
        }
    }
}

/// The settings of a compilation. Every setting has the default `elephc build` uses when the
/// matching flag is absent.
///
/// ```no_run
/// use elephc::{ArtifactKind, Bridges, CompileOptions, Compiler, Source, Target};
///
/// let options = CompileOptions::new()
///     .target(Target::parse("linux-aarch64")?)
///     .artifact(ArtifactKind::StaticLibrary)
///     .php_version("8.4")
///     .output_dir("target/php")
///     .bridges(Bridges::Release);
/// Compiler::with_options(options).build(&Source::file("src/greet.php"))?;
/// # Ok::<(), elephc::CompileFailure>(())
/// ```
#[derive(Clone, Debug)]
pub struct CompileOptions {
    target: Option<Target>,
    artifact: ArtifactKind,
    output_dir: Option<PathBuf>,
    output_file: Option<PathBuf>,
    php_version: Option<String>,
    capabilities: Vec<String>,
    defines: Vec<String>,
    ini: Vec<(String, String)>,
    heap_size: Option<usize>,
    php_only: bool,
    semantic_profile: SemanticProfile,
    link_libraries: Vec<String>,
    link_paths: Vec<String>,
    frameworks: Vec<String>,
    export_constants: Vec<String>,
    optimize_ir: bool,
    debug_info: bool,
    keep_symbols: bool,
    source_map: bool,
    timings: bool,
    gc_stats: bool,
    heap_debug: bool,
    project_manifest: bool,
    web: bool,
    web_isolation: Option<WebIsolation>,
    web_application: Option<bool>,
    instrument: Instrument,
    counters: bool,
    apm: bool,
    apm_collector: Option<String>,
    apm_transactions: Vec<String>,
    report_generics: bool,
    bridges: Bridges,
    cache_dir: Option<PathBuf>,
    native_cache_dir: Option<PathBuf>,
    bridge_cache_dir: Option<PathBuf>,
    bridge_bundle_url: Option<String>,
    php_config: Option<PathBuf>,
}

impl Default for CompileOptions {
    /// The settings of a plain `elephc build` for the host.
    fn default() -> Self {
        Self {
            target: None,
            artifact: ArtifactKind::Executable,
            output_dir: None,
            output_file: None,
            php_version: None,
            capabilities: Vec::new(),
            defines: Vec::new(),
            ini: Vec::new(),
            heap_size: None,
            php_only: false,
            semantic_profile: SemanticProfile::PERMISSIVE,
            link_libraries: Vec::new(),
            link_paths: Vec::new(),
            frameworks: Vec::new(),
            export_constants: Vec::new(),
            optimize_ir: true,
            debug_info: false,
            keep_symbols: false,
            source_map: false,
            timings: false,
            gc_stats: false,
            heap_debug: false,
            project_manifest: false,
            web: false,
            web_isolation: None,
            web_application: None,
            instrument: Instrument::Off,
            counters: false,
            apm: false,
            apm_collector: None,
            apm_transactions: Vec::new(),
            report_generics: false,
            bridges: Bridges::Auto,
            cache_dir: None,
            native_cache_dir: None,
            bridge_cache_dir: None,
            bridge_bundle_url: None,
            php_config: None,
        }
    }
}

impl CompileOptions {
    /// The default settings; see [`Default`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Generates code for `target` instead of the host (`--target`).
    pub fn target(mut self, target: Target) -> Self {
        self.target = Some(target);
        self
    }

    /// Selects what a build produces (`--emit`); the default is an executable.
    pub fn artifact(mut self, kind: ArtifactKind) -> Self {
        self.artifact = kind;
        self
    }

    /// Writes the outputs (artifact, header, assembly, source map) into `dir` instead of beside
    /// the source, named after the source file. The directory is created when missing.
    pub fn output_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.output_dir = Some(dir.into());
        self
    }

    /// Writes the final artifact to exactly `path` (`-o`); only valid for a build.
    pub fn output_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.output_file = Some(path.into());
        self
    }

    /// Compiles for a PHP language profile such as `8.4` (`--php-version`). Without it the
    /// project's declaration (`composer.json`, `.php-version`) or the newest profile is used.
    pub fn php_version(mut self, version: impl Into<String>) -> Self {
        self.php_version = Some(version.into());
        self
    }

    /// Enables a capability by name, as `--with-<name>` does: a bridge such as `pdo`, `curl` or
    /// `xml`, `regex`, `web`, `apm` or `monitoring`.
    pub fn capability(mut self, name: impl Into<String>) -> Self {
        self.capabilities.push(name.into());
        self
    }

    /// Defines a symbol for the compiler's `ifdef` blocks (`--define`).
    pub fn define(mut self, symbol: impl Into<String>) -> Self {
        self.defines.push(symbol.into());
        self
    }

    /// Sets a startup INI directive (`--ini name=value`); it overrides the project's `[ini]`.
    pub fn ini(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.ini.push((name.into(), value.into()));
        self
    }

    /// Sets the runtime heap size in bytes (`--heap-size`); at least 64 KiB.
    pub fn heap_size(mut self, bytes: usize) -> Self {
        self.heap_size = Some(bytes);
        self
    }

    /// Requires standard PHP syntax in tagged PHP source (`--php-only`).
    pub fn php_only(mut self, enabled: bool) -> Self {
        self.php_only = enabled;
        self
    }

    /// Alias for [`Self::php_only`] for existing library callers.
    pub fn strict_php(self, enabled: bool) -> Self {
        self.php_only(enabled)
    }

    /// Sets the strict semantic guarantees. `SemanticProfile::all()` matches `--strict`.
    pub fn semantic_profile(mut self, profile: SemanticProfile) -> Self {
        self.semantic_profile = profile;
        self
    }

    /// Makes an incompatible local retype (an int local later assigned a string) a compile
    /// error instead of a warning (`--strict-locals`).
    pub fn strict_locals(mut self, enabled: bool) -> Self {
        self.semantic_profile = self.semantic_profile.with(StrictFeature::Locals, enabled);
        self
    }

    /// Links an extra native library (`-l`).
    pub fn link_library(mut self, name: impl Into<String>) -> Self {
        self.link_libraries.push(name.into());
        self
    }

    /// Adds a native library search directory (`-L`).
    pub fn link_path(mut self, path: impl Into<String>) -> Self {
        self.link_paths.push(path.into());
        self
    }

    /// Links a macOS framework (`--framework`).
    pub fn framework(mut self, name: impl Into<String>) -> Self {
        self.frameworks.push(name.into());
        self
    }

    /// Exports a global constant from a PHP extension (`--export-constant`).
    pub fn export_constant(mut self, name: impl Into<String>) -> Self {
        self.export_constants.push(name.into());
        self
    }

    /// Runs the EIR optimization passes (on by default; `--ir-opt`).
    pub fn optimize_ir(mut self, enabled: bool) -> Self {
        self.optimize_ir = enabled;
        self
    }

    /// Embeds DWARF line information for debuggers and profilers (`--debug-info`).
    pub fn debug_info(mut self, enabled: bool) -> Self {
        self.debug_info = enabled;
        self
    }

    /// Keeps the symbol table instead of stripping it (`--keep-symbols`).
    pub fn keep_symbols(mut self, enabled: bool) -> Self {
        self.keep_symbols = enabled;
        self
    }

    /// Writes a JSON source map beside the assembly (`--source-map`).
    pub fn source_map(mut self, enabled: bool) -> Self {
        self.source_map = enabled;
        self
    }

    /// Records the duration of each compiler phase in [`super::CompileOutput::timings`].
    pub fn timings(mut self, enabled: bool) -> Self {
        self.timings = enabled;
        self
    }

    /// Makes the program print garbage-collector statistics on exit (`--gc-stats`).
    pub fn gc_stats(mut self, enabled: bool) -> Self {
        self.gc_stats = enabled;
        self
    }

    /// Enables the runtime heap verifier (`--heap-debug`).
    pub fn heap_debug(mut self, enabled: bool) -> Self {
        self.heap_debug = enabled;
        self
    }

    /// Reads the project around the source as the command line does: `elephc.toml` (`[ini]`,
    /// `[monitoring]`, `[apm]`) and the PHP version a project declares (`composer.json`,
    /// `.php-version`). Off by default, so a compilation depends only on its options.
    pub fn project_manifest(mut self, enabled: bool) -> Self {
        self.project_manifest = enabled;
        self
    }

    /// Compiles the program as a prefork HTTP server (`--web`).
    pub fn web(mut self, enabled: bool) -> Self {
        self.web = enabled;
        self
    }

    /// Chooses how a web server isolates requests (`--web-isolation`); requires `web(true)`.
    pub fn web_isolation(mut self, isolation: WebIsolation) -> Self {
        self.web_isolation = Some(isolation);
        self
    }

    /// Keeps application state across requests (`--web-lifecycle application`) or resets it
    /// for each request (`request`, the default); requires `web(true)` and worker isolation.
    pub fn web_application_lifecycle(mut self, application: bool) -> Self {
        self.web_application = Some(application);
        self
    }

    /// Embeds the profiling capability, dormant until `elephc monitor` asks (`--instrument`).
    pub fn instrument(mut self, instrument: Instrument) -> Self {
        self.instrument = instrument;
        self
    }

    /// Embeds per-function call counters printed at exit (`--counters`).
    pub fn counters(mut self, enabled: bool) -> Self {
        self.counters = enabled;
        self
    }

    /// Embeds transaction monitoring without the profiler (`--apm`).
    pub fn apm(mut self, enabled: bool) -> Self {
        self.apm = enabled;
        self
    }

    /// Sends transaction counters to a collector at `HOST:PORT` (`--apm-collector`); implies
    /// transaction monitoring.
    pub fn apm_collector(mut self, address: impl Into<String>) -> Self {
        self.apm_collector = Some(address.into());
        self
    }

    /// Counts each call of `CLASS::METHOD` (or a function) as a transaction of its own
    /// (`--apm-transaction`); implies transaction monitoring.
    pub fn apm_transaction(mut self, target: impl Into<String>) -> Self {
        self.apm_transactions.push(target.into());
        self
    }

    /// Makes `opcache_invalidate()` throw when it targets compiled code (`--strict-opcache`).
    pub fn strict_opcache(mut self, enabled: bool) -> Self {
        self.semantic_profile = self.semantic_profile.with(StrictFeature::Opcache, enabled);
        self
    }

    /// The target a compilation produces code for: the configured one, else the host.
    pub fn configured_target(&self) -> Target {
        self.target.unwrap_or_else(Target::host)
    }

    /// The artifact kind a build produces.
    pub fn configured_artifact(&self) -> ArtifactKind {
        self.artifact
    }

    /// Where bridge libraries are found.
    pub fn configured_bridges(&self) -> &Bridges {
        &self.bridges
    }

    /// Chooses where bridge libraries are found; see [`Bridges`].
    pub fn bridges(mut self, bridges: Bridges) -> Self {
        self.bridges = bridges;
        self
    }

    /// Keeps prepared runtime objects in `dir` instead of `ELEPHC_RUNTIME_CACHE_DIR` or the
    /// user cache (`~/.cache/elephc`). The directory is created, owner-only, when missing.
    pub fn cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cache_dir = Some(dir.into());
        self
    }

    /// Keeps bridge bundles under `dir` instead of `ELEPHC_BRIDGE_CACHE` or the user cache
    /// (`~/.cache/elephc/bridges`).
    pub fn bridge_cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.bridge_cache_dir = Some(dir.into());
        self
    }

    /// Fetches bridge bundles from `url` (an `https://` or `file://` location holding the
    /// release assets) instead of `ELEPHC_BRIDGE_BUNDLE_URL` or the GitHub release.
    pub fn bridge_bundle_url(mut self, url: impl Into<String>) -> Self {
        self.bridge_bundle_url = Some(url.into());
        self
    }

    /// The bundle settings these options select: the options first, then the environment
    /// (`ELEPHC_BRIDGE_CACHE`, `ELEPHC_BRIDGE_BUNDLE_URL`, `ELEPHC_BRIDGE_OFFLINE`), then the
    /// defaults.
    pub(crate) fn bundle_settings(&self) -> crate::bundles::BundleSettings {
        let mut settings = crate::bundles::BundleSettings::from_environment();
        if let Some(dir) = &self.bridge_cache_dir {
            settings.cache_root = dir.clone();
        }
        if let Some(url) = &self.bridge_bundle_url {
            settings.base_url = url.trim_end_matches('/').to_string();
        }
        settings
    }

    /// Looks for managed native packages (`elephc native`) under `dir` instead of
    /// `ELEPHC_NATIVE_CACHE` or the user cache.
    pub fn native_cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.native_cache_dir = Some(dir.into());
        self
    }

    /// Builds PHP extensions against the SDK of this `php-config` instead of
    /// `ELEPHC_PHPEXT_PHP_CONFIG` or the `php-config` on `PATH`.
    pub fn php_config(mut self, path: impl Into<PathBuf>) -> Self {
        self.php_config = Some(path.into());
        self
    }

    /// The `php-config` set with [`CompileOptions::php_config`], if any.
    pub(crate) fn configured_php_config(&self) -> Option<&std::path::Path> {
        self.php_config.as_deref()
    }

    /// Reports the monomorphized generic instantiations as notes (`--report-generics`).
    pub fn report_generics(mut self, enabled: bool) -> Self {
        self.report_generics = enabled;
        self
    }

    /// Whether the project manifest is applied.
    pub(crate) fn uses_project_manifest(&self) -> bool {
        self.project_manifest
    }

    /// The output directory, when one was set.
    pub(crate) fn output_directory(&self) -> Option<&std::path::Path> {
        self.output_dir.as_deref()
    }

    /// Builds the command line's configuration for compiling `filename` in `mode`, applying
    /// the same option checks and PHP profile resolution as `elephc build`.
    pub(crate) fn to_cli_config(&self, filename: String, mode: Mode) -> Result<CliConfig, CompileFailure> {
        let target = self.target.unwrap_or_else(Target::host).internal();
        let emit = self.artifact.emit();
        let check_only = mode == Mode::Check;
        let emit_ir = mode == Mode::Ir;
        let emit_asm = mode == Mode::Assembly;
        let heap_size = match self.heap_size {
            Some(bytes) => cli::check_heap_size(bytes).map_err(configuration_failure)?,
            None => DEFAULT_HEAP_SIZE,
        };

        let mut web = self.web;
        let mut instrument = Instrumentation::Off;
        let mut with_crates = HashSet::new();
        if self.instrument != Instrument::Off {
            cli::try_apply_capability("monitoring", &mut web, &mut instrument, &mut with_crates)
                .map_err(configuration_failure)?;
        }
        if let Instrument::Only(names) = &self.instrument {
            if names.is_empty() {
                return Err(configuration_failure(
                    "--instrument=<names> needs at least one function name",
                ));
            }
            instrument = Instrumentation::Only(names.clone());
        }
        for name in &self.capabilities {
            cli::try_apply_capability(name, &mut web, &mut instrument, &mut with_crates)
                .map_err(configuration_failure)?;
        }
        if let Some(address) = &self.apm_collector {
            cli::check_collector_address(address).map_err(|error| {
                configuration_failure(format!("--apm-collector {address}: {error}"))
            })?;
        }
        for target in &self.apm_transactions {
            crate::apm_prelude::check_transaction_target(target).map_err(|error| {
                configuration_failure(format!("--apm-transaction {target}: {error}"))
            })?;
        }
        // A collector to send to, or transactions to count, need the counters.
        if self.apm || self.apm_collector.is_some() || !self.apm_transactions.is_empty() {
            with_crates.insert("probe".to_string());
        }
        let web_isolation = self.web_isolation.unwrap_or_default().internal();
        let web_application = self.web_application.unwrap_or(false);
        cli::check_build_combination(&BuildCombination {
            emit_ir,
            emit_asm,
            check_only,
            has_output: self.output_file.is_some(),
            target,
            emit,
            has_export_constants: !self.export_constants.is_empty(),
            web,
            probe: with_crates.contains("probe"),
            instrumented: !matches!(instrument, Instrumentation::Off),
            web_isolation,
            web_isolation_explicit: self.web_isolation.is_some(),
            web_lifecycle_explicit: self.web_application.is_some(),
            web_application,
        })
        .map_err(configuration_failure)?;

        let (php_version, php_version_provenance) = match &self.php_version {
            Some(value) => match crate::web_prelude::PhpVersion::parse(value) {
                Some(version) => (version, crate::php_profile::Provenance::Flag),
                None => {
                    return Err(configuration_failure(format!(
                        "Unsupported PHP version '{value}': expected one of: {}",
                        crate::web_prelude::PhpVersion::accepted_values()
                    )));
                }
            },
            None if self.project_manifest => cli::resolve_project_php_profile(&filename),
            None => (
                crate::web_prelude::PhpVersion::default(),
                crate::php_profile::Provenance::Default,
            ),
        };

        Ok(CliConfig {
            filename,
            heap_size,
            heap_size_explicit: self.heap_size.is_some(),
            gc_stats: self.gc_stats,
            counters: self.counters,
            instrument,
            heap_debug: self.heap_debug,
            emit_ir,
            null_repr: NullRepr::default(),
            emit_asm,
            emit,
            output: self.output_file.as_ref().map(|path| path.to_string_lossy().into_owned()),
            export_constants: self.export_constants.clone(),
            check_only,
            emit_timings: self.timings,
            emit_source_map: self.source_map,
            report_generics: self.report_generics,
            emit_debug_info: self.debug_info,
            keep_symbols: self.keep_symbols,
            regalloc_linear: true,
            ir_opt: self.optimize_ir,
            target,
            php_version,
            php_version_provenance,
            extra_link_libs: self.link_libraries.clone(),
            extra_link_paths: self.link_paths.clone(),
            extra_frameworks: self.frameworks.clone(),
            defines: self.defines.iter().cloned().collect(),
            php_only: self.php_only,
            semantic_profile: self.semantic_profile,
            web,
            web_isolation,
            web_application,
            with_crates,
            apm_collector: self.apm_collector.clone(),
            apm_transactions: self.apm_transactions.clone(),
            apm_include: Vec::new(),
            apm_exclude: Vec::new(),
            // Not quiet: the progress display is already silent while messages are collected,
            // and `quiet` would also drop the manifest's notes the caller should receive.
            quiet: false,
            ini_overrides: self.ini.clone(),
            bridge_locator: self.bridges.locator(target, self.bundle_settings()),
            runtime_cache_dir: self.cache_dir.clone(),
            native_cache_dir: self.native_cache_dir.clone(),
            php_config: self.php_config.clone(),
        })
    }
}

/// A configuration failure carrying `message` as its only error.
pub(crate) fn configuration_failure(message: impl Into<String>) -> CompileFailure {
    let message = message.into();
    CompileFailure::new(
        FailureKind::Configuration,
        vec![Diagnostic::from_text(Severity::Error, &format!("error: {message}"))],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Target names round-trip through their canonical spelling, and an unknown name is a
    /// configuration failure.
    #[test]
    fn targets_parse_like_the_target_flag() {
        let target = Target::parse("x86_64-unknown-linux-gnu").expect("known triple");
        assert_eq!(target.name(), "linux-x86_64");
        assert_eq!(target.to_string(), "linux-x86_64");
        let failure = Target::parse("plan9-mips").expect_err("unknown target");
        assert_eq!(failure.kind, FailureKind::Configuration);
    }

    /// The library shares the command line's combination checks and their messages.
    #[test]
    fn option_checks_match_the_command_line() {
        let options = CompileOptions::new()
            .target(Target::parse("ios-arm64").expect("ios"))
            .artifact(ArtifactKind::Executable);
        let Err(failure) = options.to_cli_config("main.php".to_string(), Mode::Build) else {
            panic!("iOS has no executables");
        };
        assert_eq!(failure.kind, FailureKind::Configuration);
        assert!(failure.to_string().contains("iOS targets do not emit standalone executables"));

        let unknown = CompileOptions::new().capability("telepathy");
        let Err(failure) = unknown.to_cli_config("main.php".to_string(), Mode::Check) else {
            panic!("an unknown capability must be refused");
        };
        assert!(failure.to_string().contains("Unknown capability 'telepathy'"));
    }

    /// Every flag `elephc build --help` documents, with the option that covers it or the
    /// reason it has none. A flag added to the help without an entry here fails this test.
    const BUILD_FLAG_COVERAGE: &[(&str, &str)] = &[
        ("--web", "web"),
        ("--web-isolation", "web_isolation"),
        ("--web-lifecycle", "web_application_lifecycle"),
        ("--php-only", "php_only"),
        ("--strict", "semantic_profile(SemanticProfile::all())"),
        ("--no-strict-<feature>", "SemanticProfile::with(feature, false)"),
        ("--strict-locals", "strict_locals"),
        ("--check", "Mode::Check"),
        ("--emit-ir", "Mode::Ir"),
        ("--emit-asm", "Mode::Assembly"),
        ("--emit", "artifact, or Mode::Ir / Mode::Assembly"),
        ("-o", "output_file"),
        ("--output", "output_file"),
        ("--export-constant", "export_constant"),
        ("--target", "target"),
        ("--php-version", "php_version"),
        ("--heap-size", "heap_size"),
        ("--null-repr", "none: a codegen experiment, kept out of the stable API"),
        ("--regalloc", "none: a codegen experiment, kept out of the stable API"),
        ("--ir-opt", "optimize_ir"),
        ("--gc-stats", "gc_stats"),
        ("--counters", "counters"),
        ("--instrument", "instrument(Instrument::All)"),
        ("--instrument=NAMES", "instrument(Instrument::Only(..))"),
        ("--apm", "apm"),
        ("--with-monitoring", "instrument(Instrument::All)"),
        ("--with-monitoring=NAMES", "instrument(Instrument::Only(..))"),
        ("--with-apm", "apm"),
        ("--apm-collector", "apm_collector"),
        ("--apm-transaction", "apm_transaction"),
        ("--heap-debug", "heap_debug"),
        ("--define", "define"),
        ("--ini", "ini"),
        ("--strict-opcache", "strict_opcache"),
        ("--link", "link_library"),
        ("-l", "link_library"),
        ("--link-path", "link_path"),
        ("-L", "link_path"),
        ("--framework", "framework"),
        ("--with", "capability"),
        ("--with-NAME", "capability"),
        ("--timings", "timings"),
        ("--report-generics", "report_generics"),
        ("--quiet", "none: a library compilation prints nothing"),
        ("-q", "none: a library compilation prints nothing"),
        ("--color", "none: a library compilation prints nothing"),
        ("--ascii", "none: a library compilation prints nothing"),
        ("--source-map", "source_map"),
        ("--debug-info", "debug_info"),
        ("--keep-symbols", "keep_symbols"),
        ("-h", "none: command-line information"),
        ("--help", "none: command-line information"),
        ("-V", "none: command-line information"),
        ("--version", "none: command-line information"),
        ("--print-capabilities", "none: command-line information"),
        ("--mascotte", "none: command-line decoration"),
    ];

    /// Each flag the build help documents has an option, or a recorded reason for having none.
    #[test]
    fn every_build_flag_has_an_option() {
        let mut documented = Vec::new();
        let help = crate::cli::compile_help_text();
        for line in help.lines() {
            let trimmed = line.trim_start();
            if line.len() - trimmed.len() != 2 || !trimmed.starts_with('-') {
                continue;
            }
            // `-o, --output PATH`: every comma-separated spelling before the description.
            let head = trimmed.split("  ").next().unwrap_or(trimmed);
            for spelling in head.split(", ") {
                let flag = spelling.split(' ').next().unwrap_or(spelling);
                documented.push(flag.to_string());
            }
        }
        assert!(documented.len() > 40, "the help parser found only {documented:?}");
        let missing: Vec<&String> = documented
            .iter()
            .filter(|flag| {
                !BUILD_FLAG_COVERAGE.iter().any(|(known, _)| known == flag)
                    && flag.strip_prefix("--").and_then(StrictFeature::from_flag).is_none()
            })
            .collect();
        assert!(
            missing.is_empty(),
            "build flags without a library option or a reason: {missing:?}"
        );
    }

    /// The library and CLI resolve the same profile when a strict guarantee is disabled.
    #[test]
    fn strict_options_match_the_cli() {
        let cli = crate::cli::parse_compile_args(
            &["elephc", "main.php", "--php-only", "--strict", "--no-strict-locals"]
                .map(str::to_string),
        );
        let config = CompileOptions::new()
            .php_only(true)
            .semantic_profile(SemanticProfile::all())
            .strict_locals(false)
            .to_cli_config("main.php".to_string(), Mode::Check)
            .expect("valid strict options");
        assert!(config.php_only && cli.php_only);
        assert_eq!(config.semantic_profile, cli.semantic_profile);
    }

    /// Monitoring, web and APM options reach the configuration as the matching flags do.
    #[test]
    fn monitoring_and_web_options_fill_the_configuration() {
        let config = CompileOptions::new()
            .web(true)
            .web_isolation(WebIsolation::Pool)
            .apm_collector("127.0.0.1:4317")
            .counters(true)
            .to_cli_config("main.php".to_string(), Mode::Build)
            .unwrap_or_else(|failure| panic!("valid options were refused: {failure}"));
        assert!(config.web && config.counters);
        assert_eq!(config.web_isolation, crate::codegen::WebIsolation::Pool);
        assert!(config.with_crates.contains("probe"));
        assert_eq!(config.apm_collector.as_deref(), Some("127.0.0.1:4317"));

        let instrumented = CompileOptions::new()
            .instrument(Instrument::Only(vec!["{main}".to_string()]))
            .to_cli_config("main.php".to_string(), Mode::Build)
            .unwrap_or_else(|failure| panic!("valid options were refused: {failure}"));
        assert_eq!(instrumented.instrument, Instrumentation::Only(vec!["{main}".to_string()]));

        let Err(failure) = CompileOptions::new()
            .web_isolation(WebIsolation::Request)
            .to_cli_config("main.php".to_string(), Mode::Build)
        else {
            panic!("--web-isolation without --web must be refused");
        };
        assert!(failure.to_string().contains("--web-isolation requires --web"));
    }

    /// The bridge choice becomes the compiler's locator: the source tree only for the host,
    /// the release bundle otherwise or on request (offline when asked), explicit directories as
    /// given, nothing when disabled; the cache roots and the bundle location pass through.
    #[test]
    fn bridge_and_cache_choices_reach_the_configuration() {
        use crate::linker::BridgeLocator;
        let config = |options: CompileOptions| {
            options
                .to_cli_config("main.php".to_string(), Mode::Check)
                .unwrap_or_else(|failure| panic!("valid options were refused: {failure}"))
        };
        let bundled = |options: CompileOptions| {
            let BridgeLocator::Bundle { target, settings } = config(options).bridge_locator else {
                panic!("expected the bundle locator");
            };
            (target, settings)
        };
        // A CI shard runs tests away from the tree they were built in, so the source tree may
        // be absent there; the host default then falls back to the release bundle.
        if crate::linker::source_tree_has_bridges() {
            assert_eq!(config(CompileOptions::new()).bridge_locator, BridgeLocator::SourceTree);
        }
        let other = if Target::host().name() == "linux-x86_64" { "linux-aarch64" } else { "linux-x86_64" };
        let (target, settings) = bundled(
            CompileOptions::new()
                .target(Target::parse(other).expect("target"))
                .bridge_cache_dir("/tmp/bridges")
                .bridge_bundle_url("file:///mirror/"),
        );
        assert_eq!(target.as_str(), other);
        assert_eq!(settings.cache_root, PathBuf::from("/tmp/bridges"));
        assert_eq!(settings.base_url, "file:///mirror");
        let (_, release) = bundled(CompileOptions::new().bridges(Bridges::Release));
        let (_, offline) = bundled(CompileOptions::new().bridges(Bridges::Offline));
        assert!(offline.offline);
        assert_eq!(release.cache_root, offline.cache_root);
        let explicit = config(
            CompileOptions::new()
                .bridges(Bridges::directory("/opt/bridges"))
                .cache_dir("/tmp/runtime")
                .native_cache_dir("/tmp/native")
                .php_config("/opt/php/bin/php-config"),
        );
        assert_eq!(
            explicit.bridge_locator,
            BridgeLocator::Directories(vec![PathBuf::from("/opt/bridges")])
        );
        assert_eq!(explicit.runtime_cache_dir, Some(PathBuf::from("/tmp/runtime")));
        assert_eq!(explicit.native_cache_dir, Some(PathBuf::from("/tmp/native")));
        assert_eq!(explicit.php_config, Some(PathBuf::from("/opt/php/bin/php-config")));
        let disabled = config(CompileOptions::new().bridges(Bridges::Disabled));
        assert_eq!(disabled.bridge_locator, BridgeLocator::Unavailable);
    }

    /// Options land in the matching configuration fields.
    #[test]
    fn options_fill_the_build_configuration() {
        let config = CompileOptions::new()
            .artifact(ArtifactKind::StaticLibrary)
            .php_version("8.3")
            .capability("regex")
            .define("FEATURE")
            .ini("memory_limit", "64M")
            .heap_size(1 << 20)
            .to_cli_config("main.php".to_string(), Mode::Assembly)
            .unwrap_or_else(|failure| panic!("valid options were refused: {failure}"));
        assert_eq!(config.emit, Emit::Staticlib);
        assert!(config.emit_asm && !config.check_only && !config.emit_ir);
        assert_eq!(config.php_version, crate::web_prelude::PhpVersion::Php83);
        assert!(config.with_crates.contains("regex"));
        assert!(config.defines.contains("FEATURE"));
        assert_eq!(config.ini_overrides, vec![("memory_limit".to_string(), "64M".to_string())]);
        assert_eq!(config.heap_size, 1 << 20);
        assert!(config.heap_size_explicit && !config.quiet);
    }
}
