//! Purpose:
//! Lowers PHP `array_values()` calls for the Phase 04 EIR backend.
//! Handles indexed aliases and associative hash-to-indexed value extraction.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays::lower_array_values()`.
//!
//! Key details:
//! - Associative arrays are copied in insertion order using `__rt_hash_iter_next_value`, so a
//!   reference entry contributes the value it references rather than its reference cell.
//! - A scalar result layout (int, float, bool, string) checks each entry's runtime tag. An entry
//!   stored with another tag, such as the boxed cell a reference bind leaves in a hash whose
//!   static value type is still `int`, is converted through the matching `__rt_mixed_cast_*`
//!   helper instead of being copied as a raw payload word. The same path lets a `mixed`-valued
//!   hash produce a scalar list when lowering asks for one (a spread into a typed variadic).
//! - Refcounted payloads are retained before storing them in the result array.
//! - Boxed PHP arrays inspect their payload shape and preserve the source during normalization.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::codegen::context::FunctionContext;
use crate::codegen::{CodegenIrError, Result};
use crate::codegen_support::sentinels;
use crate::ir::{Instruction, ValueId};
use crate::types::PhpType;

use super::super::super::{expect_operand, store_if_result};

/// Lowers `array_values()` for indexed arrays as an alias or associative arrays as a new values array.
pub(super) fn lower_array_values(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "array_values", 1)?;
    let array = expect_operand(inst, 0)?;
    let array_ty = ctx.value_php_type(array)?;
    match array_ty.codegen_repr() {
        PhpType::Array(elem) if elem.codegen_repr() == PhpType::Mixed => {
            lower_dynamic_mixed_array_values(ctx, inst, array)
        }
        PhpType::Array(_) => {
            ctx.load_value_to_result(array)?;
            abi::emit_incref_if_refcounted(ctx.emitter, &array_ty);
            store_if_result(ctx, inst)
        }
        PhpType::AssocArray { value, .. } => {
            let target = assoc_array_values_target(inst, &value.codegen_repr());
            lower_assoc_array_values(ctx, inst, array, &target)
        }
        PhpType::Mixed => lower_boxed_array_values(ctx, inst, array),
        other => Err(CodegenIrError::unsupported(format!(
            "array_values for PHP type {:?}",
            other
        ))),
    }
}

/// Extracts values from a boxed PHP array without changing the source keys or element layout.
/// Packed conversion consumes a separately retained payload; hash iteration retains each value.
fn lower_boxed_array_values(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
) -> Result<()> {
    ctx.load_value_to_result(array)?;
    emit_loaded_boxed_array_values(
        ctx,
        "array_values(): Argument #1 ($array) must be of type array",
    )?;
    store_if_result(ctx, inst)
}

