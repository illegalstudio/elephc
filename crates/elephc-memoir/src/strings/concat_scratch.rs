//! Purpose:
//! Emits the shared `__rt_concat_reserve`, `__rt_concat_publish`, and `__rt_alloc_overflow`
//! runtime helpers that bound every append into the heap-sized `_concat_buf` result arena.
//! Runtime string/IO producers reserve their exact result size here instead of writing past
//! the scratch end into the adjacent BSS globals.
//!
//! Called from:
//! - `elephc::codegen_support::runtime::emitters::emit_runtime()` via `elephc::codegen_support::runtime::strings`.
//!
//! Key details:
//! - `__rt_concat_reserve` returns scratch storage when the request still fits inside
//!   `_concat_buf`, and an owned heap block (kind word 1 stamped at `[ptr-8]`) otherwise.
//!   It never advances `_concat_off`; the caller publishes the *written* length afterwards.
//! - `__rt_concat_grow` marks its in-progress result with `CONCAT_TEMP_HEAP_KIND`, allowing
//!   `__rt_str_persist` to take over the buffer without allocating a leaking duplicate.
//! - `__rt_concat_publish` derives the storage class from the pointer itself: only pointers
//!   inside `[_concat_buf, _concat_buf + capacity)` move `_concat_off`, so heap-backed results
//!   leave the shared scratch offset untouched with no extra flag register.
//! - Requests larger than the reserved arena (`_heap_max`), including the wrapped or negative
//!   sizes produced by an overflowing size computation, reach
//!   `__rt_alloc_overflow`; an active cdylib boundary recovers with allocation
//!   status, while executables retain PHP's fatal behavior.
//! - `__rt_alloc_overflow` is a `.globl` fatal trampoline: callers must reach it with an
//!   UNCONDITIONAL branch from a local label so macOS atom splitting can never put a
//!   conditional branch out of range.

use crate::abi;
use crate::Emitter;
use crate::Arch;
use crate::diagnostics::{ALLOC_OVERFLOW_MSG, CONCAT_OVERFLOW_MSG};

/// Marks only the heap fallback from concat reservation for later string adoption.
/// The x86 scratch array holds the arena base, reservation offset and capacity registers.
/// The pointer in the integer result register is preserved.
pub fn emit_mark_reserved_result_temporary(
    emitter: &mut impl Emitter, ready: &str, x86_scratch: [&str; 3],
) {
    match emitter.arch() {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", "_concat_buf");
            emitter.instruction("sub x10, x0, x9");                             // classify the reservation by unsigned offset
            abi::emit_load_int_immediate(emitter, "x11", emitter.concat_capacity() as i64);
            emitter.instruction("cmp x10, x11");                                // scratch storage carries no heap header
            emitter.instruction(&format!("b.lo {ready}"));                      // leave scratch storage untouched
            crate::heap_kind::emit_store_kind(emitter, "x0", crate::layout::CONCAT_TEMP_KIND, "x9"); // allow persistence to adopt the heap reservation
        }
        Arch::X86_64 => {
            let [base, offset, capacity] = x86_scratch;
            abi::emit_symbol_address(emitter, base, "_concat_buf");
            emitter.instruction(&format!("mov {offset}, rax"));                 // preserve the output pointer
            emitter.instruction(&format!("sub {offset}, {base}"));              // compute the unsigned candidate offset
            abi::emit_load_int_immediate(emitter, capacity, emitter.concat_capacity() as i64);
            emitter.instruction(&format!("cmp {offset}, {capacity}"));          // scratch storage carries no heap header
            emitter.instruction(&format!("jb {ready}"));                        // leave scratch storage untouched
            crate::heap_kind::emit_store_kind(emitter, "rax", crate::layout::CONCAT_TEMP_KIND, base); // mark the heap reservation with the complete kind word
        }
    }
    emitter.label(ready);
}

/// Bytes a float formatter may write at its destination: `snprintf`'s 48-byte cap plus headroom.
pub(crate) const FLOAT_WINDOW_BYTES: usize = 64;

/// Number of `FLOAT_WINDOW_BYTES` slots in `_float_spill_ring`; a power of two so the cursor wraps
/// with a mask.
pub const FLOAT_SPILL_SLOTS: usize = 4;

/// Keeps runtime helper bounds and the capacity read by nested host boundaries identical.
pub fn scratch_capacity(heap_size: usize) -> usize {
    // x86_64 helper comparisons need a signed 32-bit immediate; larger results use the heap.
    heap_size.clamp(crate::memory::MIN_HEAP_BYTES, crate::memory::MAX_HEAP_BYTES)
}

/// Emits `__rt_concat_reserve`, `__rt_concat_publish`, `__rt_concat_grow`, and
/// `__rt_alloc_overflow`.
///
/// These helpers form the bounds-checked allocation front end for every runtime
/// producer that used to append blindly at `_concat_buf + _concat_off`.
///
/// # `__rt_concat_reserve`
/// - Input: `x0` (AArch64) / `rax` (x86_64) = required payload bytes, interpreted as unsigned.
/// - Output: `x0` / `rax` = destination pointer with room for at least that many bytes.
/// - Clobbers every caller-saved register: callers must spill their live state first.
/// - Requests beyond the arena use the overflow path. With a smaller runtime ceiling,
///   heap and scratch live bytes must fit `_heap_limit` before scratch is returned.
///
/// # `__rt_concat_publish`
/// - Input/output: `x1`/`x2` (AArch64) or `rax`/`rdx` (x86_64) = result pointer and length,
///   both preserved so the helper can be dropped straight into a string-returning epilogue.
/// - Advances `_concat_off` only for scratch-backed results; heap-backed results are a no-op.
///
/// # `__rt_concat_grow`
/// - Input: `x0`/`rax` = current buffer, `x1`/`rdi` = bytes to preserve, `x2`/`rsi` = new capacity.
/// - Output: `x0`/`rax` = transient heap string holding the preserved prefix; `__rt_str_persist`
///   can adopt it.
/// - Releases the superseded buffer through `__rt_heap_free_safe` (a no-op for scratch).
///
/// # `__rt_alloc_overflow`
/// - Recovers through an active cdylib boundary, otherwise writes PHP's
///   allocation-overflow fatal message and exits with status 1.
pub fn emit_concat_scratch(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emit_concat_scratch_linux_x86_64(emitter);
        emit_concat_headroom_linux_x86_64(emitter);
        emit_preg_cb_ensure_x86_64(emitter);
        return;
    }

    emit_concat_reserve_aarch64(emitter);
    emit_concat_publish_aarch64(emitter);
    emit_float_window_aarch64(emitter);
    emit_concat_grow_aarch64(emitter);
    emit_alloc_overflow_aarch64(emitter);
    emit_concat_headroom_aarch64(emitter);
    emit_preg_cb_ensure_aarch64(emitter);
}

