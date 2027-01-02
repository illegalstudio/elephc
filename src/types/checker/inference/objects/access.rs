//! Purpose:
//! Infers object access expression types.
//! Validates class, method, constructor, property, and magic-access contracts against schema metadata.
//!
//! Called from:
//! - `crate::types::checker::inference::objects`
//!
//! Key details:
//! - Object inference depends on flattened class metadata, visibility, inheritance, and declared property types.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, StaticReceiver};
use crate::types::{PhpType, TypeEnv};

use super::super::super::Checker;

impl Checker {
    /// Accepts scalar names and objects with PHP's public string conversion contract.
    pub(crate) fn valid_dynamic_property_name_type(&self, ty: &PhpType) -> bool {
        match ty {
            // PHP coerces every scalar, null, and array to a property-name string at run
            // time (an array emits its "Array to string conversion" warning); only an
            // object without __toString is rejected.
            PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False
            | PhpType::Void | PhpType::Array(_) | PhpType::AssocArray { .. }
            | PhpType::Mixed => true,
            PhpType::Object(class) => self.object_type_implements_interface(class, "Stringable")
                || self.classes.get(class).is_some_and(|info| {
                    let key = crate::names::php_symbol_key("__toString");
                    info.methods.get(&key).is_some_and(|sig| sig.return_type == PhpType::Str)
                        && info.method_visibilities.get(&key)
                            == Some(&crate::parser::ast::Visibility::Public)
                }),
            PhpType::Union(members) => members.iter().all(|member| self.valid_dynamic_property_name_type(member)),
            _ => false,
        }
    }

