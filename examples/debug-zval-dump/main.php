<?php
// debug_zval_dump() prints what var_dump() prints, plus each value's reference count.
// The counts are elephc's own, so they can differ from PHP's: PHP's by-value parameter
// holds the value too, and elephc copies a string where PHP shares it.

$name = str_repeat("na", 4);
debug_zval_dump($name);          // a string built at run time is counted
debug_zval_dump("literal");      // a literal lives outside the heap: interned

$list = [1, 2, 3];
$alias = $list;
debug_zval_dump($list);          // a packed array with two owners

$counter = 0;
$holder = ["count" => &$counter];
debug_zval_dump($holder);        // a reference renders inside its wrapper

class Point { public function __construct(public int $x = 0, public int $y = 0) {} }
$p = new Point(3, 4);
$q = $p;
debug_zval_dump($p);             // objects are counted too
