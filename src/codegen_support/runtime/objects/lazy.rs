//! Purpose:
//! Emits the helpers behind PHP's lazy objects: the raw reads and writes the reflection prelude
//! builds their life cycle from, and the entry points that initialize one when it is used.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`, only for programs that can make
//!   an object lazy (`RuntimeFeatures::lazy_objects`).
//!
//! Key details:
//! - Kind-word bit 13 marks an object whose properties are not its own yet: an uninitialized
//!   ghost or proxy, or an initialized proxy, whose properties live in another object.
//! - Its state is a prelude object under `_lazy_state_key` in the object's dynamic-property hash,
//!   which holds nothing else then. That name starts with a NUL byte, which no PHP one can. An
//!   initialized proxy has the instance behind it there instead, under the name dumps show.
//! - What an access does is decided by the prelude function `__elephc_lazy_touch`, whose address
//!   user data publishes as `_lazy_touch_ptr`. It answers zero for "the object itself" and
//!   otherwise the address of the Mixed cell that holds the object to use, which the state owns.
//! - The prelude function can throw: nothing here may own a value across that call.

use super::user_call_scope::{
    emit_keep_json_state, emit_keep_scratch, emit_put_json_state_back, emit_put_scratch_back,
    ScratchScope,
};
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::sentinels::emit_branch_if_null_container;
use crate::codegen_support::value_boxing::mixed_unbox_payload_reg;
use crate::codegen_support::abi;

/// The kind-word bit of an object whose properties are not its own yet.
const LAZY_BIT: u32 = 13;

/// The bit that, beside the lazy one, marks an initialized proxy. Alone it marks an object whose
/// initializer is running.
const DELEGATING_BIT: u32 = 12;

/// The bit of a lazy object that is a proxy.
const PROXY_BIT: u32 = 15;

/// Name of the dynamic property that holds the state of a lazy object.
pub(crate) const STATE_KEY: &str = "\0lazy";

/// Name of the dynamic property that holds the instance behind an initialized proxy.
pub(crate) const REAL_KEY: &str = "instance";

/// Emits every lazy-object helper for the active target.
pub(crate) fn emit_lazy_objects(emitter: &mut Emitter) {
    emit_word(emitter);
    emit_part(emitter);
    emit_touch(emitter);
    emit_resolve(emitter);
    emit_resolve_mixed(emitter);
    emit_walks(emitter);
    emit_json(emitter);
}

/// Branches to `label` when the integer result register equals a small constant.
fn branch_if_selector(emitter: &mut Emitter, register: &str, value: i64, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {register}, #{value}"));          // is this the requested operation?
            emitter.instruction(&format!("b.eq {label}"));                      // perform it
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {register}, {value}"));           // is this the requested operation?
            emitter.instruction(&format!("je {label}"));                        // perform it
        }
    }
}

/// Branches to `label` unless the object in `register` carries the lazy bit.
fn branch_unless_lazy(emitter: &mut Emitter, register: &str, scratch: &str, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {scratch}, [{register}, #-8]"));  // read the object's kind word
            emitter.instruction(&format!("tbz {scratch}, #{LAZY_BIT}, {label}")); // an ordinary object is used as it is
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test DWORD PTR [{register} - 8], {}", 1 << LAZY_BIT)); // does the kind word mark a lazy object?
            emitter.instruction(&format!("jz {label}"));                        // an ordinary object is used as it is
        }
    }
}

