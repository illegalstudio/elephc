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
use crate::parser::ast::StmtKind;
use crate::parser::ast::Stmt;
use crate::span::Span;

mod html;
mod report;
mod stubs;
mod sweep;
#[cfg(test)]
mod tests;

/// Severity tiers a scan finding can take, ordered by how much they gate a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tier {
    /// A full build is proven to fail (PHP profile floor today; checker refusals keep
    /// the pipeline's own exit 1).
    Blocking,
    /// A file could not be analyzed because another file broke first.
    Unscannable,
    /// The construct compiles and throws at run time (runtime stub surfaces).
    Stub,
    /// A build prerequisite: a managed native package the project must declare.
    Package,
}

impl Tier {
    /// Diagnostic kind for the `kind[site]: message` report grammar.
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Tier::Blocking => "error",
            Tier::Unscannable => "blocked",
            Tier::Stub => "stub",
            Tier::Package => "package",
        }
    }
}

/// The lowest tier `--fail-on` treats as a failure exit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FailOn {
    /// Only proven blockers fail the scan.
    #[default]
    Blocking,
    /// Blockers and runtime stubs fail the scan.
    Stub,
    /// Any finding fails the scan.
    Advisory,
}

impl FailOn {
    /// Parses the `--fail-on` value.
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "blocking" => Ok(Self::Blocking),
            "stub" => Ok(Self::Stub),
            "advisory" => Ok(Self::Advisory),
            other => Err(format!(
                "invalid --fail-on '{other}' (expected blocking|stub|advisory)"
            )),
        }
    }

    /// Whether one finding's tier meets or exceeds the threshold.
    pub(crate) fn fails(self, tier: Tier) -> bool {
        match self {
            FailOn::Blocking => matches!(tier, Tier::Blocking | Tier::Unscannable),
            FailOn::Stub => !matches!(tier, Tier::Package),
            FailOn::Advisory => true,
        }
    }
}

/// One remediation a finding names.
#[derive(Clone, Debug)]
pub(crate) enum Remediation {
    /// Declare the managed native package before building.
    Package {
        /// Managed package names, in the order `elephc native add` takes them.
        packages: Vec<&'static str>,
        /// The `--with-` flag that would force the same capability, when one exists.
        flag: Option<&'static str>,
    },
    /// Pass a capability flag; the surface is not statically detectable.
    Flag {
        /// The spelling the CLI accepts, e.g. `--with-regex`.
        flag: String,
    },
    /// No flag fixes it: the user code carries the refusal, so the report prints a
    /// manual hint instead.
    Manual {
        /// The hint text printed after `help:`.
        hint: String,
    },
}

impl Remediation {
    /// The capability flag the remediation names, when it carries one.
    pub(crate) fn flag(&self) -> Option<&str> {
        match self {
            Remediation::Package { flag, .. } => flag.as_deref(),
            Remediation::Flag { flag } => Some(flag.as_str()),
            Remediation::Manual { .. } => None,
        }
    }
}

/// One scan finding: what was used, where, and what to do about it.
#[derive(Clone, Debug)]
pub(crate) struct Finding {
    /// Severity tier.
    pub tier: Tier,
    /// Source position of the best-attributed use; `None` for needs the entry file
    /// does not itself spell (composer-autoloaded vendor source).
    pub site: Option<Span>,
    /// The symbol or surface that triggered the finding, spelled as PHP writes it.
    pub symbol: String,
    /// The requirement, phrased to complete a `kind[site]:` diagnostic sentence.
    pub message: String,
    /// What makes the build succeed.
    pub remediation: Remediation,
    /// Whether the use was reached only through composer-autoloaded source; the report
    /// labels such site-less findings `autoload` instead of naming the entry file.
    pub vendor_only: bool,
}

/// The full scan result handed to the renderers.
pub(crate) struct Outcome {
    /// The entry file scanned.
    pub entry: String,
    /// File closure count: the entry, every resolved include and every Composer-autoloaded
    /// file, healthy or not.
    pub files_total: usize,
    /// Subset of the closure loaded by the Composer autoload pass.
    pub files_autoloaded: usize,
    /// Unscannable files: broken includes and withheld include-chain ancestors,
    /// deduplicated by canonical path.
    pub files_withheld: usize,
    /// The PHP compatibility profile the sweep assumed.
    pub php: String,
    /// The compile target the advisories assume.
    pub target: String,
    /// Whether the analysis ran under `--strict-php`.
    pub strict_php: bool,
    /// The `--fail-on` threshold the reported exit reflects.
    pub fail_on: FailOn,
    /// Every finding, sorted deterministically.
    pub findings: Vec<Finding>,
}

