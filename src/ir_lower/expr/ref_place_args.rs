//! Purpose:
//! Lowers by-reference arguments that need an explicit caller-visible read/mutate/write-back
//! sequence through a hidden temporary. This covers non-local container places and gradual
//! local storage whose runtime representation differs from a declared parameter.
//!
//! Called from:
//! - Direct function, instance-method, nullsafe-method, and static-method call lowering before
//!   their ordinary argument materialization.
//!
//! Key details:
//! - Only a receiver the backend can resolve to a slot reaches its COW write-back
//!   (`ReceiverPlace` in `crate::codegen::lower_inst::receiver_place`), and a plain local
//!   variable is the only argument shape that produces one.
//!   A property or element operand is loaded, `acquire`d, handed to the runtime, and released,
//!   so `__rt_array_ensure_unique` separates a private copy that nothing ever stores back.
//!   That is a silent wrong answer: `usort($obj->items, ...)` used to leave `$obj->items`
//!   untouched with no diagnostic.
//! - The rewrite is `$tmp = <place>; f($tmp, ...); <place> = $tmp;`, where `$tmp` is a
//!   synthetic slot with ordinary PHP local ownership (`declare_synthetic_php_local`), so the
//!   store retains even when the place read is a borrowed pointer — a static-property load
//!   carries no reference of its own, and moving it into a hidden temp would let the
//!   write-back's release of the previous occupant free an array another variable still holds.
//! - Because `$tmp` retains, the runtime's ensure-unique sees a shared buffer and separates
//!   before mutating — which is exactly PHP's copy-on-write behavior: an earlier
//!   `$c = $obj->items;` alias stays unsorted, and a `usort` comparator that reads the
//!   property while sorting still sees the pre-sort array.
//! - Only array/hash-typed places are rewritten while the place's type is known. Scalar
//!   by-reference parameters (`settype`, `preg_match` `$matches`, `str_replace` `$count`) keep
//!   their existing lowering and their existing diagnostics, because a hidden temp declared with
//!   the place's scalar type cannot represent a builtin that re-types its argument. A property
//!   whose receiver has widened to Mixed is the exception: its read is Mixed, so the temp can
//!   carry any by-reference parameter and the rewrite is what keeps the place writable at all.
//! - Declared scalar parameters may use a concrete temporary when their caller local has boxed
//!   gradual storage. The shared gradual-boundary conversion validates or converts the current
//!   payload before the call, and the post-call store publishes the result back into the boxed
//!   caller slot.
//! - Place types are resolved statically (no IR is emitted before the decision), so a shape
//!   this module cannot resolve falls through to the pre-existing lowering unchanged.

use crate::ir::{Immediate, Op, PhpTypePredicate, RuntimeCallTarget, RuntimeFnId, Terminator, ValueId};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::names::Name;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType};

mod key_sort;
mod array_push;
mod live_property;

pub(super) use live_property::lower_unshift_property_reference;

use super::{
    call_signature, is_spread_arg, lower_expr, lower_function_call,
    lower_non_local_assignment_write, normalize_value_php_type, source_prefers_extension_builtin,
};

/// One by-reference argument rewritten into a hidden temporary.
///
/// `place` is the stabilized target expression written back after the call; `temp` is the
/// hidden local holding the adapted or mutated value while the callee runs.
pub(super) struct RefPlacePlan {
    index: usize,
    place: Expr,
    temp: String,
    temp_type: PhpType,
    /// The temporary was promoted to a boxed Mixed ref cell for the callee ABI.
    promoted: bool,
    /// `Class::$property` label used by PHP's typed-reference assignment diagnostic.
    place_label: String,
    /// Pre-call snapshot taken at the argument's source position, for typed property places.
    snapshot: Option<String>,
}

/// One rewritten call: arguments that now name hidden locals plus the write-back plans.
pub(super) struct RefPlaceRewrite {
    pub(super) args: Vec<Expr>,
    plans: Vec<RefPlacePlan>,
}

/// Selects an owned exact-Mixed physical slot whose ordinary PHP binding can cross a native call.
pub(super) fn live_mixed_property_argument(
    ctx: &LoweringContext<'_, '_>, arg: &Expr, expected: &PhpType,
) -> bool {
    if *expected != PhpType::Mixed { return false; }
    let ExprKind::PropertyAccess { object, property } = &arg.kind else { return false; };
    let Some(class_name) = place_object_class_name(ctx, object) else { return false; };
    let Some(info) = ctx.classes.get(class_name.as_str()) else { return false; };
    let (index, metadata) = match crate::types::resolve_property_name(
        ctx.classes, &class_name, property, ctx.current_class.as_deref(),
    ) {
        crate::types::PropertyNameResolution::Visible => {
            let Some(index) = info.visible_property_index(property) else { return false; };
            (index, info)
        }
        crate::types::PropertyNameResolution::ScopePrivate { scope, index } => {
            let Some(metadata) = ctx.classes.get(&scope) else { return false; };
            (index, metadata)
        }
        _ => return false,
    };
    info.properties.get(index).is_some_and(|(_, ty)| *ty == PhpType::Mixed)
        && info.property_slot_owns_reference(index)
        && !metadata.is_internal && !metadata.readonly_properties.contains(property)
        && metadata.property_hooks.get(property).is_none_or(|hooks| !hooks.any())
}

/// Rewrites a direct user method/constructor call whose by-reference argument is a property
/// with the parameter's exact storage type.
///
/// Unlike the builtin array rewrite, this path is not limited to containers: a typed
/// `GMP &$a` parameter can receive a `GMP` property through the same read/mutate/write-back
/// sequence, because the hidden temporary carries the property's declared type unchanged.
pub(super) fn rewrite_typed_property_ref_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> Option<RefPlaceRewrite> {
    rewrite_property_ref_args(ctx, sig, args, true)
}

/// Keeps eligible source-function property references live instead of detaching their value.
pub(super) fn rewrite_direct_function_property_ref_args(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, args: &[Expr],
) -> Option<RefPlaceRewrite> {
    rewrite_property_ref_args(ctx, sig, args, true)
}