/// Emits `__rt_lazy_word(address, value, mode)`, which moves one raw word.
///
/// Mode 0 reads the word at the address, 1 stores the value there. Modes 2 and 3 take a class id
/// instead: 2 answers its property-row table and 3 the offset of its dynamic-property hash. Mode 4
/// marks the object at the address as the one a guarded access on its proxy goes on to.
fn emit_word(emitter: &mut Emitter) {
    let target = emitter.target;
    let address = abi::int_arg_reg_name(target, 0);
    let value = abi::int_arg_reg_name(target, 1);
    let mode = abi::int_arg_reg_name(target, 2);
    let result = abi::int_result_reg(emitter);
    let arm = target.arch == Arch::AArch64;
    let scratch = if arm { "x10" } else { "r10" };
    emitter.blank();
    emitter.comment("--- runtime: lazy_word ---");
    emitter.label_global("__rt_lazy_word");
    branch_if_selector(emitter, mode, 1, "__rt_lazy_word_store");
    branch_if_selector(emitter, mode, 2, "__rt_lazy_word_rows");
    branch_if_selector(emitter, mode, 3, "__rt_lazy_word_hash");
    branch_if_selector(emitter, mode, 4, "__rt_lazy_word_forward");
    abi::emit_load_from_address(emitter, result, address, 0);
    abi::emit_return(emitter);
    emitter.label("__rt_lazy_word_store");
    abi::emit_store_to_address(emitter, value, address, 0);
    abi::emit_return(emitter);
    emitter.label("__rt_lazy_word_forward");
    abi::emit_symbol_address(emitter, scratch, "_magic_guard_forwarded");
    abi::emit_store_to_address(emitter, address, scratch, 0);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_return(emitter);
    emitter.label("__rt_lazy_word_rows");
    abi::emit_symbol_address(emitter, scratch, "_class_serprop_ptrs");
    emit_table_load(emitter, result, scratch, address);
    abi::emit_return(emitter);
    emitter.label("__rt_lazy_word_hash");
    abi::emit_symbol_address(emitter, scratch, "_stdclass_class_id");
    abi::emit_load_from_address(emitter, scratch, scratch, 0);
    if arm {
        emitter.instruction(&format!("cmp {scratch}, {address}"));              // is it stdClass, whose hash follows the class id?
        emitter.instruction("b.eq __rt_lazy_word_standard");                    // answer its fixed offset
    } else {
        emitter.instruction(&format!("cmp {scratch}, {address}"));              // is it stdClass, whose hash follows the class id?
        emitter.instruction("je __rt_lazy_word_standard");                      // answer its fixed offset
    }
    abi::emit_symbol_address(emitter, scratch, "_class_object_payload_sizes");
    emit_table_load(emitter, result, scratch, address);
    emitter.instruction(&format!("sub {result}, {}8", if arm { "x0, #" } else { "" })); // the hash pointer is the payload's last word
    abi::emit_return(emitter);
    emitter.label("__rt_lazy_word_standard");
    abi::emit_load_int_immediate(emitter, result, 8);
    abi::emit_return(emitter);
}

/// Loads the word at `index` of the table at `base`.
fn emit_table_load(emitter: &mut Emitter, dest: &str, base: &str, index: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {dest}, [{base}, {index}, lsl #3]")); // read the class's entry
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {dest}, QWORD PTR [{base} + {index} * 8]")); // read the class's entry
        }
    }
}

/// Frame offsets of `__rt_lazy_part`: the unboxed operands, the selector and the key.
const A_LOW: usize = 8;
const B_TAG: usize = 16;
const B_LOW: usize = 24;
const B_HIGH: usize = 32;
const SELECTOR: usize = 40;
const KEY: usize = 48;
const CELL: usize = 56;
const KEY_LENGTH: usize = 64;
const PART_FRAME: usize = 96;

