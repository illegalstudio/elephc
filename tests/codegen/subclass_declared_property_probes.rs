//! Purpose:
//! Pins `isset()`, `??` and `empty()` on a property the receiver's static class does not declare
//! but a subclass does (Symfony's `ArrayNodeDefinition::createNode()` reads
//! `$this->prototype->prototype` through a `NodeDefinition`-typed property).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output is what `php -n` printed for the same program; the runtime class of
//!   the receiver decides, never its static type.

use crate::support::*;

/// The probe answers from the runtime class, for a parameter, a property chain and a nullable.
#[test]
fn test_probe_of_property_declared_only_by_a_subclass() {
    let source = r#"<?php
abstract class ND { public $pub = 1; }
class ArrND extends ND {
    public ND $prototype;
    public array $children = [];
    public function set(ND $p): static { $this->prototype = $p; return $this; }
    public function probe(): string {
        $out = [];
        $out[] = $this->prototype instanceof self && !isset($this->prototype->prototype) ? "leaf" : "nested";
        $out[] = isset($this->prototype->nothing) ? "has" : "none";
        $out[] = $this->prototype->nothing ?? "dflt";
        $out[] = $this->prototype->pub ?? "dflt";
        return implode(",", $out);
    }
}
class Leaf extends ND {}
$a = new ArrND;
$a->set(new Leaf);
echo $a->probe(), "\n";
$b = new ArrND;
$b->set((new ArrND)->set(new Leaf));
echo $b->probe(), "\n";
$c = new ArrND; $c->set(new ArrND);
echo $c->probe(), "\n";
function sub(ND $n) { return [isset($n->prototype), $n->prototype ?? "unset", empty($n->prototype)]; }
echo json_encode(sub(new Leaf)), "\n";
$r = sub((new ArrND)->set(new Leaf));
echo json_encode([$r[0], is_object($r[1]) ? get_class($r[1]) : $r[1], $r[2]]), "\n";
echo json_encode(sub(new ArrND)), "\n";
function nullable(?ND $n) { return [isset($n->prototype), $n->prototype ?? "unset"]; }
$r = nullable((new ArrND)->set(new Leaf));
echo json_encode([$r[0], is_object($r[1]) ? get_class($r[1]) : $r[1]]), "\n";
echo json_encode(nullable(null)), "\n";
echo json_encode(nullable(new Leaf)), "\n";
"#;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        "nested,none,dflt,1\nnested,none,dflt,1\nleaf,none,dflt,1\n\
         [false,\"unset\",true]\n[true,\"Leaf\",false]\n[false,\"unset\",true]\n\
         [true,\"Leaf\"]\n[false,\"unset\"]\n[false,\"unset\"]\n",
        "{}",
        output.stderr
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// isset, empty and ?? on a property only a subclass declares, in a family holding a class with __isset/__get: quiet for a class without it, magic for the class that answers it, through the shared named read.
#[test]
fn test_coalesce_and_isset_on_a_subclass_only_property_ask_the_runtime_class() {
    let source = r####"<?php
abstract class Node {
    protected ?Node $parent = null;
    public function parentIsSet(): bool { return isset($this->parent->prototype); }
    public function setParent(?Node $p): static { $this->parent = $p; return $this; }
    public function chain(): string {
        return ($this->parent instanceof self && !isset($this->parent->prototype)) ? "noproto" : "proto-or-none";
    }
}
class ArrNode extends Node {
    public ?Node $prototype = null;
    protected $hidden = 1;
    private $priv = 2;
    public $plain = 0;
    public function inside(): array { return [isset($this->hidden), isset($this->priv), isset($this->plain), empty($this->plain)]; }
}
class Other extends Node {}
class MagicNode extends Node {
    public function __isset($n) { return $n === 'prototype'; }
    public function __get($n) { return "magic:$n"; }
}
function probe(Node $n): array {
    return [isset($n->prototype), empty($n->prototype), $n->prototype ?? 'dflt', isset($n->hidden), isset($n->plain)];
}
function probeNullable(?Node $n): array { return [isset($n->prototype), $n->prototype ?? 'dflt']; }
function probeUnion(ArrNode|Other $n): array { return [isset($n->prototype), $n->prototype ?? 'dflt']; }
$a = new ArrNode;
$b = new ArrNode; $b->prototype = new Other;
echo json_encode(probe($a)), json_encode(probe($b)), json_encode(probe(new Other)), "\n";
echo json_encode(probe(new MagicNode)), "\n";
echo json_encode(probeNullable(null)), json_encode(probeNullable($a)), json_encode(probeNullable($b)), json_encode(probeNullable(new Other)), "\n";
echo json_encode(probeUnion($a)), json_encode(probeUnion($b)), json_encode(probeUnion(new Other)), "\n";
echo json_encode($a->inside()), "\n";
var_dump((new Other)->setParent($a)->parentIsSet(), (new Other)->setParent($b)->parentIsSet(), (new Other)->setParent(new Other)->parentIsSet(), (new Other)->setParent(null)->parentIsSet());
echo (new Other)->setParent($a)->chain(), (new Other)->setParent($b)->chain(), (new Other)->setParent(new Other)->chain(), (new Other)->chain(), "\n";
"####;
    let expected = r####"[false,true,"dflt",false,true][true,false,{},false,true][false,true,"dflt",false,false]
[true,false,"magic:prototype",false,false]
[false,"dflt"][false,"dflt"][true,{}][false,"dflt"]
[false,"dflt"][true,{}][false,"dflt"]
[true,true,true,true]
bool(false)
bool(true)
bool(false)
bool(false)
noprotoproto-or-nonenoprotoproto-or-none
"####;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
