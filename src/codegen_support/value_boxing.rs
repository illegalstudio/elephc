//! Purpose:
//! Shared emitters for boxing PHP values into runtime `Mixed` cells.
//! Keeps ABI register shuffling and ownership-transfer boxing outside AST-specific codegen.
//!
//! Called from:
//! - `crate::codegen` EIR lowerers and `crate::codegen_support` helper emitters.
//!
//! Key details:
//! - Tag values and payload register conventions must match `__rt_mixed_from_value`.
//! - `container_value_tag()` is the tag stored for an array or hash element: pointer words use
//!   `POINTER_ARRAY_VALUE_TYPE` (13) instead of the integer tag a boxed pointer takes.
//! - `mixed_unbox_payload_reg()` is the matching contract for the OTHER direction: it names
//!   the register `__rt_mixed_unbox` returns its payload low word in, which is not the first
//!   argument register on AArch64.
//! - Owned boxing paths transfer or release references without double-freeing payloads.
//! - Mixed-element indexed arrays may contain promoted hash storage, so boxing probes their kind.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::{abi, platform::Arch};
use crate::types::PhpType;

/// Runtime value tag marking a hash-entry payload that is a managed reference cell.
///
/// This is not a [`PhpType`] tag: PHP reference entries store the cell pointer in the low
/// payload word and must be dereferenced by every value reader. It lives beside the other
/// runtime value tags so hash writers and reference-cell helpers name the same number.
pub(crate) const REFERENCE_CELL_VALUE_TAG: u8 = 11;

/// Names the register `__rt_mixed_unbox` returns its payload LOW word in, per target.
///
/// The helper answers a triple: the runtime tag, the payload low word, and the payload high
/// word. On AArch64 those are `x0`, `x1`, `x2`; on x86_64 they are `rax`, `rdi`, `rdx`. The
/// payload therefore lands in the FIRST ARGUMENT register on x86_64 but NOT on AArch64, where
/// that register carries the tag instead. Deriving the payload register from the argument-register
/// helper looks correct on x86_64 and silently yields the constant tag value on every AArch64
/// target, so the contract is named once here and read from this one place.
pub(crate) fn mixed_unbox_payload_reg(target: crate::codegen_support::platform::Target) -> &'static str {
    match target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    }
}

/// Returns the runtime value tag byte for a PhpType.
pub(crate) fn runtime_value_tag(ty: &PhpType) -> u8 {
    match ty {
        PhpType::Int => 0,
        PhpType::Str => 1,
        PhpType::Float => 2,
        PhpType::Bool | PhpType::False => 3,
        PhpType::Array(_) => 4,
        PhpType::AssocArray { .. } => 5,
        PhpType::Object(_) => 6,
        PhpType::Mixed | PhpType::DeclaredCallable => 7,
        PhpType::Union(_) => 7,
        PhpType::Iterable => 7,
        PhpType::Void => 8,
        PhpType::Resource(_) => 9,
        PhpType::Callable => 10,
        PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_) | PhpType::Never | PhpType::Narrow(_) => 0,
        PhpType::TaggedScalar => {
            unreachable!("TaggedScalar carries its runtime tag in the tag register, not a static tag")
        }
    }
}

/// Returns the runtime value tag an indexed-array header or hash entry records for an element of
/// type `ty`.
///
/// A pointer element (`ptr<T>` or `?ptr<T>`) is stored as its raw word under
/// `POINTER_ARRAY_VALUE_TYPE`, so dynamic readers show the null pointer as PHP null rather than
/// integer 0. Every other type uses `runtime_value_tag`.
pub(crate) fn container_value_tag(ty: &PhpType) -> i64 {
    if matches!(ty.codegen_repr(), PhpType::Pointer(_)) {
        crate::codegen_support::sentinels::POINTER_ARRAY_VALUE_TYPE
    } else {
        runtime_value_tag(ty) as i64
    }
}

