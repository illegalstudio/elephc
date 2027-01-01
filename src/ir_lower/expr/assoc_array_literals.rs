//! Purpose:
//! Associative array literal typing and expression result inference.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//! - `crate::ir_lower::function` (closure direct-return literal key types).
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.
//! - Construction and owned operands remain rooted across later expressions and hash writes.

use super::*;

/// Lowers an associative array literal.
pub(super) fn lower_assoc_array_literal(ctx: &mut LoweringContext<'_, '_>, pairs: &[(Expr, Expr)], expr: &Expr) -> LoweredValue {
    lower_assoc_array_literal_with_guard(ctx, pairs, expr, false)
}

/// Protects a callback's partially built argument hash until invocation consumes its ownership.
pub(super) fn lower_assoc_array_literal_with_guard(
    ctx: &mut LoweringContext<'_, '_>, pairs: &[(Expr, Expr)], expr: &Expr, guarded: bool,
) -> LoweredValue {
    let hash_ty = assoc_array_literal_type_for_ir(ctx, pairs, expr);
    lower_assoc_array_literal_as(ctx, pairs, expr, guarded, hash_ty)
}

/// Lowers an associative literal into an explicitly chosen hash storage type.
///
/// The storage type drives the per-value pointer retype, so a destination of pointer values
/// (`["k" => null]` bound to `array<string, ?ptr<T>>`) stores each `null` as the word 0.
pub(super) fn lower_assoc_array_literal_as(
    ctx: &mut LoweringContext<'_, '_>,
    pairs: &[(Expr, Expr)],
    expr: &Expr,
    guarded: bool,
    hash_ty: PhpType,
) -> LoweredValue {
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(pairs.len() as u32)),
        hash_ty.clone(),
        Op::HashNew.default_effects(),
        Some(expr.span),
    );
    let owner = publish_constructed_container(ctx, hash, expr.span);
    if guarded { guard_descriptor_container(ctx, hash, expr.span); }
    for (key, value) in pairs {
        let mut roots = Vec::new();
        let reference_source = match &value.kind {
            ExprKind::Reference(inner) => Some(inner.as_ref()),
            _ => None,
        };
        let key_value = lower_expr(ctx, key);
        let key = root_array_literal_item(ctx, key_value, key.span, &mut roots);
        let staged = reference_source.and_then(|source| stage_reference_literal_source(ctx, source));
        let reference_source = staged.as_ref().or(reference_source);
        let value_expr = reference_source.unwrap_or(value);
        let value_operand = if reference_source.is_some() {
            // A reference bind creates an undefined variable silently in PHP.
            ctx.begin_quiet_undefined_reads(value_expr);
            let value = lower_reference_literal_value(ctx, value_expr)
                .unwrap_or_else(|| lower_expr(ctx, value_expr));
            ctx.end_quiet_undefined_reads();
            value
        } else {
            lower_reference_literal_value(ctx, value_expr)
                .unwrap_or_else(|| lower_expr(ctx, value_expr))
        };
        // A packed record address or `null` stored as a pointer value is the pointer word.
        let value_operand = match &hash_ty {
            PhpType::AssocArray { value: value_ty, .. } => {
                ctx.retype_packed_address_for_pointer_sink(value_operand, value_ty, Some(value.span))
            }
            _ => value_operand,
        };
        let value = root_array_literal_item(ctx, value_operand, value.span, &mut roots);
        let hash = load_published_container(ctx, owner, hash_ty.clone(), expr.span);
        ctx.emit_void(Op::HashSetValue, vec![hash.value, key.value, value.value], None, Op::HashSetValue.default_effects(), Some(expr.span));
        if let Some(source) = reference_source {
            let hash = load_published_container(ctx, owner, hash_ty.clone(), expr.span);
            bind_reference_literal_entry(ctx, hash.value, key.value, source, value_expr.span);
        }
        retire_reference_literal_source(ctx, staged.as_ref());
        if guarded { ctx.refresh_argument_array_guard(hash, expr.span); }
        for slot in roots.into_iter().rev() {
            retire_owned_call_operand(ctx, slot, expr.span);
        }
    }
    take_published_container(ctx, owner, hash_ty, expr.span)
}

/// Returns the variable a `&$name` literal element binds, staging an alias for a program global.
///
/// A global's own name cannot be rebound to the element's cell, because its value lives in the
/// global symbol. The staged alias already shares that storage, so every literal builder treats
/// it like a variable that is a reference. Pair with `retire_reference_literal_source`.
pub(super) fn stage_reference_literal_source(
    ctx: &mut LoweringContext<'_, '_>,
    source: &Expr,
) -> Option<Expr> {
    let ExprKind::Variable(name) = &source.kind else { return None; };
    let alias = ctx.stage_global_reference_alias(name, Some(source.span))?;
    Some(Expr::new(ExprKind::Variable(alias), source.span))
}

/// Releases the staged alias once the element holds its own share of the reference.
pub(super) fn retire_reference_literal_source(
    ctx: &mut LoweringContext<'_, '_>,
    staged: Option<&Expr>,
) {
    if let Some(Expr { kind: ExprKind::Variable(alias), span, .. }) = staged {
        ctx.release_ref_cell_owner(alias, Some(*span));
    }
}

/// Lowers the value inserted for one `&$name` literal element.
///
/// A variable that already owns a reference cell stores the cell's current payload, not the
/// cell pointer: `lower_expr()` reads the pointer for a Mixed ref-cell local, which would put
/// an opaque address into the hash.
pub(super) fn lower_reference_literal_value(
    ctx: &mut LoweringContext<'_, '_>,
    source: &Expr,
) -> Option<LoweredValue> {
    let ExprKind::Variable(name) = &source.kind else { return None; };
    if !ctx.is_ref_bound_local(name) {
        return None;
    }
    let slot = ctx.local_slots.get(name).copied()?;
    Some(ctx.emit_owned_value(
        Op::LoadRefCellValue,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        PhpType::Mixed,
        Op::LoadRefCellValue.default_effects(),
        Some(source.span),
    ))
}

