//! Purpose:
//! Emits the runtime half of PHP's execution time limit: the live `max_execution_time`
//! directive, `set_time_limit()`, the CPU timer that enforces it and the signal handler that
//! ends the program when it expires.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The main and web handler prologues (`__rt_time_limit_arm` with the startup value) and
//!   epilogues, the web request reset and the application shutdown
//!   (`__rt_time_limit_release`).
//!
//! Key details:
//! - php-src (`OnUpdateTimeout`, `zend_set_timeout_ex`) keeps the directive's text as given and
//!   reads the seconds with `strtol()`: `ini_set('max_execution_time', 'abc')` stores `abc` and
//!   disarms the timer, ` 12x` arms 12 seconds, and a negative value or one above 999999999
//!   arms nothing. `_time_limit_ptr` / `_time_limit_len` hold the text once the program changed
//!   it, as an owned heap copy; a zero pointer means "unchanged" and the readers answer the
//!   startup text the lowering passes in (`--ini` / `elephc.toml`, `0` by default).
//! - The timer is `ITIMER_PROF`, CPU time of the whole process as in php-src's non-ZTS
//!   builds, so `sleep()` and blocking I/O do not count. `_time_limit_mode` selects it: `0`
//!   arms nothing (libraries and `--web-lifecycle=application`, which the prologue never
//!   configures), `1` is `ITIMER_PROF` / `SIGPROF`, `2` is `ITIMER_VIRTUAL` / `SIGVTALRM`
//!   for a `--with-monitoring` build, whose sampler owns `ITIMER_PROF`.
//! - `__rt_time_limit_expired` runs in signal context, so it allocates nothing and calls only
//!   `write()` and `_exit()`: it formats PHP's fatal error in its own frame, routes it like
//!   the other diagnostics (`display_errors`, the `E_ERROR` bit of `error_reporting`) and
//!   exits with 255. It cannot know the interrupted statement, so the location reads
//!   `Unknown on line 0` like the allocator's fatal, and shutdown functions, destructors and
//!   open output buffers do not run, where php-src unwinds to them.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

use super::ini_config::{branch_if_space, branch_unless_digit};

/// The runtime words of the time limit: the owned directive text and its length, the armed
/// seconds the fatal error reports, and the timer selection.
pub(crate) const TIME_LIMIT_WORDS: [&str; 4] =
    ["_time_limit_ptr", "_time_limit_len", "_time_limit_seconds", "_time_limit_mode"];

/// Address of the hosted-extension engine's deferral hook, `i64 hook(i32 signal)`, or zero. The
/// `--web` entry of a program hosting extensions stores it; the handler returns when it answers
/// nonzero, and the engine raises the signal again once the extension released its lock. Called
/// with the negated signal, it forgets that deferral: `__rt_time_limit_arm` replaced the limit.
pub(crate) const TIME_LIMIT_DEFER_HOOK: &str = "_time_limit_defer_hook";

/// The fixed pieces of php-src's timeout fatal error.
pub(crate) const TIME_LIMIT_TEXTS: [(&str, &str); 4] = [
    ("_time_limit_prefix", "\nFatal error: Maximum execution time of "),
    ("_time_limit_second", " second"),
    ("_time_limit_plural", "s"),
    ("_time_limit_tail", " exceeded in Unknown on line 0\n"),
];

/// The largest value `zend_set_timeout_ex()` arms; anything above it, like a negative value,
/// arms nothing.
pub(crate) const MAX_TIMEOUT_SECONDS: i64 = 999_999_999;

/// The `_time_limit_mode` value that arms `ITIMER_PROF`.
pub(crate) const MODE_PROF: i64 = 1;
/// The `_time_limit_mode` value that arms `ITIMER_VIRTUAL`.
pub(crate) const MODE_VIRTUAL: i64 = 2;

