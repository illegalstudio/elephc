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

use std::collections::HashMap;

use elephc_chopper::syntax::parser::ast::{BinOp, ClassMethod, ClassProperty, Expr, Stmt, TypeExpr};
use crate::types_traits::FlattenedClass;

use super::common::*;

/// Inserts classes into the supplied builtin metadata registry.
pub fn insert_classes(class_map: &mut HashMap<String, FlattenedClass>) {
    class_map.insert(
        "EmptyIterator".to_string(),
        FlattenedClass {
            name: "EmptyIterator".to_string(),
            span: elephc_chopper::syntax::span::Span::dummy(),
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
            span: elephc_chopper::syntax::span::Span::dummy(),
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
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "ArrayObject".to_string(),
        FlattenedClass {
            name: "ArrayObject".to_string(),
            span: elephc_chopper::syntax::span::Span::dummy(),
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
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );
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
    ]
}

/// Builds the property list for array object.
fn array_object_properties() -> Vec<ClassProperty> {
    vec![
        storage_property("keys", array_type()),
        storage_property("values", array_type()),
        storage_property("flags", TypeExpr::Int),
        storage_property_default("__elephc_iterator_class", TypeExpr::Str, string_expr("ArrayIterator")),
        storage_property_default("__elephc_iterator_class_canonical", TypeExpr::Bool, bool_expr(false)),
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
    ];
    methods.extend(array_write_fetch_methods());
    methods.extend(array_serialization_methods(true));
    methods.push(array_iterator_load_storage_method());
    methods
}

/// Name of the hidden storage loader `ArrayObject::getIterator()` calls on a fresh iterator.
///
/// The `-` cannot appear in a PHP identifier, so a user subclass can declare any method name
/// (including `__elephc_load_storage`) without colliding with or overriding the loader.
const ARRAY_ITERATOR_LOADER: &str = "__elephc-load-storage";

/// Declares the hidden storage loader `ArrayObject::getIterator()` fills a fresh iterator with.
///
/// PHP builds the iterator without running its constructor or `offsetSet()`, so a user subclass
/// that overrides either must not observe the hand-off. Final so a subclass cannot intercept it.
fn array_iterator_load_storage_method() -> ClassMethod {
    let mut method = method_with_body(
        ARRAY_ITERATOR_LOADER,
        vec![
            param("keys", array_type()),
            param("values", array_type()),
            param("flags", TypeExpr::Int),
        ],
        Some(TypeExpr::Void),
        vec![
            property_assign_stmt(this_expr(), "keys", var_expr("keys")),
            property_assign_stmt(this_expr(), "values", var_expr("values")),
            property_assign_stmt(this_expr(), "position", int_expr(0)),
            property_assign_stmt(this_expr(), "flags", var_expr("flags")),
        ],
    );
    method.is_final = true;
    method
}

/// Builds the method list for SPL array object.
fn spl_array_object_methods() -> Vec<ClassMethod> {
    let mut methods = vec![
        method_with_body(
            "__construct",
            vec![
                param_default("array", array_type(), empty_array_expr()),
                param_default("flags", TypeExpr::Int, int_expr(0)),
                param_default("iteratorClass", TypeExpr::Str, string_expr("ArrayIterator")),
            ],
            Some(TypeExpr::Void),
            array_object_full_construct_body(),
        ),
        method_with_body("getIterator", Vec::new(), Some(named_type("Iterator")), array_object_get_iterator_body()),
        array_object_restore_method(),
        array_object_check_iterator_class_method(),
        method_with_body(
            "getIteratorClass",
            Vec::new(),
            Some(TypeExpr::Str),
            array_object_get_iterator_class_body(),
        ),
        method_with_body(
            "setIteratorClass",
            vec![param("iteratorClass", TypeExpr::Str)],
            Some(TypeExpr::Void),
            iterator_class_assign_body("ArrayObject::setIteratorClass(): Argument #1 ($iteratorClass)"),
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
    ];
    methods.extend(array_write_fetch_methods());
    methods.extend(array_serialization_methods(false));
    methods
}

/// Builds PHP's `__serialize()` / `__unserialize()` pair for `ArrayObject` and `ArrayIterator`.
///
/// The wire shape is PHP's `[flags, storage, members, iteratorClass]`. `__unserialize()` mirrors
/// `spl_array.c`: a missing or mistyped flags/members member (or a non-string iterator class)
/// throws `UnexpectedValueException`, a storage member that is neither an array nor an object
/// throws `InvalidArgumentException`. It initializes every storage property itself because an
/// unserialized object never runs the constructor, so no payload can leave an object whose
/// typed storage is still uninitialized. Subclass members are not restored.
fn array_serialization_methods(iterator: bool) -> Vec<ClassMethod> {
    let wire = |iterator_class: Expr| {
        expr(elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteral(vec![
            property_access(this_expr(), "flags"),
            method_call(this_expr(), "getArrayCopy", Vec::new()),
            empty_array_expr(),
            iterator_class,
        ]))
    };
    // `ArrayObject` writes its iterator class, or null for `ArrayIterator`, as PHP does.
    let serialize_body = if iterator {
        return_body(wire(null_expr()))
    } else {
        let class = property_access(this_expr(), "__elephc_iterator_class");
        vec![
            if_stmt(
                binary_expr(class.clone(), BinOp::StrictEq, string_expr("ArrayIterator")),
                return_body(wire(null_expr())),
                None,
            ),
            return_stmt(wire(class)),
        ]
    };
    vec![
        method_with_body("__serialize", Vec::new(), Some(array_type()), serialize_body),
        method_with_body(
            "__unserialize",
            vec![param("data", array_type())],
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
        property_assign_stmt(this_expr(), "keys", empty_array_expr()),
        property_assign_stmt(this_expr(), "values", empty_array_expr()),
        foreach_stmt(
            var_expr("source"),
            Some("key"),
            "value",
            vec![
                property_array_push_stmt(this_expr(), "keys", var_expr("key")),
                property_array_push_stmt(this_expr(), "values", var_expr("value")),
            ],
        ),
        property_assign_stmt(this_expr(), "flags", array_access(var_expr("data"), int_expr(0))),
    ];
    if iterator {
        body.push(property_assign_stmt(this_expr(), "position", int_expr(0)));
    } else {
        // The restored iterator class goes through the same restore hook `__wakeup()` used to
        // reach, which the runtime no longer calls once `__unserialize()` exists.
        body.push(property_assign_stmt(
            this_expr(),
            "__elephc_iterator_class",
            string_expr("ArrayIterator"),
        ));
        body.push(if_stmt(
            binary_expr(
                function_call("array_key_exists", vec![int_expr(3), var_expr("data")]),
                BinOp::And,
                binary_expr(array_access(var_expr("data"), int_expr(3)), BinOp::StrictNotEq, null_expr()),
            ),
            vec![property_assign_stmt(
                this_expr(),
                "__elephc_iterator_class",
                function_call("strval", vec![array_access(var_expr("data"), int_expr(3))]),
            )],
            None,
        ));
        body.push(expr_stmt(method_call(this_expr(), elephc_chopper::syntax::names::ARRAY_OBJECT_RESTORE_HOOK, Vec::new())));
    }
    body
}

/// Declares private storage selectors whose EIR returns an attached cell without PHP references.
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
        method.visibility = elephc_chopper::syntax::parser::ast::Visibility::Private;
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
    let mut body = array_object_construct_body();
    body.insert(2, property_assign_stmt(this_expr(), "position", int_expr(0)));
    body
}

/// Builds the synthetic method body for array object construct.
fn array_object_construct_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(this_expr(), "keys", function_call("array_keys", vec![var_expr("array")])),
        property_assign_stmt(
            this_expr(),
            "values",
            function_call("array_values", vec![var_expr("array")]),
        ),
        property_assign_stmt(this_expr(), "flags", var_expr("flags")),
    ]
}

