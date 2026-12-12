//! Purpose:
//! Runs external processes (php, the elephc compiler, compiled binaries) with a wall-clock timeout and
//! captures their output, exit status and terminating signal.
//!
//! Called from:
//! - `engine.rs` and `minimize.rs`.
//!
//! Key details:
//! - Output goes through files, not pipes, so a chatty or hung child can never deadlock the harness.
//! - Every child runs in its own process group. A child that exceeds the timeout, or whose stdout or stderr
//!   passes `OUTPUT_CAP`, has its whole group killed and is reported with `timed_out` or `flooded`; no more
//!   than the cap is ever read back.
//! - Compile failures are summarised to one normalised diagnostic line (paths, positions and case prefixes
//!   removed) so refusals can be counted in a histogram.

use std::fs::File;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use std::os::unix::process::ExitStatusExt;

/// Locations and limits shared by every run.
#[derive(Clone, Debug)]
pub struct Tools {
    /// Path of the `elephc` compiler.
    pub elephc: PathBuf,
    /// Path of the `php` interpreter.
    pub php: PathBuf,
    /// Timeout for one run of php or of a compiled program.
    pub timeout: Duration,
    /// Timeout for one compilation.
    pub compile_timeout: Duration,
}

/// Result of one process run.
#[derive(Clone, Debug, Default)]
pub struct Exec {
    /// Captured standard output.
    pub stdout: Vec<u8>,
    /// Captured standard error.
    pub stderr: Vec<u8>,
    /// Exit code when the process exited normally.
    pub code: Option<i32>,
    /// Terminating signal, if any.
    pub signal: Option<i32>,
    /// True when the timeout killed the process.
    pub timed_out: bool,
    /// True when the process was killed because its stdout or stderr passed `OUTPUT_CAP`; what is kept is
    /// truncated to the cap.
    pub flooded: bool,
}

/// Counter for unique temporary file names.
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Largest stdout (and, separately, stderr) kept from one run; a child that writes more is killed.
pub const OUTPUT_CAP: u64 = 16 * 1024 * 1024;

/// Signal that cannot be caught, used to stop a whole process group.
const SIGKILL: i32 = 9;

extern "C" {
    /// POSIX `killpg`: sends `sig` to every process of the group `pgrp`.
    fn killpg(pgrp: i32, sig: i32) -> i32;
}

/// Kills the process group led by `child` (spawned with `process_group(0)`), so grandchildren such as the
/// assembler and linker of a compile, or a background process of a test binary, do not outlive it.
fn kill_group(child: &Child) {
    // SAFETY: killpg takes two plain integers and no pointer. `child.id()` is the pid of a process this
    // function's caller spawned as the leader of its own group, so the call can only signal that group; if the
    // group is already gone the call fails with ESRCH, which is ignored.
    unsafe {
        killpg(child.id() as i32, SIGKILL);
    }
}

/// True when a file is larger than `cap` bytes (a missing file counts as small).
fn over_cap(path: &Path, cap: u64) -> bool {
    std::fs::metadata(path).map(|m| m.len() > cap).unwrap_or(false)
}

/// Reads at most `cap` bytes of a captured output file.
fn read_capped(path: &Path, cap: u64) -> Vec<u8> {
    let mut buf = Vec::new();
    if let Ok(f) = File::open(path) {
        let _ = f.take(cap).read_to_end(&mut buf);
    }
    buf
}

/// Runs `cmd` with a timeout, capturing stdout and stderr through temporary files in `scratch`.
pub fn exec(cmd: &mut Command, timeout: Duration, scratch: &Path) -> std::io::Result<Exec> {
    exec_capped(cmd, timeout, scratch, OUTPUT_CAP)
}

