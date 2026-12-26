//! Purpose:
//! Builds the record of every class-like the program can reflect.
//!
//! Called from:
//! - `super::Builder::build()`.
//!
//! Key details:
//! - Source class-likes come from the program with their traits flattened, so member order,
//!   attributes and written types are exact. Traits are flattened the same way.
//! - Class-likes only the checker knows (its injected builtins) come from its class layouts,
//!   which list what each one declares itself.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{
    AttributeGroup, ClassConst, ClassMethod, ClassProperty, EnumCaseDecl, PropertyHooks, Stmt, StmtKind,
    TypeExpr, Visibility,
};
use crate::span::Span;
use crate::types::{ClassInfo, PhpType};

use super::types::type_text;
use super::{Builder, Record, Value};

/// One class-like in the shape every record is built from.
#[derive(Default)]
pub(super) struct ClassLike {
    /// The compiled name, which scopes generated accessors.
    pub(super) name: String,
    kind: &'static str,
    internal: bool,
    pub(super) span: Option<Span>,
    parent: Option<String>,
    interfaces: Vec<String>,
    pub(super) traits: Vec<String>,
    aliases: Vec<(String, String)>,
    pub(super) flags: i64,
    attributes: Vec<AttributeGroup>,
    backing: Option<String>,
    pub(super) cases: Vec<EnumCaseDecl>,
    pub(super) constants: Vec<ClassConst>,
    pub(super) properties: Vec<ClassProperty>,
    pub(super) methods: Vec<ClassMethod>,
    /// How many of the leading methods the engine adds to this source class-like.
    pub(super) engine_methods: usize,
    /// Members a trait supplied: method names as written, properties behind a `$`.
    from_traits: HashSet<String>,
}

impl ClassLike {
    /// Returns what `self` and `parent` name in the types of a member, unless a trait wrote it.
    pub(super) fn relative(&self, member: &str) -> Option<super::types::Relative<'_>> {
        (self.kind != "t" && !self.from_traits.contains(member))
            .then_some(super::types::Relative { class: &self.name, parent: self.parent.as_deref() })
    }

    /// Orders members as the engine binds them: the class's own, then each trait method behind
    /// its aliases.
    fn order_trait_members(&mut self, own_methods: &HashSet<String>, own_properties: &HashSet<String>) {
        let aliased: HashMap<String, String> = self
            .aliases
            .iter()
            .map(|(alias, of)| (php_symbol_key(alias), php_symbol_key(of.rsplit("::").next().unwrap_or(of))))
            .collect();
        let supplied: Vec<String> = self
            .methods
            .iter()
            .map(|method| php_symbol_key(&method.name))
            .filter(|name| !own_methods.contains(name))
            .collect();
        let rank = |name: &str| {
            let at = |name: &str| supplied.iter().position(|other| other == name);
            match aliased.get(name) {
                Some(of) => (at(of).or_else(|| at(name)), false),
                None => (at(name), true),
            }
        };
        self.from_traits.extend(self.methods.iter().map(|method| &method.name).filter(|name| !own_methods.contains(&php_symbol_key(name))).cloned());
        self.from_traits.extend(self.properties.iter().filter(|property| !own_properties.contains(&property.name)).map(|property| format!("${}", property.name)));
        self.methods.sort_by_cached_key(|method| {
            let key = php_symbol_key(&method.name);
            if own_methods.contains(&key) { (None, false) } else { rank(&key) }
        });
        self.properties.sort_by_key(|property| !own_properties.contains(&property.name));
    }

    /// Returns whether this is an interface.
    pub(super) fn is_interface(&self) -> bool {
        self.kind == "i"
    }

    /// Returns whether the engine, not the program, declares this class-like.
    pub(super) fn is_internal(&self) -> bool {
        self.internal
    }
}

