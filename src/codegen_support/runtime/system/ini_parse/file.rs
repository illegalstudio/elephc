//! Purpose:
//! Emits `__rt_parse_ini_file`, the reader behind `parse_ini_file()`: php-src's include-style
//! open of the named file and `zend_stream_fixup()`'s read of it, ending in
//! `__rt_parse_ini_core`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::ini_parse::emit_parse_ini()`.
//! - The lowering of `parse_ini_file()` (`crate::codegen::lower_inst::builtins::parse_ini`).
//!
//! Key details:
//! - Arguments: the name record (a pointer to the caller's `[pointer, length]` of the name as
//!   passed, which holds no NUL byte and is not empty), the scanner mode, the sections flag,
//!   the program's lookup tables and the startup `include_path`. The answer is the core's
//!   boxed `Mixed`, or `false`.
//! - php opens the file with `php_stream_open_wrapper(USE_PATH | REPORT_ERRORS |
//!   STREAM_OPEN_FOR_INCLUDE)`. `php_resolve_path()` runs first: a `scheme://` name resolves
//!   only through the plain-files wrapper; `./`, `../` and absolute names, or an empty
//!   `include_path`, resolve by `realpath()` alone; any other name is tried under each
//!   `include_path` entry, then beside the executing file. A resolved name opens as is and the
//!   warnings name it; otherwise the wrapper the name selects opens it, and the plain-files
//!   opener first folds it onto the working directory with `expand_filepath()`'s lexical
//!   `.`/`..` rules.
//! - The wrapper lookup warns about an unknown `scheme://` on every lookup, so twice for one
//!   name that falls back to a plain path; refuses a remote `file://` host and, for an include,
//!   every URL wrapper (`allow_url_include=0`); and the `glob://` wrapper cannot open streams.
//! - The plain-files opener refuses anything but a regular file after `fstat()`, with whatever
//!   `errno` holds then, as php does. The read takes `st_size` bytes, or 4096-byte chunks that
//!   double when the size is zero; a failed read warns with php's `E_NOTICE` and answers
//!   false.
//! - Every heap block and the descriptor sit in frame slots that a cleanup record in the
//!   exception activation chain points `__rt_parse_ini_file_unwind` at, so an error handler that
//!   throws from one of the warnings leaks nothing. The `include_path` is copied first, as a
//!   handler can change it.

use super::layout::TAG_BOOL;
use super::ops;
use crate::codegen_support::platform::{Arch, Platform};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// The entry point's symbol.
pub(crate) const FILE: &str = "__rt_parse_ini_file";
/// The cleanup callback's symbol.
const UNWIND: &str = "__rt_parse_ini_file_unwind";

// Frame slots.
/// The name as passed: pointer and length.
const NAME: usize = 8;
const NAME_LEN: usize = 16;
const MODE: usize = 24;
const SECTIONS: usize = 32;
const ENV: usize = 40;
/// The `include_path` in force, then its copy in the work buffer.
const INC: usize = 48;
const INC_LEN: usize = 56;
/// The heap work buffer: the name as a C string, the `include_path` copy, then the area
/// every candidate path is built in (`TRY`).
const WORK: usize = 64;
const TRY: usize = 72;
/// The heap buffer `realpath()` writes into.
const REAL: usize = 80;
/// The C path the plain-files opener opens.
const OPEN: usize = 88;
/// The path the warnings name.
const SHOWN: usize = 96;
const SHOWN_LEN: usize = 104;
/// The open descriptor, or -1.
const FD: usize = 112;
/// The read buffer, the bytes read and the room left in it.
const BUF: usize = 120;
const SIZE: usize = 128;
const REMAIN: usize = 136;
/// The offset of the next `include_path` entry, or -1 after the last one.
const CURSOR: usize = 144;
/// The scheme length of the path the lookup looks at, and that path.
const SCHEME: usize = 152;
const URL: usize = 160;
/// The byte count of the read that failed.
const REQUEST: usize = 168;
/// The name record, handed to the core.
const RECORD: usize = 176;
/// The `errno` a warning reports.
const ERRNO: usize = 184;
/// The `errno` from before a `realpath()` that succeeded.
const KEPT_ERRNO: usize = 192;
/// The cleanup record: the previous activation, the callback, its data (this frame's
/// pointer), two unused words and the GC owner visitor.
const GUARD: usize = 240;
const GUARD_BYTES: usize = 48;
/// The `struct stat` of the open file (macOS's 144 bytes is the largest layout).
const STAT: usize = 400;
const STAT_BYTES: usize = 160;
const FRAME: usize = 416;

/// The cleanup callback's frame.
const UNWIND_FRAME: usize = 32;

/// The read chunk php's `zend_stream_fixup()` starts with when the size is unknown.
const CHUNK: i64 = 4096;

/// The wrappers php registers, as the lookup tells them apart: every name is lowercase, so a
/// folded comparison is php's exact lookup and its lowercase retry at once.
const W_UNKNOWN: i64 = 0;
const W_FILE: i64 = 1;
const W_GLOB: i64 = 2;
/// The URL wrappers, which an include refuses (`allow_url_include=0`).
const W_URL_FIRST: i64 = 3;
const W_URL_LAST: i64 = 7;
/// The wrappers with an opener of their own.
const W_PHP: i64 = 8;
const W_ZLIB: i64 = 9;
const W_BZIP2: i64 = 10;
const W_PHAR: i64 = 11;
const WRAPPERS: [(i64, &str); 11] = [
    (W_FILE, "file"),
    (W_GLOB, "glob"),
    (3, "data"),
    (4, "http"),
    (5, "https"),
    (6, "ftp"),
    (7, "ftps"),
    (W_PHP, "php"),
    (W_ZLIB, "compress.zlib"),
    (W_BZIP2, "compress.bzip2"),
    (W_PHAR, "phar"),
];

