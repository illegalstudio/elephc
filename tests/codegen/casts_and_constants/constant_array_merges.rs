//! Purpose:
//! Integration or regression tests for a ternary or match whose arms all read elements of
//! constant arrays: the merged result keeps the element type rather than PHP's `int` default.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The lowering's merge typer used to answer `int` for `Q::X['a']`, so each string arm was
//!   stored through `str_to_i` and the ternary read 0.
//! - Covers class constants, global constants, nested reads, `match` arms, top-level code and
//!   `static::`, whose constant a subclass may override.
//! - Expected output is reference PHP 8.5 output for the same programs.

use super::*;

/// The reproduction: a typed return of a ternary over two class-constant array reads.
#[test]
fn test_ternary_of_class_constant_array_reads_keeps_strings() {
    let out = compile_and_run(
        r#"<?php
final class Q {
    public const array X = ['a' => 'xa'];
    public const array Y = ['a' => 'ya'];
}
function pick(bool $b): string { return $b ? Q::X['a'] : Q::Y['a']; }
function untyped(bool $b) { return $b ? Q::X['a'] : Q::Y['a']; }
function stored(bool $b): string { $v = $b ? Q::X['a'] : Q::Y['a']; return $v; }
echo pick(true), "|", pick(false), "|", untyped(true), "|", stored(false), "\n";
$b = $argc > 0;
echo $b ? Q::X['a'] : Q::Y['a'], "\n";
"#,
    );
    assert_eq!(out, "xa|ya|xa|ya\nxa\n");
}

/// `match` arms and a method choosing one of two arrays by key, as AIC's profiler did.
#[test]
fn test_match_and_keyed_class_constant_array_reads_keep_strings() {
    let out = compile_and_run(
        r#"<?php
enum Q { case Rows; case List; }
final class P {
    private const array PG = ['List' => 'pg list', 'Rows' => 'pg rows'];
    private const array LITE = ['List' => 'lite list', 'Rows' => 'lite rows'];
    public function sql(Q $q, bool $lite): string { return $lite ? self::LITE[$q->name] : self::PG[$q->name]; }
    public function arm(bool $lite): string { return match ($lite) { true => self::LITE['Rows'], false => self::PG['Rows'] }; }
}
$p = new P();
echo $p->sql(Q::List, false), "|", $p->sql(Q::Rows, true), "|", $p->arm(true), "|", $p->arm(false), "\n";
"#,
    );
    assert_eq!(out, "pg list|lite rows|lite rows|pg rows\n");
}

/// Global constant arrays and int elements merge by their element types too.
#[test]
fn test_ternary_of_global_constant_array_reads_keeps_element_types() {
    let out = compile_and_run(
        r#"<?php
const C = ['a' => 'ca'];
const D = ['a' => 'da'];
const N = ['a' => 7];
const M = ['a' => 9];
function g(bool $b): string { return $b ? C['a'] : D['a']; }
function n(bool $b): int { return $b ? N['a'] : M['a']; }
echo g(true), "|", g(false), "|", n(true) + n(false), "\n";
"#,
    );
    assert_eq!(out, "ca|da|16\n");
}

/// A `static::` read resolves the subclass's override at run time.
#[test]
fn test_ternary_of_static_constant_array_reads_follows_the_override() {
    let out = compile_and_run(
        r#"<?php
class Base {
    public const array X = ['a' => 'base'];
    public function pick(bool $b): string { return $b ? static::X['a'] : self::X['a']; }
}
final class Child extends Base {
    public const array X = ['a' => 'child'];
}
echo (new Base())->pick(true), "|", (new Child())->pick(true), "|", (new Child())->pick(false), "\n";
"#,
    );
    assert_eq!(out, "base|child|base\n");
}

/// A nested read is typed by the element its inner read yields, for constant and local arrays.
#[test]
fn test_ternary_of_nested_array_reads_keeps_the_element_type() {
    let out = compile_and_run(
        r#"<?php
class K { const X = ["a" => ["b" => "xb"]]; const Y = ["a" => ["b" => "yb"]]; }
function g(bool $b): string { return $b ? K::X["a"]["b"] : K::Y["a"]["b"]; }
function l(bool $b): string {
    $m = ["a" => ["b" => "lb"]];
    $n = ["a" => ["b" => "nb"]];
    return $b ? $m["a"]["b"] : $n["a"]["b"];
}
echo g(true), g(false), "|", l(true), l(false), "\n";
"#,
    );
    assert_eq!(out, "xbyb|lbnb\n");
}

