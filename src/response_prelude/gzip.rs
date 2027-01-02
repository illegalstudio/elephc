//! Purpose:
//! Builds the injected `ob_gzhandler()`, the output handler that compresses a response.
//!
//! Called from:
//! - `super::response_declarations()`.
//!
//! Key details:
//! - It follows `php_zlib_output_handler()` of php-src's `ext/zlib/zlib.c`: the encoding comes
//!   from `Accept-Encoding`, `gzip` before `deflate`, and the headers are added by the first call
//!   that does not discard its output, after which the buffer can no longer be cleaned or removed.
//! - Each flush sends one part that ends on a byte boundary, so the client can decode it at once.
//!   A buffer written because it is full waits until `PART_BYTES` are pending, as in zlib's own
//!   buffering, and is then sent as such a part.
//! - The checksum that closes the stream is kept up to date by each part, so nothing that was sent
//!   is kept: a page sent in many parts needs the memory of its largest part, and one that fills a
//!   buffer with a chunk size needs that size and `PART_BYTES`.
//! - State lives in static locals, which every `PHP_OUTPUT_HANDLER_START` call resets: one worker
//!   serves many requests.

use crate::parser::ast::{BinOp, CastType, Expr, Stmt, TypeExpr};
use crate::synthetic_class::{
    e_binop, e_bool, e_call, e_cast, e_concat, e_concat_all, e_index, e_int, e_neg, e_new_fq,
    e_not, e_null, e_null_coalesce, e_str, e_ternary, e_var, function, s_assign, s_expr, s_for,
    s_if, s_return, s_static, s_throw, t_mixed, t_nullable, t_union,
};
use crate::web_prelude::PhpVersion;

/// `PHP_OUTPUT_HANDLER_START`.
const START: i64 = 1;
/// `PHP_OUTPUT_HANDLER_CLEAN`.
const CLEAN: i64 = 2;
/// `PHP_OUTPUT_HANDLER_FLUSH`.
const FLUSH: i64 = 4;
/// `PHP_OUTPUT_HANDLER_FINAL`.
const FINAL: i64 = 8;

/// Uncompressed bytes that may wait for a flush: zlib's window, beyond which waiting longer does
/// not compress better.
const PART_BYTES: i64 = 32768;

/// Tests `($flags & mask) === expected`.
fn flags_are(mask: i64, expected: i64) -> Expr {
    e_binop(
        e_binop(e_var("flags"), BinOp::BitAnd, e_int(mask)),
        BinOp::StrictEq,
        e_int(expected),
    )
}

/// Builds `if (condition) { body }`.
fn when(condition: Expr, body: Vec<Stmt>) -> Stmt {
    s_if(condition, body, vec![], None)
}

/// Adds one `Vary: Accept-Encoding` header beside the ones the script set.
fn add_vary() -> Stmt {
    s_expr(e_call("header", vec![e_str("Vary: Accept-Encoding"), e_bool(false)]))
}

/// Spells the low 32 bits of `$variable` as four little-endian bytes.
fn little_endian_32(variable: &str) -> Vec<Expr> {
    (0..4)
        .map(|byte| {
            let shifted = e_binop(e_var(variable), BinOp::ShiftRight, e_int(8 * byte));
            e_call("chr", vec![e_binop(shifted, BinOp::BitAnd, e_int(255))])
        })
        .collect()
}

/// Concatenates single bytes.
fn bytes(values: &[i64]) -> Expr {
    e_concat_all(values.iter().map(|value| e_call("chr", vec![e_int(*value)])).collect())
}

/// Tests whether the client gets the zlib format instead of the gzip one.
fn is_deflate() -> Expr {
    e_binop(e_var("encoding"), BinOp::StrictEq, e_str("deflate"))
}

