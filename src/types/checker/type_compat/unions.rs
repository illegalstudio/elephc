//! Purpose:
//! Checks type compatibility for unions cases.
//! Supports the central assignability predicate used by declarations, calls, returns, and assignments.
//!
//! Called from:
//! - `crate::types::checker::type_compat`
//!
//! Key details:
//! - Rules here define accepted programs, so PHP covariance, inheritance, and extension-specific constraints must stay explicit.

use crate::types::PhpType;

use super::super::Checker;

/// Flattens nested unions, drops duplicates, lets `Mixed` absorb everything, and applies
/// PHP's `bool`/`false` subtype rule — `bool` already contains the literal `false`, so the
/// two never coexist as separate members.
///
/// Free-standing because the inferred-return fold in
/// `checker::functions::returns::wider_type` is an associated function with no `self` and
/// must build its unions through the SAME normalizer. Hand-rolled member pushing there
/// produced `false|string|bool`, whose redundant `False` made two structurally equal types
/// compare unequal — and `PhpType`/`FunctionSig` equality is what callable-return metadata
/// is keyed on.
pub(crate) fn normalize_union_members(members: Vec<PhpType>) -> PhpType {
    let mut flat = Vec::new();
    for member in members {
        match member {
            PhpType::Union(inner) => flat.extend(inner),
            PhpType::Mixed => return PhpType::Mixed,
            other => flat.push(other),
        }
    }

    let mut deduped: Vec<PhpType> = Vec::new();
    for member in flat {
        // `bool` already contains the literal `false` subtype. Keep `False` only when the
        // declaration is specifically false-only (for example `int|false`).
        if member == PhpType::False && deduped.iter().any(|existing| existing == &PhpType::Bool) {
            continue;
        }
        if member == PhpType::Bool {
            deduped.retain(|existing| existing != &PhpType::False);
        }
        if !deduped.iter().any(|existing| existing == &member) {
            deduped.push(member);
        }
    }

    if deduped.len() == 1 {
        deduped.pop().expect("union member exists")
    } else {
        PhpType::Union(deduped)
    }
}

impl Checker {
    /// Flattens nested unions, removes duplicates and `PhpType::Mixed` (which absorbs all),
    /// and returns a single `PhpType` or a `PhpType::Union` with deduped members.
    pub(crate) fn normalize_union_type(&self, members: Vec<PhpType>) -> PhpType {
        normalize_union_members(members)
    }

