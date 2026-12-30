//! Purpose:
//! Injects SPL heap and priority-queue metadata backed by ordinary object properties.
//! The synthetic method bodies provide PHP-visible ordering, destructive iteration, and flags.
//!
//! Called from:
//! - `super::inject_builtin_spl_classes()`.
//!
//! Key details:
//! - Heap extraction scans for the best element via `compare()` so user subclasses can override ordering.
//! - Storage lives in per-instance arrays, allowing normal object deep-free to finalize handles.

use std::collections::HashMap;

use elephc_chopper::syntax::parser::ast::{BinOp, ClassConst, ClassMethod, ClassProperty, Expr, Stmt, TypeExpr, Visibility};
use crate::types_traits::FlattenedClass;

use super::common::*;

/// Inserts SPL heap, max/min heap, and priority queue classes into the builtin registry.
pub fn insert_classes(class_map: &mut HashMap<String, FlattenedClass>) {
    class_map.insert(
        "SplHeap".to_string(),
        FlattenedClass {
            name: "SplHeap".to_string(),
            span: elephc_chopper::syntax::span::Span::dummy(),
            extends: None,
            implements: vec!["Iterator".to_string(), "Countable".to_string()],
            is_abstract: true,
            is_final: false,
            is_readonly_class: false,
            properties: spl_heap_properties(),
            methods: spl_heap_methods(),
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "SplMaxHeap".to_string(),
        FlattenedClass {
            name: "SplMaxHeap".to_string(),
            span: elephc_chopper::syntax::span::Span::dummy(),
            extends: Some("SplHeap".to_string()),
            implements: Vec::new(),
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: Vec::new(),
            methods: vec![spl_max_heap_compare_method()],
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "SplMinHeap".to_string(),
        FlattenedClass {
            name: "SplMinHeap".to_string(),
            span: elephc_chopper::syntax::span::Span::dummy(),
            extends: Some("SplHeap".to_string()),
            implements: Vec::new(),
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: Vec::new(),
            methods: vec![spl_min_heap_compare_method()],
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );

    class_map.insert(
        "SplPriorityQueue".to_string(),
        FlattenedClass {
            name: "SplPriorityQueue".to_string(),
            span: elephc_chopper::syntax::span::Span::dummy(),
            extends: None,
            implements: vec!["Iterator".to_string(), "Countable".to_string()],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: spl_priority_queue_properties(),
            methods: spl_priority_queue_methods(),
            attributes: Vec::new(),
            constants: spl_priority_queue_constants(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );
}

/// Returns the hidden per-instance storage fields used by `SplHeap`.
fn spl_heap_properties() -> Vec<ClassProperty> {
    vec![protected_storage_property("values", array_type())]
}

/// Returns public and protected methods for the abstract `SplHeap` base class.
fn spl_heap_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body("__construct", Vec::new(), Some(TypeExpr::Void), heap_construct_body()),
        method_with_body("insert", vec![param("value", mixed_type())], Some(TypeExpr::Bool), heap_insert_body()),
        method_with_body("extract", Vec::new(), Some(mixed_type()), heap_extract_body()),
        method_with_body("top", Vec::new(), Some(mixed_type()), heap_top_body()),
        method_with_body("count", Vec::new(), Some(TypeExpr::Int), heap_count_body()),
        method_with_body("isEmpty", Vec::new(), Some(TypeExpr::Bool), heap_is_empty_body()),
        method_with_body("rewind", Vec::new(), Some(TypeExpr::Void), Vec::new()),
        method_with_body("current", Vec::new(), Some(mixed_type()), heap_current_body()),
        method_with_body("key", Vec::new(), Some(mixed_type()), heap_key_body()),
        method_with_body("next", Vec::new(), Some(TypeExpr::Void), heap_next_body()),
        method_with_body("valid", Vec::new(), Some(TypeExpr::Bool), heap_valid_body()),
        method_with_body("recoverFromCorruption", Vec::new(), Some(TypeExpr::Bool), return_body(bool_expr(true))),
        method_with_body("isCorrupted", Vec::new(), Some(TypeExpr::Bool), return_body(bool_expr(false))),
        method_with_body("__debugInfo", Vec::new(), Some(array_type()), heap_debug_info_body()),
        method_with_body("__serialize", Vec::new(), Some(array_type()), heap_serialize_body()),
        method_with_body(
            "__unserialize",
            vec![param("data", array_type())],
            Some(TypeExpr::Void),
            heap_unserialize_body(),
        ),
        protected_abstract_method(
            "compare",
            vec![param("value1", mixed_type()), param("value2", mixed_type())],
            Some(TypeExpr::Int),
        ),
        protected_method_with_body("__elephcBestIndex", Vec::new(), Some(TypeExpr::Int), heap_best_index_body()),
        protected_method_with_body(
            "__elephcRemoveAt",
            vec![param("removeIndex", TypeExpr::Int)],
            Some(TypeExpr::Void),
            heap_remove_at_body(),
        ),
    ]
}

/// Builds PHP's `__serialize()` shape for heaps: `[members, ['flags' => 0, 'heap_elements' => [...]]]`.
fn heap_serialize_body() -> Vec<Stmt> {
    return_body(expr(elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteral(vec![
        empty_array_expr(),
        expr(elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteralAssoc(vec![
            (string_expr("flags"), int_expr(0)),
            (string_expr("heap_elements"), property_access(this_expr(), "values")),
        ])),
    ])))
}

/// Builds PHP's `__serialize()` shape for priority queues, whose `heap_elements` are
/// `['data' => ..., 'priority' => ...]` pairs.
fn priority_serialize_body() -> Vec<Stmt> {
    vec![
        typed_assign_stmt("elements", array_type(), empty_array_expr()),
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(property_access(this_expr(), "values"))),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                array_push_stmt(
                    "elements",
                    expr(elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteralAssoc(vec![
                        (
                            string_expr("data"),
                            array_access(property_access(this_expr(), "values"), var_expr("i")),
                        ),
                        (
                            string_expr("priority"),
                            array_access(property_access(this_expr(), "priorities"), var_expr("i")),
                        ),
                    ])),
                ),
                increment_stmt("i"),
            ],
        ),
        return_stmt(expr(elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteral(vec![
            empty_array_expr(),
            expr(elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteralAssoc(vec![
                (string_expr("flags"), property_access(this_expr(), "extractFlags")),
                (string_expr("heap_elements"), var_expr("elements")),
            ])),
        ]))),
    ]
}

