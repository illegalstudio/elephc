//! Purpose:
//! Injects PHP's `pack()` implemented with synthetic AST builders when a program references it.
//!
//! Called from:
//! - `crate::pipeline::compile()` before name resolution.
//!
//! Key details:
//! - A user declaration of `pack` always wins; the prelude is never injected then.
//! - The function is built from typed AST nodes, never parsed from PHP source, so every
//!   operand follows the ordinary checker, EIR lowering, and runtime without a backend path.
//! - Hex, string-padding, integer, float, pad/back-up, and repeat formats are implemented.
//!   Floats expose the interpreter's native IEEE-754 representation through `ptr()` so the
//!   emitted bytes match PHP on every supported target.

use crate::parser::ast::{BinOp, CastType, Expr, Program, Stmt, TypeExpr};
use crate::php_version::PhpVersion;
use crate::synthetic_class::*;

mod unpack;

/// The checked-in implementation is deliberately limited to byte-exact formats.
fn concat(left: Expr, right: Expr) -> Expr {
    e_binop(left, BinOp::Concat, right)
}

/// Returns `$values[$index]` with PHP's missing-element default.
fn value_at(values: &str, index: &str, default: Expr) -> Expr {
    e_null_coalesce(e_index(e_var(values), e_var(index)), default)
}

/// Advances `$index` by one.
fn next_value() -> Stmt {
    s_expr(e_post_inc("index"))
}

/// Returns `(int) $values[$index]` without consuming the value.
fn int_value() -> Expr {
    e_cast(CastType::Int, value_at("values", "index", e_int(0)))
}

/// Emits PHP's float-to-int cast warning for an out-of-range `pack()` value.
///
/// The shared cast path does not diagnose this conversion, but php-src's `pack()`
/// reports it through the same warning sink it uses for format diagnostics.
fn int_value_warning() -> Stmt {
    let value = value_at("values", "index", e_int(0));
    s_if(
        e_binop(
            e_call("is_float", vec![value.clone()]),
            BinOp::And,
            e_binop(
                e_binop(value.clone(), BinOp::GtEq, e_float(9223372036854775808.0)),
                BinOp::Or,
                e_binop(
                    e_binop(value.clone(), BinOp::Lt, e_float(-9223372036854775808.0)),
                    BinOp::Or,
                    e_call("is_nan", vec![value.clone()]),
                ),
            ),
        ),
        vec![pack_warning_expr(concat(
            e_str("The float "),
            concat(
                e_call("sprintf", vec![e_str("%.16G"), value]),
                e_str(" is not representable as an int, cast occurred"),
            ),
        ))],
        vec![],
        None,
    )
}

/// Appends one packed fragment to the chunk accumulator.
///
/// Repeated `.=` on a growing PHP string copies the whole prefix in this runtime; collecting
/// fragments and joining once keeps `pack("C*", ...)` linear in the number of values.
fn append(value: Expr) -> Stmt {
    s_expr(e_call("array_push", vec![e_var("chunks"), value]))
}

/// Flushes accumulated chunks into `$out` before an absolute-position or backup format.
fn flush_chunks() -> Vec<Stmt> {
    vec![
        s_assign(
            "out",
            concat(e_var("out"), e_call("implode", vec![e_str(""), e_var("chunks")])),
        ),
        s_assign("chunks", e_array(vec![])),
    ]
}

/// Emits PHP's missing-argument ValueError before a format consumes its value.
fn require_value(suffix: &str) -> Stmt {
    s_if(
        e_not(e_call("array_key_exists", vec![e_var("index"), e_var("values")])),
        vec![s_throw(e_new_fq("ValueError", vec![concat(
            e_str("Type "),
            concat(e_var("code"), e_str(suffix)),
        )]))],
        vec![],
        None,
    )
}

/// Emits a `pack()` warning through the shared diagnostic sink.
fn pack_warning(message: &str) -> Stmt {
    pack_warning_expr(e_str(message))
}

/// Emits a computed `pack()` warning through the shared diagnostic sink.
fn pack_warning_expr(message: Expr) -> Stmt {
    s_expr(e_call("__elephc_builtin_warning", vec![message]))
}

