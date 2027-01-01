//! Purpose:
//! Bodies of the helpers behind builtin arguments whose type is only known at run time: `range()`
//! bounds, `min()`/`max()` arrays, `abs()` numbers, `number_format()` separators, `file_put_contents()` data and `str_replace()` strings.
//!
//! Called from:
//! - `crate::builtins::argument_helpers` records the calls while builtin calls are lowered.
//! - `crate::ir_lower::program::lower()` materializes the requested helpers after source bodies
//!   are complete.
//!
//! Key details:
//! - Each helper is ordinary EIR built from synthetic AST, so every supported target lowers it
//!   alike, and PHP-level ownership and exception cleanup apply.
//! - Parameters are `mixed`: a helper reads the run-time type, converts it as PHP's own parameter
//!   parsing does for the caller's `strict_types` mode, and then calls the builtin on known types.
//! - A helper is materialized only when a native body, or another helper, calls it.

use crate::builtins::argument_helpers::BuiltinHelper;
use crate::ir::Module;
use crate::parser::ast::{BinOp, CastType, Expr, Stmt, TypeExpr};
use crate::synthetic_class::*;
use crate::types::{FunctionSig, PhpType};

/// PHP's element limit for one array (`HT_MAX_SIZE`), as the float `range()` compares with.
const MAX_ELEMENTS: f64 = 1_073_741_824.0;
/// First float beyond the `int` range.
const INT_LIMIT: f64 = 9_223_372_036_854_775_808.0;

/// `$name`.
fn v(name: &str) -> Expr { e_var(name) }

/// `left && right`.
fn and(left: Expr, right: Expr) -> Expr { e_binop(left, BinOp::And, right) }

/// `left || right`.
fn or(left: Expr, right: Expr) -> Expr { e_binop(left, BinOp::Or, right) }

/// `is_x($name)` for a one-argument predicate.
fn is(predicate: &str, name: &str) -> Expr { e_call(predicate, vec![v(name)]) }

/// `if (condition) { body }`.
fn when(condition: Expr, body: Vec<Stmt>) -> Stmt { s_if(condition, body, Vec::new(), None) }

/// `throw new class(message)`.
fn throw(class: &str, message: Expr) -> Stmt { s_throw(e_new(class, vec![message])) }

/// Calls another helper of this module.
fn helper(target: BuiltinHelper, args: Vec<Expr>) -> Expr { e_call(&target.symbol(), args) }

/// `range(): Argument #$position ($$name) <tail>` for a helper whose parameter it reports.
fn range_argument(tail: Expr) -> Expr {
    e_concat_all(vec![e_str("range(): Argument #"), v("position"), e_str(" ($"), v("name"), e_str(") "), tail])
}

/// `range(): Argument #3 ($step) <tail>`.
fn range_step_message(tail: &str) -> Expr {
    e_str(&format!("range(): Argument #3 ($step) {tail}"))
}

/// Emits an `E_WARNING` through the active handler.
fn warn(message: Expr) -> Stmt { s_expr(e_call("__elephc_builtin_warning", vec![message])) }

/// Emits an `E_DEPRECATED` through the active handler.
fn deprecate(message: Expr) -> Stmt { s_expr(e_call("__elephc_builtin_deprecated", vec![message])) }

/// `(int) $name` / `(float) $name` / `(string) $name`.
fn cast(target: CastType, name: &str) -> Expr { e_cast(target, v(name)) }

/// Names a value the way PHP's argument errors do (`zend_zval_value_name`).
fn value_name() -> Vec<Stmt> {
    vec![
        when(is("is_bool", "value"), vec![s_return(e_ternary(cast(CastType::Bool, "value"), e_str("true"), e_str("false")))]),
        when(is("is_int", "value"), vec![s_return(e_str("int"))]),
        when(is("is_float", "value"), vec![s_return(e_str("float"))]),
        when(is("is_string", "value"), vec![s_return(e_str("string"))]),
        when(is("is_array", "value"), vec![s_return(e_str("array"))]),
        when(is("is_object", "value"), vec![s_return(is("get_class", "value"))]),
        s_return(e_ternary(is("is_null", "value"), e_str("null"), e_str("resource"))),
    ]
}