/// Emits the AArch64 `__rt_concat_reserve` helper.
///
/// Picks scratch storage while `_concat_off + required` still fits the 64 KiB buffer and
/// falls back to an owned heap allocation otherwise. `_concat_off` is deliberately left
/// unchanged so a caller that writes fewer bytes than it reserved does not waste scratch.
fn emit_concat_reserve_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: concat_reserve ---");
    emitter.label_global("__rt_concat_reserve");

    // -- reject requests the allocator could never satisfy, including wrapped sizes --
    abi::emit_symbol_address(emitter, "x9", "_heap_max");
    emitter.instruction("ldr x9, [x9]");                                        // load the configured heap capacity as the upper bound for any single result
    emitter.instruction("cmp x0, x9");                                          // is the requested byte count impossible to satisfy (unsigned, so wrapped sizes are huge)?
    emitter.instruction("b.hi __rt_concat_reserve_too_large");                  // report a PHP-style allocation overflow instead of writing past any buffer

    // -- prefer the shared scratch buffer while the result still fits --
    abi::emit_symbol_address(emitter, "x10", "_concat_off");
    emitter.instruction("ldr x11, [x10]");                                      // load the current concat scratch write offset
    emitter.instruction("add x12, x11, x0");                                    // compute the scratch tail this request would reach
    crate::abi::emit_load_int_immediate(emitter, "x13", emitter.concat_capacity() as i64); // load the concat scratch capacity in bytes
    emitter.instruction("cmp x12, x13");                                        // does the reservation still fit inside the shared scratch buffer?
    emitter.instruction("b.hi __rt_concat_reserve_heap");                       // use the owned heap fallback when the scratch buffer would overflow
    // -- when a lower runtime ceiling is active, charge heap + scratch + request --
    abi::emit_symbol_address(emitter, "x9", "_heap_limit");
    emitter.instruction("ldr x9, [x9]");                                        // load the runtime memory ceiling
    abi::emit_symbol_address(emitter, "x10", "_heap_max");
    emitter.instruction("ldr x10, [x10]");                                      // load the reserved arena capacity
    emitter.instruction("cmp x9, x10");                                         // is a separate memory ceiling active?
    emitter.instruction("b.eq __rt_concat_reserve_budget_checked");             // no - the arena-sized scratch has its own capacity check
    abi::emit_symbol_address(emitter, "x10", "_gc_live");
    emitter.instruction("ldr x10, [x10]");                                      // load the live heap bytes
    emitter.instruction("add x10, x10, x11");                                   // combine live heap and scratch storage
    emitter.instruction("add x10, x10, x0");                                    // add the requested scratch result
    emitter.instruction("cmp x10, x9");                                         // does the combined live total fit the ceiling?
    emitter.instruction("b.hi __rt_concat_reserve_budget_failed");              // no - report PHP's Allowed-memory fatal
    emitter.label("__rt_concat_reserve_budget_checked");
    abi::emit_symbol_address(emitter, "x14", "_concat_buf");
    emitter.instruction("add x0, x14, x11");                                    // return the scratch destination pointer at the current write offset
    emitter.instruction("ret");                                                 // return the scratch-backed reservation to the caller

    // -- heap fallback: oversized results get their own owned string allocation --
    emitter.label("__rt_concat_reserve_heap");
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // preserve the frame pointer and return address across the allocator call
    emitter.instruction("mov x29, sp");                                         // establish the reservation helper frame pointer
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::STRING_KIND); // allocate and classify owned result storage
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the frame pointer and return address after the allocator call
    emitter.instruction("ret");                                                 // return the heap-backed reservation to the caller

    // -- live budget exceeded: use the shared Allowed-memory fatal through a local trampoline --
    emitter.label("__rt_concat_reserve_budget_failed");
    emitter.instruction("b __rt_heap_allocation_failed");                       // unconditional cross-atom branch keeps macOS atom splitting safe

    // -- impossible request: report PHP's allocation-overflow fatal error --
    emitter.label("__rt_concat_reserve_too_large");
    emitter.instruction("b __rt_alloc_overflow");                               // unconditional branch keeps the fatal trampoline cross-atom safe
}

/// Reserves the byte count in the native integer register without advancing the scratch cursor.
pub fn emit_reserve(emitter: &mut impl Emitter) {
    emitter.emit_call_label("__rt_concat_reserve");
}

/// Publishes the written length in the native result pair, preserving scratch or heap ownership.
pub fn emit_publish_reservation(emitter: &mut impl Emitter) {
    emitter.emit_call_label("__rt_concat_publish");
}

/// Publishes the native result pair and returns directly to the producer's caller.
pub fn emit_tail_publish_reservation(emitter: &mut impl Emitter) {
    emitter.emit_jump("__rt_concat_publish");
}

/// Publishes a reservation's written byte count and transfers the string into independent storage.
pub fn emit_publish_owned_reservation(emitter: &mut impl Emitter) {
    abi::emit_call_label(emitter, "__rt_concat_publish");
    abi::emit_call_label(emitter, "__rt_str_persist");
}

/// Abandons a reservation while returning its already measured byte count.
/// The native string pair holds the base and count. The caller supplies one spill below FP.
pub fn emit_abandon_counted_reservation(emitter: &mut impl Emitter, spill: crate::FrameOffset) {
    let spill = spill.bytes();
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("str x2, [x29, #-{spill}]"));              // retain the measured count across retirement
        emitter.instruction("mov x0, x1");                                      // retire the original base
        emit_abandon_reservation(emitter);
        emitter.instruction(&format!("ldr x0, [x29, #-{spill}]"));              // return the count in the native integer register
    } else {
        emitter.instruction(&format!("mov QWORD PTR [rbp - {spill}], rdx"));    // retain the measured count across retirement
        emit_abandon_reservation(emitter);
        emitter.instruction(&format!("mov rdx, QWORD PTR [rbp - {spill}]"));    // recover the count after the release
        emitter.instruction("mov rax, rdx");                                    // return the count in the native integer register
    }
}

