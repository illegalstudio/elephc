//! Purpose: own tick and shutdown callback queues.
//! Called from: the compiler's callback dispatchers.
//! Key details: unlink before releasing any owner that can run PHP destructors.

use crate::{abi, buffers::owned_bytes, cleanup::Scope as CleanupScope, Emitter, portable::{Asm, Cond}};

/// The data words of the tick list and counter, each eight bytes.
pub const TICK_WORDS: [&str; 3] = ["_rt_tick_head", "_rt_tick_tail", "_rt_tick_count"];

pub const NODE_NEXT: usize = 0;
pub const NODE_DESCRIPTOR: usize = 8;
pub const NODE_ARGUMENTS: usize = 16;
pub const NODE_SCOPE: usize = 24;
pub const NODE_CALLING: usize = 32;

const R_DESCRIPTOR: usize = 8;
const R_ARGUMENTS: usize = 16;
const R_SCOPE: usize = 24;
const REGISTER_FRAME: usize = 48;

const U_DESCRIPTOR: usize = 8;
const U_PREVIOUS: usize = 16;
const U_NODE: usize = 24;
const U_STATUS: usize = 32;
const U_ARGUMENTS: usize = 40;
const U_CALLBACK: usize = 48;
const UNREGISTER_FRAME: usize = 80;
/// The cleanup record of `__rt_tick_unregister`, in the two words below its slots.
const UNREGISTER_CLEANUP: CleanupScope = CleanupScope { arm: 0, x86: UNREGISTER_FRAME - 16 };

const RELEASE_NODE: usize = 8;
const RELEASE_DESCRIPTOR: usize = 16;
const RELEASE_ARGUMENTS: usize = 24;
const RELEASE_FRAME: usize = 64;
/// The cleanup record of `__rt_tick_release`, in the two words below its slots.
const RELEASE_CLEANUP: CleanupScope = CleanupScope { arm: 0, x86: RELEASE_FRAME - 16 };

