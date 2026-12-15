//! Purpose:
//! File transfers and directory listings: php-src's `ftp_get()`, `ftp_put()`,
//! `ftp_append()`, `ftp_genlist()` and the "non-blocking" `ftp_nb_*` family, cut
//! into steps at every point where php-src touches the PHP stream.
//!
//! Called from:
//! - `crate::abi`; the prelude drives the steps and performs the stream I/O.
//!
//! Key details:
//! - The bridge never sees a PHP stream. A download hands each received chunk to
//!   the prelude, which writes it with `fwrite()`; an upload receives the bytes
//!   the prelude read. That keeps user stream wrappers, filters and
//!   `php://memory` working, and lets a wrapper re-enter `ftp_*` functions while
//!   `in_use` is set, exactly as it can in PHP.
//! - Each step preserves php-src's order of checks, warnings and state changes,
//!   including its bail paths: a failed step closes the data connection and
//!   clears `in_use` (and `nb`, for the non-blocking family).
//! - The blocking and non-blocking downloads translate ASCII line endings
//!   differently in php-src, and both translations are reproduced.

use crate::net::{POLL_READABLE, POLL_WRITABLE};
use crate::session::{Session, FTP_BUFSIZE, IN_USE_WARNING, TYPE_ASCII};
use elephc_memory_contract::Charge;

/// PHP's `FTP_FAILED`.
pub(crate) const FTP_FAILED: i64 = 0;
/// PHP's `FTP_FINISHED`.
pub(crate) const FTP_FINISHED: i64 = 1;
/// PHP's `FTP_MOREDATA`.
pub(crate) const FTP_MOREDATA: i64 = 2;

/// Blocking download mode: ASCII as PHP up to 8.5 translates it.
pub(crate) const ASCII_STRIP: i64 = 1;
/// Blocking download mode: ASCII as PHP 8.6 translates it.
pub(crate) const ASCII_KEEP_BARE: i64 = 2;

/// Result of one blocking download read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReadStep {
    /// Bytes for the output stream were produced (possibly none after translation).
    Chunk,
    /// The server closed the data connection.
    End,
    /// The read failed; the transfer was already bailed out.
    Failed,
}

/// Result of one non-blocking download step.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NbReadStep {
    /// Another transfer step is running; the caller returns `FTP_FAILED`.
    Busy,
    /// No data arrived within a second; the caller returns `FTP_MOREDATA`.
    NotReady,
    /// Bytes for the output stream were produced; `in_use` stays set until commit.
    Data,
    /// The data connection ended; a trailing byte may still need writing.
    End,
    /// The read failed; the transfer was already bailed out.
    Failed,
}

/// Result of entering one non-blocking upload step.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NbWriteStep {
    /// Another transfer step is running; the caller returns `FTP_FAILED`.
    Busy,
    /// The data connection is not writable yet; the caller returns `FTP_MOREDATA`.
    NotReady,
    /// The caller may send one buffer; `in_use` is set.
    Ready,
    /// No data connection exists; the transfer was abandoned.
    Failed,
}

/// The listing command of `ftp_nlist()`, `ftp_rawlist()` and `ftp_mlsd()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListKind {
    /// `NLST`
    Names,
    /// `LIST`
    Long,
    /// `LIST -R`
    LongRecursive,
    /// `MLSD`
    Machine,
}

impl ListKind {
    /// Returns the command php-src sends for this listing.
    fn command(self) -> &'static [u8] {
        match self {
            ListKind::Names => b"NLST",
            ListKind::Long => b"LIST",
            ListKind::LongRecursive => b"LIST -R",
            ListKind::Machine => b"MLSD",
        }
    }
}

/// Strips carriage returns the way php-src's blocking ASCII download does.
///
/// `CR LF` becomes `LF`, and a `CR` not followed by `LF` inside the same chunk is
/// dropped, including one that ends the chunk.
pub(crate) fn translate_blocking_ascii(chunk: &[u8], out: &mut Vec<u8>) {
    let mut position = 0;
    while position < chunk.len() {
        let Some(offset) = chunk[position..].iter().position(|byte| *byte == b'\r') else {
            break;
        };
        let mut cr = position + offset;
        out.extend_from_slice(&chunk[position..cr]);
        if cr + 1 < chunk.len() && chunk[cr + 1] == b'\n' {
            cr += 1;
            out.push(b'\n');
        }
        position = cr + 1;
    }
    if position < chunk.len() {
        out.extend_from_slice(&chunk[position..]);
    }
}