/// Builds `ArrayObject::__construct()`: the shared storage snapshot plus the iterator class.
fn array_object_full_construct_body() -> Vec<Stmt> {
    let mut body = array_object_construct_body();
    body.extend(iterator_class_assign_body("ArrayObject::__construct(): Argument #3 ($iteratorClass)"));
    body
}

/// Validates `$iteratorClass` as an `ArrayIterator` class name and stores it.
///
/// PHP raises the same `TypeError` for an unrelated class and for an unknown name. The builtin
/// iterator names are stored in their declared case; a user class keeps the spelling it was
/// given, minus a leading namespace separator.
fn iterator_class_assign_body(argument: &str) -> Vec<Stmt> {
    let message = format!("{argument} must be a class name derived from ArrayIterator, ");
    let class = var_expr("iteratorClass");
    let lowered = function_call("strtolower", vec![class.clone()]);
    vec![
        if_stmt(
            not_expr(function_call(
                "is_a",
                vec![class.clone(), string_expr("ArrayIterator"), bool_expr(true)],
            )),
            vec![throw_stmt(new_object_expr(
                "TypeError",
                vec![binary_expr(
                    binary_expr(string_expr(&message), BinOp::Concat, class.clone()),
                    BinOp::Concat,
                    string_expr(" given"),
                )],
            ))],
            None,
        ),
        assign_stmt("iteratorClass", function_call("ltrim", vec![class.clone(), string_expr("\\")])),
        assign_stmt("iteratorKey", lowered),
        property_assign_stmt(this_expr(), "__elephc_iterator_class_canonical", bool_expr(false)),
        if_stmt(
            binary_expr(var_expr("iteratorKey"), BinOp::StrictEq, string_expr("arrayiterator")),
            vec![
                assign_stmt("iteratorClass", string_expr("ArrayIterator")),
                property_assign_stmt(this_expr(), "__elephc_iterator_class_canonical", bool_expr(true)),
            ],
            None,
        ),
        if_stmt(
            binary_expr(var_expr("iteratorKey"), BinOp::StrictEq, string_expr("recursivearrayiterator")),
            vec![
                assign_stmt("iteratorClass", string_expr("RecursiveArrayIterator")),
                property_assign_stmt(this_expr(), "__elephc_iterator_class_canonical", bool_expr(true)),
            ],
            None,
        ),
        property_assign_stmt(this_expr(), "__elephc_iterator_class", var_expr("iteratorClass")),
    ]
}

