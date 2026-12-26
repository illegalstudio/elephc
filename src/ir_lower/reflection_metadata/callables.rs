//! Purpose:
//! Builds the records of functions, methods and their parameters.
//!
//! Called from:
//! - `super::Builder::build()` and `super::members` for class methods.
//!
//! Key details:
//! - Optionality follows the engine: every parameter before the last required one is required,
//!   whatever its own default says.
//! - A null default widens a plain declared type to its nullable form, as `zend_compile` does.

use crate::names::php_symbol_key;
use crate::parser::ast::{AttributeGroup, Expr, ExprKind, StaticReceiver, StmtKind, TypeExpr};
use crate::span::Span;

use super::members::widened_default;
use super::types::{type_text_in, Relative};
use super::{Builder, Record, Value, PREFIX};

/// The parts functions and methods share, borrowed from their declarations.
pub(super) struct Callable<'a> {
    /// Name of the compiled function, which owns the `static` variables.
    pub(super) compiled: String,
    pub(super) scope: Option<&'a str>,
    /// What `self` and `parent` name in its types, when the engine resolves them.
    pub(super) relative: Option<Relative<'a>>,
    pub(super) params: &'a [(String, Option<TypeExpr>, Option<Expr>, bool)],
    pub(super) param_attributes: &'a [Vec<AttributeGroup>],
    pub(super) variadic: Option<&'a str>,
    pub(super) variadic_by_ref: bool,
    pub(super) variadic_type: Option<&'a TypeExpr>,
    pub(super) return_type: Option<&'a TypeExpr>,
    pub(super) by_ref_return: bool,
    pub(super) attributes: &'a [AttributeGroup],
    pub(super) promoted: Vec<&'a str>,
    pub(super) body: &'a [crate::parser::ast::Stmt],
    pub(super) span: Span,
}