/// Translates one blocking ASCII chunk the way PHP 8.6 does.
///
/// `CR LF` becomes `LF` even when the pair straddles two chunks, and a `CR` that
/// is not followed by `LF` is kept. `pending` carries a chunk-final `CR` whose
/// fate depends on the next chunk; the caller writes it out if the data ends.
pub(crate) fn translate_blocking_ascii_keeping_bare(
    chunk: &[u8],
    pending: &mut bool,
    out: &mut Vec<u8>,
) {
    let mut position = 0;
    if *pending && !chunk.is_empty() {
        *pending = false;
        if chunk[0] == b'\n' {
            out.push(b'\n');
            position = 1;
        } else {
            out.push(b'\r');
        }
    }
    while position < chunk.len() {
        let Some(offset) = chunk[position..].iter().position(|byte| *byte == b'\r') else {
            break;
        };
        let cr = position + offset;
        if cr + 1 < chunk.len() {
            if chunk[cr + 1] == b'\n' {
                out.extend_from_slice(&chunk[position..cr]);
                out.push(b'\n');
                position = cr + 2;
            } else {
                out.extend_from_slice(&chunk[position..=cr]);
                position = cr + 1;
            }
        } else {
            out.extend_from_slice(&chunk[position..cr]);
            *pending = true;
            position = cr + 1;
        }
    }
    if position < chunk.len() {
        out.extend_from_slice(&chunk[position..]);
    }
}

/// Translates one non-blocking ASCII chunk, carrying `lastch` across chunks.
///
/// Only the `CR` of a `CR LF` pair is removed; a lone `CR` is kept, written when
/// the following byte shows it was not part of a pair.
pub(crate) fn translate_nb_ascii(chunk: &[u8], lastch: &mut u8, out: &mut Vec<u8>) {
    for byte in chunk {
        if *lastch == b'\r' && *byte != b'\n' {
            out.push(b'\r');
        }
        if *byte != b'\r' {
            out.push(*byte);
        }
        *lastch = *byte;
    }
}

impl Session {
    /// PHP 8.4 and later reject reentrant transfers while a callback is active.
    fn transfer_is_busy(&self) -> bool {
        self.php_version >= 80400 && self.in_use
    }

    /// Closes the data connection and clears `in_use`: the `bail` label of the
    /// blocking transfers.
    pub(crate) fn transfer_bail(&mut self) {
        self.data_close();
        self.in_use = false;
    }

    /// Closes the data connection and clears `nb` and `in_use`: the `bail` label
    /// of the non-blocking continuations.
    fn nb_bail(&mut self) -> i64 {
        self.nb = false;
        self.in_use = false;
        self.data_close();
        FTP_FAILED
    }

    /// Sends `REST <position>` and expects `350`.
    fn restart_at(&mut self, position: i64) -> bool {
        let argument = position.to_string().into_bytes();
        if !self.putcmd(b"REST", Some(&argument)) {
            return false;
        }
        self.getresp() && self.resp == 350
    }

    /// Sends a transfer command and expects `150` or `125`.
    fn start_transfer(&mut self, cmd: &[u8], path: &[u8]) -> bool {
        if !self.putcmd(cmd, Some(path)) {
            return false;
        }
        self.getresp() && (self.resp == 150 || self.resp == 125)
    }

    /// Starts a blocking download: `ftp_get()` up to the first read.
    ///
    /// Sets `in_use`, selects the transfer type, opens the data connection,
    /// optionally restarts at `resumepos`, and sends `RETR`.
    pub(crate) fn get_open(&mut self, path: &[u8], transfer_type: i64, resumepos: i64) -> bool {
        if self.transfer_is_busy() {
            self.warn(IN_USE_WARNING);
            return false;
        }
        self.in_use = true;
        self.pending_cr = false;
        let opened = self.set_type(transfer_type)
            && self.getdata()
            && (resumepos <= 0 || self.restart_at(resumepos))
            && self.start_transfer(b"RETR", path)
            && self.data_accept();
        if !opened {
            self.transfer_bail();
        }
        opened
    }

