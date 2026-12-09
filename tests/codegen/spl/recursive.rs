//! Purpose:
//! End-to-end tests for SPL recursive iterator classes.
//! Covers recursive array storage, recursive filters, parent filtering, and traversal modes.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the SPL test module.
//!
//! Key details:
//! - RecursiveArrayIterator children are built from runtime mixed array values.
//! - RecursiveIteratorIterator keeps live stack cursors for depth and sub-iterator access.

use crate::support::*;

/// Verifies that recursive classes are declared and implement contracts.
#[test]
fn test_recursive_classes_are_declared_and_implement_contracts() {
    let out = compile_and_run(
        r#"<?php
function has_name(array $names, string $target): bool {
    foreach ($names as $name) {
        if ($name === $target) {
            return true;
        }
    }
    return false;
}

var_dump(class_exists("RecursiveArrayIterator"));
var_dump(class_exists("RecursiveFilterIterator"));
var_dump(class_exists("RecursiveCallbackFilterIterator"));
var_dump(class_exists("RecursiveIteratorIterator"));
var_dump(class_exists("ParentIterator"));
$names = spl_classes();
var_dump(has_name($names, "RecursiveArrayIterator"));
var_dump(has_name($names, "RecursiveFilterIterator"));
var_dump(has_name($names, "RecursiveCallbackFilterIterator"));
var_dump(has_name($names, "RecursiveIteratorIterator"));
var_dump(has_name($names, "ParentIterator"));
var_dump(new RecursiveArrayIterator([]) instanceof ArrayIterator);
var_dump(new RecursiveArrayIterator([]) instanceof RecursiveIterator);
$filter = new RecursiveCallbackFilterIterator(new RecursiveArrayIterator([]), function($current, $key, $iterator) {
    return true;
});
var_dump($filter instanceof CallbackFilterIterator);
var_dump($filter instanceof RecursiveIterator);
var_dump(new RecursiveIteratorIterator(new RecursiveArrayIterator([])) instanceof OuterIterator);
var_dump(new ParentIterator(new RecursiveArrayIterator([])) instanceof RecursiveFilterIterator);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
        )
    );
}

