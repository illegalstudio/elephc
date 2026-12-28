//! Purpose:
//! Parses the small REPL option surface independently from compilation-only modes.
//!
//! Called from:
//! - `crate::cli::parse_args` for an exact first argument of `repl`.
//!
//! Key details:
//! - Compile options are validated by the ordinary CLI before any cache lookup.
//! - Host building is internal and never accepts a caller-supplied PHP program.

pub(crate) const HELP: &str = concat!(
    "Usage: elephc repl [OPTIONS]\n\n",
    "Run interactive PHP through eval with persistent variables and declarations.\n",
    "The native session host is compiled on first use and cached under elephc/repl.\n\n",
    "Options:\n",
    "  --php-version VERSION  Select PHP compatibility (otherwise use the project profile)\n",
    "  --php-only           Hide elephc extensions from evaluated code\n",
    "  --strict              Enable strict guarantees (disable strict-dynamic-code for the REPL)\n",
    "  --strict-<feature>    Enable an individual strict guarantee\n",
    "  --no-strict-<feature> Override a guarantee selected by --strict\n",
    "  --with CAP[,CAP...]    Enable optional eval capabilities, e.g. regex or pdo\n",
    "  --with-<capability>    Same, one capability per flag\n",
    "  --ini KEY=VALUE        Override a project INI setting (repeatable)\n",
    "  --heap-size BYTES      Set the session heap size (also --heap-size=BYTES)\n",
    "  --heap-debug           Enable runtime heap diagnostics\n",
    "  --gc-stats             Print runtime GC statistics at exit\n",
    "  --no-history           Disable history loading and persistence\n",
    "  --quiet, -q            Hide the banner and cache-build notice\n",
    "  --help, -h             Show this help\n\n",
    "Enter PHP without <?php. Expressions display their values; incomplete input\n",
    "continues at ... . Use :help, :quit, Ctrl-C to cancel input, or Ctrl-D to exit.\n",
    "Piped input has no prompts or history. Each launch creates a new session.\n",
);

/// User-facing launch settings and a private compiler-child output destination.
#[derive(Debug, Default)]
pub(crate) struct ReplCommand {
    pub(crate) compile_args: Vec<String>,
    pub(crate) quiet: bool,
    pub(crate) no_history: bool,
    pub(crate) help: bool,
    pub(crate) build_output: Option<String>,
}

/// Accepts only options meaningful for a native host session, leaving values to the compiler.
pub(crate) fn parse_args(args: &[String]) -> Result<ReplCommand, String> {
    if args.iter().any(|arg| matches!(arg.as_str(), "--help" | "-h")) {
        return Ok(ReplCommand { help: true, ..Default::default() });
    }
    let mut command = ReplCommand::default();
    let mut strict_requests = elephc_semantics::StrictRequests::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--quiet" | "-q" => command.quiet = true,
            "--no-history" => command.no_history = true,
            "--php-version" | "--heap-size" | "--ini" => {
                let value = args.next().filter(|value| !value.starts_with('-'))
                    .ok_or_else(|| format!("{arg} requires a value"))?;
                command.compile_args.extend([arg.clone(), value.clone()]);
            }
            "--php-only" | "--heap-debug" | "--gc-stats" => command.compile_args.push(arg.clone()),
            _ if strict_requests.apply_arg(arg) => {
                command.compile_args.push(arg.clone());
            }
            _ if arg.starts_with("--internal-build-host=") => {
                if command.build_output.is_some() { return Err("duplicate internal build destination".into()); }
                let path = &arg["--internal-build-host=".len()..];
                if !std::path::Path::new(path).is_absolute() { return Err("host build destination must be absolute".into()); }
                command.build_output = Some(path.into());
            }
            _ if arg.starts_with("--php-version=") || arg.starts_with("--heap-size=") || arg.starts_with("--ini=") => {
                command.compile_args.push(arg.clone());
            }
            "--with" => {
                let value = args.next().ok_or("--with requires a value")?;
                validate_repl_capabilities(value)?;
                command.compile_args.extend([arg.clone(), value.clone()]);
            }
            _ if arg.starts_with("--with=") => {
                validate_repl_capabilities(&arg[7..])?;
                command.compile_args.push(arg.clone());
            }
            _ if arg.starts_with("--with-") => {
                validate_repl_capabilities(&arg[7..])?;
                command.compile_args.push(arg.clone());
            }
            _ => return Err(format!("unrecognized REPL option '{arg}'")),
        }
    }
    if strict_requests.resolve().contains(elephc_semantics::StrictFeature::DynamicCode) {
        return Err("elephc repl executes runtime source; disable --strict-dynamic-code with --no-strict-dynamic-code".into());
    }
    Ok(command)
}