/// Publishes a completed window, persists the result, and retires the original reservation.
/// The current string result supplies the initialized length and the frame retains both owners.
pub fn emit_finish_owned(emitter: &mut impl Emitter, reservation: usize, result: usize) {
    let length = result + 8;
    // -- preserve the owned result while retiring the original reservation --
    emit_publish_owned_reservation(emitter);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("str x1, [sp, #{result}]"));           // save the owned pointer across release
            emitter.instruction(&format!("str x2, [sp, #{length}]"));           // save the returned length
            emitter.instruction(&format!("ldr x0, [sp, #{reservation}]"));      // load the original reservation
            emitter.instruction("bl __rt_heap_free_safe");                      // release only a heap-backed reservation
            emitter.instruction(&format!("ldr x1, [sp, #{result}]"));           // return the independent string owner
            emitter.instruction(&format!("ldr x2, [sp, #{length}]"));           // restore its byte length
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov QWORD PTR [rbp - {result}], rax")); // save the owned pointer across release
            emitter.instruction(&format!("mov QWORD PTR [rbp - {length}], rdx")); // save the returned length
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {reservation}]")); // load the original reservation
            emitter.instruction("call __rt_heap_free_safe");                    // release only a heap-backed reservation
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {result}]")); // return the independent string owner
            emitter.instruction(&format!("mov rdx, QWORD PTR [rbp - {length}]")); // restore its byte length
        }
    }
}

/// Appends a staged suffix to the current concat and transfers the final pair out of scratch.
pub fn emit_persist_concat_suffix(
    emitter: &mut impl Emitter, intermediate: usize, suffix: usize, result: usize,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("str x1, [sp, #{intermediate}]"));     // preserve the first concat allocation
            emitter.instruction(&format!("ldp x3, x4, [sp, #{suffix}]"));       // load the suffix pointer and length
            emitter.instruction("bl __rt_concat");                             // append the suffix
            emitter.instruction("bl __rt_str_persist");                        // normalize the final concat to an owner
            emitter.instruction(&format!("stp x1, x2, [sp, #{result}]"));       // stage the finished pair across cleanup
            emitter.instruction(&format!("ldr x0, [sp, #{intermediate}]"));     // reload the original intermediate allocation
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov QWORD PTR [rbp - {intermediate}], rax")); // preserve the first concat allocation
            emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {suffix}]")); // load the suffix pointer
            emitter.instruction(&format!("mov rsi, QWORD PTR [rbp - {}]", suffix + 8)); // load the suffix byte length
            emitter.instruction("call __rt_concat");                          // append the suffix
            emitter.instruction("call __rt_str_persist");                      // normalize the final concat to an owner
            emitter.instruction(&format!("mov QWORD PTR [rbp - {result}], rax")); // stage the finished pointer across cleanup
            emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rdx", result + 8)); // stage the finished byte length
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {intermediate}]")); // reload the original allocation
        }
    }
    emitter.emit_call_label("__rt_heap_free");
}

/// Boxes the current byte-string result and retires its original concat reservation.
///
/// `reservation` and `boxed_result` are SP-relative byte offsets on AArch64 and
/// positive RBP-relative distances on x86_64. The boxed owner survives cleanup
/// in the native integer result register.
pub fn emit_box_string_and_retire(
    emitter: &mut impl Emitter,
    reservation: usize,
    boxed_result: usize,
) {
    abi::emit_call_label(emitter, "__rt_concat_publish");
    match emitter.arch() {
        Arch::AArch64 => {
            crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::STRING); // the string tag identifies a byte string
            abi::emit_call_label(emitter, "__rt_mixed_from_value");
            emitter.instruction(&format!("str x0, [sp, #{boxed_result}]"));     // preserve the independent boxed result
            emitter.instruction(&format!("ldr x0, [sp, #{reservation}]"));      // detach the original concat reservation
            abi::emit_call_label(emitter, "__rt_heap_free_safe");
            emitter.instruction(&format!("ldr x0, [sp, #{boxed_result}]"));     // restore the fresh boxed string owner
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");                                // pass the new string as the low payload word
            emitter.instruction("mov rsi, rdx");                                // pass the new string length as the high payload word
            crate::emit_load_value_tag(emitter, "rax", crate::ValueTag::STRING); // the string tag identifies a byte string
            abi::emit_call_label(emitter, "__rt_mixed_from_value");
            emitter.instruction(&format!("mov QWORD PTR [rbp - {boxed_result}], rax")); // preserve the independent boxed result
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {reservation}]")); // detach the original concat reservation
            abi::emit_call_label(emitter, "__rt_heap_free_safe");
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {boxed_result}]")); // restore the fresh boxed string owner
        }
    }
}

/// Emits the AArch64 `__rt_concat_publish` helper.
///
/// Classifies the result by address instead of by a caller-supplied flag: only a pointer
/// inside `[_concat_buf, _concat_buf + capacity)` advances `_concat_off`. Heap-backed results
/// own their own storage and must not move the shared scratch cursor.
fn emit_concat_publish_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: concat_publish ---");
    emitter.label_global("__rt_concat_publish");

    abi::emit_symbol_address(emitter, "x9", "_concat_buf");
    emitter.instruction("sub x10, x1, x9");                                     // compute the candidate scratch offset of the finished result
    crate::abi::emit_load_int_immediate(emitter, "x11", emitter.concat_capacity() as i64); // load the concat scratch capacity in bytes
    emitter.instruction("cmp x10, x11");                                        // is the result outside the shared scratch window (unsigned, so heap pointers wrap high)?
    emitter.instruction("b.hs __rt_concat_publish_done");                       // heap-backed results leave the shared scratch offset untouched
    emitter.instruction("add x10, x10, x2");                                    // advance the scratch offset past the bytes this result actually wrote
    abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("str x10, [x9]");                                       // publish the updated concat scratch write offset

    emitter.label("__rt_concat_publish_done");
    emitter.instruction("ret");                                                 // return with the result pointer/length pair untouched
}