    /// Infers the type of a property access expression (`$obj->prop`).
    ///
    /// Returns the declared property type on class/object, handles `Mixed`
    /// receivers (returning `Mixed`), and emits an error for non-object types.
    /// For nullable unions resolved to a single class, returns a nullable type.
    pub(crate) fn infer_property_access_type(
        &mut self,
        object: &Expr,
        property: &str,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        // Flow-narrowing: a ternary like `$var->prop instanceof X ? ... : ...` records the
        // narrowed type of a simple property access under a synthetic env key (see
        // `branch_guard_narrowing`). Consult it first so a guarded branch sees the narrowed type.
        if let Some(key) = Self::narrowed_property_env_key(object, property) {
            if let Some(narrowed) = env.get(&key) {
                if let Ok(obj_ty) = self.infer_type(object, env) {
                    self.record_member_receiver_type(expr.span, &obj_ty);
                }
                if receiver_type_is_nullable(narrowed) {
                    self.nullable_property_read_sites.insert(expr.span);
                }
                return Ok(narrowed.clone());
            }
        }
        let obj_ty = self.infer_type(object, env)?;
        self.record_member_receiver_type(expr.span, &obj_ty);
        // A `?ptr<T>` reaches its fields like `ptr<T>`: the value is the bare address, and a
        // null one faults with the null-pointer dereference fatal a null `ptr<T>` raises.
        let nullable_pointer = match &obj_ty {
            PhpType::Union(members) => crate::types::nullable_pointer_union_member(members),
            _ => None,
        };
        let obj_ty = nullable_pointer.unwrap_or(obj_ty);
        if let PhpType::Object(class_name) = &obj_ty {
            let inferred = self.infer_property_on_class_type(class_name, property, expr);
            if inferred.is_err()
                && self.closure_depth > 0
                && matches!(object.kind, ExprKind::This)
            {
                // A method-nested closure initially captures the enclosing receiver, but PHP
                // can later rebind it to an unrelated class. Keep precise types for properties
                // that exist on the enclosing class; an otherwise-invalid `$this` member is a
                // runtime-shaped access whose validity and type depend on the bound receiver.
                return Ok(PhpType::Mixed);
            }
            return inferred;
        }
        // Non-nullsafe property access on a nullable / union object type is
        // allowed when the union resolves to a single object class.
        //   - `?Foo` / `Foo|null`: a null receiver emits a PHP-style warning and
        //     evaluates to null, so the inferred type stays nullable.
        //   - `Foo|false` (and other object-plus-scalar unions): dispatch on the
        //     single object class; a non-object runtime value faults like PHP, so
        //     the inferred type is the plain property type.
        if let PhpType::Union(_) = &obj_ty {
            if let Ok(Some((class_name, nullable))) =
                self.nullsafe_object_receiver(&obj_ty, expr, "property access")
            {
                let property_ty = self.infer_property_on_class_type(&class_name, property, expr)?;
                return if nullable {
                    self.nullable_property_read_sites.insert(expr.span);
                    Ok(self.normalize_union_type(vec![property_ty, PhpType::Void]))
                } else {
                    Ok(property_ty)
                };
            }
            if let Some(class_name) = self.union_single_object_class(&obj_ty) {
                return self.infer_property_on_class_type(&class_name, property, expr);
            }
            // Union of two or more distinct object classes (`A|B`): the property
            // must exist on every object member; codegen dispatches on the runtime
            // class id and the result is the union of each member's property type.
            let object_classes = self.union_object_classes(&obj_ty);
            if object_classes.len() >= 2 {
                if receiver_type_is_nullable(&obj_ty) {
                    self.nullable_property_read_sites.insert(expr.span);
                }
                let mut property_types = Vec::with_capacity(object_classes.len());
                for class_name in &object_classes {
                    property_types.push(self.infer_property_on_class_type(class_name, property, expr)?);
                }
                return Ok(self.normalize_union_type(property_types));
            }
            // No object class at all: surface the strict diagnostic.
            self.nullsafe_object_receiver(&obj_ty, expr, "property access")?;
        }
        // A nested packed field is an embedded record: reading it yields the record's ADDRESS,
        // typed exactly like a packed buffer element, so `$b[0]->pos->x` resolves the inner
        // field from the outer one's compile-time offset.
        let obj_ty = match obj_ty {
            PhpType::Packed(class_name) => PhpType::Pointer(Some(class_name)),
            other => other,
        };
        if let PhpType::Pointer(Some(class_name)) = &obj_ty {
            if let Some(field_ty) = self.extern_field_type(class_name, property) {
                return Ok(field_ty);
            }
            if let Some(field_ty) = self.packed_field_type(class_name, property) {
                return Ok(match field_ty {
                    PhpType::Packed(inner) => PhpType::Pointer(Some(inner)),
                    other => other,
                });
            }
            if self.extern_classes.contains_key(class_name) {
                return Err(CompileError::new(
                    expr.span,
                    &format!("Undefined extern field: {}::{}", class_name, property),
                ));
            }
            if self.packed_classes.contains_key(class_name) {
                return Err(CompileError::new(
                    expr.span,
                    &format!("Undefined packed field: {}::{}", class_name, property),
                ));
            }
        }
        // Mixed receivers fall through to runtime dispatch. The decoded
        // value may be a stdClass (e.g. from `json_decode($json)`), an
        // associative array, or a scalar — codegen unboxes the Mixed cell,
        // checks the tag, and routes object payloads through
        // `__rt_stdclass_get`. Non-object payloads return Mixed(null) at
        // runtime, mirroring PHP's "attempt to read property on non-object"
        // diagnostic for the most common idiom (`$obj->name` after
        // json_decode).
        let _ = property;
        if matches!(obj_ty, PhpType::Mixed) {
            return Ok(PhpType::Mixed);
        }
        // `isset($n->p)` / `$n->p ?? $d` reach through a null receiver in PHP and answer
        // `false` / the default; only a probe context may do so.
        if self.null_probe_depth > 0 && matches!(obj_ty,
            PhpType::Void | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str | PhpType::Resource(_)) {
            return Ok(PhpType::Void);
        }
        Err(CompileError::new(
            expr.span,
            "Property access requires an object or typed pointer",
        ))
    }

