//! Purpose:
//! Maps native resource payloads to their public PHP resource IDs.
//!
//! Called from:
//! - The compiler runtime emitter, resource boxing and fileinfo stream callbacks.
//!
//! Key details:
//! - Host and eval payloads use the same monotonically increasing request counter.
//! - Standard streams keep IDs 1 through 3, and the default context has ID 4.
//! - A closed handle carries its original ID as a negative payload. Reading it never mints.
//! - Native and eval payloads share a fixed, open-addressed table. Minting rebinds a
//!   reused payload and evicts its home slot only if the table is full. Fileinfo
//!   reverse lookup reads the table without rebinding a payload or advancing the counter.

use crate::{Arch, Emitter, abi, resource_payload::EVAL_DEFAULT_CONTEXT_PAYLOAD};
use super::resource_weak::{self, RESOURCE_ID_TABLE_SLOTS};

/// Highest native payload answered directly as `payload + 1` without consulting
/// the table: the three standard stream descriptors.
const STD_STREAM_MAX_PAYLOAD: u64 = 2;

/// Emits both resource-id entry points for the active target.
pub fn emit_resource_ids(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emit_resource_id_mint_aarch64(emitter);
            emit_resource_id_of_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_resource_id_mint_x86_64(emitter);
            emit_resource_id_of_x86_64(emitter);
        }
    }
}

/// Emits the AArch64 `__rt_resource_id_mint`.
///
/// Input: `x0` = native resource payload of a resource being CREATED.
/// Output: none, every register including `x0` is preserved, so the call can be
/// dropped straight in front of a boxing sequence without disturbing it. Contains
/// no nested `bl`, so it returns with `ret` and never clobbers `x30`.
fn emit_resource_id_mint_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: resource_id_mint (bind a fresh id to a new resource) ---");
    emitter.label_global("__rt_resource_id_mint");

    emitter.instruction("stp x9, x10, [sp, #-48]!");                            // preserve the hash and probe scratch pair
    emitter.instruction("stp x11, x12, [sp, #16]");                             // preserve the table-address scratch pair
    emitter.instruction("stp x13, x14, [sp, #32]");                             // preserve the cursor and slot-index scratch pair

    emitter.instruction(&format!("cmp x0, #{}", STD_STREAM_MAX_PAYLOAD));       // is this one of the standard stream descriptors?
    emitter.instruction("b.ls __rt_resource_id_mint_done");                     // STDIN/STDOUT/STDERR keep their fixed 1/2/3 ids

    emit_resource_id_hash_aarch64(emitter, "x9", "x0");
    emitter.instruction("mov x14, x9");                                         // x14 = current probe slot, starting at the home slot
    emitter.instruction("mov x10, #0");                                         // x10 = number of slots probed so far
    resource_weak::emit_id_table_addresses(emitter, "x11", "x12");

    emitter.label("__rt_resource_id_mint_probe");
    emitter.instruction(&format!("cmp x10, #{}", RESOURCE_ID_TABLE_SLOTS));     // has every slot been examined?
    emitter.instruction("b.eq __rt_resource_id_mint_evict");                    // a full table reuses the home slot
    resource_weak::emit_load_id_table_slot(emitter, "x13", "x12", "x14");
    emitter.instruction("cbz x13, __rt_resource_id_mint_store");                // an empty slot takes the new binding
    resource_weak::emit_load_id_table_slot(emitter, "x13", "x11", "x14");
    emitter.instruction("cmp x13, x0");                                         // does this slot already describe this payload?
    emitter.instruction("b.eq __rt_resource_id_mint_store");                    // rebind the same payload to its new incarnation
    emitter.instruction("add x14, x14, #1");                                    // advance to the next slot
    emitter.instruction(&format!("and x14, x14, #{}", RESOURCE_ID_TABLE_SLOTS - 1)); // wrap the probe around the table
    emitter.instruction("add x10, x10, #1");                                    // count the probed slot
    emitter.instruction("b __rt_resource_id_mint_probe");                       // keep probing

    emitter.label("__rt_resource_id_mint_evict");
    emitter.instruction("mov x14, x9");                                         // fall back to the home slot when the table is full

    emitter.label("__rt_resource_id_mint_store");
    resource_weak::emit_id_cursor_address(emitter, "x13");
    emitter.instruction("ldr x9, [x13]");                                       // x9 = the next never-used resource id
    resource_weak::emit_store_id_table_slot(emitter, "x0", "x11", "x14");
    resource_weak::emit_store_id_table_slot(emitter, "x9", "x12", "x14");
    emitter.instruction("add x9, x9, #1");                                      // advance the never-used id cursor
    emitter.instruction("str x9, [x13]");                                       // publish the advanced cursor

    emitter.label("__rt_resource_id_mint_done");
    emitter.instruction("ldp x13, x14, [sp, #32]");                             // restore the cursor and slot-index scratch pair
    emitter.instruction("ldp x11, x12, [sp, #16]");                             // restore the table-address scratch pair
    emitter.instruction("ldp x9, x10, [sp], #48");                              // restore the hash and probe scratch pair
    emitter.instruction("ret");                                                 // return with x0 and every scratch register untouched
}

