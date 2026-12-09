//! Purpose:
//! Builds `array_walk()` and `array_walk_recursive()` as prelude declarations, because the native
//! runtime helpers answer neither one for the shapes ordinary PHP uses.
//!
//! Called from:
//! - `crate::backend_gap_prelude::inject_if_used`, which prepends these declarations when the
//!   program references either builtin.
//!
//! Key details:
//! - The declarations are BUILT, never parsed: elephc does not parse PHP source outside tests.
//! - MEASURED against php 8.5.10. `__rt_array_walk` takes a native callback POINTER and a
//!   parameter list the callback cannot write through, and `__rt_array_walk_recursive` reads every
//!   slot as an integer:
//!
//!       $f = static function (&$v) { $v *= 2; };
//!       $a = [1, 2, 3];        array_walk($a, $f);
//!       php     2,4,6                elephc  refused: callback parameter $v must be passed a variable
//!
//!       $b = [1, [2, 3]];      array_walk_recursive($b, static function ($v) { echo $v; });
//!       php     123                  elephc  43036729604303673088    <- slot addresses
//!
//!       $b = [1, [2, 3]];      array_walk_recursive($b, static function (&$v) { $v *= 2; });
//!       php     [2,[4,6]]             elephc  [1,[2,3]]              <- no write-back at all
//!
//!   A wrong answer is worse than a slower one, and the two builtins are defined entirely in terms
//!   of a by-reference `foreach` and a callback call -- both of which the compiler already lowers
//!   correctly -- so they are expressed that way.
//! - `$hasArg` is a parameter rather than a `null` check on `$arg`, because php distinguishes an
//!   ABSENT third argument from an explicit `null` one: with `array_walk($a, $f, null)` the
//!   callback receives three arguments, and a callback declaring three is satisfied.
//! - Symfony's `UrlGenerator::doGenerate()` is the shape that needs it:
//!   `array_walk_recursive($extra, $caster = static function (&$v) use (&$caster, …) { … })`,
//!   whose inner `array_walk_recursive($vars, $caster)` passes the callback as a VARIABLE.

use crate::parser::ast::{Program, Stmt};
use crate::synthetic_class::{
    e_bool, e_call, e_closure_call, e_not, e_var, function, php_semantics_declarations, s_foreach,
    s_foreach_by_ref, s_if,
    s_return, t_array, t_mixed,
};

/// Reserved helper for `array_walk()`.
pub(crate) const ARRAY_WALK_NAME: &str = "__elephc_array_walk";

/// Reserved helper for `array_walk_recursive()`.
pub(crate) const ARRAY_WALK_RECURSIVE_NAME: &str = "__elephc_array_walk_recursive";

/// Reserved helper for `var_dump()` calls that unpack a list (`var_dump(...$values)`).
pub(crate) const VAR_DUMP_VALUES_NAME: &str = "__elephc_var_dump_values";

/// Returns the declaration of the `var_dump(...$values)` helper.
///
/// The native `var_dump` lowering dumps one operand per source argument, so an unpacked list
/// reached it as a single array operand (`var_dump(...[1, "a"])` printed `int(1)` then
/// `array(1)`); php dumps every element. The helper walks the packed arguments in order.
pub(crate) fn var_dump_declarations() -> Program {
    php_semantics_declarations(|| {
        vec![function(VAR_DUMP_VALUES_NAME)
            .param("values", t_array())
            .returns(crate::parser::ast::TypeExpr::Void)
            .body(vec![crate::synthetic_class::s_foreach(
                e_var("values"),
                None,
                "value",
                vec![crate::synthetic_class::s_expr(e_call("var_dump", vec![e_var("value")]))],
            )])
            .build()]
    })
}

/// Reserved helper for `array_walk()` over an operand only known as `mixed`/`iterable`/a union:
/// the value is an array or an object at run time.
pub(crate) const ARRAY_WALK_DYNAMIC_NAME: &str = "__elephc_array_walk_dynamic";

/// Reserved helper for `array_walk_recursive()` over an operand only known as `mixed`.
pub(crate) const ARRAY_WALK_RECURSIVE_DYNAMIC_NAME: &str = "__elephc_array_walk_recursive_dynamic";

/// Reserved helper for `array_walk()` over a statically typed object.
pub(crate) const ARRAY_WALK_OBJECT_NAME: &str = "__elephc_array_walk_object";

