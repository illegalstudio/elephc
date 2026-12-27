//! Purpose:
//! Userspace wrapper reads, stat probes, and mutations.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

/// The `url_stat()` flags PHP hands a wrapper, per stat-family builtin.
///
/// Read off reference PHP with a wrapper that echoes its `$flags`, not inferred from the two
/// documented `STREAM_URL_STAT_*` constants: PHP also sets an internal no-cache bit (4) that
/// userland never sees named. The full observed table is
/// `stat 4 · lstat 5 · filesize 4 · filemtime 4 · fileatime 4 · filectime 4 · fileperms 4 ·
/// fileowner 4 · filegroup 4 · fileinode 4 · file_exists 6 · is_file 6 · is_dir 6 ·
/// is_readable 6 · is_writable 6 · is_writeable 6 · is_executable 6`, i.e. NOCACHE everywhere,
/// plus LINK for `lstat` and QUIET for the predicates. A wrapper that branches on QUIET to
/// decide whether to warn therefore sees the same value it would under PHP. Each predicate
/// calls `url_stat()` exactly ONCE, which is why the permission ones read `mode`, `uid` and
/// `gid` out of a single result instead of one field per call.
pub(super) const URL_STAT_FLAGS_NOCACHE: u64 = 4;
/// `lstat()`: the no-cache bit plus `STREAM_URL_STAT_LINK`.
pub(super) const URL_STAT_FLAGS_LINK: u64 = 5;
/// The existence predicates: the no-cache bit plus `STREAM_URL_STAT_QUIET`.
const URL_STAT_FLAGS_QUIET: u64 = 6;

/// Publishes the elephc-phar `stat()` bridge when `path` may name a `phar://` URL.
///
/// `__rt_user_wrapper_url_stat` answers `phar://` paths through this pointer once no registered
/// wrapper owns the scheme. A literal that is not a `phar://` URL can never need it, so the
/// extern reference (and the `elephc_phar` link requirement that resolves it, see
/// `phar_stat_requirements`) is skipped exactly then.
pub(super) fn publish_phar_stat_bridge_for_path(
    ctx: &mut FunctionContext<'_>,
    path: ValueId,
) -> Result<()> {
    let literal = optional_const_string_operand(ctx, path)?;
    if literal
        .as_deref()
        .is_none_or(|literal| literal.starts_with("phar://"))
    {
        publish_phar_bridge_entries(ctx, &[("elephc_phar_stat", "_elephc_phar_stat_fn")]);
    }
    Ok(())
}

/// Emits the wrapper-vs-filesystem dispatch for `readfile()`.
pub(super) fn emit_readfile_wrapper_dispatch(ctx: &mut FunctionContext<'_>) {
    let wrapper = ctx.next_label("readfile_wrapper");
    let after = ctx.next_label("readfile_after");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #16");                         // reserve path scratch storage across the wrapper probe
            ctx.emitter.instruction("str x1, [sp, #0]");                        // preserve the readfile path pointer
            ctx.emitter.instruction("str x2, [sp, #8]");                        // preserve the readfile path length
            ctx.emitter.instruction("mov x0, x1");                              // pass the path pointer to the wrapper-scheme probe
            ctx.emitter.instruction("mov x1, x2");                              // pass the path length to the wrapper-scheme probe
            abi::emit_call_label(ctx.emitter, "__rt_path_is_wrapper");
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // restore the path pointer for the chosen readfile helper
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // restore the path length for the chosen readfile helper
            ctx.emitter.instruction(&format!("cbnz x0, {}", wrapper));          // registered wrapper schemes stream through the wrapper helper
            abi::emit_call_label(ctx.emitter, "__rt_readfile");
            ctx.emitter.instruction(&format!("b {}", after));                   // skip the wrapper readfile helper after native streaming
            ctx.emitter.label(&wrapper);
            abi::emit_call_label(ctx.emitter, "__rt_readfile_wrapper");
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add sp, sp, #16");                         // release path scratch storage
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 16");                             // reserve path scratch storage across the wrapper probe
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // preserve the readfile path pointer
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // preserve the readfile path length
            ctx.emitter.instruction("mov rdi, rax");                            // pass the path pointer to the wrapper-scheme probe
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the path length to the wrapper-scheme probe
            abi::emit_call_label(ctx.emitter, "__rt_path_is_wrapper");
            ctx.emitter.instruction("test rax, rax");                           // test whether the path scheme matched a registered wrapper
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // restore the path pointer for the chosen readfile helper
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // restore the path length for the chosen readfile helper
            ctx.emitter.instruction(&format!("jnz {}", wrapper));               // registered wrapper schemes stream through the wrapper helper
            abi::emit_call_label(ctx.emitter, "__rt_readfile");
            ctx.emitter.instruction(&format!("jmp {}", after));                 // skip the wrapper readfile helper after native streaming
            ctx.emitter.label(&wrapper);
            abi::emit_call_label(ctx.emitter, "__rt_readfile_wrapper");
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add rsp, 16");                             // release path scratch storage
        }
    }
}

/// Lowers `file_exists()` through userspace `url_stat()` before filesystem stat.
pub(super) fn lower_file_exists_with_wrapper(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "file_exists", 1)?;
    let path = expect_operand(inst, 0)?;
    publish_phar_stat_bridge_for_path(ctx, path)?;
    load_string_to_result(ctx, path, "file_exists")?;
    emit_file_exists_wrapper_dispatch(ctx);
    store_if_result(ctx, inst)
}

