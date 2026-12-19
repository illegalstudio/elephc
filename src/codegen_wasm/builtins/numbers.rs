//! Purpose:
//! Numeric builtins: `round` helpers (WAT), integer `abs`/`min`/`max`, `range`, and their shape predicates.
//!
//! Called from:
//! - `super::lower_direct_builtin` and `super::direct_builtin_shape_issue` dispatch to it.
//! - `crate::codegen_wasm::capability` reads its `*_shape_issue` predicates for the static audit.

use super::*;

/// `__rt_round`: PHP's `round()` at precision 0 — half away from ZERO.
///
/// WebAssembly's `f64.nearest` is half-to-EVEN, so it answers 2 for `round(2.5)` where PHP answers
/// 3. The naive repair, `floor(|x| + 0.5)`, is worse: the addition is inexact, so
/// `round(0.49999999999999994)` answers 1 where PHP answers 0, and above 2^52 it perturbs values
/// that are already integers.
///
/// Comparing against the TRUNCATED part instead is exact — `x - trunc(x)` loses nothing for
/// |x| < 2^53, and above it the difference is zero because x is already an integer. `f64.trunc`
/// also carries the sign of zero, which PHP prints: `round(-0.4)` is `-0`.
///
/// Verified on 104 values against php-src 8.5.6, including both halfway directions, the
/// 0.49999999999999994 trap, the 2^52/2^53 boundaries, infinities and NaN.
pub(super) const RT_ROUND: &str = r#"(func $__rt_round (param $x f64) (result f64)
  (local $t f64)
  (if (f64.ne (local.get $x) (local.get $x))                ;; NaN rounds to itself
    (then (return (local.get $x))))
  (if (f64.eq (f64.abs (local.get $x)) (f64.const inf))     ;; so does an infinity
    (then (return (local.get $x))))
  (local.set $t (f64.trunc (local.get $x)))                 ;; keeps the sign of zero
  (if (f64.ge (f64.abs (f64.sub (local.get $x) (local.get $t))) (f64.const 0.5))
    (then (return (f64.add (local.get $t) (f64.copysign (f64.const 1) (local.get $x))))))
  (local.get $t))
"#;

/// `__rt_pow10`: php-src's `php_intpow10`, exact for the 0..22 table it carries.
///
/// Above 22 php-src calls `pow(10.0, p)`, which repeated multiplication does not reproduce to the
/// last bit, so `__rt_round_places` refuses that range rather than answering nearly-right.
pub(super) const RT_POW10: &str = r#"(func $__rt_pow10 (param $p i32) (result f64)
  (local $r f64) (local $i i32)
  (local.set $r (f64.const 1))
  (local.set $i (i32.const 0))
  (block $done
    (loop $mul
      (br_if $done (i32.ge_s (local.get $i) (local.get $p)))
      (local.set $r (f64.mul (local.get $r) (f64.const 10)))   ;; exact for 1e0..1e22
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $mul)))
  (local.get $r))
"#;

/// `__rt_is_nan`: php's `is_nan`. NaN is the one double that compares unequal to itself,
/// which is exactly what WebAssembly's `f64.ne` answers — no helper logic beyond the
/// comparison, and the i32 it produces widens to the i64 bool the EIR types the call as.
pub(super) const RT_IS_NAN: &str = r#"(func $__rt_is_nan (param $x f64) (result i64)
  (i64.extend_i32_u (f64.ne (local.get $x) (local.get $x))))"#;

/// `__rt_is_infinite`: php's `is_infinite`. |x| == inf catches both signs at once, and NaN
/// compares unequal to everything, so it is correctly NOT infinite here.
pub(super) const RT_IS_INFINITE: &str = r#"(func $__rt_is_infinite (param $x f64) (result i64)
  (i64.extend_i32_u (f64.eq (f64.abs (local.get $x)) (f64.const inf))))"#;

/// `__rt_is_finite`: php's `is_finite`. |x| < inf is true exactly for the finite values:
/// both infinities fail the strict comparison, and NaN fails every comparison but `ne`.
pub(super) const RT_IS_FINITE: &str = r#"(func $__rt_is_finite (param $x f64) (result i64)
  (i64.extend_i32_u (f64.lt (f64.abs (local.get $x)) (f64.const inf))))"#;

