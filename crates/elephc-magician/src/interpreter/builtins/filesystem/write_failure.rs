//! Purpose:
//! Maps the OS outcome of an eval-owned stream write onto PHP's result and its
//! "Write of N bytes failed with errno=E <message>" notice.
//!
//! Called from:
//! - `fwrite`, `fprintf`, and `fputcsv` eval builtins after writing to an eval-owned stream.
//!
//! Key details:
//! - Mirrors php-src `php_stdiop_write` / `php_sockop_write`: `EAGAIN` reports zero bytes
//!   silently, `EINTR` fails silently, and any other errno emits the notice (`Send of` for a
//!   socket descriptor, `Write of` otherwise) before failing.
//! - Matches the compiled runtime's `__rt_stream_write_notice` wording.

use super::super::super::*;

/// Returns PHP's result for one eval stream write and emits the failure notice when due.
///
/// `outcome` is `None` for an unknown stream id (plain `false`), `Some(Ok(n))` after a
/// successful write, and `Some(Err(errno))` after a failed one. `success_len` replaces the
/// byte count on success and on a silent/noticed failure, for `fprintf()`, which returns
/// the formatted length whatever the write reports.
pub(in crate::interpreter) fn eval_stream_write_outcome(
    name: &str,
    id: i64,
    attempted: usize,
    outcome: Option<Result<usize, i32>>,
    success_len: Option<usize>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let errno = match outcome {
        None => return values.bool_value(false),
        Some(Ok(written)) => return byte_count(success_len.unwrap_or(written), values),
        Some(Err(errno)) => errno,
    };
    if errno == libc::EAGAIN {
        return byte_count(success_len.unwrap_or(0), values);
    }
    if errno != libc::EINTR {
        let verb = match context.stream_resources().raw_fd(id) {
            Some(fd) if descriptor_is_socket(fd) => "Send",
            _ => "Write",
        };
        let message = unsafe {
            // strerror returns a static, NUL-terminated message for any errno value.
            elephc_memoir::runtime_bytes::copy_c_string(libc::strerror(errno))
                .unwrap_or_else(|| b"Unknown error".to_vec())
        };
        let message = String::from_utf8_lossy(&message);
        values.warning(&format!(
            "Notice: {name}(): {verb} of {attempted} bytes failed with errno={errno} {message}\n"
        ))?;
    }
    match success_len {
        Some(len) => byte_count(len, values),
        None => values.bool_value(false),
    }
}

/// Boxes a byte count as a PHP int.
fn byte_count(
    count: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    values.int(i64::try_from(count).map_err(|_| EvalStatus::RuntimeFatal)?)
}

/// Returns whether `fd` is a socket (only sockets answer `SO_TYPE`).
fn descriptor_is_socket(fd: i32) -> bool {
    let mut kind: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    let result = unsafe {
        // getsockopt only writes the int-sized option into the provided buffer.
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&mut kind as *mut libc::c_int).cast(),
            &mut len,
        )
    };
    result == 0
}
