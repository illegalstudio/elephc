//! Purpose:
//! Emits the `__rt_obj_prop_count` / `__rt_obj_prop_name` / `__rt_obj_prop_value`
//! runtime helpers: indexed, PHP-callable access to an object's renderable
//! properties, which is what lets the injected `var_export` prelude walk an object
//! in ordinary PHP instead of in assembly.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::objects`.
//! - The `__elephc_object_prop_*` builtins lowered by
//!   `crate::codegen::lower_inst::builtins::object_props`.
//!
//! Key details:
//! - All three read `_class_prop_desc_ptrs[class_id]`, the SAME descriptor
//!   `__rt_print_r_object` walks and the same rows `_class_vd_desc_*` carries, so
//!   `var_export`, `print_r` and `var_dump` cannot disagree about an object's
//!   shape. Row layout is 48 bytes:
//!   `(print_r_key_ptr, print_r_key_len, byte_offset, value_tag, name_ptr, name_len)`.
//! - A null instance, an out-of-range index, and an uninitialized typed property
//!   are all "no property here": the count is 0, the name is the empty string, and
//!   the value is boxed PHP null. PHP omits uninitialized typed properties from
//!   `var_export` output, and no real property name is empty, so the prelude skips
//!   on an empty name without needing a fourth accessor.
//! - DYNAMIC PROPERTIES extend the index space: indices past the descriptor's rows
//!   address the instance's dynamic-property hash in insertion order
//!   (`__rt_obj_dyn_prop_at`), so the count is rows + hash entries and the prelude's
//!   loop needs no second walk. An integer-keyed entry has no name here and is skipped
//!   like an uninitialized row.
//! - `__rt_obj_prop_value` ALWAYS returns a freshly boxed cell: a slot that already
//!   holds a `Mixed` cell is unboxed and re-boxed rather than handed back, because
//!   the caller owns and releases what it receives and must not be able to free
//!   storage that belongs to the object. `__rt_mixed_from_value` persists strings
//!   and increfs containers/objects, so the copy is independently owned.
//! - The count helper and the declared-row name path make no calls and touch
//!   caller-saved scratch only; the name helper's dynamic path and
//!   `__rt_obj_prop_value` set up a frame because they call other runtime helpers.

use super::dump_dynamic_props::emit_load_dump_dyn_hash;
use crate::codegen_support::abi;
use crate::codegen_support::sentinels::{
    emit_branch_if_null_container, emit_resolve_tagged_scalar_property_tag, NULL_SENTINEL,
};
use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Byte width of one `_class_prop_desc_*` property row.
const PROP_DESC_ROW_BYTES: u64 = 48;

/// Byte width of one `_class_serprop_*` row (mangled name, length, slot offset, value tag).
const SERPROP_ROW_BYTES: u64 = 32;

/// `__rt_obj_prop_count`: number of properties an object renders.
///
/// Input: AArch64 x0 / x86_64 rdi = object pointer (0 for a non-object).
/// Output: AArch64 x0 / x86_64 rax = descriptor rows plus dynamic-property entries,
/// 0 when there is no descriptor.
pub fn emit_obj_prop_count(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: obj_prop_count ---");
    emitter.label_global("__rt_obj_prop_count");

    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cbz x0, __rt_obj_prop_count_none");            // a non-object value has no properties
            emitter.instruction("ldr x9, [x0]");                                // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "x10", "_class_gc_desc_count");   // resolve the class-id table extent
            emitter.instruction("ldr x10, [x10]");                              // load the number of registered class ids
            emitter.instruction("cmp x9, x10");                                 // is the class id within the descriptor table?
            emitter.instruction("b.hs __rt_obj_prop_count_none");               // an unknown class renders no properties
            abi::emit_symbol_address(emitter, "x11", "_class_prop_desc_ptrs");  // resolve the per-class descriptor pointer table
            emitter.instruction("ldr x11, [x11, x9, lsl #3]");                  // load this class's property descriptor
            emitter.instruction("ldr x12, [x11]");                              // the row count sits at descriptor offset 0
            emit_load_dump_dyn_hash(emitter, "x0", "x9", "x13", "x10", "__rt_obj_prop_count_rows");
            emitter.instruction("ldr x13, [x13]");                              // load the dynamic-property hash entry count
            emitter.instruction("add x12, x12, x13");                           // dynamic properties follow the declared rows
            emitter.label("__rt_obj_prop_count_rows");
            emitter.instruction("mov x0, x12");                                 // return declared rows plus dynamic entries
            emitter.instruction("ret");                                         // return to caller
            emitter.label("__rt_obj_prop_count_none");
            emitter.instruction("mov x0, #0");                                  // report zero renderable properties
            emitter.instruction("ret");                                         // return to caller
        }
        Arch::X86_64 => {
            emitter.instruction("test rdi, rdi");                               // a non-object value has no properties
            emitter.instruction("jz __rt_obj_prop_count_none_x86");             // report zero renderable properties
            emitter.instruction("mov r9, QWORD PTR [rdi]");                     // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "r10", "_class_gc_desc_count");   // resolve the class-id table extent
            emitter.instruction("mov r10, QWORD PTR [r10]");                    // load the number of registered class ids
            emitter.instruction("cmp r9, r10");                                 // is the class id within the descriptor table?
            emitter.instruction("jae __rt_obj_prop_count_none_x86");            // an unknown class renders no properties
            abi::emit_symbol_address(emitter, "r11", "_class_prop_desc_ptrs");  // resolve the per-class descriptor pointer table
            emitter.instruction("mov r11, QWORD PTR [r11 + r9 * 8]");           // load this class's property descriptor
            emitter.instruction("mov rax, QWORD PTR [r11]");                    // the row count sits at descriptor offset 0
            emit_load_dump_dyn_hash(emitter, "rdi", "r9", "r10", "r11", "__rt_obj_prop_count_rows_x86");
            emitter.instruction("add rax, QWORD PTR [r10]");                    // dynamic properties follow the declared rows
            emitter.label("__rt_obj_prop_count_rows_x86");
            emitter.instruction("ret");                                         // return to caller
            emitter.label("__rt_obj_prop_count_none_x86");
            emitter.instruction("xor rax, rax");                                // report zero renderable properties
            emitter.instruction("ret");                                         // return to caller
        }
    }
}

