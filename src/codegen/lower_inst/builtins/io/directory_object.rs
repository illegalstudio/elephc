//! Purpose:
//! Lowers `dir()` and the methods of the internal `Directory` class it returns.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for `RuntimeFnId::Dir`.
//! - `crate::codegen::lower_inst::runtime_calls` for the `Directory` method call targets,
//!   which `crate::ir_lower::core_methods` puts in place of the method bodies.
//!
//! Key details:
//! - `dir()` binds its arguments left to right as php-src's ZPP does: `$directory` as a `string`
//!   through the caller's `strict_types` (a `Stringable` object converts, an array or another
//!   object throws `TypeError`, `null` is deprecated in coercive mode), then the NUL-byte
//!   `ValueError`, then the `?resource` check of a `$context` known only at run time. A
//!   `Stringable` argument's text is a fresh heap string, which a cleanup record releases if a
//!   later check, a warning handler or a user wrapper throws, and the lowering frees after.
//! - `__rt_dir` opens the directory, warns as php-src does when it cannot, and answers the
//!   owned boxed `Directory|false`; the object keeps the path and the boxed directory resource.
//! - A method first asks `__rt_directory_handle` for the handle, which throws php-src's `Error`
//!   or `TypeError` for an altered or closed one, then reuses the dispatch of `readdir()`,
//!   `rewinddir()` and `closedir()` between the C library and user stream wrappers.
//! - `close()` stamps the release sentinel into the resource box as `closedir()` does, so every
//!   copy of the handle reads as closed and scope cleanup does not close it twice.

use super::*;
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_builtin_int_argument, emit_builtin_string_argument, BuiltinScalarParam,
};
use crate::ir::{Immediate, RuntimeCallTarget};

/// The `?resource $context` parameter of a builtin, as its refusals name it.
pub(super) struct ContextParam {
    pub function: &'static str,
    pub position: usize,
}

impl ContextParam {
    /// php-src's refusal of a value that is neither a resource nor null, before the type name.
    fn refusal(&self) -> String {
        format!(
            "{}(): Argument #{} ($context) must be of type resource or null, ",
            self.function, self.position
        )
    }

    /// php-src's refusal of a resource that is not a stream context.
    fn not_stream_context(&self) -> String {
        format!("{}(): supplied resource is not a valid Stream-Context resource", self.function)
    }
}

/// Which of the two refusals of a `$context` a check raises.
///
/// php-src refuses a value that is no resource while it parses the arguments, before the
/// operation. A resource of another kind raises its `TypeError` inside the operation, which goes
/// on without a context: `unlink($file, STDIN)` deletes the file, then throws. Only a user stream
/// wrapper is not called then.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ContextCheck {
    /// Both, before the operation.
    Whole,
    /// Only the refusal of a value that is no resource.
    Type,
    /// Only the refusal of a resource that is no stream context.
    Kind,
}

/// Refuses the `$context` of `inst`, when it has one, that is neither a resource nor null. It
/// runs before the operation; [`store_result_with_context`] completes the check after it.
pub(super) fn check_context_type(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    param: &ContextParam,
) -> Result<()> {
    let Some(context) = inst.operands.get(param.position - 1).copied() else {
        return Ok(());
    };
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    check_runtime_context(ctx, context, param, ContextCheck::Type)
}

/// Refuses the `$context` of `inst`, when it has one, that is a resource of another kind than a
/// stream context. php creates no user stream wrapper after that refusal, so the wrapper routes
/// run this before they call the wrapper's method. It clobbers the caller-saved registers.
pub(super) fn check_context_kind(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    param: &ContextParam,
) -> Result<()> {
    match inst.operands.get(param.position - 1).copied() {
        Some(context) => check_runtime_context(ctx, context, param, ContextCheck::Kind),
        None => Ok(()),
    }
}

/// Stores the integer result of an operation that ran, after refusing a `$context` that is a
/// resource of another kind than a stream context.
pub(super) fn store_result_with_context(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    param: &ContextParam,
) -> Result<()> {
    if inst.operands.len() >= param.position {
        let result = abi::int_result_reg(ctx.emitter);
        abi::emit_push_reg(ctx.emitter, result);
        check_context_kind(ctx, inst, param)?;
        abi::emit_pop_reg(ctx.emitter, result);
    }
    store_if_result(ctx, inst)
}

