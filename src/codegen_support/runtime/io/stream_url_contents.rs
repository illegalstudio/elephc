//! Purpose:
//! Emits the run-time stream layer for `compress.zlib://`, `compress.bzip2://` and
//! `php://filter` URLs: the scheme probe, the whole-content reader shared by
//! `file_get_contents()` and `fopen()`, the quiet inner-stream reader, and the `fopen()` hook.
//!
//! Called from:
//! - `__rt_file_get_contents_maybe_url` and `__rt_fopen_maybe_phar`, which probe every path
//!   with `__rt_stream_url_kind` before their own scheme dispatch.
//! - `crate::codegen_support::runtime::emitters` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - The wrapped stream is read whole, decoded or filtered, and handed back as an owned
//!   string; `fopen()` serves it through `__rt_data_stream`, so reads, `ftell()` and `feof()`
//!   see the decoded bytes like php's wrapper streams.
//! - The inner stream opens quietly, as php opens it without `REPORT_ERRORS`: only the outer
//!   "Failed to open stream: operation failed" warning names the URL. Plain files read through
//!   `__rt_file_get_contents_quiet`; other schemes keep their own reader and diagnostics.
//! - php's zlib and bzip2 wrappers cast the inner stream to a descriptor. The stream cast is the
//!   inner stream or, under `php://filter` layers, their final resource with the filters
//!   attached (`__rt_stream_cast_type`): a filter, a `php://memory`, `php://input` or
//!   `php://output` stream, a `compress.zlib://` or `phar://` stream, and (under bzip2) a
//!   `compress.bzip2://` stream fail with php's cast warning. Such a stream is opened without
//!   being read (`FLAG_OPEN_ONLY`), so a refused `php://stdin` keeps its bytes, as in php.
//!   A castable stream opened that way (the resource of a `php://filter` probe) is read from the
//!   descriptor that open kept, never by opening its path again after the filter warnings. Under
//!   `FLAG_INCLUDE` a relative path that resolved through a `phar://` `include_path` entry is a
//!   phar stream too: `__rt_stream_include_open` sets `_include_open_phar` (and every other
//!   ending of that open clears it), which this layer clears before the inner open and reads
//!   at the cast. `__rt_stream_inner_read` keeps its include-style open's answer in its frame
//!   and writes it back on return, over whatever PHP code its readers ran (a user wrapper's
//!   `stream_open`, a warning's error handler) left there.
//! - The zlib wrapper opens its inner stream with `STREAM_MUST_SEEK` (`FLAG_MUST_SEEK`), which
//!   reaches the resource of `php://filter` layers: a `compress.bzip2://` stream is read whole
//!   into php's seekable copy, which casts, and `php://output` cannot be copied and fails
//!   without a cast warning.
//! - `compress.bzip2://` with an empty path reads standard input, as `BZ2_bzopen("")` does;
//!   `compress.zlib://` with an empty path throws php's `ValueError`.

use crate::codegen_support::runtime::arrays::value_error::{
    emit_throw_value_error_aarch64, emit_throw_value_error_x86_64,
};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch, platform::Target};
use super::include_open::{INCLUDE_OPEN, INCLUDE_PHAR_WORD, INCLUDE_WRAPPER, W_PHAR};
use super::stream_inner_sources::emit_fd_state_reset;

/// Diagnostic and message texts owned by the run-time stream layer.
pub(super) const STREAM_TEXTS: &[(&str, &str)] = &[
    ("_stream_diag_warning", "Warning: "),
    ("_stream_diag_notice", "Notice: "),
    ("_stream_diag_open_paren", "("),
    ("_stream_diag_call_tail", "(): "),
    ("_stream_diag_open_failed", "): Failed to open stream: operation failed\n"),
    ("_stream_diag_cast_zlib", "Cannot represent a stream of type ZLIB as a File Descriptor\n"),
    ("_stream_diag_cast_bzip2", "Cannot represent a stream of type BZip2 as a File Descriptor\n"),
    ("_stream_diag_cast_memory", "Cannot represent a stream of type MEMORY as a File Descriptor\n"),
    ("_stream_diag_cast_phar", "Cannot represent a stream of type phar stream as a File Descriptor\n"),
    ("_stream_diag_cast_input", "Cannot represent a stream of type Input as a File Descriptor\n"),
    ("_stream_diag_cast_output", "Cannot represent a stream of type Output as a File Descriptor\n"),
    ("_stream_diag_invalid_php_url", "Invalid php:// URL specified\n"),
    ("_stream_diag_cast_filtered", "Cannot cast a filtered stream on this system\n"),
    ("_stream_diag_locate", "Unable to locate filter \""),
    ("_stream_diag_create_or_locate", "Unable to create or locate filter \""),
    ("_stream_diag_quote_end", "\"\n"),
    ("_stream_diag_create", "Unable to create filter ("),
    ("_stream_diag_paren_end", ")\n"),
    ("_stream_diag_zlib_data", "zlib: data error\n"),
    ("_stream_diag_zlib_memory", "zlib: insufficient memory\n"),
    ("_stream_diag_zlib_stream", "zlib: stream error\n"),
    ("_stream_diag_zlib_need_dict", "zlib: need dictionary\n"),
    ("_stream_diag_zlib_errno", "zlib: file error\n"),
    ("_stream_diag_zlib_buffer", "zlib: buffer error\n"),
    ("_stream_diag_zlib_version", "zlib: incompatible version\n"),
    ("_stream_diag_bzip2_failed", "bzip2 decompression failed\n"),
    ("_stream_msg_path_empty", "Path must not be empty"),
    ("_stream_msg_no_resource", "No URL resource specified"),
    ("_stream_fn_file_get_contents", "file_get_contents"),
    ("_stream_fn_fopen", "fopen"),
    ("_stream_mode_rb", "rb"),
];

/// Wrapper kinds returned by `__rt_stream_url_kind`, with the URL prefix each one matches.
pub(super) const URL_KINDS: [(&str, u64); 3] = [
    ("compress.zlib://", 1),
    ("compress.bzip2://", 2),
    ("php://filter/", 3),
];

/// Slots of the `_user_wrappers` registration table (`USER_WRAPPER_REGISTRATIONS_CAP`).
const USER_WRAPPER_SLOTS: usize = 64;

/// Flag bit: the caller opens this URL as an inner stream, so its own open failure is silent.
pub(super) const FLAG_QUIET: u64 = 1;
/// Flag bit: open the stream without reading it, as php opens the stream under a compress
/// wrapper before a cast it may refuse. The open returns the `_stream_opened` marker (with
/// `fd + 1` as its length when it keeps a descriptor open), or the bytes of a source that cannot
/// be opened without being read (a user wrapper, `data:`). `__rt_stream_opened_take` reads it,
/// `__rt_stream_opened_release` closes or frees it.
pub(super) const FLAG_OPEN_ONLY: u64 = 2;
/// Flag bit: php opens this stream with `STREAM_MUST_SEEK`, as the zlib wrapper opens its inner
/// stream: a `compress.bzip2://` stream is then read whole into php's seekable copy, and a
/// `php://output` stream, which cannot be copied, does not open.
pub(super) const FLAG_MUST_SEEK: u64 = 4;
/// Flag bit: a `php://filter` reader opens its resource, which keeps a plain file or a `php://`
/// descriptor open unread (the `_stream_opened` marker) where `FLAG_OPEN_ONLY` is not set, so
/// php's filter warnings come before the read; other sources are read as usual.
pub(super) const FLAG_KEEP_OPEN: u64 = 8;
/// Flag bit for `__rt_php_filter_contents` only: apply the URL's read chain, after those of any
/// nested `php://filter` resource, to bytes the caller already read (AArch64 `x6`/`x7`,
/// x86_64 `r8`/`r9`), without opening the resource or creating the filters again.
pub(super) const FLAG_APPLY: u64 = 16;
/// Flag bit: the stream opens as an include opens it, and php hands `USE_PATH |
/// STREAM_OPEN_FOR_INCLUDE` on to the inner stream of a `compress.*://` or `php://filter`
/// wrapper: `__rt_stream_include_open` resolves a plain inner path through `include_path` and
/// the executing file's directory and refuses what an include refuses (`data:` and the URL
/// wrappers, `php://input`, `php://stdin`, `php://fd/`, anything but a regular file).
pub(crate) const FLAG_INCLUDE: u64 = 32;

/// The cast class of a phar stream, which a path resolved through a `phar://` `include_path`
/// entry also is.
const CAST_PHAR: u64 = 6;

/// Cast classes from `__rt_stream_cast_type` that php refuses to cast to a descriptor, with
/// the text its warning names; class 0 casts.
const CAST_REFUSALS: [(u64, &str); 6] = [
    (1, "_stream_diag_cast_zlib"),
    (2, "_stream_diag_cast_bzip2"),
    (3, "_stream_diag_cast_memory"),
    (4, "_stream_diag_cast_input"),
    (5, "_stream_diag_cast_output"),
    (CAST_PHAR, "_stream_diag_cast_phar"),
];

/// Byte length of the text stored at `symbol`.
pub(super) fn text_len(symbol: &str) -> usize {
    STREAM_TEXTS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, value)| value.len())
        .unwrap_or_else(|| panic!("unknown stream text {symbol}"))
}

/// Emits the stream-layer texts, the quiet-open flag and the filter-name table.
pub(crate) fn emit_stream_url_data(out: &mut String, target: Target) {
    out.push_str(&crate::codegen_support::data_section::comm_directive("_stream_open_quiet", 8, target));
    for (symbol, value) in STREAM_TEXTS {
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
    }
    elephc_memoir::buffers::stream_opened::emit_marker_data(out);
    super::stream_php_filter::emit_php_filter_data(out);
    super::include_open::emit_include_open_data(out, target);
    super::include_read::emit_include_read_data(out);
    super::url_password::emit_url_password_data(out);
}

/// One piece of a diagnostic line built from fragments.
pub(super) enum DiagPart {
    /// A static text from `STREAM_TEXTS`.
    Text(&'static str),
    /// A string whose pointer and length live in two stack slots of the current frame.
    Slot(usize, usize),
    /// A stream URL in two stack slots, shown with its password stripped as
    /// `php_strip_url_passwd()` shows it. Never the last part.
    Url(usize, usize),
}

/// Emits the fragment calls that print one diagnostic, finishing it on the last part.
///
/// Every part is loaded into the warning ABI registers (AArch64 `x1`/`x2`, x86_64
/// `rdi`/`rsi`); `__rt_diag_warning` preserves the caller's registers.
pub(super) fn emit_diag(emitter: &mut Emitter, parts: &[DiagPart]) {
    let arm = emitter.target.arch == Arch::AArch64;
    let (ptr, len) = if arm { ("x1", "x2") } else { ("rdi", "rsi") };
    for (index, part) in parts.iter().enumerate() {
        match part {
            DiagPart::Text(symbol) => {
                abi::emit_symbol_address(emitter, ptr, symbol);
                abi::emit_load_int_immediate(emitter, len, text_len(symbol) as i64);
            }
            DiagPart::Slot(ptr_slot, len_slot) | DiagPart::Url(ptr_slot, len_slot) => {
                abi::emit_load_temporary_stack_slot(emitter, ptr, *ptr_slot);
                abi::emit_load_temporary_stack_slot(emitter, len, *len_slot);
            }
        }
        let last = index + 1 == parts.len();
        let entry = match part {
            DiagPart::Url(..) => {
                assert!(!last, "a URL part is followed by the rest of its diagnostic");
                super::url_password::URL_FRAGMENT
            }
            _ if last => "__rt_diag_warning",
            _ => "__rt_diag_warning_fragment",
        };
        abi::emit_call_label(emitter, entry);
    }
}

/// Emits a prefix test of `pattern` at `offset` bytes into the string held in `ptr`/`len`,
/// branching to `fail` on a mismatch. With `fold`, letters compare without regard to ASCII
/// case; every other byte compares exactly. Clobbers `w9` (AArch64) or `r9` (x86_64) only.
pub(super) fn emit_prefix_test(
    emitter: &mut Emitter,
    ptr: &str,
    len: &str,
    offset: usize,
    pattern: &str,
    fail: &str,
    fold: bool,
) {
    let end = offset + pattern.len();
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("cmp {len}, #{end}"));                     // is the string long enough for the pattern?
        emitter.instruction(&format!("b.lo {fail}"));                           // too short: no match
        for (index, byte) in pattern.bytes().enumerate() {
            emitter.instruction(&format!("ldrb w9, [{ptr}, #{}]", offset + index)); // load the next candidate byte
            if fold && byte.is_ascii_lowercase() {
                emitter.instruction("orr w9, w9, #0x20");                       // fold an ASCII letter to lowercase
            }
            emitter.instruction(&format!("cmp w9, #{byte}"));                   // compare with the pattern byte
            emitter.instruction(&format!("b.ne {fail}"));                       // mismatch: no match
        }
    } else {
        emitter.instruction(&format!("cmp {len}, {end}"));                      // is the string long enough for the pattern?
        emitter.instruction(&format!("jb {fail}"));                             // too short: no match
        for (index, byte) in pattern.bytes().enumerate() {
            emitter.instruction(&format!("movzx r9d, BYTE PTR [{ptr} + {}]", offset + index)); // load the next candidate byte
            if fold && byte.is_ascii_lowercase() {
                emitter.instruction("or r9d, 0x20");                            // fold an ASCII letter to lowercase
            }
            emitter.instruction(&format!("cmp r9d, {byte}"));                   // compare with the pattern byte
            emitter.instruction(&format!("jne {fail}"));                        // mismatch: no match
        }
    }
}

/// Emits a prefix test that compares letters without regard to ASCII case.
pub(super) fn emit_ci_prefix_test(emitter: &mut Emitter, ptr: &str, len: &str, offset: usize, pattern: &str, fail: &str) {
    emit_prefix_test(emitter, ptr, len, offset, pattern, fail, true);
}

/// Emits every routine of the run-time stream layer for the active target.
pub fn emit_stream_url_contents(emitter: &mut Emitter) {
    emit_url_kind(emitter);
    emit_cast_type(emitter);
    emit_mode_only_reads(emitter);
    emit_quiet_plain_read(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_url_contents_x86_64(emitter);
        emit_inner_read_x86_64(emitter);
        emit_url_fopen_x86_64(emitter);
    } else {
        emit_url_contents_aarch64(emitter);
        emit_inner_read_aarch64(emitter);
        emit_url_fopen_aarch64(emitter);
    }
}

