//! Purpose:
//! Compile-time table of PHP `class_alias()` names, so an alias is one class under two names
//! instead of a synthesized subclass.
//!
//! Called from:
//! - `crate::autoload::alias` registers every constant `class_alias()` it lowers.
//! - `crate::name_resolver::names::resolved_class_name` rewrites a statically named alias to the
//!   original class, so every later pass sees ONE class.
//! - Codegen class-name lookups (`class_exists()` and friends) read the table for runtime names.
//!
//! Key details:
//! - Keys are `php_symbol_key` of the alias without a leading backslash; values keep the
//!   spelling the alias call named. The table is per thread and reset when a compile starts.
//! - `Alias::class` is NOT rewritten: php resolves `::class` at compile time to the spelling
//!   written in source, never to the aliased class.
//! - The first registration of an alias wins, like php (a second `class_alias()` to a taken
//!   name fails and leaves the first binding).
//! - An alias of an alias resolves through the whole chain.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::magic_constants::walker::Pass;
use crate::names::{php_symbol_key, Name, NameKind};
use crate::parser::ast::{Expr, ExprKind, MagicConstant, Program, TypeExpr};
use crate::span::Span;

thread_local! {
    /// Alias symbol key -> (alias spelling, original class spelling).
    static ALIASES: RefCell<HashMap<String, (String, String)>> = RefCell::new(HashMap::new());
}

/// Forgets every alias of a previous compile on this thread.
pub fn reset() {
    ALIASES.with(|aliases| aliases.borrow_mut().clear());
}

/// Registers `alias` as another name of `original`. Returns `false` when the name is taken.
pub fn register(original: &str, alias: &str) -> bool {
    let alias = alias.trim_start_matches('\\');
    let original = original.trim_start_matches('\\');
    let key = php_symbol_key(alias);
    if key == php_symbol_key(original) {
        return false;
    }
    ALIASES.with(|aliases| {
        let mut aliases = aliases.borrow_mut();
        if aliases.contains_key(&key) {
            return false;
        }
        aliases.insert(key, (alias.to_string(), original.to_string()));
        true
    })
}

/// The class `name` is an alias of, following alias chains; `None` for a name that is no alias.
pub fn resolve(name: &str) -> Option<String> {
    ALIASES.with(|aliases| {
        let aliases = aliases.borrow();
        if aliases.is_empty() {
            return None;
        }
        let mut current = name.trim_start_matches('\\').to_string();
        let mut found = false;
        // The bound stops a cycle two aliases of each other would otherwise spin on.
        for _ in 0..aliases.len() + 1 {
            match aliases.get(&php_symbol_key(&current)) {
                Some((_, original)) => {
                    current = original.clone();
                    found = true;
                }
                None => break,
            }
        }
        found.then_some(current)
    })
}

/// Every `(alias, original)` pair, sorted for a deterministic output.
pub fn all() -> Vec<(String, String)> {
    ALIASES.with(|aliases| {
        let mut pairs: Vec<(String, String)> = aliases.borrow().values().cloned().collect();
        pairs.sort();
        pairs
    })
}

/// Argument positions of a builtin function that name a class-like by string, so a
/// `class_alias()` name written there can be replaced by the original class.
pub fn function_class_arg_positions(function_name: &str) -> &'static [usize] {
    match function_name.trim_start_matches('\\').to_ascii_lowercase().as_str() {
        "class_exists" | "interface_exists" | "trait_exists" | "enum_exists" | "get_parent_class"
        | "method_exists" | "property_exists" | "class_implements" | "class_parents"
        | "class_uses" | "get_class_methods" | "get_class_vars" => &[0],
        "is_a" | "is_subclass_of" => &[0, 1],
        _ => &[],
    }
}

/// Class-name argument positions of the Reflection constructors that take a class by name.
pub fn reflection_class_arg_positions(class_name: &str) -> &'static [usize] {
    match class_name.trim_start_matches('\\').to_ascii_lowercase().as_str() {
        "reflectionclass" | "reflectionobject" | "reflectionenum" | "reflectionmethod"
        | "reflectionproperty" | "reflectionclassconstant" | "reflectionparameter" => &[0],
        _ => &[],
    }
}