/// Reserved helper for `array_walk_recursive()` over a statically typed object.
pub(crate) const ARRAY_WALK_RECURSIVE_OBJECT_NAME: &str = "__elephc_array_walk_recursive_object";

/// Returns the `array_walk()` family declarations for injection.
pub(crate) fn declarations() -> Program {
    php_semantics_declarations(|| {
        vec![
            array_walk(ARRAY_WALK_NAME, false, false),
            array_walk(ARRAY_WALK_RECURSIVE_NAME, true, false),
            array_walk(ARRAY_WALK_DYNAMIC_NAME, false, true),
            array_walk(ARRAY_WALK_RECURSIVE_DYNAMIC_NAME, true, true),
            object_walker(ARRAY_WALK_OBJECT_NAME, false),
            object_walker(ARRAY_WALK_RECURSIVE_OBJECT_NAME, true),
            set_mangled_property(),
        ]
    })
}

/// Reserved helper writing a property named by its mangled `(array)` key.
pub(crate) const ARRAY_WALK_SET_PROPERTY_NAME: &str = "__elephc_array_walk_set_property";

/// Builds `__elephc_array_walk_set_property(object $object, string $name, mixed $value): void`.
///
/// `"\0*\0c"` is the protected `c` and `"\0P\0d"` the private `d` of class `P`; the write runs
/// in a closure bound to the object with that class as its scope, so visibility holds as it does
/// inside the class (`$this->$name = $value`).
fn set_mangled_property() -> Stmt {
    use crate::synthetic_class::{
        closure, e_assign, e_binop, e_dyn_prop, e_index, e_int, e_static_call, e_str, e_ternary,
        e_this, s_assign, s_expr,
    };
    function(ARRAY_WALK_SET_PROPERTY_NAME)
        .param(
            "object",
            crate::parser::ast::TypeExpr::Named(crate::names::Name::unqualified("object")),
        )
        .param("name", crate::parser::ast::TypeExpr::Str)
        .param("value", t_mixed())
        .returns(crate::parser::ast::TypeExpr::Void)
        .body(vec![
            s_assign("parts", e_call("explode", vec![e_str("\0"), e_var("name")])),
            s_assign(
                "scope",
                e_ternary(
                    e_binop(
                        e_index(e_var("parts"), e_int(1)),
                        crate::parser::ast::BinOp::StrictEq,
                        e_str("*"),
                    ),
                    e_call("get_class", vec![e_var("object")]),
                    e_index(e_var("parts"), e_int(1)),
                ),
            ),
            s_assign(
                "write",
                closure()
                    .param("property", crate::parser::ast::TypeExpr::Str)
                    .param("stored", t_mixed())
                    .body(vec![s_expr(e_assign(
                        e_dyn_prop(e_this(), e_var("property")),
                        e_var("stored"),
                    ))])
                    .build(),
            ),
            s_assign(
                "bound",
                e_static_call(
                    "Closure",
                    "bind",
                    vec![e_var("write"), e_var("object"), e_var("scope")],
                ),
            ),
            s_expr(e_closure_call(
                "bound",
                vec![e_index(e_var("parts"), e_int(2)), e_var("value")],
            )),
        ])
        .build()
}

/// Builds `__elephc_array_walk_object(object $array, $callback, bool $hasArg, mixed $arg): bool`.
///
/// An object is a handle, so it needs no by-reference slot; the by-reference helpers take a
/// `mixed` slot that a statically typed object operand is not passed through.
fn object_walker(name: &str, recursive: bool) -> Stmt {
    function(name)
        .param(
            "array",
            crate::parser::ast::TypeExpr::Named(crate::names::Name::unqualified("object")),
        )
        .param_untyped("callback")
        .param("hasArg", crate::parser::ast::TypeExpr::Bool)
        .param("arg", t_mixed())
        .returns(crate::parser::ast::TypeExpr::Bool)
        .body(walk_object_statements(recursive))
        .build()
}

