//! Purpose:
//! Emits descriptor-based runtime callable invokers for the active EIR backend.
//! Adapts the uniform `(descriptor, boxed argument container) -> boxed Mixed` ABI to typed entries.
//!
//! Called from:
//! - `crate::codegen::lower_inst::emit_runtime_callable_invoker_inline()`.
//!
//! Key details:
//! - The invoker accepts a descriptor, a normalized boxed Mixed argument container and the
//!   invocation-site profile. Weak scope ids retain their legacy values; strict scope is -id-3.
//!   It forwards that frame-owned word as a trailing hidden ABI argument.
//! - Capture values are loaded from the callable descriptor, not caller frame state.
//! - Argument materialization supports indexed arrays, associative arrays, defaults, variadics,
//!   by-reference marker cells, and target-aware ABI calls without depending on `Context`.
//! - Every descriptor invoker binds ONE container contract: the container holds exactly the
//!   arguments PHP supplied, and the hidden argc / collector-count prefixes `crate::func_args`
//!   relies on are synthesized here rather than expected from the caller. Public callers
//!   (`call_user_func*`, first-class callables) and eval-registered native free functions
//!   therefore share one physical layout.
//! - The trampoline preserves the callee-saved registers it scratches (issue #487), including on
//!   the eval exception-boundary escape path, so allocator-parked caller values survive the invoke.
//! - Exception-boundary slots use ABI frame helpers because the expanded save area pushes ARM64
//!   offsets beyond the signed 9-bit `ldur`/`stur` immediate range.
//! - Reference-returning descriptors copy the pointee into an owned Mixed result before retiring
//!   the returned cell lease.
//! - An associative container is VALIDATED before a single argument is staged, by one
//!   walk in container order: a position after a name, a name colliding with a position already
//!   walked, and a name no parameter can accept are all catchable `Error`s, each reported at the
//!   entry that causes it so the message matches PHP's precedence. Validating first is what makes
//!   them catchable: once arguments are on the temporary stack and in the owner slots, there is
//!   no safe point to unwind from. The collision rule re-reads the container prefix instead of
//!   remembering positions in a bitset, so no signature length silently escapes the check.

mod argument_owners;
mod by_reference;
mod defaults;
mod mbstring;
mod owned_value_args;
mod public_args;
mod reference_args;
pub(super) mod reference_return;
mod string_return;
mod scalar_param_args;
mod tagged_args;
mod variadic_tail;

pub(in crate::codegen) use scalar_param_args::InvokerScalarGuards;

pub(crate) use string_return::function_returns_owned_string;
pub(super) use string_return::{compiled_class_method, method_returns_owned_string};

use public_args::InvokerParamShape;

use argument_owners::InvokerArgumentOwners;
pub(in crate::codegen) use defaults::{
    resolve_invoker_defaults, InvokerDefaultValue, InvokerDefaults,
};
use crate::codegen::callable_descriptor;
use crate::codegen::callable_invoker_args::{
    emit_branch_if_mixed_arg_tag, emit_call_user_func_array_invalid_mixed_args_abort,
    INVOKER_ARG_REF_CELL_TAG,
};
use crate::codegen::data_section::DataSection;
use crate::codegen::emit::Emitter;
use crate::codegen::platform::{Arch, Target};
use crate::codegen::{
    abi, emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed,
    emit_box_runtime_payload_as_mixed,
};
use crate::codegen_support::try_handlers::{
    EXCEPTION_GUARD_SLOT_SIZE, TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET, TRY_HANDLER_SLOT_SIZE,
};
use crate::types::{FunctionSig, PhpType};

/// Marks a call_user_func-family invocation whose by-reference parameters receive temporaries.
///
/// PHP's `call_user_func*` helpers pass their arguments by value. When the resolved callable
/// declares a by-reference parameter, the engine emits
/// `Argument #N ($name) must be passed by reference, value given` for each one. The private
/// marker occupies bit 1 of the invocation-profile word; the weak/strict scope is shifted above
/// the low two bits so a cached invoker shared with ordinary dynamic calls can decide at runtime
/// without colliding with the negative scope ids.
pub(super) const CALLABLE_PROFILE_WARN_BY_REF: i64 = 2;

const INVOKER_DESCRIPTOR_OFFSET: usize = 8;
const INVOKER_CONCAT_OFFSET: usize = 16;
/// Spill slot for the boxed argument container across the eval exception-boundary `setjmp`.
const INVOKER_ARG_ARRAY_OFFSET: usize = 24;
/// Invocation profile: weak class id/global -1, or strict -class_id-3/global -2.
const INVOKER_SCOPE_OFFSET: usize = 32;
/// First frame slot of the callee-saved register save area (issue #487).
/// Placed after descriptor/concat/arg-array so the eval boundary path can reuse those slots.
const INVOKER_SAVED_REGS_OFFSET: usize = 40;
/// AArch64 save-area width (8 callee-saved scratch regs × 8 bytes); sizes the shared frame.
const INVOKER_CALLEE_SAVE_BYTES: usize = 8 * 8;
/// Exclusive end of the callee-saved save area (`INVOKER_SAVED_REGS_OFFSET` … end-8).
const INVOKER_SAVED_REGS_END: usize = INVOKER_SAVED_REGS_OFFSET + INVOKER_CALLEE_SAVE_BYTES;
/// Guard records follow the saved registers and own conversions through native exception unwinding.
const INVOKER_ARGUMENT_GUARD: usize = INVOKER_SAVED_REGS_END + EXCEPTION_GUARD_SLOT_SIZE - 8;
const INVOKER_RESULT_GUARD: usize = INVOKER_ARGUMENT_GUARD + EXCEPTION_GUARD_SLOT_SIZE;
/// The frame footer follows both guards with target-required stack alignment.
const INVOKER_FRAME_SIZE: usize = (INVOKER_RESULT_GUARD + 16 + 15) & !15;
const INVOKER_BOUNDARY_FRAME_SIZE: usize = INVOKER_FRAME_SIZE + TRY_HANDLER_SLOT_SIZE + 16;
const INVOKER_BOUNDARY_BASE_OFFSET: usize = INVOKER_BOUNDARY_FRAME_SIZE - 16;

/// Callee-saved registers the invoker body uses as scratch. Must stay in sync with the
/// hard-coded scratch choices in the indexed/assoc/mixed argument loaders and
/// `abi::nested_call_reg` (`x19` / `r12`). The register allocator parks caller values in
/// these registers across `callable_descriptor_invoke`, so the trampoline must preserve
/// them like any compiled function prologue (issue #487).
fn invoker_saved_callee_regs(arch: Arch) -> &'static [&'static str] {
    match arch {
        Arch::AArch64 => &["x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26"],
        Arch::X86_64 => &["r12", "rbx", "r13", "r14", "r15"],
    }
}

/// Stores the caller's callee-saved registers the invoker body is about to scratch.
fn emit_invoker_callee_saved_saves(emitter: &mut Emitter) {
    for (index, reg) in invoker_saved_callee_regs(emitter.target.arch).iter().enumerate() {
        abi::store_at_offset(emitter, reg, INVOKER_SAVED_REGS_OFFSET + index * 8);
    }
}

/// Reloads the caller's callee-saved registers after the invoker body finishes.
///
/// The boxed Mixed result travels in the return registers, which these loads never touch.
fn emit_invoker_callee_saved_restores(emitter: &mut Emitter) {
    for (index, reg) in invoker_saved_callee_regs(emitter.target.arch).iter().enumerate() {
        abi::load_at_offset(emitter, reg, INVOKER_SAVED_REGS_OFFSET + index * 8);
    }
}

/// Runtime invoker metadata emitted beside callable descriptors.
pub(super) struct RuntimeCallableInvoker<'a> {
    pub(super) label: &'a str,
    pub(super) sig: &'a FunctionSig,
    pub(super) captures: &'a [(String, PhpType, bool)],
    pub(super) mbstring_operation: Option<elephc_builtin_contract::RuntimeBuiltinId>,
    pub(super) mbstring_variable_ref_warnings: bool,
    pub(super) owns_string_return: bool,
    pub(super) php_return_status: bool,
    /// Parameter defaults ALREADY resolved against the module, indexed like `sig.params`.
    /// A declared default that could not be folded into a materializable value stays `None`, and
    /// the invoker keeps its fatal diagnostic for that slot rather than inventing a value.
    pub(super) defaults: &'a [Option<InvokerDefaultValue>],
    /// Set for a user callable: boxed arguments bound to its declared non-nullable scalar
    /// parameters are checked like a direct call's (`scalar_param_args`).
    pub(super) scalar_guards: Option<InvokerScalarGuards>,
    /// Set for a builtin: more arguments than a non-variadic signature accepts throw PHP's
    /// `ArgumentCountError` naming the descriptor's function, as internal functions do.
    pub(super) reject_surplus_args: bool,
}

/// Reports whether regular or variadic callable parameters can require runtime normalization.
pub(super) fn needs_callable_argument_normalizer(sig: &FunctionSig) -> bool {
    sig.params.iter().any(|(_, ty)| {
        ty.codegen_repr() == PhpType::Callable
            || matches!(ty, PhpType::Array(element) if **element == PhpType::Callable)
    })
}

/// Minimal state needed by the descriptor invoker emitter.
struct InvokerEmitContext {
    label_prefix: String,
    label_counter: usize,
    mbstring_operation: Option<elephc_builtin_contract::RuntimeBuiltinId>,
    mbstring_variable_ref_warnings: bool,
    argument_owners: InvokerArgumentOwners,
    owns_string_return: bool,
    php_return_status: bool,
    /// Resolved parameter defaults for this body, indexed like `FunctionSig::params`.
    defaults: InvokerDefaults,
    /// The declared literal parameter currently being decoded, before ABI coercion.
    literal_parameter: Option<(usize, String)>,
    /// Module facts for the scalar-parameter checks, when this invoker performs them.
    scalar_guards: Option<InvokerScalarGuards>,
    /// The declared scalar parameter currently being decoded, when it is checked.
    scalar_parameter: Option<scalar_param_args::ScalarParameter>,
    /// Surplus indexed arguments throw `ArgumentCountError` (builtin callees).
    reject_surplus_args: bool,
}

impl InvokerEmitContext {
    /// Creates a fresh label context for one generated invoker body.
    fn new(
        invoker_label: &str,
        argument_owners: InvokerArgumentOwners,
        owns_string_return: bool,
        php_return_status: bool,
        defaults: InvokerDefaults,
        target: Target,
    ) -> Self {
        Self {
            label_prefix: local_label_prefix(invoker_label, target),
            label_counter: 0,
            argument_owners,
            owns_string_return,
            php_return_status,
            defaults,
            mbstring_operation: None,
            mbstring_variable_ref_warnings: false,
            literal_parameter: None,
            scalar_guards: None,
            reject_surplus_args: false,
            scalar_parameter: None,
        }
    }

    /// Returns the resolved default for one parameter index, if it was materializable.
    fn resolved_default(&self, index: usize) -> Option<InvokerDefaultValue> {
        self.defaults.get(index).cloned().flatten()
    }

    /// Selects a declared false/null contract without narrowing inferred parameter defaults,
    /// and the declared scalar parameter a guarded invoker checks.
    fn select_literal_parameter(&mut self, sig: &FunctionSig, index: usize) {
        self.literal_parameter = sig.params.get(index)
            .filter(|(_, ty)| sig.declared_params.get(index).copied().unwrap_or(false)
                && matches!(ty, PhpType::False | PhpType::Void))
            .map(|(name, _)| (index, name.clone()));
        self.scalar_parameter = self
            .scalar_guards
            .is_some()
            .then(|| scalar_param_args::select(sig, index))
            .flatten();
    }

    /// Allocates a deterministic local label for generated branches.
    fn next_label(&mut self, prefix: &str) -> String {
        let id = self.label_counter;
        self.label_counter += 1;
        format!("{}_{}_{}", self.label_prefix, prefix, id)
    }
}

/// Converts an invoker's global assembly label into a platform-local prefix for branch labels.
fn local_label_prefix(label: &str, target: Target) -> String {
    let sanitized: String = label
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    format!("{}{sanitized}", target.platform.local_label_prefix())
}

/// Emits a descriptor invoker wrapper for a runtime-callable signature.
pub(super) fn emit_runtime_callable_invoker(
    emitter: &mut Emitter,
    data: &mut DataSection,
    invoker: &RuntimeCallableInvoker<'_>,
) {
    emit_runtime_callable_invoker_impl(emitter, data, invoker, false);
}

/// Emits a descriptor invoker wrapper that catches native throws for eval callbacks.
pub(crate) fn emit_runtime_callable_invoker_with_exception_boundary(
    emitter: &mut Emitter,
    data: &mut DataSection,
    invoker: &RuntimeCallableInvoker<'_>,
) {
    emit_runtime_callable_invoker_impl(emitter, data, invoker, true);
}

/// Files shared owner callbacks outside invoker bodies that may be renamed or deduplicated.
pub(super) fn prepare_invoker_owner_visitor(
    emitter: &mut Emitter,
    data: &mut DataSection,
    count: usize,
    label: &str,
) -> String {
    let (visitor, fresh) = data.invoker_owner_visitor(count, format!("{label}__gc_argument_owners"));
    if fresh {
        let scope = emitter.begin_out_of_line();
        InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, count)
            .emit_frame_visitor(emitter, &visitor);
        emitter.end_out_of_line(scope);
    }
    visitor
}

/// Bounds every invoker's owners; eval receives a pending throw while native callers rethrow it.
fn emit_runtime_callable_invoker_impl(
    emitter: &mut Emitter,
    data: &mut DataSection,
    invoker: &RuntimeCallableInvoker<'_>,
    catch_native_throws: bool,
) {
    ensure_invoker_ref_cell_value_helper(emitter, data);
    let call_reg = abi::nested_call_reg(emitter);
    let escape_label = format!("{}_eval_escape",local_label_prefix(invoker.label, emitter.target));
    let argument_owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, invoker.sig.params.len());
    let frame_size = argument_owners.frame_size();
    let owner_visitor = prepare_invoker_owner_visitor(
        emitter, data, invoker.sig.params.len(), invoker.label);
    let mut ctx = InvokerEmitContext::new(
        invoker.label,
        argument_owners,
        invoker.owns_string_return,
        invoker.php_return_status,
        invoker.defaults.to_vec(),
        emitter.target,
    );
    ctx.mbstring_operation = invoker.mbstring_operation;
    ctx.scalar_guards = invoker.scalar_guards.clone();
    ctx.reject_surplus_args = invoker.reject_surplus_args;
    ctx.mbstring_variable_ref_warnings = invoker.mbstring_variable_ref_warnings;

    emitter.blank();
    emitter.comment(&format!("runtime callable invoker {}", invoker.label));
    emitter.raw(".align 2");
    emitter.label_global(invoker.label);
    abi::emit_frame_prologue(emitter, frame_size);
    // Preserve the caller's callee-saved registers before the body scratches them: the
    // register allocator keeps values live across the indirect invoke in these registers
    // (issue #487).
    emit_invoker_callee_saved_saves(emitter);
    abi::store_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter.target, 0),
        INVOKER_DESCRIPTOR_OFFSET,
    );
    ctx.argument_owners.initialize(emitter);
    abi::store_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter.target, 1),
        INVOKER_ARG_ARRAY_OFFSET,
    );
    abi::store_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter.target, 2),
        INVOKER_SCOPE_OFFSET,
    );
    ctx.argument_owners.link_frame(emitter, &owner_visitor);
    emit_invoker_exception_boundary_push(
        emitter,
        INVOKER_BOUNDARY_BASE_OFFSET,
        &escape_label,
    );
    abi::load_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter.target, 1),
        INVOKER_ARG_ARRAY_OFFSET,
    );
    emit_saved_descriptor_entry_to_call_reg(emitter, call_reg);
    let ret_ty = emit_loaded_array_callback_call(
        LoadedArraySource::ArgumentRegister(1),
        &PhpType::Mixed,
        call_reg,
        invoker.captures,
        invoker.sig,
        emitter,
        &mut ctx,
        data,
    );
    if invoker.sig.by_ref_return {
        reference_return::emit_boxed_reference_return(emitter, &ret_ty);
    } else {
        emit_boxed_invoker_return(emitter, &ret_ty);
    }
    if ctx.argument_owners.shares_exit_routines() {
        ctx.argument_owners.emit_shared_exit_normal(emitter, INVOKER_BOUNDARY_BASE_OFFSET);
    } else {
        ctx.argument_owners.finish_return(emitter);
        emit_invoker_exception_boundary_pop(emitter, INVOKER_BOUNDARY_BASE_OFFSET);
        ctx.argument_owners.unlink_frame(emitter);
    }
    // Restore before tearing down the frame (and on the escape path below): the boxed
    // Mixed result travels in return registers, which these loads never touch.
    emit_invoker_callee_saved_restores(emitter);
    abi::emit_frame_restore(emitter, frame_size);
    abi::emit_return(emitter);
    emitter.label(&escape_label);
    if ctx.argument_owners.shares_exit_routines() {
        ctx.argument_owners.emit_shared_exit_escape(emitter, INVOKER_BOUNDARY_BASE_OFFSET);
    } else {
        emit_invoker_exception_boundary_pop(emitter, INVOKER_BOUNDARY_BASE_OFFSET);
        ctx.argument_owners.release_all(emitter);
        ctx.argument_owners.unlink_frame(emitter);
    }
    if catch_native_throws {
        emit_null_invoker_result(emitter);
    }
    emit_invoker_callee_saved_restores(emitter);
    abi::emit_frame_restore(emitter, frame_size);
    if catch_native_throws {
        abi::emit_return(emitter);
    } else {
        abi::emit_jump(emitter, "__rt_throw_current");
    }
}

/// Boxes the target result into the invoker's uniform Mixed return cell.
/// Every refcounted representation TRANSFERS its owner into the box. A compiled callee
/// hands its caller exactly one owned reference; `acquire_borrowed_return_value` retains a
/// borrowed property/element/static source before returning, and a returned local's slot is
/// excluded from epilogue cleanup; and nothing in this wrapper releases that reference after
/// boxing. Retaining instead of transferring therefore stranded one reference on every object,
/// callable, hash, iterable and non-Mixed array returned through a descriptor invoker, which is
/// why a freshly returned object survived its caller with its destructor unrun. String results
/// reach this point already normalized to one independent owner. Scalars own nothing and keep
/// the plain boxing path.
fn emit_boxed_invoker_return(emitter: &mut Emitter, ret_ty: &PhpType) {
    let repr = ret_ty.codegen_repr();
    match &repr {
        PhpType::Str
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Iterable
        | PhpType::Object(_)
        | PhpType::Callable => emit_box_current_owned_value_as_mixed(emitter, &repr),
        // The declared type, so a `?ptr<T>` result boxes address 0 as PHP null.
        _ => emit_box_current_value_as_mixed(emitter, ret_ty),
    }
}

/// Loads the saved descriptor entry slot into `call_reg` after a `setjmp` boundary.
fn emit_saved_descriptor_entry_to_call_reg(emitter: &mut Emitter, call_reg: &str) {
    abi::load_at_offset(emitter, call_reg, INVOKER_DESCRIPTOR_OFFSET);
    callable_descriptor::emit_load_entry_from_descriptor(emitter, call_reg, call_reg);
}

/// Pushes a native exception boundary around an eval-owned descriptor invoker call.
fn emit_invoker_exception_boundary_push(
    emitter: &mut Emitter,
    handler_base: usize,
    escape_label: &str,
) {
    emitter.comment("push eval callable exception boundary");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x10", "_exc_handler_top", 0);
            abi::store_at_offset(emitter, "x10", handler_base);
            abi::emit_load_symbol_to_reg(emitter, "x10", "_exc_call_frame_top", 0);
            abi::store_at_offset(emitter, "x10", handler_base - 8);
            abi::emit_load_symbol_to_reg(emitter, "x10", "_rt_diag_suppression", 0);
            abi::store_at_offset(
                emitter,
                "x10",
                handler_base - TRY_HANDLER_DIAG_DEPTH_OFFSET,
            );
            emitter.instruction(&format!("sub x10, x29, #{}", handler_base));   // compute the boundary handler record address
            abi::emit_store_reg_to_symbol(emitter, "x10", "_exc_handler_top", 0);
            emitter.instruction(&format!(                                       // pass the boundary jmp_buf to setjmp
                "sub x0, x29, #{}",
                handler_base - TRY_HANDLER_JMP_BUF_OFFSET
            ));
            emitter.save_exception_handler();                                   // snapshot the bridge stack before entering the callable
            emitter.instruction(&format!("cbnz x0, {}", escape_label));         // non-zero setjmp result means a callable Throwable escaped
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", "_exc_handler_top", 0);
            emitter.instruction(                                                // save the previous native exception-handler head
                &format!("mov QWORD PTR [rbp - {}], r10", handler_base)
            );
            abi::emit_load_symbol_to_reg(emitter, "r10", "_exc_call_frame_top", 0);
            emitter.instruction(                                                // preserve the caller activation frame across callable unwinding
                &format!("mov QWORD PTR [rbp - {}], r10", handler_base - 8)
            );
            abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_diag_suppression", 0);
            emitter.instruction(&format!(                                       // save diagnostic suppression depth for restoration
                "mov QWORD PTR [rbp - {}], r10",
                handler_base - TRY_HANDLER_DIAG_DEPTH_OFFSET
            ));
            emitter.instruction(&format!("lea r10, [rbp - {}]", handler_base)); // compute the boundary handler record address
            abi::emit_store_reg_to_symbol(emitter, "r10", "_exc_handler_top", 0);
            emitter.instruction(&format!(                                       // pass the boundary jmp_buf to setjmp
                "lea rdi, [rbp - {}]",
                handler_base - TRY_HANDLER_JMP_BUF_OFFSET
            ));
            emitter.save_exception_handler();                                   // snapshot the bridge stack before entering the callable
            emitter.instruction("test eax, eax");                               // did control arrive through longjmp?
            emitter.instruction(&format!("jne {}", escape_label));              // non-zero setjmp result means a callable Throwable escaped
        }
    }
}

/// Pops the native exception boundary around an eval-owned descriptor invoker call.
fn emit_invoker_exception_boundary_pop(emitter: &mut Emitter, handler_base: usize) {
    emitter.comment("pop eval callable exception boundary");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::load_at_offset(emitter, "x10", handler_base);
            abi::emit_store_reg_to_symbol(emitter, "x10", "_exc_handler_top", 0);
            abi::load_at_offset(
                emitter,
                "x10",
                handler_base - TRY_HANDLER_DIAG_DEPTH_OFFSET,
            );
            abi::emit_store_reg_to_symbol(emitter, "x10", "_rt_diag_suppression", 0);
        }
        Arch::X86_64 => {
            emitter.instruction(                                                // reload the previous native exception-handler head
                &format!("mov r10, QWORD PTR [rbp - {}]", handler_base)
            );
            abi::emit_store_reg_to_symbol(emitter, "r10", "_exc_handler_top", 0);
            emitter.instruction(&format!(                                       // reload the saved diagnostic suppression depth
                "mov r10, QWORD PTR [rbp - {}]",
                handler_base - TRY_HANDLER_DIAG_DEPTH_OFFSET
            ));
            abi::emit_store_reg_to_symbol(emitter, "r10", "_rt_diag_suppression", 0);
        }
    }
}

/// Leaves a null boxed-Mixed result for Rust to translate into a pending throwable.
fn emit_null_invoker_result(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x0, xzr");                                 // return null so magician takes the pending Throwable
        }
        Arch::X86_64 => {
            emitter.instruction("xor eax, eax");                                // return null so magician takes the pending Throwable
        }
    }
}

/// Source location for a callback argument array already materialized by caller code.
#[derive(Clone, Copy)]
enum LoadedArraySource {
    TemporaryStackSlot(usize),
    ArgumentRegister(usize),
}

/// Loads a callback argument array source into `dest_reg`.
fn emit_loaded_array_source_to_reg(
    array_source: LoadedArraySource,
    dest_reg: &str,
    emitter: &mut Emitter,
) {
    match array_source {
        LoadedArraySource::TemporaryStackSlot(offset) => {
            abi::emit_load_temporary_stack_slot(emitter, dest_reg, offset);
        }
        LoadedArraySource::ArgumentRegister(index) => {
            let arg_reg = abi::int_arg_reg_name(emitter.target, index);
            if arg_reg != dest_reg {
                emitter.instruction(&format!("mov {}, {}", dest_reg, arg_reg)); // copy invoker ABI argument into the selected scratch
            }
        }
    }
}

/// Emits a loaded argument-container callback call.
fn emit_loaded_array_callback_call(
    array_source: LoadedArraySource,
    arr_ty: &PhpType,
    call_reg: &str,
    captures: &[(String, PhpType, bool)],
    sig: &FunctionSig,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    if matches!(arr_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return emit_loaded_mixed_array_callback_call(
            array_source,
            call_reg,
            captures,
            sig,
            emitter,
            ctx,
            data,
        );
    }
    if matches!(arr_ty, PhpType::AssocArray { .. }) {
        return emit_loaded_assoc_array_callback_call(
            array_source,
            arr_ty,
            call_reg,
            captures,
            sig,
            emitter,
            ctx,
            data,
        );
    }
    emit_loaded_indexed_array_callback_call(
        array_source,
        arr_ty,
        call_reg,
        captures,
        sig,
        emitter,
        ctx,
        data,
    )
}

/// Emits callback dispatch for a boxed Mixed argument container.
fn emit_loaded_mixed_array_callback_call(
    array_source: LoadedArraySource,
    call_reg: &str,
    captures: &[(String, PhpType, bool)],
    sig: &FunctionSig,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let (mixed_reg, tag_reg, payload_reg) = match emitter.target.arch {
        Arch::AArch64 => ("x20", "x21", "x22"),
        Arch::X86_64 => ("r13", "r14", "r15"),
    };
    let indexed_label = ctx.next_label("cufa_mixed_indexed");
    let assoc_label = ctx.next_label("cufa_mixed_assoc");
    let done_label = ctx.next_label("cufa_mixed_done");
    let indexed_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let assoc_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };

    // -- unpack the boxed Mixed container and branch on its runtime shape --
    emit_loaded_array_source_to_reg(array_source, mixed_reg, emitter);
    abi::emit_load_from_address(emitter, tag_reg, mixed_reg, 0);
    abi::emit_load_from_address(emitter, payload_reg, mixed_reg, 8);
    abi::emit_push_reg(emitter, payload_reg); // preserve unboxed argument payload while branching by shape
    emit_branch_if_mixed_arg_tag(
        tag_reg,
        crate::codegen::runtime_value_tag(&indexed_ty),
        &indexed_label,
        emitter,
    );
    emit_branch_if_mixed_arg_tag(
        tag_reg,
        crate::codegen::runtime_value_tag(&assoc_ty),
        &assoc_label,
        emitter,
    );
    emit_call_user_func_array_invalid_mixed_args_abort(emitter, data);

    emitter.label(&indexed_label);
    emit_loaded_array_callback_call(
        LoadedArraySource::TemporaryStackSlot(0),
        &indexed_ty,
        call_reg,
        captures,
        sig,
        emitter,
        ctx,
        data,
    );
    abi::emit_jump(emitter, &done_label);

    emitter.label(&assoc_label);
    emit_loaded_assoc_array_callback_call(
        LoadedArraySource::TemporaryStackSlot(0),
        &assoc_ty,
        call_reg,
        captures,
        sig,
        emitter,
        ctx,
        data,
    );
    abi::emit_jump(emitter, &done_label);

    emitter.label(&done_label);
    abi::emit_release_temporary_stack(emitter, 16); // discard preserved borrowed argument-container payload
    if ctx.mbstring_operation.is_some() { PhpType::Mixed } else { sig.return_type.clone() }
}

