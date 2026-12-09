//! Purpose:
//! Shared helpers for descriptor-invoker argument containers.
//! Normalizes indexed/associative argument arrays to boxed Mixed containers.
//!
//! Called from:
//! - `crate::codegen` EIR callable lowerers and callable builtin support.
//!
//! Key details:
//! - Descriptor invokers consume boxed `Mixed` argument containers.
//! - Ref-cell markers use a private tag that must not overlap PHP-visible Mixed tags.

use crate::codegen_support::data_section::DataSection;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::{abi, value_boxing};
use crate::types::PhpType;

/// Internal boxed-Mixed tag used only inside descriptor-invoker argument arrays.
pub(crate) const INVOKER_ARG_REF_CELL_TAG: i64 = 11;

/// Heap-kind word bit of a tag-11 box whose address the marker borrows instead of owning.
///
/// A by-reference PARAMETER holds whatever address its caller bound: a heap cell, but also the
/// payload inside a Mixed box or the element of an array. Those are not allocations, so they have
/// no refcount to retain or release, and the caller keeps them alive for the whole call anyway.
/// Byte 1 of the word is free on a Mixed box; only arrays pack a value type there.
pub(crate) const INVOKER_BORROWED_REF_MARKER_BIT: u32 = 8;

/// Internal boxed-Mixed tag for an array element that owns a share of a global ref-cell.
///
/// Unlike tag 11, releasing this marker decrements the ref-cell itself. The cell keeps the
/// referenced web superglobal alive after an array containing the alias escapes its function.
pub(crate) const ARRAY_GLOBAL_REF_CELL_TAG: i64 = 12;

/// Internal boxed-Mixed tag for an array element that owns a share of a local ref-cell.
///
/// The marker retains the promoted heap cell when it is created and releases that share when the
/// containing array is destroyed, so the alias remains valid after its declaring frame returns.
pub(crate) const ARRAY_LOCAL_REF_CELL_TAG: i64 = 13;

/// Internal source layout for inline nullable integers, matching tagged-scalar property metadata.
pub(crate) const INVOKER_ARG_TAGGED_SCALAR_SOURCE: i64 = 12;

/// Roots a nullable-reference refusal before retiring its owned rejected Mixed value.
/// Leaves the accumulated exception pending so callers can finish their own owner cleanup.
pub(crate) fn emit_tagged_scalar_ref_assignment_pending_error(emitter: &mut Emitter, value: &str) {
    let result = abi::int_result_reg(emitter);
    abi::emit_push_reg(emitter, value);
    abi::emit_call_label(emitter, "__rt_tagged_reference_assignment_error_new");
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_pop_reg(emitter, result);
    abi::emit_unary_cleanup_preserving_exception(emitter, "__rt_decref_mixed", result);
}

/// Branches before publication so inline nullable-integer references only receive int or null.
pub(crate) fn emit_tagged_scalar_ref_assignment_guard(
    emitter: &mut Emitter, tag: &str, valid: &str, invalid: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {tag}, #0"));                     // integer payloads fit the existing nullable-integer slot
            emitter.instruction(&format!("b.eq {valid}"));                      // publish the replacement only after validating its actual PHP tag
            emitter.instruction(&format!("cmp {tag}, #8"));                     // null uses the same two-word scalar storage
            emitter.instruction(&format!("b.eq {valid}"));                      // preserve the distinction between null and integer zero
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {tag}, 0"));                      // integer payloads fit the existing nullable-integer slot
            emitter.instruction(&format!("je {valid}"));                        // publish the replacement only after validating its actual PHP tag
            emitter.instruction(&format!("cmp {tag}, 8"));                      // null uses the same two-word scalar storage
            emitter.instruction(&format!("je {valid}"));                        // preserve the distinction between null and integer zero
        }
    }
    abi::emit_jump(emitter, invalid);
}

