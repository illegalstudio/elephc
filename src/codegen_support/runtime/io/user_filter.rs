//! Purpose:
//! Emits the user-defined stream-filter dispatch helpers
//! (`__rt_stream_filter_register`, `__rt_resolve_user_filter_id`,
//! `__rt_apply_user_stream_filter`) and the per-class lookup glue that
//! `stream_filter_register`, `stream_filter_append`/`prepend`, and
//! `__rt_apply_stream_filter` invoke.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - The `stream_filter_register` / `stream_filter_append` /
//!   `stream_filter_prepend` builtins; the read/write filter dispatch
//!   inside `__rt_apply_stream_filter` for IDs >= USER_FILTER_ID_BASE.
//!
//! Key details:
//! - `_user_filter_registry` capacity = 128 entries × 32 bytes each.
//!   Empty slot has filter_name_ptr == 0.
//! - User filter IDs are `USER_FILTER_ID_BASE + slot_index` so they
//!   don't collide with the built-in IDs (1..=4). A user filter lives in the
//!   stream's FILTER CHAIN, not in the legacy per-fd byte tables: the node
//!   carries its `php_user_filter` instance and is unlinked by
//!   `stream_filter_remove()`.
//! - User filters may use the simplified `filter(string $data): string`
//!   contract or PHP's four-argument bucket-brigade form. Optional lifecycle
//!   hooks are honored, `$this->filtername`/`$params` are seeded before
//!   `onCreate()`, and `$this->stream` is bound for the length of one dispatch.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const USER_FILTER_REGISTRATIONS_CAP: u32 = 128;