/// Emits callback dispatch for an indexed argument array.
#[allow(clippy::too_many_arguments)]
fn emit_loaded_indexed_array_callback_call(
    array_source: LoadedArraySource,
    arr_ty: &PhpType,
    call_reg: &str,
    captures: &[(String, PhpType, bool)],
    sig: &FunctionSig,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    if let Some(operation) = ctx.mbstring_operation {
        mbstring::emit_indexed(emitter, ctx, array_source, operation);
        return PhpType::Mixed;
    }
    let (
        array_reg,
        len_reg,
        tail_count_reg,
        tail_index_reg,
        index_reg,
        offset_reg,
        data_reg,
        peek_reg,
        array_new_capacity_reg,
        array_new_elem_size_reg,
        len_store_reg,
    ) = match emitter.target.arch {
        Arch::AArch64 => (
            "x20", "x21", "x22", "x23", "x24", "x25", "x26", "x9", "x0", "x1", "x10",
        ),
        Arch::X86_64 => (
            "r13", "r14", "r15", "rbx", "rcx", "r8", "r9", "r11", "rdi", "rsi", "r10",
        ),
    };
    let elem_ty = match arr_ty {
        PhpType::Array(t) => *t.clone(),
        PhpType::AssocArray { value, .. } => *value.clone(),
        _ => PhpType::Mixed,
    };
    let elem_size = array_element_stride(&elem_ty);
    let shape = InvokerParamShape::of(sig);

    // -- load the argument array and validate the required argument count --
    emit_loaded_array_source_to_reg(array_source, array_reg, emitter);
    abi::emit_load_from_address(emitter, len_reg, array_reg, 0);
    emit_indexed_required_arg_count_check(sig, shape.visible_regular, len_reg, emitter, ctx, data);
    if ctx.mbstring_variable_ref_warnings {
        mbstring::warn_indexed_nonreference_roots(emitter, ctx, data, array_reg, len_reg, elem_size);
    }

    let mut arg_types = Vec::new();
    // -- marshal each visible regular from the indexed container --
    for index in 0..shape.visible_regular {
        ctx.select_literal_parameter(sig, index);
        let has_default = sig.defaults.get(index).and_then(Option::as_ref).is_some();
        let target_ty = callback_arg_target_ty(sig, index, has_default, &elem_ty);
        let is_ref = sig.ref_params.get(index).copied().unwrap_or(false);
        if is_ref {
            if sig.defaults.get(index).and_then(Option::as_ref).is_some() {
                let load_label = ctx.next_label("invoker_ref_load_arg");
                let done_label = ctx.next_label("invoker_ref_arg_done");
                emit_compare_len_ge(emitter, len_reg, index + 1, &load_label);
                push_default_ref_arg(index, target_ty, index, emitter, ctx, data);
                abi::emit_jump(emitter, &done_label);
                emitter.label(&load_label);
                // `warn_indexed_nonreference_roots` already reported every mbstring variable
                // root, including this named one; a second generic warning would duplicate it.
                if !ctx.mbstring_variable_ref_warnings {
                    by_reference::warn_indexed_ref_temporary(emitter, ctx, data, sig, index);
                }
                load_array_element_to_result(emitter, &elem_ty, array_reg, 24 + index * elem_size);
                push_loaded_indexed_array_ref_arg(&elem_ty, target_ty, index, emitter, ctx, data);
                emitter.label(&done_label);
            } else {
                if !ctx.mbstring_variable_ref_warnings {
                    by_reference::warn_indexed_ref_temporary(emitter, ctx, data, sig, index);
                }
                load_array_element_to_result(emitter, &elem_ty, array_reg, 24 + index * elem_size);
                push_loaded_indexed_array_ref_arg(&elem_ty, target_ty, index, emitter, ctx, data);
            }
            arg_types.push(PhpType::Int);
            continue;
        }

        let pushed_ty = target_ty
            .map(PhpType::codegen_repr)
            .unwrap_or_else(|| elem_ty.codegen_repr());
        if sig.defaults.get(index).and_then(Option::as_ref).is_some() {
            let load_label = ctx.next_label("invoker_load_arg");
            let done_label = ctx.next_label("invoker_arg_done");
            emit_compare_len_ge(emitter, len_reg, index + 1, &load_label);
            push_default_value_arg(index, target_ty, emitter, ctx, data);
            abi::emit_jump(emitter, &done_label);
            emitter.label(&load_label);
            load_array_element_to_result(emitter, &elem_ty, array_reg, 24 + index * elem_size);
            push_loaded_indexed_array_value_arg(&elem_ty, target_ty, emitter, ctx, data);
            emitter.label(&done_label);
        } else {
            load_array_element_to_result(emitter, &elem_ty, array_reg, 24 + index * elem_size);
            push_loaded_indexed_array_value_arg(&elem_ty, target_ty, emitter, ctx, data);
        }
        ctx.argument_owners.record_pushed(index, &pushed_ty, emitter);
        arg_types.push(pushed_ty);
    }

    ctx.literal_parameter = None;
    ctx.scalar_parameter = None;

    if shape.hidden_argc {
        // The invoker synthesizes argc from the container length; it never consumes a user slot.
        public_args::push_arg_count_from_reg(emitter, len_reg);
        arg_types.push(PhpType::Int);
    }

    if sig.variadic.is_some() {
        let variadic_elem_ty = invoker_variadic_elem_ty(sig, &elem_ty);
        let source_base = shape.visible_regular;
        let prefix = shape.collector_prefix();
        let owner_index = shape.variadic_owner_index();
        let done_label = ctx.next_label("invoker_variadic_done");
        if !shape.collector_needs_count {
            let build_label = ctx.next_label("invoker_build_variadic");
            // -- no tail arguments: pass an empty variadic array --
            emit_compare_len_gt(emitter, len_reg, source_base, &build_label);
            emit_empty_indexed_array(emitter, &variadic_elem_ty);
            abi::emit_push_reg(emitter, abi::int_result_reg(emitter));
            abi::emit_jump(emitter, &done_label);
            emitter.label(&build_label);
        }

        // -- allocate the variadic array sized to the argument tail (plus a count prefix) --
        emit_tail_count(emitter, tail_count_reg, len_reg, source_base);
        if shape.collector_needs_count {
            public_args::clamp_tail_count_to_zero(emitter, ctx, tail_count_reg);
        }
        emitter.instruction(&format!(                                           // size the variadic array to the tail element count
            "mov {}, {}",
            array_new_capacity_reg, tail_count_reg
        ));
        emit_add_usize_if_nonzero(emitter, array_new_capacity_reg, prefix);
        abi::emit_load_int_immediate(
            emitter,
            array_new_elem_size_reg,
            variadic_elem_ty.stack_size() as i64,
        );
        abi::emit_call_label(emitter, "__rt_array_new");
        abi::emit_push_reg(emitter, abi::int_result_reg(emitter));
        ctx.argument_owners.record_pushed(
            owner_index, &PhpType::Array(Box::new(variadic_elem_ty.clone())), emitter,
        );
        emitter.instruction(&format!(                                           // keep the new array pointer for the type stamp and copy loop
            "mov {}, {}",
            peek_reg,
            abi::int_result_reg(emitter)
        ));
        crate::codegen::emit_array_value_type_stamp(emitter, peek_reg, &variadic_elem_ty);
        if prefix > 0 {
            // `data_reg` is not the integer result: boxing the count occupies that register
            // until the collector pointer is reloaded from the pushed slot.
            public_args::store_indexed_count_prefix(
                emitter,
                ctx,
                data,
                len_reg,
                data_reg,
                len_store_reg,
                offset_reg,
                index_reg,
                &variadic_elem_ty,
            );
        }
        abi::emit_load_int_immediate(emitter, tail_index_reg, 0);
        let loop_label = ctx.next_label("invoker_variadic_loop");
        let loop_done_label = ctx.next_label("invoker_variadic_loop_done");
        // -- copy each tail argument into the variadic array --
        emitter.label(&loop_label);
        emit_compare_reg_ge(emitter, tail_index_reg, tail_count_reg, &loop_done_label);
        emitter.instruction(&format!("mov {}, {}", index_reg, tail_index_reg)); // start the source index from the tail loop counter
        emit_add_usize_if_nonzero(emitter, index_reg, source_base);
        emitter.instruction(&format!("mov {}, {}", data_reg, array_reg));       // start the source element address at the array header base
        emit_add_usize(emitter, data_reg, 24);
        emit_scale_index_to_offset(emitter, offset_reg, index_reg, elem_size);
        emit_add_reg(emitter, data_reg, offset_reg);
        load_array_element_to_result(emitter, &elem_ty, data_reg, 0);
        // A raw string slot is released with the array, so it must hold its own buffer: a scalar's
        // concat scratch is detached here and a `__toString` result keeps its single owner.
        let (stored_ty, owns_stored) =
            owned_value_args::coerce(emitter, ctx, data, &elem_ty, Some(&variadic_elem_ty));
        if !owns_stored {
            abi::emit_incref_if_refcounted(emitter, &stored_ty);
        }
        abi::emit_load_temporary_stack_slot(emitter, peek_reg, 0);
        emitter.instruction(&format!("mov {}, {}", index_reg, tail_index_reg)); // dest index starts after the synthesized count prefix
        emit_add_usize_if_nonzero(emitter, index_reg, prefix);
        emit_store_current_value_to_array_slot(
            emitter,
            &stored_ty,
            peek_reg,
            len_store_reg,
            offset_reg,
            index_reg,
        );
        emit_increment_reg(emitter, tail_index_reg);
        emitter.instruction(&format!("mov {}, {}", len_store_reg, tail_index_reg)); // length is copied count plus the prefix
        emit_add_usize_if_nonzero(emitter, len_store_reg, prefix);
        abi::emit_store_to_address(emitter, len_store_reg, peek_reg, 0);
        abi::emit_jump(emitter, &loop_label);
        emitter.label(&loop_done_label);
        emitter.label(&done_label);
        let variadic_ty = PhpType::Array(Box::new(variadic_elem_ty));
        if variadic_param_is_by_ref(sig) {
            reference_args::push_owned_cell(emitter, ctx, owner_index, &variadic_ty);
            arg_types.push(PhpType::Int);
        } else {
            ctx.argument_owners.record_pushed(owner_index, &variadic_ty, emitter);
            arg_types.push(variadic_ty);
        }
    }

    // -- append hidden capture arguments and dispatch to the callable entry --
    push_descriptor_captures_as_hidden_args(captures, emitter, &mut arg_types);
    call_target_with_pushed_args(call_reg, &arg_types, sig, emitter, ctx);
    sig.return_type.clone()
}

/// Emits callback dispatch for an associative argument array.
#[allow(clippy::too_many_arguments)]
fn emit_loaded_assoc_array_callback_call(
    array_source: LoadedArraySource,
    arr_ty: &PhpType,
    call_reg: &str,
    captures: &[(String, PhpType, bool)],
    sig: &FunctionSig,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    if let Some(operation) = ctx.mbstring_operation {
        mbstring::emit_assoc(emitter, ctx, data, array_source, operation);
        return PhpType::Mixed;
    }
    let hash_reg = match emitter.target.arch {
        Arch::AArch64 => "x20",
        Arch::X86_64 => "r13",
    };
    let elem_ty = match arr_ty {
        PhpType::AssocArray { value, .. } => *value.clone(),
        _ => PhpType::Mixed,
    };
    emit_loaded_array_source_to_reg(array_source, hash_reg, emitter);

    let shape = InvokerParamShape::of(sig);
    let count_reg = public_args::assoc_arg_count_reg(emitter);
    if shape.needs_actual_count() {
        public_args::emit_assoc_actual_arg_count(
            hash_reg, sig, &shape, count_reg, emitter, ctx, data,
        );
    }
    // -- reject an unbindable container before any argument is staged --
    emit_reject_invalid_named_arguments(hash_reg, sig, &shape, emitter, ctx, data);
    if ctx.mbstring_variable_ref_warnings {
        mbstring::warn_assoc_nonreference_roots(emitter, ctx, data, hash_reg);
    }
    let mut arg_types = Vec::new();

    // -- marshal each visible regular via hash lookup --
    for index in 0..shape.visible_regular {
        ctx.select_literal_parameter(sig, index);
        let has_default = sig.defaults.get(index).and_then(Option::as_ref).is_some();
        let target_ty = callback_arg_target_ty(sig, index, has_default, &elem_ty);
        let param_name = sig.params.get(index).map(|(name, _)| name.as_str());
        emit_hash_lookup_for_param_or_index(hash_reg, param_name, index, emitter, ctx, data);

        let is_ref = sig.ref_params.get(index).copied().unwrap_or(false);
        if is_ref {
            if sig.defaults.get(index).and_then(Option::as_ref).is_some() {
                let use_default = ctx.next_label("invoker_assoc_ref_default");
                let done = ctx.next_label("invoker_assoc_ref_done");
                abi::emit_branch_if_int_result_zero(emitter, &use_default);
                push_loaded_hash_value_ref_arg(&elem_ty, target_ty, index, sig, emitter, ctx, data);
                abi::emit_jump(emitter, &done);
                emitter.label(&use_default);
                push_default_ref_arg(index, target_ty, index, emitter, ctx, data);
                emitter.label(&done);
            } else {
                let missing = ctx.next_label("invoker_assoc_ref_missing");
                let done = ctx.next_label("invoker_assoc_ref_done");
                abi::emit_branch_if_int_result_zero(emitter, &missing);
                push_loaded_hash_value_ref_arg(&elem_ty, target_ty, index, sig, emitter, ctx, data);
                abi::emit_jump(emitter, &done);
                emitter.label(&missing);
                emit_call_user_func_array_missing_arg_error(emitter, data);
                emitter.label(&done);
            }
            arg_types.push(PhpType::Int);
            continue;
        }

        let pushed_ty = if sig.defaults.get(index).and_then(Option::as_ref).is_some() {
            let use_default = ctx.next_label("invoker_assoc_default");
            let done = ctx.next_label("invoker_assoc_done");
            abi::emit_branch_if_int_result_zero(emitter, &use_default);
            let loaded_ty = push_loaded_hash_value_arg(&elem_ty, target_ty, emitter, ctx, data);
            abi::emit_jump(emitter, &done);
            emitter.label(&use_default);
            let default_ty = push_default_value_arg(index, target_ty, emitter, ctx, data);
            emitter.label(&done);
            widen_callback_arg_type(&loaded_ty, &default_ty)
        } else {
            let missing = ctx.next_label("invoker_assoc_missing");
            let done = ctx.next_label("invoker_assoc_done");
            abi::emit_branch_if_int_result_zero(emitter, &missing);
            let loaded_ty = push_loaded_hash_value_arg(&elem_ty, target_ty, emitter, ctx, data);
            abi::emit_jump(emitter, &done);
            emitter.label(&missing);
            emit_call_user_func_array_missing_arg_error(emitter, data);
            emitter.label(&done);
            loaded_ty
        };
        ctx.argument_owners.record_pushed(index, &pushed_ty, emitter);
        arg_types.push(pushed_ty);
    }

    ctx.literal_parameter = None;
    ctx.scalar_parameter = None;
    if shape.hidden_argc {
        public_args::push_arg_count_from_reg(emitter, count_reg);
        arg_types.push(PhpType::Int);
    }

    if sig.variadic.is_some() {
        let variadic_ty = emit_loaded_assoc_variadic_array_arg(
            hash_reg,
            &elem_ty,
            sig,
            &shape,
            count_reg,
            emitter,
            ctx,
            data,
        );
        if variadic_param_is_by_ref(sig) {
            reference_args::push_owned_cell(emitter, ctx, shape.variadic_owner_index(), &variadic_ty);
            arg_types.push(PhpType::Int);
        } else {
            ctx.argument_owners.record_pushed(shape.variadic_owner_index(), &variadic_ty, emitter);
            arg_types.push(variadic_ty);
        }
    }

    // -- append hidden capture arguments and dispatch to the callable entry --
    push_descriptor_captures_as_hidden_args(captures, emitter, &mut arg_types);
    call_target_with_pushed_args(call_reg, &arg_types, sig, emitter, ctx);
    sig.return_type.clone()
}

/// Computes a target type for one callback parameter.
fn callback_arg_target_ty<'a>(
    sig: &'a FunctionSig,
    index: usize,
    has_default: bool,
    source_elem_ty: &PhpType,
) -> Option<&'a PhpType> {
    if declared_target_ty(Some(sig), index).is_some()
        || has_default
        || matches!(source_elem_ty.codegen_repr(), PhpType::Mixed)
    {
        sig.params.get(index).map(|(_, ty)| ty)
    } else {
        None
    }
}

/// Returns whether the visible variadic parameter is declared by-reference.
fn variadic_param_is_by_ref(sig: &FunctionSig) -> bool {
    sig.variadic.is_some()
        && sig
            .ref_params
            .get(sig.params.len().saturating_sub(1))
            .copied()
            .unwrap_or(false)
}

/// Returns the declared target PHP type for a parameter.
fn declared_target_ty<'a>(sig: Option<&'a FunctionSig>, param_idx: usize) -> Option<&'a PhpType> {
    sig.and_then(|sig| {
        let target_ty = sig.params.get(param_idx).map(|(_, ty)| ty)?;
        if sig.declared_params.get(param_idx).copied().unwrap_or(false)
            || matches!(target_ty.codegen_repr(), PhpType::Mixed)
        {
            Some(target_ty)
        } else {
            None
        }
    })
}

/// Emits a required-argument count check for indexed argument containers.
fn emit_indexed_required_arg_count_check(
    sig: &FunctionSig,
    regular_param_count: usize,
    len_reg: &str,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) {
    if let Some(operation) = ctx.mbstring_operation {
        emit_mbstring_argument_count_check(operation, len_reg, emitter, ctx);
        return;
    }
    let required_count = (0..regular_param_count)
        .filter(|idx| sig.defaults.get(*idx).and_then(Option::as_ref).is_none())
        .map(|idx| idx + 1)
        .max()
        .unwrap_or(0);
    if ctx.reject_surplus_args && sig.variadic.is_none() {
        // Internal functions refuse surplus arguments whatever the call path (issue #2782).
        let maximum = sig.params.len();
        let within_label = ctx.next_label("invoker_indexed_maximum_ok");
        emit_compare_len_le(emitter, len_reg, maximum, &within_label);
        emit_builtin_surplus_arg_error(emitter, data, len_reg, maximum, required_count == maximum);
        emitter.label(&within_label);
    }
    if required_count == 0 {
        return;
    }
    let ok_label = ctx.next_label("invoker_indexed_required_ok");
    emit_compare_len_ge(emitter, len_reg, required_count, &ok_label);
    emit_call_user_func_array_missing_arg_error(emitter, data);
    emitter.label(&ok_label);
}

/// Emits a length <= immediate branch.
fn emit_compare_len_le(emitter: &mut Emitter, len_reg: &str, value: usize, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #{}", len_reg, value));       // compare runtime argument count against the accepted maximum
            emitter.instruction(&format!("b.le {}", label));                    // branch when no surplus argument is present
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", len_reg, value));        // compare runtime argument count against the accepted maximum
            emitter.instruction(&format!("jle {}", label));                     // branch when no surplus argument is present
        }
    }
}

/// Throws PHP's `ArgumentCountError` for a builtin invoked with surplus arguments.
///
/// The message names the function from the invoked descriptor, so one invoker body serves
/// every builtin of a signature: `strlen() expects exactly 1 argument, 3 given`, or
/// `trim() expects at most 2 arguments, 3 given` when some parameters are optional. Every
/// intermediate string is persisted before the next `__rt_concat` reuses the concat buffer,
/// and freed once the next piece holds its bytes.
fn emit_builtin_surplus_arg_error(
    emitter: &mut Emitter,
    data: &mut DataSection,
    len_reg: &str,
    maximum: usize,
    exact: bool,
) {
    let middle = format!(
        "() expects {} {} argument{}, ",
        if exact { "exactly" } else { "at most" },
        maximum,
        if maximum == 1 { "" } else { "s" },
    );
    let (middle_label, middle_len) = data.add_string(middle.as_bytes());
    let (given_label, given_len) = data.add_string(b" given");
    let (text_ptr, text_len) = abi::string_result_regs(emitter);
    let result_reg = abi::int_result_reg(emitter);
    let (right_ptr, right_len) = match emitter.target.arch {
        Arch::AArch64 => ("x3", "x4"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    // -- name the invoked builtin: descriptor name followed by the fixed arity wording --
    abi::emit_push_reg(emitter, len_reg);
    let descriptor_reg = match emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    };
    abi::load_at_offset(emitter, descriptor_reg, INVOKER_DESCRIPTOR_OFFSET);
    abi::emit_load_from_address(emitter, text_ptr, descriptor_reg, callable_descriptor::CALLABLE_DESC_NAME_OFFSET);
    abi::emit_load_from_address(emitter, text_len, descriptor_reg, callable_descriptor::CALLABLE_DESC_NAME_LENGTH_OFFSET);
    abi::emit_symbol_address(emitter, right_ptr, &middle_label);
    abi::emit_load_int_immediate(emitter, right_len, middle_len as i64);
    abi::emit_call_label(emitter, "__rt_concat");
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::emit_push_reg_pair(emitter, text_ptr, text_len);
    // -- append the supplied argument count, then drop the first copy --
    abi::emit_load_temporary_stack_slot(emitter, result_reg, 16);
    abi::emit_call_label(emitter, "__rt_itoa");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x3, x1");                                  // pass the count digits as concat's right operand
            emitter.instruction("mov x4, x2");                                  // pass the count digit length
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");                                // pass the count digits as concat's right operand
            emitter.instruction("mov rsi, rdx");                                // pass the count digit length
        }
    }
    abi::emit_load_temporary_stack_slot(emitter, text_ptr, 0);
    abi::emit_load_temporary_stack_slot(emitter, text_len, 8);
    abi::emit_call_label(emitter, "__rt_concat");
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::emit_push_reg_pair(emitter, text_ptr, text_len);
    abi::emit_load_temporary_stack_slot(emitter, result_reg, 16);
    abi::emit_call_label(emitter, "__rt_heap_free_safe");
    abi::emit_pop_reg_pair(emitter, text_ptr, text_len);
    abi::emit_release_temporary_stack(emitter, 16);
    // -- close the sentence and drop the second copy --
    abi::emit_push_reg_pair(emitter, text_ptr, text_len);
    abi::emit_symbol_address(emitter, right_ptr, &given_label);
    abi::emit_load_int_immediate(emitter, right_len, given_len as i64);
    abi::emit_call_label(emitter, "__rt_concat");
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::emit_push_reg_pair(emitter, text_ptr, text_len);
    abi::emit_load_temporary_stack_slot(emitter, result_reg, 16);
    abi::emit_call_label(emitter, "__rt_heap_free_safe");
    abi::emit_pop_reg_pair(emitter, text_ptr, text_len);
    abi::emit_release_temporary_stack(emitter, 32);
    emit_invoker_dynamic_throwable(emitter, "_spl_argument_count_error_class_id");
}

/// Lets the shared mbstring coordinator report invalid arity before typed argument adaptation.
fn emit_mbstring_argument_count_check(
    operation: elephc_builtin_contract::RuntimeBuiltinId, len_reg: &str,
    emitter: &mut Emitter, ctx: &mut InvokerEmitContext,
) {
    let parameters = elephc_builtin_contract::lookup_id(operation.builtin_id()).expect("mbstring contract").params.len();
    let minimum = (0..=parameters).find(|&count| operation.supports_arity(count)).expect("mbstring minimum arity");
    let maximum = (0..=parameters).rev().find(|&count| operation.supports_arity(count)).expect("mbstring maximum arity");
    let fail = ctx.next_label("mbstring_arity_fail");
    let done = ctx.next_label("mbstring_arity_ok");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("cmp {len_reg}, #{minimum}"));             // compare actual indexed arguments with the shared minimum
        emitter.instruction(&format!("b.lo {fail}"));                           // retain the actual short count for PHP error construction
        emitter.instruction(&format!("cmp {len_reg}, #{maximum}"));             // compare actual indexed arguments with the shared maximum
        emitter.instruction(&format!("b.ls {done}"));                           // adapt values only for an accepted argument count
        emitter.label(&fail);
        abi::emit_load_int_immediate(emitter, "x0", i64::from(operation.as_u32()));
        emitter.instruction("mov x1, #0");                                      // arity rejection occurs before the coordinator reads argument pointers
        emitter.instruction(&format!("mov x2, {len_reg}"));                     // preserve the supplied count in the PHP ArgumentCountError
        emitter.instruction("mov x3, #0");                                      // caller strictness does not change arity diagnostics
        emitter.instruction("mov x4, #0");                                      // this native adapter carries no eval context
        emitter.instruction("bl __rt_mbstring_native");                         // construct and throw through the shared protected coordinator
        emitter.instruction("brk #0");                                          // an invalid count cannot return a PHP value
    } else {
        emitter.instruction(&format!("cmp {len_reg}, {minimum}"));              // compare actual indexed arguments with the shared minimum
        emitter.instruction(&format!("jb {fail}"));                             // preserve the actual short count for PHP error construction
        emitter.instruction(&format!("cmp {len_reg}, {maximum}"));              // compare actual indexed arguments with the shared maximum
        emitter.instruction(&format!("jbe {done}"));                            // adapt values only for an accepted argument count
        emitter.label(&fail);
        abi::emit_load_int_immediate(emitter, "rdi", i64::from(operation.as_u32()));
        emitter.instruction("xor esi, esi");                                    // arity rejection occurs before any argument pointer access
        emitter.instruction(&format!("mov rdx, {len_reg}"));                    // report the supplied count through PHP ArgumentCountError
        emitter.instruction("xor ecx, ecx");                                    // strictness does not affect arity diagnostics
        emitter.instruction("xor r8d, r8d");                                    // this native adapter carries no eval context
        emitter.instruction("call __rt_mbstring_native");                       // finish Rust work before native throwable propagation
        emitter.instruction("ud2");                                             // an invalid count cannot return a PHP value
    }
    emitter.label(&done);
}

