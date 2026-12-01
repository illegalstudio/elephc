//! Purpose:
//! Emits runtime diagnostic suppression and the stdout display writer.
//! Ordinary warnings are dispatched by the shared warning-line/handler adapter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` before PHP-visible helper emission.
//!
//! Key details:
//! - Suppression depth lives in _rt_diag_suppression and warning output must follow each target syscall ABI.
//! - When `RuntimeFeatures.diag_user_handler` is set, `__rt_diag_warning` ACCUMULATES the
//!   diagnostic instead of writing each fragment, and offers the whole message to the compiled
//!   PHP function `__elephc_diag_render` when the terminating newline arrives. That function
//!   owns PHP's dispatch rule (reporting mask, then the installed handler, then the default
//!   display); the `write(2)` here is the fallback for a diagnostic nobody took.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::abi;
use crate::codegen_support::runtime::data::fixed::RT_DIAG_BUF_BYTES;
use crate::codegen_support::RuntimeFeatures;

/// AArch64 frame bytes for the buffered diagnostic path. Holds the caller-saved registers the
/// PHP call would otherwise destroy, the flushed length, and the concat cursor. 16-aligned so
/// the `bl` into compiled PHP sees an ABI-conformant stack.
const DIAG_FRAME_BYTES: usize = 176;
/// Frame slot holding the length handed to `__elephc_diag_render`, reused by the fallback write.
const DIAG_SLOT_LENGTH: usize = 120;
/// Frame slot holding `_concat_off` across the PHP call.
const DIAG_SLOT_CONCAT: usize = 128;
/// Frame slot holding whatever `__elephc_diag_render` answered.
const DIAG_SLOT_RESULT: usize = 136;
/// Frame slot pair holding the saved frame pointer and return address.
const DIAG_SLOT_LINKAGE: usize = 160;

/// x86_64 frame bytes for the buffered diagnostic path; see [`DIAG_FRAME_BYTES`].
const DIAG_FRAME_BYTES_X86: usize = 112;

/// Emits runtime diagnostic helpers for suppression depth and warning output.
///
/// Dispatches to `emit_diagnostics_linux_x86_64` when targeting x86_64; otherwise
/// emits architecture-agnostic ARM64 diagnostic helpers inline. Each helper set
/// includes `__rt_diag_push_suppression`, `__rt_diag_pop_suppression`, and
/// `__rt_diag_write`, plus the shared `__rt_diag_warning` dispatcher.
///
/// # Arguments
/// * `emitter` - The code emitter used to append instructions and labels.
/// * `features` - Whose `diag_user_handler` bit decides whether `__rt_diag_warning` may call
///   the compiled PHP dispatch function. The call is a hard reference to a symbol only the
///   program object defines, so a build without that prelude must not emit it.
///
/// # ABI behavior
/// - `__rt_diag_push_suppression`: increments the global `_rt_diag_suppression` counter and returns.
/// - `__rt_diag_pop_suppression`: decrements the counter (guarded against underflow) and returns.
/// - `__rt_diag_write`: writes already-filtered diagnostics when suppression depth is zero.
/// - `__rt_diag_warning`: dispatches full warning lines through handlers and reporting masks.
pub(crate) fn emit_diagnostics(emitter: &mut Emitter, features: RuntimeFeatures) {
    if features.handler_state || features.eval_bridge || features.web {
        super::handler_state::emit_handler_state(emitter);
    }
    super::error_handlers::emit_error_handler_invoke(emitter);
    super::last_error::emit_last_error(emitter);
    super::warning_dispatch::emit_warning_dispatch(emitter);
    emit_set_display_errors(emitter);
    emit_fatal_write(emitter);
    emit_fatal_write_raw(emitter, features.web);
    emit_fatal_memory_limit(emitter);
    emit_fatal_capture(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_diagnostics_linux_x86_64(emitter, features);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: diagnostics ---");

    emitter.label_global("__rt_diag_push_suppression");
    abi::emit_symbol_address(emitter, "x9", "_rt_diag_suppression");
    emitter.instruction("ldr x10, [x9]");                                       // load the current nested diagnostic-suppression depth
    emitter.instruction("add x10, x10, #1");                                    // enter one additional diagnostic-suppression scope
    emitter.instruction("str x10, [x9]");                                       // publish the incremented diagnostic-suppression depth
    emitter.instruction("ret");                                                 // return to the suppressed expression wrapper

    emitter.label_global("__rt_diag_pop_suppression");
    abi::emit_symbol_address(emitter, "x9", "_rt_diag_suppression");
    emitter.instruction("ldr x10, [x9]");                                       // load the current nested diagnostic-suppression depth
    emitter.instruction("cbz x10, __rt_diag_pop_done");                         // avoid underflow if suppression scopes are already balanced
    emitter.instruction("sub x10, x10, #1");                                    // leave one diagnostic-suppression scope
    emitter.instruction("str x10, [x9]");                                       // publish the decremented diagnostic-suppression depth
    emitter.label("__rt_diag_pop_done");
    emitter.instruction("ret");                                                 // return to the expression wrapper after restoring suppression state

    emitter.label_global("__rt_diag_write");
    if emitter.phpext_output { emit_phpext_diagnostic(emitter); return; }
    abi::emit_symbol_address(emitter, "x9", "_rt_diag_suppression");
    emitter.instruction("ldr x10, [x9]");                                       // load suppression depth before deciding whether to emit the warning
    if features.diag_user_handler {
        emitter.instruction("cbz x10, __rt_diag_warning_live");                 // not inside an @ scope: consider buffering
        emitter.instruction("mov x10, xzr");
        abi::emit_store_reg_to_symbol(emitter, "x10", "_rt_diag_complete", 0);  // a dropped message must not mark the next one complete
        emitter.instruction("ret");                                             // suppress the warning while inside an active @ scope
        emitter.label("__rt_diag_warning_live");
        abi::emit_load_symbol_to_reg(emitter, "x10", "_rt_diag_dispatching", 0); // is a diagnostic already being handed to PHP?
        emitter.instruction("cbz x10, __rt_diag_warning_buffer");               // ordinary diagnostic: accumulate it for the handler
        emitter.instruction("mov x10, xzr");
        abi::emit_store_reg_to_symbol(emitter, "x10", "_rt_diag_complete", 0);  // written straight through, so nothing is pending
    } else {
        emitter.instruction("cbnz x10, __rt_diag_warning_done");                // suppress the warning while inside an active @ scope
    }
    emit_stdout_diagnostic_write_aarch64(emitter);
    emitter.label("__rt_diag_warning_done");
    emitter.instruction("ret");                                                 // return after either writing or suppressing the warning

    if features.diag_user_handler {
        emit_diag_buffered_path_aarch64(emitter);
    }
}

/// Emits `__rt_set_display_errors(mode)`: installs php's `display_errors` mode (0 off, 1 stdout,
/// 2 stderr) in the cell `__rt_diag_write` reads and answers the previous mode in the same
/// numbering. The cell encodes off as 3 so that its zero initial value means the default, stdout.
fn emit_set_display_errors(emitter: &mut Emitter) {
    emitter.label_global("__rt_set_display_errors");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cbnz x0, __rt_set_display_errors_mode");       // 1 and 2 keep their numbers
            emitter.instruction("mov x0, #3");                                  // off is encoded as 3
            emitter.label("__rt_set_display_errors_mode");
            abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_display_errors", 0); // the previous encoded mode
            abi::emit_store_reg_to_symbol(emitter, "x0", "_rt_display_errors", 0); // install the new one
            emitter.instruction("mov x0, #1");                                  // a default or stdout cell answers php's mode 1
            emitter.instruction("cmp x9, #3");                                  // 3 was off
            emitter.instruction("b.ne __rt_set_display_errors_not_off");        // anything else keeps its answer
            emitter.instruction("mov x0, #0");                                  // off is php's mode 0
            emitter.label("__rt_set_display_errors_not_off");
            emitter.instruction("cmp x9, #2");                                  // 2 was stderr
            emitter.instruction("b.ne __rt_set_display_errors_ret");            // anything else keeps its answer
            emitter.instruction("mov x0, #2");                                  // stderr is php's mode 2
            emitter.label("__rt_set_display_errors_ret");
        }
        Arch::X86_64 => {
            emitter.instruction("mov rax, rdi");                                // the requested php mode
            emitter.instruction("test rax, rax");                               // is it off?
            emitter.instruction("jnz __rt_set_display_errors_mode");            // 1 and 2 keep their numbers
            emitter.instruction("mov eax, 3");                                  // off is encoded as 3
            emitter.label("__rt_set_display_errors_mode");
            abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_display_errors", 0); // the previous encoded mode
            abi::emit_store_reg_to_symbol(emitter, "rax", "_rt_display_errors", 0); // install the new one
            emitter.instruction("mov eax, 1");                                  // a default or stdout cell answers php's mode 1
            emitter.instruction("cmp r10, 3");                                  // 3 was off
            emitter.instruction("jne __rt_set_display_errors_not_off");         // anything else keeps its answer
            emitter.instruction("xor eax, eax");                                // off is php's mode 0
            emitter.label("__rt_set_display_errors_not_off");
            emitter.instruction("cmp r10, 2");                                  // 2 was stderr
            emitter.instruction("jne __rt_set_display_errors_ret");             // anything else keeps its answer
            emitter.instruction("mov eax, 2");                                  // stderr is php's mode 2
            emitter.label("__rt_set_display_errors_ret");
        }
    }
    emitter.instruction("ret");                                                 // the previous php mode
}

