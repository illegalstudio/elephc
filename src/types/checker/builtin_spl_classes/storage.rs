//! Purpose:
//! Injects storage-oriented SPL iterator metadata: EmptyIterator, ArrayIterator, RecursiveArrayIterator, and ArrayObject.
//! Owns synthetic PHP-like bodies for array key/value snapshots and ArrayAccess behavior.
//!
//! Called from:
//! - `super::inject_builtin_spl_classes()`.
//!
//! Key details:
//! - ArrayIterator and ArrayObject store parallel key/value arrays to preserve PHP keys.
//! - RecursiveArrayIterator exposes internal narrowing hooks for recursive traversal codegen.

use crate::fast_hash::FastMap as HashMap;

use crate::parser::ast::{BinOp, CastType, ClassMethod, ClassProperty, Expr, Stmt, TypeExpr};
use crate::types::traits::FlattenedClass;

use super::common::*;

/// Inserts classes into the supplied builtin metadata registry.
pub(super) fn insert_classes(class_map: &mut HashMap<String, FlattenedClass>) {
    class_map.insert(
        "EmptyIterator".to_string(),
        FlattenedClass {
            name: "EmptyIterator".to_string(),
            span: crate::span::Span::dummy(),
            extends: None,
            implements: vec!["Iterator".to_string()],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: Vec::new(),
            methods: spl_empty_iterator_methods(),
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "ArrayIterator".to_string(),
        FlattenedClass {
            name: "ArrayIterator".to_string(),
            span: crate::span::Span::dummy(),
            extends: None,
            implements: vec![
                "Iterator".to_string(),
                "ArrayAccess".to_string(),
                "SeekableIterator".to_string(),
                "Countable".to_string(),
            ],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: array_iterator_properties(),
            methods: spl_array_iterator_methods(),
            attributes: Vec::new(),
            constants: array_flag_constants(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "ArrayObject".to_string(),
        FlattenedClass {
            name: "ArrayObject".to_string(),
            span: crate::span::Span::dummy(),
            extends: None,
            implements: vec![
                "IteratorAggregate".to_string(),
                "ArrayAccess".to_string(),
                "Countable".to_string(),
            ],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: array_object_properties(),
            methods: spl_array_object_methods(),
            attributes: Vec::new(),
            constants: array_flag_constants(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );
}

/// php's `ArrayObject`/`ArrayIterator` flag constants (Laravel's `AsArrayObject` cast passes
/// `ArrayObject::ARRAY_AS_PROPS`).
fn array_flag_constants() -> Vec<crate::parser::ast::ClassConst> {
    vec![class_const("STD_PROP_LIST", 1), class_const("ARRAY_AS_PROPS", 2)]
}

/// Builds the method list for SPL empty iterator.
fn spl_empty_iterator_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body("current", Vec::new(), Some(mixed_type()), null_return_body()),
        method_with_body("key", Vec::new(), Some(mixed_type()), null_return_body()),
        method_with_body("next", Vec::new(), Some(TypeExpr::Void), Vec::new()),
        method_with_body("rewind", Vec::new(), Some(TypeExpr::Void), Vec::new()),
        method_with_body("valid", Vec::new(), Some(TypeExpr::Bool), return_body(bool_expr(false))),
    ]
}

/// Builds the property list for array iterator.
fn array_iterator_properties() -> Vec<ClassProperty> {
    vec![
        protected_storage_property("keys", array_type()),
        protected_storage_property("values", array_type()),
        protected_storage_property("position", TypeExpr::Int),
        protected_storage_property("flags", TypeExpr::Int),
        // The `ArrayObject` this iterator was handed by `getIterator()`: php iterates its live
        // storage, so `rewind()` re-reads it.
        storage_property_with_visibility(
            "source",
            Some(TypeExpr::Nullable(Box::new(named_type("ArrayObject")))),
            Some(null_expr()),
            crate::parser::ast::Visibility::Protected,
        ),
    ]
}

/// Builds the property list for array object.
///
/// One native array, as php's `ArrayObject` wraps one: keys, order, the next integer key after an
/// `unset()` and every access are the array's own. The previous split into parallel `keys` and
/// `values` lists answered `$o[] = 'n'` on `['a' => 1]` with key `1` (php: `0`), searched linearly
/// on every offset access, and leaked its copies.
fn array_object_properties() -> Vec<ClassProperty> {
    vec![
        // php's own `array`, packed or hash: the synthetic `array_type()` is a list ABI that
        // would read every string key as `0`.
        storage_property("storage", named_type("array")),
        storage_property("flags", TypeExpr::Int),
    ]
}

/// Builds the method list for SPL array iterator.
fn spl_array_iterator_methods() -> Vec<ClassMethod> {
    let mut methods = vec![
        method_with_body(
            "__construct",
            vec![
                param_default("array", array_type(), empty_array_expr()),
                param_default("flags", TypeExpr::Int, int_expr(0)),
            ],
            Some(TypeExpr::Void),
            array_iterator_construct_body(),
        ),
        method_with_body(
            "__elephcFollow",
            vec![param("source", named_type("ArrayObject"))],
            Some(TypeExpr::Void),
            vec![property_assign_stmt(this_expr(), "source", var_expr("source"))],
        ),
        method_with_body("current", Vec::new(), Some(mixed_type()), array_current_body()),
        method_with_body("key", Vec::new(), Some(mixed_type()), array_key_body()),
        method_with_body("next", Vec::new(), Some(TypeExpr::Void), array_next_body()),
        method_with_body("rewind", Vec::new(), Some(TypeExpr::Void), array_rewind_body()),
        method_with_body("valid", Vec::new(), Some(TypeExpr::Bool), array_valid_body()),
        method_with_body(
            "seek",
            vec![param("offset", TypeExpr::Int)],
            Some(TypeExpr::Void),
            vec![property_assign_stmt(this_expr(), "position", var_expr("offset"))],
        ),
        method_with_body("count", Vec::new(), Some(TypeExpr::Int), array_count_body()),
        method_with_body(
            "offsetExists",
            vec![param("offset", mixed_type())],
            Some(TypeExpr::Bool),
            array_offset_exists_body(),
        ),
        method_with_body(
            "offsetGet",
            vec![param("offset", mixed_type())],
            Some(mixed_type()),
            array_offset_get_body(),
        ),
        method_with_body(
            "offsetSet",
            vec![param("offset", mixed_type()), param("value", mixed_type())],
            Some(TypeExpr::Void),
            array_offset_set_body(),
        ),
        method_with_body(
            "offsetUnset",
            vec![param("offset", mixed_type())],
            Some(TypeExpr::Void),
            array_offset_unset_body(),
        ),
        method_with_body(
            "append",
            vec![param("value", mixed_type())],
            Some(TypeExpr::Void),
            array_append_body(),
        ),
        method_with_body("getArrayCopy", Vec::new(), Some(array_type()), array_copy_body()),
        method_with_body("getFlags", Vec::new(), Some(TypeExpr::Int), return_body(property_access(this_expr(), "flags"))),
        method_with_body(
            "setFlags",
            vec![param("flags", TypeExpr::Int)],
            Some(TypeExpr::Void),
            vec![property_assign_stmt(this_expr(), "flags", var_expr("flags"))],
        ),
    ];
    methods.extend(array_write_fetch_methods());
    methods.extend(array_iterator_by_ref_walk_methods());
    methods.extend(array_serialization_methods(true));
    methods
}

/// A public `__elephc_*` accessor returning its property by reference (hidden from php-visible
/// method lists like the other `__elephc` helpers).
fn by_ref_property_accessor(name: &str, property: &str, return_type: TypeExpr) -> ClassMethod {
    let mut method = method_with_body(
        name,
        Vec::new(),
        Some(return_type),
        vec![return_stmt(property_access(this_expr(), property))],
    );
    method.by_ref_return = true;
    method
}

/// The accessors `foreach ($iterator as &$value)` reads (see `stdclass_by_ref_walk`): php walks an
/// `ArrayIterator` by reference over its own storage, and the iterator `ArrayObject::getIterator()`
/// hands out over the object's live storage.
fn array_iterator_by_ref_walk_methods() -> Vec<ClassMethod> {
    vec![
        by_ref_property_accessor("__elephc_values_ref", "values", array_type()),
        method_with_body(
            "__elephc_key_at",
            vec![param("index", TypeExpr::Int)],
            Some(mixed_type()),
            vec![return_stmt(key_at(var_expr("index")))],
        ),
        method_with_body(
            "__elephc_source",
            Vec::new(),
            Some(TypeExpr::Nullable(Box::new(named_type("ArrayObject")))),
            vec![return_stmt(property_access(this_expr(), "source"))],
        ),
    ]
}

/// Builds the method list for SPL array object.
fn spl_array_object_methods() -> Vec<ClassMethod> {
    let storage = || property_access(this_expr(), "storage");
    let element = || array_access(storage(), var_expr("offset"));
    let mut methods = vec![
        method_with_body(
            "__construct",
            vec![
                param_default("array", array_type(), empty_array_expr()),
                param_default("flags", TypeExpr::Int, int_expr(0)),
            ],
            Some(TypeExpr::Void),
            vec![
                property_assign_stmt(this_expr(), "storage", cast_expr(CastType::Array, var_expr("array"))),
                property_assign_stmt(this_expr(), "flags", var_expr("flags")),
            ],
        ),
        method_with_body(
            "getIterator",
            Vec::new(),
            Some(named_type("ArrayIterator")),
            vec![
                assign_stmt("iterator", new_object_expr("ArrayIterator", vec![storage()])),
                expr_stmt(method_call(var_expr("iterator"), "__elephcFollow", vec![this_expr()])),
                return_stmt(var_expr("iterator")),
            ],
        ),
        method_with_body("count", Vec::new(), Some(TypeExpr::Int), return_body(count_expr(storage()))),
        method_with_body(
            "offsetExists",
            vec![param("offset", mixed_type())],
            Some(TypeExpr::Bool),
            return_body(function_call("array_key_exists", vec![var_expr("offset"), storage()])),
        ),
        method_with_body(
            "offsetGet",
            vec![param("offset", mixed_type())],
            Some(mixed_type()),
            return_body(element()),
        ),
        method_with_body(
            "offsetSet",
            vec![param("offset", mixed_type()), param("value", mixed_type())],
            Some(TypeExpr::Void),
            vec![if_stmt(
                binary_expr(var_expr("offset"), BinOp::StrictEq, null_expr()),
                vec![property_array_push_stmt(this_expr(), "storage", var_expr("value"))],
                Some(vec![property_array_assign_stmt(
                    this_expr(),
                    "storage",
                    var_expr("offset"),
                    var_expr("value"),
                )]),
            )],
        ),
        method_with_body(
            "offsetUnset",
            vec![param("offset", mixed_type())],
            Some(TypeExpr::Void),
            vec![expr_stmt(function_call("unset", vec![element()]))],
        ),
        method_with_body(
            "append",
            vec![param("value", mixed_type())],
            Some(TypeExpr::Void),
            vec![property_array_push_stmt(this_expr(), "storage", var_expr("value"))],
        ),
        method_with_body("getArrayCopy", Vec::new(), Some(array_type()), return_body(storage())),
        // `$this->tracedRequests->exchangeArray([])` (Symfony's `TraceableHttpClient::reset()`):
        // the storage is replaced and the previous contents are returned.
        method_with_body(
            "exchangeArray",
            vec![param("array", named_type("array"))],
            Some(named_type("array")),
            vec![
                assign_stmt("previous", storage()),
                property_assign_stmt(this_expr(), "storage", cast_expr(CastType::Array, var_expr("array"))),
                return_stmt(var_expr("previous")),
            ],
        ),
        method_with_body("getFlags", Vec::new(), Some(TypeExpr::Int), return_body(property_access(this_expr(), "flags"))),
        method_with_body(
            "setFlags",
            vec![param("flags", TypeExpr::Int)],
            Some(TypeExpr::Void),
            vec![property_assign_stmt(this_expr(), "flags", var_expr("flags"))],
        ),
    ];
    methods.extend(array_object_write_fetch_methods());
    methods.extend(array_serialization_methods(false));
    let mut storage_ref = by_ref_property_accessor("__elephc_storage_ref", "storage", named_type("array"));
    // A bare `array` result resolves to php's unrestricted array, the type of the `storage` property,
    // only for a declaration with a source position; the synthetic default is the list ABI.
    storage_ref.span = crate::span::Span::new(1, 1);
    methods.push(storage_ref);
    methods
}

/// Builds PHP's `__serialize()` / `__unserialize()` pair for `ArrayObject` and `ArrayIterator`.
///
/// The wire shape is PHP's `[flags, storage, members, iteratorClass]`. `__unserialize()` mirrors
/// `spl_array.c`: a missing or mistyped flags/members member (or a non-string iterator class)
/// throws `UnexpectedValueException`, a storage member that is neither an array nor an object
/// throws `InvalidArgumentException`. It initializes every storage property itself because an
/// unserialized object never runs the constructor, so no payload can leave an object whose
/// typed storage is still uninitialized. `ArrayObject` restores slot 2 as the object's member
/// properties through the guarded store; subclass members are not restored on `ArrayIterator`.
fn array_serialization_methods(iterator: bool) -> Vec<ClassMethod> {
    let storage = if iterator {
        method_call(this_expr(), "getArrayCopy", Vec::new())
    } else {
        property_access(this_expr(), "storage")
    };
    vec![
        method_with_body(
            "__serialize",
            Vec::new(),
            Some(named_type("array")),
            return_body(expr(crate::parser::ast::ExprKind::ArrayLiteral(vec![
                property_access(this_expr(), "flags"),
                storage,
                empty_array_expr(),
                null_expr(),
            ]))),
        ),
        method_with_body(
            "__unserialize",
            vec![param("data", named_type("array"))],
            Some(TypeExpr::Void),
            array_unserialize_body(iterator),
        ),
    ]
}

/// Builds the validating `__unserialize()` body shared by `ArrayObject` and `ArrayIterator`.
fn array_unserialize_body(iterator: bool) -> Vec<Stmt> {
    let missing = |index: i64| {
        not_expr(function_call("array_key_exists", vec![int_expr(index), var_expr("data")]))
    };
    let ill_typed = binary_expr(
        binary_expr(
            binary_expr(missing(0), BinOp::Or, missing(1)),
            BinOp::Or,
            binary_expr(missing(2), BinOp::Or, not_expr(function_call("is_int", vec![array_access(var_expr("data"), int_expr(0))]))),
        ),
        BinOp::Or,
        binary_expr(
            not_expr(function_call("is_array", vec![array_access(var_expr("data"), int_expr(2))])),
            BinOp::Or,
            binary_expr(
                function_call("array_key_exists", vec![int_expr(3), var_expr("data")]),
                BinOp::And,
                binary_expr(
                    binary_expr(array_access(var_expr("data"), int_expr(3)), BinOp::StrictNotEq, null_expr()),
                    BinOp::And,
                    not_expr(function_call("is_string", vec![array_access(var_expr("data"), int_expr(3))])),
                ),
            ),
        ),
    );
    let mut body = vec![
        if_stmt(
            ill_typed,
            vec![throw_stmt(new_object_expr(
                "UnexpectedValueException",
                vec![string_expr("Incomplete or ill-typed serialization data")],
            ))],
            None,
        ),
        // The storage member stays an untyped (boxed) value: the decoder hands arrays over as
        // hashes, which an `array`-typed local would reinterpret as a packed list.
        assign_stmt("source", array_access(var_expr("data"), int_expr(1))),
        if_stmt(
            not_expr(function_call("is_array", vec![var_expr("source")])),
            vec![if_stmt(
                function_call("is_object", vec![var_expr("source")]),
                vec![assign_stmt("source", function_call("get_object_vars", vec![var_expr("source")]))],
                Some(vec![throw_stmt(new_object_expr(
                    "InvalidArgumentException",
                    vec![string_expr("Passed variable is not an array or object")],
                ))]),
            )],
            None,
        ),
        property_assign_stmt(this_expr(), "flags", cast_expr(CastType::Int, array_access(var_expr("data"), int_expr(0)))),
    ];
    if iterator {
        body.push(property_assign_stmt(this_expr(), "keys", empty_array_expr()));
        body.push(property_assign_stmt(this_expr(), "values", empty_array_expr()));
        body.push(foreach_stmt(
            var_expr("source"),
            Some("key"),
            "value",
            vec![
                property_array_push_stmt(this_expr(), "keys", var_expr("key")),
                property_array_push_stmt(this_expr(), "values", var_expr("value")),
            ],
        ));
        body.push(property_assign_stmt(this_expr(), "position", int_expr(0)));
    } else {
        body.push(property_assign_stmt(this_expr(), "storage", cast_expr(CastType::Array, var_expr("source"))));
        // php-src restores slot 2 as the object's member properties. A member the
        // property store refuses (a wrong type for a declared slot, an inaccessible name)
        // is dropped, never forced into the slot: the payload may be hostile.
        body.push(foreach_stmt(
            cast_expr(CastType::Array, null_coalesce_expr(array_access(var_expr("data"), int_expr(2)), empty_array_expr())),
            Some("key"),
            "value",
            vec![crate::synthetic_class::s_try(
                vec![expr_stmt(function_call(
                    "__elephc_unserialize_store_property",
                    vec![this_expr(), cast_expr(CastType::String, var_expr("key")), var_expr("value")],
                ))],
                vec![(vec!["Throwable"], None, Vec::new())],
                None,
            )],
        ));
    }
    body
}

/// Declares private storage selectors whose EIR returns an attached cell without PHP references.
///
/// `ArrayIterator` keeps parallel `keys`/`values` lists, so the selector is an index into them.
fn array_write_fetch_methods() -> Vec<ClassMethod> {
    let mut index_body = array_search_prelude();
    index_body.push(while_stmt(
        binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
        vec![
            if_stmt(binary_expr(key_at(var_expr("i")), BinOp::StrictEq, var_expr("offset")),
                return_body(var_expr("i")), None),
            increment_stmt("i"),
        ],
    ));
    index_body.push(property_array_push_stmt(this_expr(), "keys", var_expr("offset")));
    index_body.push(property_array_push_stmt(this_expr(), "values", null_expr()));
    index_body.push(return_stmt(var_expr("limit")));
    let mut methods = vec![
        method_with_body("__elephc_offset_index", vec![param("offset", mixed_type())],
            Some(TypeExpr::Int), index_body),
        method_with_body("__elephc_fetch_for_write", vec![param("offset", mixed_type())],
            Some(mixed_type()), vec![
                assign_stmt("i", method_call(this_expr(), "__elephc_offset_index", vec![var_expr("offset")])),
                return_stmt(value_at(var_expr("i"))),
            ]),
    ];
    for method in &mut methods {
        method.visibility = crate::parser::ast::Visibility::Private;
        method.is_final = true;
    }
    methods
}

/// The `ArrayObject` twin of [`array_write_fetch_methods`] over its one native `storage` array.
///
/// There is no position to select: `__elephc_offset_index` makes sure the key exists (a missing
/// one is created `null`, as a nested write through php's `ArrayObject` does) and answers the
/// key itself, and `__elephc_fetch_for_write` returns the attached cell stored under it. The
/// body after the first statement is replaced by native lowering (`ir_lower::core_methods`),
/// which reads the cell with `ArrayGetForWrite` over `storage` and that key.
fn array_object_write_fetch_methods() -> Vec<ClassMethod> {
    let storage = || property_access(this_expr(), "storage");
    let mut methods = vec![
        method_with_body("__elephc_offset_index", vec![param("offset", mixed_type())],
            Some(mixed_type()), vec![
                if_stmt(
                    not_expr(function_call("array_key_exists", vec![var_expr("offset"), storage()])),
                    vec![property_array_assign_stmt(this_expr(), "storage", var_expr("offset"), null_expr())],
                    None,
                ),
                return_stmt(var_expr("offset")),
            ]),
        method_with_body("__elephc_fetch_for_write", vec![param("offset", mixed_type())],
            Some(mixed_type()), vec![
                assign_stmt("i", method_call(this_expr(), "__elephc_offset_index", vec![var_expr("offset")])),
                return_stmt(array_access(storage(), var_expr("i"))),
            ]),
    ];
    for method in &mut methods {
        method.visibility = crate::parser::ast::Visibility::Private;
        method.is_final = true;
    }
    methods
}

/// Builds the AST expression for keys.
fn keys_expr() -> Expr {
    property_access(this_expr(), "keys")
}

/// Builds the AST expression for values.
fn values_expr() -> Expr {
    property_access(this_expr(), "values")
}

/// Builds the AST expression for position.
fn position_expr() -> Expr {
    property_access(this_expr(), "position")
}

/// Provides the Key at helper used by the storage module.
fn key_at(index: Expr) -> Expr {
    array_access(keys_expr(), index)
}

/// Provides the Value at helper used by the storage module.
fn value_at(index: Expr) -> Expr {
    array_access(values_expr(), index)
}

/// Builds the synthetic method body for array iterator construct.
fn array_iterator_construct_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(this_expr(), "keys", function_call("array_keys", vec![var_expr("array")])),
        property_assign_stmt(
            this_expr(),
            "values",
            function_call("array_values", vec![var_expr("array")]),
        ),
        property_assign_stmt(this_expr(), "position", int_expr(0)),
        property_assign_stmt(this_expr(), "flags", var_expr("flags")),
    ]
}

/// Builds the synthetic method body for array current.
fn array_current_body() -> Vec<Stmt> {
    // Past the end php answers null in silence; the raw read would warn about the missing index.
    vec![
        if_stmt(
            binary_expr(position_expr(), BinOp::GtEq, count_expr(values_expr())),
            return_body(null_expr()),
            None,
        ),
        return_stmt(value_at(position_expr())),
    ]
}

/// Builds the synthetic method body for array key.
fn array_key_body() -> Vec<Stmt> {
    // Past the end php answers null in silence; the raw read would warn about the missing index.
    vec![
        if_stmt(
            binary_expr(position_expr(), BinOp::GtEq, count_expr(keys_expr())),
            return_body(null_expr()),
            None,
        ),
        return_stmt(key_at(position_expr())),
    ]
}

/// Builds the synthetic method body for array next.
fn array_next_body() -> Vec<Stmt> {
    vec![property_assign_stmt(
        this_expr(),
        "position",
        binary_expr(position_expr(), BinOp::Add, int_expr(1)),
    )]
}

/// Builds the synthetic method body for array rewind.
fn array_rewind_body() -> Vec<Stmt> {
    // An iterator handed out by `ArrayObject::getIterator()` follows the object's live storage.
    vec![
        if_stmt(
            binary_expr(property_access(this_expr(), "source"), BinOp::StrictNotEq, null_expr()),
            vec![
                assign_stmt(
                    "copy",
                    method_call(property_access(this_expr(), "source"), "getArrayCopy", Vec::new()),
                ),
                property_assign_stmt(this_expr(), "keys", function_call("array_keys", vec![var_expr("copy")])),
                property_assign_stmt(this_expr(), "values", function_call("array_values", vec![var_expr("copy")])),
            ],
            None,
        ),
        property_assign_stmt(this_expr(), "position", int_expr(0)),
    ]
}

/// Builds the synthetic method body for array valid.
fn array_valid_body() -> Vec<Stmt> {
    return_body(binary_expr(position_expr(), BinOp::Lt, count_expr(values_expr())))
}

/// Builds the synthetic method body for array count.
fn array_count_body() -> Vec<Stmt> {
    return_body(count_expr(values_expr()))
}

/// Builds the synthetic method body for array append.
fn array_append_body() -> Vec<Stmt> {
    // php appends at the next free INTEGER key (highest integer key + 1, or 0), not at `count()`:
    // an iterator over string keys appends at 0.
    let mut body = array_search_prelude();
    body.push(assign_stmt("next", int_expr(0)));
    body.push(while_stmt(
        binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
        vec![
            if_stmt(
                function_call("is_int", vec![key_at(var_expr("i"))]),
                vec![if_stmt(
                    binary_expr(key_at(var_expr("i")), BinOp::GtEq, var_expr("next")),
                    vec![assign_stmt(
                        "next",
                        binary_expr(key_at(var_expr("i")), BinOp::Add, int_expr(1)),
                    )],
                    None,
                )],
                None,
            ),
            increment_stmt("i"),
        ],
    ));
    body.push(property_array_push_stmt(this_expr(), "keys", var_expr("next")));
    body.push(property_array_push_stmt(this_expr(), "values", var_expr("value")));
    body
}

/// Builds the synthetic method body for array offset exists.
fn array_offset_exists_body() -> Vec<Stmt> {
    let mut body = array_search_prelude();
    body.push(while_stmt(
        binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
        vec![
            if_stmt(
                binary_expr(key_at(var_expr("i")), BinOp::StrictEq, var_expr("offset")),
                return_body(bool_expr(true)),
                None,
            ),
            increment_stmt("i"),
        ],
    ));
    body.push(return_stmt(bool_expr(false)));
    body
}

/// Builds the synthetic method body for array offset get.
fn array_offset_get_body() -> Vec<Stmt> {
    let mut body = array_search_prelude();
    body.push(while_stmt(
        binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
        vec![
            if_stmt(
                binary_expr(key_at(var_expr("i")), BinOp::StrictEq, var_expr("offset")),
                return_body(value_at(var_expr("i"))),
                None,
            ),
            increment_stmt("i"),
        ],
    ));
    // php: `Warning: Undefined array key` for an absent offset. Reading an empty array at the
    // offset raises exactly that warning (quoted string or bare int) and yields null.
    body.push(assign_stmt("absent", empty_array_expr()));
    body.push(return_stmt(array_access(var_expr("absent"), var_expr("offset"))));
    body
}

/// Builds the synthetic method body for array offset set.
fn array_offset_set_body() -> Vec<Stmt> {
    let mut body = vec![if_stmt(
        binary_expr(var_expr("offset"), BinOp::StrictEq, null_expr()),
        vec![
            expr_stmt(method_call(this_expr(), "append", vec![var_expr("value")])),
            return_void_stmt(),
        ],
        None,
    )];
    body.extend(array_search_prelude());
    body.push(while_stmt(
        binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
        vec![
            if_stmt(
                binary_expr(key_at(var_expr("i")), BinOp::StrictEq, var_expr("offset")),
                vec![
                    property_array_assign_stmt(this_expr(), "values", var_expr("i"), var_expr("value")),
                    return_void_stmt(),
                ],
                None,
            ),
            increment_stmt("i"),
        ],
    ));
    body.push(property_array_push_stmt(this_expr(), "keys", var_expr("offset")));
    body.push(property_array_push_stmt(this_expr(), "values", var_expr("value")));
    body
}

/// Builds the synthetic method body for array offset unset.
fn array_offset_unset_body() -> Vec<Stmt> {
    vec![
        assign_stmt("newKeys", empty_array_expr()),
        assign_stmt("newValues", empty_array_expr()),
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(keys_expr())),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                if_stmt(
                    not_expr(binary_expr(key_at(var_expr("i")), BinOp::StrictEq, var_expr("offset"))),
                    vec![
                        array_push_stmt("newKeys", key_at(var_expr("i"))),
                        array_push_stmt("newValues", value_at(var_expr("i"))),
                    ],
                    None,
                ),
                increment_stmt("i"),
            ],
        ),
        property_assign_stmt(this_expr(), "keys", var_expr("newKeys")),
        property_assign_stmt(this_expr(), "values", var_expr("newValues")),
    ]
}

/// Builds the synthetic method body for array copy.
fn array_copy_body() -> Vec<Stmt> {
    vec![
        assign_stmt("out", empty_assoc_array_expr()),
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(keys_expr())),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                array_assign_stmt("out", key_at(var_expr("i")), value_at(var_expr("i"))),
                increment_stmt("i"),
            ],
        ),
        return_stmt(var_expr("out")),
    ]
}

/// Provides the Array search prelude helper used by the storage module.
fn array_search_prelude() -> Vec<Stmt> {
    vec![
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(keys_expr())),
    ]
}
