//! Purpose:
//! Builds the records of builtin functions and of extensions from the shared contracts.
//!
//! Called from:
//! - `super::Builder::build()`.
//!
//! Key details:
//! - A builtin function is recorded only when the program spells its name, or when it can list
//!   an extension's functions; the whole catalog would dwarf the program.
//! - elephc-only surfaces are not PHP modules and never appear.

use std::collections::BTreeMap;

use elephc_builtin_contract::{BuiltinContract, DefaultSpec, ParamSpec, PhpModule, TypeSpec};

use crate::names::{php_symbol_key, Name, NameKind};
use crate::parser::ast::{Expr, ExprKind, StaticReceiver, Stmt, StmtKind, TypeExpr};
use crate::span::Span;

use super::callables::Callable;
use super::types::type_text;
use super::{Builder, Record, Value};

/// php-src 8.5.10's `reflection` extension class list, in declaration order.
pub(crate) const REFLECTION_CLASSES: &[&str] = &[
    "ReflectionException",
    "Reflection",
    "Reflector",
    "ReflectionFunctionAbstract",
    "ReflectionFunction",
    "ReflectionGenerator",
    "ReflectionParameter",
    "ReflectionType",
    "ReflectionNamedType",
    "ReflectionUnionType",
    "ReflectionIntersectionType",
    "ReflectionMethod",
    "ReflectionClass",
    "ReflectionObject",
    "ReflectionProperty",
    "ReflectionClassConstant",
    "ReflectionExtension",
    "ReflectionZendExtension",
    "ReflectionReference",
    "ReflectionAttribute",
    "ReflectionEnum",
    "ReflectionEnumUnitCase",
    "ReflectionEnumBackedCase",
    "ReflectionFiber",
    "ReflectionConstant",
    "PropertyHookType",
];

/// php-src 8.5.10's `standard` extension classes surfaced by `getClassNames()`.
pub(crate) const STANDARD_CLASSES: &[&str] = &[
    "AssertionError",
    "Directory",
    "RoundingMode",
    "StreamBucket",
    "__PHP_Incomplete_Class",
    "php_user_filter",
];

