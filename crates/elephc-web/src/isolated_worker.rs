//! Purpose:
//! Isolated per-worker HTTP serving: prestart a threadless handler broker,
//! register a TCP or inherited Unix listener, and stream isolated PHP responses
//! through Tokio.
//!
//! Called from:
//! - `crate::server::spawn_worker` for pool- and request-isolated children.
//!
//! Key details:
//! - PHP runs only in persistent-pool or disposable-request handler children.
//! - Connection tasks perform async IPC and never fork or consume a blocking pool.
//! - The listener follows `crate::listener`: per-worker `SO_REUSEPORT` on Linux,
//!   one inherited socket on Apple targets, or the inherited Unix listener.

use std::convert::Infallible;
use std::fmt;
use std::io::Write;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Limited};
use hyper::body::{Body, Bytes, Frame, SizeHint};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::sync::{mpsc, watch};

use crate::forwarded::{self, TrustedProxies};
use crate::handler_broker::{BrokerMode, HandlerBroker, HandlerResponse, PrestartedBroker};
use crate::handler_ipc::{HandlerRequest, ResponseFrame, MAX_REQUEST_BODY_BYTES};
use crate::listener::{ListenSource, Listener};
use crate::probe_route;
use crate::session::upload_progress;

/// Number of requests this worker has served, used by `--max-requests` recycling.
/// Process-local (each forked worker has its own copy starting at 0).
static SERVED: AtomicUsize = AtomicUsize::new(0);

/// Records one completed isolated handler and broadcasts a graceful recycle at the quota.
fn record_completed_request(max_requests: usize, recycle: &watch::Sender<bool>) {
    // Unbounded recycling is the default; do not pay an atomic read-modify-write
    // per request when the counter cannot trigger anything.
    if max_requests == 0 {
        return;
    }
    let served = SERVED.fetch_add(1, Ordering::Relaxed) + 1;
    if served >= max_requests {
        let _ = recycle.send(true);
    }
}

/// Exit code a worker child uses for a planned `--max-requests` recycle.
/// Distinct from 0 (clean exit), 1 (worker setup/handler errors), and 2 (usage
/// errors) so the master can tell an intentional recycle from a genuine crash:
/// under sustained traffic a worker can serve its whole quota in well under the
/// master's fast-death window, and counting that as a crash-on-startup would
/// shut the server down. Checked by `server::is_planned_recycle`.
pub(crate) const RECYCLE_EXIT_CODE: i32 = 86;

/// Per-worker serving configuration. It is cloned into each connection task
/// because the trusted-proxy allowlist owns a shared allocation.
#[derive(Clone)]
pub struct WorkerConfig {
    /// Max request body in bytes; `0` = unlimited (over-limit → HTTP 413).
    pub max_body: usize,
    /// Body receive deadline in seconds; `0` = unlimited (deadline → HTTP 408).
    pub body_read_secs: u64,
    /// Response backpressure deadline in seconds; `0` = unlimited.
    pub response_write_secs: u64,
    /// Recycle the worker after this many requests; `0` = never.
    pub max_requests: usize,
    /// Log one line per request to stderr.
    pub access_log: bool,
    /// Per-request handler time limit in seconds; `0` = no limit.
    pub max_exec_secs: u32,
    /// Concurrent connections this worker keeps open; `0` = unlimited. Past the cap a new
    /// connection is accepted and closed immediately, as `php -S` does.
    pub max_connections: usize,
    /// gzip the response body when the client sent `Accept-Encoding: gzip`.
    pub gzip: bool,
    /// Persistent-pool or disposable-request handler lifecycle.
    pub handler_mode: BrokerMode,
    /// Maximum handler processes owned by this worker's broker.
    pub handler_concurrency: usize,
    /// Requests served by one pool child before planned replacement; `0` = never.
    pub max_handler_requests: usize,
    /// Peers allowed to supply Forwarded / X-Forwarded-* headers.
    pub trusted_proxies: TrustedProxies,
}