/// Verifies RecursiveTreeIterator metadata, inheritance, constants, and prefix configuration.
#[test]
fn test_recursive_tree_iterator_builtin_surface() {
    let out = compile_and_run(
        r#"<?php
$tree = new RecursiveTreeIterator(new RecursiveArrayIterator([]));
$tree->setPrefixPart(RecursiveTreeIterator::PREFIX_LEFT, "> ");
var_dump(class_exists("RecursiveTreeIterator"));
var_dump($tree instanceof RecursiveIteratorIterator);
echo RecursiveTreeIterator::BYPASS_KEY, ":", RecursiveTreeIterator::PREFIX_RIGHT;
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\n8:5");
}

/// `RecursiveTreeIterator` renders php's ASCII tree: `SELF_FIRST` over a `RecursiveCachingIterator`,
/// each line `prefix . entry . postfix` with `|`/`\` parts chosen by each level's `hasNext()`,
/// `Array` for an array entry, raw keys under the default `BYPASS_KEY`. It used to be an empty
/// shell over `RecursiveIteratorIterator` that printed the leaves only, without any prefix.
#[test]
fn test_recursive_tree_iterator_renders_the_tree() {
    let out = compile_and_run(
        r#"<?php
$data = ['a' => ['b' => 1, 'd' => [5]], 'c' => 2];
foreach (new RecursiveTreeIterator(new RecursiveArrayIterator($data)) as $k => $line) {
    echo $k, " => ", $line, "\n";
}
$t = new RecursiveTreeIterator(new RecursiveArrayIterator([1]));
try { $t->setPrefixPart(7, "x"); } catch (ValueError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$t->setPrefixPart(RecursiveTreeIterator::PREFIX_LEFT, "> ");
$t->setPostfix(" <");
foreach ($t as $k => $v) { echo "$k=$v\n"; }
$keys = new RecursiveTreeIterator(new RecursiveArrayIterator(["x" => [1, 2]]), 0);
foreach ($keys as $k => $v) { echo "$k => $v\n"; }
echo get_class($keys->getInnerIterator()), "\n";
"#,
    );
    assert_eq!(
        out,
        "a => |-Array\nb => | |-1\nd => | \\-Array\n0 => |   \\-5\nc => \\-2\n\
         ValueError: RecursiveTreeIterator::setPrefixPart(): Argument #1 ($part) must be a RecursiveTreeIterator::PREFIX_* constant\n\
         0=> \\-1 <\n\
         \\-x => \\-Array\n  |-0 =>   |-1\n  \\-1 =>   \\-2\n\
         RecursiveCachingIterator\n"
    );
}

/// Verifies that recursive array iterator children from mixed values.
#[test]
fn test_recursive_array_iterator_children_from_mixed_values() {
    let out = compile_and_run(
        r#"<?php
$it = new RecursiveArrayIterator(["a" => ["x" => 1], "b" => 2]);
$it->rewind();
echo $it->key();
echo $it->hasChildren() ? ":children:" : ":leaf:";
$child = $it->getChildren();
echo $child instanceof RecursiveArrayIterator ? "child:" : "bad:";
foreach ($child as $key => $value) {
    echo $key;
    echo "=";
    echo $value;
}
$it->next();
echo $it->key();
echo $it->hasChildren() ? ":bad" : ":leaf";
"#,
    );
    assert_eq!(out, "a:children:child:x=1b:leaf");
}

/// Verifies that recursive iterator iterator traversal modes.
#[test]
fn test_recursive_iterator_iterator_traversal_modes() {
    let out = compile_and_run(
        r#"<?php
function dump_value(mixed $value): void {
    echo gettype($value) === "array" ? "array" : $value;
}

$data = ["a" => ["x" => 1, "y" => ["z" => 2]], "b" => 3];

echo "leaves:";
$leaves = new RecursiveIteratorIterator(new RecursiveArrayIterator($data));
foreach ($leaves as $key => $value) {
    echo $leaves->getDepth();
    echo ":";
    echo $key;
    echo "=";
    dump_value($value);
    echo ";";
}

echo "self:";
$self = new RecursiveIteratorIterator(
    new RecursiveArrayIterator(["a" => ["x" => 1], "b" => 2]),
    RecursiveIteratorIterator::SELF_FIRST
);
foreach ($self as $key => $value) {
    echo $self->getDepth();
    echo ":";
    echo $key;
    echo "=";
    dump_value($value);
    echo ";";
}

echo "child:";
$child = new RecursiveIteratorIterator(
    new RecursiveArrayIterator(["a" => ["x" => 1], "b" => 2]),
    RecursiveIteratorIterator::CHILD_FIRST
);
foreach ($child as $key => $value) {
    echo $child->getDepth();
    echo ":";
    echo $key;
    echo "=";
    dump_value($value);
    echo ";";
}
"#,
    );
    assert_eq!(
        out,
        concat!(
            "leaves:1:x=1;2:z=2;0:b=3;",
            "self:0:a=array;1:x=1;0:b=2;",
            "child:1:x=1;0:a=array;0:b=2;",
        )
    );
}

/// Verifies that recursive iterator iterator sees source mutation after rewind.
#[test]
fn test_recursive_iterator_iterator_sees_source_mutation_after_rewind() {
    let out = compile_and_run(
        r#"<?php
$root = new RecursiveArrayIterator(["a" => ["x" => 1]]);
$it = new RecursiveIteratorIterator($root, RecursiveIteratorIterator::SELF_FIRST);
$it->rewind();
$root["b"] = 2;
while ($it->valid()) {
    echo $it->getDepth();
    echo ":";
    echo $it->key();
    echo ";";
    $it->next();
}
"#,
    );
    assert_eq!(out, "0:a;1:x;0:b;");
}

/// Verifies that recursive iterator iterator sub iterators track live cursors.
#[test]
fn test_recursive_iterator_iterator_sub_iterators_track_live_cursors() {
    let out = compile_and_run(
        r#"<?php
$it = new RecursiveIteratorIterator(
    new RecursiveArrayIterator(["a" => ["x" => 1], "b" => 2]),
    RecursiveIteratorIterator::SELF_FIRST
);
foreach ($it as $key => $value) {
    echo $it->getDepth();
    echo ":";
    echo $key;
    echo ":";
    echo $it->getInnerIterator()->key();
    echo ":";
    echo $it->getSubIterator()->key();
    if ($it->getDepth() > 0) {
        echo ":";
        echo $it->getSubIterator(0)->key();
        echo ":";
        echo $it->getSubIterator(1)->key();
    }
    echo ";";
}
"#,
    );
    assert_eq!(out, "0:a:a:a;1:x:x:x:a:x;0:b:b:b;");
}

/// Verifies that recursive callback filter iterator preserves callback for children.
#[test]
fn test_recursive_callback_filter_iterator_preserves_callback_for_children() {
    let out = compile_and_run(
        r#"<?php
$min = 1;
$filter = new RecursiveCallbackFilterIterator(
    new RecursiveArrayIterator(["a" => ["x" => 1, "y" => 2], "b" => 3]),
    function($current, $key, $iterator) use ($min): bool {
        return gettype($current) === "array" || $current > $min;
    }
);
$it = new RecursiveIteratorIterator($filter);
foreach ($it as $key => $value) {
    echo $key;
    echo "=";
    echo $value;
    echo ";";
}
"#,
    );
    assert_eq!(out, "y=2;b=3;");
}

/// Verifies that recursive callback filter children preserve branch-selected descriptor env.
#[test]
fn test_recursive_callback_filter_iterator_preserves_branch_selected_descriptor_env() {
    let out = compile_and_run(
        r#"<?php
class RecursiveGate {
    private int $min;
    private string $tag;

    public function __construct(int $min, string $tag) {
        $this->min = $min;
        $this->tag = $tag;
    }

    public function keep(mixed $current, mixed $key, Iterator $iterator): bool {
        echo $this->tag;
        echo $key;
        echo ";";
        if (gettype($current) === "array") {
            return true;
        }
        return $current > $this->min;
    }
}

$left = new RecursiveGate(1, "L");
$right = new RecursiveGate(2, "R");
$useRight = true;
$filter = new RecursiveCallbackFilterIterator(
    new RecursiveArrayIterator(["a" => ["x" => 1, "y" => 2, "z" => 3], "b" => 4]),
    $useRight ? $right->keep(...) : $left->keep(...)
);
$it = new RecursiveIteratorIterator($filter);
foreach ($it as $key => $value) {
    echo "out:";
    echo $key;
    echo "=";
    echo $value;
    echo ";";
}
"#,
    );
    assert_eq!(out, "Ra;Rx;Ry;Rz;out:z=3;Rb;out:b=4;");
}

/// Verifies that recursive callback filter children keep a runtime-selected callable array.
#[test]
fn test_recursive_callback_filter_iterator_runtime_selected_callable_array() {
    let out = compile_and_run(
        r#"<?php
class RuntimeRecursiveGate {
    private int $min;
    private string $tag;

    public function __construct(int $min, string $tag) {
        $this->min = $min;
        $this->tag = $tag;
    }

    public function keep(mixed $current, mixed $key, Iterator $iterator): bool {
        echo $this->tag;
        echo $key;
        echo ";";
        if (gettype($current) === "array") {
            return true;
        }
        return $current > $this->min;
    }
}

$gate = new RuntimeRecursiveGate(1, "D");
$method = "keep";
$callback = [$gate, $method];
$filter = new RecursiveCallbackFilterIterator(
    new RecursiveArrayIterator(["a" => ["x" => 1, "y" => 2, "z" => 3], "b" => 4]),
    $callback
);
$callback = [new RuntimeRecursiveGate(3, "E"), $method];
$it = new RecursiveIteratorIterator($filter);
foreach ($it as $key => $value) {
    echo "out:";
    echo $key;
    echo "=";
    echo $value;
    echo ";";
}
"#,
    );
    assert_eq!(out, "Da;Dx;Dy;out:y=2;Dz;out:z=3;Db;out:b=4;");
}

/// Verifies that recursive callback filter children keep a runtime-selected callable-array literal.
#[test]
fn test_recursive_callback_filter_iterator_runtime_selected_callable_array_literal() {
    let out = compile_and_run(
        r#"<?php
class RuntimeRecursiveLiteralGate {
    private int $min;
    private string $tag;

    public function __construct(int $min, string $tag) {
        $this->min = $min;
        $this->tag = $tag;
    }

    public function keep(mixed $current, mixed $key, Iterator $iterator): bool {
        echo $this->tag;
        echo $key;
        echo ";";
        if (gettype($current) === "array") {
            return true;
        }
        return $current > $this->min;
    }
}

$gate = new RuntimeRecursiveLiteralGate(1, "Q");
$method = "keep";
$filter = new RecursiveCallbackFilterIterator(
    new RecursiveArrayIterator(["a" => ["x" => 1, "y" => 2, "z" => 3], "b" => 4]),
    [$gate, $method]
);
$gate = null;
$it = new RecursiveIteratorIterator($filter);
foreach ($it as $key => $value) {
    echo "out:";
    echo $key;
    echo "=";
    echo $value;
    echo ";";
}
"#,
    );
    assert_eq!(out, "Qa;Qx;Qy;out:y=2;Qz;out:z=3;Qb;out:b=4;");
}

/// Verifies that parent iterator filters parents recursively.
#[test]
fn test_parent_iterator_filters_parents_recursively() {
    let out = compile_and_run(
        r#"<?php
$parents = new RecursiveIteratorIterator(
    new ParentIterator(new RecursiveArrayIterator([
        "a" => ["x" => 1],
        "b" => 2,
        "c" => ["y" => ["z" => 3]],
    ])),
    RecursiveIteratorIterator::SELF_FIRST
);
foreach ($parents as $key => $value) {
    echo $parents->getDepth();
    echo ":";
    echo $key;
    echo "=";
    echo gettype($value);
    echo ";";
}
"#,
    );
    assert_eq!(out, "0:a=array;0:c=array;1:y=array;");
}


/// Verifies the traversal re-queries the active sub-iterator's `valid()` and probes
/// `hasChildren()` once per visited element, matching php-src's RS_START/RS_NEXT protocol.
#[test]
fn test_recursive_iterator_iterator_requeries_valid_and_has_children() {
    let out = compile_and_run(
        r#"<?php
class CountingValidIterator extends RecursiveArrayIterator {
    public int $calls = 0;
    public function valid(): bool { $this->calls++; return parent::valid(); }
}
class CountingChildrenIterator extends RecursiveArrayIterator {
    public int $calls = 0;
    public function hasChildren(): bool { $this->calls++; return parent::hasChildren(); }
}
$validRoot = new CountingValidIterator(["a" => ["x" => 1], "b" => 2]);
$valid = new RecursiveIteratorIterator($validRoot, RecursiveIteratorIterator::SELF_FIRST);
foreach ($valid as $key => $value) { echo $key, ';'; }
echo '|', $validRoot->calls, '|';
$childrenRoot = new CountingChildrenIterator(["a" => ["x" => 1], "b" => 2]);
$children = new RecursiveIteratorIterator($childrenRoot, RecursiveIteratorIterator::SELF_FIRST);
foreach ($children as $key => $value) { echo $key, ';'; }
echo '|', $childrenRoot->calls;
"#,
    );
    assert_eq!(out, "a;x;b;|6|a;x;b;|2");
}