/// Normalizes a borrowed box in the result register into an owned dense Mixed array.
/// Non-array tags throw the caller-provided diagnostic before any container access.
pub(in crate::codegen::lower_inst::builtins) fn emit_loaded_boxed_array_values(
    ctx: &mut FunctionContext<'_>,
    invalid_message: &str,
) -> Result<()> {
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let indexed = ctx.next_label("avals_boxed_indexed");
    let indexed_empty = ctx.next_label("avals_boxed_indexed_empty");
    let invalid = ctx.next_label("avals_boxed_invalid");
    let done = ctx.next_label("avals_boxed_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #4");                              // packed payloads need a normalized Mixed-slot result
            ctx.emitter.instruction(&format!("b.eq {indexed}"));                // preserve the source while widening packed values
            ctx.emitter.instruction("cmp x0, #5");                              // hash payloads preserve insertion order during extraction
            ctx.emitter.instruction(&format!("b.ne {invalid}"));                // reject non-array payloads before reading a container header
            ctx.emitter.instruction("mov x0, x1");                              // borrow the hash retained by the source Mixed cell
            lower_assoc_array_values_aarch64(ctx, &PhpType::Mixed)?;
            ctx.emitter.instruction(&format!("b {done}"));                      // the hash path already produced owned Mixed slots
            ctx.emitter.label(&indexed);
            ctx.emitter.instruction("mov x0, x1");                              // borrow the indexed payload from the source Mixed cell
            sentinels::emit_branch_if_null_container(
                ctx.emitter,
                "x0",
                "x9",
                &indexed_empty,
            );
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            ctx.emitter.instruction("ldr x1, [x0, #-8]");                       // discover the actual scalar, string, or boxed element layout
            ctx.emitter.instruction("ubfx x1, x1, #8, #7");                     // exclude heap kind and persistent COW metadata from the value tag
            abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
            ctx.emitter.instruction(&format!("b {done}"));                      // transfer the converted array owner to the result
            ctx.emitter.label(&indexed_empty);
            abi::emit_load_int_immediate(ctx.emitter, "x0", 0);
            abi::emit_load_int_immediate(ctx.emitter, "x1", 8);
            abi::emit_call_label(ctx.emitter, "__rt_array_new");
            emit_indexed_array_value_type_stamp(ctx, "x0", &PhpType::Mixed);
            ctx.emitter.instruction(&format!("b {done}"));                      // materialize an allocated empty working array for consumers that read its header
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 4");                              // packed payloads need a normalized Mixed-slot result
            ctx.emitter.instruction(&format!("je {indexed}"));                  // preserve the source while widening packed values
            ctx.emitter.instruction("cmp rax, 5");                              // hash payloads preserve insertion order during extraction
            ctx.emitter.instruction(&format!("jne {invalid}"));                 // reject non-array payloads before reading a container header
            ctx.emitter.instruction("mov rax, rdi");                            // borrow the hash retained by the source Mixed cell
            lower_assoc_array_values_x86_64(ctx, &PhpType::Mixed)?;
            ctx.emitter.instruction(&format!("jmp {done}"));                    // the hash path already produced owned Mixed slots
            ctx.emitter.label(&indexed);
            ctx.emitter.instruction("mov rax, rdi");                            // borrow the indexed payload from the source Mixed cell
            sentinels::emit_branch_if_null_container(
                ctx.emitter,
                "rax",
                "r10",
                &indexed_empty,
            );
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            ctx.emitter.instruction("mov rdi, rax");                            // pass an independent owner to the consuming conversion helper
            ctx.emitter.instruction("mov rsi, QWORD PTR [rdi - 8]");            // discover the actual scalar, string, or boxed element layout
            ctx.emitter.instruction("shr rsi, 8");                              // move the indexed value tag into the low bits
            ctx.emitter.instruction("and rsi, 0x7f");                           // discard persistent COW metadata above the value tag
            abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
            ctx.emitter.instruction(&format!("jmp {done}"));                    // transfer the converted array owner to the result
            ctx.emitter.label(&indexed_empty);
            abi::emit_load_int_immediate(ctx.emitter, "rdi", 0);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", 8);
            abi::emit_call_label(ctx.emitter, "__rt_array_new");
            emit_indexed_array_value_type_stamp(ctx, "rax", &PhpType::Mixed);
            ctx.emitter.instruction(&format!("jmp {done}"));                    // materialize an allocated empty working array for consumers that read its header
        }
    }
    ctx.emitter.label(&invalid);
    // The unboxed tag and payload are still live here, so a "must be of type array" refusal names
    // the given type as php does (`ArrayIterator given`).
    match invalid_message.strip_suffix(" must be of type array") {
        Some(prefix) => {
            let prefix = prefix.to_string();
            let entry = ctx.next_label("avals_boxed_type_error");
            super::union_type_guard::emit_mixed_wrong_tag_type_error_dispatch(
                ctx, &entry, &|given| format!("{prefix} must be of type array, {given} given"),
            );
        }
        None => {
            crate::codegen::lower_inst::exceptions::emit_type_error(ctx, invalid_message);
        }
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Lowers `array_values()` for a PHP `array<mixed>` value that may hold indexed or hash storage.
fn lower_dynamic_mixed_array_values(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
) -> Result<()> {
    ctx.load_value_to_result(array)?;
    emit_loaded_dynamic_mixed_array_values(ctx)?;
    store_if_result(ctx, inst)
}

/// Retains loaded packed Mixed storage or copies promoted hash values into an owned dense array.
pub(in crate::codegen::lower_inst::builtins) fn emit_loaded_dynamic_mixed_array_values(
    ctx: &mut FunctionContext<'_>,
) -> Result<()> {
    let assoc_label = ctx.next_label("avals_dynamic_assoc");
    let done_label = ctx.next_label("avals_dynamic_done");
    let mixed_array_ty = PhpType::Array(Box::new(PhpType::Mixed));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp x0, #3");                              // detect associative hash storage hidden behind PHP array<mixed>
            ctx.emitter.instruction(&format!("b.eq {}", assoc_label));          // copy hash values when the runtime payload is a hash
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_incref_if_refcounted(ctx.emitter, &mixed_array_ty);
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the hash-value copy after retaining an indexed array
            ctx.emitter.label(&assoc_label);
            abi::emit_pop_reg(ctx.emitter, "x0");
            lower_assoc_array_values_aarch64(ctx, &PhpType::Mixed)?;
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, "rax");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp rax, 3");                              // detect associative hash storage hidden behind PHP array<mixed>
            ctx.emitter.instruction(&format!("je {}", assoc_label));            // copy hash values when the runtime payload is a hash
            abi::emit_pop_reg(ctx.emitter, "rax");
            abi::emit_incref_if_refcounted(ctx.emitter, &mixed_array_ty);
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the hash-value copy after retaining an indexed array
            ctx.emitter.label(&assoc_label);
            abi::emit_pop_reg(ctx.emitter, "rax");
            lower_assoc_array_values_x86_64(ctx, &PhpType::Mixed)?;
        }
    }
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Returns the element layout an associative `array_values()` builds.
///
/// A scalar result element is honoured even when the hash stores another layout, because the
/// append converts each entry by its runtime tag. A `mixed` result boxes each entry by its
/// runtime tag, whatever the hash's static value type says. Any other result keeps the source
/// layout.
fn assoc_array_values_target(inst: &Instruction, source_value: &PhpType) -> PhpType {
    match inst.result_php_type.codegen_repr() {
        PhpType::Array(element)
            if converted_scalar_tag(&element.codegen_repr()).is_some()
                || element.codegen_repr() == PhpType::Mixed =>
        {
            element.codegen_repr()
        }
        _ => source_value.clone(),
    }
}