/// Minimum response size (bytes) worth gzip-compressing; below this the framing
/// overhead outweighs the savings.
const GZIP_MIN_LEN: usize = 256;
/// Number of body frames queued per response before child-side backpressure applies.
const RESPONSE_CHANNEL_CAPACITY: usize = 8;

/// Ignores process-level SIGPIPE so closed IPC/TCP peers surface as I/O errors.
fn ignore_sigpipe() {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_IGN;
        libc::sigemptyset(&mut action.sa_mask);
        action.sa_flags = 0;
        libc::sigaction(libc::SIGPIPE, &action, std::ptr::null_mut());
    }
}

/// Response state returned once an isolated PHP handler commits its headers.
struct HandlerResult {
    status: u16,
    headers: Vec<(String, String)>,
    body: WebBody,
}

/// Error surfaced to Hyper when a committed handler response becomes incomplete.
#[derive(Debug)]
struct ResponseStreamError;

impl fmt::Display for ResponseStreamError {
    /// Describes why Hyper must abort the HTTP response instead of ending it cleanly.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("handler response ended before its completion frame")
    }
}

impl std::error::Error for ResponseStreamError {}

/// Result of waiting for Hyper's bounded response queue to accept one frame.
enum SendFrameResult {
    Sent,
    Closed,
    TimedOut,
}

/// Hyper body backed by a bounded handler-response channel.
struct WebBody {
    receiver: mpsc::Receiver<Frame<Bytes>>,
    exact_len: Option<u64>,
    aborted: Arc<AtomicBool>,
    abort_reported: bool,
}

impl Body for WebBody {
    type Data = Bytes;
    type Error = ResponseStreamError;

