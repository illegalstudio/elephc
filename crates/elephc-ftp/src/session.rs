//! Purpose:
//! The FTP control connection: php-src's `ftpbuf_t` and every `ftp.c` routine that
//! exchanges one command and one reply (login, directory commands, SIZE, MDTM,
//! SITE, QUIT), plus the reply reader those routines share.
//!
//! Called from:
//! - `crate::abi`, one exported entry point per routine.
//! - `crate::data` and `crate::transfer`, which add the data-connection half of
//!   the same `Session`.
//!
//! Key details:
//! - `inbuf` is a fixed 4096-byte buffer handled with php-src's exact pointer
//!   arithmetic. Reply text is a C string inside it, so warnings and results stop
//!   at the first NUL, an over-long line fails the way php-src's does, and a
//!   routine that fails before sending leaves the previous reply visible.
//! - Commands are formatted with `%s` semantics (`crate::net::cstr`) while the
//!   length check uses the full PHP string length, matching `ftp_putcmd`.
//! - Warnings php-src raises from inside `ftp.c` are queued on `warnings`; the
//!   prelude replays them under the calling PHP function's name.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Instant;

use crate::channel::Channel;
use crate::data::DataConnection;
use crate::net::{connect_host, cstr, errno, strerror};
use crate::tls::TlsContext;

/// php-src's `FTP_BUFSIZE`: the control reply buffer and the transfer chunk size.
pub(crate) const FTP_BUFSIZE: usize = 4096;

/// Most lines one reply (or one `ftp_raw()` answer) may span.
///
/// php-src reads an endless `NNN-` continuation sequence forever, one 4096-byte
/// line at a time. Real multi-line replies (`HELP`, `FEAT`, banners) are a few
/// dozen lines, so 1000 is generous while bounding a hostile server to about 4 MB.
pub(crate) const MAX_REPLY_LINES: usize = 1000;

/// `FTPTYPE_ASCII`, also the value of PHP's `FTP_ASCII` / `FTP_TEXT`.
pub(crate) const TYPE_ASCII: i64 = 1;

/// `FTPTYPE_IMAGE`, also the value of PHP's `FTP_BINARY` / `FTP_IMAGE`.
pub(crate) const TYPE_IMAGE: i64 = 2;

/// The warning php-src raises when a transfer is started inside another transfer.
pub(crate) const IN_USE_WARNING: &[u8] = b"FTP\\Connection is already in use";

/// One FTP connection: the Rust form of php-src's `ftpbuf_t`.
pub(crate) struct Session {
    /// Control connection (`fd`, plus `ssl_handle` once TLS is active).
    pub(crate) control: Channel,
    /// Local address of the control connection, used for `PORT` / `EPRT`.
    pub(crate) localaddr: SocketAddr,
    /// Last reply code.
    pub(crate) resp: i32,
    /// Last reply text, NUL-terminated inside the buffer.
    inbuf: Box<[u8; FTP_BUFSIZE]>,
    /// Offset in `inbuf` of bytes received after the last returned line.
    extra: Option<usize>,
    /// Number of bytes at `extra`.
    extralen: usize,
    /// Cached `PWD` result.
    pwd: Option<Vec<u8>>,
    /// Cached `SYST` result.
    syst: Option<Vec<u8>>,
    /// Transfer type last accepted by the server; `0` before any `TYPE`.
    pub(crate) transfer_type: i64,
    /// Passive mode state: `0` off, `1` requested, `2` address ready.
    pub(crate) pasv: i32,
    /// Address the next passive data connection goes to.
    pub(crate) pasvaddr: Option<SocketAddr>,
    /// `FTP_TIMEOUT_SEC`.
    pub(crate) timeout_sec: i64,
    /// `FTP_AUTOSEEK`.
    pub(crate) autoseek: bool,
    /// `FTP_USEPASVADDRESS`.
    pub(crate) usepasvaddress: bool,
    /// The open data connection, if any.
    pub(crate) data: Option<DataConnection>,
    /// A non-blocking transfer is in progress.
    pub(crate) nb: bool,
    /// A transfer step is running; blocks re-entrant transfers and `ftp_close()`.
    pub(crate) in_use: bool,
    /// Last byte of the previous non-blocking ASCII chunk.
    pub(crate) lastch: u8,
    /// A blocking PHP 8.6 ASCII download ended its last chunk on a carriage return.
    pub(crate) pending_cr: bool,
    /// The connection was opened with `ftp_ssl_connect()`.
    pub(crate) use_ssl: bool,
    /// Data connections are protected (`PROT P` accepted, or `AUTH SSL`).
    pub(crate) use_ssl_for_data: bool,
    /// The server only accepted the legacy `AUTH SSL`.
    pub(crate) old_ssl: bool,
    /// TLS configuration shared with data connections once the handshake ran.
    pub(crate) tls: Option<TlsContext>,
    /// `PHP_VERSION_ID` of the compiled program's profile, for wording that changed
    /// between PHP versions.
    pub(crate) php_version: i64,
    /// Warnings raised since the prelude last drained them.
    pub(crate) warnings: Vec<Vec<u8>>,
    /// End of the time budget of the multi-line reply being read, if any.
    reply_deadline: Option<Instant>,
}