/// Emits the AArch64 `__rt_float_window` helper.
///
/// Hands a float formatter a `FLOAT_WINDOW_BYTES` destination it may write without a bound check:
/// the scratch tail while that many bytes are still free, otherwise the next slot of
/// `_float_spill_ring`, exactly like `__rt_itoa` does for integers. Writing at `_concat_off`
/// unconditionally ran past the end of `_concat_buf` into the adjacent runtime globals when a float
/// was converted a few dozen bytes before the scratch filled. The formatters publish their length
/// with `__rt_concat_publish`, which advances `_concat_off` only for scratch-backed results.
///
/// - Output: `x0` = window pointer. Clobbers `x9`-`x11` only. Leaf.
fn emit_float_window_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: float_window ---");
    emitter.label_global("__rt_float_window");
    abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // load the current concat scratch write offset
    emitter.instruction(&format!("add x11, x10, #{}", FLOAT_WINDOW_BYTES));     // offset after reserving the formatter window
    abi::emit_load_int_immediate(emitter, "x9", emitter.concat_capacity() as i64); // load the scratch arena capacity
    emitter.instruction("cmp x11, x9");                                         // would the window cross the end of _concat_buf?
    emitter.instruction("b.hi __rt_float_window_spill");                        // a full scratch formats into the spill ring instead
    abi::emit_symbol_address(emitter, "x9", "_concat_buf");
    emitter.instruction("add x0, x9, x10");                                     // the window starts at the scratch write offset
    emitter.instruction("ret");                                                 // return the scratch-backed window
    emitter.label("__rt_float_window_spill");
    abi::emit_symbol_address(emitter, "x9", "_float_spill_index");
    emitter.instruction("ldr x10, [x9]");                                       // load the next spill slot index
    emitter.instruction("add x11, x10, #1");                                    // advance the ring cursor
    emitter.instruction(&format!("and x11, x11, #{}", FLOAT_SPILL_SLOTS - 1));  // wrap the cursor inside the ring
    emitter.instruction("str x11, [x9]");                                       // publish the cursor for the next spill
    abi::emit_symbol_address(emitter, "x9", "_float_spill_ring");
    emitter.instruction("lsl x10, x10, #6");                                    // each spill slot is FLOAT_WINDOW_BYTES (64) bytes
    emitter.instruction("add x0, x9, x10");                                     // the window is the selected ring slot
    emitter.instruction("ret");                                                 // return the spill window; _concat_off stays untouched
}

/// Emits the x86_64 `__rt_float_window` helper.
///
/// Same contract as the AArch64 helper, with the window pointer returned in `r10`. Clobbers
/// `r9` and `r11`. Leaf.
fn emit_float_window_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: float_window ---");
    emitter.label_global("__rt_float_window");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_concat_off", 0);
    emitter.instruction(&format!("lea r11, [r10 + {}]", FLOAT_WINDOW_BYTES));   // offset after reserving the formatter window
    emitter.instruction(&format!("cmp r11, {}", emitter.concat_capacity()));    // would the window cross the end of _concat_buf?
    emitter.instruction("ja __rt_float_window_spill_x86");                      // a full scratch formats into the spill ring instead
    abi::emit_symbol_address(emitter, "r9", "_concat_buf");
    emitter.instruction("add r10, r9");                                         // the window starts at the scratch write offset
    emitter.instruction("ret");                                                 // return the scratch-backed window
    emitter.label("__rt_float_window_spill_x86");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_float_spill_index", 0);
    emitter.instruction("lea r11, [r10 + 1]");                                  // advance the ring cursor
    emitter.instruction(&format!("and r11, {}", FLOAT_SPILL_SLOTS - 1));        // wrap the cursor inside the ring
    abi::emit_store_reg_to_symbol(emitter, "r11", "_float_spill_index", 0);
    emitter.instruction("shl r10, 6");                                          // each spill slot is FLOAT_WINDOW_BYTES (64) bytes
    abi::emit_symbol_address(emitter, "r9", "_float_spill_ring");
    emitter.instruction("add r10, r9");                                         // the window is the selected ring slot
    emitter.instruction("ret");                                                 // return the spill window; _concat_off stays untouched
}

/// Emits the AArch64 `__rt_concat_grow` helper.
///
/// Moves an in-progress reservation into a larger owned heap block, preserving the bytes
/// written so far. Incremental producers (`stream_get_contents`) call it when the next chunk
/// no longer fits the current reservation. The old block is released through
/// `__rt_heap_free_safe`, which skips concat-scratch and other non-heap pointers.
///
/// - Input: `x0` = current buffer, `x1` = bytes to preserve, `x2` = new capacity.
/// - Output: `x0` = new buffer.
/// - Clobbers every caller-saved register.
fn emit_concat_grow_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: concat_grow ---");
    emitter.label_global("__rt_concat_grow");

    emitter.instruction("sub sp, sp, #48");                                     // allocate spill space for the old buffer, preserved length, and new buffer
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the grow helper frame pointer
    emitter.instruction("stp x0, x1, [sp]");                                    // save the current buffer and the number of bytes to preserve

    // -- allocate the larger owned block and stamp it as an elephc string --
    emitter.instruction("mov x0, x2");                                          // pass the requested new capacity to the reservation front end
    abi::emit_symbol_address(emitter, "x9", "_heap_max");
    emitter.instruction("ldr x9, [x9]");                                        // load the configured heap capacity as the upper bound for any single result
    emitter.instruction("cmp x0, x9");                                          // is the grown capacity impossible to satisfy?
    emitter.instruction("b.hi __rt_concat_grow_too_large");                     // report a PHP-style allocation overflow instead of writing past any buffer
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::CONCAT_TEMP_KIND); // allocate and classify the transient accumulation buffer
    emitter.instruction("str x0, [sp, #16]");                                   // save the grown buffer for the return value

    // -- copy the bytes written so far into the grown buffer --
    emitter.instruction("ldp x10, x11, [sp]");                                  // reload the old buffer pointer and the preserved byte count
    emitter.instruction("mov x12, #0");                                         // byte-copy index
    emitter.label("__rt_concat_grow_copy");
    emitter.instruction("cmp x12, x11");                                        // have all preserved bytes been copied into the grown buffer?
    emitter.instruction("b.hs __rt_concat_grow_copy_done");                     // leave the copy loop once the preserved prefix is duplicated
    emitter.instruction("ldrb w13, [x10, x12]");                                // load the next preserved byte from the old buffer
    emitter.instruction("strb w13, [x0, x12]");                                 // store it at the same offset inside the grown buffer
    emitter.instruction("add x12, x12, #1");                                    // advance the copy index
    emitter.instruction("b __rt_concat_grow_copy");                             // copy the next preserved byte
    emitter.label("__rt_concat_grow_copy_done");

    // -- release the old block when it was heap-backed; scratch pointers are skipped --
    emitter.instruction("ldr x0, [sp]");                                        // reload the old buffer pointer for release
    emitter.instruction("bl __rt_heap_free_safe");                              // free the superseded owned block, ignoring concat-scratch pointers
    emitter.instruction("ldr x0, [sp, #16]");                                   // return the grown buffer pointer
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the grow helper frame
    emitter.instruction("ret");                                                 // return the grown accumulation buffer

    // -- impossible capacity: report PHP's allocation-overflow fatal error --
    emitter.label("__rt_concat_grow_too_large");
    emitter.instruction("b __rt_alloc_overflow");                               // unconditional branch keeps the fatal trampoline cross-atom safe
}