/// `__rt_stream_filter_register`: scan `_user_filter_registry` for the
/// first empty slot, store the (filter_name, class_name) tuple, and
/// return 1. Returns 0 when the table is full.
///
/// Input:  AArch64 x0=name_ptr x1=name_len x2=class_ptr x3=class_len.
///         x86_64  rdi=name_ptr rsi=name_len rdx=class_ptr rcx=class_len.
/// Output: 1 = registered, 0 = table full.
///
/// Both strings are persisted with `__rt_str_persist` before being stored: the
/// registration outlives the call, so keeping the caller's pointer means the
/// registered filter name silently follows whatever that buffer holds later.
/// A literal argument hides this — it lives in rodata and never moves.
pub fn emit_stream_filter_register(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stream_filter_register_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: stream_filter_register ---");
    emitter.label_global("__rt_stream_filter_register");

    // php refuses a name that is ALREADY TAKEN, and answers `false` rather than replacing the
    // registration: `stream_filter_register('string.toupper', ...)` is false because php owns
    // that name, and registering the same fresh name twice is false the second time. elephc
    // stored into the first EMPTY slot without comparing names at all, so both answered true and
    // a program branching on the result took the wrong path. Measured on `php -n` 8.5.6.
    //
    // php does NOT check that the CLASS exists here — a name registered against a missing class
    // registers fine and only fails when a stream tries to attach it.
    emitter.instruction("sub sp, sp, #48");                                     // frame for the built-in name probe
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame
    emitter.instruction("stp x0, x1, [sp, #0]");                                // preserve the filter name across the probe
    emitter.instruction("stp x2, x3, [sp, #16]");                               // and the class name
    // php's filter hash holds the `string.*` trio, `dechunk` and `consumed` under their EXACT
    // names, but the `convert.*`, `zlib.*` and `bzip2.*` families are WILDCARD factories whose
    // literal names are not keys — so php lets a program register `convert.base64-encode` and
    // refuses `string.toupper`. Measured on `php -n` 8.5.6. `__rt_builtin_filter_id` knows the
    // convert names as exact ids (6..9), which is right for ATTACHING and wrong for this
    // question, so those ids are excluded here rather than treated as taken.
    abi::emit_call_label(emitter, "__rt_builtin_filter_id");                    // which built-in name is this, if any?
    emitter.instruction("cbz x0, __rt_sfr_not_owned");                          // not a built-in name at all
    emitter.instruction("sub x9, x0, #6");                                      // the convert.* family occupies ids 6..9
    emitter.instruction("cmp x9, #4");                                          // compare against the expected value
    emitter.instruction("b.lo __rt_sfr_not_owned");                             // a wildcard family name IS registrable
    emitter.instruction("b __rt_sfr_taken");                                    // php owns this exact name
    emitter.label("__rt_sfr_not_owned");
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // reload the filter name
    emitter.instruction("ldp x2, x3, [sp, #16]");                               // and the class name

    abi::emit_symbol_address(emitter, "x4", "_user_filter_registry");
    emitter.instruction("mov x5, #0");                                          // filter slot index
    emitter.label("__rt_sfr_scan");
    emitter.instruction(&format!("cmp x5, #{}", USER_FILTER_REGISTRATIONS_CAP)); // is the filter registry full?
    emitter.instruction("b.ge __rt_sfr_full");                                  // no empty slot remains
    emitter.instruction("add x6, x4, x5, lsl #5");                              // slot base = table + index * 32
    emitter.instruction("ldr x7, [x6]");                                        // load the slot's filter-name pointer
    emitter.instruction("cbz x7, __rt_sfr_store");                              // a null pointer marks an empty slot
    // An occupied slot: compare its name with the one being registered.
    emitter.instruction("ldr x8, [x6, #8]");                                    // the slot's name length
    emitter.instruction("cmp x8, x1");                                          // a different length cannot match
    emitter.instruction("b.ne __rt_sfr_next");                                  // branch to __rt_sfr_next
    emitter.instruction("mov x9, #0");                                          // byte index
    emitter.label("__rt_sfr_cmp_byte");
    emitter.instruction("cmp x9, x1");                                          // compared every byte?
    emitter.instruction("b.hs __rt_sfr_taken");                                 // the names agree
    emitter.instruction("ldrb w10, [x0, x9]");                                  // one candidate byte
    emitter.instruction("ldrb w11, [x7, x9]");                                  // the corresponding stored byte
    emitter.instruction("cmp w10, w11");                                        // compare against the expected value
    emitter.instruction("b.ne __rt_sfr_next");                                  // this slot holds a different name
    emitter.instruction("add x9, x9, #1");                                      // compute the address or sum
    emitter.instruction("b __rt_sfr_cmp_byte");                                 // branch to __rt_sfr_cmp_byte
    emitter.label("__rt_sfr_next");
    emitter.instruction("add x5, x5, #1");                                      // advance the slot index
    emitter.instruction("b __rt_sfr_scan");                                     // continue scanning

    emitter.label("__rt_sfr_taken");
    emitter.instruction("mov x0, #0");                                          // php answers false for a name already taken
    emitter.instruction("b __rt_sfr_ret");                                      // the single epilogue releases the frame

    emitter.label("__rt_sfr_store");
    // The registry OUTLIVES the call, so it cannot keep the caller's pointer: a name built at
    // run time, or handed over from a `foreach` temporary, is storage the program reuses for the
    // next iteration. The stored slot then described whatever occupied that memory later — which
    // is what made a second registration of a DIFFERENT name compare equal to the first.
    emitter.instruction("stp x6, x2, [sp, #-16]!");                             // hold the slot base and the class pointer
    emitter.instruction("stp x3, x1, [sp, #-16]!");                             // and the class length and name length
    emitter.instruction("mov x2, x1");                                          // __rt_str_persist takes the length in x2
    emitter.instruction("mov x1, x0");                                          // and the pointer in x1
    abi::emit_call_label(emitter, "__rt_str_persist");                          // x1 = owned copy, x2 = its length
    emitter.instruction("mov x7, x1");                                          // the owned name pointer
    emitter.instruction("mov x8, x2");                                          // and its length
    emitter.instruction("ldp x3, x9, [sp], #16");                               // reload the class length
    emitter.instruction("ldp x6, x2, [sp], #16");                               // and the slot base and class pointer
    emitter.instruction("str x7, [x6]");                                        // filter-name pointer
    emitter.instruction("str x8, [x6, #8]");                                    // filter-name length
    emitter.instruction("str x2, [x6, #16]");                                   // class-name pointer
    emitter.instruction("str x3, [x6, #24]");                                   // class-name length
    emitter.instruction("mov x0, #1");                                          // return true for a successful registration
    emitter.instruction("b __rt_sfr_ret");                                      // the single epilogue releases the frame

    emitter.label("__rt_sfr_full");
    emitter.instruction("mov x0, #0");                                          // return false when the registry is full

    // ONE epilogue, reached by every exit. Each arm used to release the frame itself and then
    // branch here, where it was released a SECOND time: `ret` jumped to whatever the caller's
    // stack held. Restoring in a single place is what makes that unrepresentable.
    emitter.label("__rt_sfr_ret");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the Linux x86_64 stream runtime helper for stream filter register.
fn emit_stream_filter_register_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_filter_register ---");
    emitter.label_global("__rt_stream_filter_register");

    // See the AArch64 arm: php answers `false` for a name that is already taken, whether php owns
    // it or an earlier call registered it, and does NOT validate the class here.
    emitter.instruction("push rbp");                                            // preserve the register on the stack
    emitter.instruction("mov rbp, rsp");                                        // move the value
    emitter.instruction("sub rsp, 48");                                         // adjust the value
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the filter name across the probe
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // move the value
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // and the class name
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // move the value
    // See the AArch64 arm: only the exact-name filters are php's; ids 6..9 are the wildcard
    // `convert.*` family, which php lets a program register over.
    abi::emit_call_label(emitter, "__rt_builtin_filter_id");                    // which built-in name is this, if any?
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jz __rt_sfr_not_owned_x86");                           // not a built-in name at all
    emitter.instruction("sub rax, 6");                                          // the convert.* family occupies ids 6..9
    emitter.instruction("cmp rax, 4");                                          // compare against the expected value
    emitter.instruction("jb __rt_sfr_not_owned_x86");                           // a wildcard family name IS registrable
    emitter.instruction("jmp __rt_sfr_taken_x86");                              // php owns this exact name
    emitter.label("__rt_sfr_not_owned_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the filter name
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // move the value
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // and the class name
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // move the value

    abi::emit_symbol_address(emitter, "r8", "_user_filter_registry");           // registry base
    emitter.instruction("xor r9, r9");                                          // filter slot index
    emitter.label("__rt_sfr_scan_x86");
    emitter.instruction(&format!("cmp r9, {}", USER_FILTER_REGISTRATIONS_CAP)); // is the filter registry full?
    emitter.instruction("jge __rt_sfr_full_x86");                               // no empty slot remains
    emitter.instruction("mov r10, r9");                                         // copy the slot index for scaling
    emitter.instruction("shl r10, 5");                                          // slot offset = index * 32
    emitter.instruction("add r10, r8");                                         // slot base = table + offset
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load the slot's filter-name pointer
    emitter.instruction("test r11, r11");                                       // a null pointer marks an empty slot
    emitter.instruction("jz __rt_sfr_store_x86");                               // store here
    // An occupied slot: compare its name with the one being registered.
    emitter.instruction("cmp QWORD PTR [r10 + 8], rsi");                        // a different length cannot match
    emitter.instruction("jne __rt_sfr_next_x86");                               // branch to __rt_sfr_next_x86
    emitter.instruction("xor rax, rax");                                        // byte index
    emitter.label("__rt_sfr_cmp_byte_x86");
    emitter.instruction("cmp rax, rsi");                                        // compared every byte?
    emitter.instruction("jae __rt_sfr_taken_x86");                              // the names agree
    emitter.instruction("mov r12b, BYTE PTR [rdi + rax]");                      // one candidate byte
    emitter.instruction("cmp r12b, BYTE PTR [r11 + rax]");                      // against the stored byte
    emitter.instruction("jne __rt_sfr_next_x86");                               // this slot holds a different name
    emitter.instruction("inc rax");                                             // apply the arithmetic operation
    emitter.instruction("jmp __rt_sfr_cmp_byte_x86");                           // branch to __rt_sfr_cmp_byte_x86
    emitter.label("__rt_sfr_next_x86");
    emitter.instruction("inc r9");                                              // advance the slot index
    emitter.instruction("jmp __rt_sfr_scan_x86");                               // continue scanning

    emitter.label("__rt_sfr_taken_x86");
    emitter.instruction("xor eax, eax");                                        // php answers false for a name already taken
    emitter.instruction("jmp __rt_sfr_ret_x86");                                // the single epilogue releases the frame

    emitter.label("__rt_sfr_store_x86");
    // See the AArch64 arm: the registry outlives the call, so it must own the name rather than
    // point at the caller's storage.
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // hold the slot base
    emitter.instruction("mov rax, rdi");                                        // __rt_str_persist takes the pointer in rax
    emitter.instruction("mov rdx, rsi");                                        // and the length in rdx
    abi::emit_call_label(emitter, "__rt_str_persist");                          // rax = owned copy, rdx = its length
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the slot base
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload the class name
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // move the value
    emitter.instruction("mov QWORD PTR [r10], rax");                            // filter-name pointer
    emitter.instruction("mov QWORD PTR [r10 + 8], rdx");                        // filter-name length
    emitter.instruction("mov rdx, rdi");                                        // the class pointer goes in the next slot
    emitter.instruction("mov QWORD PTR [r10 + 16], rdx");                       // class-name pointer
    emitter.instruction("mov QWORD PTR [r10 + 24], rcx");                       // class-name length
    emitter.instruction("mov eax, 1");                                          // return true for a successful registration
    emitter.instruction("jmp __rt_sfr_ret_x86");                                // the single epilogue releases the frame

    emitter.label("__rt_sfr_full_x86");
    emitter.instruction("xor eax, eax");                                        // return false when the registry is full

    // See the AArch64 arm: ONE epilogue, reached by every exit. Each arm used to `leave` and then
    // fall into this tail, which released the frame a second time.
    emitter.label("__rt_sfr_ret_x86");
    emitter.instruction("leave");                                               // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller
}

/// `__rt_resolve_user_filter_id`: scan `_user_filter_registry` for an
/// entry whose filter-name matches the input string byte-for-byte. On
/// match return `USER_FILTER_ID_BASE + slot_index` (an 8-bit value that
/// fits in the per-fd `_stream_*_filters[fd]` byte). On miss return 0
/// — the caller treats 0 as "unknown filter name" and lets the PHP-side
/// `stream_filter_append`/`prepend` return false.
///
/// Input:  AArch64 x0=name_ptr x1=name_len.
///         x86_64  rdi=name_ptr rsi=name_len.
/// Output: u8 ID (128..=255) on match, 0 on miss.
pub fn emit_resolve_user_filter_id(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_resolve_user_filter_id_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: resolve_user_filter_id ---");
    emitter.label_global("__rt_resolve_user_filter_id");

    abi::emit_symbol_address(emitter, "x4", "_user_filter_registry");
    emitter.instruction("mov x5, #0");                                          // filter slot index
    emitter.label("__rt_rufi_scan");
    emitter.instruction(&format!("cmp x5, #{}", USER_FILTER_REGISTRATIONS_CAP)); // scanned every registry slot?
    emitter.instruction("b.ge __rt_rufi_miss");                                 // no match found
    emitter.instruction("add x6, x4, x5, lsl #5");                              // slot base = table + index * 32
    emitter.instruction("ldr x7, [x6]");                                        // stored filter-name pointer
    emitter.instruction("cbz x7, __rt_rufi_next");                              // skip empty slots
    emitter.instruction("ldr x8, [x6, #8]");                                    // stored filter-name length
    emitter.instruction("cbz x8, __rt_rufi_next");                              // an empty registration matches nothing
    // -- a registered name ending in `*` answers for the whole family --
    //
    // `stream_filter_register("p.*", "F")` then `stream_filter_append($h, "p.one")` finds it:
    // MEASURED on `php -n` 8.5.6, where `p.one`, `p.` and `p.a.b` all match and `p` and `pX` do
    // not — the prefix that must match INCLUDES the dot. Comparing byte for byte answered
    // `Unable to locate filter`.
    emitter.instruction("sub x12, x8, #1");                                     // the prefix a `*` would stand for
    emitter.instruction("ldrb w13, [x7, x12]");                                 // the registration's last byte
    emitter.instruction("cmp w13, #0x2A");                                      // '*'
    emitter.instruction("b.eq __rt_rufi_prefix");                               // a family: match what comes before it
    emitter.instruction("cmp x8, x1");                                          // an exact name: the lengths must agree
    emitter.instruction("b.ne __rt_rufi_next");                                 // branch to __rt_rufi_next
    emitter.instruction("mov x12, x8");                                         // compare all of it
    emitter.instruction("b __rt_rufi_bytes");                                   // branch to __rt_rufi_bytes
    emitter.label("__rt_rufi_prefix");
    emitter.instruction("cmp x1, x12");                                         // the request must carry the whole prefix
    emitter.instruction("b.lt __rt_rufi_next");                                 // branch to __rt_rufi_next

    // -- compare the bytes that have to agree --
    emitter.label("__rt_rufi_bytes");
    emitter.instruction("mov x9, #0");                                          // byte compare index
    emitter.label("__rt_rufi_cmp");
    emitter.instruction("cmp x9, x12");                                         // compared every byte that matters?
    emitter.instruction("b.ge __rt_rufi_match");                                // bytes fully match
    emitter.instruction("ldrb w10, [x7, x9]");                                  // stored byte
    emitter.instruction("ldrb w11, [x0, x9]");                                  // input byte
    emitter.instruction("cmp w10, w11");                                        // do the bytes differ?
    emitter.instruction("b.ne __rt_rufi_next");                                 // mismatch — try the next slot
    emitter.instruction("add x9, x9, #1");                                      // advance the byte cursor
    emitter.instruction("b __rt_rufi_cmp");                                     // continue comparing

    emitter.label("__rt_rufi_match");
    emitter.instruction("add x0, x5, #128");                                    // return USER_FILTER_ID_BASE + slot_index
    emitter.instruction("ret");                                                 // return the resolved id

    emitter.label("__rt_rufi_next");
    emitter.instruction("add x5, x5, #1");                                      // advance the slot index
    emitter.instruction("b __rt_rufi_scan");                                    // continue scanning

    emitter.label("__rt_rufi_miss");
    emitter.instruction("mov x0, #0");                                          // return 0 for unknown filter name
    emitter.instruction("ret");                                                 // return to the caller
}

/// `__rt_stream_filter_attach_user`: end-to-end attach helper for a user
/// filter. Resolves the filter name into an id, instantiates the
/// associated class via `__rt_new_by_name`, caches the instance in
/// `_user_filter_instances[fd*2 + dir]`, and records the id byte in
/// `_stream_read_filters[fd]` / `_stream_write_filters[fd]` according to
/// the requested mode (STREAM_FILTER_READ=1, WRITE=2, ALL=3).
///
/// Input:  AArch64 x0=fd x1=name_ptr x2=name_len x3=mode x4=params_mixed.
///         x86_64  rdi=fd rsi=name_ptr rdx=name_len rcx=mode r8=params_mixed.
/// Output: 1 on success, 0 on unknown filter name or instantiation
///         failure. The instances / per-fd tables are only mutated on
///         success.
/// Emits exception-contained `onCreate()` and `onClose()` call wrappers.
///
/// Request record: `[0]=method`, `[8]=$this`, `[16]=bool result`. The wrapper returns 0 when the
/// hook returned and 2 when it threw; the throwable stays pending for the caller to rethrow
/// after it has recorded or released the filter state, which is what php does for both hooks.
fn emit_user_filter_hook_call_protected(emitter: &mut Emitter) {
    crate::codegen_support::runtime::exceptions::emit_protected(
        emitter,
        "__rt_user_filter_call_oncreate_protected",
        user_filter_oncreate_call_body,
    );
    crate::codegen_support::runtime::exceptions::emit_protected(
        emitter,
        "__rt_user_filter_call_onclose_protected",
        user_filter_onclose_call_body,
    );
    emit_user_filter_rethrow_pending(emitter);
}

/// Emits the post-link rethrow for an `onCreate()` that threw while minting a chain node.
///
/// The instance has to reach the chain before the exception propagates, so the attach helper
/// parks the failure in `_user_filter_pending_hook` and returns the instance normally. The node
/// creator calls this once the node is linked; it rethrows only when that flag is set.
fn emit_user_filter_rethrow_pending(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: user_filter_rethrow_pending ---");
    emitter.label_global("__rt_user_filter_rethrow_pending");
    if emitter.target.arch == Arch::X86_64 {
        abi::emit_symbol_address(emitter, "r10", "_user_filter_pending_hook");
        emitter.instruction("mov r11, QWORD PTR [r10]");                        // did onCreate throw?
        emitter.instruction("test r11, r11");                                   // test the flag or mask
        emitter.instruction("jz __rt_ufrp_done_x86");                           // branch to __rt_ufrp_done_x86
        emitter.instruction("mov QWORD PTR [r10], 0");                          // consume the flag before unwinding
        emitter.instruction("jmp __rt_rethrow_current");                        // propagate the preserved throwable
        emitter.label("__rt_ufrp_done_x86");
        emitter.instruction("ret");                                             // return to the caller
    } else {
        abi::emit_symbol_address(emitter, "x9", "_user_filter_pending_hook");
        emitter.instruction("ldr x10, [x9]");                                   // did onCreate throw?
        emitter.instruction("cbz x10, __rt_ufrp_done");                         // branch when the value is zero
        emitter.instruction("str xzr, [x9]");                                   // consume the flag before unwinding
        emitter.instruction("b __rt_rethrow_current");                          // propagate the preserved throwable
        emitter.label("__rt_ufrp_done");
        emitter.instruction("ret");                                             // return to the caller
    }
}

/// Calls `onCreate($this)` inside the protected frame and keeps its boolean answer.
fn user_filter_oncreate_call_body(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("mov r11, QWORD PTR [rsp + 224]");                  // request record
        emitter.instruction("mov r9, QWORD PTR [r11]");                         // onCreate method pointer
        emitter.instruction("mov rdi, QWORD PTR [r11 + 8]");                    // $this
        emitter.instruction("call r9");                                         // invoke onCreate()
        emitter.instruction("mov r11, QWORD PTR [rsp + 224]");                  // reload the request
        emitter.instruction("mov QWORD PTR [r11 + 16], rax");                   // retain the boolean answer
    } else {
        emitter.instruction("ldr x9, [sp, #224]");                              // request record
        emitter.instruction("ldr x10, [x9]");                                   // onCreate method pointer
        emitter.instruction("ldr x0, [x9, #8]");                                // $this
        emitter.instruction("blr x10");                                         // invoke onCreate()
        emitter.instruction("ldr x9, [sp, #224]");                              // reload the request
        emitter.instruction("str x0, [x9, #16]");                               // retain the boolean answer
    }
}

