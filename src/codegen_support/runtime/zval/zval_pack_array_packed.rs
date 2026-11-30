//! Purpose:
//! Emits the `__rt_zval_pack_array_packed` runtime helper that builds a PHP
//! packed `zend_array` (HashTable) from an elephc indexed array.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::zval`,
//!   and from `__rt_zval_pack_element` when packing nested indexed arrays.
//!
//! Key details:
//! - Builds a packed HashTable (`nTableMask = -2`, two `HT_INVALID_IDX`
//!   sentinels, then `nTableSize` 32-byte Buckets). Each elephc element is
//!   converted via `__rt_zval_pack_element` and copied into the bucket value
//!   slot; the temporary zval block is then released so the bucket owns the
//!   freshly allocated string/array children.
//! - elephc indexed-array layout: `length@0`, `capacity@8`, `elem_size@16`,
//!   elements at `+24`; the element `value_type` is byte 1 of the kind word at
//!   `arr - 8` (0=int, 1=string, 2=float, 3=bool, 7=mixed cell ptr, 11=tagged,
//!   13=raw `?ptr<T>` word, packed as null for 0 and as an integer otherwise).
//! - Emits both ARM64 and x86_64 variants gated on `emitter.target.arch`.

use crate::codegen_support::emit::Emitter;
use elephc_memoir::interop::zval::array_storage::{
    emit_array_backing,
    ArrayStorage, emit_adopt_child_words, emit_array_header, emit_retire_child_envelope,
};
use crate::codegen_support::platform::Arch;

