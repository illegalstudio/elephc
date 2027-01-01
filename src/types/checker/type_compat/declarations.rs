//! Purpose:
//! Checks type compatibility for declarations cases.
//! Supports the central assignability predicate used by declarations, calls, returns, and assignments.
//!
//! Called from:
//! - `crate::types::checker::type_compat`
//!
//! Key details:
//! - Rules here define accepted programs, so PHP covariance, inheritance, and extension-specific constraints must stay explicit.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, TypeExpr};
use crate::types::{callable_wrapper_sig, ClassInfo, FunctionSig, PhpType, TypeEnv};

use super::super::inference::syntactic::infer_expr_type_syntactic;
use super::super::{Checker, FnDecl};

impl Checker {
    /// Applies the callable-wrapper transformation to `sig`, producing a new `FunctionSig`
    /// with an additional `$wrapper` closure parameter prepended. This allows first-class
    /// callable syntax on user-defined functions to be dispatched through the runtime's
    /// closure-invocation mechanism.
    pub(crate) fn callable_wrapper_sig(sig: &FunctionSig) -> FunctionSig {
        callable_wrapper_sig(sig)
    }

    /// Resolves a parameter type hint from a `TypeExpr` to a `PhpType`, validating that
    /// the type is valid for a parameter context. Rejects `void` and types containing `never`.
    /// Builds the signature a declared `callable(A): B` promises, for typing its INVOCATION.
    ///
    /// A bare `callable` answers `None` and nothing changes: it carries no types, which is the
    /// whole reason the declared form exists. Resolution of the halves goes through the ordinary
    /// type path, so a signature naming a class resolves that class like any other mention.
    pub(crate) fn declared_callable_signature(
        &self,
        type_expr: &TypeExpr,
        span: crate::span::Span,
    ) -> Option<crate::types::FunctionSig> {
        let TypeExpr::CallableSig { params, ret } = type_expr else {
            return None;
        };
        let mut resolved = Vec::with_capacity(params.len());
        for (index, param) in params.iter().enumerate() {
            resolved.push((format!("arg{}", index), self.resolve_type_expr(param, span).ok()?));
        }
        let return_type = self.resolve_type_expr(ret, span).ok()?;
        Some(crate::types::FunctionSig {
            param_type_exprs: params.iter().map(|p| Some(p.clone())).collect(),
            param_attributes: vec![Vec::new(); resolved.len()],
            defaults: vec![None; resolved.len()],
            ref_params: vec![false; resolved.len()],
            declared_params: vec![true; resolved.len()],
            params: resolved,
            return_type,
            declared_return: true,
            by_ref_return: false,
            variadic: None,
            deprecation: None,
            // A declared callable type says nothing about how the callee produces its value.
            is_generator: false,
        })
    }

    /// Resolves a declared parameter type and rejects void or nested never types with contextual diagnostics.
    pub(crate) fn resolve_declared_param_type_hint(
        &self,
        type_expr: &TypeExpr,
        span: crate::span::Span,
        context: &str,
    ) -> Result<PhpType, CompileError> {
        let ty = self.resolve_type_expr(type_expr, span)?;
        let null_only = matches!(type_expr, TypeExpr::Named(name)
            if name.as_str().eq_ignore_ascii_case("null"));
        match ty {
            PhpType::Void if !null_only => Err(CompileError::new(
                span,
                &format!("{} cannot use type void", context),
            )),
            _ if Self::type_contains_never(&ty) => Err(CompileError::new(
                span,
                &format!("{} cannot use type never", context),
            )),
            _ => Ok(ty),
        }
    }

    /// Resolves the declared hint of one parameter to the storage its frame slot uses.
    ///
    /// A compiler-synthesized parameter carries a dummy span, where bare `array` resolves to
    /// the concrete `Array(Mixed)` internal ABI. That layout is the callee's only when it owns
    /// the container: a by-reference parameter writes through the caller's cell, which may hold
    /// packed or associative storage on different paths, so it keeps the `php_array()` contract
    /// exactly like a user-written `array &$x` hint at a real source span.
    pub(crate) fn resolve_declared_param_storage_hint(
        &self,
        type_expr: &TypeExpr,
        span: crate::span::Span,
        context: &str,
        by_ref: bool,
    ) -> Result<PhpType, CompileError> {
        let ty = self.resolve_declared_param_type_hint(type_expr, span, context)?;
        let bare_array = matches!(type_expr, TypeExpr::Named(name)
            if name.as_str().eq_ignore_ascii_case("array"));
        Ok(if by_ref && bare_array { PhpType::php_array() } else { ty })
    }

    /// Resolves a return type hint from a `TypeExpr` to a `PhpType`. Unlike parameter hints,
    /// `never` is allowed here as a standalone return type but not nested inside other types.
    pub(crate) fn resolve_declared_return_type_hint(
        &self,
        type_expr: &TypeExpr,
        span: crate::span::Span,
        _context: &str,
    ) -> Result<PhpType, CompileError> {
        if !matches!(type_expr, TypeExpr::Never) && Self::type_expr_contains_never(type_expr) {
            return Err(CompileError::new(
                span,
                "never can only be used as a standalone return type",
            ));
        }
        if type_expr.contains_late_static() {
            if let Some(current_class) = self.current_class.as_deref() {
                let parent = self
                    .classes
                    .get(current_class)
                    .and_then(|class_info| class_info.parent.as_deref());
                let resolved =
                    type_expr.substitute_relative_class_types(current_class, parent);
                return self.resolve_type_expr(&resolved, span);
            }
        }
        self.resolve_type_expr(type_expr, span)
    }

    /// Resolves a method return contract to its declaring type for schema and ABI metadata.
    ///
    /// The parsed `static` marker remains on the method declaration for call-site refinement;
    /// this nominal type is the concrete declaring class or interface used for compatibility.
    pub(crate) fn resolve_method_return_type_hint(
        &self,
        type_expr: &TypeExpr,
        declaring_type: &str,
        span: crate::span::Span,
        context: &str,
    ) -> Result<PhpType, CompileError> {
        let nominal = type_expr.substitute_relative_class_types(declaring_type, None);
        self.resolve_declared_return_type_hint(&nominal, span, context)
    }

    /// Resolves preserved late-static return syntax against a concrete call-site receiver.
    pub(crate) fn resolve_late_static_return_type_hint(
        &self,
        type_expr: &TypeExpr,
        receiver_type: &str,
        span: crate::span::Span,
    ) -> Result<PhpType, CompileError> {
        let parent = self
            .classes
            .get(receiver_type)
            .and_then(|class_info| class_info.parent.as_deref());
        let bound = type_expr.substitute_relative_class_types(receiver_type, parent);
        self.resolve_declared_return_type_hint(&bound, span, "Late-static method return")
    }

