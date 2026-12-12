//! Purpose:
//! End-to-end coverage of the `ssl` stream-context verification options on the `https://`
//! wrapper: each of `verify_peer`, `verify_peer_name`, `allow_self_signed`, `cafile` and `capath`
//! must act independently, like php's OpenSSL layer.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (mounted by `tests/codegen/io.rs`).
//!
//! Key details:
//! - An in-process rustls server (the root crate's dev-dependency, as for the other local HTTPS
//!   tests) serves a certificate from `tests/fixtures/tls`, so no external `openssl` binary is
//!   needed and no test can skip silently:
//!   `localhost-cert.pem` (self-signed, CN and SAN `localhost`), `expired-cert.pem` (self-signed,
//!   expired in 2020), `cn-only-cert.pem` (self-signed, CN `localhost`, no SAN) and
//!   `ca-signed-leaf-cert.pem` (SAN `localhost`, issued by `ca-cert.pem`; `other-ca-cert.pem` is an
//!   unrelated CA). Connecting by `localhost` is the "right name" case, by `127.0.0.1` the "wrong
//!   name" case.
//! - The expected `OK:`/`FAIL` outcomes were produced by running the very same PHP script under
//!   real `php` 8.5.10 against the same certificates (served by `openssl s_server`), case by case.
//! - One compiled binary is run once per case through `compile_and_run_capture_per_argv`; the case
//!   name selects which `ssl` options the script sets on the default stream context.
//! - Known divergence, deliberately not asserted: php also accepts a certificate whose CN matches
//!   even when it lists other SAN names; elephc grants the CN fallback only when the certificate
//!   has no SAN dNSName/iPAddress entry.

use super::*;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// PHP driver: `argv[1]` host, `argv[2]` port, `argv[3]` case name, `argv[4]` fixture directory,
/// `argv[5]` capath directory; prints `OK:<body>` or `FAIL`.
const DRIVER: &str = r#"<?php
$host = $argv[1];
$port = $argv[2];
$case = $argv[3];
$dir = $argv[4];
$capath = $argv[5];
$d = stream_context_get_default();
if ($case === 'ss_false') {
    stream_context_set_option($d, "ssl", "allow_self_signed", false);
} elseif ($case === 'ss_true') {
    stream_context_set_option($d, "ssl", "allow_self_signed", true);
} elseif ($case === 'vpn_false') {
    stream_context_set_option($d, "ssl", "verify_peer_name", false);
} elseif ($case === 'vp_false') {
    stream_context_set_option($d, "ssl", "verify_peer", false);
} elseif ($case === 'vp_false_vpn_false') {
    stream_context_set_option($d, "ssl", "verify_peer", false);
    stream_context_set_option($d, "ssl", "verify_peer_name", false);
} elseif ($case === 'ss_str_0') {
    stream_context_set_option($d, "ssl", "allow_self_signed", "0");
} elseif ($case === 'ss_str_1') {
    stream_context_set_option($d, "ssl", "allow_self_signed", "1");
} elseif ($case === 'ss_int_0') {
    stream_context_set_option($d, "ssl", "allow_self_signed", 0);
} elseif ($case === 'ss_true_vpn_false') {
    stream_context_set_option($d, "ssl", "allow_self_signed", true);
    stream_context_set_option($d, "ssl", "verify_peer_name", false);
} elseif ($case === 'ss_true_vp_false') {
    stream_context_set_option($d, "ssl", "allow_self_signed", true);
    stream_context_set_option($d, "ssl", "verify_peer", false);
} elseif ($case === 'vp_false_peername_ok') {
    stream_context_set_option($d, "ssl", "verify_peer", false);
    stream_context_set_option($d, "ssl", "peer_name", "localhost");
} elseif ($case === 'ss_true_peername_ok') {
    stream_context_set_option($d, "ssl", "allow_self_signed", true);
    stream_context_set_option($d, "ssl", "peer_name", "localhost");
} elseif ($case === 'ss_true_peername_bad') {
    stream_context_set_option($d, "ssl", "allow_self_signed", true);
    stream_context_set_option($d, "ssl", "peer_name", "other.example");
} elseif ($case === 'ca') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/ca-cert.pem");
} elseif ($case === 'ca_vpn_false') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/ca-cert.pem");
    stream_context_set_option($d, "ssl", "verify_peer_name", false);
} elseif ($case === 'ca_ss_true') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/ca-cert.pem");
    stream_context_set_option($d, "ssl", "allow_self_signed", true);
} elseif ($case === 'wrongca') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/other-ca-cert.pem");
} elseif ($case === 'wrongca_vp_false') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/other-ca-cert.pem");
    stream_context_set_option($d, "ssl", "verify_peer", false);
} elseif ($case === 'wrongca_vpn_false') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/other-ca-cert.pem");
    stream_context_set_option($d, "ssl", "verify_peer_name", false);
} elseif ($case === 'missingca') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/nope.pem");
} elseif ($case === 'missingca_vp_false') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/nope.pem");
    stream_context_set_option($d, "ssl", "verify_peer", false);
} elseif ($case === 'selfca') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/localhost-cert.pem");
} elseif ($case === 'selfca_vpn_false') {
    stream_context_set_option($d, "ssl", "cafile", $dir . "/localhost-cert.pem");
    stream_context_set_option($d, "ssl", "verify_peer_name", false);
} elseif ($case === 'capath') {
    stream_context_set_option($d, "ssl", "capath", $capath);
}
$r = @file_get_contents("https://" . $host . ":" . $port . "/index.html");
echo $r === false ? "FAIL" : "OK:" . $r;
"#;