/// Boxes raw register-based value components into a runtime Mixed cell via __rt_mixed_from_value.
pub(crate) fn emit_box_runtime_payload_as_mixed(
    emitter: &mut Emitter,
    value_tag_reg: &str,
    value_lo_reg: &str,
    value_hi_reg: &str,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x0, {}", value_tag_reg));         // x0 = runtime value tag for the mixed boxing helper
            emitter.instruction(&format!("mov x1, {}", value_lo_reg));          // x1 = low payload word for the mixed boxing helper
            emitter.instruction(&format!("mov x2, {}", value_hi_reg));          // x2 = high payload word for the mixed boxing helper
            emitter.instruction("bl __rt_mixed_from_value");                    // retain/persist the payload as needed and return a boxed mixed cell
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rax, {}", value_tag_reg));        // rax = runtime value tag for the mixed boxing helper
            emitter.instruction(&format!("mov rdi, {}", value_lo_reg));         // rdi = low payload word for the mixed boxing helper
            emitter.instruction(&format!("mov rsi, {}", value_hi_reg));         // rsi = high payload word for the mixed boxing helper
            emitter.instruction("call __rt_mixed_from_value");                  // box the payload into a temporary mixed cell on x86_64
        }
    }
}

/// Boxes the current expression result in the ABI result registers into a runtime Mixed cell.
///
/// The match is on the REPRESENTATION, not on the declared type, and that is the whole fix: a
/// declared union is usually already a boxed Mixed and needs nothing, but `int|null` is not —
/// with the default tagged null representation it is an unboxed two-word `{payload, tag}` pair.
/// Matching the DECLARED `PhpType::Union(_)` caught it before `PhpType::TaggedScalar` could and
/// emitted NOTHING, so the callee read the raw payload as a Mixed pointer and the caller's own
/// `__rt_decref_mixed` ran on the integer: `var_export($nullableInt)` segfaulted (#1040).
///
/// `codegen_repr()` never returns a `Union`, so that half of the first arm is now unreachable. It
/// is kept because the arm states the contract — "already boxed, nothing to do" — and a future
/// representation could map a union to itself; the comment says so rather than letting the next
/// reader infer a live branch, which is how the original bug hid.
///
/// Pass the value's declared type when it is a `?ptr<T>`: its codegen form is the bare pointer,
/// and only the declared union says that address 0 is PHP null. A plain `ptr` boxes as its
/// integer address, 0 included (a null `ptr` is not PHP null).
pub(crate) fn emit_box_current_value_as_mixed(emitter: &mut Emitter, ty: &PhpType) {
    if crate::types::is_nullable_pointer_type(ty) {
        emit_box_nullable_pointer_word_as_mixed(emitter);
        return;
    }
    // A nullable-int union (`?int`) is TaggedScalar's two words in registers, not a boxed value:
    // the `Union` arm below would hand the raw payload on as a box pointer. A `?int` local passed
    // to an untyped parameter did exactly that (symfony/polyfill-mbstring's `mb_substr()`).
    if matches!(ty, PhpType::Union(_)) && ty.codegen_repr() == PhpType::TaggedScalar {
        return emit_box_current_value_as_mixed(emitter, &PhpType::TaggedScalar);
    }
    match &ty.codegen_repr() {
        PhpType::Mixed | PhpType::DeclaredCallable | PhpType::Union(_) => {}
        PhpType::Iterable => emit_box_dynamic_container_as_mixed(emitter, 4),
        PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed => {
            emit_box_dynamic_container_as_mixed(emitter, 3);
        }
        PhpType::TaggedScalar => match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction("mov x9, x0");                              // stage the tagged scalar payload while the tag moves into the helper tag register
                emitter.instruction("mov x0, x1");                              // pass the dynamic runtime tag as the mixed boxing helper tag argument
                emitter.instruction("mov x1, x9");                              // pass the tagged scalar payload as the mixed boxing helper low word
                emitter.instruction("mov x2, xzr");                             // tagged scalar payloads do not use a second word
                emitter.instruction("bl __rt_mixed_from_value");                // box the tagged scalar payload into a mixed cell
            }
            Arch::X86_64 => {
                emitter.instruction("mov rdi, rax");                            // pass the tagged scalar payload as the mixed boxing helper low word
                emitter.instruction("mov rax, rdx");                            // pass the dynamic runtime tag as the mixed boxing helper tag argument
                emitter.instruction("xor rsi, rsi");                            // tagged scalar payloads do not use a second word
                emitter.instruction("call __rt_mixed_from_value");              // box the tagged scalar payload into a mixed cell
            }
        },
        PhpType::Int
        | PhpType::Bool
        | PhpType::False
        | PhpType::Void
        | PhpType::Never
        | PhpType::Narrow(_)
        | PhpType::Resource(_) => match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction("mov x1, x0");                              // move the current scalar payload into the mixed helper argument register
                emitter.instruction("mov x2, xzr");                             // scalar mixed payloads do not use a second word
                emitter.instruction(&format!("mov x0, #{}", runtime_value_tag(ty))); // materialize the static value tag for this scalar
                emitter.instruction("bl __rt_mixed_from_value");                // box the scalar payload into a mixed cell
            }
            Arch::X86_64 => {
                emitter.instruction("mov rdi, rax");                            // move the current scalar payload into the mixed helper low-word register
                emitter.instruction("xor rsi, rsi");                            // scalar mixed payloads do not use a second word
                abi::emit_load_int_immediate(emitter, "rax", runtime_value_tag(ty) as i64);
                emitter.instruction("call __rt_mixed_from_value");              // box the scalar payload into a mixed cell
            }
        },
        PhpType::Float => match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction("fmov x1, d0");                             // move the current float bits into the mixed helper payload register
                emitter.instruction("mov x2, xzr");                             // float payloads only use the low word
                emitter.instruction("mov x0, #2");                              // runtime tag 2 = float
                emitter.instruction("bl __rt_mixed_from_value");                // box the float payload into a mixed cell
            }
            Arch::X86_64 => {
                emitter.instruction("movq rdi, xmm0");                          // move the current float bits into the mixed helper payload register
                emitter.instruction("xor rsi, rsi");                            // float payloads only use the low word
                abi::emit_load_int_immediate(emitter, "rax", 2);
                emitter.instruction("call __rt_mixed_from_value");              // box the float payload into a mixed cell
            }
        },
        PhpType::Str => match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction("mov x0, #1");                              // runtime tag 1 = string
                emitter.instruction("bl __rt_mixed_from_value");                // persist the string payload and box it into a mixed cell
            }
            Arch::X86_64 => {
                emitter.instruction("mov rdi, rax");                            // move the current string pointer into the mixed helper low-word register
                emitter.instruction("mov rsi, rdx");                            // move the current string length into the mixed helper high-word register
                abi::emit_load_int_immediate(emitter, "rax", 1);
                emitter.instruction("call __rt_mixed_from_value");              // box the string payload into a mixed cell
            }
        },
        PhpType::Array(_) => match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction("bl __rt_mixed_from_array_kind");           // preserve the runtime indexed-or-associative array shape in the boxed Mixed value
            }
            Arch::X86_64 => {
                emitter.instruction("call __rt_mixed_from_array_kind");         // preserve the runtime indexed-or-associative array shape in the boxed Mixed value
            }
        },
        PhpType::AssocArray { .. } | PhpType::Object(_) => {
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("mov x1, x0");                          // move the current heap pointer into the mixed helper payload register
                    emitter.instruction("mov x2, xzr");                         // heap-backed payloads only use the low word
                    emitter.instruction(&format!("mov x0, #{}", runtime_value_tag(ty))); // materialize the heap payload tag for the mixed helper
                    emitter.instruction("bl __rt_mixed_from_value");            // retain the heap child and box it into a mixed cell
                }
                Arch::X86_64 => {
                    emitter.instruction("mov rdi, rax");                        // move the current heap pointer into the mixed helper payload register
                    emitter.instruction("xor rsi, rsi");                        // heap-backed payloads only use the low word
                    abi::emit_load_int_immediate(emitter, "rax", runtime_value_tag(ty) as i64);
                    emitter.instruction("call __rt_mixed_from_value");          // box the heap child into a mixed cell
                }
            }
        }
        PhpType::Callable => match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction("mov x1, x0");                              // move the callable descriptor into the mixed helper payload register
                emitter.instruction("mov x2, xzr");                             // callable descriptor payloads only use the low word
                emitter.instruction("mov x0, #10");                             // runtime tag 10 = callable descriptor
                emitter.instruction("bl __rt_mixed_from_value");                // retain the callable descriptor and box it into a mixed cell
            }
            Arch::X86_64 => {
                emitter.instruction("mov rdi, rax");                            // move the callable descriptor into the mixed helper payload register
                emitter.instruction("xor rsi, rsi");                            // callable descriptor payloads only use the low word
                abi::emit_load_int_immediate(emitter, "rax", 10);
                emitter.instruction("call __rt_mixed_from_value");              // retain the callable descriptor and box it into a mixed cell
            }
        },
        PhpType::Buffer(elem) => emit_box_buffer_handle_as_mixed(emitter, elem),
        PhpType::Pointer(_) | PhpType::Packed(_) => {
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("mov x1, x0");                          // move the raw pointer into the mixed helper payload register
                    emitter.instruction("mov x2, xzr");                         // raw pointers only use the low word
                    emitter.instruction("mov x0, #0");                          // treat unsupported raw pointers as integer-like payloads for now
                    emitter.instruction("bl __rt_mixed_from_value");            // box the raw pointer bits into a mixed cell
                }
                Arch::X86_64 => {
                    emitter.instruction("mov rdi, rax");                        // move the raw pointer into the mixed helper payload register
                    emitter.instruction("xor rsi, rsi");                        // raw pointers only use the low word
                    abi::emit_load_int_immediate(emitter, "rax", 0);
                    emitter.instruction("call __rt_mixed_from_value");          // box the raw pointer bits into a mixed cell
                }
            }
        }
    }
}

