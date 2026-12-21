//! Purpose:
//! Emits the program-end object destruction php-src runs before it frees the user handlers:
//! `__rt_shutdown_call_destructors` (`zend_objects_store_call_destructors`) and
//! `__rt_shutdown_mark_destructed` (`zend_objects_store_mark_destructed`), plus
//! `__rt_exception_handler_call_current`, which hands a destructor's throw to the user's
//! exception handler and returns.
//!
//! Called from:
//! - `crate::codegen_support::runtime::diagnostics::emit_diagnostics()` with the handler stacks.
//! - The CLI main epilogue, before `__rt_core_handlers_release_all`.
//!
//! Key details:
//! - Both walks read the physical heap tiles (`_heap_buf` .. `_heap_buf + _heap_off`) the way
//!   the heap-debug report does, and pick live objects (heap kind 4) whose destructor has not
//!   run yet (kind bit 14 clear, refcount bit 31 clear).
//! - The calling walk pins the object it destructs, so its tile stays a valid boundary while
//!   PHP code runs, and releases the previous pin after the destructor, in its own cleanup
//!   scope. Objects a destructor allocates past the cursor are reached too, as php-src reaches
//!   new handles.
//! - Each scope's throw goes to the user exception handler on its own, and the walk goes on, as
//!   php-src does; with no handler it is an ordinary uncaught exception. The handler is detached
//!   while it runs, so a throw escaping it is reported as uncaught (exit 255), as in php-src.

use crate::codegen_support::callable_descriptor::CALLABLE_DESC_INVOKER_OFFSET;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::CleanupScope;
use crate::codegen_support::sentinels::OBJECT_HEAP_KIND;
use crate::codegen_support::{abi, emit::Emitter};

const SCAN: usize = 8;
const PIN: usize = 16;
const OBJECT: usize = 24;
const RELEASED: usize = 32;
const WALK_FRAME: usize = 64;
/// The cleanup record of `__rt_shutdown_call_destructors`, in the two words below its slots.
const WALK_CLEANUP: CleanupScope = CleanupScope { arm: 0, x86: WALK_FRAME - 16 };

/// The exception handler's four registration words, detached while it runs.
const HANDLER_FIELDS: [&str; 4] = [
    "_php_exception_handler_value",
    "_php_exception_handler_callable",
    "_php_exception_handler_context",
    "_php_exception_handler_context_release",
];
/// Frame slots of the detached registration, in `HANDLER_FIELDS` order.
const H_DETACHED: [usize; 4] = [8, 16, 24, 32];
/// Frame slots of a registration the handler installed while it ran.
const H_INSTALLED: [usize; 4] = [40, 48, 56, 64];
const H_EXCEPTION: usize = 72;
const H_CELL: usize = 80;
const H_ARRAY: usize = 88;
const H_FRAME: usize = 112;

/// Kind-word bit set once an object's destructor ran, or must never run.
const DESTRUCTED_BIT: u32 = 14;

/// Emits the two heap walks and the returning exception-handler call.
pub(super) fn emit_shutdown_destructors(emitter: &mut Emitter) {
    assert!(WALK_FRAME - 32 >= RELEASED && H_FRAME - 16 >= H_ARRAY);
    emit_call_destructors(emitter);
    emit_mark_destructed(emitter);
    emit_exception_handler_call(emitter);
}