/// Rejects capabilities a host-only eval session cannot honor.
fn validate_repl_capabilities(names: &str) -> Result<(), String> {
    for name in names.split(',') {
        let name = name.trim();
        if matches!(name, "web" | "monitoring" | "probe" | "instrument" | "apm")
            || !crate::cli::with_flag_is_known(name)
        {
            return Err(format!("capability '{name}' is not supported by elephc repl"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Option descriptions stay aligned under their flag, including the short rows.
    #[test]
    fn help_option_descriptions_are_aligned() {
        for row in [
            "  --no-history           Disable history loading and persistence",
            "  --quiet, -q            Hide the banner and cache-build notice",
            "  --help, -h             Show this help",
        ] {
            assert!(HELP.contains(row), "misaligned repl help row: {row:?}");
        }
    }

    /// Keeps compiler output modes and cross-target requests out of a host-only session.
    #[test]
    fn repl_rejects_non_session_options() {
        for arg in ["--target=ios-arm64", "--with-web", "--emit-asm", "file.php", "--with-unknown"] {
            assert!(parse_args(&[arg.into()]).is_err(), "{arg}");
        }
    }

    /// The unified `--with` list is forwarded and refuses host-incompatible capabilities.
    #[test]
    fn repl_accepts_unified_with_lists() {
        let parsed = parse_args(&["--with".into(), "regex,pdo".into()]).unwrap();
        assert_eq!(
            parsed.compile_args,
            vec!["--with".to_string(), "regex,pdo".to_string()]
        );

        let parsed = parse_args(&["--with=regex,pdo".into()]).unwrap();
        assert_eq!(parsed.compile_args, vec!["--with=regex,pdo".to_string()]);

        assert!(parse_args(&["--with".into(), "regex,web".into()]).is_err());
        assert!(parse_args(&["--with=instrument".into()]).is_err());
        assert!(parse_args(&["--with=apm".into()]).is_err());
    }

    /// Preserves repeated INI order and accepts only complete option-value pairs.
    #[test]
    fn repl_options_preserve_compile_arguments() {
        let args = ["--quiet", "--no-history", "--php-version", "8.4", "--ini", "a=1", "--ini", "a=2", "--with-regex"];
        let parsed = parse_args(&args.map(String::from)).unwrap();
        assert!(parsed.quiet && parsed.no_history);
        assert_eq!(parsed.compile_args, &args[2..]);
        assert!(parse_args(&["--ini".into()]).is_err());
    }

    /// Forwards catalogued strict options and overrides without maintaining another flag list.
    #[test]
    fn strict_profile_repl_forwards_catalogued_options() {
        for spec in elephc_semantics::FEATURES {
            for flag in [format!("--{}", spec.flag), format!("--no-{}", spec.flag)] {
                let parsed = parse_args(&[flag.clone()]);
                if spec.feature == elephc_semantics::StrictFeature::DynamicCode && !flag.starts_with("--no-") {
                    assert!(parsed.unwrap_err().contains("strict-dynamic-code"));
                } else {
                    assert_eq!(parsed.unwrap().compile_args, vec![flag]);
                }
            }
        }
        for flags in [["--strict", "--no-strict-dynamic-code"], ["--no-strict-dynamic-code", "--strict"]] {
            assert_eq!(parse_args(&flags.map(String::from)).unwrap().compile_args, flags);
        }
        assert!(parse_args(&["--strict".into()]).unwrap_err().contains("strict-dynamic-code"));
        assert!(parse_args(&["--strict-php".into()]).is_err());
    }

    /// Help is a request, not a session option.
    #[test]
    fn help_is_recorded() {
        assert!(parse_args(&["--help".into()]).unwrap().help);
        assert!(parse_args(&["-h".into()]).unwrap().help);
    }

    /// Session flags are separated from the compiler arguments they forward.
    #[test]
    fn session_flags_are_split_from_compile_arguments() {
        let parsed = parse_args(&[
            "--heap-size".into(),
            "1048576".into(),
            "--gc-stats".into(),
            "--heap-debug".into(),
            "--no-history".into(),
            "--quiet".into(),
        ])
        .unwrap();
        assert!(parsed.quiet && parsed.no_history);
        assert_eq!(
            parsed.compile_args,
            vec![
                "--heap-size".to_string(),
                "1048576".to_string(),
                "--gc-stats".to_string(),
                "--heap-debug".to_string()
            ]
        );
        let equals = parse_args(&["--heap-size=1048576".into()]).unwrap();
        assert_eq!(equals.compile_args, vec!["--heap-size=1048576".to_string()]);
    }

    /// The internal host destination is absolute and may be given only once.
    #[test]
    fn internal_build_host_is_validated() {
        assert!(parse_args(&["--internal-build-host=/tmp/elephc-host".into()]).is_ok());
        assert!(parse_args(&["--internal-build-host=relative".into()]).is_err());
        assert!(parse_args(&[
            "--internal-build-host=/tmp/a".into(),
            "--internal-build-host=/tmp/b".into(),
        ])
        .is_err());
    }

    /// Only eval capabilities are accepted; monitoring and web modes stay out.
    #[test]
    fn capability_policy_is_explicit() {
        for name in ["web", "monitoring", "probe", "instrument"] {
            assert!(parse_args(&[format!("--with-{name}")]).is_err(), "{name}");
        }
        assert!(parse_args(&["--with-regex".into()]).is_ok());
    }
}