/// `__rt_round_places`: PHP's two-argument `round($value, $places)`, transcribed from php-src
/// 8.5's `_php_math_round` with `PHP_ROUND_HALF_UP`.
///
/// The naive scale-round-unscale is NOT this function. php-src first extracts the integral part
/// with `floor`/`ceil`, then repairs the extraction: scaling is inexact, so `0.285 * 1e10` is
/// `2849999999.9999995` and `floor` loses a unit. Adding one back and checking whether the
/// unscaled result equals the input recovers it — which is why `round(1.005, 2)` is `1.01` and
/// `round(0.285, 2)` is `0.29`, both of which the naive form gets wrong. Rounding is then decided
/// against an EDGE CASE computed in the original scale, not by comparing a scaled fraction.
///
/// `f64.copysign` carries the sign of zero, which PHP prints: `round(-0.5, -3)` is `-0`.
///
/// Transcribed to Python and validated at **1420/1420** against php-src 8.5.6 — 220 systematic
/// cases at the halfway values, the `1.005`/`9.995`/`0.285` traps, the 1e15/1e-15 boundaries and
/// both zeroes, plus 1200 random values spanning 24 orders of magnitude at precisions -6..8. The
/// naive model scores 1087/1420 on that same corpus.
pub(super) const RT_ROUND_PLACES: &str = r#"(func $__rt_round_places (param $v f64) (param $places i64) (result f64)
  (local $p i32) (local $exp f64) (local $tmp f64) (local $tmp2 f64) (local $edge f64) (local $back f64)
  (if (f64.ne (local.get $v) (local.get $v))                      ;; NaN rounds to itself
    (then (return (local.get $v))))
  (if (f64.eq (f64.abs (local.get $v)) (f64.const inf))           ;; so does an infinity
    (then (return (local.get $v))))
  (if (f64.eq (local.get $v) (f64.const 0))                       ;; and either zero, sign kept
    (then (return (local.get $v))))
  ;; Past +-308 `pow(10, places)` is infinity in php-src: a positive count scales every value
  ;; beyond 1e16 and returns it unchanged, a negative one divides it to zero (php answers a plain `0`, measured for both signs). Deciding
  ;; it here also keeps the narrowing below from wrapping a huge count into a small one, and
  ;; `__rt_pow10` from looping billions of times.
  (if (i64.gt_s (local.get $places) (i64.const 308))
    (then (return (local.get $v))))
  (if (i64.lt_s (local.get $places) (i64.const -308))
    (then (return (f64.const 0))))
  (local.set $p (i32.wrap_i64 (local.get $places)))
  (local.set $exp (call $__rt_pow10                               ;; php_intpow10(abs(places))
    (select (local.get $p) (i32.sub (i32.const 0) (local.get $p)) (i32.gt_s (local.get $p) (i32.const 0)))))
  (if (f64.ge (local.get $v) (f64.const 0))
    (then
      (local.set $tmp (f64.floor (select
        (f64.mul (local.get $v) (local.get $exp))
        (f64.div (local.get $v) (local.get $exp))
        (i32.gt_s (local.get $p) (i32.const 0)))))
      (local.set $tmp2 (f64.add (local.get $tmp) (f64.const 1))))
    (else
      (local.set $tmp (f64.ceil (select
        (f64.mul (local.get $v) (local.get $exp))
        (f64.div (local.get $v) (local.get $exp))
        (i32.gt_s (local.get $p) (i32.const 0)))))
      (local.set $tmp2 (f64.sub (local.get $tmp) (f64.const 1)))))
  (local.set $back (select                                        ;; unscale the +/-1 candidate
    (f64.div (local.get $tmp2) (local.get $exp))
    (f64.mul (local.get $tmp2) (local.get $exp))
    (i32.gt_s (local.get $p) (i32.const 0))))
  (if (f64.eq (local.get $back) (local.get $v))                   ;; the extraction lost a unit
    (then (local.set $tmp (local.get $tmp2))))
  (if (f64.ge (f64.abs (local.get $tmp)) (f64.const 1e16))        ;; beyond our precision
    (then (return (local.get $v))))
  (local.set $edge (f64.abs (select                               ;; HALF_UP edge, original scale
    (f64.div (f64.add (local.get $tmp) (f64.copysign (f64.const 0.5) (local.get $tmp))) (local.get $exp))
    (f64.mul (f64.add (local.get $tmp) (f64.copysign (f64.const 0.5) (local.get $tmp))) (local.get $exp))
    (i32.gt_s (local.get $p) (i32.const 0)))))
  (if (f64.ge (f64.abs (local.get $v)) (local.get $edge))
    (then (local.set $tmp (f64.add (local.get $tmp) (f64.copysign (f64.const 1) (local.get $tmp))))))
  ;; php returns the value UNCHANGED when the rounded result would overflow to an
  ;; infinity — measured on 8.5.10: round(1.5e308, -308) is 1.5e308 and
  ;; round(1.7976931348623157e308, -308) is that same maximum double, where the
  ;; naive unscale answers INF. The negative-places unscale (tmp * exp) is the only
  ;; path that can overflow from a finite input; the positive one divides.
  (if (i32.lt_s (local.get $p) (i32.const 0))
    (then
      (if (f64.eq (f64.abs (f64.mul (local.get $tmp) (local.get $exp))) (f64.const inf))
        (then (return (local.get $v))))))
  (select
    (f64.div (local.get $tmp) (local.get $exp))
    (f64.mul (local.get $tmp) (local.get $exp))
    (i32.gt_s (local.get $p) (i32.const 0))))
