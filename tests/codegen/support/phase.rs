//! Purpose:
//! Exposes fixture phase boundaries when remote CI terminates a test before it returns, and
//! accounts CPU time per phase when asked.
//!
//! Called from:
//! - Compiler and runner helpers, with timing enabled explicitly by the test environment.
//!
//! Key details:
//! - ELEPHC_FIXTURE_PHASE_TIMING accepts 1 or comma-separated test-name suffixes.
//! - ELEPHC_TEST_CPU_LOG=<file> appends one `cpu <test> <phase> thread_us=<n> child_us=<n>` line
//!   per phase: `thread_us` is the CPU time of the test's own thread (in-process compile, hashing,
//!   cache I/O) and `child_us` is the CPU time of child processes waited for during the phase
//!   (assembler, linker, the compiled program). Child time comes from `RUSAGE_CHILDREN`, which is
//!   process-wide, so it is only attributable with `--test-threads=1`; thread time is exact at
//!   any concurrency. Phases nest (`eir` contains `eir.lower`), so sum leaf phases only.
//! - Writes to the harness descriptor directly so timeout kills cannot discard libtest buffers.
//! - Compiled-program output and watchdog limits are unaffected.

use std::time::Instant;

/// CPU time of the calling thread and of all waited-for children, in microseconds.
#[derive(Clone, Copy)]
struct CpuMark {
    thread_us: u64,
    child_us: u64,
}

/// Samples the CPU clocks now.
fn cpu_mark() -> CpuMark {
    let mut spec = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `spec` is a valid out-pointer for the duration of the call.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut spec) };
    let thread_us = spec.tv_sec as u64 * 1_000_000 + spec.tv_nsec as u64 / 1_000;
    // SAFETY: a zeroed `rusage` is a valid out-parameter for `getrusage`.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `usage` is a valid out-pointer for the duration of the call.
    unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, &mut usage) };
    let tv = |t: libc::timeval| t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64;
    CpuMark { thread_us, child_us: tv(usage.ru_utime) + tv(usage.ru_stime) }
}

/// Records one enabled harness phase until its guard leaves scope.
pub(crate) struct FixturePhaseTiming {
    phase: &'static str,
    fixture: String,
    started: Instant,
    /// Whether the wall-clock start/end lines were requested.
    wall: bool,
    /// CPU clocks at the start, when CPU accounting is on.
    cpu: Option<CpuMark>,
}

impl FixturePhaseTiming {
    /// Records assembler input size only for fixtures whose phase diagnostics are enabled.
    pub(crate) fn assembly_input(&self, assembly: &str) {
        if !self.wall {
            return;
        }
        write_phase_line(&format!(
            "fixture-phase {} {} input_bytes={} input_lines={}\n",
            self.fixture, self.phase, assembly.len(), assembly.lines().count(),
        ));
    }
}

/// Starts a phase only for explicitly selected libtest thread names, defaulting to silence.
pub(crate) fn fixture_phase_timing(phase: &'static str) -> Option<FixturePhaseTiming> {
    let cpu_log = std::env::var_os("ELEPHC_TEST_CPU_LOG").is_some();
    let filter = std::env::var("ELEPHC_FIXTURE_PHASE_TIMING").ok();
    let thread = std::thread::current();
    let fixture = thread.name().unwrap_or("unnamed");
    let wall = filter.as_deref().is_some_and(|filter| {
        filter == "1"
            || filter.split(',').map(str::trim).any(|suffix| !suffix.is_empty() && fixture.ends_with(suffix))
    });
    if !wall && !cpu_log {
        return None;
    }
    let span = FixturePhaseTiming {
        phase,
        fixture: fixture.into(),
        started: Instant::now(),
        wall,
        cpu: cpu_log.then(cpu_mark),
    };
    if wall {
        write_phase_line(&format!("fixture-phase {} {} start\n", span.fixture, phase));
    }
    Some(span)
}

impl Drop for FixturePhaseTiming {
    /// Publishes completion without changing the fixture's assertion or unwind behavior.
    fn drop(&mut self) {
        if self.wall {
            write_phase_line(&format!("fixture-phase {} {} end elapsed_ms={}\n", self.fixture, self.phase, self.started.elapsed().as_millis()));
        }
        if let (Some(start), Some(path)) = (self.cpu, std::env::var_os("ELEPHC_TEST_CPU_LOG")) {
            let end = cpu_mark();
            let line = format!(
                "cpu {} {} thread_us={} child_us={}\n",
                self.fixture,
                self.phase,
                end.thread_us.saturating_sub(start.thread_us),
                end.child_us.saturating_sub(start.child_us),
            );
            use std::io::Write as _;
            if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = log.write_all(line.as_bytes());
            }
        }
    }
}

/// Emits one best-effort newline-terminated record outside libtest's buffered print capture.
fn write_phase_line(line: &str) {
    // SAFETY: the borrowed UTF-8 bytes stay valid for this synchronous descriptor write.
    let _ = unsafe { libc::write(2, line.as_ptr().cast(), line.len()) };
}
