//! Purpose:
//! Parses and dispatches the `elephc attest` command family: `keygen`, `sign`,
//! `verify`, `verify-statement` and `key-id`.
//!
//! Called from:
//! - `crate::cli::parse_args` for top-level dispatch.
//! - `crate::entry` when running the selected subcommand.
//!
//! Key details:
//! - Parsing is deliberately small and allocation-only; all file work happens
//!   in `attest.rs` / `verify.rs` / `external.rs`, except `--require-key` paths,
//!   which are resolved to a key id while parsing so a bad path is a usage error.
//! - `--help` wins in any position and prints one trailing newline.
//! - The subcommand help pages are reachable through `elephc attest <sub> --help`;
//!   the top-level `help` topic mechanism only understands one command word.

use std::path::Path;

use super::{attest, crypto, external, keygen, location, record, report, settings, verify};

/// The result of parsing one attestation subcommand.
#[derive(Debug)]
pub(crate) enum ParseOutcome<T> {
    /// A fully validated command.
    Command(T),
    /// The help text to print before exiting successfully.
    Help(&'static str),
}

/// One `elephc attest keygen` invocation.
#[derive(Debug)]
pub(crate) struct KeygenCommand {
    pub(crate) name: Option<String>,
    pub(crate) out: Option<String>,
    pub(crate) public_out: Option<String>,
    pub(crate) force: bool,
    pub(crate) allow_in_project: bool,
}

/// One `elephc attest sign` invocation.
#[derive(Debug)]
pub(crate) struct SignCommand {
    pub(crate) binary: String,
    pub(crate) record: String,
    pub(crate) key: Option<String>,
    pub(crate) attestation: Option<String>,
    pub(crate) allow_insecure_key_permissions: bool,
}

/// One `elephc attest verify` invocation.
#[derive(Debug)]
pub(crate) struct VerifyCommand {
    pub(crate) binary: String,
    pub(crate) attestation: Option<String>,
    pub(crate) trusts: Vec<String>,
    pub(crate) require_keys: Vec<String>,
    pub(crate) require_algorithms: Vec<String>,
    pub(crate) record: Option<String>,
    pub(crate) sources: Option<String>,
    pub(crate) at: Option<u64>,
    pub(crate) in_toto: Option<String>,
    pub(crate) json: bool,
}

/// One `elephc attest verify-statement` invocation.
#[derive(Debug)]
pub(crate) struct VerifyStatementCommand {
    pub(crate) statement: String,
    pub(crate) signature: String,
    pub(crate) trusts: Vec<String>,
    pub(crate) require_keys: Vec<String>,
    pub(crate) at: Option<u64>,
    pub(crate) json: bool,
}

/// One `elephc attest key-id` invocation.
#[derive(Debug)]
pub(crate) struct KeyIdCommand {
    pub(crate) public: String,
}

/// One parsed `elephc attest` subcommand.
#[derive(Debug)]
pub(crate) enum AttestCommand {
    Keygen(KeygenCommand),
    Sign(SignCommand),
    Verify(VerifyCommand),
    VerifyStatement(VerifyStatementCommand),
    KeyId(KeyIdCommand),
}

/// Every recognized `elephc attest` subcommand, in help order.
const ATTEST_SUBCOMMANDS: [&str; 5] = [
    "keygen",
    "sign",
    "verify",
    "verify-statement",
    "key-id",
];

/// Help for the `elephc attest` command family.
pub(crate) const ATTEST_HELP: &str = "\
Usage: elephc attest <SUBCOMMAND> [OPTIONS]

Create, sign, verify and inspect ML-DSA-87 build attestations.

Subcommands:
  keygen [NAME]       Generate an ML-DSA-87 (FIPS 204) key pair
  sign <binary>       Sign a final artifact with a build record
  verify <binary>     Verify a build attestation offline
  verify-statement <statement.json>
                      Verify a detached external ML-DSA-87 signature
  key-id <public.pem> Print the ML-DSA-87:SHA384: id of a public key

Run `elephc attest <SUBCOMMAND> --help` for one subcommand's full reference.

Signatures bind the FIPS 204 context string \"elephc-attestation-dsse-v3\".
Attest after strip and after codesign/notarization, never before.
";

/// Help for `elephc attest keygen`.
pub(crate) const KEYGEN_HELP: &str = "\
Usage: elephc attest keygen [NAME] [OPTIONS]

Generate an ML-DSA-87 (FIPS 204) key pair for build attestations.

Arguments:
  NAME               File stem inside the key directory (default: release)

Options:
  --out PATH         Private key path (default: <key-dir>/<NAME>.key)
  --public-out PATH  Public key path (default: <key-dir>/<NAME>.pub)
  --force            Replace existing key files
  --allow-in-project Accept writing the private key inside a project
  -h, --help         Print this help and exit

The default key directory is $ELEPHC_KEY_DIR, else $XDG_CONFIG_HOME/elephc/keys
when XDG_CONFIG_HOME is absolute, else $HOME/.config/elephc/keys. It is created
with mode 0700 and refused when group or others can write to it.

A private key inside a project (an ancestor holding elephc.toml, composer.json
or .git) is refused unless --allow-in-project is given. The private key is
written with 0600 permissions.

On success, keygen prints the key id and a ready-to-paste [attestation] snippet.
Publish the public key out-of-band and never commit the private key.
";

/// Help for `elephc attest sign`.
pub(crate) const SIGN_HELP: &str = "\
Usage: elephc attest sign <binary> [OPTIONS]

Sign the final artifact with a DSSE/ML-DSA-87 build attestation.

Options:
  --record PATH                     Canonical record (default: <binary>.build.json)
  --key PATH                        ML-DSA-87 private key in PKCS#8 PEM form
                                    (default: ELEPHC_SIGNING_KEY, else
                                    [attestation] key in the elephc.toml above
                                    the current directory)
  --attestation PATH                Output path (default: <binary>.attest.json)
                                    (replaces only an existing elephc DSSE
                                    envelope; any other existing file is refused)
  --allow-insecure-key-permissions  Accept a key more permissive than 0600
  -h, --help                        Print this help and exit

The project manifest is found by walking up from the current directory only:
the signed artifact's directory never supplies its own signing key. Run sign
from inside the project, or pass --key / ELEPHC_SIGNING_KEY. Generate
a key pair with:

