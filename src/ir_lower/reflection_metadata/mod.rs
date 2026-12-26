//! Purpose:
//! Builds what the reflection prelude reads at run time: one serialized string of declaration
//! records, and ordinary functions that evaluate constant expressions or reach members from
//! inside their declaring class.
//!
//! Called from:
//! - `crate::ir_lower::program::lower()`, once every source body has been lowered.
//!
//! Key details:
//! - The prelude declares placeholder functions named with [`PREFIX`]; their bodies are skipped
//!   by declaration lowering and written here, when the checker's class layouts are final.
//! - Accessors are lowered with the declaring class as lexical scope, so visibility, private
//!   shadowing, hooks, readonly rules and coercions come from the normal lowering pipeline and
//!   need no target-specific code.
//! - A record lists only what its class declares; the prelude walks parents and interfaces.

mod callables;
mod engine_classes;
mod classes;
mod closures;
mod constants;
mod evaluation;
mod internals;
mod members;
mod named_constants;
mod php_value;
mod primitives;
mod statics;
mod types;

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::ir::Module;
use crate::names::{php_symbol_key, Name};
use crate::reflection_prelude::{is_program_source, user_usage, PLACEHOLDER_PREFIX as PREFIX};
use crate::parser::ast::{AttributeGroup, BinOp, CallableTarget, CastType, Expr, ExprKind, Program, Stmt, StmtKind, TypeExpr};
use crate::span::Span;
use crate::types::{CheckResult, FunctionSig, PhpType};

use members::{float_result, widens_to_float};
use php_value::{Record, Value};
pub(crate) use internals::{REFLECTION_CLASSES, STANDARD_CLASSES};
pub(in crate::ir_lower) use closures::{
    binds_closures, record_closure, record_method_wrapper, record_scoped_closure, reset_closures,
};
pub(in crate::ir_lower) use primitives::lower_primitive;
pub(in crate::ir_lower) use statics::borrowed as borrowed_static;
pub(crate) use statics::storage_owner as static_storage_owner;

/// A constant expression evaluated on demand, with the class scope it was written in.
struct Evaluated {
    scope: Option<String>,
    expr: Expr,
    /// Whether the getter that reads it reports the deprecated constants it names itself.
    quiet: bool,
    /// The line deprecated reads report, instead of the line that called the getter.
    at: Option<Span>,
    /// Whether an integer result becomes a float, as the declared type makes the engine do.
    float: bool,
    /// The function static this reads, instead of evaluating `expr` anew.
    owner: Option<statics::StaticOwner>,
}

/// Bodies one class contributes to the scoped accessors, keyed by member index.
#[derive(Default)]
struct ClassAccessors {
    get: Vec<(i64, Vec<Stmt>)>,
    set: Vec<(i64, Vec<Stmt>)>,
    initialized: Vec<(i64, Vec<Stmt>)>,
    callable: Vec<(i64, Vec<Stmt>)>,
}

/// Accumulates records and accessor bodies while declarations are visited.
struct Builder<'a> {
    module: &'a Module,
    check: &'a CheckResult,
    /// Folded names of the class-likes the program can reflect, or `None` for all of them.
    reachable: Option<HashSet<String>>,
    /// Source declarations by folded name; compiler-injected class-likes are absent.
    declarations: HashMap<String, &'a Stmt>,
    /// Public names of the functions declared under a hidden one, by folded public key.
    variants: HashMap<String, String>,
    /// Expressions to evaluate at run time, numbered from `first_value`.
    values: Vec<Evaluated>,
    first_value: usize,
    accessors: Vec<(i64, String, ClassAccessors)>,
    /// The source classes below each class, by compiled name, with their record ids.
    heirs: HashMap<String, Vec<(i64, String)>>,
}