/// Emits `__rt_fatal_write(ptr, len, kind)`: the one routine every fatal diagnostic goes through,
/// so a fatal follows php's `display_errors` exactly like a warning does. The text is a complete
/// diagnostic line, `Fatal error: ...\n`, or one piece of it (`kind`):
///
/// - `0`, the whole message, with or without php's leading framing newline;
/// - `1`, the first piece of a diagnostic written in several parts, which carries its own
///   framing newline;
/// - `2`, a later piece, written as it is.
///
/// - stdout (the default, mode 0 or 1): php prints the framing newline first (added here for a
///   whole message that lacks it), then the text, through the echo layer (`__rt_stdout_write`:
///   output buffers, `--web` response body).
/// - stderr (mode 2): the text without the framing newline (a whole message or a first piece
///   drops its leading one), written to descriptor 2.
/// - off (mode 3): nothing. Unlike a warning, `@` never silences a fatal.
///
/// Pointer, length and kind arrive in the `__rt_stdout_write` registers plus the third argument
/// register (`x0`/`x1`/`x2`, `rdi`/`rsi`/`rdx`). The routine returns, so a caller keeps its own
/// exit path (`abi::emit_exit`, which also drains the output buffers the stdout form may still
/// sit in).
fn emit_fatal_write(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fatal_write ---");
    emitter.label_global("__rt_fatal_write");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-48]!");                   // frame for the display calls
            emitter.instruction("mov x29, sp");                                 // establish the frame pointer
            emitter.instruction("stp x0, x1, [sp, #16]");                       // keep the text pointer and length
            emitter.instruction("str x2, [sp, #32]");                           // keep the piece kind
            abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_display_errors", 0); // php's display_errors mode, encoded
            emitter.instruction("cmp x9, #3");                                  // 3 = display_errors off
            emitter.instruction("b.eq __rt_fatal_write_done");                  // display nothing
            emitter.instruction("cmp x9, #2");                                  // 2 = display_errors=stderr
            emitter.instruction("b.eq __rt_fatal_write_stderr");                // raw write to stderr
            emitter.instruction("cbnz x2, __rt_fatal_write_stdout");            // a piece never gets a framing newline added
            emitter.instruction("ldrb w9, [x0]");                               // first byte of the message
            emitter.instruction("cmp w9, #10");                                 // already framed by php's leading newline?
            emitter.instruction("b.eq __rt_fatal_write_stdout");                // yes: write as is
            abi::emit_symbol_address(emitter, "x0", "_rt_diag_leading_newline");
            emitter.instruction("mov x1, #1");                                  // the framing newline is one byte
            emitter.instruction("bl __rt_stdout_write");                        // php prints the blank line before a displayed fatal
            emitter.instruction("ldp x0, x1, [sp, #16]");                       // reload the message
            emitter.label("__rt_fatal_write_stdout");
            emitter.instruction("bl __rt_stdout_write");                        // the echo layer: ob_*, print_r capture and --web capture apply
            emitter.instruction("b __rt_fatal_write_done");                     // displayed
            emitter.label("__rt_fatal_write_stderr");
            emitter.instruction("cmp x2, #2");                                  // a later piece is written as it is
            emitter.instruction("b.eq __rt_fatal_write_stderr_write");          // keep every byte
            emitter.instruction("ldrb w9, [x0]");                               // first byte of the message or first piece
            emitter.instruction("cmp w9, #10");                                 // the stdout framing newline?
            emitter.instruction("b.ne __rt_fatal_write_stderr_write");          // an ordinary byte: write as is
            emitter.instruction("add x0, x0, #1");                              // drop the newline: php's stderr form has none
            emitter.instruction("subs x1, x1, #1");                             // one byte fewer
            emitter.instruction("b.eq __rt_fatal_write_done");                  // nothing left to write
            emitter.label("__rt_fatal_write_stderr_write");
            emitter.instruction("mov x2, x1");                                  // write length
            emitter.instruction("mov x1, x0");                                  // write buffer
            emitter.instruction("mov x0, #2");                                  // fd = stderr
            emitter.syscall(4);
            emitter.label("__rt_fatal_write_done");
            emitter.instruction("ldp x29, x30, [sp], #48");                     // release the frame
            emitter.instruction("ret");                                         // back to the fatal site, which exits
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // frame for the display calls
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            emitter.instruction("sub rsp, 32");                                 // saved text pointer, length and kind
            emitter.instruction("and rsp, -16");                                // fatal sites may arrive with a skewed stack
            emitter.instruction("mov QWORD PTR [rsp], rdi");                    // keep the text pointer
            emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                // keep the text length
            emitter.instruction("mov QWORD PTR [rsp + 16], rdx");               // keep the piece kind
            abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_display_errors", 0); // php's display_errors mode, encoded
            emitter.instruction("cmp r10, 3");                                  // 3 = display_errors off
            emitter.instruction("je __rt_fatal_write_done");                    // display nothing
            emitter.instruction("cmp r10, 2");                                  // 2 = display_errors=stderr
            emitter.instruction("je __rt_fatal_write_stderr");                  // raw write to stderr
            emitter.instruction("test rdx, rdx");                               // a piece never gets a framing newline added
            emitter.instruction("jnz __rt_fatal_write_stdout");                 // write the piece as it is
            emitter.instruction("cmp BYTE PTR [rdi], 10");                      // already framed by php's leading newline?
            emitter.instruction("je __rt_fatal_write_stdout");                  // yes: write as is
            abi::emit_symbol_address(emitter, "rdi", "_rt_diag_leading_newline");
            emitter.instruction("mov esi, 1");                                  // the framing newline is one byte
            emitter.instruction("call __rt_stdout_write");                      // php prints the blank line before a displayed fatal
            emitter.instruction("mov rdi, QWORD PTR [rsp]");                    // reload the message pointer
            emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                // reload the message length
            emitter.label("__rt_fatal_write_stdout");
            emitter.instruction("call __rt_stdout_write");                      // the echo layer: ob_*, print_r capture and --web capture apply
            emitter.instruction("jmp __rt_fatal_write_done");                   // displayed
            emitter.label("__rt_fatal_write_stderr");
            emitter.instruction("cmp rdx, 2");                                  // a later piece is written as it is
            emitter.instruction("je __rt_fatal_write_stderr_write");            // keep every byte
            emitter.instruction("cmp BYTE PTR [rdi], 10");                      // the stdout framing newline?
            emitter.instruction("jne __rt_fatal_write_stderr_write");           // an ordinary byte: write as is
            emitter.instruction("inc rdi");                                     // drop the newline: php's stderr form has none
            emitter.instruction("dec rsi");                                     // one byte fewer
            emitter.instruction("jz __rt_fatal_write_done");                    // nothing left to write
            emitter.label("__rt_fatal_write_stderr_write");
            emitter.instruction("mov rdx, rsi");                                // write length
            emitter.instruction("mov rsi, rdi");                                // write buffer
            emitter.instruction("mov edi, 2");                                  // fd = stderr
            emitter.instruction("mov eax, 1");                                  // Linux x86_64 syscall 1 = write
            emitter.instruction("syscall");                                     // emit the fatal diagnostic to stderr
            emitter.label("__rt_fatal_write_done");
            emitter.instruction("mov rsp, rbp");                                // release the frame
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // back to the fatal site, which exits
        }
    }
}