/// Builds the statement PHP raises for any malformed heap payload:
/// `Exception("Invalid serialization data for <Class> object")`.
fn invalid_heap_data_stmt() -> Stmt {
    throw_stmt(new_object_expr(
        "Exception",
        vec![binary_expr(
            binary_expr(
                string_expr("Invalid serialization data for "),
                BinOp::Concat,
                function_call("get_class", vec![this_expr()]),
            ),
            BinOp::Concat,
            string_expr(" object"),
        )],
    ))
}

/// Builds the shape check shared by the heap and priority-queue `__unserialize()` bodies:
/// `[array members, ['flags' => int, 'heap_elements' => array]]`.
fn heap_payload_is_invalid() -> Expr {
    let state = || array_access(var_expr("data"), int_expr(1));
    let missing_key = |key: &str| {
        not_expr(function_call("array_key_exists", vec![string_expr(key), state()]))
    };
    binary_expr(
        binary_expr(
            binary_expr(
                not_expr(function_call("array_key_exists", vec![int_expr(0), var_expr("data")])),
                BinOp::Or,
                not_expr(function_call("array_key_exists", vec![int_expr(1), var_expr("data")])),
            ),
            BinOp::Or,
            binary_expr(
                not_expr(function_call("is_array", vec![array_access(var_expr("data"), int_expr(0))])),
                BinOp::Or,
                not_expr(function_call("is_array", vec![state()])),
            ),
        ),
        BinOp::Or,
        binary_expr(
            binary_expr(missing_key("flags"), BinOp::Or, missing_key("heap_elements")),
            BinOp::Or,
            binary_expr(
                not_expr(function_call("is_int", vec![array_access(state(), string_expr("flags"))])),
                BinOp::Or,
                not_expr(function_call("is_array", vec![array_access(state(), string_expr("heap_elements"))])),
            ),
        ),
    )
}