/// The fixed texts of the diagnostics.
const TEXTS: [(&str, &str); 13] = [
    ("_ini_file_open_prefix", "parse_ini_file("),
    ("_ini_file_call_prefix", "parse_ini_file(): "),
    ("_ini_file_failed", "): Failed to open stream: "),
    ("_ini_file_no_wrapper", "no suitable wrapper could be found"),
    ("_ini_file_no_open", "wrapper does not support stream open"),
    ("_ini_file_operation_failed", "operation failed"),
    ("_ini_file_unknown", "Unable to find the wrapper \""),
    ("_ini_file_unknown_end", "\" - did you forget to enable it when you configured PHP?"),
    ("_ini_file_remote", "Remote host file access not supported, "),
    ("_ini_file_url_disabled", ":// wrapper is disabled in the server configuration by allow_url_include=0"),
    ("_ini_file_read", "Read of "),
    ("_ini_file_read_errno", " bytes failed with errno="),
    ("_ini_file_space", " "),
];

/// The symbol of the one-byte newline that completes a diagnostic.
const NEWLINE: &str = "_ini_file_newline";

/// Returns the length of one of the fixed texts.
fn text_len(symbol: &str) -> usize {
    TEXTS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, text)| text.len())
        .unwrap_or_else(|| panic!("unknown parse_ini_file text {symbol}"))
}

/// Returns the assembly of the fixed texts.
pub(super) fn emit_file_data() -> String {
    let mut out = String::new();
    for (symbol, text) in TEXTS {
        let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
    out.push_str(&format!(".globl {NEWLINE}\n{NEWLINE}:\n    .byte 10\n"));
    out
}

/// Returns php's `MAXPATHLEN` on the target: Linux's `PATH_MAX`, or Darwin's.
fn max_path(a: &Asm<'_>) -> i64 {
    if a.e.platform == Platform::MacOS { 1024 } else { 4096 }
}

/// Emits `__rt_parse_ini_file` and its cleanup callback.
pub(super) fn emit_parse_ini_file(emitter: &mut Emitter) {
    emit_reader(emitter);
    emit_unwind(emitter);
}

/// Emits `__rt_parse_ini_file(record, mode, sections, env, include_path, include_path_len)`.
fn emit_reader(emitter: &mut Emitter) {
    assert!(GUARD - GUARD_BYTES >= KEPT_ERRNO && STAT - STAT_BYTES >= GUARD);
    assert!(FRAME - 16 >= STAT && FRAME % 16 == 0);
    emitter.blank();
    emitter.comment("--- runtime: parse_ini_file ---");
    emitter.label_global(FILE);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, FILE);
    setup(&mut a);
    resolve(&mut a);
    locate_for_open(&mut a);
    plain_open(&mut a);
    read(&mut a);
    parse(&mut a);
    fail(&mut a);
}

/// Stores the arguments, copies the name and the `include_path` into the work buffer, and
/// links the cleanup record.
fn setup(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    for (index, slot) in [RECORD, MODE, SECTIONS, ENV, INC, INC_LEN].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.load(t0, RECORD);
    a.load_word(t1, t0, 0);
    a.load_word(t2, t0, 8);
    a.store(t1, NAME);
    a.store(t2, NAME_LEN);
    a.li(t0, 0);
    for slot in [WORK, REAL, BUF, SIZE] {
        a.store(t0, slot);
    }
    a.li(t0, -1);
    a.store(t0, FD);

    a.note("-- the directive a program changed wins over the startup value --");
    abi::emit_load_symbol_to_reg(a.e, t1, "_include_path_ptr", 0);
    a.bri(Cond::Eq, t1, 0, "startup_path");
    a.store(t1, INC);
    abi::emit_load_symbol_to_reg(a.e, t1, "_include_path_len", 0);
    a.store(t1, INC_LEN);
    a.label("startup_path");

    a.note("-- the work buffer: the name, the include_path, then room for every candidate --");
    a.load(ret, NAME_LEN);
    a.load(t0, INC_LEN);
    a.add(ret, t0);
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_diagnostic_file_len", 0);
    a.add(ret, t0);
    a.add(ret, ret);
    a.li(t0, max_path(a) + 64);
    a.add(ret, t0);
    a.call("__rt_heap_alloc");
    a.store(ret, WORK);
    a.li(t1, 0);
    a.load(t3, NAME);
    a.load(t2, NAME_LEN);
    a.append_bytes(ret, t1, t3, t2, [t4, t5]);
    a.li(t2, 0);
    a.strb(t2, ret, t1);
    a.addi(t1, 1);
    a.mov(t0, ret);
    a.add(t0, t1);
    a.li(t1, 0);
    a.load(t3, INC);
    a.load(t2, INC_LEN);
    a.append_bytes(t0, t1, t3, t2, [t4, t5]);
    a.li(t2, 0);
    a.strb(t2, t0, t1);
    a.store(t0, INC);
    a.addi(t1, 1);
    a.add(t0, t1);
    a.store(t0, TRY);
    a.li(ret, max_path(a));
    a.call("__rt_heap_alloc");
    a.store(ret, REAL);

    a.note("-- a warning's error handler can throw: the record releases the buffers then --");
    let frame = if a.e.target.arch == Arch::X86_64 { "rbp" } else { "x29" };
    a.area(t0, GUARD);
    a.symbol(t2, "_exc_call_frame_top");
    a.load_word(t1, t2, 0);
    a.store_word(t1, t0, 0);
    a.symbol(t1, UNWIND);
    a.store_word(t1, t0, 8);
    a.store_word(frame, t0, 16);
    a.li(t1, 0);
    for offset in [24, 32, 40] {
        a.store_word(t1, t0, offset);
    }
    a.store_word(t0, t2, 0);
}

/// Calls the C library function `name`.
fn libc(a: &mut Asm<'_>, name: &str) {
    a.e.bl_c(name);
}

/// Loads the address of `slot`'s buffer plus `offset` bytes: the start of the name copy.
fn load_name_c(a: &mut Asm<'_>, dst: &str) {
    a.load(dst, WORK);
}

