//! Purpose:
//! Scans PHP AST subtrees for declaration references and dynamic lookup hazards.
//! Supplies executable-root and per-declaration dependency and hazard summaries.
//!
//! Called from:
//! - `crate::optimize::reachability::graph` and the web prelude injector.
//!
//! Key details:
//! - Names use PHP case-insensitive keys after namespace resolution.
//! - Unknown runtime lookup widens hazards; it never guesses a declaration is unreachable.
//! - Local receiver facts union known classes and remain poisoned after any opaque write.
//! - Reachable global aliases and by-reference call arguments invalidate cross-scope facts.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

use crate::names::{php_symbol_key, property_hook_get_method, property_hook_set_method};
use crate::parser::ast::{
    AttributeGroup, BinOp, ClassConst, ClassMethod, ClassProperty, Expr, ExprKind, Stmt, StmtKind,
    TraitUse, TypeExpr,
};
use crate::types::{CheckResult, FunctionSig};
use std::sync::Arc;

mod expressions;

/// References and hazards found in one AST subtree.
#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub functions: HashSet<String>,
    pub classes: HashSet<String>,
    pub methods: HashSet<(String, String, bool)>,
    pub externs: HashSet<String>,
    pub hazards: Hazards,
    /// Free-function names spelled outside a direct call (string literals, literal callable
    /// arguments, first-class callables), as PHP case-folded keys.
    pub indirect_functions: HashSet<String>,
    pub(crate) scoped_methods: HashSet<(String, String, bool)>,
    pub(crate) wildcard_methods: HashSet<(String, bool)>,
    pub(crate) instantiated_classes: HashSet<String>,
    pub(crate) instantiated_subclass_roots: HashSet<String>,
    pub(crate) required_libraries: HashSet<String>,
    pub(crate) class_alias_targets: HashSet<String>,
    /// Libraries whose bridge runtime a builtin call reaches; a subset of
    /// `required_libraries` that excludes identity-only requirements.
    pub(crate) runtime_bridge_libraries: HashSet<String>,
    pub(crate) global_aliases: HashSet<String>,
    /// Variables called as `$f(...)` whose every binding in the scanned scope is a known
    /// callable (closure, first-class callable, or an alias of one). Such a call
    /// raises no function hazard locally, but a `global $f` or `$GLOBALS['f']` write in another
    /// scope can rebind the variable, so the graph raises the hazard when one exists.
    pub(crate) resolved_callable_calls: HashSet<String>,
    pub(crate) dynamic_global_alias: bool,
    pub(crate) variable_methods: HashMap<String, HashSet<(String, bool)>>,
    /// Classes a literal `eval` fragment names, or declares over an existing declaration. The
    /// interpreter resolves their members from runtime metadata (constructors, destructors,
    /// clone hooks, static properties, abstract/final checks, duplicate-declaration checks), so
    /// the graph keeps them whole rather than member by member.
    pub(crate) fragment_classes: HashSet<String>,
}

/// Runtime lookup shapes that require conservative keep-set widening.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hazards {
    pub enumerates_functions: bool,
    pub dynamic_function: bool,
    pub dynamic_method: bool,
    pub dynamic_class: bool,
    /// A literal `eval` fragment that parsed was scanned as inline code instead of widening the
    /// dynamic hazards. The interpreter still runs it, so the graph roots the core classes the
    /// interpreter can conjure without the fragment naming them.
    pub literal_eval: bool,
    /// Interpreted code whose contents are not readable here (an `eval` of a runtime string,
    /// an unparsable fragment, an include inside a fragment) runs, so any function can be
    /// called by name with arguments nothing visible built.
    pub unseen_callers: bool,
    /// A `ReflectionFunction` or `ReflectionMethod` is constructed.
    pub reflection_callable_class: bool,
    /// A method named `invoke`, `invokeArgs` or `getClosure` is called, the Reflection ways to
    /// run a function with an argument list nothing visible built.
    pub reflection_invoke_name: bool,
}

impl Usage {
    /// Unions another subtree summary into this one.
    pub(crate) fn merge(&mut self, other: Self) {
        self.functions.extend(other.functions);
        self.indirect_functions.extend(other.indirect_functions);
        self.classes.extend(other.classes);
        self.methods.extend(other.methods);
        self.externs.extend(other.externs);
        self.scoped_methods.extend(other.scoped_methods);
        self.wildcard_methods.extend(other.wildcard_methods);
        self.instantiated_classes.extend(other.instantiated_classes);
        self.instantiated_subclass_roots
            .extend(other.instantiated_subclass_roots);
        self.required_libraries.extend(other.required_libraries);
        self.class_alias_targets.extend(other.class_alias_targets);
        self.runtime_bridge_libraries.extend(other.runtime_bridge_libraries);
        self.global_aliases.extend(other.global_aliases);
        self.resolved_callable_calls.extend(other.resolved_callable_calls);
        self.dynamic_global_alias |= other.dynamic_global_alias;
        self.fragment_classes.extend(other.fragment_classes);
        for (variable, methods) in other.variable_methods {
            self.variable_methods
                .entry(variable)
                .or_default()
                .extend(methods);
        }
        self.hazards.enumerates_functions |= other.hazards.enumerates_functions;
        self.hazards.dynamic_function |= other.hazards.dynamic_function;
        self.hazards.dynamic_method |= other.hazards.dynamic_method;
        self.hazards.dynamic_class |= other.hazards.dynamic_class;
        self.hazards.literal_eval |= other.hazards.literal_eval;
        self.hazards.unseen_callers |= other.hazards.unseen_callers;
        self.hazards.reflection_callable_class |= other.hazards.reflection_callable_class;
        self.hazards.reflection_invoke_name |= other.hazards.reflection_invoke_name;
    }

