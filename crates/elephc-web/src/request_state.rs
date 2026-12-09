//! Purpose:
//! Owns the per-worker request/response state the `--web` bridge shares with the
//! compiled PHP runtime: the output-capture flag the runtime reads, the
//! response-body buffer the runtime appends to, and the parsed incoming request
//! statics (method, URI, path, query string, headers, body) the web prelude
//! reads via C-ABI getters. Provides `elephc_web_write`, `set_request`, all
//! request getters, and buffer lifecycle helpers.
//!
//! Called from:
//! - The compiled `--web` runtime's `__rt_stdout_write` capture branch, which
//!   calls `elephc_web_write(ptr, len)` when `elephc_web_capture` is non-zero.
//! - `crate::worker` for in-process requests and `crate::handler_broker` for
//!   pool/request snapshots and response streams.
//!
//! Key details:
//! - Request/response statics are accessed by one handler at a time in every
//!   owning process, so they remain race-free in all isolation models.
//! - All access to `static mut` items goes through raw pointers
//!   (`core::ptr::addr_of_mut!` / `core::ptr::addr_of!`), never `&mut`/`&`
//!   references, to stay clear of the `static_mut_refs` lint (a hard error under
//!   the workspace's zero-warnings gate).

use std::ffi::{c_char, CString};
use std::os::fd::RawFd;

extern "C" {
    /// Per-request output-capture flag defined in the compiled program's runtime
    /// `.comm` storage (`elephc_web_capture`). Non-zero routes the runtime's
    /// `__rt_stdout_write` through `elephc_web_write` instead of the plain
    /// `write(1, …)` syscall. The compiler mangles this name per target, so the
    /// clean C name here resolves to `_elephc_web_capture` on macOS and
    /// `elephc_web_capture` on Linux — matching the runtime's `.comm` and load.
    static mut elephc_web_capture: u8;
    /// `PHP_VERSION` of the compile profile, as a C string in the runtime's data.
    #[cfg(not(test))]
    static mut elephc_web_php_version: u8;
}

/// Process-static fallback body. Normal responses stream directly; trans-SID
/// responses use this buffer because rewriting requires the complete plaintext.
static mut RESPONSE_BODY: Vec<u8> = Vec::new();
/// Dedicated handler-channel descriptor, or `-1` outside an isolated handler child.
static mut RESPONSE_STREAM_FD: RawFd = -1;
/// Whether status and headers were frozen by the first output operation.
static mut RESPONSE_COMMITTED: bool = false;
/// Whether trans-SID requires the plaintext body to remain buffered until exit.
static mut RESPONSE_TRANS_SID_BUFFERED: bool = false;
/// Records a response-channel write failure so the child exits unsuccessfully.
static mut RESPONSE_STREAM_FAILED: bool = false;
/// Whether the web wrapper caught an exception after response output committed.
static mut RESPONSE_HANDLER_FAILED: bool = false;
/// Whether the request's first real output byte was produced. php sends the response head with
/// that byte (`output_buffering` off), so from then on the head is frozen even while this worker
/// still holds the response in its buffer (`RESPONSE_COMMITTED` only tracks the streamed case).
static mut HEAD_LOCKED: bool = false;

/// `FILE:LINE` where the request's first output byte was produced, recorded by the runtime's
/// `__rt_note_output_start` (empty when unknown).
static mut OUTPUT_ORIGIN: String = String::new();

/// Records where the first real output byte came from (php's "output started at FILE:LINE").
///
/// # Safety
/// `file` is readable for `len` bytes. Single-threaded per worker.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_note_output_start(file: *const u8, len: usize, line: u64) {
    let origin = &mut *core::ptr::addr_of_mut!(OUTPUT_ORIGIN);
    origin.clear();
    if line == 0 || (len != 0 && file.is_null()) {
        return;
    }
    let name = if len == 0 { &[][..] } else { core::slice::from_raw_parts(file, len) };
    origin.push_str(&String::from_utf8_lossy(name));
    origin.push(':');
    origin.push_str(&line.to_string());
}

/// Whether the response head can no longer change: output started, or the response streamed.
unsafe fn head_locked() -> bool {
    *core::ptr::addr_of!(HEAD_LOCKED) || *core::ptr::addr_of!(RESPONSE_COMMITTED)
}

thread_local! {
    /// The diagnostic `elephc_web_late_message` formatted last on this thread.
    static LATE_MESSAGE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Formats the php diagnostic for a response-head change refused after output, complete with its
/// `Warning: ` prefix and trailing newline, ready for the runtime's warning dispatcher.
///
/// `kind` 0 is `header()` and `header_remove()`, 1 is `http_response_code()`. The text names the
/// output's origin (`FILE:LINE`) when the runtime recorded it, as php does.
///
/// # Safety
/// `out_len` must be writable; the returned bytes stay valid until the next call on this thread.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_late_message(kind: i64, out_len: *mut i64) -> *const u8 {
    let origin = &*core::ptr::addr_of!(OUTPUT_ORIGIN);
    LATE_MESSAGE.with(|message| {
        let mut message = message.borrow_mut();
        message.clear();
        message.push_str("Warning: ");
        let (lead, tail) = if kind == 1 {
            ("http_response_code(): Cannot set response code - headers already sent", " (output started at ")
        } else {
            ("Cannot modify header information - headers already sent", " by (output started at ")
        };
        message.push_str(lead);
        if !origin.is_empty() {
            message.push_str(tail);
            message.push_str(origin);
            message.push(')');
        }
        message.push('\n');
        *out_len = message.len() as i64;
        message.as_ptr()
    })
}

/// Terminates an isolated handler child whose worker-side response channel closed.
unsafe fn abort_failed_response_stream() -> ! {
    core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STREAM_FAILED), true);
    libc::_exit(1);
}

/// Enables or disables per-request output capture by writing the runtime's
/// extern capture flag. When `on` is true, `__rt_stdout_write` routes echo
/// output to `elephc_web_write` (the buffer below) instead of stdout.
///
/// # Safety
/// Single-threaded per worker (see module docs): the extern flag is reached only
/// through a raw pointer, never a reference to the `static mut`.
pub fn set_capture(on: bool) {
    unsafe {
        core::ptr::write(core::ptr::addr_of_mut!(elephc_web_capture), u8::from(on));
    }
}

/// Clears the fallback response buffer before a handler begins.
pub fn clear_body() {
    // SAFETY: single-threaded per worker; the buffer is mutated through a raw
    // pointer to avoid forming a reference to the `static mut`.
    unsafe {
        (*core::ptr::addr_of_mut!(RESPONSE_BODY)).clear();
    }
}

