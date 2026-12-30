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
pub struct Fetched {
    /// Bytes written.
    pub size: u64,
    /// Lowercase hexadecimal SHA-256 of those bytes.
    pub sha256: String,
}

/// Copies the asset at `url` to `destination`, refusing more than `limit` bytes.
pub fn fetch(url: &str, destination: &Path, limit: u64) -> Result<Fetched, BundleError> {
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
pub fn agent(tls: ureq::tls::TlsConfig) -> ureq::Agent {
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
pub fn fetch_https(agent: &ureq::Agent, url: &str, destination: &Path, limit: u64) -> Result<Fetched, BundleError> {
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
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}