    /// Returns whether a free function is referenced using PHP lookup semantics.
    #[allow(dead_code)]
    pub fn references_function(&self, name: &str) -> bool {
        self.functions.contains(&php_symbol_key(name))
    }
}

/// Scans every statement and declaration body in a program.
pub fn scan_program(program: &[Stmt]) -> Usage {
    Scanner::default().scan_program(program, true)
}

/// Scans one statement and every nested declaration body.
#[allow(dead_code)]
pub fn scan_stmt(stmt: &Stmt) -> Usage {
    Scanner::default().scan_program(std::slice::from_ref(stmt), true)
}

/// Scans a parsed literal `eval` fragment as the inline code it will run as, declarations
/// included, with a runtime `include` widened to every dynamic hazard because the included
/// file's contents are not readable here.
pub fn scan_eval_fragment(program: &[Stmt]) -> Usage {
    Scanner {
        in_eval_fragment: true,
        ..Scanner::default()
    }
    .scan_program(program, true)
}

/// Scans only executable roots, omitting declaration bodies until their nodes become live.
pub(super) fn scan_executable_program(
    program: &[Stmt],
    call_signatures: &CallSignatureIndex,
) -> Usage {
    Scanner {
        call_signatures: Some(call_signatures),
        ..Scanner::default()
    }
    .scan_program(program, false)
}

/// Scans one function declaration's contract and body without treating the declaration as a root.
pub(super) fn scan_function(stmt: &Stmt, call_signatures: &CallSignatureIndex) -> Usage {
    let mut scanner = Scanner {
        call_signatures: Some(call_signatures),
        ..Scanner::default()
    };
    scanner.scan_attributes(&stmt.attributes);
    if let StmtKind::FunctionDecl {
        name,
        params,
        param_attributes,
        variadic_type,
        return_type,
        body,
        ..
    } = &stmt.kind
    {
        scanner.current_function = Some(name.clone());
        scanner.scan_parameter_attributes(param_attributes);
        scanner.scan_params(params, variadic_type.as_ref(), return_type.as_ref());
        scanner.scan_nested(body, false);
    }
    scanner.finish()
}

/// Scans one method's annotations, defaults, attributes, and body in its declaring class.
pub(super) fn scan_method(
    method: &ClassMethod,
    class_name: &str,
    parent_class: Option<&str>,
    call_signatures: &CallSignatureIndex,
) -> Usage {
    let mut scanner = Scanner {
        current_class: Some(class_name.to_string()),
        parent_class: parent_class.map(str::to_string),
        call_signatures: Some(call_signatures),
        ..Scanner::default()
    };
    scanner.scan_method(method);
    scanner.finish()
}

/// Scans declaration-level class dependencies without traversing method bodies.
pub(super) fn scan_class_shell(stmt: &Stmt) -> Usage {
    let mut scanner = Scanner::default();
    scanner.scan_attributes(&stmt.attributes);
    match &stmt.kind {
        StmtKind::ClassDecl {
            name,
            extends,
            implements,
            trait_uses,
            properties,
            constants,
            ..
        } => {
            scanner.current_class = Some(name.clone());
            scanner.parent_class = extends.as_ref().map(|name| name.as_str().to_string());
            if let Some(parent) = extends {
                scanner.record_class(parent.as_str());
            }
            for interface in implements {
                scanner.record_class(interface.as_str());
            }
            scanner.scan_trait_uses(trait_uses);
            scanner.scan_properties(properties);
            scanner.scan_constants(constants);
        }
        StmtKind::EnumDecl {
            name,
            backing_type,
            cases,
            implements,
            trait_uses,
            constants,
            ..
        } => {
            scanner.current_class = Some(name.clone());
            if let Some(ty) = backing_type {
                scanner.scan_type(ty);
            }
            for interface in implements {
                scanner.record_class(interface.as_str());
            }
            scanner.scan_trait_uses(trait_uses);
            for case in cases {
                scanner.scan_attributes(&case.attributes);
                if let Some(value) = &case.value {
                    scanner.scan_expr(value);
                }
            }
            scanner.scan_constants(constants);
        }
        StmtKind::InterfaceDecl {
            name,
            extends,
            properties,
            constants,
            ..
        } => {
            scanner.current_class = Some(name.clone());
            for parent in extends {
                scanner.record_class(parent.as_str());
            }
            scanner.scan_properties(properties);
            scanner.scan_constants(constants);
        }
        StmtKind::TraitDecl {
            name,
            trait_uses,
            properties,
            constants,
            ..
        } => {
            scanner.current_class = Some(name.clone());
            scanner.scan_trait_uses(trait_uses);
            scanner.scan_properties(properties);
            scanner.scan_constants(constants);
        }
        _ => {}
    }
    scanner.usage
}