/// Reports whether `byte` is an ASCII decimal digit (`isdigit` in the C locale).
fn is_digit(byte: u8) -> bool {
    byte.is_ascii_digit()
}

/// Reports whether `byte` is C `isspace` whitespace.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// Parses a leading integer the way `strtoll(text, NULL, 10)` does.
///
/// Leading whitespace and one sign are accepted, parsing stops at the first
/// non-digit, no digits yields `0`, and overflow saturates.
pub(crate) fn c_strtoll(text: &[u8]) -> i64 {
    let mut index = 0;
    while index < text.len() && is_space(text[index]) {
        index += 1;
    }
    let mut negative = false;
    if index < text.len() && (text[index] == b'+' || text[index] == b'-') {
        negative = text[index] == b'-';
        index += 1;
    }
    let mut value: i64 = 0;
    let mut overflow = false;
    while index < text.len() && is_digit(text[index]) {
        let digit = i64::from(text[index] - b'0');
        value = match value.checked_mul(10).and_then(|scaled| {
            if negative {
                scaled.checked_sub(digit)
            } else {
                scaled.checked_add(digit)
            }
        }) {
            Some(next) => next,
            None => {
                overflow = true;
                break;
            }
        };
        index += 1;
    }
    if overflow {
        return if negative { i64::MIN } else { i64::MAX };
    }
    value
}

/// Scans one `%<width>d` conversion of `sscanf` at `*position`.
///
/// Skips leading whitespace, accepts one sign inside the width, and returns
/// `None` on a matching failure (no digit), leaving `*position` unspecified.
fn scan_decimal(text: &[u8], position: &mut usize, width: usize) -> Option<i64> {
    while *position < text.len() && is_space(text[*position]) {
        *position += 1;
    }
    let mut remaining = width;
    let mut negative = false;
    if remaining > 0
        && *position < text.len()
        && (text[*position] == b'+' || text[*position] == b'-')
    {
        negative = text[*position] == b'-';
        *position += 1;
        remaining -= 1;
    }
    let mut value: i64 = 0;
    let mut digits = 0;
    while remaining > 0 && *position < text.len() && is_digit(text[*position]) {
        value = value
            .wrapping_mul(10)
            .wrapping_add(i64::from(text[*position] - b'0'));
        *position += 1;
        remaining -= 1;
        digits += 1;
    }
    if digits == 0 {
        return None;
    }
    Some(if negative { value.wrapping_neg() } else { value })
}

/// Parses `%lu,%lu,%lu,%lu,%lu,%lu` and returns the conversions that matched.
fn scan_pasv_tuple(text: &[u8]) -> Vec<u64> {
    let mut values = Vec::with_capacity(6);
    let mut position = 0;
    for index in 0..6 {
        let Some(value) = scan_decimal(text, &mut position, usize::MAX) else {
            break;
        };
        values.push(value as u64);
        if index == 5 {
            break;
        }
        if position >= text.len() || text[position] != b',' {
            break;
        }
        position += 1;
    }
    values
}

