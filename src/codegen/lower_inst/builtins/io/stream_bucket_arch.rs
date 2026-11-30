//! Purpose:
//! AArch64 and x86_64 stream bucket object lowering.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

/// Emits the AArch64 body for `stream_bucket_new`.
pub(super) fn lower_stream_bucket_new_aarch64(ctx: &mut FunctionContext<'_>) {
    abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_new");
    abi::emit_push_reg(ctx.emitter, "x0");
    ctx.emitter.instruction("ldr x1, [sp, #16]");                               // reload the bucket data string pointer
    ctx.emitter.instruction("ldr x2, [sp, #24]");                               // reload the bucket data string length
    elephc_memoir::emit_load_value_tag(ctx.emitter, "x0", elephc_memoir::ValueTag::STRING);                                      // runtime tag 1 = string
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    ctx.emitter.instruction("mov x3, x0");                                      // pass boxed data as the stdClass property value
    abi::emit_pop_reg(ctx.emitter, "x0");
    abi::emit_push_reg(ctx.emitter, "x0");
    let (data_sym, data_len) = ctx.data.add_string(b"data");
    abi::emit_symbol_address(ctx.emitter, "x1", &data_sym);
    ctx.emitter.instruction(&format!("mov x2, #{}", data_len));                 // pass the `data` property-name length
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_set");
    ctx.emitter.instruction("ldr x1, [sp, #24]");                               // use the original string length as datalen
    ctx.emitter.instruction("mov x2, #0");                                      // integer Mixed payloads do not use the high word
    elephc_memoir::emit_load_value_tag(ctx.emitter, "x0", elephc_memoir::ValueTag::INT);                                      // runtime tag 0 = int
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    ctx.emitter.instruction("mov x3, x0");                                      // pass boxed datalen as the property value
    abi::emit_pop_reg(ctx.emitter, "x0");
    let (datalen_sym, datalen_len) = ctx.data.add_string(b"datalen");
    abi::emit_symbol_address(ctx.emitter, "x1", &datalen_sym);
    ctx.emitter.instruction(&format!("mov x2, #{}", datalen_len));              // pass the `datalen` property-name length
    abi::emit_push_reg(ctx.emitter, "x0");
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_set");
    abi::emit_pop_reg(ctx.emitter, "x0");
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.instruction("mov x1, x0");                                      // pass the bucket object pointer as the Mixed payload
    ctx.emitter.instruction("mov x2, #0");                                      // object Mixed payloads do not use the high word
    elephc_memoir::emit_load_value_tag(ctx.emitter, "x0", elephc_memoir::ValueTag::OBJECT);                                      // runtime tag 6 = object
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    // -- boxing retained the bucket; retire the constructor's original object owner --
    abi::emit_push_reg(ctx.emitter, "x0");
    abi::emit_load_from_address(ctx.emitter, "x0", "x0", 8);
    abi::emit_call_label(ctx.emitter, "__rt_decref_object");
    abi::emit_pop_reg(ctx.emitter, "x0");
}

