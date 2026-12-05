//! Purpose:
//! Parses and dispatches the `keygen`, `attest` and `verify` command lines.
//!
//! Called from:
//! - `crate::cli::parse_args` for top-level dispatch.
//! - `crate::entry` when running the selected command.
//!
//! Key details:
//! - Parsing is deliberately small and allocation-only; all file work happens
//!   in `attest.rs` / `verify.rs`.
//! - `--help` wins in any position and prints one trailing newline.

use super::{attest, keygen, verify};

/// The result of parsing one attestation subcommand.
#[derive(Debug)]
pub(crate) enum ParseOutcome<T> {
    /// A fully validated command.
    Command(T),
    /// The help text to print before exiting successfully.
    Help(&'static str),
}

/// One `elephc keygen` invocation.
#[derive(Debug)]
pub(crate) struct KeygenCommand {
    pub(crate) out: Option<String>,
    pub(crate) public_out: Option<String>,
    pub(crate) force: bool,
}

/// One `elephc attest` invocation.
#[derive(Debug)]
pub(crate) struct AttestCommand {
    pub(crate) binary: String,
    pub(crate) record: String,
    pub(crate) key: String,
    pub(crate) out: Option<String>,
    pub(crate) allow_insecure_key_permissions: bool,
}

/// One `elephc verify-statement` invocation.
#[derive(Debug)]
pub(crate) struct VerifyStatementCommand {
    pub(crate) statement: String,
    pub(crate) signature: String,
    pub(crate) key: String,
    pub(crate) json: bool,
}

/// One `elephc verify` invocation.
#[derive(Debug)]
pub(crate) struct VerifyCommand {
    pub(crate) binary: String,
    pub(crate) attestation: Option<String>,
    pub(crate) keys: Vec<String>,
    pub(crate) keyring: Option<String>,
    pub(crate) require_keys: Vec<String>,
    pub(crate) require_algorithms: Vec<String>,
    pub(crate) record: Option<String>,
    pub(crate) source_root: Option<String>,
    pub(crate) at: Option<u64>,
    pub(crate) export_in_toto: Option<String>,
    pub(crate) json: bool,
}

/// Help for `elephc keygen`.
pub(crate) const KEYGEN_HELP: &str = "\
Usage: elephc keygen [OPTIONS]

Generate an ML-DSA-87 (FIPS 204) key pair for build attestations.

Options:
  --out PATH         Private key path (default: build.key)
  --public-out PATH  Public key path (default: derived from --out)
  --force            Replace existing key files
  -h, --help         Print this help and exit

The private key is written with 0600 permissions. Keep it out of the published
artifact; publish the public key out-of-band and pin it with `verify --require-key`.
";

/// Help for `elephc attest`.
pub(crate) const ATTEST_HELP: &str = "\
Usage: elephc attest <binary> --record <path> --key <private.pem> [OPTIONS]

Sign the final artifact with a DSSE/ML-DSA-87 build attestation.

Options:
  --record PATH                     Canonical record from `build --emit-record`
  --key PATH                        ML-DSA-87 private key in PKCS#8 PEM form
  --out PATH                        Output path (default: <binary>.attest.json)
  --allow-insecure-key-permissions  Accept a key more permissive than 0600
  -h, --help                        Print this help and exit

Generate a key pair with:
  elephc keygen

Attest after strip and after codesign/notarization, never before.
";

/// Help for `elephc verify-statement`.
pub(crate) const VERIFY_STATEMENT_HELP: &str = "\
Usage: elephc verify-statement <statement.json> --signature <sig> --key <public.pem> [OPTIONS]

Verify a raw detached ML-DSA-87 signature over an exported in-toto statement.

Options:
  --signature PATH   Encoded ML-DSA-87 signature over the statement bytes
  --key PATH         ML-DSA-87 public key in SPKI PEM form
  --json             Print a machine-readable result
  -h, --help         Print this help and exit

Produce the signature with any FIPS 204 ML-DSA-87 tool.

This format is separate from the DSSE attestation. cosign/minisign/ssh-keygen
containers are not accepted as this raw format.
";

/// Help for `elephc verify`.
pub(crate) const VERIFY_HELP: &str = "\
Usage: elephc verify <binary> (--key <public.pem>... | --keyring <keys.toml>) [OPTIONS]

Verify a build attestation offline. The artifact is never executed.

Options:
  --key PATH           ML-DSA-87 public key in SPKI PEM form (repeatable)
  --keyring PATH       TOML trusted-key file with ids/windows/revocation
  --attestation PATH   Attestation path (default: <binary>.attest.json)
  --require-key ID     Require the verified key to have this ML-DSA-87:SHA256: id
  --require-algorithm NAME
                       Require the verified signature algorithm (ML-DSA-87)
  --record PATH        Cross-check an external .build.json byte-for-byte
  --source-root DIR    Re-hash sources/configs under DIR and compare
  --at UNIX            Evaluate keyring validity at this Unix time (default: now)
  --export-in-toto PATH  Write an in-toto Statement v1 after a successful check
  --json               Print a machine-readable result
  -h, --help           Print this help and exit

Exit codes: 0 valid; 1 signature/key; 2 artifact; 3 record; 4 source; 5 usage/I/O.
";

/// Parses `elephc keygen` arguments.
pub(crate) fn parse_keygen_args(args: &[String]) -> Result<ParseOutcome<KeygenCommand>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(ParseOutcome::Help(KEYGEN_HELP));
    }
    let mut out = None;
    let mut public_out = None;
    let mut force = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix("--out=") {
            out = Some(non_empty(value, "--out")?);
        } else if arg == "--out" {
            out = Some(take_value(args, &mut index, "--out")?);
        } else if let Some(value) = arg.strip_prefix("--public-out=") {
            public_out = Some(non_empty(value, "--public-out")?);
        } else if arg == "--public-out" {
            public_out = Some(take_value(args, &mut index, "--public-out")?);
        } else if arg == "--force" {
            force = true;
        } else {
            return Err(format!("unexpected argument '{arg}'"));
        }
        index += 1;
    }
    Ok(ParseOutcome::Command(KeygenCommand {
        out,
        public_out,
        force,
    }))
}

