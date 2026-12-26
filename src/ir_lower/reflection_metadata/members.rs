//! Purpose:
//! Builds the records and scoped accessor bodies of class constants, properties and methods.
//!
//! Called from:
//! - `super::classes` for each class-like.
//!
//! Key details:
//! - Modifier bits are PHP's: public 1, protected 2, private 4, static 16, final 32, abstract
//!   64, readonly 128, virtual 512, protected set 2048, private set 4096.
//! - The member index in a record is the index its generated accessors switch on.

use crate::names::{property_hook_get_method, property_hook_set_method, Name};
use crate::parser::ast::{CallableTarget, CastType, ClassMethod, ClassProperty, Expr, ExprKind, StaticReceiver, Stmt, StmtKind, TypeExpr, Visibility};
use crate::span::Span;

use super::callables::{is_deprecated, Callable};
use super::classes::ClassLike;
use super::types::type_text_in;
use super::{call, return_stmt, string, variable, Builder, ClassAccessors, Record, Value};

/// Returns PHP's modifier bit for a visibility.
fn visibility_bit(visibility: &Visibility) -> i64 {
    match visibility {
        Visibility::Public => 1,
        Visibility::Protected => 2,
        Visibility::Private => 4,
    }
}

/// Returns the type a `set` hook method declares for its value, which the compiled method replaces
/// with the property's own type.
fn written_set_type<'a>(properties: &'a [crate::parser::ast::ClassProperty], method: &str) -> Option<&'a TypeExpr> {
    properties
        .iter()
        .find(|property| property.hooks.set && method == property_hook_set_method(&property.name))
        .and_then(|property| property.hooks.set_type.as_ref())
}