impl Builder<'_> {
    /// Returns extension records and the builtin function records the program can reach.
    pub(super) fn internal_records(&mut self, usage: &crate::prelude_prune::usage::Usage) -> Vec<(String, Value)> {
        let whole = (["getfunctions", "getclosure"].iter().any(|method| usage.methods.contains(*method))
            && usage.classes.contains("reflectionextension"))
            || crate::reflection_prelude::reflects_any_function(usage);
        // Defaults and attribute arguments name functions the program's own code may not.
        let values: Vec<_> = self
            .values
            .iter()
            .map(|value| Stmt::new(StmtKind::ExprStmt(value.expr.clone()), value.expr.span))
            .collect();
        let evaluated = crate::prelude_prune::usage::collect(&values);
        let mut out = Vec::new();
        let mut extensions: BTreeMap<PhpModule, [Vec<Value>; 3]> = BTreeMap::new();
        for contract in elephc_builtin_contract::contracts() {
            if contract.internal || contract.extension || !contract.module.is_php() {
                continue;
            }
            extensions.entry(contract.module).or_default()[0].push(Value::str(contract.name));
            let key = php_symbol_key(contract.name);
            let named = [usage, &evaluated]
                .iter()
                .any(|usage| usage.literals.contains(&key) || usage.functions.contains(&key));
            if !whole && !named {
                continue;
            }
            let record = self.builtin_function(contract);
            out.push((format!("{key}()"), record));
        }
        if whole || usage.literals.contains("extract") {
            let mut record = Record::default();
            record.set("n", Value::str("extract"));
            record.set("int", Value::Bool(true));
            // It writes local variables named at run time, so it exists for reflection only.
            self.engine_signature(&mut record, "extract");
            out.push(("extract()".to_string(), record.finish()));
        }
        for class in elephc_builtin_contract::classes() {
            if !class.internal && !class.extension && class.module.is_php() {
                extensions.entry(class.module).or_default()[1].push(Value::str(class.name));
            }
        }
        for constant in elephc_builtin_contract::constants() {
            if constant.module.is_php() {
                extensions.entry(constant.module).or_default()[2].push(Value::str(constant.name));
            }
        }
        for module in PhpModule::ALL.iter().filter(|module| module.is_php()) {
            let Some([functions, classes, constants]) = extensions.remove(module) else { continue };
            // The order php-src registers them in; classes elephc adds nothing about are still named.
            let registered = match module {
                PhpModule::Reflection => REFLECTION_CLASSES,
                PhpModule::Standard => STANDARD_CLASSES,
                _ => &[],
            };
            let classes = registered
                .iter()
                .map(|name| Value::str(*name))
                .chain(classes.into_iter().filter(|class| {
                    !registered.iter().any(|name| *class == Value::str(*name))
                }))
                .collect();
            let mut record = Record::default();
            record.set("n", Value::str(module.registered_name()));
            record.set("f", Value::List(functions));
            record.set("c", Value::List(classes));
            record.set("k", Value::List(constants));
            out.push((format!("ext:{}", module.php_name()), record.finish()));
        }
        out
    }

    /// Builds one builtin function record from its contract.
    pub(super) fn builtin_function(&mut self, contract: &BuiltinContract) -> Value {
        let mut record = Record::default();
        record.set("n", Value::str(contract.name));
        record.set("int", Value::Bool(true));
        record.set("ext", Value::str(contract.module.registered_name()));
        if self.engine_signature(&mut record, contract.name) {
            return record.finish();
        }
        // The declarations of ext/pgsql changed with each PHP minor.
        let profile = elephc_builtin_contract::pgsql_function(contract.name).map(|contract| {
            elephc_builtin_contract::pgsql_signature(contract, crate::codegen_support::compile_php_version().version_id())
        });
        let required = profile
            .as_ref()
            .map_or_else(|| contract.signature().required_param_count(), |profile| profile.required_param_count());
        let declared = profile.as_ref().map_or(contract.params, |profile| &profile.params);
        let returns = profile.as_ref().map_or(contract.returns, |profile| profile.returns);
        let deprecation = contract
            .deprecation
            .filter(|deprecation| deprecation.is_active_for(crate::codegen_support::compile_php_version()));
        let deprecated = profile.as_ref().map_or(deprecation.is_some(), |profile| profile.is_deprecated);
        let mut params = Vec::new();
        for (index, param) in declared.iter().enumerate() {
            params.push(self.builtin_parameter(param, index >= required));
        }
        if let Some(name) = contract.variadic {
            let mut param = Record::default();
            param.set("n", Value::str(name));
            param.set("t", Value::str("mixed"));
            param.set("ref", Value::Bool(contract.variadic_by_ref));
            param.set("opt", Value::Bool(true));
            param.set("var", Value::Bool(true));
            params.push(param.finish());
        }
        record.set("req", Value::Int(required as i64));
        record.set("p", Value::List(params));
        record.set("ret", Value::opt_str(spec_type(returns).as_ref().map(type_text)));
        record.set("byref", Value::Bool(contract.by_ref_return));
        record.set("var", Value::Bool(contract.variadic.is_some()));
        record.set("depr", Value::Bool(deprecated));
        if let Some(deprecation) = deprecation.filter(|_| super::callables::shows_internal_deprecations()) {
            let since = deprecation.since.map(|version| version.as_str());
            let group = super::constants::deprecated_attribute(since, deprecation.message);
            record.set("attr", self.attributes(None, &[group]));
        }
        record.finish()
    }

    /// Stores the engine's declaration in the record of an internal function.
    pub(super) fn engine_signature(&mut self, record: &mut Record, name: &str) -> bool {
        let Some((declared, extension)) = super::engine_classes::function(name) else { return false };
        self.callable(record, &Callable {
            scope: None,
            compiled: php_symbol_key(name),
            relative: None,
            params: &declared.params,
            param_attributes: &declared.param_attributes,
            variadic: declared.variadic.as_deref(),
            variadic_by_ref: declared.variadic_by_ref,
            variadic_type: declared.variadic_type.as_ref(),
            return_type: declared.return_type.as_ref(),
            by_ref_return: false,
            attributes: &declared.attributes,
            promoted: Vec::new(),
            body: &[],
            span: Span::dummy(),
        });
        record.set("ext", Value::str(extension));
        true
    }

    /// Builds one builtin parameter record, keeping the arginfo spelling of its default.
    fn builtin_parameter(&mut self, param: &ParamSpec, optional: bool) -> Value {
        let mut record = Record::default();
        record.set("n", Value::str(param.name));
        record.set("t", Value::opt_str(spec_type(param.ty).as_ref().map(type_text)));
        record.set("ref", Value::Bool(param.by_ref));
        record.set("opt", Value::Bool(optional));
        if let Some(default) = param.default.filter(|_| optional) {
            let (expr, text, constant) = spec_default(default);
            if let Some(expr) = expr {
                record.set("dv", self.value(None, &expr));
            }
            record.set("it", Value::str(text));
            record.set("dc", Value::opt_str(constant));
        }
        record.finish()
    }
}

