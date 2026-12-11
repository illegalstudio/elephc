//! Purpose:
//! Drives compiled readline programs through a real pseudo-terminal and compares the
//! screen they leave with the one PHP 8.5.10 built with GNU Readline 8.3 leaves for the
//! same keys.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext readline_terminal` through Rust's test harness.
//!
//! Key details:
//! - Each expected transcript is the raw terminal output PHP produced under a pty of
//!   24 rows and 80 columns (or the width the test names), with `TERM=xterm-256color`.
//!   Both transcripts are rendered by the same small terminal model and the visible rows
//!   are compared, so redraw strategies may differ while the result may not.
//! - Keys are sent one chunk at a time: the first once the editor has switched on
//!   bracketed paste (the terminal is in raw mode), each next one once the output has
//!   been quiet for a moment.
//! - The terminal's mode after the program exits must be back to canonical mode with
//!   echo. It is read through the master side: macOS revokes the slave descriptors when
//!   the session leader exits, while both systems report the pair's one mode there (Linux
//!   redirects the request to the slave, macOS shares the terminal state).

use crate::support::*;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// The terminal's visible rows, for comparing transcripts that redraw differently.
struct Screen {
    rows: Vec<Vec<char>>,
    row: usize,
    column: usize,
    columns: usize,
    pending_wrap: bool,
    escape: Option<Vec<u8>>,
    utf8: Vec<u8>,
}

impl Screen {
    /// An empty screen `columns` wide.
    fn new(columns: usize) -> Self {
        Self { rows: vec![Vec::new()], row: 0, column: 0, columns, pending_wrap: false, escape: None, utf8: Vec::new() }
    }

    /// Renders `bytes` and returns the visible rows, trailing blanks and empty rows removed.
    fn render(columns: usize, bytes: &[u8]) -> Vec<String> {
        let mut screen = Self::new(columns);
        for &byte in bytes {
            screen.byte(byte);
        }
        let mut rows: Vec<String> = screen
            .rows
            .iter()
            .map(|row| row.iter().collect::<String>().trim_end().to_string())
            .collect();
        while rows.last().is_some_and(String::is_empty) {
            rows.pop();
        }
        rows
    }

    /// The current row, grown to exist.
    fn line(&mut self) -> &mut Vec<char> {
        if self.rows.len() <= self.row {
            self.rows.resize_with(self.row + 1, Vec::new);
        }
        &mut self.rows[self.row]
    }

    /// Applies one output byte.
    fn byte(&mut self, byte: u8) {
        if let Some(escape) = self.escape.as_mut() {
            escape.push(byte);
            if escape.len() == 2 && byte != b'[' {
                self.escape = None;
            } else if escape.len() > 2 && (0x40..=0x7e).contains(&byte) {
                let escape = self.escape.take().unwrap();
                self.control(&escape[2..escape.len() - 1], byte);
            }
            return;
        }
        if !self.utf8.is_empty() || byte >= 0x80 {
            self.utf8.push(byte);
            if let Ok(text) = std::str::from_utf8(&self.utf8) {
                let ch = text.chars().next().unwrap();
                self.utf8.clear();
                self.print(ch);
            } else if self.utf8.len() >= 4 {
                self.utf8.clear();
                self.print('\u{fffd}');
            }
            return;
        }
        match byte {
            0x1b => self.escape = Some(vec![byte]),
            b'\r' => {
                self.column = 0;
                self.pending_wrap = false;
            }
            b'\n' => {
                self.row += 1;
                self.pending_wrap = false;
            }
            0x08 => {
                if self.pending_wrap {
                    self.pending_wrap = false;
                } else {
                    self.column = self.column.saturating_sub(1);
                }
            }
            0x20..=0x7e => self.print(byte as char),
            _ => {}
        }
    }

    /// Prints one character, wrapping like xterm (the wrap happens on the next character).
    fn print(&mut self, ch: char) {
        if self.pending_wrap {
            self.pending_wrap = false;
            self.row += 1;
            self.column = 0;
        }
        let column = self.column;
        let line = self.line();
        if line.len() <= column {
            line.resize(column + 1, ' ');
        }
        line[column] = ch;
        if self.column + 1 >= self.columns {
            self.pending_wrap = true;
        } else {
            self.column += 1;
        }
    }

