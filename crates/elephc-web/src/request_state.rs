//! Purpose:
//! Owns the per-worker request/response state the `--web` bridge shares with the
//! compiled PHP runtime: the output-capture flag the runtime reads, the
//! response-body buffer the runtime appends to, and the parsed incoming request
//! statics (method, URI, path, query string, headers, body) the web prelude
//! reads via C-ABI getters. Provides `elephc_web_write`, `elephc_web_flush`,
//! `set_request`, all request getters, and buffer lifecycle helpers.
//!
//! Called from:
//! - The compiled `--web` runtime's `__rt_stdout_write` capture branch, which
//!   calls `elephc_web_write(ptr, len)` when `elephc_web_capture` is non-zero.
//! - The compiled `--web` runtime's `__rt_flush` (PHP `flush()`), which calls
//!   `elephc_web_flush()` to send the status and headers early.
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

use elephc_memory_contract::Charge;
use std::ffi::{c_char, CStr, CString};
use std::os::fd::RawFd;

extern "C" {
    /// Per-request output-capture flag defined in the compiled program's runtime
    /// `.comm` storage (`elephc_web_capture`). Non-zero routes the runtime's
    /// `__rt_stdout_write` through `elephc_web_write` instead of the plain
    /// `write(1, …)` syscall. The compiler mangles this name per target, so the
    /// clean C name here resolves to `_elephc_web_capture` on macOS and
    /// `elephc_web_capture` on Linux — matching the runtime's `.comm` and load.
    static mut elephc_web_capture: u8;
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
    let fd = *core::ptr::addr_of!(RESPONSE_STREAM_FD);
    if fd < 0 {
        apply_default_content_type();
        (*core::ptr::addr_of_mut!(RESPONSE_BODY)).extend_from_slice(bytes);
        return;
    }
    commit_response_stream(fd);
    if *core::ptr::addr_of!(RESPONSE_TRANS_SID_BUFFERED) {
        (*core::ptr::addr_of_mut!(RESPONSE_BODY)).extend_from_slice(bytes);
    } else if !crate::handler_ipc::write_response_chunks(fd, bytes) {
        abort_failed_response_stream();
    }
}

/// Sends the status and headers once, at the first output or `flush()`: trans-SID keeps them
/// back with the body it has to rewrite.
///
/// # Safety
/// `fd` is the current handler channel. Single-threaded per worker (see module docs).
unsafe fn commit_response_stream(fd: RawFd) {
    if *core::ptr::addr_of!(RESPONSE_COMMITTED) {
        return;
    }
    core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_COMMITTED), true);
    apply_default_content_type();
    if crate::trans_sid::prepare_streaming_response(
        &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS),
    ) {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_TRANS_SID_BUFFERED), true);
    } else if !crate::handler_ipc::write_response_start(
        fd,
        *core::ptr::addr_of!(RESPONSE_STATUS),
        wire_headers(&*core::ptr::addr_of!(RESPONSE_HEADERS)),
    ) {
        abort_failed_response_stream();
    }
}

/// Backs PHP `flush()`: sends the status and headers now, before any body output, as PHP's
/// built-in server does, and asks the worker not to hold them (or a gzip prefix) back. Body
/// bytes already stream as they are written. A no-op outside a streaming handler child, and
/// while trans-SID holds the whole response for rewriting.
///
/// # Safety
/// Single-threaded per worker (see module docs).
#[no_mangle]
pub unsafe extern "C" fn elephc_web_flush() {
    // `flush()` sends the head under every worker model, so the default type is chosen here
    // even when the transport keeps the response buffered.
    apply_default_content_type();
    let fd = *core::ptr::addr_of!(RESPONSE_STREAM_FD);
    if fd < 0 {
        return;
    }
    commit_response_stream(fd);
    if !*core::ptr::addr_of!(RESPONSE_TRANS_SID_BUFFERED)
        && !crate::handler_ipc::write_response_flush(fd)
    {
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
            let body = crate::trans_sid::maybe_rewrite_response(&mut headers, take_body());
            complete = crate::handler_ipc::write_response_start(
                fd,
                *core::ptr::addr_of!(RESPONSE_STATUS),
                headers.iter().map(|(name, value)| (name.as_str(), value.as_str())),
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

/// HTTP response status for the current request. Reset to 200 each request.
static mut RESPONSE_STATUS: u16 = 200;
/// Response headers for the current request, in send order. The value is the text after the colon
/// as the script wrote it, because `headers_list()` reports it unchanged; the client gets it
/// without its outer whitespace.
static mut RESPONSE_HEADERS: Vec<(String, String)> = Vec::new();

/// What the pending headers count against `memory_limit`: their text and the list's own slots.
static mut RESPONSE_HEADERS_CHARGE: Option<Charge> = None;

/// Bytes one slot of the header list occupies, whatever text it holds.
const HEADER_SLOT: usize = core::mem::size_of::<(String, String)>();

/// Charges the pending headers again from what the list holds now, after some of them left it.
/// Appends never come here: they grow the charge, so that adding many headers stays linear.
///
/// # Safety
/// Single-threaded per worker.
unsafe fn recharge_headers() {
    let headers = &*core::ptr::addr_of!(RESPONSE_HEADERS);
    let text: usize = headers.iter().map(|(name, value)| name.len() + value.len()).sum();
    let charge = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS_CHARGE);
    *charge = None;
    // A removal keeps the list's storage, so its slots stay charged.
    *charge = Charge::new(text + headers.capacity() * HEADER_SLOT);
}

/// Appends one pending header once its text, and any slots the list has to grow by, are
/// charged; a refusal leaves the list and its charge as they were.
///
/// # Safety
/// Single-threaded per worker.
unsafe fn push_header(name: &str, value: &str) {
    let headers = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS);
    let capacity = headers.capacity();
    let slots = if headers.len() == capacity { capacity.max(4) } else { 0 };
    let incoming = name.len() + value.len() + slots * HEADER_SLOT;
    let charge = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS_CHARGE);
    let accepted = match charge {
        Some(held) => held.grow(incoming),
        None => {
            *charge = Charge::new(incoming);
            charge.is_some()
        }
    };
    if accepted {
        headers.reserve_exact(slots);
        headers.push((name.to_string(), value.to_string()));
    }
}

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
    if *core::ptr::addr_of!(MEMORY_REPORT_OWNS_RESPONSE) {
        core::ptr::write(core::ptr::addr_of_mut!(MEMORY_REPORT_OWNS_RESPONSE), false);
        return;
    }
    if *core::ptr::addr_of!(RESPONSE_COMMITTED) {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_HANDLER_FAILED), true);
    } else {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STATUS), 500);
    }
}

