//! Purpose:
//! Pins `array_column()` over rows that are arrays, objects (public properties, `__isset()`/`__get()`,
//! dynamic properties) and scalars, with and without a column and an index key.
//!
//! Called from:
//! - `cargo test --test codegen_tests array_column_object_rows` through Rust's test harness.
//!
//! Key details:
//! - Every expectation is what `php -n` printed for the same program.

use crate::support::*;

/// A boxed list mixing every row kind: protected and private properties stay invisible, magic accessors answer, a null column returns the row itself (objects stay objects) and scalar rows are skipped otherwise.
#[test]
fn test_array_column_reads_object_rows_like_php() {
    let source = r####"<?php
class Pub { public $id = 1; public $name = "a"; protected $prot = "p"; private $priv = "q"; public ?string $nul = null; public int $typed; }
class Magic {
    private $data = ['id' => 7, 'name' => 'm'];
    public function __isset($k) { return isset($this->data[$k]); }
    public function __get($k) { return $this->data[$k]; }
}
#[AllowDynamicProperties]
class Dyn { }
class Bag implements ArrayAccess {
    public $id = 3;
    public function offsetExists($o): bool { return true; }
    public function offsetGet($o): mixed { return "via-offset"; }
    public function offsetSet($o, $v): void {}
    public function offsetUnset($o): void {}
}
function makeRows(): array {
    $dyn = new Dyn;
    $dyn->id = 9;
    $dyn->name = "dyn";
    return [new Pub, ['id' => 5, 'name' => 'arr'], new Magic, $dyn, new Bag, 5, "str", null];
}
$rows = makeRows();
var_dump(array_column($rows, 'id'));
var_dump(array_column($rows, 'name'));
var_dump(array_column($rows, 'prot'));
var_dump(array_column($rows, 'priv'));
var_dump(array_column($rows, 'nul'));
var_dump(array_column($rows, 'typed'));
var_dump(array_column($rows, 'name', 'id'));
var_dump(array_column($rows, null, 'id'));
var_dump(array_column($rows, 'id', 'name'));
var_dump(array_column($rows, null));
$pubs = [new Pub, new Pub];
var_dump(array_column($pubs, 'name', 'id'));
var_dump(array_column($pubs, null, 'name'));
"####;
    let expected = r####"array(5) {
  [0]=>
  int(1)
  [1]=>
  int(5)
  [2]=>
  int(7)
  [3]=>
  int(9)
  [4]=>
  int(3)
}
array(4) {
  [0]=>
  string(1) "a"
  [1]=>
  string(3) "arr"
  [2]=>
  string(1) "m"
  [3]=>
  string(3) "dyn"
}
array(0) {
}
array(0) {
}
array(1) {
  [0]=>
  NULL
}
array(0) {
}
array(4) {
  [1]=>
  string(1) "a"
  [5]=>
  string(3) "arr"
  [7]=>
  string(1) "m"
  [9]=>
  string(3) "dyn"
}
array(8) {
  [1]=>
  object(Pub)#2 (5) {
    ["id"]=>
    int(1)
    ["name"]=>
    string(1) "a"
    ["prot":protected]=>
    string(1) "p"
    ["priv":"Pub":private]=>
    string(1) "q"
    ["nul"]=>
    NULL
    ["typed"]=>
    uninitialized(int)
  }
  [5]=>
  array(2) {
    ["id"]=>
    int(5)
    ["name"]=>
    string(3) "arr"
  }
  [7]=>
  object(Magic)#3 (1) {
    ["data":"Magic":private]=>
    array(2) {
      ["id"]=>
      int(7)
      ["name"]=>
      string(1) "m"
    }
  }
  [9]=>
  object(Dyn)#1 (2) {
    ["id"]=>
    int(9)
    ["name"]=>
    string(3) "dyn"
  }
  [3]=>
  object(Bag)#4 (1) {
    ["id"]=>
    int(3)
  }
  [10]=>
  int(5)
  [11]=>
  string(3) "str"
  [12]=>
  NULL
}
array(5) {
  ["a"]=>
  int(1)
  ["arr"]=>
  int(5)
  ["m"]=>
  int(7)
  ["dyn"]=>
  int(9)
  [0]=>
  int(3)
}
array(8) {
  [0]=>
  object(Pub)#2 (5) {
    ["id"]=>
    int(1)
    ["name"]=>
    string(1) "a"
    ["prot":protected]=>
    string(1) "p"
    ["priv":"Pub":private]=>
    string(1) "q"
    ["nul"]=>
    NULL
    ["typed"]=>
    uninitialized(int)
  }
  [1]=>
  array(2) {
    ["id"]=>
    int(5)
    ["name"]=>
    string(3) "arr"
  }
  [2]=>
  object(Magic)#3 (1) {
    ["data":"Magic":private]=>
    array(2) {
      ["id"]=>
      int(7)
      ["name"]=>
      string(1) "m"
    }
  }
  [3]=>
  object(Dyn)#1 (2) {
    ["id"]=>
    int(9)
    ["name"]=>
    string(3) "dyn"
  }
  [4]=>
  object(Bag)#4 (1) {
    ["id"]=>
    int(3)
  }
  [5]=>
  int(5)
  [6]=>
  string(3) "str"
  [7]=>
  NULL
}
array(1) {
  [1]=>
  string(1) "a"
}
array(1) {
  ["a"]=>
  object(Pub)#6 (5) {
    ["id"]=>
    int(1)
    ["name"]=>
    string(1) "a"
    ["prot":protected]=>
    string(1) "p"
    ["priv":"Pub":private]=>
    string(1) "q"
    ["nul"]=>
    NULL
    ["typed"]=>
    uninitialized(int)
  }
}
"####;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
