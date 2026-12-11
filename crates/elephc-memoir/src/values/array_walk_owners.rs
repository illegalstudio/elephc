//! Purpose:
//! Stages the physical owners used by boxed array-walk callbacks.
//!
//! Called from:
//! - The compiler runtime traverses entries and chooses whether to recurse or invoke.
//!
//! Key details:
//! - The outer owner protects the source while callback aliases may trigger COW.
//! - An entry publishes its cloned cell before releasing the displaced owner.
//! - Raw and boxed callback vectors occupy the same rooted caller slot in turn.

use super::mixed_boxing;
use crate::{abi, Arch, Emitter, FrameOffset, ValueTag, ARRAY_VALUE_TAGS};
use crate::callables::argument_storage::{self, CallbackOwners};
use crate::reference_cells::invoker_marker::INVOKER_ARG_REF_CELL_TAG;

/// Retains and publishes the walk's independently held source cell.
pub fn emit_acquire_source(emitter: &mut impl Emitter, borrowed: FrameOffset, owned: FrameOffset) {
    let result = emitter.int_result_reg();
    emitter.load_at_offset(result, borrowed.bytes());
    emitter.emit_call_label("__rt_incref");
    emitter.store_at_offset(result, owned.bytes());
}

/// Frame offsets for one selected entry's transfer.
pub struct EntrySlots {
    /// Address of the existing entry's cell pointer.
    pub address: FrameOffset,
    /// Previous independently owned cell awaiting release.
    pub displaced: FrameOffset,
    /// New cell borrowed from the published entry.
    pub current: FrameOffset,
}

impl EntrySlots {
    /// Publishes an independent entry cell before releasing the previous owner.
    pub fn emit_clone_and_replace(&self, emitter: &mut impl Emitter) {
        let result = emitter.int_result_reg();
        let scratch = visit_scratch(emitter);
        emitter.load_at_offset(scratch, self.address.bytes());
        emit_load_visit_word(emitter, result, scratch, 0);
        emitter.store_at_offset(result, self.displaced.bytes());
        emitter.emit_call_label("__rt_mixed_clone");
        emitter.store_at_offset(result, self.current.bytes());
        emitter.load_at_offset(scratch, self.address.bytes());
        emit_store_visit_word(emitter, scratch, 0, result);
        emitter.load_at_offset(result, self.displaced.bytes());
        emitter.emit_call_label("__rt_decref_mixed");
    }

    /// Skips recursive traversal when the published cell holds a non-array value.
    pub fn emit_branch_unless_array(&self, emitter: &mut impl Emitter, otherwise: &str) {
        let result = emitter.int_result_reg();
        let scratch = visit_scratch(emitter);
        emitter.load_at_offset(result, self.current.bytes());
        emit_load_visit_word(emitter, scratch, result, 0);
        let first = ARRAY_VALUE_TAGS.first();
        let max = ARRAY_VALUE_TAGS.normalized_max();
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction(&format!("sub {scratch}, {scratch}, #{first}")); // normalize the first array tag to zero
                emitter.instruction(&format!("cmp {scratch}, #{max}"));         // test both canonical array representations
                emitter.instruction(&format!("b.hi {otherwise}"));              // any other tag invokes the callback directly
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("sub {scratch}, {first}"));        // normalize the first array tag to zero
                emitter.instruction(&format!("cmp {scratch}, {max}"));          // test both canonical array representations
                emitter.instruction(&format!("ja {otherwise}"));                // any other tag invokes the callback directly
            }
        }
    }
}

/// Callback data staged in the visitor frame while the caller owns its argument vector.
pub struct VisitorArguments {
    /// Frame slot containing the address of the outer owner record.
    pub owner_record: FrameOffset,
    /// Frame slot containing the borrowed entry address.
    pub entry: FrameOffset,
    /// Frame slots containing the visited key's two native words.
    pub key: [FrameOffset; 2],
}

