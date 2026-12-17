//! Purpose:
//! Decides which builtin classes a program can reach, so the rest are never registered.
//!
//! Called from:
//! - `crate::types::checker::driver`, which passes the answers to `inject_builtin_throwables`,
//!   `inject_builtin_spl_exceptions`, `inject_builtin_iterators` and `inject_builtin_user_filter`.
//!
//! Key details:
//! - Narrows REGISTRATION only; what gets emitted is already gated in `codegen::runtime_metadata`.
//! - Under-detecting is a compile error at the reference site.

use crate::names::php_symbol_key;
use crate::parser::ast::Stmt;
use crate::prelude_prune::usage::Usage;
use crate::fast_hash::FastSet as HashSet;

/// The throwables that must be registered no matter what the program says.
///
/// THIS LIST IS NOT A JUDGEMENT CALL. It mirrors the unconditional half of
/// `codegen::runtime_metadata::classes::seed_runtime_throwable_class_names`, which is the
/// authority on what a runtime helper can materialize with no EIR class reference to hang the id
/// off — `1/$x` raises `DivisionByZeroError` from a codegen guard, `json_encode` raises
/// `JsonException` through `JSON_THROW_ON_ERROR`, and neither names a class in the source.
///
/// `Exception` is here for a second reason as well: `JsonException extends Exception`, so the
/// catch-time walk up `_class_parent_ids` needs it present even for a program that only ever
/// catches the wide type.
///
/// `RuntimeException` IS NOT HERE, and used to be. Its only claim to being unconditional was
/// that `JsonException extends RuntimeException` — which was elephc's own invention, corrected
/// to match reference PHP. Its one producer, `_spl_runtime_exception_class_id`, is read solely by
/// `runtime/spl/doubly_linked_list.rs`, so it now arrives with the SPL surface like the rest of
/// that hierarchy.
///
/// `throwable_gate_matches_the_codegen_seed_list` pins this list against the codegen seeder.
pub(crate) const ALWAYS_REGISTERED_THROWABLES: &[&str] = &[
    "Throwable",
    "Error",
    "TypeError",
    "ArgumentCountError",
    "ValueError",
    "ArithmeticError",
    "DivisionByZeroError",
    "Exception",
    "JsonException",
];

/// Throwables `inject_builtin_throwables` registers only when the program names them.
///
/// `AssertionError` is the exception: `assert()` raises it through `_assertion_error_class_id`,
/// so `throwables_to_register` also registers it for a program that calls `assert` or spells the
/// name as a callable string. An unmatched `match` ends in `Terminator::Fatal` rather than
/// throwing `UnhandledMatchError` — a real gap against reference PHP, and closing it will give
/// the class the EIR reference that makes it survive this gate on its own.
const UNRAISED_THROWABLES: &[&str] = &[
    "AssertionError",
    "UnhandledMatchError",
    "ClosedGeneratorException",
    "CompileError",
    "ParseError",
    "RequestParseBodyException",
];

/// (class, parent) for the SPL exception hierarchy, in `builtin_spl_exceptions` order.
///
/// Duplicated deliberately rather than imported: this module needs the PARENT EDGES to close a
/// named exception over its ancestors, and `spl_exception_hierarchy_is_in_step` fails if the two
/// tables ever disagree.
const SPL_EXCEPTION_PARENTS: &[(&str, &str)] = &[
    ("LogicException", "Exception"),
    ("BadFunctionCallException", "LogicException"),
    ("BadMethodCallException", "BadFunctionCallException"),
    ("DomainException", "LogicException"),
    ("InvalidArgumentException", "LogicException"),
    ("LengthException", "LogicException"),
    ("OutOfRangeException", "LogicException"),
    ("RuntimeException", "Exception"),
    ("OutOfBoundsException", "RuntimeException"),
    ("OverflowException", "RuntimeException"),
    ("RangeException", "RuntimeException"),
    ("UnderflowException", "RuntimeException"),
    ("UnexpectedValueException", "RuntimeException"),
];

/// Whether the SPL surface being registered pulls in an SPL exception. It pulls in ALL of them.
///
/// WHY ALL, having first shipped a narrower version that was wrong. The obvious list is the five
/// in the SPL-gated half of `seed_runtime_throwable_class_names` — the ones SPL container helpers
/// throw BY ID, naming no class any scan can see. That list is about SEEDING, and seeding is only
/// for classes with no EIR reference. It says nothing about the second producer: the synthetic
/// PHP bodies of the SPL classes themselves, which `throw new BadMethodCallException(...)` like
/// any user code. Such a throw IS an EIR reference, so it never needs seeding — and needs the
/// class registered all the same.
///
/// The `spl-decorators` example found it, as `unsupported EIR backend feature: unknown class
/// BadMethodCallException`, in a program whose source never writes that name.
///
/// A derived list is possible — grepping the SPL surface finds `BadMethodCallException` and
/// `InvalidArgumentException` and nothing else — and it is rejected: it would be a hand-kept
/// table that only fails when somebody compiles the one example that exercises it. Registering
/// the whole hierarchy for SPL programs is exactly what happened before this gate existed, so it
/// costs them nothing, and the programs this gate is for name no SPL container at all.
fn spl_pulls_in_every_exception(spl_surface_registered: bool) -> bool {
    spl_surface_registered
}