    /// Reads one chunk of a blocking download into `out`.
    ///
    /// `mode` selects the line-ending handling: `ASCII_STRIP` for the translation
    /// of PHP up to 8.5, `ASCII_KEEP_BARE` for PHP 8.6's, and any other value for
    /// a binary transfer whose bytes pass through unchanged. At `End`, `out` holds the carriage return
    /// PHP 8.6 still owes the stream when the data ended on one. A failed read
    /// bails the transfer out before returning.
    pub(crate) fn get_read(&mut self, mode: i64, out: &mut Vec<u8>) -> ReadStep {
        out.clear();
        let mut buffer = [0u8; FTP_BUFSIZE];
        let received = self.data_recv(&mut buffer);
        if received == 0 {
            if self.pending_cr {
                self.pending_cr = false;
                out.push(b'\r');
            }
            return ReadStep::End;
        }
        if received < 0 {
            self.transfer_bail();
            return ReadStep::Failed;
        }
        let chunk = &buffer[..received as usize];
        match mode {
            ASCII_STRIP => translate_blocking_ascii(chunk, out),
            ASCII_KEEP_BARE => {
                let mut pending = self.pending_cr;
                translate_blocking_ascii_keeping_bare(chunk, &mut pending, out);
                self.pending_cr = pending;
            }
            _ => out.extend_from_slice(chunk),
        }
        ReadStep::Chunk
    }

    /// Finishes a blocking download: closes the data connection and expects
    /// `226` or `250`.
    pub(crate) fn get_close(&mut self) -> bool {
        self.data_close();
        let finished = self.getresp() && (self.resp == 226 || self.resp == 250);
        self.in_use = false;
        finished
    }

    /// Starts a blocking upload: `ftp_put()` (`STOR`) or `ftp_append()` (`APPE`)
    /// up to the first write.
    ///
    /// `APPE` never restarts, so `startpos` is ignored for it, as in php-src.
    pub(crate) fn put_open(
        &mut self,
        append: bool,
        path: &[u8],
        transfer_type: i64,
        startpos: i64,
    ) -> bool {
        if self.transfer_is_busy() {
            self.warn(IN_USE_WARNING);
            return false;
        }
        self.in_use = true;
        let cmd: &[u8] = if append { b"APPE" } else { b"STOR" };
        let opened = self.set_type(transfer_type)
            && self.getdata()
            && (append || startpos <= 0 || self.restart_at(startpos))
            && self.start_transfer(cmd, path)
            && self.data_accept();
        if !opened {
            self.transfer_bail();
        }
        opened
    }

    /// Finishes a blocking upload: closes the data connection and expects `226`,
    /// `250` or `200`.
    pub(crate) fn put_close(&mut self) -> bool {
        self.data_close();
        let finished =
            self.getresp() && (self.resp == 226 || self.resp == 250 || self.resp == 200);
        self.in_use = false;
        finished
    }

    /// Runs a directory listing and returns its lines: `ftp_genlist()`.
    ///
    /// Lines are split on `CR LF` only; text after the last `CR LF` is dropped and
    /// each line stops at its first NUL, as php-src's C-string handling does.
    /// `None` is PHP's `false`. A `226` reply to the command itself means an
    /// empty listing without a data connection.
    pub(crate) fn list(&mut self, kind: ListKind, path: &[u8]) -> Option<Vec<Vec<u8>>> {
        if self.transfer_is_busy() {
            self.warn(IN_USE_WARNING);
            return None;
        }
        let started = self.set_type(TYPE_ASCII)
            && self.getdata()
            && self.putcmd(kind.command(), Some(path))
            && self.getresp()
            && (self.resp == 150 || self.resp == 125 || self.resp == 226);
        if !started {
            self.data_close();
            return None;
        }
        if self.resp == 226 {
            self.data_close();
            return Some(Vec::new());
        }
        if !self.data_accept() {
            self.data_close();
            return None;
        }
        let mut listing = Vec::new();
        // php-src buffers a listing in a temp stream bounded by `memory_limit`, so the
        // accumulating listing is charged against it as it grows (a compiled program dies
        // with PHP's memory fatal past the limit); a host that returns refuses with the
        // warning below. The charge is released when this call returns.
        let Some(mut charge) = Charge::new(0) else {
            self.data_close();
            return None;
        };
        let mut buffer = [0u8; FTP_BUFSIZE];
        loop {
            let received = self.data_recv(&mut buffer);
            if received == 0 {
                break;
            }
            if received < 0 {
                self.data_close();
                return None;
            }
            if !charge.grow(received as usize) {
                self.warn(b"FTP listing is too large");
                self.data_close();
                return None;
            }
            listing.extend_from_slice(&buffer[..received as usize]);
        }
        self.data_close();
        // Splitting the listing into lines copies it once more.
        if !charge.grow(listing.len()) {
            self.warn(b"FTP listing is too large");
            return None;
        }
        let mut lines = Vec::new();
        let mut current: Vec<u8> = Vec::new();
        let mut lastch = 0u8;
        for byte in listing {
            if byte == b'\n' && lastch == b'\r' {
                current.pop();
                let end = current.iter().position(|b| *b == 0).unwrap_or(current.len());
                current.truncate(end);
                lines.push(std::mem::take(&mut current));
            } else {
                current.push(byte);
            }
            lastch = byte;
        }
        if !self.getresp() || (self.resp != 226 && self.resp != 250) {
            return None;
        }
        Some(lines)
    }

