//! Purpose:
//! Authenticates managed scalar cells before a direct release callback.
//!
//! Called from:
//! - The compiler cleanup adapter before installing an exception handler.
//!
//! Key details:
//! - The host supplies only tags whose values own no children.
//! - Rejected callbacks or storage keep the host protected path; GC dispatch remains unchanged.

use crate::{abi, Arch, Emitter, SCALAR_VALUE_TAGS, ValueTag};

/// Label where the host installs its protected cleanup boundary.
pub const PROTECTED: &str = "__rt_cleanup_invoke_protected";
/// Label for the authenticated release of a value with no child ownership.
pub const DIRECT: &str = "__rt_cleanup_invoke_direct";

/// Selects direct or protected retirement for a statically valid local Mixed owner.
pub fn emit_local_retirement_gate(
    emitter: &mut impl Emitter,
    value: &str,
    tag: &str,
    direct: &str,
    protected: &str,
    empty: &str,
) {
    // The unsigned upper-bound check admits the full contiguous range without changing the tag.
    const _: () = assert!(SCALAR_VALUE_TAGS.first().raw() == 0);
    crate::layout::emit_branch_if_null_container(emitter, value, tag, empty);
    abi::emit_load_from_address(emitter, tag, value, 0);
    crate::emit_compare_value_tag(emitter, tag, SCALAR_VALUE_TAGS.last());
    let (in_range, equal) = match emitter.arch() {
        Arch::AArch64 => ("b.ls", "b.eq"),
        Arch::X86_64 => ("jbe", "je"),
    };
    emitter.instruction(&format!("{in_range} {direct}"));                    // contiguous child-free scalar tags
    crate::emit_compare_value_tag(emitter, tag, ValueTag::NULL);                // null is the child-free tag outside that range
    emitter.instruction(&format!("{equal} {direct}"));                        // all other tags use protected retirement
    abi::emit_jump(emitter, protected);
}

/// Emits a conservative scalar gate, then resumes the existing protected path on rejection.
pub fn emit_fast_path(emitter: &mut impl Emitter, scalar_tags: &[ValueTag]) {
    match emitter.arch() {
        Arch::AArch64 => emit_aarch64_gate(emitter, scalar_tags),
        Arch::X86_64 => emit_x86_gate(emitter, scalar_tags),
    }

    // -- proved values cannot call PHP, so retain the original exception state --
    emitter.label(DIRECT);
    abi::emit_frame_prologue(emitter, 16);
    let result = abi::int_result_reg(emitter);
    let callback = if emitter.arch() == Arch::AArch64 { "x9" } else { "r11" };
    abi::emit_reg_move(emitter, callback, abi::int_arg_reg_name(emitter, 0));
    let payload = abi::int_arg_reg_name(emitter, 1);
    abi::emit_reg_move(emitter, result, payload);
    if emitter.arch() == Arch::X86_64 {
        emitter.instruction("mov rdi, rax");                                    // preserve the dispatcher's native and C unary conventions
    }
    abi::emit_call_reg(emitter, callback);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
    emitter.label(PROTECTED);
}

