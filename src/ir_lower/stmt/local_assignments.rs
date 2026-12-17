//! Purpose:
//! Local assignment, storage contextualization, and reference assignment.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.

use super::*;

/// Lowers `$x = $x + <int literal>` and `$x = $x - <int literal>` (and so `$x += 3`, `$x -= 3`) on
/// a boxed Mixed local bound to a reference
/// cell as `Op::MixedAddInt` / `Op::MixedSubInt`.
///
/// A widened by-reference parameter holds a boxed Mixed, and the generic numeric add boxed a fresh
/// result for every step. `MixedAddInt` updates a sole-owner integer box in place instead and
/// keeps PHP's overflow, coercion, warnings and TypeErrors for every other payload; the two ops
/// share one helper that takes the operator, so the diagnostics name the written one. Plain Mixed
/// locals keep it too, because the numeric-domain passes already optimise their accumulators.
fn try_lower_ref_local_add_int(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    value: &Expr,
    span: Span,
) -> bool {
    let ExprKind::BinaryOp { left, op: binop, right } = &value.kind else {
        return false;
    };
    let (ExprKind::Variable(variable), ExprKind::IntLiteral(addend)) = (&left.kind, &right.kind) else {
        return false;
    };
    use crate::parser::ast::BinOp;
    let op = match binop {
        BinOp::Add => Op::MixedAddInt,
        BinOp::Sub if *addend != i64::MIN => Op::MixedSubInt,
        _ => return false,
    };
    if variable != name
        || !ctx.has_local_slot(name)
        || !ctx.is_ref_bound_local(name)
        || !matches!(ctx.local_type(name).codegen_repr(), PhpType::Mixed)
    {
        return false;
    }
    crate::ir_lower::local_definedness::define_before_increment(ctx, name, span);
    let old = ctx.load_local(name, Some(span));
    let new = ctx.emit_value(
        op,
        vec![old.value],
        Some(Immediate::I64(*addend)),
        PhpType::Mixed,
        op.default_effects(),
        Some(value.span),
    );
    ctx.store_local(name, new, PhpType::Mixed, Some(span));
    true
}

