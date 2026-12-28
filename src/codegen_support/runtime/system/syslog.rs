//! Purpose:
//! Emits the runtime behind `openlog()`, `syslog()` and `closelog()`, and the release of the
//! system logger at the end of a program or a web request.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The lowerings in `crate::codegen::lower_inst::builtins::syslog`, and the program and web
//!   request teardown, which call `__rt_syslog_release`.
//!
//! Key details:
//! - The helpers follow php-src's `ext/standard/syslog.c` and `main/php_syslog.c` as of PHP
//!   8.5.13: `openlog()` keeps a C copy of the prefix (php's `BG(syslog_device)`), because the C
//!   library keeps the pointer; `syslog()` opens the log as `php` with `LOG_USER` (the defaults
//!   of `syslog.ident` and `syslog.facility`) when nothing opened it; `closelog()` and the
//!   release clear the open flag (php's `PG(have_called_openlog)`) and free the copy.
//! - php 8.1 to 8.3 leave the opening to the C library, which goes on with the options and the
//!   facility of the last `openlog()` after a `closelog()` and names the entries `php`, after
//!   the program. For those profiles the implicit open repeats the values it kept.
//! - php 8.0 reads the message as a C string, up to its first NUL byte.
//! - A message goes through php's default `syslog.filter=no-ctrl`: printable ASCII and bytes
//!   from 0x80 pass, each `\n` ends an entry, and every other byte is written as `\xNN`. The
//!   entries are sent as `syslog(priority, "%s", entry)`, so `%` stays literal.
//! - `syslog()` is variadic: Apple's AArch64 ABI reads the entry from the stack, at `[sp]`, the
//!   other targets from the third argument register; the call passes it in both places, and
//!   x86_64 clears `al`, the count of vector registers a variadic call uses.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, compile_php_version, emit::Emitter, platform::{Arch, Target}};
use crate::php_version::PhpVersion;

/// Set while the C library's log is open, php-src's `PG(have_called_openlog)`.
const OPENED: &str = "_rt_syslog_opened";
/// The C copy of the prefix `openlog()` passed, php-src's `BG(syslog_device)`, or 0.
const DEVICE: &str = "_rt_syslog_device";
/// The options of the last `openlog()`, which only php 8.1 to 8.3 programs keep.
const LAST_FLAGS: &str = "_rt_syslog_last_flags";
/// The facility of the last `openlog()`, kept likewise. It starts at `LOG_USER`, the C library's
/// own default: current glibc and musl take 0 as `LOG_KERN`.
const LAST_FACILITY: &str = "_rt_syslog_last_facility";

/// The texts the helpers pass to the C library: their symbols and contents.
const TEXTS: [(&str, &str); 3] = [
    // php-src's default `syslog.ident`.
    ("_rt_syslog_ident", "php\0"),
    ("_rt_syslog_format", "%s\0"),
    ("_rt_syslog_hex", "0123456789abcdef"),
];

/// php-src's default `syslog.facility`, `LOG_USER`, on every supported target.
const LOG_USER: i64 = 8;

// `__rt_openlog`: the prefix and its length, the options, the facility, the new copy and the
// copy it replaces.
const O_PREFIX: usize = 8;
const O_LENGTH: usize = 16;
const O_FLAGS: usize = 24;
const O_FACILITY: usize = 32;
const O_COPY: usize = 40;
const O_OLD: usize = 48;
const OPEN_FRAME: usize = O_OLD + 16;

// `__rt_syslog`: the priority, the message and its length, the filtered entry, the next byte
// of the message and the length of the entry. The last slot is `[sp]`, where Apple's AArch64
// ABI reads the first variadic argument.
const L_PRIORITY: usize = 8;
const L_MESSAGE: usize = 16;
const L_LENGTH: usize = 24;
const L_BUFFER: usize = 32;
const L_INDEX: usize = 40;
const L_FILL: usize = 48;
const L_VARARG: usize = 64;
const LOG_FRAME: usize = L_VARARG + 16;

/// Returns whether a `syslog()` on a closed log goes on with the last options and facility.
fn keeps_last_options() -> bool {
    (PhpVersion::Php81..PhpVersion::Php84).contains(&compile_php_version())
}

/// Emits the four helpers.
pub fn emit_syslog(emitter: &mut Emitter) {
    emit_openlog(emitter);
    emit_syslog_entry(emitter);
    emit_closelog(emitter);
    emit_release(emitter);
}