/// Emits `file_exists()` wrapper `url_stat()` dispatch for the loaded path.
pub(super) fn emit_file_exists_wrapper_dispatch(ctx: &mut FunctionContext<'_>) {
    let fallback = ctx.next_label("file_exists_fs");
    let done = ctx.next_label("file_exists_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #16");                         // reserve path/result scratch storage
            ctx.emitter.instruction("str x1, [sp, #0]");                        // preserve the path pointer for filesystem stat
            ctx.emitter.instruction("str x2, [sp, #8]");                        // preserve the path length for filesystem stat
            ctx.emitter.instruction("mov x0, x1");                              // pass the path pointer to url_stat
            ctx.emitter.instruction("mov x1, x2");                              // pass the path length to url_stat
            ctx.emitter
                .instruction(&format!("mov x2, #{}", URL_STAT_FLAGS_QUIET));    // PHP passes NOCACHE|QUIET for the existence predicates
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_url_stat");
            abi::emit_symbol_address(ctx.emitter, "x9", "_url_stat_matched");
            ctx.emitter.instruction("ldrb w9, [x9]");                           // read whether a registered wrapper scheme matched
            ctx.emitter.instruction(&format!("cbz w9, {}", fallback));          // fall back to filesystem stat when no wrapper matched
            ctx.emitter.instruction("ldr x10, [x0]");                           // load the boxed url_stat result tag
            ctx.emitter.instruction("cmp x10, #3");                             // tag 3 means PHP false from url_stat
            ctx.emitter.instruction("cset x10, ne");                            // file exists when url_stat returned a non-false value
            ctx.emitter.instruction("str x10, [sp, #0]");                       // preserve the boolean result across boxed-result release
            abi::emit_call_label(ctx.emitter, "__rt_decref_any");
            ctx.emitter.instruction("ldr x0, [sp, #0]");                        // restore the boolean file_exists result
            ctx.emitter.instruction(&format!("b {}", done));                    // skip filesystem stat after wrapper handling
            ctx.emitter.label(&fallback);
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // restore the path pointer for filesystem stat
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // restore the path length for filesystem stat
            abi::emit_call_label(ctx.emitter, "__rt_file_exists");
            ctx.emitter.label(&done);
            ctx.emitter.instruction("add sp, sp, #16");                         // release path/result scratch storage
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 16");                             // reserve path/result scratch storage
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // preserve the path pointer for filesystem stat
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // preserve the path length for filesystem stat
            ctx.emitter.instruction("mov rdi, rax");                            // pass the path pointer to url_stat
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the path length to url_stat
            ctx.emitter
                .instruction(&format!("mov edx, {}", URL_STAT_FLAGS_QUIET));    // PHP passes NOCACHE|QUIET for the existence predicates
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_url_stat");
            abi::emit_symbol_address(ctx.emitter, "r9", "_url_stat_matched");
            ctx.emitter.instruction("movzx r9d, BYTE PTR [r9]");                // read whether a registered wrapper scheme matched
            ctx.emitter.instruction("test r9d, r9d");                           // test the url_stat matched flag
            ctx.emitter.instruction(&format!("jz {}", fallback));               // fall back to filesystem stat when no wrapper matched
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // load the boxed url_stat result tag
            ctx.emitter.instruction("mov rdi, rax");                            // preserve the boxed result pointer across boolean materialization
            ctx.emitter.instruction("cmp r10, 3");                              // tag 3 means PHP false from url_stat
            ctx.emitter.instruction("setne al");                                // file exists when url_stat returned a non-false value
            ctx.emitter.instruction("movzx eax, al");                           // widen the boolean into the result register
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // preserve the boolean result across boxed-result release
            ctx.emitter.instruction("mov rax, rdi");                            // pass the boxed result pointer to decref
            abi::emit_call_label(ctx.emitter, "__rt_decref_any");
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // restore the boolean file_exists result
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip filesystem stat after wrapper handling
            ctx.emitter.label(&fallback);
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // restore the path pointer for filesystem stat
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // restore the path length for filesystem stat
            abi::emit_call_label(ctx.emitter, "__rt_file_exists");
            ctx.emitter.label(&done);
            ctx.emitter.instruction("add rsp, 16");                             // release path/result scratch storage
        }
    }
}

/// Lowers `stat()`/`lstat()` through userspace `url_stat()` before filesystem stat.
///
/// `stat()` was the one member of the stat family that never consulted a registered wrapper:
/// `file_exists()`, `filesize()` and `is_file()` all probe `url_stat()` first, but `stat()`
/// went straight to the filesystem, so `stat("scheme://x")` on a wrapper returned the
/// filesystem's answer for a path that does not exist there. The flags are PHP's own,
/// observed from a wrapper that echoes them: `stat()` passes 4 and `lstat()` 5.
pub(super) fn lower_path_stat_with_wrapper(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    filesystem_label: &str,
    url_stat_flags: u64,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let path = expect_operand(inst, 0)?;
    publish_phar_stat_bridge_for_path(ctx, path)?;
    load_string_to_result(ctx, path, name)?;
    emit_path_stat_wrapper_dispatch(ctx, name, filesystem_label, url_stat_flags)?;
    store_if_result(ctx, inst)
}

/// Emits the `url_stat()`-then-filesystem dispatch for a loaded path.
///
/// The wrapper arm needs no boxing: `__rt_user_wrapper_url_stat` already returns the boxed
/// `array|false` these builtins hand back, which is the same shape
/// `box_stat_array_or_false_result` builds for the filesystem arm.
fn emit_path_stat_wrapper_dispatch(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    filesystem_label: &str,
    url_stat_flags: u64,
) -> Result<()> {
    let fallback = ctx.next_label(&format!("{}_fs", name));
    let done = ctx.next_label(&format!("{}_done", name));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #16");                         // reserve path scratch storage across the wrapper probe
            ctx.emitter.instruction("str x1, [sp, #0]");                        // preserve the path pointer for filesystem stat
            ctx.emitter.instruction("str x2, [sp, #8]");                        // preserve the path length for filesystem stat
            ctx.emitter.instruction("mov x0, x1");                              // pass the path pointer to url_stat
            ctx.emitter.instruction("mov x1, x2");                              // pass the path length to url_stat
            ctx.emitter.instruction(&format!("mov x2, #{}", url_stat_flags));   // pass PHP's own url_stat flags for this builtin
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_url_stat");
            abi::emit_symbol_address(ctx.emitter, "x9", "_url_stat_matched");
            ctx.emitter.instruction("ldrb w9, [x9]");                           // read whether a registered wrapper scheme matched
            ctx.emitter.instruction(&format!("cbz w9, {}", fallback));          // fall back to filesystem stat when no wrapper matched
            ctx.emitter.instruction(&format!("b {}", done));                    // the wrapper result is already the boxed array-or-false
            ctx.emitter.label(&fallback);
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // restore the path pointer for filesystem stat
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // restore the path length for filesystem stat
            abi::emit_call_label(ctx.emitter, filesystem_label);
            box_stat_array_or_false_result(ctx);
            ctx.emitter.label(&done);
            ctx.emitter.instruction("add sp, sp, #16");                         // release path scratch storage
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 16");                             // reserve path scratch storage across the wrapper probe
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // preserve the path pointer for filesystem stat
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // preserve the path length for filesystem stat
            ctx.emitter.instruction("mov rdi, rax");                            // pass the path pointer to url_stat
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the path length to url_stat
            ctx.emitter.instruction(&format!("mov edx, {}", url_stat_flags));   // pass PHP's own url_stat flags for this builtin
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_url_stat");
            abi::emit_symbol_address(ctx.emitter, "r9", "_url_stat_matched");
            ctx.emitter.instruction("movzx r9d, BYTE PTR [r9]");                // read whether a registered wrapper scheme matched
            ctx.emitter.instruction("test r9d, r9d");                           // test the url_stat matched flag
            ctx.emitter.instruction(&format!("jz {}", fallback));               // fall back to filesystem stat when no wrapper matched
            ctx.emitter.instruction(&format!("jmp {}", done));                  // the wrapper result is already the boxed array-or-false
            ctx.emitter.label(&fallback);
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // restore the path pointer for filesystem stat
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // restore the path length for filesystem stat
            abi::emit_call_label(ctx.emitter, filesystem_label);
            box_stat_array_or_false_result(ctx);
            ctx.emitter.label(&done);
            ctx.emitter.instruction("add rsp, 16");                             // release path scratch storage
        }
    }
    Ok(())
}

