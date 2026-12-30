//! Purpose:
//! Retains Mixed reference storage and selects stable writable wrapper children.
//!
//! Called from:
//! - Compiler reference runtime and inline storage adapters.
//!
//! Key details:
//! - Promotion preserves native cell identity and the wrapper child owner.
//! - The host supplies the uninitialized sentinel and optional post-promotion type-source association.

use crate::{abi, Arch, Emitter};
use crate::owner_layout::InvokerSlotWords;

/// Retains an existing managed cell or gives a borrowed Mixed slot an owned wrapper-backed cell.
pub fn emit_retain_mixed(emitter: &mut impl Emitter) {
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_reference_cell_retain_mixed");
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_reference_cell_owner");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_reference_cell_retain_mixed_borrowed");
    abi::emit_call_label(emitter, "__rt_incref");
    abi::emit_jump(emitter, "__rt_reference_cell_retain_mixed_done");
    emitter.label("__rt_reference_cell_retain_mixed_borrowed");
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_reference_cell_promote_mixed");
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::emit_call_label(emitter, "__rt_incref");
    abi::store_at_offset(emitter, result, 16);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter, 0), 7);
    abi::emit_call_label(emitter, "__rt_reference_cell_new");
    abi::load_at_offset(emitter, scratch, 16);
    abi::emit_store_to_address(emitter, scratch, result, 0);
    emitter.label("__rt_reference_cell_retain_mixed_done");
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Selects the writable child slot of an existing reference without changing any owner counts.
pub fn follow_mixed_reference_slot(
    emitter: &mut impl Emitter, address: &str, value: &str, marker: &str, done: &str,
) {
    debug_assert!(address != value && address != marker && value != marker);
    abi::emit_load_from_address(emitter, value, address, 0);
    abi::emit_load_int_immediate(emitter, marker, emitter.uninitialized_property_sentinel());
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz {value}, {done}"));               // empty Mixed storage has no reference wrapper
            emitter.instruction(&format!("cmp {value}, {marker}"));             // preserve the low-word uninitialized marker
            emitter.instruction(&format!("b.eq {done}"));                       // never dereference the property sentinel
            emitter.instruction(&format!("ldr {marker}, [{value}]"));           // inspect the stored box without borrowing its child
            crate::emit_compare_value_tag(emitter, marker, crate::ValueTag::MIXED); // persistent references use the nested Mixed tag
            emitter.instruction(&format!("b.ne {done}"));                       // ordinary boxes remain directly writable
            emitter.instruction(&format!("ldr {marker}, [{value}, #16]"));      // inspect the persistent reference marker
            emitter.instruction(&format!("cmp {marker}, #1"));                  // ordinary nested boxes are values rather than aliases
            emitter.instruction(&format!("b.ne {done}"));                       // retain the original native address for ordinary values
            emitter.instruction(&format!("add {address}, {value}, #8"));        // publish assignments into the stable wrapper's child slot
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {value}, {value}"));             // empty Mixed storage has no reference wrapper
            emitter.instruction(&format!("jz {done}"));                         // preserve the native null storage address
            emitter.instruction(&format!("cmp {value}, {marker}"));             // preserve the low-word uninitialized marker
            emitter.instruction(&format!("je {done}"));                         // never dereference the property sentinel
            crate::emit_compare_value_tag(emitter, &format!("QWORD PTR [{value}]"), crate::ValueTag::MIXED); // persistent references use the nested Mixed tag
            emitter.instruction(&format!("jne {done}"));                        // ordinary boxes remain directly writable
            emitter.instruction(&format!("cmp QWORD PTR [{value} + 16], 1"));   // distinguish a PHP reference from an ordinary nested box
            emitter.instruction(&format!("jne {done}"));                        // retain the native address for an ordinary value
            emitter.instruction(&format!("lea {address}, [{value} + 8]"));      // publish assignments into the stable wrapper's child slot
        }
    }
    emitter.label(done);
}

