//! Purpose:
//! Socket helpers shared by the control and data connections: host resolution and
//! connect with a deadline, `poll(2)` with php-src's interrupt handling, and the C
//! library's own error strings.
//!
//! Called from:
//! - `crate::session` for the control connection.
//! - `crate::data` for passive and active data connections.
//!
//! Key details:
//! - php-src's `ext/ftp` polls before every read and write and reports
//!   `strerror(errno)` verbatim, so these helpers call `poll`, `getaddrinfo`,
//!   `gai_strerror` and `strerror_r` directly instead of mapping `std::io` kinds.
//! - Sockets stay in blocking mode, exactly like `php_network_connect_socket_to_host`
//!   leaves them; only readiness is bounded by the session timeout.

use std::ffi::{CStr, CString};
use std::mem::MaybeUninit;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, TcpStream};
use std::os::fd::RawFd;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Readiness mask php-src names `PHP_POLLREADABLE`.
pub(crate) const POLL_READABLE: i16 = libc::POLLIN | libc::POLLERR | libc::POLLHUP;

/// Readiness mask for a writable socket.
pub(crate) const POLL_WRITABLE: i16 = libc::POLLOUT;

/// Returns the calling thread's current `errno`.
pub(crate) fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Returns `strerror(code)` as raw bytes, without Rust's `(os error N)` suffix.
pub(crate) fn strerror(code: i32) -> Vec<u8> {
    let mut buffer = [0 as libc::c_char; 256];
    let status = unsafe { libc::strerror_r(code, buffer.as_mut_ptr(), buffer.len()) };
    if status != 0 {
        return format!("Unknown error {code}").into_bytes();
    }
    unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_bytes().to_vec()
}

/// Returns the bytes of `value` up to, and excluding, its first NUL.
///
/// php-src formats commands and host names with `%s`, so a PHP string that carries
/// a NUL is truncated there. Every caller that mirrors a `%s` goes through this.
pub(crate) fn cstr(value: &[u8]) -> &[u8] {
    match value.iter().position(|byte| *byte == 0) {
        Some(end) => &value[..end],
        None => value,
    }
}

/// Outcome of one bounded readiness wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ready {
    /// The descriptor reported the requested readiness.
    Yes,
    /// The wait elapsed; carries `ETIMEDOUT`, as php-src assigns it.
    TimedOut,
    /// `poll` failed; carries the reported `errno`.
    Failed(i32),
}

impl Ready {
    /// Returns the `errno` php-src would pass to `strerror` for a failed wait.
    pub(crate) fn errno(self) -> i32 {
        match self {
            Ready::Yes => 0,
            Ready::TimedOut => libc::ETIMEDOUT,
            Ready::Failed(code) => code,
        }
    }
}

/// Waits for `events` on `fd`, restarting after `EINTR` with the remaining budget.
///
/// Mirrors php-src's `my_poll`: a signal does not extend the wait, and an interrupt
/// that consumed the whole budget is reported as a timeout. A negative `timeout_ms`
/// waits without bound, which is what an overflowed `timeout_sec * 1000` means in C.
pub(crate) fn poll_ready(fd: RawFd, events: i16, timeout_ms: i32) -> Ready {
    let mut remaining_ms = timeout_ms;
    loop {
        let started = Instant::now();
        let mut descriptor = libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        let count = unsafe { libc::poll(&mut descriptor, 1, remaining_ms) };
        if count > 0 {
            return Ready::Yes;
        }
        if count == 0 {
            return Ready::TimedOut;
        }
        let code = errno();
        if code != libc::EINTR {
            return Ready::Failed(code);
        }
        if remaining_ms < 0 {
            continue;
        }
        let elapsed_ms = started.elapsed().as_millis().min(i32::MAX as u128) as i32;
        if elapsed_ms >= remaining_ms {
            return Ready::TimedOut;
        }
        remaining_ms -= elapsed_ms;
    }
}

/// Reports whether this host can create an IPv6 socket at all.
///
/// php-src probes once and then restricts `getaddrinfo` to `AF_INET` on a host
/// without a working IPv6 stack, because some resolvers are slow otherwise.
fn ipv6_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let descriptor = unsafe { libc::socket(libc::PF_INET6, libc::SOCK_DGRAM, 0) };
        if descriptor < 0 {
            return false;
        }
        unsafe { libc::close(descriptor) };
        true
    })
}