/// `__rt_user_wrapper_url_stat_field` selector for the `size` key (`filesize()`).
pub(super) const URL_STAT_FIELD_SIZE: usize = 0;
/// `__rt_user_wrapper_url_stat_field` selector for the `mode` key (`fileperms()` and the
/// file-type predicates).
pub(super) const URL_STAT_FIELD_MODE: usize = 1;
/// `__rt_user_wrapper_url_stat_field` selector for the `mtime` key (`filemtime()`).
pub(super) const URL_STAT_FIELD_MTIME: usize = 2;
/// `__rt_user_wrapper_url_stat_field` selector for the `atime` key (`fileatime()`).
pub(super) const URL_STAT_FIELD_ATIME: usize = 6;
/// `__rt_user_wrapper_url_stat_field` selector for the `ctime` key (`filectime()`).
pub(super) const URL_STAT_FIELD_CTIME: usize = 7;
/// `__rt_user_wrapper_url_stat_field` selector for the `uid` key (`fileowner()`).
pub(super) const URL_STAT_FIELD_UID: usize = 8;
/// `__rt_user_wrapper_url_stat_field` selector for the `gid` key (`filegroup()`).
pub(super) const URL_STAT_FIELD_GID: usize = 9;
/// `__rt_user_wrapper_url_stat_field` selector for the `ino` key (`fileinode()`).
pub(super) const URL_STAT_FIELD_INO: usize = 10;

/// Lowers one integer stat getter through userspace `url_stat()[field]` before filesystem stat.
///
/// Serves `filesize()`, `filemtime()`, `fileatime()`, `filectime()`, `fileperms()`,
/// `fileowner()`, `filegroup()` and `fileinode()`: PHP asks a registered wrapper's `url_stat()`
/// for every one of them (with the no-cache flag) and stats the real filesystem only when no
/// wrapper owns the scheme. Both arms of `emit_url_stat_field_or_fallback` leave an int|false
/// success flag beside the payload, so a path that cannot be stat'ed boxes PHP `false` instead
/// of a `0` that would be indistinguishable from a real field value.
pub(super) fn lower_stat_int_with_wrapper(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    fallback_runtime: &str,
    field_selector: usize,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let path = expect_operand(inst, 0)?;
    publish_phar_stat_bridge_for_path(ctx, path)?;
    load_string_to_result(ctx, path, name)?;
    emit_url_stat_field_or_fallback(ctx, fallback_runtime, field_selector, URL_STAT_FLAGS_NOCACHE);
    box_stat_int_or_false_result(ctx);
    store_if_result(ctx, inst)
}

/// Lowers `is_file()` through userspace `url_stat()['mode']` before filesystem stat.
pub(super) fn lower_is_file_with_wrapper(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "is_file", 1)?;
    let path = expect_operand(inst, 0)?;
    publish_phar_stat_bridge_for_path(ctx, path)?;
    load_string_to_result(ctx, path, "is_file")?;
    emit_is_file_wrapper_dispatch(ctx);
    store_if_result(ctx, inst)
}

/// Emits a wrapper url_stat field lookup with a native filesystem fallback.
///
/// SHARED between the integer getters (`lower_stat_int_with_wrapper`), the file-type predicates
/// and the permission predicates. Both arms leave an int|false success flag in `x1`/`rdx` next to
/// the payload (`__rt_user_wrapper_url_stat_field` on the wrapper arm, the runtime helper on the
/// fallback arm). The predicates read the payload register only, so the flag is inert for them;
/// do not remove it on the assumption that only they call this composer.
pub(super) fn emit_url_stat_field_or_fallback(
    ctx: &mut FunctionContext<'_>,
    fallback_runtime: &str,
    field_selector: usize,
    url_stat_flags: u64,
) {
    let fallback = ctx.next_label("url_stat_field_fs");
    let done = ctx.next_label("url_stat_field_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #16");                         // reserve path scratch storage across url_stat
            ctx.emitter.instruction("str x1, [sp, #0]");                        // preserve the path pointer for filesystem fallback
            ctx.emitter.instruction("str x2, [sp, #8]");                        // preserve the path length for filesystem fallback
            ctx.emitter.instruction("mov x0, x1");                              // pass the path pointer to url_stat field lookup
            ctx.emitter.instruction("mov x1, x2");                              // pass the path length to url_stat field lookup
            ctx.emitter.instruction(&format!("mov x2, #{}", field_selector));   // select the url_stat field to extract
            ctx.emitter
                .instruction(&format!("mov x3, #{}", url_stat_flags));          // PHP's own url_stat flags for the calling builtin
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_url_stat_field");
            abi::emit_symbol_address(ctx.emitter, "x9", "_url_stat_matched");
            ctx.emitter.instruction("ldrb w9, [x9]");                           // read whether a registered wrapper scheme matched
            ctx.emitter.instruction(&format!("cbz w9, {}", fallback));          // fall back to filesystem stat when no wrapper matched
            ctx.emitter.instruction(&format!("b {}", done));                    // keep the wrapper field result
            ctx.emitter.label(&fallback);
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // restore the path pointer for filesystem fallback
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // restore the path length for filesystem fallback
            abi::emit_call_label(ctx.emitter, fallback_runtime);
            ctx.emitter.label(&done);
            ctx.emitter.instruction("add sp, sp, #16");                         // release path scratch storage
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 16");                             // reserve path scratch storage across url_stat
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // preserve the path pointer for filesystem fallback
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // preserve the path length for filesystem fallback
            ctx.emitter.instruction("mov rdi, rax");                            // pass the path pointer to url_stat field lookup
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the path length to url_stat field lookup
            ctx.emitter.instruction(&format!("mov edx, {}", field_selector));   // select the url_stat field to extract
            ctx.emitter
                .instruction(&format!("mov ecx, {}", url_stat_flags));          // PHP's own url_stat flags for the calling builtin
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_url_stat_field");
            abi::emit_symbol_address(ctx.emitter, "r9", "_url_stat_matched");
            ctx.emitter.instruction("movzx r9d, BYTE PTR [r9]");                // read whether a registered wrapper scheme matched
            ctx.emitter.instruction("test r9d, r9d");                           // test the url_stat matched flag
            ctx.emitter.instruction(&format!("jz {}", fallback));               // fall back to filesystem stat when no wrapper matched
            ctx.emitter.instruction(&format!("jmp {}", done));                  // keep the wrapper field result
            ctx.emitter.label(&fallback);
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // restore the path pointer for filesystem fallback
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // restore the path length for filesystem fallback
            abi::emit_call_label(ctx.emitter, fallback_runtime);
            ctx.emitter.label(&done);
            ctx.emitter.instruction("add rsp, 16");                             // release path scratch storage
        }
    }
}