/// Set when a request ran out of `memory_limit`: its heap is left half built, so the process
/// that served it is replaced.
static mut MEMORY_EXHAUSTED: bool = false;

/// Set while the response in progress is the memory report itself, so the request-wide handler
/// sends it complete instead of cutting it off as an uncaught exception.
static mut MEMORY_REPORT_OWNS_RESPONSE: bool = false;

/// Records that the current request exhausted `memory_limit`. The runtime calls it before writing
/// the fatal report, then lands on the request-wide handler. A response not yet committed becomes
/// a 500 carrying the report; a committed one is left to be cut off.
///
/// Returns 1 when this process serves the request, 0 in a process the handler forked, which the
/// runtime ends instead.
///
/// # Safety
/// Called only by a process executing one web handler at a time.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_memory_exhausted() -> i64 {
    let owner = *core::ptr::addr_of!(REQUEST_PID);
    if owner != 0 && owner != libc::getpid() {
        return 0;
    }
    core::ptr::write(core::ptr::addr_of_mut!(MEMORY_EXHAUSTED), true);
    // A report that follows an `exit()` in the same request is still a failure.
    core::ptr::write(core::ptr::addr_of_mut!(REQUEST_EXITING), false);
    if !*core::ptr::addr_of!(RESPONSE_COMMITTED) {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STATUS), 500);
        core::ptr::write(core::ptr::addr_of_mut!(MEMORY_REPORT_OWNS_RESPONSE), true);
    }
    1
}

/// Returns whether this process must be replaced because a request exhausted its memory.
pub(crate) fn memory_exhausted() -> bool {
    // SAFETY: single-threaded per worker; read through a raw pointer.
    unsafe { *core::ptr::addr_of!(MEMORY_EXHAUSTED) }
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
        // The runtime refuses a late change with php's warning before it gets here.
        if !*core::ptr::addr_of!(RESPONSE_COMMITTED) {
            core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STATUS), code as u16);
        }
    }
    prev
}

/// Value marking a stored line that has no colon: `headers_list()` reports such a line whole, as
/// PHP does, and the client never gets it, because it is no header. A script cannot write this
/// value, since a header line holding a NUL byte is refused.
const NO_COLON: &str = "\0";

/// Whether the response still gets PHP's default `Content-type` when its head is sent. Any
/// explicit Content-Type, even an empty or a removed one, retires it for the rest of the request.
static mut SEND_DEFAULT_CONTENT_TYPE: bool = false;
/// The default `Content-type` value of this request, empty when `default_mimetype` is.
static mut DEFAULT_CONTENT_TYPE: String = String::new();

/// What `DEFAULT_CONTENT_TYPE` counts against `memory_limit`.
static mut DEFAULT_CONTENT_TYPE_CHARGE: Option<Charge> = None;

/// Opens the response as PHP's SAPI does when a request starts: `X-Powered-By` is the first
/// header, unless `expose_php` (an INI boolean) turns it off, and a default `Content-type` stands
/// ready for the moment the head is sent.
///
/// # Safety
/// Every pointer is null or a NUL-terminated string. Single-threaded per worker.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_response_start(
    php_version: *const c_char,
    expose_php: *const c_char,
    mimetype: *const c_char,
    charset: *const c_char,
) {
    if ini_bool(&ini_text(expose_php)) {
        push_header("X-Powered-By", &format!(" PHP/{}", ini_text(php_version)));
    }
    elephc_web_default_content_type(mimetype, charset);
    core::ptr::write(core::ptr::addr_of_mut!(SEND_DEFAULT_CONTENT_TYPE), true);
}