// The temporary stack area the arguments bind into, in bytes from its base.
const ARG_TEXT: usize = 0;
const ARG_TEXT_LEN: usize = 8;
/// The answer of the runtime helper while an owned text is released.
const ARG_RESULT: usize = 16;
/// An owned `Stringable` text, or 0.
const ARG_OWNER: usize = 24;
/// The bound `$sorting_order` of `scandir()`.
const ARG_ORDER: usize = 32;
/// The cleanup record that releases that text if anything throws before it is freed.
const ARG_RECORD: usize = 48;
const ARG_AREA: usize = ARG_RECORD + crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;

/// Lowers `dir(directory, context = null)` to `__rt_dir`, binding `$directory` by PHP's rules and
/// checking a context whose type is only known at run time.
pub(crate) fn lower_dir(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count_between(inst, "dir", 1, 2)?;
    bind_directory(ctx, inst, "dir")?;
    if inst.operands.len() == 2 {
        let param = ContextParam { function: "dir", position: 2 };
        check_runtime_context(ctx, expect_operand(inst, 1)?, &param, ContextCheck::Whole)?;
    }
    call_with_directory(ctx, inst, "__rt_dir")
}

/// Lowers `scandir(directory, sorting_order = SCANDIR_SORT_ASCENDING, context = null)` to
/// `__rt_scandir`, which takes the order in the first argument register beside the path.
///
/// The arguments bind left to right, then php's own checks follow: an empty path, and a resource
/// that is no stream context.
pub(crate) fn lower_scandir(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count_between(inst, "scandir", 1, 3)?;
    bind_directory(ctx, inst, "scandir")?;
    let result = abi::int_result_reg(ctx.emitter);
    match inst.operands.get(1).copied() {
        Some(order) => {
            let strict = calls_strictly(inst);
            let param = BuiltinScalarParam { function: "scandir", position: 2, name: "sorting_order", strict };
            emit_builtin_int_argument(ctx, order, &param)?;
        }
        None => abi::emit_load_int_immediate(
            ctx.emitter,
            result,
            crate::codegen_support::runtime::SCANDIR_SORT_ASCENDING,
        ),
    }
    abi::emit_store_to_sp(ctx.emitter, result, ARG_ORDER);
    let context = inst.operands.get(2).copied();
    let param = ContextParam { function: "scandir", position: 3 };
    if let Some(context) = context {
        check_runtime_context(ctx, context, &param, ContextCheck::Type)?;
    }
    let named = ctx.next_label("scandir_path_given");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_TEXT_LEN);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &named);
    crate::codegen::lower_inst::exceptions::emit_value_error(
        ctx,
        "scandir(): Argument #1 ($directory) must not be empty",
    );
    ctx.emitter.label(&named);
    if let Some(context) = context {
        check_runtime_context(ctx, context, &param, ContextCheck::Kind)?;
    }
    let order = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, order, ARG_ORDER);
    call_with_directory(ctx, inst, "__rt_scandir")
}

/// Returns whether the call was written in a file with `strict_types=1`. A direct call carries
/// its file's mode; a callable wrapper reads its caller's.
fn calls_strictly(inst: &Instruction) -> bool {
    matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    )
}

/// Reserves the argument area and binds the first operand of `inst` into it as the `string
/// $directory` of `function`, refusing a NUL byte. [`call_with_directory`] releases the area;
/// until then a cleanup record frees the text of a `Stringable` object if anything throws.
fn bind_directory(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    function: &'static str,
) -> Result<()> {
    let subject = expect_operand(inst, 0)?;
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let result = abi::int_result_reg(ctx.emitter);
    assert!(ARG_AREA % 16 == 0 && ARG_ORDER + 8 <= ARG_RECORD);
    abi::emit_reserve_temporary_stack(ctx.emitter, ARG_AREA);
    let strict = calls_strictly(inst);
    let param = BuiltinScalarParam { function, position: 1, name: "directory", strict };
    emit_builtin_string_argument(ctx, inst, subject, &param, ARG_OWNER)?;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_store_to_sp(ctx.emitter, length, ARG_TEXT_LEN);
    // -- `__toString()` ran user code: later diagnostics name this call's line again --
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    // -- from here on the record releases an owned text if anything throws --
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    for word in (0..crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE).step_by(8) {
        abi::emit_store_to_sp(ctx.emitter, result, ARG_RECORD + word);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_guard_owned_at_stack(ctx.emitter, result, "__rt_exception_release_owned", ARG_RECORD);
    // -- php's Z_PARAM_PATH refuses a NUL byte once the path is bound --
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, ARG_TEXT_LEN);
    let scan = ctx.next_label("dir_path_nul_scan");
    let nul = ctx.next_label("dir_path_nul");
    let clean = ctx.next_label("dir_path_no_nul");
    crate::codegen::lower_inst::str_nul_guard::emit_nul_scan(ctx, &scan, &nul, &clean);
    ctx.emitter.label(&nul);
    crate::codegen::lower_inst::exceptions::emit_value_error(
        ctx,
        &format!("{function}(): Argument #1 ($directory) must not contain any null bytes"),
    );
    ctx.emitter.label(&clean);
    Ok(())
}

