//! Purpose:
//! Emits the runtime behind `chroot()`, `cli_set_process_title()` and
//! `cli_get_process_title()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The lowerings in `crate::codegen::lower_inst::builtins::process_title`.
//!
//! Key details:
//! - `__rt_chroot` follows php-src's `PHP_FUNCTION(chroot)`: `chroot()`, then `chdir("/")`, each
//!   failure warning `<strerror> (errno <n>)` and answering `false`. elephc keeps no stat cache,
//!   so php-src's `php_clear_stat_cache()` has nothing to clear.
//! - The process title follows php-src's `sapi/cli/ps_title.c` as Linux and Apple targets
//!   build it (`PS_USE_CLOBBER_ARGV`): the title overwrites the contiguous area of the argument
//!   strings and the environment strings that follow them, and NUL bytes pad the rest.
//! - `__rt_ps_title_init` is php-src's `save_ps_args()`, run once at the first title call rather
//!   than at startup. It measures the area, then moves the environment and the arguments to
//!   `malloc` copies: `environ` (Apple's `_NSGetEnviron()`), `_global_argv` and Apple's
//!   `_NSGetArgv()`, so `getenv()`, `$argv` and `getopt()` keep reading the program's values.
//!   Without process arguments (a library build) or with arguments that are not contiguous,
//!   php-src's `clobber_error` path leaves the title "Not initialized correctly".
//! - The title answers "" until one is set, as php-src keeps its length at 0.
//! - php 8.5 refuses a title that does not fit and keeps NUL bytes. Earlier versions copy a C
//!   string: the title ends at its first NUL byte or where the area does, and the call succeeds.

use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::{Platform, Target}};

use super::super::io::include_open::{finish, send, send_strerror, send_symbol};
use super::time_sleep::load_errno;

/// Set once `__rt_ps_title_init` ran.
const READY: &str = "_rt_ps_title_ready";
/// Set when the arguments were saved: php-src's `save_argv` is not NULL.
const SAVED: &str = "_rt_ps_title_saved";
/// The start of the area the title overwrites, php-src's `ps_buffer`.
const BUFFER: &str = "_rt_ps_title_buffer";
/// The bytes of that area before its final NUL, php-src's `ps_buffer_size`.
const SIZE: &str = "_rt_ps_title_size";
/// The length of the title set last, php-src's `ps_buffer_cur_len`.
const LENGTH: &str = "_rt_ps_title_length";

/// The texts the helpers warn with: their symbols and contents.
const TEXTS: [(&str, &str); 6] = [
    ("_rt_chroot_prefix", "chroot(): "),
    ("_rt_chroot_errno", " (errno "),
    ("_rt_chroot_close", ")"),
    ("_rt_chroot_root", "/\0"),
    (
        "_rt_ps_title_set_error",
        "Warning: cli_set_process_title(): cli_set_process_title had an error: ",
    ),
    (
        "_rt_ps_title_get_error",
        "Warning: cli_get_process_title(): cli_get_process_title had an error: ",
    ),
];

/// php-src's `ps_title_errno()` texts the helpers can reach, each closing a warning.
const REASONS: [(&str, &str); 3] = [
    ("_rt_ps_title_not_initialized", "Not initialized correctly\n"),
    ("_rt_ps_title_not_contiguous", "Buffer not contiguous\n"),
    ("_rt_ps_title_too_long", "Too long\n"),
];

/// The runtime tags of a boxed string and of null.
const TAG_STRING: i64 = 1;
const TAG_NULL: i64 = 8;

// `__rt_ps_title_init`: the original arguments, their count, a loop index, the end of the area,
// the environment, its count, the copy being built and where `environ` lives.
const I_ARGV: usize = 8;
const I_ARGC: usize = 16;
const I_INDEX: usize = 24;
const I_END: usize = 32;
const I_ENV: usize = 40;
const I_COUNT: usize = 48;
const I_COPY: usize = 56;
const I_ENVIRON: usize = 64;
const INIT_FRAME: usize = I_ENVIRON + 16;

