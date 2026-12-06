//! Purpose:
//! The terminal side of line editing: whether standard input is an interactive
//! terminal, the raw mode GNU Readline puts it in, the window size, unbuffered reads
//! and writes, and the signal handlers that put the terminal back before a signal's
//! own action runs.
//!
//! Called from:
//! - `crate::session` around every edited line, and `crate::abi::elephc_readline_exit_hook`
//!   when the program exits with the terminal still prepared.
//!
//! Key details:
//! - Raw mode is GNU's `prepare_terminal_settings`: no canonical input and no echo,
//!   `ICRNL`/`INLCR` off so Return and Ctrl-J stay distinct, one byte per read, `ISIG`
//!   kept so Ctrl-C and Ctrl-Z still raise signals, `IXON` left alone, and the
//!   literal-next and delayed-suspend characters disabled so Ctrl-V and Ctrl-Y reach the
//!   editor. Bracketed paste is enabled with the same mode and disabled with it.
//! - While raw mode is on, handlers for the terminating and job-control signals restore
//!   the saved terminal state, echo the signal character like GNU (`^C`), then re-raise
//!   the signal under its previous disposition. If the process survives (a PHP handler,
//!   or `fg` after Ctrl-Z) the handler re-installs itself and flags the session, which
//!   prepares the terminal again and redraws the line. Signals the program ignores are
//!   left alone; a handler the program installs later is never overwritten.
//! - The handlers are installed without `SA_RESTART`, so a blocked read returns `EINTR`
//!   and the session can redraw after a window size change or a resume.
//! - Everything a handler touches is a static written before the handlers go live:
//!   `tcsetattr`, `write`, `sigaction`, `sigprocmask` and `raise` are async-signal-safe.
//! - Entering and leaving raw mode run with the handled signals blocked, as GNU defers
//!   `SIGINT` around its own terminal preparation: a signal can then never see the
//!   terminal raw while `RAW` says otherwise, or the handlers half installed. A signal
//!   that arrives meanwhile is delivered when the mask is restored, against a state
//!   that is consistent again. `SIGTTOU` stays deliverable: while it is blocked, a
//!   background job's `tcsetattr` (and, under `TOSTOP`, its writes) would change the
//!   terminal instead of stopping the job, as GNU's does.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, Ordering};

/// GNU's `BRACK_PASTE_INIT`.
pub const PASTE_ON: &[u8] = b"\x1b[?2004h";
/// GNU's `BRACK_PASTE_FINI`, whose `\r` leaves the cursor in column 0.
pub const PASTE_OFF: &[u8] = b"\x1b[?2004l\r";

/// The signals GNU Readline handles (`rl_set_signals`), window changes included.
const SIGNALS: [libc::c_int; 9] = [
    libc::SIGINT,
    libc::SIGTERM,
    libc::SIGHUP,
    libc::SIGQUIT,
    libc::SIGALRM,
    libc::SIGTSTP,
    libc::SIGTTIN,
    libc::SIGTTOU,
    libc::SIGWINCH,
];

/// A static slot written by ordinary code and read by the signal handler.
struct Slot<T>(UnsafeCell<MaybeUninit<T>>);

// SAFETY: slots are written only while raw mode is off and the handlers are not
// installed, and read only while raw mode is on; the two phases never overlap.
unsafe impl<T> Sync for Slot<T> {}

impl<T: Copy> Slot<T> {
    /// An empty slot.
    const fn new() -> Self {
        Self(UnsafeCell::new(MaybeUninit::uninit()))
    }

    /// Stores `value`.
    ///
    /// # Safety
    ///
    /// No signal handler may read the slot concurrently.
    unsafe fn set(&self, value: T) {
        unsafe { (*self.0.get()).write(value) };
    }

    /// Reads the value.
    ///
    /// # Safety
    ///
    /// The slot must have been set.
    unsafe fn get(&self) -> T {
        unsafe { (*self.0.get()).assume_init() }
    }