"#;

/// Lowers `abs($int)` branchlessly as `(x ^ (x >> 63)) - (x >> 63)`.
///
/// KNOWN DIVERGENCE, shared with the native backend and rooted in EIR rather than in either
/// emitter: PHP promotes `abs(PHP_INT_MIN)` to the float `9.2233720368548E+18`, because its
/// magnitude has no integer representation. EIR types this call `I64`/`int`, so there is no slot
/// a float could be returned in, and both backends therefore answer `PHP_INT_MIN` unchanged.
/// Every other input is exact.
pub(super) fn lower_int_abs(ctx: &mut FnCtx, inst: &Instruction, argument: crate::ir::ValueId) -> Result<()> {
    // `abs(int)` is `int|float`, not `int`: PHP_INT_MIN has no positive counterpart, so
    // php answers the FLOAT 9.2233720368548E+18 for it and an int for everything else
    // (measured on php-src 8.5.6). A boxed result carries both; a raw I64 result means the
    // EIR proved the argument cannot be PHP_INT_MIN, and the branchless form stands alone.
    let boxed = inst.result_type == IrType::Heap(IrHeapKind::Mixed);
    let mask = ctx.fresh_temp(crate::codegen_wasm::wat::ValType::I64);
    let magnitude = ctx.fresh_temp(crate::codegen_wasm::wat::ValType::I64);
    ctx.emit_load_value(argument)?;
    ctx.fb.ins("i64.const 63", "sign-bit shift distance");
    ctx.fb
        .ins("i64.shr_s", "all ones for a negative argument, zero otherwise");
    ctx.fb.ins(&format!("local.tee {}", mask), "keep the sign mask");
    ctx.emit_load_value(argument)?;
    ctx.fb.ins("i64.xor", "conditionally invert the argument");
    ctx.fb.ins(&format!("local.get {}", mask), "the sign mask again");
    ctx.fb.ins("i64.sub", "add one back for a negative argument");
    if !boxed {
        return store_result(ctx, inst);
    }
    ctx.fb
        .ins(&format!("local.set {}", magnitude), "the magnitude, still wrapped for INT_MIN");
    ctx.emit_load_value(argument)?;
    ctx.fb.ins(
        "i64.const -9223372036854775808",
        "PHP_INT_MIN: the one argument whose magnitude does not fit",
    );
    ctx.fb.ins("i64.eq", "did the magnitude overflow?");
    ctx.fb.ins("if (result i32)", "overflow answers a float");
    ctx.fb.ins("i64.const 2", "mixed float tag");
    ctx.fb.ins(
        "i64.const 4890909195324358656",
        "the f64 bits of 9223372036854775808.0",
    );
    ctx.fb.ins("i64.const 0", "float payloads use no high word");
    ctx.fb
        .ins("call $__rt_mixed_from_value", "box php's float answer");
    ctx.fb.ins("else", "every other argument keeps its integer magnitude");
    ctx.fb.ins("i64.const 0", "mixed int tag");
    ctx.fb
        .ins(&format!("local.get {}", magnitude), "the integer magnitude");
    ctx.fb.ins("i64.const 0", "int payloads use no high word");
    ctx.fb.ins("call $__rt_mixed_from_value", "box the integer answer");
    ctx.fb.ins("end", "end the abs overflow check");
    store_result(ctx, inst)
}

