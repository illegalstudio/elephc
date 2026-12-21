//! Purpose:
//! Emits the runtime queue behind PHP's `register_shutdown_function()`: registration, the
//! runner that calls the callbacks when the program ends, and the per-request release.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - `register_shutdown_function()` lowering calls `__rt_shutdown_register`.
//! - The exit paths call `__rt_shutdown_hook(force)`, which tail-calls the runner through the
//!   `_rt_shutdown_hook` slot only once a callback was registered, so the exit sequences need no
//!   local labels and a program that never registers one never reaches the runner.
//!
//! Key details:
//! - Each entry is a 32-byte raw heap block: next, descriptor, boxed argument container and the
//!   registration site's scope word. The queue owns one reference to the descriptor and the box.
//!   The block lives in the elephc heap like the values it points to, so a reset that reclaims
//!   the heap (`--emit phpext` after every native call) reclaims the queue with them.
//! - The runner pops the head before each call, so a callback registered during shutdown runs
//!   later in the same pass, and a node is never reached twice. It hands both owners to
//!   `__rt_callable_invoke_owned_descriptor_args`, which consumes them even when the callback
//!   throws.
//! - `_rt_shutdown_running` makes the exit paths run the queue once: `exit()` inside a callback
//!   reaches the runner again and stops the remaining callbacks, as in php-src. The uncaught
//!   exception dispatcher passes `force` after calling the user's exception handler, so the
//!   remaining callbacks still run, as php-src does for an exception escaping a callback.
//! - The runner clears `_exc_handler_top`, so an exception escaping a callback reaches the
//!   uncaught-exception path instead of a `catch` around the `exit()` that started shutdown.
//!   It also releases an uncaught exception that was already reported, so a later throw does
//!   not chain it as its previous exception.
//! - The release unlinks each node (clearing the tail with the last one) and frees its block
//!   before any destructor runs, then releases both owners under a cleanup scope: a destructor
//!   that registers a shutdown function starts a fresh queue the loop also drains, and one that
//!   throws propagates only once every node is released.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::CleanupScope;
use crate::codegen_support::{abi, emit::Emitter};

/// The data words of the queue, each eight bytes.
pub(crate) const SHUTDOWN_WORDS: [&str; 4] = [
    "_rt_shutdown_head",
    "_rt_shutdown_tail",
    "_rt_shutdown_running",
    "_rt_shutdown_hook",
];

const NODE_BYTES: i64 = 32;
const NODE_NEXT: usize = 0;
const NODE_DESCRIPTOR: usize = 8;
const NODE_ARGUMENTS: usize = 16;
const NODE_SCOPE: usize = 24;

const R_DESCRIPTOR: usize = 8;
const R_ARGUMENTS: usize = 16;
const R_SCOPE: usize = 24;
const REGISTER_FRAME: usize = 48;

const RUN_HANDLER: usize = 8;
const RUN_DESCRIPTOR: usize = 16;
const RUN_ARGUMENTS: usize = 24;
const RUN_SCOPE: usize = 32;
const RUN_NODE: usize = 40;
const RUN_FRAME: usize = 64;

const RELEASE_NODE: usize = 8;
const RELEASE_DESCRIPTOR: usize = 16;
const RELEASE_ARGUMENTS: usize = 24;
const RELEASE_FRAME: usize = 64;
/// The cleanup record of `__rt_shutdown_release`, in the two words below its slots.
const RELEASE_CLEANUP: CleanupScope = CleanupScope { arm: 0, x86: RELEASE_FRAME - 16 };

/// Emits `__rt_shutdown_hook`, `__rt_shutdown_register`, `__rt_shutdown_run` and
/// `__rt_shutdown_release`.
pub fn emit_shutdown_functions(emitter: &mut Emitter) {
    assert!(REGISTER_FRAME - 16 >= R_SCOPE && RUN_FRAME - 16 >= RUN_NODE && RELEASE_FRAME - 32 >= RELEASE_ARGUMENTS);
    emit_hook(emitter);
    emit_register(emitter);
    emit_run(emitter);
    emit_release(emitter);
}

/// Emits `__rt_shutdown_hook(force)`, the entry every exit path calls: it tail-calls the runner
/// published in `_rt_shutdown_hook`, or returns when nothing was ever registered.
fn emit_hook(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_hook ---");
    emitter.label_global("__rt_shutdown_hook");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_shutdown_hook", 0);
            emitter.instruction("cbz x9, __rt_shutdown_hook_none");             // nothing registered: no runner to call
            emitter.instruction("br x9");                                       // tail-call the runner with force still in x0
            emitter.label("__rt_shutdown_hook_none");
            emitter.instruction("ret");                                         // back to the exit sequence
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r11", "_rt_shutdown_hook", 0);
            emitter.instruction("test r11, r11");                               // was a shutdown callback ever registered?
            emitter.instruction("jz __rt_shutdown_hook_none");                  // nothing registered: no runner to call
            emitter.instruction("jmp r11");                                     // tail-call the runner with force still in rdi
            emitter.label("__rt_shutdown_hook_none");
            emitter.instruction("ret");                                         // back to the exit sequence
        }
    }
}