  elephc attest keygen

Signatures bind the FIPS 204 context string \"elephc-attestation-dsse-v3\".

Attest after strip and after codesign/notarization, never before.
";

/// Help for `elephc attest verify`.
pub(crate) const VERIFY_HELP: &str = "\
Usage: elephc attest verify <binary> [--trust <PATH>...] [OPTIONS]

Verify a build attestation offline. The artifact is never executed.

Options:
  --trust PATH         Trusted SPKI public key PEM or TOML keyring (repeatable;
                       default: ELEPHC_TRUST, else [attestation] trust in the
                       elephc.toml above the current directory)
  --attestation PATH   Attestation path (default: <binary>.attest.json)
  --require-key VALUE  Require a verified ML-DSA-87:SHA384: id, or a public key PEM
  --require-algorithm NAME
                       Require every named algorithm to be declared and verified
  --record PATH        Cross-check an external .build.json byte-for-byte
  --sources DIR        Re-hash sources/configs under DIR and compare
  --at WHEN            Unix seconds, YYYY-MM-DD, or YYYY-MM-DDTHH:MM:SSZ (UTC)
  --in-toto PATH       Write an in-toto Statement v1 after a successful check.
                       PATH is validated before any check and refused (exit 5)
                       when it is a symlink, a non-regular file, the artifact,
                       attestation, record, trust/keyring file, signing key or
                       a recorded source; only a previous elephc export may be
                       replaced.
  --json               Print a machine-readable result
  -h, --help           Print this help and exit

The project manifest is found by walking up from the current directory only:
an artifact's own directory never supplies the trust that approves it. Verify
third-party artifacts with an explicit --trust or ELEPHC_TRUST.

Exit codes: 0 valid; 1 signature/key; 2 artifact; 3 record; 4 source; 5 usage/I/O.

Each --trust file is detected by content: an SPKI public key PEM or a TOML
keyring. Every algorithm the statement declares must have a valid signature.
--require-key is any-of over the verified signers; --require-algorithm is
all-of and also requires each requested algorithm to be declared and verified.

The first non-empty source wins for each list; CLI, environment and manifest are
never merged.
";

/// Help for `elephc attest verify-statement`.
pub(crate) const VERIFY_STATEMENT_HELP: &str = "\
Usage: elephc attest verify-statement <statement.json> --signature <sig> [--trust <PATH>...] [OPTIONS]

Verify a raw detached ML-DSA-87 signature over an exported in-toto statement.

Options:
  --signature PATH   Encoded ML-DSA-87 signature over the statement bytes
  --trust PATH       Trusted SPKI public key PEM or TOML keyring (repeatable;
                     default: ELEPHC_TRUST, else [attestation] trust in the
                     elephc.toml above the current directory)
  --require-key VALUE
                     Require a verified ML-DSA-87:SHA384: id, or a public key PEM
                     (default: [attestation] require_key)
  --at WHEN          Unix seconds, YYYY-MM-DD, or YYYY-MM-DDTHH:MM:SSZ (UTC)
  --json             Print a machine-readable result
  -h, --help         Print this help and exit

The project manifest is found by walking up from the current directory only:
an artifact's own directory never supplies the trust that approves it. Verify
third-party artifacts with an explicit --trust or ELEPHC_TRUST.

Produce the signature with any FIPS 204 ML-DSA-87 tool using the EMPTY context
string. DSSE attestations instead bind \"elephc-attestation-dsse-v3\".

The keyring window and revocation policy is applied exactly as `attest verify`
does, at --at when given and otherwise now. --require-key is any-of over the
keys whose signature verifies and whose policy allows them.

This format is separate from the DSSE attestation. cosign/minisign/ssh-keygen
containers are not accepted as this raw format.
";

/// Help for `elephc attest key-id`.
pub(crate) const KEY_ID_HELP: &str = "\
Usage: elephc attest key-id <public.pem>

Print the ML-DSA-87:SHA384:<96 hex> identifier of an SPKI public key PEM.
";

/// Parses `elephc attest` and one of its subcommands.
pub(crate) fn parse_attest_args(args: &[String]) -> Result<ParseOutcome<AttestCommand>, String> {
    if args.is_empty() {
        return Ok(ParseOutcome::Help(ATTEST_HELP));
    }
    let subcommand = args[0].as_str();
    match subcommand {
        "-h" | "--help" => Ok(ParseOutcome::Help(ATTEST_HELP)),
        "keygen" => map_subcommand(
            parse_keygen_args(&args[1..])?,
            AttestCommand::Keygen,
        ),
        "sign" => map_subcommand(parse_sign_args(&args[1..])?, AttestCommand::Sign),
        "verify" => map_subcommand(parse_verify_args(&args[1..])?, AttestCommand::Verify),
        "verify-statement" => map_subcommand(
            parse_verify_statement_args(&args[1..])?,
            AttestCommand::VerifyStatement,
        ),
        "key-id" => map_subcommand(parse_key_id_args(&args[1..])?, AttestCommand::KeyId),
        other if other.starts_with('-') => Err(format!("unknown option '{other}'")),
        other => Err(unknown_subcommand_error(other)),
    }
}

/// Converts one subcommand parse outcome into the family outcome.
fn map_subcommand<T>(
    outcome: ParseOutcome<T>,
    wrap: impl FnOnce(T) -> AttestCommand,
) -> Result<ParseOutcome<AttestCommand>, String> {
    Ok(match outcome {
        ParseOutcome::Command(command) => ParseOutcome::Command(wrap(command)),
        ParseOutcome::Help(help) => ParseOutcome::Help(help),
    })
}

/// Builds the usage error for an unrecognized `elephc attest` subcommand.
fn unknown_subcommand_error(value: &str) -> String {
    if Path::new(value).is_file() {
        return format!(
            "unknown attest subcommand '{value}'; did you mean `elephc attest sign {value}`?"
        );
    }
    if let Some(suggestion) = closest_attest_subcommand(value) {
        return format!(
            "unknown attest subcommand '{value}'; did you mean `elephc attest {suggestion}`?"
        );
    }
    format!(
        "unknown attest subcommand '{value}'; run `elephc attest --help` to list subcommands"
    )
}

/// Returns the closest subcommand for a typo within a small edit distance.
fn closest_attest_subcommand(value: &str) -> Option<&'static str> {
    if value.is_empty() {
        return None;
    }
    let mut best = None;
    let mut best_distance = usize::MAX;
    for candidate in ATTEST_SUBCOMMANDS {
        let distance = edit_distance(value, candidate);
        if distance < best_distance {
            best_distance = distance;
            best = Some(candidate);
        }
    }
    (best_distance <= 3).then_some(best).flatten()
}

