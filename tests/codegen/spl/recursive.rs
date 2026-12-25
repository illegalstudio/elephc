//! Purpose:
//! End-to-end tests for SPL recursive iterator classes.
//! Covers recursive array storage, recursive filters, parent filtering, and traversal modes.
//!
//! Called from:
//! - `cargo test --test codegen_tests` through the SPL test module.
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

/// Verifies `RecursiveTreeIterator` renders php's ASCII tree prefix and postfix.
///
/// The default prefixes (`| `, `  `, `|-`, `\-`) are chosen per active level from each level's
/// `hasNext()`, and `setPrefixPart()`/`setPostfix()` replace one part.
#[test]
fn test_recursive_tree_iterator_prefix_and_postfix() {
    let out = compile_and_run(
        r#"<?php
$it = new RecursiveTreeIterator(new RecursiveArrayIterator(["a" => [1, 2], "b" => 3]));
foreach ($it as $key => $value) {
    echo "[$key] => $value\n";
}
$it2 = new RecursiveTreeIterator(new RecursiveArrayIterator(["a" => [1]]));
$it2->setPostfix("!");
$it2->setPrefixPart(RecursiveTreeIterator::PREFIX_END_LAST, "+");
foreach ($it2 as $key => $value) {
    echo "[$key] => $value\n";
}
"#,
    );
    assert_eq!(
        out,
        concat!(
            "[a] => |-Array\n",
            "[0] => | |-1\n",
            "[1] => | \\-2\n",
            "[b] => \\-3\n",
            "[a] => +Array!\n",
            "[0] =>   +1!\n",
        )
    );
}

/// Verifies `RecursiveTreeIterator::setPrefixPart()` rejects an out-of-range part index.
#[test]
fn test_recursive_tree_iterator_set_prefix_part_rejects_out_of_range() {
    let out = compile_and_run(
        r#"<?php
$it = new RecursiveTreeIterator(new RecursiveArrayIterator([1]));
try {
    $it->setPrefixPart(6, "");
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
try {
    $it->setPrefixPart(-1, "");
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        concat!(
            "RecursiveTreeIterator::setPrefixPart(): Argument #1 ($part) must be a \
             RecursiveTreeIterator::PREFIX_* constant\n",
            "RecursiveTreeIterator::setPrefixPart(): Argument #1 ($part) must be a \
             RecursiveTreeIterator::PREFIX_* constant\n",
        )
    );
}

/// Verifies php's begin/end-iteration and next-element hooks fire on a subclass.
///
/// `beginIteration()` fires once after the root frame exists but before the first advance,
/// `nextElement()` fires before each yielded element, and `endIteration()` fires from the first
/// exhausted `valid()` — matching php-src's `spl_recursive_it_*` traversal.
#[test]
fn test_recursive_iterator_iterator_traversal_hooks() {
    let out = compile_and_run(
        r#"<?php
class HookedRecursiveIteratorIterator extends RecursiveIteratorIterator {
    public function beginIteration(): void { echo "begin\n"; }
    public function endIteration(): void { echo "end\n"; }
    public function nextElement(): void { echo "nextElement\n"; }
}
$it = new HookedRecursiveIteratorIterator(new RecursiveArrayIterator([1, 2]));
foreach ($it as $element) {
    var_dump($element);
}
"#,
    );
    assert_eq!(
        out,
        "begin\nnextElement\nint(1)\nnextElement\nint(2)\nend\n"
    );
}

/// Verifies `beginIteration()` can call `$this->next()` to skip the first element.
///
/// php's `next()` advances even from the not-yet-started state the hook runs in, so the loop
/// resumes on the second element.
#[test]
fn test_recursive_iterator_iterator_begin_iteration_can_skip() {
    let out = compile_and_run(
        r#"<?php
class SkipsFirstRecursiveIteratorIterator extends RecursiveIteratorIterator {
    public function beginIteration(): void {
        echo "begin\n";
        $this->next();
    }
}
$it = new SkipsFirstRecursiveIteratorIterator(new RecursiveArrayIterator([1, 2]));
foreach ($it as $element) {
    var_dump($element);
}
"#,
    );
    assert_eq!(out, "begin\nint(2)\n");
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

/// Verifies that RecursiveIteratorIterator resolves an IteratorAggregate root through
/// getIterator() and rejects a non-recursive result with InvalidArgumentException.
#[test]
fn test_recursive_iterator_iterator_resolves_iterator_aggregate_root() {
    let out = compile_and_run(
        r#"<?php
$ar = [1, 2, [31, 32, [331]], 4];
foreach (new RecursiveIteratorIterator(new ArrayObject($ar, 0, "RecursiveArrayIterator")) as $v) {
    echo "$v\n";
}
$it = new ArrayObject($ar);
var_dump($it->getIteratorClass());
try {
    foreach (new RecursiveIteratorIterator(new ArrayObject($ar)) as $v) {
        echo "$v\n";
    }
} catch (InvalidArgumentException $e) {
    echo $e->getMessage() . "\n";
}
$it->setIteratorClass("RecursiveArrayIterator");
var_dump($it->getIteratorClass());
foreach (new RecursiveIteratorIterator($it) as $v) {
    echo "$v\n";
}
"#,
    );
    assert_eq!(
        out,
        concat!(
            "1\n2\n31\n32\n331\n4\n",
            "string(13) \"ArrayIterator\"\n",
            "An instance of RecursiveIterator or IteratorAggregate creating it is required\n",
            "string(22) \"RecursiveArrayIterator\"\n",
            "1\n2\n31\n32\n331\n4\n",
        )
    );
}

/// Verifies a method the interface schema does not declare is dispatched to the concrete
/// class at run time (php semantics), instead of a compile-time "Undefined method".
#[test]
fn test_interface_receiver_dispatches_undeclared_method_dynamically() {
    let out = compile_and_run(
        r#"<?php
interface Subj { public function attach(object $o): void; }
class C implements Subj {
    public function attach(object $o): void {}
    public function getName(): string { return "hi"; }
}
function f(Subj $s): string { return $s->getName(); }
echo f(new C()), "\n";
"#,
    );
    assert_eq!(out, "hi\n");
}
