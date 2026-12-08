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

use std::collections::{HashMap, HashSet};

use crate::names::{php_symbol_key, property_hook_get_method, property_hook_set_method};
use crate::parser::ast::{
    AttributeGroup, BinOp, ClassConst, ClassMethod, ClassProperty, Expr, ExprKind, Stmt, StmtKind,
    TraitUse, TypeExpr,
};
use crate::types::{CheckResult, FunctionSig};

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
    /// Literal `function_exists` targets: retained declarations whose bodies never execute
    /// merely from the probe.
    pub declaration_only_functions: HashSet<String>,
    /// Literal `method_exists` / class probe targets retained only for existence checks.
    pub declaration_only_classes: HashSet<String>,
    /// Classes whose `get_class_vars()` probe keeps property/constant defaults.
    pub introspection_default_classes: HashSet<String>,
    /// A computed `get_class_vars()` query can target any declared class, so every
    /// class keeps its property/constant defaults through pruning.
    pub introspection_default_all_classes: bool,
    /// Literal `method_exists` targets retained structurally rather than behaviorally.
    pub declaration_only_methods: HashSet<(String, String, bool)>,
    /// Unknown-class `method_exists` method names retained structurally.
    pub declaration_only_wildcard_methods: HashSet<(String, bool)>,
    /// Classes whose every method is retained structurally for a dynamic `method_exists`.
    pub(crate) probe_method_classes: HashSet<String>,
    /// Runtime object probe roots whose descendants and implementors may be the probed class.
    pub(crate) probe_method_subclass_roots: HashSet<String>,
    pub(crate) scoped_methods: HashSet<(String, String, bool)>,
    pub(crate) wildcard_methods: HashSet<(String, bool)>,
    pub(crate) instantiated_classes: HashSet<String>,
    pub(crate) instantiated_subclass_roots: HashSet<String>,
    pub(crate) required_libraries: HashSet<String>,
    /// Libraries whose bridge runtime a builtin call reaches; a subset of
    /// `required_libraries` that excludes identity-only requirements.
    pub(crate) runtime_bridge_libraries: HashSet<String>,
    pub(crate) global_aliases: HashSet<String>,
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
    /// A computed `function_exists`/`is_callable` probe asks about any declared function: keep
    /// every function declaration shell structurally, never their bodies behaviorally.
    pub probe_dynamic_functions: bool,
    /// A computed class probe asks about any declared class: keep every class shell structurally.
    pub probe_dynamic_classes: bool,
    /// A computed method probe asks about any class/method: keep every method shell structurally.
    pub probe_dynamic_methods: bool,
}

impl Usage {
    /// Unions another subtree summary into this one.
    pub(crate) fn merge(&mut self, other: Self) {
        self.functions.extend(other.functions);
        self.indirect_functions.extend(other.indirect_functions);
        self.declaration_only_functions
            .extend(other.declaration_only_functions);
        self.declaration_only_classes
            .extend(other.declaration_only_classes);
        self.introspection_default_classes
            .extend(other.introspection_default_classes);
        self.introspection_default_all_classes |= other.introspection_default_all_classes;
        self.declaration_only_methods
            .extend(other.declaration_only_methods);
        self.declaration_only_wildcard_methods
            .extend(other.declaration_only_wildcard_methods);
        self.probe_method_classes.extend(other.probe_method_classes);
        self.probe_method_subclass_roots
            .extend(other.probe_method_subclass_roots);
        self.classes.extend(other.classes);
        self.methods.extend(other.methods);
        self.externs.extend(other.externs);
        self.scoped_methods.extend(other.scoped_methods);
        self.wildcard_methods.extend(other.wildcard_methods);
        self.instantiated_classes.extend(other.instantiated_classes);
        self.instantiated_subclass_roots
            .extend(other.instantiated_subclass_roots);
        self.required_libraries.extend(other.required_libraries);
        self.runtime_bridge_libraries.extend(other.runtime_bridge_libraries);
        self.global_aliases.extend(other.global_aliases);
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
        self.hazards.probe_dynamic_functions |= other.hazards.probe_dynamic_functions;
        self.hazards.probe_dynamic_classes |= other.hazards.probe_dynamic_classes;
        self.hazards.probe_dynamic_methods |= other.hazards.probe_dynamic_methods;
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
///
/// The startup `assert.callback` (`--ini`, `elephc.toml`) is one of those roots: `{main}` binds
/// it when it starts.
pub(super) fn scan_executable_program(
    program: &[Stmt],
    call_signatures: &CallSignatureIndex,
) -> Usage {
    let mut scanner = Scanner {
        call_signatures: Some(call_signatures),
        ..Scanner::default()
    };
    scanner.record_startup_assert_callback();
    scanner.scan_program(program, false)
}

/// Scans one function declaration's contract and body without treating the declaration as a root.
#[cfg(test)]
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
    scanner.usage
}

/// Scans one method's annotations, defaults, attributes, and body in its declaring class.
#[cfg(test)]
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
    scanner.usage
}

