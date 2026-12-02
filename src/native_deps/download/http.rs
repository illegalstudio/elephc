//! Purpose:
//! Downloads bounded HTTPS source bodies and verifies their catalog identity.
//!
//! Called from:
//! - HttpsDownloader during explicit native source installation.
//!
//! Key details:
//! - A final status outside 200–299 is an error, so a CDN error page is never saved.
//! - HTTP 618 is retried from the catalog URL with a jittered ~30s budget, then the GitHub asset API.
//! - A checksum or size mismatch retries the whole download twice before failing.
//! - Request and sleep injection exercise production retry and streaming paths without a network.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use ureq::{Body, Error as UreqError, ResponseExt};

use super::super::catalog::SourceArchive;
use super::super::error::{NativeError, NativeErrorKind};

mod github;

/// Transport attempts for one download, including the first request.
const TRANSPORT_ATTEMPTS: u32 = 4;

/// Checksum attempts for one source: the first download plus two whole-download retries.
const CHECKSUM_ATTEMPTS: u32 = 3;

/// Response facts consumed by both source streaming and bounded metadata parsing.
pub(super) struct HttpResponse {
    status: u16,
    uri: ureq::http::Uri,
    content_length: Option<u64>,
    body: Body,
}

impl HttpResponse {
    /// Preserves the final status, URI, and declared length from the HTTPS transport.
    pub(super) fn from_response(response: ureq::http::Response<Body>) -> Self {
        let status = response.status().as_u16();
        let uri = response.get_uri().clone();
        let content_length = response.headers().get("content-length")
            .and_then(|value| value.to_str().ok()).and_then(|value| value.parse().ok());
        Self { status, uri, content_length, body: response.into_body() }
    }
}

/// HTTP status and received size of a body that failed the catalog identity check.
struct MismatchFacts {
    status: u16,
    size: u64,
}

/// A failed write of one response, with checksum facts when the body was the wrong object.
struct StreamFailure {
    error: NativeError,
    mismatch: Option<MismatchFacts>,
}

impl StreamFailure {
    /// Wraps a failure that must not start another checksum attempt.
    fn fatal(error: NativeError) -> Self {
        Self { error, mismatch: None }
    }
}

/// Retries source requests, then streams one response under the unchanged catalog constraints.
///
/// A checksum or size mismatch retries the whole download twice. Each attempt starts at the
/// catalog URL again; signed redirect targets from earlier responses are not reused.
pub(super) fn download(
    source: &SourceArchive,
    destination: &Path,
    mut transport: impl FnMut(&str, Option<&str>) -> Result<HttpResponse, UreqError>,
    mut sleep: impl FnMut(Duration),
) -> Result<(), NativeError> {
    if !source.https_url.starts_with("https://") {
        return Err(NativeError::new(NativeErrorKind::Network, "catalog source URL is not HTTPS"));
    }
    let mut request = |url: &str, accept: Option<&str>| accept_http_status(transport(url, accept));
    let mut mismatch = None;
    for attempt in 1..=CHECKSUM_ATTEMPTS {
        if attempt > 1 {
            remove_partial(destination)?;
        }
        let response = fetch_source(source, &mut request, &mut sleep)?;
        match write_verified(source, destination, response) {
            Ok(()) => return Ok(()),
            Err(StreamFailure { error, mismatch: Some(facts) }) if attempt < CHECKSUM_ATTEMPTS => {
                eprintln!("{}", checksum_mismatch_warning(source.https_url, attempt, facts.status, facts.size));
                mismatch = Some(error);
            }
            Err(StreamFailure { error, .. }) => return Err(error),
        }
    }
    Err(mismatch.expect("checksum retries record the mismatch"))
}

