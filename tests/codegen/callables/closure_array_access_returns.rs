//! Purpose:
//! Integration tests for an arrow function or closure, without a declared return type, whose body
//! returns an index read. The EIR re-derivation of its return type had no answer for an index
//! read and fell through to the syntactic `Int`, so `fn() => $object["k"]` printed 0.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every fixture runs under heap debug and must end clean: a typed `offsetGet` string used to
//!   leak on every `ArrayAccess` read, with or without a closure.
//! - Expected values are real `php` output for the same fixtures.

use crate::support::*;

/// Declares class `Bag`, whose `offsetGet` has the given return type and body.
fn bag(return_type: &str, body: &str) -> String {
    format!(
        r#"<?php
class Item {{ public int $n = 7; }}
class Bag implements ArrayAccess {{
    public Item $shared;
    function __construct() {{ $this->shared = new Item(); }}
    function offsetExists($o): bool {{ return true; }}
    function offsetGet($o): {return_type} {{ {body} }}
    function offsetSet($o, $v): void {{}}
    function offsetUnset($o): void {{}}
}}
"#
    )
}

/// Runs `source` under heap debug and checks its stdout and a clean leak summary.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{source}\n{}", out.stderr);
    assert_eq!(out.stdout, expected, "{source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{source}\n{}",
        out.stderr
    );
}

/// Reads `offsetGet` through an arrow function, a closure, a parameter receiver and a
/// multi-statement body, printing each result with `show`.
fn assert_every_closure_shape(return_type: &str, body: &str, show: &str, expected_one: &str) {
    let source = format!(
        r#"{}
function show($v) {{ {show} echo ";"; }}
function run(Bag $a, string $k) {{
    $arrow = fn() => $a[$k];
    show($arrow());
    $kept = $arrow();
    show($kept);
    $closure = function () use ($a, $k) {{ return $a[$k]; }};
    show($closure());
    $param = fn(Bag $b, string $q) => $b[$q];
    show($param($a, $k));
    $steps = function () use ($a, $k) {{ $q = $k; return $a[$q]; }};
    show($steps());
    $arrow();
}}
run(new Bag(), "k");
"#,
        bag(return_type, body)
    );
    assert_clean_output(&source, &expected_one.repeat(5));
}

