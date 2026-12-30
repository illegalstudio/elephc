//! Purpose:
//! Exercises native HTTP recovery and integrity checks with scripted responses.
//!
//! Called from:
//! - The native downloader unit tests through Rust's test harness.
//!
//! Key details:
//! - Runs production request, streaming and cache publication code without external network access.
//! - Scripted responses cover HTTP 618, connect timeouts, connection resets, mirrors, and checksum retries.

use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;

use super::super::{Downloader, ensure_source};
use crate::native_deps::util::unique_sibling;

const SOURCE_URL: &str = "https://github.com/kkos/oniguruma/releases/download/v6.9.10/onig-6.9.10.tar.gz";
const GNU_MIRROR: &str = "https://ftpmirror.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz";
const GNU_MIRRORS: &[&str] = &[GNU_MIRROR];
const RELEASE_URL: &str = "https://api.github.com/repos/kkos/oniguruma/releases/tags/v6.9.10";
const ASSET_URL: &str = "https://api.github.com/repos/kkos/oniguruma/releases/assets/217074598";
const EXPIRED_ASSET_URL: &str = "https://release-assets.githubusercontent.com/github-production-release-asset/expired";

/// Records each production request and provides the next scripted transport result.
struct ScriptedDownloader {
    responses: RefCell<VecDeque<Result<HttpResponse, UreqError>>>,
    requests: RefCell<Vec<(String, Option<String>)>>,
    sleeps: RefCell<Vec<Duration>>,
}

impl ScriptedDownloader {
    /// Initializes the response script with observable requests and retry delays.
    fn new(responses: Vec<Result<HttpResponse, UreqError>>) -> Self {
        Self { responses: RefCell::new(responses.into()), requests: RefCell::new(Vec::new()), sleeps: RefCell::new(Vec::new()) }
    }
}

impl Downloader for ScriptedDownloader {
    /// Uses the actual downloader while replacing only network I/O and elapsed sleep.
    fn download_to(&self, source: &SourceArchive, destination: &Path) -> Result<(), NativeError> {
        download(source, destination, |url, accept| {
            self.requests.borrow_mut().push((url.into(), accept.map(str::to_owned)));
            self.responses.borrow_mut().pop_front().expect("unexpected extra HTTP request")
        }, |delay| self.sleeps.borrow_mut().push(delay))
    }
}

/// Owns one isolated cache directory and removes it even when an assertion panics.
struct CacheFixture(PathBuf);

impl CacheFixture {
    /// Creates a unique directory for cache and publication temporary files.
    fn new() -> Self {
        let directory = unique_sibling(&std::env::temp_dir().join("elephc-http-test"), "fixture");
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }

    /// Returns the exact unpublished source cache path.
    fn cached(&self) -> PathBuf { self.0.join("source.tar.gz") }
}

