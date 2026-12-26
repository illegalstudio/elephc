//! Purpose:
//! Builds the synthetic ReflectionZendExtension checker surface.
//!
//! Called from:
//! - The Reflection checker metadata facade and injection table.
//!
//! Key details:
//! - Codegen fills the private metadata slots; the public methods only read them.

use super::*;

/// Builds the `ReflectionZendExtension` shell.
pub(super) fn builtin_reflection_zend_extension() -> FlattenedClass {
    let dummy_span = crate::span::Span::dummy();
    FlattenedClass {
        name: "ReflectionZendExtension".to_string(),
        span: dummy_span,
        extends: None,
        implements: vec!["Stringable".to_string(), "Reflector".to_string()],
        is_abstract: false,
        is_final: false,
        is_readonly_class: false,
        properties: vec![
            builtin_property("name", Visibility::Public, Some(TypeExpr::Str), empty_string()),
            builtin_property("__name", Visibility::Private, Some(TypeExpr::Str), empty_string()),
            builtin_property("__author", Visibility::Private, Some(TypeExpr::Str), empty_string()),
            builtin_property(
                "__copyright",
                Visibility::Private,
                Some(TypeExpr::Str),
                empty_string(),
            ),
            builtin_property("__url", Visibility::Private, Some(TypeExpr::Str), empty_string()),
            builtin_property("__version", Visibility::Private, Some(TypeExpr::Str), empty_string()),
            builtin_property("__string", Visibility::Private, Some(TypeExpr::Str), empty_string()),
            builtin_property("__attrs", Visibility::Private, Some(array_type()), empty_array()),
        ],
        methods: vec![
            builtin_reflection_owner_constructor_method(vec![(
                "name",
                Some(TypeExpr::Str),
                None,
                false,
            )]),
            builtin_reflection_class_string_method("getName", "__name"),
            builtin_reflection_class_string_method("getAuthor", "__author"),
            builtin_reflection_class_string_method("getCopyright", "__copyright"),
            builtin_reflection_class_string_method("getURL", "__url"),
            builtin_reflection_class_string_method("getVersion", "__version"),
            builtin_reflection_class_string_method("__toString", "__string"),
        ],
        attributes: Vec::new(),
        constants: Vec::new(),
        used_traits: Vec::new(),
        trait_aliases: Vec::new(),
    }
}
