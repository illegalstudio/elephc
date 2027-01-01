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
//!   library keeps the pointer; `syslog()` opens the log with `syslog.ident` and
//!   `syslog.facility` (`php` and `LOG_USER` by default) when nothing opened it; `closelog()` and the
//!   release clear the open flag (php's `PG(have_called_openlog)`) and free the copy.
//! - php 8.1 to 8.3 leave that opening to the C library, which names the entries after the
//!   program and, after a `closelog()`, goes on with the last options and facility.
//! - php 8.0 reads the message as a C string, up to its first NUL byte, and has no request
//!   shutdown for the log: a `--web` worker keeps the log one request opened for the next.
//! - A message goes through `syslog.filter`: printable ASCII passes, each `\n` ends an entry,
//!   and another byte is written as `\xNN` unless the filter lets it pass (`no-ctrl`, the
//!   default, and `all`: bytes from 0x80; `all`: control bytes). `raw` sends the whole message
//!   as one entry. The entries are sent as `syslog(priority, "%s", entry)`, so `%` stays
//!   literal and an entry ends at its first NUL byte.
//! - The directives' startup values are words of the program's data, because `--ini` sets them;
//!   `ini_set('syslog.filter')` moves the live word, which `__rt_mbstring_request_reset` puts
//!   back at the start of each request, together with the string `ini_get()` reads.
//! - `syslog()` is variadic: Apple's AArch64 ABI reads the entry from the stack, at `[sp]`, the
//!   other targets from the third argument register; the call passes it in both places, and
//!   x86_64 clears `al`, the count of vector registers a variadic call uses.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::syslog_config::SyslogConfig;
use crate::codegen_support::{abi, compile_php_version, emit::Emitter, platform::{Arch, Target}};
use crate::php_version::PhpVersion;

/// Set while the C library's log is open, php-src's `PG(have_called_openlog)`.
const OPENED: &str = "_rt_syslog_opened";
/// The C copy of the prefix `openlog()` passed, php-src's `BG(syslog_device)`, or 0.
const DEVICE: &str = "_rt_syslog_device";

/// The live `syslog.filter`, a `PHP_SYSLOG_FILTER_*` number.
pub(crate) const FILTER: &str = "_rt_syslog_filter";
/// The startup values of `syslog.filter`, `syslog.ident` (a C string) and `syslog.facility`.
const STARTUP_FILTER: &str = "_syslog_startup_filter";
const STARTUP_IDENT: &str = "_syslog_startup_ident";
const STARTUP_FACILITY: &str = "_syslog_startup_facility";

// php-src's `PHP_SYSLOG_FILTER_ALL`, `_ASCII` and `_RAW`; `_NO_CTRL` is 1.
const FILTER_ALL: i64 = 0;
const FILTER_ASCII: i64 = 2;
const FILTER_RAW: i64 = 3;

/// The texts the helpers pass to the C library: their symbols and contents.
const TEXTS: [(&str, &str); 2] = [
    ("_rt_syslog_format", "%s\0"),
    ("_rt_syslog_hex", "0123456789abcdef"),
];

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
// of the message, the length of the entry and the filter. The last slot is `[sp]`, where Apple's AArch64
// ABI reads the first variadic argument.
const L_PRIORITY: usize = 8;
const L_MESSAGE: usize = 16;
const L_LENGTH: usize = 24;
const L_BUFFER: usize = 32;
const L_INDEX: usize = 40;
const L_FILL: usize = 48;
const L_FILTER: usize = 56;
const L_VARARG: usize = 64;
const LOG_FRAME: usize = L_VARARG + 16;

/// Returns whether `syslog()` leaves a closed log for the C library to open.
fn library_opens_log() -> bool {
    (PhpVersion::Php81..PhpVersion::Php84).contains(&compile_php_version())
}

/// Emits the helpers.
pub fn emit_syslog(emitter: &mut Emitter) {
    emit_ensure_open(emitter);
    emit_openlog(emitter);
    emit_syslog_entry(emitter);
    emit_closelog(emitter);
    emit_release(emitter);
}

