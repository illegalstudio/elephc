//! Purpose:
//! Defines owned reference-cell storage and emits its allocation, cloning and release helpers.
//!
//! Called from:
//! - Object property lowering, managed runtime emission and cycle collection.
//!
//! Key details:
//! - The two payload words stay compatible with borrowed reference addresses.
//! - `REFERENCE_CELL_HEAP_KIND` identifies an owned cell; bits 8 through 14 describe its payload.
//! - Singleton cells separate on clone, while cells with live aliases remain shared.
//! - Exact active boxed-walk borrows are recognized separately from ordinary owner-zero cells.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::sentinels::{
    emit_store_reference_cell_canary, emit_throwable_creation_line_unknown, x86_64_heap_kind_word,
    REFERENCE_CELL_HEAP_KIND,
    REFERENCE_CELL_PAYLOAD_BYTES, UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
};
use crate::types::PhpType;

mod property_unset;
mod mixed_payload;
mod mixed_symbol;
mod property_payload;
mod canonical;
mod parameter_bindings;
mod argument_pins;
mod validation_pins;
mod validation_coercion;
mod validation_ops;
mod validation_coordinator;
pub(super) use validation_coordinator::emit as emit_validation_coordinator;
mod validation_commit;
pub(super) use validation_commit::emit as emit_validation_commit;
mod validation_publish;
pub(super) use validation_publish::emit as emit_validation_publish;
mod source_lifecycle;
mod static_cells;
pub(crate) use static_cells::{BINDING_BYTES as STATIC_BINDING_BYTES, load_mixed_value as load_mixed_static_value};
pub(super) use source_lifecycle::emit as emit_source_lifecycle;
pub(super) use source_lifecycle::require_success as require_source_success;
pub(crate) use validation_pins::subtract as subtract_validation_pins;
pub(crate) use canonical::resolve_scalar_property;
pub(crate) use property_unset::emit_owned_property_unset;
pub(crate) use mixed_payload::follow_mixed_reference_slot;
pub(crate) use mixed_symbol::publish_mixed_symbol;
pub(crate) use property_payload::resolve as resolve_property_payload;

/// Byte length of `_unmanaged_reference_escape_msg`, kept beside the data that defines it.
const UNMANAGED_REFERENCE_ESCAPE_MSG_LEN: i64 = 73;

/// Byte length of `_borrowed_reference_return_msg`, kept beside the data that defines it.
const BORROWED_REFERENCE_RETURN_MSG_LEN: i64 = 75;
/// Diagnostic owned by a conversion conflict before the original RHS can be destroyed.
pub(crate) const NATIVE_REFERENCE_CONFLICT_MSG: &str =
    "Cannot assign to a reference held by properties with incompatible types";

/// Diagnostic for a descriptor reference whose caller and selected parameter layouts differ.
pub(crate) const TAGGED_REFERENCE_ARGUMENT_MSG: &str =
    "Unsupported reference argument: caller storage does not match the selected parameter layout";
/// Diagnostic for a replacement that cannot inhabit an existing inline nullable-integer cell.
pub(crate) const TAGGED_REFERENCE_ASSIGNMENT_MSG: &str =
    "Unsupported assignment through a nullable integer reference: value must be int or null";

/// Emits managed reference cells with the same ownership rules on every supported target.
pub(super) fn emit_reference_cells(emitter: &mut Emitter, native_validation: bool) {
    emit_new(emitter);
    super::property_ref_cells::emit(emitter);
    super::typed_static_coerce::emit(emitter);
    emit_value_release(emitter);
    emit_release(emitter);
    emit_clone(emitter);
    mixed_payload::emit_promote_mixed(emitter, native_validation);
    mixed_payload::emit_retain_mixed(emitter);
    validation_pins::emit(emitter);
    argument_pins::emit(emitter);
    validation_coercion::emit(emitter);
    validation_ops::emit(emitter);
    property_unset::emit_property_unset(emitter, native_validation);
    emit_owner_lookup(emitter);
    parameter_bindings::emit(emitter);
    canonical::emit(emitter);
    emit_unmanaged_borrow_lookup(emitter);
    emit_unmanaged_borrow_escape_error(emitter);
    emit_borrowed_reference_return_error(emitter);
    emit_reference_escape_error(emitter, "__rt_tagged_reference_argument_error",
        "_tagged_reference_argument_msg", TAGGED_REFERENCE_ARGUMENT_MSG.len() as i64);
    emit_reference_escape_error(emitter, "__rt_tagged_reference_assignment_error",
        "_tagged_reference_assignment_msg", TAGGED_REFERENCE_ASSIGNMENT_MSG.len() as i64);
    if native_validation { static_cells::emit(emitter); }
}