/// The live scan session, carried by the pipeline stages.
struct Active {
    entry: String,
    php: String,
    target: String,
    strict_php: bool,
    fail_on: FailOn,
    /// Whether the report itself gets glyphs, rules and help lines: stdout must be a
    /// terminal, colors must be enabled, and `--quiet` must be off.
    interactive: bool,
    json: Option<String>,
    html: Option<String>,
    findings: Vec<Finding>,
    /// Include-closure files that failed to parse: canonical path -> diagnostic.
    broken: Vec<(String, Span, String)>,
    /// Files withheld from analysis because a broken file sits in their include
    /// chain: canonical path -> the root broken file's display path.
    withheld: Vec<(String, String)>,
    /// Every spelling (resolved and canonical) of the broken and withheld paths, used
    /// to drop their statements wherever the resolver registered them.
    held_keys: Vec<String>,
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
            findings.push(Finding {
                tier: Tier::Unscannable,
                site: if span.line > 0 { Some(*span) } else { None },
                symbol: path.clone(),
                message: format!("failed to parse: {message}"),
                remediation: Remediation::Manual {
                    hint: "fix the file so the closure can be analyzed".to_string(),
                },
                vendor_only: false,
            });
        }
        for (path, root) in &self.withheld {
            findings.push(Finding {
                tier: Tier::Unscannable,
                site: None,
                symbol: path.clone(),
                message: format!("analysis withheld, because {root} failed to parse"),
                remediation: Remediation::Manual {
                    hint: "fix the root file first; this file cannot be analyzed alone"
                        .to_string(),
                },
                vendor_only: false,
            });
        }
        findings.sort_by(|left, right| {
            (
                tier_order(left.tier),
                left.site.map(|span| (span.line, span.col)).unwrap_or((0, 0)),
                left.symbol.clone(),
                left.message.clone(),
            )
                .cmp(&(
                    tier_order(right.tier),
                    right.site.map(|span| (span.line, span.col)).unwrap_or((0, 0)),
                    right.symbol.clone(),
                    right.message.clone(),
                ))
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
            findings,
        }
    }
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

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
        strict_php: config.strict_php,
        fail_on: config.scan_fail_on,
        interactive,
        json: config.scan_json.clone(),
        html: config.scan_html.clone(),
        findings: Vec::new(),
        broken: Vec::new(),
        withheld: Vec::new(),
        held_keys: Vec::new(),
    });
    drop(session);
    // Analysis-only: the artifact plan is skipped exactly as `--check` did it.
    config.check_only = true;
    crate::pipeline::compile(config);
    0
}

/// Collects the catalog sweep over the pre-prelude program, from the pipeline right
/// after the autoload prelude probe.
pub(crate) fn collect_sweep(
    program: &[Stmt],
    autoloaded: &crate::autoload::prelude_probe::AutoloadedPreludes,
) {
    let findings = sweep::sweep(program, autoloaded);
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    active.findings.extend(findings);
}

/// Adds the managed packages a forced `--with-*` flag activates, using the same
/// force-runtime-features and bridge tables the capability report uses.
pub(crate) fn collect_forced_packages(forced: &HashSet<String>) {
    for flag in forced {
        let packages = crate::cli::native_packages_for_flag(flag);
        if !packages.is_empty() {
            push_required_packages(&packages, &format!("--with-{flag}"));
        }
    }
}

/// Adds one package finding per linked package the typed program requires. A package the
/// sweep already attributed is left alone; the sweep's site is better than a generic row.
pub(crate) fn push_required_packages(packages: &[&'static str], symbol: &str) {
    if packages.is_empty() {
        return;
    }
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    for package in packages {
        let known = active.findings.iter().any(|finding| match &finding.remediation {
            Remediation::Package { packages, .. } => packages.iter().any(|known| known == package),
            Remediation::Flag { .. } | Remediation::Manual { .. } => false,
        });
        if known {
            continue;
        }
        active.findings.push(Finding {
            tier: Tier::Package,
            site: None,
            symbol: symbol.to_string(),
            message: format!("the build links the managed package(s): {package}"),
            remediation: Remediation::Package {
                packages: vec![*package],
                flag: None,
            },
            vendor_only: false,
        });
    }
}

/// Adds one blocker finding from a pipeline refusal (the PHP profile floor, or one
/// checker refusal of the bundled set).
pub(crate) fn push_blocker(error: &CompileError, symbol: &str) {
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
        symbol: symbol.to_string(),
        message: error.message.clone(),
        remediation: Remediation::Manual {
            hint: "fix the reported refusal; the scan continues with the remaining findings"
                .to_string(),
        },
        vendor_only: false,
    });
}

