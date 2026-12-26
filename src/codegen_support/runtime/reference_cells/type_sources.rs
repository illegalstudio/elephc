//! Purpose:
//! Tracks every typed property bound to a shared reference cell, so a write through the
//! reference is checked against all of them and against none that no longer holds it.
//!
//! Called from:
//! - Property cell creation, object cloning, property rebinding and `unserialize()` binding,
//!   through `__rt_reference_source_transfer`.
//! - The typed-reference write paths, through `__rt_reference_sources_resolve`.
//! - Final cell release in `__rt_local_ref_cell_release`, through `__rt_reference_sources_release`.
//!
//! Key details:
//! - The list hangs off the word after a typed cell's metadata, and only boxed `Mixed` cells use
//!   it. Each node is a 64-byte raw block: next, unused, the four metadata words at the same
//!   offsets as a cell, the owning object and the slot offset. Nodes own nothing.
//! - A cell no live property holds keeps its typed layout with acceptance code zero, which every
//!   write path accepts.
//! - A source is live while its object is live and its slot still holds the cell, so destroying,
//!   unsetting or rebinding a property needs no hook. A dead node gets a zero object and is
//!   unlinked by the next bind.
//! - With several differing sources the cell converts through
//!   `__rt_reference_multi_coercer`, which follows php-src's
//!   `zend_verify_ref_assignable_zval`: every source must accept the value and produce the same
//!   result.

use super::*;
use crate::codegen_support::runtime::property_ref_cells::{
    PROPERTY_REFERENCE_CELL_FLAG, PROPERTY_REFERENCE_SOURCES,
};
use crate::codegen_support::sentinels::{OBJECT_HEAP_KIND, REFERENCE_CELL_HEAP_KIND};
use crate::types::param_binding::{PROPERTY_REF_TYPE_MIXED, PROPERTY_REF_TYPE_UNION};

/// Separator between the two property names of PHP's conflict diagnostic.
pub(crate) const REFERENCE_SOURCE_AND: &str = " and property ";
/// Tail of PHP's conflict diagnostic.
pub(crate) const REFERENCE_SOURCE_CONFLICT: &str =
    ", as this would result in an inconsistent type conversion";
/// Opens PHP's diagnostic for a reference a later property would have to convert.
pub(crate) const REFERENCE_WIDEN_PREFIX: &str = "Reference with value of type ";
/// Introduces the property already holding that reference.
pub(crate) const REFERENCE_WIDEN_HELD: &str = " held by property ";
/// Introduces the property whose type cannot take it unchanged.
pub(crate) const REFERENCE_WIDEN_AGAINST: &str = " is not compatible with property ";
/// Length of ` to property `, which opens `unserialize()`'s per-property suffix.
const UNSER_SUFFIX_LEAD: i64 = 13;
/// Length of ` to reference held by property `, which opens every property's static suffix.
const SUFFIX_LEAD: i64 = 31;

const NODE_BYTES: i64 = 64;
const OBJECT: usize = 48;
const SLOT: usize = 56;

/// Emits the source-list helpers for the current target.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_transfer(emitter);
    emit_resolve(emitter);
    emit_release_list(emitter);
    emit_inherit(emitter);
    emit_multi_coercer(emitter);
    emit_widen_suffix(emitter);
}

/// Returns the three caller-saved scratch registers the helpers work in.
pub(super) fn scratch(emitter: &Emitter) -> (&'static str, &'static str, &'static str) {
    match emitter.target.arch {
        Arch::AArch64 => ("x9", "x10", "x11"),
        Arch::X86_64 => ("r8", "r9", "r10"),
    }
}

/// Branches to `label` when `left` and `right` compare as `condition` (`eq` or `ne`).
pub(super) fn branch_compare(emitter: &mut Emitter, left: &str, right: &str, equal: bool, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {left}, {right}"));               // compare the two words
            emitter.instruction(&format!("b.{} {label}", if equal { "eq" } else { "ne" })); // take the selected outcome
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {left}, {right}"));               // compare the two words
            emitter.instruction(&format!("{} {label}", if equal { "je" } else { "jne" })); // take the selected outcome
        }
    }
}

/// Branches to `label` when `reg` is zero.
pub(super) fn branch_zero(emitter: &mut Emitter, reg: &str, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("cbz {reg}, {label}")),   // nothing to follow
        Arch::X86_64 => {
            emitter.instruction(&format!("test {reg}, {reg}"));                 // is the word zero?
            emitter.instruction(&format!("jz {label}"));                        // nothing to follow
        }
    }
}

