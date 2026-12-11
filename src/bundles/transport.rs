//! Purpose:
//! Copies one release asset to a local file, from `https://` or from a `file://` mirror, with a
//! size bound and a SHA-256 computed while writing.
//!
//! Called from:
//! - `crate::bundles::fetch` for the release index and the bundles.
//!
//! Key details:
//! - HTTPS only (redirects stay on HTTPS), bounded connect, read and total time, three attempts
//!   for transport failures and server errors. A 404 is final: the release has no such asset.
//! - `file://` serves mirrors on a shared disk and air-gapped hosts, and the tests.
//! - The destination is created new; the caller owns its removal.
//! - Certificates are checked against the bundled WebPKI roots. Only the tests build a client
//!   that trusts anything, to reach their loopback server with the shared self-signed identity
//!   in `tests/fixtures/tls/`.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::{BundleError, BundleErrorKind};

/// Download attempts for one asset.
const ATTEMPTS: u32 = 3;

/// What a copied asset turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fetched {
    /// Bytes written.
    pub(crate) size: u64,
    /// Lowercase hexadecimal SHA-256 of those bytes.
    pub(crate) sha256: String,
}

/// Copies the asset at `url` to `destination`, refusing more than `limit` bytes.
pub(crate) fn fetch(url: &str, destination: &Path, limit: u64) -> Result<Fetched, BundleError> {
    if let Some(path) = url.strip_prefix("file://") {
        let source = PathBuf::from(path);
        let file = File::open(&source).map_err(|error| {
            let kind = if error.kind() == std::io::ErrorKind::NotFound {
                BundleErrorKind::Unavailable
            } else {
                BundleErrorKind::Io
            };
            BundleError::new(kind, format!("cannot read '{}': {error}", source.display()))
        })?;
        return copy_bounded(file, destination, limit, url);
    }
    if !url.starts_with("https://") {
        return Err(BundleError::new(
            BundleErrorKind::Network,
            format!("'{url}' is neither an https:// nor a file:// location"),
        ));
    }
    fetch_https(&agent(ureq::tls::TlsConfig::default()), url, destination, limit)
}

/// The HTTPS client: redirects stay on HTTPS, time is bounded, and HTTP statuses are returned
/// rather than raised so `fetch_https` can tell a missing asset from a failing server. `tls`
/// decides which certificates it accepts.
fn agent(tls: ureq::tls::TlsConfig) -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(120)))
        .timeout_global(Some(Duration::from_secs(60 * 60)))
        .http_status_as_error(false)
        .tls_config(tls)
        .build()
        .into()
}

/// Downloads `url` with `agent` into `destination`: a 404 is final, transport failures, server
/// errors and 429 are retried up to [`ATTEMPTS`] times, other statuses fail at once.
fn fetch_https(agent: &ureq::Agent, url: &str, destination: &Path, limit: u64) -> Result<Fetched, BundleError> {
    let mut last = None;
    for attempt in 1..=ATTEMPTS {
        if attempt > 1 {
            std::thread::sleep(Duration::from_secs(u64::from(attempt - 1) * 2));
            let _ = std::fs::remove_file(destination);
        }
        let response = match agent.get(url).header("User-Agent", "elephc-bridges").call() {
            Ok(response) => response,
            Err(error) => {
                last = Some(BundleError::new(BundleErrorKind::Network, format!("cannot download '{url}': {error}")));
                continue;
            }
        };
        let status = response.status().as_u16();
        if status == 404 {
            return Err(BundleError::new(
                BundleErrorKind::Unavailable,
                format!("'{url}' does not exist (HTTP 404)"),
            ));
        }
        if !(200..300).contains(&status) {
            last = Some(BundleError::new(BundleErrorKind::Network, format!("'{url}' answered HTTP {status}")));
            if status >= 500 || status == 429 {
                continue;
            }
            break;
        }
        let reader = response.into_body().into_reader();
        match copy_bounded(reader, destination, limit, url) {
            Ok(fetched) => return Ok(fetched),
            Err(error) if error.kind == BundleErrorKind::Network => last = Some(error),
            Err(error) => return Err(error),
        }
    }
    Err(last.unwrap_or_else(|| BundleError::new(BundleErrorKind::Network, format!("cannot download '{url}'"))))
}

/// Streams `reader` into a new `destination`, hashing, and fails past `limit` bytes. A read
/// failure is a network failure (retried); a write failure is local.
fn copy_bounded(mut reader: impl Read, destination: &Path, limit: u64, url: &str) -> Result<Fetched, BundleError> {
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| BundleError::io("create", destination, error))?;
    let mut hasher = Sha256::new();
    let mut size: u64 = 0;
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(|error| {
            BundleError::new(BundleErrorKind::Network, format!("reading '{url}' failed: {error}"))
        })?;
        if read == 0 {
            break;
        }
        size += read as u64;
        if size > limit {
            return Err(BundleError::corrupt(format!("'{url}' is larger than the {limit} bytes expected")));
        }
        hasher.update(&buffer[..read]);
        output.write_all(&buffer[..read]).map_err(|error| BundleError::io("write", destination, error))?;
    }
    output.sync_all().map_err(|error| BundleError::io("flush", destination, error))?;
    Ok(Fetched { size, sha256: hex(&hasher.finalize()) })
}