/// Sets the value of the default `Content-type` from the live `default_mimetype` and
/// `default_charset`; the charset only completes a `text/` type.
///
/// # Safety
/// Every pointer is null or a NUL-terminated string. Single-threaded per worker.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_default_content_type(mimetype: *const c_char, charset: *const c_char) {
    let (mimetype, charset) = (ini_bytes(mimetype), ini_bytes(charset));
    let is_text = mimetype.get(..5).is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"text/"));
    let charset = if is_text { charset } else { &[] };
    *core::ptr::addr_of_mut!(DEFAULT_CONTENT_TYPE) = String::new();
    let charge = &mut *core::ptr::addr_of_mut!(DEFAULT_CONTENT_TYPE_CHARGE);
    *charge = None;
    // A lossy conversion writes at most three bytes for each input byte.
    let valid = std::str::from_utf8(mimetype).is_ok() && std::str::from_utf8(charset).is_ok();
    let widest = (mimetype.len() + charset.len()) * if valid { 1 } else { 3 };
    *charge = Charge::new(widest + "; charset=".len());
    if charge.is_none() {
        return;
    }
    let mut content_type = String::with_capacity(widest + "; charset=".len());
    content_type.push_str(&String::from_utf8_lossy(mimetype));
    if !charset.is_empty() {
        content_type.push_str("; charset=");
        content_type.push_str(&String::from_utf8_lossy(charset));
    }
    *core::ptr::addr_of_mut!(DEFAULT_CONTENT_TYPE) = content_type;
}

/// Borrows an INI value handed over by the prelude; a null pointer reads as empty.
///
/// # Safety
/// `value` is null or a NUL-terminated string that outlives the returned slice.
unsafe fn ini_bytes<'a>(value: *const c_char) -> &'a [u8] {
    if value.is_null() { &[] } else { CStr::from_ptr(value).to_bytes() }
}

/// Copies an INI value handed over by the prelude; a null pointer reads as empty.
unsafe fn ini_text(value: *const c_char) -> String {
    if value.is_null() { String::new() } else { CStr::from_ptr(value).to_string_lossy().into_owned() }
}

/// Reads an INI boolean as `zend_ini_parse_bool()` does: a word for true, or a nonzero number.
fn ini_bool(value: &str) -> bool {
    let number = value.trim_start();
    let number = number.strip_prefix(['+', '-']).unwrap_or(number);
    ["true", "yes", "on"].iter().any(|word| value.eq_ignore_ascii_case(word))
        || number.bytes().take_while(u8::is_ascii_digit).any(|digit| digit != b'0')
}

/// Adds the default `Content-type` to the headers when the head is about to be sent and no
/// explicit one retired it. It joins the list itself, so `headers_list()` shows it from then on.
///
/// # Safety
/// Single-threaded per worker.
unsafe fn apply_default_content_type() {
    if !*core::ptr::addr_of!(SEND_DEFAULT_CONTENT_TYPE) {
        return;
    }
    core::ptr::write(core::ptr::addr_of_mut!(SEND_DEFAULT_CONTENT_TYPE), false);
    let value = &*core::ptr::addr_of!(DEFAULT_CONTENT_TYPE);
    if !value.is_empty() {
        push_header("Content-type", &format!(" {value}"));
    }
}

/// Reads the status code of an `HTTP/x.y NNN reason` line as PHP does: the number after the first
/// run of spaces, and 200 for a line without one.
fn status_from_http_line(line: &str) -> i64 {
    line.split_once(' ').map_or(200, |(_, rest)| leading_number(rest.trim_start_matches(' ')))
}

/// Parses the leading decimal digits of `text`, zero without any.
fn leading_number(text: &str) -> i64 {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    text[..digits].parse().unwrap_or(0)
}

/// The status a `Location` header implies, or `None` when the current one already redirects or
/// answers 201. A method that changes state gets a 303 over HTTP/1.1, so the client follows with
/// a GET.
///
/// # Safety
/// Reads the current request. Single-threaded per worker.
unsafe fn location_status() -> Option<i64> {
    let current = *core::ptr::addr_of!(RESPONSE_STATUS);
    if current == 201 || (300..=399).contains(&current) {
        return None;
    }
    let bytes = |slot: *const Option<CString>| (*slot).as_ref().map_or(&b""[..], |text| text.as_bytes());
    let method = bytes(core::ptr::addr_of!(REQ_METHOD));
    let protocol = bytes(core::ptr::addr_of!(REQ_PROTOCOL));
    let safe = method.is_empty() || method.eq_ignore_ascii_case(b"GET") || method.eq_ignore_ascii_case(b"HEAD");
    Some(if !safe && protocol != b"HTTP/1.0" { 303 } else { 302 })
}