/// Branches to `label` when the header word in `header` lacks the typed-property flag.
fn branch_untyped(emitter: &mut Emitter, header: &str, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("tst {header}, #{PROPERTY_REFERENCE_CELL_FLAG}")); // does a typed property constrain it?
            emitter.instruction(&format!("b.eq {label}"));                      // unconstrained
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {header}, {PROPERTY_REFERENCE_CELL_FLAG}")); // does a typed property constrain it?
            emitter.instruction(&format!("jz {label}"));                        // unconstrained
        }
    }
}

/// Branches to `label` unless the header word in `header` describes a boxed `Mixed` payload.
fn branch_not_boxed(emitter: &mut Emitter, header: &str, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("ubfx {header}, {header}, #8, #7")), // isolate the payload tag
        Arch::X86_64 => {
            emitter.instruction(&format!("shr {header}, 8"));                   // position the payload tag
            emitter.instruction(&format!("and {header}, 127"));                 // isolate it
        }
    }
    branch_compare(emitter, header, &immediate(emitter, 7), false, label);
}

/// Formats an immediate operand for the current assembler dialect.
pub(super) fn immediate(emitter: &Emitter, value: i64) -> String {
    match emitter.target.arch {
        Arch::AArch64 => format!("#{value}"),
        Arch::X86_64 => value.to_string(),
    }
}

/// Emits `__rt_reference_source_transfer(old_cell, old_object, new_cell, new_object, offset)`.
///
/// Records that the property at `offset` of `new_object` now holds `new_cell`, with the
/// declared type the property at `offset` of `old_object` gave `old_cell`. Creating a property
/// passes the same cell and object twice. An untyped or unboxed cell records nothing.
fn emit_transfer(emitter: &mut Emitter) {
    const OLD: usize = 8;
    const OLD_OBJECT: usize = 16;
    const NEW: usize = 24;
    const NEW_OBJECT: usize = 32;
    const AT: usize = 40;
    const META: usize = 48;
    const NODE: usize = 56;
    const LINK: usize = 64;
    let done = "__rt_reference_source_transfer_done";
    let find = "__rt_reference_source_transfer_find";
    let next = "__rt_reference_source_transfer_find_next";
    let found = "__rt_reference_source_transfer_found";
    let alloc = "__rt_reference_source_transfer_alloc";
    let flagged = "__rt_reference_source_transfer_flagged";
    let append = "__rt_reference_source_transfer_append";
    let drop = "__rt_reference_source_transfer_drop";
    let keep = "__rt_reference_source_transfer_keep";
    let link = "__rt_reference_source_transfer_link";
    let (a, b, c) = scratch(emitter);
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_reference_source_transfer");
    abi::emit_frame_prologue(emitter, 80);
    for (index, offset) in [OLD, OLD_OBJECT, NEW, NEW_OBJECT, AT].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(target, index), offset);
    }
    abi::load_at_offset(emitter, b, NEW);
    load_header(emitter, a, b);
    branch_untyped(emitter, a, done);
    branch_not_boxed(emitter, a, done);
    abi::load_at_offset(emitter, b, OLD);
    load_header(emitter, a, b);
    branch_untyped(emitter, a, done);
    abi::store_at_offset(emitter, b, META);
    // -- prefer the node naming the old binding over the cell's own metadata --
    branch_not_boxed(emitter, a, alloc);
    abi::emit_load_from_address(emitter, a, b, PROPERTY_REFERENCE_SOURCES);
    emitter.label(find);
    branch_zero(emitter, a, alloc);
    abi::emit_load_from_address(emitter, b, a, OBJECT);
    abi::load_at_offset(emitter, c, OLD_OBJECT);
    branch_compare(emitter, b, c, false, next);
    abi::emit_load_from_address(emitter, b, a, SLOT);
    abi::load_at_offset(emitter, c, AT);
    branch_compare(emitter, b, c, true, found);
    emitter.label(next);
    abi::emit_load_from_address(emitter, a, a, 0);
    abi::emit_jump(emitter, find);
    emitter.label(found);
    abi::store_at_offset(emitter, a, META);

    emitter.label(alloc);
    abi::load_at_offset(emitter, b, META);
    abi::emit_load_from_address(emitter, a, b, 32);
    branch_zero(emitter, a, done);
    abi::emit_load_int_immediate(emitter, result, NODE_BYTES);
    abi::emit_call_label(emitter, "__rt_heap_alloc");
    abi::store_at_offset(emitter, result, NODE);
    abi::emit_store_zero_to_address(emitter, result, 0);
    abi::emit_store_zero_to_address(emitter, result, 8);
    abi::load_at_offset(emitter, b, META);
    for offset in [16, 24, 32, 40] {
        abi::emit_load_from_address(emitter, a, b, offset);
        abi::emit_store_to_address(emitter, a, result, offset);
    }
    abi::load_at_offset(emitter, a, NEW_OBJECT);
    abi::emit_store_to_address(emitter, a, result, OBJECT);
    abi::load_at_offset(emitter, a, AT);
    abi::emit_store_to_address(emitter, a, result, SLOT);

    // -- a cell no property constrained yet takes this property's type --
    abi::load_at_offset(emitter, b, NEW);
    abi::emit_load_from_address(emitter, a, b, 32);
    branch_compare(emitter, a, &immediate(emitter, 0), false, flagged);
    abi::load_at_offset(emitter, c, NODE);
    for offset in [16, 24, 32, 40] {
        abi::emit_load_from_address(emitter, a, c, offset);
        abi::emit_store_to_address(emitter, a, b, offset);
    }
    emitter.label(flagged);
    // -- append at the tail, unlinking dead nodes and an older node for this same slot --
    abi::load_at_offset(emitter, a, NEW);
    add(emitter, a, &immediate(emitter, PROPERTY_REFERENCE_SOURCES as i64));
    abi::store_at_offset(emitter, a, LINK);
    emitter.label(append);
    abi::load_at_offset(emitter, b, LINK);
    abi::emit_load_from_address(emitter, a, b, 0);
    branch_zero(emitter, a, link);
    abi::emit_load_from_address(emitter, b, a, OBJECT);
    branch_zero(emitter, b, drop);
    abi::load_at_offset(emitter, c, NEW_OBJECT);
    branch_compare(emitter, b, c, false, keep);
    abi::emit_load_from_address(emitter, b, a, SLOT);
    abi::load_at_offset(emitter, c, AT);
    branch_compare(emitter, b, c, false, keep);
    emitter.label(drop);
    abi::emit_load_from_address(emitter, c, a, 0);
    abi::load_at_offset(emitter, b, LINK);
    abi::emit_store_to_address(emitter, c, b, 0);
    abi::emit_reg_move(emitter, result, a);
    abi::emit_call_label(emitter, "__rt_heap_free");
    abi::emit_jump(emitter, append);
    emitter.label(keep);
    abi::store_at_offset(emitter, a, LINK);
    abi::emit_jump(emitter, append);
    emitter.label(link);
    abi::load_at_offset(emitter, a, NODE);
    abi::load_at_offset(emitter, b, LINK);
    abi::emit_store_to_address(emitter, a, b, 0);
    emitter.label(done);
    abi::emit_frame_restore(emitter, 80);
    abi::emit_return(emitter);
}