/// Emits the AArch64 `__rt_resource_id_of`.
///
/// Input: `x0` = native resource payload. Output: `x0` = the PHP resource id.
/// A payload with no binding is bound to a fresh id here rather than reported as
/// zero: this is the last line of defence that keeps a native address from ever
/// reaching program output. Contains no nested `bl`, so it returns with `ret`.
fn emit_resource_id_of_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: resource_id_of (display id for a resource payload) ---");
    emitter.label_global("__rt_resource_id_of");

    emitter.instruction("stp x9, x10, [sp, #-48]!");                            // preserve the hash and probe scratch pair
    emitter.instruction("stp x11, x12, [sp, #16]");                             // preserve the table-address scratch pair
    emitter.instruction("stp x13, x14, [sp, #32]");                             // preserve the cursor and slot-index scratch pair

    emitter.instruction("tbnz x0, #63, __rt_resource_id_of_closed");            // a negative payload is a closed handle carrying its own id
    abi::emit_load_int_immediate(emitter, "x9", EVAL_DEFAULT_CONTEXT_PAYLOAD);
    emitter.instruction("cmp x0, x9");                                          // is this PHP's implicit default stream-context sentinel?
    emitter.instruction("b.eq __rt_resource_id_of_context");                    // the default context owns reserved resource id 4
    emitter.instruction(&format!("cmp x0, #{}", STD_STREAM_MAX_PAYLOAD));       // is this one of the standard stream descriptors?
    emitter.instruction("b.hi __rt_resource_id_of_lookup");                     // ordinary resources consult the table
    emitter.instruction("add x0, x0, #1");                                      // STDIN/STDOUT/STDERR render as PHP's fixed 1/2/3
    emitter.instruction("b __rt_resource_id_of_done");                          // done without touching the table

    emitter.label("__rt_resource_id_of_closed");
    emitter.instruction("neg x0, x0");                                          // recover the id an explicit close preserved in the sentinel
    emitter.instruction("b __rt_resource_id_of_done");                          // closed handles never consult or mint into the table

    emitter.label("__rt_resource_id_of_context");
    emitter.instruction("mov x0, #4");                                          // PHP reserves id 4 for its implicit default stream context
    emitter.instruction("b __rt_resource_id_of_done");                          // the synthetic context never enters the payload hash

    emitter.label("__rt_resource_id_of_lookup");
    emit_resource_id_hash_aarch64(emitter, "x9", "x0");
    emitter.instruction("mov x14, x9");                                         // x14 = current probe slot, starting at the home slot
    emitter.instruction("mov x10, #0");                                         // x10 = number of slots probed so far
    resource_weak::emit_id_table_addresses(emitter, "x11", "x12");

    emitter.label("__rt_resource_id_of_probe");
    emitter.instruction(&format!("cmp x10, #{}", RESOURCE_ID_TABLE_SLOTS));     // has every slot been examined?
    emitter.instruction("b.eq __rt_resource_id_of_bind");                       // a full table with no match binds over the home slot
    resource_weak::emit_load_id_table_slot(emitter, "x13", "x12", "x14");
    emitter.instruction("cbz x13, __rt_resource_id_of_bind");                   // an empty slot ends the probe: this payload is unbound
    resource_weak::emit_load_id_table_slot(emitter, "x13", "x11", "x14");
    emitter.instruction("cmp x13, x0");                                         // does this slot describe the payload being displayed?
    emitter.instruction("b.eq __rt_resource_id_of_hit");                        // yes, report its bound id
    emitter.instruction("add x14, x14, #1");                                    // advance to the next slot
    emitter.instruction(&format!("and x14, x14, #{}", RESOURCE_ID_TABLE_SLOTS - 1)); // wrap the probe around the table
    emitter.instruction("add x10, x10, #1");                                    // count the probed slot
    emitter.instruction("b __rt_resource_id_of_probe");                         // keep probing

    emitter.label("__rt_resource_id_of_hit");
    resource_weak::emit_load_id_table_slot(emitter, "x0", "x12", "x14");
    emitter.instruction("b __rt_resource_id_of_done");                          // return the bound id

    emitter.label("__rt_resource_id_of_bind");
    emitter.instruction(&format!("cmp x10, #{}", RESOURCE_ID_TABLE_SLOTS));     // did the probe stop because the table is full?
    emitter.instruction("b.ne __rt_resource_id_of_bind_slot");                  // no, bind into the empty slot the probe found
    emitter.instruction("mov x14, x9");                                         // yes, reuse the home slot rather than fail
    emitter.label("__rt_resource_id_of_bind_slot");
    resource_weak::emit_id_cursor_address(emitter, "x13");
    emitter.instruction("ldr x9, [x13]");                                       // x9 = the next never-used resource id
    resource_weak::emit_store_id_table_slot(emitter, "x0", "x11", "x14");
    resource_weak::emit_store_id_table_slot(emitter, "x9", "x12", "x14");
    emitter.instruction("mov x0, x9");                                          // report the freshly minted id
    emitter.instruction("add x9, x9, #1");                                      // advance the never-used id cursor
    emitter.instruction("str x9, [x13]");                                       // publish the advanced cursor

    emitter.label("__rt_resource_id_of_done");
    emitter.instruction("ldp x13, x14, [sp, #32]");                             // restore the cursor and slot-index scratch pair
    emitter.instruction("ldp x11, x12, [sp, #16]");                             // restore the table-address scratch pair
    emitter.instruction("ldp x9, x10, [sp], #48");                              // restore the hash and probe scratch pair
    emitter.instruction("ret");                                                 // return the resource id in x0
}

