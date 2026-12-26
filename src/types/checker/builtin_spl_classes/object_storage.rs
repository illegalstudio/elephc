//! Purpose:
//! Injects `SplObjectStorage` metadata backed by a single per-instance storage array.
//! Provides object identity storage, info payloads, ArrayAccess, Countable, and Iterator methods.
//!
//! Called from:
//! - `super::inject_builtin_spl_classes()`.
//!
//! Key details:
//! - The visible state is one private `storage` property: a list of `["obj" => .., "inf" => ..]`
//!   entries, exactly what php's synthesized `storage` property prints in `var_dump`.
//! - The iterator cursor lives in a `__elephc`-prefixed slot, which `var_dump` hides like PHP's
//!   internal bookkeeping.
//! - Object identity goes through the overridable `getHash()` method, like php-src's
//!   `spl_object_storage_get_hash()`: a subclass that overrides `getHash()` changes how entries
//!   are keyed.

use std::collections::HashMap;

use crate::parser::ast::{BinOp, ClassMethod, ClassProperty, Expr, ExprKind, Stmt, StmtKind, TypeExpr, Visibility};
use crate::types::traits::FlattenedClass;

use super::common::*;

/// Inserts `SplObjectStorage` into the builtin class registry.
pub(super) fn insert_class(class_map: &mut HashMap<String, FlattenedClass>) {
    class_map.insert(
        "SplObjectStorage".to_string(),
        FlattenedClass {
            name: "SplObjectStorage".to_string(),
            span: crate::span::Span::dummy(),
            extends: None,
            implements: vec![
                "Iterator".to_string(),
                "Countable".to_string(),
                "ArrayAccess".to_string(),
            ],
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            properties: spl_object_storage_properties(),
            methods: spl_object_storage_methods(),
            attributes: Vec::new(),
            constants: Vec::new(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
        },
    );
}

/// Returns the visible `storage` property plus the hidden iterator cursor.
fn spl_object_storage_properties() -> Vec<ClassProperty> {
    vec![
        storage_property_with_default("storage", array_type(), Some(empty_array_expr())),
        storage_property_with_default("__elephcPosition", TypeExpr::Int, Some(int_expr(0))),
    ]
}

/// Returns all methods supported by the built-in `SplObjectStorage` surface.
fn spl_object_storage_methods() -> Vec<ClassMethod> {
    vec![
        method_with_body("__construct", Vec::new(), Some(TypeExpr::Void), construct_body()),
        method_with_body(
            "attach",
            vec![param("object", named_type("object")), param_default("info", mixed_type(), null_expr())],
            Some(TypeExpr::Void),
            attach_body(),
        ),
        method_with_body("detach", vec![param("object", named_type("object"))], Some(TypeExpr::Void), detach_body()),
        method_with_body("contains", vec![param("object", named_type("object"))], Some(TypeExpr::Bool), contains_body()),
        method_with_body("addAll", vec![param("storage", named_type("SplObjectStorage"))], Some(TypeExpr::Int), add_all_body()),
        method_with_body("removeAll", vec![param("storage", named_type("SplObjectStorage"))], Some(TypeExpr::Int), remove_all_body()),
        method_with_body(
            "removeAllExcept",
            vec![param("storage", named_type("SplObjectStorage"))],
            Some(TypeExpr::Int),
            remove_all_except_body(),
        ),
        method_with_body("getInfo", Vec::new(), Some(mixed_type()), get_info_body()),
        method_with_body("setInfo", vec![param("info", mixed_type())], Some(TypeExpr::Void), set_info_body()),
        method_with_body("count", Vec::new(), Some(TypeExpr::Int), count_body()),
        method_with_body("rewind", Vec::new(), Some(TypeExpr::Void), rewind_body()),
        method_with_body("valid", Vec::new(), Some(TypeExpr::Bool), valid_body()),
        method_with_body("key", Vec::new(), Some(TypeExpr::Int), key_body()),
        method_with_body("current", Vec::new(), Some(named_type("object")), current_body()),
        method_with_body("next", Vec::new(), Some(TypeExpr::Void), next_body()),
        method_with_body("seek", vec![param("offset", TypeExpr::Int)], Some(TypeExpr::Void), seek_body()),
        method_with_body("offsetExists", vec![param("object", mixed_type())], Some(TypeExpr::Bool), offset_exists_body()),
        method_with_body("offsetGet", vec![param("object", mixed_type())], Some(mixed_type()), offset_get_guarded_body()),
        method_with_body(
            "offsetSet",
            vec![param("object", mixed_type()), param_default("info", mixed_type(), null_expr())],
            Some(TypeExpr::Void),
            offset_set_guarded_body(),
        ),
        method_with_body("offsetUnset", vec![param("object", mixed_type())], Some(TypeExpr::Void), offset_unset_guarded_body()),
        method_with_body("getHash", vec![param("object", named_type("object"))], Some(TypeExpr::Str), get_hash_body()),
        method_with_body("serialize", Vec::new(), Some(TypeExpr::Str), return_body(string_expr(""))),
        method_with_body("unserialize", vec![param("data", TypeExpr::Str)], Some(TypeExpr::Void), construct_body()),
        method_with_body("__serialize", Vec::new(), Some(array_type()), serialize_array_body()),
        method_with_body("__unserialize", vec![param("data", array_type())], Some(TypeExpr::Void), unserialize_array_body()),
        method_with_body("__debugInfo", Vec::new(), Some(array_type()), debug_info_body()),
        protected_method_with_body(
            "__elephcIndexOf",
            vec![param("object", mixed_type())],
            Some(TypeExpr::Int),
            index_of_body(),
        ),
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

/// Returns `$this->storage`.
fn storage_expr() -> Expr {
    property_access(this_expr(), "storage")
}

/// Returns `$this->__elephcPosition`.
fn position_expr() -> Expr {
    property_access(this_expr(), "__elephcPosition")
}

/// Returns `$this->storage[$index]`, one `["obj" => .., "inf" => ..]` entry.
fn entry_at(index: Expr) -> Expr {
    array_access(storage_expr(), index)
}

/// Returns `$this->storage[$index]["obj"]`.
fn object_at(index: Expr) -> Expr {
    array_access(entry_at(index), string_expr("obj"))
}

/// Returns `$this->storage[$index]["inf"]`.
fn info_at(index: Expr) -> Expr {
    array_access(entry_at(index), string_expr("inf"))
}

/// Builds `$this->storage[$index] = ["obj" => .., "inf" => $value]`.
///
/// The whole entry is replaced through the one-level property array assign, which writes
/// through the property slot; a two-level nested assign would not.
fn set_info_at_stmt(index: Expr, value: Expr) -> Stmt {
    property_array_assign_stmt(
        this_expr(),
        "storage",
        index.clone(),
        expr(ExprKind::ArrayLiteralAssoc(vec![
            (string_expr("obj"), object_at(index)),
            (string_expr("inf"), value),
        ])),
    )
}

/// Returns `$this->__elephcIndexOf($object)`.
fn index_of_expr(object: Expr) -> Expr {
    method_call(this_expr(), "__elephcIndexOf", vec![object])
}

/// Builds `$this->{$name} = $value`, a dynamic property write on a runtime-named property.
fn dynamic_property_assign_stmt(name: Expr, value: Expr) -> Stmt {
    Stmt::new(
        StmtKind::NestedArrayAssign {
            target: expr(ExprKind::DynamicPropertyAccess {
                object: Box::new(this_expr()),
                property: Box::new(name),
            }),
            value,
        },
        crate::span::Span::dummy(),
    )
}

/// Initializes the storage array and iterator position.
fn construct_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(this_expr(), "storage", empty_array_expr()),
        property_assign_stmt(this_expr(), "__elephcPosition", int_expr(0)),
    ]
}

/// Attaches a new object or updates info for an existing object.
fn attach_body() -> Vec<Stmt> {
    vec![
        assign_stmt("index", index_of_expr(var_expr("object"))),
        if_stmt(
            binary_expr(var_expr("index"), BinOp::GtEq, int_expr(0)),
            vec![set_info_at_stmt(var_expr("index"), var_expr("info")), return_void_stmt()],
            None,
        ),
        property_array_push_stmt(
            this_expr(),
            "storage",
            expr(ExprKind::ArrayLiteralAssoc(vec![
                (string_expr("obj"), var_expr("object")),
                (string_expr("inf"), var_expr("info")),
            ])),
        ),
    ]
}

/// Detaches a stored object if present, then resets the iterator position like php-src does.
fn detach_body() -> Vec<Stmt> {
    vec![
        assign_stmt("index", index_of_expr(var_expr("object"))),
        if_stmt(
            binary_expr(var_expr("index"), BinOp::Lt, int_expr(0)),
            vec![return_void_stmt()],
            None,
        ),
        typed_assign_stmt("newStorage", array_type(), empty_array_expr()),
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(storage_expr())),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                if_stmt(
                    binary_expr(var_expr("i"), BinOp::StrictNotEq, var_expr("index")),
                    vec![array_push_stmt("newStorage", entry_at(var_expr("i")))],
                    None,
                ),
                increment_stmt("i"),
            ],
        ),
        property_assign_stmt(this_expr(), "storage", var_expr("newStorage")),
        property_assign_stmt(this_expr(), "__elephcPosition", int_expr(0)),
    ]
}