/// Builds `__elephc_array_walk[_recursive][_dynamic](&$array, $callback, bool $hasArg, mixed $arg)`.
///
/// The static form types the parameter `array` on purpose. Untyped, the by-reference `foreach`
/// converted the caller's `array<int>` to boxed elements in place while the caller still read raw
/// integers, and `implode()` printed the box addresses; a declared `array` by-reference parameter
/// goes through `ref_place_args`, which widens the caller's local to `array<mixed>` first. A
/// `mixed` parameter does not widen a typed array local ("a by-reference argument was replaced by
/// an array whose elements its typed variable cannot hold"), so it serves ONLY an operand that is
/// itself `mixed`: php takes `array|object` there, and the dynamic form walks an object through
/// its properties and refuses anything else with php's `TypeError`.
///
/// For the recursive form an array-valued element recurses INSTEAD of reaching the callback,
/// which is the whole difference from `array_walk()`; php never hands a nested array to it.
fn array_walk(name: &str, recursive: bool, dynamic: bool) -> Stmt {
    let builtin = if recursive { "array_walk_recursive" } else { "array_walk" };
    let element = if recursive {
        s_if(
            e_call("is_array", vec![e_var("value")]),
            vec![crate::synthetic_class::s_expr(e_call(
                ARRAY_WALK_RECURSIVE_NAME,
                vec![e_var("value"), e_var("callback"), e_var("hasArg"), e_var("arg")],
            ))],
            Vec::new(),
            Some(vec![callback_call()]),
        )
    } else {
        callback_call()
    };
    let mut body = Vec::new();
    if dynamic {
        body.push(reject_non_walkable(builtin));
        body.push(walk_object(recursive));
    }
    body.push(s_foreach_by_ref(e_var("array"), Some("key"), "value", vec![element]));
    body.push(s_return(e_bool(true)));
    function(name)
        .param_by_ref("array", Some(if dynamic { t_mixed() } else { t_array() }))
        .param_untyped("callback")
        .param("hasArg", crate::parser::ast::TypeExpr::Bool)
        .param("arg", t_mixed())
        .returns(crate::parser::ast::TypeExpr::Bool)
        .body(body)
        .build()
}

/// `if (!is_array($array) && !is_object($array)) { throw new TypeError(...); }`, php's check for
/// its `array|object` parameter (the helper's own is `mixed`, which carries objects by reference).
fn reject_non_walkable(builtin: &str) -> Stmt {
    use crate::synthetic_class::{e_concat_all, e_new, e_str, s_throw};
    s_if(
        e_not(e_call("is_array", vec![e_var("array")])),
        vec![s_if(
            e_not(e_call("is_object", vec![e_var("array")])),
            vec![s_throw(e_new(
                "TypeError",
                vec![e_concat_all(vec![
                    e_str(&format!("{builtin}(): Argument #1 ($array) must be of type array, ")),
                    e_call("get_debug_type", vec![e_var("array")]),
                    e_str(" given"),
                ])],
            ))],
            Vec::new(),
            None,
        )],
        Vec::new(),
        None,
    )
}

/// The object branch:`if (is_object($array)) { ...walk its properties...; return true; }`.
///
/// php walks an object through its properties, never through the `Iterator` protocol (an
/// `ArrayIterator`/`ArrayObject` exposes none), and a by-reference `foreach` over an object runs
/// the iterator, so the branch reads the properties with `get_object_vars()` and writes a changed
/// value back, which is what a by-reference callback observes. `$recursive` descends into an
/// array-valued property instead of calling the callback.
fn walk_object(recursive: bool) -> Stmt {
    s_if(e_call("is_object", vec![e_var("array")]), walk_object_statements(recursive), Vec::new(), None)
}