impl Builder<'_> {
    /// Returns the constants and enum cases a class declares, keyed by name.
    pub(super) fn constant_records(&mut self, class: &ClassLike) -> Value {
        let relative = class.relative("");
        // Cases and constants share one table, in the order they were written.
        let mut placed = Vec::new();
        for case in &class.cases {
            let mut record = Record::default();
            record.set("flags", Value::Int(1));
            record.set("case", Value::Bool(true));
            record.set("v", self.quiet_value(Some(&class.name), &class_constant(&class.name, &case.name)));
            record.set("attr", self.attributes(Some(&class.name), &case.attributes));
            record.set("depr", Value::Bool(is_deprecated(&case.attributes)));
            self.doc(&mut record, case.span);
            placed.push(((false, case.span.line, case.span.col), case.name.clone(), record.finish()));
        }
        for constant in &class.constants {
            let mut record = Record::default();
            record.set(
                "flags",
                Value::Int(visibility_bit(&constant.visibility) + i64::from(constant.is_final) * 32),
            );
            record.set("t", Value::opt_str(constant.type_expr.as_ref().map(|ty| type_text_in(ty, relative))));
            // Reading a deprecated constant by name reports it; reflection does not.
            let value = if is_deprecated(&constant.attributes) {
                constant.value.clone()
            } else {
                class_constant(&class.name, &constant.name)
            };
            record.set("v", self.typed_value(&class.name, &value, constant.type_expr.as_ref()));
            record.set("attr", self.attributes(Some(&class.name), &constant.attributes));
            record.set("depr", Value::Bool(is_deprecated(&constant.attributes)));
            self.doc(&mut record, constant.span);
            // The constants of a trait follow the enum's own members.
            let own = class.span.is_none_or(|at| {
                at.source_id() == constant.span.source_id()
                    && (at.line..=at.end_line.max(at.line)).contains(&constant.span.line)
            });
            placed.push(((!own, constant.span.line, constant.span.col), constant.name.clone(), record.finish()));
        }
        if !class.is_internal() && !class.cases.is_empty() {
            placed.sort_by_key(|(at, _, _)| *at);
        }
        Value::Map(placed.into_iter().map(|(_, name, record)| (name, record)).collect())
    }

    /// Returns the properties a class declares, in order, and their accessors.
    pub(super) fn property_records(&mut self, class: &ClassLike, accessors: &mut ClassAccessors) -> Value {
        let mut out = Vec::new();
        for (index, property) in class.properties.iter().enumerate() {
            let relative = class.relative(&format!("${}", property.name));
            let mut record = Record::default();
            record.set("n", Value::name(&property.name));
            let flags = property_flags(property, class.flags & 65536 != 0);
            record.set("flags", Value::Int(flags));
            record.set("t", Value::opt_str(property.type_expr.as_ref().map(|ty| type_text_in(ty, relative))));
            record.set("promoted", Value::Bool(property.is_promoted));
            if let Some(default) = property.default.as_ref().filter(|_| !property.is_promoted) {
                let default = widened_default(default, property.type_expr.as_ref());
                // The engine converts a static default only when it is known as the class compiles.
                let folds = !property.is_static || folds_while_compiling(&default);
                let converted = property.type_expr.as_ref().filter(|_| folds);
                let value = self.typed_value(&class.name, &default, converted);
                self.default(&mut record, Some(&class.name), relative.is_some(), &default, value);
            }
            record.set("attr", self.attributes(Some(&class.name), &property.attributes));
            let hook = |method: String| class.methods.iter().position(|candidate| candidate.name.eq_ignore_ascii_case(&method));
            if property.hooks.any() {
                let get = hook(property_hook_get_method(&property.name));
                let set = hook(property_hook_set_method(&property.name));
                if property.hooks.requires_get() {
                    record.set("get", get.map_or_else(|| self.abstract_hook(class, property, "get"), |at| Value::Int(at as i64)));
                }
                if property.hooks.set {
                    record.set("set", set.map_or_else(|| self.abstract_hook(class, property, "set"), |at| Value::Int(at as i64)));
                }
                let settable = set
                    .and_then(|at| class.methods[at].params.first())
                    .and_then(|(_, ty, _, _)| property.hooks.set_type.as_ref().or(ty.as_ref()))
                    .map(|ty| type_text_in(ty, relative));
                record.set("st", Value::opt_str(settable));
            }
            self.doc(&mut record, property.span);
            out.push(record.finish());
            property_accessors(&class.name, property, index as i64, accessors);
        }
        Value::List(out)
    }

    /// Returns the method record of a hook the class declares without a body.
    fn abstract_hook(&mut self, class: &ClassLike, property: &ClassProperty, kind: &str) -> Value {
        let relative = class.relative(&format!("${}", property.name));
        let ty = property.type_expr.as_ref().map(|ty| type_text_in(ty, relative));
        let mut record = Record::default();
        record.set("n", Value::name(&format!("${}::{kind}", property.name)));
        record.set("hook", Value::Bool(true));
        record.set("flags", Value::Int(visibility_bit(&property.visibility) + 64));
        if kind == "get" {
            record.set("req", Value::Int(0));
            record.set("ret", Value::opt_str(ty));
            record.set("byref", Value::Bool(property.hooks.get_by_ref));
        } else {
            let mut param = Record::default();
            param.set("n", Value::str("value"));
            param.set("t", Value::opt_str(ty));
            record.set("req", Value::Int(1));
            record.set("p", Value::List(vec![param.finish()]));
            record.set("ret", Value::str("void"));
        }
        self.location(&mut record, property.span);
        record.finish()
    }

    /// Returns one more than the index of the first method a trait contributed, when the
    /// selected PHP version lists the parent's methods before those.
    pub(super) fn late_trait_methods(&self, class: &ClassLike) -> Option<i64> {
        let traits_first = crate::codegen_support::compile_php_version() >= crate::php_version::PhpVersion::Php85;
        if traits_first || class.traits.is_empty() {
            return None;
        }
        let info = self.module.class_infos.get(&class.name).filter(|info| info.parent.is_some())?;
        let imported = crate::types::method_order::trait_imported_method_keys(
            info,
            &self.module.declared_trait_methods,
            &|method: &crate::ir::TraitMethodInfo| method.span,
        );
        let first = class
            .methods
            .iter()
            .position(|method| imported.contains(&crate::names::php_symbol_key(&method.name)))?;
        Some(first as i64 + 1)
    }

    /// Adds one callable per heir that inherits a static method, so `static` names that heir.
    ///
    /// The case is `(heir id + 1) << 16 | index`; `ReflectionMethod` asks for it when it was
    /// built from the heir.
    fn called_class_callables(
        &self,
        class: &str,
        method: &ClassMethod,
        key: &str,
        index: i64,
        accessors: &mut ClassAccessors,
    ) {
        for (id, heir) in self.heirs.get(class).into_iter().flatten() {
            let inherits = self
                .module
                .class_infos
                .get(heir)
                .and_then(|info| info.static_method_impl_classes.get(key))
                .is_some_and(|implementation| implementation == class);
            if inherits {
                accessors.callable.push(((id + 1) << 16 | index, vec![return_stmt(method_callable(heir, method))]));
            }
        }
    }

    /// Returns the methods a class declares, hooks included and marked, and their callables.
    pub(super) fn method_records(&mut self, class: &ClassLike, accessors: &mut ClassAccessors) -> Value {
        let mut out = Vec::new();
        for (index, method) in class.methods.iter().enumerate() {
            let relative = class.relative(&method.name);
            let mut record = Record::default();
            let hook = hook_name(&class.properties, &method.name);
            record.set("n", Value::name(hook.as_deref().unwrap_or(&method.name)));
            record.set("hook", Value::Bool(hook.is_some()));
            record.set("int", Value::Bool(index < class.engine_methods));
            record.set("flags", Value::Int(method_flags(method, class.is_interface())));
            let promoted = if method.name.eq_ignore_ascii_case("__construct") {
                class.properties.iter().filter(|property| property.is_promoted).map(|property| property.name.as_str()).collect()
            } else {
                Vec::new()
            };
            let tentative = class.is_internal()
                && elephc_builtin_contract::reflection_methods::has_tentative_return(
                    // The table lists what a concrete class inherits, not these abstract bases.
                    match class.name.as_str() {
                        "ReflectionFunctionAbstract" => "ReflectionFunction",
                        "ReflectionType" => "ReflectionNamedType",
                        name => name,
                    },
                    &method.name,
                );
            let mut params = std::borrow::Cow::Borrowed(&method.params);
            if let Some(written) = written_set_type(&class.properties, &method.name) {
                if let Some(value) = params.to_mut().first_mut() {
                    value.1 = Some(written.clone());
                }
            }
            self.callable(&mut record, &Callable {
                scope: Some(&class.name),
                compiled: format!("{}::{}", class.name, method.name),
                relative,
                params: &params,
                param_attributes: &method.param_attributes,
                variadic: method.variadic.as_deref(),
                variadic_by_ref: method.variadic_by_ref,
                variadic_type: method.variadic_type.as_ref(),
                return_type: method.return_type.as_ref().filter(|_| !tentative),
                by_ref_return: method.by_ref_return,
                attributes: &method.attributes,
                promoted,
                body: &method.body,
                span: method.span,
            });
            if tentative {
                record.set("tent", Value::opt_str(method.return_type.as_ref().map(|ty| type_text_in(ty, relative))));
            }
            let key = crate::names::php_symbol_key(&method.name);
            let generator = self.module.class_infos.get(&class.name).is_some_and(|info| {
                info.methods.get(&key).or_else(|| info.static_methods.get(&key)).is_some_and(|sig| sig.is_generator)
            });
            record.set("gen", Value::Bool(generator));
            out.push(record.finish());
            if !method.is_abstract
                && !class.is_interface()
                && method.type_params.is_empty()
                && !(class.name == "Fiber" && matches!(key.as_str(), "__construct" | "start"))
            {
                accessors.callable.push((index as i64, vec![return_stmt(method_callable(&class.name, method))]));
                if method.is_static && hook.is_none() {
                    self.called_class_callables(&class.name, method, &key, index as i64, accessors);
                }
            }
        }
        Value::List(out)
    }
}

