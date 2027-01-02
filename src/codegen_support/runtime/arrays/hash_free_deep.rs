//! Purpose:
//! Emits the `__rt_hash_free_deep`, `__rt_hash_free_deep_done` runtime helper assembly for hash free deep.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Deep free helpers recursively release owned child storage and must match the heap kind/tag layout exactly.

use crate::codegen_support::runtime::arrays::hash_layout;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Frees a hash table and all owned key/value payloads recursively.
///
/// Recursively releases owned child storage (string keys, nested arrays, objects,
/// boxed mixed cells) through `__rt_decref_any` before freeing the hash table struct itself.
/// Suppresses nested GC runs during the entire deep-free walk via `_gc_release_suppressed`.
/// Skips null pointers and any pointer whose heap kind word does not match the internal marker.
///
/// # Inputs
/// - `x0`: hash table pointer (may be null or a foreign pointer — both are skipped safely)
///
/// # Outputs
/// - `x0`-`x7`: clobbered; `x29`/`x30` restored; stack frame deallocated
///
/// # ABI / invariants
/// - Hash entries are 64 bytes in separately owned storage (occupied flag at +0,
///   key pointer at +8, key_hi at +16, value_tag at +40, value pointer at +24)
/// - Integer keys are inline payloads (key_hi == -1) and carry no heap ownership
/// - Heap-backed values (tags 1/4/5/6/7) are released through `__rt_decref_any`
/// - Tag 11 entries own a managed reference cell and release the same way,
///   so the cell outlives the table whenever an escaped alias still holds a count
/// - `_gc_release_suppressed` is set to 1 before the scan and restored after freeing the struct
/// - Child exceptions are accumulated until every key, value, and the container have been released
pub fn emit_hash_free_deep(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_hash_free_deep_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: hash_free_deep ---");
    emitter.label_global("__rt_hash_free_deep");

    // -- null and heap-range check --
    emitter.instruction("cbz x0, __rt_hash_free_deep_done");                    // skip if null
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("cmp x0, x9");                                          // is table below heap start?
    emitter.instruction("b.lo __rt_hash_free_deep_done");                       // skip non-heap pointers
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_heap_off");
    emitter.instruction("ldr x10, [x10]");                                      // load current heap offset
    emitter.instruction("add x10, x9, x10");                                    // compute current heap end
    emitter.instruction("cmp x0, x10");                                         // is table at or beyond heap end?
    emitter.instruction("b.hs __rt_hash_free_deep_done");                       // skip invalid pointers

    // -- set up stack frame --
    // Stack layout:
    //   [sp, #0]  = hash table pointer
    //   [sp, #8]  = scratch
    //   [sp, #16] = scratch
    //   [sp, #24] = loop index
    //   [sp, #32] = owned pending Throwable
    //   [sp, #40] = enclosing GC suppression
    //   [sp, #48] = saved x29
    //   [sp, #56] = saved x30
    crate::codegen_support::abi::emit_frame_prologue(emitter, 64);
    emitter.instruction("str x0, [sp, #0]");                                    // save hash table pointer
    emitter.instruction("ldr w9, [x0, #-8]");                                  // heap kind word: bit 31 marks an in-progress teardown
    emitter.instruction("orr w9, w9, #0x80000000");
    emitter.instruction("str w9, [x0, #-8]");
    super::deep_cleanup::begin(emitter);
    emitter.instruction(&format!("ldr x9, [x0, #{}]", hash_layout::HEAD_OFFSET)); // begin at the first PHP entry
    emitter.instruction("str x9, [sp, #24]");                                   // save the insertion-order cursor

    // -- release entries in PHP insertion order, preserving the successor across callbacks --
    emitter.label("__rt_hash_free_deep_loop");
    emitter.instruction("ldr x11, [sp, #24]");                                  // reload the current logical slot
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload hash table pointer
    emitter.instruction("ldr x10, [x9, #8]");                                   // load the capacity for a defensive cursor bound
    emitter.instruction("cmp x11, x10");                                        // does the cursor name a valid physical slot?
    emitter.instruction("b.hs __rt_hash_free_deep_struct");                     // stop at -1 or an out-of-range cursor
    emitter.instruction("mov x12, #64");                                        // entry size = 64 bytes with per-entry tags and insertion-order links
    hash_layout::emit_entry_address(emitter, "x13", "x9", "x11");
    emitter.instruction("ldr x14, [x13]");                                      // load occupied flag
    emitter.instruction("cmp x14, #1");                                         // is this slot occupied?
    emitter.instruction("b.ne __rt_hash_free_deep_next");                       // skip empty or tombstone slots

    // -- decref the key string for this entry (integer keys are inline payloads) --
    emitter.instruction("ldr x15, [x13, #16]");                                 // load key_hi to distinguish string keys from integer keys
    emitter.instruction("cmn x15, #1");                                         // check whether this entry stores an inline integer key
    emitter.instruction("b.eq __rt_hash_free_deep_after_key");                  // integer keys have no heap ownership to release
    emitter.instruction("ldr x0, [x13, #8]");                                   // load key pointer
    emitter.instruction("cbz x0, __rt_hash_free_deep_after_key");               // empty string keys store no heap key pointer
    emitter.instruction("str x11, [sp, #24]");                                  // preserve loop index across helper call
    emitter.instruction("ldr w15, [x0, #-12]");                                 // load key refcount from heap header
    emitter.instruction("subs w15, w15, #1");                                   // decrement key refcount
    emitter.instruction("str w15, [x0, #-12]");                                 // store decremented refcount
    emitter.instruction("b.ne __rt_hash_free_deep_key_shared");                 // refcount > 0: key is shared, skip free
    emitter.instruction("bl __rt_heap_free");                                   // refcount = 0: free the key storage
    emitter.label("__rt_hash_free_deep_key_shared");
    emitter.instruction("ldr x11, [sp, #24]");                                  // restore loop index after key handling

    // -- free the entry value based on the runtime value tag --
    emitter.label("__rt_hash_free_deep_after_key");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload hash table pointer after helper call
    emitter.instruction("mov x12, #64");                                        // entry size = 64 bytes with per-entry tags and insertion-order links
    hash_layout::emit_entry_address(emitter, "x13", "x9", "x11");
    emitter.instruction("ldr x14, [x13, #40]");                                 // reload this entry's runtime value_tag
    emitter.instruction("cmp x14, #1");                                         // is the entry value heap-backed at all?
    emitter.instruction("b.eq __rt_hash_free_deep_value_any");                  // strings release through the uniform dispatch helper
    emitter.instruction("cmp x14, #4");                                         // is this a nested indexed array?
    emitter.instruction("b.eq __rt_hash_free_deep_value_any");                  // arrays release through the uniform dispatch helper
    emitter.instruction("cmp x14, #5");                                         // is this a nested associative array?
    emitter.instruction("b.eq __rt_hash_free_deep_value_any");                  // hashes release through the uniform dispatch helper
    emitter.instruction("cmp x14, #6");                                         // is this a nested object / callable?
    emitter.instruction("b.eq __rt_hash_free_deep_value_any");                  // objects release through the uniform dispatch helper
    emitter.instruction("cmp x14, #7");                                         // is this a boxed mixed value?
    emitter.instruction("b.eq __rt_hash_free_deep_value_any");                  // mixed cells release through the uniform dispatch helper
    emitter.instruction("cmp x14, #10");                                        // is this a callable descriptor value?
    emitter.instruction("b.eq __rt_hash_free_deep_value_callable");             // callable descriptors release through the descriptor helper
    emitter.instruction("cmp x14, #11");                                        // is this entry a member of a PHP reference set?
    emitter.instruction("b.eq __rt_hash_free_deep_value_any");                  // managed reference cells release through the uniform dispatch helper
    emitter.instruction("b __rt_hash_free_deep_next");                          // plain scalars need no cleanup

    emitter.label("__rt_hash_free_deep_value_any");
    emitter.instruction("ldr x0, [x13, #24]");                                  // load the heap-backed value pointer from the entry payload
    emitter.instruction("str x11, [sp, #24]");                                  // preserve loop index across helper call
    super::deep_cleanup::invoke(emitter, "__rt_decref_any", "x0");
    emitter.instruction("ldr x11, [sp, #24]");                                  // restore loop index after helper call
    emitter.instruction("b __rt_hash_free_deep_next");                          // continue after releasing the heap-backed hash value

    emitter.label("__rt_hash_free_deep_value_callable");
    emitter.instruction("ldr x0, [x13, #24]");                                  // load the callable descriptor pointer from the entry payload
    emitter.instruction("str x11, [sp, #24]");                                  // preserve loop index across descriptor release
    super::deep_cleanup::invoke(emitter, "__rt_callable_descriptor_release", "x0");
    emitter.instruction("ldr x11, [sp, #24]");                                  // restore loop index after descriptor release

    emitter.label("__rt_hash_free_deep_next");
    // A destructor run by the child release may have appended to this very array
    // (`__rt_hash_set` links the new slot after the old tail and updates this entry's
    // `next`), so re-read the LIVE successor from the entry instead of following the
    // pre-callback snapshot, which would skip the appended element. The entry buffer may
    // also have been reallocated by that append, so recompute the entry address from the
    // stable table header and the saved index.
    emitter.instruction("ldr x11, [sp, #24]");                                  // reload the current slot index
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the stable hash table pointer
    emitter.instruction("ldr x10, [x9, #8]");                                   // load the capacity for the cursor bound
    emitter.instruction("cmp x11, x10");                                        // -1 or past the buffer ends the walk
    emitter.instruction("b.hs __rt_hash_free_deep_struct");                     // never dereference an invalid cursor
    emitter.instruction("mov x12, #64");                                      // entry size
    hash_layout::emit_entry_address(emitter, "x13", "x9", "x11");
    emitter.instruction(&format!("ldr x10, [x13, #{}]", hash_layout::ENTRY_NEXT_OFFSET)); // live successor, possibly linked during the destructor
    emitter.instruction("str x10, [sp, #24]");                                  // save updated loop index
    emitter.instruction("b __rt_hash_free_deep_loop");                          // continue in PHP insertion order

    // -- free the hash table struct itself --
    emitter.label("__rt_hash_free_deep_struct");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload hash table pointer
    emitter.instruction("ldr x0, [x0, #40]");                                   // load the sole-owned raw entry allocation
    emitter.instruction("bl __rt_heap_free");                                   // release entry storage after all nested values
    emitter.instruction("ldr x0, [sp, #0]");                                    // recover the stable hash header for final release
    emitter.instruction("ldr w9, [x0, #-8]");                                  // clear the teardown marker before releasing the header
    emitter.instruction("bic w9, w9, #0x80000000");
    emitter.instruction("str w9, [x0, #-8]");
    emitter.instruction("bl __rt_heap_free");                                   // free the hash table storage
    super::deep_cleanup::finish(emitter, "__rt_hash_free_deep_return");

    crate::codegen_support::abi::emit_branch_if_int_result_nonzero(emitter, "__rt_throw_current");
    emitter.label("__rt_hash_free_deep_done");
    emitter.instruction("ret");                                                 // return to caller
}

