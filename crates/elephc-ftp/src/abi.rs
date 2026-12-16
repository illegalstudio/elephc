//! Purpose:
//! The stable, panic-free C ABI of the `elephc_ftp` bridge: the session registry,
//! one entry point per FTP operation or transfer step, and the thread-local
//! buffers that carry byte strings, lists and warnings back to PHP.
//!
//! Called from:
//! - Compiled PHP programs through the `extern "elephc_ftp"` declarations of the
//!   compiler's ftp prelude (`src/ftp_prelude`).
//!
//! Key details:
//! - Handles are positive integers; `0` is never valid and an unknown handle
//!   fails closed with the operation's failure value.
//! - Strings cross with an explicit byte length, so NUL bytes survive. Returned
//!   bytes live in a thread-local buffer until the next call on the same thread;
//!   the prelude copies them out immediately with `elephc_ftp_out_ptr()`.
//! - The registry lock is never held across network I/O: an entry point clones
//!   the session's `Arc` and locks only that session.
//! - Warnings php-src would raise from inside `ftp.c` are queued per thread and
//!   drained by the prelude, which raises them under the PHP function's name.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use crate::monitoring;
use crate::session::Session;
use crate::transfer::{ListKind, NbReadStep, NbWriteStep, ReadStep};

thread_local! {
    /// The byte string returned by the last call on this thread.
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// The list returned by the last listing or raw command on this thread.
    static LIST: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
    /// Warnings waiting for the prelude to raise them.
    static WARNINGS: RefCell<VecDeque<Vec<u8>>> = const { RefCell::new(VecDeque::new()) };
}

/// Next handle to hand out; handles are never reused within a process.
static NEXT_HANDLE: AtomicI64 = AtomicI64::new(1);

/// Returns the process-wide session table.
fn registry() -> &'static Mutex<HashMap<i64, Arc<Mutex<Session>>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<i64, Arc<Mutex<Session>>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Locks `mutex`, recovering the data from a poisoned lock.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `body`, returning `fallback` instead of unwinding across the C ABI.
fn guard<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

/// Appends `warnings` to this thread's pending queue.
fn queue_warnings(warnings: &mut Vec<Vec<u8>>) {
    if warnings.is_empty() {
        return;
    }
    WARNINGS.with(|queue| queue.borrow_mut().extend(warnings.drain(..)));
}

/// Stores `bytes` as this thread's returned byte string and returns its length.
fn set_out(bytes: &[u8]) -> i64 {
    OUT.with(|out| {
        let mut out = out.borrow_mut();
        out.clear();
        out.extend_from_slice(bytes);
        out.len() as i64
    })
}

/// Runs `body` on the session behind `handle`, then queues its warnings.
///
/// Returns `fallback` for an unknown handle or a panic.
fn with_session<T: Copy>(handle: i64, fallback: T, body: impl FnOnce(&mut Session) -> T) -> T {
    guard(fallback, || {
        let session = lock(registry()).get(&handle).cloned();
        let Some(session) = session else {
            return fallback;
        };
        let mut session = lock(&session);
        let result = body(&mut session);
        queue_warnings(&mut session.warnings);
        result
    })
}

/// Borrows `len` bytes at `pointer` as a slice; null or a negative length is empty.
///
/// # Safety
///
/// `pointer` must be null or valid for `len` bytes for the duration of the call.
unsafe fn bytes<'a>(pointer: *const c_char, len: i64) -> &'a [u8] {
    if pointer.is_null() || len <= 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), len as usize) }
}

/// Opens a control connection and reads the greeting: `ftp_connect()` /
/// `ftp_ssl_connect()`.
///
/// Returns a session handle, or `0` on failure with any warning queued.
/// `ssl` non-zero makes the later login negotiate TLS first. `php_version` is
/// the `PHP_VERSION_ID` of the program's profile.
///
/// # Safety
///
/// `host` must be valid for `host_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_connect(
    host: *const c_char,
    host_len: i64,
    port: i64,
    timeout: i64,
    ssl: i64,
    php_version: i64,
) -> i64 {
    let host = unsafe { bytes(host, host_len) };
    guard(0, || {
        let mut warnings = Vec::new();
        let session = monitoring::operation(|| {
            Session::open(host, port, timeout, ssl != 0, php_version, &mut warnings)
        });
        queue_warnings(&mut warnings);
        let Some(session) = session else {
            return 0;
        };
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        lock(registry()).insert(handle, Arc::new(Mutex::new(session)));
        handle
    })
}

