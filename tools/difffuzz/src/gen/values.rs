//! Purpose:
//! Generator `values`: comparisons and type juggling, arithmetic with overflow to float, float-to-string
//! formatting, casts, and string builtins on edge inputs (empty strings, multibyte bytes, negative offsets/lengths).
//!
//! Called from:
//! - `gen/mod.rs` through the `GENERATORS` registry.
//!
//! Key details:
//! - Every probe is wrapped in its own `try/catch` so a thrown `TypeError` or `ValueError` does not hide the
//!   remaining probes; the thrown class and message are part of the compared output.
//! - Operand pools are chosen per operator so PHP 8.5 never emits warnings or deprecations (no fractional
//!   floats under `%`/bitwise operators, no non-numeric-prefix strings in arithmetic, no zero divisors).
//! - About half of the operands are hidden behind `($n > 2 ? a : b)` so folding cannot decide the result.

use super::Ctx;

/// Operands for comparison operators (any type mix; comparisons never warn).
const CMP: &[&str] = &[
    "null", "true", "false", "0", "1", "(-1)", "0.0", "1.5", "(-0.0)", "''", "'0'", "'1'", "'a'", "'abc'", "'1e1'",
    "'10'", "' 1'", "'1 '", "'null'", "'0.0'", "[]", "[0]", "[1, 2]", "['a' => 1]", "PHP_INT_MAX", "PHP_INT_MIN",
    "NAN", "INF", "'9223372036854775807'", "'9223372036854775808'", "'00'", "'1.0'", "2", "'2'", "'abc '",
];
/// Operands for `+ - *` (numeric-looking values, arrays and a wholly non-numeric string to hit TypeError).
const ARITH: &[&str] = &[
    "0", "1", "(-1)", "2", "7", "(-7)", "1.5", "0.5", "'5'", "'2.5'", "' 3'", "'3 '", "'1e2'", "null", "true", "false",
    "PHP_INT_MAX", "PHP_INT_MIN", "4611686018427387904", "[]", "(PHP_INT_MAX - 1)", "3.0", "1e18",
];
/// Non-zero divisors for `/`.
const NZ: &[&str] = &["1", "(-1)", "2", "7", "(-7)", "1.5", "0.5", "'5'", "' 3'", "true", "PHP_INT_MAX", "3.0", "'2.5'"];
/// Integer-only operands for `% & | ^ << >> ~` (fractional floats would be deprecated).
const INTLIKE: &[&str] = &[
    "0", "1", "(-1)", "2", "7", "(-7)", "63", "64", "'5'", "' 3'", "null", "true", "false", "PHP_INT_MAX", "PHP_INT_MIN",
    "255", "3.0",
];
/// Exponents for `**`.
const EXPS: &[&str] = &["0", "1", "2", "3", "'2'", "0.5", "true", "62", "63", "64"];
/// Operands for casts.
const CASTABLE: &[&str] = &[
    "0", "1", "(-1)", "1.5", "(-1.5)", "0.1", "1e15", "''", "'0'", "'abc'", "'12abc'", "'1e3'", "' 42'", "'42 '", "null", "true",
    "false", "'9223372036854775807'", "'9223372036854775808'", "'-9223372036854775808'", "'0x1A'", "'1_000'", "'.5'",
    "PHP_INT_MAX", "PHP_INT_MIN", "123456789.0", "'+7'", "'-0'",
];
/// Float values for formatting probes.
const FLOATS: &[&str] = &[
    "0.1", "0.3", "(0.1 + 0.2)", "(1 / 3)", "1e15", "1e14", "123456789012345678.0", "0.00001", "(-0.0)", "1.5e300",
    "2.5e-5", "100.0", "1e100", "0.1e-6", "255.5", "(-1.25)", "1e21", "999999999999999.0", "0.30000000000000004",
];
/// Strings for string-builtin probes.
const STRS: &[&str] = &[
    "''", "'a'", "'abc'", "'Hello, World'", "'é'", "'日本語'", "' padded '", "'a,b,,c'", "'AbC'", "'x'", "'0'", "'abcabc'",
    "'line1\\nline2'", "'a b  c'", "'1234567890'", "'ÀÉ'",
];

/// Wraps an operand so it sometimes depends on the runtime argument count.
fn operand(ctx: &mut Ctx, pool: &[&str]) -> String {
    let a = ctx.rng.pick(pool).to_string();
    if ctx.rng.chance(1, 2) {
        let b = ctx.rng.pick(pool).to_string();
        ctx.opaque(&a, &b)
    } else {
        a
    }
}

/// Emits a probe whose exceptions are printed instead of aborting the case.
fn probe(ctx: &mut Ctx, expr: &str) {
    ctx.emit(format!("try {{ d({expr}); }} catch (Throwable $e) {{ e($e); }}"));
}

/// Emits one comparison or juggling probe.
fn comparison(ctx: &mut Ctx) {
    let op = *ctx.rng.pick(&["==", "!=", "===", "!==", "<", "<=", ">", ">=", "<=>"]);
    let (a, b) = (operand(ctx, CMP), operand(ctx, CMP));
    probe(ctx, &format!("{a} {op} {b}"));
}