/// Builds `SplHeap::__unserialize()`: validates PHP's payload and re-inserts every element, so a
/// forged element order still yields a valid heap. Initializes the hidden storage itself because
/// an unserialized object never runs the constructor.
fn heap_unserialize_body() -> Vec<Stmt> {
    vec![
        if_stmt(heap_payload_is_invalid(), vec![invalid_heap_data_stmt()], None),
        property_assign_stmt(this_expr(), "values", empty_array_expr()),
        foreach_stmt(
            array_access(array_access(var_expr("data"), int_expr(1)), string_expr("heap_elements")),
            None,
            "element",
            vec![expr_stmt(method_call(this_expr(), "insert", vec![var_expr("element")]))],
        ),
    ]
}

/// Builds `SplPriorityQueue::__unserialize()`: validates PHP's payload, including the
/// `['data', 'priority']` shape of each element and a non-empty extract-flags mask, then
/// re-inserts every element.
fn priority_unserialize_body() -> Vec<Stmt> {
    let flags = || array_access(array_access(var_expr("data"), int_expr(1)), string_expr("flags"));
    vec![
        if_stmt(heap_payload_is_invalid(), vec![invalid_heap_data_stmt()], None),
        if_stmt(
            binary_expr(binary_expr(flags(), BinOp::BitAnd, int_expr(3)), BinOp::StrictEq, int_expr(0)),
            vec![invalid_heap_data_stmt()],
            None,
        ),
        property_assign_stmt(this_expr(), "values", empty_array_expr()),
        property_assign_stmt(this_expr(), "priorities", empty_array_expr()),
        property_assign_stmt(this_expr(), "extractFlags", binary_expr(flags(), BinOp::BitAnd, int_expr(3))),
        foreach_stmt(
            array_access(array_access(var_expr("data"), int_expr(1)), string_expr("heap_elements")),
            None,
            "element",
            vec![
                if_stmt(
                    binary_expr(
                        not_expr(function_call("is_array", vec![var_expr("element")])),
                        BinOp::Or,
                        binary_expr(
                            not_expr(function_call(
                                "array_key_exists",
                                vec![string_expr("data"), var_expr("element")],
                            )),
                            BinOp::Or,
                            not_expr(function_call(
                                "array_key_exists",
                                vec![string_expr("priority"), var_expr("element")],
                            )),
                        ),
                    ),
                    vec![invalid_heap_data_stmt()],
                    None,
                ),
                expr_stmt(method_call(
                    this_expr(),
                    "insert",
                    vec![
                        array_access(var_expr("element"), string_expr("data")),
                        array_access(var_expr("element"), string_expr("priority")),
                    ],
                )),
            ],
        ),
    ]
}

/// Builds the protected `SplMaxHeap::compare()` override.
fn spl_max_heap_compare_method() -> ClassMethod {
    protected_method_with_body(
        "compare",
        vec![param("value1", mixed_type()), param("value2", mixed_type())],
        Some(TypeExpr::Int),
        return_body(binary_expr(var_expr("value1"), BinOp::Spaceship, var_expr("value2"))),
    )
}

/// Builds the protected `SplMinHeap::compare()` override.
fn spl_min_heap_compare_method() -> ClassMethod {
    protected_method_with_body(
        "compare",
        vec![param("value1", mixed_type()), param("value2", mixed_type())],
        Some(TypeExpr::Int),
        return_body(binary_expr(var_expr("value2"), BinOp::Spaceship, var_expr("value1"))),
    )
}