    /// Polls the next bounded handler chunk or the end of the response stream.
    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        match this.receiver.poll_recv(context) {
            Poll::Ready(Some(frame)) => Poll::Ready(Some(Ok(frame))),
            Poll::Ready(None)
                if this.aborted.load(Ordering::Acquire) && !this.abort_reported =>
            {
                this.abort_reported = true;
                Poll::Ready(Some(Err(ResponseStreamError)))
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }

    /// Reports an unknown streaming size so Hyper selects chunked framing when needed.
    fn size_hint(&self) -> SizeHint {
        match self.exact_len {
            Some(length) => SizeHint::with_exact(length),
            None => SizeHint::default(),
        }
    }
}

/// Serves HTTP on `source` in this worker process. Builds a current-thread
/// tokio runtime and loops accepting connections, serving each with the PHP
/// handler per `WorkerConfig`.
pub fn serve(source: ListenSource, handler: extern "C" fn(), cfg: WorkerConfig) {
    let WorkerConfig {
        max_body,
        body_read_secs,
        response_write_secs,
        max_requests,
        access_log,
        max_exec_secs,
        max_connections,
        gzip,
        handler_mode,
        handler_concurrency,
        max_handler_requests,
        trusted_proxies,
    } = cfg;
    ignore_sigpipe();
    unsafe { crate::session::elephc_web_session_reset() };
    upload_progress::initialize_config();
    // This process is still single-threaded and owns no Tokio resources here.
    // The broker inherits only stable compiler/runtime state, then becomes the
    // sole process allowed to own and fork handler children.
    let prestarted_broker = match PrestartedBroker::start(
        handler,
        max_exec_secs,
        handler_mode,
        handler_concurrency,
        max_handler_requests,
    ) {
        Ok(broker) => broker,
        Err(error) => {
            eprintln!("elephc-web: failed to start handler broker: {error}");
            std::process::exit(1);
        }
    };

    crate::worker::install_worker_shutdown();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");
    // A LocalSet lets each connection run as its own !Send task on this single
    // thread, while handler execution remains isolated behind async Unix streams.
    let local = tokio::task::LocalSet::new();
    local.block_on(&rt, async move {
        let broker = match prestarted_broker.into_async() {
            Ok(broker) => broker,
            Err(error) => {
                eprintln!("elephc-web: failed to register handler broker: {error}");
                std::process::exit(1);
            }
        };
        let mut listener = match Listener::bind(source) {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("elephc-web: failed to bind listener: {error}");
                std::process::exit(1);
            }
        };
        let (recycle, mut recycle_requested) = watch::channel(false);
        let mut shutdown_tick = tokio::time::interval(Duration::from_millis(50));
        let mut connections = Vec::new();
        loop {
            connections.retain(|connection: &tokio::task::JoinHandle<_>| {
                !connection.is_finished()
            });
            // --max-requests recycling: stop accepting once the cap is reached so
            // the master respawns a fresh worker (bounds memory growth over time).
            if *recycle_requested.borrow() {
                break;
            }
            let accepted = tokio::select! {
                changed = recycle_requested.changed() => {
                    if changed.is_err() || *recycle_requested.borrow() {
                        break;
                    }
                    continue;
                }
                _ = shutdown_tick.tick() => {
                    if crate::worker::worker_stop_requested() {
                        let _ = recycle.send(true);
                        break;
                    }
                    continue;
                }
                accepted = listener.accept() => accepted,
            };
            let stopping = *recycle_requested.borrow();
            let (stream, peer) = match accepted {
                Ok(Some(pair)) => pair,
                // The master owns the descriptor channel. EOF means it is gone,
                // so this worker has no listener and must not spin.
                Ok(None) => break,
                Err(_) => {
                    crate::worker::accept_backoff().await;
                    continue;
                }
            };
            // Past the connection cap: accept and close at once, like `php -S` (see worker.rs).
            connections.retain(|connection: &tokio::task::JoinHandle<_>| !connection.is_finished());
            if !crate::worker::accept_allowed(connections.len(), max_connections) {
                drop(stream);
                continue;
            }
            // Small response writes must leave immediately; see `worker::serve_inner`.
            let _ = stream.set_nodelay(true);
            let io = TokioIo::new(stream);
            let broker = broker.clone();
            let request_recycle = recycle.clone();
            let trusted = trusted_proxies.clone();
            let mut connection_recycle = recycle.subscribe();
            let served = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let served_request = served.clone();
            connections.push(tokio::task::spawn_local(async move {
                let connection = http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(Duration::from_secs(30))
                    .serve_connection(io, service_fn(move |req: Request<hyper::body::Incoming>| {
                        let broker = broker.clone();
                        let request_recycle = request_recycle.clone();
                        let served_request = served_request.clone();
                        let trusted = trusted.clone();
                        async move {
                    served_request.store(true, Ordering::Relaxed);
                    // Only the access log and `--apm` need the request clock,
                    // as in the prefork worker (review).
                    let started = (access_log || probe_route::apm_active()).then(Instant::now);
                    let method = req.method().as_str().to_string();
                    let uri = req.uri().to_string();
                    let path = req.uri().path().to_string();
                    let query = req.uri().query().unwrap_or("").to_string();
                    let protocol = format!("{:?}", req.version());
                    // Captured for the optional access log (method/path are moved into set_request).
                    let log_method_path = if access_log { Some((method.clone(), path.clone())) } else { None };
                    // PHP runs in a handler child that stamps its own copy of the
                    // route, so this process records the outcome by name.
                    let apm_route = probe_route::apm_active()
                        .then(|| probe_route::route_label(&method, &path));
                    // In flight until answered, so the master counts it should
                    // this web worker die first; given back however the future ends.
                    let in_flight = apm_route
                        .as_deref()
                        .map(|route| probe_route::InFlight::begin(route, started.unwrap_or_else(Instant::now)));
                    let record = |status: u16| {
                        if let Some(route) = &apm_route {
                            if let Some(mark) = &in_flight {
                                mark.answering();
                            }
                            probe_route::note_transaction(Some(route), status, started.unwrap_or_else(Instant::now));
                        }
                    };
                    // Answered by this server before any PHP ran: the path names
                    // no route, so it must not add one.
                    let reject = |status: u16| {
                        if let Some(route) = &apm_route {
                            if let Some(mark) = &in_flight {
                                mark.answering();
                            }
                            probe_route::note_rejected(route, status, started.unwrap_or_else(Instant::now));
                        }
                    };
                    let accepts_gzip = gzip
                        && req.headers().get(hyper::header::ACCEPT_ENCODING).is_some_and(|v| {
                            v.to_str().map(|s| s.to_ascii_lowercase().contains("gzip")).unwrap_or(false)
                        });
                    let headers: Vec<(String, String)> = req
                        .headers()
                        .iter()
                        .map(|(n, v)| (n.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
                        .collect();
                    // The body must be fully collected (async) BEFORE the blocking handler
                    // runs, since handler() cannot yield on the current-thread runtime.
                    // Collect with a size cap (0 = unlimited); an over-limit body
                    // short-circuits to 413 without ever running the PHP handler.
                    //
                    // For a tracked `session.upload_progress` multipart upload, the body
                    // is drained frame-by-frame so progress can be written to the session
                    // file as bytes arrive, while still buffering the complete body the
                    // handler sees. Non-tracked requests keep the simple fast path.
                    // `Set-Cookie` announcing a session id the upload-progress tracker minted
                    // under `session.use_strict_mode`, added to the handler's response.
                    let mut upload_cookie: Option<String> = None;
                    let body = if crate::worker::request_declares_body(req.headers()) {
                        let collect_body = async {
                            if let Some(mut tracker) = upload_progress::begin(
                                req.headers().get("content-type").and_then(|v| v.to_str().ok()),
                                req.headers().get("cookie").and_then(|v| v.to_str().ok()),
                                req.headers().get("content-length").and_then(|v| v.to_str().ok()),
                                &query,
                            ) {
                                drain_with_progress(req.into_body(), max_body, &mut tracker).await
                            } else if max_body == 0 {
                                req.into_body()
                                    .collect()
                                    .await
                                    .map(|c| (c.to_bytes().to_vec(), None))
                                    .map_err(|_| ())
                            } else {
                                Limited::new(req.into_body(), max_body)
                                    .collect()
                                    .await
                                    .map(|c| (c.to_bytes().to_vec(), None))
                                    .map_err(|_| ())
                            }
                        };
                        let collected = if body_read_secs == 0 {
                            Ok(collect_body.await)
                        } else {
                            tokio::time::timeout(Duration::from_secs(body_read_secs), collect_body)
                                .await
                                .map_err(|_| ())
                        };
                        match collected {
                            Err(()) => {
                                reject(408);
                                return Ok::<_, Infallible>(fixed_response(408, b"Request Timeout"));
                            }
                            Ok(Ok((body, cookie))) => {
                                upload_cookie = cookie;
                                body
                            }
                            Ok(Err(_)) => {
                                reject(413);
                                return Ok::<_, Infallible>(fixed_response(413, b"Payload Too Large"));
                            }
                        }
                    } else {
                        Vec::new()
                    };
                    if body.len() > MAX_REQUEST_BODY_BYTES {
                        reject(413);
                        return Ok::<_, Infallible>(fixed_response(413, b"Payload Too Large"));
                    }
                    let facts = forwarded::apply(&peer, &headers, &trusted);
                    let request = HandlerRequest {
                        method,
                        uri,
                        path,
                        query,
                        headers,
                        body,
                        remote_addr: facts.remote_addr,
                        remote_port: facts.remote_port,
                        server_addr: peer.server_addr(),
                        server_port: facts.server_port,
                        request_scheme: facts.request_scheme,
                        https: facts.https,
                        protocol,
                    };
                    let handler_result =
                        run_handler_isolated(
                            &broker,
                            request,
                            accepts_gzip,
                            response_write_secs,
                            max_requests,
                            &request_recycle,
                        )
                        .await;
                    let status = handler_result.status;
                    record(status);
                    let mut result_headers = handler_result.headers;
                    if let Some(cookie) = upload_cookie {
                        result_headers.insert(0, ("Set-Cookie".to_string(), cookie));
                    }
                    let builder = crate::request_state::apply_response_headers(
                        Response::builder().status(status),
                        result_headers,
                    );
                    let mut response = builder
                        .body(handler_result.body)
                        .unwrap_or_else(|_| fixed_response(500, b"Internal Server Error"));
                    if *request_recycle.borrow() {
                        response.headers_mut().insert(
                            hyper::header::CONNECTION,
                            hyper::header::HeaderValue::from_static("close"),
                        );
                    }
                    served_request.store(true, Ordering::Relaxed);
                    if let Some((m, p)) = log_method_path {
                        eprintln!(
                            "{} \"{} {}\" {} {}ms",
                            peer.log_peer(),
                            m,
                            p,
                            status,
                            started.map_or(0, |started| started.elapsed().as_millis())
                        );
                    }
                    Ok::<_, Infallible>(response)
                }}));
                tokio::pin!(connection);
                tokio::select! {
                    _ = &mut connection => {}
                    changed = connection_recycle.changed() => {
                        if changed.is_ok() && *connection_recycle.borrow() {
                            if served.load(Ordering::Relaxed) {
                                connection.as_mut().graceful_shutdown();
                            }
                            let _ = connection.await;
                        }
                    }
                }
            }));
            if stopping {
                break;
            }
        }
        drop(listener);
        for connection in connections {
            let _ = connection.await;
        }
    });
    crate::handler_broker::finish_worker_recycle();
}

/// Drains the request body frame-by-frame while feeding an upload-progress
/// `Tracker`, returning the fully buffered body (byte-identical to what the
/// simple `collect()` path would produce). Each received data frame is appended
/// to the buffer and passed to `tracker.update`, which writes throttled progress
/// snapshots into the session file. The existing `max_body` cap is preserved:
/// an over-limit body returns `Err(())` so the caller short-circuits to 413
/// without running the handler. Once the body is fully drained, `tracker.complete`
/// performs the final progress write (or cleanup removal).
async fn drain_with_progress(
    mut body: hyper::body::Incoming,
    max_body: usize,
    tracker: &mut upload_progress::Tracker,
) -> Result<(Vec<u8>, Option<String>), ()> {
    let mut buf: Vec<u8> = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| ())?;
        if let Ok(data) = frame.into_data() {
            buf.extend_from_slice(&data);
            if max_body > 0 && buf.len() > max_body {
                return Err(());
            }
            tracker.update(&buf);
        }
    }
    tracker.complete(&buf);
    Ok((buf, tracker.minted_cookie()))
}

