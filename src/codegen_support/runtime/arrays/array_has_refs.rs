//! Purpose:
//! Emits the `__rt_array_has_refs` runtime helper behind the internal `__elephc_array_has_refs()`
//! builtin: does an array hold at least one element that is a PHP reference?
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The array preludes (sorts, pad, splice, unique, reverse) bind their result entries to the source
//!   elements only when this answers 1, so the common reference-free array pays one linear scan
//!   instead of one reference cell per element.
//! - Indexed arrays answer 0 unless they hold boxed Mixed slots; a slot is a reference when its box
//!   (after peeling nested boxes) carries the marker tag 12 or 13. Hashes answer 1 for a managed
//!   reference cell entry (tag 11) or a boxed value that is a marker. Boxed mixed cells holding an
//!   array are unwrapped once and re-dispatched.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::arrays::hash_layout;
use crate::codegen_support::sentinels::emit_branch_if_null_container;

/// array_has_refs: report whether a container holds a reference element.
/// Input:  x0 / rdi = container pointer (indexed array, hash, or boxed mixed cell)
/// Output: x0 / rax = 1 when some element is a reference, 0 otherwise
pub fn emit_array_has_refs(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_has_refs_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_has_refs ---");
    emitter.label_global("__rt_array_has_refs");
    emitter.instruction("ldr x9, [x0, #-8]");                                   // load the uniform heap-kind header word
    emitter.instruction("and x10, x9, #0xff");                                  // isolate the low-byte heap kind
    emitter.instruction("cmp x10, #2");                                         // is the value an indexed array?
    emitter.instruction("b.eq __rt_array_has_refs_packed");                     // scan its Mixed slots
    emitter.instruction("cmp x10, #5");                                         // is the value a boxed mixed cell?
    emitter.instruction("b.eq __rt_array_has_refs_mixed");                      // unwrap it first
    emitter.instruction("cmp x10, #3");                                         // is the value an associative hash?
    emitter.instruction("b.ne __rt_array_has_refs_zero");                       // any other kind holds no elements
    emitter.comment("-- walk the hash insertion-order chain looking for a reference entry --");
    emitter.instruction("ldr x11, [x0, #24]");                                  // x11 = head slot index from the hash header
    emitter.label("__rt_array_has_refs_hloop");
    emitter.instruction("cmn x11, #1");                                         // has the chain reached its end?
    emitter.instruction("b.eq __rt_array_has_refs_zero");                       // no reference entry found
    emitter.instruction("mov x12, #64");                                        // hash entry stride in bytes
    hash_layout::emit_entry_address(emitter, "x12", "x0", "x11");
    emitter.instruction("ldr x13, [x12, #40]");                                 // x13 = the entry's raw value tag
    emitter.instruction("cmp x13, #11");                                        // a managed reference cell?
    emitter.instruction("b.eq __rt_array_has_refs_one");                        // the entry is a reference
    emitter.instruction("cmp x13, #7");                                         // a boxed Mixed value?
    emitter.instruction("b.ne __rt_array_has_refs_hnext");                      // plain scalars and containers are not references
    emitter.instruction("ldr x14, [x12, #24]");                                 // x14 = the box pointer
    emit_probe_aarch64(emitter, "h", "__rt_array_has_refs_hnext");
    emitter.label("__rt_array_has_refs_hnext");
    emitter.instruction("ldr x11, [x12, #56]");                                 // x11 = next slot index in insertion order
    emitter.instruction("b __rt_array_has_refs_hloop");                         // continue with the next entry
    emitter.label("__rt_array_has_refs_packed");
    emitter.instruction("lsr x10, x9, #8");                                     // move the packed value_type tag into the low bits
    emitter.instruction("and x10, x10, #0x7f");                                 // isolate it without the persistent COW flag
    emitter.instruction("cmp x10, #7");                                         // only arrays of Mixed boxes can hold references
    emitter.instruction("b.ne __rt_array_has_refs_zero");                       // typed slots store raw payloads
    emitter.instruction("ldr x11, [x0]");                                       // x11 = element count
    emitter.instruction("add x12, x0, #24");                                    // x12 = first slot
    emitter.instruction("mov x13, #0");                                         // x13 = slot index
    emitter.label("__rt_array_has_refs_ploop");
    emitter.instruction("cmp x13, x11");                                        // every slot scanned?
    emitter.instruction("b.hs __rt_array_has_refs_zero");                       // no reference slot found
    emitter.instruction("ldr x14, [x12, x13, lsl #3]");                         // x14 = the slot's box pointer
    emit_probe_aarch64(emitter, "p", "__rt_array_has_refs_pnext");
    emitter.label("__rt_array_has_refs_pnext");
    emitter.instruction("add x13, x13, #1");                                    // next slot
    emitter.instruction("b __rt_array_has_refs_ploop");                         // keep scanning
    emitter.label("__rt_array_has_refs_mixed");
    emitter.instruction("ldr x9, [x0]");                                        // load the boxed mixed value tag
    emitter.instruction("cmp x9, #4");                                          // does the cell box an indexed array?
    emitter.instruction("b.eq __rt_array_has_refs_unwrap");                     // unwrap it
    emitter.instruction("cmp x9, #5");                                          // does the cell box an associative array?
    emitter.instruction("b.ne __rt_array_has_refs_zero");                       // non-array payloads hold no elements
    emitter.label("__rt_array_has_refs_unwrap");
    emitter.instruction("ldr x0, [x0, #8]");                                    // unbox the container pointer
    emit_branch_if_null_container(emitter, "x0", "x9", "__rt_array_has_refs_zero");
    emitter.instruction("b __rt_array_has_refs");                               // re-dispatch on the unboxed container
    emitter.label("__rt_array_has_refs_one");
    emitter.instruction("mov x0, #1");                                          // result: a reference element exists
    emitter.instruction("ret");                                                 // return to caller
    emitter.label("__rt_array_has_refs_zero");
    emitter.instruction("mov x0, #0");                                          // result: no reference element
    emitter.instruction("ret");                                                 // return to caller
}