/// Mixed tag of a boxed buffer handle: not a PHP value, so it is never read as an int. The
/// runtime's `__rt_mixed_buffer_*` helpers and the Mixed array readers compare against it.
pub(crate) const BUFFER_TAG: i64 = 15;

/// Returns the element-shape code a boxed buffer handle carries in its hi word, or 0 for a shape
/// the Mixed element paths do not serve (packed records).
fn buffer_element_kind(elem: &PhpType) -> u64 {
    use crate::types::ScalarWidth;
    match elem.codegen_repr() {
        PhpType::Int | PhpType::Pointer(_) | PhpType::Resource(_) => 1,
        PhpType::Float => 2,
        PhpType::Bool => 3,
        PhpType::Narrow(width) => match width {
            ScalarWidth::I8 => 4,
            ScalarWidth::U8 => 5,
            ScalarWidth::I16 => 6,
            ScalarWidth::U16 => 7,
            ScalarWidth::I32 => 8,
            ScalarWidth::U32 => 9,
            ScalarWidth::F32 => 10,
        },
        _ => 0,
    }
}

/// Symbol of the run-time field table of packed class `name`: a boxed `buffer<name>` carries its
/// address in the hi word, and a record reference (Mixed tag 16) inherits it.
pub(crate) fn packed_layout_symbol(name: &str) -> String {
    format!("_packed_layout_{}", crate::names::mangle_fqn(name))
}

