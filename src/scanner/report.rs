//! Purpose:
//! Terminal and machine renderers for the scan report: the human text layout (sections by
//! severity, `kind[site]: message` grammar, separator lines between sections), the JSON
//! report, and the `--fail-on` exit threshold.
//!
//! Called from:
//! - `crate::scanner::finish`, which prints the text, optionally writes the JSON sidecar,
//!   then exits with [`exit_code`].
//!
//! Key details:
//! - The text layout is byte-stable in plain mode (piped, `--quiet`, `--color=never`):
//!   decoration only adds glyphs, colors, and the contextual `help:` lines that an
//!   interactive terminal gets. The plain and decorated reports carry the same finding
//!   data; the plain one is the decorated one without those decorations.
//! - Tiers with no findings are omitted; the `Result:` line always carries every count.
//! - Decoration follows stdout, not stderr: a piped stdout (or `--quiet`) stays
//!   byte-stable even when the progress stream is a terminal. `--color` and `NO_COLOR`
//!   control the palette only; the glyphs, rules and `help:` lines remain on a terminal.
//!   Painting goes through the shared `crate::terminal_style` roles and glyphs, so
//!   `--ascii` affects the report exactly as it affects help and diagnostics.

use super::{Finding, FailOn, Outcome, Remediation, Tier};

/// Section label for one tier.
fn section_label(tier: Tier) -> &'static str {
    match tier {
        Tier::Blocking => "blockers",
        Tier::Unscannable => "unscannable",
        Tier::Stub => "stubs",
        Tier::Package => "packages",
    }
}

/// Every finding grouped in severity order, one `(tier, findings)` pair per tier that
/// has findings, so empty sections disappear from every renderer.
fn groups(outcome: &Outcome) -> Vec<(Tier, Vec<&Finding>)> {
    let mut groups = Vec::new();
    for tier in [Tier::Package, Tier::Blocking, Tier::Unscannable, Tier::Stub] {
        let matches: Vec<&Finding> = outcome
            .findings
            .iter()
            .filter(|finding| finding.tier == tier)
            .collect();
        if !matches.is_empty() {
            groups.push((tier, matches));
        }
    }
    groups
}

/// Count text for the `Result:` line, in report order, with the label in the
/// singular when one finding carries that tier.
fn result_line(outcome: &Outcome) -> String {
    let counts: Vec<String> = vec![
        (Tier::Package, "package", "packages"),
        (Tier::Blocking, "blocker", "blockers"),
        (Tier::Unscannable, "unscannable", "unscannable"),
        (Tier::Stub, "stub", "stubs"),
    ]
    .into_iter()
    .map(|(tier, one, many)| {
        let count = outcome
            .findings
            .iter()
            .filter(|finding| finding.tier == tier)
            .count();
        let label = if count == 1 { one } else { many };
        format!("{count} {label}")
    })
    .collect();
    let separator = if crate::terminal_style::is_ascii() {
        " * "
    } else {
        " \u{00b7} "
    };
    counts.join(separator)
}

/// Source location text for one finding; site-less needs name where they were seen.
fn site_text(outcome: &Outcome, finding: &Finding) -> String {
    match finding.site {
        Some(span) if span.line > 0 => match span.source_path() {
            Some(path) => format!("{path}:{}:{}", span.line, span.col),
            None => format!("{}:{}:{}", outcome.entry, span.line, span.col),
        },
        // A withheld file's symbol IS its path; a vendor-only need names the autoload
        // closure; everything else happened in the entry program.
        _ if finding.tier == Tier::Unscannable => finding.symbol.clone(),
        _ if finding.vendor_only => "autoload".to_string(),
        _ => outcome.entry.clone(),
    }
}

