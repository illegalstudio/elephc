//! Purpose:
//! The FTP data connection: php-src's `ftp_getdata()`, `data_accept()` and
//! `data_close()`, in passive (`PASV` / `EPSV`) and active (`PORT` / `EPRT`) mode,
//! with the optional TLS layer of a protected session.
//!
//! Called from:
//! - `crate::transfer`, which opens one data connection per transfer or listing.
//!
//! Key details:
//! - Passive mode connects before the transfer command is sent; active mode
//!   listens and accepts after the server's `150` / `125` reply. `data_accept`
//!   is a no-op for an already-connected passive socket apart from TLS.
//! - A protected data connection must resume the control connection's TLS
//!   session. php-src refuses to continue when no session exists, and so does
//!   this module, with the same warning.

use std::net::{SocketAddr, TcpListener};
use std::os::fd::AsRawFd;
use std::time::Duration;

use crate::channel::Channel;
use crate::net::{any_address, connect_with_timeout, poll_ready, strerror, Ready, POLL_READABLE};
use crate::session::Session;

/// The warning php-src raises when the control connection left no TLS session.
const NO_SESSION_WARNING: &[u8] = b"data_accept: failed to retrieve the existing SSL session";

/// The same warning as PHP 8.6 words it.
const NO_SESSION_WARNING_PHP_86: &[u8] = b"data_accept: failed to retrieve the existing SSL session from the control connection. The server does not support TLS session resumption on the data connection, which is necessary to protect against session data stealing. PHP does not support such configuration.";

/// One data connection: php-src's `databuf_t`.
pub(crate) struct DataConnection {
    /// Listening socket of an active-mode transfer, until the server connects.
    listener: Option<TcpListener>,
    /// The connected data socket.
    channel: Option<Channel>,
}

impl Session {
    /// Prepares the data connection for the next transfer: `ftp_getdata()`.
    ///
    /// Passive mode asks the server for an address if none is ready and connects
    /// to it. Active mode binds a listener on the control connection's local
    /// address family and announces it with `PORT` or `EPRT`. On success the
    /// connection is stored in `self.data`.
    pub(crate) fn getdata(&mut self) -> bool {
        if self.pasv != 0 && !self.set_pasv(true) {
            return false;
        }
        if self.pasv != 0 {
            self.pasv = 1;
            let Some(address) = self.pasvaddr else {
                return false;
            };
            let timeout = Duration::from_secs(self.timeout_sec.max(0) as u64);
            match connect_with_timeout(&address, timeout) {
                Ok(stream) => {
                    self.data = Some(DataConnection {
                        listener: None,
                        channel: Some(Channel::plain(stream)),
                    });
                    return true;
                }
                Err(code) => {
                    self.warn_os(b"php_connect_nonb() failed: ", code);
                    return false;
                }
            }
        }
        let listener = match TcpListener::bind(any_address(&self.localaddr)) {
            Ok(listener) => listener,
            Err(error) => {
                self.warn_os(b"bind() failed: ", error.raw_os_error().unwrap_or(0));
                return false;
            }
        };
        let bound = match listener.local_addr() {
            Ok(address) => address,
            Err(error) => {
                self.warn_os(b"getsockname() failed: ", error.raw_os_error().unwrap_or(0));
                return false;
            }
        };
        let announced = match self.localaddr {
            SocketAddr::V6(local) => {
                let argument = format!("|2|{}|{}|", local.ip(), bound.port());
                self.putcmd(b"EPRT", Some(argument.as_bytes()))
            }
            SocketAddr::V4(local) => {
                let ip = local.ip().octets();
                let port = bound.port().to_be_bytes();
                let argument = format!(
                    "{},{},{},{},{},{}",
                    ip[0], ip[1], ip[2], ip[3], port[0], port[1]
                );
                self.putcmd(b"PORT", Some(argument.as_bytes()))
            }
        };
        if !announced {
            return false;
        }
        if !self.getresp() || self.resp != 200 {
            return false;
        }
        self.data = Some(DataConnection {
            listener: Some(listener),
            channel: None,
        });
        true
    }