/// Dispatches a request to the prestarted broker and prepares its streaming body.
async fn run_handler_isolated(
    broker: &HandlerBroker,
    request: HandlerRequest,
    accepts_gzip: bool,
    response_write_secs: u64,
    max_requests: usize,
    recycle: &watch::Sender<bool>,
) -> HandlerResult {
    let mut response = match broker.dispatch(request).await {
        Ok(response) => response,
        Err(error) => {
            eprintln!("elephc-web: handler dispatch failed: {error}");
            record_completed_request(max_requests, recycle);
            return handler_failure_response();
        }
    };
    let mut headers = std::mem::take(&mut response.start.headers);
    let status = response.start.status;
    let gzip_candidate = accepts_gzip
        && !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-encoding"));
    if gzip_candidate {
        let mut prefix = Vec::new();
        loop {
            match response.next_frame().await {
                Ok(ResponseFrame::Chunk(chunk)) => {
                    prefix.extend_from_slice(&chunk);
                    if prefix.len() >= GZIP_MIN_LEN {
                        headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-length"));
                        headers.push(("content-encoding".to_string(), "gzip".to_string()));
                        return HandlerResult {
                            status,
                            headers,
                            body: stream_body(
                                response,
                                prefix,
                                true,
                                response_write_secs,
                                max_requests,
                                recycle.clone(),
                            ),
                        };
                    }
                }
                // `flush()` wants the head out now: stop waiting for a full gzip prefix.
                Ok(ResponseFrame::Flush) => {
                    headers.retain(|(name, _)| !name.eq_ignore_ascii_case("content-length"));
                    headers.push(("content-encoding".to_string(), "gzip".to_string()));
                    return HandlerResult {
                        status,
                        headers,
                        body: stream_body(
                            response,
                            prefix,
                            true,
                            response_write_secs,
                            max_requests,
                            recycle.clone(),
                        ),
                    };
                }
                Ok(ResponseFrame::End) => {
                    record_completed_request(max_requests, recycle);
                    return HandlerResult {
                        status,
                        headers,
                        body: body_from_bytes(prefix),
                    };
                }
                Ok(ResponseFrame::Start(_)) | Err(_) => {
                    record_completed_request(max_requests, recycle);
                    return HandlerResult {
                        status,
                        headers,
                        body: aborted_body(prefix),
                    };
                }
            }
        }
    }
    match response.next_frame().await {
        Ok(ResponseFrame::Chunk(chunk)) => HandlerResult {
            status,
            headers,
            body: stream_body(
                response,
                chunk,
                false,
                response_write_secs,
                max_requests,
                recycle.clone(),
            ),
        },
        // `flush()` before any body: send the head now and stream whatever follows.
        Ok(ResponseFrame::Flush) => HandlerResult {
            status,
            headers,
            body: stream_body(
                response,
                Vec::new(),
                false,
                response_write_secs,
                max_requests,
                recycle.clone(),
            ),
        },
        Ok(ResponseFrame::End) => {
            record_completed_request(max_requests, recycle);
            HandlerResult {
                status,
                headers,
                body: body_from_bytes(Vec::new()),
            }
        }
        Ok(ResponseFrame::Start(_)) | Err(_) => {
            record_completed_request(max_requests, recycle);
            HandlerResult {
                status,
                headers,
                body: aborted_body(Vec::new()),
            }
        }
    }
}