/// Returns the source-file bucket used by the HTML sidebar for one finding, if it names a
/// real source file. Site-less unscannable diagnostics that only carry a diagnostic tag are
/// not files and return `None`, as do `autoload`-only vendor findings.
pub(super) fn sidebar_file(outcome: &Outcome, finding: &Finding) -> Option<String> {
    if let Some(span) = finding.site.filter(|span| span.line > 0) {
        return Some(span.source_path().unwrap_or_else(|| outcome.entry.clone()));
    }
    if finding.tier == Tier::Unscannable {
        return (finding.message.starts_with("analysis withheld")
            || finding.message.starts_with("failed to parse")
            || finding.message.starts_with("failed to load"))
            .then(|| finding.symbol.clone());
    }
    if finding.vendor_only {
        None
    } else {
        Some(outcome.entry.clone())
    }
}

/// Builds the full text report; shared by the printer and the layout tests.
///
/// Colors come from `terminal_style` roles (so `--color` and `NO_COLOR` apply exactly
/// as they do to help and diagnostics), and `interactive` controls the decorations
/// that only a terminal gets: glyphs, rules between sections and `help:` lines. Piped
/// output is byte-stable.
#[cfg(test)]
pub(super) fn render_text(outcome: &Outcome, interactive: bool, fail_on: FailOn) -> String {
    render_text_styled(outcome, interactive, fail_on, interactive)
}