#[derive(Default)]
struct Scanner<'a> {
    usage: Usage,
    variable_classes: HashMap<String, HashSet<String>>,
    variable_callables: HashMap<String, HashSet<String>>,
    /// Variables bound to at least one known callable (closure, first-class callable, alias
    /// of a variable).
    callable_candidates: HashSet<String>,
    /// Variables with a binding that is not a known callable: parameters, by-reference writes,
    /// list/foreach/catch targets, computed values.
    callable_opaque: HashSet<String>,
    /// `(variable, source)` edges from `$variable = $source` assignments.
    callable_aliases: Vec<(String, String)>,
    /// Variables called through `$f(...)`.
    called_variables: HashSet<String>,
    /// Variables bound to a plain function-name string literal (or a choice between such
    /// literals), with the names. Kept apart from `callable_opaque` so `$f(...)` keeps treating a
    /// string as opaque while `is_callable($f)` / `call_user_func($f)` can read the closed set.
    literal_callable_bindings: HashMap<String, HashSet<String>>,
    /// Variables handed to `is_callable()` / `call_user_func*()` as the callback.
    string_callable_uses: Vec<String>,
    /// `extract()`-style writes that can rebind any local by name.
    dynamic_variable_writes: bool,
    definitely_non_object_variables: HashSet<String>,
    invalidated_variables: HashSet<String>,
    current_class: Option<String>,
    current_method: Option<String>,
    current_function: Option<String>,
    parent_class: Option<String>,
    call_signatures: Option<&'a CallSignatureIndex>,
    /// True while scanning the parsed source of a literal `eval`, where an `include` is a
    /// runtime lookup rather than something the resolver already inlined.
    in_eval_fragment: bool,
}

/// Checker-validated signatures used to recognize callable and by-reference arguments.
#[derive(Debug, Default)]
pub(super) struct CallSignatureIndex {
    functions: HashMap<String, Arc<FunctionSig>>,
    methods: HashMap<(String, String, bool), Arc<FunctionSig>>,
    /// Every class's signature for one `(method key, is static)`, in class-key order: a call
    /// whose receiver class is unknown asks for all of them, which used to scan and deep-clone
    /// the whole method table per call site.
    methods_by_name: HashMap<(String, bool), Vec<Arc<FunctionSig>>>,
    class_parents: HashMap<String, Option<String>>,
    /// Declared types of instance properties by `(class key, property name)`, read from the
    /// AST rather than the checker (which also infers types for untyped properties). php checks
    /// every write to a typed property, so `$this->service->m()` dispatches within that type.
    property_types: HashMap<(String, String), TypeExpr>,
}

impl CallSignatureIndex {
    /// Builds case-insensitive free-function and class-method signature indexes.
    pub(super) fn from_check_result(check_result: &CheckResult) -> Self {
        let mut functions: HashMap<_, _> = check_result
            .functions
            .iter()
            .map(|(name, signature)| (php_symbol_key(name), Arc::new(signature.clone())))
            .collect();
        for (name, signature) in &check_result.extern_functions {
            functions.entry(php_symbol_key(name)).or_insert_with(|| Arc::new(FunctionSig { decl_line: 0,
                params: signature.params.clone(),
                param_type_exprs: vec![None; signature.params.len()],
                param_attributes: vec![Vec::new(); signature.params.len()],
                defaults: vec![None; signature.params.len()],
                return_type: signature.return_type.clone(),
                by_ref_return: false,
                ref_params: vec![false; signature.params.len()],
                declared_params: vec![true; signature.params.len()],
                variadic: None,
                deprecation: None,
                is_generator: false,
                declared_return: true,
            }));
        }
        let methods: HashMap<_, _> = check_result
            .classes
            .iter()
            .flat_map(|(class, info)| {
                let class = php_symbol_key(class);
                info.methods
                    .iter()
                    .map({
                        let class = class.clone();
                        move |(method, signature)| {
                            (
                                (class.clone(), php_symbol_key(method), false),
                                Arc::new(signature.clone()),
                            )
                        }
                    })
                    .chain(info.static_methods.iter().map({
                        let class = class.clone();
                        move |(method, signature)| {
                            (
                                (class.clone(), php_symbol_key(method), true),
                                Arc::new(signature.clone()),
                            )
                        }
                    }))
            })
            .collect();
        let mut by_name: HashMap<(String, bool), Vec<(&str, Arc<FunctionSig>)>> = HashMap::default();
        for ((class, method, is_static), signature) in &methods {
            by_name
                .entry((method.clone(), *is_static))
                .or_default()
                .push((class.as_str(), Arc::clone(signature)));
        }
        let methods_by_name = by_name
            .into_iter()
            .map(|(key, mut owners)| {
                owners.sort_unstable_by(|left, right| left.0.cmp(right.0));
                (key, owners.into_iter().map(|(_, signature)| signature).collect())
            })
            .collect();
        let class_parents = check_result
            .classes
            .iter()
            .map(|(class, info)| {
                (
                    php_symbol_key(class),
                    info.parent.as_deref().map(php_symbol_key),
                )
            })
            .collect();
        Self {
            functions,
            methods,
            methods_by_name,
            class_parents,
            property_types: HashMap::default(),
        }
    }

