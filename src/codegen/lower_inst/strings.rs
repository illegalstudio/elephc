//! Purpose:
//! Lowers string constants, scalar-to-string conversions, and string
//! concatenation EIR opcodes for the Phase 04 backend.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - PHP string coercion treats `false` and `null` as empty strings, while
//!   integer true and ordinary ints use the existing `__rt_itoa` helper.
//! - Those empty results publish the canonical empty string, not a leftover
//!   pointer, so they stay distinct from the missing typed-array sentinel.
//! - Raw pointers stringify through `__rt_ptoa`, the same "0x..." formatter `echo` uses.
//! - Constant strings record no identity origin: INI resolves an unrecorded literal as a fresh value.

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::ir::{Immediate, Instruction, Op};
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::{
    expect_data, expect_operand, require_float, require_integer_like, require_string,
    store_if_result,
};
use crate::codegen::{CodegenIrError, Result};

/// Lowers a string constant by materializing its data-section pointer and byte length.
pub(super) fn lower_const_str(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data_id = expect_data(inst)?;
    let (label, len) = ctx.intern_string_data(data_id)?;
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
    // No `__rt_mbstring_ini_literal` call: that hook records nothing (see `emit_literal_noop`),
    // and calling it at every constant string was 973,283 `bl`s of the Symfony demo console.
    store_if_result(ctx, inst)
}

/// Writes one constant PHP diagnostic (`Notice: …\n`) through the runtime diagnostic channel,
/// which honours `@`, the reporting mask and a user error handler.
pub(super) fn lower_warn(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data_id = expect_data(inst)?;
    let (label, len) = ctx.intern_string_data(data_id)?;
    let (ptr_reg, len_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");
    Ok(())
}

/// Lowers a `::class` constant by materializing the interned class-name string.
///
/// `static` reads the called class's PHP-visible name, which `static::class` reports. The
/// compiled identity of the called class, which `new static` resolves back to a class, is
/// requested with [`crate::ir::LATE_STATIC_IDENTITY_CLASS`] instead: an instantiation of a
/// PHPDoc template shares its visible name with every other instantiation.
pub(super) fn lower_const_class_name(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data_id = expect_data(inst)?;
    let class_name = ctx
        .module
        .data
        .class_names
        .get(data_id.as_raw() as usize)
        .ok_or_else(|| CodegenIrError::missing_entry("class data", data_id.as_raw()))?
        .clone();
    if class_name == "static" {
        lower_late_static_class_name(ctx, "_class_name_entries")?;
        return store_if_result(ctx, inst);
    }
    if class_name == crate::ir::LATE_STATIC_IDENTITY_CLASS {
        lower_late_static_class_name(ctx, "_class_identity_name_entries")?;
        return store_if_result(ctx, inst);
    }
    // A monomorphized PHPDoc template is the class php knows under its written name.
    let (label, len) = match ctx
        .module
        .class_infos
        .get(&class_name)
        .and_then(|class| class.written_name.as_deref())
    {
        Some(written) => ctx.data.add_string(&crate::string_bytes::literal_bytes(written)),
        None => ctx.intern_class_name_data(data_id)?,
    };
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
    store_if_result(ctx, inst)
}

/// Lowers `self::class` of a closure that may be rebound: the scope `Closure::bind()` stamped
/// into the hidden scope capture, else the lexical class the immediate names.
pub(super) fn lower_closure_scope_class_name(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let data_id = expect_data(inst)?;
    let lexical = ctx
        .module
        .data
        .class_names
        .get(data_id.as_raw() as usize)
        .ok_or_else(|| CodegenIrError::missing_entry("class data", data_id.as_raw()))?
        .clone();
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    crate::codegen::lower_inst::builtins::eval::emit_effective_scope_name(
        ctx, &lexical, ptr_reg, len_reg,
    )?;
    store_if_result(ctx, inst)
}

/// Lowers `static::class` by resolving the forwarded called-class id at runtime through the
/// class-id indexed name `table`.
fn lower_late_static_class_name(ctx: &mut FunctionContext<'_>, table: &str) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_late_static_class_name_arm64(ctx, table),
        Arch::X86_64 => lower_late_static_class_name_x86_64(ctx, table),
    }
}