/// Appends the data directives of this module: the words and the fatal error texts.
pub(crate) fn emit_time_limit_data(out: &mut String, target: crate::codegen_support::platform::Target) {
    for symbol in TIME_LIMIT_WORDS.into_iter().chain([TIME_LIMIT_DEFER_HOOK]) {
        out.push_str(&crate::codegen_support::data_section::comm_directive(symbol, 8, target));
    }
    for (symbol, value) in TIME_LIMIT_TEXTS {
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
}

/// Returns the byte length of the text stored at `symbol`.
fn text_len(symbol: &str) -> usize {
    TIME_LIMIT_TEXTS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, value)| value.len())
        .expect("known time limit text")
}

// Frame of `__rt_time_limit_arm`: the seconds, the timer and its signal, and the
// `struct itimerval` (interval seconds and microseconds, then value seconds and microseconds).
const A_SECONDS: usize = 8;
const A_WHICH: usize = 16;
const A_SIGNAL: usize = 24;
const A_TIMER: usize = 64;
const A_FRAME: usize = 80;

// Frame of the directive readers and writers.
const D_NEW: usize = 8;
const D_NEW_LEN: usize = 16;
const D_STARTUP: usize = 24;
const D_STARTUP_LEN: usize = 32;
const D_OLD: usize = 40;
const D_OLD_LEN: usize = 48;
const D_NEGATIVE: usize = 56;
const D_FRAME: usize = 80;

// Frame of `__rt_set_time_limit`: the startup text and the decimal digits of the argument.
const S_STARTUP: usize = 8;
const S_STARTUP_LEN: usize = 16;
const S_LEN: usize = 24;
const S_BUF: usize = 64;
const S_FRAME: usize = 80;

// Frame of the signal handler: the descriptor, the length, the armed seconds, the signal and the
// message buffer.
const X_FD: usize = 8;
const X_LEN: usize = 16;
const X_SECONDS: usize = 24;
const X_SIGNAL: usize = 32;
const X_BUF: usize = 176;
const X_BUF_SIZE: usize = 128;
const X_FRAME: usize = 192;

/// Emits every helper of this module.
pub fn emit_time_limit(emitter: &mut Emitter) {
    assert!(A_FRAME - 16 >= A_TIMER && A_TIMER - 32 >= A_SIGNAL);
    assert!(D_FRAME - 16 >= D_NEGATIVE);
    assert!(S_FRAME - 16 >= S_BUF && S_BUF - 24 >= S_LEN);
    assert!(X_FRAME - 16 >= X_BUF && X_BUF - X_BUF_SIZE >= X_SIGNAL);
    let message: usize = TIME_LIMIT_TEXTS.iter().map(|(_, text)| text.len()).sum();
    assert!(message + 9 <= X_BUF_SIZE, "the fatal error fits the handler's buffer");
    emit_arm(emitter);
    emit_get(emitter);
    emit_set(emitter);
    emit_set_time_limit(emitter);
    emit_release(emitter);
    emit_expired(emitter);
}