/// Validates the builtins taking two ints and answering one: `max`, `min` and `intdiv`.
///
/// PHP's `max`/`min` are variadic and compare across types; only the two-integer form is served
/// here, where the comparison is a plain signed ordering with no juggling.
pub(super) fn int_pair_shape_issue(
    module: &Module,
    function: &Function,
    call: &Instruction,
    target: RuntimeFnId,
) -> Option<String> {
    let [left, right] = call.operands.as_slice() else {
        return Some(format!(
            "expected two int operands, got {}",
            call.operands.len()
        ));
    };
    for (index, operand) in [left, right].into_iter().enumerate() {
        let Some(value) = function.value(*operand) else {
            return Some("operand is missing from the value table".to_string());
        };
        // A BOXED operand is coerced at the call the way php-src converts one at a declared
        // `int` parameter — truncating a float after a Deprecated, converting a numeric string,
        // and raising a TypeError for anything with no conversion. That needs the diagnostics,
        // so it is a command-module rule like every other one that can warn.
        if crate::codegen_wasm::capability::runtime_call_int_operand_coercion(function, call, index).is_some()
            && module.functions.iter().any(|candidate| candidate.flags.is_main)
        {
            continue;
        }
        if value.ir_type != IrType::I64 || value.php_type.codegen_repr() != PhpType::Int {
            return Some(format!(
                "expected an int operand, got {:?}/{:?}",
                value.ir_type,
                value.php_type.codegen_repr()
            ));
        }
    }
    if call.result.is_none()
        || call.result_type != IrType::I64
        || call.result_php_type.codegen_repr() != PhpType::Int
    {
        return Some(format!(
            "{target:?} result {:?}/{:?} is not the expected I64/Int",
            call.result_type,
            call.result_php_type.codegen_repr()
        ));
    }
    None
}

/// Lowers the two-integer `max` / `min` to a signed comparison and a select.
pub(super) fn lower_int_extremum(ctx: &mut FnCtx, inst: &Instruction, target: RuntimeFnId) -> Result<()> {
    let left = operand(inst, 0)?;
    let right = operand(inst, 1)?;
    // A float pair compares with f64 ordering, an integer pair with the signed one; the
    // select that keeps the chosen operand is the same either way.
    let float = ctx
        .function
        .value(left)
        .is_some_and(|value| value.ir_type == IrType::F64);
    ctx.emit_load_value(left)?;
    ctx.emit_load_value(right)?;
    ctx.emit_load_value(left)?;
    ctx.emit_load_value(right)?;
    match (float, target == RuntimeFnId::Max) {
        (false, true) => ctx.fb.ins("i64.gt_s", "is the left operand the larger?"),
        (false, false) => ctx.fb.ins("i64.lt_s", "is the left operand the smaller?"),
        (true, true) => ctx.fb.ins("f64.gt", "is the left float the larger?"),
        (true, false) => ctx.fb.ins("f64.lt", "is the left float the smaller?"),
    };
    ctx.fb
        .ins("select", "keep the operand the comparison chose");
    store_result(ctx, inst)
}

/// Validates `fdiv`/`fmod`: two float operands answering one float.
///
/// The front end widens integer arguments through `i_to_f` before the call, so the pair
/// arrives as F64/Float and the answer is a float — where php's `/` would raise on a zero
/// divisor, `fdiv` answers the IEEE value instead, which is the whole reason the builtin
/// exists.
pub(super) fn float_pair_shape_issue(
    function: &Function,
    call: &Instruction,
    target: RuntimeFnId,
) -> Option<String> {
    let [left, right] = call.operands.as_slice() else {
        return Some(format!(
            "{target:?} takes two float operands, got {}",
            call.operands.len()
        ));
    };
    for (operand, side) in [(left, "left"), (right, "right")] {
        let Some(value) = function.value(*operand) else {
            return Some(format!("{target:?} {side} operand is missing from the value table"));
        };
        if value.ir_type != IrType::F64 || value.php_type.codegen_repr() != PhpType::Float {
            return Some(format!(
                "{target:?} {side} operand is {:?}/{:?}, expected F64/Float",
                value.ir_type,
                value.php_type.codegen_repr()
            ));
        }
    }
    if call.result_type != IrType::F64 || call.result_php_type.codegen_repr() != PhpType::Float {
        return Some(format!(
            "{target:?} must answer F64/Float, got {:?}/{:?}",
            call.result_type,
            call.result_php_type.codegen_repr()
        ));
    }
    None
}