/// Reads a tagged scalar's actual PHP tag, branching to boxing with an already-zero high word.
pub(crate) fn emit_tagged_scalar_ref_source(
    emitter: &mut Emitter, source_tag: &str, storage: &str, box_label: &str, ordinary_label: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {source_tag}, #{INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // identify inline nullable-integer reference storage
            emitter.instruction(&format!("b.ne {ordinary_label}"));             // other source layouts keep their existing decoding
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {source_tag}, {INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // identify inline nullable-integer reference storage
            emitter.instruction(&format!("jne {ordinary_label}"));              // other source layouts keep their existing decoding
        }
    }
    abi::emit_load_from_address(emitter, source_tag, storage, 8);
    abi::emit_jump(emitter, box_label);
    emitter.label(ordinary_label);
}

/// Clones a boxed runtime Mixed argument container into a normalized boxed Mixed container.
pub(crate) fn emit_clone_runtime_mixed_invoker_arg_as_mixed(
    dest_reg: &str,
    emitter: &mut Emitter,
    next_label: &mut dyn FnMut(&str) -> String,
    data: &mut DataSection,
) {
    let tag_reg = abi::secondary_scratch_reg(emitter);
    let payload_reg = abi::tertiary_scratch_reg(emitter);
    let indexed_label = next_label("invoker_normalize_mixed_indexed");
    let assoc_label = next_label("invoker_normalize_mixed_assoc");
    let done_label = next_label("invoker_normalize_mixed_done");
    let indexed_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let assoc_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };

    abi::emit_load_from_address(emitter, tag_reg, dest_reg, 0);
    abi::emit_load_from_address(emitter, payload_reg, dest_reg, 8);
    abi::emit_push_reg(emitter, payload_reg);                                   // preserve the unboxed runtime argument container while normalizing by Mixed tag
    emit_branch_if_mixed_arg_tag(
        tag_reg,
        value_boxing::runtime_value_tag(&indexed_ty),
        &indexed_label,
        emitter,
    );
    emit_branch_if_mixed_arg_tag(
        tag_reg,
        value_boxing::runtime_value_tag(&assoc_ty),
        &assoc_label,
        emitter,
    );
    emit_call_user_func_array_invalid_mixed_args_abort(emitter, data);

    emitter.label(&indexed_label);
    abi::emit_load_temporary_stack_slot(emitter, dest_reg, 0);
    abi::emit_release_temporary_stack(emitter, 16);                             // discard the borrowed indexed-array pointer after loading it for cloning
    emit_clone_indexed_array_for_invoker_with_runtime_tag(dest_reg, emitter);
    emit_box_invoker_arg_clone_as_mixed(dest_reg, &indexed_ty, emitter);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&assoc_label);
    abi::emit_load_temporary_stack_slot(emitter, dest_reg, 0);
    abi::emit_release_temporary_stack(emitter, 16);                             // discard the borrowed hash pointer after loading it for cloning
    emit_clone_assoc_array_for_invoker(dest_reg, emitter);
    emit_box_invoker_arg_clone_as_mixed(dest_reg, &assoc_ty, emitter);

    emitter.label(&done_label);
}