    /// Returns a pointer to the stored value.
    fn as_ptr(&self) -> *const T {
        self.0.get().cast::<T>()
    }
}

/// The terminal state before raw mode, restored by `leave_raw` and the handlers.
static SAVED: Slot<libc::termios> = Slot::new();
/// The dispositions the handlers replaced, by position in `SIGNALS`.
static PREVIOUS: [Slot<libc::sigaction>; 9] = [
    Slot::new(),
    Slot::new(),
    Slot::new(),
    Slot::new(),
    Slot::new(),
    Slot::new(),
    Slot::new(),
    Slot::new(),
    Slot::new(),
];
/// Which entries of `PREVIOUS` hold a disposition this module replaced.
static REPLACED: [AtomicBool; 9] = [const { AtomicBool::new(false) }; 9];
/// Whether the terminal is in raw mode.
static RAW: AtomicBool = AtomicBool::new(false);
/// Set by `SIGWINCH`: the window size must be read again.
static RESIZED: AtomicBool = AtomicBool::new(false);
/// Set when a signal handler restored the terminal and the process went on.
static RESUMED: AtomicBool = AtomicBool::new(false);

/// Returns whether `fd` is a terminal.
pub fn is_tty(fd: libc::c_int) -> bool {
    // SAFETY: isatty only inspects the descriptor.
    unsafe { libc::isatty(fd) == 1 }
}

/// Returns whether the editor should run: standard input is a terminal that GNU
/// would drive with cursor movement. `TERM` unset or `dumb` reads a plain line.
pub fn editing_available() -> bool {
    if !is_tty(0) {
        return false;
    }
    !matches!(std::env::var_os("TERM").as_deref().map(|term| term.as_encoded_bytes()), None | Some(b"") | Some(b"dumb"))
}

/// Returns whether raw mode is on.
pub fn raw_active() -> bool {
    RAW.load(Ordering::SeqCst)
}

/// Takes the resize flag.
pub fn take_resized() -> bool {
    RESIZED.swap(false, Ordering::SeqCst)
}

/// Takes the resume flag.
pub fn take_resumed() -> bool {
    RESUMED.swap(false, Ordering::SeqCst)
}

/// Puts standard input in raw mode, enables bracketed paste and installs the signal
/// handlers. Returns `false`, changing nothing, when the terminal cannot be read.
///
/// Also used to prepare the terminal again after a signal handler restored it: the
/// state saved then is the restored one, and handlers still installed are kept.
pub fn enter_raw() -> bool {
    if raw_active() {
        return true;
    }
    let mask = block_signals();
    let entered = enter_raw_blocked();
    restore_signals(&mask);
    entered
}