/// Lowers a plain PHP local assignment.
pub(super) fn lower_assign(ctx: &mut LoweringContext<'_, '_>, name: &str, value: &Expr, span: Span) {
    // A declared scalar local binds a literal the parameter rule decides as that literal.
    if let Some(bound) = ctx.declared_scalar_store(name, value.span)
        .and_then(|declared| crate::ir_lower::expr::declared_scalar_literal(&declared, value))
    {
        return lower_assign(ctx, name, &bound, span);
    }
    crate::ir_lower::entry_locals::prepare_process_local_for_write(ctx, name);
    let carries_reference_markers = matches!(&value.kind,
        ExprKind::Variable(source) if ctx.local_may_contain_reference_markers(source));
    // PHP allows compound assignment on an undefined variable (`$x += 1`),
    // treating the undefined variable as null/0 with a warning. The type
    // checker injects the variable as `Void` and emits a warning. At the
    // lowering level, we must initialize the local slot to null/0 before
    // the compound read so the runtime does not read garbage from the stack.
    // A superglobal is always defined: seeding it here wrote null over the request's `$_SERVER`
    // the first time a function ran `$_SERVER += $_ENV` (Symfony's `Dotenv::populate()`).
    if is_compound_assignment_self_read(value, name, span)
        && !ctx.has_local_slot(name)
        && !crate::globals_array::is_alias(name)
        && !crate::superglobals::is_superglobal(name)
    {
        let null_value = ctx.builder.emit_const_null();
        let null_lowered = LoweredValue { value: null_value, ir_type: IrType::I64 };
        ctx.store_local(name, null_lowered, PhpType::Void, Some(span));
        ctx.mark_local_initialized(name);
    }

    if super::string_append::try_lower(ctx, name, value, span) {
        return;
    }
    if try_lower_ref_local_add_int(ctx, name, value, span) {
        return;
    }

    // A by-reference `Closure::bind(fn &() => $this->prop, $obj, $obj)` assigned to a variable is
    // tracked as a static callable, like a closure literal, so a later `$b()` lowers to a direct
    // call that carries the property's reference-cell pointer instead of boxing it.
    let bound_closure = crate::ir_lower::expr::is_bound_closure_assignment_shape(ctx, value);
    let direct_closure = matches!(value.kind, ExprKind::Closure { .. }) || bound_closure;
    ctx.clear_pending_static_callable_result();
    let static_callable = static_callable_binding_for_expr(ctx, value);
    let reflected_class = reflection_class_binding_for_expr(ctx, value);
    let reflected_function = reflection_function_binding_for_expr(ctx, value);
    let reflected_property = reflection_property_binding_for_expr(ctx, value);
    let reflected_method = reflection_method_binding_for_expr(ctx, value);
    let reflected_args = reflection_arg_array_binding_for_expr(value);
    let fiber_start_sig = crate::ir_lower::fibers::start_sig_for_expr(ctx, value);
    let callable_array = lower_callable_array_for_assignment(ctx, value, static_callable.as_ref());
    let lowered = callable_array
        .as_ref()
        .map(|assignment| assignment.value)
        .or_else(|| lower_closure_for_assignment(ctx, name, value))
        .or_else(|| {
            bound_closure
                .then(|| crate::ir_lower::expr::lower_bound_closure_for_assignment(ctx, value))
                .flatten()
        })
        .or_else(|| {
            name.starts_with(crate::parser::ast::NESTED_APPEND_TEMP_PREFIX)
                .then(|| crate::ir_lower::expr::lower_array_access_quietly(ctx, value))
                .flatten()
        })
        .unwrap_or_else(|| lower_expr(ctx, value));
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    // The checker recorded this assignment as a RE-BINDING of `$name` (an incompatible retype, or
    // a storage-only split of two numeric bindings such as a reused loop counter): end the old
    // binding here, so the store below mints a fresh slot at the new type instead of widening a
    // slot the program will never read at the old type again.
    //
    // Placed exactly here for two reasons. The right-hand side is already lowered, so
    // `$a = "n=" . $a` (and every compound assignment, which the parser hands over in this same
    // shape) still reads the OLD binding. And it is before `contextualize_local_assignment`,
    // whose whole job is to coerce the value into the storage contract the name ALREADY has —
    // the contract of the binding being abandoned, which must not apply to the new one.
    if ctx.is_recorded_retype_site(span, name) && !closure_captures_local_by_ref(value, name) {
        ctx.rebind_local_for_retype(name, Some(span));
    }
    // The checker's pre-scan marked `$name` as assigned incompatible types across a branch, so its
    // frame storage is boxed `Mixed` for the WHOLE body (`checker::mixed_storage_scan`), and this
    // is one of the assignments it recorded. Two things follow, and BOTH are needed.
    //
    // The slot is declared `Mixed` here, ahead of the store. Every write to a marked name is a
    // recorded store site — anything else disqualifies the name — so this runs at the FIRST one,
    // and `has_local_slot` makes it idempotent for the rest. (A name the frame already bound keeps
    // that slot: the declare is skipped, not re-typed. The one marked name that can arrive already
    // bound in the body's incoming environment is a by-value closure capture, and the pre-scan
    // MARKS those rather than refusing them — dropping the mark strands the value the capture owns.
    // Whether the mark also WARNS is decided by replaying the name's assignments from the capture's
    // INCOMING type, the replay `--strict-locals` itself would run: a rejection makes the warning's
    // advice true and pushes it, a clean merge would make that advice false and the mark stays
    // silent. Both ways the store sites reach here, and what carries the boxed contract for such a
    // name is the forced `Mixed` STORE type below: it re-types the local from the first recorded
    // store onwards, so every read after that one is a boxed read, while a read BEFORE it still
    // sees the incoming value at the type it actually arrived with.) Letting the first store mint
    // a slot at its own value's type is what made a marked program miscompile:
    // `$a = 123456789; for (…) { $a = "s"; }` wrote a raw int into an `Int` slot that the loop
    // body then widened, and a zero-trip loop read the surviving int back through the widened
    // string view (`string(9) "123456789"`).
    //
    // And the store's PHP type is `Mixed`, not the value's own. `store_local` records it as the
    // local's LOGICAL type, and every read of the name is lowered against that one: inside the
    // arm that stored it, inside the copies DCE's tail-sinking makes of the code BELOW the branch,
    // and after the join (`join_arm_types` keeps nothing for an `int`-against-`string`
    // disagreement, so the merge inherits the last arm's fact). Leaving those facts concrete is
    // what turned `if (…) { $a = 42; } else { $a = "hello"; } echo strlen($a);` into a compiler
    // PANIC — "strlen cannot lower checked operand type Int" — from the copy of the `echo` sunk
    // into the `int` arm. `Mixed` on every store makes every read a boxed read, which is exactly
    // the type the checker bound for the name. This mirrors `boxed_incdec_storage_type`, the other
    // whole-frame boxed-storage contract, which forces the same substitution inside `store_local`.
    //
    // That is also what makes the checker's flow NARROWING harmless here. Inside
    // `if (is_string($a)) { strlen($a); }` the checker types this marked name `Str` while its slot
    // is boxed — but lowering never sees that fact. `load_local` types every read from the
    // LOWERING's own `local_types`, which this store just set to `Mixed`, and nothing on this side
    // narrows on a type guard (statement-level conditionals snapshot and restore `local_types`
    // across arms; they never refine them). So the load is emitted at the slot's real storage type
    // and the guard's narrowing turns into an unbox/cast APPLIED TO THE LOADED VALUE, inside the
    // branch, where the runtime tag check belongs. The narrowing is a diagnostics decision — it
    // says whether `strlen($a)` type-checks — never a load-shape one.
    //
    // Nothing is forced for a name backed by program-global storage: `store_local` overrides the
    // type with `global_alias_type` (already `Mixed`) and stores through the global symbol, so a
    // marked top-level local another body writes via `global $a` keeps exactly the representation
    // it has today.
    let lowered = detach_copied_mixed_cell(ctx, value, lowered, span);
    let mixed_storage_site = ctx.is_recorded_mixed_storage_site(span, name);
    if mixed_storage_site && !ctx.has_local_slot(name) {
        ctx.declare_local(name, PhpType::Mixed);
    }
    // A counter seeded by checked integer arithmetic (`$j = $i + 1`) that the numeric storage
    // replay proved never overflows: the seed is the `int` it always is, so the loop reads the
    // counter as an integer exactly as after a `$j = 0` seed (`numeric_storage::lower_body`).
    // The fresh result is stored like the checked add of `$j++`, without an assignment copy:
    // nothing else owns it, and `checked_int_sink` can then narrow the slot it seeds.
    let int_seed = !mixed_storage_site
        && ctx.is_int_seed_binding(name)
        && crate::ir_lower::numeric_storage::is_checked_int_seed(ctx, lowered.value);
    let (lowered, php_type) = if int_seed {
        (lowered, PhpType::Int)
    } else {
        contextualize_local_assignment(ctx, name, value, lowered, span)
    };
    let (lowered, php_type) = if mixed_storage_site {
        (box_value_for_mixed_store_site(ctx, name, lowered, span), PhpType::Mixed)
    } else {
        (lowered, php_type)
    };
    ctx.store_local(name, lowered, php_type, Some(span));
    if carries_reference_markers {
        ctx.mark_reference_marker_array_local(name);
    } else {
        ctx.clear_reference_marker_array_local(name);
    }
    let callable_result = if direct_closure {
        ctx.take_pending_static_callable_result()
    } else {
        ctx.clear_pending_static_callable_result();
        None
    };
    let static_callable = callable_array
        .map(|assignment| assignment.target)
        .or(static_callable)
        .or(callable_result);
    if !closure_captures_local(value, name) {
        if let Some(target) = static_callable {
            ctx.bind_static_callable_local(name, target);
        }
    }
    if let Some(reflected_class) = reflected_class {
        ctx.bind_reflection_class_local(name, reflected_class);
    }
    if let Some(reflected_function) = reflected_function {
        ctx.bind_reflection_function_local(name, reflected_function);
    }
    if let Some((reflected_class, reflected_property)) = reflected_property {
        ctx.bind_reflection_property_local(name, reflected_class, reflected_property);
    }
    if let Some((reflected_class, reflected_method)) = reflected_method {
        ctx.bind_reflection_method_local(name, reflected_class, reflected_method);
    }
    if let Some(reflected_args) = reflected_args {
        ctx.bind_reflection_arg_array_local(name, reflected_args);
    }
    if let Some(sig) = fiber_start_sig {
        ctx.bind_fiber_start_sig(name, sig);
    }
}

