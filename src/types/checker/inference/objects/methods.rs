//! Purpose:
//! Infers object methods expression types.
//! Validates class, method, constructor, property, and magic-access contracts against schema metadata.
//!
//! Called from:
//! - `crate::types::checker::inference::objects`
//!
//! Key details:
//! - Object inference depends on flattened class metadata, visibility, inheritance, and declared property types.

use std::collections::{HashMap, HashSet};

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, StaticReceiver, TypeExpr};
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::super::Checker;
use super::super::syntactic::wider_type_syntactic;

impl Checker {
    /// Returns `ArrayIterator` for `getIterator()` on an `ArrayObject` whose subtree can only
    /// return an `ArrayIterator`.
    ///
    /// PHP declares `ArrayObject::getIterator(): Iterator`, and so does the synthesized method,
    /// so a subclass may override it with that signature. The built-in body only ever returns
    /// the configured iterator class, which is `ArrayIterator` or a subclass, so a caller may
    /// rely on that: `$o->getIterator()->label()` then resolves through `ArrayIterator`'s
    /// descendants and dispatches on the runtime class. Every class below the receiver's must
    /// still use the built-in body or an override declared to return an `ArrayIterator`-family
    /// class (covariant, as releases before the `Iterator` declaration required), since any
    /// other override may return any `Iterator`; eval-declared subclasses are outside that
    /// closed-world scan. A declared return already in that family is kept, being narrower.
    fn array_object_iterator_return(
        &mut self,
        class_name: &str,
        method: &str,
        declared: &PhpType,
    ) -> Option<PhpType> {
        if php_symbol_key(method) != "getiterator" {
            return None;
        }
        if let PhpType::Object(name) = declared {
            if self.is_array_iterator_family(name) {
                return None;
            }
        }
        let class_name = class_name.trim_start_matches('\\');
        let subtree = self.class_and_descendants(class_name);
        let all_array_iterators = !subtree.is_empty()
            && subtree.iter().all(|name| {
                self.classes.get(name).is_some_and(|info| self.get_iterator_returns_array_iterator(info))
            });
        all_array_iterators.then(|| PhpType::Object("ArrayIterator".to_string()))
    }

    /// Returns true when the class's `getIterator()` is the built-in `ArrayObject` body or an
    /// override whose declared return type is `ArrayIterator` or a subclass.
    fn get_iterator_returns_array_iterator(&self, info: &crate::types::ClassInfo) -> bool {
        let builtin = info
            .method_impl_classes
            .get("getiterator")
            .is_some_and(|owner| owner.trim_start_matches('\\') == "ArrayObject");
        builtin
            || info.methods.get("getiterator").is_some_and(|sig| {
                sig.declared_return
                    && matches!(&sig.return_type, PhpType::Object(name) if self.is_array_iterator_family(name))
            })
    }

    /// Returns true for `ArrayIterator` and its subclasses.
    fn is_array_iterator_family(&self, class_name: &str) -> bool {
        let mut current = Some(class_name.trim_start_matches('\\').to_string());
        for _ in 0..=self.classes.len() {
            let Some(name) = current else { return false };
            if php_symbol_key(&name) == "arrayiterator" {
                return true;
            }
            current = self.classes.get(&name).and_then(|info| info.parent.clone());
        }
        false
    }

    /// Returns the resource-or-false shape of the inherited `ZipArchive` stream getters.
    ///
    /// The prelude implements `getStream*` in PHP over `fopen()`, but a method with no
    /// declared return type infers the codegen representation (`int|false`) and loses
    /// the stream resource kind that `feof()`/`fread()` require. PHP has no `resource`
    /// return type syntax to spell this, so the built-in class contract lives here.
    ///
    /// Applying it to a subclass override would be wrong: the parent declares no return
    /// type, so a subclass may legally narrow `getStream()` to `string` or another type.
    /// The special case therefore requires the selected method's declaring class to be
    /// `ZipArchive` itself; an inherited method still reports `ZipArchive` as its owner.
    fn zip_stream_method_return(&self, class_name: &str, method: &str) -> Option<PhpType> {
        let class_name = class_name.trim_start_matches('\\');
        let method_key = php_symbol_key(method);
        if !matches!(method_key.as_str(), "getstream" | "getstreamname" | "getstreamindex") {
            return None;
        }
        if !self.class_is_or_extends_zip_archive(class_name) {
            return None;
        }
        let declaring_class = self
            .classes
            .get(class_name)
            .and_then(|info| info.method_declaring_classes.get(&method_key))
            .map(String::as_str)
            .unwrap_or(class_name);
        if declaring_class != "ZipArchive" {
            return None;
        }
        Some(PhpType::Union(vec![PhpType::stream_resource(), PhpType::False]))
    }

    /// Returns whether a class is `ZipArchive` or one of its declared subclasses.
    ///
    /// The stream-getter return-shape contract has to cover subclasses too: an inherited
    /// `getStream*` on `class MyZip extends ZipArchive` would otherwise infer the codegen
    /// representation (`int|false`) and make `fread()`/`feof()` on it a type error.
    fn class_is_or_extends_zip_archive(&self, class_name: &str) -> bool {
        let mut current = Some(class_name);
        let mut depth = 0usize;
        while let Some(name) = current {
            if name == "ZipArchive" {
                return true;
            }
            if depth >= 64 {
                return false;
            }
            current = self.classes.get(name).and_then(|info| info.parent.as_deref());
            depth += 1;
        }
        false
    }