/// Emits `__rt_lazy_part(a, b, selector)`, whose operands are Mixed cells and whose result is an
/// owned one.
///
/// Selectors: 0 the address of object `a`; 1 the object at address `a`, retained; 2 the `b` bytes
/// at address `a` as a string; 3 the id of the class named `a`, or -1. The others work on the
/// property hash whose slot is at address `a`, under the state's key, or under the instance's key
/// when 8 is added: 4 reads the value, 5 stores `b`, 6 removes the entry, 7 answers the address
/// of the stored cell, or zero. 16 to 19 answer whether `__get`, `__isset`, `__unset` or `__set`
/// is running for the object at address `a` and the property named `b`.
fn emit_part(emitter: &mut Emitter) {
    let target = emitter.target;
    let arm = target.arch == Arch::AArch64;
    let result = abi::int_result_reg(emitter);
    let low = mixed_unbox_payload_reg(target);
    let high = if arm { "x2" } else { "rdx" };
    let (box_tag, box_low, box_high) = if arm { ("x0", "x1", "x2") } else { ("rax", "rdi", "rsi") };
    let scratch = if arm { "x10" } else { "r10" };
    emitter.blank();
    emitter.comment("--- runtime: lazy_part ---");
    emitter.label_global("__rt_lazy_part");
    abi::emit_frame_prologue(emitter, PART_FRAME);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 1), B_LOW);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 2), SELECTOR);
    abi::emit_reg_move(emitter, result, abi::int_arg_reg_name(target, 0));
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    abi::store_at_offset(emitter, low, A_LOW);
    abi::store_at_offset(emitter, high, B_HIGH);
    abi::load_at_offset(emitter, scratch, SELECTOR);
    branch_if_selector(emitter, scratch, 3, "__rt_lazy_part_class");
    abi::load_at_offset(emitter, result, B_LOW);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    abi::store_at_offset(emitter, result, B_TAG);
    abi::store_at_offset(emitter, low, B_LOW);
    abi::store_at_offset(emitter, high, B_HIGH);
    abi::load_at_offset(emitter, box_low, A_LOW);
    abi::load_at_offset(emitter, scratch, SELECTOR);
    branch_if_selector(emitter, scratch, 0, "__rt_lazy_part_int");
    abi::emit_load_int_immediate(emitter, box_tag, 6);
    emit_zero(emitter, box_high);
    branch_if_selector(emitter, scratch, 1, "__rt_lazy_part_box");
    abi::emit_load_int_immediate(emitter, box_tag, 1);
    abi::load_at_offset(emitter, box_high, B_LOW);
    branch_if_selector(emitter, scratch, 2, "__rt_lazy_part_box");

    if arm {
        emitter.instruction("tbnz x10, #4, __rt_lazy_part_guard");              // is a magic method asked about?
    } else {
        emitter.instruction("test r10, 16");                                    // is a magic method asked about?
        emitter.instruction("jnz __rt_lazy_part_guard");                        // look at the recursion guards
    }

    // -- the property hash: pick the key, then the operation --
    let key = if arm { "x11" } else { "r11" };
    let key_length = if arm { "x12" } else { "r8" };
    abi::emit_symbol_address(emitter, key, "_lazy_state_key");
    abi::emit_load_int_immediate(emitter, key_length, STATE_KEY.len() as i64);
    if arm {
        emitter.instruction("tbz x10, #3, __rt_lazy_part_key");                 // is the instance's entry requested?
    } else {
        emitter.instruction("test r10, 8");                                     // is the instance's entry requested?
        emitter.instruction("jz __rt_lazy_part_key");                           // no: keep the state's key
    }
    abi::emit_symbol_address(emitter, key, "_lazy_real_key");
    abi::emit_load_int_immediate(emitter, key_length, REAL_KEY.len() as i64);
    emitter.label("__rt_lazy_part_key");
    abi::store_at_offset(emitter, key, KEY);
    abi::store_at_offset(emitter, key_length, KEY_LENGTH);
    if arm {
        emitter.instruction("and x10, x10, #7");                                // x10 = the operation alone
    } else {
        emitter.instruction("and r10d, 7");                                     // r10 = the operation alone
    }
    branch_if_selector(emitter, scratch, 5, "__rt_lazy_part_set");
    branch_if_selector(emitter, scratch, 6, "__rt_lazy_part_unset");
    branch_if_selector(emitter, scratch, 7, "__rt_lazy_part_cell");
    load_key_arguments(emitter);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 0), A_LOW);
    abi::emit_call_label(emitter, "__rt_property_hash_get");
    abi::emit_jump(emitter, "__rt_lazy_part_done");

    emitter.label("__rt_lazy_part_set");
    abi::load_at_offset(emitter, box_tag, B_TAG);
    abi::load_at_offset(emitter, box_low, B_LOW);
    abi::load_at_offset(emitter, box_high, B_HIGH);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    abi::emit_reg_move(emitter, abi::int_arg_reg_name(target, 3), result);
    load_key_arguments(emitter);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 0), A_LOW);
    abi::emit_call_label(emitter, "__rt_property_hash_set");
    abi::emit_jump(emitter, "__rt_lazy_part_null");

    emitter.label("__rt_lazy_part_unset");
    load_hash(emitter, "__rt_lazy_part_null");
    abi::emit_call_label(emitter, "__rt_hash_ensure_unique");
    abi::load_at_offset(emitter, scratch, A_LOW);
    abi::emit_store_to_address(emitter, result, scratch, 0);
    abi::emit_reg_move(emitter, abi::int_arg_reg_name(target, 0), result);
    load_key_arguments(emitter);
    abi::emit_call_label(emitter, "__rt_hash_unset");
    abi::emit_jump(emitter, "__rt_lazy_part_null");

    emitter.label("__rt_lazy_part_cell");
    emit_zero(emitter, scratch);
    abi::store_at_offset(emitter, scratch, CELL);
    load_hash(emitter, "__rt_lazy_part_cell_answer");
    load_key_arguments(emitter);
    abi::emit_call_label(emitter, "__rt_hash_get");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_lazy_part_cell_answer");
    abi::store_at_offset(emitter, low, CELL);
    emitter.label("__rt_lazy_part_cell_answer");
    abi::load_at_offset(emitter, box_low, CELL);
    abi::emit_jump(emitter, "__rt_lazy_part_int");

    emitter.label("__rt_lazy_part_class");
    let (name, length) = if arm { ("x1", "x2") } else { ("rax", "rdx") };
    abi::load_at_offset(emitter, name, A_LOW);
    abi::load_at_offset(emitter, length, B_HIGH);
    abi::emit_call_label(emitter, "__rt_instanceof_lookup");
    abi::store_at_offset(emitter, low, CELL);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_lazy_part_cell_answer");
    abi::emit_load_int_immediate(emitter, box_low, -1);

    abi::emit_jump(emitter, "__rt_lazy_part_int");

    emitter.label("__rt_lazy_part_guard");
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 0), A_LOW);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 1), B_LOW);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 2), B_HIGH);
    if arm {
        emitter.instruction("and x3, x10, #3");                                 // the method's number
    } else {
        emitter.instruction("mov rcx, r10");                                    // the selector
        emitter.instruction("and ecx, 3");                                      // the method's number
    }
    abi::emit_call_label(emitter, "__rt_magic_guard_active");
    abi::emit_reg_move(emitter, box_low, result);

    // -- box the answer --
    emitter.label("__rt_lazy_part_int");
    emit_zero(emitter, box_tag);
    emit_zero(emitter, box_high);
    abi::emit_jump(emitter, "__rt_lazy_part_box");
    emitter.label("__rt_lazy_part_null");
    abi::emit_load_int_immediate(emitter, box_tag, 8);
    emit_zero(emitter, box_low);
    emit_zero(emitter, box_high);
    emitter.label("__rt_lazy_part_box");
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.label("__rt_lazy_part_done");
    abi::emit_frame_restore(emitter, PART_FRAME);
    abi::emit_return(emitter);
}