impl Session {
    /// Opens the control connection and reads the `220` greeting: `ftp_open()`.
    ///
    /// `port` is PHP's argument: php-src narrows it to `short`, and `0` selects
    /// port 21. `php_version` is the profile's `PHP_VERSION_ID`. Warnings raised
    /// while connecting are appended to `warnings` because no session exists yet
    /// to own them.
    pub(crate) fn open(
        host: &[u8],
        port: i64,
        timeout_sec: i64,
        use_ssl: bool,
        php_version: i64,
        warnings: &mut Vec<Vec<u8>>,
    ) -> Option<Session> {
        let narrowed = port as i16;
        let port = if narrowed == 0 { 21 } else { narrowed as u16 };
        let stream = connect_host(host, port, timeout_sec, warnings)?;
        let localaddr = match stream.local_addr() {
            Ok(address) => address,
            Err(error) => {
                let code = error.raw_os_error().unwrap_or_else(errno);
                let mut message = b"getsockname failed: ".to_vec();
                message.extend_from_slice(&strerror(code));
                message.extend_from_slice(format!(" ({code})").as_bytes());
                warnings.push(message);
                return None;
            }
        };
        let mut session = Session {
            control: Channel::plain(stream),
            localaddr,
            resp: 0,
            inbuf: Box::new([0u8; FTP_BUFSIZE]),
            extra: None,
            extralen: 0,
            pwd: None,
            syst: None,
            transfer_type: 0,
            pasv: 0,
            pasvaddr: None,
            timeout_sec,
            autoseek: true,
            usepasvaddress: true,
            data: None,
            nb: false,
            in_use: false,
            lastch: 0,
            pending_cr: false,
            use_ssl,
            use_ssl_for_data: false,
            old_ssl: false,
            tls: None,
            php_version,
            warnings: Vec::new(),
            reply_deadline: None,
        };
        if !session.getresp() || session.resp != 220 {
            warnings.append(&mut session.warnings);
            return None;
        }
        Some(session)
    }

    /// Returns the poll budget php-src derives from `timeout_sec * 1000`.
    ///
    /// The product is narrowed to C `int` exactly as php-src passes it, so an
    /// overflowing timeout becomes an unbounded wait rather than a short one.
    ///
    /// While a multi-line reply is being read the budget is whatever is left of
    /// the reply's single time allowance (one timeout for the whole reply), never
    /// more than the plain per-read budget.
    pub(crate) fn timeout_ms(&self) -> i32 {
        let base = self.timeout_sec.wrapping_mul(1000) as i32;
        match self.reply_deadline {
            Some(deadline) if base > 0 => deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(base as u128) as i32,
            _ => base,
        }
    }

    /// Reports whether the current reply has used up its time allowance, queueing
    /// the C library's `ETIMEDOUT` text like a timed-out read does.
    fn reply_expired(&mut self) -> bool {
        let expired = self.reply_deadline.is_some_and(|deadline| Instant::now() >= deadline);
        if expired {
            self.warnings.push(strerror(libc::ETIMEDOUT));
        }
        expired
    }

    /// Starts the one-timeout allowance for a whole (possibly multi-line) reply.
    fn begin_reply(&mut self) {
        let base = self.timeout_sec.wrapping_mul(1000) as i32;
        self.reply_deadline = (base > 0)
            .then(|| Instant::now() + std::time::Duration::from_millis(base as u64));
    }

    /// Returns the last reply text as the C string php-src reads from `inbuf`.
    pub(crate) fn response(&self) -> &[u8] {
        cstr(&self.inbuf[..])
    }

    /// Queues one warning for the prelude to raise.
    pub(crate) fn warn(&mut self, message: &[u8]) {
        self.warnings.push(message.to_vec());
    }

