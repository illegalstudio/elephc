//! Purpose:
//! Reads the monitoring tables of the project's `elephc.toml` — `[monitoring]`, `[apm]`,
//! `[budgets]` and their per-entry overrides under `[entry."<path>"]` — so a project states
//! once how its builds are monitored and what `elephc monitor` holds them to, instead of
//! repeating `--with-monitoring`, `--with-apm`, `--apm-collector`, `--apm-transaction` and
//! `--assert` on every command.
//!
//! Called from:
//! - `main` on the compile path (`apply_to_build`), right after the command line is parsed,
//!   as `[ini]` is (`crate::project_ini`): argument parsing itself reads no project file.
//! - `crate::monitor::load_assert_file`, for `[budgets]`.
//!
//! Key details:
//! - The manifest is the one native dependencies and `[ini]` use, found the same way: the
//!   nearest `elephc.toml` walking up from the entry file's directory.
//! - THE COMMAND LINE WINS. A setting the build was given on the command line is kept, and the
//!   manifest only fills what the command line left unset.
//! - An unknown key is refused: a misspelt `exlude` must not silently stop excluding anything.
//! - `[entry."bin/console".apm]` (or `.monitoring`) replaces, key by key, the top-level table
//!   for the build whose entry file is that path, relative to the manifest's directory: one
//!   project, one manifest, a web front and a console monitored differently. A path that names
//!   no file is warned about on every build, so a typo does not silently drop its settings.
//! - `enabled = false` wins over the keys that otherwise imply `enabled` (`functions`,
//!   `collector`, `transactions`): an entry or a project can switch monitoring off without
//!   deleting its settings.
//! - `[budgets] rules` take the `--assert` syntax, one rule per string; ` # text` after a rule
//!   is its label, as in the `.elephc` file this table replaces.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// `[monitoring]`: the profiler a build embeds.
#[derive(Debug, Default, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MonitoringTable {
    /// `true` embeds the profiler in every function (`--instrument`).
    pub enabled: Option<bool>,
    /// Only these functions (`--instrument=a,b`); implies `enabled` unless it is `false`.
    pub functions: Option<Vec<String>>,
}

/// `[apm]`: transaction monitoring.
#[derive(Debug, Default, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ApmTable {
    /// `true` counts transactions (`--apm`).
    pub enabled: Option<bool>,
    /// Where the program sends its counters (`--apm-collector`); implies `enabled` unless it
    /// is `false`.
    pub collector: Option<String>,
    /// Named transactions (`--apm-transaction`); implies `enabled` unless it is `false`.
    pub transactions: Option<Vec<String>>,
    /// Route and command patterns counted, and only them.
    pub include: Option<Vec<String>>,
    /// Route and command patterns never counted, within what `include` lets in.
    pub exclude: Option<Vec<String>>,
}

/// `[entry."<path>"]`: one entry file's overrides.
#[derive(Debug, Default, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct EntryTable {
    monitoring: Option<MonitoringTable>,
    apm: Option<ApmTable>,
}

/// `[budgets]`: what `elephc monitor` checks a run against.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct BudgetsTable {
    rules: Vec<String>,
}

/// What a project's manifest says about monitoring.
#[derive(Debug, Default, PartialEq)]
pub struct ProjectMonitoring {
    pub monitoring: MonitoringTable,
    pub apm: ApmTable,
    /// The `[budgets]` rules as `(spec, label)`, `None` without the table.
    pub budgets: Option<Vec<(String, Option<String>)>>,
    entries: Vec<(String, EntryTable)>,
}

/// The manifest found for a source, and what it says.
pub struct Found {
    /// The `elephc.toml` read.
    pub manifest: PathBuf,
    /// Its directory, which `[entry."<path>"]` paths are relative to.
    pub root: PathBuf,
    /// Its monitoring tables.
    pub settings: ProjectMonitoring,
}

/// Parses the monitoring tables of one manifest's text; the manifest's other tables (native
/// dependencies, `[ini]`) are another reader's.
pub fn parse(text: &str) -> Result<ProjectMonitoring, String> {
    let document: toml::Table = toml::from_str(text).map_err(|error| format!("invalid TOML: {error}"))?;
    let mut settings = ProjectMonitoring::default();
    if let Some(value) = document.get("monitoring") {
        settings.monitoring = value.clone().try_into().map_err(|error| format!("[monitoring]: {error}"))?;
    }
    if let Some(value) = document.get("apm") {
        settings.apm = value.clone().try_into().map_err(|error| format!("[apm]: {error}"))?;
        check_patterns(&settings.apm, "[apm]")?;
    }
    if let Some(value) = document.get("budgets") {
        let table: BudgetsTable = value.clone().try_into().map_err(|error| format!("[budgets]: {error}"))?;
        settings.budgets = Some(table.rules.iter().flat_map(|rule| crate::monitor::parse_assert_file(rule)).collect());
    }
    if let Some(value) = document.get("entry") {
        let entries = value.as_table().ok_or("`entry` must be a table of entry files")?;
        for (path, table) in entries {
            let table: EntryTable =
                table.clone().try_into().map_err(|error| format!("[entry.\"{path}\"]: {error}"))?;
            if let Some(apm) = &table.apm {
                check_patterns(apm, &format!("[entry.\"{path}\".apm]"))?;
            }
            settings.entries.push((path.clone(), table));
        }
    }
    Ok(settings)
}