/// Shares the legacy rewrite while selecting only explicitly supported live argument bindings.
fn rewrite_property_ref_args(
    ctx: &mut LoweringContext<'_, '_>, sig: &FunctionSig, args: &[Expr], live_arguments: bool,
) -> Option<RefPlaceRewrite> {
    if args.iter().any(is_spread_arg) {
        return None;
    }
    let mut call_args = args.to_vec();
    let mut plans = Vec::new();
    let variadic_by_ref = sig
        .variadic
        .as_ref()
        .is_some_and(|_| {
            crate::types::signatures::variadic_param_index(sig)
                .and_then(|index| sig.ref_params.get(index))
                .copied()
                .unwrap_or(false)
        });
    let regular_count = crate::types::call_args::regular_param_count(sig);
    for (index, arg) in args.iter().enumerate() {
        let (place_arg, expected_ty, regular_reference) =
            if let Some((param_index, place_arg)) = ref_param_binding(sig, index, arg) {
                let Some((_, expected_ty)) = sig.params.get(param_index) else {
                    continue;
                };
                (place_arg, expected_ty.clone(), param_index < regular_count)
            } else if variadic_by_ref
                && index >= regular_count
                && !matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))
            {
                (arg, PhpType::Mixed, false)
            } else {
                continue;
            };
        // `$alias =& $object->property` makes the local share the property's reference cell.
        // Rewriting the alias as the property place keeps that cell (and the typed write-back)
        // instead of detaching the value into a plain local.
        let mapped_place = alias_property_place(ctx, place_arg);
        let place_arg = mapped_place.as_ref().unwrap_or(place_arg);
        if super::call_arg_coercion::is_native_selection_reference_argument(ctx, place_arg) {
            continue;
        }
        if live_arguments && regular_reference && live_mixed_property_argument(ctx, place_arg, &expected_ty) {
            continue;
        }
        let typed_element = typed_property_element_place(ctx, place_arg, &expected_ty);
        if element_needs_write_back_refusal(ctx, place_arg, &expected_ty) {
            // The write-back cannot validate a pointer word or a hash of containers/objects.
            crate::ir_lower::diagnostics::refuse(
                place_arg.span,
                "A typed array element holding pointers, or whose own entries are arrays or \
                 objects, cannot be passed to a wider by-reference parameter; declare the \
                 parameter with the element's exact type",
            );
            continue;
        }
        match &place_arg.kind {
            // `stabilize_place` retains a nested receiver in a synthetic local, so the
            // rewrite targets the same object PHP resolved when it bound the reference.
            ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. } => {}
            ExprKind::ArrayAccess { .. } if typed_element => {}
            _ => continue,
        }
        // A property the checker promoted is passed as its own cell: a callee that keeps the
        // reference, as `new OrderedHashMapIterator($this->managedCursors)` does, would otherwise
        // keep one to the temporary, and the write-back undoes what it wrote later.
        if super::call_arg_coercion::property_cell_serves_param(ctx, place_arg, &expected_ty) {
            continue;
        }
        // A nullable property receiver raises php's write-context Error before the callee, which
        // only the declared-property argument path emits.
        if property_through_nullable_property_receiver(ctx, place_arg) {
            continue;
        }
        // An undeclared (dynamic) property of a stdClass has no declared type: it holds whatever
        // was stored, so a variadic tail carries it as a boxed Mixed cell and the write-back
        // creates or replaces the entry, as php binds `f($o->dynamic)` by reference.
        let dynamic_stdclass_property = variadic_by_ref
            && index >= regular_count
            && matches!(&place_arg.kind, ExprKind::PropertyAccess { object, property }
                if place_object_class_name(ctx, object).is_some_and(|class| {
                    (class.eq_ignore_ascii_case("stdClass")
                        || crate::types::class_inherits_from(ctx.classes, &class, "stdClass"))
                        && ctx.classes.get(class.as_str())
                            .is_none_or(|info| info.visible_property(property).is_none())
                }));
        let Some(place_ty) = static_place_type(ctx, place_arg)
            .or_else(|| dynamic_stdclass_property.then_some(PhpType::Mixed))
        else {
            continue;
        };
        // The call ABI boxes typed references as Mixed; the write-back narrows the cell back
        // to the property's declared storage before the ordinary assignment runs.
        let accepted = crate::types::param_binding::by_ref_property_storage_compatible(
            &expected_ty,
            &place_ty,
        );
        if !accepted {
            continue;
        }
        let place = stabilize_place(ctx, place_arg);
        // PHP binds the property for WRITE: a null receiver raises its modification Error before
        // the callee runs (`f($node->next->value)` with `$node->next === null`), instead of the
        // read of the snapshot below degrading into a warning and a failed write-back. The guard
        // is a no-op for a receiver typed as an object.
        if let ExprKind::PropertyAccess { object, property } = &place.kind {
            let receiver =
                super::property_access::write_select::lower_property_write_receiver(ctx, object);
            crate::ir_lower::stmt::property_write_receiver::guard_write_receiver_not_null(
                ctx,
                receiver,
                property,
                place_arg.span,
            );
            crate::ir_lower::ownership::release_if_owned(ctx, receiver, Some(place_arg.span));
        }
        let property_place = matches!(
            place.kind,
            ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. }
        );
        // An UNTYPED property is php's ordinary writable zval: whatever the checker inferred from
        // its writes, the slot holds any value, and the call boundary must see the CURRENT value to
        // coerce it to the parameter or raise the call-site TypeError. A snapshot typed by the
        // inference cast the value (`"abc"` became 0) before any check could look at it.
        let value_type = if untyped_property_place(ctx, &place) {
            PhpType::Mixed
        } else {
            static_place_type(ctx, &place)
                .map(normalize_value_php_type)
                .unwrap_or(PhpType::Mixed)
        };
        let variadic_tail = variadic_by_ref && index >= regular_count;
        // A typed scalar, nullable-int or object element bound to a wider parameter travels as a
        // boxed cell too, so the write-back can check what the callee stored against the
        // element's declared type. A typed array element instead keeps a temporary of its own
        // layout: the call's by-reference write-back converts what the callee stored into that
        // layout and validates every nested element before the place is assigned.
        let container_element = matches!(
            value_type.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. }
        );
        let promoted = variadic_tail
            || (typed_element && !container_element)
            || matches!(
                value_type.codegen_repr(),
                PhpType::Object(_) | PhpType::Mixed
            )
            || (matches!(
                expected_ty.codegen_repr(),
                PhpType::Mixed | PhpType::Union(_)
            ) && !container_element);
        let place_label = property_place_label(ctx, place_arg);
        // A variadic collector transports reference markers in a boxed array, so its property
        // places always travel as boxed Mixed cells. A `mixed`/union parameter boxes the
        // property too: the callee's ABI cell is Mixed, and the write-back narrows it back to
        // the declared property type. Fixed object/mixed slots need the same boxed cell.
        // Fixed scalar/string/array property slots keep their raw payload and are promoted into
        // a managed cell carrying the typed-reference acceptance rule instead. Typed array
        // elements keep their own container write-back path.
        let temp_type = if promoted { PhpType::Mixed } else { value_type.clone() };
        let temp = ctx.declare_synthetic_php_local(temp_type.clone());
        if promoted {
            ctx.promote_local_mixed_ref_cell(&temp, Some(place_arg.span));
        } else if property_place {
            if let Some(type_code) =
                crate::types::param_binding::property_ref_type_code(&value_type)
            {
                let suffix = format!(
                    " to reference held by property {} of type {}",
                    place_label,
                    crate::types::diagnostic_names::php_type_name(&value_type),
                );
                ctx.promote_local_property_ref_cell(&temp, &suffix, type_code, Some(place_arg.span));
            }
        }
        // The snapshot and the hidden reference value are taken at THIS argument's source
        // position, not while planning the call: `g(noise(), $box->n)` must observe the
        // mutation `noise()` performed before the reference binds.
        let snapshot = ctx.declare_synthetic_php_local(value_type.clone());
        let prelude = vec![crate::parser::ast::Stmt::new(
            crate::parser::ast::StmtKind::Assign {
                name: snapshot.clone(),
                value: place.clone(),
            },
            place_arg.span,
        )];
        let assignment = Expr::new(
            ExprKind::Assignment {
                target: Box::new(Expr::new(
                    ExprKind::Variable(temp.clone()),
                    place_arg.span,
                )),
                value: Box::new(Expr::new(
                    ExprKind::Variable(snapshot.clone()),
                    place_arg.span,
                )),
                result_target: None,
                prelude,
                conditional_value_temp: None,
            },
            arg.span,
        );
        call_args[index] = match &arg.kind {
            ExprKind::NamedArg { name, .. } => Expr::new(
                ExprKind::NamedArg {
                    name: name.clone(),
                    value: Box::new(assignment),
                },
                arg.span,
            ),
            _ => assignment,
        };
        plans.push(RefPlacePlan {
            index,
            place_label,
            place,
            temp,
            temp_type: value_type,
            promoted,
            snapshot: Some(snapshot),
        });
    }
    if plans.is_empty() {
        return None;
    }
    Some(RefPlaceRewrite {
        args: call_args,
        plans,
    })
}

/// Accepts `$object->prop[$key]`, `Class::$prop[$key]` and ref-bound `$local[$key]` places (at
/// any nesting depth) whose declared element type is a concrete scalar or class, bound to a
/// wider by-reference parameter.
///
/// The element's container keeps its declared storage, so the callee cannot be handed the
/// entry's own slot: a `mixed &$slot` parameter would store an object into an `int` entry that
/// every later typed read still decodes as an integer. A plain local may widen its own storage
/// instead, but a ref-bound local (a by-reference parameter, a `&` alias or capture) shares its
/// table with another frame that keeps reading it with the declared type. The element instead
/// travels through the hidden boxed temporary, and the write-back applies the declared element
/// type the way php-src applies a typed property's type to a reference it holds.
fn typed_property_element_place(
    ctx: &LoweringContext<'_, '_>,
    place: &Expr,
    expected: &PhpType,
) -> bool {
    if !shared_element_root(ctx, place) {
        return false;
    }
    let Some(element) = static_place_type(ctx, place) else { return false; };
    let element_repr = element.codegen_repr();
    matches!(
        element_repr,
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str | PhpType::Object(_)
            | PhpType::TaggedScalar | PhpType::Array(_) | PhpType::AssocArray { .. }
    ) && expected.codegen_repr() != element_repr
        // A nullable-int element declares a union, which the property rewrite's compatibility
        // table leaves out; a `mixed` parameter still binds it through the boxed temporary.
        && ((element_repr == PhpType::TaggedScalar && expected.codegen_repr() == PhpType::Mixed)
            || crate::types::param_binding::by_ref_property_storage_compatible(expected, &element))
}

/// Returns true for an array-element place whose container another frame keeps reading with
/// its declared layout: an instance or static property, or a ref-bound local (a by-reference
/// parameter, a `&` alias or capture).
fn shared_element_root(ctx: &LoweringContext<'_, '_>, place: &Expr) -> bool {
    let ExprKind::ArrayAccess { array, .. } = &place.kind else { return false; };
    let mut root = array.as_ref();
    while let ExprKind::ArrayAccess { array, .. } = &root.kind {
        root = array.as_ref();
    }
    match &root.kind {
        ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::Variable(name) => ctx.has_local_slot(name) && ctx.is_ref_bound_local(name),
        _ => false,
    }
}

/// Returns true for a shared typed element, bound to a wider parameter, that the by-reference
/// write-back cannot validate: a raw pointer word (a boxed cell cannot say which `ptr<T>` it
/// held, and binding the entry would box every pointer of the container), or a hash whose
/// values are themselves containers or objects (a hash's entries are checked against a scalar
/// value kind only).
fn element_needs_write_back_refusal(
    ctx: &LoweringContext<'_, '_>,
    place: &Expr,
    expected: &PhpType,
) -> bool {
    if !shared_element_root(ctx, place) {
        return false;
    }
    let Some(element) = static_place_type(ctx, place).map(|ty| ty.codegen_repr()) else {
        return false;
    };
    if expected.codegen_repr() == element {
        return false;
    }
    element_layout_needs_refusal(&element)
}

/// Walks an element layout, through nested indexed arrays, for a pointer word or a hash whose
/// values are not scalars: the write-back checks indexed arrays recursively and a hash's
/// entries against a scalar kind, and nothing else.
fn element_layout_needs_refusal(element: &PhpType) -> bool {
    match element.codegen_repr() {
        PhpType::Pointer(_) => true,
        PhpType::Array(inner) => element_layout_needs_refusal(&inner),
        PhpType::AssocArray { value, .. } => !matches!(
            value.codegen_repr(),
            PhpType::Int | PhpType::Str | PhpType::Float | PhpType::Bool | PhpType::Mixed
        ),
        _ => false,
    }
}

/// Maps a local that aliases `$object->property` to the property place for a call boundary.
fn alias_property_place(ctx: &LoweringContext<'_, '_>, place: &Expr) -> Option<Expr> {
    let ExprKind::Variable(name) = &place.kind else { return None; };
    // A compiler-generated alias already IS the property's live reference cell. Mapping it
    // back to the property would rewrite the same receiver a second time, and the inner
    // scoped aliasing path retires its receiver snapshot before that outer write-back runs.
    if crate::names::is_generated_local_name(name) {
        return None;
    }
    ctx.property_ref_alias_sources.get(name).cloned()
}

/// Formats the `Class::$property` label php-src uses in typed-reference diagnostics.
fn property_place_label(ctx: &LoweringContext<'_, '_>, place: &Expr) -> String {
    match &place.kind {
        ExprKind::PropertyAccess { object, property } => {
            let class = place_object_class_name(ctx, object)
                .and_then(|class| {
                    ctx.classes
                        .get(class.as_str())
                        .map(|info| {
                            info.property_declaring_classes
                                .get(property)
                                .cloned()
                                .unwrap_or(class)
                        })
                })
                .unwrap_or_else(|| "object".to_string());
            format!("{}::${}", class.trim_start_matches('\\'), property)
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            let class = super::static_receiver_class_name(ctx, receiver)
                .unwrap_or_else(|| "static".to_string());
            format!("{}::${}", class.trim_start_matches('\\'), property)
        }
        // A typed container element names the property that declares its element type.
        ExprKind::ArrayAccess { array, .. } => {
            let mut root = array.as_ref();
            while let ExprKind::ArrayAccess { array, .. } = &root.kind {
                root = array.as_ref();
            }
            match &root.kind {
                ExprKind::Variable(name) => format!("${name} element"),
                _ => format!("{} element", property_place_label(ctx, root)),
            }
        }
        _ => format!("${}", "value"),
    }
}