/// Converts one `string|int|float` bound of `range()`.
fn range_input() -> Vec<Stmt> {
    vec![
        when(or(is("is_int", "value"), or(is("is_float", "value"), is("is_string", "value"))), vec![s_return(v("value"))]),
        when(e_not(v("strict")), vec![
            when(is("is_null", "value"), vec![
                deprecate(e_concat_all(vec![e_str("range(): Passing null to parameter #"), v("position"), e_str(" ($"),
                    v("name"), e_str(") of type string|int|float is deprecated")])),
                s_return(e_int(0)),
            ]),
            when(is("is_bool", "value"), vec![s_return(cast(CastType::Int, "value"))]),
            when(e_instance_of(v("value"), "Stringable"), vec![s_return(cast(CastType::String, "value"))]),
        ]),
        throw("TypeError", range_argument(e_concat_all(vec![e_str("must be of type string|int|float, "),
            helper(BuiltinHelper::ValueName, vec![v("value")]), e_str(" given")]))),
    ]
}

/// Converts `range()`'s `int|float` step, an integral float becoming an integer.
fn range_step() -> Vec<Stmt> {
    vec![
        when(e_not(v("strict")), vec![
            when(is("is_null", "value"), vec![
                deprecate(e_str("range(): Passing null to parameter #3 ($step) of type int|float is deprecated")),
                s_return(e_int(0)),
            ]),
            when(is("is_bool", "value"), vec![s_return(cast(CastType::Int, "value"))]),
            when(and(is("is_string", "value"), is("is_numeric", "value")),
                vec![s_assign("value", e_binop(v("value"), BinOp::Add, e_int(0)))]),
        ]),
        when(is("is_int", "value"), vec![s_return(v("value"))]),
        when(e_not(is("is_float", "value")), vec![throw("TypeError", e_concat_all(vec![
            range_step_message("must be of type int|float, "),
            helper(BuiltinHelper::ValueName, vec![v("value")]), e_str(" given")]))]),
        s_assign("number", cast(CastType::Float, "value")),
        when(is("is_nan", "number"), vec![throw("ValueError", range_step_message("must be a finite number, NAN provided"))]),
        when(is("is_infinite", "number"), vec![throw("ValueError", range_step_message("must be a finite number, INF provided"))]),
        when(
            and(
                and(e_binop(v("number"), BinOp::GtEq, e_float(-INT_LIMIT)), e_binop(v("number"), BinOp::Lt, e_float(INT_LIMIT))),
                e_binop(is("floor", "number"), BinOp::StrictEq, v("number")),
            ),
            vec![s_return(cast(CastType::Int, "number"))],
        ),
        s_return(v("number")),
    ]
}

/// Reads a converted bound as the number it holds, or returns the string that holds none.
fn range_bound() -> Vec<Stmt> {
    let finite = |provided: &str| throw("ValueError",
        range_argument(e_str(&format!("must be a finite number, {provided} provided"))));
    vec![
        when(is("is_int", "value"), vec![s_return(v("value"))]),
        when(is("is_string", "value"), vec![
            when(e_binop(v("value"), BinOp::StrictEq, e_str("")), vec![
                warn(range_argument(e_str("must not be empty, casted to 0"))),
                s_return(e_int(0)),
            ]),
            when(e_not(is("is_numeric", "value")), vec![
                when(e_binop(is("strlen", "value"), BinOp::StrictNotEq, e_int(1)),
                    vec![warn(range_argument(e_str("must be a single byte, subsequent bytes are ignored")))]),
                s_return(v("value")),
            ]),
            s_assign("value", e_binop(v("value"), BinOp::Add, e_int(0))),
            when(is("is_int", "value"), vec![s_return(v("value"))]),
        ]),
        s_assign("number", cast(CastType::Float, "value")),
        when(is("is_nan", "number"), vec![finite("NAN")]),
        when(is("is_infinite", "number"), vec![finite("INF")]),
        s_return(v("number")),
    ]
}