impl Builder<'_> {
    /// Registers an expression and returns the id the prelude evaluates it with.
    fn value(&mut self, scope: Option<&str>, expr: &Expr) -> Value {
        self.evaluated(scope, expr, false)
    }

    /// Registers a class constant or property default, whose deprecated reads its getter reports.
    fn quiet_value(&mut self, scope: Option<&str>, expr: &Expr) -> Value {
        self.evaluated(scope, expr, true)
    }

    /// Registers the value of a member of type `ty`, which widens an integer to a float.
    fn typed_value(&mut self, scope: &str, expr: &Expr, ty: Option<&TypeExpr>) -> Value {
        let id = self.quiet_value(Some(scope), expr);
        if let Some(value) = self.values.last_mut() {
            value.float = ty.is_some_and(widens_to_float) && !matches!(expr.kind,
                ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_) | ExprKind::Null | ExprKind::BoolLiteral(_));
        }
        id
    }

    /// Registers one evaluator.
    fn evaluated(&mut self, scope: Option<&str>, expr: &Expr, quiet: bool) -> Value {
        let expr = evaluation::exact(expr, scope, self.module);
        self.values.push(Evaluated { scope: scope.map(str::to_string), expr, quiet, at: None, float: false, owner: None });
        Value::Int((self.first_value + self.values.len()) as i64 - 1)
    }

    /// Returns the file index and line range of a physical declaration.
    fn location(&mut self, record: &mut Record, span: Span) {
        if span.line == 0 || span.line >= crate::span::SYNTHETIC_LINE_BASE {
            return;
        }
        if !self.module.source_paths.contains_key(&span.source_id()) {
            return;
        }
        record.set("file", Value::Int(self.module.source_file_id(span)));
        record.set("from", Value::Int(i64::from(span.line)));
        record.set("to", Value::Int(i64::from(span.end_line.max(span.line))));
    }

    /// Stores the doc comment written before `span`, if there is one.
    fn doc(&self, record: &mut Record, span: Span) {
        record.set("doc", Value::opt_str(crate::docblock::raw_doc_comment(span)));
    }

    /// Encodes attributes as `[name, packed site, arguments id, argument texts, newInstance() arguments
    /// id]` in source order, without the trailing parts an attribute does not need.
    fn attributes(&mut self, scope: Option<&str>, groups: &[AttributeGroup]) -> Value {
        let mut out = Vec::new();
        for attribute in groups.iter().flat_map(|group| &group.attributes) {
            if is_type_override(attribute) {
                continue;
            }
            let site = Some(attribute.span).filter(|span| span.is_from_source()).map_or(0, |span| self.module.packed_site(span));
            let mut item = vec![
                Value::name(attribute.name.as_canonical().trim_start_matches('\\')),
                Value::Int(site),
            ];
            if !attribute.args.is_empty() {
                let moved = evaluation::reporting_at_caller(&attribute.args);
                let arguments = argument_array(moved.as_deref().unwrap_or(&attribute.args), attribute.span);
                item.push(self.value(scope, &arguments));
                item.push(self.argument_texts(scope, &attribute.args).unwrap_or(Value::Null));
                if moved.is_some() {
                    // `newInstance()` reports them where the attribute is written.
                    item.push(self.value(scope, &arguments));
                    if let Some(value) = self.values.last_mut() {
                        value.at = Some(attribute.span);
                    }
                }
            }
            out.push(Value::List(item));
        }
        Value::List(out)
    }
}

impl Builder<'_> {
    /// Returns the source text of attribute arguments that are not all plain literals.
    ///
    /// A dump prints them without evaluating them, so an undefined name does not fail.
    fn argument_texts(&self, scope: Option<&str>, args: &[Expr]) -> Option<Value> {
        let info = scope.and_then(|scope| self.module.class_infos.get(scope));
        let mut texts = Vec::new();
        let mut plain = true;
        for arg in args {
            let (name, value) = match &arg.kind {
                ExprKind::NamedArg { name, value } => (format!("{name} = "), &**value),
                ExprKind::Spread(_) => return None,
                _ => (String::new(), arg),
            };
            let text = crate::codegen::reflection_default_text(scope, info, value);
            plain &= text.is_none();
            texts.push(match text {
                Some(text) => Value::str(format!("{name}{text}")),
                None => Value::List(vec![Value::str(name), self.literal(value)?]),
            });
        }
        (!plain).then_some(Value::List(texts))
    }

    /// Returns a plain literal as a value the dump formats, or `None` for any other expression.
    fn literal(&self, expr: &Expr) -> Option<Value> {
        Some(match &expr.kind {
            ExprKind::IntLiteral(value) => Value::Int(*value),
            ExprKind::BoolLiteral(value) => Value::Bool(*value),
            ExprKind::StringLiteral(value) => Value::str(value.as_str()),
            _ => return None,
        })
    }
}