/// Emits `__rt_fopen_mode_only_reads`: AArch64 `x1`/`x2` (x86_64 `rax`/`rdx`) = an `fopen()`
/// mode, result in `x0` (x86_64 `rax`): 1 when the mode has an 'r' and none of 'w', 'a' or '+',
/// the modes a `php://filter` URL opens with a read chain only. Lowering calls it for a literal
/// `php://filter` URL whose mode is known only at run time. A leaf clobbering `x9`-`x11`
/// (x86_64 `rcx`, `r9`-`r11`).
fn emit_mode_only_reads(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fopen_mode_only_reads ---");
    emitter.label_global("__rt_fopen_mode_only_reads");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("mov x0, #0");                                      // no 'r' seen yet
        emitter.instruction("mov x9, #0");                                      // mode scan index
        emitter.label("__rt_fmor_scan");
        emitter.instruction("cmp x9, x2");                                      // scanned the whole mode?
        emitter.instruction("b.hs __rt_fmor_done");                             // x0 says whether an 'r' was seen
        emitter.instruction("ldrb w10, [x1, x9]");                              // mode byte
        emitter.instruction("add x9, x9, #1");                                  // advance the scan index
        for letter in [b'w', b'a', b'+'] {
            emitter.instruction(&format!("cmp w10, #{letter}"));                // 'w', 'a' or '+' opens a write chain?
            emitter.instruction("b.eq __rt_fmor_writes");                       // the mode writes
        }
        emitter.instruction("cmp w10, #0x72");                                  // 'r'?
        emitter.instruction("cset x11, eq");                                    // 1 when this byte is 'r'
        emitter.instruction("orr x0, x0, x11");                                 // remember an 'r'
        emitter.instruction("b __rt_fmor_scan");                                // keep scanning
        emitter.label("__rt_fmor_writes");
        emitter.instruction("mov x0, #0");                                      // a writing mode does not only read
        emitter.label("__rt_fmor_done");
        emitter.instruction("ret");                                             // x0 = 1 for a reading-only mode
        return;
    }
    emitter.instruction("mov r10, rax");                                        // mode pointer
    emitter.instruction("xor eax, eax");                                        // no 'r' seen yet
    emitter.instruction("xor r9d, r9d");                                        // mode scan index
    emitter.label("__rt_fmor_scan_x86");
    emitter.instruction("cmp r9, rdx");                                         // scanned the whole mode?
    emitter.instruction("jae __rt_fmor_done_x86");                              // rax says whether an 'r' was seen
    emitter.instruction("movzx ecx, BYTE PTR [r10 + r9]");                      // mode byte
    emitter.instruction("inc r9");                                              // advance the scan index
    for letter in [b'w', b'a', b'+'] {
        emitter.instruction(&format!("cmp ecx, {letter}"));                     // 'w', 'a' or '+' opens a write chain?
        emitter.instruction("je __rt_fmor_writes_x86");                         // the mode writes
    }
    emitter.instruction("xor r11d, r11d");                                      // assume this byte is not 'r'
    emitter.instruction("cmp ecx, 0x72");                                       // 'r'?
    emitter.instruction("sete r11b");                                           // 1 when this byte is 'r'
    emitter.instruction("or rax, r11");                                         // remember an 'r'
    emitter.instruction("jmp __rt_fmor_scan_x86");                              // keep scanning
    emitter.label("__rt_fmor_writes_x86");
    emitter.instruction("xor eax, eax");                                        // a writing mode does not only read
    emitter.label("__rt_fmor_done_x86");
    emitter.instruction("ret");                                                 // rax = 1 for a reading-only mode
}

/// Emits `__rt_stream_url_kind`: AArch64 `x1`/`x2` (x86_64 `rax`/`rdx`) in, kind out in `x0`
/// (x86_64 `r8`): 0 = other, 1 = `compress.zlib://`, 2 = `compress.bzip2://`,
/// 3 = `php://filter/`. A scheme the program registered a user wrapper for is "other", so the
/// generic open dispatches it to that wrapper. A leaf that keeps every argument register and
/// clobbers only `x9`-`x15` (x86_64 `rcx`, `r9`-`r11`).
///
/// It also emits `__rt_stream_builtin_scheme`, a second entry sharing the registration scan:
/// same registers in and clobbered, kind out = 0 when a user wrapper owns the path's scheme
/// (the bytes before `://`, which is how the user-wrapper opener `__rt_fopen` finds it), 1
/// otherwise. A wrapper's inner reader asks it before choosing a built-in source.
fn emit_url_kind(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let suffix = if arm { "" } else { "_x86" };
    let (ptr, len, out) = if arm { ("x1", "x2", "x0") } else { ("rax", "rdx", "r8") };
    emitter.blank();
    emitter.comment("--- runtime: stream_url_kind ---");
    emitter.label_global("__rt_stream_url_kind");
    for (pattern, kind) in URL_KINDS {
        let next = format!("__rt_suk_not_{kind}{suffix}");
        let scheme_len = pattern.find(':').expect("wrapper scheme") as i64;
        emit_ci_prefix_test(emitter, ptr, len, 0, pattern, &next);
        abi::emit_load_int_immediate(emitter, out, kind as i64);
        abi::emit_load_int_immediate(emitter, if arm { "x10" } else { "rcx" }, scheme_len);
        abi::emit_jump(emitter, &format!("__rt_suk_user{suffix}"));
        emitter.label(&next);
    }
    abi::emit_load_int_immediate(emitter, out, 0);
    emitter.instruction("ret");                                                 // not a wrapper this layer reads

    // -- __rt_stream_builtin_scheme: does a user wrapper own the scheme of any path? --
    emitter.label_shared("__rt_stream_builtin_scheme");
    if arm {
        emitter.instruction("mov x10, #0");                                     // scheme length
        emitter.label("__rt_sbs_scan");
        emitter.instruction("cmp x10, x2");                                     // past the end of the path?
        emitter.instruction("b.hs __rt_sbs_builtin");                           // no ':' at all: no scheme
        emitter.instruction("ldrb w9, [x1, x10]");                              // next path byte
        emitter.instruction("cmp w9, #58");                                     // ':'?
        emitter.instruction("b.eq __rt_sbs_colon");                             // the scheme ends here
        emitter.instruction("add x10, x10, #1");                                // one more scheme byte
        emitter.instruction("b __rt_sbs_scan");                                 // keep scanning
        emitter.label("__rt_sbs_colon");
        emitter.instruction("cbz x10, __rt_sbs_builtin");                       // an empty scheme names no wrapper
        emitter.instruction("add x11, x10, #3");                                // length of "scheme://"
        emitter.instruction("cmp x11, x2");                                     // does "//" fit after the ':'?
        emitter.instruction("b.hi __rt_sbs_builtin");                           // no: not a wrapper URL
        emitter.instruction("add x11, x1, x10");                                // the ':'
        emitter.instruction("ldrh w9, [x11, #1]");                              // the two bytes after it
        emitter.instruction("mov w11, #0x2f2f");                                // "//"
        emitter.instruction("cmp w9, w11");                                     // "scheme://"?
        emitter.instruction("b.ne __rt_sbs_builtin");                           // no: not a wrapper URL
        emitter.instruction("mov x0, #1");                                      // the built-in reads it unless a user wrapper owns it
        emitter.instruction("b __rt_suk_user");                                 // scan the registrations
        emitter.label("__rt_sbs_builtin");
        emitter.instruction("mov x0, #1");                                      // no user wrapper owns this path
        emitter.instruction("ret");                                             // return to the inner reader
    } else {
        emitter.instruction("xor ecx, ecx");                                    // scheme length
        emitter.label("__rt_sbs_scan_x86");
        emitter.instruction("cmp rcx, rdx");                                    // past the end of the path?
        emitter.instruction("jae __rt_sbs_builtin_x86");                        // no ':' at all: no scheme
        emitter.instruction("cmp BYTE PTR [rax + rcx], 58");                    // ':'?
        emitter.instruction("je __rt_sbs_colon_x86");                           // the scheme ends here
        emitter.instruction("inc rcx");                                         // one more scheme byte
        emitter.instruction("jmp __rt_sbs_scan_x86");                           // keep scanning
        emitter.label("__rt_sbs_colon_x86");
        emitter.instruction("test rcx, rcx");                                   // an empty scheme?
        emitter.instruction("jz __rt_sbs_builtin_x86");                         // names no wrapper
        emitter.instruction("lea r11, [rcx + 3]");                              // length of "scheme://"
        emitter.instruction("cmp r11, rdx");                                    // does "//" fit after the ':'?
        emitter.instruction("ja __rt_sbs_builtin_x86");                         // no: not a wrapper URL
        emitter.instruction("cmp WORD PTR [rax + rcx + 1], 0x2f2f");            // "scheme://"?
        emitter.instruction("jne __rt_sbs_builtin_x86");                        // no: not a wrapper URL
        emitter.instruction("mov r8d, 1");                                      // the built-in reads it unless a user wrapper owns it
        emitter.instruction("jmp __rt_suk_user_x86");                           // scan the registrations
        emitter.label("__rt_sbs_builtin_x86");
        emitter.instruction("mov r8d, 1");                                      // no user wrapper owns this path
        emitter.instruction("ret");                                             // return to the inner reader
    }

    // -- a user wrapper registered for the scheme takes the URL --
    if arm {
        emitter.label("__rt_suk_user");
        elephc_memoir::buffers::stream_tables::USER_WRAPPERS.emit_address(emitter, "x11");
        emitter.instruction("mov x12, #0");                                     // wrapper slot index
        emitter.label("__rt_suk_slot");
        emitter.instruction(&format!("cmp x12, #{USER_WRAPPER_SLOTS}"));        // checked every wrapper slot?
        emitter.instruction("b.hs __rt_suk_builtin");                           // no user wrapper: the built-in reads it
        emitter.instruction("add x13, x11, x12, lsl #5");                       // slot base = table + index * 32
        emitter.instruction("ldr x14, [x13]");                                  // stored protocol pointer
        emitter.instruction("cbz x14, __rt_suk_next");                          // empty slot: skip it
        emitter.instruction("ldr x15, [x13, #8]");                              // stored protocol length
        emitter.instruction("cmp x15, x10");                                    // as long as the scheme?
        emitter.instruction("b.ne __rt_suk_next");                              // no: another protocol
        emitter.instruction("mov x13, #0");                                     // byte index
        emitter.label("__rt_suk_cmp");
        emitter.instruction("cmp x13, x10");                                    // compared the whole scheme?
        emitter.instruction("b.hs __rt_suk_taken");                             // yes: a user wrapper owns it
        emitter.instruction("ldrb w9, [x14, x13]");                             // protocol byte
        emitter.instruction("orr w9, w9, #0x20");                               // fold an ASCII letter to lowercase
        emitter.instruction("ldrb w15, [x1, x13]");                             // URL scheme byte
        emitter.instruction("orr w15, w15, #0x20");                             // fold an ASCII letter to lowercase
        emitter.instruction("cmp w9, w15");                                     // the same byte?
        emitter.instruction("b.ne __rt_suk_next");                              // no: another protocol
        emitter.instruction("add x13, x13, #1");                                // next byte
        emitter.instruction("b __rt_suk_cmp");                                  // keep comparing
        emitter.label("__rt_suk_next");
        emitter.instruction("add x12, x12, #1");                                // next wrapper slot
        emitter.instruction("b __rt_suk_slot");                                 // keep scanning the registrations
        emitter.label("__rt_suk_taken");
        emitter.instruction("mov x0, #0");                                      // the user wrapper reads this URL
        emitter.label("__rt_suk_builtin");
        emitter.instruction("ret");                                             // return the wrapper kind
    } else {
        emitter.label("__rt_suk_user_x86");
        elephc_memoir::buffers::stream_tables::USER_WRAPPERS.emit_address(emitter, "r10");
        emitter.instruction(&format!("lea r11, [r10 + {}]", USER_WRAPPER_SLOTS * 32)); // end of the wrapper table
        emitter.label("__rt_suk_slot_x86");
        emitter.instruction("cmp r10, r11");                                    // checked every wrapper slot?
        emitter.instruction("jae __rt_suk_builtin_x86");                        // no user wrapper: the built-in reads it
        emitter.instruction("cmp QWORD PTR [r10], 0");                          // an empty slot?
        emitter.instruction("je __rt_suk_next_x86");                            // yes: skip it
        emitter.instruction("cmp QWORD PTR [r10 + 8], rcx");                    // as long as the scheme?
        emitter.instruction("jne __rt_suk_next_x86");                           // no: another protocol
        emitter.instruction("push r12");                                        // borrow r12 for the protocol pointer
        emitter.instruction("push r13");                                        // and r13 for the byte index
        emitter.instruction("mov r12, QWORD PTR [r10]");                        // stored protocol pointer
        emitter.instruction("xor r13d, r13d");                                  // byte index
        emitter.label("__rt_suk_cmp_x86");
        emitter.instruction("cmp r13, rcx");                                    // compared the whole scheme?
        emitter.instruction("jae __rt_suk_taken_x86");                          // yes: a user wrapper owns it
        emitter.instruction("movzx r9d, BYTE PTR [r12 + r13]");                 // protocol byte
        emitter.instruction("or r9d, 0x20");                                    // fold an ASCII letter to lowercase
        emitter.instruction("push r9");                                         // keep the folded protocol byte
        emitter.instruction("movzx r9d, BYTE PTR [rax + r13]");                 // URL scheme byte
        emitter.instruction("or r9d, 0x20");                                    // fold an ASCII letter to lowercase
        emitter.instruction("cmp r9, QWORD PTR [rsp]");                         // the same byte?
        emitter.instruction("pop r9");                                          // drop the kept byte
        emitter.instruction("jne __rt_suk_mismatch_x86");                       // no: another protocol
        emitter.instruction("inc r13");                                         // next byte
        emitter.instruction("jmp __rt_suk_cmp_x86");                            // keep comparing
        emitter.label("__rt_suk_mismatch_x86");
        emitter.instruction("pop r13");                                         // restore r13
        emitter.instruction("pop r12");                                         // restore r12
        emitter.label("__rt_suk_next_x86");
        emitter.instruction("add r10, 32");                                     // next wrapper slot
        emitter.instruction("jmp __rt_suk_slot_x86");                           // keep scanning the registrations
        emitter.label("__rt_suk_taken_x86");
        emitter.instruction("pop r13");                                         // restore r13
        emitter.instruction("pop r12");                                         // restore r12
        emitter.instruction("xor r8d, r8d");                                    // the user wrapper reads this URL
        emitter.label("__rt_suk_builtin_x86");
        emitter.instruction("ret");                                             // return the wrapper kind
    }
}

