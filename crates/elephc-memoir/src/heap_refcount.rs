//! Purpose:
//! Owns inline native heap header operations used at compiler boundaries.
//!
//! Called from:
//! - Eval object boxing and in-place boxed integer updates.
//!
//! Key details:
//! - Post-boxing release requires another live owner.
//! - The in-place update keeps its previously loaded unique count across arithmetic.

use crate::{abi, Arch, AssemblyEmitter, Emitter, TargetAbi};

/// Returns the object identity that the next release of a borrowed Mixed box would retire.
pub fn emit_final_object_identity(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("cbz x0, __elephc_eval_value_final_object_none");   // null handles cannot release an object
        emitter.label("__elephc_eval_value_final_object_loop");
        emit_load_owner_count(emitter, "w9", "x0");
        emitter.instruction("cmp w9, #1");                                      // only the last Mixed owner can free the wrapped payload
        emitter.instruction("b.ne __elephc_eval_value_final_object_none");      // non-final wrapper releases cannot run destructors yet
        emitter.instruction("ldr x9, [x0]");                                    // load the current Mixed runtime tag
        crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::MIXED);  // the Mixed tag means the payload is another boxed value
        emitter.instruction("b.ne __elephc_eval_value_final_object_check_object"); // concrete payloads can be tested for object ownership
        emitter.instruction("ldr x0, [x0, #8]");                                // follow the nested Mixed payload pointer
        emitter.instruction("cbnz x0, __elephc_eval_value_final_object_loop");  // continue while nested Mixed payloads are present
        emitter.instruction("b __elephc_eval_value_final_object_none");         // null nested payloads cannot release an object
        emitter.label("__elephc_eval_value_final_object_check_object");
        crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::OBJECT); // the object tag means the concrete payload is a PHP object
        emitter.instruction("b.ne __elephc_eval_value_final_object_none");      // non-object releases have no dynamic destructor
        emitter.instruction("ldr x9, [x0, #8]");                                // load the object payload pointer from the Mixed cell
        crate::layout::emit_branch_if_null_container(
            emitter,
            "x9",
            "x10",
            "__elephc_eval_value_final_object_none",
        );
        emit_load_owner_count(emitter, "w10", "x9");
        emitter.instruction("cmp w10, #1");                                     // only the final object owner can run the destructor
        emitter.instruction("csel x0, x9, xzr, eq");                            // return object identity only for the final release
        emitter.instruction("ret");                                             // return the candidate object identity to Rust
        emitter.label("__elephc_eval_value_final_object_none");
        emitter.instruction("mov x0, xzr");                                     // report that no dynamic destructor should run
        emitter.instruction("ret");                                             // return zero to Rust
    } else {
        emitter.instruction("mov rax, rdi");                                    // inspect the C boxed Mixed argument without changing refcounts
        emitter.instruction("test rax, rax");                                   // null handles cannot release an object
        emitter.instruction("jz __elephc_eval_value_final_object_none_x86");    // report no final object for null handles
        emitter.label("__elephc_eval_value_final_object_loop_x86");
        emit_load_owner_count(emitter, "r10d", "rax");
        emitter.instruction("cmp r10d, 1");                                     // only the last Mixed owner can free the wrapped payload
        emitter.instruction("jne __elephc_eval_value_final_object_none_x86");   // non-final wrapper releases cannot run destructors yet
        emitter.instruction("mov r10, QWORD PTR [rax]");                        // load the current Mixed runtime tag
        crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::MIXED); // the Mixed tag means the payload is another boxed value
        emitter.instruction("jne __elephc_eval_value_final_object_check_object_x86"); // concrete payloads can be tested for object ownership
        emitter.instruction("mov rax, QWORD PTR [rax + 8]");                    // follow the nested Mixed payload pointer
        emitter.instruction("test rax, rax");                                   // null nested payloads cannot release an object
        emitter.instruction("jnz __elephc_eval_value_final_object_loop_x86");   // continue while nested Mixed payloads are present
        emitter.instruction("jmp __elephc_eval_value_final_object_none_x86");   // return zero for null nested payloads
        emitter.label("__elephc_eval_value_final_object_check_object_x86");
        crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::OBJECT); // the object tag means the concrete payload is a PHP object
        emitter.instruction("jne __elephc_eval_value_final_object_none_x86");   // non-object releases have no dynamic destructor
        emitter.instruction("mov r10, QWORD PTR [rax + 8]");                    // load the object payload pointer from the Mixed cell
        crate::layout::emit_branch_if_null_container(
            emitter,
            "r10",
            "r11",
            "__elephc_eval_value_final_object_none_x86",
        );
        emit_load_owner_count(emitter, "r11d", "r10");
        emitter.instruction("cmp r11d, 1");                                     // only the final object owner can run the destructor
        emitter.instruction("jne __elephc_eval_value_final_object_none_x86");   // defer destructor execution until object refcount is final
        emitter.instruction("mov rax, r10");                                    // return the object identity pointer to Rust
        emitter.instruction("ret");                                             // finish the final-object query
        emitter.label("__elephc_eval_value_final_object_none_x86");
        emitter.instruction("xor eax, eax");                                    // report that no dynamic destructor should run
        emitter.instruction("ret");                                             // return zero to Rust
    }
}