/// Narrows a boxed reference result back to the property's declared storage.
fn lower_place_writeback_value(
    ctx: &mut LoweringContext<'_, '_>,
    mixed: LoweredValue,
    property_ty: &PhpType,
    span: crate::span::Span,
) -> LoweredValue {
    let span = Some(span);
    match property_ty.codegen_repr() {
        // Container hashes and untyped properties share boxed Mixed storage already.
        PhpType::Mixed | PhpType::AssocArray { .. } => mixed,
        PhpType::Object(_) | PhpType::Array(_) => ctx.emit_owned_value(
            Op::MixedUnbox,
            vec![mixed.value],
            None,
            property_ty.clone(),
            Op::mixed_unbox_effects(property_ty),
            span,
        ),
        PhpType::Str => super::coerce_to_string_at_span(ctx, mixed, span),
        PhpType::Int => super::coerce_to_int_at_span(ctx, mixed, span),
        PhpType::Float => super::coerce_to_float_at_span(ctx, mixed, span),
        PhpType::Bool => super::lower_truthy_bool(ctx, mixed, span),
        _ => mixed,
    }
}

/// Writes every rewritten place back and retires the hidden temporary.
pub(super) fn finish_ref_place_rewrite(
    ctx: &mut LoweringContext<'_, '_>,
    rewrite: RefPlaceRewrite,
    span: crate::span::Span,
) {
    for plan in rewrite.plans {
        // The callee wrote through a boxed ref cell. Narrow it back to the property's
        // declared storage before the ordinary assignment runs.
        // A nullable-int element is stored as a boxed Mixed cell, so once the guard admitted
        // an int or null the boxed temporary is written back as it is.
        let tagged = plan.temp_type.codegen_repr() == PhpType::TaggedScalar;
        let needs_typed_local = plan.promoted
            && !matches!(
                plan.temp_type.codegen_repr(),
                PhpType::Mixed | PhpType::AssocArray { .. } | PhpType::TaggedScalar
            );
        let needs_guard = needs_typed_local || (plan.promoted && tagged);
        let next = needs_guard
            .then(|| ctx.builder.create_named_block("ref.writeback.next", vec![]));
        if needs_guard {
            guard_typed_writeback(ctx, &plan, span);
        }
        let writeback = if needs_typed_local {
            let temp_value = ctx.load_local(&plan.temp, Some(span));
            let converted =
                lower_place_writeback_value(ctx, temp_value, &plan.temp_type, span);
            let name = ctx.declare_synthetic_php_local(plan.temp_type.clone());
            ctx.store_local(&name, converted, plan.temp_type.clone(), Some(span));
            Some(name)
        } else {
            None
        };
        let value_name = writeback.as_deref().unwrap_or(&plan.temp);
        let value = Expr::new(ExprKind::Variable(value_name.to_string()), plan.place.span);
        let release_writeback = |ctx: &mut LoweringContext<'_, '_>| {
            release_plan_local(ctx, &plan.temp, &plan.temp_type, span);
            if let Some(writeback) = &writeback {
                release_plan_local(ctx, writeback, &plan.temp_type, span);
            }
            if let Some(snapshot) = &plan.snapshot {
                release_plan_local(ctx, snapshot, &plan.temp_type, span);
            }
        };
        if let Some(snapshot) = &plan.snapshot {
            // A second path (for example `$this->n = 7` inside the callee) may have changed
            // the property while the hidden reference temp was live. PHP's real reference
            // keeps that later write; only write the temp back when the property still holds
            // the value observed when the reference bound.
            let unchanged = Expr::new(
                ExprKind::BinaryOp {
                    left: Box::new(plan.place.clone()),
                    op: crate::parser::ast::BinOp::StrictEq,
                    right: Box::new(Expr::new(
                        ExprKind::Variable(snapshot.clone()),
                        plan.place.span,
                    )),
                },
                plan.place.span,
            );
            let condition = lower_expr(ctx, &unchanged).value;
            let write = ctx.builder.create_named_block("ref.writeback.unchanged", vec![]);
            let skip = ctx.builder.create_named_block("ref.writeback.changed", vec![]);
            let merge = ctx.builder.create_named_block("ref.writeback.merge", vec![]);
            ctx.builder.terminate(Terminator::CondBr {
                cond: condition,
                then_target: write,
                then_args: Vec::new(),
                else_target: skip,
                else_args: Vec::new(),
            });
            ctx.builder.position_at_end(write);
            lower_non_local_assignment_write(ctx, &plan.place, &value, plan.place.span);
            release_writeback(ctx);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(skip);
            release_writeback(ctx);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(merge);
        } else {
            lower_non_local_assignment_write(ctx, &plan.place, &value, plan.place.span);
            release_writeback(ctx);
        }
        if let Some(next) = next {
            ctx.builder.terminate(Terminator::Br {
                target: next,
                args: Vec::new(),
            });
            ctx.builder.position_at_end(next);
        }
    }
}

/// Rejects a boxed reference value that PHP's typed property would not accept.
///
/// A variadic or `mixed` by-reference parameter can assign any value through the reference
/// held by a typed property. php-src checks that value against the property type at the
/// assignment site, so a mismatched object would otherwise be unboxed as a raw pointer.
fn guard_typed_writeback(
    ctx: &mut LoweringContext<'_, '_>,
    plan: &RefPlacePlan,
    span: crate::span::Span,
) {
    // Read the current cell without taking ownership: the collector and the write-back still
    // need the same reference storage.
    let loaded = ctx.load_local(&plan.temp, Some(span));
    // Integer properties need php-src's weak int acceptance, including the finite i64
    // range check: a numeric string or float outside [-2^63, 2^63) is rejected instead of
    // being truncated into the reference cell.
    let condition = if matches!(
        plan.temp_type.codegen_repr(),
        PhpType::Int | PhpType::Narrow(_)
    ) {
        let temp = Expr::new(ExprKind::Variable(plan.temp.clone()), span);
        let accepted = crate::types::param_binding::runtime_weak_int_param_acceptance(&temp);
        Some(lower_expr(ctx, &accepted).value)
    } else {
        writeback_accepts_type(ctx, loaded.value, &plan.temp_type, span)
    };
    let Some(condition) = condition else {
        return;
    };
    let accepted = ctx.builder.create_named_block("ref.writeback.accepted", vec![]);
    let rejected = ctx.builder.create_named_block("ref.writeback.rejected", vec![]);
    ctx.builder.terminate(Terminator::CondBr {
        cond: condition,
        then_target: accepted,
        then_args: Vec::new(),
        else_target: rejected,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(rejected);
    emit_typed_reference_error(ctx, plan, span);
    ctx.builder.position_at_end(accepted);
}

/// Builds php-src's weak typed-property acceptance predicate with pure EIR reads.
///
/// Builtin predicates such as `is_int()` lower to calls whose argument cleanup can retire an
/// owned view of a promoted reference cell. These opcodes read the borrowed cell and never
/// release it.
fn writeback_accepts_type(
    ctx: &mut LoweringContext<'_, '_>,
    value: ValueId,
    ty: &PhpType,
    span: crate::span::Span,
) -> Option<ValueId> {
    let predicate = |ctx: &mut LoweringContext<'_, '_>, predicate: PhpTypePredicate| {
        ctx.emit_value(
            Op::TypePredicate,
            vec![value],
            Some(Immediate::TypePredicate(predicate)),
            PhpType::Bool,
            Op::TypePredicate.default_effects(),
            Some(span),
        )
        .value
    };
    let or = |ctx: &mut LoweringContext<'_, '_>, left: ValueId, right: ValueId| {
        ctx.emit_value(
            Op::IBitOr,
            vec![left, right],
            None,
            PhpType::Bool,
            Op::IBitOr.default_effects(),
            Some(span),
        )
        .value
    };
    match ty.codegen_repr() {
        // Integer and float properties accept numeric strings, floats and bools in PHP's
        // weak mode. The i64 range check is omitted (out-of-range numeric strings are a
        // separate parity gap), but this still keeps object and array payloads away from
        // the unbox path.
        PhpType::Int | PhpType::Float | PhpType::Narrow(_) => {
            let numeric = ctx.emit_value(
                Op::RuntimeCall,
                vec![value],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::IsNumeric,
                ))),
                PhpType::Bool,
                crate::ir_lower::effects_lookup::runtime_effects(),
                Some(span),
            );
            let boolean = predicate(ctx, PhpTypePredicate::Bool);
            Some(or(ctx, numeric.value, boolean))
        }
        PhpType::Str => {
            let stringable_class = ctx.intern_class_name("Stringable");
            let stringable = ctx.emit_value(
                Op::InstanceOf,
                vec![value],
                Some(Immediate::Data(stringable_class)),
                PhpType::Bool,
                Op::InstanceOf.default_effects(),
                Some(span),
            );
            let scalar = predicate(ctx, PhpTypePredicate::Scalar);
            Some(or(ctx, scalar, stringable.value))
        }
        PhpType::Bool | PhpType::False => Some(predicate(ctx, PhpTypePredicate::Scalar)),
        PhpType::Object(class) if class.is_empty() => {
            Some(predicate(ctx, PhpTypePredicate::Object))
        }
        PhpType::Object(class) => {
            let class_name = ctx.intern_class_name(class.as_str());
            Some(
                ctx.emit_value(
                    Op::InstanceOf,
                    vec![value],
                    Some(Immediate::Data(class_name)),
                    PhpType::Bool,
                    Op::InstanceOf.default_effects(),
                    Some(span),
                )
                .value,
            )
        }
        // A nullable-int element accepts exactly an int or null.
        PhpType::TaggedScalar => {
            let int = predicate(ctx, PhpTypePredicate::Int);
            let null = ctx.emit_value(Op::IsNull, vec![value], None, PhpType::Bool,
                Op::IsNull.default_effects(), Some(span)).value;
            Some(or(ctx, int, null))
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            Some(predicate(ctx, PhpTypePredicate::Array))
        }
        PhpType::Iterable => Some(predicate(ctx, PhpTypePredicate::Iterable)),
        PhpType::Resource(_) => Some(predicate(ctx, PhpTypePredicate::Resource)),
        PhpType::Callable => Some(
            ctx.emit_value(
                Op::RuntimeCall,
                vec![value],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::IsCallable,
                ))),
                PhpType::Bool,
                crate::ir_lower::effects_lookup::runtime_effects(),
                Some(span),
            )
            .value,
        ),
        PhpType::Void | PhpType::Never => Some(
            ctx.emit_value(
                Op::IsNull,
                vec![value],
                None,
                PhpType::Bool,
                Op::IsNull.default_effects(),
                Some(span),
            )
            .value,
        ),
        PhpType::Union(members) => {
            let mut predicates = members
                .iter()
                .map(|member| writeback_accepts_type(ctx, value, member, span))
                .collect::<Option<Vec<_>>>()?;
            let first = predicates.pop()?;
            Some(predicates.into_iter().fold(first, |left, right| {
                or(ctx, left, right)
            }))
        }
        // `mixed` accepts everything, and buffer/pointer/packed storage has no PHP-visible
        // assignment guard in this path.
        _ => None,
    }
}