/// Emits `__rt_stream_cast_type`: the class of the stream a compress wrapper casts, which is
/// the inner stream or, under `php://filter` layers, their final `resource=` stream (php's
/// filter stream is its resource with filters attached).
///
/// Input: AArch64 `x1`/`x2` = inner path, `x3` = its open flags; x86_64 `rax`/`rdx`, `rcx`.
/// Output: AArch64 `x0` (x86_64 `r8`) = 0 when php casts the stream, else the class of
/// `CAST_REFUSALS`; `x1`/`x2` (`rax`/`rdx`) = the stream's path. A `compress.bzip2://` stream
/// opened with `FLAG_MUST_SEEK` casts, since php casts its seekable copy.
fn emit_cast_type(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    emitter.blank();
    emitter.comment("--- runtime: stream_cast_type ---");
    emitter.label_global("__rt_stream_cast_type");
    if arm {
        emitter.instruction("stp x29, x30, [sp, #-32]!");                       // save frame pointer and return address
        emitter.instruction("mov x29, sp");                                     // establish the frame pointer
        emitter.instruction("str x3, [sp, #16]");                               // keep the open flags
        emitter.label("__rt_sct_peel");
        emitter.instruction("bl __rt_stream_url_kind");                         // x0 = wrapper kind, x1/x2 kept
        emitter.instruction("cmp x0, #3");                                      // a php://filter layer?
        emitter.instruction("b.ne __rt_sct_kind");                              // no: classify this stream
        emitter.instruction("mov x9, #12");                                     // candidate index of "/resource="
        emitter.label("__rt_sct_find");
        emitter.instruction("add x10, x9, #10");                                // end of a "/resource=" there
        emitter.instruction("cmp x10, x2");                                     // does it fit in the path?
        emitter.instruction("b.hi __rt_sct_plain");                             // no: the filter open throws first
        emitter.instruction("add x11, x1, x9");                                 // candidate address
        for (index, byte) in b"/resource=".iter().enumerate() {
            emitter.instruction(&format!("ldrb w12, [x11, #{index}]"));         // candidate byte
            emitter.instruction(&format!("cmp w12, #{byte}"));                  // matches "/resource="?
            emitter.instruction("b.ne __rt_sct_find_next");                     // no: try the next index
        }
        emitter.instruction("add x1, x1, x10");                                 // the layer's resource
        emitter.instruction("sub x2, x2, x10");                                 // its length
        emitter.instruction("b __rt_sct_peel");                                 // it may be a filter layer too
        emitter.label("__rt_sct_find_next");
        emitter.instruction("add x9, x9, #1");                                  // next candidate index
        emitter.instruction("b __rt_sct_find");                                 // keep searching
        emitter.label("__rt_sct_kind");
        emitter.instruction("cmp x0, #1");                                      // a zlib stream?
        emitter.instruction("b.eq __rt_sct_return");                            // class 1
        emitter.instruction("cmp x0, #2");                                      // a bzip2 stream?
        emitter.instruction("b.ne __rt_sct_named");                             // no: check the php:// names
        emitter.instruction("ldr x9, [sp, #16]");                               // reload the open flags
        emitter.instruction(&format!("tst x9, #{FLAG_MUST_SEEK}"));             // opened into php's seekable copy?
        emitter.instruction("b.ne __rt_sct_plain");                             // the copy casts
        emitter.instruction("b __rt_sct_return");                               // class 2
        emitter.label("__rt_sct_named");
        emitter.instruction("mov x0, #3");                                      // class 3: php://memory
        emitter.instruction("cmp x2, #12");                                     // exactly strlen("php://memory")?
        emitter.instruction("b.ne __rt_sct_not_memory");                        // no
        emit_ci_prefix_test(emitter, "x1", "x2", 0, "php://memory", "__rt_sct_not_memory");
        emitter.instruction("b __rt_sct_return");                               // php://memory
        emitter.label("__rt_sct_not_memory");
        emitter.instruction("mov x0, #4");                                      // class 4: php://input
        emitter.instruction("cmp x2, #11");                                     // exactly strlen("php://input")?
        emitter.instruction("b.ne __rt_sct_not_input");                         // no
        emit_ci_prefix_test(emitter, "x1", "x2", 0, "php://input", "__rt_sct_not_input");
        emitter.instruction("b __rt_sct_return");                               // php://input
        emitter.label("__rt_sct_not_input");
        emitter.instruction("mov x0, #5");                                      // class 5: php://output
        emitter.instruction("cmp x2, #12");                                     // exactly strlen("php://output")?
        emitter.instruction("b.ne __rt_sct_not_output");                        // no
        emit_ci_prefix_test(emitter, "x1", "x2", 0, "php://output", "__rt_sct_not_output");
        emitter.instruction("b __rt_sct_return");                               // php://output
        emitter.label("__rt_sct_not_output");
        emitter.instruction("mov x0, #6");                                      // class 6: a phar stream
        emit_ci_prefix_test(emitter, "x1", "x2", 0, "phar://", "__rt_sct_plain");
        emitter.instruction("b __rt_sct_return");                               // phar://
        emitter.label("__rt_sct_plain");
        emitter.instruction("mov x0, #0");                                      // php casts this stream
        emitter.label("__rt_sct_return");
        emitter.instruction("ldp x29, x30, [sp], #32");                         // restore frame pointer and return address
        emitter.instruction("ret");                                             // return the class and the stream
    } else {
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the frame pointer
        emitter.instruction("sub rsp, 16");                                     // one slot, keeping the stack 16-byte aligned
        emitter.instruction("mov QWORD PTR [rbp - 8], rcx");                    // keep the open flags
        emitter.label("__rt_sct_peel_x86");
        emitter.instruction("call __rt_stream_url_kind");                       // r8 = wrapper kind, rax/rdx kept
        emitter.instruction("cmp r8, 3");                                       // a php://filter layer?
        emitter.instruction("jne __rt_sct_kind_x86");                           // no: classify this stream
        emitter.instruction("mov r9, 12");                                      // candidate index of "/resource="
        emitter.label("__rt_sct_find_x86");
        emitter.instruction("lea r10, [r9 + 10]");                              // end of a "/resource=" there
        emitter.instruction("cmp r10, rdx");                                    // does it fit in the path?
        emitter.instruction("ja __rt_sct_plain_x86");                           // no: the filter open throws first
        for (index, byte) in b"/resource=".iter().enumerate() {
            emitter.instruction(&format!("cmp BYTE PTR [rax + r9 + {index}], {byte}")); // matches "/resource="?
            emitter.instruction("jne __rt_sct_find_next_x86");                  // no: try the next index
        }
        emitter.instruction("add rax, r10");                                    // the layer's resource
        emitter.instruction("sub rdx, r10");                                    // its length
        emitter.instruction("jmp __rt_sct_peel_x86");                           // it may be a filter layer too
        emitter.label("__rt_sct_find_next_x86");
        emitter.instruction("inc r9");                                          // next candidate index
        emitter.instruction("jmp __rt_sct_find_x86");                           // keep searching
        emitter.label("__rt_sct_kind_x86");
        emitter.instruction("cmp r8, 1");                                       // a zlib stream?
        emitter.instruction("je __rt_sct_return_x86");                          // class 1
        emitter.instruction("cmp r8, 2");                                       // a bzip2 stream?
        emitter.instruction("jne __rt_sct_named_x86");                          // no: check the php:// names
        emitter.instruction(&format!("test QWORD PTR [rbp - 8], {FLAG_MUST_SEEK}")); // opened into php's seekable copy?
        emitter.instruction("jnz __rt_sct_plain_x86");                          // the copy casts
        emitter.instruction("jmp __rt_sct_return_x86");                         // class 2
        emitter.label("__rt_sct_named_x86");
        emitter.instruction("mov r8d, 3");                                      // class 3: php://memory
        emitter.instruction("cmp rdx, 12");                                     // exactly strlen("php://memory")?
        emitter.instruction("jne __rt_sct_not_memory_x86");                     // no
        emit_ci_prefix_test(emitter, "rax", "rdx", 0, "php://memory", "__rt_sct_not_memory_x86");
        emitter.instruction("jmp __rt_sct_return_x86");                         // php://memory
        emitter.label("__rt_sct_not_memory_x86");
        emitter.instruction("mov r8d, 4");                                      // class 4: php://input
        emitter.instruction("cmp rdx, 11");                                     // exactly strlen("php://input")?
        emitter.instruction("jne __rt_sct_not_input_x86");                      // no
        emit_ci_prefix_test(emitter, "rax", "rdx", 0, "php://input", "__rt_sct_not_input_x86");
        emitter.instruction("jmp __rt_sct_return_x86");                         // php://input
        emitter.label("__rt_sct_not_input_x86");
        emitter.instruction("mov r8d, 5");                                      // class 5: php://output
        emitter.instruction("cmp rdx, 12");                                     // exactly strlen("php://output")?
        emitter.instruction("jne __rt_sct_not_output_x86");                     // no
        emit_ci_prefix_test(emitter, "rax", "rdx", 0, "php://output", "__rt_sct_not_output_x86");
        emitter.instruction("jmp __rt_sct_return_x86");                         // php://output
        emitter.label("__rt_sct_not_output_x86");
        emitter.instruction("mov r8d, 6");                                      // class 6: a phar stream
        emit_ci_prefix_test(emitter, "rax", "rdx", 0, "phar://", "__rt_sct_plain_x86");
        emitter.instruction("jmp __rt_sct_return_x86");                         // phar://
        emitter.label("__rt_sct_plain_x86");
        emitter.instruction("xor r8d, r8d");                                    // php casts this stream
        emitter.label("__rt_sct_return_x86");
        emitter.instruction("leave");                                           // release the frame and restore the caller frame pointer
        emitter.instruction("ret");                                             // return the class and the stream
    }
}

// Frame of `__rt_stream_url_contents`.
const C_URL: usize = 0;
const C_URL_LEN: usize = 8;
const C_FN: usize = 16;
const C_FN_LEN: usize = 24;
const C_FLAGS: usize = 32;
const C_KIND: usize = 40;
const C_INNER: usize = 48;
const C_INNER_LEN: usize = 56;
const C_DATA: usize = 64;
const C_DATA_LEN: usize = 72;
const C_RESULT: usize = 80;
const C_RESULT_LEN: usize = 88;
const C_SUB: usize = 96;
const C_TYPE: usize = 104;
const C_FRAME: usize = 128;