    /// Infers the type of a nullsafe property access expression (`$obj?->prop`).
    ///
    /// For `Mixed` receivers returns `Mixed`. For valid nullable object unions,
    /// returns a union of the property type with `void`. Returns `void` for
    /// invalid receivers.
    pub(crate) fn infer_nullsafe_property_access_type(
        &mut self,
        object: &Expr,
        property: &str,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let obj_ty = self.infer_type(object, env)?;
        self.record_member_receiver_type(expr.span, &obj_ty);
        if let PhpType::Object(class_name) = &obj_ty {
            if class_name.trim_start_matches('\\').eq_ignore_ascii_case("FFI\\CData")
                && property == "cdata"
            {
                // Scalar CData yields the PHP scalar payload; aggregate/pointer CData yields
                // a CData view, so the static result is dynamically tagged.
                return Ok(PhpType::Mixed);
            }
        }
        if matches!(obj_ty, PhpType::Mixed) {
            return Ok(PhpType::Mixed);
        }
        // A union of two or more object classes (with optional null) dispatches on the
        // runtime class id, exactly like the plain `->` property path above: php-src
        // compiles `$value?->prop` on any expression, reads the property from whichever
        // class the runtime value actually is, and short-circuits to null on a null
        // receiver. The nullsafe chain lowering emits the runtime null check for a boxed
        // union receiver (`guard_nullsafe_chain_receiver`) and the read lowers through the
        // same class-id dispatch as the plain path, so refusing these unions only rejects
        // programs PHP runs fine. The property must exist on every object member, and the
        // result is nullable when the union admits null. Unions carrying non-object,
        // non-null members stay refused: php answers those with a warning plus null, which
        // this path does not reproduce.
        if let PhpType::Union(members) = &obj_ty {
            let object_classes = self.union_object_classes(&obj_ty);
            let only_objects_or_null = members
                .iter()
                .all(|member| matches!(member, PhpType::Object(_) | PhpType::Void | PhpType::Never));
            if object_classes.len() >= 2 && only_objects_or_null {
                let nullable = receiver_type_is_nullable(&obj_ty);
                if nullable {
                    self.nullable_property_read_sites.insert(expr.span);
                }
                let mut property_types = Vec::with_capacity(object_classes.len());
                for class_name in &object_classes {
                    property_types.push(self.infer_property_on_class_type(class_name, property, expr)?);
                }
                let merged = self.normalize_union_type(property_types);
                return Ok(if nullable {
                    self.normalize_union_type(vec![merged, PhpType::Void])
                } else {
                    merged
                });
            }
        }
        let Some((class_name, nullable)) =
            self.nullsafe_object_receiver(&obj_ty, expr, "property access")?
        else {
            return Ok(PhpType::Void);
        };
        let property_ty = self.infer_property_on_class_type(&class_name, property, expr)?;
        if nullable {
            Ok(self.normalize_union_type(vec![property_ty, PhpType::Void]))
        } else {
            Ok(property_ty)
        }
    }

    /// Infers the type of a dynamic property access expression (`$obj->$prop`).
    ///
    /// The property name expression must be `string`, `int`, or `Mixed`.
    /// Resolves string literals via `infer_property_access_type` or
    /// `infer_nullsafe_property_access_type`; returns `Mixed` for runtime
    /// dispatch on `Object`, `Union`, or `Mixed` receivers.
    pub(crate) fn infer_dynamic_property_access_type(
        &mut self,
        object: &Expr,
        property: &Expr,
        expr: &Expr,
        env: &TypeEnv,
        nullsafe: bool,
    ) -> Result<PhpType, CompileError> {
        let obj_ty = self.infer_type(object, env)?;
        self.record_member_receiver_type(expr.span, &obj_ty);
        if nullsafe && matches!(obj_ty, PhpType::Void) {
            return Ok(PhpType::Void);
        }
        if matches!(&obj_ty, PhpType::Object(name) if name.trim_start_matches('\\').eq_ignore_ascii_case("FFI")) {
            return Ok(PhpType::Object("FFI\\CData".to_string()));
        }

        let property_ty = self.infer_type(property, env)?;
        if !self.valid_dynamic_property_name_type(&property_ty) {
            return Err(CompileError::new(
                property.span,
                "Dynamic property name must be string or integer, or a Stringable object",
            ));
        }

        if let ExprKind::StringLiteral(name) = &property.kind {
            return if nullsafe {
                self.infer_nullsafe_property_access_type(object, name, expr, env)
            } else {
                self.infer_property_access_type(object, name, expr, env)
            };
        }

        match obj_ty {
            PhpType::Object(_) | PhpType::Mixed => Ok(PhpType::Mixed),
            PhpType::Union(_) => {
                if receiver_type_is_nullable(&obj_ty) {
                    self.nullable_property_read_sites.insert(expr.span);
                }
                Ok(PhpType::Mixed)
            }
            _ if self.null_probe_depth > 0 && !nullsafe => Ok(PhpType::Void),
            _ if nullsafe => {
                self.nullsafe_object_receiver(&obj_ty, expr, "property access")?;
                Ok(PhpType::Mixed)
            }
            _ => Err(CompileError::new(
                expr.span,
                "Property access requires an object or typed pointer",
            )),
        }
    }

