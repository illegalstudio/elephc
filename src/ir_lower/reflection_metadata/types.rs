//! Purpose:
//! Renders declared types the way php-src's `zend_type_to_string()` spells them.
//!
//! Called from:
//! - `crate::ir_lower::reflection_metadata` member and callable records.
//!
//! Key details:
//! - Class members keep source order; builtin members follow the engine's fixed mask order.
//! - `iterable` keeps its own word: the prelude turns it into `Traversable|array` in dumps and
//!   reports it as one named type elsewhere, as php-src's fallback bit does.

use crate::names::Name;
use crate::parser::ast::TypeExpr;
use crate::types::PhpType;

/// Builtin type words in the order `zend_type_to_string()` appends them.
const MASK_ORDER: &[&str] = &[
    "static", "iterable", "callable", "object", "array", "string", "int", "float", "bool", "false",
    "true", "void", "never", "null",
];

/// Returns the canonical text of a declared type.
pub(super) fn type_text(ty: &TypeExpr) -> String {
    let mut classes = Vec::new();
    let mut words = Vec::new();
    collect(ty, &mut classes, &mut words);
    if words.contains(&"mixed") {
        return "mixed".to_string();
    }
    if words.contains(&"false") && words.contains(&"true") {
        words.push("bool");
    }
    if words.contains(&"bool") {
        words.retain(|word| !matches!(*word, "false" | "true"));
    }
    let nullable = words.contains(&"null");
    let mut parts = classes;
    parts.extend(
        MASK_ORDER
            .iter()
            .filter(|word| **word != "null" && words.contains(word))
            .map(|word| word.to_string()),
    );
    if nullable {
        if parts.len() == 1 && !parts[0].contains('&') {
            return format!("?{}", parts[0]);
        }
        if parts.len() == 1 && parts[0].contains('&') && !parts[0].starts_with('(') {
            parts[0] = format!("({})", parts[0]);
        }
        parts.push("null".to_string());
    }
    parts.join("|")
}

/// The classes `self` and `parent` name where a type is written, once the engine knows them.
///
/// It resolves both while compiling a class, but keeps the words in traits and closures.
#[derive(Clone, Copy)]
pub(super) struct Relative<'a> {
    pub(super) class: &'a str,
    pub(super) parent: Option<&'a str>,
}

/// Returns the canonical text of a type written where `relative` applies.
pub(super) fn type_text_in(ty: &TypeExpr, relative: Option<Relative<'_>>) -> String {
    match relative {
        Some(relative) => type_text(&resolve_relative(ty, relative)),
        None => type_text(ty),
    }
}

/// Replaces `self` and `parent` inside a type.
fn resolve_relative(ty: &TypeExpr, relative: Relative<'_>) -> TypeExpr {
    let all = |members: &[TypeExpr]| members.iter().map(|member| resolve_relative(member, relative)).collect();
    match ty {
        TypeExpr::Named(name) => match name.as_canonical().to_ascii_lowercase().as_str() {
            // The engine only names an anonymous class when it runs its declaration.
            "self" if !relative.class.contains("@anonymous") => TypeExpr::Named(Name::unqualified(relative.class)),
            "parent" => TypeExpr::Named(Name::unqualified(relative.parent.unwrap_or("parent"))),
            _ => ty.clone(),
        },
        TypeExpr::Nullable(inner) => TypeExpr::Nullable(Box::new(resolve_relative(inner, relative))),
        TypeExpr::Union(members) => TypeExpr::Union(all(members)),
        TypeExpr::Intersection(members) => TypeExpr::Intersection(all(members)),
        _ => ty.clone(),
    }
}