/// `__rt_obj_prop_name`: bare name of an object's Nth renderable property.
///
/// Input: AArch64 x0=object x1=index / x86_64 rdi=object rsi=index.
/// Output: the platform string result pair (AArch64 x1=ptr x2=len, x86_64
/// rax=ptr rdx=len). An absent, out-of-range or still-uninitialized property
/// yields a zero-length string, which is what the prelude skips on.
pub fn emit_obj_prop_name(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: obj_prop_name ---");
    emitter.label_global("__rt_obj_prop_name");

    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cbz x0, __rt_obj_prop_name_none");             // a non-object value has no property names
            emitter.instruction("cmp x1, #0");                                  // reject a negative index before scaling it
            emitter.instruction("b.lt __rt_obj_prop_name_none");                // out-of-range indices yield the empty string
            emitter.instruction("ldr x9, [x0]");                                // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "x10", "_class_gc_desc_count");   // resolve the class-id table extent
            emitter.instruction("ldr x10, [x10]");                              // load the number of registered class ids
            emitter.instruction("cmp x9, x10");                                 // is the class id within the descriptor table?
            emitter.instruction("b.hs __rt_obj_prop_name_none");                // an unknown class has no property names
            abi::emit_symbol_address(emitter, "x11", "_class_prop_desc_ptrs");  // resolve the per-class descriptor pointer table
            emitter.instruction("ldr x11, [x11, x9, lsl #3]");                  // load this class's property descriptor
            emitter.instruction("ldr x12, [x11]");                              // load the descriptor row count
            emitter.instruction("cmp x1, x12");                                 // is the requested index within the row count?
            emitter.instruction("b.hs __rt_obj_prop_name_dyn");                 // past the declared rows → a dynamic property
            emitter.instruction(&format!("mov x13, #{}", PROP_DESC_ROW_BYTES)); // each descriptor row is `row_bytes` wide
            emitter.instruction("mul x13, x1, x13");                            // byte offset of this property's row
            emitter.instruction("add x13, x11, x13");                           // advance into the descriptor
            emitter.instruction("add x13, x13, #8");                            // skip the leading row-count word
            emitter.instruction("ldr x14, [x13, #16]");                         // load the property's byte offset within the object
            emitter.instruction("add x14, x0, x14");                            // resolve the absolute property slot address
            emitter.instruction("ldr x17, [x13, #24]");                         // read the logical tag and native storage flags
            crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "x14", "x17", "x15", "__rt_obj_prop_name_slot");
            emit_uninit_sentinel_aarch64(emitter, "x16");                       // materialize the uninitialized-property marker
            emitter.instruction("cmp x15, x16");                                // is this property still uninitialized?
            emitter.instruction("b.eq __rt_obj_prop_name_none");                // PHP omits it from var_export output
            emitter.instruction("ldr x2, [x13, #40]");                          // load the bare property-name length
            emitter.instruction("ldr x1, [x13, #32]");                          // load the bare property-name pointer
            emitter.instruction("ret");                                         // return to caller
            emitter.label("__rt_obj_prop_name_dyn");
            emitter.instruction("sub x1, x1, x12");                             // index past the declared rows = dynamic ordinal
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save frame pointer and return address
            emitter.instruction("mov x29, sp");                                 // establish the dynamic-lookup frame
            emitter.instruction("bl __rt_obj_dyn_prop_at");                     // x0=found x1=key ptr x2=key len
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore frame pointer and return address
            emitter.instruction("cbz x0, __rt_obj_prop_name_none");             // no such dynamic property → empty string
            emitter.instruction("cmn x2, #1");                                  // an integer key has no string spelling here
            emitter.instruction("b.eq __rt_obj_prop_name_none");                // skip it rather than print a bogus name
            emitter.instruction("ret");                                         // return the borrowed dynamic-property name
            emitter.label("__rt_obj_prop_name_none");
            abi::emit_symbol_address(emitter, "x1", "_class_name_missing");     // reuse the shared empty-name slot as the buffer
            emitter.instruction("mov x2, #0");                                  // a zero-length string means "no property here"
            emitter.instruction("ret");                                         // return to caller
        }
        Arch::X86_64 => {
            emitter.instruction("test rdi, rdi");                               // a non-object value has no property names
            emitter.instruction("jz __rt_obj_prop_name_none_x86");              // yield the empty string
            emitter.instruction("cmp rsi, 0");                                  // reject a negative index before scaling it
            emitter.instruction("jl __rt_obj_prop_name_none_x86");              // out-of-range indices yield the empty string
            emitter.instruction("mov r9, QWORD PTR [rdi]");                     // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "r10", "_class_gc_desc_count");   // resolve the class-id table extent
            emitter.instruction("mov r10, QWORD PTR [r10]");                    // load the number of registered class ids
            emitter.instruction("cmp r9, r10");                                 // is the class id within the descriptor table?
            emitter.instruction("jae __rt_obj_prop_name_none_x86");             // an unknown class has no property names
            abi::emit_symbol_address(emitter, "r11", "_class_prop_desc_ptrs");  // resolve the per-class descriptor pointer table
            emitter.instruction("mov r11, QWORD PTR [r11 + r9 * 8]");           // load this class's property descriptor
            emitter.instruction("mov r10, QWORD PTR [r11]");                    // load the descriptor row count
            emitter.instruction("cmp rsi, r10");                                // is the requested index within the row count?
            emitter.instruction("jae __rt_obj_prop_name_dyn_x86");              // past the declared rows → a dynamic property
            emitter.instruction("mov rax, rsi");                                // copy the index for row-offset scaling
            let scale = format!("imul rax, rax, {}", PROP_DESC_ROW_BYTES);
            emitter.instruction(&scale);                                        // each descriptor row is `row_bytes` wide
            emitter.instruction("add rax, r11");                                // advance into the descriptor
            emitter.instruction("add rax, 8");                                  // skip the leading row-count word
            emitter.instruction("mov r10, QWORD PTR [rax + 16]");               // load the property's byte offset within the object
            emitter.instruction("add r10, rdi");                                // resolve the absolute property slot address
            emitter.instruction("mov r9, QWORD PTR [rax + 24]");                // read the logical tag and native storage flags
            crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "r10", "r9", "r11", "__rt_obj_prop_name_slot");
            emitter.instruction("mov r10, r11");                                // omit uninitialized reference payloads just like inline slots
            emitter.instruction("movabs r8, 0x7ffffffffffffffd");               // materialize the uninitialized-property marker
            emitter.instruction("cmp r10, r8");                                 // is this property still uninitialized?
            emitter.instruction("je __rt_obj_prop_name_none_x86");              // PHP omits it from var_export output
            emitter.instruction("mov rdx, QWORD PTR [rax + 40]");               // load the bare property-name length
            emitter.instruction("mov rax, QWORD PTR [rax + 32]");               // load the bare property-name pointer
            emitter.instruction("ret");                                         // return to caller
            emitter.label("__rt_obj_prop_name_dyn_x86");
            emitter.instruction("sub rsi, r10");                                // index past the declared rows = dynamic ordinal
            emitter.instruction("push rbp");                                    // save caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the dynamic-lookup frame
            emitter.instruction("call __rt_obj_dyn_prop_at");                   // rax=found rdi=key ptr rdx=key len
            emitter.instruction("pop rbp");                                     // restore caller frame pointer
            emitter.instruction("test rax, rax");                               // was the dynamic property found?
            emitter.instruction("jz __rt_obj_prop_name_none_x86");              // no such dynamic property → empty string
            emitter.instruction("cmp rdx, -1");                                 // an integer key has no string spelling here
            emitter.instruction("je __rt_obj_prop_name_none_x86");              // skip it rather than print a bogus name
            emitter.instruction("mov rax, rdi");                                // return the borrowed dynamic-property name
            emitter.instruction("ret");                                         // return to caller
            emitter.label("__rt_obj_prop_name_none_x86");
            abi::emit_symbol_address(emitter, "rax", "_class_name_missing");    // reuse the shared empty-name slot as the buffer
            emitter.instruction("xor edx, edx");                                // a zero-length string means "no property here"
            emitter.instruction("ret");                                         // return to caller
        }
    }
}