    /// Resolves a property name against a known class's schema.
    ///
    /// Returns the property type after checking visibility, or errors on
    /// undefined properties. Returns `Mixed` for `stdClass` and classes
    /// marked `#[AllowDynamicProperties]`. Uses `__get` signature when
    /// no declared property matches.
    pub(crate) fn infer_property_on_class_type(
        &self,
        class_name: &str,
        property: &str,
        expr: &Expr,
    ) -> Result<PhpType, CompileError> {
        if crate::types::checker::builtin_stdclass::is_stdclass(class_name) {
            return Ok(PhpType::Mixed);
        }
        if let Some(class_info) = self.classes.get(class_name) {
            if !property.starts_with("__elephc_")
                && crate::types::builtin_classes::has_native_dimensions(class_name, &self.classes)
            {
                return Ok(PhpType::Object(class_name.to_string()));
            }
            if let Some(visibility) = class_info.property_visibilities.get(property) {
                // `property_visibilities` answers for the PHYSICAL slot table, which still carries
                // a strict ancestor's private slot under its plain name. php 7.4 removed shadow
                // properties, so outside the class that declared it that name is a DYNAMIC
                // property: a read warns `Undefined property` and answers null rather than being
                // an access error. `resolve_property_name` is the authority for which of the two
                // this is, so the refusal below stays exactly where php raises it.
                let resolution = crate::types::resolve_property_name(
                    &self.classes,
                    class_name,
                    property,
                    self.current_class.as_deref(),
                );
                if resolution == crate::types::PropertyNameResolution::Dynamic {
                    return Ok(PhpType::Mixed);
                }
                let declaring_class = class_info
                    .property_declaring_classes
                    .get(property)
                    .map(String::as_str)
                    .unwrap_or(class_name);
                if !self.can_access_member(declaring_class, visibility) {
                    if let Some(getter) = class_info.methods.get("__get") {
                        // Inaccessible declared properties use the same magic read as missing ones.
                        return Ok(getter.return_type.clone());
                    }
                    return Err(CompileError::new(
                        expr.span,
                        &format!(
                            "Cannot access {} property: {}::{}",
                            Self::visibility_label(visibility),
                            class_name,
                            property
                        ),
                    ));
                }
            }
            if let Some(ty) =
                self.spl_callback_filter_runtime_property_type(class_name, property)
            {
                return Ok(ty);
            }
            if let Some((_, (_, ty))) = class_info.visible_property(property) {
                return Ok(ty.clone());
            }
            if super::super::super::scope_dynamic_storage::magic_set_reentry_property_is_readable(
                self, class_name, property,
            ) {
                return Ok(PhpType::Mixed);
            }
            if let Some(sig) = class_info.methods.get("__get") {
                if crate::types::builtin_classes::has_native_dimensions(class_name, &self.classes) {
                    return Ok(PhpType::Object(class_name.to_string()));
                }
                // A stored dynamic entry wins over `__get()` and keeps the type it was
                // assigned, so the read is `Mixed` whenever such storage may exist. Only a
                // miss answers the accessor and its declared return type.
                if class_info.dynamic_property_hash_is_name_addressable()
                    || super::super::super::scope_dynamic_storage::dynamic_property_creation_is_readable(
                        self, class_name, property,
                    )
                {
                    return Ok(PhpType::Mixed);
                }
                return Ok(sig.return_type.clone());
            }
            if class_info.allow_dynamic_properties {
                // PHP 8.2 #[\AllowDynamicProperties]: undeclared property
                // reads are dispatched to the side-table hashtable; the
                // value is statically `Mixed` because we cannot infer it.
                return Ok(PhpType::Mixed);
            }
            // An ordinary PHP 8.5 write can create this exact undeclared name in the
            // per-instance hash, and a readonly class can never hold one, so the read is a
            // runtime warning plus null rather than a compile-time refusal in both cases.
            // Enums never have dynamic storage, so a missing enum member stays PHP's
            // compile-time Undefined-property error. Ordinary classes (including readonly
            // ones) answer the read at run time instead.
            if !self.enums.contains_key(class_name.trim_start_matches('\\'))
                && (super::super::super::scope_dynamic_storage::dynamic_property_creation_is_readable(
                    self, class_name, property,
                ) || super::super::super::scope_dynamic_storage::class_forbids_dynamic_properties(
                    self, class_name,
                ))
            {
                return Ok(PhpType::Mixed);
            }
            return Err(CompileError::new(
                expr.span,
                &format!("Undefined property: {}::{}", class_name, property),
            ));
        }
        if class_name.is_empty() || self.interfaces.contains_key(class_name) {
            return Ok(PhpType::Mixed);
        }
        if self.awaits_generic_instantiation(class_name) {
            // Resolved by this round, spliced by the next one. `Mixed` keeps the rest of this
            // round meaningful; the next sees an ordinary class and types the read properly.
            return Ok(PhpType::Mixed);
        }
        Err(CompileError::new(
            expr.span,
            &format!("Undefined class: {}", class_name),
        ))
    }