/// Calls `helper` with the directory [`bind_directory`] bound, releases the text and the argument
/// area, and stores the answer.
fn call_with_directory(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    helper: &str,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, ARG_TEXT_LEN);
    abi::emit_call_label(ctx.emitter, helper);
    // -- the text was only lent: drop the record, then an owned text, keeping the answer --
    abi::emit_store_to_sp(ctx.emitter, result, ARG_RESULT);
    abi::emit_unguard_owned_at_stack(ctx.emitter, ARG_RECORD);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_RESULT);
    abi::emit_release_temporary_stack(ctx.emitter, ARG_AREA);
    store_if_result(ctx, inst)
}

/// Throws php-src's `TypeError` for a `$context` that is neither a stream context nor null.
///
/// A resource binds only when it is a stream context; php-src's `php_stream_context_from_zval()`
/// refuses a file, a directory or a closed handle. Any other boxed value is named by its tag (a
/// live `?ptr` boxes as its integer address). The checker also lets a nullable type through for
/// its null, and `?int` stays unboxed as a tagged scalar, whose null binds and whose integer is
/// refused. A context of any other static type was refused by the checker, so it needs no code
/// here. `check` selects the refusals to raise.
pub(super) fn check_runtime_context(
    ctx: &mut FunctionContext<'_>,
    context: crate::ir::ValueId,
    param: &ContextParam,
    check: ContextCheck,
) -> Result<()> {
    let raw = ctx.raw_value_php_type(context)?;
    // -- an unboxed resource (`STDIN`, `stream_context_create()`) carries its payload as an
    // integer, so it is recognized by its PHP type before `codegen_repr()` turns it into `int` --
    if matches!(raw, PhpType::Resource(_)) {
        if check == ContextCheck::Type {
            return Ok(());
        }
        let accepted = ctx.next_label("context_accepted");
        ctx.load_value_to_result(context)?;
        let payload = abi::int_result_reg(ctx.emitter);
        emit_stream_context_check(ctx, payload, &accepted, param);
        ctx.emitter.label(&accepted);
        return Ok(());
    }
    match raw.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => {}
        PhpType::TaggedScalar if check == ContextCheck::Kind => return Ok(()),
        PhpType::TaggedScalar => {
            let accepted = ctx.next_label("context_accepted");
            ctx.load_value_to_result(context)?;
            crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, &accepted);
            crate::codegen::lower_inst::exceptions::emit_type_error(
                ctx,
                &format!("{}int given", param.refusal()),
            );
            ctx.emitter.label(&accepted);
            return Ok(());
        }
        _ => return Ok(()),
    }
    let accepted = ctx.next_label("context_accepted");
    let null_name = ctx.next_label("context_null_name");
    ctx.load_value_to_result(context)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {accepted}"));            // a null cell pointer is PHP null, which binds
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // is the boxed cell pointer null?
            ctx.emitter.instruction(&format!("jz {accepted}"));                 // a null cell pointer is PHP null, which binds
        }
    }
    let resource = ctx.next_label("context_resource");
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let tag = abi::int_result_reg(ctx.emitter);
    crate::codegen::lower_inst::enums::emit_mixed_tag_branch(ctx, tag, 8, &accepted);
    if check == ContextCheck::Type {
        crate::codegen::lower_inst::enums::emit_mixed_tag_branch(ctx, tag, 9, &accepted);
    } else {
        crate::codegen::lower_inst::enums::emit_mixed_tag_branch(ctx, tag, 9, &resource);
    }
    if check == ContextCheck::Kind {
        abi::emit_jump(ctx.emitter, &accepted);
        ctx.emitter.label(&resource);
        emit_boxed_context_check(ctx, &accepted, param);
        ctx.emitter.label(&accepted);
        return Ok(());
    }
    crate::codegen::lower_inst::scalar_param_guard::emit_rejected_type_name(ctx, context, &null_name)?;
    crate::codegen::lower_inst::scalar_param_guard::emit_throw_with_name(
        ctx, &param.refusal(), " given", &[], false,
    )?;
    if check == ContextCheck::Whole {
        ctx.emitter.label(&resource);
        emit_boxed_context_check(ctx, &accepted, param);
    }
    ctx.emitter.label(&accepted);
    Ok(())
}

