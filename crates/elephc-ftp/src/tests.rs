//! Purpose:
//! Bridge tests for the `elephc_ftp` C ABI against the in-process fake FTP server,
//! covering the same scenarios as php-src's `ext/ftp/tests`.
//!
//! Called from:
//! - `cargo test -p elephc-ftp` through Rust's test harness.
//!
//! Key details:
//! - Each test drives the ABI exactly as the compiler's prelude does: explicit
//!   lengths in, the thread-local output buffer out, warnings drained per call.
//! - The server is `tests/codegen/support/ftp_server.rs`, mounted by path, so the
//!   bridge and the compiled-PHP tests agree on one server.
//! - Expected warning texts for timeouts come from the C library and differ
//!   between platforms, so those assertions only require a "timed out" message.

use std::ffi::c_char;

use crate::abi::*;
use crate::ftp_server::{FtpScenario, FtpServer, FtpTls};

/// The self-signed `CN=elephc-test` certificate also used by the compiler's
/// HTTPS fixtures (`TEST_HTTPS_CERT_PEM` in `tests/codegen/io/streams.rs`); keep
/// the two copies identical so they expire together.
const TEST_CERT_PEM: &str = "\
-----BEGIN CERTIFICATE-----
MIIDDTCCAfWgAwIBAgIUYwEnFCptGtZ9bISKGHSDDyDeR78wDQYJKoZIhvcNAQEL
BQAwFjEUMBIGA1UEAwwLZWxlcGhjLXRlc3QwHhcNMjYwNjAxMTQzMzMzWhcNMzYw
NTI5MTQzMzMzWjAWMRQwEgYDVQQDDAtlbGVwaGMtdGVzdDCCASIwDQYJKoZIhvcN
AQEBBQADggEPADCCAQoCggEBALEueBZ5lUAbSBPd5gj6DdreVaIUC1sTKaOtK32f
gEgo8f+OvI7x0xZSB75t07Kz4luusaq1iYKegF61P8gI0ZpaNkj6uLVowj+Pu8/+
AMPrr11i38P701YLNvcOf4QWOnoDlRsjyzR+w4XbQmeNRrT1yUwkUQf64rZ3OkrD
tk4+VLizdj/eeoEXezGO/HzEY4vyFHA0ZC4GDT0yfjh77NOi7rY+7yr1DdbYzon/
JkPw3fV25m7StGsgr/a3i4ghVXUze88XSAYHWANUMmyJc2kxX33EAWB30n5yy0DN
ikN8emJqsRhpVU4MwlnD+5tPVBz9rgdXE8++I5i5uUvX65UCAwEAAaNTMFEwHQYD
VR0OBBYEFKx0E1bLjEIQqIzIzj0qhgpMIg0WMB8GA1UdIwQYMBaAFKx0E1bLjEIQ
qIzIzj0qhgpMIg0WMA8GA1UdEwEB/wQFMAMBAf8wDQYJKoZIhvcNAQELBQADggEB
AKeskQbHp//yz/LEJWqa2uCKB+05Uutg/yauByw2JGvFIdpGMXtOeFYh6PlbhVQL
rijdbW0mI0W2slefK6xsCJxFGfQY3daL2pLgoJSU0nkW7WkZh0ao292letIR9vFR
8cULtOtZZUSl8lq6Xt51mdUcCvAJgNctEI/+58YyDZBrUf0hKSjAQ2MGuZsHr8xT
S5TYFmrdKicmU53hVXsNgsCDmqENsZqP99zgqikvcrd1qfJQ95N/7thuSJtBJydk
IxMlsDmy7cFWp8ts9w+WvdxpGeZAs1M7I2N2SqTuHYVh3SJCrdA1rwtJZKTsctUJ
rmggbINQyJdm1RdcppwbOqA=
-----END CERTIFICATE-----
";

/// The private key of [`TEST_CERT_PEM`].
const TEST_KEY_PEM: &str = "\
-----BEGIN PRIVATE KEY-----
MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCxLngWeZVAG0gT
3eYI+g3a3lWiFAtbEymjrSt9n4BIKPH/jryO8dMWUge+bdOys+JbrrGqtYmCnoBe
tT/ICNGaWjZI+ri1aMI/j7vP/gDD669dYt/D+9NWCzb3Dn+EFjp6A5UbI8s0fsOF
20JnjUa09clMJFEH+uK2dzpKw7ZOPlS4s3Y/3nqBF3sxjvx8xGOL8hRwNGQuBg09
Mn44e+zTou62Pu8q9Q3W2M6J/yZD8N31duZu0rRrIK/2t4uIIVV1M3vPF0gGB1gD
VDJsiXNpMV99xAFgd9J+cstAzYpDfHpiarEYaVVODMJZw/ubT1Qc/a4HVxPPviOY
ublL1+uVAgMBAAECggEAKW0fAMo+njWCvbplHXYxpRnU1cdv/ERXuQA1KfMQEE8a
fdEGvzlFTHOzgc+17pNmel83BR3a3+JlSz9/gSqmrzsmdBvC8g9jU28sz22pCiXh
46jJfs4zVGvc1xjZsa1s0LhjtWvCCC0XVAW22fVLMeZBwX7AP2hmd5ka1P47csF2
aDIPRPuWWCMse7u/31bJIpLOTJwLe1KmOsrk8IaQcjPUYC+WCA84N3QUwVUMVXvR
31bYy2s2fLZ/pO4EYCHJ2TDXuUSL4JYQ9ru7FPNWyGQo8cuTBexDWMiRb8qxFYNl
U5pAJuk4Om2v3CqIgCLK2PQB/lPrJkcUPEN4P5SGgQKBgQDeZux9GFcYpwZKTAr2
4rPU7ovCNTgAGyNh+5u/xaJ/6zNYDKH+EQujM35JhZR114nHYvigTzUj2VyTPMEq
ncyYoG+7sj99QqMNqIXK+d22UeYWmbSw/jf1XDzC7UHWXASViw/kL1y/jP4NXSjf
dAxSahyRnP+aYYNXAsmRWsV2YQKBgQDL8rUFs1nzX6WfHRQ5zzcPAF9XAGwkVKzQ
OKHCHfyLN9sfCnJrSOd1DU3JEwWZ6Qzl+BwAavaqDHY8PsV0pMtKSfO77yDZVFeE
ZdrJeQMv44DszZjZK/J9Vd7JDR+6Yg49+P4l438KrMsbIp/PaEe34ApgwfzU1LB5
XOORMcPZtQKBgQCk7CAc1+rmbh19BQzwbca7dTYQi1R+x6EibOnfeRh60Zieh6es
90jw+iOBM9yW0oHqaJtEjdgzQGGlEd2Q07m/yOFyh8kLA1pUq46jqUzfgbYlNlBH
HA21FnQ8fKJg6pW/q4LaTMDzjwNqN5YytiTZDLUoygrFmeBCqt98uZpKoQKBgB7W
5pSkGDf7AJpc1VAgi1zTW5dWUwPzYeZiieNGkYejvJinBcI/VfCXQGnlXHV3jiHA
MMvHYOE53S8i9sy6lpr3L8n9UORMIqe8lybcC6VUK4yjUjeUs6hMMdIJEAEpDqpE
Wnn0OqOsmVHTHINKa33cfPVAoDC2sLDJYQf1lH35AoGAd0pIqclrFb1a4Fbpq8TM
jgOspoq2Sjj+5724t8sFeg7SRMdTkA/8M1t4FsY9TNhDSI2vi6cu9013EcfVGlUB
MYQgldWOaXCRMQsHgapn+orK7iF89zA+4UDACVNiHEYS9q8CGynLckruklWdiyi3
6NdfPEjH08mFJU5npyEEa7Q=
-----END PRIVATE KEY-----
";

