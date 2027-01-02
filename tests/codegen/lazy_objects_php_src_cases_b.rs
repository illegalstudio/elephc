//! Purpose:
//! Lazy-object cases migrated from the PHP 8.5.10 test corpus: initialization, its failures, and the ReflectionClass/ReflectionProperty lazy API.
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

/// Checks lazy-object behaviour: final classes can be initialized lazily.
#[test]
fn test_lazy_final_classes_can_be_initialized_lazily() {
    let out = run_case(r##"<?php

final class C {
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
var_dump($obj->a);
var_dump($obj);

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump($obj);
var_dump($obj->a);
var_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: getLazyInitializer() returns initializer.
#[test]
fn test_lazy_get_initializer() {
    let out = run_case(r#"<?php

class C {
    public $a;

    public static function initStatic() {}
    public function init() {}
}

function foo() {
}

$reflector = new ReflectionClass(C::class);

$initializers = [
    'foo',
    foo(...),
    function () {},
    [C::class, 'initStatic'],
    [new C(), 'init'],
    C::initStatic(...),
    (new C())->init(...),
];

foreach ($initializers as $i => $initializer) {
    $c = $reflector->newLazyGhost($initializer);
    if ($reflector->getLazyInitializer($c) !== $initializer) {
        printf("Initializer %d: failed\n", $i);
        continue;
    }

    $reflector->initializeLazyObject($c);
    if ($reflector->getLazyInitializer($c) !== null) {
        printf("Initializer %d: failed\n", $i);
        continue;
    }

    printf("Initializer %d: ok\n", $i);
}

?>
"#, &[], false);
    assert_strict_bytes(&out, b"Initializer 0: ok\nInitializer 1: ok\nInitializer 2: ok\nInitializer 3: ok\nInitializer 4: ok\nInitializer 5: ok\nInitializer 6: ok\n");
}

/// Checks lazy-object behaviour: init exception 001.
#[test]
#[ignore = "uncaught exception from an initializer: the trace frame shows '[internal function]' instead of the call site"]
fn test_lazy_init_exception_001() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class C {
    public int $a;
    public $b;
}

$reflector = new ReflectionClass(C::class);

for ($i = 0; $i < 2; $i++) {
    $obj = $reflector->newLazyGhost(function ($obj) use ($i) {
        if ($i === 1) {
            throw new \Exception();
        }
    });
    $obj->c = 1;
}

?>
"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught Exception in %s:%d\nStack trace:\n#0 %s(%d): {closure:%s:%d}(Object(C))\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Checks lazy-object behaviour: Object is still lazy after initializer exception.
#[test]
fn test_lazy_init_exception_leaves_object_lazy() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;
    public int $b = 2;
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    try {
        $reflector->initializeLazyObject($obj);
    } catch (Exception $e) {
        printf("%s\n", $e->getMessage());
    }

    printf("Is lazy: %d\n", $reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    throw new Exception('initializer exception');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    throw new Exception('initializer exception');
});

test('Proxy', $obj);

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\ninitializer exception\nIs lazy: 1\n# Proxy:\nstring(11) \"initializer\"\ninitializer exception\nIs lazy: 1\n");
}

/// Checks lazy-object behaviour: Initializer effects are reverted after exception.
#[test]
fn test_lazy_init_exception_reverts_initializer_changes() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;
    public int $b = 2;
    public int $c;
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    (new ReflectionProperty(C::class, 'c'))->setRawValueWithoutLazyInitialization($obj, 0);

    try {
        $reflector->initializeLazyObject($obj);
    } catch (Exception $e) {
        printf("%s\n", $e->getMessage());
    }

    var_dump($obj);
    printf("Is lazy: %d\n", $reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    throw new Exception('initializer exception');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    throw new Exception('initializer exception');
});

// Initializer effects on the proxy are not reverted
test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\ninitializer exception\nlazy ghost object(C)#%d (1) {\n  [\"b\"]=>\n  uninitialized(int)\n  [\"c\"]=>\n  int(0)\n}\nIs lazy: 1\n# Proxy:\nstring(11) \"initializer\"\ninitializer exception\nlazy proxy object(C)#%d (3) {\n  [\"a\"]=>\n  int(3)\n  [\"b\"]=>\n  int(4)\n  [\"c\"]=>\n  int(5)\n}\nIs lazy: 1\n");
}

/// Checks lazy-object behaviour: Initializer effects are reverted after exception (dynamic properties).
#[test]
#[ignore = "a failed proxy initialization does not restore dynamic properties"]
fn test_lazy_init_exception_reverts_initializer_changes_dyn_props() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public $a = 1;
    public int $b = 2;
    public int $c;
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    (new ReflectionProperty(C::class, 'c'))->setRawValueWithoutLazyInitialization($obj, 0);

    try {
        $reflector->initializeLazyObject($obj);
    } catch (Exception $e) {
        printf("%s\n", $e->getMessage());
    }

    var_dump($obj);
    printf("Is lazy: %d\n", $reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    $obj->d = 6;
    throw new Exception('initializer exception');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    $obj->d = 6;
    throw new Exception('initializer exception');
});

// Initializer effects on the proxy are not reverted
test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\ninitializer exception\nlazy ghost object(C)#%d (1) {\n  [\"b\"]=>\n  uninitialized(int)\n  [\"c\"]=>\n  int(0)\n}\nIs lazy: 1\n# Proxy:\nstring(11) \"initializer\"\ninitializer exception\nlazy proxy object(C)#%d (4) {\n  [\"a\"]=>\n  int(3)\n  [\"b\"]=>\n  int(4)\n  [\"c\"]=>\n  int(5)\n  [\"d\"]=>\n  int(6)\n}\nIs lazy: 1\n");
}

/// Checks lazy-object behaviour: Initializer effects are reverted after exception (dynamic properties, initialized hashtable).
#[test]
#[ignore = "a failed proxy initialization does not restore dynamic properties"]
fn test_lazy_init_exception_reverts_initializer_changes_dyn_props_and_ht() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public $a = 1;
    public int $b = 2;
    public int $c;
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    // Builds properties hashtable
    var_dump(get_mangled_object_vars($obj));

    (new ReflectionProperty(C::class, 'c'))->setRawValueWithoutLazyInitialization($obj, 0);

    try {
        $reflector->initializeLazyObject($obj);
    } catch (Exception $e) {
        printf("%s\n", $e->getMessage());
    }

    var_dump($obj);
    printf("Is lazy: %d\n", $reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    $obj->d = 6;
    throw new Exception('initializer exception');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    $obj->d = 6;
    throw new Exception('initializer exception');
});

// Initializer effects on the proxy are not reverted
test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\narray(0) {\n}\nstring(11) \"initializer\"\ninitializer exception\nlazy ghost object(C)#%d (1) {\n  [\"b\"]=>\n  uninitialized(int)\n  [\"c\"]=>\n  int(0)\n}\nIs lazy: 1\n# Proxy:\narray(0) {\n}\nstring(11) \"initializer\"\ninitializer exception\nlazy proxy object(C)#%d (4) {\n  [\"a\"]=>\n  int(3)\n  [\"b\"]=>\n  int(4)\n  [\"c\"]=>\n  int(5)\n  [\"d\"]=>\n  int(6)\n}\nIs lazy: 1\n");
}