/// Returns the Levenshtein edit distance between two ASCII command names.
fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0; right.len() + 1];
    for (i, left_char) in left.iter().enumerate() {
        current[0] = i + 1;
        for (j, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != right_char);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

/// Parses `elephc attest keygen` arguments.
pub(crate) fn parse_keygen_args(args: &[String]) -> Result<ParseOutcome<KeygenCommand>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(ParseOutcome::Help(KEYGEN_HELP));
    }
    let mut out = None;
    let mut public_out = None;
    let mut force = false;
    let mut allow_in_project = false;
    let mut name: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix("--out=") {
            if name.is_some() {
                return Err("keygen NAME and --out are mutually exclusive".to_string());
            }
            out = Some(non_empty(value, "--out")?);
        } else if arg == "--out" {
            if name.is_some() {
                return Err("keygen NAME and --out are mutually exclusive".to_string());
            }
            out = Some(take_value(args, &mut index, "--out")?);
        } else if let Some(value) = arg.strip_prefix("--public-out=") {
            public_out = Some(non_empty(value, "--public-out")?);
        } else if arg == "--public-out" {
            public_out = Some(take_value(args, &mut index, "--public-out")?);
        } else if arg == "--force" {
            force = true;
        } else if arg == "--allow-in-project" {
            allow_in_project = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown option '{arg}'"));
        } else if out.is_some() || name.is_some() {
            return Err(format!("unexpected extra argument '{arg}'"));
        } else {
            name = Some(arg.clone());
        }
        index += 1;
    }
    Ok(ParseOutcome::Command(KeygenCommand {
        name,
        out,
        public_out,
        force,
        allow_in_project,
    }))
}

/// Parses `elephc attest sign` arguments.
pub(crate) fn parse_sign_args(args: &[String]) -> Result<ParseOutcome<SignCommand>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(ParseOutcome::Help(SIGN_HELP));
    }
    let mut binary = None;
    let mut record = None;
    let mut key = None;
    let mut attestation = None;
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
        } else if let Some(value) = arg.strip_prefix("--attestation=") {
            attestation = Some(non_empty(value, "--attestation")?);
        } else if arg == "--attestation" {
            attestation = Some(take_value(args, &mut index, "--attestation")?);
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
    let binary = binary.ok_or_else(|| "missing <binary>".to_string())?;
    let record = record.unwrap_or_else(|| {
        record::record_path(Path::new(&binary))
            .to_string_lossy()
            .into_owned()
    });
    Ok(ParseOutcome::Command(SignCommand {
        binary,
        record,
        key,
        attestation,
        allow_insecure_key_permissions,
    }))
}

/// Parses `elephc attest verify-statement` arguments.
pub(crate) fn parse_verify_statement_args(
    args: &[String],
) -> Result<ParseOutcome<VerifyStatementCommand>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(ParseOutcome::Help(VERIFY_STATEMENT_HELP));
    }
    let mut statement = None;
    let mut signature = None;
    let mut trusts = Vec::new();
    let mut require_keys = Vec::new();
    let mut at = None;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix("--signature=") {
            signature = Some(non_empty(value, "--signature")?);
        } else if arg == "--signature" {
            signature = Some(take_value(args, &mut index, "--signature")?);
        } else if let Some(value) = arg.strip_prefix("--trust=") {
            trusts.push(non_empty(value, "--trust")?);
        } else if arg == "--trust" {
            trusts.push(take_value(args, &mut index, "--trust")?);
        } else if let Some(value) = arg.strip_prefix("--require-key=") {
            require_keys.push(settings::required_key_id(value, None)?);
        } else if arg == "--require-key" {
            let value = take_value(args, &mut index, "--require-key")?;
            require_keys.push(settings::required_key_id(&value, None)?);
        } else if let Some(value) = arg.strip_prefix("--at=") {
            at = Some(parse_at(value)?);
        } else if arg == "--at" {
            at = Some(parse_at(&take_value(args, &mut index, "--at")?)?);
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
        trusts,
        require_keys,
        at,
        json,
    }))
}