/// Throws php-src's `Cannot assign ... to reference held by property ...` TypeError.
fn emit_typed_reference_error(
    ctx: &mut LoweringContext<'_, '_>,
    plan: &RefPlacePlan,
    span: crate::span::Span,
) {
    // The property still holds its pre-call value; the rejected type belongs to the boxed
    // reference cell the callee wrote. Read that cell, not the place.
    let rejected = Expr::new(ExprKind::Variable(plan.temp.clone()), span);
    let given = super::enum_argument_guards::runtime_debug_type(&rejected, span);
    let expected = crate::types::diagnostic_names::php_type_name(&plan.temp_type);
    let literal = |text: &str| Expr::new(ExprKind::StringLiteral(text.to_string()), span);
    let message = [
        literal("Cannot assign "),
        given,
        // A ref-bound local element names its variable, not a property.
        literal(if plan.place_label.starts_with('$') {
            " to reference held by "
        } else {
            " to reference held by property "
        }),
        literal(&plan.place_label),
        literal(" of type "),
        literal(&expected),
    ]
    .into_iter()
    .reduce(|left, right| {
        Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(left),
                op: crate::parser::ast::BinOp::Concat,
                right: Box::new(right),
            },
            span,
        )
    })
    .expect("the diagnostic always has a prefix and expected type");
    let exception = lower_expr(
        ctx,
        &Expr::new(
            ExprKind::NewObject {
                class_name: Name::unqualified("TypeError"),
                args: vec![message],
            },
            span,
        ),
    );
    // The throw unwinds the frame, which retires the reference cell; releasing the slot
    // here as well would race the unwind cleanup that already owns it.
    ctx.builder.terminate(Terminator::Throw {
        value: exception.value,
    });
}

/// Lowers a direct call whose by-reference argument needs a temporary place adapter.
///
/// Returns `None` — leaving the call to the ordinary lowering — unless its signature has a
/// by-reference regular parameter bound either to a statically array-typed non-local place or
/// to gradual local storage that needs a declared concrete representation. On a rewrite the
/// place is read into a hidden temporary, the call is re-lowered against that temporary, and
/// the temporary is written back so the caller's storage observes the mutation.
pub(super) fn lower_ref_place_function_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &Name,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let canonical = name.as_str();
    // A property with a cursor moves its pointer in place: a temporary would move a copy's.
    // A stable place keeps a frame cursor of its own for the same reason, and a seek never
    // writes the array, so there is nothing to write back.
    if super::array_pointer_call_has_property_cursor(ctx, canonical, args)
        || super::array_pointer_place_cursor_key(ctx, canonical, args).is_some()
    {
        return None;
    }
    let prefer_extension = source_prefers_extension_builtin(canonical);
    let sig = call_signature(ctx, canonical, prefer_extension)?;
    // A builtin's by-reference container mutators (`sort`, `array_pop`, ...) take the array VALUE
    // and write it back through the place; they cannot read a reference cell.
    let builtin_callee = prefer_extension
        || (!ctx.functions.contains_key(canonical) && !ctx.extern_functions.contains_key(canonical));
    if builtin_callee && sig.ref_params.iter().any(|is_ref| *is_ref) {
        if let Some(result) = array_push::lower_live_array_push_place(ctx, name, &sig, args, expr) {
            return Some(result);
        }
        if let Some(result) = live_property::lower_unshift_property_reference(ctx, name, &sig, args, expr) {
            return Some(result);
        }
    }
    if let Some(result) = key_sort::lower_key_sort_ref_place_call(ctx, canonical, &sig, args, expr)
    {
        return Some(result);
    }
    let mb_variables = canonical.eq_ignore_ascii_case("mb_convert_variables");
    if sig.ref_params.iter().any(|is_ref| *is_ref) && !args.iter().any(is_spread_arg) {
        if let Some(result) = lower_declared_array_usort_ref_place_call(
            ctx,
            name,
            canonical,
            &sig,
            args,
            expr,
        ) {
            return Some(result);
        }
    }
    // The preparation checks a `mixed` variable bound to a scalar by-reference parameter, and
    // its `TypeError` names the callee.
    let outer_description = (!builtin_callee).then(|| ctx.call_description.replace(canonical.to_string()));
    let prepared = prepare_ref_place_args_for(ctx, &sig, args, mb_variables, builtin_callee);
    if let Some(previous) = outer_description {
        ctx.call_description = previous;
    }
    let (call_args, plans) = prepared?;
    let result = lower_function_call(ctx, name, &call_args, expr);
    write_back_ref_place_args(ctx, plans);
    Some(result)
}

/// Replaces supported by-reference places and storage adapters with ordinary hidden locals.
///
/// The returned arguments can use the regular call lowering. Each plan retains the stabilized
/// place and hidden local needed by `write_back_ref_place_args()` after the call completes.
/// Returns `None` when no supported place requires rewriting.
pub(super) fn prepare_ref_place_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> Option<(Vec<Expr>, Vec<RefPlacePlan>)> {
    prepare_ref_place_args_for(ctx, sig, args, false, false)
}