/// Clears one register.
pub(super) fn emit_zero(emitter: &mut Emitter, register: &str) {
    abi::emit_load_int_immediate(emitter, register, 0);
}

/// Loads the chosen key into the second and third argument registers.
fn load_key_arguments(emitter: &mut Emitter) {
    let target = emitter.target;
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 1), KEY);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 2), KEY_LENGTH);
}

/// Loads the hash behind the slot into the first argument register, or goes to `missing`.
fn load_hash(emitter: &mut Emitter, missing: &str) {
    let hash = abi::int_arg_reg_name(emitter.target, 0);
    abi::load_at_offset(emitter, hash, A_LOW);
    abi::emit_load_from_address(emitter, hash, hash, 0);
    abi::emit_branch_if_zero_wide(emitter, hash, missing);
}

/// Emits `__rt_lazy_touch`, which asks the prelude what an access to a lazy object addresses.
///
/// Inputs are those of `__elephc_lazy_touch`: the object's address, the property name and the tag.
/// The output is zero or the address of a borrowed Mixed cell.
fn emit_touch(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arm = emitter.target.arch == Arch::AArch64;
    let scratch = if arm { "x10" } else { "r10" };
    emitter.blank();
    emitter.comment("--- runtime: lazy_touch ---");
    emitter.label_global("__rt_lazy_touch");
    abi::emit_symbol_address(emitter, scratch, "_lazy_touch_ptr");
    abi::emit_load_from_address(emitter, scratch, scratch, 0);
    abi::emit_branch_if_zero_wide(emitter, scratch, "__rt_lazy_touch_self");
    if arm {
        emitter.instruction("br x10");                                          // the prelude function answers the caller
    } else {
        emitter.instruction("jmp r10");                                         // the prelude function answers the caller
    }
    emitter.label("__rt_lazy_touch_self");
    emit_zero(emitter, result);
    abi::emit_return(emitter);
}