/// Name of the hidden check that a stored iterator class still names an `ArrayIterator` class.
///
/// Like the storage loader, the `-` keeps it out of reach of PHP method names.
const ARRAY_OBJECT_ITERATOR_CHECK: &str = "__elephc-check-iterator-class";

/// Declares the restore hook that validates an unserialized iterator class.
///
/// `unserialize()` writes the stored class name straight into the hidden property, without the
/// constructor's check, so the hook re-runs it with PHP's `UnexpectedValueException` texts and
/// forgets any spelling flag before `getIteratorClass()` trusts it. The runtime calls it for
/// `ArrayObject` and every subclass in place of `__wakeup()`, as PHP runs the non-overridable
/// validation of `ArrayObject::__unserialize()`; its name keeps it off the PHP surface.
fn array_object_restore_method() -> ClassMethod {
    let mut method = method_with_body(
        elephc_chopper::syntax::names::ARRAY_OBJECT_RESTORE_HOOK,
        Vec::new(),
        Some(TypeExpr::Void),
        vec![
            property_assign_stmt(this_expr(), "__elephc_iterator_class_canonical", bool_expr(false)),
            expr_stmt(method_call(this_expr(), ARRAY_OBJECT_ITERATOR_CHECK, Vec::new())),
        ],
    );
    method.is_final = true;
    method
}

/// Declares the hidden iterator-class check the restore hook and every allocation run.
///
/// Only an `ArrayIterator` class (abstract ones included, as in PHP) may reach the allocator.
/// PHP 8.5 tells a missing class from one that is not an `Iterator`; it accepts an `Iterator`
/// that is not an `ArrayIterator` and then crashes, so that case is refused with its own text.
fn array_object_check_iterator_class_method() -> ClassMethod {
    let stored = property_access(this_expr(), "__elephc_iterator_class");
    let class = var_expr("class");
    let exists = binary_expr(
        function_call("class_exists", vec![class.clone()]),
        BinOp::Or,
        function_call("interface_exists", vec![class.clone()]),
    );
    let reason = |text: &str| assign_stmt("reason", string_expr(text));
    let body = vec![
        assign_stmt("class", function_call("ltrim", vec![stored.clone(), string_expr("\\")])),
        if_stmt(
            not_expr(function_call(
                "is_a",
                vec![class.clone(), string_expr("ArrayIterator"), bool_expr(true)],
            )),
            vec![
                reason("no such class exists"),
                if_stmt(
                    exists,
                    vec![
                        reason("this class does not implement the Iterator interface"),
                        if_stmt(
                            function_call(
                                "is_a",
                                vec![class.clone(), string_expr("Iterator"), bool_expr(true)],
                            ),
                            vec![reason("this class is not derived from ArrayIterator")],
                            None,
                        ),
                    ],
                    None,
                ),
                throw_stmt(new_object_expr(
                    "UnexpectedValueException",
                    vec![binary_expr(
                        binary_expr(
                            binary_expr(
                                string_expr("Cannot deserialize ArrayObject with iterator class '"),
                                BinOp::Concat,
                                stored.clone(),
                            ),
                            BinOp::Concat,
                            string_expr("'; "),
                        ),
                        BinOp::Concat,
                        var_expr("reason"),
                    )],
                )),
            ],
            None,
        ),
        property_assign_stmt(this_expr(), "__elephc_iterator_class", class.clone()),
    ];
    let mut method = method_with_body(ARRAY_OBJECT_ITERATOR_CHECK, Vec::new(), Some(TypeExpr::Void), body);
    method.is_final = true;
    method
}

