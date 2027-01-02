//! Purpose:
//! Lowers a mutating builtin call whose by-reference array argument is a *place* other than
//! a plain local — an object property, a static property, or a container element — as an
//! explicit read/mutate/write-back sequence through a hidden temporary.
//!
//! Called from:
//! - `crate::ir_lower::expr::lower_function_call()`, before the builtin fast paths, so the
//!   rewritten call re-enters the ordinary local-variable by-reference lowering.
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
//! - Place types are resolved statically (no IR is emitted before the decision), so a shape
//!   this module cannot resolve falls through to the pre-existing lowering unchanged.

use crate::ir::{Immediate, Op, PhpTypePredicate, RuntimeCallTarget, RuntimeFnId, Terminator, ValueId};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::names::Name;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType};

mod key_sort;
mod array_push;
mod element_guard;
mod live_property;

pub(super) use live_property::lower_unshift_property_reference;

use super::{
    call_signature, is_spread_arg, lower_expr, lower_function_call,
    lower_non_local_assignment_write, normalize_value_php_type, source_prefers_extension_builtin,
};

/// One by-reference argument rewritten into a hidden temporary.
///
/// `place` is the stabilized target expression written back after the call; `temp` is the
/// hidden local holding the mutated array while the builtin runs.
struct RefPlacePlan {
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
    /// Set when a pointer move may reach its element through an object.
    overloaded: Option<OverloadedCopy>,
}