/// `__rt_obj_prop_cast_count`: number of declared rows an `(array)` cast walks.
///
/// Input: AArch64 x0 / x86_64 rdi = object pointer (0 for a non-object).
/// Output: AArch64 x0 / x86_64 rax = rows of `_class_serprop_<id>` (the table
/// `__rt_obj_prop_cast_name` and `__rt_obj_prop_cast_value` index), 0 without one.
fn emit_obj_prop_cast_count(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: obj_prop_cast_count ---");
    emitter.label_global("__rt_obj_prop_cast_count");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cbz x0, __rt_obj_prop_cast_count_none");       // a non-object value has no cast properties
            emitter.instruction("ldr x9, [x0]");                                // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "x10", "_class_gc_desc_count");   // resolve the class-id table extent
            emitter.instruction("ldr x10, [x10]");                              // load the number of registered class ids
            emitter.instruction("cmp x9, x10");                                 // is the class id within the descriptor table?
            emitter.instruction("b.hs __rt_obj_prop_cast_count_none");          // an unknown class has no cast properties
            abi::emit_symbol_address(emitter, "x11", "_class_serprop_ptrs");    // resolve the serialize-property descriptor table
            emitter.instruction("ldr x11, [x11, x9, lsl #3]");                  // load this class's descriptor
            emitter.instruction("ldr x0, [x11]");                               // the row count sits at descriptor offset 0
            emitter.instruction("ret");                                         // return the declared cast row count
            emitter.label("__rt_obj_prop_cast_count_none");
            emitter.instruction("mov x0, #0");                                  // report zero cast properties
            emitter.instruction("ret");                                         // return to caller
        }
        Arch::X86_64 => {
            emitter.instruction("test rdi, rdi");                               // a non-object value has no cast properties
            emitter.instruction("jz __rt_obj_prop_cast_count_none_x86");        // report zero cast properties
            emitter.instruction("mov r9, QWORD PTR [rdi]");                     // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "r10", "_class_gc_desc_count");   // resolve the class-id table extent
            emitter.instruction("mov r10, QWORD PTR [r10]");                    // load the number of registered class ids
            emitter.instruction("cmp r9, r10");                                 // is the class id within the descriptor table?
            emitter.instruction("jae __rt_obj_prop_cast_count_none_x86");       // an unknown class has no cast properties
            abi::emit_symbol_address(emitter, "r11", "_class_serprop_ptrs");    // resolve the serialize-property descriptor table
            emitter.instruction("mov r11, QWORD PTR [r11 + r9 * 8]");           // load this class's descriptor
            emitter.instruction("mov rax, QWORD PTR [r11]");                    // the row count sits at descriptor offset 0
            emitter.instruction("ret");                                         // return the declared cast row count
            emitter.label("__rt_obj_prop_cast_count_none_x86");
            emitter.instruction("xor eax, eax");                                // report zero cast properties
            emitter.instruction("ret");                                         // return to caller
        }
    }
}

