//! Purpose:
//! Emits the runtime helpers that turn the shared `var_dump` renderers into
//! `debug_zval_dump()`: `__rt_vd_owner_count`, `__rt_vd_refcount_open`,
//! `__rt_vd_string_note`, `__rt_vd_open_brace`, `__rt_vd_mark_reference`,
//! `__rt_var_dump_reference` and `__rt_var_dump_emit_resource_line`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - The string, container, object, `Closure`, resource and reference paths of
//!   `super::var_dump_walk` and `super::var_dump_object`.
//!
//! Key details:
//! - `_vd_zval` is 1 while `debug_zval_dump()` renders a value and 0 otherwise. With 0 every
//!   helper writes exactly what `var_dump()` writes, so both builtins share one renderer.
//! - PHP 8.5's annotations: a string ends ` refcount(N)` or ` interned`; an array header ends
//!   `) packed refcount(N){` (keys `0..n-1` in order, whether elephc stores an indexed array
//!   or a hash; PHP also keeps ascending keys with gaps packed, which needs its insertion
//!   history), `) refcount(N){` (any other array) or `) interned {` (an empty array, which
//!   PHP shares as one immutable value);
//!   an object or `Closure` header ends `) refcount(N){`; a resource line ends ` refcount(N)`;
//!   a reference renders `reference refcount(N) {`, its value one level deeper, then `}`.
//! - A count is the 32-bit word at `ptr - 12` of an exact live allocation base of the managed
//!   heap (checked against `_heap_live_bases`, so an interior byte view never reads a forged
//!   header). A hash subtracts its internal pins, as copy-on-write does. A value outside the
//!   heap (a literal string, the scratch buffer) prints `interned`; a literal stored in a
//!   variable or an array first is a heap copy and prints its count.
//! - The counts are elephc's own. A by-value argument shares the caller's value without
//!   adding an owner, so they are usually one lower than PHP's, which counts the parameter.
//!   A resource that is not boxed has no counter and reports 1; a boxed one reports its box.
//! - A reference entry publishes its cell's owner count in `_vd_zref` through
//!   `__rt_vd_mark_reference`; `__rt_var_dump_value` consumes it on entry and renders the
//!   wrapper through `__rt_var_dump_reference`.

use crate::codegen_support::abi;
use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Length of `" refcount("`, the `_vd_refcount_prefix` literal.
const REFCOUNT_PREFIX_LEN: i64 = 10;
/// Length of `" interned {\n"`, the `_vd_interned` literal; its first 9 bytes are the string form.
const INTERNED_BRACE_LEN: i64 = 12;
/// Length of `" interned"`, the string annotation inside `_vd_interned`.
const INTERNED_LEN: i64 = 9;
/// Length of `" packed"`, the `_vd_packed` literal.
const PACKED_LEN: i64 = 7;
/// Length of `"){\n"`, the `_vd_zval_brace` literal; its first byte is the lone `)`.
const ZVAL_BRACE_LEN: i64 = 3;
/// Length of `"reference"`, the `_vd_reference_word` literal.
const REFERENCE_WORD_LEN: i64 = 9;
/// Length of `"resource("`, the `_vd_resource_prefix` literal.
const RESOURCE_PREFIX_LEN: i64 = 9;
/// Length of `") of type ("`, the `_vd_resource_mid` literal.
const RESOURCE_MID_LEN: i64 = 11;