/// The statements that walk `$array`'s properties and return `true`.
fn walk_object_statements(recursive: bool) -> Vec<Stmt> {
    use crate::synthetic_class::{e_assign, e_binop, e_dyn_prop, e_index, s_assign, s_expr};
    let walker = if recursive { ARRAY_WALK_RECURSIVE_DYNAMIC_NAME } else { ARRAY_WALK_DYNAMIC_NAME };
    {
        vec![
            // The properties go through the array walker itself, so the callback, its
            // by-reference writes and the recursion are the ones the array form already has.
            // `$props` is declared `mixed` so it is the boxed cell the walker's `mixed`
            // by-reference parameter takes; a typed hash local would reach it unboxed.
            // An object is walked through EVERY property, protected and private ones under their
            // mangled names (`(array)` is that set). The state an SPL container declares itself
            // is not a property for php, and `(array)` would expose this runtime's own fields
            // for it, so a Traversable drops the non-public properties an internal class declares.
            crate::synthetic_class::s_typed_assign(
                t_mixed(),
                "props",
                crate::synthetic_class::e_cast(
                    crate::parser::ast::CastType::Array,
                    e_var("array"),
                ),
            ),
            s_if(
                crate::synthetic_class::e_instance_of(e_var("array"), "Traversable"),
                vec![
                    s_assign("kept", crate::synthetic_class::e_array(Vec::new())),
                    s_foreach(
                        e_var("props"),
                        Some("name"),
                        "item",
                        vec![s_if(
                            e_not(e_call(
                                "str_starts_with",
                                vec![e_var("name"), crate::synthetic_class::e_str("\0")],
                            )),
                            vec![s_expr(e_assign(e_index(e_var("kept"), e_var("name")), e_var("item")))],
                            Vec::new(),
                            Some(vec![
                                s_assign(
                                    "parts",
                                    e_call(
                                        "explode",
                                        vec![crate::synthetic_class::e_str("\0"), e_var("name")],
                                    ),
                                ),
                                s_assign(
                                    "declaring",
                                    crate::synthetic_class::e_method_call(
                                        crate::synthetic_class::e_new(
                                            "ReflectionProperty",
                                            vec![
                                                crate::synthetic_class::e_ternary(
                                                    e_binop(
                                                        e_index(e_var("parts"), crate::synthetic_class::e_int(1)),
                                                        crate::parser::ast::BinOp::StrictEq,
                                                        crate::synthetic_class::e_str("*"),
                                                    ),
                                                    e_var("array"),
                                                    e_index(e_var("parts"), crate::synthetic_class::e_int(1)),
                                                ),
                                                e_index(e_var("parts"), crate::synthetic_class::e_int(2)),
                                            ],
                                        ),
                                        "getDeclaringClass",
                                        Vec::new(),
                                    ),
                                ),
                                s_if(
                                    e_not(crate::synthetic_class::e_method_call(
                                        e_var("declaring"),
                                        "isInternal",
                                        Vec::new(),
                                    )),
                                    vec![s_expr(e_assign(
                                        e_index(e_var("kept"), e_var("name")),
                                        e_var("item"),
                                    ))],
                                    Vec::new(),
                                    None,
                                ),
                            ]),
                        )],
                    ),
                    s_assign("props", e_var("kept")),
                ],
                Vec::new(),
                None,
            ),
            s_assign("before", e_var("props")),
            s_expr(e_call(
                walker,
                vec![e_var("props"), e_var("callback"), e_var("hasArg"), e_var("arg")],
            )),
            s_foreach(
                e_var("props"),
                Some("key"),
                "value",
                // A changed property is written back. A mangled (non-public) name goes through
                // a closure bound to the declaring class, which is the scope php's own
                // property table write has.
                vec![s_if(
                    e_binop(
                        e_var("value"),
                        crate::parser::ast::BinOp::StrictNotEq,
                        e_index(e_var("before"), e_var("key")),
                    ),
                    vec![s_if(
                        e_call(
                            "str_starts_with",
                            vec![e_var("key"), crate::synthetic_class::e_str("\0")],
                        ),
                        vec![s_expr(e_call(
                            ARRAY_WALK_SET_PROPERTY_NAME,
                            vec![e_var("array"), e_var("key"), e_var("value")],
                        ))],
                        Vec::new(),
                        Some(vec![s_expr(e_assign(
                            e_dyn_prop(e_var("array"), e_var("key")),
                            e_var("value"),
                        ))]),
                    )],
                    Vec::new(),
                    None,
                )],
            ),
            s_return(e_bool(true)),
        ]
    }
}

/// `$callback($value, $key)`, or `$callback($value, $key, $arg)` when the caller supplied one.
fn callback_call() -> Stmt {
    s_if(
        e_var("hasArg"),
        vec![crate::synthetic_class::s_expr(e_closure_call(
            "callback",
            vec![e_var("value"), e_var("key"), e_var("arg")],
        ))],
        Vec::new(),
        Some(vec![crate::synthetic_class::s_expr(e_closure_call(
            "callback",
            vec![e_var("value"), e_var("key")],
        ))]),
    )
}