/// The body of [`enter_raw`], run with the handled signals blocked.
fn enter_raw_blocked() -> bool {
    let mut original = MaybeUninit::<libc::termios>::uninit();
    // SAFETY: tcgetattr fills the termios it is given.
    if unsafe { libc::tcgetattr(0, original.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: tcgetattr succeeded, so the struct is initialized.
    let original = unsafe { original.assume_init() };
    let raw = raw_settings(original);
    // SAFETY: raw mode is off and the signals are blocked, so no handler reads SAVED.
    unsafe { SAVED.set(original) };
    // SAFETY: `raw` is a valid termios derived from the current one.
    if unsafe { libc::tcsetattr(0, libc::TCSADRAIN, &raw) } != 0 {
        return false;
    }
    install_handlers();
    RAW.store(true, Ordering::SeqCst);
    write_all(1, PASTE_ON);
    true
}

/// Derives GNU's editing mode from the terminal's current settings.
fn raw_settings(original: libc::termios) -> libc::termios {
    let mut raw = original;
    raw.c_lflag &= !(libc::ICANON | libc::ECHO);
    raw.c_lflag |= libc::ISIG;
    if raw.c_cflag & libc::CSIZE == libc::CS8 {
        raw.c_iflag &= !(libc::ISTRIP | libc::INPCK);
    }
    raw.c_iflag &= !(libc::ICRNL | libc::INLCR);
    raw.c_cc[libc::VMIN] = 1;
    raw.c_cc[libc::VTIME] = 0;
    raw.c_cc[libc::VLNEXT] = libc::_POSIX_VDISABLE;
    #[cfg(target_vendor = "apple")]
    {
        raw.c_cc[libc::VDSUSP] = libc::_POSIX_VDISABLE;
    }
    raw
}

/// Restores the saved terminal state, disables bracketed paste and removes the
/// handlers. `eof` adds GNU's newline after an end-of-file. Safe to call when raw
/// mode is already off (a signal handler may have restored the terminal).
pub fn leave_raw(eof: bool) {
    let mask = block_signals();
    if RAW.load(Ordering::SeqCst) {
        write_all(1, PASTE_OFF);
        if eof {
            write_all(1, b"\n");
        }
        // SAFETY: SAVED was set by enter_raw before RAW became true.
        unsafe { libc::tcsetattr(0, libc::TCSADRAIN, SAVED.as_ptr()) };
        RAW.store(false, Ordering::SeqCst);
    }
    remove_handlers();
    restore_signals(&mask);
}

/// Blocks the handled signals but `SIGTTOU` for the calling thread and returns the
/// previous mask.
fn block_signals() -> libc::sigset_t {
    // SAFETY: sigemptyset and sigaddset initialize the set in place, and
    // pthread_sigmask writes the previous mask into the one it is given.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for &signal in SIGNALS.iter().filter(|&&signal| signal != libc::SIGTTOU) {
            libc::sigaddset(&mut set, signal);
        }
        let mut previous: libc::sigset_t = std::mem::zeroed();
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut previous);
        previous
    }
}

/// Puts back the mask [`block_signals`] returned; a signal that arrived meanwhile is
/// delivered now.
fn restore_signals(previous: &libc::sigset_t) {
    // SAFETY: `previous` is a mask pthread_sigmask filled.
    unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, previous, std::ptr::null_mut()) };
}

/// Returns the window size as `(columns, rows)`: the terminal's, else `COLUMNS` and
/// `LINES`, else 80 by 24.
pub fn window_size() -> (usize, usize) {
    for fd in [0, 1] {
        let mut size = MaybeUninit::<libc::winsize>::zeroed();
        // SAFETY: TIOCGWINSZ fills the winsize it is given.
        let status = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, size.as_mut_ptr()) };
        if status == 0 {
            // SAFETY: zero-initialized and filled by the ioctl.
            let size = unsafe { size.assume_init() };
            if size.ws_col > 0 {
                let rows = if size.ws_row > 0 { usize::from(size.ws_row) } else { 24 };
                return (usize::from(size.ws_col), rows);
            }
        }
    }
    let env = |name: &str, fallback: usize| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|&value| value > 0)
            .unwrap_or(fallback)
    };
    (env("COLUMNS", 80), env("LINES", 24))
}

/// The result of reading one byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    Byte(u8),
    /// End of input, or a read error GNU also treats as end of input.
    Eof,
    /// A signal interrupted the read.
    Interrupted,
}

/// Reads one byte from `fd`, blocking.
pub fn read_byte(fd: libc::c_int) -> Read {
    let mut byte = 0u8;
    // SAFETY: reads at most one byte into a local.
    let count = unsafe { libc::read(fd, (&mut byte as *mut u8).cast(), 1) };
    match count {
        1 => Read::Byte(byte),
        0 => Read::Eof,
        _ if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) => Read::Interrupted,
        _ => Read::Eof,
    }
}