/// Emits `__rt_reference_source_inherit(old_cell, slot_address, new_cell)`.
///
/// Gives a property detached from a shared cell its own declaration again. The old cell's
/// metadata may describe another source, or the combined check over all of them; the source
/// node naming this property holds its own.
fn emit_inherit(emitter: &mut Emitter) {
    let done = "__rt_reference_source_inherit_done";
    let walk = "__rt_reference_source_inherit_walk";
    let next = "__rt_reference_source_inherit_next";
    let (a, b, c) = scratch(emitter);
    let target = emitter.target;
    let old = abi::int_arg_reg_name(target, 0);
    let slot = abi::int_arg_reg_name(target, 1);
    let new = abi::int_arg_reg_name(target, 2);
    emitter.blank();
    emitter.label_global("__rt_reference_source_inherit");
    load_header(emitter, a, old);
    branch_untyped(emitter, a, done);
    branch_not_boxed(emitter, a, done);
    abi::emit_load_from_address(emitter, a, old, PROPERTY_REFERENCE_SOURCES);
    emitter.label(walk);
    branch_zero(emitter, a, done);
    abi::emit_load_from_address(emitter, b, a, OBJECT);
    branch_zero(emitter, b, next);
    abi::emit_load_from_address(emitter, c, a, SLOT);
    add(emitter, b, c);
    branch_compare(emitter, b, slot, false, next);
    for offset in [16, 24, 32, 40] {
        abi::emit_load_from_address(emitter, b, a, offset);
        abi::emit_store_to_address(emitter, b, new, offset);
    }
    abi::emit_return(emitter);
    emitter.label(next);
    abi::emit_load_from_address(emitter, a, a, 0);
    abi::emit_jump(emitter, walk);
    emitter.label(done);
    abi::emit_return(emitter);
}

/// Loads the uniform heap header word that precedes the payload `base` points at.
pub(super) fn load_header(emitter: &mut Emitter, dest: &str, base: &str) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("ldr {dest}, [{base}, #-8]")), // header sits before the payload
        Arch::X86_64 => emitter.instruction(&format!("mov {dest}, QWORD PTR [{base} - 8]")), // header sits before the payload
    }
}

/// Adds a register or immediate operand to `dest`.
pub(super) fn add(emitter: &mut Emitter, dest: &str, operand: &str) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("add {dest}, {dest}, {operand}")), // advance the address or count
        Arch::X86_64 => emitter.instruction(&format!("add {dest}, {operand}")), // advance the address or count
    }
}