    /// Adds the declared types of every typed instance property of `program`'s classes,
    /// promoted constructor parameters included.
    pub(super) fn with_declared_property_types(mut self, program: &[Stmt]) -> Self {
        crate::parser::ast::visit::walk_stmts(program, &mut |stmt| {
            if let StmtKind::ClassDecl { name, properties, .. } = &stmt.kind {
                let class = php_symbol_key(name);
                for property in properties.iter().filter(|property| !property.is_static) {
                    if let Some(ty) = &property.type_expr {
                        self.property_types
                            .insert((class.clone(), property.name.clone()), ty.clone());
                    }
                }
            }
        });
        self
    }

    /// The declared type of instance property `property` as seen from `class`: its own
    /// declaration or the nearest ancestor's. `None` when no class of the chain types it.
    pub(super) fn property_type(&self, class: &str, property: &str) -> Option<&TypeExpr> {
        let mut current = Some(php_symbol_key(class));
        let mut seen = HashSet::default();
        while let Some(candidate) = current {
            if !seen.insert(candidate.clone()) {
                return None;
            }
            if let Some(ty) = self.property_types.get(&(candidate.clone(), property.to_string())) {
                return Some(ty);
            }
            current = self.class_parents.get(&candidate).cloned().flatten();
        }
        None
    }

    /// Returns the signature of one direct free-function call.
    fn function(&self, name: &str) -> Option<Arc<FunctionSig>> {
        self.functions
            .get(name)
            .cloned()
            .or_else(|| crate::builtins::registry::function_sig(name).map(Arc::new))
    }

    /// Returns every possible signature for a method call over the known receiver set.
    pub(super) fn method(
        &self,
        classes: &HashSet<String>,
        method: &str,
        is_static: bool,
    ) -> Vec<Arc<FunctionSig>> {
        if classes.is_empty() {
            self.methods_by_name
                .get(&(method.to_string(), is_static))
                .cloned()
                .unwrap_or_default()
        } else {
            classes
                .iter()
                .filter_map(|class| {
                    self.methods
                        .get(&(class.clone(), method.to_string(), is_static))
                        .cloned()
                })
            .collect()
        }
    }

    /// Returns whether a direct free-function call can yield an object.
    fn function_returns_object(&self, name: &str) -> Option<bool> {
        self.function(php_symbol_key(name.trim_start_matches('\\')).as_str())
            .map(|signature| php_type_may_be_object(&signature.return_type))
    }

    /// Returns whether a method call can yield an object, or `None` when no signature is known.
    fn method_returns_object(
        &self,
        classes: &HashSet<String>,
        method: &str,
        is_static: bool,
    ) -> Option<bool> {
        let signatures = self.method(classes, &php_symbol_key(method), is_static);
        if signatures.is_empty() {
            None
        } else {
            Some(
                signatures
                    .iter()
                    .any(|signature| php_type_may_be_object(&signature.return_type)),
            )
        }
    }

    /// Returns every checker-known class equal to or descending from one late-static root.
    fn subclasses_including(&self, root: &str) -> HashSet<String> {
        let root = php_symbol_key(root);
        self.class_parents
            .keys()
            .filter(|class| {
                let mut current = Some((*class).clone());
                let mut seen = HashSet::default();
                while let Some(candidate) = current {
                    if !seen.insert(candidate.clone()) {
                        return false;
                    }
                    if candidate == root {
                        return true;
                    }
                    current = self.class_parents.get(&candidate).cloned().flatten();
                }
                false
            })
            .cloned()
            .collect()
    }
}

