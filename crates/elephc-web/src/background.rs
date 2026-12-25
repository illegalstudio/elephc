//! Purpose:
//! Background workers of a `--web` server: PHP processes the master starts before the HTTP
//! workers, restarts when they end, and stops after the last request.
//!
//! Called from:
//! - The runtime-contract prelude: `elephc_web_background_*`, for registration in the master
//!   and for `WorkerContextInterface` in the worker.
//! - `crate::server::run_server()`, which owns the `Supervisor`.
//!
//! Key details:
//! - Registration runs in `opcache.preload`, before any fork. A restarted worker is forked
//!   from the master again, so it starts from the state it was registered with.
//! - Readiness and the stop request travel through one shared page; `SIGTERM` only wakes a
//!   worker that sleeps or blocks in a system call.
//! - A worker whose master died sees a stop request instead of living on as an orphan.

use std::ffi::{c_char, CStr};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Workers one server can register.
const MAX_WORKERS: usize = 64;
/// Delay before the first restart; each following failure doubles it.
const FIRST_RESTART_DELAY: Duration = Duration::from_millis(100);
/// Upper bound of the restart delay. A worker that lived longer starts again from the first.
const MAX_RESTART_DELAY: Duration = Duration::from_secs(10);
/// How often a sleeping worker checks that its master is alive.
const ORPHAN_CHECK: Duration = Duration::from_secs(1);

/// Runs one registered worker and returns its exit status. PHP contains every exception.
type RunWorker = extern "C" fn(i64) -> i64;

/// State the master and its background workers share. All-zero is the initial state.
#[repr(C)]
struct Shared {
    /// Set once, when the server stops its background workers.
    stopping: AtomicU32,
    /// Per worker, 1 after `ready()`; the master clears it before each start.
    ready: [AtomicU32; MAX_WORKERS],
}

/// Name and entry point of one registered worker.
#[derive(Clone)]
struct Registration {
    name: String,
    run: RunWorker,
}

/// Workers the preload registered, in start order.
static REGISTRATIONS: Mutex<Vec<Registration>> = Mutex::new(Vec::new());
/// The shared page, or null while no worker is registered. Never unmapped.
static SHARED: AtomicPtr<Shared> = AtomicPtr::new(std::ptr::null_mut());
/// Set when the master stops accepting registrations; inherited by every process.
static SERVER_STARTED: AtomicBool = AtomicBool::new(false);
/// In a background worker, set by `SIGTERM`.
static STOP_SIGNAL: AtomicBool = AtomicBool::new(false);
/// In a background worker, the master's pid.
static MASTER: AtomicI32 = AtomicI32::new(0);
/// In a background worker, its index in the registrations.
static WORKER: AtomicU32 = AtomicU32::new(0);

/// Returns the shared page.
fn shared() -> Option<&'static Shared> {
    // SAFETY: only `map_shared` stores here, a mapping that is never removed.
    unsafe { SHARED.load(Ordering::SeqCst).as_ref() }
}

/// Maps the shared page unless it exists.
fn map_shared() -> io::Result<()> {
    if shared().is_some() {
        return Ok(());
    }
    // SAFETY: a fresh shared anonymous mapping, zeroed by the kernel.
    let page = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            std::mem::size_of::<Shared>(),
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED | libc::MAP_ANON,
            -1,
            0,
        )
    };
    if page == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    SHARED.store(page.cast(), Ordering::SeqCst);
    Ok(())
}

/// Returns whether the master finished its startup phase, in it or in a process it forked.
pub(crate) fn server_started() -> bool {
    SERVER_STARTED.load(Ordering::SeqCst)
}

/// Registers a worker and returns its index.
///
/// Returns -1 once the server started, -2 for a name already registered, -3 when the shared
/// memory cannot be reserved, and -4 when the server holds `MAX_WORKERS` workers.
///
/// # Safety
/// `name` must be a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_background_register(
    name: *const c_char,
    run: RunWorker,
) -> i64 {
    if server_started() {
        return -1;
    }
    let name = CStr::from_ptr(name).to_string_lossy().into_owned();
    let mut registrations = REGISTRATIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if registrations.iter().any(|known| known.name == name) {
        return -2;
    }
    if registrations.len() == MAX_WORKERS {
        return -4;
    }
    if map_shared().is_err() || crate::snapshot::reserve().is_err() {
        return -3;
    }
    registrations.push(Registration { name, run });
    registrations.len() as i64 - 1
}