/// Emits the AArch64 class-id table lookup for `static::class`.
fn lower_late_static_class_name_arm64(ctx: &mut FunctionContext<'_>, table: &str) -> Result<()> {
    let missing = ctx.next_label("static_class_missing");
    let done = ctx.next_label("static_class_done");
    emit_eval_native_frame_called_class_override_probe(ctx, &done);
    emit_eval_this_dynamic_class_name_probe(ctx, &done)?;
    emit_late_static_class_id_to_reg(ctx, "x12")?;
    abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_class_name_count", 0);
    ctx.emitter.instruction("cmp x12, x10");                                    // reject called-class ids outside the emitted class-name table
    ctx.emitter.instruction(&format!("b.hs {}", missing));                      // use an empty class name when metadata is unavailable
    abi::emit_symbol_address(ctx.emitter, "x11", table);
    ctx.emitter.instruction("lsl x12, x12, #4");                                // convert class id to a 16-byte class-name table offset
    ctx.emitter.instruction("add x11, x11, x12");                               // select the class-name table row for the called class
    ctx.emitter.instruction("ldr x1, [x11]");                                   // load the called class name pointer into the string result
    ctx.emitter.instruction("ldr x2, [x11, #8]");                               // load the called class name length into the string result
    ctx.emitter.instruction(&format!("b {}", done));                            // skip the missing-metadata fallback
    ctx.emitter.label(&missing);
    abi::emit_symbol_address(ctx.emitter, "x1", "_class_name_missing");
    ctx.emitter.instruction("mov x2, #0");                                      // missing metadata stringifies to an empty class name
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits the x86_64 class-id table lookup for `static::class`.
fn lower_late_static_class_name_x86_64(ctx: &mut FunctionContext<'_>, table: &str) -> Result<()> {
    let missing = ctx.next_label("static_class_missing");
    let done = ctx.next_label("static_class_done");
    emit_eval_native_frame_called_class_override_probe(ctx, &done);
    emit_eval_this_dynamic_class_name_probe(ctx, &done)?;
    emit_late_static_class_id_to_reg(ctx, "r8")?;
    abi::emit_load_symbol_to_reg(ctx.emitter, "r9", "_class_name_count", 0);
    ctx.emitter.instruction("cmp r8, r9");                                      // reject called-class ids outside the emitted class-name table
    ctx.emitter.instruction(&format!("jae {}", missing));                       // use an empty class name when metadata is unavailable
    abi::emit_symbol_address(ctx.emitter, "r10", table);
    ctx.emitter.instruction("shl r8, 4");                                       // convert class id to a 16-byte class-name table offset
    ctx.emitter.instruction("add r10, r8");                                     // select the class-name table row for the called class
    ctx.emitter.instruction("mov rax, QWORD PTR [r10]");                        // load the called class name pointer into the string result
    ctx.emitter.instruction("mov rdx, QWORD PTR [r10 + 8]");                    // load the called class name length into the string result
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip the missing-metadata fallback
    ctx.emitter.label(&missing);
    abi::emit_symbol_address(ctx.emitter, "rax", "_class_name_missing");
    ctx.emitter.instruction("mov rdx, 0");                                      // missing metadata stringifies to an empty class name
    ctx.emitter.label(&done);
    Ok(())
}

/// Answers `static::class` inside an instance method from `$this`'s interpreter-declared class.
///
/// In an instance method the called class IS the class of `$this`. An object of a class the
/// interpreter declared lives in its nearest compiled ancestor's storage, so the class id names
/// that ancestor. The frame override only covers the method the bridge entered: a method it
/// calls from a class further up (`AbstractBundle::getName()` reached from `Bundle`) found no
/// override, read the class id, and a Twig bundle called itself `Bundle`, which lost its
/// container extension. A zero length back means `$this` is not the interpreter's.
fn emit_eval_this_dynamic_class_name_probe(ctx: &mut FunctionContext<'_>, done_label: &str) -> Result<()> {
    if !ctx.module.required_runtime_features.eval_bridge {
        return Ok(());
    }
    let Some(slot) = ctx.local_slot_by_name("this") else {
        return Ok(());
    };
    let offset = ctx.local_offset(slot)?;
    let native = ctx.next_label("static_class_this_native");
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_dynamic_object_class_name");
    // A method-defined closure captures `$this` boxed (see `emit_late_static_class_id_to_reg`):
    // the bridge looks objects up by address, so it must see the object, not the Mixed cell.
    let boxed_this = matches!(
        ctx.local_php_type(slot)?.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    );
    if boxed_this {
        abi::load_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), offset);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            if boxed_this {
                ctx.emitter.instruction("cmp x0, #6");                          // runtime tag 6 = object; anything else has no eval class
                ctx.emitter.instruction(&format!("b.ne {}", native));           // fall back to the class id
                ctx.emitter.instruction("mov x0, x1");                          // the unboxed object pointer is the bridge's argument
            } else {
                abi::load_at_offset(ctx.emitter, "x0", offset);
            }
            ctx.emitter.instruction(&format!("bl {}", symbol));                 // x0/x1 = $this's eval class name, or length 0
            ctx.emitter.instruction(&format!("cbz x1, {}", native));            // not an interpreter-declared instance
            ctx.emitter.instruction("mov x2, x1");                              // class-name length into the string result pair
            ctx.emitter.instruction("mov x1, x0");                              // class-name pointer into the string result pair
            ctx.emitter.instruction(&format!("b {}", done_label));              // the eval class is the called class
        }
        Arch::X86_64 => {
            if boxed_this {
                ctx.emitter.instruction("cmp rax, 6");                          // runtime tag 6 = object; anything else has no eval class
                ctx.emitter.instruction(&format!("jne {}", native));            // fall back to the class id
                // `__rt_mixed_unbox` left the object pointer in rdi, the bridge's argument.
            } else {
                abi::load_at_offset(ctx.emitter, "rdi", offset);
            }
            ctx.emitter.instruction(&format!("call {}", symbol));               // rax/rdx = $this's eval class name, or length 0
            ctx.emitter.instruction("test rdx, rdx");                           // did the bridge name an interpreter-declared class?
            ctx.emitter.instruction(&format!("jz {}", native));                 // no: fall back to the class id
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // rax/rdx already hold the called class name
        }
    }
    ctx.emitter.label(&native);
    Ok(())
}