/// Checks the resource `__rt_mixed_unbox` has just unboxed: it binds only when its low payload
/// word is a stream context's.
fn emit_boxed_context_check(ctx: &mut FunctionContext<'_>, accepted: &str, param: &ContextParam) {
    let payload = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    };
    emit_stream_context_check(ctx, payload, accepted, param);
}

/// Branches to `accepted` when `payload` may be a stream context's resource payload, and
/// otherwise throws php-src's `TypeError` for a resource that is not a stream context.
///
/// Every context the compiled runtime creates carries the reserved default-context payload, so
/// a compiled file or directory handle, or a closed handle's negative release sentinel, is
/// refused at the call line. Eval-owned payloads start right above the reserved one, and compiled
/// code cannot yet tell an eval context from an eval file handle (#3234), so every eval-owned
/// resource still binds, through the same signed comparison.
fn emit_stream_context_check(
    ctx: &mut FunctionContext<'_>,
    payload: &str,
    accepted: &str,
    param: &ContextParam,
) {
    let scratch = match ctx.emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    };
    abi::emit_load_int_immediate(
        ctx.emitter,
        scratch,
        crate::codegen_support::runtime::DEFAULT_CONTEXT_PAYLOAD,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {payload}, {scratch}"));      // compare with the reserved stream context payload
            ctx.emitter.instruction(&format!("b.ge {accepted}"));               // a context, or an eval-owned resource, binds
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {payload}, {scratch}"));      // compare with the reserved stream context payload
            ctx.emitter.instruction(&format!("jge {accepted}"));                // a context, or an eval-owned resource, binds
        }
    }
    crate::codegen::lower_inst::exceptions::emit_type_error(ctx, &param.not_stream_context());
}

/// The index `__rt_directory_handle` names a method by in its closed-handle `TypeError`.
fn method_index(target: RuntimeCallTarget) -> Result<i64> {
    match target {
        RuntimeCallTarget::DirectoryRead => Ok(0),
        RuntimeCallTarget::DirectoryRewind => Ok(1),
        RuntimeCallTarget::DirectoryClose => Ok(2),
        other => Err(CodegenIrError::unsupported(format!(
            "{} is not a Directory method",
            other.as_eir()
        ))),
    }
}

/// Lowers `Directory::read()`, `rewind()` or `close()` on the receiver in operand 0.
pub(crate) fn lower_directory_method(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeCallTarget,
) -> Result<()> {
    let index = method_index(target)?;
    let receiver = expect_operand(inst, 0)?;
    ctx.load_value_to_result(receiver)?;
    let method = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_int_immediate(ctx.emitter, method, index);
    abi::emit_call_label(ctx.emitter, "__rt_directory_handle");
    match target {
        RuntimeCallTarget::DirectoryRead => {
            lower_directory_handle_dispatch(
                ctx, "__rt_readdir", "__rt_user_wrapper_dir_readdir", "directory_read",
            );
            box_owned_string_or_false_result(ctx, "directory_read");
        }
        RuntimeCallTarget::DirectoryRewind => lower_directory_handle_dispatch(
            ctx, "__rt_rewinddir", "__rt_user_wrapper_dir_rewinddir", "directory_rewind",
        ),
        _ => {
            // -- the box goes where closedir() keeps it for the release sentinel --
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("str x1, [sp, #-16]!");             // stash the resource box pointer the handle helper returned
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("sub rsp, 16");                     // reserve a 16-byte aligned slot for the box pointer
                    ctx.emitter.instruction("mov QWORD PTR [rsp], rdx");        // stash the resource box pointer the handle helper returned
                }
            }
            super::resource_handles::emit_resource_release_sentinel(ctx.emitter);
            lower_directory_handle_dispatch(
                ctx, "__rt_closedir", "__rt_user_wrapper_dir_closedir", "directory_close",
            );
        }
    }
    store_if_result(ctx, inst)
}