/// Reads the unmasked count of a known-live allocation into a 32-bit register.
pub fn emit_load_owner_count(emitter: &mut impl Emitter, count: &str, payload: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("ldr {count}, [{payload}, #-12]")), // read the compact owner count
        Arch::X86_64 => emitter.instruction(&format!("mov {count}, DWORD PTR [{payload} - 12]")), // read the compact owner count
    }
}

/// Compares a known-live x86-64 allocation's raw count without clobbering a register.
pub fn emit_compare_owner_count_x86_64(emitter: &mut impl Emitter, payload: &str, count: u32) {
    emitter.instruction(&format!("cmp DWORD PTR [{payload} - 12], {count}"));   // check the complete physical owner count
}

/// Drops the collector-only pin from a physical owner count with no native call.
/// The flags register pair identifies the same scratch register at each needed width.
pub fn emit_subtract_collector_pin(
    emitter: &mut impl Emitter, payload: &str, count: &str, flags: (&str, &str),
) {
    let (word, low) = flags;
    crate::heap_kind::emit_load_metadata(emitter, word, payload);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ubfx {word}, {word}, #18, #1"));      // isolate the collector-only owner bit
            emitter.instruction(&format!("sub {count}, {count}, {low}"));       // keep only the externally assigned owners
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("shr {word}, 18"));                    // position the collector-only owner bit
            emitter.instruction(&format!("and {low}, 1"));                      // isolate the collector-only owner bit
            emitter.instruction(&format!("sub {count}, {low}"));                // keep only the externally assigned owners
        }
    }
}

/// Loads the number of reference owners visible to PHP after excluding internal leases.
pub fn emit_load_logical_reference_owners(
    emitter: &mut impl Emitter,
    reference: &str,
    count: (&str, &str),
    flags: (&str, &str),
    scan: (&str, &str),
    prefix: &str,
) {
    emit_load_owner_count(emitter, count.1, reference);
    emit_subtract_collector_pin(emitter, reference, count.1, flags);
    crate::reference_cells::validation_pins::subtract(
        emitter, reference, count.0, scan.0, scan.1, prefix,
    );
}

/// Drops the original allocation owner after a fresh boxed owner has retained it.
pub fn emit_drop_after_boxing(emitter: &mut (impl AssemblyEmitter + TargetAbi)) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr w9, [x0, #-12]");                          // load the raw object refcount after Mixed boxing retained it
            emitter.instruction("sub w9, w9, #1");                              // consume the allocator-owned object reference locally
            emitter.instruction("str w9, [x0, #-12]");                          // leave the boxed Mixed as the sole object owner
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10d, DWORD PTR [rax - 12]");              // load the raw object refcount after Mixed boxing retained it
            emitter.instruction("sub r10d, 1");                                 // consume the allocator-owned object reference locally
            emitter.instruction("mov DWORD PTR [rax - 12], r10d");              // leave the boxed Mixed as the sole object owner
        }
    }
}

