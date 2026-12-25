//! Purpose:
//! Emits the runtime behind ext/standard's `time_nanosleep()` and `time_sleep_until()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The lowerings in `crate::codegen::lower_inst::builtins::time_sleep`.
//!
//! Key details:
//! - Both follow php-src: one `nanosleep()` for `time_nanosleep()`, whose `EINTR` answers the
//!   time left as `["seconds" => ..., "nanoseconds" => ...]`; for `time_sleep_until()`,
//!   `gettimeofday()`, the target and the clock in nanoseconds as unsigned 64-bit values, and a
//!   `nanosleep()` resumed with the time left after every `EINTR`.
//! - The helpers report what the lowering must raise instead of raising it: a null cell for
//!   `time_nanosleep()`'s `EINVAL` `ValueError`, and a status word for `time_sleep_until()`'s
//!   range `ValueError` and past-time warning, so the diagnostics name the call's line.
//! - `struct timespec` is two 64-bit words on every supported target. `struct timeval`'s
//!   `tv_usec` is read as a 32-bit value: Darwin declares it `int32_t`, and Linux's 64-bit field
//!   holds the same value below one million in its low half.
//! - `EINTR` (4) and `EINVAL` (22) have the same values on Linux and Darwin.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::{Arch, Platform, Target}};

use super::process_info::{box_bool, box_hash, HASH_VALUE_MIXED, TAG_INT};

/// `time_sleep_until()`'s answer: `false`.
pub(crate) const SLEEP_UNTIL_FALSE: i64 = 0;
/// `time_sleep_until()`'s answer: `true`, the target was reached.
pub(crate) const SLEEP_UNTIL_TRUE: i64 = 1;
/// The target is already past: php-src warns and answers `false`.
pub(crate) const SLEEP_UNTIL_PAST: i64 = 2;
/// The target is NaN, negative or past 18446744073: php-src's `ValueError`.
pub(crate) const SLEEP_UNTIL_RANGE: i64 = 3;

/// php-src's ceiling, `(double)(UINT64_MAX / 1000000000)`, the last second whose nanoseconds
/// fit an unsigned 64-bit word.
pub(crate) const SLEEP_UNTIL_CEILING: u64 = u64::MAX / NANOS_PER_SECOND as u64;

const NANOS_PER_SECOND: i64 = 1_000_000_000;
const EINTR: i64 = 4;
const EINVAL: i64 = 22;
/// 2^63 as a double, the first target the x86_64 signed conversion cannot reach.
const TWO_POW_63_BITS: u64 = 0x43e0_0000_0000_0000;

/// The data symbols of the two keys of `time_nanosleep()`'s array.
const KEY_SECONDS: &str = "_rt_time_nanosleep_seconds";
const KEY_NANOSECONDS: &str = "_rt_time_nanosleep_nanoseconds";

// `__rt_time_nanosleep`: the hash, the boxed result, the request and the time left.
const N_HASH: usize = 8;
const N_RESULT: usize = 16;
const N_REQ: usize = 48;
const N_REM: usize = 64;
const NANO_FRAME: usize = N_REM + 16;

// `__rt_time_sleep_until`: the target (its bits, then its nanoseconds), the clock, the
// request and the time left.
const U_TARGET: usize = 8;
const U_CLOCK: usize = 32;
const U_REQ: usize = 48;
const U_REM: usize = 64;
const UNTIL_FRAME: usize = U_REM + 16;

/// Emits `__rt_time_nanosleep` and `__rt_time_sleep_until`.
pub fn emit_time_sleep(emitter: &mut Emitter) {
    assert!(N_REQ - 16 >= N_RESULT && U_CLOCK - 16 >= U_TARGET);
    emit_time_nanosleep(emitter);
    emit_time_sleep_until(emitter);
}

/// Emits the keys of `time_nanosleep()`'s array.
pub(crate) fn emit_time_sleep_data(out: &mut String, _target: Target) {
    for (symbol, key) in [(KEY_SECONDS, "seconds"), (KEY_NANOSECONDS, "nanoseconds")] {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{key}\"\n"));
    }
}