/// `range()` over the characters between two bounds that both spell one.
fn range_characters() -> Stmt {
    let code = |name: &str| e_call("ord", vec![e_call("substr", vec![cast(CastType::String, name), e_int(0), e_int(1)])]);
    when(and(and(v("first_char"), v("last_char")), is("is_int", "step")), vec![
        s_assign("characters", e_array(Vec::new())),
        s_foreach(e_call("range", vec![code("start"), code("end"), cast(CastType::Int, "step")]), None, "code",
            vec![s_array_push("characters", is("chr", "code"))]),
        s_return(v("characters")),
    ])
}

/// `range()` for any pair of bounds and step whose types are only known at run time.
fn range() -> Vec<Stmt> {
    let bound = |target, name: &str, position| helper(target, vec![v(name), e_int(position), e_str(name)]);
    let input = |name: &str, position| helper(BuiltinHelper::RangeInput, vec![v(name), e_int(position), e_str(name), v("strict")]);
    let one_character = |bound: &str, source: &str| or(is("is_string", bound),
        and(is("is_string", source), e_binop(is("strlen", source), BinOp::StrictEq, e_int(1))));
    let single = |other: &str, other_position, this: &str, this_position| warn(e_str(&format!(
        "range(): Argument #{other_position} (${other}) must be a single byte string if argument #{this_position} \
         (${this}) is a single byte string, argument #{this_position} (${this}) converted to 0")));
    let descending = || e_binop(v("low"), BinOp::Gt, v("high"));
    vec![
        s_assign("start", input("start", 1)),
        s_assign("end", input("end", 2)),
        s_assign("step", helper(BuiltinHelper::RangeStep, vec![v("step"), v("strict")])),
        when(e_binop(v("step"), BinOp::Eq, e_int(0)), vec![throw("ValueError", range_step_message("cannot be 0"))]),
        when(e_binop(v("step"), BinOp::StrictEq, e_int(i64::MIN)),
            vec![throw("ValueError", range_step_message("must be greater than -9223372036854775808"))]),
        s_assign("first", bound(BuiltinHelper::RangeBound, "start", 1)),
        s_assign("last", bound(BuiltinHelper::RangeBound, "end", 2)),
        s_assign("first_char", one_character("first", "start")),
        s_assign("last_char", one_character("last", "end")),
        range_characters(),
        when(or(is("is_string", "first"), is("is_string", "last")), vec![
            s_if(and(v("first_char"), v("last_char")),
                vec![warn(range_step_message(
                    "must be of type int when generating an array of characters, inputs converted to 0"))],
                vec![(v("first_char"), vec![single("end", 2, "start", 1)])],
                Some(vec![single("start", 1, "end", 2)])),
            when(is("is_string", "first"), vec![s_assign("first", e_int(0))]),
            when(is("is_string", "last"), vec![s_assign("last", e_int(0))]),
        ]),
        when(and(and(is("is_int", "first"), is("is_int", "last")), is("is_int", "step")),
            vec![s_return(e_call("range",
                vec![cast(CastType::Int, "first"), cast(CastType::Int, "last"), cast(CastType::Int, "step")]))]),
        s_assign("low", cast(CastType::Float, "first")),
        s_assign("high", cast(CastType::Float, "last")),
        s_assign("size", cast(CastType::Float, "step")),
        when(e_binop(v("low"), BinOp::StrictEq, v("high")), vec![s_return(e_array(vec![v("low")]))]),
        when(e_binop(v("size"), BinOp::Lt, e_float(0.0)), vec![
            when(e_binop(v("low"), BinOp::Lt, v("high")),
                vec![throw("ValueError", range_step_message("must be greater than 0 for increasing ranges"))]),
            s_assign("size", e_binop(e_float(0.0), BinOp::Sub, v("size"))),
        ]),
        s_assign("span", e_ternary(descending(),
            e_binop(v("low"), BinOp::Sub, v("high")), e_binop(v("high"), BinOp::Sub, v("low")))),
        when(e_binop(v("span"), BinOp::Lt, v("size")), vec![throw("ValueError", range_step_message(
            "must be less than the range spanned by argument #1 ($start) and argument #2 ($end)"))]),
        s_assign("count", e_binop(e_binop(v("span"), BinOp::Div, v("size")), BinOp::Add, e_float(1.0))),
        when(e_binop(v("count"), BinOp::GtEq, e_float(MAX_ELEMENTS)), vec![throw("ValueError", e_call("sprintf", vec![
            e_str("The supplied range exceeds the maximum array size by %.1f elements: start=%.1f, end=%.1f, step=%.1f. Max size: 1073741824"),
            e_binop(v("count"), BinOp::Sub, e_float(MAX_ELEMENTS)),
            e_ternary(descending(), v("high"), v("low")),
            e_ternary(descending(), v("low"), v("high")),
            v("size"),
        ]))]),
        s_assign("total", e_cast(CastType::Int, is("round", "count"))),
        when(descending(), vec![s_assign("size", e_binop(e_float(0.0), BinOp::Sub, v("size")))]),
        s_assign("numbers", e_array(vec![v("low")])),
        s_for(
            Some(s_assign("i", e_int(1))),
            Some(e_binop(v("i"), BinOp::Lt, v("total"))),
            Some(s_expr(e_post_inc("i"))),
            vec![
                s_assign("number", e_binop(v("low"), BinOp::Add, e_binop(v("i"), BinOp::Mul, v("size")))),
                when(e_ternary(e_binop(v("size"), BinOp::Gt, e_float(0.0)),
                    e_binop(v("number"), BinOp::Gt, v("high")), e_binop(v("number"), BinOp::Lt, v("high"))), vec![s_break(1)]),
                s_array_push("numbers", v("number")),
            ],
        ),
        s_return(v("numbers")),
    ]
}

