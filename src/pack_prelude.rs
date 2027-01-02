//! Purpose:
//! Injects PHP's `pack()` implemented with synthetic AST builders when a program references it.
//!
//! Called from:
//! - `crate::pipeline::compile()` before name resolution.
//!
//! Key details:
//! - A user declaration of `pack` always wins; the prelude is never injected then.
//! - The injection decision is taken before the Composer autoload pass loads vendor class
//!   files, so a `pack()` call that lives only in an autoloaded file is invisible to the
//!   entry-program scan: `crate::autoload::prelude_probe` scans that closure for
//!   [`PROBED_FUNCTIONS`] beforehand and its facts are folded into [`program_uses_pack`],
//!   exactly as the OPcache and version preludes do for their own names.
//! - The function is built from typed AST nodes, never parsed from PHP source, so every
//!   operand follows the ordinary checker, EIR lowering, and runtime without a backend path.
//! - Hex, string-padding, integer, float, pad/back-up, and repeat formats are implemented.
//!   Floats expose the interpreter's native IEEE-754 representation through `ptr()` so the
//!   emitted bytes match PHP on every supported target.

pub use crate::autoload::prelude_probe::AutoloadedFunctions;
use crate::parser::ast::{BinOp, CastType, Expr, Program, Stmt, TypeExpr};
use crate::synthetic_class::*;

/// Every function this prelude injects per name, which `crate::autoload::prelude_probe` also
/// looks for in the autoload closure: a Composer class that alone calls `pack()` is loaded
/// only after the injection decision, which the entry program alone cannot see.
pub(crate) const PROBED_FUNCTIONS: &[&str] = &["pack"];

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

/// Returns whether `$name` equals one of the given single-character format codes.
fn code_in(name: &str, codes: &str) -> Expr {
    e_call("str_contains", vec![e_str(codes), e_var(name)])
}

/// Builds php-src's first pass over the format.
///
/// php-src parses every code and its count before encoding anything. This pass emits the
/// `'*' ignored` warnings, raises every unknown-code and missing-argument ValueError, and
/// reports `arguments unused`, so all of them precede the encoding diagnostics (`illegal hex
/// digit`, `outside of string`, ...) and a failing later code suppresses earlier encoding.
fn validation_pass() -> Vec<Stmt> {
    let at_format_digit = e_binop(
        e_binop(e_var("validate"), BinOp::Lt, e_var("format_length")),
        BinOp::And,
        e_binop(
            e_binop(e_index(e_var("format"), e_var("validate")), BinOp::GtEq, e_str("0")),
            BinOp::And,
            e_binop(e_index(e_var("format"), e_var("validate")), BinOp::LtEq, e_str("9")),
        ),
    );
    let value_error = |suffix: &str| {
        s_throw(e_new_fq("ValueError", vec![concat(
            e_str("Type "),
            concat(e_var("validate_code"), e_str(suffix)),
        )]))
    };
    let consumed = e_binop(e_var("validate_index"), BinOp::Add, e_var("validate_repeat"));
    vec![
        s_assign("validate", e_int(0)),
        s_assign("validate_index", e_int(0)),
        s_assign("validate_values", e_call("count", vec![e_var("values")])),
        s_while(e_binop(e_var("validate"), BinOp::Lt, e_var("format_length")), vec![
            s_assign("validate_code", e_index(e_var("format"), e_var("validate"))),
            s_expr(e_post_inc("validate")),
            s_assign("validate_star", e_bool(false)),
            s_assign("validate_repeat", e_int(1)),
            s_if(
                e_binop(
                    e_binop(e_var("validate"), BinOp::Lt, e_var("format_length")),
                    BinOp::And,
                    e_binop(e_index(e_var("format"), e_var("validate")), BinOp::StrictEq, e_str("*")),
                ),
                vec![s_assign("validate_star", e_bool(true)), s_expr(e_post_inc("validate"))],
                vec![],
                Some(vec![s_if(at_format_digit.clone(), vec![
                    s_assign("validate_repeat", e_int(0)),
                    s_while(at_format_digit, vec![
                        s_assign("validate_repeat", e_binop(
                            e_binop(e_var("validate_repeat"), BinOp::Mul, e_int(10)),
                            BinOp::Add,
                            e_binop(e_call("ord", vec![e_index(e_var("format"), e_var("validate"))]), BinOp::Sub, e_int(48)),
                        )),
                        s_expr(e_post_inc("validate")),
                    ]),
                ], vec![], None)]),
            ),
            s_if(
                code_in("validate_code", "xX@"),
                vec![s_if(e_var("validate_star"), vec![pack_warning_expr(concat(
                    e_str("pack(): Type "),
                    concat(e_var("validate_code"), e_str(": '*' ignored")),
                ))], vec![], None)],
                vec![(
                    code_in("validate_code", "aAZhH"),
                    vec![
                        s_if(
                            e_binop(e_var("validate_index"), BinOp::GtEq, e_var("validate_values")),
                            vec![value_error(": not enough arguments")],
                            vec![],
                            None,
                        ),
                        s_expr(e_post_inc("validate_index")),
                    ],
                ), (
                    code_in("validate_code", "qQJPcCsSiIlLnNvVfgGdeE"),
                    vec![
                        s_if(e_var("validate_star"), vec![s_assign(
                            "validate_repeat",
                            e_binop(e_var("validate_values"), BinOp::Sub, e_var("validate_index")),
                        )], vec![], None),
                        s_if(
                            e_binop(consumed.clone(), BinOp::Gt, e_var("validate_values")),
                            vec![value_error(": too few arguments")],
                            vec![],
                            None,
                        ),
                        s_assign("validate_index", consumed),
                    ],
                )],
                Some(vec![value_error(": unknown format code")]),
            ),
        ]),
        s_if(
            e_binop(e_var("validate_values"), BinOp::Gt, e_var("validate_index")),
            vec![pack_warning_expr(concat(
                e_str("pack(): "),
                concat(
                    e_cast(
                        CastType::String,
                        e_binop(e_var("validate_values"), BinOp::Sub, e_var("validate_index")),
                    ),
                    e_str(" arguments unused"),
                ),
            ))],
            vec![],
            None,
        ),
    ]
}