/// Emits `__rt_tick_unregister(descriptor) -> running`, which removes the first entry whose
/// callable equals the borrowed descriptor. It skips a running match and returns 1 when it met
/// one, so the caller raises php-src's `Error`; otherwise it returns 0.
pub fn emit_unregister(emitter: &mut impl Emitter) {
    assert!(UNREGISTER_FRAME - 32 >= U_CALLBACK);
    emitter.blank();
    emitter.comment("--- runtime: tick_unregister ---");
    emitter.label_global("__rt_tick_unregister");
    abi::emit_frame_prologue(emitter, UNREGISTER_FRAME);
    let mut a = Asm::new(emitter, "__rt_tick_unregister");
    let [t0, t1, node, successor, ..] = a.t;
    let ret = a.ret;
    let descriptor = a.arg(0);
    a.store(descriptor, U_DESCRIPTOR);
    a.li(t0, 0);
    a.store(t0, U_PREVIOUS);
    a.store(t0, U_STATUS);
    abi::emit_load_symbol_to_reg(a.e, node, "_rt_tick_head", 0);
    a.label("next");
    a.bri(Cond::Eq, node, 0, "done");
    a.store(node, U_NODE);
    let (left, right) = (a.arg(0), a.arg(1));
    a.load_word(left, node, NODE_DESCRIPTOR);
    a.load(right, U_DESCRIPTOR);
    a.call("__rt_callable_same_target");
    a.load(node, U_NODE);
    a.bri(Cond::Eq, ret, 0, "skip");
    a.load_word(t0, node, NODE_CALLING);
    a.bri(Cond::Eq, t0, 0, "remove");
    a.note("-- a running match stays, and the caller raises php-src's Error --");
    a.li(t0, 1);
    a.store(t0, U_STATUS);
    a.label("skip");
    a.store(node, U_PREVIOUS);
    a.load_word(node, node, NODE_NEXT);
    a.jmp("next");

    a.label("remove");
    a.note("-- unlink first: releasing the owners may run destructors --");
    a.load_word(successor, node, NODE_NEXT);
    a.load(t1, U_PREVIOUS);
    a.bri(Cond::Ne, t1, 0, "link_previous");
    abi::emit_store_reg_to_symbol(a.e, successor, "_rt_tick_head", 0);
    a.jmp("unlinked");
    a.label("link_previous");
    a.store_word(successor, t1, NODE_NEXT);
    a.label("unlinked");
    a.load(node, U_NODE);
    abi::emit_load_symbol_to_reg(a.e, successor, "_rt_tick_tail", 0);
    a.br(Cond::Ne, successor, node, "released");
    a.load(t1, U_PREVIOUS);
    abi::emit_store_reg_to_symbol(a.e, t1, "_rt_tick_tail", 0);
    a.label("released");
    a.note("-- the owners move to the frame and the raw block is freed before any destructor --");
    a.load(node, U_NODE);
    a.load_word(t0, node, NODE_ARGUMENTS);
    a.store(t0, U_ARGUMENTS);
    a.load_word(t0, node, NODE_DESCRIPTOR);
    a.store(t0, U_CALLBACK);
    a.mov(ret, node);
    owned_bytes::emit_release_safe_result(a.e);
    UNREGISTER_CLEANUP.begin(a.e);
    emit_release_owners(&mut a, UNREGISTER_CLEANUP, U_ARGUMENTS, U_CALLBACK);
    UNREGISTER_CLEANUP.finish(a.e);
    a.bri(Cond::Eq, ret, 0, "done");
    abi::emit_frame_restore(a.e, UNREGISTER_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");

    a.label("done");
    a.load(ret, U_STATUS);
    abi::emit_frame_restore(a.e, UNREGISTER_FRAME);
    abi::emit_return(a.e);
}

/// Releases the argument box and then the descriptor a removed entry owned, each inside the
/// cleanup boundary `scope` the caller began, so a destructor that throws in the first still
/// lets the second run. The scope's `finish()` reports whether one of them threw.
fn emit_release_owners(a: &mut Asm<'_, impl Emitter>, scope: CleanupScope, arguments: usize, descriptor: usize) {
    let ret = a.ret;
    a.load(ret, arguments);
    scope.call(a.e, "__rt_decref_mixed", false);
    a.load(ret, descriptor);
    scope.call(a.e, "__rt_callable_descriptor_release", false);
}

/// Appends a descriptor, arguments and scope to the selected queue.
pub fn emit_register(emitter: &mut impl Emitter, tick: bool) {
    assert!(REGISTER_FRAME - 16 >= R_SCOPE);
    let (label, head, tail) = if tick {
        ("__rt_tick_register", TICK_WORDS[0], TICK_WORDS[1])
    } else {
        ("__rt_shutdown_register", SHUTDOWN_WORDS[0], SHUTDOWN_WORDS[1])
    };
    emitter.blank();
    emitter.comment(label);
    emitter.label_global(label);
    abi::emit_frame_prologue(emitter, REGISTER_FRAME);
    let mut a = Asm::new(emitter, label);
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    for (index, slot) in [R_DESCRIPTOR, R_ARGUMENTS, R_SCOPE].into_iter().enumerate() {
        let argument = a.arg(index);
        a.store(argument, slot);
    }
    let bytes = if tick { NODE_CALLING + 8 } else { NODE_SCOPE + 8 };
    a.li(ret, bytes as i64);
    owned_bytes::emit_allocate(a.e);
    a.li(t0, 0);
    a.store_word(t0, ret, NODE_NEXT);
    if tick {
        a.store_word(t0, ret, NODE_CALLING);
    }
    for (slot, field) in [(R_DESCRIPTOR, NODE_DESCRIPTOR), (R_ARGUMENTS, NODE_ARGUMENTS), (R_SCOPE, NODE_SCOPE)] {
        a.load(t0, slot);
        a.store_word(t0, ret, field);
    }
    a.note("-- append: the first entry is also the head --");
    abi::emit_load_symbol_to_reg(a.e, t1, tail, 0);
    a.bri(Cond::Ne, t1, 0, "link");
    abi::emit_store_reg_to_symbol(a.e, ret, head, 0);
    a.jmp("linked");
    a.label("link");
    a.store_word(ret, t1, NODE_NEXT);
    a.label("linked");
    abi::emit_store_reg_to_symbol(a.e, ret, tail, 0);
    if !tick {
        a.symbol(t0, "__rt_shutdown_run");
        abi::emit_store_reg_to_symbol(a.e, t0, SHUTDOWN_WORDS[3], 0);
    }
    abi::emit_frame_restore(a.e, REGISTER_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_tick_release`, which drops every tick function without calling it and resets
/// the counter, as php-src's request shutdown does. The CLI epilogue calls it after the
/// script's own variables are released, and `--web` between requests.
///
/// Each entry is unlinked, and the list's tail cleared with its last entry, before the owners
/// are released, so a destructor that registers a tick function starts a list the loop then
/// drops too. A destructor that throws does not stop the release: the exception propagates
/// once the list is empty.
pub fn emit_tick_release(emitter: &mut impl Emitter) {
    assert!(RELEASE_FRAME - 32 >= RELEASE_ARGUMENTS);
    emitter.blank();
    emitter.comment("--- runtime: tick_release ---");
    emitter.label_global("__rt_tick_release");
    abi::emit_frame_prologue(emitter, RELEASE_FRAME);
    let mut a = Asm::new(emitter, "__rt_tick_release");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    RELEASE_CLEANUP.begin(a.e);
    a.label("next");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_tick_head", 0);
    a.bri(Cond::Eq, t0, 0, "done");
    a.note("-- the entry stays in the frame: a symbol store may borrow a temporary as scratch --");
    a.store(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_NEXT);
    abi::emit_store_reg_to_symbol(a.e, t1, "_rt_tick_head", 0);
    a.load(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_NEXT);
    a.bri(Cond::Ne, t1, 0, "unlinked");
    a.note("-- the last entry leaves an empty list, which a registration then starts afresh --");
    abi::emit_store_zero_to_symbol(a.e, "_rt_tick_tail", 0);
    a.label("unlinked");
    a.load(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_ARGUMENTS);
    a.store(t1, RELEASE_ARGUMENTS);
    a.load_word(t1, t0, NODE_DESCRIPTOR);
    a.store(t1, RELEASE_DESCRIPTOR);
    a.mov(ret, t0);
    owned_bytes::emit_release_safe_result(a.e);
    emit_release_owners(&mut a, RELEASE_CLEANUP, RELEASE_ARGUMENTS, RELEASE_DESCRIPTOR);
    a.jmp("next");
    a.label("done");
    for symbol in TICK_WORDS {
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    RELEASE_CLEANUP.finish(a.e);
    a.bri(Cond::Eq, ret, 0, "released");
    a.note("-- an escaping destructor propagates once every entry is released --");
    abi::emit_frame_restore(a.e, RELEASE_FRAME);
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("released");
    abi::emit_frame_restore(a.e, RELEASE_FRAME);
    abi::emit_return(a.e);
}
/// The data words of the queue, each eight bytes.
pub const SHUTDOWN_WORDS: [&str; 4] = [
    "_rt_shutdown_head",
    "_rt_shutdown_tail",
    "_rt_shutdown_running",
    "_rt_shutdown_hook",
];


const SHUTDOWN_RELEASE_FRAME: usize = 32;

/// Emits `__rt_shutdown_release`, which drops every queued callback without calling it and
/// rearms the queue. `--web` uses it between requests.
pub fn emit_shutdown_release(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_release ---");
    emitter.label_global("__rt_shutdown_release");
    abi::emit_frame_prologue(emitter, SHUTDOWN_RELEASE_FRAME);
    let mut a = Asm::new(emitter, "__rt_shutdown_release");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    a.label("next");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_shutdown_head", 0);
    a.bri(Cond::Eq, t0, 0, "done");
    a.note("-- the node stays in the frame: a symbol store may borrow a temporary as scratch --");
    a.store(t0, RELEASE_NODE);
    a.load_word(t1, t0, NODE_NEXT);
    abi::emit_store_reg_to_symbol(a.e, t1, "_rt_shutdown_head", 0);
    a.load(t0, RELEASE_NODE);
    a.load_word(ret, t0, NODE_ARGUMENTS);
    a.call("__rt_decref_mixed");
    a.load(t0, RELEASE_NODE);
    a.load_word(ret, t0, NODE_DESCRIPTOR);
    a.call("__rt_callable_descriptor_release");
    a.load(ret, RELEASE_NODE);
    owned_bytes::emit_release_safe(a.e, ret);
    a.jmp("next");
    a.label("done");
    for symbol in SHUTDOWN_WORDS {
        if symbol != "_rt_shutdown_hook" {
            abi::emit_store_zero_to_symbol(a.e, symbol, 0);
        }
    }
    abi::emit_frame_restore(a.e, SHUTDOWN_RELEASE_FRAME);
    abi::emit_return(a.e);
}

const RUN_DESCRIPTOR: usize = 16;
const RUN_ARGUMENTS: usize = 24;
const RUN_SCOPE: usize = 32;
pub const RUN_NODE: usize = 40;

/// Unlinks and frees a queue node, transferring its three payload words to the invocation.
pub fn pop_shutdown(a: &mut Asm<'_, impl Emitter>) {
    let [t0, t1, ..] = a.t;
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
    owned_bytes::emit_release_safe(a.e, block);
    let (descriptor, arguments, scope) = (a.arg(0), a.arg(1), a.arg(2));
    a.load(descriptor, RUN_DESCRIPTOR);
    a.load(arguments, RUN_ARGUMENTS);
    a.load(scope, RUN_SCOPE);
}