/// Like `exec` with an explicit output cap: the child runs in its own process group, which is killed on timeout
/// or as soon as stdout or stderr passes `cap` bytes (`flooded`); no more than `cap` bytes of each are read.
pub fn exec_capped(cmd: &mut Command, timeout: Duration, scratch: &Path, cap: u64) -> std::io::Result<Exec> {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id();
    let out_path = scratch.join(format!(".out.{pid}.{id}"));
    let err_path = scratch.join(format!(".err.{pid}.{id}"));
    let scratch_files = |e: std::io::Error| {
        let _ = std::fs::remove_file(&out_path);
        let _ = std::fs::remove_file(&err_path);
        e
    };
    let out = File::create(&out_path).map_err(scratch_files)?;
    let err = File::create(&err_path).map_err(scratch_files)?;
    let spawned = cmd.stdin(Stdio::null()).stdout(Stdio::from(out)).stderr(Stdio::from(err)).process_group(0).spawn();
    let mut child = spawned.map_err(scratch_files)?;
    let start = Instant::now();
    let (mut timed_out, mut flooded) = (false, false);
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if start.elapsed() >= timeout {
            timed_out = true;
        } else if over_cap(&out_path, cap) || over_cap(&err_path, cap) {
            flooded = true;
        }
        if timed_out || flooded {
            kill_group(&child);
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    let stdout = read_capped(&out_path, cap);
    let stderr = read_capped(&err_path, cap);
    let _ = std::fs::remove_file(&out_path);
    let _ = std::fs::remove_file(&err_path);
    Ok(Exec { stdout, stderr, code: status.code(), signal: status.signal(), timed_out, flooded })
}

/// Runs a PHP file under the reference interpreter with the given script arguments.
pub fn run_php(t: &Tools, file: &Path, args: &[&str], scratch: &Path) -> Exec {
    let mut c = Command::new(&t.php);
    c.args(["-n", "-d", "display_errors=stderr", "-d", "error_reporting=-1", "-d", "memory_limit=1G"]).arg(file).args(args);
    exec(&mut c, t.timeout, scratch).unwrap_or_else(|e| Exec { stderr: format!("spawn failed: {e}").into_bytes(), code: Some(-1), ..Exec::default() })
}

/// Why the compiler did not produce what was asked of it. Only `Refused` is an ordinary diagnostic; a crash or a
/// hang of the compiler is a finding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// elephc rejected the program with a diagnostic (the normalised first one).
    Refused(String),
    /// The compiler panicked or died on a signal.
    Crash {
        /// One line naming the signal or the panic message.
        summary: String,
        /// The command and its captured output, for the saved finding.
        output: String,
    },
    /// The compiler exceeded the compile timeout.
    Timeout {
        /// One line naming the stage that timed out.
        summary: String,
        /// The command and its captured output, for the saved finding.
        output: String,
    },
    /// The compiler could not be started.
    Spawn(String),
}

/// Combines the stdout and stderr of a run into one text.
fn run_text(r: &Exec) -> String {
    let mut text = String::from_utf8_lossy(&r.stdout).to_string();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&r.stderr));
    text
}

/// Describes the run of `stage` (`build` or `build --check`) for a saved finding.
fn transcript(stage: &str, file: &Path, r: &Exec, text: &str) -> String {
    let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    format!("$ elephc {stage} {name}\nexit={:?} signal={:?} timeout={}\n{text}", r.code, r.signal, r.timed_out)
}

/// Classifies a failed compiler run as a crash, a timeout or an ordinary refusal; `Err` carries the diagnostics.
fn fault_of(stage: &str, file: &Path, r: &Exec, text: &str) -> Option<CompileError> {
    let output = transcript(stage, file, r, text);
    if r.timed_out {
        return Some(CompileError::Timeout { summary: format!("{stage} timed out"), output });
    }
    if r.flooded {
        return Some(CompileError::Crash { summary: format!("{stage} printed more than {OUTPUT_CAP} bytes and was killed"), output });
    }
    if let Some(s) = r.signal {
        return Some(CompileError::Crash { summary: format!("compiler killed by signal {s}"), output });
    }
    if text.contains("panicked at") {
        return Some(CompileError::Crash { summary: first_diagnostic(text), output });
    }
    None
}

/// Compiles a PHP file with elephc; returns the binary path or why it failed.
pub fn compile(t: &Tools, file: &Path, scratch: &Path) -> Result<PathBuf, CompileError> {
    let mut c = Command::new(&t.elephc);
    c.arg("build").arg(file);
    let r = exec(&mut c, t.compile_timeout, scratch).map_err(|e| CompileError::Spawn(format!("cannot spawn elephc: {e}")))?;
    let bin = file.with_extension("");
    if r.code == Some(0) && bin.exists() && !r.timed_out {
        return Ok(bin);
    }
    let text = run_text(&r);
    match fault_of("build", file, &r, &text) {
        Some(e) => Err(e),
        None => Err(CompileError::Refused(first_diagnostic(&text))),
    }
}

/// One diagnostic of the compiler: the source line and the normalised message.
#[derive(Clone, Debug)]
pub struct Diag {
    /// Line in the checked file, when the diagnostic carries a position.
    pub line: Option<usize>,
    /// Normalised message.
    pub msg: String,
}

/// Why `elephc build --check` did not accept a file.
#[derive(Clone, Debug)]
pub enum CheckError {
    /// The program was rejected; every error diagnostic.
    Refused(Vec<Diag>),
    /// The compiler crashed, hung or could not be started (never `Refused`).
    Fault(CompileError),
}