/// Calls `onClose($this)` inside the protected frame; the hook's return value is discarded.
fn user_filter_onclose_call_body(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("mov r11, QWORD PTR [rsp + 224]");                  // request record
        emitter.instruction("mov r9, QWORD PTR [r11]");                         // onClose method pointer
        emitter.instruction("mov rdi, QWORD PTR [r11 + 8]");                    // $this
        emitter.instruction("call r9");                                         // invoke onClose()
    } else {
        emitter.instruction("ldr x9, [sp, #224]");                              // request record
        emitter.instruction("ldr x10, [x9]");                                   // onClose method pointer
        emitter.instruction("ldr x0, [x9, #8]");                                // $this
        emitter.instruction("blr x10");                                         // invoke onClose()
    }
}

pub fn emit_stream_filter_attach_user(emitter: &mut Emitter) {
    emit_user_filter_hook_call_protected(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_stream_filter_attach_user_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: stream_filter_attach_user ---");
    emitter.label_global("__rt_stream_filter_attach_user");

    // Frame (64 bytes):
    //   [sp, #0]  fd
    //   [sp, #8]  mode
    //   [sp, #16] params Mixed*
    //   [sp, #24] resolved id
    //   [sp, #32] obj_ptr stash (success path only)
    //   [sp, #48] saved x29
    //   [sp, #56] saved x30
    //   [sp, #64] hook request: method, $this, result
    //   [sp, #88] pending hook throwable status
    emitter.instruction("sub sp, sp, #96");                                     // helper frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save fd
    emitter.instruction("str x3, [sp, #8]");                                    // save mode
    emitter.instruction("str x4, [sp, #16]");                                   // save boxed filter params
    emitter.instruction("str xzr, [sp, #88]");                                  // no hook has thrown yet
    abi::emit_symbol_address(emitter, "x9", "_user_filter_pending_hook");
    emitter.instruction("str xzr, [x9]");                                       // a previous attach's pending hook does not leak in

    // -- no class has gone missing yet --
    // The lowering reads this to decide whether php's FIRST warning is due; clearing it here is
    // what keeps an earlier attach's class out of a later attach's diagnostic.
    abi::emit_symbol_address(emitter, "x9", "_sfau_class_ptr");
    emitter.instruction("str xzr, [x9]");                                       // move the value

    // -- resolve filter name → id --
    // The name is preserved so an unknown user filter can still be matched
    // against the built-in table. The lowering only recognises built-ins when the
    // name is a literal, so `stream_filter_append($s, $name)` used to attach
    // nothing at all for e.g. "string.toupper".
    emitter.instruction("str x1, [sp, #32]");                                   // save name_ptr for the built-in fallback
    emitter.instruction("str x2, [sp, #40]");                                   // save name_len for the built-in fallback
    emitter.instruction("mov x0, x1");                                          // move name_ptr into the resolver's first arg
    emitter.instruction("mov x1, x2");                                          // move name_len into the resolver's second arg
    emitter.instruction("bl __rt_resolve_user_filter_id");                      // x0 = id (>=128) or 0
    emitter.instruction("cbz x0, __rt_sfau_try_builtin");                       // not a user filter: try the built-in table
    emitter.instruction("str x0, [sp, #24]");                                   // save the resolved id across __rt_new_by_name

    // -- the name this filter was ATTACHED under, boxed while the caller's pair is still here --
    //
    // `$this->filtername` is the member, not the family: the registry holds `p.*` and php reports
    // `p.one`, which is how a family implementation tells its members apart. The registry's copy
    // was used because the property must outlive the caller's string — and boxing persists the
    // bytes by itself, so the caller's own name can be reported safely. [sp, #40] carries the box
    // from here; nothing on this path reads the length again.
    emitter.instruction("ldr x1, [sp, #32]");                                   // the name the caller asked for
    emitter.instruction("ldr x2, [sp, #40]");                                   // load the field
    emitter.instruction("mov x0, #1");                                          // runtime tag 1 = string
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // it persists the bytes itself
    emitter.instruction("str x0, [sp, #40]");                                   // the boxed attach name
    emitter.instruction("ldr x0, [sp, #24]");                                   // the id the lookup below reads

    // -- look up class_name in the registry slot --
    emitter.instruction("sub x9, x0, #128");                                    // slot_index = id - USER_FILTER_ID_BASE
    abi::emit_symbol_address(emitter, "x10", "_user_filter_registry");
    emitter.instruction("add x10, x10, x9, lsl #5");                            // registry entry = base + slot_index * 32
    emitter.instruction("ldr x1, [x10, #16]");                                  // class_name pointer
    emitter.instruction("ldr x2, [x10, #24]");                                  // class_name length
    emitter.instruction("bl __rt_new_by_name");                                 // x0 = obj or 0
    emitter.instruction("cbz x0, __rt_sfau_no_class");                          // class missing → name it, then fail
    emitter.instruction("str x0, [sp, #32]");                                   // save the obj pointer for the instances table

    // -- seed php_user_filter::$params before onCreate() observes $this --
    emitter.instruction("ldr x6, [x0]");                                        // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "x7", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x7, [x7, x6, lsl #3]");                            // per-class user-filter vtable
    emitter.instruction("ldr x9, [x7, #32]");                                   // slot 4 = params property byte offset
    emitter.instruction("cbz x9, __rt_sfau_params_no_slot");                    // no params slot → release the unused boxed value
    emitter.instruction("ldr x11, [x0, x9]");                                   // the inherited default cell in this slot
    emitter.instruction("str xzr, [x0, x9]");                                   // clear it before overwriting
    emitter.instruction("cbz x11, __rt_sfau_params_store");                     // no default value
    emitter.instruction("mov x0, x11");                                         // release the overwritten default
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the filter object
    emitter.instruction("ldr x6, [x0]");                                        // class_id
    abi::emit_symbol_address(emitter, "x7", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x7, [x7, x6, lsl #3]");                            // per-class vtable
    emitter.instruction("ldr x9, [x7, #32]");                                   // params property offset
    emitter.label("__rt_sfau_params_store");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload boxed params for transfer into the object
    emitter.instruction("str x10, [x0, x9]");                                   // store params in the inherited public property slot
    emitter.instruction("add x11, x0, x9");                                     // compute the params property slot address
    emitter.instruction("str xzr, [x11, #8]");                                  // clear the high word for the Mixed pointer slot
    emitter.instruction("b __rt_sfau_params_done");                             // skip unused-params release
    emitter.label("__rt_sfau_params_no_slot");
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload boxed params that no object slot will own
    emitter.instruction("bl __rt_decref_any");                                  // release params when the filter class lacks the slot
    emitter.instruction("ldr x0, [sp, #32]");                                   // restore obj pointer after the release call
    emitter.label("__rt_sfau_params_done");

    // -- seed php_user_filter::$filtername, also before onCreate() observes $this --
    // php reports the name the filter was ATTACHED under, not the class: the same class
    // registered under two names answers each in turn. The bytes come from the registry slot
    // rather than the caller's argument because the registry owns a persisted copy, so the
    // property cannot outlive the string it names.
    //
    // For a FAMILY that name is the MEMBER, not the pattern: the registry holds `p.*` and php
    // reports `p.one`, which is how a family implementation tells its members apart. MEASURED on
    // `php -n` 8.5.6. So the box is made where the caller's pair still is, above — boxing
    // persists the bytes by itself, which was the whole reason the registry copy was used here.
    emitter.instruction("ldr x6, [x0]");                                        // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "x7", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x7, [x7, x6, lsl #3]");                            // per-class user-filter vtable
    emitter.instruction("ldr x9, [x7, #40]");                                   // slot 5 = filtername property byte offset
    emitter.instruction("cbz x9, __rt_sfau_filtername_none");                   // class without the inherited property
    emitter.instruction("ldr x0, [sp, #32]");                                   // the filter object
    emitter.instruction("ldr x11, [x0, x9]");                                   // the inherited default cell in this slot
    emitter.instruction("str xzr, [x0, x9]");                                   // clear it before overwriting
    emitter.instruction("cbz x11, __rt_sfau_filtername_store");                 // no default value
    emitter.instruction("mov x0, x11");                                         // release the overwritten default
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the filter object
    emitter.instruction("ldr x6, [x0]");                                        // class_id
    abi::emit_symbol_address(emitter, "x7", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x7, [x7, x6, lsl #3]");                            // per-class vtable
    emitter.instruction("ldr x9, [x7, #40]");                                   // filtername property offset
    emitter.label("__rt_sfau_filtername_store");
    emitter.instruction("ldr x10, [sp, #40]");                                  // the boxed attach name, made above
    emitter.instruction("str x10, [x0, x9]");                                   // store the name in the inherited slot
    emitter.instruction("add x11, x0, x9");                                     // the property slot address
    emitter.instruction("str xzr, [x11, #8]");                                  // clear the high word of the Mixed pointer slot
    emitter.instruction("b __rt_sfau_filtername_done");                         // branch to __rt_sfau_filtername_done

    // A class without the property owns nothing, so the box has to go rather than sit unreachable.
    emitter.label("__rt_sfau_filtername_none");
    emitter.instruction("ldr x0, [sp, #40]");                                   // load the field
    emitter.instruction("cbz x0, __rt_sfau_filtername_done");                   // branch when the value is zero
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.instruction("str xzr, [sp, #40]");                                  // move the value
    emitter.label("__rt_sfau_filtername_done");
    // The code below reads the object out of x0, and this arm has just spent it on a release.
    emitter.instruction("ldr x0, [sp, #32]");                                   // load the field

    // -- onCreate() lifecycle hook (vtable slot 1). When present, the
    //    user's filter class can refuse the attach by returning false.
    //    If the method is absent in the vtable, the slot is null and we
    //    fall through. --
    emitter.instruction("ldr x6, [x0]");                                        // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "x7", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x7, [x7, x6, lsl #3]");                            // per-class user-filter vtable
    emitter.instruction("ldr x8, [x7, #8]");                                    // slot 1 = onCreate() method pointer
    emitter.instruction("cbz x8, __rt_sfau_oncreate_skip");                     // method absent → skip the hook
    emitter.instruction("str x8, [sp, #64]");                                   // request.method
    emitter.instruction("ldr x9, [sp, #32]");                                   // newly created instance
    emitter.instruction("str x9, [sp, #72]");                                   // request.$this
    emitter.instruction("add x0, sp, #64");                                     // hand the request to the protected wrapper
    abi::emit_call_label(emitter, "__rt_user_filter_call_oncreate_protected");
    emitter.instruction("str x0, [sp, #88]");                                   // 0 = returned, 2 = pending throwable
    emitter.instruction("cbnz x0, __rt_sfau_oncreate_skip");                    // a throwing onCreate still attaches in php
    emitter.instruction("ldr x9, [sp, #80]");                                   // onCreate's boolean answer
    emitter.instruction("cbnz x9, __rt_sfau_oncreate_skip");                    // truthy result → proceed with the attach
    // onCreate returned false → release the just-created instance and
    // bail. The obj had refcount 1 from __rt_new_by_name; decref drops
    // it back to zero and frees the object.
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload obj pointer for decref
    emitter.instruction("bl __rt_decref_any");                                  // release the rejected instance
    emitter.instruction("b __rt_sfau_fail");                                    // continue at target label
    emitter.label("__rt_sfau_oncreate_skip");
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload obj — onCreate's return value (or absence) replaced it

    // -- record state per direction bit --
    emitter.instruction("ldr x4, [sp, #0]");                                    // reload fd
    // A NEGATIVE DESCRIPTOR MEANS "NODE MODE". The caller wants the instance for a
    // filter chain node and must NOT also see it registered in the per-descriptor
    // tables: the runtime's rule is that a filter lives in exactly one mechanism, so
    // registering both would apply it twice on every read and write.
    emitter.instruction("tbnz x4, #63, __rt_sfau_node_mode");                   // node mode: hand back the instance, register nothing
    emitter.instruction("ldr x5, [sp, #8]");                                    // reload mode
    emitter.instruction("ldr x6, [sp, #24]");                                   // reload resolved id (u8 in the low byte)

    // mode & 1 → read direction
    emitter.instruction("tst x5, #1");                                          // STREAM_FILTER_READ bit set?
    emitter.instruction("b.eq __rt_sfau_skip_read");                            // skip read-direction state otherwise
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "x4", "x10", "x11",
    );
    emitter.instruction("str x0, [x10]");                                       // _user_filter_instances[fd].read = obj
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::ReadFilters, "x4", "x12", "x11",
    );
    emitter.instruction("strb w6, [x12]");                                      // _stream_read_filters[fd] = id (slot 0)
    emitter.label("__rt_sfau_skip_read");

    // mode & 2 → write direction
    emitter.instruction("tst x5, #2");                                          // STREAM_FILTER_WRITE bit set?
    emitter.instruction("b.eq __rt_sfau_skip_write");                           // skip write-direction state otherwise
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "x4", "x10", "x11",
    );
    emitter.instruction("str x0, [x10, #8]");                                   // _user_filter_instances[fd].write = obj
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::WriteFilters, "x4", "x12", "x11",
    );
    emitter.instruction("strb w6, [x12]");                                      // _stream_write_filters[fd] = id (slot 0)
    emitter.label("__rt_sfau_skip_write");

    emitter.instruction("ldr x9, [sp, #88]");                                   // did onCreate throw?
    emitter.instruction("cbnz x9, __rt_sfau_rethrow");                          // attach is recorded; propagate after it
    emitter.instruction("mov x0, #1");                                          // success
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller

    emitter.label("__rt_sfau_node_mode");
    emitter.instruction("ldr x9, [sp, #88]");                                   // did onCreate throw?
    emitter.instruction("cbz x9, __rt_sfau_node_return");                       // no pending hook: return the instance
    abi::emit_symbol_address(emitter, "x10", "_user_filter_pending_hook");
    emitter.instruction("mov x9, #1");                                          // the node must be linked before the throwable escapes
    emitter.instruction("str x9, [x10]");                                       // move the value
    emitter.label("__rt_sfau_node_return");
    emitter.instruction("ldr x0, [sp, #32]");                                   // the created instance, for the caller's chain node
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame
    emitter.instruction("ret");                                                 // non-zero instance doubles as the success flag

    // -- built-in fallback: stamp the descriptor slots with the built-in id --
    emitter.label("__rt_sfau_try_builtin");
    emitter.instruction("ldr x0, [sp, #32]");                                   // restore name_ptr
    emitter.instruction("ldr x1, [sp, #40]");                                   // restore name_len
    emitter.instruction("bl __rt_builtin_filter_id");                           // x0 = built-in id or 0
    emitter.instruction("cbz x0, __rt_sfau_fail_release_params");               // genuinely unknown filter name
    emitter.instruction("mov x6, x0");                                          // built-in filter id
    emitter.instruction("ldr x4, [sp, #0]");                                    // descriptor
    emitter.instruction("ldr x5, [sp, #8]");                                    // requested direction bits
    emitter.instruction("tst x5, #1");                                          // STREAM_FILTER_READ set?
    emitter.instruction("b.eq __rt_sfau_bi_skip_read");                         // branch to __rt_sfau_bi_skip_read
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::ReadFilters, "x4", "x12", "x11",
    );
    emitter.instruction("strb w6, [x12]");                                      // _stream_read_filters[fd] = built-in id
    emitter.label("__rt_sfau_bi_skip_read");
    emitter.instruction("tst x5, #2");                                          // STREAM_FILTER_WRITE set?
    emitter.instruction("b.eq __rt_sfau_bi_skip_write");                        // branch to __rt_sfau_bi_skip_write
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::WriteFilters, "x4", "x12", "x11",
    );
    emitter.instruction("strb w6, [x12]");                                      // _stream_write_filters[fd] = built-in id
    emitter.label("__rt_sfau_bi_skip_write");
    emitter.instruction("mov x0, #1");                                          // report a successful attach
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller

    // -- the registration names a class nobody declared --
    //
    // php warns TWICE here and the first sentence names both the filter and the class, so the
    // class travels out to the lowering, which knows which function to blame. Falls through into
    // the params release: this failure owes everything the other one owes.
    emitter.label("__rt_sfau_no_class");
    emitter.instruction("ldr x0, [sp, #40]");                                   // the boxed attach name no object will take
    emitter.instruction("cbz x0, __rt_sfau_no_class_named");                    // branch when the value is zero
    emitter.instruction("bl __rt_decref_any");                                  // call __rt_decref_any
    emitter.instruction("str xzr, [sp, #40]");                                  // move the value
    emitter.label("__rt_sfau_no_class_named");
    emitter.instruction("ldr x0, [sp, #24]");                                   // the resolved user-filter id
    emitter.instruction("sub x9, x0, #128");                                    // slot_index = id - USER_FILTER_ID_BASE
    abi::emit_symbol_address(emitter, "x10", "_user_filter_registry");
    emitter.instruction("add x10, x10, x9, lsl #5");                            // registry entry = base + slot_index * 32
    emitter.instruction("ldr x11, [x10, #16]");                                 // the class name the registration named
    emitter.instruction("ldr x12, [x10, #24]");                                 // load the field
    abi::emit_symbol_address(emitter, "x13", "_sfau_class_ptr");
    emitter.instruction("str x11, [x13]");                                      // move the value
    abi::emit_symbol_address(emitter, "x13", "_sfau_class_len");
    emitter.instruction("str x12, [x13]");                                      // move the value

    emitter.label("__rt_sfau_fail_release_params");
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload boxed params that were never transferred
    emitter.instruction("bl __rt_decref_any");                                  // release params before reporting attach failure
    emitter.label("__rt_sfau_fail");
    emitter.instruction("mov x0, #0");                                          // failure: unknown name or instantiation failed
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller
    emitter.label("__rt_sfau_rethrow");
    abi::emit_call_label(emitter, "__rt_rethrow_current");                     // propagate onCreate's throwable
}