/// Clones and boxes a statically `Array(Mixed)` callback argument container by its heap kind.
///
/// A generic `array` local can be promoted to a hash at runtime (`$r[$mixedKey] = ...` with a
/// string key goes through `__rt_array_set_mixed_key`), so its static type does not say which
/// layout the pointer holds. Cloning a hash as a packed array read its entries as packed slots
/// and the invoker then crashed. The heap kind picks the clone and the boxed Mixed tag; the
/// named-argument normalizer then sees the hash exactly as it does for a literal.
///
/// With `share_sole_temporary` the caller promises the container is an owned temporary of the
/// call. A packed Mixed array nothing else references (refcount 1, value tag Mixed) is then
/// boxed by retaining it instead of cloning it: the invoker only reads the argument boxes, the
/// caller's own release after the call drops its share, and no other owner can observe the
/// array. Anything shared keeps the clone.
pub(crate) fn emit_clone_mixed_array_or_hash_for_invoker(
    dest_reg: &str,
    emitter: &mut Emitter,
    next_label: &mut dyn FnMut(&str) -> String,
    share_sole_temporary: bool,
) {
    let hash_label = next_label("invoker_arg_kind_hash");
    let done_label = next_label("invoker_arg_kind_done");
    let clone_label = next_label("invoker_arg_kind_clone");
    let indexed_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let assoc_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    let result_reg = abi::int_result_reg(emitter);

    abi::emit_push_reg(emitter, dest_reg);                                      // preserve the argument container while its heap kind is probed
    if result_reg != dest_reg {
        emitter.instruction(&format!("mov {}, {}", result_reg, dest_reg));      // pass the container to the heap-kind probe
    }
    abi::emit_call_label(emitter, "__rt_heap_kind");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #3");                                  // is the container a promoted associative hash?
            emitter.instruction(&format!("b.eq {}", hash_label));               // hashes keep their named keys
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, 3");                                  // is the container a promoted associative hash?
            emitter.instruction(&format!("je {}", hash_label));                 // hashes keep their named keys
        }
    }
    if share_sole_temporary {
        let probe = abi::secondary_scratch_reg(emitter).to_string();
        let kind = abi::tertiary_scratch_reg(emitter);
        abi::emit_load_temporary_stack_slot(emitter, dest_reg, 0);
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("ldr w{}, [{}, #-12]", &probe[1..], dest_reg)); // load the container refcount
                emitter.instruction(&format!("cmp w{}, #1", &probe[1..]));      // is the call's temporary the only owner?
                emitter.instruction(&format!("b.ne {}", clone_label));          // a shared container keeps the clone
                emitter.instruction(&format!("ldr {}, [{}, #-8]", kind, dest_reg)); // load the heap kind word with the packed value_type tag
                emitter.instruction(&format!("ubfx {}, {}, #8, #7", kind, kind)); // isolate the packed value_type tag
                emitter.instruction(&format!("cmp {}, #7", kind));              // does the array already hold boxed Mixed slots?
                emitter.instruction(&format!("b.ne {}", clone_label));          // other layouts need the converting clone
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("cmp DWORD PTR [{} - 12], 1", dest_reg)); // is the call's temporary the only owner?
                emitter.instruction(&format!("jne {}", clone_label));           // a shared container keeps the clone
                emitter.instruction(&format!("mov {}, QWORD PTR [{} - 8]", kind, dest_reg)); // load the heap kind word with the packed value_type tag
                emitter.instruction(&format!("shr {}, 8", kind));               // move the packed value_type tag into the low bits
                emitter.instruction(&format!("and {}, 0x7f", kind));            // isolate the packed value_type tag
                emitter.instruction(&format!("cmp {}, 7", kind));               // does the array already hold boxed Mixed slots?
                emitter.instruction(&format!("jne {}", clone_label));           // other layouts need the converting clone
            }
        }
        abi::emit_release_temporary_stack(emitter, 16);                         // discard the preserved pointer: the array is shared, not cloned
        let tag_reg = abi::secondary_scratch_reg(emitter);
        let zero_reg = abi::tertiary_scratch_reg(emitter);
        abi::emit_load_int_immediate(
            emitter,
            tag_reg,
            value_boxing::runtime_value_tag(&indexed_ty) as i64,
        );
        abi::emit_load_int_immediate(emitter, zero_reg, 0);
        value_boxing::emit_box_runtime_payload_as_mixed(emitter, tag_reg, dest_reg, zero_reg); // boxing retains the array for the invoker
        if result_reg != dest_reg {
            emitter.instruction(&format!("mov {}, {}", dest_reg, result_reg));  // hand the boxed container to the invoker ABI register
        }
        abi::emit_jump(emitter, &done_label);
        emitter.label(&clone_label);
    }
    abi::emit_load_temporary_stack_slot(emitter, dest_reg, 0);
    abi::emit_release_temporary_stack(emitter, 16);                             // discard the preserved pointer once it is reloaded for cloning
    emit_clone_indexed_array_for_invoker(dest_reg, &PhpType::Mixed, emitter);
    emit_box_invoker_arg_clone_as_mixed(dest_reg, &indexed_ty, emitter);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&hash_label);
    abi::emit_load_temporary_stack_slot(emitter, dest_reg, 0);
    abi::emit_release_temporary_stack(emitter, 16);                             // discard the preserved pointer once it is reloaded for cloning
    emit_clone_assoc_array_for_invoker_with_value_type(dest_reg, &PhpType::Mixed, emitter);
    emit_box_invoker_arg_clone_as_mixed(dest_reg, &assoc_ty, emitter);
    emitter.label(&done_label);
}