/// Emits a length >= immediate branch.
fn emit_compare_len_ge(emitter: &mut Emitter, len_reg: &str, value: usize, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #{}", len_reg, value));       // compare runtime argument count against required bound
            emitter.instruction(&format!("b.ge {}", label));                    // branch when enough arguments are present
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", len_reg, value));        // compare runtime argument count against required bound
            emitter.instruction(&format!("jge {}", label));                     // branch when enough arguments are present
        }
    }
}

/// Emits a length > immediate branch.
fn emit_compare_len_gt(emitter: &mut Emitter, len_reg: &str, value: usize, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #{}", len_reg, value));       // compare runtime argument count against fixed prefix length
            emitter.instruction(&format!("b.gt {}", label));                    // branch when extra tail arguments exist
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", len_reg, value));        // compare runtime argument count against fixed prefix length
            emitter.instruction(&format!("jg {}", label));                      // branch when extra tail arguments exist
        }
    }
}

/// Emits a register >= register branch.
fn emit_compare_reg_ge(emitter: &mut Emitter, left_reg: &str, right_reg: &str, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, {}", left_reg, right_reg));   // compare variadic loop index against tail count
            emitter.instruction(&format!("b.ge {}", label));                    // exit the loop once the index reaches the tail count
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", left_reg, right_reg));   // compare variadic loop index against tail count
            emitter.instruction(&format!("jge {}", label));                     // exit the loop once the index reaches the tail count
        }
    }
}

/// Computes `dest_reg = len_reg - regular_param_count`.
fn emit_tail_count(
    emitter: &mut Emitter,
    dest_reg: &str,
    len_reg: &str,
    regular_param_count: usize,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!(                                       // tail count = argument count minus the fixed parameter prefix
                "sub {}, {}, #{}",
                dest_reg, len_reg, regular_param_count
            ));
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {}, {}", dest_reg, len_reg));     // start from the runtime argument count
            emitter.instruction(                                                // subtract the fixed parameter prefix to leave the tail count
                &format!("sub {}, {}", dest_reg, regular_param_count)
            );
        }
    }
}

/// Adds an immediate to a register.
fn emit_add_usize(emitter: &mut Emitter, reg: &str, value: usize) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(                                   // add the compile-time immediate to the register in place
            &format!("add {}, {}, #{}", reg, reg, value)
        ),
        Arch::X86_64 => emitter.instruction(&format!("add {}, {}", reg, value)),// add the compile-time immediate to the register in place
    }
}

/// Adds one register into another register in the target's operand form.
fn emit_add_reg(emitter: &mut Emitter, dest_reg: &str, rhs_reg: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(                                                // accumulate the scaled byte offset into the base register
                &format!("add {}, {}, {}", dest_reg, dest_reg, rhs_reg)
            );
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("add {}, {}", dest_reg, rhs_reg));     // accumulate the scaled byte offset into the base register
        }
    }
}

/// Adds a non-zero immediate to a register.
fn emit_add_usize_if_nonzero(emitter: &mut Emitter, reg: &str, value: usize) {
    if value > 0 {
        emit_add_usize(emitter, reg, value);
    }
}

/// Increments a register by one.
fn emit_increment_reg(emitter: &mut Emitter, reg: &str) {
    emit_add_usize(emitter, reg, 1);
}

/// Scales an index register into a byte offset.
fn emit_scale_index_to_offset(
    emitter: &mut Emitter,
    offset_reg: &str,
    index_reg: &str,
    stride: usize,
) {
    match stride {
        0 => abi::emit_load_int_immediate(emitter, offset_reg, 0),
        8 => match emitter.target.arch {
            Arch::AArch64 => emitter.instruction(                               // offset = index * 8 (one-word elements)
                &format!("lsl {}, {}, #3", offset_reg, index_reg)
            ),
            Arch::X86_64 => {
                emitter.instruction(                                            // copy the index so scaling leaves the counter intact
                    &format!("mov {}, {}", offset_reg, index_reg)
                );
                emitter.instruction(&format!("shl {}, 3", offset_reg));         // offset = index * 8 (one-word elements)
            }
        },
        16 => match emitter.target.arch {
            Arch::AArch64 => emitter.instruction(                               // offset = index * 16 (two-word string elements)
                &format!("lsl {}, {}, #4", offset_reg, index_reg)
            ),
            Arch::X86_64 => {
                emitter.instruction(                                            // copy the index so scaling leaves the counter intact
                    &format!("mov {}, {}", offset_reg, index_reg)
                );
                emitter.instruction(&format!("shl {}, 4", offset_reg));         // offset = index * 16 (two-word string elements)
            }
        },
        _ => match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(                                            // load the element stride for the generic multiply
                    &format!("mov {}, #{}", offset_reg, stride)
                );
                emitter.instruction(&format!(                                   // offset = index * element stride
                    "mul {}, {}, {}",
                    offset_reg, index_reg, offset_reg
                ));
            }
            Arch::X86_64 => {
                emitter.instruction(                                            // copy the index so scaling leaves the counter intact
                    &format!("mov {}, {}", offset_reg, index_reg)
                );
                emitter.instruction(                                            // offset = index * element stride
                    &format!("imul {}, {}", offset_reg, stride)
                );
            }
        },
    }
}

/// Returns the byte stride for an array element type.
fn array_element_stride(source_elem_ty: &PhpType) -> usize {
    match source_elem_ty.codegen_repr() {
        PhpType::Str => 16,
        PhpType::Void => 0,
        _ => 8,
    }
}

/// Loads an array element into the canonical result registers.
fn load_array_element_to_result(
    emitter: &mut Emitter,
    source_elem_ty: &PhpType,
    data_base_reg: &str,
    byte_offset: usize,
) {
    match source_elem_ty.codegen_repr() {
        PhpType::Float => {
            abi::emit_load_from_address(
                emitter,
                abi::float_result_reg(emitter),
                data_base_reg,
                byte_offset,
            );
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
            abi::emit_load_from_address(emitter, ptr_reg, data_base_reg, byte_offset);
            abi::emit_load_from_address(emitter, len_reg, data_base_reg, byte_offset + 8);
        }
        PhpType::Void => {}
        _ => {
            abi::emit_load_from_address(
                emitter,
                abi::int_result_reg(emitter),
                data_base_reg,
                byte_offset,
            );
        }
    }
}

/// Pushes a loaded indexed-array element as a by-reference callback argument.
fn push_loaded_indexed_array_ref_arg(
    source_elem_ty: &PhpType,
    target_ty: Option<&PhpType>,
    owner_index: usize,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    if !matches!(
        source_elem_ty.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return push_current_result_ref_arg_address(source_elem_ty, target_ty, owner_index, emitter, ctx, data);
    }
    let special_label = ctx.next_label("invoker_ref_cell");
    let php_reference_label = ctx.next_label("invoker_php_reference");
    let temp_label = ctx.next_label("invoker_ref_temp");
    let done_label = ctx.next_label("invoker_ref_done");
    let reference_path_label = ctx.next_label("invoker_ref_reference_path");
    let by_value_owned_label = ctx.next_label("invoker_ref_by_value_owned");
    let by_value_marker_label = ctx.next_label("invoker_ref_by_value_marker");
    let result_reg = abi::int_result_reg(emitter);
    let tag_reg = abi::secondary_scratch_reg(emitter);

    abi::emit_load_from_address(emitter, tag_reg, result_reg, 0);
    // -- call_user_func-family invocations pass every argument by value --
    let profile = abi::symbol_scratch_reg(emitter);
    let profile_mask = abi::tertiary_scratch_reg(emitter);
    abi::load_at_offset(emitter, profile, INVOKER_SCOPE_OFFSET);
    abi::emit_load_int_immediate(emitter, profile_mask, CALLABLE_PROFILE_WARN_BY_REF);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("tst {profile}, {profile_mask}"));     // is this a call_user_func-family invocation?
            emitter.instruction(&format!("b.eq {reference_path_label}"));       // ordinary dynamic calls keep writable storage
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {profile}, {profile_mask}"));    // is this a call_user_func-family invocation?
            emitter.instruction(&format!("jz {reference_path_label}"));         // ordinary dynamic calls keep writable storage
        }
    }
    emit_branch_if_invoker_ref_cell_tag(tag_reg, &by_value_marker_label, emitter);
    abi::emit_call_label(emitter, "__rt_mixed_deref_reference");                // read a PHP reference cell for the by-value copy
    abi::emit_call_label(emitter, "__rt_mixed_clone");                          // detach the copy from the caller's shared cell
    abi::emit_jump(emitter, &by_value_owned_label);                             // wrap the independent copy in a temporary cell
    emitter.label(&by_value_marker_label);
    emit_box_loaded_invoker_ref_cell_value_as_mixed(emitter, ctx);              // materialize the marker's referenced value
    emitter.label(&by_value_owned_label);
    reference_args::push_owned_boxed_value(emitter, ctx, data, owner_index, target_ty);
    abi::emit_jump(emitter, &done_label);
    emitter.label(&reference_path_label);
    emit_branch_if_invoker_ref_cell_tag(tag_reg, &special_label, emitter);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {tag_reg}, #11"));                // test for a managed PHP reference
            emitter.instruction(&format!("b.eq {php_reference_label}"));        // forward its original cell
            emitter.instruction(&format!("cmp {tag_reg}, #7"));                 // test for a persistent reference wrapper
            emitter.instruction(&format!("b.ne {temp_label}"));                 // ordinary values require temporary cells
            abi::emit_load_from_address(emitter, tag_reg, result_reg, 16);
            emitter.instruction(&format!("cmp {tag_reg}, #1"));                 // flag one identifies the persistent reference
            emitter.instruction(&format!("b.eq {php_reference_label}"));        // preserve its writable target
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {tag_reg}, 11"));                 // test for a managed PHP reference
            emitter.instruction(&format!("je {php_reference_label}"));          // forward its original cell
            emitter.instruction(&format!("cmp {tag_reg}, 7"));                  // test for a persistent reference wrapper
            emitter.instruction(&format!("jne {temp_label}"));                  // ordinary values require temporary cells
            abi::emit_load_from_address(emitter, tag_reg, result_reg, 16);
            emitter.instruction(&format!("cmp {tag_reg}, 1"));                  // flag one identifies the persistent reference
            emitter.instruction(&format!("je {php_reference_label}"));          // preserve its writable target
        }
    }
    abi::emit_jump(emitter, &temp_label);

    emitter.label(&special_label);
    let storage_reg = abi::symbol_scratch_reg(emitter);
    abi::emit_load_from_address(emitter, storage_reg, result_reg, 8);
    abi::emit_load_from_address(emitter, tag_reg, result_reg, 16);
    push_invoker_ref_storage_address(storage_reg, tag_reg, target_ty, emitter, ctx);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&php_reference_label);
    let dereference = ctx.next_label("invoker_php_reference_cell");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {tag_reg}, #11"));                // distinguish a direct PHP reference from a persistent wrapper
            emitter.instruction(&format!("b.eq {dereference}"));                // load the managed cell pointer from the direct marker
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {tag_reg}, 11"));                 // distinguish a direct PHP reference from a persistent wrapper
            emitter.instruction(&format!("je {dereference}"));                  // load the managed cell pointer from the direct marker
        }
    }
    abi::emit_push_result_value(emitter, &PhpType::Int);
    abi::emit_jump(emitter, &done_label);
    emitter.label(&dereference);
    abi::emit_load_from_address(emitter, result_reg, result_reg, 8);
    abi::emit_push_result_value(emitter, &PhpType::Int);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&temp_label);
    push_current_result_ref_arg_address(source_elem_ty, target_ty, owner_index, emitter, ctx, data);

    emitter.label(&done_label);
    PhpType::Int
}

/// Pushes caller storage for an invoker ref marker, adapting a Mixed cell to a concrete target.
///
/// Signature-unknown calls canonicalize promotable caller locals as Mixed so an untyped or
/// `mixed &$value` target can retype them safely. If runtime dispatch instead selects a concrete
/// ref parameter, that callee needs the address of the payload inside the existing Mixed box,
/// not the address of the frame/ref-cell slot that holds the box pointer.
fn push_invoker_ref_storage_address(
    storage_reg: &str,
    source_tag_reg: &str,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    let result_reg = abi::int_result_reg(emitter);
    let matching_layout = ctx.next_label("invoker_ref_tagged_layout_checked");
    let target_is_tagged = target_ty.is_some_and(|ty| ty.codegen_repr() == PhpType::TaggedScalar);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {source_tag_reg}, #12"));         // inline nullable integers need matching two-word reference storage
            emitter.instruction(&format!("{} {matching_layout}", if target_is_tagged { "b.eq" } else { "b.ne" })); // accept exactly the compatible tagged or ordinary source shape
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {source_tag_reg}, 12"));          // inline nullable integers need matching two-word reference storage
            emitter.instruction(&format!("{} {matching_layout}", if target_is_tagged { "je" } else { "jne" })); // accept exactly the compatible tagged or ordinary source shape
        }
    }
    abi::emit_call_label(emitter, "__rt_tagged_reference_argument_error");
    emitter.label(&matching_layout);
    if target_is_tagged {
        abi::emit_reg_move(emitter, result_reg, storage_reg);
        abi::emit_push_result_value(emitter, &PhpType::Int);
        return;
    }
    let target_is_mixed = target_ty.is_none_or(|ty| {
        matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
    });
    let target_is_iterable = target_ty.is_some_and(|ty| ty.codegen_repr() == PhpType::Iterable);
    if target_is_mixed || target_is_iterable {
        let classify = ctx.next_label("invoker_ref_storage_classify");
        let compatible = ctx.next_label("invoker_ref_storage_compatible");
        let incompatible = ctx.next_label("invoker_ref_storage_incompatible");
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cmp {source_tag_reg}, #7"));      // boxed and iterable sources share the legacy descriptor tag
                emitter.instruction(&format!("b.eq {classify}"));               // distinguish their physical storage before exposing a writable address
                if target_is_iterable {
                    emitter.instruction(&format!("cmp {source_tag_reg}, #4"));  // raw containers have the same pointer layout as Iterable
                    emitter.instruction(&format!("b.lo {incompatible}"));       // reject scalar storage before reading a heap pointer
                    emitter.instruction(&format!("cmp {source_tag_reg}, #6"));  // permit only arrays, hashes and objects
                    emitter.instruction(&format!("b.ls {compatible}"));         // preserve compatible concrete container references
                }
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("cmp {source_tag_reg}, 7"));       // boxed and iterable sources share the legacy descriptor tag
                emitter.instruction(&format!("je {classify}"));                 // distinguish their physical storage before exposing a writable address
                if target_is_iterable {
                    emitter.instruction(&format!("cmp {source_tag_reg}, 4"));   // raw containers have the same pointer layout as Iterable
                    emitter.instruction(&format!("jb {incompatible}"));         // reject scalar storage before reading a heap pointer
                    emitter.instruction(&format!("cmp {source_tag_reg}, 6"));   // permit only arrays, hashes and objects
                    emitter.instruction(&format!("jbe {compatible}"));          // preserve compatible concrete container references
                }
            }
        }
        emitter.label(&incompatible);
        abi::emit_call_label(emitter, "__rt_tagged_reference_argument_error");
        emitter.label(&classify);
        emit_invoker_ref_heap_layout_guard(storage_reg, source_tag_reg, target_is_iterable, emitter, ctx);
        emitter.label(&compatible);
        abi::emit_reg_move(emitter, result_reg, storage_reg);
        abi::emit_push_result_value(emitter, &PhpType::Int);
        return;
    }

    let direct_label = ctx.next_label("invoker_ref_storage_direct");
    let done_label = ctx.next_label("invoker_ref_storage_done");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #7", source_tag_reg));        // is caller storage a boxed Mixed handle?
            emitter.instruction(&format!("b.ne {}", direct_label));             // concrete source storage already has the target ABI shape
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, 7", source_tag_reg));         // is caller storage a boxed Mixed handle?
            emitter.instruction(&format!("jne {}", direct_label));              // concrete source storage already has the target ABI shape
        }
    }
    if boxed_mixed_ref_target_has_incompatible_layout(target_ty) {
        abi::emit_call_label(emitter, "__rt_tagged_reference_argument_error");
        abi::emit_reg_move(emitter, result_reg, storage_reg);
        abi::emit_push_result_value(emitter, &PhpType::Int);
        abi::emit_jump(emitter, &done_label);
    }
    emit_invoker_ref_heap_layout_guard(storage_reg, source_tag_reg, false, emitter, ctx);
    emit_boxed_mixed_object_ref_layout_guard(storage_reg, target_ty, emitter, ctx);
    abi::emit_load_from_address(emitter, result_reg, storage_reg, 0);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("add {}, {}, #8", result_reg, result_reg)), // address the mutable payload inside the Mixed cell
        Arch::X86_64 => emitter.instruction(&format!("add {}, 8", result_reg)), // address the mutable payload inside the Mixed cell
    }
    abi::emit_push_result_value(emitter, &PhpType::Int);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&direct_label);
    emit_direct_object_ref_layout_guard(source_tag_reg, target_ty, emitter, ctx);
    abi::emit_reg_move(emitter, result_reg, storage_reg);
    abi::emit_push_result_value(emitter, &PhpType::Int);
    emitter.label(&done_label);
}

/// Rejects boxed generic storage when a concrete reference expects a narrower heap layout.
fn boxed_mixed_ref_target_has_incompatible_layout(target_ty: Option<&PhpType>) -> bool {
    match target_ty.map(PhpType::codegen_repr) {
        Some(PhpType::Array(element)) => {
            !matches!(element.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        }
        Some(PhpType::AssocArray { key, value }) => {
            !matches!(key.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
                || !matches!(value.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        }
        _ => false,
    }
}

/// Validates the boxed payload is physically an object before exposing its mutable slot.
fn emit_boxed_mixed_object_ref_layout_guard(
    storage_reg: &str,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    if !target_ty.is_some_and(|ty| matches!(ty.codegen_repr(), PhpType::Object(_))) {
        return;
    }
    let compatible = ctx.next_label("invoker_ref_object_compatible");
    let incompatible = ctx.next_label("invoker_ref_object_incompatible");
    let result = abi::int_result_reg(emitter);
    abi::emit_load_from_address(emitter, result, storage_reg, 0);
    abi::emit_load_from_address(emitter, result, result, 0);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #6");                                  // a boxed object uses Mixed tag six
            emitter.instruction(&format!("b.ne {incompatible}"));               // reject non-object payloads before publishing their slot
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, 6");                                  // a boxed object uses Mixed tag six
            emitter.instruction(&format!("jne {incompatible}"));                // reject non-object payloads before publishing their slot
        }
    }
    abi::emit_jump(emitter, &compatible);
    emitter.label(&incompatible);
    abi::emit_call_label(emitter, "__rt_tagged_reference_argument_error");
    emitter.label(&compatible);
}

/// Rejects direct marker storage whose physical word cannot hold an object pointer.
fn emit_direct_object_ref_layout_guard(
    source_tag_reg: &str,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    if !target_ty.is_some_and(|ty| matches!(ty.codegen_repr(), PhpType::Object(_))) {
        return;
    }
    let compatible = ctx.next_label("invoker_ref_direct_object_compatible");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {source_tag_reg}, #6"));          // direct object reference storage carries descriptor tag six
            emitter.instruction(&format!("b.eq {compatible}"));                 // only an object word matches the callee's raw slot ABI
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {source_tag_reg}, 6"));           // direct object reference storage carries descriptor tag six
            emitter.instruction(&format!("je {compatible}"));                   // only an object word matches the callee's raw slot ABI
        }
    }
    abi::emit_call_label(emitter, "__rt_tagged_reference_argument_error");
    emitter.label(&compatible);
}

/// Distinguishes boxed handles from raw iterable pointers before adapting legacy source tag7.
fn emit_invoker_ref_heap_layout_guard(
    storage_reg: &str,
    source_tag_reg: &str,
    iterable: bool,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    let compatible = ctx.next_label("invoker_ref_heap_layout_compatible");
    let incompatible = ctx.next_label("invoker_ref_heap_layout_incompatible");
    let result = abi::int_result_reg(emitter);
    abi::emit_push_reg_pair(emitter, storage_reg, source_tag_reg);
    abi::emit_load_from_address(emitter, result, storage_reg, 0);
    abi::emit_call_label(emitter, "__rt_heap_kind");
    abi::emit_pop_reg_pair(emitter, storage_reg, source_tag_reg);
    match emitter.target.arch {
        Arch::AArch64 => {
            if iterable {
                emitter.instruction("cmp x0, #2");                              // Iterable stores a raw indexed-array, hash or object pointer
                emitter.instruction(&format!("b.lo {incompatible}"));           // reject boxed handles and non-container storage
                emitter.instruction("cmp x0, #4");                              // the supported iterable heap kinds occupy the range two through four
                emitter.instruction(&format!("b.ls {compatible}"));             // preserve the raw pointer slot without boxing or rebinding it
            } else {
                emitter.instruction("cmp x0, #5");                              // only boxed Mixed handles expose a writable payload at offset eight
                emitter.instruction(&format!("b.eq {compatible}"));             // leave raw Iterable storage untouched on an incompatible call
            }
        }
        Arch::X86_64 => {
            if iterable {
                emitter.instruction("cmp rax, 2");                              // Iterable stores a raw indexed-array, hash or object pointer
                emitter.instruction(&format!("jb {incompatible}"));             // reject boxed handles and non-container storage
                emitter.instruction("cmp rax, 4");                              // the supported iterable heap kinds occupy the range two through four
                emitter.instruction(&format!("jbe {compatible}"));              // preserve the raw pointer slot without boxing or rebinding it
            } else {
                emitter.instruction("cmp rax, 5");                              // only boxed Mixed handles expose a writable payload at offset eight
                emitter.instruction(&format!("je {compatible}"));               // leave raw Iterable storage untouched on an incompatible call
            }
        }
    }
    emitter.label(&incompatible);
    abi::emit_call_label(emitter, "__rt_tagged_reference_argument_error");
    emitter.label(&compatible);
}

/// Pushes a loaded indexed-array element as a by-value callback argument.
fn push_loaded_indexed_array_value_arg(
    source_elem_ty: &PhpType,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    if !matches!(
        source_elem_ty.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return push_loaded_array_element_arg(source_elem_ty, target_ty, emitter, ctx, data);
    }

    let special_label = ctx.next_label("invoker_ref_value");
    let done_label = ctx.next_label("invoker_value_done");
    let result_reg = abi::int_result_reg(emitter);
    let tag_reg = abi::secondary_scratch_reg(emitter);

    abi::emit_load_from_address(emitter, tag_reg, result_reg, 0);
    emit_branch_if_invoker_ref_cell_tag(tag_reg, &special_label, emitter);
    let ordinary_ty = push_loaded_array_element_arg(source_elem_ty, target_ty, emitter, ctx, data);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&special_label);
    let ref_cell_ty = push_loaded_invoker_ref_cell_value_arg(target_ty, emitter, ctx, data);

    emitter.label(&done_label);
    widen_callback_arg_type(&ordinary_ty, &ref_cell_ty)
}

/// Pushes the value inside an invoker reference-cell marker for a by-value parameter.
fn push_loaded_invoker_ref_cell_value_arg(
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    emit_box_loaded_invoker_ref_cell_value_as_mixed(emitter, ctx);
    push_materialized_mixed_hash_value_arg(target_ty, true, emitter, ctx, data)
}

/// Materializes the value referenced by a boxed invoker marker as one owned Mixed cell.
fn emit_box_loaded_invoker_ref_cell_value_as_mixed(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    let result_reg = abi::int_result_reg(emitter);
    let ref_cell_reg = abi::symbol_scratch_reg(emitter);
    let tag_reg = abi::secondary_scratch_reg(emitter);

    // -- unpack the marker and materialize its referenced value --
    abi::emit_load_from_address(emitter, ref_cell_reg, result_reg, 8);
    abi::emit_load_from_address(emitter, tag_reg, result_reg, 16);
    emit_materialize_invoker_ref_cell_value_as_mixed(ref_cell_reg, tag_reg, emitter, ctx);
}

/// Module label of the shared routine that turns a ref-cell payload into an owned Mixed cell.
///
/// Every by-value Mixed argument of every descriptor invoker used to inline this decode (about
/// forty lines per site); the sites now call one global routine instead.
const INVOKER_REF_CELL_VALUE_HELPER: &str = "__elephc_invoker_ref_cell_value";

/// Retains an already boxed Mixed source or boxes one raw ref-cell payload.
///
/// Calls the shared routine: the cell pointer travels in the first raw hash register and the
/// source tag in the second (`x1`/`x2`, `rdi`/`rsi`), the owned Mixed cell comes back in the
/// integer result register. Like the inline sequence it replaced, it clobbers every caller-saved
/// register and preserves the callee-saved scratch registers the invoker body uses.
fn emit_materialize_invoker_ref_cell_value_as_mixed(
    ref_cell_reg: &str,
    source_tag_reg: &str,
    emitter: &mut Emitter,
    _ctx: &mut InvokerEmitContext,
) {
    let (cell_arg, tag_arg, _) = raw_hash_value_regs(emitter);
    if ref_cell_reg == cell_arg && source_tag_reg == tag_arg {
        // already in place
    } else if ref_cell_reg == tag_arg || source_tag_reg == cell_arg {
        // the two moves would overwrite each other's source: go through the stack
        abi::emit_push_reg_pair(emitter, ref_cell_reg, source_tag_reg);
        abi::emit_pop_reg_pair(emitter, cell_arg, tag_arg);
    } else {
        if ref_cell_reg != cell_arg {
            abi::emit_reg_move(emitter, cell_arg, ref_cell_reg);
        }
        if source_tag_reg != tag_arg {
            abi::emit_reg_move(emitter, tag_arg, source_tag_reg);
        }
    }
    abi::emit_call_label(emitter, INVOKER_REF_CELL_VALUE_HELPER);
}

/// Emits the shared ref-cell materialization routine once per module.
///
/// The body is the former per-site sequence, run in its own frame (the call would otherwise
/// leave the x86_64 stack misaligned for the boxing calls inside it).
fn ensure_invoker_ref_cell_value_helper(emitter: &mut Emitter, data: &mut DataSection) {
    if !data.claim_shared_helper(INVOKER_REF_CELL_VALUE_HELPER) {
        return;
    }
    let (cell_arg, tag_arg, _) = raw_hash_value_regs(emitter);
    let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 0);
    let mut ctx = InvokerEmitContext::new(
        INVOKER_REF_CELL_VALUE_HELPER, owners, false, false, Vec::new(), emitter.target);
    let scope = emitter.begin_out_of_line();
    emitter.blank();
    emitter.comment("shared invoker ref-cell value materialization");
    emitter.raw(".align 2");
    emitter.label_global(INVOKER_REF_CELL_VALUE_HELPER);
    abi::emit_frame_prologue(emitter, 16);
    emit_materialize_invoker_ref_cell_value_inline(cell_arg, tag_arg, emitter, &mut ctx);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
    emitter.end_out_of_line(scope);
}