/// Emits the logger state and the texts.
pub(crate) fn emit_syslog_data(out: &mut String, target: Target) {
    for symbol in [OPENED, DEVICE] {
        out.push_str(&crate::codegen_support::data_section::comm_directive(symbol, 8, target));
    }
    for (symbol, text) in TEXTS {
        let escaped = text.replace('\0', "\\0");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
}

/// Emits the program's syslog settings: the live filter and the startup values, the ident
/// NUL-terminated for the C library.
pub(crate) fn emit_syslog_config_data(out: &mut String, config: &SyslogConfig) {
    out.push_str(".p2align 3\n");
    for (symbol, value) in [
        (FILTER, config.filter as u64),
        (STARTUP_FILTER, config.filter as u64),
        (STARTUP_FACILITY, u64::from(config.facility)),
    ] {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .quad {value}\n"));
    }
    let ident = crate::codegen_support::runtime::data::instanceof::escaped_bytes(config.ident.as_bytes());
    out.push_str(&format!(".globl {STARTUP_IDENT}\n{STARTUP_IDENT}:\n    .ascii \"{ident}\\000\"\n"));
    // The words that follow in the program's data need their alignment back.
    out.push_str(".p2align 3\n");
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

/// Opens the log as php-src's `php_syslog()` does when nothing opened it. Clobbers the
/// caller-saved registers.
fn open_closed_log(a: &mut Asm<'_>) {
    let t1 = a.t[1];
    a.note("-- php-src opens the log with syslog.ident and syslog.facility when nothing did --");
    abi::emit_load_symbol_to_reg(a.e, t1, OPENED, 0);
    a.bri(Cond::Ne, t1, 0, "opened");
    let (ident, option, facility) = (a.arg(0), a.arg(1), a.arg(2));
    a.symbol(ident, STARTUP_IDENT);
    a.li(option, 0);
    abi::emit_load_symbol_to_reg(a.e, facility, STARTUP_FACILITY, 0);
    a.e.bl_c("openlog");
    mark_opened(a, 1);
    a.label("opened");
}

/// Emits `__rt_syslog_ensure_open()`. The entries php-src itself logs go through its
/// `php_syslog()`, which opens a closed log in every version, unlike the `syslog()` function of
/// php 8.1 to 8.3: their callers run this helper before `__rt_syslog`.
fn emit_ensure_open(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: syslog_ensure_open ---");
    emitter.label_global("__rt_syslog_ensure_open");
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, "__rt_syslog_ensure_open");
    open_closed_log(&mut a);
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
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

    if !library_opens_log() {
        open_closed_log(&mut a);
    }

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
    abi::emit_load_symbol_to_reg(a.e, t1, FILTER, 0);
    a.store(t1, L_FILTER);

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
    a.load(t1, L_FILTER);
    a.bri(Cond::Eq, t1, FILTER_RAW, "pass");
    a.bri(Cond::Lo, t3, 0x20, "control");
    a.bri(Cond::Eq, t3, 0x7f, "escape");
    a.bri(Cond::Lo, t3, 0x80, "pass");
    a.bri(Cond::Eq, t1, FILTER_ASCII, "escape");
    a.label("pass");
    a.note("-- raw passes every byte; the others printable ASCII, and all but ascii bytes from 0x80 --");
    a.strb(t3, t4, t5);
    a.addi(t5, 1);
    a.store(t5, L_FILL);
    a.jmp("loop");

    a.label("control");
    a.bri(Cond::Eq, t3, 0x0a, "line");
    a.bri(Cond::Eq, t1, FILTER_ALL, "pass");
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
/// only when PHP code opened it, then frees the kept prefix. php 8.1 to 8.3 close it in any
/// case, and php 8.0 leaves both alone, so the C library's log and prefix outlive the request.
/// `syslog.filter` stays as the request left it: see [`emit_filter_reset`].
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: syslog_release ---");
    emitter.label_global("__rt_syslog_release");
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, "__rt_syslog_release");
    let t1 = a.t[1];
    if compile_php_version() < PhpVersion::Php81 {
        abi::emit_frame_restore(a.e, 16);
        abi::emit_return(a.e);
        return;
    }
    if !library_opens_log() {
        abi::emit_load_symbol_to_reg(a.e, t1, OPENED, 0);
        a.bri(Cond::Eq, t1, 0, "closed");
    }
    a.e.bl_c("closelog");
    a.label("closed");
    forget_prefix(&mut a);
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Puts the live `syslog.filter` back to its startup value, as `zend_ini_deactivate()` does.
/// Emitted right after the reset of the store `ini_get()` reads, so the two always agree, also in
/// the destructors and the worker `shutdown()` that run after a request closed its log.
/// Clobbers the integer result register.
pub(crate) fn emit_filter_reset(emitter: &mut Emitter) {
    let value = abi::int_result_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, value, STARTUP_FILTER, 0);
    abi::emit_store_reg_to_symbol(emitter, value, FILTER, 0);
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
                "__rt_syslog_ensure_open:",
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
    /// GH-24308, `openlog(syslog.ident, 0, syslog.facility)`, before it sends any entry. The
    /// expected lines come from the same ABI helpers, so the check holds on every target's syntax.
    #[test]
    fn implicit_open_uses_the_ident_and_facility_directives() {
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
            abi::emit_symbol_address(&mut expected, abi::int_arg_reg_name(target, 0), STARTUP_IDENT);
            abi::emit_load_int_immediate(&mut expected, abi::int_arg_reg_name(target, 1), 0);
            abi::emit_load_symbol_to_reg(&mut expected, abi::int_arg_reg_name(target, 2), STARTUP_FACILITY, 0);
            let expected = expected.output();
            assert!(
                before_open.trim_end().ends_with(expected.trim_end()),
                "{name}: the implicit open must load the ident, 0 and the facility right before openlog():\n{before_open}"
            );
        }
    }

    /// Verifies the live filter goes back to its startup value with the store `ini_get()` reads,
    /// after the destructors the same helper runs, and not when the log is released.
    #[test]
    fn filter_reset_follows_the_ini_store_reset() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_syslog(&mut emitter);
            assert!(!emitter.output().contains(STARTUP_FILTER), "{name}: the logger itself restores the filter");
            let mut emitter = Emitter::new(target);
            crate::codegen_support::runtime::strings::emit_mbstring(&mut emitter, false, false);
            let assembly = emitter.output();
            let reset = &assembly[assembly.find("__rt_mbstring_request_reset:").expect("request reset")..];
            let drain = reset.find("__rt_mbstring_release_catalog").expect("deferred destructors");
            let store = reset.find("elephc_mbstring_reset_v1").expect("store reset");
            let filter = reset.find(STARTUP_FILTER).expect("filter reset");
            assert!(drain < store && store < filter, "{name}: {reset}");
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
        assert!(L_FILTER < L_VARARG);
    }

    /// Verifies the C texts are NUL-terminated where the C library reads them as strings,
    /// the configured prefix included, and that the live filter starts at its startup value.
    #[test]
    fn texts_follow_php_src() {
        let text = |symbol: &str| TEXTS.iter().find(|(name, _)| *name == symbol).expect("text").1;
        assert_eq!(text("_rt_syslog_format"), "%s\0");
        assert_eq!(text("_rt_syslog_hex").len(), 16);
        let mut data = String::new();
        emit_syslog_config_data(&mut data, &SyslogConfig { ident: "a\"b".into(), facility: 16, filter: 3 });
        for line in [
            "_rt_syslog_filter:\n    .quad 3\n",
            "_syslog_startup_filter:\n    .quad 3\n",
            "_syslog_startup_facility:\n    .quad 16\n",
            "_syslog_startup_ident:\n    .ascii \"a\\\"b\\000\"\n",
        ] {
            assert!(data.contains(line), "{line:?} in {data}");
        }
    }
}
