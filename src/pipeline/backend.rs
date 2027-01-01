//! Purpose:
//! Materializes runtime/codegen outputs and performs native assembly and linking.
//!
//! Called from:
//! - `crate::pipeline::compile()` after EIR lowering and optimization.
//!
//! Key details:
//! - Assembly-only output returns before runtime-object preparation, native resolution, assembly, and linking.
//! - Every failure is returned as a `PipelineFailure`; the files written are returned in the outcome.

use std::collections::{HashMap, HashSet};

use super::*;

/// Inputs consumed by the post-EIR backend and linker pipeline.
pub(super) struct BackendInputs<'a> {
    pub(super) repl_build: bool,
    /// Whether to print the final `Compiled '...' -> '...'` line. An `elephc test` build
    /// turns it off: the binary lives under the cache and is run immediately, so the line
    /// would only push the suite's own report down the terminal.
    pub(super) announce_success: bool,
    pub(super) filename: &'a str,
    pub(super) with_crates: &'a HashSet<String>,
    pub(super) ini_overrides: &'a [(String, String)],
    /// PHP surfaces injected into this compilation ("PDO", "mysqli"), reported to
    /// `extension_loaded()` alongside archive-derived bridge extensions. Needed
    /// because the shared `elephc_pdo` archive cannot identify a surface by itself.
    pub(super) linked_php_surfaces: &'a [String],
    /// Real PHP extensions the project hosts: their archives, the Zend engine
    /// archive they resolve against, and the C++ runtime when one needs it.
    pub(super) hosted_php_ext: Option<&'a crate::php_ext::install::HostedExtensions>,
    pub(super) ir_module: ir::Module,
    pub(super) web: bool,
    pub(super) web_isolation: codegen::WebIsolation,
    pub(super) extra_link_libs: &'a [String],
    pub(super) extra_link_paths: &'a [String],
    pub(super) extra_frameworks: &'a [String],
    pub(super) required_libraries: &'a [String],
    pub(super) target: Target,
    pub(super) emit: Emit,
    pub(super) heap_size: usize,
    pub(super) gc_stats: bool,
    pub(super) counters: bool,
    pub(super) instrument: crate::codegen::Instrumentation,
    pub(super) heap_debug: bool,
    pub(super) exported_functions: &'a HashMap<String, exports::ExportedFunction>,
    pub(super) exported_constants: &'a [crate::phpext::ExportedConstant],
    pub(super) exported_classes: &'a [crate::phpext::classes::ExportedClass],
    pub(super) regalloc_linear: bool,
    pub(super) emit_debug_info: bool,
    pub(super) keep_symbols: bool,
    pub(super) output_paths: &'a OutputPaths,
    pub(super) emit_source_map: bool,
    /// The entry text that was compiled when it did not come from the file at `filename`, so
    /// the source map's checksum names the text its mappings describe.
    pub(super) source_text: Option<&'a str>,
    pub(super) emit_asm: bool,
    /// The managed native-package cache root a library compilation chose, `None` for the
    /// command line's environment-derived root.
    pub(super) native_cache_dir: Option<&'a Path>,
    /// The `php-config` a library compilation chose for a PHP extension, `None` for the
    /// environment's.
    pub(super) php_config: Option<&'a Path>,
    pub(super) timings: &'a mut CompileTimings,
}

