//! Purpose:
//! `elephc scan`: the single analysis command. Runs the compiler pipeline end to end
//! through its analysis path — full type checker included, no codegen — and reports what
//! a full build needs (managed native packages, capability flags) plus the blockers the
//! pipeline proves, as findings with source sites.
//!
//! Called from:
//! - `crate::entry::run()` when the parsed command is `build` with [`cli::CliConfig::scan`].
//!
//! Key details:
//! - Scan DELEGATES to the pipeline: [`run`] activates scanner state and calls
//!   [`crate::pipeline::compile`]. Stages that cannot produce a program (entry parse,
//!   resolver fatal, unsupported target) keep the compiler's own `error[line:col]:` line
//!   and exit 1; the profile floor, the checker bundle and EIR-lowering refusals become
//!   findings, and [`finish`] prints the full report and exits 0/2 by `--fail-on`. The
//!   sweep is collected at the pre-prelude stage ([`collect_sweep`], called by the
//!   pipeline right after the autoload prelude probe), where the AST still holds only the
//!   user's code — the same stage the build consults for prelude decisions, so need
//!   detection cannot drift from build's own decisions.
//! - The pipeline's analysis terminal ([`finish`], called from the `check_only` branch)
//!   prints the report, optionally writes the JSON sidecar, and exits: 0 when nothing
//!   meets the threshold, 2 when findings meet `--fail-on`.
//! - A capability without a managed package is auto-linked by `build`, so it is not a
//!   finding; a capability served by a managed package is a `packages` finding. The floor
//!   uses [`push_profile_blocker`]; checker and lowering refusals become `blockers`
//!   findings, and the typed link plan contributes packages the sweep cannot see. Scan
//!   never claims more than the pipeline proved; `build` remains the artifact author of
//!   record.
//! - `check` is folded into this command (the `elephc check` token is removed from the
//!   CLI; the `--check` flag stays as a migration aid for process-level suites). The
//!   migration hint lives in `crate::cli::unknown_command_message`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::cli::CliConfig;
use crate::errors::CompileError;
use crate::span::Span;

mod destinations;
pub(crate) mod findings;
mod html;
mod options;
mod report;
mod stub_prepass;
mod stubs;
mod sweep;
#[cfg(test)]
mod tests;
mod types;
mod withholding;

use destinations::validate_report_destinations;
use findings::filter_declared_packages;
pub(crate) use findings::{
    collect_autoload_package_findings, collect_autoloaded_statements,
    collect_forced_packages, collect_resolved_package_findings, collect_sweep,
    drop_held_package_findings, native_manifest_path, native_manifest_suffix, push_blocker,
    push_required_packages, reconcile_packages, refresh_package_findings,
    refresh_stub_findings,
};
/// Test-only bridge to `filter_declared_packages` for real manifest/lock fixture suites.
#[cfg(test)]
pub(crate) fn filter_declared_packages_for_test(
    findings: &mut Vec<Finding>,
    declared: &crate::native_deps::DeclaredPackages,
    target: &str,
    entry: &str,
) {
    findings::filter_declared_packages(findings, declared, target, entry);
}
pub(crate) use types::{FailOn, Finding, Outcome, Remediation, Tier};
pub(crate) use withholding::{
    begin_recording_suppression, begin_source_load, drop_withheld, end_recording_suppression,
    end_source_load, record_broken_file, record_discovered_source, record_protected_source,
    record_held_include_target, session_active, strip_probe_held_statements,
};
use options::scan_build_options;
pub(crate) use options::shell_quote;