/// Builds `ArrayObject::getIteratorClass()`, which reports the class's declared spelling.
///
/// A user class stored as given (`"myit"`) is resolved once, by the class name of a
/// constructorless instance, as PHP reports the class entry's name. A class with a destructor is
/// not probed, since releasing the probe would run user code PHP never runs; it keeps the
/// spelling it was given until `getIterator()` resolves it from the real iterator.
fn array_object_get_iterator_class_body() -> Vec<Stmt> {
    let class = property_access(this_expr(), "__elephc_iterator_class");
    vec![
        if_stmt(
            binary_expr(
                not_expr(property_access(this_expr(), "__elephc_iterator_class_canonical")),
                BinOp::And,
                not_expr(function_call(
                    "method_exists",
                    vec![class.clone(), string_expr("__destruct")],
                )),
            ),
            vec![
                expr_stmt(method_call(this_expr(), ARRAY_OBJECT_ITERATOR_CHECK, Vec::new())),
                property_assign_stmt(
                    this_expr(),
                    "__elephc_iterator_class",
                    function_call(
                        "get_class",
                        vec![function_call("__elephc_array_iterator_allocate", vec![class.clone()])],
                    ),
                ),
                property_assign_stmt(this_expr(), "__elephc_iterator_class_canonical", bool_expr(true)),
            ],
            None,
        ),
        return_stmt(class),
    ]
}

/// Builds the synthetic method body for array current.
fn array_current_body() -> Vec<Stmt> {
    return_body(value_at(position_expr()))
}

/// Builds the synthetic method body for array key.
fn array_key_body() -> Vec<Stmt> {
    return_body(key_at(position_expr()))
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
    vec![property_assign_stmt(this_expr(), "position", int_expr(0))]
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
    vec![
        property_array_push_stmt(this_expr(), "keys", count_expr(keys_expr())),
        property_array_push_stmt(this_expr(), "values", var_expr("value")),
    ]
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
    body.push(return_stmt(null_expr()));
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

/// Builds the synthetic method body for array object get iterator.
///
/// The default class keeps the fixed-class allocation; any other validated class is allocated
/// by name without its constructor, as PHP does, and receives the storage snapshot through the
/// hidden loader so overridden `offsetSet()` methods are not replayed.
fn array_object_get_iterator_body() -> Vec<Stmt> {
    let load = |target: &str| {
        expr_stmt(method_call(
            var_expr(target),
            ARRAY_ITERATOR_LOADER,
            vec![keys_expr(), values_expr(), property_access(this_expr(), "flags")],
        ))
    };
    vec![
        if_stmt(
            binary_expr(
                property_access(this_expr(), "__elephc_iterator_class"),
                BinOp::StrictEq,
                string_expr("ArrayIterator"),
            ),
            vec![
                assign_stmt("it", new_object_expr("ArrayIterator", vec![empty_array_expr()])),
                load("it"),
                return_stmt(var_expr("it")),
            ],
            None,
        ),
        expr_stmt(method_call(this_expr(), ARRAY_OBJECT_ITERATOR_CHECK, Vec::new())),
        assign_stmt(
            "custom",
            function_call(
                "__elephc_array_iterator_allocate",
                vec![property_access(this_expr(), "__elephc_iterator_class")],
            ),
        ),
        load("custom"),
        property_assign_stmt(this_expr(), "__elephc_iterator_class", function_call("get_class", vec![var_expr("custom")])),
        property_assign_stmt(this_expr(), "__elephc_iterator_class_canonical", bool_expr(true)),
        return_stmt(var_expr("custom")),
    ]
}

/// Provides the Array search prelude helper used by the storage module.
fn array_search_prelude() -> Vec<Stmt> {
    vec![
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(keys_expr())),
    ]
}