/// Emits one arithmetic probe.
fn arithmetic(ctx: &mut Ctx) {
    match ctx.rng.below(8) {
        0..=2 => {
            let op = *ctx.rng.pick(&["+", "-", "*"]);
            let (a, b) = (operand(ctx, ARITH), operand(ctx, ARITH));
            probe(ctx, &format!("{a} {op} {b}"));
        }
        3 => {
            let (a, b) = (operand(ctx, ARITH), operand(ctx, NZ));
            probe(ctx, &format!("{a} / {b}"));
        }
        4 | 5 => {
            let op = *ctx.rng.pick(&["%", "&", "|", "^", "<<", ">>", "%"]);
            let (a, b) = (operand(ctx, INTLIKE), operand(ctx, INTLIKE));
            probe(ctx, &format!("{a} {op} {b}"));
        }
        6 => {
            let (a, b) = (operand(ctx, ARITH), operand(ctx, EXPS));
            probe(ctx, &format!("{a} ** {b}"));
        }
        _ => {
            let f = *ctx.rng.pick(&["intdiv", "fdiv", "max", "min"]);
            let (a, b) = if f == "intdiv" {
                (operand(ctx, INTLIKE).replace("null", "0"), operand(ctx, INTLIKE).replace("null", "0"))
            } else {
                (operand(ctx, NZ), operand(ctx, NZ))
            };
            probe(ctx, &format!("{f}({a}, {b})"));
        }
    }
}

/// Emits one cast / unary probe.
fn casts(ctx: &mut Ctx) {
    let a = operand(ctx, CASTABLE);
    match ctx.rng.below(8) {
        0 => probe(ctx, &format!("(int){a}")),
        1 => probe(ctx, &format!("(float){a}")),
        2 => probe(ctx, &format!("(string){a}")),
        3 => probe(ctx, &format!("(bool){a}")),
        4 => probe(ctx, &format!("intval({a}, 10)")),
        5 => probe(ctx, &format!("is_numeric({a})")),
        6 => {
            let n = operand(ctx, ARITH).replace("[]", "0");
            probe(ctx, &format!("-{n}"))
        }
        _ => {
            let b = operand(ctx, INTLIKE);
            probe(ctx, &format!("~{b}"));
        }
    }
}

/// Emits one float formatting / rounding probe.
fn floats(ctx: &mut Ctx) {
    let f = operand(ctx, FLOATS);
    let k = ctx.rng.range(0, 4);
    let e = match ctx.rng.below(9) {
        0 => format!("(string){f}"),
        1 => format!("json_encode({f})"),
        2 => f.clone(),
        3 => format!("number_format({f}, {k})"),
        4 => format!("round({f}, {})", k - 2),
        5 => format!("sprintf('%.{k}f', {f})"),
        6 => format!("floor({f}) . '|' . ceil({f})"),
        7 => format!("{f} . ''"),
        _ => format!("var_export({f}, true)"),
    };
    probe(ctx, &e);
}

/// Emits one string builtin probe with an edge offset or length.
fn strings(ctx: &mut Ctx) {
    let s = ctx.rng.pick(STRS).to_string();
    let t = ctx.rng.pick(STRS).to_string();
    let off = *ctx.rng.pick(&["0", "1", "2", "(-1)", "(-2)", "(-5)", "3", "5", "20", "(-20)"]);
    let len = *ctx.rng.pick(&["null", "0", "1", "2", "(-1)", "(-3)", "100", "(-100)"]);
    let e = match ctx.rng.below(24) {
        0 => format!("substr({s}, {off}, {len})"),
        1 => format!("substr({s}, {off})"),
        2 => format!("strpos({s}, {t})"),
        3 => format!("strrpos({s}, {t})"),
        4 => format!("stripos({s}, {t})"),
        5 => format!("str_pad({s}, {}, {}, {})", ctx.rng.range(-2, 12), ctx.rng.pick(&["'*'", "'ab'", "' '"]), ctx.rng.pick(&["STR_PAD_LEFT", "STR_PAD_RIGHT", "STR_PAD_BOTH"])),
        // php returns memcmp's raw result for strcmp/strncmp: only its sign is defined, so print the sign.
        6 => format!("(strcmp({s}, {t}) <=> 0)"),
        7 => format!("strcasecmp({s}, {t})"),
        8 => format!("ucwords({s})"),
        9 => format!("explode(',', {s}, {})", len.replace("null", "PHP_INT_MAX")),
        10 => format!("str_split({s}, {})", ctx.rng.range(1, 4)),
        11 => format!("substr_count({s}, {t})"),
        12 => format!("trim({s}, 'a..c')"),
        13 => format!("rtrim({s}, {t})"),
        14 => format!("strrev({s}) . '|' . strlen({s})"),
        15 => format!("strtoupper({s}) . lcfirst({s})"),
        16 => format!("substr_replace({s}, {t}, {off}, {len})"),
        17 => format!("sprintf('%05d|%-6s|%6.2f|%x|%b|%c', {}, {s}, 3.14159, 255, 5, 65)", ctx.rng.range(-50, 50)),
        18 => format!("str_word_count({s})"),
        19 => format!("strtr({s}, 'ab', 'xy')"),
        20 => format!("ltrim({s}) . '|' . nl2br({s})"),
        21 => format!("(strncmp({s}, {t}, {}) <=> 0)", ctx.rng.range(0, 3)),
        22 => format!("wordwrap({s}, 3, '|', true)"),
        _ => format!("str_contains({s}, {t}) . '|' . strstr({s}, {t})"),
    };
    probe(ctx, &e);
}

/// Fills the context with a values case.
pub fn generate(ctx: &mut Ctx) {
    let n = 6 + ctx.rng.below(6);
    for _ in 0..n {
        match ctx.rng.below(10) {
            0..=2 => comparison(ctx),
            3 | 4 => arithmetic(ctx),
            5 => casts(ctx),
            6 => floats(ctx),
            _ => strings(ctx),
        }
    }
}