/// Binds one `&$name` literal element to reference storage.
///
/// A variable that is already a reference must share its existing cell: creating a fresh
/// cell and rebinding the variable would leave earlier elements (`$a = [&$x]; $b = [&$x];`)
/// pointing at the old storage. Only the first element promotes the entry from its value.
pub(super) fn bind_reference_literal_entry(
    ctx: &mut LoweringContext<'_, '_>,
    hash: crate::ir::ValueId,
    key: crate::ir::ValueId,
    source: &Expr,
    span: Span,
) {
    if let ExprKind::Variable(name) = &source.kind {
        if ctx.is_ref_bound_local(name) {
            // A typed reference can be backed by a borrowed raw frame word (a caller passing a
            // plain local to `int &$x`), which has no managed cell to share with the array.
            // Installing that word as a reference entry would later dereference invalid storage,
            // so refuse the shape until typed references carry managed cells end to end.
            let local_ty = ctx.local_type(name);
            if local_ty.codegen_repr() != PhpType::Mixed {
                crate::ir_lower::diagnostics::refuse(
                    span,
                    &format!(
                        "A typed by-reference variable cannot back an array reference element: \
                         ${name} is stored as {local_ty}, but the array entry needs a managed \
                         `mixed` reference cell. Use an untyped (`mixed`) reference for the \
                         array element."
                    ),
                );
                return;
            }
            // The value slot is a dynamic alias (it may hold either a raw value or a cell),
            // so `LoadLocal` would project the payload. `LoadLocalRefCellPtr` reads the raw
            // managed-cell pointer without boxing the slot word.
            let slot = ctx
                .ref_cell_owner_slot(name)
                .or_else(|| ctx.local_slots.get(name).copied());
            if let Some(slot) = slot {
                let cell = ctx.emit_value(
                    Op::LoadLocalRefCellPtr,
                    Vec::new(),
                    Some(Immediate::LocalSlot(slot)),
                    PhpType::Pointer(None),
                    Op::LoadLocalRefCellPtr.default_effects(),
                    Some(span),
                );
                ctx.emit_void(
                    Op::RuntimeCall,
                    vec![hash, key, cell.value],
                    Some(Immediate::RuntimeCall(
                        crate::ir::RuntimeCallTarget::HashEntryBindReference,
                    )),
                    crate::ir_lower::effects_lookup::runtime_effects(),
                    Some(span),
                );
                return;
            }
        }
    }
    let cell = ctx.emit_value(
        Op::LoadArrayElemRefCell,
        vec![hash, key],
        None,
        PhpType::Mixed,
        Op::LoadArrayElemRefCell.default_effects(),
        Some(span),
    );
    bind_reference_literal_source(ctx, source, cell, PhpType::Mixed, span);
}

/// Binds the variable a `&$name` literal element aliases to the entry's managed reference cell.
///
/// The entry was just inserted with the variable's current value and promoted to a reference by
/// `LoadArrayElemRefCell`. Rebinding the local to that same cell is what makes later writes on
/// either side visible through both, exactly like PHP's reference set.
pub(super) fn bind_reference_literal_source(
    ctx: &mut LoweringContext<'_, '_>,
    source: &Expr,
    cell: LoweredValue,
    value_type: PhpType,
    span: Span,
) {
    let ExprKind::Variable(name) = &source.kind else {
        // The parser restricts reference elements to variables, so a non-variable shape cannot
        // reach this helper; leave the entry as an ordinary value rather than miscompiling.
        return;
    };
    ctx.bind_owned_local_ref_cell_ptr(name, cell, value_type, Some(span));
}

/// Returns the associative-array type for a literal that contains at least one associative
/// spread. Mirrors the type checker's `assoc_spread_literal_value_type` so EIR storage matches
/// the value types actually lowered into the hash.
///
/// `spread_storage` holds, per item, the codegen storage `spread_source_storage_type_for_ir`
/// gave a spread's source (`None` for a plain item), typed once by the caller.
pub(super) fn assoc_array_literal_type_from_spreads(
    ctx: &LoweringContext<'_, '_>,
    items: &[Expr],
    expr: &Expr,
    spread_storage: &[Option<PhpType>],
) -> PhpType {
    // Every item is typed once for the pointer probe and the merge below, so an item or spread
    // source holding a nested merge is scanned once per nesting level. The merge types a spread
    // source as an element; that is what the source's storage already is for a merge or a
    // literal source, the sources that cost a scan per level, so those reuse the storage.
    let item_types: Vec<Option<PhpType>> = items
        .iter()
        .zip(spread_storage)
        .map(|(item, storage)| match (&item.kind, storage) {
            (ExprKind::Spread(_), Some(storage)) => Some(spread_storage_probe_element_type(storage)),
            (ExprKind::Spread(_), None) => None,
            _ => Some(array_literal_element_type_for_ir(ctx, item)),
        })
        .collect();
    // Pointers and `null`s (direct, or a spread of a null-only literal) share pointer storage.
    if let Some(pointer) = pointer_literal_element_type(ctx, items, &item_types) {
        return PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(pointer),
        };
    }
    let mut value_ty = PhpType::Never;
    for ((item, storage), item_ty) in items.iter().zip(spread_storage).zip(item_types) {
        let next = match (&item.kind, storage) {
            (ExprKind::Spread(inner), Some(storage)) if spread_source_is_typed_as_element(inner) => {
                spread_storage_probe_element_type(storage)
            }
            (ExprKind::Spread(inner), _) => {
                match array_literal_element_type_for_ir(ctx, inner).codegen_repr() {
                    PhpType::Array(elem) => elem.codegen_repr(),
                    PhpType::AssocArray { value, .. } => value.codegen_repr(),
                    _ => PhpType::Mixed,
                }
            }
            (_, _) => match item_ty {
                Some(ty) => ty.codegen_repr(),
                None => array_literal_element_type_for_ir(ctx, item).codegen_repr(),
            },
        };
        value_ty = merge_ir_assoc_value_type(value_ty, next);
    }
    if matches!(value_ty, PhpType::Never) {
        return fallback_expr_type(expr);
    }
    PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(value_ty),
    }
}

