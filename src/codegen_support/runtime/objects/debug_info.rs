//! Purpose:
//! Emits the run-time `__debugInfo()` support of the object dump walkers:
//! `__rt_obj_debuginfo_fetch` calls a class's `__debugInfo()` through the dense
//! `_class_debuginfo_ptrs` table and classifies the result, while
//! `__rt_vd_debuginfo_object` / `__rt_pr_debuginfo_object` render the returned
//! array in place of the object's properties for `var_dump` and `print_r`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::objects`.
//! - The tag-6 branch of `__rt_var_dump_value` (`runtime::io::var_dump_walk`)
//!   calls `__rt_vd_debuginfo_object` after pushing the object on the `_vd_seen` stack.
//! - `__rt_print_r_object` (`runtime::objects::print_r_object`) calls
//!   `__rt_pr_debuginfo_object` at the same point of its walk.
//!
//! Key details:
//! - WHICH CLASSES. `_class_debuginfo_ptrs[class_id]` is non-zero only for user
//!   classes whose `__debugInfo()` is NOT a property projection the compiler already
//!   folds into the static descriptor rows (see `data::user`). Every other class
//!   keeps the descriptor walk, so classes without `__debugInfo()` pay one table
//!   probe and nothing else.
//! - RESULT SHAPES. The method may hand back a concrete indexed array (heap kind 2),
//!   a hash (kind 3) or a boxed `Mixed` cell (kind 5) wrapping one of those or null.
//!   PHP treats a null return as an empty array after the deprecation
//!   `Returning null from C::__debugInfo() is deprecated, return an empty array instead`
//!   (written through `__rt_diag_warning`, so handlers and `error_reporting` apply), and any
//!   other non-array as the uncatchable fatal `__debuginfo() must return an array`, which
//!   exits with status 255 right here (text on stdout after draining output buffers, like the
//!   uncaught-exception report), BEFORE the object header is written (var_dump) or after the
//!   `C Object` line (print_r), like PHP.
//! - EXCEPTIONS. An exception escaping `__debugInfo()` is NOT catchable in PHP 8.5: the engine
//!   prints `Warning: Uncaught <Class>: <message> in F:L` and then the same `__debuginfo() must
//!   return an array` fatal, exit 255, running no `catch`. The call runs with `_debuginfo_guard`
//!   set to `_exc_handler_top | 1`; `__rt_throw_current` compares it with the current handler top
//!   and, when no newer handler (a `try` inside the method) stands in between, jumps to
//!   `__rt_report_debuginfo_exception` (`exceptions::uncaught_report`) instead of unwinding. So
//!   no dump state needs restoring: the process never resumes. `finally` blocks inside the method
//!   still run first, as in PHP, because their handler is newer than the guard.
//! - OWNERSHIP. The method returns an owned value. The fetch helper keeps that
//!   owner and hands back a borrowed container pointer (the boxed payload when the
//!   result was a `Mixed` cell); the renderers release the owner once the walk ends.
//! - RECURSION. The callers have already pushed the object on `_vd_seen`, so an
//!   object whose `__debugInfo()` contains itself renders `*RECURSION*` for the inner
//!   occurrence exactly like a plain property cycle (php-src guards the object first).
//! - INDENT. Like php-src, a var_dump writes the value's indent BEFORE `__debugInfo()` runs, so
//!   output and reports from the method continue that line and the header follows at that column.
//! - Fetch protocol: input AArch64 x0 / x86_64 rdi = object, x1 / rsi = 1 for var_dump (write the
//!   value indent before the call), 0 for print_r. Output: result register
//!   = owner (0 when nothing to release), arg1 register = borrowed container,
//!   arg2 register = tag (0 = class has no run-time `__debugInfo()`, 1 = null/empty
//!   result, 4 = indexed array, 5 = hash).

use elephc_memoir::strings::capture_buffer::{self, CaptureField};

