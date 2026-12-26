//! Purpose:
//! Finds the property of one object that corresponds to a property of another object of the
//! same class, so `==` compares properties by name.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::compare`.
//! - `__rt_obj_loose_eq`, once per property of its left operand.
//!
//! Key details:
//! - Declared properties share a descriptor, so they only match at their own index. This keeps
//!   a parent's private property apart from a child property of the same name.
//! - Dynamic properties follow insertion order, which PHP ignores: a mismatch at the same index
//!   walks the other object's dynamic hash once.
//! - An integer-like dynamic name is stored as an integer key with length -1. An uninitialized
//!   property has length -2, which matches only another uninitialized one. An empty name is a
//!   real name with length 0.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits the property matcher and the key helpers it calls for the active target.
pub fn emit_obj_prop_match(emitter: &mut Emitter) {
    emit_prop_rows(emitter);
    emit_prop_key(emitter);
    emit_prop_match(emitter);
}

/// Emits `__rt_obj_prop_rows`: AArch64 `x0` / x86_64 `rdi` = object; returns the number of
/// declared property rows of its class in `x0` / `rax`.
fn emit_prop_rows(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: obj_prop_rows ---");
    emitter.label_global("__rt_obj_prop_rows");
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- find the class descriptor, if the class id has one --
            emitter.instruction("ldr x9, [x0]");                                // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "x10", "_class_gc_desc_count");
            emitter.instruction("ldr x10, [x10]");                              // load the number of registered class ids
            emitter.instruction("mov x0, #0");                                  // an unknown class declares no rows
            emitter.instruction("cmp x9, x10");                                 // is the class id within the descriptor table?
            emitter.instruction("b.hs __rt_obj_prop_rows_done");                // keep the zero answer for an unknown class
            abi::emit_symbol_address(emitter, "x11", "_class_prop_desc_ptrs");
            emitter.instruction("ldr x11, [x11, x9, lsl #3]");                  // load this class's property descriptor
            emitter.instruction("ldr x0, [x11]");                               // the row count sits at descriptor offset 0
            emitter.label("__rt_obj_prop_rows_done");
            emitter.instruction("ret");                                         // return the declared row count
        }
        Arch::X86_64 => {
            // -- find the class descriptor, if the class id has one --
            emitter.instruction("mov r9, QWORD PTR [rdi]");                     // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "r10", "_class_gc_desc_count");
            emitter.instruction("xor eax, eax");                                // an unknown class declares no rows
            emitter.instruction("cmp r9, QWORD PTR [r10]");                     // is the class id within the descriptor table?
            emitter.instruction("jae __rt_obj_prop_rows_done_x86");             // keep the zero answer for an unknown class
            abi::emit_symbol_address(emitter, "r11", "_class_prop_desc_ptrs");
            emitter.instruction("mov r11, QWORD PTR [r11 + r9 * 8]");           // load this class's property descriptor
            emitter.instruction("mov rax, QWORD PTR [r11]");                    // the row count sits at descriptor offset 0
            emitter.label("__rt_obj_prop_rows_done_x86");
            emitter.instruction("ret");                                         // return the declared row count
        }
    }
}

