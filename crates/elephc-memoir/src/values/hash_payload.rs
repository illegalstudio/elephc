//! Purpose:
//! Acquires owned hash insertion payloads from staged value words.
//!
//! Called from:
//! - Hash rebuilding and spreading emitters after they select the payload's runtime tag.
//!
//! Key details:
//! - Words are staged in low, high and tag order.
//! - The caller selects the owner acquisition and may reload the staged words after a call.

use crate::{abi, Arch, Emitter};

pub use crate::incref::emit_retain_staged_pointer;

/// Encoding used by the source container's runtime payload tag.
#[derive(Clone, Copy)]
pub enum PayloadTagEncoding {
    /// Canonical hash/Mixed value tags.
    Value,
    /// Indexed-array element-layout tags.
    ArrayValue,
}

/// Routes one borrowed payload to its string, refcounted or scalar acquisition path.
pub fn emit_classify_for_copy(
    emitter: &mut impl Emitter,
    encoding: PayloadTagEncoding,
    tag: &str,
    scratch: &str,
    string: &str,
    refcounted: &str,
    scalar: &str,
    include_callable: bool,
) {
    match encoding {
        PayloadTagEncoding::Value => crate::emit_compare_value_tag(
            emitter,
            tag,
            crate::ValueTag::STRING,
        ),
        PayloadTagEncoding::ArrayValue => crate::emit_compare_array_value_type(
            emitter,
            tag,
            crate::ValueTag::STRING,
        ),
    }
    branch_equal(emitter, string);
    if include_callable {
        match encoding {
            PayloadTagEncoding::Value => crate::emit_compare_value_tag(
                emitter,
                tag,
                crate::ValueTag::CALLABLE,
            ),
            PayloadTagEncoding::ArrayValue => crate::emit_compare_array_value_type(
                emitter,
                tag,
                crate::ValueTag::CALLABLE,
            ),
        }
        branch_equal(emitter, refcounted);
    }
    match encoding {
        PayloadTagEncoding::Value => crate::emit_compare_value_tag_range(
            emitter,
            scratch,
            tag,
            crate::REFCOUNTED_VALUE_TAGS,
        ),
        PayloadTagEncoding::ArrayValue => crate::emit_compare_array_value_type_range(
            emitter,
            scratch,
            tag,
            crate::REFCOUNTED_VALUE_TAGS,
        ),
    }
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("b.ls {refcounted}"));                 // route the payload according to its tag range
            emitter.instruction(&format!("b {scalar}"));                        // route the payload according to its tag range
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("jbe {refcounted}"));                  // route the payload according to its tag range
            emitter.instruction(&format!("jmp {scalar}"));                      // route the payload according to its tag range
        }
    }
}

/// Emits the target branch selected by the immediately preceding equality comparison.
fn branch_equal(emitter: &mut impl Emitter, label: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("b.eq {label}")),         // select the matching payload acquisition path
        Arch::X86_64 => emitter.instruction(&format!("je {label}")),            // select the matching payload acquisition path
    }
}

/// Native slots for one hash value, including any reloaded copy.
#[derive(Clone, Copy)]
pub struct HashPayloadSlots {
    /// Offset of the low payload word, followed by high and tag at one-word strides.
    pub low: usize,
    /// Whether later calls require reloading the acquired payload from its slots.
    pub reload_later: bool,
}

impl HashPayloadSlots {
    /// Acquires a staged value for slicing or spreading before the caller chooses its key.
    /// Reference entries must be cloned before the generic pointer or scalar classification.
    pub fn emit_acquire_for_insert(self, emitter: &mut impl Emitter, prefix: &str) {
        let reference = format!("{prefix}_value_reference");
        let string = format!("{prefix}_value_str");
        let scalar = format!("{prefix}_value_scalar");
        let retain = format!("{prefix}_value_ref");
        let insert = format!("{prefix}_insert");
        self.emit_reload_tag(emitter);
        let (tag, scratch) = match emitter.arch() {
            Arch::AArch64 => ("x5", "x9"),
            Arch::X86_64 => ("r9", "r10"),
        };
        crate::emit_compare_array_value_type(emitter, tag, crate::ValueTag::REFERENCE_CELL);
        branch_equal(emitter, &reference);
        emit_classify_for_copy(
            emitter, PayloadTagEncoding::ArrayValue, tag, scratch, &string, &retain, &scalar, true,
        );
        emitter.label(&scalar);
        self.emit_reload(emitter);
        emitter.emit_jump(&insert);
        emitter.label(&reference);
        self.emit_clone_reference_for_insert(emitter);
        emitter.emit_jump(&insert);
        emitter.label(&string);
        self.emit_persist_string(emitter);
        emitter.emit_jump(&insert);
        emitter.label(&retain);
        self.emit_retain_pointer(emitter);
        emitter.label(&insert);
    }