use crate::codegen_support::runtime::data::{DEBUGINFO_NULL_PREFIX, DEBUGINFO_NULL_SUFFIX};
use crate::codegen_support::try_handlers::{
    TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET, TRY_HANDLER_SLOT_SIZE,
};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Frame slots shared by the three helpers (byte offsets below the frame pointer).
const FRAME: usize = 64;
const OBJ: usize = 8;
const OWNER: usize = 16;
const CONT: usize = 24;
const TAG: usize = 32;
const BASE: usize = 40;
/// var_dump renderer slot that keeps `_vd_indent` while the header is written at the current column.
const INDENT: usize = 48;
const _: () = assert!(INDENT <= FRAME - 16);
/// Fetch-helper slot that keeps the indirect `__debugInfo` entry across the activation setup.
const ENTRY: usize = 48;
/// Fetch-helper slot that keeps the caller's `_debuginfo_guard` while the call runs.
const PREV_GUARD: usize = 56;
/// Fetch-helper slot that keeps the caller's `_print_r_mode` while `__debugInfo()` runs.
const SAVE_MODE: usize = 64;
/// Fetch-helper slot that keeps the caller's `_print_r_off` while `__debugInfo()` runs.
const SAVE_LEN: usize = 72;
/// Fetch-helper slot that temporarily owns the caller's raw print_r capture.
const SAVE_PTR: usize = 80;
/// Fetch-helper slot that first holds this dump's var_dump flag, then the caller's pending `&`
/// marker (`_vd_ref_prefix`) while `__debugInfo()` runs, so a nested dump cannot consume it.
const PREV_REF: usize = 88;
/// Fetch-helper slot that keeps the caller's `_debuginfo_call_line` while `__debugInfo()` runs.
const PREV_LINE: usize = 96;
/// Fetch-helper slot that keeps the capacity of the parked raw print_r capture.
const SAVE_CAP: usize = 104;
/// Fetch-helper slot recording whether the guard push ran (0 for FFI CData, whose
/// internal-handler-style debug info is allowed to throw a catchable exception).
const GUARDED: usize = 112;
/// Fetch-helper slot that keeps the caller's `_vd_zval` (the `debug_zval_dump()` mode) while
/// `__debugInfo()` runs.
const PREV_ZVAL: usize = 120;
/// Fetch-helper slot that keeps the caller's pending `_vd_zref` reference count while
/// `__debugInfo()` runs.
const PREV_ZREF: usize = 128;
/// Frame size of the fetch helper: the shared slots, `ENTRY`, `PREV_GUARD`, `PREV_REF`,
/// `PREV_LINE`, the capture save slots, `GUARDED`, `PREV_ZVAL`, `PREV_ZREF`, and the FFI CData
/// exception boundary, plus the 16-byte ABI footer.
const FETCH_FRAME: usize = 128 + TRY_HANDLER_SLOT_SIZE + 16;
const HANDLER: usize = FETCH_FRAME - 16;
const _: () = assert!(SAVE_CAP <= FETCH_FRAME - 16);
// The exception boundary occupies the `TRY_HANDLER_SLOT_SIZE` bytes above `HANDLER`.
const _: () = assert!(PREV_ZREF <= HANDLER - TRY_HANDLER_SLOT_SIZE);

/// Tag reported when the class has no run-time `__debugInfo()`.
const TAG_NONE: usize = 0;
/// Tag reported when `__debugInfo()` returned null (an empty array in PHP).
const TAG_EMPTY: usize = 1;

/// Branches when the integer result register equals a managed heap identity.
fn branch_if_heap_kind(emitter: &mut Emitter, kind: elephc_memoir::HeapKind, label: &str) {
    elephc_memoir::heap_kind::emit_compare_kind(emitter, abi::int_result_reg(emitter), kind);
    branch_if_equal(emitter, label);
}

/// Branches when the integer result register equals a runtime value identity.
fn branch_if_value_tag(emitter: &mut Emitter, tag: elephc_memoir::ValueTag, label: &str) {
    elephc_memoir::emit_compare_value_tag(emitter, abi::int_result_reg(emitter), tag);
    branch_if_equal(emitter, label);
}

/// Branches when the integer result register equals a debug-info fetch sentinel.
fn branch_if_fetch_sentinel(emitter: &mut Emitter, sentinel: usize, label: &str) {
    let result = abi::int_result_reg(emitter);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("cmp {result}, #{sentinel}")), // compare the private fetch protocol sentinel
        Arch::X86_64 => emitter.instruction(&format!("cmp {result}, {sentinel}")), // compare the private fetch protocol sentinel
    }
    branch_if_equal(emitter, label);
}

/// Branches after a typed physical-identity comparison.
fn branch_if_equal(emitter: &mut Emitter, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("b.eq {label}")),         // dispatch to the matching local label
        Arch::X86_64 => emitter.instruction(&format!("je {label}")),            // dispatch to the matching local label
    }
}

/// Stores an immediate into a frame slot through the secondary scratch register.
fn store_imm_slot(emitter: &mut Emitter, value: i64, offset: usize) {
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_int_immediate(emitter, scratch, value);
    abi::store_at_offset(emitter, scratch, offset);
}

/// Stores a canonical runtime value tag into a frame slot.
fn store_value_tag_slot(emitter: &mut Emitter, tag: elephc_memoir::ValueTag, offset: usize) {
    let scratch = abi::secondary_scratch_reg(emitter);
    elephc_memoir::emit_load_value_tag(emitter, scratch, tag);
    abi::store_at_offset(emitter, scratch, offset);
}

