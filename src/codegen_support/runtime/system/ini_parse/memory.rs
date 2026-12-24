//! Purpose:
//! Emits the memory routines of the ini parser: `__rt_ini_alloc`, the bump allocator of its
//! strings, and `__rt_ini_release`, which frees everything a parse context owns.
//!
//! Called from:
//! - The scanner and the semantic actions, for the strings they build.
//! - `__rt_parse_ini_core` and its unwind callback (`super`), when a parse ends or a throw
//!   leaves it.
//!
//! Key details:
//! - The strings of a parse live in an arena of heap chunks linked through their first word:
//!   php-src allocates and frees each `zval` string, but nothing outside the parse keeps one,
//!   so they are released together. A value stored in the result is persisted first.
//! - Allocations are rounded up to 8 bytes and never answer a null pointer, even for an empty
//!   string.
//! - A browscap parse (`C_BROWSCAP`) takes its working memory (the context, the input copy, the
//!   stacks and the arena) from `malloc`, as php-src's persistent startup parse does: no heap
//!   size or `memory_limit` bounds the file, and a library's startup cannot reach a heap fatal.
//!   `allocate` and `free` pick the allocator from that word.

use super::layout::*;
use super::ops::{self, CTX};
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::system::browscap::ALLOC as PERSISTENT_ALLOC;
use crate::codegen_support::{abi, emit::Emitter};

/// The arena allocator's symbol.
pub(super) const ALLOC: &str = "__rt_ini_alloc";
/// The context release's symbol.
pub(super) const RELEASE: &str = "__rt_ini_release";

/// The bytes of a chunk header: the link to the previous chunk, and padding.
const CHUNK_HEADER: u32 = 16;
/// The smallest chunk the arena allocates.
const CHUNK_MIN: i64 = 4096;

// Frame slots of the allocator.
const SIZE: usize = 16;
const CHUNK: usize = 24;
const ALLOC_FRAME: usize = 48;

/// Allocates `size` bytes (in `ret`) of a parse's working memory, answered in `ret`: `malloc`
/// when the word in `persistent` is set (a browscap parse), else the heap.
pub(super) fn allocate(a: &mut Asm<'_>, persistent: &str) {
    let heap = a.fresh("heap_block");
    let done = a.fresh("block_ready");
    a.branch_const(Cond::Eq, persistent, 0, &heap);
    let (ret, size) = (a.ret, a.arg(0));
    a.mov(size, ret);
    a.call(PERSISTENT_ALLOC);
    abi::emit_jump(a.e, &done);
    a.bind(&heap);
    a.call("__rt_heap_alloc");
    a.bind(&done);
}

/// Frees the block in `ret` that `allocate` answered under the same `persistent` word.
pub(super) fn free(a: &mut Asm<'_>, persistent: &str) {
    let heap = a.fresh("heap_release");
    let done = a.fresh("block_released");
    a.branch_const(Cond::Eq, persistent, 0, &heap);
    let (ret, pointer) = (a.ret, a.arg(0));
    a.mov(pointer, ret);
    a.e.bl_c("free");
    abi::emit_jump(a.e, &done);
    a.bind(&heap);
    a.call("__rt_heap_free");
    a.bind(&done);
}

/// Emits both memory routines.
pub(crate) fn emit_ini_memory(emitter: &mut Emitter) {
    emit_alloc(emitter);
    emit_release(emitter);
}

