//! Purpose:
//! End-to-end coverage of an untyped property whose default is a real value and whose only
//! other writer stores something else (null, another type), through every kind of writer.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The checker rebound an `int` slot to the type of the one write it saw, so `public $d = 5;`
//!   with a method that only assigns `null` read back NULL before the method ever ran. A type
//!   fact has to hold for every writer and the default is one.
//! - The writes sit behind `$argc > 5` (never true) so the program cannot fold them away: the
//!   checker still sees every writer, the run only observes the default.
//! - Expected output is real `php` 8.5 output for the exact fixture text.

use super::*;

/// The reproduction.
#[test]
fn test_int_default_survives_a_null_only_writer() {
    let out = compile_and_run(
        r#"<?php
class A { public $d = 5; public function reset() { $this->d = null; } }
$a = new A;
var_dump($a->d);
if ($argc > 5) { $a->reset(); }
var_dump($a->d);
$a->reset();
var_dump($a->d);
"#,
    );
    assert_eq!(out, "int(5)\nint(5)\nNULL\n");
}

/// String and array defaults were already kept; the int default now matches them.
#[test]
fn test_scalar_string_and_array_defaults_survive_null_writers_from_a_function() {
    let out = compile_and_run(
        r#"<?php
class A { public $d = 5; public $e = "s"; public $g = [1]; }
function reset_all(A $a) { $a->d = null; $a->e = null; $a->g = null; }
$a = new A;
var_dump($a);
if ($argc > 5) { reset_all($a); }
var_dump($a->d, $a->e, $a->g);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "object(A)#1 (3) {\n",
            "  [\"d\"]=>\n",
            "  int(5)\n",
            "  [\"e\"]=>\n",
            "  string(1) \"s\"\n",
            "  [\"g\"]=>\n",
            "  array(1) {\n",
            "    [0]=>\n",
            "    int(1)\n",
            "  }\n",
            "}\n",
            "int(5)\n",
            "string(1) \"s\"\n",
            "array(1) {\n",
            "  [0]=>\n",
            "  int(1)\n",
            "}\n",
        )
    );
}

/// Float, bool, constant-expression, class-constant, inherited and static defaults, with null
/// written from a method, a static method, a free function, a closure, a subclass and a
/// dynamic property name.
#[test]
fn test_defaults_of_every_kind_survive_null_writers_of_every_kind() {
    let out = compile_and_run(
        r#"<?php
class K { const C = 7; }
class A {
    public $d = 5; public $f = 1.5; public $b = true; public $ce = 2 + 3; public $cc = K::C;
    public static $sd = 9; public static $sf = 2.5;
    public function reset() { $this->d = null; $this->f = null; $this->b = null; $this->ce = null; $this->cc = null; }
    public static function sreset() { self::$sd = null; self::$sf = null; }
}
class Base { public $inh = 3; }
class Sub extends Base { public function z() { $this->inh = null; } }
class Dyn { public $v = 6; public $w = 8; }
function freeset(A $a) { $a->d = null; }
$a = new A; $s = new Sub; $d = new Dyn;
var_dump($a->d, $a->f, $a->b, $a->ce, $a->cc, A::$sd, A::$sf, $s->inh, $d->v, $d->w);
if ($argc > 5) { $a->reset(); A::sreset(); $s->z(); freeset($a);
  $c = function () use ($d) { $d->v = null; }; $c(); $n = "w"; $d->$n = null; }
var_dump($a->d, $a->f, $a->b, $a->ce, $a->cc, A::$sd, A::$sf, $s->inh, $d->v, $d->w);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(5)\nfloat(1.5)\nbool(true)\nint(5)\nint(7)\nint(9)\nfloat(2.5)\nint(3)\nint(6)\nint(8)\n",
            "int(5)\nfloat(1.5)\nbool(true)\nint(5)\nint(7)\nint(9)\nfloat(2.5)\nint(3)\nint(6)\nint(8)\n",
        )
    );
}