/// Emits the AArch64 `__rt_stream_url_contents`.
///
/// Input: `x1`/`x2` = URL, `x3`/`x4` = calling function name, `x5` = flags.
/// Output: `x1`/`x2` = owned decoded string, or `x1` = 0 after the open failed; `x0` = 0.
fn emit_url_contents_aarch64(emitter: &mut Emitter) {
    let record = C_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_url_contents ---");
    emitter.label_global("__rt_stream_url_contents");
    emitter.instruction(&format!("sub sp, sp, #{C_FRAME}"));                    // reserve the wrapper reader frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{record}]"));             // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{record}"));                    // establish the reader frame pointer
    emitter.instruction(&format!("stp x1, x2, [sp, #{C_URL}]"));                // save the URL
    emitter.instruction(&format!("stp x3, x4, [sp, #{C_FN}]"));                 // save the calling function name
    emitter.instruction(&format!("str x5, [sp, #{C_FLAGS}]"));                  // save the open flags
    emitter.instruction("bl __rt_stream_url_kind");                             // x0 = wrapper kind of the URL
    emitter.instruction(&format!("str x0, [sp, #{C_KIND}]"));                   // save the wrapper kind
    emitter.instruction("cmp x0, #3");                                          // php://filter?
    emitter.instruction("b.eq __rt_suc_filter");                                // the filter reader owns that grammar
    emitter.instruction("mov x9, #16");                                         // strlen("compress.zlib://")
    emitter.instruction("cmp x0, #1");                                          // compress.zlib://?
    emitter.instruction("b.eq __rt_suc_inner");                                 // strip the zlib prefix
    emitter.instruction("mov x9, #17");                                         // strlen("compress.bzip2://")
    emitter.instruction("cmp x0, #2");                                          // compress.bzip2://?
    emitter.instruction("b.ne __rt_suc_fail");                                  // not a wrapped URL: nothing to read

    emitter.label("__rt_suc_inner");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_URL}]"));                // reload the URL
    emitter.instruction("add x1, x1, x9");                                      // inner path starts after the wrapper prefix
    emitter.instruction("sub x2, x2, x9");                                      // inner path length
    emitter.instruction(&format!("stp x1, x2, [sp, #{C_INNER}]"));              // save the inner path
    emitter.instruction("cbnz x2, __rt_suc_inner_kind");                        // a path to open
    emitter.instruction(&format!("ldr x10, [sp, #{C_KIND}]"));                  // reload the wrapper kind
    emitter.instruction("cmp x10, #2");                                         // bzip2 with an empty path?
    emitter.instruction("b.eq __rt_suc_stdin");                                 // BZ2_bzopen("") reads standard input
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address before throwing
    emitter.instruction(&format!("add sp, sp, #{C_FRAME}"));                    // release the reader frame before the non-returning throw
    emit_throw_value_error_aarch64(emitter, "_stream_msg_path_empty", text_len("_stream_msg_path_empty"));

    emitter.label("__rt_suc_stdin");
    emitter.instruction(&format!("ldr x9, [sp, #{C_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x9, #{FLAG_OPEN_ONLY}"));                 // only opening the wrapper?
    emitter.instruction("b.ne __rt_suc_stdin_opened");                          // BZ2_bzopen("") reads nothing yet
    emitter.instruction("mov x0, #0");                                          // fd 0 = standard input
    emitter.instruction("bl __rt_stream_get_contents");                         // read standard input to its end
    emitter.instruction(&format!("stp x1, x2, [sp, #{C_DATA}]"));               // save the compressed bytes
    emitter.instruction("b __rt_suc_decode");                                   // decode them
    emitter.label("__rt_suc_stdin_opened");
    elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "x1");
    emitter.instruction("mov x2, #0");                                          // the open marker has no bytes
    emitter.instruction(&format!("stp x1, x2, [sp, #{C_DATA}]"));               // nothing was read
    emitter.instruction("b __rt_suc_decode");                                   // finish the open

    // -- php casts the stream under any php://filter layers to a descriptor --
    emitter.label("__rt_suc_inner_kind");
    abi::emit_symbol_address(emitter, "x10", INCLUDE_PHAR_WORD);
    emitter.instruction("str xzr, [x10]");                                      // no include-style open went through a phar entry yet
    emitter.instruction(&format!("ldr x9, [sp, #{C_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("mov x10, #{}", FLAG_MUST_SEEK | FLAG_INCLUDE)); // the flags the inner stream inherits
    emitter.instruction("and x9, x9, x10");                                     // bzip2 opens its inner stream with its own options
    emitter.instruction(&format!("ldr x10, [sp, #{C_KIND}]"));                  // reload the wrapper kind
    emitter.instruction("cmp x10, #1");                                         // compress.zlib://?
    emitter.instruction(&format!("orr x10, x9, #{FLAG_MUST_SEEK}"));            // zlib opens it with STREAM_MUST_SEEK
    emitter.instruction("csel x9, x10, x9, eq");                                // the inner stream's open flags
    emitter.instruction(&format!("str x9, [sp, #{C_SUB}]"));                    // save them
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_INNER}]"));              // inner path
    emitter.instruction("mov x3, x9");                                          // its open flags
    emitter.instruction("bl __rt_stream_cast_type");                            // x0 = cast class of the stream php casts
    emitter.instruction(&format!("str x0, [sp, #{C_TYPE}]"));                   // save the cast class
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_INNER}]"));              // inner path
    emitter.instruction("bl __rt_stream_url_kind");                             // x0 = wrapper kind of the inner path
    emitter.instruction("cmp x0, #3");                                          // an inner php://filter stream?
    emitter.instruction("b.ne __rt_suc_direct");                                // no: open the inner stream itself
    emitter.instruction(&format!("ldp x3, x4, [sp, #{C_FN}]"));                 // calling function name
    emitter.instruction(&format!("ldr x5, [sp, #{C_SUB}]"));                    // the inner stream's open flags
    emitter.instruction(&format!("orr x5, x5, #{}", FLAG_QUIET | FLAG_OPEN_ONLY)); // open it quietly, without reading
    emitter.instruction("bl __rt_php_filter_contents");                         // x0 = 1 when a filter was created
    emitter.instruction("cbz x1, __rt_suc_fail");                               // the resource did not open
    emitter.instruction(&format!("stp x1, x2, [sp, #{C_DATA}]"));               // keep what the open returned
    emitter.instruction("cbz x0, __rt_suc_cast");                               // no filter: the resource's own cast decides
    emitter.instruction("bl __rt_stream_opened_release");                       // close or free the opened resource
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(C_FN, C_FN_LEN),
        DiagPart::Text("_stream_diag_call_tail"), DiagPart::Text("_stream_diag_cast_filtered"),
    ]);
    emitter.instruction("b __rt_suc_fail");                                     // php cannot cast a filtered stream

    // -- any other inner stream: one php will not cast is only opened --
    emitter.label("__rt_suc_direct");
    emitter.instruction(&format!("ldr x9, [sp, #{C_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("and x9, x9, #{FLAG_OPEN_ONLY}"));             // an open-only caller reads nothing
    emitter.instruction(&format!("ldr x5, [sp, #{C_SUB}]"));                    // the inner stream's open flags
    emitter.instruction("orr x5, x5, x9");                                      // with that bit
    emitter.instruction(&format!("orr x10, x5, #{FLAG_OPEN_ONLY}"));            // the open-only flags
    emitter.instruction(&format!("ldr x9, [sp, #{C_TYPE}]"));                   // the cast class
    emitter.instruction("cmp x9, #0");                                          // does php cast this stream?
    emitter.instruction("csel x5, x10, x5, ne");                                // no: open it without reading
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_INNER}]"));              // inner path
    emitter.instruction(&format!("ldp x3, x4, [sp, #{C_FN}]"));                 // calling function name
    emitter.instruction("bl __rt_stream_inner_read");                           // open the inner stream quietly
    emitter.instruction("cbz x1, __rt_suc_fail");                               // the inner stream did not open
    emitter.instruction(&format!("stp x1, x2, [sp, #{C_DATA}]"));               // save what the open returned

    // -- the cast: a class php refuses warns, then the wrapper fails --
    emitter.label("__rt_suc_cast");
    emitter.instruction(&format!("ldr x9, [sp, #{C_TYPE}]"));                   // the cast class
    emitter.instruction("cbnz x9, __rt_suc_refused");                           // php refuses to cast this stream
    abi::emit_load_symbol_to_reg(emitter, "x9", INCLUDE_PHAR_WORD, 0);          // did the include-style open read a phar entry?
    emitter.instruction("cbz x9, __rt_suc_castable");                           // no: php casts this stream
    emitter.instruction(&format!("mov x9, #{CAST_PHAR}"));                      // a phar include_path entry is a phar stream
    emitter.instruction(&format!("str x9, [sp, #{C_TYPE}]"));                   // name it in the warning
    emitter.label("__rt_suc_refused");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_DATA}]"));               // the opened stream is not needed
    emitter.instruction("bl __rt_stream_opened_release");                       // close or free it unread
    emitter.instruction(&format!("ldr x9, [sp, #{C_TYPE}]"));                   // reload the cast class
    for (class, _) in CAST_REFUSALS {
        emitter.instruction(&format!("cmp x9, #{class}"));                      // this refused class?
        emitter.instruction(&format!("b.eq __rt_suc_refuse_{class}"));          // name it in the warning
    }
    emitter.instruction("b __rt_suc_fail");                                     // every class is named above
    for (class, text) in CAST_REFUSALS {
        emitter.label(&format!("__rt_suc_refuse_{class}"));
        emit_diag(emitter, &[
            DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(C_FN, C_FN_LEN),
            DiagPart::Text("_stream_diag_call_tail"), DiagPart::Text(text),
        ]);
        emitter.instruction("b __rt_suc_fail");                                 // the wrapper does not open
    }

    // -- a castable stream the filter probe only opened is read from the descriptor it opened --
    emitter.label("__rt_suc_castable");
    emitter.instruction(&format!("ldr x9, [sp, #{C_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x9, #{FLAG_OPEN_ONLY}"));                 // only opening the wrapper?
    emitter.instruction("b.ne __rt_suc_decode");                                // then nothing is read
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_DATA}]"));               // what the open returned
    emitter.instruction("bl __rt_stream_opened_take");                          // x1/x2 = its bytes; an open descriptor is read and closed
    emitter.instruction(&format!("stp x1, x2, [sp, #{C_DATA}]"));               // save the compressed bytes
    emitter.instruction("cbz x1, __rt_suc_fail");                               // nothing was open to read

    // -- decode the inner bytes; a program without the library cannot open the wrapper --
    emitter.label("__rt_suc_decode");
    emitter.instruction(&format!("ldr x10, [sp, #{C_KIND}]"));                  // reload the wrapper kind
    emitter.instruction("cmp x10, #1");                                         // compress.zlib://?
    emitter.instruction("b.ne __rt_suc_decode_bzip2");                          // no: bzip2
    abi::emit_symbol_address(emitter, "x9", "_zlib_inflate_init2_fn");
    emitter.instruction("ldr x9, [x9]");                                        // was libz published?
    emitter.instruction("cbz x9, __rt_suc_release_fail");                       // no decoder in this program
    emitter.instruction(&format!("ldr x9, [sp, #{C_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x9, #{FLAG_OPEN_ONLY}"));                 // only opening the wrapper?
    emitter.instruction("b.ne __rt_suc_opened");                                // gzdopen() reads nothing yet
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_DATA}]"));               // compressed bytes
    emitter.instruction("mov x3, #0");                                          // gzread mode
    emitter.instruction("bl __rt_stream_inflate");                              // x1/x2 = decoded bytes
    emitter.instruction("b __rt_suc_decoded");                                  // release the input and return
    emitter.label("__rt_suc_decode_bzip2");
    abi::emit_symbol_address(emitter, "x9", "_bz2_decompress_init_fn");
    emitter.instruction("ldr x9, [x9]");                                        // was libbz2 published?
    emitter.instruction("cbz x9, __rt_suc_release_fail");                       // no decoder in this program
    emitter.instruction(&format!("ldr x9, [sp, #{C_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x9, #{FLAG_OPEN_ONLY}"));                 // only opening the wrapper?
    emitter.instruction("b.ne __rt_suc_opened");                                // BZ2_bzdopen() reads nothing yet
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_DATA}]"));               // compressed bytes
    emitter.instruction("mov x3, #0");                                          // BZ2_bzread mode
    emitter.instruction("bl __rt_stream_bunzip");                               // x1/x2 = decoded bytes
    emitter.label("__rt_suc_decoded");
    emitter.instruction(&format!("stp x1, x2, [sp, #{C_RESULT}]"));             // save the decoded string
    emitter.instruction(&format!("ldr x0, [sp, #{C_DATA}]"));                   // compressed bytes are no longer needed
    elephc_memoir::buffers::owned_bytes::emit_release_safe(emitter, "x0");                              // release them
    emitter.instruction("mov x0, #0");                                          // no cast failure to report
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_RESULT}]"));             // return the decoded string
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{C_FRAME}"));                    // release the reader frame
    emitter.instruction("ret");                                                 // return the decoded string

    emitter.label("__rt_suc_opened");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_DATA}]"));               // whatever the inner open returned
    emitter.instruction("bl __rt_stream_opened_release");                       // close or free it
    emitter.instruction("mov x0, #0");                                          // no filter to report
    elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "x1");
    emitter.instruction("mov x2, #0");                                          // the open marker has no bytes
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{C_FRAME}"));                    // release the reader frame
    emitter.instruction("ret");                                                 // the wrapper opened

    emitter.label("__rt_suc_release_fail");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_DATA}]"));               // the inner stream is not needed
    emitter.instruction("bl __rt_stream_opened_release");                       // close or free it
    emitter.label("__rt_suc_fail");
    emitter.instruction(&format!("ldr x9, [sp, #{C_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("and x9, x9, #{FLAG_QUIET}"));                 // keep the quiet bit
    emitter.instruction("cbnz x9, __rt_suc_fail_quiet");                        // an inner open fails silently
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(C_FN, C_FN_LEN),
        DiagPart::Text("_stream_diag_open_paren"), DiagPart::Url(C_URL, C_URL_LEN),
        DiagPart::Text("_stream_diag_open_failed"),
    ]);
    emitter.label("__rt_suc_fail_quiet");
    emitter.instruction("mov x0, #0");                                          // no cast failure to report
    emitter.instruction("mov x1, #0");                                          // null string pointer = PHP false
    emitter.instruction("mov x2, #0");                                          // zero failure length
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{C_FRAME}"));                    // release the reader frame
    emitter.instruction("ret");                                                 // return the failure

    emitter.label("__rt_suc_filter");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{C_URL}]"));                // php://filter URL
    emitter.instruction(&format!("ldp x3, x4, [sp, #{C_FN}]"));                 // calling function name
    emitter.instruction(&format!("ldr x5, [sp, #{C_FLAGS}]"));                  // open flags
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{C_FRAME}"));                    // release the reader frame
    emitter.instruction("b __rt_php_filter_contents");                          // tail-call the php://filter reader
}