/// Emits `__rt_fatal_write_raw(ptr, len, kind)`: `__rt_fatal_write` for the fatals that may
/// strike with almost no stack or memory left (call-stack overflow, memory exhaustion, array
/// size limits). Same contract and same three display modes, but a leaf: it needs no stack
/// frame, allocates nothing and writes straight to descriptor 1 or 2, skipping the echo layer
/// (which can allocate). A `--web` build, whose response body only the echo layer reaches,
/// tail-calls `__rt_fatal_write` instead.
fn emit_fatal_write_raw(emitter: &mut Emitter, web: bool) {
    emitter.blank();
    emitter.comment("--- runtime: fatal_write_raw ---");
    emitter.label_global("__rt_fatal_write_raw");
    match emitter.target.arch {
        Arch::AArch64 => {
            if web {
                emitter.instruction("b __rt_fatal_write");                      // the response body is only reachable through the echo layer
                return;
            }
            emitter.instruction("mov x4, x0");                                  // keep the text pointer across the syscalls
            emitter.instruction("mov x5, x1");                                  // keep the text length
            abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_display_errors", 0); // php's display_errors mode, encoded
            emitter.instruction("cmp x9, #3");                                  // 3 = display_errors off
            emitter.instruction("b.eq __rt_fatal_write_raw_done");              // display nothing
            emitter.instruction("cmp x9, #2");                                  // 2 = display_errors=stderr
            emitter.instruction("b.eq __rt_fatal_write_raw_stderr");            // stderr form
            emitter.instruction("cbnz x2, __rt_fatal_write_raw_stdout");        // a piece never gets a framing newline added
            emitter.instruction("ldrb w9, [x4]");                               // first byte of the message
            emitter.instruction("cmp w9, #10");                                 // already framed by php's leading newline?
            emitter.instruction("b.eq __rt_fatal_write_raw_stdout");            // yes: write as is
            abi::emit_symbol_address(emitter, "x1", "_rt_diag_leading_newline");
            emitter.instruction("mov x2, #1");                                  // the framing newline is one byte
            emitter.instruction("mov x0, #1");                                  // fd = stdout
            emitter.syscall(4);
            emitter.label("__rt_fatal_write_raw_stdout");
            emitter.instruction("mov x1, x4");                                  // write buffer
            emitter.instruction("mov x2, x5");                                  // write length
            emitter.instruction("mov x0, #1");                                  // fd = stdout
            emitter.syscall(4);
            emitter.instruction("ret");                                         // displayed
            emitter.label("__rt_fatal_write_raw_stderr");
            emitter.instruction("cmp x2, #2");                                  // a later piece is written as it is
            emitter.instruction("b.eq __rt_fatal_write_raw_stderr_write");      // keep every byte
            emitter.instruction("ldrb w9, [x4]");                               // first byte of the message or first piece
            emitter.instruction("cmp w9, #10");                                 // the stdout framing newline?
            emitter.instruction("b.ne __rt_fatal_write_raw_stderr_write");      // an ordinary byte: write as is
            emitter.instruction("add x4, x4, #1");                              // drop the newline: php's stderr form has none
            emitter.instruction("subs x5, x5, #1");                             // one byte fewer
            emitter.instruction("b.eq __rt_fatal_write_raw_done");              // nothing left to write
            emitter.label("__rt_fatal_write_raw_stderr_write");
            emitter.instruction("mov x1, x4");                                  // write buffer
            emitter.instruction("mov x2, x5");                                  // write length
            emitter.instruction("mov x0, #2");                                  // fd = stderr
            emitter.syscall(4);
            emitter.label("__rt_fatal_write_raw_done");
            emitter.instruction("ret");                                         // back to the fatal site, which exits
        }
        Arch::X86_64 => {
            if web {
                emitter.instruction("jmp __rt_fatal_write");                    // the response body is only reachable through the echo layer
                return;
            }
            emitter.instruction("mov r8, rdi");                                 // keep the text pointer across the syscalls
            emitter.instruction("mov r9, rsi");                                 // keep the text length
            abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_display_errors", 0); // php's display_errors mode, encoded
            emitter.instruction("cmp r10, 3");                                  // 3 = display_errors off
            emitter.instruction("je __rt_fatal_write_raw_done");                // display nothing
            emitter.instruction("cmp r10, 2");                                  // 2 = display_errors=stderr
            emitter.instruction("je __rt_fatal_write_raw_stderr");              // stderr form
            emitter.instruction("test rdx, rdx");                               // a piece never gets a framing newline added
            emitter.instruction("jnz __rt_fatal_write_raw_stdout");             // write the piece as it is
            emitter.instruction("cmp BYTE PTR [r8], 10");                       // already framed by php's leading newline?
            emitter.instruction("je __rt_fatal_write_raw_stdout");              // yes: write as is
            abi::emit_symbol_address(emitter, "rsi", "_rt_diag_leading_newline");
            emitter.instruction("mov edx, 1");                                  // the framing newline is one byte
            emitter.instruction("mov edi, 1");                                  // fd = stdout
            emitter.instruction("mov eax, 1");                                  // Linux x86_64 syscall 1 = write
            emitter.instruction("syscall");                                     // php prints the blank line before a displayed fatal
            emitter.label("__rt_fatal_write_raw_stdout");
            emitter.instruction("mov rsi, r8");                                 // write buffer
            emitter.instruction("mov rdx, r9");                                 // write length
            emitter.instruction("mov edi, 1");                                  // fd = stdout
            emitter.instruction("mov eax, 1");                                  // Linux x86_64 syscall 1 = write
            emitter.instruction("syscall");                                     // the fatal text on stdout
            emitter.instruction("ret");                                         // displayed
            emitter.label("__rt_fatal_write_raw_stderr");
            emitter.instruction("cmp rdx, 2");                                  // a later piece is written as it is
            emitter.instruction("je __rt_fatal_write_raw_stderr_write");        // keep every byte
            emitter.instruction("cmp BYTE PTR [r8], 10");                       // the stdout framing newline?
            emitter.instruction("jne __rt_fatal_write_raw_stderr_write");       // an ordinary byte: write as is
            emitter.instruction("inc r8");                                      // drop the newline: php's stderr form has none
            emitter.instruction("dec r9");                                      // one byte fewer
            emitter.instruction("jz __rt_fatal_write_raw_done");                // nothing left to write
            emitter.label("__rt_fatal_write_raw_stderr_write");
            emitter.instruction("mov rsi, r8");                                 // write buffer
            emitter.instruction("mov rdx, r9");                                 // write length
            emitter.instruction("mov edi, 2");                                  // fd = stderr
            emitter.instruction("mov eax, 1");                                  // Linux x86_64 syscall 1 = write
            emitter.instruction("syscall");                                     // the fatal text on stderr
            emitter.label("__rt_fatal_write_raw_done");
            emitter.instruction("ret");                                         // back to the fatal site, which exits
        }
    }
}

/// The literal pieces of the resource-exhaustion fatals, as `(symbol, text)`; fixed data emits
/// each one. php 8.5 words (checked with `php -n`):
///
/// ```text
/// Fatal error: Allowed memory size of 134217728 bytes exhausted (tried to allocate 262144 bytes) in FILE on line 3
/// Stack trace:
/// #0 {main}
///
/// Fatal error: Uncaught Error: Maximum call stack size of 8339456 bytes (zend.max_allowed_stack_size - zend.reserved_stack_size) reached. Infinite recursion? in FILE:3
/// Stack trace:
/// #0 {main}
///   thrown in FILE on line 3
/// ```
pub(crate) const FATAL_TEXTS: &[(&str, &str)] = &[
    ("_fatal_memory_head", "\nFatal error: Allowed memory size of "),
    ("_fatal_memory_mid", " bytes exhausted (tried to allocate "),
    ("_fatal_memory_after", " bytes) in "),
    ("_fatal_on_line", " on line "),
    ("_fatal_trace_tail", "\nStack trace:\n#0 {main}\n"),
    ("_fatal_stack_head", "\nFatal error: Uncaught Error: Maximum call stack size of "),
    (
        "_fatal_stack_mid",
        " bytes (zend.max_allowed_stack_size - zend.reserved_stack_size) reached. Infinite recursion? in ",
    ),
    ("_fatal_colon", ":"),
    ("_fatal_stack_thrown", "\nStack trace:\n#0 {main}\n  thrown in "),
    ("_fatal_nl", "\n"),
];

/// The bytes php subtracts from the stack budget before it reports the overflow
/// (`8 MiB - 8339456`), so the reported size matches php's for the same `ulimit -s`.
pub(crate) const FATAL_STACK_REPORT_SLACK_BYTES: i64 = 49152;

fn fatal_text_len(symbol: &str) -> usize {
    FATAL_TEXTS.iter().find(|(name, _)| *name == symbol).map(|(_, text)| text.len()).expect("known fatal text")
}

/// Writes the fatal literal `symbol` as piece `kind` (1 = first, 2 = later) through the raw leaf.
fn emit_fatal_piece(emitter: &mut Emitter, symbol: &str, kind: u8) {
    let len = fatal_text_len(symbol);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x0", symbol);
            emitter.instruction(&format!("mov x1, #{}", len));                  // the literal's byte length
            emitter.instruction(&format!("mov x2, #{}", kind));                 // the piece kind
            emitter.instruction("bl __rt_fatal_write_raw");                     // written where display_errors says
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "rdi", symbol);
            emitter.instruction(&format!("mov esi, {}", len));                  // the literal's byte length
            emitter.instruction(&format!("mov edx, {}", kind));                 // the piece kind
            emitter.instruction("call __rt_fatal_write_raw");                   // written where display_errors says
        }
    }
}

/// Calls `routine` (a `__rt_fatal_raw_*` helper that takes no argument).
fn emit_fatal_call(emitter: &mut Emitter, routine: &str) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("bl {routine}")),         // helper call
        Arch::X86_64 => emitter.instruction(&format!("call {routine}")),        // helper call
    }
}

/// Writes the decimal value of the 64-bit cell `symbol` as a later piece.
fn emit_fatal_uint_of_symbol(emitter: &mut Emitter, symbol: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x0", symbol, 0);
            emitter.instruction("bl __rt_fatal_raw_uint");                      // digits
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "rdi", symbol, 0);
            emitter.instruction("call __rt_fatal_raw_uint");                    // digits
        }
    }
}