/// Allocates a zeroed two-word cell plus its canary; C argument zero supplies its payload descriptor tag.
fn emit_new(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_reference_cell_new");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), 8);
    abi::emit_load_int_immediate(emitter, result, REFERENCE_CELL_PAYLOAD_BYTES);
    abi::emit_call_label(emitter, "__rt_heap_alloc");
    emit_store_reference_cell_canary(emitter, result, scratch);
    abi::load_at_offset(emitter, scratch, 8);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("lsl {scratch}, {scratch}, #8"));      // encode the stored value type above the cell kind
            emitter.instruction(&format!("orr {scratch}, {scratch}, #{REFERENCE_CELL_HEAP_KIND}")); // identify an independently owned reference cell
            emitter.instruction(&format!("str {scratch}, [x0, #-8]"));          // publish the cell shape in the uniform header
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("shl {scratch}, 8"));                  // encode the stored value type above the cell kind
            abi::emit_load_int_immediate(
                emitter,
                "r11",
                x86_64_heap_kind_word(REFERENCE_CELL_HEAP_KIND) as i64,
            );
            emitter.instruction(&format!("or {scratch}, r11"));                 // preserve the managed-heap marker with the typed cell kind
            emitter.instruction(&format!("mov QWORD PTR [rax - 8], {scratch}")); // publish the cell shape in the uniform header
        }
    }
    abi::emit_store_zero_to_address(emitter, result, 0);
    abi::emit_store_zero_to_address(emitter, result, 8);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Returns the descriptor tag for the actual stored property representation.
pub(crate) fn payload_tag(php_type: &PhpType) -> i64 {
    match php_type.codegen_repr() {
        PhpType::Str => 1,
        PhpType::Array(_) => 4,
        PhpType::AssocArray { .. } => 5,
        PhpType::Object(_) => 6,
        PhpType::Mixed | PhpType::Union(_) | PhpType::Iterable => 7,
        PhpType::Callable => 10,
        _ => 0,
    }
}

/// Releases the typed payload of a final-owner cell inside the existing cleanup boundary.
fn emit_value_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_reference_cell_value_release");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x0, #-8]");                           // read the stored value type before replacing the cell pointer
            emitter.instruction("ubfx x9, x9, #8, #7");                         // discard heap kind and collector flags
            emitter.instruction("ldr x0, [x0]");                                // load the cell's low-word payload for unary release
        }
        Arch::X86_64 => {
            emitter.instruction("mov r9, QWORD PTR [rax - 8]");                 // read the stored value type before replacing the cell pointer
            emitter.instruction("shr r9, 8");                                   // move the payload descriptor to the low bits
            emitter.instruction("and r9d, 0x7f");                               // discard heap kind and collector flags
            emitter.instruction("mov rax, QWORD PTR [rax]");                    // load the cell's low-word payload for unary release
        }
    }
    emit_payload_dispatch(emitter, "__rt_reference_cell_value_heap", "__rt_reference_cell_value_callable");
    abi::emit_return(emitter);
    emitter.label("__rt_reference_cell_value_heap");
    abi::emit_jump(emitter, "__rt_decref_any");
    emitter.label("__rt_reference_cell_value_callable");
    abi::emit_jump(emitter, "__rt_callable_descriptor_release");
}

/// Branches to assembler-local stubs by payload tag, preserving the low-word result register.
fn emit_payload_dispatch(emitter: &mut Emitter, ordinary: &str, callable: &str) {
    for tag in [1, 4, 5, 6, 7, 10] {
        let target = if tag == 10 { callable } else { ordinary };
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cmp x9, #{tag}"));                // select only payload shapes that own heap storage
                emitter.instruction(&format!("b.eq {target}"));                 // delegate ownership to the concrete payload helper
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("cmp r9, {tag}"));                 // select only payload shapes that own heap storage
                emitter.instruction(&format!("je {target}"));                   // delegate ownership to the concrete payload helper
            }
        }
    }
}

/// Adapts legacy unary cell release and collector-forced retirement to exception-safe cleanup.
fn emit_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_reference_cell_free_deep");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov w9, #1");                                  // collapse unreachable graph owners for final sweep retirement
            emitter.instruction("str w9, [x0, #-12]");                          // let the ordinary final-owner path release this cell once
        }
        Arch::X86_64 => {
            emitter.instruction("mov DWORD PTR [rax - 12], 1");                 // let the ordinary final-owner path release this cell once
        }
    }
    emitter.label_global("__rt_reference_cell_release");
    abi::emit_reg_move(emitter, abi::int_arg_reg_name(emitter.target, 1), abi::int_result_reg(emitter));
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), 0);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), 0);
    abi::emit_jump(emitter, "__rt_local_ref_cell_release");
}