/// Emits `__rt_shutdown_register(descriptor, boxed_arguments, scope)`, which appends one node
/// owning both references and publishes the runner in `_rt_shutdown_hook`.
fn emit_register(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_register ---");
    emitter.label_global("__rt_shutdown_register");
    abi::emit_frame_prologue(emitter, REGISTER_FRAME);
    let mut a = Asm::new(emitter, "__rt_shutdown_register");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    for (index, slot) in [R_DESCRIPTOR, R_ARGUMENTS, R_SCOPE].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    a.li(ret, NODE_BYTES);
    a.call("__rt_heap_alloc");
    a.li(t0, 0);
    a.store_word(t0, ret, NODE_NEXT);
    for (slot, field) in [(R_DESCRIPTOR, NODE_DESCRIPTOR), (R_ARGUMENTS, NODE_ARGUMENTS), (R_SCOPE, NODE_SCOPE)] {
        a.load(t0, slot);
        a.store_word(t0, ret, field);
    }
    a.note("-- append: the first node is also the head --");
    abi::emit_load_symbol_to_reg(a.e, t1, "_rt_shutdown_tail", 0);
    a.bri(Cond::Ne, t1, 0, "link");
    abi::emit_store_reg_to_symbol(a.e, ret, "_rt_shutdown_head", 0);
    a.jmp("linked");
    a.label("link");
    a.store_word(ret, t1, NODE_NEXT);
    a.label("linked");
    abi::emit_store_reg_to_symbol(a.e, ret, "_rt_shutdown_tail", 0);
    a.symbol(t0, "__rt_shutdown_run");
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_shutdown_hook", 0);
    abi::emit_frame_restore(a.e, REGISTER_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_shutdown_run(force)`, which drains the queue in registration order.
///
/// With `force` zero it returns at once when shutdown already started; with `force` set it
/// keeps draining, which the uncaught-exception dispatcher needs after the user's handler.
fn emit_run(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_run ---");
    emitter.label_global("__rt_shutdown_run");
    abi::emit_frame_prologue(emitter, RUN_FRAME);
    let mut a = Asm::new(emitter, "__rt_shutdown_run");
    let [t0, t1, ..] = a.t;
    let force = a.arg(0);
    a.bri(Cond::Ne, force, 0, "start");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_shutdown_running", 0);
    a.bri(Cond::Ne, t0, 0, "done");
    a.label("start");
    a.li(t0, 1);
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_shutdown_running", 0);

    a.note("-- an escaping throw is uncaught, never a catch around the exit that began shutdown --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_exc_handler_top", 0);
    a.store(t0, RUN_HANDLER);
    abi::emit_store_zero_to_symbol(a.e, "_exc_handler_top", 0);

    a.note("-- release an already reported exception so a later throw does not chain it --");
    let exception = a.ret;
    abi::emit_load_symbol_to_reg(a.e, exception, "_exc_value", 0);
    a.bri(Cond::Eq, exception, 0, "next");
    abi::emit_store_zero_to_symbol(a.e, "_exc_value", 0);
    a.call("__rt_decref_any");

    a.label("next");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_shutdown_head", 0);
    a.bri(Cond::Eq, t0, 0, "drained");
    a.note("-- the node stays in the frame: a symbol store may borrow a temporary as scratch --");
    a.store(t0, RUN_NODE);
    a.load_word(t1, t0, NODE_NEXT);
    abi::emit_store_reg_to_symbol(a.e, t1, "_rt_shutdown_head", 0);
    a.bri(Cond::Ne, t1, 0, "popped");
    abi::emit_store_zero_to_symbol(a.e, "_rt_shutdown_tail", 0);
    a.label("popped");
    a.load(t0, RUN_NODE);
    for (field, slot) in [(NODE_DESCRIPTOR, RUN_DESCRIPTOR), (NODE_ARGUMENTS, RUN_ARGUMENTS), (NODE_SCOPE, RUN_SCOPE)] {
        a.load_word(t1, t0, field);
        a.store(t1, slot);
    }
    let block = a.ret;
    a.mov(block, t0);
    a.call("__rt_heap_free_safe");
    let (descriptor, arguments, scope) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(descriptor, RUN_DESCRIPTOR);
    a.load(arguments, RUN_ARGUMENTS);
    a.load(scope, RUN_SCOPE);
    a.call("__rt_callable_invoke_owned_descriptor_args");
    a.note("-- the callback's return value, in the result register, is discarded --");
    a.call("__rt_decref_mixed");
    a.jmp("next");

    a.label("drained");
    a.load(t0, RUN_HANDLER);
    abi::emit_store_reg_to_symbol(a.e, t0, "_exc_handler_top", 0);
    a.label("done");
    abi::emit_frame_restore(a.e, RUN_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_shutdown_release`, which drops every queued callback without calling it and
/// rearms the queue. `--web` uses it between requests.
///
/// Each node is unlinked, with the tail cleared when it was the last one, and its block freed
/// before its owners are released: a destructor that calls `register_shutdown_function()` then
/// starts a new queue instead of linking into the freed block, and the loop releases that node
/// too. The owners are released under a cleanup scope, so a throwing destructor neither skips
/// the descriptor nor the remaining nodes; the throw propagates once the queue is empty.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_release ---");
    emitter.label_global("__rt_shutdown_release");
    abi::emit_frame_prologue(emitter, RELEASE_FRAME);
    let mut a = Asm::new(emitter, "__rt_shutdown_release");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    RELEASE_CLEANUP.begin(a.e);
    a.label("next");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_shutdown_head", 0);
    a.bri(Cond::Eq, t0, 0, "done");
    a.note("-- the node stays in the frame: a symbol store may borrow a temporary as scratch --");
    a.store(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_NEXT);
    abi::emit_store_reg_to_symbol(a.e, t1, "_rt_shutdown_head", 0);
    a.load(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_NEXT);
    a.bri(Cond::Ne, t1, 0, "unlinked");
    a.note("-- the last node leaves an empty queue, which a registration then starts afresh --");
    abi::emit_store_zero_to_symbol(a.e, "_rt_shutdown_tail", 0);
    a.label("unlinked");
    a.load(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_ARGUMENTS);
    a.store(t1, RELEASE_ARGUMENTS);
    a.load_word(t1, t0, NODE_DESCRIPTOR);
    a.store(t1, RELEASE_DESCRIPTOR);
    a.mov(ret, t0);
    a.call("__rt_heap_free_safe");
    a.note("-- both owners are released even when a destructor throws --");
    a.load(ret, RELEASE_ARGUMENTS);
    RELEASE_CLEANUP.call(a.e, "__rt_decref_mixed", false);
    a.load(ret, RELEASE_DESCRIPTOR);
    RELEASE_CLEANUP.call(a.e, "__rt_callable_descriptor_release", false);
    a.jmp("next");
    a.label("done");
    for symbol in SHUTDOWN_WORDS {
        if symbol != "_rt_shutdown_hook" {
            abi::emit_store_zero_to_symbol(a.e, symbol, 0);
        }
    }
    RELEASE_CLEANUP.finish(a.e);
    a.bri(Cond::Eq, ret, 0, "released");
    a.note("-- an escaping destructor propagates once every node is released --");
    abi::emit_frame_restore(a.e, RELEASE_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("released");
    abi::emit_frame_restore(a.e, RELEASE_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies the four helpers are emitted on both architectures and reach the owned-args
    /// invocation boundary and the release helpers.
    #[test]
    fn shutdown_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_shutdown_functions(&mut emitter);
            let assembly = emitter.output();
            for label in [
                "__rt_shutdown_hook:",
                "__rt_shutdown_register:",
                "__rt_shutdown_run:",
                "__rt_shutdown_release:",
            ] {
                assert!(assembly.contains(label), "{name}: {label}");
            }
            for helper in [
                "__rt_callable_invoke_owned_descriptor_args",
                "__rt_callable_descriptor_release",
                "__rt_decref_mixed",
                "__rt_heap_alloc",
                "__rt_heap_free_safe",
                "_rt_shutdown_hook",
            ] {
                assert!(assembly.contains(helper), "{name}: {helper}");
            }
        }
    }

    /// Verifies the release clears the tail and frees each node before any destructor can run,
    /// releases both owners through the cleanup boundary, and rethrows only after the queue is
    /// rearmed (#2802).
    #[test]
    fn shutdown_release_frees_each_node_before_its_owners_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_shutdown_functions(&mut emitter);
            let assembly = emitter.output();
            let release = assembly.split_once("__rt_shutdown_release:").expect("release is emitted").1;
            let position = |needle: &str| release.find(needle).unwrap_or_else(|| panic!("{name}: {needle}"));
            let tail = position("_rt_shutdown_tail");
            let free = position("__rt_heap_free_safe");
            let arguments = position("__rt_decref_mixed");
            let descriptor = position("__rt_callable_descriptor_release");
            let rethrow = position("__rt_throw_current");
            assert!(tail < free && free < arguments && arguments < descriptor && descriptor < rethrow, "{name}");
            assert_eq!(release.matches("__rt_cleanup_call").count(), 2, "{name}: both owners are guarded");
        }
    }
}