/// Emits `__rt_time_limit_arm(seconds)`: disarms the timer, records the seconds and, when they
/// are in `1..=999999999` and a timer is configured, installs the handler and arms it again.
fn emit_arm(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: time limit arm ---");
    emitter.label_global("__rt_time_limit_arm");
    abi::emit_frame_prologue(emitter, A_FRAME);
    let mut a = Asm::new(emitter, "__rt_time_limit_arm");
    let [t0, t1, t2, ..] = a.t;
    let seconds = a.arg(0);
    a.note("-- php arms nothing for a negative value or one above 999999999 --");
    a.bri(Cond::Le, seconds, 0, "none");
    a.li(t0, MAX_TIMEOUT_SECONDS);
    a.br(Cond::Le, seconds, t0, "keep");
    a.label("none");
    a.li(seconds, 0);
    a.label("keep");
    a.store(seconds, A_SECONDS);
    abi::emit_load_symbol_to_reg(a.e, t0, TIME_LIMIT_WORDS[3], 0);
    a.bri(Cond::Ne, t0, 0, "timer");
    a.note("-- no timer here: the value is only recorded --");
    abi::emit_store_reg_to_symbol(a.e, seconds, TIME_LIMIT_WORDS[2], 0);
    a.jmp("done");

    a.label("timer");
    a.note("-- mode 1 is ITIMER_PROF (2) with SIGPROF (27), mode 2 ITIMER_VIRTUAL (1) with SIGVTALRM (26) --");
    a.li(t1, 3);
    a.sub(t1, t0);
    a.store(t1, A_WHICH);
    a.li(t1, 28);
    a.sub(t1, t0);
    a.store(t1, A_SIGNAL);
    a.note("-- zend_unset_timeout(): disarm with a zeroed itimerval --");
    a.area(t0, A_TIMER);
    a.li(t1, 0);
    for offset in [0, 8, 16, 24] {
        a.store_word(t1, t0, offset);
    }
    let (which, value, old) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(which, A_WHICH);
    a.area(value, A_TIMER);
    a.li(old, 0);
    a.e.bl_c("setitimer");
    a.note("-- an expiry of the old limit still waiting for an extension's lock is void --");
    abi::emit_load_symbol_to_reg(a.e, t0, TIME_LIMIT_DEFER_HOOK, 0);
    a.bri(Cond::Eq, t0, 0, "voided");
    a.load(t1, A_SIGNAL);
    let cancelled = a.arg(0);
    a.li(cancelled, 0);
    a.sub(cancelled, t1);
    abi::emit_call_reg(a.e, t0);
    a.label("voided");
    a.load(t2, A_SECONDS);
    abi::emit_store_reg_to_symbol(a.e, t2, TIME_LIMIT_WORDS[2], 0);
    a.bri(Cond::Eq, t2, 0, "done");

    a.note("-- zend_set_timeout(): install the handler, then arm the remaining seconds --");
    let (signal, handler) = (a.arg(0), a.arg(1));
    a.load(signal, A_SIGNAL);
    a.symbol(handler, "__rt_time_limit_expired");
    a.e.bl_c("signal");
    a.area(t0, A_TIMER);
    a.load(t1, A_SECONDS);
    a.store_word(t1, t0, 16);
    let (which, value, old) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(which, A_WHICH);
    a.area(value, A_TIMER);
    a.li(old, 0);
    a.e.bl_c("setitimer");
    a.label("done");
    abi::emit_frame_restore(a.e, A_FRAME);
    abi::emit_return(a.e);
}

/// Loads the live directive text into `pointer`/`length`, or the startup text of the frame
/// when the program has not changed it.
fn load_current_text(a: &mut Asm<'_>, pointer: &str, length: &str, prefix: &str) {
    let startup = format!("{prefix}_startup");
    let loaded = format!("{prefix}_loaded");
    abi::emit_load_symbol_to_reg(a.e, pointer, TIME_LIMIT_WORDS[0], 0);
    a.branch_const(Cond::Eq, pointer, 0, &startup);
    abi::emit_load_symbol_to_reg(a.e, length, TIME_LIMIT_WORDS[1], 0);
    abi::emit_jump(a.e, &loaded);
    a.bind(&startup);
    a.load(pointer, D_STARTUP);
    a.load(length, D_STARTUP_LEN);
    a.bind(&loaded);
}