/// Scans every declaration body with checker-validated call signatures, so literal callable
/// arguments passed to user functions/methods contribute their builtin requirements to the
/// same original/remaining library bookkeeping as direct calls and first-class callables.
pub(super) fn scan_program_with_call_signatures(
    program: &[Stmt],
    call_signatures: &CallSignatureIndex,
) -> Usage {
    Scanner {
        call_signatures: Some(call_signatures),
        ..Scanner::default()
    }
    .scan_program(program, true)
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

/// Scans a function declaration's contract and signature types without its executable body.
pub(super) fn scan_function_shell(stmt: &Stmt, call_signatures: &CallSignatureIndex) -> Usage {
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
        ..
    } = &stmt.kind
    {
        scanner.current_function = Some(name.clone());
        scanner.scan_parameter_attributes(param_attributes);
        scanner.scan_param_contract(params, variadic_type.as_ref(), return_type.as_ref());
    }
    scanner.usage
}

/// Scans a function declaration's parameter defaults and executable body.
pub(super) fn scan_function_body(stmt: &Stmt, call_signatures: &CallSignatureIndex) -> Usage {
    let mut scanner = Scanner {
        call_signatures: Some(call_signatures),
        ..Scanner::default()
    };
    if let StmtKind::FunctionDecl {
        name,
        params,
        variadic_type,
        return_type,
        body,
        ..
    } = &stmt.kind
    {
        scanner.current_function = Some(name.clone());
        scanner.current_return_declares_callable =
            return_type.as_ref().is_some_and(type_expr_declares_callable);
        scanner.scan_params(params, variadic_type.as_ref(), return_type.as_ref());
        scanner.scan_nested(body, false);
    }
    scanner.usage
}

/// Scans one method's annotations and signature types without defaults or its body.
pub(super) fn scan_method_shell(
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
    let prior_method = scanner.current_method.replace(method.name.clone());
    scanner.scan_attributes(&method.attributes);
    scanner.scan_parameter_attributes(&method.param_attributes);
    scanner.scan_param_contract(
        &method.params,
        method.variadic_type.as_ref(),
        method.return_type.as_ref(),
    );
    scanner.current_method = prior_method;
    scanner.usage
}

/// Scans one method's parameter defaults and executable body.
pub(super) fn scan_method_body(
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
    let prior_method = scanner.current_method.replace(method.name.clone());
    scanner.current_return_declares_callable = method
        .return_type
        .as_ref()
        .is_some_and(type_expr_declares_callable);
    scanner.scan_params(
        &method.params,
        method.variadic_type.as_ref(),
        method.return_type.as_ref(),
    );
    scanner.scan_nested(&method.body, true);
    scanner.current_method = prior_method;
    scanner.usage
}

