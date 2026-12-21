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
//!   php-src does; with no handler it is an ordinary uncaught exception. Like php-src, the
//!   handler call pushes the registration on the handler stack and clears it, so a throw
//!   escaping the handler is reported as uncaught (exit 255), and restores it only when the
//!   handler left the registration empty.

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

/// The exception handler's registration words, in handler-stack node order (stack link first).
const HANDLER_NODE_FIELDS: [&str; 5] = [
    "_php_exception_handler_stack",
    "_php_exception_handler_value",
    "_php_exception_handler_callable",
    "_php_exception_handler_context",
    "_php_exception_handler_context_release",
];
/// Bytes of one exception-handler stack node.
const HANDLER_NODE_BYTES: i64 = 40;
const H_DESCRIPTOR: usize = 8;
const H_EXCEPTION: usize = 16;
const H_CELL: usize = 24;
const H_ARRAY: usize = 32;
const H_PENDING: usize = 40;
const H_CONTEXT: usize = 48;
const H_CONTEXT_RELEASE: usize = 56;
const H_FRAME: usize = 80;

/// Kind-word bit set once an object's destructor ran, or must never run.
const DESTRUCTED_BIT: u32 = 14;

/// Emits the two heap walks and the returning exception-handler call; `eval_bridge` says
/// whether eval can register a handler that owns an eval context.
pub(super) fn emit_shutdown_destructors(emitter: &mut Emitter, eval_bridge: bool) {
    assert!(WALK_FRAME - 32 >= RELEASED && H_FRAME - 16 >= H_CONTEXT_RELEASE);
    emit_call_destructors(emitter);
    emit_mark_destructed(emitter);
    emit_exception_handler_call(emitter, eval_bridge);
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
/// handler installed, out of the walk as an uncaught exception. A throw the handler call
/// reports back (see `emit_exception_handler_call`) is routed the same way.
fn emit_route_throw(a: &mut Asm<'_>, resume: &str) {
    let [t0, ..] = a.t;
    let ret = a.ret;
    let route = format!("{resume}_route");
    a.bri(Cond::Eq, ret, 0, resume);
    a.note("-- a destructor threw: the user exception handler takes it and the walk goes on --");
    a.label(&route);
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_exception_handler_callable", 0);
    a.bri(Cond::Eq, t0, 0, "uncaught");
    a.call("__rt_exception_handler_call_current");
    a.note("-- the handler call raised a throw of its own: route that one as well --");
    a.bri(Cond::Ne, ret, 0, &route);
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
/// As php-src does, entering the handler acts like `set_exception_handler()` with no handler:
/// the active registration is pushed on the handler stack and cleared, so a throw escaping
/// the handler finds none and is reported as uncaught (exit 255) instead of calling it again.
/// On return, a registration with no handler acts like `restore_exception_handler()` and pops
/// the stack: php's `set_exception_handler(null)` leaves UNDEF too, so it pops the entry that
/// set pushed. A handler that installed a callable keeps it, and its own registration stays
/// stacked. The call owns the descriptor, and with the eval bridge the eval context its eval
/// closure captures raw, so the handler's own restores cannot free either while it runs.
/// Returns 0, or 1 with a Throwable in `_exc_value` when dropping those owners ran a throwing
/// capture destructor (the handler unregistered itself), for the walk to route in turn.
fn emit_exception_handler_call(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.blank();
    emitter.comment("--- runtime: exception_handler_call_current ---");
    emitter.label_global("__rt_exception_handler_call_current");
    abi::emit_frame_prologue(emitter, H_FRAME);
    let mut a = Asm::new(emitter, "__rt_exception_handler_call_current");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let [tag, low, high] = a.boxed;
    a.note("-- push the registration on the handler stack and clear it for the call --");
    a.li(ret, HANDLER_NODE_BYTES);
    a.call("__rt_heap_alloc");
    a.mov(t1, ret);
    for (index, symbol) in HANDLER_NODE_FIELDS.into_iter().enumerate() {
        abi::emit_load_symbol_to_reg(a.e, t0, symbol, 0);
        a.store_word(t0, t1, index * 8);
    }
    a.note("-- symbol stores may borrow a temporary as scratch: they go through the result register --");
    a.mov(ret, t1);
    abi::emit_store_reg_to_symbol(a.e, ret, HANDLER_NODE_FIELDS[0], 0);
    a.load_word(ret, ret, 16);
    a.store(ret, H_DESCRIPTOR);
    a.note("-- the call owns the descriptor too: a nested restore may drop the stacked one --");
    a.call("__rt_incref");
    a.li(t0, 0);
    a.store(t0, H_CONTEXT);
    if eval_bridge {
        a.note("-- the call owns the eval context too: an eval closure's raw capture needs it alive --");
        abi::emit_load_symbol_to_reg(a.e, ret, HANDLER_NODE_FIELDS[3], 0);
        a.store(ret, H_CONTEXT);
        a.bri(Cond::Eq, ret, 0, "context_held");
        abi::emit_load_symbol_to_reg(a.e, ret, HANDLER_NODE_FIELDS[4], 0);
        a.store(ret, H_CONTEXT_RELEASE);
        let context = a.arg(0);
        a.load(context, H_CONTEXT);
        let retain = a.e.target.extern_symbol("__elephc_eval_context_retain");
        abi::emit_call_label(a.e, &retain);
        a.label("context_held");
    }
    for symbol in &HANDLER_NODE_FIELDS[1..] {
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
    a.load(first, H_DESCRIPTOR);
    a.load(second, H_CELL);
    a.load_word(t0, first, CALLABLE_DESC_INVOKER_OFFSET);
    abi::emit_call_reg(a.e, t0);
    a.call("__rt_decref_mixed");
    a.load(ret, H_CELL);
    a.call("__rt_decref_mixed");
    a.load(ret, H_EXCEPTION);
    a.call("__rt_decref_any");
    a.note("-- no handler installed (php's UNDEF, which set_exception_handler(null) also leaves) --");
    a.note("-- takes the stack top back, as a restore; a boxed null value goes with the release --");
    abi::emit_load_symbol_to_reg(a.e, ret, HANDLER_NODE_FIELDS[2], 0);
    a.bri(Cond::Ne, ret, 0, "registered");
    a.call("__rt_core_exception_handler_pop");
    a.label("registered");
    a.note("-- drop the call's descriptor owner; a capture destructor's throw goes back to the walk --");
    a.li(t0, 0);
    a.store(t0, H_PENDING);
    let (entry, payload, pending) = (a.arg(0), a.arg(1), a.arg(2));
    abi::emit_symbol_address(a.e, entry, "__rt_callable_descriptor_release");
    a.load(payload, H_DESCRIPTOR);
    a.area(pending, H_PENDING);
    a.call("__rt_cleanup_invoke");
    a.note("-- then the call's eval context owner, after the descriptor that captures it --");
    a.load(t0, H_CONTEXT);
    a.bri(Cond::Eq, t0, 0, "context_released");
    let (entry, payload, pending) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(entry, H_CONTEXT_RELEASE);
    a.load(payload, H_CONTEXT);
    a.area(pending, H_PENDING);
    a.call("__rt_cleanup_invoke");
    a.label("context_released");
    a.load(ret, H_PENDING);
    a.bri(Cond::Eq, ret, 0, "return");
    abi::emit_store_reg_to_symbol(a.e, ret, "_exc_value", 0);
    a.li(ret, 1);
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
            emit_shutdown_destructors(&mut emitter, false);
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

    /// With the eval bridge, the exit handler call retains the registration's eval context
    /// before the handler runs and releases that owner only after the call's descriptor owner,
    /// so the handler's own restores cannot free the context its eval closure runs in.
    #[test]
    fn exit_handler_call_holds_the_eval_context_across_the_call_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let retain = target.extern_symbol("__elephc_eval_context_retain");
            let mut emitter = Emitter::new(target);
            emit_shutdown_destructors(&mut emitter, true);
            let asm = emitter.output();
            let call = asm.split_once("__rt_exception_handler_call_current:").unwrap().1;
            let position = |needle: &str| call.find(needle).unwrap_or_else(|| panic!("{name}: {needle}"));
            assert!(position(&retain) < position("__rt_mixed_from_value"), "{name}: retained before the call");
            let after = &call[position("__rt_core_exception_handler_pop")..];
            assert_eq!(after.matches("__rt_cleanup_invoke").count(), 2, "{name}: descriptor, then context");
            let mut plain = Emitter::new(Target::parse(name).unwrap());
            emit_shutdown_destructors(&mut plain, false);
            assert!(!plain.output().contains("__elephc_eval_context_retain"), "{name}: no eval, no extern");
        }
    }
}