/// Returns the TLS identity of the fake server.
pub(super) fn identity() -> FtpTls {
    FtpTls {
        cert_pem: TEST_CERT_PEM,
        key_pem: TEST_KEY_PEM,
    }
}

/// Splits a byte string into the pointer and length pair the ABI takes.
fn arg(text: &[u8]) -> (*const c_char, i64) {
    (text.as_ptr().cast(), text.len() as i64)
}

/// Copies this thread's output buffer.
fn out() -> Vec<u8> {
    let len = elephc_ftp_out_len() as usize;
    if len == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(elephc_ftp_out_ptr(), len) }.to_vec()
}

/// Drains this thread's pending warnings.
fn warnings() -> Vec<String> {
    let mut drained = Vec::new();
    while elephc_ftp_warning_next() >= 0 {
        drained.push(String::from_utf8_lossy(&out()).to_string());
    }
    drained
}

/// Returns the last reply text of `handle`.
fn response(handle: i64) -> String {
    elephc_ftp_response(handle);
    String::from_utf8_lossy(&out()).to_string()
}

/// The `PHP_VERSION_ID` of the default profile, which the tests connect with.
const PHP_85: i64 = 80500;

/// Opens a control connection to `port` on the IPv4 loopback address.
fn connect_port(port: u16, timeout: i64, ssl: bool) -> i64 {
    connect_port_as(port, timeout, ssl, PHP_85)
}

/// Opens a control connection for a program compiled for the given PHP profile.
fn connect_port_as(port: u16, timeout: i64, ssl: bool, php_version: i64) -> i64 {
    let (host, host_len) = arg(b"127.0.0.1");
    unsafe {
        elephc_ftp_connect(host, host_len, i64::from(port), timeout, ssl as i64, php_version)
    }
}

/// Opens a plain control connection to `server` with php-src's default timeout.
fn connect(server: &FtpServer) -> i64 {
    let handle = connect_port(server.port(), 90, false);
    assert!(handle > 0, "connect failed: {:?}", warnings());
    handle
}

/// Logs in on `handle`.
fn login(handle: i64, user: &[u8], pass: &[u8]) -> bool {
    let (user, user_len) = arg(user);
    let (pass, pass_len) = arg(pass);
    unsafe { elephc_ftp_login(handle, user, user_len, pass, pass_len) == 1 }
}

/// Starts a default server, connects, and logs in as `user` / `pass`.
fn logged_in(scenario: FtpScenario) -> (FtpServer, i64) {
    let server = FtpServer::start(scenario);
    let handle = connect(&server);
    assert!(login(handle, b"user", b"pass"), "{:?}", warnings());
    (server, handle)
}

/// Returns the `count` items of this thread's list buffer.
fn list_items(count: i64) -> Vec<Vec<u8>> {
    (0..count)
        .map(|index| {
            assert!(elephc_ftp_list_item(index) >= 0);
            out()
        })
        .collect()
}

/// Sends a raw command and returns its reply lines, or `None` for PHP's `null`.
fn raw(handle: i64, cmd: &[u8]) -> Option<Vec<String>> {
    let (cmd, cmd_len) = arg(cmd);
    let count = unsafe { elephc_ftp_raw(handle, cmd, cmd_len) };
    if count < 0 {
        return None;
    }
    Some(
        list_items(count)
            .into_iter()
            .map(|line| String::from_utf8_lossy(&line).to_string())
            .collect(),
    )
}

/// Runs a listing and returns its lines, or `None` for PHP's `false`.
fn list(handle: i64, kind: i64, path: &[u8]) -> Option<Vec<Vec<u8>>> {
    let (path, path_len) = arg(path);
    let count = unsafe { elephc_ftp_list(handle, kind, path, path_len) };
    if count < 0 {
        return None;
    }
    Some(list_items(count))
}

/// Downloads `path` the way the prelude's `ftp_get()` loop does.
///
/// `ascii` is the translation mode handed to every read: `0` binary, `1` the
/// carriage-return stripping of PHP up to 8.5, `2` PHP 8.6's.
fn download(handle: i64, path: &[u8], transfer_type: i64, ascii: i64, resume: i64) -> Option<Vec<u8>> {
    let (path, path_len) = arg(path);
    if unsafe { elephc_ftp_get_open(handle, path, path_len, transfer_type, resume) } != 1 {
        return None;
    }
    let mut body = Vec::new();
    loop {
        let read = elephc_ftp_get_read(handle, ascii);
        if read == -2 {
            return None;
        }
        body.extend_from_slice(&out());
        if read == -1 {
            break;
        }
    }
    (elephc_ftp_get_close(handle) == 1).then_some(body)
}

/// Uploads `data` to `path` the way the prelude's binary `ftp_put()` loop does.
fn upload(handle: i64, append: bool, path: &[u8], data: &[u8], transfer_type: i64) -> bool {
    let (path, path_len) = arg(path);
    if unsafe { elephc_ftp_put_open(handle, append as i64, path, path_len, transfer_type, 0) } != 1 {
        return false;
    }
    for chunk in data.chunks(4096) {
        let (chunk, chunk_len) = arg(chunk);
        if unsafe { elephc_ftp_data_send(handle, chunk, chunk_len) } != 1 {
            elephc_ftp_transfer_bail(handle);
            return false;
        }
    }
    elephc_ftp_put_close(handle) == 1
}

/// Runs a non-blocking download to completion and returns its status and bytes.
fn nb_download(handle: i64, path: &[u8], transfer_type: i64) -> (i64, Vec<u8>) {
    let (path, path_len) = arg(path);
    if unsafe { elephc_ftp_nb_get_open(handle, path, path_len, transfer_type, 0) } != 1 {
        return (0, Vec::new());
    }
    let mut body = Vec::new();
    loop {
        let status = nb_continue(handle, &mut body);
        if status != 2 {
            return (status, body);
        }
    }
}

