//! Purpose:
//! Emits storage for managed reference cells that carry a property write guard.
//!
//! Called from:
//! - The compiler's typed-property reference emitter.
//!
//! Key details:
//! - The ordinary two-word payload precedes the guard's metadata.
//! - The host supplies the acceptance code and the static diagnostic suffix.

use crate::layout::{x86_64_heap_kind_word, REFERENCE_CELL_SIZE};
use crate::{Arch, Emitter, TargetAbi, abi};

/// High-word representation published beside a retained property owner.
#[derive(Clone, Copy)]
pub enum RetainedPropertyHighWord {
    /// The low word is a complete boxed owner, so the high word stays empty.
    Empty,
    /// The low word is an unboxed refcounted payload identified by this tag.
    Tag(crate::ValueTag),
}

/// Header flag distinguishing a typed-property reference cell from an ordinary owned cell.
///
/// The bit sits above the payload tag and the collector pin, so every existing cell kind and
/// ownership dispatcher keeps reading the same low bytes.
pub const CELL_FLAG: i64 = 1 << 19;

/// Offset of the static diagnostic suffix pointer in a typed-property reference cell.
const SUFFIX_PTR_OFFSET: usize = REFERENCE_CELL_SIZE;
/// Offset of the static diagnostic suffix length.
const SUFFIX_LEN_OFFSET: usize = SUFFIX_PTR_OFFSET + 8;
/// Offset of the runtime acceptance code selected from the property's declared type.
const TYPE_CODE_OFFSET: usize = SUFFIX_LEN_OFFSET + 8;
/// Offset of the zeroed final word in the metadata.
const RESERVED_OFFSET: usize = TYPE_CODE_OFFSET + 8;
/// Byte size of a typed-property reference cell: two payload words plus four metadata words.
const CELL_BYTES: i64 = (RESERVED_OFFSET + 8) as i64;

/// Semantic metadata fields of a typed-property reference cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PropertyCellField {
    /// Static diagnostic suffix pointer.
    SuffixPointer,
    /// Static diagnostic suffix byte length.
    SuffixLength,
    /// Runtime declared-type acceptance selector.
    TypeCode,
}

impl PropertyCellField {
    /// Returns the private byte offset of this metadata field.
    const fn offset(self) -> usize {
        match self {
            Self::SuffixPointer => SUFFIX_PTR_OFFSET,
            Self::SuffixLength => SUFFIX_LEN_OFFSET,
            Self::TypeCode => TYPE_CODE_OFFSET,
        }
    }
}

/// Loads typed-property reference metadata without exposing its physical layout.
pub fn emit_load_metadata(
    emitter: &mut impl TargetAbi,
    destination: &str,
    cell: &str,
    field: PropertyCellField,
) {
    emitter.emit_load_from_address(destination, cell, field.offset());
}