/// Loads the candidate's refcount and branches unless it is uniquely owned.
///
/// The candidate must be a managed cell. Leaves the count in w12 or r10d for later retention.
pub fn emit_require_unique_cell(emitter: &mut (impl AssemblyEmitter + TargetAbi), fallback: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr w12, [x0, #-12]");                         // load the heap block's reference count
            emitter.instruction("cmp w12, #1");                                 // is this the sole owner of the cell?
            emitter.instruction(&format!("b.ne {fallback}"));                   // shared cells must not be mutated through one alias
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10d, DWORD PTR [rax - 12]");              // load the heap block's reference count
            emitter.instruction("cmp r10d, 1");                                 // is this the sole owner of the cell?
            emitter.instruction(&format!("jne {fallback}"));                    // shared cells must not be mutated through one alias
        }
    }
}

/// Writes the staged integer into a unique cell and publishes an additional result owner.
///
/// The caller supplies the new payload in x10 or r8 and the count from the uniqueness check.
pub fn emit_commit_unique_integer(emitter: &mut (impl AssemblyEmitter + TargetAbi)) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("str x10, [x0, #8]");                           // publish the integer payload
            emitter.instruction("add w12, w12, #1");                            // retain one reference for the owned result
            emitter.instruction("str w12, [x0, #-12]");                         // record the retained result owner
        }
        Arch::X86_64 => {
            emitter.instruction("mov QWORD PTR [rax + 8], r8");                 // publish the integer payload
            emitter.instruction("add r10d, 1");                                 // retain one reference for the owned result
            emitter.instruction("mov DWORD PTR [rax - 12], r10d");              // record the retained result owner
        }
    }
}

/// Marks an owned string whose identity lease must be retired during heap release.
pub fn emit_mark_string_identity(emitter: &mut (impl AssemblyEmitter + TargetAbi), pointer: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr w9, [{pointer}, #-8]"));          // load the allocation kind word before registering identity metadata
            emitter.instruction(&format!("mov w10, #{}", crate::layout::MBSTRING_IDENTITY_TRACKED)); // materialize the tracked-identity header flag
            emitter.instruction("orr w9, w9, w10");                             // mark this allocation as carrying mbstring identity metadata
            emitter.instruction(&format!("str w9, [{pointer}, #-8]"));          // publish the flag so the free path can skip untracked strings
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("or QWORD PTR [{pointer} - 8], 0x{:x}", crate::layout::MBSTRING_IDENTITY_TRACKED)); // mark this allocation as carrying mbstring identity metadata
        }
    }
}

/// Returns whether the known cell has an owner in addition to the caller's retained pin.
pub fn emit_has_other_owner(emitter: &mut (impl AssemblyEmitter + TargetAbi), done: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz x0, {done}"));                    // an absent cell cannot have another owner
            emitter.instruction("ldr w9, [x0, #-12]");                          // read the uniform heap reference count
            emitter.instruction("cmp w9, #1");                                  // the pending write owns one retained cell reference
            emitter.instruction("cset x0, hi");                                 // another owner keeps the selected parent attached
        }
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // an absent cell cannot have another owner
            emitter.instruction(&format!("jz {done}"));                         // retain the zero result for an absent cell
            emitter.instruction("cmp DWORD PTR [rax - 12], 1");                 // compare the uniform heap reference count with the pending pin
            emitter.instruction("seta al");                                     // another owner keeps the selected parent attached
            emitter.instruction("movzx eax, al");                               // materialize the complete PHP boolean result
        }
    }
}

/// Branches when only the current owner holds the known allocation.
pub fn emit_branch_if_at_most_one_owner(emitter: &mut (impl AssemblyEmitter + TargetAbi), done: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr w9, [x0, #-12]");                          // load the allocation refcount
            emitter.instruction("cmp w9, #1");                                  // a sole owner has no alias to preserve
            emitter.instruction(&format!("b.ls {done}"));                       // skip the shared-owner path
        }
        Arch::X86_64 => {
            emitter.instruction("cmp DWORD PTR [rax - 12], 1");                 // compare the allocation refcount against one
            emitter.instruction(&format!("jbe {done}"));                        // skip the shared-owner path
        }
    }
}