/// Sends `len` captured PHP output bytes to the response channel, committing
/// status and headers on first output. Only active trans-SID rewriting retains
/// the bytes in the fallback whole-body buffer.
///
/// # Safety
/// `ptr` must point to `len` valid bytes for the duration of the call. Single-
/// threaded per worker (see module docs), so the buffer append cannot race.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_write(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let bytes = core::slice::from_raw_parts(ptr, len);
    core::ptr::write(core::ptr::addr_of_mut!(HEAD_LOCKED), true);
    let fd = *core::ptr::addr_of!(RESPONSE_STREAM_FD);
    if fd < 0 {
        (*core::ptr::addr_of_mut!(RESPONSE_BODY)).extend_from_slice(bytes);
        return;
    }
    if !*core::ptr::addr_of!(RESPONSE_COMMITTED) {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_COMMITTED), true);
        apply_default_content_type(&mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS));
        if crate::trans_sid::prepare_streaming_response(
            &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS),
        ) {
            core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_TRANS_SID_BUFFERED), true);
        } else if !crate::handler_ipc::write_response_start(
            fd,
            *core::ptr::addr_of!(RESPONSE_STATUS),
            &*core::ptr::addr_of!(RESPONSE_HEADERS),
        ) {
            abort_failed_response_stream();
        }
    }
    if *core::ptr::addr_of!(RESPONSE_TRANS_SID_BUFFERED) {
        (*core::ptr::addr_of_mut!(RESPONSE_BODY)).extend_from_slice(bytes);
    } else if !crate::handler_ipc::write_response_chunks(fd, bytes) {
        abort_failed_response_stream();
    }
}

/// Initializes response streaming for one pool or request handler child.
pub(crate) fn begin_response_stream(fd: RawFd) {
    clear_body();
    reset_response();
    unsafe {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STREAM_FD), fd);
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_COMMITTED), false);
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_TRANS_SID_BUFFERED), false);
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STREAM_FAILED), false);
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_HANDLER_FAILED), false);
    }
}

/// Commits any delayed response, emits its final frame, and reports IPC success.
pub(crate) fn finish_response_stream() -> bool {
    unsafe {
        let fd = *core::ptr::addr_of!(RESPONSE_STREAM_FD);
        if fd < 0 {
            return false;
        }
        if *core::ptr::addr_of!(RESPONSE_HANDLER_FAILED) {
            core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STREAM_FD), -1);
            return false;
        }
        let failed = *core::ptr::addr_of!(RESPONSE_STREAM_FAILED);
        let buffered = *core::ptr::addr_of!(RESPONSE_TRANS_SID_BUFFERED);
        let committed = *core::ptr::addr_of!(RESPONSE_COMMITTED);
        let mut complete = !failed;
        if complete && (buffered || !committed) {
            let mut headers = take_headers();
            apply_default_content_type(&mut headers);
            let body = crate::trans_sid::maybe_rewrite_response(&mut headers, take_body());
            complete = crate::handler_ipc::write_response_start(
                fd,
                *core::ptr::addr_of!(RESPONSE_STATUS),
                &headers,
            ) && crate::handler_ipc::write_response_chunks(fd, &body);
        }
        if complete {
            complete = crate::handler_ipc::write_response_end(fd);
        }
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STREAM_FD), -1);
        complete
    }
}

/// Takes the fallback response body, leaving it empty for the next handler.
pub fn take_body() -> Vec<u8> {
    // SAFETY: single-threaded per worker; the buffer is replaced through a raw
    // pointer to avoid forming a reference to the `static mut`.
    unsafe { core::mem::take(&mut *core::ptr::addr_of_mut!(RESPONSE_BODY)) }
}

/// Whether the response still gets PHP's default `Content-Type` when it is sent.
///
/// PHP's SAPI layer sends `Content-type: text/html; charset=UTF-8` (`default_mimetype` plus
/// `default_charset`) for every response whose script set no Content-Type. Symfony leaves it to
/// that default whenever a response is rendered outside `Response::prepare()` -- its error pages
/// among them -- so a 404 went out with no Content-Type here. Measured against `php -S` 8.5.10:
/// ANY `header('Content-Type: ...')` retires the default for the rest of the request (an empty
/// value is sent as an empty header, and removing the header afterwards sends none at all), while
/// `header_remove()` of a Content-Type nobody set leaves the default in place.
static mut SEND_DEFAULT_CONTENT_TYPE: bool = true;

/// PHP's default `Content-Type` header value (`default_mimetype` + `default_charset`).
const PHP_DEFAULT_CONTENT_TYPE: &str = "text/html; charset=UTF-8";

/// Adds PHP's default Content-Type to headers that are about to be sent, when it still applies.
fn apply_default_content_type(headers: &mut Vec<(String, String)>) {
    // SAFETY: single-threaded per worker; read through a raw pointer.
    let send_default = unsafe { *core::ptr::addr_of!(SEND_DEFAULT_CONTENT_TYPE) };
    if send_default
        && !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
    {
        headers.push(("Content-Type".to_string(), PHP_DEFAULT_CONTENT_TYPE.to_string()));
    }
}

/// HTTP response status for the current request. Reset to 200 each request.
static mut RESPONSE_STATUS: u16 = 200;
/// Response headers for the current request, as (name, value) pairs in send order.
static mut RESPONSE_HEADERS: Vec<(String, String)> = Vec::new();

/// Set from the moment a handler calls `exit()`/`die()` until the request's catch-all lands:
/// the runtime's throw helper reads it to send the unwind past every user `catch` and
/// `finally` (php does not run them on exit), and the catch-all reads it to tell the end of
/// the request from an uncaught exception.
static mut REQUEST_EXITING: bool = false;

/// Marks the current request as exiting. Called by the compiled `exit()`/`die()` sequence just
/// before it raises the unwind; the status is php's process status, which a web response does
/// not carry, so it is ignored.
///
/// Returns 1 when the request unwinds, 0 when the caller must end the process instead: a
/// process the handler forked (`pcntl_fork()`) is not the one serving the request, and its
/// `exit()` ends that child exactly as in php, rather than returning it into the serve loop.
#[no_mangle]
pub extern "C" fn elephc_web_exit_begin(_status: i64) -> i64 {
    // SAFETY: single-threaded per worker; reached only through raw pointers.
    unsafe {
        let owner = *core::ptr::addr_of!(REQUEST_PID);
        if owner != 0 && owner != libc::getpid() {
            return 0;
        }
        core::ptr::write(core::ptr::addr_of_mut!(REQUEST_EXITING), true);
    }
    1
}

/// The process serving the current request, recorded when the request starts; 0 before any.
static mut REQUEST_PID: libc::pid_t = 0;

/// Returns 1 while an `exit()` is unwinding the request, 0 otherwise; the throw helper's
/// target selection reads it on every throw of a `--web` binary.
#[no_mangle]
pub extern "C" fn elephc_web_exit_pending() -> i64 {
    // SAFETY: single-threaded per worker; read through a raw pointer.
    unsafe { i64::from(*core::ptr::addr_of!(REQUEST_EXITING)) }
}