/// Emits the shared tile step: advances `SCAN` past the next tile and falls through with its
/// header in `t0` and its kind word in `t2` when the tile is a live object whose destructor
/// has not run; jumps to `next` for any other tile and to `done` past the heap's end.
fn emit_next_object(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, ..] = a.t;
    a.label("next");
    a.symbol(t1, "_heap_buf");
    abi::emit_load_symbol_to_reg(a.e, t2, "_heap_off", 0);
    a.add(t1, t2);
    a.load(t0, SCAN);
    a.br(Cond::Hs, t0, t1, "done");
    a.mov(t2, t1);
    a.sub(t2, t0);
    a.bri(Cond::Lo, t2, 16, "done");
    a.note("-- the header's first word holds the payload size, then the refcount --");
    a.load_word(t2, t0, 0);
    a.mov(t3, t2);
    a.shl(t3, 32);
    a.shr(t3, 32);
    a.bri(Cond::Lo, t3, 8, "done");
    a.addi(t3, 16);
    a.add(t3, t0);
    a.br(Cond::Hi, t3, t1, "done");
    a.store(t3, SCAN);
    a.shr(t2, 32);
    a.bri(Cond::Eq, t2, 0, "next");
    a.note("-- refcount bit 31: this object's destructor is already running --");
    a.shr(t2, 31);
    a.bri(Cond::Ne, t2, 0, "next");
    a.load_word(t2, t0, 8);
    a.mov(t3, t2);
    a.keep_low(t3, 8);
    a.bri(Cond::Ne, t3, OBJECT_HEAP_KIND as i64, "next");
    a.mov(t3, t2);
    a.shr(t3, DESTRUCTED_BIT);
    a.keep_low(t3, 1);
    a.bri(Cond::Ne, t3, 0, "next");
}