/// [`prepare_ref_place_args`], where `mb_variables` selects `mb_convert_variables()`'s shape: its
/// by-reference variadic tail names the places, whichever form they are written in, and
/// `builtin_callee` says the call reaches a builtin rather than a user function.
fn prepare_ref_place_args_for(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    mb_variables: bool,
    builtin_callee: bool,
) -> Option<(Vec<Expr>, Vec<RefPlacePlan>)> {
    if !sig.ref_params.iter().any(|is_ref| *is_ref) {
        return None;
    }
    if args.iter().any(is_spread_arg) {
        // A spread cannot be split into per-parameter places here; PHP also rejects spreading
        // into a by-reference parameter, and the checker already reports that.
        return None;
    }
    let rewrite_indices: Vec<usize> = args
        .iter()
        .enumerate()
        .filter(|(index, arg)| {
            if mb_variables {
                let place = match &arg.kind {
                    ExprKind::NamedArg { name, value } if name == "var" || name == "vars" => value.as_ref(),
                    ExprKind::NamedArg { .. } => return false,
                    _ if *index >= 2 => arg,
                    _ => return false,
                };
                is_candidate_place_shape(place)
            } else {
                ref_param_binding(sig, *index, arg).is_some_and(|(param_index, place)| {
                    sig.params.get(param_index).is_some_and(|(_, param_type)| {
                        is_rewritable_non_local_ref_place(ctx, place, param_type, builtin_callee)
                    }) || declared_local_ref_needs_adapter(ctx, sig, param_index, place)
                })
            }
        })
        .map(|(index, _)| index)
        .collect();
    if rewrite_indices.is_empty() {
        return None;
    }
    let mut call_args: Vec<Expr> = args.to_vec();
    // php binds a reference when it reaches that argument, after the arguments written to its
    // left ran. The places are read below before the call lowers any argument, so a user
    // callee's earlier by-value arguments with effects are evaluated into hidden locals first:
    // their effects on a place are then in the place's read, and not overwritten by the
    // write-back.
    if !builtin_callee && !mb_variables {
        let last = rewrite_indices.iter().copied().max().unwrap_or(0);
        for index in 0..last {
            if rewrite_indices.contains(&index) || ref_param_binding(sig, index, &args[index]).is_some() {
                continue;
            }
            let (named, value) = match &args[index].kind {
                ExprKind::NamedArg { name, value } => (Some(name.clone()), value.as_ref()),
                _ => (None, &args[index]),
            };
            if !argument_has_effects(value) {
                continue;
            }
            let lowered = lower_expr(ctx, value);
            let value_type = normalize_value_php_type(ctx.builder.value_php_type(lowered.value));
            let temp = ctx.declare_synthetic_php_local(value_type.clone());
            ctx.store_local(&temp, lowered, value_type, Some(value.span));
            let variable = Expr::new(ExprKind::Variable(temp), value.span);
            call_args[index] = match named {
                Some(name) => Expr::new(
                    ExprKind::NamedArg { name, value: Box::new(variable) },
                    args[index].span,
                ),
                None => variable,
            };
        }
    }
    let mut plans: Vec<RefPlacePlan> = Vec::with_capacity(rewrite_indices.len());
    for index in rewrite_indices {
        let arg = &args[index];
        let (param_index, place_arg) = if mb_variables {
            let place = match &arg.kind {
                ExprKind::NamedArg { value, .. } => value.as_ref(),
                _ => arg,
            };
            (index.min(sig.params.len().saturating_sub(1)), place)
        } else {
            ref_param_binding(sig, index, arg)?
        };
        let place = stabilize_place(ctx, place_arg);
        // php reads a by-reference element or property WITHOUT a warning: a missing one is
        // created as null by the binding itself. `??` is the quiet read with that same answer.
        // Only for the shapes whose element may not exist yet in a way the typed path never
        // meets: an element of a GRADUAL container and a property named at run time. A typed
        // container keeps its plain read, whose ownership the heap-debug suite pins.
        let quiet_read = match &place.kind {
            ExprKind::DynamicPropertyAccess { .. } => true,
            ExprKind::ArrayAccess { array, .. } => static_place_type(ctx, array)
                .is_some_and(|ty| matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))),
            _ => false,
        };
        let read = if quiet_read {
            let quiet = Expr::new(
                ExprKind::NullCoalesce {
                    value: Box::new(place.clone()),
                    default: Box::new(Expr::new(ExprKind::Null, place.span)),
                },
                place.span,
            );
            lower_expr(ctx, &quiet)
        } else {
            lower_expr(ctx, &place)
        };
        // A parameter that writes a raw value needs a raw temporary, whichever place it stands
        // for: a boxed one would take the bare value and the write-back would store it as a box.
        let raw_param_over_boxed_read = !builtin_callee
            && !mb_variables
            && sig.params.get(param_index).is_some_and(|(_, param_ty)| {
                !matches!(param_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
                    && !(matches!(param_ty.codegen_repr(), PhpType::Object(_))
                        && matches!(place_arg.kind, ExprKind::Variable(_)))
            })
            && matches!(
                ctx.builder.value_php_type(read.value).codegen_repr(),
                PhpType::Mixed | PhpType::Union(_)
            );
        let needs_adapter = raw_param_over_boxed_read
            || declared_local_ref_needs_adapter(ctx, sig, param_index, place_arg);
        let value_type = if needs_adapter {
            normalize_value_php_type(sig.params.get(param_index)?.1.codegen_repr())
        } else {
            normalize_value_php_type(ctx.builder.value_php_type(read.value))
        };
        if needs_adapter && !builtin_callee && !mb_variables {
            if let ExprKind::Variable(local) = &place_arg.kind {
                super::call_arg_coercion::check_scalar_reference_local(
                    ctx, sig, param_index, local, place_arg.span,
                );
            }
        }
        // A variable another reference alias can reach (a closure's `use (&$v)`, a handler the
        // callee triggers) may change while the adapted copy is live; php's single reference
        // keeps that write, so the copy is written back only while the variable still holds
        // what the call started with. The snapshot keeps the variable's own value, taken before
        // the adapter converts it: the write-back compares it with the variable, not the copy.
        let snapshot = (needs_adapter && matches!(place.kind, ExprKind::Variable(_))).then(|| {
            let original_type = normalize_value_php_type(ctx.builder.value_php_type(read.value));
            let snapshot = ctx.declare_synthetic_php_local(original_type.clone());
            let copy = crate::ir_lower::ownership::acquire_if_refcounted(ctx, read, Some(place_arg.span));
            ctx.store_local(&snapshot, copy, original_type, Some(place_arg.span));
            snapshot
        });
        let read = if needs_adapter {
            crate::ir_lower::gradual_coercions::coerce_gradual_value_to_boundary(
                ctx,
                read,
                &value_type,
                Some(place_arg.span),
            )
        } else {
            read
        };
        let temp = ctx.declare_synthetic_php_local(value_type.clone());
        ctx.store_local(&temp, read, value_type.clone(), Some(place_arg.span));
        let variable = Expr::new(ExprKind::Variable(temp.clone()), place_arg.span);
        call_args[index] = match &arg.kind {
            ExprKind::NamedArg { name, .. } => Expr::new(
                ExprKind::NamedArg {
                    name: name.clone(),
                    value: Box::new(variable),
                },
                arg.span,
            ),
            _ => variable,
        };
        plans.push(RefPlacePlan {
            index,
            place_label: property_place_label(ctx, place_arg),
            place,
            temp,
            temp_type: value_type,
            promoted: false,
            snapshot,
        });
    }
    // Every rewritten argument now names a plain local, directly or as a named argument's
    // value, so recursive direct-call lowering cannot trigger this rewrite again.
    debug_assert!(plans.iter().all(|plan| {
        let rewritten = &call_args[plan.index];
        let place = match &rewritten.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => rewritten,
        };
        matches!(place.kind, ExprKind::Variable(_))
    }));
    Some((call_args, plans))
}

/// Returns whether evaluating an argument can run user code or write a variable, so that its
/// position relative to a by-reference place is observable.
fn argument_has_effects(expr: &Expr) -> bool {
    let mut found = false;
    crate::parser::ast::visit::walk_expr_nodes(expr, &mut |node| {
        if let crate::parser::ast::visit::Node::Expr(inner) = node {
            found |= matches!(
                inner.kind,
                ExprKind::FunctionCall { .. }
                    | ExprKind::MethodCall { .. }
                    | ExprKind::NullsafeMethodCall { .. }
                    | ExprKind::StaticMethodCall { .. }
                    | ExprKind::NewObject { .. }
                    | ExprKind::ExprCall { .. }
                    | ExprKind::Assignment { .. }
                    | ExprKind::PreIncrement(_)
                    | ExprKind::PostIncrement(_)
                    | ExprKind::PreDecrement(_)
                    | ExprKind::PostDecrement(_)
            );
        }
    });
    found
}

/// Writes every mutated hidden local back to its stabilized caller-visible place.
pub(super) fn write_back_ref_place_args(
    ctx: &mut LoweringContext<'_, '_>,
    plans: Vec<RefPlacePlan>,
) {
    for plan in plans {
        let writeback = |ctx: &mut LoweringContext<'_, '_>| {
            let value_type = ctx.local_type(&plan.temp);
            widen_local_container_place(ctx, &plan.place, value_type.clone());
            let value = Expr::new(ExprKind::Variable(plan.temp.clone()), plan.place.span);
            if let ExprKind::Variable(name) = &plan.place.kind {
                let lowered = lower_expr(ctx, &value);
                ctx.store_local(name, lowered, value_type, Some(plan.place.span));
            } else {
                lower_non_local_assignment_write(ctx, &plan.place, &value, plan.place.span);
            }
        };
        if let Some(snapshot) = &plan.snapshot {
            // A second path (for example `$this->n = 7` inside the callee) may have changed
            // the property while the hidden reference temp was live. PHP's real reference
            // would keep that later write; only write the temp back when the property still
            // holds the value it had when the reference bound.
            let unchanged = Expr::new(
                ExprKind::BinaryOp {
                    left: Box::new(plan.place.clone()),
                    op: crate::parser::ast::BinOp::StrictEq,
                    right: Box::new(Expr::new(
                        ExprKind::Variable(snapshot.clone()),
                        plan.place.span,
                    )),
                },
                plan.place.span,
            );
            let condition = lower_expr(ctx, &unchanged).value;
            let write = ctx.builder.create_named_block("ref.writeback.unchanged", vec![]);
            let skip = ctx.builder.create_named_block("ref.writeback.changed", vec![]);
            let merge = ctx.builder.create_named_block("ref.writeback.merge", vec![]);
            ctx.builder.terminate(Terminator::CondBr {
                cond: condition,
                then_target: write,
                then_args: Vec::new(),
                else_target: skip,
                else_args: Vec::new(),
            });
            ctx.builder.position_at_end(write);
            writeback(ctx);
            release_plan_local(ctx, &plan.temp, &plan.temp_type, plan.place.span);
            release_plan_local(ctx, snapshot, &plan.temp_type, plan.place.span);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(skip);
            release_plan_local(ctx, &plan.temp, &plan.temp_type, plan.place.span);
            release_plan_local(ctx, snapshot, &plan.temp_type, plan.place.span);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(merge);
        } else {
            writeback(ctx);
            release_plan_local(ctx, &plan.temp, &plan.temp_type, plan.place.span);
        }
    }
}

/// Releases one hidden reference/snapshot local after its write-back path is done.
fn release_plan_local(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    ty: &PhpType,
    span: crate::span::Span,
) {
    // The write-back retains into the place, so the temporary's own reference has to retire
    // here. Holding it to the end of the enclosing scope would keep the replaced value alive
    // past the statement that replaced it.
    let slot = ctx.declare_local(name, ty.clone());
    ctx.emit_void(
        Op::ReleaseLocalSlot,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        Op::ReleaseLocalSlot.default_effects(),
        Some(span),
    );
}

/// Publishes a rewritten element's post-call representation in its local root type.
///
/// A declared bare `array` by-reference parameter widens a concrete `Array(T)` argument to
/// `Array(Mixed)` before the call. When that argument came from `$map[$key]`, future reads of
/// the child must use the widened element layout too; otherwise they interpret boxed Mixed
/// cells as raw scalar slots. Property-rooted chains keep their declared class metadata and are
/// left unchanged here.
fn widen_local_container_place(
    ctx: &mut LoweringContext<'_, '_>,
    place: &Expr,
    value_type: PhpType,
) {
    let ExprKind::ArrayAccess { array, .. } = &place.kind else {
        return;
    };
    if let Some((name, root_type)) = widened_local_container_type(ctx, array, value_type) {
        ctx.set_local_type(&name, root_type);
    }
}

/// Rebuilds the type of a local-rooted container chain after one element changes layout.
fn widened_local_container_type(
    ctx: &LoweringContext<'_, '_>,
    container: &Expr,
    child_type: PhpType,
) -> Option<(String, PhpType)> {
    let container_type = static_place_type(ctx, container)?.codegen_repr();
    let widened = match container_type {
        PhpType::Array(_) => PhpType::Array(Box::new(child_type)),
        PhpType::AssocArray { key, .. } => PhpType::AssocArray {
            key,
            value: Box::new(child_type),
        },
        _ => return None,
    };
    match &container.kind {
        ExprKind::Variable(name) => Some((name.clone(), widened)),
        ExprKind::ArrayAccess { array, .. } => {
            widened_local_container_type(ctx, array, widened)
        }
        _ => None,
    }
}