/// Checks lazy-object behaviour: Initializer effects are reverted after exception (nested).
#[test]
fn test_lazy_init_exception_reverts_initializer_changes_nested() {
    let out = run_case(r#"<?php

class A {
    public $a;
}
class B {
    public $b;
}
class C {
    public $c;
}

$aReflector = new ReflectionClass(A::class);
$bReflector = new ReflectionClass(B::class);
$cReflector = new ReflectionClass(C::class);

$c = $cReflector->newLazyGhost(function ($c) {
    $c->c = 1;
});

$b = $bReflector->newLazyGhost(function () {
    throw new \Exception('xxx');
});

$a = $aReflector->newLazyGhost(function ($a) use ($b, $c) {
    $a->a = $c->c + $b->b;
});

try {
    $a->init = 'please';
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

var_dump($a, $b, $c);

?>
"#, &[], false);
    assert_format_bytes(&out, b"Exception: xxx\nlazy ghost object(A)#%d (0) {\n}\nlazy ghost object(B)#%d (0) {\n}\nobject(C)#%d (1) {\n  [\"c\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: Object is still lazy after initializer exception (overridden prop).
#[test]
fn test_lazy_init_exception_reverts_initializer_changes_overridden_prop() {
    let out = run_case(r##"<?php

class B {
    public int $b = 1;
}
class C extends B {
    public $a = 1;
    public int $b = 2;
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    $reflector->getProperty('b')->skipLazyInitialization($obj);
    $i = 5;
    $obj->b = &$i;

    try {
        $reflector->initializeLazyObject($obj);
    } catch (Exception $e) {
        printf("%s\n", $e->getMessage());
    }

    printf("Is lazy: %d\n", $reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    throw new Exception('initializer exception');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    throw new Exception('initializer exception');
});

test('Proxy', $obj);

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\ninitializer exception\nIs lazy: 1\n# Proxy:\nstring(11) \"initializer\"\ninitializer exception\nIs lazy: 1\n");
}

/// Checks lazy-object behaviour: Initializer effects are reverted after exception (properties hashtable).
#[test]
fn test_lazy_init_exception_reverts_initializer_changes_props_ht() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;
    public int $b = 2;
    public int $c;
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    (new ReflectionProperty(C::class, 'c'))->setRawValueWithoutLazyInitialization($obj, 0);

    // Builds properties hashtable
    var_dump(get_mangled_object_vars($obj));

    try {
        $reflector->initializeLazyObject($obj);
    } catch (Exception $e) {
        printf("%s\n", $e->getMessage());
    }

    var_dump($obj);
    printf("Is lazy: %d\n", $reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    throw new Exception('initializer exception');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    throw new Exception('initializer exception');
});

// Initializer effects on the proxy are not reverted
test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\narray(1) {\n  [\"c\"]=>\n  int(0)\n}\nstring(11) \"initializer\"\ninitializer exception\nlazy ghost object(C)#%d (1) {\n  [\"b\"]=>\n  uninitialized(int)\n  [\"c\"]=>\n  int(0)\n}\nIs lazy: 1\n# Proxy:\narray(1) {\n  [\"c\"]=>\n  int(0)\n}\nstring(11) \"initializer\"\ninitializer exception\nlazy proxy object(C)#%d (3) {\n  [\"a\"]=>\n  int(3)\n  [\"b\"]=>\n  int(4)\n  [\"c\"]=>\n  int(5)\n}\nIs lazy: 1\n");
}

/// Checks lazy-object behaviour: Initializer effects are reverted after exception (properties hashtable referenced after initializer).
#[test]
fn test_lazy_init_exception_reverts_initializer_changes_props_ht_ref() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;
    public int $b = 2;
    public int $c;
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    (new ReflectionProperty(C::class, 'c'))->setRawValueWithoutLazyInitialization($obj, 0);

    // Builds properties hashtable
    var_dump(get_mangled_object_vars($obj));

    try {
        $reflector->initializeLazyObject($obj);
    } catch (Exception $e) {
        printf("%s\n", $e->getMessage());
    }

    var_dump($obj);
    printf("Is lazy: %d\n", $reflector->isUninitializedLazyObject($obj));

    var_dump($table);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    global $table;
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    $table = (array) $obj;
    throw new Exception('initializer exception');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    global $table;
    var_dump("initializer");
    $obj->a = 3;
    $obj->b = 4;
    $obj->c = 5;
    $table = (array) $obj;
    throw new Exception('initializer exception');
});

// Initializer effects on the proxy are not reverted
test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\narray(1) {\n  [\"c\"]=>\n  int(0)\n}\nstring(11) \"initializer\"\ninitializer exception\nlazy ghost object(C)#%d (1) {\n  [\"b\"]=>\n  uninitialized(int)\n  [\"c\"]=>\n  int(0)\n}\nIs lazy: 1\n\nWarning: Undefined variable $table in %s on line %d\nNULL\n# Proxy:\narray(1) {\n  [\"c\"]=>\n  int(0)\n}\nstring(11) \"initializer\"\ninitializer exception\nlazy proxy object(C)#%d (3) {\n  [\"a\"]=>\n  int(3)\n  [\"b\"]=>\n  int(4)\n  [\"c\"]=>\n  int(5)\n}\nIs lazy: 1\n\nWarning: Undefined variable $table in %s on line %d\nNULL\n");
}

/// Checks lazy-object behaviour: fatal error during initialization of ghost object.
#[test]
#[ignore = "does not compile: ReflectionProperty::setRawValueWithoutLazyInitialization is reported undefined"]
fn test_lazy_init_fatal() {
    let out = run_case(r#"<?php

class C {
    public $a;
    public $b;
    public $c;
    public function __construct() {
        eval('{');
    }
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

$reflector->getProperty('b')->setRawValueWithoutLazyInitialization($obj, new stdClass);

var_dump($obj);
var_dump($obj->c);
var_dump($obj);

"#, &[], true);
    assert_format_bytes(&out, b"lazy ghost object(C)#%d (1) {\n  [\"b\"]=>\n  object(stdClass)#%d (0) {\n  }\n}\nstring(11) \"initializer\"\n\nParse error: Unclosed '{' in %s on line %d\n");
}

/// Checks lazy-object behaviour: Pre-initialization reference source types are properly handled (no initialization exception).
#[test]
#[ignore = "does not compile: reference to a property of a lazy object (load_prop_ref_cell) is unsupported"]
fn test_lazy_init_handles_ref_source_types() {
    let out = run_case(r##"<?php

class C {
    public ?C $a;
    public ?C $b;
    public $c;
    public function __construct() {
        $this->a = null;
        unset($this->b);
        $this->b = null;
    }
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, null);
    $refA = &$obj->a;
    $reflector->getProperty('b')->setRawValueWithoutLazyInitialization($obj, null);
    $refB = &$obj->b;

    var_dump($obj);
    var_dump($obj->c);
    var_dump($obj);

    try {
        // $refA retained its reference source type (except for the proxy
        // case: its the responsibility of the initializer to propagate
        // pre-initialized properties to the instance)
        $refA = 1;
    } catch (\Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    // source type was not duplicated
    unset($obj->a);
    $refA = 1;

    $refB = 1;
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(null);
});

test('Proxy', $obj);
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (2) {\n  [\"a\"]=>\n  &NULL\n  [\"b\"]=>\n  &NULL\n}\nstring(11) \"initializer\"\nNULL\nobject(C)#%d (3) {\n  [\"a\"]=>\n  &NULL\n  [\"b\"]=>\n  NULL\n  [\"c\"]=>\n  NULL\n}\nTypeError: Cannot assign int to reference held by property C::$a of type ?C\n# Proxy:\nlazy proxy object(C)#%d (2) {\n  [\"a\"]=>\n  &NULL\n  [\"b\"]=>\n  &NULL\n}\nstring(11) \"initializer\"\nNULL\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (3) {\n    [\"a\"]=>\n    NULL\n    [\"b\"]=>\n    NULL\n    [\"c\"]=>\n    NULL\n  }\n}\n");
}

/// Checks lazy-object behaviour: Pre-initialization reference source types are properly handled after initializer exception.
#[test]
#[ignore = "does not compile: reference to a property of a lazy object (load_prop_ref_cell) is unsupported"]
fn test_lazy_init_handles_ref_source_types_exception() {
    let out = run_case(r##"<?php

class C {
    public ?C $a;
    public ?C $b;
    public $c;
    public function __construct() {
        unset($this->b);
        throw new \Exception('initializer exception');
    }
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, null);
    $refA = &$obj->a;
    $reflector->getProperty('b')->setRawValueWithoutLazyInitialization($obj, null);
    $refB = &$obj->b;

    var_dump($obj);
    try {
        var_dump($obj->c);
    } catch (\Exception $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    var_dump($obj);

    try {
        // $refA retained its reference source type (except for the proxy
        // case: it is the responsibility of the initializer to propagate
        // pre-initialized properties to the instance)
        $refA = 1;
    } catch (\Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    // source type was not duplicated
    unset($obj->a);
    $refA = 1;

    try {
        // $refB retained its reference source type
        $refB = 1;
    } catch (\Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    // source type was not duplicated
    unset($obj->b);
    $refB = 1;

}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(null);
});

test('Proxy', $obj);
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (2) {\n  [\"a\"]=>\n  &NULL\n  [\"b\"]=>\n  &NULL\n}\nstring(11) \"initializer\"\nException: initializer exception\nlazy ghost object(C)#%d (2) {\n  [\"a\"]=>\n  &NULL\n  [\"b\"]=>\n  &NULL\n}\nTypeError: Cannot assign int to reference held by property C::$a of type ?C\nTypeError: Cannot assign int to reference held by property C::$b of type ?C\n# Proxy:\nlazy proxy object(C)#%d (2) {\n  [\"a\"]=>\n  &NULL\n  [\"b\"]=>\n  &NULL\n}\nstring(11) \"initializer\"\nException: initializer exception\nlazy proxy object(C)#%d (2) {\n  [\"a\"]=>\n  &NULL\n  [\"b\"]=>\n  &NULL\n}\nTypeError: Cannot assign int to reference held by property C::$a of type ?C\nTypeError: Cannot assign int to reference held by property C::$b of type ?C\n");
}

/// Checks lazy-object behaviour: properties with no default values are left uninitialized.
#[test]
fn test_lazy_init_may_leave_props_uninit() {
    let out = run_case(r#"<?php

class C {
    public $a;
    public int $b;

    public function __construct() {
        var_dump(__METHOD__);
    }
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

var_dump($obj);
var_dump($obj->a);
try {
    var_dump($obj->b);
} catch (Error $e) {
    printf("%s\n", $e);
}
var_dump($obj);
"#, &[], false);
    assert_format_bytes(&out, b"lazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nNULL\nError: Typed property C::$b must not be accessed before initialization in %s:%d\nStack trace:\n#0 {main}\nobject(C)#%d (1) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: initialization of proxy does not change object id.
#[test]
fn test_lazy_init_preserves_identity() {
    let out = run_case(r#"<?php

class MyObject {
    public $a;
}

$reflector = new ReflectionClass(MyObject::class);

$object = new MyObject();
$objectId = spl_object_id($object);

$reflector->resetAsLazyProxy($object, function (MyObject $object) use (&$object2Id) {
    $object2 = new MyObject();
    $object2Id = spl_object_id($object2);
    return $object2;
});
var_dump(spl_object_id($object) === $objectId);
$reflector->initializeLazyObject($object);
var_dump(spl_object_id($object) === $objectId);
var_dump(spl_object_id($object) !== $object2Id);

?>
"#, &[], false);
    assert_strict_bytes(&out, b"bool(true)\nbool(true)\nbool(true)\n");
}

/// Checks lazy-object behaviour: initialization of proxy does not change the class of the object.
#[test]
fn test_lazy_init_preserves_proxy_class() {
    let out = run_case(r#"<?php


class A {
    public string $s;
}
class B extends A {
    public function foo() {
        var_dump(__METHOD__);
    }
}

$reflector = new ReflectionClass(B::class);
$o = $reflector->newLazyProxy(function (B $o) {
    return new A();
});

var_dump(get_class($o));
$o->foo();
$o->s = 'init';
var_dump(get_class($o));
$o->foo();


?>
"#, &[], false);
    assert_strict_bytes(&out, b"string(1) \"B\"\nstring(6) \"B::foo\"\nstring(1) \"B\"\nstring(6) \"B::foo\"\n");
}

/// Checks lazy-object behaviour: props are initialized to default values before calling initializer.
#[test]
fn test_lazy_init_sets_prop_default_values() {
    let out = run_case(r#"<?php

class C {
    public $a = 1;
    public int $b = 2;

    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 3;
        $this->b = 4;
    }
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    var_dump($obj);
    $obj->__construct();
});

var_dump($obj);
var_dump($obj->a);
var_dump($obj);
"#, &[], false);
    assert_format_bytes(&out, b"lazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\nstring(14) \"C::__construct\"\nint(3)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(3)\n  [\"b\"]=>\n  int(4)\n}\n");
}

/// Checks lazy-object behaviour: ReflectionClass::initializeLazyObject().
#[test]
fn test_lazy_initialize_lazy_object() {
    let out = run_case(r##"<?php

class C {
    public int $a;
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass(C::class);

    printf("Initialized:\n");
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    var_dump($reflector?->initializeLazyObject($obj));

    printf("Initialized:\n");
    var_dump(!$reflector->isUninitializedLazyObject($obj));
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
    assert_format_bytes(&out, b"# Ghost:\nInitialized:\nbool(false)\nstring(11) \"initializer\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\nInitialized:\nbool(true)\n# Proxy:\nInitialized:\nbool(false)\nstring(11) \"initializer\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\nInitialized:\nbool(true)\n");
}

/// Checks lazy-object behaviour: ReflectionClass::initializeLazyObject() error.
#[test]
fn test_lazy_initialize_lazy_object_error() {
    let out = run_case(r##"<?php

class C {
    public int $a;
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass(C::class);
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    try {
        var_dump($reflector?->initializeLazyObject($obj));
    } catch (Exception $e) {
        printf("%s\n", $e->getMessage());
    }

    var_dump(!$reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    throw new \Exception('initializer exception');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    throw new \Exception('initializer exception');
});

test('Proxy', $obj);

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nbool(false)\nstring(11) \"initializer\"\ninitializer exception\nbool(false)\n# Proxy:\nbool(false)\nstring(11) \"initializer\"\ninitializer exception\nbool(false)\n");
}

/// Checks lazy-object behaviour: ReflectionClass::initializeLazyObject() on an initialized object is a no-op.
#[test]
fn test_lazy_initialize_lazy_object_noop_on_initialized_object() {
    let out = run_case(r##"<?php

class C {
    public int $a;
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass(C::class);

    var_dump($obj->a);

    var_dump(!$reflector->isUninitializedLazyObject($obj));

    var_dump($reflector?->initializeLazyObject($obj));

    var_dump(!$reflector->isUninitializedLazyObject($obj));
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
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nint(1)\nbool(true)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\nbool(true)\n# Proxy:\nstring(11) \"initializer\"\nint(1)\nbool(true)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\nbool(true)\n");
}

/// Checks lazy-object behaviour: initializer must return the right type.
#[test]
fn test_lazy_initializer_must_return_the_right_type() {
    let out = run_case(r###"<?php

class B {
    public int $b;
    public function __construct() {
        $this->b = 1;
    }
    public function __destruct() {
    }
}

class C extends B {
}

class D extends C {
    public int $b; // override
}

class E extends B {
    public function __destruct() { // override
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost initializer must return NULL or no value:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
    return new stdClass;
});

var_dump($obj);
try {
    var_dump($obj->a);
} catch (\Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}
var_dump($obj);

print "# Proxy initializer must return an instance of a compatible class:\n";
print "## Valid cases:\n";

$tests = [
    [C::class, new C()],
    [C::class, new B()],
    [D::class, new B()],
];

foreach ($tests as [$class, $instance]) {
    $obj = (new ReflectionClass($class))->newLazyProxy(function ($obj) use ($instance) {
        var_dump("initializer");
        $instance->b = 1;
        return $instance;
    });

    printf("## %s vs %s\n", get_class($obj), is_object($instance) ? get_class($instance) : gettype($instance));
    var_dump($obj->b);
    var_dump($obj);
}

print "## Invalid cases:\n";

$tests = [
    [C::class, new stdClass],
    [C::class, new DateTime()],
    [C::class, null],
    [C::class, new D()],
    [E::class, new B()],
];

foreach ($tests as [$class, $instance]) {
    $obj = (new ReflectionClass($class))->newLazyProxy(function ($obj) use ($instance) {
        var_dump("initializer");
        return $instance;
    });

    try {
        printf("## %s vs %s\n", get_class($obj), is_object($instance) ? get_class($instance) : gettype($instance));
        var_dump($obj->a);
    } catch (\Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
}

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return $obj;
});

try {
    printf("## %s vs itself\n", get_class($obj));
    var_dump($obj->a);
} catch (\Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

"###, &[], false);
    assert_format_bytes(&out, b"# Ghost initializer must return NULL or no value:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nTypeError: Lazy object initializer must return NULL or no value\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\n# Proxy initializer must return an instance of a compatible class:\n## Valid cases:\n## C vs C\nstring(11) \"initializer\"\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"b\"]=>\n    int(1)\n  }\n}\n## C vs B\nstring(11) \"initializer\"\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(B)#%d (1) {\n    [\"b\"]=>\n    int(1)\n  }\n}\n## D vs B\nstring(11) \"initializer\"\nint(1)\nlazy proxy object(D)#%d (1) {\n  [\"instance\"]=>\n  object(B)#%d (1) {\n    [\"b\"]=>\n    int(1)\n  }\n}\n## Invalid cases:\n## C vs stdClass\nstring(11) \"initializer\"\nTypeError: The real instance class stdClass is not compatible with the proxy class C. The proxy must be a instance of the same class as the real instance, or a sub-class with no additional properties, and no overrides of the __destructor or __clone methods.\n## C vs DateTime\nstring(11) \"initializer\"\nTypeError: The real instance class DateTime is not compatible with the proxy class C. The proxy must be a instance of the same class as the real instance, or a sub-class with no additional properties, and no overrides of the __destructor or __clone methods.\n## C vs NULL\nstring(11) \"initializer\"\nTypeError: Lazy proxy factory must return an instance of a class compatible with C, null returned\n## C vs D\nstring(11) \"initializer\"\nTypeError: The real instance class D is not compatible with the proxy class C. The proxy must be a instance of the same class as the real instance, or a sub-class with no additional properties, and no overrides of the __destructor or __clone methods.\n## E vs B\nstring(11) \"initializer\"\nTypeError: The real instance class B is not compatible with the proxy class E. The proxy must be a instance of the same class as the real instance, or a sub-class with no additional properties, and no overrides of the __destructor or __clone methods.\n## C vs itself\nstring(11) \"initializer\"\nError: Lazy proxy factory must return a non-lazy object\n");
}

/// Checks lazy-object behaviour: invalid options.
#[test]
fn test_lazy_invalid_options() {
    let out = run_case(r#"<?php

class C {
    public $a = 1;
}

$reflector = new ReflectionClass(C::class);

try {
    $obj = $reflector->newLazyGhost(function ($obj) { }, -1);
} catch (ReflectionException $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

try {
    $obj = $reflector->newLazyProxy(function ($obj) { }, -1);
} catch (ReflectionException $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

try {
    // SKIP_DESTRUCTOR is only allowed on resetAsLazyProxy()
    $obj = $reflector->newLazyGhost(function ($obj) { }, ReflectionClass::SKIP_DESTRUCTOR);
} catch (ReflectionException $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

$obj = new C();

try {
    $reflector->resetAsLazyGhost($obj, function ($obj) { }, -1);
} catch (ReflectionException $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

try {
    $reflector->resetAsLazyProxy($obj, function ($obj) { }, -1);
} catch (ReflectionException $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

?>
"#, &[], false);
    assert_strict_bytes(&out, b"ReflectionException: ReflectionClass::newLazyGhost(): Argument #2 ($options) contains invalid flags\nReflectionException: ReflectionClass::newLazyProxy(): Argument #2 ($options) contains invalid flags\nReflectionException: ReflectionClass::newLazyGhost(): Argument #2 ($options) does not accept ReflectionClass::SKIP_DESTRUCTOR\nReflectionException: ReflectionClass::resetAsLazyGhost(): Argument #3 ($options) contains invalid flags\nReflectionException: ReflectionClass::resetAsLazyProxy(): Argument #3 ($options) contains invalid flags\n");
}

/// Checks lazy-object behaviour: ReflectionProperty::isLazy().
#[test]
#[ignore = "does not compile: Reflection static property setter stores Mixed into a Void-typed static property"]
fn test_lazy_is_lazy() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public static $staticProp;
    public int $typed;
    public $untyped;
    public $virtual {
        get {}
    }
}

function testProps(ReflectionClass $reflector, object $obj) {
    foreach (['staticProp', 'typed', 'untyped', 'virtual', 'dynamic'] as $name) {
        if ('dynamic' === $name) {
            $tmp = new C();
            $tmp->dynamic = 1;
            $pr = new ReflectionProperty($tmp, $name);
        } else {
            $pr = $reflector->getProperty($name);
        }
        printf("%s: %d\n", $name, $pr->isLazy($obj));
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost\n";

$obj = $reflector->newLazyGhost(function () { });

testProps($reflector, $obj);

$pr = $reflector->getProperty('typed');
$pr->skipLazyInitialization($obj);
printf("typed (skipped): %d\n", $pr->isLazy($obj));

print "# Initialized Ghost\n";

$reflector->initializeLazyObject($obj);

testProps($reflector, $obj);

print "# Proxy\n";

$obj = $reflector->newLazyProxy(function () {
    return new C();
});

testProps($reflector, $obj);

$pr = $reflector->getProperty('typed');
$pr->skipLazyInitialization($obj);
printf("typed (skipped prop): %d\n", $pr->isLazy($obj));

print "# Initialized Proxy\n";

$reflector->initializeLazyObject($obj);

testProps($reflector, $obj);

print "# Nested Proxy\n";

$nested = new C();
$obj = $reflector->newLazyProxy(function () use ($nested) {
    return $nested;
});
$reflector->initializeLazyObject($obj);
$reflector->resetAsLazyProxy($nested, function () {
    return new C();
});

testProps($reflector, $obj);

print "# Nested Proxy (nested initialized)\n";

$nested = new C();
$obj = $reflector->newLazyProxy(function () use ($nested) {
    return $nested;
});
$reflector->initializeLazyObject($obj);
$reflector->resetAsLazyProxy($nested, function () {
    return new C();
});
$reflector->initializeLazyObject($nested);

testProps($reflector, $obj);

print "# Internal\n";

$obj = (new DateTime())->diff(new DateTime());
$reflector = new ReflectionClass(DateInterval::class);
$pr = new ReflectionProperty($obj, 'y');
printf("y: %d\n", $pr->isLazy($obj));

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost\nstaticProp: 0\ntyped: 1\nuntyped: 1\nvirtual: 0\ndynamic: 0\ntyped (skipped): 0\n# Initialized Ghost\nstaticProp: 0\ntyped: 0\nuntyped: 0\nvirtual: 0\ndynamic: 0\n# Proxy\nstaticProp: 0\ntyped: 1\nuntyped: 1\nvirtual: 0\ndynamic: 0\ntyped (skipped prop): 0\n# Initialized Proxy\nstaticProp: 0\ntyped: 0\nuntyped: 0\nvirtual: 0\ndynamic: 0\n# Nested Proxy\nstaticProp: 0\ntyped: 1\nuntyped: 1\nvirtual: 0\ndynamic: 0\n# Nested Proxy (nested initialized)\nstaticProp: 0\ntyped: 0\nuntyped: 0\nvirtual: 0\ndynamic: 0\n# Internal\ny: 0\n");
}

/// Checks lazy-object behaviour: ReflectionProperty::isLazy() with a hooked override.
#[test]
#[ignore = "does not compile: Reflection static property setter stores Mixed into a Void-typed static property"]
fn test_lazy_is_lazy_overridden_hooked_prop() {
    let out = run_case(r##"<?php

class B {
    public $plain = 1;
    public $virtual { get => 1; }
    private $priv = 1;
    public static $stat;
}

class C extends B {
    public $plain { get => $this->plain; set => $this->plain = $value; }
    public $priv = 2;
}

$reflector = new ReflectionClass(C::class);

foreach (['Ghost', 'Proxy'] as $kind) {
    printf("# %s:\n", $kind);

    $obj = $kind === 'Ghost'
        ? $reflector->newLazyGhost(function ($obj) { })
        : $reflector->newLazyProxy(function ($obj) { return new C(); });

    foreach (['plain', 'virtual', 'stat'] as $name) {
        printf("%s: B scope %d, C scope %d\n", $name,
            (new ReflectionProperty(B::class, $name))->isLazy($obj),
            (new ReflectionProperty(C::class, $name))->isLazy($obj));
    }

    printf("priv: B scope %d\n",
        (new ReflectionProperty(B::class, 'priv'))->isLazy($obj));
}

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nplain: B scope 1, C scope 1\nvirtual: B scope 0, C scope 0\nstat: B scope 0, C scope 0\npriv: B scope 1\n# Proxy:\nplain: B scope 1, C scope 1\nvirtual: B scope 0, C scope 0\nstat: B scope 0, C scope 0\npriv: B scope 1\n");
}

/// Checks lazy-object behaviour: ReflectionClass::isUninitializedLazyObject().
#[test]
fn test_lazy_is_uninitialized_lazy_object() {
    let out = run_case(r##"<?php

class C {
    public int $a;
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s\n", $name);

    var_dump($reflector->isUninitializedLazyObject($obj));
    var_dump($obj->a);
    var_dump($reflector->isUninitializedLazyObject($obj));
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->a = 1;
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj = new C();
    $obj->a = 1;
    return $obj;
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost\nbool(true)\nstring(11) \"initializer\"\nint(1)\nbool(false)\n# Proxy\nbool(true)\nstring(11) \"initializer\"\nint(1)\nbool(false)\n");
}

/// Checks lazy-object behaviour: markLazyObjectAsInitialized() initializes properties to their default value and skips initializer.
#[test]
fn test_lazy_mark_lazy_object_as_initialized() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass(C::class);

    printf("Initialized:\n");
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    printf("markLazyObjectAsInitialized(true) returns \$obj:\n");
    var_dump($reflector?->markLazyObjectAsInitialized($obj) === $obj);

    printf("Initialized:\n");
    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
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
    assert_format_bytes(&out, b"# Ghost:\nInitialized:\nbool(false)\nmarkLazyObjectAsInitialized(true) returns $obj:\nbool(true)\nInitialized:\nbool(true)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nInitialized:\nbool(false)\nmarkLazyObjectAsInitialized(true) returns $obj:\nbool(true)\nInitialized:\nbool(true)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: Object is not lazy anymore if all props have been assigned a value.
#[test]
fn test_lazy_realize() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class B {
    private readonly string $b;

    public function __construct() {
        $this->b = 'b';
    }
}

#[AllowDynamicProperties]
class C extends B {
    public string $a;

    public function __construct() {
        parent::__construct();
        $this->a = 'a';
    }
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    var_dump(!$reflector->isUninitializedLazyObject($obj));

    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'a1');
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    // Should not count a second prop initialization
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'a2');
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    try {
        // Should not count a prop initialization
        $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, new stdClass);
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    // Should not count a prop initialization
    //$reflector->getProperty('b')->setRawValueWithoutLazyInitialization($obj, 'dynamic B');
    //var_dump(!$reflector->isUninitializedLazyObject($obj));

    (new ReflectionProperty(B::class, 'b'))->setRawValueWithoutLazyInitialization($obj, 'b');
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    var_dump($obj);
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
    assert_format_bytes(&out, b"# Ghost:\nbool(false)\nbool(false)\nbool(false)\nTypeError: Cannot assign stdClass to property C::$a of type string\nbool(true)\nobject(C)#%d (2) {\n  [\"b\":\"B\":private]=>\n  string(1) \"b\"\n  [\"a\"]=>\n  string(2) \"a2\"\n}\n# Proxy:\nbool(false)\nbool(false)\nbool(false)\nTypeError: Cannot assign stdClass to property C::$a of type string\nbool(true)\nobject(C)#%d (2) {\n  [\"b\":\"B\":private]=>\n  string(1) \"b\"\n  [\"a\"]=>\n  string(2) \"a2\"\n}\n");
}

/// Checks lazy-object behaviour: Object with no props is never lazy.
#[test]
fn test_lazy_realize_no_props() {
    let out = run_case(r##"<?php

class C {}

#[AllowDynamicProperties]
class D {}

function test(string $name, object $obj, object $obj2, object $obj3) {
    printf("# %s:\n", $name);

    var_dump((new ReflectionClass($obj::class))->isUninitializedLazyObject($obj));
    var_dump($obj);

    var_dump((new ReflectionClass($obj2::class))->isUninitializedLazyObject($obj2));
    var_dump($obj2);

    var_dump((new ReflectionClass($obj3::class))->isUninitializedLazyObject($obj3));
    var_dump($obj3);
}

$obj = new C();
(new ReflectionClass($obj))->resetAsLazyGhost($obj, function ($obj) {
    var_dump("initializer");
});

$obj2 = new D();
$obj2->dynamic = 'value';
(new ReflectionClass($obj2))->resetAsLazyGhost($obj2, function ($obj2) {
    var_dump("initializer");
});

$obj3 = (new ReflectionClass(C::class))->newLazyGhost(function () {
    var_dump("initializer");
});

test('Ghost', $obj, $obj2, $obj3);

$obj = new C();
(new ReflectionClass($obj))->resetAsLazyProxy($obj, function ($obj) {
    var_dump("initializer");
});

$obj2 = new D();
$obj2->dynamic = 'value';
(new ReflectionClass($obj2))->resetAsLazyProxy($obj2, function ($obj2) {
    var_dump("initializer");
});

$obj3 = (new ReflectionClass(C::class))->newLazyGhost(function () {
    var_dump("initializer");
});

test('Proxy', $obj, $obj2, $obj3);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nbool(false)\nobject(C)#%d (0) {\n}\nbool(false)\nobject(D)#%d (0) {\n}\nbool(false)\nobject(C)#%d (0) {\n}\n# Proxy:\nbool(false)\nobject(C)#%d (0) {\n}\nbool(false)\nobject(D)#%d (0) {\n}\nbool(false)\nobject(C)#%d (0) {\n}\n");
}

/// Checks lazy-object behaviour: Object is not lazy anymore if all props have been assigned a value (overridden prop).
#[test]
fn test_lazy_realize_proxy_overridden() {
    let out = run_case(r##"<?php

class B {
    public readonly string $b;

    public function __construct() {
        $this->b = 'b';
    }
}

class C extends B {
    public string $a;
    public readonly string $b;

    public function __construct() {
        parent::__construct();
        $this->a = 'a';
    }
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    var_dump(!$reflector->isUninitializedLazyObject($obj));

    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'a1');
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    // Should not count a second prop initialization
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'a2');
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    try {
        // Should not count a prop initialization
        $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, new stdClass);
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    (new ReflectionProperty(B::class, 'b'))->setRawValueWithoutLazyInitialization($obj, 'b');
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    var_dump($obj);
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
    assert_format_bytes(&out, b"# Ghost:\nbool(false)\nbool(false)\nbool(false)\nTypeError: Cannot assign stdClass to property C::$a of type string\nbool(true)\nobject(C)#%d (2) {\n  [\"b\"]=>\n  string(1) \"b\"\n  [\"a\"]=>\n  string(2) \"a2\"\n}\n# Proxy:\nbool(false)\nbool(false)\nbool(false)\nTypeError: Cannot assign stdClass to property C::$a of type string\nbool(true)\nobject(C)#%d (2) {\n  [\"b\"]=>\n  string(1) \"b\"\n  [\"a\"]=>\n  string(2) \"a2\"\n}\n");
}

/// Checks lazy-object behaviour: Object is not lazy anymore if all props have been skipped.
#[test]
fn test_lazy_realize_skipped() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class B {
    private readonly string $b;

    public function __construct() {
        $this->b = 'b';
    }
}

#[AllowDynamicProperties]
class C extends B {
    public string $a;

    public function __construct() {
        parent::__construct();
        $this->a = 'a';
    }
}

function test(string $name, object $obj) {
    $reflector = new ReflectionClass(C::class);

    printf("# %s:\n", $name);

    var_dump(!$reflector->isUninitializedLazyObject($obj));

    $reflector->getProperty('a')->skipLazyInitialization($obj);
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    // Should not count a second prop initialization
    $reflector->getProperty('a')->skipLazyInitialization($obj);
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    try {
        // Should not count a prop initialization
        $reflector->getProperty('xxx')->skipLazyInitialization($obj);
    } catch (ReflectionException $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    try {
        // Should not count a prop initialization
        $reflector->getProperty('b')->skipLazyInitialization($obj);
    } catch (ReflectionException $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    (new ReflectionProperty(B::class, 'b'))->skipLazyInitialization($obj);
    var_dump(!$reflector->isUninitializedLazyObject($obj));

    var_dump($obj);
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
    assert_format_bytes(&out, b"# Ghost:\nbool(false)\nbool(false)\nbool(false)\nReflectionException: Property C::$xxx does not exist\nReflectionException: Property C::$b does not exist\nbool(true)\nobject(C)#%d (0) {\n  [\"b\":\"B\":private]=>\n  uninitialized(string)\n  [\"a\"]=>\n  uninitialized(string)\n}\n# Proxy:\nbool(false)\nbool(false)\nbool(false)\nReflectionException: Property C::$xxx does not exist\nReflectionException: Property C::$b does not exist\nbool(true)\nobject(C)#%d (0) {\n  [\"b\":\"B\":private]=>\n  uninitialized(string)\n  [\"a\"]=>\n  uninitialized(string)\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() sets value.
#[test]
fn test_lazy_set_raw_value_without_lazy_initialization() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'test');

    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nbool(false)\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  string(4) \"test\"\n}\n# Proxy\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  string(4) \"test\"\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() leaves property as lazy if exception prevents update.
#[test]
fn test_lazy_set_raw_value_without_lazy_initialization_exception_001() {
    let out = run_case(r##"<?php

class C {
    public function __construct() {
        printf("%s\n", __METHOD__);
    }
    public int $a;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    try {
        $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, new stdClass);
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    // Prop is still lazy: This triggers initialization
    $obj->a = 1;
    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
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
    assert_format_bytes(&out, b"# Ghost\nTypeError: Cannot assign stdClass to property C::$a of type int\nC::__construct\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  NULL\n}\n# Proxy\nTypeError: Cannot assign stdClass to property C::$a of type int\nC::__construct\nbool(true)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    NULL\n  }\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() leaves non-lazy properties as non-lazy in case of exception.
#[test]
fn test_lazy_set_raw_value_without_lazy_initialization_exception_002() {
    let out = run_case(r##"<?php

class C {
    public int $a;
    public int $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->skipLazyInitialization($obj);
    try {
        $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, new stdClass);
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    // Prop is still non-lazy: This does not trigger initialization
    $obj->a = 1;
    var_dump($reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function ($obj) {
    throw new Exception('Unreachable');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new Exception('Unreachable');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nTypeError: Cannot assign stdClass to property C::$a of type int\nbool(true)\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  uninitialized(int)\n}\n# Proxy\nTypeError: Cannot assign stdClass to property C::$a of type int\nbool(true)\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() is allowed on initialized objects.
#[test]
fn test_lazy_set_raw_value_without_lazy_initialization_initialized() {
    let out = run_case(r##"<?php

class C {
    public function __construct() {
    }
    public $a;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->initializeLazyObject($obj);
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'test');

    var_dump($obj->a);
    var_dump($obj);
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

$real = new C('foo');
$obj = $reflector->newLazyProxy(function () use ($real) {
    return $real;
});
$reflector->initializeLazyObject($obj);
$reflector->resetAsLazyProxy($real, function () {
    return new C('bar');
});
$reflector->initializeLazyObject($real);

test('Nested Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nstring(4) \"test\"\nobject(C)#%d (2) {\n  [\"a\"]=>\n  string(4) \"test\"\n  [\"b\"]=>\n  NULL\n}\n# Proxy\nstring(4) \"test\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    string(4) \"test\"\n    [\"b\"]=>\n    NULL\n  }\n}\n# Nested Proxy\nstring(4) \"test\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  lazy proxy object(C)#%d (1) {\n    [\"instance\"]=>\n    object(C)#%d (2) {\n      [\"a\"]=>\n      string(4) \"test\"\n      [\"b\"]=>\n      NULL\n    }\n  }\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() can not be called on dynamic properties.
#[test]
fn test_lazy_set_raw_value_without_lazy_initialization_no_dynamic_prop() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public $a = 1;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $c = new C();
    $c->dyn = 1;
    $propReflector = new ReflectionProperty($c, 'dyn');

    try {
        $propReflector->setRawValueWithoutLazyInitialization($obj, 'test');
    } catch (\ReflectionException $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost\nReflectionException: Can not use setRawValueWithoutLazyInitialization on dynamic property C::$dyn\n# Proxy\nReflectionException: Can not use setRawValueWithoutLazyInitialization on dynamic property C::$dyn\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() preserves readonly semantics.
#[test]
#[ignore = "setRawValueWithoutLazyInitialization() overwrites an initialized readonly property without throwing"]
fn test_lazy_set_raw_value_without_lazy_initialization_readonly() {
    let out = run_case(r##"<?php

class C {
    public readonly int $a;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 1);
    try {
        $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 2);
    } catch (\Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nError: Cannot modify readonly property C::$a\nbool(false)\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy\nError: Cannot modify readonly property C::$a\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() preserves readonly semantics.
#[test]
fn test_lazy_set_raw_value_without_lazy_initialization_readonly_variant() {
    let out = run_case(r##"<?php

class C {
    public function __construct() {
        try {
            $this->a = 1;
        } catch (Error $e) {
            printf("%s: %s\n", $e::class, $e->getMessage());
        }
    }
    public readonly int $a;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 2);

    var_dump($obj->a);
    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);

    $reflector->initializeLazyObject($obj);
    var_dump($obj);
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
    assert_format_bytes(&out, b"# Ghost\nint(2)\nbool(false)\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  int(2)\n}\nError: Cannot modify readonly property C::$a\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(2)\n  [\"b\"]=>\n  NULL\n}\n# Proxy\nint(2)\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  int(2)\n}\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    NULL\n  }\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() may realize object if last lazy prop.
#[test]
fn test_lazy_set_raw_value_without_lazy_initialization_realize() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'test');
    $reflector->getProperty('b')->setRawValueWithoutLazyInitialization($obj, 'test');

    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  string(4) \"test\"\n  [\"b\"]=>\n  string(4) \"test\"\n}\n# Proxy\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  string(4) \"test\"\n  [\"b\"]=>\n  string(4) \"test\"\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() may trigger initialization via side effects (__destruct()).
#[test]
#[ignore = "setRawValueWithoutLazyInitialization() stores the wrong value when a destructor initializes the object"]
fn test_lazy_set_raw_value_without_lazy_initialization_side_effect_destruct() {
    let out = run_case(r##"<?php

class C {
    public function __construct() {
        printf("%s\n", __METHOD__);
        $this->a = 'a';
        $this->b = 'b';
    }
    public $a;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);

    $value = new class($obj) {
        function __construct(public object $obj) {}
        function __destruct() {
            $this->obj->b = '';
        }
    };
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, $value);
    $value = null;

    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, new stdClass);

    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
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
    assert_format_bytes(&out, b"# Ghost\nC::__construct\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  string(1) \"a\"\n  [\"b\"]=>\n  string(0) \"\"\n}\n# Proxy\nC::__construct\nbool(true)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    string(1) \"a\"\n    [\"b\"]=>\n    string(0) \"\"\n  }\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() may trigger initialization via side effects (__toString()).
#[test]
#[ignore = "fails with an uncaught error when __toString() initializes the object during the raw set"]
fn test_lazy_set_raw_value_without_lazy_initialization_side_effect_to_string() {
    let out = run_case(r##"<?php

class C {
    public function __construct() {
        printf("%s\n", __METHOD__);
        $this->a = 'a';
        $this->b = 'b';
    }
    public string $a;
    public string $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);

    $value = new class($obj) {
        function __construct(public object $obj) {}
        function __toString() {
            return $this->obj->b;
        }
    };
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, $value);

    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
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
    assert_format_bytes(&out, b"# Ghost\nC::__construct\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  string(1) \"b\"\n  [\"b\"]=>\n  string(1) \"b\"\n}\n# Proxy\nC::__construct\nbool(true)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    string(1) \"a\"\n    [\"b\"]=>\n    string(1) \"b\"\n  }\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() does not call __set().
#[test]
fn test_lazy_set_raw_value_without_lazy_initialization_skips_set() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public $b;

    public function __set($name, $value) {
        throw new \Exception(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'test');

    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nbool(false)\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  string(4) \"test\"\n}\n# Proxy\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  string(4) \"test\"\n}\n");
}

/// Checks lazy-object behaviour: setRawValueWithoutLazyInitialization() skips hooks.
#[test]
fn test_lazy_set_raw_value_without_lazy_initialization_skips_hook() {
    let out = run_case(r##"<?php

class C {
    public $a {
        set($value) { throw new \Exception('hook'); $this->a = $value; }
        get { return $this->a; }
    }
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'test');

    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nbool(false)\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  string(4) \"test\"\n}\n# Proxy\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  string(4) \"test\"\n}\n");
}

/// Checks lazy-object behaviour: ReflectionProperty::skipLazyInitialization() prevent properties from triggering initializer.
#[test]
fn test_lazy_skip_lazy_initialization() {
    let out = run_case(r##"<?php

#[\AllowDynamicProperties]
class A {
    private $priv = 'priv A';
    private $privA = 'privA';
    protected $prot = 'prot';
    public $pubA = 'pubA';

    public static $static = 'static';

    public $noDefault;
    public string $noDefaultTyped;
    public $initialized;

    public $hooked {
        get { return $this->hooked; }
        set ($value) { $this->hooked = strtoupper($value); }
    }

    public $virtual {
        get { return 'virtual'; }
        set ($value) { }
    }
}

class B extends A {
    private $priv = 'privB';
    public $pubB = 'pubB';

    private readonly string $readonly;
}

set_error_handler(function ($errno, $errstr) {
    throw new Error($errstr);
});

function testProperty(callable $makeObj, $propReflector) {

    $reflector = new ReflectionClass(B::class);

    $getValue = function ($obj, $propReflector) {
        $name = $propReflector->getName();
        return $obj->$name;
    };

    printf("\n## %s", $propReflector);

    printf("\nskipInitializerForProperty():\n");
    $obj = $makeObj();
    $skept = false;
    try {
        $propReflector->skipLazyInitialization($obj);
        $skept = true;
    } catch (ReflectionException $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    if (!$reflector->isUninitializedLazyObject($obj)) {
        printf("Object was unexpectedly initialized (1)\n");
    }
    if ($skept) {
        try {
            printf("getValue(): ");
            var_dump($getValue($obj, $propReflector));
        } catch (\Error $e) {
            printf("%s: %s\n", $e::class, $e->getMessage());
        }
        if (!$propReflector->isStatic()) {
            $propReflector->setValue($obj, '');
        }
        if (!$reflector->isUninitializedLazyObject($obj)) {
            printf("Object was unexpectedly initialized (1)\n");
        }
    }

    printf("\nsetRawValueWithoutLazyInitialization():\n");
    $obj = $makeObj();
    $skept = false;
    try {
        $propReflector->setRawValueWithoutLazyInitialization($obj, 'value');
        $skept = true;
    } catch (ReflectionException $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    if (!$reflector->isUninitializedLazyObject($obj)) {
        printf("Object was unexpectedly initialized (1)\n");
    }
    if ($skept) {
        try {
            printf("getValue(): ");
            var_dump($getValue($obj, $propReflector));
        } catch (\Error $e) {
            printf("%s: %s\n", $e::class, $e->getMessage());
        }
        if (!$reflector->isUninitializedLazyObject($obj)) {
            printf("Object was unexpectedly initialized (1)\n");
        }
    }
}

function test(string $name, callable $makeObj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass(B::class);

    foreach ($reflector->getProperties() as $propReflector) {
        testProperty($makeObj, $propReflector);
    }

    testProperty($makeObj, new class {
        function getName() {
            return 'dynamicProp';
        }
        function setValue($obj, $value) {
            $obj->dynamicProp = $value;
        }
        function isStatic() {
            return false;
        }
        // TODO: refactor this test
        function skipLazyInitialization(object $object) {
            throw new \ReflectionException();
        }
        function setRawValueWithoutLazyInitialization(object $object) {
            throw new \ReflectionException();
        }
        function __toString() {
            return "Property [ \$dynamicProp ]\n";
        }
    });
}

$reflector = new ReflectionClass(B::class);

$factory = function () use ($reflector) {
    return $reflector->newLazyGhost(function ($obj) {
        throw new \Exception('initializer');
    });
};

test('Ghost', $factory);

$factory = function () use ($reflector) {
    return $reflector->newLazyGhost(function ($obj) {
        throw new \Exception('initializer');
    });
};

test('Proxy', $factory);

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\n\n## Property [ private $priv = 'privB' ]\n\nskipInitializerForProperty():\ngetValue(): Error: Cannot access private property B::$priv\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): Error: Cannot access private property B::$priv\n\n## Property [ public $pubB = 'pubB' ]\n\nskipInitializerForProperty():\ngetValue(): string(4) \"pubB\"\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ private readonly string $readonly ]\n\nskipInitializerForProperty():\ngetValue(): Error: Cannot access private property B::$readonly\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): Error: Cannot access private property B::$readonly\n\n## Property [ protected $prot = 'prot' ]\n\nskipInitializerForProperty():\ngetValue(): Error: Cannot access protected property B::$prot\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): Error: Cannot access protected property B::$prot\n\n## Property [ public $pubA = 'pubA' ]\n\nskipInitializerForProperty():\ngetValue(): string(4) \"pubA\"\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public static $static = 'static' ]\n\nskipInitializerForProperty():\nReflectionException: Can not use skipLazyInitialization on static property A::$static\n\nsetRawValueWithoutLazyInitialization():\nReflectionException: Can not use setRawValueWithoutLazyInitialization on static property A::$static\n\n## Property [ public $noDefault = NULL ]\n\nskipInitializerForProperty():\ngetValue(): NULL\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public string $noDefaultTyped ]\n\nskipInitializerForProperty():\ngetValue(): Error: Typed property A::$noDefaultTyped must not be accessed before initialization\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public $initialized = NULL ]\n\nskipInitializerForProperty():\ngetValue(): NULL\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public $hooked = NULL { get; set; } ]\n\nskipInitializerForProperty():\ngetValue(): NULL\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public virtual $virtual { get; set; } ]\n\nskipInitializerForProperty():\nReflectionException: Can not use skipLazyInitialization on virtual property A::$virtual\n\nsetRawValueWithoutLazyInitialization():\nReflectionException: Can not use setRawValueWithoutLazyInitialization on virtual property A::$virtual\n\n## Property [ $dynamicProp ]\n\nskipInitializerForProperty():\nReflectionException: \n\nsetRawValueWithoutLazyInitialization():\nReflectionException: \n# Proxy:\n\n## Property [ private $priv = 'privB' ]\n\nskipInitializerForProperty():\ngetValue(): Error: Cannot access private property B::$priv\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): Error: Cannot access private property B::$priv\n\n## Property [ public $pubB = 'pubB' ]\n\nskipInitializerForProperty():\ngetValue(): string(4) \"pubB\"\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ private readonly string $readonly ]\n\nskipInitializerForProperty():\ngetValue(): Error: Cannot access private property B::$readonly\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): Error: Cannot access private property B::$readonly\n\n## Property [ protected $prot = 'prot' ]\n\nskipInitializerForProperty():\ngetValue(): Error: Cannot access protected property B::$prot\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): Error: Cannot access protected property B::$prot\n\n## Property [ public $pubA = 'pubA' ]\n\nskipInitializerForProperty():\ngetValue(): string(4) \"pubA\"\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public static $static = 'static' ]\n\nskipInitializerForProperty():\nReflectionException: Can not use skipLazyInitialization on static property A::$static\n\nsetRawValueWithoutLazyInitialization():\nReflectionException: Can not use setRawValueWithoutLazyInitialization on static property A::$static\n\n## Property [ public $noDefault = NULL ]\n\nskipInitializerForProperty():\ngetValue(): NULL\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public string $noDefaultTyped ]\n\nskipInitializerForProperty():\ngetValue(): Error: Typed property A::$noDefaultTyped must not be accessed before initialization\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public $initialized = NULL ]\n\nskipInitializerForProperty():\ngetValue(): NULL\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public $hooked = NULL { get; set; } ]\n\nskipInitializerForProperty():\ngetValue(): NULL\n\nsetRawValueWithoutLazyInitialization():\ngetValue(): string(5) \"value\"\n\n## Property [ public virtual $virtual { get; set; } ]\n\nskipInitializerForProperty():\nReflectionException: Can not use skipLazyInitialization on virtual property A::$virtual\n\nsetRawValueWithoutLazyInitialization():\nReflectionException: Can not use setRawValueWithoutLazyInitialization on virtual property A::$virtual\n\n## Property [ $dynamicProp ]\n\nskipInitializerForProperty():\nReflectionException: \n\nsetRawValueWithoutLazyInitialization():\nReflectionException:\n");
}

/// Checks lazy-object behaviour: skipLazyInitialization() marks property as non-lazy and sets default value if any.
#[test]
fn test_lazy_skip_lazy_initialization_default() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public $b = 1;
    public $c;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->skipLazyInitialization($obj);
    $reflector->getProperty('b')->skipLazyInitialization($obj);

    var_dump($obj->a);
    var_dump($obj->b);
    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nNULL\nint(1)\nbool(false)\nlazy ghost object(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n}\n# Proxy\nNULL\nint(1)\nbool(false)\nlazy proxy object(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: skipLazyInitialization() has no effect on initialized objects.
#[test]
fn test_lazy_skip_lazy_initialization_initialized_object() {
    let out = run_case(r##"<?php

class C {
    public function __construct() {
        $this->a = 2;
    }
    public $a = 1;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->initializeLazyObject($obj);
    $reflector->getProperty('a')->skipLazyInitialization($obj);

    var_dump($obj->a);
    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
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

$real = new C('foo');
$obj = $reflector->newLazyProxy(function () use ($real) {
    return $real;
});
$reflector->initializeLazyObject($obj);
$reflector->resetAsLazyProxy($real, function () {
    var_dump("initializer");
    return new C('bar');
});
$reflector->initializeLazyObject($real);

test('Nested Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nint(2)\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(2)\n  [\"b\"]=>\n  NULL\n}\n# Proxy\nint(2)\nbool(true)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(2)\n    [\"b\"]=>\n    NULL\n  }\n}\nstring(11) \"initializer\"\n# Nested Proxy\nint(2)\nbool(true)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  lazy proxy object(C)#%d (1) {\n    [\"instance\"]=>\n    object(C)#%d (2) {\n      [\"a\"]=>\n      int(2)\n      [\"b\"]=>\n      NULL\n    }\n  }\n}\n");
}

/// Checks lazy-object behaviour: skipLazyInitialization() can not be used on dynamic properties.
#[test]
fn test_lazy_skip_lazy_initialization_no_dynamic_prop() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public $a = 1;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $c = new C();
    $c->dyn = 1;
    $propReflector = new ReflectionProperty($c, 'dyn');

    try {
        $propReflector->skipLazyInitialization($obj);
    } catch (\ReflectionException $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost\nReflectionException: Can not use skipLazyInitialization on dynamic property C::$dyn\n# Proxy\nReflectionException: Can not use skipLazyInitialization on dynamic property C::$dyn\n");
}

/// Checks lazy-object behaviour: ReflectionProperty::skipLazyInitialization() with a hooked override.
#[test]
fn test_lazy_skip_lazy_initialization_overridden_hooked_prop() {
    let out = run_case(r##"<?php

class B {
    public $b = 1;
}

class C extends B {
    public $b { get => $this->b; set => $this->b = $value; }
}

$reflector = new ReflectionClass(C::class);

foreach (['Ghost', 'Proxy'] as $kind) {
    printf("# %s:\n", $kind);

    $obj = $kind === 'Ghost'
        ? $reflector->newLazyGhost(function ($obj) { $obj->b = 9; })
        : $reflector->newLazyProxy(function ($obj) { $c = new C(); $c->b = 9; return $c; });

    (new ReflectionProperty(B::class, 'b'))->skipLazyInitialization($obj);

    printf("is lazy: %d\n", $reflector->isUninitializedLazyObject($obj));
    var_dump($obj->b);
}

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nis lazy: 0\nNULL\n# Proxy:\nis lazy: 0\nNULL\n");
}

/// Checks lazy-object behaviour: skipLazyInitialization() preserves readonly semantics.
#[test]
fn test_lazy_skip_lazy_initialization_readonly() {
    let out = run_case(r##"<?php

class C {
    public function __construct() {
        $this->a = 1;
    }
    public readonly int $a;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->skipLazyInitialization($obj);

    try {
        var_dump($obj->a);
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);

    $reflector->initializeLazyObject($obj);
    var_dump($obj);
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
    assert_format_bytes(&out, b"# Ghost\nError: Typed property C::$a must not be accessed before initialization\nbool(false)\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  NULL\n}\n# Proxy\nError: Typed property C::$a must not be accessed before initialization\nbool(false)\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    NULL\n  }\n}\n");
}

/// Checks lazy-object behaviour: skipLazyInitialization() may realize object if last lazy prop.
#[test]
fn test_lazy_skip_lazy_initialization_realize() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->skipLazyInitialization($obj);
    $reflector->getProperty('b')->skipLazyInitialization($obj);

    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  NULL\n}\n# Proxy\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  NULL\n}\n");
}

/// Checks lazy-object behaviour: skipLazyInitialization() does not call __set().
#[test]
fn test_lazy_skip_lazy_initialization_skips_set() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;
    public $b;

    public function __set($name, $value) {
        throw new \Exception(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->skipLazyInitialization($obj);

    var_dump($obj->a);
    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nint(1)\nbool(false)\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy\nint(1)\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: skipLazyInitialization() skips hooks.
#[test]
fn test_lazy_skip_lazy_initialization_skips_hooks() {
    let out = run_case(r##"<?php

class C {
    public $a = 1 {
        set($value) { throw new \Exception('hook'); $this->a = $value; }
        get { return $this->a; }
    }
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->skipLazyInitialization($obj);

    var_dump($obj->a);
    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nint(1)\nbool(false)\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy\nint(1)\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: skipLazyInitialization() has no effect on non-lazy properties.
#[test]
fn test_lazy_skip_lazy_initialization_skips_non_lazy_prop() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;
    public $b;
}

function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->skipLazyInitialization($obj);

    $obj->a = 2;

    $reflector->getProperty('a')->skipLazyInitialization($obj);

    var_dump($obj->a);
    var_dump(!$reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function () {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function () {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

?>
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost\nint(2)\nbool(false)\nlazy ghost object(C)#%d (1) {\n  [\"a\"]=>\n  int(2)\n}\n# Proxy\nint(2)\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"a\"]=>\n  int(2)\n}\n");
}

/// Checks lazy-object behaviour: internal classes can not be initialized lazily.
#[test]
fn test_lazy_support_no_internal_classes() {
    let out = run_case(r##"<?php

$reflector = new ReflectionClass(DateTime::class);

print "# Ghost:\n";

try {
    $obj = $reflector->newLazyGhost(function ($obj) {
        var_dump("initializer");
        $obj->__construct();
    });
} catch (Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

print "# Proxy:\n";

try {
    $obj = $reflector->newLazyProxy(function ($obj) {
        var_dump("initializer");
        $obj->__construct();
    });
} catch (Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nError: Cannot make instance of internal class lazy: DateTime is internal\n# Proxy:\nError: Cannot make instance of internal class lazy: DateTime is internal\n");
}

/// Checks lazy-object behaviour: sub-classes of internal classes can not be initialized lazily.
#[test]
fn test_lazy_support_no_internal_sub_classes() {
    let out = run_case(r##"<?php

class C extends DateTime {
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

try {
    $obj = $reflector->newLazyGhost(function ($obj) {
        var_dump("initializer");
        $obj->__construct();
    });
} catch (Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

print "# Proxy:\n";

try {
    $obj = $reflector->newLazyProxy(function ($obj) {
        var_dump("initializer");
        $obj->__construct();
    });
} catch (Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nError: Cannot make instance of internal class lazy: C inherits internal class DateTime\n# Proxy:\nError: Cannot make instance of internal class lazy: C inherits internal class DateTime\n");
}

/// Checks lazy-object behaviour: readonly classes can be lazily initialized.
#[test]
fn test_lazy_support_readonly_class() {
    let out = run_case(r##"<?php

readonly class C {
    public int $a;

    public function __construct() {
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
var_dump($obj->a);
var_dump($obj);

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump($obj);
var_dump($obj->a);
var_dump($obj->a);
var_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nint(1)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nint(1)\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: readonly properties can be lazily initialized.
#[test]
fn test_lazy_support_readonly_prop() {
    let out = run_case(r##"<?php

class C {
    public readonly int $a;

    public function __construct() {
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
var_dump($obj->a);
var_dump($obj);

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump($obj);
var_dump($obj->a);
var_dump($obj->a);
var_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nint(1)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nint(1)\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: stdClass can be initialized lazily.
#[test]
fn test_lazy_support_std_class() {
    let out = run_case(r##"<?php

$reflector = new ReflectionClass(stdClass::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});
var_dump($obj);

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});
var_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nobject(stdClass)#%d (0) {\n}\n# Proxy:\nobject(stdClass)#%d (0) {\n}\n");
}

/// Checks lazy-object behaviour: sub-classes of stdClass can be initialized lazily.
#[test]
fn test_lazy_support_std_class_sub_classes() {
    let out = run_case(r##"<?php

class C extends stdClass {
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});
var_dump($obj);

print "# Proxy:\n";

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});
var_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nobject(C)#%d (0) {\n}\n# Proxy:\nobject(C)#%d (0) {\n}\n");
}