/// Allocates a managed cell carrying a typed-property reference-assignment guard.
///
/// Input: payload descriptor tag plus the static diagnostic suffix pointer/length and the
/// acceptance code selected by the property's declared type. The cell has the ordinary two
/// payload words at offset zero, so callees keep reading and writing it with the parameter's
/// native representation. The extra words are read only by the store guard.
pub fn emit_new(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.label_global("__rt_property_reference_cell_new");
    match emitter.arch() {
        Arch::AArch64 => {
            // -- preserve the descriptor and diagnostics, then allocate the owned cell --
            emitter.instruction("sub sp, sp, #48");                             // reserve metadata and linkage slots
            emitter.instruction("stp x29, x30, [sp, #32]");                     // preserve the caller frame and return address
            emitter.instruction("add x29, sp, #32");                            // establish the allocator frame
            emitter.instruction("stp x1, x2, [sp, #0]");                        // keep the static suffix pointer and length
            emitter.instruction("str x3, [sp, #16]");                           // keep the acceptance code
            emitter.instruction("str x0, [sp, #24]");                           // keep the payload descriptor tag
            abi::emit_load_int_immediate(emitter, "x0", CELL_BYTES); // request payload plus metadata words
            abi::emit_call_label(emitter, "__rt_heap_alloc");                   // allocate the owned cell
            // -- publish the cell header, diagnostic metadata, and zeroed payload --
            emitter.instruction("ldr x9, [sp, #24]");                           // reload the payload descriptor tag
            emitter.instruction("lsl x9, x9, #8");                              // position the tag above the cell kind
            abi::emit_load_int_immediate(emitter, "x10", CELL_FLAG); // materialize the typed-property marker
            emitter.instruction("orr x9, x9, x10");                             // identify a typed-property reference cell
            crate::heap_kind::emit_load_kind(emitter, "x10", crate::layout::REFERENCE_CELL_KIND);
            emitter.instruction("orr x9, x9, x10");                             // preserve ordinary cell ownership dispatch
            emitter.instruction("str x9, [x0, #-8]");                           // publish the cell header
            emitter.instruction("ldr x10, [sp, #0]");                           // reload the static suffix pointer
            emitter.instruction("ldr x11, [sp, #8]");                           // reload the static suffix length
            emitter.instruction(&format!("str x10, [x0, #{SUFFIX_PTR_OFFSET}]")); // publish the diagnostic suffix pointer
            emitter.instruction(&format!("str x11, [x0, #{SUFFIX_LEN_OFFSET}]")); // publish the diagnostic suffix length
            emitter.instruction("ldr x10, [sp, #16]");                          // reload the property acceptance code
            emitter.instruction(&format!("str x10, [x0, #{TYPE_CODE_OFFSET}]")); // publish the guard selector
            emitter.instruction(&format!("str xzr, [x0, #{RESERVED_OFFSET}]")); // leave the metadata tail zeroed
            emitter.instruction("str xzr, [x0, #0]");                           // initialize the low payload word
            emitter.instruction("str xzr, [x0, #8]");                           // initialize the high payload word
            // -- restore the allocator frame --
            emitter.instruction("ldp x29, x30, [sp, #32]");                     // restore the caller frame and return address
            emitter.instruction("add sp, sp, #48");                             // release the allocator frame
            abi::emit_return(emitter);
        }
        Arch::X86_64 => {
            // -- preserve the descriptor and diagnostics, then allocate the owned cell --
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the allocator frame
            emitter.instruction("sub rsp, 48");                                 // reserve metadata and linkage slots
            emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                // keep the payload descriptor tag
            emitter.instruction("mov QWORD PTR [rbp - 16], rsi");               // keep the static suffix pointer
            emitter.instruction("mov QWORD PTR [rbp - 24], rdx");               // keep the static suffix length
            emitter.instruction("mov QWORD PTR [rbp - 32], rcx");               // keep the property acceptance code
            abi::emit_load_int_immediate(emitter, "rax", CELL_BYTES); // request payload plus metadata words
            abi::emit_call_label(emitter, "__rt_heap_alloc");                   // allocate the owned cell
            // -- publish the cell header, diagnostic metadata, and zeroed payload --
            emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                // reload the payload descriptor tag
            emitter.instruction("shl r10, 8");                                  // position the tag above the cell kind
            abi::emit_load_int_immediate(emitter, "r11", CELL_FLAG); // materialize the typed-property marker
            emitter.instruction("or r10, r11");                                 // identify a typed-property reference cell
            emitter.instruction(&format!("mov r11, 0x{:x}", x86_64_heap_kind_word(crate::layout::REFERENCE_CELL_KIND.raw()))); // load the managed reference-cell heap kind
            emitter.instruction("or r10, r11");                                 // preserve ordinary cell ownership dispatch
            emitter.instruction("mov QWORD PTR [rax - 8], r10");                // publish the cell header
            emitter.instruction("mov r10, QWORD PTR [rbp - 16]");               // reload the static suffix pointer
            emitter.instruction("mov r11, QWORD PTR [rbp - 24]");               // reload the static suffix length
            emitter.instruction(&format!("mov QWORD PTR [rax + {SUFFIX_PTR_OFFSET}], r10")); // publish the diagnostic suffix pointer
            emitter.instruction(&format!("mov QWORD PTR [rax + {SUFFIX_LEN_OFFSET}], r11")); // publish the diagnostic suffix length
            emitter.instruction("mov r10, QWORD PTR [rbp - 32]");               // reload the property acceptance code
            emitter.instruction(&format!("mov QWORD PTR [rax + {TYPE_CODE_OFFSET}], r10")); // publish the guard selector
            emitter.instruction(&format!("mov QWORD PTR [rax + {RESERVED_OFFSET}], 0")); // leave the metadata tail zeroed
            emitter.instruction("mov QWORD PTR [rax], 0");                      // initialize the low payload word
            emitter.instruction("mov QWORD PTR [rax + 8], 0");                  // initialize the high payload word
            // -- restore the allocator frame --
            emitter.instruction("mov rsp, rbp");                                // release the allocator frame
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            abi::emit_return(emitter);
        }
    }
}