/// Adds the folded names of the classes a contract's return type mentions.
pub(super) fn returned_class(spec: TypeSpec, out: &mut Vec<String>) {
    let mut pending: Vec<TypeExpr> = spec_type(spec).into_iter().collect();
    while let Some(ty) = pending.pop() {
        match ty {
            TypeExpr::Named(name) => out.push(php_symbol_key(name.as_str().trim_start_matches('\\'))),
            TypeExpr::Nullable(inner) => pending.push(*inner),
            TypeExpr::Union(members) => pending.extend(members),
            _ => {}
        }
    }
}

/// Converts a contract type to a declared type; `Untyped` positions have none.
fn spec_type(spec: TypeSpec) -> Option<TypeExpr> {
    let named = |name: &str| TypeExpr::Named(Name::unqualified(name));
    Some(match spec {
        TypeSpec::Int => TypeExpr::Int,
        TypeSpec::Float => TypeExpr::Float,
        TypeSpec::Str => TypeExpr::Str,
        TypeSpec::Bool => TypeExpr::Bool,
        TypeSpec::False => TypeExpr::False,
        TypeSpec::Void => TypeExpr::Void,
        TypeSpec::Object => named("object"),
        TypeSpec::Class(name) => named(name),
        TypeSpec::Untyped => return None,
        TypeSpec::True => named("true"),
        TypeSpec::Null => named("null"),
        TypeSpec::Array => named("array"),
        TypeSpec::Callable => named("callable"),
        TypeSpec::Mixed | TypeSpec::Ptr => named("mixed"),
        TypeSpec::Nullable(inner) => TypeExpr::Nullable(Box::new(spec_type(*inner)?)),
        TypeSpec::Union(members) => {
            TypeExpr::Union(members.iter().copied().filter_map(spec_type).collect())
        }
    })
}

/// Returns a string default as the engine's stubs spell it.
pub(super) fn string_text(value: &str) -> String {
    let text = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
        .replace('\0', "\\x00")
        .replace('\u{b}', "\\v")
        .replace('\u{c}', "\\f");
    format!("\"{text}\"")
}

/// Returns a contract default as an expression, its arginfo text, and the constant it names.
fn spec_default(spec: DefaultSpec) -> (Option<Expr>, String, Option<String>) {
    let expr = |kind| Some(Expr::new(kind, Span::dummy()));
    let constant = |name: &str| {
        (expr(ExprKind::ConstRef(Name::unqualified(name))), name.to_string(), Some(name.to_string()))
    };
    match spec {
        DefaultSpec::Null => (expr(ExprKind::Null), "null".into(), None),
        DefaultSpec::Int(value) => (expr(ExprKind::IntLiteral(value)), value.to_string(), None),
        DefaultSpec::Bool(value) => (expr(ExprKind::BoolLiteral(value)), value.to_string(), None),
        DefaultSpec::Float(value) => {
            (expr(ExprKind::FloatLiteral(value)), elephc_builtin_contract::reflection_format::float(value), None)
        }
        DefaultSpec::Str(value) => {
            (expr(ExprKind::StringLiteral(value.to_string())), string_text(value), None)
        }
        DefaultSpec::IntMax => constant("PHP_INT_MAX"),
        DefaultSpec::ErrorAll => constant("E_ALL"),
        DefaultSpec::EmptyArray => (expr(ExprKind::ArrayLiteral(Vec::new())), "[]".into(), None),
        DefaultSpec::Constant(name) => constant(name),
        DefaultSpec::Expr(text) => (None, text.to_string(), None),
        DefaultSpec::ClassConstant { class, name } => {
            let receiver = StaticReceiver::Named(Name::from_parts(NameKind::FullyQualified, vec![class.to_string()]));
            let text = format!("{class}::{name}");
            (expr(ExprKind::ScopedConstantAccess { receiver, name: name.to_string() }), text.clone(), Some(text))
        }
    }
}