/// Scans a class-like declaration's type/contract metadata without executable initializers.
pub(super) fn scan_class_contract(stmt: &Stmt) -> Usage {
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
            for property in properties {
                scanner.scan_attributes(&property.attributes);
                if let Some(ty) = &property.type_expr { scanner.scan_type(ty); }
            }
            for constant in constants {
                scanner.scan_attributes(&constant.attributes);
                if let Some(ty) = &constant.type_expr { scanner.scan_type(ty); }
            }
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
            if let Some(ty) = backing_type { scanner.scan_type(ty); }
            for interface in implements { scanner.record_class(interface.as_str()); }
            scanner.scan_trait_uses(trait_uses);
            for case in cases { scanner.scan_attributes(&case.attributes); }
            for constant in constants {
                scanner.scan_attributes(&constant.attributes);
                if let Some(ty) = &constant.type_expr { scanner.scan_type(ty); }
            }
        }
        StmtKind::InterfaceDecl {
            name,
            extends,
            properties,
            constants,
            ..
        } => {
            scanner.current_class = Some(name.clone());
            for parent in extends { scanner.record_class(parent.as_str()); }
            for property in properties {
                scanner.scan_attributes(&property.attributes);
                if let Some(ty) = &property.type_expr { scanner.scan_type(ty); }
            }
            for constant in constants {
                scanner.scan_attributes(&constant.attributes);
                if let Some(ty) = &constant.type_expr { scanner.scan_type(ty); }
            }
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
            for property in properties {
                scanner.scan_attributes(&property.attributes);
                if let Some(ty) = &property.type_expr { scanner.scan_type(ty); }
            }
            for constant in constants {
                scanner.scan_attributes(&constant.attributes);
                if let Some(ty) = &constant.type_expr { scanner.scan_type(ty); }
            }
        }
        _ => {}
    }
    scanner.usage
}