/// Converts an uncaught web-handler exception into a pre-commit 500 or marks a
/// committed response incomplete so the worker closes it without an end frame.
///
/// # Safety
/// Called only by a process executing one web handler at a time.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_handle_uncaught_exception() {
    // An `exit()` unwinds through the same catch-all: it is the request ending, not a
    // failure, so the status and headers the script set stand and the response is sent as is.
    if *core::ptr::addr_of!(REQUEST_EXITING) {
        core::ptr::write(core::ptr::addr_of_mut!(REQUEST_EXITING), false);
        return;
    }
    if *core::ptr::addr_of!(RESPONSE_COMMITTED) {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_HANDLER_FAILED), true);
    } else {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STATUS), 500);
    }
}

/// Sets the response status. `code <= 0` reads the current status without
/// changing it (backs `http_response_code()` with no argument); a positive code
/// sets the status and returns the PREVIOUS one.
///
/// # Safety
/// Single-threaded per worker; the status is reached only through raw pointers.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_set_status(code: i64) -> i64 {
    let prev = *core::ptr::addr_of!(RESPONSE_STATUS) as i64;
    if code > 0 {
        if head_locked() {
            // The runtime raises php's warning; a negative answer tells it the set was refused.
            return -1;
        }
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STATUS), code as u16);
    }
    prev
}

/// Parses the status code from an `"HTTP/x.y NNN reason"` line (the 2nd token).
fn status_from_http_line(line: &str) -> Option<i64> {
    line.split_whitespace().nth(1).and_then(|t| t.parse::<i64>().ok())
}

/// Implements PHP `header($line, $replace, $response_code)` entirely in Rust:
/// `HTTP/` and `Status:` status lines, `Location:`→302, replace-vs-append, and
/// the 3rd-argument status override. All PHP `header()` semantics live here.
///
/// # Safety
/// `ptr` must point to `len` valid bytes for the call. Single-threaded per worker.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_header(
    ptr: *const u8,
    len: usize,
    replace: i64,
    response_code: i64,
) -> i64 {
    if ptr.is_null() {
        return 0;
    }
    if head_locked() {
        // php refuses every head change after output; the runtime raises the warning.
        return 1;
    }
    let line = String::from_utf8_lossy(core::slice::from_raw_parts(ptr, len)).into_owned();

    // 3rd arg: an explicit positive code forces the status.
    if response_code > 0 {
        elephc_web_set_status(response_code);
    }

    // "HTTP/x.y NNN ..." sets the status and adds no header.
    if line.trim_start().starts_with("HTTP/") {
        if let Some(code) = status_from_http_line(line.trim_start()) {
            elephc_web_set_status(code);
        }
        return 0;
    }

    // Split "Name: Value" on the first ':'. A line without ':' is ignored.
    let Some(idx) = line.find(':') else {
        return 0;
    };
    let name = line[..idx].trim().to_string();
    let value = line[idx + 1..].trim().to_string();
    if name.is_empty() {
        return 0;
    }

    // "Status: NNN ..." sets the status and adds no header.
    if name.eq_ignore_ascii_case("Status") {
        if let Some(code) = value
            .split_whitespace()
            .next()
            .and_then(|t| t.parse::<i64>().ok())
        {
            elephc_web_set_status(code);
        }
        return 0;
    }

    // "Location: ..." implies 302 unless an explicit code was given or the
    // current status is already 201 or a 3xx.
    if name.eq_ignore_ascii_case("Location") && response_code == 0 {
        let cur = *core::ptr::addr_of!(RESPONSE_STATUS);
        if !(cur == 201 || (300..=399).contains(&cur)) {
            elephc_web_set_status(302);
        }
    }

    let headers = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS);
    if name.eq_ignore_ascii_case("Content-Type") {
        // Any explicit Content-Type -- an empty one included, which php sends as it is --
        // retires the default for the rest of the request, even if it is removed again.
        core::ptr::write(core::ptr::addr_of_mut!(SEND_DEFAULT_CONTENT_TYPE), false);
    }
    if replace != 0 {
        headers.retain(|(n, _)| !n.eq_ignore_ascii_case(&name));
    }
    headers.push((name, value));
    0
}

/// Removes response headers by case-insensitive name, or clears all headers for a negative length.
/// Answers 1 when output already froze the head (the runtime raises php's warning), else 0.
///
/// # Safety
/// `ptr` must point to `len` valid bytes when `len >= 0`; each worker is single-threaded.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_header_remove(ptr: *const u8, len: i64) -> i64 {
    if head_locked() {
        return 1;
    }
    let headers = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS);
    if len < 0 {
        headers.clear();
        return 0;
    }
    if ptr.is_null() {
        return 0;
    }
    let name = String::from_utf8_lossy(core::slice::from_raw_parts(ptr, len as usize)).into_owned();
    headers.retain(|(candidate, _)| !candidate.eq_ignore_ascii_case(&name));
    0
}

thread_local! {
    /// The header line `elephc_web_response_header_line` formatted last on this thread; the
    /// pointer it returns borrows this buffer until the thread's next call. Thread-local, as the
    /// bridge rule requires of every C-ABI return buffer: a process-global one is refilled by
    /// another thread while a caller is still copying from it.
    static RESPONSE_HEADER_LINE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Drops the pending `Set-Cookie` headers of cookie `name`, as php's session module does before
/// it sends its own: a response carries one session cookie.
///
/// # Safety
/// `name` must be a valid NUL-terminated C string; each worker is single-threaded.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_remove_cookie(name: *const c_char) {
    let headers = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS);
    let prefix = format!("{}=", std::ffi::CStr::from_ptr(name).to_string_lossy());
    headers.retain(|(header, value)| {
        !(header.eq_ignore_ascii_case("set-cookie") && value.starts_with(&prefix))
    });
}