/// Emits the visibility-mangled key for one initialized declared property.
///
/// Input: AArch64 x0=object x1=index / x86_64 rdi=object rsi=index.
/// Output: the platform string result pair. An absent, out-of-range, or uninitialized
/// property yields an empty string. Private and protected names retain PHP's NUL mangling.
pub fn emit_obj_prop_cast_name(emitter: &mut Emitter) {
    emit_obj_prop_cast_count(emitter);
    emitter.blank();
    emitter.comment("--- runtime: obj_prop_cast_name ---");
    emitter.label_global("__rt_obj_prop_cast_name");

    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cbz x0, __rt_obj_prop_cast_name_none");        // a non-object value has no cast property names
            emitter.instruction("cmp x1, #0");                                  // reject negative property indexes before row scaling
            emitter.instruction("b.lt __rt_obj_prop_cast_name_none");           // an invalid index yields the empty name
            emitter.instruction("ldr x9, [x0]");                                // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "x10", "_class_gc_desc_count");   // materialize the class descriptor table extent
            emitter.instruction("ldr x10, [x10]");                              // load the registered class count
            emitter.instruction("cmp x9, x10");                                 // is this runtime class id valid?
            emitter.instruction("b.hs __rt_obj_prop_cast_name_none");           // unknown class ids expose no declared properties
            abi::emit_symbol_address(emitter, "x11", "_class_serprop_ptrs");    // materialize the serialize-property descriptor table
            emitter.instruction("ldr x11, [x11, x9, lsl #3]");                  // select this class's visibility-mangled descriptor
            emitter.instruction("ldr x12, [x11]");                              // load the declared property row count
            emitter.instruction("cmp x1, x12");                                 // is the requested property index in range?
            emitter.instruction("b.hs __rt_obj_prop_cast_name_none");           // indexes past the descriptor yield an empty name
            emitter.instruction("add x13, x11, #8");                            // skip the leading property count word
            emitter.instruction("add x13, x13, x1, lsl #5");                    // select the 32-byte property descriptor row
            emitter.instruction("ldr x14, [x13, #16]");                         // load the property slot byte offset
            emitter.instruction("add x14, x0, x14");                            // resolve the absolute property slot address
            emitter.instruction("ldr x15, [x14, #8]");                          // load the slot high word containing the init marker
            emit_uninit_sentinel_aarch64(emitter, "x16");                       // materialize the typed-property uninitialized sentinel
            emitter.instruction("cmp x15, x16");                                // has this property received a value?
            emitter.instruction("b.eq __rt_obj_prop_cast_name_none");           // PHP omits uninitialized typed properties from casts
            emitter.instruction("ldr x1, [x13]");                               // return the visibility-mangled key pointer
            emitter.instruction("ldr x2, [x13, #8]");                           // return the visibility-mangled key length
            emitter.instruction("ret");                                         // return the initialized property key
            emitter.label("__rt_obj_prop_cast_name_none");
            abi::emit_symbol_address(emitter, "x1", "_class_name_missing");     // reuse the shared empty-name storage
            emitter.instruction("mov x2, #0");                                  // zero length signals an omitted property
            emitter.instruction("ret");                                         // return the empty key
        }
        Arch::X86_64 => {
            emitter.instruction("test rdi, rdi");                               // a non-object value has no cast property names
            emitter.instruction("jz __rt_obj_prop_cast_name_none_x86");         // return the empty key for null pointers
            emitter.instruction("cmp rsi, 0");                                  // reject negative property indexes before row scaling
            emitter.instruction("jl __rt_obj_prop_cast_name_none_x86");         // an invalid index yields the empty key
            emitter.instruction("mov r9, QWORD PTR [rdi]");                     // load the runtime class id from the object header
            abi::emit_symbol_address(emitter, "r10", "_class_gc_desc_count");   // materialize the class descriptor table extent
            emitter.instruction("mov r10, QWORD PTR [r10]");                    // load the registered class count
            emitter.instruction("cmp r9, r10");                                 // is this runtime class id valid?
            emitter.instruction("jae __rt_obj_prop_cast_name_none_x86");        // unknown class ids expose no declared properties
            abi::emit_symbol_address(emitter, "r11", "_class_serprop_ptrs");    // materialize the serialize-property descriptor table
            emitter.instruction("mov r11, QWORD PTR [r11 + r9 * 8]");           // select this class's visibility-mangled descriptor
            emitter.instruction("mov r10, QWORD PTR [r11]");                    // load the declared property row count
            emitter.instruction("cmp rsi, r10");                                // is the requested property index in range?
            emitter.instruction("jae __rt_obj_prop_cast_name_none_x86");        // indexes past the descriptor yield an empty key
            emitter.instruction("mov rax, rsi");                                // copy the property index for row scaling
            emitter.instruction("shl rax, 5");                                  // convert the index to a 32-byte row offset
            emitter.instruction("add rax, r11");                                // advance to the selected row
            emitter.instruction("add rax, 8");                                  // skip the leading property count word
            emitter.instruction("mov r10, QWORD PTR [rax + 16]");               // load the property slot byte offset
            emitter.instruction("add r10, rdi");                                // resolve the absolute property slot address
            emitter.instruction("mov r10, QWORD PTR [r10 + 8]");                // load the slot high word containing the init marker
            emitter.instruction("movabs r8, 0x7ffffffffffffffd");               // materialize the typed-property uninitialized sentinel
            emitter.instruction("cmp r10, r8");                                 // has this property received a value?
            emitter.instruction("je __rt_obj_prop_cast_name_none_x86");         // PHP omits uninitialized typed properties from casts
            emitter.instruction("mov rdx, QWORD PTR [rax + 8]");                // return the visibility-mangled key length
            emitter.instruction("mov rax, QWORD PTR [rax]");                    // return the visibility-mangled key pointer
            emitter.instruction("ret");                                         // return the initialized property key
            emitter.label("__rt_obj_prop_cast_name_none_x86");
            abi::emit_symbol_address(emitter, "rax", "_class_name_missing");    // reuse the shared empty-name storage
            emitter.instruction("xor edx, edx");                                // zero length signals an omitted property
            emitter.instruction("ret");                                         // return the empty key
        }
    }
}

