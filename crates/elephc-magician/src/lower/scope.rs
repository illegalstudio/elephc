//! Purpose:
//! Resolves names in the Chopper syntax AST using eval's lexical namespace and imports.
//!
//! Called from:
//! - Magician's shared AST-to-EvalIR lowering.
//!
//! Key details:
//! - Function and constant aliases are separate from class aliases.
//! - Only unqualified functions and constants can fall back to the global namespace.

use std::{cell::Cell, collections::HashMap};

use elephc_chopper::syntax::{
    names::{Name, NameKind},
    parser::ast::{Stmt, StmtKind, UseItem, UseKind},
};

use crate::{eval_ir::EvalStmt, parser::state::NamespaceImports};

/// Bindings active in one file or namespace region.
#[derive(Clone)]
pub(super) struct Scope<'ast> {
    pub namespace: String,
    pub imports: NamespaceImports,
    pub anonymous_classes: &'ast HashMap<String, Stmt>,
    pub strict_types: bool,
    pub source: &'ast super::templates::TemplateSource<'ast>,
    type_parameters: Vec<String>,
    /// Line diagnostics would report at the point being lowered, or 0 when the code carries no
    /// line markers: a single-line fragment, or a constant expression.
    line: Cell<i64>,
    /// Whether the function body being lowered has yielded.
    yields: Cell<bool>,
}

impl<'ast> Scope<'ast> {
    /// Starts a namespace region while retaining its fragment source and metadata.
    fn in_namespace(&self, name: Option<Name>) -> Self {
        Self {
            namespace: name.map(|name| name.as_str().to_owned()).unwrap_or_default(),
            imports: NamespaceImports::default(),
            ..self.clone()
        }
    }

    /// Records that the function body being lowered is a generator.
    pub fn note_yield(&self) {
        self.yields.set(true);
    }

    /// Reports whether a `yield` was lowered outside every function body.
    pub fn yields_outside_functions(&self) -> bool {
        self.yields.get()
    }

    /// Lowers one function body, wrapping it when it yields.
    pub fn function_body(&self, body: Vec<Stmt>) -> Option<Vec<EvalStmt>> {
        let outer = self.yields.replace(false);
        let lowered = super::lower_branch(self, body).filter(|body| super::validate_body_jumps(self, body).is_some());
        let generator = self.yields.replace(outer);
        lowered.map(|body| if generator { vec![EvalStmt::Generator(body)] } else { body })
    }

    /// Adds declaration-local type parameters to the lexical scope.
    pub fn with_type_parameters(&self, params: &[elephc_chopper::syntax::parser::ast::TypeParam]) -> Self {
        let mut scope = self.clone();
        scope.type_parameters.extend(params.iter().map(|param| param.name.clone()));
        scope
    }

    /// Returns the line reported at this point, or `None` when the code carries no markers.
    pub fn line(&self) -> Option<i64> {
        Some(self.line.get()).filter(|line| *line > 0)
    }

    /// Moves the line reported from here on. Code without markers stays without them.
    pub fn set_line(&self, line: i64) {
        if self.line.get() > 0 && line > 0 { self.line.set(line); }
    }

    /// Lowers a constant expression, which is matched by shape and so carries no line markers.
    pub fn without_lines<T>(&self, lower: impl FnOnce() -> T) -> T {
        let line = self.line.replace(0);
        let lowered = lower();
        self.line.set(line);
        lowered
    }

    /// Recognizes a type parameter whose spelling resolves in the current declaration.
    pub fn has_type_parameter(&self, name: &str) -> bool {
        self.type_parameters.iter().any(|param| param == name)
    }

    /// Qualifies one declaration or relative spelling in the current namespace.
    pub fn qualify(&self, name: &str) -> String {
        if self.namespace.is_empty() {
            name.to_owned()
        } else {
            format!("{}\\{name}", self.namespace)
        }
    }

    /// Resolves a class reference, including an alias used as its prefix.
    pub fn class_name(&self, name: &Name) -> String {
        if name.is_fully_qualified()
            || name.is_unqualified() && self.has_type_parameter(name.as_str())
        {
            return name.as_str().to_owned();
        }
        self.imports
            .resolve_class(name.as_str())
            .unwrap_or_else(|| self.qualify(name.as_str()))
    }

    /// Returns the name and optional global fallback for a function or callable.
    pub fn function_name(&self, name: &Name) -> (String, Option<String>) {
        self.resolve(name, |spelling| self.imports.resolve_function(spelling))
    }

    /// Returns the name and optional global fallback for a constant fetch.
    pub fn constant_name(&self, name: &Name) -> (String, Option<String>) {
        self.resolve(name, |spelling| self.imports.resolve_constant(spelling))
    }