/// Formats pending response header `index` as the `"Name: value"` line `headers_list()` reports,
/// or returns null past the last header.
///
/// The list is the one `header()` and `header_remove()` edit, in send order. PHP's default
/// Content-Type is not in it while the head is still pending -- php adds it when the headers go
/// out, so `headers_list()` under `php -S` 8.5.10 shows it only once output has started.
///
/// # Safety
/// `out_len` must be null or writable; each worker is single-threaded. The returned bytes stay
/// valid until the next call.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_response_header_line(index: i64, out_len: *mut i64) -> *const u8 {
    let headers = &*core::ptr::addr_of!(RESPONSE_HEADERS);
    let Some(index) = usize::try_from(index).ok() else {
        return core::ptr::null();
    };
    // Once the head went out php has added its default Content-type, and `headers_list()` shows
    // it after the headers the script set (php 8.5.10, `php -n -S`).
    let mut sent_view = Vec::new();
    if head_locked() {
        sent_view = headers.clone();
        let before = sent_view.len();
        apply_default_content_type(&mut sent_view);
        if sent_view.len() > before {
            // php spells the default it adds itself `Content-type`, unlike a script's own header.
            sent_view[before].0 = "Content-type".to_string();
        }
    }
    let visible: &Vec<(String, String)> = if head_locked() { &sent_view } else { headers };
    let Some((name, value)) = visible.get(index) else {
        return core::ptr::null();
    };
    RESPONSE_HEADER_LINE.with(|line| {
        let mut line = line.borrow_mut();
        line.clear();
        line.push_str(name);
        line.push_str(": ");
        line.push_str(value);
        if !out_len.is_null() {
            *out_len = line.len() as i64;
        }
        line.as_ptr()
    })
}

/// The unit tests link no compiled program, so no runtime data defines the version.
#[cfg(test)]
fn powered_by() -> String {
    "PHP/8.5.10".to_string()
}

/// The `X-Powered-By` value of the php version this program was compiled for.
#[cfg(not(test))]
fn powered_by() -> String {
    // SAFETY: the runtime data defines this symbol as a NUL-terminated string.
    let version = unsafe {
        core::ffi::CStr::from_ptr(core::ptr::addr_of!(elephc_web_php_version).cast())
    };
    format!("PHP/{}", version.to_string_lossy())
}

/// How many times the process environment was read for `ELEPHC_INI_output_buffering`
/// (the unit test pins it at one).
static OUTPUT_BUFFERING_ENV_READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The `ELEPHC_INI_output_buffering` level, resolved once for the life of the process: the
/// environment cannot change under a running worker, so no request re-reads it.
static OUTPUT_BUFFERING_ENV: std::sync::OnceLock<Option<i64>> = std::sync::OnceLock::new();

/// php's `output_buffering` level of a directive value: `On`/`1` is 1 (an unlimited buffer), `N`
/// is the chunk size with `K`/`M` suffixes, `Off`/`0`/garbage is 0.
fn parse_output_buffering(value: &str) -> i64 {
    let lowered = value.trim().to_ascii_lowercase();
    match lowered.as_str() {
        "on" | "true" | "yes" => 1,
        "off" | "false" | "no" | "none" | "" => 0,
        other => {
            let digits: String = other.chars().take_while(|c| c.is_ascii_digit()).collect();
            let number: i64 = digits.parse().unwrap_or(0);
            match other.chars().nth(digits.len()) {
                Some('k') => number.saturating_mul(1024),
                Some('m') => number.saturating_mul(1024 * 1024),
                _ => number,
            }
        }
    }
}

/// Returns the `output_buffering` level of this process: the runtime
/// `ELEPHC_INI_output_buffering` value when it is set and non-empty, else `compiled` (the
/// `--ini` level baked at compile time, 0 when none). 0 means no buffer; 1 an unlimited one; N a
/// buffer flushed at N bytes. The environment is read once per process.
///
/// # Safety
/// Plain value in, plain value out; callable from any thread.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_output_buffering(compiled: i64) -> i64 {
    let env = OUTPUT_BUFFERING_ENV.get_or_init(|| {
        OUTPUT_BUFFERING_ENV_READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::var("ELEPHC_INI_output_buffering")
            .ok()
            .filter(|value| !value.is_empty())
            .map(|value| parse_output_buffering(&value))
    });
    env.unwrap_or(compiled)
}

/// Resets the response status (200) and clears the response headers. Called by
/// the worker before each request's handler runs.
pub fn reset_response() {
    // SAFETY: single-threaded per worker; reached only through raw pointers.
    unsafe {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STATUS), 200);
        let headers = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS);
        headers.clear();
        // php's SAPI layer opens every response with this header (`expose_php` is On unless an
        // ini file says otherwise), so `headers_list()` shows it and `header_remove()` drops it.
        headers.push(("X-Powered-By".to_string(), powered_by()));
        core::ptr::write(core::ptr::addr_of_mut!(SEND_DEFAULT_CONTENT_TYPE), true);
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_COMMITTED), false);
        core::ptr::write(core::ptr::addr_of_mut!(HEAD_LOCKED), false);
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_HANDLER_FAILED), false);
        core::ptr::write(core::ptr::addr_of_mut!(REQUEST_EXITING), false);
        core::ptr::write(core::ptr::addr_of_mut!(REQUEST_PID), libc::getpid());
        (*core::ptr::addr_of_mut!(OUTPUT_ORIGIN)).clear();
    }
}

/// Returns the current response status code.
pub fn take_status() -> u16 {
    // SAFETY: single-threaded per worker; read through a raw pointer.
    unsafe { *core::ptr::addr_of!(RESPONSE_STATUS) }
}

/// Takes the response headers as they are SENT: with PHP's default Content-Type when it applies.
pub fn take_headers_for_send() -> Vec<(String, String)> {
    let mut headers = take_headers();
    apply_default_content_type(&mut headers);
    headers
}

/// Drains and returns the response headers for the current request.
pub fn take_headers() -> Vec<(String, String)> {
    // SAFETY: single-threaded per worker; replaced through a raw pointer.
    unsafe { core::mem::take(&mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS)) }
}

/// Returns an owned request-header value using an ASCII-insensitive name match.
pub(crate) fn request_header_owned(name: &str) -> Option<String> {
    unsafe {
        (&*core::ptr::addr_of!(REQ_HEADERS))
            .iter()
            .find(|(header, _)| header.to_bytes().eq_ignore_ascii_case(name.as_bytes()))
            .map(|(_, value)| value.to_string_lossy().into_owned())
    }
}

// Per-worker current-request state. One request runs to completion on the
// worker's single thread before the next begins, so plain process statics are
// race-free (same invariant as RESPONSE_BODY).
static mut REQ_METHOD: Option<CString> = None;
static mut REQ_URI: Option<CString> = None;
static mut REQ_PATH: Option<CString> = None;
static mut REQ_QUERY: Option<CString> = None;
static mut REQ_HEADERS: Vec<(CString, CString)> = Vec::new();
static mut REQ_BODY: Vec<u8> = Vec::new();
/// Connection/server metadata for the current request, backing the rest of the
/// `$_SERVER` keys (`REMOTE_ADDR`, `SERVER_PORT`, `SERVER_PROTOCOL`, …).
static mut REQ_REMOTE_ADDR: Option<CString> = None;
static mut REQ_REMOTE_PORT: i64 = 0;
static mut REQ_SERVER_ADDR: Option<CString> = None;
static mut REQ_SERVER_PORT: i64 = 0;
static mut REQ_PROTOCOL: Option<CString> = None;
/// Client-facing scheme derived from trusted proxy headers; backs `REQUEST_SCHEME`.
static mut REQ_REQUEST_SCHEME: Option<CString> = None;
/// Whether `HTTPS=on` must be exposed for this request.
static mut REQ_HTTPS: bool = false;
/// Request start time in whole Unix seconds (backs `$_SERVER['REQUEST_TIME']`).
static mut REQ_TIME: i64 = 0;

