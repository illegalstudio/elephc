//! Purpose:
//! One FTP byte channel, plain or TLS-protected: php-src's `my_send`, `my_recv`,
//! the handshake loop of `ftp_login()` / `data_accept()`, and `ftp_ssl_shutdown()`.
//!
//! Called from:
//! - `crate::session` for the control connection.
//! - `crate::data` for data connections.
//!
//! Key details:
//! - Every read and write waits for readiness first and reports a failed wait as
//!   a PHP warning carrying `strerror(errno)`, exactly like php-src.
//! - rustls decrypts every complete record it was handed, so already-buffered
//!   plaintext is consumed before the socket is polled again; polling first would
//!   wait on a socket that has nothing left to deliver.
//! - A peer that closes a TLS connection without `close_notify` is an error
//!   ("SSL read failed"), which is what OpenSSL reports to php-src as well.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::os::fd::{AsRawFd, RawFd};

use rustls::ClientConnection;

use crate::net::{poll_ready, strerror, Ready, POLL_READABLE, POLL_WRITABLE};
use crate::tls::TlsContext;

/// A connected socket with optional TLS state.
pub(crate) struct Channel {
    /// The blocking TCP stream; closed when the channel is dropped.
    stream: TcpStream,
    /// TLS state once the handshake completed (`ssl_active` in php-src).
    tls: Option<Box<ClientConnection>>,
}

impl Channel {
    /// Wraps a connected stream as a plain-text channel.
    pub(crate) fn plain(stream: TcpStream) -> Self {
        Self { stream, tls: None }
    }

    /// Returns the underlying socket descriptor.
    pub(crate) fn fd(&self) -> RawFd {
        self.stream.as_raw_fd()
    }

    /// Returns the underlying stream for address queries.
    pub(crate) fn stream(&self) -> &TcpStream {
        &self.stream
    }

    /// Reports whether TLS is active on this channel.
    pub(crate) fn is_tls(&self) -> bool {
        self.tls.is_some()
    }