/// Which builtin throwables to register, given what else the program was found to reach.
///
/// WHY THIS IS SAFE, and it is a narrower claim than it looks. This decides what the CHECKER
/// knows, not what codegen emits: `seed_runtime_throwable_class_names` already guards every one
/// of its inserts on `module.class_infos.contains_key`, so the emitted set was already gated and
/// does not move. What moves is `max_class_id` — the `_class_*` tables are dense arrays indexed
/// by class id, so a registered-but-unemitted throwable costs 184 bytes across 22 tables while
/// being unreachable by construction. For `<?php echo 1;` sixteen of them were doing exactly that.
///
/// THE FAILURE MODE IS A COMPILE ERROR. Miss a reference and the checker reports `Unknown type:
/// DomainException` where the program names it. The one case that would be worse — a runtime
/// helper materializing a class whose metadata was never emitted — cannot be reached from here,
/// because the always-set is exactly the set of classes such a helper can name, and a test pins
/// it against the codegen list.
///
/// FOUR THINGS REGISTER EVERYTHING, and each names its class somewhere no static walk can read.
/// A runtime-sourced or unparsable `eval` resolves names at runtime, and
/// `codegen::eval_constructor_helpers::BUILTIN_THROWABLE_CONSTRUCTOR_CLASSES` emits a
/// constructor bridge for all twenty-five for exactly that reason; a parsable literal fragment
/// is scanned as inline code instead and registers only the throwables its source names, unless
/// it carries a dynamic hazard of its own. `unserialize` reads its class name out of its DATA.
/// And `new $c` with a
/// computed name reaches every entry in
/// `codegen_support::dynamic_new::supported_dynamic_new_builtin_class_names`, which contains all
/// of these. It widens even when a literal assigned the variable earlier, because at the `new`
/// site the name is a variable and nothing connects it back to that assignment.
///
/// The fourth is an `include`/`require` WHOSE PATH IS NOT A LITERAL. It is the same case as
/// `eval` and was missing: the file is chosen at run time, its text is executed by the same
/// interpreter, and `throw new RuntimeException(...)` inside it names a class this walk never
/// sees. Missing it is the one failure this gate promises cannot happen — a runtime helper
/// materializing a class whose metadata was never emitted — because the eval bridge IS such a
/// helper and its `__rt_new_by_name` lookup answers null, which the interpreter can only report
/// as a fatal. Measured: `throw new RuntimeException("boom")` in a runtime-included file printed
/// `Fatal error: eval() runtime failed` where `php -n` 8.5.6 caught it.
///
/// The date/time gate next door has no equivalent case: no `Date*` class is in that dynamic-new
/// list, so `new $c` cannot conjure one.
pub(crate) fn throwables_to_register(
    program: &[Stmt],
    spl_surface_registered: bool,
    reflection_registered: bool,
) -> HashSet<String> {
    let usage = crate::prelude_prune::usage::collect_shared(program);
    let mut wanted: HashSet<String> = ALWAYS_REGISTERED_THROWABLES
        .iter()
        .map(|name| (*name).to_string())
        .collect();

    if usage.introspects
        || usage.constructs_dynamic_class
        || usage.includes_runtime_php
        || usage.references("unserialize")
    {
        wanted.extend(every_builtin_throwable().map(str::to_string));
        return wanted;
    }

    for name in UNRAISED_THROWABLES
        .iter()
        .chain(SPL_EXCEPTION_PARENTS.iter().map(|(name, _)| name))
        .chain(std::iter::once(&"ReflectionException"))
    {
        if program_names(&usage, name) {
            insert_with_ancestors(name, &mut wanted);
        }
    }
    // `__rt_assert` raises AssertionError by id, for a direct call and for a callable string
    // (`call_user_func('assert', ...)`); a name computed at run time finds it unregistered and
    // the runtime falls back to `Error`.
    if usage.references("assert") || usage.literals.contains(&php_symbol_key("assert")) {
        wanted.insert("AssertionError".to_string());
    }
    if spl_pulls_in_every_exception(spl_surface_registered) {
        for (name, _) in SPL_EXCEPTION_PARENTS {
            insert_with_ancestors(name, &mut wanted);
        }
    }
    if reflection_registered {
        wanted.insert("ReflectionException".to_string());
    }
    wanted
}

/// Every builtin throwable this module knows about, for the eval case.
fn every_builtin_throwable() -> impl Iterator<Item = &'static str> {
    ALWAYS_REGISTERED_THROWABLES
        .iter()
        .copied()
        .chain(UNRAISED_THROWABLES.iter().copied())
        .chain(SPL_EXCEPTION_PARENTS.iter().map(|(name, _)| *name))
        .chain(std::iter::once("ReflectionException"))
}

/// Whether the program names `class_name` anywhere a class name can appear.
fn program_names(usage: &Usage, class_name: &str) -> bool {
    let key = php_symbol_key(class_name);
    usage.classes.contains(&key) || usage.literals.contains(&key)
}