/// Connection/server metadata passed to `set_request` alongside the HTTP fields.
pub(crate) struct RequestMeta {
    pub remote_addr: CString,
    pub remote_port: u16,
    /// TCP port after trusted-proxy derivation; zero for a Unix peer.
    pub server_port: u16,
    /// Client-facing scheme when it differs from the default `http`.
    pub request_scheme: Option<CString>,
    /// Whether `$_SERVER['HTTPS']` must be set to `on`.
    pub https: bool,
    /// HTTP protocol string, e.g. "HTTP/1.1".
    pub protocol: CString,
}

/// Stores the bound server address and port once per worker process.
///
/// The values are fixed for the life of a `--web` worker, so refreshing them on
/// every request only churned allocations. Isolated handler children receive
/// them with each request snapshot and call this before `set_request`.
pub(crate) fn set_server_addr(addr: &str, port: u16) {
    unsafe {
        drop(core::ptr::replace(
            core::ptr::addr_of_mut!(REQ_SERVER_ADDR),
            Some(cstring(addr.as_bytes())),
        ));
        core::ptr::write(core::ptr::addr_of_mut!(REQ_SERVER_PORT), port as i64);
    }
}

/// Builds a NUL-terminated C string from raw bytes in one allocation.
///
/// Interior NUL bytes cannot survive in a `CString`; HTTP field values and the
/// request target are token/text bytes where a NUL is invalid, so dropping one
/// (the previous behaviour) is only a defensive fallback. The hot path pays a
/// single allocation instead of the old `String` + `replace` + `CString` chain.
pub(crate) fn cstring(bytes: &[u8]) -> CString {
    let mut buffer = Vec::with_capacity(bytes.len() + 1);
    buffer.extend_from_slice(bytes);
    if buffer.contains(&0) {
        buffer.retain(|byte| *byte != 0);
    }
    buffer.push(0);
    // SAFETY: the buffer ends in exactly one NUL and contains no interior NUL.
    unsafe { CString::from_vec_with_nul_unchecked(buffer) }
}

/// Builds a NUL-terminated C string from a `Display` value in one allocation.
///
/// Used for the request URI, where `Uri::to_string()` would allocate once for
/// the temporary `String` and then again for the `CString`.
pub(crate) fn cstring_display(value: impl std::fmt::Display) -> CString {
    use std::fmt::Write;

    /// `fmt::Write` sink over the final allocation.
    struct Buffer(Vec<u8>);

    impl Write for Buffer {
        /// Appends one rendered fragment.
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0.extend_from_slice(text.as_bytes());
            Ok(())
        }
    }

    let mut buffer = Buffer(Vec::with_capacity(128));
    let _ = write!(buffer, "{value}");
    if buffer.0.contains(&0) {
        buffer.0.retain(|byte| *byte != 0);
    }
    buffer.0.push(0);
    // SAFETY: the buffer ends in exactly one NUL and contains no interior NUL.
    unsafe { CString::from_vec_with_nul_unchecked(buffer.0) }
}

/// Formats an IP address into a C string without a heap-allocated intermediate
/// `String`. IPv4 and IPv6 rendering both fit in 64 bytes.
pub(crate) fn ip_cstring(ip: std::net::IpAddr) -> CString {
    use std::fmt::Write;

    /// Stack buffer implementing `fmt::Write` so `Display` writes straight into it.
    struct StackText {
        bytes: [u8; 64],
        len: usize,
    }

    impl Write for StackText {
        /// Appends one formatted fragment, reporting overflow as a formatting error.
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            let end = self.len.checked_add(text.len()).ok_or(std::fmt::Error)?;
            let slot = self.bytes.get_mut(self.len..end).ok_or(std::fmt::Error)?;
            slot.copy_from_slice(text.as_bytes());
            self.len = end;
            Ok(())
        }
    }

    let mut text = StackText {
        bytes: [0; 64],
        len: 0,
    };
    // `Display` for an IP address cannot fail or overflow 64 bytes; the fallback
    // above keeps the function total without unwinding.
    if std::fmt::write(&mut text, format_args!("{ip}")).is_err() {
        return CString::default();
    }
    cstring(&text.bytes[..text.len])
}

/// Stores the parsed request for the current worker thread. Called by the
/// worker before invoking the PHP handler. Interior NUL bytes are dropped
/// (`CString` cannot hold one); every other byte is preserved, and the raw body
/// keeps every byte (it is exposed binary-safe).
pub(crate) fn set_request(
    method: CString,
    uri: CString,
    path: CString,
    query: CString,
    headers: Vec<(CString, CString)>,
    body: Vec<u8>,
    meta: RequestMeta,
) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    unsafe {
        drop(core::ptr::replace(
            core::ptr::addr_of_mut!(REQ_METHOD),
            Some(method),
        ));
        drop(core::ptr::replace(
            core::ptr::addr_of_mut!(REQ_URI),
            Some(uri),
        ));
        drop(core::ptr::replace(
            core::ptr::addr_of_mut!(REQ_PATH),
            Some(path),
        ));
        drop(core::ptr::replace(
            core::ptr::addr_of_mut!(REQ_QUERY),
            Some(query),
        ));
        drop(core::ptr::replace(core::ptr::addr_of_mut!(REQ_HEADERS), headers));
        drop(core::ptr::replace(core::ptr::addr_of_mut!(REQ_BODY), body));
        drop(core::ptr::replace(
            core::ptr::addr_of_mut!(REQ_REMOTE_ADDR),
            Some(meta.remote_addr),
        ));
        core::ptr::write(core::ptr::addr_of_mut!(REQ_REMOTE_PORT), meta.remote_port as i64);
        core::ptr::write(core::ptr::addr_of_mut!(REQ_SERVER_PORT), meta.server_port as i64);
        drop(core::ptr::replace(
            core::ptr::addr_of_mut!(REQ_PROTOCOL),
            Some(meta.protocol),
        ));
        drop(core::ptr::replace(
            core::ptr::addr_of_mut!(REQ_REQUEST_SCHEME),
            meta.request_scheme,
        ));
        core::ptr::write(core::ptr::addr_of_mut!(REQ_HTTPS), meta.https);
        core::ptr::write(core::ptr::addr_of_mut!(REQ_TIME), now);
        // Invalidate the lazily-parsed multipart cache: it belongs to the prior request.
        // Its spooled upload files go with it, in case the previous request never
        // reached `release_uploads` (a worker that was reused after an abnormal end).
        release_uploads();
    }
}