    /// Resolves one written name using the caller's alias table for unqualified names.
    fn resolve<'a>(
        &self,
        name: &Name,
        import: impl FnOnce(&str) -> Option<&'a str>,
    ) -> (String, Option<String>) {
        let spelling = name.as_str();
        match name.kind {
            NameKind::FullyQualified => (spelling.to_owned(), None),
            NameKind::Qualified => (self.qualify(spelling), None),
            NameKind::Unqualified => {
                if let Some(imported) = import(spelling) {
                    (imported.to_owned(), None)
                } else {
                    let fallback = (!self.namespace.is_empty()).then(|| spelling.to_owned());
                    (self.qualify(spelling), fallback)
                }
            }
        }
    }

    /// Adds an alias to the declaration region.
    fn register(&mut self, item: UseItem) {
        let name = item.name.as_str().to_owned();
        match item.kind {
            UseKind::Class => self.imports.insert_class(item.alias, name),
            UseKind::Function => self.imports.insert_function(item.alias, name),
            UseKind::Const => self.imports.insert_constant(item.alias, name),
        }
    }
}

/// Reports whether a fragment needs line markers: one written on line 1 alone does not.
fn carries_lines(lines: &[i64]) -> bool {
    #[cfg(test)]
    if OMIT_LINES.with(Cell::get) { return false; }
    lines.last().is_some_and(|line| *line > 1)
}

#[cfg(test)]
thread_local! {
    static OMIT_LINES: Cell<bool> = const { Cell::new(false) };
}

/// Runs a parse without line markers, for tests that compare the shape of a program.
#[cfg(test)]
pub(crate) fn omitting_lines<T>(parse: impl FnOnce() -> T) -> T {
    let previous = OMIT_LINES.replace(true);
    let parsed = parse();
    OMIT_LINES.set(previous);
    parsed
}

/// Separates Chopper's hoisted anonymous classes so lowering can place them at construction sites.
pub(super) fn lower_program(
    ast: Vec<Stmt>,
    strict_types: bool,
    namespace: &str,
    imports: &NamespaceImports,
    source: &super::templates::TemplateSource<'_>,
) -> Option<Vec<EvalStmt>> {
    let mut anonymous_classes = HashMap::new();
    let mut statements = Vec::new();
    for stmt in ast {
        if let StmtKind::ClassDecl { name, .. } = &stmt.kind {
            if elephc_chopper::syntax::parser::is_anonymous_class_name(name) {
                anonymous_classes.insert(name.clone(), stmt);
                continue;
            }
        }
        statements.push(stmt);
    }
    let scope = Scope {
        namespace: namespace.to_owned(),
        imports: imports.clone(),
        anonymous_classes: &anonymous_classes,
        strict_types,
        source,
        type_parameters: Vec::new(),
        line: Cell::new(i64::from(carries_lines(source.lines))),
        yields: Cell::new(false),
    };
    lower_namespace_items(statements, scope)
}

/// Resolves a standalone runtime type in the global namespace.
pub(super) fn lower_type(ty: elephc_chopper::syntax::parser::ast::TypeExpr) -> Option<elephc_generics::Type> {
    let source = super::templates::TemplateSource {
        tokens: &[], lines: &[], phpdoc: &[], syntax: &Default::default(), uses_native_generics: false.into(),
        invalid_jump: false.into(),
    };
    let scope = Scope {
        namespace: String::new(),
        imports: NamespaceImports::default(),
        anonymous_classes: &HashMap::new(),
        strict_types: false,
        source: &source,
        type_parameters: Vec::new(),
        line: Cell::new(0),
        yields: Cell::new(false),
    };
    super::templates::lower_structural_type(&scope, ty)
}

/// Lowers a file or namespace region, applying imports and `const` statements in written order.
fn lower_namespace_items(ast: Vec<Stmt>, mut scope: Scope<'_>) -> Option<Vec<EvalStmt>> {
    let mut statements = Vec::new();
    for stmt in ast {
        match stmt.kind {
            StmtKind::NamespaceDecl { name } => scope = scope.in_namespace(name),
            StmtKind::NamespaceBlock { name, body } => {
                statements.extend(lower_namespace_items(body, scope.in_namespace(name))?);
            }
            StmtKind::UseDecl { imports } => {
                for item in imports {
                    scope.register(item);
                }
            }
            StmtKind::ConstDecl { name, value } => statements.push(super::lower_const_decl(&scope, name, value)?),
            StmtKind::Synthetic(group)
                if !group.is_empty() && group.iter().all(|stmt| matches!(stmt.kind, StmtKind::ConstDecl { .. })) =>
            {
                for stmt in group {
                    if let StmtKind::ConstDecl { name, value } = stmt.kind {
                        statements.push(super::lower_const_decl(&scope, name, value)?);
                    }
                }
            }
            _ => super::lower_statements(&scope, std::iter::once(stmt), &mut statements)?,
        }
    }
    // PHP refuses `yield` outside a function.
    if scope.yields_outside_functions() {
        return None;
    }
    Some(statements)
}