/// Returns whether a closure literal captures the local being assigned.
/// Gives `$copy = $place` its own boxed `Mixed` cell when `$place` holds one.
///
/// A PHP assignment copies the value, but a boxed cell was shared by pointer: both names held the
/// same cell, and the in-place element writes on boxed containers (`mixed_array_append`,
/// `__rt_mixed_array_set`) mutated it for both. `$old = $this->items; $this->items[] = 'x';` left
/// `$old` holding the new element, and a `mixed` parameter copied then written did the same. The
/// clone is a fresh cell over the SAME payload with its refcount raised, so the payload itself is
/// still shared until a write — which the array runtime then separates like any other shared array.
fn detach_copied_mixed_cell(
    ctx: &mut LoweringContext<'_, '_>,
    value: &Expr,
    lowered: LoweredValue,
    span: Span,
) -> LoweredValue {
    let reads_a_place = matches!(
        value.kind,
        ExprKind::Variable(_)
            | ExprKind::PropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
    );
    if !reads_a_place || lowered.ir_type != IrType::Heap(crate::ir::IrHeapKind::Mixed) {
        return lowered;
    }
    // The copy holds the same value, so it keeps the source's type: a `?Closure` read stays
    // `callable|null` (invoked without a candidate selector) instead of decaying to `mixed`.
    let source_ty = ctx.builder.value_php_type(lowered.value);
    let detached = ctx.emit_value(
        Op::MixedClone,
        vec![lowered.value],
        None,
        source_ty,
        Op::MixedClone.default_effects(),
        Some(span),
    );
    // A property read hands back its own reference to the SAME cell, so owning it is no evidence
    // of a private copy; the clone replaces it, and that reference is dropped here.
    if ctx.value_is_owning_temporary(lowered) {
        crate::ir_lower::ownership::release_if_owned(ctx, lowered, Some(span));
    }
    detached
}