/// Returns true when an object is attached.
fn contains_body() -> Vec<Stmt> {
    return_body(binary_expr(index_of_expr(var_expr("object")), BinOp::GtEq, int_expr(0)))
}

/// Attaches every object/info pair from another storage instance, then answers the new count.
fn add_all_body() -> Vec<Stmt> {
    // Snapshot the source objects first: `addAll($this)` attaches while iterating the SAME
    // storage, which would otherwise keep visiting freshly appended entries.
    vec![
        typed_assign_stmt("objects", array_type(), empty_array_expr()),
        foreach_stmt(var_expr("storage"), None, "object", vec![array_push_stmt("objects", var_expr("object"))]),
        foreach_stmt(
            var_expr("objects"),
            None,
            "object",
            vec![expr_stmt(method_call(
                this_expr(),
                "attach",
                vec![var_expr("object"), array_access(var_expr("storage"), var_expr("object"))],
            ))],
        ),
        return_stmt(count_expr(storage_expr())),
    ]
}

/// Detaches every object found in another storage instance, then answers the remaining count.
fn remove_all_body() -> Vec<Stmt> {
    // Snapshot the source first: `removeAll($this)` detaches while iterating the SAME storage,
    // which would skip every other element.
    vec![
        typed_assign_stmt("objects", array_type(), empty_array_expr()),
        foreach_stmt(var_expr("storage"), None, "object", vec![array_push_stmt("objects", var_expr("object"))]),
        foreach_stmt(
            var_expr("objects"),
            None,
            "object",
            vec![expr_stmt(method_call(
                this_expr(),
                "detach",
                vec![var_expr("object")],
            ))],
        ),
        return_stmt(count_expr(storage_expr())),
    ]
}