/// Emits the AArch64 `__rt_alloc_overflow` fatal trampoline.
///
/// Mirrors PHP's "Possible integer overflow in memory allocation" fatal: it writes the
/// diagnostic to stderr and exits with a non-zero status rather than faulting.
fn emit_alloc_overflow_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: alloc_overflow (fatal) ---");
    emitter.label_global("__rt_alloc_overflow");

    emit_cdylib_allocation_escape(emitter, "__rt_alloc_overflow_fatal");

    emitter.instruction("mov x0, #2");                                          // fd = stderr for the allocation-overflow diagnostic
    abi::emit_symbol_address(emitter, "x1", "_alloc_overflow_msg");
    emitter.instruction(&format!("mov x2, #{}", ALLOC_OVERFLOW_MSG.len()));     // pass the exact allocation-overflow diagnostic byte count
    emitter.syscall(4);
    emitter.instruction("mov x0, #1");                                          // exit code 1 for the allocation-overflow abort path
    emitter.syscall(1);
}

/// Emits the Linux x86_64 variants of the concat scratch reservation helpers.
///
/// Same contract as the AArch64 path with System V registers: `rax` carries the requested
/// size into `__rt_concat_reserve` and the destination pointer out, while
/// `__rt_concat_publish` takes and preserves the `rax`/`rdx` string result pair.
fn emit_concat_scratch_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: concat_reserve ---");
    emitter.label_global("__rt_concat_reserve");

    // -- reject requests the allocator could never satisfy, including wrapped sizes --
    abi::emit_symbol_address(emitter, "r8", "_heap_max");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // load the configured heap capacity as the upper bound for any single result
    emitter.instruction("cmp rax, r8");                                         // is the requested byte count impossible to satisfy (unsigned, so wrapped sizes are huge)?
    emitter.instruction("ja __rt_concat_reserve_too_large_x86");                // report a PHP-style allocation overflow instead of writing past any buffer

    // -- prefer the shared scratch buffer while the result still fits --
    abi::emit_symbol_address(emitter, "r9", "_concat_off");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // load the current concat scratch write offset
    emitter.instruction("mov r10, r9");                                         // copy the write offset before deriving the tail this request would reach
    emitter.instruction("add r10, rax");                                        // compute the scratch tail this request would reach
    crate::abi::emit_load_int_immediate(emitter, "r8", emitter.concat_capacity() as i64); // load the shared scratch capacity
    emitter.instruction("cmp r10, r8");                                         // does the reservation still fit inside the shared scratch buffer?
    emitter.instruction("ja __rt_concat_reserve_heap_x86");                     // use the owned heap fallback when the scratch buffer would overflow
    // -- when a lower runtime ceiling is active, charge heap + scratch + request --
    abi::emit_symbol_address(emitter, "r8", "_heap_limit");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // load the runtime memory ceiling
    abi::emit_symbol_address(emitter, "r10", "_heap_max");
    emitter.instruction("cmp r8, QWORD PTR [r10]");                             // is a separate memory ceiling active?
    emitter.instruction("je __rt_concat_reserve_budget_checked_x86");           // no - the arena-sized scratch has its own capacity check
    abi::emit_symbol_address(emitter, "r10", "_gc_live");
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the live heap bytes
    emitter.instruction("add r10, r9");                                         // combine live heap and scratch storage
    emitter.instruction("add r10, rax");                                        // add the requested scratch result
    emitter.instruction("cmp r10, r8");                                         // does the combined live total fit the ceiling?
    emitter.instruction("ja __rt_concat_reserve_budget_failed_x86");            // no - report PHP's Allowed-memory fatal
    emitter.label("__rt_concat_reserve_budget_checked_x86");
    abi::emit_symbol_address(emitter, "r11", "_concat_buf");
    emitter.instruction("lea rax, [r11 + r9]");                                 // return the scratch destination pointer at the current write offset
    emitter.instruction("ret");                                                 // return the scratch-backed reservation to the caller

    // -- heap fallback: oversized results get their own owned string allocation --
    emitter.label("__rt_concat_reserve_heap_x86");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer and realign the stack for the allocator call
    emitter.instruction("mov rbp, rsp");                                        // establish the reservation helper frame pointer
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::STRING_KIND); // allocate and classify owned result storage
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the allocator call
    emitter.instruction("ret");                                                 // return the heap-backed reservation to the caller

    // -- live budget exceeded: use the shared Allowed-memory fatal through a local trampoline --
    emitter.label("__rt_concat_reserve_budget_failed_x86");
    emitter.instruction("jmp __rt_heap_allocation_failed");                     // unconditional cross-atom branch keeps the shared fatal reachable

    // -- impossible request: report PHP's allocation-overflow fatal error --
    emitter.label("__rt_concat_reserve_too_large_x86");
    emitter.instruction("jmp __rt_alloc_overflow");                             // unconditional branch keeps the fatal trampoline reachable from every caller

    emitter.blank();
    emitter.comment("--- runtime: concat_publish ---");
    emitter.label_global("__rt_concat_publish");

    abi::emit_symbol_address(emitter, "r8", "_concat_buf");
    emitter.instruction("mov r9, rax");                                         // copy the result pointer before deriving its candidate scratch offset
    emitter.instruction("sub r9, r8");                                          // compute the candidate scratch offset of the finished result
    crate::abi::emit_load_int_immediate(emitter, "r8", emitter.concat_capacity() as i64); // load the shared scratch capacity
    emitter.instruction("cmp r9, r8");                                          // is the result outside the shared scratch window (unsigned, so heap pointers wrap high)?
    emitter.instruction("jae __rt_concat_publish_done_x86");                    // heap-backed results leave the shared scratch offset untouched
    emitter.instruction("add r9, rdx");                                         // advance the scratch offset past the bytes this result actually wrote
    abi::emit_symbol_address(emitter, "r8", "_concat_off");
    emitter.instruction("mov QWORD PTR [r8], r9");                              // publish the updated concat scratch write offset

    emitter.label("__rt_concat_publish_done_x86");
    emitter.instruction("ret");                                                 // return with the result pointer/length pair untouched

    emit_float_window_x86_64(emitter);

    emitter.blank();
    emitter.comment("--- runtime: concat_grow ---");
    emitter.label_global("__rt_concat_grow");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer across the allocator and release calls
    emitter.instruction("mov rbp, rsp");                                        // establish the grow helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve aligned spill slots for the old buffer, preserved length, and grown buffer
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the current buffer pointer across the allocator call
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // save the number of bytes to preserve across the allocator call

    // -- allocate the larger owned block and stamp it as an elephc string --
    emitter.instruction("mov rax, rsi");                                        // pass the requested new capacity to the allocator
    abi::emit_symbol_address(emitter, "r8", "_heap_max");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // load the configured heap capacity as the upper bound for any single result
    emitter.instruction("cmp rax, r8");                                         // is the grown capacity impossible to satisfy?
    emitter.instruction("ja __rt_concat_grow_too_large_x86");                   // report a PHP-style allocation overflow instead of writing past any buffer
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::CONCAT_TEMP_KIND); // allocate and classify the transient accumulation buffer
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the grown buffer for the return value

    // -- copy the bytes written so far into the grown buffer --
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the old buffer pointer for the preserved-prefix copy
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the preserved byte count for the copy loop
    emitter.instruction("xor rcx, rcx");                                        // byte-copy index
    emitter.label("__rt_concat_grow_copy_x86");
    emitter.instruction("cmp rcx, r11");                                        // have all preserved bytes been copied into the grown buffer?
    emitter.instruction("jae __rt_concat_grow_copy_done_x86");                  // leave the copy loop once the preserved prefix is duplicated
    emitter.instruction("mov r9b, BYTE PTR [r10 + rcx]");                       // load the next preserved byte from the old buffer
    emitter.instruction("mov BYTE PTR [rax + rcx], r9b");                       // store it at the same offset inside the grown buffer
    emitter.instruction("inc rcx");                                             // advance the copy index
    emitter.instruction("jmp __rt_concat_grow_copy_x86");                       // copy the next preserved byte
    emitter.label("__rt_concat_grow_copy_done_x86");

    // -- release the old block when it was heap-backed; scratch pointers are skipped --
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the old buffer pointer for release
    emitter.instruction("call __rt_heap_free_safe");                            // free the superseded owned block, ignoring concat-scratch pointers
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the grown buffer pointer
    emitter.instruction("add rsp, 32");                                         // release the grow helper spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the grown accumulation buffer

    // -- impossible capacity: report PHP's allocation-overflow fatal error --
    emitter.label("__rt_concat_grow_too_large_x86");
    emitter.instruction("jmp __rt_alloc_overflow");                             // unconditional branch keeps the fatal trampoline reachable from every caller

    emitter.blank();
    emitter.comment("--- runtime: alloc_overflow (fatal) ---");
    emitter.label_global("__rt_alloc_overflow");

    emit_cdylib_allocation_escape(emitter, "__rt_alloc_overflow_fatal");

    emitter.instruction("mov edi, 2");                                          // fd = stderr for the allocation-overflow diagnostic
    abi::emit_symbol_address(emitter, "rsi", "_alloc_overflow_msg");
    emitter.instruction(&format!("mov edx, {}", ALLOC_OVERFLOW_MSG.len()));     // pass the exact allocation-overflow diagnostic byte count
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // emit the fatal allocation-overflow message before terminating
    emitter.instruction("mov edi, 1");                                          // exit code 1 for the allocation-overflow abort path
    emitter.instruction("mov eax, 60");                                         // Linux x86_64 syscall 60 = exit
    emitter.instruction("syscall");                                             // terminate the process after reporting the impossible allocation
}