/// Produces the bounded 500 response used when a handler dies before output.
fn handler_failure_response() -> HandlerResult {
    HandlerResult {
        status: 500,
        headers: Vec::new(),
        body: body_from_bytes(b"Internal Server Error".to_vec()),
    }
}

/// Builds a fixed error response using the same body type as streamed handlers.
fn fixed_response(status: u16, body: &'static [u8]) -> Response<WebBody> {
    Response::builder()
        .status(status)
        .body(body_from_bytes(body.to_vec()))
        .unwrap_or_else(|_| Response::new(body_from_bytes(Vec::new())))
}

/// Creates a completed bounded body containing at most one in-memory byte vector.
fn body_from_bytes(bytes: Vec<u8>) -> WebBody {
    let (sender, receiver) = mpsc::channel(1);
    let exact_len = bytes.len() as u64;
    if !bytes.is_empty() {
        let _ = sender.try_send(Frame::data(Bytes::from(bytes)));
    }
    drop(sender);
    WebBody {
        receiver,
        exact_len: Some(exact_len),
        aborted: Arc::new(AtomicBool::new(false)),
        abort_reported: false,
    }
}

/// Creates an incomplete streaming body that ends with an explicit Hyper error.
fn aborted_body(prefix: Vec<u8>) -> WebBody {
    let (sender, receiver) = mpsc::channel(1);
    if !prefix.is_empty() {
        let _ = sender.try_send(Frame::data(Bytes::from(prefix)));
    }
    drop(sender);
    WebBody {
        receiver,
        exact_len: None,
        aborted: Arc::new(AtomicBool::new(true)),
        abort_reported: false,
    }
}