/// Tells the master that this worker is ready. Later calls change nothing.
#[no_mangle]
pub extern "C" fn elephc_web_background_ready() {
    if let Some(shared) = shared() {
        shared.ready[WORKER.load(Ordering::SeqCst) as usize].store(1, Ordering::SeqCst);
    }
}

/// Returns 1 until the server asks this worker to stop or the master dies.
#[no_mangle]
pub extern "C" fn elephc_web_background_running() -> i64 {
    let stopping = STOP_SIGNAL.load(Ordering::SeqCst)
        || shared().is_none_or(|shared| shared.stopping.load(Ordering::SeqCst) != 0)
        // SAFETY: `getppid` has no preconditions.
        || unsafe { libc::getppid() } != MASTER.load(Ordering::SeqCst);
    i64::from(!stopping)
}

/// Sleeps for `seconds`, or without limit when negative, and wakes early on a stop request.
/// Returns what `elephc_web_background_running` then answers.
#[no_mangle]
pub extern "C" fn elephc_web_background_wait(seconds: f64) -> i64 {
    // A duration too large to represent is no limit either.
    let deadline = Duration::try_from_secs_f64(seconds)
        .ok()
        .and_then(|delay| Instant::now().checked_add(delay));
    // SAFETY: the sets are initialized before use. SIGTERM stays blocked between the check and
    // `pselect`, which unblocks it atomically, so a stop request cannot slip in between.
    unsafe {
        let mut blocked: libc::sigset_t = std::mem::zeroed();
        let mut previous: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut blocked);
        libc::sigaddset(&mut blocked, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &blocked, &mut previous);
        let mut sleeping = previous;
        libc::sigdelset(&mut sleeping, libc::SIGTERM);
        while elephc_web_background_running() == 1 {
            let left = deadline.map_or(ORPHAN_CHECK, |deadline| {
                deadline.saturating_duration_since(Instant::now()).min(ORPHAN_CHECK)
            });
            if left.is_zero() {
                break;
            }
            let timeout = libc::timespec {
                tv_sec: left.as_secs() as _,
                tv_nsec: left.subsec_nanos() as _,
            };
            let none = std::ptr::null_mut();
            libc::pselect(0, none, none, none, &timeout, &sleeping);
        }
        libc::pthread_sigmask(libc::SIG_SETMASK, &previous, std::ptr::null_mut());
    }
    elephc_web_background_running()
}

/// Records the stop request. Async-signal-safe: only an atomic store.
extern "C" fn handle_stop(_signal: libc::c_int) {
    STOP_SIGNAL.store(true, Ordering::SeqCst);
}

/// Swallows a terminal's Ctrl-C, which reaches the whole process group: the master stops this
/// worker after the requests that depend on it. A handler, unlike `SIG_IGN`, is not inherited
/// by the programs the worker runs.
extern "C" fn handle_interrupt(_signal: libc::c_int) {}

/// Installs `handler` for `signal` without `SA_RESTART`, so blocking calls return.
unsafe fn install_handler(signal: libc::c_int, handler: extern "C" fn(libc::c_int)) {
    let mut action: libc::sigaction = std::mem::zeroed();
    action.sa_sigaction = handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
    libc::sigemptyset(&mut action.sa_mask);
    libc::sigaction(signal, &action, std::ptr::null_mut());
}

/// Returns the delay before restart number `failures`, counted from 1.
fn restart_delay(failures: u32) -> Duration {
    FIRST_RESTART_DELAY
        .saturating_mul(1 << failures.saturating_sub(1).min(16))
        .min(MAX_RESTART_DELAY)
}

/// Why the server must not start serving.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StartFailure {
    /// The operator asked the server to stop meanwhile.
    Interrupted,
    /// These workers did not call `ready()` in time.
    TimedOut(Vec<String>),
}

/// One supervised worker.
struct Supervised {
    registration: Registration,
    /// Running process, or `None` until `restart_at`.
    pid: Option<libc::pid_t>,
    started_at: Instant,
    restart_at: Instant,
    /// Consecutive runs that ended early.
    failures: u32,
}

/// The master's view of its background workers. Empty when the program registers none.
pub(crate) struct Supervisor {
    workers: Vec<Supervised>,
}