/// Boxes a buffer handle under `BUFFER_TAG` with `elem`'s shape code in the hi word, so
/// `__rt_mixed_array_get`/`set` can address its elements through the Mixed.
fn emit_box_buffer_handle_as_mixed(emitter: &mut Emitter, elem: &PhpType) {
    let kind = buffer_element_kind(elem);
    let hi = kind;
    let layout = match elem {
        PhpType::Packed(name) => Some(packed_layout_symbol(name)),
        _ => None,
    };
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x1, x0");                                  // the buffer handle is the int payload
            match &layout {
                Some(symbol) => abi::emit_symbol_address(emitter, "x2", symbol), // a packed record carries its field table
                None => abi::emit_load_int_immediate(emitter, "x2", hi as i64),
            }
            abi::emit_load_int_immediate(emitter, "x0", BUFFER_TAG);
            emitter.instruction("bl __rt_mixed_from_value");                    // box the handle and its element shape
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");                                // the buffer handle is the int payload
            match &layout {
                Some(symbol) => abi::emit_symbol_address(emitter, "rsi", symbol), // a packed record carries its field table
                None => abi::emit_load_int_immediate(emitter, "rsi", hi as i64),
            }
            abi::emit_load_int_immediate(emitter, "rax", BUFFER_TAG);
            emitter.instruction("call __rt_mixed_from_value");                  // box the handle and its element shape
        }
    }
}