    /// Loads the staged words for insertion.
    pub fn emit_reload(self, emitter: &mut impl Emitter) {
        let high = self.low + 8;
        let low = self.low;
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction(&format!("ldr x3, [sp, #{low}]"));          // reload the payload low word
                emitter.instruction(&format!("ldr x4, [sp, #{high}]"));         // reload the payload high word
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("mov rcx, QWORD PTR [rbp - {low}]")); // reload the payload low word
                emitter.instruction(&format!("mov r8, QWORD PTR [rbp - {high}]")); // reload the payload high word
            }
        }
        self.emit_reload_tag(emitter);
    }

    /// Persists a borrowed string pair for a new hash owner.
    pub fn emit_persist_string(self, emitter: &mut impl Emitter) {
        if emitter.arch() == Arch::AArch64 && !self.reload_later {
            crate::strings::str_persist::emit_persist_from_frame(emitter, self.low);
            emit_string_result_to_insert(emitter);
            self.emit_reload_tag(emitter);
            return;
        }
        emit_persist_staged_string(emitter, self.low, StringSlotStore::Separate);
        self.emit_reload(emitter);
    }

    /// Retains a borrowed pointer for insertion, clearing the unused high payload word.
    pub fn emit_retain_pointer(self, emitter: &mut impl Emitter) {
        let low = self.low;
        let high = low + 8;
        emit_retain_staged_pointer(emitter, low);
        match emitter.arch() {
            Arch::AArch64 => {
                if self.reload_later {
                    emitter.instruction(&format!("str xzr, [sp, #{high}]"));    // canonicalize the high word for later reload
                }
                emitter.instruction(&format!("ldr x3, [sp, #{low}]"));          // provide the retained child pointer
                emitter.instruction("mov x4, xzr");                             // send the canonical unused high word
            }
            Arch::X86_64 => {
                if self.reload_later {
                    emitter.instruction(&format!("mov QWORD PTR [rbp - {high}], 0")); // canonicalize the high word for later reload
                }
                emitter.instruction(&format!("mov rcx, QWORD PTR [rbp - {low}]")); // provide the retained child pointer
                emitter.instruction("xor r8d, r8d");                            // send the canonical unused high word
            }
        }
        self.emit_reload_tag(emitter);
    }

    /// Retains the staged low word and reloads all three original value words.
    pub fn emit_retain_preserving_words(self, emitter: &mut impl Emitter) {
        emit_retain_staged_pointer(emitter, self.low);
        self.emit_reload(emitter);
    }

    /// Clones a staged reference cell into the insert ABI and clears the unused high word.
    pub fn emit_clone_reference_for_insert(self, emitter: &mut impl Emitter) {
        emit_clone_staged_reference(emitter, self.low);
        if self.reload_later {
            // Key normalization clobbers the insert registers. Reload the clone, even if
            // the source cell was unaliased and the clone has a different address.
            crate::frame_owners::emit_store_runtime_slot(emitter, emitter.int_result_reg(), self.low);
        }
        let high = self.low + 8;
        match emitter.arch() {
            Arch::AArch64 => {
                if self.reload_later {
                    emitter.instruction(&format!("str xzr, [sp, #{high}]"));    // canonicalize the high word for later reload
                }
                emitter.instruction("mov x3, x0");                              // provide the acquired reference cell
                emitter.instruction("mov x4, xzr");                             // send the canonical unused high word
            }
            Arch::X86_64 => {
                if self.reload_later {
                    emitter.instruction(&format!("mov QWORD PTR [rbp - {high}], 0")); // canonicalize the high word for later reload
                }
                emitter.instruction("mov rcx, rax");                            // provide the acquired reference cell
                emitter.instruction("xor r8d, r8d");                            // send the canonical unused high word
            }
        }
        self.emit_reload_tag(emitter);
    }

    /// Reloads the runtime tag paired with the acquired payload.
    fn emit_reload_tag(self, emitter: &mut impl Emitter) {
        let tag = self.low + 16;
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction(&format!("ldr x5, [sp, #{tag}]"));          // preserve the runtime tag for insertion
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("mov r9, QWORD PTR [rbp - {tag}]")); // preserve the runtime tag for insertion
            }
        }
    }
}