/// Lowercase hexadecimal of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary directory for one test, removed by the caller.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("elephc_bundle_transport_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch");
        dir
    }

    /// A `file://` asset is copied with its size and digest; a missing one is unavailable, an
    /// oversized one refused, and other schemes are refused.
    #[test]
    fn file_assets_are_copied_and_bounded() {
        let dir = scratch("file");
        let source = dir.join("asset");
        std::fs::write(&source, b"abc").expect("write asset");
        let url = format!("file://{}", source.display());
        let fetched = fetch(&url, &dir.join("copy"), 3).expect("copy");
        assert_eq!(fetched.size, 3);
        assert_eq!(fetched.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let missing = fetch(&format!("file://{}", dir.join("nope").display()), &dir.join("x"), 3)
            .expect_err("missing asset");
        assert_eq!(missing.kind, BundleErrorKind::Unavailable);
        let large = fetch(&url, &dir.join("small"), 2).expect_err("over the limit");
        assert_eq!(large.kind, BundleErrorKind::Corrupt);
        assert!(fetch("http://example.invalid/x", &dir.join("y"), 3).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Starts a loopback HTTPS server presenting the shared test identity and answering
    /// `/asset` with `abc`, `/large` with `abcd`, `/missing` with 404, `/forbidden` with 403,
    /// and `/flaky` with 503 once and `abc` afterwards. Returns its base URL.
    fn spawn_https_server() -> String {
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let certs = rustls_pemfile::certs(&mut include_str!("../../tests/fixtures/tls/elephc-test.crt").as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .expect("parse the test certificate");
        let key = rustls_pemfile::private_key(&mut include_str!("../../tests/fixtures/tls/elephc-test.key").as_bytes())
            .expect("read the test key")
            .expect("a test key");
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .expect("server identity");
        let config = Arc::new(config);
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback");
        let port = listener.local_addr().expect("local address").port();
        let flaky = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let Ok(connection) = rustls::ServerConnection::new(config.clone()) else { continue };
                let mut tls = rustls::StreamOwned::new(connection, stream);
                let mut request = Vec::new();
                let mut byte = [0_u8; 1];
                while !request.ends_with(b"\r\n\r\n") {
                    match tls.read(&mut byte) {
                        Ok(1) => request.push(byte[0]),
                        _ => break,
                    }
                }
                let line = String::from_utf8_lossy(&request);
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, body): (&str, &[u8]) = match path.as_str() {
                    "/asset" => ("200 OK", b"abc"),
                    "/large" => ("200 OK", b"abcd"),
                    "/forbidden" => ("403 Forbidden", b""),
                    "/flaky" if flaky.fetch_add(1, Ordering::SeqCst) == 0 => ("503 Service Unavailable", b""),
                    "/flaky" => ("200 OK", b"abc"),
                    _ => ("404 Not Found", b""),
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = tls.write_all(head.as_bytes());
                let _ = tls.write_all(body);
                let _ = tls.flush();
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
        });
        format!("https://127.0.0.1:{port}")
    }

    /// Over real TLS, an asset is downloaded with its size and digest, a 404 is final and
    /// unavailable, a 503 is retried, a 403 fails without retry, and an oversized body is
    /// refused. The client skips certificate checks, which are WebPKI's and not under test.
    #[test]
    fn https_assets_follow_the_status_rules() {
        let dir = scratch("https");
        let base = spawn_https_server();
        let client = agent(ureq::tls::TlsConfig::builder().disable_verification(true).build());
        let fetched = fetch_https(&client, &format!("{base}/asset"), &dir.join("asset"), 3).expect("download");
        assert_eq!(fetched.size, 3);
        assert_eq!(fetched.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(std::fs::read(dir.join("asset")).expect("read download"), b"abc");
        let missing = fetch_https(&client, &format!("{base}/missing"), &dir.join("missing"), 3).expect_err("404");
        assert_eq!(missing.kind, BundleErrorKind::Unavailable, "{}", missing.message);
        let flaky = fetch_https(&client, &format!("{base}/flaky"), &dir.join("flaky"), 3).expect("retried");
        assert_eq!(flaky.size, 3);
        let forbidden = fetch_https(&client, &format!("{base}/forbidden"), &dir.join("forbidden"), 3).expect_err("403");
        assert_eq!(forbidden.kind, BundleErrorKind::Network);
        assert!(forbidden.message.contains("HTTP 403"), "{}", forbidden.message);
        let large = fetch_https(&client, &format!("{base}/large"), &dir.join("large"), 3).expect_err("too large");
        assert_eq!(large.kind, BundleErrorKind::Corrupt);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The production client refuses the loopback server's self-signed certificate: only the
    /// WebPKI roots are trusted.
    #[test]
    fn https_rejects_untrusted_certificates() {
        let dir = scratch("untrusted");
        let base = spawn_https_server();
        let error = fetch(&format!("{base}/asset"), &dir.join("asset"), 3).expect_err("untrusted");
        assert_eq!(error.kind, BundleErrorKind::Network, "{}", error.message);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