/// zval_pack_array_packed: build a PHP packed HashTable from an elephc indexed array.
/// Input:  x0 / rax = elephc indexed array pointer
/// Output: x0 / rax = zend_array (HashTable) pointer
pub fn emit_zval_pack_array_packed(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_zval_pack_array_packed_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: zval_pack_array_packed ---");
    emitter.label_global("__rt_zval_pack_array_packed");

    // -- set up stack frame and read the elephc indexed array header --
    emitter.instruction("sub sp, sp, #96");                                     // reserve header/loop slots plus frame records
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the new frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the elephc array pointer
    elephc_memoir::values::packed_slots::emit_load_length(emitter, "x1", "x0");
    emitter.instruction("str x1, [sp, #8]");                                    // save the length
    elephc_memoir::values::array_header::emit_load_element_stride(emitter, "x0", "x1");
    emitter.instruction("str x1, [sp, #16]");                                   // save the elem_size
    elephc_memoir::values::array_header::emit_load_value_type_tag(
        emitter, "x0", "x1",
    );
    emitter.instruction("str x1, [sp, #24]");                                   // save the value_type
    elephc_memoir::values::packed_slots::emit_packed_payload_aarch64(emitter, "x1", "x0");
    emitter.instruction("str x1, [sp, #56]");                                   // save the elements base

    emit_array_backing(emitter, ArrayStorage::Packed);
    emitter.instruction("str xzr, [sp, #48]");                                  // initialize the loop index i = 0

    // -- element loop: convert each elephc element into a bucket zval --
    emitter.label("__rt_zval_pack_array_packed_loop");
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload the length
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload the loop index
    emitter.instruction("cmp x0, x1");                                          // has every element been processed?
    emitter.instruction("b.ge __rt_zval_pack_array_packed_loop_done");          // exit the loop once every element is packed

    // -- compute the element address: elements_base + i * elem_size --
    emitter.instruction("ldr x14, [sp, #56]");                                  // load the elements base
    emitter.instruction("ldr x15, [sp, #16]");                                  // load the element size
    emitter.instruction("ldr x16, [sp, #48]");                                  // reload the loop index
    emitter.instruction("mul x17, x16, x15");                                   // i * elem_size
    emitter.instruction("add x14, x14, x17");                                   // x14 = element address

    // -- dispatch on the value_type to stage (tag, lo, hi) for pack_element --
    emitter.instruction("ldr x15, [sp, #24]");                                  // reload the value_type
    elephc_memoir::emit_compare_array_value_type(emitter, "x15", elephc_memoir::ValueTag::INT);                                         // value_type 0 = int
    emitter.instruction("b.eq __rt_zval_pack_array_packed_vt_int");             // stage the int element for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "x15", elephc_memoir::ValueTag::STRING);                                         // value_type 1 = string
    emitter.instruction("b.eq __rt_zval_pack_array_packed_vt_str");             // stage the string element for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "x15", elephc_memoir::ValueTag::FLOAT);                                         // value_type 2 = float
    emitter.instruction("b.eq __rt_zval_pack_array_packed_vt_float");           // stage the float element for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "x15", elephc_memoir::ValueTag::BOOL);                                         // value_type 3 = bool
    emitter.instruction("b.eq __rt_zval_pack_array_packed_vt_bool");            // stage the bool element for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "x15", elephc_memoir::ValueTag::MIXED);                                         // value_type 7 = nested mixed cell
    emitter.instruction("b.eq __rt_zval_pack_array_packed_vt_mixed");           // stage the nested Mixed cell for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "x15", elephc_memoir::ValueTag::INDEXED_ARRAY);                                         // value_type 4 = nested indexed array
    emitter.instruction("b.eq __rt_zval_pack_array_packed_vt_idxarr");          // stage the nested indexed array for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "x15", elephc_memoir::ValueTag::ASSOC_ARRAY);                                         // value_type 5 = nested associative array
    emitter.instruction("b.eq __rt_zval_pack_array_packed_vt_hasharr");         // stage the nested associative array for pack_element
    elephc_memoir::emit_compare_array_value_type(
        emitter,
        "x15",
        elephc_memoir::ArrayValueType::TAGGED_SCALAR,
    );                                                                           // compare with the canonical tagged-scalar value type
    emitter.instruction("b.eq __rt_zval_pack_array_packed_vt_tagged");          // stage the tagged scalar for pack_element
    elephc_memoir::emit_compare_array_value_type(
        emitter,
        "x15",
        elephc_memoir::ArrayValueType::POINTER_WORD,
    );                                                                           // identify raw nullable pointer words
    emitter.instruction("b.eq __rt_zval_pack_array_packed_vt_pointer");         // stage the pointer word as null or an integer
    emitter.instruction("b __rt_zval_pack_array_packed_vt_null");               // unknown kinds pack as null

    emitter.label("__rt_zval_pack_array_packed_vt_pointer");
    emitter.instruction("ldr x1, [x14]");                                       // lo = the raw pointer word
    emitter.instruction("cbz x1, __rt_zval_pack_array_packed_vt_null");         // the null pointer word packs as PHP null
    emitter.instruction("mov x2, xzr");                                         // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // tag = 0 (a live address is an integer)
    emitter.instruction("b __rt_zval_pack_array_packed_call_elem");             // pack the staged element

    emitter.label("__rt_zval_pack_array_packed_vt_int");
    emitter.instruction("ldr x1, [x14]");                                       // lo = integer value
    emitter.instruction("mov x2, xzr");                                         // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // tag = 0 (int)
    emitter.instruction("b __rt_zval_pack_array_packed_call_elem");             // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_float");
    emitter.instruction("ldr x1, [x14]");                                       // lo = float bits
    emitter.instruction("mov x2, xzr");                                         // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::FLOAT);                                          // tag = 2 (float)
    emitter.instruction("b __rt_zval_pack_array_packed_call_elem");             // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_bool");
    emitter.instruction("ldr x1, [x14]");                                       // lo = bool payload
    emitter.instruction("mov x2, xzr");                                         // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::BOOL);                                          // tag = 3 (bool)
    emitter.instruction("b __rt_zval_pack_array_packed_call_elem");             // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_mixed");
    emitter.instruction("ldr x1, [x14]");                                       // lo = nested mixed cell pointer
    emitter.instruction("mov x2, xzr");                                         // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::MIXED);                                          // tag = 7 (nested)
    emitter.instruction("b __rt_zval_pack_array_packed_call_elem");             // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_idxarr");
    emitter.instruction("ldr x1, [x14]");                                       // lo = nested indexed-array pointer
    emitter.instruction("mov x2, xzr");                                         // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INDEXED_ARRAY);                                          // tag = 4 (indexed array)
    emitter.instruction("b __rt_zval_pack_array_packed_call_elem");             // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_hasharr");
    emitter.instruction("ldr x1, [x14]");                                       // lo = nested associative-array pointer
    emitter.instruction("mov x2, xzr");                                         // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::ASSOC_ARRAY);                                          // tag = 5 (associative array)
    emitter.instruction("b __rt_zval_pack_array_packed_call_elem");             // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_tagged");
    emitter.instruction("ldr x1, [x14]");                                       // lo = tagged payload
    emitter.instruction("ldr x0, [x14, #8]");                                   // tag = tagged runtime tag
    emitter.instruction("mov x2, xzr");                                         // hi = 0
    emitter.instruction("b __rt_zval_pack_array_packed_call_elem");             // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_str");
    emitter.instruction("ldr x1, [x14]");                                       // lo = string pointer
    emitter.instruction("ldr x2, [x14, #8]");                                   // hi = string length
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // tag = 1 (string)
    emitter.instruction("b __rt_zval_pack_array_packed_call_elem");             // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_null");
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::NULL);                                          // tag = 8 (null)
    emitter.instruction("mov x1, xzr");                                         // lo = 0
    emitter.instruction("mov x2, xzr");                                         // hi = 0

    emitter.label("__rt_zval_pack_array_packed_call_elem");
    emitter.instruction("bl __rt_zval_pack_element");                           // x0 = freshly built child zval pointer

    // -- copy the 16-byte zval into the bucket at arData + i*32 --
    emitter.instruction("ldr x9, [sp, #64]");                                   // reload arData
    emitter.instruction("ldr x10, [sp, #48]");                                  // reload i
    emitter.instruction("lsl x11, x10, #5");                                    // i * 32 bytes per bucket
    emitter.instruction("add x12, x9, x11");                                    // x12 = bucket address
    emit_adopt_child_words(emitter, "x12", "x0", "x13");
    emitter.instruction("ldr x14, [sp, #48]");                                  // reload i for the integer key
    emitter.instruction("str x14, [x12, #16]");                                 // bucket.h = i (packed integer key)
    emitter.instruction("str xzr, [x12, #24]");                                 // bucket.key = NULL (packed has no string key)

    // -- release the temporary child zval block (ownership transfers to the bucket) --
    emit_retire_child_envelope(emitter);
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload i
    emitter.instruction("add x9, x9, #1");                                      // advance to the next element
    emitter.instruction("str x9, [sp, #48]");                                   // store the incremented index
    emitter.instruction("b __rt_zval_pack_array_packed_loop");                  // continue the element loop

    emitter.label("__rt_zval_pack_array_packed_loop_done");

    // -- allocate and fill the 56-byte HashTable structure --
    emit_array_header(emitter, ArrayStorage::Packed);
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the stack frame
    emitter.instruction("ret");                                                 // return the zend_array pointer in x0
}