/// Emits the logger state and the texts.
pub(crate) fn emit_syslog_data(out: &mut String, target: Target) {
    for symbol in [OPENED, DEVICE, LAST_FLAGS] {
        out.push_str(&crate::codegen_support::data_section::comm_directive(symbol, 8, target));
    }
    out.push_str(&format!(".p2align 3\n.globl {LAST_FACILITY}\n{LAST_FACILITY}:\n    .quad {LOG_USER}\n"));
    for (symbol, text) in TEXTS {
        let escaped = text.replace('\0', "\\0");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
}

/// Marks the log open. Clobbers `t1` (AArch64 symbol stores borrow `x9`, `t0`).
fn mark_opened(a: &mut Asm<'_>, opened: i64) {
    let t1 = a.t[1];
    a.li(t1, opened);
    abi::emit_store_reg_to_symbol(a.e, t1, OPENED, 0);
}

/// Emits `__rt_openlog(prefix, length, flags, facility)`, which answers 1.
fn emit_openlog(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: openlog ---");
    emitter.label_global("__rt_openlog");
    abi::emit_frame_prologue(emitter, OPEN_FRAME);
    let mut a = Asm::new(emitter, "__rt_openlog");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let (prefix, length, flags, facility) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    a.store(prefix, O_PREFIX);
    a.store(length, O_LENGTH);
    a.store(flags, O_FLAGS);
    a.store(facility, O_FACILITY);
    a.li(t0, 0);
    a.store(t0, O_OLD);

    a.note("-- a C copy of the prefix, as php-src's zend_strndup() makes --");
    let size = a.arg(0);
    a.load(size, O_LENGTH);
    a.addi(size, 1);
    a.e.bl_c("malloc");
    // Without memory the log opens with the copy it already has.
    a.bri(Cond::Eq, ret, 0, "open");
    a.store(ret, O_COPY);
    let (destination, source, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(destination, ret);
    a.load(source, O_PREFIX);
    a.load(count, O_LENGTH);
    a.e.bl_c("memcpy");
    a.load(t0, O_COPY);
    a.load(t1, O_LENGTH);
    a.li(t2, 0);
    a.strb(t2, t0, t1);
    a.note("-- the copy replaces the one kept, which is freed once the C library holds the new one --");
    abi::emit_load_symbol_to_reg(a.e, t1, DEVICE, 0);
    a.store(t1, O_OLD);
    a.load(t1, O_COPY);
    abi::emit_store_reg_to_symbol(a.e, t1, DEVICE, 0);

    a.label("open");
    let (ident, option, facility) = (a.arg(0), a.arg(1), a.arg(2));
    abi::emit_load_symbol_to_reg(a.e, ident, DEVICE, 0);
    a.load(option, O_FLAGS);
    a.load(facility, O_FACILITY);
    a.e.bl_c("openlog");
    mark_opened(&mut a, 1);
    if keeps_last_options() {
        for (slot, symbol) in [(O_FLAGS, LAST_FLAGS), (O_FACILITY, LAST_FACILITY)] {
            a.load(t1, slot);
            abi::emit_store_reg_to_symbol(a.e, t1, symbol, 0);
        }
    }
    let block = a.arg(0);
    a.load(block, O_OLD);
    a.e.bl_c("free");
    a.li(ret, 1);
    abi::emit_frame_restore(a.e, OPEN_FRAME);
    abi::emit_return(a.e);
}

/// Sends the entry built so far as `syslog(priority, "%s", entry)`.
fn send_entry(a: &mut Asm<'_>) {
    let [_, _, t2, _, t4, t5] = a.t;
    a.load(t4, L_BUFFER);
    a.load(t5, L_FILL);
    a.li(t2, 0);
    a.strb(t2, t4, t5);
    let (priority, format, entry) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(entry, L_BUFFER);
    if a.e.target.arch == Arch::AArch64 {
        // Apple's AArch64 ABI passes variadic arguments on the stack; the others read `x2`.
        a.store(entry, L_VARARG);
    }
    a.load(priority, L_PRIORITY);
    a.symbol(format, "_rt_syslog_format");
    if a.e.target.arch == Arch::X86_64 {
        a.e.instruction("xor eax, eax");                                        // a variadic call names the vector registers it uses: none
    }
    a.e.bl_c("syslog");
}

/// Emits `__rt_syslog(priority, message, length)`, which answers 1.
fn emit_syslog_entry(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: syslog ---");
    emitter.label_global("__rt_syslog");
    abi::emit_frame_prologue(emitter, LOG_FRAME);
    let mut a = Asm::new(emitter, "__rt_syslog");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    let (priority, message, length) = (a.arg(0), a.arg(1), a.arg(2));
    a.store(priority, L_PRIORITY);
    a.store(message, L_MESSAGE);
    a.store(length, L_LENGTH);

    a.note("-- php-src opens the log with syslog.ident and syslog.facility when nothing did --");
    abi::emit_load_symbol_to_reg(a.e, t1, OPENED, 0);
    a.bri(Cond::Ne, t1, 0, "opened");
    let (ident, option, facility) = (a.arg(0), a.arg(1), a.arg(2));
    a.symbol(ident, "_rt_syslog_ident");
    if keeps_last_options() {
        abi::emit_load_symbol_to_reg(a.e, option, LAST_FLAGS, 0);
        abi::emit_load_symbol_to_reg(a.e, facility, LAST_FACILITY, 0);
    } else {
        a.li(option, 0);
        a.li(facility, LOG_USER);
    }
    a.e.bl_c("openlog");
    mark_opened(&mut a, 1);
    a.label("opened");

    a.note("-- the filtered entry: at most four bytes per byte of the message, and a NUL --");
    let size = a.arg(0);
    a.load(size, L_LENGTH);
    a.shl(size, 2);
    a.addi(size, 1);
    a.e.bl_c("malloc");
    a.bri(Cond::Eq, ret, 0, "done");
    a.store(ret, L_BUFFER);
    a.li(t0, 0);
    a.store(t0, L_INDEX);
    a.store(t0, L_FILL);

    a.label("loop");
    a.load(t0, L_INDEX);
    a.load(t1, L_LENGTH);
    a.br(Cond::Hs, t0, t1, "last");
    a.load(t2, L_MESSAGE);
    a.ldrb(t3, t2, t0);
    if compile_php_version() < PhpVersion::Php81 {
        a.bri(Cond::Eq, t3, 0, "last");
    }
    a.addi(t0, 1);
    a.store(t0, L_INDEX);
    a.load(t4, L_BUFFER);
    a.load(t5, L_FILL);
    a.bri(Cond::Lo, t3, 0x20, "control");
    a.bri(Cond::Eq, t3, 0x7f, "escape");
    a.note("-- printable ASCII and bytes from 0x80 pass --");
    a.strb(t3, t4, t5);
    a.addi(t5, 1);
    a.store(t5, L_FILL);
    a.jmp("loop");

    a.label("control");
    a.bri(Cond::Eq, t3, 0x0a, "line");
    a.label("escape");
    a.note("-- any other byte is written as \\xNN --");
    a.li(t2, b'\\' as i64);
    a.strb(t2, t4, t5);
    a.addi(t5, 1);
    a.li(t2, b'x' as i64);
    a.strb(t2, t4, t5);
    a.addi(t5, 1);
    a.symbol(t1, "_rt_syslog_hex");
    a.mov(t2, t3);
    a.shr(t2, 4);
    a.ldrb(t2, t1, t2);
    a.strb(t2, t4, t5);
    a.addi(t5, 1);
    a.mov(t2, t3);
    a.keep_low(t2, 4);
    a.ldrb(t2, t1, t2);
    a.strb(t2, t4, t5);
    a.addi(t5, 1);
    a.store(t5, L_FILL);
    a.jmp("loop");

    a.label("line");
    a.note("-- a newline ends an entry --");
    send_entry(&mut a);
    a.li(t0, 0);
    a.store(t0, L_FILL);
    a.jmp("loop");

    a.label("last");
    a.note("-- the text after the last newline is an entry too, even an empty one --");
    send_entry(&mut a);
    let block = a.arg(0);
    a.load(block, L_BUFFER);
    a.e.bl_c("free");
    a.label("done");
    a.li(ret, 1);
    abi::emit_frame_restore(a.e, LOG_FRAME);
    abi::emit_return(a.e);
}

/// Clears the open flag, frees the kept prefix and forgets it. Clobbers the caller-saved
/// registers.
fn forget_prefix(a: &mut Asm<'_>) {
    mark_opened(a, 0);
    let block = a.arg(0);
    let t1 = a.t[1];
    abi::emit_load_symbol_to_reg(a.e, block, DEVICE, 0);
    a.li(t1, 0);
    abi::emit_store_reg_to_symbol(a.e, t1, DEVICE, 0);
    a.e.bl_c("free");
}

/// Emits `__rt_closelog()`, which closes the log as php-src's `closelog()` does and answers 1.
fn emit_closelog(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: closelog ---");
    emitter.label_global("__rt_closelog");
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, "__rt_closelog");
    let ret = a.ret;
    a.e.bl_c("closelog");
    forget_prefix(&mut a);
    a.li(ret, 1);
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Emits `__rt_syslog_release()`, php-src's request shutdown of the logger: it closes the log
/// only when PHP code opened it, then frees the kept prefix.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: syslog_release ---");
    emitter.label_global("__rt_syslog_release");
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, "__rt_syslog_release");
    let t1 = a.t[1];
    abi::emit_load_symbol_to_reg(a.e, t1, OPENED, 0);
    a.bri(Cond::Eq, t1, 0, "closed");
    a.e.bl_c("closelog");
    a.label("closed");
    forget_prefix(&mut a);
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the helpers are emitted on every supported target with the C library calls they
    /// make, and that x86_64 clears `al` before the variadic `syslog()` call.
    #[test]
    fn syslog_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_syslog(&mut emitter);
            let assembly = emitter.output();
            for helper in [
                "__rt_openlog:",
                "__rt_syslog:",
                "__rt_closelog:",
                "__rt_syslog_release:",
                "openlog",
                "syslog",
                "closelog",
                "malloc",
                "memcpy",
                "free",
            ] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
            let x86 = target.arch == Arch::X86_64;
            assert_eq!(assembly.contains("xor eax, eax"), x86, "{name}: variadic vector count");
        }
    }

    /// Verifies `syslog()` without an `openlog()` first opens the log as php-src does since
    /// GH-24308, `openlog("php", 0, LOG_USER)`, before it sends any entry. The expected lines come
    /// from the same ABI helpers, so the check holds on every target's syntax.
    #[test]
    fn implicit_open_uses_php_src_ident_option_and_facility() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_syslog(&mut emitter);
            let assembly = emitter.output();
            let body = &assembly[assembly.find("__rt_syslog:").expect("syslog helper")..];
            let mut call = Emitter::new(target);
            call.bl_c("openlog");
            let open = body.find(call.output().trim()).expect("implicit openlog() call");
            let before_open = &body[..open];
            assert!(!before_open.contains("_rt_syslog_format"), "{name}: an entry is sent before the open");
            let mut expected = Emitter::new(target);
            abi::emit_symbol_address(&mut expected, abi::int_arg_reg_name(target, 0), "_rt_syslog_ident");
            abi::emit_load_int_immediate(&mut expected, abi::int_arg_reg_name(target, 1), 0);
            abi::emit_load_int_immediate(&mut expected, abi::int_arg_reg_name(target, 2), LOG_USER);
            let expected = expected.output();
            assert!(
                before_open.trim_end().ends_with(expected.trim_end()),
                "{name}: the implicit open must load php, 0 and LOG_USER right before openlog():\n{before_open}"
            );
        }
    }

    /// Verifies the facility kept for php 8.1 to 8.3 starts at `LOG_USER`: a `syslog()` that no
    /// `openlog()` precedes passes it on, and no output shows a wrong one.
    #[test]
    fn kept_facility_starts_at_log_user() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut out = String::new();
            emit_syslog_data(&mut out, Target::parse(name).expect("supported target"));
            assert!(out.contains("_rt_syslog_last_facility:\n    .quad 8\n"), "{name}: {out}");
        }
    }

    /// Verifies the frames keep the stack 16-byte aligned, and that the variadic slot of
    /// `__rt_syslog` is the bottom of its frame, `[sp]` at the call.
    #[test]
    fn frames_keep_the_stack_aligned_and_the_variadic_slot_at_sp() {
        for frame in [OPEN_FRAME, LOG_FRAME] {
            assert_eq!(frame % 16, 0);
        }
        assert!(O_OLD + 16 <= OPEN_FRAME);
        // The prologue points x29 at `sp + frame - 16`, so this slot is `[sp]`.
        assert_eq!(L_VARARG, LOG_FRAME - 16);
        assert!(L_FILL < L_VARARG);
    }

    /// Verifies the C texts are NUL-terminated where the C library reads them as strings, and
    /// that the default prefix is php-src's `syslog.ident`.
    #[test]
    fn texts_follow_php_src() {
        let text = |symbol: &str| TEXTS.iter().find(|(name, _)| *name == symbol).expect("text").1;
        assert_eq!(text("_rt_syslog_ident"), "php\0");
        assert_eq!(text("_rt_syslog_format"), "%s\0");
        assert_eq!(text("_rt_syslog_hex").len(), 16);
    }
}