/// Starts a bounded pump from one handler channel into Hyper's response body.
fn stream_body(
    response: HandlerResponse,
    prefix: Vec<u8>,
    gzip: bool,
    response_write_secs: u64,
    max_requests: usize,
    recycle: watch::Sender<bool>,
) -> WebBody {
    let (sender, receiver) = mpsc::channel(RESPONSE_CHANNEL_CAPACITY);
    let aborted = Arc::new(AtomicBool::new(false));
    if gzip || prefix.is_empty() {
        tokio::task::spawn_local(pump_response(
            response,
            prefix,
            gzip,
            response_write_secs,
            sender,
            Arc::clone(&aborted),
            max_requests,
            recycle.clone(),
        ));
    } else {
        let _ = sender.try_send(Frame::data(Bytes::from(prefix)));
        tokio::task::spawn_local(pump_response(
            response,
            Vec::new(),
            false,
            response_write_secs,
            sender,
            Arc::clone(&aborted),
            max_requests,
            recycle,
        ));
    }
    WebBody {
        receiver,
        exact_len: None,
        aborted,
        abort_reported: false,
    }
}

/// Pumps response chunks with backpressure, optionally through streaming gzip.
async fn pump_response(
    mut response: HandlerResponse,
    prefix: Vec<u8>,
    gzip: bool,
    response_write_secs: u64,
    sender: mpsc::Sender<Frame<Bytes>>,
    aborted: Arc<AtomicBool>,
    max_requests: usize,
    recycle: watch::Sender<bool>,
) {
    let mut encoder = gzip.then(|| {
        flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default())
    });
    if !prefix.is_empty()
        && !matches!(
            send_output(&sender, &mut encoder, &prefix, response_write_secs).await,
            SendFrameResult::Sent
        )
    {
        aborted.store(true, Ordering::Release);
        record_completed_request(max_requests, &recycle);
        return;
    }
    loop {
        match response.next_frame().await {
            Ok(ResponseFrame::Chunk(chunk)) => {
                if !matches!(
                    send_output(&sender, &mut encoder, &chunk, response_write_secs).await,
                    SendFrameResult::Sent
                ) {
                    aborted.store(true, Ordering::Release);
                    break;
                }
            }
            // Chunks are already sent (and gzip flushed) as they arrive.
            Ok(ResponseFrame::Flush) => {}
            Ok(ResponseFrame::End) => {
                if let Some(encoder) = encoder.take() {
                    if let Ok(final_bytes) = encoder.finish() {
                        if !matches!(
                            send_frame(&sender, final_bytes, response_write_secs).await,
                            SendFrameResult::Sent
                        ) {
                            aborted.store(true, Ordering::Release);
                        }
                    } else {
                        aborted.store(true, Ordering::Release);
                    }
                }
                break;
            }
            Ok(ResponseFrame::Start(_)) | Err(_) => {
                aborted.store(true, Ordering::Release);
                break;
            }
        }
    }
    record_completed_request(max_requests, &recycle);
}