/// Builds one `H`/`h` case.
///
/// PHP truncates the requested nibble count to the available text, warns once when the fixed
/// count exceeds it, pads a missing or odd final nibble with `0`, and reports each non-hex
/// character as `pack(): Type H: illegal hex digit G` while substituting it with `0`. A byte
/// whose first nibble has no source character is never emitted, so `pack("H4", "ab")` is
/// `"ab"`, not `"ab00"`.
fn hex_case(high_nibble: bool) -> Vec<Stmt> {
    let format_code = if high_nibble { "H" } else { "h" };
    let nibble = |name: &str, offset: i64| {
        let index = if offset == 0 {
            e_var("j")
        } else {
            e_binop(e_var("j"), BinOp::Add, e_int(offset))
        };
        let in_text = e_binop(index.clone(), BinOp::Lt, e_call("strlen", vec![e_var("text")]));
        let in_count = e_binop(index.clone(), BinOp::Lt, e_var("count"));
        s_assign(
            name,
            e_ternary(
                e_binop(in_text, BinOp::And, in_count),
                e_index(e_var("text"), index),
                e_str("0"),
            ),
        )
    };
    // php-src warns before the nibble loop and then truncates `arg` to the string length, so
    // the warning precedes any `illegal hex digit` diagnostic.
    let short_input = s_if(
        e_binop(
            e_not(e_var("star")),
            BinOp::And,
            e_binop(e_var("count"), BinOp::Gt, e_call("strlen", vec![e_var("text")])),
        ),
        vec![pack_warning(&format!(
            "pack(): Type {format_code}: not enough characters in string"
        ))],
        vec![],
        None,
    );
    let validate = |name: &str| {
        s_if(
            e_not(e_call(
                "str_contains",
                vec![e_str("0123456789abcdefABCDEF"), e_var(name)],
            )),
            vec![
                pack_warning_expr(concat(
                    e_str(&format!("pack(): Type {format_code}: illegal hex digit ")),
                    e_var(name),
                )),
                s_assign(name, e_str("0")),
            ],
            vec![],
            None,
        )
    };
    let pair = if high_nibble {
        concat(e_var("hex_first"), e_var("hex_second"))
    } else {
        concat(e_var("hex_second"), e_var("hex_first"))
    };
    vec![
        require_value(": not enough arguments"),
        s_assign("text", e_cast(CastType::String, value_at("values", "index", e_str("")))),
        next_value(),
        s_assign("count", e_ternary(e_var("star"), e_call("strlen", vec![e_var("text")]), e_var("repeat"))),
        short_input,
        s_assign("hex_chunks", e_array(vec![])),
        s_assign("j", e_int(0)),
        s_while(
            e_binop(
                e_binop(e_var("j"), BinOp::Lt, e_var("count")),
                BinOp::And,
                e_binop(e_var("j"), BinOp::Lt, e_call("strlen", vec![e_var("text")])),
            ),
            vec![
                nibble("hex_first", 0),
                nibble("hex_second", 1),
                validate("hex_first"),
                validate("hex_second"),
                s_expr(e_call("array_push", vec![e_var("hex_chunks"), pair])),
                s_assign("j", e_binop(e_var("j"), BinOp::Add, e_int(2))),
            ],
        ),
        append(e_cast(CastType::String, e_call("hex2bin", vec![e_call("implode", vec![e_str(""), e_var("hex_chunks")])]))),
        s_break(1),
    ]
}

/// Builds one string-padding `a`/`A`/`Z` case.
fn string_case(pad: &str) -> Vec<Stmt> {
    let padded = concat(
        e_var("text"),
        e_call("str_repeat", vec![
            e_str(pad),
            e_binop(e_var("count"), BinOp::Sub, e_call("strlen", vec![e_var("text")])),
        ]),
    );
    vec![
        require_value(": not enough arguments"),
        s_assign("text", e_cast(CastType::String, value_at("values", "index", e_str("")))),
        next_value(),
        s_assign("count", e_ternary(e_var("star"), e_call("strlen", vec![e_var("text")]), e_var("repeat"))),
        s_if(
            e_binop(e_call("strlen", vec![e_var("text")]), BinOp::GtEq, e_var("count")),
            vec![append(e_call("substr", vec![e_var("text"), e_int(0), e_var("count")]))],
            vec![],
            Some(vec![append(padded)]),
        ),
        s_break(1),
    ]
}

