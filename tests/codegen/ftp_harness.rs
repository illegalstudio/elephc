//! Purpose:
//! Shared runner for the `ext/ftp` codegen tests: starts the in-process fake FTP server,
//! compiles one PHP program against its port, runs it, and returns the program's merged
//! output together with the commands the server received.
//!
//! Called from:
//! - `tests/codegen/ftp.rs` and `tests/codegen/ftp_php_src.rs`.
//!
//! Key details:
//! - The server is `tests/codegen/support/ftp_server.rs`, the Rust port of php-src's
//!   `ext/ftp/tests/server.inc`. It is bound before the compile starts and serves one
//!   control connection, so a program connects whenever it is ready.
//! - Every program runs in its own directory, which is also the server's `files_dir`:
//!   an upload of `__FILE__` is compared against the `test.php` the fixture pipeline
//!   wrote there, as `server.inc` compares against `__DIR__`.
//! - The source names the control port as `{PORT}`.
//! - stdout and stderr are merged in write order because PHP displays diagnostics on
//!   the same stream as output. PHP prints a blank line before a displayed diagnostic
//!   and elephc's runtime does not; `php_display` restores that separator without
//!   changing any diagnostic text.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use elephc::php_version::PhpVersion;

use crate::codegen::io::streams::{TEST_HTTPS_CERT_PEM, TEST_HTTPS_KEY_PEM};
use crate::ftp_server::{FtpScenario, FtpServer, FtpTls};
use crate::support::*;

/// Unique work-directory counter.
static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

/// What one program printed and what its server saw.
pub(super) struct FtpRun {
    /// stdout and stderr in write order, with `\r\n` kept as the program wrote it.
    pub(super) output: String,
    /// Whether the program exited with status 0.
    pub(super) success: bool,
    /// The command lines the server received, plus notes prefixed with `!`.
    pub(super) commands: Vec<String>,
}

impl FtpRun {
    /// Returns the server's command log with the client's ephemeral data port masked:
    /// `PORT 127,0,0,1,p1,p2` reads `PORT *` and `EPRT |2|::1|port|` reads
    /// `EPRT |2|::1|*|`.
    pub(super) fn masked_commands(&self) -> Vec<String> {
        self.commands
            .iter()
            .map(|line| {
                if line.starts_with("PORT ") {
                    "PORT *".to_string()
                } else if let Some(rest) = line.strip_prefix("EPRT |2|::1|") {
                    let tail = rest.trim_start_matches(|ch: char| ch.is_ascii_digit());
                    format!("EPRT |2|::1|*{tail}")
                } else {
                    line.clone()
                }
            })
            .collect()
    }
}

/// The TLS identity the fake server presents when a scenario enables TLS.
pub(super) fn tls_identity() -> FtpTls {
    FtpTls {
        cert_pem: TEST_HTTPS_CERT_PEM,
        key_pem: TEST_HTTPS_KEY_PEM,
    }
}

/// Creates a fresh work directory for one program.
fn make_work_dir() -> PathBuf {
    let index = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "elephc_ftp_case_{}_{:?}_{index}",
        std::process::id(),
        std::thread::current().id(),
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create ftp fixture directory");
    dir
}

/// Compiles `source` for `php_version` and runs it against a server playing `scenario`.
///
/// `{PORT}` in the source becomes the server's control port, and the scenario's
/// `files_dir` becomes the program's directory. Pass `None` for a program that needs
/// no server.
pub(super) fn run_ftp_program(
    source: &str,
    scenario: Option<FtpScenario>,
    php_version: PhpVersion,
) -> FtpRun {
    let dir = make_work_dir();
    let server = scenario.map(|mut scenario| {
        scenario.files_dir = Some(dir.clone());
        FtpServer::start(scenario)
    });
    let port = server.as_ref().map_or(0, FtpServer::port);
    let source = source.replace("{PORT}", &port.to_string());

    let (user_asm, runtime_asm, requirements) =
        compile_source_to_asm_with_defines_repr_and_php_version(
            &source,
            &dir,
            &HashSet::new(),
            8_388_608,
            false,
            false,
            default_null_repr(),
            php_version,
        );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let program = assemble_and_run_capture_merged(
        &user_asm,
        &runtime_obj,
        &dir,
        &requirements,
        &default_link_paths(),
        &[],
    );
    let commands = server.map(FtpServer::shutdown).unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);
    FtpRun {
        output: program.stdout,
        success: program.success,
        commands,
    }
}

/// Runs a program on the default PHP profile against a server playing `scenario`,
/// asserting it exited successfully.
pub(super) fn run_ftp(source: &str, scenario: FtpScenario) -> FtpRun {
    let run = run_ftp_program(source, Some(scenario), PhpVersion::default());
    assert!(
        run.success,
        "ftp fixture failed\n--- output ---\n{}\n--- server ---\n{:#?}",
        run.output, run.commands
    );
    run
}