/// Implements PHP `header($line, $replace, $response_code)` after the runtime refused a late,
/// multi-line or NUL-holding line: `HTTP/` status lines, the statuses `Location` and
/// `WWW-Authenticate` imply, and replacing or appending. The runtime has already completed the
/// charset of a `Content-Type` line.
///
/// A `Status:` line sets the status and is not listed, as under PHP's CGI and FPM.
///
/// # Safety
/// `ptr` must point to `len` valid bytes for the call. Single-threaded per worker.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_header(
    ptr: *const u8,
    len: usize,
    replace: i64,
    response_code: i64,
) {
    if ptr.is_null() || *core::ptr::addr_of!(RESPONSE_COMMITTED) {
        return;
    }
    let bytes = core::slice::from_raw_parts(ptr, len);
    if bytes.iter().any(|byte| matches!(byte, 0 | b'\r' | b'\n')) {
        return;
    }
    let line = String::from_utf8_lossy(bytes);
    let line = line.trim_end();
    if line.is_empty() {
        return;
    }

    // A status line sets the status and nothing else, whatever `$response_code` says.
    if line.get(..5).is_some_and(|prefix| prefix.eq_ignore_ascii_case("HTTP/")) {
        elephc_web_set_status(status_from_http_line(line));
        return;
    }

    let Some((name, value)) = line.split_once(':') else {
        elephc_web_set_status(response_code);
        push_header(line, NO_COLON);
        return;
    };
    let known = |wanted: &str| name.eq_ignore_ascii_case(wanted);
    if known("Status") {
        elephc_web_set_status(leading_number(value.trim_start()));
        return;
    }
    if known("Content-Type") {
        core::ptr::write(core::ptr::addr_of_mut!(SEND_DEFAULT_CONTENT_TYPE), false);
    } else if known("Location") {
        if let Some(status) = location_status() {
            elephc_web_set_status(status);
        }
    } else if known("WWW-Authenticate") {
        elephc_web_set_status(401);
    }
    elephc_web_set_status(response_code);
    if replace != 0 {
        let headers = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS);
        let held = headers.len();
        headers.retain(|(candidate, _)| !candidate.eq_ignore_ascii_case(name));
        if headers.len() != held {
            recharge_headers();
        }
    }
    push_header(name, value);
}

/// Drops the pending `Set-Cookie` headers of cookie `name`, as php's session module does before
/// it sends its own: a response carries one session cookie. php compares the start of the line with
/// `Set-Cookie: <name>=`, case included, and the list keeps the space after the colon.
///
/// # Safety
/// `name` must be a valid NUL-terminated C string; each worker is single-threaded.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_remove_cookie(name: *const c_char) {
    let headers = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS);
    let prefix = format!(" {}=", std::ffi::CStr::from_ptr(name).to_string_lossy());
    headers.retain(|(header, value)| {
        !(header == "Set-Cookie" && value.starts_with(&prefix))
    });
    recharge_headers();
}

/// `elephc_web_header_remove` result: the list was edited, or held nothing to remove.
const HEADER_REMOVE_OK: i64 = 0;
/// `elephc_web_header_remove` result: the head is already sent, so nothing changed.
const HEADER_REMOVE_SENT: i64 = 1;
/// `elephc_web_header_remove` result: the name holds a colon, so nothing changed.
const HEADER_REMOVE_COLON: i64 = 2;

/// Removes pending response headers for PHP's `header_remove()`: every header when `len` is
/// negative, otherwise the headers named `ptr[..len]`, compared without case and without the
/// name's trailing whitespace. The response status is left alone, as in PHP.
///
/// A refusal is returned rather than printed: the runtime helper raises PHP's warning, so `@`,
/// `error_reporting()` and user error handlers apply to it.
///
/// # Safety
/// `ptr` must be readable for `len` bytes when `len` is positive; each worker is single-threaded.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_header_remove(ptr: *const u8, len: i64) -> i64 {
    if *core::ptr::addr_of!(RESPONSE_COMMITTED) {
        return HEADER_REMOVE_SENT;
    }
    let headers = &mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS);
    if len < 0 {
        headers.clear();
        recharge_headers();
        return HEADER_REMOVE_OK;
    }
    if ptr.is_null() || len == 0 {
        return HEADER_REMOVE_OK;
    }
    let name = core::slice::from_raw_parts(ptr, len as usize);
    // C's `isspace()` set, which has the vertical tab `trim_ascii_end()` keeps.
    let end = name.iter().rposition(|byte| !matches!(byte, b' ' | 9..=13)).map_or(0, |last| last + 1);
    let name = &name[..end];
    if name.contains(&b':') {
        return HEADER_REMOVE_COLON;
    }
    headers.retain(|(candidate, _)| !candidate.as_bytes().eq_ignore_ascii_case(name));
    recharge_headers();
    HEADER_REMOVE_OK
}

thread_local! {
    /// The header line `elephc_web_response_header_line` formatted last on this thread, with what
    /// it counts against `memory_limit`; the pointer it returns borrows this buffer until the
    /// thread's next call.
    static RESPONSE_HEADER_LINE: std::cell::RefCell<(String, Option<Charge>)> =
        const { std::cell::RefCell::new((String::new(), None)) };
}

/// Formats pending response header `index` as the line `headers_list()` reports, spelled as the
/// script wrote it. Returns null past the last header, which also frees the buffer, or when
/// `memory_limit` refuses it.
///
/// # Safety
/// `out_len` must be null or writable. The returned bytes stay valid until the next call.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_response_header_line(index: i64, out_len: *mut i64) -> *const u8 {
    let headers = &*core::ptr::addr_of!(RESPONSE_HEADERS);
    let Some((name, value)) = usize::try_from(index).ok().and_then(|index| headers.get(index)) else {
        RESPONSE_HEADER_LINE.with(|held| *held.borrow_mut() = (String::new(), None));
        return core::ptr::null();
    };
    RESPONSE_HEADER_LINE.with(|held| {
        let (line, charge) = &mut *held.borrow_mut();
        line.clear();
        let needed = name.len() + 1 + value.len();
        if needed > line.capacity() {
            (*line, *charge) = (String::new(), None);
            let Some(accepted) = Charge::new(needed) else {
                return core::ptr::null();
            };
            line.reserve_exact(needed);
            *charge = Some(accepted);
        }
        line.push_str(name);
        if value != NO_COLON {
            line.push(':');
            line.push_str(value);
        }
        if !out_len.is_null() {
            *out_len = line.len() as i64;
        }
        line.as_ptr()
    })
}

