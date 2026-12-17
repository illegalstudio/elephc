//! Purpose:
//! Materializes runtime/codegen outputs and performs native assembly and linking.
//!
//! Called from:
//! - `crate::pipeline::compile()` after EIR lowering and optimization.
//!
//! Key details:
//! - Assembly-only output returns before runtime-object preparation, native resolution, assembly, and linking.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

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
    /// Optional build-record draft; written after strip and before the success line.
    pub(super) record: Option<crate::attestation::record::RecordDraft>,
    /// Optional build-time signing key; the record is written first.
    pub(super) sign_key: Option<&'a crate::attestation::settings::SigningKeySource>,
    /// Optional build-time attestation output path.
    pub(super) sign_out: Option<&'a str>,
    /// Accept a build-time signing key more permissive than 0600.
    pub(super) sign_allow_insecure: bool,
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
    pub(super) emit_asm: bool,
    pub(super) timings: &'a mut CompileTimings,
}

/// What a stale-record probe or removal outcome forces the build to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordInvalidationAction {
    /// Nothing to report: the record is already gone.
    Ignore,
    /// Stop the build with this exit code before it can try to replace the record.
    Fail(i32),
    /// Keep building, warning that the surviving record may be stale.
    Warn,
}

/// Removes the default build record an earlier build left beside this artifact.
///
/// Only a regular file (the previous record) or a symbolic link planted at the record path
/// is invalidated; `remove_file` never follows the link, so its target survives, and the next
/// `attest sign` cannot read a previous build's record through it. Everything else — a
/// directory, a FIFO, a socket, a device node — is left untouched: a stray directory must not
/// break every build, and a special file at that name was not written by the compiler. A
/// regular file that cannot be removed exits 5 when this build writes a new record, and
/// otherwise warns that the old record is stale and must not be signed.
fn invalidate_previous_record(stale: &Path, emits_record: bool) {
    let outcome = match fs::symlink_metadata(stale) {
        Ok(metadata) if matches!(stale_record_entry(&metadata), StaleRecordEntry::Leave) => {
            return
        }
        Ok(_) => Ok(()),
        Err(error) => Err(error),
    }
    .and_then(|()| match fs::remove_file(stale) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    });
    report_record_invalidation_failure(stale, &outcome, emits_record);
}

/// What a rebuild does with one entry sitting at the default record path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StaleRecordEntry {
    /// A regular file or a symbolic link: remove the entry itself.
    Remove,
    /// A directory or any other special file: leave it alone.
    Leave,
}

/// Decides whether one existing entry at the default record path may be removed.
///
/// A regular file is a previous record, and a symbolic link is a link planted at the record
/// path; both are removed with `remove_file`, which never follows the link. A directory is not
/// a record and must not break every build. A FIFO, socket or device node is somebody else's
/// file: a plain rebuild that removed it would destroy a resource it never wrote, and opening
/// one can block or fail, so it is left in place.
fn stale_record_entry(metadata: &fs::Metadata) -> StaleRecordEntry {
    let file_type = metadata.file_type();
    if file_type.is_file() || file_type.is_symlink() {
        StaleRecordEntry::Remove
    } else {
        StaleRecordEntry::Leave
    }
}

/// Decides how one stale-record probe or removal outcome is handled.
///
/// `NotFound` is success either way: another process already removed the record. Every
/// other error stops a build that emits a record, because the later install would fail on
/// the file it could not invalidate, and only warns on a plain build, whose artifact is
/// still usable but whose leftover record must not be signed.
fn record_invalidation_action(
    outcome: &std::io::Result<()>,
    emits_record: bool,
) -> RecordInvalidationAction {
    match outcome {
        Ok(()) => RecordInvalidationAction::Ignore,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            RecordInvalidationAction::Ignore
        }
        Err(_) if emits_record => RecordInvalidationAction::Fail(crate::attestation::EXIT_USAGE),
        Err(_) => RecordInvalidationAction::Warn,
    }
}