/// Emits `__rt_reference_sources_resolve(cell) -> cell`.
///
/// Makes a typed cell's own metadata agree with the properties that still hold it: the first
/// live source's type, a converting multi-source check when they differ, or none at all.
fn emit_resolve(emitter: &mut Emitter) {
    const CELL: usize = 8;
    const NODE: usize = 16;
    const HEAD: usize = 24;
    const DIFFER: usize = 32;
    let done = "__rt_reference_sources_resolve_done";
    let walk = "__rt_reference_sources_resolve_walk";
    let dead = "__rt_reference_sources_resolve_dead";
    let later = "__rt_reference_sources_resolve_later";
    let differ = "__rt_reference_sources_resolve_differ";
    let next = "__rt_reference_sources_resolve_next";
    let none = "__rt_reference_sources_resolve_none";
    let publish = "__rt_reference_sources_resolve_publish";
    let (a, b, c) = scratch(emitter);
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_reference_sources_resolve");
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 0), CELL);
    abi::load_at_offset(emitter, b, CELL);
    load_header(emitter, a, b);
    branch_untyped(emitter, a, done);
    branch_not_boxed(emitter, a, done);
    abi::emit_load_from_address(emitter, a, b, PROPERTY_REFERENCE_SOURCES);
    branch_zero(emitter, a, done);
    abi::store_at_offset(emitter, a, NODE);
    abi::emit_load_int_immediate(emitter, a, 0);
    abi::store_at_offset(emitter, a, HEAD);
    abi::store_at_offset(emitter, a, DIFFER);

    emitter.label(walk);
    abi::load_at_offset(emitter, a, NODE);
    branch_zero(emitter, a, publish);
    abi::emit_load_from_address(emitter, result, a, OBJECT);
    branch_zero(emitter, result, next);
    abi::emit_call_label(emitter, "__rt_gc_candidate_live");
    branch_zero(emitter, result, dead);
    abi::load_at_offset(emitter, b, NODE);
    abi::emit_load_from_address(emitter, a, b, OBJECT);
    load_header(emitter, c, a);
    match target.arch {
        Arch::AArch64 => emitter.instruction("and x11, x11, #0xff"),            // isolate the heap kind
        Arch::X86_64 => emitter.instruction("and r10, 0xff"),                   // isolate the heap kind
    }
    // Objects and throwables declare properties; anything else reused the block.
    let kind_ok = "__rt_reference_sources_resolve_object";
    branch_compare(emitter, c, &immediate(emitter, i64::from(OBJECT_HEAP_KIND)), true, kind_ok);
    branch_compare(emitter, c, &immediate(emitter, 6), false, dead);
    emitter.label(kind_ok);
    abi::emit_load_from_address(emitter, c, b, SLOT);
    add(emitter, a, c);
    abi::emit_load_from_address(emitter, c, a, 0);
    abi::load_at_offset(emitter, a, CELL);
    branch_compare(emitter, c, a, false, dead);
    abi::load_at_offset(emitter, a, HEAD);
    branch_zero(emitter, a, "__rt_reference_sources_resolve_first");
    abi::emit_jump(emitter, later);
    emitter.label("__rt_reference_sources_resolve_first");
    abi::store_at_offset(emitter, b, HEAD);
    abi::emit_jump(emitter, next);
    emitter.label(later);
    for offset in [16, 32, 40] {
        abi::load_at_offset(emitter, a, HEAD);
        abi::emit_load_from_address(emitter, c, a, offset);
        abi::emit_load_from_address(emitter, a, b, offset);
        branch_compare(emitter, a, c, false, differ);
    }
    abi::emit_jump(emitter, next);
    emitter.label(differ);
    abi::emit_load_int_immediate(emitter, a, 1);
    abi::store_at_offset(emitter, a, DIFFER);
    abi::emit_jump(emitter, next);
    emitter.label(dead);
    abi::load_at_offset(emitter, a, NODE);
    abi::emit_store_zero_to_address(emitter, a, OBJECT);
    emitter.label(next);
    abi::load_at_offset(emitter, a, NODE);
    abi::emit_load_from_address(emitter, a, a, 0);
    abi::store_at_offset(emitter, a, NODE);
    abi::emit_jump(emitter, walk);

    emitter.label(publish);
    abi::load_at_offset(emitter, a, HEAD);
    branch_zero(emitter, a, none);
    abi::load_at_offset(emitter, b, CELL);
    for offset in [16, 24, 32, 40] {
        abi::emit_load_from_address(emitter, c, a, offset);
        abi::emit_store_to_address(emitter, c, b, offset);
    }
    abi::load_at_offset(emitter, a, DIFFER);
    branch_zero(emitter, a, done);
    abi::emit_load_int_immediate(emitter, a, i64::from(PROPERTY_REF_TYPE_UNION));
    abi::emit_store_to_address(emitter, a, b, 32);
    abi::emit_local_symbol_address(emitter, a, "__rt_reference_multi_coercer");
    abi::emit_store_to_address(emitter, a, b, 40);
    abi::emit_store_reg_to_symbol(emitter, b, "_reference_multi_cell", 0);
    abi::emit_jump(emitter, done);
    emitter.label(none);
    abi::load_at_offset(emitter, b, CELL);
    abi::emit_store_zero_to_address(emitter, b, 32);
    emitter.label(done);
    abi::load_at_offset(emitter, result, CELL);
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Emits `__rt_reference_sources_release(cell)`, which frees a dying cell's source nodes.
///
/// The cell pointer stays in the integer result register for the caller's payload release.
fn emit_release_list(emitter: &mut Emitter) {
    const CELL: usize = 8;
    const NODE: usize = 16;
    let done = "__rt_reference_sources_release_done";
    let walk = "__rt_reference_sources_release_walk";
    let (a, b, _) = scratch(emitter);
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_reference_sources_release");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, result, CELL);
    load_header(emitter, a, result);
    // Only managed cells with the typed layout have the list word.
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("and x10, x9, #0xff"),             // isolate the heap kind
        Arch::X86_64 => {
            emitter.instruction("mov r9, r8");                                  // keep the whole header
            emitter.instruction("and r9, 0xff");                                // isolate the heap kind
        }
    }
    branch_compare(emitter, b, &immediate(emitter, i64::from(REFERENCE_CELL_HEAP_KIND)), false, done);
    branch_untyped(emitter, a, done);
    abi::load_at_offset(emitter, b, CELL);
    abi::emit_load_from_address(emitter, a, b, PROPERTY_REFERENCE_SOURCES);
    abi::emit_store_zero_to_address(emitter, b, PROPERTY_REFERENCE_SOURCES);
    emitter.label(walk);
    branch_zero(emitter, a, done);
    abi::emit_load_from_address(emitter, b, a, 0);
    abi::store_at_offset(emitter, b, NODE);
    abi::emit_reg_move(emitter, result, a);
    abi::emit_call_label(emitter, "__rt_heap_free");
    abi::load_at_offset(emitter, a, NODE);
    abi::emit_jump(emitter, walk);
    emitter.label(done);
    abi::load_at_offset(emitter, result, CELL);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Emits `__rt_reference_multi_coercer(context, original) -> owned box`.