/// Returns whether a function is one this module writes for the prelude's placeholders.
pub(in crate::ir_lower) fn is_generated(function: &str) -> bool {
    function.trim_start_matches('\\').starts_with(PREFIX)
}

/// Returns whether an attribute is the prelude's own note about a parameter's reported type.
fn is_type_override(attribute: &crate::parser::ast::Attribute) -> bool {
    attribute.name.as_canonical().trim_start_matches('\\') == "__ElephcType"
}

/// Builds the array `ReflectionAttribute::getArguments()` returns for written arguments.
fn argument_array(args: &[Expr], span: Span) -> Expr {
    use crate::parser::ast::ArrayEntry;
    let entries = args
        .iter()
        .map(|arg| match &arg.kind {
            ExprKind::NamedArg { name, value } => ArrayEntry::Keyed(
                Expr::new(ExprKind::StringLiteral(name.clone()), arg.span),
                (**value).clone(),
            ),
            ExprKind::Spread(value) => ArrayEntry::Spread((**value).clone()),
            _ => ArrayEntry::Value(arg.clone()),
        })
        .collect::<Vec<_>>();
    if entries.iter().all(|entry| matches!(entry, ArrayEntry::Value(_))) {
        return Expr::new(ExprKind::ArrayLiteral(args.to_vec()), span);
    }
    Expr::new(ExprKind::ArrayLiteralMixed(entries), span)
}

/// Indexes every class-like and function declaration of the lowered program by folded name.
fn index_declarations<'a>(program: &'a [Stmt], out: &mut HashMap<String, &'a Stmt>) {
    for stmt in program {
        match &stmt.kind {
            StmtKind::ClassDecl { name, .. }
            | StmtKind::InterfaceDecl { name, .. }
            | StmtKind::TraitDecl { name, .. }
            | StmtKind::EnumDecl { name, .. } => {
                out.entry(php_symbol_key(name.trim_start_matches('\\'))).or_insert(stmt);
            }
            StmtKind::FunctionDecl { name, .. } => {
                out.entry(format!("{}()", php_symbol_key(name.trim_start_matches('\\')))).or_insert(stmt);
            }
            StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body)
            | StmtKind::IncludeOnceGuard { body, .. } => index_declarations(body, out),
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                index_declarations(then_body, out);
                for (_, body) in elseif_clauses {
                    index_declarations(body, out);
                }
                if let Some(body) = else_body {
                    index_declarations(body, out);
                }
            }
            _ => {}
        }
    }
}

/// Indexes the functions of included files under their public name.
///
/// The resolver declares each under a hidden name per inclusion; returns the public spellings.
fn index_variants(program: &[Stmt], out: &mut HashMap<String, &Stmt>) -> HashMap<String, String> {
    let key = |name: &str| format!("{}()", php_symbol_key(name.trim_start_matches('\\')));
    let mut names = HashMap::new();
    for stmt in program {
        let StmtKind::FunctionVariantGroup { name, variants } = &stmt.kind else { continue };
        let declared: Vec<_> = variants.iter().filter_map(|variant| out.remove(&key(variant))).collect();
        if let Some(stmt) = declared.first() {
            out.insert(key(name), stmt);
            names.insert(key(name), name.trim_start_matches('\\').to_string());
        }
    }
    names
}