/// Parses `elephc attest verify` arguments.
pub(crate) fn parse_verify_args(args: &[String]) -> Result<ParseOutcome<VerifyCommand>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(ParseOutcome::Help(VERIFY_HELP));
    }
    let mut binary = None;
    let mut attestation = None;
    let mut trusts = Vec::new();
    let mut require_keys = Vec::new();
    let mut require_algorithms = Vec::new();
    let mut record = None;
    let mut sources = None;
    let mut at = None;
    let mut in_toto = None;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix("--trust=") {
            trusts.push(non_empty(value, "--trust")?);
        } else if arg == "--trust" {
            trusts.push(take_value(args, &mut index, "--trust")?);
        } else if let Some(value) = arg.strip_prefix("--attestation=") {
            attestation = Some(non_empty(value, "--attestation")?);
        } else if arg == "--attestation" {
            attestation = Some(take_value(args, &mut index, "--attestation")?);
        } else if let Some(value) = arg.strip_prefix("--require-key=") {
            require_keys.push(settings::required_key_id(value, None)?);
        } else if arg == "--require-key" {
            let value = take_value(args, &mut index, "--require-key")?;
            require_keys.push(settings::required_key_id(&value, None)?);
        } else if let Some(value) = arg.strip_prefix("--require-algorithm=") {
            require_algorithms.push(non_empty(value, "--require-algorithm")?);
        } else if arg == "--require-algorithm" {
            require_algorithms.push(take_value(args, &mut index, "--require-algorithm")?);
        } else if let Some(value) = arg.strip_prefix("--record=") {
            record = Some(non_empty(value, "--record")?);
        } else if arg == "--record" {
            record = Some(take_value(args, &mut index, "--record")?);
        } else if let Some(value) = arg.strip_prefix("--sources=") {
            sources = Some(non_empty(value, "--sources")?);
        } else if arg == "--sources" {
            sources = Some(take_value(args, &mut index, "--sources")?);
        } else if let Some(value) = arg.strip_prefix("--at=") {
            at = Some(parse_at(value)?);
        } else if arg == "--at" {
            at = Some(parse_at(&take_value(args, &mut index, "--at")?)?);
        } else if let Some(value) = arg.strip_prefix("--in-toto=") {
            in_toto = Some(non_empty(value, "--in-toto")?);
        } else if arg == "--in-toto" {
            in_toto = Some(take_value(args, &mut index, "--in-toto")?);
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
        trusts,
        require_keys,
        require_algorithms,
        record,
        sources,
        at,
        in_toto,
        json,
    }))
}

/// Parses `elephc attest key-id` arguments.
pub(crate) fn parse_key_id_args(args: &[String]) -> Result<ParseOutcome<KeyIdCommand>, String> {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        return Ok(ParseOutcome::Help(KEY_ID_HELP));
    }
    let mut public = None;
    for arg in args {
        if arg.starts_with('-') {
            return Err(format!("unknown option '{arg}'"));
        }
        if public.is_some() {
            return Err(format!("unexpected extra argument '{arg}'"));
        }
        public = Some(arg.clone());
    }
    Ok(ParseOutcome::Command(KeyIdCommand {
        public: public.ok_or_else(|| "missing <public.pem>".to_string())?,
    }))
}

/// Parses a `--at` value as Unix seconds, a civil date, or an RFC 3339 UTC instant.
fn parse_at(value: &str) -> Result<u64, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(at_format_error(value));
    }
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.parse::<u64>().map_err(|_| at_format_error(value));
    }
    let (days, seconds_of_day) = if value.len() == 10
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
    {
        let Some((year, month, day)) = parse_civil_parts(value, 0)? else {
            return Err(at_format_error(value));
        };
        if !valid_civil_date(year, month, day) {
            return Err(at_date_error(value));
        }
        (days_from_civil(year, month, day), 0)
    } else if value.len() == 20
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
        && value.as_bytes()[10] == b'T'
        && value.as_bytes()[13] == b':'
        && value.as_bytes()[16] == b':'
        && value.as_bytes()[19] == b'Z'
    {
        let Some((year, month, day)) = parse_civil_parts(value, 0)? else {
            return Err(at_format_error(value));
        };
        if !valid_civil_date(year, month, day) {
            return Err(at_date_error(value));
        }
        let hour = parse_two_digits(value, 11).ok_or_else(|| at_format_error(value))?;
        let minute = parse_two_digits(value, 14).ok_or_else(|| at_format_error(value))?;
        let second = parse_two_digits(value, 17).ok_or_else(|| at_format_error(value))?;
        if hour > 23 || minute > 59 || second > 59 {
            return Err(at_date_error(value));
        }
        (
            days_from_civil(year, month, day),
            i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second),
        )
    } else {
        return Err(at_format_error(value));
    };
    if days < 0 {
        return Err(format!(
            "--at accepts only times on or after 1970-01-01T00:00:00Z; got '{value}'"
        ));
    }
    u64::try_from(days * 86_400 + seconds_of_day).map_err(|_| at_format_error(value))
}