    /// Returns true if `expected` type can accept a value of `actual` type (i.e., the
    /// assignment `expected = actual` is valid). Checks identity, Mixed, unions, arrays,
    /// associative arrays, object class/interface compatibility, `iterable`, pointers,
    /// and resources.
    pub(crate) fn type_accepts(&self, expected: &PhpType, actual: &PhpType) -> bool {
        if expected == actual {
            return true;
        }
        // `int|callable` and other unions with a coercible scalar keep the descriptor-typed
        // callable member, exactly as `Checker::types_compatible` judges them.
        if let PhpType::Union(members) = expected {
            if PhpType::callable_union_needs_descriptor(members) {
                let members = members
                    .iter()
                    .map(|member| match member {
                        PhpType::DeclaredCallable => PhpType::Callable,
                        other => other.clone(),
                    })
                    .collect();
                return self.type_accepts(&PhpType::Union(members), actual);
            }
        }
        // A declared `callable` keeps any value PHP could call, and a descriptor-typed slot
        // takes one by materializing its descriptor (see `Checker::types_compatible`).
        if matches!(expected, PhpType::DeclaredCallable | PhpType::Callable)
            && (actual.is_callable_like() || *expected == PhpType::DeclaredCallable)
            && Self::types_compatible(expected, actual)
        {
            return true;
        }
        // The arithmetic union is decided by the arms below, not here: this per-member rule asks
        // whether `int` accepts `float`, which is false, so it would refuse `int|float` at every
        // position — including the `int` parameters the preludes pass a loop counter to.
        if let PhpType::Union(members) = actual {
            if !actual.is_int_float_union() {
                // A factory-style `Object|false` actual reaches an object-only parameter after
                // an unchecked failure sentinel. PHP accepts the object branch and throws on
                // `false`, so only the object members must satisfy the expected type.
                if matches!(expected, PhpType::Object(_))
                    && members.iter().all(|member| matches!(
                        member,
                        PhpType::Object(_) | PhpType::False | PhpType::Void
                    ))
                {
                    return members
                        .iter()
                        .filter(|member| matches!(member, PhpType::Object(_)))
                        .all(|member| self.type_accepts(expected, member));
                }
                // Inside a WIDER union the arithmetic pair is still judged as the unit it is:
                // `$last ? null : -$i` is `int|float|null`, and splitting it asked whether `int`
                // accepts `float`, so `?int $d` refused what it takes as `int|float` alone and as
                // `null` alone. Every other member keeps the ordinary per-member rule, which is
                // what still catches an unchecked `X|false` sentinel.
                if members.contains(&PhpType::Int) && members.contains(&PhpType::Float) {
                    let arithmetic = PhpType::Union(vec![PhpType::Int, PhpType::Float]);
                    return self.type_accepts(expected, &arithmetic)
                        && members
                            .iter()
                            .filter(|member| !matches!(member, PhpType::Int | PhpType::Float))
                            .all(|member| self.type_accepts(expected, member));
                }
                return members.iter().all(|member| self.type_accepts(expected, member));
            }
        }
        match expected {
            PhpType::Mixed => true,
            PhpType::Bool if matches!(actual, PhpType::False) => true,
            // PHP coercive mode: scalars accept Mixed with runtime narrowing. `False`
            // belongs here alongside `Bool` — it is the same runtime representation, and
            // leaving it out would make a `T|false` contract stricter than the `T|bool`
            // one it replaces, rejecting bodies that both accepted before.
            PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str
                if matches!(actual, PhpType::Mixed) =>
            {
                true
            }

            // The arithmetic union belongs with `Mixed` at a scalar position, and leaving it out
            // was inconsistent: `mixed` is the widest type there is, so refusing `int|float`
            // while accepting `mixed` made the NARROWER type the stricter one. It surfaced the
            // moment `$i++` started reporting `int|float`: every prelude that passes a loop
            // counter to an `int` parameter stopped compiling.
            //
            // Only THIS union, not unions in general. `string|false` at a `string` parameter
            // must keep being refused — that diagnostic is how an unchecked `false` sentinel
            // gets caught, and it is worth more than the symmetry.
            PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str
                if actual.is_int_float_union() =>
            {
                true
            }
            // An expected UNION containing a number accepts the arithmetic union whole. The
            // per-member recursion below cannot: it asks whether `int` accepts `float`, which is
            // false, so `?int $x` refused a counter that a bare `int $x` took. `mixed` was
            // accepted at all of these positions, so this is the same "narrower type is the
            // stricter one" hole, one level up.
            PhpType::Union(members)
                if actual.is_int_float_union()
                    && members
                        .iter()
                        .any(|member| matches!(member, PhpType::Int | PhpType::Float)) =>
            {
                true
            }
            PhpType::Union(members) => match actual {
                PhpType::Union(actual_members) => actual_members.iter().all(|actual_member| {
                    members
                        .iter()
                        .any(|expected_member| self.type_accepts(expected_member, actual_member))
                }),
                _ => members
                    .iter()
                    .any(|member| self.type_accepts(member, actual)),
            },

            PhpType::Array(expected_elem) => match actual {
                PhpType::Array(actual_elem) if matches!(actual_elem.as_ref(), PhpType::Never) => {
                    true
                }
                PhpType::Array(actual_elem) => {
                    self.type_accepts(expected_elem.as_ref(), actual_elem.as_ref())
                }
                PhpType::AssocArray { .. } => matches!(expected_elem.as_ref(), PhpType::Mixed),
                _ => false,
            },
            PhpType::AssocArray {
                key: expected_key,
                value: expected_value,
            } => match actual {
                PhpType::AssocArray {
                    key: actual_key,
                    value: actual_value,
                } => {
                    self.type_accepts(expected_key.as_ref(), actual_key.as_ref())
                        && self.type_accepts(expected_value.as_ref(), actual_value.as_ref())
                }
                // The empty literal `[]` is `Array(Never)` and carries no keys and no element
                // storage, so it satisfies EVERY declared container form — including a
                // string-keyed one, which the `Mixed | Int` case below cannot reach. Mirrors
                // the same shortcut the indexed arm takes.
                PhpType::Array(actual_elem) if matches!(actual_elem.as_ref(), PhpType::Never) => {
                    true
                }
                PhpType::Array(actual_elem)
                    if matches!(expected_key.as_ref(), PhpType::Mixed | PhpType::Int)
                        && self.type_accepts(expected_value.as_ref(), actual_elem.as_ref()) =>
                {
                    true
                }
                _ => false,
            },
            PhpType::Object(expected_name) => match actual {
                PhpType::Object(actual_name) => {
                    expected_name.is_empty()
                        || expected_name == actual_name
                        || self.is_subclass_of(actual_name, expected_name)
                        || self.class_implements_interface(actual_name, expected_name)
                        || self.interface_extends_interface(actual_name, expected_name)
                        // Two instantiations of one template are unrelated classes, so every
                        // disjunct above has already said no. A variance marker is the only
                        // thing that can relate them, and it relates them here rather than
                        // through an inheritance edge — see `generic_variance`.
                        || self.variance_permits(expected_name, actual_name)
                }
                // Factory returns such as `simplexml_load_string(): SimpleXMLElement|false`
                // reach object-only parameters after an unchecked failure sentinel. PHP's
                // runtime parameter check accepts the object branch and throws on `false`, so
                // the static check accepts the object members here; scalar `T|false` unions
                // stay refused because their unchecked sentinel is a real static bug.
                PhpType::Union(members)
                    if members.iter().all(|member| matches!(
                        member,
                        PhpType::Object(_) | PhpType::False | PhpType::Void
                    )) =>
                {
                    members
                        .iter()
                        .filter(|member| matches!(member, PhpType::Object(_)))
                        .all(|member| self.type_accepts(expected, member))
                }
                _ => false,
            },
            PhpType::Iterable => match actual {
                PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => true,
                PhpType::Object(actual_name) => self.object_type_implements_iterable(actual_name),
                _ => false,
            },
            PhpType::Pointer(_) => Self::pointer_types_compatible(expected, actual),
            PhpType::Resource(_) => PhpType::resource_types_compatible(expected, actual),
            _ => false,
        }
    }