/// Lowers `fdiv`/`fmod` over two F64 operands.
///
/// `fdiv` is WebAssembly's own `f64.div`: IEEE division answers INF for a non-zero dividend
/// over zero and NaN for 0/0, exactly the float php's `fdiv` answers where `/` raises.
///
/// `fmod` is `a - trunc(a / b) * b`: truncating toward zero is what gives the remainder the
/// DIVIDEND's sign (`fmod(-10.5, 3.2)` is -0.9, measured on php-src 8.5.10), and a zero
/// divisor flows through the same IEEE values to NaN, which is what php answers. One case
/// the naive formula gets wrong is measured and guarded: a FINITE dividend over an INFINITE
/// divisor is the dividend itself (`fmod(5, INF)` is 5, where the formula's `0 * inf` would
/// answer NaN); an infinite or NaN dividend still flows through the formula to NaN, which is
/// what php answers there too.
pub(super) fn lower_float_pair(ctx: &mut FnCtx, inst: &Instruction, target: RuntimeFnId) -> Result<()> {
    let left = operand(inst, 0)?;
    let right = operand(inst, 1)?;
    if target == RuntimeFnId::Fdiv {
        ctx.emit_load_value(left)?;
        ctx.emit_load_value(right)?;
        ctx.fb
            .ins("f64.div", "IEEE division: inf/nan where php's / would raise");
        return store_result(ctx, inst);
    }
    // The infinite-divisor guard: |b| == inf && |a| < inf answers a itself.
    ctx.emit_load_value(right)?;
    ctx.fb.ins("f64.abs", "|b|");
    ctx.fb.ins("f64.const inf", "the infinity literal");
    ctx.fb.ins("f64.eq", "is the divisor infinite?");
    ctx.emit_load_value(left)?;
    ctx.fb.ins("f64.abs", "|a|");
    ctx.fb.ins("f64.const inf", "the infinity literal");
    ctx.fb.ins("f64.lt", "is the dividend finite?");
    ctx.fb.ins("i32.and", "both conditions");
    ctx.fb.ins("if (result f64)", "a finite dividend over an infinite divisor");
    ctx.emit_load_value(left)?;
    ctx.fb.ins("else", "every other pair takes the remainder formula");
    ctx.emit_load_value(left)?;
    ctx.emit_load_value(left)?;
    ctx.emit_load_value(right)?;
    ctx.fb.ins("f64.div", "a / b");
    ctx.fb
        .ins("f64.trunc", "trunc toward zero: the remainder takes the dividend's sign");
    ctx.emit_load_value(right)?;
    ctx.fb.ins("f64.mul", "trunc(a / b) * b");
    ctx.fb.ins("f64.sub", "a - trunc(a / b) * b");
    ctx.fb.ins("end", "the fmod answer");
    store_result(ctx, inst)
}

/// Validates `range`: two integer bounds. The step form does not exist — the front-end rejects
/// any arity but two — and a float or string bound is a different result element type.
pub(super) fn range_shape_issue(function: &Function, call: &Instruction) -> Option<String> {
    let [start, end] = call.operands.as_slice() else {
        return Some(format!(
            "range takes two bounds, got {} operands",
            call.operands.len()
        ));
    };
    for (operand, side) in [(start, "start"), (end, "end")] {
        let Some(value) = function.value(*operand) else {
            return Some(format!("range {side} is missing from the value table"));
        };
        if value.ir_type != IrType::I64 || value.php_type.codegen_repr() != PhpType::Int {
            return Some(format!(
                "range {side} is {:?}/{:?}, expected I64/Int",
                value.ir_type,
                value.php_type.codegen_repr()
            ));
        }
    }
    None
}

/// Validates `round($value, $places)`: a float value and an integer precision.
///
/// `|places| > 22` is refused. php-src reaches for `pow(10.0, places)` past its lookup table, and
/// repeated multiplication does not reproduce that to the last bit — the runtime would answer
/// nearly-right, which is the one thing this backend does not do.
pub(super) fn round_places_shape_issue(function: &Function, call: &Instruction) -> Option<String> {
    let [value, places] = call.operands.as_slice() else {
        return Some(format!(
            "round takes a value and a precision, got {}",
            call.operands.len()
        ));
    };
    let Some(value) = function.value(*value) else {
        return Some("round value is missing from the value table".to_string());
    };
    if value.ir_type != IrType::F64 || value.php_type.codegen_repr() != PhpType::Float {
        return Some(format!(
            "round with a precision takes a float, got {:?}/{:?}",
            value.ir_type,
            value.php_type.codegen_repr()
        ));
    }
    let Some(places) = function.value(*places) else {
        return Some("round precision is missing from the value table".to_string());
    };
    if places.ir_type != IrType::I64 || places.php_type.codegen_repr() != PhpType::Int {
        return Some(format!(
            "round precision must be an integer, got {:?}/{:?}",
            places.ir_type,
            places.php_type.codegen_repr()
        ));
    }
    if call.result_type != IrType::F64 || call.result_php_type.codegen_repr() != PhpType::Float {
        return Some(format!(
            "round result {:?}/{:?} is not the expected F64/Float",
            call.result_type,
            call.result_php_type.codegen_repr()
        ));
    }
    // A literal precision is checked here; a dynamic one is bounded by the runtime, which answers
    // the value unchanged once the scaled magnitude leaves the range php-src also gives up on.
    if let Some(constant) = constant_i64_operand(function, call.operands[1]) {
        if constant.unsigned_abs() > 22 {
            return Some(format!(
                "round precision {constant} is outside php_intpow10's exact table"
            ));
        }
    }
    None
}

