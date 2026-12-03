//! Purpose:
//! An in-process fake FTP server for the `ext/ftp` tests: a Rust port of php-src's
//! `ext/ftp/tests/server.inc`, with the same scripted replies and scenario flags.
//!
//! Called from:
//! - `tests/codegen/ftp*.rs`, where compiled PHP programs connect to it.
//! - `crates/elephc-ftp/src/tests.rs`, which mounts this file by path so the
//!   bridge is tested against the very same server.
//!
//! Key details:
//! - One server serves ONE control connection on an ephemeral loopback port and
//!   then ends, like the forked server of a `.phpt`. Bind happens in `start`, so a
//!   client may connect at any later time (a compile can sit in between).
//! - The command dispatch follows `server.inc` branch for branch, including its
//!   order, because the php-src expectations depend on which branch answers.
//!   Passive and active data connections both work for every transfer command,
//!   and a TLS session protects the data connection too, as in php-src's current
//!   `with_data_connection()`.
//! - `server.inc` flags are fields of `FtpScenario`. Fields documented as
//!   extensions have no php-src counterpart and exist for bridge coverage
//!   (EPSV/EPRT, enforced TLS session reuse).
//! - The server never panics the test: unexpected input is recorded in the
//!   command log and ends the session, which the client observes as a closed
//!   connection.

use std::io::{Read, Write};
use std::net::{Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// PEM material the server presents when a scenario enables TLS.
#[derive(Clone, Copy)]
pub struct FtpTls {
    /// Certificate chain in PEM.
    pub cert_pem: &'static str,
    /// Private key in PEM.
    pub key_pem: &'static str,
}

/// The switches of one server run; the defaults are a plain `server.inc`.
#[derive(Clone, Default)]
pub struct FtpScenario {
    /// `$ssl`: require `AUTH TLS` and protect the control and data connections.
    pub tls: Option<FtpTls>,
    /// `$bogus`: answer every command after login with `502`.
    pub bogus: bool,
    /// `$bug27809`: an OS/400 style `SYST` reply with leading spaces.
    pub bug27809: bool,
    /// `$bug37799`: answer `AUTH TLS` with an unknown code, then go away.
    pub bug37799: bool,
    /// `$bug39458`: answer an empty directory with `226` and no data connection.
    pub bug39458: bool,
    /// `$bug39583`: accept an ASCII upload even when no `TYPE A` was seen.
    pub bug39583: bool,
    /// `$bug7216`: answer `MKD` with `257 OK.` and no quoted path.
    pub bug7216: bool,
    /// `$bug73457`: announce a passive port nobody listens on.
    pub bug73457: bool,
    /// `$bug77680`: refuse every `CWD`.
    pub bug77680: bool,
    /// `$bug79100`: never answer `SYST`.
    pub bug79100: bool,
    /// `$bug80901`: answer `SYST` with an over-long line.
    pub bug80901: bool,
    /// `$pasv_reply_at_buffer_end`: a `227` whose tuple ends a 510-byte line.
    pub pasv_reply_at_buffer_end: bool,
    /// `$nlst_data`: the bytes an `NLST` sends instead of the default listing.
    pub nlst_data: Option<Vec<u8>>,
    /// `dirname(__FILE__)`: where `STOR` finds the original and `APPE` appends.
    pub files_dir: Option<PathBuf>,
    /// Extension: listen on `::1` and implement `EPSV` and `EPRT`.
    pub ipv6: bool,
    /// Extension: refuse a data connection that did not resume the control
    /// connection's TLS session, like `require_ssl_reuse=YES` in vsftpd.
    pub require_session_reuse: bool,
    /// Extension: never issue TLS session tickets or session ids.
    pub no_session_tickets: bool,
    /// Extension: close TLS data connections without `close_notify`.
    pub abrupt_tls_close: bool,
    /// Reply sent after an otherwise successful data transfer.
    pub final_data_reply: Option<&'static [u8]>,
    /// Reject STOR and APPE before opening the data channel.
    pub reject_uploads: bool,
}

/// A running fake server.
pub struct FtpServer {
    /// The loopback port of the control listener.
    port: u16,
    /// Whether the listener is bound to `::1` rather than `127.0.0.1`.
    ipv6: bool,
    /// Every command line received, plus notes prefixed with `!`.
    log: Arc<Mutex<Vec<String>>>,
    /// The serving thread; joined by `finish`.
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FtpServer {
    /// Binds the control listener and starts serving in a background thread.
    pub fn start(scenario: FtpScenario) -> FtpServer {
        let ipv6 = scenario.ipv6;
        let listener = if ipv6 {
            TcpListener::bind((Ipv6Addr::LOCALHOST, 0))
        } else {
            TcpListener::bind(("127.0.0.1", 0))
        }
        .expect("ftp test server: bind control port");
        let port = listener
            .local_addr()
            .expect("ftp test server: control address")
            .port();
        let log = Arc::new(Mutex::new(Vec::new()));
        let thread_log = log.clone();
        let thread = std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            drop(listener);
            let mut session = Session::new(stream, scenario, thread_log);
            session.serve();
        });
        FtpServer {
            port,
            ipv6,
            log,
            thread: Some(thread),
        }
    }

    /// Reports whether this host can bind the IPv6 loopback address.
    pub fn ipv6_available() -> bool {
        TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok()
    }

    /// Returns the control port to hand to `ftp_connect()`.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Returns the commands received so far, without their line terminators.
    pub fn commands(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Waits for the session to end and returns the complete command log.
    ///
    /// Only call this once the client is gone; the server ends when its control
    /// connection closes.
    pub fn finish(mut self) -> Vec<String> {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.commands()
    }

    /// Ends the server once the program under test has exited and returns the
    /// complete command log.
    ///
    /// Unlike `finish`, this also returns when the program never connected: a
    /// throwaway connection releases the pending `accept`, and the session it
    /// starts ends at once. When a client was served, the listener is already
    /// gone and the connection attempt simply fails.
    pub fn shutdown(self) -> Vec<String> {
        let _ = if self.ipv6 {
            TcpStream::connect((Ipv6Addr::LOCALHOST, self.port))
        } else {
            TcpStream::connect(("127.0.0.1", self.port))
        };
        self.finish()
    }
}

/// A control or data socket, plain or TLS.
enum Wire {
    /// Plain TCP.
    Plain(TcpStream),
    /// TLS over TCP.
    Tls(Box<rustls::StreamOwned<rustls::ServerConnection, TcpStream>>),
}

impl Read for Wire {
    /// Reads from the socket, through TLS when it is active.
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Wire::Plain(stream) => stream.read(buffer),
            Wire::Tls(stream) => stream.read(buffer),
        }
    }
}