/// Emits `__rt_lazy_resolve(object, name, length, tag, length)`: the object an access addresses.
fn emit_resolve(emitter: &mut Emitter) {
    let target = emitter.target;
    let arm = target.arch == Arch::AArch64;
    let result = abi::int_result_reg(emitter);
    let object = abi::int_arg_reg_name(target, 0);
    let scratch = if arm { "x10" } else { "r10" };
    emitter.blank();
    emitter.comment("--- runtime: lazy_resolve ---");
    emitter.label_global("__rt_lazy_resolve");
    emit_branch_if_null_container(emitter, object, scratch, "__rt_lazy_resolve_same");
    branch_unless_lazy(emitter, object, scratch, "__rt_lazy_resolve_same");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, object, 8);
    abi::emit_call_label(emitter, "__rt_lazy_touch");
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_lazy_resolve_other");
    abi::load_at_offset(emitter, result, 8);
    abi::emit_jump(emitter, "__rt_lazy_resolve_done");
    emitter.label("__rt_lazy_resolve_other");
    abi::emit_load_from_address(emitter, result, result, 8);
    emitter.label("__rt_lazy_resolve_done");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
    emitter.label("__rt_lazy_resolve_same");
    abi::emit_reg_move(emitter, result, object);
    abi::emit_return(emitter);
}

/// Emits the same for a receiver held in a Mixed cell; the answer is a borrowed cell too.
fn emit_resolve_mixed(emitter: &mut Emitter) {
    let target = emitter.target;
    let arm = target.arch == Arch::AArch64;
    let result = abi::int_result_reg(emitter);
    let object = abi::int_arg_reg_name(target, 0);
    let scratch = if arm { "x10" } else { "r10" };
    emitter.blank();
    emitter.comment("--- runtime: lazy_resolve_mixed ---");
    emitter.label_global("__rt_lazy_resolve_mixed");
    abi::emit_frame_prologue(emitter, 64);
    for index in 0..5 {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(target, index), 8 + index * 8);
    }
    abi::emit_reg_move(emitter, result, object);
    abi::emit_call_label(emitter, "__rt_mixed_deref");
    abi::emit_branch_if_zero_wide(emitter, result, "__rt_lazy_resolve_mixed_same");
    abi::emit_load_from_address(emitter, scratch, result, 0);
    if arm {
        emitter.instruction("cmp x10, #6");                                     // does the cell hold an object?
        emitter.instruction("b.ne __rt_lazy_resolve_mixed_same");               // other values have no lazy state
    } else {
        emitter.instruction("cmp r10, 6");                                      // does the cell hold an object?
        emitter.instruction("jne __rt_lazy_resolve_mixed_same");                // other values have no lazy state
    }
    abi::emit_load_from_address(emitter, object, result, 8);
    emit_branch_if_null_container(emitter, object, scratch, "__rt_lazy_resolve_mixed_same");
    branch_unless_lazy(emitter, object, scratch, "__rt_lazy_resolve_mixed_same");
    for index in 1..5 {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(target, index), 8 + index * 8);
    }
    abi::emit_call_label(emitter, "__rt_lazy_touch");
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_lazy_resolve_mixed_done");
    emitter.label("__rt_lazy_resolve_mixed_same");
    abi::load_at_offset(emitter, result, 8);
    emitter.label("__rt_lazy_resolve_mixed_done");
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