/// Returns whether `program` can reach the builtin `Generator` class.
///
/// A `yield` or `yield from` makes its enclosing function a generator and materializes a
/// `Generator` object that no source line names — that is the case worth detecting, and the only
/// other route is spelling the type (`function f(): Generator`, `$g instanceof Generator`), which
/// the name scan covers. `new Generator` is not a route: PHP forbids constructing one directly,
/// and `Generator` is absent from `dynamic_new::supported_dynamic_new_builtin_class_names`, so
/// `new $c` cannot conjure one either.
///
/// `usage.includes_runtime_php` covers the route the doc comment above used to miss: an
/// `include`/`require` whose path is not a literal hands the included file to the interpreter at
/// run time, and that file can contain a `yield` no static walk of THIS program ever sees.
/// `Kernel::doInitializeBundles()`'s `foreach ($this->registerBundles() as $bundle)` is exactly
/// this shape in Symfony -- `registerBundles()` is a generator method that lives in a file
/// reached only through the autoloader's dynamic include, so `uses_yield` and the name scan both
/// come back empty for the compiled entry point even though the program can and does build a
/// `Generator` at run time. Without this, `new_object("Generator")` returned null (no class
/// registered), which `eval_generator_new` turned into a bare `RuntimeFatal` with no message, and
/// the enclosing `Call`/`MethodCall` picked up the generic "unsupported X expression" label.
///
/// A declared `Generator` return type does NOT make a function a generator — the `yield` token
/// is the whole rule, and a function that merely forwards someone else's generator declares that
/// type while holding none (issue #1086). It is still covered here, because declaring the type
/// spells the class and the name scan sees it.
///
/// When absent, `_generator_class_id` is emitted as `u64::MAX`, a value no object header carries,
/// so the runtime comparisons simply never match.
pub(crate) fn program_may_reference_generator(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect_shared(program);
    usage.introspects
        || usage.uses_yield
        || usage.includes_runtime_php
        || program_names(&usage, "Generator")
}

/// Returns whether `program` can reach the builtin `Fiber` and `FiberError` classes.
///
/// Both are in `dynamic_new::supported_dynamic_new_builtin_class_names`, so a `new $c` with a
/// computed name has to widen here exactly as it does for the throwables.
///
/// `FiberError` follows `Fiber` rather than being asked about separately: the fiber runtime
/// raises it, and `codegen_support::emitted_classes` already seeds it on the same condition.
pub(crate) fn program_may_reference_fiber(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect_shared(program);
    usage.introspects
        || usage.constructs_dynamic_class
        || program_names(&usage, "Fiber")
        || program_names(&usage, "FiberError")
}

/// Returns whether `program` can reach the builtin `php_user_filter` class.
///
/// PHP's only way to write a stream filter is a class that `extends php_user_filter`, which
/// spells the name. `stream_filter_register` is consulted as well because it is what makes such a
/// class reachable, and a program that calls it without extending the base is already broken in a
/// way this gate should not be the first to report.
pub(crate) fn program_may_reference_user_filter(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect_shared(program);
    usage.introspects
        || program_names(&usage, "php_user_filter")
        || usage.references("stream_filter_register")
}

/// Returns whether `program` can register a userspace stream filter at all.
///
/// Only `stream_filter_register()` turns a class into a filter; extending `php_user_filter`, or
/// naming it in a string (Symfony's `TentativeTypes` table does), does not. Without a registrar a
/// method named `filter`, `onCreate` or `onClose` is an ordinary method, so it must not keep the
/// filter contract's raw-argument ABI.
pub(crate) fn program_may_register_user_filter(program: &[Stmt]) -> bool {
    crate::prelude_prune::usage::collect_shared(program).references("stream_filter_register")
}

/// The classes `stream_filter_register()` names literally (`'Up'`, `Up::class`), case-folded, or
/// `None` when one call names its class at run time, so any class could be the filter.
///
/// php instantiates whatever class the call names and calls its `filter()`; a class need not extend
/// `php_user_filter`. Knowing the names keeps every OTHER method named `filter` an ordinary method:
/// phpoption's `Some::filter($callable)` kept the filter contract's raw `int` seed in Laravel's
/// world, which registers a filter, and `$callable($this->value)` was refused.
pub(crate) fn user_filter_registered_classes(program: &[Stmt]) -> Option<HashSet<String>> {
    use crate::parser::ast::visit::{walk_nodes, Node};
    use crate::parser::ast::{ExprKind, StaticReceiver};
    let mut names = HashSet::default();
    let mut dynamic = false;
    walk_nodes(program, &mut |node| {
        let Node::Expr(expr) = node else {
            return;
        };
        let ExprKind::FunctionCall { name, args } = &expr.kind else {
            return;
        };
        if !name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("stream_filter_register") {
            return;
        }
        let class = args.get(1).map(|arg| match &arg.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => arg,
        });
        match class.map(|arg| &arg.kind) {
            Some(ExprKind::StringLiteral(class)) => {
                names.insert(php_symbol_key(class.trim_start_matches('\\')));
            }
            Some(ExprKind::ClassConstant { receiver: StaticReceiver::Named(class) }) => {
                names.insert(php_symbol_key(class.as_str().trim_start_matches('\\')));
            }
            _ => dynamic = true,
        }
    });
    (!dynamic).then_some(names)
}