/// Writes the placeholder bodies the program's reflectors call, or nothing when none survived.
pub(super) fn lower_placeholders(
    program: &Program,
    module: &mut Module,
    check: &CheckResult,
    constants: &HashMap<String, (ExprKind, PhpType)>,
    fibers: &HashMap<String, FunctionSig>,
) {
    if !crate::reflection_prelude::active() {
        return;
    }
    let mut declarations = HashMap::new();
    index_declarations(program, &mut declarations);
    let variants = index_variants(program, &mut declarations);
    let wanted: BTreeSet<String> = declarations
        .keys()
        .filter_map(|key| key.strip_suffix("()"))
        .filter(|name| name.starts_with(PREFIX))
        .map(str::to_string)
        .collect();
    if wanted.is_empty() {
        return;
    }
    let mut functions = check.functions.clone();
    let (mut variants, mut heirs, mut reachable) = (variants, HashMap::new(), None);
    let (mut records, mut dispatch, mut first_value, mut declared) = (Vec::new(), Vec::new(), 0, false);
    // Lowering a value can create closures, whose own records may hold further values.
    let blob = loop {
        let mut builder = Builder {
            module,
            check,
            reachable,
            declarations: declarations.clone(),
            variants,
            heirs,
            values: Vec::new(),
            first_value,
            accessors: Vec::new(),
        };
        let found = if declared { builder.closure_records() } else { builder.records(program) };
        if declared && found.is_empty() {
            break builder.render(&records);
        }
        records.extend(found);
        let (values, accessors) = (std::mem::take(&mut builder.values), std::mem::take(&mut builder.accessors));
        (reachable, variants, heirs) = (builder.reachable, builder.variants, builder.heirs);
        let count = values.len();
        let mut emitter = Emitter { module, check, constants, fibers, functions, wanted: &wanted };
        emitter.values(values, first_value, &mut dispatch);
        if !std::mem::replace(&mut declared, true) {
            emitter.accessors(accessors);
        }
        first_value += count;
        functions = emitter.functions;
    };
    let mut emitter = Emitter { module, check, constants, fibers, functions, wanted: &wanted };
    emitter.value_dispatcher(dispatch);
    emitter.blob(blob);
}

impl Builder<'_> {
    /// Returns the keyed records of the program's declarations and of the closures lowered so far.
    fn records(&mut self, program: &[Stmt]) -> Vec<(String, Value)> {
        let usage = user_usage(program);
        self.reachable = self.reachable_classes(program, &usage);
        let mut records = self.class_records();
        records.extend(self.function_records(&usage));
        records.extend(self.closure_records());
        records.extend(self.internal_records(&usage));
        records.extend(self.global_constant_records(program, &usage));
        records
    }

    /// Renders the records behind an index that gives the place of each one.
    ///
    /// A record can hold any text the program writes, a doc comment for one, so nothing in it can
    /// mark where it ends. An index entry is `\n#`, the length of the key, `:`, the key, a line
    /// break, and the offset and the length of the record as [`PLACE_DIGITS`] digits each. The
    /// text starts with the length of the index in as many digits.
    fn render(&self, records: &[(String, Value)]) -> String {
        let files = Value::List(self.module.source_files.iter().map(Value::str).collect());
        let mut texts = String::new();
        let mut places = Vec::new();
        let mut start = 0;
        for (key, record) in records.iter().map(|(key, record)| (key.as_str(), record)).chain([(FILES_KEY, &files)]) {
            let mut text = String::new();
            record.write(&mut text);
            let length = php_value::byte_len(&text);
            places.push((php_value::literal_name(key), start, length));
            texts.push_str(&text);
            start += length;
        }
        let entry = |key: &str, start: usize, length: usize| {
            format!("\n#{}:{key}\n{start:0PLACE_DIGITS$}{length:0PLACE_DIGITS$}", php_value::byte_len(key))
        };
        let index: usize =
            PLACE_DIGITS + places.iter().map(|(key, ..)| php_value::byte_len(&entry(key, 0, 0))).sum::<usize>();
        let mut out = format!("{index:0PLACE_DIGITS$}");
        for (key, start, length) in &places {
            out.push_str(&entry(key, index + start, *length));
        }
        out.push_str(&texts);
        out
    }
}

/// The key of the list of source files. The colon keeps it apart from a class of that name.
const FILES_KEY: &str = "files:";

/// Digits of each number in the index of the records.
const PLACE_DIGITS: usize = 10;

