//! Purpose:
//! Lowers PHP Core introspection operations that require the current lexical scope.
//!
//! Called from:
//! - `super::function_calls::lower_function_call()` before registry lowering.
//!
//! Key details:
//! - `get_defined_vars()` supports direct calls and PHP's explicit `call_user_func*` forms.

use super::*;

/// Builds `get_defined_vars()` from the definitely visible locals at its direct call site.
pub(super) fn lower_get_defined_vars(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != "get_defined_vars" || !args.is_empty() {
        return None;
    }
    Some(lower_visible_defined_vars(ctx, expr))
}

/// Builds PHP's `$GLOBALS` array from the program globals this frame can address.
///
/// Main has every top-level PHP variable in its own frame, so the visible-local projection is
/// the top-level symbol table at that point. Inside a function, only `global $name` aliases and
/// superglobals spelled in this body have frame slots; every literal name the program creates
/// through `$GLOBALS` or declares `global` is projected from its program-global symbol once its
/// written marker is set. Ordinary top-level locals that never participate in either are not
/// enumerable from a function frame and are not part of that projection.
pub(super) fn lower_globals_read(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
) -> LoweredValue {
    let mut names: Vec<String> = if ctx.in_main {
        ctx.visible_local_names()
    } else {
        ctx.local_slots
            .keys()
            .filter(|name| {
                let kind = ctx.local_kinds.get(*name).copied().unwrap_or(LocalKind::PhpLocal);
                let slot = ctx.local_slots[*name];
                (kind == LocalKind::GlobalAlias || crate::superglobals::is_superglobal(name))
                    && ctx.slot_is_initialized(slot)
            })
            .cloned()
            .collect()
    };
    // Top-level locals keep PHP's declaration/insertion order. A function projection only has
    // `global` aliases and spelled superglobals, whose previous order was sorted for
    // determinism; the added program globals below are sorted for the same reason.
    if !ctx.in_main {
        names.sort();
    }
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Mixed),
    };
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(
            (names.len() + ctx.all_global_var_names.len()) as u32,
        )),
        hash_ty,
        Op::HashNew.default_effects(),
        Some(expr.span),
    );
    for name in &names {
        let program_backed = if ctx.in_main {
            ctx.local_uses_global_storage(name) && !crate::superglobals::is_superglobal(name)
        } else {
            ctx.local_kinds.get(name).copied() == Some(LocalKind::GlobalAlias)
                && !crate::superglobals::is_superglobal(name)
        };
        if program_backed {
            append_written_global(ctx, hash.value, name, expr);
        } else {
            append_projected_local(ctx, hash.value, name, expr);
        }
    }
    let visible: std::collections::HashSet<&str> =
        names.iter().map(String::as_str).collect();
    let mut extras: Vec<String> = ctx
        .all_global_var_names
        .union(&ctx.global_write_names)
        .filter(|name| {
            !visible.contains(name.as_str()) && !crate::superglobals::is_superglobal(name)
        })
        .cloned()
        .collect();
    extras.sort();
    for name in extras {
        append_written_global(ctx, hash.value, &name, expr);
    }
    hash
}

/// Loads a live scope binding only inside the predecessor that proves its presence.
fn insert_scope_binding(ctx: &mut LoweringContext<'_, '_>, name: &str,
    hash: LoweredValue, expr: &Expr,
) {
    let key = lower_string_literal(ctx, name, expr);
    let value = ctx.load_local(name, Some(expr.span));
    let value = box_value_as_mixed(ctx, value, expr.span);
    let mut roots = Vec::new();
    let value = root_array_literal_item(ctx, value, expr.span, &mut roots);
    ctx.emit_void(Op::HashSet, vec![hash.value, key.value, value.value], None,
        Op::HashSet.default_effects(), Some(expr.span));
    for slot in roots.into_iter().rev() {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
}

/// Appends one definitely initialized local (or superglobal) to a `$GLOBALS` projection.
fn append_projected_local(
    ctx: &mut LoweringContext<'_, '_>,
    hash: crate::ir::ValueId,
    name: &str,
    expr: &Expr,
) {
    let key = lower_string_literal(ctx, name, expr);
    let value = ctx.load_local(name, Some(expr.span));
    let value = box_value_as_mixed(ctx, value, expr.span);
    ctx.emit_void(
        Op::HashSet,
        vec![hash, key.value, value.value],
        None,
        Op::HashSet.default_effects(),
        Some(expr.span),
    );
}

/// Appends one program global to a `$GLOBALS` projection only after its written marker is set.
fn append_written_global(
    ctx: &mut LoweringContext<'_, '_>,
    hash: crate::ir::ValueId,
    name: &str,
    expr: &Expr,
) {
    let written = ctx.global_written(name, expr.span);
    let write_block = ctx
        .builder
        .create_named_block("globals.projection.write", Vec::new());
    let merge = ctx
        .builder
        .create_named_block("globals.projection.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: written.value,
        then_target: write_block,
        then_args: Vec::new(),
        else_target: merge,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(write_block);
    let key = lower_string_literal(ctx, name, expr);
    let value = ctx.load_program_global(name, expr.span);
    ctx.emit_void(
        Op::HashSet,
        vec![hash, key.value, value.value],
        None,
        Op::HashSet.default_effects(),
        Some(expr.span),
    );
    ctx.builder
        .terminate(Terminator::Br { target: merge, args: Vec::new() });
    ctx.builder.position_at_end(merge);
}

/// Builds the associative array of locals visible at the current lexical call site.
pub(super) fn lower_visible_defined_vars(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
) -> LoweredValue {
    // `visible_local_names` already drops every compiler-generated frame and parser temporary,
    // which matters far beyond `func_*` users: once the backtrace gate fires, EVERY function in
    // the program receives the hidden argument collector.
    let names = ctx.visible_local_names();
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Mixed),
    };
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(names.len() as u32)),
        hash_ty,
        Op::HashNew.default_effects(),
        Some(expr.span),
    );
    for name in names {
        let slot = ctx.local_slots[&name];
        if ctx.builder.function().flags.tracks_local_binding_state {
            crate::ir_lower::local_binding_state::when_bound(ctx, slot, expr.span,
                |ctx| insert_scope_binding(ctx, &name, hash, expr));
        } else {
            insert_scope_binding(ctx, &name, hash, expr);
        }
    }
    hash
}