impl Supervisor {
    /// Closes registration and starts every registered worker.
    pub(crate) fn start() -> Self {
        SERVER_STARTED.store(true, Ordering::SeqCst);
        let registrations = REGISTRATIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        let mut supervisor = Self {
            workers: registrations
                .iter()
                .map(|registration| Supervised {
                    registration: registration.clone(),
                    pid: None,
                    started_at: now,
                    restart_at: now,
                    failures: 0,
                })
                .collect(),
        };
        drop(registrations);
        supervisor.start_due(&|| {});
        supervisor
    }

    /// Waits until every worker called `ready()`, restarting those that end meanwhile.
    /// `limit` bounds the whole wait; `None` waits forever.
    pub(crate) fn wait_until_ready(
        &mut self,
        limit: Option<Duration>,
        interrupted: &AtomicBool,
    ) -> Result<(), StartFailure> {
        let started = Instant::now();
        loop {
            self.reap();
            let waiting = self.waiting();
            if waiting.is_empty() {
                return Ok(());
            }
            if interrupted.load(Ordering::SeqCst) {
                return Err(StartFailure::Interrupted);
            }
            if limit.is_some_and(|limit| started.elapsed() >= limit) {
                return Err(StartFailure::TimedOut(waiting));
            }
            self.start_due(&|| {});
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Names the workers that are not running or did not call `ready()`.
    fn waiting(&self) -> Vec<String> {
        self.workers
            .iter()
            .enumerate()
            .filter(|(index, worker)| {
                worker.pid.is_none()
                    || shared().is_none_or(|shared| shared.ready[*index].load(Ordering::SeqCst) == 0)
            })
            .map(|(_, worker)| worker.registration.name.clone())
            .collect()
    }

    /// Reaps workers that ended, without touching any other child of the master.
    fn reap(&mut self) {
        for pid in self.workers.iter().filter_map(|worker| worker.pid).collect::<Vec<_>>() {
            let mut status = 0;
            // SAFETY: `pid` is a direct child that nothing else reaps.
            if unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) } == pid {
                self.note_exit(pid, status);
            }
        }
    }

    /// Records the end of a reaped process and plans its restart. False when `pid` is not a
    /// background worker.
    pub(crate) fn note_exit(&mut self, pid: libc::pid_t, status: libc::c_int) -> bool {
        let Some(worker) = self.workers.iter_mut().find(|worker| worker.pid == Some(pid)) else {
            return false;
        };
        worker.pid = None;
        if worker.started_at.elapsed() > MAX_RESTART_DELAY {
            worker.failures = 0;
        }
        worker.failures += 1;
        let delay = restart_delay(worker.failures);
        worker.restart_at = Instant::now() + delay;
        let ending = if libc::WIFSIGNALED(status) {
            format!("was terminated by signal {}", libc::WTERMSIG(status))
        } else {
            format!("exited with status {}", libc::WEXITSTATUS(status))
        };
        eprintln!(
            "elephc-web: background worker '{}' ({pid}) {ending}; restarting in {} ms",
            worker.registration.name,
            delay.as_millis()
        );
        true
    }

    /// Starts every worker whose restart delay elapsed. `in_child` runs in each new process
    /// first, to close what only the master may hold.
    pub(crate) fn start_due(&mut self, in_child: &dyn Fn()) {
        for (index, worker) in self.workers.iter_mut().enumerate() {
            if worker.pid.is_none() && worker.restart_at <= Instant::now() {
                worker.started_at = Instant::now();
                match spawn(index, worker.registration.run, in_child) {
                    Ok(pid) => worker.pid = Some(pid),
                    Err(error) => {
                        eprintln!(
                            "elephc-web: cannot start background worker '{}': {error}",
                            worker.registration.name
                        );
                        worker.failures += 1;
                        worker.restart_at = Instant::now() + restart_delay(worker.failures);
                    }
                }
            }
        }
    }