/// Returns the hidden storage fields used by `SplPriorityQueue`.
fn spl_priority_queue_properties() -> Vec<ClassProperty> {
    vec![
        protected_storage_property("values", array_type()),
        protected_storage_property("priorities", array_type()),
        protected_storage_property("extractFlags", TypeExpr::Int),
    ]
}

/// Returns all public and hidden methods for `SplPriorityQueue`.
fn spl_priority_queue_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body("__construct", Vec::new(), Some(TypeExpr::Void), priority_construct_body()),
        method_with_body(
            "compare",
            vec![param("priority1", mixed_type()), param("priority2", mixed_type())],
            Some(TypeExpr::Int),
            return_body(binary_expr(var_expr("priority1"), BinOp::Spaceship, var_expr("priority2"))),
        ),
        method_with_body(
            "insert",
            vec![param("value", mixed_type()), param("priority", mixed_type())],
            Some(TypeExpr::Bool),
            priority_insert_body(),
        ),
        method_with_body("setExtractFlags", vec![param("flags", TypeExpr::Int)], Some(TypeExpr::Void), priority_set_extract_flags_body()),
        method_with_body("getExtractFlags", Vec::new(), Some(TypeExpr::Int), return_body(priority_flags_expr())),
        method_with_body("extract", Vec::new(), Some(mixed_type()), priority_extract_body()),
        method_with_body("top", Vec::new(), Some(mixed_type()), priority_top_body()),
        method_with_body("count", Vec::new(), Some(TypeExpr::Int), priority_count_body()),
        method_with_body("isEmpty", Vec::new(), Some(TypeExpr::Bool), priority_is_empty_body()),
        method_with_body("rewind", Vec::new(), Some(TypeExpr::Void), Vec::new()),
        method_with_body("current", Vec::new(), Some(mixed_type()), priority_current_body()),
        method_with_body("key", Vec::new(), Some(mixed_type()), priority_key_body()),
        method_with_body("next", Vec::new(), Some(TypeExpr::Void), priority_next_body()),
        method_with_body("valid", Vec::new(), Some(TypeExpr::Bool), priority_valid_body()),
        method_with_body("recoverFromCorruption", Vec::new(), Some(TypeExpr::Bool), return_body(bool_expr(true))),
        method_with_body("isCorrupted", Vec::new(), Some(TypeExpr::Bool), return_body(bool_expr(false))),
        method_with_body("__debugInfo", Vec::new(), Some(array_type()), priority_debug_info_body()),
        method_with_body("__serialize", Vec::new(), Some(array_type()), priority_serialize_body()),
        method_with_body(
            "__unserialize",
            vec![param("data", array_type())],
            Some(TypeExpr::Void),
            priority_unserialize_body(),
        ),
        protected_method_with_body("__elephcBestIndex", Vec::new(), Some(TypeExpr::Int), priority_best_index_body()),
        protected_method_with_body(
            "__elephcOutputAt",
            vec![param("index", TypeExpr::Int)],
            Some(mixed_type()),
            priority_output_at_body(),
        ),
        protected_method_with_body(
            "__elephcRemoveAt",
            vec![param("removeIndex", TypeExpr::Int)],
            Some(TypeExpr::Void),
            priority_remove_at_body(),
        ),
    ]
}

/// Returns public extraction constants for `SplPriorityQueue`.
fn spl_priority_queue_constants() -> Vec<ClassConst> {
    vec![
        class_const("EXTR_DATA", 1),
        class_const("EXTR_PRIORITY", 2),
        class_const("EXTR_BOTH", 3),
    ]
}

/// Builds a protected concrete synthetic method.
fn protected_method_with_body(
    name: &str,
    params: Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>,
    return_type: Option<TypeExpr>,
    body: Vec<Stmt>,
) -> ClassMethod {
    let mut method = method_with_body(name, params, return_type, body);
    method.visibility = Visibility::Protected;
    method
}

/// Builds a protected abstract synthetic method.
fn protected_abstract_method(
    name: &str,
    params: Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>,
    return_type: Option<TypeExpr>,
) -> ClassMethod {
    let mut method = abstract_method(name, params, return_type);
    method.visibility = Visibility::Protected;
    method
}

