//! Purpose:
//! Harness for the php-src `ext/ftp` cases migrated into Rust tests: every case of
//! PHP 8.5.10, plus the cases PHP 8.6.0 added or changed.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext php_src_ftp`, through the test functions in
//!   `ftp_php_src_cases.rs`.
//!
//! Key details:
//! - Each case carries its PHP source inline. `require 'server.inc';` becomes the port
//!   of the in-process fake server (`tests/codegen/support/ftp_server.rs`), on the same
//!   line, so the line numbers php-src expects in diagnostics still hold.
//! - A case sets `server.inc` flags before the `require`; they arrive here as names and
//!   become the server scenario.
//! - A case that never requires `server.inc` runs without a server.
//! - Provenance and the test-only adaptations are in
//!   `tests/codegen/ftp_php_src/README.md`.

use elephc::php_version::PhpVersion;

use super::ftp_harness::{run_ftp_program, tls_identity};
use crate::ftp_server::FtpScenario;

#[path = "ftp_php_src_cases.rs"]
mod cases;

/// The statement every server-backed case starts its session with.
const REQUIRE_SERVER: &str = "require 'server.inc';";

/// Turns the `server.inc` flags a case assigns into the fake server's scenario.
fn scenario(flags: &[&str]) -> FtpScenario {
    let mut scenario = FtpScenario::default();
    for flag in flags {
        match *flag {
            "ssl" => scenario.tls = Some(tls_identity()),
            "bogus" => scenario.bogus = true,
            "bug27809" => scenario.bug27809 = true,
            "bug37799" => scenario.bug37799 = true,
            "bug39458" => scenario.bug39458 = true,
            "bug39583" => scenario.bug39583 = true,
            "bug7216" => scenario.bug7216 = true,
            "bug73457" => scenario.bug73457 = true,
            "bug77680" => scenario.bug77680 = true,
            "bug79100" => scenario.bug79100 = true,
            "bug80901" => scenario.bug80901 = true,
            "pasv_reply_at_buffer_end" => scenario.pasv_reply_at_buffer_end = true,
            other => panic!("unknown server.inc flag `{other}`"),
        }
    }
    scenario
}

/// Compiles one php-src case for `php_version`, runs it, and returns its merged output.
///
/// The program must exit successfully: no migrated case ends in an uncaught error, so a
/// crash cannot pass as an empty expectation.
pub(super) fn run_case(source: &str, flags: &[&str], php_version: PhpVersion) -> String {
    let needs_server = source.contains(REQUIRE_SERVER);
    assert!(
        needs_server || flags.is_empty(),
        "a case without server.inc cannot set server flags"
    );
    let source = source.replace(REQUIRE_SERVER, "$port = {PORT};");
    let run = run_ftp_program(&source, needs_server.then(|| scenario(flags)), php_version);
    assert!(
        run.success,
        "php-src ftp case failed\n--- output ---\n{}\n--- server ---\n{:#?}",
        run.output, run.commands
    );
    run.output
}