/// `S_IFMT` mask isolating the file-type bits of a `url_stat()` mode.
const STAT_FILE_TYPE_MASK: u32 = 0xF000;
/// `S_IFREG`, the file-type bits of a regular file.
const STAT_TYPE_REGULAR: u32 = 0x8000;
/// `S_IFDIR`, the file-type bits of a directory.
const STAT_TYPE_DIRECTORY: u32 = 0x4000;

/// Lowers `is_dir()` through userspace `url_stat()['mode']` before filesystem stat.
pub(super) fn lower_is_dir_with_wrapper(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "is_dir", 1)?;
    let path = expect_operand(inst, 0)?;
    publish_phar_stat_bridge_for_path(ctx, path)?;
    load_string_to_result(ctx, path, "is_dir")?;
    emit_file_type_wrapper_dispatch(ctx, "__rt_is_dir", STAT_TYPE_DIRECTORY, "is_dir");
    store_if_result(ctx, inst)
}

/// `__rt_user_wrapper_url_stat_field` selector for `is_readable()`.
const ACCESS_SELECTOR_READ: usize = 3;
/// `__rt_user_wrapper_url_stat_field` selector for `is_writable()`.
const ACCESS_SELECTOR_WRITE: usize = 4;
/// `__rt_user_wrapper_url_stat_field` selector for `is_executable()`.
const ACCESS_SELECTOR_EXECUTE: usize = 5;

/// Lowers `filetype()` through a wrapper's `url_stat()['mode']` (a registered userspace wrapper or a
/// `phar://` archive) before the native `lstat` helper.
///
/// A wrapper answer maps the `S_IFMT` bits of the mode to php's names (`dir`, `file`, `link`, `char`,
/// `block`, `fifo`, `unknown`); a missing entry (mode 0) yields the null string pointer that
/// `box_stat_string_or_false_result` turns into `false`.
pub(super) fn lower_filetype_with_wrapper(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "filetype", 1)?;
    let path = expect_operand(inst, 0)?;
    publish_phar_stat_bridge_for_path(ctx, path)?;
    load_string_to_result(ctx, path, "filetype")?;
    emit_url_stat_field_or_fallback(ctx, "__rt_filetype", URL_STAT_FIELD_MODE, URL_STAT_FLAGS_LINK);
    let native = ctx.next_label("filetype_native");
    let done = ctx.next_label("filetype_done");
    let missing = ctx.next_label("filetype_missing");
    let types: [(u32, &str); 6] = [
        (0x4000, "dir"),
        (0x8000, "file"),
        (0xA000, "link"),
        (0x2000, "char"),
        (0x6000, "block"),
        (0x1000, "fifo"),
    ];
    let arm = ctx.emitter.target.arch == Arch::AArch64;
    if arm {
        abi::emit_symbol_address(ctx.emitter, "x9", "_url_stat_matched");
        ctx.emitter.instruction("ldrb w9, [x9]");                               // read whether the mode came from a wrapper
        ctx.emitter.instruction(&format!("cbz w9, {}", native));                // the native helper already returned the string
        ctx.emitter.instruction("cmn x0, #1");                                  // the wrapper answers -1 when url_stat() failed
        ctx.emitter.instruction(&format!("b.eq {}", missing));                  // report false
        ctx.emitter.instruction(&format!("and x0, x0, #{:#x}", STAT_FILE_TYPE_MASK)); // isolate the file-type bits of the wrapper mode
        ctx.emitter.instruction(&format!("cbz x0, {}", missing));               // mode 0 means the wrapper has no such entry
    } else {
        abi::emit_symbol_address(ctx.emitter, "r9", "_url_stat_matched");
        ctx.emitter.instruction("movzx r9d, BYTE PTR [r9]");                    // read whether the mode came from a wrapper
        ctx.emitter.instruction("test r9d, r9d");                               // test the url_stat matched flag
        ctx.emitter.instruction(&format!("jz {}", native));                     // the native helper already returned the string
        ctx.emitter.instruction("cmp rax, -1");                                 // the wrapper answers -1 when url_stat() failed
        ctx.emitter.instruction(&format!("je {}", missing));                    // report false
        ctx.emitter.instruction(&format!("and eax, {:#x}", STAT_FILE_TYPE_MASK)); // isolate the file-type bits of the wrapper mode
        ctx.emitter.instruction("test eax, eax");                               // mode 0 means the wrapper has no such entry
        ctx.emitter.instruction(&format!("jz {}", missing));                    // report false
    }
    for (index, (bits, name)) in types.iter().enumerate() {
        let (sym, len) = ctx.data.add_string(name.as_bytes());
        let next = ctx.next_label(&format!("filetype_next{}", index));
        if arm {
            ctx.emitter.instruction(&format!("mov x9, #{:#x}", bits));          // file-type bits of this kind
            ctx.emitter.instruction("cmp x0, x9");                              // does the wrapper mode match it?
            ctx.emitter.instruction(&format!("b.ne {}", next));                 // no: try the next kind
            abi::emit_symbol_address(ctx.emitter, "x1", &sym);
            ctx.emitter.instruction(&format!("mov x2, #{}", len));              // type name length
            ctx.emitter.instruction(&format!("b {}", done));                    // keep this name
        } else {
            ctx.emitter.instruction(&format!("cmp eax, {:#x}", bits));          // does the wrapper mode match this kind?
            ctx.emitter.instruction(&format!("jne {}", next));                  // no: try the next kind
            abi::emit_symbol_address(ctx.emitter, "rax", &sym);
            ctx.emitter.instruction(&format!("mov edx, {}", len));              // type name length
            ctx.emitter.instruction(&format!("jmp {}", done));                  // keep this name
        }
        ctx.emitter.label(&next);
    }
    let (sym, len) = ctx.data.add_string(b"unknown");
    if arm {
        abi::emit_symbol_address(ctx.emitter, "x1", &sym);
        ctx.emitter.instruction(&format!("mov x2, #{}", len));                  // type name length
        ctx.emitter.instruction(&format!("b {}", done));                        // keep "unknown"
        ctx.emitter.label(&missing);
        ctx.emitter.instruction("mov x1, #0");                                  // null string pointer boxes as false
        ctx.emitter.instruction("mov x2, #0");                                  // empty length
    } else {
        abi::emit_symbol_address(ctx.emitter, "rax", &sym);
        ctx.emitter.instruction(&format!("mov edx, {}", len));                  // type name length
        ctx.emitter.instruction(&format!("jmp {}", done));                      // keep "unknown"
        ctx.emitter.label(&missing);
        ctx.emitter.instruction("xor eax, eax");                                // null string pointer boxes as false
        ctx.emitter.instruction("xor edx, edx");                                // empty length
    }
    ctx.emitter.label(&native);
    ctx.emitter.label(&done);
    box_stat_string_or_false_result(ctx);
    store_if_result(ctx, inst)
}