    /// Resolves a local variable type hint from a `TypeExpr` to a `PhpType`, rejecting
    /// types containing `never`.
    pub(crate) fn resolve_declared_local_type_hint(
        &self,
        type_expr: &TypeExpr,
        span: crate::span::Span,
        context: &str,
    ) -> Result<PhpType, CompileError> {
        let ty = self.resolve_type_expr(type_expr, span)?;
        if Self::type_contains_never(&ty) {
            return Err(CompileError::new(
                span,
                &format!("{} cannot use type never", context),
            ));
        }
        Ok(ty)
    }

    /// Resolves a property type hint from a `TypeExpr` to a `PhpType`, rejecting
    /// `void`, `never`, and the `callable` pseudo-type while allowing the `Closure` class.
    pub(crate) fn resolve_declared_property_type_hint(
        &self,
        type_expr: &TypeExpr,
        span: crate::span::Span,
        context: &str,
    ) -> Result<PhpType, CompileError> {
        let ty = if matches!(type_expr, TypeExpr::Named(name) if name.as_str().eq_ignore_ascii_case("array")) {
            PhpType::php_array()
        } else {
            self.resolve_type_expr(type_expr, span)?
        };
        let null_only = matches!(type_expr, TypeExpr::Named(name) if name.as_str().eq_ignore_ascii_case("null"));
        if matches!(ty, PhpType::Void) && !null_only {
            return Err(CompileError::new(
                span,
                &format!("{} cannot use type void", context),
            ));
        }
        if Self::type_contains_never(&ty) {
            return Err(CompileError::new(
                span,
                &format!("{} cannot use type never", context),
            ));
        }
        if Self::type_expr_contains_callable_pseudo_type(type_expr) {
            return Err(CompileError::new(
                span,
                &format!("{} cannot use type callable", context),
            ));
        }
        Ok(ty)
    }

    /// Returns true if `type_expr` contains PHP's forbidden property pseudo-type `callable`.
    /// The `Closure` class resolves to the same internal callable representation but remains a
    /// valid property declaration, including inside nullable and union types.
    fn type_expr_contains_callable_pseudo_type(type_expr: &TypeExpr) -> bool {
        match type_expr {
            TypeExpr::Named(name) => name.as_str().eq_ignore_ascii_case("callable"),
            TypeExpr::Array(inner) | TypeExpr::Nullable(inner) | TypeExpr::Buffer(inner) => {
                Self::type_expr_contains_callable_pseudo_type(inner)
            }
            TypeExpr::Union(members) | TypeExpr::Intersection(members) => members
                .iter()
                .any(Self::type_expr_contains_callable_pseudo_type),
            _ => false,
        }
    }

    /// Returns true if `ty` is or contains a `PhpType::Never` anywhere in its structure.
    fn type_contains_never(ty: &PhpType) -> bool {
        match ty {
            PhpType::Never => true,
            PhpType::Union(members) => members.iter().any(Self::type_contains_never),
            PhpType::Array(inner) | PhpType::Buffer(inner) => Self::type_contains_never(inner),
            PhpType::AssocArray { key, value } => {
                Self::type_contains_never(key) || Self::type_contains_never(value)
            }
            _ => false,
        }
    }

    /// Returns true if `type_expr` is or contains a `TypeExpr::Never` anywhere in its structure.
    fn type_expr_contains_never(type_expr: &TypeExpr) -> bool {
        match type_expr {
            TypeExpr::Never => true,
            TypeExpr::Array(inner) | TypeExpr::Nullable(inner) | TypeExpr::Buffer(inner) => {
                Self::type_expr_contains_never(inner)
            }
            TypeExpr::Union(members) => members.iter().any(Self::type_expr_contains_never),
            _ => false,
        }
    }