    /// Returns true if `ty` is a `PhpType::Union` that contains `PhpType::Void`.
    pub(crate) fn union_contains_void(ty: &PhpType) -> bool {
        matches!(ty, PhpType::Union(members) if members.iter().any(|member| *member == PhpType::Void))
    }

    /// Removes `PhpType::Void` from a union type, re-normalizing the result.
    /// If all members are removed, returns `PhpType::Never`. If only one member remains,
    /// returns it directly without wrapping in a union.
    pub(crate) fn strip_void_from_union(&self, ty: &PhpType) -> PhpType {
        match ty {
            PhpType::Union(members) => {
                let filtered: Vec<PhpType> = members
                    .iter()
                    .filter(|member| **member != PhpType::Void)
                    .cloned()
                    .collect();
                self.normalize_union_type(filtered)
            }
            other => other.clone(),
        }
    }

    /// Returns true if `ty` is `Int`, `Bool`, `Void`, `Str`, or a union of only those types.
    /// These types support fast integer-dispatch in `Mixed` value handling.
    pub(crate) fn type_supports_mixed_int_dispatch(&self, ty: &PhpType) -> bool {
        let _ = self;
        match ty {
            PhpType::Int | PhpType::Bool | PhpType::False | PhpType::Void | PhpType::Str => true,
            PhpType::Union(members) => members
                .iter()
                .all(|member| self.type_supports_mixed_int_dispatch(member)),
            _ => false,
        }
    }