/// Probes eval's thread-local called-class override before falling back to AOT class ids.
fn emit_eval_native_frame_called_class_override_probe(
    ctx: &mut FunctionContext<'_>,
    done_label: &str,
) {
    if !ctx.module.required_runtime_features.eval_bridge {
        return;
    }
    let Some(frame_class) = current_late_static_frame_class(ctx).map(str::to_string) else {
        return;
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            emit_eval_native_frame_called_class_override_probe_aarch64(ctx, &frame_class, done_label);
        }
        Arch::X86_64 => {
            emit_eval_native_frame_called_class_override_probe_x86_64(ctx, &frame_class, done_label);
        }
    }
}

/// Emits the AArch64 eval override probe for one generated/AOT method frame.
fn emit_eval_native_frame_called_class_override_probe_aarch64(
    ctx: &mut FunctionContext<'_>,
    frame_class: &str,
    done_label: &str,
) {
    let no_override = ctx.next_label("static_class_no_eval_override");
    let (class_label, class_len) = ctx.data.add_string(frame_class.as_bytes());
    abi::emit_reserve_temporary_stack(ctx.emitter, 32);
    abi::emit_symbol_address(ctx.emitter, "x0", &class_label);
    abi::emit_load_int_immediate(ctx.emitter, "x1", class_len as i64);
    abi::emit_temporary_stack_address(ctx.emitter, "x2", 0);
    abi::emit_temporary_stack_address(ctx.emitter, "x3", 8);
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_native_frame_called_class_override");
    abi::emit_call_label(ctx.emitter, &symbol);
    ctx.emitter.instruction("cmp x0, #0");                                      // check whether eval has a late-static class override for this AOT frame
    ctx.emitter.instruction(&format!("b.eq {}", no_override));                  // fall back to the emitted class-id metadata when no override is active
    ctx.emitter.instruction("ldr x1, [sp]");                                    // load the eval called-class name pointer into the string result
    ctx.emitter.instruction("ldr x2, [sp, #8]");                                // load the eval called-class name length into the string result
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    ctx.emitter.instruction(&format!("b {}", done_label));                      // skip the AOT class-id metadata path after using the eval override
    ctx.emitter.label(&no_override);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
}

/// Emits the x86_64 eval override probe for one generated/AOT method frame.
fn emit_eval_native_frame_called_class_override_probe_x86_64(
    ctx: &mut FunctionContext<'_>,
    frame_class: &str,
    done_label: &str,
) {
    let no_override = ctx.next_label("static_class_no_eval_override");
    let (class_label, class_len) = ctx.data.add_string(frame_class.as_bytes());
    abi::emit_reserve_temporary_stack(ctx.emitter, 32);
    abi::emit_symbol_address(ctx.emitter, "rdi", &class_label);
    abi::emit_load_int_immediate(ctx.emitter, "rsi", class_len as i64);
    abi::emit_temporary_stack_address(ctx.emitter, "rdx", 0);
    abi::emit_temporary_stack_address(ctx.emitter, "rcx", 8);
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_native_frame_called_class_override");
    abi::emit_call_label(ctx.emitter, &symbol);
    ctx.emitter.instruction("cmp rax, 0");                                      // check whether eval has a late-static class override for this AOT frame
    ctx.emitter.instruction(&format!("je {}", no_override));                    // fall back to the emitted class-id metadata when no override is active
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");                        // load the eval called-class name pointer into the string result
    ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                    // load the eval called-class name length into the string result
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    ctx.emitter.instruction(&format!("jmp {}", done_label));                    // skip the AOT class-id metadata path after using the eval override
    ctx.emitter.label(&no_override);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
}