    /// Returns precise SPL runtime storage metadata for callback-filter internals.
    fn spl_callback_filter_runtime_property_type(
        &self,
        class_name: &str,
        property: &str,
    ) -> Option<PhpType> {
        let class_name = class_name.trim_start_matches('\\');
        if class_name != "CallbackFilterIterator"
            && !self.is_subclass_of(class_name, "CallbackFilterIterator")
        {
            return None;
        }
        match property {
            "callback" => Some(PhpType::Callable),
            "callbackEnv" => Some(PhpType::Pointer(None)),
            _ => None,
        }
    }

    /// Extracts the single class name from a nullable object type for nullsafe ops.
    ///
    /// Returns `None` for `void`. On `Union` types, validates that exactly one
    /// class is present alongside optional `void`s; errors on mixed non-object
    /// union members. The `bool` in the result indicates whether `void` was
    /// present (i.e. whether the original type was nullable).
    pub(crate) fn nullsafe_object_receiver(
        &self,
        obj_ty: &PhpType,
        expr: &Expr,
        context: &str,
    ) -> Result<Option<(String, bool)>, CompileError> {
        match obj_ty {
            PhpType::Void => Ok(None),
            PhpType::Object(class_name) => Ok(Some((class_name.clone(), false))),
            PhpType::Union(members) => {
                let mut class_name = None;
                let mut nullable = false;
                for member in members {
                    match member {
                        PhpType::Void => nullable = true,
                        PhpType::Object(candidate) => {
                            if class_name
                                .as_ref()
                                .is_some_and(|existing: &String| existing != candidate)
                            {
                                return Err(CompileError::new(
                                    expr.span,
                                    &format!(
                                        "Nullsafe {} requires a single nullable object type",
                                        context
                                    ),
                                ));
                            }
                            class_name = Some(candidate.clone());
                        }
                        _ => {
                            return Err(CompileError::new(
                                expr.span,
                                &format!("Nullsafe {} requires an object or null", context),
                            ));
                        }
                    }
                }
                Ok(class_name.map(|name| (name, nullable)))
            }
            _ => Err(CompileError::new(
                expr.span,
                &format!("Nullsafe {} requires an object or null", context),
            )),
        }
    }