/// Resets the response status (200) and clears the response headers. Called by
/// the worker before each request's handler runs.
pub fn reset_response() {
    // SAFETY: single-threaded per worker; reached only through raw pointers.
    unsafe {
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_STATUS), 200);
        // Everything charged for the last response is freed here, before the handler's prologue
        // zeroes the bridge counter: a later release would come off the new request's charges.
        *core::ptr::addr_of_mut!(RESPONSE_HEADERS) = Vec::new();
        recharge_headers();
        *core::ptr::addr_of_mut!(DEFAULT_CONTENT_TYPE) = String::new();
        *core::ptr::addr_of_mut!(DEFAULT_CONTENT_TYPE_CHARGE) = None;
        RESPONSE_HEADER_LINE.with(|held| *held.borrow_mut() = (String::new(), None));
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_COMMITTED), false);
        core::ptr::write(core::ptr::addr_of_mut!(SEND_DEFAULT_CONTENT_TYPE), false);
        core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_HANDLER_FAILED), false);
        core::ptr::write(core::ptr::addr_of_mut!(REQUEST_EXITING), false);
        core::ptr::write(core::ptr::addr_of_mut!(MEMORY_REPORT_OWNS_RESPONSE), false);
        core::ptr::write(core::ptr::addr_of_mut!(REQUEST_PID), libc::getpid());
    }
}

/// Returns the current response status code.
pub fn take_status() -> u16 {
    // SAFETY: single-threaded per worker; read through a raw pointer.
    unsafe { *core::ptr::addr_of!(RESPONSE_STATUS) }
}

/// Drains and returns the response headers for the current request, as the client gets them:
/// with the default `Content-type` when no output sent it already. Names and values are trimmed
/// where they are: PHP sizes them, so they are never held twice.
pub fn take_headers() -> Vec<(String, String)> {
    // SAFETY: single-threaded per worker; replaced through a raw pointer.
    let mut headers = unsafe {
        apply_default_content_type();
        let headers = core::mem::take(&mut *core::ptr::addr_of_mut!(RESPONSE_HEADERS));
        recharge_headers();
        headers
    };
    headers.retain(|(name, value)| is_sent_header(name, value));
    for (name, value) in &mut headers {
        trim_in_place(name);
        trim_in_place(value);
    }
    headers
}

/// Removes a header string's outer whitespace without allocating.
fn trim_in_place(text: &mut String) {
    text.truncate(text.trim_end().len());
    let leading = text.len() - text.trim_start().len();
    text.drain(..leading);
}

/// Whether a client can be sent this header line.
fn is_sent_header(name: &str, value: &str) -> bool {
    value != NO_COLON && !name.trim().is_empty()
}

/// Borrows the response headers a client can be sent, with the outer whitespace of every name and
/// value removed. A copy would be PHP-sized memory outside `memory_limit`.
fn wire_headers(headers: &[(String, String)]) -> impl Iterator<Item = (&str, &str)> + Clone {
    headers
        .iter()
        .filter(|(name, value)| is_sent_header(name, value))
        .map(|(name, value)| (name.trim(), value.trim()))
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
static mut REQ_TIME: f64 = 0.0;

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
        .map_or(0.0, |elapsed| elapsed.as_micros() as f64 / 1e6);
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

/// Returns the raw request body length in bytes, zero when `php://input` has nothing to show.
/// Every reader asks for the length first, so this is where a read is recorded.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_body_len() -> i64 {
    if crate::parse_body::read_input() {
        return 0;
    }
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
    *core::ptr::addr_of!(REQ_TIME) as i64
}

/// Returns the request start time with its microseconds; backs `$_SERVER['REQUEST_TIME_FLOAT']`.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_request_time_float() -> f64 {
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
        let mut processed = crate::uploads::process(
            body,
            &content_type,
            &crate::uploads::Limits::for_post(crate::uploads::max_file_uploads()),
            &mut crate::uploads::spool_to_temp_file,
        );
        for warning in &processed.warnings {
            crate::input::log_startup_warning(warning);
        }
        // The prelude reads the serialized form, so the tree and its charge go now.
        processed.files = Default::default();
        core::ptr::write(slot, Some(processed));
    }
    match &*slot {
        Some(processed) => processed,
        None => unreachable!("the upload cache was just filled"),
    }
}

/// Returns the method and the raw body of the current request.
pub(crate) fn method_and_body() -> (&'static [u8], &'static [u8]) {
    // SAFETY: the request statics are set before the handler runs and replaced after it returned;
    // one handler at a time reads them in every owning process.
    unsafe {
        let method = (*core::ptr::addr_of!(REQ_METHOD)).as_ref().map_or(&b""[..], |method| method.as_bytes());
        (method, &*core::ptr::addr_of!(REQ_BODY))
    }
}