impl Drop for CacheFixture {
    /// Removes only this test's owned directory on success or failure.
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

/// Pins the fixture bytes with the same source identity checks used for real archives.
fn source() -> SourceArchive {
    SourceArchive {
        https_url: SOURCE_URL,
        sha256: "f16d05ec6b29248d2c61adb1e9263f78e4f7bace1b955014a2d17872cfe4064d",
        exact_size: 7,
        body_limit: 1024,
        mirrors: &[],
    }
}

/// Builds a 200 response whose final URI can represent a followed HTTPS CDN redirect.
fn response(uri: &str, bytes: impl Into<Vec<u8>>) -> Result<HttpResponse, UreqError> {
    response_status(200, uri, bytes)
}

/// Builds a response with an explicit final status, including non-2xx CDN replies.
fn response_status(status: u16, uri: &str, bytes: impl Into<Vec<u8>>) -> Result<HttpResponse, UreqError> {
    Ok(HttpResponse { status, uri: uri.parse().unwrap(), content_length: None, body: Body::builder().data(bytes) })
}

/// Builds a 200 response whose reader fails before any archive byte is written.
fn response_reader(uri: &str, reader: impl std::io::Read + Send + Sync + 'static) -> Result<HttpResponse, UreqError> {
    Ok(HttpResponse { status: 200, uri: uri.parse().unwrap(), content_length: None, body: Body::builder().reader(reader) })
}

/// A transport error ureq reports when the source host resets the TCP connection.
fn reset_error() -> UreqError {
    UreqError::Io(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset by peer"))
}

/// Reader that fails the way a reset peer fails a body read.
struct ResetReader;

impl std::io::Read for ResetReader {
    /// Reports a connection reset instead of returning archive bytes.
    fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset by peer"))
    }
}

/// Same fixture identity as `source`, addressed at the GNU GMP URL with no mirror yet.
fn gnu_source() -> SourceArchive {
    SourceArchive { https_url: "https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz", ..source() }
}

/// Builds one expired-redirect page. Its bytes must never be published as the archive.
fn expired_page() -> Result<HttpResponse, UreqError> {
    response_status(618, EXPIRED_ASSET_URL, b"<html>jwt:expired</html>")
}

/// Checks one HTTP 618 delay against the half-to-full window of its base.
fn assert_expired_redirect_delay(delay: Duration, attempt: u32) {
    let base_ms = expired_redirect_base(attempt).as_millis();
    let delay_ms = delay.as_millis();
    assert!(
        delay_ms >= base_ms / 2 && delay_ms <= base_ms,
        "attempt {attempt}: {delay_ms}ms not in {}..={base_ms}",
        base_ms / 2,
    );
}

/// Describes the exact pinned release asset while including an unrelated asset first.
fn metadata() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "tag_name": "v6.9.10", "draft": false,
        "assets": [
            {"id": 1, "name": "other.tar.gz", "size": 7, "state": "uploaded", "browser_download_url": "https://example.invalid/other"},
            {"id": 217074598, "name": "onig-6.9.10.tar.gz", "size": 7, "state": "uploaded", "browser_download_url": SOURCE_URL}
        ]
    })).unwrap()
}

/// Proves persistent gateway failures recover the same verified source via the asset API.
#[test]
fn github_gateway_failure_recovers_verified_source() {
    for status in [502, 503, 504] { assert_gateway_recovery(status); }
}

/// Checks the complete fallback request sequence for one supported gateway status.
fn assert_gateway_recovery(status: u16) {
    let fixture = CacheFixture::new();
    let downloader = ScriptedDownloader::new(vec![
        Err(UreqError::StatusCode(status)), Err(UreqError::StatusCode(status)),
        Err(UreqError::StatusCode(status)), Err(UreqError::StatusCode(status)),
        response(RELEASE_URL, metadata()), response("https://release-assets.githubusercontent.com/fixture", b"fixture"),
    ]);
    ensure_source(&fixture.cached(), &source(), false, &downloader).unwrap();
    assert_eq!(fs::read(fixture.cached()).unwrap(), b"fixture");
    let requests = downloader.requests.borrow();
    assert_eq!(requests.len(), 6);
    assert!(requests[..4].iter().all(|request| request == &(SOURCE_URL.to_owned(), None)));
    assert_eq!(requests[4], (RELEASE_URL.into(), Some("application/vnd.github+json".into())));
    assert_eq!(requests[5], (ASSET_URL.into(), Some("application/octet-stream".into())));
    assert_eq!(*downloader.sleeps.borrow(), [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4)]);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
}

/// Adds exhausted gateway failures before the supplied API responses.
fn gateway_failure_then(responses: Vec<Result<HttpResponse, UreqError>>) -> ScriptedDownloader {
    let mut script: Vec<_> = (0..4).map(|_| Err(UreqError::StatusCode(504))).collect();
    script.extend(responses);
    ScriptedDownloader::new(script)
}

/// Asserts rejected responses leave neither a published cache entry nor temporary files.
fn assert_rejected(downloader: &ScriptedDownloader, expected: &str) -> NativeError {
    let fixture = CacheFixture::new();
    let error = ensure_source(&fixture.cached(), &source(), false, downloader).unwrap_err();
    assert!(error.to_string().contains(expected), "{error}");
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 0);
    error
}