/// The hidden locals of a pointer move that may act on a copy PHP never writes back.
struct OverloadedCopy {
    /// False for a temporary, which has no place a write-back could be lowered for.
    writable: bool,
    /// True at run time when the element was read through an object.
    flag: String,
    /// A second owner of the copy while it moves, or null when the place is written back.
    hold: String,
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
        let Some(place_ty) = static_place_type(ctx, place_arg) else {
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
        let property_place = matches!(
            place.kind,
            ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. }
        );
        let value_type = static_place_type(ctx, &place)
            .map(normalize_value_php_type)
            .unwrap_or(PhpType::Mixed);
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
            overloaded: None,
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

/// Whether `place` is an element of a value no variable or property holds, such as a call result.
fn is_temporary_element(place: &Expr) -> bool {
    let mut current = place;
    while let ExprKind::ArrayAccess { array, .. } = &current.kind {
        current = array;
    }
    !matches!(
        current.kind,
        ExprKind::Variable(_)
            | ExprKind::This
            | ExprKind::PropertyAccess { .. }
            | ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
    )
}

/// Returns whether a builtin moves its array argument's internal pointer.
fn moves_array_pointer(name: &str) -> bool {
    let name = name.trim_start_matches('\\').to_ascii_lowercase();
    matches!(name.as_str(), "next" | "prev" | "reset" | "end")
}

/// Whether `place` is an element a pointer move can reach: anything but a string offset. One
/// read through an object's offsets is a copy, which `flag_overloaded_element` records.
fn is_array_element_place(ctx: &LoweringContext<'_, '_>, place: &Expr) -> bool {
    let ExprKind::ArrayAccess { array, .. } = &place.kind else {
        return false;
    };
    !matches!(
        static_place_type(ctx, array).map(|ty| ty.codegen_repr()),
        Some(PhpType::Str)
    ) && (!matches!(array.kind, ExprKind::ArrayAccess { .. }) || is_array_element_place(ctx, array))
}

/// Separates every container on the way to an element whose array pointer is about to move.
///
/// PHP separates the whole path before the move. Writing the element back over itself does
/// that at any depth, and once the hidden hold is released the element has one owner per
/// container that holds it, so an array nothing else shares keeps its pointer.
fn separate_element_holders(
    ctx: &mut LoweringContext<'_, '_>,
    place: &Expr,
    span: crate::span::Span,
) {
    let held = lower_expr(ctx, place);
    let held_type = normalize_value_php_type(ctx.builder.value_php_type(held.value));
    let temp = ctx.declare_synthetic_php_local(held_type.clone());
    ctx.store_local(&temp, held, held_type.clone(), Some(span));
    let restored = Expr::new(ExprKind::Variable(temp.clone()), span);
    lower_non_local_assignment_write(ctx, place, &restored, span);
    release_plan_local(ctx, &temp, &held_type, span);
}

/// Records in a flag local whether the way to `place` goes through an object's offsets or a
/// magic property, so that PHP reads a copy it never writes back.
///
/// A magic root is recognised from the receiver's class without reading the property. Only a
/// container whose static type leaves it open is then tested, outermost first, so nothing is
/// read through an object. Returns `None` when neither can happen.
fn flag_overloaded_element(
    ctx: &mut LoweringContext<'_, '_>,
    place: &Expr,
    span: crate::span::Span,
) -> Option<String> {
    let mut containers = Vec::new();
    let mut current = place;
    while let ExprKind::ArrayAccess { array, .. } = &current.kind {
        containers.push(array.as_ref());
        current = array;
    }
    let open = containers.iter().any(|container| {
        !matches!(
            static_place_type(ctx, container).map(|ty| ty.codegen_repr()),
            Some(PhpType::Array(_) | PhpType::AssocArray { .. })
        )
    });
    let magic = containers
        .last()
        .and_then(|root| magic_property_test(ctx, root, span));
    if !open && magic.is_none() {
        return None;
    }
    let flag = ctx.declare_synthetic_php_local(PhpType::Bool);
    let initial = magic.unwrap_or_else(|| Expr::new(ExprKind::BoolLiteral(false), span));
    let value = lower_expr(ctx, &initial);
    ctx.store_local(&flag, value, PhpType::Bool, Some(span));
    if !open {
        return Some(flag);
    }
    let null = Expr::new(ExprKind::Null, span);
    let test = containers
        .iter()
        .rev()
        .map(|container| {
            // A statically typed object is read as it is: `??` is only for a container that
            // may be missing.
            let typed_object = matches!(
                static_place_type(ctx, container).map(|ty| ty.codegen_repr()),
                Some(PhpType::Object(_))
            );
            let value = if typed_object {
                (*container).clone()
            } else {
                Expr::new(
                    ExprKind::NullCoalesce {
                        value: Box::new((*container).clone()),
                        default: Box::new(null.clone()),
                    },
                    span,
                )
            };
            let object = Expr::new(
                ExprKind::FunctionCall {
                    name: Name::unqualified("is_object"),
                    args: vec![value.clone()],
                },
                span,
            );
            match attached_storage_test(ctx, &value, span) {
                Some(attached) => Expr::binop(
                    object,
                    crate::parser::ast::BinOp::And,
                    Expr::new(ExprKind::Not(Box::new(attached)), span),
                ),
                None => object,
            }
        })
        .reduce(|left, right| {
            Expr::new(
                ExprKind::BinaryOp {
                    left: Box::new(left),
                    op: crate::parser::ast::BinOp::Or,
                    right: Box::new(right),
                },
                span,
            )
        })?;
    unless_flagged(ctx, Some(&flag), span, |ctx| {
        let value = lower_expr(ctx, &test);
        ctx.store_local(&flag, value, PhpType::Bool, Some(span));
    });
    Some(flag)
}

/// Raises PHP's "Indirect modification" notice when the `flag` local says the element moved
/// is a copy read through `__get()` or an object's offsets.
fn notice_unwritten_copy(
    ctx: &mut LoweringContext<'_, '_>,
    place: &Expr,
    flag: &str,
    span: crate::span::Span,
) {
    let mut containers = Vec::new();
    let mut current = place;
    while let ExprKind::ArrayAccess { array, .. } = &current.kind {
        containers.push(array.as_ref());
        current = array;
    }
    let call = |name: &str, args: Vec<Expr>| {
        Expr::new(ExprKind::FunctionCall { name: Name::unqualified(name), args }, span)
    };
    let notice = |what: &str, receiver: &Expr, rest: Vec<Expr>| {
        let text = |value: &str| Expr::new(ExprKind::StringLiteral(value.to_string()), span);
        let joined = |left: Expr, right: Expr| {
            Expr::binop(left, crate::parser::ast::BinOp::Concat, right)
        };
        let message = rest.into_iter().fold(
            joined(
                text(&format!("Indirect modification of overloaded {what} ")),
                call("get_class", vec![receiver.clone()]),
            ),
            joined,
        );
        let message = joined(message, text(" has no effect"));
        vec![crate::parser::ast::Stmt::new(
            crate::parser::ast::StmtKind::ExprStmt(call("__elephc_builtin_notice", vec![message])),
            span,
        )]
    };
    let mut branches = Vec::new();
    if let Some(root) = containers.last() {
        let text = |value: String| Expr::new(ExprKind::StringLiteral(value), span);
        let named = match &root.kind {
            ExprKind::PropertyAccess { object, property } => {
                Some((object, vec![text(format!("::${property}"))]))
            }
            ExprKind::DynamicPropertyAccess { object, property } => {
                Some((object, vec![text("::$".to_string()), property.as_ref().clone()]))
            }
            _ => None,
        };
        if let Some((object, rest)) = named {
            if let Some(test) = magic_property_test(ctx, root, span) {
                branches.push((test, notice("property", object, rest)));
            }
        }
    }
    for container in containers.iter().rev() {
        let typed = static_place_type(ctx, container).map(|ty| ty.codegen_repr());
        if matches!(typed, Some(PhpType::Array(_) | PhpType::AssocArray { .. })) {
            continue;
        }
        let test = call("is_object", vec![(*container).clone()]);
        branches.push((test, notice("element of", container, Vec::new())));
    }
    let mut branches = branches.into_iter();
    let Some((condition, body)) = branches.next() else { return; };
    let chain = crate::synthetic_class::s_if(condition, body, branches.collect(), None);
    let mut guard = crate::synthetic_class::s_if(
        Expr::new(ExprKind::Variable(flag.to_string()), span),
        vec![chain],
        Vec::new(),
        None,
    );
    guard.span = span;
    crate::ir_lower::stmt::lower_stmt(ctx, &guard);
}

/// Builds the runtime test for `value` being an `ArrayObject` or `ArrayIterator` that hands
/// out its own storage: PHP moves such an element in place, so it is written back like an
/// array element. A subclass with its own `offsetGet()` or `offsetSet()` is left out.
fn attached_storage_test(
    ctx: &LoweringContext<'_, '_>,
    value: &Expr,
    span: crate::span::Span,
) -> Option<Expr> {
    let native = ["ArrayObject", "ArrayIterator"];
    let internal = |name: &str| ctx.classes.get(name).is_some_and(|class| class.is_internal);
    let mut overriding: Vec<&String> = ctx
        .classes
        .iter()
        .filter(|(_, class)| {
            !class.is_internal
                && ["offsetget", "offsetset"].iter().any(|method| {
                    class
                        .method_impl_classes
                        .get(*method)
                        .is_some_and(|owner| !internal(owner))
                })
        })
        .map(|(name, _)| name)
        .collect();
    overriding.sort();
    let any_of = |names: Vec<&str>| {
        names
            .into_iter()
            .map(|name| {
                Expr::new(
                    ExprKind::InstanceOf {
                        value: Box::new(value.clone()),
                        target: crate::parser::ast::InstanceOfTarget::Name(Name::from(name)),
                    },
                    span,
                )
            })
            .reduce(|left, right| Expr::binop(left, crate::parser::ast::BinOp::Or, right))
    };
    let stored = any_of(native.into_iter().filter(|name| internal(name)).collect())?;
    Some(match any_of(overriding.iter().map(|name| name.as_str()).collect()) {
        Some(own) => Expr::binop(
            stored,
            crate::parser::ast::BinOp::And,
            Expr::new(ExprKind::Not(Box::new(own)), span),
        ),
        None => stored,
    })
}

/// Builds the runtime test for `root` being a property that its receiver serves through
/// `__get()`: an instance of a class with `__get()` that does not show that property here.
fn magic_property_test(
    ctx: &LoweringContext<'_, '_>,
    root: &Expr,
    span: crate::span::Span,
) -> Option<Expr> {
    let (object, property, computed) = match &root.kind {
        ExprKind::PropertyAccess { object, property } => (object, Some(property), None),
        ExprKind::DynamicPropertyAccess { object, property } => (object, None, Some(property)),
        _ => return None,
    };
    // Class maps are unordered; sorted names keep the emitted program reproducible.
    let mut magic: Vec<_> = ctx
        .classes
        .iter()
        .filter(|(_, class)| class.methods.contains_key("__get"))
        .collect();
    magic.sort_by_key(|(name, _)| name.as_str());
    let instance = |name: &str| {
        Expr::new(
            ExprKind::InstanceOf {
                value: object.clone(),
                target: crate::parser::ast::InstanceOfTarget::Name(Name::from(name)),
            },
            span,
        )
    };
    let either = |left: Expr, right: Expr| Expr::binop(left, crate::parser::ast::BinOp::Or, right);
    let both = |left: Expr, right: Expr| Expr::binop(left, crate::parser::ast::BinOp::And, right);
    let mut hidden = Vec::new();
    let mut shown = Vec::new();
    for (name, class) in magic {
        let inside = ctx.current_class.as_deref() == Some(name.as_str());
        let visible: Vec<&String> = class
            .properties
            .iter()
            .map(|(declared, _)| declared)
            .filter(|declared| {
                inside
                    || matches!(
                        class.property_visibilities.get(*declared),
                        Some(crate::parser::ast::Visibility::Public)
                    )
            })
            .collect();
        match (property, computed) {
            (Some(property), _) if visible.contains(&property) => shown.push(instance(name)),
            (Some(_), _) => hidden.push(instance(name)),
            // A computed name is matched against the visible ones at run time.
            (None, Some(computed)) => {
                hidden.push(instance(name));
                if !visible.is_empty() {
                    let text = |value: &str| {
                        Expr::new(ExprKind::StringLiteral(value.to_string()), span)
                    };
                    let names = visible.iter().map(|declared| text(declared)).collect();
                    let listed = Expr::new(
                        ExprKind::FunctionCall {
                            name: Name::unqualified("in_array"),
                            args: vec![
                                computed.as_ref().clone(),
                                Expr::new(ExprKind::ArrayLiteral(names), span),
                            ],
                        },
                        span,
                    );
                    shown.push(both(instance(name), listed));
                }
            }
            (None, None) => return None,
        }
    }
    let hidden = hidden.into_iter().reduce(either)?;
    Some(match shown.into_iter().reduce(either) {
        Some(shown) => both(hidden, Expr::new(ExprKind::Not(Box::new(shown)), span)),
        None => hidden,
    })
}

/// Takes a second hold on the copy in `temp` when the `flag` local says it is not written back.
///
/// The move otherwise takes the copy and the value it was read from for a single array held by
/// its place and temporary, and would move the pointer they share.
fn hold_unwritten_copy(
    ctx: &mut LoweringContext<'_, '_>,
    flag: &str,
    temp: &str,
    span: crate::span::Span,
) -> String {
    let variable = |name: &str| Box::new(Expr::new(ExprKind::Variable(name.to_string()), span));
    let choice = Expr::new(
        ExprKind::Ternary {
            condition: variable(flag),
            then_expr: variable(temp),
            else_expr: Box::new(Expr::new(ExprKind::Null, span)),
        },
        span,
    );
    let value = lower_expr(ctx, &choice);
    let value_type = normalize_value_php_type(ctx.builder.value_php_type(value.value));
    let hold = ctx.declare_synthetic_php_local(value_type.clone());
    ctx.store_local(&hold, value, value_type, Some(span));
    hold
}

/// Lowers `body`, skipping it at run time when the `flag` local is true.
fn unless_flagged(
    ctx: &mut LoweringContext<'_, '_>,
    flag: Option<&str>,
    span: crate::span::Span,
    body: impl FnOnce(&mut LoweringContext<'_, '_>),
) {
    let Some(flag) = flag else {
        body(ctx);
        return;
    };
    let condition = lower_expr(ctx, &Expr::new(ExprKind::Variable(flag.to_string()), span)).value;
    let run = ctx.builder.create_named_block("ref.element.array", vec![]);
    let merge = ctx.builder.create_named_block("ref.element.merge", vec![]);
    ctx.builder.terminate(Terminator::CondBr {
        cond: condition,
        then_target: merge,
        then_args: Vec::new(),
        else_target: run,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(run);
    body(ctx);
    super::merge_temps::branch_to(ctx, merge);
    ctx.builder.position_at_end(merge);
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

/// Lowers a builtin call whose by-reference array argument is a non-local place.
///
/// Returns `None` — leaving the call to the ordinary lowering — unless the callee is a
/// registry builtin with a by-reference regular parameter and at least one such argument is a
/// statically array-typed property, static property, or container element. On a rewrite the
/// place is read into a hidden temporary, the call is re-lowered against that temporary, and
/// the temporary is written back to the place so the caller's storage observes the mutation.
pub(super) fn lower_builtin_ref_place_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &Name,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let canonical = name.as_str();
    let prefer_extension = source_prefers_extension_builtin(canonical);
    if !prefer_extension
        && (ctx.functions.contains_key(canonical) || ctx.extern_functions.contains_key(canonical))
    {
        // User-defined and extern callees own a separate by-reference machine that already
        // rejects non-local arguments with a named diagnostic.
        return None;
    }
    let sig = call_signature(ctx, canonical, prefer_extension)?;
    let mb_variables = canonical.eq_ignore_ascii_case("mb_convert_variables");
    if !sig.ref_params.iter().any(|is_ref| *is_ref) {
        return None;
    }
    if let Some(result) = array_push::lower_live_array_push_place(ctx, name, &sig, args, expr) {
        return Some(result);
    }
    if let Some(result) = live_property::lower_unshift_property_reference(ctx, name, &sig, args, expr) {
        return Some(result);
    }
    if args.iter().any(is_spread_arg) {
        // A spread cannot be split into per-parameter places here; PHP also rejects spreading
        // into a by-reference parameter, and the checker already reports that.
        return None;
    }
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
    if let Some(result) =
        key_sort::lower_key_sort_ref_place_call(ctx, canonical, &sig, args, expr)
    {
        return Some(result);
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
                ref_param_binding(&sig, *index, arg).is_some_and(|(param_index, place)| {
                    // A pointer move takes this path for every element, so that the whole way
                    // to it is separated even where its static type is only `mixed`.
                    is_array_place(ctx, place, &sig.params[param_index].1)
                        || moves_array_pointer(canonical) && is_array_element_place(ctx, place)
                })
            }
        })
        .map(|(index, _)| index)
        .collect();
    if rewrite_indices.is_empty() {
        return None;
    }
    let mut call_args: Vec<Expr> = args.to_vec();
    let mut plans: Vec<RefPlacePlan> = Vec::with_capacity(rewrite_indices.len());
    for index in rewrite_indices {
        let arg = &args[index];
        let place_arg = if mb_variables {
            match &arg.kind {
                ExprKind::NamedArg { value, .. } => value.as_ref(),
                _ => arg,
            }
        } else { ref_param_place(&sig, index, arg)? };
        // A temporary element has no write-back, so it is read as written, which keeps the
        // source order of its call and its index.
        let temporary = moves_array_pointer(canonical)
            && matches!(place_arg.kind, ExprKind::ArrayAccess { .. })
            && is_temporary_element(place_arg);
        let place = if temporary { place_arg.clone() } else { stabilize_place(ctx, place_arg) };
        let mut overloaded = None;
        if temporary {
            // An element of a call's result moves as a copy.
            let flag = ctx.declare_synthetic_php_local(PhpType::Bool);
            let value = lower_expr(ctx, &Expr::new(ExprKind::BoolLiteral(true), place_arg.span));
            ctx.store_local(&flag, value, PhpType::Bool, Some(place_arg.span));
            overloaded = Some(flag);
        } else if moves_array_pointer(canonical) && is_array_element_place(ctx, &place) {
            overloaded = flag_overloaded_element(ctx, &place, place_arg.span);
            unless_flagged(ctx, overloaded.as_deref(), place_arg.span, |ctx| {
                element_guard::guard_moved_element(ctx, canonical, &place, place_arg.span);
                separate_element_holders(ctx, &place, place_arg.span);
            });
        }
        let read = lower_expr(ctx, &place);
        let value_type = normalize_value_php_type(ctx.builder.value_php_type(read.value));
        let temp = ctx.declare_synthetic_php_local(value_type.clone());
        ctx.store_local(&temp, read, value_type.clone(), Some(place_arg.span));
        if let Some(flag) = overloaded.as_deref().filter(|_| !temporary) {
            notice_unwritten_copy(ctx, &place, flag, place_arg.span);
        }
        let overloaded = overloaded.map(|flag| {
            let hold = hold_unwritten_copy(ctx, &flag, &temp, place_arg.span);
            OverloadedCopy { writable: !temporary, flag, hold }
        });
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
            snapshot: None,
            overloaded,
        });
    }
    // Every rewritten argument now names a plain local (directly, or as the value of the named
    // argument it replaced), so the recursive call takes the ordinary by-reference path and
    // this rewrite cannot re-fire.
    debug_assert!(plans.iter().all(|plan| {
        let rewritten = &call_args[plan.index];
        let place = match &rewritten.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => rewritten,
        };
        matches!(place.kind, ExprKind::Variable(_))
    }));
    let result = lower_function_call(ctx, name, &call_args, expr);
    for plan in plans {
        if let Some(OverloadedCopy { writable, flag, hold }) = &plan.overloaded {
            // A pointer move records no snapshot, so the two branches are the whole write-back.
            let write = |ctx: &mut LoweringContext<'_, '_>| {
                let value = Expr::new(ExprKind::Variable(plan.temp.clone()), plan.place.span);
                lower_non_local_assignment_write(ctx, &plan.place, &value, plan.place.span);
            };
            if *writable {
                unless_flagged(ctx, Some(flag), plan.place.span, write);
            }
            release_plan_local(ctx, &plan.temp, &plan.temp_type, expr.span);
            release_plan_local(ctx, hold, &PhpType::Mixed, expr.span);
            continue;
        }
        let writeback = |ctx: &mut LoweringContext<'_, '_>| {
            let value = Expr::new(ExprKind::Variable(plan.temp.clone()), plan.place.span);
            lower_non_local_assignment_write(ctx, &plan.place, &value, plan.place.span);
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
            release_plan_local(ctx, &plan.temp, &plan.temp_type, expr.span);
            release_plan_local(ctx, snapshot, &plan.temp_type, expr.span);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(skip);
            release_plan_local(ctx, &plan.temp, &plan.temp_type, expr.span);
            release_plan_local(ctx, snapshot, &plan.temp_type, expr.span);
            super::merge_temps::branch_to(ctx, merge);
            ctx.builder.position_at_end(merge);
        } else {
            writeback(ctx);
            release_plan_local(ctx, &plan.temp, &plan.temp_type, expr.span);
        }
    }
    Some(result)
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