/// Adds `name` and every ancestor of it, so `catch (BadMethodCallException $e)` does not leave
/// `BadFunctionCallException` and `LogicException` missing from the chain the checker flattens.
fn insert_with_ancestors(name: &str, wanted: &mut HashSet<String>) {
    let mut current = Some(name);
    while let Some(class_name) = current {
        wanted.insert(class_name.to_string());
        current = SPL_EXCEPTION_PARENTS
            .iter()
            .find(|(child, _)| *child == class_name)
            .map(|(_, parent)| *parent)
            .or_else(|| match class_name {
                "ParseError" => Some("CompileError"),
                "CompileError" => Some("Error"),
                "ClosedGeneratorException" | "RequestParseBodyException" => Some("Exception"),
                _ => None,
            });
    }
}

/// Returns whether `program` stores a value that is not an `int` in a Throwable's `$code`.
///
/// php's `Exception::$code` is untyped: a subclass may assign any value to it and `getCode()`
/// returns that value (Symfony's `InvalidParameterTypeException` assigns a string). elephc's
/// compact Throwable payload keeps the code as one raw integer word, which is right and cheap
/// for every program that only ever stores integers, so the slot (and `getCode()`) is widened to
/// `mixed` only for a program this answers true for.
///
/// The scan is syntactic and conservative the other way round from the gates above: a write is
/// `$this->code = <value>` inside a method of a class whose parent chain reaches a builtin
/// Throwable, and it only counts when the value is not obviously an integer (an integer literal,
/// an `(int)` cast, or a parameter declared `int`). A write the scan cannot see (through a
/// reference, a dynamic property name or a bound closure) keeps the integer-only behaviour.
pub(crate) fn program_stores_non_int_throwable_code(program: &[Stmt]) -> bool {
    use crate::parser::ast::visit::{walk_nodes, walk_stmts};
    use crate::parser::ast::{CastType, ExprKind, StmtKind, TypeExpr};
    let mut parents: crate::fast_hash::FastMap<String, String> = crate::fast_hash::FastMap::default();
    walk_stmts(program, &mut |stmt| {
        if let StmtKind::ClassDecl { name, extends: Some(parent), .. } = &stmt.kind {
            parents.insert(
                php_symbol_key(name.trim_start_matches('\\')),
                php_symbol_key(parent.as_str().trim_start_matches('\\')),
            );
        }
    });
    let is_throwable_class = |name: &str| {
        let mut current = php_symbol_key(name.trim_start_matches('\\'));
        // The chain is finite by construction; the bound only guards a cyclic declaration.
        for _ in 0..64 {
            if is_builtin_throwable_class_name(&current) {
                return true;
            }
            match parents.get(&current) {
                Some(parent) => current = parent.clone(),
                None => return false,
            }
        }
        false
    };
    let mut stores = false;
    walk_stmts(program, &mut |stmt| {
        let StmtKind::ClassDecl { name, methods, properties, .. } = &stmt.kind else {
            return;
        };
        if stores || !is_throwable_class(name) {
            return;
        }
        // `protected $code = "E_B";` (or no default: null) redeclares the untyped slot with a value
        // the raw integer word cannot hold.
        if properties.iter().any(|property| {
            property.name == "code"
                && !matches!(property.default.as_ref().map(|default| &default.kind), Some(ExprKind::IntLiteral(_)))
        }) {
            stores = true;
            return;
        }
        for method in methods {
            let int_params: Vec<&str> = method
                .params
                .iter()
                .filter(|(_, ty, _, by_ref)| !by_ref && matches!(ty, Some(TypeExpr::Int)))
                .map(|(param, ..)| param.as_str())
                .collect();
            walk_nodes(&method.body, &mut |node| {
                let crate::parser::ast::visit::Node::Stmt(inner) = node else {
                    return;
                };
                let StmtKind::PropertyAssign { object, property, value } = &inner.kind else {
                    return;
                };
                if property != "code" || !matches!(object.kind, ExprKind::This) {
                    return;
                }
                let obviously_int = match &value.kind {
                    ExprKind::IntLiteral(_) => true,
                    ExprKind::Cast { target: CastType::Int, .. } => true,
                    ExprKind::Variable(variable) => int_params.contains(&variable.as_str()),
                    _ => false,
                };
                if !obviously_int {
                    stores = true;
                }
            });
        }
    });
    stores
}