/// `__rt_number_format`: php's `number_format($num, $decimals, $dec_point, $thousands_sep)`.
///
/// The pipeline is the one php-src's own answers measure out to — validated 315/315
/// against 8.5.10 before being written here: round the value the way `round()` does
/// (`__rt_round_places`, half-up on the shortest decimal, so `number_format(2.675, 2)`
/// is "2.68" where `sprintf("%.2f", 2.675)` is "2.67"), then render with EXACTLY
/// max(0, decimals) fraction digits through `__rt_fmt_float` — the same correctly-rounded
/// exact-digits renderer `sprintf`'s `%f` uses — then group the integer part by
/// thousands and swap in the caller's separators.
///
/// Non-finite values never reach the renderer: php spells them lowercase here and
/// DROPS the sign of -INF (`number_format(-INF)` is "inf", measured), where the
/// (string) cast answers "NAN"/"INF". A null separator pointer selects php's default
/// ("." / ","), the way `__rt_str_pad`'s null pad selects the default space; a zero
/// length is an explicitly EMPTY separator, which removes the point or the grouping
/// entirely (`number_format(1234.5, 2, "", "")` is "123450", measured).
pub(super) const RT_NUMBER_FORMAT: &str = r#"(func $__rt_number_format (param $bits i64) (param $decimals i64) (param $dp_ptr i32) (param $dp_len i64) (param $ts_ptr i32) (param $ts_len i64) (result i32 i64)
  (local $v f64) (local $d f64) (local $prec i64)
  (local $ptr i32) (local $len i64)
  (local $out i32) (local $outlen i64)
  (local $neg i32) (local $start i64) (local $dot i64) (local $intlen i64) (local $fraclen i64)
  (local $i i64) (local $w i64) (local $seps i64) (local $k i64)
  (local.set $v (f64.reinterpret_i64 (local.get $bits)))
  ;; NaN -> "nan", lowercase, where the (string) cast answers "NAN"
  (if (f64.ne (local.get $v) (local.get $v))
    (then
      (local.set $out (call $__rt_str_alloc (i64.const 3)))
      (i32.store8 (local.get $out) (i32.const 110))
      (i32.store8 offset=1 (local.get $out) (i32.const 97))
      (i32.store8 offset=2 (local.get $out) (i32.const 110))
      (return (local.get $out) (i64.const 3))))
  ;; +-INF -> "inf" WITHOUT a sign: php drops the minus of -INF here (measured)
  (if (f64.eq (f64.abs (local.get $v)) (f64.const inf))
    (then
      (local.set $out (call $__rt_str_alloc (i64.const 3)))
      (i32.store8 (local.get $out) (i32.const 105))
      (i32.store8 offset=1 (local.get $out) (i32.const 110))
      (i32.store8 offset=2 (local.get $out) (i32.const 102))
      (return (local.get $out) (i64.const 3))))
  ;; round half-up on the shortest decimal, then render exactly max(0, decimals)
  ;; fraction digits from the rounded double's exact digits; a finite input rounds
  ;; to a finite answer (__rt_round_places returns the input rather than overflowing)
  (local.set $d (call $__rt_round_places (local.get $v) (local.get $decimals)))
  (local.set $prec (local.get $decimals))
  (if (i64.lt_s (local.get $prec) (i64.const 0))
    (then (local.set $prec (i64.const 0))))
  (call $__rt_fmt_float (i64.reinterpret_f64 (local.get $d)) (local.get $prec)
    (i32.const 0) (i64.const 0) (i32.const 32) (i32.const 0))
  (local.set $len)
  (local.set $ptr)
  ;; locate the decimal point; fmt_float emits one only when prec > 0
  (local.set $dot (i64.const -1))
  (local.set $i (i64.const 0))
  (block $scan (loop $sl
    (br_if $scan (i64.ge_s (local.get $i) (local.get $len)))
    (if (i32.eq (i32.load8_u (i32.add (local.get $ptr) (i32.wrap_i64 (local.get $i)))) (i32.const 46))
      (then (local.set $dot (local.get $i)) (br $scan)))
    (local.set $i (i64.add (local.get $i) (i64.const 1)))
    (br $sl)))
  (local.set $neg (i32.eq (i32.load8_u (local.get $ptr)) (i32.const 45)))
  (local.set $start (i64.const 0))
  (if (local.get $neg) (then (local.set $start (i64.const 1))))
  (if (i64.ge_s (local.get $dot) (i64.const 0))
    (then
      (local.set $intlen (i64.sub (local.get $dot) (local.get $start)))
      (local.set $fraclen (i64.sub (i64.sub (local.get $len) (local.get $dot)) (i64.const 1))))
    (else
      (local.set $intlen (i64.sub (local.get $len) (local.get $start)))
      (local.set $fraclen (i64.const 0))))
  ;; one separator per full group of three beyond the first
  (local.set $seps (i64.div_s (i64.sub (local.get $intlen) (i64.const 1)) (i64.const 3)))
  ;; fast path: no grouping due and the default point — the renderer's buffer IS the answer
  (if (i32.and (i64.eqz (local.get $seps))
           (i32.and (i32.eqz (local.get $dp_ptr)) (i64.eq (local.get $dp_len) (i64.const 1))))
    (then (return (local.get $ptr) (local.get $len))))
  (local.set $outlen (i64.add (local.get $len)
    (i64.add (i64.mul (local.get $seps) (local.get $ts_len))
      (select (i64.sub (local.get $dp_len) (i64.const 1)) (i64.const 0)
        (i64.ge_s (local.get $dot) (i64.const 0))))))
  (local.set $out (call $__rt_str_alloc (local.get $outlen)))
  (local.set $w (i64.const 0))
  (if (local.get $neg)
    (then
      (i32.store8 (i32.add (local.get $out) (i32.wrap_i64 (local.get $w))) (i32.const 45))
      (local.set $w (i64.add (local.get $w) (i64.const 1)))))
  ;; integer digits, the thousands separator inserted before each digit that opens
  ;; a new group of three counting from the right
  (local.set $i (i64.const 0))
  (block $dig (loop $dl
    (br_if $dig (i64.ge_s (local.get $i) (local.get $intlen)))
    (if (i32.and (i64.gt_s (local.get $i) (i64.const 0))
             (i64.eqz (i64.rem_s (i64.sub (local.get $intlen) (local.get $i)) (i64.const 3))))
      (then
        (if (i64.gt_s (local.get $ts_len) (i64.const 0))
          (then
            (if (i32.eqz (local.get $ts_ptr))
              (then
                (i32.store8 (i32.add (local.get $out) (i32.wrap_i64 (local.get $w))) (i32.const 44))
                (local.set $w (i64.add (local.get $w) (i64.const 1))))
              (else
                (local.set $k (i64.const 0))
                (block $tsc (loop $tsl
                  (br_if $tsc (i64.ge_s (local.get $k) (local.get $ts_len)))
                  (i32.store8 (i32.add (local.get $out) (i32.wrap_i64 (local.get $w)))
                    (i32.load8_u (i32.add (local.get $ts_ptr) (i32.wrap_i64 (local.get $k)))))
                  (local.set $w (i64.add (local.get $w) (i64.const 1)))
                  (local.set $k (i64.add (local.get $k) (i64.const 1)))
                  (br $tsl)))))))))
    (i32.store8 (i32.add (local.get $out) (i32.wrap_i64 (local.get $w)))
      (i32.load8_u (i32.add (local.get $ptr) (i32.wrap_i64 (i64.add (local.get $start) (local.get $i))))))
    (local.set $w (i64.add (local.get $w) (i64.const 1)))
    (local.set $i (i64.add (local.get $i) (i64.const 1)))
    (br $dl)))
  ;; the decimal point, then the fraction
  (if (i64.ge_s (local.get $dot) (i64.const 0))
    (then
      (if (i64.gt_s (local.get $dp_len) (i64.const 0))
        (then
          (if (i32.eqz (local.get $dp_ptr))
            (then
              (i32.store8 (i32.add (local.get $out) (i32.wrap_i64 (local.get $w))) (i32.const 46))
              (local.set $w (i64.add (local.get $w) (i64.const 1))))
            (else
              (local.set $k (i64.const 0))
              (block $dpc (loop $dpl
                (br_if $dpc (i64.ge_s (local.get $k) (local.get $dp_len)))
                (i32.store8 (i32.add (local.get $out) (i32.wrap_i64 (local.get $w)))
                  (i32.load8_u (i32.add (local.get $dp_ptr) (i32.wrap_i64 (local.get $k)))))
                (local.set $w (i64.add (local.get $w) (i64.const 1)))
                (local.set $k (i64.add (local.get $k) (i64.const 1)))
                (br $dpl)))))))
      (local.set $k (i64.const 0))
      (block $frc (loop $frl
        (br_if $frc (i64.ge_s (local.get $k) (local.get $fraclen)))
        (i32.store8 (i32.add (local.get $out) (i32.wrap_i64 (local.get $w)))
          (i32.load8_u (i32.add (local.get $ptr)
            (i32.wrap_i64 (i64.add (i64.add (local.get $dot) (i64.const 1)) (local.get $k))))))
        (local.set $w (i64.add (local.get $w) (i64.const 1)))
        (local.set $k (i64.add (local.get $k) (i64.const 1)))
        (br $frl)))))
  (call $__rt_heap_free (local.get $ptr))
  (local.get $out) (local.get $outlen))