/// `__rt_obj_debuginfo_fetch`: call `__debugInfo()` and classify its result.
///
/// Input: AArch64 x0 / x86_64 rdi = object pointer (non-null), x1 / rsi = 1 when a var_dump
/// value indent is due before the call. Output: result
/// register = owner to release (or 0), arg1 register = borrowed container pointer,
/// arg2 register = tag (see the module preamble). Emits PHP's deprecation for a null
/// result and exits with the `__debuginfo() must return an array` fatal for any other
/// non-array result.
pub(crate) fn emit_obj_debuginfo_fetch(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let cont_reg = abi::int_arg_reg_name(emitter.target, 1);
    let tag_reg = abi::int_arg_reg_name(emitter.target, 2);
    let scratch = abi::secondary_scratch_reg(emitter);

    emitter.blank();
    emitter.comment("--- runtime: obj_debuginfo_fetch ---");
    emitter.label_global("__rt_obj_debuginfo_fetch");
    abi::emit_frame_prologue(emitter, FETCH_FRAME);
    abi::store_at_offset(emitter, arg0, OBJ);
    abi::store_at_offset(emitter, cont_reg, PREV_REF);                          // park this dump's var_dump flag until the value indent is written
    store_imm_slot(emitter, 0, OWNER);
    store_imm_slot(emitter, 0, CONT);
    store_imm_slot(emitter, TAG_NONE as i64, TAG);

    // -- resolve the class's __debugInfo entry; an unknown id or a zero entry means "none" --
    match emitter.target.arch {
        Arch::AArch64 => {
            elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x9", "x0");
            abi::emit_symbol_address(emitter, "x10", "_class_gc_desc_count");   // resolve the class-id table extent
            emitter.instruction("ldr x10, [x10]");                              // load the number of registered class ids
            emitter.instruction("cmp x9, x10");                                 // is the class id within the metadata tables?
            emitter.instruction("b.hs __rt_obj_debuginfo_none");                // incomplete or stale ids have no __debugInfo
            abi::emit_symbol_address(emitter, "x10", "_class_debuginfo_ptrs");  // resolve the per-class __debugInfo entry table
            emitter.instruction("ldr x10, [x10, x9, lsl #3]");                  // x10 = this class's __debugInfo symbol (or 0)
            emitter.instruction("cbz x10, __rt_obj_debuginfo_none");            // the class dumps through its descriptor rows
        }
        Arch::X86_64 => {
            elephc_memoir::values::object_storage::emit_load_class_id(emitter, "r9", "rdi");
            abi::emit_symbol_address(emitter, "r10", "_class_gc_desc_count");   // resolve the class-id table extent
            emitter.instruction("cmp r9, QWORD PTR [r10]");                     // is the class id within the metadata tables?
            emitter.instruction("jae __rt_obj_debuginfo_none");                 // incomplete or stale ids have no __debugInfo
            abi::emit_symbol_address(emitter, "r10", "_class_debuginfo_ptrs");  // resolve the per-class __debugInfo entry table
            emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");           // r10 = this class's __debugInfo symbol (or 0)
            emitter.instruction("test r10, r10");                               // does the class define a run-time __debugInfo?
            emitter.instruction("jz __rt_obj_debuginfo_none");                  // the class dumps through its descriptor rows
        }
    }
    let entry_reg = nested_entry_reg(emitter);
    abi::store_at_offset(emitter, entry_reg, ENTRY);
    // FFI CData mirrors php-src's internal get_debug_info handler: an exception thrown there is
    // an ordinary catchable exception, and the var_dump walker prints the empty object header
    // before it propagates. Userland `__debugInfo()` keeps the uncatchable PHP 8.5 behavior.
    store_imm_slot(emitter, 1, GUARDED);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x11", "_ffi_cdata_class_id");    // resolve the FFI CData class id
            emitter.instruction("ldr x11, [x11]");                              // load the FFI CData class id (or -1)
            emitter.instruction("cmp x9, x11");                                 // is this object an FFI CData?
            emitter.instruction("b.eq __rt_obj_debuginfo_cdata");               // CData uses a local catch boundary
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r10", "_ffi_cdata_class_id");    // resolve the FFI CData class id
            emitter.instruction("cmp r9, QWORD PTR [r10]");                     // is this object an FFI CData?
            emitter.instruction("je __rt_obj_debuginfo_cdata");                 // CData uses a local catch boundary
        }
    }
    emit_value_indent(emitter, "__rt_obj_debuginfo_indented");
    emit_guard_push(emitter);
    emit_print_r_capture_save(emitter);
    abi::load_at_offset(emitter, arg0, OBJ);
    abi::load_at_offset(emitter, entry_reg, ENTRY);
    abi::emit_call_reg(emitter, entry_reg);                                     // invoke __debugInfo() with $this borrowed in the first argument
    abi::store_at_offset(emitter, result, OWNER);

    emitter.label("__rt_obj_debuginfo_void_check");
    // -- a method that returns nothing leaves no value in the result register: read PHP's null --
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::load_at_offset(emitter, "x9", OBJ);
            elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x9", "x9");
            abi::emit_symbol_address(emitter, "x10", "_class_debuginfo_void");  // resolve the returns-nothing flags
            emitter.instruction("ldrb w10, [x10, x9]");                         // w10 = 1 when this class's __debugInfo() returns nothing
            emitter.instruction("cbz w10, __rt_obj_debuginfo_classify");        // a value-returning method keeps its result
            emitter.instruction("mov x0, #0");                                  // no value: PHP sees null
            abi::store_at_offset(emitter, "x0", OWNER);
        }
        Arch::X86_64 => {
            abi::load_at_offset(emitter, "r9", OBJ);
            elephc_memoir::values::object_storage::emit_load_class_id(emitter, "r9", "r9");
            abi::emit_symbol_address(emitter, "r10", "_class_debuginfo_void");  // resolve the returns-nothing flags
            emitter.instruction("movzx r10d, BYTE PTR [r10 + r9]");             // r10 = 1 when this class's __debugInfo() returns nothing
            emitter.instruction("test r10d, r10d");                             // does the method return a value?
            emitter.instruction("jz __rt_obj_debuginfo_classify");              // a value-returning method keeps its result
            emitter.instruction("xor eax, eax");                                // no value: PHP sees null
            abi::store_at_offset(emitter, "rax", OWNER);
        }
    }
    emitter.label("__rt_obj_debuginfo_classify");

    // -- classify the owned result: null, concrete array, hash or boxed Mixed --
    crate::codegen_support::sentinels::emit_branch_if_null_container(
        emitter, result, scratch, "__rt_obj_debuginfo_null_raw",
    );
    abi::emit_call_label(emitter, "__rt_heap_kind");
    branch_if_heap_kind(emitter, elephc_memoir::layout::MIXED_KIND, "__rt_obj_debuginfo_boxed");
    branch_if_heap_kind(emitter, elephc_memoir::layout::ARRAY_KIND, "__rt_obj_debuginfo_indexed");
    branch_if_heap_kind(emitter, elephc_memoir::layout::HASH_KIND, "__rt_obj_debuginfo_hash");
    abi::emit_jump(emitter, "__rt_obj_debuginfo_invalid");

    emitter.label("__rt_obj_debuginfo_indexed");
    abi::load_at_offset(emitter, result, OWNER);
    abi::store_at_offset(emitter, result, CONT);
    store_value_tag_slot(emitter, elephc_memoir::ValueTag::INDEXED_ARRAY, TAG);
    abi::emit_jump(emitter, "__rt_obj_debuginfo_done");

    emitter.label("__rt_obj_debuginfo_hash");
    abi::load_at_offset(emitter, result, OWNER);
    abi::store_at_offset(emitter, result, CONT);
    store_value_tag_slot(emitter, elephc_memoir::ValueTag::ASSOC_ARRAY, TAG);
    abi::emit_jump(emitter, "__rt_obj_debuginfo_done");

    emitter.label("__rt_obj_debuginfo_boxed");
    abi::load_at_offset(emitter, result, OWNER);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");                          // result = inner tag, payload in the unbox low register
    let low = match emitter.target.arch { Arch::AArch64 => "x1", Arch::X86_64 => "rdi" };
    abi::store_at_offset(emitter, low, CONT);
    branch_if_value_tag(emitter, elephc_memoir::ValueTag::INDEXED_ARRAY, "__rt_obj_debuginfo_boxed_indexed");
    branch_if_value_tag(emitter, elephc_memoir::ValueTag::ASSOC_ARRAY, "__rt_obj_debuginfo_boxed_hash");
    branch_if_value_tag(emitter, elephc_memoir::ValueTag::NULL, "__rt_obj_debuginfo_null_boxed");
    abi::emit_jump(emitter, "__rt_obj_debuginfo_invalid");

    emitter.label("__rt_obj_debuginfo_boxed_indexed");
    store_value_tag_slot(emitter, elephc_memoir::ValueTag::INDEXED_ARRAY, TAG);
    abi::emit_jump(emitter, "__rt_obj_debuginfo_boxed_check");
    emitter.label("__rt_obj_debuginfo_boxed_hash");
    store_value_tag_slot(emitter, elephc_memoir::ValueTag::ASSOC_ARRAY, TAG);
    emitter.label("__rt_obj_debuginfo_boxed_check");
    abi::load_at_offset(emitter, result, CONT);
    crate::codegen_support::sentinels::emit_branch_if_null_container(
        emitter, result, scratch, "__rt_obj_debuginfo_null_boxed",
    );
    abi::emit_jump(emitter, "__rt_obj_debuginfo_done");

    // -- null results are an empty array; a raw null owns nothing, a boxed one still owns its cell --
    emitter.label("__rt_obj_debuginfo_null_raw");
    store_imm_slot(emitter, 0, OWNER);
    emitter.label("__rt_obj_debuginfo_null_boxed");
    store_imm_slot(emitter, 0, CONT);
    store_imm_slot(emitter, TAG_EMPTY as i64, TAG);
    emit_null_deprecation(emitter);

    // -- normal return: the call finished, so hand the guard back to the enclosing call --
    emitter.label("__rt_obj_debuginfo_done");
    // The FFI CData arm restores the capture at its own call site so classification can resume
    // the caller's print_r buffer; restoring here too would abort that just-restored buffer.
    abi::load_at_offset(emitter, result, GUARDED);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_obj_debuginfo_capture_restored");
    emit_print_r_capture_restore(emitter);
    emitter.label("__rt_obj_debuginfo_capture_restored");
    abi::load_at_offset(emitter, result, GUARDED);                              // did this call install the debugInfo guard?
    abi::emit_branch_if_int_result_zero(emitter, "__rt_obj_debuginfo_none");    // CData skipped both the push and the pop
    emit_guard_pop(emitter);
    emitter.label("__rt_obj_debuginfo_none");
    abi::load_at_offset(emitter, tag_reg, TAG);
    abi::load_at_offset(emitter, cont_reg, CONT);
    abi::load_at_offset(emitter, result, OWNER);
    abi::emit_frame_restore(emitter, FETCH_FRAME);
    abi::emit_return(emitter);

    // -- a non-array result: PHP's uncatchable `__debuginfo() must return an array` fatal --
    emitter.label("__rt_obj_debuginfo_invalid");
    emit_fatal_exit(emitter);

    // -- FFI CData: catch an escaping exception so the dump walker state can be restored --
    emitter.label("__rt_obj_debuginfo_cdata");
    emit_value_indent(emitter, "__rt_obj_debuginfo_cdata_indented");
    abi::load_at_offset(emitter, scratch, PREV_REF);
    abi::emit_store_reg_to_symbol(emitter, scratch, "_vd_ref_prefix", 0);       // no user code runs: hand the `&` marker straight back to the header
    store_imm_slot(emitter, 0, GUARDED);
    for (symbol, offset) in [
        ("_exc_handler_top", HANDLER),
        ("_exc_call_frame_top", HANDLER - 8),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::store_at_offset(emitter, result, offset);
    }
    abi::emit_frame_slot_address(emitter, result, HANDLER);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_handler_top", 0);
    abi::emit_frame_slot_address(emitter, arg0, HANDLER - TRY_HANDLER_JMP_BUF_OFFSET);
    emitter.save_exception_handler();                                           // capture an exception from the CData internal handler
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_obj_debuginfo_cdata_caught");
    emit_print_r_capture_save(emitter);
    abi::load_at_offset(emitter, arg0, OBJ);
    abi::load_at_offset(emitter, entry_reg, ENTRY);
    abi::emit_call_reg(emitter, entry_reg);                                     // invoke CData __debugInfo() through the local boundary
    abi::store_at_offset(emitter, result, OWNER);
    for (symbol, offset) in [
        ("_exc_handler_top", HANDLER),
        ("_exc_call_frame_top", HANDLER - 8),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::load_at_offset(emitter, result, offset);
        abi::emit_store_reg_to_symbol(emitter, result, symbol, 0);
    }
    emit_print_r_capture_restore(emitter);
    abi::load_at_offset(emitter, result, OWNER);                                // restore the returned container after the capture restore
    abi::emit_jump(emitter, "__rt_obj_debuginfo_classify");

    emitter.label("__rt_obj_debuginfo_cdata_caught");
    for (symbol, offset) in [
        ("_exc_handler_top", HANDLER),
        ("_exc_call_frame_top", HANDLER - 8),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ] {
        abi::load_at_offset(emitter, result, offset);
        abi::emit_store_reg_to_symbol(emitter, result, symbol, 0);
    }
    emit_print_r_capture_restore(emitter);
    abi::emit_call_label(emitter, "__rt_vd_seen_pop");                          // the walker pushed this object before the fetch
    // The exception leaves the dump: a later var_dump() must not inherit debug_zval_dump()'s
    // mode. A dump nested in a `__debugInfo()` that catches it gets its caller's mode back
    // from that call's `emit_guard_pop`.
    abi::emit_store_zero_to_symbol(emitter, "_vd_zval", 0);
    abi::emit_store_zero_to_symbol(emitter, "_vd_zref", 0);
    abi::emit_jump(emitter, "__rt_throw_current");                              // rethrow to the enclosing PHP catch


}