/// The live scan session, carried by the pipeline stages.
struct Active {
    entry: String,
    php: String,
    target: String,
    target_kind: crate::codegen::platform::Target,
    strict_php: bool,
    fail_on: FailOn,
    /// Whether the report itself gets glyphs, rules and help lines: stdout must be a
    /// terminal and `--quiet` must be off.
    interactive: bool,
    /// Whether completion/progress messages are suppressed by `--quiet`.
    quiet: bool,
    /// Shell-formatted options the scan was invoked with, repeated by the build command.
    build_options: Vec<String>,
    json: Option<String>,
    html: Option<String>,
    findings: Vec<Finding>,
    /// Package findings attributed to composer-autoloaded source, merged into both terminals.
    autoload_findings: Vec<Finding>,
    /// Project-manifest error deferred until the scan knows whether native packages are needed.
    manifest_error: Option<String>,
    /// Include-closure files that failed to parse: canonical path -> diagnostic.
    broken: Vec<(String, Span, String)>,
    /// Files withheld from analysis because a broken file sits in their include
    /// chain: canonical path -> the root broken file's display path.
    withheld: Vec<(String, String)>,
    /// Every spelling (resolved and canonical) of the broken and withheld paths, used
    /// to drop their statements wherever the resolver registered them.
    held_keys: Vec<String>,
    /// Source paths reached by include or autoload resolution, recorded as soon as they
    /// are resolved. Report destinations must never overwrite them even when loading
    /// the enclosing file fails later (for example a name-resolution error in an
    /// autoloaded file).
    discovered_sources: Vec<String>,
    /// Existing source paths reached by an include whose enclosing chain is already
    /// withheld: protected from report destinations without altering the analyzed closure.
    protected_sources: Vec<String>,
    /// Owner autoload file for each discovered source loaded inside its scope.
    discovered_owners: Vec<(String, String)>,
    /// Stack of autoload files currently loading, used to attribute discovered sources.
    load_stack: Vec<String>,
    /// Nesting depth of scanner-state recording suppression (autoload prelude probe).
    recording_suppression: usize,
    /// Broken and withheld source paths observed while suppressed, used to keep probe-only
    /// autoload findings out of detector results without contaminating the real session.
    suppressed_held_paths: Vec<String>,
}