/// Parses `elephc attest` arguments.
pub(crate) fn parse_attest_args(args: &[String]) -> Result<ParseOutcome<AttestCommand>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(ParseOutcome::Help(ATTEST_HELP));
    }
    let mut binary = None;
    let mut record = None;
    let mut key = None;
    let mut out = None;
    let mut allow_insecure_key_permissions = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix("--record=") {
            record = Some(non_empty(value, "--record")?);
        } else if arg == "--record" {
            record = Some(take_value(args, &mut index, "--record")?);
        } else if let Some(value) = arg.strip_prefix("--key=") {
            key = Some(non_empty(value, "--key")?);
        } else if arg == "--key" {
            key = Some(take_value(args, &mut index, "--key")?);
        } else if let Some(value) = arg.strip_prefix("--out=") {
            out = Some(non_empty(value, "--out")?);
        } else if arg == "--out" {
            out = Some(take_value(args, &mut index, "--out")?);
        } else if arg == "--allow-insecure-key-permissions" {
            allow_insecure_key_permissions = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown option '{arg}'"));
        } else if binary.is_some() {
            return Err(format!("unexpected extra argument '{arg}'"));
        } else {
            binary = Some(arg.clone());
        }
        index += 1;
    }
    Ok(ParseOutcome::Command(AttestCommand {
        binary: binary.ok_or_else(|| "missing <binary>".to_string())?,
        record: record.ok_or_else(|| "missing --record <path>".to_string())?,
        key: key.ok_or_else(|| "missing --key <private.pem>".to_string())?,
        out,
        allow_insecure_key_permissions,
    }))
}

/// Parses `elephc verify-statement` arguments.
pub(crate) fn parse_verify_statement_args(
    args: &[String],
) -> Result<ParseOutcome<VerifyStatementCommand>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(ParseOutcome::Help(VERIFY_STATEMENT_HELP));
    }
    let mut statement = None;
    let mut signature = None;
    let mut key = None;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix("--signature=") {
            signature = Some(non_empty(value, "--signature")?);
        } else if arg == "--signature" {
            signature = Some(take_value(args, &mut index, "--signature")?);
        } else if let Some(value) = arg.strip_prefix("--key=") {
            key = Some(non_empty(value, "--key")?);
        } else if arg == "--key" {
            key = Some(take_value(args, &mut index, "--key")?);
        } else if arg == "--json" {
            json = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown option '{arg}'"));
        } else if statement.is_some() {
            return Err(format!("unexpected extra argument '{arg}'"));
        } else {
            statement = Some(arg.clone());
        }
        index += 1;
    }
    Ok(ParseOutcome::Command(VerifyStatementCommand {
        statement: statement.ok_or_else(|| "missing <statement.json>".to_string())?,
        signature: signature.ok_or_else(|| "missing --signature <path>".to_string())?,
        key: key.ok_or_else(|| "missing --key <public.pem>".to_string())?,
        json,
    }))
}