/// `__rt_vd_owner_count`: reads the owner count of a managed heap value.
///
/// Input: AArch64 x0 / x86_64 rdi = value pointer.
/// Output: AArch64 x0 / x86_64 rax = owner count, and AArch64 x1 / x86_64 rdx = heap kind;
/// both are 0 for a pointer that is not an exact live allocation base.
/// Leaf helper; clobbers x9-x13 (x86_64: rcx, r8-r10).
pub fn emit_vd_owner_count(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: vd_owner_count ---");
    emitter.label_global("__rt_vd_owner_count");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("test dil, 7");                                     // allocation bases are 8-byte aligned
        emitter.instruction("jnz __rt_vd_owner_count_none");                    // a misaligned pointer is no heap base
        abi::emit_symbol_address(emitter, "r8", "_heap_buf");
        emitter.instruction("mov r9, rdi");                                     // copy the pointer before deriving its heap offset
        emitter.instruction("sub r9, r8");                                      // heap-relative byte offset (wraps high below the heap)
        emitter.instruction("cmp r9, 16");                                      // the first payload follows a 16-byte header
        emitter.instruction("jb __rt_vd_owner_count_none");                     // no payload starts this low
        abi::emit_symbol_address(emitter, "r8", "_heap_off");
        emitter.instruction("cmp r9, QWORD PTR [r8]");                          // is the offset inside the bump extent?
        emitter.instruction("jae __rt_vd_owner_count_none");                    // outside the heap: static or foreign data
        emitter.instruction("mov r10, r9");                                     // offset → bitmap byte index
        emitter.instruction("shr r10, 6");                                      // one bitmap byte covers 64 heap bytes
        abi::emit_symbol_address(emitter, "r8", "_heap_live_bases");
        emitter.instruction("movzx r10d, BYTE PTR [r8 + r10]");                 // load the bitmap byte that owns this granule
        emitter.instruction("mov rcx, r9");                                     // offset → granule bit index
        emitter.instruction("shr rcx, 3");                                      // one bit per 8-byte granule
        emitter.instruction("and ecx, 7");                                      // bit within the bitmap byte
        emitter.instruction("shr r10d, cl");                                    // move this granule's bit to bit 0
        emitter.instruction("test r10d, 1");                                    // is this an exact live allocation base?
        emitter.instruction("jz __rt_vd_owner_count_none");                     // interior views and freed blocks carry no count
        emitter.instruction("movzx edx, BYTE PTR [rdi - 8]");                   // uniform heap kind from the header's kind word
        emitter.instruction("test edx, edx");                                   // kind 0 is a raw helper buffer
        emitter.instruction("jz __rt_vd_owner_count_none");                     // raw buffers are not PHP values
        emitter.instruction("mov eax, DWORD PTR [rdi - 12]");                   // 32-bit reference count from the header
        emitter.instruction("cmp edx, 3");                                      // is it a hash?
        emitter.instruction("jne __rt_vd_owner_count_done");                    // other kinds count every owner
        emitter.instruction("sub rax, QWORD PTR [rdi + 48]");                   // a hash's pins are internal roots, not PHP owners
        emitter.label("__rt_vd_owner_count_done");
        emitter.instruction("ret");                                             // count in rax, kind in rdx
        emitter.label("__rt_vd_owner_count_none");
        emitter.instruction("xor eax, eax");                                    // no counter
        emitter.instruction("xor edx, edx");                                    // no heap kind
        emitter.instruction("ret");                                             // report an uncounted value
        return;
    }

    emitter.instruction("tst x0, #7");                                          // allocation bases are 8-byte aligned
    emitter.instruction("b.ne __rt_vd_owner_count_none");                       // a misaligned pointer is no heap base
    abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("sub x10, x0, x9");                                     // heap-relative byte offset (wraps high below the heap)
    emitter.instruction("cmp x10, #16");                                        // the first payload follows a 16-byte header
    emitter.instruction("b.lo __rt_vd_owner_count_none");                       // no payload starts this low
    abi::emit_symbol_address(emitter, "x11", "_heap_off");
    emitter.instruction("ldr x11, [x11]");                                      // current bump extent
    emitter.instruction("cmp x10, x11");                                        // is the offset inside the bump extent?
    emitter.instruction("b.hs __rt_vd_owner_count_none");                       // outside the heap: static or foreign data
    emitter.instruction("lsr x12, x10, #6");                                    // one bitmap byte covers 64 heap bytes
    abi::emit_symbol_address(emitter, "x11", "_heap_live_bases");
    emitter.instruction("ldrb w12, [x11, x12]");                                // load the bitmap byte that owns this granule
    emitter.instruction("lsr x13, x10, #3");                                    // one bit per 8-byte granule
    emitter.instruction("and x13, x13, #7");                                    // bit within the bitmap byte
    emitter.instruction("lsr w12, w12, w13");                                   // move this granule's bit to bit 0
    emitter.instruction("tbz w12, #0, __rt_vd_owner_count_none");               // interior views and freed blocks carry no count
    emitter.instruction("ldrb w1, [x0, #-8]");                                  // uniform heap kind from the header's kind word
    emitter.instruction("cbz w1, __rt_vd_owner_count_none");                    // raw helper buffers are not PHP values
    emitter.instruction("ldr w9, [x0, #-12]");                                  // 32-bit reference count from the header
    emitter.instruction("cmp x1, #3");                                          // is it a hash?
    emitter.instruction("b.ne __rt_vd_owner_count_done");                       // other kinds count every owner
    emitter.instruction("ldr x10, [x0, #48]");                                  // the hash's internal pins
    emitter.instruction("sub x9, x9, x10");                                     // pins are internal roots, not PHP owners
    emitter.label("__rt_vd_owner_count_done");
    emitter.instruction("mov x0, x9");                                          // count in x0, kind in x1
    emitter.instruction("ret");                                                 // return the owner count
    emitter.label("__rt_vd_owner_count_none");
    emitter.instruction("mov x0, #0");                                          // no counter
    emitter.instruction("mov x1, #0");                                          // no heap kind
    emitter.instruction("ret");                                                 // report an uncounted value
}