/// Returns whether the bodies of this class need the PCRE2 package.
///
/// Listing every class must not make a program depend on it; naming the class does.
pub(super) fn needs_regex(class: &str) -> bool {
    matches!(class, "RegexIterator" | "RecursiveRegexIterator")
}

/// Returns the PHP name of a hook accessor (`$prop::get`) compiled as `method`.
fn hook_name(properties: &[ClassProperty], method: &str) -> Option<String> {
    let property = properties.iter().find(|property| property.hooks.matches_accessor(&property.name, method))?;
    let kind = if method.eq_ignore_ascii_case(&property_hook_get_method(&property.name)) { "get" } else { "set" };
    Some(format!("${}::{kind}", property.name))
}

/// Returns a method's modifier bits.
fn method_flags(method: &ClassMethod, interface: bool) -> i64 {
    visibility_bit(&method.visibility)
        + i64::from(method.is_static) * 16
        + i64::from(method.is_final) * 32
        + i64::from(method.is_abstract || interface) * 64
}

/// Returns a property's modifier bits, including the set visibility PHP derives.
fn property_flags(property: &ClassProperty, readonly_class: bool) -> i64 {
    let readonly = property.readonly || (readonly_class && !property.is_static);
    let mut flags = visibility_bit(&property.visibility)
        + i64::from(property.is_static) * 16
        + i64::from(property.is_final) * 32
        + i64::from(property.is_abstract) * 64
        + i64::from(readonly) * 128
        + i64::from(property.hooks.is_virtual()) * 512;
    match &property.set_visibility {
        Some(set) if *set != property.visibility => {
            flags += match set {
                Visibility::Private => 4096 + if flags & 32 == 0 { 32 } else { 0 },
                Visibility::Protected => 2048,
                Visibility::Public => 0,
            };
        }
        // A public readonly property is implicitly protected(set).
        None if readonly && property.visibility == Visibility::Public => flags += 2048,
        _ => {}
    }
    flags
}

/// Applies the compile-time int-to-float widening PHP gives literal defaults of typed members.
pub(super) fn widened_default(default: &Expr, ty: Option<&TypeExpr>) -> Expr {
    match &default.kind {
        ExprKind::IntLiteral(value) if ty.is_some_and(widens_to_float) => Expr::new(ExprKind::FloatLiteral(*value as f64), default.span),
        _ => default.clone(),
    }
}