/// Shares aliased cells and copies singleton cells with independent boxed value storage.
fn emit_clone(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_reference_cell_clone");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_reference_cell_clone_done");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr w9, [x0, #-12]");                          // distinguish a physical singleton cell from a live PHP reference
            emitter.instruction("ldr x10, [x0, #-8]");                          // inspect transient ownership held by the cycle collector
            emitter.instruction("ubfx x10, x10, #18, #1");                      // isolate the artificial destructor pin
            emitter.instruction("sub w9, w9, w10");                             // PHP alias sharing excludes collector-only ownership
            subtract_validation_pins(emitter, "x0", "x9", "x10", "x11", "__rt_reference_cell_clone_cell");
            emitter.instruction("cmp w9, #1");                                  // singleton references separate when their object is cloned
            emitter.instruction("b.hi __rt_reference_cell_clone_shared");       // preserve sharing while another alias owns the reference
        }
        Arch::X86_64 => {
            emitter.instruction("mov ecx, DWORD PTR [rax - 12]");               // read the cell's physical owner count
            emitter.instruction("mov r9, QWORD PTR [rax - 8]");                 // inspect transient ownership held by the cycle collector
            emitter.instruction("shr r9, 18");                                  // position the artificial destructor pin
            emitter.instruction("and r9d, 1");                                  // isolate collector-only ownership
            emitter.instruction("sub ecx, r9d");                                // PHP alias sharing excludes collector pins
            subtract_validation_pins(emitter, "rax", "rcx", "r10", "r11", "__rt_reference_cell_clone_cell");
            emitter.instruction("cmp ecx, 1");                                  // singleton references separate when their object is cloned
            emitter.instruction("ja __rt_reference_cell_clone_shared");         // preserve sharing while another alias owns the reference
        }
    }
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, result, 8);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x0, #-8]");                           // read the source cell's stored value shape
            emitter.instruction("ubfx x0, x9, #8, #7");                         // pass the clean payload tag to cell allocation
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, QWORD PTR [rax - 8]");                // read the source cell's stored value shape
            emitter.instruction("shr rdi, 8");                                  // position the payload type for the allocator
            emitter.instruction("and edi, 0x7f");                               // exclude collector flags and the heap marker
        }
    }
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), 24);
    // A separated typed-property cell keeps its typed-reference guard: the clone's alias writes are
    // judged against the same declared type as the original's.
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::load_at_offset(emitter, "x10", 8);
            emitter.instruction("ldr x9, [x10, #-8]");                          // read the source cell's header
            emitter.instruction("ubfx x9, x9, #19, #1");                        // isolate the typed-property marker
            emitter.instruction("cbz x9, __rt_reference_cell_clone_plain");     // ordinary cells clone as ordinary cells
            emitter.instruction("ldr x1, [x10, #16]");                          // the source's diagnostic suffix pointer
            emitter.instruction("ldr x2, [x10, #24]");                          // the source's diagnostic suffix length
            emitter.instruction("ldr x3, [x10, #32]");                          // the source's acceptance code
            emitter.instruction("bl __rt_property_reference_cell_new");         // allocate the clone's typed cell
            emitter.instruction("b __rt_reference_cell_clone_built");           // join the ordinary clone path
        }
        Arch::X86_64 => {
            abi::load_at_offset(emitter, "r10", 8);
            emitter.instruction("mov r9, QWORD PTR [r10 - 8]");                 // read the source cell's header
            emitter.instruction("shr r9, 19");                                  // position the typed-property marker
            emitter.instruction("and r9d, 1");                                  // isolate the typed-property marker
            emitter.instruction("jz __rt_reference_cell_clone_plain");          // ordinary cells clone as ordinary cells
            emitter.instruction("mov rsi, QWORD PTR [r10 + 16]");               // the source's diagnostic suffix pointer
            emitter.instruction("mov rdx, QWORD PTR [r10 + 24]");               // the source's diagnostic suffix length
            emitter.instruction("mov rcx, QWORD PTR [r10 + 32]");               // the source's acceptance code
            emitter.instruction("call __rt_property_reference_cell_new");       // allocate the clone's typed cell
            emitter.instruction("jmp __rt_reference_cell_clone_built");         // join the ordinary clone path
        }
    }
    emitter.label("__rt_reference_cell_clone_plain");
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), 24);
    abi::emit_call_label(emitter, "__rt_reference_cell_new");
    emitter.label("__rt_reference_cell_clone_built");
    abi::store_at_offset(emitter, result, 16);
    abi::load_at_offset(emitter, scratch, 8);
    let word = abi::tertiary_scratch_reg(emitter);
    for offset in [0, 8] {
        abi::emit_load_from_address(emitter, word, scratch, offset);
        abi::emit_store_to_address(emitter, word, result, offset);
    }
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_reference_cell_clone_finish");
    abi::emit_load_int_immediate(emitter, scratch, UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, {}", result, scratch));       // keep an uninitialized property sentinel out of payload retention
            emitter.instruction("b.eq __rt_reference_cell_clone_finish");       // cloned uninitialized reference cells have no live payload owner
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", result, scratch));       // keep an uninitialized property sentinel out of payload retention
            emitter.instruction("je __rt_reference_cell_clone_finish");         // cloned uninitialized reference cells have no live payload owner
        }
    }
    let tag = match emitter.target.arch { Arch::AArch64 => "x9", Arch::X86_64 => "r9" };
    abi::load_at_offset(emitter, tag, 24);
    emit_clone_string_payload(emitter);
    emit_singleton_mixed_clone_branch(emitter);
    emit_payload_dispatch(emitter, "__rt_reference_cell_clone_retain", "__rt_reference_cell_clone_retain");
    abi::emit_jump(emitter, "__rt_reference_cell_clone_finish");
    emitter.label("__rt_reference_cell_clone_retain");
    abi::emit_call_label(emitter, "__rt_incref");
    abi::emit_jump(emitter, "__rt_reference_cell_clone_finish");
    emitter.label("__rt_reference_cell_clone_mixed");
    abi::emit_call_label(emitter, "__rt_mixed_clone");
    abi::emit_jump(emitter, "__rt_reference_cell_clone_store");
    emitter.label("__rt_reference_cell_clone_reference");
    abi::emit_call_label(emitter, "__rt_reference_new");
    emitter.label("__rt_reference_cell_clone_store");
    abi::load_at_offset(emitter, scratch, 16);
    abi::emit_store_to_address(emitter, result, scratch, 0);
    emitter.label("__rt_reference_cell_clone_finish");
    abi::load_at_offset(emitter, result, 16);
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
    // Keep the frameless null return separate from the restored framed path
    // so instruction-level ABI audits never merge distinct stack depths.
    emitter.label("__rt_reference_cell_clone_done");
    abi::emit_return(emitter);
    emitter.label("__rt_reference_cell_clone_shared");
    abi::emit_jump(emitter, "__rt_incref");
}