/// Lists the source classes that inherit from each class, with their record ids.
fn heirs(classes: &[ClassLike]) -> HashMap<String, Vec<(i64, String)>> {
    let parents: HashMap<&str, &str> = classes
        .iter()
        .filter_map(|class| Some((class.name.as_str(), class.parent.as_deref()?)))
        .collect();
    let mut out: HashMap<String, Vec<(i64, String)>> = HashMap::new();
    for (id, class) in classes.iter().enumerate().filter(|(_, class)| !class.internal) {
        let mut above = parents.get(class.name.as_str());
        while let Some(parent) = above {
            out.entry(parent.to_string()).or_default().push((id as i64, class.name.clone()));
            above = parents.get(parent);
        }
    }
    out
}

impl Builder<'_> {
    /// Returns every class-like's record, keyed by its folded PHP-visible name.
    pub(super) fn class_records(&mut self) -> Vec<(String, Value)> {
        let mut classes = self.source_classes();
        let known: HashSet<String> = classes.iter().map(|class| php_symbol_key(&class.name)).collect();
        classes.extend(self.injected_classes(&known));
        if self.is_reachable("Closure") {
            classes.push(closure_class());
        }
        self.heirs = heirs(&classes);
        let mut out = Vec::new();
        for (id, mut class) in classes.into_iter().enumerate() {
            if class.internal {
                hide_compiler_members(&mut class);
                class.flags = super::engine_classes::modifiers(&class.name).unwrap_or(class.flags);
                super::engine_classes::declare_members(
                    &class.name,
                    &mut class.constants,
                    &mut class.properties,
                    &mut class.methods,
                );
            }
            let id = id as i64;
            let visible = self
                .module
                .class_infos
                .get(&class.name)
                .map_or(class.name.as_str(), |info| info.visible_name(&class.name))
                .to_string();
            let record = self.class_record(id, &class, &visible);
            if visible != class.name && visible.contains('\0') {
                // Runtime frames carry the compiled symbol of an anonymous class.
                out.push((format!("anonymous:{}", class.name), Value::name(&visible)));
            }
            out.push((php_symbol_key(&visible), record));
        }
        out
    }

    /// Returns the class-likes the program declares or names, with everything they inherit.
    ///
    /// `None` means any class can be asked for, because the program lists them at run time.
    pub(super) fn reachable_classes(
        &self,
        program: &[Stmt],
        usage: &crate::prelude_prune::usage::Usage,
    ) -> Option<HashSet<String>> {
        let mut reached = HashSet::new();
        let mut pending: Vec<String> =
            crate::reflection_prelude::reflected_class_names(program, usage)?.into_iter().collect();
        let mut handed = self.returned_classes(usage);
        // The engine throws classes that a `catch` or a type names by an ancestor only.
        let caught = ["throwable", "exception", "error"].into_iter().filter(|name| usage.classes.contains(*name));
        handed.extend(caught.map(str::to_string));
        let by_key: HashMap<String, (&String, &ClassInfo)> =
            self.module.class_infos.iter().map(|(name, info)| (php_symbol_key(name), (name, info))).collect();
        let interfaces: HashMap<String, &Vec<String>> =
            self.module.interface_infos.iter().map(|(name, info)| (php_symbol_key(name), &info.parents)).collect();
        let mut given = HashSet::new();
        loop {
            while let Some(key) = handed.pop() {
                if given.insert(key.clone()) {
                    handed.extend(internal_heirs(&key, &by_key));
                    pending.push(key);
                }
            }
            let Some(key) = pending.pop() else { break };
            if !reached.insert(key.clone()) {
                continue;
            }
            if let Some((_, info)) = by_key.get(&key) {
                let inherited = info.parent.iter().chain(&info.interfaces).chain(&info.used_traits);
                pending.extend(inherited.map(|name| php_symbol_key(name.trim_start_matches('\\'))));
                if info.is_internal {
                    info.methods.iter().chain(&info.static_methods)
                        .filter(|(method, _)| usage.methods.contains(&php_symbol_key(method)))
                        .for_each(|(_, sig)| object_classes(&sig.return_type, &mut handed));
                    info.properties.iter().filter(|(property, _)| !property.starts_with("__"))
                        .for_each(|(_, ty)| object_classes(ty, &mut handed));
                }
            }
            if let Some(parents) = interfaces.get(&key) {
                pending.extend(parents.iter().map(|name| php_symbol_key(name.trim_start_matches('\\'))));
            }
        }
        Some(reached)
    }

    /// Returns the classes of the objects the called internal functions hand out: a program can
    /// reflect `simplexml_load_string($text)` without ever writing `SimpleXMLElement`.
    fn returned_classes(&self, usage: &crate::prelude_prune::usage::Usage) -> Vec<String> {
        let mut out = Vec::new();
        for (name, sig) in &self.check.functions {
            if usage.functions.contains(&php_symbol_key(name)) {
                object_classes(&sig.return_type, &mut out);
            }
        }
        for contract in usage.functions.iter().filter_map(|name| elephc_builtin_contract::lookup(name)) {
            super::internals::returned_class(contract.returns, &mut out);
        }
        out
    }

    /// Returns whether a class-like's record can be asked for.
    fn is_reachable(&self, name: &str) -> bool {
        self.reachable.as_ref().is_none_or(|reachable| reachable.contains(&php_symbol_key(name)))
    }

    /// Builds one class record and collects the accessors of its members.
    fn class_record(&mut self, id: i64, class: &ClassLike, visible: &str) -> Value {
        let mut record = Record::default();
        record.set("n", Value::name(visible));
        record.set("id", Value::Int(id));
        record.set("kind", Value::str(class.kind));
        record.set("flags", Value::Int(class.flags));
        record.set("int", Value::Bool(class.internal));
        if class.internal {
            let module = elephc_builtin_contract::lookup_class(visible).map(|class| class.module.registered_name());
            record.set("ext", Value::opt_str(module.map(str::to_string)));
        }
        record.set("parent", class.parent.as_deref().map_or(Value::Null, Value::name));
        record.set("if", names(&class.interfaces));
        if let Some(ordered) = super::engine_classes::interfaces(&class.name).filter(|_| class.internal) {
            let implemented = self.implemented_interfaces(class);
            let listed = ordered.iter().filter(|name| implemented.contains(&php_symbol_key(name)));
            record.set("ia", Value::List(listed.map(|name| Value::str(*name)).collect()));
        }
        record.set("tr", names(&class.traits));
        record.set(
            "alias",
            Value::Map(class.aliases.iter().map(|(alias, of)| (alias.clone(), Value::name(of))).collect()),
        );
        if !crate::types::builtin_classes::class_allows_clone(&class.name, &self.module.class_infos) {
            record.set("noclone", Value::Bool(true));
        }
        record.set("anon", Value::Bool(visible.contains("@anonymous")));
        record.set("back", Value::opt_str(class.backing.clone()));
        record.set("attr", self.attributes(Some(&class.name), &class.attributes));
        if let Some(span) = class.span.filter(|_| !class.internal) {
            self.location(&mut record, span);
            self.doc(&mut record, span);
        }
        let mut accessors = super::ClassAccessors::default();
        record.set("c", self.constant_records(class));
        record.set("p", self.property_records(class, &mut accessors));
        record.set("m", self.method_records(class, &mut accessors));
        record.set("tm", self.late_trait_methods(class).map_or(Value::Bool(false), Value::Int));
        let optional = self.reachable.is_none() && super::members::needs_regex(&class.name);
        if self.module.class_infos.contains_key(&class.name) && !optional {
            self.accessors.push((id, class.name.clone(), accessors));
        }
        record.finish()
    }

    /// Returns the folded names of every interface an internal class-like implements or extends.
    fn implemented_interfaces(&self, class: &ClassLike) -> HashSet<String> {
        let mut reached = HashSet::new();
        let info = self.module.class_infos.get(&class.name);
        let inherited = info.into_iter().flat_map(|info| &info.interfaces);
        let mut pending: Vec<String> = class.interfaces.iter().chain(inherited).cloned().collect();
        if class.methods.iter().any(|method| method.name.eq_ignore_ascii_case("__toString")) {
            pending.push("Stringable".to_string());
        }
        while let Some(name) = pending.pop() {
            let name = name.trim_start_matches('\\');
            if reached.insert(php_symbol_key(name)) {
                if let Some(info) = self.module.interface_infos.get(name) {
                    pending.extend(info.parents.iter().cloned());
                }
            }
        }
        reached
    }

    /// Flattens the class-likes declared in source, in declaration order.
    fn source_classes(&self) -> Vec<ClassLike> {
        let mut declared: Vec<(&String, &Stmt)> = self
            .declarations
            .iter()
            .map(|(key, stmt)| (key, *stmt))
            .filter(|(_, stmt)| !matches!(stmt.kind, StmtKind::FunctionDecl { .. }))
            .collect();
        // Compiler-built declarations share one empty span, so their name decides.
        declared.sort_by_key(|(key, stmt)| (stmt.span.source_id(), stmt.span.line, stmt.span.col, *key));
        let statements: Vec<&Stmt> = declared.into_iter().map(|(_, stmt)| stmt).collect();
        // Flattening composes classes only, so a trait is also presented as a class that
        // declares the same members.
        let mut program: Vec<Stmt> = statements.iter().map(|stmt| (*stmt).clone()).collect();
        for stmt in &statements {
            if let StmtKind::TraitDecl { name, trait_uses, properties, methods, constants, .. } = &stmt.kind {
                program.push(Stmt::new(
                    StmtKind::ClassDecl {
                        name: trait_key(name),
                        generics: None,
                        extends: None,
                        implements: Vec::new(),
                        is_abstract: true,
                        is_final: false,
                        is_readonly_class: false,
                        trait_uses: trait_uses.clone(),
                        properties: properties.clone(),
                        methods: methods.clone(),
                        constants: constants.clone(),
                    },
                    stmt.span,
                ));
            }
        }
        let (classes, mut enums, _, _) = crate::types::traits::flatten_classes(&program, &HashSet::new());
        let mut classes: HashMap<_, _> = classes.into_iter().map(|class| (class.name.clone(), class)).collect();
        let mut out = Vec::new();
        for stmt in statements {
            let mut class = ClassLike {
                internal: !super::is_program_source(stmt),
                span: Some(stmt.span),
                attributes: stmt.attributes.clone(),
                ..ClassLike::default()
            };
            let flattened = match &stmt.kind {
                StmtKind::ClassDecl { name, is_abstract, is_final, is_readonly_class, .. } => {
                    class.kind = "c";
                    class.flags = i64::from(*is_abstract) * 64
                        + i64::from(*is_final) * 32
                        + i64::from(*is_readonly_class) * 65536;
                    class.name = name.clone();
                    classes.remove(name)
                }
                StmtKind::TraitDecl { name, .. } => {
                    class.kind = "t";
                    class.name = name.clone();
                    classes.remove(&trait_key(name))
                }
                StmtKind::EnumDecl { name, backing_type, cases, .. } => {
                    class.kind = "e";
                    class.flags = 32;
                    class.name = name.clone();
                    class.backing = backing_type.as_ref().map(type_text);
                    class.cases = cases.clone();
                    enums.remove(name)
                }
                StmtKind::InterfaceDecl { name, extends, properties, methods, constants, .. } => {
                    class.kind = "i";
                    class.name = name.clone();
                    class.interfaces = extends.iter().map(|name| self.class_name(name.as_canonical())).collect();
                    class.properties = properties.clone();
                    class.methods = methods.clone();
                    class.constants = constants.clone();
                    None
                }
                _ => continue,
            };
            if let Some(flattened) = flattened {
                class.parent = flattened.extends.map(|name| self.class_name(name));
                class.interfaces = flattened.implements.into_iter().map(|name| self.class_name(name)).collect();
                class.traits = flattened.used_traits;
                class.aliases = flattened.trait_aliases;
                class.properties = flattened.properties;
                class.methods = flattened.methods;
                class.constants = flattened.constants;
                if let StmtKind::ClassDecl { methods, .. } | StmtKind::EnumDecl { methods, .. } = &stmt.kind {
                    let own_methods = methods.iter().map(|method| php_symbol_key(&method.name)).collect();
                    let own_properties = match &stmt.kind {
                        StmtKind::ClassDecl { properties, .. } => properties.iter().map(|property| property.name.clone()).collect(),
                        _ => HashSet::new(),
                    };
                    class.order_trait_members(&own_methods, &own_properties);
                }
            }
            if !self.is_reachable(&class.name) {
                continue;
            }
            if class.kind == "e" {
                class.interfaces.push("UnitEnum".to_string());
                if class.backing.is_some() {
                    class.interfaces.push("BackedEnum".to_string());
                }
            }
            if class.kind == "e" {
                add_enum_members(&mut class);
            }
            out.push(class);
        }
        out
    }

    /// Returns the class-likes only the checker declares, in name order.
    fn injected_classes(&self, known: &HashSet<String>) -> Vec<ClassLike> {
        let mut out = Vec::new();
        let mut names: Vec<_> = self
            .module
            .class_infos
            .keys()
            .chain(self.module.interface_infos.keys())
            .filter(|name| !known.contains(&php_symbol_key(name)) && !name.starts_with("__") && self.is_reachable(name))
            .collect();
        names.sort();
        names.dedup();
        for name in names {
            if let Some(info) = self.module.class_infos.get(name) {
                out.push(self.injected_class(name, info));
            } else if let Some(info) = self.module.interface_infos.get(name) {
                out.push(ClassLike {
                    name: name.clone(),
                    kind: "i",
                    internal: true,
                    interfaces: info.parents.clone(),
                    methods: info.method_decls.clone(),
                    constants: info
                        .constant_order
                        .iter()
                        .filter(|constant| info.constant_declaring_interfaces.get(*constant).is_none_or(|owner| owner == name))
                        .filter_map(|constant| Some(constant_decl(constant, info.constants.get(constant)?.clone(), info.constant_types.get(constant).cloned(), Visibility::Public)))
                        .collect(),
                    ..ClassLike::default()
                });
            }
        }
        out
    }

    /// Rebuilds the own declarations of a checker-injected class from its layout.
    fn injected_class(&self, name: &str, info: &ClassInfo) -> ClassLike {
        let own = |owners: &HashMap<String, String>, member: &str| {
            owners.get(member).is_none_or(|owner| owner == name)
        };
        let mut properties = Vec::new();
        for (index, (property, ty)) in info.properties.iter().enumerate() {
            if property.starts_with("__") || !own(&info.property_declaring_classes, property) {
                continue;
            }
            properties.push(ClassProperty {
                name: property.clone(),
                visibility: info.property_visibilities.get(property).cloned().unwrap_or(Visibility::Public),
                set_visibility: info.property_set_visibilities.get(property).cloned(),
                type_expr: info
                    .property_declared_slots
                    .get(index)
                    .copied()
                    .unwrap_or(false)
                    .then(|| super::types::from_php_type(ty)),
                hooks: info.property_hooks.get(property).cloned().unwrap_or_else(PropertyHooks::none),
                readonly: info.readonly_properties.contains(property),
                is_final: info.final_properties.contains(property),
                is_static: false,
                is_abstract: false,
                by_ref: false,
                is_promoted: false,
                default: info.defaults.get(index).cloned().flatten(),
                span: Span::dummy(),
                attributes: Vec::new(),
            });
        }
        ClassLike {
            name: name.to_string(),
            kind: if self.module.enum_infos.contains_key(name) { "e" } else { "c" },
            internal: true,
            parent: info.parent.clone(),
            interfaces: if info.declared_interfaces.is_empty() {
                let parent = info.parent.as_ref().and_then(|parent| self.module.class_infos.get(parent));
                let inherited = |name: &&String| parent.is_some_and(|parent| parent.interfaces.contains(name));
                info.interfaces.iter().filter(|name| !inherited(name)).cloned().collect()
            } else {
                info.declared_interfaces.clone()
            },
            flags: i64::from(info.is_abstract) * 64 + i64::from(info.is_final) * 32,
            backing: self
                .module
                .enum_infos
                .get(name)
                .and_then(|info| info.backing_type.as_ref())
                .map(|ty| type_text(&super::types::from_php_type(ty))),
            cases: self.module.enum_infos.get(name).map_or_else(Vec::new, |info| {
                info.cases
                    .iter()
                    .map(|case| EnumCaseDecl {
                        name: case.name.clone(),
                        value: None,
                        span: Span::dummy(),
                        attributes: Vec::new(),
                    })
                    .collect()
            }),
            constants: info
                .constant_order
                .iter()
                .filter_map(|constant| {
                    Some(constant_decl(
                        constant,
                        info.constants.get(constant)?.clone(),
                        info.constant_types.get(constant).cloned(),
                        info.constant_visibilities.get(constant).cloned().unwrap_or(Visibility::Public),
                    ))
                })
                .collect(),
            properties,
            methods: info.method_decls.clone(),
            attributes: matches!(name, "stdClass" | "__PHP_Incomplete_Class")
                .then(|| crate::synthetic_class::attr("AllowDynamicProperties", Vec::new()))
                .into_iter()
                .collect(),
            ..ClassLike::default()
        }
    }

    /// Returns a class name in its declared spelling.
    fn class_name(&self, name: String) -> String {
        name.trim_start_matches('\\').to_string()
    }
}