/// Boxes the `?ptr<T>` word in the result register: address 0 is PHP null, and any other
/// address is kept as an integer-like payload.
fn emit_box_nullable_pointer_word_as_mixed(emitter: &mut Emitter) {
    // -- box a ?ptr<T> word: address 0 as PHP null, any other address as an integer --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x1, x0");                                  // move the raw pointer into the mixed helper payload register
            emitter.instruction("mov x2, xzr");                                 // raw pointers only use the low word
            emitter.instruction("cmp x1, #0");                                  // address 0 is PHP null
            emitter.instruction("mov x9, #8");                                  // stage the runtime null tag
            emitter.instruction("csel x0, x9, xzr, eq");                        // box a null pointer as null and a live one as an integer-like payload
            emitter.instruction("bl __rt_mixed_from_value");                    // box the nullable pointer word into a mixed cell
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");                                // move the raw pointer into the mixed helper payload register
            emitter.instruction("xor rsi, rsi");                                // raw pointers only use the low word
            abi::emit_load_int_immediate(emitter, "rax", 0);
            abi::emit_load_int_immediate(emitter, "r11", 8);
            emitter.instruction("test rdi, rdi");                               // address 0 is PHP null
            emitter.instruction("cmovz rax, r11");                              // box a null pointer as null and a live one as an integer-like payload
            emitter.instruction("call __rt_mixed_from_value");                  // box the nullable pointer word into a mixed cell
        }
    }
}

/// Releases the pushed temporary refcounted value after an array push operation.
pub(crate) fn emit_release_pushed_refcounted_temp_after_array_push(
    emitter: &mut Emitter,
    ty: &PhpType,
) {
    if !ty.is_refcounted() {
        return;
    }

    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("str x0, [sp, #-16]!");                         // preserve the updated array pointer while releasing the pushed temporary
            emitter.instruction("ldr x0, [sp, #16]");                           // reload the pushed temporary pointer saved below the array result
            abi::emit_decref_if_refcounted(emitter, ty);
            emitter.instruction("ldr x0, [sp], #16");                           // restore the updated array pointer after releasing the pushed temporary
            emitter.instruction("add sp, sp, #16");                             // discard the saved pushed temporary pointer
        }
        Arch::X86_64 => {
            emitter.instruction("sub rsp, 16");                                 // reserve a temporary slot for the updated array pointer
            emitter.instruction("mov QWORD PTR [rsp], rax");                    // preserve the updated array pointer while releasing the pushed temporary
            emitter.instruction("mov rax, QWORD PTR [rsp + 16]");               // reload the pushed temporary pointer saved below the array result
            abi::emit_decref_if_refcounted(emitter, ty);
            emitter.instruction("mov rax, QWORD PTR [rsp]");                    // restore the updated array pointer after releasing the pushed temporary
            emitter.instruction("add rsp, 32");                                 // discard the array-result slot and the pushed temporary slot
        }
    }
}

/// Boxes a compiled PHP return according to its private owner marker.
///
/// Newly allocated cells publish an owned result. Already boxed returns keep
/// their original marker, and native C intrinsics must not use this helper.
pub(crate) fn emit_box_current_php_return_as_mixed(
    emitter: &mut Emitter,
    ty: &PhpType,
    owned_label: &str,
    done_label: &str,
) {
    let representation = ty.codegen_repr();
    if matches!(representation, PhpType::Mixed | PhpType::Union(_)) { return; }
    if representation.is_refcounted() || matches!(representation, PhpType::Str | PhpType::Callable) {
        abi::emit_branch_if_php_return_owned(emitter, owned_label);
        emit_box_current_value_as_mixed(emitter, ty);
        abi::emit_jump(emitter, done_label);
        emitter.label(owned_label);
        if representation == PhpType::Str {
            // Fresh string helpers may use concat scratch. Persist first, then
            // validating release retires only an actual heap allocation. Claim
            // transient concat storage so persistence duplicates rather than
            // adopting the exact block that the original owner will release.
            abi::emit_call_label(emitter, "__rt_str_claim");
            let (pointer, _) = abi::string_result_regs(emitter);
            abi::emit_push_reg(emitter, pointer);
            emit_box_current_value_as_mixed(emitter, ty);
            let result = abi::int_result_reg(emitter);
            abi::emit_push_reg(emitter, result);
            abi::emit_load_temporary_stack_slot(emitter, result, 16);
            abi::emit_call_label(emitter, "__rt_heap_free_safe");
            abi::emit_pop_reg(emitter, result);
            abi::emit_release_temporary_stack(emitter, 16);
        } else {
            emit_box_current_owned_value_as_mixed(emitter, ty);
        }
        emitter.label(done_label);
    } else {
        emit_box_current_value_as_mixed(emitter, ty);
    }
    abi::emit_php_return_status(emitter, true);
}

