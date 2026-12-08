//! Purpose:
//! Emits runtime diagnostic suppression and the diagnostic-line writer.
//! Ordinary warnings are dispatched by the shared warning-line/handler adapter
//! (`warning_dispatch`), which hands each line that survives it to `__rt_diag_write` here; the
//! writer implements PHP-style @ suppression depth and routes the line to php's diagnostic stream.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` before PHP-visible helper emission.
//!
//! Key details:
//! - Suppression depth lives in _rt_diag_suppression.
//! - php's CLI writes diagnostics to STDOUT, not stderr, and through the OUTPUT BUFFER — MEASURED:
//!   `ob_start(fn($s) => "[[$s]]")` wraps a warning the same way it wraps an echo, and `2>&1
//!   1>/dev/null` shows an empty stderr. So `__rt_stdout_write` is the funnel, not a `write(2)`
//!   on fd 2, and a program that captures its own output sees its warnings like php does.
//! - One diagnostic is composed from SEVERAL calls here (head, name, tail). They accumulate in
//!   `_rt_diag_buf` and are written together when the piece carrying the newline arrives, so
//!   php's ` in FILE on line N` suffix is appended once per LINE rather than once per piece.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::abi;
use crate::codegen_support::RuntimeFeatures;

/// Emits runtime diagnostic helpers for suppression depth and warning output.
///
/// Dispatches to `emit_diagnostics_linux_x86_64` when targeting x86_64; otherwise
/// emits architecture-agnostic ARM64 diagnostic helpers inline. Each helper set
/// includes `__rt_diag_push_suppression`, `__rt_diag_pop_suppression`, and
/// `__rt_diag_write`, plus the shared `__rt_diag_warning` dispatcher.
///
/// # Arguments
/// * `emitter` - The code emitter used to append instructions and labels.
///
/// # ABI behavior
/// - `__rt_diag_push_suppression`: increments the global `_rt_diag_suppression` counter and returns.
/// - `__rt_diag_pop_suppression`: decrements the counter (guarded against underflow) and returns.
/// - `__rt_diag_write`: buffers the piece when suppression depth is zero, and writes the whole
///   line through `__rt_stdout_write` once it ends with a newline; silently returns when suppressed.
/// - `__rt_diag_warning`: dispatches full warning lines through handlers and reporting masks,
///   then through `__rt_diag_write`.
pub(crate) fn emit_diagnostics(emitter: &mut Emitter, features: RuntimeFeatures) {
    if features.handler_state || features.eval_bridge || features.web {
        super::handler_state::emit_handler_state(emitter);
    }
    super::error_handlers::emit_error_handler_invoke(emitter);
    super::error_handlers::emit_has_warning_handler(emitter);
    super::warning_dispatch::emit_warning_dispatch(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_diagnostics_linux_x86_64(emitter);
        emit_diag_write_raw(emitter);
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

    emitter.label_global("__rt_diag_push_filter_suppression");
    abi::emit_symbol_address(emitter, "x9", "_php_filter_suppression");
    emitter.instruction("ldr x10, [x9]");                                       // load the current filter-scope suppression depth
    emitter.instruction("add x10, x10, #1");                                    // enter one additional filter suppression scope
    emitter.instruction("str x10, [x9]");                                       // publish the incremented filter suppression depth
    emitter.instruction("ret");                                                 // return to the filtered open that silenced its inner opener

    emitter.label_global("__rt_diag_pop_filter_suppression");
    abi::emit_symbol_address(emitter, "x9", "_php_filter_suppression");
    emitter.instruction("ldr x10, [x9]");                                       // load the current filter-scope suppression depth
    emitter.instruction("cbz x10, __rt_diag_pop_filter_done");                  // avoid underflow if filter scopes are already balanced
    emitter.instruction("sub x10, x10, #1");                                    // leave one filter suppression scope
    emitter.instruction("str x10, [x9]");                                       // publish the decremented filter suppression depth
    emitter.label("__rt_diag_pop_filter_done");
    emitter.instruction("ret");                                                 // return to the open that is done with its inner opener

    // DIAGNOSTICS ROUTE THROUGH THE OUTPUT LAYER. php (display_errors=1 on the CLI) renders
    // diagnostics into the ordinary output surface, which output buffering captures in order
    // with echo/var_dump output — the curl_copy_handle_basic_006 EXPECTF order proves it.
    // `__rt_diag_write` therefore tail-paths through `__rt_stdout_write` instead of a raw
    // stderr syscall. The 7 producers share the leaf convention (ptr in x1, len in x2 on
    // AArch64; ptr in rdi, len in rsi on x86_64) and keep registers live across this call,
    // so this helper is non-leaf and preserves every volatile register around it.
    //
    // __rt_stdout_write takes the bytes as (ptr in x0, len in x1) on AArch64; the two
    // producer words shift over inside the preserved frame.
    emitter.label_global("__rt_diag_write");
    if emitter.phpext_output {
        emit_phpext_diagnostic(emitter);
        // The merged warning dispatcher hands every default-rendered diagnostic to the raw
        // writer. Under `--emit phpext` the raw writer is the same host-forwarding entry, but
        // it still needs its own symbol: the host SDK resolves runtime symbols by name.
        emit_diag_write_raw(emitter);
        return;
    }
    abi::emit_jump(emitter, "__rt_diag_write_raw");
    emit_diag_write_raw(emitter);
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
///
/// # ABI constraints
/// - `__rt_diag_push_suppression`: reads/writes `_rt_diag_suppression` via RIP-relative load/store.
/// - `__rt_diag_pop_suppression`: guards decrement against zero to prevent underflow.
/// - `__rt_diag_write`: uses Linux `write` syscall (number 1) with arguments in rdi, rsi, rdx.
fn emit_diagnostics_linux_x86_64(emitter: &mut Emitter) {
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

    emitter.label_global("__rt_diag_push_filter_suppression");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_php_filter_suppression", 0); // load the current filter-scope suppression depth
    emitter.instruction("add r10, 1");                                          // enter one additional filter suppression scope
    abi::emit_store_reg_to_symbol(emitter, "r10", "_php_filter_suppression", 0); // publish the incremented filter suppression depth
    emitter.instruction("ret");                                                 // return to the filtered open that silenced its inner opener

    emitter.label_global("__rt_diag_pop_filter_suppression");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_php_filter_suppression", 0); // load the current filter-scope suppression depth
    emitter.instruction("test r10, r10");                                       // check whether a filter scope is active before decrementing
    emitter.instruction("jz __rt_diag_pop_filter_done_linux_x86_64");           // avoid underflow if filter scopes are already balanced
    emitter.instruction("sub r10, 1");                                          // leave one filter suppression scope
    abi::emit_store_reg_to_symbol(emitter, "r10", "_php_filter_suppression", 0); // publish the decremented filter suppression depth
    emitter.label("__rt_diag_pop_filter_done_linux_x86_64");
    emitter.instruction("ret");                                                 // return to the open that is done with its inner opener

    //
    // __rt_diag_write routes through __rt_stdout_write (the output layer) with the same
    // argument spellings (ptr in rdi, len in rsi); it is non-leaf here so the producers'
    // live volatile registers survive the call.
    emitter.label_global("__rt_diag_write");
    if emitter.phpext_output { emit_phpext_diagnostic(emitter); return; }
    abi::emit_jump(emitter, "__rt_diag_write_raw");
}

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

/// Writes one already-formatted diagnostic fragment without buffering or a location tail.
///
/// The merged warning dispatcher composes the complete line itself (message + location) and must
/// not re-enter the legacy line buffer, which would add a second location and flush the leading
/// newline as its own diagnostic. Producers that still compose piecewise keep using
/// `__rt_diag_write`; only the dispatcher's default rendering uses this raw path.
pub(crate) fn emit_diag_write_raw(emitter: &mut Emitter) {
    if emitter.phpext_output {
        emitter.blank();
        emitter.comment("--- runtime: raw diagnostic fragment write ---");
        emitter.label_global("__rt_diag_write_raw");
        abi::emit_jump(emitter, "__rt_diag_write");
        return;
    }
    emitter.blank();
    emitter.comment("--- runtime: raw diagnostic fragment write ---");
    emitter.label_global("__rt_diag_write_raw");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("str x30, [sp, #-16]!");                        // preserve the return address: this helper calls through the output layer
            // `@` increments this depth; PHP suppresses every diagnostic category, including
            // the multi-fragment lines composed by trigger_error/prelude notices. The warning
            // dispatcher used to be the only check, so a raw fragment (null-argument
            // deprecations, prelude notices) escaped an enclosing `@`.
            abi::emit_symbol_address(emitter, "x9", "_rt_diag_suppression");
            emitter.instruction("ldr x10, [x9]");                               // nested `@` suppression depth
            emitter.instruction("cbnz x10, __rt_diag_raw_done");                // suppressed: emit no fragment
            abi::emit_symbol_address(emitter, "x9", "_rt_display_errors");
            emitter.instruction("ldr x10, [x9]");                               // display_errors display-copy mode
            emitter.instruction("cbz x10, __rt_diag_raw_done");                 // display_errors=0 renders nothing
            emitter.instruction("cmp x10, #2");                                 // does php send this copy to stderr?
            emitter.instruction("b.eq __rt_diag_raw_stderr");                   // route the raw fragment to fd 2
            emitter.instruction("mov x0, x1");                                  // __rt_stdout_write takes the pointer in x0
            emitter.instruction("mov x1, x2");                                  // and the byte count in x1
            abi::emit_call_label(emitter, "__rt_stdout_write");
            emitter.instruction("ldr x30, [sp], #16");                          // restore the return address the call inside clobbered
            emitter.instruction("ret");                                         // return to the caller
            emitter.label("__rt_diag_raw_stderr");
            emitter.instruction("mov x0, #2");                                  // fd = stderr
            emitter.syscall(4);                                                 // write the fragment to stderr
            emitter.instruction("ldr x30, [sp], #16");                          // restore the return address the entry push saved
            emitter.instruction("ret");                                         // return to the caller
            emitter.label("__rt_diag_raw_done");
            emitter.instruction("ldr x30, [sp], #16");                          // restore the return address the entry push saved
            emitter.instruction("ret");                                         // return to the caller
        }
        Arch::X86_64 => {
            emitter.instruction("sub rsp, 8");                                  // realign the stack for the nested stdout call
            // See the AArch64 arm: `@` suppresses raw fragments as well as dispatched warnings.
            abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_diag_suppression", 0);
            emitter.instruction("test r10, r10");                               // nested `@` suppression depth
            emitter.instruction("jnz __rt_diag_raw_done_x86");                  // suppressed: emit no fragment
            abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_display_errors", 0);
            emitter.instruction("test r10, r10");                               // display_errors display-copy mode
            emitter.instruction("jz __rt_diag_raw_done_x86");                   // display_errors=0 renders nothing
            emitter.instruction("cmp r10, 2");                                  // does php send this copy to stderr?
            emitter.instruction("je __rt_diag_raw_stderr_x86");                 // route the raw fragment to fd 2
            abi::emit_call_label(emitter, "__rt_stdout_write");                 // rdi/rsi already carry the fragment
            emitter.instruction("add rsp, 8");                                  // release the alignment slot
            emitter.instruction("ret");                                         // return to the caller
            emitter.label("__rt_diag_raw_stderr_x86");
            emitter.instruction("mov rdx, rsi");                                // move the value
            emitter.instruction("mov rsi, rdi");                                // write() length
            emitter.instruction("mov rdi, 2");                                  // write() buffer
            emitter.instruction("mov eax, 1");                                  // fd = stderr
            emitter.instruction("syscall");                                     // Linux write syscall
            emitter.label("__rt_diag_raw_done_x86");
            emitter.instruction("add rsp, 8");                                  // release the alignment slot
            emitter.instruction("ret");                                         // return to the caller
        }
    }
}