/// Successful direct downloads and ordinary retries never consult the API.
#[test]
fn direct_source_success_avoids_github_api() {
    for retry in [false, true] {
        let fixture = CacheFixture::new();
        let mut responses = Vec::new();
        if retry { responses.push(Err(UreqError::StatusCode(504))); }
        responses.push(response(SOURCE_URL, b"fixture"));
        let downloader = ScriptedDownloader::new(responses);
        ensure_source(&fixture.cached(), &source(), false, &downloader).unwrap();
        assert_eq!(downloader.requests.borrow().len(), if retry { 2 } else { 1 });
        assert!(downloader.requests.borrow().iter().all(|(url, accept)| url == SOURCE_URL && accept.is_none()));
    }
}

/// Permanent errors, throttling and unrelated server errors retain their existing retry policy.
#[test]
fn other_http_failures_do_not_use_github_fallback() {
    for (status, attempts) in [(400, 1), (404, 1), (403, 4), (408, 4), (429, 4), (500, 4), (501, 4)] {
        let downloader = ScriptedDownloader::new((0..attempts).map(|_| Err(UreqError::StatusCode(status))).collect());
        assert_rejected(&downloader, "download failed for trusted source");
        assert_eq!(downloader.requests.borrow().len(), attempts);
        assert_eq!(downloader.sleeps.borrow().len(), attempts - 1);
    }
}

/// Unsupported URL shapes never construct a fallback API request, even after gateway failures.
#[test]
fn github_fallback_rejects_ambiguous_source_urls() {
    for url in [
        "https://example.com/kkos/oniguruma/releases/download/v6.9.10/onig-6.9.10.tar.gz",
        "https://github.com.evil.invalid/kkos/oniguruma/releases/download/v6.9.10/onig.tar.gz",
        "https://github.com@evil.invalid/kkos/oniguruma/releases/download/v6.9.10/onig.tar.gz",
        "https://github.com/kkos/oniguruma/archive/refs/tags/v6.9.10.tar.gz",
        "https://github.com/kkos/oniguruma/releases/download/../onig.tar.gz",
        "https://github.com/kkos/oniguruma/releases/download/v6.9.10/onig.tar.gz?other=1",
        "https://github.com/kkos/oniguruma/releases/download/v6.9.10/onig.tar.gz#fragment",
        "https://github.com/kkos/oniguruma/releases/download/v6.9.10/onig%2F.tar.gz",
        "https://github.com//oniguruma/releases/download/v6.9.10/onig.tar.gz",
    ] {
        let fixture = CacheFixture::new();
        let downloader = gateway_failure_then(Vec::new());
        let source = SourceArchive { https_url: url, ..source() };
        assert!(ensure_source(&fixture.cached(), &source, false, &downloader).is_err());
        assert_eq!(downloader.requests.borrow().len(), 4);
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 0);
    }
}

/// Every GitHub source currently pinned in the catalog can use the narrow URL resolver.
#[test]
fn catalog_github_release_sources_support_fallback() {
    let mut count = 0;
    for package in crate::native_deps::catalog::packages() {
        for version in package.versions {
            if version.source.https_url.starts_with("https://github.com/") {
                assert!(github::ReleaseAsset::from_source(version.source.https_url).is_some(), "{}", version.source.https_url);
                count += 1;
            }
        }
    }
    assert!(count > 0);
}

/// Missing, duplicate, malformed and mismatched metadata cannot select an archive.
#[test]
fn github_fallback_requires_exact_release_asset_metadata() {
    for case in 0..9 {
        let mut release: serde_json::Value = serde_json::from_slice(&metadata()).unwrap();
        match case {
            0 => release["tag_name"] = "v9.9.9".into(),
            1 => release["draft"] = true.into(),
            2 => release["assets"][1]["name"] = "another.tar.gz".into(),
            3 => release["assets"][1]["size"] = 8.into(),
            4 => release["assets"][1]["browser_download_url"] = "https://evil.invalid/source".into(),
            5 => release["assets"][1]["state"] = "new".into(),
            6 => release["assets"][1]["id"] = 0.into(),
            7 => release["assets"].as_array_mut().unwrap().push(serde_json::from_slice::<serde_json::Value>(&metadata()).unwrap()["assets"][1].clone()),
            8 => release["assets"][1]["id"] = "not-an-id".into(),
            _ => unreachable!(),
        }
        let downloader = gateway_failure_then(vec![response(RELEASE_URL, serde_json::to_vec(&release).unwrap())]);
        assert_rejected(&downloader, "GitHub fallback failed");
        assert_eq!(downloader.requests.borrow().len(), 5);
    }
    let downloader = gateway_failure_then(vec![response(RELEASE_URL, b"not json")]);
    assert_rejected(&downloader, "invalid GitHub release metadata");
}