/// Returns true when `spread_source_storage_type_for_ir` types `source` exactly as
/// `array_literal_element_type_for_ir` does, so a merge may reuse the storage it already has.
///
/// The storage typer special-cases three kinds only: `@expr` (typed through its operand), a
/// function call (typed from its signature when one is known) and an array read (whose logical
/// null is stripped); every other source, a lazy merge, a nested literal, an `(array)` cast, a
/// variable or a property read, goes straight to the element typer.
fn spread_source_is_typed_as_element(source: &Expr) -> bool {
    !matches!(
        source.kind,
        ExprKind::ErrorSuppress(_) | ExprKind::FunctionCall { .. } | ExprKind::ArrayAccess { .. }
    )
}

/// Returns the associative-array type that the EIR backend can faithfully materialize.
pub(super) fn assoc_array_literal_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    pairs: &[(Expr, Expr)],
    expr: &Expr,
) -> PhpType {
    if pairs.is_empty() {
        return fallback_expr_type(expr);
    }
    // Seeded from the FIRST entry rather than from a neutral element: `merge_array_key_types`
    // answers Mixed for any two different types, so folding a placeholder into it would widen
    // every literal's key type.
    let mut key_ty: Option<PhpType> = None;
    let mut value_ty: Option<PhpType> = None;
    // The pointer probe below reuses a value's type where both typers agree (a lazy merge or a
    // nested literal, the values that cost a scan per nesting level); other values keep the
    // probe's own element typing, so its pointer verdict does not change.
    let mut probe_types: Vec<Option<PhpType>> = Vec::with_capacity(pairs.len());
    for (key, value) in pairs {
        let next_key =
            assoc_array_literal_key_type_for_ir(key, &|leaf| proven_local_key_leaf_type(ctx, leaf));
        let next_value = assoc_array_literal_value_type_for_ir(ctx, value);
        probe_types.push(
            matches!(
                value.kind,
                ExprKind::Ternary { .. }
                    | ExprKind::ShortTernary { .. }
                    | ExprKind::Match { .. }
                    | ExprKind::NullCoalesce { .. }
                    | ExprKind::Assignment { .. }
                    | ExprKind::ArrayLiteral(_)
                    | ExprKind::ArrayLiteralAssoc(_)
            )
            .then(|| next_value.clone()),
        );
        key_ty = Some(match key_ty {
            Some(current) => merge_array_key_types(current, next_key),
            None => next_key,
        });
        value_ty = Some(match value_ty {
            Some(current) => merge_ir_assoc_value_type(current, next_value),
            None => next_value,
        });
    }
    let (Some(key_ty), Some(value_ty)) = (key_ty, value_ty) else {
        return fallback_expr_type(expr);
    };
    let key_ty =
        checked_assoc_literal_key_type(ctx, &ctx.loop_storage_scope, expr.span).unwrap_or(key_ty);
    let value_ty =
        pointer_literal_element_type(ctx, pairs.iter().map(|(_, value)| value), &probe_types)
            .unwrap_or(value_ty);
    PhpType::AssocArray {
        key: Box::new(key_ty),
        value: Box::new(value_ty),
    }
}

/// Returns the checker's key type for the associative literal at `span` in body `scope`.
///
/// The scope matters: a trait method body is checked once per using class, so one literal
/// span can be an `int`-keyed literal in one class and a `mixed`-keyed one in another.
///
/// This is authoritative: builtins taking the literal (`array_intersect_key`, `uksort`, ...)
/// were checked against it, so the hash must carry the same key slot or their lowering
/// rejects the operand. `assoc_array_literal_key_type_for_ir` is only the fallback for a
/// literal the checker never visited.
pub(crate) fn checked_assoc_literal_key_type(
    ctx: &LoweringContext<'_, '_>,
    scope: &str,
    span: crate::span::Span,
) -> Option<PhpType> {
    if !span.identifies_a_node() {
        return None;
    }
    ctx.assoc_literal_key_types.get(&(scope.to_string(), span)).cloned()
}

/// Returns the EIR key type one associative-literal key contributes to the hash type.
///
/// A literal key keeps the syntactic normalization (`"5"` and `1.5` are int keys, `"k"` and
/// `null` string keys). Any other key is `Int` only when `proven_array_key_type` proves an
/// int-like type for it, and `Mixed` otherwise. The syntactic typer answers `int` for any call,
/// variable, property, element or constant it cannot see, and an `Int` key slot makes
/// `array_keys()` read each string key's pointer as an integer, so its answer is never trusted.
/// `leaf` resolves the shapes that need metadata (locals, calls, members, elements); the body
/// lowering and the closure-signature predictor pass their own resolvers so the two agree.
pub(crate) fn assoc_array_literal_key_type_for_ir(
    key: &Expr,
    leaf: &dyn Fn(&Expr) -> Option<PhpType>,
) -> PhpType {
    if matches!(
        key.kind,
        ExprKind::IntLiteral(_)
            | ExprKind::BoolLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::StringLiteral(_)
            | ExprKind::Null
    ) {
        return normalized_array_key_type(key, infer_expr_type_syntactic(key));
    }
    match proven_array_key_type(key, leaf) {
        Some(ty) if array_key_type_is_int_like(&ty) => PhpType::Int,
        _ => PhpType::Mixed,
    }
}