/// Inline form of the ref-cell materialization: retains a boxed Mixed source or boxes the payload.
fn emit_materialize_invoker_ref_cell_value_inline(
    ref_cell_reg: &str,
    source_tag_reg: &str,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    let result_reg = abi::int_result_reg(emitter);
    let lo_reg = abi::tertiary_scratch_reg(emitter);
    let hi_reg = match emitter.target.arch {
        Arch::AArch64 => "x12",
        Arch::X86_64 => "rdx",
    };
    let mixed_label = ctx.next_label("invoker_ref_mixed");
    let string_hi_label = ctx.next_label("invoker_ref_string_hi");
    let box_label = ctx.next_label("invoker_ref_box");
    let done_label = ctx.next_label("invoker_ref_materialized");
    let ordinary_label = ctx.next_label("invoker_ref_not_tagged_scalar");

    abi::emit_load_from_address(emitter, lo_reg, ref_cell_reg, 0);
    abi::emit_load_int_immediate(emitter, hi_reg, 0);
    crate::codegen_support::callable_invoker_args::emit_tagged_scalar_ref_source(
        emitter, source_tag_reg, ref_cell_reg, &box_label, &ordinary_label,
    );
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #7", source_tag_reg));        // detect an already-boxed Mixed value in the reference cell
            emitter.instruction(&format!("b.eq {}", mixed_label));              // retain the existing Mixed cell instead of nesting it
            abi::emit_load_int_immediate(emitter, hi_reg, 0);
            emitter.instruction(&format!("cmp {}, #1", source_tag_reg));        // is the referenced value a string (runtime tag 1)?
            emitter.instruction(&format!("b.eq {}", string_hi_label));          // strings also need the high length word loaded
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, 7", source_tag_reg));         // detect an already-boxed Mixed value in the reference cell
            emitter.instruction(&format!("je {}", mixed_label));                // retain the existing Mixed cell instead of nesting it
            abi::emit_load_int_immediate(emitter, hi_reg, 0);
            emitter.instruction(&format!("cmp {}, 1", source_tag_reg));         // is the referenced value a string (runtime tag 1)?
            emitter.instruction(&format!("je {}", string_hi_label));            // strings also need the high length word loaded
        }
    }
    abi::emit_jump(emitter, &box_label);
    emitter.label(&string_hi_label);
    abi::emit_load_from_address(emitter, hi_reg, ref_cell_reg, 8);
    emitter.label(&box_label);
    emit_box_runtime_payload_as_mixed(emitter, source_tag_reg, lo_reg, hi_reg);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&mixed_label);
    emitter.instruction(&format!("mov {}, {}", result_reg, lo_reg));            // reuse the referenced Mixed cell without adding a wrapper layer
    abi::emit_incref_if_refcounted(emitter, &PhpType::Mixed);
    emitter.label(&done_label);
}

/// Branches when a boxed Mixed argument is an invoker ref-cell marker.
fn emit_branch_if_invoker_ref_cell_tag(tag_reg: &str, label: &str, emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(                                                // compare the value tag against the invoker ref-cell marker
                &format!("cmp {}, #{}", tag_reg, INVOKER_ARG_REF_CELL_TAG)
            );
            emitter.instruction(&format!("b.eq {}", label));                    // take the ref-cell path when the marker tag matches
        }
        Arch::X86_64 => {
            emitter.instruction(                                                // compare the value tag against the invoker ref-cell marker
                &format!("cmp {}, {}", tag_reg, INVOKER_ARG_REF_CELL_TAG)
            );
            emitter.instruction(&format!("je {}", label));                      // take the ref-cell path when the marker tag matches
        }
    }
}

/// Branches when the raw hash lookup value carries the requested runtime tag.
fn emit_branch_if_hash_value_tag(
    raw_tag_reg: &str,
    tag: u8,
    label: &str,
    emitter: &mut Emitter,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #{}", raw_tag_reg, tag));     // compare the raw hash value tag against the requested tag
            emitter.instruction(&format!("b.eq {}", label));                    // branch when the hash value carries that tag
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, {}", raw_tag_reg, tag));      // compare the raw hash value tag against the requested tag
            emitter.instruction(&format!("je {}", label));                      // branch when the hash value carries that tag
        }
    }
}

/// Branches when a hash value is a boxed Mixed invoker ref-cell marker.
fn emit_branch_if_boxed_invoker_ref_cell(
    raw_lo_reg: &str,
    raw_tag_reg: &str,
    label: &str,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    let not_boxed_label = ctx.next_label("hash_invoker_ref_not_boxed");
    let marker_tag_reg = abi::temp_int_reg(emitter.target);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {}, #7", raw_tag_reg));           // is the hash value a boxed Mixed pointer (tag 7)?
            emitter.instruction(&format!("b.ne {}", not_boxed_label));          // only boxed values can hide a ref-cell marker
            abi::emit_load_from_address(emitter, marker_tag_reg, raw_lo_reg, 0);
            emitter.instruction(&format!(                                       // does the boxed cell carry the invoker ref-cell marker tag?
                "cmp {}, #{}",
                marker_tag_reg, INVOKER_ARG_REF_CELL_TAG
            ));
            emitter.instruction(&format!("b.eq {}", label));                    // take the ref-cell path when the marker tag matches
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, 7", raw_tag_reg));            // is the hash value a boxed Mixed pointer (tag 7)?
            emitter.instruction(&format!("jne {}", not_boxed_label));           // only boxed values can hide a ref-cell marker
            abi::emit_load_from_address(emitter, marker_tag_reg, raw_lo_reg, 0);
            emitter.instruction(&format!(                                       // does the boxed cell carry the invoker ref-cell marker tag?
                "cmp {}, {}",
                marker_tag_reg, INVOKER_ARG_REF_CELL_TAG
            ));
            emitter.instruction(&format!("je {}", label));                      // take the ref-cell path when the marker tag matches
        }
    }
    emitter.label(&not_boxed_label);
}

/// Recognizes an ordinary PHP reference held inside a boxed hash value.
fn emit_branch_if_boxed_php_reference_cell(
    raw_lo_reg: &str,
    raw_tag_reg: &str,
    label: &str,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    let done = ctx.next_label("hash_php_reference_not_boxed");
    let tag = abi::temp_int_reg(emitter.target);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {raw_tag_reg}, #7"));             // only boxed hash values can hide references
            emitter.instruction(&format!("b.ne {done}"));                       // leave other values on the ordinary path
            abi::emit_load_from_address(emitter, tag, raw_lo_reg, 0);
            emitter.instruction(&format!("cmp {tag}, #11"));                    // check the inner boxed reference marker
            emitter.instruction(&format!("b.eq {label}"));                      // forward the live managed cell
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {raw_tag_reg}, 7"));              // only boxed hash values can hide references
            emitter.instruction(&format!("jne {done}"));                        // leave other values on the ordinary path
            abi::emit_load_from_address(emitter, tag, raw_lo_reg, 0);
            emitter.instruction(&format!("cmp {tag}, 11"));                     // check the inner boxed reference marker
            emitter.instruction(&format!("je {label}"));                        // forward the live managed cell
        }
    }
    emitter.label(&done);
}

/// Recognizes an indexed-style persistent reference wrapper held in a hash bucket.
fn emit_branch_if_boxed_persistent_reference(
    raw_lo_reg: &str, raw_tag_reg: &str, label: &str,
    emitter: &mut Emitter, ctx: &mut InvokerEmitContext,
) {
    let done = ctx.next_label("hash_persistent_reference_not_boxed");
    let tag = abi::temp_int_reg(emitter.target);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {raw_tag_reg}, #7"));             // only boxed hash values can hold a persistent wrapper
            emitter.instruction(&format!("b.ne {done}"));                       // preserve ordinary hash value handling
            abi::emit_load_from_address(emitter, tag, raw_lo_reg, 0);
            emitter.instruction(&format!("cmp {tag}, #7"));                     // check the inner wrapper tag
            emitter.instruction(&format!("b.ne {done}"));                       // leave unrelated boxes on the ordinary path
            abi::emit_load_from_address(emitter, tag, raw_lo_reg, 16);
            emitter.instruction(&format!("cmp {tag}, #1"));                     // flag one denotes a persistent reference
            emitter.instruction(&format!("b.eq {label}"));                      // forward its original writable storage
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {raw_tag_reg}, 7"));              // only boxed hash values can hold a persistent wrapper
            emitter.instruction(&format!("jne {done}"));                        // preserve ordinary hash value handling
            abi::emit_load_from_address(emitter, tag, raw_lo_reg, 0);
            emitter.instruction(&format!("cmp {tag}, 7"));                      // check the inner wrapper tag
            emitter.instruction(&format!("jne {done}"));                        // leave unrelated boxes on the ordinary path
            abi::emit_load_from_address(emitter, tag, raw_lo_reg, 16);
            emitter.instruction(&format!("cmp {tag}, 1"));                      // flag one denotes a persistent reference
            emitter.instruction(&format!("je {label}"));                        // forward its original writable storage
        }
    }
    emitter.label(&done);
}

/// Extracts ref-cell pointer and source tag from a boxed Mixed invoker marker.
fn load_boxed_invoker_ref_cell_to_raw_regs(
    raw_lo_reg: &str,
    raw_hi_reg: &str,
    emitter: &mut Emitter,
) {
    let marker_reg = abi::temp_int_reg(emitter.target);
    emitter.instruction(&format!("mov {}, {}", marker_reg, raw_lo_reg));        // stash the marker pointer before overwriting the raw registers
    abi::emit_load_from_address(emitter, raw_lo_reg, marker_reg, 8);
    abi::emit_load_from_address(emitter, raw_hi_reg, marker_reg, 16);
}

/// Coerces and pushes a loaded indexed-array element as a call argument.
/// Typed object parameters borrow the argument container's owner, just as native direct calls do.
fn push_loaded_array_element_arg(
    source_elem_ty: &PhpType,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let (pushed_ty, boxed_to_mixed) =
        owned_value_args::coerce(emitter, ctx, data, source_elem_ty, target_ty);
    if !boxed_to_mixed {
        abi::emit_incref_if_refcounted(emitter, &pushed_ty);
    }
    abi::emit_push_result_value(emitter, &pushed_ty);
    pushed_ty
}

/// Allocates a stable by-reference heap cell for the current result and pushes its address.
fn push_current_result_ref_arg_address(
    source_ty: &PhpType,
    target_ty: Option<&PhpType>,
    owner_index: usize,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let (pushed_ty, boxed_to_mixed) =
        owned_value_args::coerce(emitter, ctx, data, source_ty, target_ty);
    if !boxed_to_mixed && pushed_ty != PhpType::Str {
        abi::emit_incref_if_refcounted(emitter, &pushed_ty);
    }
    abi::emit_push_result_value(emitter, &pushed_ty);
    reference_args::push_owned_cell(emitter, ctx, owner_index, &pushed_ty);
    PhpType::Int
}

/// Stores a just-pushed value into a heap reference cell.
fn store_pushed_value_to_ref_cell(emitter: &mut Emitter, cell_reg: &str, val_ty: &PhpType) {
    let temp_reg = abi::temp_int_reg(emitter.target);
    match val_ty.codegen_repr() {
        PhpType::Bool
        | PhpType::False
        | PhpType::Int
        | PhpType::Callable
        | PhpType::Pointer(_)
        | PhpType::Buffer(_)
        | PhpType::Packed(_)
        | PhpType::Narrow(_) => {
            abi::emit_pop_reg(emitter, temp_reg);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 0);
            abi::emit_store_zero_to_address(emitter, cell_reg, 8);
        }
        PhpType::Float => {
            abi::emit_pop_float_reg(emitter, abi::float_result_reg(emitter));
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("fmov x10, d0");                        // move the float payload into an integer register for the store
                    abi::emit_store_to_address(emitter, "x10", cell_reg, 0);
                }
                Arch::X86_64 => {
                    emitter.instruction("movq r10, xmm0");                      // move the float payload into an integer register for the store
                    abi::emit_store_to_address(emitter, "r10", cell_reg, 0);
                }
            }
            abi::emit_load_int_immediate(emitter, temp_reg, 2);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 8);
        }
        PhpType::Str | PhpType::TaggedScalar => {
            let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
            abi::emit_pop_reg_pair(emitter, ptr_reg, len_reg);
            abi::emit_store_to_address(emitter, ptr_reg, cell_reg, 0);
            abi::emit_store_to_address(emitter, len_reg, cell_reg, 8);
        }
        PhpType::Mixed | PhpType::DeclaredCallable | PhpType::Union(_) | PhpType::Iterable => {
            abi::emit_pop_reg(emitter, temp_reg);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 0);
            abi::emit_load_int_immediate(emitter, temp_reg, 7);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 8);
        }
        PhpType::Array(_) => {
            abi::emit_pop_reg(emitter, temp_reg);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 0);
            abi::emit_load_int_immediate(emitter, temp_reg, 4);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 8);
        }
        PhpType::AssocArray { .. } => {
            abi::emit_pop_reg(emitter, temp_reg);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 0);
            abi::emit_load_int_immediate(emitter, temp_reg, 5);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 8);
        }
        PhpType::Object(_) => {
            abi::emit_pop_reg(emitter, temp_reg);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 0);
            abi::emit_load_int_immediate(emitter, temp_reg, 6);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 8);
        }
        PhpType::Resource(_) => {
            abi::emit_pop_reg(emitter, temp_reg);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 0);
            abi::emit_load_int_immediate(emitter, temp_reg, 9);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 8);
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_pop_reg(emitter, temp_reg);
            abi::emit_store_to_address(emitter, temp_reg, cell_reg, 0);
            abi::emit_store_zero_to_address(emitter, cell_reg, 8);
        }
    }
}

/// Rejects a raw argument container no signature binding can accept.
///
/// ONE walk, in the container's own insertion order, classifying every entry exactly once. The
/// order is the whole point: PHP reports the FIRST entry it cannot bind, so a sweep that went
/// parameter by parameter and probed the container reported the wrong one of two errors whenever
/// both were present. Every rule is still checked BEFORE the first argument is staged, because a
/// throw after that would have to unwind past half-filled argument owner slots and a temporary
/// stack that already carries pushed values.
///
/// The three rules, each raised at the offending entry:
/// - An integer key that follows any string key is
///   `Cannot use positional argument after named argument`.
/// - A string key naming a visible regular parameter whose own positional key ALREADY arrived is
///   `Named parameter $<name> overwrites previous argument`. Binding takes the name and would
///   otherwise drop the positional entry without a word. "Already arrived" is literal: a
///   positional key that comes LATER is the ordering error above, and PHP reports that instead.
/// - A string key no visible regular parameter declares is `Unknown named parameter $<name>`,
///   unless the callee's variadic collector can actually take it. A collector whose storage is
///   dynamic keeps those entries: its tail collector copies every unconsumed name into the
///   variadic hash. A collector with static indexed storage cannot hold a string key at all, so
///   the call FAILS CLOSED with the PHP-visible diagnostic rather than being handed a hash block
///   its frame would read as an indexed array. See
///   [`variadic_collector_accepts_named_entries`].
///
/// "Its own positional key already arrived" is answered by re-walking the container from the
/// start up to the entry being classified and looking for that one integer key, not by a bitset:
/// a bitset would have to fix a width, and a width is a semantic limit on how long a signature
/// may be before the rule quietly stops applying. The rescan is quadratic in the number of
/// entries and allocation-free, which is the right trade for a check that runs once per call,
/// only for a container that actually carries a name, and only up to the first name that matches
/// a declared parameter.
///
/// The container register (`x20`/`r13`) and the actual-argument count (`x21`/`r14`) are read but
/// never written, so the marshalling that follows still sees exactly what it computed.
fn emit_reject_invalid_named_arguments(
    hash_base_reg: &str,
    sig: &FunctionSig,
    shape: &InvokerParamShape,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) {
    // Scratch frame, 16-byte aligned so every call below keeps the stack ABI.
    const SCRATCH_BYTES: usize = 64;
    const CURSOR_OFF: usize = 0;
    const KEY_PTR_OFF: usize = 8;
    const KEY_LEN_OFF: usize = 16;
    const NAMED_SEEN_OFF: usize = 24;
    /// Cursor the CURRENT entry was fetched with, which bounds the prefix rescan.
    const ENTRY_CURSOR_OFF: usize = 32;
    /// Cursor of the prefix rescan itself, kept apart from the outer walk's own cursor.
    const SCAN_CURSOR_OFF: usize = 40;
    /// Visible regular parameter index the current name matched, the key the rescan looks for.
    const MATCH_INDEX_OFF: usize = 48;

    let loop_label = ctx.next_label("invoker_named_scan_loop");
    let numeric_label = ctx.next_label("invoker_named_scan_numeric");
    let ordered_label = ctx.next_label("invoker_named_scan_ordered");
    let collision_label = ctx.next_label("invoker_named_scan_collision");
    let rescan_label = ctx.next_label("invoker_named_scan_rescan");
    let next_label = ctx.next_label("invoker_named_scan_next");
    let done_label = ctx.next_label("invoker_named_scan_done");
    let alias_labels: Vec<String> = (0..shape.visible_regular)
        .map(|index| ctx.next_label(&format!("invoker_named_scan_alias_{index}")))
        .collect();
    let stack_reg = match emitter.target.arch {
        Arch::AArch64 => "sp",
        Arch::X86_64 => "rsp",
    };

    abi::emit_reserve_temporary_stack(emitter, SCRATCH_BYTES);
    for offset in [CURSOR_OFF, NAMED_SEEN_OFF] {
        abi::emit_store_zero_to_address(emitter, stack_reg, offset);
    }

    emitter.label(&loop_label);
    emit_named_scan_fetch_entry(
        hash_base_reg,
        stack_reg,
        NamedScanEntrySlots {
            cursor_off: CURSOR_OFF,
            entry_cursor_off: ENTRY_CURSOR_OFF,
            key_ptr_off: KEY_PTR_OFF,
            key_len_off: KEY_LEN_OFF,
        },
        &done_label,
        &numeric_label,
        emitter,
    );

    // -- string key: it binds a declared name, feeds the variadic tail, or is refused --
    emit_named_scan_mark_named_seen(stack_reg, NAMED_SEEN_OFF, emitter);
    for index in 0..shape.visible_regular {
        let Some((param_name, _)) = sig.params.get(index) else { continue };
        let Some(matched) = alias_labels.get(index) else { continue };
        emit_branch_if_key_matches_param(
            param_name, KEY_PTR_OFF, KEY_LEN_OFF, matched, emitter, data,
        );
    }
    if !variadic_collector_accepts_named_entries(sig) {
        emit_named_scan_key_pair_to_args(KEY_PTR_OFF, KEY_LEN_OFF, emitter);
        abi::emit_call_label(emitter, "__rt_throw_unknown_named_parameter");
    }
    abi::emit_jump(emitter, &next_label);

    // -- a matched name records WHICH parameter it named, then asks for its positional twin --
    for (index, alias_label) in alias_labels.iter().enumerate() {
        emitter.label(alias_label);
        emit_named_scan_record_matched_index(
            stack_reg, MATCH_INDEX_OFF, index, &collision_label, emitter,
        );
    }

    // -- a declared name collides only with a positional key this walk already passed --
    if !alias_labels.is_empty() {
        emitter.label(&collision_label);
        emit_named_scan_prefix_positional_probe(
            hash_base_reg,
            stack_reg,
            NamedScanProbeSlots {
                entry_cursor_off: ENTRY_CURSOR_OFF,
                scan_cursor_off: SCAN_CURSOR_OFF,
                match_index_off: MATCH_INDEX_OFF,
                key_ptr_off: KEY_PTR_OFF,
                key_len_off: KEY_LEN_OFF,
            },
            &rescan_label,
            &next_label,
            emitter,
        );
    }

    // -- integer key: legal only before the first name, and nothing to remember when it is --
    emitter.label(&numeric_label);
    emit_named_scan_reject_positional_after_named(NAMED_SEEN_OFF, &ordered_label, emitter);

    emitter.label(&next_label);
    abi::emit_jump(emitter, &loop_label);
    emitter.label(&done_label);
    abi::emit_release_temporary_stack(emitter, SCRATCH_BYTES);
}

/// Scratch slots the per-entry fetch reads and writes.
struct NamedScanEntrySlots {
    /// Cursor the next fetch resumes from.
    cursor_off: usize,
    /// Cursor the current entry was fetched WITH, saved before the fetch overwrites it.
    entry_cursor_off: usize,
    /// Current entry key pointer, or its integer key value.
    key_ptr_off: usize,
    /// Current entry key byte length, `-1` for an integer key.
    key_len_off: usize,
}

/// Scratch slots the prefix rescan reads and writes.
struct NamedScanProbeSlots {
    /// Upper bound of the rescan: the cursor the classified entry was fetched with.
    entry_cursor_off: usize,
    /// The rescan's own cursor.
    scan_cursor_off: usize,
    /// Integer key the rescan is looking for.
    match_index_off: usize,
    /// Classified entry key pointer, reloaded for the refusal message.
    key_ptr_off: usize,
    /// Classified entry key byte length, reloaded for the refusal message.
    key_len_off: usize,
}

/// Advances the container walk by one entry and saves that entry's key in the scratch frame.
///
/// The cursor the fetch STARTS from is saved first, because that value is what bounds a later
/// prefix rescan: re-walking from `0` and stopping once the rescan's own cursor reaches it visits
/// exactly the entries before this one. `__rt_hash_iter_next_value` is a pure read, so the second walk
/// over an unmodified container reproduces the first walk's cursor sequence exactly.
///
/// Leaves through `done_label` at the `-1` end sentinel and through `numeric_label` when the
/// entry carries an integer key, which `__rt_hash_iter_next_value` marks with a `-1` key length and
/// reports through the key-pointer register.
fn emit_named_scan_fetch_entry(
    hash_base_reg: &str,
    stack_reg: &str,
    slots: NamedScanEntrySlots,
    done_label: &str,
    numeric_label: &str,
    emitter: &mut Emitter,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x0, {}", hash_base_reg));         // pass the argument hash to the entry walk
            abi::emit_load_temporary_stack_slot(emitter, "x1", slots.cursor_off);
            abi::emit_store_to_address(emitter, "x1", stack_reg, slots.entry_cursor_off);
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
            emitter.instruction("cmn x0, #1");                                  // did the iterator return the -1 end sentinel?
            emit_named_scan_branch(emitter, true, done_label);
            abi::emit_store_to_address(emitter, "x0", stack_reg, slots.cursor_off);
            abi::emit_store_to_address(emitter, "x1", stack_reg, slots.key_ptr_off);
            abi::emit_store_to_address(emitter, "x2", stack_reg, slots.key_len_off);
            emitter.instruction("cmn x2, #1");                                  // key length -1 marks a positional integer key
            emit_named_scan_branch(emitter, true, numeric_label);
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rdi, {}", hash_base_reg));        // pass the argument hash to the entry walk
            abi::emit_load_temporary_stack_slot(emitter, "rsi", slots.cursor_off);
            abi::emit_store_to_address(emitter, "rsi", stack_reg, slots.entry_cursor_off);
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
            emitter.instruction("cmp rax, -1");                                 // did the iterator return the -1 end sentinel?
            emit_named_scan_branch(emitter, true, done_label);
            abi::emit_store_to_address(emitter, "rax", stack_reg, slots.cursor_off);
            abi::emit_store_to_address(emitter, "rdi", stack_reg, slots.key_ptr_off);
            abi::emit_store_to_address(emitter, "rdx", stack_reg, slots.key_len_off);
            emitter.instruction("cmp rdx, -1");                                 // key length -1 marks a positional integer key
            emit_named_scan_branch(emitter, true, numeric_label);
        }
    }
}

/// Emits one conditional branch that reaches any label this walk can emit.
///
/// AArch64 `b.eq`/`b.ne` carry a +/-1 MiB displacement, and this walk emits a comparison and an
/// alias block for every declared parameter, so a long enough signature moves its own labels out
/// of that range. Inverting the condition over an unconditional `b` restores the +/-128 MiB
/// range, the detour `abi::emit_branch_if_int_result_nonzero` takes for the same reason. An
/// x86_64 `jcc` is already a rel32 branch and needs no detour.
fn emit_named_scan_branch(emitter: &mut Emitter, on_equal: bool, label: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            let skip = if on_equal { "b.ne 1f" } else { "b.eq 1f" };
            emitter.instruction(skip);                                          // fall through when this branch is not taken
            emitter.instruction(&format!("b {}", label));                       // branch with the wider unconditional range
            emitter.label("1");
        }
        Arch::X86_64 => {
            let taken = if on_equal { "je" } else { "jne" };
            emitter.instruction(&format!("{} {}", taken, label));               // take the branch the compared flags select
        }
    }
}

/// Records that a name has been seen, which closes the container to further positional entries.
fn emit_named_scan_mark_named_seen(stack_reg: &str, named_seen_off: usize, emitter: &mut Emitter) {
    let flag_reg = match emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    };
    abi::emit_load_int_immediate(emitter, flag_reg, 1);
    abi::emit_store_to_address(emitter, flag_reg, stack_reg, named_seen_off);
}

/// Loads the saved key pointer and byte length into the two name-taking helpers' argument pair.
fn emit_named_scan_key_pair_to_args(key_ptr_off: usize, key_len_off: usize, emitter: &mut Emitter) {
    let name_reg = abi::int_arg_reg_name(emitter.target, 0);
    let len_reg = abi::int_arg_reg_name(emitter.target, 1);
    abi::emit_load_temporary_stack_slot(emitter, name_reg, key_ptr_off);
    abi::emit_load_temporary_stack_slot(emitter, len_reg, key_len_off);
}

/// Saves the visible regular index a name matched, then hands over to the shared rescan.
///
/// One block per parameter, three instructions each, instead of one rescan per parameter: the
/// index is the only thing the rescan needs from the match, so it travels through the frame.
fn emit_named_scan_record_matched_index(
    stack_reg: &str,
    match_index_off: usize,
    index: usize,
    collision_label: &str,
    emitter: &mut Emitter,
) {
    let index_reg = match emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    };
    abi::emit_load_int_immediate(emitter, index_reg, index as i64);
    abi::emit_store_to_address(emitter, index_reg, stack_reg, match_index_off);
    abi::emit_jump(emitter, collision_label);
}