/// Builds PHP's `Z` case: truncate to `count - 1` bytes and always NUL-terminate.
fn z_case() -> Vec<Stmt> {
    vec![
        require_value(": not enough arguments"),
        s_assign("text", e_cast(CastType::String, value_at("values", "index", e_str("")))),
        next_value(),
        s_assign("count", e_ternary(e_var("star"), e_binop(e_call("strlen", vec![e_var("text")]), BinOp::Add, e_int(1)), e_var("repeat"))),
        s_if(e_binop(e_var("count"), BinOp::LtEq, e_int(0)),
            vec![s_break(1)], vec![], None),
        s_assign("text", e_call("substr", vec![e_var("text"), e_int(0), e_binop(e_var("count"), BinOp::Sub, e_int(1))])),
        append(concat(e_var("text"), e_call("str_repeat", vec![e_str("\0"),
            e_binop(e_var("count"), BinOp::Sub, e_call("strlen", vec![e_var("text")]))]))),
        s_break(1),
    ]
}

/// Emits the PHP 8.6 `s<`/`s>`-style choice at run time: the `endian` local is `>` for
/// big-endian and empty or `<` for the format's native/little order.
fn endian_case(big_endian: Vec<Stmt>, little_endian: Vec<Stmt>) -> Vec<Stmt> {
    vec![s_if(
        e_binop(e_var("endian"), BinOp::StrictEq, e_str(">")),
        big_endian,
        vec![],
        Some(little_endian),
    )]
}

/// Builds one repeated integer case with an explicit byte width and byte order.
fn integer_case(width: usize, little_endian: bool) -> Vec<Stmt> {
    let mut append_bytes = Vec::new();
    for position in 0..width {
        let shift = if little_endian { position } else { width - 1 - position } ;
        append_bytes.push(append(e_call("chr", vec![e_binop(
            e_binop(e_var("bits"), BinOp::ShiftRight, e_int((shift * 8) as i64)),
            BinOp::BitAnd,
            e_int(0xff),
        )])));
    }
    let mask = if width >= 8 { e_int(-1) } else { e_int((1i64 << (width * 8)) - 1) };
    vec![
        s_assign("count", e_ternary(e_var("star"), e_binop(e_call("count", vec![e_var("values")]), BinOp::Sub, e_var("index")), e_var("repeat"))),
        s_assign("j", e_int(0)),
        s_while(e_binop(e_var("j"), BinOp::Lt, e_var("count")), {
            let mut body = vec![
                require_value(": too few arguments"),
                int_value_warning(),
                s_assign("bits", e_binop(int_value(), BinOp::BitAnd, mask)),
                next_value(),
            ];
            body.extend(append_bytes);
            body.push(s_assign("j", e_binop(e_var("j"), BinOp::Add, e_int(1))));
            body
        }),
        s_break(1),
    ]
}

/// Builds one IEEE-754 float case (`f`/`d`/`e`/`g`/`G`).
///
/// The value is stored in a float local; taking its address exposes the exact native
/// representation, and `ptr_write_f32` rounds to single precision for the 4-byte forms.
fn float_case(width: usize, little_endian: bool) -> Vec<Stmt> {
    let mut append_bytes = Vec::new();
    for position in 0..width {
        // `ptr_read8` reads increasing addresses; big-endian output reverses them.
        let offset = if little_endian { position } else { width - 1 - position };
        append_bytes.push(append(e_call("chr", vec![e_call("__elephc_ptr_read8", vec![
            e_call("__elephc_ptr_offset", vec![e_var("p"), e_int(offset as i64)]),
        ])])));
    }
    let mut body = vec![
        require_value(": too few arguments"),
        s_assign("value", e_cast(CastType::Float, value_at("values", "index", e_float(0.0)))),
        next_value(),
        s_assign("p", e_call("__elephc_ptr", vec![e_var("value")])),
    ];
    if width == 4 {
        body.push(s_expr(e_call("__elephc_ptr_write_f32", vec![e_var("p"), e_var("value")])));
    }
    body.extend(append_bytes);
    body.push(s_assign("j", e_binop(e_var("j"), BinOp::Add, e_int(1))));
    vec![
        s_assign("count", e_ternary(e_var("star"), e_binop(e_call("count", vec![e_var("values")]), BinOp::Sub, e_var("index")), e_var("repeat"))),
        s_assign("j", e_int(0)),
        s_while(e_binop(e_var("j"), BinOp::Lt, e_var("count")), body),
        s_break(1),
    ]
}

