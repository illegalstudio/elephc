//! Purpose:
//! Stream wrapper registration, context state, and stream content reads.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

/// Lowers `stream_wrapper_register(protocol, class, flags?)`.
///
/// A LITERAL class name that no class in the module answers to throws php's `TypeError` instead
/// of registering. MEASURED on `php -n` 8.5.6:
///
/// ```text
/// Fatal error: Uncaught TypeError: stream_wrapper_register(): Argument #2 ($class) must be a
/// valid class name, NoSuchWrapperClass given
/// ```
///
/// The throw is CATCHABLE, which is why the refusal belongs here and not in the checker: a
/// program that wraps the call in `try`/`catch` is valid php, and refusing it at compile time
/// made it unbuildable. The class question is asked of `class_infos` — the same set `class_exists`
/// folds against, so the two cannot disagree.
///
/// ⚠️ A class name that is not a literal still registers unchecked. Refusing it needs the name
/// at RUN time: a table walk to answer the question and a composed message to name the class.
pub(crate) fn lower_stream_wrapper_register(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_wrapper_register", 2, 3)?;
    let protocol = expect_operand(inst, 0)?;
    let class = expect_operand(inst, 1)?;
    if let Some(class_name) = optional_const_string_operand(ctx, class)? {
        // php asks whether the NAME is declared, not whether it can be instantiated: a trait, an
        // interface and an abstract class all register happily and fail at the open instead —
        // MEASURED, and php-src's own `streams/bug74951.phpt` registers a trait on purpose. Only
        // a name declared nowhere is the TypeError, so every declared type name counts here.
        // Every DECLARED name counts: php asks whether the name is declared, not who declared
        // it. The injected preludes rely on that — the zip and pgsql preludes register their
        // own `__Elephc*` wrapper classes — so a synthetic-name prefix filter here rejected the
        // engine's own wrappers. A class the compiler synthesized is still a declared name; a
        // program that registers one gets the same answer php would give for any other name it
        // never declared itself only if that name truly is not in the program.
        let declared = ctx
            .module
            .class_infos
            .keys()
            .chain(ctx.module.interface_infos.keys())
            .chain(ctx.module.enum_infos.keys())
            .chain(ctx.module.declared_interface_names.iter())
            .chain(ctx.module.declared_trait_names.iter());
        if !crate::codegen::lower_inst::builtins::contains_folded(declared, &class_name) {
            let location = ctx
                .module
                .source_path
                .clone()
                .map(|file| (file, inst.span.map_or(0, |span| span.line)));
            super::super::super::exceptions::emit_type_error_at(
                ctx,
                &format!(
                    "stream_wrapper_register(): Argument #2 ($class) must be a valid class name, \
                     {class_name} given"
                ),
                location,
            );
            return Ok(());
        }
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_to_result(ctx, protocol, "stream_wrapper_register protocol")?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            load_string_to_result(ctx, class, "stream_wrapper_register class")?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            if let Some(flags) = inst.operands.get(2).copied() {
                require_int(
                    ctx.load_value_to_result(flags)?.codegen_repr(),
                    "stream_wrapper_register flags",
                )?;
                ctx.emitter.instruction("mov x4, x0");                          // pass registration flags as the fifth runtime argument
            } else {
                ctx.emitter.instruction("mov x4, #0");                          // omitted registration flags default to zero
            }
            abi::emit_pop_reg_pair(ctx.emitter, "x2", "x3");
            abi::emit_pop_reg_pair(ctx.emitter, "x0", "x1");
        }
        Arch::X86_64 => {
            load_string_to_result(ctx, protocol, "stream_wrapper_register protocol")?;
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            load_string_to_result(ctx, class, "stream_wrapper_register class")?;
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            if let Some(flags) = inst.operands.get(2).copied() {
                require_int(
                    ctx.load_value_to_result(flags)?.codegen_repr(),
                    "stream_wrapper_register flags",
                )?;
                ctx.emitter.instruction("mov r8, rax");                         // pass registration flags as the fifth runtime argument
            } else {
                ctx.emitter.instruction("xor r8d, r8d");                        // omitted registration flags default to zero
            }
            abi::emit_pop_reg_pair(ctx.emitter, "rdx", "rcx");
            abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_register");
    store_if_result(ctx, inst)
}

/// Lowers `stream_wrapper_unregister(protocol)`.
pub(crate) fn lower_stream_wrapper_unregister(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_wrapper_unregister", 1)?;
    let protocol = expect_operand(inst, 0)?;
    load_string_to_result(ctx, protocol, "stream_wrapper_unregister protocol")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // pass the protocol pointer as the first runtime argument
            ctx.emitter.instruction("mov x1, x2");                              // pass the protocol byte length as the second runtime argument
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the protocol pointer as the first runtime argument
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the protocol byte length as the second runtime argument
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_unregister");
    store_if_result(ctx, inst)
}

/// Lowers `stream_wrapper_restore(protocol)` by clearing its disabled bit.
///
/// PHP answers all three cases differently, and elephc now matches each:
/// a built-in that `stream_wrapper_unregister()` disabled is restored silently and reports
/// `true`; a built-in that was never disabled reports `true` with a Notice; a scheme that
/// never existed reports `false` with a Warning. Only the two diagnostics were missing —
/// the return values already matched.
///
/// The scheme bytes are spilled once around the whole body: `__rt_builtin_wrapper_index`
/// clobbers them, and every one of the three exits needs them or the matching release, so a
/// single reserve/release pair keeps the stack balanced whichever way the call goes.
pub(crate) fn lower_stream_wrapper_restore(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_wrapper_restore", 1)?;
    let protocol = expect_operand(inst, 0)?;
    load_string_to_result(ctx, protocol, "stream_wrapper_restore protocol")?;
    let restored = ctx.next_label("swr_restored");
    let unchanged = ctx.next_label("swr_unchanged");
    let done = ctx.next_label("swr_done");
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("str x1, [sp, #0]");                        // keep the scheme pointer for the diagnostics
            ctx.emitter.instruction("str x2, [sp, #8]");                        // keep the scheme length for the diagnostics
            ctx.emitter.instruction("mov x0, x1");                              // protocol pointer
            ctx.emitter.instruction("mov x1, x2");                              // protocol length
            abi::emit_call_label(ctx.emitter, "__rt_builtin_wrapper_index");
            ctx.emitter.instruction("cmp x0, #0");                              // compare against the expected value
            ctx.emitter.instruction(&format!("b.ge {}", restored));             // a built-in name can be restored
            ctx.emitter.instruction("mov x0, #1");                              // diagnostic kind 1 = warning
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // scheme pointer
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // scheme length
            abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_restore_diag");
            ctx.emitter.instruction("mov x0, #0");                              // unknown scheme reports false
            ctx.emitter.instruction(&format!("b {}", done));                    // branch to {}
            ctx.emitter.label(&restored);
            abi::emit_symbol_address(ctx.emitter, "x9", "_disabled_builtin_wrappers");
            ctx.emitter.instruction("ldr x10, [x9]");                           // current disabled mask
            ctx.emitter.instruction("mov x11, #1");                             // move the value
            ctx.emitter.instruction("lsl x11, x11, x0");                        // bit for this wrapper
            ctx.emitter.instruction("tst x10, x11");                            // was it actually unregistered?
            ctx.emitter.instruction(&format!("b.eq {}", unchanged));            // never changed: PHP emits a Notice
            ctx.emitter.instruction("bic x10, x10, x11");                       // clear it: the built-in is available again
            ctx.emitter.instruction("str x10, [x9]");                           // move the value
            ctx.emitter.instruction("mov x0, #1");                              // report success
            ctx.emitter.instruction(&format!("b {}", done));                    // branch to {}
            ctx.emitter.label(&unchanged);
            ctx.emitter.instruction("mov x0, #0");                              // diagnostic kind 0 = notice
            ctx.emitter.instruction("ldr x1, [sp, #0]");                        // scheme pointer
            ctx.emitter.instruction("ldr x2, [sp, #8]");                        // scheme length
            abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_restore_diag");
            ctx.emitter.instruction("mov x0, #1");                              // PHP still reports success here
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov QWORD PTR [rsp + 0], rax");            // keep the scheme pointer for the diagnostics
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");            // keep the scheme length for the diagnostics
            ctx.emitter.instruction("mov rdi, rax");                            // protocol pointer
            ctx.emitter.instruction("mov rsi, rdx");                            // protocol length
            abi::emit_call_label(ctx.emitter, "__rt_builtin_wrapper_index");
            ctx.emitter.instruction("cmp rax, 0");                              // compare against the expected value
            ctx.emitter.instruction(&format!("jge {}", restored));              // a built-in name can be restored
            ctx.emitter.instruction("mov rdi, 1");                              // diagnostic kind 1 = warning
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 0]");            // scheme pointer
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // scheme length
            abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_restore_diag");
            ctx.emitter.instruction("xor eax, eax");                            // unknown scheme reports false
            ctx.emitter.instruction(&format!("jmp {}", done));                  // branch to {}
            ctx.emitter.label(&restored);
            ctx.emitter.instruction("mov rcx, rax");                            // built-in index
            abi::emit_symbol_address(ctx.emitter, "r9", "_disabled_builtin_wrappers");
            ctx.emitter.instruction("mov r10, QWORD PTR [r9]");                 // current disabled mask
            ctx.emitter.instruction("mov r11, 1");                              // move the value
            ctx.emitter.instruction("shl r11, cl");                             // bit for this wrapper
            ctx.emitter.instruction("test r10, r11");                           // was it actually unregistered?
            ctx.emitter.instruction(&format!("jz {}", unchanged));              // never changed: PHP emits a Notice
            ctx.emitter.instruction("not r11");                                 // apply the arithmetic operation
            ctx.emitter.instruction("and r10, r11");                            // clear it: the built-in is available again
            ctx.emitter.instruction("mov QWORD PTR [r9], r10");                 // move the value
            ctx.emitter.instruction("mov eax, 1");                              // report success
            ctx.emitter.instruction(&format!("jmp {}", done));                  // branch to {}
            ctx.emitter.label(&unchanged);
            ctx.emitter.instruction("mov rdi, 0");                              // diagnostic kind 0 = notice
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 0]");            // scheme pointer
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");            // scheme length
            abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_restore_diag");
            ctx.emitter.instruction("mov eax, 1");                              // PHP still reports success here
            ctx.emitter.label(&done);
        }
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    store_if_result(ctx, inst)
}