/// Returns whether `program` can store something that is not a string in a Throwable's
/// `$message`, or take a reference to it.
///
/// php's `Exception::$message` is untyped (`protected $message = ""`): any value may be stored in
/// it, directly or through a reference, and only `getMessage()` is nominally string-typed.
/// elephc's compact Throwable payload keeps the message as a raw string (pointer and length), which
/// is exact and cheap for every program that only stores strings, so the slot (and `getMessage()`)
/// is widened to a boxed `mixed` only for a program this answers true for, exactly as `$code` is
/// (`program_stores_non_int_throwable_code`).
///
/// The scan is syntactic, inside the methods of a class whose parent chain reaches a builtin
/// Throwable. It answers true for:
/// - a redeclaration `protected $message` whose default is not a string literal;
/// - `$this->message = <value>` where the value is not obviously a string (a string literal, a
///   concatenation, a `(string)` cast, or a parameter declared `string`);
/// - `&$this->message` in an array literal and a `PropertyRefAssign` naming `message`;
/// - `$this->message` passed as an argument of a call or a `new` while the program declares at
///   least one by-reference parameter somewhere, since the callee may bind it by reference.
///
/// A write the scan cannot see (a dynamic property name, a bound closure, eval'd code) keeps the
/// string-only behaviour.
pub(crate) fn program_stores_non_string_throwable_message(program: &[Stmt]) -> bool {
    use crate::parser::ast::visit::{walk_nodes, walk_stmts, Node};
    use crate::parser::ast::{BinOp, CastType, ExprKind, StmtKind, TypeExpr};
    let mut parents: crate::fast_hash::FastMap<String, String> = crate::fast_hash::FastMap::default();
    let mut any_by_ref_parameter = false;
    walk_nodes(program, &mut |node| match node {
        Node::Stmt(stmt) => match &stmt.kind {
            StmtKind::ClassDecl { name, extends, methods, .. } => {
                if let Some(parent) = extends {
                    parents.insert(
                        php_symbol_key(name.trim_start_matches('\\')),
                        php_symbol_key(parent.as_str().trim_start_matches('\\')),
                    );
                }
                if methods.iter().any(|method| method.params.iter().any(|(_, _, _, by_ref)| *by_ref)) {
                    any_by_ref_parameter = true;
                }
            }
            StmtKind::FunctionDecl { params, .. } => {
                if params.iter().any(|(_, _, _, by_ref)| *by_ref) {
                    any_by_ref_parameter = true;
                }
            }
            _ => {}
        },
        Node::Expr(expr) => {
            if let ExprKind::Closure { params, .. } = &expr.kind {
                if params.iter().any(|(_, _, _, by_ref)| *by_ref) {
                    any_by_ref_parameter = true;
                }
            }
        }
    });
    let is_throwable_class = |name: &str| {
        let mut current = php_symbol_key(name.trim_start_matches('\\'));
        for _ in 0..64 {
            if is_builtin_throwable_class_name(&current) {
                return true;
            }
            match parents.get(&current) {
                Some(parent) => current = parent.clone(),
                None => return false,
            }
        }
        false
    };
    let is_message_of_this = |expr: &crate::parser::ast::Expr| {
        matches!(
            &expr.kind,
            ExprKind::PropertyAccess { object, property }
                if property == "message" && matches!(object.kind, ExprKind::This)
        )
    };
    let obviously_string = |value: &crate::parser::ast::Expr, string_params: &[&str]| match &value.kind {
        ExprKind::StringLiteral(_) => true,
        ExprKind::Cast { target: CastType::String, .. } => true,
        ExprKind::BinaryOp { op: BinOp::Concat, .. } => true,
        ExprKind::Variable(variable) => string_params.contains(&variable.as_str()),
        _ => false,
    };
    let mut stores = false;
    walk_stmts(program, &mut |stmt| {
        let StmtKind::ClassDecl { name, methods, properties, .. } = &stmt.kind else {
            return;
        };
        if stores || !is_throwable_class(name) {
            return;
        }
        if properties.iter().any(|property| {
            property.name == "message"
                && !matches!(property.default.as_ref().map(|default| &default.kind), Some(ExprKind::StringLiteral(_)))
        }) {
            stores = true;
            return;
        }
        for method in methods {
            let string_params: Vec<&str> = method
                .params
                .iter()
                .filter(|(_, ty, _, by_ref)| !by_ref && matches!(ty, Some(TypeExpr::Str)))
                .map(|(param, ..)| param.as_str())
                .collect();
            walk_nodes(&method.body, &mut |node| match node {
                Node::Stmt(inner) => match &inner.kind {
                    StmtKind::PropertyAssign { object, property, value }
                        if property == "message" && matches!(object.kind, ExprKind::This) =>
                    {
                        if !obviously_string(value, &string_params) {
                            stores = true;
                        }
                    }
                    StmtKind::PropertyRefAssign { object, property, source }
                        if (property == "message" && matches!(object.kind, ExprKind::This))
                            || is_message_of_this(source) =>
                    {
                        stores = true;
                    }
                    _ => {}
                },
                Node::Expr(expr) => match &expr.kind {
                    ExprKind::ArrayReference(inner) if is_message_of_this(inner) => stores = true,
                    ExprKind::NewObject { args, .. }
                    | ExprKind::FunctionCall { args, .. }
                    | ExprKind::MethodCall { args, .. }
                    | ExprKind::StaticMethodCall { args, .. }
                    | ExprKind::ExprCall { args, .. }
                    | ExprKind::ClosureCall { args, .. }
                        if any_by_ref_parameter && args.iter().any(|arg| is_message_of_this(arg)) =>
                    {
                        stores = true;
                    }
                    _ => {}
                },
            });
        }
    });
    stores
}