impl Write for Wire {
    /// Writes to the socket, through TLS when it is active.
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        match self {
            Wire::Plain(stream) => stream.write(buffer),
            Wire::Tls(stream) => stream.write(buffer),
        }
    }

    /// Flushes buffered TLS records.
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Wire::Plain(stream) => stream.flush(),
            Wire::Tls(stream) => stream.flush(),
        }
    }
}

/// What the server does on a data connection.
enum DataAction {
    /// Send these bytes and close.
    Send(Vec<u8>),
    /// Receive an upload and compare it with the file of this name.
    Store(String),
    /// Receive an upload and append it to the file of this name.
    Append(String),
}

/// Whether the command loop keeps going.
#[derive(PartialEq, Eq)]
enum Flow {
    /// Read the next command.
    Continue,
    /// End the session, closing every socket.
    Exit,
}

/// The state of the one control connection being served.
struct Session {
    /// The control connection; `None` only transiently during the TLS upgrade.
    control: Option<Wire>,
    /// The scenario switches.
    scenario: FtpScenario,
    /// The shared command log.
    log: Arc<Mutex<Vec<String>>>,
    /// TLS configuration shared by the control and data connections.
    tls_config: Option<Arc<rustls::ServerConfig>>,
    /// `$cwd`
    cwd: String,
    /// `$ascii`: `None` until a `TYPE` command was seen.
    ascii: Option<bool>,
    /// `$num_bogus_cmds`
    bogus_commands: usize,
    /// `$pasv`
    pasv: bool,
    /// `$pasv_listener`
    pasv_listener: Option<TcpListener>,
    /// The address announced by `PORT` / `EPRT`.
    active_peer: Option<SocketAddr>,
    /// `$GLOBALS['rest_pos']`
    rest_pos: String,
}

/// Reports whether `byte` matches PCRE's `\w`.
fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Returns the longest prefix of `text` whose bytes all satisfy `accept`.
fn take_while(text: &[u8], accept: impl Fn(u8) -> bool) -> &[u8] {
    let end = text.iter().position(|byte| !accept(*byte)).unwrap_or(text.len());
    &text[..end]
}

/// Matches `^<prefix>(<class>+)\r\n$` and returns the captured argument.
fn exact_argument<'a>(line: &'a [u8], prefix: &[u8], accept: impl Fn(u8) -> bool) -> Option<&'a [u8]> {
    let rest = line.strip_prefix(prefix)?;
    let argument = rest.strip_suffix(b"\r\n")?;
    if argument.is_empty() || !argument.iter().all(|byte| accept(*byte)) {
        return None;
    }
    Some(argument)
}

/// Matches `^<verb>(?: (<class>+))?\r\n$`; `Some(None)` is the bare verb.
fn optional_argument<'a>(
    line: &'a [u8],
    verb: &[u8],
    accept: impl Fn(u8) -> bool,
) -> Option<Option<&'a [u8]>> {
    let rest = line.strip_prefix(verb)?;
    if rest == b"\r\n" {
        return Some(None);
    }
    let rest = rest.strip_prefix(b" ")?;
    let argument = rest.strip_suffix(b"\r\n")?;
    if argument.is_empty() || !argument.iter().all(|byte| accept(*byte)) {
        return None;
    }
    Some(Some(argument))
}

