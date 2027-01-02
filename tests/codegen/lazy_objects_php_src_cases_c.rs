//! Purpose:
//! Lazy-object cases migrated from the PHP 8.5.10 test corpus: dumping, serializing, comparing and iterating lazy objects.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop lazy_objects_php_src` through
//!   `tests/codegen/lazy_objects_php_src.rs`.
//!
//! Key details:
//! - Each test carries its PHP source and expected output inline; no upstream file is read.
//! - Object handles (`#3`) are compared exactly: handle numbering is part of the behaviour.
//! - An `#[ignore]` reason names what elephc does not yet do for that case.
//! - Lift an `#[ignore]` as the compiler catches up with the case.

use super::{assert_format_bytes, assert_strict_bytes, run_case};

/// Checks lazy-object behaviour: array_walk().
#[test]
#[ignore = "array_walk() over a lazy object throws TypeError: argument #1 must be of type array"]
fn test_lazy_array_walk() {
    let out = run_case(r#"<?php

class C {
    public int $a = 1;
}


$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyProxy(function () {
    return new C();
});

array_walk($obj, function (&$value, $key) {
    try {
        $value = 'string';
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    $value = 2;
});

var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"TypeError: Cannot assign string to reference held by property C::$a of type int\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: Conversion to array.
#[test]
#[ignore = "does not compile: array_splice() putting an object into a typed indexed array is unsupported in the EIR backend"]
fn test_lazy_convert_to_array() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public $b;

    public function __construct() {
        $this->a = 1;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 3);

    $a = [];
    // Converts $obj to array internally
    array_splice($a, 0, 0, $obj);
    var_dump($a, $obj);

    $reflector->initializeLazyObject($obj);

    $a = [];
    array_splice($a, 0, 0, $obj);
    var_dump($a, $obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function ($obj) {
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    return new C();
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\narray(1) {\n  [0]=>\n  int(3)\n}\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  int(3)\n}\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\n# Proxy\narray(1) {\n  [0]=>\n  int(3)\n}\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  int(3)\n}\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: get_properties failure.
#[test]
#[ignore = "does not compile: comparison operators reject object operands"]
fn test_lazy_get_properties() {
    let out = run_case(r#"<?php

class C {
    public int $a;
    public $b;
}

$reflector = new ReflectionClass(C::class);

$a = $reflector->newLazyProxy(function () {
    throw new \Exception('Initializer');
});

$b = new C();

try {
    var_dump($a > $b);
} catch (Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

?>
"#, &[], false);
    assert_strict_bytes(&out, b"Exception: Initializer\n");
}

/// Checks lazy-object behaviour: array cast does not initialize object.
#[test]
fn test_lazy_init_trigger_array_cast() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

var_dump((array)$obj);

$obj->a = 2;
var_dump((array)$obj);

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump((array)$obj);

$obj->a = 2;
var_dump((array)$obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\narray(0) {\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\narray(1) {\n  [\"a\"]=>\n  int(2)\n}\n# Proxy:\narray(0) {\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\narray(1) {\n  [\"a\"]=>\n  int(2)\n}\n");
}

/// Checks lazy-object behaviour: comparison initializes object.
#[test]
#[ignore = "comparing lazy objects with == does not initialize them"]
fn test_lazy_init_trigger_compare() {
    let out = run_case(r#"<?php

class C {
    public int $a;
    public $b;

    public function __construct() {
        var_dump(__METHOD__);
    }

    public function __toString() {
        return 'C';
    }
}

$reflector = new ReflectionClass(C::class);

$a = $reflector->newLazyGhost(function ($obj) {
    $obj->__construct();
});

$b = $reflector->newLazyProxy(function ($obj) {
    return new C();
});

var_dump($a > $b);

$a = $reflector->newLazyGhost(function ($obj) {
    $obj->__construct();
});

$b = $reflector->newLazyProxy(function ($obj) {
    return new C();
});

var_dump($a == $b);

$a = $reflector->newLazyGhost(function ($obj) {
    $obj->__construct();
});

var_dump('A' < $a);
?>
"#, &[], false);
    assert_strict_bytes(&out, b"string(14) \"C::__construct\"\nstring(14) \"C::__construct\"\nbool(false)\nstring(14) \"C::__construct\"\nstring(14) \"C::__construct\"\nbool(true)\nbool(true)\n");
}

/// Checks lazy-object behaviour: debug_zval_dump does not initialize object.
#[test]
#[ignore = "debug_zval_dump() of a lazy object prints a different refcount"]
fn test_lazy_init_trigger_debug_zval_dump() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

debug_zval_dump($obj);
$reflector->initializeLazyObject($obj);
debug_zval_dump($obj);

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

debug_zval_dump($obj);
$reflector->initializeLazyObject($obj);
debug_zval_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) refcount(2){\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (1) refcount(2){\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) refcount(2){\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) refcount(2){\n  [\"instance\"]=>\n  object(C)#%d (1) refcount(2){\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: Foreach initializes object.
#[test]
#[ignore = "foreach over a lazy object does not initialize it or iterate its properties"]
fn test_lazy_init_trigger_foreach() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public int $b;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
        $this->b = 2;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

foreach ($obj as $prop => $value) {
    var_dump($prop, $value);
}

print "# Ghost (by ref):\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

foreach ($obj as $prop => &$value) {
    var_dump($prop, $value);
}

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

foreach ($obj as $prop => $value) {
    var_dump($prop, $value);
}

print "# Proxy (by ref):\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

foreach ($obj as $prop => &$value) {
    var_dump($prop, $value);
}

print "# Ghost (init failure)\n";

$fail = true;
$obj = $reflector->newLazyGhost(function ($obj) use (&$fail) {
    if ($fail) {
        throw new Exception("initializer");
    } else {
        var_dump("initializer");
        $obj->__construct();
    }
});

try {
    foreach ($obj as $prop => $value) {
        var_dump($prop, $value);
    }
} catch (Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

$fail = false;
foreach ($obj as $prop => $value) {
    var_dump($prop, $value);
}

print "# Ghost (init failure, by ref)\n";

$fail = true;
$obj = $reflector->newLazyGhost(function ($obj) use (&$fail) {
    if ($fail) {
        throw new Exception("initializer");
    } else {
        var_dump("initializer");
        $obj->__construct();
    }
});

try {
    foreach ($obj as $prop => &$value) {
        var_dump($prop, $value);
    }
} catch (Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

$fail = false;
foreach ($obj as $prop => &$value) {
    var_dump($prop, $value);
}

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\n# Ghost (by ref):\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\n# Proxy (by ref):\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\n# Ghost (init failure)\nException: initializer\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\n# Ghost (init failure, by ref)\nException: initializer\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\n");
}

/// Checks lazy-object behaviour: Foreach initializes object.
#[test]
#[ignore = "does not compile: foreach over a plain object with hooked properties is rejected"]
fn test_lazy_init_trigger_foreach_hooks() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a;
    private int $_b;
    public int $b {
        &get { $ref = &$this->_b; return $ref; }
    }
    public function __construct(bool $addDynamic = true) {
        var_dump(__METHOD__);
        $this->a = 1;
        $this->_b = 2;
        if ($addDynamic) {
            $this->c = 3;
            $this->d = 4;
            unset($this->c);
        }
    }
}

$reflector = new ReflectionClass(C::class);

function test(string $name, object $obj) {
    printf("# %s:\n", $name);
    foreach ($obj as $prop => $value) {
        var_dump($prop, $value);
    }
    foreach ($obj as $prop => &$value) {
        var_dump($prop, $value);
    }
}

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

test('Proxy', $obj);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(addDynamic: false);
});

test('Ghost (no dynamic)', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(addDynamic: false);
});

test('Proxy (no dynamic)', $obj);

print "# Proxy of proxy (initialization)\n";

$obj = $reflector->newLazyProxy(function ($obj) use (&$obj2, $reflector) {
    var_dump("initializer");
    return $obj2 = new C();
});
$reflector->initializeLazyObject($obj);
$reflector->resetAsLazyProxy($obj2, function () {
    return new C();
});

test('Proxy of proxy', $obj);

print "# Ghost (init exception):\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    throw new \Exception("initializer");
});

try {
    var_dump(json_encode($obj));
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

print "# Proxy (init exception):\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    throw new \Exception("initializer");
});

try {
    var_dump(json_encode($obj));
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\nstring(1) \"d\"\nint(4)\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\nstring(1) \"d\"\nint(4)\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\nstring(1) \"d\"\nint(4)\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\nstring(1) \"d\"\nint(4)\n# Ghost (no dynamic):\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\n# Proxy (no dynamic):\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\n# Proxy of proxy (initialization)\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\n# Proxy of proxy:\nstring(14) \"C::__construct\"\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\nstring(1) \"d\"\nint(4)\nstring(1) \"a\"\nint(1)\nstring(1) \"b\"\nint(2)\nstring(1) \"d\"\nint(4)\n# Ghost (init exception):\nException: initializer\n# Proxy (init exception):\nException: initializer\n");
}

/// Checks lazy-object behaviour: get_mangled_object_vars does not initialize object.
#[test]
fn test_lazy_init_trigger_get_mangled_object_vars() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump(get_mangled_object_vars($obj));

    $obj->a = 2;
    var_dump(get_mangled_object_vars($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

test('Proxy', $obj);
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\narray(0) {\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\narray(1) {\n  [\"a\"]=>\n  int(2)\n}\n# Proxy:\narray(0) {\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\narray(1) {\n  [\"a\"]=>\n  int(2)\n}\n");
}

/// Checks lazy-object behaviour: get_object_vars initializes object.
#[test]
fn test_lazy_init_trigger_get_object_vars() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

var_dump(get_object_vars($obj));

$obj->a = 2;
var_dump(get_object_vars($obj));

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump(get_object_vars($obj));

$obj->a = 2;
var_dump(get_object_vars($obj));

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\narray(1) {\n  [\"a\"]=>\n  int(1)\n}\narray(1) {\n  [\"a\"]=>\n  int(2)\n}\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\narray(1) {\n  [\"a\"]=>\n  int(1)\n}\narray(1) {\n  [\"a\"]=>\n  int(2)\n}\n");
}

/// Checks lazy-object behaviour: json_encode initializes object.
#[test]
fn test_lazy_init_trigger_json_encode() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

var_dump(json_encode($obj));

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump(json_encode($obj));

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(7) \"{\"a\":1}\"\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(7) \"{\"a\":1}\"\n");
}

/// Checks lazy-object behaviour: json_encode initializes object.
#[test]
fn test_lazy_init_trigger_json_encode_hooks() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a;
    public int $b {
        get { return $this->b; }
        set(int $value) { $this->b = $value; }
    }
    public int $c {
        get { return $this->a + 2; }
    }
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
        $this->b = 2;
        $this->d = 4;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

var_dump(json_encode($obj));

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump(json_encode($obj));

print "# Ghost (init exception):\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    throw new \Exception();
});

try {
    var_dump(json_encode($obj));
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

print "# Proxy (init exception):\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    throw new \Exception();
});

try {
    var_dump(json_encode($obj));
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(25) \"{\"a\":1,\"b\":2,\"c\":3,\"d\":4}\"\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(25) \"{\"a\":1,\"b\":2,\"c\":3,\"d\":4}\"\n# Ghost (init exception):\nException: \n# Proxy (init exception):\nException:\n");
}

/// Checks lazy-object behaviour: ReflectionObject::__toString() does not trigger initialization.
#[test]
fn test_lazy_init_trigger_reflection_object_to_string() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    (new ReflectionObject($obj))->__toString();

    printf("Initialized:\n");
    var_dump(!(new ReflectionClass($obj))->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

test('Proxy', $obj);

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost\nInitialized:\nbool(false)\n# Proxy\nInitialized:\nbool(false)\n");
}

/// Checks lazy-object behaviour: serialize initializes object.
#[test]
fn test_lazy_init_trigger_serialize() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

var_dump(serialize($obj));

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump(serialize($obj));


"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\n");
}