/// Lowers `is_readable()` through userspace `url_stat()` before the filesystem check.
pub(super) fn lower_is_readable_with_wrapper(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_access_predicate_with_wrapper(
        ctx,
        inst,
        "is_readable",
        "__rt_is_readable",
        ACCESS_SELECTOR_READ,
    )
}

/// Lowers `is_writable()`/`is_writeable()` through userspace `url_stat()`.
pub(super) fn lower_is_writable_with_wrapper(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
) -> Result<()> {
    lower_access_predicate_with_wrapper(ctx, inst, name, "__rt_is_writable", ACCESS_SELECTOR_WRITE)
}

/// Lowers `is_executable()` through userspace `url_stat()` before the filesystem check.
pub(super) fn lower_is_executable_with_wrapper(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_access_predicate_with_wrapper(
        ctx,
        inst,
        "is_executable",
        "__rt_is_executable",
        ACCESS_SELECTOR_EXECUTE,
    )
}

/// Lowers one permission predicate through a wrapper's `url_stat()`.
///
/// The runtime helper already answers 0/1 for these selectors — PHP's triad rule needs
/// `mode`, `uid` and `gid` together, which no per-field selector can express — so unlike
/// the file-type predicates there is nothing left to adjust at the call site.
fn lower_access_predicate_with_wrapper(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    fallback_runtime: &str,
    selector: usize,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let path = expect_operand(inst, 0)?;
    publish_phar_stat_bridge_for_path(ctx, path)?;
    load_string_to_result(ctx, path, name)?;
    emit_url_stat_field_or_fallback(ctx, fallback_runtime, selector, URL_STAT_FLAGS_QUIET);
    store_if_result(ctx, inst)
}

/// Emits `is_file()` wrapper url_stat mode extraction plus file-type test.
pub(super) fn emit_is_file_wrapper_dispatch(ctx: &mut FunctionContext<'_>) {
    emit_file_type_wrapper_dispatch(ctx, "__rt_is_file", STAT_TYPE_REGULAR, "is_file");
}

/// Emits a wrapper `url_stat()['mode']` file-type predicate with a filesystem fallback.
///
/// Shared by `is_file()` and `is_dir()`: the two differ only in the `S_IFMT` value they
/// compare against, and writing them separately is how `is_dir()` came to have no wrapper
/// dispatch at all while its twin did.
fn emit_file_type_wrapper_dispatch(
    ctx: &mut FunctionContext<'_>,
    fallback_runtime: &str,
    file_type: u32,
    name: &str,
) {
    emit_url_stat_field_or_fallback(ctx, fallback_runtime, URL_STAT_FIELD_MODE, URL_STAT_FLAGS_QUIET);
    let no_wrapper = ctx.next_label(&format!("{}_no_wrapper_adjust", name));
    let done = ctx.next_label(&format!("{}_adjust_done", name));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x9", "_url_stat_matched");
            ctx.emitter.instruction("ldrb w9, [x9]");                           // read whether the mode came from a wrapper
            ctx.emitter.instruction(&format!("cbz w9, {}", no_wrapper));        // native fallback already returned a boolean
            ctx.emitter
                .instruction(&format!("and x0, x0, #{:#x}", STAT_FILE_TYPE_MASK)); // isolate mode file-type bits from wrapper url_stat
            ctx.emitter.instruction(&format!("mov x9, #{:#x}", file_type));     // materialize the file type this predicate accepts
            ctx.emitter.instruction("cmp x0, x9");                              // compare wrapper mode against that type
            ctx.emitter.instruction("cset x0, eq");                             // return true only for a matching mode
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the native-result path
            ctx.emitter.label(&no_wrapper);
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r9", "_url_stat_matched");
            ctx.emitter.instruction("movzx r9d, BYTE PTR [r9]");                // read whether the mode came from a wrapper
            ctx.emitter.instruction("test r9d, r9d");                           // test the url_stat matched flag
            ctx.emitter.instruction(&format!("jz {}", no_wrapper));             // native fallback already returned a boolean
            ctx.emitter
                .instruction(&format!("and eax, {:#x}", STAT_FILE_TYPE_MASK));  // isolate mode file-type bits from wrapper url_stat
            ctx.emitter.instruction(&format!("cmp eax, {:#x}", file_type));     // compare wrapper mode against that type
            ctx.emitter.instruction("sete al");                                 // return true only for a matching mode
            ctx.emitter.instruction("movzx eax, al");                           // widen the boolean into the result register
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the native-result path
            ctx.emitter.label(&no_wrapper);
            ctx.emitter.label(&done);
        }
    }
}

/// Lowers a single-path wrapper-aware filesystem mutation.
pub(super) fn lower_single_path_wrapper_op(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    runtime_label: &str,
    vtable_slot: usize,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let path = expect_operand(inst, 0)?;
    load_string_to_result(ctx, path, name)?;
    emit_single_path_wrapper_dispatch(ctx, runtime_label, vtable_slot);
    store_if_result(ctx, inst)
}

/// Lowers `mkdir(directory, permissions = 0777, recursive = false)`.
///
/// Both optional arguments reach the runtime, and both reach a registered stream wrapper
/// through the two argument slots its `mkdir` vtable entry already takes: the mode, and an
/// options word carrying PHP's `STREAM_REPORT_ERRORS` (8) plus `STREAM_MKDIR_RECURSIVE` (1)
/// when requested. Before this they were hard-coded to zero and the native helper hard-coded
/// mode 0755, so neither PHP argument existed (issue #506).
///
/// Measured on PHP 8.5.10 with a userland wrapper: `mkdir("w://d")` calls
/// `mkdir($path, 511, 8)`, and `mkdir("w://d", 0700, true)` calls `mkdir($path, 448, 9)`.
pub(super) fn lower_mkdir_wrapper_op(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count_between(inst, "mkdir", 1, 3)?;
    let path = expect_operand(inst, 0)?;
    let permissions = (inst.operands.len() > 1)
        .then(|| expect_operand(inst, 1))
        .transpose()?;
    let recursive = (inst.operands.len() > 2)
        .then(|| expect_operand(inst, 2))
        .transpose()?;
    // The two optional arguments are resolved BEFORE the path: unboxing a `Mixed` calls
    // `__rt_mixed_cast_int`, which clobbers the argument registers the path would be sitting
    // in. They are parked on the stack and popped once the path is staged.
    let (mode_reg, recursive_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x3", "x4"),
        Arch::X86_64 => ("rcx", "r8"),
    };
    let result_reg = abi::int_result_reg(ctx.emitter);
    if let Some(permissions) = permissions {
        resolve_int_operand_to_result(ctx, permissions, "mkdir permissions")?;
        abi::emit_push_reg(ctx.emitter, result_reg);
    }
    if let Some(recursive) = recursive {
        resolve_int_operand_to_result(ctx, recursive, "mkdir recursive")?;
        abi::emit_push_reg(ctx.emitter, result_reg);
    }
    load_string_to_result(ctx, path, "mkdir")?;
    if recursive.is_some() {
        abi::emit_pop_reg(ctx.emitter, recursive_reg);                          // popped first: staged last
    } else {
        abi::emit_load_int_immediate(ctx.emitter, recursive_reg, 0);            // PHP's default $recursive, false
    }
    if permissions.is_some() {
        abi::emit_pop_reg(ctx.emitter, mode_reg);
    } else {
        abi::emit_load_int_immediate(ctx.emitter, mode_reg, 0o777);             // PHP's default $permissions, masked by umask
    }
    emit_mkdir_wrapper_dispatch(ctx);
    store_if_result(ctx, inst)
}