/// Boxes an owned current result into Mixed and releases the original owner afterward.
pub(crate) fn emit_box_current_owned_value_as_mixed(emitter: &mut Emitter, ty: &PhpType) {
    match ty {
        PhpType::Str => emit_box_current_owned_string_as_mixed(emitter),
        PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Iterable
        | PhpType::Object(_)
        | PhpType::Callable => {
            emit_box_current_owned_refcounted_as_mixed_for_container(emitter, ty);
        }
        _ => emit_box_current_value_as_mixed(emitter, ty),
    }
}

/// Transfers the owned string result into a freshly allocated Mixed string cell.
fn emit_box_current_owned_string_as_mixed(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x1, x2, [sp, #-16]!");                     // preserve the owned string payload while allocating the Mixed cell
            emitter.instruction("mov x0, #24");                                 // mixed cells store tag plus two payload words
            emitter.instruction("bl __rt_heap_alloc");                          // allocate a fresh Mixed cell payload
            emitter.instruction("mov x9, #5");                                  // heap kind 5 = boxed Mixed cell
            emitter.instruction("str x9, [x0, #-8]");                           // stamp the Mixed heap header
            emitter.instruction("mov x10, #1");                                 // runtime tag 1 = string
            emitter.instruction("str x10, [x0]");                               // store the string runtime tag
            emitter.instruction("ldp x11, x12, [sp], #16");                     // restore the transferred string pointer and length
            emitter.instruction("stp x11, x12, [x0, #8]");                      // move the string payload into the Mixed cell
        }
        Arch::X86_64 => {
            emitter.instruction("sub rsp, 16");                                 // reserve spill space for the owned string payload
            emitter.instruction("mov QWORD PTR [rsp], rax");                    // preserve the owned string pointer while allocating the Mixed cell
            emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                // preserve the owned string length while allocating the Mixed cell
            emitter.instruction("mov rax, 24");                                 // mixed cells store tag plus two payload words
            emitter.instruction("call __rt_heap_alloc");                        // allocate a fresh Mixed cell payload
            emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(5))); // materialize the Mixed heap marker
            emitter.instruction("mov QWORD PTR [rax - 8], r10");                // stamp the Mixed heap header
            emitter.instruction("mov QWORD PTR [rax], 1");                      // store runtime tag 1 = string
            emitter.instruction("mov r10, QWORD PTR [rsp]");                    // reload the transferred string pointer
            emitter.instruction("mov QWORD PTR [rax + 8], r10");                // move the string pointer into the Mixed payload
            emitter.instruction("mov r10, QWORD PTR [rsp + 8]");                // reload the transferred string length
            emitter.instruction("mov QWORD PTR [rax + 16], r10");               // move the string length into the Mixed payload
            emitter.instruction("add rsp, 16");                                 // discard the temporary string payload spill
        }
    }
}