/// Builds the start of the stream the first time output is sent: zlib's two header bytes, or
/// gzip's ten.
fn open_stream() -> Stmt {
    when(
        e_not(e_var("opened")),
        vec![
            s_assign("opened", e_bool(true)),
            s_assign(
                "sent",
                e_ternary(
                    is_deflate(),
                    bytes(&[0x78, 0x9c]),
                    bytes(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3]),
                ),
            ),
        ],
    )
}

/// Modulus of the Adler-32 checksum.
const ADLER_MODULUS: i64 = 65521;

/// Adds the bytes of `$pending` to the checksum of the stream.
///
/// Neither `crc32()` nor `gzcompress()` can go on from an earlier checksum, so:
/// - for gzip, `$pending` is hashed behind the four bytes whose own CRC-32 is `$crc`, which leaves
///   the hash in the state it had after everything already sent. Those bytes are found by running
///   the CRC register backwards over 32 bits;
/// - for zlib, the Adler-32 of `$pending` alone is the end of `gzcompress($pending, 0)`, and the
///   two sums of `$adler_a` and `$adler_b` extend by plain modular additions.
fn add_to_checksum() -> Stmt {
    let add = |left: Expr, right: Expr| e_binop(left, BinOp::Add, right);
    let modulo = |value: Expr| e_binop(value, BinOp::Mod, e_int(ADLER_MODULUS));
    let sum_at = |at: i64| {
        let byte = |offset: i64| {
            e_call("ord", vec![e_call("substr", vec![e_var("tail"), e_int(at + offset), e_int(1)])])
        };
        add(e_binop(byte(0), BinOp::Mul, e_int(256)), byte(1))
    };
    let zlib = vec![
        s_assign(
            "tail",
            e_call(
                "substr",
                vec![e_call("gzcompress", vec![e_var("pending"), e_int(0)]), e_neg(e_int(4))],
            ),
        ),
        s_assign("size", modulo(e_call("strlen", vec![e_var("pending")]))),
        // Each of the new bytes adds the earlier `a - 1` once more to the second sum.
        s_assign(
            "adler_b",
            modulo(add(
                add(e_var("adler_b"), sum_at(0)),
                e_binop(
                    e_var("size"),
                    BinOp::Mul,
                    add(e_var("adler_a"), e_int(ADLER_MODULUS - 1)),
                ),
            )),
        ),
        s_assign(
            "adler_a",
            modulo(add(add(e_var("adler_a"), sum_at(2)), e_int(ADLER_MODULUS - 1))),
        ),
    ];
    let xor = |value: Expr, mask: i64| e_binop(value, BinOp::BitXor, e_int(mask));
    let doubled = |value: Expr| e_binop(value, BinOp::Mul, e_int(2));
    let mut prefixed = little_endian_32("register");
    prefixed.push(e_var("pending"));
    let gzip = vec![
        s_assign("register", xor(e_var("crc"), 0xFFFF_FFFF)),
        s_for(
            Some(s_assign("bit", e_int(0))),
            Some(e_binop(e_var("bit"), BinOp::Lt, e_int(32))),
            Some(s_assign("bit", add(e_var("bit"), e_int(1)))),
            vec![s_assign(
                "register",
                e_ternary(
                    e_binop(e_var("register"), BinOp::GtEq, e_int(0x8000_0000)),
                    add(doubled(xor(e_var("register"), 0xEDB8_8320)), e_int(1)),
                    doubled(e_var("register")),
                ),
            )],
        ),
        s_assign("register", xor(e_var("register"), 0xFFFF_FFFF)),
        s_assign("crc", e_call("crc32", vec![e_concat_all(prefixed)])),
        s_assign("length", add(e_var("length"), e_call("strlen", vec![e_var("pending")]))),
    ];
    s_if(is_deflate(), zlib, vec![], Some(gzip))
}

/// Spells the low 16 bits of `$variable` as two big-endian bytes.
fn big_endian_16(variable: &str) -> Vec<Expr> {
    [8, 0]
        .map(|shift| {
            let shifted = e_binop(e_var(variable), BinOp::ShiftRight, e_int(shift));
            e_call("chr", vec![e_binop(shifted, BinOp::BitAnd, e_int(255))])
        })
        .into()
}