/// The `FILE:LINE` a stream-context refusal is reported at.
///
/// A `TypeError` raised from inside one of these builtins belongs to the call the user wrote, so
/// the uncaught report ends in ` in FILE:LINE`, carries php's frame #0 and answers `getLine()`
/// when it is caught. Spelled once because both `stream_context_create()` and
/// `stream_context_set_params()` reach the same refusal.
fn instruction_location(ctx: &FunctionContext<'_>, inst: &Instruction) -> Option<(String, u32)> {
    ctx.module
        .source_path
        .clone()
        .map(|file| (file, inst.span.map_or(0, |span| span.line)))
}

/// Lowers `stream_context_create(options?, params?)` into a dynamic ContextState resource.
pub(crate) fn lower_stream_context_create(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_context_create", 0, 2)?;
    if let Some(options) = inst.operands.first().copied() {
        store_stream_context_options(ctx, options, true, StreamContextOptionsParam::CREATE)?;
    } else {
        clear_stream_context_options(ctx);
    }
    clear_stream_notification_callback(ctx);
    if let Some(params) = inst.operands.get(1).copied() {
        capture_stream_notification_callback(ctx, params)?;
        merge_stream_context_params_options_into_scratch(ctx, params, instruction_location(ctx, inst))?;
    }
    emit_dynamic_stream_context_allocation(ctx, "stream_context_create");
    store_if_result(ctx, inst)
}

/// Allocates a 32-byte ContextState and boxes its generation-safe registry handle.
///
/// The construction globals are detached into the state before publishing the
/// handle. A failed state or registry allocation releases every acquired child.
pub(super) fn emit_dynamic_stream_context_allocation(
    ctx: &mut FunctionContext<'_>,
    _label_prefix: &str,
) {
    let state_alloc_failed = ctx.next_label("sctx_state_alloc_failed");
    let registry_alloc_failed = ctx.next_label("sctx_registry_alloc_failed");
    let done_label = ctx.next_label("sctx_alloc_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x9", "_stream_context_options");
            ctx.emitter.instruction("ldr x10, [x9]");                           // detach the retained options hash from construction scratch
            ctx.emitter.instruction("str xzr, [x9]");                           // the new ContextState takes ownership of the options reference
            abi::emit_symbol_address(ctx.emitter, "x9", "_stream_notification_callback");
            ctx.emitter.instruction("ldr x11, [x9]");                           // detach the retained notification descriptor
            ctx.emitter.instruction("str xzr, [x9]");                           // the new ContextState takes ownership of the notifier
            abi::emit_push_reg_pair(ctx.emitter, "x10", "x11");
            ctx.emitter.instruction("mov x0, #32");                             // ContextState stores options, params, notifier, and flags
            abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
            ctx.emitter.instruction(&format!("cbz x0, {}", state_alloc_failed)); // release detached children when state allocation fails
            ctx.emitter.instruction("ldr x9, [sp]");                            // reload the retained options hash
            ctx.emitter.instruction("str x9, [x0]");                            // ContextState.options = detached options
            ctx.emitter.instruction("str xzr, [x0, #8]");                       // ContextState.params starts empty
            ctx.emitter.instruction("ldr x9, [sp, #8]");                        // reload the retained notifier descriptor
            ctx.emitter.instruction("str x9, [x0, #16]");                       // ContextState.notifier = detached notifier
            ctx.emitter.instruction("str xzr, [x0, #24]");                      // ContextState.flags starts clear
            abi::emit_push_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("mov x1, x0");                              // pass ContextState as registry state
            ctx.emitter.instruction("mov x0, #2");                              // registry resource kind 2 = Context
            ctx.emitter.instruction("mov x2, #1");                              // context is request-owned
            abi::emit_call_label(ctx.emitter, "__rt_resource_alloc");
            ctx.emitter.instruction(&format!("cbz x0, {}", registry_alloc_failed)); // unwind ContextState when registry growth fails
            ctx.emitter.instruction("ldr x1, [sp]");                            // secondary result: the ContextState behind the handle
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip construction-error cleanup after success
            ctx.emitter.label(&registry_alloc_failed);
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_heap_free");
            release_detached_context_children_aarch64(ctx);
            emit_fd_result(ctx, 0);
            ctx.emitter.instruction("mov x1, #0");                              // no ContextState behind a failed allocation
            ctx.emitter.instruction(&format!("b {}", done_label));              // share the false result after registry failure
            ctx.emitter.label(&state_alloc_failed);
            release_detached_context_children_aarch64(ctx);
            emit_fd_result(ctx, 0);
            ctx.emitter.instruction("mov x1, #0");                              // no ContextState behind a failed allocation
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r9", "_stream_context_options");
            ctx.emitter.instruction("mov r10, QWORD PTR [r9]");                 // detach the retained options hash from construction scratch
            ctx.emitter.instruction("mov QWORD PTR [r9], 0");                   // the new ContextState takes ownership of the options reference
            abi::emit_symbol_address(ctx.emitter, "r9", "_stream_notification_callback");
            ctx.emitter.instruction("mov r11, QWORD PTR [r9]");                 // detach the retained notification descriptor
            ctx.emitter.instruction("mov QWORD PTR [r9], 0");                   // the new ContextState takes ownership of the notifier
            abi::emit_push_reg_pair(ctx.emitter, "r10", "r11");
            ctx.emitter.instruction("mov eax, 32");                             // ContextState stores options, params, notifier, and flags
            abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
            ctx.emitter.instruction("test rax, rax");                           // did libc allocate ContextState?
            ctx.emitter.instruction(&format!("jz {}", state_alloc_failed));     // release detached children on allocation failure
            ctx.emitter.instruction("mov r9, QWORD PTR [rsp]");                 // reload the retained options hash
            ctx.emitter.instruction("mov QWORD PTR [rax], r9");                 // ContextState.options = detached options
            ctx.emitter.instruction("mov QWORD PTR [rax + 8], 0");              // ContextState.params starts empty
            ctx.emitter.instruction("mov r9, QWORD PTR [rsp + 8]");             // reload the retained notifier descriptor
            ctx.emitter.instruction("mov QWORD PTR [rax + 16], r9");            // ContextState.notifier = detached notifier
            ctx.emitter.instruction("mov QWORD PTR [rax + 24], 0");             // ContextState.flags starts clear
            abi::emit_push_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("mov rsi, rax");                            // pass ContextState as registry state
            ctx.emitter.instruction("mov edi, 2");                              // registry resource kind 2 = Context
            ctx.emitter.instruction("mov edx, 1");                              // context is request-owned
            abi::emit_call_label(ctx.emitter, "__rt_resource_alloc");
            ctx.emitter.instruction("test rax, rax");                           // did the registry allocate a generation handle?
            ctx.emitter.instruction(&format!("jz {}", registry_alloc_failed));  // unwind ContextState when registry growth fails
            ctx.emitter.instruction("mov rdx, QWORD PTR [rsp]");                // secondary result: the ContextState behind the handle
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip construction-error cleanup after success
            ctx.emitter.label(&registry_alloc_failed);
            abi::emit_pop_reg(ctx.emitter, "rax");
            abi::emit_call_label(ctx.emitter, "__rt_heap_free");
            release_detached_context_children_x86_64(ctx);
            emit_fd_result(ctx, 0);
            ctx.emitter.instruction("xor edx, edx");                            // no ContextState behind a failed allocation
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // share the false result after registry failure
            ctx.emitter.label(&state_alloc_failed);
            release_detached_context_children_x86_64(ctx);
            emit_fd_result(ctx, 0);
            ctx.emitter.instruction("xor edx, edx");                            // no ContextState behind a failed allocation
        }
    }
    ctx.emitter.label(&done_label);
}