/// Emits the Linux x86_64 stream runtime helper for stream filter attach user.
fn emit_stream_filter_attach_user_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_filter_attach_user ---");
    emitter.label_global("__rt_stream_filter_attach_user");

    // rbp-relative frame:
    //   [rbp - 8]  fd
    //   [rbp - 16] mode
    //   [rbp - 24] params Mixed*
    //   [rbp - 32] resolved id
    //   [rbp - 40] obj_ptr stash
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 96");                                         // helper frame (built-in fallback slots + hook request)
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save fd
    emitter.instruction("mov QWORD PTR [rbp - 16], rcx");                       // save mode
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // save boxed filter params
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // no hook has thrown yet
    abi::emit_symbol_address(emitter, "r9", "_user_filter_pending_hook");
    emitter.instruction("mov QWORD PTR [r9], 0");                               // a previous attach's pending hook does not leak in

    // -- no class has gone missing yet; see the AArch64 arm --
    abi::emit_symbol_address(emitter, "r9", "_sfau_class_ptr");
    emitter.instruction("mov QWORD PTR [r9], 0");                               // move the value

    // -- resolve filter name → id --
    // The name is preserved so an unknown user filter can still be matched
    // against the built-in table; the lowering only recognises built-ins when the
    // name is a compile-time literal.
    emitter.instruction("mov QWORD PTR [rbp - 32], rsi");                       // save name_ptr for the built-in fallback
    emitter.instruction("mov QWORD PTR [rbp - 48], rdx");                       // save name_len for the built-in fallback
    emitter.instruction("mov rdi, rsi");                                        // move name_ptr into the resolver's first arg
    emitter.instruction("mov rsi, rdx");                                        // move name_len into the resolver's second arg
    emitter.instruction("call __rt_resolve_user_filter_id");                    // rax = id or 0
    emitter.instruction("test rax, rax");                                       // unknown filter name?
    emitter.instruction("jz __rt_sfau_try_builtin_x86");                        // not a user filter: try the built-in table

    // -- the name this filter was ATTACHED under; see the AArch64 arm --
    //
    // Boxed BEFORE the id takes [rbp - 32], which is where the caller's name pointer still sits.
    // The id rides on the stack across the call rather than in a register the call may clobber,
    // through an aligned slot rather than a push, which would leave rsp off by eight.
    emitter.instruction("sub rsp, 16");                                         // adjust the value
    emitter.instruction("mov QWORD PTR [rsp], rax");                            // the resolved id
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // the name the caller asked for
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // move the value
    emitter.instruction("mov rax, 1");                                          // runtime tag 1 = string
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // it persists the bytes itself
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // the boxed attach name
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // the id back
    emitter.instruction("add rsp, 16");                                         // compute the address or sum

    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save resolved id

    // -- look up class_name in the registry slot --
    emitter.instruction("mov r9, rax");                                         // copy id into a scratch register
    emitter.instruction("sub r9, 128");                                         // slot_index = id - USER_FILTER_ID_BASE
    emitter.instruction("shl r9, 5");                                           // slot offset = slot_index * 32
    abi::emit_symbol_address(emitter, "r10", "_user_filter_registry");          // registry base
    emitter.instruction("add r10, r9");                                         // entry pointer = base + offset
    emitter.instruction("mov rax, QWORD PTR [r10 + 16]");                       // class_name pointer (loaded into the new_by_name name-ptr reg)
    emitter.instruction("mov rdx, QWORD PTR [r10 + 24]");                       // class_name length
    emitter.instruction("call __rt_new_by_name");                               // rax = obj or 0
    emitter.instruction("test rax, rax");                                       // class missing?
    emitter.instruction("jz __rt_sfau_no_class_x86");                           // name it, then fail
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the obj pointer

    // -- seed php_user_filter::$params before onCreate() observes $this --
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");       // load runtime data address
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-filter vtable
    emitter.instruction("mov r9, QWORD PTR [r11 + 32]");                        // slot 4 = params property byte offset
    emitter.instruction("test r9, r9");                                         // does the filter class expose params?
    emitter.instruction("jz __rt_sfau_params_no_slot_x86");                     // no params slot → release the unused boxed value
    emitter.instruction("mov r10, QWORD PTR [rax + r9]");                       // the inherited default cell in this slot
    emitter.instruction("mov QWORD PTR [rax + r9], 0");                         // clear it before overwriting
    emitter.instruction("test r10, r10");                                       // test the flag or mask
    emitter.instruction("jz __rt_sfau_params_store_x86");                       // no default value
    emitter.instruction("mov rax, r10");                                        // release the overwritten default
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the filter object
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class_id
    abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");
    emitter.instruction("mov r11, QWORD PTR [r11 + r10*8]");                    // per-class vtable
    emitter.instruction("mov r9, QWORD PTR [r11 + 32]");                        // params property offset
    emitter.label("__rt_sfau_params_store_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload boxed params for transfer into the object
    emitter.instruction("mov QWORD PTR [rax + r9], r10");                       // store params in the inherited public property slot
    emitter.instruction("mov QWORD PTR [rax + r9 + 8], 0");                     // clear the high word for the Mixed pointer slot
    emitter.instruction("jmp __rt_sfau_params_done_x86");                       // skip unused-params release
    emitter.label("__rt_sfau_params_no_slot_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // reload boxed params that no object slot will own
    emitter.instruction("call __rt_decref_any");                                // release params when the filter class lacks the slot
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // restore obj pointer after the release call
    emitter.label("__rt_sfau_params_done_x86");

    // -- seed php_user_filter::$filtername, also before onCreate() — see the ARM64 path. --
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-filter vtable
    emitter.instruction("mov r9, QWORD PTR [r11 + 40]");                        // slot 5 = filtername property byte offset
    emitter.instruction("test r9, r9");                                         // class without the inherited property
    emitter.instruction("jz __rt_sfau_filtername_none_x86");                    // branch to __rt_sfau_filtername_none_x86
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // the filter object
    emitter.instruction("mov r10, QWORD PTR [rax + r9]");                       // the inherited default cell in this slot
    emitter.instruction("mov QWORD PTR [rax + r9], 0");                         // clear it before overwriting
    emitter.instruction("test r10, r10");                                       // test the flag or mask
    emitter.instruction("jz __rt_sfau_filtername_store_x86");                   // no default value
    emitter.instruction("mov rax, r10");                                        // release the overwritten default
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the filter object
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class_id
    abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");
    emitter.instruction("mov r11, QWORD PTR [r11 + r10*8]");                    // per-class vtable
    emitter.instruction("mov r9, QWORD PTR [r11 + 40]");                        // filtername property offset
    emitter.label("__rt_sfau_filtername_store_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // the boxed attach name, made above
    emitter.instruction("mov QWORD PTR [rax + r9], r10");                       // store the name in the inherited slot
    emitter.instruction("mov QWORD PTR [rax + r9 + 8], 0");                     // clear the high word
    emitter.instruction("jmp __rt_sfau_filtername_done_x86");                   // branch to __rt_sfau_filtername_done_x86

    // A class without the property owns nothing, so the box has to go.
    emitter.label("__rt_sfau_filtername_none_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // move the value
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jz __rt_sfau_filtername_kept_x86");                    // branch to __rt_sfau_filtername_kept_x86
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // move the value
    emitter.label("__rt_sfau_filtername_kept_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // the object the code below reads
    emitter.label("__rt_sfau_filtername_done_x86");

    // -- onCreate() lifecycle hook (vtable slot 1) — see ARM64 path. --
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");       // load runtime data address
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-filter vtable
    emitter.instruction("mov r11, QWORD PTR [r11 + 8]");                        // slot 1 = onCreate
    emitter.instruction("test r11, r11");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_sfau_oncreate_skip_x86");                      // method absent → skip the hook
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // request.method
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // newly created instance
    emitter.instruction("mov QWORD PTR [rbp - 72], r10");                       // request.$this
    emitter.instruction("lea rdi, [rbp - 64]");                                 // hand the request to the protected wrapper
    abi::emit_call_label(emitter, "__rt_user_filter_call_oncreate_protected");
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // 0 = returned, 2 = pending throwable
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jnz __rt_sfau_oncreate_skip_x86");                     // a throwing onCreate still attaches in php
    emitter.instruction("mov r10, QWORD PTR [rbp - 80]");                       // onCreate's boolean answer
    emitter.instruction("test r10, r10");                                       // check whether the runtime value is zero
    emitter.instruction("jnz __rt_sfau_oncreate_skip_x86");                     // truthy result → proceed
    // onCreate returned false → release the obj and bail without
    // touching any registry state.
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload obj pointer
    emitter.instruction("call __rt_decref_any");                                // call runtime helper
    emitter.instruction("jmp __rt_sfau_fail_x86");                              // continue at target label
    emitter.label("__rt_sfau_oncreate_skip_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload obj — onCreate call replaced it

    // -- record state per direction bit --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload fd
    // See the AArch64 counterpart: a negative descriptor means the caller wants the
    // instance for a chain node and no per-descriptor registration.
    emitter.instruction("test rdi, rdi");                                       // node mode is signalled by a negative descriptor
    emitter.instruction("js __rt_sfau_node_mode_x86");                          // hand back the instance, register nothing
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload mode
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // reload resolved id (u8 in the low byte)

    // mode & 1 → read direction
    emitter.instruction("test rsi, 1");                                         // STREAM_FILTER_READ bit set?
    emitter.instruction("jz __rt_sfau_skip_read_x86");                          // skip read-direction state otherwise
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "rdi", "r9", "r10",
    );
    emitter.instruction("mov QWORD PTR [r9], rax");                             // _user_filter_instances[fd].read = obj
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::ReadFilters, "rdi", "r11", "r10",
    );
    emitter.instruction("mov BYTE PTR [r11], dl");                              // _stream_read_filters[fd] = id (slot 0)
    emitter.label("__rt_sfau_skip_read_x86");

    // mode & 2 → write direction
    emitter.instruction("test rsi, 2");                                         // STREAM_FILTER_WRITE bit set?
    emitter.instruction("jz __rt_sfau_skip_write_x86");                         // skip write-direction state otherwise
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "rdi", "r9", "r10",
    );
    emitter.instruction("mov QWORD PTR [r9 + 8], rax");                         // _user_filter_instances[fd].write = obj
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::WriteFilters, "rdi", "r11", "r10",
    );
    emitter.instruction("mov BYTE PTR [r11], dl");                              // _stream_write_filters[fd] = id (slot 0)
    emitter.label("__rt_sfau_skip_write_x86");

    emitter.instruction("cmp QWORD PTR [rbp - 88], 0");                         // did onCreate throw?
    emitter.instruction("jne __rt_sfau_rethrow_x86");                           // attach is recorded; propagate after it
    emitter.instruction("mov eax, 1");                                          // success
    emitter.instruction("mov rsp, rbp");                                        // release the frame from rbp so its size lives in one place
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller

    emitter.label("__rt_sfau_node_mode_x86");
    emitter.instruction("cmp QWORD PTR [rbp - 88], 0");                         // did onCreate throw?
    emitter.instruction("je __rt_sfau_node_return_x86");                        // no pending hook: return the instance
    abi::emit_symbol_address(emitter, "r9", "_user_filter_pending_hook");
    emitter.instruction("mov QWORD PTR [r9], 1");                               // the node must be linked before the throwable escapes
    emitter.label("__rt_sfau_node_return_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // the created instance, for the caller's chain node
    emitter.instruction("mov rsp, rbp");                                        // release the frame from rbp so its size lives in one place
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // non-zero instance doubles as the success flag

    // -- built-in fallback: stamp the descriptor slots with the built-in id --
    emitter.label("__rt_sfau_try_builtin_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // restore name_ptr
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // restore name_len
    emitter.instruction("call __rt_builtin_filter_id");                         // rax = built-in id or 0
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jz __rt_sfau_fail_release_params_x86");                // genuinely unknown filter name
    emitter.instruction("mov rdx, rax");                                        // built-in filter id
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // descriptor
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // requested direction bits
    emitter.instruction("test rcx, 1");                                         // STREAM_FILTER_READ set?
    emitter.instruction("jz __rt_sfau_bi_skip_read_x86");                       // branch to __rt_sfau_bi_skip_read_x86
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::ReadFilters, "rdi", "r11", "r10",
    );
    emitter.instruction("mov BYTE PTR [r11], dl");                              // _stream_read_filters[fd] = built-in id
    emitter.label("__rt_sfau_bi_skip_read_x86");
    emitter.instruction("test rcx, 2");                                         // STREAM_FILTER_WRITE set?
    emitter.instruction("jz __rt_sfau_bi_skip_write_x86");                      // branch to __rt_sfau_bi_skip_write_x86
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::WriteFilters, "rdi", "r11", "r10",
    );
    emitter.instruction("mov BYTE PTR [r11], dl");                              // _stream_write_filters[fd] = built-in id
    emitter.label("__rt_sfau_bi_skip_write_x86");
    emitter.instruction("mov eax, 1");                                          // report a successful attach
    emitter.instruction("leave");                                               // restore rbp + rsp
    emitter.instruction("ret");                                                 // return to the caller

    // -- the registration names a class nobody declared; see the AArch64 arm --
    emitter.label("__rt_sfau_no_class_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // the boxed attach name no object will take
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jz __rt_sfau_no_class_named_x86");                     // branch to __rt_sfau_no_class_named_x86
    emitter.instruction("call __rt_decref_any");                                // call __rt_decref_any
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // move the value
    emitter.label("__rt_sfau_no_class_named_x86");
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // the resolved user-filter id
    emitter.instruction("sub r9, 128");                                         // slot_index = id - USER_FILTER_ID_BASE
    emitter.instruction("shl r9, 5");                                           // slot offset = slot_index * 32
    abi::emit_symbol_address(emitter, "r10", "_user_filter_registry");
    emitter.instruction("add r10, r9");                                         // registry entry
    emitter.instruction("mov r11, QWORD PTR [r10 + 16]");                       // the class name the registration named
    abi::emit_symbol_address(emitter, "r9", "_sfau_class_ptr");
    emitter.instruction("mov QWORD PTR [r9], r11");                             // move the value
    emitter.instruction("mov r11, QWORD PTR [r10 + 24]");                       // move the value
    abi::emit_symbol_address(emitter, "r9", "_sfau_class_len");
    emitter.instruction("mov QWORD PTR [r9], r11");                             // move the value

    emitter.label("__rt_sfau_fail_release_params_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // reload boxed params that were never transferred
    emitter.instruction("call __rt_decref_any");                                // release params before reporting attach failure
    emitter.label("__rt_sfau_fail_x86");
    emitter.instruction("xor eax, eax");                                        // failure
    emitter.instruction("mov rsp, rbp");                                        // release the frame from rbp so its size lives in one place
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller
    emitter.label("__rt_sfau_rethrow_x86");
    abi::emit_call_label(emitter, "__rt_rethrow_current");                     // propagate onCreate's throwable
}

/// `__rt_apply_user_stream_filter`: dispatch helper invoked from
/// `__rt_apply_stream_filter` when the per-fd filter id is in the user
/// range (>= 128). Resolves the cached instance from
/// `_user_filter_instances[fd*2 + dir]`, locates the class's filter
/// method through `_user_filter_vtable_<class_id>` slot 0, and invokes
/// `filter($this, string)` via the standard elephc method ABI.
///
/// Input:  AArch64 x0=fd x1=buf_ptr x2=buf_len x3=dir (0=read, 1=write).
///         x86_64  rdi=fd rsi=buf_ptr rdx=buf_len rcx=dir.
/// Output: x1/x2 (rax/rdx on x86_64) hold the post-filter string — the
///         same pair the method returned. When the instance or method
///         is absent the helper passes through `(buf_ptr, buf_len)`
///         unchanged so the caller's write/read sees the raw buffer.
pub fn emit_apply_user_stream_filter(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_apply_user_stream_filter_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: apply_user_stream_filter ---");
    emitter.label_global("__rt_apply_user_stream_filter");

    // -- look up the cached instance: one 16-byte (read, write) pair per descriptor --
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "x0", "x5", "x4",
    );
    emitter.instruction("add x5, x5, x3, lsl #3");                              // entry + direction * 8
    emitter.instruction("ldr x0, [x5]");                                        // obj = instances[slot] (loaded into the method's $this register)
    emitter.instruction("b __rt_apply_user_filter_obj");                        // dispatch on the instance; x1/x2 already hold the buffer pair

    // The instance-keyed half is its own entry point so a FILTER CHAIN NODE, which
    // stores the `php_user_filter` in its state rather than in the per-descriptor
    // table, can dispatch the very same way. The lookup above is a leaf sequence, so
    // the branch here costs nothing and both callers share one dispatch body.
    emitter.blank();
    emitter.comment("--- runtime: apply_user_filter_obj (instance-keyed dispatch) ---");
    emitter.label_global("__rt_apply_user_filter_obj");
    emitter.instruction("sub sp, sp, #16");                                     // helper frame
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("cbz x0, __rt_aufs_passthrough");                       // no instance attached → pass the buffer through unchanged

    // -- look up the filter() method pointer in the class's user-filter vtable --
    emitter.instruction("ldr x6, [x0]");                                        // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "x7", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x7, [x7, x6, lsl #3]");                            // per-class user-filter vtable
    emitter.instruction("ldr x8, [x7]");                                        // slot 0 = filter() method pointer
    emitter.instruction("cbz x8, __rt_aufs_passthrough");                       // class did not implement filter() → pass through

    // -- check slot 3 (arity flag). 1 = PHP-canonical 4-arg brigade dispatch.
    emitter.instruction("ldr x9, [x7, #24]");                                   // slot 3 = brigade-arity flag (0 = simple-string, 1 = brigade)
    emitter.instruction("cbz x9, __rt_aufs_simple_probe");                      // flag=0 → the simple-string path, if this walk wants it
    emitter.instruction("mov x3, x8");                                          // method_ptr → 4th arg of brigade_invoke
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore caller frame before tail-call
    emitter.instruction("add sp, sp, #16");                                     // release this helper's frame
    emitter.instruction("b __rt_user_filter_brigade_invoke");                   // tail-call the brigade dispatcher with (x0=obj, x1=buf, x2=len, x3=method)

    // A FLUSH has nothing to say to the simple `filter(string)` form. That form is elephc's own
    // convenience — php's `filter()` takes four arguments and refuses a `string $data` signature
    // with a TypeError — so it has no notion of being flushed, and `__rt_filter_node_closing_flush`
    // already skips it for the same reason. Handing it the empty buffer made a filter that
    // PREFIXES its input emit its prefix again: `>>x` became `>>x>>` the moment `rewind()` learned
    // to flush the write chain.
    emitter.label("__rt_aufs_simple_probe");
    abi::emit_load_symbol_to_reg(emitter, "x9", "_user_filter_flush_only", 0);
    emitter.instruction("cbz x9, __rt_aufs_simple");                            // an ordinary write: run it
    emitter.instruction("b __rt_aufs_passthrough");                             // a flush walk: leave it alone

    emitter.label("__rt_aufs_simple");
    // -- copy the input bytes into _stream_filter_buf so the method's concat_buf
    //    writes don't overlap with its input (the fread path's bytes live in
    //    concat_buf, and the method's prologue typically rewinds _concat_off). --
    // The input itself may exceed the static 64 KiB block, so reserve room for the whole copy
    // first: the growable staging buffer migrates to the heap and hands back its base.
    emitter.instruction("stp x1, x2, [sp, #-16]!");                             // keep the input pair across the reservation
    emitter.instruction("stp x0, x8, [sp, #-16]!");                             // and `$this` and the method pointer (both caller-saved)
    emitter.instruction("mov x0, x2");                                          // capacity the copy needs
    emitter.instruction("mov x1, #0");                                          // nothing staged yet
    abi::emit_call_label(emitter, "__rt_stream_filter_out_reserve");
    emitter.instruction("mov x9, x0");                                          // the staging base to copy into
    emitter.instruction("ldp x0, x8, [sp], #16");                               // `$this` and the method pointer again
    emitter.instruction("ldp x1, x2, [sp], #16");                               // the input pair again
    emitter.instruction("mov x10, #0");                                         // byte copy index
    emitter.label("__rt_aufs_copy");
    emitter.instruction("cmp x10, x2");                                         // copied every byte?
    emitter.instruction("b.ge __rt_aufs_copy_done");                            // full input copied
    emitter.instruction("ldrb w11, [x1, x10]");                                 // load a source byte
    emitter.instruction("strb w11, [x9, x10]");                                 // store into the isolated scratch buffer
    emitter.instruction("add x10, x10, #1");                                    // advance the copy index
    emitter.instruction("b __rt_aufs_copy");                                    // continue copying
    emitter.label("__rt_aufs_copy_done");
    emitter.instruction("mov x1, x9");                                          // method receives the scratch-buffer pointer as its $data ptr

    // -- call filter($this=x0, string=x1/x2) → returns string in x1/x2 --
    emitter.instruction("blr x8");                                              // invoke the user filter method
    // The METHOD RETURN IS ACQUIRED: `return $this->buf;` increfs the property string, so this
    // frame owns the result. Copy it into the staging buffer and release the original — the
    // chain's contract is a BORROWED pair, which is why returning it directly leaked one string
    // per dispatch (24 bytes for a two-byte filter).
    emitter.instruction("stp x1, x2, [sp, #-16]!");                             // keep the owned result pair
    emitter.instruction("mov x0, x2");                                          // capacity the copy needs
    emitter.instruction("mov x1, #0");                                          // nothing staged yet
    abi::emit_call_label(emitter, "__rt_stream_filter_out_reserve");
    emitter.instruction("mov x9, x0");                                          // the staging base
    emitter.instruction("ldp x1, x2, [sp], #16");                               // the owned result pair again
    emitter.instruction("mov x10, #0");                                         // copy index
    emitter.label("__rt_aufs_copy_result");
    emitter.instruction("cmp x10, x2");                                         // copied every byte?
    emitter.instruction("b.ge __rt_aufs_copied_result");                        // full result copied
    emitter.instruction("ldrb w11, [x1, x10]");                                 // load a result byte
    emitter.instruction("strb w11, [x9, x10]");                                 // store it in staging
    emitter.instruction("add x10, x10, #1");                                    // advance the copy index
    emitter.instruction("b __rt_aufs_copy_result");                             // continue copying
    emitter.label("__rt_aufs_copied_result");
    emitter.instruction("mov x0, x1");                                          // the owned result string
    emitter.instruction("stp x9, x2, [sp, #-16]!");                             // keep the staging pair across the release
    abi::emit_call_label(emitter, "__rt_decref_any");                           // drop this frame's reference to the result
    emitter.instruction("ldp x1, x2, [sp], #16");                               // the borrowed staging pair
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the post-filter string in x1/x2

    emitter.label("__rt_aufs_passthrough");
    // x1/x2 already hold the original buf/len; nothing to do.
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the original buf/len unchanged
}

/// Emits the Linux x86_64 stream runtime helper for apply user stream filter.
fn emit_apply_user_stream_filter_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: apply_user_stream_filter ---");
    emitter.label_global("__rt_apply_user_stream_filter");

    // -- look up the cached instance: one 16-byte (read, write) pair per descriptor --
    crate::codegen_support::fd_tables::emit_fd_slot_address(
        emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "rdi", "r9", "r10",
    );
    emitter.instruction("lea r9, [r9 + rcx * 8]");                              // entry + direction * 8
    emitter.instruction("mov rdi, QWORD PTR [r9]");                             // obj = instances[slot]
    emitter.instruction("jmp __rt_apply_user_filter_obj");                      // dispatch on the instance; the buffer pair is already in place

    // See the AArch64 counterpart: the instance-keyed half is its own entry point so a
    // filter chain node can dispatch the same way from its stored `php_user_filter`.
    emitter.blank();
    emitter.comment("--- runtime: apply_user_filter_obj (instance-keyed dispatch) ---");
    emitter.label_global("__rt_apply_user_filter_obj");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("test rdi, rdi");                                       // any instance attached?
    emitter.instruction("jz __rt_aufs_passthrough_x86");                        // no instance → pass the buffer through unchanged

    // -- look up the filter() method pointer in the class's user-filter vtable --
    emitter.instruction("mov r11, QWORD PTR [rdi]");                            // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "r10", "_user_filter_vtable_ptrs");       // load runtime data address
    emitter.instruction("mov r10, QWORD PTR [r10 + r11 * 8]");                  // per-class user-filter vtable
    emitter.instruction("mov r8, QWORD PTR [r10]");                             // slot 0 = filter() method pointer
    emitter.instruction("test r8, r8");                                         // class did not implement filter()?
    emitter.instruction("jz __rt_aufs_passthrough_x86");                        // pass through if so
    // -- slot 3 (arity flag): non-zero means PHP-canonical 4-arg brigade dispatch.
    emitter.instruction("mov r9, QWORD PTR [r10 + 24]");                        // slot 3 = brigade arity flag
    emitter.instruction("test r9, r9");                                         // check whether the runtime value is zero
    emitter.instruction("jz __rt_aufs_simple_probe_x");                         // 0 → the simple-string path, if this walk wants it
    emitter.instruction("mov rcx, r8");                                         // method_ptr → SysV 4th arg of brigade_invoke
    // brigade_invoke takes (rdi=$this, rsi=buf, rdx=len, rcx=method); rdi/rsi/rdx already hold the right values.
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("jmp __rt_user_filter_brigade_invoke");                 // tail-call into the brigade dispatcher

    // See the AArch64 counterpart: a flush walk skips the simple form entirely.
    emitter.label("__rt_aufs_simple_probe_x");
    abi::emit_load_symbol_to_reg(emitter, "r9", "_user_filter_flush_only", 0);
    emitter.instruction("test r9, r9");                                         // test the flag or mask
    emitter.instruction("jz __rt_aufs_simple_x");                               // an ordinary write: run it
    emitter.instruction("jmp __rt_aufs_passthrough_x86");                       // a flush walk: leave it alone

    emitter.label("__rt_aufs_simple_x");
    emitter.instruction("mov r10, r8");                                         // existing simple-string path expects the method ptr in r10
    // -- copy the input bytes into _stream_filter_buf so the method's concat_buf
    //    writes don't overlap with its input (fread bytes live in concat_buf and
    //    the method's prologue typically rewinds _concat_off). --
    emitter.instruction("push r10");                                            // save filter method ptr across the copy loop
    emitter.instruction("push rdi");                                            // save $this across the copy loop
    // See the AArch64 arm: reserve room for the whole input before copying it into staging.
    emitter.instruction("push rsi");                                            // keep the input pointer across the reservation
    emitter.instruction("push rdx");                                            // keep the input length too
    emitter.instruction("mov rax, rdx");                                        // capacity the copy needs
    emitter.instruction("xor esi, esi");                                        // nothing staged yet
    abi::emit_call_label(emitter, "__rt_stream_filter_out_reserve");
    emitter.instruction("pop rdx");                                             // the input length again
    emitter.instruction("pop rsi");                                             // the input pointer again
    emitter.instruction("mov r10, rax");                                        // the staging base to copy into
    emitter.instruction("xor r9, r9");                                          // byte copy index
    emitter.label("__rt_aufs_copy_x86");
    emitter.instruction("cmp r9, rdx");                                         // copied every byte?
    emitter.instruction("jge __rt_aufs_copy_done_x86");                         // full input copied
    emitter.instruction("movzx r11d, BYTE PTR [rsi + r9]");                     // load a source byte
    emitter.instruction("mov BYTE PTR [r10 + r9], r11b");                       // store into the isolated scratch buffer
    emitter.instruction("inc r9");                                              // advance the copy index
    emitter.instruction("jmp __rt_aufs_copy_x86");                              // continue copying
    emitter.label("__rt_aufs_copy_done_x86");
    emitter.instruction("mov rsi, r10");                                        // method receives the scratch-buffer pointer as its $data ptr
    emitter.instruction("pop rdi");                                             // restore $this
    emitter.instruction("pop r10");                                             // restore filter method ptr

    // -- call filter($this=rdi, string=rsi/rdx) → returns string in rax/rdx --
    emitter.instruction("call r10");                                            // invoke the user filter method
    // See the AArch64 arm: the method return is acquired, so copy it into staging and release it.
    emitter.instruction("push rax");                                            // keep the owned result pointer
    emitter.instruction("push rdx");                                            // and its length
    emitter.instruction("mov rax, rdx");                                        // capacity the copy needs
    emitter.instruction("xor esi, esi");                                        // nothing staged yet
    abi::emit_call_label(emitter, "__rt_stream_filter_out_reserve");
    emitter.instruction("mov r8, rax");                                         // the staging base
    emitter.instruction("pop rdx");                                             // the result length again
    emitter.instruction("pop rax");                                             // the result pointer again
    emitter.instruction("xor r9, r9");                                          // copy index
    emitter.label("__rt_aufs_copy_result_x86");
    emitter.instruction("cmp r9, rdx");                                         // copied every byte?
    emitter.instruction("jge __rt_aufs_copied_result_x86");                     // full result copied
    emitter.instruction("movzx r11d, BYTE PTR [rax + r9]");                     // load a result byte
    emitter.instruction("mov BYTE PTR [r8 + r9], r11b");                        // store it in staging
    emitter.instruction("inc r9");                                              // advance the copy index
    emitter.instruction("jmp __rt_aufs_copy_result_x86");                       // continue copying
    emitter.label("__rt_aufs_copied_result_x86");
    emitter.instruction("push r8");                                             // keep the staging base across the release
    emitter.instruction("push rdx");                                            // and its length
    abi::emit_call_label(emitter, "__rt_decref_any");                           // rax is the owned result: drop it
    emitter.instruction("pop rdx");                                             // the staged length
    emitter.instruction("pop rax");                                             // the staging base
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the borrowed staging pair

    emitter.label("__rt_aufs_passthrough_x86");
    // rsi=buf, rdx=len; expose them as the elephc string-result pair.
    emitter.instruction("mov rax, rsi");                                        // copy buf pointer into the string-result ptr register
    // rdx already holds the length in the string-result len register.
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the original buf/len unchanged
}

/// Emits the Linux x86_64 stream runtime helper for resolve user filter id.
fn emit_resolve_user_filter_id_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: resolve_user_filter_id ---");
    emitter.label_global("__rt_resolve_user_filter_id");

    abi::emit_symbol_address(emitter, "r8", "_user_filter_registry");           // registry base
    emitter.instruction("xor r9, r9");                                          // filter slot index
    emitter.label("__rt_rufi_scan_x86");
    emitter.instruction(&format!("cmp r9, {}", USER_FILTER_REGISTRATIONS_CAP)); // scanned every registry slot?
    emitter.instruction("jge __rt_rufi_miss_x86");                              // no match found
    emitter.instruction("mov r10, r9");                                         // copy the slot index for scaling
    emitter.instruction("shl r10, 5");                                          // slot offset = index * 32
    emitter.instruction("add r10, r8");                                         // slot base = table + offset
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // stored filter-name pointer
    emitter.instruction("test rax, rax");                                       // is this slot empty?
    emitter.instruction("jz __rt_rufi_next_x86");                               // skip empty slots
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");                        // stored filter-name length
    emitter.instruction("test r11, r11");                                       // test the flag or mask
    emitter.instruction("jz __rt_rufi_next_x86");                               // an empty registration matches nothing
    // See the AArch64 arm: a registered name ending in `*` answers for the whole family.
    emitter.instruction("lea r8, [r11 - 1]");                                   // the prefix a `*` would stand for
    emitter.instruction("movzx edx, BYTE PTR [rax + r8]");                      // the registration's last byte
    emitter.instruction("cmp dl, 0x2A");                                        // '*'
    emitter.instruction("je __rt_rufi_prefix_x86");                             // a family: match what comes before it
    emitter.instruction("cmp r11, rsi");                                        // an exact name: the lengths must agree
    emitter.instruction("jne __rt_rufi_next_x86");                              // branch to __rt_rufi_next_x86
    emitter.instruction("mov r8, r11");                                         // compare all of it
    emitter.instruction("jmp __rt_rufi_bytes_x86");                             // branch to __rt_rufi_bytes_x86
    emitter.label("__rt_rufi_prefix_x86");
    emitter.instruction("cmp rsi, r8");                                         // the request must carry the whole prefix
    emitter.instruction("jl __rt_rufi_next_x86");                               // branch to __rt_rufi_next_x86

    // -- compare the bytes that have to agree --
    emitter.label("__rt_rufi_bytes_x86");
    emitter.instruction("xor rcx, rcx");                                        // byte compare index
    emitter.label("__rt_rufi_cmp_x86");
    emitter.instruction("cmp rcx, r8");                                         // compared every byte that matters?
    emitter.instruction("jge __rt_rufi_match_x86");                             // bytes fully match
    emitter.instruction("movzx edx, BYTE PTR [rax + rcx]");                     // stored byte
    emitter.instruction("movzx r11d, BYTE PTR [rdi + rcx]");                    // input byte
    emitter.instruction("cmp dl, r11b");                                        // do the bytes differ?
    emitter.instruction("jne __rt_rufi_next_x86");                              // mismatch — try the next slot
    emitter.instruction("inc rcx");                                             // advance the byte cursor
    emitter.instruction("jmp __rt_rufi_cmp_x86");                               // continue comparing

    emitter.label("__rt_rufi_match_x86");
    emitter.instruction("lea rax, [r9 + 128]");                                 // return USER_FILTER_ID_BASE + slot_index
    emitter.instruction("ret");                                                 // return the resolved id

    emitter.label("__rt_rufi_next_x86");
    emitter.instruction("inc r9");                                              // advance the slot index
    emitter.instruction("jmp __rt_rufi_scan_x86");                              // continue scanning

    emitter.label("__rt_rufi_miss_x86");
    emitter.instruction("xor eax, eax");                                        // return 0 for unknown filter name
    emitter.instruction("ret");                                                 // return to the caller
}