/// The same shapes inside a program that unserializes: the widened path keeps the answers.
#[test]
fn test_defaults_survive_null_writers_in_a_program_that_unserializes() {
    let out = compile_and_run(
        r#"<?php
class A { public $d = 5; public $e = 1.5; public function reset() { $this->d = null; } }
class Sub extends A { public function z() { $this->e = null; } }
function freeset(A $a) { $a->d = null; }
$a = new Sub;
var_dump($a->d, $a->e);
if ($argc > 5) { $a->reset(); $a->z(); freeset($a); $c = function () use ($a) { $a->d = null; }; $c(); $n = "e"; $a->$n = null; }
var_dump($a->d, $a->e);
$a->reset(); var_dump($a->d);
$a->d = "str"; var_dump($a->d); $a->d = 2.5; var_dump($a->d);
$u = unserialize(serialize(1));
"#,
    );
    assert_eq!(
        out,
        "int(5)\nfloat(1.5)\nint(5)\nfloat(1.5)\nNULL\nstring(3) \"str\"\nfloat(2.5)\n"
    );
}

/// Evaluated code can write any value to a compiled static property: `A::$s = null` over an int
/// default reads back NULL, and the instance default stays 5.
#[test]
fn test_static_property_written_null_from_eval_reads_null() {
    let out = compile_and_run(
        r#"<?php
class A { public $d = 5; public static $s = 8; public function reset() { $this->d = null; } }
eval('$o = new A; var_dump($o->d, A::$s); $o->reset(); var_dump($o->d); A::$s = null; var_dump(A::$s);');
$a = new A; var_dump($a->d, A::$s);
if ($argc > 5) { $a->reset(); }
var_dump($a->d);
"#,
    );
    assert_eq!(out, "int(5)\nint(8)\nNULL\nNULL\nint(5)\nNULL\nint(5)\n");
}

/// A promoted constructor property with a default: the default is a writer when the argument
/// is left out.
#[test]
fn test_promoted_property_default_types_the_slot() {
    let out = compile_and_run(
        r#"<?php
class Pr { public function __construct(public $p = 4) {} }
$p = new Pr;
var_dump($p->p);
"#,
    );
    assert_eq!(out, "int(4)\n");
}

/// A promoted property written null by another method keeps the argument and the null.
#[test]
fn test_promoted_property_with_a_null_writer_keeps_the_argument() {
    let out = compile_and_run(
        r#"<?php
class Pr { public function __construct(public $p = 4) {} public function r() { $this->p = null; } }
$p = new Pr(5);
var_dump($p->p);
$p->r();
var_dump($p->p);
$q = new Pr;
var_dump($q->p);
$q->r();
var_dump($q->p);
"#,
    );
    assert_eq!(out, "int(5)\nNULL\nint(4)\nNULL\n");
}

/// Two `new` sites with different argument types: neither value is read back as the other type.
#[test]
fn test_promoted_property_widens_for_every_new_site() {
    let out = compile_and_run(
        r#"<?php
class Pr { public function __construct(public $p) {} }
$a = new Pr(5); $b = new Pr("s"); $c = new Pr(null);
var_dump($a->p, $b->p, $c->p);
class Q { public function __construct(public $p) {} public function r() { $this->p = null; } }
$d = new Q(5); $d->r(); var_dump($d->p); $e = new Q(2.5); var_dump($e->p);
"#,
    );
    assert_eq!(out, "int(5)\nstring(1) \"s\"\nNULL\nNULL\nfloat(2.5)\n");
}

/// A promoted untyped property receiving a runtime-selected callable array, a closure and a
/// callable string stays readable for each; the compiler-declared callback iterators keep their
/// `Callable` descriptor slot instead of being widened by the same `new`-site rule.
#[test]
fn test_promoted_property_accepts_callable_array_closure_and_string() {
    let out = compile_and_run(
        r#"<?php
class Gate { public function keep($v) { return $v > 1; } }
class Holder {
    public function __construct(public $cb) {}
    public function run($v) { return ($this->cb)($v) ? "y" : "n"; }
}
$m = $argc > 5 ? "nope" : "keep";
$a = new Holder([new Gate, $m]);
$b = new Holder(fn($v) => $v > 2);
$c = new Holder("is_int");
echo $a->run(2), $b->run(2), $c->run(2), "\n";
"#,
    );
    assert_eq!(out, "yny\n");
}