// `__rt_cli_set_process_title`: the title and its length.
const S_TITLE: usize = 8;
const S_LENGTH: usize = 16;
const SET_FRAME: usize = S_LENGTH + 16;

// `__rt_chroot`: the path and its length, the C string, errno, the strerror text and the
// digits of errno.
const C_PATH: usize = 8;
const C_LENGTH: usize = 16;
const C_STRING: usize = 24;
const C_ERRNO: usize = 32;
const C_TEXT: usize = 40;
const C_DIGITS: usize = 64;
const CHROOT_FRAME: usize = C_DIGITS + 16;

/// Emits the four helpers.
pub fn emit_process_title(emitter: &mut Emitter) {
    emit_ps_title_init(emitter);
    emit_set_process_title(emitter);
    emit_get_process_title(emitter);
    emit_chroot(emitter);
}

/// Emits the title state and the warning texts.
pub(crate) fn emit_process_title_data(out: &mut String, target: Target) {
    for symbol in [READY, SAVED, BUFFER, SIZE, LENGTH] {
        out.push_str(&crate::codegen_support::data_section::comm_directive(symbol, 8, target));
    }
    for (symbol, text) in TEXTS.iter().chain(REASONS.iter()) {
        let escaped = text.replace('\n', "\\n").replace('\0', "\\0");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
}

/// Returns the length of one of the texts.
fn text_len(symbol: &str) -> usize {
    TEXTS
        .iter()
        .chain(REASONS.iter())
        .find(|(name, _)| *name == symbol)
        .map(|(_, text)| text.len())
        .expect("a process title text")
}

/// Leaves the address of the `environ` pointer in the result register: the `environ` symbol on
/// Linux, `_NSGetEnviron()` on Apple targets. Clobbers the caller-saved registers.
fn environ_address(a: &mut Asm<'_>) {
    let ret = a.ret;
    match a.e.target.platform {
        Platform::Linux => abi::emit_extern_symbol_address(a.e, ret, "environ"),
        _ => a.e.bl_c("_NSGetEnviron"),
    }
}

/// Emits `__rt_ps_title_init`, php-src's `save_ps_args()`, which runs once.
fn emit_ps_title_init(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ps_title_init ---");
    emitter.label_global("__rt_ps_title_init");
    abi::emit_frame_prologue(emitter, INIT_FRAME);
    let apple = emitter.target.platform != Platform::Linux;
    let mut a = Asm::new(emitter, "__rt_ps_title_init");
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    a.note("-- php-src saves the arguments once --");
    abi::emit_load_symbol_to_reg(a.e, t1, READY, 0);
    a.bri(Cond::Ne, t1, 0, "done");
    a.li(t1, 1);
    abi::emit_store_reg_to_symbol(a.e, t1, READY, 0);
    abi::emit_load_symbol_to_reg(a.e, t1, "_global_argv", 0);
    a.bri(Cond::Eq, t1, 0, "done");
    a.store(t1, I_ARGV);
    abi::emit_load_symbol_to_reg(a.e, t1, "_global_argc", 0);
    a.store(t1, I_ARGC);
    a.li(t1, 0);
    a.store(t1, I_INDEX);
    a.store(t1, I_END);

    a.note("-- the argument strings must follow each other --");
    a.label("argument");
    a.load(t0, I_INDEX);
    a.load(t1, I_ARGC);
    a.br(Cond::Ge, t0, t1, "environment");
    element(&mut a, t2, I_ARGV, t0, t1);
    a.bri(Cond::Eq, t0, 0, "measure_argument");
    a.load(t3, I_END);
    a.addi(t3, 1);
    a.br(Cond::Ne, t3, t2, "done");
    a.label("measure_argument");
    extend_end(&mut a, t2);
    a.load(t0, I_INDEX);
    a.addi(t0, 1);
    a.store(t0, I_INDEX);
    a.jmp("argument");

    a.note("-- the environment strings that follow them belong to the area too --");
    a.label("environment");
    environ_address(&mut a);
    a.store(ret, I_ENVIRON);
    a.load_word(t1, ret, 0);
    a.store(t1, I_ENV);
    a.li(t0, 0);
    a.store(t0, I_INDEX);
    a.label("variable");
    a.load(t0, I_INDEX);
    element(&mut a, t2, I_ENV, t0, t1);
    a.bri(Cond::Eq, t2, 0, "counted");
    a.load(t3, I_END);
    a.addi(t3, 1);
    a.br(Cond::Ne, t3, t2, "next_variable");
    extend_end(&mut a, t2);
    a.label("next_variable");
    a.load(t0, I_INDEX);
    a.addi(t0, 1);
    a.store(t0, I_INDEX);
    a.jmp("variable");
    a.label("counted");
    a.load(t0, I_INDEX);
    a.store(t0, I_COUNT);

    a.note("-- move the environment to copies, as php-src does --");
    copy_vector(&mut a, I_ENV, I_COUNT);
    a.load(t0, I_ENVIRON);
    a.load(t1, I_COPY);
    a.store_word(t1, t0, 0);

    a.note("-- and the arguments, which $argv and getopt() read from now on --");
    copy_vector(&mut a, I_ARGV, I_ARGC);
    if apple {
        a.e.bl_c("_NSGetArgv");
        a.load(t1, I_COPY);
        a.store_word(t1, ret, 0);
    }
    a.load(t1, I_COPY);
    abi::emit_store_reg_to_symbol(a.e, t1, "_global_argv", 0);

    a.note("-- the original slots past the first point at the area's final NUL --");
    a.li(t0, 1);
    a.store(t0, I_INDEX);
    a.label("park");
    a.load(t0, I_INDEX);
    a.load(t1, I_ARGC);
    a.br(Cond::Ge, t0, t1, "saved");
    a.load(t1, I_ARGV);
    a.shl(t0, 3);
    a.add(t1, t0);
    a.load(t2, I_END);
    a.store_word(t2, t1, 0);
    a.load(t0, I_INDEX);
    a.addi(t0, 1);
    a.store(t0, I_INDEX);
    a.jmp("park");

    a.label("saved");
    // A symbol store borrows a scratch register, so only the stored value is live across one.
    a.load(t1, I_ARGV);
    a.load_word(t1, t1, 0);
    abi::emit_store_reg_to_symbol(a.e, t1, BUFFER, 0);
    a.load(t2, I_ARGV);
    a.load_word(t2, t2, 0);
    a.load(t1, I_END);
    a.sub(t1, t2);
    abi::emit_store_reg_to_symbol(a.e, t1, SIZE, 0);
    a.li(t1, 1);
    abi::emit_store_reg_to_symbol(a.e, t1, SAVED, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, INIT_FRAME);
    abi::emit_return(a.e);
}

/// Loads element `index` of the vector in slot `vector` into `dst`; clobbers `index` and
/// `scratch`.
fn element(a: &mut Asm<'_>, dst: &str, vector: usize, index: &str, scratch: &str) {
    a.load(scratch, vector);
    a.shl(index, 3);
    a.add(scratch, index);
    a.load_word(dst, scratch, 0);
    a.load(index, I_INDEX);
}

/// Moves the end of the area past the C string at `string`, as php-src's `strlen()` does.
fn extend_end(a: &mut Asm<'_>, string: &str) {
    let ret = a.ret;
    let [t0, ..] = a.t;
    a.store(string, I_COPY);
    let argument = a.arg(0);
    a.mov(argument, string);
    a.e.bl_c("strlen");
    a.load(t0, I_COPY);
    a.add(t0, ret);
    a.store(t0, I_END);
}

/// Builds in slot `I_COPY` a NULL-terminated vector of `strdup()` copies of the `count` strings
/// of the vector in slot `vector`; a failed allocation leaves the title uninitialized.
fn copy_vector(a: &mut Asm<'_>, vector: usize, count: usize) {
    let ret = a.ret;
    let [t0, t1, t2, ..] = a.t;
    let (copy, done) = (a.fresh("copy"), a.fresh("copied"));
    let size = a.arg(0);
    a.load(size, count);
    a.addi(size, 1);
    a.shl(size, 3);
    a.e.bl_c("malloc");
    let failed = a.local("done");
    a.branch_const(Cond::Eq, ret, 0, &failed);
    a.store(ret, I_COPY);
    a.li(t0, 0);
    a.store(t0, I_INDEX);
    a.bind(&copy);
    a.load(t0, I_INDEX);
    a.load(t1, count);
    a.branch(Cond::Ge, t0, t1, &done);
    element(a, t2, vector, t0, t1);
    let string = a.arg(0);
    a.mov(string, t2);
    a.e.bl_c("strdup");
    a.branch_const(Cond::Eq, ret, 0, &failed);
    a.load(t0, I_INDEX);
    a.load(t1, I_COPY);
    a.shl(t0, 3);
    a.add(t1, t0);
    a.store_word(ret, t1, 0);
    a.load(t0, I_INDEX);
    a.addi(t0, 1);
    a.store(t0, I_INDEX);
    abi::emit_jump(a.e, &copy);
    a.bind(&done);
    a.load(t0, count);
    a.load(t1, I_COPY);
    a.shl(t0, 3);
    a.add(t1, t0);
    a.li(t2, 0);
    a.store_word(t2, t1, 0);
}

/// Returns whether the compiled php version copies the title as a C string instead of refusing
/// one that does not fit. The runtime cache keys its objects by version, so each has its own.
fn copies_c_string() -> bool {
    crate::codegen_support::compile_php_version() < crate::php_version::PhpVersion::Php85
}

/// Emits `__rt_cli_set_process_title(title, length)`, which answers 1, or warns and answers 0.
fn emit_set_process_title(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: cli_set_process_title ---");
    emitter.label_global("__rt_cli_set_process_title");
    abi::emit_frame_prologue(emitter, SET_FRAME);
    let mut a = Asm::new(emitter, "__rt_cli_set_process_title");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let (title, length) = (a.arg(0), a.arg(1));
    a.store(title, S_TITLE);
    a.store(length, S_LENGTH);
    a.call("__rt_ps_title_init");
    let c_string = copies_c_string();
    // AArch64 symbol loads borrow x9 (`t0`) for the address, so each value is read after them.
    if !c_string {
        a.note("-- php-src checks the length first, then whether the area is there --");
        abi::emit_load_symbol_to_reg(a.e, t1, SIZE, 0);
        a.load(t0, S_LENGTH);
        a.br(Cond::Hs, t0, t1, "too_long");
    }
    abi::emit_load_symbol_to_reg(a.e, t1, SAVED, 0);
    a.bri(Cond::Eq, t1, 0, "not_initialized");
    abi::emit_load_symbol_to_reg(a.e, t1, BUFFER, 0);
    a.bri(Cond::Eq, t1, 0, "not_contiguous");

    if c_string {
        emit_c_string_length(&mut a);
    }
    a.note("-- copy the title, then pad the rest of the area with NUL bytes --");
    let (destination, source, count) = (a.arg(0), a.arg(1), a.arg(2));
    abi::emit_load_symbol_to_reg(a.e, destination, BUFFER, 0);
    a.load(source, S_TITLE);
    a.load(count, S_LENGTH);
    a.e.bl_c("memcpy");
    let (destination, fill, count) = (a.arg(0), a.arg(1), a.arg(2));
    abi::emit_load_symbol_to_reg(a.e, destination, BUFFER, 0);
    abi::emit_load_symbol_to_reg(a.e, count, SIZE, 0);
    a.load(t0, S_LENGTH);
    a.add(destination, t0);
    a.sub(count, t0);
    a.li(fill, 0);
    a.e.bl_c("memset");
    a.load(t1, S_LENGTH);
    abi::emit_store_reg_to_symbol(a.e, t1, LENGTH, 0);
    a.li(ret, 1);
    a.jmp("done");

    for (label, reason) in [
        ("too_long", "_rt_ps_title_too_long"),
        ("not_initialized", "_rt_ps_title_not_initialized"),
        ("not_contiguous", "_rt_ps_title_not_contiguous"),
    ] {
        if c_string && label == "too_long" {
            continue;
        }
        a.label(label);
        warn(&mut a, "_rt_ps_title_set_error", reason);
        a.li(ret, 0);
        a.jmp("done");
    }
    a.label("done");
    abi::emit_frame_restore(a.e, SET_FRAME);
    abi::emit_return(a.e);
}

/// Shortens the title's length to what `strlcpy()` copies: up to the first NUL byte, and one byte
/// less than the area.
fn emit_c_string_length(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    a.note("-- before php 8.5 the title ends at a NUL byte or where the area does --");
    abi::emit_load_symbol_to_reg(a.e, t1, SIZE, 0);
    a.li(t2, 0);
    a.bri(Cond::Eq, t1, 0, "measured");
    a.subi(t1, 1);
    a.load(t0, S_LENGTH);
    a.br(Cond::Ls, t1, t0, "limited");
    a.mov(t1, t0);
    a.label("limited");
    a.load(t0, S_TITLE);
    a.label("title_byte");
    a.br(Cond::Hs, t2, t1, "measured");
    a.ldrb(t3, t0, t2);
    a.bri(Cond::Eq, t3, 0, "measured");
    a.addi(t2, 1);
    a.jmp("title_byte");
    a.label("measured");
    a.store(t2, S_LENGTH);
}

/// Emits `__rt_cli_get_process_title()`, which answers a fresh `Mixed` cell: the title, or null
/// after a warning.
fn emit_get_process_title(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: cli_get_process_title ---");
    emitter.label_global("__rt_cli_get_process_title");
    abi::emit_frame_prologue(emitter, 16);
    let mut a = Asm::new(emitter, "__rt_cli_get_process_title");
    let [t0, ..] = a.t;
    a.call("__rt_ps_title_init");
    abi::emit_load_symbol_to_reg(a.e, t0, SAVED, 0);
    a.bri(Cond::Eq, t0, 0, "not_initialized");
    abi::emit_load_symbol_to_reg(a.e, t0, BUFFER, 0);
    a.bri(Cond::Eq, t0, 0, "not_contiguous");
    a.note("-- box a copy of the title's bytes --");
    let [tag, low, high] = a.boxed;
    abi::emit_load_symbol_to_reg(a.e, low, BUFFER, 0);
    abi::emit_load_symbol_to_reg(a.e, high, LENGTH, 0);
    a.li(tag, TAG_STRING);
    a.call("__rt_mixed_from_value");
    a.jmp("done");

    for (label, reason) in [
        ("not_initialized", "_rt_ps_title_not_initialized"),
        ("not_contiguous", "_rt_ps_title_not_contiguous"),
    ] {
        a.label(label);
        warn(&mut a, "_rt_ps_title_get_error", reason);
        a.jmp("null");
    }
    a.label("null");
    let [tag, low, high] = a.boxed;
    a.li(low, 0);
    a.li(high, 0);
    a.li(tag, TAG_NULL);
    a.call("__rt_mixed_from_value");
    a.label("done");
    abi::emit_frame_restore(a.e, 16);
    abi::emit_return(a.e);
}

/// Raises the warning made of the texts `head` and `reason`, which ends with its newline.
fn warn(a: &mut Asm<'_>, head: &str, reason: &str) {
    send_symbol(a, head, text_len(head));
    let [pointer, length] = a.message;
    a.symbol(pointer, reason);
    a.li(length, text_len(reason) as i64);
    a.call("__rt_diag_warning");
}

/// Emits `__rt_chroot(path, length)`, which answers 1, or warns and answers 0.
fn emit_chroot(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: chroot ---");
    emitter.label_global("__rt_chroot");
    abi::emit_frame_prologue(emitter, CHROOT_FRAME);
    let mut a = Asm::new(emitter, "__rt_chroot");
    let [t0, t1, t2, ..] = a.t;
    let ret = a.ret;
    let (path, length) = (a.arg(0), a.arg(1));
    a.store(path, C_PATH);
    a.store(length, C_LENGTH);
    a.note("-- the path as a C string --");
    let size = a.arg(0);
    a.load(size, C_LENGTH);
    a.addi(size, 1);
    a.e.bl_c("malloc");
    a.bri(Cond::Eq, ret, 0, "failed");
    a.store(ret, C_STRING);
    let (destination, source, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(destination, ret);
    a.load(source, C_PATH);
    a.load(count, C_LENGTH);
    a.e.bl_c("memcpy");
    a.load(t0, C_STRING);
    a.load(t1, C_LENGTH);
    a.li(t2, 0);
    a.strb(t2, t0, t1);

    a.note("-- chroot(), as php-src calls it --");
    let directory = a.arg(0);
    a.load(directory, C_STRING);
    a.e.bl_c("chroot");
    a.sign_extend(ret, 4);
    a.store(ret, C_ERRNO);
    a.bri(Cond::Eq, ret, 0, "release");
    load_errno(&mut a, t0);
    a.store(ret, C_ERRNO);
    a.label("release");
    let block = a.arg(0);
    a.load(block, C_STRING);
    a.e.bl_c("free");
    a.load(t0, C_ERRNO);
    a.bri(Cond::Ne, t0, 0, "warn");

    a.note("-- then chdir(\"/\") --");
    let directory = a.arg(0);
    a.symbol(directory, "_rt_chroot_root");
    a.e.bl_c("chdir");
    a.sign_extend(ret, 4);
    a.bri(Cond::Eq, ret, 0, "rooted");
    a.label("failed");
    load_errno(&mut a, t0);
    a.store(ret, C_ERRNO);
    a.label("warn");
    send_symbol(&mut a, "_rt_warning_prefix", "Warning: ".len());
    send_symbol(&mut a, "_rt_chroot_prefix", text_len("_rt_chroot_prefix"));
    send_strerror(&mut a, C_ERRNO, C_TEXT);
    send_symbol(&mut a, "_rt_chroot_errno", text_len("_rt_chroot_errno"));
    a.area(t0, C_DIGITS);
    a.li(t1, 0);
    a.load(t2, C_ERRNO);
    let [_, _, _, t3, t4, t5] = a.t;
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    a.area(t0, C_DIGITS);
    send(&mut a, t0, t1);
    send_symbol(&mut a, "_rt_chroot_close", text_len("_rt_chroot_close"));
    finish(&mut a);
    a.li(ret, 0);
    a.jmp("done");
    a.label("rooted");
    a.li(ret, 1);
    a.label("done");
    abi::emit_frame_restore(a.e, CHROOT_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the helpers are emitted on every supported target with the libc calls they need,
    /// and that Apple targets reach the environment and the arguments through their accessors.
    #[test]
    fn process_title_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_process_title(&mut emitter);
            let assembly = emitter.output();
            for helper in [
                "__rt_ps_title_init:",
                "__rt_cli_set_process_title:",
                "__rt_cli_get_process_title:",
                "__rt_chroot:",
                "strdup",
                "memset",
                "chroot",
                "chdir",
                "strerror",
            ] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
            let apple = target.platform != Platform::Linux;
            assert_eq!(assembly.contains("_NSGetEnviron"), apple, "{name}: environ accessor");
            assert_eq!(assembly.contains("_NSGetArgv"), apple, "{name}: argv accessor");
            if !apple {
                assert!(assembly.contains("environ"), "{name}: environ symbol");
            }
        }
    }

    /// Verifies every frame keeps the stack 16-byte aligned and its slots inside the frame.
    #[test]
    fn frames_keep_the_stack_aligned() {
        for frame in [INIT_FRAME, SET_FRAME, CHROOT_FRAME] {
            assert_eq!(frame % 16, 0);
        }
        assert!(I_ENVIRON + 16 <= INIT_FRAME && S_LENGTH + 16 <= SET_FRAME);
        assert!(C_TEXT < C_DIGITS - 16 && C_DIGITS + 16 <= CHROOT_FRAME);
    }

    /// Verifies the warning texts are php-src's `ps_title_errno()` texts, each ending its line.
    #[test]
    fn reasons_follow_php_src() {
        let reasons: Vec<&str> = REASONS.iter().map(|(_, text)| *text).collect();
        assert_eq!(reasons, ["Not initialized correctly\n", "Buffer not contiguous\n", "Too long\n"]);
    }
}