/// Builds one `c`/`C` single-byte case.
fn byte_case() -> Vec<Stmt> {
    vec![
        s_assign("count", e_ternary(e_var("star"), e_binop(e_call("count", vec![e_var("values")]), BinOp::Sub, e_var("index")), e_var("repeat"))),
        s_assign("j", e_int(0)),
        s_while(e_binop(e_var("j"), BinOp::Lt, e_var("count")), vec![
            require_value(": too few arguments"),
            append(e_call("chr", vec![e_binop(int_value(), BinOp::BitAnd, e_int(0xff))])),
            next_value(),
            s_assign("j", e_binop(e_var("j"), BinOp::Add, e_int(1))),
        ]),
        s_break(1),
    ]
}

/// Builds one 64-bit big-endian case (`q`/`Q`) via an explicit little-endian buffer.
fn quad_big_endian_case() -> Vec<Stmt> {
    vec![
        s_assign("count", e_ternary(e_var("star"), e_binop(e_call("count", vec![e_var("values")]), BinOp::Sub, e_var("index")), e_var("repeat"))),
        s_assign("j", e_int(0)),
        s_while(e_binop(e_var("j"), BinOp::Lt, e_var("count")), vec![
            require_value(": too few arguments"),
            int_value_warning(),
            s_assign("bits", int_value()),
            next_value(),
            s_assign("quad", e_str("")),
            s_assign("k", e_int(0)),
            s_while(e_binop(e_var("k"), BinOp::Lt, e_int(8)), vec![
                s_assign("quad", concat(e_var("quad"), e_call("chr", vec![e_binop(
                    e_binop(e_var("bits"), BinOp::ShiftRight, e_binop(e_var("k"), BinOp::Mul, e_int(8))),
                    BinOp::BitAnd,
                    e_int(0xff),
                )]))),
                s_assign("k", e_binop(e_var("k"), BinOp::Add, e_int(1))),
            ]),
            append(e_call("strrev", vec![e_var("quad")])),
            s_assign("j", e_binop(e_var("j"), BinOp::Add, e_int(1))),
        ]),
        s_break(1),
    ]
}