/// Builds the text report with an explicit color allowance so `--quiet` can request a
/// decoration- and ANSI-free report even on a terminal with color enabled.
pub(super) fn render_text_styled(
    outcome: &Outcome,
    interactive: bool,
    fail_on: FailOn,
    color_enabled: bool,
) -> String {
    use std::fmt::Write as _;
    use crate::terminal_style::{self, Glyph, Role};
    let mid = if terminal_style::is_ascii() { "*" } else { "·" };
    let marker = if terminal_style::is_ascii() { ">" } else { "\u{25b8}" };
    let rule = if terminal_style::is_ascii() { "-" } else { "\u{2500}" };
    let paint = |role: Role, value: &str| -> String {
        if color_enabled {
            terminal_style::paint(role, value)
        } else {
            value.to_string()
        }
    };
    let mut text = String::new();
    let _ = writeln!(text, "{}", paint(Role::Heading, &format!("Scan {}", outcome.entry)));
    let total_files = outcome.files_total;
    let scanned_files = total_files.saturating_sub(outcome.files_withheld);
    let files_label = if total_files == 1 { "file" } else { "files" };
    let _ = writeln!(
        text,
        "  {}",
        paint(Role::Muted, &format!(
            "{} {} in the file closure {mid} {} scanned {mid} {} withheld",
            total_files, files_label, scanned_files, outcome.files_withheld
        ))
    );
    if outcome.files_autoloaded > 0 {
        let autoloaded_label = if outcome.files_autoloaded == 1 { "file" } else { "files" };
        let _ = writeln!(
            text,
            "  {}",
            paint(Role::Muted, &format!(
                "{} composer-autoloaded {} analyzed",
                outcome.files_autoloaded, autoloaded_label
            ))
        );
    }
    let _ = writeln!(
        text,
        "  {}",
        paint(Role::Muted, &format!(
            "PHP {} {mid} {} {mid} strict_php {} {mid} schema_version 1",
            outcome.php,
            outcome.target,
            if outcome.strict_php { "on" } else { "off" }
        ))
    );
    let _ = writeln!(
        text,
        "  {}",
        paint(Role::Muted, &format!(
            "scope: full analysis (frontend + type checker) {mid} capability sweep"
        ))
    );
    let _ = writeln!(text);
    for (index, (tier, tier_findings)) in groups(outcome).into_iter().enumerate() {
        if index > 0 {
            let _ = writeln!(text);
            if interactive {
                let _ = writeln!(text, "  {}", paint(Role::Muted, &rule.repeat(24)));
            }
        }
        let count = tier_findings.len();
        if interactive {
            let _ = writeln!(
                text,
                "{} {}{}",
                paint(Role::Brand, marker),
                paint(Role::Heading, section_label(tier)),
                paint(Role::Muted, &format!(" {mid} {count}"))
            );
        } else {
            let _ = writeln!(text, "{} {mid} {count}", section_label(tier));
        }
        for finding in tier_findings {
            let line = format!(
                "{}[{}]: {}",
                tier.kind(),
                site_text(outcome, finding),
                finding.message
            );
            let painted = match finding.tier {
                Tier::Blocking => paint(Role::Error, &line),
                Tier::Stub => paint(Role::Warning, &line),
                Tier::Package => paint(Role::Link, &line),
                Tier::Unscannable => paint(Role::Muted, &line),
            };
            let glyph = match finding.tier {
                Tier::Blocking => Glyph::Cross,
                Tier::Stub => Glyph::Warning,
                Tier::Package | Tier::Unscannable => Glyph::Bullet,
            };
            if interactive {
                let _ = writeln!(text, "{} {}", paint(Role::Muted, terminal_style::glyph(glyph)), painted);
            } else {
                let _ = writeln!(text, "{painted}");
            }
            if interactive {
                if let Some(help) = help_line(outcome, finding) {
                    let _ = writeln!(
                        text,
                        "  {} {}",
                        paint(Role::Link, "help:"),
                        paint(Role::Muted, &help)
                    );
                }
            }
        }
    }
    let _ = writeln!(text);
    let _ = writeln!(text, "{} {}", paint(Role::Heading, "Result:"), result_line(outcome));
    let flags: Vec<&str> = outcome
        .findings
        .iter()
        .filter_map(|finding| match &finding.remediation {
            // A `--with-` flag is only correct on the build line for a capability the
            // build cannot detect statically; package needs are met with
            // `elephc native add`, never with a flag.
            Remediation::Flag { flag } => Some(flag.as_str()),
            Remediation::Package { .. } => None,
            Remediation::Manual { .. } => None,
        })
        .collect();
    // The build command repeats the scan's result-affecting options. A profile finding
    // replaces the scan profile, which was the one the build would reject.
    let profile_from_finding = outcome.findings.iter().any(|finding| {
        matches!(&finding.remediation, Remediation::Flag { flag } if flag.starts_with("--php-version "))
    });
    let mut command = vec![
        "elephc".to_string(),
        "build".to_string(),
        super::shell_quote(&outcome.entry),
    ];
    for option in &outcome.build_options {
        if profile_from_finding && option.starts_with("--php-version ") {
            continue;
        }
        command.push(option.clone());
    }
    for flag in flags {
        if !command.iter().any(|part| part.as_str() == flag) {
            command.push(flag.to_string());
        }
    }
    let compile = command.join(" ");
    let has_blocking = outcome
        .findings
        .iter()
        .any(|finding| matches!(finding.tier, Tier::Blocking | Tier::Unscannable));
    let compile_label = if has_blocking {
        "Build after fixes:"
    } else {
        "Build with:"
    };
    let _ = writeln!(text, "{} {compile}", paint(Role::Muted, compile_label));
    let _ = writeln!(
        text,
        "  {}",
        paint(
            Role::Muted,
            "code generation was not checked; build remains the verdict"
        )
    );
    let packages = packages_needed(outcome);
    if !packages.is_empty() {
        let manifest = super::native_manifest_suffix(&outcome.entry);
        let commands: Vec<String> = packages
            .iter()
            .map(|package| {
                format!(
                    "elephc native add {package}{manifest} --target {}",
                    super::shell_quote(&outcome.target)
                )
            })
            .collect();
        let _ = writeln!(
            text,
            "{} {}",
            paint(Role::Muted, "Declare first:"),
            commands.join(" && ")
        );
    }
    let code = exit_code(outcome, fail_on);
    let exit_role = if code == 0 { Role::Success } else { Role::Error };
    let _ = writeln!(
        text,
        "{} {}",
        paint(exit_role, &format!("exit {code}")),
        paint(Role::Muted, &format!("(--fail-on={})", fail_on_name(fail_on)))
    );
    text
}