/// Returns the C-string pointer held in an Option<CString> static, or an empty
/// string pointer when unset. The pointer is valid until the static is next
/// written (i.e. until the next request) — the compiler copies it immediately.
unsafe fn opt_ptr(slot: *const Option<CString>) -> *const c_char {
    static EMPTY: [c_char; 1] = [0];
    match &*slot {
        Some(s) => s.as_ptr(),
        None => EMPTY.as_ptr(),
    }
}

/// Returns the HTTP request method (e.g. "GET"); empty string before the first request.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_method() -> *const c_char {
    opt_ptr(core::ptr::addr_of!(REQ_METHOD))
}

/// Returns the raw request URI target (e.g. "/a?b=1"); empty string before the first request.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_uri() -> *const c_char {
    opt_ptr(core::ptr::addr_of!(REQ_URI))
}

/// Returns the path component of the URI (e.g. "/a"); empty string before the first request.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_path() -> *const c_char {
    opt_ptr(core::ptr::addr_of!(REQ_PATH))
}

/// Returns the query string component of the URI (e.g. "b=1"), without the leading "?";
/// empty string when there is no query string or before the first request.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_query_string() -> *const c_char {
    opt_ptr(core::ptr::addr_of!(REQ_QUERY))
}

/// Returns the number of request headers received with the current request.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_header_count() -> i64 {
    (*core::ptr::addr_of!(REQ_HEADERS)).len() as i64
}

/// Returns the name of header at index `i` (zero-based), or an empty string when out of range.
/// The pointer is valid until the next request.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_header_name(i: i64) -> *const c_char {
    static EMPTY: [c_char; 1] = [0];
    let hs = &*core::ptr::addr_of!(REQ_HEADERS);
    match usize::try_from(i).ok().and_then(|i| hs.get(i)) {
        Some((n, _)) => n.as_ptr(),
        None => EMPTY.as_ptr(),
    }
}

/// Returns the value of header at index `i` (zero-based), or an empty string when out of range.
/// The pointer is valid until the next request.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_header_value(i: i64) -> *const c_char {
    static EMPTY: [c_char; 1] = [0];
    let hs = &*core::ptr::addr_of!(REQ_HEADERS);
    match usize::try_from(i).ok().and_then(|i| hs.get(i)) {
        Some((_, v)) => v.as_ptr(),
        None => EMPTY.as_ptr(),
    }
}

/// Returns a pointer to the raw request body bytes (binary-safe; not NUL-terminated).
/// The pointer is valid until the next request.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_body_ptr() -> *const u8 {
    (*core::ptr::addr_of!(REQ_BODY)).as_ptr()
}

/// Returns the raw request body length in bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_body_len() -> i64 {
    (*core::ptr::addr_of!(REQ_BODY)).len() as i64
}

/// Returns the client IP address (e.g. "127.0.0.1"); backs `$_SERVER['REMOTE_ADDR']`.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_remote_addr() -> *const c_char {
    opt_ptr(core::ptr::addr_of!(REQ_REMOTE_ADDR))
}

/// Returns the client TCP port; backs `$_SERVER['REMOTE_PORT']`.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_remote_port() -> i64 {
    *core::ptr::addr_of!(REQ_REMOTE_PORT)
}

/// Returns the bound server IP address; backs `$_SERVER['SERVER_ADDR']`.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_server_addr() -> *const c_char {
    opt_ptr(core::ptr::addr_of!(REQ_SERVER_ADDR))
}

/// Returns the bound server port; backs `$_SERVER['SERVER_PORT']`.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_server_port() -> i64 {
    *core::ptr::addr_of!(REQ_SERVER_PORT)
}

/// Returns the HTTP protocol string (e.g. "HTTP/1.1"); backs `$_SERVER['SERVER_PROTOCOL']`.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_protocol() -> *const c_char {
    opt_ptr(core::ptr::addr_of!(REQ_PROTOCOL))
}

/// Returns the client-facing scheme; backs `$_SERVER['REQUEST_SCHEME']`.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_request_scheme() -> *const c_char {
    static HTTP: [c_char; 5] = [b'h' as c_char, b't' as c_char, b't' as c_char, b'p' as c_char, 0];
    match &*core::ptr::addr_of!(REQ_REQUEST_SCHEME) {
        Some(scheme) => scheme.as_ptr(),
        None => HTTP.as_ptr(),
    }
}

/// Returns 1 when `$_SERVER['HTTPS']` must be `on`, 0 otherwise.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_is_https() -> i64 {
    i64::from(*core::ptr::addr_of!(REQ_HTTPS))
}

/// Returns the request start time in whole Unix seconds; backs `$_SERVER['REQUEST_TIME']`.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_request_time() -> i64 {
    *core::ptr::addr_of!(REQ_TIME)
}

/// Process environment snapshot, built once per worker (the env is fixed at fork)
/// and reused across requests. Backs `$_ENV`.
static mut ENV_CACHE: Option<Vec<(CString, CString)>> = None;

/// Returns the cached process-environment (name, value) pairs, building it on
/// first use. Single-threaded per worker, so the lazy init cannot race.
unsafe fn env_cache() -> &'static [(CString, CString)] {
    let slot = core::ptr::addr_of_mut!(ENV_CACHE);
    if (*slot).is_none() {
        let vars: Vec<(CString, CString)> = std::env::vars()
            .map(|(k, v)| {
                (
                    CString::new(k.replace('\0', "")).unwrap_or_default(),
                    CString::new(v.replace('\0', "")).unwrap_or_default(),
                )
            })
            .collect();
        core::ptr::write(slot, Some(vars));
    }
    (*slot).as_deref().unwrap_or(&[])
}

/// Returns the number of process environment variables; backs `$_ENV`.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_env_count() -> i64 {
    env_cache().len() as i64
}

/// Returns the name of environment variable at index `i`, or empty when out of range.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_env_name(i: i64) -> *const c_char {
    static EMPTY: [c_char; 1] = [0];
    match usize::try_from(i).ok().and_then(|i| env_cache().get(i)) {
        Some((n, _)) => n.as_ptr(),
        None => EMPTY.as_ptr(),
    }
}

/// Returns the value of environment variable at index `i`, or empty when out of range.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_env_value(i: i64) -> *const c_char {
    static EMPTY: [c_char; 1] = [0];
    match usize::try_from(i).ok().and_then(|i| env_cache().get(i)) {
        Some((_, v)) => v.as_ptr(),
        None => EMPTY.as_ptr(),
    }
}