/// Lowers the generated functions into the module.
struct Emitter<'a> {
    module: &'a mut Module,
    check: &'a CheckResult,
    constants: &'a HashMap<String, (ExprKind, PhpType)>,
    fibers: &'a HashMap<String, FunctionSig>,
    functions: HashMap<String, FunctionSig>,
    wanted: &'a BTreeSet<String>,
}

impl Emitter<'_> {
    /// Lowers one function and makes it callable from the bodies lowered after it.
    fn function(&mut self, name: &str, params: &[(&str, PhpType)], returns: PhpType, scope: Option<&str>, body: Vec<Stmt>) {
        let params: Vec<_> = params.iter().map(|(name, ty)| (name.to_string(), ty.clone())).collect();
        let signature = super::function::lower_scoped_synthetic_function(
            name, &params, returns, scope, &body, self.module, self.check, &self.functions,
            self.constants, self.fibers,
        );
        self.functions.insert(name.to_string(), signature);
    }

    /// Returns whether the prelude kept the placeholder `suffix`.
    fn wants(&self, suffix: &str) -> bool {
        self.wanted.contains(&format!("{PREFIX}{suffix}"))
    }

    /// Writes the function that returns the text of one record, or an empty string.
    ///
    /// It searches the literal in place: a function returning the whole text would copy it.
    fn blob(&mut self, blob: String) {
        if !self.wants("blob") {
            return;
        }
        let binary = |left: Expr, op: BinOp, right: Expr| {
            Expr::new(ExprKind::BinaryOp { left: Box::new(left), op, right: Box::new(right) }, Span::dummy())
        };
        let assign = |name: &str, value: Expr| {
            Stmt::new(StmtKind::Assign { name: name.to_string(), value }, Span::dummy())
        };
        let integer = |expr: Expr| {
            Expr::new(ExprKind::Cast { target: CastType::Int, expr: Box::new(expr) }, Span::dummy())
        };
        let text = || string(&blob);
        let concat = |left: Expr, right: Expr| binary(left, BinOp::Concat, right);
        let int = |value: usize| Expr::int_lit(value as i64);
        let place = |from: Expr| integer(call("substr", vec![text(), from, int(PLACE_DIGITS)]));
        let marker = concat(
            concat(string("\n#"), call("strlen", vec![variable("key")])),
            concat(concat(string(":"), variable("key")), string("\n")),
        );
        let absent = binary(variable("at"), BinOp::StrictEq, Expr::new(ExprKind::BoolLiteral(false), Span::dummy()));
        // The text of a record can look like an entry, but the index comes first.
        let outside = binary(integer(variable("at")), BinOp::GtEq, place(int(0)));
        let from = integer(binary(integer(variable("at")), BinOp::Add, call("strlen", vec![variable("marker")])));
        let length = place(integer(binary(variable("from"), BinOp::Add, int(PLACE_DIGITS))));
        let body = vec![
            assign("marker", marker),
            assign("at", call("strpos", vec![text(), variable("marker")])),
            Stmt::new(
                StmtKind::If {
                    condition: binary(absent, BinOp::Or, outside),
                    then_body: vec![return_stmt(string(""))],
                    elseif_clauses: Vec::new(),
                    else_body: None,
                },
                Span::dummy(),
            ),
            assign("from", from),
            return_stmt(call("substr", vec![text(), place(variable("from")), length])),
        ];
        self.function(&format!("{PREFIX}blob"), &[("key", PhpType::Str)], PhpType::Str, None, body);
    }

    /// Writes one evaluator per class scope for the values numbered from `first`.
    ///
    /// Appends to `dispatch` the ids each evaluator answers and the call that reaches it.
    fn values(&mut self, values: Vec<Evaluated>, first: usize, dispatch: &mut Vec<(Vec<Expr>, Vec<Stmt>)>) {
        if !self.wants("value") {
            return;
        }
        let mut scopes: Vec<(Option<String>, Vec<(i64, Vec<Stmt>)>)> = Vec::new();
        for (id, mut value) in (first..).zip(values) {
            let float = value.float;
            if let Some(owner) = value.owner.take() {
                let name = format!("{PREFIX}static_{id}");
                let body = statics::body(&owner, value.expr.clone());
                let scope = value.scope.clone();
                let constant = statics::is_constant(&value.expr, scope.as_deref(), self.module);
                statics::with_borrowed(&owner, constant, || {
                    self.function(&name, &[], PhpType::Mixed, scope.as_deref(), body);
                });
                value.expr = call(&name, Vec::new());
            }
            if self.reads_deprecated(&value) {
                let name = format!("{PREFIX}value_once_{id}");
                self.reporting_value(&name, value);
                value = Evaluated { scope: None, expr: call(&name, Vec::new()), quiet: true, at: None, float, owner: None };
            }
            let position = scopes.iter().position(|(scope, _)| *scope == value.scope).unwrap_or_else(|| {
                scopes.push((value.scope.clone(), Vec::new()));
                scopes.len() - 1
            });
            let body = if float { float_result(value.expr) } else { vec![return_stmt(value.expr)] };
            scopes[position].1.push((id as i64, body));
        }
        for (scope, cases) in scopes {
            let name = format!("{PREFIX}value_{}", dispatch.len());
            let ids: Vec<Expr> = cases.iter().map(|(id, _)| int(*id)).collect();
            let body = switch("i", cases);
            self.function(&name, &[("i", PhpType::Int)], PhpType::Mixed, scope.as_deref(), body);
            dispatch.push((ids, vec![return_stmt(call(&name, vec![variable("i")]))]));
        }
    }

    /// Writes the function that selects the evaluator of a value id.
    fn value_dispatcher(&mut self, dispatch: Vec<(Vec<Expr>, Vec<Stmt>)>) {
        if !self.wants("value") {
            return;
        }
        let body = switch_groups("i", dispatch);
        self.function(&format!("{PREFIX}value"), &[("i", PhpType::Int)], PhpType::Mixed, None, body);
    }

    /// Returns whether evaluating a value reads a deprecated constant.
    fn reads_deprecated(&self, value: &Evaluated) -> bool {
        let tables = super::initializer_reads::ConstantTables {
            classes: &self.module.class_infos,
            interfaces: &self.module.interface_infos,
        };
        super::initializer_reads::default_reaches_deprecated_read(&tables, value.scope.as_deref(), &value.expr)
    }

    /// Writes the evaluator of one value that reads a deprecated constant.
    ///
    /// The engine evaluates it inside an internal method, so it reports the line that called it.
    fn reporting_value(&mut self, name: &str, value: Evaluated) {
        use super::initializer_evaluation::{with_frame, InitializerFrame, LineSource};
        let base = value.at.map_or(LineSource::Caller, LineSource::Static);
        let frame = InitializerFrame::top_unfolded(value.scope.is_some(), base, &value.expr, None);
        let body = vec![return_stmt(value.expr)];
        let scope = value.scope;
        let write = |emitter: &mut Self| emitter.function(name, &[], PhpType::Mixed, scope.as_deref(), body);
        if value.quiet {
            super::expr::with_constant_deprecations_suppressed(|| write(self));
        } else {
            with_frame(frame, || write(self));
        }
    }

    /// Writes the property and method accessors of every class, one dispatcher per operation.
    fn accessors(&mut self, classes: Vec<(i64, String, ClassAccessors)>) {
        let mut get = Vec::new();
        let mut set = Vec::new();
        let mut initialized = Vec::new();
        let mut callable = Vec::new();
        for (id, class, bodies) in classes {
            get.push((id, class.clone(), bodies.get));
            set.push((id, class.clone(), bodies.set));
            initialized.push((id, class.clone(), bodies.initialized));
            callable.push((id, class, bodies.callable));
        }
        self.accessor("get", PhpType::Mixed, false, get);
        self.accessor("set", PhpType::Mixed, true, set);
        self.accessor("initialized", PhpType::Mixed, false, initialized);
        self.accessor("callable", PhpType::Mixed, false, callable);
    }

    /// Writes one operation: a scoped function per class, then the dispatcher over class ids.
    ///
    /// Static members take no receiver, so each class gets a second function without `$this`
    /// when the caller passes null.
    fn accessor(
        &mut self,
        operation: &str,
        returns: PhpType,
        has_value: bool,
        classes: Vec<(i64, String, Vec<(i64, Vec<Stmt>)>)>,
    ) {
        if !self.wants(operation) {
            return;
        }
        let mut dispatch = Vec::new();
        for (id, class, cases) in classes {
            let (instance, fixed): (Vec<_>, Vec<_>) = cases.into_iter().partition(|(_, body)| uses_this(body));
            let mut arms = Vec::new();
            for (cases, receiver) in [(fixed, false), (instance, true)] {
                if cases.is_empty() {
                    continue;
                }
                let name = format!("{PREFIX}{operation}_{id}{}", if receiver { "_o" } else { "" });
                let mut params = vec![("i", PhpType::Int)];
                let mut args = vec![variable("i")];
                if receiver {
                    params.insert(0, ("this", PhpType::Object(class.clone())));
                    args.insert(0, variable("o"));
                }
                if has_value {
                    params.push(("v", PhpType::Mixed));
                    args.push(variable("v"));
                }
                let ids: Vec<Expr> = cases.iter().map(|(id, _)| int(*id)).collect();
                self.function(&name, &params, returns.clone(), Some(&class), switch("i", cases));
                arms.push((ids, vec![return_stmt(call(&name, args))]));
            }
            if !arms.is_empty() {
                dispatch.push((vec![int(id)], switch_groups("i", arms)));
            }
        }
        let mut params = vec![("c", PhpType::Int), ("i", PhpType::Int), ("o", PhpType::Mixed)];
        if has_value {
            params.push(("v", PhpType::Mixed));
        }
        let body = switch_groups("c", dispatch);
        self.function(&format!("{PREFIX}{operation}"), &params, returns, None, body);
    }
}

