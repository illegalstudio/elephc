//! Purpose:
//! Filesystem mutations and path string builtins.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

/// Lowers `file_exists(path)` through the target-aware runtime stat helper.
pub(crate) fn lower_file_exists(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_file_exists_with_wrapper(ctx, inst)
}

/// Lowers `unlink(path)` through the target-aware runtime helper.
pub(crate) fn lower_unlink(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count_between(inst, "unlink", 1, 2)?; // the optional $context is applied by the call lowering
    let path = expect_operand(inst, 0)?;
    let path_literal = optional_const_string_operand(ctx, path)?;
    let can_be_phar = path_literal
        .as_deref()
        .map(|path| path.starts_with("phar://"))
        .unwrap_or(true);
    // A runtime path publishes only when the link carries the bridge; see
    // `dynamic_phar_libraries_linked`. The unpublished slot makes a `phar://` unlink fail.
    if can_be_phar && (path_literal.is_some() || super::phar_read::dynamic_phar_libraries_linked(ctx)) {
        publish_phar_delete_function_pointer(ctx);
    }
    load_string_to_result(ctx, path, "unlink")?;
    if can_be_phar {
        emit_unlink_maybe_phar_dispatch(ctx);
    } else {
        emit_single_path_wrapper_dispatch(ctx, "__rt_unlink", STREAM_WRAPPER_UNLINK_SLOT);
    }
    store_if_result(ctx, inst)
}

/// Lowers `mkdir(path, permissions?, recursive?, context?)` through wrapper-aware runtime helpers.
pub(crate) fn lower_mkdir(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count_between(inst, "mkdir", 1, 4)?;
    if inst.operands.len() > 3 {
        // The stream `$context` operand is already evaluated for its effects; no wrapper dispatch
        // consumes it, so the wrapper-aware lowering sees only path, permissions and recursive.
        let mut without_context = inst.clone();
        without_context.operands.truncate(3);
        return lower_mkdir_wrapper_op(ctx, &without_context);
    }
    lower_mkdir_wrapper_op(ctx, inst)
}

/// Lowers `rmdir(path)` through the target-aware runtime helper.
pub(crate) fn lower_rmdir(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_single_path_wrapper_op(ctx, inst, "rmdir", "__rt_rmdir", STREAM_WRAPPER_RMDIR_SLOT)
}

/// Lowers `chdir(path)` through the target-aware runtime helper.
pub(crate) fn lower_chdir(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_unary_path_predicate(ctx, inst, "chdir", "__rt_chdir")
}

/// Lowers `copy(source, dest)` through the target-aware runtime helper.
pub(crate) fn lower_copy(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_binary_path_call(ctx, inst, "copy", "__rt_copy")
}

/// Lowers `rename(from, to)` through the target-aware runtime helper.
pub(crate) fn lower_rename(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_rename_with_wrapper(ctx, inst)
}

/// Lowers `tempnam(directory, prefix)` through the target-aware runtime helper.
pub(crate) fn lower_tempnam(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_binary_path_call(ctx, inst, "tempnam", "__rt_tempnam")
}