/// Declares the members PHP itself gives an enum: its case properties and its static methods.
fn add_enum_members(class: &mut ClassLike) {
    let property = |name: &str, ty: TypeExpr| ClassProperty {
        name: name.to_string(),
        visibility: Visibility::Public,
        set_visibility: None,
        type_expr: Some(ty),
        hooks: PropertyHooks::none(),
        readonly: true,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: None,
        span: Span::dummy(),
        attributes: Vec::new(),
    };
    let method = |name: &str, takes_value: bool, returns: TypeExpr| {
        let mut method = crate::synthetic_class::method(name).static_().returns(returns);
        if takes_value {
            method = method.param("value", TypeExpr::Union(vec![TypeExpr::Str, TypeExpr::Int]));
        }
        let mut method = method.body(Vec::new()).build();
        method.span = Span::dummy();
        method
    };
    let mut properties = vec![property("name", TypeExpr::Str)];
    let mut methods = vec![method("cases", false, TypeExpr::Named("array".into()))];
    if let Some(backing) = &class.backing {
        properties.push(property("value", if backing == "int" { TypeExpr::Int } else { TypeExpr::Str }));
        let itself = || TypeExpr::Named("static".into());
        methods.push(method("from", true, itself()));
        methods.push(method("tryFrom", true, TypeExpr::Nullable(Box::new(itself()))));
    }
    class.engine_methods = methods.len();
    class.properties.splice(0..0, properties);
    class.methods.splice(0..0, methods);
}