    /// Asks every worker to stop and kills those still running after `grace`; `None` waits
    /// for them without limit.
    pub(crate) fn stop(&mut self, grace: Option<Duration>) {
        if let Some(shared) = shared() {
            shared.stopping.store(1, Ordering::SeqCst);
        }
        let mut running: Vec<(libc::pid_t, &str)> = self
            .workers
            .iter()
            .filter_map(|worker| Some((worker.pid?, worker.registration.name.as_str())))
            .collect();
        for &(pid, _) in &running {
            // SAFETY: `pid` is a child that was not reaped, so the number is still its own.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
        let asked = Instant::now();
        loop {
            running.retain(|&(pid, _)| {
                let mut status = 0;
                // SAFETY: as above. Any answer but 0 means there is nothing left to wait for.
                unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) == 0 }
            });
            if running.is_empty() {
                break;
            }
            if grace.is_some_and(|grace| asked.elapsed() >= grace) {
                for (pid, name) in running {
                    eprintln!(
                        "elephc-web: background worker '{name}' ({pid}) did not stop in time; killing it"
                    );
                    // SAFETY: as above; the blocking reap follows a signal nothing can ignore.
                    unsafe {
                        libc::kill(pid, libc::SIGKILL);
                        libc::waitpid(pid, std::ptr::null_mut(), 0);
                    }
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        for worker in &mut self.workers {
            worker.pid = None;
        }
    }
}

/// Forks one worker process, which runs PHP and never returns here.
fn spawn(index: usize, run: RunWorker, in_child: &dyn Fn()) -> io::Result<libc::pid_t> {
    if let Some(shared) = shared() {
        shared.ready[index].store(0, Ordering::SeqCst);
    }
    // SAFETY: plain process control. Both signals stay blocked until the child installed its
    // own handlers, so a stop sent right after the fork is not lost in the master's.
    unsafe {
        let master = libc::getpid();
        let mut blocked: libc::sigset_t = std::mem::zeroed();
        let mut previous: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut blocked);
        libc::sigaddset(&mut blocked, libc::SIGINT);
        libc::sigaddset(&mut blocked, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &blocked, &mut previous);
        let pid = libc::fork();
        let error = io::Error::last_os_error();
        if pid == 0 {
            MASTER.store(master, Ordering::SeqCst);
            WORKER.store(index as u32, Ordering::SeqCst);
            STOP_SIGNAL.store(false, Ordering::SeqCst);
            install_handler(libc::SIGTERM, handle_stop);
            install_handler(libc::SIGINT, handle_interrupt);
            libc::pthread_sigmask(libc::SIG_SETMASK, &previous, std::ptr::null_mut());
            in_child();
            crate::request_state::serve_no_request();
            std::process::exit(run(index as i64) as i32);
        }
        libc::pthread_sigmask(libc::SIG_SETMASK, &previous, std::ptr::null_mut());
        if pid < 0 { Err(error) } else { Ok(pid) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The delay doubles from 100 ms and never exceeds ten seconds.
    #[test]
    fn restart_delay_grows_to_a_cap() {
        let delays: Vec<u128> = [1, 2, 3, 7, 8, 40]
            .map(|failures| restart_delay(failures).as_millis())
            .to_vec();
        assert_eq!(delays, [100, 200, 400, 6_400, 10_000, 10_000]);
    }

    /// Stands in for a PHP worker that is never forked by these tests.
    extern "C" fn unused(_index: i64) -> i64 {
        0
    }

    /// Builds a supervisor whose single worker runs as `pid` for `age`.
    fn supervising(pid: libc::pid_t, age: Duration, failures: u32) -> Supervisor {
        let now = Instant::now();
        Supervisor {
            workers: vec![Supervised {
                registration: Registration { name: "config".into(), run: unused },
                pid: Some(pid),
                started_at: now.checked_sub(age).unwrap_or(now),
                restart_at: now,
                failures,
            }],
        }
    }

    /// An HTTP worker's pid is left to the HTTP supervision, and a background worker's death
    /// plans exactly one restart.
    #[test]
    fn only_background_pids_are_consumed() {
        let mut supervisor = supervising(101, Duration::ZERO, 0);
        assert!(!supervisor.note_exit(202, 0));
        assert_eq!(supervisor.workers[0].pid, Some(101));
        assert!(supervisor.note_exit(101, libc::SIGKILL));
        assert_eq!((supervisor.workers[0].pid, supervisor.workers[0].failures), (None, 1));
        assert!(supervisor.workers[0].restart_at > Instant::now());
        assert!(!supervisor.note_exit(101, 0));
    }

    /// A worker that ran for a while restarts quickly, however often it failed before.
    #[test]
    fn a_long_run_resets_the_delay() {
        let mut supervisor = supervising(101, Duration::from_secs(11), 9);
        assert!(supervisor.note_exit(101, 0));
        assert_eq!(supervisor.workers[0].failures, 1);
    }
}