/// Installs a newly allocated reference cell as the owner of one declared property.
pub fn emit_initialize_owned_property(
    emitter: &mut impl Emitter, object: &str, offset: usize, tag: crate::ValueTag,
    starts_uninitialized: bool,
) {
    let result = emitter.int_result_reg();
    let scratch = emitter.secondary_scratch_reg();
    let cell = if object == scratch { emitter.tertiary_scratch_reg() } else { scratch };
    emitter.emit_push_reg(object);
    super::emit_allocate_managed(emitter, tag);
    if starts_uninitialized {
        let marker = emitter.tertiary_scratch_reg();
        emitter.emit_load_int_immediate(marker, emitter.uninitialized_property_sentinel());
        emitter.emit_store_to_address(marker, result, 0);
    } else {
        emitter.emit_store_zero_to_address(result, 0);
    }
    emitter.emit_store_zero_to_address(result, 8);
    emitter.emit_reg_move(cell, result);
    emitter.emit_pop_reg(object);
    emitter.emit_store_to_address(cell, object, offset);
}

/// Binds a property to the reference in the result register after checking that it can escape.
/// An owning slot acquires the replacement before retiring the displaced cell.
pub fn emit_bind_property(
    emitter: &mut impl Emitter, object: &str, offset: usize, owns_cell: bool, safe: &str,
) {
    let result = emitter.int_result_reg();
    emitter.emit_push_reg(result);
    emitter.emit_push_reg(object);
    emitter.emit_call_label("__rt_reference_cell_is_unmanaged_borrow");
    emitter.emit_branch_if_int_result_zero(safe);
    emitter.emit_pop_reg(object);
    emitter.emit_pop_reg(result);
    emitter.emit_call_label("__rt_unmanaged_reference_escape_error");
    emitter.label(safe);
    emitter.emit_pop_reg(object);
    emitter.emit_pop_reg(result);

    if owns_cell {
        emitter.emit_push_reg(object);
        emitter.emit_call_label("__rt_reference_cell_retain_mixed");
        emitter.emit_pop_reg(object);
        let symbol_scratch = emitter.symbol_scratch_reg();
        let previous = if object == symbol_scratch {
            emitter.secondary_scratch_reg()
        } else {
            symbol_scratch
        };
        emitter.emit_load_from_address(previous, object, offset);
        emitter.emit_store_to_address(result, object, offset);
        emitter.emit_store_zero_to_address(object, offset + 8);
        emitter.emit_reg_move(result, previous);
        emitter.emit_call_label("__rt_reference_cell_release");
    } else {
        // A typed parameter may also point into a caller frame or an array. Keep the
        // original address in all cases and acquire only a proven managed cell.
        let borrowed = format!("{safe}_borrowed");
        let publish = format!("{safe}_publish");
        let done = format!("{safe}_done");
        let marker = emitter.secondary_scratch_reg();
        let marker = if marker == object { emitter.symbol_scratch_reg() } else { marker };
        emitter.emit_push_reg(object);
        emitter.emit_push_reg(result);
        emitter.emit_call_label("__rt_reference_cell_owner");
        emitter.emit_branch_if_int_result_zero(&borrowed);
        emitter.emit_call_label("__rt_incref");
        emitter.emit_load_int_immediate(marker, MANAGED);
        emitter.emit_jump(&publish);
        emitter.label(&borrowed);
        emitter.emit_load_int_immediate(marker, 0);
        emitter.label(&publish);
        emitter.emit_pop_reg(result);
        emitter.emit_pop_reg(object);
        let previous = if marker == emitter.symbol_scratch_reg() || object == emitter.symbol_scratch_reg() {
            emitter.tertiary_scratch_reg()
        } else {
            emitter.symbol_scratch_reg()
        };
        emitter.emit_load_from_address(previous, object, offset);
        emitter.emit_store_to_address(result, object, offset);
        emitter.emit_load_from_address(result, object, offset + 8);
        emitter.emit_store_to_address(marker, object, offset + 8);
        skip_borrowed(emitter, result, &done);
        emitter.emit_reg_move(result, previous);
        emitter.emit_call_label("__rt_reference_cell_release");
        emitter.label(&done);
    }
}

/// Object GC descriptor only, outside the range of PHP payload tags. The high word
/// distinguishes a managed reference cell from a borrowed frame or array address.
pub const CONDITIONAL_REFERENCE: crate::ValueTag = crate::ValueTag::new(12);

/// Only this marker grants ownership. Zero and the typed uninitialized sentinel do not.
const MANAGED: i64 = 1;