"#;

/// Validates `number_format`: one to four operands — the number (a float, or an int
/// php widens the way `sprintf`'s `%f` does), an optional int decimals, and optional
/// string separators — answering a string.
pub(super) fn number_format_shape_issue(function: &Function, call: &Instruction) -> Option<String> {
    if !matches!(call.operands.len(), 1 | 2 | 3 | 4) {
        return Some(format!(
            "number_format takes a number, an optional decimals and optional separators, got {} operands",
            call.operands.len()
        ));
    }
    for (index, operand) in call.operands.iter().enumerate() {
        let Some(value) = function.value(*operand) else {
            return Some("number_format operand is missing from the value table".to_string());
        };
        let ok = match index {
            0 => {
                (value.ir_type == IrType::F64 && value.php_type.codegen_repr() == PhpType::Float)
                    || (value.ir_type == IrType::I64
                        && value.php_type.codegen_repr() == PhpType::Int)
            }
            1 => value.ir_type == IrType::I64 && value.php_type.codegen_repr() == PhpType::Int,
            _ => value.ir_type == IrType::Str && value.php_type.codegen_repr() == PhpType::Str,
        };
        if !ok {
            let want = match index {
                0 => "F64/Float or I64/Int",
                1 => "I64/Int",
                _ => "Str/Str",
            };
            return Some(format!(
                "number_format operand {index} is {:?}/{:?}, expected {want}",
                value.ir_type,
                value.php_type.codegen_repr()
            ));
        }
    }
    if call.result.is_none()
        || call.result_type != IrType::Str
        || call.result_php_type.codegen_repr() != PhpType::Str
    {
        return Some(format!(
            "number_format result {:?}/{:?} is not the expected Str/Str",
            call.result_type,
            call.result_php_type.codegen_repr()
        ));
    }
    // A literal decimals is checked here, the same way `round`'s precision is: past
    // php_intpow10's exact table (22) the scale factor `__rt_pow10` builds by repeated
    // multiplication no longer matches the `pow(10.0, n)` php-src calls to the last bit,
    // and the round could answer a neighbouring double. A dynamic decimals is bounded by
    // the runtime the same way `round`'s is.
    if call.operands.len() >= 2 {
        if let Some(constant) = constant_i64_operand(function, call.operands[1]) {
            if constant.unsigned_abs() > 22 {
                return Some(format!(
                    "number_format decimals {constant} is outside php_intpow10's exact table"
                ));
            }
        }
    }
    None
}