/// Removes packages the manifest already declares, and turns a declared-but-stale lock
/// into the one command that repairs it instead of another `native add`.
fn filter_declared_packages(
    findings: &mut Vec<Finding>,
    declared: &crate::native_deps::DeclaredPackages,
    target: &str,
) {
    let mut stale = false;
    findings.retain_mut(|finding| {
        let Remediation::Package { packages, .. } = &mut finding.remediation else {
            return true;
        };
        let before = packages.len();
        packages.retain(|package| !declared.packages.contains(*package));
        if packages.len() != before && !declared.lock_fresh {
            stale = true;
        }
        if packages.is_empty() {
            return false;
        }
        finding.message = format!(
            "{} requires the managed package(s): {}",
            finding.symbol,
            packages.join(", ")
        );
        true
    });
    if stale {
        findings.push(Finding {
            tier: Tier::Package,
            site: None,
            symbol: "native lock".to_string(),
            message: "the manifest declares native packages but its lock is stale".to_string(),
            remediation: Remediation::Manual {
                hint: format!("run `elephc native install --target {target}`"),
            },
            vendor_only: false,
        });
    }
}

/// Rejects report destinations that would overwrite the entry, an included/autoloaded
/// source, or each other. Canonical paths make symlinks and relative spellings compare.
fn validate_report_destinations(
    entry: &str,
    json: Option<&str>,
    html: Option<&str>,
    included: &[PathBuf],
    autoloaded: &[PathBuf],
) -> Result<(), String> {
    let json_path = match json {
        Some(path) if path.is_empty() => return Err("--json needs a file path".to_string()),
        Some(path) => Some(normalized_path(Path::new(path))),
        None => None,
    };
    let html_path = match html {
        Some(path) if path.is_empty() => return Err("--html needs a file path".to_string()),
        Some(path) => Some(normalized_path(Path::new(path))),
        None => None,
    };
    if json_path.is_some() && json_path == html_path {
        return Err("--json and --html must use different paths".to_string());
    }
    let mut protected = vec![normalized_path(Path::new(entry))];
    protected.extend(included.iter().map(|path| normalized_path(path)));
    protected.extend(autoloaded.iter().map(|path| normalized_path(path)));
    for (flag, path) in [("--json", &json_path), ("--html", &html_path)] {
        if let Some(path) = path {
            if protected.contains(path) {
                return Err(format!("{flag} would overwrite a source file"));
            }
        }
    }
    Ok(())
}

/// Absolute identity of a path; canonicalize when it exists, otherwise make it absolute.
fn normalized_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
}

/// Whether a scan session is running: resolver hooks gate their scan-only behavior on
/// this answer so a build behaves exactly as before.
pub(crate) fn session_active() -> bool {
    ACTIVE.lock().map(|guard| guard.is_some()).unwrap_or(false)
}

/// Records an included file that failed to parse, plus every file on the include
/// chain above it (the path from the entry to the broken file) as withheld from
/// analysis. Called from the resolver's include processing in scan mode.
pub(crate) fn record_broken_file(path: &std::path::Path, error: &CompileError, chain: &[std::path::PathBuf]) {
    let mut session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_mut() else {
        return;
    };
    let display = path.display().to_string();
    let canonical = path
        .canonicalize()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| display.clone());
    // The broken row is recorded once, but every parse failure still contributes its
    // ancestor chain: a later independent subtree that includes the same broken file
    // must name its own chain as withheld.
    if !active
        .broken
        .iter()
        .any(|(path, _, _)| *path == display)
    {
        let diagnostic = error.message.clone();
        active.broken.push((display.clone(), error.span, diagnostic));
    }
    for key in [&display, &canonical] {
        if !active.held_keys.contains(key) {
            active.held_keys.push(key.clone());
        }
    }
    for ancestor in chain {
        let ancestor_display = ancestor.display().to_string();
        let ancestor_canonical = ancestor
            .canonicalize()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|_| ancestor_display.clone());
        for key in [&ancestor_display, &ancestor_canonical] {
            if !active.held_keys.contains(key) {
                active.held_keys.push(key.clone());
            }
        }
        if active
            .broken
            .iter()
            .any(|(path, _, _)| *path == ancestor_display)
        {
            continue;
        }
        if active.withheld.iter().any(|(path, _)| *path == ancestor_display) {
            continue;
        }
        active.withheld.push((ancestor_display, display.clone()));
    }
}