/// Refuses an empty pattern, or one holding a control character: a label never holds one,
/// and the probe reads the patterns one per line.
fn check_patterns(apm: &ApmTable, table: &str) -> Result<(), String> {
    for (key, patterns) in [("include", &apm.include), ("exclude", &apm.exclude)] {
        for pattern in patterns.iter().flatten() {
            if pattern.is_empty() || pattern.chars().any(char::is_control) {
                return Err(format!("{table} {key}: `{}` is not a route or command pattern", pattern.escape_debug()));
            }
        }
    }
    Ok(())
}

impl ProjectMonitoring {
    /// The `[monitoring]` and `[apm]` settings for the build whose entry file is `entry`: the
    /// top-level tables, with the keys of a matching `[entry."<path>"]` (relative to `root`)
    /// replacing theirs. Also returns a warning for each `[entry."<path>"]` whose path names no
    /// file: a mistyped path matches no build, and its settings would otherwise be dropped with
    /// nothing said.
    pub fn for_entry(&self, root: &Path, entry: &Path) -> (MonitoringTable, ApmTable, Vec<String>) {
        let mut monitoring = self.monitoring.clone();
        let mut apm = self.apm.clone();
        let entry = entry.canonicalize().ok();
        let mut matched = false;
        let mut missing = Vec::new();
        for (path, table) in &self.entries {
            // A directory names no entry file either: `[entry."bin"]` matches no build.
            let Some(file) = root.join(path).canonicalize().ok().filter(|file| file.is_file()) else {
                missing.push(path);
                continue;
            };
            if entry.as_deref() != Some(file.as_path()) {
                continue;
            }
            matched = true;
            if let Some(over) = &table.monitoring {
                monitoring.enabled = over.enabled.or(monitoring.enabled);
                monitoring.functions = over.functions.clone().or(monitoring.functions);
            }
            if let Some(over) = &table.apm {
                apm.enabled = over.enabled.or(apm.enabled);
                apm.collector = over.collector.clone().or(apm.collector);
                apm.transactions = over.transactions.clone().or(apm.transactions);
                apm.include = over.include.clone().or(apm.include);
                apm.exclude = over.exclude.clone().or(apm.exclude);
            }
        }
        let fallback = if matched { "" } else { "; this build uses the top-level [monitoring] and [apm]" };
        let warnings = missing
            .into_iter()
            .map(|path| {
                format!(
                    "[entry.\"{path}\"] names no file under {}, so it applies to no build{fallback}",
                    root.display()
                )
            })
            .collect();
        (monitoring, apm, warnings)
    }
}

/// The nearest `elephc.toml` above `source`, read, or `None` when there is none.
///
/// A source whose directory cannot be resolved has no project, as for `[ini]`; every other
/// failure — an unreadable or invalid manifest — is reported, since building without the
/// project's monitoring settings and no word said would ship a binary nobody can watch.
pub fn discover(source: &Path) -> Result<Option<Found>, String> {
    let directory = source.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if std::fs::canonicalize(directory).is_err() {
        return Ok(None);
    }
    let Some(project) = elephc_core::native_deps::project::discover_for_source(source).map_err(|error| error.to_string())? else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&project.manifest)
        .map_err(|error| format!("cannot read {}: {error}", project.manifest.display()))?;
    let settings = parse(&text).map_err(|message| format!("{}: {message}", project.manifest.display()))?;
    Ok(Some(Found { manifest: project.manifest, root: project.root, settings }))
}

/// Fills what the build's command line left unset from the project's `[monitoring]` and
/// `[apm]` tables, and returns the notes saying what the manifest turned on.
///
/// A setting the command line gave is kept. A library cannot carry the profiler (it has no
/// `main` to initialize it) and a PHP extension cannot count its own transactions (PHP does):
/// a manifest asking for either is skipped for that build with a note, not an error, since the
/// The longest build label a build carries; a longer one is cut.
const BUILD_LABEL_MAX: usize = 80;

/// The identity a probe build carries in its snapshots, `<unix seconds> <label>`, which a
/// collector marks as a deploy the first time a service serves it.
///
/// The time is when the build was made (`SOURCE_DATE_EPOCH` when set, as reproducible builds
/// pin it). The label is `ELEPHC_BUILD_ID` when set — a release name a deploy pipeline
/// knows — otherwise the short commit of the git checkout holding `entry`, otherwise empty.
pub fn build_identity(entry: &Path) -> String {
    let seconds = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs())
        });
    let label = std::env::var("ELEPHC_BUILD_ID")
        .ok()
        .or_else(|| git_commit(entry))
        .map(|label| clean_build_label(&label))
        .unwrap_or_default();
    if label.is_empty() {
        seconds.to_string()
    } else {
        format!("{seconds} {label}")
    }
}

/// The short commit of the git checkout holding `entry`, when there is one.
fn git_commit(entry: &Path) -> Option<String> {
    let dir = entry.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--short=12", "HEAD"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// A build label as one line of printable text, at most `BUILD_LABEL_MAX` characters.
fn clean_build_label(label: &str) -> String {
    label
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(BUILD_LABEL_MAX)
        .collect::<String>()
        .trim()
        .to_string()
}