/// Closes both connections of `handle` and forgets it: php-src's `ftp_close()`.
///
/// Unknown handles are ignored, so a double close is harmless.
#[no_mangle]
pub extern "C" fn elephc_ftp_close(handle: i64) {
    guard((), || {
        let session = lock(registry()).remove(&handle);
        let Some(session) = session else {
            return;
        };
        let mut session = lock(&session);
        monitoring::wait(|| session.close());
        queue_warnings(&mut session.warnings);
    })
}

/// Sends `QUIT`; returns `1` when the server answered `221`.
#[no_mangle]
pub extern "C" fn elephc_ftp_quit(handle: i64) -> i64 {
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.quit()) as i64
    })
}

/// Logs in; returns `1` on success.
///
/// # Safety
///
/// `user` and `pass` must be valid for their stated lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_login(
    handle: i64,
    user: *const c_char,
    user_len: i64,
    pass: *const c_char,
    pass_len: i64,
) -> i64 {
    let user = unsafe { bytes(user, user_len) };
    let pass = unsafe { bytes(pass, pass_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.login(user, pass)) as i64
    })
}

/// Returns the length of the working directory left in the output buffer, or `-1`.
#[no_mangle]
pub extern "C" fn elephc_ftp_pwd(handle: i64) -> i64 {
    with_session(handle, -1, |session| {
        match monitoring::operation(|| session.pwd()) {
            Some(pwd) => set_out(&pwd),
            None => -1,
        }
    })
}

/// Changes to the parent directory; returns `1` on success.
#[no_mangle]
pub extern "C" fn elephc_ftp_cdup(handle: i64) -> i64 {
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.cdup()) as i64
    })
}

/// Changes the working directory; returns `1` on success.
///
/// # Safety
///
/// `dir` must be valid for `dir_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_chdir(handle: i64, dir: *const c_char, dir_len: i64) -> i64 {
    let dir = unsafe { bytes(dir, dir_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.chdir(dir)) as i64
    })
}

/// Runs `SITE EXEC`; returns `1` on success.
///
/// # Safety
///
/// `cmd` must be valid for `cmd_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_exec(handle: i64, cmd: *const c_char, cmd_len: i64) -> i64 {
    let cmd = unsafe { bytes(cmd, cmd_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.exec(cmd)) as i64
    })
}

/// Sends a raw command and stores its reply lines in the list buffer.
///
/// Returns the line count, or `-1` for PHP's `null` (the command was not sent).
///
/// # Safety
///
/// `cmd` must be valid for `cmd_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_raw(handle: i64, cmd: *const c_char, cmd_len: i64) -> i64 {
    let cmd = unsafe { bytes(cmd, cmd_len) };
    with_session(handle, -1, |session| {
        match monitoring::operation(|| session.raw(cmd)) {
            Some(lines) => {
                let count = lines.len() as i64;
                LIST.with(|list| *list.borrow_mut() = lines);
                count
            }
            None => -1,
        }
    })
}

/// Creates a directory; returns the length of the created path left in the
/// output buffer, or `-1`.
///
/// # Safety
///
/// `dir` must be valid for `dir_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_mkdir(handle: i64, dir: *const c_char, dir_len: i64) -> i64 {
    let dir = unsafe { bytes(dir, dir_len) };
    with_session(handle, -1, |session| {
        match monitoring::operation(|| session.mkdir(dir)) {
            Some(created) => set_out(&created),
            None => -1,
        }
    })
}

/// Removes a directory; returns `1` on success.
///
/// # Safety
///
/// `dir` must be valid for `dir_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_rmdir(handle: i64, dir: *const c_char, dir_len: i64) -> i64 {
    let dir = unsafe { bytes(dir, dir_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.rmdir(dir)) as i64
    })
}

/// Runs `SITE CHMOD`; returns `1` on success.
///
/// # Safety
///
/// `filename` must be valid for `filename_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_chmod(
    handle: i64,
    mode: i64,
    filename: *const c_char,
    filename_len: i64,
) -> i64 {
    let filename = unsafe { bytes(filename, filename_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.chmod(mode, filename)) as i64
    })
}

/// Runs `ALLO`.
///
/// Bit 0 of the result is the success flag. Bit 1 is set when the server
/// replied, in which case the reply text is in the output buffer.
#[no_mangle]
pub extern "C" fn elephc_ftp_alloc(handle: i64, size: i64) -> i64 {
    with_session(handle, 0, |session| {
        let (allocated, response) = monitoring::operation(|| session.alloc(size));
        let mut result = allocated as i64;
        if let Some(response) = response {
            set_out(&response);
            result |= 2;
        }
        result
    })
}