    /// Returns the class/interface name a method call dispatches on when the receiver's static
    /// type may be a PHPDoc generic instantiation (`Type<mixed>`).
    ///
    /// php-src ignores `@template` annotations, so a method call on a receiver typed by a
    /// PHPDoc-derived INTERFACE instantiation dispatches on the erased base interface — the
    /// native hint — exactly as `docblock_erased_slot_accepts` erases the slot side of the same
    /// relation. Without this, `$type->describe()` on a `Type<TKey>` parameter resolved to the
    /// phantom `Int` fallback: the instantiated name `Type<mixed>` is registered in neither the
    /// interface nor the class table, so the lookup missed and the call fell through to
    /// `Ok(PhpType::Int)`.
    ///
    /// Class instantiations keep per-instantiation storage layouts, so a class-typed receiver is
    /// NEVER erased here: it resolves under its own instantiated name, which monomorphization
    /// registers, and a native (non-PHPDoc) template keeps every check strict. The receiver name
    /// is returned unchanged unless the full instantiation name is unregistered and its base is
    /// a docblock-only interface template that is itself registered.
    fn method_dispatch_receiver_name<'a>(
        &self,
        receiver_name: &'a str,
    ) -> std::borrow::Cow<'a, str> {
        if !receiver_name.contains('<')
            || self.classes.contains_key(receiver_name)
            || self.interfaces.contains_key(receiver_name)
        {
            return std::borrow::Cow::Borrowed(receiver_name);
        }
        let Some(TypeExpr::GenericClass { name: base, .. }) =
            crate::generics::instantiated_type(receiver_name)
        else {
            return std::borrow::Cow::Borrowed(receiver_name);
        };
        let key = crate::generics::classes::template_key(base.as_str());
        let docblock_interface = self.class_templates.iter().any(|signature| {
            signature.key == key
                && !signature.is_class
                && !signature.type_params.is_empty()
                && signature
                    .type_params
                    .iter()
                    .all(|param| param.from_docblock)
        });
        if docblock_interface && self.interfaces.contains_key(base.as_str()) {
            std::borrow::Cow::Owned(base.as_str().to_string())
        } else {
            std::borrow::Cow::Borrowed(receiver_name)
        }
    }

    /// Infers the type of a method call expression (`$obj->method(...)`).
    ///
    /// Dispatches to `infer_method_call_on_class_type` for concrete `Object`
    /// types, `infer_method_call_on_interface_type` for interface types, and
    /// handles nullable union receivers. A `Mixed` or bare `object` receiver
    /// dispatches at runtime over the classes that declare the method, so its
    /// result is the union of those candidates' return types (see
    /// `mixed_receiver_method_return_type`). Other unhandled receiver types
    /// fall back to `PhpType::Int`.
    pub(crate) fn infer_method_call_type(
        &mut self,
        object: &Expr,
        method: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let obj_ty = self.infer_type(object, env)?;
        let class = match &obj_ty {
            PhpType::Object(name) if !name.is_empty() => Some(name.clone()),
            PhpType::Union(_) => self.union_single_object_class(&obj_ty),
            _ => None,
        };
        let description = class.map(|class| format!("Method {class}::{method}"))
            .unwrap_or_else(|| "Method call".to_string());
        self.require_valid_unresolved_call_argument_order(args, &description)?;
        self.record_member_receiver_type(expr.span, &obj_ty);
        if let PhpType::Object(class_name) = &obj_ty {
            // `$ffi->new()/type()/cast()` dispatch through `FFI::__call`, which is declared
            // `mixed`; the FFI-specific helpers still have statically known result types.
            if class_name.trim_start_matches('\\').eq_ignore_ascii_case("FFI") {
                if let Some(return_ty) = ffi_instance_helper_return(method) {
                    return Ok(return_ty);
                }
            }
            // php-src's CData object has no PHP methods at all: every method call raises
            // `Error: Object of type FFI\CData does not support method calls` when it
            // executes, so the call type is left open and EIR lowering emits the throw.
            // The prelude's internal dispatch is checked under the Internal source mode and
            // stays exempt.
            let ffi_cdata = class_name.trim_start_matches('\\').eq_ignore_ascii_case("FFI\\CData");
            if ffi_cdata
                && crate::strict_php::current_source_mode() != crate::source::SourceMode::Internal
            {
                return Ok(PhpType::Mixed);
            }
            if !class_name.is_empty() {
                if let Some(stream_type) = self.zip_stream_method_return(class_name, method) {
                    self.infer_method_call_on_class_type(class_name, method, args, expr, env)?;
                    return Ok(stream_type);
                }
                // A receiver typed by a PHPDoc generic interface instantiation (`Type<mixed>`)
                // dispatches on the erased base interface, as php-src ignores @template
                // annotations; a class-typed or native-template receiver keeps its own name.
                let dispatch_name = self.method_dispatch_receiver_name(class_name);
                let dispatch_name = dispatch_name.as_ref();
                if self.interfaces.contains_key(dispatch_name) {
                    return self
                        .infer_method_call_on_interface_type(dispatch_name, method, args, expr, env);
                }
                // A direct call on one concrete class may name a missing method: PHP raises
                // `Error: Call to undefined method ...` only when that call executes. The
                // closed-world scan in `infer_method_call_on_class_type` accepts the call when
                // a descendant provides the method or `__call`, and keeps the diagnostic for a
                // final class with no extension point.
                let previous = self.allow_undefined_method_calls;
                self.allow_undefined_method_calls = true;
                let result =
                    self.infer_method_call_on_class_type(dispatch_name, method, args, expr, env);
                self.allow_undefined_method_calls = previous;
                let return_ty = result?;
                if let Some(iterator_ty) =
                    self.array_object_iterator_return(class_name, method, &return_ty)
                {
                    return Ok(iterator_ty);
                }
                return Ok(self
                    .tracked_reflection_class_method_return_type(object, method)
                    .unwrap_or(return_ty));
            }
            // An empty class name is the `object` type hint: fall through to the generic
            // mixed-receiver handling below so it keeps the candidate union instead of the
            // historical `Int` fallback, which coerced boxed results to `0`.
        }
        // Method calls on a union object type are allowed when the union has a
        // single object class. `?Foo` / `Foo|null` faults on a null receiver as in
        // PHP; `Foo|false` (and other object-plus-scalar unions) dispatch on the
        // runtime class id and fault when the value is not an object. Either way
        // the checker surfaces the method's return type so callers can chain.
        if let PhpType::Union(_) = &obj_ty {
            let class_name = self.union_single_object_class(&obj_ty).or_else(|| {
                self.nullsafe_object_receiver(&obj_ty, expr, "method call")
                    .ok()
                    .flatten()
                    .map(|(name, _nullable)| name)
            });
            if let Some(class_name) = class_name {
                if self.interfaces.contains_key(&class_name) {
                    return self.infer_method_call_on_interface_type(
                        &class_name,
                        method,
                        args,
                        expr,
                        env,
                    );
                }
                if let Some(stream_type) = self.zip_stream_method_return(&class_name, method) {
                    self.infer_method_call_on_class_type(&class_name, method, args, expr, env)?;
                    return Ok(stream_type);
                }
                // `?ArrayIterator` (a nullable `getIterator()` result) may name a method only its
                // configured iterator subclass declares, as on the non-nullable receiver path.
                let previous = self.allow_undefined_method_calls;
                if self.is_array_iterator_family(&class_name) {
                    self.allow_undefined_method_calls = true;
                }
                let result =
                    self.infer_method_call_on_class_type(&class_name, method, args, expr, env);
                self.allow_undefined_method_calls = previous;
                let return_ty = result?;
                if let Some(iterator_ty) =
                    self.array_object_iterator_return(&class_name, method, &return_ty)
                {
                    return Ok(iterator_ty);
                }
                return Ok(self
                    .tracked_reflection_class_method_return_type(object, method)
                    .unwrap_or(return_ty));
            }
            // Union of two or more distinct object classes (`A|B`, `A|B|false`):
            // the method must exist on every object member; codegen dispatches on
            // the runtime class id and the result is the union of each member's
            // return type. A non-object runtime value faults like PHP.
            let object_classes = self.union_object_classes(&obj_ty);
            if object_classes.len() >= 2 {
                let mut return_types = Vec::with_capacity(object_classes.len());
                for class_name in &object_classes {
                    let return_ty = if self.interfaces.contains_key(class_name) {
                        self.infer_method_call_on_interface_type(class_name, method, args, expr, env)?
                    } else {
                        self.infer_method_call_on_class_type(class_name, method, args, expr, env)?
                    };
                    return_types.push(return_ty);
                }
                return Ok(self.normalize_union_type(return_types));
            }
            // No object class at all: re-run the strict check to surface its
            // diagnostic.
            self.nullsafe_object_receiver(&obj_ty, expr, "method call")?;
        }
        // Closure rebinding methods on a callable receiver. `bindTo` rebinds
        // `$this` and returns a new closure; `call` binds `$this` and invokes the
        // closure in one step, returning its result. `$scope` is accepted and
        // ignored (visibility is resolved at compile time).
        // A declared `callable` may hold an invokable object with its own `bindTo()` / `call()`,
        // so those methods are dispatched at run time and their result is untyped.
        if obj_ty == PhpType::DeclaredCallable
            && matches!(php_symbol_key(method).as_str(), "bindto" | "call")
        {
            for arg in args {
                self.infer_type(arg, env)?;
            }
            return Ok(PhpType::Mixed);
        }
        if obj_ty.is_callable_like() {
            match php_symbol_key(method).as_str() {
                "bindto" => {
                    for arg in args {
                        self.infer_type(arg, env)?;
                    }
                    return Ok(PhpType::Callable);
                }
                "call" | "__invoke" => {
                    // `call` and `__invoke` invoke the receiver closure, whose
                    // signature is not resolvable here, so the arguments are conservatively
                    // reference-aliased. (`bindTo` above only rebinds `$this`; it invokes
                    // nothing, so its arguments are ordinary by-value reads.)
                    self.record_unresolved_callee_argument_aliases(args);
                    for arg in args {
                        self.infer_type(arg, env)?;
                    }
                    return Ok(PhpType::Mixed);
                }
                _ => {}
            }
        }
        // A method call on a `mixed` or bare `object` receiver dispatches on the
        // runtime class id over exactly the classes that declare the method (see
        // `mixed_method_candidates` / `lower_mixed_method_call` and the
        // Mixed-receiver method emission in `ir_lower::program`). The static
        // result is therefore the union of those candidates' return types. When
        // they all agree on one type, codegen stores the call result raw (no
        // boxing), so the precise type is correct; when they differ it is a
        // union, which codegen boxes like the two-class union dispatch. Returning
        // the historical `Int` fallback here instead made an *inferred* function
        // return type silently coerce a boxed result: an un-annotated
        // `function f($x) { return $x->name(); }` rendered the returned string as
        // `0`. With no declaring class the runtime would fatal, so `mixed` is the
        // safe static result.
        if matches!(&obj_ty, PhpType::Mixed)
            || matches!(&obj_ty, PhpType::Object(class) if class.is_empty())
        {
            // A Reflection owner is one of those candidates, so the `getAttributes()` flag guard
            // applies here as well — without this the call answers with exact-name matches only,
            // which is the silent subset the guard exists to prevent.
            self.reject_unsupported_reflection_attribute_filter_flags(
                None,
                &php_symbol_key(method),
                args,
                expr.span,
            )?;
            // The callee is picked from the runtime class id over every candidate that declares
            // the method, so no single parameter list governs the arguments: any candidate's
            // by-reference parameter would alias the local behind them.
            self.record_unresolved_callee_argument_aliases(args);
            return Ok(self
                .mixed_receiver_method_return_type(method, args.len())
                .unwrap_or(PhpType::Mixed));
        }
        self.record_unresolved_callee_argument_aliases(args);
        Ok(PhpType::Int)
    }

    /// Computes the static return type of a method call on a `mixed` receiver as
    /// the normalized union of the declared return types of every class that
    /// declares `method` with a matching arity. This mirrors the runtime
    /// candidate set used by `mixed_method_candidates` in codegen, so the
    /// inferred type stays consistent with how each candidate branch stores its
    /// result. Falls back to the name-only candidate set when arity filtering
    /// finds nothing (e.g. methods with default parameters), and returns `None`
    /// when no class declares the method at all.
    fn mixed_receiver_method_return_type(&self, method: &str, arg_count: usize) -> Option<PhpType> {
        let method_key = php_symbol_key(method);
        if method_key == "__invoke" { return Some(PhpType::Mixed); }
        // A constructor parameter with no type hint is `mixed`, yet `$ffi->new()` must keep
        // the FFI helper result so a property initialized from it stays CData-typed. The
        // FFI class exists only in programs that use ext/ffi, and these names are its
        // documented instance helpers.
        if self.classes.contains_key("FFI") {
            if let Some(ty) = ffi_instance_helper_return(method) {
                return Some(ty);
            }
        }
        let mut arity_matched: Vec<PhpType> = Vec::new();
        let mut any_matched: Vec<PhpType> = Vec::new();
        for class_info in self.classes.values() {
            if !class_info.methods.contains_key(&method_key) && class_info.methods.contains_key("__call") {
                return Some(PhpType::Mixed);
            }
            let Some(sig) = class_info.methods.get(&method_key) else {
                continue;
            };
            let ty = sig.return_type.clone();
            if !any_matched.contains(&ty) {
                any_matched.push(ty.clone());
            }
            if sig.params.len() == arg_count && !arity_matched.contains(&ty) {
                arity_matched.push(ty);
            }
        }
        let candidates = if arity_matched.is_empty() {
            any_matched
        } else {
            arity_matched
        };
        if candidates.is_empty() {
            None
        } else {
            Some(self.normalize_union_type(candidates))
        }
    }

    /// Returns a concrete reflected object type for tracked `ReflectionClass` construction helpers.
    fn tracked_reflection_class_method_return_type(
        &self,
        object: &Expr,
        method: &str,
    ) -> Option<PhpType> {
        let ExprKind::Variable(name) = &object.kind else {
            return None;
        };
        let reflected_class = self.reflection_class_targets.get(name)?;
        match php_symbol_key(method).as_str() {
            "newinstance" | "newinstanceargs" | "newinstancewithoutconstructor" => {
                Some(PhpType::Object(reflected_class.clone()))
            }
            _ => None,
        }
    }

    /// Infers the type of a nullsafe method call expression (`$obj?->method(...)`).
    ///
    /// Returns `PhpType::Void` for invalid receivers. For valid nullable object
    /// unions, returns a union of the method's return type with `void`.
    pub(crate) fn infer_nullsafe_method_call_type(
        &mut self,
        object: &Expr,
        method: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.require_valid_unresolved_call_argument_order(args, "Nullsafe method call")?;
        let obj_ty = self.infer_type(object, env)?;
        self.record_member_receiver_type(expr.span, &obj_ty);
        // Receivers the object-or-null proof already accepts (a plain object, a single
        // nullable object class) keep their exact per-class inference below; the boxed
        // fallback only fires for receivers that proof refuses.
        let precise = self.nullsafe_object_receiver(&obj_ty, expr, "method call");
        if precise.is_err() {
            // A receiver whose codegen representation is a boxed `Mixed` cell is a runtime
            // dynamic dispatch, not a compile-time error. php-src compiles `$value?->method()`
            // on any expression: a null receiver short-circuits to null, an object dispatches
            // on its runtime class, and a non-object, non-null value raises `Error: Call to a
            // member function <m>() on <type>` (verified against php-cli 8.5.10). The nullsafe
            // chain lowering already emits the runtime null check for a boxed receiver
            // (`guard_nullsafe_chain_receiver` in `ir_lower/expr/nullsafe_chain.rs`), and the
            // call itself lowers through the same runtime class-id dispatch a plain `->` call
            // on `mixed` uses (`lower_mixed_method_call`), which answers php-src's exact
            // diagnostics. Refusing these receivers only rejects programs PHP runs fine; the
            // result is nullable because the null receiver short-circuits to null. Raw
            // `Callable`/`DeclaredCallable` descriptor representations stay refused: they are
            // not boxed cells the tag dispatch can read. This also keeps chained nullsafe hops
            // working, since a previous hop's result (e.g. `string|null`) boxes to `Mixed`.
            let raw_descriptor = matches!(obj_ty, PhpType::Callable | PhpType::DeclaredCallable);
            if !raw_descriptor && obj_ty.codegen_repr() == PhpType::Mixed {
                // A union of two or more object classes (with optional null) dispatches per
                // member class, mirroring the plain `->` path: the method must exist on every
                // object member and the result is the union of each member's return type.
                if let PhpType::Union(members) = &obj_ty {
                    let object_classes = self.union_object_classes(&obj_ty);
                    let only_objects_or_null = members
                        .iter()
                        .all(|member| matches!(member, PhpType::Object(_) | PhpType::Void | PhpType::Never));
                    if object_classes.len() >= 2 && only_objects_or_null {
                        let nullable = members.iter().any(|member| matches!(member, PhpType::Void));
                        let mut return_types = Vec::with_capacity(object_classes.len());
                        for class_name in &object_classes {
                            let return_ty = if self.interfaces.contains_key(class_name) {
                                self.infer_method_call_on_interface_type(class_name, method, args, expr, env)?
                            } else {
                                self.infer_method_call_on_class_type(class_name, method, args, expr, env)?
                            };
                            return_types.push(return_ty);
                        }
                        let merged = self.normalize_union_type(return_types);
                        return Ok(if nullable {
                            self.normalize_union_type(vec![merged, PhpType::Void])
                        } else {
                            merged
                        });
                    }
                }
                // Bare `mixed` and boxed scalar unions dispatch over every candidate class
                // that declares the method.
                self.reject_unsupported_reflection_attribute_filter_flags(
                    None,
                    &php_symbol_key(method),
                    args,
                    expr.span,
                )?;
                // The callee is picked from the runtime class id over every candidate that
                // declares the method, so no single parameter list governs the arguments.
                self.record_unresolved_callee_argument_aliases(args);
                let return_ty = self
                    .mixed_receiver_method_return_type(method, args.len())
                    .unwrap_or(PhpType::Mixed);
                return Ok(self.normalize_union_type(vec![return_ty, PhpType::Void]));
            }
        }
        let Some((class_name, nullable)) = precise? else {
            return Ok(PhpType::Void);
        };
        if class_name.trim_start_matches('\\').eq_ignore_ascii_case("FFI\\CData")
            && crate::strict_php::current_source_mode() != crate::source::SourceMode::Internal
        {
            let return_ty = if nullable {
                self.normalize_union_type(vec![PhpType::Mixed, PhpType::Void])
            } else {
                PhpType::Mixed
            };
            return Ok(return_ty);
        }
        let return_ty = if self.interfaces.contains_key(&class_name) {
            self.infer_method_call_on_interface_type(&class_name, method, args, expr, env)?
        } else if let Some(stream_type) = self.zip_stream_method_return(&class_name, method) {
            self.infer_method_call_on_class_type(&class_name, method, args, expr, env)?;
            stream_type
        } else {
            // As on the other receiver paths, an `ArrayIterator` (a `getIterator()` result) may
            // name a method only its configured iterator subclass declares.
            let previous = self.allow_undefined_method_calls;
            if self.is_array_iterator_family(&class_name) {
                self.allow_undefined_method_calls = true;
            }
            let result =
                self.infer_method_call_on_class_type(&class_name, method, args, expr, env);
            self.allow_undefined_method_calls = previous;
            let declared = result?;
            self.array_object_iterator_return(&class_name, method, &declared)
                .unwrap_or(declared)
        };
        if nullable {
            Ok(self.normalize_union_type(vec![return_ty, PhpType::Void]))
        } else {
            Ok(return_ty)
        }
    }

    /// Infers `$obj?->$method(...)` when the method name is known only at runtime.
    ///
    /// The receiver must still be an object-or-null like other nullsafe member
    /// accesses. The dynamic target prevents method signature validation, so the
    /// return type is `Mixed`; method-name and argument expressions are inferred
    /// only when the receiver is not statically null.
    pub(crate) fn infer_nullsafe_dynamic_method_call_type(
        &mut self,
        object: &Expr,
        method: &Expr,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.require_valid_unresolved_call_argument_order(args, "Dynamic method call")?;
        let obj_ty = self.infer_type(object, env)?;
        // The dynamic form keeps the object-or-null receiver proof: unlike the named
        // call, a runtime method name on a boxed receiver lowers through the dynamic
        // dispatch, whose unresolved-target path does not reproduce php-src's
        // `Call to undefined method` diagnostic (verified by probe: it faults with
        // "callable array did not resolve to an invokable target"), so relaxing it
        // would trade a compile error for a runtime miscompile.
        let Some((_class_name, _nullable)) =
            self.nullsafe_object_receiver(&obj_ty, expr, "method call")?
        else {
            return Ok(PhpType::Void);
        };
        // A runtime method name resolves no signature, so the arguments are conservatively
        // reference-aliased — see `Checker::record_unresolved_callee_argument_aliases`.
        self.record_unresolved_callee_argument_aliases(args);
        self.infer_type(method, env)?;
        for arg in args {
            self.infer_type(arg, env)?;
        }
        Ok(PhpType::Mixed)
    }

    /// Returns a method signature from a registered instantiation of a PHPDoc-only generic
    /// interface template family, for when the bare template name is an empty shell.
    ///
    /// php-src ignores `@template` annotations, so the bare template interface carries no
    /// methods of its own — they live on the spliced instantiations (`Type<string>`), each
    /// holding the same erased native signature. A method call on a receiver typed by the bare
    /// template name, or by an unregistered instantiation of it, therefore reads its signature
    /// from any registered family member. This pairs with `method_dispatch_receiver_name`,
    /// which erases the receiver to the base name; without it the erased lookup missed the empty
    /// shell and reported `Undefined method` (or fell through to the phantom `Int`).
    ///
    /// Gated on the template being PHPDoc-only and an interface: class instantiations keep
    /// per-instantiation storage layouts, and native (non-PHPDoc) templates keep every check
    /// strict, so neither is erased here. Returns `None` when the name is not such a template or
    /// no registered family member declares the method, leaving the caller's `Undefined method`
    /// diagnostic intact. Family members are tried in sorted order so the choice is deterministic;
    /// every member holds the same erased signature, so the choice does not change the result.
    fn docblock_interface_family_method_sig(
        &self,
        interface_name: &str,
        method_key: &str,
    ) -> Option<FunctionSig> {
        let key = crate::generics::classes::template_key(interface_name);
        let docblock_interface = self.class_templates.iter().any(|signature| {
            signature.key == key
                && !signature.is_class
                && !signature.type_params.is_empty()
                && signature
                    .type_params
                    .iter()
                    .all(|param| param.from_docblock)
        });
        if !docblock_interface {
            return None;
        }
        let mut family: Vec<&String> = self
            .interfaces
            .keys()
            .filter(|name| {
                if name.as_str() == interface_name {
                    return false;
                }
                let Some(TypeExpr::GenericClass { name: base, .. }) =
                    crate::generics::instantiated_type(name.as_str())
                else {
                    return false;
                };
                crate::generics::classes::template_key(base.as_str()) == key
            })
            .collect();
        family.sort();
        for name in family {
            if let Some(sig) = self
                .interfaces
                .get(name)
                .and_then(|info| info.methods.get(method_key))
            {
                return Some(sig.clone());
            }
        }
        None
    }

    /// Infers the type of a method call on an interface type.
    ///
    /// Looks up the method in the interface schema, validates arguments via
    /// `normalize_named_call_args` and `check_known_callable_call`, and
    /// returns the declared return type.
    pub(crate) fn infer_method_call_on_interface_type(
        &mut self,
        interface_name: &str,
        method: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let method_key = php_symbol_key(method);
        let sig = self
            .interfaces
            .get(interface_name)
            .and_then(|interface_info| interface_info.methods.get(&method_key))
            .cloned()
            // A PHPDoc-only generic interface template is an empty shell under its bare name;
            // its erased native method signatures live on the spliced family instantiations.
            .or_else(|| self.docblock_interface_family_method_sig(interface_name, &method_key))
            .ok_or_else(|| {
                CompileError::new(
                    expr.span,
                    &format!("Undefined method: {}::{}", interface_name, method),
                )
            })?;
        // The interface governs shared calls; enum-specific extensions are allowed when
        // any concrete signature accepts them. The selected runtime branch owns binding.
        let mut implementations: Vec<_> = self.classes.iter()
            .filter(|(_, info)| info.interfaces.iter().any(|name| name == interface_name))
            .map(|(name, info)| (name.clone(), info.methods.get(&method_key).cloned()))
            .collect();
        implementations.sort_by(|left, right| left.0.cmp(&right.0));
        if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)))
            && crate::types::call_args::expand_planned_positional_spreads(args).is_none()
        {
            // Runtime enum unpacks can retain named tail keys, even when the
            // interface also has ordinary class implementations. Recheck enum
            // bodies against boxed collectors without changing source element hints.
            for (name, _) in &implementations {
                if self.enums.contains_key(name) {
                    self.promote_descriptor_variadic_container_for_method(name, &method_key, false);
                }
            }
        }
        if !implementations.is_empty()
            && implementations.iter().all(|(name, _)| self.enums.contains_key(name))
        {
            let shared = self.check_user_declared_call(
                &sig, args, expr.span, env,
                &format!("Method {interface_name}::{method}"), interface_name,
            );
            if let Err(shared_error) = shared {
                let mut accepted = false;
                let mut missing = false;
                let mut runtime_shortage = false;
                let mut satisfiable_error = None;
                for (name, implementation) in implementations {
                    let Some(implementation) = implementation else {
                        // Schema validation already recorded the missing contract. Continue
                        // collecting diagnostics without turning that error into a panic.
                        missing = true;
                        continue;
                    };
                    // Final enum dispatch diagnoses omissions in the selected branch,
                    // including named slots and defaults before a later required parameter.
                    let binding = crate::types::call_args::required_argument_binding_signature(&implementation);
                    let (shortage, satisfiable) = match crate::types::call_args::plan_call_args(
                        &binding, args, expr.span, false, true,
                    ) {
                        Ok(plan) => {
                            let shortage = plan.statically_missing_positionals(&implementation).is_some();
                            (shortage, !shortage)
                        }
                        Err(crate::types::call_args::CallArgPlanError::MissingRequired { .. }) => (true, false),
                        Err(_) => (false, false),
                    };
                    runtime_shortage |= shortage;
                    match self.check_user_declared_call(
                        &implementation, args, expr.span, env,
                        &format!("Method {name}::{method}"), &name,
                    ) {
                        Ok(_) => { accepted = true; break; }
                        Err(error) if satisfiable && satisfiable_error.is_none() => {
                            satisfiable_error = Some(error);
                        }
                        Err(_) => {}
                    }
                }
                if !accepted && !missing {
                    if let Some(error) = satisfiable_error { return Err(error); }
                    if !runtime_shortage { return Err(shared_error); }
                    // Deferring binding must not skip validation of the caller's source
                    // expressions when a missing slot made every signature check stop early.
                    for arg in args { self.infer_type(arg, env)?; }
                }
            }
        } else {
            self.check_user_declared_call(
                &sig, args, expr.span, env,
                &format!("Method {}::{}", interface_name, method), interface_name,
            )?;
        }
        let late_static_return = self.instance_method_late_static_return(interface_name, &method_key);
        match late_static_return {
            Some(return_type) => self.resolve_late_static_return_type_hint(
                &return_type,
                interface_name,
                expr.span,
            ),
            None => Ok(sig.return_type),
        }
    }

    /// Infers the type of a method call on a class type.
    ///
    /// Looks up the method in the class schema, checks deprecation warnings,
    /// validates visibility, normalizes named arguments, validates the
    /// callable signature, and updates the method's parameter types from
    /// argument types (for local type inference). Handles `__call` magic
    /// methods and falls back to `PhpType::Int`.
    pub(crate) fn infer_method_call_on_class_type(
        &mut self,
        class_name: &str,
        method: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.infer_method_call_on_class_type_with_options(
            class_name, method, args, expr, env, false,
        )
    }

    /// Infers a class method call for descriptor-backed callback paths that can
    /// preserve by-reference spread arguments through runtime invoker metadata.
    pub(crate) fn infer_method_call_on_class_type_allowing_by_ref_spread(
        &mut self,
        class_name: &str,
        method: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.infer_method_call_on_class_type_with_options(class_name, method, args, expr, env, true)
    }

    /// Normalizes method arguments under the lowering contract selected by the call surface.
    ///
    /// Descriptor invocations keep dynamic spread sources for their runtime key walk. Ordinary
    /// method calls retain the array-only planner, so accepting a Traversable here cannot widen
    /// direct `$object->method(...$source)` semantics.
    fn normalize_method_call_args_with_options(
        &self,
        sig: &FunctionSig,
        args: &[Expr],
        span: crate::span::Span,
        callee_desc: &str,
        env: &TypeEnv,
        descriptor_invocation: bool,
    ) -> Result<Vec<Expr>, CompileError> {
        if descriptor_invocation {
            Ok(self
                .plan_descriptor_call_args(sig, args, span, callee_desc)?
                .normalized_args())
        } else {
            self.normalize_named_call_args(sig, args, span, callee_desc, env)
        }
    }

    /// Shared implementation for class method call inference.
    fn infer_method_call_on_class_type_with_options(
        &mut self,
        class_name: &str,
        method: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
        allow_by_ref_spread: bool,
    ) -> Result<PhpType, CompileError> {
        self.require_valid_unresolved_call_argument_order(args, &format!("Method {class_name}::{method}"))?;
        let method_key = php_symbol_key(method);
        if self.enums.contains_key(class_name)
            && args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)))
            && crate::types::call_args::expand_planned_positional_spreads(args).is_none()
        {
            // Concrete and nullsafe enum calls share the selected runtime binder.
            // Its boxed collector must also be the layout the method body reads.
            self.promote_descriptor_variadic_container_for_method(class_name, &method_key, false);
        }
        self.reject_unsupported_reflection_attribute_filter_flags(
            Some(class_name),
            &method_key,
            args,
            expr.span,
        )?;
        let late_static_return_type = self
            .instance_method_late_static_return(class_name, &method_key)
            .map(|return_type| {
                self.resolve_late_static_return_type_hint(&return_type, class_name, expr.span)
            })
            .transpose()?;
        let mut normalized_args = args.to_vec();
        let mut magic_return_ty = None;
        let mut magic_original_args = None;
        if let Some(class_info) = self.classes.get(class_name) {
            let static_method_call = !class_info.methods.contains_key(&method_key)
                && class_info.static_methods.contains_key(&method_key);
            if let Some(sig) = class_info
                .methods
                .get(&method_key)
                .or_else(|| class_info.static_methods.get(&method_key))
            {
                if let Some(reason) = sig.deprecation.clone() {
                    let message = if reason.is_empty() {
                        format!("Call to deprecated method: {}::{}()", class_name, method)
                    } else {
                        format!(
                            "Call to deprecated method: {}::{}() — {}",
                            class_name, method, reason
                        )
                    };
                    self.warnings
                        .push(crate::errors::CompileWarning::new(expr.span, &message));
                }
                let uri_destructor = method_key == "__destruct"
                    && crate::uri_prelude::is_internal_uri_class(class_name);
                if uri_destructor {
                    // php-src's internal URI classes own a native handle and do not expose a
                    // callable `__destruct`; a direct call reports the ordinary undefined-method
                    // Error. Our prelude still declares one so automatic cleanup runs.
                    let scope = self.current_loop_storage_scope.clone();
                    crate::types::checker::record_throw_access_site(
                        &mut self.throw_access_sites,
                        &scope,
                        expr.span,
                        crate::types::ThrowAccessInfo {
                            span: expr.span,
                            kind: crate::types::ThrowAccessKind::UndefinedMethod {
                                class_name: class_name.to_string(),
                                method: method.to_string(),
                            },
                        },
                    );
                } else if let Some(visibility) = class_info
                    .method_visibilities
                    .get(&method_key)
                    .or_else(|| class_info.static_method_visibilities.get(&method_key))
                {
                    let declaring_class = class_info
                        .method_declaring_classes
                        .get(&method_key)
                        .or_else(|| class_info.static_method_declaring_classes.get(&method_key))
                        .map(String::as_str)
                        .unwrap_or(class_name);
                    if !self.can_access_member(declaring_class, visibility)
                        && !self.can_access_pdo_prelude_internal_method(class_name, &method_key)
                        && !self.can_access_mysqli_prelude_internal_method(class_name, &method_key)
                    {
                        // PHP raises this as a catchable `Error` at runtime instead of a
                        // compile-time rejection. Record the throw site so EIR lowering
                        // emits the throw sequence, and continue with the declared return
                        // type so later passes stay type-consistent.
                        let scope = self.current_loop_storage_scope.clone();
                        crate::types::checker::record_throw_access_site(
                            &mut self.throw_access_sites,
                            &scope,
                            expr.span,
                            crate::types::ThrowAccessInfo {
                                span: expr.span,
                                kind: crate::types::ThrowAccessKind::PrivateMethod {
                                    visibility: match visibility {
                                        crate::parser::ast::Visibility::Private => {
                                            "private".to_string()
                                        }
                                        crate::parser::ast::Visibility::Protected => {
                                            "protected".to_string()
                                        }
                                        _ => "private".to_string(),
                                    },
                                    class_name: class_name.to_string(),
                                    method: method.to_string(),
                                },
                            },
                        );
                        return Ok(late_static_return_type
                            .clone()
                            .unwrap_or_else(|| sig.return_type.clone()));
                    }
                }
                let declared_flags =
                    Self::declared_method_param_flags(class_info, &method_key, false);
                let mut effective_sig =
                    Self::callable_sig_for_declared_params(sig, &declared_flags);
                if method_key == "__call" {
                    Self::relax_magic_call_validation_sig(&mut effective_sig);
                }
                normalized_args = self.normalize_method_call_args_with_options(
                    &effective_sig,
                    args,
                    expr.span,
                    &format!("Method {}::{}", class_name, method),
                    env,
                    allow_by_ref_spread,
                )?;
                // PHP runs the implementation the receiver's runtime class selects.
                self.check_late_bound_method_call(
                    &effective_sig,
                    args,
                    expr.span,
                    env,
                    &format!("Method {}::{}", class_name, method),
                    class_name,
                    &method_key,
                    allow_by_ref_spread,
                )?;
                // `$object->staticMethod()` is the static surface called through an object:
                // its return type comes from the static signature, not the instance table.
                if static_method_call {
                    return Ok(late_static_return_type
                        .clone()
                        .unwrap_or_else(|| effective_sig.return_type.clone()));
                }
            } else if let Some(sig) = class_info.methods.get("__call") {
                let magic_args = Self::magic_call_args(method, args, expr.span);
                let declared_flags = Self::declared_method_param_flags(class_info, "__call", false);
                let mut effective_sig =
                    Self::callable_sig_for_declared_params(sig, &declared_flags);
                Self::relax_magic_call_validation_sig(&mut effective_sig);
                normalized_args = self.normalize_method_call_args_with_options(
                    &effective_sig,
                    &magic_args,
                    expr.span,
                    &format!("Method {}::__call", class_name),
                    env,
                    allow_by_ref_spread,
                )?;
                if allow_by_ref_spread {
                    self.check_user_declared_call_allowing_by_ref_spread(
                        &effective_sig,
                        &magic_args,
                        expr.span,
                        env,
                        &format!("Method {}::__call", class_name),
                        class_name,
                    )?;
                } else {
                    self.check_user_declared_call(
                        &effective_sig,
                        &normalized_args,
                        expr.span,
                        env,
                        &format!("Method {}::__call", class_name),
                        class_name,
                    )?;
                }
                magic_return_ty = Some(effective_sig.return_type.clone());
                magic_original_args = Some(args.to_vec());
            } else if let Some(return_ty) =
                self.infer_generic_method_call(class_name, method, args, expr, env)?
            {
                // A generic method has no signature, so every lookup above has already missed.
                // It is resolved here, one round before its instantiation exists.
                return Ok(return_ty);
            } else {
                // Internal classes keep the diagnostic, except the `ArrayIterator` family:
                // its synthesized bodies use ordinary dispatch, and `getIterator()` hands it out
                // for subclasses that add methods (`$o->getIterator()->label()`).
                if self.allow_undefined_method_calls
                    && (!self.classes.get(class_name).is_some_and(|info| info.is_internal)
                        || self.is_array_iterator_family(class_name))
                {
                    let descendants = self.class_and_descendants(class_name);
                    let method_override = descendants.iter().any(|descendant| {
                        self.classes.get(descendant).is_some_and(|info| {
                            info.methods.contains_key(&method_key)
                        })
                    });
                    let descendant_call = descendants.iter().any(|descendant| {
                        self.classes.get(descendant).is_some_and(|info| {
                            info.methods.contains_key("__call")
                        })
                    });
                    if method_override || descendant_call {
                        // Lowering boxes the receiver and dispatches on its runtime class id.
                        // A concrete descendant override is the candidate shape it emits; a
                        // descendant `__call` is synthesized at the same boundary.
                        return Ok(PhpType::Mixed);
                    }
                    // A non-final class can be extended by code the closed-world scan did not
                    // see; PHP accepts the uncalled body and raises at run time if it executes.
                    // A final class has no such extension point, so keep the compile-time
                    // diagnostic that rejects unsupported final testing helpers.
                    if self.classes.get(class_name).is_some_and(|info| !info.is_final) {
                        return Ok(PhpType::Mixed);
                    }
                }
                return Err(CompileError::new(
                    expr.span,
                    &format!("Undefined method: {}::{}", class_name, method),
                ));
            }
        }
        if let Some(return_ty) = magic_return_ty {
            if let Some(args) = magic_original_args {
                self.specialize_magic_call_signature(
                    class_name,
                    &args,
                    env,
                    allow_by_ref_spread,
                )?;
            }
            return Ok(return_ty);
        }
        let mut arg_types = Vec::new();
        for arg in &normalized_args {
            arg_types.push(if allow_by_ref_spread {
                self.infer_descriptor_call_arg_type(arg, env)?
            } else {
                self.infer_type(arg, env)?
            });
        }

        let impl_class_name = self
            .classes
            .get(class_name)
            .and_then(|class_info| class_info.method_impl_classes.get(&method_key))
            .cloned()
            .unwrap_or_else(|| class_name.to_string());
        let declared_flags = self
            .classes
            .get(&impl_class_name)
            .map(|class_info| Self::declared_method_param_flags(class_info, &method_key, false))
            .unwrap_or_default();
        if let Some(class_info) = self.classes.get_mut(&impl_class_name) {
            if let Some(sig) = class_info.methods.get_mut(&method_key) {
                let regular_param_count = if sig.variadic.is_some() {
                    sig.params.len().saturating_sub(1)
                } else {
                    sig.params.len()
                };
                for (i, arg_ty) in arg_types.iter().enumerate() {
                    if i < regular_param_count
                        && declared_flags.get(i).copied().unwrap_or(false)
                        && !Self::method_array_param_keeps_generic_shape(
                            &impl_class_name,
                            &method_key,
                        )
                        && Self::sharpens_to_call_site_array(sig, i)
                        && matches!(arg_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
                    {
                        // Sharpen a declared generic `array` parameter to the call-site array
                        // shape so method `array` params keep their associative shape, matching
                        // how free-function `array` parameters are specialized (issue #406).
                        sig.params[i].1 =
                            Self::specialize_generic_array_param_hint(&sig.params[i].1, arg_ty);
                    }
                    if i < regular_param_count
                        && !declared_flags.get(i).copied().unwrap_or(false)
                        && !self.interface_method_boxed_params.contains(&(
                            format!("{}::{}", impl_class_name, method_key), i,
                        ))
                        && !matches!(*arg_ty, PhpType::Void | PhpType::Never)
                    {
                        let key = (format!("{}::{}", impl_class_name, method_key), i);
                        let seen = self.param_specialization_seen.contains(&key);
                        if sig.params[i].1 == PhpType::Int && !seen {
                            self.param_specialization_seen.insert(key);
                            sig.params[i].1 = arg_ty.clone();
                        } else {
                            sig.params[i].1 = Self::union_param_type(&sig.params[i].1, arg_ty);
                        }
                    }
                }
                let variadic_is_declared = declared_flags
                    .get(regular_param_count)
                    .copied()
                    .unwrap_or(false);
                if !variadic_is_declared
                    && method_variadic_tail_needs_iterable(
                        &normalized_args,
                        sig,
                        regular_param_count,
                        env,
                    )
                    && !method_variadic_param_is_by_ref(sig)
                {
                    if let Some((_, variadic_ty)) = sig.params.last_mut() {
                        *variadic_ty = PhpType::Iterable;
                    }
                } else if !variadic_is_declared
                    && sig.variadic.is_some()
                    && arg_types.len() > regular_param_count
                    && !method_variadic_param_is_by_ref(sig)
                    // A declared element type on the variadic (`mixed ...$xs`, `int ...$xs`) is
                    // the contract, exactly like a declared regular parameter above: call-site
                    // arguments are validated against it and must never narrow it. Without this
                    // guard `mixed ...$xs` was rewritten to the widened argument type, and a
                    // later checker pass then rejected the very call that produced it.
                    && !declared_flags.get(regular_param_count).copied().unwrap_or(false)
                {
                    let mut elem_ty = arg_types[regular_param_count].clone();
                    for arg_ty in arg_types.iter().skip(regular_param_count + 1) {
                        elem_ty = wider_type_syntactic(&elem_ty, arg_ty);
                    }
                    if let Some((_, PhpType::Array(existing_elem_ty))) = sig.params.last_mut() {
                        **existing_elem_ty =
                            widen_method_variadic_element(existing_elem_ty.as_ref(), &elem_ty);
                    }
                }
                return Ok(late_static_return_type
                    .clone()
                    .unwrap_or_else(|| sig.return_type.clone()));
            }
        }
        // Bead elephc-b7o0.13 increment 6 — instantiation visibility for method-call
        // receivers, and the deferral that makes it safe. Reaching this tail with the receiver's
        // class absent from the table means no round has spliced the instantiation
        // the receiver's type names — typically a function or method RETURN type
        // (`InstanceOfType<mixed>` from `type_instance_of(): InstanceOfType`, `Types<mixed|mixed>`
        // from `@return Types<TLeft|TRight>`). Falling through to the `Int` fallback fabricates
        // a phantom `int` that downstream relations then report — or silently accept where
        // `int` happens to fit, a miscompile vector. So ask for the instantiation now (the same
        // channel a `new` site uses), and when the receiver is one this round asked to splice,
        // DEFER the call: `Mixed` keeps the rest of this round meaningful, and the next round
        // sees an ordinary class and types the call — and its argument relations, storage-safety
        // refusals included — properly, the same contract
        // [`Checker::awaits_generic_instantiation`] documents for property reads. A name that is
        // neither registered nor awaited keeps the historical fallback.
        if !self.classes.contains_key(class_name) {
            self.request_receiver_instantiation(class_name, expr.span);
            if self.awaits_generic_instantiation(class_name) {
                return Ok(PhpType::Mixed);
            }
        }
        Ok(PhpType::Int)
    }

    /// Returns `ancestor` (when it is a registered class) and every registered class below it.
    ///
    /// The same set the parent-chain walk `class is ancestor or one of its subclasses` selects
    /// over the whole table, found from the children index instead: a cycle in the parent
    /// links is cut by the visited set, exactly where the walk's hop limit cut it.
    pub(crate) fn class_and_descendants(&mut self, ancestor: &str) -> Vec<String> {
        let class_count = self.classes.len();
        if self
            .class_children_index
            .as_ref()
            .is_none_or(|(built_for, _)| *built_for != class_count)
        {
            let mut children: HashMap<String, Vec<String>> = HashMap::new();
            for (name, info) in &self.classes {
                if let Some(parent) = &info.parent {
                    children.entry(parent.clone()).or_default().push(name.clone());
                }
            }
            self.class_children_index = Some((class_count, children));
        }
        let children = &self
            .class_children_index
            .as_ref()
            .expect("children index built above")
            .1;
        let mut found = Vec::new();
        let mut visited: HashSet<&str> = HashSet::new();
        let mut stack: Vec<&str> = vec![ancestor];
        while let Some(name) = stack.pop() {
            if !visited.insert(name) {
                continue;
            }
            if self.classes.contains_key(name) {
                found.push(name.to_string());
            }
            if let Some(direct) = children.get(name) {
                stack.extend(direct.iter().map(String::as_str));
            }
        }
        found
    }

    /// Returns preserved late-static return syntax for an instance method.
    fn instance_method_late_static_return(
        &self,
        receiver_type: &str,
        method_key: &str,
    ) -> Option<TypeExpr> {
        if let Some(class_info) = self.classes.get(receiver_type) {
            if let Some(return_type) = class_info.late_static_method_returns.get(method_key) {
                return Some(return_type.clone());
            }
        }
        self.interfaces
            .get(receiver_type)
            .and_then(|interface_info| interface_info.late_static_method_returns.get(method_key))
            .cloned()
    }

    /// Returns true for builtin method array params whose accepted shape must remain broad.
    fn method_array_param_keeps_generic_shape(class_name: &str, method_key: &str) -> bool {
        matches!(class_name, "ReflectionFunction" | "ReflectionMethod")
            && method_key == php_symbol_key("invokeArgs")
    }

    /// Builds synthetic `__call` arguments: `[method_name, [args...]]`.
    ///
    /// Constructs a `StringLiteral` for the method name and an `ArrayLiteral`
    /// of the original arguments, used when forwarding to `__call`.
    fn magic_call_args(method: &str, args: &[Expr], span: crate::span::Span) -> Vec<Expr> {
        vec![
            Expr::new(ExprKind::StringLiteral(method.to_string()), span),
            Expr::new(ExprKind::ArrayLiteral(args.to_vec()), span),
        ]
    }

    /// Specializes `__call`'s second parameter (the args array) type based on
    /// the actual call arguments' inferred types.
    ///
    /// Merges all argument types into an element type, then updates the
    /// `__call` signature's params[1] (the array parameter) accordingly,
    /// respecting `declared_flags` and avoiding widening to `Mixed` when
    /// the declared type is already `Mixed`.
    fn specialize_magic_call_signature(
        &mut self,
        class_name: &str,
        args: &[Expr],
        env: &TypeEnv,
        descriptor_invocation: bool,
    ) -> Result<(), CompileError> {
        self.specialize_magic_dispatch_signature(
            class_name,
            "__call",
            false,
            args,
            env,
            descriptor_invocation,
        )
    }

    /// Refines a `__callStatic($name, $args)` signature's array parameter from
    /// the actual static-call arguments, the static counterpart of
    /// `specialize_magic_call_signature`.
    fn specialize_magic_static_call_signature(
        &mut self,
        class_name: &str,
        args: &[Expr],
        env: &TypeEnv,
        descriptor_invocation: bool,
    ) -> Result<(), CompileError> {
        self.specialize_magic_dispatch_signature(
            class_name,
            "__callstatic",
            true,
            args,
            env,
            descriptor_invocation,
        )
    }

    /// Shared body for `__call`/`__callStatic` argument-array specialization.
    ///
    /// Merges all argument types into an element type, then updates the magic
    /// method signature's params[1] (the array parameter) on its implementing
    /// class, selecting the instance or static method tables via `is_static`. Descriptor calls
    /// infer spread elements under their Traversable-aware runtime-walk contract; ordinary magic
    /// dispatch remains array-only.
    fn specialize_magic_dispatch_signature(
        &mut self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
        args: &[Expr],
        env: &TypeEnv,
        descriptor_invocation: bool,
    ) -> Result<(), CompileError> {
        let mut elem_ty = PhpType::Never;
        for arg in args {
            let arg_ty = if descriptor_invocation {
                self.infer_descriptor_call_arg_type(arg, env)?
            } else {
                self.infer_type(arg, env)?
            };
            elem_ty = Self::merge_magic_call_arg_type(elem_ty, arg_ty);
        }
        let args_array_ty = PhpType::Array(Box::new(elem_ty.clone()));
        let impl_class_name = self
            .classes
            .get(class_name)
            .and_then(|class_info| {
                if is_static {
                    class_info.static_method_impl_classes.get(method_key)
                } else {
                    class_info.method_impl_classes.get(method_key)
                }
            })
            .cloned()
            .unwrap_or_else(|| class_name.to_string());
        let declared_flags = self
            .classes
            .get(&impl_class_name)
            .map(|class_info| Self::declared_method_param_flags(class_info, method_key, is_static))
            .unwrap_or_default();
        let sig_slot = self.classes.get_mut(&impl_class_name).and_then(|class_info| {
            if is_static {
                class_info.static_methods.get_mut(method_key)
            } else {
                class_info.methods.get_mut(method_key)
            }
        });
        if let Some(sig) = sig_slot {
            if !sig.params.is_empty() {
                sig.params[0].1 = PhpType::Str;
            }
            if sig.params.len() > 1 {
                let declared_array_param = declared_flags.get(1).copied().unwrap_or(false);
                sig.params[1].1 = match &sig.params[1].1 {
                    PhpType::Array(existing)
                        if declared_array_param
                            && matches!(existing.as_ref(), PhpType::Mixed)
                            && !matches!(elem_ty, PhpType::Mixed) =>
                    {
                        args_array_ty
                    }
                    PhpType::Array(existing) => PhpType::Array(Box::new(
                        Self::merge_magic_call_arg_type(*existing.clone(), elem_ty.clone()),
                    )),
                    PhpType::Int => args_array_ty,
                    _ => sig.params[1].1.clone(),
                };
            }
        }
        Ok(())
    }

    /// Merges two types for `__call` argument type inference.
    ///
    /// Returns `right` when `left` is `Never`, `left` when `right` is `Never`,
    /// `left` when equal, and `PhpType::Mixed` otherwise. Used to compute the
    /// element type of the synthetic args array.
    fn merge_magic_call_arg_type(left: PhpType, right: PhpType) -> PhpType {
        if left == right {
            return left;
        }
        if matches!(left, PhpType::Never) {
            return right;
        }
        if matches!(right, PhpType::Never) {
            return left;
        }
        PhpType::Mixed
    }

    /// Relaxes a `__call` signature for validation-only use.
    ///
    /// Sets the first parameter to `PhpType::Str` and the second to
    /// `PhpType::Array(PhpType::Mixed)`, bypassing strict type checking so
    /// arbitrary arguments can be forwarded without false validation errors.
    fn relax_magic_call_validation_sig(sig: &mut crate::types::FunctionSig) {
        if let Some(param) = sig.params.get_mut(0) {
            param.1 = PhpType::Str;
        }
        if let Some(param) = sig.params.get_mut(1) {
            param.1 = PhpType::Array(Box::new(PhpType::Mixed));
        }
    }

    /// Infers the type of a static method call expression (`Foo::method()`, `self::`, `parent::`, `static::`).
    ///
    /// Resolves the receiver to a class name, checks deprecation and visibility,
    /// validates arguments via `normalize_named_call_args` and `check_known_callable_call`,
    /// and updates parameter types from argument types for local type inference.
    /// Handles enum static calls, `parent::`/`self::` forwarding to instance methods,
    /// and falls back to `PhpType::Int`.
    pub(crate) fn infer_static_method_call_type(
        &mut self,
        receiver: &StaticReceiver,
        method: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.infer_static_method_call_type_with_options(receiver, method, args, expr, env, false)
    }

    /// Infers a static method call for descriptor-backed callback paths that can
    /// preserve by-reference spread arguments through runtime invoker metadata.
    pub(crate) fn infer_static_method_call_type_allowing_by_ref_spread(
        &mut self,
        receiver: &StaticReceiver,
        method: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.infer_static_method_call_type_with_options(receiver, method, args, expr, env, true)
    }

    /// Shared implementation for static method call inference.
    fn infer_static_method_call_type_with_options(
        &mut self,
        receiver: &StaticReceiver,
        method: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
        allow_by_ref_spread: bool,
    ) -> Result<PhpType, CompileError> {
        let named_class = match receiver.written_class_receiver() {
            StaticReceiver::Named(name) => Some(name.as_str().to_string()),
            StaticReceiver::Self_ | StaticReceiver::Static => self.current_class.clone(),
            StaticReceiver::Parent => self.current_class.as_ref().and_then(|name|
                self.classes.get(name).and_then(|class| class.parent.clone())),
            StaticReceiver::Generic(_) | StaticReceiver::Dynamic(_) => None,
        };
        let description = named_class.map(|class| format!("Static method {class}::{method}"))
            .unwrap_or_else(|| "Static method call".to_string());
        self.require_valid_unresolved_call_argument_order(args, &description)?;
        // `Box::of(5)` on a generic class, BEFORE the receiver is resolved against the class
        // table: a template is stripped from the program, so the table has no entry for it and
        // the ordinary path reports it as an undefined class.
        if let StaticReceiver::Named(class_name) = receiver {
            if let Some(inferred) =
                self.infer_generic_static_call(class_name.as_str(), method, args, expr, env)?
            {
                return Ok(inferred);
            }
        }
        let parent_call = matches!(receiver, StaticReceiver::Parent);
        let self_call = matches!(receiver, StaticReceiver::Self_);
        // A receiver written `Box<int>::of()` names `Box` until instantiation renames
        // it, and this pass can run on a generic function's template body — which is
        // walked and then stripped, never instantiated.
        let receiver = &receiver.written_class_receiver();
        let resolved_class_name = match receiver {
            // A generic receiver is instantiated into an ordinary named one before type checking;
            // a template has no class to reach through.
            StaticReceiver::Generic(_) => unreachable!(
                "StaticReceiver::Generic must be instantiated by generics::classes"
            ),
            StaticReceiver::Named(class_name) => class_name.as_str().to_string(),
            StaticReceiver::Dynamic(_) => {
                return Err(CompileError::new(
                    expr.span,
                    "Dynamic class access is not supported for a static method",
                ));
            }
            StaticReceiver::Self_ => self.current_class.as_ref().cloned().ok_or_else(|| {
                CompileError::new(expr.span, "Cannot use self:: outside class method scope")
            })?,
            StaticReceiver::Static => self.current_class.as_ref().cloned().ok_or_else(|| {
                CompileError::new(expr.span, "Cannot use static:: outside class method scope")
            })?,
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
                })?
            }
        };
        let class_name = resolved_class_name.as_str();
        // `Closure::bind($closure, $newThis [, $scope])` is the static form of
        // `$closure->bindTo(...)`: it returns a new closure with `$this` rebound.
        // `$scope` is accepted and ignored (closed-world visibility).
        if class_name.trim_start_matches('\\') == "Closure"
            && (method == crate::parser::ast::DYNAMIC_CALLABLE_FACTORY
                || php_symbol_key(method) == "fromcallable")
        {
            let sig = crate::types::signatures::closure_factory_signature();
            return self.check_known_callable_call(&sig, args, expr.span, env, "Closure::fromCallable");
        }
        if class_name.trim_start_matches('\\') == "Closure" && php_symbol_key(method) == "bind" {
            for arg in args {
                self.infer_type(arg, env)?;
            }
            return Ok(PhpType::Callable);
        }
        if let Some(enum_info) = self.enums.get(class_name).cloned() {
            let has_signature = self.classes.get(class_name)
                .is_some_and(|info| info.static_methods.contains_key(&php_symbol_key(method)));
            if !has_signature {
                if let Some(return_ty) = self.infer_generic_method_call(class_name, method, args, expr, env)? {
                    return Ok(return_ty);
                }
            }
            return self
                .check_enum_static_call(&enum_info, class_name, method, args, env, expr.span);
        }
        let method_key = php_symbol_key(method);
        let late_static_receiver_type = if parent_call {
            self.current_class
                .clone()
                .unwrap_or_else(|| class_name.to_string())
        } else {
            class_name.to_string()
        };
        let late_static_static_return_type = self
            .static_method_late_static_return(class_name, &method_key)
            .map(|return_type| {
                self.resolve_late_static_return_type_hint(
                    &return_type,
                    &late_static_receiver_type,
                    expr.span,
                )
            })
            .transpose()?;
        let late_static_instance_return_type = if parent_call || self_call {
            self.instance_method_late_static_return(class_name, &method_key)
                .map(|return_type| {
                    self.resolve_late_static_return_type_hint(
                        &return_type,
                        &late_static_receiver_type,
                        expr.span,
                    )
                })
                .transpose()?
        } else {
            None
        };
        let normalized_args: Vec<Expr>;
        let mut magic_return_ty = None;
        let mut magic_original_args = None;
        if let Some(class_info) = self.classes.get(class_name) {
            if let Some(sig) = class_info.static_methods.get(&method_key) {
                if let Some(reason) = sig.deprecation.clone() {
                    let message = if reason.is_empty() {
                        format!(
                            "Call to deprecated static method: {}::{}()",
                            class_name, method
                        )
                    } else {
                        format!(
                            "Call to deprecated static method: {}::{}() — {}",
                            class_name, method, reason
                        )
                    };
                    self.warnings
                        .push(crate::errors::CompileWarning::new(expr.span, &message));
                }
                if let Some(visibility) = class_info.static_method_visibilities.get(&method_key) {
                    let declaring_class = class_info
                        .static_method_declaring_classes
                        .get(&method_key)
                        .map(String::as_str)
                        .unwrap_or(class_name);
                    if !self.can_access_member(declaring_class, visibility)
                        && !self.can_access_pdo_exception_internal_factory(class_name, method)
                        && !self.can_access_mysqli_prelude_internal_factory(class_name, method)
                    {
                        return Err(CompileError::new(
                            expr.span,
                            &format!(
                                "Cannot access {} method: {}::{}",
                                Self::visibility_label(visibility),
                                class_name,
                                method
                            ),
                        ));
                    }
                }
                let declared_flags =
                    Self::declared_method_param_flags(class_info, &method_key, true);
                let mut effective_sig =
                    Self::callable_sig_for_declared_params(sig, &declared_flags);
                if method_key == "__callstatic" {
                    Self::relax_magic_call_validation_sig(&mut effective_sig);
                }
                normalized_args = self.normalize_method_call_args_with_options(
                    &effective_sig,
                    args,
                    expr.span,
                    &format!("Static method {}::{}", class_name, method),
                    env,
                    allow_by_ref_spread,
                )?;
                if class_name == "WeakReference" && method_key == "create" {
                    if let Some(argument) = normalized_args.first() {
                        let actual = self.infer_type(argument, env)?;
                        if !matches!(actual, PhpType::Object(_) | PhpType::Callable | PhpType::Mixed) {
                            return Err(CompileError::new(argument.span,
                                "WeakReference::create() argument must be an object"));
                        }
                    }
                }
                if matches!(receiver, StaticReceiver::Static) {
                    // `static::m()` runs the implementation the called class selects.
                    self.check_late_bound_method_call(
                        &effective_sig,
                        args,
                        expr.span,
                        env,
                        &format!("Static method {}::{}", class_name, method),
                        class_name,
                        &method_key,
                        allow_by_ref_spread,
                    )?;
                } else if allow_by_ref_spread {
                    self.check_user_declared_call_allowing_by_ref_spread(
                        &effective_sig,
                        args,
                        expr.span,
                        env,
                        &format!("Static method {}::{}", class_name, method),
                        class_name,
                    )?;
                } else {
                    self.check_user_declared_call(
                        &effective_sig,
                        args,
                        expr.span,
                        env,
                        &format!("Static method {}::{}", class_name, method),
                        class_name,
                    )?;
                }
            } else if parent_call || self_call {
                if self.current_method_is_static {
                    return Err(CompileError::new(
                        expr.span,
                        if parent_call {
                            "Cannot call parent instance method from a static method"
                        } else {
                            "Cannot call self instance method from a static method"
                        },
                    ));
                }
                let sig = class_info.methods.get(&method_key).ok_or_else(|| {
                    CompileError::new(
                        expr.span,
                        &format!("Undefined method: {}::{}", class_name, method),
                    )
                })?;
                if let Some(visibility) = class_info.method_visibilities.get(&method_key) {
                    let declaring_class = class_info
                        .method_declaring_classes
                        .get(&method_key)
                        .map(String::as_str)
                        .unwrap_or(class_name);
                    if !self.can_access_member(declaring_class, visibility) {
                        return Err(CompileError::new(
                            expr.span,
                            &format!(
                                "Cannot access {} method: {}::{}",
                                Self::visibility_label(visibility),
                                class_name,
                                method
                            ),
                        ));
                    }
                }
                let declared_flags =
                    Self::declared_method_param_flags(class_info, &method_key, false);
                let effective_sig = Self::callable_sig_for_declared_params(sig, &declared_flags);
                normalized_args = self.normalize_method_call_args_with_options(
                    &effective_sig,
                    args,
                    expr.span,
                    &format!(
                        "{} method {}::{}",
                        if parent_call { "Parent" } else { "Self" },
                        class_name,
                        method
                    ),
                    env,
                    allow_by_ref_spread,
                )?;
                if allow_by_ref_spread {
                    self.check_user_declared_call_allowing_by_ref_spread(
                        &effective_sig,
                        args,
                        expr.span,
                        env,
                        &format!(
                            "{} method {}::{}",
                            if parent_call { "Parent" } else { "Self" },
                            class_name,
                            method
                        ),
                        class_name,
                    )?;
                } else {
                    self.check_user_declared_call(
                        &effective_sig,
                        args,
                        expr.span,
                        env,
                        &format!(
                            "{} method {}::{}",
                            if parent_call { "Parent" } else { "Self" },
                            class_name,
                            method
                        ),
                        class_name,
                    )?;
                }
            } else if class_info.methods.contains_key(&method_key) {
                return Err(CompileError::new(
                    expr.span,
                    &format!(
                        "Cannot call instance method statically: {}::{}",
                        class_name, method
                    ),
                ));
            } else if let Some(sig) = class_info.static_methods.get("__callstatic") {
                let magic_args = Self::magic_call_args(method, args, expr.span);
                let declared_flags =
                    Self::declared_method_param_flags(class_info, "__callstatic", true);
                let mut effective_sig =
                    Self::callable_sig_for_declared_params(sig, &declared_flags);
                Self::relax_magic_call_validation_sig(&mut effective_sig);
                normalized_args = self.normalize_method_call_args_with_options(
                    &effective_sig,
                    &magic_args,
                    expr.span,
                    &format!("Static method {}::__callStatic", class_name),
                    env,
                    allow_by_ref_spread,
                )?;
                if allow_by_ref_spread {
                    self.check_user_declared_call_allowing_by_ref_spread(
                        &effective_sig,
                        &normalized_args,
                        expr.span,
                        env,
                        &format!("Static method {}::__callStatic", class_name),
                        class_name,
                    )?;
                } else {
                    self.check_user_declared_call(
                        &effective_sig,
                        &normalized_args,
                        expr.span,
                        env,
                        &format!("Static method {}::__callStatic", class_name),
                        class_name,
                    )?;
                }
                magic_return_ty = Some(effective_sig.return_type.clone());
                magic_original_args = Some(args.to_vec());
            } else {
                // A generic method called STATICALLY (`C::id(42)`). The generic-class attempt at
                // the top of this function answers for `Box<int>::of()`, where the CLASS carries
                // the type parameters; a method's own parameters are a different template, and it
                // is not in the class table either — so like the instance form, every ordinary
                // lookup has already missed by the time this runs.
                if let Some(inferred) =
                    self.infer_generic_method_call(class_name, method, args, expr, env)?
                {
                    return Ok(inferred);
                }
                return Err(CompileError::new(
                    expr.span,
                    &format!("Undefined method: {}::{}", class_name, method),
                ));
            }
        } else if self.eval_barrier_active && matches!(receiver, StaticReceiver::Named(_)) {
            // The class is not in the closed world (an `eval` fragment may declare it), so no
            // signature governs the arguments: alias them conservatively. Descriptor invocation
            // still owns its Traversable spread walk; ordinary static calls remain array-only.
            self.record_unresolved_callee_argument_aliases(args);
            for arg in args {
                if allow_by_ref_spread {
                    self.infer_descriptor_call_arg_type(arg, env)?;
                } else {
                    self.infer_type(arg, env)?;
                }
            }
            return Ok(PhpType::Mixed);
        } else {
            return Err(CompileError::new(
                expr.span,
                &format!("Undefined class: {}", class_name),
            ));
        }
        if let Some(return_ty) = magic_return_ty {
            if let Some(args) = magic_original_args {
                self.specialize_magic_static_call_signature(
                    class_name,
                    &args,
                    env,
                    allow_by_ref_spread,
                )?;
            }
            return Ok(return_ty);
        }
        let mut arg_types = Vec::new();
        let static_ref_params = self
            .classes
            .get(class_name)
            .and_then(|info| info.static_methods.get(&method_key))
            .map(|method_sig| method_sig.ref_params.clone())
            .unwrap_or_default();
        for (index, arg) in normalized_args.iter().enumerate() {
            // A never-declared variable bound by reference is created by the call. Pre-inferring
            // it here raised `Undefined variable` even though the callee writes it.
            let undefined_by_ref = static_ref_params.get(index).copied().unwrap_or(false)
                && matches!(&arg.kind, ExprKind::Variable(name) if !env.contains_key(name));
            if undefined_by_ref {
                arg_types.push(PhpType::Mixed);
            } else {
                arg_types.push(if allow_by_ref_spread {
                    self.infer_descriptor_call_arg_type(arg, env)?
                } else {
                    self.infer_type(arg, env)?
                });
            }
        }

        let direct_impl_class_name = if parent_call || self_call {
            self.classes
                .get(class_name)
                .and_then(|class_info| class_info.method_impl_classes.get(&method_key))
                .cloned()
                .unwrap_or_else(|| class_name.to_string())
        } else {
            String::new()
        };
        let static_declared_flags = self
            .classes
            .get(class_name)
            .map(|class_info| Self::declared_method_param_flags(class_info, &method_key, true))
            .unwrap_or_default();
        if let Some(class_info) = self.classes.get_mut(class_name) {
            if let Some(sig) = class_info.static_methods.get_mut(&method_key) {
                let regular_param_count = if sig.variadic.is_some() {
                    sig.params.len().saturating_sub(1)
                } else {
                    sig.params.len()
                };
                for (i, arg_ty) in arg_types.iter().enumerate() {
                    if i < regular_param_count
                        && static_declared_flags.get(i).copied().unwrap_or(false)
                        && Self::sharpens_to_call_site_array(sig, i)
                        && matches!(arg_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
                    {
                        // Sharpen a declared generic `array` parameter to the call-site array
                        // shape so static-method `array` params keep their associative shape,
                        // matching free-function specialization (issue #406).
                        sig.params[i].1 =
                            Self::specialize_generic_array_param_hint(&sig.params[i].1, arg_ty);
                    }
                    if i < regular_param_count
                        && !static_declared_flags.get(i).copied().unwrap_or(false)
                        && !matches!(*arg_ty, PhpType::Void | PhpType::Never)
                    {
                        let key = (format!("static:{}::{}", class_name, method), i);
                        let seen = self.param_specialization_seen.contains(&key);
                        if sig.params[i].1 == PhpType::Int && !seen {
                            self.param_specialization_seen.insert(key);
                            sig.params[i].1 = arg_ty.clone();
                        } else {
                            sig.params[i].1 = Self::union_param_type(&sig.params[i].1, arg_ty);
                        }
                    }
                }
                let variadic_is_declared = static_declared_flags
                    .get(regular_param_count)
                    .copied()
                    .unwrap_or(false);
                if !variadic_is_declared
                    && method_variadic_tail_needs_iterable(
                        &normalized_args,
                        sig,
                        regular_param_count,
                        env,
                    )
                    && !method_variadic_param_is_by_ref(sig)
                {
                    if let Some((_, variadic_ty)) = sig.params.last_mut() {
                        *variadic_ty = PhpType::Iterable;
                    }
                } else if !variadic_is_declared
                    && sig.variadic.is_some()
                    && arg_types.len() > regular_param_count
                    && !method_variadic_param_is_by_ref(sig)
                    // Same rule as the instance-method path: a declared variadic element type is
                    // a contract to validate against, not a slot to narrow from the call site.
                    && !static_declared_flags
                        .get(regular_param_count)
                        .copied()
                        .unwrap_or(false)
                {
                    let mut elem_ty = arg_types[regular_param_count].clone();
                    for arg_ty in arg_types.iter().skip(regular_param_count + 1) {
                        elem_ty = wider_type_syntactic(&elem_ty, arg_ty);
                    }
                    if let Some((_, PhpType::Array(existing_elem_ty))) = sig.params.last_mut() {
                        **existing_elem_ty =
                            widen_method_variadic_element(existing_elem_ty.as_ref(), &elem_ty);
                    }
                }
                return Ok(late_static_static_return_type
                    .clone()
                    .unwrap_or_else(|| sig.return_type.clone()));
            }
        }
        if parent_call || self_call {
            let instance_declared_flags = self
                .classes
                .get(&direct_impl_class_name)
                .map(|class_info| Self::declared_method_param_flags(class_info, &method_key, false))
                .unwrap_or_default();
            if let Some(sig) = self
                .classes
                .get_mut(&direct_impl_class_name)
                .and_then(|class_info| class_info.methods.get_mut(&method_key))
            {
                let regular_param_count = if sig.variadic.is_some() {
                    sig.params.len().saturating_sub(1)
                } else {
                    sig.params.len()
                };
                for (i, arg_ty) in arg_types.iter().enumerate() {
                    if i < regular_param_count
                        && instance_declared_flags.get(i).copied().unwrap_or(false)
                        && Self::sharpens_to_call_site_array(sig, i)
                        && matches!(arg_ty, PhpType::Array(_) | PhpType::AssocArray { .. })
                    {
                        // Sharpen a declared generic `array` parameter to the call-site array
                        // shape on `parent::`/`self::` instance dispatch, matching free-function
                        // specialization (issue #406).
                        sig.params[i].1 =
                            Self::specialize_generic_array_param_hint(&sig.params[i].1, arg_ty);
                    }
                    if i < regular_param_count
                        && !instance_declared_flags.get(i).copied().unwrap_or(false)
                        && !matches!(*arg_ty, PhpType::Void | PhpType::Never)
                    {
                        let key = (format!("{}::{}", direct_impl_class_name, method), i);
                        let seen = self.param_specialization_seen.contains(&key);
                        if sig.params[i].1 == PhpType::Int && !seen {
                            self.param_specialization_seen.insert(key);
                            sig.params[i].1 = arg_ty.clone();
                        } else {
                            sig.params[i].1 = Self::union_param_type(&sig.params[i].1, arg_ty);
                        }
                    }
                }
                let variadic_is_declared = instance_declared_flags
                    .get(regular_param_count)
                    .copied()
                    .unwrap_or(false);
                if !variadic_is_declared
                    && sig.variadic.is_some()
                    && arg_types.len() > regular_param_count
                    && !method_variadic_param_is_by_ref(sig)
                {
                    let mut elem_ty = arg_types[regular_param_count].clone();
                    for arg_ty in arg_types.iter().skip(regular_param_count + 1) {
                        elem_ty = wider_type_syntactic(&elem_ty, arg_ty);
                    }
                    if let Some((_, PhpType::Array(existing_elem_ty))) = sig.params.last_mut() {
                        **existing_elem_ty =
                            widen_method_variadic_element(existing_elem_ty.as_ref(), &elem_ty);
                    }
                }
                return Ok(late_static_instance_return_type
                    .clone()
                    .unwrap_or_else(|| sig.return_type.clone()));
            }
        }
        Ok(PhpType::Int)
    }

    /// Returns preserved late-static return syntax for a static method.
    fn static_method_late_static_return(
        &self,
        receiver_type: &str,
        method_key: &str,
    ) -> Option<TypeExpr> {
        self.classes
            .get(receiver_type)
            .and_then(|class_info| {
                class_info
                    .late_static_static_method_returns
                    .get(method_key)
            })
            .cloned()
    }

    /// Allows tightly-scoped private helper calls between compiler-generated PDO prelude classes.
    fn can_access_pdo_prelude_internal_method(&self, class_name: &str, method_key: &str) -> bool {
        let lazy_row_refresh = class_name == "PDORow"
            && method_key == "__elephcrefresh"
            && self.current_class.as_deref() == Some("PDOStatement")
            && self.current_method.as_deref() == Some("fetch");
        let pgsql_notice_drain = matches!(class_name, "PDO" | "Pdo\\Pgsql")
            && method_key == "__elephcdrainpgsqlnotices"
            && matches!(
                (self.current_class.as_deref(), self.current_method.as_deref()),
                (Some("PDOStatement"), Some("execute"))
                    | (Some("Pdo\\Pgsql"), Some("exec" | "query"))
            );
        lazy_row_refresh || pgsql_notice_drain
    }

    /// Allows compiler-generated PDO methods to construct exceptions with private driver state.
    fn can_access_pdo_exception_internal_factory(&self, class_name: &str, method: &str) -> bool {
        class_name == "PDOException"
            && php_symbol_key(method) == "__elephcfromerrorinfo"
            && matches!(self.current_class.as_deref(), Some("PDO" | "PDOStatement"))
    }

    /// Allows the mysqli prelude's internal static factories to stay private
    /// (they are not part of PHP's mysqli surface): see
    /// [`Self::is_mysqli_prelude_friend_call`] for the rule.
    fn can_access_mysqli_prelude_internal_factory(&self, class_name: &str, method: &str) -> bool {
        self.is_mysqli_prelude_friend_call(class_name, &php_symbol_key(method))
    }

    /// Allows tightly-scoped private helper calls within the mysqli prelude: see
    /// [`Self::is_mysqli_prelude_friend_call`] for the rule.
    fn can_access_mysqli_prelude_internal_method(&self, class_name: &str, method_key: &str) -> bool {
        self.is_mysqli_prelude_friend_call(class_name, method_key)
    }

    /// The mysqli prelude's friend channel: a private `__elephc*` helper of one of
    /// the mysqli classes may be called from another mysqli class (the
    /// connection, result, statement, warning, and exception cooperate through
    /// such helpers — factories, pending-result probes, statistics, error
    /// copies) or from a `mysqli_*` procedural alias (whose by-ref variadic tail
    /// cannot be spread-forwarded into the public method). The `__elephc` prefix
    /// keeps every ordinary private member, and PHP's whole visible surface,
    /// under the normal visibility rules.
    fn is_mysqli_prelude_friend_call(&self, class_name: &str, method_key: &str) -> bool {
        const MYSQLI_CLASSES: [&str; 6] = [
            "mysqli",
            "mysqli_stmt",
            "mysqli_result",
            "mysqli_warning",
            "mysqli_sql_exception",
            "mysqli_driver",
        ];
        let is_mysqli_class = |name: &str| {
            MYSQLI_CLASSES
                .iter()
                .any(|candidate| php_symbol_key(name) == *candidate)
        };
        if !method_key.starts_with("__elephc") || !is_mysqli_class(class_name) {
            return false;
        }
        let from_mysqli_class = self.current_class.as_deref().is_some_and(is_mysqli_class);
        let from_procedural_alias = self.current_class.is_none()
            && self
                .current_function
                .as_deref()
                .is_some_and(|name| php_symbol_key(name).starts_with("mysqli_"));
        from_mysqli_class || from_procedural_alias
    }
}