///
/// Runs every live source's converter on the written value. A value one source keeps as is and
/// another converts, or two differing conversions, raise PHP's inconsistent-conversion
/// `TypeError`; a value a source refuses raises that source's own error.
fn emit_multi_coercer(emitter: &mut Emitter) {
    const CONTEXT: usize = 8;
    const ORIGINAL: usize = 16;
    const NODE: usize = 24;
    const FIRST: usize = 32;
    const HEAD: usize = 40;
    /// Two words, caller flags then the contained Throwable.
    const LOCAL: usize = 56;
    const CANDIDATE: usize = 64;
    const STATUS: usize = 72;
    const NAME: usize = 96;
    const TEXT: usize = 112;
    const TEXT_LEN: usize = 120;
    const FRAME: usize = 144;
    let walk = "__rt_reference_multi_coercer_walk";
    let next = "__rt_reference_multi_coercer_next";
    let accepted = "__rt_reference_multi_coercer_accepted";
    let same = "__rt_reference_multi_coercer_same";
    let failed = "__rt_reference_multi_coercer_failed";
    let discard = "__rt_reference_multi_coercer_discard";
    let rethrow = "__rt_reference_multi_coercer_rethrow";
    let conflict = "__rt_reference_multi_coercer_conflict";
    let finish = "__rt_reference_multi_coercer_finish";
    let (a, b, c) = scratch(emitter);
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    let arg = |index| abi::int_arg_reg_name(target, index);
    let unbox_low = match target.arch { Arch::AArch64 => "x1", Arch::X86_64 => "rdi" };
    emitter.blank();
    emitter.label_global("__rt_reference_multi_coercer");
    abi::emit_frame_prologue(emitter, FRAME);
    abi::store_at_offset(emitter, arg(0), CONTEXT);
    abi::store_at_offset(emitter, arg(1), ORIGINAL);
    abi::emit_load_from_address(emitter, a, arg(0), 0);
    abi::store_at_offset(emitter, a, LOCAL);
    abi::emit_load_int_immediate(emitter, a, 0);
    abi::store_at_offset(emitter, a, LOCAL - 8);
    abi::store_at_offset(emitter, a, FIRST);
    abi::store_at_offset(emitter, a, HEAD);
    abi::emit_load_symbol_to_reg(emitter, b, "_reference_multi_cell", 0);
    abi::emit_load_from_address(emitter, a, b, PROPERTY_REFERENCE_SOURCES);
    abi::store_at_offset(emitter, a, NODE);

    emitter.label(walk);
    abi::load_at_offset(emitter, a, NODE);
    branch_zero(emitter, a, finish);
    abi::emit_load_from_address(emitter, b, a, OBJECT);
    branch_zero(emitter, b, next);
    abi::emit_load_from_address(emitter, b, a, 40);
    let mixed = "__rt_reference_multi_coercer_mixed";
    let convert = "__rt_reference_multi_coercer_convert";
    branch_compare(emitter, b, &immediate(emitter, 0), false, convert);
    abi::emit_load_from_address(emitter, b, a, 32);
    branch_compare(emitter, b, &immediate(emitter, i64::from(PROPERTY_REF_TYPE_MIXED)), true, mixed);
    abi::emit_jump(emitter, next);
    // -- a `mixed` source takes the value unchanged --
    emitter.label(mixed);
    abi::load_at_offset(emitter, result, ORIGINAL);
    abi::emit_call_label(emitter, "__rt_incref");
    abi::load_at_offset(emitter, a, ORIGINAL);
    abi::store_at_offset(emitter, a, CANDIDATE);
    abi::emit_jump(emitter, accepted);
    emitter.label(convert);
    abi::emit_load_int_immediate(emitter, b, 0);
    abi::store_at_offset(emitter, b, CANDIDATE);
    abi::emit_frame_slot_address(emitter, arg(0), LOCAL);
    abi::load_at_offset(emitter, arg(1), NODE);
    add(emitter, arg(1), &immediate(emitter, 40));
    abi::load_at_offset(emitter, arg(2), ORIGINAL);
    abi::emit_frame_slot_address(emitter, arg(3), CANDIDATE);
    abi::emit_call_label(emitter, "__rt_reference_validation_coerce");
    abi::store_at_offset(emitter, result, STATUS);
    branch_zero(emitter, result, accepted);
    abi::emit_jump(emitter, failed);

    emitter.label(accepted);
    abi::load_at_offset(emitter, a, FIRST);
    branch_compare(emitter, a, &immediate(emitter, 0), false, same);
    abi::load_at_offset(emitter, a, CANDIDATE);
    abi::store_at_offset(emitter, a, FIRST);
    abi::load_at_offset(emitter, a, NODE);
    abi::store_at_offset(emitter, a, HEAD);
    abi::emit_jump(emitter, next);
    emitter.label(same);
    // -- two identical floats agree, NAN included, though PHP's `===` rejects NAN --
    let compare = "__rt_reference_multi_coercer_compare";
    let agreed = "__rt_reference_multi_coercer_agreed";
    let float_tag = immediate(emitter, 2);
    for offset in [FIRST, CANDIDATE] {
        abi::load_at_offset(emitter, a, offset);
        abi::emit_load_from_address(emitter, c, a, 0);
        branch_compare(emitter, c, &float_tag, false, compare);
    }
    abi::load_at_offset(emitter, a, FIRST);
    abi::emit_load_from_address(emitter, a, a, 8);
    abi::load_at_offset(emitter, b, CANDIDATE);
    abi::emit_load_from_address(emitter, b, b, 8);
    branch_compare(emitter, a, b, false, compare);
    abi::emit_load_int_immediate(emitter, result, 1);
    abi::emit_jump(emitter, agreed);
    emitter.label(compare);
    abi::load_at_offset(emitter, arg(0), FIRST);
    abi::load_at_offset(emitter, arg(1), CANDIDATE);
    abi::emit_call_label(emitter, "__rt_mixed_strict_eq");
    emitter.label(agreed);
    abi::store_at_offset(emitter, result, STATUS);
    abi::load_at_offset(emitter, result, CANDIDATE);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::load_at_offset(emitter, a, STATUS);
    branch_zero(emitter, a, conflict);
    emitter.label(next);
    abi::load_at_offset(emitter, a, NODE);
    abi::emit_load_from_address(emitter, a, a, 0);
    abi::store_at_offset(emitter, a, NODE);
    abi::emit_jump(emitter, walk);

    // -- a refusal after a source kept the value unchanged is a conflict in weak mode --
    emitter.label(failed);
    abi::load_at_offset(emitter, a, FIRST);
    branch_zero(emitter, a, rethrow);
    abi::load_at_offset(emitter, a, LOCAL);
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction("tbnz x9, #0, __rt_reference_multi_coercer_rethrow"); // strict files report the refusing property
        }
        Arch::X86_64 => {
            emitter.instruction("test r8, 1");                                  // is the assigning file strict?
            emitter.instruction(&format!("jnz {rethrow}"));                     // strict files report the refusing property
        }
    }
    abi::load_at_offset(emitter, result, ORIGINAL);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    branch_compare(emitter, result, &immediate(emitter, 4), true, rethrow);
    for tag in [5, 6, 8, 9, 10] {
        branch_compare(emitter, result, &immediate(emitter, tag), true, rethrow);
    }
    abi::load_at_offset(emitter, arg(0), FIRST);
    abi::load_at_offset(emitter, arg(1), ORIGINAL);
    abi::emit_call_label(emitter, "__rt_mixed_strict_eq");
    branch_zero(emitter, result, rethrow);
    emitter.label(discard);
    abi::load_at_offset(emitter, result, LOCAL - 8);
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::emit_jump(emitter, conflict);

    emitter.label(rethrow);
    abi::load_at_offset(emitter, result, FIRST);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::load_at_offset(emitter, result, LOCAL - 8);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_jump(emitter, "__rt_throw_current");

    // -- "Cannot assign <type> to reference held by property A and property B, ..." --
    emitter.label(conflict);
    abi::load_at_offset(emitter, result, FIRST);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    let (left, left_len, right, right_len) = match target.arch {
        Arch::AArch64 => ("x1", "x2", "x3", "x4"),
        Arch::X86_64 => ("rax", "rdx", "rdi", "rsi"),
    };
    abi::load_at_offset(emitter, b, HEAD);
    abi::emit_load_from_address(emitter, left, b, 16);
    abi::emit_load_from_address(emitter, left_len, b, 24);
    abi::emit_symbol_address(emitter, right, "_reference_source_and");
    abi::emit_load_int_immediate(emitter, right_len, REFERENCE_SOURCE_AND.len() as i64);
    emit_concat_to_text(emitter, TEXT, TEXT_LEN);
    abi::load_at_offset(emitter, left, TEXT);
    abi::load_at_offset(emitter, left_len, TEXT_LEN);
    abi::load_at_offset(emitter, b, NODE);
    abi::emit_load_from_address(emitter, right, b, 16);
    add(emitter, right, &immediate(emitter, SUFFIX_LEAD));
    abi::emit_load_from_address(emitter, right_len, b, 24);
    match target.arch {
        Arch::AArch64 => emitter.instruction(&format!("sub x4, x4, #{SUFFIX_LEAD}")), // drop the second property's lead-in
        Arch::X86_64 => emitter.instruction(&format!("sub rsi, {SUFFIX_LEAD}")), // drop the second property's lead-in
    }
    emit_concat_to_text(emitter, TEXT, TEXT_LEN);
    abi::load_at_offset(emitter, left, TEXT);
    abi::load_at_offset(emitter, left_len, TEXT_LEN);
    abi::emit_symbol_address(emitter, right, "_reference_source_conflict");
    abi::emit_load_int_immediate(emitter, right_len, REFERENCE_SOURCE_CONFLICT.len() as i64);
    emit_concat_to_text(emitter, TEXT, TEXT_LEN);
    // -- name the written value as PHP does --
    abi::load_at_offset(emitter, result, ORIGINAL);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    abi::store_at_offset(emitter, unbox_low, STATUS);
    let named = "__rt_reference_multi_coercer_named";
    for (tag, label, symbol, len) in [
        (0, "__rt_reference_multi_coercer_int", "_unser_type_int", 3),
        (1, "__rt_reference_multi_coercer_string", "_unser_type_string", 6),
        (2, "__rt_reference_multi_coercer_float", "_unser_type_float", 5),
    ] {
        branch_compare(emitter, result, &immediate(emitter, tag), false, label);
        emit_name(emitter, symbol, len, NAME, named);
        emitter.label(label);
    }
    branch_compare(emitter, result, &immediate(emitter, 3), false, "__rt_reference_multi_coercer_object");
    abi::load_at_offset(emitter, a, STATUS);
    branch_zero(emitter, a, "__rt_reference_multi_coercer_false");
    emit_name(emitter, "_unser_type_true", 4, NAME, named);
    emitter.label("__rt_reference_multi_coercer_false");
    emit_name(emitter, "_unser_type_false", 5, NAME, named);
    // Only a stringable object converts, and PHP names it by its class.
    emitter.label("__rt_reference_multi_coercer_object");
    abi::load_at_offset(emitter, a, STATUS);
    abi::emit_load_from_address(emitter, a, a, 0);
    match target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x11", "_class_name_entries");
            emitter.instruction("add x11, x11, x9, lsl #4");                    // select the {name, length} row
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r10", "_class_name_entries");
            emitter.instruction("shl r8, 4");                                   // one {name, length} row per id
            emitter.instruction("add r10, r8");                                 // select it
        }
    }
    abi::emit_load_from_address(emitter, a, c, 0);
    abi::store_at_offset(emitter, a, NAME);
    abi::emit_load_from_address(emitter, a, c, 8);
    abi::store_at_offset(emitter, a, NAME - 8);
    emitter.label(named);
    abi::emit_symbol_address(emitter, arg(0), "_unser_property_assign_prefix");
    abi::emit_load_int_immediate(emitter, arg(1), 14);
    abi::emit_frame_slot_address(emitter, arg(2), NAME);
    abi::load_at_offset(emitter, arg(3), TEXT);
    abi::load_at_offset(emitter, arg(4), TEXT_LEN);
    abi::emit_call_label(emitter, "__rt_spl_throw_offset_type");

    emitter.label(finish);
    abi::load_at_offset(emitter, result, FIRST);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Emits `__rt_reference_widen_suffix(node, row) -> string`: the text after the value's type in