/// Generates user assembly, resolves native requirements, and links the requested artifact.
/// Restricts a file to its owner (0600).
///
/// The build key is written with whatever the umask allows, which on a normal
/// system is world-readable — and possession of that file is the entire remote
/// credential. Anyone on the host could read the key out of the deployed binary
/// too, which is by design, but a sidecar sitting at 0644 next to it makes that
/// a `cat` rather than a hex dump.
fn restrict_to_owner(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

/// Runs the backend half of a build: emit the assembly, assemble it, and link
/// the result against the runtime and whichever bridge crates were requested.
pub(super) fn emit_and_link(inputs: BackendInputs<'_>) -> PipelineResult {
    let BackendInputs {
        repl_build,
        announce_success,
        filename,
        with_crates,
        ini_overrides,
        linked_php_surfaces,
        hosted_php_ext,
        mut ir_module,
        web,
        web_isolation,
        extra_link_libs,
        extra_link_paths,
        extra_frameworks,
        required_libraries,
        target,
        emit,
        heap_size,
        gc_stats,
        counters,
        instrument,
        heap_debug,
        exported_functions,
        exported_constants,
        exported_classes,
        regalloc_linear,
        emit_debug_info,
        keep_symbols,
        output_paths,
        emit_source_map,
        source_text,
        emit_asm,
        native_cache_dir,
        php_config,
        timings,
    } = inputs;

    // Dynamic source is opaque to AOT feature detection, so `--with-regex` and
    // `--with-mbstring` force their runtime families and native requirements.
    for flag in with_crates.iter() {
        crate::codegen_support::force_runtime_features_for_flag(
            &mut ir_module.required_runtime_features,
            flag,
        );
    }
    let probe = with_crates.contains("probe");
    if probe {
        // A build that cannot produce a real key does not produce a binary. The
        // key is the only thing standing between a production endpoint and
        // anyone who can reach it, so a weaker one is worse than none: it looks
        // like a credential in every message and holds like nothing.
        let key = match crate::probe_key::build_key() {
            Ok(key) => key,
            Err(error) => {
                return Err(PipelineFailure::message(
                    FailureKind::Configuration,
                    format!(
                        "Error: --instrument and --apm need a build key and {error}.\n  \
                         Set ELEPHC_PROBE_KEY to 64 hex characters to supply one."
                    ),
                ));
            }
        };
        crate::errors::sink::emit_line(
            crate::errors::sink::LineSeverity::Note,
            format!("probe build fingerprint: {}", crate::probe_key::fingerprint(&key)),
        );
        ir_module.probe_key = Some(key);
    }
    // The eval catalog exposes the PHP 8.5 URI classes, so linking the interpreter makes its
    // compiled method bodies reference the URI bridge even when the AOT source never names it.
    let mut required_libraries = required_libraries.to_vec();
    let eval_linked = required_libraries.iter().any(|library| library == "elephc_magician")
        || extra_link_libs.iter().any(|library| library == "elephc_magician")
        || ir_module.required_runtime_features.eval_bridge;
    if eval_linked
        && crate::codegen_support::compile_php_version() >= crate::php_version::PhpVersion::Php85
        && !required_libraries.iter().any(|library| library == "elephc_uri")
    {
        required_libraries.push("elephc_uri".to_string());
    }
    // The eval catalog also registers the callable wrapper of every runtime-bridge builtin,
    // and a wrapper references the bridge its builtin calls (`str_shuffle` and the global
    // Mt19937 state) whether or not the AOT source names that builtin.
    if eval_linked {
        for library in crate::builtins::registry::eval_runtime_bridge_libraries() {
            if !required_libraries.iter().any(|required| required == library) {
                required_libraries.push(library.to_string());
            }
        }
    }
    let configures_mbstring = ir_module.required_runtime_features.mbstring
        || ir_module.required_runtime_features.mbregex
        || ir_module.required_runtime_features.eval_bridge;
    if configures_mbstring {
        ir_module.required_runtime_features.mbstring_mime |= ini_overrides.iter().any(|(name, _)| {
            name == "mbstring.http_output_conv_mimetypes"
        });
        let startup = crate::mbstring_startup::with_sapi_defaults(ini_overrides, web);
        ir_module.mbstring_startup = Some(crate::mbstring_startup::arguments(&startup));
    }
    let mut runtime_features = ir_module.required_runtime_features;
    // `--web` selects the output-capture variant of `__rt_stdout_write`. This is the
    // sole driver of the web runtime feature: it is CLI-driven, not derived from the
    // program, so the runtime cache (keyed on the generated assembly hash) keeps the
    // web and non-web runtime objects distinct automatically.
    runtime_features.web = web;

    let runtime_link_requirements =
        codegen::link_requirements_for_runtime_features(runtime_features);

    // Bridge-backed `--with-<name>` values force-link their staticlib
    // (whole-archived via `forced_bridge_libs`) regardless of feature
    // auto-detection. Runtime-only capabilities such as regex have already
    // updated `runtime_features` and intentionally do not map to a bridge.
    let mut forced_bridge_libs: Vec<String> = Vec::new();
    let mut sorted_with_crates: Vec<&String> = with_crates.iter().collect();
    sorted_with_crates.sort();
    for flag in sorted_with_crates {
        if let Some(lib) = linker::bridge_lib_for_flag(flag) {
            forced_bridge_libs.push(lib.to_string());
        }
    }

    // Collect the named libraries that the typed link planner will consider.
    // This preserves codegen-time bridge feature reporting without flattening
    // those inputs back into the legacy user-library list.
    let mut planned_link_libraries = Vec::new();
    for library in extra_link_libs
        .iter()
        .chain(required_libraries.iter())
        .chain(forced_bridge_libs.iter())
    {
        if !planned_link_libraries.contains(library) {
            planned_link_libraries.push(library.clone());
        }
    }
    if web && !planned_link_libraries.iter().any(|library| library == "elephc_web") {
        planned_link_libraries.push("elephc_web".to_string());
    }
    for requirement in &runtime_link_requirements {
        if let LinkRequirement::Bridge(library) = requirement {
            if !planned_link_libraries
                .iter()
                .any(|existing| existing.as_str() == *library)
            {
                planned_link_libraries.push((*library).to_string());
            }
        }
    }

    if emit == Emit::Phpext && (hosted_php_ext.is_some() || !planned_link_libraries.is_empty()) {
        return Err(PipelineFailure::message(FailureKind::Configuration, PHPEXT_CORE_RUNTIME_ONLY));
    }

    let requires_elephc_tls = planned_link_libraries
        .iter()
        .any(|library| library == "elephc_tls");
    // A dynamic callable wrapper of a stream builtin publishes only the readers this link
    // resolves, so a program that never names `parse_ini_file()` still links.
    let links = |name: &str| {
        planned_link_libraries.iter().any(|library| library == name)
            || runtime_link_requirements.iter().any(|requirement| {
                matches!(requirement, LinkRequirement::SystemLibrary(library) if library == name)
            })
    };
    codegen::set_linked_stream_readers(codegen::LinkedStreamReaders {
        phar: links("elephc_phar"),
        zlib: links("z"),
        bz2: links("bz2"),
        tokenizer: links("elephc_tokenizer"),
        // Magician embeds the crypto bridge, so an eval program resolves its entry too.
        crypto: planned_link_libraries
            .iter()
            .any(|library| crate::link_plan::library_provides_bridge(library, "elephc_crypto")),
    });

    // Report the bridges actually linked into THIS compilation to
    // `extension_loaded()` / `get_loaded_extensions()`. Each planned bridge is
    // mapped through the single-source bridge table; bridges with no distinct
    // PHP extension (tz -> date, eval) are skipped, and so is `elephc_pdo`,
    // whose archive backs more than one PHP surface (its table row maps to
    // None). The injected PHP surfaces ("PDO", "mysqli") are appended instead.
    // Seeded into a codegen thread-local because extension folding happens
    // during instruction lowering.
    let mut linked_extensions: Vec<String> = Vec::new();
    for lib in &planned_link_libraries {
        for ext in linker::php_extensions_for_lib(lib) {
            if !linked_extensions.iter().any(|existing| existing == ext) {
                linked_extensions.push(ext.to_string());
            }
        }
    }
    for surface in linked_php_surfaces {
        if !linked_extensions.iter().any(|existing| existing == surface) {
            linked_extensions.push(surface.clone());
        }
    }
    codegen::set_linked_extensions(linked_extensions);

    crate::progress::phase("codegen");
    let phase_started = Instant::now();
    let generated_user_asm = match codegen::generate_user_asm_from_ir_with_options_and_features(
        &ir_module,
        gc_stats,
        counters,
        instrument,
        probe,
        heap_debug,
        requires_elephc_tls,
        emit,
        exported_functions,
        regalloc_linear,
        web,
        web_isolation,
        emit_source_map || emit_debug_info, // markers feed source maps and debug line info
    ) {
        Ok(output) => output,
        Err(err) => {
            return Err(PipelineFailure::message(
                FailureKind::Backend,
                format!("EIR backend error: {}", err),
            ));
        }
    };
    generated_user_asm.add_runtime_features(&mut runtime_features);
    let user_asm = if emit_debug_info {
        debug_info::inject_line_directives(&generated_user_asm.asm, filename, target.platform)
    } else {
        generated_user_asm.asm
    };
    let user_asm = if emit == Emit::Phpext {
        match crate::phpext::build::assembly(&user_asm, heap_size, target, runtime_features) {
            Ok(asm) => asm,
            Err(error) => {
                return Err(PipelineFailure::message(
                    FailureKind::Backend,
                    format!("PHP extension error: {error}"),
                ));
            }
        }
    } else { user_asm };
    timings.record_since("codegen", phase_started);

    crate::progress::phase("write-asm");
    let phase_started = Instant::now();
    if let Err(e) = crate::pipeline::artifact_io::write_artifact(&output_paths.asm, user_asm.as_bytes()) {
        return Err(PipelineFailure::message(
            FailureKind::Io,
            format!("Error writing '{}': {}", output_paths.asm.display(), e),
        ));
    }
    let mut files = ProducedFiles {
        assembly: Some(output_paths.asm.clone()),
        ..ProducedFiles::default()
    };
    timings.record_since("write-asm", phase_started);

    if emit_source_map {
        crate::progress::phase("source-map");
        let phase_started = Instant::now();
        if let Err(err) =
            source_map::write_source_map(
                &user_asm,
                Path::new(filename),
                source_text,
                &output_paths.asm,
                &output_paths.source_map,
            )
        {
            return Err(PipelineFailure::message(
                FailureKind::Io,
                format!("Source map error: {}", err),
            ));
        }
        timings.record_since("source-map", phase_started);
        files.source_map = Some(output_paths.source_map.clone());
    }

    if emit_asm {
        crate::progress::clear();
        timings.report();
        crate::progress::finish_ok(
            &format!(
                "Emitted assembly '{}' -> '{}'",
                filename,
                output_paths.asm.display()
            ),
            timings.elapsed(),
        );
        return Ok(PipelineOutcome::new(OutcomeMode::Assembly, files, timings));
    }

    if emit == Emit::Phpext {
        crate::progress::phase("php-extension-link");
        let phase_started = Instant::now();
        if let Err(error) = crate::phpext::build::link(&user_asm, exported_functions, exported_constants, exported_classes, target, &output_paths.bin, php_config) {
            return Err(PipelineFailure::message(
                FailureKind::Toolchain,
                format!("PHP extension error: {error}"),
            ));
        }
        timings.record_since("php-extension-link", phase_started);
        crate::progress::clear();
        timings.report();
        crate::progress::finish_ok(&format!("Compiled '{}' -> '{}'", filename, output_paths.bin.display()), timings.elapsed());
        files.artifact = Some(output_paths.bin.clone());
        return Ok(PipelineOutcome::new(OutcomeMode::Artifact, files, timings));
    }

    crate::progress::phase("runtime-cache");
    let phase_started = Instant::now();
    let runtime_object = match runtime_cache::prepare_runtime_object_for_emit(
        heap_size,
        target,
        runtime_features,
        emit,
    ) {
        Ok(runtime_object) => runtime_object,
        Err(err) => {
            return Err(PipelineFailure::message(
                FailureKind::Toolchain,
                runtime_cache_failure_message(target, err),
            ));
        }
    };
    timings.record_since("runtime-cache", phase_started);
    timings.note(format!("Runtime cache: {}", runtime_object.status.as_str()));

    let mut native_requirements: Vec<NativeRequirement> = runtime_link_requirements
        .iter()
        .filter_map(|requirement| match requirement {
            LinkRequirement::NativePackage(package) => {
                Some(NativeRequirement::package(*package))
            }
            LinkRequirement::Bridge(_) | LinkRequirement::SystemLibrary(_) => None,
        })
        .collect();
    // Bridges that are thin adapters over a C library declare that library's
    // symbols without linking them. A bridge reaches `planned_link_libraries`
    // either because the program uses its surface (its prelude's `extern` block
    // or a `BuiltinRequirement::Bridge`) or because `--with-<name>` forces it,
    // and in both cases the final link resolves the library from the project's
    // managed native package instead of failing on undefined symbols.
    // `crate::linker::native_packages` owns the bridge-to-package table and its
    // link order; `--print-capabilities` reports the same table.
    native_requirements.extend(
        crate::linker::native_packages_for_libraries(&planned_link_libraries)
            .into_iter()
            .map(NativeRequirement::package),
    );
    let resolved_native = match native_cache_dir {
        Some(cache_root) => crate::native_deps::resolve_for_compilation_in_cache(
            Path::new(filename),
            target,
            &native_requirements,
            cache_root,
        ),
        None => crate::native_deps::resolve_for_compilation(
            Path::new(filename),
            target,
            &native_requirements,
        ),
    };
    let mut resolved_native = match resolved_native {
        Ok(resolved) => resolved,
        Err(error) => {
            return Err(PipelineFailure::message(FailureKind::NativeDependency, error.to_string())
                .with_recovery(error.recovery_parts()));
        }
    };
    if let Some(hosted) = hosted_php_ext {
        if let Err(error) = append_hosted_extensions(&mut resolved_native, hosted, target) {
            return Err(PipelineFailure::message(FailureKind::MissingBridge, error));
        }
    }
    let link_plan = crate::link_planning::build(crate::link_planning::LinkPlanningInputs {
        user_libraries: extra_link_libs,
        user_search_paths: extra_link_paths,
        user_frameworks: extra_frameworks,
        checker_libraries: &required_libraries,
        runtime_requirements: &runtime_link_requirements,
        managed_packages: &resolved_native,
        forced_bridges: &forced_bridge_libs,
        web,
    });

    // Keep only the post-link values before another process builds the object.
    // Large source graphs otherwise retain their assembly and EIR throughout assembly.
    let post_link_probe_key = ir_module.probe_key;
    let post_link_warning = dynamic_eval_capability_warning(
        runtime_features,
        crate::ir_lower::module_runs_interpreted_code(&ir_module),
    );
    drop(user_asm);
    drop(ir_module);

    crate::progress::phase("assemble");
    let phase_started = Instant::now();
    if let Err(message) = linker::assemble(target, &output_paths.asm, &output_paths.obj) {
        return Err(PipelineFailure::message(FailureKind::Toolchain, message));
    }
    timings.record_since("assemble", phase_started);

    for (lib_name, flag_name) in linker::bridges_in(&planned_link_libraries) {
        let detail = if forced_bridge_libs.iter().any(|l| l == lib_name) {
            format!("{} (--with-{})", lib_name, flag_name)
        } else {
            format!("{} (auto-detected)", lib_name)
        };
        crate::progress::event("Linking", &detail);
    }

    crate::progress::phase("link");
    let phase_started = Instant::now();
    if matches!(emit, Emit::Staticlib) {
        // The consuming project performs the final link and supplies bridge and
        // managed-native archives alongside this library.
        if let Err(message) = linker::archive(&output_paths.bin, &output_paths.obj, &runtime_object.path) {
            return Err(PipelineFailure::message(FailureKind::Toolchain, message));
        }
    } else {
        let linked = linker::link_with_plan_and_inputs(
            target,
            emit,
            &output_paths.bin,
            &output_paths.obj,
            &runtime_object.path,
            &link_plan,
            &forced_bridge_libs,
        );
        match linked {
            Ok(inputs) if repl_build => {
                let path = output_paths.bin.with_extension("inputs.json");
                let contents = serde_json::to_vec(&inputs).expect("serializable linker inputs");
                if let Err(error) = fs::write(&path, contents) {
                    return Err(PipelineFailure::message(
                        FailureKind::Io,
                        format!("Cannot record REPL dependencies: {error}"),
                    ));
                }
            }
            Ok(_) => {}
            // A failed tool already printed its own complete diagnostic, without a prefix.
            Err(linker::LinkError::Tool { message }) => {
                return Err(PipelineFailure::message(FailureKind::Toolchain, message));
            }
            Err(error @ linker::LinkError::Bundle { .. }) => {
                let recovery = match &error {
                    linker::LinkError::Bundle { recovery, .. } => recovery.clone(),
                    _ => None,
                };
                return Err(PipelineFailure::message(
                    FailureKind::MissingBridge,
                    format!("Linker error: {error}"),
                )
                .with_recovery(recovery.map(|command| (command, None))));
            }
            Err(error) => {
                return Err(PipelineFailure::message(
                    FailureKind::MissingBridge,
                    format!("Linker error: {error}"),
                ));
            }
        }
    }
    timings.record_since("link", phase_started);
    files.artifact = Some(output_paths.bin.clone());

    if let Some(header_path) = &output_paths.header {
        let library_stem = header_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("libelephc_module");
        let exports = exported_functions.values().collect::<Vec<_>>();
        let header = exports::render_c_header(library_stem, &exports);
        if let Err(error) =
            crate::pipeline::artifact_io::write_artifact(header_path, header.as_bytes())
        {
            return Err(PipelineFailure::message(
                FailureKind::Io,
                format!("Error writing '{}': {}", header_path.display(), error),
            ));
        }
        files.header = Some(header_path.clone());
    }

    // With --debug-info the DWARF line tables must be preserved past object
    // cleanup: on macOS `dsymutil` bakes them into a .dSYM while the object
    // still exists; if that fails the object is kept so debuggers can follow
    // the binary's debug map to it.
    let keep_obj_for_debug = emit_debug_info
        && !matches!(emit, Emit::Staticlib)
        && !linker::bake_debug_info(target, &output_paths.bin);

    // Strip after the dSYM is baked, never before: `dsymutil` reads the binary's debug map, and
    // a stripped binary has none. `--debug-info` and `--keep-symbols` both opt out — the first
    // because stripping would undo what it was asked for, the second for profilers, which read
    // the symbol table and have no other way to get names.
    if !emit_debug_info && !keep_symbols {
        if let Err(error) = linker::strip_symbols(target, emit, &output_paths.bin) {
            crate::errors::sink::emit_line(
                crate::errors::sink::LineSeverity::Warning,
                format!("Warning: could not strip symbols ({error}); keeping the larger binary"),
            );
        }
    }
    if keep_obj_for_debug {
        files.object = Some(output_paths.obj.clone());
    } else {
        let _ = fs::remove_file(&output_paths.obj);
    }

    // Write the build key next to the binary: `elephc monitor <address> --key`
    // reads it to run the HMAC handshake. Keep it like a `.env` secret.
    if let Some(key) = post_link_probe_key {
        let sidecar = output_paths.bin.with_extension("key");
        if let Err(err) = crate::pipeline::artifact_io::write_private_artifact(
            &sidecar,
            crate::probe_key::to_hex(&key).as_bytes(),
        ) {
            crate::errors::sink::emit_line(
                crate::errors::sink::LineSeverity::Warning,
                format!("warning: could not write the build key {}: {err}", sidecar.display()),
            );
        } else {
            if let Err(err) = restrict_to_owner(&sidecar) {
                // Not fatal — the key is still usable — but say it, because the
                // whole point of the file is that only its owner can read it.
                crate::errors::sink::emit_line(
                    crate::errors::sink::LineSeverity::Warning,
                    format!(
                        "warning: could not restrict {} to its owner: {err}",
                        sidecar.display()
                    ),
                );
            }
            files.build_key = Some(sidecar);
        }
    }

    crate::progress::clear();
    timings.report();
    if let Some(warning) = post_link_warning {
        crate::errors::sink::emit_line(crate::errors::sink::LineSeverity::Warning, warning);
    }
    if announce_success {
        crate::progress::finish_ok(
            &format!("Compiled '{}' -> '{}'", filename, output_paths.bin.display()),
            timings.elapsed(),
        );
    }
    Ok(PipelineOutcome::new(OutcomeMode::Artifact, files, timings))
}

/// The diagnostic for a runtime object that could not be prepared. An Apple target whose SDK
/// cannot be located fails while assembling its runtime; that is reported by the SDK's own
/// install hint alone, as the link reports it, rather than as a runtime-cache failure. The SDK
/// is looked up again only on this failure path, and only its exact diagnostic is unwrapped.
fn runtime_cache_failure_message(target: Target, error: String) -> String {
    if target.platform == crate::codegen_support::platform::Platform::MacOS {
        if let Err(sdk_error) = crate::linker::apple_sdk_path(target) {
            if error.ends_with(&sdk_error) {
                return sdk_error;
            }
        }
    }
    format!("Runtime cache error: {error}")
}

/// Appends each hosted PHP extension's archive to the link, then the engine
/// they all resolve Zend symbols from (`libelephc_zend.a`, the elephc-zend
/// bridge). Static archives resolve in command-line order on GNU ld, so the
/// engine must come after every extension, and after the bridges a program
/// links by name (which precede managed archives). A C++ extension also needs
/// the platform's C++ runtime, which nothing else in a compiled program links.
fn append_hosted_extensions(
    resolved: &mut Vec<crate::native_deps::ResolvedNativePackage>,
    hosted: &crate::php_ext::install::HostedExtensions,
    target: Target,
) -> Result<(), String> {
    let engine = crate::linker::bridge_archive("elephc_zend").map_err(|error| error.to_string())?;
    let cxx_runtime = match target.platform {
        crate::codegen_support::platform::Platform::Linux => "stdc++",
        _ => "c++",
    };
    let packages = hosted.extensions.iter().map(|extension| {
        let mut system_libraries = extension.record.libraries.clone();
        if extension.record.cxx {
            system_libraries.push(cxx_runtime.to_string());
        }
        crate::native_deps::ResolvedNativePackage {
            package: format!("extension:{}", extension.name),
            artifact_root: extension.artifact_dir.clone(),
            archives: vec![extension.archive()],
            system_libraries,
            library_paths: extension.record.library_dirs.iter().map(std::path::PathBuf::from).collect(),
            frameworks: Vec::new(),
        }
    });
    resolved.extend(packages);
    resolved.push(crate::native_deps::ResolvedNativePackage {
        package: crate::link_planning::HOSTED_ENGINE_PACKAGE.to_string(),
        artifact_root: engine.parent().map(Path::to_path_buf).unwrap_or_default(),
        archives: vec![engine],
        library_paths: Vec::new(),
        // The engine's `php_iconv_string` uses the system iconv, a separate
        // library on Apple targets (part of the C library on Linux).
        system_libraries: match target.platform {
            crate::codegen_support::platform::Platform::Linux => vec!["dl".to_string(), "pthread".to_string(), "m".to_string()],
            _ => vec!["iconv".to_string()],
        },
        frameworks: Vec::new(),
    });
    Ok(())
}