/// Returns whether a proven logical key type always normalizes to an integer key.
///
/// Read on the logical type: the `int|float` union a `$i++` counter carries has `Mixed` as its
/// codegen representation, but PHP casts either member to the same integer key.
fn array_key_type_is_int_like(ty: &PhpType) -> bool {
    ty.is_int_float_union()
        || matches!(ty, PhpType::Int | PhpType::Bool | PhpType::False | PhpType::Float)
}

/// Returns the type of a key expression when it is proven, or `None` when it is not.
///
/// Operators whose result type does not depend on metadata are decided here; an arithmetic
/// result is int-like only when both operands are proven int-like, because `+` on arrays or
/// on overloaded objects yields no integer. Every other shape is asked of `leaf`.
pub(crate) fn proven_array_key_type(
    key: &Expr,
    leaf: &dyn Fn(&Expr) -> Option<PhpType>,
) -> Option<PhpType> {
    match &key.kind {
        ExprKind::IntLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::StringLiteral(_) => Some(infer_expr_type_syntactic(key)),
        ExprKind::Cast {
            target: CastType::Int | CastType::Float | CastType::Bool | CastType::String,
            ..
        } => Some(infer_expr_type_syntactic(key)),
        ExprKind::ErrorSuppress(inner) => proven_array_key_type(inner, leaf),
        ExprKind::Not(_) | ExprKind::InstanceOf { .. } => Some(PhpType::Bool),
        ExprKind::BinaryOp { left, op, right } => match op {
            BinOp::Eq
            | BinOp::NotEq
            | BinOp::StrictEq
            | BinOp::StrictNotEq
            | BinOp::Lt
            | BinOp::Gt
            | BinOp::LtEq
            | BinOp::GtEq
            | BinOp::And
            | BinOp::Or
            | BinOp::Xor => Some(PhpType::Bool),
            BinOp::Spaceship => Some(PhpType::Int),
            BinOp::Concat => Some(PhpType::Str),
            BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::Mod
            | BinOp::Pow
            | BinOp::ShiftLeft
            | BinOp::ShiftRight => {
                let left = proven_array_key_type(left, leaf)?;
                let right = proven_array_key_type(right, leaf)?;
                (array_key_type_is_int_like(&left) && array_key_type_is_int_like(&right))
                    .then_some(PhpType::Int)
            }
            _ => None,
        },
        ExprKind::Negate(inner) => proven_array_key_type(inner, leaf)
            .filter(array_key_type_is_int_like)
            .map(|_| PhpType::Int),
        _ => leaf(key),
    }
}

/// Resolves a key leaf from the lowering context's metadata, or `None` when it is unresolved.
///
/// Only answers backed by metadata count: a local's checked type, a user, extern or checked
/// builtin call's return, a resolved method, property or element type, or a known constant.
fn proven_local_key_leaf_type(ctx: &LoweringContext<'_, '_>, key: &Expr) -> Option<PhpType> {
    match &key.kind {
        // The checker's type for this very read comes first: a `$i++` counter reads as the
        // logical `int|float`, while its slot (and the projected physical type) is boxed
        // `Mixed`. An uninformative projection then defers to the checked local type.
        ExprKind::Variable(name) => {
            let read = ctx
                .local_value_read_types
                .get(&(ctx.loop_storage_scope.clone(), key.span, name.to_string()))
                .filter(|ty| !matches!(ty, PhpType::Mixed))
                .cloned();
            if read.is_some() {
                return read;
            }
            let projected = local_values::projected_local_value_type(ctx, name, key.span);
            match projected {
                Some(ty) if !matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) => {
                    Some(ty)
                }
                _ => ctx.local_types.get(name).cloned().or(projected),
            }
        }
        ExprKind::FunctionCall { .. } => proven_function_call_key_leaf_type(ctx, key),
        ExprKind::MethodCall { object, method, .. } => {
            method_call_expr_type_for_ir(ctx, object, method)
        }
        ExprKind::StaticMethodCall { receiver, method, .. } => {
            static_method_call_expr_type_for_ir(ctx, receiver, method)
        }
        ExprKind::PropertyAccess { object, property } => {
            property_access_expr_type_for_ir(ctx, object, property)
        }
        ExprKind::ArrayAccess { array, .. } => array_access_expr_value_type_for_ir(ctx, array),
        ExprKind::ConstRef(name) => ctx.constant_value(name.as_str()).map(|(_, ty)| ty),
        _ => None,
    }
}

/// Resolves a function-call key leaf from user, extern, or checked builtin call metadata.
///
/// Shared by the body resolver and the closure-return predictor so both read the same answer.
pub(crate) fn proven_function_call_key_leaf_type(
    ctx: &LoweringContext<'_, '_>,
    key: &Expr,
) -> Option<PhpType> {
    let ExprKind::FunctionCall { name, .. } = &key.kind else {
        return None;
    };
    let canonical = name.as_str();
    if let Some(sig) = ctx.functions.get(canonical) {
        return Some(eir_user_function_return_type(sig));
    }
    if let Some(sig) = ctx.extern_functions.get(canonical) {
        return Some(sig.return_type.clone());
    }
    if !key.span.identifies_a_node() {
        return None;
    }
    ctx.builtin_call_types.get(&key.span).cloned()
}