/// Returns the generated/AOT lexical class retained by a closure or encoded in a method name.
fn current_late_static_frame_class<'a>(ctx: &'a FunctionContext<'_>) -> Option<&'a str> {
    ctx.function.lexical_class.as_deref().or_else(|| {
        ctx.function
            .flags
            .is_method
            .then(|| {
                ctx.function
                    .name
                    .rsplit_once("::")
                    .map(|(class_name, _)| class_name)
            })
            .flatten()
    })
}

/// Loads the late-static class id from the hidden static frame slot or `$this`.
fn emit_late_static_class_id_to_reg(ctx: &mut FunctionContext<'_>, reg: &str) -> Result<()> {
    // A closure that may be rebound at run time takes `static` from what it is bound to: the
    // class of its `$this`, else the scope `Closure::bind()` stamped. The called-class id it
    // captured when it was created names the class it was WRITTEN for, which a rebind replaces.
    let Some(scope_slot) = ctx.local_slot_by_name(crate::names::CLOSURE_SCOPE_LOCAL) else {
        return emit_lexical_late_static_class_id_to_reg(ctx, reg);
    };
    let done = ctx.next_label("late_static_scope_done");
    let no_this = ctx.next_label("late_static_scope_no_this");
    let lexical = ctx.next_label("late_static_scope_lexical");
    if let Some(this_slot) = ctx.local_slot_by_name("this") {
        let offset = ctx.local_offset(this_slot)?;
        if matches!(
            ctx.local_php_type(this_slot)?.codegen_repr(),
            PhpType::Mixed | PhpType::Union(_)
        ) {
            // A method-defined closure captures `$this` boxed, and an unbound one holds null.
            abi::load_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), offset);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("cmp x0, #6");                       // runtime tag 6 = object; anything else means no bound object
                    ctx.emitter.instruction(&format!("b.ne {no_this}"));         // fall back to the stamped scope
                    ctx.emitter.instruction("mov x0, x1");                       // the unboxed object pointer
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("cmp rax, 6");                       // runtime tag 6 = object; anything else means no bound object
                    ctx.emitter.instruction(&format!("jne {no_this}"));          // fall back to the stamped scope
                    ctx.emitter.instruction("mov rax, rdi");                     // the unboxed object pointer
                }
            }
            abi::emit_load_from_address(ctx.emitter, reg, abi::int_result_reg(ctx.emitter), 0);
        } else {
            abi::load_at_offset(ctx.emitter, reg, offset);
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cbz {reg}, {no_this}"));   // no bound object: fall back to the stamped scope
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("test {reg}, {reg}"));      // is an object bound?
                    ctx.emitter.instruction(&format!("jz {no_this}"));           // no bound object: fall back to the stamped scope
                }
            }
            abi::emit_load_from_address(ctx.emitter, reg, reg, 0);
        }
        abi::emit_jump(ctx.emitter, &done);
    }
    ctx.emitter.label(&no_this);
    let scope_offset = ctx.local_offset(scope_slot)?;
    abi::load_at_offset(ctx.emitter, reg, scope_offset);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {reg}, #0"));                  // 0 = never rebound, negative = interpreter-declared scope
            ctx.emitter.instruction(&format!("b.le {lexical}"));                 // keep the captured called class
            ctx.emitter.instruction(&format!("sub {reg}, {reg}, #1"));           // undo the +1 encoding: the bound class id
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {reg}, {reg}"));              // 0 = never rebound, negative = interpreter-declared scope
            ctx.emitter.instruction(&format!("jle {lexical}"));                  // keep the captured called class
            ctx.emitter.instruction(&format!("sub {reg}, 1"));                   // undo the +1 encoding: the bound class id
        }
    }
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&lexical);
    emit_lexical_late_static_class_id_to_reg(ctx, reg)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Loads the late-static class id a body was entered with: the forwarded called-class id, else
/// the class of `$this`.
fn emit_lexical_late_static_class_id_to_reg(ctx: &mut FunctionContext<'_>, reg: &str) -> Result<()> {
    if let Some(slot) = ctx.local_slot_by_name(crate::names::CALLED_CLASS_ID_LOCAL) {
        let offset = ctx.local_offset(slot)?;
        abi::load_at_offset(ctx.emitter, reg, offset);
        return Ok(());
    }
    if let Some(slot) = ctx.local_slot_by_name("this") {
        let offset = ctx.local_offset(slot)?;
        abi::load_at_offset(ctx.emitter, reg, offset);
        abi::emit_load_from_address(ctx.emitter, reg, reg, 0);
        return Ok(());
    }
    Err(CodegenIrError::unsupported(
        "static::class without a forwarded called-class id",
    ))
}