/// Writes the indent `var_dump()` prints ahead of a nested object before it fetches the debug info.
///
/// php-src pads the value line first and only then asks the object for its properties, so output
/// written by `__debugInfo()` continues that line, and so does a fatal report from it. The header
/// written after the call then starts at the current column (see `__rt_vd_debuginfo_object`).
/// The flag parked in `PREV_REF` selects the indent (1 = var_dump, 0 = print_r); the slot then keeps
/// the pending `&` marker, which is cleared so a dump inside the method cannot print it.
fn emit_value_indent(emitter: &mut Emitter, skip_label: &str) {
    let scratch = abi::secondary_scratch_reg(emitter);
    let result = abi::int_result_reg(emitter);
    abi::load_at_offset(emitter, result, PREV_REF);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_vd_ref_prefix", 0);
    abi::store_at_offset(emitter, scratch, PREV_REF);
    abi::emit_store_zero_to_symbol(emitter, "_vd_ref_prefix", 0);
    abi::emit_branch_if_int_result_zero(emitter, skip_label);
    abi::emit_call_label(emitter, "__rt_vd_pad");
    emitter.label(skip_label);
}

/// Arms `_debuginfo_guard` for the `__debugInfo()` call.
///
/// The guard is `_exc_handler_top | 1` (never zero), so `__rt_throw_current` can tell an
/// exception that escapes the method from one caught by a `try` inside it. The caller's guard
/// (a dump nested in another `__debugInfo()`) is kept in `PREV_GUARD`, and `_debuginfo_call_line`
/// in `PREV_LINE`, so an enclosing `__debugInfo()` that throws or returns a non-array after a
/// nested dump still names the outer dump call.
/// The `debug_zval_dump()` mode (`_vd_zval`) and its pending reference count (`_vd_zref`) are
/// kept in `PREV_ZVAL`/`PREV_ZREF` and cleared, so a dump inside the method selects its own
/// mode and the caller's dump resumes with its own.
fn emit_guard_push(emitter: &mut Emitter) {
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_debuginfo_guard", 0);
    abi::store_at_offset(emitter, scratch, PREV_GUARD);
    elephc_memoir::exception_state::HANDLER_CHAIN.emit_load(emitter, scratch);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("orr {scratch}, {scratch}, #1")), // tag the top so an empty handler stack is still non-zero
        Arch::X86_64 => emitter.instruction(&format!("or {scratch}, 1")),       // tag the top so an empty handler stack is still non-zero
    }
    abi::emit_store_reg_to_symbol(emitter, scratch, "_debuginfo_guard", 0);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_debuginfo_call_line", 0);
    abi::store_at_offset(emitter, scratch, PREV_LINE);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_php_diagnostic_line", 0);
    abi::emit_store_reg_to_symbol(emitter, scratch, "_debuginfo_call_line", 0); // the dump call's line: the user method's own calls overwrite the diagnostic line before a fatal can name it
    for (offset, symbol) in [(PREV_ZVAL, "_vd_zval"), (PREV_ZREF, "_vd_zref")] {
        abi::emit_load_symbol_to_reg(emitter, scratch, symbol, 0);
        abi::store_at_offset(emitter, scratch, offset);
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
}