/// Compares physical box and array owners after discounting the compiler's pending leases.
pub fn emit_boxed_array_liveness(
    emitter: &mut impl Emitter, payload: &str, live: &str, done: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz x0, {live}"));                    // non-array absent cells keep their existing update semantics
            emitter.instruction("ldr x9, [x0]");                                // inspect the canonical PHP cell tag
            crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::INDEXED_ARRAY); // the indexed-array tag owns an array payload
            emitter.instruction(&format!("b.eq {payload}"));                    // indexed arrays use the shared payload owner check
            crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::ASSOC_ARRAY); // the associative-array tag owns a hash payload
            emitter.instruction(&format!("b.ne {live}"));                       // do not cancel object or scalar offset behavior here
            emitter.label(payload);
            emitter.instruction("ldr w10, [x0, #-12]");                         // one cell owner is the pending compiler lease
            emitter.instruction("ldr x9, [x0, #8]");                            // separately boxed copies can retain this array payload
            emitter.instruction("ldr w9, [x9, #-12]");                          // inspect the payload independent owner count
            emitter.instruction("add x9, x9, x10");                             // count every cell and independently boxed payload owner
            emitter.instruction("cmp x9, #3");                                  // discount two compiler-held references and require one PHP owner
            emitter.instruction("cset x0, eq");                                 // multiple payload copies must cancel rather than share the write
            emitter.instruction(&format!("b {done}"));                          // keep the complete liveness result
            emitter.label(live);
            emitter.instruction("mov x0, #1");                                  // preserve live arrays and non-array update semantics
        }
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // recognize a non-array absent cell
            emitter.instruction(&format!("jz {live}"));                         // absent cells retain their existing update semantics
            crate::emit_compare_value_tag(emitter, "QWORD PTR [rax]", crate::ValueTag::INDEXED_ARRAY); // the indexed-array tag owns an array payload
            emitter.instruction(&format!("je {payload}"));                      // indexed arrays share the payload owner check
            crate::emit_compare_value_tag(emitter, "QWORD PTR [rax]", crate::ValueTag::ASSOC_ARRAY); // the associative-array tag owns a hash payload
            emitter.instruction(&format!("jne {live}"));                        // do not cancel object or scalar offset behavior here
            emitter.label(payload);
            emitter.instruction("mov r11d, DWORD PTR [rax - 12]");              // one cell owner is the pending compiler lease
            emitter.instruction("mov r10, QWORD PTR [rax + 8]");                // a separately boxed copy can own the same payload
            emitter.instruction("mov r10d, DWORD PTR [r10 - 12]");              // count every independently boxed payload owner
            emitter.instruction("add r11, r10");                                // include both compiler-held references without 32-bit overflow
            emitter.instruction("cmp r11, 3");                                  // require exactly one surviving PHP owner after discounting leases
            emitter.instruction("sete al");                                     // multiple payload copies must cancel rather than share the write
            emitter.instruction("movzx rax, al");                               // return the complete boolean result
            emitter.instruction(&format!("jmp {done}"));                        // keep the complete liveness result
            emitter.label(live);
            emitter.instruction("mov eax, 1");                                  // preserve live arrays and non-array update semantics
        }
    }
    emitter.label(done);
}