/// Gives a separated cell holding a `string` its own copy of the string block.
///
/// A string payload carries no refcount: its slot owns one `__rt_str_persist` block and every
/// store into the slot frees the old block outright. The generic retain below would leave the
/// source cell and its clone pointing at one block, so the first assignment to either freed it
/// under the other ("free of a still-referenced block" under `--heap-debug`). The payload tag is
/// in the register the dispatch reads; an uninitialized typed slot keeps its marker word.
fn emit_clone_string_payload(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x9, #1");                                  // is the separated cell holding a string?
            emitter.instruction("b.ne __rt_reference_cell_clone_not_string");   // other payloads retain through the generic path
            abi::load_at_offset(emitter, "x10", 16);
            emitter.instruction("ldr x1, [x10]");                               // copied string pointer
            emitter.instruction("ldr x2, [x10, #8]");                           // copied string length or uninitialized marker
            abi::emit_load_int_immediate(emitter, "x11", UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
            emitter.instruction("cmp x2, x11");                                 // is the typed property still uninitialized?
            emitter.instruction("b.eq __rt_reference_cell_clone_finish");       // an uninitialized slot owns no string block to copy
            abi::emit_call_label(emitter, "__rt_str_persist");
            abi::load_at_offset(emitter, "x10", 16);
            emitter.instruction("str x1, [x10]");                               // the clone's own string pointer
            emitter.instruction("str x2, [x10, #8]");                           // the clone's own string length
        }
        Arch::X86_64 => {
            emitter.instruction("cmp r9, 1");                                   // is the separated cell holding a string?
            emitter.instruction("jne __rt_reference_cell_clone_not_string");    // other payloads retain through the generic path
            abi::load_at_offset(emitter, "r10", 16);
            emitter.instruction("mov rax, QWORD PTR [r10]");                    // copied string pointer
            emitter.instruction("mov rdx, QWORD PTR [r10 + 8]");                // copied string length or uninitialized marker
            abi::emit_load_int_immediate(emitter, "r11", UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
            emitter.instruction("cmp rdx, r11");                                // is the typed property still uninitialized?
            emitter.instruction("je __rt_reference_cell_clone_finish");         // an uninitialized slot owns no string block to copy
            abi::emit_call_label(emitter, "__rt_str_persist");
            abi::load_at_offset(emitter, "r10", 16);
            emitter.instruction("mov QWORD PTR [r10], rax");                    // the clone's own string pointer
            emitter.instruction("mov QWORD PTR [r10 + 8], rdx");                // the clone's own string length
        }
    }
    abi::emit_jump(emitter, "__rt_reference_cell_clone_finish");
    emitter.label("__rt_reference_cell_clone_not_string");
}