/// `Reference with value of type int held by property A is not compatible with property B`.
///
/// `node` is the cell's first type source and `row` the `unserialize()` diagnostic row of the
/// property being bound. The result is in the concat registers.
fn emit_widen_suffix(emitter: &mut Emitter) {
    const NODE: usize = 8;
    const ROW: usize = 16;
    const TEXT: usize = 24;
    const TEXT_LEN: usize = 32;
    let (a, b, _) = scratch(emitter);
    let target = emitter.target;
    let (left, left_len, right, right_len) = match target.arch {
        Arch::AArch64 => ("x1", "x2", "x3", "x4"),
        Arch::X86_64 => ("rax", "rdx", "rdi", "rsi"),
    };
    emitter.blank();
    emitter.label_global("__rt_reference_widen_suffix");
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 0), NODE);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 1), ROW);
    // -- " held by property " followed by the first source's name and type --
    abi::emit_symbol_address(emitter, left, "_reference_widen_held");
    abi::emit_load_int_immediate(emitter, left_len, REFERENCE_WIDEN_HELD.len() as i64);
    abi::load_at_offset(emitter, b, NODE);
    abi::emit_load_from_address(emitter, right, b, 16);
    add(emitter, right, &immediate(emitter, SUFFIX_LEAD));
    abi::emit_load_from_address(emitter, right_len, b, 24);
    subtract(emitter, right_len, SUFFIX_LEAD);
    emit_concat_to_text(emitter, TEXT, TEXT_LEN);
    abi::load_at_offset(emitter, left, TEXT);
    abi::load_at_offset(emitter, left_len, TEXT_LEN);
    abi::emit_symbol_address(emitter, right, "_reference_widen_against");
    abi::emit_load_int_immediate(emitter, right_len, REFERENCE_WIDEN_AGAINST.len() as i64);
    emit_concat_to_text(emitter, TEXT, TEXT_LEN);
    // -- then the property being bound --
    abi::load_at_offset(emitter, left, TEXT);
    abi::load_at_offset(emitter, left_len, TEXT_LEN);
    abi::load_at_offset(emitter, a, ROW);
    abi::emit_load_from_address(emitter, right, a, 0);
    add(emitter, right, &immediate(emitter, UNSER_SUFFIX_LEAD));
    abi::emit_load_from_address(emitter, right_len, a, 8);
    subtract(emitter, right_len, UNSER_SUFFIX_LEAD);
    abi::emit_call_label(emitter, "__rt_concat");
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Subtracts an immediate from `dest`.
fn subtract(emitter: &mut Emitter, dest: &str, value: i64) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("sub {dest}, {dest}, #{value}")), // shorten the text
        Arch::X86_64 => emitter.instruction(&format!("sub {dest}, {value}")),   // shorten the text
    }
}

/// Concatenates the two strings in the concat registers and keeps the result in the frame.
fn emit_concat_to_text(emitter: &mut Emitter, text: usize, length: usize) {
    abi::emit_call_label(emitter, "__rt_concat");
    let (pointer, len) = match emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rax", "rdx"),
    };
    abi::store_at_offset(emitter, pointer, text);
    abi::store_at_offset(emitter, len, length);
}

/// Publishes a `{name, length}` row in the frame and continues at `named`.
fn emit_name(emitter: &mut Emitter, symbol: &str, len: i64, row: usize, named: &str) {
    let (a, _, _) = scratch(emitter);
    abi::emit_symbol_address(emitter, a, symbol);
    abi::store_at_offset(emitter, a, row);
    abi::emit_load_int_immediate(emitter, a, len);
    abi::store_at_offset(emitter, a, row - 8);
    abi::emit_jump(emitter, named);
}