/// Returns `$this->values`.
fn heap_values_expr() -> Expr {
    property_access(this_expr(), "values")
}

/// Returns `$this->values[$index]`.
fn heap_value_at(index: Expr) -> Expr {
    array_access(heap_values_expr(), index)
}

/// Returns `$this->__elephcBestIndex()`.
fn heap_best_index_expr() -> Expr {
    method_call(this_expr(), "__elephcBestIndex", Vec::new())
}

/// Initializes heap storage on construction.
fn heap_construct_body() -> Vec<Stmt> {
    vec![property_assign_stmt(this_expr(), "values", empty_array_expr())]
}

/// Appends a value to heap storage and returns true like PHP.
fn heap_insert_body() -> Vec<Stmt> {
    vec![
        property_array_push_stmt(this_expr(), "values", var_expr("value")),
        return_stmt(bool_expr(true)),
    ]
}

/// Returns the number of live heap elements.
fn heap_count_body() -> Vec<Stmt> {
    return_body(count_expr(heap_values_expr()))
}

/// Returns whether the heap has no live elements.
fn heap_is_empty_body() -> Vec<Stmt> {
    return_body(binary_expr(count_expr(heap_values_expr()), BinOp::StrictEq, int_expr(0)))
}

/// Returns the best heap value without removing it.
fn heap_top_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            method_call(this_expr(), "isEmpty", Vec::new()),
            vec![throw_stmt(new_object_expr(
                "RuntimeException",
                vec![string_expr("Can't peek at an empty heap")],
            ))],
            None,
        ),
        return_stmt(heap_value_at(heap_best_index_expr())),
    ]
}

/// Removes and returns the best heap value.
fn heap_extract_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            method_call(this_expr(), "isEmpty", Vec::new()),
            vec![throw_stmt(new_object_expr(
                "RuntimeException",
                vec![string_expr("Can't extract from an empty heap")],
            ))],
            None,
        ),
        assign_stmt("best", heap_best_index_expr()),
        assign_stmt("value", heap_value_at(var_expr("best"))),
        expr_stmt(method_call(this_expr(), "__elephcRemoveAt", vec![var_expr("best")])),
        return_stmt(var_expr("value")),
    ]
}

/// Returns current iterator value or null for an empty heap.
fn heap_current_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            method_call(this_expr(), "isEmpty", Vec::new()),
            return_body(null_expr()),
            None,
        ),
        return_stmt(heap_value_at(heap_best_index_expr())),
    ]
}

/// Returns PHP's destructive heap iterator key, which counts down from `count() - 1`.
fn heap_key_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            method_call(this_expr(), "isEmpty", Vec::new()),
            return_body(null_expr()),
            None,
        ),
        return_stmt(binary_expr(count_expr(heap_values_expr()), BinOp::Sub, int_expr(1))),
    ]
}

/// Advances the heap iterator by extracting the current best element.
fn heap_next_body() -> Vec<Stmt> {
    vec![if_stmt(
        not_expr(method_call(this_expr(), "isEmpty", Vec::new())),
        vec![expr_stmt(method_call(this_expr(), "extract", Vec::new()))],
        None,
    )]
}

/// Returns true while destructive iteration still has elements.
fn heap_valid_body() -> Vec<Stmt> {
    return_body(not_expr(method_call(this_expr(), "isEmpty", Vec::new())))
}

/// Returns a small debug array exposing heap values.
fn heap_debug_info_body() -> Vec<Stmt> {
    return_body(expr(elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteralAssoc(vec![(
        string_expr("data"),
        heap_values_expr(),
    )])))
}