const CAPTURE_FIELDS: [(CaptureField, usize); 4] = [
    (CaptureField::Buffer, SAVE_PTR),
    (CaptureField::Capacity, SAVE_CAP),
    (CaptureField::Length, SAVE_LEN),
    (CaptureField::Mode, SAVE_MODE),
];

/// Moves an in-flight print_r capture out of the way while `__debugInfo()` runs.
///
/// Moves an outer print_r capture aside so PHP hooks can echo or start nested captures.
fn emit_print_r_capture_save(emitter: &mut Emitter) {
    capture_buffer::emit_save_state(emitter, &CAPTURE_FIELDS);
}

/// Puts back the print_r capture parked by `emit_print_r_capture_save` after a normal return.
fn emit_print_r_capture_restore(emitter: &mut Emitter) {
    let scratch = abi::int_result_reg(emitter);
    capture_buffer::emit_restore_state(emitter, &CAPTURE_FIELDS, scratch);
}

/// Restores the caller's `_debuginfo_guard`, pending `&` marker, `_debuginfo_call_line`,
/// `_vd_zval` and `_vd_zref` after a normal return from `__debugInfo()`.
fn emit_guard_pop(emitter: &mut Emitter) {
    let scratch = abi::secondary_scratch_reg(emitter);
    for (offset, symbol) in [(PREV_GUARD, "_debuginfo_guard"), (PREV_REF, "_vd_ref_prefix"),
        (PREV_LINE, "_debuginfo_call_line"), (PREV_ZVAL, "_vd_zval"), (PREV_ZREF, "_vd_zref")] {
        abi::load_at_offset(emitter, scratch, offset);
        abi::emit_store_reg_to_symbol(emitter, scratch, symbol, 0);
    }
}