/// Counts the scheme characters (`[A-Za-z0-9+.-]`) at the start of the C string in `base`
/// into `count`, as php's wrapper lookup scans them. Clobbers `byte` and `folded`.
fn scan_scheme(a: &mut Asm<'_>, base: &str, count: &str, [byte, folded]: [&str; 2]) {
    let scan = a.fresh("scheme_scan");
    let next = a.fresh("scheme_next");
    let done = a.fresh("scheme_done");
    a.li(count, 0);
    a.bind(&scan);
    a.ldrb(byte, base, count);
    a.li(folded, 0x20);
    ops::or(a, folded, byte);
    a.subi(folded, b'a' as u32);
    a.branch_const(Cond::Ls, folded, 25, &next);
    a.mov(folded, byte);
    a.subi(folded, b'0' as u32);
    a.branch_const(Cond::Ls, folded, 9, &next);
    for symbol in [b'+', b'-', b'.'] {
        a.branch_const(Cond::Eq, byte, symbol as i64, &next);
    }
    abi::emit_jump(a.e, &done);
    a.bind(&next);
    a.addi(count, 1);
    abi::emit_jump(a.e, &scan);
    a.bind(&done);
}

/// Branches to `not_url` unless the C string in `base` with `count` scheme characters reads
/// `scheme://` with a scheme of two characters or more. Clobbers `index` and `byte`.
fn require_url(a: &mut Asm<'_>, base: &str, count: &str, not_url: &str, [index, byte]: [&str; 2]) {
    a.branch_const(Cond::Ls, count, 1, not_url);
    a.mov(index, count);
    for expected in [b':', b'/', b'/'] {
        a.ldrb(byte, base, index);
        a.branch_const(Cond::Ne, byte, expected as i64, not_url);
        a.addi(index, 1);
    }
}

/// Sets `id` to the wrapper whose name is the `count` scheme characters at `base`, compared
/// without regard to ASCII case. Clobbers `index`, `byte` and `scratch`.
fn match_wrapper(a: &mut Asm<'_>, base: &str, count: &str, id: &str, [index, byte, scratch]: [&str; 3]) {
    let done = a.fresh("wrapper_found");
    for (wrapper, name) in WRAPPERS {
        let next = a.fresh("wrapper_next");
        a.branch_const(Cond::Ne, count, name.len() as i64, &next);
        for (offset, expected) in name.bytes().enumerate() {
            a.li(index, offset as i64);
            a.ldrb(byte, base, index);
            a.li(scratch, 0x20);
            ops::or(a, byte, scratch);
            a.branch_const(Cond::Ne, byte, expected as i64, &next);
        }
        a.li(id, wrapper);
        abi::emit_jump(a.e, &done);
        a.bind(&next);
    }
    a.li(id, W_UNKNOWN);
    a.bind(&done);
}

/// Sends `count` bytes at `pointer` as a warning fragment.
fn send(a: &mut Asm<'_>, pointer: &str, count: &str) {
    let [message, length] = a.message;
    assert!(pointer != length && count != message, "send() operands overlap its registers");
    a.mov(message, pointer);
    a.mov(length, count);
    a.call("__rt_diag_warning_fragment");
}

/// Sends one of the fixed texts, or the shared `Warning: `/`Notice: ` prefix, as a fragment.
fn send_text(a: &mut Asm<'_>, symbol: &str) {
    let count = match symbol {
        "_rt_warning_prefix" => "Warning: ".len(),
        "_rt_notice_prefix" => "Notice: ".len(),
        _ => text_len(symbol),
    };
    let [pointer, length] = a.message;
    a.symbol(pointer, symbol);
    a.li(length, count as i64);
    a.call("__rt_diag_warning_fragment");
}

/// Sends the pointer and length held in two frame slots as a fragment.
fn send_slots(a: &mut Asm<'_>, pointer_slot: usize, length_slot: usize) {
    let [pointer, length] = a.message;
    a.load(pointer, pointer_slot);
    a.load(length, length_slot);
    a.call("__rt_diag_warning_fragment");
}

/// Completes the diagnostic with its newline.
fn finish(a: &mut Asm<'_>) {
    let [pointer, length] = a.message;
    a.symbol(pointer, NEWLINE);
    a.li(length, 1);
    a.call("__rt_diag_warning");
}

/// Keeps the current `errno` in `ERRNO`, before a diagnostic's own calls can change it.
fn save_errno(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    let accessor = errno_accessor(a);
    libc(a, accessor);
    a.li(t0, 0);
    a.load_le(t0, ret, t0, 4);
    a.store(t0, ERRNO);
}

/// Sends `strerror(ERRNO)` as a fragment.
fn send_strerror(a: &mut Asm<'_>) {
    let ret = a.ret;
    let argument = a.arg(0);
    a.load(argument, ERRNO);
    libc(a, "strerror");
    a.store(ret, URL);
    let argument = a.arg(0);
    a.mov(argument, ret);
    libc(a, "strlen");
    let [pointer, length] = a.message;
    a.mov(length, ret);
    a.load(pointer, URL);
    a.call("__rt_diag_warning_fragment");
}

/// Sends the `count` bytes of the C string in `base` as a fragment. `count` is consumed.
fn send_c_prefix(a: &mut Asm<'_>, base: &str, count: &str) {
    send(a, base, count);
}

/// Warns `Unable to find the wrapper "<scheme>"` for the `SCHEME` characters at `URL`, which
/// php copies into a 32-byte buffer, so at most 31 of them.
fn warn_unknown_wrapper(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    send_text(a, "_rt_warning_prefix");
    send_text(a, "_ini_file_call_prefix");
    send_text(a, "_ini_file_unknown");
    let fits = a.fresh("unknown_name_fits");
    a.load(t1, SCHEME);
    a.branch_const(Cond::Ls, t1, 31, &fits);
    a.li(t1, 31);
    a.bind(&fits);
    a.load(t0, URL);
    send_c_prefix(a, t0, t1);
    send_text(a, "_ini_file_unknown_end");
    finish(a);
}