/// Sends plaintext or newly-produced gzip bytes for one handler chunk.
async fn send_output(
    sender: &mpsc::Sender<Frame<Bytes>>,
    encoder: &mut Option<flate2::write::GzEncoder<Vec<u8>>>,
    bytes: &[u8],
    response_write_secs: u64,
) -> SendFrameResult {
    if let Some(encoder) = encoder {
        if encoder.write_all(bytes).is_err() || encoder.flush().is_err() {
            return SendFrameResult::Closed;
        }
        let compressed = std::mem::take(encoder.get_mut());
        send_frame(sender, compressed, response_write_secs).await
    } else {
        send_frame(sender, bytes.to_vec(), response_write_secs).await
    }
}

/// Enqueues one non-empty Hyper data frame, respecting client backpressure.
async fn send_frame(
    sender: &mpsc::Sender<Frame<Bytes>>,
    bytes: Vec<u8>,
    response_write_secs: u64,
) -> SendFrameResult {
    if bytes.is_empty() {
        return SendFrameResult::Sent;
    }
    let send = sender.send(Frame::data(Bytes::from(bytes)));
    if response_write_secs == 0 {
        return if send.await.is_ok() {
            SendFrameResult::Sent
        } else {
            SendFrameResult::Closed
        };
    }
    match tokio::time::timeout(Duration::from_secs(response_write_secs), send).await {
        Ok(Ok(())) => SendFrameResult::Sent,
        Ok(Err(_)) => SendFrameResult::Closed,
        Err(_) => SendFrameResult::TimedOut,
    }
}
