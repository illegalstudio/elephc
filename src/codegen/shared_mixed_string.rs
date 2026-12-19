//! Purpose:
//! Emits the shared `Mixed` string-context helpers, so the per-class `__toString`
//! dispatch ladder exists once per program instead of once per string context.
//!
//! Called from:
//! - `crate::codegen::block_emit::emit_module()` before the module's own functions.
//!
//! Key details:
//! - A boxed `Mixed` reaching a string context has to find `__toString` on whatever
//!   class it turns out to hold, and the ladder that does so carries one arm per
//!   candidate class. It was emitted inline at every site: measured on
//!   `examples/iterators`, 12 sites of 592 identical lines, 19.3% of the emitted
//!   assembly. The identical length is what proves it was a verbatim copy.
//! - The ladder is MOVED, not replaced. Its arms remain the same code path, so what
//!   can go wrong here is structural — a bad register or a missing symbol — and not a
//!   silently different dispatch. A dense `class_id -> __toString` table was rejected
//!   for that reason: vtable slots are numbered per class, in declaration order, which
//!   is exactly why the ladder exists.
//! - The helpers take the boxed pointer in the INT RESULT register, not an argument
//!   register, because that is where the inlined sequence already had it. The frame that
//!   makes this possible lives in `crate::codegen::shared_helper`.

use crate::codegen::context::FunctionContext;
use crate::codegen::data_section::DataSection;
use crate::codegen::emit::Emitter;
use crate::codegen::shared_state::SharedCodegenState;
use crate::ir::{Function, IrType, Module};
use crate::types::PhpType;

use super::lower_inst::{emit_mixed_string_dispatch_from_result, MixedStringContextMode};
use super::shared_helper::{emit_shared_helper, helper_value};
use super::Result;

/// Label of the helper that leaves the string result of a boxed `Mixed`.
pub(super) const MIXED_TO_STRING_LABEL: &str = "_eir_shared_mixed_to_string";
/// Label of the helper that writes a boxed `Mixed` to stdout.
pub(super) const MIXED_ECHO_LABEL: &str = "_eir_shared_mixed_echo";

/// Returns whether this module shares the ladder for one string-context mode.
///
/// TWO conditions, and the second is not optional. A module with no candidate class has
/// a ladder that is only the conversion fallback plus a fatal, so routing it through a
/// call costs more than it saves. And a mode reached from a SINGLE site pays for a whole
/// helper body to remove one copy of it: measured before this condition existed,
/// `fizzbuzz` grew 13 588 -> 15 528 bytes of `__text` and `reflection` 366 984 -> 370 036,
/// while the many-site programs fell by 16-19%.
///
/// The emitter and the call sites both ask THIS function, so they cannot disagree about
/// whether a helper exists — a disagreement would either leave an unresolved label or
/// emit a body nothing calls.
pub(super) fn module_shares_mixed_string_ladder(
    module: &Module,
    mode: &MixedStringContextMode,
    shared: &mut SharedCodegenState,
) -> bool {
    let mode_index = match mode {
        MixedStringContextMode::Result => 0,
        MixedStringContextMode::Stdout => 1,
    };
    if let Some(cached) = shared.mixed_string_sharing(mode_index) {
        return cached;
    }
    let shares =
        module_has_tostring_candidate(module) && mixed_string_site_count(module, mode) >= 2;
    shared.set_mixed_string_sharing(mode_index, shares);
    shares
}

/// Returns whether any class publishes a no-argument `__toString`, the arms' source.
fn module_has_tostring_candidate(module: &Module) -> bool {
    let method_key = crate::names::php_symbol_key("__toString");
    module.class_infos.iter().any(|(class_name, class_info)| {
        if !module.required_runtime_features.phar_archive
            && phar_archive_helper_class(module, class_name)
        {
            return false;
        }
        class_info
            .methods
            .get(&method_key)
            .is_some_and(|signature| signature.params.is_empty())
    })
}

/// Returns whether a class's emitted `__toString` can reach the optional elephc-phar bridge.
fn phar_archive_helper_class(module: &Module, class_name: &str) -> bool {
    let key = class_name.trim_start_matches('\\').to_ascii_lowercase();
    if matches!(key.as_str(), "phar" | "phardata" | "pharfileinfo") {
        return true;
    }
    let mut current = Some(class_name.trim_start_matches('\\'));
    let mut seen = std::collections::HashSet::new();
    while let Some(name) = current {
        if name.eq_ignore_ascii_case("Phar") {
            return true;
        }
        if !seen.insert(name.to_string()) {
            break;
        }
        current = module
            .class_infos
            .get(name)
            .and_then(|info| info.parent.as_deref())
            .map(|parent| parent.trim_start_matches('\\'));
    }
    false
}