/// Returns the runtime tag a converted scalar entry must carry to be copied as it is.
fn converted_scalar_tag(target: &PhpType) -> Option<u8> {
    matches!(target, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str)
        .then(|| crate::codegen::runtime_value_tag(target))
}

/// Lowers associative-array `array_values()` by copying values into a new indexed array.
fn lower_assoc_array_values(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    ctx.load_value_to_result(array)?;
    emit_loaded_assoc_array_values(ctx, value_ty)?;
    store_if_result(ctx, inst)
}

/// Copies the currently loaded associative array values into a new indexed array.
pub(in crate::codegen::lower_inst) fn emit_loaded_assoc_array_values(
    ctx: &mut FunctionContext<'_>,
    value_ty: &PhpType,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_assoc_array_values_aarch64(ctx, value_ty),
        Arch::X86_64 => lower_assoc_array_values_x86_64(ctx, value_ty),
    }
}

/// Emits AArch64 associative-array value extraction into a freshly allocated indexed array.
fn lower_assoc_array_values_aarch64(ctx: &mut FunctionContext<'_>, value_ty: &PhpType) -> Result<()> {
    abi::emit_push_reg(ctx.emitter, "x0");
    let elem_size = indexed_array_element_size(value_ty);
    ctx.emitter.instruction("ldr x0, [x0]");                                    // load the associative-array entry count to size the result values array exactly
    ctx.emitter.instruction(&format!("mov x1, #{}", elem_size));                // choose the indexed-array element size for the associative-array value layout
    abi::emit_call_label(ctx.emitter, "__rt_array_new");
    emit_indexed_array_value_type_stamp(ctx, "x0", value_ty);
    abi::emit_push_reg(ctx.emitter, "x0");
    ctx.emitter.instruction("str xzr, [sp, #-16]!");                            // push iter_cursor = 0 to start from the associative-array head slot

    let loop_label = ctx.next_label("avals_assoc_loop");
    let end_label = ctx.next_label("avals_assoc_end");
    ctx.emitter.label(&loop_label);
    ctx.emitter.instruction("ldr x0, [sp, #32]");                               // load the associative-array hash-table pointer for the next iteration step
    ctx.emitter.instruction("ldr x1, [sp]");                                    // load the current associative-array iterator cursor
    // a Mixed result keeps a reference entry as its cell (the append wraps it in a marker)
    let walker = if matches!(value_ty, PhpType::Mixed) { "__rt_hash_iter_next" } else { "__rt_hash_iter_next_value" };
    abi::emit_call_label(ctx.emitter, walker);
    ctx.emitter.instruction("cmn x0, #1");                                      // has associative-array iteration reached the done sentinel?
    ctx.emitter.instruction(&format!("b.eq {}", end_label));                    // stop once every associative-array value has been collected
    ctx.emitter.instruction("str x0, [sp]");                                    // save the updated associative-array iterator cursor for the next loop step
    emit_assoc_array_value_append_aarch64(ctx, value_ty)?;
    ctx.emitter.instruction(&format!("b {}", loop_label));                      // continue collecting associative-array values until iteration completes

    ctx.emitter.label(&end_label);
    ctx.emitter.instruction("add sp, sp, #16");                                 // drop the associative-array iterator cursor stack slot
    ctx.emitter.instruction("ldr x0, [sp], #16");                               // pop the result values array pointer into the standard result register
    ctx.emitter.instruction("add sp, sp, #16");                                 // drop the preserved associative-array hash-table pointer stack slot
    Ok(())
}