/// Emits the x86_64 `__rt_stream_url_contents`, with the AArch64 frame layout at `rsp`.
///
/// Input: `rax`/`rdx` = URL, `rdi`/`rsi` = calling function name, `rcx` = flags.
/// Output: `rax`/`rdx` = owned decoded string, or `rax` = 0 after the open failed; `rcx` = 0.
fn emit_url_contents_x86_64(emitter: &mut Emitter) {
    let locals = C_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_url_contents ---");
    emitter.label_global("__rt_stream_url_contents");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the reader frame pointer
    emitter.instruction(&format!("sub rsp, {locals}"));                         // reserve the wrapper reader frame, 16-byte aligned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_URL}], rax"));        // save the URL pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_URL_LEN}], rdx"));    // save the URL length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_FN}], rdi"));         // save the calling function name pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_FN_LEN}], rsi"));     // save the calling function name length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_FLAGS}], rcx"));      // save the open flags
    emitter.instruction("call __rt_stream_url_kind");                           // r8 = wrapper kind of the URL
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_KIND}], r8"));        // save the wrapper kind
    emitter.instruction("cmp r8, 3");                                           // php://filter?
    emitter.instruction("je __rt_suc_filter_x86");                              // the filter reader owns that grammar
    emitter.instruction("mov r9, 16");                                          // strlen("compress.zlib://")
    emitter.instruction("cmp r8, 1");                                           // compress.zlib://?
    emitter.instruction("je __rt_suc_inner_x86");                               // strip the zlib prefix
    emitter.instruction("mov r9, 17");                                          // strlen("compress.bzip2://")
    emitter.instruction("cmp r8, 2");                                           // compress.bzip2://?
    emitter.instruction("jne __rt_suc_fail_x86");                               // not a wrapped URL: nothing to read

    emitter.label("__rt_suc_inner_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_URL}]"));        // reload the URL pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_URL_LEN}]"));    // reload the URL length
    emitter.instruction("add rax, r9");                                         // inner path starts after the wrapper prefix
    emitter.instruction("sub rdx, r9");                                         // inner path length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_INNER}], rax"));      // save the inner path pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_INNER_LEN}], rdx"));  // save the inner path length
    emitter.instruction("test rdx, rdx");                                       // an empty inner path?
    emitter.instruction("jnz __rt_suc_inner_kind_x86");                         // a path to open
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {C_KIND}], 2"));         // bzip2 with an empty path?
    emitter.instruction("je __rt_suc_stdin_x86");                               // BZ2_bzopen("") reads standard input
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the reader frame before the non-returning throw
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before throwing
    emit_throw_value_error_x86_64(emitter, "_stream_msg_path_empty", text_len("_stream_msg_path_empty"));

    emitter.label("__rt_suc_stdin_x86");
    emitter.instruction(&format!("test QWORD PTR [rsp + {C_FLAGS}], {FLAG_OPEN_ONLY}")); // only opening the wrapper?
    emitter.instruction("jnz __rt_suc_stdin_opened_x86");                       // BZ2_bzopen("") reads nothing yet
    emitter.instruction("xor edi, edi");                                        // fd 0 = standard input
    emitter.instruction("call __rt_stream_get_contents");                       // read standard input to its end
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA}], rax"));       // save the compressed bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA_LEN}], rdx"));   // save their length
    emitter.instruction("jmp __rt_suc_decode_x86");                             // decode them
    emitter.label("__rt_suc_stdin_opened_x86");
    elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "rax");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA}], rax"));       // nothing was read
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA_LEN}], 0"));     // the open marker has no bytes
    emitter.instruction("jmp __rt_suc_decode_x86");                             // finish the open

    // -- php casts the stream under any php://filter layers to a descriptor --
    emitter.label("__rt_suc_inner_kind_x86");
    abi::emit_symbol_address(emitter, "r10", INCLUDE_PHAR_WORD);
    emitter.instruction("mov QWORD PTR [r10], 0");                              // no include-style open went through a phar entry yet
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {C_FLAGS}]"));      // reload the open flags
    emitter.instruction(&format!("and ecx, {}", FLAG_MUST_SEEK | FLAG_INCLUDE)); // bzip2 opens its inner stream with its own options
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {C_KIND}], 1"));         // compress.zlib://?
    emitter.instruction("jne __rt_suc_sub_x86");                                // no: keep them
    emitter.instruction(&format!("or ecx, {FLAG_MUST_SEEK}"));                  // zlib opens it with STREAM_MUST_SEEK
    emitter.label("__rt_suc_sub_x86");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_SUB}], rcx"));        // save the inner stream's open flags
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_INNER}]"));      // inner path pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_INNER_LEN}]"));  // inner path length
    emitter.instruction("call __rt_stream_cast_type");                          // r8 = cast class of the stream php casts
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_TYPE}], r8"));        // save the cast class
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_INNER}]"));      // inner path pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_INNER_LEN}]"));  // inner path length
    emitter.instruction("call __rt_stream_url_kind");                           // r8 = wrapper kind of the inner path
    emitter.instruction("cmp r8, 3");                                           // an inner php://filter stream?
    emitter.instruction("jne __rt_suc_direct_x86");                             // no: open the inner stream itself
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {C_FN}]"));         // calling function name pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {C_FN_LEN}]"));     // calling function name length
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {C_SUB}]"));        // the inner stream's open flags
    emitter.instruction(&format!("or ecx, {}", FLAG_QUIET | FLAG_OPEN_ONLY));   // open it quietly, without reading
    emitter.instruction("call __rt_php_filter_contents");                       // rcx = 1 when a filter was created
    emitter.instruction("test rax, rax");                                       // did the resource open?
    emitter.instruction("jz __rt_suc_fail_x86");                                // no: the wrapper does not open
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA}], rax"));       // keep what the open returned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA_LEN}], rdx"));   // and its length
    emitter.instruction("test rcx, rcx");                                       // was a filter created?
    emitter.instruction("jz __rt_suc_cast_x86");                                // no: the resource's own cast decides
    emitter.instruction("call __rt_stream_opened_release");                     // close or free the opened resource
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(C_FN, C_FN_LEN),
        DiagPart::Text("_stream_diag_call_tail"), DiagPart::Text("_stream_diag_cast_filtered"),
    ]);
    emitter.instruction("jmp __rt_suc_fail_x86");                               // php cannot cast a filtered stream

    // -- any other inner stream: one php will not cast is only opened --
    emitter.label("__rt_suc_direct_x86");
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {C_FLAGS}]"));      // reload the open flags
    emitter.instruction(&format!("and ecx, {FLAG_OPEN_ONLY}"));                 // an open-only caller reads nothing
    emitter.instruction(&format!("or rcx, QWORD PTR [rsp + {C_SUB}]"));         // with the inner stream's open flags
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {C_TYPE}], 0"));         // does php cast this stream?
    emitter.instruction("je __rt_suc_direct_open_x86");                         // yes: read it as asked
    emitter.instruction(&format!("or ecx, {FLAG_OPEN_ONLY}"));                  // no: open it without reading
    emitter.label("__rt_suc_direct_open_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_INNER}]"));      // inner path pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_INNER_LEN}]"));  // inner path length
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {C_FN}]"));         // calling function name pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {C_FN_LEN}]"));     // calling function name length
    emitter.instruction("call __rt_stream_inner_read");                         // open the inner stream quietly
    emitter.instruction("test rax, rax");                                       // did the inner stream open?
    emitter.instruction("jz __rt_suc_fail_x86");                                // no: the wrapper does not open
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA}], rax"));       // save what the open returned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA_LEN}], rdx"));   // and its length

    // -- the cast: a class php refuses warns, then the wrapper fails --
    emitter.label("__rt_suc_cast_x86");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {C_TYPE}], 0"));         // does php cast this stream?
    emitter.instruction("jne __rt_suc_refused_x86");                            // no: it warns
    abi::emit_load_symbol_to_reg(emitter, "r9", INCLUDE_PHAR_WORD, 0);          // did the include-style open read a phar entry?
    emitter.instruction("test r9, r9");                                         // a phar include_path entry is a phar stream
    emitter.instruction("jz __rt_suc_castable_x86");                            // no: php casts this stream
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_TYPE}], {CAST_PHAR}")); // name the phar stream in the warning
    emitter.label("__rt_suc_refused_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_DATA}]"));       // the opened stream is not needed
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_DATA_LEN}]"));   // with its length or descriptor
    emitter.instruction("call __rt_stream_opened_release");                     // close or free it unread
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {C_TYPE}]"));        // reload the cast class
    for (class, _) in CAST_REFUSALS {
        emitter.instruction(&format!("cmp r9, {class}"));                       // this refused class?
        emitter.instruction(&format!("je __rt_suc_refuse_{class}_x86"));        // name it in the warning
    }
    emitter.instruction("jmp __rt_suc_fail_x86");                               // every class is named above
    for (class, text) in CAST_REFUSALS {
        emitter.label(&format!("__rt_suc_refuse_{class}_x86"));
        emit_diag(emitter, &[
            DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(C_FN, C_FN_LEN),
            DiagPart::Text("_stream_diag_call_tail"), DiagPart::Text(text),
        ]);
        emitter.instruction("jmp __rt_suc_fail_x86");                           // the wrapper does not open
    }

    // -- a castable stream the filter probe only opened is read from the descriptor it opened --
    emitter.label("__rt_suc_castable_x86");
    emitter.instruction(&format!("test QWORD PTR [rsp + {C_FLAGS}], {FLAG_OPEN_ONLY}")); // only opening the wrapper?
    emitter.instruction("jnz __rt_suc_decode_x86");                             // then nothing is read
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_DATA}]"));       // what the open returned
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_DATA_LEN}]"));   // with its length or descriptor
    emitter.instruction("call __rt_stream_opened_take");                        // rax/rdx = its bytes; an open descriptor is read and closed
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA}], rax"));       // save the compressed bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_DATA_LEN}], rdx"));   // save their length
    emitter.instruction("test rax, rax");                                       // was anything open to read?
    emitter.instruction("jz __rt_suc_fail_x86");                                // no: the wrapper does not open

    // -- decode the inner bytes; a program without the library cannot open the wrapper --
    emitter.label("__rt_suc_decode_x86");
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {C_KIND}], 1"));         // compress.zlib://?
    emitter.instruction("jne __rt_suc_decode_bzip2_x86");                       // no: bzip2
    abi::emit_load_symbol_to_reg(emitter, "r11", "_zlib_inflate_init2_fn", 0);
    emitter.instruction("test r11, r11");                                       // was libz published?
    emitter.instruction("jz __rt_suc_release_fail_x86");                        // no decoder in this program
    emitter.instruction(&format!("test QWORD PTR [rsp + {C_FLAGS}], {FLAG_OPEN_ONLY}")); // only opening the wrapper?
    emitter.instruction("jnz __rt_suc_opened_x86");                             // gzdopen() reads nothing yet
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_DATA}]"));       // compressed bytes
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_DATA_LEN}]"));   // compressed length
    emitter.instruction("xor ecx, ecx");                                        // gzread mode
    emitter.instruction("call __rt_stream_inflate");                            // rax/rdx = decoded bytes
    emitter.instruction("jmp __rt_suc_decoded_x86");                            // release the input and return
    emitter.label("__rt_suc_decode_bzip2_x86");
    abi::emit_load_symbol_to_reg(emitter, "r11", "_bz2_decompress_init_fn", 0);
    emitter.instruction("test r11, r11");                                       // was libbz2 published?
    emitter.instruction("jz __rt_suc_release_fail_x86");                        // no decoder in this program
    emitter.instruction(&format!("test QWORD PTR [rsp + {C_FLAGS}], {FLAG_OPEN_ONLY}")); // only opening the wrapper?
    emitter.instruction("jnz __rt_suc_opened_x86");                             // BZ2_bzdopen() reads nothing yet
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_DATA}]"));       // compressed bytes
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_DATA_LEN}]"));   // compressed length
    emitter.instruction("xor ecx, ecx");                                        // BZ2_bzread mode
    emitter.instruction("call __rt_stream_bunzip");                             // rax/rdx = decoded bytes
    emitter.label("__rt_suc_decoded_x86");
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_RESULT}], rax"));     // save the decoded string pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {C_RESULT_LEN}], rdx")); // save the decoded string length
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_DATA}]"));       // compressed bytes are no longer needed
    elephc_memoir::buffers::owned_bytes::emit_release_safe(emitter, "rax");                            // release them
    emitter.instruction("xor ecx, ecx");                                        // no cast failure to report
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_RESULT}]"));     // return the decoded string pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_RESULT_LEN}]")); // return the decoded string length
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the reader frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the decoded string

    emitter.label("__rt_suc_opened_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_DATA}]"));       // whatever the inner open returned
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_DATA_LEN}]"));   // with its length or descriptor
    emitter.instruction("call __rt_stream_opened_release");                     // close or free it
    emitter.instruction("xor ecx, ecx");                                        // no filter to report
    elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "rax");
    emitter.instruction("xor edx, edx");                                        // the open marker has no bytes
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the reader frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // the wrapper opened

    emitter.label("__rt_suc_release_fail_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_DATA}]"));       // the inner stream is not needed
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_DATA_LEN}]"));   // with its length or descriptor
    emitter.instruction("call __rt_stream_opened_release");                     // close or free it
    emitter.label("__rt_suc_fail_x86");
    emitter.instruction(&format!("test QWORD PTR [rsp + {C_FLAGS}], {FLAG_QUIET}")); // an inner open?
    emitter.instruction("jnz __rt_suc_fail_quiet_x86");                         // an inner open fails silently
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(C_FN, C_FN_LEN),
        DiagPart::Text("_stream_diag_open_paren"), DiagPart::Url(C_URL, C_URL_LEN),
        DiagPart::Text("_stream_diag_open_failed"),
    ]);
    emitter.label("__rt_suc_fail_quiet_x86");
    emitter.instruction("xor ecx, ecx");                                        // no cast failure to report
    emitter.instruction("xor eax, eax");                                        // null string pointer = PHP false
    emitter.instruction("xor edx, edx");                                        // zero failure length
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the reader frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the failure

    emitter.label("__rt_suc_filter_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {C_URL}]"));        // php://filter URL pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {C_URL_LEN}]"));    // php://filter URL length
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {C_FN}]"));         // calling function name pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {C_FN_LEN}]"));     // calling function name length
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {C_FLAGS}]"));      // open flags
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the reader frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_php_filter_contents");                        // tail-call the php://filter reader
}

// Frame of `__rt_stream_inner_read`.
const I_PATH: usize = 0;
const I_PATH_LEN: usize = 8;
const I_FN: usize = 16;
const I_FN_LEN: usize = 24;
const I_FLAGS: usize = 32;
/// The out record of `__rt_stream_include_open`: descriptor, size, wrapper.
const I_OUT: usize = 40;
/// `_include_open_phar` as this reader's own open left it: 0 unless its include-style open
/// read a `phar://` `include_path` entry, or a nested `php://filter`'s resource did. Every
/// return writes it back, because a reader below (a user wrapper's `stream_open`, say) may run
/// PHP code that opens other streams.
const I_PHAR: usize = 64;
/// The wrapper kind of a nested wrapper path: a nested `php://filter` passes on its
/// resource's answer, which it restores before returning.
const I_KIND: usize = 72;
const I_FRAME: usize = 96;