/// Matches `^<prefix>(<class>+)` and returns the captured prefix of the argument.
fn leading_argument<'a>(line: &'a [u8], prefix: &[u8], accept: impl Fn(u8) -> bool) -> Option<&'a [u8]> {
    let rest = line.strip_prefix(prefix)?;
    let argument = take_while(rest, accept);
    if argument.is_empty() {
        return None;
    }
    Some(argument)
}

/// Applies `strtr($orig, ["\r\n" => "\n", "\r" => "\n", "\n" => "\r\n"])`.
fn ascii_upload_form(original: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(original.len() + original.len() / 16);
    let mut index = 0;
    while index < original.len() {
        match original[index] {
            b'\r' if original.get(index + 1) == Some(&b'\n') => {
                out.push(b'\n');
                index += 2;
            }
            b'\r' => {
                out.push(b'\n');
                index += 1;
            }
            b'\n' => {
                out.extend_from_slice(b"\r\n");
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    out
}

impl Session {
    /// Wraps an accepted control connection.
    fn new(stream: TcpStream, scenario: FtpScenario, log: Arc<Mutex<Vec<String>>>) -> Session {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
        let tls_config = scenario.tls.map(|identity| {
            let mut cert_reader = identity.cert_pem.as_bytes();
            let certs = rustls_pemfile::certs(&mut cert_reader)
                .collect::<Result<Vec<_>, _>>()
                .expect("ftp test server: parse certificate");
            let mut key_reader = identity.key_pem.as_bytes();
            let key = rustls_pemfile::private_key(&mut key_reader)
                .expect("ftp test server: parse private key")
                .expect("ftp test server: private key present");
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut config = rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("ftp test server: protocol versions")
                .with_no_client_auth()
                .with_single_cert(certs, key)
                .expect("ftp test server: server config");
            if scenario.no_session_tickets {
                config.send_tls13_tickets = 0;
                config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
            }
            Arc::new(config)
        });
        Session {
            control: Some(Wire::Plain(stream)),
            scenario,
            log,
            tls_config,
            cwd: "/".to_string(),
            ascii: None,
            bogus_commands: 0,
            pasv: false,
            pasv_listener: None,
            active_peer: None,
            rest_pos: String::new(),
        }
    }

    /// Appends one entry to the command log.
    fn note(&self, entry: String) {
        self.log
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(entry);
    }

    /// Writes a reply on the control connection; a failed write ends the session
    /// at the next read.
    fn reply(&mut self, text: &[u8]) {
        if let Some(control) = self.control.as_mut() {
            let _ = control.write_all(text);
            let _ = control.flush();
        }
    }

    /// Reads one command line including its terminator: `fgets($s, $limit)`.
    ///
    /// `None` at end of connection. Every line read is logged.
    fn read_command(&mut self, limit: usize) -> Option<Vec<u8>> {
        let control = self.control.as_mut()?;
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while line.len() + 1 < limit {
            match control.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    line.push(byte[0]);
                    if byte[0] == b'\n' {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        if line.is_empty() {
            return None;
        }
        let logged = String::from_utf8_lossy(&line);
        self.note(logged.trim_end_matches(['\r', '\n']).to_string());
        Some(line)
    }

    /// Records an unexpected command and ends the session: `dump_and_exit()`.
    fn dump_and_exit(&self, line: &[u8]) -> Flow {
        self.note(format!("!unexpected {:?}", String::from_utf8_lossy(line)));
        Flow::Exit
    }

    /// Runs the server-side TLS handshake on `stream`.
    fn accept_tls(&self, mut stream: TcpStream) -> Option<(Wire, bool)> {
        let config = self.tls_config.clone()?;
        let mut connection = rustls::ServerConnection::new(config).ok()?;
        while connection.is_handshaking() {
            connection.complete_io(&mut stream).ok()?;
        }
        let resumed = connection.handshake_kind() == Some(rustls::HandshakeKind::Resumed);
        // Flush the session tickets a TLS 1.3 server sends after the handshake.
        while connection.wants_write() {
            connection.write_tls(&mut stream).ok()?;
        }
        Some((
            Wire::Tls(Box::new(rustls::StreamOwned::new(connection, stream))),
            resumed,
        ))
    }

    /// Runs `user_auth($buf)`: the optional TLS upgrade, then `USER` / `PASS`.
    fn user_auth(&mut self, first: Vec<u8>) -> Flow {
        let mut line = first;
        if self.scenario.tls.is_some() {
            if line != b"AUTH TLS\r\n" {
                self.reply(b"500 Syntax error, command unrecognized.\r\n");
                return self.dump_and_exit(&line);
            }
            if self.scenario.bug37799 {
                self.reply(b"666 dummy\r\n");
                std::thread::sleep(Duration::from_secs(1));
                self.reply(b"666 bogus msg\r\n");
                return Flow::Exit;
            }
            self.reply(b"234 auth type accepted\r\n");
            let Some(Wire::Plain(stream)) = self.control.take() else {
                return Flow::Exit;
            };
            let Some((wire, _)) = self.accept_tls(stream) else {
                self.note("!control TLS handshake failed".to_string());
                return Flow::Exit;
            };
            self.control = Some(wire);
            let Some(next) = self.read_command(2048) else {
                return Flow::Exit;
            };
            if exact_argument(&next, b"PBSZ ", |byte| byte.is_ascii_digit()).is_none() {
                self.reply(b"501 bogus data\r\n");
                return self.dump_and_exit(&next);
            }
            self.reply(b"200 OK\r\n");
            let Some(next) = self.read_command(2048) else {
                return Flow::Exit;
            };
            if next != b"PROT P\r\n" {
                self.reply(b"504 Wrong protection.\r\n");
                return self.dump_and_exit(&next);
            }
            self.reply(b"200 OK\r\n");
            let Some(next) = self.read_command(2048) else {
                return Flow::Exit;
            };
            line = next;
        }
        if line == b"AUTH TLS\r\n" {
            self.reply(b"500 not supported.\r\n");
            return Flow::Continue;
        }
        let Some(user) = exact_argument(&line, b"USER ", is_word).map(<[u8]>::to_vec) else {
            self.reply(b"500 Syntax error, command unrecognized.\r\n");
            return self.dump_and_exit(&line);
        };
        if user != b"user" && user != b"anonymous" {
            self.reply(b"530 Not logged in.\r\n");
            return Flow::Exit;
        }
        if user == b"anonymous" {
            self.reply(b"230 Anonymous user logged in\r\n");
            return Flow::Continue;
        }
        self.reply(b"331 User name ok, need password\r\n");
        let Some(next) = self.read_command(100) else {
            return Flow::Exit;
        };
        let Some(pass) = exact_argument(&next, b"PASS ", is_word).map(<[u8]>::to_vec) else {
            self.reply(b"500 Syntax error, command unrecognized.\r\n");
            return self.dump_and_exit(&next);
        };
        if pass == b"pass" {
            self.reply(b"230 User logged in\r\n");
            Flow::Continue
        } else {
            self.reply(b"530 Not logged in.\r\n");
            Flow::Exit
        }
    }

    /// Applies `change_dir($dir)`: a small `realpath()` over `$cwd`.
    fn change_dir(&mut self, dir: &str) {
        if dir.starts_with('/') {
            self.cwd = dir.to_string();
            return;
        }
        let mut parts: Vec<&str> = Vec::new();
        let joined = format!("{}/{}", self.cwd, dir);
        for part in joined.split('/') {
            match part {
                "" => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
        self.cwd = format!("/{}", parts.join("/"));
    }

    /// Opens the data connection announced by the last `PASV` / `PORT`.
    fn open_data_socket(&mut self) -> Option<TcpStream> {
        let stream = if self.pasv {
            let listener = self.pasv_listener.take()?;
            let _ = listener.set_nonblocking(true);
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        break Some(stream);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline {
                            break None;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break None,
                }
            }
        } else {
            self.active_peer
                .and_then(|peer| TcpStream::connect_timeout(&peer, Duration::from_secs(10)).ok())
        };
        self.pasv = false;
        self.pasv_listener = None;
        if let Some(stream) = &stream {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
        }
        stream
    }

    /// Runs `with_data_connection()`: `150`, the data connection, the action,
    /// then `226`.
    fn with_data_connection(&mut self, action: DataAction) -> Flow {
        self.reply(b"150 File status okay; about to open data connection\r\n");
        let Some(stream) = self.open_data_socket() else {
            self.reply(b"425 Can't open data connection\r\n");
            return Flow::Continue;
        };
        let mut wire = if self.scenario.tls.is_some() {
            match self.accept_tls(stream) {
                Some((wire, resumed)) => {
                    self.note(format!("!data TLS resumed={resumed}"));
                    if self.scenario.require_session_reuse && !resumed {
                        self.reply(b"522 SSL connection failed; session reuse required\r\n");
                        return Flow::Continue;
                    }
                    wire
                }
                None => {
                    self.note("!data TLS handshake failed".to_string());
                    self.reply(b"425 TLS negotiation failed\r\n");
                    return Flow::Continue;
                }
            }
        } else {
            Wire::Plain(stream)
        };
        let outcome: Result<(), String> = match action {
            DataAction::Send(bytes) => {
                let _ = wire.write_all(&bytes);
                let _ = wire.flush();
                Ok(())
            }
            DataAction::Store(name) => {
                let mut data = Vec::new();
                let _ = wire.read_to_end(&mut data);
                let original = self
                    .scenario
                    .files_dir
                    .as_ref()
                    .and_then(|dir| std::fs::read(dir.join(&name)).ok())
                    .unwrap_or_default();
                let binary_equal = self.ascii == Some(false) && original == data;
                let ascii_equal = (self.ascii == Some(true) || self.scenario.bug39583)
                    && data == ascii_upload_form(&original);
                if binary_equal || ascii_equal {
                    Ok(())
                } else {
                    self.note(format!(
                        "!upload mismatch: received {} bytes, original {} bytes",
                        data.len(),
                        original.len()
                    ));
                    Err("uploaded content and local file contain different data".to_string())
                }
            }
            DataAction::Append(name) => {
                let mut data = Vec::new();
                let _ = wire.read_to_end(&mut data);
                if let Some(dir) = self.scenario.files_dir.as_ref() {
                    if let Ok(mut file) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(dir.join(&name))
                    {
                        let _ = file.write_all(&data);
                    }
                }
                Ok(())
            }
        };
        if let Wire::Tls(stream) = &mut wire {
            if !self.scenario.abrupt_tls_close {
                stream.conn.send_close_notify();
                let _ = stream.flush();
            }
        }
        drop(wire);
        match outcome {
            Ok(()) => {
                self.reply(self.scenario.final_data_reply.unwrap_or(b"226 Closing data Connection.\r\n"));
                Flow::Continue
            }
            Err(message) => {
                self.reply(format!("451 {message}\r\n").as_bytes());
                Flow::Exit
            }
        }
    }

    /// Answers `RETR` for one of the scripted files.
    fn retrieve(&mut self, name: &[u8]) -> Flow {
        let transfer_type: &[u8] = if self.ascii == Some(true) {
            b"ASCII"
        } else {
            b"BINARY"
        };
        match name {
            b"a story" => self.with_data_connection(DataAction::Send(
                b"For sale: baby shoes, never worn.\r\n".to_vec(),
            )),
            b"binary data" => {
                let mut body = transfer_type.to_vec();
                body.extend_from_slice(b"Foo\0Bar\r\n");
                self.with_data_connection(DataAction::Send(body))
            }
            b"fget" => {
                let mut body = transfer_type.to_vec();
                body.extend_from_slice(b"FooBar\r\n");
                self.with_data_connection(DataAction::Send(body))
            }
            b"fgetresume" => self.with_data_connection(DataAction::Send(b"Bar\r\n".to_vec())),
            b"fget_large" => {
                let body: &[u8] = if self.rest_pos == "5368709119" { b"X" } else { b"Y" };
                self.with_data_connection(DataAction::Send(body.to_vec()))
            }
            b"mediumfile" => {
                let mut body = Vec::new();
                for line in 0..150 {
                    body.extend_from_slice(
                        format!("This is line {line} of the test data.\n").as_bytes(),
                    );
                }
                self.with_data_connection(DataAction::Send(body))
            }
            b"/bug73457" | b"no_data_connection" => {
                self.reply(b"150 File status okay; about to open data connection.\r\n");
                Flow::Continue
            }
            b"gh10521" => {
                let reply = format!("425 Can't open data connection ({}).\r\n", self.rest_pos);
                self.reply(reply.as_bytes());
                Flow::Continue
            }
            b"crlf_boundary" => {
                let mut body = vec![b'A'; 4095];
                body.extend_from_slice(b"\r\n");
                body.extend_from_slice(&[b'B'; 10]);
                self.with_data_connection(DataAction::Send(body))
            }
            b"bare_cr" => {
                let mut body = b"line1\r\nba\rre\r\nend".to_vec();
                body.extend_from_slice(&[b'X'; 4078]);
                body.push(b'\r');
                body.extend_from_slice(&[b'Y'; 10]);
                self.with_data_connection(DataAction::Send(body))
            }
            b"trailing_cr" => self.with_data_connection(DataAction::Send(b"trail\r".to_vec())),
            other => {
                let mut reply = b"550 ".to_vec();
                reply.extend_from_slice(other);
                reply.extend_from_slice(b": No such file or directory \r\n");
                self.reply(&reply);
                Flow::Continue
            }
        }
    }

    /// Announces a passive data port: `PASV`, or `EPSV` when `extended`.
    fn passive(&mut self, extended: bool) -> Flow {
        self.pasv = true;
        let port = if self.scenario.bug73457 {
            1234
        } else {
            let listener = if self.scenario.ipv6 {
                TcpListener::bind((Ipv6Addr::LOCALHOST, 0))
            } else {
                TcpListener::bind(("127.0.0.1", 0))
            };
            let Ok(listener) = listener else {
                self.note("!could not bind passive port".to_string());
                return Flow::Exit;
            };
            let port = listener.local_addr().map(|address| address.port()).unwrap_or(0);
            self.pasv_listener = Some(listener);
            port
        };
        let reply = if extended {
            format!("229 Entering Extended Passive Mode (|||{port}|)\r\n")
        } else {
            format!(
                "227 Entering Passive Mode. (127,0,0,1,{},{})\r\n",
                port >> 8,
                port & 0xff
            )
        };
        self.reply(reply.as_bytes());
        Flow::Continue
    }

    /// Dispatches one command of the main loop, in `server.inc` order.
    fn dispatch(&mut self, line: &[u8]) -> Flow {
        let is_path = |byte: u8| byte.is_ascii_alphabetic() || byte == b'.' || byte == b'/';
        let is_name = |byte: u8| is_word(byte) || byte == b' ' || byte == b'\t';
        if self.scenario.bogus {
            let reply = format!("502 Command not implemented ({}).\r\n", self.bogus_commands);
            self.bogus_commands += 1;
            self.reply(reply.as_bytes());
            return Flow::Continue;
        }
        if line == b"HELP\r\n" {
            self.reply(b"214-There is help available for the following commands:\r\n");
            self.reply(b" USER\r\n");
            self.reply(b" HELP\r\n");
            self.reply(b"214 end of list\r\n");
            return Flow::Continue;
        }
        if line == b"HELP HELP\r\n" {
            self.reply(b"214 Syntax: HELP [<SP> <string>] <CRLF>\r\n");
            return Flow::Continue;
        }
        if line == b"PWD\r\n" {
            let reply = format!("257 \"{}\" is current directory.\r\n", self.cwd);
            self.reply(reply.as_bytes());
            return Flow::Continue;
        }
        if line == b"CDUP\r\n" {
            self.change_dir("..");
            self.reply(b"250 CDUP command successful.\r\n");
            return Flow::Continue;
        }
        if line == b"SYST\r\n" {
            if self.scenario.bug27809 {
                self.reply(b"215   OS/400 is the remote operating system. The TCP/IP version is \"V5R2M0\"\r\n");
            } else if self.scenario.bug79100 {
                // No reply at all: the client is expected to time out.
            } else if self.scenario.bug80901 {
                let mut reply = b"\r\n".to_vec();
                reply.extend_from_slice(&[b'*'; 4096]);
                reply.extend_from_slice(b"\r\n");
                self.reply(&reply);
            } else {
                self.reply(b"215 UNIX Type: L8.\r\n");
            }
            return Flow::Continue;
        }
        if line == b"TYPE A\r\n" {
            self.ascii = Some(true);
            self.reply(b"200 OK\r\n");
            return Flow::Continue;
        }
        if line == b"AUTH SSL\r\n" {
            self.ascii = Some(true);
            self.reply(b"500 not supported\r\n");
            return Flow::Continue;
        }
        if line == b"TYPE I\r\n" {
            self.ascii = Some(false);
            self.reply(b"200 OK\r\n");
            return Flow::Continue;
        }
        if line == b"QUIT\r\n" {
            self.reply(b"221 Bye\r\n");
            return Flow::Exit;
        }
        if let Some(tuple) = line.strip_prefix(b"PORT ").and_then(|rest| rest.strip_suffix(b"\r\n")) {
            let fields: Vec<Option<u16>> = tuple
                .split(|byte| *byte == b',')
                .map(|field| std::str::from_utf8(field).ok()?.parse::<u16>().ok())
                .collect();
            if fields.len() == 6 && fields.iter().all(Option::is_some) {
                let n: Vec<u16> = fields.into_iter().flatten().collect();
                let ip = std::net::Ipv4Addr::new(n[0] as u8, n[1] as u8, n[2] as u8, n[3] as u8);
                self.active_peer = Some(SocketAddr::new(ip.into(), (n[4] << 8) + n[5]));
                self.pasv = false;
                self.pasv_listener = None;
                self.reply(b"200 OK.\r\n");
                return Flow::Continue;
            }
        }
        if self.scenario.ipv6 {
            if let Some(argument) =
                line.strip_prefix(b"EPRT ").and_then(|rest| rest.strip_suffix(b"\r\n"))
            {
                let text = String::from_utf8_lossy(argument).to_string();
                let fields: Vec<&str> = text.split('|').collect();
                if fields.len() == 5 {
                    if let (Ok(ip), Ok(port)) =
                        (fields[2].parse::<std::net::IpAddr>(), fields[3].parse::<u16>())
                    {
                        self.active_peer = Some(SocketAddr::new(ip, port));
                        self.pasv = false;
                        self.pasv_listener = None;
                        self.reply(b"200 OK.\r\n");
                        return Flow::Continue;
                    }
                }
            }
        }
        let is_store_name =
            |byte: u8| is_word(byte) || byte == b'/' || byte == b'.' || byte == b'-';
        if self.scenario.reject_uploads && (line.starts_with(b"STOR ") || line.starts_with(b"APPE ")) {
            self.reply(b"550 Upload refused.\r\n");
            return Flow::Continue;
        }
        if let Some(name) = exact_argument(line, b"STOR ", is_store_name) {
            let name = String::from_utf8_lossy(name).to_string();
            return self.with_data_connection(DataAction::Store(name));
        }
        if let Some(name) = exact_argument(line, b"APPE ", is_store_name) {
            let name = String::from_utf8_lossy(name).to_string();
            return self.with_data_connection(DataAction::Append(name));
        }
        if let Some(dir) = exact_argument(line, b"CWD ", is_path) {
            let dir = String::from_utf8_lossy(dir).to_string();
            if self.scenario.bug77680 {
                let reply =
                    format!("550 Directory change to {dir} failed: file does not exist\r\n");
                self.reply(reply.as_bytes());
            } else {
                self.change_dir(&dir);
                self.reply(b"250 CWD command successful.\r\n");
            }
            return Flow::Continue;
        }
        if let Some(argument) = optional_argument(line, b"NLST", is_path) {
            if let Some(dir) = argument {
                if dir == b"bogusdir" || dir == b"/bogusdir" {
                    let mut reply = b"250 ".to_vec();
                    reply.extend_from_slice(dir);
                    reply.extend_from_slice(b": No such file or directory\r\n");
                    self.reply(&reply);
                    return Flow::Continue;
                }
                if self.scenario.bug39458 && dir == b"emptydir" {
                    self.reply(b"226 Transfer complete.\r\n");
                    return Flow::Continue;
                }
            }
            let body = if argument == Some(b"emptydir".as_slice()) {
                Vec::new()
            } else {
                self.scenario
                    .nlst_data
                    .clone()
                    .unwrap_or_else(|| b"file1\r\nfile1\r\nfile\nb0rk\r\n".to_vec())
            };
            return self.with_data_connection(DataAction::Send(body));
        }
        if let Some(dir) = exact_argument(line, b"MKD ", is_path) {
            if self.scenario.bug7216 {
                self.reply(b"257 OK.\r\n");
            } else {
                let reply = format!(
                    "257 \"/path/to/ftproot{}{}\" created.\r\n",
                    self.cwd,
                    String::from_utf8_lossy(dir)
                );
                self.reply(reply.as_bytes());
            }
            return Flow::Continue;
        }
        if line.starts_with(b"USER ") {
            return self.user_auth(line.to_vec());
        }
        if let Some(name) = leading_argument(line, b"MDTM ", is_name) {
            match name {
                b"A" | b"B" => self.reply(b"213 19980615100045.014\r\n"),
                b"C" => self.reply(b"213 19980705132316\r\n"),
                b"19990929043300 File6" => self.reply(b"213 19991005213102\r\n"),
                other => {
                    let mut reply = b"550 No file named \"".to_vec();
                    reply.extend_from_slice(other);
                    reply.extend_from_slice(b"\"\r\n");
                    self.reply(&reply);
                }
            }
            return Flow::Continue;
        }
        if let Some(rest) = line.strip_prefix(b"RETR ") {
            let slashes = take_while(rest, |byte| byte == b'/').len();
            let name = take_while(&rest[slashes..], is_name);
            if !name.is_empty() {
                let matched = rest[..slashes + name.len()].to_vec();
                return self.retrieve(&matched);
            }
        }
        if line.starts_with(b"PASV") && self.scenario.pasv_reply_at_buffer_end {
            let mut reply = b"227 ".to_vec();
            reply.extend_from_slice(&[b'x'; 496]);
            reply.extend_from_slice(b"127,0,0,1,4,210)\r\n");
            self.reply(&reply);
            return Flow::Continue;
        }
        if line.starts_with(b"PASV") {
            return self.passive(false);
        }
        if line.starts_with(b"EPSV") {
            if self.scenario.ipv6 {
                return self.passive(true);
            }
            self.reply(b"550 Extended passive mode not supported.\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"SITE EXEC") {
            self.reply(b"200 OK\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"RMD") {
            self.reply(b"250 OK\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"SITE CHMOD") {
            self.reply(b"200 OK\r\n");
            return Flow::Continue;
        }
        if let Some(name) = leading_argument(line, b"DELE ", is_name) {
            if name == b"file1" {
                self.reply(b"250 Delete successful\r\n");
            } else {
                self.reply(b"550 No such file or directory\r\n");
            }
            return Flow::Continue;
        }
        if let Some(size) = leading_argument(line, b"ALLO ", |byte| byte.is_ascii_digit()) {
            let mut reply = b"200 ".to_vec();
            reply.extend_from_slice(size);
            reply.extend_from_slice(b" bytes allocated\r\n");
            self.reply(&reply);
            return Flow::Continue;
        }
        if line.starts_with(b"LIST www/") {
            return self.with_data_connection(DataAction::Send(
                b"file1\r\nfile1\r\nfile\nb0rk\r\n".to_vec(),
            ));
        }
        if line.starts_with(b"LIST no_exists/") {
            self.reply(b"425 Error establishing connection\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"LIST") && line[4..].iter().all(|byte| byte.is_ascii_whitespace()) {
            let listing = concat!(
                "drwxr-xr-x 1 owner group        0 Jan 01 00:00 .\r\n",
                "drwxr-xr-x 1 owner group        0 Jan 01 00:00 ..\r\n",
                "drwxr-xr-x 1 owner group        0 Jan 01 00:00 www\r\n",
                "drwxr-xr-x 1 owner group        0 Jan 01 00:00 emptydir\r\n",
                "-rw-r--r-- 1 owner group       33 Jan 01 00:00 file1\r\n",
                "-rw-r--r-- 1 owner group        8 Jan 01 00:00 file\r\n",
                "-rw-r--r-- 1 owner group       35 Jan 01 00:00 a story\r\n",
                "-rw-r--r-- 1 owner group       14 Jan 01 00:00 binary data\r\n",
                "-rw-r--r-- 1 owner group       13 Jan 01 00:00 fget\r\n",
                "-rw-r--r-- 1 owner group        5 Jan 01 00:00 fgetresume\r\n",
                "-rw-r--r-- 1 owner group 5368709120 Jan 01 00:00 largefile\r\n",
                "-rw-r--r-- 1 owner group     5100 Jan 01 00:00 mediumfile\r\n",
                "-rw-r--r-- 1 owner group        1 Jan 01 00:00 fget_large\r\n",
                "-rw-r--r-- 1 owner group     4107 Jan 01 00:00 crlf_boundary\r\n",
                "-rw-r--r-- 1 owner group     4096 Jan 01 00:00 bare_cr\r\n",
                "-rw-r--r-- 1 owner group        6 Jan 01 00:00 trailing_cr\r\n",
                "-rw-r--r-- 1 owner group       10 Jan 01 00:00 gh10521\r\n",
                "-rw-r--r-- 1 owner group       10 Jan 01 00:00 pasv\r\n",
                "-rw-r--r-- 1 owner group       10 Jan 01 00:00 bug73457\r\n",
            );
            return self.with_data_connection(DataAction::Send(listing.as_bytes().to_vec()));
        }
        if let Some(position) = leading_argument(line, b"REST ", |byte| byte.is_ascii_digit()) {
            self.rest_pos = String::from_utf8_lossy(position).to_string();
            self.reply(b"350 OK\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"SIZE largefile") {
            self.reply(b"213 5368709120\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"RNFR existing_file") {
            self.reply(b"350 File or directory exists, ready for destination name\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"RNFR nonexisting_file") {
            self.reply(b"550 No such file or directory\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"RNTO nonexisting_file") {
            self.reply(b"250 Rename successful\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"MLSD no_exists/") {
            self.reply(b"425 Error establishing connection\r\n");
            return Flow::Continue;
        }
        if let Some(argument) = optional_argument(line, b"MLSD", is_path) {
            if let Some(dir) = argument {
                if dir == b"bogusdir" || dir == b"/bogusdir" {
                    let mut reply = b"250 ".to_vec();
                    reply.extend_from_slice(dir);
                    reply.extend_from_slice(b": No such file or directory\r\n");
                    self.reply(&reply);
                    return Flow::Continue;
                }
                if self.scenario.bug39458 && dir == b"emptydir" {
                    self.reply(b"226 Transfer complete.\r\n");
                    return Flow::Continue;
                }
            }
            let body = if argument == Some(b"emptydir".as_slice()) {
                Vec::new()
            } else {
                concat!(
                    "modify=20170127230002;perm=flcdmpe;type=cdir;unique=811U4340002;UNIX.group=33;UNIX.mode=0755;UNIX.owner=33; .\r\n",
                    "modify=20170127230002;perm=flcdmpe;type=pdir;unique=811U4340002;UNIX.group=33;UNIX.mode=0755;UNIX.owner=33; ..\r\n",
                    "modify=20170126121225;perm=adfrw;size=4729;type=file;unique=811U4340CB9;UNIX.group=33;UNIX.mode=0644;UNIX.owner=33; foobar\r\n",
                    "fact=val=ue;empty=; path;name\r\n",
                    "no_space\r\n",
                    "no_semi pathname\r\n",
                    "no_eq; pathname\r\n",
                )
                .as_bytes()
                .to_vec()
            };
            return self.with_data_connection(DataAction::Send(body));
        }
        if line.starts_with(b"SIZE /bug73457") || line.starts_with(b"SIZE /pasvbufferend") {
            self.reply(b"213 10\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"SIZE /mdtmnodigits") {
            self.reply(b"213 10 bytes (19991005213102)\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"MDTM /mdtmnodigits") {
            self.reply(b"213 unknown\r\n");
            return Flow::Continue;
        }
        if line.starts_with(b"SITE") {
            self.reply(b"500 Syntax error, command unrecognized.\r\n");
            return Flow::Continue;
        }
        self.dump_and_exit(line)
    }

    /// Serves the control connection until `QUIT`, an error, or the client leaves.
    fn serve(&mut self) {
        self.reply(b"220----- PHP FTP server 0.3 -----\r\n220 Service ready\r\n");
        if let Some(first) = self.read_command(2048) {
            if self.user_auth(first) == Flow::Continue {
                while let Some(line) = self.read_command(4098) {
                    if self.dispatch(&line) == Flow::Exit {
                        break;
                    }
                }
            }
        }
        // PHP closes its TLS stream with a `close_notify` when the server script ends;
        // without it the client's shutdown would see an unexpected end of file.
        if let Some(Wire::Tls(stream)) = self.control.as_mut() {
            stream.conn.send_close_notify();
            let _ = stream.flush();
        }
    }
}