/// x86_64 Linux implementation of `__rt_zval_pack_array_packed`.
/// Input:  rax = elephc indexed array pointer
/// Output: rax = zend_array (HashTable) pointer
fn emit_zval_pack_array_packed_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: zval_pack_array_packed ---");
    emitter.label_global("__rt_zval_pack_array_packed");

    // -- set up stack frame and read the elephc indexed array header --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 96");                                         // reserve header/loop slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the elephc array pointer
    elephc_memoir::values::packed_slots::emit_load_length(emitter, "rcx", "rax");
    emitter.instruction("mov QWORD PTR [rbp - 16], rcx");                       // save the length
    elephc_memoir::values::array_header::emit_load_element_stride(emitter, "rax", "rcx");
    emitter.instruction("mov QWORD PTR [rbp - 24], rcx");                       // save the elem_size
    elephc_memoir::values::array_header::emit_load_value_type_tag(
        emitter, "rax", "rcx",
    );
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save the value_type
    elephc_memoir::values::packed_slots::emit_packed_payload_x86_64(emitter, "rcx", "rax");
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // save the elements base

    emit_array_backing(emitter, ArrayStorage::Packed);
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // initialize the loop index i = 0

    // -- element loop: convert each elephc element into a bucket zval --
    emitter.label("__rt_zval_pack_array_packed_loop");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // reload the length
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // reload the loop index
    emitter.instruction("cmp rax, rcx");                                        // has every element been processed?
    emitter.instruction("jge __rt_zval_pack_array_packed_loop_done");           // exit the loop once every element is packed

    // -- compute the element address: elements_base + i * elem_size --
    emitter.instruction("mov r14, QWORD PTR [rbp - 48]");                       // load the elements base
    emitter.instruction("mov r15, QWORD PTR [rbp - 24]");                       // load the element size
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // reload the loop index
    emitter.instruction("imul rax, r15");                                       // i * elem_size (rdx:rax, but values fit in rax)
    emitter.instruction("add r14, rax");                                        // r14 = element address

    // -- dispatch on the value_type to stage (tag, lo, hi) for pack_element --
    emitter.instruction("mov r15, QWORD PTR [rbp - 32]");                       // reload the value_type
    elephc_memoir::emit_compare_array_value_type(emitter, "r15", elephc_memoir::ValueTag::INT);                                          // value_type 0 = int
    emitter.instruction("je __rt_zval_pack_array_packed_vt_int");               // stage the int element for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "r15", elephc_memoir::ValueTag::STRING);                                          // value_type 1 = string
    emitter.instruction("je __rt_zval_pack_array_packed_vt_str");               // stage the string element for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "r15", elephc_memoir::ValueTag::FLOAT);                                          // value_type 2 = float
    emitter.instruction("je __rt_zval_pack_array_packed_vt_float");             // stage the float element for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "r15", elephc_memoir::ValueTag::BOOL);                                          // value_type 3 = bool
    emitter.instruction("je __rt_zval_pack_array_packed_vt_bool");              // stage the bool element for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "r15", elephc_memoir::ValueTag::MIXED);                                          // value_type 7 = nested mixed cell
    emitter.instruction("je __rt_zval_pack_array_packed_vt_mixed");             // stage the nested Mixed cell for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "r15", elephc_memoir::ValueTag::INDEXED_ARRAY);                                          // value_type 4 = nested indexed array
    emitter.instruction("je __rt_zval_pack_array_packed_vt_idxarr");            // stage the nested indexed array for pack_element
    elephc_memoir::emit_compare_array_value_type(emitter, "r15", elephc_memoir::ValueTag::ASSOC_ARRAY);                                          // value_type 5 = nested associative array
    emitter.instruction("je __rt_zval_pack_array_packed_vt_hasharr");           // stage the nested associative array for pack_element
    elephc_memoir::emit_compare_array_value_type(
        emitter,
        "r15",
        elephc_memoir::ArrayValueType::TAGGED_SCALAR,
    );                                                                           // compare with the canonical tagged-scalar value type
    emitter.instruction("je __rt_zval_pack_array_packed_vt_tagged");            // stage the tagged scalar for pack_element
    elephc_memoir::emit_compare_array_value_type(
        emitter,
        "r15",
        elephc_memoir::ArrayValueType::POINTER_WORD,
    );                                                                           // identify raw nullable pointer words
    emitter.instruction("je __rt_zval_pack_array_packed_vt_pointer");           // stage the pointer word as null or an integer
    emitter.instruction("jmp __rt_zval_pack_array_packed_vt_null");             // unknown kinds pack as null

    emitter.label("__rt_zval_pack_array_packed_vt_pointer");
    emitter.instruction("mov rdi, QWORD PTR [r14]");                            // lo = the raw pointer word
    emitter.instruction("test rdi, rdi");                                       // is this the null pointer word?
    emitter.instruction("jz __rt_zval_pack_array_packed_vt_null");              // the null pointer word packs as PHP null
    emitter.instruction("xor rsi, rsi");                                        // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    emitter.instruction("jmp __rt_zval_pack_array_packed_call_elem");           // pack the staged element

    emitter.label("__rt_zval_pack_array_packed_vt_int");
    emitter.instruction("mov rdi, QWORD PTR [r14]");                            // lo = integer value
    emitter.instruction("xor rsi, rsi");                                        // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    emitter.instruction("jmp __rt_zval_pack_array_packed_call_elem");           // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_float");
    emitter.instruction("mov rdi, QWORD PTR [r14]");                            // lo = float bits
    emitter.instruction("xor rsi, rsi");                                        // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::FLOAT);                                          // tag = 2 (float)
    emitter.instruction("jmp __rt_zval_pack_array_packed_call_elem");           // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_bool");
    emitter.instruction("mov rdi, QWORD PTR [r14]");                            // lo = bool payload
    emitter.instruction("xor rsi, rsi");                                        // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::BOOL);                                          // tag = 3 (bool)
    emitter.instruction("jmp __rt_zval_pack_array_packed_call_elem");           // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_mixed");
    emitter.instruction("mov rdi, QWORD PTR [r14]");                            // lo = nested mixed cell pointer
    emitter.instruction("xor rsi, rsi");                                        // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::MIXED);                                          // tag = 7 (nested)
    emitter.instruction("jmp __rt_zval_pack_array_packed_call_elem");           // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_idxarr");
    emitter.instruction("mov rdi, QWORD PTR [r14]");                            // lo = nested indexed-array pointer
    emitter.instruction("xor rsi, rsi");                                        // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INDEXED_ARRAY);                                          // tag = 4 (indexed array)
    emitter.instruction("jmp __rt_zval_pack_array_packed_call_elem");           // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_hasharr");
    emitter.instruction("mov rdi, QWORD PTR [r14]");                            // lo = nested associative-array pointer
    emitter.instruction("xor rsi, rsi");                                        // hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::ASSOC_ARRAY);                                          // tag = 5 (associative array)
    emitter.instruction("jmp __rt_zval_pack_array_packed_call_elem");           // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_tagged");
    emitter.instruction("mov rdi, QWORD PTR [r14]");                            // lo = tagged payload
    emitter.instruction("mov rax, QWORD PTR [r14 + 8]");                        // tag = tagged runtime tag
    emitter.instruction("xor rsi, rsi");                                        // hi = 0
    emitter.instruction("jmp __rt_zval_pack_array_packed_call_elem");           // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_str");
    emitter.instruction("mov rdi, QWORD PTR [r14]");                            // lo = string pointer
    emitter.instruction("mov rsi, QWORD PTR [r14 + 8]");                        // hi = string length
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::STRING);                                          // tag = 1 (string)
    emitter.instruction("jmp __rt_zval_pack_array_packed_call_elem");           // pack the staged element
    emitter.label("__rt_zval_pack_array_packed_vt_null");
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::NULL);                                          // tag = 8 (null)
    emitter.instruction("xor edi, edi");                                        // lo = 0
    emitter.instruction("xor esi, esi");                                        // hi = 0

    emitter.label("__rt_zval_pack_array_packed_call_elem");
    emitter.instruction("call __rt_zval_pack_element");                         // rax = freshly built child zval pointer

    // -- copy the 16-byte zval into the bucket at arData + i*32 --
    emitter.instruction("mov r9, QWORD PTR [rbp - 64]");                        // reload arData
    emitter.instruction("mov r10, QWORD PTR [rbp - 80]");                       // reload i
    emitter.instruction("shl r10, 5");                                          // i * 32 bytes per bucket
    emitter.instruction("lea r12, [r9 + r10]");                                 // r12 = bucket address
    emit_adopt_child_words(emitter, "r12", "rax", "rcx");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 80]");                       // reload i for the integer key
    emitter.instruction("mov QWORD PTR [r12 + 16], rcx");                       // bucket.h = i (packed integer key)
    emitter.instruction("mov QWORD PTR [r12 + 24], 0");                         // bucket.key = NULL (packed has no string key)

    // -- release the temporary child zval block (ownership transfers to the bucket) --
    emit_retire_child_envelope(emitter);
    emitter.instruction("mov r9, QWORD PTR [rbp - 80]");                        // reload i
    emitter.instruction("inc r9");                                              // advance to the next element
    emitter.instruction("mov QWORD PTR [rbp - 80], r9");                        // store the incremented index
    emitter.instruction("jmp __rt_zval_pack_array_packed_loop");                // continue the element loop

    emitter.label("__rt_zval_pack_array_packed_loop_done");

    // -- allocate and fill the 56-byte HashTable structure --
    emit_array_header(emitter, ArrayStorage::Packed);
    emitter.instruction("add rsp, 96");                                         // release the local slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the zend_array pointer in rax
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Empty packed arrays publish Zend's sentinel before crossing any supported target boundary.
    #[test]
    fn empty_packed_arrays_keep_zend_negative_append_semantics_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_zval_pack_array_packed(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_zval_pack_array_packed_next_ready:"), "{name}: {asm}");
            if name == "linux-x86_64" {
                assert!(asm.contains("shl rcx, 63"), "{name}: {asm}");
            } else {
                assert!(asm.contains("movz x9, #0x8000, lsl #48"), "{name}: {asm}");
            }
        }
    }
}