/// Materializes the uninitialized-typed-property sentinel into an AArch64 register.
///
/// Must match `codegen_support::sentinels::UNINITIALIZED_TYPED_PROPERTY_SENTINEL`
/// (`0x7fff_ffff_ffff_fffd`) exactly, or a property that never got a value would be
/// exported as garbage instead of being skipped.
fn emit_uninit_sentinel_aarch64(emitter: &mut Emitter, reg: &str) {
    emitter.instruction(&format!("movz {}, #0xfffd", reg));                     // low halfword of the uninitialized-typed-property sentinel
    emitter.instruction(&format!("movk {}, #0xffff, lsl #16", reg));            // second halfword of the uninitialized sentinel
    emitter.instruction(&format!("movk {}, #0xffff, lsl #32", reg));            // third halfword of the uninitialized sentinel
    emitter.instruction(&format!("movk {}, #0x7fff, lsl #48", reg));            // top halfword of the uninitialized sentinel
}

/// `__rt_obj_prop_value`: value of an object's Nth renderable property, boxed.
///
/// Input: AArch64 x0=object x1=index / x86_64 rdi=object rsi=index.
/// Output: AArch64 x0 / x86_64 rax = a FRESHLY allocated Mixed cell the caller
/// owns. Anything that is not a readable property boxes canonical PHP null.
pub fn emit_obj_prop_value(emitter: &mut Emitter) {
    emit_prop_value(emitter, "__rt_obj_prop_value", "_class_prop_desc_ptrs", PROP_DESC_ROW_BYTES, true);
    emit_prop_value(emitter, "__rt_obj_prop_cast_value", "_class_serprop_ptrs", SERPROP_ROW_BYTES, false);
}