/// Emits the AArch64 `__rt_concat_headroom` guard and its fatal overflow exit.
///
/// `__rt_concat_headroom` takes the absolute write pointer in `x0` and the number of bytes
/// the caller is about to write in `x1`. It returns silently while the write stays inside
/// `[_concat_buf, _concat_buf + capacity)` and reaches `__rt_concat_overflow` otherwise. Incremental
/// encoders whose result size is not known up front (`json_encode()`, `serialize()`) call it
/// before every append so an oversized result fails closed instead of overwriting `_concat_off`
/// and the adjacent heap.
fn emit_concat_headroom_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: concat_headroom (guard) ---");
    emitter.label_global("__rt_concat_headroom");
    abi::emit_symbol_address(emitter, "x9", "_concat_buf");
    crate::abi::emit_load_int_immediate(emitter, "x10", emitter.concat_capacity() as i64); // load the scratch capacity
    emitter.instruction("add x9, x9, x10");                                     // compute the one-past-end scratch address
    emitter.instruction("cmp x0, x9");                                          // is the write pointer already outside the arena?
    emitter.instruction("b.hs __rt_concat_headroom_full");                      // fail closed before any byte leaves the buffer
    emitter.instruction("sub x11, x9, x0");                                     // remaining bytes between the cursor and the arena end
    emitter.instruction("cmp x1, x11");                                         // does the pending write still fit?
    emitter.instruction("b.hi __rt_concat_headroom_full");                      // fail closed when the append would cross the end
    emitter.instruction("ret");                                                 // the pending write fits inside the shared scratch arena

    emitter.label("__rt_concat_headroom_full");
    emitter.instruction("b __rt_concat_overflow");                              // unconditional branch keeps the fatal trampoline cross-atom safe

    emitter.blank();
    emitter.comment("--- runtime: concat_overflow (fatal) ---");
    emitter.label_global("__rt_concat_overflow");
    emit_cdylib_allocation_escape(emitter, "__rt_concat_overflow_fatal");
    emitter.instruction("mov x0, #2");                                          // write the capacity diagnostic to stderr
    abi::emit_symbol_address(emitter, "x1", "_concat_overflow_msg");
    emitter.instruction(&format!("mov x2, #{}", CONCAT_OVERFLOW_MSG.len()));    // exact diagnostic byte length
    emitter.syscall(4);
    emitter.instruction("mov x0, #255");                                        // PHP exits with 255 on an uncaught fatal error
    emitter.syscall(1);
}