/// Counts the string contexts of one mode across every body this module emits.
///
/// Over-counting only wastes a helper body; under-counting only keeps a site inline.
/// Neither can produce a call to a label that was not emitted, because the routing
/// decision reads the same count.
fn mixed_string_site_count(module: &Module, mode: &MixedStringContextMode) -> usize {
    module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .map(|function| {
            function
                .instructions
                .iter()
                .filter(|inst| instruction_is_mixed_string_site(function, inst, mode))
                .count()
        })
        .sum()
}

/// Returns whether one instruction is a boxed-Mixed string context of the given mode.
///
/// An inline ladder holds its receiver in the reserved nested-call register. Neither `Cast`
/// nor `EchoValue` is register-neutral in `frame::function_may_use_nested_call_reg`, so every
/// frame containing such a site saves that register.
fn instruction_is_mixed_string_site(
    function: &Function,
    inst: &crate::ir::Instruction,
    mode: &MixedStringContextMode,
) -> bool {
    let matches_op = match mode {
        MixedStringContextMode::Result => {
            // `(string) $mixed` and `strval($mixed)` reach the `__toString` ladder exactly as an
            // implicit coercion does; the two immediates differ only in recording where the cast
            // came from. Reading only one of them left a function that reaches the ladder without
            // the nested-call register's save slot, which is the hazard the caller documents.
            inst.op == crate::ir::Op::Cast
                && matches!(
                    inst.immediate,
                    Some(
                        crate::ir::Immediate::CastTarget(IrType::Str)
                            | crate::ir::Immediate::ExplicitCastTarget(IrType::Str)
                    )
                )
        }
        MixedStringContextMode::Stdout => inst.op == crate::ir::Op::EchoValue,
    };
    if !matches_op {
        return false;
    }
    inst.operands.first().is_some_and(|operand| {
        function.value(*operand).is_some_and(|value| {
            matches!(
                value.php_type.codegen_repr(),
                PhpType::Mixed | PhpType::Union(_)
            )
        })
    })
}

/// Returns the helper label a string context in `ctx` should call, if any.
///
/// `None` inside a helper itself, which is what stops the body from calling into the
/// label it is defining.
pub(super) fn shared_ladder_label(
    ctx: &mut FunctionContext<'_>,
    mode: &MixedStringContextMode,
) -> Option<&'static str> {
    let label = match mode {
        MixedStringContextMode::Result => MIXED_TO_STRING_LABEL,
        MixedStringContextMode::Stdout => MIXED_ECHO_LABEL,
    };
    // Checked before the module scan: inside a helper there is nothing to decide, and this is
    // the one context where the answer must be "inline" whatever the module says.
    if ctx.function.name == label {
        return None;
    }
    let module = ctx.module;
    if !module_shares_mixed_string_ladder(module, mode, ctx.shared) {
        return None;
    }
    Some(label)
}

/// Emits both shared helpers when the module uses them.
pub(super) fn emit_shared_mixed_string_helpers(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    regalloc_linear: bool,
) -> Result<()> {
    let mut emitted = false;
    if module_shares_mixed_string_ladder(module, &MixedStringContextMode::Result, shared) {
        emit_one_helper(
            module,
            emitter,
            data,
            shared,
            regalloc_linear,
            MIXED_TO_STRING_LABEL,
            MixedStringContextMode::Result,
            PhpType::Str,
        )?;
        emitted = true;
    }
    if module_shares_mixed_string_ladder(module, &MixedStringContextMode::Stdout, shared) {
        emit_one_helper(
            module,
            emitter,
            data,
            shared,
            regalloc_linear,
            MIXED_ECHO_LABEL,
            MixedStringContextMode::Stdout,
            PhpType::Void,
        )?;
        emitted = true;
    }
    if emitted {
        // The ladder raises a PHP Error on an unconvertible object and preserves the throwable
        // frame on that path, so the runtime needs the handler-pop and shallow-clone families
        // even when the source module itself never used them.
        shared.require_mixed_string_runtime();
    }
    Ok(())
}

/// Emits one helper: frame, the shared dispatch, and the matching return.
#[allow(clippy::too_many_arguments)]
fn emit_one_helper(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
    regalloc_linear: bool,
    label: &str,
    mode: MixedStringContextMode,
    return_php_type: PhpType,
) -> Result<()> {
    emit_shared_helper(
        module,
        emitter,
        data,
        shared,
        regalloc_linear,
        label,
        return_php_type,
        &format!("--- shared mixed string context: {} ---", label),
        // The boxed pointer already sits in the int result register, which is where the
        // inlined sequence expected it, so the dispatch needs no argument shuffling.
        // `__toString` takes no arguments, so the receiver-register materializer skips the
        // helper's parameter entirely and it is never loaded.
        |ctx: &mut FunctionContext<'_>| {
            emit_mixed_string_dispatch_from_result(ctx, helper_value(), mode)
        },
    )
}