    /// Sends `cmd args\r\n`, or `cmd\r\n` when `args` is absent or empty: `ftp_putcmd()`.
    ///
    /// Refuses a command or argument containing CR or LF and a line that would
    /// not fit the 4096-byte buffer. Clears the previous reply before sending.
    pub(crate) fn putcmd(&mut self, cmd: &[u8], args: Option<&[u8]>) -> bool {
        let cmd_text = cstr(cmd);
        if cmd_text.iter().any(|byte| *byte == b'\r' || *byte == b'\n') {
            return false;
        }
        let mut line = Vec::with_capacity(cmd_text.len() + 2);
        match args {
            Some(args) if args.first().is_some_and(|byte| *byte != 0) => {
                if cmd.len() + args.len() + 4 > FTP_BUFSIZE {
                    return false;
                }
                let args_text = cstr(args);
                if args_text.iter().any(|byte| *byte == b'\r' || *byte == b'\n') {
                    return false;
                }
                line.extend_from_slice(cmd_text);
                line.push(b' ');
                line.extend_from_slice(args_text);
            }
            _ => {
                if cmd.len() + 3 > FTP_BUFSIZE {
                    return false;
                }
                line.extend_from_slice(cmd_text);
            }
        }
        line.extend_from_slice(b"\r\n");
        self.inbuf[0] = 0;
        self.extra = None;
        let timeout = self.timeout_ms();
        self.control.send(&line, timeout, &mut self.warnings)
    }

    /// Reads one reply line into `inbuf`, without its terminator: `ftp_readline()`.
    ///
    /// Bytes received past the terminator stay in the buffer for the next call.
    /// Fails when the connection ends, a wait times out, or a line does not fit.
    pub(crate) fn readline(&mut self) -> bool {
        let mut size: isize = FTP_BUFSIZE as isize;
        let mut rcvd: isize = 0;
        if let Some(extra) = self.extra {
            self.inbuf.copy_within(extra..extra + self.extralen, 0);
            rcvd = self.extralen as isize;
        }
        let mut data: usize = 0;
        loop {
            size -= rcvd;
            let mut eol = data;
            while rcvd > 0 {
                if self.inbuf[eol] == b'\r' {
                    self.inbuf[eol] = 0;
                    let mut extra = eol + 1;
                    if rcvd > 1 && self.inbuf[eol + 1] == b'\n' {
                        extra += 1;
                        rcvd -= 1;
                    }
                    rcvd -= 1;
                    self.extralen = rcvd as usize;
                    self.extra = if rcvd == 0 { None } else { Some(extra) };
                    return true;
                } else if self.inbuf[eol] == b'\n' {
                    self.inbuf[eol] = 0;
                    rcvd -= 1;
                    self.extralen = rcvd as usize;
                    self.extra = if rcvd == 0 { None } else { Some(eol + 1) };
                    return true;
                }
                rcvd -= 1;
                eol += 1;
            }
            data = eol;
            if size < 2 {
                self.inbuf[data] = 0;
                return false;
            }
            let timeout = self.timeout_ms();
            let room = (size - 1) as usize;
            rcvd = self
                .control
                .recv(&mut self.inbuf[data..data + room], timeout, &mut self.warnings);
            if rcvd < 1 {
                self.inbuf[data] = 0;
                return false;
            }
        }
    }

    /// Reads one complete reply and stores its code and text: `ftp_getresp()`.
    ///
    /// Continuation lines are skipped until a line starts with three digits and a
    /// space; the text after that prefix becomes the reply text.
    ///
    /// A reply longer than `MAX_REPLY_LINES` lines, or slower than one timeout in
    /// total, fails like a dropped connection does (php-src has no such bound).
    pub(crate) fn getresp(&mut self) -> bool {
        self.resp = 0;
        self.begin_reply();
        let mut lines = 0usize;
        loop {
            if !self.readline() {
                self.reply_deadline = None;
                return false;
            }
            if is_digit(self.inbuf[0])
                && is_digit(self.inbuf[1])
                && is_digit(self.inbuf[2])
                && self.inbuf[3] == b' '
            {
                break;
            }
            lines += 1;
            if lines >= MAX_REPLY_LINES {
                self.reply_deadline = None;
                self.warn(b"FTP reply has too many lines");
                return false;
            }
            if self.reply_expired() {
                self.reply_deadline = None;
                return false;
            }
        }
        self.reply_deadline = None;
        self.resp = 100 * i32::from(self.inbuf[0] - b'0')
            + 10 * i32::from(self.inbuf[1] - b'0')
            + i32::from(self.inbuf[2] - b'0');
        self.inbuf.copy_within(4..FTP_BUFSIZE, 0);
        if let Some(extra) = self.extra {
            self.extra = Some(extra - 4);
        }
        true
    }