impl Active {
    /// Builds the outcome for the renderer, given the pipeline's file counts. Findings
    /// are sorted deterministically here, so pipeline-collected (checker, floor) and
    /// sweep-collected findings land in one stable order.
    fn outcome(&self, files_total: usize, files_autoloaded: usize) -> Outcome {
        let tier_order =
            |tier: Tier| match tier {
                Tier::Blocking => 0u8,
                Tier::Unscannable => 1,
                Tier::Stub => 2,
                Tier::Package => 3,
            };
        let mut findings = self.findings.clone();
        // Withheld closure files: the broken file carries its diagnostic, the files
        // behind it name the root cause.
        for (path, span, message) in &self.broken {
            let prefix = types::failure_verb(message);
            findings.push(Finding {
                tier: Tier::Unscannable,
                site: if span.line > 0 { Some(*span) } else { None },
                symbol: path.clone(),
                message: format!("{prefix}: {message}"),
                remediation: Remediation::Manual {
                    hint: "fix the file so the closure can be analyzed".to_string(),
                },
                vendor_only: false,
            });
        }
        for (path, root) in &self.withheld {
            let root_identity = file_identity(Path::new(root));
            let verb = self
                .broken
                .iter()
                .find(|(broken_path, _, _)| {
                    file_identity(Path::new(broken_path)) == root_identity
                })
                .map(|(_, _, message)| types::failure_verb(message))
                .unwrap_or("failed to parse");
            findings.push(Finding {
                tier: Tier::Unscannable,
                site: None,
                symbol: path.clone(),
                message: format!("analysis withheld, because {root} {verb}"),
                remediation: Remediation::Manual {
                    hint: "fix the root file first; this file cannot be analyzed alone"
                        .to_string(),
                },
                vendor_only: false,
            });
        }
        findings.sort_by_cached_key(|finding| {
            (
                tier_order(finding.tier),
                finding.site.map(|span| (span.line, span.col)).unwrap_or((0, 0)),
                finding.symbol.clone(),
                finding.message.clone(),
            )
        });
        Outcome {
            entry: self.entry.clone(),
            files_total,
            files_autoloaded,
            files_withheld: self.unscannable_files(),
            php: self.php.clone(),
            target: self.target.clone(),
            strict_php: self.strict_php,
            fail_on: self.fail_on,
            build_options: self.build_options.clone(),
            findings,
        }
    }
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
/// Manifest discovery/parse error deferred by `entry` for scan mode until package need is known.
static PENDING_MANIFEST_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// Defers a project-manifest error for a scan; the terminal reports it only when a managed
/// package is actually required.
pub(crate) fn defer_manifest_error(message: String) {
    {
        let mut session = ACTIVE.lock().expect("scan session lock");
        if let Some(active) = session.as_mut() {
            active.manifest_error = Some(message);
            return;
        }
    }
    if let Ok(mut slot) = PENDING_MANIFEST_ERROR.lock() {
        *slot = Some(message);
    }
}

/// Whether a source path belongs to a broken or withheld file in the active scan.
pub(crate) fn path_is_held(path: &Path) -> bool {
    let session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_ref() else {
        return false;
    };
    active.is_held_path(&path.to_string_lossy())
}

/// Whether a diagnostic span points into a file withheld by the active scan.
pub(crate) fn span_is_held(span: Span) -> bool {
    let session = ACTIVE.lock().expect("scan session lock");
    session
        .as_ref()
        .is_some_and(|active| active.is_held_span(span))
}

/// Runs the scan command: activates the scanner state and lets the pipeline run its
/// analysis path. [`pipeline::compile`] either exits through [`finish`] or aborts with
/// its own fatal and exit 1, so this never returns on success.
pub(crate) fn run(mut config: CliConfig) -> i32 {
    if let Err(message) = validate_report_destinations(
        &config.filename,
        config.scan_json.as_deref(),
        config.scan_html.as_deref(),
        &[],
        &[],
        &[],
    ) {
        eprintln!("error: {message}");
        return 1;
    }
    let entry = config.filename.clone();
    let php = config.php_version.spelling().to_string();
    let target = config.target.to_string();
    // Glyphs, rules and help lines are a layout choice, not a color choice: a terminal
    // stdout keeps them even under NO_COLOR/TERM=dumb. Only piped stdout or --quiet is plain.
    let interactive = !config.quiet && console::Term::stdout().is_term();
    let mut session = ACTIVE.lock().expect("scan session lock");
    *session = Some(Active {
        entry,
        php,
        target,
        target_kind: config.target.clone(),
        strict_php: config.strict_php,
        fail_on: config.scan_fail_on,
        interactive,
        quiet: config.quiet,
        build_options: scan_build_options(&config),
        json: config.scan_json.clone(),
        html: config.scan_html.clone(),
        findings: Vec::new(),
        autoload_findings: Vec::new(),
        broken: Vec::new(),
        withheld: Vec::new(),
        held_keys: Vec::new(),
        discovered_sources: Vec::new(),
        protected_sources: Vec::new(),
        discovered_owners: Vec::new(),
        load_stack: Vec::new(),
        manifest_error: PENDING_MANIFEST_ERROR
            .lock()
            .ok()
            .and_then(|mut slot| slot.take()),
        recording_suppression: 0,
        suppressed_held_paths: Vec::new(),
    });
    drop(session);
    // Analysis-only: the artifact plan is skipped exactly as `--check` did it.
    config.check_only = true;
    crate::pipeline::compile(config);
    0
}

/// One filesystem identity: the device/inode pair for an existing file, so hardlinks and
/// symlink parents collapse, or the parent-canonical path for a destination that does not
/// exist yet.
#[derive(Hash, PartialEq, Eq)]
enum FileIdentity {
    #[cfg(unix)]
    Inode(u64, u64),
    Normalized(PathBuf),
}

/// Returns the physical identity used by the closure and destination checks.
fn file_identity(path: &Path) -> FileIdentity {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(metadata) = std::fs::metadata(path) {
            return FileIdentity::Inode(metadata.dev(), metadata.ino());
        }
    }
    FileIdentity::Normalized(crate::pipeline::artifact_io::normalized(path))
}