/// Normalizes an unrestricted array place before `usort()` or `shuffle()` mutates it.
///
/// Declared `array` storage is a boxed indexed-or-associative value, and an UNTYPED array
/// property is hash storage (`normalize_untyped_instance_storage_for_eir`), while the user-sort
/// and shuffle runtimes permute one dense indexed layout. `array_values()` already owns the
/// target-neutral normalization both need, and both discard keys in PHP. The normalized value
/// then follows the ordinary hidden-local mutation and place writeback path.
fn lower_declared_array_usort_ref_place_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &Name,
    canonical: &str,
    sig: &FunctionSig,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let definition = crate::builtins::registry::lookup(canonical)?;
    if !matches!(
        definition.spec.semantics.lowering,
        crate::builtins::semantics::BuiltinLowering::Runtime(
            crate::ir::RuntimeCallTarget::Function(
                crate::ir::RuntimeFnId::Usort | crate::ir::RuntimeFnId::Shuffle
            )
        )
    ) {
        return None;
    }
    let (index, original_arg, place_arg) = args
        .iter()
        .enumerate()
        .find_map(|(index, arg)| ref_param_place(sig, index, arg).map(|place| (index, arg, place)))?;
    let place_type = static_place_type(ctx, place_arg)?;
    // A list place of concrete element type is only taken for `usort`, which sorts it through
    // zend_sort below; `shuffle` and the other typed lists keep the generic hidden-local path.
    let concrete_list_for_usort = canonical == "usort"
        && matches!(place_type.codegen_repr(), PhpType::Array(element)
            if element.codegen_repr() != PhpType::Mixed);
    if !is_candidate_place_shape(place_arg)
        || !(place_type.is_php_array()
            || concrete_list_for_usort
            || matches!(place_type.codegen_repr(), PhpType::AssocArray { .. }))
    {
        return None;
    }

    let place = stabilize_place(ctx, place_arg);
    let source = lower_expr(ctx, &place);
    // A place of concrete element type (`array<int>`, `array<int, string>`) is sorted through
    // php's own zend_sort order and rebuilt in the place's own layout, so the write-back stores
    // the type the place declares: the `array<mixed>` normalization below cannot be stored into
    // typed storage (a static or instance property of `array<int, T>` crashed on it).
    if canonical == "usort"
        && args.len() == 2
        && !crate::types::call_args::has_named_args(args)
        && !args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)))
    {
        let layout = place_type.codegen_repr();
        let element = match &layout {
            PhpType::Array(element) => Some(element.as_ref().clone()),
            PhpType::AssocArray { key, value } if key.codegen_repr() == PhpType::Int => {
                Some(value.as_ref().clone())
            }
            _ => None,
        };
        if let Some(element) = element.filter(|element| element.codegen_repr() != PhpType::Mixed) {
            use crate::synthetic_class::{
                e_call, e_index, e_str, e_var, s_assign, s_foreach,
            };
            let values_ty = PhpType::Array(Box::new(element));
            let values_value = super::emit_builtin_call_value(
                ctx,
                "array_values",
                vec![source.value],
                values_ty.clone(),
                place_arg.span,
                None,
            );
            let values = ctx.declare_synthetic_php_local(values_ty.clone());
            ctx.store_local(&values, values_value, values_ty.clone(), Some(place_arg.span));
            // A list place takes the sorted elements through the ordinary typed element write
            // (`place[$slot] = $values[$position]`): rebuilding a list local and storing it back
            // retyped it to `array<mixed>`, which a static property's exact-type store rejects.
            // The first write separates the place from `$values`, so reads still see the
            // unsorted list.
            if matches!(layout, PhpType::Array(_)) {
                let order = format!("{values}_zs_order");
                let callback =
                    super::compat_preludes::runtime_named_comparator_wrapper_args(ctx, args)
                        [1 - index]
                        .clone();
                let int = |name: &str| {
                    crate::synthetic_class::e_cast(crate::parser::ast::CastType::Int, e_var(name))
                };
                let stmts = vec![
                    s_assign(
                        &order,
                        e_call(
                            crate::array_gradual_prelude::ZS_ORDER_NAME,
                            vec![e_var(&values), callback, e_str("usort")],
                        ),
                    ),
                    s_foreach(
                        e_var(&order),
                        Some("__elephc_zs_slot"),
                        "__elephc_zs_position",
                        vec![crate::synthetic_class::s_expr(crate::synthetic_class::e_assign(
                            e_index(place.clone(), int("__elephc_zs_slot")),
                            e_index(e_var(&values), int("__elephc_zs_position")),
                        ))],
                    ),
                ];
                for stmt in stmts {
                    crate::ir_lower::stmt::lower_stmt(ctx, &stmt);
                }
                return Some(super::scalar_literals::lower_bool_literal(ctx, true, expr));
            }
            // The sorted list starts as a copy of the values and is overwritten slot by slot, so
            // it keeps the place's element layout (building it with `$sorted = []` and pushes
            // retypes the local to `array<mixed>`, which a typed store rejects). The first write
            // separates the copy, so the reads still see the unsorted list.
            let sorted = format!("{values}_zs_sorted");
            ctx.declare_local(&sorted, values_ty.clone());
            let stored = sorted.clone();
            let order = format!("{values}_zs_order");
            let callback =
                super::compat_preludes::runtime_named_comparator_wrapper_args(ctx, args)
                    [1 - index]
                    .clone();
            let int = |name: &str| {
                crate::synthetic_class::e_cast(crate::parser::ast::CastType::Int, e_var(name))
            };
            let stmts = vec![
                s_assign(
                    &order,
                    e_call(
                        crate::array_gradual_prelude::ZS_ORDER_NAME,
                        vec![e_var(&values), callback, e_str("usort")],
                    ),
                ),
                s_assign(&sorted, e_var(&values)),
                s_foreach(
                    e_var(&order),
                    Some("__elephc_zs_slot"),
                    "__elephc_zs_position",
                    vec![crate::synthetic_class::s_array_assign(
                        &sorted,
                        int("__elephc_zs_slot"),
                        e_index(e_var(&values), int("__elephc_zs_position")),
                    )],
                ),
            ];
            for stmt in stmts {
                crate::ir_lower::stmt::lower_stmt(ctx, &stmt);
            }
            let value = Expr::new(ExprKind::Variable(stored), place.span);
            lower_non_local_assignment_write(ctx, &place, &value, place.span);
            return Some(super::scalar_literals::lower_bool_literal(ctx, true, expr));
        }
    }
    let normalized_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let normalized = super::emit_builtin_call_value(
        ctx,
        "array_values",
        vec![source.value],
        normalized_ty.clone(),
        place_arg.span,
        None,
    );
    let temp = ctx.declare_synthetic_php_local(normalized_ty.clone());
    ctx.store_local(&temp, normalized, normalized_ty, Some(place_arg.span));

    let variable = Expr::new(ExprKind::Variable(temp.clone()), place_arg.span);
    let mut call_args = args.to_vec();
    call_args[index] = match &original_arg.kind {
        ExprKind::NamedArg { name, .. } => Expr::new(
            ExprKind::NamedArg {
                name: name.clone(),
                value: Box::new(variable),
            },
            original_arg.span,
        ),
        _ => variable,
    };
    let result = lower_function_call(ctx, name, &call_args, expr);
    let value = Expr::new(ExprKind::Variable(temp), place.span);
    lower_non_local_assignment_write(ctx, &place, &value, place.span);
    Some(result)
}

/// Returns the argument expression bound to a by-reference parameter, or `None`.
///
/// A positional argument binds to the parameter at the same index; a named argument
/// (`sort(array: $obj->items)`) binds to the parameter its name selects, so both call forms
/// reach the same rewrite. Variadic tail positions are excluded because only the visible
/// regular parameters carry the registry's by-reference markers.
fn ref_param_binding<'a>(
    sig: &FunctionSig,
    index: usize,
    arg: &'a Expr,
) -> Option<(usize, &'a Expr)> {
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    let (param_index, place) = match &arg.kind {
        ExprKind::NamedArg { name, value } => (
            sig.params.iter().position(|(param, _)| param == name)?,
            value.as_ref(),
        ),
        _ => (index, arg),
    };
    if param_index >= regular_param_count {
        return None;
    }
    if !sig.ref_params.get(param_index).copied().unwrap_or(false) {
        return None;
    }
    Some((param_index, place))
}

/// Returns just the by-reference place bound to one argument position.
///
/// `ref_param_binding` also hands back the resolved PARAMETER index, which the adapter decision
/// needs; the key-sort specializations only ever ask about parameter 0's place, so this keeps
/// their call sites reading as the question they are actually asking.
pub(super) fn ref_param_place<'a>(
    sig: &FunctionSig,
    index: usize,
    arg: &'a Expr,
) -> Option<&'a Expr> {
    ref_param_binding(sig, index, arg).map(|(_, place)| place)
}

/// Returns whether a boxed caller local needs a concrete temporary for this declared ref param.
fn declared_local_ref_needs_adapter(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    param_index: usize,
    place: &Expr,
) -> bool {
    if !sig
        .declared_params
        .get(param_index)
        .copied()
        .unwrap_or(false)
    {
        return false;
    }
    let ExprKind::Variable(name) = &place.kind else {
        return false;
    };
    let Some((_, expected)) = sig.params.get(param_index) else {
        return false;
    };
    let storage = ctx.local_storage_type(name).codegen_repr();
    let expected = expected.codegen_repr();
    // A by-reference object parameter checks its class at callee entry, after every argument ran
    // (php's RECV order), so the caller hands it the boxed cell instead of a pre-checked copy.
    if matches!(expected, PhpType::Object(_)) {
        return false;
    }
    // A `?ptr<T> &$p` parameter reads and writes the local's own pointer-word slot (address 0 is
    // null), so there is no boxed cell to adapt: a temporary written back would box the word.
    if matches!(expected, PhpType::Pointer(_)) {
        return false;
    }
    (matches!(storage, PhpType::Mixed | PhpType::Union(_))
        || ctx.local_awaits_boxed_reference_promotion(name))
        && !matches!(expected, PhpType::Mixed | PhpType::Union(_))
}