/// Builds the `pack()` function declaration.
fn pack_function() -> Stmt {
    let digit_condition = e_binop(
        e_binop(e_var("i"), BinOp::Lt, e_var("length")),
        BinOp::And,
        e_binop(
            e_binop(e_index(e_var("format"), e_var("i")), BinOp::GtEq, e_str("0")),
            BinOp::And,
            e_binop(e_index(e_var("format"), e_var("i")), BinOp::LtEq, e_str("9")),
        ),
    );
    let mut body = vec![
        s_assign("out", e_str("")),
        s_assign("format_length", e_call("strlen", vec![e_var("format")])),
    ];
    body.extend(validation_pass());
    body.extend([
        s_assign("chunks", e_array(vec![])),
        s_assign("index", e_int(0)),
        s_assign("length", e_call("strlen", vec![e_var("format")])),
        s_assign("i", e_int(0)),
        s_while(e_binop(e_var("i"), BinOp::Lt, e_var("length")), vec![
            s_assign("code", e_index(e_var("format"), e_var("i"))),
            s_expr(e_post_inc("i")),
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
                // `f`/`d` are machine order (little-endian on every supported target);
                // `e`/`g`/`G` are the explicit little/big-endian double/float forms.
                (vec![e_str("f"), e_str("g")], float_case(4, true)),
                (vec![e_str("G")], float_case(4, false)),
                (vec![e_str("d"), e_str("e")], float_case(8, true)),
                (vec![e_str("E")], float_case(8, false)),
                (vec![e_str("c"), e_str("C")], byte_case()),
                // PHP's `s`/`S`/`l`/`L`/`q`/`Q` use machine byte order. Every supported
                // target is little-endian; `n`/`N`/`J` are the explicit big-endian forms.
                (vec![e_str("s"), e_str("S")], integer_case(2, true)),
                (vec![e_str("n")], integer_case(2, false)),
                (vec![e_str("v")], integer_case(2, true)),
                (vec![e_str("l"), e_str("L"), e_str("i"), e_str("I")], integer_case(4, true)),
                (vec![e_str("N")], integer_case(4, false)),
                (vec![e_str("V")], integer_case(4, true)),
                (vec![e_str("q"), e_str("Q")], integer_case(8, true)),
                (vec![e_str("J")], quad_big_endian_case()),
                (vec![e_str("P")], integer_case(8, true)),
                (vec![e_str("X")], {
                    let mut body = vec![
                        s_if(e_var("star"), vec![s_assign("repeat", e_int(1))], vec![], None),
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
                    append(e_call("str_repeat", vec![e_str("\0"), e_ternary(e_var("star"), e_int(1), e_var("repeat"))])),
                    s_break(1),
                ]),
                (vec![e_str("@")], {
                    let mut body = vec![
                        s_if(e_var("star"), vec![s_assign("repeat", e_int(1))], vec![], None),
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
        s_return(concat(
            e_var("out"),
            e_call("implode", vec![e_str(""), e_var("chunks")]),
        )),
    ]);
    function("pack")
        .param("format", TypeExpr::Str)
        .variadic("values", Some(t_mixed()))
        .returns(TypeExpr::Str)
        .body(body)
        .build()
}

/// Returns the synthetic `pack()` declaration the pipeline injects.
///
/// The parity audit consumes the same AST the compiler injects, so the shared catalog
/// contract and the prelude surface cannot drift.
pub fn pack_declarations() -> Program {
    vec![pack_function()]
}

/// Reports whether the program calls `pack()` without declaring a global implementation.
///
/// A namespaced `function pack()` is a different symbol, so it must not suppress the global
/// prelude a `\pack()` call (or an unqualified fallback) needs. `autoloaded` describes the
/// autoload closure (`crate::autoload::prelude_probe`): a Composer class file that alone
/// calls `pack()` is loaded only after this decision, so its reference counts exactly like
/// one in the entry program, and a global `pack` one of its files declares wins like one
/// declared in the entry program. Callers without an autoload closure pass
/// `&AutoloadedFunctions::default()`.
pub fn program_uses_pack(program: &[Stmt], autoloaded: &AutoloadedFunctions) -> bool {
    (autoloaded.references("pack")
        || crate::opcache_prelude::detect::program_references(program, "pack"))
        && !autoloaded.declares("pack")
        && !crate::opcache_prelude::detect::program_declares_global(program, "pack")
}

/// Prepends the `pack()` implementation when the program references it.
pub fn inject_if_used(program: Program, used: bool) -> Program {
    if !used {
        return program;
    }
    let mut declarations = vec![pack_function()];
    declarations.extend(program);
    declarations
}