/// Lowers `number_format`: the value (an int widened to a float the way php does),
/// the decimals (0 when absent), and the two separators — a null pointer selecting
/// php's default, the way `__rt_str_pad`'s null pad selects the default space, so a
/// module that never passes separators carries no data segment for them.
pub(super) fn lower_number_format(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let value = operand(inst, 0)?;
    let is_int = ctx.function.value(value).is_some_and(|v| {
        v.ir_type == IrType::I64 && v.php_type.codegen_repr() == PhpType::Int
    });
    ctx.emit_load_value(value)?;
    if is_int {
        ctx.fb.ins("f64.convert_i64_s", "widen the int the way php does");
    }
    ctx.fb.ins("i64.reinterpret_f64", "the exact bits the helper rounds");
    if inst.operands.len() >= 2 {
        ctx.emit_load_value(operand(inst, 1)?)?;
    } else {
        ctx.fb.ins("i64.const 0", "php's default decimals");
    }
    if inst.operands.len() >= 3 {
        ctx.emit_load_value(operand(inst, 2)?)?;
    } else {
        ctx.fb.ins("i32.const 0", "null pointer selects the default decimal point");
        ctx.fb.ins("i64.const 1", "the default point is one byte");
    }
    if inst.operands.len() >= 4 {
        ctx.emit_load_value(operand(inst, 3)?)?;
    } else {
        ctx.fb.ins("i32.const 0", "null pointer selects the default thousands separator");
        ctx.fb.ins("i64.const 1", "the default separator is one byte");
    }
    ctx.fb.ins("call $__rt_number_format", "round, render, group");
    store_result(ctx, inst)
}