/// `__rt_vd_refcount_open`: writes ` refcount(N` for the count in AArch64 x0 / x86_64 rdi;
/// the caller writes the closing text.
pub fn emit_vd_refcount_open(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: vd_refcount_open ---");
    emitter.label_global("__rt_vd_refcount_open");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("push rbp");                                        // save caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the helper frame
        emitter.instruction("sub rsp, 16");                                     // keep the count across the writes
        emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                    // save the count
        abi::emit_symbol_address(emitter, "rsi", "_vd_refcount_prefix");
        emitter.instruction(&format!("mov edx, {REFCOUNT_PREFIX_LEN}"));        // len(" refcount(")
        emitter.instruction("call __rt_vd_write");                              // write ` refcount(`
        emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                    // reload the count
        emitter.instruction("call __rt_itoa");                                  // rax=digits ptr, rdx=digits len
        emitter.instruction("mov rsi, rax");                                    // digits → write buffer
        emitter.instruction("call __rt_vd_write");                              // write the count
        emitter.instruction("add rsp, 16");                                     // release the helper frame
        emitter.instruction("pop rbp");                                         // restore caller frame pointer
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    emitter.instruction("sub sp, sp, #32");                                     // allocate the helper frame
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the count
    abi::emit_symbol_address(emitter, "x1", "_vd_refcount_prefix");
    emitter.instruction(&format!("mov x2, #{REFCOUNT_PREFIX_LEN}"));            // len(" refcount(")
    emitter.instruction("bl __rt_vd_write");                                    // write ` refcount(`
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the count
    emitter.instruction("bl __rt_itoa");                                        // x1=digits ptr, x2=digits len
    emitter.instruction("bl __rt_vd_write");                                    // write the count
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_vd_string_note`: in `debug_zval_dump()` mode, writes ` refcount(N)` after a heap
/// string or ` interned` after any other; writes nothing for `var_dump()`.
///
/// Input: AArch64 x0 / x86_64 rdi = string pointer.
pub fn emit_vd_string_note(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: vd_string_note ---");
    emitter.label_global("__rt_vd_string_note");
    if emitter.target.arch == Arch::X86_64 {
        abi::emit_symbol_address(emitter, "rax", "_vd_zval");
        emitter.instruction("cmp QWORD PTR [rax], 0");                          // is debug_zval_dump() rendering?
        emitter.instruction("je __rt_vd_string_note_off");                      // var_dump() adds nothing
        emitter.instruction("push rbp");                                        // save caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the helper frame
        emitter.instruction("call __rt_vd_owner_count");                        // rax=count, rdx=kind
        emitter.instruction("cmp edx, 1");                                      // a persisted heap string?
        emitter.instruction("je __rt_vd_string_note_counted");                  // print its count
        emitter.instruction("cmp edx, 7");                                      // a concat temporary block?
        emitter.instruction("je __rt_vd_string_note_counted");                  // print its count
        abi::emit_symbol_address(emitter, "rsi", "_vd_interned");
        emitter.instruction(&format!("mov edx, {INTERNED_LEN}"));               // len(" interned")
        emitter.instruction("call __rt_vd_write");                              // write ` interned`
        emitter.instruction("jmp __rt_vd_string_note_done");                    // annotation written
        emitter.label("__rt_vd_string_note_counted");
        emitter.instruction("mov rdi, rax");                                    // count → refcount writer
        emitter.instruction("call __rt_vd_refcount_open");                      // write ` refcount(N`
        abi::emit_symbol_address(emitter, "rsi", "_vd_zval_brace");
        emitter.instruction("mov edx, 1");                                      // just the `)`
        emitter.instruction("call __rt_vd_write");                              // close the count
        emitter.label("__rt_vd_string_note_done");
        emitter.instruction("pop rbp");                                         // restore caller frame pointer
        emitter.label("__rt_vd_string_note_off");
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    abi::emit_symbol_address(emitter, "x9", "_vd_zval");
    emitter.instruction("ldr x9, [x9]");                                        // load the debug_zval_dump() mode word
    emitter.instruction("cbz x9, __rt_vd_string_note_off");                     // var_dump() adds nothing
    emitter.instruction("sub sp, sp, #16");                                     // allocate the helper frame
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame
    emitter.instruction("bl __rt_vd_owner_count");                              // x0=count, x1=kind
    emitter.instruction("cmp x1, #1");                                          // a persisted heap string?
    emitter.instruction("b.eq __rt_vd_string_note_counted");                    // print its count
    emitter.instruction("cmp x1, #7");                                          // a concat temporary block?
    emitter.instruction("b.eq __rt_vd_string_note_counted");                    // print its count
    abi::emit_symbol_address(emitter, "x1", "_vd_interned");
    emitter.instruction(&format!("mov x2, #{INTERNED_LEN}"));                   // len(" interned")
    emitter.instruction("bl __rt_vd_write");                                    // write ` interned`
    emitter.instruction("b __rt_vd_string_note_done");                          // annotation written
    emitter.label("__rt_vd_string_note_counted");
    emitter.instruction("bl __rt_vd_refcount_open");                            // write ` refcount(N` (count already in x0)
    abi::emit_symbol_address(emitter, "x1", "_vd_zval_brace");
    emitter.instruction("mov x2, #1");                                          // just the `)`
    emitter.instruction("bl __rt_vd_write");                                    // close the count
    emitter.label("__rt_vd_string_note_done");
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the helper frame
    emitter.label("__rt_vd_string_note_off");
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_vd_open_brace`: ends an `array(N` / `object(C)#H (N` header. `var_dump()` writes
/// `) {\n`; `debug_zval_dump()` writes `) packed refcount(R){\n` for an array whose keys are
/// `0..n-1` in order, `) refcount(R){\n` for any other counted value, and `) interned {\n`
/// for an empty array (PHP's shared empty array) or a value outside the heap.
///
/// Input: AArch64 x0 / x86_64 rdi = container, object or callable descriptor pointer.
pub fn emit_vd_open_brace(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: vd_open_brace ---");
    emitter.label_global("__rt_vd_open_brace");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("push rbp");                                        // save caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the helper frame
        emitter.instruction("sub rsp, 32");                                     // keep count, kind and pointer across the writes
        abi::emit_symbol_address(emitter, "rax", "_vd_zval");
        emitter.instruction("cmp QWORD PTR [rax], 0");                          // is debug_zval_dump() rendering?
        emitter.instruction("jne __rt_vd_open_brace_zval");                     // annotate the header
        abi::emit_symbol_address(emitter, "rsi", "_vd_brace_open");
        emitter.instruction("mov edx, 4");                                      // len(") {\n")
        emitter.instruction("call __rt_vd_write");                              // var_dump()'s header end
        emitter.instruction("jmp __rt_vd_open_brace_done");                     // header closed
        emitter.label("__rt_vd_open_brace_zval");
        emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                   // save the value pointer
        emitter.instruction("call __rt_vd_owner_count");                        // rax=count, rdx=kind
        emitter.instruction("mov QWORD PTR [rbp - 8], rax");                    // save the count
        emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                   // save the kind
        abi::emit_symbol_address(emitter, "rsi", "_vd_zval_brace");
        emitter.instruction("mov edx, 1");                                      // just the `)`
        emitter.instruction("call __rt_vd_write");                              // close the count
        emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                   // reload the kind
        emitter.instruction("test rax, rax");                                   // a counted heap value?
        emitter.instruction("jz __rt_vd_open_brace_interned");                  // static values are interned
        emitter.instruction("cmp rax, 3");                                      // an indexed array (2) or a hash (3)?
        emitter.instruction("ja __rt_vd_open_brace_count");                     // objects and closures are never packed
        emitter.instruction("cmp rax, 2");                                      // below the array kinds?
        emitter.instruction("jb __rt_vd_open_brace_count");                     // strings never open a body
        emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                   // reload the array pointer
        emitter.instruction("cmp QWORD PTR [rdi], 0");                          // an empty array?
        emitter.instruction("je __rt_vd_open_brace_interned");                  // PHP shares one interned empty array
        emitter.instruction("call __rt_array_is_list");                         // rax = 1 for keys 0..n-1 in order
        emitter.instruction("test rax, rax");                                   // a list-shaped array?
        emitter.instruction("jz __rt_vd_open_brace_count");                     // other arrays are not packed
        abi::emit_symbol_address(emitter, "rsi", "_vd_packed");
        emitter.instruction(&format!("mov edx, {PACKED_LEN}"));                 // len(" packed")
        emitter.instruction("call __rt_vd_write");                              // write ` packed`
        emitter.label("__rt_vd_open_brace_count");
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // reload the count
        emitter.instruction("call __rt_vd_refcount_open");                      // write ` refcount(N`
        abi::emit_symbol_address(emitter, "rsi", "_vd_zval_brace");
        emitter.instruction(&format!("mov edx, {ZVAL_BRACE_LEN}"));             // len("){\n")
        emitter.instruction("call __rt_vd_write");                              // close the count and open the body
        emitter.instruction("jmp __rt_vd_open_brace_done");                     // header closed
        emitter.label("__rt_vd_open_brace_interned");
        abi::emit_symbol_address(emitter, "rsi", "_vd_interned");
        emitter.instruction(&format!("mov edx, {INTERNED_BRACE_LEN}"));         // len(" interned {\n")
        emitter.instruction("call __rt_vd_write");                              // write ` interned {`
        emitter.label("__rt_vd_open_brace_done");
        emitter.instruction("add rsp, 32");                                     // release the helper frame
        emitter.instruction("pop rbp");                                         // restore caller frame pointer
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    // Frame (48 bytes): [0]count [8]kind [16]value pointer [32]x29 [40]x30.
    emitter.instruction("sub sp, sp, #48");                                     // allocate the helper frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame
    abi::emit_symbol_address(emitter, "x9", "_vd_zval");
    emitter.instruction("ldr x9, [x9]");                                        // load the debug_zval_dump() mode word
    emitter.instruction("cbnz x9, __rt_vd_open_brace_zval");                    // annotate the header
    abi::emit_symbol_address(emitter, "x1", "_vd_brace_open");
    emitter.instruction("mov x2, #4");                                          // len(") {\n")
    emitter.instruction("bl __rt_vd_write");                                    // var_dump()'s header end
    emitter.instruction("b __rt_vd_open_brace_done");                           // header closed
    emitter.label("__rt_vd_open_brace_zval");
    emitter.instruction("str x0, [sp, #16]");                                   // save the value pointer
    emitter.instruction("bl __rt_vd_owner_count");                              // x0=count, x1=kind
    emitter.instruction("stp x0, x1, [sp, #0]");                                // save count and kind
    abi::emit_symbol_address(emitter, "x1", "_vd_zval_brace");
    emitter.instruction("mov x2, #1");                                          // just the `)`
    emitter.instruction("bl __rt_vd_write");                                    // close the count
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the kind
    emitter.instruction("cbz x9, __rt_vd_open_brace_interned");                 // static values are interned
    emitter.instruction("sub x9, x9, #2");                                      // array kinds 2 and 3 become 0 and 1
    emitter.instruction("cmp x9, #1");                                          // an indexed array or a hash?
    emitter.instruction("b.hi __rt_vd_open_brace_count");                       // objects and closures are never packed
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload the array pointer
    emitter.instruction("ldr x9, [x0]");                                        // element count
    emitter.instruction("cbz x9, __rt_vd_open_brace_interned");                 // PHP shares one interned empty array
    emitter.instruction("bl __rt_array_is_list");                               // x0 = 1 for keys 0..n-1 in order
    emitter.instruction("cbz x0, __rt_vd_open_brace_count");                    // other arrays are not packed
    abi::emit_symbol_address(emitter, "x1", "_vd_packed");
    emitter.instruction(&format!("mov x2, #{PACKED_LEN}"));                     // len(" packed")
    emitter.instruction("bl __rt_vd_write");                                    // write ` packed`
    emitter.label("__rt_vd_open_brace_count");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the count
    emitter.instruction("bl __rt_vd_refcount_open");                            // write ` refcount(N`
    abi::emit_symbol_address(emitter, "x1", "_vd_zval_brace");
    emitter.instruction(&format!("mov x2, #{ZVAL_BRACE_LEN}"));                 // len("){\n")
    emitter.instruction("bl __rt_vd_write");                                    // close the count and open the body
    emitter.instruction("b __rt_vd_open_brace_done");                           // header closed
    emitter.label("__rt_vd_open_brace_interned");
    abi::emit_symbol_address(emitter, "x1", "_vd_interned");
    emitter.instruction(&format!("mov x2, #{INTERNED_BRACE_LEN}"));             // len(" interned {\n")
    emitter.instruction("bl __rt_vd_write");                                    // write ` interned {`
    emitter.label("__rt_vd_open_brace_done");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_vd_mark_reference`: records that the next rendered value is held by a PHP reference
/// whose cell has the owner count in AArch64 x0 / x86_64 rdi. `debug_zval_dump()` stores the
/// count in `_vd_zref` for the reference wrapper; `var_dump()` requests its `&` marker when
/// the reference is shared. Leaf helper; clobbers x9/x10 (x86_64: rax).
pub fn emit_vd_mark_reference(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: vd_mark_reference ---");
    emitter.label_global("__rt_vd_mark_reference");
    if emitter.target.arch == Arch::X86_64 {
        abi::emit_symbol_address(emitter, "rax", "_vd_zval");
        emitter.instruction("cmp QWORD PTR [rax], 0");                          // is debug_zval_dump() rendering?
        emitter.instruction("je __rt_vd_mark_reference_amp");                   // var_dump() prints `&`
        abi::emit_symbol_address(emitter, "rax", "_vd_zref");
        emitter.instruction("mov QWORD PTR [rax], rdi");                        // request the reference wrapper
        emitter.instruction("ret");                                             // return to caller
        emitter.label("__rt_vd_mark_reference_amp");
        emitter.instruction("cmp rdi, 1");                                      // is the cell shared with a live alias?
        emitter.instruction("jbe __rt_vd_mark_reference_done");                 // a singleton reference prints as its value
        abi::emit_symbol_address(emitter, "rax", "_vd_ref_prefix");
        emitter.instruction("mov QWORD PTR [rax], 1");                          // request the `&` marker on this value line
        emitter.label("__rt_vd_mark_reference_done");
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    abi::emit_symbol_address(emitter, "x9", "_vd_zval");
    emitter.instruction("ldr x9, [x9]");                                        // load the debug_zval_dump() mode word
    emitter.instruction("cbz x9, __rt_vd_mark_reference_amp");                  // var_dump() prints `&`
    abi::emit_symbol_address(emitter, "x9", "_vd_zref");
    emitter.instruction("str x0, [x9]");                                        // request the reference wrapper
    emitter.instruction("ret");                                                 // return to caller
    emitter.label("__rt_vd_mark_reference_amp");
    emitter.instruction("cmp x0, #1");                                          // is the cell shared with a live alias?
    emitter.instruction("b.ls __rt_vd_mark_reference_done");                    // a singleton reference prints as its value
    abi::emit_symbol_address(emitter, "x9", "_vd_ref_prefix");
    emitter.instruction("mov x10, #1");                                         // one `&` before the value type
    emitter.instruction("str x10, [x9]");                                       // request the marker on this value line
    emitter.label("__rt_vd_mark_reference_done");
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_var_dump_reference`: renders `<indent>reference refcount(N) {`, the value one level
/// deeper through `__rt_var_dump_value`, then `<indent>}`.
///
/// Input: AArch64 x0=tag x1=lo x2=hi x3=cell owner count / x86_64 rdi=tag rsi=lo rdx=hi
/// rcx=cell owner count.
pub fn emit_var_dump_reference(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: var_dump_reference ---");
    emitter.label_global("__rt_var_dump_reference");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("push rbp");                                        // save caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the wrapper frame
        emitter.instruction("sub rsp, 32");                                     // keep the value and the count
        emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                    // save the value tag
        emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                   // save the value low word
        emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                   // save the value high word
        emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                   // save the cell owner count
        emitter.instruction("call __rt_vd_pad");                                // indent the reference line
        abi::emit_symbol_address(emitter, "rsi", "_vd_reference_word");
        emitter.instruction(&format!("mov edx, {REFERENCE_WORD_LEN}"));         // len("reference")
        emitter.instruction("call __rt_vd_write");                              // write `reference`
        emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                   // reload the cell owner count
        emitter.instruction("call __rt_vd_refcount_open");                      // write ` refcount(N`
        abi::emit_symbol_address(emitter, "rsi", "_vd_brace_open");
        emitter.instruction("mov edx, 4");                                      // len(") {\n")
        emitter.instruction("call __rt_vd_write");                              // close the count and open the body
        emitter.instruction("call __rt_vd_indent_push");                        // the value sits one level deeper
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // reload the value tag
        emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                   // reload the value low word
        emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                   // reload the value high word
        emitter.instruction("call __rt_var_dump_value");                        // render the referenced value
        emitter.instruction("call __rt_vd_indent_pop");                         // back to the reference's level
        emitter.instruction("call __rt_var_dump_close_container");              // write `<indent>}`
        emitter.instruction("add rsp, 32");                                     // release the wrapper frame
        emitter.instruction("pop rbp");                                         // restore caller frame pointer
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    emitter.instruction("sub sp, sp, #48");                                     // allocate the wrapper frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the wrapper frame
    emitter.instruction("stp x0, x1, [sp, #0]");                                // save the value tag and low word
    emitter.instruction("stp x2, x3, [sp, #16]");                               // save the value high word and the count
    emitter.instruction("bl __rt_vd_pad");                                      // indent the reference line
    abi::emit_symbol_address(emitter, "x1", "_vd_reference_word");
    emitter.instruction(&format!("mov x2, #{REFERENCE_WORD_LEN}"));             // len("reference")
    emitter.instruction("bl __rt_vd_write");                                    // write `reference`
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the cell owner count
    emitter.instruction("bl __rt_vd_refcount_open");                            // write ` refcount(N`
    abi::emit_symbol_address(emitter, "x1", "_vd_brace_open");
    emitter.instruction("mov x2, #4");                                          // len(") {\n")
    emitter.instruction("bl __rt_vd_write");                                    // close the count and open the body
    emitter.instruction("bl __rt_vd_indent_push");                              // the value sits one level deeper
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // reload the value tag and low word
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the value high word
    emitter.instruction("bl __rt_var_dump_value");                              // render the referenced value
    emitter.instruction("bl __rt_vd_indent_pop");                               // back to the reference's level
    emitter.instruction("bl __rt_var_dump_close_container");                    // write `<indent>}`
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the wrapper frame
    emitter.instruction("ret");                                                 // return to caller
}

/// `__rt_var_dump_emit_resource_line`: writes `<indent>resource(ID) of type (T)`, then
/// ` refcount(N)` in `debug_zval_dump()` mode, then the newline.
///
/// Input: AArch64 x0=native payload x1=resource subtype x2=owner count / x86_64 rdi=payload
/// rsi=subtype rdx=owner count.
pub fn emit_var_dump_emit_resource_line(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: var_dump_emit_resource_line ---");
    emitter.label_global("__rt_var_dump_emit_resource_line");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("push rbp");                                        // save caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the line frame
        emitter.instruction("sub rsp, 32");                                     // keep payload, subtype and count
        emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                    // save the native payload
        emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                   // save the resource subtype
        emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                   // save the owner count
        emitter.instruction("call __rt_vd_pad");                                // indent the resource line
        abi::emit_symbol_address(emitter, "rsi", "_vd_resource_prefix");
        emitter.instruction(&format!("mov edx, {RESOURCE_PREFIX_LEN}"));        // len("resource(")
        emitter.instruction("call __rt_vd_write");                              // write `resource(`
        emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                    // reload the native payload
        emitter.instruction("call __rt_resource_id_of");                        // rax = PHP resource id
        emitter.instruction("call __rt_itoa");                                  // rax=digits ptr, rdx=digits len
        emitter.instruction("mov rsi, rax");                                    // digits → write buffer
        emitter.instruction("call __rt_vd_write");                              // write the id
        abi::emit_symbol_address(emitter, "rsi", "_vd_resource_mid");
        emitter.instruction(&format!("mov edx, {RESOURCE_MID_LEN}"));           // len(") of type (")
        emitter.instruction("call __rt_vd_write");                              // write `) of type (`
        emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                    // reload the native payload
        emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                   // reload the resource subtype
        emitter.instruction("call __rt_resource_type_name");                    // rax=name ptr, rdx=name len
        emitter.instruction("mov rsi, rax");                                    // name → write buffer
        emitter.instruction("call __rt_vd_write");                              // write the type name
        abi::emit_symbol_address(emitter, "rax", "_vd_zval");
        emitter.instruction("cmp QWORD PTR [rax], 0");                          // is debug_zval_dump() rendering?
        emitter.instruction("je __rt_vd_resource_line_close");                  // var_dump() ends the line here
        abi::emit_symbol_address(emitter, "rsi", "_vd_zval_brace");
        emitter.instruction("mov edx, 1");                                      // just the `)`
        emitter.instruction("call __rt_vd_write");                              // close the type name
        emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                   // reload the owner count
        emitter.instruction("call __rt_vd_refcount_open");                      // write ` refcount(N`
        emitter.label("__rt_vd_resource_line_close");
        abi::emit_symbol_address(emitter, "rsi", "_vd_close_paren");
        emitter.instruction("mov edx, 2");                                      // len(")\n")
        emitter.instruction("call __rt_vd_write");                              // close the line
        emitter.instruction("add rsp, 32");                                     // release the line frame
        emitter.instruction("pop rbp");                                         // restore caller frame pointer
        emitter.instruction("ret");                                             // return to caller
        return;
    }

    emitter.instruction("sub sp, sp, #48");                                     // allocate the line frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the line frame
    emitter.instruction("stp x0, x1, [sp, #0]");                                // save the native payload and subtype
    emitter.instruction("str x2, [sp, #16]");                                   // save the owner count
    emitter.instruction("bl __rt_vd_pad");                                      // indent the resource line
    abi::emit_symbol_address(emitter, "x1", "_vd_resource_prefix");
    emitter.instruction(&format!("mov x2, #{RESOURCE_PREFIX_LEN}"));            // len("resource(")
    emitter.instruction("bl __rt_vd_write");                                    // write `resource(`
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the native payload
    emitter.instruction("bl __rt_resource_id_of");                              // x0 = PHP resource id
    emitter.instruction("bl __rt_itoa");                                        // x1=digits ptr, x2=digits len
    emitter.instruction("bl __rt_vd_write");                                    // write the id
    abi::emit_symbol_address(emitter, "x1", "_vd_resource_mid");
    emitter.instruction(&format!("mov x2, #{RESOURCE_MID_LEN}"));               // len(") of type (")
    emitter.instruction("bl __rt_vd_write");                                    // write `) of type (`
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the native payload
    emitter.instruction("ldr x3, [sp, #8]");                                    // reload the resource subtype
    emitter.instruction("bl __rt_resource_type_name");                          // x1=name ptr, x2=name len
    emitter.instruction("bl __rt_vd_write");                                    // write the type name
    abi::emit_symbol_address(emitter, "x9", "_vd_zval");
    emitter.instruction("ldr x9, [x9]");                                        // load the debug_zval_dump() mode word
    emitter.instruction("cbz x9, __rt_vd_resource_line_close");                 // var_dump() ends the line here
    abi::emit_symbol_address(emitter, "x1", "_vd_zval_brace");
    emitter.instruction("mov x2, #1");                                          // just the `)`
    emitter.instruction("bl __rt_vd_write");                                    // close the type name
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload the owner count
    emitter.instruction("bl __rt_vd_refcount_open");                            // write ` refcount(N`
    emitter.label("__rt_vd_resource_line_close");
    abi::emit_symbol_address(emitter, "x1", "_vd_close_paren");
    emitter.instruction("mov x2, #2");                                          // len(")\n")
    emitter.instruction("bl __rt_vd_write");                                    // close the line
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the line frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits every `debug_zval_dump()` helper.
pub fn emit_debug_zval_helpers(emitter: &mut Emitter) {
    emit_vd_owner_count(emitter);
    emit_vd_refcount_open(emitter);
    emit_vd_string_note(emitter);
    emit_vd_open_brace(emitter);
    emit_vd_mark_reference(emitter);
    emit_var_dump_reference(emitter);
    emit_var_dump_emit_resource_line(emitter);
}