/// Removes the temporary files spooled for the current request and drops its multipart
/// cache. Called when the handler returns and again when the next request is installed;
/// idempotent, and a no-op for a request that carried no upload.
pub(crate) fn release_uploads() {
    crate::parse_body::release();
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

/// Returns the request's whole `$_FILES` array in the format `unserialize()` reads (empty text
/// when no file was registered), with its integer keys, integer `error` / `size` leaves and the
/// bytes of its names.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_files_wire() -> *const c_char {
    uploads().files_wire.as_ptr()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies INI booleans read signs, leading spaces and oversized numbers as php does.
    #[test]
    fn ini_bool_reads_numbers_like_php() {
        for value in ["1", "-1", "+2", " 3", "99999999999999999999", "On", "yes"] {
            assert!(ini_bool(value), "{value:?}");
        }
        for value in ["", "0", "-0", "off", "no", "abc"] {
            assert!(!ini_bool(value), "{value:?}");
        }
    }

    /// Serializes the tests that touch the process-wide request and response state.
    fn exclusive() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Returns every pending header as `headers_list()` reads it through the C ABI.
    fn listed_headers() -> Vec<String> {
        let mut lines = Vec::new();
        let mut len = 0i64;
        loop {
            let line = unsafe { elephc_web_response_header_line(lines.len() as i64, &mut len) };
            if line.is_null() {
                return lines;
            }
            let bytes = unsafe { std::slice::from_raw_parts(line, len as usize) };
            lines.push(String::from_utf8(bytes.to_vec()).unwrap());
        }
    }

    /// Pending headers and the default `Content-type` count toward `memory_limit` while held.
    #[test]
    fn response_header_storage_is_charged_while_held() {
        use elephc_memory_contract::fake;
        let _guard = exclusive();
        reset_response();
        fake::reset();
        let header = format!("X-Long: {}", "a".repeat(1000));
        unsafe { elephc_web_header(header.as_ptr(), header.len(), 1, 0) };
        assert!(fake::live() >= 1000);
        unsafe { elephc_web_header_remove(std::ptr::null(), -1) };
        assert_eq!(fake::live(), list_slot_bytes());
        let charset = std::ffi::CString::new("u".repeat(2000)).unwrap();
        unsafe { elephc_web_default_content_type(c"text/html".as_ptr(), charset.as_ptr()) };
        assert!(fake::live() >= 2000);
        unsafe { elephc_web_default_content_type(c"".as_ptr(), c"".as_ptr()) };
        assert!(fake::live() < 2000);
        reset_response();
    }

    /// Bytes the header list's storage takes now.
    fn list_slot_bytes() -> u64 {
        // SAFETY: the caller holds the exclusive test lock.
        let capacity = unsafe { (*core::ptr::addr_of!(RESPONSE_HEADERS)).capacity() };
        (capacity * HEADER_SLOT) as u64
    }

    /// Appends add to the charge and removals recompute it, so it stays equal to the text and the
    /// slots the list holds; a header without text still pays for its slot, and the next request
    /// starts with nothing charged.
    #[test]
    fn response_header_charge_follows_appends_and_removals() {
        use elephc_memory_contract::fake;
        let _guard = exclusive();
        reset_response();
        fake::reset();
        /// Adds one header line, replacing earlier ones of the same name when asked to.
        fn add(line: &str, replace: i64) {
            unsafe { elephc_web_header(line.as_ptr(), line.len(), replace, 0) }
        }
        for _ in 0..9 {
            add("X-A: 12345", 0);
        }
        assert!(list_slot_bytes() >= 9 * HEADER_SLOT as u64);
        assert_eq!(fake::live(), list_slot_bytes() + 9 * "X-A 12345".len() as u64);
        add("X-A: 1", 1);
        assert_eq!(fake::live(), list_slot_bytes() + "X-A 1".len() as u64);
        add("X-B: 22", 0);
        unsafe { elephc_web_header_remove("x-a".as_ptr(), 3) };
        assert_eq!(fake::live(), list_slot_bytes() + "X-B 22".len() as u64);
        for _ in 0..100 {
            add(":", 0);
        }
        assert!(fake::live() >= 101 * HEADER_SLOT as u64);
        unsafe { elephc_web_default_content_type(c"text/html".as_ptr(), c"utf-8".as_ptr()) };
        let mut len = 0i64;
        assert!(!unsafe { elephc_web_response_header_line(0, &mut len) }.is_null());
        reset_response();
        assert_eq!(fake::live(), 0);
    }

    /// The line `headers_list()` reads stays charged while the buffer holds it, and reading past
    /// the last header frees both.
    #[test]
    fn header_line_buffer_is_charged_until_the_list_ends() {
        let _guard = exclusive();
        reset_response();
        let header = format!("X-Long: {}", "a".repeat(1000));
        unsafe { elephc_web_header(header.as_ptr(), header.len(), 1, 0) };
        elephc_memory_contract::fake::reset();
        let mut len = 0i64;
        assert!(!unsafe { elephc_web_response_header_line(0, &mut len) }.is_null());
        assert!(elephc_memory_contract::fake::live() >= len as u64);
        assert!(unsafe { elephc_web_response_header_line(1, &mut len) }.is_null());
        assert_eq!(elephc_memory_contract::fake::live(), 0);
        reset_response();
    }

    /// `header_remove()` drops one name without case, or everything, keeps the status, and
    /// reports a colon or an already sent head without touching the list.
    #[test]
    fn header_remove_edits_the_list_headers_list_reads() {
        let _state = exclusive();
        /// Adds one header line, keeping earlier ones of the same name.
        fn add(line: &str) {
            unsafe { elephc_web_header(line.as_ptr(), line.len(), 0, 0) }
        }
        /// Removes the headers of one name and returns the bridge status.
        fn remove(name: &str) -> i64 {
            unsafe { elephc_web_header_remove(name.as_ptr(), name.len() as i64) }
        }
        reset_response();
        assert!(listed_headers().is_empty());
        add("Location: /next");
        add("X-A: 1");
        add("X-A: 2");
        add("X-Ab: 3");
        add("X-Raw:4 \t");
        add("X-Wide:   5");
        assert_eq!(
            listed_headers(),
            ["Location: /next", "X-A: 1", "X-A: 2", "X-Ab: 3", "X-Raw:4", "X-Wide:   5"]
        );
        let held = unsafe { &*core::ptr::addr_of!(RESPONSE_HEADERS) };
        let wire: Vec<_> = wire_headers(held).collect();
        assert_eq!(wire[4..], [("X-Raw", "4"), ("X-Wide", "5")]);
        assert_eq!(wire[0].1.as_ptr(), held[0].1.trim().as_ptr(), "headers are lent, not copied");
        assert_eq!(remove("X-Raw"), HEADER_REMOVE_OK);
        assert_eq!(remove("X-Wide"), HEADER_REMOVE_OK);
        assert_eq!(remove("X-A: 1"), HEADER_REMOVE_COLON);
        assert_eq!(remove(""), HEADER_REMOVE_OK);
        assert_eq!(remove("X-Missing"), HEADER_REMOVE_OK);
        assert_eq!(listed_headers().len(), 4);
        assert_eq!(remove("x-a \r\n\u{b}"), HEADER_REMOVE_OK);
        assert_eq!(listed_headers(), ["Location: /next", "X-Ab: 3"]);
        assert_eq!(remove("location"), HEADER_REMOVE_OK);
        unsafe {
            core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_COMMITTED), true);
            assert_eq!(remove("X-Ab"), HEADER_REMOVE_SENT);
            assert_eq!(elephc_web_header_remove(core::ptr::null(), -1), HEADER_REMOVE_SENT);
            core::ptr::write(core::ptr::addr_of_mut!(RESPONSE_COMMITTED), false);
            assert_eq!(listed_headers(), ["X-Ab: 3"]);
            assert_eq!(elephc_web_header_remove(core::ptr::null(), -1), HEADER_REMOVE_OK);
        }
        assert!(listed_headers().is_empty());
        assert_eq!(take_status(), 302);
        reset_response();
    }

    /// An exit in flight is not an uncaught exception: the catch-all keeps the status the script
    /// set, clears the flag, and a later real failure is a 500 again.
    #[test]
    fn exit_keeps_the_status_and_a_later_failure_is_a_500() {
        let _state = exclusive();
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

    /// Verifies set_request round-trips through the C-ABI getters.
    #[test]
    fn request_getters_round_trip() {
        let _state = exclusive();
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
            assert_eq!(elephc_web_request_time_float() as i64, elephc_web_request_time());
        }
    }

    /// Opens a response as the prelude does, for PHP 8.5.0 with the default ini values.
    fn start_response(mimetype: &str, charset: &str) {
        reset_response();
        let [version, expose, mimetype, charset] =
            ["8.5.0", "1", mimetype, charset].map(|text| cstring(text.as_bytes()));
        unsafe {
            elephc_web_response_start(version.as_ptr(), expose.as_ptr(), mimetype.as_ptr(), charset.as_ptr())
        }
    }

    /// The default Content-Type is only added when the head leaves, only without an explicit one,
    /// and takes the charset of a `text/` type alone; `X-Powered-By` opens the list.
    #[test]
    fn default_headers_follow_sapi_rules() {
        let _state = exclusive();
        for (mimetype, charset, sent) in [
            ("text/html", "UTF-8", Some("text/html; charset=UTF-8")),
            ("TEXT/plain", "latin1", Some("TEXT/plain; charset=latin1")),
            ("text/html", "", Some("text/html")),
            ("application/json", "UTF-8", Some("application/json")),
            ("", "UTF-8", None),
        ] {
            start_response(mimetype, charset);
            assert_eq!(listed_headers(), ["X-Powered-By: PHP/8.5.0"]);
            unsafe { apply_default_content_type() };
            let expected: Vec<String> = ["X-Powered-By: PHP/8.5.0".to_string()].into_iter()
                .chain(sent.map(|value| format!("Content-type: {value}"))).collect();
            assert_eq!(listed_headers(), expected);
        }
        // Any explicit Content-Type retires the default, even once removed.
        for line in ["content-type: image/png", "Content-Type:"] {
            start_response("text/html", "UTF-8");
            unsafe {
                elephc_web_header(line.as_ptr(), line.len(), 1, 0);
                elephc_web_header_remove(core::ptr::null(), -1);
            }
            assert!(take_headers().is_empty(), "{line}");
        }
        // A default changed while the script runs is the one sent, and `expose_php` is a boolean.
        for (expose, sent) in [("0", false), ("Off", false), ("", false), ("On", true), ("yes", true), ("2", true)] {
            assert_eq!(ini_bool(expose), sent, "{expose}");
        }
        let (mimetype, charset) = (cstring(b"text/plain"), cstring(b"latin1"));
        start_response("text/html", "UTF-8");
        unsafe {
            elephc_web_default_content_type(mimetype.as_ptr(), charset.as_ptr());
            apply_default_content_type();
        }
        assert_eq!(listed_headers()[1], "Content-type: text/plain; charset=latin1");
        // `flush()` commits the default of that moment, also when the response stays buffered.
        start_response("text/html", "UTF-8");
        unsafe {
            elephc_web_flush();
            elephc_web_default_content_type(mimetype.as_ptr(), charset.as_ptr());
        }
        assert_eq!(listed_headers()[1], "Content-type: text/html; charset=UTF-8");
        assert_eq!(take_headers().len(), 2);
        // Removing a Content-Type nobody set leaves the default in place.
        start_response("text/html", "UTF-8");
        unsafe { elephc_web_header_remove(core::ptr::null(), -1) };
        assert_eq!(take_headers(), [("Content-type".into(), "text/html; charset=UTF-8".into())]);
        reset_response();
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
        let _state = exclusive();
        unsafe {
            *core::ptr::addr_of_mut!(REQ_METHOD) = None;
            reset_response();
            assert_eq!(take_status(), 200); // default

            // http_response_code: set returns previous; 0 reads.
            reset_response();
            assert_eq!(elephc_web_set_status(404), 200);
            assert_eq!(elephc_web_set_status(0), 404);

            // Regular header, default replace=true → same-name (case-insensitive) replaced.
            reset_response();
            let a = b"X-Foo: a";
            elephc_web_header(a.as_ptr(), a.len(), 1, 0);
            let b = b"x-foo: b";
            elephc_web_header(b.as_ptr(), b.len(), 1, 0);
            assert_eq!(take_headers(), vec![("x-foo".to_string(), "b".to_string())]);

            // replace=false → append duplicates.
            reset_response();
            let c = b"X: 1";
            elephc_web_header(c.as_ptr(), c.len(), 0, 0);
            let d = b"X: 2";
            elephc_web_header(d.as_ptr(), d.len(), 0, 0);
            assert_eq!(
                take_headers(),
                vec![("X".into(), "1".into()), ("X".into(), "2".into())]
            );

            // Value keeps later colons; Location implies 302.
            reset_response();
            let l = b"Location: http://h/p:8080/x";
            elephc_web_header(l.as_ptr(), l.len(), 1, 0);
            assert_eq!(take_status(), 302);
            assert_eq!(
                take_headers(),
                vec![("Location".into(), "http://h/p:8080/x".into())]
            );

            // A state-changing method is redirected with a 303, unless HTTP/1.0 carries it.
            for (method, protocol, status) in [
                ("POST", "HTTP/1.1", 303),
                ("delete", "HTTP/2.0", 303),
                ("HEAD", "HTTP/1.1", 302),
                ("GET", "HTTP/1.1", 302),
                ("POST", "HTTP/1.0", 302),
            ] {
                reset_response();
                *core::ptr::addr_of_mut!(REQ_METHOD) = Some(cstring(method.as_bytes()));
                *core::ptr::addr_of_mut!(REQ_PROTOCOL) = Some(cstring(protocol.as_bytes()));
                elephc_web_header(l.as_ptr(), l.len(), 1, 0);
                assert_eq!(take_status(), status, "{method} {protocol}");
            }

            // HTTP status line sets status, adds no header.
            reset_response();
            let h = b"HTTP/1.1 404 Not Found";
            elephc_web_header(h.as_ptr(), h.len(), 1, 0);
            assert_eq!(take_status(), 404);
            assert!(take_headers().is_empty());

            // "Status:" sets status, adds no header.
            reset_response();
            let s = b"Status: 503 Unavailable";
            elephc_web_header(s.as_ptr(), s.len(), 1, 0);
            assert_eq!(take_status(), 503);
            assert!(take_headers().is_empty());

            // 3rd arg forces status (Location does not override an explicit code).
            reset_response();
            let r = b"Location: /perm";
            elephc_web_header(r.as_ptr(), r.len(), 1, 301);
            assert_eq!(take_status(), 301);

            // An `HTTP/` line ignores the explicit code; without a number it means 200.
            for (line, status) in [("http/1.1 204", 204), ("HTTP/1.0  410 Gone", 410), ("HTTP/1.1", 200)] {
                reset_response();
                elephc_web_set_status(500);
                elephc_web_header(line.as_ptr(), line.len(), 1, 418);
                assert_eq!(take_status(), status, "{line}");
            }

            // `WWW-Authenticate` asks for a login unless an explicit code says otherwise.
            let auth = b"WWW-Authenticate: Basic";
            for (code, status) in [(0, 401), (407, 407)] {
                reset_response();
                elephc_web_header(auth.as_ptr(), auth.len(), 1, code);
                assert_eq!(take_status(), status);
            }

            // A line without a colon is listed, and never sent.
            reset_response();
            let bare = b"X-Bare";
            elephc_web_header(bare.as_ptr(), bare.len(), 1, 202);
            assert_eq!(listed_headers(), ["X-Bare"]);
            assert_eq!(take_status(), 202);
            assert!(take_headers().is_empty());

            // Location does NOT downgrade an already-3xx status to 302.
            reset_response();
            elephc_web_set_status(303);
            let r2 = b"Location: /x";
            elephc_web_header(r2.as_ptr(), r2.len(), 1, 0);
            assert_eq!(take_status(), 303);
        }
    }
}