/// Releases the options and notifier pair detached during failed AArch64 context construction.
fn release_detached_context_children_aarch64(ctx: &mut FunctionContext<'_>) {
    let options_done = ctx.next_label("sctx_release_options_done");
    let notifier_done = ctx.next_label("sctx_release_notifier_done");
    ctx.emitter.instruction("ldr x0, [sp]");                                    // load the retained options hash from the construction pair
    ctx.emitter.instruction(&format!("cbz x0, {}", options_done));              // skip release when no options were supplied
    abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    ctx.emitter.label(&options_done);
    ctx.emitter.instruction("ldr x0, [sp, #8]");                                // load the retained notification descriptor
    ctx.emitter.instruction(&format!("cbz x0, {}", notifier_done));             // skip release when no notification callback was supplied
    callable_descriptor::emit_release_current_descriptor(ctx.emitter);
    ctx.emitter.label(&notifier_done);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Releases the options and notifier pair detached during failed x86_64 context construction.
fn release_detached_context_children_x86_64(ctx: &mut FunctionContext<'_>) {
    let options_done = ctx.next_label("sctx_release_options_done");
    let notifier_done = ctx.next_label("sctx_release_notifier_done");
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");                        // load the retained options hash from the construction pair
    ctx.emitter.instruction("test rax, rax");                                   // were context options supplied?
    ctx.emitter.instruction(&format!("jz {}", options_done));                   // skip release when the options pointer is null
    abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    ctx.emitter.label(&options_done);
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                    // load the retained notification descriptor
    ctx.emitter.instruction("test rax, rax");                                   // was a notification callback supplied?
    ctx.emitter.instruction(&format!("jz {}", notifier_done));                  // skip release when the descriptor pointer is null
    callable_descriptor::emit_release_current_descriptor(ctx.emitter);
    ctx.emitter.label(&notifier_done);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Lowers `stream_context_get_default(options?)`.
pub(crate) fn lower_stream_context_get_default(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_context_get_default", 0, 1)?;
    emit_default_stream_context(
        ctx,
        inst.operands.first().copied(),
        StreamContextOptionsParam::GET_DEFAULT,
    )?;
    store_if_result(ctx, inst)
}

/// Lowers `stream_context_set_default(options)`.
pub(crate) fn lower_stream_context_set_default(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_context_set_default", 1)?;
    emit_default_stream_context(
        ctx,
        inst.operands.first().copied(),
        StreamContextOptionsParam::SET_DEFAULT,
    )?;
    store_if_result(ctx, inst)
}

/// Returns the retained, lazily allocated default stream-context handle.
///
/// The global keeps one permanent registry reference. Every PHP return receives
/// a separate retain, while supplied options replace the existing ContextState
/// child or initialize the state during first allocation.
fn emit_default_stream_context(
    ctx: &mut FunctionContext<'_>,
    options: Option<ValueId>,
    param: StreamContextOptionsParam,
) -> Result<()> {
    if let Some(options) = options {
        store_stream_context_options(ctx, options, true, param)?;
    } else {
        clear_stream_context_options(ctx);
    }
    clear_stream_notification_callback(ctx);

    let existing_label = ctx.next_label("sctx_default_existing");
    let retain_label = ctx.next_label("sctx_default_retain");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x9", "_stream_default_context_handle");
            ctx.emitter.instruction("ldr x0, [x9]");                            // load the registry handle owned by the default-context global
            ctx.emitter.instruction(&format!("cbnz x0, {}", existing_label));   // reuse the stable default context after first allocation
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r9", "_stream_default_context_handle");
            ctx.emitter.instruction("mov rax, QWORD PTR [r9]");                 // load the registry handle owned by the default-context global
            ctx.emitter.instruction("test rax, rax");                           // has the default ContextState been allocated?
            ctx.emitter.instruction(&format!("jnz {}", existing_label));        // reuse the stable default context after first allocation
        }
    }
    emit_dynamic_stream_context_allocation(ctx, "stream_context_default");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x9", "_stream_default_context_handle");
            ctx.emitter.instruction("str x0, [x9]");                            // transfer the creator reference to the global owner
            abi::emit_symbol_address(ctx.emitter, "x9", "_stream_default_context_state");
            ctx.emitter.instruction("str x1, [x9]");                            // remember the state behind that handle
            ctx.emitter.instruction(&format!("b {}", retain_label));            // skip replacement for the newly initialized state
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r9", "_stream_default_context_handle");
            ctx.emitter.instruction("mov QWORD PTR [r9], rax");                 // transfer the creator reference to the global owner
            abi::emit_symbol_address(ctx.emitter, "r9", "_stream_default_context_state");
            ctx.emitter.instruction("mov QWORD PTR [r9], rdx");                 // remember the state behind that handle
            ctx.emitter.instruction(&format!("jmp {}", retain_label));          // skip replacement for the newly initialized state
        }
    }

    ctx.emitter.label(&existing_label);
    if options.is_some() {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {}
            Arch::X86_64 => {
                ctx.emitter.instruction("mov rdi, rax");                        // pass the existing opaque handle to typed context lookup
            }
        }
        abi::emit_call_label(ctx.emitter, "__rt_context_state");
        emit_transfer_stream_context_options_to_loaded_state(ctx);
    }

    ctx.emitter.label(&retain_label);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x9", "_stream_default_context_handle");
            ctx.emitter.instruction("ldr x0, [x9]");                            // reload the global-owned opaque handle for the PHP return
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r9", "_stream_default_context_handle");
            ctx.emitter.instruction("mov rdi, QWORD PTR [r9]");                 // pass the global-owned opaque handle to registry retain
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_resource_retain");
    Ok(())
}

/// php-src's `E_DEPRECATED` text for the two-argument `stream_context_set_option()` form.
///
/// The notice fires on the ARITY, not on the argument's type: `stream_context_set_option($c,
/// $array, null)` is a THREE-argument call and stays quiet, which MEASURED on `php -n` 8.5.6.
/// It was added in php 8.3, so it is version-gated like the rest of the diagnostic surface.
const STREAM_CONTEXT_SET_OPTION_TWO_ARG_DEPRECATION: &str =
    "Deprecated: Calling stream_context_set_option() with 2 arguments is deprecated, \
     use stream_context_set_options() instead\n";

/// php-src's `ValueError` when a STRING wrapper reaches the three-argument form.
///
/// The stub's `mixed $value` carries no default at all — it is `UNKNOWN`, not `null` — so an
/// absent fourth argument is a refusal rather than "pass null".
const STREAM_CONTEXT_SET_OPTION_VALUE_REQUIRED: &str =
    "stream_context_set_option(): Argument #4 ($value) must be provided when argument #2 \
     ($wrapper_or_options) is a string";

/// php-src's `ValueError` when an ARRAY wrapper is paired with a fourth `$value` argument.
const STREAM_CONTEXT_SET_OPTION_VALUE_FORBIDDEN: &str =
    "stream_context_set_option(): Argument #4 ($value) cannot be provided when argument #2 \
     ($wrapper_or_options) is an array";

/// php-src's `ValueError` when an ARRAY wrapper is paired with a non-null `$option_name`.
const STREAM_CONTEXT_SET_OPTION_NAME_MUST_BE_NULL: &str =
    "stream_context_set_option(): Argument #3 ($option_name) must be null when argument #2 \
     ($wrapper_or_options) is an array";

/// Reports whether an operand's declared type is an array, the shape php's `array|string`
/// `$wrapper_or_options` takes when the caller means "merge this whole options map".
fn stream_context_wrapper_is_array(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
}

/// Which of php's two names for the array form the caller wrote.
///
/// php 8.3 added `stream_context_set_options()` and deprecated the two-argument
/// `stream_context_set_option()` in the same release. The two do identical work, so they share one
/// lowering — but only one of them carries the notice, and only the NAME distinguishes them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamContextSetOptionSpelling {
    /// `stream_context_set_option()`, whose two-argument form php deprecates.
    Singular,
    /// `stream_context_set_options()`, the replacement php recommends and never deprecates.
    Plural,
}

impl StreamContextSetOptionSpelling {
    /// Returns the php function name, which every diagnostic from this lowering must carry.
    fn name(self) -> &'static str {
        match self {
            Self::Singular => "stream_context_set_option",
            Self::Plural => "stream_context_set_options",
        }
    }
}