/// The helpers that answer the object a walk of all properties reads, and what each asks the
/// prelude: `force` initializes, `behind` only follows an initialized proxy, and `serialize`
/// initializes unless the object was made lazy with SKIP_INITIALIZATION_ON_SERIALIZE.
const WALKS: [&str; 3] = ["force", "behind", "serialize"];

/// Emits `__rt_lazy_force(object)` and its two variants.
///
/// Input and output are the integer result register. Every argument register survives, and so do
/// the bytes the interrupted walker has already written to the shared scratch buffer.
fn emit_walks(emitter: &mut Emitter) {
    let target = emitter.target;
    let arm = target.arch == Arch::AArch64;
    let result = abi::int_result_reg(emitter);
    let object = abi::int_arg_reg_name(target, 0);
    let scratch = if arm { "x10" } else { "r10" };
    let saved: &[&str] = if arm {
        &["x1", "x2", "x3", "x4", "x5", "x6", "x7"]
    } else {
        &["rdi", "rsi", "rdx", "rcx", "r8", "r9"]
    };
    const FRAME: usize = 192;
    const PREFIX: usize = 72;
    const LENGTH: usize = 80;
    const ANSWER: usize = 88;
    for (index, walk) in WALKS.iter().enumerate() {
        let label = |part: &str| format!("__rt_lazy_{walk}_{part}");
        emitter.blank();
        emitter.comment(&format!("--- runtime: lazy_{walk} ---"));
        emitter.label_global(&format!("__rt_lazy_{walk}"));
        emit_branch_if_null_container(emitter, result, scratch, &label("same"));
        branch_unless_lazy(emitter, result, scratch, &label("same"));
        abi::emit_frame_prologue(emitter, FRAME);
        abi::store_at_offset(emitter, result, 8);
        for (slot, register) in saved.iter().enumerate() {
            abi::store_at_offset(emitter, register, 16 + slot * 8);
        }

        // -- keep the scratch bytes, which the initializer may overwrite --
        let prefix = format!("__rt_lazy_{walk}");
        let scope = ScratchScope { prefix: PREFIX, length: LENGTH, record: 0, label: &prefix };
        emit_keep_scratch(emitter, &scope);

        abi::load_at_offset(emitter, object, 8);
        abi::emit_symbol_address(emitter, abi::int_arg_reg_name(target, 1), "_lazy_state_key");
        emit_zero(emitter, abi::int_arg_reg_name(target, 2));
        let tag = abi::int_arg_reg_name(target, 3);
        abi::emit_symbol_address(emitter, tag, "_lazy_walk_tags");
        let place = if arm { format!("#{index}") } else { index.to_string() };
        let operands = if arm { format!("{tag}, {tag}, {place}") } else { format!("{tag}, {place}") };
        emitter.instruction(&format!("add {operands}"));                        // choose this walk's one-letter tag
        abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 4), 1);
        abi::emit_call_label(emitter, "__rt_lazy_touch");
        abi::store_at_offset(emitter, result, ANSWER);

        // -- put the scratch bytes back --
        emit_put_scratch_back(emitter, &scope);

        abi::load_at_offset(emitter, result, ANSWER);
        abi::emit_branch_if_zero_wide(emitter, result, &label("itself"));
        abi::emit_load_from_address(emitter, result, result, 8);
        abi::emit_jump(emitter, &label("done"));
        emitter.label(&label("itself"));
        abi::load_at_offset(emitter, result, 8);
        emitter.label(&label("done"));
        for (slot, register) in saved.iter().enumerate() {
            abi::load_at_offset(emitter, register, 16 + slot * 8);
        }
        abi::emit_frame_restore(emitter, FRAME);
        emitter.label(&label("same"));
        abi::emit_return(emitter);
    }
}