/// Clones and converts an indexed callback argument array to boxed Mixed slots.
pub(crate) fn emit_clone_indexed_array_for_invoker(
    dest_reg: &str,
    elem_ty: &PhpType,
    emitter: &mut Emitter,
) {
    let array_arg_reg = abi::int_arg_reg_name(emitter.target, 0);
    let tag_arg_reg = abi::int_arg_reg_name(emitter.target, 1);
    let result_reg = abi::int_result_reg(emitter);
    if array_arg_reg != dest_reg {
        emitter.instruction(&format!("mov {}, {}", array_arg_reg, dest_reg));   // pass the callback-argument array to the clone helper without mutating caller storage
    }
    abi::emit_call_label(emitter, "__rt_array_clone_shallow");
    if array_arg_reg != result_reg {
        emitter.instruction(&format!("mov {}, {}", array_arg_reg, result_reg)); // pass the cloned argument array to the Mixed-slot conversion helper
    }
    abi::emit_load_int_immediate(
        emitter,
        tag_arg_reg,
        value_boxing::runtime_value_tag(&elem_ty.codegen_repr()) as i64,
    );
    abi::emit_call_label(emitter, "__rt_array_to_mixed");
    if dest_reg != result_reg {
        emitter.instruction(&format!("mov {}, {}", dest_reg, result_reg));      // keep the normalized Mixed argument array in the invoker ABI register
    }
}

/// Clones and converts a runtime-typed indexed callback argument array to boxed Mixed slots.
pub(crate) fn emit_clone_indexed_array_for_invoker_with_runtime_tag(
    dest_reg: &str,
    emitter: &mut Emitter,
) {
    let array_arg_reg = abi::int_arg_reg_name(emitter.target, 0);
    let tag_arg_reg = abi::int_arg_reg_name(emitter.target, 1);
    let result_reg = abi::int_result_reg(emitter);
    if array_arg_reg != dest_reg {
        emitter.instruction(&format!("mov {}, {}", array_arg_reg, dest_reg));   // pass the runtime-typed callback array to the clone helper without mutating caller storage
    }
    abi::emit_call_label(emitter, "__rt_array_clone_shallow");
    if array_arg_reg != result_reg {
        emitter.instruction(&format!("mov {}, {}", array_arg_reg, result_reg)); // pass the cloned runtime-typed array to the Mixed-slot conversion helper
    }
    emit_load_indexed_array_runtime_value_type_tag(array_arg_reg, tag_arg_reg, emitter);
    abi::emit_call_label(emitter, "__rt_array_to_mixed");
    if dest_reg != result_reg {
        emitter.instruction(&format!("mov {}, {}", dest_reg, result_reg));      // keep the normalized Mixed argument array in the invoker ABI register
    }
}

/// Loads an indexed array's runtime value-type tag from its packed heap header.
fn emit_load_indexed_array_runtime_value_type_tag(
    array_reg: &str,
    tag_reg: &str,
    emitter: &mut Emitter,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {}, [{}, #-8]", tag_reg, array_reg)); // load the packed indexed-array metadata before Mixed-slot conversion
            emitter.instruction(&format!("lsr {}, {}, #8", tag_reg, tag_reg));  // move the indexed-array value_type tag into the low bits
            emitter.instruction(&format!("and {}, {}, #0x7f", tag_reg, tag_reg)); // isolate the runtime indexed-array value_type tag
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {}, QWORD PTR [{} - 8]", tag_reg, array_reg)); // load the packed indexed-array metadata before Mixed-slot conversion
            emitter.instruction(&format!("shr {}, 8", tag_reg));                // move the indexed-array value_type tag into the low bits
            emitter.instruction(&format!("and {}, 0x7f", tag_reg));             // isolate the runtime indexed-array value_type tag
        }
    }
}