/// Installs one persistent PHP wrapper while leaving the native cell's address and ownership intact.
pub fn emit_promote_mixed<E: Emitter>(emitter: &mut E, associate: Option<fn(&mut E)>) {
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_reference_cell_promote_mixed");
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, result, 8);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::store_at_offset(emitter, result, 16);
    abi::emit_load_int_immediate(emitter, scratch, emitter.uninitialized_property_sentinel());
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {result}, {scratch}"));           // do not allocate over an uninitialized property
            emitter.instruction("b.eq __rt_reference_cell_promote_mixed_done"); // leave the existing initialization guard authoritative
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {result}, {scratch}"));           // do not allocate over an uninitialized property
            emitter.instruction("je __rt_reference_cell_promote_mixed_done");   // leave the existing initialization guard authoritative
        }
    }
    abi::emit_call_label(emitter, "__rt_reference_is");
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_reference_cell_promote_mixed_done");
    match emitter.arch() {
        Arch::AArch64 => {
            abi::load_at_offset(emitter, "x1", 16);
            abi::emit_load_int_immediate(emitter, "x0", 7);
            abi::emit_load_int_immediate(emitter, "x2", 1);
        }
        Arch::X86_64 => {
            abi::load_at_offset(emitter, "rdi", 16);
            abi::emit_load_int_immediate(emitter, "rax", 7);
            abi::emit_load_int_immediate(emitter, "rsi", 1);
        }
    }
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    abi::load_at_offset(emitter, scratch, 8);
    abi::emit_store_to_address(emitter, result, scratch, 0);
    abi::load_at_offset(emitter, result, 16);
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_reference_cell_promote_mixed_done");
    abi::load_at_offset(emitter, result, 8);
    if let Some(associate) = associate {
        associate(emitter);
    }
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Transfers staged native payload words to a caller slot and exposes its previous low owner.
/// Each replacement operand names a slot in the caller's actual native frame.
pub fn emit_publish_staged_payload(
    emitter: &mut impl Emitter, destination: &str, scratch: &str,
    replacement_low: &str, replacement_high: Option<&str>,
) {
    let displaced = emitter.int_result_reg();
    emitter.emit_load_from_address(displaced, destination, InvokerSlotWords::WORD);
    let arm = emitter.arch() == Arch::AArch64;
    for (offset, source) in [
        (InvokerSlotWords::WORD, Some(replacement_low)),
        (InvokerSlotWords::HIGH, replacement_high),
    ] {
        if let Some(source) = source {
            emitter.instruction(&if arm { format!("ldr {scratch}, {source}") }
                else { format!("mov {scratch}, QWORD PTR {source}") });         // load the prepared replacement word
            emitter.emit_store_to_address(scratch, destination, offset);
        }
    }
}

/// Retires a displaced raw caller slot after the replacement has been published.
/// Boxed Mixed and tagged scalar slots are handled before this dispatch.
pub fn emit_retire_displaced_raw_payload(
    emitter: &mut impl Emitter, tag: &str, any: &str, callable: &str, done: &str,
) {
    let (equal, below, at_most) = match emitter.arch() {
        Arch::AArch64 => ("b.eq", "b.lo", "b.ls"),
        Arch::X86_64 => ("je", "jb", "jbe"),
    };
    crate::emit_compare_value_tag(emitter, tag, crate::ValueTag::STRING);
    emitter.instruction(&format!("{equal} {any}"));                             // strings own their low payload
    crate::emit_compare_value_tag(emitter, tag, crate::ValueTag::CALLABLE);
    emitter.instruction(&format!("{equal} {callable}"));                        // callable descriptors need their own release helper
    crate::emit_compare_value_tag(emitter, tag, crate::ValueTag::INDEXED_ARRAY);
    emitter.instruction(&format!("{below} {done}"));                            // scalar slots have no retained payload
    crate::emit_compare_value_tag(emitter, tag, crate::ValueTag::OBJECT);
    emitter.instruction(&format!("{at_most} {any}"));                           // arrays, hashes and objects own their low payload
    emitter.emit_jump(done);
    emitter.label(any);
    emitter.emit_call_label("__rt_decref_any");                                // retire the displaced heap payload
    emitter.emit_jump(done);
    emitter.label(callable);
    emitter.emit_call_label("__rt_callable_descriptor_release");             // retire a displaced callable descriptor
    emitter.emit_jump(done);
}

/// Replaces a persistent reference's child and retires the incoming and displaced owners in order.
pub fn emit_replace_persistent_owner(emitter: &mut impl Emitter, incoming: &str) {
    let result = emitter.int_result_reg();
    emitter.emit_call_label("__rt_reference_replace");
    emitter.emit_push_reg(result);
    emitter.instruction(&match emitter.arch() {
        Arch::AArch64 => format!("ldr {result}, {incoming}"),
        Arch::X86_64 => format!("mov {result}, QWORD PTR {incoming}"),
    });                                                                         // recover the incoming owner without disturbing the displaced child
    emitter.emit_call_label("__rt_decref_any");
    emitter.emit_pop_reg(result);
    emitter.emit_call_label("__rt_decref_any");
}

/// Publishes two already staged native payload words to the same caller slot.
pub fn emit_publish_payload_pair(emitter: &mut impl Emitter, destination: &str, low: &str, high: &str) {
    emitter.emit_store_to_address(low, destination, InvokerSlotWords::WORD);
    emitter.emit_store_to_address(high, destination, InvokerSlotWords::HIGH);
}

/// Detach the symbol before retiring a wrapper whose last release can run user code.
pub fn emit_detach_symbol(emitter: &mut impl Emitter, symbol: &str, done: &str) {
    let result = abi::int_result_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
    abi::emit_call_label(emitter, "__rt_reference_is");
    abi::emit_branch_if_int_result_zero(emitter, done);
    abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
    abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label(done);
}