/// Emits `__rt_obj_prop_key`: AArch64 `x0`/`x1` / x86_64 `rdi`/`rsi` = object and property index;
/// returns the borrowed name in `x1`/`x2` / `rax`/`rdx`, an integer key with length -1, or a
/// zero key with length -2 when the property is absent or uninitialized.
fn emit_prop_key(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: obj_prop_key ---");
    emitter.label_global("__rt_obj_prop_key");
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- set up the key-lookup frame --
            emitter.instruction("sub sp, sp, #32");                             // reserve the object, index, and frame linkage
            emitter.instruction("stp x29, x30, [sp, #16]");                     // save frame pointer and return address
            emitter.instruction("add x29, sp, #16");                            // establish the key-lookup frame pointer
            emitter.instruction("stp x0, x1, [sp]");                            // keep the object and property index
            // -- a named property is its own key --
            emitter.instruction("bl __rt_obj_prop_name");                       // x1/x2 = bare name, empty when there is none
            emitter.instruction("cbnz x2, __rt_obj_prop_key_done");             // a named property needs no raw key
            // -- otherwise read the raw key of a dynamic property --
            emitter.instruction("ldr x0, [sp]");                                // reload the object
            abi::emit_call_label(emitter, "__rt_obj_prop_rows"); // count the class's declared property rows
            emitter.instruction("mov x9, x0");                                  // keep the declared row count
            emitter.instruction("ldp x0, x1, [sp]");                            // reload the object and property index
            emitter.instruction("subs x1, x1, x9");                             // index past the declared rows = dynamic ordinal
            emitter.instruction("b.lt __rt_obj_prop_key_none");                 // an unnamed declared row is uninitialized
            emitter.instruction("bl __rt_obj_dyn_prop_at");                     // x0=found x1=raw key x2=length, -1 for an integer
            emitter.instruction("cbnz x0, __rt_obj_prop_key_done");             // return the integer key with its marker length
            emitter.label("__rt_obj_prop_key_none");
            emitter.instruction("mov x1, #0");                                  // an absent property has a zero key
            emitter.instruction("mov x2, #-2");                                 // and the missing-key marker length
            emitter.label("__rt_obj_prop_key_done");
            emitter.instruction("ldp x29, x30, [sp, #16]");                     // restore frame pointer and return address
            emitter.instruction("add sp, sp, #32");                             // release the key-lookup frame
            emitter.instruction("ret");                                         // return the borrowed key pair
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the key-lookup frame pointer
            // -- reserve the key-lookup slots --
            emitter.instruction("sub rsp, 16");                                 // reserve the object and property index
            emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                // keep the object
            emitter.instruction("mov QWORD PTR [rbp - 16], rsi");               // keep the property index
            // -- a named property is its own key --
            emitter.instruction("call __rt_obj_prop_name");                     // rax/rdx = bare name, empty when there is none
            emitter.instruction("test rdx, rdx");                               // does the property have a name?
            emitter.instruction("jnz __rt_obj_prop_key_done_x86");              // a named property needs no raw key
            // -- otherwise read the raw key of a dynamic property --
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // reload the object
            abi::emit_call_label(emitter, "__rt_obj_prop_rows"); // count the class's declared property rows
            // -- otherwise read the raw key of a dynamic property --
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // reload the object for the dynamic lookup
            emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");               // reload the property index
            emitter.instruction("sub rsi, rax");                                // index past the declared rows = dynamic ordinal
            emitter.instruction("jl __rt_obj_prop_key_none_x86");               // an unnamed declared row is uninitialized
            emitter.instruction("call __rt_obj_dyn_prop_at");                   // rax=found rdi=raw key rdx=length, -1 for an integer
            emitter.instruction("test rax, rax");                               // was the dynamic property found?
            emitter.instruction("mov rax, rdi");                                // return the raw key in the string pointer register
            emitter.instruction("jnz __rt_obj_prop_key_done_x86");              // return the integer key with its marker length
            emitter.label("__rt_obj_prop_key_none_x86");
            emitter.instruction("xor eax, eax");                                // an absent property has a zero key
            emitter.instruction("mov rdx, -2");                                 // and the missing-key marker length
            emitter.label("__rt_obj_prop_key_done_x86");
            emitter.instruction("leave");                                       // release the key-lookup frame
            emitter.instruction("ret");                                         // return the borrowed key pair
        }
    }
}