/// Counts the unique physical files in a scan closure: the entry, resolved includes and
/// Composer-autoloaded files, with an included-and-autoloaded file or a hardlink counted
/// once.
#[cfg(test)]
pub(crate) fn closure_len(entry: &str, included: &[PathBuf], autoloaded: &[PathBuf]) -> usize {
    closure_len_with_discovered(entry, included, autoloaded, &[])
}

/// Counts the closure including source paths discovered before a later autoload failure
/// discarded the loader's nested include list, deduplicated by physical identity.
fn closure_len_with_discovered(
    entry: &str,
    included: &[PathBuf],
    autoloaded: &[PathBuf],
    discovered: &[String],
) -> usize {
    let mut paths: HashSet<FileIdentity> = HashSet::new();
    paths.insert(file_identity(Path::new(entry)));
    for path in included.iter().chain(autoloaded) {
        paths.insert(file_identity(path));
    }
    for path in discovered {
        paths.insert(file_identity(Path::new(path)));
    }
    paths.len()
}

/// Counts the unique Composer-autoloaded files in the closure, excluding withheld files.
fn autoloaded_count(autoloaded: &[PathBuf], held_identities: &HashSet<FileIdentity>) -> usize {
    autoloaded
        .iter()
        .map(|path| file_identity(path))
        .filter(|identity| !held_identities.contains(identity))
        .collect::<HashSet<_>>()
        .len()
}

/// Counts the unique Composer-autoloaded files without withheld filtering (unit helper).
#[cfg(test)]
pub(crate) fn autoloaded_len(autoloaded: &[PathBuf]) -> usize {
    autoloaded_count(autoloaded, &HashSet::new())
}

/// Adds one blocker finding for the PHP profile floor: the remediation is the flag that
/// selects a compatible profile.
pub(crate) fn push_profile_blocker(error: &CompileError, required: &str) {
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    if active.is_held_span(error.span) {
        return;
    }
    active.findings.push(Finding {
        tier: Tier::Blocking,
        site: if error.span.line > 0 { Some(error.span) } else { None },
        symbol: "PHP profile".to_string(),
        message: error.message.clone(),
        remediation: Remediation::Flag {
            flag: format!("--php-version {required}"),
        },
        vendor_only: false,
    });
}

/// Adds one blocker finding for a backend refusal that carries no source span (EIR
/// validation), naming the function when the lowering retained it.
pub(crate) fn push_validation(symbol: String, message: String) {
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    active.findings.push(Finding {
        tier: Tier::Blocking,
        site: None,
        symbol,
        message,
        remediation: Remediation::Manual {
            hint: "the lowering rejected this shape; adjust the program".to_string(),
        },
        vendor_only: false,
    });
}

/// Hand-scoped drain used by the scanner: removes and returns every refusal collected
/// during the current run, in emission order.
pub(crate) fn drain_lowering_refusals() -> Vec<CompileError> {
    crate::ir_lower::drain_scan_refusals()
}