/// Returns the libc function that answers the address of the calling thread's `errno`.
fn errno_location(target: Target) -> String {
    match target.platform {
        Platform::Linux => target.extern_symbol("__errno_location"),
        _ => target.extern_symbol("__error"),
    }
}

/// Leaves `errno` in the result register, read as the 32-bit `int` it is.
fn load_errno(a: &mut Asm<'_>, scratch: &str) {
    let errno = errno_location(a.e.target);
    let ret = a.ret;
    a.call(&errno);
    a.li(scratch, 0);
    a.load_le(ret, ret, scratch, 4);
}

/// Emits `__rt_time_nanosleep(seconds, nanoseconds)`, which returns a fresh `Mixed` cell:
/// `true`, the array of the time left when a signal handler interrupted the sleep, or `false`;
/// or 0 for `EINVAL`, the `ValueError` the lowering throws.
fn emit_time_nanosleep(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: time_nanosleep ---");
    emitter.label_global("__rt_time_nanosleep");
    abi::emit_frame_prologue(emitter, NANO_FRAME);
    let nanosleep = emitter.target.extern_symbol("nanosleep");
    let mut a = Asm::new(emitter, "__rt_time_nanosleep");
    let [t0, ..] = a.t;
    let ret = a.ret;
    let (seconds, nanoseconds) = (a.arg(0), a.arg(1));
    a.note("-- sleep once, as php-src does --");
    a.area(t0, N_REQ);
    a.store_word(seconds, t0, 0);
    a.store_word(nanoseconds, t0, 8);
    let (request, remaining) = (a.arg(0), a.arg(1));
    a.area(request, N_REQ);
    a.area(remaining, N_REM);
    a.call(&nanosleep);
    a.sign_extend(ret, 4);
    a.bri(Cond::Eq, ret, 0, "slept");
    load_errno(&mut a, t0);
    a.bri(Cond::Eq, ret, EINTR, "interrupted");
    a.bri(Cond::Eq, ret, EINVAL, "invalid");
    box_bool(&mut a, false);
    a.jmp("done");

    a.label("invalid");
    a.li(ret, 0);
    a.jmp("done");

    a.label("slept");
    box_bool(&mut a, true);
    a.jmp("done");

    a.note("-- a signal handler interrupted the sleep: the time left, as php-src builds it --");
    a.label("interrupted");
    let (capacity, value_type) = (a.arg(0), a.arg(1));
    a.li(capacity, 8);
    a.li(value_type, HASH_VALUE_MIXED);
    a.call("__rt_hash_new");
    a.store(ret, N_HASH);
    for (offset, symbol, length) in [(0, KEY_SECONDS, 7), (8, KEY_NANOSECONDS, 11)] {
        let (low, high, tag) = (a.arg(3), a.arg(4), a.arg(5));
        a.area(low, N_REM);
        a.load_word(low, low, offset);
        a.li(high, 0);
        a.li(tag, TAG_INT);
        let (hash, key, key_length) = (a.arg(0), a.arg(1), a.arg(2));
        a.load(hash, N_HASH);
        a.symbol(key, symbol);
        a.li(key_length, length);
        a.call("__rt_hash_set");
        a.store(ret, N_HASH);
    }
    box_hash(&mut a, N_HASH, N_RESULT);
    a.label("done");
    abi::emit_frame_restore(a.e, NANO_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_time_sleep_until(timestamp)`, the target in the first float register, which
/// answers one of the `SLEEP_UNTIL_*` statuses.
fn emit_time_sleep_until(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: time_sleep_until ---");
    emitter.label_global("__rt_time_sleep_until");
    abi::emit_frame_prologue(emitter, UNTIL_FRAME);
    let gettimeofday = emitter.target.extern_symbol("gettimeofday");
    let nanosleep = emitter.target.extern_symbol("nanosleep");
    let x86 = emitter.target.arch == Arch::X86_64;
    let mut a = Asm::new(emitter, "__rt_time_sleep_until");
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    let range = a.local("range");
    a.note("-- keep the target while libc reads the clock, then read it as php-src does --");
    if x86 {
        a.e.instruction(&format!("movq {t0}, xmm0"));                            // the target's bits
    } else {
        a.e.instruction(&format!("fmov {t0}, d0"));                             // the target's bits
    }
    a.store(t0, U_TARGET);
    let (clock, zone) = (a.arg(0), a.arg(1));
    a.area(clock, U_CLOCK);
    a.li(zone, 0);
    a.call(&gettimeofday);
    a.sign_extend(ret, 4);
    a.bri(Cond::Ne, ret, 0, "false");

    a.note("-- php-src's range: NaN, a negative target and one past the ceiling throw --");
    a.load(t0, U_TARGET);
    a.li(t1, (SLEEP_UNTIL_CEILING as f64).to_bits() as i64);
    if x86 {
        a.e.instruction(&format!("movq xmm0, {t0}"));                           // the target
        a.e.instruction(&format!("movq xmm1, {t1}"));                           // the ceiling
        a.e.instruction("xorpd xmm2, xmm2");                                    // 0.0
        a.e.instruction("ucomisd xmm0, xmm2");                                  // a negative or NaN target sets the carry
        a.e.instruction(&format!("jb {range}"));                                // throw for it
        a.e.instruction("ucomisd xmm1, xmm0");                                  // a target past the ceiling sets the carry
        a.e.instruction(&format!("jb {range}"));                                // throw for it
    } else {
        a.e.instruction(&format!("fmov d0, {t0}"));                             // the target
        a.e.instruction(&format!("fmov d1, {t1}"));                             // the ceiling
        a.e.instruction("fcmp d0, #0.0");                                       // compare the target with 0.0
        a.e.instruction(&format!("b.lt {range}"));                              // a negative target, or NaN (unordered), throws
        a.e.instruction("fcmp d0, d1");                                         // compare the target with the ceiling
        a.e.instruction(&format!("b.gt {range}"));                              // a target past the ceiling throws
    }

    a.note("-- the target in nanoseconds, converted to an unsigned 64-bit word --");
    a.li(t1, NANOS_PER_SECOND);
    if x86 {
        let high = a.local("high");
        let converted = a.local("converted");
        a.e.instruction(&format!("cvtsi2sd xmm1, {t1}"));                       // 1e9 as a double
        a.e.instruction("mulsd xmm0, xmm1");                                    // the target in nanoseconds
        a.li(t2, TWO_POW_63_BITS as i64);
        a.e.instruction(&format!("movq xmm1, {t2}"));                           // 2^63 as a double
        a.e.instruction("ucomisd xmm0, xmm1");                                  // is the target beyond the signed range?
        a.e.instruction(&format!("jae {high}"));                                // convert it through the upper half
        a.e.instruction(&format!("cvttsd2si {t2}, xmm0"));                      // the nanoseconds of a target below 2^63
        a.e.instruction(&format!("jmp {converted}"));                           // the target is converted
        a.e.label(&high);
        a.e.instruction("subsd xmm0, xmm1");                                    // drop 2^63 from the target
        a.e.instruction(&format!("cvttsd2si {t2}, xmm0"));                      // convert what is left
        a.e.instruction(&format!("btc {t2}, 63"));                              // add 2^63 back as the top bit
        a.e.label(&converted);
    } else {
        a.e.instruction(&format!("ucvtf d1, {t1}"));                            // 1e9 as a double
        a.e.instruction("fmul d0, d0, d1");                                     // the target in nanoseconds
        a.e.instruction(&format!("fcvtzu {t2}, d0"));                           // truncated to an unsigned 64-bit word
    }
    a.store(t2, U_TARGET);

    a.note("-- the clock in nanoseconds: tv_sec * 1e9 + tv_usec * 1000 --");
    a.area(t3, U_CLOCK);
    a.load_word(t0, t3, 0);
    a.li(t2, 8);
    a.load_le(t3, t3, t2, 4);
    a.li(t2, 1000);
    if x86 {
        a.e.instruction(&format!("imul {t0}, {t1}"));                           // the clock's seconds in nanoseconds
        a.e.instruction(&format!("imul {t3}, {t2}"));                           // its microseconds in nanoseconds
    } else {
        a.e.instruction(&format!("mul {t0}, {t0}, {t1}"));                      // the clock's seconds in nanoseconds
        a.e.instruction(&format!("mul {t3}, {t3}, {t2}"));                      // its microseconds in nanoseconds
    }
    a.add(t0, t3);
    a.load(t2, U_TARGET);
    a.br(Cond::Lo, t2, t0, "past");

    a.note("-- sleep the difference, split in seconds and nanoseconds --");
    a.sub(t2, t0);
    if x86 {
        a.e.instruction(&format!("mov rax, {t2}"));                             // the nanoseconds to sleep
        a.e.instruction("xor edx, edx");                                        // clear the dividend's upper half
        a.e.instruction(&format!("div {t1}"));                                  // seconds in rax, nanoseconds in rdx
        a.e.instruction(&format!("mov {t3}, rax"));                             // the seconds to sleep
        a.e.instruction(&format!("mov {t0}, rdx"));                             // the nanoseconds left over
    } else {
        a.e.instruction(&format!("udiv {t3}, {t2}, {t1}"));                     // the seconds to sleep
        a.e.instruction(&format!("msub {t0}, {t3}, {t1}, {t2}"));               // the nanoseconds left over
    }
    a.area(t2, U_REQ);
    a.store_word(t3, t2, 0);
    a.store_word(t0, t2, 8);
    a.label("sleep");
    let (request, remaining) = (a.arg(0), a.arg(1));
    a.area(request, U_REQ);
    a.area(remaining, U_REM);
    a.call(&nanosleep);
    a.sign_extend(ret, 4);
    a.bri(Cond::Eq, ret, 0, "true");
    load_errno(&mut a, t0);
    a.bri(Cond::Ne, ret, EINTR, "false");
    a.note("-- a signal handler interrupted the sleep: sleep the time left --");
    a.area(t0, U_REM);
    a.area(t1, U_REQ);
    a.load_word(t2, t0, 0);
    a.store_word(t2, t1, 0);
    a.load_word(t2, t0, 8);
    a.store_word(t2, t1, 8);
    a.jmp("sleep");

    a.label("true");
    a.li(ret, SLEEP_UNTIL_TRUE);
    a.jmp("done");
    a.label("past");
    a.li(ret, SLEEP_UNTIL_PAST);
    a.jmp("done");
    a.label("range");
    a.li(ret, SLEEP_UNTIL_RANGE);
    a.jmp("done");
    a.label("false");
    a.li(ret, SLEEP_UNTIL_FALSE);
    a.label("done");
    abi::emit_frame_restore(a.e, UNTIL_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies both helpers are emitted on every supported target with the libc calls they
    /// need and the target's `errno` accessor.
    #[test]
    fn time_sleep_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_time_sleep(&mut emitter);
            let assembly = emitter.output();
            for helper in ["__rt_time_nanosleep:", "__rt_time_sleep_until:", "nanosleep", "gettimeofday"] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
            let errno = if target.platform == Platform::Linux { "__errno_location" } else { "___error" };
            assert!(assembly.contains(errno), "{name}: {errno}");
        }
    }

    /// Verifies every frame keeps the stack 16-byte aligned and its areas inside the frame.
    #[test]
    fn frames_keep_the_stack_aligned() {
        for frame in [NANO_FRAME, UNTIL_FRAME] {
            assert_eq!(frame % 16, 0);
        }
        assert!(N_REM + 16 <= NANO_FRAME && U_REM + 16 <= UNTIL_FRAME);
    }

    /// Verifies the range ceiling is php-src's 18446744073 and survives the double conversion.
    #[test]
    fn ceiling_follows_php_src() {
        assert_eq!(SLEEP_UNTIL_CEILING, 18_446_744_073);
        assert_eq!(SLEEP_UNTIL_CEILING as f64, 18_446_744_073.0);
        assert_eq!(f64::from_bits(TWO_POW_63_BITS), 9_223_372_036_854_775_808.0);
    }
}
