//! Purpose:
//! Type-aware PHP expression builders shared by all generators.
//!
//! Called from:
//! - Every generator module under `gen/` through `Ctx::expr`.
//!
//! Key details:
//! - Each builder returns an expression of exactly the requested `Ty`, using only local variables that
//!   exist and operations that cannot warn in PHP 8.5 (no division by zero, no out-of-range indexes).
//! - Integer arithmetic is bounded (multiplication goes through `% 1000`) so results never overflow to float.
//! - Leaves mix literals with `$n` (the runtime argument count) so the compiler cannot fold a whole case away.

use super::{Ctx, Ty};

/// Integer literals used as leaves.
const INTS: &[i64] = &[0, 1, -1, 2, 3, 5, 7, 10, 42, 100, -17, 255, 1000];
/// String literals used as leaves.
pub const STRS: &[&str] = &[
    "", "a", "abc", "Hello", "12", "-7", "1e3", " 5", "0", "x y", "é", "日本", "A,b;C", "0.5", "007", "abcabc", "Zz",
];
/// Float literals used as leaves.
const FLOATS: &[&str] = &["0.5", "1.5", "-2.25", "3.0", "0.1", "100.0", "1.0e3", "0.0025", "-0.5"];

impl Ctx {
    /// Builds a random expression of type `ty` with nesting depth at most `depth`.
    pub fn expr(&mut self, ty: Ty, depth: u32) -> String {
        match ty {
            Ty::Int => self.int_expr(depth),
            Ty::Float => self.float_expr(depth),
            Ty::Str => self.str_expr(depth),
            Ty::Bool => self.bool_expr(depth),
            Ty::List => self.list_expr(depth),
            Ty::Map => self.map_expr(depth),
        }
    }

    /// Returns an integer literal.
    pub fn int_lit(&mut self) -> String {
        let v = *self.rng.pick(INTS);
        if v < 0 { format!("({v})") } else { v.to_string() }
    }

    /// Returns a quoted string literal from the pool.
    pub fn str_lit(&mut self) -> String {
        format!("'{}'", self.rng.pick(STRS))
    }

    /// Builds an `int` expression.
    pub fn int_expr(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.chance(1, 3) {
            return match self.rng.below(5) {
                0 => self.n_var.clone(),
                1 => self.var_of(Ty::Int).unwrap_or_else(|| self.n_var.clone()),
                2 => match self.var_of(Ty::List) {
                    Some(v) => format!("count({v})"),
                    None => self.int_lit(),
                },
                _ => self.int_lit(),
            };
        }
        let d = depth - 1;
        match self.rng.below(14) {
            0 => format!("({} + {})", self.int_expr(d), self.int_expr(d)),
            1 => format!("({} - {})", self.int_expr(d), self.int_expr(d)),
            2 => format!("(({} % 1000) * ({} % 1000))", self.int_expr(d), self.int_expr(d)),
            3 => format!("({} % ({} | 1))", self.int_expr(d), self.int_expr(d)),
            4 => format!("intdiv({}, ({} | 1))", self.int_expr(d), self.int_expr(d)),
            5 => format!("abs({})", self.int_expr(d)),
            6 => format!("max({}, {})", self.int_expr(d), self.int_expr(d)),
            7 => format!("min({}, {})", self.int_expr(d), self.int_expr(d)),
            8 => format!("({} ? {} : {})", self.bool_expr(d), self.int_expr(d), self.int_expr(d)),
            9 => format!("strlen({})", self.str_expr(d)),
            10 => format!("array_sum({})", self.list_expr(d)),
            11 => format!("({} <=> {})", self.int_expr(d), self.int_expr(d)),
            12 => format!("ord(substr(({}) . '_', 0, 1))", self.str_expr(d)),
            _ => format!("(int){}", self.str_expr(d)),
        }
    }

    /// Builds a `float` expression.
    pub fn float_expr(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.chance(1, 3) {
            return match self.rng.below(3) {
                0 => self.var_of(Ty::Float).unwrap_or_else(|| "0.5".to_string()),
                1 => format!("(float)({} % 100)", self.int_expr(0)),
                _ => self.rng.pick(FLOATS).to_string(),
            };
        }
        let d = depth - 1;
        match self.rng.below(9) {
            0 => format!("({} + {})", self.float_expr(d), self.float_expr(d)),
            1 => format!("({} - {})", self.float_expr(d), self.float_expr(d)),
            2 => format!("({} * {})", self.float_expr(d), self.float_expr(d)),
            3 => format!("({} / {})", self.float_expr(d), self.rng.pick(&["2.0", "4.0", "3.0", "-8.0", "0.5"])),
            4 => format!("round({}, {})", self.float_expr(d), self.rng.range(0, 3)),
            5 => format!("floor({})", self.float_expr(d)),
            6 => format!("sqrt(abs({}))", self.float_expr(d)),
            7 => format!("(float)({} % 1000)", self.int_expr(d)),
            _ => format!("({} ? {} : {})", self.bool_expr(d), self.float_expr(d), self.float_expr(d)),
        }
    }