/// Returns whether the engine already evaluates a constant expression when it compiles the class,
/// which also converts it to the declared type.
fn folds_while_compiling(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::IntLiteral(_) => true,
        ExprKind::ScopedConstantAccess { receiver, .. } => !matches!(receiver, StaticReceiver::Static),
        ExprKind::Negate(inner) => folds_while_compiling(inner),
        ExprKind::BinaryOp { left, right, .. } => folds_while_compiling(left) && folds_while_compiling(right),
        _ => false,
    }
}

/// Returns whether a type accepts an integer only by converting it to a float.
pub(super) fn widens_to_float(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Float => true,
        TypeExpr::Nullable(inner) => widens_to_float(inner),
        TypeExpr::Union(members) => {
            members.iter().any(widens_to_float) && !members.iter().any(|member| matches!(member, TypeExpr::Int))
        }
        _ => false,
    }
}

/// Builds the statements that return `value`, as a float when it is an integer.
pub(super) fn float_result(value: Expr) -> Vec<Stmt> {
    let result = || variable("value");
    let widened = Expr::new(
        ExprKind::Cast { target: CastType::Float, expr: Box::new(result()) },
        Span::dummy(),
    );
    vec![
        Stmt::new(StmtKind::Assign { name: "value".to_string(), value }, Span::dummy()),
        Stmt::new(
            StmtKind::If {
                condition: call("is_int", vec![result()]),
                then_body: vec![return_stmt(widened)],
                elseif_clauses: Vec::new(),
                else_body: None,
            },
            Span::dummy(),
        ),
        return_stmt(result()),
    ]
}

/// Builds `Class::NAME`.
fn class_constant(class: &str, name: &str) -> Expr {
    Expr::new(
        ExprKind::ScopedConstantAccess {
            receiver: StaticReceiver::Named(Name::from_parts(crate::names::NameKind::FullyQualified, class.split('\\').map(str::to_string).collect())),
            name: name.to_string(),
        },
        Span::dummy(),
    )
}

/// Builds `$this`.
fn this() -> Expr {
    Expr::new(ExprKind::This, Span::dummy())
}

/// Adds the read, write and initialization accessors of one property.
///
/// Static properties and raw instance access use compiler primitives that name one physical
/// slot; ordinary instance access is written as PHP so hooks and coercions apply. Raw variants
/// use the negative index `-1 - index`.
fn property_accessors(class: &str, property: &ClassProperty, index: i64, out: &mut ClassAccessors) {
    let raw = -1 - index;
    if property.is_abstract {
        return;
    }
    let slot = |operation: &str, mut args: Vec<Expr>| {
        args.insert(0, string(class));
        args.insert(1, string(&property.name));
        call(&format!("{}{operation}", crate::reflection_prelude::PRIMITIVE_PREFIX), args)
    };
    if property.is_static {
        out.get.push((index, vec![return_stmt(slot("static_get", vec![]))]));
        out.set.push((index, vec![return_stmt(slot("static_set", vec![variable("v")]))]));
        out.initialized.push((index, vec![return_stmt(slot("static_initialized", vec![]))]));
        return;
    }
    let read = Expr::new(
        ExprKind::PropertyAccess { object: Box::new(this()), property: property.name.clone() },
        Span::dummy(),
    );
    let write = Stmt::new(
        StmtKind::PropertyAssign {
            object: Box::new(this()),
            property: property.name.clone(),
            value: variable("v"),
        },
        Span::dummy(),
    );
    let null = return_stmt(Expr::new(ExprKind::Null, Span::dummy()));
    if !property.hooks.any() || property.hooks.requires_get() || !property.hooks.is_virtual() {
        out.get.push((index, vec![return_stmt(read)]));
    }
    if !property.hooks.any() || property.hooks.set || !property.hooks.is_virtual() {
        out.set.push((index, vec![write, null]));
    }
    if !property.hooks.is_virtual() {
        out.get.push((raw, vec![return_stmt(slot("get", vec![variable("this")]))]));
        out.set.push((raw, vec![return_stmt(slot("set", vec![variable("this"), variable("v")]))]));
        out.initialized.push((index, vec![return_stmt(slot("initialized", vec![variable("this")]))]));
    }
}

/// Builds the first-class callable of one method, bound to its declaring implementation.
fn method_callable(class: &str, method: &ClassMethod) -> Expr {
    let target = if method.is_static {
        CallableTarget::StaticMethod {
            receiver: StaticReceiver::Named(Name::from_parts(crate::names::NameKind::FullyQualified, class.split('\\').map(str::to_string).collect())),
            method: method.name.clone(),
        }
    } else {
        CallableTarget::Method { object: Box::new(this()), method: method.name.clone() }
    };
    Expr::new(ExprKind::FirstClassCallable(target), Span::dummy())
}