/// Separates ordinary Mixed zvals while preserving an independently shared PHP reference wrapper.
fn emit_singleton_mixed_clone_branch(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x9, #7");                                  // only boxed or iterable payloads can need zval separation
            emitter.instruction("b.ne __rt_reference_cell_clone_dispatch");     // preserve the ordinary payload-specific ownership path
            emitter.instruction("ldrb w10, [x0, #-8]");                         // distinguish boxed Mixed storage from a raw iterable container
            emitter.instruction("cmp w10, #5");                                 // heap kind five owns a boxed PHP value
            emitter.instruction("b.ne __rt_reference_cell_clone_dispatch");     // raw iterable payloads retain their container identity
            emitter.instruction("ldr x10, [x0]");                               // inspect whether the boxed value itself carries reference identity
            emitter.instruction("cmp x10, #7");                                 // persistent PHP reference wrappers use the nested Mixed tag
            emitter.instruction("b.ne __rt_reference_cell_clone_mixed");        // ordinary boxed values need an independent zval
            emitter.instruction("ldr x10, [x0, #16]");                          // inspect the persistent-reference marker
            emitter.instruction("cmp x10, #1");                                 // ordinary nested Mixed boxes have no reference identity
            emitter.instruction("b.ne __rt_reference_cell_clone_mixed");        // clone an ordinary nested boxed value
            emitter.instruction("ldr w10, [x0, #-12]");                         // count owners of the inner persistent reference
            emitter.instruction("ldr x11, [x0, #-8]");                          // inspect the wrapper's collector-only ownership
            emitter.instruction("ubfx x11, x11, #18, #1");                      // isolate the artificial destructor pin
            emitter.instruction("sub w10, w10, w11");                           // only PHP-visible wrapper aliases preserve sharing
            subtract_validation_pins(emitter, "x0", "x10", "x11", "x12", "__rt_reference_cell_clone_wrapper");
            emitter.instruction("cmp w10, #1");                                 // a singleton wrapper can separate like an ordinary value
            emitter.instruction("b.hi __rt_reference_cell_clone_retain");       // preserve references shared outside the native cell
        }
        Arch::X86_64 => {
            emitter.instruction("cmp r9, 7");                                   // only boxed or iterable payloads can need zval separation
            emitter.instruction("jne __rt_reference_cell_clone_dispatch");      // preserve payload-specific ownership for other tags
            emitter.instruction("cmp BYTE PTR [rax - 8], 5");                   // distinguish boxed Mixed storage from a raw iterable container
            emitter.instruction("jne __rt_reference_cell_clone_dispatch");      // raw iterable payloads retain their container identity
            emitter.instruction("cmp QWORD PTR [rax], 7");                      // recognize a potentially persistent reference wrapper
            emitter.instruction("jne __rt_reference_cell_clone_mixed");         // ordinary boxed values need an independent zval
            emitter.instruction("cmp QWORD PTR [rax + 16], 1");                 // recognize the persistent-reference ABI marker
            emitter.instruction("jne __rt_reference_cell_clone_mixed");         // clone an ordinary nested boxed value
            emitter.instruction("mov ecx, DWORD PTR [rax - 12]");               // count owners of the inner persistent reference
            emitter.instruction("mov r10, QWORD PTR [rax - 8]");                // inspect the wrapper's collector-only ownership
            emitter.instruction("shr r10, 18");                                 // position the artificial destructor pin
            emitter.instruction("and r10d, 1");                                 // isolate collector-only ownership
            emitter.instruction("sub ecx, r10d");                               // only PHP-visible wrapper aliases preserve sharing
            subtract_validation_pins(emitter, "rax", "rcx", "r10", "r11", "__rt_reference_cell_clone_wrapper");
            emitter.instruction("cmp ecx, 1");                                  // singleton references separate despite a collector snapshot
            emitter.instruction("ja __rt_reference_cell_clone_retain");         // preserve references shared outside the native cell
        }
    }
    abi::emit_jump(emitter, "__rt_reference_cell_clone_reference");
    emitter.label("__rt_reference_cell_clone_dispatch");
}

/// Finds an exact live cell in constant time, rejecting borrowed and interior addresses.
fn emit_owner_lookup(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_reference_cell_owner");
    abi::emit_frame_prologue(emitter, 16);
    // -- reuse allocator-owned identity validation before inspecting any cell header --
    abi::emit_call_label(emitter, "__rt_gc_candidate_live");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_reference_cell_owner_done");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldrb w9, [x0, #-8]");                          // inspect only an exact live allocation's physical representation
            emitter.instruction(&format!("cmp w9, #{REFERENCE_CELL_HEAP_KIND}")); // only managed reference cells can transfer this owner
            emitter.instruction("b.eq __rt_reference_cell_owner_done");         // preserve the exact cell address without acquiring a reference
            emitter.instruction("mov x0, xzr");                                 // ordinary allocations and borrowed storage have no cell owner
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp BYTE PTR [rax - 8], {REFERENCE_CELL_HEAP_KIND}")); // only managed reference cells can transfer this owner
            emitter.instruction("je __rt_reference_cell_owner_done");           // preserve the validated cell identity without changing ownership
            emitter.instruction("xor eax, eax");                                // reject other live allocations as reference-cell owners
        }
    }
    emitter.label("__rt_reference_cell_owner_done");
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Reports whether the supplied address is an active boxed-array-walk element borrow.
fn emit_unmanaged_borrow_lookup(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_reference_cell_is_unmanaged_borrow");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_unmanaged_ref_borrow_top", 0);
            emitter.label("__rt_reference_cell_unmanaged_borrow_scan");
            emitter.instruction("cbz x9, __rt_reference_cell_unmanaged_borrow_none"); // an empty chain cannot contain the candidate address
            emitter.instruction("ldr x10, [x9, #8]");                           // read this active node's borrowed hash-entry slot
            emitter.instruction("cmp x0, x10");                                 // require the exact exposed cell, not another array-interior address
            emitter.instruction("b.eq __rt_reference_cell_unmanaged_borrow_found"); // report an active unmanaged borrow to the escape boundary
            emitter.instruction("ldr x9, [x9]");                                // continue through nested and reentrant boxed walks
            emitter.instruction("b __rt_reference_cell_unmanaged_borrow_scan"); // scan the complete stack-backed borrow chain
            emitter.label("__rt_reference_cell_unmanaged_borrow_found");
            emitter.instruction("mov x0, #1");                                  // boolean true: this reference may not be published
            abi::emit_return(emitter);
            emitter.label("__rt_reference_cell_unmanaged_borrow_none");
            emitter.instruction("mov x0, xzr");                                 // boolean false: ordinary references retain their existing behavior
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_unmanaged_ref_borrow_top", 0);
            emitter.label("__rt_reference_cell_unmanaged_borrow_scan");
            emitter.instruction("test r10, r10");                               // an empty chain cannot contain the candidate address
            emitter.instruction("jz __rt_reference_cell_unmanaged_borrow_none"); // leave ordinary references accepted
            emitter.instruction("mov r11, QWORD PTR [r10 + 8]");                // read this active node's borrowed hash-entry slot
            emitter.instruction("cmp rax, r11");                                // require the exact exposed cell, not another array-interior address
            emitter.instruction("je __rt_reference_cell_unmanaged_borrow_found"); // report an active unmanaged borrow to the escape boundary
            emitter.instruction("mov r10, QWORD PTR [r10]");                    // continue through nested and reentrant boxed walks
            emitter.instruction("jmp __rt_reference_cell_unmanaged_borrow_scan"); // scan the complete stack-backed borrow chain
            emitter.label("__rt_reference_cell_unmanaged_borrow_found");
            emitter.instruction("mov eax, 1");                                  // boolean true: this reference may not be published
            abi::emit_return(emitter);
            emitter.label("__rt_reference_cell_unmanaged_borrow_none");
            emitter.instruction("xor eax, eax");                                // boolean false: ordinary references retain their existing behavior
        }
    }
    abi::emit_return(emitter);
}