/// `__rt_user_filter_release_fd`: for an fd that's about to be closed
/// or filter-removed, run `onClose()` on every attached user-filter
/// instance and clear the per-direction registry. Called by both
/// `fclose()` and `stream_filter_remove()` so they share one code path.
///
/// Input:  AArch64 x0 = fd; x86_64 rdi = fd.
/// Output: nothing (returns to caller). x0/rax preserved.
pub fn emit_user_filter_release_fd(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_user_filter_release_fd_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: user_filter_release_fd ---");
    emitter.label_global("__rt_user_filter_release_fd");

    // Frame: 32 bytes — saved fd + x29/x30.
    emitter.instruction("sub sp, sp, #32");                                     // allocate runtime stack frame
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish runtime frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save fd across the onClose calls

    for dir in 0..2usize {
        let skip = format!("__rt_ufrf_dir{}_skip", dir);
        let no_method = format!("__rt_ufrf_dir{}_no_method", dir);
        emitter.instruction("ldr x0, [sp, #0]");                                // fd
        crate::codegen_support::fd_tables::emit_fd_slot_address(
            emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "x0", "x9", "x10",
        );
        emitter.instruction(&format!("ldr x11, [x9, #{}]", dir * 8));           // obj at instances[fd].direction
        emitter.instruction(&format!("cbz x11, {}", skip));                     // no instance attached → skip
        emitter.instruction("str x11, [sp, #8]");                               // keep the instance for its release after onClose
        // Look up onClose method (vtable slot 2 = offset 16).
        emitter.instruction("ldr x12, [x11]");                                  // class_id at obj head
        abi::emit_symbol_address(emitter, "x13", "_user_filter_vtable_ptrs");
        emitter.instruction("ldr x13, [x13, x12, lsl #3]");                     // per-class vtable
        emitter.instruction("ldr x14, [x13, #16]");                             // slot 2 = onClose method ptr
        emitter.instruction(&format!("cbz x14, {}", no_method));                // method absent → just clear the slot
        emitter.instruction("mov x0, x11");                                     // $this for the call
        emitter.instruction("blr x14");                                         // call onClose($this) — return discarded
        emitter.label(&no_method);
        // Release the inherited property cells before the instance itself. The user-class
        // teardown does not walk the inline php_user_filter slots.
        for (slot, base) in [(32usize, "__rt_ufrf_params_done"), (40, "__rt_ufrf_name_done"), (48, "__rt_ufrf_stream_done")] {
            let skip = format!("{base}_{dir}");
            emitter.instruction("ldr x9, [sp, #8]");                            // the filter instance
            emitter.instruction("ldr x10, [x9]");                               // class_id
            abi::emit_symbol_address(emitter, "x11", "_user_filter_vtable_ptrs");
            emitter.instruction("ldr x11, [x11, x10, lsl #3]");                 // per-class vtable
            emitter.instruction(&format!("ldr x12, [x11, #{slot}]"));           // this property's byte offset
            emitter.instruction(&format!("cbz x12, {skip}"));                   // class declares no such slot
            emitter.instruction("ldr x0, [x9, x12]");                           // the slot's Mixed cell
            emitter.instruction("str xzr, [x9, x12]");                          // clear before releasing
            emitter.instruction(&format!("cbz x0, {skip}"));                    // already null
            abi::emit_call_label(emitter, "__rt_decref_mixed");
            emitter.label(&skip);
        }
        // The table held the only reference to the instance: onClose has run, so release it.
        emitter.instruction("ldr x0, [sp, #8]");                                // the instance this direction owned
        abi::emit_call_label(emitter, "__rt_decref_any");                      // run the destructor and free the object
        // Clear the instance slot now that onClose has run (or was absent).
        emitter.instruction("ldr x0, [sp, #0]");                                // reload fd (clobbered by the call)
        crate::codegen_support::fd_tables::emit_fd_slot_address(
            emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "x0", "x9", "x10",
        );
        emitter.instruction(&format!("str xzr, [x9, #{}]", dir * 8));           // clear this direction's instance
        emitter.label(&skip);
    }

    emitter.instruction("ldr x0, [sp, #0]");                                    // restore caller's x0 = fd
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release runtime stack frame
    emitter.instruction("ret");                                                 // return to caller

    // -- instance-keyed onClose, for a filter that lives on the chain --
    // A user filter carried by a chain node has no entry in `_user_filter_instances`,
    // so the per-descriptor sweep above can never reach it. `onClose()` still has to
    // fire exactly once when its stream closes, which is what the chain teardown calls.
    emitter.blank();
    emitter.comment("--- runtime: user_filter_release_obj (instance-keyed onClose) ---");
    emitter.label_global("__rt_user_filter_release_obj");
    emitter.instruction("cbz x0, __rt_ufro_done");                              // no instance: nothing to close
    emitter.instruction("sub sp, sp, #96");                                     // frame for the protected onClose call and the instance
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // the node's instance, released after onClose
    emitter.instruction("str xzr, [sp, #56]");                                  // no hook has thrown yet
    abi::emit_load_symbol_to_reg(emitter, "x9", "_stream_close_silent", 0);
    emitter.instruction("cbnz x9, __rt_ufro_no_method");                        // abandoned stream: release the instance without onClose
    abi::emit_load_symbol_to_reg(emitter, "x9", "_exc_value", 0);
    emitter.instruction("cbnz x9, __rt_ufro_no_method");                        // an exception is unwinding: php skips onClose
    emitter.instruction("ldr x12, [x0]");                                       // class_id at obj head
    abi::emit_symbol_address(emitter, "x13", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x13, [x13, x12, lsl #3]");                         // per-class vtable
    emitter.instruction("ldr x14, [x13, #16]");                                 // slot 2 = onClose method ptr
    emitter.instruction("cbz x14, __rt_ufro_no_method");                        // method absent → nothing to call
    emitter.instruction("str x14, [sp, #32]");                                  // request.method
    emitter.instruction("ldr x9, [sp, #0]");                                    // the instance
    emitter.instruction("str x9, [sp, #40]");                                   // request.$this
    emitter.instruction("add x0, sp, #32");                                     // hand the request to the protected wrapper
    abi::emit_call_label(emitter, "__rt_user_filter_call_onclose_protected");
    emitter.instruction("str x0, [sp, #56]");                                   // 0 = returned, 2 = pending throwable
    emitter.label("__rt_ufro_no_method");
    // php_user_filter declares $params, $filtername and $stream; their per-instance Mixed
    // cells own an array, a string and a resource box. The user-class teardown does not walk
    // those inline slots, so release each through the class vtable before the object itself.
    for (slot, skip) in [(32usize, "__rt_ufro_params_done"), (40, "__rt_ufro_name_done"), (48, "__rt_ufro_stream_done")] {
        emitter.instruction("ldr x9, [sp, #0]");                                // the filter instance
        emitter.instruction("ldr x10, [x9]");                                   // class_id
        abi::emit_symbol_address(emitter, "x11", "_user_filter_vtable_ptrs");
        emitter.instruction("ldr x11, [x11, x10, lsl #3]");                     // per-class user-filter vtable
        emitter.instruction(&format!("ldr x12, [x11, #{slot}]"));               // this property's byte offset
        emitter.instruction(&format!("cbz x12, {skip}"));                       // class declares no such slot
        emitter.instruction("ldr x0, [x9, x12]");                               // the slot's Mixed cell
        emitter.instruction("str xzr, [x9, x12]");                              // clear before releasing
        emitter.instruction(&format!("cbz x0, {skip}"));                        // already null
        abi::emit_call_label(emitter, "__rt_decref_mixed");
        emitter.label(skip);
    }
    emitter.instruction("ldr x0, [sp, #0]");                                    // the instance the node owned
    abi::emit_call_label(emitter, "__rt_decref_any");                          // run the destructor and free it
    emitter.instruction("ldr x9, [sp, #56]");                                   // did onClose throw?
    emitter.instruction("cbz x9, __rt_ufro_return");                            // no throwable: return normally
    // fclose() must still finish closing the descriptor and freeing the stream state before
    // the throwable leaves; the close lowering calls the pending-hook helper afterwards.
    abi::emit_symbol_address(emitter, "x10", "_user_filter_pending_hook");
    emitter.instruction("mov x9, #1");                                          // move the value
    emitter.instruction("str x9, [x10]");                                       // move the value
    emitter.label("__rt_ufro_return");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame
    emitter.label("__rt_ufro_done");
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the Linux x86_64 stream runtime helper for user filter release fd.
fn emit_user_filter_release_fd_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: user_filter_release_fd ---");
    emitter.label_global("__rt_user_filter_release_fd");

    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish runtime frame pointer
    emitter.instruction("sub rsp, 16");                                         // allocate runtime stack frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save fd

    for dir in 0..2usize {
        let skip = format!("__rt_ufrf_dir{}_skip_x86", dir);
        let no_method = format!("__rt_ufrf_dir{}_no_method_x86", dir);
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // fd
        crate::codegen_support::fd_tables::emit_fd_slot_address(
            emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "rdi", "r9", "r10",
        );
        emitter.instruction(&format!("mov r11, QWORD PTR [r9 + {}]", dir * 8)); // obj
        emitter.instruction("test r11, r11");                                   // check whether the runtime value is zero
        emitter.instruction(&format!("jz {}", skip));                           // branch when the checked value is zero or equal
        emitter.instruction("mov QWORD PTR [rbp - 16], r11");                   // keep the instance for its release after onClose
        emitter.instruction("mov r12, QWORD PTR [r11]");                        // class_id
        abi::emit_symbol_address(emitter, "r13", "_user_filter_vtable_ptrs");   // load runtime data address
        emitter.instruction("mov r13, QWORD PTR [r13 + r12 * 8]");              // vtable
        emitter.instruction("mov r14, QWORD PTR [r13 + 16]");                   // slot 2 = onClose
        emitter.instruction("test r14, r14");                                   // check whether the runtime value is zero
        emitter.instruction(&format!("jz {}", no_method));                      // branch when the checked value is zero or equal
        emitter.instruction("mov rdi, r11");                                    // $this
        emitter.instruction("call r14");                                        // call external helper
        emitter.label(&no_method);
        // See the AArch64 arm: release the inherited php_user_filter property cells first.
        for (slot, base) in [(32usize, "__rt_ufrf_params_done_x86"), (40, "__rt_ufrf_name_done_x86"), (48, "__rt_ufrf_stream_done_x86")] {
            let skip = format!("{base}_{dir}");
            emitter.instruction("mov r9, QWORD PTR [rbp - 16]");                // the filter instance
            emitter.instruction("mov r10, QWORD PTR [r9]");                     // class_id
            abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");
            emitter.instruction("mov r11, QWORD PTR [r11 + r10*8]");            // per-class vtable
            emitter.instruction(&format!("mov r10, QWORD PTR [r11 + {slot}]")); // this property's byte offset
            emitter.instruction(&format!("test r10, r10"));                     // test the flag or mask
            emitter.instruction(&format!("jz {skip}"));                         // class declares no such slot
            emitter.instruction("mov rax, QWORD PTR [r9 + r10]");               // the slot's Mixed cell
            emitter.instruction("mov QWORD PTR [r9 + r10], 0");                 // clear before releasing
            emitter.instruction("test rax, rax");                               // test the flag or mask
            emitter.instruction(&format!("jz {skip}"));                         // already null
            abi::emit_call_label(emitter, "__rt_decref_mixed");
            emitter.label(&skip);
        }
        // The table held the only reference to the instance: onClose has run, so release it.
        emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                   // the instance this direction owned
        abi::emit_call_label(emitter, "__rt_decref_any");                      // run the destructor and free the object
        // Clear the slot.
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // prepare SysV call argument
        crate::codegen_support::fd_tables::emit_fd_slot_address(
            emitter, crate::codegen_support::fd_tables::FdTable::UserFilterInstances, "rdi", "r9", "r10",
        );
        emitter.instruction(&format!("mov QWORD PTR [r9 + {}], 0", dir * 8));   // clear this direction's instance
        emitter.label(&skip);
    }

    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // preserve fd
    emitter.instruction("add rsp, 16");                                         // release runtime stack frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return to caller

    // -- instance-keyed onClose, for a filter that lives on the chain --
    // See the AArch64 counterpart: a chain-carried user filter has no per-descriptor
    // entry, so the sweep above cannot reach it, yet `onClose()` must still fire once.
    emitter.blank();
    emitter.comment("--- runtime: user_filter_release_obj (instance-keyed onClose) ---");
    emitter.label_global("__rt_user_filter_release_obj");
    emitter.instruction("test rdi, rdi");                                       // no instance: nothing to close
    emitter.instruction("jz __rt_ufro_done_x86");                               // branch to __rt_ufro_done_x86
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 48");                                         // frame for the instance and the protected onClose request
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // the node's instance, released after onClose
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // no hook has thrown yet
    abi::emit_load_symbol_to_reg(emitter, "r9", "_stream_close_silent", 0);
    emitter.instruction("test r9, r9");                                         // is this an abandoned stream?
    emitter.instruction("jnz __rt_ufro_no_method_x86");                         // release the instance without onClose
    abi::emit_load_symbol_to_reg(emitter, "r9", "_exc_value", 0);
    emitter.instruction("test r9, r9");                                         // is an exception unwinding?
    emitter.instruction("jnz __rt_ufro_no_method_x86");                         // php skips onClose on that path
    emitter.instruction("mov r11, QWORD PTR [rdi]");                            // class_id at obj head
    abi::emit_symbol_address(emitter, "r10", "_user_filter_vtable_ptrs");       // load runtime data address
    emitter.instruction("mov r10, QWORD PTR [r10 + r11 * 8]");                  // per-class vtable
    emitter.instruction("mov r11, QWORD PTR [r10 + 16]");                       // slot 2 = onClose method ptr
    emitter.instruction("test r11, r11");                                       // method absent?
    emitter.instruction("jz __rt_ufro_no_method_x86");                          // nothing to call
    emitter.instruction("mov QWORD PTR [rbp - 24], r11");                       // request.method
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // the instance
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // request.$this
    emitter.instruction("lea rdi, [rbp - 24]");                                 // hand the request to the protected wrapper
    abi::emit_call_label(emitter, "__rt_user_filter_call_onclose_protected");
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // 0 = returned, 2 = pending throwable
    emitter.label("__rt_ufro_no_method_x86");
    // See the AArch64 arm: release the inherited php_user_filter property cells first.
    for (slot, skip) in [(32usize, "__rt_ufro_params_done_x86"), (40, "__rt_ufro_name_done_x86"), (48, "__rt_ufro_stream_done_x86")] {
        emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                     // the filter instance
        emitter.instruction("mov r10, QWORD PTR [r9]");                         // class_id
        abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");
        emitter.instruction("mov r11, QWORD PTR [r11 + r10*8]");                // per-class vtable
        emitter.instruction(&format!("mov r10, QWORD PTR [r11 + {slot}]"));     // this property's byte offset
        emitter.instruction(&format!("test r10, r10"));                         // test the flag or mask
        emitter.instruction(&format!("jz {skip}"));                             // class declares no such slot
        emitter.instruction("mov rax, QWORD PTR [r9 + r10]");                   // the slot's Mixed cell
        emitter.instruction("mov QWORD PTR [r9 + r10], 0");                     // clear before releasing
        emitter.instruction("test rax, rax");                                   // test the flag or mask
        emitter.instruction(&format!("jz {skip}"));                             // already null
        abi::emit_call_label(emitter, "__rt_decref_mixed");
        emitter.label(skip);
    }
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the instance the node owned
    abi::emit_call_label(emitter, "__rt_decref_any");                          // run the destructor and free it
    emitter.instruction("cmp QWORD PTR [rbp - 40], 0");                         // did onClose throw?
    emitter.instruction("je __rt_ufro_return_x86");                             // no throwable: return normally
    // See the AArch64 arm: fclose() finishes releasing the stream first.
    abi::emit_symbol_address(emitter, "r10", "_user_filter_pending_hook");
    emitter.instruction("mov QWORD PTR [r10], 1");                              // move the value
    emitter.label("__rt_ufro_return_x86");
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.label("__rt_ufro_done_x86");
    emitter.instruction("ret");                                                 // return to caller
}

/// Defines the descriptor-owned unwind entry the GC guard compares against.
///
/// The branch retires user-filter instances from the dedicated release helpers, so this entry
/// is only a stable symbol for the ownership classifier; it never runs PHP and returns the
/// descriptor unchanged. Emitting it keeps the merged guard frame linkable on every target.
pub fn emit_user_filter_close_unwind(emitter: &mut Emitter) {
    emitter.label_global("__rt_user_filter_close_unwind");
    emitter.instruction("ret");                                                 // descriptor cleanup is owned by the release helpers
}