/// Emits the AArch64 `__rt_stream_inner_read`: `x1`/`x2` = inner path, `x3`/`x4` = calling
/// function name, `x5` = `FLAG_OPEN_ONLY` / `FLAG_MUST_SEEK`; returns `x1`/`x2` = bytes (or the
/// `_stream_opened` marker) or `x1` = 0, without an open-failure warning for wrapped URLs,
/// `php://memory`/`php://temp`, `file://` and plain paths. `x0` = 1 when an open-only
/// `php://filter` resource created a filter, else 0. Under `FLAG_INCLUDE` a path that is no
/// wrapper of this layer opens as an include opens it first (`__rt_stream_include_open`), and
/// only a wrapper with an opener of its own goes on to the readers below, but for `phar://`,
/// whose entry reads there through `__rt_phar_read_entry` (php's phar wrapper matches its
/// scheme in any letter case, the readers below only in lowercase: #2919). On return
/// `_include_open_phar` holds this open's own answer (`I_PHAR`), whatever PHP code the read ran.
fn emit_inner_read_aarch64(emitter: &mut Emitter) {
    let record = I_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_inner_read ---");
    emitter.label_global("__rt_stream_inner_read");
    emitter.instruction(&format!("sub sp, sp, #{I_FRAME}"));                    // reserve the inner reader frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{record}]"));             // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{record}"));                    // establish the inner reader frame pointer
    emitter.instruction(&format!("stp x1, x2, [sp, #{I_PATH}]"));               // save the inner path
    emitter.instruction(&format!("stp x3, x4, [sp, #{I_FN}]"));                 // save the calling function name
    emitter.instruction(&format!("str x5, [sp, #{I_FLAGS}]"));                  // save the open flags
    emitter.instruction(&format!("str xzr, [sp, #{I_PHAR}]"));                  // not a phar include_path entry unless the include-style open says so
    emitter.instruction("bl __rt_stream_url_kind");                             // x0 = wrapper kind of the inner path
    emitter.instruction("cbz x0, __rt_sir_other");                              // not a wrapper of this layer
    emitter.instruction(&format!("str x0, [sp, #{I_KIND}]"));                   // keep the nested wrapper kind
    emitter.instruction(&format!("ldr x5, [sp, #{I_FLAGS}]"));                  // the open flags pass on
    emitter.instruction("cmp x0, #2");                                          // a nested bzip2 stream?
    emitter.instruction("b.ne __rt_sir_nested");                                // no
    emitter.instruction(&format!("tst x5, #{FLAG_MUST_SEEK}"));                 // opened with STREAM_MUST_SEEK?
    emitter.instruction("b.eq __rt_sir_nested");                                // no
    emitter.instruction(&format!("mov x9, #{FLAG_OPEN_ONLY}"));                 // php copies it into a seekable stream
    emitter.instruction("bic x5, x5, x9");                                      // so it is read whole
    emitter.label("__rt_sir_nested");
    emitter.instruction(&format!("orr x5, x5, #{FLAG_QUIET}"));                 // an inner open fails silently
    emitter.instruction(&format!("ldp x1, x2, [sp, #{I_PATH}]"));               // inner URL
    emitter.instruction(&format!("ldp x3, x4, [sp, #{I_FN}]"));                 // calling function name
    emitter.instruction("bl __rt_stream_url_contents");                         // read the nested wrapper
    emitter.instruction(&format!("ldr x9, [sp, #{I_KIND}]"));                   // the nested wrapper kind
    emitter.instruction("cmp x9, #3");                                          // a nested php://filter stream?
    emitter.instruction("b.ne __rt_sir_return_kept");                           // no: a compress stream is no phar stream
    abi::emit_load_symbol_to_reg(emitter, "x9", INCLUDE_PHAR_WORD, 0);          // whether its resource is a phar stream
    emitter.instruction(&format!("str x9, [sp, #{I_PHAR}]"));                   // it is this stream's answer too
    emitter.instruction("b __rt_sir_return_kept");                              // return its bytes and filter flag

    emitter.label("__rt_sir_other");
    emitter.instruction(&format!("ldr x9, [sp, #{I_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x9, #{FLAG_INCLUDE}"));                   // opened as an include opens it?
    emitter.instruction("b.eq __rt_sir_any");                                   // no: every reader below may open it
    emitter.instruction(&format!("ldp x0, x1, [sp, #{I_PATH}]"));               // the inner path
    emitter.instruction(&format!("ldp x2, x3, [sp, #{I_FN}]"));                 // calling function name
    emitter.instruction("mov x4, #0");                                          // php's inner open reports nothing
    emitter.instruction(&format!("add x5, sp, #{I_OUT}"));                      // the out record
    emitter.instruction(&format!("bl {INCLUDE_OPEN}"));                         // x0 = what the include-style open did
    abi::emit_load_symbol_to_reg(emitter, "x9", INCLUDE_PHAR_WORD, 0);          // did it read a phar include_path entry?
    emitter.instruction(&format!("str x9, [sp, #{I_PHAR}]"));                   // keep its answer for the return
    emitter.instruction("cbz x0, __rt_sir_fail");                               // refused, or nothing to open
    emitter.instruction(&format!("cmp x0, #{INCLUDE_WRAPPER}"));                // a wrapper with its own opener?
    emitter.instruction("b.ne __rt_sir_descriptor");                            // no: a regular file opened
    emitter.instruction(&format!("ldr x9, [sp, #{}]", I_OUT + 16));             // the wrapper the name selected
    emitter.instruction(&format!("cmp x9, #{W_PHAR}"));                         // php's phar wrapper?
    emitter.instruction("b.ne __rt_sir_any");                                   // no: its reader below opens it
    // -- the phar wrapper matched the scheme in any letter case: read its entry here --
    emitter.instruction(&format!("ldp x0, x1, [sp, #{I_PATH}]"));               // the inner phar URL
    emitter.instruction("bl __rt_phar_read_entry");                             // x0 = the entry's descriptor, or -1
    emitter.instruction("cmp x0, #0");                                          // did the entry read?
    emitter.instruction("b.lt __rt_sir_fail");                                  // no: the inner stream does not open
    emitter.instruction(&format!("str x0, [sp, #{I_OUT}]"));                    // keep it as the opened descriptor
    emitter.label("__rt_sir_descriptor");
    emitter.instruction(&format!("ldr x0, [sp, #{I_OUT}]"));                    // the regular file's descriptor
    emit_fd_state_reset(emitter, "x0");
    elephc_memoir::buffers::stream_opened::emit_encode_fd(emitter, "x0", "x2");
    elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "x1");
    emitter.instruction(&format!("ldr x9, [sp, #{I_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("mov x10, #{}", FLAG_OPEN_ONLY | FLAG_KEEP_OPEN)); // the flags that keep a file unread
    emitter.instruction("tst x9, x10");                                         // only opening it?
    emitter.instruction("b.ne __rt_sir_return");                                // yes: return the open marker
    emitter.instruction("bl __rt_stream_opened_take");                          // read it to its end and close it
    emitter.instruction("b __rt_sir_return");                                   // return its bytes
    emitter.label("__rt_sir_any");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{I_PATH}]"));               // reload the inner path
    emitter.instruction("bl __rt_stream_builtin_scheme");                       // x0 = 0 when a user wrapper owns the scheme
    emitter.instruction("cbz x0, __rt_sir_scheme");                             // yes: it reads the resource, as in php
    emitter.instruction("cmp x2, #12");                                         // exactly strlen("php://memory")?
    emitter.instruction("b.ne __rt_sir_not_memory");                            // no: try php://temp
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "php://memory", "__rt_sir_not_memory");
    emitter.instruction("b __rt_sir_empty");                                    // a fresh memory stream is empty
    emitter.label("__rt_sir_not_memory");
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "php://temp", "__rt_sir_not_temp");
    emitter.instruction("b __rt_sir_empty");                                    // a fresh temp stream is empty
    emitter.label("__rt_sir_not_temp");
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "data:", "__rt_sir_not_data");
    emitter.instruction("bl __rt_stream_data_url");                             // decode the data: URL
    emitter.instruction("b __rt_sir_return");                                   // return its payload
    emitter.label("__rt_sir_not_data");
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "php://", "__rt_sir_not_php");
    emitter.instruction(&format!("ldp x3, x4, [sp, #{I_FN}]"));                 // calling function name
    emitter.instruction(&format!("ldr x5, [sp, #{I_FLAGS}]"));                  // the open flags
    emitter.instruction("bl __rt_stream_php_inner");                            // read the php:// stream
    emitter.instruction("b __rt_sir_return");                                   // return its bytes
    emitter.label("__rt_sir_not_php");
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "file://localhost/", "__rt_sir_not_localhost");
    emitter.instruction("add x1, x1, #16");                                     // keep the path from its leading slash
    emitter.instruction("sub x2, x2, #16");                                     // local path length
    emitter.instruction("b __rt_sir_plain");                                    // read the local file
    emitter.label("__rt_sir_not_localhost");
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "file://", "__rt_sir_scan");
    emitter.instruction("add x1, x1, #7");                                      // path after "file://"
    emitter.instruction("sub x2, x2, #7");                                      // local path length
    emitter.instruction("cbz x2, __rt_sir_fail");                               // no path to open
    emitter.instruction("ldrb w9, [x1]");                                       // first path byte
    emitter.instruction("cmp w9, #0x2f");                                       // an absolute path?
    emitter.instruction("b.ne __rt_sir_fail");                                  // php refuses a remote host
    emitter.instruction("b __rt_sir_plain");                                    // read the local file

    // -- a path without "://" is a plain file; another scheme keeps its own reader --
    emitter.label("__rt_sir_scan");
    emitter.instruction("mov x9, #0");                                          // scan index
    emitter.label("__rt_sir_scan_loop");
    emitter.instruction("add x10, x9, #3");                                     // end of a "://" at the scan index
    emitter.instruction("cmp x10, x2");                                         // does it fit in the path?
    emitter.instruction("b.hi __rt_sir_plain");                                 // no scheme separator: a plain file
    emitter.instruction("add x11, x1, x9");                                     // candidate separator address
    emitter.instruction("ldrb w12, [x11]");                                     // candidate ':'
    emitter.instruction("cmp w12, #0x3a");                                      // ':'?
    emitter.instruction("b.ne __rt_sir_scan_next");                             // no: keep scanning
    emitter.instruction("ldrb w12, [x11, #1]");                                 // candidate first '/'
    emitter.instruction("cmp w12, #0x2f");                                      // '/'?
    emitter.instruction("b.ne __rt_sir_scan_next");                             // no: keep scanning
    emitter.instruction("ldrb w12, [x11, #2]");                                 // candidate second '/'
    emitter.instruction("cmp w12, #0x2f");                                      // '/'?
    emitter.instruction("b.eq __rt_sir_scheme");                                // a scheme: use the URL reader
    emitter.label("__rt_sir_scan_next");
    emitter.instruction("add x9, x9, #1");                                      // advance the scan index
    emitter.instruction("b __rt_sir_scan_loop");                                // keep scanning
    emitter.label("__rt_sir_scheme");
    emitter.instruction("bl __rt_file_get_contents_maybe_url");                 // read through the scheme's own reader
    emitter.instruction("b __rt_sir_return");                                   // return its bytes
    emitter.label("__rt_sir_plain");
    emitter.instruction(&format!("ldr x9, [sp, #{I_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("mov x10, #{}", FLAG_OPEN_ONLY | FLAG_KEEP_OPEN)); // the flags that keep a file unread
    emitter.instruction("tst x9, x10");                                         // only opening it?
    emitter.instruction("b.ne __rt_sir_plain_open");                            // yes
    emitter.instruction("bl __rt_file_get_contents_quiet");                     // read the plain file without a warning
    emitter.instruction("b __rt_sir_return");                                   // return its bytes
    emitter.label("__rt_sir_plain_open");
    emitter.instruction("bl __rt_stream_file_opens");                           // open it and keep it open, unread
    emitter.instruction("b __rt_sir_return");                                   // return the open marker or null
    emitter.label("__rt_sir_empty");
    emitter.instruction("mov x0, #8");                                          // smallest owned block
    emitter.instruction("bl __rt_stream_out_alloc");                            // owned empty string
    emitter.instruction("mov x1, x0");                                          // return the empty string pointer
    emitter.instruction("mov x2, #0");                                          // and a zero length
    emitter.instruction("b __rt_sir_return");                                   // return it
    emitter.label("__rt_sir_fail");
    emitter.instruction("mov x1, #0");                                          // null string pointer = open failure
    emitter.instruction("mov x2, #0");                                          // zero failure length
    emitter.label("__rt_sir_return");
    emitter.instruction("mov x0, #0");                                          // no filter to report
    emitter.label("__rt_sir_return_kept");
    emitter.instruction(&format!("ldr x9, [sp, #{I_PHAR}]"));                   // this open's own answer
    abi::emit_store_reg_to_symbol(emitter, "x9", INCLUDE_PHAR_WORD, 0);         // put it back over what PHP code run by the read left
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{I_FRAME}"));                    // release the inner reader frame
    emitter.instruction("ret");                                                 // return the inner bytes
}

/// Emits the x86_64 `__rt_stream_inner_read`: `rax`/`rdx` = inner path, `rdi`/`rsi` =
/// calling function name, `rcx` = open flags; returns `rax`/`rdx` = bytes, the open marker or
/// `rax` = 0, and `rcx` = 1 when an open-only `php://filter` resource created a filter. On
/// return `_include_open_phar` holds this open's own answer (`I_PHAR`).
fn emit_inner_read_x86_64(emitter: &mut Emitter) {
    let locals = I_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_inner_read ---");
    emitter.label_global("__rt_stream_inner_read");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the inner reader frame pointer
    emitter.instruction(&format!("sub rsp, {locals}"));                         // reserve the inner reader frame, 16-byte aligned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_PATH}], rax"));       // save the inner path pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_PATH_LEN}], rdx"));   // save the inner path length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_FN}], rdi"));         // save the calling function name pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_FN_LEN}], rsi"));     // save the calling function name length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_FLAGS}], rcx"));      // save the open flags
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_PHAR}], 0"));         // not a phar include_path entry unless the include-style open says so
    emitter.instruction("call __rt_stream_url_kind");                           // r8 = wrapper kind of the inner path
    emitter.instruction("test r8, r8");                                         // a wrapper of this layer?
    emitter.instruction("jz __rt_sir_other_x86");                               // no: other inner streams
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_KIND}], r8"));        // keep the nested wrapper kind
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {I_FLAGS}]"));      // the open flags pass on
    emitter.instruction("cmp r8, 2");                                           // a nested bzip2 stream?
    emitter.instruction("jne __rt_sir_nested_x86");                             // no
    emitter.instruction(&format!("test ecx, {FLAG_MUST_SEEK}"));                // opened with STREAM_MUST_SEEK?
    emitter.instruction("jz __rt_sir_nested_x86");                              // no
    emitter.instruction(&format!("and ecx, {}", !(FLAG_OPEN_ONLY as i64)));     // php copies it into a seekable stream, read whole
    emitter.label("__rt_sir_nested_x86");
    emitter.instruction(&format!("or ecx, {FLAG_QUIET}"));                      // an inner open fails silently
    emitter.instruction("call __rt_stream_url_contents");                       // read the nested wrapper (rax/rdx/rdi/rsi intact)
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {I_KIND}], 3"));         // a nested php://filter stream?
    emitter.instruction("jne __rt_sir_return_kept_x86");                        // no: a compress stream is no phar stream
    abi::emit_load_symbol_to_reg(emitter, "r8", INCLUDE_PHAR_WORD, 0);          // whether its resource is a phar stream
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_PHAR}], r8"));        // it is this stream's answer too
    emitter.instruction("jmp __rt_sir_return_kept_x86");                        // return its bytes and filter flag

    emitter.label("__rt_sir_other_x86");
    emitter.instruction(&format!("test QWORD PTR [rsp + {I_FLAGS}], {FLAG_INCLUDE}")); // opened as an include opens it?
    emitter.instruction("jz __rt_sir_any_x86");                                 // no: every reader below may open it
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {I_PATH}]"));       // the inner path pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {I_PATH_LEN}]"));   // the inner path length
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {I_FN}]"));         // calling function name pointer
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {I_FN_LEN}]"));     // calling function name length
    emitter.instruction("xor r8d, r8d");                                        // php's inner open reports nothing
    emitter.instruction(&format!("lea r9, [rsp + {I_OUT}]"));                   // the out record
    emitter.instruction(&format!("call {INCLUDE_OPEN}"));                       // rax = what the include-style open did
    abi::emit_load_symbol_to_reg(emitter, "r8", INCLUDE_PHAR_WORD, 0);          // did it read a phar include_path entry?
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_PHAR}], r8"));        // keep its answer for the return
    emitter.instruction("test rax, rax");                                       // refused, or nothing to open?
    emitter.instruction("jz __rt_sir_fail_x86");                                // yes: the inner stream does not open
    emitter.instruction(&format!("cmp rax, {INCLUDE_WRAPPER}"));                // a wrapper with its own opener?
    emitter.instruction("jne __rt_sir_descriptor_x86");                         // no: a regular file opened
    emitter.instruction(&format!("cmp QWORD PTR [rsp + {}], {W_PHAR}", I_OUT + 16)); // the wrapper the name selected is php's phar wrapper?
    emitter.instruction("jne __rt_sir_any_x86");                                // no: its reader below opens it
    // -- the phar wrapper matched the scheme in any letter case: read its entry here --
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {I_PATH}]"));       // the inner phar URL pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {I_PATH_LEN}]"));   // the inner phar URL length
    emitter.instruction("call __rt_phar_read_entry");                           // rax = the entry's descriptor, or -1
    emitter.instruction("test rax, rax");                                       // did the entry read?
    emitter.instruction("js __rt_sir_fail_x86");                                // no: the inner stream does not open
    emitter.instruction(&format!("mov QWORD PTR [rsp + {I_OUT}], rax"));        // keep it as the opened descriptor
    emitter.label("__rt_sir_descriptor_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {I_OUT}]"));        // the regular file's descriptor
    emit_fd_state_reset(emitter, "rax");
    elephc_memoir::buffers::stream_opened::emit_encode_fd(emitter, "rax", "rdx");
    elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "rax");
    emitter.instruction(&format!("test QWORD PTR [rsp + {I_FLAGS}], {}", FLAG_OPEN_ONLY | FLAG_KEEP_OPEN)); // only opening it?
    emitter.instruction("jnz __rt_sir_return_x86");                             // yes: return the open marker
    emitter.instruction("call __rt_stream_opened_take");                        // read it to its end and close it
    emitter.instruction("jmp __rt_sir_return_x86");                             // return its bytes
    emitter.label("__rt_sir_any_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {I_PATH}]"));       // reload the inner path pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {I_PATH_LEN}]"));   // reload the inner path length
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {I_FN}]"));         // reload the calling function name pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {I_FN_LEN}]"));     // reload the calling function name length
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {I_FLAGS}]"));      // reload the open flags
    emitter.instruction("call __rt_stream_builtin_scheme");                     // r8 = 0 when a user wrapper owns the scheme
    emitter.instruction("test r8, r8");                                         // a user wrapper's scheme?
    emitter.instruction("jz __rt_sir_scheme_x86");                              // yes: it reads the resource, as in php
    emitter.instruction("cmp rdx, 12");                                         // exactly strlen("php://memory")?
    emitter.instruction("jne __rt_sir_not_memory_x86");                         // no: try php://temp
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "php://memory", "__rt_sir_not_memory_x86");
    emitter.instruction("jmp __rt_sir_empty_x86");                              // a fresh memory stream is empty
    emitter.label("__rt_sir_not_memory_x86");
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "php://temp", "__rt_sir_not_temp_x86");
    emitter.instruction("jmp __rt_sir_empty_x86");                              // a fresh temp stream is empty
    emitter.label("__rt_sir_not_temp_x86");
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "data:", "__rt_sir_not_data_x86");
    emitter.instruction("call __rt_stream_data_url");                           // decode the data: URL
    emitter.instruction("jmp __rt_sir_return_x86");                             // return its payload
    emitter.label("__rt_sir_not_data_x86");
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "php://", "__rt_sir_not_php_x86");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {I_FN}]"));         // calling function name pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {I_FN_LEN}]"));     // calling function name length
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {I_FLAGS}]"));      // the open flags
    emitter.instruction("call __rt_stream_php_inner");                          // read the php:// stream
    emitter.instruction("jmp __rt_sir_return_x86");                             // return its bytes
    emitter.label("__rt_sir_not_php_x86");
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "file://localhost/", "__rt_sir_not_localhost_x86");
    emitter.instruction("add rax, 16");                                         // keep the path from its leading slash
    emitter.instruction("sub rdx, 16");                                         // local path length
    emitter.instruction("jmp __rt_sir_plain_x86");                              // read the local file
    emitter.label("__rt_sir_not_localhost_x86");
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "file://", "__rt_sir_scan_x86");
    emitter.instruction("add rax, 7");                                          // path after "file://"
    emitter.instruction("sub rdx, 7");                                          // local path length
    emitter.instruction("jz __rt_sir_fail_x86");                                // no path to open
    emitter.instruction("cmp BYTE PTR [rax], 0x2f");                            // an absolute path?
    emitter.instruction("jne __rt_sir_fail_x86");                               // php refuses a remote host
    emitter.instruction("jmp __rt_sir_plain_x86");                              // read the local file

    // -- a path without "://" is a plain file; another scheme keeps its own reader --
    emitter.label("__rt_sir_scan_x86");
    emitter.instruction("xor r9d, r9d");                                        // scan index
    emitter.label("__rt_sir_scan_loop_x86");
    emitter.instruction("lea r10, [r9 + 3]");                                   // end of a "://" at the scan index
    emitter.instruction("cmp r10, rdx");                                        // does it fit in the path?
    emitter.instruction("ja __rt_sir_plain_x86");                               // no scheme separator: a plain file
    emitter.instruction("cmp BYTE PTR [rax + r9], 0x3a");                       // ':'?
    emitter.instruction("jne __rt_sir_scan_next_x86");                          // no: keep scanning
    emitter.instruction("cmp BYTE PTR [rax + r9 + 1], 0x2f");                   // '/'?
    emitter.instruction("jne __rt_sir_scan_next_x86");                          // no: keep scanning
    emitter.instruction("cmp BYTE PTR [rax + r9 + 2], 0x2f");                   // '/'?
    emitter.instruction("je __rt_sir_scheme_x86");                              // a scheme: use the URL reader
    emitter.label("__rt_sir_scan_next_x86");
    emitter.instruction("inc r9");                                              // advance the scan index
    emitter.instruction("jmp __rt_sir_scan_loop_x86");                          // keep scanning
    emitter.label("__rt_sir_scheme_x86");
    emitter.instruction("call __rt_file_get_contents_maybe_url");               // read through the scheme's own reader
    emitter.instruction("jmp __rt_sir_return_x86");                             // return its bytes
    emitter.label("__rt_sir_plain_x86");
    emitter.instruction(&format!("test QWORD PTR [rsp + {I_FLAGS}], {}", FLAG_OPEN_ONLY | FLAG_KEEP_OPEN)); // only opening it?
    emitter.instruction("jnz __rt_sir_plain_open_x86");                         // yes
    emitter.instruction("call __rt_file_get_contents_quiet");                   // read the plain file without a warning
    emitter.instruction("jmp __rt_sir_return_x86");                             // return its bytes
    emitter.label("__rt_sir_plain_open_x86");
    emitter.instruction("call __rt_stream_file_opens");                         // open it and keep it open, unread
    emitter.instruction("jmp __rt_sir_return_x86");                             // return the open marker or null
    emitter.label("__rt_sir_empty_x86");
    emitter.instruction("mov eax, 8");                                          // smallest owned block
    emitter.instruction("call __rt_stream_out_alloc");                          // owned empty string
    emitter.instruction("xor edx, edx");                                        // with a zero length
    emitter.instruction("jmp __rt_sir_return_x86");                             // return it
    emitter.label("__rt_sir_fail_x86");
    emitter.instruction("xor eax, eax");                                        // null string pointer = open failure
    emitter.instruction("xor edx, edx");                                        // zero failure length
    emitter.label("__rt_sir_return_x86");
    emitter.instruction("xor ecx, ecx");                                        // no filter to report
    emitter.label("__rt_sir_return_kept_x86");
    emitter.instruction(&format!("mov r8, QWORD PTR [rsp + {I_PHAR}]"));        // this open's own answer
    abi::emit_store_reg_to_symbol(emitter, "r8", INCLUDE_PHAR_WORD, 0);         // put it back over what PHP code run by the read left
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the inner reader frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the inner bytes
}

