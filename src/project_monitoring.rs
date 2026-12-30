//! Purpose:
//! Applies a project manifest's [monitoring]/[apm] tables to a build config.
//!
//! The table types, parsing and discovery moved to `elephc_monitor::project_monitoring`;
//! only `apply_to_build` stays here because it mutates `crate::cli::CliConfig`.

pub(crate) use elephc_monitor::project_monitoring::{
    build_identity, discover, ApmTable, MonitoringTable,
};


/// same manifest serves the project's other builds.
pub(crate) fn apply_to_build(
    config: &mut crate::cli::CliConfig,
    monitoring: &MonitoringTable,
    apm: &ApmTable,
    manifest: &str,
) -> Result<Vec<String>, String> {
    let mut notes = Vec::new();
    // An explicit `enabled = false` wins over the keys that otherwise imply it.
    let wants_profiler =
        monitoring.enabled != Some(false) && (monitoring.enabled == Some(true) || monitoring.functions.is_some());
    if wants_profiler && matches!(config.instrument, crate::codegen::Instrumentation::Off) {
        if config.emit.is_library() {
            notes.push(format!("{manifest}: [monitoring] skipped: a library cannot carry the profiler"));
        } else {
            config.instrument = match &monitoring.functions {
                Some(functions) if functions.is_empty() => {
                    return Err(format!("{manifest}: [monitoring] functions needs at least one function name"));
                }
                Some(functions) => crate::codegen::Instrumentation::Only(functions.clone()),
                None => crate::codegen::Instrumentation::All,
            };
            config.with_crates.extend(crate::cli::MONITORING_BRIDGES.iter().map(|name| name.to_string()));
            notes.push(format!("{manifest}: [monitoring] embeds the profiler (--instrument)"));
        }
    }
    let wants_apm = apm.enabled != Some(false)
        && (apm.enabled == Some(true) || apm.collector.is_some() || apm.transactions.is_some());
    if !wants_apm {
        return Ok(notes);
    }
    if config.emit == crate::codegen::Emit::Phpext {
        notes.push(format!("{manifest}: [apm] skipped: PHP counts a PHP extension's requests"));
        return Ok(notes);
    }
    if config.apm_collector.is_none() {
        if let Some(address) = &apm.collector {
            crate::cli::check_collector_address(address)
                .map_err(|error| format!("{manifest}: [apm] collector {address}: {error}"))?;
            config.apm_collector = Some(address.clone());
        }
    }
    if config.apm_transactions.is_empty() {
        for target in apm.transactions.iter().flatten() {
            crate::apm_prelude::check_transaction_target(target)
                .map_err(|error| format!("{manifest}: [apm] transactions {target}: {error}"))?;
            config.apm_transactions.push(target.clone());
        }
    }
    config.with_crates.insert("probe".to_string());
    notes.push(format!("{manifest}: [apm] counts transactions (--apm)"));
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use elephc_monitor::project_monitoring::{parse, ProjectMonitoring};

    use super::*;

    /// A build parsed from `words`, as the compile command line gives it.
    fn build(words: &[&str]) -> crate::cli::CliConfig {
        let args: Vec<String> = std::iter::once("elephc").chain(words.iter().copied()).map(str::to_string).collect();
        crate::cli::parse_compile_args(&args)
    }

    /// Every table is read; a manifest without them says nothing, and the other readers'
    /// tables are left alone.
    #[test]
    fn the_monitoring_tables_are_read_and_others_ignored() {
        let settings = parse(
            r#"
            [ini]
            opcache.enable_cli = true

            [monitoring]
            functions = ["App\\Checkout::*"]

            [apm]
            enabled = true
            collector = "10.0.0.5:9412"
            exclude = ["GET /health"]

            [budgets]
            rules = ["p95:GET /checkout<=150 # the checkout stays snappy", "calls:main<=1000"]
            "#,
        )
        .unwrap();
        assert_eq!(settings.monitoring.functions, Some(vec!["App\\Checkout::*".to_string()]));
        assert_eq!(settings.apm.collector.as_deref(), Some("10.0.0.5:9412"));
        assert_eq!(settings.apm.exclude, Some(vec!["GET /health".to_string()]));
        assert_eq!(
            settings.budgets,
            Some(vec![
                ("p95:GET /checkout<=150".to_string(), Some("the checkout stays snappy".to_string())),
                ("calls:main<=1000".to_string(), None),
            ])
        );
        assert_eq!(parse("[ini]\nmemory_limit = \"1G\"\n").unwrap(), ProjectMonitoring::default());
    }

    /// The manifest notes name the primary flags a user can retype.
    #[test]
    fn manifest_notes_name_the_primary_flags() {
        let mut config = build(&["app.php"]);
        let monitoring = MonitoringTable {
            enabled: Some(true),
            functions: None,
        };
        let apm = ApmTable {
            enabled: Some(true),
            ..ApmTable::default()
        };
        let notes = apply_to_build(&mut config, &monitoring, &apm, "elephc.toml")
            .expect("manifest settings apply");
        assert!(
            notes.iter().any(|note| note.contains("(--instrument)")),
            "notes did not name --instrument: {notes:?}"
        );
        assert!(
            notes.iter().any(|note| note.contains("(--apm)")),
            "notes did not name --apm: {notes:?}"
        );
    }

    /// A misspelt key is refused rather than silently ignored.
    #[test]
    fn an_unknown_key_is_refused() {
        let error = parse("[apm]\nexlude = [\"GET /health\"]\n").unwrap_err();
        assert!(error.contains("[apm]") && error.contains("exlude"), "{error}");
        assert!(parse("[monitoring]\nenable = true\n").is_err());
    }

    /// An entry's table replaces the top-level keys it names for the build of that entry, and
    /// only for it.
    #[test]
    fn an_entry_overrides_the_project_for_its_build() {
        let root = std::env::temp_dir().join(format!("elephc-project-monitoring-{}", std::process::id()));
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin/console"), "<?php\n").unwrap();
        std::fs::write(root.join("index.php"), "<?php\n").unwrap();
        let settings = parse(
            r#"
            [apm]
            enabled = true
            exclude = ["GET /health"]

            [entry."bin/console".apm]
            exclude = ["CLI console cache:*"]
            "#,
        )
        .unwrap();
        let (_, console, warnings) = settings.for_entry(&root, &root.join("bin/console"));
        assert_eq!(console.exclude, Some(vec!["CLI console cache:*".to_string()]));
        assert_eq!(console.enabled, Some(true), "the keys it does not name stay the project's");
        assert!(warnings.is_empty(), "{warnings:?}");
        let (_, web, warnings) = settings.for_entry(&root, &root.join("index.php"));
        assert_eq!(web.exclude, Some(vec!["GET /health".to_string()]));
        assert!(warnings.is_empty(), "another entry's table is not a typo: {warnings:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An `[entry."<path>"]` whose path names no file, a typo, is warned about with the path,
    /// on the build it was meant for and on every other one (#2499).
    #[test]
    fn an_entry_naming_no_file_is_warned_about() {
        let root = std::env::temp_dir().join(format!("elephc-project-monitoring-typo-{}", std::process::id()));
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin/console"), "<?php\n").unwrap();
        std::fs::write(root.join("index.php"), "<?php\n").unwrap();
        let settings = parse(
            r#"
            [apm]
            enabled = true
            exclude = ["GET /health"]

            [entry."index.php".apm]
            exclude = ["GET /ping"]

            [entry."bin/consolle".apm]
            exclude = ["CLI console cache:*"]

            [entry."bin".apm]
            exclude = ["CLI console about"]
            "#,
        )
        .unwrap();
        let (_, console, warnings) = settings.for_entry(&root, &root.join("bin/console"));
        assert_eq!(console.exclude, Some(vec!["GET /health".to_string()]), "the typo's table is not applied");
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().any(|warning| warning.contains("[entry.\"bin\"] names no file")), "a directory is no entry file: {warnings:?}");
        assert!(warnings.iter().any(|warning| warning.contains("[entry.\"bin/consolle\"] names no file")), "{warnings:?}");
        assert!(warnings.iter().all(|warning| warning.contains("top-level [monitoring] and [apm]")), "{warnings:?}");
        let (_, web, warnings) = settings.for_entry(&root, &root.join("index.php"));
        assert_eq!(web.exclude, Some(vec!["GET /ping".to_string()]));
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().any(|warning| warning.contains("bin/consolle")), "{warnings:?}");
        assert!(warnings.iter().all(|warning| !warning.contains("top-level")), "a matched build says nothing of it: {warnings:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An explicit `enabled = false` wins over `functions`, `collector` and `transactions`,
    /// which otherwise imply it (#2499).
    #[test]
    fn enabled_false_wins_over_implied_keys() {
        let monitoring =
            MonitoringTable { enabled: Some(false), functions: Some(vec!["App\\Checkout::*".to_string()]) };
        let apm = ApmTable {
            enabled: Some(false),
            collector: Some("10.0.0.5:9412".to_string()),
            transactions: Some(vec!["App\\Job::run".to_string()]),
            ..ApmTable::default()
        };
        let mut config = build(&["main.php"]);
        let notes = apply_to_build(&mut config, &monitoring, &apm, "elephc.toml").unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert!(matches!(config.instrument, crate::codegen::Instrumentation::Off));
        assert!(!config.with_crates.contains("probe") && !config.with_crates.contains("instrument"));
        assert!(config.apm_collector.is_none() && config.apm_transactions.is_empty());
        let implied = ApmTable { enabled: None, ..apm };
        let mut config = build(&["main.php"]);
        apply_to_build(&mut config, &MonitoringTable::default(), &implied, "elephc.toml").unwrap();
        assert!(config.with_crates.contains("probe"), "without `enabled`, a collector still implies it");
    }

    /// The manifest fills what the command line left unset, and never what it set.
    #[test]
    fn the_command_line_wins_over_the_manifest() {
        let monitoring = MonitoringTable { enabled: Some(true), functions: None };
        let apm = ApmTable {
            enabled: Some(true),
            collector: Some("10.0.0.5:9412".to_string()),
            transactions: Some(vec!["App\\Job::run".to_string()]),
            ..ApmTable::default()
        };
        let mut plain = build(&["main.php"]);
        let notes = apply_to_build(&mut plain, &monitoring, &apm, "elephc.toml").unwrap();
        assert!(matches!(plain.instrument, crate::codegen::Instrumentation::All));
        assert!(plain.with_crates.contains("probe") && plain.with_crates.contains("instrument"));
        assert_eq!(plain.apm_collector.as_deref(), Some("10.0.0.5:9412"));
        assert_eq!(plain.apm_transactions, vec!["App\\Job::run".to_string()]);
        assert_eq!(notes.len(), 2, "{notes:?}");

        let mut explicit = build(&[
            "--with-monitoring=main",
            "--apm-collector",
            "127.0.0.1:9000",
            "--apm-transaction",
            "job",
            "main.php",
        ]);
        apply_to_build(&mut explicit, &monitoring, &apm, "elephc.toml").unwrap();
        assert!(matches!(&explicit.instrument, crate::codegen::Instrumentation::Only(names) if names == &["main"]));
        assert_eq!(explicit.apm_collector.as_deref(), Some("127.0.0.1:9000"));
        assert_eq!(explicit.apm_transactions, vec!["job".to_string()]);
    }

    /// A library skips the profiler and a PHP extension skips APM, with a note: the manifest
    /// serves the project's other builds.
    #[test]
    fn builds_that_cannot_carry_a_setting_skip_it_with_a_note() {
        let monitoring = MonitoringTable { enabled: Some(true), functions: None };
        let apm = ApmTable { enabled: Some(true), ..ApmTable::default() };
        let mut library = build(&["--emit", "cdylib", "lib.php"]);
        let notes = apply_to_build(&mut library, &monitoring, &ApmTable::default(), "elephc.toml").unwrap();
        assert!(matches!(library.instrument, crate::codegen::Instrumentation::Off));
        assert!(notes[0].contains("skipped"), "{notes:?}");
        let mut extension = build(&["--emit", "phpext", "ext.php"]);
        let notes = apply_to_build(&mut extension, &MonitoringTable::default(), &apm, "elephc.toml").unwrap();
        assert!(!extension.with_crates.contains("probe"));
        assert!(notes[0].contains("skipped"), "{notes:?}");
    }

    /// Invalid values are reported with the manifest and the table they came from.
    #[test]
    fn invalid_values_name_their_table() {
        let apm = ApmTable { collector: Some("nowhere".to_string()), ..ApmTable::default() };
        let error = apply_to_build(&mut build(&["main.php"]), &MonitoringTable::default(), &apm, "elephc.toml")
            .unwrap_err();
        assert!(error.contains("[apm] collector nowhere"), "{error}");
        let monitoring = MonitoringTable { enabled: None, functions: Some(Vec::new()) };
        assert!(apply_to_build(&mut build(&["main.php"]), &monitoring, &ApmTable::default(), "elephc.toml").is_err());
    }
}