/// Spells a checker storage type as the closest declared type, for classes without source.
pub(super) fn from_php_type(ty: &PhpType) -> TypeExpr {
    let named = |name: &str| TypeExpr::Named(Name::unqualified(name));
    match ty {
        PhpType::Int => TypeExpr::Int,
        PhpType::Float => TypeExpr::Float,
        PhpType::Str => TypeExpr::Str,
        PhpType::Bool => TypeExpr::Bool,
        PhpType::Void => named("null"),
        PhpType::Array(_) | PhpType::AssocArray { .. } => named("array"),
        PhpType::Object(name) if name.is_empty() => named("object"),
        PhpType::Object(name) => named(name),
        PhpType::Union(members) => TypeExpr::Union(members.iter().map(from_php_type).collect()),
        _ => named("mixed"),
    }
}

/// Splits one type into class members and builtin words.
fn collect(ty: &TypeExpr, classes: &mut Vec<String>, words: &mut Vec<&'static str>) {
    match ty {
        TypeExpr::Int => words.push("int"),
        TypeExpr::Float => words.push("float"),
        TypeExpr::Bool => words.push("bool"),
        TypeExpr::False => words.push("false"),
        TypeExpr::True => words.push("true"),
        TypeExpr::Str => words.push("string"),
        TypeExpr::Void => words.push("void"),
        TypeExpr::Never => words.push("never"),
        TypeExpr::Iterable => words.push("iterable"),
        TypeExpr::Array(_) | TypeExpr::AssocArray { .. } => words.push("array"),
        TypeExpr::CallableSig { .. } => words.push("callable"),
        TypeExpr::Ptr(_) => push_class(classes, "ptr".to_string()),
        TypeExpr::Buffer(_) => push_class(classes, "buffer".to_string()),
        TypeExpr::GenericClass { name, .. } => push_class(classes, name.as_canonical()),
        TypeExpr::Named(name) => {
            let text = name.as_canonical();
            let text = text.trim_start_matches('\\');
            let folded = text.to_ascii_lowercase();
            match MASK_ORDER
                .iter()
                .chain(["mixed"].iter())
                .find(|word| **word == folded)
            {
                Some(word) => words.push(word),
                None if matches!(folded.as_str(), "self" | "parent") => push_class(classes, folded),
                None => push_class(classes, name.written()),
            }
        }
        TypeExpr::Nullable(inner) => {
            collect(inner, classes, words);
            words.push("null");
        }
        TypeExpr::Union(members) => {
            for member in members {
                match member {
                    TypeExpr::Intersection(_) => push_class(classes, format!("({})", type_text(member))),
                    // `null` written in a union parses to the same node as `void`.
                    TypeExpr::Void => words.push("null"),
                    _ => collect(member, classes, words),
                }
            }
        }
        TypeExpr::Intersection(members) => {
            push_class(classes, members.iter().map(type_text).collect::<Vec<_>>().join("&"));
        }
    }
}

/// Appends a class member once.
fn push_class(classes: &mut Vec<String>, name: String) {
    if !classes.contains(&name) {
        classes.push(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a named type.
    fn named(name: &str) -> TypeExpr {
        TypeExpr::Named(Name::unqualified(name))
    }

    /// Verifies builtin members follow the engine order after class members.
    #[test]
    fn unions_use_engine_order() {
        let ty = TypeExpr::Union(vec![named("null"), TypeExpr::Int, named("array"), named("Foo"), TypeExpr::Str]);
        assert_eq!(type_text(&ty), "Foo|array|string|int|null");
    }

    /// Verifies a single nullable type uses the question-mark form and `mixed` never does.
    #[test]
    fn nullable_spelling_matches_php() {
        assert_eq!(type_text(&TypeExpr::Union(vec![TypeExpr::Int, named("null")])), "?int");
        assert_eq!(type_text(&TypeExpr::Nullable(Box::new(named("Foo")))), "?Foo");
        assert_eq!(type_text(&named("mixed")), "mixed");
    }

    /// Verifies a nullable intersection is bracketed as a disjunctive member.
    #[test]
    fn nullable_intersection_is_bracketed() {
        let both = TypeExpr::Intersection(vec![named("A"), named("B")]);
        assert_eq!(type_text(&both), "A&B");
        assert_eq!(type_text(&TypeExpr::Union(vec![both, named("null")])), "(A&B)|null");
    }
}