    /// Starts a non-blocking download: `ftp_nb_get()` up to its first
    /// continuation.
    ///
    /// An unfinished earlier transfer is aborted first by closing its data
    /// connection and consuming its final reply. Unlike the blocking form this
    /// does not set `in_use`; each continuation sets it around its own work.
    pub(crate) fn nb_get_open(&mut self, path: &[u8], transfer_type: i64, resumepos: i64) -> bool {
        if self.transfer_is_busy() {
            self.warn(IN_USE_WARNING);
            return false;
        }
        if self.data.is_some() {
            self.data_close();
            if !self.getresp() || (self.resp != 226 && self.resp != 250) {
                self.data_close();
                return false;
            }
        }
        let opened = self.set_type(transfer_type)
            && self.getdata()
            && (resumepos <= 0 || self.restart_at(resumepos))
            && self.start_transfer(b"RETR", path)
            && self.data_accept();
        if !opened {
            self.data_close();
            return false;
        }
        self.lastch = 0;
        self.nb = true;
        true
    }

    /// Runs one non-blocking download step: the receive half of
    /// `ftp_nb_continue_read()`.
    ///
    /// On `Data` and `End` the bytes in `out` must be written to the stream
    /// before `nb_read_commit` or `nb_read_finish` is called; `in_use` stays set
    /// in between so a re-entrant transfer is refused.
    pub(crate) fn nb_read_step(&mut self, out: &mut Vec<u8>) -> NbReadStep {
        out.clear();
        if self.transfer_is_busy() {
            self.warn(IN_USE_WARNING);
            return NbReadStep::Busy;
        }
        if !self.has_data_channel() {
            self.nb_bail();
            return NbReadStep::Failed;
        }
        if !self.data_ready(POLL_READABLE) {
            return NbReadStep::NotReady;
        }
        self.in_use = true;
        let ascii = self.transfer_type == TYPE_ASCII;
        let mut buffer = [0u8; FTP_BUFSIZE];
        let received = self.data_recv(&mut buffer);
        if received < 0 {
            self.nb_bail();
            return NbReadStep::Failed;
        }
        if received > 0 {
            let chunk = &buffer[..received as usize];
            if ascii {
                let mut lastch = self.lastch;
                translate_nb_ascii(chunk, &mut lastch, out);
                self.lastch = lastch;
            } else {
                out.extend_from_slice(chunk);
            }
            return NbReadStep::Data;
        }
        if ascii && self.lastch == b'\r' {
            out.push(b'\r');
        }
        NbReadStep::End
    }

    /// Completes a `Data` step once the prelude wrote the chunk.
    ///
    /// A short binary write aborts the transfer, as php-src does.
    pub(crate) fn nb_read_commit(&mut self, written: bool) -> i64 {
        if !written {
            return self.nb_bail();
        }
        self.in_use = false;
        FTP_MOREDATA
    }

    /// Completes an `End` step: closes the data connection and expects `226` or
    /// `250`.
    pub(crate) fn nb_read_finish(&mut self) -> i64 {
        self.data_close();
        if !self.getresp() || (self.resp != 226 && self.resp != 250) {
            return self.nb_bail();
        }
        self.nb = false;
        self.in_use = false;
        FTP_FINISHED
    }

    /// Starts a non-blocking upload: `ftp_nb_put()` up to its first continuation.
    pub(crate) fn nb_put_open(&mut self, path: &[u8], transfer_type: i64, startpos: i64) -> bool {
        if self.transfer_is_busy() {
            self.warn(IN_USE_WARNING);
            return false;
        }
        let opened = self.set_type(transfer_type)
            && self.getdata()
            && (startpos <= 0 || self.restart_at(startpos))
            && self.start_transfer(b"STOR", path)
            && self.data_accept();
        if !opened {
            self.data_close();
            return false;
        }
        self.lastch = 0;
        self.nb = true;
        true
    }