/// Runs a directory listing and stores its lines in the list buffer.
///
/// `kind` is `0` for `NLST`, `1` for `LIST`, `2` for `LIST -R`, `3` for `MLSD`.
/// Returns the line count, or `-1` for PHP's `false`.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_list(
    handle: i64,
    kind: i64,
    path: *const c_char,
    path_len: i64,
) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    let kind = match kind {
        0 => ListKind::Names,
        1 => ListKind::Long,
        2 => ListKind::LongRecursive,
        3 => ListKind::Machine,
        _ => return -1,
    };
    with_session(handle, -1, |session| {
        match monitoring::operation(|| session.list(kind, path)) {
            Some(lines) => {
                let count = lines.len() as i64;
                LIST.with(|list| *list.borrow_mut() = lines);
                count
            }
            None => -1,
        }
    })
}

/// Copies list item `index` into the output buffer; returns its length or `-1`.
#[no_mangle]
pub extern "C" fn elephc_ftp_list_item(index: i64) -> i64 {
    guard(-1, || {
        LIST.with(|list| {
            let list = list.borrow();
            if index < 0 {
                return -1;
            }
            match list.get(index as usize) {
                Some(item) => set_out(item),
                None => -1,
            }
        })
    })
}

/// Returns the length of the system type left in the output buffer, or `-1`.
#[no_mangle]
pub extern "C" fn elephc_ftp_systype(handle: i64) -> i64 {
    with_session(handle, -1, |session| {
        match monitoring::operation(|| session.syst()) {
            Some(syst) => set_out(&syst),
            None => -1,
        }
    })
}

/// Turns passive mode on or off; returns `1` on success.
#[no_mangle]
pub extern "C" fn elephc_ftp_pasv(handle: i64, enable: i64) -> i64 {
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.set_pasv(enable != 0)) as i64
    })
}

/// Returns the size of a remote file, or `-1`.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_size(handle: i64, path: *const c_char, path_len: i64) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    with_session(handle, -1, |session| {
        monitoring::operation(|| session.size(path))
    })
}

/// Returns the modification time of a remote file, or `-1`.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_mdtm(handle: i64, path: *const c_char, path_len: i64) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    with_session(handle, -1, |session| {
        monitoring::operation(|| session.mdtm(path))
    })
}

/// Renames a remote file; returns `1` on success.
///
/// # Safety
///
/// `source` and `destination` must be valid for their stated lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_rename(
    handle: i64,
    source: *const c_char,
    source_len: i64,
    destination: *const c_char,
    destination_len: i64,
) -> i64 {
    let source = unsafe { bytes(source, source_len) };
    let destination = unsafe { bytes(destination, destination_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.rename(source, destination)) as i64
    })
}

/// Deletes a remote file; returns `1` on success.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_delete(handle: i64, path: *const c_char, path_len: i64) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.delete(path)) as i64
    })
}

/// Runs a `SITE` command; returns `1` on a `2xx` reply.
///
/// # Safety
///
/// `cmd` must be valid for `cmd_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_site(handle: i64, cmd: *const c_char, cmd_len: i64) -> i64 {
    let cmd = unsafe { bytes(cmd, cmd_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.site(cmd)) as i64
    })
}

/// Reads one piece of session state.
///
/// `field` is `0` for `in_use`, `1` for `nb`, `2` for `FTP_TIMEOUT_SEC`, `3` for
/// `FTP_AUTOSEEK`, `4` for `FTP_USEPASVADDRESS`, `5` for the transfer type the
/// server last accepted (`FTP_ASCII`, `FTP_BINARY`, or `0` before any transfer).
/// Unknown handles and fields read as `0`.
#[no_mangle]
pub extern "C" fn elephc_ftp_state(handle: i64, field: i64) -> i64 {
    with_session(handle, 0, |session| match field {
        0 => session.in_use as i64,
        1 => session.nb as i64,
        2 => session.timeout_sec,
        3 => session.autoseek as i64,
        4 => session.usepasvaddress as i64,
        5 => session.transfer_type,
        _ => 0,
    })
}

/// Writes one session option.
///
/// `field` is `2` for `FTP_TIMEOUT_SEC`, `3` for `FTP_AUTOSEEK`, `4` for
/// `FTP_USEPASVADDRESS`; the prelude validated `value` already.
#[no_mangle]
pub extern "C" fn elephc_ftp_set_option(handle: i64, field: i64, value: i64) {
    with_session(handle, (), |session| match field {
        2 => session.timeout_sec = value,
        3 => session.autoseek = value != 0,
        4 => session.usepasvaddress = value != 0,
        _ => {}
    })
}