/// Emits one boxed property reader named `p` over the descriptor table `table` whose rows are
/// `row_bytes` wide. `dynamic` also serves ordinals past the declared rows from the dynamic-property
/// hash; the cast reader (`false`) boxes null there, its walker never asks for them.
fn emit_prop_value(emitter: &mut Emitter, p: &str, table: &str, row_bytes: u64, dynamic: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_obj_prop_value_linux_x86_64(emitter, p, table, row_bytes, dynamic);
        return;
    }

    emitter.blank();
    emitter.comment(&format!("--- runtime: {p} ---"));
    emitter.label_global(p);

    // Frame (32 bytes): [16] saved x29, [24] saved x30.
    emitter.instruction("sub sp, sp, #32");                                     // allocate the property-read frame
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the property-read frame pointer

    emitter.instruction(&format!("cbz x0, {p}_null"));                    // a non-object value has no properties
    emitter.instruction("cmp x1, #0");                                          // reject a negative index before scaling it
    emitter.instruction(&format!("b.lt {p}_null"));                       // out-of-range indices box PHP null
    emitter.instruction("ldr x9, [x0]");                                        // load the runtime class id from the object header
    abi::emit_symbol_address(emitter, "x10", "_class_gc_desc_count");           // resolve the class-id table extent
    emitter.instruction("ldr x10, [x10]");                                      // load the number of registered class ids
    emitter.instruction("cmp x9, x10");                                         // is the class id within the descriptor table?
    emitter.instruction(&format!("b.hs {p}_null"));                       // an unknown class has no readable properties
    abi::emit_symbol_address(emitter, "x11", table);          // resolve the per-class descriptor pointer table
    emitter.instruction("ldr x11, [x11, x9, lsl #3]");                          // load this class's property descriptor
    emitter.instruction("ldr x12, [x11]");                                      // load the descriptor row count
    emitter.instruction("cmp x1, x12");                                         // is the requested index within the row count?
    emitter.instruction(&format!("b.hs {p}_{}", if dynamic { "dyn" } else { "null" }));                        // past the declared rows → a dynamic property
    emitter.instruction(&format!("mov x13, #{}", row_bytes));         // each descriptor row is `row_bytes` wide
    emitter.instruction("mul x13, x1, x13");                                    // byte offset of this property's row
    emitter.instruction("add x13, x11, x13");                                   // advance into the descriptor
    emitter.instruction("add x13, x13, #8");                                    // skip the leading row-count word
    emitter.instruction("ldr x14, [x13, #16]");                                 // load the property's byte offset within the object
    emitter.instruction("add x14, x0, x14");                                    // resolve the absolute property slot address
    emitter.instruction("ldr x0, [x13, #24]");                                  // load the logical tag and native storage flags
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "x14", "x0", "x2", &format!("{p}_slot"));
    emit_uninit_sentinel_aarch64(emitter, "x16");                               // materialize the uninitialized-property marker
    emitter.instruction("cmp x2, x16");                                         // is this property still uninitialized?
    emitter.instruction(&format!("b.eq {p}_null"));                       // PHP omits it, so report PHP null
    emitter.instruction("ldr x1, [x14]");                                       // load the slot low word (the payload)
    emitter.instruction("ldr x2, [x14, #8]");                                   // read the initialized payload's high word
    emit_resolve_tagged_scalar_property_tag(emitter, "x0", "x2");

    emitter.label(&format!("{p}_tagged"));
    emitter.instruction("and x9, x0, #255");                                    // low byte = reference marker?
    emitter.instruction("cmp x9, #14");                                         // is this a reference cell?
    emitter.instruction(&format!("b.ne {p}_dispatch"));                         // ordinary tags keep their payload
    emitter.instruction(&format!("cbz x1, {p}_null"));                          // an absent cell is PHP null
    emitter.instruction("ldr x10, [x1, #-8]");                                  // read the cell's payload descriptor
    emitter.instruction("ubfx x10, x10, #8, #7");                               // isolate the stored payload tag
    emitter.instruction("cmp x10, #7");                                         // is the payload a boxed Mixed cell?
    emitter.instruction(&format!("b.eq {p}_ref_boxed"));                        // boxed payloads unbox to their concrete tag
    emitter.instruction("lsr x9, x0, #8");                                      // else use the declared runtime tag
    emitter.instruction("and x9, x9, #255");                                    // isolate the declared tag
    emitter.instruction("ldr x10, [x1]");                                       // cell low word = payload
    emitter.instruction("ldr x11, [x1, #8]");                                   // cell high word = payload length/pointer
    emitter.instruction("cmp x9, #12");                                         // an inline tagged scalar keeps its tag in the high word
    emitter.instruction(&format!("b.ne {p}_ref_plain"));                        // ordinary scalars use the declared tag
    emitter.instruction("mov x9, x11");                                         // tagged scalar: high word is the runtime tag
    emitter.instruction("mov x11, #0");                                         // and carries no payload high word
    emitter.label(&format!("{p}_ref_plain"));
    emitter.instruction("mov x0, x9");                                          // dereferenced payload tag
    emitter.instruction("mov x1, x10");                                         // dereferenced low word
    emitter.instruction("mov x2, x11");                                         // dereferenced high word
    emitter.instruction(&format!("b {p}_dispatch"));                            // box the decoded payload
    emitter.label(&format!("{p}_ref_boxed"));
    emitter.instruction("ldr x0, [x1]");                                        // dereference the boxed Mixed cell
    emitter.instruction("bl __rt_mixed_unbox");                                 // x0=inner tag, x1=lo, x2=hi
    emitter.label(&format!("{p}_dispatch"));
    emitter.instruction("cmp x0, #4");                                          // only pointer-shaped tags can carry a null payload
    emitter.instruction(&format!("b.lt {p}_box"));                        // scalar payloads box exactly as stored
    emit_branch_if_null_container(emitter, "x1", "x9", &format!("{p}_null")); // a zero/sentinel pointer is PHP null
    emitter.instruction("cmp x0, #7");                                          // does the slot already hold a boxed Mixed cell?
    emitter.instruction(&format!("b.ne {p}_box"));                        // a direct payload boxes as-is
    emitter.instruction("mov x0, x1");                                          // pass the existing cell to the unboxer
    emitter.instruction("bl __rt_mixed_unbox");                                 // x0=inner tag, x1=lo, x2=hi — re-box for a fresh copy

    emitter.label(&format!("{p}_box"));
    emitter.instruction("bl __rt_mixed_from_value");                            // x0 = freshly owned Mixed cell
    emitter.instruction(&format!("b {p}_done"));                          // return the boxed property value

    if dynamic { // the cast reader has no dynamic rows, so it never branches here
    emitter.label(&format!("{p}_dyn"));
    emitter.instruction("sub x1, x1, x12");                                     // index past the declared rows = dynamic ordinal
    emitter.instruction("bl __rt_obj_dyn_prop_at");                             // x0=found x3=lo x4=hi x5=tag
    emitter.instruction(&format!("cbz x0, {p}_null"));                    // no such dynamic property → PHP null
    emitter.instruction("mov x0, x5");                                          // dynamic value tag → boxing path
    emitter.instruction("mov x1, x3");                                          // dynamic value low word → boxing path
    emitter.instruction("mov x2, x4");                                          // dynamic value high word → boxing path
    emitter.instruction(&format!("b {p}_tagged"));                        // box a fresh copy exactly like a declared slot

    }
    emitter.label(&format!("{p}_null"));
    emitter.instruction("mov x0, #8");                                          // runtime tag 8 = canonical PHP null
    abi::emit_load_int_immediate(emitter, "x1", NULL_SENTINEL);                 // null payload uses the shared in-band sentinel
    emitter.instruction("mov x2, #0");                                          // null carries no high payload word
    emitter.instruction("bl __rt_mixed_from_value");                            // box PHP null for the caller

    emitter.label(&format!("{p}_done"));
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the property-read frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the Linux x86_64 boxed property reader.
fn emit_obj_prop_value_linux_x86_64(emitter: &mut Emitter, p: &str, table: &str, row_bytes: u64, dynamic: bool) {
    emitter.blank();
    emitter.comment(&format!("--- runtime: {p} ---"));
    emitter.label_global(p);

    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the property-read frame pointer
    emitter.instruction("sub rsp, 16");                                         // allocate the property-read frame

    emitter.instruction("test rdi, rdi");                                       // a non-object value has no properties
    emitter.instruction(&format!("jz {p}_null_x86"));                     // box PHP null
    emitter.instruction("cmp rsi, 0");                                          // reject a negative index before scaling it
    emitter.instruction(&format!("jl {p}_null_x86"));                     // out-of-range indices box PHP null
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // load the runtime class id from the object header
    abi::emit_symbol_address(emitter, "r10", "_class_gc_desc_count");           // resolve the class-id table extent
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the number of registered class ids
    emitter.instruction("cmp r9, r10");                                         // is the class id within the descriptor table?
    emitter.instruction(&format!("jae {p}_null_x86"));                    // an unknown class has no readable properties
    abi::emit_symbol_address(emitter, "r11", table);          // resolve the per-class descriptor pointer table
    emitter.instruction("mov r11, QWORD PTR [r11 + r9 * 8]");                   // load this class's property descriptor
    emitter.instruction("mov r10, QWORD PTR [r11]");                            // load the descriptor row count
    emitter.instruction("cmp rsi, r10");                                        // is the requested index within the row count?
    emitter.instruction(&format!("jae {p}_{}_x86", if dynamic { "dyn" } else { "null" }));                     // past the declared rows → a dynamic property
    emitter.instruction("mov rax, rsi");                                        // copy the index for row-offset scaling
    emitter.instruction(&format!("imul rax, rax, {}", row_bytes));    // each descriptor row is `row_bytes` wide
    emitter.instruction("add rax, r11");                                        // advance into the descriptor
    emitter.instruction("add rax, 8");                                          // skip the leading row-count word
    emitter.instruction("mov r10, QWORD PTR [rax + 16]");                       // load the property's byte offset within the object
    emitter.instruction("add r10, rdi");                                        // resolve the absolute property slot address
    emitter.instruction("mov r9, QWORD PTR [rax + 24]");                        // load the logical tag and native storage flags
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "r10", "r9", "rsi", &format!("{p}_slot"));
    emitter.instruction("movabs r8, 0x7ffffffffffffffd");                       // materialize the uninitialized-property marker
    emitter.instruction("cmp rsi, r8");                                         // is this property still uninitialized?
    emitter.instruction(&format!("je {p}_null_x86"));                     // PHP omits it, so report PHP null
    emitter.instruction("mov rdi, QWORD PTR [r10]");                            // load the slot low word (the payload)
    emitter.instruction("mov rsi, QWORD PTR [r10 + 8]");                        // read the initialized payload's high word
    emitter.instruction("mov rax, r9");                                         // pass the logical tag after removing storage flags
    emit_resolve_tagged_scalar_property_tag(emitter, "rax", "rsi");

    emitter.label(&format!("{p}_tagged_x86"));
    emitter.instruction("mov rcx, rax");                                        // copy the tag for the reference test
    emitter.instruction("and rcx, 255");                                        // low byte = reference marker?
    emitter.instruction("cmp rcx, 14");                                         // is this a reference cell?
    emitter.instruction(&format!("jne {p}_dispatch_x86"));                      // ordinary tags keep their payload
    emitter.instruction("test rdi, rdi");                                       // does the cell pointer exist?
    emitter.instruction(&format!("jz {p}_null_x86"));                           // an absent cell is PHP null
    emitter.instruction("mov r9, QWORD PTR [rdi - 8]");                         // read the cell's payload descriptor
    emitter.instruction("shr r9, 8");                                           // move the payload descriptor down
    emitter.instruction("and r9, 127");                                         // isolate the stored payload tag
    emitter.instruction("cmp r9, 7");                                           // is the payload a boxed Mixed cell?
    emitter.instruction(&format!("je {p}_ref_boxed_x86"));                      // boxed payloads unbox to their concrete tag
    emitter.instruction("mov rcx, rax");                                        // copy the encoded tag
    emitter.instruction("shr rcx, 8");                                          // move the declared tag down
    emitter.instruction("and rcx, 255");                                        // isolate the declared tag
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // cell low word = payload
    emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                        // cell high word = payload length/pointer
    emitter.instruction("cmp rcx, 12");                                         // an inline tagged scalar keeps its tag in the high word
    emitter.instruction(&format!("jne {p}_ref_plain_x86"));                     // ordinary scalars use the declared tag
    emitter.instruction("mov rcx, r10");                                        // tagged scalar: high word is the runtime tag
    emitter.instruction("xor r10d, r10d");                                      // and carries no payload high word
    emitter.label(&format!("{p}_ref_plain_x86"));
    emitter.instruction("mov rax, rcx");                                        // dereferenced payload tag
    emitter.instruction("mov rdi, r9");                                         // dereferenced low word
    emitter.instruction("mov rsi, r10");                                        // dereferenced high word
    emitter.instruction(&format!("jmp {p}_dispatch_x86"));                      // box the decoded payload
    emitter.label(&format!("{p}_ref_boxed_x86"));
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // dereference the boxed Mixed cell
    emitter.instruction("call __rt_mixed_unbox");                               // rax=inner tag, rdi=lo, rdx=hi
    emitter.instruction("mov rsi, rdx");                                        // boxing reads the high word from rsi
    emitter.label(&format!("{p}_dispatch_x86"));
    emitter.instruction("cmp rax, 4");                                          // only pointer-shaped tags can carry a null payload
    emitter.instruction(&format!("jl {p}_box_x86"));                      // scalar payloads box exactly as stored
    emit_branch_if_null_container(emitter, "rdi", "r9", &format!("{p}_null_x86")); // a zero/sentinel pointer is PHP null
    emitter.instruction("cmp rax, 7");                                          // does the slot already hold a boxed Mixed cell?
    emitter.instruction(&format!("jne {p}_box_x86"));                     // a direct payload boxes as-is
    emitter.instruction("mov rax, rdi");                                        // pass the existing cell to the unboxer
    emitter.instruction("call __rt_mixed_unbox");                               // rax=inner tag, rdi=lo, rdx=hi
    emitter.instruction("mov rsi, rdx");                                        // unbox reports the high word in rdx; boxing reads it from rsi

    emitter.label(&format!("{p}_box_x86"));
    emitter.instruction("call __rt_mixed_from_value");                          // rax = freshly owned Mixed cell
    emitter.instruction(&format!("jmp {p}_done_x86"));                    // return the boxed property value

    if dynamic { // the cast reader has no dynamic rows, so it never branches here
    emitter.label(&format!("{p}_dyn_x86"));
    emitter.instruction("sub rsi, r10");                                        // index past the declared rows = dynamic ordinal
    emitter.instruction("call __rt_obj_dyn_prop_at");                           // rax=found rcx=lo r8=hi r9=tag
    emitter.instruction("test rax, rax");                                       // was the dynamic property found?
    emitter.instruction(&format!("jz {p}_null_x86"));                     // no such dynamic property → PHP null
    emitter.instruction("mov rax, r9");                                         // dynamic value tag → boxing path
    emitter.instruction("mov rdi, rcx");                                        // dynamic value low word → boxing path
    emitter.instruction("mov rsi, r8");                                         // dynamic value high word → boxing path
    emitter.instruction(&format!("jmp {p}_tagged_x86"));                  // box a fresh copy exactly like a declared slot

    }
    emitter.label(&format!("{p}_null_x86"));
    emitter.instruction("mov rax, 8");                                          // runtime tag 8 = canonical PHP null
    abi::emit_load_int_immediate(emitter, "rdi", NULL_SENTINEL);                // null payload uses the shared in-band sentinel
    emitter.instruction("xor esi, esi");                                        // null carries no high payload word
    emitter.instruction("call __rt_mixed_from_value");                          // box PHP null for the caller

    emitter.label(&format!("{p}_done_x86"));
    emitter.instruction("add rsp, 16");                                         // release the property-read frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return to caller
}