/// Emits the helpers the resource-exhaustion fatals share, all written for a stack that is
/// nearly spent: they use only a small frame (the guard's 32 KiB reserve covers it), allocate
/// nothing, and write through `__rt_fatal_write_raw`.
///
/// - `__rt_fatal_raw_uint(value)`: the decimal digits of `value`, as a later piece.
/// - `__rt_fatal_raw_site_file()` / `__rt_fatal_raw_site_line()`: the file and line of the call
///   site the program last published in `php_site` (the call whose callee tripped the fatal);
///   the entry file and line 0 when none was published.
fn emit_fatal_raw_helpers(emitter: &mut Emitter) {
    let site = abi::php_site_symbol(&emitter.target);
    emitter.blank();
    emitter.comment("--- runtime: fatal_raw_uint ---");
    emitter.label_global("__rt_fatal_raw_uint");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-48]!");                   // frame: 32 bytes of digit buffer
            emitter.instruction("mov x29, sp");                                 // establish the frame pointer
            emitter.instruction("add x10, sp, #48");                            // one past the digit buffer; digits are written backwards
            emitter.instruction("mov x11, #10");                                // decimal base
            emitter.label("__rt_fatal_raw_uint_digit");
            emitter.instruction("udiv x12, x0, x11");                           // quotient
            emitter.instruction("msub x13, x12, x11, x0");                      // remainder = last digit
            emitter.instruction("add x13, x13, #48");                           // ASCII digit
            emitter.instruction("sub x10, x10, #1");                            // step back one byte
            emitter.instruction("strb w13, [x10]");                             // store the digit
            emitter.instruction("mov x0, x12");                                 // continue with the quotient
            emitter.instruction("cbnz x0, __rt_fatal_raw_uint_digit");          // until no digits remain
            emitter.instruction("add x1, sp, #48");                             // end of the digits
            emitter.instruction("sub x1, x1, x10");                             // digit count
            emitter.instruction("mov x0, x10");                                 // digits pointer
            emitter.instruction("mov x2, #2");                                  // later piece
            emitter.instruction("bl __rt_fatal_write_raw");                     // digits
            emitter.instruction("ldp x29, x30, [sp], #48");                     // release the frame
            emitter.instruction("ret");                                         // done
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // frame for the digit buffer
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            emitter.instruction("sub rsp, 48");                                 // 32 bytes of digit buffer, kept 16-byte aligned
            emitter.instruction("and rsp, -16");                                // callers may arrive with a skewed stack
            emitter.instruction("mov rax, rdi");                                // the value to print
            emitter.instruction("lea r8, [rsp + 32]");                          // one past the digit buffer; digits are written backwards
            emitter.instruction("mov ecx, 10");                                 // decimal base
            emitter.label("__rt_fatal_raw_uint_digit");
            emitter.instruction("xor edx, edx");                                // clear the high dividend half
            emitter.instruction("div rcx");                                     // rax = quotient, rdx = last digit
            emitter.instruction("add dl, 48");                                  // ASCII digit
            emitter.instruction("dec r8");                                      // step back one byte
            emitter.instruction("mov BYTE PTR [r8], dl");                       // store the digit
            emitter.instruction("test rax, rax");                               // any digits left?
            emitter.instruction("jnz __rt_fatal_raw_uint_digit");               // until no digits remain
            emitter.instruction("lea rsi, [rsp + 32]");                         // end of the digits
            emitter.instruction("sub rsi, r8");                                 // digit count
            emitter.instruction("mov rdi, r8");                                 // digits pointer
            emitter.instruction("mov edx, 2");                                  // later piece
            emitter.instruction("call __rt_fatal_write_raw");                   // digits
            emitter.instruction("mov rsp, rbp");                                // release the frame
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // done
        }
    }

    emitter.blank();
    emitter.comment("--- runtime: fatal_raw_site_file ---");
    emitter.label_global("__rt_fatal_raw_site_file");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // frame for the write call
            emitter.instruction("mov x29, sp");                                 // establish the frame pointer
            abi::emit_load_symbol_to_reg(emitter, "x9", &site, 0);              // the last published call-site record {descriptor, line}
            emitter.instruction("cbz x9, __rt_fatal_raw_site_file_entry");      // none published: the entry file
            emitter.instruction("ldr x10, [x9]");                               // the record's file descriptor {ptr, len}
            emitter.instruction("cbz x10, __rt_fatal_raw_site_file_entry");     // a zero descriptor names the entry file
            emitter.instruction("ldr x0, [x10]");                               // file pointer
            emitter.instruction("ldr x1, [x10, #8]");                           // file length
            emitter.instruction("b __rt_fatal_raw_site_file_write");            // write it
            emitter.label("__rt_fatal_raw_site_file_entry");
            abi::emit_symbol_address(emitter, "x0", "_script_source_file");   // the entry file's bytes
            abi::emit_load_symbol_to_reg(emitter, "x1", "_script_source_file_len", 0); // and length
            emitter.label("__rt_fatal_raw_site_file_write");
            emitter.instruction("mov x2, #2");                                  // later piece
            emitter.instruction("bl __rt_fatal_write_raw");                     // the file name
            emitter.instruction("ldp x29, x30, [sp], #16");                     // release the frame
            emitter.instruction("ret");                                         // done
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // frame for the write call (also aligns the stack)
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            emitter.instruction("and rsp, -16");                                // callers may arrive with a skewed stack
            abi::emit_load_symbol_to_reg(emitter, "r9", &site, 0);              // the last published call-site record {descriptor, line}
            emitter.instruction("test r9, r9");                                 // was a site published?
            emitter.instruction("jz __rt_fatal_raw_site_file_entry");           // none: the entry file
            emitter.instruction("mov r10, QWORD PTR [r9]");                     // the record's file descriptor {ptr, len}
            emitter.instruction("test r10, r10");                               // a zero descriptor names the entry file
            emitter.instruction("jz __rt_fatal_raw_site_file_entry");           // the entry file
            emitter.instruction("mov rdi, QWORD PTR [r10]");                    // file pointer
            emitter.instruction("mov rsi, QWORD PTR [r10 + 8]");                // file length
            emitter.instruction("jmp __rt_fatal_raw_site_file_write");          // write it
            emitter.label("__rt_fatal_raw_site_file_entry");
            abi::emit_symbol_address(emitter, "rdi", "_script_source_file");  // the entry file's bytes
            abi::emit_load_symbol_to_reg(emitter, "rsi", "_script_source_file_len", 0); // and length
            emitter.label("__rt_fatal_raw_site_file_write");
            emitter.instruction("mov edx, 2");                                  // later piece
            emitter.instruction("call __rt_fatal_write_raw");                   // the file name
            emitter.instruction("mov rsp, rbp");                                // release the frame
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // done
        }
    }

    emitter.blank();
    emitter.comment("--- runtime: fatal_raw_site_line ---");
    emitter.label_global("__rt_fatal_raw_site_line");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", &site, 0);              // the last published call-site record {descriptor, line}
            emitter.instruction("mov x0, #0");                                  // line 0 when none was published
            emitter.instruction("cbz x9, __rt_fatal_raw_site_line_go");         // none published
            emitter.instruction("ldr x0, [x9, #8]");                            // the record's line
            emitter.label("__rt_fatal_raw_site_line_go");
            emitter.instruction("b __rt_fatal_raw_uint");                       // print the digits and return to the caller
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r9", &site, 0);              // the last published call-site record {descriptor, line}
            emitter.instruction("xor edi, edi");                                // line 0 when none was published
            emitter.instruction("test r9, r9");                                 // was a site published?
            emitter.instruction("jz __rt_fatal_raw_site_line_go");              // none
            emitter.instruction("mov rdi, QWORD PTR [r9 + 8]");                 // the record's line
            emitter.label("__rt_fatal_raw_site_line_go");
            emitter.instruction("jmp __rt_fatal_raw_uint");                     // print the digits and return to the caller
        }
    }
}

/// Emits `__rt_fatal_memory_limit(requested)`: php's memory-limit fatal,
/// `Allowed memory size of N bytes exhausted (tried to allocate M bytes) in FILE on line L`
/// plus php 8.5's `Stack trace:` block. N is the heap limit baked into `_heap_max`, M the
/// request that failed, FILE and L the call site last published in `php_site`. Drains the output
/// buffers first (php flushes them before the fatal) and returns to its site, which exits.
fn emit_fatal_memory_limit(emitter: &mut Emitter) {
    emit_fatal_raw_helpers(emitter);
    emitter.blank();
    emitter.comment("--- runtime: fatal_memory_limit ---");
    emitter.label_global("__rt_fatal_memory_limit");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-32]!");                   // frame
            emitter.instruction("mov x29, sp");                                 // establish the frame pointer
            emitter.instruction("str x0, [sp, #16]");                           // keep the failed request size
            emitter.instruction("bl __rt_ob_flush_all");                        // php flushes the output buffers before the fatal
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // frame
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            emitter.instruction("sub rsp, 16");                                 // slot for the request size
            emitter.instruction("and rsp, -16");                                // fatal sites may arrive with a skewed stack
            emitter.instruction("mov QWORD PTR [rsp], rdi");                    // keep the failed request size
            emitter.instruction("call __rt_ob_flush_all");                      // php flushes the output buffers before the fatal
        }
    }
    emit_fatal_piece(emitter, "_fatal_memory_head", 1);
    emit_fatal_uint_of_symbol(emitter, "_heap_max");
    emit_fatal_piece(emitter, "_fatal_memory_mid", 2);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x0, [sp, #16]");                           // the failed request size
            emitter.instruction("bl __rt_fatal_raw_uint");                      // M
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, QWORD PTR [rsp]");                    // the failed request size
            emitter.instruction("call __rt_fatal_raw_uint");                    // M
        }
    }
    emit_fatal_piece(emitter, "_fatal_memory_after", 2);
    emit_fatal_call(emitter, "__rt_fatal_raw_site_file");
    emit_fatal_piece(emitter, "_fatal_on_line", 2);
    emit_fatal_call(emitter, "__rt_fatal_raw_site_line");
    emit_fatal_piece(emitter, "_fatal_trace_tail", 2);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldp x29, x30, [sp], #32");                     // release the frame
            emitter.instruction("ret");                                         // back to the site, which exits
        }
        Arch::X86_64 => {
            emitter.instruction("mov rsp, rbp");                                // release the frame
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // back to the site, which exits
        }
    }

    // php 8.5 reports a call-stack overflow as an uncaught Error naming the stack budget.
    emitter.blank();
    emitter.comment("--- runtime: fatal_stack_overflow_text ---");
    emitter.label_global("__rt_fatal_stack_overflow_text");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // frame
            emitter.instruction("mov x29, sp");                                 // establish the frame pointer
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // frame
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            emitter.instruction("and rsp, -16");                                // the overflow is entered by a jump: align the stack
        }
    }
    emit_fatal_piece(emitter, "_fatal_stack_head", 1);
    emit_fatal_uint_of_symbol(emitter, "_stack_limit_bytes");
    emit_fatal_piece(emitter, "_fatal_stack_mid", 2);
    emit_fatal_call(emitter, "__rt_fatal_raw_site_file");
    emit_fatal_piece(emitter, "_fatal_colon", 2);
    emit_fatal_call(emitter, "__rt_fatal_raw_site_line");
    emit_fatal_piece(emitter, "_fatal_stack_thrown", 2);
    emit_fatal_call(emitter, "__rt_fatal_raw_site_file");
    emit_fatal_piece(emitter, "_fatal_on_line", 2);
    emit_fatal_call(emitter, "__rt_fatal_raw_site_line");
    emit_fatal_piece(emitter, "_fatal_nl", 2);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldp x29, x30, [sp], #16");                     // release the frame
            emitter.instruction("ret");                                         // back to the overflow entry, which exits
        }
        Arch::X86_64 => {
            emitter.instruction("mov rsp, rbp");                                // release the frame
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // back to the overflow entry, which exits
        }
    }
}