/// Clones and converts an associative callback argument array to boxed Mixed entries.
pub(crate) fn emit_clone_assoc_array_for_invoker(dest_reg: &str, emitter: &mut Emitter) {
    emit_clone_assoc_array_for_invoker_with_value_type(dest_reg, &PhpType::Int, emitter);
}

/// Clones an associative callback argument array and boxes entries when needed.
pub(crate) fn emit_clone_assoc_array_for_invoker_with_value_type(
    dest_reg: &str,
    value_ty: &PhpType,
    emitter: &mut Emitter,
) {
    let hash_arg_reg = abi::int_arg_reg_name(emitter.target, 0);
    let result_reg = abi::int_result_reg(emitter);
    if hash_arg_reg != dest_reg {
        emitter.instruction(&format!("mov {}, {}", hash_arg_reg, dest_reg));    // pass the callback-argument hash to the clone helper without mutating caller storage
    }
    abi::emit_call_label(emitter, "__rt_hash_clone_shallow");
    if hash_arg_reg != result_reg {
        emitter.instruction(&format!("mov {}, {}", hash_arg_reg, result_reg));  // pass the cloned argument hash to the Mixed-entry conversion helper
    }
    if !matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        abi::emit_call_label(emitter, "__rt_hash_to_mixed");
    }
    if dest_reg != result_reg {
        emitter.instruction(&format!("mov {}, {}", dest_reg, result_reg));      // keep the normalized Mixed argument hash in the invoker ABI register
    }
}

/// Boxes the normalized argument clone as `Mixed` and releases the caller-side clone owner.
pub(crate) fn emit_box_invoker_arg_clone_as_mixed(
    dest_reg: &str,
    container_ty: &PhpType,
    emitter: &mut Emitter,
) {
    let tag_reg = abi::secondary_scratch_reg(emitter);
    let zero_reg = abi::tertiary_scratch_reg(emitter);

    abi::emit_push_reg(emitter, dest_reg);                                      // preserve the cloned argument container while Mixed boxing retains it
    abi::emit_load_int_immediate(
        emitter,
        tag_reg,
        value_boxing::runtime_value_tag(container_ty) as i64,
    );
    abi::emit_load_int_immediate(emitter, zero_reg, 0);
    value_boxing::emit_box_runtime_payload_as_mixed(emitter, tag_reg, dest_reg, zero_reg);
    abi::emit_push_reg(emitter, abi::int_result_reg(emitter));                  // preserve the boxed Mixed argument while dropping the clone owner
    abi::emit_load_temporary_stack_slot(emitter, abi::int_result_reg(emitter), 16);
    abi::emit_decref_if_refcounted(emitter, container_ty);
    abi::emit_pop_reg(emitter, dest_reg);                                       // move the boxed Mixed argument into the invoker ABI register
    abi::emit_release_temporary_stack(emitter, 16);                             // discard the preserved clone slot after ownership transfer
}

/// Branches to `label` when a boxed invoker argument carries `expected_tag`.
pub(crate) fn emit_branch_if_mixed_arg_tag(
    tag_reg: &str,
    expected_tag: u8,
    label: &str,
    emitter: &mut Emitter,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #{}", tag_reg, expected_tag)); // check the runtime tag of the boxed invoker argument container
            emitter.instruction(&format!("b.eq {}", label));                    // dispatch to the handler for this argument-container shape
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", tag_reg, expected_tag)); // check the runtime tag of the boxed invoker argument container
            emitter.instruction(&format!("je {}", label));                      // dispatch to the handler for this argument-container shape
        }
    }
}

/// Emits assembly for a descriptor invoker argument-container type mismatch.
pub(crate) fn emit_call_user_func_array_invalid_mixed_args_abort(
    emitter: &mut Emitter,
    data: &mut DataSection,
) {
    let (message_label, message_len) = data.add_string(
        b"Fatal error: callable descriptor invoker expected an indexed or associative argument array\n",
    );
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_fatal_write(emitter, &message_label, message_len);
            abi::emit_exit(emitter, 1);
        }
        Arch::X86_64 => {
            abi::emit_fatal_write(emitter, &message_label, message_len);
            abi::emit_exit(emitter, 1);
        }
    }
}