/// Metadata reads reject HTTPS downgrades and bound both advertised and actual response size.
#[test]
fn github_fallback_bounds_metadata_and_requires_https() {
    let mut oversized_header = response(RELEASE_URL, b"").unwrap();
    oversized_header.content_length = Some((1024 * 1024_u64) + 1);
    for (metadata, expected) in [
        (response("http://api.github.com/fixture", self::metadata()), "non-HTTPS"),
        (Ok(oversized_header), "exceeds 1 MiB"),
        (response(RELEASE_URL, vec![b' '; ((1024 * 1024_u64) + 1) as usize]), "exceeds 1 MiB"),
    ] {
        let downloader = gateway_failure_then(vec![metadata]);
        assert_rejected(&downloader, expected);
        assert_eq!(downloader.requests.borrow().len(), 5);
    }
}

/// A secondary API failure is final, including rate limits, with the original source error retained.
#[test]
fn github_fallback_api_failures_are_bounded() {
    for status in [403, 404, 429, 502, 503, 504] {
        for asset_failure in [false, true] {
            let mut responses = Vec::new();
            if asset_failure { responses.push(response(RELEASE_URL, metadata())); }
            responses.push(Err(UreqError::StatusCode(status)));
            let downloader = gateway_failure_then(responses);
            let error = assert_rejected(&downloader, "GitHub release asset API request failed");
            assert!(error.to_string().contains(SOURCE_URL));
            assert!(error.to_string().contains("504"));
            if matches!(status, 403 | 429) { assert!(error.to_string().contains("rate limited")); }
            assert_eq!(downloader.requests.borrow().len(), if asset_failure { 6 } else { 5 });
            assert_eq!(downloader.sleeps.borrow().len(), 3);
        }
    }
}

/// Repeats an exhausted gateway failure and one asset body for each checksum attempt.
fn gateway_asset_script(bytes: &[u8], times: u32) -> ScriptedDownloader {
    let mut script = Vec::new();
    for _ in 0..times {
        script.extend((0..4).map(|_| Err(UreqError::StatusCode(504))));
        script.push(response(RELEASE_URL, metadata()));
        script.push(response(ASSET_URL, bytes.to_vec()));
    }
    ScriptedDownloader::new(script)
}

/// Fallback bodies keep the exact checksum, exact size, streaming cap and HTTPS requirements.
#[test]
fn github_fallback_rejects_invalid_archive_bodies() {
    let mut oversized_header = response(ASSET_URL, b"fixture").unwrap();
    oversized_header.content_length = Some(source().body_limit + 1);
    let mut expected_sleeps = Vec::new();
    for _ in 0..CHECKSUM_ATTEMPTS {
        expected_sleeps.extend([Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4)]);
    }
    for bytes in [b"altered".as_slice(), b"fixtur".as_slice()] {
        let downloader = gateway_asset_script(bytes, CHECKSUM_ATTEMPTS);
        let error = assert_rejected(&downloader, "checksum/size mismatch");
        assert!(error.to_string().contains("(HTTP 200)"), "{error}");
        assert_eq!(downloader.requests.borrow().len(), 6 * CHECKSUM_ATTEMPTS as usize);
        assert_eq!(*downloader.sleeps.borrow(), expected_sleeps);
    }
    for (body, expected) in [
        (response(ASSET_URL, vec![b'x'; 1025]), "exceeds 1024 byte limit"),
        (Ok(oversized_header), "exceeds 1024 byte limit"),
        (response("http://example.invalid/source", b"fixture"), "non-HTTPS"),
    ] {
        let downloader = gateway_failure_then(vec![response(RELEASE_URL, metadata()), body]);
        assert_rejected(&downloader, expected);
        assert_eq!(downloader.requests.borrow().len(), 6);
    }
}