    /// Returns the single distinct object class in a union receiver, ignoring any
    /// non-object members (scalars, `void`).
    ///
    /// Returns `None` when the type is not a union, or the union has zero or more
    /// than one distinct object class. Used to allow regular `->` method calls on
    /// unions such as `Foo|false`: codegen dispatches on the runtime class id and
    /// faults like PHP when the value is not an object, so the checker only needs
    /// the single object class to surface the method's return type.
    pub(crate) fn union_single_object_class(&self, obj_ty: &PhpType) -> Option<String> {
        let PhpType::Union(members) = obj_ty else {
            return None;
        };
        let mut found: Option<String> = None;
        for member in members {
            if let PhpType::Object(name) = member {
                match &found {
                    Some(existing) if existing != name => return None,
                    _ => found = Some(name.clone()),
                }
            }
        }
        found
    }

    /// Returns every distinct object class in a union receiver, in declaration
    /// order, ignoring non-object members (scalars, `void`).
    ///
    /// Used to allow regular `->` method/property access on a union of two or
    /// more distinct object classes (`A|B`, `A|B|false`): codegen unboxes the
    /// receiver and dispatches on the runtime class id (`lower_mixed_method_call`
    /// and the Mixed property path), so the checker only needs the set of object
    /// classes to validate the member and merge the per-class result types.
    pub(crate) fn union_object_classes(&self, obj_ty: &PhpType) -> Vec<String> {
        let PhpType::Union(members) = obj_ty else {
            return Vec::new();
        };
        let mut classes: Vec<String> = Vec::new();
        for member in members {
            if let PhpType::Object(name) = member {
                if !classes.iter().any(|existing| existing == name) {
                    classes.push(name.clone());
                }
            }
        }
        classes
    }

    /// Infers the type of a static property access (`Foo::$prop`).
    ///
    /// Resolves the static receiver (named, `self::`, `static::`, `parent::`)
    /// to a class name, then looks up the declared static property type after
    /// validating visibility rules.
    ///
    /// A flow narrowing recorded for the same place (`self::$p === null` guards,
    /// `self::$p = <non-null>` writes) wins over the declared type, the same way
    /// `infer_property_access_type` consults its instance-property key.
    pub(crate) fn infer_static_property_access_type(
        &mut self,
        receiver: &StaticReceiver,
        property: &str,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        if let Some(key) = self.narrowed_static_property_env_key(receiver, property, expr) {
            if let Some(narrowed) = env.get(&key) {
                return Ok(narrowed.clone());
            }
        }
        let class_name = self.resolve_static_property_receiver(receiver, expr)?;
        let Some(class_info) = self.classes.get(&class_name) else {
            if self.eval_barrier_active && matches!(receiver, StaticReceiver::Named(_)) {
                return Ok(PhpType::Mixed);
            }
            return Err(CompileError::new(
                expr.span,
                &format!("Undefined class: {}", class_name),
            ));
        };
        if let Some(visibility) = class_info.static_property_visibilities.get(property) {
            let declaring_class = class_info
                .static_property_declaring_classes
                .get(property)
                .map(String::as_str)
                .unwrap_or(class_name.as_str());
            if !self.can_access_member(declaring_class, visibility) {
                return Err(CompileError::new(
                    expr.span,
                    &format!(
                        "Cannot access {} static property: {}::{}",
                        Self::visibility_label(visibility),
                        class_name,
                        property
                    ),
                ));
            }
        }
        class_info
            .static_properties
            .iter()
            .find(|(name, _)| name == property)
            .map(|(_, ty)| ty.clone())
            .ok_or_else(|| {
                CompileError::new(
                    expr.span,
                    &format!("Undefined static property: {}::{}", class_name, property),
                )
            })
    }