    /// Sends one command and reports whether the reply code is in `accepted`.
    fn command(&mut self, cmd: &[u8], args: Option<&[u8]>, accepted: &[i32]) -> bool {
        if !self.putcmd(cmd, args) {
            return false;
        }
        self.getresp() && accepted.contains(&self.resp)
    }

    /// Logs in, negotiating TLS first on an `ftp_ssl_connect()` session: `ftp_login()`.
    pub(crate) fn login(&mut self, user: &[u8], pass: &[u8]) -> bool {
        if self.use_ssl && !self.control.is_tls() {
            if !self.putcmd(b"AUTH", Some(b"TLS")) {
                return false;
            }
            if !self.getresp() {
                return false;
            }
            if self.resp != 234 {
                if !self.putcmd(b"AUTH", Some(b"SSL")) {
                    return false;
                }
                if !self.getresp() {
                    return false;
                }
                if self.resp != 334 {
                    return false;
                }
                self.old_ssl = true;
                self.use_ssl_for_data = true;
            }
            let peer = self
                .control
                .stream()
                .peer_addr()
                .map(|address| address.ip())
                .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
            let Some(context) = TlsContext::new(peer) else {
                self.warn(b"Failed to create the SSL context");
                return false;
            };
            let timeout = self.timeout_ms();
            if !self.control.handshake(&context, timeout) {
                self.warn(b"SSL/TLS handshake failed");
                return false;
            }
            self.tls = Some(context);
            if !self.old_ssl {
                if !self.putcmd(b"PBSZ", Some(b"0")) {
                    return false;
                }
                if !self.getresp() {
                    return false;
                }
                if !self.putcmd(b"PROT", Some(b"P")) {
                    return false;
                }
                if !self.getresp() {
                    return false;
                }
                self.use_ssl_for_data = (200..=299).contains(&self.resp);
            }
        }
        if !self.putcmd(b"USER", Some(user)) {
            return false;
        }
        if !self.getresp() {
            return false;
        }
        if self.resp == 230 {
            return true;
        }
        if self.resp != 331 {
            return false;
        }
        if !self.putcmd(b"PASS", Some(pass)) {
            return false;
        }
        if !self.getresp() {
            return false;
        }
        self.resp == 230
    }

    /// Returns the remote system type, cached after the first reply: `ftp_syst()`.
    pub(crate) fn syst(&mut self) -> Option<Vec<u8>> {
        if let Some(syst) = &self.syst {
            return Some(syst.clone());
        }
        if !self.command(b"SYST", None, &[215]) {
            return None;
        }
        let text = self.response();
        let start = text.iter().position(|byte| *byte != b' ').unwrap_or(text.len());
        let rest = &text[start..];
        let end = rest.iter().position(|byte| *byte == b' ').unwrap_or(rest.len());
        let syst = rest[..end].to_vec();
        self.syst = Some(syst.clone());
        Some(syst)
    }

    /// Returns the working directory, cached until it changes: `ftp_pwd()`.
    pub(crate) fn pwd(&mut self) -> Option<Vec<u8>> {
        if let Some(pwd) = &self.pwd {
            return Some(pwd.clone());
        }
        if !self.command(b"PWD", None, &[257]) {
            return None;
        }
        let text = self.response();
        let open = text.iter().position(|byte| *byte == b'"')?;
        let quoted = &text[open + 1..];
        let close = quoted.iter().rposition(|byte| *byte == b'"')?;
        let pwd = quoted[..close].to_vec();
        self.pwd = Some(pwd.clone());
        Some(pwd)
    }

    /// Runs `SITE EXEC <cmd>`: `ftp_exec()`.
    pub(crate) fn exec(&mut self, cmd: &[u8]) -> bool {
        self.command(b"SITE EXEC", Some(cmd), &[200])
    }