    /// Enters one non-blocking upload step: the checks of
    /// `ftp_nb_continue_write()` before it reads the stream.
    pub(crate) fn nb_write_begin(&mut self) -> NbWriteStep {
        if self.transfer_is_busy() {
            self.warn(IN_USE_WARNING);
            return NbWriteStep::Busy;
        }
        if !self.has_data_channel() {
            self.nb_bail();
            return NbWriteStep::Failed;
        }
        if !self.data_ready(POLL_WRITABLE) {
            return NbWriteStep::NotReady;
        }
        self.in_use = true;
        NbWriteStep::Ready
    }

    /// Leaves one non-blocking upload step.
    ///
    /// `sent` reports whether the buffer went out; `end_of_stream` whether the
    /// input stream is exhausted, in which case the transfer is completed and the
    /// final `226` / `250` reply is read.
    pub(crate) fn nb_write_end(&mut self, sent: bool, end_of_stream: bool) -> i64 {
        if !sent {
            self.data_close();
            self.nb = false;
            self.in_use = false;
            return FTP_FAILED;
        }
        if !end_of_stream {
            self.in_use = false;
            return FTP_MOREDATA;
        }
        self.data_close();
        if !self.getresp() || (self.resp != 226 && self.resp != 250) {
            self.data_close();
            self.nb = false;
            self.in_use = false;
            return FTP_FAILED;
        }
        self.nb = false;
        self.in_use = false;
        FTP_FINISHED
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for the two ASCII line-ending translations.
    //!
    //! Called from:
    //! - `cargo test -p elephc-ftp` through Rust's test harness.
    //!
    //! Key details:
    //! - The two translations disagree on a lone carriage return by design; the
    //!   expectations are php-src's observable behavior for each transfer family.

    use super::*;

    /// Runs the blocking translation over each chunk in turn.
    fn blocking(chunks: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for chunk in chunks {
            translate_blocking_ascii(chunk, &mut out);
        }
        out
    }

    /// Runs the non-blocking translation over each chunk and flushes a trailing CR.
    fn non_blocking(chunks: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut lastch = 0;
        for chunk in chunks {
            translate_nb_ascii(chunk, &mut lastch, &mut out);
        }
        if lastch == b'\r' {
            out.push(b'\r');
        }
        out
    }

    /// The blocking download drops every carriage return.
    #[test]
    fn blocking_translation_strips_carriage_returns() {
        assert_eq!(blocking(&[b"a\r\nb\r\n"]), b"a\nb\n");
        assert_eq!(blocking(&[b"a\rb"]), b"ab");
        assert_eq!(blocking(&[b"AAA\r", b"\nBBB"]), b"AAA\nBBB");
        assert_eq!(blocking(&[b"plain"]), b"plain");
        assert_eq!(blocking(&[b"\r\r\n"]), b"\n");
    }

    /// Runs PHP 8.6's blocking translation over each chunk and flushes a pending CR.
    fn blocking_keeping_bare(chunks: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut pending = false;
        for chunk in chunks {
            translate_blocking_ascii_keeping_bare(chunk, &mut pending, &mut out);
        }
        if pending {
            out.push(b'\r');
        }
        out
    }

    /// PHP 8.6's blocking download keeps a carriage return that is not part of CR LF.
    #[test]
    fn blocking_translation_of_php_86_keeps_bare_carriage_returns() {
        assert_eq!(blocking_keeping_bare(&[b"a\r\nb\r\n"]), b"a\nb\n");
        assert_eq!(blocking_keeping_bare(&[b"a\rb"]), b"a\rb");
        assert_eq!(blocking_keeping_bare(&[b"AAA\r", b"\nBBB"]), b"AAA\nBBB");
        assert_eq!(blocking_keeping_bare(&[b"AAA\r", b"BBB"]), b"AAA\rBBB");
        assert_eq!(blocking_keeping_bare(&[b"tail\r"]), b"tail\r");
        assert_eq!(blocking_keeping_bare(&[b"\r", b"\r", b"\n"]), b"\r\n");
    }

    /// The non-blocking download keeps a carriage return that is not part of CR LF.
    #[test]
    fn non_blocking_translation_keeps_lone_carriage_returns() {
        assert_eq!(non_blocking(&[b"a\r\nb\r\n"]), b"a\nb\n");
        assert_eq!(non_blocking(&[b"a\rb"]), b"a\rb");
        assert_eq!(non_blocking(&[b"AAA\r", b"\nBBB"]), b"AAA\nBBB");
        assert_eq!(non_blocking(&[b"tail\r"]), b"tail\r");
        assert_eq!(non_blocking(&[b"\r\r\n"]), b"\r\n");
    }
}