    /// Returns true if `ty` is a union type where every member supports mixed-int dispatch.
    pub(crate) fn is_union_with_mixed_int_dispatch(&self, ty: &PhpType) -> bool {
        matches!(ty, PhpType::Union(_)) && self.type_supports_mixed_int_dispatch(ty)
    }

    /// Returns true if every member of `ty` can take part in a numeric comparison once boxed.
    ///
    /// Runtime ordering inspects each boxed tag, preserving float payloads and PHP's boolean
    /// truthiness rules. Integer-only dispatch remains intentionally narrower.
    fn type_supports_mixed_numeric_dispatch(&self, ty: &PhpType) -> bool {
        match ty {
            PhpType::Float => true,
            PhpType::Union(members) => members
                .iter()
                .all(|member| self.type_supports_mixed_numeric_dispatch(member)),
            other => self.type_supports_mixed_int_dispatch(other),
        }
    }

    /// Returns true if `ty` is a union whose every member can take part in a numeric comparison.
    pub(crate) fn is_union_with_mixed_numeric_dispatch(&self, ty: &PhpType) -> bool {
        matches!(ty, PhpType::Union(_)) && self.type_supports_mixed_numeric_dispatch(ty)
    }

    /// Returns whether every runtime value of `actual` is representable in `expected`
    /// WITHOUT a runtime narrowing.
    ///
    /// This is the containment question an inferred local's assignment merge asks, as
    /// opposed to the assignability question `type_accepts` answers. The two differ exactly
    /// on PHP's coercive acceptances: a declared `int` parameter accepts a `mixed` argument
    /// because the runtime narrows it at that declared boundary, but an inferred local has
    /// no boundary — a `mixed` value assigned to it (int arithmetic carries the
    /// overflow-to-float promotion) really is the local's content from then on. Answering
    /// the merge with `type_accepts` kept such locals narrow, which re-truncated promoted
    /// floats at every typed read.
    ///
    /// Delegating the non-Mixed cases to `type_accepts` knowingly keeps its structural
    /// array arms, so an `array<int>` still "contains" an `array<mixed>` — the element-level
    /// instance of the same lie. That family has its own storage-contract machinery
    /// (`loop_carried_storage_types`) and is left for a separate audit.
    pub(in crate::types::checker) fn type_contains_values(&self, expected: &PhpType, actual: &PhpType) -> bool {
        match actual {
            PhpType::Mixed => matches!(expected, PhpType::Mixed),
            PhpType::Union(members) => members
                .iter()
                .all(|member| self.type_contains_values(expected, member)),
            _ => self.type_accepts(expected, actual),
        }
    }