/// Emits `mkdir` wrapper dispatch, forwarding the mode and recursive flag to both paths.
///
/// The shape mirrors `emit_single_path_wrapper_dispatch`; it exists separately because that
/// one passes literal zeros for the wrapper's two argument slots and calls a runtime helper
/// that takes none.
fn emit_mkdir_wrapper_dispatch(ctx: &mut FunctionContext<'_>) {
    let wrapper = ctx.next_label("mkdir_wrapper");
    let after = ctx.next_label("mkdir_after");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #32");                         // reserve scratch across the wrapper probe
            ctx.emitter.instruction("str x1, [sp, #0]");                        // preserve the path pointer for the chosen helper
            ctx.emitter.instruction("str x2, [sp, #8]");                        // preserve the path length for the chosen helper
            ctx.emitter.instruction("str x3, [sp, #16]");                       // preserve the mode across the probe call
            ctx.emitter.instruction("str x4, [sp, #24]");                       // preserve the recursive flag across the probe call
            ctx.emitter.instruction("mov x0, x1");                              // pass the path pointer to the wrapper-scheme probe
            ctx.emitter.instruction("mov x1, x2");                              // pass the path length to the wrapper-scheme probe
            abi::emit_call_label(ctx.emitter, "__rt_path_is_wrapper");
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // restore the path pointer for the chosen helper
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // restore the path length for the chosen helper
            ctx.emitter.instruction("ldr x3, [sp, #16]");                       // restore the mode for the chosen helper
            ctx.emitter.instruction("ldr x4, [sp, #24]");                       // restore the recursive flag for the chosen helper
            ctx.emitter.instruction(&format!("cbnz x0, {}", wrapper));          // registered wrapper schemes use userspace path-op dispatch
            abi::emit_call_label(ctx.emitter, "__rt_mkdir_ex");
            ctx.emitter.instruction(&format!("b {}", after));                   // skip wrapper path-op after the native helper
            ctx.emitter.label(&wrapper);
            ctx.emitter.instruction("mov x0, x1");                              // pass the wrapper path pointer
            ctx.emitter.instruction("mov x1, x2");                              // pass the wrapper path length
            ctx.emitter
                .instruction(&format!("mov x2, #{}", STREAM_WRAPPER_MKDIR_SLOT)); // pass the wrapper vtable slot
            ctx.emitter.instruction("cmp x4, #0");                              // was recursive creation requested?
            ctx.emitter.instruction("cset x4, ne");                             // STREAM_MKDIR_RECURSIVE is 1
            ctx.emitter.instruction("orr x4, x4, #8");                          // STREAM_REPORT_ERRORS, which mkdir() always sets
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_path_op");
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add sp, sp, #32");                         // release the wrapper probe scratch
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 32");                             // reserve scratch across the wrapper probe
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // preserve the path pointer for the chosen helper
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // preserve the path length for the chosen helper
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rcx");           // preserve the mode across the probe call
            ctx.emitter.instruction("mov QWORD PTR [rsp + 24], r8");            // preserve the recursive flag across the probe call
            ctx.emitter.instruction("mov rdi, rax");                            // pass the path pointer to the wrapper-scheme probe
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the path length to the wrapper-scheme probe
            abi::emit_call_label(ctx.emitter, "__rt_path_is_wrapper");
            ctx.emitter.instruction("test rax, rax");                           // test whether the path scheme matched a registered wrapper
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // restore the path pointer for the chosen helper
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // restore the path length for the chosen helper
            ctx.emitter.instruction("mov rcx, QWORD PTR [rsp + 16]");           // restore the mode for the chosen helper
            ctx.emitter.instruction("mov r8, QWORD PTR [rsp + 24]");            // restore the recursive flag for the chosen helper
            ctx.emitter.instruction(&format!("jnz {}", wrapper));               // registered wrapper schemes use userspace path-op dispatch
            abi::emit_call_label(ctx.emitter, "__rt_mkdir_ex");
            ctx.emitter.instruction(&format!("jmp {}", after));                 // skip wrapper path-op after the native helper
            ctx.emitter.label(&wrapper);
            ctx.emitter.instruction("mov rdi, rax");                            // pass the wrapper path pointer
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the wrapper path length
            ctx.emitter
                .instruction(&format!("mov rdx, {}", STREAM_WRAPPER_MKDIR_SLOT)); // pass the wrapper vtable slot
            ctx.emitter.instruction("test r8, r8");                             // was recursive creation requested?
            ctx.emitter.instruction("setne r8b");                               // STREAM_MKDIR_RECURSIVE is 1
            ctx.emitter.instruction("movzx r8, r8b");                           // widen the flag into the full argument register
            ctx.emitter.instruction("or r8, 8");                                // STREAM_REPORT_ERRORS, which mkdir() always sets
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_path_op");
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add rsp, 32");                             // release the wrapper probe scratch
        }
    }
}