    /// Builds a `string` expression.
    pub fn str_expr(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.chance(1, 3) {
            return match self.rng.below(4) {
                0 => self.var_of(Ty::Str).unwrap_or_else(|| "'k'".to_string()),
                1 => format!("(string)({} % 100)", self.int_expr(0)),
                _ => self.str_lit(),
            };
        }
        let d = depth - 1;
        match self.rng.below(17) {
            0 => format!("({} . {})", self.str_expr(d), self.str_expr(d)),
            1 => format!("strtoupper({})", self.str_expr(d)),
            2 => format!("strtolower({})", self.str_expr(d)),
            3 => format!("ucfirst({})", self.str_expr(d)),
            4 => format!("strrev({})", self.str_expr(d)),
            5 => format!("trim({})", self.str_expr(d)),
            6 => format!("substr({}, {}, {})", self.str_expr(d), self.small(), self.small()),
            7 => format!("str_repeat({}, abs({}) % 4)", self.str_expr(d), self.int_expr(d)),
            8 => format!("str_pad({}, abs({}) % 8, '-')", self.str_expr(d), self.int_expr(d)),
            9 => format!("implode(',', {})", self.list_expr(d)),
            10 => format!("(string){}", self.int_expr(d)),
            11 => format!("sprintf('%d|%s', {}, {})", self.int_expr(d), self.str_expr(d)),
            12 => format!("str_replace('a', 'b', {})", self.str_expr(d)),
            13 => format!("json_encode({})", self.list_expr(d)),
            14 => format!("({} ? {} : {})", self.bool_expr(d), self.str_expr(d), self.str_expr(d)),
            15 => format!("number_format({}, 2)", self.float_expr(d)),
            _ => format!("chr(65 + abs({}) % 26)", self.int_expr(d)),
        }
    }

    /// Returns a small signed integer literal for offsets and lengths.
    pub fn small(&mut self) -> String {
        let v = self.rng.range(-4, 4);
        if v < 0 { format!("({v})") } else { v.to_string() }
    }

    /// Builds a `bool` expression.
    pub fn bool_expr(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.chance(1, 4) {
            return match self.rng.below(3) {
                0 => self.var_of(Ty::Bool).unwrap_or_else(|| "true".to_string()),
                1 => format!("({} > {})", self.int_expr(0), self.int_expr(0)),
                _ => format!("({} > 2)", self.n_var),
            };
        }
        let d = depth - 1;
        match self.rng.below(14) {
            0 => format!("({} < {})", self.int_expr(d), self.int_expr(d)),
            1 => format!("({} == {})", self.int_expr(d), self.int_expr(d)),
            2 => format!("({} === {})", self.str_expr(d), self.str_expr(d)),
            3 => format!("(!{})", self.bool_expr(d)),
            4 => format!("({} && {})", self.bool_expr(d), self.bool_expr(d)),
            5 => format!("({} || {})", self.bool_expr(d), self.bool_expr(d)),
            6 => format!("in_array({}, {})", self.int_expr(d), self.list_expr(d)),
            7 => format!("array_key_exists({}, {})", self.str_expr(d), self.map_expr(d)),
            8 => format!("is_numeric({})", self.str_expr(d)),
            9 => format!("str_contains({}, {})", self.str_expr(d), self.str_expr(d)),
            10 => format!("str_starts_with({}, {})", self.str_expr(d), self.str_expr(d)),
            11 => format!("empty({})", self.str_expr(d)),
            12 => format!("({} == {})", self.str_expr(d), self.str_expr(d)),
            _ => format!("({} <= {})", self.float_expr(d), self.float_expr(d)),
        }
    }

    /// Builds an `array<int,int>` expression.
    pub fn list_expr(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.chance(1, 3) {
            return match self.rng.below(3) {
                0 => self.var_of(Ty::List).unwrap_or_else(|| "[1, 2]".to_string()),
                1 => {
                    let n = self.rng.below(5);
                    let items: Vec<String> = (0..n).map(|_| self.int_lit()).collect();
                    format!("[{}]", items.join(", "))
                }
                _ => format!("range(0, abs({}) % 6)", self.int_expr(0)),
            };
        }
        let d = depth - 1;
        match self.rng.below(9) {
            0 => format!("array_map(fn($x) => $x + {}, {})", self.int_lit(), self.list_expr(d)),
            1 => format!("array_values(array_filter({}, fn($x) => $x % 2 == 0))", self.list_expr(d)),
            2 => format!("array_merge({}, {})", self.list_expr(d), self.list_expr(d)),
            3 => format!("array_slice({}, {}, {})", self.list_expr(d), self.small(), self.small()),
            4 => format!("array_reverse({})", self.list_expr(d)),
            5 => format!("[...{}, {}]", self.list_expr(d), self.int_expr(d)),
            6 => format!("array_values(array_unique({}))", self.list_expr(d)),
            7 => format!("array_values({})", self.map_expr(d)),
            _ => format!("({} ? {} : {})", self.bool_expr(d), self.list_expr(d), self.list_expr(d)),
        }
    }

    /// Builds an `array<string,int>` expression.
    pub fn map_expr(&mut self, depth: u32) -> String {
        if depth == 0 || self.rng.chance(1, 3) {
            return match self.rng.below(3) {
                0 => self.var_of(Ty::Map).unwrap_or_else(|| "['a' => 1]".to_string()),
                _ => {
                    let keys = ["a", "b", "c", "k1", "k2"];
                    let n = self.rng.below(4);
                    let items: Vec<String> =
                        (0..n).map(|_| format!("'{}' => {}", self.rng.pick(&keys), self.int_lit())).collect();
                    format!("[{}]", items.join(", "))
                }
            };
        }
        let d = depth - 1;
        match self.rng.below(5) {
            0 => format!("array_merge({}, {})", self.map_expr(d), self.map_expr(d)),
            1 => format!("array_filter({}, fn($x) => $x > 0)", self.map_expr(d)),
            2 => format!("array_map(fn($x) => $x * 2, {})", self.map_expr(d)),
            3 => format!("array_slice({}, 0, {})", self.map_expr(d), self.rng.range(0, 3)),
            _ => format!("({} ? {} : {})", self.bool_expr(d), self.map_expr(d), self.map_expr(d)),
        }
    }
}