/// Lowers `stream_context_set_option(context, options)` and the four-argument form.
///
/// `spelling` is the name the CALLER wrote. php has two: `stream_context_set_option()`, whose
/// two-argument form is deprecated, and `stream_context_set_options()`, which php 8.3 added as the
/// replacement and which is NOT deprecated. They share this lowering because they do the same
/// work, but the arity alone cannot tell them apart — both are two-argument calls — so the notice
/// followed the plural spelling too, and every use of the recommended name told the caller to use
/// the recommended name.
pub(crate) fn lower_stream_context_set_option(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    spelling: StreamContextSetOptionSpelling,
) -> Result<()> {
    ensure_arg_count_between(inst, spelling.name(), 2, 4)?;
    match inst.operands.len() {
        2 => {
            let context = expect_operand(inst, 0)?;
            let options = expect_operand(inst, 1)?;
            if spelling == StreamContextSetOptionSpelling::Singular {
                emit_stream_context_set_option_two_arg_deprecation(ctx);
            }
            // php prints the deprecation from the ARITY and only then judges the shape. The guard
            // exists because the merge below walks its argument as a HASH: a boxed scalar was
            // dereferenced as a container and the process died with SIGBUS, where php raises.
            //
            // The two spellings raise different things — the singular declares `array|string`, so
            // a scalar becomes a wrapper NAME and the complaint moves to the missing
            // `$option_name` — which is what the style carries.
            let style = match spelling {
                StreamContextSetOptionSpelling::Singular => {
                    StreamContextOptionsRefusal::ArrayOrString
                }
                StreamContextSetOptionSpelling::Plural => StreamContextOptionsRefusal::ArrayOnly(
                    StreamContextOptionsParam::SET_OPTIONS,
                ),
            };
            // Scratch first: the guard MERGES what survives, and it must land in this context's
            // scratch. php's own order is unaffected — the setup below is invisible to it.
            clear_stream_context_options(ctx);
            restore_stream_context_from_handle(ctx, context)?;
            retain_stream_context_options_scratch(ctx);
            let outcome = emit_two_argument_options_guard(ctx, options, style)?;
            if matches!(outcome, StreamContextTwoArgOptions::Refused) {
                return store_if_result(ctx, inst);
            }
            update_stream_context_state_from_handle(ctx, context)?;
            emit_bool_result(ctx, true);
        }
        3 => lower_stream_context_set_option_3(ctx, inst)?,
        4 => {
            let wrapper = expect_operand(inst, 1)?;
            // php refuses an array wrapper here outright, so the refusal replaces the store —
            // this used to be a compile-time "unsupported EIR backend feature" instead.
            if stream_context_wrapper_is_array(&ctx.raw_value_php_type(wrapper)?) {
                super::super::exceptions::emit_value_error(
                    ctx,
                    STREAM_CONTEXT_SET_OPTION_VALUE_FORBIDDEN,
                );
                return store_if_result(ctx, inst);
            }
            // A string wrapper still needs a real option name: php refuses an explicit null
            // `$option_name` even when the fourth argument IS present. MEASURED — the wording
            // is the same one the three-argument string form raises.
            let option_name = expect_operand(inst, 2)?;
            if !matches!(ctx.raw_value_php_type(option_name)?, PhpType::Str) {
                let refuse = ctx.next_label("sctx_set_option_4_null_name");
                let named = ctx.next_label("sctx_set_option_4_named");
                emit_branch_on_stream_context_option_name_null(ctx, option_name, &refuse)?;
                abi::emit_jump(ctx.emitter, &named);
                ctx.emitter.label(&refuse);
                super::super::exceptions::emit_value_error(
                    ctx,
                    STREAM_CONTEXT_SET_OPTION_NAME_CANNOT_BE_NULL,
                );
                ctx.emitter.label(&named);
            }
            let context = expect_operand(inst, 0)?;
            clear_stream_context_options(ctx);
            restore_stream_context_from_handle(ctx, context)?;
            retain_stream_context_options_scratch(ctx);
            lower_stream_context_set_option_4(ctx, inst)?;
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            update_stream_context_state_from_handle(ctx, context)?;
            abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        }
        _ => emit_bool_result(ctx, true),
    }
    store_if_result(ctx, inst)
}

/// Lowers the three-argument `stream_context_set_option()` form, which php mostly REFUSES.
///
/// MEASURED on `php -n` 8.5.6 — three of the four shapes are a `ValueError`, and the fourth is
/// the two-argument merge spelled with an explicit `null`:
///
/// ```text
/// stream_context_set_option($c, ['http' => [...]], null)  bool(true), and no deprecation
/// stream_context_set_option($c, ['http' => [...]], 'x')   ValueError: Argument #3 ($option_name) must be null when argument #2 ($wrapper_or_options) is an array
/// stream_context_set_option($c, 'http', 'header')         ValueError: Argument #4 ($value) must be provided when argument #2 ($wrapper_or_options) is a string
/// stream_context_set_option($c, 'http', null)             ValueError: Argument #3 ($option_name) cannot be null when argument #2 ($wrapper_or_options) is a string
/// ```
///
/// This used to answer a silent `bool(true)` for all four and store nothing, so a caller who
/// forgot the value read the refusal as a successful write.
///
/// The wrapper's DECLARED type picks the family, and a wrapper that is neither — a `Mixed`
/// local — is resolved by the one thing that does not depend on it: a non-null `$option_name`
/// is a ValueError for BOTH families, so only the wording is a guess there, and it takes the
/// string wording. A null `$option_name` behind a `Mixed` wrapper stays on the old permissive
/// path rather than refusing what may well be the legal array shape.
fn lower_stream_context_set_option_3(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let wrapper = expect_operand(inst, 1)?;
    let option_name = expect_operand(inst, 2)?;
    let wrapper_ty = ctx.raw_value_php_type(wrapper)?;
    if stream_context_wrapper_is_array(&wrapper_ty) || !matches!(wrapper_ty, PhpType::Str) {
        // An array wrapper only survives with an explicit null `$option_name`, and then it is
        // the two-argument merge — WITHOUT the deprecation, which counts arguments.
        let merge = ctx.next_label("sctx_set_option_3_merge");
        emit_branch_on_stream_context_option_name_null(ctx, option_name, &merge)?;
        super::super::exceptions::emit_value_error(
            ctx,
            if stream_context_wrapper_is_array(&wrapper_ty) {
                STREAM_CONTEXT_SET_OPTION_NAME_MUST_BE_NULL
            } else {
                STREAM_CONTEXT_SET_OPTION_VALUE_REQUIRED
            },
        );
        ctx.emitter.label(&merge);
        let context = expect_operand(inst, 0)?;
        let options = expect_operand(inst, 1)?;
        clear_stream_context_options(ctx);
        restore_stream_context_from_handle(ctx, context)?;
        retain_stream_context_options_scratch(ctx);
        merge_stream_context_options_into_scratch(ctx, options)?;
        update_stream_context_state_from_handle(ctx, context)?;
        emit_bool_result(ctx, true);
        return Ok(());
    }
    let null_name = ctx.next_label("sctx_set_option_3_null_name");
    emit_branch_on_stream_context_option_name_null(ctx, option_name, &null_name)?;
    super::super::exceptions::emit_value_error(ctx, STREAM_CONTEXT_SET_OPTION_VALUE_REQUIRED);
    ctx.emitter.label(&null_name);
    super::super::exceptions::emit_value_error(ctx, STREAM_CONTEXT_SET_OPTION_NAME_CANNOT_BE_NULL);
    Ok(())
}

/// php-src's `ValueError` when a STRING wrapper is paired with a null `$option_name`.
pub(super) const STREAM_CONTEXT_SET_OPTION_NAME_CANNOT_BE_NULL: &str =
    "stream_context_set_option(): Argument #3 ($option_name) cannot be null when argument #2 \
     ($wrapper_or_options) is a string";

/// Branches to `null_label` when the loaded `$option_name` operand is PHP null.
///
/// A declared-`Str` operand can never be null, so the branch is resolved at emit time there
/// rather than testing a register that cannot hold the sentinel.
fn emit_branch_on_stream_context_option_name_null(
    ctx: &mut FunctionContext<'_>,
    option_name: ValueId,
    null_label: &str,
) -> Result<()> {
    let ty = ctx.raw_value_php_type(option_name)?;
    if matches!(ty, PhpType::Str) {
        return Ok(());
    }
    if matches!(ty, PhpType::Void | PhpType::Never) {
        abi::emit_jump(ctx.emitter, null_label);
        return Ok(());
    }
    ctx.load_value_to_result(option_name)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let scratch = match ctx.emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    };
    abi::emit_load_int_immediate(ctx.emitter, scratch, NULL_SENTINEL);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", result_reg, scratch));        // is the option name php null?
            ctx.emitter.instruction(&format!("b.eq {}", null_label));           // a null name selects php's other wording
            ctx.emitter.instruction(&format!("cbz {}, {}", result_reg, null_label)); // an unboxed null pointer is the same absence
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {}, {}", result_reg, scratch));        // is the option name php null?
            ctx.emitter.instruction(&format!("je {}", null_label));             // a null name selects php's other wording
            ctx.emitter
                .instruction(&format!("test {}, {}", result_reg, result_reg));    // an unboxed null pointer is the same absence
            ctx.emitter.instruction(&format!("jz {}", null_label));             // branch to {}
        }
    }
    Ok(())
}

/// Emits php 8.3+'s `E_DEPRECATED` notice for the two-argument form.
fn emit_stream_context_set_option_two_arg_deprecation(ctx: &mut FunctionContext<'_>) {
    if crate::codegen::compile_php_version() < crate::php_version::PhpVersion::Php83 {
        return;
    }
    let (label, len) = ctx
        .data
        .add_string(STREAM_CONTEXT_SET_OPTION_TWO_ARG_DEPRECATION.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rdi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", len as i64);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");                       // stderr, and `@` suppresses it
}