/// Emits x86_64 associative-array value extraction into a freshly allocated indexed array.
fn lower_assoc_array_values_x86_64(ctx: &mut FunctionContext<'_>, value_ty: &PhpType) -> Result<()> {
    abi::emit_push_reg(ctx.emitter, "rax");
    let elem_size = indexed_array_element_size(value_ty);
    ctx.emitter.instruction("mov rdi, QWORD PTR [rax]");                        // load the associative-array entry count to size the result values array exactly
    ctx.emitter.instruction(&format!("mov rsi, {}", elem_size));                // choose the indexed-array element size for the associative-array value layout
    abi::emit_call_label(ctx.emitter, "__rt_array_new");
    emit_indexed_array_value_type_stamp(ctx, "rax", value_ty);
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.emitter.instruction("sub rsp, 16");                                     // reserve one temporary stack slot for the associative-array iterator cursor
    ctx.emitter.instruction("mov QWORD PTR [rsp], 0");                          // initialize the associative-array iterator cursor to the hash-header head sentinel

    let loop_label = ctx.next_label("avals_assoc_loop");
    let end_label = ctx.next_label("avals_assoc_end");
    ctx.emitter.label(&loop_label);
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 32]");                   // load the associative-array hash-table pointer for the next iteration step
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp]");                        // load the current associative-array iterator cursor
    // a Mixed result keeps a reference entry as its cell (the append wraps it in a marker)
    let walker = if matches!(value_ty, PhpType::Mixed) { "__rt_hash_iter_next" } else { "__rt_hash_iter_next_value" };
    abi::emit_call_label(ctx.emitter, walker);
    ctx.emitter.instruction("cmp rax, -1");                                     // has associative-array iteration reached the done sentinel?
    ctx.emitter.instruction(&format!("je {}", end_label));                      // stop once every associative-array value has been collected
    ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                        // save the updated associative-array iterator cursor for the next loop step
    emit_assoc_array_value_append_x86_64(ctx, value_ty)?;
    ctx.emitter.instruction(&format!("jmp {}", loop_label));                    // continue collecting associative-array values until iteration completes

    ctx.emitter.label(&end_label);
    ctx.emitter.instruction("add rsp, 16");                                     // drop the associative-array iterator cursor stack slot
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");                        // move the result values array pointer into the standard result register
    ctx.emitter.instruction("add rsp, 16");                                     // drop the preserved result values array pointer after loading it
    ctx.emitter.instruction("add rsp, 16");                                     // drop the preserved associative-array hash-table pointer stack slot
    Ok(())
}

/// Appends the current AArch64 hash iterator value into the result values array.
///
/// A scalar target copies an entry whose tag matches it and converts any other entry.
fn emit_assoc_array_value_append_aarch64(ctx: &mut FunctionContext<'_>, value_ty: &PhpType) -> Result<()> {
    let Some(tag) = converted_scalar_tag(value_ty) else {
        return emit_assoc_array_native_append_aarch64(ctx, value_ty);
    };
    let native = ctx.next_label("avals_assoc_native");
    let appended = ctx.next_label("avals_assoc_appended");
    ctx.emitter.instruction(&format!("cmp x5, #{tag}"));                        // does the entry already carry the result element tag?
    ctx.emitter.instruction(&format!("b.eq {native}"));                         // copy a matching entry without converting it
    emit_assoc_array_converted_append_aarch64(ctx, value_ty);
    ctx.emitter.instruction(&format!("b {appended}"));                          // skip the raw copy once the converted value is stored
    ctx.emitter.label(&native);
    emit_assoc_array_native_append_aarch64(ctx, value_ty)?;
    ctx.emitter.label(&appended);
    Ok(())
}

/// Converts the current AArch64 hash entry to a scalar target and appends it.
///
/// The entry is held as an owned Mixed cell for the cast: a boxed entry gains a reference and
/// any other payload is boxed. The cast result is saved before that cell is released, so the
/// result array never sees the cell. A string cast is persisted, and the cast's own block is
/// freed when the persisted copy is a different one (`__rt_heap_free` ignores scratch).
fn emit_assoc_array_converted_append_aarch64(ctx: &mut FunctionContext<'_>, target: &PhpType) {
    let boxed = ctx.next_label("avals_assoc_boxed_entry");
    let have_box = ctx.next_label("avals_assoc_have_box");
    ctx.emitter.instruction("cmp x5, #7");                                      // is the entry already a boxed mixed cell?
    ctx.emitter.instruction(&format!("b.eq {boxed}"));                          // retain that cell instead of boxing it again
    crate::codegen::emit_box_runtime_payload_as_mixed(ctx.emitter, "x5", "x3", "x4");
    ctx.emitter.instruction(&format!("b {have_box}"));                          // continue with the freshly boxed temporary cell
    ctx.emitter.label(&boxed);
    ctx.emitter.instruction("mov x0, x3");                                      // move the borrowed mixed cell into the incref input register
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    ctx.emitter.label(&have_box);
    ctx.emitter.instruction("sub sp, sp, #32");                                 // reserve slots for the temporary cell and the converted value
    ctx.emitter.instruction("str x0, [sp]");                                    // keep the owned temporary cell until the cast is done
    match target {
        PhpType::Str => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
            ctx.emitter.instruction("str x1, [sp, #8]");                        // remember the cast string block to release it after persisting
            abi::emit_call_label(ctx.emitter, "__rt_str_persist");
            ctx.emitter.instruction("stp x1, x2, [sp, #16]");                   // save the owned persisted string for the append
            let keep = ctx.next_label("avals_assoc_keep_cast");
            ctx.emitter.instruction("ldr x0, [sp, #8]");                        // reload the cast string block
            ctx.emitter.instruction("cmp x0, x1");                              // did persisting hand back the same block?
            ctx.emitter.instruction(&format!("b.eq {keep}"));                   // never free the block the result now owns
            abi::emit_call_label(ctx.emitter, "__rt_heap_free");
            ctx.emitter.label(&keep);
        }
        PhpType::Float => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            ctx.emitter.instruction("fmov x0, d0");                             // move the float bits into the word stored in the result slot
            ctx.emitter.instruction("str x0, [sp, #16]");                       // save the converted float bits across the cell release
        }
        PhpType::Bool => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            ctx.emitter.instruction("str x0, [sp, #16]");                       // save the converted bool across the cell release
        }
        _ => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            ctx.emitter.instruction("str x0, [sp, #16]");                       // save the converted int across the cell release
        }
    }
    ctx.emitter.instruction("ldr x0, [sp]");                                    // reload the temporary mixed cell
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    if matches!(target, PhpType::Str) {
        ctx.emitter.instruction("ldp x1, x2, [sp, #16]");                       // reload the owned persisted string
        ctx.emitter.instruction("add sp, sp, #32");                             // drop the conversion slots before the fixed-layout append
        emit_append_string_value_aarch64(ctx, "x1", "x2");
    } else {
        ctx.emitter.instruction("ldr x0, [sp, #16]");                           // reload the converted scalar word
        ctx.emitter.instruction("add sp, sp, #32");                             // drop the conversion slots before the fixed-layout append
        emit_append_word_value_aarch64(ctx, "x0");
    }
}