/// Returns true when a method variadic parameter must keep runtime key information.
fn method_variadic_tail_needs_iterable(
    args: &[Expr],
    sig: &FunctionSig,
    regular_param_count: usize,
    env: &TypeEnv,
) -> bool {
    if sig.variadic.is_none() {
        return false;
    }

    if args.iter().any(|arg| {
        matches!(
            &arg.kind,
            ExprKind::Spread(inner) if spread_source_keeps_runtime_keys(inner, env)
        )
    }) {
        return true;
    }

    args.iter().any(|arg| {
        matches!(
            &arg.kind,
            ExprKind::NamedArg { name, .. }
                if !sig
                    .params
                    .iter()
                    .take(regular_param_count)
                    .any(|(param_name, _)| param_name == name)
        )
    })
}

/// Joins a call site's argument type into a method's untyped variadic element type.
///
/// MONOTONE: the stored element only ever widens. `wider_type_syntactic` follows PHP's coercion
/// order, in which `Str` absorbs every other arm, so on its own it turned a `mixed` element back
/// into `string` whenever a string argument arrived. `mixed` is exactly what a first-class
/// callable or callable array promotes the collector to (the descriptor container,
/// `crate::types::signatures::descriptor_variadic_container`), so the method pass promoted it,
/// the top-level re-check of a string call site narrowed it again, and the outer fixpoint
/// alternated between the two until its pass budget ran out (Laravel's
/// `Illuminate\Http\Request::is(...$patterns)`: thousands of rounds). A `mixed` element holds any
/// argument already, so it stays.
fn widen_method_variadic_element(existing: &PhpType, incoming: &PhpType) -> PhpType {
    if *existing == PhpType::Mixed {
        return PhpType::Mixed;
    }
    wider_type_syntactic(existing, incoming)
}