/// Lowers `stream_context_set_params(context, params)` onto the addressed ContextState.
pub(crate) fn lower_stream_context_set_params(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_context_set_params", 2)?;
    let context = expect_operand(inst, 0)?;
    let params = expect_operand(inst, 1)?;
    apply_stream_context_notification_param(ctx, context, params)?;
    clear_stream_context_options(ctx);
    restore_stream_context_from_handle(ctx, context)?;
    retain_stream_context_options_scratch(ctx);
    merge_stream_context_params_options_into_scratch(ctx, params, instruction_location(ctx, inst))?;
    update_stream_context_state_from_handle(ctx, context)?;
    emit_bool_result(ctx, true);
    store_if_result(ctx, inst)
}

/// Transfers the retained notifier scratch into the loaded ContextState.
///
/// The notifier is acquired before lookup by `capture_stream_notification_callback`.
/// A valid state takes that owner and releases its previous descriptor; an invalid
/// handle releases the staged descriptor instead of leaking it or contaminating a
/// later context operation.
pub(super) fn emit_transfer_stream_notification_to_loaded_state(ctx: &mut FunctionContext<'_>) {
    let invalid_label = ctx.next_label("sctx_notifier_invalid");
    let release_old_label = ctx.next_label("sctx_notifier_release_old");
    let done_label = ctx.next_label("sctx_notifier_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x10, x0");                             // preserve the resolved ContextState while detaching notifier scratch
            abi::emit_symbol_address(ctx.emitter, "x9", "_stream_notification_callback");
            ctx.emitter.instruction("ldr x11, [x9]");                           // load the newly retained notification descriptor
            ctx.emitter.instruction("str xzr, [x9]");                           // detach scratch ownership before any descriptor release
            ctx.emitter.instruction(&format!("cbz x10, {}", invalid_label));    // invalid handles must release the detached descriptor
            ctx.emitter.instruction(&format!(
                "ldr x0, [x10, #{}]",
                CONTEXT_NOTIFIER_OFFSET
            ));                                                                 // load the descriptor previously owned by this context
            ctx.emitter.instruction(&format!(
                "str x11, [x10, #{}]",
                CONTEXT_NOTIFIER_OFFSET
            ));                                                                 // publish the replacement on the targeted ContextState
            ctx.emitter.instruction(&format!("b {}", release_old_label));       // release the previous state owner when present
            ctx.emitter.label(&invalid_label);
            ctx.emitter.instruction("mov x0, x11");                             // invalid state cleanup releases the staged descriptor
            ctx.emitter.label(&release_old_label);
            ctx.emitter.instruction(&format!("cbz x0, {}", done_label));        // absent descriptors require no cleanup
            callable_descriptor::emit_release_current_descriptor(ctx.emitter);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, rax");                            // preserve the resolved ContextState while detaching notifier scratch
            abi::emit_symbol_address(ctx.emitter, "r9", "_stream_notification_callback");
            ctx.emitter.instruction("mov r11, QWORD PTR [r9]");                 // load the newly retained notification descriptor
            ctx.emitter.instruction("mov QWORD PTR [r9], 0");                   // detach scratch ownership before any descriptor release
            ctx.emitter.instruction("test r10, r10");                           // did the opaque handle resolve to a ContextState?
            ctx.emitter.instruction(&format!("jz {}", invalid_label));          // invalid handles must release the detached descriptor
            ctx.emitter.instruction(&format!(
                "mov rax, QWORD PTR [r10 + {}]",
                CONTEXT_NOTIFIER_OFFSET
            ));                                                                 // load the descriptor previously owned by this context
            ctx.emitter.instruction(&format!(
                "mov QWORD PTR [r10 + {}], r11",
                CONTEXT_NOTIFIER_OFFSET
            ));                                                                 // publish the replacement on the targeted ContextState
            ctx.emitter.instruction(&format!("jmp {}", release_old_label));     // release the previous state owner when present
            ctx.emitter.label(&invalid_label);
            ctx.emitter.instruction("mov rax, r11");                            // invalid state cleanup releases the staged descriptor
            ctx.emitter.label(&release_old_label);
            ctx.emitter.instruction("test rax, rax");                           // is there a descriptor owner to release?
            ctx.emitter.instruction(&format!("jz {}", done_label));             // absent descriptors require no cleanup
            callable_descriptor::emit_release_current_descriptor(ctx.emitter);
        }
    }
    ctx.emitter.label(&done_label);
}

/// Branches to `absent_label` unless the result register holds an ASSOCIATIVE array.
///
/// `stream_context_create([], [])` hands an EMPTY array, and an empty array literal is INDEXED,
/// not a hash. `__rt_hash_get` reads its receiver as a hash table — 64-byte header, 64-byte
/// entries — so over a 16-byte-element indexed array the key pointer it hands `__rt_str_eq` is
/// whatever the neighbouring allocation left behind. On a fresh heap that is zeros and the lookup
/// merely misses; after three contexts have been built it is a live address and the program
/// SEGFAULTS. Exactly the defect the OPTIONS argument had, on the PARAMS argument, and the reason
/// it hid so long is that the cheap probe (`stream_context_create([], [])` on its own) is green.
///
/// `__rt_heap_kind` answers 0 for null, for a pointer outside the managed heap and for a freed or
/// foreign block, and masks the copy-on-write bit, so it is safe on any value at all. 3 is the
/// associative-array tag; an indexed array is 2.
pub(super) fn emit_skip_unless_assoc_array(ctx: &mut FunctionContext<'_>, absent_label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("str x0, [sp, #-16]!");                     // the receiver outlives the probe
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp x0, #3");                              // 3 = associative array; an indexed one has no string keys
            ctx.emitter.instruction("ldr x0, [sp], #16");                       // LDR leaves the flags alone
            ctx.emitter.instruction(&format!("b.ne {}", absent_label));         // branch to {}
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("push rax");                                // the receiver outlives the probe
            ctx.emitter.instruction("push rax");                                // keep rsp 16-byte aligned for the call
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("add rsp, 8");                              // drop the alignment copy
            ctx.emitter.instruction("cmp rax, 3");                              // 3 = associative array
            ctx.emitter.instruction("pop rax");                                 // POP leaves the flags alone
            ctx.emitter.instruction(&format!("jne {}", absent_label));          // branch to {}
        }
    }
}

/// Captures a runtime `notification` callable from stream context params.
pub(super) fn capture_stream_notification_callback(
    ctx: &mut FunctionContext<'_>,
    params: ValueId,
) -> Result<()> {
    let done = ctx.next_label("sctx_notification_absent");
    load_stream_notification_param_descriptor(
        ctx,
        params,
        &done,
        "stream_context_create(): Argument #1 ($options) must be an array with valid callbacks as values, ",
    )?;
    callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
    store_current_result_as_stream_notification_callback(ctx);
    ctx.emitter.label(&done);
    Ok(())
}

/// Applies a present runtime notification param only to the addressed context.
pub(super) fn apply_stream_context_notification_param(
    ctx: &mut FunctionContext<'_>,
    context: ValueId,
    params: ValueId,
) -> Result<()> {
    let done = ctx.next_label("sctx_notification_unchanged");
    load_stream_notification_param_descriptor(
        ctx,
        params,
        &done,
        "stream_context_set_params(): Argument #1 ($context) must be an array with valid callbacks as values, ",
    )?;
    callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
    store_current_result_as_stream_notification_callback(ctx);
    load_context_state_to_result(ctx, context, "stream_context_set_params")?;
    emit_transfer_stream_notification_to_loaded_state(ctx);
    ctx.emitter.label(&done);
    Ok(())
}