pub(super) fn closure_captures_local(value: &Expr, name: &str) -> bool {
    matches!(
        &value.kind,
        ExprKind::Closure { captures, capture_refs, .. }
            if captures.iter().any(|capture| capture == name)
                || capture_refs.iter().any(|capture| capture == name)
    )
}

/// Returns whether a closure literal captures the assigned local by reference.
fn closure_captures_local_by_ref(value: &Expr, name: &str) -> bool {
    matches!(
        &value.kind,
        ExprKind::Closure { capture_refs, .. }
            if capture_refs.iter().any(|capture| capture == name)
    )
}

/// Coerces an assignment into the stable storage contract already known for its local.
///
/// Array payload promotion applies to every RHS shape, while indexed-to-associative conversion
/// remains limited to literals whose ordered entries can be materialized as hash pairs.
pub(super) fn contextualize_local_assignment(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    value: &Expr,
    lowered: LoweredValue,
    span: Span,
) -> (LoweredValue, PhpType) {
    // A declaration constrains later writes as well as its initializer: an overflow binds
    // like an `int` parameter. Narrow before assignment copying, so a fresh numeric result
    // never needs a cloned Mixed owner.
    if ctx.integer_local_declarations.contains(name) {
        let converted = crate::ir_lower::expr::narrow_checked_integer_for_int_local(
            ctx, name, lowered, span,
        );
        if converted.value != lowered.value {
            return (converted, PhpType::Int);
        }
    }
    // Any other store into a declared scalar local converts or checks like a parameter.
    if let Some(declared) = ctx.declared_scalar_store(name, value.span) {
        let converted = crate::ir_lower::expr::bind_declared_scalar_local(
            ctx, name, &declared, value.span, lowered, span,
        );
        if converted.value != lowered.value {
            return (converted, declared);
        }
    }
    let source_ty = ctx.builder.value_php_type(lowered.value);
    let source_repr = source_ty.codegen_repr();
    let lowered = crate::ir_lower::ownership::copy_assignment_value(ctx, lowered, Some(span));

    let contextual_ty = if crate::superglobals::is_superglobal(name) {
        crate::superglobals::superglobal_type()
    } else {
        ctx.local_type(name)
    };
    let contextual_repr = contextual_ty.codegen_repr();
    if let Some(retyped) = retype_value_for_pointer_local(ctx, name, lowered, span) {
        return retyped;
    }
    // Coalescing refines the value but keeps the nullable slot. Later reference calls
    // must still load its tag and payload using the same representation as the parameter.
    if let Some(storage) = union_local_storage_type(ctx, name, value, &source_ty) {
        return (lowered, storage);
    }
    // HTTP request globals use raw hash storage, including when a declared array
    // or mixed return supplies the replacement through a boxed container.
    if contextual_ty.is_php_array()
        || (ctx.web && crate::superglobals::is_superglobal(name))
    {
        let converted = coerce_typed_assign_value(ctx, lowered, &contextual_ty, span);
        return (converted, contextual_ty);
    }
    let has_loop_contract = local_has_loop_storage_contract(ctx, name, &contextual_ty);

    // A first assignment precedes the loop whose contract was computed from the final checker
    // environment. Preserve the literal's natural storage here; the loop preheader owns the
    // one-time conversion, including empty arrays whose runtime header still needs promotion.
    if has_loop_contract && !ctx.has_local_slot(name) {
        return (lowered, source_ty);
    }

    if matches!(contextual_repr, PhpType::Mixed) && has_loop_contract {
        let converted = if matches!(source_repr, PhpType::Mixed | PhpType::Union(_)) {
            lowered
        } else {
            ctx.box_value_as_mixed(lowered, contextual_ty.clone(), Some(span))
        };
        return (converted, contextual_ty);
    }

    // A call whose result the checker could only type as the bare `array` contract (an operand
    // such as `(array) $i` was dynamic when the call was checked) arrives as a boxed cell, while
    // the loop contract gave the slot an indexed `array<mixed>` layout. Storing the cell as is
    // left the next iteration reading a Mixed box as an array pointer (`array_merge($acc,
    // (array) $i)` crashed in `__rt_str_persist`); the boundary conversion unboxes it, raising
    // php's TypeError for a non-array exactly like a declared parameter would.
    if has_loop_contract
        && ctx.has_local_slot(name)
        && source_ty.is_php_array()
        && matches!(contextual_repr, PhpType::Array(_))
        && crate::ir_lower::gradual_coercions::boundary_coercion_narrows_gradual(&contextual_repr)
    {
        let converted = crate::ir_lower::gradual_coercions::coerce_gradual_value_to_boundary(
            ctx,
            lowered,
            &contextual_repr,
            Some(span),
        );
        return (converted, contextual_ty);
    }

    if matches!(
        (&source_repr, &contextual_repr),
        (
            PhpType::Array(source_element),
            PhpType::Array(target_element)
        ) if source_element.codegen_repr() != PhpType::Mixed
            && target_element.codegen_repr() == PhpType::Mixed
    ) {
        let converted = coerce_container_to_mixed_payload(
            ctx,
            lowered,
            &source_repr,
            &contextual_repr,
            Some(span),
        );
        return (converted, contextual_ty);
    }

    if matches!(
        (&source_repr, &contextual_repr),
        (
            PhpType::AssocArray {
                value: source_value,
                ..
            },
            PhpType::AssocArray {
                value: target_value,
                ..
            }
        ) if source_value.codegen_repr() != PhpType::Mixed
            && target_value.codegen_repr() == PhpType::Mixed
    ) {
        let converted = coerce_container_to_mixed_payload(
            ctx,
            lowered,
            &source_repr,
            &contextual_repr,
            Some(span),
        );
        return (converted, contextual_ty);
    }

    // A SUPERGLOBAL's contextual type is not an inference guess that a later walk may revise: it
    // is the program's request storage, a hash every scope reads by name, and the symbol behind it
    // is dereferenced as one everywhere. So an indexed array assigned to it must be converted
    // whatever produced it — `$_GET = $this->query->all();` reaches here with a call's
    // `array<mixed>`, not with a literal, and keeping the indexed pointer would publish it through
    // a symbol every reader treats as a `Hash`. The literal-only rule below stays for ordinary
    // locals, where the target representation is a contract this pass inferred rather than one the
    // program declared.
    let target_is_program_storage = crate::superglobals::is_superglobal(name);
    if (target_is_program_storage || matches!(value.kind, ExprKind::ArrayLiteral(_)))
        && matches!(source_repr, PhpType::Array(_))
        && matches!(contextual_repr, PhpType::AssocArray { .. })
    {
        let hash = ctx.emit_value(
            Op::ArrayToHash,
            vec![lowered.value],
            None,
            contextual_ty.clone(),
            Op::ArrayToHash.default_effects(),
            Some(span),
        );
        return (hash, contextual_ty);
    }

    // No storage contract applies: keep the value's own checker type. `codegen_repr()` is lossy
    // (`Resource(_)` -> `Int`, `Union(_)` -> `Mixed`/`TaggedScalar`, `False` -> `Bool`), and the
    // local's recorded type feeds `is_resource`/`gettype` and nullable-union lowering, so the
    // collapsed form must stay confined to the storage-contract comparisons above.
    (lowered, source_ty)
}