/// Runs one non-blocking download continuation, appending received bytes.
fn nb_continue(handle: i64, body: &mut Vec<u8>) -> i64 {
    match elephc_ftp_nb_read_step(handle) {
        0 | 4 => 0,
        1 => 2,
        2 => {
            body.extend_from_slice(&out());
            elephc_ftp_nb_read_commit(handle, 1)
        }
        _ => {
            body.extend_from_slice(&out());
            elephc_ftp_nb_read_finish(handle)
        }
    }
}

/// Creates an empty scratch directory unique to `name`.
fn scratch_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("elephc-ftp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// php-src 001: login, a multi-line and a single-line raw reply, and close.
#[test]
fn login_and_raw_replies() {
    let (server, handle) = logged_in(FtpScenario::default());
    assert_eq!(
        raw(handle, b"HELP").unwrap(),
        vec![
            "214-There is help available for the following commands:",
            " USER",
            " HELP",
            "214 end of list",
        ]
    );
    assert_eq!(
        raw(handle, b"HELP HELP").unwrap(),
        vec!["214 Syntax: HELP [<SP> <string>] <CRLF>"]
    );
    assert_eq!(elephc_ftp_quit(handle), 1);
    elephc_ftp_close(handle);
    assert!(warnings().is_empty());
    let commands = server.finish();
    assert_eq!(commands, vec!["USER user", "PASS pass", "HELP", "HELP HELP", "QUIT"]);
}

/// A raw command containing a line break is never sent and yields PHP's `null`.
#[test]
fn raw_refuses_embedded_line_breaks() {
    let (_server, handle) = logged_in(FtpScenario::default());
    assert!(raw(handle, b"HELP\r\nQUIT").is_none());
    assert_eq!(raw(handle, b"HELP HELP").unwrap().len(), 1);
    elephc_ftp_close(handle);
}

/// php-src 003: working-directory changes and the cached `PWD`.
#[test]
fn directory_navigation() {
    let (server, handle) = logged_in(FtpScenario::default());
    let pwd = |handle| {
        assert!(elephc_ftp_pwd(handle) >= 0);
        String::from_utf8(out()).unwrap()
    };
    let chdir = |handle, dir: &[u8]| {
        let (dir, dir_len) = arg(dir);
        unsafe { elephc_ftp_chdir(handle, dir, dir_len) == 1 }
    };
    assert_eq!(pwd(handle), "/");
    assert_eq!(pwd(handle), "/");
    assert!(chdir(handle, b"mydir"));
    assert_eq!(pwd(handle), "/mydir");
    assert!(chdir(handle, b"/xpto/mydir"));
    assert_eq!(pwd(handle), "/xpto/mydir");
    assert_eq!(elephc_ftp_cdup(handle), 1);
    assert_eq!(pwd(handle), "/xpto");
    assert!(chdir(handle, b".."));
    assert_eq!(pwd(handle), "/");
    elephc_ftp_close(handle);
    let commands = server.finish();
    assert_eq!(
        commands.iter().filter(|line| line.as_str() == "PWD").count(),
        5,
        "PWD is cached between directory changes: {commands:?}"
    );
}

/// php-src 004: a rejected password leaves the server's text as the warning.
#[test]
fn failed_login_exposes_the_reply_text() {
    let (_server, handle) = logged_in(FtpScenario::default());
    assert!(!login(handle, b"user", b"bogus"));
    assert_eq!(response(handle), "Not logged in.");
    assert_eq!(elephc_ftp_quit(handle), 0);
    elephc_ftp_close(handle);
}

/// php-src 005: every command fails against a server that implements nothing.
#[test]
fn bogus_server_replies_fail_each_command() {
    let server = FtpServer::start(FtpScenario {
        bogus: true,
        ..FtpScenario::default()
    });
    let handle = connect(&server);
    assert!(login(handle, b"anonymous", b"mail@example.com"));
    assert_eq!(elephc_ftp_alloc(handle, 400), 2);
    assert_eq!(out(), b"Command not implemented (0).");
    assert_eq!(elephc_ftp_cdup(handle), 0);
    assert_eq!(response(handle), "Command not implemented (1).");
    let (x, x_len) = arg(b"x");
    assert_eq!(unsafe { elephc_ftp_chmod(handle, 0o666, x, x_len) }, 0);
    assert_eq!(response(handle), "Command not implemented (2).");
    assert_eq!(unsafe { elephc_ftp_mdtm(handle, x, x_len) }, -1);
    assert_eq!(unsafe { elephc_ftp_mkdir(handle, x, x_len) }, -1);
    assert_eq!(response(handle), "Command not implemented (4).");
    assert_eq!(elephc_ftp_systype(handle), -1);
    assert_eq!(elephc_ftp_pwd(handle), -1);
    let (empty, empty_len) = arg(b"");
    assert_eq!(unsafe { elephc_ftp_size(handle, empty, empty_len) }, -1);
    assert_eq!(response(handle), "Command not implemented (7).");
    assert_eq!(unsafe { elephc_ftp_rmdir(handle, empty, empty_len) }, 0);
    assert_eq!(response(handle), "Command not implemented (8).");
    elephc_ftp_close(handle);
    let commands = server.finish();
    assert!(commands.contains(&"SITE CHMOD 666 x".to_string()), "{commands:?}");
    assert!(commands.contains(&"TYPE I".to_string()), "{commands:?}");
    assert!(commands.contains(&"RMD".to_string()), "{commands:?}");
}

/// php-src bug7216 and bug7216-2: `MKD` with and without a quoted path.
#[test]
fn mkdir_returns_the_quoted_path_or_the_argument() {
    let (_server, handle) = logged_in(FtpScenario::default());
    let (dir, dir_len) = arg(b"CVS");
    assert!(unsafe { elephc_ftp_mkdir(handle, dir, dir_len) } >= 0);
    assert_eq!(out(), b"/path/to/ftproot/CVS");
    elephc_ftp_close(handle);

    let (_server, handle) = logged_in(FtpScenario {
        bug7216: true,
        ..FtpScenario::default()
    });
    assert!(unsafe { elephc_ftp_mkdir(handle, dir, dir_len) } >= 0);
    assert_eq!(out(), b"CVS");
    elephc_ftp_close(handle);
}

/// php-src bug27809: leading spaces before the system type are skipped.
#[test]
fn systype_skips_leading_spaces() {
    let (_server, handle) = logged_in(FtpScenario {
        bug27809: true,
        ..FtpScenario::default()
    });
    assert!(elephc_ftp_systype(handle) >= 0);
    assert_eq!(out(), b"OS/400");
    elephc_ftp_close(handle);

    let (server, handle) = logged_in(FtpScenario::default());
    assert!(elephc_ftp_systype(handle) >= 0);
    assert_eq!(out(), b"UNIX");
    assert!(elephc_ftp_systype(handle) >= 0);
    elephc_ftp_close(handle);
    let commands = server.finish();
    assert_eq!(commands.iter().filter(|line| line.as_str() == "SYST").count(), 1);
}

/// php-src bug80901: an over-long reply line fails and exposes at most the buffer.
#[test]
fn overlong_reply_line_is_bounded() {
    let (_server, handle) = logged_in(FtpScenario {
        bug80901: true,
        ..FtpScenario::default()
    });
    assert_eq!(elephc_ftp_systype(handle), -1);
    let text = response(handle);
    assert_eq!(text.len(), 4095);
    assert!(text.bytes().all(|byte| byte == b'*'));
    elephc_ftp_close(handle);
}

/// php-src bug79100: a missing reply times out with the C library's message.
#[test]
fn missing_reply_times_out_with_a_warning() {
    let (_server, handle) = logged_in(FtpScenario {
        bug79100: true,
        ..FtpScenario::default()
    });
    elephc_ftp_set_option(handle, 2, 1);
    assert_eq!(elephc_ftp_state(handle, 2), 1);
    assert_eq!(elephc_ftp_systype(handle), -1);
    let raised = warnings();
    assert_eq!(raised.len(), 1, "{raised:?}");
    assert!(raised[0].contains("timed out"), "{raised:?}");
    assert_eq!(response(handle), "");
    elephc_ftp_close(handle);
}

/// php-src bug39458 and bug39458-2: listings in active mode, empty directories
/// with and without a data connection, and a failed listing.
#[test]
fn name_listings_in_active_mode() {
    for bug39458 in [false, true] {
        let (_server, handle) = logged_in(FtpScenario {
            bug39458,
            ..FtpScenario::default()
        });
        assert_eq!(
            list(handle, 0, b"").unwrap(),
            vec![b"file1".to_vec(), b"file1".to_vec(), b"file\nb0rk".to_vec()]
        );
        assert_eq!(list(handle, 0, b"emptydir").unwrap(), Vec::<Vec<u8>>::new());
        assert!(list(handle, 0, b"bogusdir").is_none());
        elephc_ftp_close(handle);
        assert!(warnings().is_empty());
    }
}

/// Listings and downloads over a passive data connection.
#[test]
fn passive_mode_listing_and_download() {
    let (server, handle) = logged_in(FtpScenario::default());
    assert_eq!(elephc_ftp_pasv(handle, 1), 1);
    assert_eq!(list(handle, 0, b"").unwrap().len(), 3);
    assert_eq!(list(handle, 1, b"www/").unwrap().len(), 3);
    assert!(list(handle, 1, b"no_exists/").is_none());
    assert_eq!(
        download(handle, b"a story.txt", 2, 0, 0).unwrap(),
        b"For sale: baby shoes, never worn.\r\n"
    );
    elephc_ftp_close(handle);
    assert!(warnings().is_empty());
    let commands = server.finish();
    assert_eq!(
        commands.iter().filter(|line| line.as_str() == "PASV").count(),
        4,
        "each transfer asks for a fresh passive address: {commands:?}"
    );
    assert!(!commands.iter().any(|line| line.starts_with("PORT")), "{commands:?}");
}

/// A passive address nobody listens on fails with php-src's connect warning.
#[test]
fn refused_passive_connection_warns() {
    let (_server, handle) = logged_in(FtpScenario {
        bug73457: true,
        ..FtpScenario::default()
    });
    assert_eq!(elephc_ftp_pasv(handle, 1), 1);
    assert!(download(handle, b"/bug73457", 2, 0, 0).is_none());
    let raised = warnings();
    assert_eq!(raised.len(), 1, "{raised:?}");
    assert!(raised[0].starts_with("php_connect_nonb() failed: "), "{raised:?}");
    assert_eq!(elephc_ftp_state(handle, 0), 0, "in_use is cleared by the bail path");
    elephc_ftp_close(handle);
}

/// php-src ftp_mlsd*: machine listings arrive as raw lines for the prelude to parse.
#[test]
fn machine_listing_lines() {
    let (_server, handle) = logged_in(FtpScenario::default());
    let lines = list(handle, 3, b".").unwrap();
    assert_eq!(lines.len(), 7);
    assert_eq!(lines[3], b"fact=val=ue;empty=; path;name");
    assert_eq!(list(handle, 3, b"emptydir").unwrap().len(), 0);
    assert!(list(handle, 3, b"bogusdir").is_none());
    assert!(list(handle, 3, b"no_exists/").is_none());
    elephc_ftp_close(handle);
}

/// php-src ftp_get_basic / ftp_fget_basic: binary and ASCII downloads, and the
/// reply text of a missing file.
#[test]
fn blocking_downloads() {
    let (server, handle) = logged_in(FtpScenario::default());
    assert_eq!(
        download(handle, b"a story.txt", 1, 1, 0).unwrap(),
        b"For sale: baby shoes, never worn.\n"
    );
    assert_eq!(
        download(handle, b"binary data.bin", 2, 0, 0).unwrap(),
        b"BINARYFoo\0Bar\r\n"
    );
    assert!(download(handle, b"a warning.txt", 1, 1, 0).is_none());
    assert_eq!(response(handle), "a warning: No such file or directory ");
    assert_eq!(elephc_ftp_state(handle, 0), 0);
    elephc_ftp_close(handle);
    let commands = server.finish();
    let types: Vec<&String> = commands.iter().filter(|line| line.starts_with("TYPE")).collect();
    assert_eq!(types, ["TYPE A", "TYPE I", "TYPE A"], "TYPE is sent only on a change");
}

/// php-src ftp_get_ascii_crlf_boundary and master's ftp_get_ascii_bare_cr: both
/// carriage-return translations across a buffer boundary.
#[test]
fn ascii_download_translations() {
    let (_server, handle) = logged_in(FtpScenario::default());
    let mut expected = vec![b'A'; 4095];
    expected.push(b'\n');
    expected.extend_from_slice(&[b'B'; 10]);
    assert_eq!(download(handle, b"crlf_boundary", 1, 1, 0).unwrap(), expected);
    assert_eq!(download(handle, b"crlf_boundary", 1, 2, 0).unwrap(), expected);

    let mut stripped = b"line1\nbare\nend".to_vec();
    stripped.extend_from_slice(&[b'X'; 4078]);
    stripped.extend_from_slice(&[b'Y'; 10]);
    assert_eq!(download(handle, b"bare_cr", 1, 1, 0).unwrap(), stripped);

    let mut kept = b"line1\nba\rre\nend".to_vec();
    kept.extend_from_slice(&[b'X'; 4078]);
    kept.push(b'\r');
    kept.extend_from_slice(&[b'Y'; 10]);
    assert_eq!(download(handle, b"bare_cr", 1, 2, 0).unwrap(), kept);

    assert_eq!(download(handle, b"trailing_cr", 1, 1, 0).unwrap(), b"trail");
    assert_eq!(download(handle, b"trailing_cr", 1, 2, 0).unwrap(), b"trail\r");
    elephc_ftp_close(handle);
}

/// php-src gh10521 and filesize_large: 64-bit restart offsets and sizes.
#[test]
fn large_offsets_and_sizes() {
    let (server, handle) = logged_in(FtpScenario::default());
    for offset in [12345678910i64, i64::MAX] {
        assert!(download(handle, b"gh10521", 1, 1, offset).is_none());
        assert_eq!(
            response(handle),
            format!("Can't open data connection ({offset}).")
        );
    }
    let (path, path_len) = arg(b"largefile");
    assert_eq!(unsafe { elephc_ftp_size(handle, path, path_len) }, 5368709120);
    assert_eq!(download(handle, b"fget_large.txt", 2, 0, 5368709119).unwrap(), b"X");
    elephc_ftp_close(handle);
    let commands = server.finish();
    assert!(commands.contains(&"REST 9223372036854775807".to_string()), "{commands:?}");
}

/// php-src ftp_mdtm_basic: timestamps are UTC whatever the local time zone is.
#[test]
fn modification_times() {
    let (_server, handle) = logged_in(FtpScenario::default());
    let mdtm = |name: &[u8]| {
        let (name, name_len) = arg(name);
        unsafe { elephc_ftp_mdtm(handle, name, name_len) }
    };
    assert_eq!(mdtm(b"A"), 897904845);
    assert_eq!(mdtm(b"B"), 897904845);
    assert_eq!(mdtm(b"C"), 899644996);
    assert_eq!(mdtm(b"D"), -1);
    assert_eq!(mdtm(b"19990929043300 File6"), 939159062);
    assert_eq!(mdtm(b"MdTm 19990929043300 file6"), -1);
    elephc_ftp_close(handle);
}

/// php-src ftp_delete, ftp_rename_basic1, ftp_site_basic, ftp_exec_basic,
/// ftp_chmod_basic, ftp_rmdir_basic and ftp_alloc_basic2.
#[test]
fn single_reply_commands() {
    let (server, handle) = logged_in(FtpScenario::default());
    let (file1, file1_len) = arg(b"file1");
    assert_eq!(unsafe { elephc_ftp_delete(handle, file1, file1_len) }, 1);
    let (missing, missing_len) = arg(b"false-file.boo");
    assert_eq!(unsafe { elephc_ftp_delete(handle, missing, missing_len) }, 0);
    assert_eq!(response(handle), "No such file or directory");

    let (existing, existing_len) = arg(b"existing_file");
    let (other, other_len) = arg(b"nonexisting_file");
    assert_eq!(
        unsafe { elephc_ftp_rename(handle, existing, existing_len, other, other_len) },
        1
    );
    assert_eq!(
        unsafe { elephc_ftp_rename(handle, other, other_len, other, other_len) },
        0
    );
    assert_eq!(response(handle), "No such file or directory");

    let (chmod, chmod_len) = arg(b"CHMOD 0600 file");
    assert_eq!(unsafe { elephc_ftp_site(handle, chmod, chmod_len) }, 1);
    let (foo, foo_len) = arg(b"foo bar baz");
    assert_eq!(unsafe { elephc_ftp_site(handle, foo, foo_len) }, 0);
    assert_eq!(response(handle), "Syntax error, command unrecognized.");

    let (ls, ls_len) = arg(b"ls -al");
    assert_eq!(unsafe { elephc_ftp_exec(handle, ls, ls_len) }, 1);
    let (name, name_len) = arg(b"test.txt");
    assert_eq!(unsafe { elephc_ftp_chmod(handle, 0o644, name, name_len) }, 1);
    let (empty, empty_len) = arg(b"");
    assert_eq!(unsafe { elephc_ftp_chmod(handle, 0o644, empty, empty_len) }, 0);
    let (www, www_len) = arg(b"www/");
    assert_eq!(unsafe { elephc_ftp_rmdir(handle, www, www_len) }, 1);

    assert_eq!(elephc_ftp_alloc(handle, 1024), 3);
    assert_eq!(out(), b"1024 bytes allocated");
    assert_eq!(elephc_ftp_alloc(handle, 0), 0);
    elephc_ftp_close(handle);
    let commands = server.finish();
    assert!(commands.contains(&"SITE EXEC ls -al".to_string()), "{commands:?}");
    assert!(commands.contains(&"SITE CHMOD 644 test.txt".to_string()), "{commands:?}");
    assert!(commands.contains(&"ALLO 1024".to_string()), "{commands:?}");
}

/// php-src bug39583-2 and ftp_append: uploads the server checks byte for byte.
#[test]
fn uploads_and_appends() {
    let dir = scratch_dir("uploads");
    let payload = b"<?php\necho 'binary \x00 payload';\r\n".to_vec();
    std::fs::write(dir.join("upload.bin"), &payload).unwrap();
    let (server, handle) = logged_in(FtpScenario {
        files_dir: Some(dir.clone()),
        ..FtpScenario::default()
    });
    assert!(upload(handle, false, b"upload.bin", &payload, 2), "{:?}", warnings());
    assert!(upload(handle, true, b"appended", b"foo", 2));
    assert!(upload(handle, true, b"appended", b"bar", 2));
    assert_eq!(std::fs::read(dir.join("appended")).unwrap(), b"foobar");
    assert_eq!(elephc_ftp_state(handle, 0), 0);
    elephc_ftp_close(handle);
    let commands = server.finish();
    assert!(commands.contains(&"STOR upload.bin".to_string()), "{commands:?}");
    assert_eq!(
        commands.iter().filter(|line| line.as_str() == "APPE appended").count(),
        2
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A second blocking transfer inside a running one is refused with php-src's warning.
#[test]
fn nested_transfers_are_refused() {
    let (_server, handle) = logged_in(FtpScenario::default());
    let (path, path_len) = arg(b"a story.txt");
    assert_eq!(unsafe { elephc_ftp_get_open(handle, path, path_len, 2, 0) }, 1);
    assert_eq!(elephc_ftp_state(handle, 0), 1);
    assert_eq!(unsafe { elephc_ftp_get_open(handle, path, path_len, 2, 0) }, 0);
    assert_eq!(unsafe { elephc_ftp_nb_get_open(handle, path, path_len, 2, 0) }, 0);
    assert!(list(handle, 0, b"").is_none());
    assert_eq!(
        warnings(),
        vec!["FTP\\Connection is already in use"; 3]
    );
    while elephc_ftp_get_read(handle, 0) >= 0 {}
    assert_eq!(elephc_ftp_get_close(handle), 1);
    assert_eq!(elephc_ftp_state(handle, 0), 0);
    elephc_ftp_close(handle);
}

/// php-src ftp_nb_continue: a non-blocking download in several steps.
#[test]
fn non_blocking_download() {
    let (_server, handle) = logged_in(FtpScenario::default());
    let (status, body) = nb_download(handle, b"mediumfile.txt", 2);
    assert_eq!(status, 1);
    let mut expected = String::new();
    for line in 0..150 {
        expected.push_str(&format!("This is line {line} of the test data.\n"));
    }
    assert_eq!(String::from_utf8(body).unwrap(), expected);
    assert_eq!(elephc_ftp_state(handle, 1), 0, "nb is cleared when finished");
    elephc_ftp_close(handle);
}

/// php-src gh10562: starting a new non-blocking download aborts the unfinished one.
#[test]
fn non_blocking_download_replaces_an_unfinished_one() {
    let (_server, handle) = logged_in(FtpScenario::default());
    let (first, first_len) = arg(b"fget");
    assert_eq!(unsafe { elephc_ftp_nb_get_open(handle, first, first_len, 2, 0) }, 1);
    let mut body = Vec::new();
    assert_eq!(nb_continue(handle, &mut body), 2);
    assert_eq!(body, b"BINARYFooBar\r\n");
    assert_eq!(elephc_ftp_state(handle, 1), 1);
    let (status, story) = nb_download(handle, b"a story", 2);
    assert_eq!(status, 1);
    assert_eq!(story, b"For sale: baby shoes, never worn.\r\n");
    elephc_ftp_close(handle);
}

/// The non-blocking ASCII translation keeps a carriage return that is not part
/// of a line ending, including one at the very end.
#[test]
fn non_blocking_ascii_download_keeps_bare_carriage_returns() {
    let (_server, handle) = logged_in(FtpScenario::default());
    let (status, body) = nb_download(handle, b"trailing_cr", 1);
    assert_eq!(status, 1);
    assert_eq!(body, b"trail\r");
    let (status, body) = nb_download(handle, b"a story", 1);
    assert_eq!(status, 1);
    assert_eq!(body, b"For sale: baby shoes, never worn.\n");
    elephc_ftp_close(handle);
}

/// php-src ftp_nb_put: a non-blocking upload in one step.
#[test]
fn non_blocking_upload() {
    let dir = scratch_dir("nb-upload");
    std::fs::write(dir.join("nb.bin"), b"payload").unwrap();
    let (_server, handle) = logged_in(FtpScenario {
        files_dir: Some(dir.clone()),
        ..FtpScenario::default()
    });
    let (path, path_len) = arg(b"nb.bin");
    assert_eq!(unsafe { elephc_ftp_nb_put_open(handle, path, path_len, 2, 0) }, 1);
    assert_eq!(elephc_ftp_state(handle, 1), 1);
    assert_eq!(elephc_ftp_nb_write_begin(handle), 2);
    assert_eq!(elephc_ftp_state(handle, 0), 1);
    let (data, data_len) = arg(b"payload");
    assert_eq!(unsafe { elephc_ftp_data_send(handle, data, data_len) }, 1);
    assert_eq!(elephc_ftp_nb_write_end(handle, 1, 1), 1, "{:?}", warnings());
    assert_eq!(elephc_ftp_state(handle, 0), 0);
    assert_eq!(elephc_ftp_state(handle, 1), 0);
    elephc_ftp_close(handle);
    let _ = std::fs::remove_dir_all(dir);
}

/// php-src ftp_get_data_accept_timeout: an active data connection the server
/// never opens times out, for both transfer families.
#[test]
fn active_data_connection_timeout() {
    let server = FtpServer::start(FtpScenario::default());
    let handle = connect_port(server.port(), 1, false);
    assert!(handle > 0);
    assert!(login(handle, b"anonymous", b"IEUser@"));
    assert_eq!(elephc_ftp_pasv(handle, 0), 1);
    assert!(download(handle, b"no_data_connection", 2, 0, 0).is_none());
    let raised = warnings();
    assert_eq!(raised.len(), 1, "{raised:?}");
    assert!(raised[0].contains("timed out"), "{raised:?}");
    assert_eq!(response(handle), "File status okay; about to open data connection.");
    let (path, path_len) = arg(b"no_data_connection");
    assert_eq!(unsafe { elephc_ftp_nb_get_open(handle, path, path_len, 2, 0) }, 0);
    assert!(warnings()[0].contains("timed out"));
    assert_eq!(elephc_ftp_state(handle, 1), 0);
    elephc_ftp_close(handle);
}

/// Session options default to php-src's values and round-trip.
#[test]
fn session_options() {
    let (_server, handle) = logged_in(FtpScenario::default());
    assert_eq!(elephc_ftp_state(handle, 2), 90);
    assert_eq!(elephc_ftp_state(handle, 3), 1);
    assert_eq!(elephc_ftp_state(handle, 4), 1);
    assert_eq!(elephc_ftp_state(handle, 5), 0);
    elephc_ftp_set_option(handle, 2, 10);
    elephc_ftp_set_option(handle, 3, 0);
    elephc_ftp_set_option(handle, 4, 0);
    assert_eq!(elephc_ftp_state(handle, 2), 10);
    assert_eq!(elephc_ftp_state(handle, 3), 0);
    assert_eq!(elephc_ftp_state(handle, 4), 0);
    elephc_ftp_close(handle);
}

/// The silent unlink removes a plain file and ignores everything else.
#[test]
fn unlink_is_silent() {
    let dir = scratch_dir("unlink");
    let file = dir.join("partial.bin");
    std::fs::write(&file, b"partial").unwrap();
    let text = file.to_str().unwrap().as_bytes().to_vec();
    let (path, path_len) = arg(&text);
    unsafe { elephc_ftp_unlink(path, path_len) };
    assert!(!file.exists());
    unsafe { elephc_ftp_unlink(path, path_len) };
    let (url, url_len) = arg(b"php://memory");
    unsafe { elephc_ftp_unlink(url, url_len) };
    let (empty, empty_len) = arg(b"");
    unsafe { elephc_ftp_unlink(empty, empty_len) };
    assert!(warnings().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// A closed or unknown handle fails every call without touching memory.
#[test]
fn unknown_handles_fail_closed() {
    let (_server, handle) = logged_in(FtpScenario::default());
    elephc_ftp_close(handle);
    elephc_ftp_close(handle);
    assert_eq!(elephc_ftp_pwd(handle), -1);
    assert_eq!(elephc_ftp_quit(handle), 0);
    assert_eq!(elephc_ftp_state(handle, 2), 0);
    assert_eq!(elephc_ftp_nb_read_step(handle), 4);
    assert_eq!(elephc_ftp_nb_write_begin(handle), 3);
    assert_eq!(elephc_ftp_get_read(0, 0), -2);
    assert!(raw(handle, b"HELP").is_none());
}

/// Connecting to a closed port fails silently; a server that is not FTP fails too.
#[test]
fn connect_failures() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    assert_eq!(connect_port(port, 2, false), 0);
    assert!(warnings().is_empty());

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let greeter = std::thread::spawn(move || {
        use std::io::Write;
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.write_all(b"500 go away\r\n");
    });
    assert_eq!(connect_port(port, 2, false), 0);
    greeter.join().unwrap();
}

/// php-src 002: explicit FTPS login and commands over the encrypted control connection.
#[test]
fn tls_login_and_commands() {
    let server = FtpServer::start(FtpScenario {
        tls: Some(identity()),
        ..FtpScenario::default()
    });
    let handle = connect_port(server.port(), 90, true);
    assert!(handle > 0);
    assert!(login(handle, b"user", b"pass"), "{:?}", warnings());
    assert_eq!(raw(handle, b"HELP").unwrap().len(), 4);
    assert_eq!(raw(handle, b"HELP HELP").unwrap().len(), 1);
    assert_eq!(elephc_ftp_quit(handle), 1);
    elephc_ftp_close(handle);
    assert!(warnings().is_empty(), "{:?}", warnings());
    let commands = server.finish();
    assert_eq!(
        commands,
        vec!["AUTH TLS", "PBSZ 0", "PROT P", "USER user", "PASS pass", "HELP", "HELP HELP", "QUIT"]
    );
}

/// Protected data connections resume the control connection's TLS session, in
/// passive and active mode, for downloads, listings and uploads.
#[test]
fn tls_data_connections_resume_the_control_session() {
    let dir = scratch_dir("tls-upload");
    let payload = vec![b'z'; 20000];
    std::fs::write(dir.join("secure.bin"), &payload).unwrap();
    let server = FtpServer::start(FtpScenario {
        tls: Some(identity()),
        require_session_reuse: true,
        files_dir: Some(dir.clone()),
        ..FtpScenario::default()
    });
    let handle = connect_port(server.port(), 90, true);
    assert!(login(handle, b"user", b"pass"), "{:?}", warnings());
    assert_eq!(
        download(handle, b"a story.txt", 2, 0, 0).unwrap(),
        b"For sale: baby shoes, never worn.\r\n"
    );
    assert_eq!(elephc_ftp_pasv(handle, 1), 1);
    assert_eq!(list(handle, 0, b"").unwrap().len(), 3);
    assert_eq!(list(handle, 0, b"emptydir").unwrap().len(), 0);
    let (status, body) = nb_download(handle, b"mediumfile.txt", 2);
    assert_eq!(status, 1);
    assert_eq!(body.len(), 5140);
    assert!(upload(handle, false, b"secure.bin", &payload, 2), "{:?}", warnings());
    assert_eq!(elephc_ftp_quit(handle), 1);
    elephc_ftp_close(handle);
    assert!(warnings().is_empty(), "{:?}", warnings());
    let commands = server.finish();
    let handshakes: Vec<&String> =
        commands.iter().filter(|line| line.starts_with("!data TLS")).collect();
    assert_eq!(handshakes.len(), 5, "{commands:?}");
    assert!(
        handshakes.iter().all(|line| line.as_str() == "!data TLS resumed=true"),
        "{commands:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Without a reusable session php-src refuses the data connection; so does the
/// bridge, with the wording of the program's PHP profile.
#[test]
fn tls_data_connection_needs_a_session() {
    for (php_version, expected) in [
        (PHP_85, "data_accept: failed to retrieve the existing SSL session"),
        (
            80600,
            "data_accept: failed to retrieve the existing SSL session from the control connection. The server does not support TLS session resumption on the data connection, which is necessary to protect against session data stealing. PHP does not support such configuration.",
        ),
    ] {
        let server = FtpServer::start(FtpScenario {
            tls: Some(identity()),
            no_session_tickets: true,
            ..FtpScenario::default()
        });
        let handle = connect_port_as(server.port(), 90, true, php_version);
        assert!(login(handle, b"user", b"pass"), "{:?}", warnings());
        assert!(download(handle, b"a story.txt", 2, 0, 0).is_none());
        assert_eq!(warnings(), vec![expected]);
        elephc_ftp_close(handle);
    }
}

/// A TLS data connection closed without `close_notify` is a read failure, as it
/// is for php-src on OpenSSL.
#[test]
fn tls_data_connection_without_close_notify_fails() {
    let server = FtpServer::start(FtpScenario {
        tls: Some(identity()),
        abrupt_tls_close: true,
        ..FtpScenario::default()
    });
    let handle = connect_port(server.port(), 90, true);
    assert!(login(handle, b"user", b"pass"), "{:?}", warnings());
    assert!(download(handle, b"a story.txt", 2, 0, 0).is_none());
    assert_eq!(warnings(), vec!["SSL read failed"]);
    elephc_ftp_close(handle);
}

/// php-src bug37799: a server that rejects `AUTH TLS` and `AUTH SSL` never gets
/// the credentials in clear text.
#[test]
fn tls_is_never_downgraded() {
    let server = FtpServer::start(FtpScenario {
        tls: Some(identity()),
        bug37799: true,
        ..FtpScenario::default()
    });
    let handle = connect_port(server.port(), 90, true);
    assert!(!login(handle, b"user", b"pass"));
    assert_eq!(response(handle), "bogus msg");
    elephc_ftp_close(handle);
    let commands = server.finish();
    assert!(!commands.iter().any(|line| line.starts_with("USER")), "{commands:?}");

    let server = FtpServer::start(FtpScenario::default());
    let handle = connect_port(server.port(), 90, true);
    assert!(!login(handle, b"user", b"pass"));
    assert_eq!(response(handle), "not supported");
    elephc_ftp_close(handle);
    let commands = server.finish();
    assert_eq!(commands, vec!["AUTH TLS", "AUTH SSL"]);
}

/// An IPv6 control connection uses `EPSV` and `EPRT`.
#[test]
fn ipv6_uses_extended_addressing() {
    if !FtpServer::ipv6_available() {
        eprintln!("SKIP: the IPv6 loopback address is not available");
        return;
    }
    let server = FtpServer::start(FtpScenario {
        ipv6: true,
        ..FtpScenario::default()
    });
    let (host, host_len) = arg(b"::1");
    let handle =
        unsafe { elephc_ftp_connect(host, host_len, i64::from(server.port()), 90, 0, PHP_85) };
    assert!(handle > 0, "{:?}", warnings());
    assert!(login(handle, b"user", b"pass"));
    assert_eq!(list(handle, 0, b"").unwrap().len(), 3);
    assert_eq!(elephc_ftp_pasv(handle, 1), 1);
    assert_eq!(list(handle, 0, b"").unwrap().len(), 3);
    elephc_ftp_close(handle);
    assert!(warnings().is_empty(), "{:?}", warnings());
    let commands = server.finish();
    assert!(commands.iter().any(|line| line.starts_with("EPRT |2|::1|")), "{commands:?}");
    assert!(commands.contains(&"EPSV".to_string()), "{commands:?}");
    assert!(!commands.iter().any(|line| line == "PASV" || line.starts_with("PORT")), "{commands:?}");
}

/// A failed local open is explained with the C library's message, and a path that
/// opens has no explanation.
#[test]
fn open_error_reports_the_c_library_reason() {
    let (missing, missing_len) = arg(b"/nonexistent-elephc-ftp/missing.txt");
    let length = unsafe { elephc_ftp_open_error(missing, missing_len, 0) };
    assert_eq!(length, 25);
    assert_eq!(out(), b"No such file or directory");
    let length = unsafe { elephc_ftp_open_error(missing, missing_len, 1) };
    assert_eq!(length, 25);
    assert_eq!(out(), b"No such file or directory");
    let (root, root_len) = arg(b"/");
    assert_eq!(unsafe { elephc_ftp_open_error(root, root_len, 0) }, -1);
}

/// What the hostile test server does once the client sends its command.
#[derive(Clone, Copy)]
enum Hostile {
    /// Answers `SYST` with `215-x` lines forever.
    EndlessContinuation,
    /// Answers `SYST` with a legal three-line reply.
    LegalMultiline,
    /// Answers `NLST` with this many listing lines (`abcdefg\r\n`, 9 bytes each).
    Listing(usize),
}

/// Starts a one-connection fake server speaking just enough FTP for these tests:
/// greeting, `TYPE`, `PASV`, `SYST`, `NLST`. Returns the control port.
fn hostile_server(mode: Hostile) -> u16 {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let Ok((control, _)) = listener.accept() else { return };
        let mut writer = control.try_clone().unwrap();
        let _ = writer.write_all(b"220 hi\r\n");
        let mut reader = BufReader::new(control);
        let mut data_listener: Option<TcpListener> = None;
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let command = line.trim_end().to_string();
            if command == "SYST" {
                match mode {
                    Hostile::EndlessContinuation => loop {
                        if writer.write_all(b"215-x\r\n").is_err() {
                            return;
                        }
                    },
                    Hostile::LegalMultiline => {
                        let _ = writer.write_all(b"215-one\r\n two\r\n215 UNIX\r\n");
                    }
                    Hostile::Listing(_) => {
                        let _ = writer.write_all(b"215 UNIX\r\n");
                    }
                }
            } else if command.starts_with("TYPE") {
                let _ = writer.write_all(b"200 OK\r\n");
            } else if command == "PASV" {
                let data = TcpListener::bind("127.0.0.1:0").unwrap();
                let data_port = data.local_addr().unwrap().port();
                data_listener = Some(data);
                let reply = format!("227 Entering (127,0,0,1,{},{})\r\n", data_port >> 8, data_port & 255);
                let _ = writer.write_all(reply.as_bytes());
            } else if command.starts_with("NLST") {
                let Hostile::Listing(count) = mode else { return };
                let _ = writer.write_all(b"150 here\r\n");
                let Some(data) = data_listener.take() else { return };
                let Ok((mut stream, _)) = data.accept() else { return };
                for _ in 0..count {
                    if stream.write_all(b"abcdefg\r\n").is_err() {
                        return;
                    }
                }
                drop(stream);
                let _ = writer.write_all(b"226 done\r\n");
            } else {
                let _ = writer.write_all(b"500 no\r\n");
            }
        }
    });
    port
}

/// An endless `NNN-` continuation sequence fails the command at the line cap
/// instead of reading forever; the same bound applies to `ftp_raw()`.
#[test]
fn endless_reply_continuation_is_bounded() {
    let handle = connect_port(hostile_server(Hostile::EndlessContinuation), 90, false);
    assert!(handle > 0, "{:?}", warnings());
    assert_eq!(elephc_ftp_systype(handle), -1);
    assert!(warnings().iter().any(|text| text.contains("too many lines")));
    elephc_ftp_close(handle);
    let handle = connect_port(hostile_server(Hostile::EndlessContinuation), 90, false);
    assert!(raw(handle, b"SYST").is_none());
    assert!(warnings().iter().any(|text| text.contains("too many lines")));
    elephc_ftp_close(handle);
}

/// A normal multi-line reply still completes under the bounds.
#[test]
fn legal_multiline_reply_still_works() {
    let handle = connect_port(hostile_server(Hostile::LegalMultiline), 90, false);
    assert!(handle > 0);
    assert_eq!(raw(handle, b"SYST").unwrap().len(), 3);
    assert!(warnings().is_empty());
    elephc_ftp_close(handle);
}

/// A listing the host's memory limit refuses fails with a warning and releases what it
/// charged; one within the limit still works and leaves nothing charged. Each line is nine
/// bytes, and the listing is charged twice (accumulated, then split into lines).
#[test]
fn oversized_listing_is_bounded_by_the_memory_limit() {
    elephc_memory_contract::fake::reset();
    elephc_memory_contract::fake::set_limit(2 * 9 * 1000);
    let handle = connect_port(hostile_server(Hostile::Listing(1001)), 90, false);
    assert_eq!(elephc_ftp_pasv(handle, 1), 1);
    assert!(list(handle, 0, b"").is_none());
    assert!(warnings().iter().any(|text| text.contains("too large")));
    assert_eq!(elephc_memory_contract::fake::refused(), 1);
    assert_eq!(elephc_memory_contract::fake::live(), 0);
    elephc_ftp_close(handle);
    let handle = connect_port(hostile_server(Hostile::Listing(1000)), 90, false);
    assert_eq!(elephc_ftp_pasv(handle, 1), 1);
    assert_eq!(list(handle, 0, b"").unwrap().len(), 1000);
    assert!(warnings().is_empty(), "{:?}", warnings());
    assert_eq!(elephc_memory_contract::fake::live(), 0);
    elephc_ftp_close(handle);
    elephc_memory_contract::fake::reset();
}

/// No fixed ceiling remains: with no host limit the listing is accepted whatever its size,
/// and the host alone decides.
#[test]
fn listing_has_no_fixed_cap_below_the_memory_limit() {
    elephc_memory_contract::fake::reset();
    let handle = connect_port(hostile_server(Hostile::Listing(2000)), 90, false);
    assert_eq!(elephc_ftp_pasv(handle, 1), 1);
    assert_eq!(list(handle, 0, b"").unwrap().len(), 2000);
    assert_eq!(elephc_memory_contract::fake::refused(), 0);
    elephc_ftp_close(handle);
}