/// Loads a present callable notification descriptor from a runtime params hash.
///
/// Both direct callable entries and callable values boxed behind Mixed storage
/// are accepted. Missing or non-callable entries branch to `absent_label`
/// without modifying the current context notifier.
///
/// `refusal_prefix` opens the `TypeError` for a value that is not callable at all. php always
/// names argument #1, whichever builtin parsed the params, so `stream_context_create()` names
/// `$options` and `stream_context_set_params()` names `$context`.
pub(super) fn load_stream_notification_param_descriptor(
    ctx: &mut FunctionContext<'_>,
    params: ValueId,
    absent_label: &str,
    refusal_prefix: &str,
) -> Result<()> {
    let direct = ctx.next_label("sctx_notification_direct");
    let normalized = ctx.next_label("sctx_notification_normalized");
    let boxed = ctx.next_label("sctx_notification_boxed");
    let judge = ctx.next_label("sctx_notification_judge");
    let (key, key_len) = ctx.data.add_string(b"notification");
    ctx.load_value_to_result(params)?;
    emit_skip_unless_assoc_array(ctx, absent_label);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &key);
            abi::emit_load_int_immediate(ctx.emitter, "x2", key_len as i64);
            abi::emit_call_label(ctx.emitter, "__rt_hash_get");
            ctx.emitter.instruction(&format!("cbz x0, {}", absent_label));      // an absent notification key preserves the current notifier
            ctx.emitter.instruction("cmp x3, #10");                             // is the entry a direct callable descriptor?
            ctx.emitter.instruction(&format!("b.eq {}", direct));               // direct callables already expose their descriptor in x1
            ctx.emitter.instruction("cmp x3, #7");                              // is the entry boxed behind Mixed storage?
            ctx.emitter.instruction(&format!("b.eq {}", boxed));                // unbox it before judging it
            ctx.emitter.instruction("mov x0, x3");                              // the entry's own tag, for the validation below
            ctx.emitter.instruction(&format!("b {}", judge));                   // branch to {}
            ctx.emitter.label(&boxed);
            ctx.emitter.instruction("mov x0, x1");                              // pass the boxed parameter value to Mixed unboxing
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            ctx.emitter.instruction("cmp x0, #10");                             // did the Mixed cell contain a callable descriptor?
            ctx.emitter.instruction(&format!("b.ne {}", judge));                // anything else is judged php's way
            ctx.emitter.instruction("mov x0, x1");                              // move the unboxed descriptor into the canonical result register
            ctx.emitter.instruction(&format!("b {}", normalized));              // join direct and boxed callable paths
            ctx.emitter.label(&direct);
            ctx.emitter.instruction("mov x0, x1");                              // move the direct descriptor into the canonical result register
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the runtime params hash to lookup
            abi::emit_symbol_address(ctx.emitter, "rsi", &key);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", key_len as i64);
            abi::emit_call_label(ctx.emitter, "__rt_hash_get");
            ctx.emitter.instruction("test rax, rax");                           // was a notification key present?
            ctx.emitter.instruction(&format!("jz {}", absent_label));           // an absent key preserves the current notifier
            ctx.emitter.instruction("cmp rcx, 10");                             // is the entry a direct callable descriptor?
            ctx.emitter.instruction(&format!("je {}", direct));                 // direct callables already expose their descriptor in rdi
            ctx.emitter.instruction("cmp rcx, 7");                              // is the entry boxed behind Mixed storage?
            ctx.emitter.instruction(&format!("je {}", boxed));                  // unbox it before judging it
            ctx.emitter.instruction("mov rax, rcx");                            // the entry's own tag, for the validation below
            ctx.emitter.instruction(&format!("jmp {}", judge));                 // branch to {}
            ctx.emitter.label(&boxed);
            ctx.emitter.instruction("mov rax, rdi");                            // pass the boxed parameter value to Mixed unboxing
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            ctx.emitter.instruction("cmp rax, 10");                             // did the Mixed cell contain a callable descriptor?
            ctx.emitter.instruction(&format!("jne {}", judge));                 // anything else is judged php's way
            ctx.emitter.instruction("mov rax, rdi");                            // move the unboxed descriptor into the canonical result register
            ctx.emitter.instruction(&format!("jmp {}", normalized));            // join direct and boxed callable paths
            ctx.emitter.label(&direct);
            ctx.emitter.instruction("mov rax, rdi");                            // move the direct descriptor into the canonical result register
        }
    }
    let after_judge = ctx.next_label("sctx_notification_judged");
    abi::emit_jump(ctx.emitter, &after_judge);
    ctx.emitter.label(&judge);
    emit_judge_notification_callback(ctx, absent_label, refusal_prefix);
    ctx.emitter.label(&after_judge);
    ctx.emitter.label(&normalized);
    Ok(())
}

/// Throws php's `TypeError` for a `notification` param that is not callable at all.
///
/// Entered with the value's runtime tag in the result register and its payload in the unbox
/// payload pair (x1/x2, rdi/rsi). php-src's `parse_context_params()` runs `zend_is_callable_ex()`
/// and reports its reason after `must be an array with valid callbacks as values, `: a
/// non-array non-string says `no array or string given`, and an array says what is wrong with its
/// shape. A value that IS callable without being a descriptor — an invokable object,
/// `[$object, "method"]` — is accepted and, as before, not installed: it branches to `accepted`.
/// So is every string; see the string arm for why.
fn emit_judge_notification_callback(ctx: &mut FunctionContext<'_>, accepted: &str, prefix: &str) {
    let string = ctx.next_label("sctx_notify_string");
    let indexed = ctx.next_label("sctx_notify_indexed");
    let assoc = ctx.next_label("sctx_notify_assoc");
    let object = ctx.next_label("sctx_notify_object");
    let not_array_or_string = ctx.next_label("sctx_notify_neither");
    let wrong_count = ctx.next_label("sctx_notify_wrong_count");
    let bad_first = ctx.next_label("sctx_notify_bad_first");
    let array_shape = ctx.next_label("sctx_notify_array_shape");
    let (tag, lo, hi, arg0) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x0", "x1", "x2", "x0"),
        Arch::X86_64 => ("rax", "rdi", "rsi", "rdi"),
    };
    for (value_tag, label) in [(1, &string), (4, &indexed), (5, &assoc), (6, &object)] {
        emit_branch_if_reg_equals(ctx, tag, value_tag, label);
    }
    abi::emit_jump(ctx.emitter, &not_array_or_string);

    // -- a string is accepted whatever it names --
    // php refuses a name no function answers to (`function "nope" not found or invalid function
    // name`), but here a user function that nothing CALLS is eliminated before code generation,
    // so the run-time table cannot tell it from a missing one: `["notification" => "my_notify"]`
    // would throw for a program php runs. A string is accepted, as it always was, and not
    // installed — string notifiers are not dispatched yet.
    ctx.emitter.label(&string);
    abi::emit_jump(ctx.emitter, accepted);

    // -- arrays: callable shapes pass; the reason for the rest depends on the member count --
    for (label, helper) in [(&indexed, "__rt_is_callable_array"), (&assoc, "__rt_is_callable_assoc")] {
        ctx.emitter.label(label);
        abi::emit_push_reg_pair(ctx.emitter, lo, hi);
        if arg0 != lo {
            ctx.emitter.instruction(&format!("mov {arg0}, {lo}"));              // the array
        }
        abi::emit_call_label(ctx.emitter, helper);
        abi::emit_pop_reg_pair(ctx.emitter, lo, hi);
        let not_callable = ctx.next_label("sctx_notify_array_not_callable");
        abi::emit_branch_if_int_result_zero(ctx.emitter, &not_callable);
        abi::emit_jump(ctx.emitter, accepted);
        ctx.emitter.label(&not_callable);
        abi::emit_jump(ctx.emitter, &array_shape);
    }
    ctx.emitter.label(&array_shape);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr x9, [{lo}]"));                // the member count from the header
            ctx.emitter.instruction("cmp x9, #2");                              // compare against the expected value
            ctx.emitter.instruction(&format!("b.ne {wrong_count}"));            // branch to {wrong_count}
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp QWORD PTR [{lo}], 2"));       // the member count from the header
            ctx.emitter.instruction(&format!("jne {wrong_count}"));             // branch to {wrong_count}
        }
    }
    abi::emit_jump(ctx.emitter, &bad_first);
    ctx.emitter.label(&wrong_count);
    super::super::super::exceptions::emit_type_error(
        ctx,
        &format!("{prefix}array callback must have exactly two members"),
    );
    ctx.emitter.label(&bad_first);
    super::super::super::exceptions::emit_type_error(
        ctx,
        &format!("{prefix}first array member is not a valid class name or object"),
    );

    // -- an object: invokable passes, anything else is neither an array nor a string --
    ctx.emitter.label(&object);
    if arg0 != lo {
        ctx.emitter.instruction(&format!("mov {arg0}, {lo}"));                  // the object
    }
    abi::emit_call_label(ctx.emitter, "__rt_is_callable_object");
    let not_invokable = ctx.next_label("sctx_notify_not_invokable");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &not_invokable);
    abi::emit_jump(ctx.emitter, accepted);
    ctx.emitter.label(&not_invokable);
    ctx.emitter.label(&not_array_or_string);
    super::super::super::exceptions::emit_type_error(ctx, &format!("{prefix}no array or string given"));
}

/// Branches to `label` when `reg` holds the small immediate `value`.
fn emit_branch_if_reg_equals(ctx: &mut FunctionContext<'_>, reg: &str, value: i64, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {reg}, #{value}"));           // compare against the expected value
            ctx.emitter.instruction(&format!("b.eq {label}"));                  // branch to {label}
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {reg}, {value}"));            // compare against the expected value
            ctx.emitter.instruction(&format!("je {label}"));                    // branch to {label}
        }
    }
}

/// Stores the loaded callable descriptor into `_stream_notification_callback`.
pub(super) fn store_current_result_as_stream_notification_callback(ctx: &mut FunctionContext<'_>) {
    let addr_reg = abi::symbol_scratch_reg(ctx.emitter);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, addr_reg, "_stream_notification_callback");
    abi::emit_store_to_address(ctx.emitter, result_reg, addr_reg, 0);
}

/// Clears `_stream_notification_callback` so later transfers do not fire stale callbacks.
pub(super) fn clear_stream_notification_callback(ctx: &mut FunctionContext<'_>) {
    let addr_reg = abi::symbol_scratch_reg(ctx.emitter);
    let zero_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, addr_reg, "_stream_notification_callback");
    abi::emit_load_int_immediate(ctx.emitter, zero_reg, 0);
    abi::emit_store_to_address(ctx.emitter, zero_reg, addr_reg, 0);
}

