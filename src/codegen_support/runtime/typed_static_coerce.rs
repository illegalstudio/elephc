//! Purpose:
//! Emits `__rt_typed_static_coerce`, which applies php's weak-mode scalar coercion to the value a
//! write through a reference just published into a boxed typed static slot.
//!
//! Called from:
//! - `crate::codegen_support::runtime::reference_cells::emit_reference_cells()`.
//! - `store_value_to_raw_ref_cell_as` (EIR codegen) after a Mixed reference-cell store.
//!
//! Key details:
//! - The slot is found by address in the `_typed_static_guards` table; an address with no entry
//!   (every ordinary reference) returns at once. The entry's acceptance code names the declared
//!   type (int, float, string, bool).
//! - The typed-reference guard has already judged the source, so only the scalar tags 0..=3 reach
//!   a conversion; the converted value is boxed afresh, published into the slot and the previous
//!   box released, so the slot's single owner is never shared with the source value.
//! - The conversion reuses `__rt_mixed_cast_*` and `emit_box_current_value_as_mixed`, so aarch64
//!   and x86_64 follow the same semantics as every other weak coercion.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::property_ref_cells::PROPERTY_REFERENCE_CELL_FLAG;
use crate::codegen_support::sentinels::REFERENCE_CELL_HEAP_KIND;
use crate::codegen_support::value_boxing::emit_box_current_value_as_mixed;
use crate::types::param_binding::{
    PROPERTY_REF_TYPE_BOOL, PROPERTY_REF_TYPE_FLOAT, PROPERTY_REF_TYPE_INT,
    PROPERTY_REF_TYPE_STRING,
};
use crate::types::PhpType;

/// Emits the weak-mode coercion routine for the current target.
///
/// Input: the address of the reference target (aarch64 `x0`, x86_64 `rdi`). Registers other than
/// the stack and frame pointers are clobbered; nothing is returned.
pub(super) fn emit(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_typed_static_coerce");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
    emit_cast_string_owned(emitter);
}

/// Emits `__rt_mixed_cast_string_persisted`: `__rt_mixed_cast_string` whose result is always owned.
///
/// Input: the boxed source (aarch64 `x0`, x86_64 `rax`). Output: string pointer and length in the
/// target's string result registers. A string or object payload already comes back as a fresh
/// persisted copy; an int, float or bool formats into the shared concat scratch, which the
/// next formatted value overwrites, so those tags are persisted here before a cell keeps them.
fn emit_cast_string_owned(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_mixed_cast_string_persisted");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-32]!");                   // preserve linkage and reserve the box and tag slots
            emitter.instruction("mov x29, sp");                                 // establish the helper frame
            emitter.instruction("str x0, [sp, #16]");                           // keep the boxed source
            abi::emit_call_label(emitter, "__rt_mixed_unbox");                  // expose the source runtime tag
            emitter.instruction("str x0, [sp, #24]");                           // keep the source tag
            emitter.instruction("ldr x0, [sp, #16]");                           // reload the boxed source
            abi::emit_call_label(emitter, "__rt_mixed_cast_string");            // cast to string (borrowed scratch for scalars)
            emitter.instruction("ldr x9, [sp, #24]");                           // reload the source tag
            emitter.instruction("cmp x9, #1");                                  // did a string payload come back persisted already?
            emitter.instruction("b.eq __rt_mcso_done");                         // string results are owned
            emitter.instruction("cmp x9, #6");                                  // did an object payload come back persisted already?
            emitter.instruction("b.eq __rt_mcso_done");                         // object results are owned
            abi::emit_call_label(emitter, "__rt_str_persist");                  // copy the scratch-backed text into an owned string
            emitter.label("__rt_mcso_done");
            emitter.instruction("ldp x29, x30, [sp], #32");                     // restore linkage and release the frame
            abi::emit_return(emitter);
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the helper frame
            emitter.instruction("sub rsp, 16");                                 // reserve the box and tag slots
            emitter.instruction("mov QWORD PTR [rbp - 8], rax");                // keep the boxed source
            abi::emit_call_label(emitter, "__rt_mixed_unbox");                  // expose the source runtime tag in rax
            emitter.instruction("mov QWORD PTR [rbp - 16], rax");               // keep the source tag
            emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                // reload the boxed source
            abi::emit_call_label(emitter, "__rt_mixed_cast_string");            // cast to string (borrowed scratch for scalars)
            emitter.instruction("mov r10, QWORD PTR [rbp - 16]");               // reload the source tag
            emitter.instruction("cmp r10, 1");                                  // did a string payload come back persisted already?
            emitter.instruction("je __rt_mcso_done");                           // string results are owned
            emitter.instruction("cmp r10, 6");                                  // did an object payload come back persisted already?
            emitter.instruction("je __rt_mcso_done");                           // object results are owned
            abi::emit_call_label(emitter, "__rt_str_persist");                  // copy the scratch-backed text into an owned string
            emitter.label("__rt_mcso_done");
            emitter.instruction("mov rsp, rbp");                                // release the helper frame
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            abi::emit_return(emitter);
        }
    }
}