    /// Validates that the caller's variable is suitable storage for a declared
    /// by-reference parameter, which writes its result back through that variable.
    ///
    /// Two rules, both about the WRITE-BACK rather than the incoming value:
    ///
    /// 1. A parameter whose declared type needs boxed or nullable storage cannot write
    ///    every value it accepts into a concrete non-boxed slot. Local array slots that EIR
    ///    can widen, and the reference shapes it can promote, are accepted before that rule.
    /// 2. A parameter whose declared type does NOT accept null cannot be handed a variable
    ///    that holds null, because the slot's representation is the declared scalar's and
    ///    nothing coerces it on the way in. php-src agrees and throws
    ///    `TypeError: f(): Argument #N ($x) must be of type int, null given` for exactly
    ///    this shape (measured on 8.5.10).
    ///
    /// Rule 2 exists because `types_compatible` deliberately accepts `null` for `int`,
    /// `float` and `bool` — correct for a BY-VALUE parameter, which PHP coerces — and that
    /// acceptance was short-circuiting every later by-reference check. The argument was then
    /// admitted with the caller's local still typed `Void`, the callee wrote an int through
    /// the reference, and the first thing the caller did with the local reached EIR lowering
    /// as an operation on a null-typed value: issue #892 reported
    /// `unsupported EIR backend feature: icmp for PHP type Void`, positionless, from
    /// `$running = null; do { … } while ($running > 0);` around `curl_multi_exec()`.
    ///
    /// `layout_contract` says the parameter carries a written array type; rule 4 in the body
    /// (in-place conversion of a typed list to that layout) applies to no other parameter.
    pub(crate) fn require_boxed_by_ref_storage(
        &mut self,
        expected_ty: &PhpType,
        actual_ty: &PhpType,
        arg: &Expr,
        env: &TypeEnv,
        can_widen_local: bool,
        layout_contract: bool,
        context: &str,
        descriptor_invocation: bool,
    ) -> Result<(), CompileError> {
        if matches!(expected_ty.codegen_repr(), PhpType::Mixed | PhpType::Object(_))
            && self.is_native_selection_reference_argument(arg, env)?
        {
            // Native XML selections receive independent managed cells instead of borrowing
            // the parent's physical property or dimension storage.
            return Ok(());
        }
        // Guards refine the current value, while a reference still addresses the original
        // slot. Coalescing assignments likewise keep nullable parameter storage alive.
        let storage_ty = self.guarded_local_storage_type(arg, env).unwrap_or(actual_ty).clone();
        let boxed_object_reference = matches!(expected_ty, PhpType::Object(_))
            && storage_ty.codegen_repr() == PhpType::Mixed
            && matches!(arg.kind, ExprKind::Variable(_));
        // A property whose declared union/mixed storage cannot statically satisfy the parameter
        // is NOT bound as typed reference storage: `require_bound_param_arg_type` records a
        // call-boundary guard, and lowering reads the property into a parameter-typed temporary
        // plus the ordinary write-back. Valid current values (`int|string` holding an int for an
        // `int &$x`) must be allowed to reach the callee instead of being refused as "mixed
        // storage".
        let property_runtime_guard = matches!(arg.kind, ExprKind::PropertyAccess { .. })
            && crate::types::param_binding::by_ref_property_writeback_supported(expected_ty)
            && crate::types::param_binding::by_ref_property_writeback_supported(actual_ty)
            && (matches!(actual_ty, PhpType::Union(_) | PhpType::Mixed)
                || actual_ty.codegen_repr() != expected_ty.codegen_repr()
                || !Self::types_compatible(expected_ty, actual_ty)
                || !self.type_accepts(expected_ty, actual_ty));
        if expected_ty.codegen_repr() != PhpType::Mixed
            && !boxed_object_reference
            && !property_runtime_guard
            && (self.by_ref_argument_uses_mixed_or_hash_storage(&storage_ty, arg, env)?
                || (crate::types::is_raw_scalar_reference(expected_ty)
                    && self.is_global_array_element(by_ref_storage_place(arg))))
        {
            let message = if expected_ty.codegen_repr() == PhpType::TaggedScalar {
                by_ref_storage_recovery(context, expected_ty)
            } else {
                format!(
                    "{} cannot bind typed by-reference storage from a mixed or hash-backed value; declare the parameter as mixed or pass a concrete indexed array element",
                    context
                )
            };
            return Err(CompileError::new(arg.span, &message));
        }
        self.bind_static_element(expected_ty, arg);
        // A declared-type array/object/float local bound to a nullable parameter of its own
        // kind keeps its typed slot: the call writes the boxed cell back and verifies its kind.
        // Any other local takes the boxed cell below instead.
        if self.nullable_reference_keeps_concrete_storage(expected_ty, actual_ty, arg) {
            return Ok(());
        }
        // Rule 4: a declared container parameter reads and writes the caller's storage with the
        // layout it declares. A typed list has another layout when the parameter is a hash
        // (`array<K, V>`) or a list of boxed values (a written `array<mixed>`). `types_compatible`
        // admits the list (correct for a by-VALUE parameter, which receives a converted copy), so
        // nothing refused the binding: `function f(array<int, int> &$ids) { $ids[0] = 7; }` given
        // `$ids = [4, 5]` wrote hash entries into the vector and crashed, and `array<mixed> &$a`
        // stored boxed cells the caller went on reading as integers.
        //
        // An ordinary local can change representation in place, exactly as `unset($a[$k])`
        // promotes one, and lowering emits that conversion before taking the reference. Storage
        // other code already reads as a typed list (a declared `array<T>` variable, a parameter
        // bound by reference, an alias, a global, a static, a property, an element) cannot.
        //
        // Only a WRITTEN array type is that contract (`layout_contract`). A plain `array` hint
        // resolves to the same `array<mixed>` before a call site sharpens it, and is bound
        // through the boxed reference cell below: `mysqli_poll(..., array &$reject, ...)`
        // forwards its own parameter to `mysqli::poll()`'s, which no caller could convert.
        if layout_contract
            && crate::types::binds_packed_reference_argument(expected_ty, &storage_ty)
        {
            // `can_widen_local` was decided before this argument was recorded as an alias root,
            // so it answers for the FIRST time a call binds the local. A call can be checked
            // more than once (a loop infers its calls before its body is checked), and by then
            // the local is an alias root: the conversion that earlier check approved is still
            // pending and approves this one. A pending output of another layout (an earlier
            // `mixed &` slot of the same call boxing the local) is a conflict instead.
            let target =
                crate::types::packed_reference_argument_storage(expected_ty, &storage_ty);
            let pending = self.pending_boxed_reference_output(by_ref_storage_place(arg));
            let approved = match pending {
                Some(pending) => Some(pending) == target.as_ref(),
                None => can_widen_local,
            };
            let promotable = matches!(by_ref_storage_place(arg).kind, ExprKind::Variable(_))
                && target.is_some()
                && approved;
            if promotable {
                return Ok(());
            }
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "{} expects {}, got {}: a by-reference parameter uses the caller's own \
                     storage, and this list cannot be converted to the parameter's layout \
                     there. Declare the variable with the parameter's type (`{} $v = [...]`), \
                     or declare the parameter as the list `{}` or as plain `array`",
                    context, expected_ty, storage_ty, expected_ty, storage_ty
                ),
            ));
        }
        // The call lowering boxes PHP array locals before exposing their ref-cell address.
        // This changes storage, not the declared values accepted by the reference parameter.
        if expected_ty.is_php_array()
            && matches!(storage_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
        {
            return Ok(());
        }
        // A local already bound to a `?int &$v` parameter keeps that 16-byte tagged cell. A later
        // by-reference parameter with boxed `Mixed` storage reads one word as a box pointer, a
        // different cell shape, so the two bindings cannot share the frame slot. PHP would simply
        // rebind the variable; elephc would have to move it to a fresh slot mid-call.
        if expected_ty.codegen_repr() == PhpType::Mixed
            && storage_ty.codegen_repr() == PhpType::TaggedScalar
            && matches!(&by_ref_storage_place(arg).kind, ExprKind::Variable(name)
                if self.tagged_reference_locals.contains(name.as_str()))
        {
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "{} expects boxed mixed storage, but the variable was bound to a `?int &$v` \
                     parameter and holds that nullable-integer cell. Pass a separate variable to \
                     one of the by-reference parameters",
                    context
                ),
            ));
        }
        if requires_by_ref_boxed_storage(expected_ty)
            && !supports_by_ref_boxed_storage(&storage_ty)
        {
            if matches!(expected_ty, PhpType::Mixed)
                && matches!(
                    &arg.kind,
                    ExprKind::Variable(name)
                        if self.boxed_ref_aliased_locals.contains(name)
                )
            {
                return Ok(());
            }
            if expected_ty.codegen_repr() == PhpType::Mixed && can_widen_local {
                return Ok(());
            }
            // A static is re-walked with boxed storage, so its declaration already binds the cell.
            if expected_ty.codegen_repr() == PhpType::Mixed {
                if let ExprKind::Variable(name) = &by_ref_storage_place(arg).kind {
                    if self.widen_static_local_for_reference(name) {
                        return Ok(());
                    }
                }
            }
            // A `?int` parameter's cell is one inline tagged `{payload, tag}` pair, and a whole
            // ordinary local holding an int can take that layout in place: lowering widens the
            // frame slot at the call boundary and converts the current value, exactly as
            // `?int $v = 5` does at its declaration, so the callee may write either member back
            // through the reference. PHP checks the parameter's declared type at the boundary,
            // not the caller variable's storage, which is why a concrete local is a valid
            // argument here.
            //
            // Exclusions, each because the frame slot cannot become the tagged cell at this
            // call: the marked mixed-storage locals are boxed for the WHOLE body (the pre-scan
            // boxed them) even where the flow type here is a concrete int; a `foreach` key is a
            // boxed `Mixed` cell at runtime regardless of the source array's key type; a
            // descriptor dispatch (`call_user_func_array`) invokes through a runtime signature
            // and has no call boundary at which lowering could widen the slot. A bool local is
            // refused too: PHP coerces it at the bind only when the callee's write-back decides
            // the final type, and the promotion does not convert the value.
            if expected_ty.codegen_repr() == PhpType::TaggedScalar
                && can_widen_local
                && matches!(&by_ref_storage_place(arg).kind, ExprKind::Variable(name)
                    if !self.mixed_storage_locals.contains(name.as_str())
                        && !self.foreach_key_locals.contains(name.as_str()))
                && matches!(storage_ty.codegen_repr(), PhpType::Int)
            {
                if let ExprKind::Variable(name) = &by_ref_storage_place(arg).kind {
                    let place_span = by_ref_storage_place(arg).span;
                    // A descriptor dispatch invokes through a runtime signature: there is no
                    // call boundary at which lowering could widen the caller's slot to the
                    // parameter's tagged cell, so the invoker can only fatal at run time.
                    if descriptor_invocation {
                        return Err(CompileError::new(
                            arg.span,
                            &format!(
                                "{context} cannot bind ${name} through callable descriptor \
                                 dispatch: the invoker has no call boundary at which the variable's \
                                 slot could become the `?int` cell. Call the target directly, or \
                                 declare the variable `?int ${name}`"
                            ),
                        ));
                    }
                    self.tagged_reference_locals.insert(name.clone());
                    self.tagged_ref_call_arg_spans.insert(place_span);
                    // The loop-read refusal is validated when the enclosing loop finishes its
                    // body: the loop stabilizer may check this very call before the loop frame
                    // opens, so the acceptance itself cannot see the frame's reads yet.
                    self.record_tagged_ref_accept(name, place_span);
                }
                return Ok(());
            }
            // A property-backed reference cannot be passed as the property's concrete cell to a
            // mixed by-reference parameter. EIR lowering rewrites the argument to the property
            // place, passes a boxed temporary, and writes it back through the property with
            // PHP's typed-property coercion. Direct property arguments use the same rewrite.
            if expected_ty.codegen_repr() == PhpType::Mixed {
                match &arg.kind {
                    ExprKind::Variable(name)
                        if self.property_ref_aliased_locals.contains(name) =>
                    {
                        return Ok(());
                    }
                    ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. } => {
                        return Ok(());
                    }
                    _ => {}
                }
            }
            // A previous by-reference call already promoted this local to a boxed Mixed cell
            // (for example the OO parseCurrency call followed by the procedural one on the same
            // offset). The static value type stays concrete, but the storage is the boxed cell
            // every later mixed reference expects.
            if expected_ty.codegen_repr() == PhpType::Mixed
                && self.boxed_reference_layout_precedes(arg)
            {
                return Ok(());
            }
            if expected_ty.codegen_repr() == PhpType::Mixed {
                if let ExprKind::Variable(name) = &arg.kind {
                    if self.mixed_storage_locals.contains(name) {
                        return Ok(());
                    }
                }
            }
            // `lower_by_ref_array_element_arg_with_signature` widens a local
            // indexed array to Mixed slots before taking the element address.
            // Only an addressable element or property has this conversion, not arbitrary
            // scalar locals, nested places or tagged nullable slots.
            let storage_arg = match &arg.kind {
                ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) => value.as_ref(),
                _ => arg,
            };
            if expected_ty.codegen_repr() == PhpType::Mixed
                && matches!(
                    storage_arg.kind,
                    ExprKind::ArrayAccess { .. } | ExprKind::PropertyAccess { .. }
                )
                && (self.is_by_ref_argument_lvalue(storage_arg, env)?
                    || self.is_addressable_direct_property_place(storage_arg, env)?)
            {
                return Ok(());
            }
            // A `?int` parameter's cell is the inline nullable-integer pair, so the recovery is a
            // concrete int the caller can initialize (or a declared `?int $v`); naming the
            // mixed/union storage the other parameters need would not compile here.
            return Err(CompileError::new(
                arg.span,
                &by_ref_storage_recovery(context, expected_ty),
            ));
        }
        // Rule 3, the mirror of rule 1: a parameter whose declared type is a CONCRETE scalar
        // slot writes a raw value back, while a boxed caller variable goes on reading a cell.
        // Nothing converts between them at the boundary, and `type_accepts` admits the binding
        // — correct for a by-VALUE parameter, which is why the question has to be asked here.
        //
        // Measured before this rule existed: `$i = 0; $i++; byRef($i);` against
        // `function byRef(int &$n) { $n = $n + 1; }` left `$i` reading NULL where php prints
        // `int(2)`, and a `mixed` variable did the same. The argument was passed as the cell's
        // VALUE with no reference at all, so the callee's write-back went nowhere.
        //
        // Scalars only. A container passed by reference has its own ref-cell lowering, and no
        // wrong answer has been measured there — widening this rule on suspicion would refuse
        // working code.
        if matches!(
            expected_ty.codegen_repr(),
            PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str
        ) && supports_by_ref_boxed_storage(&storage_ty)
            && !property_runtime_guard
        {
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "{} expects {}, got {} — a by-reference parameter writes back through the \
                     caller's variable, and a boxed variable cannot receive a raw {} write. \
                     Pass a variable that already holds {} (an incremented counter is \
                     `int|float`, which is boxed), or declare the parameter `mixed &$p`",
                    context, expected_ty, storage_ty, expected_ty, expected_ty
                ),
            ));
        }
        // A pointer by-reference parameter writes a raw pointer word back through the caller's
        // storage. Only a whole local can receive it (lowering then checks that its frame slot
        // is a pointer word); an array element lives in boxed or null element storage.
        if matches!(expected_ty.codegen_repr(), PhpType::Pointer(_))
            && !matches!(by_ref_storage_place(arg).kind, ExprKind::Variable(_))
        {
            let shown = crate::types::pointer_param_display(expected_ty);
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "{} expects {}: a pointer by-reference parameter writes a pointer word back \
                     through its argument, so pass a variable (bind the element to a `{} $p` \
                     variable first)",
                    context, shown, shown
                ),
            ));
        }
        if *actual_ty == PhpType::Void && !Self::declared_type_accepts_null(expected_ty) {
            // `parse_str()` is PHP's untyped by-reference output: `zend_try_array_init()`
            // replaces an unset variable with the parsed array. Lowering seeds the caller's
            // slot before the call, so the checker must not reject the documented
            // `array &$result` contract here. A shared reference cell keeps the general
            // diagnostic because its static read type cannot be replaced safely.
            if expected_ty.is_php_array()
                && context.eq_ignore_ascii_case("Function 'parse_str' parameter $result")
                && matches!(by_ref_storage_place(arg).kind, ExprKind::Variable(_))
            {
                return Ok(());
            }
            return Err(CompileError::new(
                arg.span,
                // The recovery names the VARIABLE in both branches, deliberately. Saying
                // "declare the parameter nullable" alone is advice that does not work:
                // `?int &$slot` needs the caller's variable to have nullable storage too, so
                // a bare `$v = null` still fails the boxed-storage rule above. `?int $v =
                // null` is the spelling that compiles.
                &format!(
                    "{} expects {}, got null — a by-reference parameter writes back \
                     through the caller's variable, so that variable must already hold the \
                     declared type; initialize it (for example `= 0`), or declare BOTH the \
                     parameter and the variable nullable (`?int &$p` with `?int $v = null`)",
                    context, expected_ty
                ),
            ));
        }
        Ok(())
    }

    /// Returns the storage a call still being checked has decided to give the local `arg` names.
    ///
    /// Recorded outputs are removed once their call has been applied, so an entry of the current
    /// scope belongs to a call whose arguments are still being validated, or to a call a loop
    /// inferred ahead of checking its body.
    fn pending_boxed_reference_output(&self, arg: &Expr) -> Option<&PhpType> {
        let ExprKind::Variable(name) = &arg.kind else {
            return None;
        };
        self.boxed_reference_outputs
            .iter()
            .filter(|((scope, _), _)| scope == &self.current_loop_storage_scope)
            .find_map(|(_, outputs)| outputs.get(name))
    }

    /// Refuses a list argument whose elements cannot be rebuilt as a declared hash parameter's
    /// values.
    ///
    /// A list is a valid value for a declared `array<K, V>` parameter and lowering rebuilds it
    /// as the hash the callee is compiled for (`crate::types::packed_argument_hash_storage`).
    /// Element storage that conversion cannot produce is refused: bound unchanged, the callee
    /// would read one layout as another.
    pub(crate) fn require_packed_argument_hash_storage(
        &self,
        expected_ty: &PhpType,
        actual_ty: &PhpType,
        span: crate::span::Span,
        context: &str,
    ) -> Result<(), CompileError> {
        if crate::types::binds_packed_argument_to_hash(expected_ty, actual_ty)
            && crate::types::packed_argument_hash_storage(expected_ty, actual_ty).is_none()
        {
            return Err(CompileError::new(
                span,
                &format!(
                    "{} expects {}, got {}; the element storage differs",
                    context, expected_ty, actual_ty
                ),
            ));
        }
        Ok(())
    }

    /// Returns the storage contract hidden by a local's current guard or coalescing view.
    pub(crate) fn guarded_local_storage_type(&self, arg: &Expr, env: &TypeEnv) -> Option<&PhpType> {
        let ExprKind::Variable(name) = &by_ref_storage_place(arg).kind else {
            return None;
        };
        self.guarded_union_types.get(name)
            .filter(|origin| env.get(name).is_some_and(|view|
                self.merged_assignment_type(&origin.ty, view).as_ref() == Some(&origin.ty)))
            .map(|origin| &origin.ty)
            .or_else(|| self.narrowed_local_origins.get(name)
                .filter(|origin| origin.view.as_ref().is_some_and(|view| env.get(name) == Some(view)))
                .map(|origin| &origin.origin))
    }

    /// Returns whether checked updates must preserve an externally shared tagged integer cell.
    pub(crate) fn has_fixed_tagged_reference_storage(&self, name: &str, env: &TypeEnv) -> bool {
        let fixed = self.active_ref_params.contains(name)
            || self.active_external_ref_bindings.contains(name)
            || self.ref_assign_aliased_locals.contains(name)
            || self.by_ref_captured_locals.contains(name);
        if !fixed {
            return false;
        }
        let Some(current) = env.get(name) else { return false; };
        self.guarded_local_storage_type(&Expr::var(name), env).unwrap_or(current)
            .codegen_repr() == PhpType::TaggedScalar
    }

    /// Returns whether a later store may re-bind a tagged by-reference local to a fresh slot.
    ///
    /// Such a local's frame slot is the caller's storage for a `?int &$v` callee: it must stay the
    /// 16-byte tagged cell for the rest of the body. A later store of any other storage class (an
    /// `int|float` arithmetic result, a string, an array) therefore cannot widen that slot; it
    /// mints a fresh one at a recorded retype site, which the `mixed &$x` promotion does not need
    /// because every storage class widens into a boxed `Mixed` cell.
    ///
    /// Only a frame-private name qualifies. An explicit `=&` alias, a by-reference capture, a
    /// global, a static, a declared local and a parameter all keep the old binding reachable by
    /// another name or by the ABI, so re-binding would lose a write or corrupt an entry value.
    pub(crate) fn tagged_reference_local_is_rebindable(&self, name: &str) -> bool {
        self.tagged_reference_locals.contains(name)
            && self.local_conditional_depth == 0
            && !self.body_contains_eval
            && !self.ref_assign_aliased_locals.contains(name)
            && !self.by_ref_captured_locals.contains(name)
            && !self.boxed_ref_aliased_locals.contains(name)
            && !self.active_globals.contains(name)
            && !self.static_local_names.contains_key(name)
            && !self.typed_local_names.contains_key(name)
            && !self.local_parameter_names.contains(name)
            && !self.name_is_seeded_program_storage(name)
            && !self.top_level_binding_is_program_global(name)
    }

    /// Returns whether a by-reference call may give one ordinary local canonical Mixed storage.
    pub(crate) fn by_ref_argument_can_widen_local_to_mixed(&self, arg: &Expr) -> bool {
        let mut arg = arg;
        while let ExprKind::NamedArg { value, .. }
        | ExprKind::ErrorSuppress(value)
        | ExprKind::Reference(value) = &arg.kind
        {
            arg = value;
        }
        let ExprKind::Variable(name) = &arg.kind else {
            return false;
        };
        !self.active_ref_params.contains(name)
            && !self.ref_aliased_locals.contains(name)
            && !self.active_globals.contains(name)
            && !self.static_local_names.contains_key(name)
            && !self.typed_local_names.contains_key(name)
            && !self.name_is_seeded_program_storage(name)
            && !self.top_level_binding_is_program_global(name)
    }

    /// Returns whether `place` is an element of a program global.
    ///
    /// Globals are stored boxed, so a reference to an element addresses a boxed cell, whatever
    /// element type the global is known to hold. A raw scalar parameter cannot share that cell.
    fn is_global_array_element(&self, place: &Expr) -> bool {
        let ExprKind::ArrayAccess { array, .. } = &place.kind else {
            return false;
        };
        match &array.kind {
            ExprKind::Variable(name) => {
                self.active_globals.contains(name) || self.top_level_binding_is_program_global(name)
            }
            _ => self.is_global_array_element(array),
        }
    }

    /// Gives the `static` an element passed by reference is taken from a reference cell.
    ///
    /// The cell's elements are boxed, as every parameter but a raw scalar one needs. A raw scalar
    /// parameter shares an unboxed element, which only a static with direct storage has, so it
    /// leaves the storage alone; lowering refuses it if the body needs the cell anyway.
    fn bind_static_element(&mut self, expected_ty: &PhpType, arg: &Expr) {
        let mut root = by_ref_storage_place(arg);
        if !matches!(root.kind, ExprKind::ArrayAccess { .. })
            || crate::types::is_raw_scalar_reference(expected_ty)
        {
            return;
        }
        while let ExprKind::ArrayAccess { array, .. } = &root.kind {
            root = array;
        }
        let ExprKind::Variable(name) = &root.kind else { return };
        if let Some(span) = self.static_local_names.get(name) {
            self.referenced_statics.referenced.insert((name.clone(), *span));
        }
    }

    /// Identifies reference arguments whose writable cell stores a canonical boxed Mixed value.
    fn by_ref_argument_uses_mixed_or_hash_storage(
        &mut self,
        actual_ty: &PhpType,
        arg: &Expr,
        env: &TypeEnv,
    ) -> Result<bool, CompileError> {
        if actual_ty.codegen_repr() == PhpType::Mixed {
            return Ok(true);
        }
        let ExprKind::ArrayAccess { array, .. } = &arg.kind else {
            return Ok(false);
        };
        Ok(match self.infer_type(array, env)?.codegen_repr() {
            PhpType::AssocArray { .. } | PhpType::Mixed => true,
            PhpType::Array(element) => element.codegen_repr() == PhpType::Mixed,
            _ => false,
        })
    }

    /// Validates that a default value expression is compatible with the declared type it is
    /// being assigned to. Checks using `require_compatible_arg_type`.
    pub(crate) fn validate_declared_default_type(
        &self,
        expected_ty: &PhpType,
        default_expr: Option<&Expr>,
        span: crate::span::Span,
        context: &str,
    ) -> Result<(), CompileError> {
        if let Some(default_expr) = default_expr {
            let default_ty = self.declaration_default_type(default_expr);
            self.require_compatible_arg_type(expected_ty, &default_ty, span, context)?;
        }
        Ok(())
    }

    /// Preserves known global constant types before a declaration is specialized by a call.
    fn declaration_default_type(&self, expression: &Expr) -> PhpType {
        if crate::types::deferred_defaults::deferred_error_message(expression).is_some() {
            // A normalized lexical Error has no result to constrain an untyped parameter.
            return PhpType::Mixed;
        }
        if let ExprKind::ConstRef(name) = &expression.kind {
            if let Some(ty) = self.constants.get(name.as_str()) {
                return ty.clone();
            }
        }
        infer_expr_type_syntactic(expression)
    }

    /// Semantically resolves a declaration default when it is a scoped constant access, then
    /// validates the resolved type against the declared type. Other defaults keep the syntactic
    /// validation used by declarations that do not depend on completed class-like metadata.
    pub(crate) fn validate_resolved_declared_default_type(
        &mut self,
        expected_ty: &PhpType,
        default_expr: Option<&Expr>,
        span: crate::span::Span,
        context: &str,
    ) -> Result<(), CompileError> {
        let Some(default_expr) = default_expr else {
            return Ok(());
        };
        // PHP permits even a scalar-typed parameter to use an unbound object factory.
        // An explicit argument bypasses it; omission raises the scope Error before type binding.
        if crate::types::deferred_defaults::deferred_error_message(default_expr).is_some() {
            return Ok(());
        }
        let default_ty = match &default_expr.kind {
            ExprKind::ScopedConstantAccess { receiver, name } => {
                self.infer_scoped_constant_access(receiver, name, default_expr)?
            }
            // `K::ALL[0]` and `E::A ? E::B : E::C` select a constant's value; their syntactic
            // type is the string guess for each scoped constant, not the selected value. An
            // untaken branch may hold a lazy Error (`[parent::A]` without a parent), which
            // inference reports eagerly, so a failed inference keeps the syntactic answer.
            _ if crate::types::deferred_defaults::default_value_depends_on_scoped_constant(default_expr) => {
                match self.infer_type(default_expr, &TypeEnv::default()) {
                    Ok(ty) => ty,
                    // `Pure::A->value` reads a case directly, so it has no lazy branch to
                    // protect: the failed read is the diagnostic, not the syntactic guess's
                    // misleading "got int". `(E::A ? E::A : E::Missing)->value` keeps the
                    // fallback, because PHP never evaluates the untaken `E::Missing`.
                    Err(error) if matches!(
                        &default_expr.kind,
                        ExprKind::PropertyAccess { object, .. }
                        | ExprKind::NullsafePropertyAccess { object, .. }
                            if matches!(object.kind, ExprKind::ScopedConstantAccess { .. })
                    ) => return Err(error),
                    Err(_) => self.declaration_default_type(default_expr),
                }
            }
            _ => self.declaration_default_type(default_expr),
        };
        self.require_compatible_arg_type(expected_ty, &default_ty, span, context)
    }

    /// Returns whether an object default can only be judged once every class-like schema exists:
    /// the declared type is an object, or a union naming one (`?Stringable`, `string|I`).
    pub(crate) fn object_default_needs_schemas(expected_ty: &PhpType, default_ty: &PhpType) -> bool {
        let names_object = match expected_ty {
            PhpType::Object(_) => true,
            PhpType::Union(members) => {
                members.iter().any(|member| matches!(member, PhpType::Object(_)))
            }
            _ => false,
        };
        names_object && matches!(default_ty, PhpType::Object(_))
    }

    /// Validates a declaration default while class-like schema metadata is still being built.
    /// Object-to-object checks are deferred because inheritance and interface relationships are
    /// incomplete during this phase; every other type pair is validated immediately.
    pub(crate) fn validate_schema_declared_default_type(
        &self,
        expected_ty: &PhpType,
        default_expr: Option<&Expr>,
        span: crate::span::Span,
        context: &str,
    ) -> Result<(), CompileError> {
        // A direct scoped-constant default is DEFERRED, not accepted: enum cases and
        // class/interface constants do not exist yet while schemas are being built, so
        // `infer_expr_type_syntactic` answers `Str` for `Level::Low` and a declared
        // `public Level $level = Level::Low;` was rejected with "expects Object(\"Level\"), got
        // Str" — a constant expression PHP accepts (issue #566).
        //
        // `schema::defaults::validate_deferred_default` revalidates every one of these once the
        // schemas are complete, resolving the constant semantically, so nothing is waved
        // through: a missing case or an incompatible scalar constant is still reported, just
        // from the pass that can tell the difference.
        if default_expr
            .is_some_and(crate::types::deferred_defaults::default_value_depends_on_scoped_constant)
        {
            return Ok(());
        }
        if let Some(default_expr) = default_expr {
            let default_ty = self.declaration_default_type(default_expr);
            if Self::object_default_needs_schemas(expected_ty, &default_ty) {
                return Ok(());
            }
        }
        self.validate_declared_default_type(expected_ty, default_expr, span, context)
    }

    /// Validates a method parameter default while class-like schemas are being built.
    /// Direct scoped constant accesses are deferred until enum cases and class/interface
    /// constants are available; other defaults use the existing schema-time validation.
    pub(crate) fn validate_schema_parameter_default_type(
        &self,
        expected_ty: &PhpType,
        default_expr: Option<&Expr>,
        span: crate::span::Span,
        context: &str,
    ) -> Result<(), CompileError> {
        // The scoped-constant deferral now lives in the declared-default validator below,
        // because a directly declared PROPERTY needs it for the same reason a parameter does
        // (issue #566). Kept as its own entry point so the two callers stay distinguishable at
        // the call site, and so a future parameter-only rule has somewhere to go.
        self.validate_schema_declared_default_type(expected_ty, default_expr, span, context)
    }

    /// Builds the initial parameter type list for a function declaration, resolving type hints,
    /// validating defaults, and inferring types for untyped parameters. Untyped by-reference
    /// parameters keep canonical Mixed storage. Adds a variadic parameter array type, using the
    /// declared element type for typed variadics.
    pub(crate) fn initial_function_param_types(
        &mut self,
        name: &str,
        decl: &FnDecl,
    ) -> Result<Vec<(String, PhpType)>, CompileError> {
        let mut param_types = Vec::new();
        for (idx, param_name) in decl.params.iter().enumerate() {
            if let Some(type_ann) = decl.param_types.get(idx).and_then(|t| t.as_ref()) {
                let declared_ty = self.resolve_declared_param_storage_hint(
                    type_ann,
                    decl.span,
                    &format!("Function '{}' parameter ${}", name, param_name),
                    decl.ref_params.get(idx).copied().unwrap_or(false),
                )?;
                self.validate_resolved_declared_default_type(
                    &declared_ty,
                    decl.defaults.get(idx).and_then(|d| d.as_ref()),
                    decl.span,
                    &format!("Function '{}' parameter ${}", name, param_name),
                )?;
                param_types.push((param_name.clone(), declared_ty));
            } else if decl.ref_params.get(idx).copied().unwrap_or(false) {
                param_types.push((param_name.clone(), PhpType::Mixed));
            } else if let Some(default_expr) = decl.defaults.get(idx).and_then(|d| d.as_ref()) {
                // A `null` default keeps an untyped parameter `mixed`, not `null`-only: PHP
                // still accepts any value, so narrowing to `Void` would reject valid bodies.
                let inferred = self.declaration_default_type(default_expr);
                let inferred = if matches!(inferred, PhpType::Void | PhpType::Never) {
                    PhpType::Mixed
                } else {
                    inferred
                };
                param_types.push((param_name.clone(), inferred));
            } else {
                param_types.push((param_name.clone(), PhpType::Int));
            }
        }
        if let Some(variadic_name) = decl.variadic.as_ref() {
            let elem_ty = if decl.variadic_by_ref {
                PhpType::Mixed
            } else if let Some(type_ann) = decl.variadic_type.as_ref() {
                self.resolve_declared_param_type_hint(
                    type_ann,
                    decl.span,
                    &format!("Function '{}' variadic parameter ${}", name, variadic_name),
                )?
            } else {
                PhpType::Int
            };
            param_types.push((variadic_name.clone(), PhpType::Array(Box::new(elem_ty))));
        }
        // The body must see the same boxed storage the callers pass. Reflection keeps the
        // declaration from `param_type_exprs`; see `fileinfo_prelude::abi`.
        if decl.internal_prelude {
            crate::fileinfo_prelude::abi::widen_function_params(name, &mut param_types);
        }
        Ok(param_types)
    }

    /// Returns a bitvec indicating which parameters of a method have declared type hints.
    /// Local declarations provide the annotations; inherited methods retain them in their signature.
    pub(crate) fn declared_method_param_flags(
        class_info: &ClassInfo,
        method_name: &str,
        is_static: bool,
    ) -> Vec<bool> {
        let method_key = crate::names::php_symbol_key(method_name);
        class_info
            .method_decls
            .iter()
            .find(|method| {
                crate::names::php_symbol_key(&method.name) == method_key
                    && method.is_static == is_static
            })
            .map(|method| {
                // A typed variadic (`int ...$xs`) is a declared parameter too, so its element
                // type survives the undeclared-params-become-mixed pass and stays enforceable.
                method
                    .params
                    .iter()
                    .map(|(_, type_ann, _, _)| type_ann.is_some())
                    .chain(method.variadic.iter().map(|_| method.variadic_type.is_some()))
                    .collect()
            })
            .unwrap_or_else(|| {
                let signatures = if is_static { &class_info.static_methods } else { &class_info.methods };
                signatures.get(&method_key).map(|sig| sig.declared_params.clone()).unwrap_or_default()
            })
    }

    /// Adjusts a function signature so that parameters without declared type hints are marked
    /// as `PhpType::Mixed`. Untyped parameters become `Mixed` to allow flexible runtime dispatch.
    pub(crate) fn callable_sig_for_declared_params(
        sig: &FunctionSig,
        declared_flags: &[bool],
    ) -> FunctionSig {
        let mut effective_sig = sig.clone();
        for (idx, (_, ty)) in effective_sig.params.iter_mut().enumerate() {
            if !declared_flags.get(idx).copied().unwrap_or(false) {
                *ty = PhpType::Mixed;
            }
        }
        effective_sig.declared_params = declared_flags.to_vec();
        effective_sig
    }

    /// Temporarily replaces the checker's active ref params, globals, and statics stacks with
    /// the given values while running `f`. Saves and restores all state afterward to avoid
    /// leaking context across nested checks.
    ///
    /// `param_names` is every parameter, typed or not, and seeds their binding depth at 0
    /// (see [`Checker::enter_local_binding_scope`]). A parameter's TYPE HINT is not carried
    /// into the declared-type exclusion set: it constrains the incoming argument, not the
    /// local, so a type-hinted parameter is as retypable as any other local. The rest of the
    /// per-body local-binding eligibility state (conditional depth, binding depths, reference
    /// aliases, `static` names) is reset here too — it describes one frame and must not leak
    /// between caller and callee.
    ///
    /// `body` is the statement list `f` is about to check. It is taken so the mixed-storage
    /// pre-scan can run here, once the per-body state is installed and before any statement is
    /// checked: the scan's decision has to be in place at each marked local's FIRST store, where
    /// the slot's type is fixed. The freshly seeded `local_binding_depth` is exactly this body's
    /// parameter set, which the scan excludes from marking wholesale — a parameter's storage is
    /// already `mixed` by call-site specialization, or a declared contract, so marking would take
    /// credit for storage this feature did not create.
    pub(crate) fn with_local_storage_context<T, F>(
        &mut self,
        ref_param_names: Vec<String>,
        param_names: Vec<String>,
        pre_bound_own_storage: std::collections::HashMap<String, crate::types::PhpType>,
        body: &[crate::parser::ast::Stmt],
        f: F,
    ) -> Result<T, CompileError>
    where
        F: FnOnce(&mut Self) -> Result<T, CompileError>,
    {
        let saved_local_binding_scope = self.enter_local_binding_scope(param_names);
        self.definitely_bound_locals.extend(pre_bound_own_storage.keys().cloned());
        if self.current_class.is_some() { self.definitely_bound_locals.insert("this".to_string()); }
        let saved_ref_params = self.active_ref_params.clone();
        let saved_external_ref_bindings = self.active_external_ref_bindings.clone();
        let saved_globals = self.active_globals.clone();
        let saved_statics = self.active_statics.clone();
        let saved_foreach_keys = self.foreach_key_locals.clone();
        let saved_proven_local_views = std::mem::take(&mut self.proven_local_views);
        let saved_proof_scopes = std::mem::take(&mut self.proof_scope_invalidations);
        let saved_eval_barrier_active = self.eval_barrier_active;
        let saved_break_continue_depth = self.break_continue_depth;
        let saved_finally_break_continue_bases = self.finally_break_continue_bases.clone();
        let saved_null_probe_scope_is_top_level = self.null_probe_scope_is_top_level;

        self.definitely_bound_locals.extend(ref_param_names.iter().cloned());
        self.active_ref_params = ref_param_names.into_iter().collect();
        self.active_external_ref_bindings = self.active_ref_params.clone();
        self.non_builtin_ref_aliased_locals
            .extend(self.active_ref_params.iter().cloned());
        self.boxed_ref_aliased_locals.extend(
            self.active_ref_params.iter()
                .filter(|name| pre_bound_own_storage.get(*name)
                    .is_some_and(|ty| matches!(ty, PhpType::Object(_))))
                .cloned(),
        );
        self.active_globals.clear();
        self.active_statics.clear();
        self.foreach_key_locals.clear();
        self.eval_barrier_active = false;
        self.break_continue_depth = 0;
        self.finally_break_continue_bases.clear();
        // A function/method/closure body is not the scope whose environment becomes
        // `global_env`, so null-probe roots found here must not be deferred against it.
        self.null_probe_scope_is_top_level = false;

        // Runs on the state installed above, and reads exactly one piece of it: the
        // `local_binding_depth` map `enter_local_binding_scope` has just filled with this body's
        // parameters, which is how EVERY parameter — typed or not, by reference or by value — is
        // kept unmarked. It also records here whether the body calls `eval()` anywhere, which
        // `Checker::local_binding_is_killable` then consults for the whole body.
        //
        // `pre_bound_own_storage` is what this body's OWN frame already holds on entry — a
        // closure's by-value captures, and the parameters — with the type each arrives with. NOT
        // the body's incoming environment: a closure body starts from a clone of the whole
        // enclosing scope, and keying on that silenced fresh closure locals that merely shared a
        // name with something outside. A marked name from this map is announced only when
        // `--strict-locals` would really reject the body; see `run_mixed_storage_scan`.
        self.run_mixed_storage_scan(body, &pre_bound_own_storage);
        let candidates = super::super::promotable_arrays::find_candidates(self, body);
        let saved_promotable_array_candidates =
            std::mem::replace(&mut self.promotable_array_candidates, candidates);
        let saved_key_sort_alias_sites = self.install_key_sort_alias_sites(body);
        self.activate_promotable_params(&pre_bound_own_storage);
        let (sites, dependents) = super::super::numeric_regions::find(body, &pre_bound_own_storage);
        self.numeric_region_sites = sites;
        self.numeric_region_dependents = dependents;
        let saved_converting_locals = std::mem::replace(
            &mut self.converting_typed_locals,
            super::super::integer_locals::converting_typed_locals(body),
        );
        let integer_locals = super::super::integer_locals::find(
            self, body, &pre_bound_own_storage, &self.active_ref_params,
        );
        let saved_integer_locals = std::mem::replace(&mut self.integer_valued_locals, integer_locals);

        let result = f(self);

        self.integer_valued_locals = saved_integer_locals;
        self.converting_typed_locals = saved_converting_locals;

        self.promotable_array_candidates = saved_promotable_array_candidates;
        self.key_sort_alias_sites = saved_key_sort_alias_sites;
        self.active_ref_params = saved_ref_params;
        self.active_external_ref_bindings = saved_external_ref_bindings;
        self.active_globals = saved_globals;
        self.active_statics = saved_statics;
        self.foreach_key_locals = saved_foreach_keys;
        self.proven_local_views = saved_proven_local_views;
        self.proof_scope_invalidations = saved_proof_scopes;
        self.eval_barrier_active = saved_eval_barrier_active;
        self.break_continue_depth = saved_break_continue_depth;
        self.finally_break_continue_bases = saved_finally_break_continue_bases;
        self.null_probe_scope_is_top_level = saved_null_probe_scope_is_top_level;
        self.exit_local_binding_scope(saved_local_binding_scope);

        result
    }
}