/// Selects the native writeback used by the caller's string pair spill.
pub enum StringSlotStore {
    /// Writes each word independently.
    Separate,
    /// Writes both adjacent words in one AArch64 instruction.
    PairedOnAarch64,
}

/// Persists the borrowed string pair in the original low/length frame slots.
pub fn emit_persist_staged_string(emitter: &mut impl Emitter, low: usize, store: StringSlotStore) {
    crate::strings::str_persist::emit_persist_from_frame(emitter, low);
    emit_writeback_string(emitter, low, store);
}

/// Writes an independent string pair over its former borrowed frame words.
fn emit_writeback_string(emitter: &mut impl Emitter, low: usize, store: StringSlotStore) {
    let high = low + 8;
    match emitter.arch() {
        Arch::AArch64 => match store {
            StringSlotStore::Separate => {
                emitter.instruction(&format!("str x1, [sp, #{low}]"));          // replace the borrowed pointer with its owner
                emitter.instruction(&format!("str x2, [sp, #{high}]"));         // preserve the acquired length in the paired slot
            }
            StringSlotStore::PairedOnAarch64 => {
                emitter.instruction(&format!("stp x1, x2, [sp, #{low}]"));      // publish the owned pair together
            }
        },
        Arch::X86_64 => {
            emitter.instruction(&format!("mov QWORD PTR [rbp - {low}], rax"));  // replace the borrowed pointer with its owner
            emitter.instruction(&format!("mov QWORD PTR [rbp - {high}], rdx")); // preserve the acquired length in the paired slot
        }
    }
}

/// Clones the staged reference, leaving the acquired cell in the result register.
fn emit_clone_staged_reference(emitter: &mut impl Emitter, low: usize) {
    crate::incref::load_staged_pointer(emitter, low);
    let result = emitter.int_result_reg();
    crate::reference_cells::emit_clone_owner(emitter, result);
}

/// Duplicates a staged value for an independent hash while preserving PHP reference sets.
pub fn emit_acquire_staged_reference_aware_value(
    emitter: &mut impl Emitter, low: usize, prefix: &str, ready: &str,
) {
    use crate::{ValueTag, REFCOUNTED_VALUE_TAGS, emit_compare_value_tag};

    let arm = emitter.arch() == Arch::AArch64;
    let tag = if arm { "x9" } else { "r10" };
    let tag_offset = low + 16;
    if arm {
        emitter.emit_load_temporary_stack_slot(tag, tag_offset);
    } else {
        emitter.load_at_offset(tag, tag_offset);
    }

    let string = format!("{prefix}_string");
    let retained = format!("{prefix}_value_ref");
    let reference = format!("{prefix}_reference_cell");
    emit_compare_value_tag(emitter, tag, ValueTag::STRING);
    branch_equal(emitter, &string);
    emit_compare_value_tag(emitter, tag, REFCOUNTED_VALUE_TAGS.first());
    if arm {
        emitter.instruction(&format!("b.lt {ready}"));                          // copy inline values as-is
    } else {
        emitter.instruction(&format!("jl {ready}"));                            // copy inline values as-is
    }
    emit_compare_value_tag(emitter, tag, ValueTag::CALLABLE);
    branch_equal(emitter, &retained);
    emit_compare_value_tag(emitter, tag, ValueTag::REFERENCE_CELL);
    branch_equal(emitter, &reference);
    emit_compare_value_tag(emitter, tag, REFCOUNTED_VALUE_TAGS.last());
    if arm {
        emitter.instruction(&format!("b.gt {ready}"));                          // other scalar tags have no child owner
    } else {
        emitter.instruction(&format!("jg {ready}"));                            // other scalar tags have no child owner
    }

    emitter.label(&retained);
    emit_retain_staged_pointer(emitter, low);
    emitter.emit_jump(ready);
    emitter.label(&reference);
    emit_clone_staged_reference(emitter, low);
    let result = emitter.int_result_reg();
    if arm {
        emitter.emit_store_to_sp(result, low);
    } else {
        emitter.store_at_offset(result, low);
    }
    emitter.emit_jump(ready);

    emitter.label(&string);
    emit_persist_staged_string(emitter, low, StringSlotStore::Separate);
}

