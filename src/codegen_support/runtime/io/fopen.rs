//! Purpose:
//! Emits the `__rt_fopen`, `__rt_cstr` runtime helper assembly for fopen.
//! Keeps PHP filesystem/resource behavior, libc calls, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - I/O helpers bridge PHP strings, resources, descriptors, and libc calls while returning runtime arrays or pointer/length strings.

use crate::codegen_support::runtime::data::USER_WRAPPER_VTABLE_CONTEXT_OFFSET;
use super::MIN_WRAPPER_SCHEME_LEN;
use crate::codegen_support::runtime::data::USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// fopen: open a file and return its file descriptor.
/// Input:  x1/x2=filename string, x3/x4=mode string
/// Output: x0=file descriptor (or negative on error)
/// Emits "answer `failure` immediately while `file://` is unregistered", for a helper that takes a
/// BARE path.
///
/// php locates a wrapper for every path, and a bare one resolves to the plain-files wrapper — so
/// `stream_wrapper_unregister("file")` stops `file_exists()`, `filesize()`, `unlink()`,
/// `opendir()` and the rest, not only `fopen()`. MEASURED on `php -n` 8.5.6: eighteen operations
/// answer false while it is unregistered, and `realpath()` and `glob()` do NOT, because neither
/// goes through a stream wrapper.
///
/// Emitted BEFORE the helper's frame, so the unblocked path costs a load, a test and a branch.
/// Shared rather than written out per helper: eighteen copies of a mask test is eighteen chances
/// for the bit to stop agreeing with the table, which is how the `fopen` guard came to test
/// `https` for five releases.
/// php's first line when `fopen()` is handed a path whose wrapper is unregistered.
///
/// MEASURED on `php -n` 8.5.6 after `stream_wrapper_unregister("file")`. php prints TWO lines and
/// this is the one that says why; the second is the ordinary failed-open line with
/// [`NO_SUITABLE_WRAPPER_REASON`] where an errno would be.
pub(crate) const FOPEN_WRAPPER_DISABLED_MESSAGE: &str =
    "Warning: fopen(): file:// wrapper is disabled in the server configuration\n";

/// The reason php gives when no wrapper claims a path, in place of a `strerror` text.
pub(crate) const NO_SUITABLE_WRAPPER_REASON: &str = "no suitable wrapper could be found";

/// What a guarded helper hands back while `file://` is unregistered.
///
/// The two shapes are not interchangeable: a PREDICATE answers in x0/rax alone, while the
/// `int|false` helpers answer a PAIR — the value and a SUCCESS FLAG the caller's boxer reads to
/// choose between an integer and php `false`. Setting only the value leaves that flag holding
/// whatever the register carried, and the refusal boxes as the integer -1 rather than `false`.
#[derive(Clone, Copy)]
pub(crate) enum DisabledWrapperAnswer {
    /// x0/rax alone; `false` for a predicate is zero.
    Predicate(i64),
    /// x0/rax plus a cleared success flag in x1/rdx, which the caller boxes as php `false`.
    IntOrFalse,
    /// elephc's string ABI — x1/x2 on AArch64, rax/rdx on x86_64 — with a NULL pointer, which is
    /// how `file_get_contents` and its relatives spell php `false`. A third shape, because the
    /// pointer does not live in the same register as a predicate's answer.
    StringPair,
}

/// What a guarded helper SAYS while `file://` is unregistered.
///
/// A separate axis from the answer: php refuses `mkdir()` and `is_file()` without a word, gives
/// `unlink()` and `rename()` one fixed line, and gives `chmod()` a different fixed line. MEASURED
/// on `php -n` 8.5.6 — the wordings are php's own and none is a paraphrase of another.
#[derive(Clone, Copy)]
pub(crate) enum DisabledWrapperNotice {
    /// php refuses without a word.
    Silent,
    /// One fixed line that names no path.
    Fixed {
        /// The data symbol holding the complete line, trailing newline included.
        symbol: &'static str,
        /// Its byte length.
        len: usize,
    },
    /// php's two lines: the wrapper is disabled, then the open that could not find one.
    ///
    /// The path comes from the STRING registers the helper was entered with, so this can only be
    /// used by a helper whose first argument is the path — which is all eight that need it.
    FailedToOpen {
        /// Data symbol holding the bare callee name, e.g. `_uww_name_readfile`.
        name_symbol: &'static str,
        /// Its byte length.
        name_len: usize,
        /// Whether php says "Failed to open directory" — `opendir()` and `scandir()`.
        directory: bool,
    },
}

/// php's line for a path operation that cannot even find a wrapper — `unlink`, `rename`.
pub(crate) const UNABLE_TO_LOCATE_WRAPPER: &str = "Warning: %(): Unable to locate stream wrapper\n";

/// php's line for `chmod()`, which words its refusal differently from every other path operation.
pub(crate) const CHMOD_NON_STANDARD_STREAM: &str =
    "Warning: chmod(): Cannot call chmod() for a non-standard stream\n";

/// Returns [`UNABLE_TO_LOCATE_WRAPPER`] with `%` replaced by a callee name.
pub(crate) fn unable_to_locate_wrapper_message(callee: &str) -> String {
    UNABLE_TO_LOCATE_WRAPPER.replace('%', callee)
}

pub(crate) fn emit_refuse_when_file_wrapper_disabled(
    emitter: &mut Emitter,
    answer: DisabledWrapperAnswer,
) {
    emit_refuse_when_file_wrapper_disabled_saying(emitter, answer, DisabledWrapperNotice::Silent);
}

/// [`emit_refuse_when_file_wrapper_disabled`] with php's own wording for the refusal.
pub(crate) fn emit_refuse_when_file_wrapper_disabled_saying(
    emitter: &mut Emitter,
    answer: DisabledWrapperAnswer,
    notice: DisabledWrapperNotice,
) {
    // A GAS numeric local label, so the emitter needs no unique-name bookkeeping and two helpers
    // guarded in the same file cannot collide. `1f` is the next `1:` forward.
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", "_disabled_builtin_wrappers");
            emitter.instruction("ldr x10, [x9]");                               // disabled built-in mask
            emitter.instruction(&format!("tst x10, #{}", file_wrapper_mask_bit())); // test the flag or mask
            emitter.instruction("b.eq 1f");                                     // file:// is registered: carry on
            // The notice goes FIRST: `__rt_diag_warning` clobbers the answer registers, and the
            // linkage has to be parked because the guard runs before the helper's own frame.
            match notice {
                DisabledWrapperNotice::Silent => {}
                DisabledWrapperNotice::Fixed { symbol, len } => {
                    emitter.instruction("stp x29, x30, [sp, #-16]!");           // the guard has no frame of its own yet
                    emitter.instruction("mov x29, sp");                         // move the value
                    abi::emit_symbol_address(emitter, "x1", symbol);
                    emitter.instruction(&format!("mov x2, #{len}"));            // php's own line, byte length
                    emitter.instruction("bl __rt_diag_warning");                // call __rt_diag_warning
                    emitter.instruction("ldp x29, x30, [sp], #16");             // and back to the caller's stack
                }
                DisabledWrapperNotice::FailedToOpen {
                    name_symbol,
                    name_len,
                    directory,
                } => {
                    emitter.instruction("stp x29, x30, [sp, #-16]!");           // the guard has no frame of its own yet
                    emitter.instruction("mov x29, sp");                         // move the value
                    // x1/x2 already hold the path the helper was entered with, which is what php
                    // names — so only the other three registers are set here.
                    abi::emit_symbol_address(emitter, "x0", name_symbol);
                    emitter.instruction(&format!("mov x3, #{name_len}"));       // move the value
                    emitter.instruction(&format!("mov x4, #{}", u8::from(directory))); // move the value
                    emitter.instruction("bl __rt_wrapper_disabled_open_warning"); // call __rt_wrapper_disabled_open_warning
                    emitter.instruction("ldp x29, x30, [sp], #16");             // and back to the caller's stack
                }
            }
            match answer {
                DisabledWrapperAnswer::Predicate(value) => {
                    emitter.instruction(&format!("mov x0, #{value}"));          // php answers this while it is not
                }
                DisabledWrapperAnswer::IntOrFalse => {
                    emitter.instruction("mov x0, #0");                          // the payload is unused for a refusal
                    emitter.instruction("mov x1, #0");                          // clear the flag: the caller boxes php false
                }
                DisabledWrapperAnswer::StringPair => {
                    emitter.instruction("mov x1, #0");                          // a null pointer is php false here
                    emitter.instruction("mov x2, #0");                          // move the value
                }
            }
            emitter.instruction("ret");                                         // return to the caller
            emitter.label("1");
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r9", "_disabled_builtin_wrappers");
            emitter.instruction("mov r10, QWORD PTR [r9]");                     // disabled built-in mask
            emitter.instruction(&format!("test r10, {}", file_wrapper_mask_bit())); // test the flag or mask
            emitter.instruction("jz 1f");                                       // file:// is registered: carry on
            // See the AArch64 arm: the notice goes first and needs a frame the guard does not have.
            match notice {
                DisabledWrapperNotice::Silent => {}
                DisabledWrapperNotice::Fixed { symbol, len } => {
                    emitter.instruction("push rbp");                            // also realigns rsp for the call
                    emitter.instruction("mov rbp, rsp");                        // move the value
                    abi::emit_symbol_address(emitter, "rdi", symbol);
                    emitter.instruction(&format!("mov esi, {len}"));            // php's own line, byte length
                    emitter.instruction("call __rt_diag_warning");              // call __rt_diag_warning
                    emitter.instruction("mov rsp, rbp");                        // move the value
                    emitter.instruction("pop rbp");                             // restore the register from the stack
                }
                DisabledWrapperNotice::FailedToOpen {
                    name_symbol,
                    name_len,
                    directory,
                } => {
                    emitter.instruction("push rbp");                            // also realigns rsp for the call
                    emitter.instruction("mov rbp, rsp");                        // move the value
                    // rax/rdx already hold the path the helper was entered with.
                    abi::emit_symbol_address(emitter, "rdi", name_symbol);
                    emitter.instruction(&format!("mov esi, {name_len}"));       // move the value
                    emitter.instruction(&format!("mov r8d, {}", u8::from(directory))); // move the value
                    emitter.instruction("call __rt_wrapper_disabled_open_warning"); // call __rt_wrapper_disabled_open_warning
                    emitter.instruction("mov rsp, rbp");                        // move the value
                    emitter.instruction("pop rbp");                             // restore the register from the stack
                }
            }
            match answer {
                DisabledWrapperAnswer::Predicate(value) => {
                    emitter.instruction(&format!("mov rax, {value}"));          // php answers this while it is not
                }
                DisabledWrapperAnswer::IntOrFalse => {
                    emitter.instruction("xor eax, eax");                        // the payload is unused for a refusal
                    emitter.instruction("xor edx, edx");                        // clear the flag: the caller boxes php false
                }
                DisabledWrapperAnswer::StringPair => {
                    emitter.instruction("xor eax, eax");                        // a null pointer is php false here
                    emitter.instruction("xor edx, edx");                        // apply the arithmetic operation
                }
            }
            emitter.instruction("ret");                                         // return to the caller
            emitter.label("1");
        }
    }
}