/// Builds the last part of the stream and the checksum that ends it.
fn close_stream() -> Vec<Stmt> {
    let mut gzip_trailer = vec![e_var("sent")];
    gzip_trailer.extend(little_endian_32("crc"));
    gzip_trailer.extend(little_endian_32("length"));
    // The zlib format ends with an Adler-32 checksum, high sum first.
    let mut zlib_trailer = vec![e_var("sent")];
    zlib_trailer.extend(big_endian_16("adler_b"));
    zlib_trailer.extend(big_endian_16("adler_a"));
    vec![
        s_assign(
            "sent",
            e_concat(e_var("sent"), e_call("gzdeflate", vec![e_var("pending")])),
        ),
        s_if(
            is_deflate(),
            vec![s_assign("sent", e_concat_all(zlib_trailer))],
            vec![],
            Some(vec![s_assign("sent", e_concat_all(gzip_trailer))]),
        ),
        s_assign("pending", e_str("")),
        s_return(e_var("sent")),
    ]
}

/// Reads the encoding the client accepts when a buffer starts, and resets the handler's state.
fn start_buffer() -> Stmt {
    let accepts = |name: &str| e_call("str_contains", vec![e_var("accepted"), e_str(name)]);
    when(
        flags_are(START, START),
        vec![
            s_assign("pending", e_str("")),
            s_assign("crc", e_int(0)),
            s_assign("length", e_int(0)),
            s_assign("adler_a", e_int(1)),
            s_assign("adler_b", e_int(0)),
            s_assign("announced", e_bool(false)),
            s_assign("opened", e_bool(false)),
            s_assign(
                "accepted",
                e_cast(
                    CastType::String,
                    e_null_coalesce(
                        e_index(e_var("_SERVER"), e_str("HTTP_ACCEPT_ENCODING")),
                        e_str(""),
                    ),
                ),
            ),
            s_assign(
                "encoding",
                e_ternary(
                    accepts("gzip"),
                    e_str("gzip"),
                    e_ternary(accepts("deflate"), e_str("deflate"), e_str("")),
                ),
            ),
            // An uncompressed page still varies, unless the whole buffer is thrown away.
            when(
                e_binop(
                    e_binop(e_var("encoding"), BinOp::StrictEq, e_str("")),
                    BinOp::And,
                    e_binop(e_var("flags"), BinOp::StrictNotEq, e_int(START | CLEAN | FINAL)),
                ),
                vec![add_vary()],
            ),
        ],
    )
}

/// Adds the encoding headers once, or gives up when the headers are already sent.
fn announce_encoding() -> Stmt {
    when(
        e_binop(
            e_not(e_var("announced")),
            BinOp::And,
            e_binop(
                flags_are(CLEAN, 0),
                BinOp::Or,
                flags_are(START | FINAL, START),
            ),
        ),
        vec![
            when(
                e_call("__elephc_headers_sent", vec![]),
                vec![s_assign("encoding", e_str("")), s_return(e_bool(false))],
            ),
            s_expr(e_call(
                "header",
                vec![e_concat(e_str("Content-Encoding: "), e_var("encoding"))],
            )),
            add_vary(),
            s_expr(e_call("__elephc_ob_compression_started", vec![])),
            s_assign("announced", e_bool(true)),
        ],
    )
}

/// The `string|false` that `ob_gzhandler()` returns.
pub(super) fn return_type() -> TypeExpr {
    t_union(vec![TypeExpr::Str, TypeExpr::False])
}