/// Emits `__rt_shutdown_call_destructors`, which runs the destructor of every live object once,
/// in heap order, while the user handlers are still installed.
///
/// Each step pins the object, runs its destructor under its own cleanup scope, then releases
/// the previous pin under another one: a destructor the release reaches (an object only the
/// previous one held) throws separately, so each throw reaches the exception handler alone, in
/// the order php-src's handle-ordered walk raises them.
fn emit_call_destructors(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_call_destructors ---");
    emitter.label_global("__rt_shutdown_call_destructors");
    abi::emit_frame_prologue(emitter, WALK_FRAME);
    let mut a = Asm::new(emitter, "__rt_shutdown_call_destructors");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.symbol(t0, "_heap_buf");
    a.store(t0, SCAN);
    a.li(t0, 0);
    a.store(t0, PIN);
    emit_next_object(&mut a);
    a.note("-- pin the object before the previous pin goes, so its tile stays a boundary --");
    a.mov(ret, t0);
    a.addi(ret, 16);
    a.store(ret, OBJECT);
    a.call("__rt_incref");
    WALK_CLEANUP.begin(a.e);
    let object = a.arg(0);
    a.load(object, OBJECT);
    WALK_CLEANUP.call(a.e, "__rt_call_object_destructor", true);
    a.note("-- the object outlives its destructor here: drop the in-progress guard bit 31 --");
    a.load(t0, OBJECT);
    a.subi(t0, 16);
    a.load_word(t1, t0, 0);
    let clear = match a.e.target.arch {
        Arch::AArch64 => format!("and {t1}, {t1}, #0x7fffffffffffffff"),
        Arch::X86_64 => format!("btr {t1}, 63"),
    };
    a.e.instruction(&clear);                                                    // clear the refcount's destruction-in-progress bit
    a.store_word(t1, t0, 0);
    WALK_CLEANUP.finish(a.e);
    emit_route_throw(&mut a, "destructed");
    a.label("destructed");
    a.note("-- the current object holds the next pin; release the previous one on its own --");
    a.load(t0, PIN);
    a.load(ret, OBJECT);
    a.store(ret, PIN);
    a.bri(Cond::Eq, t0, 0, "next");
    a.store(t0, RELEASED);
    WALK_CLEANUP.begin(a.e);
    a.load(ret, RELEASED);
    WALK_CLEANUP.call(a.e, "__rt_decref_any", false);
    WALK_CLEANUP.finish(a.e);
    emit_route_throw(&mut a, "next");

    a.label("done");
    a.load(t0, PIN);
    a.bri(Cond::Eq, t0, 0, "return");
    a.store(t0, RELEASED);
    a.li(t0, 0);
    a.store(t0, PIN);
    WALK_CLEANUP.begin(a.e);
    a.load(ret, RELEASED);
    WALK_CLEANUP.call(a.e, "__rt_decref_any", false);
    WALK_CLEANUP.finish(a.e);
    emit_route_throw(&mut a, "return");

    a.label("uncaught");
    abi::emit_frame_restore(a.e, WALK_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("return");
    abi::emit_frame_restore(a.e, WALK_FRAME);
    abi::emit_return(a.e);
}

/// Emits the step after a cleanup scope's `finish`: with no pending throw it goes on to
/// `resume`; a throw goes to the user exception handler and then to `resume`, or, with no
/// handler installed, out of the walk as an uncaught exception.
fn emit_route_throw(a: &mut Asm<'_>, resume: &str) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    a.bri(Cond::Eq, ret, 0, resume);
    a.note("-- a destructor threw: the user exception handler takes it and the walk goes on --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_exception_handler_callable", 0);
    a.bri(Cond::Eq, t0, 0, "uncaught");
    a.call("__rt_exception_handler_call_current");
    a.jmp(resume);
}

/// Emits `__rt_shutdown_mark_destructed`, which marks every live object destructed without
/// calling anything, so releasing what is left at program end runs no more PHP code.
fn emit_mark_destructed(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_mark_destructed ---");
    emitter.label_global("__rt_shutdown_mark_destructed");
    abi::emit_frame_prologue(emitter, WALK_FRAME);
    let mut a = Asm::new(emitter, "__rt_shutdown_mark_destructed");
    let [t0, _, t2, ..] = a.t;
    a.symbol(t0, "_heap_buf");
    a.store(t0, SCAN);
    emit_next_object(&mut a);
    let bit = 1u32 << DESTRUCTED_BIT;
    let mark = match a.e.target.arch {
        Arch::AArch64 => format!("orr {t2}, {t2}, #{bit}"),
        Arch::X86_64 => format!("or {t2}, {bit}"),
    };
    a.e.instruction(&mark);                                                     // record the destructor as run without running it
    a.store_word(t2, t0, 8);
    a.jmp("next");
    a.label("done");
    abi::emit_frame_restore(a.e, WALK_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_exception_handler_call_current`, which calls the installed user exception
/// handler with the Throwable in `_exc_value`, releases it and returns.
///
/// As php-src's `zend_user_exception_handler`, the registration is detached while the handler
/// runs: a throw escaping the handler finds no handler and ends the program as an uncaught
/// exception (php reports it fatally and exits 255) instead of calling the handler again. When
/// the handler returns, its registration is put back, unless it installed a new one: then the
/// new one stays and the detached one is released.
fn emit_exception_handler_call(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: exception_handler_call_current ---");
    emitter.label_global("__rt_exception_handler_call_current");
    abi::emit_frame_prologue(emitter, H_FRAME);
    let mut a = Asm::new(emitter, "__rt_exception_handler_call_current");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let [tag, low, high] = a.boxed;
    a.note("-- detach the registration for the duration of the call --");
    for (symbol, slot) in HANDLER_FIELDS.into_iter().zip(H_DETACHED) {
        abi::emit_load_symbol_to_reg(a.e, t0, symbol, 0);
        a.store(t0, slot);
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    abi::emit_load_symbol_to_reg(a.e, ret, "_exc_value", 0);
    a.store(ret, H_EXCEPTION);
    abi::emit_store_zero_to_symbol(a.e, "_exc_value", 0);
    a.note("-- the handler's one argument: an indexed array holding the boxed Throwable --");
    a.load(low, H_EXCEPTION);
    a.li(high, 0);
    a.li(tag, 6);
    a.call("__rt_mixed_from_value");
    a.store(ret, H_CELL);
    let (first, second) = (a.arg(0), a.arg(1));
    a.li(first, 1);
    a.li(second, 8);
    a.call("__rt_array_new");
    a.mov(first, ret);
    a.load(second, H_CELL);
    a.call("__rt_array_push_refcounted");
    a.store(ret, H_ARRAY);
    a.load(ret, H_CELL);
    a.call("__rt_decref_mixed");
    a.load(low, H_ARRAY);
    a.li(high, 0);
    a.li(tag, 4);
    a.call("__rt_mixed_from_value");
    a.store(ret, H_CELL);
    a.load(ret, H_ARRAY);
    a.call("__rt_decref_any");
    a.note("-- call the handler through its uniform invoker and drop what it returns --");
    a.load(first, H_DETACHED[1]);
    a.load(second, H_CELL);
    a.load_word(t0, first, CALLABLE_DESC_INVOKER_OFFSET);
    abi::emit_call_reg(a.e, t0);
    a.call("__rt_decref_mixed");
    a.load(ret, H_CELL);
    a.call("__rt_decref_mixed");
    a.load(ret, H_EXCEPTION);
    a.call("__rt_decref_any");
    a.note("-- put the registration back unless the handler installed a new one --");
    a.note("-- symbol accesses may borrow a temporary as scratch: they go through the result register --");
    abi::emit_load_symbol_to_reg(a.e, ret, HANDLER_FIELDS[1], 0);
    a.mov(t1, ret);
    abi::emit_load_symbol_to_reg(a.e, ret, HANDLER_FIELDS[0], 0);
    a.add(ret, t1);
    a.bri(Cond::Ne, ret, 0, "replaced");
    for (symbol, slot) in HANDLER_FIELDS.into_iter().zip(H_DETACHED) {
        a.load(ret, slot);
        abi::emit_store_reg_to_symbol(a.e, ret, symbol, 0);
    }
    a.jmp("return");
    a.label("replaced");
    a.note("-- keep the new registration; release the detached one through the shared release --");
    for ((symbol, detached), installed) in HANDLER_FIELDS.into_iter().zip(H_DETACHED).zip(H_INSTALLED) {
        abi::emit_load_symbol_to_reg(a.e, ret, symbol, 0);
        a.store(ret, installed);
        a.load(ret, detached);
        abi::emit_store_reg_to_symbol(a.e, ret, symbol, 0);
    }
    a.li(ret, 0);
    a.call("__rt_core_exception_handler_release");
    for (symbol, installed) in HANDLER_FIELDS.into_iter().zip(H_INSTALLED) {
        a.load(ret, installed);
        abi::emit_store_reg_to_symbol(a.e, ret, symbol, 0);
    }
    a.label("return");
    abi::emit_frame_restore(a.e, H_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target pins an object and runs its destructor before it releases the previous pin,
    /// routing each scope's throw to the user exception handler on its own.
    #[test]
    fn shutdown_walk_pins_before_destructing_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_shutdown_destructors(&mut emitter);
            let asm = emitter.output();
            let walk = asm.split_once("__rt_shutdown_call_destructors:").unwrap().1;
            let walk = walk.split_once("__rt_shutdown_mark_destructed:").unwrap().0;
            let position = |needle: &str| walk.find(needle).unwrap_or_else(|| panic!("{name}: {needle}"));
            assert!(position("__rt_incref") < position("__rt_call_object_destructor"), "{name}");
            assert!(position("__rt_call_object_destructor") < position("__rt_exception_handler_call_current"), "{name}");
            assert!(position("__rt_exception_handler_call_current") < position("__rt_decref_any"), "{name}: the previous pin goes after the destructor's throw is routed");
            assert!(walk.contains("__rt_throw_current"), "{name}: no handler leaves an uncaught throw");
            let mark = asm.split_once("__rt_shutdown_mark_destructed:").unwrap().1;
            let mark = mark.split_once("__rt_exception_handler_call_current:").unwrap().0;
            assert!(!mark.contains("__rt_call_object_destructor"), "{name}: marking runs no destructor");
        }
    }
}