/// Lowers `scandir(path)` through the target-aware runtime directory listing helper.
pub(crate) fn lower_scandir(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count_between(inst, "scandir", 1, 3)?;
    let path = expect_operand(inst, 0)?;
    if let Some(order) = inst.operands.get(1).copied() {
        require_int(
            ctx.load_value_to_result(order)?.codegen_repr(),
            "scandir sorting_order",
        )?;
    } else {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    }
    let order_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    load_string_to_result(ctx, path, "scandir")?;
    abi::emit_call_label(ctx.emitter, "__rt_scandir");
    abi::emit_pop_reg(ctx.emitter, order_reg);

    let sort_ascending = ctx.next_label("scandir_sort_ascending");
    let sort_descending = ctx.next_label("scandir_sort_descending");
    let done = ctx.next_label("scandir_sort_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #2", order_reg));         // SCANDIR_SORT_NONE preserves the directory stream order
            ctx.emitter.instruction(&format!("b.eq {}", done));                // skip sorting for PHP's no-sort mode
            ctx.emitter.instruction(&format!("cbz {}, {}", order_reg, sort_ascending)); // zero selects ascending lexical order
            ctx.emitter.instruction(&format!("b {}", sort_descending));        // every other integer selects descending order like php-src
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, 2", order_reg));          // SCANDIR_SORT_NONE preserves the directory stream order
            ctx.emitter.instruction(&format!("je {}", done));                  // skip sorting for PHP's no-sort mode
            ctx.emitter.instruction(&format!("test {}, {}", order_reg, order_reg)); // zero selects ascending lexical order
            ctx.emitter.instruction(&format!("jz {}", sort_ascending));
            ctx.emitter.instruction(&format!("jmp {}", sort_descending));      // every other integer selects descending order like php-src
        }
    }

    ctx.emitter.label(&sort_ascending);
    emit_scandir_string_sort(ctx, "__rt_sort_str_bytes");
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&sort_descending);
    emit_scandir_string_sort(ctx, "__rt_rsort_str_bytes");
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Sorts the current scandir string array in place while preserving its pointer as the builtin
/// result across the void string-sort runtime helper.
fn emit_scandir_string_sort(ctx: &mut FunctionContext<'_>, runtime_label: &str) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result_reg);
    let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    if arg_reg != result_reg {
        ctx.emitter
            .instruction(&format!("mov {}, {}", arg_reg, result_reg));
    }
    abi::emit_call_label(ctx.emitter, runtime_label);
    abi::emit_pop_reg(ctx.emitter, result_reg);
}

/// Lowers `glob(pattern, flags?)` through the target-aware runtime glob expansion helper.
pub(crate) fn lower_glob(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count_between(inst, "glob", 1, 2)?;
    let pattern = expect_operand(inst, 0)?;
    load_string_to_result(ctx, pattern, "glob pattern")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #16");                         // preserve the pattern string pair while loading optional flags
            ctx.emitter.instruction("stp x1, x2, [sp]");                        // save the pattern pointer and length
            if inst.operands.len() == 2 {
                let flags = expect_operand(inst, 1)?;
                require_int(
                    ctx.load_value_to_result(flags)?.codegen_repr(),
                    "glob flags",
                )?;
            } else {
                ctx.emitter.instruction("mov x0, #0");                          // use the default zero flag mask
            }
            ctx.emitter.instruction("mov x3, x0");                              // pass the portable PHP flag mask in the helper's scalar register
            ctx.emitter.instruction("ldp x1, x2, [sp]");                        // restore the pattern pointer and length
            ctx.emitter.instruction("add sp, sp, #16");                         // release pattern scratch storage
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 16");                             // preserve the pattern string pair while loading optional flags
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // save the pattern pointer
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // save the pattern length
            if inst.operands.len() == 2 {
                let flags = expect_operand(inst, 1)?;
                require_int(
                    ctx.load_value_to_result(flags)?.codegen_repr(),
                    "glob flags",
                )?;
            } else {
                ctx.emitter.instruction("xor eax, eax");                        // use the default zero flag mask
            }
            ctx.emitter.instruction("mov rdi, rax");                            // pass the portable PHP flag mask in the helper's scalar register
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");                // restore the pattern pointer
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // restore the pattern length
            ctx.emitter.instruction("add rsp, 16");                             // release pattern scratch storage
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_glob");
    store_if_result(ctx, inst)
}

/// Lowers `chmod(path, mode)` through the target-aware runtime helper.
pub(crate) fn lower_chmod(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_chmod_with_wrapper(ctx, inst)
}

/// Lowers `chown(path, owner)` for integer UIDs and string user names.
pub(crate) fn lower_chown(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_chown_or_chgrp(ctx, inst, "chown", PrincipalKind::Owner)
}