    /// Sends an arbitrary command and collects its reply lines: `ftp_raw()`.
    ///
    /// `None` is PHP's `null` (the command could not be sent). Reading stops at
    /// the first line that ends a reply, or silently when the connection ends.
    pub(crate) fn raw(&mut self, cmd: &[u8]) -> Option<Vec<Vec<u8>>> {
        if !self.putcmd(cmd, None) {
            return None;
        }
        let mut lines = Vec::new();
        self.begin_reply();
        while self.readline() {
            lines.push(self.response().to_vec());
            if is_digit(self.inbuf[0])
                && is_digit(self.inbuf[1])
                && is_digit(self.inbuf[2])
                && self.inbuf[3] == b' '
            {
                break;
            }
            if lines.len() >= MAX_REPLY_LINES {
                self.warn(b"FTP reply has too many lines");
                self.reply_deadline = None;
                return None;
            }
            if self.reply_expired() {
                break;
            }
        }
        self.reply_deadline = None;
        Some(lines)
    }

    /// Changes the working directory: `ftp_chdir()`.
    pub(crate) fn chdir(&mut self, dir: &[u8]) -> bool {
        self.pwd = None;
        self.command(b"CWD", Some(dir), &[250])
    }

    /// Changes to the parent directory: `ftp_cdup()`.
    pub(crate) fn cdup(&mut self) -> bool {
        self.pwd = None;
        self.command(b"CDUP", None, &[250])
    }

    /// Creates a directory and returns the path the server reports: `ftp_mkdir()`.
    ///
    /// A `257` reply without a quoted path returns `dir` itself; an unterminated
    /// quote is a failure.
    pub(crate) fn mkdir(&mut self, dir: &[u8]) -> Option<Vec<u8>> {
        if !self.command(b"MKD", Some(dir), &[257]) {
            return None;
        }
        let text = self.response();
        let Some(open) = text.iter().position(|byte| *byte == b'"') else {
            return Some(dir.to_vec());
        };
        let quoted = &text[open + 1..];
        let close = quoted.iter().rposition(|byte| *byte == b'"')?;
        Some(quoted[..close].to_vec())
    }

    /// Removes a directory: `ftp_rmdir()`.
    pub(crate) fn rmdir(&mut self, dir: &[u8]) -> bool {
        self.command(b"RMD", Some(dir), &[250])
    }

    /// Runs `SITE CHMOD <octal> <filename>`: `ftp_chmod()`.
    ///
    /// An empty filename fails before anything is sent, leaving the previous
    /// reply text in place just as php-src does.
    pub(crate) fn chmod(&mut self, mode: i64, filename: &[u8]) -> bool {
        if filename.is_empty() {
            return false;
        }
        let mut argument = format!("CHMOD {:o} ", mode as i32 as u32).into_bytes();
        argument.extend_from_slice(cstr(filename));
        self.command(b"SITE", Some(&argument), &[200])
    }

    /// Runs `ALLO <size>`: `ftp_alloc()`.
    ///
    /// Returns the success flag and, once the server replied, its reply text.
    pub(crate) fn alloc(&mut self, size: i64) -> (bool, Option<Vec<u8>>) {
        if size <= 0 {
            return (false, None);
        }
        let argument = size.to_string().into_bytes();
        if !self.putcmd(b"ALLO", Some(&argument)) {
            return (false, None);
        }
        if !self.getresp() {
            return (false, None);
        }
        let response = self.response().to_vec();
        ((200..300).contains(&self.resp), Some(response))
    }

    /// Sets the transfer type unless the server already uses it: `ftp_type()`.
    pub(crate) fn set_type(&mut self, transfer_type: i64) -> bool {
        if transfer_type == self.transfer_type {
            return true;
        }
        let letter: &[u8] = match transfer_type {
            TYPE_ASCII => b"A",
            TYPE_IMAGE => b"I",
            _ => return false,
        };
        if !self.command(b"TYPE", Some(letter), &[200]) {
            return false;
        }
        self.transfer_type = transfer_type;
        true
    }

