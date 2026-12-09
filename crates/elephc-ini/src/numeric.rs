//! Purpose:
//! The numeric-string rules the INI parser borrows from php-src: `_is_numeric_string_ex`,
//! `zend_strtod`'s prefix grammar, C `atoi` and `strtoul` with base 0.
//!
//! Called from:
//! - `crate::parser` (typed-mode number normalisation, `|`/`&`/`^` operands) and
//!   `crate::session` (numeric array offsets).
//!
//! Key details:
//! - `numeric_string` is a line-by-line port of `Zend/zend_operators.c`, including its quirks:
//!   the `ptr = e++` step after an exponent sign, the `strcmp` against `9223372036854775808`
//!   that sees trailing bytes, and the digit cap that applies only when a double is wanted.
//! - Reading past the end of the input yields NUL, as a C string terminator does.

/// What `_is_numeric_string_ex` recognised.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Numeric {
    /// An integer that fits `zend_long`.
    Long(i64),
    /// A double, flagged when the digits overflowed an integer.
    Double { value: f64, overflow: bool },
}

const MAX_LENGTH_OF_LONG: usize = 20;
const LONG_MIN_DIGITS: &[u8] = b"9223372036854775808";

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Parses the longest `zend_strtod` prefix starting at `start`; returns the value and the end.
fn strtod_prefix(input: &[u8], start: usize) -> (f64, usize) {
    let at = |i: usize| input.get(i).copied().unwrap_or(0);
    let mut p = start;
    if matches!(at(p), b'+' | b'-') {
        p += 1;
    }
    let digits_start = p;
    while at(p).is_ascii_digit() {
        p += 1;
    }
    let int_digits = p - digits_start;
    let mut frac_digits = 0;
    if at(p) == b'.' {
        let q = p + 1;
        let mut r = q;
        while at(r).is_ascii_digit() {
            r += 1;
        }
        frac_digits = r - q;
        if int_digits > 0 || frac_digits > 0 {
            p = r;
        }
    }
    if int_digits == 0 && frac_digits == 0 {
        return (0.0, start);
    }
    if matches!(at(p), b'e' | b'E') {
        let mut q = p + 1;
        if matches!(at(q), b'+' | b'-') {
            q += 1;
        }
        if at(q).is_ascii_digit() {
            while at(q).is_ascii_digit() {
                q += 1;
            }
            p = q;
        }
    }
    let text = std::str::from_utf8(&input[start..p]).unwrap_or("0");
    (text.parse::<f64>().unwrap_or(0.0), p)
}