/// Returns the values of `min()`/`max()`'s lone argument, which must be an array.
fn sole_array_values() -> Vec<Stmt> {
    vec![
        when(is("is_array", "value"), vec![
            s_assign("values", e_array(Vec::new())),
            s_foreach(v("value"), None, "item", vec![s_array_push("values", v("item"))]),
            s_return(v("values")),
        ]),
        throw("TypeError", e_concat_all(vec![v("function"), e_str("(): Argument #1 ($value) must be of type array, "),
            helper(BuiltinHelper::ValueName, vec![v("value")]), e_str(" given")])),
    ]
}

/// `max()` / `min()` over an unpacked argument list: the first value, then the others.
///
/// Numbers are compared directly until another type appears, or an integer that a float cannot
/// represent meets a float, and with `<=>` from there on. An unordered value (`NAN`) loses in the
/// first case and wins `max()` in the second, as in php-src.
fn selected_from_list(want_max: bool) -> Vec<Stmt> {
    let (name, wins) = if want_max { ("max", BinOp::Gt) } else { ("min", BinOp::Lt) };
    let number = |name: &str| or(is("is_int", name), is("is_float", name));
    // `PHP_INT_MAX` rounds up to 2^63, which saturates back to it.
    let exact = |name: &str| or(is("is_float", name), and(
        e_binop(v(name), BinOp::StrictNotEq, e_int(i64::MAX)),
        e_binop(e_cast(CastType::Int, cast(CastType::Float, name)), BinOp::StrictEq, v(name))));
    vec![
        when(e_binop(is("count", "others"), BinOp::StrictEq, e_int(0)), vec![s_return(is(name, "value"))]),
        s_assign("numeric", number("value")),
        s_assign("floats", is("is_float", "value")),
        s_foreach(v("others"), None, "other", vec![
            s_assign("floats", or(v("floats"), is("is_float", "other"))),
            s_assign("numeric", and(and(v("numeric"), number("other")),
                or(e_not(v("floats")), and(exact("value"), exact("other"))))),
            when(e_ternary(v("numeric"), e_binop(v("other"), wins.clone(), v("value")),
                e_binop(e_binop(v("other"), BinOp::Spaceship, v("value")), wins, e_int(0))),
                vec![s_assign("value", v("other"))]),
        ]),
        s_return(v("value")),
    ]
}