/// Returns the best EIR storage value type for one associative-array literal value.
///
/// A value whose own storage is the inline tagged scalar (`int|null`) is boxed: a hash entry has
/// no tagged representation (see `box_tagged_scalar_element`).
pub(super) fn assoc_array_literal_value_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    value: &Expr,
) -> PhpType {
    super::indexed_array_literals::box_tagged_scalar_element(
        assoc_array_literal_value_type_for_ir_unboxed(ctx, value),
    )
}

/// Types one associative literal value by its own storage, before boxing a tagged scalar.
fn assoc_array_literal_value_type_for_ir_unboxed(
    ctx: &LoweringContext<'_, '_>,
    value: &Expr,
) -> PhpType {
    if let Some(storage) = nullsafe_chain::result_storage_type(value) {
        return storage;
    }
    match &value.kind {
        // A reference entry's payload is a boxed Mixed cell owned by the managed reference, so
        // the hash storage stays dynamic regardless of the aliased place's declared type.
        ExprKind::Reference(_) => PhpType::Mixed,
        ExprKind::Null | ExprKind::Throw(_) => PhpType::Mixed,
        ExprKind::Cast {
            target: CastType::Array,
            expr: inner,
        } => array_cast_literal_element_type(ctx, inner),
        ExprKind::Ternary { .. }
        | ExprKind::ShortTernary { .. }
        | ExprKind::Match { .. }
        | ExprKind::NullCoalesce { .. }
        | ExprKind::Assignment { .. } => {
            // Use the actual branch-merge representation before choosing hash storage.
            ir_array_storage_type(materialized_expr_type_for_merge(ctx, value))
        }
        ExprKind::ConstRef(name) => global_constant_value_type_for_ir(ctx, name.as_str(), value.span)
            .unwrap_or_else(|| ir_array_storage_type(infer_expr_type_syntactic(value))),
        // A class constant or enum case must be typed the way `lower_scoped_constant`
        // resolves it, not by the syntactic `::class`-is-string default, or the hash
        // value-type stamp would diverge from the lowered value and corrupt reads.
        ExprKind::ScopedConstantAccess { receiver, name } => {
            scoped_constant_value_type_for_ir(ctx, receiver, name, value)
        }
        // A nested literal must be typed by the same context-aware function that will lower
        // it, not by the syntactic fallback: `infer_expr_type_syntactic` cannot see a local's
        // type, so it types every `$v` element `Int`. The outer hash then stamped its value
        // type `array<string, int>` over an inner hash really holding `array<string>`, and a
        // read through both levels returned the inner array pointer as an integer (issue
        // #984). These are the two arms `array_literal_element_type_for_ir` already carries
        // for an INDEXED outer literal, which is why `[["k" => $v]]` was always correct and
        // only `["j" => ["k" => $v]]` was wrong.
        ExprKind::ArrayLiteral(items) => {
            array_literal_type_for_ir(ctx, items, value).codegen_repr()
        }
        ExprKind::ArrayLiteralAssoc(inner_pairs) => {
            assoc_array_literal_type_for_ir(ctx, inner_pairs, value)
        }
        ExprKind::Variable(name) => ir_array_storage_type(
            local_values::projected_local_value_type(ctx, name, value.span).or_else(|| ctx.local_types
                .get(name)
                .cloned())
                .unwrap_or_else(|| infer_expr_type_syntactic(value)),
        ),
        ExprKind::FunctionCall { name, .. } => {
            let canonical = name.as_str();
            if let Some(sig) = ctx.functions.get(canonical) {
                return ir_array_storage_type(eir_user_function_return_type(sig));
            }
            if let Some(sig) = ctx.extern_functions.get(canonical) {
                return ir_array_storage_type(sig.return_type.clone());
            }
            // A builtin is in neither map, and the syntactic fallback below answers `Int` for
            // every name outside its hand-written allowlist -- which stamps the literal
            // `array<int>` and makes lowering cast the element to match (#1096). The checker
            // already asked the registry contract about this very call.
            if let Some(resolved) = builtin_call_result_type_for_ir(ctx, value.span) {
                return resolved;
            }
            ir_array_storage_type(infer_expr_type_syntactic(value))
        }
        ExprKind::MethodCall { object, method, .. } => {
            method_call_expr_type_for_ir(ctx, object, method)
                .map(materializable_array_element_type)
                .unwrap_or_else(|| ir_array_storage_type(infer_expr_type_syntactic(value)))
        }
        ExprKind::StaticMethodCall { receiver, method, .. } => {
            static_method_call_expr_type_for_ir(ctx, receiver, method)
                .map(materializable_array_element_type)
                .unwrap_or(PhpType::Mixed)
        }
        ExprKind::ArrayAccess { array, .. } => array_access_expr_value_type_for_ir(ctx, array)
            .unwrap_or(PhpType::Mixed),
        ExprKind::PropertyAccess { object, property } => property_access_expr_type_for_ir(
            ctx,
            object,
            property,
        )
        .unwrap_or_else(|| ir_array_storage_type(infer_expr_type_syntactic(value))),
        // A static buffer or pointer slot holds a raw word the syntactic `int` would cast;
        // any other static read is typed from its declaration like the load that lowers it,
        // or the syntactic `int` stamps an array element with the property's element count
        // and casts the stored value to match (#1501). A null-only slot reads back as null:
        // stamp `mixed` so the store boxes it instead of refusing the `Void` value.
        ExprKind::StaticPropertyAccess { receiver, property } => {
            static_property_word_type(ctx, receiver, property, value)
                .map(ir_array_storage_type)
                .unwrap_or_else(|| {
                    materializable_array_element_type(static_property_result_type(ctx, receiver, property, value))
                })
        }
        // A call through a runtime callable (`$f()`, `($arr[0])()`) has no syntactic return
        // type: `infer_expr_type_syntactic` answers `Int` for it, which would stamp the
        // literal with an integer element and cast away (or release) the returned string or
        // array. Keep the boxed runtime result. The same applies to a dynamic member read, a
        // dynamic `new` and a pipe, whose result the syntax cannot name either (#1501).
        ExprKind::ClosureCall { .. }
        | ExprKind::ExprCall { .. }
        | ExprKind::DynamicPropertyAccess { .. }
        | ExprKind::NewDynamic { .. }
        | ExprKind::Pipe { .. } => PhpType::Mixed,
        _ => ir_array_storage_type(infer_expr_type_syntactic(value)),
    }
}