    /// Applies one CSI sequence.
    fn control(&mut self, parameters: &[u8], command: u8) {
        if parameters.first() == Some(&b'?') {
            return;
        }
        let first = std::str::from_utf8(parameters)
            .ok()
            .and_then(|text| text.split(';').next())
            .and_then(|text| text.parse::<usize>().ok());
        let count = first.unwrap_or(1).max(1);
        self.pending_wrap = false;
        match command {
            b'A' => self.row = self.row.saturating_sub(count),
            b'B' => self.row += count,
            b'C' => self.column = (self.column + count).min(self.columns - 1),
            b'D' => self.column = self.column.saturating_sub(count),
            b'G' => self.column = (count - 1).min(self.columns - 1),
            b'H' => {
                self.row = 0;
                self.column = 0;
            }
            b'K' => {
                let column = self.column;
                self.line().truncate(column);
            }
            b'J' => {
                if first == Some(2) {
                    self.rows.clear();
                } else {
                    let column = self.column;
                    self.line().truncate(column);
                    self.rows.truncate(self.row + 1);
                }
            }
            b'@' => {
                let column = self.column;
                let columns = self.columns;
                let line = self.line();
                if line.len() > column {
                    for _ in 0..count {
                        line.insert(column, ' ');
                    }
                    line.truncate(columns);
                }
            }
            b'P' => {
                let column = self.column;
                let line = self.line();
                if line.len() > column {
                    let end = (column + count).min(line.len());
                    line.drain(column..end);
                }
            }
            _ => {}
        }
    }
}

/// A compiled fixture in its own directory, removed on drop.
struct Program {
    dir: PathBuf,
    binary: PathBuf,
}

impl Program {
    /// Compiles `source` with the `elephc` CLI.
    fn build(source: &str) -> Self {
        ensure_cli_bridge_staticlibs(&["elephc_readline"]);
        let dir = make_cli_test_dir("elephc_readline_pty");
        std::fs::write(dir.join("main.php"), source).unwrap();
        let mut command = elephc_cli_command(&dir);
        configure_prebuilt_cli_bridges(&mut command);
        let output = command.arg(dir.join("main.php")).output().expect("run elephc");
        assert!(
            output.status.success(),
            "elephc build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let binary = dir.join("main");
        Self { dir, binary }
    }
}

impl Drop for Program {
    /// Removes the fixture directory.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What a session left: the raw output, the exit status and the terminal's final mode.
struct Session {
    output: Vec<u8>,
    status: ExitStatus,
    canonical_with_echo: bool,
}

/// A program running on a fresh pty, with the master side the test reads and writes.
struct Terminal {
    master: File,
    /// Kept open so the pty does not hang up while the test drains the output of a
    /// program that has exited.
    _slave: File,
    child: Child,
    output: Vec<u8>,
    deadline: Instant,
}

impl Terminal {
    /// Starts `command` as the session leader of a fresh pty `columns` wide, with the
    /// pty as its standard input, output and error.
    fn start(mut command: Command, columns: u16) -> Self {
        let mut master = -1;
        let mut slave = -1;
        let mut size = libc::winsize { ws_row: 24, ws_col: columns, ws_xpixel: 0, ws_ypixel: 0 };
        let opened = unsafe {
            libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut size)
        };
        assert_eq!(opened, 0, "openpty: {}", io::Error::last_os_error());
        let master = unsafe { File::from_raw_fd(master) };
        let slave = unsafe { File::from_raw_fd(slave) };
        for descriptor in [master.as_raw_fd(), slave.as_raw_fd()] {
            let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFD) };
            assert!(flags >= 0);
            assert_eq!(unsafe { libc::fcntl(descriptor, libc::F_SETFD, flags | libc::FD_CLOEXEC) }, 0);
        }
        let flags = unsafe { libc::fcntl(master.as_raw_fd(), libc::F_GETFL) };
        assert_eq!(unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) }, 0);
        command
            .env("TERM", "xterm-256color")
            .env_remove("COLUMNS")
            .env_remove("LINES")
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave.try_clone().unwrap()));
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().expect("start the compiled program");
        let deadline = Instant::now() + Duration::from_secs(60);
        Self { master, _slave: slave, child, output: Vec::new(), deadline }
    }

    /// Reads until the editor has switched on bracketed paste, so the terminal is raw.
    fn wait_for_raw_mode(&mut self) {
        wait_for(&mut self.master, &mut self.output, self.deadline, |output| {
            output.windows(8).any(|window| window == b"\x1b[?2004h")
        });
    }

    /// Types `keys` and reads until the output has been quiet for a moment.
    fn type_keys(&mut self, keys: &[u8]) {
        self.master.write_all(keys).unwrap();
        settle(&mut self.master, &mut self.output, self.deadline);
    }

    /// Waits for the program to exit, reading what it writes, and returns the session.
    fn finish(mut self) -> Session {
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < self.deadline,
                "the program did not exit: {:?}",
                String::from_utf8_lossy(&self.output)
            );
            read_some(&mut self.master, &mut self.output, 50);
        };
        read_some(&mut self.master, &mut self.output, 100);
        let mut mode: libc::termios = unsafe { std::mem::zeroed() };
        let status_code = unsafe { libc::tcgetattr(self.master.as_raw_fd(), &mut mode) };
        assert_eq!(status_code, 0, "tcgetattr: {}", io::Error::last_os_error());
        let canonical_with_echo = mode.c_lflag & libc::ICANON != 0 && mode.c_lflag & libc::ECHO != 0;
        Session { output: self.output, status, canonical_with_echo }
    }
}