/// Boxes an owned refcounted value into a Mixed cell, then releases the original owner.
fn emit_box_current_owned_refcounted_as_mixed_for_container(emitter: &mut Emitter, ty: &PhpType) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("str x0, [sp, #-16]!");                         // preserve the owned source heap value while boxing it into Mixed
            emit_box_current_value_as_mixed(emitter, ty);
            emitter.instruction("str x0, [sp, #-16]!");                         // preserve the boxed Mixed result while releasing the original owner
            emitter.instruction("ldr x0, [sp, #16]");                           // reload the original heap value retained by the Mixed box
            abi::emit_decref_if_refcounted(emitter, ty);
            emitter.instruction("ldr x0, [sp], #16");                           // restore the boxed Mixed result
            emitter.instruction("add sp, sp, #16");                             // discard the saved original heap value pointer
        }
        Arch::X86_64 => {
            abi::emit_push_reg(emitter, "rax");
            emit_box_current_value_as_mixed(emitter, ty);
            abi::emit_push_reg(emitter, "rax");
            emitter.instruction("mov rax, QWORD PTR [rsp + 16]");               // reload the original heap value retained by the Mixed box
            abi::emit_decref_if_refcounted(emitter, ty);
            abi::emit_pop_reg(emitter, "rax");
            emitter.instruction("add rsp, 16");                                 // discard the saved original heap value pointer
        }
    }
}

/// The heap-kind ceilings a dynamic container is boxed under: arrays (3), iterables (4).
const DYNAMIC_CONTAINER_KINDS: [u8; 2] = [3, 4];

/// Boxes a dynamically shaped container, accepting arrays through kind 3 and iterables through kind 4.
///
/// One call into `__rt_mixed_box_container_<kind>`: the classification (heap-kind probe, range
/// check, tag mapping, `__rt_mixed_from_value`) was thirteen AArch64 instructions at each of the
/// ~27 000 sites that box a `mixed`-element array or an iterable in the compiled Symfony app.
/// The pointer is in the result register and the owned Mixed cell comes back in it; the clobbers
/// are those of the `__rt_mixed_from_value` call the sequence ended in.
fn emit_box_dynamic_container_as_mixed(emitter: &mut Emitter, maximum_kind: u8) {
    debug_assert!(DYNAMIC_CONTAINER_KINDS.contains(&maximum_kind));
    abi::emit_call_label(emitter, &format!("__rt_mixed_box_container_{maximum_kind}"));
}

/// Emits the `__rt_mixed_box_container_<kind>` routines of [`emit_box_dynamic_container_as_mixed`].
pub(crate) fn emit_box_dynamic_container_runtime(emitter: &mut Emitter) {
    for maximum_kind in DYNAMIC_CONTAINER_KINDS {
        emitter.blank();
        emitter.comment(&format!("--- runtime: mixed_box_container_{maximum_kind} ---"));
        emitter.label_global(&format!("__rt_mixed_box_container_{maximum_kind}"));
        match emitter.target.arch {
            Arch::AArch64 => emitter.instruction("stp x29, x30, [sp, #-16]!"), // preserve frame linkage and the return address across the nested calls
            Arch::X86_64 => {
                emitter.instruction("push rbp");                                // preserve the caller frame pointer
                emitter.instruction("mov rbp, rsp");                            // keep the stack 16-byte aligned for the nested calls
            }
        }
        emit_classify_and_box_dynamic_container(emitter, maximum_kind);
        match emitter.target.arch {
            Arch::AArch64 => emitter.instruction("ldp x29, x30, [sp], #16"),    // restore frame linkage and the return address
            Arch::X86_64 => emitter.instruction("pop rbp"),                     // restore the caller frame pointer
        }
        emitter.instruction("ret");                                             // return the owned Mixed cell
    }
}