/// Returns whether a generated body names `$this`.
fn uses_this(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match &stmt.kind {
        StmtKind::Return(Some(expr)) => names_this(expr),
        StmtKind::PropertyAssign { object, .. } => names_this(object),
        _ => false,
    })
}

/// Returns whether a generated expression reads `$this`.
fn names_this(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::This => true,
        ExprKind::Variable(name) => name == "this",
        ExprKind::PropertyAccess { object, .. } => names_this(object),
        ExprKind::FunctionCall { args, .. } => args.iter().any(names_this),
        ExprKind::FirstClassCallable(CallableTarget::Method { object, .. }) => names_this(object),
        _ => false,
    }
}

/// Builds `return $expr;`.
fn return_stmt(expr: Expr) -> Stmt {
    Stmt::new(StmtKind::Return(Some(expr)), Span::dummy())
}

/// Builds an integer literal.
fn int(value: i64) -> Expr {
    Expr::new(ExprKind::IntLiteral(value), Span::dummy())
}

/// Builds a string literal.
fn string(value: &str) -> Expr {
    Expr::new(ExprKind::StringLiteral(value.to_string()), Span::dummy())
}

/// Builds a local variable read.
fn variable(name: &str) -> Expr {
    Expr::new(ExprKind::Variable(name.to_string()), Span::dummy())
}

/// Builds a call to a generated function.
fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::new(ExprKind::FunctionCall { name: Name::unqualified(name), args }, Span::dummy())
}

/// Builds a `switch` with one integer per case, followed by `return null`.
fn switch(subject: &str, cases: Vec<(i64, Vec<Stmt>)>) -> Vec<Stmt> {
    switch_groups(subject, cases.into_iter().map(|(id, body)| (vec![int(id)], body)).collect())
}

/// Builds a `switch` over grouped cases, followed by `return null` for an unknown id.
fn switch_groups(subject: &str, cases: Vec<(Vec<Expr>, Vec<Stmt>)>) -> Vec<Stmt> {
    let mut body = Vec::new();
    if !cases.is_empty() {
        body.push(Stmt::new(
            StmtKind::Switch { subject: variable(subject), cases, default: None },
            Span::dummy(),
        ));
    }
    body.push(return_stmt(Expr::new(ExprKind::Null, Span::dummy())));
    body
}