/// Emits the AArch64 payload hash into `dest` from `src`, leaving `src` untouched.
///
/// Mixes the payload down rather than masking it directly because the two payload
/// families cluster in opposite directions: descriptors are tiny consecutive
/// integers that only occupy the low bits, while allocator handles are 16-byte
/// aligned so their low four bits are always zero. Folding bits 4.. and 13.. back
/// down spreads both across the table instead of piling either into one slot.
fn emit_resource_id_hash_aarch64(emitter: &mut impl Emitter, dest: &str, src: &str) {
    emitter.instruction(&format!("eor {}, {}, {}, lsr #4", dest, src, src));    // fold out the allocator alignment zeros
    emitter.instruction(&format!("eor {}, {}, {}, lsr #13", dest, dest, dest)); // spread the high bits back into the index
    emitter.instruction(&format!("and {}, {}, #{}", dest, dest, RESOURCE_ID_TABLE_SLOTS - 1)); // reduce to a table slot
}

/// Emits the x86_64 `__rt_resource_id_mint`.
///
/// Input: `rax` = native resource payload of a resource being CREATED. Every
/// register including `rax` is preserved. Scratch is caller-saved only.
fn emit_resource_id_mint_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: resource_id_mint (bind a fresh id to a new resource) ---");
    emitter.label_global("__rt_resource_id_mint");

    emitter.instruction("push rcx");                                            // preserve the hash scratch
    emitter.instruction("push rdx");                                            // preserve the probe-counter scratch
    emitter.instruction("push rsi");                                            // preserve the slot-index scratch
    emitter.instruction("push r8");                                             // preserve the key-table address scratch
    emitter.instruction("push r9");                                             // preserve the value-table address scratch
    emitter.instruction("push r10");                                            // preserve the loaded-word scratch
    emitter.instruction("push r11");                                            // preserve the id-cursor scratch

    emitter.instruction(&format!("cmp rax, {}", STD_STREAM_MAX_PAYLOAD));       // is this one of the standard stream descriptors?
    emitter.instruction("jbe __rt_resource_id_mint_done_x86");                  // STDIN/STDOUT/STDERR keep their fixed 1/2/3 ids

    emit_resource_id_hash_x86_64(emitter, "rcx", "rax");
    emitter.instruction("mov rsi, rcx");                                        // rsi = current probe slot, starting at the home slot
    emitter.instruction("xor edx, edx");                                        // rdx = number of slots probed so far
    resource_weak::emit_id_table_addresses(emitter, "r8", "r9");

    emitter.label("__rt_resource_id_mint_probe_x86");
    emitter.instruction(&format!("cmp rdx, {}", RESOURCE_ID_TABLE_SLOTS));      // has every slot been examined?
    emitter.instruction("je __rt_resource_id_mint_evict_x86");                  // a full table reuses the home slot
    resource_weak::emit_load_id_table_slot(emitter, "r10", "r9", "rsi");
    emitter.instruction("test r10, r10");                                       // is the probed slot empty?
    emitter.instruction("jz __rt_resource_id_mint_store_x86");                  // an empty slot takes the new binding
    resource_weak::emit_load_id_table_slot(emitter, "r10", "r8", "rsi");
    emitter.instruction("cmp r10, rax");                                        // does this slot already describe this payload?
    emitter.instruction("je __rt_resource_id_mint_store_x86");                  // rebind the same payload to its new incarnation
    emitter.instruction("add rsi, 1");                                          // advance to the next slot
    emitter.instruction(&format!("and rsi, {}", RESOURCE_ID_TABLE_SLOTS - 1));  // wrap the probe around the table
    emitter.instruction("add rdx, 1");                                          // count the probed slot
    emitter.instruction("jmp __rt_resource_id_mint_probe_x86");                 // keep probing

    emitter.label("__rt_resource_id_mint_evict_x86");
    emitter.instruction("mov rsi, rcx");                                        // fall back to the home slot when the table is full

    emitter.label("__rt_resource_id_mint_store_x86");
    resource_weak::emit_id_cursor_address(emitter, "r10");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // r11 = the next never-used resource id
    resource_weak::emit_store_id_table_slot(emitter, "rax", "r8", "rsi");
    resource_weak::emit_store_id_table_slot(emitter, "r11", "r9", "rsi");
    emitter.instruction("add r11, 1");                                          // advance the never-used id cursor
    emitter.instruction("mov QWORD PTR [r10], r11");                            // publish the advanced cursor

    emitter.label("__rt_resource_id_mint_done_x86");
    emitter.instruction("pop r11");                                             // restore the id-cursor scratch
    emitter.instruction("pop r10");                                             // restore the loaded-word scratch
    emitter.instruction("pop r9");                                              // restore the value-table address scratch
    emitter.instruction("pop r8");                                              // restore the key-table address scratch
    emitter.instruction("pop rsi");                                             // restore the slot-index scratch
    emitter.instruction("pop rdx");                                             // restore the probe-counter scratch
    emitter.instruction("pop rcx");                                             // restore the hash scratch
    emitter.instruction("ret");                                                 // return with rax and every scratch register untouched
}