/// Keeps only objects that are also present in another storage instance, then answers the count.
fn remove_all_except_body() -> Vec<Stmt> {
    vec![
        typed_assign_stmt("newStorage", array_type(), empty_array_expr()),
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(storage_expr())),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                if_stmt(
                    method_call(var_expr("storage"), "contains", vec![object_at(var_expr("i"))]),
                    vec![array_push_stmt("newStorage", entry_at(var_expr("i")))],
                    None,
                ),
                increment_stmt("i"),
            ],
        ),
        property_assign_stmt(this_expr(), "storage", var_expr("newStorage")),
        property_assign_stmt(this_expr(), "__elephcPosition", int_expr(0)),
        return_stmt(count_expr(storage_expr())),
    ]
}

/// Returns the info payload for the current iterator position.
fn get_info_body() -> Vec<Stmt> {
    // Inline the validity check: php's C code reads the hash position directly, so a
    // subclass override of valid() must not run here.
    vec![
        if_stmt(
            binary_expr(position_expr(), BinOp::Lt, count_expr(storage_expr())),
            return_body(info_at(position_expr())),
            None,
        ),
        return_stmt(null_expr()),
    ]
}

/// Updates the info payload for the current iterator position when valid.
fn set_info_body() -> Vec<Stmt> {
    vec![if_stmt(
        binary_expr(position_expr(), BinOp::Lt, count_expr(storage_expr())),
        vec![set_info_at_stmt(position_expr(), var_expr("info"))],
        None,
    )]
}

/// Returns the number of attached objects.
fn count_body() -> Vec<Stmt> {
    return_body(count_expr(storage_expr()))
}

/// Resets iteration to the first storage entry.
fn rewind_body() -> Vec<Stmt> {
    vec![property_assign_stmt(this_expr(), "__elephcPosition", int_expr(0))]
}