/// Emits `__rt_lazy_json(object)`, which is `__rt_lazy_force` for an object being encoded.
fn emit_json(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arm = emitter.target.arch == Arch::AArch64;
    let scratch = if arm { "x10" } else { "r10" };
    emitter.blank();
    emitter.comment("--- runtime: lazy_json ---");
    emitter.label_global("__rt_lazy_json");
    emit_branch_if_null_container(emitter, result, scratch, "__rt_lazy_json_same");
    branch_unless_lazy(emitter, result, scratch, "__rt_lazy_json_same");
    abi::emit_frame_prologue(emitter, 64);
    emit_keep_json_state(emitter, 8);
    abi::emit_call_label(emitter, "__rt_lazy_force");
    emit_put_json_state_back(emitter, 8);
    abi::emit_frame_restore(emitter, 64);
    emitter.label("__rt_lazy_json_same");
    abi::emit_return(emitter);
}

/// Replaces the object in `register` by the one whose properties a walker must read, at the
/// walker's entry. Emits nothing for a program that has no lazy objects.
///
/// `walk` is one of [`WALKS`]. Every other argument register survives.
pub(crate) fn emit_walk_entry(emitter: &mut Emitter, register: &str, walk: &str, label: &str) {
    if !emitter.lazy_objects {
        return;
    }
    debug_assert!(WALKS.contains(&walk));
    let result = abi::int_result_reg(emitter);
    let scratch = if emitter.target.arch == Arch::AArch64 { "x10" } else { "r10" };
    let done = format!("{label}_own");
    emit_branch_if_null_container(emitter, register, scratch, &done);
    branch_unless_lazy(emitter, register, scratch, &done);
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, result, 8);
    if register != result {
        abi::emit_reg_move(emitter, result, register);
    }
    abi::emit_call_label(emitter, &format!("__rt_lazy_{walk}"));
    if register != result {
        abi::emit_reg_move(emitter, register, result);
        abi::load_at_offset(emitter, result, 8);
    }
    abi::emit_frame_restore(emitter, 32);
    emitter.label(&done);
}

/// Branches to `label` when the object is lazy and not initialized: its property hash then holds
/// its state and no property. Emits nothing for a program that has no lazy objects.
pub(crate) fn emit_branch_if_uninitialized(emitter: &mut Emitter, object: &str, scratch: &str, label: &str) {
    if !emitter.lazy_objects {
        return;
    }
    let (mask, lazy) = ((1 << LAZY_BIT) | (1 << DELEGATING_BIT), 1 << LAZY_BIT);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {scratch}, [{object}, #-8]"));    // read the object's kind word
            emitter.instruction(&format!("and {scratch}, {scratch}, #{mask}")); // keep the lazy bit and the initialized-proxy bit
            emitter.instruction(&format!("cmp {scratch}, #{lazy}"));            // lazy without an instance behind it?
            emitter.instruction(&format!("b.eq {label}"));                      // its hash holds nothing of the program
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {scratch}, QWORD PTR [{object} - 8]")); // read the object's kind word
            emitter.instruction(&format!("and {scratch}, {mask}"));             // keep the lazy bit and the initialized-proxy bit
            emitter.instruction(&format!("cmp {scratch}, {lazy}"));             // lazy without an instance behind it?
            emitter.instruction(&format!("je {label}"));                        // its hash holds nothing of the program
        }
    }
}