/// Emits PHP's `Returning null from C::__debugInfo() is deprecated` diagnostic.
///
/// The class name comes from the dense `_class_name_entries` table (the one
/// `get_class()` reads); an out-of-range id prints an empty name.
fn emit_null_deprecation(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x1", "_debuginfo_null_prefix");
            emitter.instruction(&format!("mov x2, #{}", DEBUGINFO_NULL_PREFIX.len())); // prefix byte length
            abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
            abi::load_at_offset(emitter, "x11", OBJ);
            elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x11", "x11");
            elephc_memoir::values::class_metadata::emit_load_class_name_count(emitter, "x10"); // load the number of named class ids
            emitter.instruction("cmp x11, x10");                                // is the class id within the name table?
            emitter.instruction("b.hs __rt_obj_debuginfo_anon");                // an unknown class id prints no name
            elephc_memoir::values::class_metadata::emit_class_name_table_address(emitter, "x12");
            elephc_memoir::values::class_metadata::emit_class_name_row_address(emitter, "x12", "x12", "x11", "x13");
            elephc_memoir::values::class_metadata::emit_load_class_name_pair(emitter, "x1", "x2", "x12");
            emitter.instruction("b __rt_obj_debuginfo_named");                  // emit the resolved name
            emitter.label("__rt_obj_debuginfo_anon");
            elephc_memoir::values::class_metadata::emit_missing_class_name_address(emitter, "x1"); // fall back to the empty class-name slot
            emitter.instruction("mov x2, #0");                                  // a zero-length fragment adds nothing
            emitter.label("__rt_obj_debuginfo_named");
            abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
            abi::emit_symbol_address(emitter, "x1", "_debuginfo_null_suffix");
            emitter.instruction(&format!("mov x2, #{}", DEBUGINFO_NULL_SUFFIX.len())); // suffix byte length
            abi::emit_call_label(emitter, "__rt_diag_warning");
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "rdi", "_debuginfo_null_prefix");
            emitter.instruction(&format!("mov esi, {}", DEBUGINFO_NULL_PREFIX.len())); // prefix byte length
            abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
            abi::load_at_offset(emitter, "r11", OBJ);
            elephc_memoir::values::object_storage::emit_load_class_id(emitter, "r11", "r11");
            elephc_memoir::values::class_metadata::emit_load_class_name_count(emitter, "r10");
            emitter.instruction("cmp r11, r10");                                // is the class id within the name table?
            emitter.instruction("jae __rt_obj_debuginfo_anon");                 // an unknown class id prints no name
            elephc_memoir::values::class_metadata::emit_class_name_table_address(emitter, "r10");
            elephc_memoir::values::class_metadata::emit_class_name_row_address(emitter, "r10", "r10", "r11", "r9");
            elephc_memoir::values::class_metadata::emit_load_class_name_pair(emitter, "rdi", "rsi", "r10");
            emitter.instruction("jmp __rt_obj_debuginfo_named");                // emit the resolved name
            emitter.label("__rt_obj_debuginfo_anon");
            elephc_memoir::values::class_metadata::emit_missing_class_name_address(emitter, "rdi"); // fall back to the empty class-name slot
            emitter.instruction("xor esi, esi");                                // a zero-length fragment adds nothing
            emitter.label("__rt_obj_debuginfo_named");
            abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
            abi::emit_symbol_address(emitter, "rdi", "_debuginfo_null_suffix");
            emitter.instruction(&format!("mov esi, {}", DEBUGINFO_NULL_SUFFIX.len())); // suffix byte length
            abi::emit_call_label(emitter, "__rt_diag_warning");
        }
    }
}