/// Converts `abs()`'s argument to a number.
fn abs_number() -> Vec<Stmt> {
    vec![
        when(or(is("is_int", "value"), is("is_float", "value")), vec![s_return(v("value"))]),
        when(e_not(v("strict")), vec![
            when(is("is_null", "value"), vec![
                deprecate(e_str("abs(): Passing null to parameter #1 ($num) of type int|float is deprecated")),
                s_return(e_int(0)),
            ]),
            when(is("is_bool", "value"), vec![s_return(cast(CastType::Int, "value"))]),
            when(and(is("is_string", "value"), is("is_numeric", "value")),
                vec![s_return(e_binop(v("value"), BinOp::Add, e_int(0)))]),
        ]),
        throw("TypeError", e_concat_all(vec![e_str("abs(): Argument #1 ($num) must be of type int|float, "),
            helper(BuiltinHelper::ValueName, vec![v("value")]), e_str(" given")])),
    ]
}

/// Joins an array's elements, or converts any other value to the bytes `file_put_contents()` writes.
fn file_data() -> Vec<Stmt> {
    vec![
        when(is("is_array", "value"), vec![s_return(e_call("implode", vec![e_str(""), v("value")]))]),
        s_return(cast(CastType::String, "value")),
    ]
}

/// Refuses `$value` with PHP's `TypeError` for parameter `$position`, `$name` of `function`.
fn refuse(function: Expr, expected: &str) -> Stmt {
    throw("TypeError", e_concat_all(vec![function, e_str("(): Argument #"), v("position"), e_str(" ($"), v("name"),
        e_str(&format!(") must be of type {expected}, ")), helper(BuiltinHelper::ValueName, vec![v("value")]), e_str(" given")]))
}

/// Whether a string parameter refuses `$value`: a resource, an object without a string form and,
/// under `strict_types`, whatever is not a string.
fn is_no_string() -> Expr {
    or(or(and(is("is_object", "value"), e_not(e_instance_of(v("value"), "Stringable"))), is("is_resource", "value")),
        and(v("strict"), e_not(is("is_string", "value"))))
}

/// Resolves one separator of `number_format()`: `null` selects the default.
fn separator() -> Vec<Stmt> {
    vec![
        when(is("is_null", "value"), vec![s_return(v("default"))]),
        when(or(is("is_array", "value"), is_no_string()), vec![refuse(e_str("number_format"), "?string")]),
        s_return(cast(CastType::String, "value")),
    ]
}

/// Converts one string argument of `str_replace()` / `str_ireplace()`, refusing what PHP refuses.
/// An array that is only known at run time is not supported and converts like any other value.
fn replace_argument() -> Vec<Stmt> {
    vec![
        when(and(e_not(is("is_array", "value")), is_no_string()), vec![refuse(v("function"), "array|string")]),
        s_return(cast(CastType::String, "value")),
    ]
}

/// Converts the three arguments of `function` in order, then replaces.
fn replaced(function: &str) -> Vec<Stmt> {
    let mut body = Vec::new();
    for (position, name) in ["search", "replace", "subject"].into_iter().enumerate() {
        body.push(s_assign(&format!("{name}_text"), helper(BuiltinHelper::ReplaceArgument,
            vec![v(name), e_str(function), e_int(position as i64 + 1), e_str(name), v("strict")])));
    }
    body.push(s_return(e_call(function, vec![v("search_text"), v("replace_text"), v("subject_text")])));
    body
}