/// Appends the current AArch64 hash iterator value payload as it is stored.
fn emit_assoc_array_native_append_aarch64(ctx: &mut FunctionContext<'_>, value_ty: &PhpType) -> Result<()> {
    match value_ty {
        PhpType::Str => {
            ctx.emitter.instruction("mov x1, x3");                              // move the associative-array string pointer into the string-persist input register
            ctx.emitter.instruction("mov x2, x4");                              // move the associative-array string length into the string-persist input register
            abi::emit_call_label(ctx.emitter, "__rt_str_persist");
            emit_append_string_value_aarch64(ctx, "x1", "x2");
        }
        PhpType::Mixed => {
            let reuse_box = ctx.next_label("avals_assoc_reuse_mixed");
            let store_box = ctx.next_label("avals_assoc_store_mixed");
            let plain_entry = ctx.next_label("avals_assoc_plain_entry");
            let store_box_clone = ctx.next_label("avals_assoc_clone_box");
            ctx.emitter.instruction("cmp x5, #11");                             // does this entry join a PHP reference set?
            ctx.emitter.instruction(&format!("b.ne {}", plain_entry));          // plain values copy as before
            ctx.emitter.instruction("mov x0, x3");                              // pass the entry's reference cell
            abi::emit_call_label(ctx.emitter, "__rt_ref_marker_from_hash_cell");
            ctx.emitter.instruction(&format!("b {}", store_box));               // the list slot holds the marker over the same cell
            ctx.emitter.label(&plain_entry);
            ctx.emitter.instruction("cmp x5, #7");                              // does this associative-array entry already store a boxed mixed value?
            ctx.emitter.instruction(&format!("b.eq {}", reuse_box));            // reuse existing mixed boxes instead of nesting them
            crate::codegen::emit_box_runtime_payload_as_mixed(ctx.emitter, "x5", "x3", "x4");
            ctx.emitter.instruction(&format!("b {}", store_box));               // skip the mixed-box reuse path once boxing is done
            ctx.emitter.label(&reuse_box);
            let share_marker = ctx.next_label("avals_assoc_share_marker");
            ctx.emitter.instruction("mov x0, x3");                              // move the existing mixed box pointer into the zval-clone helper input register
            ctx.emitter.instruction(&format!("cbz x0, {}", store_box_clone));   // a legacy null box clones as null
            ctx.emitter.instruction("ldr x9, [x0]");                            // the box's runtime tag
            ctx.emitter.instruction("sub x9, x9, #12");                         // tags 12 and 13 are the array reference markers
            ctx.emitter.instruction("cmp x9, #1");                              // is this box a reference marker?
            ctx.emitter.instruction(&format!("b.ls {}", share_marker));         // a marker stays one reference in the list
            ctx.emitter.label(&store_box_clone);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");              // detach ordinary values while preserving shared resource identity
            ctx.emitter.instruction(&format!("b {}", store_box));               // store the detached value
            ctx.emitter.label(&share_marker);
            abi::emit_call_label(ctx.emitter, "__rt_ref_copy_slot");            // share the marker (a singleton reference copies its value)
            ctx.emitter.label(&store_box);
            emit_append_word_value_aarch64(ctx, "x0");
        }
        other => {
            if other.is_refcounted() {
                ctx.emitter.instruction("mov x0, x3");                          // move the borrowed heap pointer into the incref helper input register
                abi::emit_call_label(ctx.emitter, "__rt_incref");
                emit_append_word_value_aarch64(ctx, "x0");
            } else if is_supported_assoc_array_value(other) {
                emit_append_word_value_aarch64(ctx, "x3");
            } else {
                return Err(CodegenIrError::unsupported(format!(
                    "array_values associative value PHP type {:?}",
                    other
                )));
            }
        }
    }
    Ok(())
}