/// The interpreted `multipart/form-data` body of the current request: its form fields, the
/// `$_FILES` registration query and the spooled temporary files. Built lazily on the first
/// getter call and dropped (with its files removed) by [`release_uploads`].
static mut UPLOADS: Option<crate::uploads::Processed> = None;

/// Returns the interpreted multipart body, parsing it and spooling its accepted files on
/// first use. Empty unless the request is `multipart/form-data`. Single-threaded per worker.
unsafe fn uploads() -> &'static crate::uploads::Processed {
    let slot = core::ptr::addr_of_mut!(UPLOADS);
    if (*slot).is_none() {
        let content_type = (*core::ptr::addr_of!(REQ_HEADERS))
            .iter()
            .find(|(n, _)| n.to_bytes().eq_ignore_ascii_case(b"content-type"))
            .map(|(_, v)| v.to_string_lossy().into_owned())
            .unwrap_or_default();
        let body = &*core::ptr::addr_of!(REQ_BODY);
        let processed = crate::uploads::process(
            body,
            &content_type,
            crate::uploads::max_file_uploads(),
            &mut crate::uploads::spool_to_temp_file,
        );
        for warning in &processed.warnings {
            eprintln!("PHP Warning:  {warning} in Unknown on line 0");
        }
        core::ptr::write(slot, Some(processed));
    }
    match &*slot {
        Some(processed) => processed,
        None => unreachable!("the upload cache was just filled"),
    }
}

/// Removes the temporary files spooled for the current request and drops its multipart
/// cache. Called when the handler returns and again when the next request is installed;
/// idempotent, and a no-op for a request that carried no upload.
pub(crate) fn release_uploads() {
    // SAFETY: request statics are touched by one handler at a time in every owning process.
    unsafe {
        if let Some(processed) = core::ptr::replace(core::ptr::addr_of_mut!(UPLOADS), None) {
            crate::uploads::remove_files(&processed.spooled);
        }
    }
}

/// Process-exit hook of a `--web` binary: `exit()` ends the process without returning to the
/// bridge, so the compiled exit sequence calls this first to remove the request's spooled
/// upload files. The status is ignored.
#[no_mangle]
pub extern "C" fn elephc_web_exit_hook(_status: i64) {
    release_uploads();
}

/// Returns the non-file `multipart/form-data` fields of the current request as one
/// url-encoded query (empty when there are none). Parsing it with `parse_str` yields `$_POST`
/// with php's array, nesting and `max_input_vars` rules.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_multipart_query() -> *const c_char {
    uploads().field_query.as_ptr()
}

/// Returns the request's whole `$_FILES` array as a JSON object (empty text when no file was
/// registered). The prelude `json_decode`s it with the associative flag, which restores php's
/// integer keys and integer `error` / `size` leaves.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_files_json() -> *const c_char {
    uploads().files_json.as_ptr()
}

