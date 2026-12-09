//! Purpose:
//! Regression for a method call on a gradual receiver whose name is also declared by an unrelated
//! one-parameter by-reference method.
//!
//! Called from:
//! - `cargo test --test codegen_tests mixed_method_surplus_arguments` through Rust's test harness.
//!
//! Key details:
//! - A one-parameter `Lexer::getType(string &$value)` lent its by-reference shape to
//!   `$extractor->getType($class, $property, $context)` on a `mixed` receiver; with the interpreter
//!   linked the call kept one operand and every real three-parameter `getType` raised
//!   "Too few arguments" (Symfony Demo blog search).
//! - Expected output is real php 8.5 output.

use crate::support::compile_and_run;

/// The same method name on unrelated classes with different arities and by-reference parameters,
/// reached through a `mixed` receiver, a dynamic name and a spread with positional and named keys.
#[test]
fn test_mixed_receiver_keeps_every_argument_beside_a_by_ref_homonym() {
    let out = compile_and_run(
        r#"<?php
final class Ctor { public function getType(string $class, string $property, array $context = []): ?string { return "ctor:$class:$property:" . count($context); } }
final class Skip { public function getType(string $class, string $property, array $context = []): ?string { return null; } }
final class One { public function getType(object $t): string { return "one"; } }
final class None { public function getType(): string { return "none"; } }
abstract class Lexer { abstract protected function getType(string &$value); public function run(string $s) { return $this->getType($s) . $s; } }
class MyLexer extends Lexer { protected function getType(string &$value) { $value .= "!"; return 7; } }
class Info {
    public function __construct(private iterable $xs) {}
    public function direct(string $c, string $p, array $ctx = []): ?string {
        foreach ($this->xs as $e) { if (null !== $v = $e->getType($c, $p, $ctx)) return $v; }
        return null;
    }
    public function one(object $o): ?string {
        foreach ($this->xs as $e) { return $e->getType($o); }
        return null;
    }
    public function zero(): ?string {
        foreach ($this->xs as $e) { return $e->getType(); }
        return null;
    }
    public function dynamic(string $m, array $args): mixed {
        foreach ($this->xs as $e) { if (null !== $v = $e->{$m}(...$args)) return $v; }
        return null;
    }
}
$i = new Info([new Skip(), new Ctor()]);
echo $i->direct("A", "b", [1, 2]), "\n";
echo $i->direct("A", "b"), "\n";
echo $i->dynamic('getType', ["A", "b", [1]]), "\n";
echo $i->dynamic('getType', ["A", "b"]), "\n";
echo $i->dynamic('getType', ['property' => "p", 'class' => "C"]), "\n";
echo (new Info([new One()]))->one(new stdClass), "\n";
echo (new Info([new None()]))->zero(), "\n";
echo (new MyLexer)->run("x"), "\n";
$ev = $argc > 5 ? "return 2;" : "return 1;";
echo eval($ev), "\n";
"#,
    );
    assert_eq!(
        out,
        "ctor:A:b:2\nctor:A:b:0\nctor:A:b:1\nctor:A:b:0\nctor:C:p:0\none\nnone\n7x!\n1\n"
    );
}