/// Returns whether a case-folded class name is one of the builtin Throwable classes.
fn is_builtin_throwable_class_name(key: &str) -> bool {
    matches!(
        key,
        "exception"
            | "error"
            | "typeerror"
            | "argumentcounterror"
            | "valueerror"
            | "arithmeticerror"
            | "divisionbyzeroerror"
            | "assertionerror"
            | "unhandledmatcherror"
            | "compileerror"
            | "parseerror"
            | "jsonexception"
            | "reflectionexception"
            | "closedgeneratorexception"
            | "fibererror"
    ) || SPL_EXCEPTION_PARENTS
        .iter()
        .any(|(name, _)| php_symbol_key(name) == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses one focused class-registration fixture without running later compiler passes.
    fn parse(source: &str) -> Vec<Stmt> {
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        crate::parser::parse(&tokens).expect("parse")
    }

    /// Computes required throwable names without enabling optional SPL or reflection surfaces.
    fn registered(source: &str) -> HashSet<String> {
        throwables_to_register(&parse(source), false, false)
    }

    /// A Throwable whose `$message` can hold a non-string, or be bound by reference, widens the
    /// slot; a program that only ever stores strings keeps the raw one.
    #[test]
    fn a_non_string_message_store_widens_the_message_slot() {
        let widens = |source: &str| program_stores_non_string_throwable_message(&parse(source));
        assert!(widens("<?php class E extends Exception { function __construct($v) { $this->message = $v; } }"));
        assert!(widens("<?php class E extends Exception { function __construct() { $this->message = 5; } }"));
        assert!(widens("<?php class E extends Exception { protected $message; }"));
        assert!(widens("<?php class E extends Exception { protected $message = 3; }"));
        assert!(widens(
            "<?php class E extends Exception { function __construct() { $h = new class($this->message) { function __construct(&$m) {} }; } }"
        ));
        assert!(!widens("<?php class E extends Exception { function __construct() { $this->message = 'a' . 'b'; } }"));
        assert!(!widens("<?php class E extends Exception { function __construct(string $m) { $this->message = $m; } }"));
        assert!(!widens("<?php class E extends Exception { protected $message = 'dflt'; }"));
        assert!(!widens("<?php class P { public $message; function f() { $this->message = 5; } }"));
        assert!(!widens("<?php echo 1;"));
    }

    /// The case the gate exists for. Nine survive; the other sixteen were being registered for a
    /// program that cannot reach any of them.
    #[test]
    fn a_trivial_program_registers_only_what_a_helper_can_raise() {
        let wanted = registered("<?php echo 1;");
        assert_eq!(wanted.len(), ALWAYS_REGISTERED_THROWABLES.len());
        for name in ALWAYS_REGISTERED_THROWABLES {
            assert!(wanted.contains(*name), "{name} must always be registered");
        }
        for name in [
            "DomainException",
            "AssertionError",
            "ReflectionException",
            "RuntimeException",
        ] {
            assert!(!wanted.contains(name), "{name} should have been gated out");
        }
    }

    /// `assert()` raises AssertionError with no class name in the source, directly or through a
    /// callable string.
    #[test]
    fn calling_assert_registers_assertion_error() {
        assert!(registered("<?php assert($x > 1);").contains("AssertionError"));
        assert!(registered("<?php call_user_func('assert', false);").contains("AssertionError"));
    }

    /// An include whose path is decided at run time reaches every builtin throwable, because the
    /// interpreter runs the chosen file's text and `throw new RuntimeException(...)` inside it is
    /// a name no walk over THIS program can see. A literal path is a file the compiler resolves
    /// and inlines, so it stays narrow.
    #[test]
    fn a_runtime_include_registers_every_builtin_throwable() {
        let wanted = registered("<?php $path = $argv[1]; include $path;");
        for name in every_builtin_throwable() {
            assert!(wanted.contains(name), "{name} is reachable through the include");
        }
        assert!(registered("<?php $x = require $argv[1];").contains("ReflectionException"));

        let literal = registered("<?php include 'lib.php';");
        assert_eq!(literal.len(), ALWAYS_REGISTERED_THROWABLES.len());
        assert!(!literal.contains("RuntimeException"), "a literal path is resolved and inlined");
    }

    /// Naming `RuntimeException` alone must register it without dragging in the SPL surface.
    /// It sits in the SPL hierarchy table but is a perfectly ordinary class to catch.
    #[test]
    fn naming_runtime_exception_registers_it_alone() {
        let wanted = registered("<?php try { f(); } catch (RuntimeException $e) { echo 1; }");
        assert!(wanted.contains("RuntimeException"));
        assert!(wanted.contains("Exception"), "its parent");
        assert!(!wanted.contains("OutOfBoundsException"), "unrelated child");
    }

    /// Naming one SPL exception must bring its whole ancestor chain, because the checker flattens
    /// inheritance and the catch-time walk climbs `_class_parent_ids` from the THROWN class.
    #[test]
    fn naming_an_exception_registers_its_ancestors() {
        let wanted = registered("<?php try { f(); } catch (BadMethodCallException $e) { echo 1; }");
        for name in [
            "BadMethodCallException",
            "BadFunctionCallException",
            "LogicException",
            "Exception",
        ] {
            assert!(wanted.contains(name), "{name} missing from the chain");
        }
        assert!(!wanted.contains("DomainException"), "unrelated sibling");
    }

    /// A `throw new` names the class as surely as a `catch` does, and so does a string that only
    /// ever reaches it through `new $c`.
    #[test]
    fn every_naming_position_counts() {
        assert!(registered("<?php throw new DomainException('x');").contains("DomainException"));
        assert!(registered("<?php function f(): OverflowException {}").contains("OverflowException"));
        assert!(registered("<?php try { f(); } catch (RangeException $e) { echo 1; }")
            .contains("RangeException"));
        assert!(registered("<?php $x = new \\LengthException('x');").contains("LengthException"));
        assert!(registered("<?php $x = new unexpectedvalueexception('x');")
            .contains("UnexpectedValueException"));
    }

    /// The SPL surface pulls in the whole exception hierarchy — helpers throw five of them by id,
    /// and the synthetic SPL class bodies `throw new` others by name. `spl-decorators` failed to
    /// compile with `unknown class BadMethodCallException` when this registered only the five.
    #[test]
    fn the_spl_surface_registers_every_spl_exception() {
        let wanted = throwables_to_register(&parse("<?php echo 1;"), true, false);
        for (name, _) in SPL_EXCEPTION_PARENTS {
            assert!(wanted.contains(*name), "{name} belongs to the SPL surface");
        }
        assert!(
            wanted.contains("BadMethodCallException"),
            "thrown by a synthetic SPL body, which is an EIR reference and never seeded"
        );
        assert!(!wanted.contains("AssertionError"), "unrelated to SPL");
    }

    /// Reflection helpers raise ReflectionException without the program naming it.
    #[test]
    fn the_reflection_surface_registers_its_exception() {
        let wanted = throwables_to_register(&parse("<?php echo 1;"), false, true);
        assert!(wanted.contains("ReflectionException"));
    }

    /// The cases where the class name is somewhere no static walk can read it: resolved at
    /// runtime by an eval whose source is itself only known at runtime, by a computed call or
    /// `new $c` inside a literal eval, carried in unserialize's payload, or computed into a
    /// `new $c`.
    ///
    /// The last is the one that nearly slipped through. Every builtin throwable is in
    /// `supported_dynamic_new_builtin_class_names`, so `new $c` can construct any of them, and
    /// the emission side already handles that by seeding the whole list — guarded on the class
    /// being REGISTERED. Gating registration without this would have made `new $c` quietly
    /// unable to build them.
    #[test]
    fn a_name_no_walk_can_read_registers_everything() {
        for source in [
            "<?php eval($argv[1]);",
            "<?php eval('$c = $argv[1]; throw new $c(\"x\");');",
            "<?php eval('include $argv[1];');",
            "<?php $e = unserialize($payload);",
            "<?php $c = $argv[1]; throw new $c('x');",
        ] {
            let wanted = registered(source);
            for name in every_builtin_throwable() {
                assert!(wanted.contains(name), "{name} missing for: {source}");
            }
        }
    }

    /// A literal eval is read like inline code: the throwable its source names is registered
    /// with its ancestors, and the rest of the family stays out.
    #[test]
    fn a_literal_eval_registers_only_the_throwables_its_source_names() {
        let wanted = registered("<?php eval('throw new DomainException(\"x\");');");
        assert!(wanted.contains("DomainException"));
        assert!(wanted.contains("LogicException"));
        assert!(!wanted.contains("RangeException"));
        assert!(!wanted.contains("ReflectionException"));
    }

    /// `new $c` widens even when a literal assigned `$c` earlier, and that is not laziness: at
    /// the `new` site the name expression is a VARIABLE, and nothing in this walk connects it back
    /// to the assignment. A first draft of the test above asserted the narrow behaviour and would
    /// have documented something the code does not do.
    #[test]
    fn a_dynamic_new_widens_even_with_a_literal_in_scope() {
        let wanted = registered("<?php $c = 'RangeException'; throw new $c('x');");
        assert!(wanted.contains("RangeException"));
        assert!(wanted.contains("DomainException"), "the whole family, by design");
    }

    /// The always-set must cover every class the codegen seeder can insert unconditionally.
    /// If it did not, a helper would stamp an object with a class whose metadata was never
    /// emitted, and the catch-time walk would meet the `-2` sentinel and abort — the one failure
    /// this gate could cause that is not a compile error.
    #[test]
    fn throwable_gate_matches_the_codegen_seed_list() {
        for name in [
            "Throwable",
            "Error",
            "TypeError",
            "ArgumentCountError",
            "ValueError",
            "ArithmeticError",
            "DivisionByZeroError",
            "JsonException",
            "Exception",
        ] {
            assert!(
                ALWAYS_REGISTERED_THROWABLES.contains(&name),
                "{name} is seeded unconditionally by codegen and must always be registered"
            );
        }
    }

    /// A `yield` is the case worth detecting: it materializes a Generator no source line names.
    #[test]
    fn a_yield_registers_generator() {
        for source in [
            "<?php function g() { yield 1; } foreach (g() as $v) { echo $v; }",
            "<?php function g() { yield from [1, 2]; } foreach (g() as $v) { echo $v; }",
            "<?php $f = function () { yield 1; };",
            "<?php class C { public function m() { yield 1; } }",
        ] {
            assert!(
                program_may_reference_generator(&parse(source)),
                "should register: {source}"
            );
        }
    }

    /// Spelling the type also registers `Generator`. A declared return type alone does not
    /// make the function a generator; its body needs a `yield` token.
    #[test]
    fn naming_generator_registers_it() {
        assert!(program_may_reference_generator(&parse(
            "<?php function f(): Generator { return g(); }"
        )));
        assert!(program_may_reference_generator(&parse(
            "<?php if ($x instanceof Generator) { echo 1; }"
        )));
        assert!(program_may_reference_generator(&parse(
            "<?php eval('function g() { yield 1; }');"
        )));
    }

    /// The case the gate exists for: no yield anywhere, no mention of the class.
    #[test]
    fn a_program_without_yield_does_not_register_generator() {
        assert!(!program_may_reference_generator(&parse("<?php echo 1;")));
        assert!(!program_may_reference_generator(&parse(
            "<?php function f(array $a): int { return count($a); } echo f([1]);"
        )));
    }

    /// An include whose path is decided at run time can execute a file whose `yield` no static
    /// walk of THIS program ever sees -- `Kernel::doInitializeBundles()`'s
    /// `foreach ($this->registerBundles() as $bundle)` over a generator method reached only
    /// through the autoloader's dynamic include is exactly this shape. A literal path is a file
    /// the compiler resolves and inlines, so it stays narrow, mirroring
    /// `a_runtime_include_registers_every_builtin_throwable`.
    #[test]
    fn a_runtime_include_registers_generator() {
        assert!(program_may_reference_generator(&parse(
            "<?php $path = $argv[1]; include $path;"
        )));
        assert!(program_may_reference_generator(&parse(
            "<?php function load($p) { require $p; } load($argv[1]);"
        )));
        assert!(!program_may_reference_generator(&parse("<?php include 'lib.php';")));
    }

    /// Fiber and FiberError are both in the dynamic-new list, so `new $c` widens here too.
    #[test]
    fn fiber_registers_on_a_name_or_a_dynamic_new() {
        for source in [
            "<?php $f = new Fiber(function () { Fiber::suspend(1); });",
            "<?php function h(Fiber $f) {}",
            "<?php try { f(); } catch (FiberError $e) { echo 1; }",
            "<?php $c = $argv[1]; $o = new $c();",
            "<?php eval('$f = new Fiber(fn () => 1);');",
        ] {
            assert!(
                program_may_reference_fiber(&parse(source)),
                "should register: {source}"
            );
        }
        assert!(!program_may_reference_fiber(&parse("<?php echo 1;")));
    }

    /// A stream filter is written as a class extending php_user_filter, which spells the name.
    #[test]
    fn a_user_filter_registers_on_the_base_class_or_the_registrar() {
        assert!(program_may_reference_user_filter(&parse(
            "<?php class Up extends php_user_filter { public function filter($in, $out, &$c, $end) { return PSFS_PASS_ON; } }"
        )));
        assert!(program_may_reference_user_filter(&parse(
            "<?php stream_filter_register('up', 'Up');"
        )));
        assert!(!program_may_reference_user_filter(&parse("<?php echo 1;")));
        assert!(!program_may_reference_user_filter(&parse(
            "<?php $h = fopen('php://memory', 'r+'); fwrite($h, 'x');"
        )));
    }

    /// Only the registrar makes a filter; the base class's name alone, in a string or an
    /// `extends`, does not.
    #[test]
    fn only_the_registrar_can_register_a_user_filter() {
        assert!(program_may_register_user_filter(&parse(
            "<?php stream_filter_register('up', 'Up');"
        )));
        assert!(!program_may_register_user_filter(&parse(
            "<?php $types = ['php_user_filter' => ['filter' => 'int']];"
        )));
        assert!(!program_may_register_user_filter(&parse(
            "<?php class Up extends php_user_filter {}"
        )));
    }

    /// Only a Throwable subclass that stores a value the integer word cannot hold in `$code`
    /// widens the slot: a string, an untyped parameter, a redeclared non-integer default, through
    /// a chain of user classes. Integer writes, integer parameters and unrelated `->code` writes
    /// leave the cheap raw word.
    #[test]
    fn only_non_integer_throwable_code_stores_widen_the_slot() {
        assert!(program_stores_non_int_throwable_code(&parse(
            "<?php class A extends InvalidArgumentException { function __construct(string $t) { $this->code = $t; } }"
        )));
        assert!(program_stores_non_int_throwable_code(&parse(
            "<?php class A extends Exception {} class B extends A { function f($v) { $this->code = $v; } }"
        )));
        assert!(program_stores_non_int_throwable_code(&parse(
            "<?php class A extends Exception { protected $code = 'E'; }"
        )));
        assert!(!program_stores_non_int_throwable_code(&parse(
            "<?php class A extends Exception { protected $code = 404; function __construct(int $c) { $this->code = $c; $this->code = 5; $this->code = (int) 'x'; } }"
        )));
        assert!(!program_stores_non_int_throwable_code(&parse(
            "<?php class Response { function f($v) { $this->code = $v; } } class P { public $code; function f($v) { $this->code = $v; } }"
        )));
        assert!(!program_stores_non_int_throwable_code(&parse("<?php echo 1;")));
    }

    /// The parent edges here and the injection table in `builtin_spl_exceptions` are two copies
    /// of one hierarchy. Closing a named exception over the wrong parents would leave the checker
    /// flattening an incomplete chain.
    #[test]
    fn spl_exception_hierarchy_is_in_step() {
        assert_eq!(
            SPL_EXCEPTION_PARENTS,
            crate::types::checker::builtin_spl_exceptions::hierarchy_for_gate(),
            "the two copies of the SPL exception hierarchy disagree"
        );
    }
}