/// Inline box probe: x14 = box pointer. Falls through to `next` unless the box (after peeling
/// nested boxes) is a reference marker, in which case it branches to the `one` result.
fn emit_probe_aarch64(emitter: &mut Emitter, tag: &str, next: &str) {
    let peel = format!("__rt_array_has_refs_{tag}peel");
    let class = format!("__rt_array_has_refs_{tag}tag");
    emitter.label(&peel);
    emitter.instruction(&format!("cbz x14, {next}"));                           // a null box is not a reference
    emitter.instruction("ldr x16, [x14]");                                      // the box's runtime tag
    emitter.instruction("cmp x16, #7");                                         // a box wrapping another box?
    emitter.instruction(&format!("b.ne {class}"));                              // no: classify it
    emitter.instruction("ldr x14, [x14, #8]");                                  // follow the nested box
    emitter.instruction(&format!("b {peel}"));                                  // classify the inner box
    emitter.label(&class);
    emitter.instruction("sub x16, x16, #12");                                   // marker tags are 12 (global) and 13 (local)
    emitter.instruction("cmp x16, #1");                                         // within that pair?
    emitter.instruction("b.ls __rt_array_has_refs_one");                        // a marker element
}

/// x86_64 Linux implementation of `__rt_array_has_refs`.
fn emit_array_has_refs_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_has_refs ---");
    emitter.label_global("__rt_array_has_refs");
    emitter.instruction("mov rdx, QWORD PTR [rdi - 8]");                        // load the uniform heap-kind header word
    emitter.instruction("movzx eax, dl");                                       // isolate the low-byte heap kind
    emitter.instruction("cmp eax, 2");                                          // is the value an indexed array?
    emitter.instruction("je __rt_array_has_refs_packed");                       // scan its Mixed slots
    emitter.instruction("cmp eax, 5");                                          // is the value a boxed mixed cell?
    emitter.instruction("je __rt_array_has_refs_mixed");                        // unwrap it first
    emitter.instruction("cmp eax, 3");                                          // is the value an associative hash?
    emitter.instruction("jne __rt_array_has_refs_zero");                        // any other kind holds no elements
    emitter.comment("-- walk the hash insertion-order chain looking for a reference entry --");
    emitter.instruction("mov r11, QWORD PTR [rdi + 24]");                       // r11 = head slot index from the hash header
    emitter.label("__rt_array_has_refs_hloop");
    emitter.instruction("cmp r11, -1");                                         // has the chain reached its end?
    emitter.instruction("je __rt_array_has_refs_zero");                         // no reference entry found
    hash_layout::emit_entry_address(emitter, "rcx", "rdi", "r11");
    emitter.instruction("mov r8, QWORD PTR [rcx + 40]");                        // r8 = the entry's raw value tag
    emitter.instruction("cmp r8, 11");                                          // a managed reference cell?
    emitter.instruction("je __rt_array_has_refs_one");                          // the entry is a reference
    emitter.instruction("cmp r8, 7");                                           // a boxed Mixed value?
    emitter.instruction("jne __rt_array_has_refs_hnext");                       // plain scalars and containers are not references
    emitter.instruction("mov r9, QWORD PTR [rcx + 24]");                        // r9 = the box pointer
    emitter.label("__rt_array_has_refs_hpeel");
    emitter.instruction("test r9, r9");                                         // a null box is not a reference
    emitter.instruction("jz __rt_array_has_refs_hnext");                        // next entry
    emitter.instruction("mov r8, QWORD PTR [r9]");                              // the box's runtime tag
    emitter.instruction("cmp r8, 7");                                           // a box wrapping another box?
    emitter.instruction("jne __rt_array_has_refs_htag");                        // no: classify it
    emitter.instruction("mov r9, QWORD PTR [r9 + 8]");                          // follow the nested box
    emitter.instruction("jmp __rt_array_has_refs_hpeel");                       // classify the inner box
    emitter.label("__rt_array_has_refs_htag");
    emitter.instruction("sub r8, 12");                                          // marker tags are 12 (global) and 13 (local)
    emitter.instruction("cmp r8, 1");                                           // within that pair?
    emitter.instruction("jbe __rt_array_has_refs_one");                         // a marker element
    emitter.label("__rt_array_has_refs_hnext");
    emitter.instruction("mov r11, QWORD PTR [rcx + 56]");                       // r11 = next slot index in insertion order
    emitter.instruction("jmp __rt_array_has_refs_hloop");                       // continue with the next entry
    emitter.label("__rt_array_has_refs_packed");
    emitter.instruction("shr rdx, 8");                                          // move the packed value_type tag into the low bits
    emitter.instruction("and edx, 0x7f");                                       // isolate it without the persistent COW flag
    emitter.instruction("cmp edx, 7");                                          // only arrays of Mixed boxes can hold references
    emitter.instruction("jne __rt_array_has_refs_zero");                        // typed slots store raw payloads
    emitter.instruction("mov r11, QWORD PTR [rdi]");                            // r11 = element count
    emitter.instruction("lea rcx, [rdi + 24]");                                 // rcx = first slot
    emitter.instruction("xor r10d, r10d");                                      // r10 = slot index
    emitter.label("__rt_array_has_refs_ploop");
    emitter.instruction("cmp r10, r11");                                        // every slot scanned?
    emitter.instruction("jae __rt_array_has_refs_zero");                        // no reference slot found
    emitter.instruction("mov r9, QWORD PTR [rcx + r10 * 8]");                   // r9 = the slot's box pointer
    emitter.label("__rt_array_has_refs_ppeel");
    emitter.instruction("test r9, r9");                                         // a null box is not a reference
    emitter.instruction("jz __rt_array_has_refs_pnext");                        // next slot
    emitter.instruction("mov r8, QWORD PTR [r9]");                              // the box's runtime tag
    emitter.instruction("cmp r8, 7");                                           // a box wrapping another box?
    emitter.instruction("jne __rt_array_has_refs_ptag");                        // no: classify it
    emitter.instruction("mov r9, QWORD PTR [r9 + 8]");                          // follow the nested box
    emitter.instruction("jmp __rt_array_has_refs_ppeel");                       // classify the inner box
    emitter.label("__rt_array_has_refs_ptag");
    emitter.instruction("sub r8, 12");                                          // marker tags are 12 (global) and 13 (local)
    emitter.instruction("cmp r8, 1");                                           // within that pair?
    emitter.instruction("jbe __rt_array_has_refs_one");                         // a marker element
    emitter.label("__rt_array_has_refs_pnext");
    emitter.instruction("add r10, 1");                                          // next slot
    emitter.instruction("jmp __rt_array_has_refs_ploop");                       // keep scanning
    emitter.label("__rt_array_has_refs_mixed");
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // load the boxed mixed value tag
    emitter.instruction("cmp rax, 4");                                          // does the cell box an indexed array?
    emitter.instruction("je __rt_array_has_refs_unwrap");                       // unwrap it
    emitter.instruction("cmp rax, 5");                                          // does the cell box an associative array?
    emitter.instruction("jne __rt_array_has_refs_zero");                        // non-array payloads hold no elements
    emitter.label("__rt_array_has_refs_unwrap");
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // unbox the container pointer
    emit_branch_if_null_container(emitter, "rdi", "r10", "__rt_array_has_refs_zero");
    emitter.instruction("jmp __rt_array_has_refs");                             // re-dispatch on the unboxed container
    emitter.label("__rt_array_has_refs_one");
    emitter.instruction("mov rax, 1");                                          // result: a reference element exists
    emitter.instruction("ret");                                                 // return to caller
    emitter.label("__rt_array_has_refs_zero");
    emitter.instruction("xor rax, rax");                                        // result: no reference element
    emitter.instruction("ret");                                                 // return to caller
}
