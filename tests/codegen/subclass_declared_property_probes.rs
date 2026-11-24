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
