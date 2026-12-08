//! Purpose:
//! Owns temporary stream-context options and notification callbacks in application requests.
//!
//! Called from:
//! - Application request boundaries and stream-context lowering in application builds.
//!
//! Key details:
//! - A replacement is published before releasing the preceding owner, including on re-entry.
//! - Options retain a borrowed input; callback publication adopts an already retained descriptor.
//! - Legacy request-lifecycle lowering is unchanged.

use crate::codegen_support::runtime::resources::layout::{
    CONTEXT_NOTIFIER_OFFSET, CONTEXT_OPTIONS_OFFSET, CONTEXT_PARAMS_OFFSET,
};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch, runtime::CleanupScope};

/// Emits two ownership-aware stores and a resumable ambient request reset.
pub(super) fn emit(emitter: &mut Emitter) {
    // Empty options can retain indexed-array storage, so release by runtime kind.
    store(emitter, "options", "_stream_context_options", "__rt_decref_any", true);
    store(emitter, "notification", "_stream_notification_callback", "__rt_callable_descriptor_release", false);
    emit_default_context_children_reset(emitter);
    let scope = CleanupScope { arm: 0, x86: 40 };
    let result = abi::int_result_reg(emitter);
    emitter.label_global("__rt_web_ambient_reset");
    abi::emit_frame_prologue(emitter, 64);
    scope.begin(emitter);
    emitter.label("__rt_web_ambient_reset_again");
    // The default context keeps its registry identity across application requests. Its options,
    // parameters and notification callback belong to the request that attached them, so detach
    // and release them here; clearing only the construction scratch globals left the retained
    // state carrying them into the next request.
    scope.call(emitter, "__rt_web_default_context_children_reset", false);
    for (symbol, helper) in [
        ("_stream_context_options", "__rt_decref_any"),
        ("_stream_notification_callback", "__rt_callable_descriptor_release"),
    ] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
        scope.call(emitter, helper, false);
    }
    for symbol in ["_stream_context_options", "_stream_notification_callback"] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::emit_branch_if_int_result_nonzero(emitter, "__rt_web_ambient_reset_again");
    }
    abi::emit_store_zero_to_symbol(emitter, "_silent_wrapper_fd", 0);
    finish(emitter, scope, "__rt_web_ambient_reset_done");
}