/// Checks lazy-object behaviour: var_dump does not initialize object.
#[test]
fn test_lazy_init_trigger_var_dump() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

var_dump($obj);
$reflector->initializeLazyObject($obj);
var_dump($obj);

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump($obj);
$reflector->initializeLazyObject($obj);
var_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: var_dump may not initialize object with __debugInfo() method.
#[test]
fn test_lazy_init_trigger_var_dump_debug_info_001() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
    public function __debugInfo() {
        return ['hello'];
    }
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s\n", $name);

    var_dump($obj);
    printf("Initialized:\n");
    var_dump(!$reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nlazy ghost object(C)#%d (1) {\n  [0]=>\n  string(5) \"hello\"\n}\nInitialized:\nbool(false)\n# Proxy\nlazy proxy object(C)#%d (1) {\n  [0]=>\n  string(5) \"hello\"\n}\nInitialized:\nbool(false)\n");
}

/// Checks lazy-object behaviour: var_dump may initialize object with __debugInfo() method.
#[test]
fn test_lazy_init_trigger_var_dump_debug_info_002() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
    public function __debugInfo() {
        return [$this->a];
    }
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);
    printf("# %s\n", $name);

    var_dump($obj);
    printf("Initialized:\n");
    var_dump(!$reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (1) {\n  [0]=>\n  int(1)\n}\nInitialized:\nbool(true)\n# Proxy\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [0]=>\n  int(1)\n}\nInitialized:\nbool(true)\n");
}