/// A loopback TLS server answering every connection with `hello-tls`; stopped when dropped.
struct TlsServer {
    port: u16,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for TlsServer {
    /// Signals the accept loop to end and waits for it.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Absolute path of the TLS fixture directory.
fn fixtures_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tls")
}

/// Starts a rustls server presenting the named fixture certificate and key.
fn start_tls_server(cert: &str, key: &str) -> TlsServer {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cert_pem = std::fs::read(fixtures_dir().join(cert)).expect("read the fixture certificate");
    let key_pem = std::fs::read(fixtures_dir().join(key)).expect("read the fixture key");
    let certs = rustls_pemfile::certs(&mut cert_pem.as_slice())
        .collect::<Result<Vec<_>, _>>()
        .expect("parse the fixture certificate");
    let key = rustls_pemfile::private_key(&mut key_pem.as_slice())
        .expect("parse the fixture key")
        .expect("the fixture key is present");
    let config = Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .expect("build the TLS server config"),
    );
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind a loopback port");
    listener.set_nonblocking(true).expect("make the listener non-blocking");
    let port = listener.local_addr().expect("read the bound port").port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let join = std::thread::spawn(move || {
        while !stop_flag.load(Ordering::SeqCst) {
            let Ok((mut tcp, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            let _ = tcp.set_nonblocking(false);
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(2)));
            let Ok(conn) = rustls::ServerConnection::new(Arc::clone(&config)) else {
                continue;
            };
            let mut tls = rustls::StreamOwned::new(conn, &mut tcp);
            // A client that rejects the certificate aborts the handshake: the read fails.
            let mut request = [0u8; 1024];
            if tls.read(&mut request).is_ok() {
                let body = b"hello-tls";
                let head = format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
                let _ = tls.write_all(head.as_bytes());
                let _ = tls.write_all(body);
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
        }
    });
    TlsServer { port, stop, join: Some(join) }
}

/// A scratch capath directory holding the test CA under its OpenSSL subject-hash name
/// (`ee07d9fa.0`, the `openssl x509 -subject_hash` of `ca-cert.pem`) and removed on drop.
struct CaPath(std::path::PathBuf);

impl CaPath {
    /// Creates the directory with a copy of the test CA.
    fn new() -> CaPath {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "elephc_tls_capath_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create the capath directory");
        std::fs::copy(fixtures_dir().join("ca-cert.pem"), dir.join("ee07d9fa.0"))
            .expect("copy the CA into the capath directory");
        CaPath(dir)
    }
}