/// A class, interface or enum constant that aliases another one is typed by its target, so int
/// and float elements stay numbers and string elements stay strings.
#[test]
fn test_aliased_constant_array_reads_keep_the_element_type() {
    let out = compile_and_run(
        r#"<?php
const GA = [8];
interface I { const B = [6]; const BB = self::B; }
class Q implements I {
    const A = [7]; const X = self::A; const Y = self::A; const XX = self::X;
    const N = ["k" => ["z" => 3]]; const NX = self::N;
    const F = [1.5]; const FX = self::F;
    const S = ["yes"]; const SX = self::S; const SY = self::S;
    const G = GA; const G2 = GA;
    const ONE = 1; const ONE2 = self::ONE; const NUL = null; const NUL2 = self::NUL;
}
class K extends Q { const A = ["shadow"]; const Z = parent::A; const W = I::BB; }
enum En { case C; const L = [2]; const M = self::L; const D = self::C; }
var_dump([Q::X[0]], Q::X[0] ?: Q::Y[0], [Q::XX[0]], [K::X[0]]);
var_dump([Q::NX["k"]["z"]], [K::Z[0]], [K::W[0]], [En::M[0]]);
var_dump([Q::FX[0]], Q::FX[0] ?: Q::F[0]);
var_dump([Q::SX[0]], Q::SX[0] ?: Q::SY[0]);
var_dump([Q::G[0]], Q::G[0] ?: Q::G2[0]);
var_dump([Q::ONE2, Q::ONE2], [Q::NUL2], [En::D]);
"#,
    );
    let list = |values: &[&str]| {
        let items: String = values
            .iter()
            .enumerate()
            .map(|(index, value)| format!("  [{index}]=>\n  {value}\n"))
            .collect();
        format!("array({}) {{\n{items}}}\n", values.len())
    };
    let expected = [
        list(&["int(7)"]),
        "int(7)\n".to_string(),
        list(&["int(7)"]),
        list(&["int(7)"]),
        list(&["int(3)"]),
        list(&["int(7)"]),
        list(&["int(6)"]),
        list(&["int(2)"]),
        list(&["float(1.5)"]),
        "float(1.5)\n".to_string(),
        list(&["string(3) \"yes\""]),
        "string(3) \"yes\"\n".to_string(),
        list(&["int(8)"]),
        "int(8)\n".to_string(),
        list(&["int(1)", "int(1)"]),
        list(&["NULL"]),
        list(&["enum(En::C)"]),
    ]
    .concat();
    assert_eq!(out, expected);
}

/// A global constant that aliases a class constant, or is computed from one, is typed by the value
/// its initializer lowers to: directly, through a class constant that aliases it, and in a merge.
#[test]
fn test_global_constant_aliases_keep_the_value_type() {
    let source = r#"<?php
class A { const S = "yes"; const F = 2.5; const L = [1.5]; const N = null; }
const G = A::S; const GG = G; const GF = A::F; const GL = A::L; const GN = A::N;
const GC = A::S . "!"; const GP = A::F + 1; const GE = A::L[0];
class Q { const X = G; const Y = self::X; const Z = GF; const W = self::Z; const P = GP; const L = GL; }
echo json_encode([[Q::X], [Q::Y], [Q::W], [Q::P], [Q::L[0]]]), "\n";
echo json_encode([[G], [GG], [GF], [GL[0]], [GN], [GC], [GP], [GE]]), "\n";
echo json_encode([["k" => G], ["k" => GG], ["k" => GF], ["k" => GC], ["k" => GP], ["k" => Q::Y]]), "\n";
echo json_encode([(array) G, (array) GF, (array) Q::Y]), "\n";
var_dump(Q::Y ?: Q::X, GF ?: 1, GC ?: "n", GP ?: "z", $argc ? GL[0] : GE);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "[[\"yes\"],[\"yes\"],[2.5],[3.5],[1.5]]\n",
            "[[\"yes\"],[\"yes\"],[2.5],[1.5],[null],[\"yes!\"],[3.5],[1.5]]\n",
            "[{\"k\":\"yes\"},{\"k\":\"yes\"},{\"k\":2.5},{\"k\":\"yes!\"},{\"k\":3.5},{\"k\":\"yes\"}]\n",
            "[[\"yes\"],[2.5],[\"yes\"]]\n",
            "string(3) \"yes\"\nfloat(2.5)\nstring(4) \"yes!\"\nfloat(3.5)\nfloat(1.5)\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A global constant chosen by a ternary over another constant keeps its branch type.
#[test]
fn test_global_constant_ternary_keeps_the_value_type() {
    let out = compile_and_run(
        r#"<?php
class A { const N = null; }
const GT = A::N ? "on" : "off";
class Q { const T = GT; }
echo json_encode([[GT], [Q::T], ["k" => GT]]), " ", GT ?: 0, "\n";
"#,
    );
    assert_eq!(out, "[[\"off\"],[\"off\"],{\"k\":\"off\"}] off\n");
}