/// Returns how many objects deep the document of [`elephc_web_files_json`] nests, the `depth`
/// the prelude must give `json_decode` so a tree accepted under `max_input_nesting_level` is
/// never refused by the public default depth of 512.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_files_depth() -> i64 {
    uploads().files_depth
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An exit in flight is not an uncaught exception: the catch-all keeps the status the script
    /// set, clears the flag, and a later real failure is a 500 again.
    #[test]
    fn exit_keeps_the_status_and_a_later_failure_is_a_500() {
        reset_response();
        assert_eq!(elephc_web_exit_pending(), 0);
        unsafe {
            elephc_web_set_status(404);
            elephc_web_exit_begin(3);
            assert_eq!(elephc_web_exit_pending(), 1);
            elephc_web_handle_uncaught_exception();
            assert_eq!(elephc_web_exit_pending(), 0);
            assert_eq!(take_status(), 404);
            elephc_web_handle_uncaught_exception();
            assert_eq!(take_status(), 500);
        }
        reset_response();
    }

    /// The runtime `output_buffering` value is resolved from the environment exactly once, wins
    /// over the compile-time level, and parses php's spellings.
    #[test]
    fn output_buffering_env_is_read_once_and_wins() {
        assert_eq!(parse_output_buffering("On"), 1);
        assert_eq!(parse_output_buffering("4096"), 4096);
        assert_eq!(parse_output_buffering("8K"), 8192);
        assert_eq!(parse_output_buffering("1M"), 1_048_576);
        assert_eq!(parse_output_buffering("off"), 0);
        // SAFETY: this is the only test that touches the variable.
        unsafe { std::env::set_var("ELEPHC_INI_output_buffering", "8K") };
        for compiled in [0, 4096, 0, 1] {
            // SAFETY: plain values.
            assert_eq!(unsafe { elephc_web_output_buffering(compiled) }, 8192);
        }
        assert_eq!(OUTPUT_BUFFERING_ENV_READS.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    /// Verifies set_request round-trips through the C-ABI getters.
    #[test]
    fn request_getters_round_trip() {
        use std::ffi::CStr;
        set_server_addr("127.0.0.1", 8080);
        set_request(
            cstring(b"POST"),
            cstring(b"/p?x=1"),
            cstring(b"/p"),
            cstring(b"x=1"),
            vec![(cstring(b"Content-Type"), cstring(b"text/plain"))],
            b"hello".to_vec(),
            RequestMeta {
                remote_addr: cstring(b"10.0.0.7"),
                remote_port: 54321,
                server_port: 8080,
                request_scheme: Some(cstring(b"https")),
                https: true,
                protocol: cstring(b"HTTP/1.1"),
            },
        );
        unsafe {
            assert_eq!(CStr::from_ptr(elephc_web_method()).to_str().unwrap(), "POST");
            assert_eq!(CStr::from_ptr(elephc_web_uri()).to_str().unwrap(), "/p?x=1");
            assert_eq!(CStr::from_ptr(elephc_web_path()).to_str().unwrap(), "/p");
            assert_eq!(CStr::from_ptr(elephc_web_query_string()).to_str().unwrap(), "x=1");
            assert_eq!(elephc_web_header_count(), 1);
            assert_eq!(CStr::from_ptr(elephc_web_header_name(0)).to_str().unwrap(), "Content-Type");
            assert_eq!(CStr::from_ptr(elephc_web_header_value(0)).to_str().unwrap(), "text/plain");
            assert_eq!(elephc_web_body_len(), 5);
            let body = std::slice::from_raw_parts(elephc_web_body_ptr(), 5);
            assert_eq!(body, b"hello");
            assert_eq!(CStr::from_ptr(elephc_web_remote_addr()).to_str().unwrap(), "10.0.0.7");
            assert_eq!(elephc_web_remote_port(), 54321);
            assert_eq!(CStr::from_ptr(elephc_web_server_addr()).to_str().unwrap(), "127.0.0.1");
            assert_eq!(elephc_web_server_port(), 8080);
            assert_eq!(CStr::from_ptr(elephc_web_protocol()).to_str().unwrap(), "HTTP/1.1");
            assert_eq!(CStr::from_ptr(elephc_web_request_scheme()).to_str().unwrap(), "https");
            assert_eq!(elephc_web_is_https(), 1);
            assert!(elephc_web_request_time() > 0);
        }
    }

    /// Resets the response and drops the header php opens it with, so a test sees only its own.
    unsafe fn reset_without_powered_by() {
        reset_response();
        elephc_web_header_remove(core::ptr::null(), -1);
    }

    /// Verifies cstring preserves every byte except an interior NUL.
    #[test]
    fn cstring_drops_only_interior_nul() {
        assert_eq!(cstring(b"a\0b").as_bytes(), b"ab");
        assert_eq!(cstring(b"\xff\xfe").as_bytes(), b"\xff\xfe");
    }

    /// `cstring_display` renders in one allocation and strips interior NULs.
    #[test]
    fn cstring_display_renders_and_strips_nul() {
        assert_eq!(cstring_display("/a?b=1").as_bytes(), b"/a?b=1");
        assert_eq!(cstring_display("a\0b").as_bytes(), b"ab");
        assert_eq!(
            cstring_display(std::net::Ipv4Addr::LOCALHOST).as_bytes(),
            b"127.0.0.1"
        );
    }

    /// IPv4 and IPv6 both format into the stack buffer without truncation.
    #[test]
    fn ip_cstring_formats_both_families() {
        use std::net::IpAddr;
        assert_eq!(
            ip_cstring("127.0.0.1".parse::<IpAddr>().unwrap()).to_str().unwrap(),
            "127.0.0.1"
        );
        assert_eq!(
            ip_cstring("::1".parse::<IpAddr>().unwrap()).to_str().unwrap(),
            "::1"
        );
        assert_eq!(
            ip_cstring("2001:db8::ff00:42:8329".parse::<IpAddr>().unwrap())
                .to_str()
                .unwrap(),
            "2001:db8::ff00:42:8329"
        );
    }

    /// Verifies the bridge response logic matches PHP header()/http_response_code().
    #[test]
    fn response_control_matches_php() {
        unsafe {
            reset_response();
            assert_eq!(take_headers(), vec![("X-Powered-By".to_string(), powered_by())]);
            elephc_web_header_remove(core::ptr::null(), -1);
            assert_eq!(take_status(), 200); // default

            // http_response_code: set returns previous; 0 reads.
            reset_without_powered_by();
            assert_eq!(elephc_web_set_status(404), 200);
            assert_eq!(elephc_web_set_status(0), 404);

            // Regular header, default replace=true → same-name (case-insensitive) replaced.
            reset_without_powered_by();
            let a = b"X-Foo: a";
            elephc_web_header(a.as_ptr(), a.len(), 1, 0);
            let b = b"x-foo: b";
            elephc_web_header(b.as_ptr(), b.len(), 1, 0);
            assert_eq!(take_headers(), vec![("x-foo".to_string(), "b".to_string())]);

            // replace=false → append duplicates.
            reset_without_powered_by();
            let c = b"X: 1";
            elephc_web_header(c.as_ptr(), c.len(), 0, 0);
            let d = b"X: 2";
            elephc_web_header(d.as_ptr(), d.len(), 0, 0);
            assert_eq!(
                take_headers(),
                vec![("X".into(), "1".into()), ("X".into(), "2".into())]
            );

            // Value keeps later colons; Location implies 302.
            reset_without_powered_by();
            let l = b"Location: http://h/p:8080/x";
            elephc_web_header(l.as_ptr(), l.len(), 1, 0);
            assert_eq!(take_status(), 302);
            assert_eq!(
                take_headers(),
                vec![("Location".into(), "http://h/p:8080/x".into())]
            );

            // HTTP status line sets status, adds no header.
            reset_without_powered_by();
            let h = b"HTTP/1.1 404 Not Found";
            elephc_web_header(h.as_ptr(), h.len(), 1, 0);
            assert_eq!(take_status(), 404);
            assert!(take_headers().is_empty());

            // "Status:" sets status, adds no header.
            reset_without_powered_by();
            let s = b"Status: 503 Unavailable";
            elephc_web_header(s.as_ptr(), s.len(), 1, 0);
            assert_eq!(take_status(), 503);
            assert!(take_headers().is_empty());

            // 3rd arg forces status (Location does not override an explicit code).
            reset_without_powered_by();
            let r = b"Location: /perm";
            elephc_web_header(r.as_ptr(), r.len(), 1, 301);
            assert_eq!(take_status(), 301);

            // Location does NOT downgrade an already-3xx status to 302.
            reset_without_powered_by();
            elephc_web_set_status(303);
            let r2 = b"Location: /x";
            elephc_web_header(r2.as_ptr(), r2.len(), 1, 0);
            assert_eq!(take_status(), 303);

            // `headers_list()` lines come out in send order and stop past the last header.
            // (Kept in this test: the response state is process-global, so a second test
            // touching it would race this one under the parallel harness.)
            reset_without_powered_by();
            let mut len = -1i64;
            assert!(elephc_web_response_header_line(0, &mut len).is_null());
            let a = b"X-A: 1";
            elephc_web_header(a.as_ptr(), a.len(), 0, 0);
            let b = b"Set-Cookie: s=1; path=/";
            elephc_web_header(b.as_ptr(), b.len(), 0, 0);
            let line = |index: i64| {
                let mut len = 0i64;
                let ptr = elephc_web_response_header_line(index, &mut len);
                (!ptr.is_null()).then(|| {
                    String::from_utf8(core::slice::from_raw_parts(ptr, len as usize).to_vec())
                        .unwrap()
                })
            };
            assert_eq!(line(0).as_deref(), Some("X-A: 1"));
            assert_eq!(line(1).as_deref(), Some("Set-Cookie: s=1; path=/"));
            assert_eq!(line(2), None);
            assert_eq!(line(-1), None);
            // The returned line belongs to the calling thread: another thread formatting a line
            // must not refill the buffer this thread is still reading (it did while the buffer
            // was one process-global `String`).
            let mut own_len = 0i64;
            let own = elephc_web_response_header_line(0, &mut own_len) as usize;
            std::thread::spawn(|| {
                let mut len = 0i64;
                elephc_web_response_header_line(1, &mut len);
            })
            .join()
            .unwrap();
            let own_line = core::slice::from_raw_parts(own as *const u8, own_len as usize);
            assert_eq!(own_line, b"X-A: 1");
            let name = b"x-a";
            elephc_web_header_remove(name.as_ptr(), name.len() as i64);
            assert_eq!(line(0).as_deref(), Some("Set-Cookie: s=1; path=/"));
            assert_eq!(line(1), None);
            reset_without_powered_by();
        }
    }
}