impl Scanner<'_> {
    /// Scans a statement list, optionally descending into declaration bodies.
    fn scan_program(mut self, program: &[Stmt], declarations: bool) -> Usage {
        for stmt in program {
            self.scan_statement(stmt, declarations);
        }
        self.finish()
    }

    /// Settles the `$f(...)` calls of the scanned scope: a call whose variable is bound only to
    /// known callables reaches exactly what those bindings already recorded; any other raises
    /// the unresolved-callable hazard.
    fn finish(mut self) -> Usage {
        let mut resolved = self.callable_candidates.clone();
        resolved.retain(|name| {
            !self.callable_opaque.contains(name) && !self.literal_callable_bindings.contains_key(name)
        });
        loop {
            let before = resolved.len();
            for (variable, source) in &self.callable_aliases {
                if !resolved.contains(source) {
                    resolved.remove(variable);
                }
            }
            if resolved.len() == before {
                break;
            }
        }
        // A callback variable whose every binding is a plain function-name literal reaches
        // exactly those functions: the callable surface need not stay open for it. A binding
        // that is anything else (a closure, a parameter, a by-reference write, a computed value),
        // or an `extract()`-style write, keeps the hazard. A `global`/`$GLOBALS` rebinding in
        // another scope is caught by the graph through `resolved_callable_calls`.
        let string_uses = std::mem::take(&mut self.string_callable_uses);
        for variable in string_uses {
            let names = self.literal_callable_bindings.get(&variable).cloned();
            match names {
                Some(names)
                    if !self.callable_opaque.contains(&variable)
                        && !self.callable_candidates.contains(&variable)
                        && !self.dynamic_variable_writes =>
                {
                    for name in names {
                        self.record_callable(&name);
                    }
                    self.usage.resolved_callable_calls.insert(variable);
                }
                _ => self.unresolved_callable_hazard(),
            }
        }
        let called = std::mem::take(&mut self.called_variables);
        for variable in called {
            if resolved.contains(&variable) && !self.dynamic_variable_writes {
                self.usage.resolved_callable_calls.insert(variable);
            } else {
                self.unresolved_callable_hazard();
            }
        }
        self.usage
    }

    /// Scans every expression-bearing position of one statement.
    fn scan_statement(&mut self, stmt: &Stmt, declarations: bool) {
        if declarations {
            self.scan_attributes(&stmt.attributes);
        }
        match &stmt.kind {
            StmtKind::Echo(e) | StmtKind::Throw(e) | StmtKind::ExprStmt(e)
            | StmtKind::ConstDecl { value: e, .. } | StmtKind::Return(Some(e)) => self.scan_expr(e),
            // Static includes have been expanded by the resolver. A remaining include/require
            // therefore runs opaque source through the eval bridge, which can invoke every AOT
            // declaration exactly like `eval()` can. Inside a literal eval fragment that is the
            // normal case, and the included file can name anything.
            StmtKind::Include { path, .. } => {
                self.widen_dynamic_hazards();
                self.scan_expr(path)
            }
            StmtKind::StaticPropertyArrayPush { receiver, property, value } => {
                let source = Expr::new(ExprKind::StaticPropertyAccess {
                    receiver: receiver.clone(), property: property.clone(),
                }, stmt.span);
                self.record_protocol_methods(&source, &["offsetSet", "__elephc_append"]);
                self.scan_receiver(receiver);
                self.scan_expr(value);
            }
            StmtKind::Assign { name, value } => {
                self.scan_expr(value);
                self.remember_assignment(name, value);
            }
            StmtKind::TypedAssign {
                type_expr,
                name,
                value,
            } => {
                self.scan_type(type_expr);
                self.scan_expr(value);
                self.remember_typed_assignment(name, type_expr, value);
            }
            StmtKind::RefAssign { target, source } => {
                self.scan_expr(source);
                if let ExprKind::ArrayAccess { array, .. } = &source.kind {
                    self.record_protocol_methods(array, &["__elephc_reference"]);
                }
                self.forget_variable(target);
                if let ExprKind::Variable(source) = &source.kind {
                    self.forget_variable(source);
                }
            }
            StmtKind::ListUnpack { vars, value } => {
                self.scan_expr(value);
                for variable in vars {
                    self.forget_variable(variable);
                }
            }
            StmtKind::StaticVar { name, init } => {
                self.scan_expr(init);
                self.forget_variable(name);
            }
            StmtKind::ArrayAssign { array, index, value } => {
                if array == "GLOBALS" {
                    self.record_globals_index(index);
                } else {
                    self.record_variable_protocol_methods(array, &["offsetSet", "__elephc_reference"]);
                }
                self.scan_expr(index);
                self.scan_expr(value);
            }
            StmtKind::ArrayPush { array, value } => {
                if array == "GLOBALS" {
                    self.usage.dynamic_global_alias = true;
                } else {
                    self.record_variable_protocol_methods(array, &["offsetSet", "__elephc_append"]);
                }
                self.scan_expr(value);
            }
            StmtKind::StaticPropertyArrayAssign { receiver, property, index, value } => {
                let source = Expr::new(ExprKind::StaticPropertyAccess {
                    receiver: receiver.clone(), property: property.clone(),
                }, stmt.span);
                self.record_protocol_methods(&source, &["__elephc_reference"]);
                self.scan_receiver(receiver);
                self.scan_expr(index);
                self.scan_expr(value);
            }
            StmtKind::NestedArrayAssign { target, value } => {
                self.scan_assignment_target(target);
                self.scan_expr(target);
                self.scan_expr(value);
            }
            StmtKind::PropertyAssign {
                object,
                property,
                value,
            } => {
                self.record_instance_method(object, &property_hook_set_method(property));
                self.scan_expr(object);
                self.scan_expr(value);
            }
            StmtKind::PropertyRefAssign {
                object,
                property,
                source,
            } => {
                self.record_instance_method(object, &property_hook_set_method(property));
                self.scan_expr(object);
                self.scan_expr(source);
                if let ExprKind::Variable(name) = &source.kind {
                    self.forget_variable(name);
                }
            }
            StmtKind::PropertyArrayPush {
                object,
                property,
                value,
            } => {
                let source = Expr::new(ExprKind::PropertyAccess {
                    object: object.clone(), property: property.clone(),
                }, stmt.span);
                self.record_protocol_methods(&source, &["offsetSet", "__elephc_append"]);
                self.record_instance_method(object, &property_hook_get_method(property));
                self.record_instance_method(object, &property_hook_set_method(property));
                self.scan_expr(object);
                self.scan_expr(value);
            }
            StmtKind::PropertyArrayAssign {
                object,
                property,
                index,
                value,
            } => {
                let source = Expr::new(ExprKind::PropertyAccess {
                    object: object.clone(), property: property.clone(),
                }, stmt.span);
                self.record_protocol_methods(&source, &["__elephc_reference"]);
                self.record_instance_method(object, &property_hook_get_method(property));
                self.record_instance_method(object, &property_hook_set_method(property));
                self.scan_expr(object);
                self.scan_expr(index);
                self.scan_expr(value);
            }
            StmtKind::StaticPropertyAssign { receiver, value, .. } => {
                self.scan_receiver(receiver);
                self.scan_expr(value);
            }
            StmtKind::StaticPropertyElementRefAssign {
                receiver,
                index,
                source,
                ..
            } => {
                self.scan_receiver(receiver);
                self.scan_expr(index);
                self.scan_expr(source);
                if let ExprKind::Variable(name) = &source.kind {
                    self.forget_variable(name);
                }
            }
            StmtKind::DynamicStaticPropertyWrite {
                receiver,
                property,
                index,
                value,
                ..
            } => {
                self.scan_receiver(receiver);
                self.scan_expr(property);
                if let Some(index) = index {
                    self.scan_expr(index);
                }
                self.scan_expr(value);
            }
            StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
                self.scan_expr(condition);
                self.scan_guarded_non_object_body(condition, then_body, declarations);
                for (condition, body) in elseif_clauses {
                    self.scan_expr(condition);
                    self.scan_guarded_non_object_body(condition, body, declarations);
                }
                if let Some(body) = else_body { self.scan_nested(body, declarations); }
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                self.scan_nested(then_body, declarations);
                if let Some(body) = else_body { self.scan_nested(body, declarations); }
            }
            StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
                self.scan_expr(condition);
                self.scan_nested(body, declarations);
            }
            StmtKind::For { init, condition, update, body } => {
                if let Some(init) = init { self.scan_statement(init, declarations); }
                if let Some(condition) = condition { self.scan_expr(condition); }
                if let Some(update) = update { self.scan_statement(update, declarations); }
                self.scan_nested(body, declarations);
            }
            StmtKind::Foreach {
                array,
                key_var,
                value_var,
                body,
                ..
            } => {
                self.record_protocol_methods(
                    array,
                    &["getIterator", "rewind", "valid", "current", "key", "next"],
                );
                self.scan_expr(array);
                if let Some(key_var) = key_var {
                    self.forget_variable(key_var);
                }
                self.forget_variable(value_var);
                self.scan_nested(body, declarations);
            }
            StmtKind::Switch { subject, cases, default } => {
                self.scan_expr(subject);
                for (patterns, body) in cases {
                    for pattern in patterns { self.scan_expr(pattern); }
                    self.scan_nested(body, declarations);
                }
                if let Some(body) = default { self.scan_nested(body, declarations); }
            }
            StmtKind::NamespaceBlock { body, .. } => {
                // A fragment that opens a namespace resolves its names through imports this
                // walk does not perform, so it is read as opaque.
                if self.in_eval_fragment {
                    self.widen_dynamic_hazards();
                }
                self.scan_nested(body, declarations)
            }
            StmtKind::Synthetic(body)
            | StmtKind::IncludeOnceGuard { body, .. } => self.scan_nested(body, declarations),
            StmtKind::Try { try_body, catches, finally_body } => {
                self.scan_nested(try_body, declarations);
                for catch in catches {
                    for ty in &catch.exception_types { self.record_class(ty.as_str()); }
                    if let Some(variable) = &catch.variable {
                        self.forget_variable(variable);
                    }
                    self.scan_nested(&catch.body, declarations);
                }
                if let Some(body) = finally_body { self.scan_nested(body, declarations); }
            }
            StmtKind::FunctionDecl {
                name, params, param_attributes, variadic_type, return_type, body, ..
            } if declarations => {
                if self.in_eval_fragment {
                    // Declared at runtime: an existing function of the same name must stay so
                    // the interpreter can refuse the duplicate as PHP does.
                    self.record_callable(name);
                }
                // Parameter attributes name classes like `scan_function` records them inline.
                let prior_function = self.current_function.replace(name.clone());
                self.scan_parameter_attributes(param_attributes);
                self.scan_params(params, variadic_type.as_ref(), return_type.as_ref());
                self.scan_nested(body, true);
                self.current_function = prior_function;
            }
            StmtKind::ClassDecl { name, methods, .. }
            | StmtKind::EnumDecl { name, methods, .. }
            | StmtKind::InterfaceDecl { name, methods, .. }
            | StmtKind::TraitDecl { name, methods, .. } if declarations => {
                if self.in_eval_fragment {
                    // Declared at runtime: an existing declaration of the same name must stay
                    // whole so the interpreter can refuse the duplicate as PHP does.
                    let key = php_symbol_key(name);
                    self.usage.fragment_classes.insert(key);
                }
                let prior = self.current_class.replace(name.clone());
                let shell = scan_class_shell(stmt);
                if self.in_eval_fragment {
                    // The shell walk runs on its own scanner: carry the parent, interfaces and
                    // traits it named over as fragment classes so they stay whole.
                    self.usage.fragment_classes.extend(shell.classes.iter().cloned());
                }
                self.usage.merge(shell);
                for method in methods { self.scan_method(method); }
                self.current_class = prior;
            }
            StmtKind::PackedClassDecl { name, .. } if declarations => {
                self.record_class(name);
            }
            StmtKind::ExternClassDecl { name, .. } if declarations => {
                self.record_class(name);
            }
            // Activation consumes an existing implementation; it does not define
            // metadata here, but that implementation must survive reachability.
            StmtKind::ClassLikeActivate { kind, .. }
                if *kind == crate::parser::ast::ClassLikeKind::Function => {}
            StmtKind::ClassLikeActivate { name, .. } => { self.record_class(name); }
            StmtKind::ExternFunctionDecl { name, .. } if declarations => {
                self.record_callable(name);
            }
            StmtKind::NamespaceDecl { .. } | StmtKind::UseDecl { .. } if self.in_eval_fragment => {
                // Imports and namespaces inside a fragment alias names this walk cannot resolve.
                self.widen_dynamic_hazards();
            }
            StmtKind::Return(None) | StmtKind::Break(_) | StmtKind::Continue(_)
            | StmtKind::Goto(_) | StmtKind::GotoLabel(_)
            | StmtKind::NamespaceDecl { .. } | StmtKind::UseDecl { .. }
            | StmtKind::FunctionVariantGroup { .. } | StmtKind::FunctionVariantMark { .. }
            | StmtKind::IncludeOnceMark { .. }
            | StmtKind::ExternGlobalDecl { .. } | StmtKind::FunctionDecl { .. }
            | StmtKind::ClassDecl { .. } | StmtKind::EnumDecl { .. }
            | StmtKind::InterfaceDecl { .. } | StmtKind::TraitDecl { .. }
            | StmtKind::PackedClassDecl { .. } | StmtKind::ExternClassDecl { .. }
            | StmtKind::ExternFunctionDecl { .. } => {}
            StmtKind::Global { vars } => {
                for variable in vars {
                    self.usage.global_aliases.insert(variable.clone());
                    self.forget_variable(variable);
                }
            }
        }
    }

    /// Scans a nested list while preserving the surrounding variable/class facts.
    fn scan_nested(&mut self, body: &[Stmt], declarations: bool) {
        for stmt in body { self.scan_statement(stmt, declarations); }
    }

    /// Scans a branch with positive `is_array()` facts that exclude protocol dispatch.
    fn scan_guarded_non_object_body(
        &mut self,
        condition: &Expr,
        body: &[Stmt],
        declarations: bool,
    ) {
        let mut guarded = HashSet::default();
        collect_is_array_guards(condition, &mut guarded);
        let added: Vec<_> = guarded
            .into_iter()
            .filter(|name| self.definitely_non_object_variables.insert(name.clone()))
            .collect();
        self.scan_nested(body, declarations);
        for name in added {
            self.definitely_non_object_variables.remove(&name);
        }
    }

    /// Scans one class method contract and body.
    fn scan_method(&mut self, method: &ClassMethod) {
        let prior_method = self.current_method.replace(method.name.clone());
        self.scan_attributes(&method.attributes);
        self.scan_parameter_attributes(&method.param_attributes);
        self.scan_params(&method.params, method.variadic_type.as_ref(), method.return_type.as_ref());
        self.scan_nested(&method.body, true);
        self.current_method = prior_method;
    }

    /// Scans attribute classes and arguments attached to fixed or variadic parameters.
    fn scan_parameter_attributes(&mut self, parameter_attributes: &[Vec<AttributeGroup>]) {
        for groups in parameter_attributes {
            self.scan_attributes(groups);
            // A `#[\SensitiveParameter]` parameter is wrapped in a `SensitiveParameterValue`
            // whenever a frame is RENDERED. The uncaught report renders traces for every
            // program, so this is not limited to debug_backtrace() callers — without this
            // edge the class is pruned and codegen fails with "missing
            // SensitiveParameterValue metadata" (the PDO prelude's constructors carry it).
            let sensitive = groups.iter().flat_map(|group| &group.attributes).any(|attribute| {
                attribute.name.as_canonical().eq_ignore_ascii_case("SensitiveParameter")
            });
            if sensitive {
                let class = self.record_class("SensitiveParameterValue");
                self.usage.instantiated_classes.insert(class);
            }
        }
    }

    /// Scans parameter defaults and records declared receiver domains for the body scan.
    fn scan_params(&mut self, params: &[(String, Option<TypeExpr>, Option<Expr>, bool)], variadic: Option<&TypeExpr>, ret: Option<&TypeExpr>) {
        for (name, ty, default, _) in params {
            self.callable_opaque.insert(name.clone());
            if let Some(ty) = ty {
                self.scan_type(ty);
                let classes = self.type_classes(ty);
                if classes.is_empty() {
                    if type_is_definitely_non_object(ty) {
                        self.definitely_non_object_variables.insert(name.clone());
                    }
                } else {
                    self.variable_classes
                        .entry(name.clone())
                        .or_default()
                        .extend(classes);
                }
            }
            if let Some(default) = default { self.scan_expr(default); }
        }
        if let Some(ty) = variadic { self.scan_type(ty); }
        if let Some(ty) = ret { self.scan_type(ty); }
    }

    /// Scans class property types, defaults, and attributes.
    fn scan_properties(&mut self, properties: &[ClassProperty]) {
        for property in properties {
            self.scan_attributes(&property.attributes);
            if let Some(ty) = &property.type_expr { self.scan_type(ty); }
            if let Some(default) = &property.default { self.scan_expr(default); }
        }
    }

    /// Scans class constant types, values, and attributes.
    fn scan_constants(&mut self, constants: &[ClassConst]) {
        for constant in constants {
            self.scan_attributes(&constant.attributes);
            if let Some(ty) = &constant.type_expr { self.scan_type(ty); }
            self.scan_expr(&constant.value);
        }
    }

    /// Scans trait relations and adaptation type names.
    fn scan_trait_uses(&mut self, uses: &[TraitUse]) {
        for trait_use in uses {
            for name in &trait_use.trait_names { self.record_class(name.as_str()); }
        }
    }

    /// Scans attribute class names and argument expressions.
    fn scan_attributes(&mut self, groups: &[AttributeGroup]) {
        for group in groups {
            for attribute in &group.attributes {
                let class = self.record_class(attribute.name.as_str());
                self.usage.instantiated_classes.insert(class);
                for argument in &attribute.args { self.scan_expr(argument); }
            }
        }
    }

    /// Records a `$GLOBALS[...]` alias, preserving literal variable names when possible.
    fn record_globals_index(&mut self, index: &Expr) {
        if let ExprKind::StringLiteral(variable) = &index.kind {
            self.usage.global_aliases.insert(variable.clone());
        } else {
            self.usage.dynamic_global_alias = true;
        }
    }

    /// Scans named types nested in nullable, union, intersection, and container forms.
    fn scan_type(&mut self, ty: &TypeExpr) {
        match ty {
            TypeExpr::Named(name) => {
                self.record_class(name.as_str());
            }
            // A signature keeps alive whatever it names: `callable(User): Order` is the only
            // mention either class may have, and dropping them here dead-strips a class the
            // program still needs.
            TypeExpr::CallableSig { params, ret } => {
                for param in params {
                    self.scan_type(param);
                }
                self.scan_type(ret);
            }
            // `Box<User>` keeps BOTH alive: the instantiated class and whatever it holds.
            TypeExpr::GenericClass { name, args } => {
                self.record_class(name.as_str());
                for arg in args {
                    self.scan_type(arg);
                }
            }
            TypeExpr::Ptr(Some(name)) => {
                self.record_class(crate::names::pointer_target_leaf(name.as_str()));
            }
            TypeExpr::Array(inner) | TypeExpr::Buffer(inner) | TypeExpr::Nullable(inner) => self.scan_type(inner),
            // Both halves reach the class recorder: `array<string, Foo>` keeps `Foo` alive, and
            // scanning only the value would let reachability dead-strip a class named in a key.
            TypeExpr::AssocArray { key, value } => {
                self.scan_type(key);
                self.scan_type(value);
            }
            TypeExpr::Union(types) | TypeExpr::Intersection(types) => {
                for ty in types { self.scan_type(ty); }
            }
            TypeExpr::Int | TypeExpr::Float | TypeExpr::Bool | TypeExpr::False | TypeExpr::Str
            | TypeExpr::Void | TypeExpr::Never | TypeExpr::Iterable | TypeExpr::Ptr(None) => {}
        }
    }

}