/// Builds the `pack()` function declaration for one PHP profile.
fn pack_function(php_version: PhpVersion) -> Stmt {
    let allow_endian = php_version >= PhpVersion::Php86;
    let digit_condition = e_binop(
        e_binop(e_var("i"), BinOp::Lt, e_var("length")),
        BinOp::And,
        e_binop(
            e_binop(e_index(e_var("format"), e_var("i")), BinOp::GtEq, e_str("0")),
            BinOp::And,
            e_binop(e_index(e_var("format"), e_var("i")), BinOp::LtEq, e_str("9")),
        ),
    );
    let body = vec![
        s_assign("out", e_str("")),
        // php-src rejects a `*` that follows an explicit count before executing any code
        // from the format, so `pack("X3*")` raises without the X warning first.
        s_assign("validate", e_int(0)),
        s_assign("format_length", e_call("strlen", vec![e_var("format")])),
        s_while(e_binop(e_var("validate"), BinOp::Lt, e_var("format_length")), vec![
            s_assign("validate_code", e_index(e_var("format"), e_var("validate"))),
            s_expr(e_post_inc("validate")),
            // PHP 8.6's endianness modifier sits between the code and its count. The
            // validation pass must consume it so `s<3*` is inspected as `s3*`, not as an
            // unknown `<` code followed by `3*`.
            s_if(
                e_binop(
                    e_bool(allow_endian),
                    BinOp::And,
                    e_binop(
                        e_binop(e_var("validate"), BinOp::Lt, e_var("format_length")),
                        BinOp::And,
                        e_binop(
                            e_binop(e_index(e_var("format"), e_var("validate")), BinOp::StrictEq, e_str("<")),
                            BinOp::Or,
                            e_binop(e_index(e_var("format"), e_var("validate")), BinOp::StrictEq, e_str(">")),
                        ),
                    ),
                ),
                vec![s_expr(e_post_inc("validate"))],
                vec![],
                None,
            ),
            s_assign("validate_digits", e_bool(false)),
            s_while(
                e_binop(
                    e_binop(e_var("validate"), BinOp::Lt, e_var("format_length")),
                    BinOp::And,
                    e_binop(
                        e_binop(e_index(e_var("format"), e_var("validate")), BinOp::GtEq, e_str("0")),
                        BinOp::And,
                        e_binop(e_index(e_var("format"), e_var("validate")), BinOp::LtEq, e_str("9")),
                    ),
                ),
                vec![
                    s_assign("validate_digits", e_bool(true)),
                    s_expr(e_post_inc("validate")),
                ],
            ),
            // php-src's first pass sees `X3*`/`x3*`/`@3*` as a non-consuming code followed by
            // an unknown `*` code. A consuming code such as `C3*` instead reports its own
            // "too few arguments" at the code, so leave that case to the encode pass.
            s_if(
                e_binop(
                    e_binop(e_var("validate_digits"), BinOp::And,
                        e_binop(e_var("validate"), BinOp::Lt, e_var("format_length"))),
                    BinOp::And,
                    e_binop(
                        e_binop(e_index(e_var("format"), e_var("validate")), BinOp::StrictEq, e_str("*")),
                        BinOp::And,
                        e_binop(
                            e_binop(
                                e_binop(e_var("validate_code"), BinOp::StrictEq, e_str("x")),
                                BinOp::Or,
                                e_binop(e_var("validate_code"), BinOp::StrictEq, e_str("X")),
                            ),
                            BinOp::Or,
                            e_binop(e_var("validate_code"), BinOp::StrictEq, e_str("@")),
                        ),
                    ),
                ),
                vec![s_throw(e_new_fq("ValueError", vec![e_str("Type *: unknown format code")]))],
                vec![],
                None,
            ),
        ]),
        s_assign("chunks", e_array(vec![])),
        s_assign("index", e_int(0)),
        s_assign("length", e_call("strlen", vec![e_var("format")])),
        s_assign("i", e_int(0)),
        s_while(e_binop(e_var("i"), BinOp::Lt, e_var("length")), vec![
            s_assign("code", e_index(e_var("format"), e_var("i"))),
            s_expr(e_post_inc("i")),
            s_assign("endian", e_str("")),
            s_if(
                e_binop(
                    e_bool(allow_endian),
                    BinOp::And,
                    e_binop(
                        e_binop(e_var("i"), BinOp::Lt, e_var("length")),
                        BinOp::And,
                        e_binop(
                            e_binop(e_index(e_var("format"), e_var("i")), BinOp::StrictEq, e_str("<")),
                            BinOp::Or,
                            e_binop(e_index(e_var("format"), e_var("i")), BinOp::StrictEq, e_str(">")),
                        ),
                    ),
                ),
                vec![
                    s_assign("endian", e_index(e_var("format"), e_var("i"))),
                    s_expr(e_post_inc("i")),
                ],
                vec![],
                None,
            ),
            // php-src validates the modifier before it looks at the code's count or
            // operands: inherent-endianness codes reject any modifier, and every other
            // code except the native-order integer/float family rejects it too.
            s_if(
                e_binop(e_var("endian"), BinOp::StrictNotEq, e_str("")),
                vec![
                    s_if(
                        e_binop(
                            e_call("strpos", vec![e_str("nNvVJPGgeE"), e_var("code")]),
                            BinOp::StrictNotEq,
                            e_bool(false),
                        ),
                        vec![s_throw(e_new_fq("ValueError", vec![concat(
                            e_str("Endianness modifier '"),
                            concat(
                                e_var("endian"),
                                concat(
                                    e_str("' cannot be applied to format code '"),
                                    concat(e_var("code"), e_str("' which already has inherent endianness")),
                                ),
                            ),
                        )]))],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_not(e_binop(
                            e_call("strpos", vec![e_str("sSlLqQfd"), e_var("code")]),
                            BinOp::StrictNotEq,
                            e_bool(false),
                        )),
                        vec![s_throw(e_new_fq("ValueError", vec![concat(
                            e_str("Endianness modifier is not supported for format code '"),
                            concat(e_var("code"), e_str("'")),
                        )]))],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("repeat", e_int(0)),
            s_assign("star", e_bool(false)),
            s_assign("has_count", e_bool(false)),
            s_while(digit_condition, vec![
                s_assign("has_count", e_bool(true)),
                s_assign("repeat", e_binop(e_binop(e_var("repeat"), BinOp::Mul, e_int(10)),
                    BinOp::Add, e_binop(e_call("ord", vec![e_index(e_var("format"), e_var("i"))]), BinOp::Sub, e_int(48)))),
                s_expr(e_post_inc("i")),
            ]),
            s_if(e_binop(
                e_binop(e_var("i"), BinOp::Lt, e_var("length")),
                BinOp::And,
                e_binop(
                    e_binop(e_index(e_var("format"), e_var("i")), BinOp::StrictEq, e_str("*")),
                    BinOp::And,
                    e_not(e_var("has_count")),
                ),
            ), vec![s_assign("star", e_bool(true)), s_expr(e_post_inc("i"))], vec![], None),
            // An omitted count means one repetition; an explicit `0` means none.
            s_if(e_binop(e_not(e_var("star")), BinOp::And, e_not(e_var("has_count"))),
                vec![s_assign("repeat", e_int(1))], vec![], None),
            s_switch(e_var("code"), vec![
                (vec![e_str("H")], hex_case(true)),
                (vec![e_str("h")], hex_case(false)),
                (vec![e_str("a")], string_case("\0")),
                (vec![e_str("A")], string_case(" ")),
                (vec![e_str("Z")], z_case()),
                // `f`/`d` are machine order unless PHP 8.6's modifier overrides it;
                // `e`/`g`/`G` are the explicit little/big-endian double/float forms.
                (vec![e_str("f")], endian_case(float_case(4, false), float_case(4, true))),
                (vec![e_str("g")], float_case(4, true)),
                (vec![e_str("G")], float_case(4, false)),
                (vec![e_str("d")], endian_case(float_case(8, false), float_case(8, true))),
                (vec![e_str("e")], float_case(8, true)),
                (vec![e_str("E")], float_case(8, false)),
                (vec![e_str("c"), e_str("C")], byte_case()),
                // PHP's `s`/`S`/`l`/`L`/`q`/`Q` use machine byte order unless the 8.6
                // modifier overrides it. Every supported target is little-endian;
                // `n`/`N`/`J` are the explicit big-endian forms.
                (vec![e_str("s"), e_str("S")], endian_case(integer_case(2, false), integer_case(2, true))),
                (vec![e_str("n")], integer_case(2, false)),
                (vec![e_str("v")], integer_case(2, true)),
                (vec![e_str("l"), e_str("L")], endian_case(integer_case(4, false), integer_case(4, true))),
                (vec![e_str("i"), e_str("I")], integer_case(4, true)),
                (vec![e_str("N")], integer_case(4, false)),
                (vec![e_str("V")], integer_case(4, true)),
                (vec![e_str("q"), e_str("Q")], endian_case(integer_case(8, false), integer_case(8, true))),
                (vec![e_str("J")], quad_big_endian_case()),
                (vec![e_str("P")], integer_case(8, true)),
                (vec![e_str("X")], {
                    let mut body = vec![
                        s_if(e_var("star"), vec![
                            pack_warning("pack(): Type X: '*' ignored"),
                            s_assign("repeat", e_int(1)),
                        ], vec![], None),
                    ];
                    body.extend(flush_chunks());
                    body.push(s_if(
                        e_binop(e_call("strlen", vec![e_var("out")]), BinOp::Lt, e_var("repeat")),
                        vec![
                            pack_warning("pack(): Type X: outside of string"),
                            s_assign("out", e_str("")),
                        ],
                        vec![],
                        Some(vec![s_assign("out", e_call("substr", vec![
                            e_var("out"),
                            e_int(0),
                            e_binop(e_call("strlen", vec![e_var("out")]), BinOp::Sub, e_var("repeat")),
                        ]))]),
                    ));
                    body.push(s_break(1));
                    body
                }),
                (vec![e_str("x")], vec![
                    s_if(e_var("star"), vec![pack_warning("pack(): Type x: '*' ignored")], vec![], None),
                    append(e_call("str_repeat", vec![e_str("\0"), e_ternary(e_var("star"), e_int(1), e_var("repeat"))])),
                    s_break(1),
                ]),
                (vec![e_str("@")], {
                    let mut body = vec![
                        s_if(e_var("star"), vec![pack_warning("pack(): Type @: '*' ignored"), s_assign("repeat", e_int(1))], vec![], None),
                    ];
                    body.extend(flush_chunks());
                    body.extend([
                    // PHP's `@n` sets the absolute output position. Truncating an already
                    // longer buffer makes the following formats overwrite from `n`, while a
                    // shorter one is zero-filled up to it.
                    s_if(e_binop(e_call("strlen", vec![e_var("out")]), BinOp::Gt, e_var("repeat")),
                        vec![s_assign("out", e_call("substr", vec![
                            e_var("out"), e_int(0), e_var("repeat"),
                        ]))], vec![], None),
                    s_if(e_binop(e_call("strlen", vec![e_var("out")]), BinOp::Lt, e_var("repeat")),
                        vec![append(e_call("str_repeat", vec![e_str("\0"), e_binop(e_var("repeat"),
                            BinOp::Sub, e_call("strlen", vec![e_var("out")]))]))], vec![], None),
                    ]);
                    body.push(s_break(1));
                    body
                }),
            ], Some(vec![
                s_throw(e_new_fq("ValueError", vec![concat(e_str("Type "),
                    concat(e_var("code"), e_str(": unknown format code")))])),
            ])),
        ]),
        s_if(
            e_binop(e_call("count", vec![e_var("values")]), BinOp::Gt, e_var("index")),
            vec![pack_warning_expr(concat(
                e_str("pack(): "),
                concat(
                    e_cast(
                        CastType::String,
                        e_binop(
                            e_call("count", vec![e_var("values")]),
                            BinOp::Sub,
                            e_var("index"),
                        ),
                    ),
                    e_str(" arguments unused"),
                ),
            ))],
            vec![],
            None,
        ),
        s_return(concat(
            e_var("out"),
            e_call("implode", vec![e_str(""), e_var("chunks")]),
        )),
    ];
    function("pack")
        .param("format", TypeExpr::Str)
        .variadic("values", Some(t_mixed()))
        .returns(TypeExpr::Str)
        .body(body)
        .build()
}

/// Returns the synthetic `pack()` and parsed `unpack()` declarations for one profile.
///
/// The parity audit consumes the same AST the compiler injects, so the shared catalog
/// contract and the prelude surface cannot drift.
pub fn pack_declarations_for(php_version: PhpVersion) -> Program {
    let mut declarations = vec![pack_function(php_version)];
    declarations.extend(unpack::declarations(php_version));
    declarations
}

/// Returns the pack family for the compilation's selected PHP profile.
pub fn pack_declarations() -> Program {
    pack_declarations_for(crate::codegen_support::compile_php_version())
}

/// Reports whether the program calls `pack()` or `unpack()` without a global declaration.
///
/// A namespaced `function pack()` is a different symbol, so it must not suppress the global
/// prelude a `\pack()` call (or an unqualified fallback) needs. The same rule applies to
/// `unpack()`.
pub fn program_uses_pack(program: &[Stmt]) -> bool {
    (!crate::opcache_prelude::detect::program_declares_global(program, "pack")
        && crate::opcache_prelude::detect::program_references(program, "pack"))
        || (!crate::opcache_prelude::detect::program_declares_global(program, "unpack")
            && crate::opcache_prelude::detect::program_references(program, "unpack"))
}

/// Prepends the pack family implementations the program actually references.
///
/// `pack()` and `unpack()` are injected independently so a user-declared `unpack()` does
/// not suppress the core `pack()` prelude, and vice versa.
pub fn inject_if_used(program: Program, used: bool) -> Program {
    if !used {
        return program;
    }
    let php_version = crate::codegen_support::compile_php_version();
    let mut declarations = Vec::new();
    if !crate::opcache_prelude::detect::program_declares_global(&program, "pack")
        && crate::opcache_prelude::detect::program_references(&program, "pack")
    {
        declarations.push(pack_function(php_version));
    }
    if !crate::opcache_prelude::detect::program_declares_global(&program, "unpack")
        && crate::opcache_prelude::detect::program_references(&program, "unpack")
    {
        declarations.extend(unpack::declarations(php_version));
    }
    if declarations.is_empty() {
        return program;
    }
    declarations.extend(program);
    declarations
}