/// Emits `__rt_time_limit_get(startup, startup_len)`: a fresh copy of the directive text.
fn emit_get(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: max_execution_time read ---");
    emitter.label_global("__rt_time_limit_get");
    abi::emit_frame_prologue(emitter, D_FRAME);
    let mut a = Asm::new(emitter, "__rt_time_limit_get");
    let (first, second) = (a.arg(0), a.arg(1));
    a.store(first, D_STARTUP);
    a.store(second, D_STARTUP_LEN);
    let [pointer, length] = a.text;
    load_current_text(&mut a, pointer, length, "__rt_time_limit_get");
    a.call("__rt_str_persist");
    abi::emit_frame_restore(a.e, D_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_time_limit_set(new, new_len, startup, startup_len)`: installs an owned copy of
/// the new text, rearms the timer with its `strtol()` seconds and answers the previous text as
/// a fresh string, which the caller owns.
fn emit_set(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: max_execution_time write ---");
    emitter.label_global("__rt_time_limit_set");
    abi::emit_frame_prologue(emitter, D_FRAME);
    let mut a = Asm::new(emitter, "__rt_time_limit_set");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    for (index, slot) in [D_NEW, D_NEW_LEN, D_STARTUP, D_STARTUP_LEN].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    let [pointer, length] = a.text;

    a.note("-- the previous text: the owned copy changes hands, the startup text is copied --");
    abi::emit_load_symbol_to_reg(a.e, t0, TIME_LIMIT_WORDS[0], 0);
    a.bri(Cond::Eq, t0, 0, "startup");
    a.store(t0, D_OLD);
    abi::emit_load_symbol_to_reg(a.e, t0, TIME_LIMIT_WORDS[1], 0);
    a.store(t0, D_OLD_LEN);
    a.jmp("install");
    a.label("startup");
    a.load(pointer, D_STARTUP);
    a.load(length, D_STARTUP_LEN);
    a.call("__rt_str_persist");
    a.store(pointer, D_OLD);
    a.store(length, D_OLD_LEN);

    a.label("install");
    a.load(pointer, D_NEW);
    a.load(length, D_NEW_LEN);
    a.call("__rt_str_persist");
    abi::emit_store_reg_to_symbol(a.e, pointer, TIME_LIMIT_WORDS[0], 0);
    abi::emit_store_reg_to_symbol(a.e, length, TIME_LIMIT_WORDS[1], 0);

    a.note("-- strtol(): spaces, an optional sign, then decimal digits --");
    // The persisted copy is still in the text registers: reloading it from the words would
    // lose the pointer on AArch64, whose symbol loads borrow x9, the first `t` register.
    a.mov(t0, pointer);
    a.mov(t1, length);
    a.li(t2, 0);
    a.label("space");
    a.br(Cond::Hs, t2, t1, "parsed_sign");
    a.ldrb(t3, t0, t2);
    let next_space = a.local("next_space");
    branch_if_space(&mut a, t3, t4, &next_space);
    a.jmp("sign");
    a.label("next_space");
    a.addi(t2, 1);
    a.jmp("space");
    a.label("sign");
    a.li(t5, 0);
    a.bri(Cond::Eq, t3, 43, "skip_sign");
    a.bri(Cond::Ne, t3, 45, "digits");
    a.li(t5, 1);
    a.label("skip_sign");
    a.addi(t2, 1);
    a.jmp("digits");
    a.label("parsed_sign");
    a.li(t5, 0);
    a.label("digits");
    a.note("-- accumulate up to 10^9: anything that large arms nothing --");
    a.store(t5, D_NEGATIVE);
    a.li(t5, 0);
    a.label("digit");
    a.br(Cond::Hs, t2, t1, "number");
    a.ldrb(t3, t0, t2);
    let number = a.local("number");
    branch_unless_digit(&mut a, t3, t4, &number);
    a.addi(t2, 1);
    a.li(t4, MAX_TIMEOUT_SECONDS);
    a.br(Cond::Gt, t5, t4, "digit");
    a.mov(t4, t5);
    a.shl(t4, 3);
    a.shl(t5, 1);
    a.add(t5, t4);
    a.subi(t3, 48);
    a.add(t5, t3);
    a.jmp("digit");
    a.label("number");
    a.load(t4, D_NEGATIVE);
    a.bri(Cond::Eq, t4, 0, "arm");
    a.li(t5, 0);
    a.label("arm");
    let seconds = a.arg(0);
    a.mov(seconds, t5);
    a.call("__rt_time_limit_arm");
    a.load(pointer, D_OLD);
    a.load(length, D_OLD_LEN);
    abi::emit_frame_restore(a.e, D_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_set_time_limit(seconds, startup, startup_len)`: php-src's `set_time_limit()`
/// writes the decimal seconds through the directive, so this formats them, stores them like
/// `ini_set()` and answers `true`.
fn emit_set_time_limit(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: set_time_limit ---");
    emitter.label_global("__rt_set_time_limit");
    abi::emit_frame_prologue(emitter, S_FRAME);
    let mut a = Asm::new(emitter, "__rt_set_time_limit");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let (seconds, startup, startup_len) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(t2, seconds);
    a.store(startup, S_STARTUP);
    a.store(startup_len, S_STARTUP_LEN);
    a.note("-- ZEND_LONG_FMT: a minus sign, then the magnitude as an unsigned number --");
    a.area(t0, S_BUF);
    a.li(t1, 0);
    a.bri(Cond::Ge, t2, 0, "digits");
    a.li(t3, 45);
    a.strb(t3, t0, t1);
    a.addi(t1, 1);
    a.li(t3, 0);
    a.sub(t3, t2);
    a.mov(t2, t3);
    a.label("digits");
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    a.store(t1, S_LEN);
    let (new, new_len, old_startup, old_startup_len) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.area(new, S_BUF);
    a.load(new_len, S_LEN);
    a.load(old_startup, S_STARTUP);
    a.load(old_startup_len, S_STARTUP_LEN);
    a.call("__rt_time_limit_set");
    a.note("-- set_time_limit() discards the previous text --");
    let [pointer, _] = a.text;
    let ret = a.ret;
    a.mov(ret, pointer);
    elephc_memoir::buffers::owned_bytes::emit_release_safe_result(a.e);
    a.li(ret, 1);
    abi::emit_frame_restore(a.e, S_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_time_limit_release`, which frees the owned text and disarms the timer: program
/// exit, the end of a web request and the next request's reset call it.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: time limit release ---");
    emitter.label_global("__rt_time_limit_release");
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, "__rt_time_limit_release");
    let block = a.ret;
    abi::emit_load_symbol_to_reg(a.e, block, TIME_LIMIT_WORDS[0], 0);
    elephc_memoir::buffers::owned_bytes::emit_release_safe_result(a.e);
    abi::emit_store_zero_to_symbol(a.e, TIME_LIMIT_WORDS[0], 0);
    abi::emit_store_zero_to_symbol(a.e, TIME_LIMIT_WORDS[1], 0);
    let seconds = a.arg(0);
    a.li(seconds, 0);
    a.call("__rt_time_limit_arm");
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Emits `__rt_time_limit_expired(signal)`, the timer's signal handler.
///
/// It writes `Fatal error: Maximum execution time of N second(s) exceeded` with one `write()`
/// and ends the process with `_exit(255)`. An expiry that arrives after the limit was lifted
/// returns to the interrupted code instead, and so does one inside a hosted extension's critical
/// section (`TIME_LIMIT_DEFER_HOOK`).
fn emit_expired(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: time limit expired (signal handler) ---");
    emitter.label_global("__rt_time_limit_expired");
    abi::emit_frame_prologue(emitter, X_FRAME);
    let mut a = Asm::new(emitter, "__rt_time_limit_expired");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let signal = a.arg(0);
    a.store(signal, X_SIGNAL);
    a.note("-- a stale expiry of a lifted limit is ignored --");
    abi::emit_load_symbol_to_reg(a.e, t0, TIME_LIMIT_WORDS[2], 0);
    a.bri(Cond::Eq, t0, 0, "return");
    // Kept in the frame: a symbol load below would clobber the message pointer on AArch64,
    // where it borrows x9, the first `t` register.
    a.store(t0, X_SECONDS);

    a.note("-- an extension holding a lock other processes wait for must release it first --");
    abi::emit_load_symbol_to_reg(a.e, t0, TIME_LIMIT_DEFER_HOOK, 0);
    a.bri(Cond::Eq, t0, 0, "expire");
    a.load(signal, X_SIGNAL);
    abi::emit_call_reg(a.e, t0);
    let deferred = a.ret;
    a.bri(Cond::Ne, deferred, 0, "return");
    a.label("expire");

    a.note("-- php displays the E_ERROR only when error_reporting includes it --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_error_reporting", 0);
    a.keep_low(t0, 1);
    a.bri(Cond::Eq, t0, 0, "exit");
    a.note("-- display_errors: 0 hides the error, 2 sends it to stderr, otherwise stdout --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_display_errors", 0);
    a.bri(Cond::Eq, t0, 0, "exit");
    a.li(t1, 1);
    a.bri(Cond::Ne, t0, 2, "descriptor");
    a.li(t1, 2);
    a.label("descriptor");
    a.store(t1, X_FD);

    a.note("-- format the message in the frame: nothing here may allocate --");
    a.area(t0, X_BUF);
    a.li(t1, 0);
    a.append_symbol(t0, t1, TIME_LIMIT_TEXTS[0].0, text_len(TIME_LIMIT_TEXTS[0].0), [t2, t3, t4]);
    a.load(t2, X_SECONDS);
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    a.append_symbol(t0, t1, TIME_LIMIT_TEXTS[1].0, text_len(TIME_LIMIT_TEXTS[1].0), [t2, t3, t4]);
    a.load(t2, X_SECONDS);
    a.bri(Cond::Eq, t2, 1, "singular");
    a.append_symbol(t0, t1, TIME_LIMIT_TEXTS[2].0, text_len(TIME_LIMIT_TEXTS[2].0), [t2, t3, t4]);
    a.label("singular");
    a.append_symbol(t0, t1, TIME_LIMIT_TEXTS[3].0, text_len(TIME_LIMIT_TEXTS[3].0), [t2, t3, t4]);
    a.store(t1, X_LEN);
    let (descriptor, buffer, length) = (a.arg(0), a.arg(1), a.arg(2));
    a.area(buffer, X_BUF);
    a.load(length, X_LEN);
    a.load(descriptor, X_FD);
    a.e.bl_c("write");

    a.label("exit");
    let status = a.arg(0);
    a.li(status, 255);
    a.e.bl_c("_exit");

    a.label("return");
    abi::emit_frame_restore(a.e, X_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every helper is emitted on both architectures and calls what it needs.
    #[test]
    fn time_limit_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_time_limit(&mut emitter);
            let assembly = emitter.output();
            for label in [
                "__rt_time_limit_arm:",
                "__rt_time_limit_get:",
                "__rt_time_limit_set:",
                "__rt_set_time_limit:",
                "__rt_time_limit_release:",
                "__rt_time_limit_expired:",
            ] {
                assert!(assembly.contains(label), "{name}: {label}");
            }
            for helper in ["setitimer", "signal", "write", "_exit", "__rt_str_persist", "__rt_heap_free_safe"] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
        }
    }

    /// Verifies the fatal error texts escape their newlines for `.ascii`.
    #[test]
    fn time_limit_texts_escape_their_newlines() {
        let mut out = String::new();
        emit_time_limit_data(&mut out, Target::parse("linux-x86_64").expect("supported target"));
        assert!(out.contains("_time_limit_prefix:\n    .ascii \"\\nFatal error: Maximum execution time of \""), "{out}");
        assert!(out.contains("_time_limit_tail:\n    .ascii \" exceeded in Unknown on line 0\\n\""), "{out}");
        assert!(out.contains("_time_limit_mode"));
        assert!(out.contains(TIME_LIMIT_DEFER_HOOK));
    }
}