/// Emits the x86_64 `__rt_resource_id_of`.
///
/// Input: `rax` = native resource payload. Output: `rax` = the PHP resource id,
/// minting one on a miss so no display path can print a native address.
fn emit_resource_id_of_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: resource_id_of (display id for a resource payload) ---");
    emitter.label_global("__rt_resource_id_of");

    emitter.instruction("push rcx");                                            // preserve the hash scratch
    emitter.instruction("push rdx");                                            // preserve the probe-counter scratch
    emitter.instruction("push rsi");                                            // preserve the slot-index scratch
    emitter.instruction("push r8");                                             // preserve the key-table address scratch
    emitter.instruction("push r9");                                             // preserve the value-table address scratch
    emitter.instruction("push r10");                                            // preserve the loaded-word scratch
    emitter.instruction("push r11");                                            // preserve the id-cursor scratch

    emitter.instruction("test rax, rax");                                       // a negative payload is a closed handle carrying its own id
    emitter.instruction("js __rt_resource_id_of_closed_x86");                   // recover it directly instead of probing the table
    abi::emit_load_int_immediate(emitter, "rcx", EVAL_DEFAULT_CONTEXT_PAYLOAD);
    emitter.instruction("cmp rax, rcx");                                        // is this PHP's implicit default stream-context sentinel?
    emitter.instruction("je __rt_resource_id_of_context_x86");                  // the default context owns reserved resource id 4
    emitter.instruction(&format!("cmp rax, {}", STD_STREAM_MAX_PAYLOAD));       // is this one of the standard stream descriptors?
    emitter.instruction("ja __rt_resource_id_of_lookup_x86");                   // ordinary resources consult the table
    emitter.instruction("add rax, 1");                                          // STDIN/STDOUT/STDERR render as PHP's fixed 1/2/3
    emitter.instruction("jmp __rt_resource_id_of_done_x86");                    // done without touching the table

    emitter.label("__rt_resource_id_of_closed_x86");
    emitter.instruction("neg rax");                                             // recover the id an explicit close preserved in the sentinel
    emitter.instruction("jmp __rt_resource_id_of_done_x86");                    // closed handles never consult or mint into the table

    emitter.label("__rt_resource_id_of_context_x86");
    emitter.instruction("mov rax, 4");                                          // PHP reserves id 4 for its implicit default stream context
    emitter.instruction("jmp __rt_resource_id_of_done_x86");                    // the synthetic context never enters the payload hash

    emitter.label("__rt_resource_id_of_lookup_x86");
    emit_resource_id_hash_x86_64(emitter, "rcx", "rax");
    emitter.instruction("mov rsi, rcx");                                        // rsi = current probe slot, starting at the home slot
    emitter.instruction("xor edx, edx");                                        // rdx = number of slots probed so far
    resource_weak::emit_id_table_addresses(emitter, "r8", "r9");

    emitter.label("__rt_resource_id_of_probe_x86");
    emitter.instruction(&format!("cmp rdx, {}", RESOURCE_ID_TABLE_SLOTS));      // has every slot been examined?
    emitter.instruction("je __rt_resource_id_of_bind_x86");                     // a full table with no match binds over the home slot
    resource_weak::emit_load_id_table_slot(emitter, "r10", "r9", "rsi");
    emitter.instruction("test r10, r10");                                       // is the probed slot empty?
    emitter.instruction("jz __rt_resource_id_of_bind_x86");                     // an empty slot ends the probe: this payload is unbound
    resource_weak::emit_load_id_table_slot(emitter, "r10", "r8", "rsi");
    emitter.instruction("cmp r10, rax");                                        // does this slot describe the payload being displayed?
    emitter.instruction("je __rt_resource_id_of_hit_x86");                      // yes, report its bound id
    emitter.instruction("add rsi, 1");                                          // advance to the next slot
    emitter.instruction(&format!("and rsi, {}", RESOURCE_ID_TABLE_SLOTS - 1));  // wrap the probe around the table
    emitter.instruction("add rdx, 1");                                          // count the probed slot
    emitter.instruction("jmp __rt_resource_id_of_probe_x86");                   // keep probing

    emitter.label("__rt_resource_id_of_hit_x86");
    resource_weak::emit_load_id_table_slot(emitter, "rax", "r9", "rsi");
    emitter.instruction("jmp __rt_resource_id_of_done_x86");                    // return the bound id

    emitter.label("__rt_resource_id_of_bind_x86");
    emitter.instruction(&format!("cmp rdx, {}", RESOURCE_ID_TABLE_SLOTS));      // did the probe stop because the table is full?
    emitter.instruction("jne __rt_resource_id_of_bind_slot_x86");               // no, bind into the empty slot the probe found
    emitter.instruction("mov rsi, rcx");                                        // yes, reuse the home slot rather than fail
    emitter.label("__rt_resource_id_of_bind_slot_x86");
    resource_weak::emit_id_cursor_address(emitter, "r10");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // r11 = the next never-used resource id
    resource_weak::emit_store_id_table_slot(emitter, "rax", "r8", "rsi");
    resource_weak::emit_store_id_table_slot(emitter, "r11", "r9", "rsi");
    emitter.instruction("mov rax, r11");                                        // report the freshly minted id
    emitter.instruction("add r11, 1");                                          // advance the never-used id cursor
    emitter.instruction("mov QWORD PTR [r10], r11");                            // publish the advanced cursor

    emitter.label("__rt_resource_id_of_done_x86");
    emitter.instruction("pop r11");                                             // restore the id-cursor scratch
    emitter.instruction("pop r10");                                             // restore the loaded-word scratch
    emitter.instruction("pop r9");                                              // restore the value-table address scratch
    emitter.instruction("pop r8");                                              // restore the key-table address scratch
    emitter.instruction("pop rsi");                                             // restore the slot-index scratch
    emitter.instruction("pop rdx");                                             // restore the probe-counter scratch
    emitter.instruction("pop rcx");                                             // restore the hash scratch
    emitter.instruction("ret");                                                 // return the resource id in rax
}