/// Resolves the name as `php_resolve_path()` does, into `REAL`: jumps to `resolved` when a
/// candidate resolves, and falls through to `unresolved` when none does.
fn resolve(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.note("-- php_resolve_path(): a scheme:// name resolves through the plain wrapper only --");
    load_name_c(a, t0);
    scan_scheme(a, t0, t1, [t2, t3]);
    let not_url = a.local("name_not_url");
    require_url(a, t0, t1, &not_url, [t2, t3]);
    a.store(t1, SCHEME);
    a.store(t0, URL);
    match_wrapper(a, t0, t1, t2, [t3, t4, t5]);
    a.bri(Cond::Eq, t2, W_FILE, "name_file_url");
    a.bri(Cond::Ne, t2, W_UNKNOWN, "unresolved");
    warn_unknown_wrapper(a);
    let argument = a.arg(0);
    load_name_c(a, argument);
    try_realpath(a, "resolved");
    a.jmp("unresolved");
    a.label("name_file_url");
    strip_file_url(a, "unresolved", false);
    try_realpath(a, "resolved");
    a.jmp("unresolved");

    a.label("name_not_url");
    a.note("-- ./, ../ and absolute names, or an empty include_path: realpath() alone --");
    load_name_c(a, t0);
    a.li(t3, 0);
    a.ldrb(t1, t0, t3);
    a.bri(Cond::Eq, t1, b'/' as i64, "realpath_only");
    a.bri(Cond::Ne, t1, b'.' as i64, "include_path");
    a.li(t3, 1);
    a.ldrb(t1, t0, t3);
    a.bri(Cond::Eq, t1, b'/' as i64, "realpath_only");
    a.bri(Cond::Ne, t1, b'.' as i64, "include_path");
    a.li(t3, 2);
    a.ldrb(t1, t0, t3);
    a.bri(Cond::Eq, t1, b'/' as i64, "realpath_only");
    a.label("include_path");
    a.load(t1, INC_LEN);
    a.bri(Cond::Ne, t1, 0, "entries");
    a.label("realpath_only");
    let argument = a.arg(0);
    load_name_c(a, argument);
    try_realpath(a, "resolved");
    a.jmp("unresolved");

    include_path_entries(a);
    executing_directory(a);
}