/// Emits the request-boundary reset of the persistent default context's request-local children.
///
/// The default context state itself must survive: streams opened with the default context keep a
/// borrowed state pointer, so destroying or replacing the state would leave them dangling. Only
/// the state's options, params and notification descriptor are detached and released, oldest
/// child first, and the scan restarts after each release because a destructor may attach new
/// request state.
fn emit_default_context_children_reset(emitter: &mut Emitter) {
    let scope = CleanupScope { arm: 0, x86: 40 };
    emitter.label_global("__rt_web_default_context_children_reset");
    abi::emit_frame_prologue(emitter, 64);
    scope.begin(emitter);
    emitter.label("__rt_web_default_context_children_again");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x0", "_stream_default_context_handle", 0);
            emitter.instruction("cbz x0, __rt_web_default_context_children_clear"); // no default context was created in this worker
            abi::emit_call_label(emitter, "__rt_context_state");
            emitter.instruction("cbz x0, __rt_web_default_context_children_clear"); // a stale handle owns no state to clear
            emitter.instruction("mov x10, x0");                                 // preserve the persistent state while detaching children
            emitter.instruction(&format!("ldr x0, [x10, #{}]", CONTEXT_OPTIONS_OFFSET)); // the request's options hash
            emitter.instruction(&format!("str xzr, [x10, #{}]", CONTEXT_OPTIONS_OFFSET)); // detach before its destructors can re-enter
            emitter.instruction("cbnz x0, __rt_web_default_context_children_release"); // release the detached options hash
            emitter.instruction(&format!("ldr x0, [x10, #{}]", CONTEXT_PARAMS_OFFSET)); // the request's params payload
            emitter.instruction(&format!("str xzr, [x10, #{}]", CONTEXT_PARAMS_OFFSET)); // detach before its destructors can re-enter
            emitter.instruction("cbnz x0, __rt_web_default_context_children_release"); // release the detached params payload
            emitter.instruction(&format!("ldr x0, [x10, #{}]", CONTEXT_NOTIFIER_OFFSET)); // the request's notification descriptor
            emitter.instruction(&format!("str xzr, [x10, #{}]", CONTEXT_NOTIFIER_OFFSET)); // detach before its destructors can re-enter
            emitter.instruction("cbz x0, __rt_web_default_context_children_clear"); // nothing left to release
            scope.call(emitter, "__rt_callable_descriptor_release", false);
            emitter.instruction("b __rt_web_default_context_children_again");   // a destructor may have attached new request state
            emitter.label("__rt_web_default_context_children_release");
            scope.call(emitter, "__rt_decref_any", false);
            emitter.instruction("b __rt_web_default_context_children_again");   // rescan from the live state after user callbacks
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "rdi", "_stream_default_context_handle", 0);
            emitter.instruction("test rdi, rdi");                               // has this worker created its default context?
            emitter.instruction("jz __rt_web_default_context_children_clear");  // no state to clear
            abi::emit_call_label(emitter, "__rt_context_state");
            emitter.instruction("test rax, rax");                               // did the handle resolve to a live context?
            emitter.instruction("jz __rt_web_default_context_children_clear");  // stale handles own no state to clear
            emitter.instruction("mov r10, rax");                                // preserve the persistent state while detaching children
            emitter.instruction(&format!("mov rax, QWORD PTR [r10 + {}]", CONTEXT_OPTIONS_OFFSET)); // the request's options hash
            emitter.instruction(&format!("mov QWORD PTR [r10 + {}], 0", CONTEXT_OPTIONS_OFFSET)); // detach before its destructors can re-enter
            emitter.instruction("test rax, rax");                               // was an options hash attached?
            emitter.instruction("jnz __rt_web_default_context_children_release"); // release the detached options hash
            emitter.instruction(&format!("mov rax, QWORD PTR [r10 + {}]", CONTEXT_PARAMS_OFFSET)); // the request's params payload
            emitter.instruction(&format!("mov QWORD PTR [r10 + {}], 0", CONTEXT_PARAMS_OFFSET)); // detach before its destructors can re-enter
            emitter.instruction("test rax, rax");                               // was a params payload attached?
            emitter.instruction("jnz __rt_web_default_context_children_release"); // release the detached params payload
            emitter.instruction(&format!("mov rax, QWORD PTR [r10 + {}]", CONTEXT_NOTIFIER_OFFSET)); // the request's notification descriptor
            emitter.instruction(&format!("mov QWORD PTR [r10 + {}], 0", CONTEXT_NOTIFIER_OFFSET)); // detach before its destructors can re-enter
            emitter.instruction("test rax, rax");                               // was a notification descriptor attached?
            emitter.instruction("jz __rt_web_default_context_children_clear");  // nothing left to release
            scope.call(emitter, "__rt_callable_descriptor_release", false);
            emitter.instruction("jmp __rt_web_default_context_children_again"); // a destructor may have attached new request state
            emitter.label("__rt_web_default_context_children_release");
            scope.call(emitter, "__rt_decref_any", false);
            emitter.instruction("jmp __rt_web_default_context_children_again"); // rescan from the live state after user callbacks
        }
    }
    emitter.label("__rt_web_default_context_children_clear");
    finish(emitter, scope, "__rt_web_default_context_children_done");
}

/// Publishes one retained input before retiring the detached preceding value.
fn store(emitter: &mut Emitter, suffix: &str, symbol: &str, release: &str, retain: bool) {
    let result = abi::int_result_reg(emitter);
    let scope = CleanupScope { arm: 0, x86: 40 };
    emitter.label_global(&format!("__rt_web_context_{suffix}_store"));
    // -- retain inputs before a previous owner's destructor can re-enter this store --
    abi::emit_frame_prologue(emitter, 64);
    abi::store_at_offset(emitter, result, 16);
    if retain { abi::emit_call_label(emitter, "__rt_incref"); }
    abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
    abi::store_at_offset(emitter, result, 8);
    abi::load_at_offset(emitter, result, 16);
    abi::emit_store_reg_to_symbol(emitter, result, symbol, 0);
    scope.begin(emitter);
    abi::load_at_offset(emitter, result, 8);
    scope.call(emitter, release, false);
    finish(emitter, scope, &format!("__rt_web_context_{suffix}_stored"));
}

/// Propagates a cleanup exception only after restoring the native frame and collector state.
fn finish(emitter: &mut Emitter, scope: CleanupScope, done: &str) {
    scope.finish(emitter);
    abi::emit_branch_if_int_result_zero(emitter, done);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_jump(emitter, "__rt_throw_current");
    emitter.label(done);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}