/// Returns whether a by-reference argument is a non-local mutable container place.
///
/// Plain locals are excluded because the existing lowering already writes the separated array
/// back to their frame slot. Gradual property and element values are included because their
/// runtime array shape is intentionally hidden behind `Mixed` until the mutator validates it.
fn is_rewritable_non_local_ref_place(
    ctx: &LoweringContext<'_, '_>,
    arg: &Expr,
    param_type: &PhpType,
    builtin_callee: bool,
) -> bool {
    if !is_candidate_place_shape(arg) {
        return false;
    }
    // A property bound to a user callee's by-reference parameter keeps main's shape: the
    // typed-property rewrite (`rewrite_typed_property_ref_args`) plus the call-boundary guard
    // read its CURRENT value strictly. The gradual-local adapter below would weakly coerce that
    // value first (a `mixed` property holding 3 into `float &`), hiding php's TypeError.
    if !builtin_callee
        && matches!(
            arg.kind,
            ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. }
        )
    {
        return false;
    }
    // A reference-promoted property is passed as its own cell to a user callee
    // (`call_arg_coercion::lower_by_ref_property_arg_with_signature`); a copy written back after
    // the call would give the callee a reference to the temporary instead.
    if !builtin_callee && super::call_arg_coercion::property_cell_serves_param(ctx, arg, param_type) {
        return false;
    }
    // A property the checker recorded a call-boundary type check for is judged by its CURRENT
    // value there (`call_arg_coercion::lower_signature_argument`). Copying it into a hidden
    // local typed by the parameter first would cast the value (`"abc"` to `0`) before the
    // check could see it.
    if !builtin_callee
        && matches!(
            ctx.throw_access_site(arg.span).map(|info| &info.kind),
            Some(crate::types::ThrowAccessKind::ReferenceArgumentType { .. })
        )
    {
        return false;
    }
    // A property reached through a NULLABLE property receiver (`$node->next->value`) binds for
    // WRITE in php: a null hop raises "Attempt to modify property" before the callee runs. The
    // declared-property argument path selects the receiver in write context and raises it; a
    // hidden local read would answer null with a warning and a tagged-scalar temporary the
    // write-back cannot restore.
    if !builtin_callee && property_through_nullable_property_receiver(ctx, arg) {
        return false;
    }
    // An element of a local hash, boxed array or boxed list binds the element's managed cell
    // (`lower_by_ref_array_element_arg_with_signature`). Copying it into a hidden local and
    // writing it back afterwards loses aliasing: `f($a["k"], $a["k"])` gave each parameter its
    // own copy, so a write through one was invisible through the other and the second
    // write-back undid the first.
    //
    // A builtin is the exception: its container mutators lower against the array value and a
    // writable receiver place (`ReceiverPlace`), not a reference cell. Handing `sort($m["k"])` the
    // cell made the backend refuse "sort for PHP type Pointer", and Symfony's
    // `Console\Helper\Table` (`array_pop` on an element) fell back to the interpreter.
    if let (false, ExprKind::ArrayAccess { array, .. }) = (builtin_callee, &arg.kind) {
        if let ExprKind::Variable(name) = &array.kind {
            // A concretely typed list element takes the cell path too: it widens the list to
            // boxed slots before exposing the element when the parameter is boxed. Through the
            // hidden local instead, the write-back published `array<mixed>` as the list's type
            // while its other slots still held raw values -- `f($a[0])` on `[[1, 2], [3, 4]]`
            // then read `$a[1]` as a float.
            if ctx.local_slots.contains_key(name)
                && matches!(
                    ctx.local_type(name).codegen_repr(),
                    PhpType::AssocArray { .. }
                        | PhpType::Mixed
                        | PhpType::Union(_)
                        | PhpType::Array(_)
                )
            {
                return false;
            }
        }
    }
    // The same holds for an element of an addressable PROPERTY or STATIC property: the user
    // callee must receive the element's own cell (`prepare_scoped_addressable_ref_array_receiver`
    // reifies the receiver as an alias first). Through the hidden local, a callee that KEEPS the
    // reference -- Symfony's `AttributeBag::initialize(array &$a) { $this->a = &$a; }` fed
    // `$this->data[$key]` by `MockArraySessionStorage::loadSession()` -- aliased the temporary,
    // which has no cell: "Cannot return a reference to storage that has no independent reference
    // cell", and the demo's login redirect killed the worker.
    if !builtin_callee && element_of_addressable_receiver(ctx, arg) {
        return false;
    }
    if static_place_type(ctx, arg).is_some_and(|php_type| {
        php_type.is_php_array() || matches!(
            php_type.codegen_repr(),
            PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Mixed
                | PhpType::Union(_)
        )
    }) {
        return true;
    }
    stable_untyped_receiver_property(ctx, arg, param_type)
}

/// Returns whether a by-reference argument is a statically array-typed non-local place.
///
/// The narrow form of [`is_rewritable_non_local_ref_place`] for a builtin callee: it leaves
/// `Mixed`/`Union` places to the caller, which handles them through the live-place path.
fn is_array_place(ctx: &LoweringContext<'_, '_>, arg: &Expr, param_type: &PhpType) -> bool {
    if super::call_arg_coercion::is_native_selection_reference_argument(ctx, arg) {
        return false;
    }
    if !is_candidate_place_shape(arg) {
        return false;
    }
    if static_place_type(ctx, arg).is_some_and(|php_type| {
        php_type.is_php_array() || matches!(
            php_type.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. }
        )
    }) {
        return true;
    }
    stable_untyped_receiver_property(ctx, arg, param_type)
}