/// Refuses the matched name when its own positional key already arrived earlier in the container.
///
/// Re-walks the container from the start and stops as soon as its cursor reaches the one the
/// classified entry was fetched with, so only STRICTLY EARLIER entries are examined. That bound
/// is what keeps the precedence right: a positional key that arrives LATER is the ordering
/// refusal, reported when the outer walk reaches it, not a collision reported here.
///
/// Falls through to `skip_label` when no earlier entry carries the matching integer key.
fn emit_named_scan_prefix_positional_probe(
    hash_base_reg: &str,
    stack_reg: &str,
    slots: NamedScanProbeSlots,
    rescan_label: &str,
    skip_label: &str,
    emitter: &mut Emitter,
) {
    abi::emit_store_zero_to_address(emitter, stack_reg, slots.scan_cursor_off);
    emitter.label(rescan_label);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(emitter, "x1", slots.scan_cursor_off);
            abi::emit_load_temporary_stack_slot(emitter, "x9", slots.entry_cursor_off);
            emitter.instruction("cmp x1, x9");                                  // has the rescan reached the entry being classified?
            emit_named_scan_branch(emitter, true, skip_label);
            emitter.instruction(&format!("mov x0, {}", hash_base_reg));         // pass the argument hash to the prefix walk
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
            emitter.instruction("cmn x0, #1");                                  // did the prefix walk end before that entry?
            emit_named_scan_branch(emitter, true, skip_label);
            abi::emit_store_to_address(emitter, "x0", stack_reg, slots.scan_cursor_off);
            emitter.instruction("cmn x2, #1");                                  // key length -1 marks a positional integer key
            emit_named_scan_branch(emitter, false, rescan_label);
            abi::emit_load_temporary_stack_slot(emitter, "x9", slots.match_index_off);
            emitter.instruction("cmp x1, x9");                                  // is this the position the matched name also binds?
            emit_named_scan_branch(emitter, false, rescan_label);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(emitter, "rsi", slots.scan_cursor_off);
            abi::emit_load_temporary_stack_slot(emitter, "r10", slots.entry_cursor_off);
            emitter.instruction("cmp rsi, r10");                                // has the rescan reached the entry being classified?
            emit_named_scan_branch(emitter, true, skip_label);
            emitter.instruction(&format!("mov rdi, {}", hash_base_reg));        // pass the argument hash to the prefix walk
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
            emitter.instruction("cmp rax, -1");                                 // did the prefix walk end before that entry?
            emit_named_scan_branch(emitter, true, skip_label);
            abi::emit_store_to_address(emitter, "rax", stack_reg, slots.scan_cursor_off);
            emitter.instruction("cmp rdx, -1");                                 // key length -1 marks a positional integer key
            emit_named_scan_branch(emitter, false, rescan_label);
            abi::emit_load_temporary_stack_slot(emitter, "r10", slots.match_index_off);
            emitter.instruction("cmp rdi, r10");                                // is this the position the matched name also binds?
            emit_named_scan_branch(emitter, false, rescan_label);
        }
    }
    emit_named_scan_key_pair_to_args(slots.key_ptr_off, slots.key_len_off, emitter);
    abi::emit_call_label(emitter, "__rt_throw_named_parameter_overwrite");
    abi::emit_jump(emitter, skip_label);
}

/// Refuses an integer key that arrives after a name, the way PHP refuses it.
///
/// A legal integer key needs nothing recorded: the prefix rescan reads the container itself when
/// a later name asks whether its own position already arrived.
fn emit_named_scan_reject_positional_after_named(
    named_seen_off: usize,
    ordered_label: &str,
    emitter: &mut Emitter,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(emitter, "x9", named_seen_off);
            emitter.instruction("cmp x9, #0");                                  // has any name been seen in this container yet?
            emit_named_scan_branch(emitter, true, ordered_label);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(emitter, "r10", named_seen_off);
            emitter.instruction("test r10, r10");                               // has any name been seen in this container yet?
            emit_named_scan_branch(emitter, true, ordered_label);
        }
    }
    abi::emit_call_label(emitter, "__rt_throw_positional_after_named");
    emitter.label(ordered_label);
}

/// Branches to `matched_label` when the saved string key spells one declared parameter name.
///
/// The sibling of `emit_skip_if_key_matches_param`, which reads the variadic collector's own
/// fixed scratch offsets. This one takes them, because the two walks size their frames
/// differently and a shared constant would tie them together for no reason.
///
/// The taken branch goes through `emit_named_scan_branch`: one of these is emitted per declared
/// parameter, so the distance to `matched_label` grows with the signature and a bare AArch64
/// `b.ne` would eventually not reach it.
fn emit_branch_if_key_matches_param(
    param_name: &str,
    key_ptr_off: usize,
    key_len_off: usize,
    matched_label: &str,
    emitter: &mut Emitter,
    data: &mut DataSection,
) {
    let (key_label, key_len) = data.add_string(param_name.as_bytes());
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(emitter, "x1", key_ptr_off);
            abi::emit_load_temporary_stack_slot(emitter, "x2", key_len_off);
            abi::emit_symbol_address(emitter, "x3", &key_label);
            abi::emit_load_int_immediate(emitter, "x4", key_len as i64);
            abi::emit_call_label(emitter, "__rt_hash_key_eq");
            emitter.instruction("cmp x0, #0");                                  // did __rt_hash_key_eq report a name match?
            emit_named_scan_branch(emitter, false, matched_label);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(emitter, "rdi", key_ptr_off);
            abi::emit_load_temporary_stack_slot(emitter, "rsi", key_len_off);
            abi::emit_symbol_address(emitter, "rdx", &key_label);
            abi::emit_load_int_immediate(emitter, "rcx", key_len as i64);
            abi::emit_call_label(emitter, "__rt_hash_key_eq");
            emitter.instruction("test rax, rax");                               // did __rt_hash_key_eq report a name match?
            emit_named_scan_branch(emitter, false, matched_label);
        }
    }
}

/// Probes the argument hash for one positional integer key, keeping only the found flag.
fn emit_numeric_hash_probe(hash_base_reg: &str, numeric_idx: usize, emitter: &mut Emitter) {
    let key_ptr_reg = abi::int_arg_reg_name(emitter.target, 1);
    let key_len_reg = abi::int_arg_reg_name(emitter.target, 2);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("mov x0, {}", hash_base_reg)), // pass the descriptor hash as the probe subject
        Arch::X86_64 => emitter.instruction(&format!("mov rdi, {}", hash_base_reg)), // pass the descriptor hash as the probe subject
    }
    abi::emit_load_int_immediate(emitter, key_ptr_reg, numeric_idx as i64);
    abi::emit_load_int_immediate(emitter, key_len_reg, -1);
    abi::emit_call_label(emitter, "__rt_hash_get");
}

/// Probes the argument hash for one parameter name, keeping only the found flag.
fn emit_named_hash_probe(
    hash_base_reg: &str,
    key_label: &str,
    key_len: usize,
    emitter: &mut Emitter,
) {
    let key_ptr_reg = abi::int_arg_reg_name(emitter.target, 1);
    let key_len_reg = abi::int_arg_reg_name(emitter.target, 2);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("mov x0, {}", hash_base_reg)), // pass the descriptor hash as the probe subject
        Arch::X86_64 => emitter.instruction(&format!("mov rdi, {}", hash_base_reg)), // pass the descriptor hash as the probe subject
    }
    abi::emit_symbol_address(emitter, key_ptr_reg, key_label);
    abi::emit_load_int_immediate(emitter, key_len_reg, key_len as i64);
    abi::emit_call_label(emitter, "__rt_hash_get");
}

/// Looks up a named or numeric associative argument.
///
/// The name is probed first, although validation has already rejected containers that carry
/// both the matching named key and its positional key as a catchable `Error`.
fn emit_hash_lookup_for_param_or_index(
    hash_base_reg: &str,
    param_name: Option<&str>,
    numeric_idx: usize,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) {
    let found_label = param_name.map(|_| ctx.next_label("invoker_assoc_key_found"));

    if let Some(name) = param_name {
        // -- try the declared parameter name as a string key --
        let (key_label, key_len) = data.add_string(name.as_bytes());
        emit_named_hash_probe(hash_base_reg, &key_label, key_len, emitter);
        if let Some(found_label) = &found_label {
            abi::emit_branch_if_int_result_nonzero(emitter, found_label);
        }
    }

    // -- fall back to the positional numeric key --
    emit_numeric_hash_probe(hash_base_reg, numeric_idx, emitter);
    if let Some(found_label) = found_label {
        emitter.label(&found_label);
    }
}

/// Pushes a loaded hash value as a by-value argument.
fn push_loaded_hash_value_arg(
    source_elem_ty: &PhpType,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    if matches!(
        source_elem_ty.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return push_loaded_mixed_hash_value_arg(target_ty, emitter, ctx, data);
    }
    materialize_hash_value_to_result(emitter, source_elem_ty);
    push_loaded_array_element_arg(source_elem_ty, target_ty, emitter, ctx, data)
}

/// Pushes a loaded hash value as a by-reference argument.
fn push_loaded_hash_value_ref_arg(
    source_elem_ty: &PhpType,
    target_ty: Option<&PhpType>,
    owner_index: usize,
    sig: &FunctionSig,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    if matches!(
        source_elem_ty.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return push_loaded_mixed_hash_value_ref_arg(target_ty, owner_index, sig, emitter, ctx, data);
    }
    warn_hash_ref_temporary_preserving_value(emitter, ctx, data, sig, owner_index);
    materialize_hash_value_to_result(emitter, source_elem_ty);
    push_current_result_ref_arg_address(source_elem_ty, target_ty, owner_index, emitter, ctx, data)
}

/// Pushes a Mixed hash value as a by-value argument, honoring invoker ref markers.
fn push_loaded_mixed_hash_value_arg(
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let direct_marker_label = ctx.next_label("hash_invoker_ref_value_direct");
    let boxed_marker_label = ctx.next_label("hash_invoker_ref_value_boxed");
    let ordinary_label = ctx.next_label("hash_invoker_ref_value_ordinary");
    let ordinary_boxed_label = ctx.next_label("hash_invoker_ref_value_ordinary_boxed");
    let ordinary_raw_label = ctx.next_label("hash_invoker_ref_value_ordinary_raw");
    let done_label = ctx.next_label("hash_invoker_ref_value_done");
    let (raw_lo_reg, raw_hi_reg, raw_tag_reg) = raw_hash_value_regs(emitter);

    emit_branch_if_invoker_ref_cell_tag(raw_tag_reg, &direct_marker_label, emitter);
    emit_branch_if_boxed_invoker_ref_cell(
        raw_lo_reg,
        raw_tag_reg,
        &boxed_marker_label,
        emitter,
        ctx,
    );
    abi::emit_jump(emitter, &ordinary_label);

    emitter.label(&ordinary_label);
    emit_branch_if_hash_value_tag(raw_tag_reg, 7, &ordinary_boxed_label, emitter);
    abi::emit_jump(emitter, &ordinary_raw_label);

    emitter.label(&ordinary_boxed_label);
    materialize_hash_value_to_result(emitter, &PhpType::Mixed);
    let ordinary_boxed_ty =
        push_materialized_mixed_hash_value_arg(target_ty, false, emitter, ctx, data);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&ordinary_raw_label);
    box_raw_hash_value_to_mixed_result(emitter);
    let ordinary_raw_ty =
        push_materialized_mixed_hash_value_arg(target_ty, true, emitter, ctx, data);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&direct_marker_label);
    let direct_ty =
        push_raw_invoker_ref_cell_value_arg(raw_lo_reg, raw_hi_reg, target_ty, emitter, ctx, data);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&boxed_marker_label);
    load_boxed_invoker_ref_cell_to_raw_regs(raw_lo_reg, raw_hi_reg, emitter);
    let boxed_ty =
        push_raw_invoker_ref_cell_value_arg(raw_lo_reg, raw_hi_reg, target_ty, emitter, ctx, data);

    emitter.label(&done_label);
    let ordinary_ty = widen_callback_arg_type(&ordinary_boxed_ty, &ordinary_raw_ty);
    widen_callback_arg_type(&widen_callback_arg_type(&ordinary_ty, &direct_ty), &boxed_ty)
}

/// Pushes a Mixed hash value as a by-reference argument, honoring invoker ref markers.
fn push_loaded_mixed_hash_value_ref_arg(
    target_ty: Option<&PhpType>,
    owner_index: usize,
    sig: &FunctionSig,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let entry_reference_label = ctx.next_label("hash_invoker_entry_reference");
    let direct_marker_label = ctx.next_label("hash_invoker_ref_direct");
    let boxed_marker_label = ctx.next_label("hash_invoker_ref_boxed");
    let ordinary_label = ctx.next_label("hash_invoker_ref_ordinary");
    let ordinary_boxed_label = ctx.next_label("hash_invoker_ref_ordinary_boxed");
    let ordinary_raw_label = ctx.next_label("hash_invoker_ref_ordinary_raw");
    let done_label = ctx.next_label("hash_invoker_ref_done");
    let (raw_lo_reg, raw_hi_reg, raw_tag_reg) = raw_hash_value_regs(emitter);

    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x4, #40]");                           // inspect the original entry before __rt_hash_get dereferencing
            emitter.instruction("cmp x9, #11");                                 // a PHP reference owns a shared writable cell
            emitter.instruction(&format!("b.eq {entry_reference_label}"));      // forward that cell to the by-reference callee
        }
        Arch::X86_64 => {
            emitter.instruction("cmp QWORD PTR [r8 + 40], 11");                 // inspect the original entry before __rt_hash_get dereferencing
            emitter.instruction(&format!("je {entry_reference_label}"));        // forward that cell to the by-reference callee
        }
    }
    emit_branch_if_invoker_ref_cell_tag(raw_tag_reg, &direct_marker_label, emitter);
    emit_branch_if_boxed_invoker_ref_cell(
        raw_lo_reg,
        raw_tag_reg,
        &boxed_marker_label,
        emitter,
        ctx,
    );
    emit_branch_if_boxed_php_reference_cell(
        raw_lo_reg, raw_tag_reg, &boxed_marker_label, emitter, ctx,
    );
    emit_branch_if_boxed_persistent_reference(
        raw_lo_reg, raw_tag_reg, &direct_marker_label, emitter, ctx,
    );
    abi::emit_jump(emitter, &ordinary_label);

    emitter.label(&entry_reference_label);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("ldr x1, [x4, #24]"),              // load the managed reference from its hash entry
        Arch::X86_64 => emitter.instruction("mov rdi, QWORD PTR [r8 + 24]"),    // load the managed reference from its hash entry
    }
    abi::emit_load_int_immediate(emitter, raw_hi_reg, 7);                       // hash reference cells own one boxed Mixed payload
    push_invoker_ref_storage_address(raw_lo_reg, raw_hi_reg, target_ty, emitter, ctx);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&direct_marker_label);
    push_invoker_ref_storage_address(raw_lo_reg, raw_hi_reg, target_ty, emitter, ctx);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&boxed_marker_label);
    load_boxed_invoker_ref_cell_to_raw_regs(raw_lo_reg, raw_hi_reg, emitter);
    push_invoker_ref_storage_address(raw_lo_reg, raw_hi_reg, target_ty, emitter, ctx);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&ordinary_label);
    warn_hash_ref_temporary_preserving_value(emitter, ctx, data, sig, owner_index);
    emit_branch_if_hash_value_tag(raw_tag_reg, 7, &ordinary_boxed_label, emitter);
    abi::emit_jump(emitter, &ordinary_raw_label);

    emitter.label(&ordinary_boxed_label);
    materialize_hash_value_to_result(emitter, &PhpType::Mixed);
    push_current_result_ref_arg_address(&PhpType::Mixed, target_ty, owner_index, emitter, ctx, data);
    abi::emit_jump(emitter, &done_label);

    emitter.label(&ordinary_raw_label);
    box_raw_hash_value_to_mixed_result(emitter);
    reference_args::push_owned_boxed_value(emitter, ctx, data, owner_index, target_ty);

    emitter.label(&done_label);
    PhpType::Int
}

/// Coerces and pushes a materialized boxed Mixed hash value.
fn push_materialized_mixed_hash_value_arg(
    target_ty: Option<&PhpType>,
    release_source_mixed_after_coerce: bool,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let release_mixed_after_coerce = release_source_mixed_after_coerce
        && target_ty.is_some_and(|target_ty| {
            !matches!(target_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
                && can_coerce_result_to_type(&PhpType::Mixed, target_ty)
        });
    if release_mixed_after_coerce {
        ctx.argument_owners.record_coercion_source(emitter);
        abi::emit_push_reg(emitter, abi::int_result_reg(emitter));
    }
    let (pushed_ty, owns_coerced) =
        owned_value_args::coerce(emitter, ctx, data, &PhpType::Mixed, target_ty);
    // A borrowed hash cell and every unboxed heap payload need their own invoker lease.
    // Newly boxed Mixed results and normalized callable descriptors already carry that owner.
    if !owns_coerced
        && (pushed_ty.is_refcounted() || pushed_ty == PhpType::Callable)
        && (!release_source_mixed_after_coerce || pushed_ty.codegen_repr() != PhpType::Mixed)
    {
        abi::emit_incref_if_refcounted(emitter, &pushed_ty);
    }
    if release_mixed_after_coerce {
        ctx.argument_owners.clear_coercion_source(emitter);
        release_preserved_mixed_after_arg_coercion(emitter, &pushed_ty);
    }
    abi::emit_push_result_value(emitter, &pushed_ty);
    pushed_ty
}

/// Pushes the value referenced by a raw invoker ref-cell marker.
fn push_raw_invoker_ref_cell_value_arg(
    ref_cell_reg: &str,
    source_tag_reg: &str,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    emit_box_raw_invoker_ref_cell_value_as_mixed(ref_cell_reg, source_tag_reg, emitter, ctx);
    push_materialized_mixed_hash_value_arg(target_ty, true, emitter, ctx, data)
}

/// Materializes a raw reference-cell value as one owned Mixed cell.
fn emit_box_raw_invoker_ref_cell_value_as_mixed(
    ref_cell_reg: &str,
    source_tag_reg: &str,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    emit_materialize_invoker_ref_cell_value_as_mixed(
        ref_cell_reg,
        source_tag_reg,
        emitter,
        ctx,
    );
}

/// Warns for a by-value hash entry while preserving the raw `__rt_hash_get` result.
///
/// The warning runs a user error handler, so it may clobber every caller-saved register.
/// `__rt_hash_get` leaves the payload in those registers; save them around the diagnostic or
/// the following materialization reads the warning's fragment pointers as the argument value.
fn warn_hash_ref_temporary_preserving_value(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    sig: &FunctionSig,
    index: usize,
) {
    if ctx.mbstring_variable_ref_warnings {
        return;
    }
    let (raw_lo_reg, raw_hi_reg, raw_tag_reg) = raw_hash_value_regs(emitter);
    abi::emit_reserve_temporary_stack(emitter, 32);
    abi::emit_store_to_sp(emitter, raw_lo_reg, 0);
    abi::emit_store_to_sp(emitter, raw_hi_reg, 8);
    abi::emit_store_to_sp(emitter, raw_tag_reg, 16);
    by_reference::warn_indexed_ref_temporary(emitter, ctx, data, sig, index);
    abi::emit_load_temporary_stack_slot(emitter, raw_lo_reg, 0);
    abi::emit_load_temporary_stack_slot(emitter, raw_hi_reg, 8);
    abi::emit_load_temporary_stack_slot(emitter, raw_tag_reg, 16);
    abi::emit_release_temporary_stack(emitter, 32);
}

/// Returns raw registers produced by `__rt_hash_get`.
fn raw_hash_value_regs(emitter: &Emitter) -> (&'static str, &'static str, &'static str) {
    match emitter.target.arch {
        Arch::AArch64 => ("x1", "x2", "x3"),
        Arch::X86_64 => ("rdi", "rsi", "rcx"),
    }
}

/// Moves the raw hash low payload into the standard integer result register.
fn move_raw_hash_value_lo_to_result(emitter: &mut Emitter) {
    let (raw_lo_reg, _, _) = raw_hash_value_regs(emitter);
    let result_reg = abi::int_result_reg(emitter);
    emitter.instruction(&format!("mov {}, {}", result_reg, raw_lo_reg));        // move the raw hash payload into the canonical integer result
}

/// Materializes the current hash lookup value into canonical result registers.
fn materialize_hash_value_to_result(emitter: &mut Emitter, source_elem_ty: &PhpType) {
    let (raw_lo_reg, raw_hi_reg, _) = raw_hash_value_regs(emitter);
    match source_elem_ty.codegen_repr() {
        PhpType::Float => match emitter.target.arch {
            Arch::AArch64 => emitter.instruction(&format!(                      // bit-move the raw hash payload into the float result
                "fmov {}, {}",
                abi::float_result_reg(emitter),
                raw_lo_reg
            )),
            Arch::X86_64 => emitter.instruction(&format!(                       // bit-move the raw hash payload into the float result
                "movq {}, {}",
                abi::float_result_reg(emitter),
                raw_lo_reg
            )),
        },
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
            emitter.instruction(&format!("mov {}, {}", ptr_reg, raw_lo_reg));   // raw hash low word is the string pointer
            emitter.instruction(&format!("mov {}, {}", len_reg, raw_hi_reg));   // raw hash high word is the string length
        }
        PhpType::Void => {}
        _ => move_raw_hash_value_lo_to_result(emitter),
    }
}

/// Boxes the current raw hash lookup payload into a canonical Mixed result.
fn box_raw_hash_value_to_mixed_result(emitter: &mut Emitter) {
    let (raw_lo_reg, raw_hi_reg, raw_tag_reg) = raw_hash_value_regs(emitter);
    emit_box_runtime_payload_as_mixed(emitter, raw_tag_reg, raw_lo_reg, raw_hi_reg);
}

/// Emits and pushes a default value argument from the descriptor's resolved default metadata.
fn push_default_value_arg(
    index: usize,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let owned_runtime_string = matches!(ctx.resolved_default(index),
        Some(InvokerDefaultValue::Scalar { kind: crate::codegen::const_default_values::CONST_DEFAULT_EXECUTABLE_PATH, .. }));
    let source_ty = emit_default_to_result(index, target_ty, emitter, ctx, data);
    if source_ty.codegen_repr() == PhpType::Mixed {
        // Native EIR helpers return one owned box. Reuse the same transfer path
        // as owned hash cells when a typed slot borrows the unboxed payload.
        return push_materialized_mixed_hash_value_arg(target_ty, true, emitter, ctx, data);
    }
    let pushed_ty = if (source_ty.is_refcounted() || owned_runtime_string)
        && target_ty.is_some_and(|ty| ty.codegen_repr() == PhpType::Mixed)
        && source_ty.codegen_repr() != PhpType::Mixed
    {
        emit_box_current_owned_value_as_mixed(emitter, &source_ty);
        PhpType::Mixed
    } else if owned_runtime_string && target_ty.is_none_or(|ty| ty.codegen_repr() == PhpType::Str) {
        source_ty
    } else {
        // Heap defaults are newly allocated, not borrowed from the argument container.
        owned_value_args::coerce(emitter, ctx, data, &source_ty, target_ty).0
    };
    abi::emit_push_result_value(emitter, &pushed_ty);
    pushed_ty
}

/// Emits and pushes a default value by-reference cell.
fn push_default_ref_arg(
    index: usize,
    target_ty: Option<&PhpType>,
    owner_index: usize,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let pushed_ty = push_default_value_arg(index, target_ty, emitter, ctx, data);
    reference_args::push_owned_cell(emitter, ctx, owner_index, &pushed_ty);
    PhpType::Int
}

/// Emits one parameter's resolved default into result registers.
///
/// The descriptor metadata carries an ALREADY FOLDED constant value, so nothing here inspects a
/// parser expression. A parameter whose declared default could not be folded into a materializable
/// value arrives as `None` and keeps the fatal diagnostic; it is never quietly replaced by null.
fn emit_default_to_result(
    index: usize,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    match ctx.resolved_default(index) {
        Some(default) => {
            defaults::emit_const_default_to_result(&default, target_ty, emitter, ctx, data)
        }
        None => {
            emit_unsupported_default_abort(emitter, data, ctx);
            PhpType::Void
        }
    }
}

/// Emits a float literal into the float result register.
fn emit_float_literal_to_result(emitter: &mut Emitter, data: &mut DataSection, value: f64) {
    let label = data.add_float(value);
    let scratch = abi::symbol_scratch_reg(emitter);
    let float_reg = abi::float_result_reg(emitter);
    abi::emit_symbol_address(emitter, scratch, &label);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {}, [{}]", float_reg, scratch));  // load the float literal from its data-section slot
        }
        Arch::X86_64 => {
            emitter.instruction(                                                // load the float literal from its data-section slot
                &format!("movsd {}, QWORD PTR [{}]", float_reg, scratch)
            );
        }
    }
}

/// Emits a null default into result registers for the target storage shape.
fn emit_null_default_to_result(emitter: &mut Emitter, target_ty: Option<&PhpType>) -> PhpType {
    if target_ty.is_some_and(|ty| matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))) {
        let tag_reg = abi::int_result_reg(emitter);
        let lo_reg = abi::secondary_scratch_reg(emitter);
        let hi_reg = abi::tertiary_scratch_reg(emitter);
        abi::emit_load_int_immediate(
            emitter,
            tag_reg,
            crate::codegen::runtime_value_tag(&PhpType::Void) as i64,
        );
        abi::emit_load_int_immediate(emitter, lo_reg, 0);
        abi::emit_load_int_immediate(emitter, hi_reg, 0);
        emit_box_runtime_payload_as_mixed(emitter, tag_reg, lo_reg, hi_reg);
        return PhpType::Mixed;
    }
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
    PhpType::Void
}

/// Emits an empty indexed array of `elem_ty` into the integer result register.
fn emit_empty_indexed_array(emitter: &mut Emitter, elem_ty: &PhpType) {
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), 4);
    abi::emit_load_int_immediate(
        emitter,
        abi::int_arg_reg_name(emitter.target, 1),
        elem_ty.stack_size() as i64,
    );
    abi::emit_call_label(emitter, "__rt_array_new");
    crate::codegen::emit_array_value_type_stamp(emitter, abi::int_result_reg(emitter), elem_ty);
}

/// Emits a fatal diagnostic for unsupported runtime default expressions.
fn emit_unsupported_default_abort(
    emitter: &mut Emitter,
    data: &mut DataSection,
    ctx: &mut InvokerEmitContext,
) {
    let label = ctx.next_label("invoker_unsupported_default");
    let (message_label, message_len) = data.add_string(
        b"Fatal error: callable descriptor invoker cannot materialize this default value\n",
    );
    emitter.label(&label);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x0, #2");                                  // write the unsupported-default diagnostic to stderr
            abi::emit_symbol_address(emitter, "x1", &message_label);
            emitter.instruction(&format!("mov x2, #{}", message_len));          // pass the unsupported-default diagnostic byte length to write()
            emitter.syscall(4);
            abi::emit_exit(emitter, 1);
        }
        Arch::X86_64 => {
            emitter.instruction("mov edi, 2");                                  // write the unsupported-default diagnostic to stderr
            abi::emit_symbol_address(emitter, "rsi", &message_label);
            emitter.instruction(&format!("mov edx, {}", message_len));          // pass the unsupported-default diagnostic byte length to write()
            emitter.instruction("mov eax, 1");                                  // Linux x86_64 syscall 1 = write
            emitter.instruction("syscall");                                     // emit the unsupported-default diagnostic
            abi::emit_exit(emitter, 1);
        }
    }
}