/// Turns a `null` argument into `default` as PHP's coercive mode does for an internal function,
/// deprecated since 8.1.
fn accept_null(position: u8, name: &str, php_type: &str, default: Expr, php_version: PhpVersion) -> Stmt {
    let mut fallback = Vec::new();
    if php_version >= PhpVersion::Php81 {
        let message = format!(
            "ob_gzhandler(): Passing null to parameter #{position} (${name}) of type {php_type} is deprecated",
        );
        fallback.push(s_expr(e_call("__elephc_builtin_deprecated", vec![e_str(&message)])));
    }
    fallback.push(s_assign(name, default));
    when(e_binop(e_var(name), BinOp::StrictEq, e_null()), fallback)
}

/// Declares the strict_types entry point of `ob_gzhandler()`, which refuses every other type,
/// `null` included, before the handler runs.
pub(super) fn strict_decl(wrapper: &str) -> Stmt {
    let refuse = |position: u8, name: &str, php_type: &str, predicate: &str| {
        let value = || e_var(name);
        // PHP names a refused boolean by its value.
        let given = e_ternary(
            e_call("is_bool", vec![value()]),
            e_ternary(value(), e_str("true"), e_str("false")),
            e_call("get_debug_type", vec![value()]),
        );
        let message = format!("ob_gzhandler(): Argument #{position} (${name}) must be of type {php_type}, ");
        when(
            e_not(e_call(predicate, vec![value()])),
            vec![s_throw(e_new_fq(
                "TypeError",
                vec![e_concat_all(vec![e_str(&message), given, e_str(" given")])],
            ))],
        )
    };
    function(wrapper)
        .param("data", t_mixed())
        .param("flags", t_mixed())
        .returns(return_type())
        .body(vec![
            super::refuse_extra_arguments("ob_gzhandler", "exactly", 2),
            refuse(1, "data", "string", "is_string"),
            refuse(2, "flags", "int", "is_int"),
            s_return(e_call("ob_gzhandler", vec![e_var("data"), e_var("flags")])),
        ])
        .build()
}

/// Declares `ob_gzhandler()`.
pub(super) fn ob_gzhandler_decl(php_version: PhpVersion) -> Stmt {
    let mut body = vec![
        s_static("pending", e_str("")),
        s_static("crc", e_int(0)),
        s_static("length", e_int(0)),
        s_static("adler_a", e_int(1)),
        s_static("adler_b", e_int(0)),
        s_static("opened", e_bool(false)),
        s_static("encoding", e_str("")),
        s_static("announced", e_bool(false)),
        start_buffer(),
        when(
            e_binop(e_var("encoding"), BinOp::StrictEq, e_str("")),
            vec![s_return(e_bool(false))],
        ),
        announce_encoding(),
        when(
            flags_are(CLEAN, CLEAN),
            vec![s_assign("pending", e_str("")), s_return(e_str(""))],
        ),
        s_assign("pending", e_concat(e_var("pending"), e_var("data"))),
        when(
            e_binop(
                flags_are(FLUSH | FINAL, 0),
                BinOp::And,
                e_binop(
                    e_call("strlen", vec![e_var("pending")]),
                    BinOp::Lt,
                    e_int(PART_BYTES),
                ),
            ),
            vec![s_return(e_str(""))],
        ),
        add_to_checksum(),
        s_assign("sent", e_str("")),
        open_stream(),
        when(
            flags_are(FINAL, 0),
            vec![
                s_assign(
                    "sent",
                    e_concat(
                        e_var("sent"),
                        e_call("__elephc_deflate_sync", vec![e_var("pending")]),
                    ),
                ),
                s_assign("pending", e_str("")),
                s_return(e_var("sent")),
            ],
        ),
    ];
    body.extend(close_stream());
    body.insert(0, super::refuse_extra_arguments("ob_gzhandler", "exactly", 2));
    body.insert(1, accept_null(1, "data", "string", e_str(""), php_version));
    body.insert(2, accept_null(2, "flags", "int", e_int(0), php_version));
    function("ob_gzhandler")
        .param("data", t_nullable(TypeExpr::Str))
        .param("flags", t_nullable(TypeExpr::Int))
        .returns(return_type())
        .body(body)
        .build()
}