/// Emits the x86_64 body for `stream_bucket_new`.
pub(super) fn lower_stream_bucket_new_x86_64(ctx: &mut FunctionContext<'_>) {
    abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_new");
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");                   // reload the bucket data string pointer
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 24]");                   // reload the bucket data string length
    elephc_memoir::emit_load_value_tag(ctx.emitter, "rax", elephc_memoir::ValueTag::STRING);                                      // runtime tag 1 = string
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    ctx.emitter.instruction("mov rcx, rax");                                    // pass boxed data as the stdClass property value
    abi::emit_pop_reg(ctx.emitter, "rax");
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.emitter.instruction("mov rdi, rax");                                    // pass the bucket object as the first stdClass argument
    let (data_sym, data_len) = ctx.data.add_string(b"data");
    abi::emit_symbol_address(ctx.emitter, "rsi", &data_sym);
    ctx.emitter.instruction(&format!("mov rdx, {}", data_len));                 // pass the `data` property-name length
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_set");
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 24]");                   // use the original string length as datalen
    ctx.emitter.instruction("xor esi, esi");                                    // integer Mixed payloads do not use the high word
    elephc_memoir::emit_load_value_tag(ctx.emitter, "rax", elephc_memoir::ValueTag::INT);                                      // runtime tag 0 = int
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    ctx.emitter.instruction("mov rcx, rax");                                    // pass boxed datalen as the property value
    abi::emit_pop_reg(ctx.emitter, "rdi");
    abi::emit_push_reg(ctx.emitter, "rdi");
    let (datalen_sym, datalen_len) = ctx.data.add_string(b"datalen");
    abi::emit_symbol_address(ctx.emitter, "rsi", &datalen_sym);
    ctx.emitter.instruction(&format!("mov rdx, {}", datalen_len));              // pass the `datalen` property-name length
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_set");
    abi::emit_pop_reg(ctx.emitter, "rdi");
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.instruction("xor esi, esi");                                    // object Mixed payloads do not use the high word
    elephc_memoir::emit_load_value_tag(ctx.emitter, "rax", elephc_memoir::ValueTag::OBJECT);                                      // runtime tag 6 = object
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    // -- boxing retained the bucket; retire the constructor's original object owner --
    abi::emit_push_reg(ctx.emitter, "rax");
    abi::emit_load_from_address(ctx.emitter, "rax", "rax", 8);
    abi::emit_call_label(ctx.emitter, "__rt_decref_object");
    abi::emit_pop_reg(ctx.emitter, "rax");
}