/// Runs `program` on a fresh pty `columns` wide, sending `keys` one chunk at a time.
fn run(program: &Program, columns: u16, keys: &[&[u8]]) -> Session {
    let mut command = Command::new(&program.binary);
    command.current_dir(&program.dir);
    let mut terminal = Terminal::start(command, columns);
    terminal.wait_for_raw_mode();
    for chunk in keys {
        terminal.type_keys(chunk);
    }
    terminal.finish()
}

/// Reads what the program wrote within `timeout_ms`; returns whether anything arrived.
fn read_some(master: &mut File, output: &mut Vec<u8>, timeout_ms: i32) -> bool {
    let mut poll = libc::pollfd { fd: master.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    if unsafe { libc::poll(&mut poll, 1, timeout_ms) } <= 0 {
        return false;
    }
    let mut buffer = [0_u8; 4096];
    match master.read(&mut buffer) {
        Ok(count) if count > 0 => {
            output.extend_from_slice(&buffer[..count]);
            true
        }
        _ => false,
    }
}

/// Reads until `ready` holds for the output so far.
fn wait_for(master: &mut File, output: &mut Vec<u8>, deadline: Instant, ready: impl Fn(&[u8]) -> bool) {
    while !ready(output) {
        assert!(Instant::now() < deadline, "timed out: {:?}", String::from_utf8_lossy(output));
        read_some(master, output, 50);
    }
}

/// Reads until the output has been quiet for a moment.
fn settle(master: &mut File, output: &mut Vec<u8>, deadline: Instant) {
    let mut quiet_since = Instant::now();
    while quiet_since.elapsed() < Duration::from_millis(250) {
        assert!(Instant::now() < deadline, "timed out: {:?}", String::from_utf8_lossy(output));
        if read_some(master, output, 50) {
            quiet_since = Instant::now();
        }
    }
}

/// Runs `source` with `keys` and asserts the screen matches PHP's transcript, the
/// program exits with `code` and the terminal is back to canonical mode with echo.
fn assert_session(source: &str, columns: u16, keys: &[&[u8]], php: &[u8], code: i32) {
    let program = Program::build(source);
    let session = run(&program, columns, keys);
    let expected = Screen::render(columns as usize, php);
    let actual = Screen::render(columns as usize, &session.output);
    assert_eq!(
        actual,
        expected,
        "screen differs from PHP's\nelephc: {:?}\nphp:    {:?}",
        String::from_utf8_lossy(&session.output),
        String::from_utf8_lossy(php)
    );
    assert_eq!(session.status.code(), Some(code), "{:?}", String::from_utf8_lossy(&session.output));
    assert!(session.canonical_with_echo, "the terminal was left in raw mode");
}

/// Typing, moving the cursor and inserting in the middle of the line.
#[test]
fn test_readline_terminal_edits_a_line() {
    assert_session(
        "<?php\nvar_dump(readline(\"> \"));\n",
        80,
        &[b"hello", b"\x1b[D\x1b[D", b"X", b"\x01", b"S", b"\r"],
        b"\x1b[?2004h> hello\x08\x08\x1b[1@X\r\x1b[C\x1b[C\x1b[1@S\r\n\x1b[?2004l\rstring(7) \"ShelXlo\"\r\n",
        0,
    );
}

/// Multi-byte characters move and delete as one character.
#[test]
fn test_readline_terminal_edits_utf8() {
    assert_session(
        "<?php\nvar_dump(readline(\"> \"));\n",
        80,
        &["àéî".as_bytes(), b"\x1b[D", b"\x7f", b"\r"],
        "\x1b[?2004h> àéî\x08\x08\x1b[1Pî\x08\r\n\x1b[?2004l\rstring(4) \"àî\"\r\n".as_bytes(),
        0,
    );
}

/// Recalling a history entry and editing it returns the edit; the history keeps the
/// original entry.
#[test]
fn test_readline_terminal_recalls_history() {
    assert_session(
        "<?php\nreadline_add_history(\"one\");\nreadline_add_history(\"two\");\nvar_dump(readline(\"> \"));\nvar_dump(readline_list_history());\n",
        80,
        &[b"\x1b[A", b"Y", b"\r"],
        b"\x1b[?2004h> twoY\r\n\x1b[?2004l\rstring(4) \"twoY\"\r\narray(2) {\r\n  [0]=>\r\n  string(3) \"one\"\r\n  [1]=>\r\n  string(3) \"two\"\r\n}\r\n",
        0,
    );
}

/// Ctrl-R finds a history entry incrementally.
#[test]
fn test_readline_terminal_searches_history() {
    assert_session(
        "<?php\nforeach (['alpha', 'beta', 'gamma'] as $entry) {\n    readline_add_history($entry);\n}\nvar_dump(readline(\"> \"));\n",
        80,
        &[b"\x12", b"be", b"\r"],
        b"\x1b[?2004h> \r(reverse-i-search)`': \x08\x08\x08b': \x1b[7mb\x1b[27meta\x08\x08\x08\x08\x08\x08\x08\x1b[1@e': \x1b[7mbe\x1b[27m\x08\x08\r> beta\x1b[K\r\x1b[C\x1b[C\r\n\x1b[?2004l\rstring(4) \"beta\"\r\n",
        0,
    );
}

/// An Escape nothing follows ends the search on the match once GNU's keyboard timeout
/// (0.1 s) has passed, so a key typed later edits the line found instead of becoming a
/// Meta key. PHP's transcript was recorded with PHP 8.6.0 and GNU Readline 8.3.
#[test]
fn test_readline_terminal_lone_escape_ends_a_search() {
    assert_session(
        "<?php\nforeach (['alpha', 'beta', 'gamma'] as $entry) {\n    readline_add_history($entry);\n}\nvar_dump(readline(\"> \"));\n",
        80,
        &[b"\x12", b"b", b"\x1b", b"X", b"\r"],
        b"\x1b[?2004h> \r(reverse-i-search)`': \x08\x08\x08b': \x1b[7mb\x1b[27meta\x08\x08\x08\x08\r> beta\x1b[K\r\x1b[C\x1b[C\x1b[1@X\r\n\x1b[?2004l\rstring(5) \"Xbeta\"\r\n",
        0,
    );
}

/// Ambiguous completions insert the common prefix and ring the bell; a word nothing
/// matches falls back to file names.
#[test]
fn test_readline_terminal_completes_the_common_prefix() {
    assert_session(
        "<?php\nreadline_completion_function(function ($word, $start, $end) {\n    return ['foo', 'foobar', 'fox', 'bar'];\n});\nvar_dump(readline(\"> \"));\n",
        80,
        &[b"f", b"\t", b"\t", b"oob", b"\t", b"\r"],
        b"\x1b[?2004h> f\x07o\x07oob\x07\r\n\x1b[?2004l\rstring(5) \"fooob\"\r\n",
        0,
    );
}

/// The callback sees the word before the cursor, its offsets and the editor's state.
#[test]
fn test_readline_terminal_completion_callback_arguments() {
    assert_session(
        "<?php\n$seen = null;\nreadline_completion_function(function ($word, $start, $end) use (&$seen) {\n    $seen = [$word, $start, $end, readline_info('line_buffer'), readline_info('point'), readline_info('end')];\n    return ['abc', 'abd'];\n});\nvar_dump(readline(\"> \"), $seen);\n",
        80,
        &[b"echo ab", b"\x1b[D", b"\t", b"\r"],
        b"\x1b[?2004h> echo ab\x08\x07\x1b[Cb\x08\r\n\x1b[?2004l\rstring(8) \"echo abb\"\r\narray(6) {\r\n  [0]=>\r\n  string(1) \"a\"\r\n  [1]=>\r\n  int(5)\r\n  [2]=>\r\n  int(6)\r\n  [3]=>\r\n  string(7) \"echo ab\"\r\n  [4]=>\r\n  int(6)\r\n  [5]=>\r\n  int(7)\r\n}\r\n",
        0,
    );
}

/// An exception from the completion callback surfaces when `readline()` returns.
#[test]
fn test_readline_terminal_completion_exception_waits_for_the_line() {
    assert_session(
        "<?php\nreadline_completion_function(function () {\n    throw new RuntimeException(\"boom\");\n});\ntry {\n    var_dump(readline(\"> \"));\n} catch (RuntimeException $e) {\n    echo \"caught \", $e->getMessage(), \"\\n\";\n}\n",
        80,
        &[b"x", b"\t", b"\r"],
        b"\x1b[?2004h> x\x07\r\n\x1b[?2004l\rcaught boom\r\n",
        0,
    );
}

/// A line longer than the terminal wraps, and editing its start redraws both rows.
#[test]
fn test_readline_terminal_wraps_long_lines() {
    assert_session(
        "<?php\nvar_dump(readline(\"prompt> \"));\n",
        20,
        &[b"abcdefghijklmnopqrstuvwxyz0123", b"\x01", b"Z", b"\r"],
        b"\x1b[?2004hprompt> abcdefghijklmnopqrstuvwxyz0123\x1b[A\r\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[CZabcdefghijkl\x1b[1@m\x1b[A\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\r\n\r\r\n\x1b[?2004l\rstring(31) \"Zabcdefghijklmnopqrstuvwxyz0123\"\r\n",
        0,
    );
}

/// Ctrl-D on an empty line ends the input.
#[test]
fn test_readline_terminal_ctrl_d_is_end_of_input() {
    assert_session(
        "<?php\nvar_dump(readline(\"> \"), readline_info('done'));\n",
        80,
        &[b"\x04"],
        b"\x1b[?2004h> \x1b[?2004l\r\r\nbool(false)\r\nint(1)\r\n",
        0,
    );
}

/// `erase_empty_line` erases the prompt of an empty accepted line.
#[test]
fn test_readline_terminal_erase_empty_line() {
    assert_session(
        "<?php\nreadline_info('erase_empty_line', 1);\nvar_dump(readline(\"> \"));\nvar_dump(readline(\"> \"));\n",
        80,
        &[b"\r", b"x\r"],
        b"\x1b[?2004h> \r\x1b[K\r\x1b[?2004l\rstring(0) \"\"\r\n\x1b[?2004h> x\r\n\x1b[?2004l\rstring(1) \"x\"\r\n",
        0,
    );
}

/// The callback interface reads character by character and calls the handler with the
/// finished line.
#[test]
fn test_readline_terminal_callback_interface() {
    assert_session(
        "<?php\n$got = 'unset';\nreadline_callback_handler_install(\"cb> \", function ($line) use (&$got) {\n    $got = $line;\n    readline_callback_handler_remove();\n});\nwhile ($got === 'unset') {\n    readline_callback_read_char();\n}\nvar_dump($got);\n",
        80,
        &[b"ab", b"\r"],
        b"\x1b[?2004hcb> ab\r\n\x1b[?2004l\rstring(2) \"ab\"\r\n",
        0,
    );
}

/// A line buffer set with a NUL byte reaches the handler up to the NUL while `end`
/// counts every byte, and the line the handler leaves is cleared afterwards, as GNU's
/// `rl_callback_read_char` does.
#[test]
fn test_readline_terminal_callback_line_stops_at_a_nul() {
    assert_session(
        "<?php\nreadline_callback_handler_install(\"> \", function ($line) {\n    echo \"\\nhandler: \", bin2hex((string) $line), \" in-handler buffer: \", readline_info('line_buffer'), \" end \", readline_info('end'), \"\\n\";\n    readline_callback_handler_remove();\n});\nreadline_info('line_buffer', \"ab\\0cd\");\nreadline_callback_read_char();\nvar_dump(readline_info('line_buffer'), readline_info('end'));\n",
        80,
        &[b"\r"],
        b"\x1b[?2004h> \r\n\x1b[?2004l\r\r\nhandler: 6162 in-handler buffer: ab end 5\r\nstring(0) \"\"\r\nint(0)\r\n",
        0,
    );
}

/// Output printed between characters, followed by `readline_on_new_line()` and
/// `readline_redisplay()`, leaves the line redrawn below it.
#[test]
fn test_readline_terminal_redisplay_after_output() {
    assert_session(
        "<?php\n$got = 'unset';\nreadline_callback_handler_install(\"> \", function ($line) use (&$got) {\n    $got = $line;\n});\nreadline_callback_read_char();\necho \"\\nmessage\\n\";\nreadline_on_new_line();\nreadline_redisplay();\nwhile ($got === 'unset') {\n    readline_callback_read_char();\n}\nreadline_callback_handler_remove();\nvar_dump($got);\n",
        80,
        &[b"a", b"b", b"\r"],
        b"\x1b[?2004h> a\r\nmessage\r\n> ab\r\n\x1b[?2004l\r\x1b[?2004h> \x1b[?2004l\rstring(2) \"ab\"\r\n",
        0,
    );
}

/// Exiting while a handler is installed gives the terminal back.
#[test]
fn test_readline_terminal_exit_restores_the_terminal() {
    assert_session(
        "<?php\nreadline_callback_handler_install(\"> \", function ($line) {});\nreadline_callback_read_char();\nexit(3);\n",
        80,
        &[b"a"],
        b"\x1b[?2004h> a\x1b[?2004l\r",
        3,
    );
}

/// An uncaught exception while editing in callback mode also gives the terminal back.
#[test]
fn test_readline_terminal_fatal_error_restores_the_terminal() {
    let program = Program::build(
        "<?php\nreadline_callback_handler_install(\"> \", function ($line) {});\nreadline_callback_read_char();\nthrow new RuntimeException(\"stop\");\n",
    );
    let session = run(&program, 80, &[b"a"]);
    assert_eq!(session.status.code(), Some(255));
    assert!(session.canonical_with_echo, "{:?}", String::from_utf8_lossy(&session.output));
}

/// Ctrl-C ends the program by SIGINT with the terminal restored, as GNU Readline's
/// signal handler does before re-raising the signal.
#[test]
fn test_readline_terminal_interrupt_restores_the_terminal() {
    use std::os::unix::process::ExitStatusExt;
    let program = Program::build("<?php\nvar_dump(readline(\"> \"));\n");
    let session = run(&program, 80, &[b"ab", b"\x03"]);
    assert_eq!(session.status.signal(), Some(libc::SIGINT));
    assert!(session.canonical_with_echo, "{:?}", String::from_utf8_lossy(&session.output));
    assert_eq!(
        Screen::render(80, &session.output),
        Screen::render(80, b"\x1b[?2004h> ab^C\x1b[?2004l\r"),
        "{:?}",
        String::from_utf8_lossy(&session.output)
    );
}

/// Ctrl-C at any moment of a loop that keeps entering and leaving raw mode ends the
/// program with the terminal restored: the terminal mode, the raw-mode flag and the
/// signal handlers change together while the signals are held back, so the handler
/// never meets a raw terminal it does not know about.
#[test]
fn test_readline_terminal_interrupt_between_modes_restores_the_terminal() {
    use std::os::unix::process::ExitStatusExt;
    let program = Program::build(
        "<?php\nwhile (true) {\n    readline_callback_handler_install(\"> \", function ($line) {});\n    readline_callback_handler_remove();\n}\n",
    );
    for attempt in 0..24_u64 {
        let mut command = Command::new(&program.binary);
        command.current_dir(&program.dir);
        let mut terminal = Terminal::start(command, 80);
        terminal.wait_for_raw_mode();
        let until = Instant::now() + Duration::from_millis(attempt % 6 * 4);
        while Instant::now() < until {
            read_some(&mut terminal.master, &mut terminal.output, 1);
        }
        terminal.master.write_all(b"\x03").unwrap();
        let session = terminal.finish();
        assert_eq!(session.status.signal(), Some(libc::SIGINT), "attempt {attempt}");
        assert!(session.canonical_with_echo, "attempt {attempt}: the terminal was left in raw mode");
    }
}

/// The screen model itself: wrapping, insertion and deletion follow xterm.
#[test]
fn test_readline_terminal_screen_model() {
    assert_eq!(Screen::render(5, b"abcdefg"), vec!["abcde", "fg"]);
    assert_eq!(Screen::render(10, b"abc\x08\x08\x1b[1@X"), vec!["aXbc"]);
    assert_eq!(Screen::render(10, b"abcd\r\x1b[C\x1b[2P"), vec!["ad"]);
    assert_eq!(Screen::render(10, b"one\r\ntwo\x1b[A\r\x1b[J"), Vec::<String>::new());
    assert_eq!(Screen::render(10, b"abc\x1b[?2004h\x07\r\x1b[K"), Vec::<String>::new());
}