/// Lowers `chgrp(path, group)` for integer GIDs and string group names.
pub(crate) fn lower_chgrp(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_chown_or_chgrp(ctx, inst, "chgrp", PrincipalKind::Group)
}

/// Lowers `lchown(path, owner)` for integer UIDs and string user names without following symlinks.
pub(crate) fn lower_lchown(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_lchown_or_lchgrp(ctx, inst, "lchown", PrincipalKind::Owner)
}

/// Lowers `lchgrp(path, group)` for integer GIDs and string group names without following symlinks.
pub(crate) fn lower_lchgrp(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_lchown_or_lchgrp(ctx, inst, "lchgrp", PrincipalKind::Group)
}

/// Lowers `umask(mask?)` through the target-aware runtime helper.
pub(crate) fn lower_umask(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "umask", 0, 1)?;
    if inst.operands.is_empty() {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x0, #0");                          // probe the current umask with a temporary zero mask
                abi::emit_call_label(ctx.emitter, "__rt_umask");
                ctx.emitter.instruction("stp x0, xzr, [sp, #-16]!");            // save the probed previous mask while restoring it
                ctx.emitter.instruction("ldr x0, [sp]");                        // pass the previous mask back to restore process state
                abi::emit_call_label(ctx.emitter, "__rt_umask");
                ctx.emitter.instruction("ldp x0, xzr, [sp], #16");              // return the originally probed mask to PHP
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("xor eax, eax");                        // probe the current umask with a temporary zero mask
                abi::emit_call_label(ctx.emitter, "__rt_umask");
                ctx.emitter.instruction("push rax");                            // save the probed previous mask while restoring it
                ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");            // pass the previous mask back to restore process state
                abi::emit_call_label(ctx.emitter, "__rt_umask");
                ctx.emitter.instruction("pop rax");                             // return the originally probed mask to PHP
            }
        }
        return store_if_result(ctx, inst);
    }
    let mask = expect_operand(inst, 0)?;
    require_int(ctx.load_value_to_result(mask)?.codegen_repr(), "umask mask")?;
    abi::emit_call_label(ctx.emitter, "__rt_umask");
    store_if_result(ctx, inst)
}

/// Lowers `touch(path, mtime?, atime?)` through the target-aware runtime helper.
pub(crate) fn lower_touch(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "touch", 1, 3)?;
    let path = expect_operand(inst, 0)?;
    load_string_to_result(ctx, path, "touch path")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_touch_args_aarch64(ctx, inst)?,
        Arch::X86_64 => lower_touch_args_x86_64(ctx, inst)?,
    }
    emit_touch_wrapper_dispatch(ctx);
    store_if_result(ctx, inst)
}

/// Lowers `basename(path, suffix?)` through the target-aware runtime helper.
pub(crate) fn lower_basename(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "basename", 1, 2)?;
    let path = expect_operand(inst, 0)?;
    load_string_to_result(ctx, path, "basename path")?;
    if inst.operands.len() == 2 {
        let suffix = expect_operand(inst, 1)?;
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
                load_string_to_result(ctx, suffix, "basename suffix")?;
                ctx.emitter.instruction("mov x3, x1");                          // pass the suffix pointer in the runtime helper's secondary string slot
                ctx.emitter.instruction("mov x4, x2");                          // pass the suffix length in the runtime helper's secondary string slot
                abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            }
            Arch::X86_64 => {
                abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
                load_string_to_result(ctx, suffix, "basename suffix")?;
                ctx.emitter.instruction("mov rdi, rax");                        // pass the suffix pointer while the path remains on the stack
                ctx.emitter.instruction("mov rsi, rdx");                        // pass the suffix length while the path remains on the stack
                abi::emit_pop_reg_pair(ctx.emitter, "rax", "rdx");
            }
        }
    } else {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x3, #0");                          // signal that no suffix pointer was supplied
                ctx.emitter.instruction("mov x4, #0");                          // signal that no suffix length was supplied
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("xor edi, edi");                        // signal that no suffix pointer was supplied
                ctx.emitter.instruction("xor esi, esi");                        // signal that no suffix length was supplied
            }
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_basename");
    store_if_result(ctx, inst)
}