/// Classifies final HTTP statuses before a body can be treated as a source archive.
#[test]
fn non_success_status_becomes_retryable_status_error() {
    let Err(expired) = accept_http_status(expired_page()) else {
        panic!("HTTP 618 was accepted as a source response");
    };
    assert!(matches!(expired, UreqError::StatusCode(618)));
    assert!(retryable_download_error(&expired));
    assert!(github_asset_fallback(&expired));
    let Err(missing) = accept_http_status(response_status(404, SOURCE_URL, b"missing")) else {
        panic!("HTTP 404 was accepted as a source response");
    };
    assert!(matches!(missing, UreqError::StatusCode(404)));
    assert!(!retryable_download_error(&missing));
    assert!(!github_asset_fallback(&missing));
    assert!(accept_http_status(response_status(201, SOURCE_URL, b"fixture")).is_ok());
    assert!(github_asset_fallback(&UreqError::StatusCode(502)));
    assert!(!github_asset_fallback(&UreqError::StatusCode(500)));
}

/// HTTP 618 waits on the 6s/10s/14s bases, scaled down to half, and other statuses keep 1s/2s/4s.
#[test]
fn retry_delays_distinguish_expired_redirects_from_ordinary_failures() {
    let total = expired_redirect_base(1) + expired_redirect_base(2) + expired_redirect_base(3);
    assert_eq!(total, Duration::from_secs(30));
    assert_eq!(apply_jitter(Duration::from_secs(6), 500), Duration::from_secs(3));
    assert_eq!(apply_jitter(Duration::from_secs(6), 1000), Duration::from_secs(6));
    for seed in [0_u64, 500, 1000, u64::MAX] {
        let scale = jitter_permille(seed);
        assert!((500..=1000).contains(&scale), "{scale}");
    }
    for attempt in 1..=3 {
        for _ in 0..32 {
            assert_expired_redirect_delay(retry_delay(attempt, &UreqError::StatusCode(618)), attempt);
        }
        assert_eq!(retry_delay(attempt, &UreqError::StatusCode(504)), Duration::from_secs(1_u64 << (attempt - 1)));
    }
    let warning = checksum_mismatch_warning(SOURCE_URL, 1, 200, 430);
    assert!(warning.contains("HTTP 200"), "{warning}");
    assert!(warning.contains("430 bytes"), "{warning}");
    assert!(warning.contains(SOURCE_URL), "{warning}");
}

/// A 618 page is not saved, and the retry requests the catalog URL rather than the signed redirect.
#[test]
fn expired_redirect_retries_catalog_url_and_discards_error_page() {
    let fixture = CacheFixture::new();
    let downloader = ScriptedDownloader::new(vec![expired_page(), response(SOURCE_URL, b"fixture")]);
    ensure_source(&fixture.cached(), &source(), false, &downloader).unwrap();
    assert_eq!(fs::read(fixture.cached()).unwrap(), b"fixture");
    let requests = downloader.requests.borrow();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|request| request == &(SOURCE_URL.to_owned(), None)));
    assert!(!requests.iter().any(|request| request.0 == EXPIRED_ASSET_URL));
    let sleeps = downloader.sleeps.borrow();
    assert_eq!(sleeps.len(), 1);
    assert_expired_redirect_delay(sleeps[0], 1);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
}

/// Four expired redirects fall through to the release-asset API and still publish the verified archive.
#[test]
fn expired_redirect_uses_github_asset_api() {
    let fixture = CacheFixture::new();
    let mut responses = (0..TRANSPORT_ATTEMPTS).map(|_| expired_page()).collect::<Vec<_>>();
    responses.push(response(RELEASE_URL, metadata()));
    responses.push(response(ASSET_URL, b"fixture"));
    let downloader = ScriptedDownloader::new(responses);
    ensure_source(&fixture.cached(), &source(), false, &downloader).unwrap();
    assert_eq!(fs::read(fixture.cached()).unwrap(), b"fixture");
    let requests = downloader.requests.borrow();
    assert_eq!(requests.len(), 6);
    assert!(requests[..TRANSPORT_ATTEMPTS as usize].iter().all(|request| request == &(SOURCE_URL.to_owned(), None)));
    assert_eq!(requests[4], (RELEASE_URL.into(), Some("application/vnd.github+json".into())));
    assert_eq!(requests[5], (ASSET_URL.into(), Some("application/octet-stream".into())));
    let sleeps = downloader.sleeps.borrow();
    assert_eq!(sleeps.len(), 3);
    for (attempt, delay) in sleeps.iter().enumerate() {
        assert_expired_redirect_delay(*delay, (attempt as u32) + 1);
    }
}