impl Builder<'_> {
    /// Returns a record per user function and per builtin function the program can name.
    pub(super) fn function_records(&mut self, usage: &crate::prelude_prune::usage::Usage) -> Vec<(String, Value)> {
        let mut functions: Vec<_> = self
            .declarations
            .iter()
            .filter(|(key, _)| key.ends_with("()"))
            .map(|(key, stmt)| (key.clone(), *stmt))
            .collect();
        functions.sort_by_key(|(key, stmt)| (stmt.span.source_id(), stmt.span.line, stmt.span.col, key.clone()));
        let mut out = Vec::new();
        for (key, stmt) in functions {
            let StmtKind::FunctionDecl {
                name, params, param_attributes, variadic, variadic_by_ref, variadic_type, return_type,
                by_ref_return, body, type_params, ..
            } = &stmt.kind else { continue };
            let internal = !super::is_program_source(stmt);
            if key.starts_with(PREFIX) || (internal && key.starts_with("__elephc_")) || !type_params.is_empty() {
                continue;
            }
            let folded = key.trim_end_matches("()");
            if internal && !usage.functions.contains(folded) && !usage.literals.contains(folded) {
                continue;
            }
            let mut record = Record::default();
            let public = self.variants.get(&key).map_or(name.trim_start_matches('\\'), String::as_str).to_string();
            record.set("n", Value::name(&public));
            record.set("int", Value::Bool(internal));
            if let Some(contract) = elephc_builtin_contract::pgsql_function(&public).filter(|_| internal) {
                out.push((key, self.builtin_function(contract)));
                continue;
            }
            if internal && self.engine_signature(&mut record, &public) {
                out.push((key, record.finish()));
                continue;
            }
            self.callable(&mut record, &Callable {
                scope: None,
                compiled: name.to_string(),
                relative: None,
                params,
                param_attributes,
                variadic: variadic.as_deref().filter(|name| !internal || !name.starts_with("__elephc_")),
                variadic_by_ref: *variadic_by_ref,
                variadic_type: variadic_type.as_ref(),
                return_type: return_type.as_ref(),
                by_ref_return: *by_ref_return,
                attributes: &stmt.attributes,
                promoted: Vec::new(),
                body,
                span: stmt.span,
            });
            if internal {
                let module = elephc_builtin_contract::lookup(&public).map(|contract| contract.module.registered_name());
                record.set("ext", Value::opt_str(module.map(str::to_string)));
            }
            if let Some(sig) = self.check.functions.get(name) {
                record.set("gen", Value::Bool(sig.is_generator));
            }
            out.push((key, record.finish()));
        }
        out
    }

    /// Adds the shared callable fields to a function or method record.
    pub(super) fn callable(&mut self, record: &mut Record, callable: &Callable<'_>) {
        let required = callable
            .params
            .iter()
            .rposition(|(name, _, default, _)| default.is_none() && name != crate::func_args::HIDDEN_ARGC_PARAM)
            .map_or(0, |index| index + 1);
        let prefers_reference =
            !callable.span.is_from_source() && matches!(callable.compiled.as_str(), "array_multisort" | "extract");
        let mut params = Vec::new();
        for (index, (name, ty, default, by_ref)) in callable.params.iter().enumerate() {
            if name == crate::func_args::HIDDEN_ARGC_PARAM {
                continue;
            }
            let mut param = Record::default();
            param.set("n", Value::name(name));
            if let Some(ty) = ty {
                param.set("t", Value::Str(parameter_type(ty, default.as_ref(), callable.relative)));
            }
            param.set("ref", Value::Bool(*by_ref));
            // `prefer-ref`: a variable is passed by reference, any other value is accepted too.
            param.set("prefer", Value::Bool(*by_ref && prefers_reference));
            param.set("opt", Value::Bool(index >= required));
            param.set("promoted", Value::Bool(callable.promoted.contains(&name.as_str())));
            // The engine discards a default that a later required parameter makes unusable.
            if let Some(default) = default.as_ref().filter(|_| index >= required) {
                let default = &widened_default(default, ty.as_ref());
                let value = self.value(callable.scope, default);
                self.default(&mut param, callable.scope, callable.relative.is_some(), default, value);
                if !callable.span.is_from_source() {
                    param.set("it", Value::opt_str(match &default.kind {
                        ExprKind::StringLiteral(text) => Some(super::internals::string_text(text)),
                        _ => crate::codegen::reflection_default_text(None, None, default),
                    }));
                }
            }
            if let Some(groups) = callable.param_attributes.get(index) {
                param.set("attr", self.attributes(callable.scope, groups));
                if let Some(ty) = type_override(groups) {
                    param.set("t", Value::str(ty));
                    // A second argument marks a default the engine does not declare.
                    if groups.iter().flat_map(|group| &group.attributes).any(|attribute| attribute.args.len() > 1) {
                        param.remove(&["dv", "dc", "dt", "it"]);
                    }
                }
            }
            params.push(param.finish());
        }
        // Backtraces give every function a hidden collector for its surplus arguments.
        let variadic = callable.variadic.filter(|name| *name != crate::func_args::HIDDEN_ARGS_PARAM);
        if let Some(name) = variadic {
            let mut param = Record::default();
            param.set("n", Value::name(name));
            param.set("t", Value::opt_str(callable.variadic_type.map(|ty| type_text_in(ty, callable.relative))));
            param.set("ref", Value::Bool(callable.variadic_by_ref));
            param.set("prefer", Value::Bool(callable.variadic_by_ref && prefers_reference));
            param.set("opt", Value::Bool(true));
            param.set("var", Value::Bool(true));
            if let Some(groups) = callable.param_attributes.get(callable.params.len()) {
                param.set("attr", self.attributes(callable.scope, groups));
            }
            params.push(param.finish());
        }
        record.set("req", Value::Int(required as i64));
        record.set("p", Value::List(params));
        record.set("ret", Value::opt_str(callable.return_type.map(|ty| type_text_in(ty, callable.relative))));
        record.set("byref", Value::Bool(callable.by_ref_return));
        record.set("var", Value::Bool(variadic.is_some()));
        record.set("depr", Value::Bool(is_deprecated(callable.attributes)));
        if callable.span.is_from_source() || shows_internal_deprecations() {
            record.set("attr", self.attributes(callable.scope, callable.attributes));
        }
        self.static_variables(record, callable);
        self.location(record, callable.span);
        self.doc(record, callable.span);
    }

    /// Records a default expression: its evaluator `value`, constant name, and dump text.
    ///
    /// `resolved` tells whether the engine replaced `self::class` while compiling it.
    pub(super) fn default(&mut self, record: &mut Record, scope: Option<&str>, resolved: bool, default: &Expr, value: Value) {
        record.set("dv", value);
        let default = &super::named_constants::restore(default, &crate::docblock::named_constant);
        record.set("dc", Value::opt_str(constant_name(default)));
        let scope = scope.filter(|_| resolved);
        let info = scope.and_then(|scope| self.module.class_infos.get(scope));
        record.set("dt", Value::opt_str(crate::codegen::reflection_default_text(scope, info, default)));
    }

    /// Records `static` variables in declaration order with evaluators for their initializers.
    fn static_variables(&mut self, record: &mut Record, callable: &Callable<'_>) {
        let mut found = Vec::new();
        collect_static_variables(callable.body, &mut found);
        let mut out = Vec::new();
        for (name, init) in found {
            let value = self.value(callable.scope, init);
            if let Some(evaluated) = self.values.last_mut() {
                evaluated.owner = super::statics::owner(self.module, &callable.compiled, name);
            }
            out.push(Value::List(vec![Value::str(name), value]));
        }
        record.set("stat", Value::List(out));
    }
}