    /// Queues `prefix` followed by `strerror(code) (code)`, php-src's socket-call wording.
    fn warn_os(&mut self, prefix: &[u8], code: i32) {
        let mut message = prefix.to_vec();
        message.extend_from_slice(&strerror(code));
        message.extend_from_slice(format!(" ({code})").as_bytes());
        self.warnings.push(message);
    }

    /// Completes the data connection once the server accepted the transfer
    /// command: `data_accept()`.
    ///
    /// Active mode waits for the server to connect, bounded by the session
    /// timeout. A protected session then runs the TLS handshake, resuming the
    /// control connection's session. Returns `false` with the data connection
    /// still owned by the session; the caller's bail path closes it.
    pub(crate) fn data_accept(&mut self) -> bool {
        let timeout = self.timeout_ms();
        let Some(data) = self.data.as_mut() else {
            return false;
        };
        if data.channel.is_none() {
            let Some(listener) = data.listener.take() else {
                return false;
            };
            let ready = poll_ready(listener.as_raw_fd(), POLL_READABLE, timeout);
            if ready != Ready::Yes {
                self.warnings.push(strerror(ready.errno()));
                return false;
            }
            match listener.accept() {
                Ok((stream, _)) => data.channel = Some(Channel::plain(stream)),
                Err(_) => return false,
            }
        }
        if self.use_ssl && self.use_ssl_for_data {
            let Some(context) = self.tls.as_ref() else {
                self.warnings
                    .push(b"data_accept: failed to retrieve the existing SSL context".to_vec());
                return false;
            };
            if !context.has_session() {
                let warning = if self.php_version >= 80600 {
                    NO_SESSION_WARNING_PHP_86
                } else {
                    NO_SESSION_WARNING
                };
                self.warnings.push(warning.to_vec());
                return false;
            }
            let Some(channel) = data.channel.as_mut() else {
                return false;
            };
            if !channel.handshake(context, timeout) {
                self.warnings
                    .push(b"data_accept: SSL/TLS handshake failed".to_vec());
                return false;
            }
        }
        true
    }

    /// Closes the data connection, if one is open: `data_close()`.
    ///
    /// A TLS data connection is shut down bidirectionally first so the server
    /// sees a clean end of file.
    pub(crate) fn data_close(&mut self) {
        let Some(mut data) = self.data.take() else {
            return;
        };
        if let Some(channel) = data.channel.as_mut() {
            channel.shutdown_tls(&mut self.warnings);
        }
    }

    /// Receives one chunk from the data connection: `my_recv` on `data->fd`.
    ///
    /// Returns the byte count, `0` at end of data, or `-1` on failure or when no
    /// data connection is open.
    pub(crate) fn data_recv(&mut self, buffer: &mut [u8]) -> isize {
        let timeout = self.timeout_ms();
        let Some(channel) = self.data.as_mut().and_then(|data| data.channel.as_mut()) else {
            return -1;
        };
        channel.recv(buffer, timeout, &mut self.warnings)
    }

    /// Sends `bytes` on the data connection: `my_send` on `data->fd`.
    pub(crate) fn data_send(&mut self, bytes: &[u8]) -> bool {
        let timeout = self.timeout_ms();
        let Some(channel) = self.data.as_mut().and_then(|data| data.channel.as_mut()) else {
            return false;
        };
        channel.send(bytes, timeout, &mut self.warnings)
    }

    /// Waits up to one second for the data connection to become readable or
    /// writable: `data_available()` / `data_writeable()`.
    ///
    /// php-src raises a warning even for a plain timeout here, so a
    /// `ftp_nb_continue()` call that finds nothing to do within a second warns
    /// with the C library's `ETIMEDOUT` text.
    pub(crate) fn data_ready(&mut self, events: i16) -> bool {
        let Some(channel) = self.data.as_mut().and_then(|data| data.channel.as_mut()) else {
            return false;
        };
        if events == POLL_READABLE && channel.has_buffered_input() {
            return true;
        }
        let ready = poll_ready(channel.fd(), events, 1000);
        if ready != Ready::Yes {
            self.warnings.push(strerror(ready.errno()));
            return false;
        }
        true
    }

    /// Reports whether a connected data socket exists.
    pub(crate) fn has_data_channel(&self) -> bool {
        self.data
            .as_ref()
            .is_some_and(|data| data.channel.is_some())
    }
}
