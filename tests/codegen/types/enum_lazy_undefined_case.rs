//! Purpose:
//! Covers undefined enum case reads in branches PHP may skip (issue #2387).
//!
//! Called from:
//! - The codegen types integration suite.
//!
//! Key details:
//! - PHP throws `Error: Undefined constant E::NAME` only when the branch runs, so an untaken
//!   branch must compile and a taken one must throw a catchable `Error`.

use crate::support::*;

/// The issue's repro: an untaken ternary branch compiles, a taken one throws a catchable Error.
#[test]
fn test_undefined_enum_case_in_untaken_ternary_branch() {
    let out = compile_and_run(
        r#"<?php
enum E { case A; }
function pick(bool $c) { return $c ? E::A : E::Missing; }
var_dump(pick(true));
$c = true;
$x = $c ? E::A : E::Missing;
var_dump($x);
try {
    var_dump(pick(false));
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "enum(E::A)\nenum(E::A)\nError: Undefined constant E::Missing\n"
    );
}

/// `?:`, `??`, `||`, `match` arms and closures defer the error too, and constants a backed
/// enum gets from itself, a used trait or an implemented interface still resolve.
#[test]
fn test_undefined_enum_case_in_other_lazy_branches() {
    let out = compile_and_run(
        r#"<?php
namespace App;
interface HasLimit { const LIMIT = 3; }
trait Extra { const FROM_TRAIT = 4; }
enum Suit: string implements HasLimit {
    use Extra;
    case Hearts = 'h';
    const ALIAS = self::Hearts;
}
$c = true;
var_dump($c ? Suit::LIMIT : Suit::Nope, $c ? Suit::FROM_TRAIT : 0, $c ? Suit::ALIAS : null);
var_dump($c ?: Suit::Nope);
$f = fn($v) => $v ?? Suit::Gone;
var_dump($f(1));
var_dump(match ($c) { true => 1, false => Suit::Other });
var_dump($c || Suit::Missing);
try {
    $f(null);
} catch (\Error $e) {
    echo $e->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "int(3)\nint(4)\nenum(App\\Suit::Hearts)\nbool(true)\nint(1)\nint(1)\nbool(true)\nUndefined constant App\\Suit::Gone\n"
    );
}
