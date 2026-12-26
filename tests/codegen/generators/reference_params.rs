//! Purpose:
//! Runs generators whose by-reference parameters outlive the caller's local variable.
//!
//! Called from:
//! - `cargo test` through the codegen integration-test harness.
//!
//! Key details:
//! - Each fixture returns the generator from the function that owns the referenced local, so a
//!   binding to that function's stack slot reads a dead frame.
//! - Every fixture must end leak clean: the generator is the last owner of the reference.

use crate::support::*;

/// Runs `source` under heap debug and asserts its output and a clean heap at exit.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A generator keeps a string, float, int, bool, array or object local alive after its function
/// returned, reads its last value and writes through the reference.
#[test]
fn test_generator_reference_params_outlive_locals_of_every_type() {
    assert_clean_output(
        r#"<?php
class Loud { public function __construct(public string $n) {} public function __destruct() { echo "~{$this->n}\n"; } }
function gs(string &$v) { yield $v; $v .= 'b'; yield $v; }
function gf(float &$v) { yield $v; $v += 1.0; yield $v; }
function gi(int &$v) { yield $v; $v++; yield $v; }
function gb(bool &$v) { yield $v ? 'yes' : 'no'; $v = !$v; yield $v ? 'yes' : 'no'; }
function ga(array &$v) { yield implode(',', $v); $v[] = 3; yield implode(',', $v); }
function gh(array &$v) { yield json_encode($v); $v['z'] = 'y'; yield json_encode($v); }
function go(?Loud &$v) { yield $v->n; $v = new Loud('second'); yield $v->n; }
function gn(?int &$v) { yield $v ?? 'null'; $v = null; yield $v ?? 'null'; }
function ms() { $v = 'x'; $g = gs($v); $v = 'local'; return $g; }
function mf() { $v = 1.5; return gf($v); }
function mi() { $v = 41; return gi($v); }
function mb() { $v = false; return gb($v); }
function ma() { $v = [1, 2]; return ga($v); }
function mh() { $v = ['a' => 1]; return gh($v); }
function mo() { $v = new Loud('first'); return go($v); }
function mn() { $v = 5; return gn($v); }
function show(Generator $g) { echo $g->current(), ' '; $g->next(); echo $g->current(), "\n"; }
show(ms()); show(mf()); show(mi()); show(mb()); show(ma()); show(mh()); show(mo()); show(mn());
$unstarted = ma(); unset($unstarted);
echo "end\n";
"#,
        "local localb\n1.5 2.5\n41 42\nno yes\n1,2 1,2,3\n{\"a\":1} {\"a\":1,\"z\":\"y\"}\n\
         first ~first\nsecond\n~second\n5 null\nend\n",
    );
}

/// Every call form that creates a generator promotes the caller's local, including an interface
/// method and a function that forwards its own by-reference parameter.
#[test]
fn test_generator_reference_params_outlive_locals_for_every_call_form() {
    assert_clean_output(
        r#"<?php
interface Source { public function read(string &$s): Iterator; }
class Lazy implements Source {
    public function read(string &$s): Iterator { yield $s; $s .= 'b'; yield $s; }
    public static function make(array &$a, float &$f) { yield count($a) + $f; $a[] = 1; $f *= 2; yield count($a) + $f; }
}
function g(string &$s) { yield $s; $s .= 'b'; yield $s; }
function forward(string &$s) { return g($s); }
function via_interface(Source $o) { $s = 'interface'; return $o->read($s); }
function via_static() { $a = [1]; $f = 0.5; return Lazy::make($a, $f); }
function via_forward() { $s = 'forward'; return forward($s); }
function via_param(string $s) { return g($s); }
function via_closure() { $s = 'closure'; $c = function (string &$s) { yield $s; $s .= 'b'; yield $s; }; return $c($s); }
function via_first_class() { $s = 'callable'; $c = g(...); return $c($s); }
function show(Iterator $values) { foreach ($values as $value) { echo $value, ' '; } echo "\n"; }
show(via_interface(new Lazy)); show(via_static());
show(via_forward()); show(via_param('param')); show(via_closure()); show(via_first_class());
"#,
        "interface interfaceb \n1.5 3 \nforward forwardb \nparam paramb \n\
         closure closureb \ncallable callableb \n",
    );
}

/// Two generators and their live caller share one variable, and a throw releases it.
#[test]
fn test_generator_reference_params_share_the_live_local() {
    assert_clean_output(
        r#"<?php
function g(string &$s, array &$a) { yield $s . count($a); $s .= 'b'; $a[] = 1; yield $s . count($a); }
function pair() { $s = 't'; $a = []; return [g($s, $a), g($s, $a)]; }
[$x, $y] = pair(); $x->current(); $x->next(); echo $y->current(), ' '; $y->next(); echo $y->current(), "\n";
function live(int $n) {
    for ($i = 0; $i < $n; $i++) {
        $s = "l$i"; $a = [$i]; $g = g($s, $a); $s .= '-'; $a[] = 2;
        foreach ($g as $value) { echo $value, ' '; }
        echo $s, count($a), "\n";
    }
}
live($argc + 1);
function fails(string &$s) { yield $s; $s .= '!'; throw new Exception($s); }
function failing() { $s = 'thrown'; return fails($s); }
$g = failing(); $g->current();
try { $g->next(); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
unset($g, $e);
"#,
        "tb1 tbb2\nl0-2 l0-b3 l0-b3\nl1-2 l1-b3 l1-b3\nthrown!\n",
    );
}
