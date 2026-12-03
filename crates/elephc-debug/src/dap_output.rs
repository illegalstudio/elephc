//! Purpose:
//! Captures the debuggee's stdout/stderr while a DAP session is active and
//! forwards each chunk as a DAP `output` event.
//!
//! Called from:
//! - `Debugger::attach_dap()` when a launch or attach DAP channel is established.
//!
//! Key details:
//! - The pipe write ends replace fd 1/2; the saved descriptors are restored when
//!   the session ends so a detached program keeps its original terminal output.
//! - Each stream has its own pipe and thread, preserving DAP `stdout`/`stderr`
//!   categories. The DAP writer itself is shared and sequence-numbered by
//!   `DapConnection`.
//! - A split UTF-8 sequence is buffered until the next read instead of becoming
//!   replacement characters, and pump threads stop on a flag so a descendant
//!   that inherited fd 1/2 cannot make session teardown join forever.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use super::dap::DapOutputHandle;

/// Keeps the debuggee's stdout/stderr redirected to DAP output for one session.
pub(crate) struct DapOutputPump {
    original_stdout: Option<OwnedFd>,
    original_stderr: Option<OwnedFd>,
    threads: Vec<(JoinHandle<()>, Arc<AtomicBool>)>,
}

impl DapOutputPump {
    /// Redirects fd 1/2 to pipes and starts one forwarding thread per stream.
    pub(crate) fn install(handle: DapOutputHandle) -> io::Result<Self> {
        let original_stdout = duplicate(1)?;
        let original_stderr = duplicate(2)?;
        let (stdout_read, stdout_write) = pipe()?;
        let (stderr_read, stderr_write) = pipe()?;
        if unsafe { libc::dup2(stdout_write.as_raw_fd(), 1) } < 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::dup2(stderr_write.as_raw_fd(), 2) } < 0 {
            unsafe {
                libc::dup2(original_stdout.as_raw_fd(), 1);
            }
            return Err(io::Error::last_os_error());
        }
        drop(stdout_write);
        drop(stderr_write);
        let stdout_stop = Arc::new(AtomicBool::new(false));
        let stderr_stop = Arc::new(AtomicBool::new(false));
        let threads = vec![
            (
                spawn_pump(
                    stdout_read.into_raw_fd(),
                    "stdout",
                    handle.clone(),
                    Arc::clone(&stdout_stop),
                ),
                stdout_stop,
            ),
            (
                spawn_pump(stderr_read.into_raw_fd(), "stderr", handle, stderr_stop.clone()),
                stderr_stop,
            ),
        ];
        Ok(Self {
            original_stdout: Some(original_stdout),
            original_stderr: Some(original_stderr),
            threads,
        })
    }

    /// Restores the saved stdout/stderr and stops the pump threads.
    fn restore(&mut self) {
        if let Some(fd) = self.original_stdout.take() {
            unsafe {
                libc::dup2(fd.as_raw_fd(), 1);
            }
        }
        if let Some(fd) = self.original_stderr.take() {
            unsafe {
                libc::dup2(fd.as_raw_fd(), 2);
            }
        }
        for (_, stop) in &self.threads {
            stop.store(true, Ordering::Release);
        }
        for (thread, _) in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

impl Drop for DapOutputPump {
    /// Restores the descriptors even when the session is torn down by unwinding.
    fn drop(&mut self) {
        self.restore();
    }
}

/// Duplicates one descriptor with close-on-exec set for later restoration.
fn duplicate(fd: RawFd) -> io::Result<OwnedFd> {
    let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if duplicate < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(duplicate) })
}

/// Creates one close-on-exec pipe with owned read/write ends.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    for fd in fds {
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            let error = io::Error::last_os_error();
            unsafe {
                libc::close(fds[0]);
                libc::close(fds[1]);
            }
            return Err(error);
        }
    }
    Ok(unsafe {
        (
            OwnedFd::from_raw_fd(fds[0]),
            OwnedFd::from_raw_fd(fds[1]),
        )
    })
}

/// Reads one pipe until EOF or the stop flag and emits decoded chunks.
fn spawn_pump(
    fd: RawFd,
    category: &'static str,
    handle: DapOutputHandle,
    stop: Arc<AtomicBool>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut file = unsafe { File::from_raw_fd(fd) };
        let mut buffer = [0u8; 4096];
        let mut pending = Vec::new();
        loop {
            let mut pollfd = libc::pollfd {
                fd: file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pollfd, 1, 100) };
            if ready < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if ready == 0 {
                // `restore` sets the flag after closing our write ends. Drain
                // anything already in the pipe, then stop without waiting for a
                // descendant that still holds fd 1/2 open.
                if stop.load(Ordering::Acquire) {
                    break;
                }
                continue;
            }
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    pending.extend_from_slice(&buffer[..read]);
                    if !emit_utf8(&mut pending, false, |text| {
                        handle.output(category, text).is_ok()
                    }) {
                        break;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = emit_utf8(&mut pending, true, |text| handle.output(category, text).is_ok());
    })
}

/// Emits the valid UTF-8 prefix of `pending`, retaining an incomplete tail.
///
/// Returns `false` when the consumer rejects the chunk. At end of stream, an
/// incomplete or invalid tail is emitted lossily instead of being dropped.
fn emit_utf8(
    pending: &mut Vec<u8>,
    eof: bool,
    mut emit: impl FnMut(&str) -> bool,
) -> bool {
    loop {
        match std::str::from_utf8(pending) {
            Ok(text) => {
                if !text.is_empty() && !emit(text) {
                    return false;
                }
                pending.clear();
                return true;
            }
            Err(error) => {
                let valid = error.valid_up_to();
                let invalid = error.error_len();
                if valid > 0 {
                    let text = unsafe { std::str::from_utf8_unchecked(&pending[..valid]) };
                    if !emit(text) {
                        return false;
                    }
                    pending.drain(..valid);
                }
                match invalid {
                    Some(length) => {
                        if !emit("\u{fffd}") {
                            return false;
                        }
                        pending.drain(..length.min(pending.len()));
                    }
                    None => {
                        if !eof {
                            return true;
                        }
                        let text = String::from_utf8_lossy(pending);
                        if !emit(&text) {
                            return false;
                        }
                        pending.clear();
                        return true;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::emit_utf8;

    /// Verifies a codepoint split across reads is decoded once, not replaced.
    #[test]
    fn split_utf8_codepoint_is_buffered() {
        let mut pending = vec![0xE2];
        let mut chunks = Vec::new();
        assert!(emit_utf8(&mut pending, false, |text| {
            chunks.push(text.to_string());
            true
        }));
        assert!(chunks.is_empty(), "{chunks:?}");
        pending.extend_from_slice(&[0x82, 0xAC]);
        assert!(emit_utf8(&mut pending, false, |text| {
            chunks.push(text.to_string());
            true
        }));
        assert_eq!(chunks, ["€"]);
        assert!(pending.is_empty());
    }

    /// Verifies invalid bytes become one replacement character at end of stream.
    #[test]
    fn invalid_utf8_is_replaced_at_eof() {
        let mut pending = vec![b'a', 0xFF];
        let mut chunks = Vec::new();
        assert!(emit_utf8(&mut pending, true, |text| {
            chunks.push(text.to_string());
            true
        }));
        assert_eq!(chunks, ["a", "\u{fffd}"]);
        assert!(pending.is_empty());
    }
}