/// Keeps compatible union stores in their binding's existing tag or boxed representation.
pub(in crate::ir_lower) fn union_local_storage_type(
    ctx: &LoweringContext<'_, '_>, name: &str, value: &Expr, source: &PhpType,
) -> Option<PhpType> {
    // Final checker facts do not establish storage before this binding's first store.
    if !ctx.has_local_slot(name) { return None; }
    let storage = ctx.local_type(name);
    let PhpType::Union(members) = &storage else { return None; };
    // Numeric overflow unions belong to the ordinary numeric storage replay. Only
    // nullable bindings need this guard against losing their established representation.
    if !members.contains(&PhpType::Void) { return None; }
    if storage.codegen_repr() == PhpType::TaggedScalar
        && !matches!(source.codegen_repr(), PhpType::Int | PhpType::Void | PhpType::TaggedScalar)
    {
        return None;
    }
    let self_coalesce = members.contains(&PhpType::Void)
        && matches!(&value.kind, ExprKind::NullCoalesce { value, .. }
            if matches!(&value.kind, ExprKind::Variable(current) if current == name));
    let tagged = storage.codegen_repr() == PhpType::TaggedScalar
        && matches!(source.codegen_repr(), PhpType::Int | PhpType::Void | PhpType::TaggedScalar);
    (self_coalesce || tagged || members.contains(source) || *source == storage).then_some(storage)
}

