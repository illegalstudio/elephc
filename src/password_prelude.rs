//! Purpose:
//! Injects PHP's core `password_*` API as synthetic AST declarations over the
//! `elephc_password` bcrypt bridge, with Argon2 delegated to sodium-gated helpers.
//!
//! Called from:
//! - `crate::pipeline::compile()` after include resolution and before name resolution.
//! - The codegen test harness through the same pipeline.
//!
//! Key details:
//! - Bcrypt and `PASSWORD_DEFAULT` work without libsodium. Argon2i/Argon2id use the
//!   core bridge's Rust Argon2 provider, gated by the sodium prelude's availability marker
//!   so the surface matches PHP's build-time Argon2 availability.
//! - A bcrypt-only program never declares, links or requires the sodium bridge.
//! - Everything here is built with `crate::synthetic_class` nodes; no PHP source is parsed.

mod detect;

use crate::parser::ast::{BinOp, CType, Expr, Program, Stmt, TypeExpr};
use crate::sodium_prelude::dsl::*;
use crate::synthetic_class::*;

pub(crate) use detect::program_uses_password;

/// Injects the core password surface when the program references it or `--with-password` forces it.
pub fn inject_if_used(
    mut program: Program,
    force: bool,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    if !force && !detect::program_uses_password(&program) {
        return program;
    }
    let mut declarations = declarations();
    inventory.record_program("password", &declarations);
    declarations.append(&mut program);
    declarations
}

/// Builds every declaration the core password surface contributes.
pub(crate) fn declarations() -> Vec<Stmt> {
    let mut program = extern_declarations();
    program.extend(constant_declarations());
    program.push(identify_helper());
    program.push(argon2_params_helper());
    program.extend([algos(), hash(), verify(), get_info(), needs_rehash()]);
    program
}