/// The classification and boxing sequence itself, shared by every `__rt_mixed_box_container_<kind>`.
fn emit_classify_and_box_dynamic_container(emitter: &mut Emitter, maximum_kind: u8) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("str x0, [sp, #-16]!");                         // preserve the iterable heap pointer while probing its concrete heap kind
            emitter.instruction("bl __rt_heap_kind");                           // classify the raw iterable pointer by its heap-kind tag
            emitter.instruction("mov x9, x0");                                  // keep the heap kind available for tag normalization
            emitter.instruction("cmp x0, #2");                                  // is the heap kind at least the indexed-array tag?
            emitter.instruction("cset x10, hs");                                // record whether the iterable is in the supported heap-backed range lower bound
            emitter.instruction(&format!("cmp x0, #{}", maximum_kind));         // restrict dynamic containers to the declared array or iterable family
            emitter.instruction("cset x11, ls");                                // record whether the iterable is in the supported heap-backed range upper bound
            emitter.instruction("and x10, x10, x11");                           // combine the lower and upper bound checks into one predicate
            emitter.instruction("add x9, x9, #2");                              // map heap kind 2/3/4 to mixed tag 4/5/6
            emitter.instruction("mov x0, #8");                                  // default unknown iterable payloads to the null mixed tag
            emitter.instruction("cmp x10, #0");                                 // did the heap kind fall inside the supported iterable range?
            emitter.instruction("csel x0, x9, x0, ne");                         // choose the mapped concrete mixed tag when the range check succeeded
            emitter.instruction("ldr x1, [sp], #16");                           // restore the iterable heap pointer as the mixed payload low word
            emitter.instruction("mov x2, xzr");                                 // iterable payloads do not use a high payload word
            emitter.instruction("bl __rt_mixed_from_value");                    // retain the concrete heap payload and return an owned mixed cell
        }
        Arch::X86_64 => {
            abi::emit_push_reg(emitter, "rax");                                  // preserve the iterable heap pointer while probing its concrete heap kind
            emitter.instruction("call __rt_heap_kind");                         // classify the raw iterable pointer by its heap-kind tag
            emitter.instruction("mov r10, rax");                                // keep the heap kind available for tag normalization
            emitter.instruction("cmp rax, 2");                                  // is the heap kind at least the indexed-array tag?
            emitter.instruction("setae r11b");                                  // record whether the iterable is in the supported heap-backed range lower bound
            emitter.instruction(&format!("cmp rax, {}", maximum_kind));         // restrict dynamic containers to the declared array or iterable family
            emitter.instruction("setbe dl");                                    // record whether the iterable is in the supported heap-backed range upper bound
            emitter.instruction("and dl, r11b");                                // combine the lower and upper bound checks into one predicate byte
            emitter.instruction("add r10, 2");                                  // map heap kind 2/3/4 to mixed tag 4/5/6
            emitter.instruction("mov rax, 8");                                  // default unknown iterable payloads to the null mixed tag
            emitter.instruction("test dl, dl");                                 // did the heap kind fall inside the supported iterable range?
            emitter.instruction("cmovne rax, r10");                             // choose the mapped concrete mixed tag when the range check succeeded
            abi::emit_pop_reg(emitter, "rdi");                                   // restore the iterable heap pointer as the mixed payload low word
            emitter.instruction("xor rsi, rsi");                                // iterable payloads do not use a high payload word
            emitter.instruction("call __rt_mixed_from_value");                  // retain the concrete heap payload and return an owned mixed cell
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Mixed-element array boxing preserves runtime hash promotion without accepting object storage.
    #[test]
    fn mixed_element_array_boxing_uses_the_actual_container_kind() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for owned in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                let ty = PhpType::Array(Box::new(PhpType::Mixed));
                if owned {
                    emit_box_current_owned_value_as_mixed(&mut emitter, &ty);
                } else {
                    emit_box_current_value_as_mixed(&mut emitter, &ty);
                }
                let asm = emitter.output();
                assert!(asm.contains("__rt_mixed_box_container_3"), "{name}, owned={owned}");
                assert!(!asm.contains("__rt_heap_kind"), "{name}: the probe lives in the routine");
            }
            let mut routines = Emitter::new(Target::parse(name).unwrap());
            emit_box_dynamic_container_runtime(&mut routines);
            let routines = routines.output();
            assert!(routines.contains("__rt_heap_kind"), "{name}");
            let guard = if name == "linux-x86_64" { "cmp rax, 3" } else { "cmp x0, #3" };
            assert!(routines.contains(guard), "{name}");
            let iterable_guard = if name == "linux-x86_64" { "cmp rax, 4" } else { "cmp x0, #4" };
            assert!(routines.contains(iterable_guard), "{name}");
            assert_eq!(routines.matches("call __rt_mixed_from_value").count()
                + routines.matches("bl __rt_mixed_from_value").count(), 2, "{name}");
            let mut scalar_array = Emitter::new(Target::parse(name).unwrap());
            emit_box_current_value_as_mixed(&mut scalar_array, &PhpType::Array(Box::new(PhpType::Int)));
            assert!(!scalar_array.output().contains("__rt_heap_kind"), "{name}");
        }
    }
}