/// Returns the storage place a by-reference argument names, past named-argument wrappers.
fn by_ref_storage_place(arg: &Expr) -> &Expr {
    let mut arg = arg;
    while let ExprKind::NamedArg { value, .. }
    | ExprKind::ErrorSuppress(value)
    | ExprKind::Reference(value) = &arg.kind
    {
        arg = value;
    }
    arg
}

/// Returns true when a by-reference parameter can write values that need boxed or nullable storage.
fn requires_by_ref_boxed_storage(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::TaggedScalar)
}

/// Returns the recovery the boxed-storage refusal prints for `expected_ty`.
///
/// A `?int` parameter's cell is the inline nullable-integer pair, so its satisfiable spellings
/// are a concrete int or a declared `?int $v`; naming the mixed/union storage the other
/// parameters need would not compile for it.
fn by_ref_storage_recovery(context: &str, expected_ty: &PhpType) -> String {
    if expected_ty.codegen_repr() == PhpType::TaggedScalar {
        format!(
            "{} needs a variable holding an int or null: a `?int` by-reference parameter shares \
             the caller's storage, and this value cannot become that nullable-integer cell. \
             Initialize the variable with an int (for example `$v = 0`), declare it `?int $v`, \
             or declare the parameter `mixed &$p`",
            context
        )
    } else {
        format!(
            "{} requires a variable with mixed/union/nullable storage when passed by reference",
            context
        )
    }
}

/// Returns true when an argument variable's storage can accept boxed or nullable writebacks.
///
/// A `Void` slot holds PHP null (for example a `mixed &$position = null` parameter), which a
/// boxed reference cell can replace without changing any concrete storage representation.
fn supports_by_ref_boxed_storage(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::TaggedScalar)
        || matches!(ty, PhpType::Void)
}