/// Returns whether a method signature stores its variadic slot by reference.
fn method_variadic_param_is_by_ref(sig: &FunctionSig) -> bool {
    let Some(variadic_name) = sig.variadic.as_ref() else {
        return false;
    };
    sig.params
        .iter()
        .position(|(name, _)| name == variadic_name)
        .and_then(|index| sig.ref_params.get(index))
        .copied()
        .unwrap_or(false)
}

/// Returns true when a spread source can carry string keys into a variadic method tail.
fn spread_source_keeps_runtime_keys(expr: &Expr, env: &TypeEnv) -> bool {
    match &expr.kind {
        ExprKind::Variable(name) => matches!(
            env.get(name),
            Some(PhpType::AssocArray { .. } | PhpType::Iterable)
        ),
        ExprKind::ArrayLiteralAssoc(_) => true,
        _ => matches!(
            crate::types::checker::infer_expr_type_syntactic(expr),
            PhpType::AssocArray { .. } | PhpType::Iterable
        ),
    }
}

/// Returns the statically known result type of an `ext/ffi` instance helper.
///
/// The instance forms dispatch through `FFI::__call`, whose declared return is `mixed`, but
/// php-src's own helpers have fixed PHP-visible results; inferring them keeps later lowering
/// (iteration, method dispatch, `iterator_to_array`) on the FFI-specific path.
fn ffi_instance_helper_return(method: &str) -> Option<PhpType> {
    match crate::names::php_symbol_key(method).as_str() {
        "new" | "cast" | "addr" => Some(PhpType::Object("FFI\\CData".to_string())),
        "type" | "arraytype" | "typeof" => Some(PhpType::Object("FFI\\CType".to_string())),
        "cdef" | "load" | "scope" => Some(PhpType::Object("FFI".to_string())),
        "string" => Some(PhpType::Str),
        "isnull" => Some(PhpType::Bool),
        "sizeof" | "alignof" | "memcmp" => Some(PhpType::Int),
        "memcpy" | "memset" | "free" => Some(PhpType::Void),
        _ => None,
    }
}