/// The reported shape: a `string` `offsetGet` printed 0 and leaked.
#[test]
fn test_closure_returning_a_string_array_access_read() {
    assert_every_closure_shape("string", r#"return "g" . $o;"#, "var_dump($v);", "string(2) \"gk\"\n;");
}

/// An `array` `offsetGet` keeps its elements instead of being counted into an int.
#[test]
fn test_closure_returning_an_array_array_access_read() {
    assert_every_closure_shape(
        "array",
        r#"return [$o, "n" => 2, "f" => 1.5];"#,
        "echo json_encode($v);",
        r#"{"0":"k","n":2,"f":1.5};"#,
    );
}

/// A `float` `offsetGet` is not truncated.
#[test]
fn test_closure_returning_a_float_array_access_read() {
    assert_every_closure_shape("float", "return strlen($o) + 0.5;", "var_dump($v);", "float(1.5)\n;");
}

/// An object `offsetGet` returns a fresh or a shared object without a conversion warning.
#[test]
fn test_closure_returning_an_object_array_access_read() {
    let show = "echo get_class($v), $v->n;";
    assert_every_closure_shape("Item", "$x = new Item(); $x->n = strlen($o); return $x;", show, "Item1;");
    assert_every_closure_shape("Item", "return $this->shared;", show, "Item7;");
}

/// A `mixed` `offsetGet` keeps the runtime type, and a nullable one keeps null.
#[test]
fn test_closure_returning_a_mixed_or_nullable_array_access_read() {
    assert_every_closure_shape("mixed", r#"return "m" . $o;"#, "var_dump($v);", "string(2) \"mk\"\n;");
    assert_every_closure_shape("mixed", "return [1, $o];", "echo json_encode($v);", r#"[1,"k"];"#);
    assert_every_closure_shape("?string", "return null;", "var_dump($v);", "NULL\n;");
    assert_every_closure_shape("bool", r#"return $o === "k";"#, "var_dump($v);", "bool(true)\n;");
}

/// The receiver may be `$this`, a property, a call, a constructor, a subclass, the interface, an
/// element of another `ArrayAccess`, a reference capture, or a nullable or `mixed` value.
#[test]
fn test_closure_array_access_read_receiver_shapes() {
    let source = format!(
        r#"{}
class Child extends Bag {{
    public ?Bag $inner = null;
    function viaThis() {{ return fn() => $this["t"]; }}
    function viaProperty() {{ return fn() => $this->inner["p"]; }}
}}
class Nest implements ArrayAccess {{
    function offsetExists($o): bool {{ return true; }}
    function offsetGet($o): Bag {{ return new Bag(); }}
    function offsetSet($o, $v): void {{}}
    function offsetUnset($o): void {{}}
}}
function make(): Bag {{ return new Bag(); }}
function run(Bag $a, Child $c, Nest $n, ArrayAccess $i, ?Bag $o, mixed $m) {{
    $c->inner = $a;
    $fs = [
        $c->viaThis(), $c->viaProperty(), fn() => make()["c"], fn() => (new Bag())["n"],
        fn() => $c["s"], fn() => $i["i"], fn() => $n["x"]["y"], fn() => $o["o"], fn() => $m["m"],
        function () use (&$a) {{ return $a["r"]; }},
    ];
    foreach ($fs as $f) {{ echo $f(), " "; }}
    $untyped = fn($u) => $u["u"];
    echo $untyped($m), " ", implode(",", array_map(fn($k) => $a[$k], ["1", "2"])), "\n";
}}
run(new Bag(), new Child(), new Nest(), new Bag(), new Bag(), new Bag());
"#,
        bag("string", r#"return "g" . $o;"#)
    );
    assert_clean_output(&source, "gt gp gc gn gs gi gy go gm gr gu g1,g2\n");
}

/// The read keeps its type inside the expressions the return-type derivation looks through.
#[test]
fn test_closure_array_access_read_nested_in_returned_expression() {
    let source = format!(
        r#"{}
function run(Bag $a, bool $b) {{
    $list = fn() => [$a["k"], 1];
    $pick = fn() => $b ? $a["k"] : "no";
    $coalesce = fn() => $a["k"] ?? "d";
    $match = fn() => match ($b) {{ true => $a["k"], false => 1.5 }};
    $offset = fn() => $a["k"][0];
    echo json_encode($list()), $pick(), $coalesce(), $match(), $offset(), "\n";
}}
run(new Bag(), true);
run(new Bag(), false);
"#,
        bag("string", r#"return "g" . $o;"#)
    );
    assert_clean_output(&source, "[\"gk\",1]gkgkgkg\n[\"gk\",1]nogk1.5g\n");
}

/// Array and string receivers share the derivation: a nested array read as `int(1)` and a string
/// offset as 0.
#[test]
fn test_closure_returning_array_and_string_index_reads() {
    let source = r#"<?php
function run(array $n, string $s, array $h) {
    $a = fn() => $n[0];
    $b = fn() => $s[1];
    $c = fn() => $h["k"];
    $d = fn() => $h["f"];
    echo json_encode([$a(), $b(), $c(), $d()]), "\n";
}
run([[1, 2], [3]], "hey", ["k" => "v", "f" => 2.5]);
"#;
    assert_clean_output(source, "[[1,2],\"e\",\"v\",2.5]\n");
}

/// A typed `offsetGet` string is released by every consumer, outside closures too, and so is an
/// owned string used as the key of the read.
#[test]
fn test_string_array_access_read_is_released_by_each_consumer() {
    let source = format!(
        r#"{}
class Holder {{ public string $p = ""; public $q; }}
function same(string $s): string {{ return $s; }}
function run(Bag $a, ArrayAccess $i, mixed $m) {{
    $a["d"];
    echo $a["e"], $i["i"], $m["m"], " ";
    $x = $a["x"]; $y = $x; $x .= "!"; echo $x, $y, " ";
    $h = new Holder(); $h->p = $a["p"]; $h->q = $a["q"]; echo $h->p, $h->q, " ";
    $r = [$a["1"], "z" => $a["2"]]; $r[] = $a["3"]; echo implode(",", $r), " ";
    echo same($a["s"]), strtoupper($a["u"]), $a["c"] . $a["c"], $a[$a["n"]], " ";
    echo $a[same("k")], $i[same("k")], $m[same("k")], "\n";
}}
run(new Bag(), new Bag(), new Bag());
"#,
        bag("string", r#"return "g" . $o;"#)
    );
    assert_clean_output(&source, "gegigm gx!gx gpgq g1,g2,g3 gsGUgcgcggn gkgkgk\n");
}

/// A `mixed` receiver reaches an `offsetGet` whose return type is narrower than `mixed`; it used
/// to raise "Cannot use object of type Bag as array".
#[test]
fn test_mixed_receiver_reads_a_typed_offset_get() {
    for (return_type, body, expected) in [
        ("string", r#"return "g" . $o;"#, "\"gk\"\"gk\"\n"),
        ("array", "return [$o, 1.5];", "[\"k\",1.5][\"k\",1.5]\n"),
        ("float", "return 2.5;", "2.52.5\n"),
        ("Item", "return $this->shared;", "{\"n\":7}{\"n\":7}\n"),
        ("int", "return 5;", "55\n"),
        ("bool", "return true;", "truetrue\n"),
    ] {
        let source = format!(
            r#"{}
function run(mixed $m) {{
    $f = fn() => $m["k"];
    echo json_encode($m["k"]), json_encode($f()), "\n";
}}
run(new Bag());
"#,
            bag(return_type, body)
        );
        assert_clean_output(&source, expected);
    }
}

/// A nullable receiver reads through the boxed interface call; the result used to be typed as the
/// declared `string`, so it came back empty and leaked, with or without a closure.
#[test]
fn test_nullable_receiver_reads_a_typed_offset_get() {
    for (return_type, body, expected) in [
        ("string", r#"return "g" . $o;"#, "\"gk\"\"gk\"\"gk\"\n"),
        ("array", "return [$o, 1.5];", "[\"k\",1.5][\"k\",1.5][\"k\",1.5]\n"),
        ("float", "return 2.5;", "2.52.52.5\n"),
        ("Item", "return $this->shared;", "{\"n\":7}{\"n\":7}{\"n\":7}\n"),
    ] {
        let source = format!(
            r#"{}
function run(?Bag $a) {{
    $x = $a["k"];
    $f = fn() => $a["k"];
    echo json_encode($x), json_encode($f()), json_encode($a["k"] ?? null), "\n";
}}
run(new Bag());
echo json_encode((fn(?Bag $a) => @$a["k"])(null)), "\n";
"#,
            bag(return_type, body)
        );
        assert_clean_output(&source, &format!("{expected}null\n"));
    }
}