/// Renders one shell command with each argv element quoted exactly once.
fn quoted_command(args: &[String]) -> String {
    args.iter()
        .map(|arg| super::shell_quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Builds one `elephc native add` argv with the project manifest and selected target.
fn native_add_args(package: &str, outcome: &Outcome) -> Vec<String> {
    let mut args = vec![
        "elephc".to_string(),
        "native".to_string(),
        "add".to_string(),
        package.to_string(),
    ];
    if let Some(manifest) = super::native_manifest_path(&outcome.entry) {
        args.push("--manifest-path".to_string());
        args.push(manifest);
    }
    args.push("--target".to_string());
    args.push(outcome.target.clone());
    args
}

/// Wraps a contextual help command in single quotes only when that keeps it copyable as a
/// single shell token; commands carrying their own quoted paths stay bare.
fn quote_help_command(command: &str) -> String {
    if command.contains('\'') {
        command.to_string()
    } else {
        format!("'{command}'")
    }
}

/// The contextual `help:` text for one finding, matching the colorized diagnostic shape.
fn help_line(outcome: &Outcome, finding: &Finding) -> Option<String> {
    match &finding.remediation {
        Remediation::Package { packages, flag } => {
            if packages.is_empty() {
                return None;
            }
            let commands: Vec<String> = packages
                .iter()
                .map(|package| quoted_command(&native_add_args(package, outcome)))
                .collect();
            let mut text = if commands.len() == 1 {
                format!("declare it with {}", quote_help_command(&commands[0]))
            } else {
                format!(
                    "declare them with {}",
                    commands
                        .iter()
                        .map(|command| quote_help_command(command))
                        .collect::<Vec<_>>()
                        .join(" and ")
                )
            };
            if let Some(flag) = flag {
                text.push_str(&format!(" (--with-{flag} covers dynamic or eval reach)"));
            }
            Some(text)
        }
        Remediation::Flag { flag } => {
            let profile_replacement = flag.starts_with("--php-version ");
            let mut command = vec![
                "elephc".to_string(),
                "build".to_string(),
                super::shell_quote(&outcome.entry),
            ];
            for option in &outcome.build_options {
                if profile_replacement && option.starts_with("--php-version ") {
                    continue;
                }
                command.push(option.clone());
            }
            if !command.iter().any(|part| part == flag) {
                command.push(flag.clone());
            }
            Some(format!("compile with {}", command.join(" ")))
        }
        Remediation::Manual { hint } => Some(hint.clone()),
    }
}

/// Every managed package the findings need, in first-seen order.
fn packages_needed(outcome: &Outcome) -> Vec<&'static str> {
    let mut packages: Vec<&'static str> = Vec::new();
    for finding in &outcome.findings {
        if let Remediation::Package { packages: needed, .. } = &finding.remediation {
            for package in needed {
                if !packages.contains(package) {
                    packages.push(package);
                }
            }
        }
    }
    packages
}

/// Returns the process exit code under the `--fail-on` threshold.
pub(crate) fn exit_code(outcome: &Outcome, fail_on: FailOn) -> i32 {
    let failing = outcome
        .findings
        .iter()
        .any(|finding| fail_on.fails(finding.tier));
    if failing {
        2
    } else {
        0
    }
}

/// The `--fail-on` value as the CLI spells it, for the trailing report line.
fn fail_on_name(fail_on: FailOn) -> &'static str {
    match fail_on {
        FailOn::Blocking => "blocking",
        FailOn::Stub => "stub",
        FailOn::Advisory => "advisory",
    }
}