/// Writes PHP's `__debuginfo() must return an array` fatal and exits with status 255 (never returns).
///
/// A nested `var_dump` value's indent was written before the call; the shared
/// `__rt_debuginfo_fatal` drains the output buffers and prints the text with its location.
fn emit_fatal_exit(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("b __rt_debuginfo_fatal");                      // flush, print the fatal with its location, exit 255
        }
        Arch::X86_64 => {
            emitter.instruction("and rsp, -16");                                // realign the stack for the C-ABI flush; this path never returns
            emitter.instruction("jmp __rt_debuginfo_fatal");                    // flush, print the fatal with its location, exit 255
        }
    }
}

/// Register that holds the indirect `__debugInfo` entry address across the call.
fn nested_entry_reg(emitter: &Emitter) -> &'static str {
    match emitter.target.arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    }
}

/// Shared prologue of the two renderers: stores the arguments, runs the fetch
/// helper and spills its owner/container/tag triple; branches to `none_label`
/// (with the result register zeroed) when the class has no run-time `__debugInfo()`.
fn emit_render_prologue(emitter: &mut Emitter, with_base: bool, none_label: &str) {
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(emitter.target, 1);
    let cont_reg = arg1;
    let tag_reg = abi::int_arg_reg_name(emitter.target, 2);
    abi::emit_frame_prologue(emitter, FRAME);
    abi::store_at_offset(emitter, arg0, OBJ);
    if with_base {
        abi::store_at_offset(emitter, arg1, BASE);
    }
    abi::emit_load_int_immediate(emitter, arg1, i64::from(!with_base));         // var_dump: the fetch writes the value indent before the call
    abi::load_at_offset(emitter, arg0, OBJ);
    abi::emit_call_label(emitter, "__rt_obj_debuginfo_fetch");
    abi::store_at_offset(emitter, result, OWNER);
    abi::store_at_offset(emitter, cont_reg, CONT);
    abi::store_at_offset(emitter, tag_reg, TAG);
    abi::emit_reg_move(emitter, result, tag_reg);
    abi::emit_branch_if_int_result_zero(emitter, none_label);
}