    /// Runs the TLS client handshake over the already-connected socket.
    ///
    /// Each read and write is bounded by `timeout_ms`. Returns `false` on any
    /// failure and leaves the channel in plain-text mode; the caller owns the
    /// warning text because php-src words it per call site.
    pub(crate) fn handshake(&mut self, context: &TlsContext, timeout_ms: i32) -> bool {
        let Some(mut connection) = context.connection() else {
            return false;
        };
        let fd = self.fd();
        while connection.is_handshaking() {
            if connection.wants_write() {
                if poll_ready(fd, POLL_WRITABLE, timeout_ms) != Ready::Yes {
                    return false;
                }
                match connection.write_tls(&mut self.stream) {
                    Ok(_) => continue,
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => return false,
                }
            }
            if poll_ready(fd, POLL_READABLE, timeout_ms) != Ready::Yes {
                return false;
            }
            match connection.read_tls(&mut self.stream) {
                Ok(0) => return false,
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return false,
            }
            if connection.process_new_packets().is_err() {
                // Deliver the fatal alert rustls queued, as a courtesy to the peer.
                let _ = connection.write_tls(&mut self.stream);
                return false;
            }
        }
        while connection.wants_write() {
            match connection.write_tls(&mut self.stream) {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
        self.tls = Some(Box::new(connection));
        true
    }

    /// Reports whether decrypted bytes, or the peer's close, are already buffered.
    ///
    /// Always `false` for a plain channel, whose pending bytes live in the kernel.
    pub(crate) fn has_buffered_input(&mut self) -> bool {
        let Some(tls) = self.tls.as_mut() else {
            return false;
        };
        match tls.process_new_packets() {
            Ok(state) => state.plaintext_bytes_to_read() > 0 || state.peer_has_closed(),
            Err(_) => true,
        }
    }

    /// Receives up to `buffer.len()` bytes: php-src's `my_recv`.
    ///
    /// Returns the byte count, `0` at end of stream, or `-1` after queueing the
    /// warning php-src raises for a failed wait or a TLS failure.
    pub(crate) fn recv(
        &mut self,
        buffer: &mut [u8],
        timeout_ms: i32,
        warnings: &mut Vec<Vec<u8>>,
    ) -> isize {
        let fd = self.fd();
        let Some(tls) = self.tls.as_mut() else {
            let ready = poll_ready(fd, POLL_READABLE, timeout_ms);
            if ready != Ready::Yes {
                warnings.push(strerror(ready.errno()));
                return -1;
            }
            loop {
                match self.stream.read(buffer) {
                    Ok(count) => return count as isize,
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => return -1,
                }
            }
        };
        loop {
            match tls.reader().read(buffer) {
                Ok(count) => return count as isize,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(_) => {
                    warnings.push(b"SSL read failed".to_vec());
                    return -1;
                }
            }
            let ready = poll_ready(fd, POLL_READABLE, timeout_ms);
            if ready != Ready::Yes {
                warnings.push(strerror(ready.errno()));
                return -1;
            }
            match tls.read_tls(&mut self.stream) {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => {
                    warnings.push(b"SSL read failed".to_vec());
                    return -1;
                }
            }
            if tls.process_new_packets().is_err() {
                let _ = tls.write_tls(&mut self.stream);
                warnings.push(b"SSL read failed".to_vec());
                return -1;
            }
            // A key update or a post-handshake message may have queued a reply.
            while tls.wants_write() {
                if tls.write_tls(&mut self.stream).is_err() {
                    break;
                }
            }
        }
    }

    /// Sends all of `data`: php-src's `my_send`.
    ///
    /// Returns `false` after queueing the warning php-src raises for a failed
    /// wait or a TLS write failure; a plain `send` error fails silently.
    pub(crate) fn send(&mut self, data: &[u8], timeout_ms: i32, warnings: &mut Vec<Vec<u8>>) -> bool {
        let fd = self.fd();
        let mut offset = 0;
        while offset < data.len() {
            let ready = poll_ready(fd, POLL_WRITABLE, timeout_ms);
            if ready != Ready::Yes {
                warnings.push(strerror(ready.errno()));
                return false;
            }
            let Some(tls) = self.tls.as_mut() else {
                match self.stream.write(&data[offset..]) {
                    Ok(count) => offset += count,
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(_) => return false,
                }
                continue;
            };
            let accepted = match tls.writer().write(&data[offset..]) {
                Ok(count) => count,
                Err(_) => {
                    warnings.push(b"SSL write failed".to_vec());
                    return false;
                }
            };
            while tls.wants_write() {
                match tls.write_tls(&mut self.stream) {
                    Ok(_) => {}
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(_) => {
                        warnings.push(b"SSL write failed".to_vec());
                        return false;
                    }
                }
            }
            offset += accepted;
        }
        true
    }

    /// Performs the bidirectional TLS shutdown php-src runs before closing a socket.
    ///
    /// Sends `close_notify`, then reads until the peer's own `close_notify`, its
    /// TCP close, or one silent second without data. Draining matters after an
    /// upload: closing while the server still has session tickets in flight can
    /// reset the connection and truncate the stored file. A no-op for a plain
    /// channel.
    pub(crate) fn shutdown_tls(&mut self, warnings: &mut Vec<Vec<u8>>) {
        let Some(mut tls) = self.tls.take() else {
            return;
        };
        let fd = self.fd();
        tls.send_close_notify();
        while tls.wants_write() {
            match tls.write_tls(&mut self.stream) {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    warnings.push(b"SSL_shutdown failed".to_vec());
                    return;
                }
            }
        }
        let mut scratch = [0u8; 256];
        loop {
            match tls.reader().read(&mut scratch) {
                Ok(0) => return,
                Ok(_) => continue,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return,
            }
            if poll_ready(fd, POLL_READABLE, 1000) != Ready::Yes {
                return;
            }
            match tls.read_tls(&mut self.stream) {
                Ok(0) => return,
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return,
            }
            if let Err(error) = tls.process_new_packets() {
                warnings.push(format!("SSL_read on shutdown: {error}").into_bytes());
                return;
            }
        }
    }
}