/// An expired redirect for a non-release URL is retried and then dropped without writing the page.
#[test]
fn expired_redirect_without_asset_api_is_not_saved() {
    let fixture = CacheFixture::new();
    let downloader = ScriptedDownloader::new((0..TRANSPORT_ATTEMPTS).map(|_| expired_page()).collect());
    let source = SourceArchive { https_url: "https://example.invalid/archive.tar.gz", ..source() };
    let error = ensure_source(&fixture.cached(), &source, false, &downloader).unwrap_err();
    assert!(error.to_string().contains("http status: 618"), "{error}");
    assert_eq!(downloader.requests.borrow().len(), TRANSPORT_ATTEMPTS as usize);
    assert_eq!(downloader.sleeps.borrow().len(), (TRANSPORT_ATTEMPTS - 1) as usize);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 0);
}

/// A non-retryable final status is rejected once, even when the transport reports it as success.
#[test]
fn final_client_error_is_not_saved_or_retried() {
    let downloader = ScriptedDownloader::new(vec![response_status(404, SOURCE_URL, b"missing")]);
    let error = assert_rejected(&downloader, "http status: 404");
    assert!(error.to_string().contains(SOURCE_URL), "{error}");
    assert_eq!(downloader.requests.borrow().len(), 1);
    assert!(downloader.sleeps.borrow().is_empty());
}

/// Ordinary server failures keep the short backoff and do not gain the GitHub asset fallback.
#[test]
fn successful_transport_of_http_500_keeps_ordinary_retries() {
    let downloader = ScriptedDownloader::new((0..TRANSPORT_ATTEMPTS).map(|_| response_status(500, SOURCE_URL, b"unavailable")).collect());
    assert_rejected(&downloader, "http status: 500");
    assert_eq!(downloader.requests.borrow().len(), TRANSPORT_ATTEMPTS as usize);
    assert!(downloader.requests.borrow().iter().all(|request| request == &(SOURCE_URL.to_owned(), None)));
    assert_eq!(*downloader.sleeps.borrow(), [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4)]);
}

/// A wrong 200 body is discarded and the catalog URL is downloaded again before the failure sticks.
#[test]
fn checksum_mismatch_retries_whole_download_then_fails() {
    let downloader = ScriptedDownloader::new((0..CHECKSUM_ATTEMPTS).map(|_| response(SOURCE_URL, b"nope")).collect());
    let error = assert_rejected(&downloader, "checksum/size mismatch");
    assert!(error.to_string().contains("(HTTP 200)"), "{error}");
    assert!(error.to_string().contains("got 4 bytes"), "{error}");
    assert_eq!(downloader.requests.borrow().len(), CHECKSUM_ATTEMPTS as usize);
    assert!(downloader.requests.borrow().iter().all(|request| request == &(SOURCE_URL.to_owned(), None)));
    assert!(downloader.sleeps.borrow().is_empty());
}

/// A connect timeout is retried on the catalog URL and does not consult the GitHub API.
#[test]
fn connect_timeout_retries_then_accepts_the_catalog_body() {
    let fixture = CacheFixture::new();
    let downloader = ScriptedDownloader::new(vec![
        Err(UreqError::Timeout(ureq::Timeout::Connect)),
        response(SOURCE_URL, b"fixture"),
    ]);
    ensure_source(&fixture.cached(), &source(), false, &downloader).unwrap();
    assert_eq!(fs::read(fixture.cached()).unwrap(), b"fixture");
    assert_eq!(downloader.requests.borrow().len(), 2);
    assert!(downloader.requests.borrow().iter().all(|request| request == &(SOURCE_URL.to_owned(), None)));
    assert_eq!(*downloader.sleeps.borrow(), [Duration::from_secs(1)]);
}