/// Coerces the current result, returning its ABI type and whether conversion acquired an owner.
fn coerce_current_value_to_target(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    source_ty: &PhpType,
    target_ty: Option<&PhpType>,
) -> (PhpType, bool) {
    let source_repr = source_ty.codegen_repr();
    if target_ty.is_some_and(|target| target.codegen_repr() == PhpType::TaggedScalar) {
        tagged_args::coerce(emitter, ctx, source_ty);
        return (PhpType::TaggedScalar, false);
    }
    if source_repr != PhpType::Callable
        && target_ty.is_some_and(|target| target.codegen_repr() == PhpType::Callable)
    {
        owned_value_args::normalize_callable(emitter, ctx, source_ty);
        return (PhpType::Callable, true);
    }
    if matches!(source_repr, PhpType::Mixed | PhpType::Union(_)) {
        if let Some(hash_ty) = target_ty
            .map(PhpType::codegen_repr)
            .filter(|target| matches!(target, PhpType::AssocArray { .. }))
        {
            emit_owned_hash_from_boxed_array(emitter, ctx, &hash_ty);
            return (hash_ty, true);
        }
    }
    let pushed_ty = target_ty
        .filter(|target_ty| can_coerce_result_to_type(source_ty, target_ty))
        .map(PhpType::codegen_repr)
        .or_else(|| matches!(source_repr, PhpType::Void).then_some(PhpType::Int))
        .unwrap_or_else(|| source_repr.clone());
    let boxed_to_mixed =
        matches!(pushed_ty, PhpType::Mixed) && !matches!(source_repr, PhpType::Mixed);

    if source_repr != pushed_ty {
        let coerce_source_ty = if matches!(pushed_ty, PhpType::Mixed) {
            source_ty
        } else {
            &source_repr
        };
        coerce_result_to_type(emitter, ctx, data, coerce_source_ty, &pushed_ty);
    }

    (pushed_ty, boxed_to_mixed)
}

/// Unboxes the current Mixed argument into an OWNED hash for a declared `array<K, V>` parameter.
///
/// The callee is compiled for hash storage, but the boxed value a descriptor call carries is
/// whatever the caller passed, and a PHP list is a valid keyed array. A plain unbox handed the
/// callee a packed vector to read as a hash table. A boxed indexed array is therefore rebuilt
/// as a hash here; a boxed hash (and anything else, which the callee's own checks answer) is
/// passed through with a reference of its own, so both arms leave one owner for the invoker's
/// argument cleanup and the caller reports the conversion as owning.
fn emit_owned_hash_from_boxed_array(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    hash_ty: &PhpType,
) {
    let convert = ctx.next_label("list_arg_to_hash");
    let done = ctx.next_label("hash_arg_ready");
    let list_tag =
        crate::codegen::runtime_value_tag(&PhpType::Array(Box::new(PhpType::Mixed))) as i64;
    // -- rebuild a boxed list as the hash the parameter is compiled for --
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp x0, #{list_tag}"));               // is the boxed argument a packed list?
            emitter.instruction(&format!("b.eq {convert}"));                    // lists are rebuilt as an owned hash
            emitter.instruction("mov x0, x1");                                  // a hash (or null) passes through as the unboxed payload
            abi::emit_incref_if_refcounted(emitter, hash_ty);
            emitter.instruction(&format!("b {done}"));                          // the passed-through payload now carries its own owner
            emitter.label(&convert);
            emitter.instruction("mov x0, x1");                                  // pass the packed list to the conversion helper
            abi::emit_call_label(emitter, "__rt_array_to_hash");
            emitter.label(&done);
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp rax, {list_tag}"));               // is the boxed argument a packed list?
            emitter.instruction(&format!("je {convert}"));                      // lists are rebuilt as an owned hash
            emitter.instruction("mov rax, rdi");                                // a hash (or null) passes through as the unboxed payload
            abi::emit_incref_if_refcounted(emitter, hash_ty);
            emitter.instruction(&format!("jmp {done}"));                        // the passed-through payload now carries its own owner
            emitter.label(&convert);
            abi::emit_call_label(emitter, "__rt_array_to_hash");
            emitter.label(&done);
        }
    }
}

/// Emits runtime coercion from one result type to another.
fn coerce_result_to_type(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    source_ty: &PhpType,
    target_ty: &PhpType,
) {
    if source_ty == target_ty {
        return;
    }
    if matches!(source_ty, PhpType::Mixed | PhpType::Union(_)) {
        match target_ty.codegen_repr() {
            // A buffer handle is boxed as an integer like a pointer word, so the integer cast
            // recovers it for a `buffer<T>` parameter (the `buffer_len(...)` and
            // `buffer_ptr(...)` wrappers forwarded through a `callable`).
            PhpType::Int | PhpType::Resource(_) | PhpType::Pointer(_) | PhpType::Buffer(_) => {
                abi::emit_call_label(emitter, "__rt_mixed_cast_int");
            }
            PhpType::Bool => {
                abi::emit_call_label(emitter, "__rt_mixed_cast_bool");
            }
            PhpType::Float => {
                abi::emit_call_label(emitter, "__rt_mixed_cast_float");
            }
            PhpType::Str => {
                abi::emit_call_label(emitter, "__rt_mixed_cast_string");
            }
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_) => {
                abi::emit_call_label(emitter, "__rt_mixed_unbox");
                match emitter.target.arch {
                    Arch::AArch64 => emitter.instruction("mov x0, x1"),         // move the unboxed container pointer into the integer result
                    Arch::X86_64 => emitter.instruction("mov rax, rdi"),        // move the unboxed container pointer into the integer result
                }
            }
            PhpType::Void => {
                abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
            }
            PhpType::Mixed | PhpType::Union(_) => {}
            _ => {}
        }
    } else if matches!(target_ty, PhpType::Mixed | PhpType::Union(_)) {
        emit_box_current_value_as_mixed(emitter, source_ty);
    } else if *target_ty == PhpType::Str {
        coerce_to_string(emitter, ctx, data, source_ty);
    } else if *target_ty == PhpType::Float
        && matches!(source_ty, PhpType::Int | PhpType::Bool | PhpType::Void)
    {
        if *source_ty == PhpType::Void {
            abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
        }
        abi::emit_int_result_to_float_result(emitter);
    } else if *target_ty == PhpType::Int && *source_ty == PhpType::Float {
        abi::emit_float_result_to_int_result(emitter);
    }
}

/// Returns true if the invoker can coerce this source/target pair.
fn can_coerce_result_to_type(source_ty: &PhpType, target_ty: &PhpType) -> bool {
    if matches!(target_ty.codegen_repr(), PhpType::Callable | PhpType::TaggedScalar) {
        return true;
    }
    if source_ty == target_ty {
        return true;
    }
    if matches!(source_ty, PhpType::Mixed | PhpType::Union(_)) {
        return matches!(
            target_ty.codegen_repr(),
            PhpType::Int
                | PhpType::Resource(_)
                | PhpType::Pointer(_)
                | PhpType::Buffer(_)
                | PhpType::Bool
                | PhpType::Float
                | PhpType::Str
                | PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Object(_)
                | PhpType::Void
                | PhpType::Mixed
                | PhpType::Union(_)
        );
    }
    matches!(target_ty, PhpType::Mixed | PhpType::Union(_))
        || *target_ty == PhpType::Str
        || (*target_ty == PhpType::Float
            && matches!(source_ty, PhpType::Int | PhpType::Bool | PhpType::Void))
        || (*target_ty == PhpType::Int && *source_ty == PhpType::Float)
}

/// Coerces the current result to PHP string result registers.
fn coerce_to_string(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    ty: &PhpType,
) {
    match ty.codegen_repr() {
        PhpType::Int => abi::emit_call_label(emitter, "__rt_itoa"),
        PhpType::Float => {
            let skip = ctx.next_label("nan_string_warn_skip");
            crate::codegen_support::runtime::emit_nan_string_coercion_probe(emitter, &skip);
            abi::emit_call_label(emitter, "__rt_ftoa");
        }
        PhpType::Bool => emit_bool_to_string(emitter, ctx),
        PhpType::Void | PhpType::Never => emit_empty_string_result(emitter),
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_call_label(emitter, "__rt_mixed_cast_string")
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            let (label, len) = data.add_string(b"Array");
            let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
            abi::emit_symbol_address(emitter, ptr_reg, &label);
            abi::emit_load_int_immediate(emitter, len_reg, len as i64);
        }
        _ => {}
    }
}

/// Converts a bool result to PHP string result registers.
fn emit_bool_to_string(emitter: &mut Emitter, ctx: &mut InvokerEmitContext) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cbz x0, 1f");                                  // false skips itoa and renders as the empty string
            abi::emit_call_label(emitter, "__rt_itoa");
            emitter.instruction("b 2f");                                        // skip the false arm after rendering "1"
            emitter.raw("1:");
            emitter.instruction("mov x2, #0");                                  // empty string result: zero length is enough
            emitter.raw("2:");
        }
        Arch::X86_64 => {
            let false_label = ctx.next_label("bool_to_str_false");
            let done_label = ctx.next_label("bool_to_str_done");
            emitter.instruction("test rax, rax");                               // is the bool false?
            emitter.instruction(&format!("je {}", false_label));                // false renders as the empty string
            abi::emit_call_label(emitter, "__rt_itoa");
            emitter.instruction(&format!("jmp {}", done_label));                // skip the false arm after rendering "1"
            emitter.label(&false_label);
            emitter.instruction("mov rdx, 0");                                  // empty string result: zero length is enough
            emitter.label(&done_label);
        }
    }
}

/// Materializes an empty PHP string result.
fn emit_empty_string_result(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("mov x2, #0"),                     // empty string result: zero length is enough
        Arch::X86_64 => emitter.instruction("mov rdx, 0"),                      // empty string result: zero length is enough
    }
}

/// Releases a preserved Mixed value after coercion.
fn release_preserved_mixed_after_arg_coercion(emitter: &mut Emitter, pushed_ty: &PhpType) {
    if matches!(pushed_ty.codegen_repr(), PhpType::Void | PhpType::Never) {
        // Null has no pushed result slot; the preserved source is already at the stack top.
        abi::emit_pop_reg(emitter, abi::int_result_reg(emitter));
        abi::emit_decref_if_refcounted(emitter, &PhpType::Mixed);
        abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
        return;
    }
    abi::emit_push_result_value(emitter, pushed_ty);
    abi::emit_load_temporary_stack_slot(emitter, abi::int_result_reg(emitter), 16);
    abi::emit_decref_if_refcounted(emitter, &PhpType::Mixed);
    restore_pushed_value_after_release(emitter, pushed_ty);
    abi::emit_release_temporary_stack(emitter, 16);
}

/// Restores a pushed result using the registers for its own ABI representation.
fn restore_pushed_value_after_release(emitter: &mut Emitter, pushed_ty: &PhpType) {
    match pushed_ty.codegen_repr() {
        PhpType::Float => abi::emit_pop_float_reg(emitter, abi::float_result_reg(emitter)),
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
            abi::emit_pop_reg_pair(emitter, ptr_reg, len_reg);
        }
        PhpType::TaggedScalar => {
            let payload = abi::int_result_reg(emitter);
            let tag = crate::codegen_support::sentinels::tagged_scalar_tag_reg(emitter);
            abi::emit_pop_reg_pair(emitter, payload, tag);
        }
        PhpType::Void | PhpType::Never => {}
        _ => abi::emit_pop_reg(emitter, abi::int_result_reg(emitter)),
    }
}

/// Pushes captures loaded from the runtime descriptor as hidden arguments.
fn push_descriptor_captures_as_hidden_args(
    captures: &[(String, PhpType, bool)],
    emitter: &mut Emitter,
    arg_types: &mut Vec<PhpType>,
) {
    let descriptor_reg = abi::symbol_scratch_reg(emitter);
    for (idx, (_capture_name, capture_ty, by_ref)) in captures.iter().enumerate() {
        abi::load_at_offset(emitter, descriptor_reg, INVOKER_DESCRIPTOR_OFFSET);
        if *by_ref {
            callable_descriptor::emit_load_runtime_capture_to_result(
                emitter,
                descriptor_reg,
                idx,
                &PhpType::Int,
            );
            abi::emit_push_result_value(emitter, &PhpType::Int);
            arg_types.push(PhpType::Int);
        } else {
            callable_descriptor::emit_load_runtime_capture_to_result(
                emitter,
                descriptor_reg,
                idx,
                capture_ty,
            );
            abi::emit_push_result_value(emitter, capture_ty);
            // Hidden arguments use the same physical shape as the captured result pair.
            arg_types.push(capture_ty.codegen_repr());
        }
    }
}

/// Calls the target register with already-pushed ABI arguments.
fn call_target_with_pushed_args(
    call_reg: &str,
    arg_types: &[PhpType],
    sig: &FunctionSig,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    // Every descriptor entry receives one trailing native argument after its complete PHP ABI
    // shape. Ordinary PHP functions ignore the extra register or stack word. The synthetic
    // `clone()` decodes the scope; source-sensitive builtin wrappers also read its strictness.
    abi::load_at_offset(
        emitter,
        abi::int_result_reg(emitter),
        INVOKER_SCOPE_OFFSET,
    );
    // The low two bits are invoker-private (bit 1 is the warning request); a callee must see
    // the original weak/strict invocation scope only.
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!(
            "asr {}, {}, #2",
            abi::int_result_reg(emitter),
            abi::int_result_reg(emitter)
        )),                                                                     // recover the weak/strict scope from its shifted profile word
        Arch::X86_64 => emitter.instruction(&format!(
            "sar {}, 2",
            abi::int_result_reg(emitter)
        )),                                                                     // recover the weak/strict scope from its shifted profile word
    }
    abi::emit_push_reg(emitter, abi::int_result_reg(emitter));
    let mut abi_arg_types = arg_types.to_vec();
    abi_arg_types.push(PhpType::Int);
    let assignments =
        abi::build_outgoing_arg_assignments_for_target(emitter.target, &abi_arg_types, 0);
    let overflow_bytes = abi::materialize_outgoing_args(emitter, &assignments);
    save_concat_offset_before_nested_call(emitter);
    emit_restore_invoker_php_frame_head(emitter);
    abi::emit_call_reg(emitter, call_reg);
    emit_restore_invoker_php_frame_head(emitter);
    let return_ty = if sig.by_ref_return { PhpType::Pointer(None) } else { sig.return_type.clone() };
    let owned_label = ctx.next_label("invoker_string_owned");
    restore_concat_offset_after_nested_call(
        emitter, &return_ty, ctx.owns_string_return, ctx.php_return_status, &owned_label,
    );
    abi::emit_release_temporary_stack(emitter, overflow_bytes);
}

/// Republishes the real PHP caller activation around the synthetic descriptor target.
///
/// Argument normalization may enter runtime helpers before the indirect call. The invoker's
/// exception record already snapshots the caller activation head, so reusing that stable slot
/// prevents a helper or an invisible synthetic builtin wrapper from severing the reader chain
/// consumed by `debug_backtrace()`. Repeating the store after a normal return also gives later
/// invoker cleanup the same caller head without making the synthetic wrapper PHP-visible.
fn emit_restore_invoker_php_frame_head(emitter: &mut Emitter) {
    emitter.comment("republish descriptor invoker PHP caller frame");
    let scratch = abi::temp_int_reg(emitter.target);
    abi::load_at_offset(emitter, scratch, INVOKER_BOUNDARY_BASE_OFFSET - 8);
    abi::emit_store_reg_to_symbol(emitter, scratch, "_exc_call_frame_top", 0);
}

/// Saves the current concat offset before the nested callable target runs.
fn save_concat_offset_before_nested_call(emitter: &mut Emitter) {
    let scratch = abi::temp_int_reg(emitter.target);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_concat_off", 0);
    match emitter.target.arch {
        Arch::AArch64 => abi::emit_push_reg(emitter, scratch),
        Arch::X86_64 => abi::store_at_offset(emitter, scratch, INVOKER_CONCAT_OFFSET),
    }
}

/// Restores the concat offset after a nested callable target returns.
fn restore_concat_offset_after_nested_call(
    emitter: &mut Emitter, return_ty: &PhpType, owns_string_return: bool,
    php_return_status: bool, owned_label: &str,
) {
    if return_ty.codegen_repr() == PhpType::Str {
        if php_return_status {
            crate::codegen::return_ownership::emit_branch_if_owned(emitter, owned_label);
            abi::emit_call_label(emitter, "__rt_str_persist");
            emitter.label(owned_label);
        } else if !owns_string_return {
            abi::emit_call_label(emitter, "__rt_str_persist");
        }
    }
    let scratch = abi::temp_int_reg(emitter.target);
    match emitter.target.arch {
        Arch::AArch64 => abi::emit_pop_reg(emitter, scratch),
        Arch::X86_64 => abi::load_at_offset(emitter, scratch, INVOKER_CONCAT_OFFSET),
    }
    abi::emit_store_reg_to_symbol(emitter, scratch, "_concat_off", 0);
}

/// Returns whether this callee's variadic collector may receive a NAMED tail entry.
///
/// The last gate before an ABI mismatch. The associative argument builder allocates a HASH for
/// the collector slot, so a callee whose collector is static indexed storage (`array<int>`, the
/// untyped fallback, or the declared `array<T>` of an `int ...$xs` that no promotion reached)
/// would read that hash's header as indexed storage: entry count as the length, insertion-order
/// head slot as element 0, and an indexed release that never frees the persisted string keys.
///
/// Every callable the checker can see through a descriptor is promoted onto
/// `crate::types::signatures::descriptor_variadic_container` before it is published, so this
/// normally answers `true` for any callee a named argument can reach. It exists for the callee
/// that promotion could NOT reach, an inherited or otherwise undeclarable signature above all:
/// such a call raises `Unknown named parameter $<name>`, which is a PHP-visible diagnostic the
/// program can catch, instead of corrupting the collector.
pub(crate) fn variadic_collector_accepts_named_entries(sig: &FunctionSig) -> bool {
    !crate::func_args::sig_collects_surplus_args(sig)
        && crate::types::signatures::variadic_storage_accepts_named_entries(sig)
}

/// Returns the element type a variadic collector's storage holds, for BOTH container shapes.
///
/// One decision, because the two argument builders fill the SAME callee slot: the indexed builder
/// allocates `__rt_array_new` storage and the associative one a hash, and a callee compiled for
/// one element representation cannot read the other. `PhpType::Iterable` is the checker's other
/// dynamic container marker, installed for a variadic an unknown named argument reaches (see
/// `crate::types::signatures::descriptor_variadic_container`): its elements are boxed `Mixed`,
/// which is what the callee's heap-kind-dispatched iteration expects. Reading the marker as "not
/// an array" and falling back to the CONTAINER's element type instead handed a dynamic callee raw
/// scalar slots whenever that container was not itself Mixed-element.
///
/// The collector slot is addressed through
/// `crate::types::signatures::variadic_param_index`, the same helper the checker's promotion uses,
/// so the type this reads is by construction the type that promotion wrote. Taking
/// `params.last()` instead would answer from whatever slot happens to sit at the end, which is a
/// different question the moment a signature carries a hidden trailing parameter.
///
/// `container_elem_ty` remains the fallback for a signature with no typed variadic slot at all.
fn invoker_variadic_elem_ty(sig: &FunctionSig, container_elem_ty: &PhpType) -> PhpType {
    crate::types::signatures::variadic_param_index(sig)
        .and_then(|index| match &sig.params[index].1 {
            PhpType::Array(elem) => Some((**elem).clone()),
            PhpType::Iterable => Some(PhpType::Mixed),
            _ => None,
        })
        .unwrap_or_else(|| container_elem_ty.clone())
}

/// Emits an associative variadic array argument from remaining hash entries.
#[allow(clippy::too_many_arguments)]
fn emit_loaded_assoc_variadic_array_arg(
    source_hash_reg: &str,
    elem_ty: &PhpType,
    sig: &FunctionSig,
    shape: &InvokerParamShape,
    count_reg: &str,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let variadic_elem_ty = invoker_variadic_elem_ty(sig, elem_ty);
    if variadic_tail::needs_indexed_storage(sig, shape) {
        return variadic_tail::emit_indexed_from_hash(
            source_hash_reg, sig, shape, &variadic_elem_ty, emitter, ctx, data,
        );
    }
    let variadic_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(variadic_elem_ty.clone()),
    };
    let capacity_reg = abi::int_arg_reg_name(emitter.target, 0);
    let tag_reg = abi::int_arg_reg_name(emitter.target, 1);

    abi::emit_load_int_immediate(emitter, capacity_reg, 16);
    abi::emit_load_int_immediate(
        emitter,
        tag_reg,
        crate::codegen::runtime_value_tag(&variadic_elem_ty.codegen_repr()) as i64,
    );
    abi::emit_call_label(emitter, "__rt_hash_new");
    abi::emit_push_result_value(emitter, &variadic_ty);
    if shape.collector_needs_count {
        public_args::insert_assoc_count_prefix(emitter, count_reg, &variadic_elem_ty);
    }
    emit_loaded_assoc_variadic_entries(
        source_hash_reg,
        sig,
        shape.visible_regular,
        shape.visible_regular,
        shape.collector_prefix(),
        variadic_param_is_by_ref(sig),
        emitter,
        ctx,
        data,
    );
    variadic_ty
}

/// Copies unconsumed associative source entries into the variadic hash.
#[allow(clippy::too_many_arguments)]
fn emit_loaded_assoc_variadic_entries(
    source_hash_reg: &str,
    sig: &FunctionSig,
    skip_numeric_before: usize,
    skip_param_names_before: usize,
    first_numeric_key: usize,
    preserve_references: bool,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) {
    const SCRATCH_BYTES: usize = 96;
    const CURSOR_OFF: usize = 0;
    const SOURCE_HASH_OFF: usize = 8;
    const KEY_PTR_OFF: usize = 16;
    const KEY_LEN_OFF: usize = 24;
    const VALUE_LO_OFF: usize = 32;
    const VALUE_HI_OFF: usize = 40;
    const VALUE_TAG_OFF: usize = 48;
    const NUMERIC_KEY_OFF: usize = 56;

    let loop_label = ctx.next_label("assoc_variadic_loop");
    let done_label = ctx.next_label("assoc_variadic_done");
    let skip_label = ctx.next_label("assoc_variadic_skip");
    let numeric_key_label = ctx.next_label("assoc_variadic_numeric_key");
    let string_key_label = ctx.next_label("assoc_variadic_string_key");
    let insert_label = ctx.next_label("assoc_variadic_insert");

    // -- seed the iterator scratch area: cursor, source hash, next numeric key --
    abi::emit_reserve_temporary_stack(emitter, SCRATCH_BYTES);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_store_to_address(emitter, source_hash_reg, "sp", SOURCE_HASH_OFF);
            abi::emit_store_zero_to_address(emitter, "sp", CURSOR_OFF);
            if first_numeric_key == 0 {
                abi::emit_store_zero_to_address(emitter, "sp", NUMERIC_KEY_OFF);
            } else {
                abi::emit_load_int_immediate(emitter, "x8", first_numeric_key as i64);
                abi::emit_store_to_address(emitter, "x8", "sp", NUMERIC_KEY_OFF);
            }
        }
        Arch::X86_64 => {
            abi::emit_store_to_address(emitter, source_hash_reg, "rsp", SOURCE_HASH_OFF);
            abi::emit_store_zero_to_address(emitter, "rsp", CURSOR_OFF);
            if first_numeric_key == 0 {
                abi::emit_store_zero_to_address(emitter, "rsp", NUMERIC_KEY_OFF);
            } else {
                abi::emit_load_int_immediate(emitter, "r10", first_numeric_key as i64);
                abi::emit_store_to_address(emitter, "r10", "rsp", NUMERIC_KEY_OFF);
            }
        }
    }

    // -- fetch the next source entry and classify its key --
    emitter.label(&loop_label);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(emitter, "x0", SOURCE_HASH_OFF);
            abi::emit_load_temporary_stack_slot(emitter, "x1", CURSOR_OFF);
            abi::emit_call_label(emitter, if preserve_references {
                "__rt_hash_iter_next"
            } else {
                "__rt_hash_iter_next_value"
            });
            emitter.instruction("cmn x0, #1");                                  // did the iterator return the -1 end sentinel?
            emitter.instruction(&format!("b.eq {}", done_label));               // stop once the source hash is exhausted
            abi::emit_store_to_address(emitter, "x0", "sp", CURSOR_OFF);
            abi::emit_store_to_address(emitter, "x1", "sp", KEY_PTR_OFF);
            abi::emit_store_to_address(emitter, "x2", "sp", KEY_LEN_OFF);
            abi::emit_store_to_address(emitter, "x3", "sp", VALUE_LO_OFF);
            abi::emit_store_to_address(emitter, "x4", "sp", VALUE_HI_OFF);
            abi::emit_store_to_address(emitter, "x5", "sp", VALUE_TAG_OFF);
            emitter.instruction("cmn x2, #1");                                  // key length -1 marks a numeric key
            emitter.instruction(&format!("b.eq {}", numeric_key_label));        // renumber numeric keys into the compact tail
            emitter.instruction(&format!("b {}", string_key_label));            // otherwise filter the entry by parameter name
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(emitter, "rdi", SOURCE_HASH_OFF);
            abi::emit_load_temporary_stack_slot(emitter, "rsi", CURSOR_OFF);
            abi::emit_call_label(emitter, if preserve_references {
                "__rt_hash_iter_next"
            } else {
                "__rt_hash_iter_next_value"
            });
            emitter.instruction("cmp rax, -1");                                 // did the iterator return the -1 end sentinel?
            emitter.instruction(&format!("je {}", done_label));                 // stop once the source hash is exhausted
            abi::emit_store_to_address(emitter, "rax", "rsp", CURSOR_OFF);
            abi::emit_store_to_address(emitter, "rdi", "rsp", KEY_PTR_OFF);
            abi::emit_store_to_address(emitter, "rdx", "rsp", KEY_LEN_OFF);
            abi::emit_store_to_address(emitter, "rcx", "rsp", VALUE_LO_OFF);
            abi::emit_store_to_address(emitter, "r8", "rsp", VALUE_HI_OFF);
            abi::emit_store_to_address(emitter, "r9", "rsp", VALUE_TAG_OFF);
            emitter.instruction("cmp rdx, -1");                                 // key length -1 marks a numeric key
            emitter.instruction(&format!("je {}", numeric_key_label));          // renumber numeric keys into the compact tail
            emitter.instruction(&format!("jmp {}", string_key_label));          // otherwise filter the entry by parameter name
        }
    }

    // -- numeric keys: skip the consumed prefix, renumber the rest compactly --
    emitter.label(&numeric_key_label);
    emit_skip_if_consumed_numeric_key(skip_numeric_before, &skip_label, emitter);
    emit_use_next_variadic_numeric_key(KEY_PTR_OFF, KEY_LEN_OFF, NUMERIC_KEY_OFF, emitter);
    abi::emit_jump(emitter, &insert_label);

    // -- string keys: drop entries matching consumed parameter names --
    emitter.label(&string_key_label);
    for (param_name, _) in sig.params.iter().take(skip_param_names_before) {
        emit_skip_if_key_matches_param(param_name, &skip_label, emitter, data);
    }

    // -- insert the surviving entry into the variadic hash --
    emitter.label(&insert_label);
    emit_insert_assoc_variadic_entry(
        SCRATCH_BYTES,
        KEY_PTR_OFF,
        KEY_LEN_OFF,
        VALUE_LO_OFF,
        VALUE_HI_OFF,
        VALUE_TAG_OFF,
        &loop_label,
        emitter,
        ctx,
    );

    emitter.label(&skip_label);
    abi::emit_jump(emitter, &loop_label);
    emitter.label(&done_label);
    abi::emit_release_temporary_stack(emitter, SCRATCH_BYTES);
}