/// Appends the current x86_64 hash iterator value into the result values array.
///
/// A scalar target copies an entry whose tag matches it and converts any other entry.
fn emit_assoc_array_value_append_x86_64(ctx: &mut FunctionContext<'_>, value_ty: &PhpType) -> Result<()> {
    let Some(tag) = converted_scalar_tag(value_ty) else {
        return emit_assoc_array_native_append_x86_64(ctx, value_ty);
    };
    let native = ctx.next_label("avals_assoc_native");
    let appended = ctx.next_label("avals_assoc_appended");
    ctx.emitter.instruction(&format!("cmp r9, {tag}"));                         // does the entry already carry the result element tag?
    ctx.emitter.instruction(&format!("je {native}"));                           // copy a matching entry without converting it
    emit_assoc_array_converted_append_x86_64(ctx, value_ty);
    ctx.emitter.instruction(&format!("jmp {appended}"));                        // skip the raw copy once the converted value is stored
    ctx.emitter.label(&native);
    emit_assoc_array_native_append_x86_64(ctx, value_ty)?;
    ctx.emitter.label(&appended);
    Ok(())
}

/// Converts the current x86_64 hash entry to a scalar target and appends it.
///
/// Mirrors the AArch64 conversion: an owned Mixed cell feeds the cast, the result is saved
/// before the cell is released, and a persisted string frees the cast's own block when it
/// differs.
fn emit_assoc_array_converted_append_x86_64(ctx: &mut FunctionContext<'_>, target: &PhpType) {
    let boxed = ctx.next_label("avals_assoc_boxed_entry");
    let have_box = ctx.next_label("avals_assoc_have_box");
    ctx.emitter.instruction("cmp r9, 7");                                       // is the entry already a boxed mixed cell?
    ctx.emitter.instruction(&format!("je {boxed}"));                            // retain that cell instead of boxing it again
    crate::codegen::emit_box_runtime_payload_as_mixed(ctx.emitter, "r9", "rcx", "r8");
    ctx.emitter.instruction(&format!("jmp {have_box}"));                        // continue with the freshly boxed temporary cell
    ctx.emitter.label(&boxed);
    ctx.emitter.instruction("mov rax, rcx");                                    // move the borrowed mixed cell into the incref input register
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    ctx.emitter.label(&have_box);
    ctx.emitter.instruction("sub rsp, 32");                                     // reserve slots for the temporary cell and the converted value
    ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                        // keep the owned temporary cell until the cast is done
    ctx.emitter.instruction("mov rdi, rax");                                    // also pass the cell in the first argument register
    match target {
        PhpType::Str => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string");
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rax");            // remember the cast string block to release it after persisting
            abi::emit_call_label(ctx.emitter, "__rt_str_persist");
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax");           // save the owned persisted string pointer for the append
            ctx.emitter.instruction("mov QWORD PTR [rsp + 24], rdx");           // save the persisted string length for the append
            let keep = ctx.next_label("avals_assoc_keep_cast");
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 8]");            // reload the cast string block
            ctx.emitter.instruction("cmp rax, QWORD PTR [rsp + 16]");           // did persisting hand back the same block?
            ctx.emitter.instruction(&format!("je {keep}"));                     // never free the block the result now owns
            abi::emit_call_label(ctx.emitter, "__rt_heap_free");
            ctx.emitter.label(&keep);
        }
        PhpType::Float => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            ctx.emitter.instruction("movq rax, xmm0");                          // move the float bits into the word stored in the result slot
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax");           // save the converted float bits across the cell release
        }
        PhpType::Bool => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax");           // save the converted bool across the cell release
        }
        _ => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax");           // save the converted int across the cell release
        }
    }
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");                        // reload the temporary mixed cell
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    if matches!(target, PhpType::Str) {
        ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");               // reload the owned persisted string pointer
        ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 24]");               // reload the persisted string length
        ctx.emitter.instruction("add rsp, 32");                                 // drop the conversion slots before the fixed-layout append
        emit_append_string_value_x86_64(ctx, "rax", "rdx");
    } else {
        ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");               // reload the converted scalar word
        ctx.emitter.instruction("add rsp, 32");                                 // drop the conversion slots before the fixed-layout append
        emit_append_word_value_x86_64(ctx, "rax");
    }
}