/// Emits `__rt_obj_prop_match`: AArch64 `x0`/`x1`/`x2` / x86_64 `rdi`/`rsi`/`rdx` = left object,
/// right object and left property index; returns the right property index, or -1 when absent.
fn emit_prop_match(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: obj_prop_match ---");
    emitter.label_global("__rt_obj_prop_match");
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- set up the match frame --
            emitter.instruction("sub sp, sp, #64");                             // reserve the match frame
            emitter.instruction("stp x29, x30, [sp, #48]");                     // save frame pointer and return address
            emitter.instruction("add x29, sp, #48");                            // establish the match frame pointer
            // -- probe the same index on the right object first --
            emitter.instruction("stp x1, x2, [sp]");                            // keep the right object and the first candidate index
            emitter.instruction("mov x1, x2");                                  // pass the left property index
            abi::emit_call_label(emitter, "__rt_obj_prop_key"); // fetch the borrowed property key
            emitter.instruction("stp x1, x2, [sp, #16]");                       // keep the left property key
            emitter.instruction("str xzr, [sp, #32]");                          // the search over dynamic properties has not started
            emitter.instruction("ldp x0, x1, [sp]");                            // pass the right object and the candidate index
            abi::emit_call_label(emitter, "__rt_obj_prop_key"); // fetch the borrowed property key
            // -- compare the candidate key with the left key --
            emitter.label("__rt_obj_prop_match_compare");
            emitter.instruction("ldp x3, x4, [sp, #16]");                       // reload the left property key
            emitter.instruction("cmp x2, x4");                                  // do the key lengths match?
            emitter.instruction("b.ne __rt_obj_prop_match_next");               // different lengths are different keys
            emitter.instruction("cmp x1, x3");                                  // is it the same name storage or integer key?
            emitter.instruction("b.eq __rt_obj_prop_match_hit");                // identical keys need no byte comparison
            emitter.instruction("cmp x4, #0");                                  // is this a name rather than a marked key?
            emitter.instruction("b.eq __rt_obj_prop_match_hit");                // two empty names are equal wherever they are stored
            emitter.instruction("b.lt __rt_obj_prop_match_next");               // integer and absent keys only match exactly
            abi::emit_call_label(emitter, "__rt_str_eq"); // compare the two names byte by byte
            emitter.instruction("cbnz x0, __rt_obj_prop_match_hit");            // the names are equal
            // -- search the right object's dynamic properties --
            emitter.label("__rt_obj_prop_match_next");
            emitter.instruction("ldr x0, [sp, #32]");                           // load the hash of a running search
            emitter.instruction("cbnz x0, __rt_obj_prop_match_advance");        // continue the search
            emitter.instruction("ldr x0, [sp]");                                // reload the right object
            abi::emit_call_label(emitter, "__rt_obj_prop_rows"); // count the class's declared property rows
            emitter.instruction("ldr x9, [sp, #8]");                            // reload the property index
            emitter.instruction("cmp x9, x0");                                  // is this a declared property?
            emitter.instruction("b.lo __rt_obj_prop_match_miss");               // a declared property only matches its own slot
            emitter.instruction("sub x0, x0, #1");                              // start one before the first dynamic property
            emitter.instruction("str x0, [sp, #8]");                            // save the search position
            emitter.instruction("ldr x0, [sp]");                                // reload the right object
            abi::emit_call_label(emitter, "__rt_obj_dump_dyn_props"); // x0 = borrowed dynamic-property hash, or 0
            emitter.instruction("cbz x0, __rt_obj_prop_match_miss");            // there is no dynamic property to search
            emitter.instruction("stp x0, xzr, [sp, #32]");                      // walk the hash once, from its first entry
            // -- advance the dynamic-property walk --
            emitter.label("__rt_obj_prop_match_advance");
            emitter.instruction("ldr x1, [sp, #40]");                           // pass the hash cursor
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value"); // x0 = next cursor, x1/x2 = borrowed key
            emitter.instruction("cmn x0, #1");                                  // did the walk end? the last entry comes with cursor -2
            emitter.instruction("b.eq __rt_obj_prop_match_miss");               // every dynamic property was probed
            emitter.instruction("str x0, [sp, #40]");                           // save the advanced cursor
            emitter.instruction("ldr x10, [sp, #8]");                           // reload the search position
            emitter.instruction("add x10, x10, #1");                            // advance to the property the cursor yielded
            emitter.instruction("str x10, [sp, #8]");                           // save the new search position
            emitter.instruction("b __rt_obj_prop_match_compare");               // compare its key with the left one
            // -- return the index, or -1 for a missing property --
            emitter.label("__rt_obj_prop_match_miss");
            emitter.instruction("mov x0, #-1");                                 // the right object lacks this property
            emitter.instruction("b __rt_obj_prop_match_done");                  // return the miss
            emitter.label("__rt_obj_prop_match_hit");
            emitter.instruction("ldr x0, [sp, #8]");                            // return the matching index
            emitter.label("__rt_obj_prop_match_done");
            emitter.instruction("ldp x29, x30, [sp, #48]");                     // restore frame pointer and return address
            emitter.instruction("add sp, sp, #64");                             // release the match frame
            emitter.instruction("ret");                                         // return the property index
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the match frame pointer
            // -- reserve the match slots --
            emitter.instruction("sub rsp, 48");                                 // reserve the match frame
            // -- probe the same index on the right object first --
            emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                // keep the right object
            emitter.instruction("mov QWORD PTR [rbp - 16], rdx");               // keep the first candidate index
            emitter.instruction("mov rsi, rdx");                                // pass the left property index
            abi::emit_call_label(emitter, "__rt_obj_prop_key"); // fetch the borrowed property key
            emitter.instruction("mov QWORD PTR [rbp - 24], rax");               // keep the left property key
            emitter.instruction("mov QWORD PTR [rbp - 32], rdx");               // keep the left key length
            emitter.instruction("mov QWORD PTR [rbp - 40], 0");                 // the search over dynamic properties has not started
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // pass the right object
            emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");               // pass the candidate index
            abi::emit_call_label(emitter, "__rt_obj_prop_key"); // fetch the borrowed property key
            // -- compare the candidate key with the left key --
            emitter.label("__rt_obj_prop_match_compare_x86");
            emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");               // reload the left key length
            emitter.instruction("cmp rdx, rcx");                                // do the key lengths match?
            emitter.instruction("jne __rt_obj_prop_match_next_x86");            // different lengths are different keys
            emitter.instruction("cmp rax, QWORD PTR [rbp - 24]");               // is it the same name storage or integer key?
            emitter.instruction("je __rt_obj_prop_match_hit_x86");              // identical keys need no byte comparison
            emitter.instruction("test rcx, rcx");                               // is this a name rather than a marked key?
            emitter.instruction("jz __rt_obj_prop_match_hit_x86");              // two empty names are equal wherever they are stored
            emitter.instruction("js __rt_obj_prop_match_next_x86");             // integer and absent keys only match exactly
            emitter.instruction("mov rdi, rax");                                // pass the right name
            emitter.instruction("mov rsi, rdx");                                // pass the right name length
            emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");               // pass the left name beside its length
            abi::emit_call_label(emitter, "__rt_str_eq"); // compare the two names byte by byte
            emitter.instruction("test rax, rax");                               // are the names equal?
            emitter.instruction("jnz __rt_obj_prop_match_hit_x86");             // the names are equal
            // -- search the right object's dynamic properties --
            emitter.label("__rt_obj_prop_match_next_x86");
            emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");               // load the hash of a running search
            emitter.instruction("test rdi, rdi");                               // is the search already running?
            emitter.instruction("jnz __rt_obj_prop_match_advance_x86");         // continue the search
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // reload the right object
            abi::emit_call_label(emitter, "__rt_obj_prop_rows"); // count the class's declared property rows
            emitter.instruction("cmp QWORD PTR [rbp - 16], rax");               // is this a declared property?
            emitter.instruction("jb __rt_obj_prop_match_miss_x86");             // a declared property only matches its own slot
            emitter.instruction("sub rax, 1");                                  // start one before the first dynamic property
            emitter.instruction("mov QWORD PTR [rbp - 16], rax");               // save the search position
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // reload the right object
            abi::emit_call_label(emitter, "__rt_obj_dump_dyn_props"); // rax = borrowed dynamic-property hash, or 0
            emitter.instruction("test rax, rax");                               // is there any dynamic property to search?
            emitter.instruction("jz __rt_obj_prop_match_miss_x86");             // there is none
            emitter.instruction("mov QWORD PTR [rbp - 40], rax");               // walk this hash once
            emitter.instruction("mov QWORD PTR [rbp - 48], 0");                 // start at its first entry
            emitter.instruction("mov rdi, rax");                                // pass the hash
            // -- advance the dynamic-property walk --
            emitter.label("__rt_obj_prop_match_advance_x86");
            emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");               // pass the hash cursor
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value"); // rax = next cursor, rdi/rdx = borrowed key
            emitter.instruction("cmp rax, -1");                                 // did the walk end? the last entry comes with cursor -2
            emitter.instruction("je __rt_obj_prop_match_miss_x86");             // every dynamic property was probed
            emitter.instruction("mov QWORD PTR [rbp - 48], rax");               // save the advanced cursor
            emitter.instruction("add QWORD PTR [rbp - 16], 1");                 // advance to the property the cursor yielded
            emitter.instruction("mov rax, rdi");                                // keep the key in the register the comparison reads
            emitter.instruction("jmp __rt_obj_prop_match_compare_x86");         // compare its key with the left one
            // -- return the index, or -1 for a missing property --
            emitter.label("__rt_obj_prop_match_miss_x86");
            emitter.instruction("mov rax, -1");                                 // the right object lacks this property
            emitter.instruction("jmp __rt_obj_prop_match_done_x86");            // return the miss
            emitter.label("__rt_obj_prop_match_hit_x86");
            emitter.instruction("mov rax, QWORD PTR [rbp - 16]");               // return the matching index
            emitter.label("__rt_obj_prop_match_done_x86");
            emitter.instruction("leave");                                       // release the match frame
            emitter.instruction("ret");                                         // return the property index
        }
    }
}