/// Skips numeric keys consumed by fixed parameters.
fn emit_skip_if_consumed_numeric_key(
    skip_numeric_before: usize,
    skip_label: &str,
    emitter: &mut Emitter,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(emitter, "x8", 16);
            abi::emit_load_int_immediate(emitter, "x9", skip_numeric_before as i64);
            emitter.instruction("cmp x8, x9");                                  // compare the numeric key against the consumed prefix
            emitter.instruction(&format!("b.lt {}", skip_label));               // skip keys already bound to fixed parameters
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(emitter, "r10", 16);
            abi::emit_load_int_immediate(emitter, "r11", skip_numeric_before as i64);
            emitter.instruction("cmp r10, r11");                                // compare the numeric key against the consumed prefix
            emitter.instruction(&format!("jl {}", skip_label));                 // skip keys already bound to fixed parameters
        }
    }
}

/// Rewrites an accepted numeric key to the next compact variadic key.
fn emit_use_next_variadic_numeric_key(
    key_ptr_off: usize,
    key_len_off: usize,
    numeric_key_off: usize,
    emitter: &mut Emitter,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(emitter, "x8", numeric_key_off);
            abi::emit_store_to_address(emitter, "x8", "sp", key_ptr_off);
            abi::emit_load_int_immediate(emitter, "x9", -1);
            abi::emit_store_to_address(emitter, "x9", "sp", key_len_off);
            emitter.instruction("add x8, x8, #1");                              // advance the compact variadic key counter
            abi::emit_store_to_address(emitter, "x8", "sp", numeric_key_off);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(emitter, "r10", numeric_key_off);
            abi::emit_store_to_address(emitter, "r10", "rsp", key_ptr_off);
            abi::emit_load_int_immediate(emitter, "r11", -1);
            abi::emit_store_to_address(emitter, "r11", "rsp", key_len_off);
            emitter.instruction("add r10, 1");                                  // advance the compact variadic key counter
            abi::emit_store_to_address(emitter, "r10", "rsp", numeric_key_off);
        }
    }
}

/// Skips a string key that matches a consumed fixed parameter name.
fn emit_skip_if_key_matches_param(
    param_name: &str,
    skip_label: &str,
    emitter: &mut Emitter,
    data: &mut DataSection,
) {
    let (key_label, key_len) = data.add_string(param_name.as_bytes());
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(emitter, "x1", 16);
            abi::emit_load_temporary_stack_slot(emitter, "x2", 24);
            abi::emit_symbol_address(emitter, "x3", &key_label);
            abi::emit_load_int_immediate(emitter, "x4", key_len as i64);
            abi::emit_call_label(emitter, "__rt_hash_key_eq");
            emitter.instruction("cmp x0, #0");                                  // did __rt_hash_key_eq report a name match?
            emitter.instruction(&format!("b.ne {}", skip_label));               // skip entries consumed by a named fixed parameter
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(emitter, "rdi", 16);
            abi::emit_load_temporary_stack_slot(emitter, "rsi", 24);
            abi::emit_symbol_address(emitter, "rdx", &key_label);
            abi::emit_load_int_immediate(emitter, "rcx", key_len as i64);
            abi::emit_call_label(emitter, "__rt_hash_key_eq");
            emitter.instruction("test rax, rax");                               // did __rt_hash_key_eq report a name match?
            emitter.instruction(&format!("jne {}", skip_label));                // skip entries consumed by a named fixed parameter
        }
    }
}

/// Inserts the current saved hash iterator entry into the variadic hash.
#[allow(clippy::too_many_arguments)]
fn emit_insert_assoc_variadic_entry(
    hash_slot_off: usize,
    key_ptr_off: usize,
    key_len_off: usize,
    value_lo_off: usize,
    value_hi_off: usize,
    value_tag_off: usize,
    loop_label: &str,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
) {
    let value_string_label = ctx.next_label("assoc_variadic_value_string");
    let value_ref_label = ctx.next_label("assoc_variadic_value_ref");
    let value_scalar_label = ctx.next_label("assoc_variadic_value_scalar");
    let insert_call_label = ctx.next_label("assoc_variadic_insert_call");

    match emitter.target.arch {
        Arch::AArch64 => {
            // -- dispatch on the entry value's runtime tag --
            abi::emit_load_temporary_stack_slot(emitter, "x5", value_tag_off);
            emitter.instruction("cmp x5, #1");                                  // is the entry value a string (runtime tag 1)?
            emitter.instruction(&format!("b.eq {}", value_string_label));       // strings must be persisted before insertion
            emitter.instruction("cmp x5, #11");                                 // managed PHP references must keep their shared cell
            emitter.instruction(&format!("b.eq {}", value_ref_label));          // retain the cell for the variadic hash
            emitter.instruction("cmp x5, #4");                                  // tags below 4 are plain scalar payloads
            emitter.instruction(&format!("b.lo {}", value_scalar_label));       // scalars are inserted unchanged
            emitter.instruction("cmp x5, #7");                                  // check the refcounted tag range's upper bound
            emitter.instruction(&format!("b.hi {}", value_scalar_label));       // tags above 7 skip the retain and insert unchanged
            emitter.instruction(&format!("b {}", value_ref_label));             // tags 4-7 are refcounted heap values: retain first
            // -- string values: persist the bytes before they enter the hash --
            emitter.label(&value_string_label);
            abi::emit_load_temporary_stack_slot(emitter, "x1", value_lo_off);
            abi::emit_load_temporary_stack_slot(emitter, "x2", value_hi_off);
            abi::emit_call_label(emitter, "__rt_str_persist");
            emitter.instruction("mov x3, x1");                                  // persisted string pointer becomes the value low word
            emitter.instruction("mov x4, x2");                                  // persisted string length becomes the value high word
            abi::emit_load_temporary_stack_slot(emitter, "x5", value_tag_off);
            emitter.instruction(&format!("b {}", insert_call_label));           // insert the persisted string entry
            // -- refcounted values: retain before aliasing into the hash --
            emitter.label(&value_ref_label);
            abi::emit_load_temporary_stack_slot(emitter, "x0", value_lo_off);
            abi::emit_call_label(emitter, "__rt_incref");
            abi::emit_load_temporary_stack_slot(emitter, "x3", value_lo_off);
            abi::emit_load_temporary_stack_slot(emitter, "x4", value_hi_off);
            abi::emit_load_temporary_stack_slot(emitter, "x5", value_tag_off);
            emitter.instruction(&format!("b {}", insert_call_label));           // insert the retained heap entry
            // -- scalar values: reload the saved payload unchanged --
            emitter.label(&value_scalar_label);
            abi::emit_load_temporary_stack_slot(emitter, "x3", value_lo_off);
            abi::emit_load_temporary_stack_slot(emitter, "x4", value_hi_off);
            abi::emit_load_temporary_stack_slot(emitter, "x5", value_tag_off);
            // -- common insert: hash, key, and value registers are staged --
            emitter.label(&insert_call_label);
            abi::emit_load_temporary_stack_slot(emitter, "x0", hash_slot_off);
            abi::emit_load_temporary_stack_slot(emitter, "x1", key_ptr_off);
            abi::emit_load_temporary_stack_slot(emitter, "x2", key_len_off);
            abi::emit_call_label(emitter, "__rt_hash_set");
            abi::emit_store_to_address(emitter, "x0", "sp", hash_slot_off);
            emitter.instruction(&format!("b {}", loop_label));                  // continue with the next source entry
        }
        Arch::X86_64 => {
            // -- dispatch on the entry value's runtime tag --
            abi::emit_load_temporary_stack_slot(emitter, "r9", value_tag_off);
            emitter.instruction("cmp r9, 1");                                   // is the entry value a string (runtime tag 1)?
            emitter.instruction(&format!("je {}", value_string_label));         // strings must be persisted before insertion
            emitter.instruction("cmp r9, 11");                                  // managed PHP references must keep their shared cell
            emitter.instruction(&format!("je {}", value_ref_label));            // retain the cell for the variadic hash
            emitter.instruction("cmp r9, 4");                                   // tags below 4 are plain scalar payloads
            emitter.instruction(&format!("jl {}", value_scalar_label));         // scalars are inserted unchanged
            emitter.instruction("cmp r9, 7");                                   // check the refcounted tag range's upper bound
            emitter.instruction(&format!("jg {}", value_scalar_label));         // tags above 7 skip the retain and insert unchanged
            emitter.instruction(&format!("jmp {}", value_ref_label));           // tags 4-7 are refcounted heap values: retain first
            // -- string values: persist the bytes before they enter the hash --
            emitter.label(&value_string_label);
            abi::emit_load_temporary_stack_slot(emitter, "rax", value_lo_off);
            abi::emit_load_temporary_stack_slot(emitter, "rdx", value_hi_off);
            abi::emit_call_label(emitter, "__rt_str_persist");
            emitter.instruction("mov rcx, rax");                                // persisted string pointer becomes the value low word
            emitter.instruction("mov r8, rdx");                                 // persisted string length becomes the value high word
            abi::emit_load_temporary_stack_slot(emitter, "r9", value_tag_off);
            emitter.instruction(&format!("jmp {}", insert_call_label));         // insert the persisted string entry
            // -- refcounted values: retain before aliasing into the hash --
            emitter.label(&value_ref_label);
            abi::emit_load_temporary_stack_slot(emitter, "rax", value_lo_off);
            abi::emit_call_label(emitter, "__rt_incref");
            abi::emit_load_temporary_stack_slot(emitter, "rcx", value_lo_off);
            abi::emit_load_temporary_stack_slot(emitter, "r8", value_hi_off);
            abi::emit_load_temporary_stack_slot(emitter, "r9", value_tag_off);
            emitter.instruction(&format!("jmp {}", insert_call_label));         // insert the retained heap entry
            // -- scalar values: reload the saved payload unchanged --
            emitter.label(&value_scalar_label);
            abi::emit_load_temporary_stack_slot(emitter, "rcx", value_lo_off);
            abi::emit_load_temporary_stack_slot(emitter, "r8", value_hi_off);
            abi::emit_load_temporary_stack_slot(emitter, "r9", value_tag_off);
            // -- common insert: hash, key, and value registers are staged --
            emitter.label(&insert_call_label);
            abi::emit_load_temporary_stack_slot(emitter, "rdi", hash_slot_off);
            abi::emit_load_temporary_stack_slot(emitter, "rsi", key_ptr_off);
            abi::emit_load_temporary_stack_slot(emitter, "rdx", key_len_off);
            abi::emit_call_label(emitter, "__rt_hash_set");
            abi::emit_store_to_address(emitter, "rax", "rsp", hash_slot_off);
            emitter.instruction(&format!("jmp {}", loop_label));                // continue with the next source entry
        }
    }
}

/// Stores the current result value into an indexed array slot.
fn emit_store_current_value_to_array_slot(
    emitter: &mut Emitter,
    ty: &PhpType,
    array_reg: &str,
    dest_reg: &str,
    offset_reg: &str,
    index_reg: &str,
) {
    emitter.instruction(&format!("mov {}, {}", dest_reg, array_reg));           // start the destination address at the array header base
    emit_add_usize(emitter, dest_reg, 24);
    emit_scale_index_to_offset(emitter, offset_reg, index_reg, ty.stack_size());
    emit_add_reg(emitter, dest_reg, offset_reg);
    match ty.codegen_repr() {
        PhpType::Float => {
            abi::emit_store_to_address(emitter, abi::float_result_reg(emitter), dest_reg, 0);
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
            abi::emit_store_to_address(emitter, ptr_reg, dest_reg, 0);
            abi::emit_store_to_address(emitter, len_reg, dest_reg, 8);
        }
        PhpType::Void | PhpType::Never => {}
        _ => {
            abi::emit_store_to_address(emitter, abi::int_result_reg(emitter), dest_reg, 0);
        }
    }
}

/// Returns a common pushed argument type for branch-merged callback args.
fn widen_callback_arg_type(left: &PhpType, right: &PhpType) -> PhpType {
    if left == right {
        return left.clone();
    }
    if matches!(left, PhpType::Mixed | PhpType::Union(_))
        || matches!(right, PhpType::Mixed | PhpType::Union(_))
    {
        return PhpType::Mixed;
    }
    if *left == PhpType::Str || *right == PhpType::Str {
        return PhpType::Str;
    }
    if *left == PhpType::Float || *right == PhpType::Float {
        return PhpType::Float;
    }
    if *left == PhpType::Void {
        return right.clone();
    }
    if *right == PhpType::Void {
        return left.clone();
    }
    left.clone()
}

/// Throws a catchable `ArgumentCountError` for a descriptor missing a required argument.
fn emit_call_user_func_array_missing_arg_error(emitter: &mut Emitter, data: &mut DataSection) {
    emit_invoker_throwable(
        emitter, data, "_spl_argument_count_error_class_id",
        "call_user_func_array(): missing required argument",
    );
}

/// Throws a compact builtin throwable whose persisted message sits in the string-result
/// registers, through the invoker's argument-owner escape boundary.
fn emit_invoker_dynamic_throwable(emitter: &mut Emitter, class_id_symbol: &str) {
    let (text_ptr, text_len) = abi::string_result_regs(emitter);
    abi::emit_push_reg_pair(emitter, text_ptr, text_len);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x0, #56");                                 // request the compact Throwable payload
            emitter.instruction("bl __rt_heap_alloc");                          // allocate the catchable builtin throwable
            emitter.instruction("mov x9, #6");                                  // heap kind 6 identifies a throwable object
            emitter.instruction("str x9, [x0, #-8]");                           // stamp the allocation before acquiring its PHP handle
            emitter.instruction("bl __rt_object_handle_acquire");               // assign the object its runtime handle
            abi::emit_load_symbol_to_reg(emitter, "x9", class_id_symbol, 0);
            emitter.instruction("str x9, [x0]");                                // identify the requested builtin throwable class
            abi::emit_load_temporary_stack_slot(emitter, "x9", 0);
            emitter.instruction("str x9, [x0, #8]");                            // store the persisted diagnostic bytes
            abi::emit_load_temporary_stack_slot(emitter, "x9", 8);
            emitter.instruction("str x9, [x0, #16]");                           // store the diagnostic byte length
            emitter.instruction("str xzr, [x0, #24]");                          // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(
                emitter, "x0",
            );
            emitter.instruction("str xzr, [x0, #40]");                          // previous exception defaults to null
            abi::emit_release_temporary_stack(emitter, 16);
            abi::emit_store_reg_to_symbol(emitter, "x0", "_exc_value", 0);
            emitter.instruction("b __rt_throw_current");                        // release argument guards and enter PHP exception handling
        }
        Arch::X86_64 => {
            emitter.instruction("mov eax, 56");                                 // request the compact Throwable payload
            emitter.instruction("call __rt_heap_alloc");                        // allocate the catchable builtin throwable
            abi::emit_load_int_immediate(
                emitter,
                "r10",
                crate::codegen_support::sentinels::x86_64_heap_kind_word(6) as i64,
            );
            emitter.instruction("mov QWORD PTR [rax - 8], r10");                // stamp the canonical throwable heap kind
            emitter.instruction("call __rt_object_handle_acquire");             // assign the object its runtime handle
            abi::emit_load_symbol_to_reg(emitter, "r10", class_id_symbol, 0);
            emitter.instruction("mov QWORD PTR [rax], r10");                    // identify the requested builtin throwable class
            abi::emit_load_temporary_stack_slot(emitter, "r10", 0);
            emitter.instruction("mov QWORD PTR [rax + 8], r10");                // store the persisted diagnostic bytes
            abi::emit_load_temporary_stack_slot(emitter, "r10", 8);
            emitter.instruction("mov QWORD PTR [rax + 16], r10");               // store the diagnostic byte length
            emitter.instruction("mov QWORD PTR [rax + 24], 0");                 // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(
                emitter, "rax",
            );
            emitter.instruction("mov QWORD PTR [rax + 40], 0");                 // previous exception defaults to null
            abi::emit_release_temporary_stack(emitter, 16);
            abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);
            emitter.instruction("jmp __rt_throw_current");                      // release argument guards and enter PHP exception handling
        }
    }
}

