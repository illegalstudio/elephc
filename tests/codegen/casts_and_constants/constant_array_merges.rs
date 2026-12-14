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
