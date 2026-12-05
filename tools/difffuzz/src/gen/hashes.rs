//! Purpose:
//! Generator `hashes`: random sequences of set/unset/isset/count/foreach/append operations on arrays with
//! string, integer-like string, negative and mixed keys, plus copy-on-write copies, nested writes and references.
//!
//! Called from:
//! - `gen/mod.rs` through the `GENERATORS` registry.
//!
//! Key details:
//! - Targets hash-table bookkeeping bugs (key stored twice after `set a; unset b; set a`, wrong next free index,
//!   canonical-integer string keys, copy-on-write separation, reference slots shared by copies).
//! - Nested writes only use the reserved keys `n0`/`n1`, which always hold arrays, so no write can fail on a scalar.
//! - Reads of possibly-missing keys always go through `??`, `isset` or `array_key_exists`.

use super::Ctx;

/// Plain keys: strings, integers, integer-like strings, edge spellings.
const KEYS: &[&str] = &[
    "'a'", "'b'", "'c'", "'x y'", "''", "0", "1", "2", "5", "(-1)", "(-5)", "'0'", "'1'", "'2'", "'10'", "'-1'",
    "'007'", "'1.5'", "'-0'", "' 1'", "'9223372036854775807'", "'9223372036854775808'", "true", "'é'",
];

/// Builds a key expression, sometimes depending on the runtime argument count.
fn key(ctx: &mut Ctx) -> String {
    let a = ctx.rng.pick(KEYS).to_string();
    if ctx.rng.chance(1, 4) {
        let b = ctx.rng.pick(KEYS).to_string();
        ctx.opaque(&a, &b)
    } else {
        a
    }
}

/// Builds a value expression: mostly integers, sometimes other types.
fn value(ctx: &mut Ctx) -> String {
    match ctx.rng.below(12) {
        0 => "'v'".to_string(),
        1 => "[1, 2]".to_string(),
        2 => "null".to_string(),
        3 => "1.5".to_string(),
        4 => "true".to_string(),
        5 => "$n".to_string(),
        6 => "($n + 1)".to_string(),
        _ => ctx.int_lit(),
    }
}

/// Emits one operation on array variable `a`; `b` is the copy variable if it exists.
fn op(ctx: &mut Ctx, a: &str, with_ref: &mut bool) {
    match ctx.rng.below(26) {
        0..=4 => {
            let (k, v) = (key(ctx), value(ctx));
            ctx.emit(format!("{a}[{k}] = {v};"));
        }
        5 | 6 => {
            let v = value(ctx);
            ctx.emit(format!("{a}[] = {v};"));
        }
        7..=9 => {
            let k = key(ctx);
            ctx.emit(format!("unset({a}[{k}]);"));
        }
        10 => {
            let k = key(ctx);
            ctx.dump(&format!("isset({a}[{k}])"));
        }
        11 => {
            let k = key(ctx);
            ctx.dump(&format!("array_key_exists({k}, {a})"));
        }
        12 => {
            let k = key(ctx);
            ctx.dump(&format!("{a}[{k}] ?? 'none'"));
        }
        13 => ctx.dump(&format!("count({a})")),
        14 => ctx.dump(&format!("array_keys({a})")),
        15 => ctx.emit(format!(
            "$s = ''; foreach ({a} as $k => $v) {{ $s .= gettype($k) . $k . ':' . (is_array($v) ? 'A' : json_encode($v)) . '|'; }} d($s);"
        )),
        16 => {
            let k = key(ctx);
            ctx.emit(format!("if (isset({a}[{k}]) && is_int({a}[{k}])) {{ {a}[{k}] += 1; }}"));
        }
        17 => {
            let (k, v) = (ctx.rng.pick(&["'n0'", "'n1'"]).to_string(), value(ctx));
            let k2 = key(ctx);
            ctx.emit(format!("{a}[{k}][{k2}] = {v};"));
        }
        18 => {
            let k = ctx.rng.pick(&["'n0'", "'n1'"]).to_string();
            let k2 = key(ctx);
            if ctx.rng.chance(1, 5) { ctx.emit(format!("unset({a}[{k}][{k2}]);")); } else { ctx.emit(format!("unset({a}[{k2}]);")); }
        }
        19 => {
            let k = ctx.rng.pick(&["'n0'", "'n1'"]).to_string();
            ctx.dump(&format!("count({a}[{k}] ?? [])"));
        }
        20 => ctx.emit(format!("array_pop({a});")),
        21 => ctx.emit(format!("array_shift({a});")),
        22 => {
            let v = value(ctx);
            ctx.emit(format!("array_unshift({a}, {v});"));
        }
        23 => {
            let k = key(ctx);
            if *with_ref {
                let v = value(ctx);
                ctx.emit(format!("$r = {v};"));
            } else {
                *with_ref = true;
                ctx.emit(format!("$r = &{a}[{k}];"));
            }
        }
        24 => ctx.dump(&format!("[array_key_first({a}), array_key_last({a})]")),
        _ => ctx.emit(format!("foreach ({a} as $k => &$v) {{ if (is_int($v)) {{ $v += 1; }} }} unset($v);")),
    }
}

/// Fills the context with a hashes case.
pub fn generate(ctx: &mut Ctx) {
    let init = match ctx.rng.below(4) {
        0 => "[]".to_string(),
        1 => "['a' => 1, 'b' => 2]".to_string(),
        2 => "[1, 2, 3]".to_string(),
        _ => "[5 => 'x', 'k' => 1, 7 => 2]".to_string(),
    };
    ctx.emit(format!("$a = {init};"));
    let nops = 6 + ctx.rng.below(14);
    let mut has_copy = false;
    let mut with_ref = false;
    for i in 0..nops {
        if !has_copy && ctx.rng.chance(1, 8) {
            ctx.emit("$b = $a;");
            has_copy = true;
            continue;
        }
        let target = if has_copy && ctx.rng.chance(2, 5) { "$b" } else { "$a" };
        op(ctx, target, &mut with_ref);
        if i % 4 == 3 {
            ctx.dump("$a");
            if has_copy {
                ctx.dump("$b");
            }
        }
    }
    ctx.dump("$a");
    if has_copy {
        ctx.dump("$b");
    }
    ctx.dump("count($a)");
}