/// x86_64 Linux variant of `emit_hash_free_deep`.
///
/// Mirrors the ARM64 path but emits x86_64 System V ABI assembly.
/// Heap kind is stamped in the high 32 bits of the uniform 64-bit header word at [ptr - 8].
/// Foreign pointers (missing the `0x454C5048` marker) are skipped without mutation.
///
/// # Inputs
/// - `rax`: hash table pointer
///
/// # Outputs
/// - `rax`, `rcx`, `rdx`, `r8`-`r11`: clobbered; `rbp` restored; `rsp` adjusted
///
/// # ABI / invariants
/// - Entries are 64 bytes in separately owned storage, matching AArch64.
/// - `_gc_release_suppressed` is set to 1 before the scan and restored after freeing the struct
/// - Recursive child cleanup routes through `__rt_decref_array`, `__rt_decref_hash`,
///   `__rt_decref_object`, `__rt_decref_mixed`, and `__rt_heap_free` as appropriate
fn emit_hash_free_deep_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_free_deep ---");
    emitter.label_global("__rt_hash_free_deep");

    emitter.instruction("test rax, rax");                                       // skip null hash pointers immediately because they do not own heap storage
    emitter.instruction("jz __rt_hash_free_deep_done");                         // null hashes need no release work
    emitter.instruction("mov r10, QWORD PTR [rax - 8]");                        // load the stamped x86_64 heap kind word from the uniform header
    emitter.instruction("shr r10, 32");                                         // isolate the high-word heap marker used by the x86_64 heap wrapper
    emitter.instruction(&format!("cmp r10d, 0x{:x}", crate::codegen_support::sentinels::X86_64_HEAP_MAGIC_HI32)); // ignore foreign pointers that do not carry the elephc x86_64 heap marker
    emitter.instruction("jne __rt_hash_free_deep_done");                        // only elephc-owned hash tables participate in x86_64 deep-free bookkeeping
    crate::codegen_support::abi::emit_frame_prologue(emitter, 64);
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the hash-table pointer across nested helper calls while freeing entries
    emitter.instruction("bts DWORD PTR [rax - 8], 31");                        // mark the header as tearing down: decref must not re-enter the free
    super::deep_cleanup::begin(emitter);
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // recover the stable header after cleanup setup
    emitter.instruction(&format!("mov r10, QWORD PTR [r11 + {}]", hash_layout::HEAD_OFFSET)); // begin at the first PHP entry
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // save the insertion-order cursor

    emitter.label("__rt_hash_free_deep_loop");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the current entry-scan index at the top of every loop iteration
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the hash-table pointer after any nested helper call
    emitter.instruction("cmp r10, QWORD PTR [r11 + 8]");                        // check the logical cursor against the current capacity
    emitter.instruction("jae __rt_hash_free_deep_struct");                      // stop at -1 or an out-of-range cursor
    hash_layout::emit_entry_address(emitter, "rcx", "r11", "r10");
    emitter.instruction("mov r8, QWORD PTR [rcx]");                             // load the occupied marker for the current hash-entry slot
    emitter.instruction("cmp r8, 1");                                           // only fully occupied hash-entry slots own key/value payloads that need cleanup
    emitter.instruction("jne __rt_hash_free_deep_next");                        // skip empty or tombstone slots during the deep-free scan
    emitter.instruction("cmp QWORD PTR [rcx + 16], -1");                        // check whether this entry stores an inline integer key
    emitter.instruction("je __rt_hash_free_deep_value");                        // integer keys have no heap ownership to release
    emitter.instruction("mov rax, QWORD PTR [rcx + 8]");                        // load the persisted key pointer for the current hash-entry slot
    emitter.instruction("test rax, rax");                                       // skip missing keys defensively even though occupied entries should normally have one
    emitter.instruction("jz __rt_hash_free_deep_value");                        // move on to the entry value cleanup when the key pointer is unexpectedly null
    emitter.instruction("mov r9, QWORD PTR [rax - 8]");                         // load the key heap kind word so foreign pointers are ignored safely
    emitter.instruction("shr r9, 32");                                          // isolate the high-word heap marker used by the x86_64 heap wrapper
    emitter.instruction(&format!("cmp r9d, 0x{:x}", crate::codegen_support::sentinels::X86_64_HEAP_MAGIC_HI32)); // only elephc-owned persisted keys participate in x86_64 key decref bookkeeping
    emitter.instruction("jne __rt_hash_free_deep_value");                       // skip foreign key pointers rather than trying to mutate a missing heap header
    emitter.instruction("mov r9d, DWORD PTR [rax - 12]");                       // load the persisted key refcount from the uniform heap header
    emitter.instruction("sub r9d, 1");                                          // decrement the key refcount because this hash table is releasing its ownership
    emitter.instruction("mov DWORD PTR [rax - 12], r9d");                       // store the decremented key refcount back into the uniform heap header
    emitter.instruction("jnz __rt_hash_free_deep_value");                       // keep shared keys alive when another owner still holds a reference
    emitter.instruction("call __rt_heap_free");                                 // free the persisted key storage once the last owner releases it

    emitter.label("__rt_hash_free_deep_value");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the current entry-scan index after the optional key-release helper call
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the hash-table pointer after the optional key-release helper call
    hash_layout::emit_entry_address(emitter, "rcx", "r11", "r10");
    emitter.instruction("mov r8, QWORD PTR [rcx + 40]");                        // load the runtime value tag to decide whether the entry payload owns heap storage
    emitter.instruction("cmp r8, 1");                                           // detect string entry payloads that may now be shared across multiple hash owners
    emitter.instruction("je __rt_hash_free_deep_value_string");                 // release persisted string values through refcount-aware teardown rather than raw free
    emitter.instruction("cmp r8, 4");                                           // detect nested indexed-array payloads copied into associative-array entries
    emitter.instruction("je __rt_hash_free_deep_value_array");                  // release nested indexed-array payloads through array decref
    emitter.instruction("cmp r8, 5");                                           // detect nested associative-array payloads in the current bootstrap subset
    emitter.instruction("je __rt_hash_free_deep_value_hash");                   // release nested associative-array payloads through hash decref
    emitter.instruction("cmp r8, 6");                                           // detect nested object payloads stored in associative-array entries
    emitter.instruction("je __rt_hash_free_deep_value_object");                 // release nested object payloads through object decref
    emitter.instruction("cmp r8, 7");                                           // detect boxed mixed payloads in the current bootstrap subset
    emitter.instruction("je __rt_hash_free_deep_value_mixed");                  // release boxed mixed payloads through mixed decref
    emitter.instruction("cmp r8, 10");                                          // detect callable descriptor payloads stored in associative-array entries
    emitter.instruction("je __rt_hash_free_deep_value_callable");               // release callable descriptors through the descriptor helper
    emitter.instruction("cmp r8, 11");                                          // detect entries that are members of a PHP reference set
    emitter.instruction("je __rt_hash_free_deep_value_reference");              // release managed reference cells through the uniform dispatch helper
    emitter.instruction("jmp __rt_hash_free_deep_next");                        // plain scalar payloads do not require any additional cleanup

    emitter.label("__rt_hash_free_deep_value_string");
    emitter.instruction("mov rax, QWORD PTR [rcx + 24]");                       // load the persisted string pointer stored in the current hash-entry payload
    emitter.instruction("test rax, rax");                                       // skip missing string payloads defensively even though live string entries should own one
    emitter.instruction("jz __rt_hash_free_deep_next");                         // nothing to release when the string payload pointer is unexpectedly null
    emitter.instruction("mov r9, QWORD PTR [rax - 8]");                         // load the string heap kind word so foreign pointers are ignored safely
    emitter.instruction("shr r9, 32");                                          // isolate the high-word heap marker used by the x86_64 heap wrapper
    emitter.instruction(&format!("cmp r9d, 0x{:x}", crate::codegen_support::sentinels::X86_64_HEAP_MAGIC_HI32)); // only elephc-owned persisted string payloads participate in x86_64 refcount teardown
    emitter.instruction("jne __rt_hash_free_deep_next");                        // skip foreign string pointers rather than mutating a missing heap header
    emitter.instruction("mov r9d, DWORD PTR [rax - 12]");                       // load the persisted string refcount from the uniform heap header
    emitter.instruction("sub r9d, 1");                                          // decrement the string refcount because this hash table is releasing its ownership
    emitter.instruction("mov DWORD PTR [rax - 12], r9d");                       // store the decremented string refcount back into the uniform heap header
    emitter.instruction("jnz __rt_hash_free_deep_next");                        // keep shared string payloads alive when another owner still holds a reference
    emitter.instruction("call __rt_heap_free");                                 // free the persisted string payload once the last owner releases it
    emitter.instruction("jmp __rt_hash_free_deep_next");                        // continue scanning entries after releasing the current string payload

    emitter.label("__rt_hash_free_deep_value_array");
    emitter.instruction("mov rax, QWORD PTR [rcx + 24]");                       // load the nested indexed-array pointer stored in the current hash-entry payload
    super::deep_cleanup::invoke(emitter, "__rt_decref_array", "rax");
    emitter.instruction("jmp __rt_hash_free_deep_next");                        // continue scanning entries after releasing the current string payload

    emitter.label("__rt_hash_free_deep_value_hash");
    emitter.instruction("mov rax, QWORD PTR [rcx + 24]");                       // load the nested associative-array pointer stored in the current hash-entry payload
    super::deep_cleanup::invoke(emitter, "__rt_decref_hash", "rax");
    emitter.instruction("jmp __rt_hash_free_deep_next");                        // continue scanning entries after releasing the nested associative-array payload

    emitter.label("__rt_hash_free_deep_value_object");
    emitter.instruction("mov rax, QWORD PTR [rcx + 24]");                       // load the nested object pointer stored in the current hash-entry payload
    super::deep_cleanup::invoke(emitter, "__rt_decref_object", "rax");
    emitter.instruction("jmp __rt_hash_free_deep_next");                        // continue scanning entries after releasing the nested object payload

    emitter.label("__rt_hash_free_deep_value_mixed");
    emitter.instruction("mov rax, QWORD PTR [rcx + 24]");                       // load the boxed mixed pointer stored in the current hash-entry payload
    super::deep_cleanup::invoke(emitter, "__rt_decref_mixed", "rax");
    emitter.instruction("jmp __rt_hash_free_deep_next");                        // continue scanning entries after releasing the boxed mixed payload

    emitter.label("__rt_hash_free_deep_value_reference");
    emitter.instruction("mov rax, QWORD PTR [rcx + 24]");                       // load the managed reference cell stored in the current hash-entry payload
    super::deep_cleanup::invoke(emitter, "__rt_decref_any", "rax");
    emitter.instruction("jmp __rt_hash_free_deep_next");                        // continue scanning entries after releasing the reference cell

    emitter.label("__rt_hash_free_deep_value_callable");
    emitter.instruction("mov rax, QWORD PTR [rcx + 24]");                       // load the callable descriptor pointer stored in the current hash-entry payload
    super::deep_cleanup::invoke(emitter, "__rt_callable_descriptor_release", "rax");

    emitter.label("__rt_hash_free_deep_next");
    // A destructor run by the child release may have appended to this very array
    // (`__rt_hash_set` links the new slot after the old tail and updates this entry's
    // `next`), so re-read the LIVE successor from the entry instead of following the
    // pre-callback snapshot, which would skip the appended element. The entry buffer may
    // also have been reallocated by that append, so recompute the entry address from the
    // stable table header and the saved index.
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the current slot index
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the stable hash-table pointer
    emitter.instruction("cmp r10, QWORD PTR [r11 + 8]");                        // -1 or past the buffer ends the walk
    emitter.instruction("jae __rt_hash_free_deep_struct");                      // never dereference an invalid cursor
    hash_layout::emit_entry_address(emitter, "rcx", "r11", "r10");
    emitter.instruction(&format!("mov r8, QWORD PTR [rcx + {}]", hash_layout::ENTRY_NEXT_OFFSET)); // live successor, possibly linked during the destructor
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // publish the next logical slot
    emitter.instruction("jmp __rt_hash_free_deep_loop");                        // continue in PHP insertion order

    emitter.label("__rt_hash_free_deep_struct");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the hash-table pointer after finishing the deep-free scan
    emitter.instruction("mov rax, QWORD PTR [rax + 40]");                       // load the separately owned entry allocation
    emitter.instruction("call __rt_heap_free");                                 // release entry storage after its keys and values
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // recover the stable hash header after the helper call
    emitter.instruction("btr DWORD PTR [rax - 8], 31");                        // clear the teardown marker before releasing the header
    emitter.instruction("call __rt_heap_free");                                 // release the hash-table storage itself through the x86_64 heap wrapper
    super::deep_cleanup::finish(emitter, "__rt_hash_free_deep_return");
    emitter.label("__rt_hash_free_deep_done");
    emitter.instruction("ret");                                                 // return to the caller after releasing the hash table and its owned entries
}