/// Lowers `dirname(path, levels?)` through the target-aware runtime helper.
pub(crate) fn lower_dirname(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "dirname", 1, 2)?;
    let path = expect_operand(inst, 0)?;
    load_string_to_result(ctx, path, "dirname path")?;
    if inst.operands.len() == 1 {
        abi::emit_call_label(ctx.emitter, "__rt_dirname");
        return store_if_result(ctx, inst);
    }
    let levels = expect_operand(inst, 1)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            require_int(ctx.load_value_to_result(levels)?.codegen_repr(), "dirname levels")?;
            ctx.emitter.instruction("mov x3, x0");                              // pass the requested parent depth to the levels-aware runtime helper
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            require_int(ctx.load_value_to_result(levels)?.codegen_repr(), "dirname levels")?;
            ctx.emitter.instruction("mov rdi, rax");                            // pass the requested parent depth to the levels-aware runtime helper
            abi::emit_pop_reg_pair(ctx.emitter, "rax", "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_dirname_levels");
    store_if_result(ctx, inst)
}

/// Lowers `fnmatch(pattern, filename, flags?)` through the target-aware runtime helper.
pub(crate) fn lower_fnmatch(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fnmatch", 2, 3)?;
    let pattern = expect_operand(inst, 0)?;
    let filename = expect_operand(inst, 1)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_to_result(ctx, pattern, "fnmatch pattern")?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            load_string_to_result(ctx, filename, "fnmatch filename")?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            if inst.operands.len() == 3 {
                let flags = expect_operand(inst, 2)?;
                require_int(ctx.load_value_to_result(flags)?.codegen_repr(), "fnmatch flags")?;
                ctx.emitter.instruction("mov x5, x0");                          // pass the caller-supplied fnmatch flags to the runtime helper
            } else {
                ctx.emitter.instruction("mov x5, #0");                          // use the PHP default flags value
            }
            abi::emit_pop_reg_pair(ctx.emitter, "x3", "x4");
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            load_string_to_result(ctx, pattern, "fnmatch pattern")?;
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            load_string_to_result(ctx, filename, "fnmatch filename")?;
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            if inst.operands.len() == 3 {
                let flags = expect_operand(inst, 2)?;
                require_int(ctx.load_value_to_result(flags)?.codegen_repr(), "fnmatch flags")?;
                ctx.emitter.instruction("mov rcx, rax");                        // pass the caller-supplied fnmatch flags to the runtime helper
            } else {
                ctx.emitter.instruction("xor ecx, ecx");                        // use the PHP default flags value
            }
            abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi");
            abi::emit_pop_reg_pair(ctx.emitter, "rax", "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fnmatch");
    store_if_result(ctx, inst)
}

/// Lowers `pathinfo(path, flags?)` through string, array, or boxed dynamic helpers.
pub(crate) fn lower_pathinfo(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "pathinfo", 1, 2)?;
    let path = expect_operand(inst, 0)?;
    load_string_to_result(ctx, path, "pathinfo path")?;
    let result_ty = inst.result_php_type.codegen_repr();
    if inst.operands.len() == 1 {
        abi::emit_call_label(ctx.emitter, "__rt_pathinfo_array");
        if result_ty == PhpType::Mixed {
            box_owned_pathinfo_array_as_mixed(ctx);
        }
        return store_if_result(ctx, inst);
    }
    let flag = expect_operand(inst, 1)?;
    match result_ty {
        PhpType::AssocArray { .. } => {
            abi::emit_call_label(ctx.emitter, "__rt_pathinfo_array");
        }
        PhpType::Str => {
            lower_pathinfo_string(ctx, flag)?;
        }
        PhpType::Mixed => {
            lower_pathinfo_mixed(ctx, flag)?;
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "pathinfo result PHP type {:?}",
                other
            )));
        }
    }
    store_if_result(ctx, inst)
}