/// Skips cell operations for a raw address, including an as yet unbound property.
pub(crate) fn skip_borrowed(emitter: &mut impl Emitter, marker: &str, skip: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {marker}, #{MANAGED}"));          // require an acquired cell lease
            emitter.instruction(&format!("b.ne {skip}"));                       // borrowed addresses have no heap header
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {marker}, {MANAGED}"));           // require an acquired cell lease
            emitter.instruction(&format!("jne {skip}"));                        // borrowed addresses have no heap header
        }
    }
}

/// Routes conditional slots to the ordinary managed edge or past it. On entry the
/// index is a byte offset into the object. The ARM boxed clone already advanced it.
pub(crate) fn emit_conditional_edge(
    emitter: &mut impl Emitter, tag: &str, object: &str, offset: &str,
    at_marker: bool, owned: &str, skip: &str,
) {
    let ordinary = format!("{skip}_ordinary");
    crate::emit_compare_value_tag(emitter, tag, CONDITIONAL_REFERENCE);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("b.ne {ordinary}"));                   // leave ordinary descriptors unchanged
            emitter.instruction(&format!("add {tag}, {object}, {offset}"));     // locate the conditional property
            let delta = if at_marker { 0 } else { 8 };
            emitter.instruction(&format!("ldr {tag}, [{tag}, #{delta}]"));      // inspect the ownership marker
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("jne {ordinary}"));                    // leave ordinary descriptors unchanged
            emitter.instruction(&format!("mov {tag}, QWORD PTR [{object} + {offset} + 8]")); // inspect the ownership marker
        }
    }
    skip_borrowed(emitter, tag, skip);
    emitter.emit_jump(owned);
    emitter.label(&ordinary);
}

/// Stores the persisted string pair into one object slot, through a fresh reference cell when
/// the slot owns one.
///
/// `reload_object` must load the owner object pointer into `object_reg`; it runs after any
/// cell allocation, so it may read the helper's stack frame at its usual offsets.
pub fn emit_store_owned_string_property<E: TargetAbi>(
    emitter: &mut E,
    object_reg: &str,
    offset: usize,
    owns_reference: bool,
    reload_object: impl Fn(&mut E),
) {
    let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
    if !owns_reference {
        reload_object(emitter);
        abi::emit_store_to_address(emitter, ptr_reg, object_reg, offset);
        abi::emit_store_to_address(emitter, len_reg, object_reg, offset + 8);
        return;
    }
    // -- wrap the string in the object-owned reference cell its slot expects --
    abi::emit_push_reg(emitter, ptr_reg);
    abi::emit_push_reg(emitter, len_reg);
    crate::emit_load_value_tag(
        emitter,
        abi::int_arg_reg_name(emitter, 0),
        crate::ValueTag::STRING,
    );
    abi::emit_call_label(emitter, "__rt_reference_cell_new");
    let cell_reg = abi::int_result_reg(emitter);
    let value_ptr_reg = abi::secondary_scratch_reg(emitter);
    let value_len_reg = abi::tertiary_scratch_reg(emitter);
    abi::emit_pop_reg(emitter, value_len_reg);
    abi::emit_pop_reg(emitter, value_ptr_reg);
    abi::emit_store_to_address(emitter, value_ptr_reg, cell_reg, 0);
    abi::emit_store_to_address(emitter, value_len_reg, cell_reg, 8);
    reload_object(emitter);
    abi::emit_store_to_address(emitter, cell_reg, object_reg, offset);
    abi::emit_store_zero_to_address(emitter, object_reg, offset + 8);
}

/// Retains an owner and publishes it into a two-word object property.
///
/// The host reloads the value and object from stable storage. Memoir owns the temporary lease,
/// retain ordering, and the final low/high publication protocol.
pub fn emit_publish_retained_owner_property<E: TargetAbi>(
    emitter: &mut E,
    low_offset: usize,
    high_offset: usize,
    high_word: RetainedPropertyHighWord,
    load_value: impl Fn(&mut E, &str),
    load_object: impl Fn(&mut E, &str),
) {
    let result = abi::int_result_reg(emitter);
    load_value(emitter, result);
    abi::emit_push_reg(emitter, result);
    abi::emit_call_label(emitter, "__rt_incref");
    let value = abi::secondary_scratch_reg(emitter);
    abi::emit_pop_reg(emitter, value);
    let object = abi::tertiary_scratch_reg(emitter);
    load_object(emitter, object);
    abi::emit_store_to_address(emitter, value, object, low_offset);
    match high_word {
        RetainedPropertyHighWord::Empty => {
            abi::emit_store_zero_to_address(emitter, object, high_offset);
        }
        RetainedPropertyHighWord::Tag(tag) => {
            let high = abi::secondary_scratch_reg(emitter);
            crate::emit_load_value_tag(emitter, high, tag);
            abi::emit_store_to_address(emitter, high, object, high_offset);
        }
    }
}