    /// The type a slot holds after being assigned `new_ty` while holding
    /// `existing` — the widening that a second write to one variable forces.
    pub(crate) fn merged_assignment_type(
        &self,
        existing: &PhpType,
        new_ty: &PhpType,
    ) -> Option<PhpType> {
        if self.type_contains_values(existing, new_ty) {
            return Some(existing.clone());
        }
        // A Mixed side that reaches here failed containment, so the merge widens: the
        // variable's content can no longer be represented by the narrower side.
        if matches!(existing, PhpType::Mixed) || matches!(new_ty, PhpType::Mixed) {
            return Some(PhpType::Mixed);
        }
        // The arithmetic union merges with either number it is made of. It is what an
        // incremented integer local carries, and the checker walks a body more than once: the
        // first walk sees `$t = $i++` as `int` and the second as `int|float`, so refusing the
        // merge made a re-walk a hard `cannot reassign` on code that had not changed.
        if (existing.is_int_float_union()
            && matches!(new_ty, PhpType::Int | PhpType::Float))
            || (new_ty.is_int_float_union()
                && matches!(existing, PhpType::Int | PhpType::Float))
        {
            return Some(PhpType::Union(vec![PhpType::Int, PhpType::Float]));
        }
        if matches!(existing, PhpType::Union(_)) {
            // Two SCALAR-ONLY boxed unions merge into the union of their members: both sides
            // are stored as the same `Heap(Mixed)` cell, so the reassignment does not change
            // the representation, and PHP accepts it. Refusing it turned a loop reassignment
            // such as `$r = curl_exec(...)` (`string|bool`) then
            // `$r = curl_multi_getcontent(...)` (`string|null`) into a hard `cannot
            // reassign`, because a retype inside a loop body is not kill-eligible.
            //
            // The members must all be scalars. A declared `array` parameter is itself a
            // union (`array<mixed>|array<mixed,mixed>`), and merging it with `array|false`
            // would dissolve the declared contract the checker is there to enforce; a
            // `TaggedScalar` `int|null` keeps its dedicated storage and the retype path.
            if let (PhpType::Union(existing_members), PhpType::Union(new_members)) =
                (existing, new_ty)
            {
                let scalar_only = |members: &[PhpType]| {
                    members.iter().all(|member| {
                        matches!(
                            member.codegen_repr(),
                            PhpType::Int
                                | PhpType::Float
                                | PhpType::Str
                                | PhpType::Bool
                                | PhpType::Void
                                | PhpType::Never
                        )
                    })
                };
                if existing.codegen_repr() == PhpType::Mixed
                    && new_ty.codegen_repr() == PhpType::Mixed
                    && scalar_only(existing_members)
                    && scalar_only(new_members)
                {
                    let mut members = existing_members.clone();
                    for member in new_members {
                        if !members.contains(member) {
                            members.push(member.clone());
                        }
                    }
                    return Some(PhpType::Union(members));
                }
            }
            return None;
        }
        if existing == new_ty {
            return Some(existing.clone());
        }
        if matches!(existing, PhpType::Array(inner) if matches!(inner.as_ref(), PhpType::Never))
            && matches!(new_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
        {
            return Some(new_ty.clone());
        }
        if matches!(new_ty, PhpType::Array(inner) if matches!(inner.as_ref(), PhpType::Never))
            && matches!(existing, PhpType::Array(_) | PhpType::AssocArray { .. })
        {
            return Some(existing.clone());
        }
        // Two indexed arrays whose ELEMENTS disagree widen to `array<mixed>`, for the same
        // reason the heterogeneous scalar pair below does: keeping either side lies.
        //
        // Reached only where the slot cannot be re-bound — a by-reference parameter, whose
        // storage belongs to the caller. `function refill(array &$x) { $x = ["new"]; }` called
        // with `[1, 2]` was refused outright, though php just writes the new array through the
        // reference. A plain local never gets here: `$x = [1,2]; $x = ["a"];` abandons the slot
        // and binds a fresh one, which is why only the by-ref shape diverged.
        //
        // `array<mixed>` is a shape the BACKEND really has, not a word the checker invented to
        // get past a refusal: `[1, "s", 2.5, true, null]`, `$b = [1]; $b[] = "s";` and a by-ref
        // callee appending a string to an int array all already run identical to php. The
        // element merge is asked first so a mergeable pair (`Never`, `Mixed`, a common object
        // base) keeps the sharper answer.
        if let (PhpType::Array(left), PhpType::Array(right)) = (existing, new_ty) {
            return Some(PhpType::Array(Box::new(
                self.merge_array_element_type(left, right)
                    .unwrap_or(PhpType::Mixed),
            )));
        }
        if *new_ty == PhpType::Void {
            return Some(existing.clone());
        }
        if *existing == PhpType::Void {
            return Some(new_ty.clone());
        }
        if matches!((existing, new_ty), (PhpType::False, PhpType::Bool)) {
            // `false` is a bool value: Bool holds everything both sides can produce.
            return Some(PhpType::Bool);
        }
        if matches!(existing, PhpType::Int | PhpType::Bool | PhpType::False | PhpType::Float)
            && matches!(new_ty, PhpType::Int | PhpType::Bool | PhpType::False | PhpType::Float)
        {
            // Heterogeneous scalar pairs widen: keeping `existing` made the merge lie in
            // BOTH directions — `$x = 1; $x = 1.5;` kept Int and the inferred-int return
            // re-truncated the float, while `$x = 1.5; $x = 2;` kept Float and the
            // inferred-float return converted the int back up. Homogeneous pairs never
            // reach here (the containment shortcut returns them), so this arm's old
            // `existing` answer only ever served the lying cases.
            return Some(PhpType::Mixed);
        }
        if Self::pointer_types_compatible(existing, new_ty) {
            return Some(match (existing, new_ty) {
                (PhpType::Pointer(Some(left)), PhpType::Pointer(Some(right))) if left == right => {
                    PhpType::Pointer(Some(left.clone()))
                }
                (PhpType::Pointer(None), PhpType::Pointer(Some(tag)))
                | (PhpType::Pointer(Some(tag)), PhpType::Pointer(None)) => {
                    PhpType::Pointer(Some(tag.clone()))
                }
                _ => PhpType::Pointer(None),
            });
        }
        if PhpType::resource_types_compatible(existing, new_ty) {
            return Some(match (existing, new_ty) {
                (PhpType::Resource(Some(left)), PhpType::Resource(Some(right)))
                    if left == right =>
                {
                    PhpType::Resource(Some(left.clone()))
                }
                (PhpType::Resource(None), PhpType::Resource(Some(kind)))
                | (PhpType::Resource(Some(kind)), PhpType::Resource(None)) => {
                    PhpType::Resource(Some(kind.clone()))
                }
                _ => PhpType::Resource(None),
            });
        }
        None
    }

    /// Computes the merged array element type when writing a value of `new_ty` into an
    /// array that already has `existing` element type. Returns `Some(merged)` for compatible
    /// types (same, `Never`, `Mixed`, or compatible objects), or `None` otherwise.
    pub(crate) fn merge_array_element_type(
        &self,
        existing: &PhpType,
        new_ty: &PhpType,
    ) -> Option<PhpType> {
        if existing == new_ty {
            return Some(existing.clone());
        }
        if matches!(existing, PhpType::Never) {
            return Some(new_ty.clone());
        }
        if matches!(new_ty, PhpType::Never) {
            return Some(existing.clone());
        }
        if matches!(existing, PhpType::Mixed) || matches!(new_ty, PhpType::Mixed) {
            return Some(PhpType::Mixed);
        }

        match (existing, new_ty) {
            (PhpType::Object(left), PhpType::Object(right)) => self.common_object_type(left, right),
            // Pointers and `null` share the pointer word (`?ptr<T>` elements).
            _ => crate::types::merge_pointer_elements(existing, new_ty),
        }
    }

    /// Returns true if `ty` is `PhpType::Array(Box::new(PhpType::Mixed))`, i.e., an
    /// untyped `array` hint without element type specialization.
    pub(crate) fn is_generic_array_hint(ty: &PhpType) -> bool {
        matches!(ty, PhpType::Array(inner) if matches!(inner.as_ref(), PhpType::Mixed))
    }

    /// Whether a method's stored parameter may be sharpened to a call site's array shape.
    ///
    /// Only an unparameterized hint can be. A WRITTEN `array<mixed>` resolves to the same
    /// `Array(Mixed)` but is a contract: sharpening the method's stored signature to the first
    /// call's `array<int>` made every later call check against it, and `$k->g($strings)` was
    /// refused with `expects array<int>, got array<string>`.
    pub(crate) fn sharpens_to_call_site_array(sig: &crate::types::FunctionSig, index: usize) -> bool {
        Self::is_generic_array_hint(&sig.params[index].1)
            && !matches!(
                sig.param_type_exprs.get(index),
                Some(Some(
                    crate::parser::ast::TypeExpr::Array(_)
                        | crate::parser::ast::TypeExpr::AssocArray { .. }
                ))
            )
    }

    /// Whether parameter `index` is passed by reference and carries a WRITTEN array type
    /// (`array<T>` or `array<K, V>`).
    ///
    /// Such a parameter is a storage contract in both directions: the callee reads and writes
    /// the caller's variable with exactly that layout. Call-site specialization must leave it
    /// alone. Sharpening `array<mixed> &$a` to the first caller's `array<int>` compiled a callee
    /// that widened the caller's list behind its back, and joining `array<int, int> &$m` with a
    /// list argument widened the parameter to `mixed`, which then refused the very call that
    /// caused it. By-value parameters keep the join: it is what protects a body compiled for
    /// raw slots from a later boxed argument.
    pub(crate) fn is_written_reference_array_param(
        ref_params: &[bool],
        param_type_exprs: &[Option<crate::parser::ast::TypeExpr>],
        index: usize,
    ) -> bool {
        crate::types::is_written_reference_array_param(ref_params, param_type_exprs, index)
    }

    /// If `declared_ty` is a generic array hint and `actual_ty` is a concrete array or
    /// assoc-array, returns `actual_ty` (specialization). Otherwise returns `declared_ty`.
    /// Used to sharpen untyped `array` parameters when the actual argument type is known.
    pub(crate) fn specialize_generic_array_hint(
        declared_ty: &PhpType,
        actual_ty: &PhpType,
    ) -> PhpType {
        if Self::is_generic_array_hint(declared_ty)
            && matches!(actual_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
        {
            actual_ty.clone()
        } else {
            declared_ty.clone()
        }
    }

    /// Specializes a bare PHP `array` parameter without pinning object elements to one class.
    ///
    /// PHP does not expose array element generics, so a concrete object element inferred from
    /// one call site is not a valid contract for later calls. Indexed object arrays therefore
    /// stay `Array(Mixed)`, while associative arrays retain their key/storage shape but erase an
    /// object value to `Mixed`. Scalar element types remain specialized for existing inference.
    pub(crate) fn specialize_generic_array_param_hint(
        declared_ty: &PhpType,
        actual_ty: &PhpType,
    ) -> PhpType {
        if !Self::is_generic_array_hint(declared_ty) {
            return declared_ty.clone();
        }
        if let PhpType::Union(members) = actual_ty {
            if members.iter().all(|member| matches!(member, PhpType::Array(_) | PhpType::AssocArray { .. })) {
                return actual_ty.clone();
            }
        }
        match actual_ty {
            PhpType::Array(element)
                if matches!(element.as_ref(), PhpType::Object(_))
                    || matches!(element.as_ref(), PhpType::Union(members) if members
                        .iter()
                        .any(|member| matches!(member, PhpType::Object(_)))) =>
            {
                PhpType::Array(Box::new(PhpType::Mixed))
            }
            PhpType::AssocArray { key, value }
                if matches!(value.as_ref(), PhpType::Object(_))
                    || matches!(value.as_ref(), PhpType::Union(members) if members
                        .iter()
                        .any(|member| matches!(member, PhpType::Object(_)))) =>
            {
                PhpType::AssocArray {
                    key: key.clone(),
                    value: Box::new(PhpType::Mixed),
                }
            }
            PhpType::Array(_) | PhpType::AssocArray { .. } => actual_ty.clone(),
            _ => declared_ty.clone(),
        }
    }
}