/// Parses the `YYYY-MM-DD` prefix of a civil date, or returns `None` for a shape mismatch.
fn parse_civil_parts(value: &str, offset: usize) -> Result<Option<(i64, u32, u32)>, String> {
    let year = value
        .get(offset..offset + 4)
        .and_then(|part| part.parse::<i64>().ok());
    let month = value
        .get(offset + 5..offset + 7)
        .and_then(|part| part.parse::<u32>().ok());
    let day = value
        .get(offset + 8..offset + 10)
        .and_then(|part| part.parse::<u32>().ok());
    match (year, month, day) {
        (Some(year), Some(month), Some(day)) => Ok(Some((year, month, day))),
        _ => Ok(None),
    }
}

/// Parses two ASCII decimal digits at a fixed offset.
fn parse_two_digits(value: &str, offset: usize) -> Option<u32> {
    value.get(offset..offset + 2)?.parse::<u32>().ok()
}

/// Returns whether a civil date exists in the proleptic Gregorian calendar.
fn valid_civil_date(year: i64, month: u32, day: u32) -> bool {
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => return false,
    };
    day >= 1 && day <= days
}

/// Returns whether a year is a Gregorian leap year.
fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Converts a civil date to days since 1970-01-01 using Howard Hinnant's algorithm.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era =
        year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Reports an unparseable `--at` value with the accepted forms.
fn at_format_error(value: &str) -> String {
    format!(
        "--at accepts Unix seconds, YYYY-MM-DD, or YYYY-MM-DDTHH:MM:SSZ; got '{value}'"
    )
}

/// Reports a syntactically shaped `--at` value whose date fields are invalid.
fn at_date_error(value: &str) -> String {
    format!(
        "--at has an invalid date '{value}'; expected YYYY-MM-DD or YYYY-MM-DDTHH:MM:SSZ"
    )
}

/// Returns the next argument as a flag value, or a focused error.
///
/// A following flag is never consumed as a value: `--out --force` is a mistake, not a path
/// named `--force`. A value that genuinely starts with `-` is still available through the
/// `--flag=VALUE` form, which does not run this check.
fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    let value = args
        .get(*index)
        .ok_or_else(|| format!("missing value after {flag}"))?;
    if value.starts_with('-') {
        return Err(format!(
            "{flag} requires a value, not another option ('{value}'); use {flag}=VALUE to \
             pass a value that starts with '-'"
        ));
    }
    non_empty(value, flag)
}

/// Validates one `--require-key` value: a key id or a public key PEM path.
/// Rejects an empty flag value.
fn non_empty(value: &str, flag: &str) -> Result<String, String> {
    if value.is_empty() {
        Err(format!("{flag} requires a non-empty value"))
    } else {
        Ok(value.to_string())
    }
}

/// Runs one parsed `elephc attest` subcommand and returns its process exit code.
pub(crate) fn run_attest(command: AttestCommand) -> i32 {
    match command {
        AttestCommand::Keygen(command) => run_keygen(command),
        AttestCommand::Sign(command) => run_sign(command),
        AttestCommand::Verify(command) => run_verify(command),
        AttestCommand::VerifyStatement(command) => run_verify_statement(command),
        AttestCommand::KeyId(command) => run_key_id(command),
    }
}

/// Runs one parsed `keygen` command and returns its process exit code.
pub(crate) fn run_keygen(command: KeygenCommand) -> i32 {
    keygen::run(
        command.name.as_deref(),
        command.out.as_deref(),
        command.public_out.as_deref(),
        command.force,
        command.allow_in_project,
    )
}

/// Runs one parsed `sign` command and returns its process exit code.
pub(crate) fn run_sign(command: SignCommand) -> i32 {
    let environment = settings::Environment::from_process();
    let project = match settings::current_project() {
        Ok(project) => project,
        Err(error) => {
            let hint = report::hint_for_failure(super::EXIT_USAGE, &error);
            report::print_failure(&error, &hint, &[]);
            return super::EXIT_USAGE;
        }
    };
    let (config_key, root) = project
        .as_ref()
        .map(|found| (found.settings.key.as_deref(), Some(found.root.as_path())))
        .unwrap_or((None, None));
    let key = match settings::resolve_signing_key(
        command.key.as_deref(),
        environment.signing_key.as_ref().map(|value| value.as_str()),
        config_key,
        root,
    ) {
        Ok(Some(key)) => key,
        Ok(None) => {
            report::print_failure(
                "no signing key is configured",
                settings::MISSING_SIGNING_KEY_HINT,
                &[],
            );
            return super::EXIT_USAGE;
        }
        Err(error) => {
            let hint = report::hint_for_failure(super::EXIT_USAGE, &error);
            report::print_failure(&error, &hint, &[]);
            return super::EXIT_USAGE;
        }
    };
    if let Some(path) = key.path() {
        if let Some(warning) = location::inside_project_warning(path) {
            eprintln!("{warning}");
        }
    }
    attest::run(
        &command.binary,
        &command.record,
        &key,
        command.attestation.as_deref(),
        command.allow_insecure_key_permissions,
    )
}

/// Runs one parsed `verify-statement` command and returns its process exit code.
pub(crate) fn run_verify_statement(command: VerifyStatementCommand) -> i32 {
    external::run(
        &command.statement,
        &command.signature,
        &command.trusts,
        &command.require_keys,
        command.at,
        command.json,
    )
}