/// Emits the display_errors routing for the multi-write fatal reports (the uncaught-exception
/// report, whose trace frames are written by code that only knows the echo funnel).
///
/// `__rt_fatal_capture_begin` redirects the echo funnel into the print_r capture buffer when the
/// mode is stderr or off; `__rt_fatal_capture_end` writes what was captured to stderr (without the
/// stdout framing newline) or drops it. In the stdout modes both are no-ops and the report goes
/// through the funnel as it is.
fn emit_fatal_capture(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fatal_capture_begin ---");
    emitter.label_global("__rt_fatal_capture_begin");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_display_errors", 0);
            emitter.instruction("cmp x9, #2");                                  // 0 and 1 display on stdout
            emitter.instruction("b.lt __rt_fatal_capture_begin_ret");           // the report goes through the funnel as it is
            emitter.instruction("sub sp, sp, #16");                             // reserve the linkage frame
            emitter.instruction("stp x29, x30, [sp]");                          // save frame pointer and return address
            emitter.instruction("mov x29, sp");                                 // establish the frame pointer
            emitter.instruction("bl __rt_pr_abort");                            // start from an empty capture buffer
            emitter.instruction("mov x9, #1");                                  // print_r return mode: the funnel appends to the capture buffer
            abi::emit_store_reg_to_symbol(emitter, "x9", "_print_r_mode", 0);
            emitter.instruction("ldp x29, x30, [sp]");                          // restore frame pointer and return address
            emitter.instruction("add sp, sp, #16");                             // release the linkage frame
            emitter.label("__rt_fatal_capture_begin_ret");
            emitter.instruction("ret");                                         // back to the report
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_display_errors", 0);
            emitter.instruction("cmp r10, 2");                                  // 0 and 1 display on stdout
            emitter.instruction("jl __rt_fatal_capture_begin_ret");             // the report goes through the funnel as it is
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer and align the stack
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            emitter.instruction("call __rt_pr_abort");                          // start from an empty capture buffer
            emitter.instruction("mov r10d, 1");                                 // print_r return mode: the funnel appends to the capture buffer
            abi::emit_store_reg_to_symbol(emitter, "r10", "_print_r_mode", 0);
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.label("__rt_fatal_capture_begin_ret");
            emitter.instruction("ret");                                         // back to the report
        }
    }

    emitter.blank();
    emitter.comment("--- runtime: fatal_capture_end ---");
    emitter.label_global("__rt_fatal_capture_end");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", "_print_r_mode", 0);
            emitter.instruction("cbz x9, __rt_fatal_capture_end_ret");          // nothing was redirected
            emitter.instruction("mov x9, #0");                                  // the capture ends here
            abi::emit_store_reg_to_symbol(emitter, "x9", "_print_r_mode", 0);
            abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_display_errors", 0);
            emitter.instruction("cmp x9, #2");                                  // 2 = display_errors=stderr; 3 = off drops the report
            emitter.instruction("b.ne __rt_fatal_capture_end_ret");             // off: display nothing
            abi::emit_load_symbol_to_reg(emitter, "x1", "_print_r_ptr", 0);
            abi::emit_load_symbol_to_reg(emitter, "x2", "_print_r_off", 0);
            emitter.instruction("cbz x2, __rt_fatal_capture_end_ret");          // an empty report writes nothing
            emitter.instruction("ldrb w9, [x1]");                               // first byte of the report
            emitter.instruction("cmp w9, #10");                                 // the stdout framing newline?
            emitter.instruction("b.ne __rt_fatal_capture_end_write");           // an ordinary byte: write as is
            emitter.instruction("add x1, x1, #1");                              // php's stderr form has no leading blank line
            emitter.instruction("subs x2, x2, #1");                             // one byte fewer
            emitter.instruction("b.eq __rt_fatal_capture_end_ret");             // nothing left to write
            emitter.label("__rt_fatal_capture_end_write");
            emitter.instruction("mov x0, #2");                                  // fd = stderr
            emitter.syscall(4);
            emitter.label("__rt_fatal_capture_end_ret");
            emitter.instruction("ret");                                         // back to the report
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", "_print_r_mode", 0);
            emitter.instruction("test r10, r10");                               // was the report redirected into the capture buffer?
            emitter.instruction("jz __rt_fatal_capture_end_ret");               // nothing was redirected
            emitter.instruction("xor r10d, r10d");                              // the capture ends here
            abi::emit_store_reg_to_symbol(emitter, "r10", "_print_r_mode", 0);
            abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_display_errors", 0);
            emitter.instruction("cmp r10, 2");                                  // 2 = display_errors=stderr; 3 = off drops the report
            emitter.instruction("jne __rt_fatal_capture_end_ret");              // off: display nothing
            abi::emit_load_symbol_to_reg(emitter, "rsi", "_print_r_ptr", 0);
            abi::emit_load_symbol_to_reg(emitter, "rdx", "_print_r_off", 0);
            emitter.instruction("test rdx, rdx");                               // an empty report writes nothing
            emitter.instruction("jz __rt_fatal_capture_end_ret");               // nothing to write
            emitter.instruction("cmp BYTE PTR [rsi], 10");                      // the stdout framing newline?
            emitter.instruction("jne __rt_fatal_capture_end_write");            // an ordinary byte: write as is
            emitter.instruction("inc rsi");                                     // php's stderr form has no leading blank line
            emitter.instruction("dec rdx");                                     // one byte fewer
            emitter.instruction("jz __rt_fatal_capture_end_ret");               // nothing left to write
            emitter.label("__rt_fatal_capture_end_write");
            emitter.instruction("mov edi, 2");                                  // fd = stderr
            emitter.instruction("mov eax, 1");                                  // Linux x86_64 syscall 1 = write
            emitter.instruction("syscall");                                     // emit the report to stderr
            emitter.label("__rt_fatal_capture_end_ret");
            emitter.instruction("ret");                                         // back to the report
        }
    }
}

/// Displays the diagnostic at `x0`/`x1` (pointer, length) where `display_errors` says: stdout
/// through the echo layer for 0/1 (php CLI's default), the raw stderr descriptor for 2, nowhere
/// for 3 (off). The cell is `_rt_display_errors`.
fn emit_display_dispatch_aarch64(emitter: &mut Emitter, tag: &str) {
    abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_display_errors", 0);       // php's display_errors mode, encoded
    emitter.instruction("cmp x9, #3");                                          // 3 = display_errors off
    emitter.instruction(&format!("b.eq __rt_diag_display_done_{tag}"));         // display nothing
    emitter.instruction("cmp x9, #2");                                          // 2 = display_errors=stderr
    emitter.instruction(&format!("b.eq __rt_diag_display_stderr_{tag}"));       // raw write to stderr
    emitter.instruction("bl __rt_stdout_write");                                // ob_*, print_r capture and --web capture apply, as for echo
    emitter.instruction(&format!("b __rt_diag_display_done_{tag}"));            // displayed
    emitter.label(&format!("__rt_diag_display_stderr_{tag}"));
    // php's stderr display has no leading blank line: that newline belongs to the stdout form.
    if tag == "wrap" {
        // A fragment writer: the framing newline arrives as its own write of the shared literal.
        abi::emit_symbol_address(emitter, "x9", "_rt_diag_leading_newline");
        emitter.instruction("cmp x0, x9");                                      // is this the framing newline fragment?
        emitter.instruction(&format!("b.eq __rt_diag_display_done_{tag}"));     // it is not part of the stderr form
    } else {
        // The whole accumulated diagnostic: it starts with the framing newline.
        emitter.instruction("ldrb w9, [x0]");                                   // first byte of the diagnostic
        emitter.instruction("cmp w9, #10");                                     // the stdout framing newline?
        emitter.instruction(&format!("b.ne __rt_diag_display_write_{tag}"));    // an ordinary byte: write as is
        emitter.instruction("add x0, x0, #1");                                  // drop the newline
        emitter.instruction("subs x1, x1, #1");                                 // one byte fewer
        emitter.instruction(&format!("b.eq __rt_diag_display_done_{tag}"));     // nothing left to write
        emitter.label(&format!("__rt_diag_display_write_{tag}"));
    }
    emitter.instruction("mov x2, x1");                                          // write length
    emitter.instruction("mov x1, x0");                                          // write buffer
    emitter.instruction("mov x0, #2");                                          // fd = stderr
    emitter.syscall(4);
    emitter.label(&format!("__rt_diag_display_done_{tag}"));
}