/// Lowers `stream_context_get_options(context)`.
pub(crate) fn lower_stream_context_get_options(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_context_get_options", 1)?;
    let context = expect_operand(inst, 0)?;
    let empty_label = ctx.next_label("scgo_empty");
    let done_label = ctx.next_label("scgo_done");
    load_context_state_to_result(ctx, context, "stream_context_get_options")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {}", empty_label));       // reject an invalid or stale context handle
            ctx.emitter.instruction("ldr x0, [x0]");                            // load ContextState.options
            ctx.emitter.instruction(&format!("cbz x0, {}", empty_label));       // allocate an empty hash when no context options exist
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the empty-hash fallback after retaining options
            ctx.emitter.label(&empty_label);
            ctx.emitter.instruction("mov x0, #1");                              // pass the empty fallback hash capacity
            ctx.emitter.instruction("mov x1, #7");                              // select Mixed values for the fallback hash
            abi::emit_call_label(ctx.emitter, "__rt_hash_new");
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // did the opaque handle resolve to ContextState?
            ctx.emitter.instruction(&format!("jz {}", empty_label));            // reject invalid or stale context handles
            ctx.emitter.instruction("mov rax, QWORD PTR [rax]");                // load ContextState.options
            ctx.emitter.instruction("test rax, rax");                           // test whether a context options pointer exists
            ctx.emitter.instruction(&format!("jz {}", empty_label));            // allocate an empty hash when no context options exist
            ctx.emitter.instruction("mov rdi, rax");                            // pass the options pointer to incref
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the empty-hash fallback after retaining options
            ctx.emitter.label(&empty_label);
            ctx.emitter.instruction("mov edi, 1");                              // pass the empty fallback hash capacity
            ctx.emitter.instruction("mov esi, 7");                              // select Mixed values for the fallback hash
            abi::emit_call_label(ctx.emitter, "__rt_hash_new");
            ctx.emitter.label(&done_label);
        }
    }
    store_if_result(ctx, inst)
}

/// Resolves a context resource operand to its stable `ContextState` pointer.
pub(super) fn load_context_state_to_result(
    ctx: &mut FunctionContext<'_>,
    context: ValueId,
    function_name: &str,
) -> Result<()> {
    load_stream_handle_to_result(ctx, context, function_name)?;
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the opaque context handle to the typed registry lookup
    }
    abi::emit_call_label(ctx.emitter, "__rt_context_state");
    Ok(())
}

/// Lowers `stream_context_get_params(context)` to PHP's reconstructed params map.
///
/// php-src does not retain the caller's params hash. It returns the live
/// notification callable first, when present, followed by an `options` entry
/// that owns a COW-safe reference to the context's current options hash.
pub(crate) fn lower_stream_context_get_params(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_context_get_params", 1)?;
    let context = expect_operand(inst, 0)?;
    let options_label = ctx.next_label("scgp_options");
    let empty_options_label = ctx.next_label("scgp_empty_options");
    let insert_options_label = ctx.next_label("scgp_insert_options");
    let (notification_key, notification_len) = ctx.data.add_string(b"notification");
    let (options_key, options_len) = ctx.data.add_string(b"options");
    load_context_state_to_result(ctx, context, "stream_context_get_params")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #32");                         // reserve stable ContextState and result-hash slots
            ctx.emitter.instruction("str x0, [sp, #0]");                        // preserve the resolved ContextState across hash operations
            ctx.emitter.instruction("mov x0, #4");                              // allocate room for notification and options entries
            ctx.emitter.instruction("mov x1, #7");                              // params maps expose dynamically typed values
            abi::emit_call_label(ctx.emitter, "__rt_hash_new");
            ctx.emitter.instruction("str x0, [sp, #8]");                        // preserve the owned params result hash
            ctx.emitter.instruction("ldr x9, [sp, #0]");                        // reload ContextState before optional notifier lookup
            ctx.emitter.instruction(&format!("cbz x9, {}", options_label));     // invalid contexts expose only the empty options fallback
            ctx.emitter.instruction(&format!(
                "ldr x0, [x9, #{}]",
                CONTEXT_NOTIFIER_OFFSET
            ));                                                                 // load the descriptor owned by this context
            ctx.emitter.instruction(&format!("cbz x0, {}", options_label));     // omit notification when no user callback is installed
            callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
            ctx.emitter.instruction("mov x3, x0");                              // transfer the retained descriptor into the params hash
            ctx.emitter.instruction("mov x4, xzr");                             // callable descriptors use no high payload word
            ctx.emitter.instruction("mov x5, #10");                             // runtime tag 10 identifies callable descriptors
            ctx.emitter.instruction("ldr x0, [sp, #8]");                        // reload the params result hash for insertion
            abi::emit_symbol_address(ctx.emitter, "x1", &notification_key);
            ctx.emitter.instruction(&format!("mov x2, #{}", notification_len)); // pass the notification key byte length
            abi::emit_call_label(ctx.emitter, "__rt_hash_set");
            ctx.emitter.instruction("str x0, [sp, #8]");                        // retain a possibly relocated result hash
            ctx.emitter.label(&options_label);
            ctx.emitter.instruction("ldr x9, [sp, #0]");                        // reload ContextState before options lookup
            ctx.emitter.instruction(&format!("cbz x9, {}", empty_options_label)); // invalid contexts receive an empty options hash
            ctx.emitter.instruction(&format!(
                "ldr x0, [x9, #{}]",
                CONTEXT_OPTIONS_OFFSET
            ));                                                                 // load this context's owned options hash
            ctx.emitter.instruction(&format!("cbz x0, {}", empty_options_label)); // contexts without options receive a fresh empty hash
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            ctx.emitter.instruction(&format!("b {}", insert_options_label));    // insert the retained live options snapshot
            ctx.emitter.label(&empty_options_label);
            ctx.emitter.instruction("mov x0, #1");                              // allocate the mandatory empty options entry
            ctx.emitter.instruction("mov x1, #7");                              // empty options hashes hold dynamically typed values
            abi::emit_call_label(ctx.emitter, "__rt_hash_new");
            ctx.emitter.label(&insert_options_label);
            ctx.emitter.instruction("mov x3, x0");                              // transfer the owned options hash into the params result
            ctx.emitter.instruction("mov x4, xzr");                             // associative arrays use no high payload word
            ctx.emitter.instruction("mov x5, #5");                              // runtime tag 5 identifies associative arrays
            ctx.emitter.instruction("ldr x0, [sp, #8]");                        // reload the params result hash for its final insertion
            abi::emit_symbol_address(ctx.emitter, "x1", &options_key);
            ctx.emitter.instruction(&format!("mov x2, #{}", options_len));      // pass the options key byte length
            abi::emit_call_label(ctx.emitter, "__rt_hash_set");
            ctx.emitter.instruction("add sp, sp, #32");                         // release params construction scratch
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 32");                             // reserve stable ContextState and result-hash slots
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // preserve the resolved ContextState across hash operations
            ctx.emitter.instruction("mov edi, 4");                              // allocate room for notification and options entries
            ctx.emitter.instruction("mov esi, 7");                              // params maps expose dynamically typed values
            abi::emit_call_label(ctx.emitter, "__rt_hash_new");
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rax");            // preserve the owned params result hash
            ctx.emitter.instruction("mov r10, QWORD PTR [rsp]");                // reload ContextState before optional notifier lookup
            ctx.emitter.instruction("test r10, r10");                           // did the context handle resolve?
            ctx.emitter.instruction(&format!("jz {}", options_label));          // invalid contexts expose only the empty options fallback
            ctx.emitter.instruction(&format!(
                "mov rax, QWORD PTR [r10 + {}]",
                CONTEXT_NOTIFIER_OFFSET
            ));                                                                 // load the descriptor owned by this context
            ctx.emitter.instruction("test rax, rax");                           // is a user notification callback installed?
            ctx.emitter.instruction(&format!("jz {}", options_label));          // omit notification when no callback exists
            callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
            ctx.emitter.instruction("mov rcx, rax");                            // transfer the retained descriptor into the params hash
            ctx.emitter.instruction("xor r8, r8");                              // callable descriptors use no high payload word
            ctx.emitter.instruction("mov r9, 10");                              // runtime tag 10 identifies callable descriptors
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 8]");            // reload the params result hash for insertion
            abi::emit_symbol_address(ctx.emitter, "rsi", &notification_key);
            ctx.emitter.instruction(&format!("mov rdx, {}", notification_len)); // pass the notification key byte length
            abi::emit_call_label(ctx.emitter, "__rt_hash_set");
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rax");            // retain a possibly relocated result hash
            ctx.emitter.label(&options_label);
            ctx.emitter.instruction("mov r10, QWORD PTR [rsp]");                // reload ContextState before options lookup
            ctx.emitter.instruction("test r10, r10");                           // did the context handle resolve?
            ctx.emitter.instruction(&format!("jz {}", empty_options_label));    // invalid contexts receive an empty options hash
            ctx.emitter.instruction(&format!(
                "mov rax, QWORD PTR [r10 + {}]",
                CONTEXT_OPTIONS_OFFSET
            ));                                                                 // load this context's owned options hash
            ctx.emitter.instruction("test rax, rax");                           // does this context have any options?
            ctx.emitter.instruction(&format!("jz {}", empty_options_label));    // contexts without options receive a fresh empty hash
            ctx.emitter.instruction("mov rdi, rax");                            // pass the live options hash to the retain helper
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            ctx.emitter.instruction(&format!("jmp {}", insert_options_label));  // insert the retained live options snapshot
            ctx.emitter.label(&empty_options_label);
            ctx.emitter.instruction("mov edi, 1");                              // allocate the mandatory empty options entry
            ctx.emitter.instruction("mov esi, 7");                              // empty options hashes hold dynamically typed values
            abi::emit_call_label(ctx.emitter, "__rt_hash_new");
            ctx.emitter.label(&insert_options_label);
            ctx.emitter.instruction("mov rcx, rax");                            // transfer the owned options hash into the params result
            ctx.emitter.instruction("xor r8, r8");                              // associative arrays use no high payload word
            ctx.emitter.instruction("mov r9, 5");                               // runtime tag 5 identifies associative arrays
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp + 8]");            // reload the params result hash for its final insertion
            abi::emit_symbol_address(ctx.emitter, "rsi", &options_key);
            ctx.emitter.instruction(&format!("mov rdx, {}", options_len));      // pass the options key byte length
            abi::emit_call_label(ctx.emitter, "__rt_hash_set");
            ctx.emitter.instruction("add rsp, 32");                             // release params construction scratch
        }
    }
    store_if_result(ctx, inst)
}