/// Type-checks a file with `elephc build --check` (no code generation).
pub fn check(t: &Tools, file: &Path, scratch: &Path) -> Result<(), CheckError> {
    let mut c = Command::new(&t.elephc);
    c.arg("build").arg("--check").arg(file);
    let r = match exec(&mut c, t.compile_timeout, scratch) {
        Ok(r) => r,
        Err(e) => return Err(CheckError::Fault(CompileError::Spawn(format!("cannot spawn elephc: {e}")))),
    };
    if r.code == Some(0) {
        return Ok(());
    }
    let text = run_text(&r);
    if let Some(fault) = fault_of("build --check", file, &r, &text) {
        return Err(CheckError::Fault(fault));
    }
    let mut out: Vec<Diag> = Vec::new();
    for l in text.lines().map(|l| l.trim()).filter(|l| l.starts_with("error")) {
        let line = l
            .find('[')
            .and_then(|o| l[o..].find(']').map(|c| &l[o + 1..o + c]))
            .and_then(|pos| pos.rsplit(':').nth(1).and_then(|x| x.parse::<usize>().ok()));
        out.push(Diag { line, msg: normalise(l) });
    }
    if out.is_empty() {
        out.push(Diag { line: None, msg: first_diagnostic(&text) });
    }
    Err(CheckError::Refused(out))
}

/// Runs a compiled program with script arguments.
pub fn run_binary(t: &Tools, bin: &Path, args: &[&str], scratch: &Path) -> Exec {
    let mut c = Command::new(bin);
    c.args(args);
    exec(&mut c, t.timeout, scratch).unwrap_or_else(|e| Exec { stderr: format!("spawn failed: {e}").into_bytes(), code: Some(-1), ..Exec::default() })
}

/// Picks the first error-looking line of compiler output and normalises it for counting.
pub fn first_diagnostic(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    let pick = lines
        .iter()
        .find(|l| l.starts_with("error") || l.contains("panicked") || l.starts_with("Fatal") || l.starts_with("Error"))
        .or_else(|| lines.iter().find(|l| !l.starts_with("warning")))
        .copied()
        .unwrap_or("(no diagnostic)");
    normalise(pick)
}

/// Removes `[path:line:col]` positions and case-specific prefixes from a diagnostic.
pub fn normalise(line: &str) -> String {
    let mut s = line.to_string();
    if let Some(open) = s.find('[') {
        if s[..open].chars().all(|c| c.is_alphabetic()) {
            if let Some(close) = s[open..].find(']') {
                s.replace_range(open..open + close + 1, "");
            }
        }
    }
    // Replace `c<digits>` case prefixes (`c12_ap0`, `c12K3`) with `cN`.
    let b: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        let boundary = i == 0 || !(b[i - 1].is_alphanumeric() || b[i - 1] == '_');
        if b[i] == 'c' && boundary && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
            out.push_str("cN");
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::TempDir;

    /// Positions and case prefixes must be stripped from diagnostics.
    #[test]
    fn normalise_strips_position_and_prefix() {
        let n = normalise("error[/x/a.php:6:12]: Undefined function c12_ap0");
        assert_eq!(n, "error: Undefined function cN_ap0");
    }

    /// Warnings are skipped when an error line exists.
    #[test]
    fn first_diagnostic_prefers_errors() {
        let t = "warning[a:1:1]: Unused variable: $x\nerror[a:2:2]: Boom\n";
        assert_eq!(first_diagnostic(t), "error: Boom");
    }

    /// A timeout must kill a sleeping child.
    #[test]
    fn exec_times_out() {
        let dir = TempDir::new("exec-timeout");
        let r = exec(Command::new("sleep").arg("5"), Duration::from_millis(100), &dir.0).unwrap();
        assert!(r.timed_out);
    }

    /// A timeout kills the whole process group: a background grandchild does not outlive its parent.
    #[test]
    fn timeout_kills_descendants() {
        let dir = TempDir::new("exec-group");
        let pid_file = dir.0.join("pid");
        let script = format!("sleep 300 & echo $! > {}; wait", pid_file.display());
        let r = exec(Command::new("sh").arg("-c").arg(script), Duration::from_millis(500), &dir.0).unwrap();
        assert!(r.timed_out);
        let pid = std::fs::read_to_string(&pid_file).expect("the script wrote the pid of its background child").trim().to_string();
        let alive = || Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
        for _ in 0..100 {
            if !alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = Command::new("kill").arg(&pid).status();
        panic!("the background child {pid} survived the timeout");
    }

    /// A failed spawn leaves no scratch file behind.
    #[test]
    fn failed_spawn_leaves_no_scratch_files() {
        let dir = TempDir::new("exec-spawn");
        assert!(exec(&mut Command::new("/nonexistent/difffuzz-tool"), Duration::from_secs(1), &dir.0).is_err());
        let left: Vec<_> = std::fs::read_dir(&dir.0).unwrap().collect();
        assert!(left.is_empty(), "left behind: {left:?}");
    }

    /// A runaway printer is killed at the cap and no more than the cap is read back.
    #[test]
    fn output_is_capped() {
        let dir = TempDir::new("exec-cap");
        let cap = 1 << 20;
        let r = exec_capped(&mut Command::new("yes"), Duration::from_secs(30), &dir.0, cap).unwrap();
        assert!(r.flooded && !r.timed_out, "flooded {} timed_out {}", r.flooded, r.timed_out);
        assert!(r.stdout.len() as u64 <= cap, "kept {} bytes", r.stdout.len());
        assert!(r.signal.is_some());
    }
}