/// Emits the x86_64 payload hash into `dest` from `src`, leaving `src` untouched.
/// Same mix as the AArch64 form; see `emit_resource_id_hash_aarch64`.
fn emit_resource_id_hash_x86_64(emitter: &mut impl Emitter, dest: &str, src: &str) {
    emitter.instruction(&format!("mov {}, {}", dest, src));                     // copy the payload before folding it
    emitter.instruction(&format!("shr {}, 4", dest));                           // fold out the allocator alignment zeros
    emitter.instruction(&format!("xor {}, {}", dest, src));                     // mix the folded bits back into the payload
    emitter.instruction(&format!("mov r10, {}", dest));                         // copy again for the second fold
    emitter.instruction("shr r10, 13");                                         // spread the high bits back down
    emitter.instruction(&format!("xor {}, r10", dest));                         // mix the second fold in
    emitter.instruction(&format!("and {}, {}", dest, RESOURCE_ID_TABLE_SLOTS - 1)); // reduce to a table slot
}

/// Selects where a reverse resource-id probe returns the native payload.
#[derive(Clone, Copy)]
pub enum ResourcePayloadRegister {
    /// Replaces the first C argument with the resolved payload.
    FirstArgument,
    /// Keeps the first C argument and returns the payload in a caller-saved scratch register.
    Scratch,
}