/// Returns the EIR storage value type for a scoped-constant array value,
/// resolving a class/interface constant the same way `lower_scoped_constant`
/// lowers it so the hash value-type stamp matches the value actually stored
/// (rather than the syntactic `::class`-is-string default). Falls back to the
/// syntactic guess when the constant cannot be resolved.
pub(super) fn scoped_constant_value_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    member: &str,
    value: &Expr,
) -> PhpType {
    let class_name = scoped_constant_receiver_name(ctx, receiver);
    let normalized = class_name.trim_start_matches('\\');
    // An enum case lowers to the case *object* singleton (see `lower_scoped_constant`),
    // so the hash must box it as a Mixed cell — stamp the value type Mixed to match.
    if ctx
        .enums
        .get(normalized)
        .is_some_and(|enum_info| enum_info.cases.iter().any(|case| case.name == member))
    {
        return PhpType::Mixed;
    }
    if let Some(const_expr) = ctx.scoped_constant_value(&class_name, member) {
        return constant_initializer_type_for_ir(ctx, &const_expr);
    }
    ir_array_storage_type(infer_expr_type_syntactic(value))
}

/// Returns the storage type of the value a global constant holds, or `None` for a constant no
/// `const` statement or static `define()` declares.
///
/// The type recorded beside the value is `int` for every initializer that is not a literal, while
/// a read lowers the initializer itself. Any other recorded type is exact: `STDIN` is an integer
/// literal recorded as a resource.
pub(super) fn global_constant_value_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    span: crate::span::Span,
) -> Option<PhpType> {
    let (value, recorded) = ctx.constant_value(name)?;
    if matches!(value, ExprKind::Null) || recorded == PhpType::Int {
        return Some(constant_initializer_type_for_ir(ctx, &Expr::new(value, span)));
    }
    Some(ir_array_storage_type(recorded))
}

/// Returns the storage type a constant's initializer lowers to when the constant is read.
///
/// Containers go through the literal helpers that lower them, and an alias takes the type of the
/// constant it names. Any other expression over constants is boxed, unless its operator alone
/// decides the type: the syntactic answer does not look the operands up.
pub(super) fn constant_initializer_type_for_ir(ctx: &LoweringContext<'_, '_>, value: &Expr) -> PhpType {
    match &value.kind {
        ExprKind::Null => PhpType::Mixed,
        ExprKind::ArrayLiteral(items) => array_literal_type_for_ir(ctx, items, value),
        ExprKind::ArrayLiteralAssoc(pairs) => assoc_array_literal_type_for_ir(ctx, pairs, value),
        ExprKind::ArrayLiteralMixed(entries) => {
            assoc_array_literal_type_from_entries(ctx, entries, value)
        }
        // The receiver is already bound to the declaring class.
        ExprKind::ScopedConstantAccess { receiver, name } => {
            scoped_constant_value_type_for_ir(ctx, receiver, name, value)
        }
        ExprKind::ConstRef(name) => global_constant_value_type_for_ir(ctx, name.as_str(), value.span)
            .unwrap_or_else(|| ir_array_storage_type(infer_expr_type_syntactic(value))),
        ExprKind::BinaryOp { op: BinOp::Concat, .. } => PhpType::Str,
        _ => {
            let mut reads_constant = false;
            crate::ir_lower::initializer_reads::visit_constant_reads(value, &mut |_| {
                reads_constant = true;
            });
            if reads_constant {
                PhpType::Mixed
            } else {
                ir_array_storage_type(infer_expr_type_syntactic(value))
            }
        }
    }
}