/// Collects `static $name = init` declarations without entering nested functions.
fn collect_static_variables<'a>(body: &'a [crate::parser::ast::Stmt], out: &mut Vec<(&'a str, &'a Expr)>) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::StaticVar { name, init } => out.push((name, init)),
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                collect_static_variables(then_body, out);
                for (_, body) in elseif_clauses {
                    collect_static_variables(body, out);
                }
                collect_static_variables(else_body.as_deref().unwrap_or_default(), out);
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Foreach { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::Synthetic(body) => collect_static_variables(body, out),
            StmtKind::Switch { cases, default, .. } => {
                // The tree keeps `default` apart; its position says where it was written.
                let mut bodies: Vec<&[crate::parser::ast::Stmt]> = cases.iter().map(|(_, body)| body.as_slice()).collect();
                if let Some(start) = default.as_ref().and_then(|body| body.first()).map(|stmt| stmt.span) {
                    let at = bodies
                        .iter()
                        .position(|body| body.first().is_some_and(|stmt| (stmt.span.line, stmt.span.col) > (start.line, start.col)))
                        .unwrap_or(bodies.len());
                    bodies.insert(at, default.as_deref().unwrap_or_default());
                }
                for body in bodies {
                    collect_static_variables(body, out);
                }
            }
            StmtKind::Try { try_body, catches, finally_body, .. } => {
                collect_static_variables(try_body, out);
                for catch in catches {
                    collect_static_variables(&catch.body, out);
                }
                collect_static_variables(finally_body.as_deref().unwrap_or_default(), out);
            }
            _ => {}
        }
    }
}

/// Returns the type a prelude parameter reports instead of its declared one.
///
/// The prelude declares `mixed` where PHP says `object`, so that closures pass and a wrong
/// argument throws its `TypeError` at run time.
fn type_override(groups: &[AttributeGroup]) -> Option<&str> {
    let attribute = groups.iter().flat_map(|group| &group.attributes).find(|attribute| super::is_type_override(attribute))?;
    match &attribute.args.first()?.kind {
        ExprKind::StringLiteral(text) => Some(text),
        _ => None,
    }
}

/// Returns a parameter's type text, widened by a literal null default.
fn parameter_type(ty: &TypeExpr, default: Option<&Expr>, relative: Option<Relative<'_>>) -> String {
    let is_null = default.is_some_and(|default| match &default.kind {
        ExprKind::Null => true,
        ExprKind::ConstRef(name) => php_symbol_key(name.as_str().trim_start_matches('\\')) == "null",
        _ => false,
    });
    if is_null {
        type_text_in(&TypeExpr::Nullable(Box::new(ty.clone())), relative)
    } else {
        type_text_in(ty, relative)
    }
}

/// Returns the constant a default names, as `getDefaultValueConstantName()` spells it.
fn constant_name(default: &Expr) -> Option<String> {
    match &default.kind {
        ExprKind::ConstRef(name) => Some(name.as_str().trim_start_matches('\\').to_string()),
        ExprKind::ScopedConstantAccess { receiver, name } => {
            let class = match receiver {
                StaticReceiver::Named(class) => class.as_str().trim_start_matches('\\').to_string(),
                StaticReceiver::Self_ => "self".to_string(),
                StaticReceiver::Parent => "parent".to_string(),
                _ => return None,
            };
            Some(format!("{class}::{name}"))
        }
        _ => None,
    }
}

/// Returns whether the profile has the `Deprecated` class, which internal declarations then carry.
pub(super) fn shows_internal_deprecations() -> bool {
    crate::codegen_support::compile_php_version() >= elephc_builtin_contract::PhpVersion::Php84
}

/// Returns whether a declaration carries `#[\Deprecated]`.
pub(super) fn is_deprecated(groups: &[AttributeGroup]) -> bool {
    groups
        .iter()
        .flat_map(|group| &group.attributes)
        .any(|attribute| php_symbol_key(attribute.name.as_canonical().trim_start_matches('\\')) == "deprecated")
}