/// Runs one parsed `verify` command and returns its process exit code.
pub(crate) fn run_verify(command: VerifyCommand) -> i32 {
    verify::run(
        &command.binary,
        command.attestation.as_deref(),
        &command.trusts,
        &command.require_keys,
        &command.require_algorithms,
        command.record.as_deref(),
        command.sources.as_deref(),
        command.at,
        command.in_toto.as_deref(),
        command.json,
    )
}

/// Prints one public key's id and returns its process exit code.
pub(crate) fn run_key_id(command: KeyIdCommand) -> i32 {
    match crypto::load_public_key(Path::new(&command.public)) {
        Ok(public) => {
            println!("{}", public.key_id());
            super::EXIT_OK
        }
        Err(error) => {
            report::print_failure(
                &error,
                "pass an SPKI public key PEM, for example `elephc attest key-id <public.pem>`",
                &[],
            );
            super::EXIT_USAGE
        }
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins argument parsing, help handling, subcommand suggestions, `--at`
    //! formats, `--require-key` resolution and required flags.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Returns a process-unique public key file and its id.
    fn public_key_file(label: &str) -> (std::path::PathBuf, String) {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let private = crypto::PrivateKey::generate();
        let key_id = private.key_id();
        let path = std::env::temp_dir().join(format!(
            "elephc_attestation_cli_{}_{}_{}.pub",
            label,
            std::process::id(),
            id
        ));
        std::fs::write(
            &path,
            private.to_public_key_pem().expect("public key pem"),
        )
        .expect("write public key");
        (path, key_id)
    }

    /// Parses one sign command with split and equals forms.
    #[test]
    fn sign_parses_split_and_equals_forms() {
        let args = vec![
            "app".to_string(),
            "--record=app.build.json".to_string(),
            "--key".to_string(),
            "build.key".to_string(),
            "--attestation=app.attest.json".to_string(),
        ];
        let ParseOutcome::Command(command) = parse_sign_args(&args).expect("parse") else {
            panic!("expected command");
        };
        assert_eq!(command.binary, "app");
        assert_eq!(command.record, "app.build.json");
        assert_eq!(command.key.as_deref(), Some("build.key"));
        assert_eq!(command.attestation.as_deref(), Some("app.attest.json"));
        assert!(!command.allow_insecure_key_permissions);
    }

    /// Verifies the record defaults to `<binary>.build.json`.
    #[test]
    fn sign_defaults_the_record_beside_the_binary() {
        let args = vec![
            "dist/app".to_string(),
            "--key".to_string(),
            "build.key".to_string(),
        ];
        let ParseOutcome::Command(command) = parse_sign_args(&args).expect("parse") else {
            panic!("expected command");
        };
        assert_eq!(command.record, "dist/app.build.json");
        assert!(command.attestation.is_none());
    }

    /// Verifies the missing key is allowed: the key is resolved later from settings.
    #[test]
    fn sign_key_is_optional() {
        let ParseOutcome::Command(command) = parse_sign_args(&["app".to_string()]).expect("parse")
        else {
            panic!("expected command");
        };
        assert!(command.key.is_none());
    }

    /// Verifies verify accepts repeatable `--trust` and boolean `--json`.
    #[test]
    fn verify_parses_repeatable_trust_and_json() {
        let args = vec![
            "app".to_string(),
            "--trust".to_string(),
            "a.pub".to_string(),
            "--trust=b.toml".to_string(),
            "--require-algorithm".to_string(),
            "ML-DSA-87".to_string(),
            "--json".to_string(),
            "--sources".to_string(),
            ".".to_string(),
            "--in-toto".to_string(),
            "statement.json".to_string(),
        ];
        let ParseOutcome::Command(command) = parse_verify_args(&args).expect("parse") else {
            panic!("expected command");
        };
        assert_eq!(command.trusts, vec!["a.pub".to_string(), "b.toml".to_string()]);
        assert_eq!(command.require_algorithms, vec!["ML-DSA-87".to_string()]);
        assert!(command.json);
        assert_eq!(command.sources.as_deref(), Some("."));
        assert_eq!(command.in_toto.as_deref(), Some("statement.json"));
    }

    /// Verifies a retired SHA-256 `--require-key` id is a usage error.
    #[test]
    fn require_key_rejects_the_retired_sha256_prefix() {
        let args = vec![
            "app".to_string(),
            "--trust".to_string(),
            "a.pub".to_string(),
            "--require-key".to_string(),
            "ML-DSA-87:SHA256:deadbeef".to_string(),
        ];
        let error = parse_verify_args(&args).expect_err("legacy key id must fail");
        assert!(error.contains("SHA-384"), "{error}");
    }

    /// Verifies a SHA-384 `--require-key` id is accepted unchanged.
    #[test]
    fn require_key_accepts_the_sha384_form() {
        let id = format!("ML-DSA-87:SHA384:{}", "a".repeat(96));
        let args = vec![
            "app".to_string(),
            "--trust".to_string(),
            "a.pub".to_string(),
            "--require-key".to_string(),
            id.clone(),
        ];
        let ParseOutcome::Command(command) = parse_verify_args(&args).expect("parse") else {
            panic!("expected command");
        };
        assert_eq!(command.require_keys, vec![id]);
    }

    /// Verifies a public key path is resolved to its id while parsing.
    #[test]
    fn require_key_accepts_a_public_key_path() {
        let (path, id) = public_key_file("require-key");
        let args = vec![
            "app".to_string(),
            "--trust".to_string(),
            "a.pub".to_string(),
            "--require-key".to_string(),
            path.to_string_lossy().into_owned(),
        ];
        let ParseOutcome::Command(command) = parse_verify_args(&args).expect("parse") else {
            panic!("expected command");
        };
        assert_eq!(command.require_keys, vec![id]);
        let _ = std::fs::remove_file(&path);
    }

    /// Verifies an unreadable `--require-key` path names the path.
    #[test]
    fn require_key_rejects_an_unreadable_path() {
        let args = vec![
            "app".to_string(),
            "--trust".to_string(),
            "a.pub".to_string(),
            "--require-key".to_string(),
            "missing-public-key.pem".to_string(),
        ];
        let error = parse_verify_args(&args).expect_err("must fail");
        assert!(error.contains("missing-public-key.pem"), "{error}");
    }

    /// Parses keygen output paths, the force flag and the NAME shortcut.
    #[test]
    fn keygen_parses_paths_force_and_name() {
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

        let name = vec!["release".to_string()];
        let ParseOutcome::Command(command) = parse_keygen_args(&name).expect("parse name") else {
            panic!("expected keygen command");
        };
        assert_eq!(command.name.as_deref(), Some("release"));
        assert!(command.out.is_none());
        assert!(command.public_out.is_none());
        assert!(!command.allow_in_project);
    }

    /// Parses `--allow-in-project` and the default NAME (none, resolved to `release`).
    #[test]
    fn keygen_parses_allow_in_project() {
        let args = vec!["--allow-in-project".to_string()];
        let ParseOutcome::Command(command) = parse_keygen_args(&args).expect("parse") else {
            panic!("expected keygen command");
        };
        assert!(command.allow_in_project);
        assert!(command.name.is_none());
    }

    /// Rejects a keygen NAME combined with `--out`, and extra positionals.
    #[test]
    fn keygen_rejects_name_conflicts_and_extra_arguments() {
        let conflict = vec!["release".to_string(), "--out".to_string(), "x.key".to_string()];
        let error = parse_keygen_args(&conflict).expect_err("must fail");
        assert!(error.contains("mutually exclusive"), "{error}");
        let extra = vec!["first".to_string(), "second".to_string()];
        let error = parse_keygen_args(&extra).expect_err("must fail");
        assert!(error.contains("unexpected extra argument"), "{error}");
    }

    /// Parses a detached statement verification command with repeatable trust.
    #[test]
    fn verify_statement_parses_required_flags() {
        let args = vec![
            "statement.json".to_string(),
            "--signature".to_string(),
            "statement.sig".to_string(),
            "--trust".to_string(),
            "build.pub".to_string(),
            "--trust=keys.toml".to_string(),
        ];
        let ParseOutcome::Command(command) =
            parse_verify_statement_args(&args).expect("parse")
        else {
            panic!("expected command");
        };
        assert_eq!(command.statement, "statement.json");
        assert_eq!(command.signature, "statement.sig");
        assert_eq!(
            command.trusts,
            vec!["build.pub".to_string(), "keys.toml".to_string()]
        );
    }

    /// Parses the `verify-statement` key policy flags with split and equals forms.
    #[test]
    fn verify_statement_parses_key_policy_flags() {
        let (path, id) = public_key_file("statement-require-key");
        let args = vec![
            "statement.json".to_string(),
            "--signature".to_string(),
            "statement.sig".to_string(),
            "--trust".to_string(),
            "build.pub".to_string(),
            "--require-key".to_string(),
            path.to_string_lossy().into_owned(),
            "--at=1970-01-02".to_string(),
        ];
        let ParseOutcome::Command(command) =
            parse_verify_statement_args(&args).expect("parse")
        else {
            panic!("expected command");
        };
        assert_eq!(command.require_keys, vec![id]);
        assert_eq!(command.at, Some(86_400));

        let id = format!("ML-DSA-87:SHA384:{}", "a".repeat(96));
        let equals = vec![
            "statement.json".to_string(),
            "--signature".to_string(),
            "statement.sig".to_string(),
            format!("--require-key={id}"),
            "--at=0".to_string(),
        ];
        let ParseOutcome::Command(command) =
            parse_verify_statement_args(&equals).expect("parse equals")
        else {
            panic!("expected command");
        };
        assert_eq!(command.require_keys, vec![id]);
        assert_eq!(command.at, Some(0));
        let _ = std::fs::remove_file(&path);
    }

    /// Rejects a bad `--at` value for `verify-statement` like `verify` does.
    #[test]
    fn verify_statement_rejects_a_bad_at_value() {
        let args = vec![
            "statement.json".to_string(),
            "--signature".to_string(),
            "statement.sig".to_string(),
            "--at".to_string(),
            "not-a-date".to_string(),
        ];
        let error = parse_verify_statement_args(&args).expect_err("bad --at must fail");
        assert!(error.contains("--at accepts"), "{error}");
    }

    /// Rejects a missing detached-signature flag.
    #[test]
    fn verify_statement_requires_signature() {
        let error =
            parse_verify_statement_args(&["statement.json".to_string()]).expect_err("must fail");
        assert!(error.contains("--signature"), "{error}");
    }

    /// Parses a key-id invocation and rejects missing or extra paths.
    #[test]
    fn key_id_takes_exactly_one_public_key() {
        let ParseOutcome::Command(command) =
            parse_key_id_args(&["build.pub".to_string()]).expect("parse key-id")
        else {
            panic!("expected key-id command");
        };
        assert_eq!(command.public, "build.pub");
        assert!(parse_key_id_args(&[]).is_err());
        assert!(parse_key_id_args(&["a.pub".to_string(), "b.pub".to_string()]).is_err());
    }

    /// Verifies `--at` accepts Unix seconds and both documented UTC date forms.
    #[test]
    fn at_accepts_seconds_and_utc_dates() {
        assert_eq!(parse_at("0").expect("unix"), 0);
        assert_eq!(parse_at("86400").expect("unix day"), 86_400);
        assert_eq!(parse_at("1970-01-01").expect("date"), 0);
        assert_eq!(parse_at("1970-01-02").expect("date"), 86_400);
        assert_eq!(parse_at("1970-01-01T00:00:00Z").expect("rfc3339"), 0);
        assert_eq!(
            parse_at("2024-02-29T12:34:56Z").expect("leap day"),
            parse_at("2024-02-29").expect("leap date") + 12 * 3600 + 34 * 60 + 56
        );
        // Century rule: 2000 is a leap year (divisible by 400), 2100 is not.
        assert_eq!(
            parse_at("2000-02-29").expect("2000 is a leap year"),
            parse_at("2000-03-01").expect("the day after") - 86_400
        );
    }

    /// Verifies invalid dates and malformed timestamps are usage errors.
    #[test]
    fn at_rejects_invalid_dates_and_shapes() {
        for value in [
            "2024-13-01",
            "2024-02-30",
            "2023-02-29",
            "2100-02-29",
            "1900-02-29",
            "2024-00-10",
            "2024-01-00",
            "1970-01-01T24:00:00Z",
            "1970-01-01T00:60:00Z",
            "1970-01-01T00:00:60Z",
            "1969-12-31",
            "not-a-date",
            "1970-1-1",
        ] {
            let error = parse_at(value).expect_err(value);
            assert!(
                error.contains("invalid date") || error.contains("--at accepts"),
                "{value}: {error}"
            );
        }
    }

    /// A split-form flag never consumes the next option as its value.
    #[test]
    fn split_values_reject_a_following_flag() {
        let error = parse_keygen_args(&["--out".to_string(), "--force".to_string()])
            .expect_err("--force is not a path");
        assert!(error.contains("requires a value"), "{error}");
        assert!(error.contains("--out=VALUE"), "{error}");

        let ParseOutcome::Command(command) = parse_keygen_args(&[
            "--out=-literal-name.key".to_string(),
            "--force".to_string(),
        ])
        .expect("the equals form still accepts any value")
        else {
            panic!("expected keygen command");
        };
        assert_eq!(command.out.as_deref(), Some("-literal-name.key"));
        assert!(command.force);

        let error = parse_sign_args(&["--record".to_string()])
            .expect_err("a flag with no following argument must still fail");
        assert!(error.contains("missing value after --record"), "{error}");
    }

    /// Verifies an unknown subcommand suggests the closest command.
    #[test]
    fn unknown_subcommand_suggests_the_closest_one() {
        let error = parse_attest_args(&["verfy".to_string()]).expect_err("must fail");
        assert!(error.contains("attest verify"), "{error}");
        let error = parse_attest_args(&["keygenn".to_string()]).expect_err("must fail");
        assert!(error.contains("attest keygen"), "{error}");
    }

    /// Verifies an existing file is treated as a missing `sign` subcommand.
    #[test]
    fn unknown_subcommand_suggests_sign_for_a_file_path() {
        let path = std::env::temp_dir().join(format!(
            "elephc_attestation_cli_binary_{}",
            std::process::id()
        ));
        std::fs::write(&path, b"binary").expect("write binary fixture");
        let args = vec![path.to_string_lossy().into_owned()];
        let error = parse_attest_args(&args).expect_err("must fail");
        assert!(error.contains("attest sign"), "{error}");
        let _ = std::fs::remove_file(&path);
    }

    /// Verifies no arguments and `--help` both print the subcommand listing.
    #[test]
    fn attest_lists_subcommands() {
        assert!(matches!(
            parse_attest_args(&[]).expect("empty"),
            ParseOutcome::Help(ATTEST_HELP)
        ));
        assert!(matches!(
            parse_attest_args(&["--help".to_string()]).expect("help"),
            ParseOutcome::Help(ATTEST_HELP)
        ));
        assert!(matches!(
            parse_attest_args(&["keygen".to_string()]).expect("keygen"),
            ParseOutcome::Command(AttestCommand::Keygen(_))
        ));
        for subcommand in ATTEST_SUBCOMMANDS {
            let args = vec![subcommand.to_string(), "--help".to_string()];
            let outcome = parse_attest_args(&args).expect("subcommand help");
            assert!(matches!(outcome, ParseOutcome::Help(_)), "{subcommand}");
        }
    }

    /// Verifies help wins in any position within one subcommand.
    #[test]
    fn help_wins_in_any_position() {
        let outcome = parse_sign_args(&["--help".to_string(), "app".to_string()]).expect("help");
        assert!(matches!(outcome, ParseOutcome::Help(SIGN_HELP)));
        let outcome = parse_attest_args(&[
            "verify".to_string(),
            "--help".to_string(),
            "app".to_string(),
        ])
        .expect("help");
        assert!(matches!(outcome, ParseOutcome::Help(VERIFY_HELP)));
    }
}