/// Releases the owner kept by the fetch helper and returns 1 ("handled").
fn emit_render_epilogue(emitter: &mut Emitter, none_label: &str) {
    let result = abi::int_result_reg(emitter);
    abi::load_at_offset(emitter, result, OWNER);
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::emit_load_int_immediate(emitter, result, 1);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
    emitter.label(none_label);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// `__rt_vd_debuginfo_object`: render an object through its run-time `__debugInfo()`.
///
/// Input: AArch64 x0 / x86_64 rdi = object pointer, already on the `_vd_seen` stack.
/// Output: result register = 1 when the whole `object(C)#N (n) { ... }` block was
/// written, 0 when the class has no run-time `__debugInfo()` (nothing written).
pub(crate) fn emit_vd_debuginfo_object(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(emitter.target, 1);

    emitter.blank();
    emitter.comment("--- runtime: vd_debuginfo_object ---");
    emitter.label_global("__rt_vd_debuginfo_object");
    emit_render_prologue(emitter, false, "__rt_vd_debuginfo_none");

    // -- header: the entry count of the returned array replaces the property count --
    // The tag test uses the result register, which aliases the first argument on AArch64,
    // so the object pointer is loaded only after the branch.
    abi::load_at_offset(emitter, result, TAG);
    branch_if_fetch_sentinel(emitter, TAG_EMPTY, "__rt_vd_debuginfo_empty");
    abi::load_at_offset(emitter, arg1, CONT);
    elephc_memoir::values::container_header::emit_load_count(emitter, arg1, arg1);
    abi::emit_jump(emitter, "__rt_vd_debuginfo_header");
    emitter.label("__rt_vd_debuginfo_empty");
    abi::emit_load_int_immediate(emitter, arg1, 0);
    emitter.label("__rt_vd_debuginfo_header");
    // The fetch already wrote the indent, so the header pads by zero (still printing a `&` marker).
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_vd_indent", 0);
    abi::store_at_offset(emitter, scratch, INDENT);
    abi::emit_store_zero_to_symbol(emitter, "_vd_indent", 0);
    abi::load_at_offset(emitter, arg0, OBJ);
    abi::emit_call_label(emitter, "__rt_var_dump_open_object_n");
    abi::load_at_offset(emitter, scratch, INDENT);
    abi::emit_store_reg_to_symbol(emitter, scratch, "_vd_indent", 0);
    abi::emit_call_label(emitter, "__rt_vd_indent_push");

    // -- body: the array's entries at one level deeper, then the closing brace --
    abi::load_at_offset(emitter, result, TAG);
    branch_if_value_tag(
        emitter,
        elephc_memoir::ValueTag::INDEXED_ARRAY,
        "__rt_vd_debuginfo_indexed",
    );
    branch_if_value_tag(
        emitter,
        elephc_memoir::ValueTag::ASSOC_ARRAY,
        "__rt_vd_debuginfo_hash",
    );
    abi::emit_jump(emitter, "__rt_vd_debuginfo_close");
    emitter.label("__rt_vd_debuginfo_indexed");
    abi::load_at_offset(emitter, arg0, CONT);
    abi::emit_call_label(emitter, "__rt_var_dump_indexed");
    abi::emit_jump(emitter, "__rt_vd_debuginfo_close");
    emitter.label("__rt_vd_debuginfo_hash");
    abi::load_at_offset(emitter, arg0, CONT);
    abi::emit_call_label(emitter, "__rt_var_dump_hash");
    emitter.label("__rt_vd_debuginfo_close");
    abi::emit_call_label(emitter, "__rt_vd_indent_pop");
    abi::emit_call_label(emitter, "__rt_var_dump_close_container");
    emit_render_epilogue(emitter, "__rt_vd_debuginfo_none");
}

/// `__rt_pr_debuginfo_object`: render an object body through its run-time `__debugInfo()`.
///
/// Input: AArch64 x0 / x86_64 rdi = object pointer (already on the `_vd_seen`
/// stack, `C Object\n` header written), arg1 = paren base indent. Output: result
/// register = 1 when the `<base>(\n ... <base>)\n` body was written, 0 when the
/// class has no run-time `__debugInfo()` (nothing written).
pub(crate) fn emit_pr_debuginfo_object(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(emitter.target, 1);

    emitter.blank();
    emitter.comment("--- runtime: pr_debuginfo_object ---");
    emitter.label_global("__rt_pr_debuginfo_object");
    emit_render_prologue(emitter, true, "__rt_pr_debuginfo_none");

    abi::load_at_offset(emitter, result, TAG);
    branch_if_value_tag(
        emitter,
        elephc_memoir::ValueTag::INDEXED_ARRAY,
        "__rt_pr_debuginfo_indexed",
    );
    branch_if_value_tag(
        emitter,
        elephc_memoir::ValueTag::ASSOC_ARRAY,
        "__rt_pr_debuginfo_hash",
    );
    // -- a null result is an empty array: just the parentheses --
    abi::load_at_offset(emitter, arg0, BASE);
    abi::emit_call_label(emitter, "__rt_print_r_open");
    abi::load_at_offset(emitter, arg0, BASE);
    abi::emit_call_label(emitter, "__rt_print_r_close");
    abi::emit_jump(emitter, "__rt_pr_debuginfo_release");
    emitter.label("__rt_pr_debuginfo_indexed");
    abi::load_at_offset(emitter, arg0, CONT);
    abi::load_at_offset(emitter, arg1, BASE);
    abi::emit_call_label(emitter, "__rt_print_r_indexed");
    abi::emit_jump(emitter, "__rt_pr_debuginfo_release");
    emitter.label("__rt_pr_debuginfo_hash");
    abi::load_at_offset(emitter, arg0, CONT);
    abi::load_at_offset(emitter, arg1, BASE);
    abi::emit_call_label(emitter, "__rt_print_r_hash");
    emitter.label("__rt_pr_debuginfo_release");
    emit_render_epilogue(emitter, "__rt_pr_debuginfo_none");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits the fetch helper and both renderers with the same contract:
    /// table probe, throw guard, indirect call, heap-kind classification, a fatal exit on a
    /// bad result, the null deprecation and a release of the owned return after the walk.
    #[test]
    fn debug_info_helpers_emit_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_obj_debuginfo_fetch(&mut emitter);
            emit_vd_debuginfo_object(&mut emitter);
            emit_pr_debuginfo_object(&mut emitter);
            let asm = emitter.output();
            let (fetch, renderers) = asm.split_once("__rt_vd_debuginfo_object:").unwrap();
            assert!(fetch.contains("_class_debuginfo_ptrs"), "{name}");
            assert!(fetch.find("_class_debuginfo_ptrs").unwrap() < fetch.find("__rt_heap_kind").unwrap(), "{name}");
            assert!(fetch.contains("__rt_mixed_unbox"), "{name}");
            assert!(fetch.contains("__rt_debuginfo_fatal"), "{name}");
            // The FFI CData arm deliberately catches and rethrows from its internal-handler
            // style __debugInfo(); the userland arm must stay on the uncatchable guard path.
            let userland = fetch
                .split_once("__rt_obj_debuginfo_cdata")
                .map_or(fetch, |(before, _)| before);
            assert!(!userland.contains("__rt_throw_current"), "{name}");
            assert!(fetch.contains("_debuginfo_null_prefix") && fetch.contains("_debuginfo_null_suffix"), "{name}");
            assert!(fetch.contains("_debuginfo_guard") && fetch.contains(elephc_memoir::exception_state::HANDLER_CHAIN.symbol()), "{name}");
            assert!(!fetch.contains(elephc_memoir::exception_state::CALL_FRAME_CHAIN.symbol()), "{name}");
            assert!(fetch.contains("_print_r_mode") && fetch.contains("_print_r_ptr"), "{name}");
            assert!(renderers.contains("__rt_var_dump_open_object_n"), "{name}");
            assert!(renderers.contains("__rt_print_r_hash"), "{name}");
            assert_eq!(renderers.matches("__rt_decref_any").count(), 2, "{name}");
        }
    }

    /// Parking a capture transfers all four globals without allocating or copying its bytes.
    #[test]
    fn print_r_capture_save_transfers_owner_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_print_r_capture_save(&mut emitter);
            emit_print_r_capture_restore(&mut emitter);
            let asm = emitter.output();
            for symbol in ["_print_r_ptr", "_print_r_cap", "_print_r_off", "_print_r_mode"] {
                assert!(asm.matches(symbol).count() >= 3, "{name}: {symbol}");
            }
            assert!(asm.contains("__rt_pr_abort"), "{name}");
            assert!(!asm.contains("malloc") && !asm.contains("memcpy"), "{name}");
        }
    }
}