/// Resolves `host` to stream socket addresses on `port`, in resolver order.
///
/// On failure the PHP warning text is appended to `warnings` and `None` is
/// returned; the wording is `php_network_getaddresses`' own.
fn resolve(host: &[u8], port: u16, warnings: &mut Vec<Vec<u8>>) -> Option<Vec<SocketAddr>> {
    let name = cstr(host);
    let c_host = CString::new(name).ok()?;
    let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    hints.ai_family = if ipv6_available() {
        libc::AF_UNSPEC
    } else {
        libc::AF_INET
    };
    hints.ai_socktype = libc::SOCK_STREAM;
    let mut result = MaybeUninit::<*mut libc::addrinfo>::uninit();
    let status = unsafe {
        libc::getaddrinfo(c_host.as_ptr(), std::ptr::null(), &hints, result.as_mut_ptr())
    };
    if status != 0 {
        let reason = unsafe { CStr::from_ptr(libc::gai_strerror(status)) }.to_bytes();
        let mut message = b"php_network_getaddresses: getaddrinfo for ".to_vec();
        message.extend_from_slice(name);
        message.extend_from_slice(b" failed: ");
        message.extend_from_slice(reason);
        warnings.push(message);
        return None;
    }
    // SAFETY: On success, getaddrinfo initializes its output argument with the list head.
    let list = unsafe { result.assume_init() };
    if list.is_null() {
        warnings.push(
            format!(
                "php_network_getaddresses: getaddrinfo() failed (null result pointer) errno={}",
                errno()
            )
            .into_bytes(),
        );
        return None;
    }
    let mut addresses = Vec::new();
    let mut cursor = list;
    // SAFETY: Each non-null link belongs to the libc list, which stays live until freeaddrinfo.
    while let Some(entry) = unsafe { cursor.as_ref() } {
        if !entry.ai_addr.is_null() {
            match entry.ai_family {
                libc::AF_INET => {
                    let raw = unsafe { &*(entry.ai_addr as *const libc::sockaddr_in) };
                    let ip = Ipv4Addr::from(u32::from_be(raw.sin_addr.s_addr));
                    addresses.push(SocketAddr::V4(SocketAddrV4::new(ip, port)));
                }
                libc::AF_INET6 => {
                    let raw = unsafe { &*(entry.ai_addr as *const libc::sockaddr_in6) };
                    let ip = Ipv6Addr::from(raw.sin6_addr.s6_addr);
                    addresses.push(SocketAddr::V6(SocketAddrV6::new(
                        ip,
                        port,
                        raw.sin6_flowinfo,
                        raw.sin6_scope_id,
                    )));
                }
                _ => {}
            }
        }
        cursor = entry.ai_next;
    }
    unsafe { libc::freeaddrinfo(list) };
    Some(addresses)
}

/// Connects to `address`, giving up after `timeout`.
///
/// Returns the stream, or the `errno` php-src's `php_connect_nonb` would leave
/// behind (`ETIMEDOUT` when the deadline passed).
pub(crate) fn connect_with_timeout(address: &SocketAddr, timeout: Duration) -> Result<TcpStream, i32> {
    let bounded = timeout.max(Duration::from_millis(1));
    TcpStream::connect_timeout(address, bounded).map_err(|error| {
        error.raw_os_error().unwrap_or(match error.kind() {
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => libc::ETIMEDOUT,
            _ => libc::ECONNREFUSED,
        })
    })
}

/// Opens the control connection the way `php_network_connect_socket_to_host` does.
///
/// Every resolved address is tried in order against one shared deadline of
/// `timeout_sec`. A resolver failure queues its warning; a refused or timed-out
/// connection fails silently, as it does in PHP.
pub(crate) fn connect_host(
    host: &[u8],
    port: u16,
    timeout_sec: i64,
    warnings: &mut Vec<Vec<u8>>,
) -> Option<TcpStream> {
    let addresses = resolve(host, port, warnings)?;
    let budget = Duration::from_secs(timeout_sec.max(0) as u64);
    let deadline = Instant::now().checked_add(budget);
    for address in &addresses {
        let remaining = match deadline {
            Some(deadline) => deadline.saturating_duration_since(Instant::now()),
            None => budget,
        };
        if let Ok(stream) = connect_with_timeout(address, remaining) {
            return Some(stream);
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                break;
            }
        }
    }
    None
}

/// Returns the wildcard address of the same family as `local`, with port zero.
pub(crate) fn any_address(local: &SocketAddr) -> SocketAddr {
    match local {
        SocketAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        SocketAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for the socket helpers that need no server.
    //!
    //! Called from:
    //! - `cargo test -p elephc-ftp` through Rust's test harness.
    //!
    //! Key details:
    //! - Name-resolution wording is asserted only up to the resolver's own reason,
    //!   which differs between glibc, musl and Darwin.

    use super::*;

    /// A `%s`-formatted value stops at its first NUL.
    #[test]
    fn cstr_truncates_at_the_first_nul() {
        assert_eq!(cstr(b"abc\0def"), b"abc");
        assert_eq!(cstr(b"abc"), b"abc");
        assert_eq!(cstr(b""), b"");
    }

    /// `strerror` carries no Rust-specific suffix.
    #[test]
    fn strerror_is_the_plain_c_message() {
        let message = String::from_utf8(strerror(libc::ECONNREFUSED)).unwrap();
        assert!(message.contains("refused"), "{message}");
        assert!(!message.contains("os error"), "{message}");
    }

    /// An unresolvable host queues PHP's resolver warning and fails.
    #[test]
    fn unresolvable_host_queues_the_resolver_warning() {
        let mut warnings = Vec::new();
        let stream = connect_host(b"elephc-ftp-test.invalid", 21, 2, &mut warnings);
        assert!(stream.is_none());
        assert_eq!(warnings.len(), 1);
        let message = String::from_utf8(warnings.remove(0)).unwrap();
        assert!(
            message.starts_with(
                "php_network_getaddresses: getaddrinfo for elephc-ftp-test.invalid failed: "
            ),
            "{message}"
        );
    }

    /// A refused connection fails without any warning.
    #[test]
    fn refused_connection_is_silent() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let mut warnings = Vec::new();
        assert!(connect_host(b"127.0.0.1", port, 2, &mut warnings).is_none());
        assert!(warnings.is_empty());
    }

    /// A readiness wait on a silent socket reports a timeout with `ETIMEDOUT`.
    #[test]
    fn poll_reports_timeouts() {
        use std::os::fd::AsRawFd;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let outcome = poll_ready(listener.as_raw_fd(), POLL_READABLE, 20);
        assert_eq!(outcome, Ready::TimedOut);
        assert_eq!(outcome.errno(), libc::ETIMEDOUT);
    }
}
