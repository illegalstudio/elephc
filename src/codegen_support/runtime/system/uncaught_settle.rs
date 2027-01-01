//! Purpose:
//! Emits what an executable does with an exception nothing caught: call the
//! `set_exception_handler()` callback or write the fatal report, and then go on with the shutdown.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - `__rt_exit_land`, once every frame younger than `{main}` is unwound, calls
//!   `__rt_uncaught_settle`; `__rt_call_object_destructor` calls `__rt_shutdown_destructor` while
//!   `{main}` releases the script's variables.
//!
//! Key details:
//! - Both helpers hold a handler record of their own, so an exception or an `exit()` raised by
//!   the user's handler, or by a destructor its cleanup runs, comes back to the same place.
//! - The report ends with the marker of an `exit(255)`, so "reported" and "called `exit()`" are
//!   one case here: php-src runs no destructor after either one when a shutdown destructor
//!   caused it, and runs all of them otherwise.
//! - The user's handler is withdrawn while it runs and registered again afterwards, unless it
//!   registered another one. A handler that throws or exits stays withdrawn.
//! - `_exit_phase` is [`EXIT_PHASE_IN_DESTRUCTOR`] inside a shutdown destructor, so the objects
//!   its body releases throw into that body as usual.

use super::exit_unwind::{EXIT_MARKER_CLASS, EXIT_PHASE_DESTRUCTORS, EXIT_PHASE_IN_DESTRUCTOR};
use crate::codegen_support::callable_descriptor::CALLABLE_DESC_INVOKER_OFFSET;
use crate::codegen_support::runtime::exceptions::emit_guarded_cleanup_call;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::try_handlers::{
    TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET, TRY_HANDLER_SLOT_SIZE,
};
use crate::codegen_support::{abi, emit::Emitter};

const FRAME: usize = TRY_HANDLER_SLOT_SIZE + 80;
const HANDLER: usize = FRAME - 16;
const PENDING: usize = 8;
const ARGUMENTS: usize = 16;
const CALLABLE: usize = 24;
const CALLBACK: usize = 32;
const HANDLED: usize = 40;
const SCRATCH: usize = 48;
const OBJECT: usize = 8;

const HANDLER_CALLABLE: &str = "_php_exception_handler_callable";
const HANDLER_VALUE: &str = "_php_exception_handler_value";

/// What `settle` owns while the user's handler runs, with the helper releasing each.
const OWNERS: [(usize, &str); 3] = [
    (ARGUMENTS, "__rt_decref_mixed"),
    (CALLABLE, "__rt_callable_descriptor_release"),
    (CALLBACK, "__rt_decref_mixed"),
];

/// Emits `__rt_uncaught_settle` and `__rt_shutdown_destructor`.
pub fn emit_uncaught_settle(emitter: &mut Emitter) {
    emit_settle(emitter);
    emit_shutdown_destructor(emitter);
}

/// Publishes a handler record in the frame and saves its jump buffer.
///
/// The code that follows runs twice: with a zero result register now, and with a non-zero one
/// each time something is thrown to the record.
fn arm(a: &mut Asm) {
    let ret = a.ret;
    for (symbol, slot) in [
        ("_exc_handler_top", HANDLER),
        ("_exc_call_frame_top", HANDLER - 8),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::emit_load_symbol_to_reg(a.e, ret, symbol, 0);
        abi::store_at_offset(a.e, ret, slot);
    }
    abi::emit_frame_slot_address(a.e, ret, HANDLER);
    abi::emit_store_reg_to_symbol(a.e, ret, "_exc_handler_top", 0);
    let buffer = a.arg(0);
    abi::emit_frame_slot_address(a.e, buffer, HANDLER - TRY_HANDLER_JMP_BUF_OFFSET);
    a.e.save_exception_handler();
}

/// Restores the `@` depth the record was armed with.
fn restore_diagnostics(a: &mut Asm) {
    let ret = a.ret;
    abi::load_at_offset(a.e, ret, HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET);
    abi::emit_store_reg_to_symbol(a.e, ret, "_rt_diag_suppression", 0);
}

/// Makes the record's older handler the active one again.
fn disarm(a: &mut Asm) {
    let ret = a.ret;
    abi::load_at_offset(a.e, ret, HANDLER);
    abi::emit_store_reg_to_symbol(a.e, ret, "_exc_handler_top", 0);
}