/// Returns whether `fd` has input within `timeout_us` microseconds, as GNU's
/// `_rl_input_available` asks `select`; an interrupted wait counts as no input.
pub fn input_available(fd: libc::c_int, timeout_us: i64) -> bool {
    // SAFETY: the descriptor sets and the timeout are locals that `select` reads and
    // writes; `fd` is below `FD_SETSIZE` (standard input).
    unsafe {
        let mut read: libc::fd_set = std::mem::zeroed();
        let mut except: libc::fd_set = std::mem::zeroed();
        libc::FD_ZERO(&mut read);
        libc::FD_ZERO(&mut except);
        libc::FD_SET(fd, &mut read);
        libc::FD_SET(fd, &mut except);
        let mut timeout = libc::timeval { tv_sec: (timeout_us / 1_000_000) as _, tv_usec: (timeout_us % 1_000_000) as _ };
        libc::select(fd + 1, &mut read, std::ptr::null_mut(), &mut except, &mut timeout) > 0
    }
}

/// Writes every byte of `bytes` to `fd`, retrying after signals and giving up on
/// errors (output is best effort, as in GNU).
pub fn write_all(fd: libc::c_int, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        // SAFETY: the pointer and length describe a live slice.
        let count = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
        if count > 0 {
            bytes = &bytes[count as usize..];
        } else if count < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        } else {
            return;
        }
    }
}

/// Installs the handler for every signal whose disposition is not `SIG_IGN`.
fn install_handlers() {
    for (index, &signal) in SIGNALS.iter().enumerate() {
        if REPLACED[index].load(Ordering::SeqCst) {
            continue;
        }
        let mut previous = MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: querying a disposition writes the struct it is given.
        if unsafe { libc::sigaction(signal, std::ptr::null(), previous.as_mut_ptr()) } != 0 {
            continue;
        }
        // SAFETY: zero-initialized and filled by sigaction.
        let previous = unsafe { previous.assume_init() };
        if previous.sa_sigaction == libc::SIG_IGN {
            continue;
        }
        // SAFETY: the handler is not installed yet, so nothing reads the slot.
        unsafe { PREVIOUS[index].set(previous) };
        REPLACED[index].store(true, Ordering::SeqCst);
        let ours = our_action();
        // SAFETY: `ours` is a valid sigaction for a handler with the plain signature.
        unsafe { libc::sigaction(signal, &ours, std::ptr::null_mut()) };
    }
}

/// Puts back the dispositions `install_handlers` replaced, unless the program has
/// installed its own handler since.
fn remove_handlers() {
    for (index, &signal) in SIGNALS.iter().enumerate() {
        if !REPLACED[index].swap(false, Ordering::SeqCst) {
            continue;
        }
        let mut current = MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: querying a disposition writes the struct it is given.
        if unsafe { libc::sigaction(signal, std::ptr::null(), current.as_mut_ptr()) } != 0 {
            continue;
        }
        // SAFETY: zero-initialized and filled by sigaction.
        let current = unsafe { current.assume_init() };
        if current.sa_sigaction != handler_address() {
            continue;
        }
        // SAFETY: the slot was set when REPLACED was raised.
        unsafe { libc::sigaction(signal, PREVIOUS[index].as_ptr(), std::ptr::null_mut()) };
    }
}

/// Returns the disposition that runs `on_signal`, without `SA_RESTART`.
fn our_action() -> libc::sigaction {
    // SAFETY: an all-zero sigaction is a valid starting point.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = handler_address();
    action.sa_flags = 0;
    // SAFETY: sigemptyset initializes the mask in place.
    unsafe { libc::sigemptyset(&mut action.sa_mask) };
    action
}

/// Returns `on_signal` as a disposition value.
fn handler_address() -> libc::sighandler_t {
    on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t
}

/// Returns the position of `signal` in `SIGNALS`.
fn signal_index(signal: libc::c_int) -> Option<usize> {
    SIGNALS.iter().position(|&candidate| candidate == signal)
}

/// Runs the disposition saved at `index` for `signal` the way the kernel would have:
/// the default action or ignore through `raise`, a handler by calling it.
fn run_previous(index: usize, signal: libc::c_int) {
    // SAFETY: the slot was set when the handler was installed.
    let previous = unsafe { PREVIOUS[index].get() };
    if previous.sa_sigaction == libc::SIG_IGN {
        return;
    }
    // SAFETY: restores the saved disposition, unblocks the signal and raises it; the
    // default action may stop or end the process here.
    unsafe {
        libc::sigaction(signal, PREVIOUS[index].as_ptr(), std::ptr::null_mut());
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, signal);
        libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
        libc::raise(signal);
        let ours = our_action();
        libc::sigaction(signal, &ours, std::ptr::null_mut());
    }
}