/// Returns whether `arg` is an element (at any depth) of a property or static property that
/// `prepare_addressable_ref_array_receiver` can reify as an alias. Mirrors that function's
/// shape tests without emitting IR.
fn element_of_addressable_receiver(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> bool {
    // `inside_array` is true once at least one element level sits between the root and the
    // argument: a plain local is then an addressable root (`$outer[0]["k"]`, which
    // `prepare_scoped_addressable_ref_array_receiver` reifies level by level), but the flat
    // `$local["k"]` keeps its own cell path.
    fn addressable_root(ctx: &LoweringContext<'_, '_>, expr: &Expr, inside_array: bool) -> bool {
        match &expr.kind {
            ExprKind::Variable(name) => inside_array && ctx.local_slots.contains_key(name),
            ExprKind::PropertyAccess { object, property } => {
                super::property_fetch_for_write::by_ref_foreach_property_source_is_addressable(
                    ctx, object, property,
                )
            }
            ExprKind::StaticPropertyAccess { .. } => true,
            ExprKind::ArrayAccess { array, .. } => addressable_root(ctx, array, true),
            _ => false,
        }
    }
    match &arg.kind {
        ExprKind::ArrayAccess { array, .. } => addressable_root(ctx, array, false),
        _ => false,
    }
}

/// Accepts a direct stable property whose receiver type no longer names a single class.
///
/// A dynamic callable, or a `global` declaration anywhere in the program, widens the receiver
/// local to Mixed, and the property's storage shape stops being statically knowable. The read
/// then lowers to a Mixed value, so the hidden temporary is Mixed too and can represent an
/// array receiver as faithfully as a builtin that re-types a scalar argument — which is why the
/// param-type filter here only has to exclude parameters the temporary cannot carry. The
/// builtin's own by-reference contract performs the runtime value check. Restricting the
/// fallback to a local, `$this`, or an unclassifiable call-result receiver keeps the receiver
/// from being evaluated twice: a call result is lowered once into a hidden local by
/// `stabilize_place`, and the read and the write-back both address that local.
fn stable_untyped_receiver_property(
    ctx: &LoweringContext<'_, '_>,
    arg: &Expr,
    param_type: &PhpType,
) -> bool {
    if !param_type.is_php_array()
        && !matches!(
            param_type.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed
        )
    {
        return false;
    }
    let ExprKind::PropertyAccess { object, .. } = &arg.kind else {
        return false;
    };
    // A call result whose class the checker cannot name is retained once by `stabilize_place`
    // before the read, so its side effects run a single time and the write-back targets that
    // same object.
    if matches!(
        object.kind,
        ExprKind::FunctionCall { .. } | ExprKind::MethodCall { .. }
            | ExprKind::StaticMethodCall { .. } | ExprKind::ExprCall { .. }
            | ExprKind::ClosureCall { .. }
    ) {
        return place_object_class_name(ctx, object).is_none();
    }
    if !is_stable_property_receiver_chain(object) {
        return false;
    }
    matches!(
        static_place_type(ctx, object).map(|ty| ty.codegen_repr()),
        Some(PhpType::Mixed | PhpType::Union(_))
    )
}

/// Returns whether a receiver is a local, `$this`, or a plain property chain rooted at one.
///
/// `sort($o->inner->items)` with an untyped `$inner` reads the receiver as Mixed too; refusing
/// the chain left the call on the by-value path, where the sort ran on a copy and was silently
/// lost. A plain chain has no call or index expression, so reading it again for the write-back
/// evaluates nothing twice that php would evaluate once, magic accessors aside.
fn is_stable_property_receiver_chain(object: &Expr) -> bool {
    match &object.kind {
        ExprKind::Variable(_) | ExprKind::This => true,
        ExprKind::PropertyAccess { object, .. } => is_stable_property_receiver_chain(object),
        _ => false,
    }
}

/// Returns whether an argument has one of the place shapes this rewrite can read and write.
fn is_candidate_place_shape(arg: &Expr) -> bool {
    matches!(
        arg.kind,
        ExprKind::PropertyAccess { .. }
            | ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
            | ExprKind::ArrayAccess { .. }
    )
}

/// Resolves the static PHP type of a place expression without emitting any IR.
///
/// Only the shapes this module can read and write back are resolved — locals, `$this`,
/// declared instance properties, declared static properties, and elements of those. Anything
/// else returns `None`, which keeps the call on its pre-existing lowering path.
pub(super) fn static_place_type(ctx: &LoweringContext<'_, '_>, expr: &Expr) -> Option<PhpType> {
    match &expr.kind {
        ExprKind::Variable(name) => {
            if ctx.has_local_slot(name) {
                Some(ctx.local_type(name))
            } else {
                None
            }
        }
        ExprKind::This => {
            if ctx.has_local_slot("this") {
                Some(ctx.local_type("this"))
            } else {
                None
            }
        }
        ExprKind::PropertyAccess { object, property } => {
            let class_name = place_object_class_name(ctx, object)?;
            let class_info = ctx.classes.get(class_name.as_str())?;
            if let Some((_, (_, property_ty))) = class_info.visible_property(property) {
                return Some(normalize_value_php_type(property_ty.clone()));
            }
            // An undeclared property on a class that permits dynamic properties has no
            // static layout. Its live Mixed cell can still be read, mutated through a
            // hidden reference temporary, and assigned back.
            (class_info.has_property_hash_storage()
                || class_name.eq_ignore_ascii_case("stdClass"))
            .then_some(PhpType::Mixed)
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            // Class metadata retains the declared PHP array shape; the ordinary
            // value-result query has already collapsed that shape to Mixed.
            let class_name = super::static_receiver_class_name(ctx, receiver)?;
            ctx.classes.get(class_name.as_str())?.static_properties.iter()
                .find(|(name, _)| name == property)
                .map(|(_, ty)| ty.clone())
        }
        // A property named at run time has no declared type to read; it is whatever the object
        // holds. Only a receiver this module can re-read qualifies.
        ExprKind::DynamicPropertyAccess { object, .. } => {
            let receiver = static_place_type(ctx, object)?;
            // A SimpleXML selection is a view into the document: it is bound through the native
            // reference protocol, never read and written back as a place. The receiver may be a
            // native XML class or, in a program that links SimpleXML, any erased value.
            if ctx.classes.contains_key("SimpleXMLElement") {
                let may_be_xml = match receiver.codegen_repr() {
                    PhpType::Mixed | PhpType::Union(_) => true,
                    PhpType::Object(class) => {
                        class.is_empty()
                            || ctx.interfaces.contains_key(&class)
                            || crate::types::builtin_classes::has_native_dimensions(&class, ctx.classes)
                    }
                    _ => false,
                };
                if may_be_xml {
                    return None;
                }
            }
            Some(PhpType::Mixed)
        }
        ExprKind::ArrayAccess { array, .. } => {
            match static_place_type(ctx, array)?.codegen_repr() {
                PhpType::Array(elem_ty) => Some(normalize_value_php_type(*elem_ty)),
                PhpType::AssocArray { value, .. } => Some(normalize_value_php_type(*value)),
                // A gradual container -- an untyped `&$target` parameter, say -- holds an array
                // at run time or becomes one: `f($target[$k])` passes that element by reference,
                // and the element is whatever the array holds. Without this the call took the
                // plain path and the callee's write never reached `$target`, so Laravel's
                // recursive `data_set($target[$segment], ...)` returned an empty result.
                PhpType::Mixed | PhpType::Union(_) => Some(PhpType::Mixed),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Resolves the class a property receiver refers to, for property-type lookup.
///
/// Returns `None` for a receiver whose static type is not a single known class — `Mixed`,
/// a union, or an unresolved local — so the caller leaves the argument on its existing path.
/// Whether `arg` is `$a->b->c` whose receiver `$a->b` is a nullable property.
fn property_through_nullable_property_receiver(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> bool {
    let ExprKind::PropertyAccess { object, .. } = &arg.kind else {
        return false;
    };
    matches!(object.kind, ExprKind::PropertyAccess { .. })
        && static_place_type(ctx, object).is_some_and(
            |ty| matches!(&ty, PhpType::Union(members) if members.contains(&PhpType::Void)),
        )
}

/// Whether `place` is an instance property whose slot carries no declared type.
fn untyped_property_place(ctx: &LoweringContext<'_, '_>, place: &Expr) -> bool {
    let ExprKind::PropertyAccess { object, property } = &place.kind else {
        return false;
    };
    let Some(class_name) = place_object_class_name(ctx, object) else {
        return false;
    };
    let Some(info) = ctx.classes.get(class_name.as_str()) else {
        return false;
    };
    info.visible_property_index(property)
        .is_some_and(|index| !info.property_slot_is_declared(index, property))
}

fn place_object_class_name(ctx: &LoweringContext<'_, '_>, object: &Expr) -> Option<String> {
    if let Some(PhpType::Object(class_name)) =
        static_place_type(ctx, object).map(|ty| ty.codegen_repr())
    {
        return Some(class_name.trim_start_matches('\\').to_string());
    }
    super::instance_callable_object_class(ctx, object)
}

/// Rebuilds a place expression so it can be evaluated twice — once to read, once to write.
///
/// Non-trivial container indexes are evaluated once into synthetic locals. A property receiver
/// reached through another place is likewise retained in a synthetic local before the initial
/// read: the builtin may replace that containing place while it runs, and the write-back must
/// still target the object selected when PHP resolved the by-reference argument. Reusing that
/// borrowed local also avoids leaking the owned object returned by a second container read.
///
/// Infallible by construction: the caller only reaches this for an argument
/// `static_place_type` already resolved, and that resolver matches exactly the variants below.
/// An unmatched shape is returned unchanged, which is the conservative identity — it cannot be
/// reached without emitting IR for a place this module then refuses to write back.
pub(super) fn stabilize_place(ctx: &mut LoweringContext<'_, '_>, place: &Expr) -> Expr {
    match &place.kind {
        ExprKind::PropertyAccess { object, property } => {
            let object = stabilize_place(ctx, object);
            let object = if matches!(&object.kind, ExprKind::Variable(_) | ExprKind::This) {
                object
            } else {
                let value = lower_expr(ctx, &object);
                let value_type =
                    normalize_value_php_type(ctx.builder.value_php_type(value.value));
                let temp = ctx.declare_synthetic_php_local(value_type.clone());
                ctx.store_local(&temp, value, value_type, Some(object.span));
                Expr::new(ExprKind::Variable(temp), object.span)
            };
            Expr::new(
                ExprKind::PropertyAccess {
                    object: Box::new(object),
                    property: property.clone(),
                },
                place.span,
            )
        }
        // The name is evaluated once, like an index: `f($o->{next_name()})` names one property.
        ExprKind::DynamicPropertyAccess { object, property } => {
            let object = stabilize_place(ctx, object);
            let property = stabilize_index(ctx, property);
            Expr::new(
                ExprKind::DynamicPropertyAccess {
                    object: Box::new(object),
                    property: Box::new(property),
                },
                place.span,
            )
        }
        ExprKind::ArrayAccess { array, index } => {
            let array = stabilize_place(ctx, array);
            let index = stabilize_index(ctx, index);
            Expr::new(
                ExprKind::ArrayAccess {
                    array: Box::new(array),
                    index: Box::new(index),
                },
                place.span,
            )
        }
        _ => place.clone(),
    }
}

/// Stabilizes a property place for a by-reference argument.
///
/// A variable receiver can be reassigned by a later argument (`f($box->p, $box = $other)`),
/// but PHP binds the property of the object that was there when the first argument was
/// evaluated. Capture that object in a hidden local so the deferred guard and the write-back
/// keep addressing it instead of the replacement.
pub(super) fn stabilize_property_receiver_place(
    ctx: &mut LoweringContext<'_, '_>,
    place: &Expr,
) -> Expr {
    let place = stabilize_place(ctx, place);
    let ExprKind::PropertyAccess { object, property } = &place.kind else {
        return place;
    };
    if !matches!(object.kind, ExprKind::Variable(_)) {
        return place;
    }
    let value = lower_expr(ctx, object);
    let value_type = ctx.builder.value_php_type(value.value);
    let temp = ctx.declare_synthetic_php_local(value_type.clone());
    ctx.store_local(&temp, value, value_type, Some(object.span));
    Expr::new(
        ExprKind::PropertyAccess {
            object: Box::new(Expr::new(ExprKind::Variable(temp), object.span)),
            property: property.clone(),
        },
        place.span,
    )
}

/// Evaluates a container index once when re-evaluating it could repeat a side effect.
///
/// Literals and already-stored locals are re-read directly; anything else is lowered into a
/// synthetic local whose variable reference replaces the original index expression, so
/// `sort($m[next_index()])` calls `next_index()` exactly once like PHP.
fn stabilize_index(ctx: &mut LoweringContext<'_, '_>, index: &Expr) -> Expr {
    if matches!(
        index.kind,
        ExprKind::Variable(_)
            | ExprKind::This
            | ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::StringLiteral(_)
            | ExprKind::BoolLiteral(_)
            | ExprKind::Null
    ) {
        return index.clone();
    }
    let value = lower_expr(ctx, index);
    let value_type = normalize_value_php_type(ctx.builder.value_php_type(value.value));
    let temp = ctx.declare_synthetic_php_local(value_type.clone());
    ctx.store_local(&temp, value, value_type, Some(index.span));
    Expr::new(ExprKind::Variable(temp), index.span)
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit coverage for the by-reference place rewrite's argument classification.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - These assertions are pure predicates over AST shapes; the end-to-end behavior is
    //!   covered by `tests/codegen/arrays/` and `tests/codegen/objects/property_access/`.

    use super::*;
    use crate::parser::ast::StaticReceiver;
    use crate::span::Span;

    /// A plain local argument is never treated as a rewritable place: the backend's
    /// local-slot write-back already stores the separated array back for it.
    #[test]
    fn plain_local_is_not_a_candidate_place_shape() {
        let local = Expr::new(ExprKind::Variable("a".to_string()), Span::dummy());
        assert!(!is_candidate_place_shape(&local));
    }

    /// Property, static-property, and element arguments are the shapes the rewrite considers.
    #[test]
    fn property_and_element_shapes_are_candidate_places() {
        let span = Span::dummy();
        let object = Expr::new(ExprKind::Variable("o".to_string()), span);
        let property = Expr::new(
            ExprKind::PropertyAccess {
                object: Box::new(object.clone()),
                property: "items".to_string(),
            },
            span,
        );
        let static_property = Expr::new(
            ExprKind::StaticPropertyAccess {
                receiver: StaticReceiver::Self_,
                property: "items".to_string(),
            },
            span,
        );
        let element = Expr::new(
            ExprKind::ArrayAccess {
                array: Box::new(object),
                index: Box::new(Expr::new(ExprKind::IntLiteral(0), span)),
            },
            span,
        );
        assert!(is_candidate_place_shape(&property));
        assert!(is_candidate_place_shape(&static_property));
        assert!(is_candidate_place_shape(&element));
    }
}