/// Persists a staged string and passes it directly to the hash insert ABI.
pub fn emit_persist_staged_string_for_insert(emitter: &mut impl Emitter, low: usize) {
    crate::strings::str_persist::emit_persist_from_frame(emitter, low);
    emit_string_result_to_insert(emitter);
    HashPayloadSlots { low, reload_later: false }.emit_reload_tag(emitter);
}

/// Persists an indexed string whose pointer is staged and length is still in its entry.
pub fn emit_persist_indexed_string_to_slots(emitter: &mut impl Emitter, low: usize) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr x2, [x11, #8]");                           // load the borrowed entry's string length
            emitter.instruction(&format!("ldr x1, [sp, #{low}]"));              // load its saved string pointer
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdx, QWORD PTR [r10 + 8]");                // load the borrowed entry's string length
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {low}]"));  // load its saved string pointer
        }
    }
    abi::emit_call_label(emitter, "__rt_str_persist");
    emit_writeback_string(emitter, low, StringSlotStore::Separate);
}

/// Acquires independent string bytes when the entry address and pointer are spilled separately.
pub fn emit_persist_indexed_string_from_saved_entry(
    emitter: &mut impl Emitter,
    entry: usize,
    low: usize,
) {
    let address = match emitter.arch() {
        Arch::AArch64 => "x14",
        Arch::X86_64 => "r11",
    };
    let (pointer, length) = emitter.string_result_regs();
    crate::frame_owners::emit_load_runtime_slot(emitter, address, entry);
    super::packed_slots::emit_load_slot_pair(emitter, pointer, length, address);
    crate::frame_owners::emit_load_runtime_slot(emitter, pointer, low);
    emitter.emit_call_label("__rt_str_persist");
    emit_writeback_string(emitter, low, StringSlotStore::Separate);
}

/// Retains an indexed payload already in the insertion low register and restores its staged tag.
pub fn emit_retain_indexed_pointer_for_insert(emitter: &mut impl Emitter, low: usize, tag: usize) {
    // -- indexed pointer values own only their low word --
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x0, x3");                                  // pass the borrowed indexed pointer
            emitter.instruction("bl __rt_incref");                              // acquire an owner for the hash
            emitter.instruction(&format!("ldr x3, [sp, #{low}]"));              // reload the retained pointer
            emitter.instruction("mov x4, xzr");                                 // leave the unused high word empty
            emitter.instruction(&format!("ldr x5, [sp, #{tag}]"));              // reload the original runtime tag
        }
        Arch::X86_64 => {
            emitter.instruction("mov rax, rcx");                                // pass the borrowed indexed pointer
            emitter.instruction("call __rt_incref");                            // acquire an owner for the hash
            emitter.instruction(&format!("mov rcx, QWORD PTR [rbp - {low}]"));  // reload the retained pointer
            emitter.instruction("xor r8d, r8d");                                // leave the unused high word empty
            emitter.instruction(&format!("mov r9, QWORD PTR [rbp - {tag}]"));   // reload the original runtime tag
        }
    }
}

/// Persists the pair at the indexed entry address and prepares its string tag for insertion.
pub fn emit_persist_indexed_pair_for_insert(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldp x1, x2, [x11]");                           // load the borrowed pointer and length
        }
        Arch::X86_64 => {
            emitter.instruction("mov rax, QWORD PTR [r11]");                    // load the borrowed string pointer
            emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                // load the borrowed string length
        }
    }
    abi::emit_call_label(emitter, "__rt_str_persist");
    emit_string_result_to_insert(emitter);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x5, #1");                                  // keep the acquired pair tagged as a string
        }
        Arch::X86_64 => {
            emitter.instruction("mov r9, 1");                                   // keep the acquired pair tagged as a string
        }
    }
}