/// Emits the aarch64 body: table lookup, tag dispatch, conversion, boxed republication.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #48");                                     // reserve target, code, old box, tag and linkage slots
    emitter.instruction("stp x29, x30, [sp, #32]");                             // preserve the caller frame and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the coercion frame
    emitter.instruction("str x0, [sp, #0]");                                    // keep the reference target address
    // -- find the typed-static guard entry whose slot address is the reference target --
    abi::emit_symbol_address(emitter, "x10", "_typed_static_guards");           // locate the registered guard table header
    emitter.instruction("ldr x11, [x10, #8]");                                  // load the number of registered entries
    emitter.instruction("ldr x10, [x10]");                                      // load the first entry address
    emitter.instruction("cbz x11, __rt_tsc_heap");                              // no registered static guards: it may still be a typed property cell
    emitter.label("__rt_tsc_scan");
    emitter.instruction("ldr x12, [x10]");                                      // load the entry's slot address
    emitter.instruction("cmp x12, x0");                                         // is this the aliased static slot?
    emitter.instruction("b.eq __rt_tsc_found");                                 // use its acceptance code
    emitter.instruction("add x10, x10, #48");                                   // advance to the next 48-byte entry
    emitter.instruction("subs x11, x11, #1");                                   // count the entry off
    emitter.instruction("b.ne __rt_tsc_scan");                                  // keep scanning
    emitter.instruction("b __rt_tsc_heap");                                     // not a static slot: it may still be a typed property cell
    emitter.label("__rt_tsc_heap");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the reference target address
    abi::emit_call_label(emitter, "__rt_gc_candidate_live");                    // is it a live managed allocation?
    emitter.instruction("cbz x0, __rt_tsc_done");                               // a stack or global address is an ordinary reference
    emitter.instruction("ldrb w10, [x0, #-8]");                                 // inspect the live allocation kind
    emitter.instruction(&format!("cmp w10, #{REFERENCE_CELL_HEAP_KIND}"));      // is this a reference cell?
    emitter.instruction("b.ne __rt_tsc_done");                                  // other allocations carry no typed-property metadata
    emitter.instruction("ldr x10, [x0, #-8]");                                  // reload the full cell header
    abi::emit_load_int_immediate(emitter, "x11", PROPERTY_REFERENCE_CELL_FLAG); // materialize the typed-property marker
    emitter.instruction("tst x10, x11");                                        // does the cell carry a typed-property guard?
    emitter.instruction("b.eq __rt_tsc_done");                                  // ordinary cells need no coercion
    emitter.instruction("ubfx x11, x10, #8, #7");                               // extract the payload descriptor tag
    emitter.instruction("cmp x11, #7");                                         // does the cell hold a boxed Mixed payload?
    emitter.instruction("b.ne __rt_tsc_done");                                  // a raw typed payload was judged by the guard and needs no cast
    emitter.instruction("mov x10, x0");                                         // the cell mirrors a guard entry's metadata offsets
    emitter.instruction("ldr x0, [sp, #0]");                                    // restore the reference target address
    emitter.label("__rt_tsc_found");
    emitter.instruction("ldr x11, [x10, #32]");                                 // load the declared-type acceptance code
    emitter.instruction("str x11, [sp, #8]");                                   // keep it across the conversion calls
    emitter.instruction("ldr x9, [x0]");                                        // load the box the store just published
    emitter.instruction("cbz x9, __rt_tsc_done");                               // an empty slot has nothing to convert
    emitter.instruction("str x9, [sp, #16]");                                   // keep the published box
    emitter.instruction("mov x0, x9");                                          // pass the box to the unboxer
    abi::emit_call_label(emitter, "__rt_mixed_unbox");                          // expose the runtime tag
    emitter.instruction("cmp x0, #3");                                          // only int, string, float and bool sources convert
    emitter.instruction("b.hi __rt_tsc_done");                                  // anything else was judged by the guard already
    emitter.instruction("str x0, [sp, #24]");                                   // keep the source tag
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the acceptance code
    emitter.instruction(&format!("cmp x10, #{PROPERTY_REF_TYPE_INT}"));         // is the static declared int?
    emitter.instruction("b.eq __rt_tsc_int");                                   // convert to int
    emitter.instruction(&format!("cmp x10, #{PROPERTY_REF_TYPE_FLOAT}"));       // is the static declared float?
    emitter.instruction("b.eq __rt_tsc_float");                                 // convert to float
    emitter.instruction(&format!("cmp x10, #{PROPERTY_REF_TYPE_STRING}"));      // is the static declared string?
    emitter.instruction("b.eq __rt_tsc_string");                                // convert to string
    emitter.instruction(&format!("cmp x10, #{PROPERTY_REF_TYPE_BOOL}"));        // is the static declared bool?
    emitter.instruction("b.eq __rt_tsc_bool");                                  // convert to bool
    emitter.instruction("b __rt_tsc_done");                                     // other declarations keep the stored value
    emitter.label("__rt_tsc_int");
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the source tag
    emitter.instruction("cbz x9, __rt_tsc_done");                               // an int already satisfies int
    emitter.instruction("ldr x0, [sp, #16]");                                   // pass the published box
    abi::emit_call_label(emitter, "__rt_mixed_cast_int");                       // weakly convert to int
    emit_box_current_value_as_mixed(emitter, &PhpType::Int);
    emitter.instruction("b __rt_tsc_store");                                    // publish the converted box
    emitter.label("__rt_tsc_float");
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the source tag
    emitter.instruction("cmp x9, #2");                                          // is the source already a float?
    emitter.instruction("b.eq __rt_tsc_done");                                  // floats satisfy float
    emitter.instruction("ldr x0, [sp, #16]");                                   // pass the published box
    abi::emit_call_label(emitter, "__rt_mixed_cast_float");                     // weakly convert to float
    emit_box_current_value_as_mixed(emitter, &PhpType::Float);
    emitter.instruction("b __rt_tsc_store");                                    // publish the converted box
    emitter.label("__rt_tsc_string");
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the source tag
    emitter.instruction("cmp x9, #1");                                          // is the source already a string?
    emitter.instruction("b.eq __rt_tsc_done");                                  // strings satisfy string
    emitter.instruction("ldr x0, [sp, #16]");                                   // pass the published box
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");                    // weakly convert to string
    emit_box_current_value_as_mixed(emitter, &PhpType::Str);
    emitter.instruction("b __rt_tsc_store");                                    // publish the converted box
    emitter.label("__rt_tsc_bool");
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the source tag
    emitter.instruction("cmp x9, #3");                                          // is the source already a bool?
    emitter.instruction("b.eq __rt_tsc_done");                                  // bools satisfy bool
    emitter.instruction("ldr x0, [sp, #16]");                                   // pass the published box
    abi::emit_call_label(emitter, "__rt_mixed_cast_bool");                      // weakly convert to bool
    emit_box_current_value_as_mixed(emitter, &PhpType::Bool);
    emitter.label("__rt_tsc_store");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the reference target address
    emitter.instruction("ldr x10, [x9]");                                       // load the box being replaced
    emitter.instruction("str x0, [x9]");                                        // publish the converted box as the slot's owner
    emitter.instruction("mov x0, x10");                                         // pass the replaced box to the releaser
    abi::emit_call_label(emitter, "__rt_decref_mixed");                         // release the replaced box
    emitter.label("__rt_tsc_done");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the caller frame and return address
    emitter.instruction("add sp, sp, #48");                                     // release the coercion frame
    abi::emit_return(emitter);
}