/// Emits `__rt_ini_alloc(ctx, size)`: answers `size` bytes of the arena.
fn emit_alloc(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ini parser arena ---");
    emitter.label_global(ALLOC);
    abi::emit_frame_prologue(emitter, ALLOC_FRAME);
    let mut a = Asm::new(emitter, ALLOC);
    let [t0, t1, t2, t3, ..] = a.t;
    let ret = a.ret;
    let (context, size) = (a.arg(0), a.arg(1));
    a.store(context, CTX);
    a.note("-- round up to a word, keeping at least one, so no answer is a null pointer --");
    a.mov(t0, size);
    a.addi(t0, 8);
    a.li(t1, -8);
    ops::and(&mut a, t0, t1);
    a.store(t0, SIZE);
    ops::ctx_load(&mut a, t1, C_ATOP);
    ops::ctx_load(&mut a, t2, C_AEND);
    a.mov(t3, t1);
    a.add(t3, t0);
    a.br(Cond::Hi, t3, t2, "chunk");
    a.bri(Cond::Eq, t1, 0, "chunk");
    ops::ctx_store(&mut a, t3, C_ATOP, t2);
    a.mov(ret, t1);
    a.jmp("done");

    a.label("chunk");
    a.note("-- a new chunk, large enough for the request, becomes the head of the list --");
    a.mov(ret, t0);
    a.addi(ret, CHUNK_HEADER);
    a.li(t1, CHUNK_MIN);
    a.br(Cond::Hs, ret, t1, "sized");
    a.mov(ret, t1);
    a.label("sized");
    a.store(ret, CHUNK);
    ops::ctx_load(&mut a, t1, C_BROWSCAP);
    allocate(&mut a, t1);
    a.load(t2, CTX);
    a.load_word(t1, t2, C_ARENA);
    a.store_word(t1, ret, 0);
    a.store_word(ret, t2, C_ARENA);
    a.load(t1, CHUNK);
    a.mov(t3, ret);
    a.add(t3, t1);
    a.store_word(t3, t2, C_AEND);
    a.mov(t3, ret);
    a.addi(t3, CHUNK_HEADER);
    a.load(t1, SIZE);
    a.mov(t0, t3);
    a.add(t0, t1);
    a.store_word(t0, t2, C_ATOP);
    a.mov(ret, t3);
    a.label("done");
    abi::emit_frame_restore(a.e, ALLOC_FRAME);
    abi::emit_return(a.e);
}

// Frame slots of the release.
const NEXT: usize = 16;
const RELEASE_FRAME: usize = 32;

/// Emits `__rt_ini_release(ctx)`: frees the arena, the input copy, the stacks, the result
/// hash when the context still owns one, and the context itself.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ini parser release ---");
    emitter.label_global(RELEASE);
    abi::emit_frame_prologue(emitter, RELEASE_FRAME);
    let mut a = Asm::new(emitter, RELEASE);
    let [t0, ..] = a.t;
    let ret = a.ret;
    let context = a.arg(0);
    a.store(context, CTX);
    a.note("-- the arena's chunks --");
    ops::ctx_load(&mut a, t0, C_ARENA);
    a.store(t0, NEXT);
    a.label("chunk");
    a.load(ret, NEXT);
    a.bri(Cond::Eq, ret, 0, "chunks_freed");
    a.load_word(t0, ret, 0);
    a.store(t0, NEXT);
    ops::ctx_load(&mut a, t0, C_BROWSCAP);
    free(&mut a, t0);
    a.jmp("chunk");
    a.label("chunks_freed");
    for word in [C_BUF, C_SSTACK, C_SS, C_VS] {
        let skip = a.fresh("freed");
        ops::ctx_load(&mut a, ret, word);
        a.branch_const(Cond::Eq, ret, 0, &skip);
        ops::ctx_load(&mut a, t0, C_BROWSCAP);
        free(&mut a, t0);
        a.bind(&skip);
    }
    a.note("-- the result, unless the caller took it --");
    ops::ctx_load(&mut a, ret, C_RESULT);
    a.bri(Cond::Eq, ret, 0, "result_released");
    a.call("__rt_decref_hash");
    a.label("result_released");
    a.load(ret, CTX);
    a.load_word(t0, ret, C_BROWSCAP);
    free(&mut a, t0);
    abi::emit_frame_restore(a.e, RELEASE_FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target emits both routines with the heap helpers they rely on.
    #[test]
    fn memory_routines_are_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_ini_memory(&mut emitter);
            let assembly = emitter.output();
            for symbol in [ALLOC, RELEASE, "__rt_heap_alloc", "__rt_heap_free", "__rt_decref_hash"] {
                assert!(assembly.contains(symbol), "{name}: {symbol}");
            }
        }
    }
}