    /// Turns passive mode on or off, asking the server for an address when
    /// turning it on: `ftp_pasv()`.
    ///
    /// An IPv6 control connection tries `EPSV` first. `PASV` supplies the port,
    /// and the address too unless `FTP_USEPASVADDRESS` is off.
    pub(crate) fn set_pasv(&mut self, enable: bool) -> bool {
        if enable && self.pasv == 2 {
            return true;
        }
        self.pasv = 0;
        if !enable {
            return true;
        }
        let Ok(peer) = self.control.stream().peer_addr() else {
            return false;
        };
        if let SocketAddr::V6(mut peer_v6) = peer {
            if !self.putcmd(b"EPSV", None) {
                return false;
            }
            if !self.getresp() {
                return false;
            }
            if self.resp == 229 {
                let text = self.response();
                let Some(open) = text.iter().position(|byte| *byte == b'(') else {
                    return false;
                };
                let mut position = open + 1;
                let delimiter = text.get(position).copied().unwrap_or(0);
                let mut seen = 0;
                while position < text.len() && seen < 3 {
                    if text[position] == delimiter {
                        seen += 1;
                    }
                    position += 1;
                }
                let Some(port) = scan_decimal(text, &mut position, usize::MAX) else {
                    return false;
                };
                if text.get(position).copied().unwrap_or(0) != delimiter {
                    return false;
                }
                peer_v6.set_port(port as u16);
                self.pasvaddr = Some(SocketAddr::V6(peer_v6));
                self.pasv = 2;
                return true;
            }
        }
        if !self.command(b"PASV", None, &[227]) {
            return false;
        }
        let text = self.response();
        let start = text.iter().position(|byte| is_digit(*byte)).unwrap_or(text.len());
        let tuple = scan_pasv_tuple(&text[start..]);
        if tuple.len() != 6 {
            return false;
        }
        let bytes: Vec<u8> = tuple.iter().map(|value| *value as u8).collect();
        let port = u16::from_be_bytes([bytes[4], bytes[5]]);
        let address = match peer {
            SocketAddr::V4(peer_v4) => {
                let ip = if self.usepasvaddress {
                    Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3])
                } else {
                    *peer_v4.ip()
                };
                SocketAddr::new(IpAddr::V4(ip), port)
            }
            SocketAddr::V6(mut peer_v6) => {
                peer_v6.set_port(port);
                SocketAddr::V6(peer_v6)
            }
        };
        self.pasvaddr = Some(address);
        self.pasv = 2;
        true
    }

    /// Returns the size of a remote file, or `-1`: `ftp_size()`.
    pub(crate) fn size(&mut self, path: &[u8]) -> i64 {
        if !self.set_type(TYPE_IMAGE) {
            return -1;
        }
        if !self.command(b"SIZE", Some(path), &[213]) {
            return -1;
        }
        c_strtoll(self.response())
    }

    /// Returns the modification time of a remote file as a Unix timestamp, or
    /// `-1`: `ftp_mdtm()`.
    ///
    /// The reply is a UTC `YYYYMMDDhhmmss`. php-src converts it with the C
    /// library's `mktime` and the current GMT offset; the same calls are made
    /// here so the result agrees with PHP in every time zone.
    pub(crate) fn mdtm(&mut self, path: &[u8]) -> i64 {
        if !self.command(b"MDTM", Some(path), &[213]) {
            return -1;
        }
        let text = self.response();
        let start = text.iter().position(|byte| is_digit(*byte)).unwrap_or(text.len());
        let text = &text[start..];
        let mut position = 0;
        let mut fields = [0i64; 6];
        for (index, width) in [4usize, 2, 2, 2, 2, 2].into_iter().enumerate() {
            match scan_decimal(text, &mut position, width) {
                Some(value) => fields[index] = value,
                None => return -1,
            }
        }
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = (fields[0] - 1900) as libc::c_int;
        tm.tm_mon = (fields[1] - 1) as libc::c_int;
        tm.tm_mday = fields[2] as libc::c_int;
        tm.tm_hour = fields[3] as libc::c_int;
        tm.tm_min = fields[4] as libc::c_int;
        tm.tm_sec = fields[5] as libc::c_int;
        tm.tm_isdst = -1;
        let now = unsafe { libc::time(std::ptr::null_mut()) };
        let mut gmt: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::gmtime_r(&now, &mut gmt) }.is_null() {
            return -1;
        }
        gmt.tm_isdst = -1;
        let offset = now - unsafe { libc::mktime(&mut gmt) };
        tm.tm_sec = tm.tm_sec.wrapping_add(offset as libc::c_int);
        tm.tm_isdst = gmt.tm_isdst;
        i64::from(unsafe { libc::mktime(&mut tm) })
    }

    /// Deletes a remote file: `ftp_delete()`.
    pub(crate) fn delete(&mut self, path: &[u8]) -> bool {
        self.command(b"DELE", Some(path), &[250])
    }

    /// Renames a remote file with `RNFR` / `RNTO`: `ftp_rename()`.
    pub(crate) fn rename(&mut self, source: &[u8], destination: &[u8]) -> bool {
        if !self.command(b"RNFR", Some(source), &[350]) {
            return false;
        }
        self.command(b"RNTO", Some(destination), &[250])
    }

    /// Runs `SITE <cmd>` and accepts any `2xx` reply: `ftp_site()`.
    pub(crate) fn site(&mut self, cmd: &[u8]) -> bool {
        if !self.putcmd(b"SITE", Some(cmd)) {
            return false;
        }
        self.getresp() && (200..300).contains(&self.resp)
    }

    /// Sends `QUIT` and expects `221`: `ftp_quit()`.
    pub(crate) fn quit(&mut self) -> bool {
        if !self.command(b"QUIT", None, &[221]) {
            return false;
        }
        self.pwd = None;
        true
    }

    /// Closes the data and control connections: the socket half of `ftp_close()`.
    ///
    /// A TLS control connection is shut down bidirectionally first. The sockets
    /// themselves close when the session is dropped.
    pub(crate) fn close(&mut self) {
        self.data_close();
        self.control.shutdown_tls(&mut self.warnings);
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for the C-compatible parsers the reply handlers rely on.
    //!
    //! Called from:
    //! - `cargo test -p elephc-ftp` through Rust's test harness.
    //!
    //! Key details:
    //! - Expected values were taken from the C library functions these mirror.

    use super::*;

    /// `strtoll` semantics: whitespace, sign, trailing garbage, saturation.
    #[test]
    fn strtoll_matches_the_c_library() {
        assert_eq!(c_strtoll(b"5368709120"), 5368709120);
        assert_eq!(c_strtoll(b"  42 bytes"), 42);
        assert_eq!(c_strtoll(b"-7"), -7);
        assert_eq!(c_strtoll(b"+7x"), 7);
        assert_eq!(c_strtoll(b"none"), 0);
        assert_eq!(c_strtoll(b""), 0);
        assert_eq!(c_strtoll(b"99999999999999999999"), i64::MAX);
        assert_eq!(c_strtoll(b"-99999999999999999999"), i64::MIN);
    }

    /// `%4d%2d...` consumes exactly the declared widths.
    #[test]
    fn fixed_width_scan_splits_a_timestamp() {
        let text = b"19980615100045.014";
        let mut position = 0;
        let mut fields = Vec::new();
        for width in [4usize, 2, 2, 2, 2, 2] {
            fields.push(scan_decimal(text, &mut position, width).unwrap());
        }
        assert_eq!(fields, vec![1998, 6, 15, 10, 0, 45]);
        let mut position = 0;
        assert_eq!(scan_decimal(b"unknown", &mut position, 4), None);
    }

    /// The `PASV` tuple needs six comma-separated numbers.
    #[test]
    fn pasv_tuple_needs_six_numbers() {
        assert_eq!(scan_pasv_tuple(b"127,0,0,1,4,210)"), vec![127, 0, 0, 1, 4, 210]);
        assert_eq!(scan_pasv_tuple(b"127,0,0,1,4").len(), 5);
        assert_eq!(scan_pasv_tuple(b"127.0.0.1").len(), 1);
        assert!(scan_pasv_tuple(b"").is_empty());
    }
}