/// Parses `elephc verify` arguments.
pub(crate) fn parse_verify_args(args: &[String]) -> Result<ParseOutcome<VerifyCommand>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(ParseOutcome::Help(VERIFY_HELP));
    }
    let mut binary = None;
    let mut attestation = None;
    let mut keys = Vec::new();
    let mut keyring = None;
    let mut require_keys = Vec::new();
    let mut require_algorithms = Vec::new();
    let mut record = None;
    let mut source_root = None;
    let mut at = None;
    let mut export_in_toto = None;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix("--key=") {
            keys.push(non_empty(value, "--key")?);
        } else if arg == "--key" {
            keys.push(take_value(args, &mut index, "--key")?);
        } else if let Some(value) = arg.strip_prefix("--keyring=") {
            keyring = Some(non_empty(value, "--keyring")?);
        } else if arg == "--keyring" {
            keyring = Some(take_value(args, &mut index, "--keyring")?);
        } else if let Some(value) = arg.strip_prefix("--attestation=") {
            attestation = Some(non_empty(value, "--attestation")?);
        } else if arg == "--attestation" {
            attestation = Some(take_value(args, &mut index, "--attestation")?);
        } else if let Some(value) = arg.strip_prefix("--require-key=") {
            require_keys.push(non_empty(value, "--require-key")?);
        } else if arg == "--require-key" {
            require_keys.push(take_value(args, &mut index, "--require-key")?);
        } else if let Some(value) = arg.strip_prefix("--require-algorithm=") {
            require_algorithms.push(non_empty(value, "--require-algorithm")?);
        } else if arg == "--require-algorithm" {
            require_algorithms.push(take_value(args, &mut index, "--require-algorithm")?);
        } else if let Some(value) = arg.strip_prefix("--record=") {
            record = Some(non_empty(value, "--record")?);
        } else if arg == "--record" {
            record = Some(take_value(args, &mut index, "--record")?);
        } else if let Some(value) = arg.strip_prefix("--source-root=") {
            source_root = Some(non_empty(value, "--source-root")?);
        } else if arg == "--source-root" {
            source_root = Some(take_value(args, &mut index, "--source-root")?);
        } else if let Some(value) = arg.strip_prefix("--at=") {
            at = Some(parse_unix(value)?);
        } else if arg == "--at" {
            at = Some(parse_unix(&take_value(args, &mut index, "--at")?)?);
        } else if let Some(value) = arg.strip_prefix("--export-in-toto=") {
            export_in_toto = Some(non_empty(value, "--export-in-toto")?);
        } else if arg == "--export-in-toto" {
            export_in_toto = Some(take_value(args, &mut index, "--export-in-toto")?);
        } else if arg == "--json" {
            json = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown option '{arg}'"));
        } else if binary.is_some() {
            return Err(format!("unexpected extra argument '{arg}'"));
        } else {
            binary = Some(arg.clone());
        }
        index += 1;
    }
    Ok(ParseOutcome::Command(VerifyCommand {
        binary: binary.ok_or_else(|| "missing <binary>".to_string())?,
        attestation,
        keys,
        keyring,
        require_keys,
        require_algorithms,
        record,
        source_root,
        at,
        export_in_toto,
        json,
    }))
}

/// Parses an unsigned Unix timestamp for `--at`.
fn parse_unix(value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("--at expects Unix seconds, got '{value}'"))
}

/// Returns the next argument as a flag value, or a focused error.
fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    let value = args
        .get(*index)
        .ok_or_else(|| format!("missing value after {flag}"))?;
    non_empty(value, flag)
}

/// Rejects an empty flag value.
fn non_empty(value: &str, flag: &str) -> Result<String, String> {
    if value.is_empty() {
        Err(format!("{flag} requires a non-empty value"))
    } else {
        Ok(value.to_string())
    }
}

/// Runs one parsed `keygen` command and returns its process exit code.
pub(crate) fn run_keygen(command: KeygenCommand) -> i32 {
    keygen::run(
        command.out.as_deref(),
        command.public_out.as_deref(),
        command.force,
    )
}

/// Runs one parsed `attest` command and returns its process exit code.
pub(crate) fn run_attest(command: AttestCommand) -> i32 {
    attest::run(
        &command.binary,
        &command.record,
        &command.key,
        command.out.as_deref(),
        command.allow_insecure_key_permissions,
    )
}