/// Prefers the bare callee name a delegating builtin published, when there is one.
///
/// `copy()` and `readfile()` run ON other helpers and publish the name php prints for the duration
/// of their call — `__rt_file_get_contents` has honoured that since it was written, and `__rt_fopen`
/// did not, so a `copy()` whose source came through the fopen path reported `fopen(x)` where php
/// reports `copy(x)`. The two values load SEPARATELY: materializing a symbol borrows the scratch
/// register, so a length held there would not survive the pointer load.
fn emit_published_name_aarch64(emitter: &mut Emitter, done_label: &str) {
    abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_open_diag_name_len", 0);
    emitter.instruction(&format!("cbz x9, {done_label}"));                      // branch when the value is zero
    abi::emit_load_symbol_to_reg(emitter, "x0", "_rt_open_diag_name", 0);
    abi::emit_load_symbol_to_reg(emitter, "x1", "_rt_open_diag_name_len", 0);
    emitter.label(done_label);
}

/// [`emit_published_name_aarch64`] for the `Warning: <callee>(` prefix.
pub(super) fn emit_published_prefix_aarch64(emitter: &mut Emitter, done_label: &str) {
    abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_open_diag_prefix_len", 0);
    emitter.instruction(&format!("cbz x9, {done_label}"));                      // branch when the value is zero
    abi::emit_load_symbol_to_reg(emitter, "x0", "_rt_open_diag_prefix", 0);
    abi::emit_load_symbol_to_reg(emitter, "x1", "_rt_open_diag_prefix_len", 0);
    emitter.label(done_label);
}

/// The x86_64 counterpart of [`emit_published_name_aarch64`].
fn emit_published_name_x86(emitter: &mut Emitter, done_label: &str) {
    abi::emit_load_symbol_to_reg(emitter, "r11", "_rt_open_diag_name_len", 0);
    emitter.instruction("test r11, r11");                                       // test the flag or mask
    emitter.instruction(&format!("jz {done_label}"));                           // branch to {done_label}
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_rt_open_diag_name", 0);
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_rt_open_diag_name_len", 0);
    emitter.label(done_label);
}

/// The x86_64 counterpart of [`emit_published_prefix_aarch64`].
pub(super) fn emit_published_prefix_x86(emitter: &mut Emitter, done_label: &str) {
    abi::emit_load_symbol_to_reg(emitter, "r11", "_rt_open_diag_prefix_len", 0);
    emitter.instruction("test r11, r11");                                       // test the flag or mask
    emitter.instruction(&format!("jz {done_label}"));                           // branch to {done_label}
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_rt_open_diag_prefix", 0);
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_rt_open_diag_prefix_len", 0);
    emitter.label(done_label);
}

/// The disabled-wrapper mask bit that stands for `file://`.
///
/// DERIVED from `STREAM_WRAPPERS`, never written as a literal. `__rt_fopen` used to test bit 0
/// with a comment claiming index 0 was `file`; it is index 5, so the guard tested `https` and
/// `stream_wrapper_unregister("file")` reported success while opens kept working — on both
/// arches. A hard-coded bit is a second copy of the table's ordering, and this one had already
/// stopped agreeing with it.
fn file_wrapper_mask_bit() -> u64 {
    let index = crate::types::stream_constants::STREAM_WRAPPERS
        .iter()
        .position(|name| *name == "file")
        .expect("the built-in wrapper table must contain file://");
    assert!(
        index < 64,
        "the disabled-wrapper mask is one 64-bit word; file:// at index {index} no longer fits a \
         bit test"
    );
    1u64 << index
}