/// Checks lazy-object behaviour: var_export initializes object.
#[test]
fn test_lazy_init_trigger_var_export() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

var_export($obj);
print "\n";

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_export($obj);
print "\n";
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\n\\C::__set_state(array(\n   'a' => 1,\n))\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\n\\C::__set_state(array(\n   'a' => 1,\n))\n");
}

/// Checks lazy-object behaviour: json_encode with dynamic props on initialized object.
#[test]
fn test_lazy_json_encode_dynamic_props() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a = 1;
}

$reflector = new ReflectionClass(C::class);

$reflector = new ReflectionClass(C::class);

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    var_dump(json_decode(json_encode($obj)));
}

$obj = $reflector->newLazyGhost(function ($obj) {
    $obj->dyn = 1;
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    $c = new C();
    $c->dyn = 1;
    return $c;
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nobject(stdClass)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"dyn\"]=>\n  int(1)\n}\n# Proxy\nobject(stdClass)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"dyn\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: serialize() initializes object if __serialize observes object state.
#[test]
fn test_lazy_serialize_serialize_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __serialize() {
        return ['a' => $this->a];
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $serialized = serialize($obj);
    $unserialized = unserialize($serialized);
    var_dump($serialized, $unserialized);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 1;
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $c = new c();
    $c->a = 1;
    return $c;
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nstring(11) \"initializer\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: serialize() does not initialize object if __serialize does observe object state.
#[test]
fn test_lazy_serialize_serialize_may_not_initialize() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __serialize() {
        return [];
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $serialized = serialize($obj);
    $unserialized = unserialize($serialized);
    var_dump($serialized, $unserialized);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(12) \"O:1:\"C\":0:{}\"\nobject(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n# Proxy:\nstring(12) \"O:1:\"C\":0:{}\"\nobject(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: serialize with __sleep fetches property info from the real instance.
#[test]
fn test_lazy_serialize_sleep() {
    let out = run_case(r#"<?php

class C {
    public mixed $a;
    private mixed $b = 1;
    function __sleep() {
        return['a', 'b'];
    }
}

$reflector = new ReflectionClass(C::class);

print "Init on serialize and successful initialization\n";

$obj = $reflector->newLazyProxy(function() {
    $c = new C;
    return $c;
});

var_dump(serialize($obj));

print "Init on serialize and failed initialization\n";

$obj = $reflector->newLazyProxy(function() {
    throw new \Exception('initializer');
});

try {
    var_dump(serialize($obj));
} catch (Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

?>
"#, &[], false);
    assert_format_bytes(&out, b"Init on serialize and successful initialization\nstring(27) \"O:1:\"C\":1:{s:4:\"%0C%0b\";i:1;}\"\nInit on serialize and failed initialization\nException: initializer\n");
}

/// Checks lazy-object behaviour: serialize initializes object by default if the __sleep method is used.
#[test]
fn test_lazy_serialize_sleep_initializes() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __sleep() {
        return ['a'];
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $serialized = serialize($obj);
    $unserialized = unserialize($serialized);
    var_dump($serialized, $unserialized);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 1;
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $c = new C();
    $c->a = 1;
    return $c;
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nstring(11) \"initializer\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: serialize does not initializes object with __sleep method if flag is set.
#[test]
fn test_lazy_serialize_sleep_skip_flag() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __sleep() {
        return ['a'];
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $serialized = serialize($obj);
    $unserialized = unserialize($serialized);
    var_dump($serialized, $unserialized);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 1;
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj->a = 1;
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(12) \"O:1:\"C\":0:{}\"\nobject(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n# Proxy:\nstring(12) \"O:1:\"C\":0:{}\"\nobject(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: __sleep initializes object if it observes object state, even with SKIP_INITIALIZATION_ON_SERIALIZE.
#[test]
fn test_lazy_serialize_sleep_skip_flag_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __sleep() {
        var_dump($this->a);
        return ['a'];
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $serialized = serialize($obj);
    $unserialized = unserialize($serialized);
    var_dump($serialized, $unserialized);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 1;
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $c = new C();
    $c->a = 1;
    return $c;
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nint(1)\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nstring(11) \"initializer\"\nint(1)\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: serialize() with dynamic props on initialized object.
#[test]
#[ignore = "serialize() of an initialized lazy object drops its dynamic properties"]
fn test_lazy_serialize_dynamic_props() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a;
}

$reflector = new ReflectionClass(C::class);

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    var_dump(unserialize(serialize($obj)));
}

$obj = $reflector->newLazyGhost(function ($obj) {
    $obj->dyn = 1;
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    $c = new C();
    $c->dyn = 1;
    return $c;
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nobject(C)#%d (1) {\n  [\"a\"]=>\n  uninitialized(int)\n  [\"dyn\"]=>\n  int(1)\n}\n# Proxy\nobject(C)#%d (1) {\n  [\"a\"]=>\n  uninitialized(int)\n  [\"dyn\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: serialize() a lazy object that previously failed to initialize.
#[test]
fn test_lazy_serialize_failed_lazy_object() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a;
    public $b;
}

$reflector = new ReflectionClass(C::class);

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    try {
        $reflector->initializeLazyObject($obj);
    } catch (Exception $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    try {
        var_dump(unserialize(serialize($obj)));
    } catch (Exception $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
}

$obj = $reflector->newLazyGhost(function ($obj) {
    throw new \Exception('Initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('Initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost\nException: Initializer\nException: Initializer\n# Proxy\nException: Initializer\nException: Initializer\n");
}

/// Checks lazy-object behaviour: serialize() a lazy object that previously failed to initialize, with SKIP_INITIALIZATION_ON_SERIALIZE.
#[test]
fn test_lazy_serialize_failed_lazy_object_skip_init_on_serialize() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a;
    public $b;
}

$reflector = new ReflectionClass(C::class);

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    try {
        $reflector->initializeLazyObject($obj);
    } catch (Exception $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    try {
        var_dump(unserialize(serialize($obj)));
    } catch (Exception $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
}

$obj = $reflector->newLazyGhost(function ($obj) {
    throw new \Exception('Initializer');
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('Initializer');
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nException: Initializer\nobject(C)#%d (1) {\n  [\"a\"]=>\n  uninitialized(int)\n  [\"b\"]=>\n  NULL\n}\n# Proxy\nException: Initializer\nobject(C)#%d (1) {\n  [\"a\"]=>\n  uninitialized(int)\n  [\"b\"]=>\n  NULL\n}\n");
}

/// Checks lazy-object behaviour: serialize during hook initializes object by default.
#[test]
fn test_lazy_serialize_hook() {
    let out = run_case(r##"<?php

class C {
    public $a {
        get { return serialize($this); }
        set ($value) { $this->a = $value; }
    }
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj->a);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

test('Proxy', $obj);

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\n");
}

/// Checks lazy-object behaviour: serialize initializes object by default.
#[test]
fn test_lazy_serialize_initializes() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump(serialize($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

test('Proxy', $obj);

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\n");
}

/// Checks lazy-object behaviour: serialize initializes object by default (properties hashtable).
#[test]
fn test_lazy_serialize_props_ht() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    // Builds properties hashtable
    get_object_vars($obj);

    var_dump(serialize($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

test('Proxy', $obj);

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\n# Proxy:\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nstring(24) \"O:1:\"C\":1:{s:1:\"a\";i:1;}\"\n");
}

/// Checks lazy-object behaviour: serialize does not initializes object if flag is set.
#[test]
fn test_lazy_serialize_skip_flag() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public int $b;
}


function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    (new ReflectionProperty($obj, 'b'))->setRawValueWithoutLazyInitialization($obj, 1);

    $serialized = serialize($obj);
    $unserialized = unserialize($serialized);
    var_dump($serialized, $unserialized);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(24) \"O:1:\"C\":1:{s:1:\"b\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  uninitialized(int)\n  [\"b\"]=>\n  int(1)\n}\n# Proxy:\nstring(24) \"O:1:\"C\":1:{s:1:\"b\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  uninitialized(int)\n  [\"b\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: serialize does not initializes object if flag is set (properties hashtable).
#[test]
fn test_lazy_serialize_skip_flag_props_ht() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public int $b;
}


function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    (new ReflectionProperty($obj, 'b'))->setRawValueWithoutLazyInitialization($obj, 1);

    // Builds properties hashtable
    get_mangled_object_vars($obj);

    $serialized = serialize($obj);
    $unserialized = unserialize($serialized);
    var_dump($serialized, $unserialized);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
}, ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE);

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(24) \"O:1:\"C\":1:{s:1:\"b\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  uninitialized(int)\n  [\"b\"]=>\n  int(1)\n}\n# Proxy:\nstring(24) \"O:1:\"C\":1:{s:1:\"b\";i:1;}\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  uninitialized(int)\n  [\"b\"]=>\n  int(1)\n}\n");
}