/// Finds the index whose value wins according to the virtual `compare()` method.
fn heap_best_index_body() -> Vec<Stmt> {
    vec![
        assign_stmt("best", int_expr(0)),
        assign_stmt("i", int_expr(1)),
        assign_stmt("limit", count_expr(heap_values_expr())),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                if_stmt(
                    binary_expr(
                        method_call(
                            this_expr(),
                            "compare",
                            vec![heap_value_at(var_expr("i")), heap_value_at(var_expr("best"))],
                        ),
                        BinOp::Gt,
                        int_expr(0),
                    ),
                    vec![assign_stmt("best", var_expr("i"))],
                    None,
                ),
                increment_stmt("i"),
            ],
        ),
        return_stmt(var_expr("best")),
    ]
}

/// Rebuilds heap storage without the element at `removeIndex`.
fn heap_remove_at_body() -> Vec<Stmt> {
    vec![
        typed_assign_stmt("newValues", array_type(), empty_array_expr()),
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(heap_values_expr())),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                if_stmt(
                    not_expr(binary_expr(var_expr("i"), BinOp::StrictEq, var_expr("removeIndex"))),
                    vec![
                        assign_stmt("item", heap_value_at(var_expr("i"))),
                        array_push_stmt("newValues", var_expr("item")),
                    ],
                    None,
                ),
                increment_stmt("i"),
            ],
        ),
        property_assign_stmt(this_expr(), "values", var_expr("newValues")),
    ]
}

/// Returns `$this->priorities`.
fn priority_priorities_expr() -> Expr {
    property_access(this_expr(), "priorities")
}

/// Returns `$this->extractFlags`.
fn priority_flags_expr() -> Expr {
    property_access(this_expr(), "extractFlags")
}

/// Returns `$this->priorities[$index]`.
fn priority_at(index: Expr) -> Expr {
    array_access(priority_priorities_expr(), index)
}

/// Returns `$this->__elephcBestIndex()`.
fn priority_best_index_expr() -> Expr {
    method_call(this_expr(), "__elephcBestIndex", Vec::new())
}

/// Initializes priority queue storage and default extraction mode.
fn priority_construct_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(this_expr(), "values", empty_array_expr()),
        property_assign_stmt(this_expr(), "priorities", empty_array_expr()),
        property_assign_stmt(this_expr(), "extractFlags", int_expr(1)),
    ]
}

/// Appends a data/priority pair and returns true like PHP.
fn priority_insert_body() -> Vec<Stmt> {
    vec![
        property_array_push_stmt(this_expr(), "values", var_expr("value")),
        property_array_push_stmt(this_expr(), "priorities", var_expr("priority")),
        return_stmt(bool_expr(true)),
    ]
}

/// Stores the selected extraction flags.
fn priority_set_extract_flags_body() -> Vec<Stmt> {
    vec![property_assign_stmt(this_expr(), "extractFlags", var_expr("flags"))]
}

/// Returns the number of queued data values.
fn priority_count_body() -> Vec<Stmt> {
    return_body(count_expr(heap_values_expr()))
}

/// Returns whether the priority queue is empty.
fn priority_is_empty_body() -> Vec<Stmt> {
    return_body(binary_expr(count_expr(heap_values_expr()), BinOp::StrictEq, int_expr(0)))
}

/// Returns the top data value without removing it.
fn priority_top_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            method_call(this_expr(), "isEmpty", Vec::new()),
            vec![throw_stmt(new_object_expr(
                "RuntimeException",
                vec![string_expr("Can't peek at an empty heap")],
            ))],
            None,
        ),
        return_stmt(heap_value_at(priority_best_index_expr())),
    ]
}

/// Removes the top pair and returns data, priority, or both depending on extract flags.
fn priority_extract_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            method_call(this_expr(), "isEmpty", Vec::new()),
            vec![throw_stmt(new_object_expr(
                "RuntimeException",
                vec![string_expr("Can't extract from an empty heap")],
            ))],
            None,
        ),
        assign_stmt("best", priority_best_index_expr()),
        assign_stmt("out", method_call(this_expr(), "__elephcOutputAt", vec![var_expr("best")])),
        expr_stmt(method_call(this_expr(), "__elephcRemoveAt", vec![var_expr("best")])),
        return_stmt(var_expr("out")),
    ]
}