/// x86_64 twin of [`emit_display_dispatch_aarch64`]: pointer in `rdi`, length in `rsi`.
fn emit_display_dispatch_x86_64(emitter: &mut Emitter, tag: &str) {
    abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_display_errors", 0);      // php's display_errors mode, encoded
    emitter.instruction("cmp r10, 3");                                          // 3 = display_errors off
    emitter.instruction(&format!("je __rt_diag_display_done_{tag}"));           // display nothing
    emitter.instruction("cmp r10, 2");                                          // 2 = display_errors=stderr
    emitter.instruction(&format!("je __rt_diag_display_stderr_{tag}"));         // raw write to stderr
    emitter.instruction("call __rt_stdout_write");                              // ob_*, print_r capture and --web capture apply, as for echo
    emitter.instruction(&format!("jmp __rt_diag_display_done_{tag}"));          // displayed
    emitter.label(&format!("__rt_diag_display_stderr_{tag}"));
    // php's stderr display has no leading blank line: that newline belongs to the stdout form.
    if tag == "wrap" {
        // A fragment writer: the framing newline arrives as its own write of the shared literal.
        abi::emit_symbol_address(emitter, "r10", "_rt_diag_leading_newline");
        emitter.instruction("cmp rdi, r10");                                    // is this the framing newline fragment?
        emitter.instruction(&format!("je __rt_diag_display_done_{tag}"));       // it is not part of the stderr form
    } else {
        // The whole accumulated diagnostic: it starts with the framing newline.
        emitter.instruction("cmp BYTE PTR [rdi], 10");                          // the stdout framing newline?
        emitter.instruction(&format!("jne __rt_diag_display_write_{tag}"));     // an ordinary byte: write as is
        emitter.instruction("inc rdi");                                         // drop the newline
        emitter.instruction("dec rsi");                                         // one byte fewer
        emitter.instruction(&format!("jz __rt_diag_display_done_{tag}"));       // nothing left to write
        emitter.label(&format!("__rt_diag_display_write_{tag}"));
    }
    emitter.instruction("mov rdx, rsi");                                        // write length
    emitter.instruction("mov rsi, rdi");                                        // write buffer
    emitter.instruction("mov edi, 2");                                          // fd = stderr
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // emit the diagnostic to stderr
    emitter.label(&format!("__rt_diag_display_done_{tag}"));
}

/// Writes the diagnostic at `x1`/`x2` (pointer, length) to stdout, the way php's default
/// `display_errors=1` does, through `__rt_stdout_write` so output buffering, `print_r` capture
/// and the `--web` response body see it like any echo.
///
/// The raise sites of the hand-written runtime helpers rely on every caller-saved register
/// surviving `__rt_diag_write`, so the whole set is parked around the call.
fn emit_stdout_diagnostic_write_aarch64(emitter: &mut Emitter) {
    emitter.instruction("stp x29, x30, [sp, #-160]!");                          // frame: linkage plus x0-x17
    emitter.instruction("mov x29, sp");                                         // establish the diagnostic write frame
    for pair in 0..9 {
        let (a, b) = (pair * 2, pair * 2 + 1);
        emitter.instruction(&format!("stp x{}, x{}, [sp, #{}]", a, b, 16 + pair * 16)); // keep the raise site's registers
    }
    emitter.instruction("mov x0, x1");                                          // pointer = the diagnostic bytes
    emitter.instruction("mov x1, x2");                                          // length = the diagnostic length
    emit_display_dispatch_aarch64(emitter, "wrap");
    for pair in 0..9 {
        let (a, b) = (pair * 2, pair * 2 + 1);
        emitter.instruction(&format!("ldp x{}, x{}, [sp, #{}]", a, b, 16 + pair * 16)); // restore the raise site's registers
    }
    emitter.instruction("ldp x29, x30, [sp], #160");                            // release the diagnostic write frame
}

/// x86_64 twin of [`emit_stdout_diagnostic_write_aarch64`]: pointer in `rdi`, length in `rsi`.
fn emit_stdout_diagnostic_write_x86_64(emitter: &mut Emitter) {
    const SAVED: [&str; 9] = ["rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11"];
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the diagnostic write frame
    emitter.instruction("sub rsp, 80");                                         // room for nine caller-saved registers, keeping rsp 16-aligned
    for (index, reg) in SAVED.iter().enumerate() {
        emitter.instruction(&format!("mov QWORD PTR [rbp - {}], {}", 8 * (index + 1), reg)); // keep the raise site's registers
    }
    emit_display_dispatch_x86_64(emitter, "wrap");
    for (index, reg) in SAVED.iter().enumerate() {
        emitter.instruction(&format!("mov {}, QWORD PTR [rbp - {}]", reg, 8 * (index + 1))); // restore the raise site's registers
    }
    emitter.instruction("mov rsp, rbp");                                        // release the diagnostic write frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
}