/// Copies the last reply text into the output buffer and returns its length.
///
/// This is php-src's `ftp->inbuf`, the text of the warning a failed call raises.
#[no_mangle]
pub extern "C" fn elephc_ftp_response(handle: i64) -> i64 {
    with_session(handle, 0, |session| set_out(session.response()))
}

/// Starts a blocking download; returns `1` once the data connection is open.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_get_open(
    handle: i64,
    path: *const c_char,
    path_len: i64,
    transfer_type: i64,
    resumepos: i64,
) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.get_open(path, transfer_type, resumepos)) as i64
    })
}

/// Reads one chunk of a blocking download into the output buffer.
///
/// `mode` is `0` for a binary transfer, `1` for the ASCII translation of PHP up
/// to 8.5, `2` for PHP 8.6's. Returns the chunk length (`0` is a valid, empty
/// chunk), `-1` at the end of the data, or `-2` on failure after bailing the
/// transfer out. At the end the output buffer holds any byte the translation
/// still owes the stream; `elephc_ftp_out_len()` reports its length.
#[no_mangle]
pub extern "C" fn elephc_ftp_get_read(handle: i64, mode: i64) -> i64 {
    with_session(handle, -2, |session| {
        let mut chunk = Vec::new();
        match monitoring::wait(|| session.get_read(mode, &mut chunk)) {
            ReadStep::Chunk => set_out(&chunk),
            ReadStep::End => {
                set_out(&chunk);
                -1
            }
            ReadStep::Failed => -2,
        }
    })
}

/// Finishes a blocking download; returns `1` when the server confirmed it.
#[no_mangle]
pub extern "C" fn elephc_ftp_get_close(handle: i64) -> i64 {
    with_session(handle, 0, |session| {
        monitoring::wait(|| session.get_close()) as i64
    })
}

/// Abandons a blocking transfer: closes the data connection and clears `in_use`.
#[no_mangle]
pub extern "C" fn elephc_ftp_transfer_bail(handle: i64) {
    with_session(handle, (), |session| {
        monitoring::wait(|| session.transfer_bail());
    })
}

/// Starts a blocking upload (`append` non-zero selects `APPE`); returns `1` once
/// the data connection is open.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_put_open(
    handle: i64,
    append: i64,
    path: *const c_char,
    path_len: i64,
    transfer_type: i64,
    startpos: i64,
) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.put_open(append != 0, path, transfer_type, startpos))
            as i64
    })
}

/// Sends `data_len` bytes on the data connection; returns `1` on success.
///
/// # Safety
///
/// `data` must be valid for `data_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_data_send(
    handle: i64,
    data: *const c_char,
    data_len: i64,
) -> i64 {
    let data = unsafe { bytes(data, data_len) };
    with_session(handle, 0, |session| {
        monitoring::wait(|| session.data_send(data)) as i64
    })
}

/// Finishes a blocking upload; returns `1` when the server confirmed it.
#[no_mangle]
pub extern "C" fn elephc_ftp_put_close(handle: i64) -> i64 {
    with_session(handle, 0, |session| {
        monitoring::wait(|| session.put_close()) as i64
    })
}

/// Starts a non-blocking download; returns `1` once the data connection is open.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_nb_get_open(
    handle: i64,
    path: *const c_char,
    path_len: i64,
    transfer_type: i64,
    resumepos: i64,
) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.nb_get_open(path, transfer_type, resumepos)) as i64
    })
}

/// Runs one non-blocking download step.
///
/// Returns `0` busy, `1` not ready, `2` data, `3` end of data, `4` failed. For
/// `2` and `3` the bytes to write are in the output buffer, whose length
/// `elephc_ftp_out_len()` reports.
#[no_mangle]
pub extern "C" fn elephc_ftp_nb_read_step(handle: i64) -> i64 {
    with_session(handle, 4, |session| {
        let mut chunk = Vec::new();
        let step = monitoring::wait(|| session.nb_read_step(&mut chunk));
        set_out(&chunk);
        match step {
            NbReadStep::Busy => 0,
            NbReadStep::NotReady => 1,
            NbReadStep::Data => 2,
            NbReadStep::End => 3,
            NbReadStep::Failed => 4,
        }
    })
}