/// Appends the current x86_64 hash iterator value payload as it is stored.
fn emit_assoc_array_native_append_x86_64(ctx: &mut FunctionContext<'_>, value_ty: &PhpType) -> Result<()> {
    match value_ty {
        PhpType::Str => {
            ctx.emitter.instruction("mov rax, rcx");                            // move the associative-array string pointer into the string-persist input register
            ctx.emitter.instruction("mov rdx, r8");                             // move the associative-array string length into the string-persist input register
            abi::emit_call_label(ctx.emitter, "__rt_str_persist");
            emit_append_string_value_x86_64(ctx, "rax", "rdx");
        }
        PhpType::Mixed => {
            let reuse_box = ctx.next_label("avals_assoc_reuse_mixed");
            let store_box = ctx.next_label("avals_assoc_store_mixed");
            let plain_entry = ctx.next_label("avals_assoc_plain_entry");
            let store_box_clone = ctx.next_label("avals_assoc_clone_box");
            ctx.emitter.instruction("cmp r9, 11");                              // does this entry join a PHP reference set?
            ctx.emitter.instruction(&format!("jne {}", plain_entry));           // plain values copy as before
            ctx.emitter.instruction("mov rdi, rcx");                            // pass the entry's reference cell
            abi::emit_call_label(ctx.emitter, "__rt_ref_marker_from_hash_cell");
            ctx.emitter.instruction(&format!("jmp {}", store_box));             // the list slot holds the marker over the same cell
            ctx.emitter.label(&plain_entry);
            ctx.emitter.instruction("cmp r9, 7");                               // does this associative-array entry already store a boxed mixed value?
            ctx.emitter.instruction(&format!("je {}", reuse_box));              // reuse existing mixed boxes instead of nesting them
            crate::codegen::emit_box_runtime_payload_as_mixed(ctx.emitter, "r9", "rcx", "r8");
            ctx.emitter.instruction(&format!("jmp {}", store_box));             // skip the mixed-box reuse path once boxing is done
            ctx.emitter.label(&reuse_box);
            let share_marker = ctx.next_label("avals_assoc_share_marker");
            ctx.emitter.instruction("mov rax, rcx");                            // move the existing mixed box pointer into the zval-clone helper input register
            ctx.emitter.instruction("test rax, rax");                           // a legacy null box clones as null
            ctx.emitter.instruction(&format!("jz {}", store_box_clone));        // clone it
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // the box's runtime tag
            ctx.emitter.instruction("sub r10, 12");                             // tags 12 and 13 are the array reference markers
            ctx.emitter.instruction("cmp r10, 1");                              // is this box a reference marker?
            ctx.emitter.instruction(&format!("jbe {}", share_marker));          // a marker stays one reference in the list
            ctx.emitter.label(&store_box_clone);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");              // detach ordinary values while preserving shared resource identity
            ctx.emitter.instruction(&format!("jmp {}", store_box));             // store the detached value
            ctx.emitter.label(&share_marker);
            abi::emit_call_label(ctx.emitter, "__rt_ref_copy_slot");            // share the marker (a singleton reference copies its value)
            ctx.emitter.label(&store_box);
            emit_append_word_value_x86_64(ctx, "rax");
        }
        other => {
            if other.is_refcounted() {
                ctx.emitter.instruction("mov rax, rcx");                        // move the borrowed heap pointer into the incref helper input register
                abi::emit_call_label(ctx.emitter, "__rt_incref");
                emit_append_word_value_x86_64(ctx, "rax");
            } else if is_supported_assoc_array_value(other) {
                emit_append_word_value_x86_64(ctx, "rcx");
            } else {
                return Err(CodegenIrError::unsupported(format!(
                    "array_values associative value PHP type {:?}",
                    other
                )));
            }
        }
    }
    Ok(())
}

/// Appends a 16-byte string payload into the AArch64 result values array.
fn emit_append_string_value_aarch64(ctx: &mut FunctionContext<'_>, ptr_reg: &str, len_reg: &str) {
    ctx.emitter.instruction("ldr x9, [sp, #16]");                               // load the result values array pointer from the fixed stack layout
    ctx.emitter.instruction("ldr x10, [x9]");                                   // load the current result values array length before appending
    ctx.emitter.instruction("lsl x11, x10, #4");                                // convert the result length into a 16-byte string-slot offset
    ctx.emitter.instruction("add x11, x9, x11");                                // advance from the array base to the selected string slot
    ctx.emitter.instruction("add x11, x11, #24");                               // skip the fixed indexed-array header to reach the payload region
    ctx.emitter.instruction(&format!("str {}, [x11]", ptr_reg));                // store the owned string pointer into the next result values slot
    ctx.emitter.instruction(&format!("str {}, [x11, #8]", len_reg));            // store the owned string length into the next result values slot
    ctx.emitter.instruction("add x10, x10, #1");                                // increment the result values array length after the append
    ctx.emitter.instruction("str x10, [x9]");                                   // persist the updated result values array length in the header
}

/// Appends an 8-byte payload into the AArch64 result values array.
fn emit_append_word_value_aarch64(ctx: &mut FunctionContext<'_>, value_reg: &str) {
    ctx.emitter.instruction("ldr x9, [sp, #16]");                               // load the result values array pointer from the fixed stack layout
    ctx.emitter.instruction("ldr x10, [x9]");                                   // load the current result values array length before appending
    ctx.emitter.instruction("add x11, x9, #24");                                // point at the result values array payload region after the fixed header
    ctx.emitter.instruction(&format!("str {}, [x11, x10, lsl #3]", value_reg)); // store the value payload into the next result values slot
    ctx.emitter.instruction("add x10, x10, #1");                                // increment the result values array length after the append
    ctx.emitter.instruction("str x10, [x9]");                                   // persist the updated result values array length in the header
}