/// Requests the catalog URL until it succeeds, a permanent error occurs, or the GitHub asset API is used.
///
/// Every direct attempt passes `source.https_url`. The transport follows redirects only inside
/// that call, so an expired signed release-asset URL cannot be replayed.
fn fetch_source(
    source: &SourceArchive,
    transport: &mut impl FnMut(&str, Option<&str>) -> Result<HttpResponse, UreqError>,
    sleep: &mut impl FnMut(Duration),
) -> Result<HttpResponse, NativeError> {
    let mut attempt = 1_u32;
    loop {
        match transport(source.https_url, None) {
            Ok(response) => return Ok(response),
            Err(error) if attempt < TRANSPORT_ATTEMPTS && retryable_download_error(&error) => {
                let delay = retry_delay(attempt, &error);
                eprintln!(
                    "native network warning: download attempt {attempt} failed for trusted source '{}': {error}; retrying in {:.1}s",
                    source.https_url,
                    delay.as_secs_f64(),
                );
                sleep(delay);
                attempt += 1;
            }
            Err(error) => {
                if github_asset_fallback(&error) {
                    if let Some(asset) = github::ReleaseAsset::from_source(source.https_url) {
                        eprintln!(
                            "native network warning: trusted source '{}' still failed after {attempt} attempts: {error}; trying the same GitHub release asset through the API",
                            source.https_url,
                        );
                        return asset.download(source, transport).map_err(|fallback| NativeError::new(
                            fallback.kind,
                            format!("download failed for trusted source '{}': {error}; GitHub fallback failed: {fallback}", source.https_url),
                        ));
                    }
                }
                return Err(NativeError::new(
                    NativeErrorKind::Network,
                    format!("download failed for trusted source '{}': {error}", source.https_url),
                ));
            }
        }
    }
}

/// Rejects a final status outside 200–299 before any response body can be written.
///
/// ureq only turns 400–599 into errors. GitHub's release CDN answers an expired
/// signed redirect with HTTP 618, which would otherwise be stored as the archive.
fn accept_http_status(result: Result<HttpResponse, UreqError>) -> Result<HttpResponse, UreqError> {
    match result {
        Ok(response) if is_success_status(response.status) => Ok(response),
        Ok(response) => Err(UreqError::StatusCode(response.status)),
        Err(error) => Err(error),
    }
}

/// Reports whether the final HTTP status is in the 200–299 range.
fn is_success_status(status: u16) -> bool {
    (200..300).contains(&status)
}

/// Returns whether exhausted attempts should resolve the same GitHub release asset through the API.
fn github_asset_fallback(error: &UreqError) -> bool {
    matches!(error, UreqError::StatusCode(502 | 503 | 504 | 618))
}

/// Sleep before the next transport attempt.
///
/// Ordinary transient failures keep the 1s, 2s, 4s schedule. HTTP 618 waits longer because
/// GitHub can cache a 302 whose signed asset URL is already expired. The three bases are
/// 6s, 10s, and 14s (30s), each scaled to 50–100% so concurrent jobs do not retry in step.
fn retry_delay(attempt: u32, error: &UreqError) -> Duration {
    if matches!(error, UreqError::StatusCode(618)) {
        apply_jitter(expired_redirect_base(attempt), jitter_permille(jitter_seed()))
    } else {
        Duration::from_secs(1_u64 << (attempt - 1))
    }
}

/// Base delay for one HTTP 618 retry. Attempts 1, 2, and 3 sum to 30 seconds before jitter.
fn expired_redirect_base(attempt: u32) -> Duration {
    let secs = match attempt {
        1 => 6,
        2 => 10,
        _ => 14,
    };
    Duration::from_secs(secs)
}

/// Scales `base` by `permille` / 1000.
fn apply_jitter(base: Duration, permille: u64) -> Duration {
    let millis = u64::try_from(base.as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(millis.saturating_mul(permille) / 1000)
}

/// Returns a scale in the closed range 500..=1000.
fn jitter_permille(seed: u64) -> u64 {
    500 + (seed % 501)
}

/// Mixes the clock and process id so concurrent downloads do not share one delay.
fn jitter_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::from(duration.subsec_nanos()))
        .unwrap_or(0);
    nanos.wrapping_mul(0x9E37_79B9).wrapping_add(u64::from(std::process::id()))
}