/// Retypes a value stored into a local whose type is a pointer word, or returns `None`.
///
/// `null` stored into a local that already holds a pointer word is the null pointer word, and
/// the local stays a `?ptr<T>`: the raw-word slot must not hold the null sentinel, which a
/// later `=== null` or by-reference binding would read as a live address. A packed record
/// address is that pointer word too, so the slot keeps one raw-word representation instead of
/// widening to a boxed `mixed`. A pointer stored into a local whose loop-carried contract is
/// `?ptr<T>` (it enters a loop holding `null`) keeps that type: the loop can also exit with the
/// `null` it entered with, when the body never runs. Statement and expression assignments share
/// this rule.
pub(in crate::ir_lower) fn retype_value_for_pointer_local(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    lowered: LoweredValue,
    span: Span,
) -> Option<(LoweredValue, PhpType)> {
    let local_ty = ctx.local_type(name);
    let local_repr = local_ty.codegen_repr();
    if !matches!(local_repr, PhpType::Pointer(_)) {
        return None;
    }
    let source_repr = ctx.builder.value_php_type(lowered.value).codegen_repr();
    if ctx.has_local_slot(name) && matches!(source_repr, PhpType::Void | PhpType::Never) {
        let retyped = ctx.retype_packed_address_for_pointer_sink(lowered, &local_ty, Some(span));
        let nullable_ty = if crate::types::is_nullable_pointer_type(&local_ty) {
            local_ty
        } else {
            PhpType::Union(vec![local_repr, PhpType::Void])
        };
        return Some((retyped, nullable_ty));
    }
    if matches!(source_repr, PhpType::Packed(_)) {
        let retyped = ctx.retype_packed_address_for_pointer_sink(lowered, &local_ty, Some(span));
        return Some((retyped, local_ty));
    }
    if matches!(source_repr, PhpType::Pointer(_))
        && crate::types::is_nullable_pointer_type(&local_ty)
        && local_has_loop_storage_contract(ctx, name, &local_ty)
    {
        return Some((lowered, local_ty));
    }
    None
}

