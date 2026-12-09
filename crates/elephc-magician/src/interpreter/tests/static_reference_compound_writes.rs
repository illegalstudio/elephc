//! Purpose:
//! Interpreter tests pinning compound and increment writes through a local bound by reference to
//! a place that has no cell shared with it: a static property, an object property or an element.
//!
//! Called from:
//! - `cargo test -p elephc-magician interpreter::tests::static_reference_compound_writes`.
//!
//! Key details:
//! - Every expected string is `php -n` 8.5.10's output on the same fragment.
//! - A plain `$s['k'] = v` through the alias always reached the place's own storage; the
//!   element compound (`$s['k'] .= 'b'`) and the local increment (`$w++`) updated the local only,
//!   so the property kept its old value and the write was silently lost.

use super::super::*;
use super::support::*;

/// Runs one fragment and returns what it echoed.
fn out(fragment: &[u8]) -> String {
    let program = parse_fragment(fragment).expect("parse reference write fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program(&program, &mut scope, &mut values).expect("execute reference write fragment");
    values.output.clone()
}

/// Verifies an element compound write through the alias reaches the static property.
///
/// `php -n` 8.5.10 prints `ab|11|c|ab`.
#[test]
fn an_element_compound_write_through_the_alias_reaches_the_static() {
    assert_eq!(
        out(
            br#"class H { public static array $a = ['x' => 'a']; public static $arr = [1, 2]; public static $deep = ['x' => ['y' => 'a']]; }
$s = &H::$a; $s['x'] .= 'b'; echo H::$a['x'], '|';
$t = &H::$arr; $t[0] += 10; echo H::$arr[0], '|';
$s['x'] = 'c'; echo H::$a['x'], '|';
$d = &H::$deep; $d['x']['y'] .= 'b'; echo H::$deep['x']['y'];"#
        ),
        "ab|11|c|ab",
    );
}

/// Verifies the same write reaches an object property and an array element the alias names.
///
/// `php -n` 8.5.10 prints `ab|ab`.
#[test]
fn an_element_compound_write_through_the_alias_reaches_a_property_and_an_element() {
    assert_eq!(
        out(
            br#"class O { public $p = ['x' => 'a']; }
$o = new O; $s = &$o->p; $s['x'] .= 'b'; echo $o->p['x'], '|';
$a = [['x' => 'a']]; $e = &$a[0]; $e['x'] .= 'b'; echo $a[0]['x'];"#
        ),
        "ab|ab",
    );
}

/// Verifies a scalar increment, decrement and compound write reach the static property.
///
/// `php -n` 8.5.10 prints `2|1|7|3`.
#[test]
fn a_scalar_increment_through_the_alias_reaches_the_static() {
    assert_eq!(
        out(
            br#"class H { public static $a = 1; public static $b = 2; public static $c = 1; public static $d = 1; }
$w = &H::$a; $w++; echo H::$a, '|';
$x = &H::$b; $x--; echo H::$b, '|';
$y = &H::$c; $y += 5; $y++; echo H::$c, '|';
$z = &H::$d; ++$z; ++$z; echo H::$d;"#
        ),
        "2|1|7|3",
    );
}

/// Verifies a scalar increment through an alias of an object property and of an element.
///
/// `php -n` 8.5.10 prints `6|8`.
#[test]
fn a_scalar_increment_through_the_alias_reaches_a_property_and_an_element() {
    assert_eq!(
        out(
            br#"class O { public $n = 5; }
$o = new O; $p = &$o->n; $p++; echo $o->n, '|';
$a = [7]; $e = &$a[0]; $e++; echo $a[0];"#
        ),
        "6|8",
    );
}