/// Removes executable statements from withheld closure files, so the checker does not
/// refuse names the broken include owned. Parsed ancestors keep their DECLARATIONS: a healthy
/// file calling one must still resolve. Their bodies are checked and any blocker whose span
/// belongs to a withheld file is filtered by [`push_blocker`].
pub(crate) fn drop_withheld(program: &mut Vec<Stmt>) {
    let session = ACTIVE.lock().expect("scan session lock");
    let Some(active) = session.as_ref() else {
        return;
    };
    if active.held_keys.is_empty() {
        return;
    }
    drop_held_statements(program, active);
}

/// Recursively drops withheld executable statements while keeping source declarations and
/// structural wrappers (include guards, namespace blocks and synthetic groups).
fn drop_held_statements(statements: &mut Vec<Stmt>, active: &Active) {
    statements.retain_mut(|statement| {
        let held = statement
            .span
            .source_path()
            .is_some_and(|path| active.is_held_path(&path));
        if held && !is_declaration(&statement.kind) && !is_structural(&statement.kind) {
            return false;
        }
        match &mut statement.kind {
            StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body) => drop_held_statements(body, active),
            _ => {}
        }
        true
    });
}

/// Whether a statement declares a symbol a healthy file may still reference.
fn is_declaration(kind: &StmtKind) -> bool {
    matches!(
        kind,
        StmtKind::FunctionDecl { .. }
            | StmtKind::FunctionVariantGroup { .. }
            | StmtKind::FunctionVariantMark { .. }
            | StmtKind::ConstDecl { .. }
            | StmtKind::ClassDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::PackedClassDecl { .. }
            | StmtKind::InterfaceDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::ExternFunctionDecl { .. }
    )
}

/// Whether a statement only carries other statements and must be traversed even when its
/// borrowed span points at a withheld file.
fn is_structural(kind: &StmtKind) -> bool {
    matches!(
        kind,
        StmtKind::IncludeOnceGuard { .. }
            | StmtKind::NamespaceBlock { .. }
            | StmtKind::Synthetic(_)
    )
}

impl Active {
    /// Whether a source path belongs to a broken or withheld file. Canonicalizing the
    /// span spelling makes `lib/a.php`, `./lib/a.php` and the resolver's absolute path agree.
    fn is_held_path(&self, path: &str) -> bool {
        if self.held_keys.iter().any(|key| key == path) {
            return true;
        }
        std::fs::canonicalize(path)
            .ok()
            .is_some_and(|canonical| {
                let canonical = canonical.display().to_string();
                self.held_keys.iter().any(|key| key == &canonical)
            })
    }

    /// Whether one diagnostic span points into a withheld file.
    fn is_held_span(&self, span: crate::span::Span) -> bool {
        span.source_path()
            .is_some_and(|path| self.is_held_path(&path))
    }

    /// Counts the distinct unscannable files by canonical path, so a file that is both
    /// broken and an ancestor of another broken file is counted once.
    fn unscannable_files(&self) -> usize {
        let mut files: HashSet<std::path::PathBuf> = HashSet::new();
        for (path, _, _) in &self.broken {
            files.insert(canonical_source_path(path));
        }
        for (path, _) in &self.withheld {
            files.insert(canonical_source_path(path));
        }
        files.len()
    }
}

/// Canonical identity of a source path for counting and withholding checks.
fn canonical_source_path(path: &str) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| std::path::PathBuf::from(path))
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
    files_total: usize,
    files_autoloaded: usize,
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
    if let Some(declared) = crate::native_deps::declared_packages(Path::new(&session.entry)) {
        filter_declared_packages(&mut session.findings, &declared, &session.target);
    }
    if let Err(message) = validate_report_destinations(
        &session.entry,
        session.json.as_deref(),
        session.html.as_deref(),
        included,
        autoloaded,
    ) {
        eprintln!("error: {message}");
        std::process::exit(1);
    }
    let outcome = session.outcome(files_total, files_autoloaded);
    crate::progress::clear();
    report::print_text(&outcome, session.fail_on, session.interactive);
    if let Some(path) = &session.json {
        if let Err(error) = report::write_json(&outcome, path) {
            eprintln!("error: cannot write the scan report to '{path}': {error}");
            std::process::exit(1);
        }
        eprintln!("scan report written to {path}");
    }
    if let Some(path) = &session.html {
        if let Err(error) = html::write_html(&outcome, path) {
            eprintln!("error: cannot write the scan page to '{path}': {error}");
            std::process::exit(1);
        }
        eprintln!("scan page written to {path}");
    }
    std::process::exit(report::exit_code(&outcome, session.fail_on))
}