/// Returns the C library's accessor of the thread's `errno`.
fn errno_accessor(a: &Asm<'_>) -> &'static str {
    if a.e.platform == Platform::MacOS { "__error" } else { "__errno_location" }
}

/// Calls `realpath(arg0, REAL)` and jumps to the helper-local `resolved` when it succeeds.
/// php's `tsrm_realpath()` only `lstat()`s the components, which leaves `errno` alone when
/// they exist, while glibc's `realpath()` also `readlink()`s each one and keeps `EINVAL`
/// from the ones that are no link: a success puts back the `errno` from before the call, the
/// one php reports when the file it resolved is no regular file.
fn try_realpath(a: &mut Asm<'_>, resolved: &str) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let path = a.arg(0);
    a.store(path, OPEN);
    let accessor = errno_accessor(a);
    libc(a, accessor);
    a.li(t0, 0);
    a.load_le(t1, ret, t0, 4);
    a.store(t1, KEPT_ERRNO);
    let (path, buffer) = (a.arg(0), a.arg(1));
    a.load(path, OPEN);
    a.load(buffer, REAL);
    libc(a, "realpath");
    let failed = a.fresh("realpath_failed");
    a.branch_const(Cond::Eq, ret, 0, &failed);
    let accessor = errno_accessor(a);
    libc(a, accessor);
    a.li(t0, 0);
    a.load(t1, KEPT_ERRNO);
    a.store32(t1, ret, t0);
    a.jmp(resolved);
    a.bind(&failed);
}

/// Strips the `file://` scheme of the URL at `URL` (`SCHEME` characters long) into `arg0`,
/// as php's lookup does: `file://localhost/` drops the host, any other host is remote and
/// jumps to the helper-local `remote` (warning first when `report` holds), and the run of slashes that follows
/// keeps its last one.
fn strip_file_url(a: &mut Asm<'_>, remote: &str, report: bool) {
    let [t0, t1, t2, t3, ..] = a.t;
    a.load(t0, URL);
    a.load(t1, SCHEME);
    let local = a.fresh("file_local");
    let host = a.fresh("file_host");
    let slashes = a.fresh("file_slashes");
    let stripped = a.fresh("file_stripped");
    a.note("-- file://localhost/ in any case: the host is skipped --");
    a.li(t2, 0);
    for expected in "file://localhost/".bytes() {
        a.ldrb(t3, t0, t2);
        if expected.is_ascii_alphabetic() {
            let fold = a.t[4];
            a.li(fold, 0x20);
            ops::or(a, t3, fold);
        }
        a.branch_const(Cond::Ne, t3, expected as i64, &host);
        a.addi(t2, 1);
    }
    a.mov(t2, t1);
    a.addi(t2, 13);
    abi::emit_jump(a.e, &slashes);
    a.bind(&host);
    a.note("-- any other host is remote --");
    a.mov(t2, t1);
    a.addi(t2, 3);
    a.ldrb(t3, t0, t2);
    a.branch_const(Cond::Eq, t3, 0, &local);
    a.branch_const(Cond::Eq, t3, b'/' as i64, &local);
    if report {
        send_text(a, "_rt_warning_prefix");
        send_text(a, "_ini_file_call_prefix");
        send_text(a, "_ini_file_remote");
        send_slots(a, NAME, NAME_LEN);
        finish(a);
    }
    a.jmp(remote);
    a.bind(&local);
    a.mov(t2, t1);
    a.addi(t2, 2);
    a.bind(&slashes);
    a.note("-- step over the slashes, then back onto the last one --");
    a.ldrb(t3, t0, t2);
    a.branch_const(Cond::Ne, t3, b'/' as i64, &stripped);
    a.addi(t2, 1);
    abi::emit_jump(a.e, &slashes);
    a.bind(&stripped);
    a.subi(t2, 1);
    a.add(t0, t2);
    let argument = a.arg(0);
    a.mov(argument, t0);
}

/// Tries the name under each `include_path` entry, split on `:` (an empty entry is the root),
/// as `php_resolve_path()` does; a `scheme://` entry goes through the wrapper lookup.
fn include_path_entries(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.label("entries");
    a.li(t0, 0);
    a.store(t0, CURSOR);
    a.label("entry");
    a.load(t0, CURSOR);
    a.bri(Cond::Lt, t0, 0, "executing_directory");
    a.load(t1, INC);
    a.add(t1, t0);
    a.li(t3, 0);
    a.ldrb(t2, t1, t3);
    a.bri(Cond::Eq, t2, 0, "executing_directory");
    a.store(t1, URL);
    a.note("-- a scheme:// entry, but not ..://, keeps its own colon --");
    scan_scheme(a, t1, t2, [t3, t4]);
    a.store(t2, SCHEME);
    a.mov(t5, t2);
    let plain_entry = a.local("entry_plain");
    require_url(a, t1, t2, &plain_entry, [t3, t4]);
    a.bri(Cond::Ne, t2, 2, "entry_wrapper");
    a.li(t4, 0);
    a.ldrb(t3, t1, t4);
    a.bri(Cond::Ne, t3, b'.' as i64, "entry_wrapper");
    a.li(t4, 1);
    a.ldrb(t3, t1, t4);
    a.bri(Cond::Eq, t3, b'.' as i64, "entry_plain");
    a.label("entry_wrapper");
    a.addi(t5, 3);
    a.jmp("entry_end");
    a.label("entry_plain");
    a.li(t5, 0);
    a.li(t2, 0);
    a.store(t2, SCHEME);
    a.label("entry_end");
    a.note("-- the entry ends at the next colon --");
    a.ldrb(t3, t1, t5);
    a.bri(Cond::Eq, t3, 0, "entry_last");
    a.bri(Cond::Eq, t3, b':' as i64, "entry_colon");
    a.addi(t5, 1);
    a.jmp("entry_end");
    a.label("entry_last");
    a.li(t3, -1);
    a.store(t3, CURSOR);
    a.jmp("entry_bounded");
    a.label("entry_colon");
    a.load(t3, CURSOR);
    a.add(t3, t5);
    a.addi(t3, 1);
    a.store(t3, CURSOR);
    a.label("entry_bounded");
    a.note("-- php skips an entry whose candidate would not fit MAXPATHLEN --");
    a.mov(t3, t5);
    a.load(t4, NAME_LEN);
    a.add(t3, t4);
    a.addi(t3, 2);
    a.li(t4, max_path(a));
    a.br(Cond::Hs, t3, t4, "entry");
    a.load(t0, TRY);
    a.li(t2, 0);
    a.append_bytes(t0, t2, t1, t5, [t3, t4]);
    a.li(t3, b'/' as i64);
    a.strb(t3, t0, t2);
    a.addi(t2, 1);
    a.load(t1, WORK);
    a.load(t5, NAME_LEN);
    a.append_bytes(t0, t2, t1, t5, [t3, t4]);
    a.li(t3, 0);
    a.strb(t3, t0, t2);
    a.store(t0, URL);
    a.load(t1, SCHEME);
    a.bri(Cond::Eq, t1, 0, "entry_realpath");
    a.note("-- a wrapper entry: unknown schemes warn and fall back to a plain path --");
    match_wrapper(a, t0, t1, t2, [t3, t4, t5]);
    a.bri(Cond::Eq, t2, W_FILE, "entry_file_url");
    a.bri(Cond::Ne, t2, W_UNKNOWN, "entry");
    warn_unknown_wrapper(a);
    a.label("entry_realpath");
    let argument = a.arg(0);
    a.load(argument, URL);
    try_realpath(a, "resolved");
    a.jmp("entry");
    a.label("entry_file_url");
    strip_file_url(a, "entry", false);
    try_realpath(a, "resolved");
    a.jmp("entry");
}

/// Tries the name beside the executing file, `php_resolve_path()`'s last candidate.
fn executing_directory(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.label("executing_directory");
    a.symbol(t0, "_php_diagnostic_file_len");
    a.load_word(t1, t0, 0);
    a.symbol(t0, "_php_diagnostic_file");
    a.load_word(t0, t0, 0);
    a.label("directory_scan");
    a.bri(Cond::Eq, t1, 0, "unresolved");
    a.subi(t1, 1);
    a.ldrb(t2, t0, t1);
    a.bri(Cond::Ne, t2, b'/' as i64, "directory_scan");
    a.bri(Cond::Eq, t1, 0, "unresolved");
    a.mov(t3, t1);
    a.load(t4, NAME_LEN);
    a.add(t3, t4);
    a.addi(t3, 2);
    a.li(t4, max_path(a));
    a.br(Cond::Hs, t3, t4, "unresolved");
    a.load(t5, TRY);
    a.li(t2, 0);
    a.append_bytes(t5, t2, t0, t1, [t3, t4]);
    a.li(t3, b'/' as i64);
    a.strb(t3, t5, t2);
    a.addi(t2, 1);
    a.load(t0, WORK);
    a.load(t1, NAME_LEN);
    a.append_bytes(t5, t2, t0, t1, [t3, t4]);
    a.li(t3, 0);
    a.strb(t3, t5, t2);
    let argument = a.arg(0);
    a.mov(argument, t5);
    try_realpath(a, "resolved");
    a.jmp("unresolved");
}

/// The open of a name `php_resolve_path()` left unresolved: the wrapper lookup with
/// `REPORT_ERRORS`, then the opener it selects.
fn locate_for_open(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    a.label("resolved");
    a.note("-- resolved: the real path opens as is, and the warnings name it --");
    a.load(t0, REAL);
    a.store(t0, OPEN);
    a.store(t0, SHOWN);
    let argument = a.arg(0);
    a.mov(argument, t0);
    libc(a, "strlen");
    let ret = a.ret;
    a.store(ret, SHOWN_LEN);
    a.jmp("open");

    a.label("unresolved");
    a.load(t0, NAME);
    a.load(t1, NAME_LEN);
    a.store(t0, SHOWN);
    a.store(t1, SHOWN_LEN);
    load_name_c(a, t0);
    a.store(t0, URL);
    scan_scheme(a, t0, t1, [t2, t3]);
    a.store(t1, SCHEME);
    a.note("-- a protocol is scheme:// with two characters or more, or data: --");
    let not_url = a.local("open_data");
    require_url(a, t0, t1, &not_url, [t2, t3]);
    a.jmp("open_protocol");
    a.label("open_data");
    a.bri(Cond::Ne, t1, 4, "expand");
    for (offset, expected) in "data:".bytes().enumerate() {
        a.li(t2, offset as i64);
        a.ldrb(t3, t0, t2);
        a.bri(Cond::Ne, t3, expected as i64, "expand");
    }
    a.label("open_protocol");
    match_wrapper(a, t0, t1, t2, [t3, t4, t5]);
    a.bri(Cond::Eq, t2, W_FILE, "open_file_url");
    a.bri(Cond::Eq, t2, W_GLOB, "open_glob");
    a.bri(Cond::Eq, t2, W_UNKNOWN, "open_unknown");
    a.bri(Cond::Lt, t2, W_URL_FIRST, "open_other");
    a.bri(Cond::Gt, t2, W_URL_LAST, "open_other");
    a.note("-- an include refuses every URL wrapper --");
    send_text(a, "_rt_warning_prefix");
    send_text(a, "_ini_file_call_prefix");
    a.load(t0, URL);
    a.load(t1, SCHEME);
    send(a, t0, t1);
    send_text(a, "_ini_file_url_disabled");
    finish(a);
    a.label("open_no_wrapper");
    fail_open_with(a, "_ini_file_no_wrapper");
    a.label("open_glob");
    fail_open_with(a, "_ini_file_no_open");
    a.label("open_unknown");
    warn_unknown_wrapper(a);
    a.jmp("expand");
    a.label("open_file_url");
    strip_file_url(a, "open_no_wrapper", true);
    a.jmp("expand_from");
    a.label("open_other");
    a.note("-- the wrappers with an opener of their own --");
    fail_open_with(a, "_ini_file_operation_failed");

    expand(a);
}

/// `expand_filepath()` with `CWD_EXPAND`: a relative path goes under the working directory,
/// then `.`, `..` and repeated slashes fold lexically, without looking at the file system.
/// Enters at `expand` with the path in the name copy, or at `expand_from` with its pointer in
/// `arg0`; the folded path lands in `TRY` and becomes `OPEN`.
fn expand(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.label("expand");
    let argument = a.arg(0);
    load_name_c(a, argument);
    a.label("expand_from");
    let argument = a.arg(0);
    a.store(argument, URL);
    a.mov(t0, argument);
    a.li(t2, 0);
    a.ldrb(t1, t0, t2);
    a.load(t3, TRY);
    a.li(t2, 0);
    a.bri(Cond::Eq, t1, b'/' as i64, "expand_copy");
    a.note("-- a relative path: the working directory first --");
    let (buffer, size) = (a.arg(0), a.arg(1));
    a.load(buffer, TRY);
    a.li(size, max_path(a));
    libc(a, "getcwd");
    a.load(t3, TRY);
    a.li(t2, 0);
    a.bri(Cond::Eq, ret, 0, "expand_copy");
    a.label("expand_cwd_end");
    a.ldrb(t1, t3, t2);
    a.bri(Cond::Eq, t1, 0, "expand_cwd_done");
    a.addi(t2, 1);
    a.jmp("expand_cwd_end");
    a.label("expand_cwd_done");
    a.li(t1, b'/' as i64);
    a.strb(t1, t3, t2);
    a.addi(t2, 1);
    a.label("expand_copy");
    a.load(t0, URL);
    a.li(t4, 0);
    a.label("expand_copy_byte");
    a.ldrb(t1, t0, t4);
    a.strb(t1, t3, t2);
    a.bri(Cond::Eq, t1, 0, "expand_fold");
    a.addi(t2, 1);
    a.addi(t4, 1);
    a.jmp("expand_copy_byte");

    a.label("expand_fold");
    a.li(t0, 0);
    a.ldrb(t1, t3, t0);
    a.bri(Cond::Ne, t1, b'/' as i64, "expand_done");
    a.note("-- t2 reads the next component, t4 writes the folded path after its first slash --");
    a.li(t2, 1);
    a.li(t4, 1);
    a.label("fold_component");
    a.ldrb(t1, t3, t2);
    a.bri(Cond::Ne, t1, b'/' as i64, "fold_start");
    a.addi(t2, 1);
    a.jmp("fold_component");
    a.label("fold_start");
    a.bri(Cond::Eq, t1, 0, "fold_end");
    a.mov(t0, t2);
    a.label("fold_scan");
    a.ldrb(t1, t3, t2);
    a.bri(Cond::Eq, t1, 0, "fold_scanned");
    a.bri(Cond::Eq, t1, b'/' as i64, "fold_scanned");
    a.addi(t2, 1);
    a.jmp("fold_scan");
    a.label("fold_scanned");
    a.mov(t5, t2);
    a.sub(t5, t0);
    a.ldrb(t1, t3, t0);
    a.bri(Cond::Ne, t1, b'.' as i64, "fold_keep");
    a.bri(Cond::Eq, t5, 1, "fold_component");
    a.bri(Cond::Ne, t5, 2, "fold_keep");
    a.mov(t1, t0);
    a.addi(t1, 1);
    a.ldrb(t1, t3, t1);
    a.bri(Cond::Ne, t1, b'.' as i64, "fold_keep");
    a.note("-- .. drops the last folded component, never the root --");
    a.label("fold_parent");
    a.bri(Cond::Ls, t4, 1, "fold_component");
    a.subi(t4, 1);
    a.ldrb(t1, t3, t4);
    a.bri(Cond::Ne, t1, b'/' as i64, "fold_parent");
    a.jmp("fold_component");
    a.label("fold_keep");
    a.bri(Cond::Eq, t4, 1, "fold_copy");
    a.li(t1, b'/' as i64);
    a.strb(t1, t3, t4);
    a.addi(t4, 1);
    a.label("fold_copy");
    a.br(Cond::Hs, t0, t2, "fold_component");
    a.ldrb(t1, t3, t0);
    a.strb(t1, t3, t4);
    a.addi(t0, 1);
    a.addi(t4, 1);
    a.jmp("fold_copy");
    a.label("fold_end");
    a.li(t1, 0);
    a.strb(t1, t3, t4);
    a.label("expand_done");
    a.store(t3, OPEN);
}

/// Opens `OPEN` read-only and keeps it only when it is a regular file, as php's plain-files
/// opener does for an include.
fn plain_open(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.label("open");
    let (path, flags) = (a.arg(0), a.arg(1));
    a.load(path, OPEN);
    a.li(flags, 0);
    libc(a, "open");
    a.sign_extend(ret, 4);
    a.bri(Cond::Ge, ret, 0, "opened");
    fail_open_with_errno(a);
    a.label("opened");
    a.store(ret, FD);
    a.note("-- fstat(): anything but a regular file is refused, with the errno php has then --");
    let (descriptor, buffer) = (a.arg(0), a.arg(1));
    a.mov(descriptor, ret);
    a.area(buffer, STAT);
    if a.e.target.arch == Arch::X86_64 {
        libc(a, "fstat");
        a.sign_extend(ret, 4);
    } else {
        a.e.syscall(339);
    }
    a.li(t0, 0);
    a.store(t0, SIZE);
    a.bri(Cond::Ne, ret, 0, "stat_unknown");
    a.area(t0, STAT);
    let (mode_offset, mode_width) = match (a.e.platform, a.e.target.arch) {
        (Platform::MacOS, _) => (4, 2),
        (_, Arch::X86_64) => (24, 4),
        _ => (16, 4),
    };
    let size_offset = a.e.platform.stat_size_offset();
    a.li(t1, mode_offset);
    a.load_le(t1, t0, t1, mode_width);
    a.li(ret, 0xf000);
    ops::and(a, t1, ret);
    a.li(ret, 0x8000);
    a.br(Cond::Eq, t1, ret, "regular");
    a.load(ret, FD);
    let descriptor = a.arg(0);
    a.mov(descriptor, ret);
    libc(a, "close");
    a.li(t0, -1);
    a.store(t0, FD);
    fail_open_with_errno(a);
    a.label("regular");
    a.load_word(t1, t0, size_offset);
    a.store(t1, SIZE);
    a.label("stat_unknown");
}

/// Warns that the open of `SHOWN` failed with `reason`, then answers false.
fn fail_open_with(a: &mut Asm<'_>, reason: &str) {
    send_text(a, "_rt_warning_prefix");
    send_text(a, "_ini_file_open_prefix");
    send_slots(a, SHOWN, SHOWN_LEN);
    send_text(a, "_ini_file_failed");
    send_text(a, reason);
    finish(a);
    a.jmp("false");
}

/// Warns that the open of `SHOWN` failed with `strerror(errno)`, then answers false.
fn fail_open_with_errno(a: &mut Asm<'_>) {
    save_errno(a);
    send_text(a, "_rt_warning_prefix");
    send_text(a, "_ini_file_open_prefix");
    send_slots(a, SHOWN, SHOWN_LEN);
    send_text(a, "_ini_file_failed");
    send_strerror(a);
    finish(a);
    a.jmp("false");
}

/// `zend_stream_fixup()`: `st_size` bytes, or 4096-byte chunks doubling the buffer when the
/// size is zero; then the descriptor closes.
fn read(a: &mut Asm<'_>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.load(t0, SIZE);
    a.li(t1, 0);
    a.store(t1, SIZE);
    a.bri(Cond::Eq, t0, 0, "chunked");
    a.store(t0, REMAIN);
    a.mov(ret, t0);
    a.call("__rt_heap_alloc");
    a.store(ret, BUF);
    a.label("sized_read");
    a.load(t0, REMAIN);
    a.load(t1, SIZE);
    a.sub(t0, t1);
    read_once(a, t0);
    a.bri(Cond::Ne, ret, 0, "sized_read");
    a.jmp("read_done");

    a.label("chunked");
    a.li(ret, CHUNK);
    a.store(ret, REMAIN);
    a.call("__rt_heap_alloc");
    a.store(ret, BUF);
    a.label("chunk_read");
    a.load(t0, REMAIN);
    read_once(a, t0);
    a.bri(Cond::Eq, ret, 0, "read_done");
    a.load(t0, REMAIN);
    a.sub(t0, ret);
    a.store(t0, REMAIN);
    a.bri(Cond::Ne, t0, 0, "chunk_read");
    a.note("-- the buffer is full: twice the size, with as much room again --");
    grow_buffer(a);
    a.jmp("chunk_read");

    a.label("read_done");
    let descriptor = a.arg(0);
    a.load(descriptor, FD);
    libc(a, "close");
    a.li(t0, -1);
    a.store(t0, FD);
}

/// Reads up to `count` bytes at `BUF + SIZE` the way php's plain-files read does: one retry
/// after `EINTR`; then `EAGAIN` reads as the end, a second `EINTR` fails quietly, and any other
/// failure warns with php's `E_NOTICE`, both answering false. Leaves the byte count in `ret`
/// (zero at the end) and adds it to `SIZE`.
fn read_once(a: &mut Asm<'_>, count: &str) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let (eintr, eagain) = if a.e.platform == Platform::MacOS { (4, 35) } else { (4, 11) };
    let again = a.fresh("read_again");
    let error = a.fresh("read_error");
    let notice = a.fresh("read_notice");
    let done = a.fresh("read_done");
    a.store(count, REQUEST);
    a.li(t0, 0);
    a.store(t0, URL);
    a.bind(&again);
    let (descriptor, buffer, length) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(t0, BUF);
    a.load(t1, SIZE);
    a.add(t0, t1);
    a.load(length, REQUEST);
    a.mov(buffer, t0);
    a.load(descriptor, FD);
    libc(a, "read");
    a.branch_const(Cond::Ge, ret, 0, &done);
    save_errno(a);
    a.load(t0, ERRNO);
    a.load(t1, URL);
    a.branch_const(Cond::Ne, t0, eintr, &error);
    a.branch_const(Cond::Ne, t1, 0, &error);
    a.li(t1, 1);
    a.store(t1, URL);
    abi::emit_jump(a.e, &again);
    a.bind(&error);
    a.note("-- EAGAIN is the end; a second EINTR fails without a notice, as in php --");
    a.branch_const(Cond::Ne, t0, eagain, &notice);
    a.li(ret, 0);
    abi::emit_jump(a.e, &done);
    a.bind(&notice);
    a.bri(Cond::Eq, t0, eintr, "false");
    read_notice(a);
    a.jmp("false");
    a.bind(&done);
    a.load(t0, SIZE);
    a.add(t0, ret);
    a.store(t0, SIZE);
}

/// `Notice: parse_ini_file(): Read of N bytes failed with errno=E <strerror>`.
fn read_notice(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    send_text(a, "_rt_notice_prefix");
    send_text(a, "_ini_file_call_prefix");
    send_text(a, "_ini_file_read");
    a.note("-- the digits go into the stat buffer, which the read no longer needs --");
    a.area(t0, STAT);
    a.li(t1, 0);
    a.load(t2, REQUEST);
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    send(a, t0, t1);
    send_text(a, "_ini_file_read_errno");
    a.area(t0, STAT);
    a.li(t1, 0);
    a.load(t2, ERRNO);
    a.append_decimal(t0, t1, t2, [t3, t4, t5]);
    send(a, t0, t1);
    send_text(a, "_ini_file_space");
    send_strerror(a);
    finish(a);
}

/// Doubles the read buffer: a block of twice `SIZE` bytes takes the bytes read, and `REMAIN`
/// becomes `SIZE`.
fn grow_buffer(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    a.load(ret, SIZE);
    a.add(ret, ret);
    a.call("__rt_heap_alloc");
    a.li(t1, 0);
    a.load(t2, BUF);
    a.load(t3, SIZE);
    a.append_bytes(ret, t1, t2, t3, [t4, t0]);
    a.load(t0, BUF);
    a.store(ret, BUF);
    a.load(t1, SIZE);
    a.store(t1, REMAIN);
    a.mov(ret, t0);
    a.call("__rt_heap_free");
}

/// Releases the work buffers, unlinks the record and hands the bytes over to the core.
fn parse(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    unlink_and_release(a);
    let (input, length, mode, flags, env, name) =
        (a.arg(0), a.arg(1), a.arg(2), a.arg(3), a.arg(4), a.arg(5));
    a.load(t0, SECTIONS);
    a.mov(flags, t0);
    a.li(t0, 2);
    ops::or(a, flags, t0);
    a.load(input, BUF);
    a.load(length, SIZE);
    a.load(mode, MODE);
    a.load(env, ENV);
    a.load(name, RECORD);
    a.call(super::CORE);
    a.jmp("done");
    let _ = ret;
}

/// Unlinks the cleanup record, then frees the work buffers.
fn unlink_and_release(a: &mut Asm<'_>) {
    let record = a.arg(0);
    a.area(record, GUARD);
    a.call("__rt_exception_unguard_owned");
    let ret = a.ret;
    for slot in [WORK, REAL] {
        a.load(ret, slot);
        a.call("__rt_heap_free_safe");
    }
}

/// The failure path: everything the reader holds is released, and the answer is false.
fn fail(a: &mut Asm<'_>) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    a.label("false");
    unlink_and_release(a);
    a.load(ret, BUF);
    a.call("__rt_heap_free_safe");
    a.load(t0, FD);
    a.bri(Cond::Lt, t0, 0, "closed");
    let descriptor = a.arg(0);
    a.mov(descriptor, t0);
    libc(a, "close");
    a.label("closed");
    let [tag, low, high] = a.boxed;
    a.li(low, 0);
    a.li(high, 0);
    a.li(tag, TAG_BOOL);
    a.call("__rt_mixed_from_value");
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_parse_ini_file_unwind(frame)`: frees the buffers and closes the descriptor of
/// a `__rt_parse_ini_file` whose warning handler threw.
fn emit_unwind(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: parse_ini_file unwind cleanup ---");
    emitter.label_global(UNWIND);
    abi::emit_frame_prologue(emitter, UNWIND_FRAME);
    let mut a = Asm::new(emitter, UNWIND);
    let [t0, ..] = a.t;
    let ret = a.ret;
    let frame = a.arg(0);
    a.store(frame, 8);
    for slot in [WORK, REAL, BUF] {
        a.load(t0, 8);
        a.subi(t0, slot as u32);
        a.load_word(ret, t0, 0);
        a.call("__rt_heap_free_safe");
    }
    a.load(t0, 8);
    a.subi(t0, FD as u32);
    a.load_word(t0, t0, 0);
    a.bri(Cond::Lt, t0, 0, "closed");
    let descriptor = a.arg(0);
    a.mov(descriptor, t0);
    libc(&mut a, "close");
    a.label("closed");
    abi::emit_frame_restore(a.e, UNWIND_FRAME);
    abi::emit_return(a.e);
}