pub fn emit_fopen(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_fopen_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: fopen ---");
    emitter.label_global("__rt_fopen");

    // -- set up stack frame --
    emitter.instruction("sub sp, sp, #64");                                     // allocate 64 bytes (48 original + 16 for filename save)
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish new frame pointer
    emitter.instruction("str x1, [sp, #32]");                                   // save filename ptr for stream metadata recording
    emitter.instruction("str x2, [sp, #40]");                                   // save filename len for stream metadata recording

    // -- recognise user-registered stream wrappers before opening a real file
    //    (Phase 10 dispatch v1: silent-false on match; the wrapper class is
    //    not yet invoked) --
    emitter.instruction(&format!("mov x9, #{}", MIN_WRAPPER_SCHEME_LEN));       // wrapper scheme scan index: a one-letter scheme is never a wrapper
    emitter.label("__rt_fopen_uw_scan");
    emitter.instruction("add x10, x9, #3");                                     // need three bytes for the \"://\" marker
    emitter.instruction("cmp x10, x2");                                         // do enough bytes remain in the path?
    emitter.instruction("b.gt __rt_fopen_uw_done");                             // no scheme separator found in the path
    emitter.instruction("ldrb w11, [x1, x9]");                                  // load the candidate \":\" byte
    emitter.instruction("cmp w11, #58");                                        // is it ':'?
    emitter.instruction("b.ne __rt_fopen_uw_next");                             // not the start of the scheme marker
    emitter.instruction("add x12, x9, #1");                                     // index of the first '/'
    emitter.instruction("ldrb w11, [x1, x12]");                                 // load the candidate first '/' byte
    emitter.instruction("cmp w11, #47");                                        // is it '/'?
    emitter.instruction("b.ne __rt_fopen_uw_next");                             // not the scheme marker
    emitter.instruction("add x12, x9, #2");                                     // index of the second '/'
    emitter.instruction("ldrb w11, [x1, x12]");                                 // load the candidate second '/' byte
    emitter.instruction("cmp w11, #47");                                        // is it '/'?
    emitter.instruction("b.ne __rt_fopen_uw_next");                             // not the scheme marker
    emitter.instruction("b __rt_fopen_uw_check_wrappers");                      // \"://\" found at index x9 — check the registrations
    emitter.label("__rt_fopen_uw_next");
    emitter.instruction("add x9, x9, #1");                                      // advance the scan index
    emitter.instruction("b __rt_fopen_uw_scan");                                // keep scanning for the scheme marker

    emitter.label("__rt_fopen_uw_check_wrappers");
    super::emit_load_table_base(emitter, "x10");
    emitter.instruction("mov x11, #0");                                         // wrapper slot index
    emitter.label("__rt_fopen_uw_slot");
    super::emit_load_table_cap(emitter, "x12");
    emitter.instruction("cmp x11, x12");                                        // checked every allocated wrapper slot?
    emitter.instruction("b.ge __rt_fopen_uw_done");                             // no registered wrapper matched
    emitter.instruction("add x12, x10, x11, lsl #5");                           // slot base = table + index * 32
    emitter.instruction("ldr x13, [x12]");                                      // stored protocol pointer
    emitter.instruction("cbz x13, __rt_fopen_uw_slot_next");                    // empty slot — skip it
    emitter.instruction("ldr x14, [x12, #8]");                                  // stored protocol length
    emitter.instruction("cmp x14, x9");                                         // does the stored length match the scheme length?
    emitter.instruction("b.ne __rt_fopen_uw_slot_next");                        // length mismatch — try the next slot
    emitter.instruction("mov x15, #0");                                         // byte compare index
    emitter.label("__rt_fopen_uw_bytes");
    emitter.instruction("cmp x15, x9");                                         // compared every protocol byte?
    emitter.instruction("b.ge __rt_fopen_uw_match");                            // full match — dispatch into the user wrapper class
    emitter.instruction("ldrb w16, [x13, x15]");                                // stored protocol byte
    emitter.instruction("ldrb w17, [x1, x15]");                                 // path scheme byte
    emitter.instruction("orr w16, w16, #0x20");                                 // ASCII case-fold: php matches schemes case-insensitively
    emitter.instruction("orr w17, w17, #0x20");                                 // fold the path byte the same way
    emitter.instruction("cmp w16, w17");                                        // do the bytes match?
    emitter.instruction("b.ne __rt_fopen_uw_slot_next");                        // protocol byte differs — try the next slot
    emitter.instruction("add x15, x15, #1");                                    // advance the compare index
    emitter.instruction("b __rt_fopen_uw_bytes");                               // continue comparing bytes
    emitter.label("__rt_fopen_uw_slot_next");
    emitter.instruction("add x11, x11, #1");                                    // advance the slot index
    emitter.instruction("b __rt_fopen_uw_slot");                                // continue scanning slots
    emitter.label("__rt_fopen_uw_done");

    // -- save mode string for later parsing --
    emitter.instruction("stp x3, x4, [sp, #16]");                               // save mode ptr and len on stack

    // -- null-terminate the filename via __rt_cstr --
    emitter.instruction("bl __rt_path_cstr");                                   // convert filename to C string, x0=cstr path
    emitter.instruction("str x0, [sp, #0]");                                    // save null-terminated path pointer

    // -- refuse plain paths while the file:// wrapper is unregistered --
    // stream_wrapper_unregister("file") must actually stop opens, otherwise the
    // call reports success and changes nothing. The bit is derived from the wrapper table by
    // `file_wrapper_mask_bit`.
    //
    // AFTER the path is null-terminated, and to an arm of its own. It used to sit before both and
    // branch straight into `__rt_fopen_fail`, which reads the NUL-terminated path from `[sp, #0]`
    // and an errno from x0 — neither of which exists yet there. The errno came out as the
    // uninitialised register (`Unknown error: 35229128`) and the path as an uninitialised frame
    // slot, which on `linux-aarch64` was a wild pointer and SEGFAULTED the whole program.
    abi::emit_symbol_address(emitter, "x9", "_disabled_builtin_wrappers");
    emitter.instruction("ldr x10, [x9]");                                       // disabled built-in mask
    emitter.instruction(&format!("tst x10, #{}", file_wrapper_mask_bit()));     // is file:// unregistered?
    emitter.instruction("b.ne __rt_fopen_wrapper_disabled");                    // php words this one itself

    // -- parse mode string to derive open() flags --
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // reload mode ptr and len
    emitter.instruction("cmp x4, #0");                                          // reject an empty fopen() mode before reading the first byte
    emitter.instruction("b.eq __rt_fopen_bad_mode");                            // php words the empty mode too: it prints `' as the value
    emitter.instruction("ldrb w9, [x3]");                                       // load first character of mode string

    // -- check for 'r' mode --
    emitter.instruction("cmp w9, #0x72");                                       // compare with 'r'
    emitter.instruction("b.ne __rt_fopen_check_w");                             // if not 'r', check for 'w'
    emitter.instruction("mov x1, #0");                                          // O_RDONLY = 0
    emitter.instruction("b __rt_fopen_check_plus");                             // proceed to check for '+' modifier

    // -- check for 'w' mode --
    emitter.label("__rt_fopen_check_w");
    emitter.instruction("cmp w9, #0x77");                                       // compare with 'w'
    emitter.instruction("b.ne __rt_fopen_check_a");                             // if not 'w', check for 'a'
    emitter.instruction(&format!("mov x1, #0x{:X}", emitter.platform.o_wronly_creat_trunc())); // O_WRONLY|O_CREAT|O_TRUNC
    emitter.instruction("b __rt_fopen_check_plus");                             // proceed to check for '+' modifier

    // -- check for 'a' mode (append) --
    emitter.label("__rt_fopen_check_a");
    emitter.instruction("cmp w9, #0x61");                                       // compare with 'a'
    emitter.instruction("b.ne __rt_fopen_check_c");                             // if not 'a', check for 'c'
    emitter.instruction(&format!("mov x1, #0x{:X}", emitter.platform.o_wronly_creat_append())); // O_WRONLY|O_CREAT|O_APPEND
    emitter.instruction("b __rt_fopen_check_plus");                             // proceed to check for '+' modifier

    // -- check for 'c' mode (create or open, never truncate) --
    emitter.label("__rt_fopen_check_c");
    emitter.instruction("cmp w9, #0x63");                                       // compare with 'c'
    emitter.instruction("b.ne __rt_fopen_check_x");                             // if not 'c', check for 'x'
    emitter.instruction(&format!("mov x1, #0x{:X}", emitter.platform.o_wronly_creat())); // O_WRONLY|O_CREAT
    emitter.instruction("b __rt_fopen_check_plus");                             // proceed to check for '+' modifier

    // -- check for 'x' mode (create exclusively) --
    emitter.label("__rt_fopen_check_x");
    emitter.instruction("cmp w9, #0x78");                                       // compare with 'x'
    emitter.instruction("b.ne __rt_fopen_bad_mode");                            // reject unsupported fopen() mode letters
    emitter.instruction(&format!("mov x1, #0x{:X}", emitter.platform.o_wronly_creat_excl())); // O_WRONLY|O_CREAT|O_EXCL
    // fall through to check_plus

    // -- a '+' anywhere in the mode enables read+write --
    // PHP looks for the character across the whole mode, so `rb+` upgrades exactly like `r+`;
    // inspecting only the second byte left `rb+` read-only and its writes silently failing.
    emitter.label("__rt_fopen_check_plus");
    emitter.instruction("mov x10, #0");                                         // index of the mode byte under inspection
    emitter.label("__rt_fopen_plus_scan");
    emitter.instruction("cmp x10, x4");                                         // scanned the whole mode string?
    emitter.instruction("b.ge __rt_fopen_check_cloexec");                       // no '+' present: keep the base flags
    emitter.instruction("ldrb w11, [x3, x10]");                                 // load one mode byte
    emitter.instruction("cmp w11, #0x2B");                                      // compare with '+'
    emitter.instruction("b.eq __rt_fopen_plus_found");                          // upgrade the access mode
    emitter.instruction("add x10, x10, #1");                                    // advance to the next mode byte
    emitter.instruction("b __rt_fopen_plus_scan");                              // keep scanning
    emitter.label("__rt_fopen_plus_found");
    // -- upgrade to O_RDWR: clear O_RDONLY/O_WRONLY bits, set O_RDWR --
    emitter.instruction("and x1, x1, #0xFFFFFFFFFFFFFFFC");                     // clear lowest 2 bits (O_RDONLY/O_WRONLY)
    emitter.instruction("orr x1, x1, #0x2");                                    // set O_RDWR flag

    // -- an 'e' anywhere in the mode asks for a descriptor that does not survive exec --
    // php-src's plain-files wrapper adds O_CLOEXEC for it, and searches the WHOLE mode the same
    // way it searches for '+', so `rbe` and `a+e` count. The bit changes nothing this process
    // can see — only what a child of `proc_open()` inherits — which is why it is pinned by an
    // assertion on the emitted assembly rather than by running a program.
    emitter.label("__rt_fopen_check_cloexec");
    emitter.instruction("mov x10, #0");                                         // index of the mode byte under inspection
    emitter.label("__rt_fopen_cloexec_scan");
    emitter.instruction("cmp x10, x4");                                         // scanned the whole mode string?
    emitter.instruction("b.ge __rt_fopen_do_open");                             // no 'e' present: keep the flags as they are
    emitter.instruction("ldrb w11, [x3, x10]");                                 // load one mode byte
    emitter.instruction("cmp w11, #0x65");                                      // compare with 'e'
    emitter.instruction("b.eq __rt_fopen_cloexec_found");                       // add the close-on-exec flag
    emitter.instruction("add x10, x10, #1");                                    // advance to the next mode byte
    emitter.instruction("b __rt_fopen_cloexec_scan");                           // keep scanning
    emitter.label("__rt_fopen_cloexec_found");
    emitter.instruction(&format!("mov x12, #0x{:X}", emitter.platform.o_cloexec())); // O_CLOEXEC
    emitter.instruction("orr x1, x1, x12");                                     // set it alongside the access mode

    // -- perform the open syscall --
    emitter.label("__rt_fopen_do_open");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload null-terminated path
    emitter.instruction("mov x2, #0x1A4");                                      // file mode 0644 (octal)
    emitter.syscall(5);

    // -- check if open failed --
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: check if return value is negative
    }
    emitter.instruction(&emitter.platform.branch_on_syscall_success("__rt_fopen_opened")); // branch if syscall succeeded
    emitter.label("__rt_fopen_fail");
    // php-src names the path and the reason. x0 still carries the failed syscall result and
    // the NUL-terminated path is at [sp, #0]; the two platforms report the failure
    // differently, so the errno is normalised here rather than inside the composer.
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("neg x3, x0");                                      // Linux answers -errno
    } else {
        emitter.instruction("mov x3, x0");                                      // macOS answers the errno itself
    }
    // php-src warns TWICE when the scheme names no wrapper: first that the wrapper is missing,
    // then the ordinary failed-open line. The order matters and the missing-wrapper line is the
    // one that says WHY, so it goes first. The helper is silent for any path a wrapper claims.
    emitter.instruction("str x3, [sp, #-16]!");                                 // the errno survives the extra warning
    emitter.instruction("ldr x2, [sp, #16]");                                   // the null-terminated path
    abi::emit_symbol_address(emitter, "x0", "_uww_name_fopen");
    emitter.instruction(&format!("mov x1, #{}", "fopen".len()));                // bare callee name
    emit_published_name_aarch64(emitter, "__rt_fopen_uww_named");
    emitter.instruction("bl __rt_unknown_wrapper_warning");                     // call __rt_unknown_wrapper_warning
    emitter.instruction("ldr x3, [sp], #16");                                   // restore the errno
    emitter.instruction("ldr x2, [sp, #0]");                                    // the null-terminated path
    abi::emit_symbol_address(emitter, "x0", "_diag_open_failed_fopen_prefix");
    emitter.instruction(&format!("mov x1, #{}", "Warning: fopen(".len()));      // prefix length
    emit_published_prefix_aarch64(emitter, "__rt_fopen_open_named");
    emitter.instruction("bl __rt_open_failed_warning");                         // call __rt_open_failed_warning
    emitter.instruction("mov x0, #-1");                                         // return -1 to indicate failure
    emitter.instruction("b __rt_fopen_return");                                 // skip eof-flag reset on failed opens

    // -- the file:// wrapper is unregistered: php words this one itself --
    // MEASURED on `php -n` 8.5.6 after `stream_wrapper_unregister("file")`, TWO lines:
    //   Warning: fopen(): file:// wrapper is disabled in the server configuration
    //   Warning: fopen(uw.txt): Failed to open stream: no suitable wrapper could be found
    // The second is the ordinary failed-open line with a fixed reason where a `strerror` text
    // normally goes, so it goes through `__rt_open_failed_reason_warning` rather than through
    // `__rt_open_failed_warning`, which would call `strerror` on an errno that never happened.
    emitter.label("__rt_fopen_wrapper_disabled");
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_wrapper_disabled");
    emitter.instruction(&format!(
        "mov x2, #{}",
        FOPEN_WRAPPER_DISABLED_MESSAGE.len()
    ));                                                                         // the wrapper line, byte length
    emitter.instruction("bl __rt_diag_warning");                                // call __rt_diag_warning
    emitter.instruction("ldr x0, [sp, #0]");                                    // the NUL-terminated path
    emitter.instruction("bl __rt_path_diag_name");                              // php names what the program wrote
    emitter.instruction("mov x2, x0");                                          // straight into the composer's path register
    abi::emit_symbol_address(emitter, "x0", "_diag_open_failed_fopen_prefix");
    emitter.instruction(&format!("mov x1, #{}", "Warning: fopen(".len()));      // prefix length
    abi::emit_symbol_address(emitter, "x3", "_diag_no_suitable_wrapper");
    emitter.instruction(&format!("mov x4, #{}", NO_SUITABLE_WRAPPER_REASON.len())); // move the value
    emitter.instruction("bl __rt_open_failed_reason_warning");                  // call __rt_open_failed_reason_warning
    emitter.instruction("mov x0, #-1");                                         // the caller boxes PHP false
    emitter.instruction("b __rt_fopen_return");                                 // branch to __rt_fopen_return

    // -- a mode php refuses outright: no syscall ran, so there is no errno to describe --
    // php-src's `_php_stream_fopen` reports this through `php_stream_wrapper_log_error`, which the
    // generic caller prints after "Failed to open stream: ":
    //   Warning: fopen(/tmp/x): Failed to open stream: `z' is not a valid mode for fopen
    // Sharing `__rt_fopen_fail` fed it a PATH POINTER where it expected an errno, so the line read
    // `Unknown error: 80792944`, and it also dragged in the unknown-wrapper line, which php does
    // not print here: the wrapper resolved fine, the MODE did not.
    emitter.label("__rt_fopen_bad_mode");
    // php resolves the WRAPPER before it parses the mode, so an unknown scheme is still named
    // first and the mode line follows it. Measured: `fopen("nosuch://host/x","z")` prints the
    // missing-wrapper line AND the mode line, while `fopen("/tmp/x","z")` prints the mode line
    // alone — the helper is silent for any path a wrapper claims, which is what keeps them apart.
    emitter.instruction("stp x3, x4, [sp, #-16]!");                             // the mode survives the extra warning
    emitter.instruction("ldr x2, [sp, #16]");                                   // the null-terminated path, one push further down
    abi::emit_symbol_address(emitter, "x0", "_uww_name_fopen");
    emitter.instruction(&format!("mov x1, #{}", "fopen".len()));                // bare callee name
    emitter.instruction("bl __rt_unknown_wrapper_warning");                     // call __rt_unknown_wrapper_warning
    emitter.instruction("ldp x3, x4, [sp], #16");                               // restore the mode pair
    emitter.instruction("ldr x0, [sp, #0]");                                    // the NUL-terminated path
    emitter.instruction("mov x1, x3");                                          // the mode php quotes straight back
    emitter.instruction("mov x2, x4");                                          // move the value
    emitter.instruction("bl __rt_fopen_bad_mode_warning");                      // call __rt_fopen_bad_mode_warning
    emitter.instruction("mov x0, #-1");                                         // the caller boxes PHP false
    emitter.instruction("b __rt_fopen_return");                                 // branch to __rt_fopen_return

    // -- silent-fail entry for user-registered wrappers (no warning) --
    emitter.label("__rt_fopen_silent_fail");
    emitter.instruction("mov x0, #-1");                                         // return -1 without emitting a warning
    emitter.instruction("b __rt_fopen_return");                                 // share the common return path

    // -- user-wrapper dispatch: matched scheme, x12 = wrapper slot base --
    //    Stack scratch layout below the fopen frame:
    //      [sp, #0]  path ptr
    //      [sp, #8]  path len
    //      [sp, #16] mode ptr
    //      [sp, #24] mode len
    //      [sp, #32] obj ptr (from __rt_new_by_name)
    //      [sp, #40] handle slot index
    //      [sp, #48] stream_open ptr (saved across blr)
    //      [sp, #56] stream_open boxed-result flag
    //      [sp, #64] the caller's filter-suppression depth, parked across the wrapper's PHP
    //
    // The parked depth has its OWN slot: it used to share #56 with the boxed-result flag, which
    // is stored before the handle-slot scan and read after the stand-down, so the dispatch read
    // the depth as the flag. A filtered open (depth 1) then unboxed a raw boolean and faulted.
    emitter.label("__rt_fopen_uw_match");
    emitter.instruction("sub sp, sp, #80");                                     // reserve wrapper-dispatch scratch below the fopen frame
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save path ptr/len across __rt_new_by_name and stream_open
    emitter.instruction("stp x3, x4, [sp, #16]");                               // save mode ptr/len across __rt_new_by_name and stream_open
    emitter.instruction("str xzr, [sp, #32]");                                  // pre-initialise the obj slot to 0 so the fail path can tell whether an object was allocated

    // -- instantiate the wrapper class via __rt_new_by_name --
    emitter.instruction("ldr x1, [x12, #16]");                                  // wrapper class name pointer from the registry slot
    emitter.instruction("ldr x2, [x12, #24]");                                  // wrapper class name length from the registry slot
    emitter.instruction("bl __rt_new_by_name");                                 // returns obj pointer in x0, or 0 when the class is unknown
    emitter.instruction("bl __rt_user_wrapper_construct");                      // php constructs before it asks
    emitter.instruction("cbz x0, __rt_fopen_uw_unconstructible");               // php words this one: "operation failed"
    emitter.instruction("str x0, [sp, #32]");                                   // save the wrapper object pointer for later

    // -- inject PHP's selected stream context into a declared `$context` property --
    emitter.instruction("ldr x9, [x0]");                                        // load the wrapper class id
    abi::emit_symbol_address(emitter, "x10", "_user_wrapper_vtable_ptrs");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // load this class's wrapper vtable
    emitter.instruction(&format!(
        "ldr x11, [x10, #{}]", USER_WRAPPER_VTABLE_CONTEXT_OFFSET
    ));                                                                         // the context-property offset PLUS ONE, in its own quad
    emitter.instruction("cbz x11, __rt_fopen_uw_context_dynamic");              // zero means undeclared; php invents the property and deprecates it
    emitter.instruction("sub x11, x11, #1");                                    // recover the real offset, which may legitimately be zero
    abi::emit_symbol_address(emitter, "x9", "_stream_current_context_handle");
    emitter.instruction("ldr x1, [x9]");                                        // load the borrowed context selected by fopen lowering
    emitter.instruction("cbz x1, __rt_fopen_uw_context_done");                  // callers outside fopen may have no selected context bridge
    emitter.instruction("str x11, [sp, #56]");                                  // preserve the property offset across Mixed boxing
    emitter.instruction("str x1, [sp, #40]");                                   // preserve the selected context while releasing the old property cell
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the wrapper object pointer
    emitter.instruction("ldr x0, [x9, x11]");                                   // load the previous boxed Mixed context property
    // An UNTYPED `public $context;` is initialised by its class prologue to the in-band tagged
    // null, not to a cell pointer — the two spellings of the same PHP-null differ only in
    // elephc's own representation. Freeing that sentinel dereferences `PHP_INT_MAX - 1`.
    abi::emit_load_int_immediate(emitter, "x12", crate::codegen_support::sentinels::NULL_SENTINEL);
    emitter.instruction("cmp x0, x12");                                         // compare against the expected value
    emitter.instruction("b.eq __rt_fopen_uw_context_box");                      // nothing owned yet: skip the release
    emitter.instruction("bl __rt_mixed_free_deep");                             // release the replaced property's owned Mixed cell
    emitter.label("__rt_fopen_uw_context_box");
    emitter.instruction("ldr x1, [sp, #40]");                                   // reload the selected context handle for boxing
    emitter.instruction("mov x0, #9");                                          // runtime tag 9 = resource
    emitter.instruction("mov x2, #9");                                          // resource kind 9 = stream context
    emitter.instruction("bl __rt_mixed_from_value");                            // box and retain the context for wrapper-object ownership
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the wrapper object pointer
    emitter.instruction("ldr x10, [sp, #56]");                                  // reload the declared context-property offset
    emitter.instruction("str x0, [x9, x10]");                                   // transfer the owned Mixed context cell into `$this->context`
    // Property slots are 16 bytes: the value word at the declared offset and the typed-property
    // initialization marker at offset + 8. A declared `mixed $context;` without a default starts
    // with the UNINITIALIZED sentinel there, so writing only the value left every read raising
    // "must not be accessed before initialization" even though the engine had just filled it.
    emitter.instruction("add x10, x10, #8");                                    // the slot's initialization marker
    emitter.instruction("str xzr, [x9, x10]");                                  // the engine wrote the property: mark it initialized
    emitter.instruction("b __rt_fopen_uw_context_done");                        // branch to __rt_fopen_uw_context_done
    emitter.label("__rt_fopen_uw_context_dynamic");
    emitter.instruction("ldr x0, [sp, #32]");                                   // the wrapper object
    emitter.instruction("ldr x0, [x0]");                                        // its class id names the property's owner
    emitter.instruction("bl __rt_dynamic_context_deprecation");                 // call __rt_dynamic_context_deprecation
    emitter.label("__rt_fopen_uw_context_done");

    // -- assign the engine-owned `$context` property before stream_open --
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the wrapper object
    emitter.instruction("ldr x9, [x0]");                                        // class id stored at the object head
    abi::emit_symbol_address(emitter, "x10", "_user_wrapper_context_ptrs");     // per-class context initializer table
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // resolve the class's public __set initializer
    emitter.instruction("cbz x10, __rt_fopen_uw_context_set_done");             // no __set → nothing observes the write
    emitter.instruction("blr x10");                                             // invoke __set("context", null)
    emitter.label("__rt_fopen_uw_context_set_done");
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the wrapper object for stream_open dispatch

    // -- look up stream_open in the per-class user-wrapper vtable (slot 0) --
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the wrapper object after optional context boxing
    emitter.instruction("ldr x9, [x0]");                                        // class_id stored at the head of every wrapper object
    abi::emit_symbol_address(emitter, "x10", "_user_wrapper_vtable_ptrs");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // per-class user-wrapper vtable for the resolved class
    emitter.instruction(&format!("ldr x13, [x10, #{}]", USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET)); // boxed-result mask, read before x10 is reused
    emitter.instruction("and x13, x13, #1");                                    // stream_open is slot 0, so its mask bit is bit 0
    emitter.instruction("str x13, [sp, #56]");                                  // save the flag across the handle-slot scan and the call
    emitter.instruction("ldr x11, [x10]");                                      // load the stream_open method pointer from slot 0
    emitter.instruction("cbz x11, __rt_fopen_uw_fail");                         // class did not implement stream_open → silent fail
    emitter.instruction("str x11, [sp, #48]");                                  // save stream_open ptr across the upcoming blr

    // -- reserve a stream-handle slot, growing the table on demand --
    // PHP places no limit on simultaneously open wrapper streams, so the only
    // failure left is heap exhaustion, reported as -1.
    emitter.instruction("bl __rt_user_wrapper_handles_reserve");                // x0 = free handle slot (-1 on heap exhaustion)
    emitter.instruction("cmp x0, #0");                                          // did the reservation fail?
    emitter.instruction("b.lt __rt_fopen_uw_fail");                             // silent fail (obj is freed on the shared fail path)
    emitter.instruction("str x0, [sp, #40]");                                   // save the allocated handle slot index

    // -- stand the FILTER suppression down for the length of the wrapper's PHP --
    // A `php://filter/...` open silences its inner opener, and for a user-wrapper resource the
    // inner opener IS this dispatch. php-src silences that open by dropping `REPORT_ERRORS` from
    // the flags it hands down, which reaches the open's own diagnostics and stops there: PHP
    // running inside `stream_open` warns exactly as it would anywhere else. Holding the scope
    // across the call instead swallowed every one of those warnings. `@` is a DIFFERENT counter
    // and is deliberately left standing, so `@fopen("php://filter/...")` is still silent
    // throughout — including here.
    abi::emit_symbol_address(emitter, "x9", "_php_filter_suppression");
    emitter.instruction("ldr x10, [x9]");                                       // the filter scope this open is holding
    emitter.instruction("str x10, [sp, #64]");                                  // park it in the slot that belongs to it
    emitter.instruction("str xzr, [x9]");                                       // the wrapper's PHP warns in php's own words

    // -- call stream_open(obj, path, mode, options=0) --
    emitter.instruction("ldr x0, [sp, #32]");                                   // $this = wrapper object
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // path ptr/len → string-arg pair 1
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // mode ptr/len → string-arg pair 2
    emitter.instruction("mov x5, #0");                                          // options = 0 (PHP STREAM_USE_PATH/REPORT_ERRORS unused in v1)
    // -- 5th arg `?string &$opened_path` (Tier 2.2): address of a 16-byte
    //    scratch slot, zero'd just before the call. The wrapper may write to
    //    this slot via the PHP-faithful by-reference signature; elephc does
    //    not read the value back. --
    abi::emit_symbol_address(emitter, "x6", "_stream_open_opened_path_scratch");
    emitter.instruction("stp xzr, xzr, [x6]");                                  // zero the opened_path scratch slot before the call
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload stream_open method pointer
    emitter.instruction("ldr x13, [sp, #56]");                                  // reload the boxed-result flag
    emitter.instruction("tbnz x13, #0, __rt_fopen_uw_boxed");                   // an undeclared return type arrives boxed
    emitter.instruction("blr x11");                                             // invoke stream_open on the wrapper object
    emitter.instruction("b __rt_fopen_uw_called");                              // the declared shape needs no conversion
    emitter.label("__rt_fopen_uw_boxed");
    emitter.instruction("blr x11");                                             // invoke stream_open; x0 = owned Mixed cell
    emitter.instruction("bl __rt_wrapper_unbox_int");                           // x0 = the boolean, reference released
    emitter.label("__rt_fopen_uw_called");
    // Back in runtime code: the enclosing filtered open is owed its scope again, and it is owed
    // it BEFORE the fail branch, whose silent -1 the filter's own failed-open line replaces.
    // x9/x10 only, so the boolean `stream_open` returned survives in x0.
    abi::emit_symbol_address(emitter, "x9", "_php_filter_suppression");
    emitter.instruction("ldr x10, [sp, #64]");                                  // the parked filter scope
    emitter.instruction("str x10, [x9]");                                       // republish it for the rest of the open
    emitter.instruction("cbz x0, __rt_fopen_uw_fail");                          // stream_open returned false → silent fail (obj is freed on the shared fail path)

    // -- success: store obj in the handle slot and return the synthetic fd --
    emitter.instruction("ldr x12, [sp, #40]");                                  // reload the handle slot index
    emitter.instruction("ldr x13, [sp, #32]");                                  // reload the wrapper object pointer
    super::emit_load_handles_base(emitter, "x10");
    emitter.instruction("str x13, [x10, x12, lsl #3]");                         // _user_wrapper_handles[slot] = obj
    emitter.instruction("mov x0, #0x4000");                                     // low 16 bits of USER_WRAPPER_FD_BASE = 0x40000000
    emitter.instruction("lsl x0, x0, #16");                                     // shift into bits 30..16 to form 0x40000000
    emitter.instruction("orr x0, x0, x12");                                     // synthetic fd = USER_WRAPPER_FD_BASE | slot index
    emitter.instruction("add sp, sp, #80");                                     // release the wrapper-dispatch scratch
    emitter.instruction("b __rt_fopen_return");                                 // share the common return path

    // php names the WHOLE url and the caller, then its own generic reason. The path is still in
    // the dispatch scratch, and the caller's `Warning: <fn>(` prefix was published by the
    // lowering — the same pair `php://filter`'s failed open already composes.
    emitter.label("__rt_fopen_uw_unconstructible");
    abi::emit_symbol_address(emitter, "x1", "_diag_open_failed_fopen_prefix");
    emitter.instruction(&format!("mov x2, #{}", "Warning: fopen(".len()));      // move the value
    abi::emit_symbol_address(emitter, "x9", "_pwo_callee_prefix_ptr");
    emitter.instruction("ldr x10, [x9]");                                       // load the field
    emitter.instruction("cbz x10, __rt_fopen_uw_prefix_ready");                 // nobody published: it is fopen
    emitter.instruction("mov x1, x10");                                         // move the value
    abi::emit_symbol_address(emitter, "x9", "_pwo_callee_prefix_len");
    emitter.instruction("ldr x2, [x9]");                                        // load the field
    emitter.label("__rt_fopen_uw_prefix_ready");
    emitter.instruction("bl __rt_diag_warning");                                // call __rt_diag_warning
    emitter.instruction("ldr x1, [sp, #0]");                                    // the url the program wrote, whole
    emitter.instruction("ldr x2, [sp, #8]");                                    // load the field
    emitter.instruction("bl __rt_diag_warning");                                // call __rt_diag_warning
    abi::emit_symbol_address(emitter, "x1", "_fgc_filter_fail_tail");           // "): Failed to open stream: operation failed\n"
    emitter.instruction(&format!(
        "mov x2, #{}",
        crate::codegen_support::runtime::data::FGC_FILTER_FAIL_TAIL.len()
    ));                                                                         // emit the instruction
    emitter.instruction("bl __rt_diag_warning");                                // call __rt_diag_warning

    emitter.label("__rt_fopen_uw_fail");
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the wrapper object pointer (or 0 if instantiation never happened)
    emitter.instruction("cbz x0, __rt_fopen_uw_fail_release");                  // no object to release — skip the deep-free
    emitter.instruction("bl __rt_decref_object");                               // consume the failed wrapper owner and preserve any destructor-retained alias
    emitter.label("__rt_fopen_uw_fail_release");
    emitter.instruction("add sp, sp, #80");                                     // release the wrapper-dispatch scratch before falling into the shared silent-fail path
    emitter.instruction("b __rt_fopen_silent_fail");                            // share the existing -1 return

    // -- restore frame and return fd in x0 --
    emitter.label("__rt_fopen_opened");
    emitter.label("__rt_fopen_return");
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller with fd in x0
}