/// Emits `__rt_uncaught_settle`, which consumes the exception in `_exc_value` and returns 1 when
/// the user's handler took it, or 0 when it was reported or was the marker of an `exit()`.
///
/// The caller must be reached through an armed landing in `{main}`: the report ends by throwing
/// an exit marker, which needs one.
fn emit_settle(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: uncaught_settle ---");
    emitter.label_global("__rt_uncaught_settle");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_uncaught_settle");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    for slot in [PENDING, ARGUMENTS, CALLABLE, CALLBACK, HANDLED] {
        abi::emit_store_zero_to_local_slot(a.e, slot);
    }
    arm(&mut a);
    a.bri(Cond::Eq, ret, 0, "settle");

    a.note("-- the handler threw or called exit(): release what its call owned first --");
    restore_diagnostics(&mut a);
    abi::emit_load_symbol_to_reg(a.e, ret, "_exc_value", 0);
    a.store(ret, PENDING);
    abi::emit_store_zero_to_symbol(a.e, "_exc_value", 0);
    for (slot, release) in OWNERS {
        release_owner(&mut a, slot, release);
    }
    a.load(ret, PENDING);
    abi::emit_store_reg_to_symbol(a.e, ret, "_exc_value", 0);
    abi::emit_store_zero_to_local_slot(a.e, PENDING);

    a.label("settle");
    abi::emit_load_symbol_to_reg(a.e, t0, "_exc_value", 0);
    a.bri(Cond::Eq, t0, 0, "done");
    a.load_word(t0, t0, 0);
    a.bri(Cond::Eq, t0, EXIT_MARKER_CLASS, "ended");
    abi::emit_load_symbol_to_reg(a.e, t0, HANDLER_CALLABLE, 0);
    a.bri(Cond::Eq, t0, 0, "report");
    a.load_word(t1, t0, CALLABLE_DESC_INVOKER_OFFSET);
    a.bri(Cond::Ne, t1, 0, "handle");
    a.note("-- no handler: the report writes PHP's fatal text and throws the marker of exit(255) --");
    a.label("report");
    abi::emit_jump(a.e, "__rt_report_uncaught_exception");

    a.label("handle");
    for (symbol, slot) in [(HANDLER_CALLABLE, CALLABLE), (HANDLER_VALUE, CALLBACK)] {
        abi::emit_load_symbol_to_reg(a.e, ret, symbol, 0);
        a.store(ret, slot);
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    build_arguments(&mut a);
    let (descriptor, arguments, invoker) = (a.arg(0), a.arg(1), a.t[2]);
    a.load(descriptor, CALLABLE);
    a.load(arguments, ARGUMENTS);
    a.load_word(invoker, descriptor, CALLABLE_DESC_INVOKER_OFFSET);
    abi::emit_call_reg(a.e, invoker);
    a.note("-- the return value is discarded, and the exception goes before the handler is back --");
    a.call("__rt_decref_mixed");
    a.load(ret, ARGUMENTS);
    abi::emit_store_zero_to_local_slot(a.e, ARGUMENTS);
    a.call("__rt_decref_mixed");
    a.li(ret, 1);
    a.store(ret, HANDLED);
    for symbol in [HANDLER_CALLABLE, HANDLER_VALUE] {
        abi::emit_load_symbol_to_reg(a.e, ret, symbol, 0);
        a.bri(Cond::Ne, ret, 0, "replaced");
    }
    for (symbol, slot) in [(HANDLER_CALLABLE, CALLABLE), (HANDLER_VALUE, CALLBACK)] {
        a.load(ret, slot);
        abi::emit_store_reg_to_symbol(a.e, ret, symbol, 0);
        abi::emit_store_zero_to_local_slot(a.e, slot);
    }
    a.jmp("done");
    a.note("-- the handler registered another one: drop the old registration --");
    a.label("replaced");
    for (slot, release) in OWNERS {
        release_owner(&mut a, slot, release);
    }
    a.load(ret, PENDING);
    abi::emit_store_zero_to_local_slot(a.e, PENDING);
    abi::emit_store_reg_to_symbol(a.e, ret, "_exc_value", 0);
    a.jmp("settle");

    a.note("-- reported, or exit(): after a shutdown destructor, PHP runs no later one --");
    a.label("ended");
    abi::emit_store_zero_to_local_slot(a.e, HANDLED);
    abi::emit_load_symbol_to_reg(a.e, ret, "_exit_phase", 0);
    abi::emit_store_reg_to_symbol(a.e, ret, "_exit_no_destructors", 0);
    abi::emit_load_symbol_to_reg(a.e, ret, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(a.e, "_exc_value", 0);
    a.call("__rt_decref_any");
    a.label("done");
    disarm(&mut a);
    a.load(ret, HANDLED);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Clears an owner slot and releases its value, chaining what the release throws to `PENDING`.
fn release_owner(a: &mut Asm, slot: usize, release: &str) {
    let ret = a.ret;
    let empty = a.fresh("empty");
    a.load(ret, slot);
    a.branch_const(Cond::Eq, ret, 0, &empty);
    abi::emit_store_zero_to_local_slot(a.e, slot);
    emit_guarded_cleanup_call(a.e, release, ret, PENDING);
    a.bind(&empty);
}

/// Moves the exception out of `_exc_value` into the boxed one-element argument array of the
/// user's handler, in `ARGUMENTS`. php-src clears the exception before the call as well, so one
/// the handler throws does not get it as its previous exception.
fn build_arguments(a: &mut Asm) {
    let ret = a.ret;
    box_value(a, 6, "_exc_value");
    a.store(ret, ARGUMENTS);
    abi::emit_load_symbol_to_reg(a.e, ret, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(a.e, "_exc_value", 0);
    a.call("__rt_decref_any");
    let (first, second) = (a.arg(0), a.arg(1));
    a.li(first, 1);
    a.li(second, 8);
    a.call("__rt_array_new");
    a.mov(first, ret);
    a.load(second, ARGUMENTS);
    a.call("__rt_array_push_refcounted");
    a.store(ret, SCRATCH);
    a.load(ret, ARGUMENTS);
    a.call("__rt_decref_mixed");
    let [tag, low, high] = a.boxed;
    a.load(low, SCRATCH);
    a.li(tag, 4);
    a.li(high, 0);
    a.call("__rt_mixed_from_value");
    a.store(ret, ARGUMENTS);
    a.load(ret, SCRATCH);
    a.call("__rt_decref_any");
}

/// Boxes the heap value a data word points to; the box takes its own reference.
fn box_value(a: &mut Asm, kind: i64, symbol: &str) {
    let [tag, low, high] = a.boxed;
    abi::emit_load_symbol_to_reg(a.e, low, symbol, 0);
    a.li(tag, kind);
    a.li(high, 0);
    a.call("__rt_mixed_from_value");
}

/// Emits `__rt_shutdown_destructor(object)`, which runs one destructor on behalf of `{main}` and
/// settles what it throws before the next value is released.
///
/// The object is in the first argument register. Its destructor state was already checked and
/// marked by `__rt_call_object_destructor`.
fn emit_shutdown_destructor(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_destructor ---");
    emitter.label_global("__rt_shutdown_destructor");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_shutdown_destructor");
    let ret = a.ret;
    let object = a.arg(0);
    a.store(object, OBJECT);
    abi::emit_store_imm_to_symbol(a.e, "_exit_phase", 0, EXIT_PHASE_IN_DESTRUCTOR);
    arm(&mut a);
    a.bri(Cond::Ne, ret, 0, "threw");
    a.load(object, OBJECT);
    a.call("__rt_call_object_destructor_body");
    disarm(&mut a);
    a.jmp("done");
    a.label("threw");
    restore_diagnostics(&mut a);
    disarm(&mut a);
    a.call("__rt_uncaught_settle");
    a.label("done");
    abi::emit_store_imm_to_symbol(a.e, "_exit_phase", 0, EXIT_PHASE_DESTRUCTORS);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target keeps a handler record around the user's handler and around the destructor,
    /// and withdraws the handler before it calls it.
    #[test]
    fn settle_guards_the_handler_and_the_destructor_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for pic in [false, true] {
                let target = Target::parse(name).unwrap();
                let mut emitter = Emitter::new(target);
                emitter.pic_data_refs = pic;
                emit_uncaught_settle(&mut emitter);
                let asm = emitter.output();
                let (settle, destructor) = asm.split_once("__rt_shutdown_destructor:").unwrap();
                let save = target.extern_symbol("_setjmp");
                let withdrawn = settle.find("__rt_uncaught_settle_handle:").unwrap();
                let built = settle.find("__rt_array_push_refcounted").unwrap();
                assert!(settle.find(&save).unwrap() < withdrawn && withdrawn < built, "{name}, PIC={pic}");
                assert!(settle.contains("__rt_report_uncaught_exception"), "{name}, PIC={pic}");
                let body = destructor.find("__rt_call_object_destructor_body").unwrap();
                let settled = destructor.find("__rt_uncaught_settle").unwrap();
                assert!(destructor.find(&save).unwrap() < body && body < settled, "{name}, PIC={pic}");
            }
        }
    }
}