/// Validates the AAPCS64 callback and payload without changing any incoming argument.
fn emit_aarch64_gate(emitter: &mut impl Emitter, scalar_tags: &[ValueTag]) {
    // -- authenticate the only release entry with a proven scalar path --
    abi::emit_symbol_address(emitter, "x9", "__rt_decref_any");
    emitter.instruction("cmp x0, x9");                                          // arbitrary cleanup callbacks retain their exception boundary
    emitter.instruction(&format!("b.ne {}", super::empty_array::CANDIDATE));    // other callbacks need their own proof before any header read

    // -- require a live managed Mixed cell before reading its runtime tag --
    crate::heap_kind::emit_branch_register_outside_heap(
        emitter,
        "x1",
        "x9",
        "x10",
        crate::heap_kind::HeapStart::Payload,
        PROTECTED,
    );
    emitter.instruction("ldr w10, [x1, #-12]");                                 // inspect real ownership without changing the refcount
    emitter.instruction(&format!("cbz w10, {PROTECTED}"));                      // freed or doomed cells retain the ordinary dispatch path
    emitter.instruction("ldr w10, [x1, #-16]");                                 // confirm storage can contain the complete Mixed cell
    emitter.instruction("cmp w10, #24");                                        // current boxed cells contain three words
    emitter.instruction(&format!("b.lo {PROTECTED}"));                          // malformed or older short cells do not use this optimization
    emitter.instruction("ldr x10, [x1, #-8]");                                  // load storage kind while retaining all collector flags
    crate::heap_kind::emit_extract_kind_byte(emitter, "x10", "x10");
    crate::heap_kind::emit_compare_kind(emitter, "x10", crate::layout::MIXED_KIND); // only a Mixed cell has the runtime tag inspected below
    emitter.instruction(&format!("b.ne {PROTECTED}"));                          // containers, objects, strings and reference cells stay protected
    emitter.instruction("ldr x10, [x1]");                                       // borrow the canonical runtime value tag
    for &tag in scalar_tags {
        crate::emit_compare_value_tag(emitter, "x10", tag);                    // admit only PHP scalar tags with no child ownership
        emitter.instruction(&format!("b.eq {DIRECT}"));                         // the original decref dispatcher can release this cell without PHP callbacks
    }
    emitter.instruction(&format!("b {PROTECTED}"));                             // unknown and heap-backed tags keep full exception protection
}

/// Validates System V inputs while preserving the callback, payload and pending-owner address.
fn emit_x86_gate(emitter: &mut impl Emitter, scalar_tags: &[ValueTag]) {
    // -- authenticate the exact native release callback --
    abi::emit_symbol_address(emitter, "r9", "__rt_decref_any");
    emitter.instruction("cmp rdi, r9");                                         // arbitrary callbacks cannot inherit the scalar release proof
    emitter.instruction(&format!("jne {}", super::empty_array::CANDIDATE));     // other callbacks need their own proof before any header read

    // -- validate the payload header without changing the incoming arguments --
    crate::heap_kind::emit_branch_register_outside_heap(
        emitter,
        "rsi",
        "r9",
        "r10",
        crate::heap_kind::HeapStart::Payload,
        PROTECTED,
    );
    emitter.instruction("cmp DWORD PTR [rsi - 12], 0");                         // inspect the actual owner count
    emitter.instruction(&format!("je {PROTECTED}"));                            // freed and collector-doomed cells retain the original dispatcher
    emitter.instruction("cmp DWORD PTR [rsi - 16], 24");                        // require the complete three-word Mixed storage
    emitter.instruction(&format!("jb {PROTECTED}"));                            // short or invalid storage cannot be interpreted as a current cell
    emitter.instruction("mov r10, QWORD PTR [rsi - 8]");                        // preserve storage kind and collector flags while authenticating the marker
    emitter.instruction("mov r11, r10");                                        // keep the complete kind word for the low-byte check
    emitter.instruction("shr r11, 32");                                         // isolate the x86 managed-heap marker
    emitter.instruction(&format!("cmp r11, {}", crate::layout::X86_64_HEAP_MAGIC_HI32)); // reject foreign headers inside the managed address range
    emitter.instruction(&format!("jne {PROTECTED}"));                           // only stamped native allocations can qualify
    crate::heap_kind::emit_extract_kind_byte(emitter, "r10d", "r10d");
    crate::heap_kind::emit_compare_kind(emitter, "r10d", crate::layout::MIXED_KIND); // only Mixed storage begins with this value-tag layout
    emitter.instruction(&format!("jne {PROTECTED}"));                           // all other heap kinds remain protected
    emitter.instruction("mov r10, QWORD PTR [rsi]");                            // borrow the current runtime tag before releasing the cell
    for &tag in scalar_tags {
        crate::emit_compare_value_tag(emitter, "r10", tag);                    // admit only scalars that cannot own a throwing child
        emitter.instruction(&format!("je {DIRECT}"));                           // use the same decref semantics without a fresh jump buffer
    }
    emitter.instruction(&format!("jmp {PROTECTED}"));                           // strings, resources, containers and unknown tags stay protected
}