/// Throws a compact builtin throwable through the invoker's argument-owner escape boundary.
fn emit_invoker_throwable(
    emitter: &mut Emitter,
    data: &mut DataSection,
    class_id_symbol: &str,
    message: &str,
) {
    let (message_label, message_len) = data.add_string(message.as_bytes());
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x0, #56");                                 // request the compact Throwable payload
            emitter.instruction("bl __rt_heap_alloc");                          // allocate the catchable builtin throwable
            emitter.instruction("mov x9, #6");                                  // heap kind 6 identifies a throwable object
            emitter.instruction("str x9, [x0, #-8]");                           // stamp the allocation before acquiring its PHP handle
            emitter.instruction("bl __rt_object_handle_acquire");               // assign the object its runtime handle
            abi::emit_load_symbol_to_reg(emitter, "x9", class_id_symbol, 0);
            emitter.instruction("str x9, [x0]");                                // identify the requested builtin throwable class
            abi::emit_symbol_address(emitter, "x9", &message_label);
            emitter.instruction("str x9, [x0, #8]");                            // store the immutable diagnostic bytes
            abi::emit_load_int_immediate(emitter, "x9", message_len as i64);
            emitter.instruction("str x9, [x0, #16]");                           // store the diagnostic byte length
            emitter.instruction("str xzr, [x0, #24]");                          // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(
                emitter, "x0",
            );
            emitter.instruction("str xzr, [x0, #40]");                          // previous exception defaults to null
            abi::emit_store_reg_to_symbol(emitter, "x0", "_exc_value", 0);
            emitter.instruction("b __rt_throw_current");                        // release argument guards and enter PHP exception handling
        }
        Arch::X86_64 => {
            emitter.instruction("mov eax, 56");                                 // request the compact Throwable payload
            emitter.instruction("call __rt_heap_alloc");                        // allocate the catchable builtin throwable
            abi::emit_load_int_immediate(
                emitter,
                "r10",
                crate::codegen_support::sentinels::x86_64_heap_kind_word(6) as i64,
            );
            emitter.instruction("mov QWORD PTR [rax - 8], r10");                // stamp the canonical throwable heap kind
            emitter.instruction("call __rt_object_handle_acquire");             // assign the object its runtime handle
            abi::emit_load_symbol_to_reg(
                emitter,
                "r10",
                class_id_symbol,
                0,
            );
            emitter.instruction("mov QWORD PTR [rax], r10");                    // identify the requested builtin throwable class
            abi::emit_symbol_address(emitter, "r10", &message_label);
            emitter.instruction("mov QWORD PTR [rax + 8], r10");                // store the immutable diagnostic bytes
            abi::emit_load_int_immediate(emitter, "r10", message_len as i64);
            emitter.instruction("mov QWORD PTR [rax + 16], r10");               // store the diagnostic byte length
            emitter.instruction("mov QWORD PTR [rax + 24], 0");                 // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(
                emitter, "rax",
            );
            emitter.instruction("mov QWORD PTR [rax + 40], 0");                 // previous exception defaults to null
            abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);
            emitter.instruction("jmp __rt_throw_current");                      // release argument guards and enter PHP exception handling
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::{Platform, Target};

    /// A full eval catalog must not duplicate identical owner visitors for every signature.
    #[test]
    fn invokers_share_owner_visitors_by_layout_on_every_target() {
        let signature = crate::types::first_class_callable_builtin_sig("strlen").unwrap();
        let defaults = vec![None; signature.params.len()];
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            let mut data = DataSection::new();
            for label in ["first_owner_invoker", "second_owner_invoker"] {
                let invoker = RuntimeCallableInvoker {
                    label, sig: &signature, captures: &[], mbstring_operation: None,
                    mbstring_variable_ref_warnings: false, owns_string_return: false,
                    php_return_status: false, defaults: &defaults,
                    scalar_guards: None,
                    reject_surplus_args: false,
                };
                emit_runtime_callable_invoker_impl(&mut emitter, &mut data, &invoker, true);
            }
            let assembly = emitter.output();
            assert_eq!(assembly.matches("first_owner_invoker__gc_argument_owners:").count(), 1,
                "{name}: emit the shared layout once");
            assert!(!assembly.contains("second_owner_invoker__gc_argument_owners:"),
                "{name}: equivalent invokers reuse the first visitor");
            assert_eq!(assembly.matches("__rt_gc_frame_owner_slot").count(), signature.params.len() + 2,
                "{name}: the shared visitor covers arguments, result and pending exception");
        }
    }

    /// Identical signatures cannot share an invoker when their string-result owner contracts differ.
    #[test]
    fn invoker_cache_separates_owned_and_borrowed_string_returns() {
        let sig = crate::types::first_class_callable_builtin_sig("trim").unwrap();
        let defaults: InvokerDefaults = vec![None; sig.params.len()];
        let mut state = crate::codegen::shared_state::SharedCodegenState::default();
        state.cache_runtime_callable_invoker(&sig, &[], false, false, &defaults, 0, None, false, "borrowed_result");
        assert!(state
            .runtime_callable_invoker(&sig, &[], true, false, &defaults, 0, None, false)
            .is_none());
        state.cache_runtime_callable_invoker(&sig, &[], true, false, &defaults, 0, None, false, "owned_result");
        assert_eq!(
            state
                .runtime_callable_invoker(&sig, &[], false, false, &defaults, 0, None, false)
                .as_deref(),
            Some("borrowed_result")
        );
        assert_eq!(
            state
                .runtime_callable_invoker(&sig, &[], true, false, &defaults, 0, None, false)
                .as_deref(),
            Some("owned_result")
        );
    }

    /// A builtin's invoker, which refuses surplus arguments, never shares a body with a user
    /// function invoker of the same signature, which accepts and ignores them.
    #[test]
    fn invoker_cache_separates_surplus_argument_policies() {
        let sig = crate::types::first_class_callable_builtin_sig("trim").unwrap();
        let defaults: InvokerDefaults = vec![None; sig.params.len()];
        let mut state = crate::codegen::shared_state::SharedCodegenState::default();
        state.cache_runtime_callable_invoker(&sig, &[], false, false, &defaults, 0, None, true, "builtin_body");
        assert!(state
            .runtime_callable_invoker(&sig, &[], false, false, &defaults, 0, None, false)
            .is_none());
        assert_eq!(
            state
                .runtime_callable_invoker(&sig, &[], false, false, &defaults, 0, None, true)
                .as_deref(),
            Some("builtin_body")
        );
    }

    /// The same ABI signature cannot share one body when its defaults resolve to different values.
    ///
    /// Two classes can declare the same method shape and fold `self::` constants differently, so
    /// the RESOLVED defaults are part of the cache key, not just the signature.
    #[test]
    fn invoker_cache_separates_signatures_by_resolved_default_value() {
        let sig = crate::types::first_class_callable_builtin_sig("trim").unwrap();
        let mut left: InvokerDefaults = vec![None; sig.params.len()];
        let mut right = left.clone();
        left[0] = Some(InvokerDefaultValue::String("left".to_string()));
        right[0] = Some(InvokerDefaultValue::String("right".to_string()));
        let mut state = crate::codegen::shared_state::SharedCodegenState::default();
        state.cache_runtime_callable_invoker(&sig, &[], false, false, &left, 0, None, false, "left_body");
        assert!(state
            .runtime_callable_invoker(&sig, &[], false, false, &right, 0, None, false)
            .is_none());
        assert_eq!(
            state
                .runtime_callable_invoker(&sig, &[], false, false, &left, 0, None, false)
                .as_deref(),
            Some("left_body")
        );
    }

    /// Restoring concat state copies borrowed strings but leaves a transferred owner intact on every ABI.
    #[test]
    fn invoker_string_result_copy_respects_callee_ownership_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for owned in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                restore_concat_offset_after_nested_call(&mut emitter, &PhpType::Str, owned, false, "owned_result");
                let asm = emitter.output();
                assert_eq!(asm.contains("__rt_str_persist"), !owned, "{name}: {owned}");
                assert!(asm.contains("_concat_off"), "{name}: {owned}");
            }
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            restore_concat_offset_after_nested_call(&mut emitter, &PhpType::Str, false, true, "owned_result");
            let asm = emitter.output();
            assert!(asm.contains("__rt_str_persist"), "{name}");
            assert!(asm.contains("owned_result:"), "{name}");
            assert!(asm.contains(if name.ends_with("x86_64") { "test r11, r11" } else { "cbnz x15" }), "{name}");
        }
    }

    /// Mixed-element array invokers transfer the raw return owner into the result box.
    #[test]
    fn invoker_mixed_array_results_transfer_the_raw_owner_on_all_targets() {
        let ty = PhpType::Array(Box::new(PhpType::Mixed));
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_boxed_invoker_return(&mut emitter, &ty);
            let asm = emitter.output();
            assert_eq!(asm.matches("__rt_mixed_from_value").count(), 1, "{name}");
            assert_eq!(asm.matches("__rt_decref_array").count(), 1, "{name}");
            assert!(
                asm.find("__rt_mixed_from_value").unwrap()
                    < asm.find("__rt_decref_array").unwrap(),
                "{name}",
            );
        }
    }

    /// Refcounted invoker results transfer the callee's owner into their returned Mixed box.
    #[test]
    fn invoker_refcounted_results_transfer_the_callee_owner_on_all_targets() {
        let cases = [
            (PhpType::Object("Payload".to_string()), "__rt_decref_object"),
            (
                PhpType::AssocArray {
                    key: Box::new(PhpType::Str),
                    value: Box::new(PhpType::Mixed),
                },
                "__rt_decref_hash",
            ),
            (PhpType::Callable, "__rt_callable_descriptor_release"),
        ];
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for (ty, release) in &cases {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emit_boxed_invoker_return(&mut emitter, ty);
                let asm = emitter.output();
                assert_eq!(asm.matches("__rt_mixed_from_value").count(), 1, "{name}: {ty:?}");
                assert_eq!(asm.matches(release).count(), 1, "{name}: {ty:?}");
                assert!(
                    asm.find("__rt_mixed_from_value").unwrap() < asm.find(release).unwrap(),
                    "{name}: {ty:?}",
                );
            }
        }
    }

    /// Native and eval invokers both catch cleanup failures but preserve their distinct escape ABIs.
    #[test]
    fn invoker_exception_cleanup_covers_native_and_eval_calls_on_all_targets() {
        let sig = FunctionSig {
            params: vec![("value".to_string(), PhpType::Str)],
            param_type_exprs: vec![None],
            param_attributes: vec![Vec::new()],
            defaults: vec![None],
            return_type: PhpType::Str,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false],
            declared_params: vec![true],
            variadic: None,
            deprecation: None,
            is_generator: false,
        };
        let invoker = RuntimeCallableInvoker {
            label: "owned_invoker",
            sig: &sig,
            captures: &[],
            mbstring_operation: None,
            mbstring_variable_ref_warnings: false,
            owns_string_return: false,
            php_return_status: false,
            defaults: &[None],
            scalar_guards: None,
            reject_surplus_args: false,
        };
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for eval_boundary in [false, true] {
                let mut emitter = Emitter::new(target);
                emit_runtime_callable_invoker_impl(&mut emitter, &mut DataSection::new(), &invoker, eval_boundary);
                let asm = emitter.output();
                assert!(asm.contains(&target.extern_symbol("_setjmp")), "{name}: {eval_boundary}");
                let escape_label = format!("{}_eval_escape", local_label_prefix(invoker.label, target));
                assert!(escape_label.starts_with(target.platform.local_label_prefix()), "{name}");
                let escape = asm.split_once(&format!("{escape_label}:")).unwrap().1;
                // The owner releases (one guarded cleanup per slot) run in the shared escape routine.
                assert_eq!(escape.matches("__rt_cleanup_invoke").count(), 0, "{name}: {eval_boundary}");
                assert_eq!(escape.matches(crate::codegen_support::runtime::INVOKER_EXIT_ESCAPE).count(), 1,
                    "{name}: {eval_boundary}");
                assert_eq!(asm.matches(crate::codegen_support::runtime::INVOKER_EXIT_NORMAL).count(), 1,
                    "{name}: {eval_boundary}");
                assert_eq!(asm.matches("__elephc_invoker_args_abort").count() >= 1, true, "{name}");
                assert_eq!(escape.contains("__rt_throw_current"), !eval_boundary, "{name}: {eval_boundary}");
            }
        }
    }

    /// Verifies expanded ARM64 invoker boundaries materialize far frame-slot addresses.
    #[test]
    fn arm64_invoker_boundary_uses_large_offset_frame_helpers() {
        let mut emitter = Emitter::new(Target::new(Platform::Linux, Arch::AArch64));

        emit_invoker_exception_boundary_push(
            &mut emitter,
            INVOKER_BOUNDARY_BASE_OFFSET,
            "invoker_escape",
        );
        emit_invoker_exception_boundary_pop(&mut emitter, INVOKER_BOUNDARY_BASE_OFFSET);

        let output = emitter.output();
        assert!(INVOKER_BOUNDARY_BASE_OFFSET > 255);
        for offset in [
            INVOKER_BOUNDARY_BASE_OFFSET,
            INVOKER_BOUNDARY_BASE_OFFSET - 8,
            INVOKER_BOUNDARY_BASE_OFFSET - TRY_HANDLER_DIAG_DEPTH_OFFSET,
        ] {
            assert!(output.contains(&format!("    sub x9, x29, #{}\n", offset)));
        }
        assert!(output.contains("    str x10, [x9]\n"));
        assert!(output.contains("    ldr x10, [x9]\n"));
        assert!(!output.contains("stur x10, [x29, #-3"));
        assert!(!output.contains("ldur x10, [x29, #-3"));
    }

    /// Associative references adapt both managed entries and direct markers for object callees.
    #[test]
    fn hash_reference_storage_uses_target_adaptation_on_all_targets() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
            let mut ctx =
                InvokerEmitContext::new("hash_ref", owners, false, false, Vec::new(), target);
            let mut data = DataSection::new();
            let sig = crate::types::first_class_callable_builtin_sig("trim").unwrap();
            push_loaded_mixed_hash_value_ref_arg(
                Some(&PhpType::Object("Payload".to_string())),
                0,
                &sig,
                &mut emitter,
                &mut ctx,
                &mut data,
            );

            let assembly = emitter.output();
            let entry_label = assembly
                .lines()
                .find(|line| line.contains("hash_invoker_entry_reference") && line.ends_with(':'))
                .unwrap_or_else(|| panic!("{name}: missing managed-entry label: {assembly}"));
            let direct_label = assembly
                .lines()
                .find(|line| line.contains("hash_invoker_ref_direct") && line.ends_with(':'))
                .unwrap_or_else(|| panic!("{name}: missing direct-marker label: {assembly}"));
            let boxed_label = assembly
                .lines()
                .find(|line| line.contains("hash_invoker_ref_boxed") && line.ends_with(':'))
                .unwrap_or_else(|| panic!("{name}: missing boxed-marker label: {assembly}"));
            let entry_start = assembly.find(entry_label).unwrap();
            let direct_start = assembly.find(direct_label).unwrap();
            let boxed_start = assembly.find(boxed_label).unwrap();
            let entry_path = &assembly[entry_start..direct_start];
            let direct_path = &assembly[direct_start..boxed_start];
            let payload_address = match target.arch {
                Arch::AArch64 => "add x0, x0, #8",
                Arch::X86_64 => "add rax, 8",
            };
            for (path_name, path) in [("managed entry", entry_path), ("direct marker", direct_path)] {
                assert!(path.contains("__rt_heap_kind"), "{name} {path_name}: {path}");
                assert!(path.contains(payload_address), "{name} {path_name}: {path}");
            }
        }
    }

    /// Ref-cell markers retain source tag 7 directly instead of creating nested Mixed boxes.
    #[test]
    fn invoker_mixed_ref_cell_values_bypass_reboxing_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
            let mut ctx = InvokerEmitContext::new("mixed_ref_cell", owners, false, false, Vec::new(), target);
            let label = format!("{}_invoker_ref_mixed_0", local_label_prefix("mixed_ref_cell", target));
            let (ref_cell_reg, source_tag_reg, branch) = match target.arch {
                Arch::AArch64 => ("x19", "x20", format!("b.eq {label}")),
                Arch::X86_64 => ("r12", "r13", format!("je {label}")),
            };

            emit_materialize_invoker_ref_cell_value_inline(
                ref_cell_reg,
                source_tag_reg,
                &mut emitter,
                &mut ctx,
            );

            let asm = emitter.output();
            let boxed = asm.find("__rt_mixed_from_value").unwrap();
            let mixed = asm.find(&format!("{label}:")).unwrap();
            let retained = asm[mixed..].find("__rt_incref").unwrap() + mixed;
            let done = asm.find(&format!("{}_invoker_ref_materialized_3:", local_label_prefix("mixed_ref_cell", target))).unwrap();
            assert!(asm.contains(&branch), "{name}: {asm}");
            assert!(boxed < mixed && mixed < retained && retained < done, "{name}: {asm}");
            assert_eq!(asm.matches("__rt_mixed_from_value").count(), 1, "{name}: {asm}");
            assert_eq!(asm.matches("__rt_incref").count(), 1, "{name}: {asm}");
        }
    }

    /// Marker value reads select the nullable-integer slot's runtime tag on every target.
    #[test]
    fn invoker_tagged_scalar_reference_values_read_the_dynamic_tag_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
            let mut ctx = InvokerEmitContext::new("tagged_ref_value", owners, false, false, Vec::new(), target);
            let (storage, source_tag, load_tag) = match target.arch {
                Arch::AArch64 => ("x19", "x20", "ldr x20, [x19, #8]"),
                Arch::X86_64 => ("r12", "r13", "mov r13, QWORD PTR [r12 + 8]"),
            };
            emit_materialize_invoker_ref_cell_value_inline(storage, source_tag, &mut emitter, &mut ctx);
            let assembly = emitter.output();
            assert!(assembly.contains(load_tag), "{name}: {assembly}");
            assert!(assembly.find(load_tag).unwrap() < assembly.find("__rt_mixed_from_value").unwrap(), "{name}");
        }
    }

    /// Every site calls the one shared ref-cell routine instead of inlining the decode, on every target.
    #[test]
    fn invoker_ref_cell_value_sites_call_one_shared_routine_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
            let mut ctx = InvokerEmitContext::new("shared_ref_cell", owners, false, false, Vec::new(), target);
            let mut data = DataSection::new();
            let (source_cell, source_tag, move_cell, move_tag) = match target.arch {
                Arch::AArch64 => ("x19", "x20", "mov x1, x19", "mov x2, x20"),
                Arch::X86_64 => ("r12", "r13", "mov rdi, r12", "mov rsi, r13"),
            };
            for _ in 0..3 {
                emit_materialize_invoker_ref_cell_value_as_mixed(source_cell, source_tag, &mut emitter, &mut ctx);
                ensure_invoker_ref_cell_value_helper(&mut emitter, &mut data);
            }
            let asm = emitter.output();
            let trimmed: Vec<&str> = asm.lines().map(str::trim_start).collect();
            let count_of = |text: &str| {
                trimmed.iter().filter(|line| **line == text || line.starts_with(&format!("{text} "))).count()
            };
            assert_eq!(count_of(move_cell), 3,
                "{name}: each site moves the cell register into the first argument register: {asm}");
            assert_eq!(count_of(move_tag), 3,
                "{name}: each site moves the tag register into the second argument register: {asm}");
            assert_no_foreign_arch_registers(name, target.arch, &asm);
            assert_eq!(asm.matches("__rt_mixed_from_value").count(), 1, "{name}: one boxing sequence in total");
            let definitions = asm.lines()
                .filter(|line| !line.starts_with(' ') && line.ends_with(&format!("{INVOKER_REF_CELL_VALUE_HELPER}:")))
                .count();
            assert_eq!(definitions, 1, "{name}: the routine is emitted exactly once: {asm}");
            let calls = asm.lines().filter(|line| {
                line.trim_start().starts_with("bl ") || line.trim_start().starts_with("call ")
            }).filter(|line| line.ends_with(INVOKER_REF_CELL_VALUE_HELPER)).count();
            assert_eq!(calls, 3, "{name}: {asm}");
        }
    }

    /// Fails when `asm` names a register of the architecture other than `arch` (token-wise, so
    /// labels and symbols that merely contain a register-like substring do not count).
    fn assert_no_foreign_arch_registers(name: &str, arch: Arch, asm: &str) {
        const X86_REGS: &[&str] = &[
            "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rsp", "rbp", "r8", "r9", "r10", "r11", "r12",
            "r13", "r14", "r15",
        ];
        for token in asm.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            let aarch64_reg = token.len() > 1
                && (token.starts_with('x') || token.starts_with('w'))
                && token[1..].chars().all(|c| c.is_ascii_digit());
            match arch {
                Arch::X86_64 => assert!(!aarch64_reg, "{name}: AArch64 register `{token}` in x86_64 output: {asm}"),
                Arch::AArch64 => assert!(!X86_REGS.contains(&token), "{name}: x86_64 register `{token}` in AArch64 output: {asm}"),
            }
        }
    }

    /// The call-site argument set-up handles sources already in place and sources that swap the
    /// argument registers, with the target's own register names.
    #[test]
    fn invoker_ref_cell_value_site_argument_setup_handles_coinciding_registers() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let (cell_arg, tag_arg) = match target.arch {
                Arch::AArch64 => ("x1", "x2"),
                Arch::X86_64 => ("rdi", "rsi"),
            };
            let site = |cell: &str, tag: &str| {
                let mut emitter = Emitter::new(target);
                let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
                let mut ctx = InvokerEmitContext::new("coinciding_ref_cell", owners, false, false, Vec::new(), target);
                emit_materialize_invoker_ref_cell_value_as_mixed(cell, tag, &mut emitter, &mut ctx);
                emitter.output()
            };

            let in_place = site(cell_arg, tag_arg);
            assert!(!in_place.contains("mov ") && !in_place.contains("stp ") && !in_place.contains("rsp"),
                "{name}: sources already in the argument registers need no set-up: {in_place}");
            assert!(in_place.contains(INVOKER_REF_CELL_VALUE_HELPER), "{name}: {in_place}");
            assert_no_foreign_arch_registers(name, target.arch, &in_place);

            let swapped = site(tag_arg, cell_arg);
            let (store, load) = match target.arch {
                Arch::AArch64 => ("stp x2, x1, [sp, #-16]!", "ldp x1, x2, [sp], #16"),
                Arch::X86_64 => ("mov QWORD PTR [rsp], rsi", "mov rdi, QWORD PTR [rsp]"),
            };
            assert!(swapped.contains(store) && swapped.contains(load),
                "{name}: swapped sources must go through the stack: {swapped}");
            assert!(swapped.find(store).unwrap() < swapped.find(load).unwrap()
                && swapped.find(load).unwrap() < swapped.find(INVOKER_REF_CELL_VALUE_HELPER).unwrap(),
                "{name}: {swapped}");
            assert_no_foreign_arch_registers(name, target.arch, &swapped);
        }
    }

    /// Concrete ref targets mutate the payload inside promoted Mixed caller storage in place.
    #[test]
    fn invoker_ref_markers_adapt_promoted_mixed_storage_to_concrete_targets() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let (storage_reg, source_tag_reg, mixed_compare, payload_address) = match target.arch {
                Arch::AArch64 => ("x19", "x20", "cmp x20, #7", "add x0, x0, #8"),
                Arch::X86_64 => ("r12", "r13", "cmp r13, 7", "add rax, 8"),
            };

            let mut concrete = Emitter::new(target);
            let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
            let mut concrete_ctx =
                InvokerEmitContext::new("concrete_ref", owners, false, false, Vec::new(), target);
            push_invoker_ref_storage_address(
                storage_reg,
                source_tag_reg,
                Some(&PhpType::Int),
                &mut concrete,
                &mut concrete_ctx,
            );
            let concrete_asm = concrete.output();
            assert!(concrete_asm.contains(mixed_compare), "{name}: {concrete_asm}");
            assert!(concrete_asm.contains(payload_address), "{name}: {concrete_asm}");
            assert!(concrete_asm.contains("concrete_ref_invoker_ref_storage_direct_"), "{name}: {concrete_asm}");
            assert!(concrete_asm.find("__rt_heap_kind").unwrap() < concrete_asm.find(payload_address).unwrap(),
                "{name}: only a real Mixed box can expose an interior payload address");

            let mut mixed = Emitter::new(target);
            let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
            let mut mixed_ctx = InvokerEmitContext::new("mixed_ref", owners, false, false, Vec::new(), target);
            push_invoker_ref_storage_address(
                storage_reg,
                source_tag_reg,
                Some(&PhpType::Mixed),
                &mut mixed,
                &mut mixed_ctx,
            );
            let mixed_asm = mixed.output();
            assert!(mixed_asm.contains(mixed_compare), "{name}: {mixed_asm}");
            assert!(mixed_asm.contains("__rt_heap_kind"), "{name}: raw Iterable pointers are not Mixed boxes");
            assert!(!mixed_asm.contains(payload_address), "{name}: {mixed_asm}");
        }
    }

    /// Boxed and direct object references validate their physical slot before publication.
    #[test]
    fn invoker_object_ref_markers_guard_boxed_and_direct_layouts_on_all_targets() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let (storage_reg, source_tag_reg, object_tag, payload_address) = match target.arch {
                Arch::AArch64 => ("x19", "x20", "cmp x0, #6", "add x0, x0, #8"),
                Arch::X86_64 => ("r12", "r13", "cmp rax, 6", "add rax, 8"),
            };
            let mut emitter = Emitter::new(target);
            let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
            let mut ctx =
                InvokerEmitContext::new("object_ref", owners, false, false, Vec::new(), target);
            push_invoker_ref_storage_address(
                storage_reg,
                source_tag_reg,
                Some(&PhpType::Object("PAYLOAD".to_string())),
                &mut emitter,
                &mut ctx,
            );

            let assembly = emitter.output();
            let heap_layout = assembly.find("__rt_heap_kind").unwrap();
            let tag_guard = assembly.find(object_tag).unwrap();
            let direct_tag = match target.arch {
                Arch::AArch64 => assembly.find("cmp x20, #6").unwrap(),
                Arch::X86_64 => assembly.find("cmp r13, 6").unwrap(),
            };
            let refusal = assembly.rfind("__rt_tagged_reference_argument_error").unwrap();
            let publication = assembly.rfind(payload_address).unwrap();
            assert!(
                heap_layout < tag_guard
                    && tag_guard < publication
                    && publication < direct_tag
                    && direct_tag < refusal,
                "{name}: {assembly}",
            );
            assert!(!assembly.contains("__rt_exception_matches"), "{name}: {assembly}");
        }
    }

    /// Nullable slots require matching two-word storage, while Iterable keeps a raw container slot.
    #[test]
    fn invoker_reference_layout_guards_precede_address_publication_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let (storage, source_tag, scalar_compare, lower, upper) = match target.arch {
                Arch::AArch64 => ("x9", "x10", "cmp x10, #12", "cmp x0, #2", "cmp x0, #4"),
                Arch::X86_64 => ("r11", "r10", "cmp r10, 12", "cmp rax, 2", "cmp rax, 4"),
            };
            for ty in [PhpType::TaggedScalar, PhpType::Iterable] {
                let mut emitter = Emitter::new(target);
                let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
                let mut ctx = InvokerEmitContext::new("layout_guard", owners, false, false, Vec::new(), target);
                push_invoker_ref_storage_address(storage, source_tag, Some(&ty), &mut emitter, &mut ctx);
                let assembly = emitter.output();
                assert!(assembly.find(scalar_compare).unwrap()
                    < assembly.find("__rt_tagged_reference_argument_error").unwrap(), "{name}: {ty:?}");
                if ty == PhpType::TaggedScalar {
                    assert!(!assembly.contains("__rt_heap_kind"), "{name}: a tagged source is already inline");
                } else {
                    let probe = assembly.find("__rt_heap_kind").unwrap();
                    assert!(probe < assembly.find(lower).unwrap() && probe < assembly.find(upper).unwrap(),
                        "{name}: classify the pointed-to allocation before accepting raw Iterable storage");
                }
                for line in assembly.lines() {
                    let words = line.split_whitespace().collect::<Vec<_>>();
                    if words.len() == 2 && words[1] == "__rt_tagged_reference_argument_error" {
                        assert!(matches!(words[0], "bl" | "call"), "{name}: global conditional branch {line}");
                    }
                }
            }
        }
    }

    /// Builds a source-variadic signature with a hidden `__elephc_func_argc` slot after `$a`.
    fn hidden_argc_signature() -> FunctionSig {
        let count = 3;
        FunctionSig {
            params: vec![
                ("a".to_string(), PhpType::Int),
                (crate::func_args::HIDDEN_ARGC_PARAM.to_string(), PhpType::Int),
                ("rest".to_string(), PhpType::Array(Box::new(PhpType::Mixed))),
            ],
            param_type_exprs: vec![None; count],
            param_attributes: vec![Vec::new(); count],
            defaults: vec![
                None,
                Some(crate::parser::ast::Expr::new(
                    crate::parser::ast::ExprKind::IntLiteral(0),
                    crate::span::Span::dummy(),
                )),
                None,
            ],
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false; count],
            declared_params: vec![true, false, true],
            variadic: Some("rest".to_string()),
            deprecation: None,
            is_generator: false,
        }
    }

    /// Builds a hidden-collector signature whose first collector element is the actual count.
    fn hidden_collector_signature() -> FunctionSig {
        let count = 2;
        FunctionSig {
            params: vec![
                ("a".to_string(), PhpType::Int),
                (
                    crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
                    PhpType::Array(Box::new(PhpType::Mixed)),
                ),
            ],
            param_type_exprs: vec![None; count],
            param_attributes: vec![Vec::new(); count],
            defaults: vec![
                Some(crate::parser::ast::Expr::new(
                    crate::parser::ast::ExprKind::IntLiteral(10),
                    crate::span::Span::dummy(),
                )),
                None,
            ],
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false; count],
            declared_params: vec![true, false],
            variadic: Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string()),
            deprecation: None,
            is_generator: false,
        }
    }

    /// Emits one indexed invoker body for a signature.
    fn emit_invoker_asm(target_name: &str, sig: &FunctionSig, label: &str) -> String {
        let target = Target::parse(target_name).unwrap();
        let mut emitter = Emitter::new(target);
        // Resolve through the shared folder so the emitted body sees exactly what codegen ships.
        let defaults = resolve_invoker_defaults(&crate::ir::Module::new(target), None, sig);
        let invoker = RuntimeCallableInvoker {
            label,
            sig,
            captures: &[],
            mbstring_operation: None,
            mbstring_variable_ref_warnings: false,
            owns_string_return: false,
            php_return_status: false,
            defaults: &defaults,
            scalar_guards: None,
            reject_surplus_args: false,
        };
        emit_runtime_callable_invoker_impl(&mut emitter, &mut DataSection::new(), &invoker, false);
        emitter.output()
    }

    /// A by-reference parameter emits the scope-gated warning on every supported target, and the
    /// invoker decodes the private profile word before forwarding the original scope.
    #[test]
    fn by_reference_temporary_warning_is_emitted_on_all_targets() {
        let mut sig = crate::types::first_class_callable_builtin_sig("clone").unwrap();
        sig.ref_params[0] = true;
        sig.params[0].0 = "value".to_string();
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let asm = emit_invoker_asm(name, &sig, "by_reference_warning_invoker");
            assert!(
                asm.contains("by_reference_warning_invoker_invoker_byref_warning"),
                "{name}: missing by-reference warning: {asm}"
            );
            let decode = match target.arch {
                Arch::AArch64 => "asr x0, x0, #2",
                Arch::X86_64 => "sar rax, 2",
            };
            assert!(asm.contains(decode), "{name}: missing scope decode: {asm}");
        }
    }

    /// Every target forwards the framed invocation scope after the complete PHP ABI shape.
    #[test]
    fn invoker_forwards_hidden_invocation_scope_on_all_targets() {
        let sig = crate::types::first_class_callable_builtin_sig("clone").unwrap();
        assert_eq!(sig.params.len(), 2);
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let asm = emit_invoker_asm(name, &sig, "clone_scope_invoker");
            let store = match target.arch {
                Arch::AArch64 => format!("stur x2, [x29, #-{INVOKER_SCOPE_OFFSET}]"),
                Arch::X86_64 => {
                    format!("mov QWORD PTR [rbp - {INVOKER_SCOPE_OFFSET}], rdx")
                }
            };
            let load = match target.arch {
                Arch::AArch64 => format!("ldur x0, [x29, #-{INVOKER_SCOPE_OFFSET}]"),
                Arch::X86_64 => {
                    format!("mov rax, QWORD PTR [rbp - {INVOKER_SCOPE_OFFSET}]")
                }
            };
            let stored = asm
                .find(&store)
                .unwrap_or_else(|| panic!("{name}: missing scope input store: {asm}"));
            let loaded = asm
                .find(&load)
                .unwrap_or_else(|| panic!("{name}: missing trailing scope load: {asm}"));
            let invoked = asm[loaded..]
                .find(match target.arch {
                    Arch::AArch64 => "blr x19",
                    Arch::X86_64 => "call r12",
                })
                .map(|offset| offset + loaded)
                .unwrap_or_else(|| panic!("{name}: missing target invoke: {asm}"));
            assert!(stored < loaded && loaded < invoked, "{name}: {asm}");
        }
    }

    /// Descriptor targets inherit the real PHP frame reader across their invisible wrapper.
    #[test]
    fn invokers_republish_the_php_frame_head_around_target_calls_on_all_targets() {
        let sig = crate::types::first_class_callable_builtin_sig("debug_backtrace").unwrap();
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let asm = emit_invoker_asm(name, &sig, "backtrace_invoker");
            let indirect_call = match target.arch {
                Arch::AArch64 => "blr x19",
                Arch::X86_64 => "call r12",
            };
            let call = asm
                .find(indirect_call)
                .unwrap_or_else(|| panic!("{name}: missing descriptor target call\n{asm}"));
            let before = &asm[..call];
            let after = &asm[call + indirect_call.len()..];
            let marker = "republish descriptor invoker PHP caller frame";
            let before_restore = before
                .rfind(marker)
                .unwrap_or_else(|| panic!("{name}: missing frame restore before target\n{asm}"));
            let after_restore = after
                .find(marker)
                .unwrap_or_else(|| panic!("{name}: missing frame restore after target\n{asm}"));
            assert!(
                before[before_restore..].contains("_exc_call_frame_top"),
                "{name}: pre-call restore does not publish the PHP frame head\n{asm}",
            );
            assert!(
                after[after_restore..].contains("_exc_call_frame_top"),
                "{name}: post-call restore does not publish the PHP frame head\n{asm}",
            );
        }
    }

    /// Every invoker keeps container slot 0 as the first user argument and synthesizes hidden argc.
    #[test]
    fn invokers_preserve_arg0_and_synthesize_hidden_argc_on_all_targets() {
        let sig = hidden_argc_signature();
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let asm = emit_invoker_asm(name, &sig, "public_argc");
            let (arg0, argc_slot, count_move) = if name == "linux-x86_64" {
                (
                    "mov rax, QWORD PTR [r13 + 24]",
                    "mov rax, QWORD PTR [r13 + 32]",
                    "mov rax, r14",
                )
            } else {
                (
                    "ldr x0, [x20, #24]",
                    "ldr x0, [x20, #32]",
                    "mov x0, x21",
                )
            };
            assert!(asm.contains(arg0), "{name}: public arg 0 must stay at container index 0\n{asm}");
            assert!(
                !asm.contains(argc_slot),
                "{name}: the invoker must not consume container index 1 as hidden argc\n{asm}"
            );
            assert!(
                asm.contains(count_move),
                "{name}: the invoker must synthesize argc from the public argument count\n{asm}"
            );
        }
    }

    /// Hidden collectors store the synthesized count as their first element, indexed and assoc.
    #[test]
    fn invokers_synthesize_hidden_collector_count_prefix_on_all_targets() {
        let sig = hidden_collector_signature();
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let asm = emit_invoker_asm(name, &sig, "public_collector");
            assert!(
                asm.contains("invoker_tail_count_ok"),
                "{name}: the collector must clamp and prefix the actual count\n{asm}"
            );

            let assoc = &asm[asm
                .rfind("cufa_mixed_assoc")
                .expect("the Mixed invoker emits an associative branch")..];
            let hash_new = assoc
                .find("__rt_hash_new")
                .expect("the associative variadic collector is allocated");
            let tail_loop = assoc
                .find("assoc_variadic_loop")
                .expect("the associative tail walk is emitted");
            let prefix = &assoc[hash_new..tail_loop];
            assert!(
                prefix.contains("__rt_mixed_from_value") && prefix.contains("__rt_hash_set"),
                "{name}: the count must be boxed and inserted before the associative tail\n{asm}",
            );
        }
    }
}