/// Emits the x86_64 body, mirroring the aarch64 routine step for step.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the coercion frame
    emitter.instruction("sub rsp, 48");                                         // reserve target, code, old box and tag slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the reference target address
    // -- find the typed-static guard entry whose slot address is the reference target --
    abi::emit_symbol_address(emitter, "r10", "_typed_static_guards");           // locate the registered guard table header
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");                        // load the number of registered entries
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the first entry address
    emitter.instruction("test r11, r11");                                       // is any static guard registered?
    emitter.instruction("je __rt_tsc_heap");                                    // no registered static guards: it may still be a typed property cell
    emitter.label("__rt_tsc_scan");
    emitter.instruction("cmp QWORD PTR [r10], rdi");                            // is this the aliased static slot?
    emitter.instruction("je __rt_tsc_found");                                   // use its acceptance code
    emitter.instruction("add r10, 48");                                         // advance to the next 48-byte entry
    emitter.instruction("sub r11, 1");                                          // count the entry off
    emitter.instruction("jne __rt_tsc_scan");                                   // keep scanning
    emitter.instruction("jmp __rt_tsc_heap");                                   // not a static slot: it may still be a typed property cell
    emitter.label("__rt_tsc_heap");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the reference target address
    abi::emit_call_label(emitter, "__rt_gc_candidate_live");                    // is it a live managed allocation?
    emitter.instruction("test rax, rax");                                       // did the address name a live allocation?
    emitter.instruction("je __rt_tsc_done");                                    // a stack or global address is an ordinary reference
    emitter.instruction(&format!("cmp BYTE PTR [rax - 8], {REFERENCE_CELL_HEAP_KIND}")); // is this a reference cell?
    emitter.instruction("jne __rt_tsc_done");                                   // other allocations carry no typed-property metadata
    emitter.instruction("mov r10, QWORD PTR [rax - 8]");                        // reload the full cell header
    abi::emit_load_int_immediate(emitter, "r11", PROPERTY_REFERENCE_CELL_FLAG); // materialize the typed-property marker
    emitter.instruction("test r10, r11");                                       // does the cell carry a typed-property guard?
    emitter.instruction("je __rt_tsc_done");                                    // ordinary cells need no coercion
    emitter.instruction("shr r10, 8");                                          // move the payload descriptor to the low bits
    emitter.instruction("and r10d, 0x7f");                                      // discard heap kind and collector flags
    emitter.instruction("cmp r10, 7");                                          // does the cell hold a boxed Mixed payload?
    emitter.instruction("jne __rt_tsc_done");                                   // a raw typed payload was judged by the guard and needs no cast
    emitter.instruction("mov r10, rax");                                        // the cell mirrors a guard entry's metadata offsets
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // restore the reference target address
    emitter.label("__rt_tsc_found");
    emitter.instruction("mov r11, QWORD PTR [r10 + 32]");                       // load the declared-type acceptance code
    emitter.instruction("mov QWORD PTR [rbp - 16], r11");                       // keep it across the conversion calls
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // load the box the store just published
    emitter.instruction("test rax, rax");                                       // is the slot empty?
    emitter.instruction("je __rt_tsc_done");                                    // an empty slot has nothing to convert
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the published box
    abi::emit_call_label(emitter, "__rt_mixed_unbox");                          // expose the runtime tag in rax
    emitter.instruction("cmp rax, 3");                                          // only int, string, float and bool sources convert
    emitter.instruction("ja __rt_tsc_done");                                    // anything else was judged by the guard already
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the source tag
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the acceptance code
    emitter.instruction(&format!("cmp r10, {PROPERTY_REF_TYPE_INT}"));          // is the static declared int?
    emitter.instruction("je __rt_tsc_int");                                     // convert to int
    emitter.instruction(&format!("cmp r10, {PROPERTY_REF_TYPE_FLOAT}"));        // is the static declared float?
    emitter.instruction("je __rt_tsc_float");                                   // convert to float
    emitter.instruction(&format!("cmp r10, {PROPERTY_REF_TYPE_STRING}"));       // is the static declared string?
    emitter.instruction("je __rt_tsc_string");                                  // convert to string
    emitter.instruction(&format!("cmp r10, {PROPERTY_REF_TYPE_BOOL}"));         // is the static declared bool?
    emitter.instruction("je __rt_tsc_bool");                                    // convert to bool
    emitter.instruction("jmp __rt_tsc_done");                                   // other declarations keep the stored value
    emitter.label("__rt_tsc_int");
    emitter.instruction("cmp QWORD PTR [rbp - 32], 0");                         // is the source already an int?
    emitter.instruction("je __rt_tsc_done");                                    // an int already satisfies int
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // pass the published box
    abi::emit_call_label(emitter, "__rt_mixed_cast_int");                       // weakly convert to int
    emit_box_current_value_as_mixed(emitter, &PhpType::Int);
    emitter.instruction("jmp __rt_tsc_store");                                  // publish the converted box
    emitter.label("__rt_tsc_float");
    emitter.instruction("cmp QWORD PTR [rbp - 32], 2");                         // is the source already a float?
    emitter.instruction("je __rt_tsc_done");                                    // floats satisfy float
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // pass the published box
    abi::emit_call_label(emitter, "__rt_mixed_cast_float");                     // weakly convert to float
    emit_box_current_value_as_mixed(emitter, &PhpType::Float);
    emitter.instruction("jmp __rt_tsc_store");                                  // publish the converted box
    emitter.label("__rt_tsc_string");
    emitter.instruction("cmp QWORD PTR [rbp - 32], 1");                         // is the source already a string?
    emitter.instruction("je __rt_tsc_done");                                    // strings satisfy string
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // pass the published box
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");                    // weakly convert to string
    emit_box_current_value_as_mixed(emitter, &PhpType::Str);
    emitter.instruction("jmp __rt_tsc_store");                                  // publish the converted box
    emitter.label("__rt_tsc_bool");
    emitter.instruction("cmp QWORD PTR [rbp - 32], 3");                         // is the source already a bool?
    emitter.instruction("je __rt_tsc_done");                                    // bools satisfy bool
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // pass the published box
    abi::emit_call_label(emitter, "__rt_mixed_cast_bool");                      // weakly convert to bool
    emit_box_current_value_as_mixed(emitter, &PhpType::Bool);
    emitter.label("__rt_tsc_store");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the reference target address
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the box being replaced
    emitter.instruction("mov QWORD PTR [rdi], rax");                            // publish the converted box as the slot's owner
    emitter.instruction("mov rax, r10");                                        // pass the replaced box to the releaser
    abi::emit_call_label(emitter, "__rt_decref_mixed");                         // release the replaced box
    emitter.label("__rt_tsc_done");
    emitter.instruction("mov rsp, rbp");                                        // release the coercion frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    abi::emit_return(emitter);
}