// Frame of `__rt_stream_url_fopen`.
const F_URL: usize = 0;
const F_URL_LEN: usize = 8;
const F_MODE: usize = 16;
const F_MODE_LEN: usize = 24;
const F_DATA: usize = 32;
const F_FD: usize = 40;
const F_FRAME: usize = 64;

/// Emits the AArch64 `__rt_stream_url_fopen`, entered from `__rt_fopen_maybe_phar` with
/// `x0` = wrapper kind, `x1`/`x2` = URL and `x3`/`x4` = mode. Read modes open the decoded
/// bytes as a stream; refused modes warn and return -1; other modes continue the generic open.
fn emit_url_fopen_aarch64(emitter: &mut Emitter) {
    let record = F_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_url_fopen ---");
    emitter.label_global("__rt_stream_url_fopen");
    emitter.instruction(&format!("sub sp, sp, #{F_FRAME}"));                    // reserve the wrapper open frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{record}]"));             // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{record}"));                    // establish the wrapper open frame pointer
    emitter.instruction(&format!("stp x1, x2, [sp, #{F_URL}]"));                // save the URL
    emitter.instruction(&format!("stp x3, x4, [sp, #{F_MODE}]"));               // save the mode
    emitter.instruction("cmp x0, #2");                                          // compress.bzip2://?
    emitter.instruction("b.eq __rt_suf_bzip2_mode");                            // bzip2 has its own mode rules
    emitter.instruction("cmp x0, #3");                                          // php://filter?
    emitter.instruction("b.eq __rt_suf_filter_mode");                           // filter mode rules

    // -- zlib: php opens the file with mode[0], then gzdopen() takes the last 'r', 'w' or 'a';
    //    a '+' never opens --
    emitter.instruction("cbz x4, __rt_suf_refuse");                             // an empty mode does not open
    emit_last_mode_letter_aarch64(emitter, "__rt_suf_zlib", &[b'r', b'w', b'a'], true);
    emitter.instruction("cbz x11, __rt_suf_refuse");                            // gzdopen() needs a direction
    emitter.instruction("ldrb w10, [x3]");                                      // first mode byte
    emitter.instruction("cmp w10, #0x72");                                      // the file opens for reading?
    emitter.instruction("b.ne __rt_suf_zlib_other");                            // no: a writing open
    emitter.instruction("cmp x11, #0x72");                                      // and gzdopen() reads?
    emitter.instruction("b.eq __rt_suf_read");                                  // read the decoded stream
    emitter.instruction("b __rt_suf_generic");                                  // a writing gzip stream keeps the generic open
    emitter.label("__rt_suf_zlib_other");
    for letter in [b'w', b'a', b'x', b'c'] {
        emitter.instruction(&format!("cmp w10, #{letter}"));                    // a mode the plain open accepts?
        emitter.instruction("b.eq __rt_suf_generic");                           // a writing open keeps the generic open
    }
    emitter.instruction("b __rt_suf_refuse");                                   // the plain open refuses the mode

    // -- bzip2: a mode of several bytes starts with 'r' or 'w'; BZ2_bzopen() takes the last
    //    'r' or 'w' and reads by default --
    emitter.label("__rt_suf_bzip2_mode");
    emitter.instruction("cbz x4, __rt_suf_refuse");                             // an empty mode does not open
    emitter.instruction("cmp x4, #1");                                          // a single mode byte?
    emitter.instruction("b.eq __rt_suf_bzip2_direction");                       // any single byte is accepted
    emitter.instruction("ldrb w10, [x3]");                                      // first mode byte
    emitter.instruction("cmp w10, #0x72");                                      // 'r'?
    emitter.instruction("b.eq __rt_suf_bzip2_direction");                       // accepted
    emitter.instruction("cmp w10, #0x77");                                      // 'w'?
    emitter.instruction("b.ne __rt_suf_refuse");                                // php refuses the mode
    emitter.label("__rt_suf_bzip2_direction");
    emit_last_mode_letter_aarch64(emitter, "__rt_suf_bzip2", &[b'r', b'w'], false);
    emitter.instruction("cmp x11, #0x77");                                      // BZ2_bzopen() writes?
    emitter.instruction("b.eq __rt_suf_generic");                               // a writing bzip2 stream keeps the generic open
    emitter.instruction("b __rt_suf_read");                                     // read the decoded stream

    // -- php://filter: a mode without 'w', 'a' or '+' that has an 'r' only reads --
    emitter.label("__rt_suf_filter_mode");
    emitter.instruction("mov x9, #0");                                          // mode scan index
    emitter.instruction("mov x11, #0");                                         // whether an 'r' was seen
    emitter.label("__rt_suf_filter_scan");
    emitter.instruction("cmp x9, x4");                                          // scanned the whole mode?
    emitter.instruction("b.hs __rt_suf_filter_lead");                           // decide from what was seen
    emitter.instruction("ldrb w10, [x3, x9]");                                  // mode byte
    emitter.instruction("cmp w10, #0x77");                                      // 'w'?
    emitter.instruction("b.eq __rt_suf_generic");                               // a write chain keeps the generic open
    emitter.instruction("cmp w10, #0x61");                                      // 'a'?
    emitter.instruction("b.eq __rt_suf_generic");                               // a write chain keeps the generic open
    emitter.instruction("cmp w10, #0x2b");                                      // '+'?
    emitter.instruction("b.eq __rt_suf_generic");                               // a write chain keeps the generic open
    emitter.instruction("cmp w10, #0x72");                                      // 'r'?
    emitter.instruction("cset x12, eq");                                        // 1 when this byte is 'r'
    emitter.instruction("orr x11, x11, x12");                                   // remember an 'r'
    emitter.instruction("add x9, x9, #1");                                      // advance the scan index
    emitter.instruction("b __rt_suf_filter_scan");                              // keep scanning
    emitter.label("__rt_suf_filter_lead");
    emitter.instruction("cbz x11, __rt_suf_generic");                           // no read chain: keep the generic open

    // -- read the decoded bytes and serve them as a stream --
    emitter.label("__rt_suf_read");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{F_URL}]"));                // URL
    abi::emit_symbol_address(emitter, "x3", "_stream_fn_fopen");
    emitter.instruction(&format!("mov x4, #{}", text_len("_stream_fn_fopen"))); // calling function name length
    emitter.instruction("mov x5, #0");                                          // an outer open warns on failure
    emitter.instruction("bl __rt_stream_url_contents");                         // x1/x2 = decoded bytes or null
    emitter.instruction("cbz x1, __rt_suf_failed");                             // the wrapper did not open
    emitter.instruction(&format!("str x1, [sp, #{F_DATA}]"));                   // keep the bytes to release them
    emitter.instruction("mov x0, x1");                                          // stream payload pointer
    emitter.instruction("mov x1, x2");                                          // stream payload length
    emitter.instruction("bl __rt_data_stream");                                 // x0 = descriptor over the bytes
    emitter.instruction(&format!("str x0, [sp, #{F_FD}]"));                     // save the descriptor
    emitter.instruction(&format!("ldr x0, [sp, #{F_DATA}]"));                   // the stream owns a copy now
    elephc_memoir::buffers::owned_bytes::emit_release_safe(emitter, "x0");                              // release the decoded bytes
    emitter.instruction(&format!("ldr x0, [sp, #{F_FD}]"));                     // return the descriptor
    emitter.instruction("b __rt_suf_return");                                   // done

    emitter.label("__rt_suf_refuse");
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Text("_stream_fn_fopen"),
        DiagPart::Text("_stream_diag_open_paren"), DiagPart::Url(F_URL, F_URL_LEN),
        DiagPart::Text("_stream_diag_open_failed"),
    ]);
    emitter.label("__rt_suf_failed");
    emitter.instruction("mov x0, #-1");                                         // -1 = PHP false
    emitter.label("__rt_suf_return");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{F_FRAME}"));                    // release the wrapper open frame
    emitter.instruction("ret");                                                 // return the descriptor

    emitter.label("__rt_suf_generic");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{F_URL}]"));                // restore the URL
    emitter.instruction(&format!("ldp x3, x4, [sp, #{F_MODE}]"));               // restore the mode
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{F_FRAME}"));                    // release the wrapper open frame
    emitter.instruction("b __rt_fopen_after_url_hook");                         // continue the generic open
}