/// Emits the AArch64 accumulate-and-dispatch path of `__rt_diag_warning`.
///
/// Raise sites hand this helper FRAGMENTS — `"Warning: Undefined array key "`, the formatted
/// key, `"\n"` are three separate calls — because that is how the rendered line is assembled.
/// A `set_error_handler()` callback is owed the whole message, so the fragments are appended to
/// `_rt_diag_buf` and the diagnostic is considered complete at its terminating newline, which
/// every message the runtime renders ends with.
///
/// The frame saves every caller-saved register the ORIGINAL helper left intact: its contract was
/// x0/x9/x10 plus the syscall's scratch, and the hand-written runtime helpers that call it three
/// times in a row rely on that. Calling compiled PHP clobbers x0-x18, so the difference is
/// restored here rather than audited at ~40 call sites.
fn emit_diag_buffered_path_aarch64(emitter: &mut Emitter) {
    emitter.label("__rt_diag_warning_buffer");
    emitter.instruction(&format!("sub sp, sp, #{}", DIAG_FRAME_BYTES));         // reserve the diagnostic accumulation frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", DIAG_SLOT_LINKAGE)); // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", DIAG_SLOT_LINKAGE));       // establish a stable diagnostic frame
    emitter.instruction("stp x1, x2, [sp, #0]");                                // preserve the fragment pointer and length for the caller
    emitter.instruction("stp x3, x4, [sp, #16]");                               // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("stp x5, x6, [sp, #32]");                               // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("stp x7, x8, [sp, #48]");                               // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("stp x11, x12, [sp, #64]");                             // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("stp x13, x14, [sp, #80]");                             // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("stp x15, x17, [sp, #96]");                             // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("str x18, [sp, #112]");                                 // preserve the platform register across the PHP call

    // -- append the fragment --
    abi::emit_load_symbol_to_reg(emitter, "x10", "_rt_diag_buf_len", 0);        // x10 = bytes already accumulated for this diagnostic
    abi::emit_symbol_address(emitter, "x9", "_rt_diag_buf");
    emitter.label("__rt_diag_warning_append");
    emitter.instruction("cbz x2, __rt_diag_warning_appended");                  // the whole fragment has been copied
    emitter.instruction("ldrb w11, [x1], #1");                                  // read one fragment byte and advance the source cursor
    emitter.instruction("sub x2, x2, #1");                                      // one fewer fragment byte to copy
    emitter.instruction(&format!("mov x12, #{}", RT_DIAG_BUF_BYTES - 1));       // x12 = capacity left for ordinary bytes: the last slot is the newline's
    emitter.instruction("cmp x10, x12");                                        // only the terminating newline fits from here on?
    emitter.instruction("b.hs __rt_diag_warning_tail");                         // truncate, but keep the diagnostic's newline
    emitter.label("__rt_diag_warning_store");
    emitter.instruction("strb w11, [x9, x10]");                                 // append the byte to the accumulated diagnostic
    emitter.instruction("add x10, x10, #1");                                    // advance the accumulator cursor
    emitter.instruction("b __rt_diag_warning_append");                          // continue copying the fragment
    emitter.label("__rt_diag_warning_tail");
    emitter.instruction("cmp w11, #10");                                        // is this the diagnostic's terminating newline?
    emitter.instruction("b.ne __rt_diag_warning_append");                       // drop the byte: the truncated message still ends in a newline
    emitter.instruction(&format!("mov x12, #{}", RT_DIAG_BUF_BYTES));           // x12 = accumulator capacity
    emitter.instruction("cmp x10, x12");                                        // is the newline's own slot taken already?
    emitter.instruction("b.lo __rt_diag_warning_store");                        // no: terminate the truncated diagnostic
    emitter.instruction("b __rt_diag_warning_append");                          // yes: it already ends in a newline
    emitter.label("__rt_diag_warning_appended");
    abi::emit_store_reg_to_symbol(emitter, "x10", "_rt_diag_buf_len", 0);       // publish the accumulated length

    // -- is the diagnostic complete? --
    emitter.instruction("cbz x10, __rt_diag_warning_buffer_ret");               // nothing accumulated yet
    abi::emit_load_symbol_to_reg(emitter, "x11", "_rt_diag_complete", 0);       // did the caller say this was the last fragment?
    emitter.instruction("mov x12, xzr");
    abi::emit_store_reg_to_symbol(emitter, "x12", "_rt_diag_complete", 0);      // the marker is consumed by exactly one diagnostic
    emitter.instruction("cbnz x11, __rt_diag_warning_flush");                   // a whole-message caller flushes without a newline
    abi::emit_symbol_address(emitter, "x9", "_rt_diag_buf");
    emitter.instruction("sub x11, x10, #1");                                    // index of the last accumulated byte
    emitter.instruction("ldrb w12, [x9, x11]");                                 // load the last accumulated byte
    emitter.instruction("cmp w12, #10");                                        // every rendered diagnostic ends with a newline
    emitter.instruction("b.ne __rt_diag_warning_buffer_ret");                   // still mid-message: wait for the rest
    emitter.label("__rt_diag_warning_flush");

    // -- hand the whole diagnostic to PHP --
    emitter.instruction(&format!("str x10, [sp, #{}]", DIAG_SLOT_LENGTH));      // keep the length for the fallback write
    emitter.instruction("mov x1, x10");                                         // arg 2 = accumulated length
    emitter.instruction("mov x11, xzr");
    // Cleared BEFORE the call, not after: a handler that throws longjmps straight past this
    // frame, and a stale length would prepend the abandoned message to the next diagnostic.
    abi::emit_store_reg_to_symbol(emitter, "x11", "_rt_diag_buf_len", 0);       // the accumulator is now owned by this flush
    abi::emit_load_symbol_to_reg(emitter, "x2", "_rt_diag_file_ptr", 0);        // arg 3 = raise-site file pointer (0 when unknown)
    abi::emit_load_symbol_to_reg(emitter, "x3", "_rt_diag_file_len", 0);        // arg 4 = raise-site file length
    abi::emit_load_symbol_to_reg(emitter, "x4", "_rt_diag_line", 0);            // arg 5 = raise-site line (0 when unknown)
    emitter.instruction("mov x11, xzr");
    abi::emit_store_reg_to_symbol(emitter, "x11", "_rt_diag_file_ptr", 0);      // a location is consumed by exactly one diagnostic
    abi::emit_store_reg_to_symbol(emitter, "x11", "_rt_diag_file_len", 0);      // so the next one cannot inherit this one's
    abi::emit_store_reg_to_symbol(emitter, "x11", "_rt_diag_line", 0);          // and report a line it was never raised on
    abi::emit_load_symbol_to_reg(emitter, "x11", "_exc_handler_top", 0);        // the handler that would catch a throw escaping this dispatch
    abi::emit_store_reg_to_symbol(emitter, "x11", "_rt_diag_dispatch_handler", 0); // `__rt_throw_current` ends the dispatch when it unwinds to it
    emitter.instruction("mov x11, #1");
    abi::emit_store_reg_to_symbol(emitter, "x11", "_rt_diag_dispatching", 0);   // a diagnostic raised inside the handler must not re-enter
    abi::emit_load_symbol_to_reg(emitter, "x11", "_concat_off", 0);             // snapshot the shared concat cursor
    emitter.instruction(&format!("str x11, [sp, #{}]", DIAG_SLOT_CONCAT));      // the PHP call builds strings in the same scratch buffer
    abi::emit_symbol_address(emitter, "x0", "_rt_diag_buf");                    // arg 1 = the accumulated diagnostic bytes
    abi::emit_call_label(emitter, &crate::names::function_symbol(crate::names::DIAG_RENDER_FUNCTION));
    emitter.instruction(&format!("str x0, [sp, #{}]", DIAG_SLOT_RESULT));       // non-zero: the display is already taken care of
    emitter.instruction(&format!("ldr x11, [sp, #{}]", DIAG_SLOT_CONCAT));
    abi::emit_store_reg_to_symbol(emitter, "x11", "_concat_off", 0);            // restore the caller's concat cursor
    emitter.instruction("mov x11, xzr");
    abi::emit_store_reg_to_symbol(emitter, "x11", "_rt_diag_dispatching", 0);   // dispatch finished; diagnostics may buffer again
    emitter.instruction(&format!("ldr x11, [sp, #{}]", DIAG_SLOT_RESULT));
    emitter.instruction("cbnz x11, __rt_diag_warning_buffer_ret");              // handled (or already rendered by PHP): write nothing

    // -- nobody took it: php's default display, on stdout through the output-buffer layer --
    abi::emit_symbol_address(emitter, "x0", "_rt_diag_buf");                    // buffer = the accumulated diagnostic
    emitter.instruction(&format!("ldr x1, [sp, #{}]", DIAG_SLOT_LENGTH));       // length = what was accumulated
    emit_display_dispatch_aarch64(emitter, "buffered");

    emitter.label("__rt_diag_warning_buffer_ret");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // restore the fragment pointer and length
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // restore the caller-saved registers
    emitter.instruction("ldp x5, x6, [sp, #32]");                               // restore the caller-saved registers
    emitter.instruction("ldp x7, x8, [sp, #48]");                               // restore the caller-saved registers
    emitter.instruction("ldp x11, x12, [sp, #64]");                             // restore the caller-saved registers
    emitter.instruction("ldp x13, x14, [sp, #80]");                             // restore the caller-saved registers
    emitter.instruction("ldp x15, x17, [sp, #96]");                             // restore the caller-saved registers
    emitter.instruction("ldr x18, [sp, #112]");                                 // restore the platform register
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", DIAG_SLOT_LINKAGE)); // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", DIAG_FRAME_BYTES));         // release the diagnostic accumulation frame
    emitter.instruction("ret");                                                 // return to the raise site
}

/// Emits x86_64 Linux-specific diagnostic helpers for suppression depth and warning output.
///
/// Uses the System V AMD64 ABI: `rdi` holds the warning message pointer, `rsi` holds the
/// length, `edi` holds the file descriptor (set to 2 for stderr), and `eax`/`syscall`
/// invoke Linux `write`. The suppression counter `_rt_diag_suppression` is accessed via
/// RIP-relative addressing.
///
/// # Arguments
/// * `emitter` - The code emitter used to append instructions and labels.
/// * `features` - See [`emit_diagnostics`].
///
/// # ABI constraints
/// - `__rt_diag_push_suppression`: reads/writes `_rt_diag_suppression` via RIP-relative load/store.
/// - `__rt_diag_pop_suppression`: guards decrement against zero to prevent underflow.
/// - `__rt_diag_write`: uses Linux `write` syscall (number 1) with arguments in rdi, rsi, rdx.
fn emit_diagnostics_linux_x86_64(emitter: &mut Emitter, features: RuntimeFeatures) {
    emitter.blank();
    emitter.comment("--- runtime: diagnostics ---");

    emitter.label_global("__rt_diag_push_suppression");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_diag_suppression", 0);    // load the current nested diagnostic-suppression depth
    emitter.instruction("add r10, 1");                                          // enter one additional diagnostic-suppression scope
    abi::emit_store_reg_to_symbol(emitter, "r10", "_rt_diag_suppression", 0);   // publish the incremented diagnostic-suppression depth
    emitter.instruction("ret");                                                 // return to the suppressed expression wrapper

    emitter.label_global("__rt_diag_pop_suppression");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_diag_suppression", 0);    // load the current nested diagnostic-suppression depth
    emitter.instruction("test r10, r10");                                       // check whether a suppression scope is active before decrementing
    emitter.instruction("jz __rt_diag_pop_done_linux_x86_64");                  // avoid underflow if suppression scopes are already balanced
    emitter.instruction("sub r10, 1");                                          // leave one diagnostic-suppression scope
    abi::emit_store_reg_to_symbol(emitter, "r10", "_rt_diag_suppression", 0);   // publish the decremented diagnostic-suppression depth
    emitter.label("__rt_diag_pop_done_linux_x86_64");
    emitter.instruction("ret");                                                 // return to the expression wrapper after restoring suppression state

    emitter.label_global("__rt_diag_write");
    if emitter.phpext_output { emit_phpext_diagnostic(emitter); return; }
    abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_diag_suppression", 0);    // load suppression depth before deciding whether to emit the warning
    emitter.instruction("test r10, r10");                                       // is runtime warning output currently suppressed?
    if features.diag_user_handler {
        emitter.instruction("jz __rt_diag_warning_live_linux_x86_64");          // not inside an @ scope: consider buffering
        emitter.instruction("xor r10d, r10d");
        abi::emit_store_reg_to_symbol(emitter, "r10", "_rt_diag_complete", 0);  // a dropped message must not mark the next one complete
        emitter.instruction("ret");                                             // suppress the warning while inside an active @ scope
        emitter.label("__rt_diag_warning_live_linux_x86_64");
        abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_diag_dispatching", 0); // is a diagnostic already being handed to PHP?
        emitter.instruction("test r10, r10");                                   // a diagnostic raised inside the handler never re-enters
        emitter.instruction("jz __rt_diag_warning_buffer_linux_x86_64");        // ordinary diagnostic: accumulate it for the handler
        emitter.instruction("xor r10d, r10d");
        abi::emit_store_reg_to_symbol(emitter, "r10", "_rt_diag_complete", 0);  // written straight through, so nothing is pending
    } else {
        emitter.instruction("jnz __rt_diag_warning_done_linux_x86_64");         // suppress the warning while inside an active @ scope
    }
    emit_stdout_diagnostic_write_x86_64(emitter);
    emitter.label("__rt_diag_warning_done_linux_x86_64");
    emitter.instruction("ret");                                                 // return after either writing or suppressing the warning

    if features.diag_user_handler {
        emit_diag_buffered_path_x86_64(emitter);
    }
}