impl Drop for CaPath {
    /// Removes the scratch directory.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs every `(case, expected)` pair against the server, connecting to `host`.
fn run_cases(server: &TlsServer, host: &str, cases: &[(&str, &str)]) {
    let port = server.port.to_string();
    let fixtures = fixtures_dir().to_string_lossy().into_owned();
    let capath = CaPath::new();
    let capath_dir = capath.0.to_string_lossy().into_owned();
    let argvs: Vec<Vec<&str>> = cases
        .iter()
        .map(|(case, _)| {
            vec![host, port.as_str(), *case, fixtures.as_str(), capath_dir.as_str()]
        })
        .collect();
    let argv_refs: Vec<&[&str]> = argvs.iter().map(|a| a.as_slice()).collect();
    let outputs = compile_and_run_capture_per_argv(DRIVER, &argv_refs);
    for ((case, expected), actual) in cases.iter().zip(outputs) {
        assert_eq!(
            actual.stdout, *expected,
            "host {host}, case {case}: elephc differs from php 8.5.10 (stderr: {})",
            actual.stderr
        );
    }
}

/// Self-signed certificate, connected by the name it is issued for. `allow_self_signed` (true or
/// "1") alone accepts it; `verify_peer=false` accepts it; `verify_peer_name=false` alone does
/// not; falsy spellings (`false`, "0", 0) relax nothing.
#[test]
fn test_https_self_signed_certificate_right_name() {
    let server = start_tls_server("localhost-cert.pem", "localhost-key.pem");
    run_cases(
        &server,
        "localhost",
        &[
            ("default", "FAIL"),
            ("ss_false", "FAIL"),
            ("ss_true", "OK:hello-tls"),
            ("vpn_false", "FAIL"),
            ("vp_false", "OK:hello-tls"),
            ("vp_false_vpn_false", "OK:hello-tls"),
            ("ss_str_0", "FAIL"),
            ("ss_str_1", "OK:hello-tls"),
            ("ss_int_0", "FAIL"),
            ("ss_true_vpn_false", "OK:hello-tls"),
            ("ss_true_vp_false", "OK:hello-tls"),
            ("vp_false_peername_ok", "OK:hello-tls"),
            ("ss_true_peername_ok", "OK:hello-tls"),
            ("ss_true_peername_bad", "FAIL"),
            ("selfca", "OK:hello-tls"),
            ("selfca_vpn_false", "OK:hello-tls"),
        ],
    );
}

/// Self-signed certificate, connected by a name it is not issued for (`127.0.0.1`).
/// `allow_self_signed` and `verify_peer=false` each leave the name check on, so only
/// `verify_peer_name=false` together with a chain relaxation succeeds; `peer_name` redirects the
/// name check to the issued name.
#[test]
fn test_https_self_signed_certificate_wrong_name() {
    let server = start_tls_server("localhost-cert.pem", "localhost-key.pem");
    run_cases(
        &server,
        "127.0.0.1",
        &[
            ("default", "FAIL"),
            ("ss_false", "FAIL"),
            ("ss_true", "FAIL"),
            ("vpn_false", "FAIL"),
            ("vp_false", "FAIL"),
            ("vp_false_vpn_false", "OK:hello-tls"),
            ("ss_str_0", "FAIL"),
            ("ss_str_1", "FAIL"),
            ("ss_int_0", "FAIL"),
            ("ss_true_vpn_false", "OK:hello-tls"),
            ("ss_true_vp_false", "FAIL"),
            ("vp_false_peername_ok", "OK:hello-tls"),
            ("ss_true_peername_ok", "OK:hello-tls"),
            ("ss_true_peername_bad", "FAIL"),
            ("selfca", "FAIL"),
            ("selfca_vpn_false", "OK:hello-tls"),
        ],
    );
}

/// An expired self-signed certificate: `allow_self_signed` never forgives expiry (even with the
/// name check off); only skipping the chain check (`verify_peer=false`) does.
#[test]
fn test_https_expired_self_signed_certificate() {
    let server = start_tls_server("expired-cert.pem", "expired-key.pem");
    run_cases(
        &server,
        "localhost",
        &[
            ("default", "FAIL"),
            ("ss_true", "FAIL"),
            ("ss_true_vpn_false", "FAIL"),
            ("vp_false", "OK:hello-tls"),
            ("vp_false_vpn_false", "OK:hello-tls"),
            ("ss_int_0", "FAIL"),
        ],
    );
}

/// CA-signed leaf for `localhost`, connected by `localhost` with a `cafile`/`capath` trust store:
/// the store replaces the built-in roots, `verify_peer=false` skips loading it, and a relaxation
/// next to it still acts only on its own check.
#[test]
fn test_https_cafile_and_capath_right_name() {
    let server = start_tls_server("ca-signed-leaf-cert.pem", "ca-signed-leaf-key.pem");
    run_cases(
        &server,
        "localhost",
        &[
            ("default", "FAIL"),
            ("ca", "OK:hello-tls"),
            ("ca_vpn_false", "OK:hello-tls"),
            ("ca_ss_true", "OK:hello-tls"),
            ("wrongca", "FAIL"),
            ("wrongca_vp_false", "OK:hello-tls"),
            ("wrongca_vpn_false", "FAIL"),
            ("missingca", "FAIL"),
            ("missingca_vp_false", "OK:hello-tls"),
            ("capath", "OK:hello-tls"),
        ],
    );
}

/// The same CA-signed leaf reached by `127.0.0.1` (wrong name): the right `cafile` alone fails on
/// the name, `verify_peer_name=false` next to it succeeds (internal CA, access by IP), and a wrong
/// or missing trust store with `verify_peer=false` still fails on the name.
#[test]
fn test_https_cafile_and_capath_wrong_name() {
    let server = start_tls_server("ca-signed-leaf-cert.pem", "ca-signed-leaf-key.pem");
    run_cases(
        &server,
        "127.0.0.1",
        &[
            ("default", "FAIL"),
            ("ca", "FAIL"),
            ("ca_vpn_false", "OK:hello-tls"),
            ("ca_ss_true", "FAIL"),
            ("wrongca", "FAIL"),
            ("wrongca_vp_false", "FAIL"),
            ("wrongca_vpn_false", "FAIL"),
            ("missingca", "FAIL"),
            ("missingca_vp_false", "FAIL"),
            ("capath", "FAIL"),
        ],
    );
}

/// A self-signed certificate with a CN but no subjectAltName: php matches the host name against
/// the CN, so `localhost` is accepted (with `allow_self_signed`) and `127.0.0.1` is not.
#[test]
fn test_https_common_name_fallback_without_san() {
    let server = start_tls_server("cn-only-cert.pem", "cn-only-key.pem");
    run_cases(
        &server,
        "localhost",
        &[
            ("default", "FAIL"),
            ("ss_true", "OK:hello-tls"),
            ("ss_true_vpn_false", "OK:hello-tls"),
            ("vp_false", "OK:hello-tls"),
        ],
    );
    run_cases(
        &server,
        "127.0.0.1",
        &[
            ("default", "FAIL"),
            ("ss_true", "FAIL"),
            ("ss_true_vpn_false", "OK:hello-tls"),
            ("vp_false", "FAIL"),
        ],
    );
}

/// Option values formatted from ints and floats must be owned by the context: a later conversion
/// reuses the formatting buffer, which used to rewrite earlier values (`allow_self_signed => 0`
/// read back as "5"). Expected output from `php` 8.5.10 (which prints the same text via `echo`).
#[test]
fn test_context_option_values_do_not_alias_the_format_buffer() {
    let out = compile_and_run(
        r#"<?php
$d = stream_context_get_default();
stream_context_set_option($d, "ssl", "a", 0);
stream_context_set_option($d, "ssl", "b", 5);
stream_context_set_option($d, "ssl", "c", 1.5);
stream_context_set_option($d, "ssl", "d", false);
stream_context_set_option($d, "ssl", "e", true);
$o = stream_context_get_options($d)["ssl"];
echo $o["a"], "|", $o["b"], "|", $o["c"], "|", $o["d"], "|", $o["e"];
"#,
    );
    assert_eq!(out, "0|5|1.5||1");
}