/// Emits wrapper dispatch for a single-path mutation with native fallback.
pub(super) fn emit_single_path_wrapper_dispatch(
    ctx: &mut FunctionContext<'_>,
    libc_helper: &str,
    vtable_slot: usize,
) {
    let wrapper = ctx.next_label("path_op_wrapper");
    let after = ctx.next_label("path_op_after");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #16");                         // reserve path scratch storage across the wrapper probe
            ctx.emitter.instruction("str x1, [sp, #0]");                        // preserve the path pointer for the chosen helper
            ctx.emitter.instruction("str x2, [sp, #8]");                        // preserve the path length for the chosen helper
            ctx.emitter.instruction("mov x0, x1");                              // pass the path pointer to the wrapper-scheme probe
            ctx.emitter.instruction("mov x1, x2");                              // pass the path length to the wrapper-scheme probe
            abi::emit_call_label(ctx.emitter, "__rt_path_is_wrapper");
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // restore the path pointer for the chosen helper
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // restore the path length for the chosen helper
            ctx.emitter.instruction(&format!("cbnz x0, {}", wrapper));          // registered wrapper schemes use userspace path-op dispatch
            abi::emit_call_label(ctx.emitter, libc_helper);
            ctx.emitter.instruction(&format!("b {}", after));                   // skip wrapper path-op after native helper
            ctx.emitter.label(&wrapper);
            ctx.emitter.instruction("mov x0, x1");                              // pass the wrapper path pointer
            ctx.emitter.instruction("mov x1, x2");                              // pass the wrapper path length
            ctx.emitter.instruction(&format!("mov x2, #{}", vtable_slot));      // pass the wrapper vtable slot
            ctx.emitter.instruction("mov x3, #0");                              // pass default mode/options argument
            ctx.emitter.instruction("mov x4, #0");                              // pass default value/options argument
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_path_op");
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add sp, sp, #16");                         // release path scratch storage
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 16");                             // reserve path scratch storage across the wrapper probe
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // preserve the path pointer for the chosen helper
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // preserve the path length for the chosen helper
            ctx.emitter.instruction("mov rdi, rax");                            // pass the path pointer to the wrapper-scheme probe
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the path length to the wrapper-scheme probe
            abi::emit_call_label(ctx.emitter, "__rt_path_is_wrapper");
            ctx.emitter.instruction("test rax, rax");                           // test whether the path scheme matched a registered wrapper
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // restore the path pointer for the chosen helper
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // restore the path length for the chosen helper
            ctx.emitter.instruction(&format!("jnz {}", wrapper));               // registered wrapper schemes use userspace path-op dispatch
            abi::emit_call_label(ctx.emitter, libc_helper);
            ctx.emitter.instruction(&format!("jmp {}", after));                 // skip wrapper path-op after native helper
            ctx.emitter.label(&wrapper);
            ctx.emitter.instruction("mov rdi, rax");                            // pass the wrapper path pointer
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the wrapper path length
            ctx.emitter.instruction(&format!("mov rdx, {}", vtable_slot));      // pass the wrapper vtable slot
            ctx.emitter.instruction("xor ecx, ecx");                            // pass default mode/options argument
            ctx.emitter.instruction("xor r8d, r8d");                            // pass default value/options argument
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_path_op");
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add rsp, 16");                             // release path scratch storage
        }
    }
}

/// Emits PHAR-aware `unlink()` dispatch with wrapper/native fallback.
pub(super) fn emit_unlink_maybe_phar_dispatch(ctx: &mut FunctionContext<'_>) {
    let not_phar = ctx.next_label("unlink_not_phar");
    let phar_fail = ctx.next_label("unlink_phar_fail");
    let after = ctx.next_label("unlink_after");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #16");                         // reserve path scratch storage across the PHAR probe
            ctx.emitter.instruction("str x1, [sp, #0]");                        // preserve the unlink path pointer
            ctx.emitter.instruction("str x2, [sp, #8]");                        // preserve the unlink path length
            ctx.emitter.instruction("cmp x2, #7");                              // path must be at least "phar://" long
            ctx.emitter.instruction(&format!("b.lt {}", not_phar));             // shorter paths use normal unlink dispatch
            ctx.emitter.instruction("ldrb w9, [x1, #0]");                       // read scheme byte 0
            ctx.emitter.instruction("cmp w9, #112");                            // compare with 'p'
            ctx.emitter.instruction(&format!("b.ne {}", not_phar));             // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("ldrb w9, [x1, #1]");                       // read scheme byte 1
            ctx.emitter.instruction("cmp w9, #104");                            // compare with 'h'
            ctx.emitter.instruction(&format!("b.ne {}", not_phar));             // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("ldrb w9, [x1, #2]");                       // read scheme byte 2
            ctx.emitter.instruction("cmp w9, #97");                             // compare with 'a'
            ctx.emitter.instruction(&format!("b.ne {}", not_phar));             // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("ldrb w9, [x1, #3]");                       // read scheme byte 3
            ctx.emitter.instruction("cmp w9, #114");                            // compare with 'r'
            ctx.emitter.instruction(&format!("b.ne {}", not_phar));             // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("ldrb w9, [x1, #4]");                       // read scheme separator byte
            ctx.emitter.instruction("cmp w9, #58");                             // compare with ':'
            ctx.emitter.instruction(&format!("b.ne {}", not_phar));             // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("ldrb w9, [x1, #5]");                       // read first slash byte
            ctx.emitter.instruction("cmp w9, #47");                             // compare with '/'
            ctx.emitter.instruction(&format!("b.ne {}", not_phar));             // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("ldrb w9, [x1, #6]");                       // read second slash byte
            ctx.emitter.instruction("cmp w9, #47");                             // compare with '/'
            ctx.emitter.instruction(&format!("b.ne {}", not_phar));             // non-PHAR scheme uses normal unlink dispatch
            abi::emit_symbol_address(ctx.emitter, "x9", "_elephc_phar_delete_url_fn");
            ctx.emitter.instruction("ldr x9, [x9]");                            // load the optional PHAR delete bridge pointer
            ctx.emitter.instruction(&format!("cbz x9, {}", phar_fail));         // missing bridge makes PHAR unlink fail
            ctx.emitter.instruction("ldr x0, [sp, #0]");                        // bridge arg 0 = full phar:// URL pointer
            ctx.emitter.instruction("ldr x1, [sp, #8]");                        // bridge arg 1 = full phar:// URL length
            ctx.emitter.instruction("blr x9");                                  // delete the archive entry through elephc-phar
            ctx.emitter.instruction("cmp x0, #0");                              // test the bridge success flag
            ctx.emitter.instruction("cset x0, ne");                             // normalize bridge result to PHP bool
            ctx.emitter.instruction(&format!("b {}", after));                   // skip native unlink fallback for PHAR URLs
            ctx.emitter.label(&phar_fail);
            ctx.emitter.instruction("mov x0, #0");                              // report false for failed PHAR unlink
            ctx.emitter.instruction(&format!("b {}", after));                   // skip native unlink fallback for PHAR URLs
            ctx.emitter.label(&not_phar);
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // restore the path pointer for normal unlink dispatch
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // restore the path length for normal unlink dispatch
            emit_single_path_wrapper_dispatch(ctx, "__rt_unlink", STREAM_WRAPPER_UNLINK_SLOT);
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add sp, sp, #16");                         // release path scratch storage
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 16");                             // reserve path scratch storage across the PHAR probe
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // preserve the unlink path pointer
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // preserve the unlink path length
            ctx.emitter.instruction("cmp rdx, 7");                              // path must be at least "phar://" long
            ctx.emitter.instruction(&format!("jl {}", not_phar));               // shorter paths use normal unlink dispatch
            ctx.emitter.instruction("cmp BYTE PTR [rax + 0], 0x70");            // compare scheme byte 0 with 'p'
            ctx.emitter.instruction(&format!("jne {}", not_phar));              // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("cmp BYTE PTR [rax + 1], 0x68");            // compare scheme byte 1 with 'h'
            ctx.emitter.instruction(&format!("jne {}", not_phar));              // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("cmp BYTE PTR [rax + 2], 0x61");            // compare scheme byte 2 with 'a'
            ctx.emitter.instruction(&format!("jne {}", not_phar));              // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("cmp BYTE PTR [rax + 3], 0x72");            // compare scheme byte 3 with 'r'
            ctx.emitter.instruction(&format!("jne {}", not_phar));              // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("cmp BYTE PTR [rax + 4], 0x3A");            // compare scheme separator with ':'
            ctx.emitter.instruction(&format!("jne {}", not_phar));              // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("cmp BYTE PTR [rax + 5], 0x2F");            // compare first slash byte
            ctx.emitter.instruction(&format!("jne {}", not_phar));              // non-PHAR scheme uses normal unlink dispatch
            ctx.emitter.instruction("cmp BYTE PTR [rax + 6], 0x2F");            // compare second slash byte
            ctx.emitter.instruction(&format!("jne {}", not_phar));              // non-PHAR scheme uses normal unlink dispatch
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_phar_delete_url_fn", 0);
            ctx.emitter.instruction("test r10, r10");                           // test whether the PHAR delete bridge was published
            ctx.emitter.instruction(&format!("jz {}", phar_fail));              // missing bridge makes PHAR unlink fail
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");            // bridge arg 0 = full phar:// URL pointer
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");            // bridge arg 1 = full phar:// URL length
            ctx.emitter.instruction("call r10");                                // delete the archive entry through elephc-phar
            ctx.emitter.instruction("test rax, rax");                           // test the bridge success flag
            ctx.emitter.instruction("setne al");                                // normalize bridge result to PHP bool
            ctx.emitter.instruction("movzx eax, al");                           // widen the normalized bool
            ctx.emitter.instruction(&format!("jmp {}", after));                 // skip native unlink fallback for PHAR URLs
            ctx.emitter.label(&phar_fail);
            ctx.emitter.instruction("xor eax, eax");                            // report false for failed PHAR unlink
            ctx.emitter.instruction(&format!("jmp {}", after));                 // skip native unlink fallback for PHAR URLs
            ctx.emitter.label(&not_phar);
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // restore the path pointer for normal unlink dispatch
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // restore the path length for normal unlink dispatch
            emit_single_path_wrapper_dispatch(ctx, "__rt_unlink", STREAM_WRAPPER_UNLINK_SLOT);
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add rsp, 16");                             // release path scratch storage
        }
    }
}