/// Runs one parsed `verify-statement` command and returns its process exit code.
pub(crate) fn run_verify_statement(command: VerifyStatementCommand) -> i32 {
    super::external::run(
        &command.statement,
        &command.signature,
        &command.key,
        command.json,
    )
}

/// Runs one parsed `verify` command and returns its process exit code.
pub(crate) fn run_verify(command: VerifyCommand) -> i32 {
    verify::run(
        &command.binary,
        command.attestation.as_deref(),
        &command.keys,
        command.keyring.as_deref(),
        &command.require_keys,
        &command.require_algorithms,
        command.record.as_deref(),
        command.source_root.as_deref(),
        command.at,
        command.export_in_toto.as_deref(),
        command.json,
    )
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins argument parsing, help handling, and required flags.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;

    /// Parses one attest command with split and equals forms.
    #[test]
    fn attest_parses_split_and_equals_forms() {
        let args = vec![
            "app".to_string(),
            "--record=app.build.json".to_string(),
            "--key".to_string(),
            "build.key".to_string(),
        ];
        let ParseOutcome::Command(command) = parse_attest_args(&args).expect("parse") else {
            panic!("expected command");
        };
        assert_eq!(command.binary, "app");
        assert_eq!(command.record, "app.build.json");
        assert_eq!(command.key, "build.key");
        assert!(!command.allow_insecure_key_permissions);
    }

    /// Verifies required flags produce focused errors.
    #[test]
    fn attest_requires_record_and_key() {
        let error = parse_attest_args(&["app".to_string()]).expect_err("must fail");
        assert!(error.contains("--record"), "{error}");
    }

    /// Verifies verify accepts repeatable keys and boolean `--json`.
    #[test]
    fn verify_parses_repeatable_keys_and_json() {
        let args = vec![
            "app".to_string(),
            "--key".to_string(),
            "a.pub".to_string(),
            "--key=b.pub".to_string(),
            "--require-algorithm".to_string(),
            "ML-DSA-87".to_string(),
            "--json".to_string(),
            "--source-root".to_string(),
            ".".to_string(),
        ];
        let ParseOutcome::Command(command) = parse_verify_args(&args).expect("parse") else {
            panic!("expected command");
        };
        assert_eq!(command.keys, vec!["a.pub".to_string(), "b.pub".to_string()]);
        assert_eq!(command.require_algorithms, vec!["ML-DSA-87".to_string()]);
        assert!(command.json);
        assert_eq!(command.source_root.as_deref(), Some("."));
    }

    /// Parses keygen output paths and the force flag.
    #[test]
    fn keygen_parses_paths_and_force() {
        let args = vec![
            "--out".to_string(),
            "keys/build.key".to_string(),
            "--public-out=keys/build.pub".to_string(),
            "--force".to_string(),
        ];
        let ParseOutcome::Command(command) = parse_keygen_args(&args).expect("parse keygen") else {
            panic!("expected keygen command");
        };
        assert_eq!(command.out.as_deref(), Some("keys/build.key"));
        assert_eq!(command.public_out.as_deref(), Some("keys/build.pub"));
        assert!(command.force);
    }

    /// Rejects a keygen argument that is not a flag.
    #[test]
    fn keygen_rejects_positional_arguments() {
        let error = parse_keygen_args(&["extra".to_string()]).expect_err("must fail");
        assert!(error.contains("unexpected argument"), "{error}");
    }

    /// Parses a detached statement verification command.
    #[test]
    fn verify_statement_parses_required_flags() {
        let args = vec![
            "statement.json".to_string(),
            "--signature".to_string(),
            "statement.sig".to_string(),
            "--key".to_string(),
            "build.pub".to_string(),
        ];
        let ParseOutcome::Command(command) =
            parse_verify_statement_args(&args).expect("parse")
        else {
            panic!("expected command");
        };
        assert_eq!(command.statement, "statement.json");
        assert_eq!(command.signature, "statement.sig");
        assert_eq!(command.key, "build.pub");
    }

    /// Rejects a missing detached-signature flag.
    #[test]
    fn verify_statement_requires_signature_and_key() {
        let error = parse_verify_statement_args(&["statement.json".to_string()])
            .expect_err("must fail");
        assert!(error.contains("--signature"), "{error}");
    }

    /// Verifies help wins in any position.
    #[test]
    fn help_wins_in_any_position() {
        let outcome = parse_attest_args(&["--help".to_string(), "app".to_string()]).expect("help");
        assert!(matches!(outcome, ParseOutcome::Help(ATTEST_HELP)));
    }
}