/// Echoes the control character of `signal` (`^C`, `^\`, `^Z`) when the saved
/// terminal echoes control characters, as GNU's `_rl_echo_signal_char` does.
fn echo_signal_char(signal: libc::c_int, saved: &libc::termios) {
    if saved.c_lflag & libc::ECHOCTL == 0 {
        return;
    }
    let slot = match signal {
        libc::SIGINT => libc::VINTR,
        libc::SIGQUIT => libc::VQUIT,
        libc::SIGTSTP => libc::VSUSP,
        _ => return,
    };
    let character = saved.c_cc[slot];
    if character == libc::_POSIX_VDISABLE {
        return;
    }
    let echoed = if character < 0x20 || character == 0x7f {
        [b'^', character ^ 0x40]
    } else {
        [character, 0]
    };
    let len = if echoed[1] == 0 { 1 } else { 2 };
    write_all(1, &echoed[..len]);
}

/// The signal handler: see the module documentation.
extern "C" fn on_signal(signal: libc::c_int) {
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    let Some(index) = signal_index(signal) else {
        return;
    };
    if signal == libc::SIGWINCH {
        RESIZED.store(true, Ordering::SeqCst);
        // SAFETY: the slot was set when the handler was installed.
        let previous = unsafe { PREVIOUS[index].get() };
        let handler = previous.sa_sigaction;
        if handler != libc::SIG_DFL && handler != libc::SIG_IGN && previous.sa_flags & libc::SA_SIGINFO == 0 {
            // SAFETY: a non-SA_SIGINFO handler has the plain one-argument signature.
            let function: extern "C" fn(libc::c_int) = unsafe { std::mem::transmute(handler) };
            function(signal);
        }
        set_errno(errno);
        return;
    }
    let was_raw = RAW.load(Ordering::SeqCst);
    if was_raw {
        // SAFETY: SAVED was set before RAW became true.
        let saved = unsafe { SAVED.get() };
        echo_signal_char(signal, &saved);
        write_all(1, PASTE_OFF);
        // SAFETY: restores a termios read from this terminal.
        unsafe { libc::tcsetattr(0, libc::TCSADRAIN, SAVED.as_ptr()) };
    }
    run_previous(index, signal);
    if was_raw {
        RESUMED.store(true, Ordering::SeqCst);
        RAW.store(false, Ordering::SeqCst);
    }
    set_errno(errno);
}

/// Restores `errno` after a handler ran library calls.
fn set_errno(value: libc::c_int) {
    // SAFETY: the errno location of the current thread is always valid.
    unsafe {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            *libc::__errno_location() = value;
        }
        #[cfg(target_vendor = "apple")]
        {
            *libc::__error() = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The transitions hold back the handled signals, but leave `SIGTTOU` deliverable so
    /// a background job still stops before it changes the terminal; the previous mask
    /// comes back afterwards.
    #[test]
    fn transitions_block_the_handled_signals_but_sigttou() {
        let current = || {
            // SAFETY: a null set only queries the calling thread's mask.
            unsafe {
                let mut mask: libc::sigset_t = std::mem::zeroed();
                libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut mask);
                mask
            }
        };
        let previous = block_signals();
        let blocked = current();
        restore_signals(&previous);
        let restored = current();
        for &signal in &SIGNALS {
            // SAFETY: both sets were filled by pthread_sigmask.
            let (during, after, before) = unsafe {
                (
                    libc::sigismember(&blocked, signal),
                    libc::sigismember(&restored, signal),
                    libc::sigismember(&previous, signal),
                )
            };
            assert_eq!(during, i32::from(signal != libc::SIGTTOU || before == 1), "signal {signal}");
            assert_eq!(after, before, "signal {signal}");
        }
    }
}