/// Emits the AArch64 body for stream bucket insertion at the requested end.
pub(super) fn lower_stream_bucket_insert_aarch64(
    ctx: &mut FunctionContext<'_>,
    bucket: ValueId,
    brigade_is_mixed: bool,
    prepend: bool,
    buckets_sym: &str,
    buckets_len: usize,
    done: &str,
    init: &str,
    existing: &str,
) -> Result<()> {
    if brigade_is_mixed {
        ctx.emitter.instruction(&format!("cbz x0, {}", done));                  // null Mixed means there is no brigade to mutate
        elephc_memoir::layout::emit_load_mixed_tag(ctx.emitter, "x9", "x0");
        elephc_memoir::emit_compare_value_tag(ctx.emitter, "x9", elephc_memoir::ValueTag::OBJECT);                                  // tag 6 identifies object values
        ctx.emitter.instruction(&format!("b.ne {}", done));                     // non-object brigades are ignored
        ctx.emitter.instruction("ldr x0, [x0, #8]");                            // unbox the stdClass object pointer
    }
    ctx.emitter.instruction(&format!("cbz x0, {}", done));                      // null brigade objects are ignored
    abi::emit_push_reg(ctx.emitter, "x0");
    ctx.load_value_to_result(bucket)?;
    abi::emit_push_reg(ctx.emitter, "x0");
    ctx.emitter.instruction("ldr x0, [sp, #16]");                               // reload the brigade object for `_buckets` lookup
    abi::emit_symbol_address(ctx.emitter, "x1", buckets_sym);
    ctx.emitter.instruction(&format!("mov x2, #{}", buckets_len));              // pass the `_buckets` property-name length
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_get");
    abi::emit_push_reg(ctx.emitter, "x0");
    ctx.emitter.instruction(&format!("cbz x0, {}", init));                      // missing `_buckets` property allocates a fresh array
    elephc_memoir::layout::emit_load_mixed_tag(ctx.emitter, "x9", "x0");
    elephc_memoir::emit_compare_value_tag(ctx.emitter, "x9", elephc_memoir::ValueTag::INDEXED_ARRAY);                                      // tag 4 identifies indexed arrays
    ctx.emitter.instruction(&format!("b.ne {}", init));                         // non-array `_buckets` allocates a fresh array
    ctx.emitter.instruction("ldr x9, [x0, #8]");                                // unbox the indexed-array pointer
    ctx.emitter.instruction(&format!("cbz x9, {}", init));                      // null array payload allocates a fresh array
    ctx.emitter.instruction("mov x0, x9");                                      // retain the existing indexed array independently
    // -- acquire an array lease before retiring the owned property getter --
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_push_reg(ctx.emitter, "x0");
    abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 16);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(ctx.emitter, "x0");
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.instruction(&format!("b {}", existing));                        // skip fresh-array allocation

    ctx.emitter.label(init);
    abi::emit_pop_reg(ctx.emitter, "x0");
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    ctx.emitter.instruction("mov x0, #4");                                      // initial bucket-array capacity
    ctx.emitter.instruction("mov x1, #8");                                      // bucket-array elements are Mixed-cell pointers
    abi::emit_call_label(ctx.emitter, "__rt_array_new");
    elephc_memoir::values::array_header::emit_result_value_type_stamp(ctx.emitter, elephc_memoir::ValueTag::MIXED);

    ctx.emitter.label(existing);
    // -- protect the independent array lease while COW, growth and boxing can allocate --
    abi::emit_push_reg(ctx.emitter, "x0");
    abi::emit_temporary_stack_address(ctx.emitter, "x11", 0);
    abi::emit_push_call_operand_owner(ctx.emitter, "x11", false);
    abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 48);
    abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 64);
    abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
    elephc_memoir::values::packed_slots::emit_publish_appended_owner(ctx.emitter, 48, 80);
    if prepend {
        let shift = ctx.next_label("sbp_shift");
        let insert = ctx.next_label("sbp_insert");
        elephc_memoir::values::packed_slots::emit_rotate_tail_to_front(ctx.emitter, &shift, &insert);
    }
    ctx.emitter.instruction("mov x1, x0");                                      // pass the bucket array as the Mixed payload
    ctx.emitter.instruction("mov x2, #0");                                      // indexed-array Mixed payloads do not use the high word
    elephc_memoir::emit_load_value_tag(ctx.emitter, "x0", elephc_memoir::ValueTag::INDEXED_ARRAY);                                      // runtime tag 4 = indexed array
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    // -- keep the box while consuming the now-shared array lease and its unwind record --
    abi::emit_push_reg(ctx.emitter, "x0");
    abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 64);
    abi::emit_store_zero_to_address(ctx.emitter, "sp", 64);
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, "x0");
    abi::emit_pop_call_operand_owner(ctx.emitter);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.instruction("mov x3, x0");                                      // pass the boxed array as the stdClass property value
    ctx.emitter.instruction("ldr x0, [sp, #16]");                               // reload the brigade object
    abi::emit_symbol_address(ctx.emitter, "x1", buckets_sym);
    ctx.emitter.instruction(&format!("mov x2, #{}", buckets_len));              // pass the `_buckets` property-name length
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_set");
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    ctx.emitter.label(done);
    Ok(())
}