/// Normalizes an unrestricted declared-array property before `usort()` mutates it.
///
/// Declared `array` storage is a boxed indexed-or-associative value, while the existing user-sort
/// runtime permutes one dense indexed layout. `array_values()` already owns the target-neutral
/// normalization needed by `usort`, whose PHP contract discards keys. The normalized value then
/// follows the ordinary hidden-local mutation and place writeback path.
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
            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::Usort)
        )
    ) {
        return None;
    }
    let (index, original_arg, place_arg) = args
        .iter()
        .enumerate()
        .find_map(|(index, arg)| ref_param_place(sig, index, arg).map(|place| (index, arg, place)))?;
    if !is_candidate_place_shape(place_arg)
        || !static_place_type(ctx, place_arg)?.is_php_array()
    {
        return None;
    }

    let place = stabilize_place(ctx, place_arg);
    let source = lower_expr(ctx, &place);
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

/// Returns only the bound place for consumers that do not need parameter metadata.
fn ref_param_place<'a>(sig: &FunctionSig, index: usize, arg: &'a Expr) -> Option<&'a Expr> {
    ref_param_binding(sig, index, arg).map(|(_, place)| place)
}

/// Returns whether a by-reference argument is a non-local place holding array storage.
///
/// Plain locals are excluded because the existing lowering already writes the separated array
/// back to their frame slot. Scalar places are excluded so builtins that re-type their
/// by-reference argument keep their current lowering and diagnostics.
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
    if !matches!(object.kind, ExprKind::Variable(_) | ExprKind::This) {
        return false;
    }
    matches!(
        static_place_type(ctx, object).map(|ty| ty.codegen_repr()),
        Some(PhpType::Mixed | PhpType::Union(_))
    )
}

/// Returns whether an argument has one of the place shapes this rewrite can read and write.
fn is_candidate_place_shape(arg: &Expr) -> bool {
    matches!(
        arg.kind,
        ExprKind::PropertyAccess { .. }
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
        ExprKind::ArrayAccess { array, .. } => {
            match static_place_type(ctx, array)?.codegen_repr() {
                PhpType::Array(elem_ty) => Some(normalize_value_php_type(*elem_ty)),
                PhpType::AssocArray { value, .. } => Some(normalize_value_php_type(*value)),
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
        // A computed property name is evaluated once, after its receiver, like an index.
        ExprKind::DynamicPropertyAccess { object, property } => {
            let receiver = Expr::new(
                ExprKind::PropertyAccess { object: object.clone(), property: String::new() },
                place.span,
            );
            let receiver = stabilize_place(ctx, &receiver);
            let ExprKind::PropertyAccess { object, .. } = receiver.kind else {
                return place.clone();
            };
            let property = stabilize_index(ctx, property);
            Expr::new(
                ExprKind::DynamicPropertyAccess { object, property: Box::new(property) },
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