impl VisitorArguments {
    /// Builds the owned value-reference and key arguments under the outer unwind record.
    pub fn emit_prepare(&self, emitter: &mut impl Emitter) {
        let result = abi::int_result_reg(emitter);
        let arg0 = abi::int_arg_reg_name(emitter, 0);
        abi::emit_load_int_immediate(emitter, arg0, 2);
        argument_storage::emit_allocate_mixed_array(emitter);
        self.emit_store_owner(emitter, result);

        crate::emit_load_value_tag(emitter, result, INVOKER_ARG_REF_CELL_TAG);
        abi::load_at_offset(emitter, mixed_boxing::payload_registers(emitter).low, self.entry.bytes());
        crate::emit_load_value_tag(
            emitter,
            mixed_boxing::payload_registers(emitter).high,
            ValueTag::MIXED,
        );
        mixed_boxing::emit_prepared(emitter);
        self.emit_store_element(emitter, result, 0);

        abi::load_at_offset(emitter, mixed_boxing::payload_registers(emitter).low, self.key[0].bytes());
        abi::load_at_offset(emitter, mixed_boxing::payload_registers(emitter).high, self.key[1].bytes());
        emitter.instruction(if emitter.arch() == Arch::AArch64 { "cmp x2, #0" } else { "cmp rsi, 0" }); // a negative length identifies an integer key
        crate::emit_select_value_tag(
            emitter,
            result,
            abi::secondary_scratch_reg(emitter),
            ValueTag::STRING,
            ValueTag::INT,
            "ge",
            "ge",
        );
        crate::emit_compare_value_tag(emitter, result, ValueTag::STRING);
        emitter.instruction(if emitter.arch() == Arch::AArch64 {
            "b.eq __rt_array_walk_boxed_string_key"
        } else {
            "je __rt_array_walk_boxed_string_key"
        });                                                                     // string keys preserve the original length
        abi::emit_load_int_immediate(emitter, mixed_boxing::payload_registers(emitter).high, 0);
        emitter.label("__rt_array_walk_boxed_string_key");
        mixed_boxing::emit_prepared(emitter);
        self.emit_store_element(emitter, result, 1);
        self.emit_load_owner(emitter, result);
        argument_storage::emit_box_owned_container(emitter, result, result, ValueTag::INDEXED_ARRAY, |emitter| {
            abi::emit_call_label(emitter, "__rt_decref_any");
        });
        self.emit_store_owner(emitter, result);
    }

    /// Publishes the current raw or boxed argument vector before further calls.
    fn emit_store_owner(&self, emitter: &mut impl Emitter, value: &str) {
        let slot = visit_scratch(emitter);
        emitter.load_at_offset(slot, self.owner_record.bytes());
        emit_store_visit_word(emitter, slot, CallbackOwners::ARGUMENTS, value);
    }

    /// Loads the argument vector through the outer activation's root.
    fn emit_load_owner(&self, emitter: &mut impl Emitter, destination: &str) {
        let slot = visit_scratch(emitter);
        emitter.load_at_offset(slot, self.owner_record.bytes());
        emit_load_visit_word(emitter, destination, slot, CallbackOwners::ARGUMENTS);
    }

    /// Transfers a newly boxed operand to its owned array slot.
    fn emit_store_element(&self, emitter: &mut impl Emitter, cell: &str, index: usize) {
        let array = visit_scratch(emitter);
        self.emit_load_owner(emitter, array);
        CallbackOwners::emit_store_element(emitter, array, cell, index);
    }
}

/// Returns the native scratch register reserved by the visitor layout.
fn visit_scratch(emitter: &impl Emitter) -> &'static str {
    match emitter.arch() {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    }
}

/// Loads one word using the visitor's native address form.
pub fn emit_load_visit_word(emitter: &mut impl Emitter, destination: &str, address: &str, offset: usize) {
    let instruction = match emitter.arch() {
        Arch::AArch64 => format!("ldr {destination}, [{address}, #{offset}]"),
        Arch::X86_64 => format!("mov {destination}, QWORD PTR [{address} + {offset}]"),
    };
    emitter.instruction(&instruction);                                          // load the current owner or runtime tag
}

/// Publishes one owner using the visitor's native address form.
fn emit_store_visit_word(emitter: &mut impl Emitter, address: &str, offset: usize, source: &str) {
    let instruction = match emitter.arch() {
        Arch::AArch64 => format!("str {source}, [{address}, #{offset}]"),
        Arch::X86_64 => format!("mov QWORD PTR [{address} + {offset}], {source}"),
    };
    emitter.instruction(&instruction);                                          // publish the transferred owner before another operation can throw
}