/// Returns the current iterator output without removing it, or null when empty.
fn priority_current_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            method_call(this_expr(), "isEmpty", Vec::new()),
            return_body(null_expr()),
            None,
        ),
        return_stmt(method_call(this_expr(), "__elephcOutputAt", vec![priority_best_index_expr()])),
    ]
}

/// Returns PHP's destructive priority-queue iterator key, counting down from `count() - 1`.
fn priority_key_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            method_call(this_expr(), "isEmpty", Vec::new()),
            return_body(null_expr()),
            None,
        ),
        return_stmt(binary_expr(count_expr(heap_values_expr()), BinOp::Sub, int_expr(1))),
    ]
}

/// Advances the iterator by extracting the current top pair.
fn priority_next_body() -> Vec<Stmt> {
    vec![if_stmt(
        not_expr(method_call(this_expr(), "isEmpty", Vec::new())),
        vec![expr_stmt(method_call(this_expr(), "extract", Vec::new()))],
        None,
    )]
}

/// Returns true while destructive priority-queue iteration still has pairs.
fn priority_valid_body() -> Vec<Stmt> {
    return_body(not_expr(method_call(this_expr(), "isEmpty", Vec::new())))
}

/// Returns a small debug array with priorities and data.
fn priority_debug_info_body() -> Vec<Stmt> {
    return_body(expr(elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteralAssoc(vec![
        (string_expr("flags"), priority_flags_expr()),
        (string_expr("data"), heap_values_expr()),
        (string_expr("priorities"), priority_priorities_expr()),
    ])))
}

/// Finds the index whose priority wins according to `compare()`.
fn priority_best_index_body() -> Vec<Stmt> {
    vec![
        assign_stmt("best", int_expr(0)),
        assign_stmt("i", int_expr(1)),
        assign_stmt("limit", count_expr(heap_values_expr())),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                if_stmt(
                    binary_expr(
                        method_call(
                            this_expr(),
                            "compare",
                            vec![priority_at(var_expr("i")), priority_at(var_expr("best"))],
                        ),
                        BinOp::Gt,
                        int_expr(0),
                    ),
                    vec![assign_stmt("best", var_expr("i"))],
                    None,
                ),
                increment_stmt("i"),
            ],
        ),
        return_stmt(var_expr("best")),
    ]
}

/// Builds the visible output for one queue index based on extraction flags.
fn priority_output_at_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            binary_expr(priority_flags_expr(), BinOp::StrictEq, int_expr(2)),
            return_body(priority_at(var_expr("index"))),
            None,
        ),
        if_stmt(
            binary_expr(priority_flags_expr(), BinOp::StrictEq, int_expr(3)),
            return_body(expr(elephc_chopper::syntax::parser::ast::ExprKind::ArrayLiteralAssoc(vec![
                (string_expr("data"), heap_value_at(var_expr("index"))),
                (string_expr("priority"), priority_at(var_expr("index"))),
            ]))),
            None,
        ),
        return_stmt(heap_value_at(var_expr("index"))),
    ]
}

/// Rebuilds data and priority storage without `removeIndex`.
fn priority_remove_at_body() -> Vec<Stmt> {
    vec![
        typed_assign_stmt("newValues", array_type(), empty_array_expr()),
        typed_assign_stmt("newPriorities", array_type(), empty_array_expr()),
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(heap_values_expr())),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                if_stmt(
                    not_expr(binary_expr(var_expr("i"), BinOp::StrictEq, var_expr("removeIndex"))),
                    vec![
                        assign_stmt("item", heap_value_at(var_expr("i"))),
                        assign_stmt("priority", priority_at(var_expr("i"))),
                        array_push_stmt("newValues", var_expr("item")),
                        array_push_stmt("newPriorities", var_expr("priority")),
                    ],
                    None,
                ),
                increment_stmt("i"),
            ],
        ),
        property_assign_stmt(this_expr(), "values", var_expr("newValues")),
        property_assign_stmt(this_expr(), "priorities", var_expr("newPriorities")),
    ]
}