/// Returns whether a C ABI persistent reference remains shared after internal pins are discounted.
pub fn emit_logical_reference_sharing(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("cbz x0, __elephc_eval_reference_unshared");        // null cannot own a PHP reference
        emitter.instruction("ldr x9, [x0]");                                    // inspect the boxed runtime tag
        crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::MIXED); // persistent references use nested Mixed storage
        emitter.instruction("b.ne __elephc_eval_reference_unshared");           // ordinary boxes have no writable reference
        emitter.instruction("ldr x9, [x0, #16]");                               // inspect the persistent reference flag
        emitter.instruction("cmp x9, #1");                                      // flag one identifies a PHP reference
        emitter.instruction("b.ne __elephc_eval_reference_unshared");           // unrelated nested boxes remain ordinary
        emit_load_owner_count(emitter, "w9", "x0");
        emit_subtract_collector_pin(emitter, "x0", "w9", ("x10", "w10"));
        crate::reference_cells::validation_pins::subtract(
            emitter, "x0", "x9", "x10", "x11", "__elephc_eval_reference_shared",
        );
        emitter.instruction("cmp w9, #1");                                      // one owner separates during array COW
        emitter.instruction("cset x0, hi");                                     // another owner keeps the reference shared
        emitter.instruction("ret");                                             // return the sharing predicate
        emitter.label("__elephc_eval_reference_unshared");
        emitter.instruction("mov x0, #0");                                      // report a singleton or ordinary value
        emitter.instruction("ret");                                             // leave the borrowed wrapper untouched
    } else {
        emitter.instruction("test rdi, rdi");                                   // null cannot own a PHP reference
        emitter.instruction("jz __elephc_eval_reference_unshared");             // skip an absent boxed value
        crate::emit_compare_value_tag(emitter, "QWORD PTR [rdi]", crate::ValueTag::MIXED); // persistent references use nested Mixed storage
        emitter.instruction("jne __elephc_eval_reference_unshared");            // ordinary boxes have no writable reference
        emitter.instruction("cmp QWORD PTR [rdi + 16], 1");                     // inspect the persistent reference flag
        emitter.instruction("jne __elephc_eval_reference_unshared");            // unrelated nested boxes remain ordinary
        emit_load_owner_count(emitter, "eax", "rdi");
        emit_subtract_collector_pin(emitter, "rdi", "eax", ("r10", "r10d"));
        crate::reference_cells::validation_pins::subtract(
            emitter, "rdi", "rax", "r10", "r11", "__elephc_eval_reference_shared",
        );
        emitter.instruction("cmp eax, 1");                                      // one owner separates during array COW
        emitter.instruction("seta al");                                         // another owner keeps the reference shared
        emitter.instruction("movzx eax, al");                                   // normalize the sharing predicate
        emitter.instruction("ret");                                             // leave the borrowed wrapper untouched
        emitter.label("__elephc_eval_reference_unshared");
        emitter.instruction("xor eax, eax");                                    // report a singleton or ordinary value
        emitter.instruction("ret");                                             // return the sharing predicate
    }
}

/// Returns the raw or flag-masked native owner count for a live C pointer.
pub fn emit_c_owner_count(emitter: &mut impl Emitter, name: &str, mask_high_bit: bool) {
    emitter.label_global(&emitter.extern_symbol(name));
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr w0, [x0, #-12]");                          // read the compact native refcount
            if mask_high_bit {
                emitter.instruction("and w0, w0, #0x7fffffff");                 // ignore the header's top flag bit
            }
        }
        Arch::X86_64 => {
            emitter.instruction("mov eax, DWORD PTR [rdi - 12]");               // read the compact native refcount
            if mask_high_bit {
                emitter.instruction("and eax, 0x7fffffff");                     // ignore the header's top flag bit
            }
        }
    }
    emitter.emit_return();
}