/// Returns whether a declared local type excludes every object representation.
fn type_is_definitely_non_object(ty: &TypeExpr) -> bool {
    match ty {
        // A callable is a descriptor address, never an object — the same answer the bare
        // `callable` keyword gets, since a declared signature changes nothing about storage.
        TypeExpr::CallableSig { .. } => true,
        TypeExpr::Int
        | TypeExpr::Float
        | TypeExpr::Bool
        | TypeExpr::False
        | TypeExpr::Str
        | TypeExpr::Void
        | TypeExpr::Never
        | TypeExpr::Array(_)
        | TypeExpr::AssocArray { .. }
        | TypeExpr::Ptr(_)
        | TypeExpr::Buffer(_) => true,
        TypeExpr::Named(name) => matches!(
            name.as_str().to_ascii_lowercase().as_str(),
            "array" | "bool" | "false" | "float" | "int" | "never" | "null" | "string" | "void"
        ),
        TypeExpr::Nullable(inner) => type_is_definitely_non_object(inner),
        TypeExpr::Union(types) => types.iter().all(type_is_definitely_non_object),
        // A generic class is a class: whatever it holds, the value is an object.
        TypeExpr::GenericClass { .. } => false,
        TypeExpr::Iterable | TypeExpr::Intersection(_) => false,
    }
}

/// Collects variables proven arrays by positive conjuncts of one branch condition.
fn collect_is_array_guards(condition: &Expr, variables: &mut HashSet<String>) {
    match &condition.kind {
        ExprKind::FunctionCall { name, args }
            if php_symbol_key(name.as_str().trim_start_matches('\\')) == "is_array" =>
        {
            if let Some(argument) = args.first() {
                let argument = if let ExprKind::NamedArg { value, .. } = &argument.kind {
                    value.as_ref()
                } else {
                    argument
                };
                if let ExprKind::Variable(name) = &argument.kind {
                    variables.insert(name.clone());
                }
            }
        }
        ExprKind::BinaryOp {
            left,
            op: BinOp::And,
            right,
        } => {
            collect_is_array_guards(left, variables);
            collect_is_array_guards(right, variables);
        }
        _ => {}
    }
}

/// Returns whether a value of `ty` can be an object at runtime.
pub(super) fn php_type_may_be_object(ty: &crate::types::PhpType) -> bool {
    match ty {
        crate::types::PhpType::Object(_)
        | crate::types::PhpType::Mixed
        | crate::types::PhpType::Callable => true,
        crate::types::PhpType::Union(types) => types.iter().any(php_type_may_be_object),
        _ => false,
    }
}