/// Emits the x86_64 Linux `__rt_concat_headroom` guard and its fatal overflow exit.
///
/// Inputs use the System V registers: `rdi` = absolute write pointer, `rsi` = pending byte
/// count. The contract matches the AArch64 helper.
fn emit_concat_headroom_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: concat_headroom (guard) ---");
    emitter.label_global("__rt_concat_headroom");
    abi::emit_symbol_address(emitter, "r8", "_concat_buf");
    crate::abi::emit_load_int_immediate(emitter, "r9", emitter.concat_capacity() as i64); // load the scratch capacity
    emitter.instruction("add r9, r8");                                          // compute the one-past-end scratch address
    emitter.instruction("cmp rdi, r9");                                         // is the write pointer already outside the arena?
    emitter.instruction("jae __rt_concat_headroom_full_x86");                   // fail closed before any byte leaves the buffer
    emitter.instruction("mov r10, r9");                                         // seed the remaining-capacity computation
    emitter.instruction("sub r10, rdi");                                        // remaining bytes between the cursor and the arena end
    emitter.instruction("cmp rsi, r10");                                        // does the pending write still fit?
    emitter.instruction("ja __rt_concat_headroom_full_x86");                    // fail closed when the append would cross the end
    emitter.instruction("ret");                                                 // the pending write fits inside the shared scratch arena

    emitter.label("__rt_concat_headroom_full_x86");
    emitter.instruction("jmp __rt_concat_overflow");                            // unconditional branch keeps the fatal trampoline reachable

    emitter.blank();
    emitter.comment("--- runtime: concat_overflow (fatal) ---");
    emitter.label_global("__rt_concat_overflow");
    emit_cdylib_allocation_escape(emitter, "__rt_concat_overflow_fatal");
    emitter.instruction("mov edi, 2");                                          // write the capacity diagnostic to stderr
    abi::emit_symbol_address(emitter, "rsi", "_concat_overflow_msg");
    emitter.instruction(&format!("mov edx, {}", CONCAT_OVERFLOW_MSG.len()));    // exact diagnostic byte length
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // emit the fatal capacity diagnostic
    emitter.instruction("mov edi, 255");                                        // PHP exits with 255 on an uncaught fatal error
    emitter.instruction("mov eax, 60");                                         // Linux x86_64 syscall 60 = exit
    emitter.instruction("syscall");                                             // terminate after reporting the oversized result
}

/// Converts an impossible allocation into a recoverable cdylib boundary escape.
fn emit_cdylib_allocation_escape(emitter: &mut impl Emitter, fatal_label: &str) {
    if !emitter.cdylib_boundary() {
        return;
    }
    match emitter.arch() {
        Arch::AArch64 => {
            abi::emit_symbol_address(
                emitter,
                "x9",
                crate::layout::BOUNDARY_ACTIVE,
            );
            emitter.instruction("ldr x9, [x9]");                                // read whether a native recovery boundary is active
            emitter.instruction(&format!("cbz x9, {}", fatal_label));           // retain executable fatal behavior without a boundary
            abi::emit_store_imm_to_symbol(
                emitter,
                crate::layout::BOUNDARY_STATUS,
                0,
                crate::layout::STATUS_ALLOCATION_FAILURE as i64,
            );
            crate::exception_state::ACTIVE_EXCEPTION.emit_clear(emitter);
            emitter.instruction("b __rt_throw_current");                        // unwind to the cdylib handler with allocation status recorded
            emitter.label(fatal_label);
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(
                emitter,
                "r8",
                crate::layout::BOUNDARY_ACTIVE,
            );
            emitter.instruction("mov r8, QWORD PTR [r8]");                      // read whether a native recovery boundary is active
            emitter.instruction("test r8, r8");                                 // distinguish cdylib recovery from executable fatal handling
            emitter.instruction(&format!("jz {}", fatal_label));                // retain executable fatal behavior without a boundary
            abi::emit_store_imm_to_symbol(
                emitter,
                crate::layout::BOUNDARY_STATUS,
                0,
                crate::layout::STATUS_ALLOCATION_FAILURE as i64,
            );
            crate::exception_state::ACTIVE_EXCEPTION.emit_clear(emitter);
            emitter.instruction("jmp __rt_throw_current");                      // unwind to the cdylib handler with allocation status recorded
            emitter.label(fatal_label);
        }
    }
}