/// Declares `Closure`, which the compiler implements without a class layout.
fn closure_class() -> ClassLike {
    let named = |name: &str| TypeExpr::Named(name.into());
    let optional = |ty: TypeExpr| TypeExpr::Nullable(Box::new(ty));
    let scope = || TypeExpr::Union(vec![named("object"), TypeExpr::Str, TypeExpr::Void]);
    let new_scope = || crate::parser::ast::Expr::new(crate::parser::ast::ExprKind::StringLiteral("static".to_string()), Span::dummy());
    let method = crate::synthetic_class::method;
    let methods = [
        method("__construct").private(),
        method("bind")
            .static_()
            .param("closure", named("Closure"))
            .param("newThis", optional(named("object")))
            .param_default("newScope", scope(), new_scope())
            .returns(optional(named("Closure"))),
        method("bindTo")
            .param("newThis", optional(named("object")))
            .param_default("newScope", scope(), new_scope())
            .returns(optional(named("Closure"))),
        method("call").param("newThis", named("object")).variadic("args", Some(named("mixed"))).returns(named("mixed")),
        method("fromCallable").static_().param("callback", named("callable")).returns(named("Closure")),
        method("getCurrent").static_().returns(named("Closure")),
    ];
    ClassLike {
        name: "Closure".to_string(),
        kind: "c",
        internal: true,
        flags: 32,
        methods: methods
            .into_iter()
            .map(|method| {
                let mut method = method.body(Vec::new()).build();
                method.span = Span::dummy();
                method
            })
            .collect(),
        ..ClassLike::default()
    }
}