/// The analysis terminal called from the pipeline's `check_only` branch when a scan is
/// running: prints the report, writes the JSON sidecar when asked, and exits with the
/// `--fail-on` code.
pub(crate) fn finish(
    included: &[PathBuf],
    autoloaded: &[PathBuf],
) -> ! {
    let session = {
        let mut lock = ACTIVE.lock().expect("scan session lock");
        lock.take()
    };
    let Some(mut session) = session else {
        eprintln!("error: internal: the scan terminal ran without an active session");
        std::process::exit(1);
    };
    let mut known_sources = session.discovered_sources.clone();
    for (path, _, _) in &session.broken {
        known_sources.push(path.clone());
    }
    for (path, root) in &session.withheld {
        known_sources.push(path.clone());
        known_sources.push(root.clone());
    }
    let files_total = closure_len_with_discovered(
        &session.entry,
        included,
        autoloaded,
        &known_sources,
    );
    // A discovered source that never reached the loaded closure belonged to a file whose
    // load failed; it was read but discarded, so count and report it as withheld too, owned
    // by the autoload file that was loading when it was discovered.
    let loaded_identities: HashSet<FileIdentity> = std::iter::once(file_identity(Path::new(
        &session.entry,
    )))
    .chain(included.iter().map(|path| file_identity(path)))
    .chain(autoloaded.iter().map(|path| file_identity(path)))
    .collect();
    let broken_identities: HashSet<FileIdentity> = session
        .broken
        .iter()
        .map(|(path, _, _)| file_identity(Path::new(path)))
        .collect();
    let fallback_root = session
        .broken
        .first()
        .map(|(path, _, _)| path.clone())
        .unwrap_or_else(|| "a failed autoload".to_string());
    for discovered in session.discovered_sources.clone() {
        let identity = file_identity(Path::new(&discovered));
        let already_withheld = session
            .withheld
            .iter()
            .any(|(path, _)| file_identity(Path::new(path)) == identity);
        if !loaded_identities.contains(&identity)
            && !broken_identities.contains(&identity)
            && !already_withheld
        {
            let root = session
                .discovered_owners
                .iter()
                .find(|(path, _)| file_identity(Path::new(path)) == identity)
                .map(|(_, owner)| owner.clone())
                .unwrap_or_else(|| fallback_root.clone());
            session.withheld.push((discovered, root));
        }
    }
    // Vendor rows participate in declared-package filtering: a package reached only by
    // composer-autoloaded source must still be suppressed (or report its stale lock) when
    // the manifest already declares it, while forced `--with-*` rows keep their identity.
    let autoload_findings = std::mem::take(&mut session.autoload_findings);
    crate::scanner::findings::merge_vendor_package_findings(&mut session.findings, autoload_findings);
    // A malformed manifest only matters when the program actually needs a native
    // package; an unused project-health problem must not fail an advisory scan.
    let needs_native = session
        .findings
        .iter()
        .any(|finding| matches!(finding.remediation, Remediation::Package { .. }));
    if needs_native {
        if let Some(message) = session.manifest_error.take() {
            let message = if message.contains("native manifest") {
                message
            } else {
                format!("native manifest: {message}")
            };
            session.findings.push(Finding {
                tier: Tier::Package,
                site: None,
                symbol: "native manifest".to_string(),
                message,
                remediation: Remediation::Manual {
                    hint: "fix the native manifest; the build cannot resolve it".to_string(),
                },
                vendor_only: false,
            });
        } else {
            match crate::native_deps::declared_packages(Path::new(&session.entry), session.target_kind) {
                Ok(Some(declared)) => {
                    filter_declared_packages(
                        &mut session.findings,
                        &declared,
                        &session.target,
                        &session.entry,
                    );
                }
                Ok(None) => {}
                Err(message) => {
                    let message = if message.contains("native manifest") {
                        message
                    } else {
                        format!("native manifest: {message}")
                    };
                    session.findings.push(Finding {
                        tier: Tier::Package,
                        site: None,
                        symbol: "native manifest".to_string(),
                        message,
                        remediation: Remediation::Manual {
                            hint: "fix the native manifest; the build cannot resolve it".to_string(),
                        },
                        vendor_only: false,
                    })
                }
            }
        }
    }
    // Paths merely protected behind a withheld chain never entered the analyzed closure;
    // keep them out of closure counts while still refusing them as report destinations.
    let mut destination_sources = known_sources.clone();
    destination_sources.extend(session.protected_sources.iter().cloned());
    if let Err(message) = validate_report_destinations(
        &session.entry,
        session.json.as_deref(),
        session.html.as_deref(),
        included,
        autoloaded,
        &destination_sources,
    ) {
        eprintln!("error: {message}");
        std::process::exit(1);
    }
    // A broken nested include of an autoloaded file is registered in the autoload list
    // but was withheld, not analyzed: the coverage line must not count it.
    let held_identities: HashSet<FileIdentity> = session
        .broken
        .iter()
        .map(|(path, _, _)| file_identity(Path::new(path)))
        .chain(
            session
                .withheld
                .iter()
                .map(|(path, _)| file_identity(Path::new(path))),
        )
        .collect();
    let files_autoloaded = autoloaded_count(autoloaded, &held_identities);
    crate::scanner::findings::dedupe_forced_package_rows(&mut session.findings);
    let outcome = session.outcome(files_total, files_autoloaded);
    crate::progress::clear();
    // Stage every requested sidecar through the safe artifact writer (`O_EXCL` unique temp),
    // and publish only after both writes succeed, so a failed HTML write cannot leave a
    // JSON report claiming a clean exit for a process that exited 1.
    let mut json_stage: Option<PathBuf> = None;
    let mut html_stage: Option<PathBuf> = None;
    let cleanup = |json: &Option<PathBuf>, html: &Option<PathBuf>| {
        for path in [json, html].into_iter().flatten() {
            let _ = std::fs::remove_file(path);
        }
    };
    if let Some(path) = &session.json {
        let bytes = match report::json_bytes(&outcome) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("error: cannot write the scan report to '{path}': {error}");
                std::process::exit(1);
            }
        };
        match crate::pipeline::artifact_io::stage_artifact(Path::new(path), &bytes) {
            Ok(temporary) => json_stage = Some(temporary),
            Err(error) => {
                eprintln!("error: cannot write the scan report to '{path}': {error}");
                std::process::exit(1);
            }
        }
    }
    if let Some(path) = &session.html {
        let bytes = match html::html_bytes(&outcome) {
            Ok(bytes) => bytes,
            Err(error) => {
                cleanup(&json_stage, &html_stage);
                eprintln!("error: cannot write the scan page to '{path}': {error}");
                std::process::exit(1);
            }
        };
        match crate::pipeline::artifact_io::stage_artifact(Path::new(path), &bytes) {
            Ok(temporary) => html_stage = Some(temporary),
            Err(error) => {
                cleanup(&json_stage, &html_stage);
                eprintln!("error: cannot write the scan page to '{path}': {error}");
                std::process::exit(1);
            }
        }
    }
    if let (Some(target), Some(temporary)) = (&session.json, &json_stage) {
        if let Err(error) =
            crate::pipeline::artifact_io::publish_artifact(temporary, Path::new(target))
        {
            cleanup(&json_stage, &html_stage);
            eprintln!("error: cannot publish the scan report to '{target}': {error}");
            std::process::exit(1);
        }
    }
    // On a case-insensitive filesystem two spellings that were absent during the up-front
    // check can become one file after the first publish. Re-check before the second.
    if let (Some(json), Some(html)) = (&session.json, &session.html) {
        if crate::pipeline::artifact_io::same_file(Path::new(json), Path::new(html)) {
            let _ = std::fs::remove_file(json);
            cleanup(&None, &html_stage);
            eprintln!("error: --json and --html must use different paths");
            std::process::exit(1);
        }
    }
    if let (Some(target), Some(temporary)) = (&session.html, &html_stage) {
        if let Err(error) =
            crate::pipeline::artifact_io::publish_artifact(temporary, Path::new(target))
        {
            if let Some(json) = &session.json {
                let _ = std::fs::remove_file(json);
            }
            cleanup(&json_stage, &html_stage);
            eprintln!("error: cannot publish the scan page to '{target}': {error}");
            std::process::exit(1);
        }
    }
    if !session.quiet {
        if let Some(target) = &session.json {
            eprintln!("scan report written to {target}");
        }
        if let Some(target) = &session.html {
            eprintln!("scan page written to {target}");
        }
    }
    let text = report::render_text_styled(
        &outcome,
        session.interactive,
        session.fail_on,
        !session.quiet,
    );
    print!("{text}");
    std::process::exit(report::exit_code(&outcome, session.fail_on))
}