/// Returns whether this function-like scope records `target` for `name` on any loop header.
pub(super) fn local_has_loop_storage_contract(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    target: &PhpType,
) -> bool {
    crate::ir_lower::module_index::has_loop_storage_contract(ctx, name, target)
}

/// Lowers a by-reference assignment, dispatching on the kind of reference source.
///
/// - `$a = &$b` aliases two locals to one ref-cell.
/// - `$a = &$obj->prop` binds the local to the object's reference-property cell (write-through).
/// - `$a = &call()` binds the local to the cell returned by a by-reference callee.
/// - `$a = &$arr[idx]` binds the local to the indexed-array element's inline storage.
pub(in crate::ir_lower) fn lower_ref_assign(ctx: &mut LoweringContext<'_, '_>, target: &str, source: &Expr, span: Span) {
    // `$GLOBALS['k'] = &$v`: the global `k` takes over the durable reference cell of `v`'s global
    // storage (the checker only admits global-storage sources). One share of that cell is
    // acquired and handed to `k`'s symbol, which releases the cell it held.
    if crate::globals_array::is_alias(target) {
        if let ExprKind::Variable(source_name) = &source.kind {
            let source_is_global = crate::globals_array::is_alias(source_name)
                || ctx.local_uses_global_storage(source_name);
            let cell = if source_is_global {
                let source_global = ctx.intern_global_storage_name(source_name);
                ctx.emit_value(
                    Op::GlobalRefCell, Vec::new(), Some(Immediate::GlobalName(source_global)),
                    PhpType::Int, Op::GlobalRefCell.default_effects(), Some(span),
                )
            } else {
                // A frame local: promote it to a boxed-Mixed reference cell and give the global
                // a share of it. The cell outlives the frame (the global holds it), as php's
                // reference to a local does.
                ctx.promote_local_mixed_ref_cell(source_name, Some(span));
                // The local's own slot holds the cell pointer once it is reference-bound (the
                // owner slot is null for an incoming by-reference parameter).
                let Some(slot) = ctx.local_slots.get(source_name).copied() else { return };
                let borrowed = ctx.emit_value(
                    Op::LoadLocalRefCellPtr, Vec::new(), Some(Immediate::LocalSlot(slot)),
                    PhpType::Pointer(None), Op::LoadLocalRefCellPtr.default_effects(), Some(span),
                );
                ctx.emit_value(
                    Op::RetainRefCellShare, vec![borrowed.value], None,
                    PhpType::Pointer(None), Op::RetainRefCellShare.default_effects(), Some(span),
                )
            };
            let target_global = ctx.intern_global_storage_name(target);
            ctx.emit_void(
                Op::RebindGlobalRefCell, vec![cell.value], Some(Immediate::GlobalName(target_global)),
                Op::RebindGlobalRefCell.default_effects(), Some(span),
            );
            // The global now exists: a later top-level read of `$k` is a defined read, not the
            // constant undefined-variable path a name never stored in this frame takes.
            if ctx.in_main {
                if let Some(storage) = crate::globals_array::alias_target(target) {
                    if !ctx.has_local_slot(storage) {
                        ctx.declare_local(storage, PhpType::Mixed);
                    }
                    ctx.mark_local_initialized(storage);
                }
            }
        }
        return;
    }
    match &source.kind {
        ExprKind::Variable(source_name)
            if crate::superglobals::is_superglobal(source_name)
                && target != source_name
                && !crate::superglobals::is_superglobal(target) =>
        {
            ctx.bind_superglobal_ref_alias(target, source_name, Some(span));
        }
        ExprKind::Variable(source_name) => {
            let fiber_start_sig = ctx.fiber_start_sig_for_local(source_name);
            ctx.alias_local_ref_cell(target, source_name, Some(span));
            // The alias shares the source's cell, so it shares a typed property's reference guard.
            if target != source_name {
                if ctx.typed_property_cell_aliases.contains(source_name.as_str()) {
                    ctx.typed_property_cell_aliases.insert(target.to_string());
                } else {
                    ctx.typed_property_cell_aliases.remove(target);
                }
            }
            if let Some(sig) = fiber_start_sig {
                ctx.bind_fiber_start_sig(target, sig);
            }
        }
        // `$obj->prop = &$_SERVER`, which the parser spells as a copy plus this reverse bind: the
        // property takes the superglobal's cell instead of the superglobal adopting the property's.
        ExprKind::PropertyAccess { object, property } if crate::superglobals::is_superglobal(target) => {
            let object = lower_expr(ctx, object);
            if ctx.builder.insertion_block_is_terminated() {
                return;
            }
            ctx.bind_property_to_superglobal_cell(object, property, target, Some(span));
        }
        ExprKind::PropertyAccess { .. } => {
            crate::ir_lower::expr::lower_ref_assign_property(ctx, target, source, span);
        }
        ExprKind::DynamicPropertyAccess { .. } => {
            crate::ir_lower::expr::lower_ref_assign_dynamic_property(ctx, target, source, span);
        }
        ExprKind::StaticPropertyAccess { .. } => {
            crate::ir_lower::expr::lower_ref_assign_static_property(ctx, target, source, span);
        }
        ExprKind::FunctionCall { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::StaticMethodCall { .. }
        | ExprKind::ClosureCall { .. }
        | ExprKind::ExprCall { .. } => {
            crate::ir_lower::expr::lower_ref_assign_call(ctx, target, source, span);
        }
        ExprKind::ArrayAccess { array, index }
            if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") =>
        {
            if let ExprKind::StringLiteral(name) = &index.kind {
                crate::ir_lower::expr::lower_ref_assign_program_global(ctx, target, name, span);
            } else {
                crate::ir_lower::expr::lower_ref_assign_array_elem(ctx, target, source, span);
            }
        }
        ExprKind::ArrayAccess { .. } => {
            crate::ir_lower::expr::lower_ref_assign_array_elem(ctx, target, source, span);
        }
        _ => {
            // Other source shapes are rejected by the checker;
            // evaluate for side effects to keep lowering total.
            lower_expr(ctx, source);
        }
    }
}

/// Boxes the value of a store the checker recorded as a boxed store site, when it is not boxed
/// yet.
///
/// A name the pre-scan marked has a `Mixed` slot from its first store, so its values arrive
/// boxed. A regex output the checker made `mixed` at this one site
/// (`Checker::regex_output_rebind_sites`) still holds its typed capture array, and the value was
/// contextualized against that type.
pub(crate) fn box_value_for_mixed_store_site(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    lowered: LoweredValue,
    span: Span,
) -> LoweredValue {
    let boxed = matches!(
        lowered.ir_type,
        IrType::Heap(crate::ir::IrHeapKind::Mixed | crate::ir::IrHeapKind::Union)
    );
    if boxed || ctx.local_type(name).codegen_repr() == PhpType::Mixed {
        return lowered;
    }
    ctx.box_value_as_mixed(lowered, PhpType::Mixed, Some(span))
}