/// Emits the x86_64 accumulate-and-dispatch path of `__rt_diag_warning`.
///
/// Mirrors [`emit_diag_buffered_path_aarch64`]; see that function for why the message is
/// accumulated rather than written per fragment, and why the frame is this wide.
fn emit_diag_buffered_path_x86_64(emitter: &mut Emitter) {
    emitter.label("__rt_diag_warning_buffer_linux_x86_64");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable diagnostic frame
    emitter.instruction(&format!("sub rsp, {}", DIAG_FRAME_BYTES_X86));         // reserve the diagnostic accumulation frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the fragment pointer for the caller
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // preserve the fragment length for the caller
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // preserve caller-saved registers the PHP call would destroy
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // preserve caller-saved registers the PHP call would destroy

    // -- append the fragment --
    abi::emit_load_symbol_to_reg(emitter, "rax", "_rt_diag_buf_len", 0);        // rax = bytes already accumulated for this diagnostic
    abi::emit_symbol_address(emitter, "rcx", "_rt_diag_buf");
    emitter.label("__rt_diag_warning_append_linux_x86_64");
    emitter.instruction("test rsi, rsi");                                       // any fragment bytes left?
    emitter.instruction("jz __rt_diag_warning_appended_linux_x86_64");          // the whole fragment has been copied
    emitter.instruction("mov dl, BYTE PTR [rdi]");                              // read one fragment byte
    emitter.instruction("inc rdi");                                             // advance the source cursor
    emitter.instruction("dec rsi");                                             // one fewer fragment byte to copy
    emitter.instruction(&format!("cmp rax, {}", RT_DIAG_BUF_BYTES - 1));        // only the terminating newline fits from here on?
    emitter.instruction("jae __rt_diag_warning_tail_linux_x86_64");             // truncate, but keep the diagnostic's newline
    emitter.label("__rt_diag_warning_store_linux_x86_64");
    emitter.instruction("mov BYTE PTR [rcx + rax], dl");                        // append the byte to the accumulated diagnostic
    emitter.instruction("inc rax");                                             // advance the accumulator cursor
    emitter.instruction("jmp __rt_diag_warning_append_linux_x86_64");           // continue copying the fragment
    emitter.label("__rt_diag_warning_tail_linux_x86_64");
    emitter.instruction("cmp dl, 10");                                          // is this the diagnostic's terminating newline?
    emitter.instruction("jne __rt_diag_warning_append_linux_x86_64");           // drop the byte: the truncated message still ends in a newline
    emitter.instruction(&format!("cmp rax, {}", RT_DIAG_BUF_BYTES));            // is the newline's own slot taken already?
    emitter.instruction("jb __rt_diag_warning_store_linux_x86_64");             // no: terminate the truncated diagnostic
    emitter.instruction("jmp __rt_diag_warning_append_linux_x86_64");           // yes: it already ends in a newline
    emitter.label("__rt_diag_warning_appended_linux_x86_64");
    abi::emit_store_reg_to_symbol(emitter, "rax", "_rt_diag_buf_len", 0);       // publish the accumulated length

    // -- is the diagnostic complete? --
    emitter.instruction("test rax, rax");                                       // anything accumulated at all?
    emitter.instruction("jz __rt_diag_warning_buffer_ret_linux_x86_64");        // nothing accumulated yet
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_rt_diag_complete", 0);       // did the caller say this was the last fragment?
    emitter.instruction("xor edx, edx");
    abi::emit_store_reg_to_symbol(emitter, "rdx", "_rt_diag_complete", 0);      // the marker is consumed by exactly one diagnostic
    emitter.instruction("test rcx, rcx");
    emitter.instruction("jnz __rt_diag_warning_flush_linux_x86_64");            // a whole-message caller flushes without a newline
    abi::emit_symbol_address(emitter, "rcx", "_rt_diag_buf");
    emitter.instruction("mov dl, BYTE PTR [rcx + rax - 1]");                    // load the last accumulated byte
    emitter.instruction("cmp dl, 10");                                          // every rendered diagnostic ends with a newline
    emitter.instruction("jne __rt_diag_warning_buffer_ret_linux_x86_64");       // still mid-message: wait for the rest
    emitter.label("__rt_diag_warning_flush_linux_x86_64");

    // -- hand the whole diagnostic to PHP --
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep the length for the fallback write
    emitter.instruction("mov rsi, rax");                                        // arg 2 = accumulated length
    emitter.instruction("xor eax, eax");
    // Cleared BEFORE the call; see the AArch64 mirror for why.
    abi::emit_store_reg_to_symbol(emitter, "rax", "_rt_diag_buf_len", 0);       // the accumulator is now owned by this flush
    abi::emit_load_symbol_to_reg(emitter, "rdx", "_rt_diag_file_ptr", 0);       // arg 3 = raise-site file pointer (0 when unknown)
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_rt_diag_file_len", 0);       // arg 4 = raise-site file length
    abi::emit_load_symbol_to_reg(emitter, "r8", "_rt_diag_line", 0);            // arg 5 = raise-site line (0 when unknown)
    emitter.instruction("xor eax, eax");
    abi::emit_store_reg_to_symbol(emitter, "rax", "_rt_diag_file_ptr", 0);      // a location is consumed by exactly one diagnostic
    abi::emit_store_reg_to_symbol(emitter, "rax", "_rt_diag_file_len", 0);      // so the next one cannot inherit this one's
    abi::emit_store_reg_to_symbol(emitter, "rax", "_rt_diag_line", 0);          // and report a line it was never raised on
    abi::emit_load_symbol_to_reg(emitter, "rax", "_exc_handler_top", 0);        // the handler that would catch a throw escaping this dispatch
    abi::emit_store_reg_to_symbol(emitter, "rax", "_rt_diag_dispatch_handler", 0); // `__rt_throw_current` ends the dispatch when it unwinds to it
    emitter.instruction("mov rax, 1");
    abi::emit_store_reg_to_symbol(emitter, "rax", "_rt_diag_dispatching", 0);   // a diagnostic raised inside the handler must not re-enter
    abi::emit_load_symbol_to_reg(emitter, "rax", "_concat_off", 0);             // snapshot the shared concat cursor
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // the PHP call builds strings in the same scratch buffer
    abi::emit_symbol_address(emitter, "rdi", "_rt_diag_buf");                   // arg 1 = the accumulated diagnostic bytes
    abi::emit_call_label(emitter, &crate::names::function_symbol(crate::names::DIAG_RENDER_FUNCTION));
    emitter.instruction("mov QWORD PTR [rbp - 96], rax");                       // non-zero: the display is already taken care of
    emitter.instruction("mov rax, QWORD PTR [rbp - 88]");
    abi::emit_store_reg_to_symbol(emitter, "rax", "_concat_off", 0);            // restore the caller's concat cursor
    emitter.instruction("xor eax, eax");
    abi::emit_store_reg_to_symbol(emitter, "rax", "_rt_diag_dispatching", 0);   // dispatch finished; diagnostics may buffer again
    emitter.instruction("mov rax, QWORD PTR [rbp - 96]");
    emitter.instruction("test rax, rax");                                       // did PHP take responsibility for the display?
    emitter.instruction("jnz __rt_diag_warning_buffer_ret_linux_x86_64");       // handled (or already rendered by PHP): write nothing

    // -- nobody took it: php's default display, on stdout through the output-buffer layer --
    abi::emit_symbol_address(emitter, "rdi", "_rt_diag_buf");                   // buffer = the accumulated diagnostic
    emitter.instruction("mov rsi, QWORD PTR [rbp - 80]");                       // length = what was accumulated
    emit_display_dispatch_x86_64(emitter, "buffered");

    emitter.label("__rt_diag_warning_buffer_ret_linux_x86_64");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // restore the fragment pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // restore the fragment length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // restore the caller-saved registers
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // restore the caller-saved registers
    emitter.instruction("mov r8, QWORD PTR [rbp - 40]");                        // restore the caller-saved registers
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // restore the caller-saved registers
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // restore the caller-saved registers
    emitter.instruction("mov r11, QWORD PTR [rbp - 64]");                       // restore the caller-saved registers
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // restore the caller-saved registers
    emitter.instruction("mov rsp, rbp");                                        // release the diagnostic accumulation frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the raise site
}

/// Calls the host warning API with native state parked behind a C bailout guard.
fn emit_phpext_diagnostic(emitter: &mut Emitter) {
    let done = "L_phpext_diagnostic_done";
    abi::emit_frame_prologue(emitter, 16);
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_rt_diag_suppression", 0);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbnz {scratch}, {done}"));            // preserve native suppression before entering the host warning API
            emitter.instruction("mov x0, x1");                                  // adapt the raw warning pointer to the C callback ABI
            emitter.instruction("mov x1, x2");                                  // adapt the raw warning length to the C callback ABI
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {scratch}, {scratch}"));         // inspect native diagnostic suppression without changing the message arguments
            emitter.instruction(&format!("jnz {done}"));                        // keep suppressed warnings inside native code
        }
    }
    emitter.bl_c("elephc_php_warning");                                         // let real PHP dispatch warnings while the native image is parked
    crate::codegen_support::cdylib::emit_host_callback_check(emitter, done);
    emitter.label(done);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}