/// Emits the x86_64 Linux variant of `__rt_fopen`.
/// Accepts filename (rdi=ptr, rsi=len) and mode (rax=ptr, rdx=len) as ElephC string registers,
/// converts both to null-terminated C strings via `__rt_cstr`/`__rt_cstr2`, parses the mode character
/// to derive Linux `open()` flags, calls libc `open()`, and returns the file descriptor in rax
/// (or -1 on failure). Clears the EOF flag entry for the newly opened descriptor before returning.
///
/// # Call-ABI
/// - Filename: rdi=pointer, rsi=length
/// - Mode: rax=pointer, rdx=length (ElephC string registers, caller-preserved across `__rt_cstr`)
/// - Returns: rax=fd or -1
fn emit_fopen_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fopen ---");
    emitter.label_global("__rt_fopen");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer while fopen() uses stack locals for path and mode parsing
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the temporary pathname and mode spill slots
    emitter.instruction("sub rsp, 32");                                         // reserve aligned stack space for the saved mode pair, cstring path, and cstring mode pointers

    // -- recognise user-registered stream wrappers before opening a real file --
    emitter.instruction(&format!("mov r9d, {}", MIN_WRAPPER_SCHEME_LEN));       // wrapper scheme scan index: a one-letter scheme is never a wrapper
    emitter.label("__rt_fopen_uw_scan_x86");
    emitter.instruction("lea r10, [r9 + 3]");                                   // need three bytes for the \"://\" marker
    emitter.instruction("cmp r10, rdx");                                        // do enough bytes remain in the path?
    emitter.instruction("jg __rt_fopen_uw_done_x86");                           // no scheme separator found in the path
    emitter.instruction("movzx r11d, BYTE PTR [rax + r9]");                     // load the candidate \":\" byte
    emitter.instruction("cmp r11b, 58");                                        // is it ':'?
    emitter.instruction("jne __rt_fopen_uw_next_x86");                          // not the start of the scheme marker
    emitter.instruction("lea r12, [r9 + 1]");                                   // index of the first '/'
    emitter.instruction("movzx r11d, BYTE PTR [rax + r12]");                    // load the candidate first '/' byte
    emitter.instruction("cmp r11b, 47");                                        // is it '/'?
    emitter.instruction("jne __rt_fopen_uw_next_x86");                          // not the scheme marker
    emitter.instruction("lea r12, [r9 + 2]");                                   // index of the second '/'
    emitter.instruction("movzx r11d, BYTE PTR [rax + r12]");                    // load the candidate second '/' byte
    emitter.instruction("cmp r11b, 47");                                        // is it '/'?
    emitter.instruction("jne __rt_fopen_uw_next_x86");                          // not the scheme marker
    emitter.instruction("jmp __rt_fopen_uw_check_wrappers_x86");                // \"://\" found at r9 — check the registrations
    emitter.label("__rt_fopen_uw_next_x86");
    emitter.instruction("inc r9");                                              // advance the scan index
    emitter.instruction("jmp __rt_fopen_uw_scan_x86");                          // keep scanning for the scheme marker

    emitter.label("__rt_fopen_uw_check_wrappers_x86");
    super::emit_load_table_base(emitter, "r10");                 // wrapper table base
    emitter.instruction("xor r11, r11");                                        // wrapper slot index
    emitter.label("__rt_fopen_uw_slot_x86");
    super::emit_load_table_cap(emitter, "r12");
    emitter.instruction("cmp r11, r12");                                        // checked every allocated wrapper slot?
    emitter.instruction("jge __rt_fopen_uw_done_x86");                          // no registered wrapper matched
    emitter.instruction("mov r12, r11");                                        // copy the slot index for scaling
    emitter.instruction("shl r12, 5");                                          // slot offset = index * 32
    emitter.instruction("add r12, r10");                                        // slot base = table + offset
    emitter.instruction("mov r13, QWORD PTR [r12]");                            // stored protocol pointer
    emitter.instruction("test r13, r13");                                       // is this slot empty?
    emitter.instruction("jz __rt_fopen_uw_slot_next_x86");                      // skip empty slots
    emitter.instruction("mov r14, QWORD PTR [r12 + 8]");                        // stored protocol length
    emitter.instruction("cmp r14, r9");                                         // does the stored length match the scheme length?
    emitter.instruction("jne __rt_fopen_uw_slot_next_x86");                     // length mismatch — try the next slot
    emitter.instruction("xor r15, r15");                                        // byte compare index
    emitter.label("__rt_fopen_uw_bytes_x86");
    emitter.instruction("cmp r15, r9");                                         // compared every protocol byte?
    emitter.instruction("jge __rt_fopen_uw_match_x86");                         // full match — dispatch into the user wrapper class
    emitter.instruction("movzx ecx, BYTE PTR [r13 + r15]");                     // stored protocol byte
    emitter.instruction("movzx r8d, BYTE PTR [rax + r15]");                     // path scheme byte
    emitter.instruction("or cl, 0x20");                                         // ASCII case-fold: php matches schemes case-insensitively
    emitter.instruction("or r8b, 0x20");                                        // fold the path byte the same way
    emitter.instruction("cmp cl, r8b");                                         // do the bytes match?
    emitter.instruction("jne __rt_fopen_uw_slot_next_x86");                     // protocol byte differs — try the next slot
    emitter.instruction("inc r15");                                             // advance the compare index
    emitter.instruction("jmp __rt_fopen_uw_bytes_x86");                         // continue comparing bytes
    emitter.label("__rt_fopen_uw_slot_next_x86");
    emitter.instruction("inc r11");                                             // advance the slot index
    emitter.instruction("jmp __rt_fopen_uw_slot_x86");                          // continue scanning slots
    emitter.label("__rt_fopen_uw_done_x86");

    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the elephc mode pointer while the filename string is converted to a C string
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // preserve the elephc mode length while the filename string is converted to a C string
    emitter.instruction("call __rt_path_cstr");                                 // convert the elephc filename in rax/rdx into a null-terminated C path in rax
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the C pathname pointer for the later libc open() call

    // -- refuse plain paths while the file:// wrapper is unregistered --
    // The AArch64 helper has always done this; without it here,
    // `stream_wrapper_unregister("file")` reported success on x86_64 and then changed nothing,
    // so opens kept working. The bit is derived by `file_wrapper_mask_bit`.
    //
    // AFTER the path is null-terminated, for the reason the AArch64 arm gives: jumping into
    // `__rt_fopen_fail_x86` from here read `[rbp - 24]` before anything had written it.
    abi::emit_symbol_address(emitter, "r9", "_disabled_builtin_wrappers");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // disabled built-in mask
    emitter.instruction(&format!("test r10, {}", file_wrapper_mask_bit()));     // is file:// unregistered?
    emitter.instruction("jnz __rt_fopen_wrapper_disabled_x86");                 // php words this one itself

    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the elephc mode pointer into the standard x86_64 string-result pointer register
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload the elephc mode length into the standard x86_64 string-result length register
    emitter.instruction("call __rt_path_cstr2");                                // convert the elephc mode string into the secondary null-terminated C string buffer
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // preserve the C mode pointer for the mode-flag parser below

    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // load the C mode string pointer so fopen() can inspect the first mode byte
    emitter.instruction("movzx r11d, BYTE PTR [r10]");                          // load the first fopen() mode character to choose the base Linux open() flags
    emitter.instruction("cmp r11b, 0x72");                                      // does the mode string start with 'r' for read-only access?
    emitter.instruction("jne __rt_fopen_check_w_x86");                          // if not, fall through to the write-mode checks
    emitter.instruction("xor esi, esi");                                        // O_RDONLY = 0 for the Linux read-only fopen() path
    emitter.instruction("jmp __rt_fopen_check_plus_x86");                       // continue with the optional '+' upgrade after selecting the base flags

    emitter.label("__rt_fopen_check_w_x86");
    emitter.instruction("cmp r11b, 0x77");                                      // does the mode string start with 'w' for truncate-on-open writes?
    emitter.instruction("jne __rt_fopen_check_a_x86");                          // if not, fall through to the append-mode check
    emitter.instruction(&format!("mov esi, 0x{:X}", emitter.platform.o_wronly_creat_trunc())); // select O_WRONLY|O_CREAT|O_TRUNC for the Linux write-mode fopen() path
    emitter.instruction("jmp __rt_fopen_check_plus_x86");                       // continue with the optional '+' upgrade after selecting the base flags

    emitter.label("__rt_fopen_check_a_x86");
    emitter.instruction("cmp r11b, 0x61");                                      // does the mode string start with 'a' for append writes?
    emitter.instruction("jne __rt_fopen_check_c_x86");                          // if not, fall through to the create-mode check
    emitter.instruction(&format!("mov esi, 0x{:X}", emitter.platform.o_wronly_creat_append())); // select O_WRONLY|O_CREAT|O_APPEND for the Linux append-mode fopen() path
    emitter.instruction("jmp __rt_fopen_check_plus_x86");                       // continue with the optional '+' upgrade after selecting the base flags

    emitter.label("__rt_fopen_check_c_x86");
    emitter.instruction("cmp r11b, 0x63");                                      // does the mode string start with 'c' for create-without-truncate writes?
    emitter.instruction("jne __rt_fopen_check_x_x86");                          // if not, fall through to the exclusive-create check
    emitter.instruction(&format!("mov esi, 0x{:X}", emitter.platform.o_wronly_creat())); // select O_WRONLY|O_CREAT for the Linux create-mode fopen() path
    emitter.instruction("jmp __rt_fopen_check_plus_x86");                       // continue with the optional '+' upgrade after selecting the base flags

    emitter.label("__rt_fopen_check_x_x86");
    emitter.instruction("cmp r11b, 0x78");                                      // does the mode string start with 'x' for exclusive creation?
    emitter.instruction("jne __rt_fopen_bad_mode_x86");                         // reject unsupported fopen() mode letters, and an empty mode's NUL with them
    emitter.instruction(&format!("mov esi, 0x{:X}", emitter.platform.o_wronly_creat_excl())); // select O_WRONLY|O_CREAT|O_EXCL for the Linux exclusive-create fopen() path

    // See the AArch64 counterpart: PHP looks for '+' across the whole mode, so `rb+` upgrades
    // exactly like `r+`. The C mode string is null-terminated, which bounds the scan.
    emitter.label("__rt_fopen_check_plus_x86");
    emitter.instruction("mov r11, r10");                                        // walk the null-terminated C mode string
    emitter.label("__rt_fopen_plus_scan_x86");
    emitter.instruction("movzx eax, BYTE PTR [r11]");                           // load one mode byte
    emitter.instruction("test al, al");                                         // reached the terminator?
    emitter.instruction("jz __rt_fopen_check_cloexec_x86");                     // no '+' present: keep the base flags
    emitter.instruction("cmp al, 0x2B");                                        // does the mode string request the read-write '+' fopen() upgrade?
    emitter.instruction("je __rt_fopen_plus_found_x86");                        // upgrade the access mode
    emitter.instruction("inc r11");                                             // advance to the next mode byte
    emitter.instruction("jmp __rt_fopen_plus_scan_x86");                        // keep scanning
    emitter.label("__rt_fopen_plus_found_x86");
    emitter.instruction("and esi, 0xFFFFFFFC");                                 // clear the low access-mode bits before upgrading the Linux fopen() flags to O_RDWR
    emitter.instruction("or esi, 0x2");                                         // set O_RDWR so 'r+'/'w+'/'a+' open the file for both reading and writing

    // See the AArch64 counterpart: an 'e' anywhere in the mode adds O_CLOEXEC.
    emitter.label("__rt_fopen_check_cloexec_x86");
    emitter.instruction("mov r11, r10");                                        // walk the null-terminated C mode string again
    emitter.label("__rt_fopen_cloexec_scan_x86");
    emitter.instruction("movzx eax, BYTE PTR [r11]");                           // load one mode byte
    emitter.instruction("test al, al");                                         // reached the terminator?
    emitter.instruction("jz __rt_fopen_do_open_x86");                           // no 'e' present: keep the flags as they are
    emitter.instruction("cmp al, 0x65");                                        // does the mode ask for a close-on-exec descriptor?
    emitter.instruction("je __rt_fopen_cloexec_found_x86");                     // add the close-on-exec flag
    emitter.instruction("inc r11");                                             // advance to the next mode byte
    emitter.instruction("jmp __rt_fopen_cloexec_scan_x86");                     // keep scanning
    emitter.label("__rt_fopen_cloexec_found_x86");
    emitter.instruction(&format!("or esi, 0x{:X}", emitter.platform.o_cloexec())); // set O_CLOEXEC alongside the access mode

    emitter.label("__rt_fopen_do_open_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // pass the converted C pathname as the first libc open() argument
    emitter.instruction("mov edx, 0x1A4");                                      // pass mode 0644 for create-capable fopen() modes
    emitter.instruction("call open");                                           // open the requested file through libc open() using the parsed fopen() flags
    emitter.instruction("test eax, eax");                                       // did libc open() return a negative C int descriptor?
    emitter.instruction("jns __rt_fopen_opened_x86");                           // skip the warning when fopen() succeeded
    emitter.label("__rt_fopen_fail_x86");
    // The libc wrappers report failure through errno rather than the return value, so the
    // reason is fetched here and the composer only formats.
    emitter.instruction("call __errno_location");                               // call __errno_location
    emitter.instruction("movsxd rcx, DWORD PTR [rax]");                         // the errno to describe
    // php-src warns TWICE when the scheme names no wrapper: first that the wrapper is missing,
    // then the ordinary failed-open line. The order matters and the missing-wrapper line is the
    // one that says WHY, so it goes first. The helper is silent for any path a wrapper claims.
    emitter.instruction("push rcx");                                            // the errno survives the extra warning
    emitter.instruction("push rcx");                                            // keep rsp 16-byte aligned for the call
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // the null-terminated path
    abi::emit_symbol_address(emitter, "rdi", "_uww_name_fopen");
    emitter.instruction(&format!("mov esi, {}", "fopen".len()));                // bare callee name
    emit_published_name_x86(emitter, "__rt_fopen_uww_named_x86");
    emitter.instruction("call __rt_unknown_wrapper_warning");                   // call __rt_unknown_wrapper_warning
    emitter.instruction("pop rcx");                                             // discard the alignment copy
    emitter.instruction("pop rcx");                                             // restore the errno
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // the null-terminated path
    abi::emit_symbol_address(emitter, "rdi", "_diag_open_failed_fopen_prefix");
    emitter.instruction("mov esi, 15");                                         // prefix length
    emit_published_prefix_x86(emitter, "__rt_fopen_open_named_x86");
    emitter.instruction("call __rt_open_failed_warning");                       // call __rt_open_failed_warning
    emitter.instruction("mov rax, -1");                                         // normalize all open failures to the PHP false sentinel path
    emitter.instruction("jmp __rt_fopen_return_x86");                           // skip eof-flag reset on failed opens
    // See the AArch64 counterpart: a mode php refuses outright ran no syscall, so there is no
    // errno to describe and the unknown-wrapper line does not belong to it either. The ELEPHC
    // mode pair is still in the frame, which is what php quotes back — the `__rt_cstr2` copy has
    // no length of its own.
    emitter.label("__rt_fopen_bad_mode_x86");
    // See the AArch64 counterpart: php names an unknown wrapper first, then the mode.
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // the null-terminated path
    abi::emit_symbol_address(emitter, "rdi", "_uww_name_fopen");
    emitter.instruction(&format!("mov esi, {}", "fopen".len()));                // bare callee name
    emitter.instruction("call __rt_unknown_wrapper_warning");                   // call __rt_unknown_wrapper_warning
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // the NUL-terminated path
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // the mode php quotes straight back
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // move the value
    emitter.instruction("call __rt_fopen_bad_mode_warning");                    // call __rt_fopen_bad_mode_warning
    emitter.instruction("mov rax, -1");                                         // the caller boxes PHP false
    emitter.instruction("jmp __rt_fopen_return_x86");                           // branch to __rt_fopen_return_x86

    // See the AArch64 counterpart: php's own two lines for a path whose wrapper is unregistered.
    emitter.label("__rt_fopen_wrapper_disabled_x86");
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_wrapper_disabled");
    emitter.instruction(&format!(
        "mov esi, {}",
        FOPEN_WRAPPER_DISABLED_MESSAGE.len()
    ));                                                                         // the wrapper line, byte length
    emitter.instruction("call __rt_diag_warning");                              // call __rt_diag_warning
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // the NUL-terminated path
    emitter.instruction("call __rt_path_diag_name");                            // php names what the program wrote
    emitter.instruction("mov rdx, rax");                                        // straight into the composer's path register
    abi::emit_symbol_address(emitter, "rdi", "_diag_open_failed_fopen_prefix");
    emitter.instruction(&format!("mov esi, {}", "Warning: fopen(".len()));      // prefix length
    abi::emit_symbol_address(emitter, "rcx", "_diag_no_suitable_wrapper");
    emitter.instruction(&format!("mov r8d, {}", NO_SUITABLE_WRAPPER_REASON.len())); // move the value
    emitter.instruction("call __rt_open_failed_reason_warning");                // call __rt_open_failed_reason_warning
    emitter.instruction("mov rax, -1");                                         // the caller boxes PHP false
    emitter.instruction("jmp __rt_fopen_return_x86");                           // branch to __rt_fopen_return_x86

    emitter.label("__rt_fopen_silent_fail_x86");
    emitter.instruction("mov rax, -1");                                         // return -1 without emitting a warning (user wrapper match)
    emitter.instruction("jmp __rt_fopen_return_x86");                           // share the common return path

    // -- user-wrapper dispatch: matched scheme, r12 = wrapper slot base --
    //    Stack scratch layout below the fopen frame:
    //      [rsp + 0]  path ptr
    //      [rsp + 8]  path len
    //      [rsp + 16] mode ptr
    //      [rsp + 24] mode len
    //      [rsp + 32] obj ptr (from __rt_new_by_name)
    //      [rsp + 40] handle slot index
    //      [rsp + 48] stream_open ptr (saved across call rax)
    //      [rsp + 56] stream_open boxed-result flag
    //      [rsp + 64] the caller's filter-suppression depth, parked across the wrapper's PHP
    //
    // See the AArch64 twin: the parked depth needs its own slot, not #56's.
    emitter.label("__rt_fopen_uw_match_x86");
    emitter.instruction("sub rsp, 80");                                         // reserve wrapper-dispatch scratch below the fopen frame
    emitter.instruction("mov QWORD PTR [rsp + 0], rax");                        // save path ptr across __rt_new_by_name and stream_open
    emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                        // save path len across __rt_new_by_name and stream_open
    emitter.instruction("mov QWORD PTR [rsp + 16], rdi");                       // save mode ptr across __rt_new_by_name and stream_open
    emitter.instruction("mov QWORD PTR [rsp + 24], rsi");                       // save mode len across __rt_new_by_name and stream_open
    emitter.instruction("mov QWORD PTR [rsp + 32], 0");                         // pre-initialise the obj slot to 0 so the fail path can tell whether an object was allocated

    // -- instantiate the wrapper class via __rt_new_by_name --
    emitter.instruction("mov rax, QWORD PTR [r12 + 16]");                       // wrapper class name pointer from the registry slot
    emitter.instruction("mov rdx, QWORD PTR [r12 + 24]");                       // wrapper class name length from the registry slot
    emitter.instruction("call __rt_new_by_name");                               // returns obj pointer in rax, or 0 when the class is unknown
    emitter.instruction("call __rt_user_wrapper_construct");                    // php constructs before it asks
    emitter.instruction("test rax, rax");                                       // unknown class?
    emitter.instruction("jz __rt_fopen_uw_unconstructible_x86");                // php words this one: "operation failed"
    emitter.instruction("mov QWORD PTR [rsp + 32], rax");                       // save the wrapper object pointer for later

    // -- inject PHP's selected stream context into a declared `$context` property --
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the wrapper class id
    abi::emit_symbol_address(emitter, "r11", "_user_wrapper_vtable_ptrs");
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // load this class's wrapper vtable
    emitter.instruction(&format!(
        "mov r10, QWORD PTR [r11 + {}]", USER_WRAPPER_VTABLE_CONTEXT_OFFSET
    ));                                                                         // the context-property offset PLUS ONE, in its own quad
    emitter.instruction("test r10, r10");                                       // does the wrapper declare an injectable context property?
    emitter.instruction("jz __rt_fopen_uw_context_dynamic_x86");                // zero means undeclared; php deprecates the invented property
    emitter.instruction("sub r10, 1");                                          // recover the real offset, which may legitimately be zero
    abi::emit_symbol_address(emitter, "r11", "_stream_current_context_handle");
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // load the borrowed context selected by fopen lowering
    emitter.instruction("test rdi, rdi");                                       // did this caller publish a selected context?
    emitter.instruction("jz __rt_fopen_uw_context_done_x86");                   // callers outside fopen may have no context bridge
    emitter.instruction("mov QWORD PTR [rsp + 56], r10");                       // preserve the property offset across Mixed boxing
    emitter.instruction("mov QWORD PTR [rsp + 40], rdi");                       // preserve the selected context while releasing the old property cell
    emitter.instruction("mov r11, QWORD PTR [rsp + 32]");                       // reload the wrapper object pointer
    emitter.instruction("mov rax, QWORD PTR [r11 + r10]");                      // load the previous boxed Mixed context property
    // An UNTYPED `public $context;` is initialised by its class prologue to the in-band tagged
    // null, not to a cell pointer — the two spellings of the same PHP-null differ only in
    // elephc's own representation. Freeing that sentinel dereferences `PHP_INT_MAX - 1`.
    emitter.instruction(&format!(
        "mov r9, {}",
        crate::codegen_support::sentinels::NULL_SENTINEL
    ));                                                                         // emit the instruction
    emitter.instruction("cmp rax, r9");                                         // compare against the expected value
    emitter.instruction("je __rt_fopen_uw_context_box_x86");                    // nothing owned yet: skip the release
    emitter.instruction("call __rt_mixed_free_deep");                           // release the replaced property's owned Mixed cell
    emitter.label("__rt_fopen_uw_context_box_x86");
    emitter.instruction("mov rdi, QWORD PTR [rsp + 40]");                       // reload the selected context handle for boxing
    emitter.instruction("mov rax, 9");                                          // runtime tag 9 = resource
    emitter.instruction("mov rsi, 9");                                          // resource kind 9 = stream context
    emitter.instruction("call __rt_mixed_from_value");                          // box and retain the context for wrapper-object ownership
    emitter.instruction("mov r10, QWORD PTR [rsp + 32]");                       // reload the wrapper object pointer
    emitter.instruction("mov r11, QWORD PTR [rsp + 56]");                       // reload the declared context-property offset
    emitter.instruction("mov QWORD PTR [r10 + r11], rax");                      // transfer the owned Mixed context cell into `$this->context`
    // See the AArch64 arm: the typed-property initialization marker sits at offset + 8 and must
    // be cleared, or every read still raises the uninitialized-property fatal.
    emitter.instruction("add r11, 8");                                          // the slot's initialization marker
    emitter.instruction("mov QWORD PTR [r10 + r11], 0");                        // the engine wrote the property: mark it initialized
    emitter.instruction("jmp __rt_fopen_uw_context_done_x86");                  // branch to __rt_fopen_uw_context_done_x86
    emitter.label("__rt_fopen_uw_context_dynamic_x86");
    emitter.instruction("mov rdi, QWORD PTR [rsp + 32]");                       // the wrapper object
    emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // its class id names the property's owner
    emitter.instruction("call __rt_dynamic_context_deprecation");               // call __rt_dynamic_context_deprecation
    emitter.label("__rt_fopen_uw_context_done_x86");

    // -- assign the engine-owned `$context` property before stream_open --
    emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                       // reload the wrapper object
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class id stored at the object head
    abi::emit_symbol_address(emitter, "r11", "_user_wrapper_context_ptrs");     // per-class context initializer table
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // resolve the class's public __set initializer
    emitter.instruction("test r11, r11");                                       // no __set → nothing observes the write
    emitter.instruction("jz __rt_fopen_uw_context_set_done_x86");               // skip the initializer call
    emitter.instruction("call r11");                                            // invoke __set("context", null)
    emitter.label("__rt_fopen_uw_context_set_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                       // reload the wrapper object for stream_open dispatch

    // -- look up stream_open in the per-class user-wrapper vtable (slot 0) --
    emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                       // reload the wrapper object after optional context boxing
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class_id stored at the head of every wrapper object
    abi::emit_symbol_address(emitter, "r11", "_user_wrapper_vtable_ptrs");      // base of the per-class user-wrapper vtable pointer table
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-wrapper vtable for the resolved class
    emitter.instruction(&format!("mov r10, QWORD PTR [r11 + {}]", USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET)); // boxed-result mask, read before r11 is reused
    emitter.instruction("and r10, 1");                                          // stream_open is slot 0, so its mask bit is bit 0
    emitter.instruction("mov QWORD PTR [rsp + 56], r10");                       // save the flag across the handle-slot scan and the call
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // load the stream_open method pointer from slot 0
    emitter.instruction("test r11, r11");                                       // class did not implement stream_open?
    emitter.instruction("jz __rt_fopen_uw_fail_x86");                           // no stream_open → silent fail
    emitter.instruction("mov QWORD PTR [rsp + 48], r11");                       // save stream_open ptr across the upcoming call

    // -- reserve a stream-handle slot, growing the table on demand --
    // PHP places no limit on simultaneously open wrapper streams, so the only
    // failure left is heap exhaustion, reported as -1.
    emitter.instruction("call __rt_user_wrapper_handles_reserve");              // rax = free handle slot (-1 on heap exhaustion)
    emitter.instruction("test rax, rax");                                       // did the reservation fail?
    emitter.instruction("js __rt_fopen_uw_fail_x86");                           // silent fail (obj is freed on the shared fail path)
    emitter.instruction("mov QWORD PTR [rsp + 40], rax");                       // save the allocated handle slot index

    // -- call stream_open(obj, path, mode, options=0, opened_path_addr) --
    //    The 7th int-arg (opened_path scratch address) overflows the 6-reg
    //    SysV limit and must be passed on the stack at [rsp+0]. The 16-byte
    //    sub/add preserves rsp 16-byte alignment at the call point and
    //    shifts the dispatch scratch frame by +16 only across the call;
    //    we load r11 (stream_open ptr) BEFORE the sub so its [rsp+48]
    //    reference is still valid.
    // See the AArch64 counterpart: the FILTER suppression stands down for the wrapper's PHP,
    // and `@`'s counter is deliberately left standing. Parked before the `sub rsp, 16` below so
    // the slot is addressed the same way on both sides of the call.
    abi::emit_symbol_address(emitter, "r10", "_php_filter_suppression");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // the filter scope this open is holding
    emitter.instruction("mov QWORD PTR [rsp + 64], r11");                       // park it in the slot that belongs to it
    emitter.instruction("mov QWORD PTR [r10], 0");                              // the wrapper's PHP warns in php's own words

    emitter.instruction("mov rdi, QWORD PTR [rsp + 32]");                       // $this = wrapper object
    emitter.instruction("mov rsi, QWORD PTR [rsp + 0]");                        // path ptr
    emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                        // path len
    emitter.instruction("mov rcx, QWORD PTR [rsp + 16]");                       // mode ptr
    emitter.instruction("mov r8,  QWORD PTR [rsp + 24]");                       // mode len
    emitter.instruction("xor r9d, r9d");                                        // options = 0 (PHP STREAM_USE_PATH/REPORT_ERRORS unused in v1)
    emitter.instruction("mov r11, QWORD PTR [rsp + 48]");                       // reload stream_open method pointer before the stack shift
    abi::emit_symbol_address(emitter, "r10", "_stream_open_opened_path_scratch"); // address of the 16-byte opened_path scratch slot
    emitter.instruction("mov QWORD PTR [r10], 0");                              // zero the opened_path low half before the call
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // zero the opened_path high half before the call
    emitter.instruction("sub rsp, 16");                                         // reserve a 16-byte stack-arg slot for the 7th int arg (rsp stays 16-aligned)
    emitter.instruction("mov QWORD PTR [rsp], r10");                            // 7th arg (opened_path address) at [rsp+0]
    emitter.instruction("call r11");                                            // invoke stream_open on the wrapper object
    emitter.instruction("add rsp, 16");                                         // release the stack-arg slot
    emitter.instruction("mov r10, QWORD PTR [rsp + 56]");                       // reload the boxed-result flag
    emitter.instruction("test r10, r10");                                       // an undeclared return type arrives boxed
    emitter.instruction("jz __rt_fopen_uw_called_x86");                         // the declared shape needs no conversion
    emitter.instruction("call __rt_wrapper_unbox_int");                         // rax = the boolean, reference released
    emitter.label("__rt_fopen_uw_called_x86");
    // See the AArch64 counterpart: republish the parked scope BEFORE the fail branch. r10/r11
    // only, so the boolean `stream_open` returned survives in rax.
    abi::emit_symbol_address(emitter, "r10", "_php_filter_suppression");
    emitter.instruction("mov r11, QWORD PTR [rsp + 64]");                       // the parked filter scope
    emitter.instruction("mov QWORD PTR [r10], r11");                            // republish it for the rest of the open
    emitter.instruction("test rax, rax");                                       // did stream_open return false?
    emitter.instruction("jz __rt_fopen_uw_fail_x86");                           // stream_open returned false → silent fail (obj is freed on the shared fail path)

    // -- success: store obj in the handle slot and return the synthetic fd --
    emitter.instruction("mov r12, QWORD PTR [rsp + 40]");                       // reload the handle slot index
    emitter.instruction("mov r13, QWORD PTR [rsp + 32]");                       // reload the wrapper object pointer
    super::emit_load_handles_base(emitter, "r10");          // handle table base
    emitter.instruction("mov QWORD PTR [r10 + r12 * 8], r13");                  // _user_wrapper_handles[slot] = obj
    emitter.instruction("mov rax, 0x40000000");                                 // USER_WRAPPER_FD_BASE
    emitter.instruction("or rax, r12");                                         // synthetic fd = USER_WRAPPER_FD_BASE | slot index
    emitter.instruction("add rsp, 80");                                         // release the wrapper-dispatch scratch
    emitter.instruction("jmp __rt_fopen_return_x86");                           // share the common return path

    // See the AArch64 counterpart for the three wordings php uses here.
    emitter.label("__rt_fopen_uw_unconstructible_x86");
    abi::emit_symbol_address(emitter, "rdi", "_diag_open_failed_fopen_prefix");
    emitter.instruction(&format!("mov esi, {}", "Warning: fopen(".len()));      // move the value
    abi::emit_symbol_address(emitter, "r9", "_pwo_callee_prefix_ptr");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // move the value
    emitter.instruction("test r10, r10");                                       // test the flag or mask
    emitter.instruction("jz __rt_fopen_uw_prefix_ready_x86");                   // nobody published: it is fopen
    emitter.instruction("mov rdi, r10");                                        // move the value
    abi::emit_symbol_address(emitter, "r9", "_pwo_callee_prefix_len");
    emitter.instruction("mov rsi, QWORD PTR [r9]");                             // move the value
    emitter.label("__rt_fopen_uw_prefix_ready_x86");
    emitter.instruction("call __rt_diag_warning");                              // call __rt_diag_warning
    emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                        // the url the program wrote, whole
    emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                        // move the value
    emitter.instruction("call __rt_diag_warning");                              // call __rt_diag_warning
    abi::emit_symbol_address(emitter, "rdi", "_fgc_filter_fail_tail");
    emitter.instruction(&format!(
        "mov esi, {}",
        crate::codegen_support::runtime::data::FGC_FILTER_FAIL_TAIL.len()
    ));                                                                         // emit the instruction
    emitter.instruction("call __rt_diag_warning");                              // call __rt_diag_warning

    emitter.label("__rt_fopen_uw_fail_x86");
    emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                       // pass the owned wrapper through the private object-release convention
    emitter.instruction("test rax, rax");                                       // inspect whether wrapper instantiation produced an owner
    emitter.instruction("jz __rt_fopen_uw_fail_release_x86");                   // no object to release — skip the deep-free
    emitter.instruction("call __rt_decref_object");                             // release the failed wrapper without discarding a destructor-retained alias
    emitter.label("__rt_fopen_uw_fail_release_x86");
    emitter.instruction("add rsp, 80");                                         // release the wrapper-dispatch scratch before falling into the shared silent-fail path
    emitter.instruction("jmp __rt_fopen_silent_fail_x86");                      // share the existing -1 return

    emitter.label("__rt_fopen_opened_x86");
    emitter.instruction("cdqe");                                                // normalize the successful C int fd into the runtime's 64-bit descriptor value
    emitter.label("__rt_fopen_return_x86");

    emitter.instruction("add rsp, 32");                                         // release the temporary pathname and mode spill slots before returning the file descriptor
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the x86_64 fopen() helper completes
    emitter.instruction("ret");                                                 // return the libc open() file descriptor or negative error value in rax
}