/// Port of `_is_numeric_string_ex(str, len, &lval, dval?, allow_errors = false, &overflow)`.
///
/// `with_dval` mirrors whether the caller passed a double out-parameter, which changes how
/// far the digit scan runs before it gives up on an integer.
pub(crate) fn numeric_string(input: &[u8], with_dval: bool) -> Option<Numeric> {
    #[derive(Clone, Copy)]
    enum Step {
        LoopCond,
        CheckDigits,
        AfterLoop,
        ProcessDouble,
        Tail,
    }
    if input.is_empty() {
        return None;
    }
    let at = |i: usize| input.get(i).copied().unwrap_or(0);
    let mut str_i = 0usize;
    let mut length = input.len();
    while is_space(at(str_i)) {
        str_i += 1;
        length -= 1;
    }
    let mut ptr = str_i;
    let mut neg = false;
    if at(ptr) == b'-' {
        neg = true;
        ptr += 1;
    } else if at(ptr) == b'+' {
        ptr += 1;
    }

    let mut digits = 0usize;
    let mut dp_or_e: i32 = 0;
    let mut tmp: u64 = 0;
    let mut local_dval = 0.0f64;
    let mut is_double = false;
    let mut overflow = false;
    let mut step;
    if at(ptr).is_ascii_digit() {
        while at(ptr) == b'0' {
            ptr += 1;
        }
        step = Step::LoopCond;
    } else if at(ptr) == b'.' && at(ptr + 1).is_ascii_digit() {
        step = Step::ProcessDouble;
    } else {
        return None;
    }
    loop {
        match step {
            Step::LoopCond => {
                step = if digits >= MAX_LENGTH_OF_LONG && with_dval {
                    Step::AfterLoop
                } else {
                    Step::CheckDigits
                };
            }
            Step::CheckDigits => {
                let c = at(ptr);
                if c.is_ascii_digit() {
                    tmp = tmp.wrapping_mul(10).wrapping_add(u64::from(c - b'0'));
                    digits += 1;
                    ptr += 1;
                    step = Step::LoopCond;
                } else if c == b'.' && dp_or_e < 1 {
                    step = Step::ProcessDouble;
                } else if (c == b'e' || c == b'E') && dp_or_e < 2 {
                    let mut e = ptr + 1;
                    if at(e) == b'-' || at(e) == b'+' {
                        ptr = e;
                        e += 1;
                    }
                    step = if at(e).is_ascii_digit() { Step::ProcessDouble } else { Step::AfterLoop };
                } else {
                    step = Step::AfterLoop;
                }
            }
            Step::AfterLoop => {
                if digits >= MAX_LENGTH_OF_LONG {
                    overflow = true;
                    dp_or_e = -1;
                    step = Step::ProcessDouble;
                } else {
                    step = Step::Tail;
                }
            }
            Step::ProcessDouble => {
                is_double = true;
                if with_dval {
                    let (value, end) = strtod_prefix(input, str_i);
                    local_dval = value;
                    ptr = end;
                    step = Step::Tail;
                } else if dp_or_e != -1 {
                    dp_or_e = if at(ptr) == b'.' { 1 } else { 2 };
                    ptr += 1;
                    step = Step::CheckDigits;
                } else {
                    step = Step::Tail;
                }
            }
            Step::Tail => break,
        }
    }

    let mut end = str_i + length;
    if ptr != end {
        let mut endptr = ptr;
        while is_space(at(endptr)) {
            endptr += 1;
            end -= 1;
        }
        if ptr != end {
            return None;
        }
    }

    if !is_double {
        if digits == MAX_LENGTH_OF_LONG - 1 {
            let mut cmp = 0i32;
            for (i, expected) in LONG_MIN_DIGITS.iter().enumerate() {
                let got = at(ptr - digits + i);
                if got != *expected {
                    cmp = i32::from(got) - i32::from(*expected);
                    break;
                }
            }
            if cmp == 0 {
                cmp = i32::from(at(ptr));
            }
            if !(cmp < 0 || (cmp == 0 && at(str_i) == b'-')) {
                let (value, _) = strtod_prefix(input, str_i);
                let _ = with_dval;
                return Some(Numeric::Double { value, overflow: true });
            }
        }
        let value = if neg { tmp.wrapping_neg() } else { tmp };
        Some(Numeric::Long(value as i64))
    } else {
        Some(Numeric::Double { value: local_dval, overflow })
    }
}

/// C `atoi`: leading whitespace, an optional sign, decimal digits; truncated to `int`.
pub(crate) fn atoi(input: &[u8]) -> i32 {
    let at = |i: usize| input.get(i).copied().unwrap_or(0);
    let mut p = 0;
    while is_space(at(p)) {
        p += 1;
    }
    let mut neg = false;
    if at(p) == b'-' {
        neg = true;
        p += 1;
    } else if at(p) == b'+' {
        p += 1;
    }
    let mut value: i128 = 0;
    while at(p).is_ascii_digit() {
        value = (value * 10 + i128::from(at(p) - b'0')).min(i128::from(i64::MAX) + 1);
        p += 1;
    }
    let signed = if neg { -value } else { value };
    let clamped = signed.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    clamped as i32
}

/// C `strtoul(str, NULL, 0)`: whitespace, a sign, then `0x` hex, a leading `0` octal or decimal.
pub(crate) fn strtoul_base0(input: &[u8]) -> u64 {
    let at = |i: usize| input.get(i).copied().unwrap_or(0);
    let mut p = 0;
    while is_space(at(p)) {
        p += 1;
    }
    let mut neg = false;
    if at(p) == b'-' {
        neg = true;
        p += 1;
    } else if at(p) == b'+' {
        p += 1;
    }
    let mut base = 10u64;
    if at(p) == b'0' {
        if matches!(at(p + 1), b'x' | b'X') && at(p + 2).is_ascii_hexdigit() {
            base = 16;
            p += 2;
        } else {
            base = 8;
        }
    }
    let mut value: u64 = 0;
    let mut overflow = false;
    loop {
        let digit = match at(p) {
            c @ b'0'..=b'9' => u64::from(c - b'0'),
            c @ b'a'..=b'f' => u64::from(c - b'a') + 10,
            c @ b'A'..=b'F' => u64::from(c - b'A') + 10,
            _ => break,
        };
        if digit >= base {
            break;
        }
        match value.checked_mul(base).and_then(|v| v.checked_add(digit)) {
            Some(v) => value = v,
            None => overflow = true,
        }
        p += 1;
    }
    if overflow {
        return u64::MAX;
    }
    if neg {
        value.wrapping_neg()
    } else {
        value
    }
}