/// Drops the storage and helpers an engine class carries for the compiler only.
///
/// PHP keeps such state in C; the only non-public properties its classes declare are those of
/// the throwables.
fn hide_compiler_members(class: &mut ClassLike) {
    let contract = elephc_builtin_contract::lookup_class(&class.name);
    let throwable = matches!(class.name.as_str(), "Exception" | "Error" | "ErrorException");
    class.properties.retain(|property| {
        !property.name.starts_with("__")
            && (throwable || property.visibility == Visibility::Public)
            && contract.is_none_or(|contract| !contract.property_is_hidden(&property.name))
    });
    for method in &mut class.methods {
        if method.variadic.as_deref().is_some_and(|name| name.starts_with("__elephc_")) {
            (method.variadic, method.variadic_type) = (None, None);
        }
    }
    class.methods.retain(|method| {
        // The compiled `PDOException::getCode()` returns the SQLSTATE; PHP only has the inherited
        // one (#1440).
        !(class.name == "PDOException" && method.name.eq_ignore_ascii_case("getCode"))
            && !method.name.starts_with("__elephc") && contract.is_none_or(|contract| contract.method_is_php_visible(&method.name))
    });
}

/// Returns the folded names of the internal classes a value typed `key` can be an instance of.
///
/// Among interfaces only `Throwable` is followed: the engine creates every other object itself,
/// from a function or property that names its class.
fn internal_heirs(key: &str, classes: &HashMap<String, (&String, &ClassInfo)>) -> Vec<String> {
    classes
        .iter()
        .filter(|(_, (_, info))| info.is_internal)
        .filter(|(_, (_, info))| {
            info.parent.as_ref().is_some_and(|parent| php_symbol_key(parent.trim_start_matches('\\')) == key)
                || key == "throwable" && info.interfaces.iter().any(|name| name.eq_ignore_ascii_case("Throwable"))
        })
        .map(|(heir, _)| heir.clone())
        .collect()
}

/// Adds the folded class names a type mentions.
fn object_classes(ty: &PhpType, out: &mut Vec<String>) {
    match ty {
        PhpType::Object(name) if !name.is_empty() => out.push(php_symbol_key(name.trim_start_matches('\\'))),
        PhpType::Union(members) => members.iter().for_each(|member| object_classes(member, out)),
        _ => {}
    }
}

/// Names the class form of a trait, which no source class can spell.
fn trait_key(name: &str) -> String {
    format!("{name} trait")
}

/// Encodes a list of names.
fn names(names: &[String]) -> Value {
    Value::List(names.iter().map(|name| Value::str(name.trim_start_matches('\\'))).collect())
}

/// Builds a constant declaration from checker layout fields.
fn constant_decl(
    name: &str,
    value: crate::parser::ast::Expr,
    type_expr: Option<TypeExpr>,
    visibility: Visibility,
) -> ClassConst {
    ClassConst {
        name: name.to_string(),
        visibility,
        is_final: false,
        type_expr,
        value,
        span: Span::dummy(),
        attributes: Vec::new(),
    }
}