/// Replaces a string-literal argument that is a `class_alias()` name by the original class
/// name: an alias is the same class as its original, so every lookup by that name must find it.
pub fn alias_class_name_literals(positions: &[usize], mut args: Vec<Expr>) -> Vec<Expr> {
    for &position in positions {
        let Some(arg) = args.get_mut(position) else {
            continue;
        };
        if let ExprKind::StringLiteral(value) = &arg.kind {
            if let Some(original) = crate::class_aliases::resolve(value) {
                arg.kind = ExprKind::StringLiteral(original);
            }
        }
    }
    args
}

/// Rewrites every remaining mention of an alias in a whole program to the original class.
///
/// The name resolver already does this for names resolved after the alias was registered; this
/// pass covers a mention resolved BEFORE it, such as an entry file naming an alias that a
/// Composer-autoloaded file declares. It is the same rewrite over the finished program, and
/// idempotent: an already rewritten name is no longer an alias.
pub fn rewrite_program(program: Program) -> Program {
    if ALIASES.with(|aliases| aliases.borrow().is_empty()) {
        return program;
    }
    let mut pass = Rewrite;
    crate::magic_constants::walker::walk_program(program, &mut pass)
}

/// The walker pass behind [`rewrite_program`].
struct Rewrite;

/// Maps a fully qualified or resolved class name through the alias table.
fn original_name(name: Name) -> Name {
    match resolve(&name.as_canonical()) {
        Some(original) => Name::from_parts(
            NameKind::FullyQualified,
            original.split('\\').map(str::to_string).collect(),
        ),
        None => name,
    }
}

/// Maps every class name inside a type expression through the alias table.
fn original_type(ty: TypeExpr) -> TypeExpr {
    match ty {
        TypeExpr::Named(name) => TypeExpr::Named(original_name(name)),
        TypeExpr::GenericClass { name, args } => TypeExpr::GenericClass {
            name: original_name(name),
            args: args.into_iter().map(original_type).collect(),
        },
        TypeExpr::Array(inner) => TypeExpr::Array(Box::new(original_type(*inner))),
        TypeExpr::Buffer(inner) => TypeExpr::Buffer(Box::new(original_type(*inner))),
        TypeExpr::Nullable(inner) => TypeExpr::Nullable(Box::new(original_type(*inner))),
        TypeExpr::AssocArray { key, value } => TypeExpr::AssocArray {
            key: Box::new(original_type(*key)),
            value: Box::new(original_type(*value)),
        },
        TypeExpr::Union(members) => TypeExpr::Union(members.into_iter().map(original_type).collect()),
        TypeExpr::Intersection(members) => {
            TypeExpr::Intersection(members.into_iter().map(original_type).collect())
        }
        TypeExpr::CallableSig { params, ret } => TypeExpr::CallableSig {
            params: params.into_iter().map(original_type).collect(),
            ret: Box::new(original_type(*ret)),
        },
        other => other,
    }
}

impl Pass for Rewrite {
    /// Leaves magic constants alone.
    fn transform_magic(&self, _span: Span, mc: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(mc)
    }

    /// Maps alias class names in every type position, inheritance clauses and catches included.
    fn transform_type(&self, ty: TypeExpr, _span: Span) -> TypeExpr {
        original_type(ty)
    }

    /// Maps an alias used by `new`, `::` and `instanceof`.
    fn rewrite_class_mention(&self, name: Name) -> Name {
        original_name(name)
    }

    /// Maps alias strings passed to the class-name builtins and Reflection constructors.
    fn transform_call_args(&self, callee: &str, args: Vec<Expr>) -> Vec<Expr> {
        let positions = match callee.strip_prefix("new ") {
            Some(class) => reflection_class_arg_positions(class),
            None => function_class_arg_positions(callee),
        };
        alias_class_name_literals(positions, args)
    }
}