/// Returns true when the current iterator position points at a stored object.
fn valid_body() -> Vec<Stmt> {
    return_body(binary_expr(position_expr(), BinOp::Lt, count_expr(storage_expr())))
}

/// Returns the current numeric iterator key.
fn key_body() -> Vec<Stmt> {
    return_body(position_expr())
}

/// Returns the current object, rejecting a read on an exhausted iterator.
///
/// php raises `RuntimeException: Called current() on invalid iterator` rather than returning
/// null, unlike `getInfo()` which answers null.
fn current_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            binary_expr(position_expr(), BinOp::GtEq, count_expr(storage_expr())),
            vec![throw_stmt(new_object_expr(
                "RuntimeException",
                vec![string_expr("Called current() on invalid iterator")],
            ))],
            None,
        ),
        return_stmt(object_at(position_expr())),
    ]
}

/// Advances iteration by one entry.
fn next_body() -> Vec<Stmt> {
    vec![property_assign_stmt(
        this_expr(),
        "__elephcPosition",
        binary_expr(position_expr(), BinOp::Add, int_expr(1)),
    )]
}

/// Moves the iterator position to a requested offset, rejecting an out-of-range one.
///
/// php raises `OutOfBoundsException: Seek position N is out of range` for a negative offset or one
/// at/past the storage length, leaving the current position untouched.
fn seek_body() -> Vec<Stmt> {
    vec![
        if_stmt(
            binary_expr(
                binary_expr(var_expr("offset"), BinOp::Lt, int_expr(0)),
                BinOp::Or,
                binary_expr(var_expr("offset"), BinOp::GtEq, count_expr(storage_expr())),
            ),
            vec![throw_stmt(new_object_expr(
                "OutOfBoundsException",
                vec![binary_expr(
                    binary_expr(
                        string_expr("Seek position "),
                        BinOp::Concat,
                        var_expr("offset"),
                    ),
                    BinOp::Concat,
                    string_expr(" is out of range"),
                )],
            ))],
            None,
        ),
        property_assign_stmt(this_expr(), "__elephcPosition", var_expr("offset")),
    ]
}

/// Builds the `object` parameter guard php's ArrayAccess aliases enforce at run time.
fn object_param_guard(method: &str) -> Stmt {
    if_stmt(
        not_expr(function_call("is_object", vec![var_expr("object")])),
        vec![throw_stmt(new_object_expr(
            "TypeError",
            vec![binary_expr(
                binary_expr(
                    string_expr(&format!(
                        "SplObjectStorage::{method}(): Argument #1 ($object) must be of type object, "
                    )),
                    BinOp::Concat,
                    function_call("gettype", vec![var_expr("object")]),
                ),
                BinOp::Concat,
                string_expr(" given"),
            )],
        ))],
        None,
    )
}

/// `offsetExists()` with its run-time `object` parameter check.
fn offset_exists_body() -> Vec<Stmt> {
    let mut body = vec![object_param_guard("offsetExists")];
    body.extend(contains_body());
    body
}

/// `offsetGet()` with its run-time `object` parameter check.
fn offset_get_guarded_body() -> Vec<Stmt> {
    let mut body = vec![object_param_guard("offsetGet")];
    body.extend(offset_get_body());
    body
}

/// `offsetSet()` with its run-time `object` parameter check.
fn offset_set_guarded_body() -> Vec<Stmt> {
    let mut body = vec![object_param_guard("offsetSet")];
    body.extend(offset_set_body());
    body
}

/// `offsetUnset()` with its run-time `object` parameter check.
fn offset_unset_guarded_body() -> Vec<Stmt> {
    let mut body = vec![object_param_guard("offsetUnset")];
    body.extend(detach_body());
    body
}

/// Returns info attached to a specific object, rejecting an object that is not stored.
///
/// php-src's `SplObjectStorage::offsetGet()` raises
/// `UnexpectedValueException: Object not found` for a missing object rather than
/// returning null, unlike the iterator-facing `getInfo()` accessor.
fn offset_get_body() -> Vec<Stmt> {
    vec![
        assign_stmt("index", index_of_expr(var_expr("object"))),
        if_stmt(
            binary_expr(var_expr("index"), BinOp::GtEq, int_expr(0)),
            return_body(info_at(var_expr("index"))),
            Some(vec![throw_stmt(new_object_expr(
                "UnexpectedValueException",
                vec![string_expr("Object not found")],
            ))]),
        ),
    ]
}