/// Appends a 16-byte string payload into the x86_64 result values array.
fn emit_append_string_value_x86_64(ctx: &mut FunctionContext<'_>, ptr_reg: &str, len_reg: &str) {
    ctx.emitter.instruction("mov r10, QWORD PTR [rsp + 16]");                   // load the result values array pointer from the fixed stack layout
    ctx.emitter.instruction("mov r11, QWORD PTR [r10]");                        // load the current result values array length before appending
    ctx.emitter.instruction("mov rcx, r11");                                    // copy the result length before scaling it into a string-slot offset
    ctx.emitter.instruction("shl rcx, 4");                                      // convert the result length into a 16-byte string-slot offset
    ctx.emitter.instruction("add rcx, r10");                                    // advance from the array base to the selected string slot
    ctx.emitter.instruction("add rcx, 24");                                     // skip the fixed indexed-array header to reach the payload region
    ctx.emitter.instruction(&format!("mov QWORD PTR [rcx], {}", ptr_reg));      // store the owned string pointer into the next result values slot
    ctx.emitter.instruction(&format!("mov QWORD PTR [rcx + 8], {}", len_reg));  // store the owned string length into the next result values slot
    ctx.emitter.instruction("add r11, 1");                                      // increment the result values array length after the append
    ctx.emitter.instruction("mov QWORD PTR [r10], r11");                        // persist the updated result values array length in the header
}

/// Appends an 8-byte payload into the x86_64 result values array.
fn emit_append_word_value_x86_64(ctx: &mut FunctionContext<'_>, value_reg: &str) {
    ctx.emitter.instruction("mov r10, QWORD PTR [rsp + 16]");                   // load the result values array pointer from the fixed stack layout
    ctx.emitter.instruction("mov r11, QWORD PTR [r10]");                        // load the current result values array length before appending
    ctx.emitter.instruction(                                                    // store the value payload into the next result values slot
        &format!("mov QWORD PTR [r10 + r11 * 8 + 24], {}", value_reg)
    );
    ctx.emitter.instruction("add r11, 1");                                      // increment the result values array length after the append
    ctx.emitter.instruction("mov QWORD PTR [r10], r11");                        // persist the updated result values array length in the header
}

/// Returns the indexed-array element slot width required for values of this PHP type.
fn indexed_array_element_size(value_ty: &PhpType) -> usize {
    if matches!(value_ty, PhpType::Str) {
        16
    } else {
        8
    }
}

/// Writes the runtime value_type tag into an indexed-array heap header.
fn emit_indexed_array_value_type_stamp(ctx: &mut FunctionContext<'_>, array_reg: &str, value_ty: &PhpType) {
    let Some(value_type_tag) = indexed_array_value_type_tag(value_ty) else {
        return;
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr x10, [{}, #-8]", array_reg)); // load the packed array kind word from the heap header
            ctx.emitter.instruction("mov x12, #0x80ff");                        // preserve the indexed-array kind and persistent COW flag
            ctx.emitter.instruction("and x10, x10, x12");                       // keep only the persistent indexed-array metadata bits
            ctx.emitter.instruction(&format!("mov x11, #{}", value_type_tag));  // materialize the runtime array value_type tag
            ctx.emitter.instruction("lsl x11, x11, #8");                        // move the value_type tag into the packed kind-word byte lane
            ctx.emitter.instruction("orr x10, x10, x11");                       // combine the heap kind with the array value_type tag
            ctx.emitter.instruction(&format!("str x10, [{}, #-8]", array_reg)); // persist the packed array kind word in the heap header
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, "r12");
            ctx.emitter.instruction(                                            // load the packed array kind word from the heap header
                &format!("mov r10, QWORD PTR [{} - 8]", array_reg)
            );
            ctx.emitter.instruction("mov r12, 0xffffffff000080ff");             // materialize the heap-kind preservation mask without clobbering the array base
            ctx.emitter.instruction("and r10, r12");                            // preserve heap magic plus indexed-array metadata bits
            ctx.emitter.instruction(&format!("mov r12, {}", value_type_tag));   // materialize the runtime array value_type tag
            ctx.emitter.instruction("shl r12, 8");                              // move the value_type tag into the packed kind-word byte lane
            ctx.emitter.instruction("or r10, r12");                             // combine the preserved heap kind with the stamped value_type tag
            ctx.emitter.instruction(                                            // persist the packed array kind word in the heap header
                &format!("mov QWORD PTR [{} - 8], r10", array_reg)
            );
            abi::emit_pop_reg(ctx.emitter, "r12");
        }
    }
}

/// Returns the runtime array value_type tag for indexed array payload metadata.
fn indexed_array_value_type_tag(value_ty: &PhpType) -> Option<i64> {
    match value_ty {
        PhpType::Float => Some(2),
        PhpType::Bool => Some(3),
        PhpType::Str => Some(1),
        PhpType::Array(_) => Some(4),
        PhpType::AssocArray { .. } => Some(5),
        PhpType::Object(_) => Some(6),
        PhpType::Mixed | PhpType::Union(_) => Some(7),
        PhpType::Void => Some(8),
        PhpType::Callable => Some(10),
        _ => None,
    }
}

/// Returns true when associative `array_values()` can append this value representation.
fn is_supported_assoc_array_value(value_ty: &PhpType) -> bool {
    matches!(
        value_ty,
        PhpType::Int | PhpType::Bool | PhpType::Callable | PhpType::Float | PhpType::Void | PhpType::Never
    ) || value_ty.is_refcounted()
}