/// Warning printed before a checksum or size mismatch retries the whole download.
fn checksum_mismatch_warning(url: &str, attempt: u32, status: u16, size: u64) -> String {
    format!(
        "native network warning: trusted source '{url}' checksum/size mismatch on attempt {attempt}: HTTP {status}, {size} bytes; retrying download"
    )
}

/// Streams one successful response and checks it against the catalog size and SHA-256.
fn write_verified(source: &SourceArchive, destination: &Path, mut response: HttpResponse) -> Result<(), StreamFailure> {
    let status = response.status;
    if response.uri.scheme_str() != Some("https") {
        return Err(StreamFailure::fatal(NativeError::new(NativeErrorKind::Network, "native download ended at a non-HTTPS URL")));
    }
    if response.content_length.is_some_and(|length| length > source.body_limit) {
        return Err(StreamFailure::fatal(NativeError::new(
            NativeErrorKind::Integrity,
            format!("native source body exceeds {} byte limit", source.body_limit),
        )));
    }
    let mut output = OpenOptions::new().write(true).create_new(true).open(destination)
        .map_err(|error| StreamFailure::fatal(NativeError::io("create unique native download temporary file", destination, error)))?;
    let mut reader = response.body.as_reader();
    let mut total = 0_u64;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(|error| StreamFailure::fatal(NativeError::new(
            NativeErrorKind::Network,
            format!("read native HTTPS response: {error}"),
        )))?;
        if read == 0 { break; }
        total = total.checked_add(read as u64).ok_or_else(|| StreamFailure::fatal(NativeError::new(
            NativeErrorKind::Integrity,
            "native source length overflow",
        )))?;
        if total > source.body_limit {
            return Err(StreamFailure::fatal(NativeError::new(
                NativeErrorKind::Integrity,
                format!("native source body exceeds {} byte limit", source.body_limit),
            )));
        }
        digest.update(&buffer[..read]);
        output.write_all(&buffer[..read]).map_err(|error| StreamFailure::fatal(NativeError::io(
            "write native download temporary file",
            destination,
            error,
        )))?;
    }
    let sha256 = format!("{:x}", digest.finalize());
    if total != source.exact_size || sha256 != source.sha256 {
        return Err(StreamFailure {
            error: NativeError::new(
                NativeErrorKind::Integrity,
                format!(
                    "native source stream checksum/size mismatch: expected {} bytes and {}, got {} bytes and {} (HTTP {status})",
                    source.exact_size, source.sha256, total, sha256
                ),
            ),
            mismatch: Some(MismatchFacts { status, size: total }),
        });
    }
    output.sync_all().map_err(|error| StreamFailure::fatal(NativeError::io(
        "flush native download temporary file",
        destination,
        error,
    )))?;
    Ok(())
}

/// Deletes a rejected download so the next attempt can create the same temporary path.
fn remove_partial(path: &Path) -> Result<(), NativeError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(NativeError::io("remove partial native download", path, error)),
    }
}

/// Returns whether another request can safely recover from a transient transport or server error.
pub(super) fn retryable_download_error(error: &UreqError) -> bool {
    match error {
        // Public artifact CDNs can answer 403 for a transient edge or rate-limit denial.
        // HTTP 618 is GitHub's expired release-asset token. Catalog URLs are fixed and
        // trusted, so the existing bounded retry remains safe.
        UreqError::StatusCode(status) => {
            *status == 403 || *status == 408 || *status == 429 || *status == 618 || (500..=599).contains(status)
        }
        UreqError::Protocol(_)
        | UreqError::Io(_)
        | UreqError::Timeout(_)
        | UreqError::HostNotFound
        | UreqError::ConnectionFailed => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