/// Emits the diagnostic query for the logical refcount and kind of a live payload.
pub fn emit_vd_owner_count(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: vd_owner_count ---");
    emitter.label_global("__rt_vd_owner_count");
    if emitter.arch() == Arch::X86_64 {
        emitter.instruction("test dil, 7");                                     // allocation bases are 8-byte aligned
        emitter.instruction("jnz __rt_vd_owner_count_none");                    // a misaligned pointer is no heap base
        abi::emit_symbol_address(emitter, "r8", "_heap_buf");
        emitter.instruction("mov r9, rdi");                                     // copy the pointer before deriving its heap offset
        emitter.instruction("sub r9, r8");                                      // heap-relative byte offset (wraps high below the heap)
        emitter.instruction("cmp r9, 16");                                      // the first payload follows a 16-byte header
        emitter.instruction("jb __rt_vd_owner_count_none");                     // no payload starts this low
        abi::emit_symbol_address(emitter, "r8", "_heap_off");
        emitter.instruction("cmp r9, QWORD PTR [r8]");                          // is the offset inside the bump extent?
        emitter.instruction("jae __rt_vd_owner_count_none");                    // outside the heap: static or foreign data
        emitter.instruction("mov r10, r9");                                     // offset → bitmap byte index
        emitter.instruction("shr r10, 6");                                      // one bitmap byte covers 64 heap bytes
        abi::emit_symbol_address(emitter, "r8", "_heap_live_bases");
        emitter.instruction("movzx r10d, BYTE PTR [r8 + r10]");                 // load the bitmap byte that owns this granule
        emitter.instruction("mov rcx, r9");                                     // offset → granule bit index
        emitter.instruction("shr rcx, 3");                                      // one bit per 8-byte granule
        emitter.instruction("and ecx, 7");                                      // bit within the bitmap byte
        emitter.instruction("shr r10d, cl");                                    // move this granule's bit to bit 0
        emitter.instruction("test r10d, 1");                                    // is this an exact live allocation base?
        emitter.instruction("jz __rt_vd_owner_count_none");                     // interior views and freed blocks carry no count
        emitter.instruction("movzx edx, BYTE PTR [rdi - 8]");                   // uniform heap kind from the header's kind word
        emitter.instruction("test edx, edx");                                   // kind 0 is a raw helper buffer
        emitter.instruction("jz __rt_vd_owner_count_none");                     // raw buffers are not PHP values
        emitter.instruction("mov eax, DWORD PTR [rdi - 12]");                   // 32-bit reference count from the header
        emitter.instruction("cmp edx, 3");                                      // is it a hash?
        emitter.instruction("jne __rt_vd_owner_count_done");                    // other kinds count every owner
        emitter.instruction("sub rax, QWORD PTR [rdi + 48]");                   // a hash's pins are internal roots, not PHP owners
        emitter.label("__rt_vd_owner_count_done");
        emitter.instruction("ret");                                             // count in rax, kind in rdx
        emitter.label("__rt_vd_owner_count_none");
        emitter.instruction("xor eax, eax");                                    // no counter
        emitter.instruction("xor edx, edx");                                    // no heap kind
        emitter.instruction("ret");                                             // report an uncounted value
        return;
    }

    emitter.instruction("tst x0, #7");                                          // allocation bases are 8-byte aligned
    emitter.instruction("b.ne __rt_vd_owner_count_none");                       // a misaligned pointer is no heap base
    abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("sub x10, x0, x9");                                     // heap-relative byte offset (wraps high below the heap)
    emitter.instruction("cmp x10, #16");                                        // the first payload follows a 16-byte header
    emitter.instruction("b.lo __rt_vd_owner_count_none");                       // no payload starts this low
    abi::emit_symbol_address(emitter, "x11", "_heap_off");
    emitter.instruction("ldr x11, [x11]");                                      // current bump extent
    emitter.instruction("cmp x10, x11");                                        // is the offset inside the bump extent?
    emitter.instruction("b.hs __rt_vd_owner_count_none");                       // outside the heap: static or foreign data
    emitter.instruction("lsr x12, x10, #6");                                    // one bitmap byte covers 64 heap bytes
    abi::emit_symbol_address(emitter, "x11", "_heap_live_bases");
    emitter.instruction("ldrb w12, [x11, x12]");                                // load the bitmap byte that owns this granule
    emitter.instruction("lsr x13, x10, #3");                                    // one bit per 8-byte granule
    emitter.instruction("and x13, x13, #7");                                    // bit within the bitmap byte
    emitter.instruction("lsr w12, w12, w13");                                   // move this granule's bit to bit 0
    emitter.instruction("tbz w12, #0, __rt_vd_owner_count_none");               // interior views and freed blocks carry no count
    emitter.instruction("ldrb w1, [x0, #-8]");                                  // uniform heap kind from the header's kind word
    emitter.instruction("cbz w1, __rt_vd_owner_count_none");                    // raw helper buffers are not PHP values
    emitter.instruction("ldr w9, [x0, #-12]");                                  // 32-bit reference count from the header
    emitter.instruction("cmp x1, #3");                                          // is it a hash?
    emitter.instruction("b.ne __rt_vd_owner_count_done");                       // other kinds count every owner
    emitter.instruction("ldr x10, [x0, #48]");                                  // the hash's internal pins
    emitter.instruction("sub x9, x9, x10");                                     // pins are internal roots, not PHP owners
    emitter.label("__rt_vd_owner_count_done");
    emitter.instruction("mov x0, x9");                                          // count in x0, kind in x1
    emitter.instruction("ret");                                                 // return the owner count
    emitter.label("__rt_vd_owner_count_none");
    emitter.instruction("mov x0, #0");                                          // no counter
    emitter.instruction("mov x1, #0");                                          // no heap kind
    emitter.instruction("ret");                                                 // report an uncounted value
}