/// Borrows the native payload for a displayed PHP id, or branches without changing the table.
pub fn emit_find_payload_by_id(
    emitter: &mut impl Emitter, output: ResourcePayloadRegister, prefix: &str, missing: &str,
) -> &'static str {
    let (keys, ids, index, probe, payload) = match (emitter.arch(), output) {
        (Arch::AArch64, ResourcePayloadRegister::FirstArgument) => ("x10", "x9", "x11", "x12", "x0"),
        (Arch::AArch64, ResourcePayloadRegister::Scratch) => ("x10", "x9", "x11", "x12", "x12"),
        (Arch::X86_64, ResourcePayloadRegister::FirstArgument) => ("r10", "r9", "r11", "r8", "rdi"),
        (Arch::X86_64, ResourcePayloadRegister::Scratch) => ("r9", "r8", "rcx", "rax", "rax"),
    };
    let (initialize, advance, limit_prefix, outside, matched, jump) = match (emitter.arch(), output) {
        (Arch::AArch64, _) => ("mov x11, #0", "add x11, x11, #1", "#", "b.hs", "b.eq", "b"),
        (Arch::X86_64, ResourcePayloadRegister::FirstArgument) => ("xor r11d, r11d", "inc r11", "", "jae", "je", "jmp"),
        (Arch::X86_64, ResourcePayloadRegister::Scratch) => ("xor ecx, ecx", "inc rcx", "", "jae", "je", "jmp"),
    };
    let scan = format!("{prefix}_scan");
    let found = format!("{prefix}_found");
    let input = emitter.int_arg_reg_name(0);
    resource_weak::emit_id_table_addresses(emitter, keys, ids);
    emitter.instruction(initialize);                                            // start with the first resource-id slot
    emitter.label(&scan);
    emitter.instruction(&format!("cmp {index}, {limit_prefix}{RESOURCE_ID_TABLE_SLOTS}")); // stop at the end of the identity table
    emitter.instruction(&format!("{outside} {missing}"));                      // no registered id at the requested identity
    resource_weak::emit_load_id_table_slot(emitter, probe, ids, index);
    emitter.instruction(&format!("cmp {probe}, {input}"));                     // compare the registered PHP id with the caller's id
    emitter.instruction(&format!("{matched} {found}"));                        // recover the native payload on a match
    emitter.instruction(advance);                                               // advance the bounded scan
    emitter.instruction(&format!("{jump} {scan}"));                            // examine the next registry entry
    emitter.label(&found);
    resource_weak::emit_load_id_table_slot(emitter, payload, keys, index);
    payload
}

/// Sizes a resource inventory hash from the current allocation cursor and reserved stream entries.
pub fn emit_inventory_hash_capacity(emitter: &mut impl Emitter) {
    let capacity = emitter.int_arg_reg_name(0);
    match emitter.arch() {
        Arch::AArch64 => {
            resource_weak::emit_id_cursor_address(emitter, "x9");
            emitter.emit_load_from_address(capacity, "x9", 0);
            emitter.instruction("lsl x0, x0, #1");                             // keep the hash load below the growth threshold
            emitter.instruction("add x0, x0, #16");                            // reserve room for the standard streams
        }
        Arch::X86_64 => {
            resource_weak::emit_id_cursor_address(emitter, "r10");
            emitter.emit_load_from_address(capacity, "r10", 0);
            emitter.instruction("shl rdi, 1");                                 // keep the hash load below the growth threshold
            emitter.instruction("add rdi, 16");                                // reserve room for the standard streams
        }
    }
}