/// Rewrites program output the way PHP's CLI displays it: `\r\n` becomes `\n` and a
/// blank line separates a diagnostic from the output before it.
pub(super) fn php_display(output: &str) -> String {
    const LEVELS: &[&str] = &[
        "Deprecated: ",
        "Warning: ",
        "Notice: ",
        "Fatal error: ",
        "Parse error: ",
        "Recoverable fatal error: ",
    ];
    let unix = output.replace("\r\n", "\n");
    let mut result = String::with_capacity(unix.len());
    for (index, line) in unix.split_inclusive('\n').enumerate() {
        let diagnostic = LEVELS.iter().any(|level| line.starts_with(level));
        if diagnostic && index > 0 && !result.ends_with("\n\n") {
            result.push('\n');
        }
        result.push_str(line);
    }
    result
}

/// Compiles a php-src `--EXPECTF--` pattern into an anchored regular expression.
///
/// `%r...%r` embeds a raw regular expression, as php-src's `run-tests.php` allows.
fn expectf_regex(pattern: &str) -> Result<regex::Regex, String> {
    let mut regex = String::from("(?s)^");
    let mut rest = pattern;
    while let Some(at) = rest.find('%') {
        regex.push_str(&regex::escape(&rest[..at]));
        let mut after = rest[at + 1..].chars();
        let Some(specifier) = after.next() else {
            return Err("trailing '%'".to_string());
        };
        rest = after.as_str();
        match specifier {
            '%' => regex.push('%'),
            's' => regex.push_str("[^\\n]+"),
            'S' => regex.push_str("[^\\n]*"),
            'a' => regex.push_str("[\\s\\S]+"),
            'A' => regex.push_str("[\\s\\S]*"),
            'w' => regex.push_str("\\s*"),
            'd' => regex.push_str("[0-9]+"),
            'i' => regex.push_str("[+-]?[0-9]+"),
            'x' => regex.push_str("[0-9a-fA-F]+"),
            'c' => regex.push('.'),
            'e' => regex.push_str("[/\\\\]"),
            'r' => {
                let Some(end) = rest.find("%r") else {
                    return Err("unterminated %r block".to_string());
                };
                regex.push_str(&format!("(?:{})", &rest[..end]));
                rest = &rest[end + 2..];
            }
            other => return Err(format!("unsupported %{other} placeholder")),
        }
    }
    regex.push_str(&regex::escape(rest));
    regex.push('$');
    regex::Regex::new(&regex).map_err(|error| error.to_string())
}

/// Asserts that `actual` equals a php-src `--EXPECT--` section as PHP displays it.
pub(super) fn assert_expect(actual: &str, expected: &str) {
    let actual = php_display(actual);
    assert_eq!(
        actual.trim(),
        expected.replace("\r\n", "\n").trim(),
        "--- actual ---\n{actual}"
    );
}

/// Asserts that `actual` matches a php-src `--EXPECTF--` section as PHP displays it.
pub(super) fn assert_expectf(actual: &str, expected: &str) {
    let actual = php_display(actual);
    let pattern = expected.replace("\r\n", "\n");
    let regex = expectf_regex(pattern.trim())
        .unwrap_or_else(|error| panic!("invalid EXPECTF pattern {pattern:?}: {error}"));
    assert!(
        regex.is_match(actual.trim()),
        "--- pattern ---\n{pattern}\n--- actual ---\n{actual}"
    );
}

/// The `--EXPECTF--` matcher expands placeholders, embeds `%r` blocks verbatim and
/// escapes everything else.
#[test]
fn expectf_matcher_expands_placeholders_and_raw_blocks() {
    let warning = expectf_regex("Warning: ftp_login(): %rdummy|bogus msg%r in %stest.php on line 8")
        .expect("valid pattern");
    assert!(warning.is_match("Warning: ftp_login(): bogus msg in /tmp/x/test.php on line 8"));
    assert!(warning.is_match("Warning: ftp_login(): dummy in /tmp/x/test.php on line 8"));
    assert!(!warning.is_match("Warning: ftp_login(): other in /tmp/x/test.php on line 8"));
    assert!(!warning.is_match("Warning: ftp_login(): dummy in /tmp/x/test.php on line 9"));
    let literal = expectf_regex("a.b (1) %d%%").expect("valid pattern");
    assert!(literal.is_match("a.b (1) 50%"));
    assert!(!literal.is_match("aXb (1) 50%"));
    assert!(expectf_regex("%q").is_err());
}

/// `php_display` restores the blank line PHP prints before a diagnostic, once.
#[test]
fn php_display_separates_diagnostics() {
    assert_eq!(
        php_display("bool(true)\r\nWarning: x in y on line 1\nbool(false)\n"),
        "bool(true)\n\nWarning: x in y on line 1\nbool(false)\n"
    );
    assert_eq!(php_display("Warning: first\nok\n"), "Warning: first\nok\n");
    assert_eq!(php_display("a\n\nWarning: b\n"), "a\n\nWarning: b\n");
}

/// The command log masks the client's data port in both address families and keeps
/// every other line, notes included.
#[test]
fn masked_commands_hide_only_the_data_port() {
    let run = FtpRun {
        output: String::new(),
        success: true,
        commands: vec![
            "USER user".to_string(),
            "PORT 127,0,0,1,196,211".to_string(),
            "EPRT |2|::1|53825|".to_string(),
            "!data TLS resumed=true".to_string(),
        ],
    };
    assert_eq!(
        run.masked_commands(),
        ["USER user", "PORT *", "EPRT |2|::1|*|", "!data TLS resumed=true"]
    );
}