/// The bcrypt bridge entry points.
fn extern_declarations() -> Vec<Stmt> {
    vec![
        extern_fn("elephc_password_hash_bcrypt", "elephc_password")
            .param("password", CType::Str)
            .param("cost", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_password_verify_bcrypt", "elephc_password")
            .param("password", CType::Str)
            .param("hash", CType::Str)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_password_bcrypt_needs_rehash", "elephc_password")
            .param("hash", CType::Str)
            .param("cost", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_password_hash_argon2", "elephc_password")
            .param("password", CType::Str)
            .param("algorithm", CType::Int)
            .param("memory_cost", CType::Int)
            .param("time_cost", CType::Int)
            .param("threads", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_password_verify_argon2", "elephc_password")
            .param("password", CType::Str)
            .param("hash", CType::Str)
            .returns(CType::Str)
            .build(),
    ]
}

/// The core password constants, available without libsodium.
fn constant_declarations() -> Vec<Stmt> {
    vec![
        s_const("PASSWORD_DEFAULT", e_str("2y")),
        s_const("PASSWORD_BCRYPT", e_str("2y")),
        s_const("PASSWORD_BCRYPT_DEFAULT_COST", e_int(12)),
    ]
}

/// `password_algos(): array`
fn algos() -> Stmt {
    function("password_algos")
        .returns(t_array())
        .body(vec![
            if_then(
                call("defined", vec![s("__ELEPHC_SODIUM_PASSWORD")]),
                vec![ret(array(vec![s("2y"), s("argon2i"), s("argon2id")]))],
            ),
            ret(array(vec![s("2y")])),
        ])
        .build()
}

/// `string|int|null` for the password algorithm selector.
fn algo_type() -> TypeExpr {
    t_union(vec![
        TypeExpr::Str,
        TypeExpr::Int,
        TypeExpr::Named(crate::names::Name::unqualified("null")),
    ])
}

/// Returns `substr($value, $start, $length)`.
fn substr_expr(value: Expr, start: Expr, length: Expr) -> Expr {
    call("substr", vec![value, start, length])
}

/// Normalizes a string/int/null algorithm selector into `$algo_name`.
fn normalize_algo() -> Vec<Stmt> {
    vec![
        assign("algo_name", v("algo")),
        if_then(
            call("is_int", vec![v("algo_name")]),
            vec![
                if_then(
                    or(
                        bin(v("algo_name"), BinOp::StrictEq, i(0)),
                        bin(v("algo_name"), BinOp::StrictEq, i(1)),
                    ),
                    vec![assign("algo_name", s("2y"))],
                ),
                if_then(
                    bin(v("algo_name"), BinOp::StrictEq, i(2)),
                    vec![assign("algo_name", s("argon2i"))],
                ),
                if_then(
                    bin(v("algo_name"), BinOp::StrictEq, i(3)),
                    vec![assign("algo_name", s("argon2id"))],
                ),
            ],
        ),
        if_then(
            call("is_null", vec![v("algo_name")]),
            vec![assign("algo_name", s("2y"))],
        ),
    ]
}

/// One option read, preserving PHP's `zval_get_long(null) == 0` behavior.
fn option(name: &str, default: i64) -> Expr {
    e_ternary(
        call("array_key_exists", vec![s(name), v("options")]),
        index(v("options"), s(name)),
        i(default),
    )
}

/// `throw new ValueError(...)` for an unknown algorithm selector.
fn invalid_algo() -> Stmt {
    throw_new(
        "ValueError",
        s("password_hash(): Argument #2 ($algo) must be a valid password hashing algorithm"),
    )
}

/// Returns whether the algorithm is Argon2.
fn is_argon2() -> Expr {
    or(
        bin(v("algo_name"), BinOp::StrictEq, s("argon2i")),
        bin(v("algo_name"), BinOp::StrictEq, s("argon2id")),
    )
}

/// `password_hash(string $password, string|int|null $algo, array $options = []): string`
fn hash() -> Stmt {
    let mut body = normalize_algo();
    body.extend([
        if_then(
            bin(v("algo_name"), BinOp::StrictEq, s("2y")),
            bcrypt_body(),
        ),
        if_then(is_argon2(), argon2_branch()),
        if_then(
            not(or(
                bin(v("algo_name"), BinOp::StrictEq, s("2y")),
                is_argon2(),
            )),
            vec![invalid_algo()],
        ),
        ret(s("")),
    ]);
    function("password_hash")
        .param("password", TypeExpr::Str)
        .param("algo", algo_type())
        .param_default("options", t_array(), e_array(Vec::new()))
        .returns(TypeExpr::Str)
        .body(body)
        .build()
}

/// The guarded Argon2 branch of `password_hash`.
fn argon2_branch() -> Vec<Stmt> {
    let mut branch = vec![if_then(
        not(call("defined", vec![s("__ELEPHC_SODIUM_PASSWORD")])),
        vec![invalid_algo()],
    )];
    branch.extend(argon2_hash_body());
    branch
}

/// The Argon2i/Argon2id branch of `password_hash`.
fn argon2_hash_body() -> Vec<Stmt> {
    vec![
        if_then(
            bin(call("strlen", vec![v("password")]), BinOp::GtEq, i(0xffff_ffff)),
            vec![throw_new("ValueError", s("Password is too long"))],
        ),
        salt_ignored_warning(),
        assign("memory", as_int(option("memory_cost", 65536))),
        assign("time", as_int(option("time_cost", 4))),
        assign("threads", as_int(option("threads", 1))),
        if_then(
            or(
                bin(v("memory"), BinOp::Lt, i(8)),
                bin(v("memory"), BinOp::Gt, i(4_294_967_295)),
            ),
            vec![throw_new(
                "ValueError",
                s("Memory cost is outside of allowed memory range"),
            )],
        ),
        if_then(
            or(
                bin(v("time"), BinOp::Lt, i(1)),
                bin(v("time"), BinOp::Gt, i(4_294_967_295)),
            ),
            vec![throw_new(
                "ValueError",
                s("Time cost is outside of allowed time range"),
            )],
        ),
        if_then(
            or(
                bin(v("threads"), BinOp::Lt, i(1)),
                bin(v("threads"), BinOp::Gt, i(0x00ff_ffff)),
            ),
            vec![throw_new("ValueError", s("Invalid number of threads"))],
        ),
        assign(
            "packet",
            call(
                "elephc_password_hash_argon2",
                vec![
                    call("bin2hex", vec![v("password")]),
                    e_ternary(
                        bin(v("algo_name"), BinOp::StrictEq, s("argon2i")),
                        i(1),
                        i(2),
                    ),
                    v("memory"),
                    v("time"),
                    v("threads"),
                ],
            ),
        ),
        if_then(
            bin(index(v("packet"), i(0)), BinOp::StrictNotEq, s("O")),
            vec![throw_new(
                "Error",
                s("Password hashing failed for unknown reason"),
            )],
        ),
        ret(call(
            "hex2bin",
            vec![call("substr", vec![v("packet"), i(1)])],
        )),
    ]
}

/// The `PASSWORD_BCRYPT` branch of `password_hash`.
fn bcrypt_body() -> Vec<Stmt> {
    vec![
        salt_ignored_warning(),
        assign("cost", as_int(option("cost", 12))),
        if_then(
            bin(
                call("strpos", vec![v("password"), s("\0")]),
                BinOp::StrictNotEq,
                e_bool(false),
            ),
            vec![throw_new(
                "ValueError",
                s("Bcrypt password must not contain null character"),
            )],
        ),
        if_then(
            or(bin(v("cost"), BinOp::Lt, i(4)), bin(v("cost"), BinOp::Gt, i(31))),
            vec![throw_new(
                "ValueError",
                concat(
                    s("Invalid bcrypt cost parameter specified: "),
                    as_str(v("cost")),
                ),
            )],
        ),
        assign(
            "packet",
            call(
                "elephc_password_hash_bcrypt",
                vec![call("bin2hex", vec![v("password")]), v("cost")],
            ),
        ),
        if_then(
            bin(index(v("packet"), i(0)), BinOp::StrictNotEq, s("O")),
            vec![throw_new(
                "Error",
                s("Password hashing failed for unknown reason"),
            )],
        ),
        ret(call(
            "hex2bin",
            vec![call("substr", vec![v("packet"), i(1)])],
        )),
    ]
}

/// Emits PHP 8.5's warning when `password_hash()` receives the removed `salt` option.
fn salt_ignored_warning() -> Stmt {
    if_then(
        call("array_key_exists", vec![s("salt"), v("options")]),
        vec![expr(call(
            "__elephc_builtin_warning",
            vec![s(
                "password_hash(): The \"salt\" option has been ignored, since providing a custom salt is no longer supported",
            )],
        ))],
    )
}

/// `password_verify(string $password, string $hash): bool`
fn verify() -> Stmt {
    function("password_verify")
        .param("password", TypeExpr::Str)
        .param("hash", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            if_then(
                or(
                    bin(call("strlen", vec![v("password")]), BinOp::GtEq, i(0xffff_ffff)),
                    bin(call("strlen", vec![v("hash")]), BinOp::GtEq, i(0xffff_ffff)),
                ),
                vec![ret(e_bool(false))],
            ),
            assign(
                "algo_name",
                call("__elephc_password_identify", vec![v("hash")]),
            ),
            if_then(
                bin(v("algo_name"), BinOp::StrictEq, s("2y")),
                vec![
                    assign(
                        "packet",
                        call(
                            "elephc_password_verify_bcrypt",
                            vec![
                                call("bin2hex", vec![v("password")]),
                                call("bin2hex", vec![v("hash")]),
                            ],
                        ),
                    ),
                    if_then(
                        bin(index(v("packet"), i(0)), BinOp::StrictEq, s("M")),
                        vec![ret(bin(
                            as_int(call("substr", vec![v("packet"), i(1)])),
                            BinOp::StrictNotEq,
                            i(0),
                        ))],
                    ),
                    ret(e_bool(false)),
                ],
            ),
            if_then(
                and(
                    is_argon2(),
                    call("defined", vec![s("__ELEPHC_SODIUM_PASSWORD")]),
                ),
                vec![
                    assign(
                        "packet",
                        call(
                            "elephc_password_verify_argon2",
                            vec![
                                call("bin2hex", vec![v("password")]),
                                call("bin2hex", vec![v("hash")]),
                            ],
                        ),
                    ),
                    ret(bin(
                        as_int(call("substr", vec![v("packet"), i(1)])),
                        BinOp::StrictNotEq,
                        i(0),
                    )),
                ],
            ),
            ret(e_bool(false)),
        ])
        .build()
}

/// Returns the bcrypt cost php-src's `sscanf("$2y$%ld$")` reads, keeping its 12 default
/// when the two cost characters are not numeric.
fn bcrypt_cost() -> Expr {
    let digits = call("substr", vec![v("hash"), i(4), i(2)]);
    e_ternary(
        call("is_numeric", vec![digits.clone()]),
        as_int(digits),
        i(12),
    )
}

/// `password_get_info(string $hash): array`
fn get_info() -> Stmt {
    function("password_get_info")
        .param("hash", TypeExpr::Str)
        .returns(t_array())
        .body(vec![
            assign(
                "algo_name",
                call("__elephc_password_identify", vec![v("hash")]),
            ),
            if_then(
                bin(v("algo_name"), BinOp::StrictEq, s("2y")),
                vec![ret(assoc(vec![
                    (s("algo"), s("2y")),
                    (s("algoName"), s("bcrypt")),
                    (s("options"), assoc(vec![(s("cost"), bcrypt_cost())])),
                ]))],
            ),
            if_then(
                and(
                    is_argon2(),
                    call("defined", vec![s("__ELEPHC_SODIUM_PASSWORD")]),
                ),
                vec![
                    assign(
                        "params",
                        call("__elephc_password_argon2_params", vec![v("hash")]),
                    ),
                    ret(assoc(vec![
                        (s("algo"), v("algo_name")),
                        (s("algoName"), v("algo_name")),
                        (
                            s("options"),
                            assoc(vec![
                                (s("memory_cost"), index(v("params"), i(0))),
                                (s("time_cost"), index(v("params"), i(1))),
                                (s("threads"), index(v("params"), i(2))),
                            ]),
                        ),
                    ])),
                ],
            ),
            ret(assoc(vec![
                (s("algo"), e_null()),
                (s("algoName"), s("unknown")),
                (s("options"), e_array(Vec::new())),
            ])),
        ])
        .build()
}

/// `password_needs_rehash(string $hash, string|int|null $algo, array $options = []): bool`
fn needs_rehash() -> Stmt {
    let mut body = normalize_algo();
    body.extend([
        if_then(
            and(
                is_argon2(),
                not(call("defined", vec![s("__ELEPHC_SODIUM_PASSWORD")])),
            ),
            vec![ret(e_bool(false))],
        ),
        if_then(
            not(or(
                bin(v("algo_name"), BinOp::StrictEq, s("2y")),
                is_argon2(),
            )),
            vec![ret(e_bool(false))],
        ),
        assign("old_algo", call("__elephc_password_identify", vec![v("hash")])),
        if_then(
            bin(v("old_algo"), BinOp::StrictEq, s("unknown")),
            vec![ret(e_bool(true))],
        ),
        if_then(
            bin(v("old_algo"), BinOp::StrictNotEq, v("algo_name")),
            vec![ret(e_bool(true))],
        ),
        if_then(
            bin(v("algo_name"), BinOp::StrictEq, s("2y")),
            vec![
                assign(
                    "packet",
                    call(
                        "elephc_password_bcrypt_needs_rehash",
                        vec![
                            call("bin2hex", vec![v("hash")]),
                            as_int(option("cost", 12)),
                        ],
                    ),
                ),
                ret(bin(
                    as_int(call("substr", vec![v("packet"), i(1)])),
                    BinOp::StrictNotEq,
                    i(0),
                )),
            ],
        ),
        if_then(
            is_argon2(),
            vec![
                assign(
                    "params",
                    call("__elephc_password_argon2_params", vec![v("hash")]),
                ),
                ret(or(
                    or(
                        bin(index(v("params"), i(0)), BinOp::StrictNotEq, as_int(option("memory_cost", 65536))),
                        bin(index(v("params"), i(1)), BinOp::StrictNotEq, as_int(option("time_cost", 4))),
                    ),
                    bin(index(v("params"), i(2)), BinOp::StrictNotEq, as_int(option("threads", 1))),
                )),
            ],
        ),
        ret(e_bool(false)),
    ]);
    function("password_needs_rehash")
        .param("hash", TypeExpr::Str)
        .param("algo", algo_type())
        .param_default("options", t_array(), e_array(Vec::new()))
        .returns(TypeExpr::Bool)
        .body(body)
        .build()
}

/// `__elephc_password_identify(string $hash): string`
fn identify_helper() -> Stmt {
    function("__elephc_password_identify")
        .param("hash", TypeExpr::Str)
        .returns(TypeExpr::Str)
        .body(vec![
            if_then(
                bin(substr_expr(v("hash"), i(0), i(10)), BinOp::StrictEq, s("$argon2id$")),
                vec![ret(s("argon2id"))],
            ),
            if_then(
                bin(substr_expr(v("hash"), i(0), i(9)), BinOp::StrictEq, s("$argon2i$")),
                vec![ret(s("argon2i"))],
            ),
            // php-src's `php_password_bcrypt_get_cost()` accepts only a 60-byte
            // `$2y$NN$...` hash whose two cost digits form a value in 4..=31.
            if_then(
                and(
                    bin(call("strlen", vec![v("hash")]), BinOp::StrictEq, i(60)),
                    and(
                        bin(substr_expr(v("hash"), i(0), i(4)), BinOp::StrictEq, s("$2y$")),
                        and(
                            call("is_numeric", vec![substr_expr(v("hash"), i(4), i(1))]),
                            and(
                                call("is_numeric", vec![substr_expr(v("hash"), i(5), i(1))]),
                                and(
                                    bin(substr_expr(v("hash"), i(6), i(1)), BinOp::StrictEq, s("$")),
                                    and(
                                        bin(
                                            as_int(substr_expr(v("hash"), i(4), i(2))),
                                            BinOp::GtEq,
                                            i(4),
                                        ),
                                        bin(
                                            as_int(substr_expr(v("hash"), i(4), i(2))),
                                            BinOp::LtEq,
                                            i(31),
                                        ),
                                    ),
                                ),
                            ),
                        ),
                    ),
                ),
                vec![ret(s("2y"))],
            ),
            ret(s("unknown")),
        ])
        .build()
}


/// `__elephc_password_argon2_params(string $hash): array{int,int,int}`
fn argon2_params_helper() -> Stmt {
    function("__elephc_password_argon2_params")
        .param("hash", TypeExpr::Str)
        .returns(t_array())
        .body(vec![
            assign("memory", i(65536)),
            assign("time", i(4)),
            assign("threads", i(1)),
            if_then(
                bin(substr_expr(v("hash"), i(0), i(10)), BinOp::StrictEq, s("$argon2id$")),
                vec![assign("rest", call("substr", vec![v("hash"), i(10)]))],
            ),
            if_then(
                bin(substr_expr(v("hash"), i(0), i(9)), BinOp::StrictEq, s("$argon2i$")),
                vec![assign("rest", call("substr", vec![v("hash"), i(9)]))],
            ),
            if_then(
                not(call("isset", vec![v("rest")])),
                vec![ret(array(vec![v("memory"), v("time"), v("threads")]))],
            ),
            assign("parts", call("explode", vec![s("$"), v("rest")])),
            assign(
                "options_text",
                e_ternary(
                    and(
                        bin(
                            substr_expr(index(v("parts"), i(0)), i(0), i(2)),
                            BinOp::StrictEq,
                            s("v="),
                        ),
                        bin(call("count", vec![v("parts")]), BinOp::GtEq, i(2)),
                    ),
                    index(v("parts"), i(1)),
                    index(v("parts"), i(0)),
                ),
            ),
            s_foreach(
                call("explode", vec![s(","), v("options_text")]),
                None,
                "pair",
                vec![
                    assign("kv", call("explode", vec![s("="), v("pair")])),
                    if_then(
                        bin(call("count", vec![v("kv")]), BinOp::GtEq, i(2)),
                        vec![
                            if_then(
                                bin(index(v("kv"), i(0)), BinOp::StrictEq, s("m")),
                                vec![assign("memory", as_int(index(v("kv"), i(1))))],
                            ),
                            if_then(
                                bin(index(v("kv"), i(0)), BinOp::StrictEq, s("t")),
                                vec![assign("time", as_int(index(v("kv"), i(1))))],
                            ),
                            if_then(
                                bin(index(v("kv"), i(0)), BinOp::StrictEq, s("p")),
                                vec![assign("threads", as_int(index(v("kv"), i(1))))],
                            ),
                        ],
                    ),
                ],
            ),
            ret(array(vec![v("memory"), v("time"), v("threads")])),
        ])
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses one fixture and asks the core password detector.
    fn uses(source: &str) -> bool {
        let tokens = crate::lexer::tokenize(source).expect("fixture tokenizes");
        let program = crate::parser::parse(&tokens).expect("fixture parses");
        detect::program_uses_password(&program)
    }

    /// Verifies direct, indirect and integer-selector references inject the core surface.
    #[test]
    fn detector_matches_direct_and_indirect_password_references() {
        assert!(uses("<?php echo password_hash('x', PASSWORD_BCRYPT);"));
        assert!(uses("<?php $f = 'password_hash'; $f('x', '2y');"));
        assert!(uses(
            "<?php function apply(callable $c) { $c(); } apply('password_algos');"
        ));
        assert!(uses("<?php echo password_hash('x', 2);"));
        assert!(uses("<?php echo password_hash('x', 3);"));
    }

    /// Verifies unrelated strings and programs do not inject the core surface.
    #[test]
    fn detector_rejects_unrelated_programs() {
        assert!(!uses("<?php echo 'password_hash';"));
        assert!(!uses("<?php echo 1 + 2;"));
    }
}