/// Lowers `Op::LoadCalledClassId` by reading the late-static class id into the int result register.
pub(super) fn lower_load_called_class_id(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let reg = abi::int_result_reg(ctx.emitter);
    emit_late_static_class_id_to_reg(ctx, reg)?;
    store_if_result(ctx, inst)
}

/// Lowers ordinary concat or a consuming append through their shared string-pair ABI.
pub(super) fn lower_str_concat(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    require_string(ctx.value_php_type(lhs)?, inst)?;
    require_string(ctx.value_php_type(rhs)?, inst)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_string_value_to_regs(lhs, "x1", "x2")?;
            ctx.load_string_value_to_regs(rhs, "x3", "x4")?;
        }
        Arch::X86_64 => {
            ctx.load_string_value_to_regs(lhs, "rax", "rdx")?;
            ctx.load_string_value_to_regs(rhs, "rdi", "rsi")?;
        }
    }
    let helper = if inst.op == Op::StrAppend { "__rt_str_append" } else { "__rt_concat" };
    abi::emit_call_label(ctx.emitter, helper);
    store_if_result(ctx, inst)
}

/// Lowers PHP byte-string `&`, `|`, and `^` through the shared string-bitwise runtime helper.
pub(super) fn lower_str_bitwise(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let lhs = expect_operand(inst, 0)?;
    let rhs = expect_operand(inst, 1)?;
    require_string(ctx.value_php_type(lhs)?, inst)?;
    require_string(ctx.value_php_type(rhs)?, inst)?;
    let operation = match inst.op {
        Op::StrBitAnd => 0,
        Op::StrBitOr => 1,
        Op::StrBitXor => 2,
        _ => {
            return Err(CodegenIrError::invalid_module(format!(
                "{} is not a string bitwise opcode",
                inst.op.name()
            )))
        }
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_string_value_to_regs(lhs, "x1", "x2")?;
            ctx.load_string_value_to_regs(rhs, "x3", "x4")?;
            abi::emit_load_int_immediate(ctx.emitter, "x5", operation);
        }
        Arch::X86_64 => {
            ctx.load_string_value_to_regs(lhs, "rax", "rdx")?;
            ctx.load_string_value_to_regs(rhs, "rdi", "rsi")?;
            abi::emit_load_int_immediate(ctx.emitter, "r8", operation);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_str_bitwise");
    store_if_result(ctx, inst)
}

/// Lowers PHP byte-string offset assignment through the shared copy-on-write helper.
pub(super) fn lower_str_set_offset(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let source = expect_operand(inst, 0)?;
    let index = expect_operand(inst, 1)?;
    let replacement = expect_operand(inst, 2)?;
    require_string(ctx.value_php_type(source)?, inst)?;
    require_string(ctx.value_php_type(replacement)?, inst)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_string_value_to_regs(source, "x1", "x2")?;
            require_integer_like(ctx.load_value_to_reg(index, "x0")?, inst)?;
            ctx.load_string_value_to_regs(replacement, "x3", "x4")?;
        }
        Arch::X86_64 => {
            ctx.load_string_value_to_regs(source, "rax", "rdx")?;
            require_integer_like(ctx.load_value_to_reg(index, "r8")?, inst)?;
            ctx.load_string_value_to_regs(replacement, "rdi", "rsi")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_str_set_offset");
    store_if_result(ctx, inst)
}

/// Lowers a string length opcode by returning the string-pair length word.
pub(super) fn lower_str_len(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    require_string(ctx.load_value_to_result(value)?, inst)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let len_reg = abi::string_result_regs(ctx.emitter).1;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("mov {}, {}", result_reg, len_reg)); // return the byte length of the loaded PHP string
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {}, {}", result_reg, len_reg)); // return the byte length of the loaded PHP string
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers string indexing to one byte or an empty string, warning only for ordinary reads.
pub(super) fn lower_str_char_at(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let string = expect_operand(inst, 0)?;
    let index = expect_operand(inst, 1)?;
    require_string(ctx.value_php_type(string)?, inst)?;
    let non_negative = ctx.next_label("str_idx_pos");
    let oob = ctx.next_label("str_idx_oob");
    let end = ctx.next_label("str_idx_end");
    let warn_on_missing = !matches!(inst.immediate, Some(Immediate::Bool(false)));

    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_string_value_to_regs(string, "x1", "x2")?;
            require_integer_like(ctx.load_value_to_reg(index, "x0")?, inst)?;
            abi::emit_push_reg_pair(ctx.emitter, "x0", "x1");
            ctx.emitter.instruction("cmp x0, #0");                              // check whether the requested string offset is negative
            ctx.emitter.instruction(&format!("b.ge {}", non_negative));         // keep non-negative string offsets unchanged
            ctx.emitter.instruction("add x0, x2, x0");                          // convert negative string offsets to length plus offset
            ctx.emitter.instruction("cmp x0, #0");                              // check whether the adjusted offset still precedes the string
            ctx.emitter.instruction(&format!("b.lt {}", oob));                  // out-of-range negative offsets return an empty string
            ctx.emitter.label(&non_negative);
            ctx.emitter.instruction("cmp x0, x2");                              // compare the requested offset against the string length
            ctx.emitter.instruction(&format!("b.ge {}", oob));                  // offsets at or beyond length return an empty string
            ctx.emitter.instruction("add x1, x1, x0");                          // point the string result at the selected byte
            ctx.emitter.instruction("mov x2, #1");                              // in-bounds string indexing returns one byte
            abi::emit_pop_reg_pair(ctx.emitter, "x9", "x10");
            ctx.emitter.instruction(&format!("b {}", end));                     // skip the out-of-bounds empty-string result
            ctx.emitter.label(&oob);
            abi::emit_pop_reg_pair(ctx.emitter, "x0", "x1");
            if warn_on_missing {
                abi::emit_push_reg(ctx.emitter, "x1");
                abi::emit_call_label(ctx.emitter, "__rt_warn_string_offset");
                abi::emit_pop_reg(ctx.emitter, "x1");
            } else {
                abi::emit_load_int_immediate(ctx.emitter, "x1", crate::codegen::NULL_SENTINEL);
            }
            ctx.emitter.instruction("mov x2, #0");                              // a missing offset has no string bytes
            ctx.emitter.label(&end);
        }
        Arch::X86_64 => {
            ctx.load_string_value_to_regs(string, "r8", "r9")?;
            require_integer_like(ctx.load_value_to_reg(index, "rax")?, inst)?;
            abi::emit_push_reg_pair(ctx.emitter, "rax", "r8");
            ctx.emitter.instruction("cmp rax, 0");                              // check whether the requested string offset is negative
            ctx.emitter.instruction(&format!("jge {}", non_negative));          // keep non-negative string offsets unchanged
            ctx.emitter.instruction("add rax, r9");                             // convert negative string offsets to length plus offset
            ctx.emitter.instruction("cmp rax, 0");                              // check whether the adjusted offset still precedes the string
            ctx.emitter.instruction(&format!("jl {}", oob));                    // out-of-range negative offsets return an empty string
            ctx.emitter.label(&non_negative);
            ctx.emitter.instruction("cmp rax, r9");                             // compare the requested offset against the string length
            ctx.emitter.instruction(&format!("jge {}", oob));                   // offsets at or beyond length return an empty string
            ctx.emitter.instruction("add r8, rax");                             // point the string result at the selected byte
            ctx.emitter.instruction("mov rax, r8");                             // publish the selected byte pointer as the string result pointer
            ctx.emitter.instruction("mov rdx, 1");                              // in-bounds string indexing returns one byte
            abi::emit_pop_reg_pair(ctx.emitter, "r10", "r11");
            ctx.emitter.instruction(&format!("jmp {}", end));                   // skip the out-of-bounds empty-string result
            ctx.emitter.label(&oob);
            abi::emit_pop_reg_pair(ctx.emitter, "rax", "r8");
            if warn_on_missing {
                abi::emit_push_reg(ctx.emitter, "r8");
                abi::emit_call_label(ctx.emitter, "__rt_warn_string_offset");
                abi::emit_pop_reg(ctx.emitter, "rax");
            } else {
                abi::emit_load_int_immediate(ctx.emitter, "rax", crate::codegen::NULL_SENTINEL);
            }
            ctx.emitter.instruction("mov rdx, 0");                              // a missing offset has no string bytes
            ctx.emitter.label(&end);
        }
    }
    // The result is a VIEW of the selected byte, not a copy: `ir_lower::expr::array_access` marks
    // it `Borrowed` and the shared stabilization copies it (`StrPersist`) before an owning
    // receiver can be retired. Persisting here as well allocated a second block that the
    // borrowed-view `release` never freed (one leaked block per `$s[$i]` read).
    store_if_result(ctx, inst)
}