/// php-src's verbatim `ValueError` wording for a `stream_get_contents()` `$length` below `-1`.
const STREAM_GET_CONTENTS_NEGATIVE_LENGTH_MESSAGE: &str =
    "stream_get_contents(): Argument #2 ($length) must be greater than or equal to -1";

/// Asks a userspace wrapper for `stream_stat()` before reading it to EOF, as php does.
///
/// php sizes its buffer from the stream's stat, and a wrapper SEES that call. MEASURED on
/// `php -n` 8.5.6 against a wrapper that traces itself: `stream_get_contents($h)` calls
/// `stream_stat` once and then reads, while `stream_get_contents($h, 4)` — a bounded read — does
/// not stat at all. A wrapper WITHOUT the hook is told which caller noticed:
/// `Warning: stream_get_contents(): NoStat::stream_stat is not implemented!`, and the read still
/// answers the full contents.
///
/// The size itself changes nothing here — measured across stat answers of `[]`, `size` 0, 3 and
/// 1000000 and a flat `false`, php reads the whole stream every time. elephc reads in chunks and
/// does not need it, but the CALL is part of the protocol the wrapper is written against, which is
/// the same reason `file_get_contents()` makes it.
///
/// Expects the opaque stream handle in the result register and leaves it there.
fn emit_stream_get_contents_wrapper_stat(ctx: &mut FunctionContext<'_>) {
    let done = ctx.next_label("sgc_wrapper_stat_done");
    let head_len = crate::codegen_support::runtime::data::
        WRAPPER_MISSING_HOOK_HEAD_STREAM_GET_CONTENTS.len();
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg(ctx.emitter, "x0");                              // the handle outlives the stat
            abi::emit_call_label(ctx.emitter, "__rt_stream_fd");                // the descriptor behind the handle
            ctx.emitter.instruction("mov x9, #0x40000000");                     // USER_WRAPPER_FD_BASE
            ctx.emitter.instruction("cmp x0, x9");                              // compare against the expected value
            ctx.emitter.instruction(&format!("b.lt {}", done));                 // a plain file has no wrapper to ask
            abi::emit_symbol_address(ctx.emitter, "x1", "_uwmh_head_sgc");      // php names the CALLER, not fstat()
            ctx.emitter.instruction(&format!("mov x2, #{head_len}"));           // move the value
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_fstat");       // stream_stat($this)
            abi::emit_call_label(ctx.emitter, "__rt_decref_any");               // the answer may be a TAGGED value, not a cell
            ctx.emitter.label(&done);
            abi::emit_pop_reg(ctx.emitter, "x0");                               // the handle again, for the read
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, "rax");                             // the handle outlives the stat
            ctx.emitter.instruction("mov rdi, rax");                            // this helper takes its handle in RDI
            abi::emit_call_label(ctx.emitter, "__rt_stream_fd");                // the descriptor behind the handle
            ctx.emitter.instruction("mov r9, 0x40000000");                      // USER_WRAPPER_FD_BASE
            ctx.emitter.instruction("cmp rax, r9");                             // compare against the expected value
            ctx.emitter.instruction(&format!("jl {}", done));                   // a plain file has no wrapper to ask
            ctx.emitter.instruction("mov rdi, rax");                            // and so does this one: the DESCRIPTOR in RDI
            abi::emit_symbol_address(ctx.emitter, "rsi", "_uwmh_head_sgc");     // php names the CALLER, not fstat()
            ctx.emitter.instruction(&format!("mov edx, {head_len}"));           // move the value
            abi::emit_call_label(ctx.emitter, "__rt_user_wrapper_fstat");       // stream_stat($this)
            abi::emit_call_label(ctx.emitter, "__rt_decref_any");               // the answer may be a TAGGED value, not a cell
            ctx.emitter.label(&done);
            abi::emit_pop_reg(ctx.emitter, "rax");                              // the handle again, for the read
        }
    }
}

/// Lowers `stream_get_contents(stream, length?, offset?)` to `string|false`.
pub(crate) fn lower_stream_get_contents(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_get_contents", 1, 3)?;
    let stream = expect_operand(inst, 0)?;
    load_stream_handle_to_result(ctx, stream, "stream_get_contents")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the opaque stream handle to state-owned chunk lookup
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_chunk_size");
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    load_open_stream_handle_to_result(ctx, stream, "stream_get_contents")?;
    if inst.operands.len() == 1 {
        emit_stream_get_contents_wrapper_stat(ctx);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                abi::emit_pop_reg(ctx.emitter, "x1");
                abi::emit_pop_reg(ctx.emitter, "x0");
            }
            Arch::X86_64 => {
                abi::emit_pop_reg(ctx.emitter, "rsi");
                abi::emit_pop_reg(ctx.emitter, "rax");
            }
        }
        lower_stream_get_contents_read_all(ctx);
        // php advances a userspace wrapper's own position by the bytes it hands back, and
        // `ftell()` reports that count rather than asking the wrapper. See
        // `emit_advance_wrapper_position`.
        super::stream_file_ops::emit_advance_wrapper_position(ctx, stream, "stream_get_contents")?;
        crate::codegen::emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Str);
        return store_if_result(ctx, inst);
    }

    let read_all = ctx.next_label("sgc_read_all");
    let skip_seek = ctx.next_label("sgc_skip_seek");
    let wrap_seek = ctx.next_label("sgc_wrap_seek");
    let seek_failed = ctx.next_label("sgc_seek_failed");
    let done = ctx.next_label("sgc_done");

    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x9");
            abi::emit_pop_reg(ctx.emitter, "x10");
        }
        Arch::X86_64 => {
            abi::emit_pop_reg(ctx.emitter, "r9");
            abi::emit_pop_reg(ctx.emitter, "r10");
        }
    }
    emit_stream_get_contents_frame_enter(ctx);
    emit_stream_get_contents_save_fd(ctx);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("str x9, [sp, #16]");                       // save state-owned chunk size across length and offset evaluation
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], r9");            // save state-owned chunk size across length and offset evaluation
        }
    }
    let length = expect_operand(inst, 1)?;
    load_optional_int_to_result(ctx, length, "stream_get_contents length", NULL_SENTINEL)?;
    // php-src accepts exactly one negative `$length`: `-1`, its documented "read to EOF"
    // sentinel. Anything below that is a catchable ValueError raised BEFORE a byte is read,
    // where this used to silently fall into the read-all path and answer the whole stream.
    // A null `$length` carries NULL_SENTINEL, a large positive, so it clears the bound.
    super::super::exceptions::emit_value_error_unless(
        ctx,
        super::super::exceptions::ValueGuard::SignedAtLeast(
            abi::int_result_reg(ctx.emitter),
            -1,
        ),
        STREAM_GET_CONTENTS_NEGATIVE_LENGTH_MESSAGE,
    );
    emit_stream_get_contents_save_length(ctx);

    if inst.operands.len() == 3 {
        let offset = expect_operand(inst, 2)?;
        require_int(
            ctx.load_value_to_result(offset)?.codegen_repr(),
            "stream_get_contents offset",
        )?;
        lower_stream_get_contents_seek(ctx, &skip_seek, &wrap_seek, &seek_failed);
    }

    lower_stream_get_contents_bounded_or_all(ctx, stream, &read_all, &done)?;
    ctx.emitter.label(&read_all);
    lower_stream_get_contents_reload_fd_and_leave_frame(ctx);
    lower_stream_get_contents_read_all(ctx);
    super::stream_file_ops::emit_advance_wrapper_position(ctx, stream, "stream_get_contents")?;
    crate::codegen::emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Str);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the seek-failure false result after reading successfully
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the seek-failure false result after reading successfully
        }
    }
    ctx.emitter.label(&seek_failed);
    emit_stream_get_contents_frame_leave(ctx);
    emit_bool_result(ctx, false);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}