/// Lowers `rename()` through userspace wrapper rename dispatch before libc rename.
pub(super) fn lower_rename_with_wrapper(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "rename", 2)?;
    let from = expect_operand(inst, 0)?;
    let to = expect_operand(inst, 1)?;
    let wrapper = ctx.next_label("rename_wrapper");
    let after = ctx.next_label("rename_after");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_to_result(ctx, from, "rename source")?;
            ctx.emitter.instruction("sub sp, sp, #32");                         // reserve source and destination path scratch storage
            ctx.emitter.instruction("str x1, [sp, #0]");                        // preserve the source path pointer
            ctx.emitter.instruction("str x2, [sp, #8]");                        // preserve the source path length
            load_string_to_result(ctx, to, "rename destination")?;
            ctx.emitter.instruction("str x1, [sp, #16]");                       // preserve the destination path pointer
            ctx.emitter.instruction("str x2, [sp, #24]");                       // preserve the destination path length
            ctx.emitter.instruction("ldr x0, [sp, #0]");                        // pass source path pointer to wrapper-scheme probe
            ctx.emitter.instruction("ldr x1, [sp, #8]");                        // pass source path length to wrapper-scheme probe
            abi::emit_call_label(ctx.emitter, "__rt_path_is_wrapper");
            ctx.emitter.instruction(&format!("cbnz x0, {}", wrapper));          // registered source scheme uses wrapper rename
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // pass source path pointer to native rename
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // pass source path length to native rename
            ctx.emitter.instruction("ldr x3, [sp, #16]");                       // pass destination path pointer to native rename
            ctx.emitter.instruction("ldr x4, [sp, #24]");                       // pass destination path length to native rename
            abi::emit_call_label(ctx.emitter, "__rt_rename");
            ctx.emitter.instruction(&format!("b {}", after));                   // skip wrapper rename after native helper
            ctx.emitter.label(&wrapper);
            ctx.emitter.instruction("ldr x0, [sp, #0]");                        // pass source path pointer to wrapper rename
            ctx.emitter.instruction("ldr x1, [sp, #8]");                        // pass source path length to wrapper rename
            ctx.emitter.instruction("ldr x2, [sp, #16]");                       // pass destination path pointer to wrapper rename
            ctx.emitter.instruction("ldr x3, [sp, #24]");                       // pass destination path length to wrapper rename
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_rename");
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add sp, sp, #32");                         // release path scratch storage
        }
        Arch::X86_64 => {
            load_string_to_result(ctx, from, "rename source")?;
            ctx.emitter.instruction("sub rsp, 32");                             // reserve source and destination path scratch storage
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // preserve the source path pointer
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // preserve the source path length
            load_string_to_result(ctx, to, "rename destination")?;
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax");           // preserve the destination path pointer
            ctx.emitter.instruction("mov QWORD PTR [rsp + 24], rdx");           // preserve the destination path length
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");            // pass source path pointer to wrapper-scheme probe
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");            // pass source path length to wrapper-scheme probe
            abi::emit_call_label(ctx.emitter, "__rt_path_is_wrapper");
            ctx.emitter.instruction("test rax, rax");                           // test whether the source scheme matched a wrapper
            ctx.emitter.instruction(&format!("jnz {}", wrapper));               // registered source scheme uses wrapper rename
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 0]");            // pass source path pointer to native rename
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // pass source path length to native rename
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");           // pass destination path pointer to native rename
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 24]");           // pass destination path length to native rename
            abi::emit_call_label(ctx.emitter, "__rt_rename");
            ctx.emitter.instruction(&format!("jmp {}", after));                 // skip wrapper rename after native helper
            ctx.emitter.label(&wrapper);
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");            // pass source path pointer to wrapper rename
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");            // pass source path length to wrapper rename
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 16]");           // pass destination path pointer to wrapper rename
            ctx.emitter.instruction("mov rcx, QWORD PTR [rsp + 24]");           // pass destination path length to wrapper rename
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_rename");
            ctx.emitter.label(&after);
            ctx.emitter.instruction("add rsp, 32");                             // release path scratch storage
        }
    }
    store_if_result(ctx, inst)
}