/// Emits the AArch64 `__rt_preg_cb_ensure` guard for the callback replacement buffer.
///
/// Inputs: `x0` = address of the base slot, `x1` = address of the write slot,
/// `x2` = address of the capacity slot, `x3` = bytes about to be appended.
/// The helper grows the owned output block through `__rt_concat_grow` when
/// `write - base + needed` exceeds the capacity, then updates the three slots.
/// It preserves every callee-saved register and clobbers only `x0`-`x13`.
fn emit_preg_cb_ensure_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_cb_ensure (grow callback output) ---");
    emitter.label_global("__rt_preg_cb_ensure");
    emitter.instruction("ldr x9, [x0]");                                        // output base
    emitter.instruction("ldr x10, [x1]");                                       // output write cursor
    emitter.instruction("ldr x11, [x2]");                                       // output capacity
    emitter.instruction("sub x12, x10, x9");                                    // bytes already written
    emitter.instruction("add x13, x12, x3");                                    // bytes needed after this append
    emitter.instruction("cmp x13, x11");                                        // does the append still fit?
    emitter.instruction("b.hi __rt_preg_cb_ensure_grow");                       // grow the owned block when it does not
    emitter.instruction("ret");                                                 // the pending append fits the current block

    emitter.label("__rt_preg_cb_ensure_grow");
    emitter.instruction("sub sp, sp, #96");                                     // reserve the grow frame
    emitter.instruction("stp x29, x30, [sp, #80]");                             // preserve the frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the ensure frame pointer
    emitter.instruction("stp x0, x1, [sp]");                                    // save the base and write slot addresses
    emitter.instruction("str x2, [sp, #16]");                                   // save the capacity slot address
    emitter.instruction("stp x12, x13, [sp, #24]");                             // save the used and total byte counts
    emitter.instruction("mov x0, x9");                                          // pass the current base
    emitter.instruction("mov x1, x12");                                         // pass the bytes to preserve
    emitter.instruction("lsl x2, x11, #1");                                     // start with double the current capacity
    emitter.instruction("cmp x2, x13");                                         // is the doubled capacity enough for this append?
    emitter.instruction("csel x2, x13, x2, lo");                                // otherwise grow straight to the required total
    emitter.instruction("str x2, [sp, #40]");                                   // save the new capacity across the grow call
    emitter.instruction("bl __rt_concat_grow");                                 // allocate, copy, and release the old block
    emitter.instruction("mov x9, #1");                                          // callback output is an owned call result, not a concat operand
    emitter.instruction("str x9, [x0, #-8]");                                   // retag the grown block so persistence copies instead of adopting it
    emitter.instruction("mov x9, x0");                                          // new base
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the base slot address
    emitter.instruction("str x9, [x10]");                                       // publish the new base
    emitter.instruction("ldr x11, [sp, #24]");                                  // reload the bytes already written
    emitter.instruction("add x11, x9, x11");                                    // write cursor = new base + used
    emitter.instruction("ldr x12, [sp, #8]");                                   // reload the write slot address
    emitter.instruction("str x11, [x12]");                                      // publish the new write cursor
    emitter.instruction("ldr x13, [sp, #16]");                                  // reload the capacity slot address
    emitter.instruction("ldr x14, [sp, #40]");                                  // reload the new capacity
    emitter.instruction("str x14, [x13]");                                      // publish the new capacity
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore the frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the ensure frame
    emitter.instruction("ret");                                                 // return to the append site
}

/// Emits the x86_64 `__rt_preg_cb_ensure` guard for the callback replacement buffer.
///
/// Inputs: `rdi` = address of the base slot, `rsi` = address of the write slot,
/// `rdx` = address of the capacity slot, `rcx` = bytes about to be appended.
fn emit_preg_cb_ensure_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_cb_ensure (grow callback output) ---");
    emitter.label_global("__rt_preg_cb_ensure");
    emitter.instruction("mov r8, QWORD PTR [rdi]");                             // output base
    emitter.instruction("mov r9, QWORD PTR [rsi]");                             // output write cursor
    emitter.instruction("mov r10, QWORD PTR [rdx]");                            // output capacity
    emitter.instruction("mov r11, r9");                                         // bytes already written
    emitter.instruction("sub r11, r8");                                         // used = write - base
    emitter.instruction("mov rax, r11");                                        // seed the required total
    emitter.instruction("add rax, rcx");                                        // total = used + needed
    emitter.instruction("cmp rax, r10");                                        // does the append still fit?
    emitter.instruction("ja __rt_preg_cb_ensure_grow_x86");                     // grow the owned block when it does not
    emitter.instruction("ret");                                                 // the pending append fits the current block

    emitter.label("__rt_preg_cb_ensure_grow_x86");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the ensure frame base
    emitter.instruction("sub rsp, 64");                                         // reserve the grow frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the base slot address
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the write slot address
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the capacity slot address
    emitter.instruction("mov QWORD PTR [rbp - 32], r11");                       // save the bytes already written
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the required total
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save the current capacity
    emitter.instruction("mov rax, r8");                                         // pass the current base
    emitter.instruction("mov rdi, r11");                                        // pass the bytes to preserve
    emitter.instruction("mov rsi, r10");                                        // start with double the current capacity
    emitter.instruction("shl rsi, 1");                                          // double it
    emitter.instruction("cmp rsi, QWORD PTR [rbp - 40]");                       // is the doubled capacity enough?
    emitter.instruction("jae __rt_preg_cb_ensure_cap_ready_x86");               // keep the doubled capacity when it is
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // otherwise grow straight to the required total
    emitter.label("__rt_preg_cb_ensure_cap_ready_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], rsi");                       // save the new capacity across the grow call
    emitter.instruction("call __rt_concat_grow");                               // allocate, copy, and release the old block
    crate::heap_kind::emit_store_kind(emitter, "rax", crate::layout::STRING_KIND, "r10"); // retag the grown block so persistence copies instead of adopting it
    emitter.instruction("mov r8, rax");                                         // new base
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the base slot address
    emitter.instruction("mov QWORD PTR [r9], r8");                              // publish the new base
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the bytes already written
    emitter.instruction("add r10, r8");                                         // write cursor = new base + used
    emitter.instruction("mov r9, QWORD PTR [rbp - 16]");                        // reload the write slot address
    emitter.instruction("mov QWORD PTR [r9], r10");                             // publish the new write cursor
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the capacity slot address
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the new capacity
    emitter.instruction("mov QWORD PTR [r10], r11");                            // publish the new capacity
    emitter.instruction("add rsp, 64");                                         // release the ensure frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the append site
}

/// Allocates an exact heap-backed result that string persistence may adopt later.
pub fn emit_allocate_transient_string(emitter: &mut impl Emitter) {
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::CONCAT_TEMP_KIND);
}

/// Retires an uncommitted reservation from the native result register.
pub fn emit_abandon_reservation(emitter: &mut impl Emitter) {
    emitter.emit_call_label("__rt_heap_free_safe");
}