/// Scans executable class initializer expressions (property defaults, constant values, enum cases).
pub(super) fn scan_class_initializers(stmt: &Stmt) -> Usage {
    let mut scanner = Scanner::default();
    match &stmt.kind {
        StmtKind::ClassDecl { name, properties, constants, .. } => {
            scanner.current_class = Some(name.clone());
            for property in properties {
                if let Some(default) = &property.default { scanner.scan_expr(default); }
            }
            for constant in constants { scanner.scan_expr(&constant.value); }
        }
        StmtKind::EnumDecl { name, cases, constants, .. } => {
            scanner.current_class = Some(name.clone());
            for case in cases {
                if let Some(value) = &case.value { scanner.scan_expr(value); }
            }
            for constant in constants { scanner.scan_expr(&constant.value); }
        }
        StmtKind::InterfaceDecl { name, constants, .. } => {
            scanner.current_class = Some(name.clone());
            for constant in constants { scanner.scan_expr(&constant.value); }
        }
        StmtKind::TraitDecl { name, properties, constants, .. } => {
            scanner.current_class = Some(name.clone());
            for property in properties {
                if let Some(default) = &property.default { scanner.scan_expr(default); }
            }
            for constant in constants { scanner.scan_expr(&constant.value); }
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
    /// Whether the enclosing declaration returns a declared callable value.
    current_return_declares_callable: bool,
}

/// Checker-validated signatures used to recognize callable and by-reference arguments.
#[derive(Debug, Default)]
pub(super) struct CallSignatureIndex {
    functions: HashMap<String, FunctionSig>,
    methods: HashMap<(String, String, bool), FunctionSig>,
    class_parents: HashMap<String, Option<String>>,
}

impl CallSignatureIndex {
    /// Builds case-insensitive free-function and class-method signature indexes.
    pub(super) fn from_check_result(check_result: &CheckResult) -> Self {
        let mut functions: HashMap<_, _> = check_result
            .functions
            .iter()
            .map(|(name, signature)| (php_symbol_key(name), signature.clone()))
            .collect();
        for (name, signature) in &check_result.extern_functions {
            functions.entry(php_symbol_key(name)).or_insert_with(|| FunctionSig {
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
            });
        }
        let methods = check_result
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
                                signature.clone(),
                            )
                        }
                    })
                    .chain(info.static_methods.iter().map({
                        let class = class.clone();
                        move |(method, signature)| {
                            (
                                (class.clone(), php_symbol_key(method), true),
                                signature.clone(),
                            )
                        }
                    }))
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
            class_parents,
        }
    }

    /// Returns the signature of one direct free-function call.
    fn function(&self, name: &str) -> Option<FunctionSig> {
        self.functions
            .get(name)
            .cloned()
            .or_else(|| crate::builtins::registry::function_sig(name))
    }

    /// Returns every possible signature for a method call over the known receiver set.
    fn method(&self, classes: &HashSet<String>, method: &str, is_static: bool) -> Vec<FunctionSig> {
        if classes.is_empty() {
            self.methods
                .iter()
                .filter_map(|((_, candidate, candidate_static), signature)| {
                    (candidate == method && *candidate_static == is_static)
                        .then(|| signature.clone())
                })
                .collect()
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
                let mut seen = HashSet::new();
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
        self.usage
    }

    /// Scans every expression-bearing position of one statement.
    fn scan_statement(&mut self, stmt: &Stmt, declarations: bool) {
        if declarations {
            self.scan_attributes(&stmt.attributes);
        }
        match &stmt.kind {
            StmtKind::Echo(e) | StmtKind::Throw(e) | StmtKind::ExprStmt(e)
            | StmtKind::ConstDecl { value: e, .. } => self.scan_expr(e),
            StmtKind::Return(Some(e)) => {
                if self.current_return_declares_callable {
                    self.record_declared_callable_literal(e);
                }
                self.scan_expr(e);
            }
            StmtKind::Include { path: e, .. } => {
                // The resolver inlines every include it can read before this walk runs, so one
                // that is still here resolves at runtime. Inside a literal eval fragment that is
                // the normal case, and the included file can name anything.
                if self.in_eval_fragment {
                    self.widen_dynamic_hazards();
                }
                self.scan_expr(e)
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
                let prior_return_callable = self.current_return_declares_callable;
                self.current_return_declares_callable =
                    return_type.as_ref().is_some_and(type_expr_declares_callable);
                self.scan_parameter_attributes(param_attributes);
                self.scan_params(params, variadic_type.as_ref(), return_type.as_ref());
                self.scan_nested(body, true);
                self.current_return_declares_callable = prior_return_callable;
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
        let mut guarded = HashSet::new();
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
        let prior_return_callable = self.current_return_declares_callable;
        self.current_return_declares_callable = method
            .return_type
            .as_ref()
            .is_some_and(type_expr_declares_callable);
        self.scan_attributes(&method.attributes);
        self.scan_parameter_attributes(&method.param_attributes);
        self.scan_params(&method.params, method.variadic_type.as_ref(), method.return_type.as_ref());
        self.scan_nested(&method.body, true);
        self.current_return_declares_callable = prior_return_callable;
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

    /// Scans parameter and return types without evaluating parameter defaults.
    fn scan_param_contract(
        &mut self,
        params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
        variadic: Option<&TypeExpr>,
        ret: Option<&TypeExpr>,
    ) {
        for (_, ty, _, _) in params {
            if let Some(ty) = ty { self.scan_type(ty); }
        }
        if let Some(ty) = variadic { self.scan_type(ty); }
        if let Some(ty) = ret { self.scan_type(ty); }
    }

    /// Scans parameter defaults and records declared receiver domains for the body scan.
    fn scan_params(&mut self, params: &[(String, Option<TypeExpr>, Option<Expr>, bool)], variadic: Option<&TypeExpr>, ret: Option<&TypeExpr>) {
        for (name, ty, default, _) in params {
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

/// Returns whether a type expression declares a callable return/value slot.
pub(super) fn type_expr_declares_callable(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Named(name) => name.as_str().eq_ignore_ascii_case("callable"),
        TypeExpr::Nullable(inner) => type_expr_declares_callable(inner),
        TypeExpr::Union(types) | TypeExpr::Intersection(types) => {
            types.iter().any(type_expr_declares_callable)
        }
        _ => false,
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