/// A connection reset while opening the source host is retried like any other transport error.
#[test]
fn connection_reset_retries_then_accepts_the_catalog_body() {
    let fixture = CacheFixture::new();
    let downloader = ScriptedDownloader::new(vec![
        Err(reset_error()),
        response(SOURCE_URL, b"fixture"),
    ]);
    ensure_source(&fixture.cached(), &source(), false, &downloader).unwrap();
    assert_eq!(fs::read(fixture.cached()).unwrap(), b"fixture");
    assert_eq!(downloader.requests.borrow().as_slice(), [(SOURCE_URL.to_owned(), None), (SOURCE_URL.to_owned(), None)]);
    assert_eq!(*downloader.sleeps.borrow(), [Duration::from_secs(1)]);
}

/// Exhausted connect timeouts on ftp.gnu.org move to the catalogued mirror and still verify SHA-256.
#[test]
fn connect_timeout_falls_back_to_the_gnu_mirror() {
    let fixture = CacheFixture::new();
    let mut source = gnu_source();
    source.mirrors = GNU_MIRRORS;
    let mut responses = (0..TRANSPORT_ATTEMPTS).map(|_| Err(UreqError::Timeout(ureq::Timeout::Connect))).collect::<Vec<_>>();
    responses.push(response(GNU_MIRROR, b"fixture"));
    let downloader = ScriptedDownloader::new(responses);
    ensure_source(&fixture.cached(), &source, false, &downloader).unwrap();
    assert_eq!(fs::read(fixture.cached()).unwrap(), b"fixture");
    let requests = downloader.requests.borrow();
    assert_eq!(requests.len(), TRANSPORT_ATTEMPTS as usize + 1);
    assert!(requests[..TRANSPORT_ATTEMPTS as usize].iter().all(|request| request.0 == source.https_url));
    assert_eq!(requests[TRANSPORT_ATTEMPTS as usize].0, GNU_MIRROR);
    assert_eq!(*downloader.sleeps.borrow(), [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4)]);
}

/// A permanent HTTP status stays on the canonical URL even when a mirror is catalogued.
#[test]
fn http_404_does_not_use_a_mirror() {
    let mut source = gnu_source();
    source.mirrors = GNU_MIRRORS;
    let downloader = ScriptedDownloader::new(vec![response_status(404, source.https_url, b"missing")]);
    let fixture = CacheFixture::new();
    let error = ensure_source(&fixture.cached(), &source, false, &downloader).unwrap_err();
    assert!(error.to_string().contains("http status: 404"), "{error}");
    assert_eq!(downloader.requests.borrow().len(), 1);
    assert_eq!(downloader.requests.borrow()[0].0, source.https_url);
}

/// A reset while reading the body discards the partial file and downloads the catalog URL again.
#[test]
fn connection_reset_during_body_retries_the_whole_download() {
    let fixture = CacheFixture::new();
    let downloader = ScriptedDownloader::new(vec![
        response_reader(SOURCE_URL, ResetReader),
        response(SOURCE_URL, b"fixture"),
    ]);
    ensure_source(&fixture.cached(), &source(), false, &downloader).unwrap();
    assert_eq!(fs::read(fixture.cached()).unwrap(), b"fixture");
    assert_eq!(downloader.requests.borrow().len(), 2);
    assert_eq!(*downloader.sleeps.borrow(), [Duration::from_secs(1)]);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
}

/// One mismatched body does not fail the install when a later attempt matches the catalog.
#[test]
fn checksum_mismatch_accepts_a_later_matching_body() {
    let fixture = CacheFixture::new();
    let downloader = ScriptedDownloader::new(vec![response(SOURCE_URL, b"nope"), response(SOURCE_URL, b"fixture")]);
    ensure_source(&fixture.cached(), &source(), false, &downloader).unwrap();
    assert_eq!(fs::read(fixture.cached()).unwrap(), b"fixture");
    assert_eq!(downloader.requests.borrow().len(), 2);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
}

/// Offline misses and verified cache hits cannot reach either network endpoint.
#[test]
fn github_source_offline_and_cache_hits_avoid_requests() {
    let fixture = CacheFixture::new();
    let downloader = ScriptedDownloader::new(Vec::new());
    assert!(ensure_source(&fixture.cached(), &source(), true, &downloader).is_err());
    fs::write(fixture.cached(), b"fixture").unwrap();
    for offline in [true, false] {
        ensure_source(&fixture.cached(), &source(), offline, &downloader).unwrap();
    }
    assert!(downloader.requests.borrow().is_empty());
}