/// Branches to `label` when the object is an initialized proxy, whose own properties are empty.
/// Emits nothing for a program that has no lazy objects.
pub(crate) fn emit_branch_if_delegating(emitter: &mut Emitter, object: &str, scratch: &str, label: &str) {
    if !emitter.lazy_objects {
        return;
    }
    let mask = (1 << LAZY_BIT) | (1 << DELEGATING_BIT);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {scratch}, [{object}, #-8]"));    // read the object's kind word
            emitter.instruction(&format!("and {scratch}, {scratch}, #{mask}")); // keep the lazy bit and the initialized-proxy bit
            emitter.instruction(&format!("cmp {scratch}, #{mask}"));            // does another object hold its properties?
            emitter.instruction(&format!("b.eq {label}"));                      // it has none of its own
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {scratch}, QWORD PTR [{object} - 8]")); // read the object's kind word
            emitter.instruction(&format!("and {scratch}, {mask}"));             // keep the lazy bit and the initialized-proxy bit
            emitter.instruction(&format!("cmp {scratch}, {mask}"));             // does another object hold its properties?
            emitter.instruction(&format!("je {label}"));                        // it has none of its own
        }
    }
}

/// Loads what `var_dump()` writes before the class name: `object(`, or `lazy ghost object(` and
/// `lazy proxy object(` for a lazy object, the object being in `object`.
pub(crate) fn emit_dump_prefix(emitter: &mut Emitter, object: &str, text: &str, length: &str) {
    if !emitter.lazy_objects {
        return;
    }
    let scratch = if emitter.target.arch == Arch::AArch64 { "x10" } else { "r10" };
    branch_unless_lazy(emitter, object, scratch, "__rt_lazy_dump_prefix_done");
    abi::emit_load_int_immediate(emitter, length, GHOST_PREFIX.len() as i64);
    abi::emit_symbol_address(emitter, text, "_lazy_ghost_prefix");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {scratch}, [{object}, #-8]"));    // read the object's kind word
            emitter.instruction(&format!("tbz {scratch}, #{PROXY_BIT}, __rt_lazy_dump_prefix_done")); // ghosts keep the first spelling
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test DWORD PTR [{object} - 8], {}", 1 << PROXY_BIT)); // is the lazy object a proxy?
            emitter.instruction("jz __rt_lazy_dump_prefix_done");               // ghosts keep the first spelling
        }
    }
    abi::emit_symbol_address(emitter, text, "_lazy_proxy_prefix");
    emitter.label("__rt_lazy_dump_prefix_done");
}

/// What `var_dump()` writes before the class of an uninitialized ghost.
const GHOST_PREFIX: &str = "lazy ghost object(";

/// What `var_dump()` writes before the class of a proxy.
const PROXY_PREFIX: &str = "lazy proxy object(";

/// Returns the names and tag the helpers read, for the runtime's fixed data.
pub(crate) fn lazy_data() -> String {
    format!(
        "_lazy_state_key:\n    .ascii \"\\000{}\"\n_lazy_real_key:\n    .ascii \"{REAL_KEY}\"\n\
         _lazy_walk_tags:\n    .ascii \"fbz\"\n_lazy_ghost_prefix:\n    .ascii \"{GHOST_PREFIX}\"\n\
         _lazy_proxy_prefix:\n    .ascii \"{PROXY_PREFIX}\"\n    .p2align 3\n",
        &STATE_KEY[1..],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target gets each helper once, and a program without lazy objects gets no call to one.
    #[test]
    fn helpers_exist_on_every_target_and_walkers_stay_unchanged_without_them() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_lazy_objects(&mut emitter);
            let assembly = emitter.output();
            for helper in ["word", "part", "touch", "resolve", "resolve_mixed", "force", "behind", "serialize", "json"] {
                assert_eq!(assembly.matches(&format!("\n__rt_lazy_{helper}:")).count(), 1, "{name}: {helper}");
            }
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            let register = abi::int_arg_reg_name(emitter.target, 0);
            emit_walk_entry(&mut emitter, register, "force", "__rt_walker");
            assert!(emitter.output().is_empty(), "{name}: unchanged walker");
        }
    }
}