/// Allocates the catchable `Error` used when an unmanaged reference crosses a lifetime boundary.
fn emit_unmanaged_borrow_escape_error(emitter: &mut Emitter) {
    emit_reference_escape_error(
        emitter,
        "__rt_unmanaged_reference_escape_error",
        "_unmanaged_reference_escape_msg",
        UNMANAGED_REFERENCE_ESCAPE_MSG_LEN,
    );
}

/// Allocates the catchable `Error` a by-reference return raises when its place has no cell owner.
///
/// The message is separate from the `array_walk()` borrow escape on purpose: this boundary is
/// reached by any reference whose provenance the compiler could not settle statically, most
/// often an alias relayed through a by-reference parameter, and reporting it as an
/// `array_walk()` problem would misdescribe the program that raised it.
fn emit_borrowed_reference_return_error(emitter: &mut Emitter) {
    emit_reference_escape_error(
        emitter,
        "__rt_borrowed_reference_return_error",
        "_borrowed_reference_return_msg",
        BORROWED_REFERENCE_RETURN_MSG_LEN,
    );
}

/// Emits one `<entry>_new` allocator plus the `<entry>` thrower that publishes and raises it.
pub(crate) fn emit_reference_escape_error(emitter: &mut Emitter, entry: &str, message: &str, length: i64) {
    emit_reference_error_allocator(emitter, &format!("{entry}_new"), "_spl_error_class_id", message, length);
    emitter.blank();
    emitter.label_global(entry);
    abi::emit_frame_prologue(emitter, 16);
    abi::emit_call_label(emitter, &format!("{entry}_new"));
    abi::emit_store_reg_to_symbol(emitter, abi::int_result_reg(emitter), "_exc_value", 0);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_jump(emitter, "__rt_throw_current");
}