/// Builds the shared report payload: the JSON sidecar and the HTML page carry the same
/// document, so the two projections can never disagree.
pub(super) fn report_json(outcome: &Outcome) -> serde_json::Value {
    let mut source_cache: std::collections::HashMap<String, Option<Vec<String>>> =
        std::collections::HashMap::new();
    let findings: Vec<serde_json::Value> = outcome
        .findings
        .iter()
        .map(|finding| {
            let (packages, flags): (Vec<&str>, Vec<String>) = match &finding.remediation {
                Remediation::Package { packages, .. } => (packages.to_vec(), Vec::new()),
                Remediation::Flag { flag } => (Vec::new(), vec![flag.clone()]),
                Remediation::Manual { .. } => (Vec::new(), Vec::new()),
            };
            let mut value = serde_json::json!({
                "tier": match finding.tier {
                    Tier::Blocking => "blocking",
                    Tier::Unscannable => "unscannable",
                    Tier::Stub => "stub",
                    Tier::Package => "package",
                },
                "symbol": finding.symbol,
                "message": finding.message,
                "remediation": {
                    "packages": packages,
                    "flags": flags,
                },
            });
            if let Some(help) = help_line(outcome, finding) {
                value["help"] = serde_json::json!(help);
            }
            if let Some(span) = finding.site.filter(|span| span.line > 0) {
                let file = span.source_path().unwrap_or_else(|| outcome.entry.clone());
                if let Some(text) = source_line(&mut source_cache, &file, span.line) {
                    value["source"] = serde_json::json!(text);
                }
                value["site"] = serde_json::json!({
                    "file": file,
                    "line": span.line,
                    "col": span.col,
                });
            } else {
                // Site-less findings carry the same label the text report prints
                // (entry program, autoload closure, or the withheld path).
                value["label"] = serde_json::json!(site_text(outcome, finding));
            }
            value["sidebar_file"] = serde_json::json!(sidebar_file(outcome, finding));
            value
        })
        .collect();
    serde_json::json!({
        "schema_version": 1,
        "tool": "elephc-scan",
        "entry": outcome.entry,
        "profile": {
            "php": outcome.php,
            "target": outcome.target,
            "strict_php": outcome.strict_php,
        },
        "build_options": outcome.build_options,
        "manifest_path": super::native_manifest_path(&outcome.entry),
        "files": {
            "total": outcome.files_total,
            "scanned": outcome.files_total.saturating_sub(outcome.files_withheld),
            "unscannable": outcome.files_withheld,
            "autoloaded": outcome.files_autoloaded,
        },
        "fail_on": fail_on_name(outcome.fail_on),
        "exit": exit_code(outcome, outcome.fail_on),
        "findings": findings,
        "summary": {
            "blockers": outcome.findings.iter().filter(|f| f.tier == Tier::Blocking).count(),
            "stubs": outcome.findings.iter().filter(|f| f.tier == Tier::Stub).count(),
            "packages": outcome.findings.iter().filter(|f| f.tier == Tier::Package).count(),
            "unscannable": outcome
                .findings
                .iter()
                .filter(|f| f.tier == Tier::Unscannable)
                .count(),
        },
    })
}

/// Returns the source line at `line` (1-based), reading each file at most once per
/// report; unreadable files simply omit the context.
fn source_line(
    cache: &mut std::collections::HashMap<String, Option<Vec<String>>>,
    file: &str,
    line: u32,
) -> Option<String> {
    let lines = cache
        .entry(file.to_string())
        .or_insert_with(|| std::fs::read_to_string(file).ok().map(|text| {
            text.lines().map(str::to_string).collect::<Vec<_>>()
        }));
    let lines = lines.as_ref()?;
    let index = usize::try_from(line).ok()?.checked_sub(1)?;
    lines.get(index).cloned()
}

/// Renders the machine-readable report with a stable schema, for CI consumers.
pub(crate) fn json_bytes(outcome: &Outcome) -> std::io::Result<Vec<u8>> {
    Ok(serde_json::to_vec_pretty(&report_json(outcome))?)
}