/// Lowers string persistence by copying the string into runtime-owned storage.
///
/// A normalized `(string)` cast is marked `Bool(true)`. Its empty result is the
/// canonical empty literal. Copying that literal allocated a block which
/// `id(trim(...))`, concatenation, array keys, `yield`, and `try` never released.
pub(super) fn lower_str_persist(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    require_string(ctx.load_value_to_result(value)?, inst)?;
    if inst.immediate == Some(Immediate::Bool(true)) {
        copy_normalized_cast_unless_empty(ctx, value)?;
    } else {
        super::ownership::persist_loaded_string(ctx, value)?;
    }
    store_if_result(ctx, inst)
}

/// Copies a normalized string cast, and reuses the canonical empty string when it is empty.
fn copy_normalized_cast_unless_empty(
    ctx: &mut FunctionContext<'_>,
    value: crate::ir::ValueId,
) -> Result<()> {
    let (_, length_reg) = abi::string_result_regs(ctx.emitter);
    let empty = ctx.next_label("str_cast_empty");
    let done = ctx.next_label("str_cast_persist_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {length_reg}, {empty}"));     // an empty cast reuses the canonical empty literal
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {length_reg}, {length_reg}")); // an empty cast reuses the canonical empty literal
            ctx.emitter.instruction(&format!("jz {empty}"));                    // skip the heap copy when the cast length is zero
        }
    }
    super::ownership::persist_loaded_string(ctx, value)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&empty);
    emit_canonical_empty_string(ctx);
    ctx.emitter.label(&done);
    Ok(())
}