/// Renders the plain-build warning for a stale record this build could not remove.
///
/// The label is passed in so the wording is independent of whether stderr is a terminal.
fn stale_record_warning(label: &str, stale: &Path, error: &std::io::Error) -> String {
    format!(
        "{label} the previous build record '{}' could not be removed: {error}; it may be stale, do not sign it",
        stale.display()
    )
}

/// Reports one failed stale-record invalidation with the exit code or warning it owns.
///
/// A build that emits a record cannot continue: it would leave the old record in place and
/// then fail to replace it. A plain build keeps going, but the surviving record is stale and
/// must not be signed, so the warning says exactly that.
fn report_record_invalidation_failure(
    stale: &Path,
    outcome: &std::io::Result<()>,
    emits_record: bool,
) {
    let Err(error) = outcome else {
        return;
    };
    crate::progress::clear();
    match record_invalidation_action(outcome, emits_record) {
        RecordInvalidationAction::Ignore => {}
        RecordInvalidationAction::Fail(code) => {
            eprintln!(
                "error: cannot invalidate the previous build record '{}': {error}",
                stale.display()
            );
            process::exit(code);
        }
        RecordInvalidationAction::Warn => {
            let label =
                crate::attestation::report::stderr_label(crate::attestation::report::Status::Warning);
            eprintln!("{}", stale_record_warning(label, stale, error));
        }
    }
}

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
pub(super) fn emit_and_link(inputs: BackendInputs<'_>) {
    let BackendInputs {
        repl_build,
        announce_success,
        filename,
        with_crates,
        ini_overrides,
        linked_php_surfaces,
        hosted_php_ext,
        mut ir_module,
        mut record,
        sign_key,
        sign_out,
        sign_allow_insecure,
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
        emit_asm,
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
                crate::progress::clear();
                eprintln!(
                    "Error: --instrument and --apm need a build key and {error}.\n  \
                     Set ELEPHC_PROBE_KEY to 64 hex characters to supply one."
                );
                process::exit(1);
            }
        };
        eprintln!("probe build fingerprint: {}", crate::probe_key::fingerprint(&key));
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
        ir_module.mbstring_startup = Some(crate::mbstring_startup::arguments(ini_overrides));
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
        eprintln!("{PHPEXT_CORE_RUNTIME_ONLY}");
        process::exit(1);
    }

    let requires_elephc_tls = planned_link_libraries
        .iter()
        .any(|library| library == "elephc_tls");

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
    ) {
        Ok(output) => output,
        Err(err) => {
            crate::progress::clear();
            eprintln!("EIR backend error: {}", err);
            process::exit(1);
        }
    };
    runtime_features.handler_state |= generated_user_asm.handler_state;
    runtime_features.object_clone |= generated_user_asm.object_clone;
    runtime_features.addcslashes |= generated_user_asm.addcslashes;
    let user_asm = if emit_debug_info {
        debug_info::inject_line_directives(&generated_user_asm.asm, filename, target.platform)
    } else {
        generated_user_asm.asm
    };
    let user_asm = if emit == Emit::Phpext {
        match crate::phpext::build::assembly(&user_asm, heap_size, target, runtime_features) {
            Ok(asm) => asm,
            Err(error) => { eprintln!("PHP extension error: {error}"); process::exit(1); }
        }
    } else { user_asm };
    timings.record_since("codegen", phase_started);

    crate::progress::phase("write-asm");
    let phase_started = Instant::now();
    if let Err(e) = crate::pipeline::artifact_io::write_artifact(&output_paths.asm, user_asm.as_bytes()) {
        crate::progress::clear();
        eprintln!("Error writing '{}': {}", output_paths.asm.display(), e);
        process::exit(1);
    }
    timings.record_since("write-asm", phase_started);

    if emit_source_map {
        crate::progress::phase("source-map");
        let phase_started = Instant::now();
        if let Err(err) =
            source_map::write_source_map(
                &user_asm,
                Path::new(filename),
                &output_paths.asm,
                &output_paths.source_map,
            )
        {
            crate::progress::clear();
            eprintln!("Source map error: {}", err);
            process::exit(1);
        }
        timings.record_since("source-map", phase_started);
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
        return;
    }

    if emit == Emit::Phpext {
        crate::progress::phase("php-extension-link");
        let phase_started = Instant::now();
        if let Err(error) = crate::phpext::build::link(&user_asm, exported_functions, exported_constants, exported_classes, target, &output_paths.bin) {
            crate::progress::clear();
            eprintln!("PHP extension error: {error}");
            process::exit(1);
        }
        timings.record_since("php-extension-link", phase_started);
        crate::progress::clear();
        timings.report();
        crate::progress::finish_ok(&format!("Compiled '{}' -> '{}'", filename, output_paths.bin.display()), timings.elapsed());
        return;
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
            crate::progress::clear();
            eprintln!("Runtime cache error: {}", err);
            process::exit(1);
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
    let mut resolved_native = match crate::native_deps::resolve_for_compilation(
        Path::new(filename),
        target,
        &native_requirements,
    ) {
        Ok(resolved) => resolved,
        Err(error) => {
            eprintln!("{error}");
            process::exit(1);
        }
    };
    if let Some(hosted) = hosted_php_ext {
        if let Err(error) = append_hosted_extensions(&mut resolved_native, hosted, target) {
            eprintln!("{error}");
            process::exit(1);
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

    // Capture every dependency digest before the link. `enrich_dependencies` compares the
    // inputs the linker reports using against this snapshot, so a cache update between the
    // link and the record can never make the record describe bytes that were not linked.
    let include_linked = !matches!(emit, Emit::Staticlib);
    let dependency_snapshot = if record.is_some() {
        let bridge_inputs = if include_linked {
            match crate::linker::resolve_archive_inputs(target, &link_plan, &forced_bridge_libs) {
                Ok(inputs) => inputs,
                Err(error) => {
                    crate::progress::clear();
                    eprintln!(
                        "error: cannot capture the dependency snapshot before the link: {error}"
                    );
                    process::exit(1);
                }
            }
        } else {
            Vec::new()
        };
        match crate::pipeline::build_record::snapshot_dependencies(
            &resolved_native,
            &bridge_inputs,
            &runtime_object.path,
            include_linked,
        ) {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                crate::progress::clear();
                eprintln!("error: {error}");
                process::exit(1);
            }
        }
    } else {
        None
    };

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
    linker::assemble(target, &output_paths.asm, &output_paths.obj);
    timings.record_since("assemble", phase_started);

    for (lib_name, flag_name) in linker::bridges_in(&planned_link_libraries) {
        let detail = if forced_bridge_libs.iter().any(|l| l == lib_name) {
            format!("{} (--with-{})", lib_name, flag_name)
        } else {
            format!("{} (auto-detected)", lib_name)
        };
        crate::progress::event("Linking", &detail);
    }

    // EVERY linked build replaces the artifact, so the previous default record must
    // not survive it — whether or not this build emits a new one. A plain rebuild
    // followed by `attest sign` would otherwise pair the fresh binary with the old
    // record, and records carry no artifact digest to detect the mismatch. Remove it
    // before the link: a failed build then leaves no sidecar rather than a fresh
    // binary beside a stale record that `attest` could otherwise sign.
    let stale = crate::attestation::record::record_path(&output_paths.bin);
    invalidate_previous_record(&stale, record.is_some());

    crate::progress::phase("link");
    let phase_started = Instant::now();
    let mut link_inputs: Vec<(PathBuf, Option<String>)> = Vec::new();
    if matches!(emit, Emit::Staticlib) {
        // The consuming project performs the final link and supplies bridge and
        // managed-native archives alongside this library.
        linker::archive(&output_paths.bin, &output_paths.obj, &runtime_object.path);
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
            Ok(inputs) => {
                if repl_build {
                    let path = output_paths.bin.with_extension("inputs.json");
                    let contents =
                        serde_json::to_vec(&inputs).expect("serializable linker inputs");
                    if let Err(error) = fs::write(&path, contents) {
                        eprintln!("Cannot record REPL dependencies: {error}");
                        process::exit(1);
                    }
                }
                link_inputs = inputs;
            }
            Err(error) => {
                eprintln!("Linker error: {error}");
                process::exit(1);
            }
        }
    }
    timings.record_since("link", phase_started);

    if let Some(draft) = record.as_mut() {
        let snapshot = dependency_snapshot.as_ref().expect(
            "every record build snapshots its dependency digests before the link",
        );
        if let Err(error) = crate::pipeline::build_record::enrich_dependencies(
            draft,
            &resolved_native,
            &link_inputs,
            &runtime_object.path,
            include_linked,
            snapshot,
        ) {
            crate::progress::clear();
            eprintln!("error: {error}");
            process::exit(1);
        }
    }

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
            crate::progress::clear();
            eprintln!("Error writing '{}': {}", header_path.display(), error);
            process::exit(1);
        }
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
            eprintln!("Warning: could not strip symbols ({error}); keeping the larger binary");
        }
    }
    if !keep_obj_for_debug {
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
            eprintln!("warning: could not write the build key {}: {err}", sidecar.display());
        } else if let Err(err) = restrict_to_owner(&sidecar) {
            // Not fatal — the key is still usable — but say it, because the
            // whole point of the file is that only its owner can read it.
            eprintln!(
                "warning: could not restrict {} to its owner: {err}",
                sidecar.display()
            );
        }
    }

    if let Some(record) = record.as_ref() {
        if let Err(error) = crate::attestation::record::write_record(record, &output_paths.bin) {
            crate::progress::clear();
            eprintln!("error: {error}");
            process::exit(1);
        }
    }

    if let Some(key) = sign_key {
        if record.is_none() {
            crate::progress::clear();
            eprintln!("error: --sign requires a build record");
            process::exit(1);
        }
        // The summary is printed on stdout while an interactive run may still be drawing a
        // progress spinner on stderr; clear it first so the two never interleave on a PTY.
        crate::progress::clear();
        let record_path = crate::attestation::record::record_path(&output_paths.bin);
        let binary = output_paths.bin.to_string_lossy();
        let record_path = record_path.to_string_lossy();
        let code = crate::attestation::attest::run(
            binary.as_ref(),
            record_path.as_ref(),
            key,
            sign_out,
            sign_allow_insecure,
        );
        if code != crate::attestation::EXIT_OK {
            process::exit(code);
        }
        eprintln!(
            "{} --sign signed the artifact during the build; \
             any later strip, codesign, notarization or installer change invalidates it. \
             Re-run `elephc attest sign` on the final bytes.",
            crate::attestation::report::stderr_label(crate::attestation::report::Status::Warning)
        );
    }

    crate::progress::clear();
    timings.report();
    if let Some(warning) = post_link_warning {
        eprintln!("{warning}");
    }
    if announce_success {
        crate::progress::finish_ok(
            &format!("Compiled '{}' -> '{}'", filename, output_paths.bin.display()),
            timings.elapsed(),
        );
    }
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
            version: None,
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
        version: None,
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

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the stale-record invalidation decision table: exit 5 when the build emits a
    //! record, a warning that keeps the build going otherwise, and silence for a record
    //! another process already removed. Also pins which entry kinds a rebuild may remove.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The decision and the warning wording are pure, so these tests do not need a
    //!   read-only parent directory (which would silently pass when the suite runs as root).
    //! - The special-file tests create a FIFO through libc and run on Unix only.

    use super::*;

    /// Returns a process-unique scratch directory for one invalidation test.
    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "elephc_backend_record_{}_{}",
            label,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch directory");
        dir
    }

    /// A regular file and a symlink are removable; a directory and a FIFO are not.
    #[cfg(unix)]
    #[test]
    fn only_regular_files_and_symlinks_are_removable() {
        use std::os::unix::fs::FileTypeExt as _;

        let dir = scratch("kinds");
        let regular = dir.join("regular.json");
        fs::write(&regular, b"{}").expect("write regular file");
        assert_eq!(
            stale_record_entry(&fs::symlink_metadata(&regular).expect("regular metadata")),
            StaleRecordEntry::Remove
        );

        let directory = dir.join("directory.json");
        fs::create_dir(&directory).expect("create directory");
        assert_eq!(
            stale_record_entry(&fs::symlink_metadata(&directory).expect("directory metadata")),
            StaleRecordEntry::Leave
        );

        let target = dir.join("target.txt");
        fs::write(&target, b"keep").expect("write link target");
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(&target, &link).expect("create symlink");
        assert_eq!(
            stale_record_entry(&fs::symlink_metadata(&link).expect("link metadata")),
            StaleRecordEntry::Remove
        );

        let fifo = dir.join("fifo.json");
        create_fifo(&fifo);
        assert!(
            fs::symlink_metadata(&fifo)
                .expect("fifo metadata")
                .file_type()
                .is_fifo()
        );
        assert_eq!(
            stale_record_entry(&fs::symlink_metadata(&fifo).expect("fifo metadata")),
            StaleRecordEntry::Leave
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// A plain rebuild leaves a FIFO sitting at the record path untouched.
    #[cfg(unix)]
    #[test]
    fn a_fifo_at_the_record_path_is_not_removed() {
        use std::os::unix::fs::FileTypeExt as _;

        let dir = scratch("fifo-survives");
        let fifo = dir.join("main.build.json");
        create_fifo(&fifo);
        invalidate_previous_record(&fifo, false);
        assert!(
            fs::symlink_metadata(&fifo)
                .expect("the FIFO must survive a plain rebuild")
                .file_type()
                .is_fifo()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Creates a FIFO at `path` through libc, for the special-file tests.
    #[cfg(unix)]
    fn create_fifo(path: &Path) {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt as _;

        let raw = CString::new(path.as_os_str().as_bytes()).expect("no interior NUL");
        // SAFETY: `raw` is a valid NUL-terminated filesystem path; `mkfifo` reads it and
        // creates the FIFO entry at that path.
        let created = unsafe { libc::mkfifo(raw.as_ptr(), 0o600) };
        assert_eq!(
            created,
            0,
            "mkfifo failed: {}",
            std::io::Error::last_os_error()
        );
    }

    /// A failed removal stops a build that emits a record with exit 5.
    #[test]
    fn a_record_build_exits_usage_when_the_stale_record_cannot_be_removed() {
        let outcome = Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(
            record_invalidation_action(&outcome, true),
            RecordInvalidationAction::Fail(crate::attestation::EXIT_USAGE)
        );
    }

    /// A failed removal only warns on a plain build, which keeps going.
    #[test]
    fn a_plain_build_warns_when_the_stale_record_cannot_be_removed() {
        let outcome = Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(
            record_invalidation_action(&outcome, false),
            RecordInvalidationAction::Warn
        );
    }

    /// A record another process already removed is success, never a failure.
    #[test]
    fn a_missing_stale_record_is_ignored_for_both_build_kinds() {
        let outcome = Err(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert_eq!(
            record_invalidation_action(&outcome, true),
            RecordInvalidationAction::Ignore
        );
        assert_eq!(
            record_invalidation_action(&outcome, false),
            RecordInvalidationAction::Ignore
        );
        assert_eq!(
            record_invalidation_action(&Ok(()), true),
            RecordInvalidationAction::Ignore
        );
    }

    /// The plain-build warning names the record, the error, and the stale-record duty.
    #[test]
    fn the_plain_build_warning_says_the_record_may_be_stale() {
        let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let warning = stale_record_warning(
            "WARN",
            Path::new("/tmp/project/app.build.json"),
            &error,
        );
        assert!(warning.starts_with("WARN "), "{warning}");
        assert!(warning.contains("/tmp/project/app.build.json"), "{warning}");
        assert!(warning.contains("could not be removed"), "{warning}");
        assert!(warning.contains(&error.to_string()), "{warning}");
        assert!(warning.contains("it may be stale, do not sign it"), "{warning}");
    }
}