/// Copies a borrowed string result into storage owned by the destination hash.
pub fn emit_persist_string_for_insert(emitter: &mut impl Emitter) {
    abi::emit_call_label(emitter, "__rt_str_persist");
    emit_string_result_to_insert(emitter);
}

/// Gives a borrowed result independent bytes and transfers them into a string-keyed hash.
pub fn emit_insert_string_result(
    emitter: &mut impl Emitter,
    hash_slot: usize,
    value_slot: usize,
    key_symbol: &str,
    key_length: i64,
) {
    use crate::{ValueTag, emit_load_value_tag, frame_owners};

    emitter.emit_call_label("__rt_str_persist");
    let (pointer, length) = emitter.string_result_regs();
    frame_owners::emit_store_runtime_slot(emitter, pointer, value_slot);
    frame_owners::emit_store_runtime_slot(emitter, length, value_slot + 8);
    let key = emitter.int_arg_reg_name(1);
    let key_size = emitter.int_arg_reg_name(2);
    emitter.emit_symbol_address(key, key_symbol);
    emitter.emit_load_int_immediate(key_size, key_length);
    let value = emitter.int_arg_reg_name(3);
    let value_size = emitter.int_arg_reg_name(4);
    frame_owners::emit_load_runtime_slot(emitter, value, value_slot);
    frame_owners::emit_load_runtime_slot(emitter, value_size, value_slot + 8);
    let tag = emitter.int_arg_reg_name(5);
    emit_load_value_tag(emitter, tag, ValueTag::STRING);
    let hash = emitter.int_arg_reg_name(0);
    frame_owners::emit_load_runtime_slot(emitter, hash, hash_slot);
    emitter.emit_call_label("__rt_hash_set");
    let result = emitter.int_result_reg();
    frame_owners::emit_store_runtime_slot(emitter, result, hash_slot);
}

/// Retires a transferred append payload after the next-key probe refuses insertion.
pub fn emit_retire_refused_append(emitter: &mut impl Emitter) {
    use crate::{ValueTag, cleanup::NativeOwnerRelease, emit_compare_value_tag};

    const RELEASE: &str = "__rt_hash_append_release";
    const RELEASE_CALLABLE: &str = "__rt_hash_append_release_callable";
    const THROW: &str = "__rt_hash_append_throw";

    let arm = emitter.arch() == Arch::AArch64;
    let tag_register = if arm { "x9" } else { "r10" };
    emitter.emit_load_temporary_stack_slot(tag_register, 24);
    for (tag, arm_branch, x86_branch, label) in [
        (ValueTag::STRING, "b.eq", "je", RELEASE),
        (ValueTag::NULL, "b.eq", "je", THROW),
        (ValueTag::CALLABLE, "b.eq", "je", RELEASE_CALLABLE),
        (ValueTag::INDEXED_ARRAY, "b.lo", "jb", THROW),
    ] {
        emit_compare_value_tag(emitter, tag_register, tag);
        let branch = if arm { arm_branch } else { x86_branch };
        emitter.instruction(&format!("{branch} {label}"));                      // choose cleanup for the transferred payload
    }

    let result = emitter.int_result_reg();
    emitter.label(RELEASE);
    emitter.emit_load_temporary_stack_slot(result, 8);
    emitter.emit_call_label(NativeOwnerRelease::Dynamic.entry());
    emitter.emit_jump(THROW);
    emitter.label(RELEASE_CALLABLE);
    emitter.emit_load_temporary_stack_slot(result, 8);
    emitter.emit_call_label(NativeOwnerRelease::Callable.entry());
    emitter.label(THROW);
}

/// Moves the independent result pair into the native hash insertion arguments.
fn emit_string_result_to_insert(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x3, x1");                                  // pass the acquired pointer without spilling it
            emitter.instruction("mov x4, x2");                                  // pass its length directly
        }
        Arch::X86_64 => {
            emitter.instruction("mov rcx, rax");                                // pass the acquired pointer without spilling it
            emitter.instruction("mov r8, rdx");                                 // pass its length directly
        }
    }
}