/// Lowers a float-to-string conversion through the existing runtime formatter.
pub(super) fn lower_float_to_string(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    require_float(ctx.load_value_to_result(value)?, inst)?;
    super::predicates::emit_nan_string_coercion_probe(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_ftoa");
    store_if_result(ctx, inst)
}

/// Lowers a resource-to-string conversion through PHP's display string helper.
pub(super) fn lower_resource_to_string(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let raw_ty = ctx.raw_value_php_type(value)?;
    ctx.load_value_to_result(value)?;
    if !matches!(raw_ty, PhpType::Resource(_)) {
        return Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            inst.op.name(),
            raw_ty
        )));
    }
    abi::emit_call_label(ctx.emitter, "__rt_resource_to_string");
    store_if_result(ctx, inst)
}

/// Converts the `?ptr<T>` word in the result register to a string: a null pointer (0) is PHP
/// null and converts to `""` (the text `echo` prints for it), any other address to `0x...`.
pub(in crate::codegen::lower_inst) fn emit_loaded_nullable_pointer_to_string(
    ctx: &mut FunctionContext<'_>,
) {
    let null_case = ctx.next_label("nullable_pointer_to_string_null");
    let done = ctx.next_label("nullable_pointer_to_string_done");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &null_case);
    abi::emit_call_label(ctx.emitter, "__rt_ptoa");
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&null_case);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, ptr_reg, 0);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);
    ctx.emitter.label(&done);
}

/// Lowers an integer-like-to-string conversion, including PHP bool/null string rules.
///
/// Raw pointers (`ptr` and `ptr<T>`) share the integer register shape and format as the same
/// lowercase "0x..." text `echo` prints, so concatenation, interpolation and casts agree with it.
pub(super) fn lower_int_like_to_string(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let loaded_ty = ctx.load_value_to_result(value)?;
    if crate::types::is_nullable_pointer_type(&ctx.raw_value_php_type(value)?) {
        emit_loaded_nullable_pointer_to_string(ctx);
        return store_if_result(ctx, inst);
    }
    match loaded_ty.codegen_repr() {
        PhpType::Bool => {
            lower_loaded_bool_to_string(ctx)?;
            store_if_result(ctx, inst)
        }
        PhpType::Int => {
            abi::emit_call_label(ctx.emitter, "__rt_itoa");
            store_if_result(ctx, inst)
        }
        // A packed record address prints like the `ptr<T>` the checker types it as.
        PhpType::Pointer(_) | PhpType::Packed(_) => {
            abi::emit_call_label(ctx.emitter, "__rt_ptoa");
            store_if_result(ctx, inst)
        }
        PhpType::TaggedScalar => {
            lower_loaded_tagged_scalar_to_string(ctx)?;
            store_if_result(ctx, inst)
        }
        PhpType::Void | PhpType::Never => {
            emit_canonical_empty_string(ctx);
            store_if_result(ctx, inst)
        }
        // A callable reaches a string conversion as a descriptor; its PHP name is the string the
        // callable was built from. Same conversion the builtin string-argument path performs, and
        // the same refusal for shapes PHP cannot stringify either. Symfony's
        // `LazyString::getPrettyName(callable $callback)` returns `$callback` directly when it is
        // a string, which is this op.
        PhpType::Callable => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            super::builtins::strings::common::load_callable_as_borrowed_string_to_regs(
                ctx, value, ptr_reg, len_reg,
            )?;
            store_if_result(ctx, inst)
        }
        other => Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            inst.op.name(),
            other
        ))),
    }
}

/// Converts the loaded tagged scalar result to PHP string ABI registers.
fn lower_loaded_tagged_scalar_to_string(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let null_label = ctx.next_label("tagged_to_str_null");
    let done_label = ctx.next_label("tagged_to_str_done");
    crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, &null_label);
    abi::emit_call_label(ctx.emitter, "__rt_itoa");
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    emit_canonical_empty_string(ctx);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Publishes PHP's canonical empty string in the string result registers.
///
/// Length alone is not enough. On x86_64 a null-to-string coercion leaves the
/// tagged null payload, the shared null sentinel, in the string pointer
/// register. `var_dump` and `is_null` would then treat that empty string as null.
pub(super) fn emit_canonical_empty_string(ctx: &mut FunctionContext<'_>) {
    let (label, len) = ctx.data.add_string(b"");
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
}