/// Emits a compact built-in Throwable owner without publishing or raising it.
fn emit_reference_error_allocator(
    emitter: &mut Emitter, entry: &str, class_id: &str, message: &str, length: i64,
) {
    emitter.blank();
    emitter.label_global(entry);
    abi::emit_frame_prologue(emitter, 32);
    crate::codegen_support::throwable_layout::emit_allocate(emitter, crate::codegen_support::throwable_layout::PAYLOAD_SIZE);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x9, #6");                                  // heap kind 6 identifies a throwable object
            emitter.instruction("str x9, [x0, #-8]");                           // stamp the allocation before acquiring its object handle
            abi::emit_call_label(emitter, "__rt_object_handle_acquire");
            abi::emit_load_symbol_to_reg(emitter, "x9", class_id, 0);
            emitter.instruction("str x9, [x0]");                                // store the selected per-program Throwable class id
            abi::emit_symbol_address(emitter, "x9", message);
            crate::codegen_support::throwable_layout::emit_throwable_message_ptr_store(emitter, "x0", "x9");                            // borrow the fixed diagnostic message
            abi::emit_load_int_immediate(emitter, "x9", length);
            crate::codegen_support::throwable_layout::emit_throwable_message_len_store(emitter, "x0", "x9");                           // publish the complete message pair
            emitter.instruction("str xzr, [x0, #24]");                          // exception code defaults to zero
            emit_throwable_creation_line_unknown(emitter, "x0");
            emitter.instruction(&format!("str xzr, [x0, #{}]", crate::codegen_support::throwable_layout::PREVIOUS_OFFSET));                          // previous defaults to null
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(emitter, "r10", x86_64_heap_kind_word(6) as i64);
            emitter.instruction("mov QWORD PTR [rax - 8], r10");                // stamp the allocation before acquiring its object handle
            abi::emit_call_label(emitter, "__rt_object_handle_acquire");
            abi::emit_load_symbol_to_reg(emitter, "r10", class_id, 0);
            emitter.instruction("mov QWORD PTR [rax], r10");                    // store the selected per-program Throwable class id
            abi::emit_symbol_address(emitter, "r10", message);
            crate::codegen_support::throwable_layout::emit_throwable_message_ptr_store(emitter, "rax", "r10");                // borrow the fixed diagnostic message
            crate::codegen_support::throwable_layout::emit_throwable_message_len_store(emitter, "rax", &length.to_string()); // publish the message byte length
            emitter.instruction("mov QWORD PTR [rax + 24], 0");                 // exception code defaults to zero
            emit_throwable_creation_line_unknown(emitter, "rax");
            emitter.instruction(&format!("mov QWORD PTR [rax + {}], 0", crate::codegen_support::throwable_layout::PREVIOUS_OFFSET));                 // previous defaults to null
        }
    }
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;
    use crate::codegen_support::sentinels::REFERENCE_CELL_CANARY_OFFSET;

    /// The owner check is O(1): it proves a cell start by the address canary, with no branch back
    /// into its own body. It used to walk the heap from its start to the address (a fifth of a
    /// compiled Symfony request); a backward branch here brings that walk back.
    #[test]
    fn reference_cell_owner_check_is_constant_time() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_owner_lookup(&mut emitter);
            let assembly = emitter.output();
            let body = assembly
                .split_once("__rt_reference_cell_owner:")
                .and_then(|(_, rest)| rest.split_once("__rt_reference_cell_owner_done:"))
                .map(|(body, _)| body)
                .unwrap_or_else(|| panic!("{name}: owner check body"));
            let labels: Vec<&str> = body
                .lines()
                .filter_map(|line| line.trim().strip_suffix(':'))
                .collect();
            // The only label is the numeric forward-skip of the wide zero branch (`cbnz x0, 1f`),
            // which cannot be a loop target; the allocator identity check is the constant-time
            // `__rt_gc_candidate_live`, so any named label here would be a loop.
            assert!(labels.iter().all(|label| *label == "1"), "{name}: no loop label in the owner check: {labels:?}");
            // Identity comes from the allocator bitmap, a constant-time lookup, not a canary read.
            assert!(body.contains("__rt_gc_candidate_live"), "{name}: the owner check proves identity through the allocator index");
        }
    }

    /// Every cell allocation stamps the canary the owner check proves; a cell without it would be
    /// refused as borrowed storage.
    #[test]
    fn reference_cell_new_stamps_the_address_canary() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            let arch = emitter.target.arch;
            emit_new(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains(&format!("{REFERENCE_CELL_CANARY_OFFSET}]")), "{name}: canary store");
            let size = match arch {
                Arch::AArch64 => format!("#{REFERENCE_CELL_PAYLOAD_BYTES}"),
                Arch::X86_64 => format!(", {REFERENCE_CELL_PAYLOAD_BYTES}"),
            };
            assert!(assembly.contains(&size), "{name}: cells allocate room for the canary");
        }
    }

    /// The framed clone returns before the separate frameless null path on every supported ABI.
    #[test]
    fn reference_cell_clone_has_distinct_framed_and_frameless_returns() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_clone(&mut emitter);
            let assembly = emitter.output();
            let (framed, early) = assembly.split_once("__rt_reference_cell_clone_done:").unwrap();
            assert!(framed.trim_end().ends_with("ret"), "{name}: framed path must return before the early-out label");
            assert!(early.trim_start().starts_with("ret"), "{name}: null path must not restore a frame");
        }
    }

    /// Detached canonical cells keep a PHPRef payload, as scalar readers require for descriptor seven.
    #[test]
    fn singleton_canonical_cell_clone_preserves_wrapper_shape_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_clone(&mut emitter);
            let assembly = emitter.output();
            let select = assembly.split_once("__rt_reference_cell_clone_dispatch:").unwrap().0;
            assert!(select.contains(if name == "linux-x86_64" {
                "jmp __rt_reference_cell_clone_reference"
            } else { "b __rt_reference_cell_clone_reference" }), "{name}: singleton references preserve their physical shape");
            let reference = assembly.split_once("__rt_reference_cell_clone_reference:").unwrap().1
                .split_once("__rt_reference_cell_clone_store:").unwrap().0;
            assert!(reference.contains("__rt_reference_new"), "{name}: allocate an independent wrapper");
            assert!(!reference.contains("__rt_mixed_clone"), "{name}: flattened values cannot inhabit canonical scalar cells");
            assert!(assembly.contains("__rt_reference_cell_clone_retain"), "{name}: live aliases remain shared");
        }
    }

    /// Mach-O conditional branches require local labels even when a helper is emitted in the same object.
    #[test]
    fn reference_cell_dispatch_uses_local_stubs_before_global_tail_calls() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_reference_cells(&mut emitter, false);
            super::super::arrays::emit_decref_any(&mut emitter);
            let assembly = emitter.output();
            for entry in ["__rt_decref_any", "__rt_callable_descriptor_release",
                "__rt_incref", "__rt_reference_cell_release"] {
                for line in assembly.lines() {
                    let words = line.split_whitespace().collect::<Vec<_>>();
                    if words.len() == 2 && words[1] == entry {
                        assert!(!words[0].starts_with("b.") && !matches!(words[0], "je" | "ja"),
                            "{name}: global conditional branch {line}");
                    }
                }
            }
            for stub in ["__rt_reference_cell_value_heap:", "__rt_reference_cell_value_callable:",
                "__rt_reference_cell_clone_shared:", "__rt_decref_any_reference:"] {
                assert!(assembly.contains(stub), "{name}: missing local dispatch stub {stub}");
            }
        }
    }

    /// Capture enumeration validates each owner with bounded work on every target.
    #[test]
    fn reference_cell_owner_validation_has_constant_work_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_owner_lookup(&mut emitter);
            let assembly = emitter.output();
            assert_eq!(assembly.matches("__rt_gc_candidate_live").count(), 1, "{name}: {assembly}");
            assert!(!assembly.contains("_heap_buf") && !assembly.contains("_owner_scan"), "{name}: owner lookup traverses allocation headers");
            assert!(assembly.lines().count() < 32, "{name}: owner validation exceeds its constant instruction budget");
        }
    }

    /// All supported emitters expose typed cell allocation, release and graph traversal together.
    #[test]
    fn owned_reference_cells_are_complete_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_reference_cells(&mut emitter, false);
            super::super::exceptions::emit_local_ref_cell_release(&mut emitter);
            super::super::arrays::emit_decref_any(&mut emitter);
            super::super::arrays::emit_gc_collect_cycles(&mut emitter);
            super::super::arrays::emit_gc_mark_reachable(&mut emitter);
            super::super::arrays::emit_object_free_deep(&mut emitter, crate::codegen_support::RuntimeFeatures::all());
            let assembly = emitter.output();
            for entry in ["__rt_reference_cell_new", "__rt_reference_cell_clone",
                "__rt_reference_cell_value_release", "__rt_reference_cell_free_deep",
                "__rt_reference_cell_is_unmanaged_borrow",
                "__rt_unmanaged_reference_escape_error_new",
                "__rt_unmanaged_reference_escape_error",
                "__rt_tagged_reference_argument_error_new", "__rt_tagged_reference_argument_error",
                "__rt_tagged_reference_assignment_error_new", "__rt_tagged_reference_assignment_error",
                "__rt_local_ref_cell_release_managed", "__rt_gc_collect_cycles_count_reference",
                "__rt_gc_collect_cycles_free_reference", "__rt_gc_mark_reachable_reference"] {
                assert!(assembly.contains(&format!("{entry}:")), "{name}: missing {entry}");
            }
            let (alias, retire, singleton) = if name == "linux-x86_64" {
                ("je __rt_decref_any_reference", "cmp r8, 11", "ja __rt_reference_cell_clone_shared")
            } else {
                ("b.eq __rt_decref_any_reference", "cmp x15, #11", "b.hi __rt_reference_cell_clone_shared")
            };
            assert!(assembly.contains(alias) && assembly.contains(retire), "{name}: object owners use cell release");
            assert!(assembly.contains(singleton), "{name}: live aliases survive object cloning");
        }
    }

    /// Payload tags describe backend storage, not the PHP array or nullable spelling alone.
    #[test]
    fn owned_reference_cell_tags_follow_storage_representation() {
        assert_eq!(payload_tag(&PhpType::Int), 0);
        assert_eq!(payload_tag(&PhpType::Str), 1);
        assert_eq!(payload_tag(&PhpType::Array(Box::new(PhpType::Int))), 4);
        assert_eq!(payload_tag(&PhpType::Mixed), 7);
        assert_eq!(payload_tag(&PhpType::Callable), 10);
    }

    /// Active borrowed cells use exact-address lookup and a catchable Error on every ABI.
    #[test]
    fn unmanaged_reference_escape_guard_is_target_complete() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_reference_cells(&mut emitter, false);
            let assembly = emitter.output();
            assert!(assembly.contains("_rt_unmanaged_ref_borrow_top"), "{name}");
            assert!(assembly.contains("_unmanaged_reference_escape_msg"), "{name}");
            assert!(assembly.contains("_spl_error_class_id"), "{name}");
            assert!(assembly.contains("__rt_object_handle_acquire"), "{name}");
            assert!(assembly.contains("__rt_throw_current"), "{name}");
            let compare = if name == "linux-x86_64" {
                "cmp rax, r11"
            } else {
                "cmp x0, x10"
            };
            assert!(assembly.contains(compare), "{name}: borrowed lookup must compare exact cells");
        }
    }
}