/// Emits the x86_64 body for stream bucket insertion at the requested end.
pub(super) fn lower_stream_bucket_insert_x86_64(
    ctx: &mut FunctionContext<'_>,
    bucket: ValueId,
    brigade_is_mixed: bool,
    prepend: bool,
    buckets_sym: &str,
    buckets_len: usize,
    done: &str,
    init: &str,
    existing: &str,
) -> Result<()> {
    if brigade_is_mixed {
        ctx.emitter.instruction("test rax, rax");                               // null Mixed means there is no brigade to mutate
        ctx.emitter.instruction(&format!("jz {}", done));                       // skip mutation when the brigade is null
        elephc_memoir::layout::emit_load_mixed_tag(ctx.emitter, "r10", "rax");
        elephc_memoir::emit_compare_value_tag(ctx.emitter, "r10", elephc_memoir::ValueTag::OBJECT);                                  // tag 6 identifies object values
        ctx.emitter.instruction(&format!("jne {}", done));                      // non-object brigades are ignored
        ctx.emitter.instruction("mov rax, QWORD PTR [rax + 8]");                // unbox the stdClass object pointer
    }
    ctx.emitter.instruction("test rax, rax");                                   // null brigade objects are ignored
    ctx.emitter.instruction(&format!("jz {}", done));                           // skip mutation when the brigade object is null
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.load_value_to_result(bucket)?;
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");                   // reload the brigade object for `_buckets` lookup
    abi::emit_symbol_address(ctx.emitter, "rsi", buckets_sym);
    ctx.emitter.instruction(&format!("mov rdx, {}", buckets_len));              // pass the `_buckets` property-name length
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_get");
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.emitter.instruction("test rax, rax");                                   // missing `_buckets` property allocates a fresh array
    ctx.emitter.instruction(&format!("jz {}", init));                           // branch to fresh-array allocation
    elephc_memoir::layout::emit_load_mixed_tag(ctx.emitter, "r10", "rax");
    elephc_memoir::emit_compare_value_tag(ctx.emitter, "r10", elephc_memoir::ValueTag::INDEXED_ARRAY);                                      // tag 4 identifies indexed arrays
    ctx.emitter.instruction(&format!("jne {}", init));                          // non-array `_buckets` allocates a fresh array
    ctx.emitter.instruction("mov r10, QWORD PTR [rax + 8]");                    // unbox the indexed-array pointer
    ctx.emitter.instruction("test r10, r10");                                   // null array payload allocates a fresh array
    ctx.emitter.instruction(&format!("jz {}", init));                           // branch to fresh-array allocation
    ctx.emitter.instruction("mov rax, r10");                                    // retain the existing indexed array independently
    // -- acquire an array lease before retiring the owned property getter --
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_push_reg(ctx.emitter, "rax");
    abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 16);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(ctx.emitter, "rax");
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.instruction(&format!("jmp {}", existing));                      // skip fresh-array allocation

    ctx.emitter.label(init);
    abi::emit_pop_reg(ctx.emitter, "rax");
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    ctx.emitter.instruction("mov rdi, 4");                                      // initial bucket-array capacity
    ctx.emitter.instruction("mov rsi, 8");                                      // bucket-array elements are Mixed-cell pointers
    abi::emit_call_label(ctx.emitter, "__rt_array_new");
    elephc_memoir::values::array_header::emit_result_value_type_stamp(ctx.emitter, elephc_memoir::ValueTag::MIXED);

    ctx.emitter.label(existing);
    // -- protect the independent array lease while COW, growth and boxing can allocate --
    abi::emit_push_reg(ctx.emitter, "rax");
    abi::emit_temporary_stack_address(ctx.emitter, "r11", 0);
    abi::emit_push_call_operand_owner(ctx.emitter, "r11", false);
    abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 48);
    abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 64);
    abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
    elephc_memoir::values::packed_slots::emit_publish_appended_owner(ctx.emitter, 48, 80);
    if prepend {
        let shift = ctx.next_label("sbp_shift");
        let insert = ctx.next_label("sbp_insert");
        elephc_memoir::values::packed_slots::emit_rotate_tail_to_front(ctx.emitter, &shift, &insert);
    }
    ctx.emitter.instruction("mov rdi, rax");                                    // pass the bucket array as the Mixed payload
    ctx.emitter.instruction("xor esi, esi");                                    // indexed-array Mixed payloads do not use the high word
    elephc_memoir::emit_load_value_tag(ctx.emitter, "rax", elephc_memoir::ValueTag::INDEXED_ARRAY);                                      // runtime tag 4 = indexed array
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    // -- keep the box while consuming the now-shared array lease and its unwind record --
    abi::emit_push_reg(ctx.emitter, "rax");
    abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 64);
    abi::emit_store_zero_to_address(ctx.emitter, "rsp", 64);
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, "rax");
    abi::emit_pop_call_operand_owner(ctx.emitter);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.instruction("mov rcx, rax");                                    // pass the boxed array as the stdClass property value
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");                   // reload the brigade object
    abi::emit_symbol_address(ctx.emitter, "rsi", buckets_sym);
    ctx.emitter.instruction(&format!("mov rdx, {}", buckets_len));              // pass the `_buckets` property-name length
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_set");
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    ctx.emitter.label(done);
    Ok(())
}