/// The parameters (with their types), return type and statements of one helper.
fn definition(target: BuiltinHelper) -> (Vec<(&'static str, PhpType)>, PhpType, Vec<Stmt>) {
    let list = || PhpType::Array(Box::new(PhpType::Mixed));
    let (mixed, int, str, bool) = (PhpType::Mixed, PhpType::Int, PhpType::Str, PhpType::Bool);
    match target {
        BuiltinHelper::ValueName => (vec![("value", mixed)], str, value_name()),
        BuiltinHelper::RangeInput => (vec![("value", mixed.clone()), ("position", int), ("name", str), ("strict", bool)],
            mixed, range_input()),
        BuiltinHelper::RangeStep => (vec![("value", mixed.clone()), ("strict", bool)], mixed, range_step()),
        BuiltinHelper::RangeBound => (vec![("value", mixed.clone()), ("position", int), ("name", str)], mixed, range_bound()),
        BuiltinHelper::Range => (vec![("start", mixed.clone()), ("end", mixed.clone()), ("step", mixed), ("strict", bool)],
            list(), range()),
        BuiltinHelper::SoleArrayValues => (vec![("value", mixed), ("function", str)], list(), sole_array_values()),
        BuiltinHelper::MaxOfList => (vec![("value", mixed.clone()), ("others", list())], mixed, selected_from_list(true)),
        BuiltinHelper::MinOfList => (vec![("value", mixed.clone()), ("others", list())], mixed, selected_from_list(false)),
        BuiltinHelper::AbsNumber => (vec![("value", mixed.clone()), ("strict", bool)], mixed, abs_number()),
        BuiltinHelper::Separator => (vec![("value", mixed), ("default", str.clone()), ("position", int),
            ("name", str.clone()), ("strict", bool)], str, separator()),
        BuiltinHelper::FileData => (vec![("value", mixed)], str, file_data()),
        BuiltinHelper::ReplaceArgument => (vec![("value", mixed), ("function", str.clone()), ("position", int),
            ("name", str.clone()), ("strict", bool)], str, replace_argument()),
        BuiltinHelper::StrReplace | BuiltinHelper::StrIreplace => (vec![("search", mixed.clone()), ("replace", mixed.clone()),
            ("subject", mixed), ("strict", bool)], str,
            replaced(if target == BuiltinHelper::StrReplace { "str_replace" } else { "str_ireplace" })),
    }
}

/// Returns the declared form of a helper parameter or result type.
fn type_expr(ty: &PhpType) -> TypeExpr {
    match ty {
        PhpType::Int => TypeExpr::Int,
        PhpType::Str => TypeExpr::Str,
        PhpType::Bool => TypeExpr::Bool,
        PhpType::Array(_) => TypeExpr::Array(Box::new(t_mixed())),
        _ => t_mixed(),
    }
}

/// Materializes the helpers completed bodies call, and the ones those helpers call in turn.
///
/// A builtin named by a string or a first-class callable may get a callable wrapper during
/// codegen, too late to request its helper, so that one is materialized as well.
pub(super) fn lower_requested(module: &mut Module) {
    let callables: Vec<_> = module.data.strings.iter()
        .filter_map(|text| BuiltinHelper::for_callable(text)).collect();
    for helper in callables {
        module.data.intern_function_name(&helper.symbol());
    }
    let mut defined = Vec::new();
    loop {
        let requested = BuiltinHelper::ALL.into_iter().find(|target| {
            !defined.contains(target) && module.data.function_names.contains(&target.symbol())
        });
        let Some(target) = requested else { return; };
        // A body calls its own helpers by signature, so those have to exist first.
        let next = target.dependencies().iter().copied()
            .find(|dependency| !defined.contains(dependency)).unwrap_or(target);
        lower_one(module, next);
        defined.push(next);
    }
}

/// Adds one helper's function to the module.
fn lower_one(module: &mut Module, target: BuiltinHelper) {
    let (params, return_type, statements) = definition(target);
    let arity = params.len();
    let signature = FunctionSig {
        param_type_exprs: params.iter().map(|(_, ty)| Some(type_expr(ty))).collect(),
        params: params.into_iter().map(|(name, ty)| (name.to_string(), ty)).collect(),
        param_attributes: vec![Vec::new(); arity], defaults: vec![None; arity],
        return_type, declared_return: true, by_ref_return: false, ref_params: vec![false; arity],
        declared_params: vec![true; arity], variadic: None, deprecation: None, is_generator: false,
    };
    let mut function = super::function::lower_internal_callable_body(module, &target.symbol(), &signature, statements);
    function.flags.is_internal = true;
    function.flags.is_synthetic = true;
    module.add_function(function);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtins::argument_helpers::PREFIX;

    /// Every helper keeps the shared symbol prefix and lists only helpers defined before it, so
    /// materialization always finds a next helper whose callees exist.
    #[test]
    fn helpers_only_depend_on_earlier_helpers() {
        for (index, target) in BuiltinHelper::ALL.into_iter().enumerate() {
            assert!(target.symbol().starts_with(PREFIX));
            for dependency in target.dependencies() {
                let position = BuiltinHelper::ALL.iter().position(|other| other == dependency);
                assert!(position.is_some_and(|position| position < index), "{}", target.symbol());
            }
            assert!(!definition(target).2.is_empty());
        }
    }
}