/// Converts the loaded boolean result to PHP string ABI registers.
///
/// Kept visible to sibling lowerers so `filter_var(FILTER_DEFAULT)` reuses the exact PHP
/// boolean-to-string conversion instead of maintaining a second target-specific implementation.
pub(super) fn lower_loaded_bool_to_string(ctx: &mut FunctionContext<'_>) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let false_label = ctx.next_label("bool_to_str_false");
            let done_label = ctx.next_label("bool_to_str_done");
            ctx.emitter.instruction(&format!("cbz x0, {}", false_label));       // false stringifies to an empty string
            abi::emit_call_label(ctx.emitter, "__rt_itoa");
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the empty-string fallback after true conversion
            ctx.emitter.label(&false_label);
            emit_canonical_empty_string(ctx);
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            let false_label = ctx.next_label("bool_to_str_false");
            let done_label = ctx.next_label("bool_to_str_done");
            ctx.emitter.instruction("test rax, rax");                           // test whether the boolean payload is false
            ctx.emitter.instruction(&format!("je {}", false_label));            // false stringifies to an empty string
            abi::emit_call_label(ctx.emitter, "__rt_itoa");
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the empty-string fallback after true conversion
            ctx.emitter.label(&false_label);
            emit_canonical_empty_string(ctx);
            ctx.emitter.label(&done_label);
        }
    }
    Ok(())
}

/// Lowers `Op::MixedAddInt`: `$x = $x + k` on a boxed Mixed value, `k` the integer immediate.
///
/// `__rt_mixed_add_int` updates a sole-owner integer box in place, boxes the PHP result for a
/// shared box, an overflow or a float, and sends every other payload through the numeric add, so
/// strings, null, bools and arrays keep PHP's coercion, warnings and TypeErrors.
pub(super) fn lower_mixed_add_int(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let addend = super::expect_i64(inst)?;
    super::core_builtins::publish_warning_site(ctx, inst)?;
    ctx.load_value_to_result(value)?;
    let delta_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    };
    abi::emit_load_int_immediate(ctx.emitter, delta_reg, addend);
    let helper = if inst.op == Op::MixedSubInt { "__rt_mixed_sub_int" } else { "__rt_mixed_add_int" };
    abi::emit_call_label(ctx.emitter, helper);
    store_if_result(ctx, inst)
}

/// Lowers `Op::StrIncDec`: PHP's `++` / `--` applied to a string value.
///
/// The operand is either a concrete `Str` payload or a boxed `Mixed` cell, and the result is
/// an owned boxed `Mixed` value because the operator can change the value's
/// type (`"9"++` is `int(10)`, `"az"++` is `"ba"`). A concrete string goes straight to
/// `__rt_str_inc_dec`; a boxed value goes through `__rt_mixed_inc_dec`, which routes a string
/// payload to the same helper and keeps every other payload on the existing numeric path.
///
/// A proven nonescaping numeric update may instead use a frame cell; string or unknown
/// tags retain the runtime path. Both paths preserve overflow promotion to float.
///
/// The `i64` immediate carries the delta and is `+1` for `++` and `-1` for `--`.
pub(super) fn lower_str_inc_dec(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if let Some(offset) = inst.result.and_then(|value| ctx.numeric_cell_offsets.get(&value).copied()) {
        return super::arithmetic::stack_cell::lower_increment(ctx, inst, offset);
    }
    let value = expect_operand(inst, 0)?;
    let delta = super::expect_i64(inst)?;
    let operand_ty = ctx.value_php_type(value)?.codegen_repr();
    // The string and null deprecations are reported at this statement's line.
    super::core_builtins::publish_warning_site(ctx, inst)?;
    ctx.load_value_to_result(value)?;
    let delta_reg = match (ctx.emitter.target.arch, &operand_ty) {
        (Arch::AArch64, PhpType::Str) => "x3",
        (Arch::AArch64, _) => "x1",
        (Arch::X86_64, PhpType::Str) => "rcx",
        (Arch::X86_64, _) => "rdi",
    };
    abi::emit_load_int_immediate(ctx.emitter, delta_reg, delta);
    let helper = if matches!(operand_ty, PhpType::Str) {
        "__rt_str_inc_dec"
    } else {
        "__rt_mixed_inc_dec"
    };
    abi::emit_call_label(ctx.emitter, helper);
    store_if_result(ctx, inst)
}