    /// Resolves a static property receiver to its class name.
    ///
    /// `Named` returns the class directly. `Self_`/`Static` require a class
    /// context. `Parent` returns the parent of the current class.
    pub(crate) fn resolve_static_property_receiver(
        &self,
        receiver: &StaticReceiver,
        expr: &Expr,
    ) -> Result<String, CompileError> {
        // A receiver written `Box<int>::of()` names `Box` until instantiation renames
        // it, and this pass can run on a generic function's template body — which is
        // walked and then stripped, never instantiated.
        let receiver = &receiver.written_class_receiver();
        match receiver {
            // A generic receiver is instantiated into an ordinary named one before type checking;
            // a template has no class to reach through.
            StaticReceiver::Generic(_) => unreachable!(
                "StaticReceiver::Generic must be instantiated by generics::classes"
            ),
            StaticReceiver::Named(class_name) => Ok(class_name.as_str().to_string()),
            StaticReceiver::Dynamic(_) => Err(CompileError::new(
                expr.span,
                "Dynamic class access is not supported for a static property",
            )),
            StaticReceiver::Self_ => self.current_class.as_ref().cloned().ok_or_else(|| {
                CompileError::new(expr.span, "Cannot use self:: outside class method scope")
            }),
            StaticReceiver::Static => self.current_class.as_ref().cloned().ok_or_else(|| {
                CompileError::new(expr.span, "Cannot use static:: outside class method scope")
            }),
            StaticReceiver::Parent => {
                let current_class = self.current_class.as_ref().ok_or_else(|| {
                    CompileError::new(expr.span, "Cannot use parent:: outside class method scope")
                })?;
                let current_info = self.classes.get(current_class).ok_or_else(|| {
                    CompileError::new(expr.span, &format!("Undefined class: {}", current_class))
                })?;
                current_info.parent.as_ref().cloned().ok_or_else(|| {
                    CompileError::new(
                        expr.span,
                        &format!("Class {} has no parent class", current_class),
                    )
                })
            }
        }
    }

    /// Infers the type of `$this` inside a class method.
    ///
    /// Errors if called from a static method or outside a class context.
    /// Returns `PhpType::Object(current_class)` for valid contexts.
    pub(crate) fn infer_this_type(&mut self, expr: &Expr) -> Result<PhpType, CompileError> {
        if self.current_method_is_static {
            return Err(CompileError::new(
                expr.span,
                "Cannot use $this inside a static method",
            ));
        }
        if let Some(class_name) = &self.current_class {
            Ok(PhpType::Object(class_name.clone()))
        } else if self.closure_depth > 0 {
            // A non-static closure defined outside a class method may still use
            // `$this` when it is later bound to an object via `Closure::bind` /
            // `bindTo`. The bound class is unknown here, so `$this` is a
            // runtime-dispatched receiver (`Mixed`).
            Ok(PhpType::Mixed)
        } else {
            Err(CompileError::new(
                expr.span,
                "Cannot use $this outside of a class method",
            ))
        }
    }

    /// Infers the type of a `ptr_cast<T>()` expression.
    ///
    /// Validates the inner expression is a pointer type, normalizes the target
    /// type string, and returns `PhpType::Pointer(Some(normalized))`.
    pub(crate) fn infer_ptr_cast_type(
        &mut self,
        target_type: &str,
        inner: &Expr,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let inner_ty = self.infer_type(inner, env)?;
        self.ensure_pointer_type(&inner_ty, expr.span, "ptr_cast()")?;
        let normalized = self
            .normalize_pointer_target_type(target_type)
            .ok_or_else(|| {
                CompileError::new(
                    expr.span,
                    &format!("Unknown ptr_cast target type: {}", target_type),
                )
            })?;
        Ok(PhpType::Pointer(Some(normalized)))
    }
}


/// Whether a property receiver includes PHP null: exactly `Void`, or a union with a `Void`
/// member. Used to record nullable property reads for the post-typecheck tail-sinking veto.
fn receiver_type_is_nullable(ty: &PhpType) -> bool {
    match ty {
        PhpType::Void => true,
        PhpType::Union(members) => members.iter().any(|member| matches!(member, PhpType::Void)),
        _ => false,
    }
}