/// Replaces the property cell and leaves its previous owner in the caller's retirement slot.
///
/// The caller owns the frame, with the property slot address at offset 8 and the displaced
/// owner at offset 16. The new cell is returned for type-source rebinding before retirement.
pub fn emit_replace_with_uninitialized(emitter: &mut impl Emitter) {
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_from_address(emitter, scratch, result, 0);
    abi::store_at_offset(emitter, scratch, 16);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x0, [{scratch}, #-8]"));          // read the old managed cell's payload descriptor
            emitter.instruction("ubfx x0, x0, #8, #7");                         // preserve the declared native payload shape
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rdi, QWORD PTR [{scratch} - 8]")); // read the old managed cell's payload descriptor
            emitter.instruction("shr rdi, 8");                                  // position the payload tag for cell allocation
            emitter.instruction("and edi, 127");                                // exclude heap-kind and collector flag bits
        }
    }
    abi::emit_call_label(emitter, "__rt_reference_cell_new");
    abi::emit_load_int_immediate(emitter, scratch, emitter.uninitialized_property_sentinel());
    abi::emit_store_to_address(emitter, scratch, result, 0);
    abi::emit_store_zero_to_address(emitter, result, 8);
    abi::load_at_offset(emitter, scratch, 8);
    abi::emit_store_to_address(emitter, result, scratch, 0);
    abi::emit_store_zero_to_address(emitter, scratch, 8);
}

/// Publishes a fresh uninitialized cell, runs host integration, then retires the displaced owner.
pub fn emit_unset_transaction<E: Emitter>(
    emitter: &mut E,
    integrate: impl FnOnce(&mut E, usize, usize),
) {
    const SLOT: usize = 8;
    const DISPLACED: usize = 16;
    const REPLACEMENT: usize = 24;
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_reference_property_unset");
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, result, SLOT);
    emit_replace_with_uninitialized(emitter);
    abi::store_at_offset(emitter, result, REPLACEMENT);
    integrate(emitter, SLOT, REPLACEMENT);
    abi::load_at_offset(emitter, result, DISPLACED);
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Keeps only a live allocator-owned reference cell carrying typed-property metadata.
pub fn emit_check_managed_guard(emitter: &mut impl Emitter, done: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.emit_call_label("__rt_gc_candidate_live");                   // validate allocator-owned cell identity
            emitter.instruction(&format!("cbz x0, {done}"));                    // stack-backed references need no property guard
            emitter.instruction("ldrb w10, [x0, #-8]");                         // inspect the live allocation kind
            crate::heap_kind::emit_compare_kind(emitter, "w10", crate::layout::REFERENCE_CELL_KIND); // is this an owned reference cell?
            emitter.instruction(&format!("b.ne {done}"));                       // ordinary heap allocations have no typed-property metadata
            emitter.instruction("ldr x10, [x0, #-8]");                          // reload the full cell header
            emitter.emit_load_int_immediate("x11", CELL_FLAG); // materialize the property marker
            emitter.instruction("tst x10, x11");                                // does this cell carry a typed-property guard?
            emitter.instruction(&format!("b.eq {done}"));                       // ordinary local references keep their fast path
        }
        Arch::X86_64 => {
            emitter.emit_call_label("__rt_gc_candidate_live");                   // require exact allocator-owned identity
            emitter.instruction("test rax, rax");                               // did the address name a live allocation?
            emitter.instruction(&format!("je {done}"));                         // stack-backed references need no property guard
            crate::heap_kind::emit_compare_kind_x86_64(emitter, "rax", crate::layout::REFERENCE_CELL_KIND); // is this an owned reference cell?
            emitter.instruction(&format!("jne {done}"));                        // ordinary allocations have no typed-property metadata
            emitter.emit_load_int_immediate("r10", CELL_FLAG); // materialize the property marker
            emitter.instruction("test QWORD PTR [rax - 8], r10");               // does this cell carry a typed-property guard?
            emitter.instruction(&format!("je {done}"));                         // ordinary local references keep their fast path
        }
    }
}