/// Stores info for a specific object through ArrayAccess syntax.
fn offset_set_body() -> Vec<Stmt> {
    vec![expr_stmt(method_call(
        this_expr(),
        "attach",
        vec![var_expr("object"), var_expr("info")],
    ))]
}

/// Returns php's object hash; subclasses override this to change how entries are keyed.
fn get_hash_body() -> Vec<Stmt> {
    return_body(function_call("spl_object_hash", vec![var_expr("object")]))
}

/// Returns `[0 => [obj, inf, ...], 1 => members]`, php-src's `__serialize()` shape.
fn serialize_array_body() -> Vec<Stmt> {
    vec![
        typed_assign_stmt("flat", array_type(), empty_array_expr()),
        foreach_stmt(storage_expr(), None, "entry", vec![
            array_push_stmt("flat", array_access(var_expr("entry"), string_expr("obj"))),
            array_push_stmt("flat", array_access(var_expr("entry"), string_expr("inf"))),
        ]),
        typed_assign_stmt("members", array_type(), empty_array_expr()),
        foreach_stmt(function_call("get_object_vars", vec![this_expr()]), Some("k"), "v", vec![
            if_stmt(
                binary_expr(
                    binary_expr(var_expr("k"), BinOp::StrictNotEq, string_expr("storage")),
                    BinOp::And,
                    binary_expr(var_expr("k"), BinOp::StrictNotEq, string_expr("__elephcPosition")),
                ),
                vec![array_assign_stmt("members", var_expr("k"), var_expr("v"))],
                None,
            ),
        ]),
        return_stmt(expr(ExprKind::ArrayLiteralAssoc(vec![
            (int_expr(0), var_expr("flat")),
            (int_expr(1), var_expr("members")),
        ]))),
    ]
}

/// Restores the storage entries and member properties from `__serialize()` data.
fn unserialize_array_body() -> Vec<Stmt> {
    vec![
        property_assign_stmt(this_expr(), "storage", empty_array_expr()),
        assign_stmt("flat", array_access(var_expr("data"), int_expr(0))),
        assign_stmt("members", array_access(var_expr("data"), int_expr(1))),
        assign_stmt("i", int_expr(0)),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, count_expr(var_expr("flat"))),
            vec![
                expr_stmt(method_call(
                    this_expr(),
                    "attach",
                    vec![
                        array_access(var_expr("flat"), var_expr("i")),
                        array_access(var_expr("flat"), binary_expr(var_expr("i"), BinOp::Add, int_expr(1))),
                    ],
                )),
                assign_stmt("i", binary_expr(var_expr("i"), BinOp::Add, int_expr(2))),
            ],
        ),
        foreach_stmt(var_expr("members"), Some("k"), "v", vec![dynamic_property_assign_stmt(
            // php object property names are strings: an int key like 7 becomes "7".
            function_call("strval", vec![var_expr("k")]),
            var_expr("v"),
        )]),
        property_assign_stmt(this_expr(), "__elephcPosition", int_expr(0)),
    ]
}

/// Returns the storage entries as a debug array.
fn debug_info_body() -> Vec<Stmt> {
    return_body(storage_expr())
}

/// Finds the index of an object by its `getHash()` key, or `-1` when absent.
///
/// php-src routes every lookup through the overridable `getHash()` method, so a subclass that
/// overrides `getHash()` (returning the same hash for two objects) makes those objects collide.
fn index_of_body() -> Vec<Stmt> {
    vec![
        assign_stmt("hash", method_call(this_expr(), "getHash", vec![var_expr("object")])),
        assign_stmt("i", int_expr(0)),
        assign_stmt("limit", count_expr(storage_expr())),
        while_stmt(
            binary_expr(var_expr("i"), BinOp::Lt, var_expr("limit")),
            vec![
                if_stmt(
                    binary_expr(
                        method_call(this_expr(), "getHash", vec![object_at(var_expr("i"))]),
                        BinOp::StrictEq,
                        var_expr("hash"),
                    ),
                    return_body(var_expr("i")),
                    None,
                ),
                increment_stmt("i"),
            ],
        ),
        return_stmt(int_expr(-1)),
    ]
}