/// Completes a data step; returns PHP's `FTP_MOREDATA`, or `FTP_FAILED` when
/// `written` is zero.
#[no_mangle]
pub extern "C" fn elephc_ftp_nb_read_commit(handle: i64, written: i64) -> i64 {
    with_session(handle, 0, |session| {
        monitoring::wait(|| session.nb_read_commit(written != 0))
    })
}

/// Completes an end-of-data step; returns PHP's `FTP_FINISHED` or `FTP_FAILED`.
#[no_mangle]
pub extern "C" fn elephc_ftp_nb_read_finish(handle: i64) -> i64 {
    with_session(handle, 0, |session| {
        monitoring::wait(|| session.nb_read_finish())
    })
}

/// Starts a non-blocking upload; returns `1` once the data connection is open.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_nb_put_open(
    handle: i64,
    path: *const c_char,
    path_len: i64,
    transfer_type: i64,
    startpos: i64,
) -> i64 {
    let path = unsafe { bytes(path, path_len) };
    with_session(handle, 0, |session| {
        monitoring::operation(|| session.nb_put_open(path, transfer_type, startpos)) as i64
    })
}

/// Enters one non-blocking upload step.
///
/// Returns `0` busy, `1` not ready, `2` ready to send one buffer, `3` failed.
#[no_mangle]
pub extern "C" fn elephc_ftp_nb_write_begin(handle: i64) -> i64 {
    with_session(handle, 3, |session| {
        match monitoring::wait(|| session.nb_write_begin()) {
            NbWriteStep::Busy => 0,
            NbWriteStep::NotReady => 1,
            NbWriteStep::Ready => 2,
            NbWriteStep::Failed => 3,
        }
    })
}

/// Leaves one non-blocking upload step; returns PHP's `FTP_MOREDATA`,
/// `FTP_FINISHED` or `FTP_FAILED`.
#[no_mangle]
pub extern "C" fn elephc_ftp_nb_write_end(handle: i64, sent: i64, end_of_stream: i64) -> i64 {
    with_session(handle, 0, |session| {
        monitoring::wait(|| session.nb_write_end(sent != 0, end_of_stream != 0))
    })
}

/// Removes the local file at `path` without raising anything: php-src's
/// `VCWD_UNLINK` after a failed download.
///
/// The path is used as a file system path exactly as given, so a stream wrapper
/// URL names no file and is left alone, as in PHP.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_unlink(path: *const c_char, path_len: i64) {
    let path = unsafe { bytes(path, path_len) };
    guard((), || crate::local::remove(path))
}

/// Explains why the local file at `path` does not open: stores the C library's
/// message for the failure in the output buffer and returns its length, or `-1`
/// when the bridge finds no reason.
///
/// php-src's "Failed to open stream" warning ends with `strerror(errno)`. Mode
/// 0 reads an existing file, 1 permits creation, and 2 updates an existing file.
///
/// # Safety
///
/// `path` must be valid for `path_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_ftp_open_error(
    path: *const c_char,
    path_len: i64,
    mode: i64,
) -> i64 {
    use crate::local::OpenMode;

    let mode = match mode {
        0 => OpenMode::Read,
        1 => OpenMode::Create,
        2 => OpenMode::Update,
        _ => return -1,
    };
    let path = unsafe { bytes(path, path_len) };
    guard(-1, || match crate::local::open_failure(path, mode) {
        Some(code) => set_out(&crate::net::strerror(code)),
        None => -1,
    })
}

/// Returns the address of this thread's output buffer.
///
/// Valid until the next bridge call on the same thread; never null.
#[no_mangle]
pub extern "C" fn elephc_ftp_out_ptr() -> *const u8 {
    OUT.with(|out| out.borrow().as_ptr())
}

/// Returns the length of this thread's output buffer.
#[no_mangle]
pub extern "C" fn elephc_ftp_out_len() -> i64 {
    OUT.with(|out| out.borrow().len() as i64)
}

/// Moves the oldest pending warning into the output buffer.
///
/// Returns its length, or `-1` when no warning is pending.
#[no_mangle]
pub extern "C" fn elephc_ftp_warning_next() -> i64 {
    guard(-1, || {
        let next = WARNINGS.with(|queue| queue.borrow_mut().pop_front());
        match next {
            Some(message) => set_out(&message),
            None => -1,
        }
    })
}

/// Discards every pending warning on this thread.
#[no_mangle]
pub extern "C" fn elephc_ftp_warnings_clear() {
    guard((), || WARNINGS.with(|queue| queue.borrow_mut().clear()))
}