/// Emits the x86_64 `__rt_stream_url_fopen`: `r8` = wrapper kind, `rax`/`rdx` = URL,
/// `rdi`/`rsi` = mode; returns the descriptor in `rax`.
fn emit_url_fopen_x86_64(emitter: &mut Emitter) {
    let locals = F_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_url_fopen ---");
    emitter.label_global("__rt_stream_url_fopen");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the wrapper open frame pointer
    emitter.instruction(&format!("sub rsp, {locals}"));                         // reserve the wrapper open frame, 16-byte aligned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {F_URL}], rax"));        // save the URL pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {F_URL_LEN}], rdx"));    // save the URL length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {F_MODE}], rdi"));       // save the mode pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {F_MODE_LEN}], rsi"));   // save the mode length
    emitter.instruction("cmp r8, 2");                                           // compress.bzip2://?
    emitter.instruction("je __rt_suf_bzip2_mode_x86");                          // bzip2 has its own mode rules
    emitter.instruction("cmp r8, 3");                                           // php://filter?
    emitter.instruction("je __rt_suf_filter_mode_x86");                         // filter mode rules

    // -- zlib: php opens the file with mode[0], then gzdopen() takes the last 'r', 'w' or 'a';
    //    a '+' never opens --
    emitter.instruction("test rsi, rsi");                                       // an empty mode?
    emitter.instruction("jz __rt_suf_refuse_x86");                              // an empty mode does not open
    emit_last_mode_letter_x86_64(emitter, "__rt_suf_zlib", &[b'r', b'w', b'a'], true);
    emitter.instruction("test r11, r11");                                       // did gzdopen() get a direction?
    emitter.instruction("jz __rt_suf_refuse_x86");                              // no: it does not open
    emitter.instruction("movzx r10d, BYTE PTR [rdi]");                          // first mode byte
    emitter.instruction("cmp r10d, 0x72");                                      // the file opens for reading?
    emitter.instruction("jne __rt_suf_zlib_other_x86");                         // no: a writing open
    emitter.instruction("cmp r11, 0x72");                                       // and gzdopen() reads?
    emitter.instruction("je __rt_suf_read_x86");                                // read the decoded stream
    emitter.instruction("jmp __rt_suf_generic_x86");                            // a writing gzip stream keeps the generic open
    emitter.label("__rt_suf_zlib_other_x86");
    for letter in [b'w', b'a', b'x', b'c'] {
        emitter.instruction(&format!("cmp r10d, {letter}"));                    // a mode the plain open accepts?
        emitter.instruction("je __rt_suf_generic_x86");                         // a writing open keeps the generic open
    }
    emitter.instruction("jmp __rt_suf_refuse_x86");                             // the plain open refuses the mode

    // -- bzip2: a mode of several bytes starts with 'r' or 'w'; BZ2_bzopen() takes the last
    //    'r' or 'w' and reads by default --
    emitter.label("__rt_suf_bzip2_mode_x86");
    emitter.instruction("test rsi, rsi");                                       // an empty mode?
    emitter.instruction("jz __rt_suf_refuse_x86");                              // an empty mode does not open
    emitter.instruction("cmp rsi, 1");                                          // a single mode byte?
    emitter.instruction("je __rt_suf_bzip2_direction_x86");                     // any single byte is accepted
    emitter.instruction("cmp BYTE PTR [rdi], 0x72");                            // 'r'?
    emitter.instruction("je __rt_suf_bzip2_direction_x86");                     // accepted
    emitter.instruction("cmp BYTE PTR [rdi], 0x77");                            // 'w'?
    emitter.instruction("jne __rt_suf_refuse_x86");                             // php refuses the mode
    emitter.label("__rt_suf_bzip2_direction_x86");
    emit_last_mode_letter_x86_64(emitter, "__rt_suf_bzip2", &[b'r', b'w'], false);
    emitter.instruction("cmp r11, 0x77");                                       // BZ2_bzopen() writes?
    emitter.instruction("je __rt_suf_generic_x86");                             // a writing bzip2 stream keeps the generic open
    emitter.instruction("jmp __rt_suf_read_x86");                               // read the decoded stream

    // -- php://filter: a mode without 'w', 'a' or '+' that has an 'r' only reads --
    emitter.label("__rt_suf_filter_mode_x86");
    emitter.instruction("xor r9d, r9d");                                        // mode scan index
    emitter.instruction("xor r11d, r11d");                                      // whether an 'r' was seen
    emitter.label("__rt_suf_filter_scan_x86");
    emitter.instruction("cmp r9, rsi");                                         // scanned the whole mode?
    emitter.instruction("jae __rt_suf_filter_lead_x86");                        // decide from what was seen
    emitter.instruction("movzx r10d, BYTE PTR [rdi + r9]");                     // mode byte
    emitter.instruction("cmp r10d, 0x77");                                      // 'w'?
    emitter.instruction("je __rt_suf_generic_x86");                             // a write chain keeps the generic open
    emitter.instruction("cmp r10d, 0x61");                                      // 'a'?
    emitter.instruction("je __rt_suf_generic_x86");                             // a write chain keeps the generic open
    emitter.instruction("cmp r10d, 0x2b");                                      // '+'?
    emitter.instruction("je __rt_suf_generic_x86");                             // a write chain keeps the generic open
    emitter.instruction("cmp r10d, 0x72");                                      // 'r'?
    emitter.instruction("jne __rt_suf_filter_next_x86");                        // not an 'r'
    emitter.instruction("mov r11d, 1");                                         // remember an 'r'
    emitter.label("__rt_suf_filter_next_x86");
    emitter.instruction("inc r9");                                              // advance the scan index
    emitter.instruction("jmp __rt_suf_filter_scan_x86");                        // keep scanning
    emitter.label("__rt_suf_filter_lead_x86");
    emitter.instruction("test r11, r11");                                       // was an 'r' seen?
    emitter.instruction("jz __rt_suf_generic_x86");                             // no read chain: keep the generic open

    // -- read the decoded bytes and serve them as a stream --
    emitter.label("__rt_suf_read_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {F_URL}]"));        // URL pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {F_URL_LEN}]"));    // URL length
    abi::emit_symbol_address(emitter, "rdi", "_stream_fn_fopen");
    emitter.instruction(&format!("mov esi, {}", text_len("_stream_fn_fopen"))); // calling function name length
    emitter.instruction("xor ecx, ecx");                                        // an outer open warns on failure
    emitter.instruction("call __rt_stream_url_contents");                       // rax/rdx = decoded bytes or null
    emitter.instruction("test rax, rax");                                       // did the wrapper open?
    emitter.instruction("jz __rt_suf_failed_x86");                              // no: PHP false
    emitter.instruction(&format!("mov QWORD PTR [rsp + {F_DATA}], rax"));       // keep the bytes to release them
    emitter.instruction("mov rdi, rax");                                        // stream payload pointer
    emitter.instruction("mov rsi, rdx");                                        // stream payload length
    emitter.instruction("call __rt_data_stream");                               // rax = descriptor over the bytes
    emitter.instruction(&format!("mov QWORD PTR [rsp + {F_FD}], rax"));         // save the descriptor
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {F_DATA}]"));       // the stream owns a copy now
    elephc_memoir::buffers::owned_bytes::emit_release_safe(emitter, "rax");                            // release the decoded bytes
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {F_FD}]"));         // return the descriptor
    emitter.instruction("jmp __rt_suf_return_x86");                             // done

    emitter.label("__rt_suf_refuse_x86");
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Text("_stream_fn_fopen"),
        DiagPart::Text("_stream_diag_open_paren"), DiagPart::Url(F_URL, F_URL_LEN),
        DiagPart::Text("_stream_diag_open_failed"),
    ]);
    emitter.label("__rt_suf_failed_x86");
    emitter.instruction("mov rax, -1");                                         // -1 = PHP false
    emitter.label("__rt_suf_return_x86");
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the wrapper open frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the descriptor

    emitter.label("__rt_suf_generic_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {F_URL}]"));        // restore the URL pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {F_URL_LEN}]"));    // restore the URL length
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {F_MODE}]"));       // restore the mode pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {F_MODE_LEN}]"));   // restore the mode length
    emitter.instruction(&format!("add rsp, {locals}"));                         // release the wrapper open frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_fopen_after_url_hook");                       // continue the generic open
}

/// Emits `__rt_file_get_contents_quiet`: `__rt_file_get_contents` with its open-failure warning
/// silenced through `_stream_open_quiet`, for the plain file under a wrapper. Same registers.
fn emit_quiet_plain_read(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: file_get_contents_quiet ---");
    emitter.label_global("__rt_file_get_contents_quiet");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // save frame pointer and return address
        emitter.instruction("mov x29, sp");                                     // establish the frame pointer
        abi::emit_symbol_address(emitter, "x9", "_stream_open_quiet");
        emitter.instruction("mov x10, #1");                                     // quiet
        emitter.instruction("str x10, [x9]");                                   // silence the plain reader's failure warning
        emitter.instruction("bl __rt_file_get_contents");                       // x1/x2 = file bytes or null
        abi::emit_symbol_address(emitter, "x9", "_stream_open_quiet");
        emitter.instruction("str xzr, [x9]");                                   // later reads warn again
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore frame pointer and return address
    } else {
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer and align the call
        emitter.instruction("mov rbp, rsp");                                    // establish the frame pointer
        abi::emit_symbol_address(emitter, "r10", "_stream_open_quiet");
        emitter.instruction("mov QWORD PTR [r10], 1");                          // silence the plain reader's failure warning
        emitter.instruction("call __rt_file_get_contents");                     // rax/rdx = file bytes or null
        abi::emit_symbol_address(emitter, "r10", "_stream_open_quiet");
        emitter.instruction("mov QWORD PTR [r10], 0");                          // later reads warn again
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
    }
    emitter.instruction("ret");                                                 // return the file bytes
}

/// Emits the hook at the top of `__rt_file_get_contents_maybe_url`: a URL this layer reads goes
/// through `__rt_stream_url_contents` as `file_get_contents()`; any other path falls through to
/// the code after the hook with its AArch64 `x1`/`x2` (x86_64 `rax`/`rdx`) intact.
pub(crate) fn emit_fgc_url_hook(emitter: &mut Emitter) {
    let name_len = text_len("_stream_fn_file_get_contents") as i64;
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // keep the return address across the probe
        emitter.instruction("mov x29, sp");                                     // establish the frame pointer
        emitter.instruction("bl __rt_stream_url_kind");                         // x0 = wrapper kind of the path
        emitter.instruction("cbz x0, __rt_fgc_url_hook_skip");                  // not a wrapped URL
        abi::emit_symbol_address(emitter, "x3", "_stream_fn_file_get_contents");
        abi::emit_load_int_immediate(emitter, "x4", name_len);
        emitter.instruction("mov x5, #0");                                      // an outer open warns on failure
        emitter.instruction("bl __rt_stream_url_contents");                     // x1/x2 = decoded bytes or null
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore frame pointer and return address
        emitter.instruction("ret");                                             // return the wrapper's bytes
        emitter.label("__rt_fgc_url_hook_skip");
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore frame pointer and return address
    } else {
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer and align the calls
        emitter.instruction("mov rbp, rsp");                                    // establish the frame pointer
        emitter.instruction("call __rt_stream_url_kind");                       // r8 = wrapper kind of the path
        emitter.instruction("test r8, r8");                                     // a wrapped URL?
        emitter.instruction("jz __rt_fgc_url_hook_skip_x86");                   // no: the scheme dispatch below
        abi::emit_symbol_address(emitter, "rdi", "_stream_fn_file_get_contents");
        abi::emit_load_int_immediate(emitter, "rsi", name_len);
        emitter.instruction("xor ecx, ecx");                                    // an outer open warns on failure
        emitter.instruction("call __rt_stream_url_contents");                   // rax/rdx = decoded bytes or null
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
        emitter.instruction("ret");                                             // return the wrapper's bytes
        emitter.label("__rt_fgc_url_hook_skip_x86");
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer for the dispatch below
    }
    // Dispatch dynamic data URLs before the filesystem path can allocate a C string.
    // The inner decoder returns an owned result even when concat scratch is exhausted.
    let next = "__rt_fgc_url_not_data";
    if emitter.target.arch == Arch::AArch64 {
        emit_ci_prefix_test(emitter, "x1", "x2", 0, "data:", next);
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // save caller link across the registration probe
        emitter.instruction("bl __rt_stream_builtin_scheme");                   // a user wrapper takes priority
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore the caller frame
        abi::emit_branch_if_int_result_nonzero(emitter, "__rt_stream_data_url");
    } else {
        emit_ci_prefix_test(emitter, "rax", "rdx", 0, "data:", next);
        emitter.instruction("push rbp");                                        // align the registration probe
        emitter.instruction("call __rt_stream_builtin_scheme");                 // a user wrapper takes priority
        emitter.instruction("pop rbp");                                         // restore the caller stack
        emitter.instruction("test r8, r8");                                     // builtin scheme?
        emitter.instruction("jnz __rt_stream_data_url");                        // return owned bytes directly
    }
    emitter.label(next);
}

/// Emits the hook at the top of `__rt_fopen_maybe_phar`: a URL this layer reads goes to
/// `__rt_stream_url_fopen`, which continues at `__rt_fopen_after_url_hook` (emitted here) for
/// the modes it leaves to the generic open; the arguments stay intact.
///
/// `__rt_fopen_after_url_hook` is reached from another helper, so it is a shared label (a real
/// symbol under macOS dead stripping); the hook's own conditional branch targets a plain label
/// at the same address, since older assemblers refuse conditional branches to `.alt_entry`.
pub(crate) fn emit_fopen_url_hook(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // keep the return address across the probe
        emitter.instruction("bl __rt_stream_url_kind");                         // x0 = wrapper kind of the path
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore frame pointer and return address
        emitter.instruction("cbz x0, __rt_fopen_url_hook_plain");               // not a wrapped URL
        emitter.instruction("b __rt_stream_url_fopen");                         // open the wrapper with x0 = kind
        emitter.label("__rt_fopen_url_hook_plain");
    } else {
        emitter.instruction("push rbp");                                        // align the stack for the probe call
        emitter.instruction("call __rt_stream_url_kind");                       // r8 = wrapper kind of the path
        emitter.instruction("pop rbp");                                         // restore the entry stack for both continuations
        emitter.instruction("test r8, r8");                                     // a wrapped URL?
        emitter.instruction("jnz __rt_stream_url_fopen");                       // open the wrapper with r8 = kind
    }
    emitter.label_shared("__rt_fopen_after_url_hook");
}

/// Emits a scan of the AArch64 mode `x3`/`x4` that leaves in `x11` the last byte among
/// `letters` (0 when none occurs); with `refuse_plus`, a '+' branches to `__rt_suf_refuse`.
fn emit_last_mode_letter_aarch64(emitter: &mut Emitter, prefix: &str, letters: &[u8], refuse_plus: bool) {
    emitter.instruction("mov x11, #0");                                         // no direction letter yet
    emitter.instruction("mov x9, #0");                                          // mode scan index
    emitter.label(&format!("{prefix}_scan"));
    emitter.instruction("cmp x9, x4");                                          // scanned the whole mode?
    emitter.instruction(&format!("b.hs {prefix}_scanned"));                     // yes: x11 holds the last letter
    emitter.instruction("ldrb w12, [x3, x9]");                                  // mode byte
    if refuse_plus {
        emitter.instruction("cmp w12, #0x2b");                                  // '+'?
        emitter.instruction("b.eq __rt_suf_refuse");                            // the wrapper cannot read and write at once
    }
    for letter in letters {
        emitter.instruction(&format!("cmp w12, #{letter}"));                    // a direction letter?
        emitter.instruction(&format!("b.eq {prefix}_letter"));                  // remember it
    }
    emitter.instruction(&format!("b {prefix}_next"));                           // another byte
    emitter.label(&format!("{prefix}_letter"));
    emitter.instruction("mov x11, x12");                                        // the latest direction letter wins
    emitter.label(&format!("{prefix}_next"));
    emitter.instruction("add x9, x9, #1");                                      // advance the scan index
    emitter.instruction(&format!("b {prefix}_scan"));                           // keep scanning
    emitter.label(&format!("{prefix}_scanned"));
}

/// x86_64 twin of [`emit_last_mode_letter_aarch64`] over the mode `rdi`/`rsi`, leaving the
/// last direction letter in `r11`.
fn emit_last_mode_letter_x86_64(emitter: &mut Emitter, prefix: &str, letters: &[u8], refuse_plus: bool) {
    emitter.instruction("xor r11d, r11d");                                      // no direction letter yet
    emitter.instruction("xor r9d, r9d");                                        // mode scan index
    emitter.label(&format!("{prefix}_scan_x86"));
    emitter.instruction("cmp r9, rsi");                                         // scanned the whole mode?
    emitter.instruction(&format!("jae {prefix}_scanned_x86"));                  // yes: r11 holds the last letter
    emitter.instruction("movzx r10d, BYTE PTR [rdi + r9]");                     // mode byte
    if refuse_plus {
        emitter.instruction("cmp r10d, 0x2b");                                  // '+'?
        emitter.instruction("je __rt_suf_refuse_x86");                          // the wrapper cannot read and write at once
    }
    for letter in letters {
        emitter.instruction(&format!("cmp r10d, {letter}"));                    // a direction letter?
        emitter.instruction(&format!("je {prefix}_letter_x86"));                // remember it
    }
    emitter.instruction(&format!("jmp {prefix}_next_x86"));                     // another byte
    emitter.label(&format!("{prefix}_letter_x86"));
    emitter.instruction("mov r11, r10");                                        // the latest direction letter wins
    emitter.label(&format!("{prefix}_next_x86"));
    emitter.instruction("inc r9");                                              // advance the scan index
    emitter.instruction(&format!("jmp {prefix}_scan_x86"));                     // keep scanning
    emitter.label(&format!("{prefix}_scanned_x86"));
}

#[cfg(test)]
mod data_url_tail_tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Mach-O requires the conditional leg to stay local before a global decoder tail call.
    #[test]
    fn data_url_decoder_tail_is_cross_atom_safe_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_fgc_url_hook(&mut emitter);
            let assembly = emitter.output();
            if target.arch == Arch::AArch64 {
                assert!(!assembly.contains("cbnz x0, __rt_stream_data_url"), "{name}: {assembly}");
                assert!(assembly.contains("cbz x0, 1f"), "{name}: {assembly}");
                assert!(assembly.contains("b __rt_stream_data_url"), "{name}: {assembly}");
            } else {
                assert!(assembly.contains("jnz __rt_stream_data_url"), "{name}: {assembly}");
            }
        }
    }
}