/// Returns the PHP value shape of an array access before merge or literal storage is selected.
///
/// A PHP array read can yield null on a missing key even when its elements are non-nullable.
/// Keep that logical null here; the read itself retains its existing typed fast path.
pub(in crate::ir_lower) fn array_access_expr_value_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    array: &Expr,
) -> Option<PhpType> {
    let array_ty = match &array.kind {
        ExprKind::Variable(name) => ctx.local_types.get(name).cloned(),
        ExprKind::PropertyAccess { object, property } => {
            property_access_expr_type_for_ir(ctx, object, property)
        }
        ExprKind::ArrayLiteral(items) => Some(array_literal_type_for_ir(ctx, items, array)),
        ExprKind::ArrayLiteralAssoc(pairs) => Some(assoc_array_literal_type_for_ir(ctx, pairs, array)),
        ExprKind::ScopedConstantAccess { receiver, name } => {
            scoped_constant_array_type_for_ir(ctx, receiver, name, array)
        }
        ExprKind::ConstRef(name) => global_constant_value_type_for_ir(ctx, name.as_str(), array.span),
        // A nested read (`K::X["a"]["b"]`, `$m["a"]["b"]`) is typed by the element its inner
        // read yields.
        ExprKind::ArrayAccess { array: inner, .. } => array_access_expr_value_type_for_ir(ctx, inner)
            .or_else(|| buffer_receiver_type_for_ir(ctx, array)),
        // Any other receiver that loads a buffer (`make()[0]`, `($b ?? $c)[0]`) is typed from
        // what its own lowering loads; other receivers keep the previous syntactic answer.
        _ => buffer_receiver_type_for_ir(ctx, array),
    }?;
    if let Some((class_name, _)) = singular_object_class(&array_ty) {
        return array_access_offset_get_return_type(ctx, class_name);
    }
    match array_ty.codegen_repr() {
        // A buffer element reads as its handle word, and a miss as the invalid handle 0 rather
        // than null, so the read keeps the plain buffer type: a nullable union would box the
        // handle in a merge or literal, where an element read of it answered null.
        PhpType::Array(element) | PhpType::AssocArray { value: element, .. }
            if matches!(element.codegen_repr(), PhpType::Buffer(_)) =>
        {
            Some(element.codegen_repr())
        }
        PhpType::Array(element) | PhpType::AssocArray { value: element, .. } => Some(
            nullable_aware_branch_merge_type(&normalize_value_php_type(*element), &PhpType::Void),
        ),
        PhpType::Str => Some(PhpType::Str),
        PhpType::Mixed | PhpType::Union(_) => Some(PhpType::Mixed),
        // A packed buffer element reads as its record address, which the checker types `ptr<T>`.
        // A scalar element keeps its own type: the syntactic fallback answers `int`, which
        // truncated a `buffer<float>` element in merges and literals.
        PhpType::Buffer(elem_ty) => match normalize_value_php_type(*elem_ty).codegen_repr() {
            PhpType::Packed(class_name) => Some(PhpType::Pointer(Some(class_name))),
            scalar @ (PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Pointer(_)) => {
                Some(scalar)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Returns the array type a class or interface constant holds, for an element read of it.
///
/// Without it a read such as `Q::X['a']` fell to the syntactic answer, `int`, so a ternary or
/// match whose arms all read constant arrays stored each string arm through `str_to_i`. A
/// `static::` receiver answers `Mixed`, since a subclass may override the constant, and an
/// unresolved constant keeps the previous answer (`None`).
fn scoped_constant_array_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    name: &str,
    array: &Expr,
) -> Option<PhpType> {
    if matches!(receiver, StaticReceiver::Static) {
        return Some(PhpType::Mixed);
    }
    let class_name = scoped_constant_receiver_name(ctx, receiver);
    ctx.scoped_constant_value(&class_name, name)?;
    Some(scoped_constant_value_type_for_ir(ctx, receiver, name, array))
}

/// Returns the buffer type a receiver expression loads, or `None` when it is not a buffer.
///
/// A call, `??`, ternary, match or assignment answers through the merge predictor, which agrees
/// with the type their lowering materializes. Only a buffer answer is returned: the syntactic
/// fallback the caller keeps for everything else types an element read `int`, which truncated
/// `buffer<float>` elements read through these receivers.
fn buffer_receiver_type_for_ir(ctx: &LoweringContext<'_, '_>, receiver: &Expr) -> Option<PhpType> {
    let loaded = super::merge_temps::materialized_expr_type_for_merge(ctx, receiver);
    matches!(loaded.codegen_repr(), PhpType::Buffer(_)).then_some(loaded)
}

/// Returns the packed or extern class whose record an expression addresses, if the lowering
/// knows it.
///
/// Covers a packed buffer element, a nested packed field read, a `ptr<T>` to a packed record or
/// an extern struct returned by a call, and a local holding any of them.
fn record_class_of_expr(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> Option<String> {
    let ty = match &expr.kind {
        ExprKind::ArrayAccess { array, .. } => array_access_expr_value_type_for_ir(ctx, array),
        ExprKind::PropertyAccess { object, property } => {
            property_access_expr_type_for_ir(ctx, object, property)
        }
        ExprKind::Variable(name) => ctx.local_types.get(name).cloned(),
        // A call returning `ptr<T>` to a packed record or extern struct (`first($b)->pos`).
        ExprKind::FunctionCall { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::StaticMethodCall { .. } => {
            Some(super::merge_temps::materialized_expr_type_for_merge(ctx, expr))
        }
        _ => None,
    }?;
    let class_name = match ty.codegen_repr() {
        PhpType::Pointer(Some(class_name)) | PhpType::Packed(class_name) => class_name,
        _ => return None,
    };
    let normalized = class_name.trim_start_matches('\\');
    (ctx.packed_classes.contains_key(normalized) || ctx.extern_classes.contains_key(normalized))
        .then(|| normalized.to_string())
}

/// Returns the physical slot `$property` of `class_name` names from the current class scope.
///
/// `None` means the name is dynamic or inaccessible there.
pub(super) fn scoped_property_index(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
) -> Option<usize> {
    match crate::types::resolve_property_name(
        ctx.classes, class_name, property, ctx.current_class.as_deref(),
    ) {
        crate::types::PropertyNameResolution::ScopePrivate { index, .. } => Some(index),
        crate::types::PropertyNameResolution::Visible => {
            ctx.classes.get(class_name)?.visible_property_index(property)
        }
        _ => None,
    }
}

/// Returns the declared type for an object property expression used inside a literal.
pub(in crate::ir_lower) fn property_access_expr_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
) -> Option<PhpType> {
    // A packed or extern record field reads as its value type: a nested packed record as the
    // address of the embedded record (`ptr<T>` to the checker), a pointer field as its pointer,
    // and a scalar field as `int` (every integer width), `float` (`f32` too), `bool` or, for an
    // extern struct, `string`. The syntactic fallback answers `int` for every property read,
    // which truncated a float field in a literal or a merge, stored its raw bits under the int
    // tag in an associative literal, and read a string field as `0`.
    if let Some(record) = record_class_of_expr(ctx, object) {
        if let Some(info) = ctx.packed_classes.get(&record) {
            let field = info.fields.iter().find(|field| field.name == property)?;
            return match field.php_type.codegen_repr() {
                PhpType::Packed(inner) => Some(PhpType::Pointer(Some(inner))),
                value_ty => Some(value_ty),
            };
        }
        return ctx
            .extern_classes
            .get(&record)?
            .fields
            .iter()
            .find(|field| field.name == property)
            .map(|field| field.php_type.codegen_repr());
    }
    let class_name = instance_callable_object_class(ctx, object)?;
    let normalized = class_name.trim_start_matches('\\');
    if is_builtin_stdclass_name(normalized) {
        return Some(PhpType::Mixed);
    }
    if let Some(property_ty) = runtime_property_type_override(ctx, normalized, property) {
        return Some(normalize_value_php_type(property_ty));
    }
    let class_info = ctx.classes.get(normalized)?;
    if !property.starts_with("__elephc_")
        && crate::types::builtin_classes::has_native_dimensions(normalized, ctx.classes)
    {
        // The native property adapter returns a boxed view or null. Literal storage
        // must match that result rather than stamp a raw object payload over the cell.
        return Some(PhpType::Mixed);
    }
    // A parent's private slot precedes the child's own slot of the same name in the layout.
    let index = scoped_property_index(ctx, normalized, property)
        .or_else(|| class_info.visible_property_index(property));
    if let Some((_, ty)) = index.and_then(|index| class_info.properties.get(index)) {
        return Some(normalize_value_php_type(ty.codegen_repr()));
    }
    // A magic getter's result is whatever `__get()` returns. Without this fallback a property
    // read inside a literal fell back to the syntactic `int` stamp, which cast a CData/object
    // payload to int and truncated it (the `FFI` context's dynamic globals hit this through
    // magic `__call` argument arrays). Restrict the fallback to the FFI surface: other magic
    // classes (notably a SimpleXMLElement subclass) must keep their native-dimension result
    // typing, or a `settype()` on one of their properties takes the generic object conversion.
    if normalized.eq_ignore_ascii_case("FFI") || normalized.eq_ignore_ascii_case("FFI\\CData") {
        return magic_get_result_type(ctx, normalized).map(normalize_value_php_type);
    }
    None
}

/// Returns the declared property result type plus `null` when a nullsafe receiver may be null.
pub(super) fn nullsafe_property_access_expr_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
) -> Option<PhpType> {
    let property_type = property_access_expr_type_for_ir(ctx, object, property)?;
    let (_, nullable) = instance_callable_object_class_and_nullability(ctx, object)?;
    if nullable {
        Some(nullable_result_type(property_type))
    } else {
        Some(property_type)
    }
}

/// Returns the declared result type for an instance method call before its receiver is lowered.
pub(in crate::ir_lower) fn method_call_expr_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    method: &str,
) -> Option<PhpType> {
    let method_key = php_symbol_key(method);
    if method_key == "__invoke"
        && super::merge_temps::materialized_expr_type_for_merge(ctx, object).codegen_repr() == PhpType::Callable
    {
        return Some(PhpType::Mixed);
    }
    let Some(class_name) = instance_callable_object_class(ctx, object) else {
        return dynamic_receiver_method_call_type_for_ir(ctx, object, &method_key);
    };
    if let Some(signature) = class_method_signature(ctx, &class_name, &method_key) {
        return Some(normalize_value_php_type(crate::types::eir_value_php_type(
            &signature.return_type,
        )));
    }
    // A missing method forwarded to `__call` still produces that hook's result.
    // An undeclared return is not a precise element type: syntactic inference can
    // answer `int` for a string body, and an int stamp prints the string as `0`.
    let magic = class_method_signature(ctx, &class_name, &php_symbol_key("__call"))?;
    Some(if magic.declared_return {
        normalize_value_php_type(crate::types::eir_value_php_type(&magic.return_type))
    } else {
        PhpType::Mixed
    })
}

/// Returns the result type of a call on a receiver of no single class (a `foreach` element of
/// an untyped array, a `mixed` value), as its lowering types it: dispatch on the runtime class
/// answers the signature every declaring class shares, or a boxed `mixed`. `None` for a receiver
/// that is not dynamic. Without it a literal holding `$block->component()` was stamped by the
/// syntactic `int` and the element was cast from the `Component` the call returned.
fn dynamic_receiver_method_call_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    method_key: &str,
) -> Option<PhpType> {
    let object_ty = super::merge_temps::materialized_expr_type_for_merge(ctx, object);
    if !super::method_metadata::dynamic_method_receiver_needs_mixed_fallback(&object_ty) {
        return None;
    }
    let shared = if ctx.has_eval_barrier() {
        None
    } else {
        super::method_metadata::common_dynamic_method_signature(ctx, method_key)
    };
    Some(shared.map_or(PhpType::Mixed, |signature| normalize_value_php_type(signature.return_type)))
}

/// Returns the declared method result type plus `null` when a nullsafe receiver may be null.
pub(super) fn nullsafe_method_call_expr_type_for_ir(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    method: &str,
) -> Option<PhpType> {
    let return_type = method_call_expr_type_for_ir(ctx, object, method)?;
    let (_, nullable) = instance_callable_object_class_and_nullability(ctx, object)?;
    if nullable {
        Some(nullable_result_type(return_type))
    } else {
        Some(return_type)
    }
}

/// Merges associative-array value types for EIR storage metadata.
pub(crate) fn merge_ir_assoc_value_type(left: PhpType, right: PhpType) -> PhpType {
    ir_array_storage_type(PhpType::widen_array_branch_element(left, right))
}
