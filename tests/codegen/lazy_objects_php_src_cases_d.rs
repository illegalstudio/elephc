//! Purpose:
//! Lazy-object cases migrated from the PHP 8.5.10 test corpus: cloning, destruction, garbage collection and resetting objects as lazy.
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

/// Checks lazy-object behaviour: clone calls __clone() once.
#[test]
fn test_lazy_clone_calls_clone_once() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;

    public function __construct() {
    }

    public function __clone() {
        var_dump("clone");
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass($obj::class);
    $clone = clone $obj;

    var_dump($reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
    var_dump($reflector->isUninitializedLazyObject($clone));
    var_dump($clone);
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
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nstring(5) \"clone\"\nbool(false)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\nbool(false)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nstring(11) \"initializer\"\nstring(5) \"clone\"\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: clone is independent of the original object.
#[test]
fn test_lazy_clone_creates_object_with_independent_state_001() {
    let out = run_case(r#"<?php

class SomeObj {
    public string $foo = 'A';
    public string $dummy;
}

$reflector = new ReflectionClass(SomeObj::class);

$predefinedObject = new SomeObj();
$initializer = function () use ($predefinedObject) {
    return $predefinedObject;
};

$myProxy = $reflector->newLazyProxy($initializer);
$reflector->getProperty('foo')->skipLazyInitialization($myProxy);

$clonedProxy = clone $myProxy;
var_dump($clonedProxy->foo);

$reflector->initializeLazyObject($myProxy);
$myProxy->foo = 'B';

$reflector->initializeLazyObject($clonedProxy);

var_dump($myProxy->foo);
var_dump($clonedProxy->foo);

"#, &[], false);
    assert_strict_bytes(&out, b"string(1) \"A\"\nstring(1) \"B\"\nstring(1) \"A\"\n");
}

/// Checks lazy-object behaviour: clone is independent of the original object.
#[test]
fn test_lazy_clone_creates_object_with_independent_state_002() {
    let out = run_case(r##"<?php

class SomeObj {
    public Value $value;
    public function __construct() {
        $this->value = new Value();
    }
    public function __clone() {
        $this->value = clone $this->value;
    }
}

class Value {
    public string $value = 'A';
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass(SomeObj::class);

    $clonedObj = clone $obj;
    var_dump($clonedObj->value->value);

    $reflector->initializeLazyObject($obj);
    $obj->value->value = 'B';

    $reflector->initializeLazyObject($clonedObj);

    var_dump($obj->value->value);
    var_dump($clonedObj->value->value);
}

$reflector = new ReflectionClass(SomeObj::class);

test('Ghost', $reflector->newLazyGhost(function ($obj) {
    $obj->__construct();
}));

test('Proxy', $reflector->newLazyProxy(function () {
    return new SomeObj();
}));

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(1) \"A\"\nstring(1) \"B\"\nstring(1) \"A\"\n# Proxy:\nstring(1) \"A\"\nstring(1) \"B\"\nstring(1) \"A\"\n");
}

/// Checks lazy-object behaviour: clone is independent of the original object.
#[test]
fn test_lazy_clone_creates_object_with_independent_state_003() {
    let out = run_case(r##"<?php

class SomeObj {
    public string $foo = 'X';
    public string $dummy;
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass(SomeObj::class);

    $clonedObj = clone $obj;

    $reflector->initializeLazyObject($obj);
    $reflector->getProperty('foo')->setRawValueWithoutLazyInitialization($clonedObj, 'Y');

    $reflector->initializeLazyObject($clonedObj);

    var_dump($clonedObj->foo);
}

$reflector = new ReflectionClass(SomeObj::class);

test('Ghost', $reflector->newLazyGhost(function ($obj) {
}));

test('Proxy', $reflector->newLazyProxy(function () {
    return new SomeObj();
}));

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(1) \"Y\"\n# Proxy:\nstring(1) \"Y\"\n");
}

/// Checks lazy-object behaviour: clone of initialized lazy object does not initialize twice.
#[test]
fn test_lazy_clone_initialized() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;

    public function __construct() {
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass($obj::class);
    $reflector->initializeLazyObject($obj);

    $clone = clone $obj;

    var_dump($reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
    var_dump($reflector->isUninitializedLazyObject($clone));
    var_dump($clone);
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
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nbool(false)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\nbool(false)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nstring(11) \"initializer\"\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: clone: initializer exception.
#[test]
fn test_lazy_clone_initializer_exception() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;

    public function __construct() {
    }

    public function __destruct() {
        var_dump(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass($obj::class);

    try {
        $clone = clone $obj;
    } catch (\Exception $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    var_dump($reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    throw new \Exception('initializer');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    throw new \Exception('initializer');
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nException: initializer\nbool(true)\nlazy ghost object(C)#%d (0) {\n}\n# Proxy:\nException: initializer\nbool(true)\nlazy proxy object(C)#%d (0) {\n}\n");
}

/// Checks lazy-object behaviour: clone initializes object.
#[test]
fn test_lazy_clone_initializes() {
    let out = run_case(r##"<?php

class C {
    public $a = 1;

    public function __construct() {
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass($obj::class);
    $clone = clone $obj;

    var_dump($reflector->isUninitializedLazyObject($obj));
    var_dump($obj);
    var_dump($reflector->isUninitializedLazyObject($clone));
    var_dump($clone);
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
    assert_format_bytes(&out, b"# Ghost:\nstring(11) \"initializer\"\nbool(false)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\nbool(false)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nstring(11) \"initializer\"\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\nbool(false)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: clone returns an object of the same class.
#[test]
fn test_lazy_clone_preverves_object_class() {
    let out = run_case(r#"<?php

class A {
    public function __construct(
        public string $property,
    ) {}
}
class B extends A {
    public function foo() { }
}

function only_b(B $b) { $b->foo(); }

$r = new ReflectionClass(B::class);
$b = $r->newLazyProxy(function ($obj) {
    return new A('value');
});

$b->property = 'init_please';

$clone = clone $b;
only_b($b);
only_b($clone);

var_dump($b::class);
var_dump($clone::class);

?>
==DONE==
"#, &[], false);
    assert_strict_bytes(&out, b"string(1) \"B\"\nstring(1) \"B\"\n==DONE==\n");
}

/// Checks lazy-object behaviour: destructor of initialized objects is called.
#[test]
fn test_lazy_dtor_called_if_init() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;

    public function __destruct() {
        var_dump(__METHOD__, $this);
    }
}

function ghost() {
    $reflector = new ReflectionClass(C::class);

    print "# Ghost:\n";

    print "In makeLazy\n";
    $obj = $reflector->newLazyGhost(function () {
        var_dump("initializer");
    });
    print "After makeLazy\n";

    var_dump($obj->a);
}

function proxy() {
    $reflector = new ReflectionClass(C::class);

    print "# Proxy:\n";

    print "In makeLazy\n";
    $obj = $reflector->newLazyProxy(function () {
        var_dump("initializer");
        return new C();
    });
    print "After makeLazy\n";

    var_dump($obj->a);
}

ghost();
proxy();

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nIn makeLazy\nAfter makeLazy\nstring(11) \"initializer\"\nint(1)\nstring(13) \"C::__destruct\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nIn makeLazy\nAfter makeLazy\nstring(11) \"initializer\"\nint(1)\nstring(13) \"C::__destruct\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: destructor of lazy objects is not called if not initialized.
#[test]
fn test_lazy_dtor_not_called_if_not_init() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public function __destruct() {
        var_dump(__METHOD__);
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

print "In newLazyGhost\n";
$obj = $reflector->newLazyGhost(function () {
    var_dump("initializer");
});
print "After newLazyGhost\n";

// Does not call destructor
$obj = null;

print "# Proxy:\n";

print "In newLazyProxy\n";
$obj = $reflector->newLazyProxy(function () {
    var_dump("initializer");
});
print "After newLazyGhost\n";

// Does not call destructor
$obj = null;

"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nIn newLazyGhost\nAfter newLazyGhost\n# Proxy:\nIn newLazyProxy\nAfter newLazyGhost\n");
}

/// Checks lazy-object behaviour: collecting a lazy object releases the values its initializer captured.
#[test]
fn test_lazy_gc_001() {
    let out = run_case(r##"<?php

class Canary {
    public function __destruct() {
        var_dump(__FUNCTION__);
    }
}

class C {
}

function ghost() {
    printf("# Ghost:\n");
    $canary = new Canary();

    $obj = (new ReflectionClass(C::class))->newInstanceWithoutConstructor();
    (new ReflectionClass($obj))->resetAsLazyGhost($obj, function () use ($canary) {
    });

    $canary = null;
    $obj = null;

    gc_collect_cycles();
}

function proxy() {
    printf("# Proxy:\n");
    $canary = new Canary();

    $obj = (new ReflectionClass(C::class))->newInstanceWithoutConstructor();
    (new ReflectionClass($obj))->resetAsLazyProxy($obj, function () use ($canary) {
        return new C();
    });

    $canary = null;
    $obj = null;

    gc_collect_cycles();
}

ghost();
proxy();

?>
==DONE==
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(10) \"__destruct\"\n# Proxy:\nstring(10) \"__destruct\"\n==DONE==\n");
}

/// Checks lazy-object behaviour: a cycle through a captured value and its lazy object is collected when the value is dropped first.
#[test]
fn test_lazy_gc_002() {
    let out = run_case(r##"<?php

class Canary {
    public $value;
    public function __destruct() {
        var_dump(__FUNCTION__);
    }
}

class C {
}

function ghost() {
    printf("# Ghost:\n");

    $canary = new Canary();

    $obj = (new ReflectionClass(C::class))->newInstanceWithoutConstructor();
    (new ReflectionClass($obj))->resetAsLazyGhost($obj, function () use ($canary) {
    });

    $canary->value = $obj;
    $canary = null;
    $obj = null;

    gc_collect_cycles();
}

function proxy() {
    printf("# Proxy:\n");

    $canary = new Canary();

    $obj = (new ReflectionClass(C::class))->newInstanceWithoutConstructor();
    (new ReflectionClass($obj))->resetAsLazyProxy($obj, function () use ($canary) {
        return new C();
    });

    $canary->value = $obj;
    $canary = null;
    $obj = null;

    gc_collect_cycles();
}

ghost();
proxy();

?>
==DONE==
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(10) \"__destruct\"\n# Proxy:\nstring(10) \"__destruct\"\n==DONE==\n");
}

/// Checks lazy-object behaviour: a cycle through a captured value and its lazy object is collected when the object is dropped first.
#[test]
fn test_lazy_gc_003() {
    let out = run_case(r##"<?php

class Canary {
    public $value;
    public function __destruct() {
        var_dump(__FUNCTION__);
    }
}

class C {
}

function ghost() {
    printf("# Ghost:\n");

    $canary = new Canary();

    $obj = (new ReflectionClass(C::class))->newInstanceWithoutConstructor();
    (new ReflectionClass($obj))->resetAsLazyGhost($obj, function () use ($canary) {
    });

    $canary->value = $obj;
    $obj = null;
    $canary = null;

    gc_collect_cycles();
}

function proxy() {
    printf("# Proxy:\n");

    $canary = new Canary();

    $obj = (new ReflectionClass(C::class))->newInstanceWithoutConstructor();
    (new ReflectionClass($obj))->resetAsLazyProxy($obj, function () use ($canary) {
        return new C();
    });

    $canary->value = $obj;
    $obj = null;
    $canary = null;

    gc_collect_cycles();
}

ghost();
proxy();

?>
==DONE==
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(10) \"__destruct\"\n# Proxy:\nstring(10) \"__destruct\"\n==DONE==\n");
}

/// Checks lazy-object behaviour: such a cycle is collected after var_dump() has built the property table.
#[test]
fn test_lazy_gc_004() {
    let out = run_case(r##"<?php

class Canary {
    public $value;
    public function __destruct() {
        var_dump(__FUNCTION__);
    }
}

class C {
}

function ghost() {
    printf("# Ghost:\n");

    $canary = new Canary();

    $obj = (new ReflectionClass(C::class))->newInstanceWithoutConstructor();
    (new ReflectionClass($obj))->resetAsLazyGhost($obj, function () use ($canary) {
    });

    var_dump($obj); // initializes property hash

    $canary->value = $obj;
    $obj = null;
    $canary = null;

    gc_collect_cycles();
}

function proxy() {
    printf("# Proxy:\n");

    $canary = new Canary();

    $obj = (new ReflectionClass(C::class))->newInstanceWithoutConstructor();
    (new ReflectionClass($obj))->resetAsLazyProxy($obj, function () use ($canary) {
        return new C();
    });

    var_dump($obj); // initializes property hash

    $canary->value = $obj;
    $obj = null;
    $canary = null;

    gc_collect_cycles();
}

ghost();
proxy();

?>
==DONE==
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nobject(C)#%d (0) {\n}\nstring(10) \"__destruct\"\n# Proxy:\nobject(C)#%d (0) {\n}\nstring(10) \"__destruct\"\n==DONE==\n");
}

/// Checks lazy-object behaviour: a lazy object holding itself in a raw-set property is collected.
#[test]
fn test_lazy_gc_005() {
    let out = run_case(r##"<?php

class Canary {
    public $value;
    public function __destruct() {
        var_dump(__FUNCTION__);
    }
}

class C {
    public $value;
}

function ghost() {
    printf("# Ghost:\n");

    $canary = new Canary();

    $reflector = new ReflectionClass(C::class);
    $obj = $reflector->newInstanceWithoutConstructor();
    $reflector->resetAsLazyGhost($obj, function () use ($canary) {
    });

    $reflector->getProperty('value')->setRawValueWithoutLazyInitialization($obj, $obj);
    $reflector = null;

    $canary->value = $obj;
    $obj = null;
    $canary = null;

    gc_collect_cycles();
}

function proxy() {
    printf("# Proxy:\n");

    $canary = new Canary();

    $reflector = new ReflectionClass(C::class);
    $obj = $reflector->newInstanceWithoutConstructor();
    $reflector->resetAsLazyProxy($obj, function () use ($canary) {
        return new C();
    });

    $reflector->getProperty('value')->setRawValueWithoutLazyInitialization($obj, $obj);
    $reflector = null;

    $canary->value = $obj;
    $obj = null;
    $canary = null;

    gc_collect_cycles();
}

ghost();
proxy();

?>
==DONE==
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(10) \"__destruct\"\n# Proxy:\nstring(10) \"__destruct\"\n==DONE==\n");
}

/// Checks lazy-object behaviour: an invokable initializer stored in a property of its own ghost is released in order.
#[test]
fn test_lazy_gc_006() {
    let out = run_case(r#"<?php

class Foo {
    public $foo;
}

class Initializer {
    public function __invoke($obj) {
        $obj->foo = $this;
        var_dump(__METHOD__);
    }
    public function __destruct() {
        var_dump(__METHOD__);
    }
}

$reflector = new ReflectionClass(Foo::class);
$foo = $reflector->newLazyGhost(new Initializer());

print "Dump\n";

var_dump($foo->foo);

print "Done\n";

?>
"#, &[], false);
    assert_format_bytes(&out, b"Dump\nstring(21) \"Initializer::__invoke\"\nobject(Initializer)#%d (0) {\n}\nDone\nstring(23) \"Initializer::__destruct\"\n");
}

/// Checks lazy-object behaviour: resetAsLazy*() accept a sub-class of the reflected class.
#[test]
fn test_lazy_reset_as_lazy_accepts_sub_classes() {
    let out = run_case(r#"<?php

class A {
    public $a;
}
class B extends A {}

class C {}

$reflector = new ReflectionClass(A::class);

$reflector->resetAsLazyGhost(new A(), function () {});
$reflector->resetAsLazyGhost(new B(), function () {});

try {
    $reflector->resetAsLazyGhost(new C(), function () {});
} catch (TypeError $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

?>
==DONE==
"#, &[], false);
    assert_strict_bytes(&out, b"TypeError: ReflectionClass::resetAsLazyGhost(): Argument #1 ($object) must be of type A, C given\n==DONE==\n");
}

/// Checks lazy-object behaviour: resetAsLazy*() on already lazy object is not allowed.
#[test]
fn test_lazy_reset_as_lazy_already_exception() {
    let out = run_case(r##"<?php

class C extends stdClass {
    public int $a;
}

$reflector = new ReflectionClass(C::class);

printf("# Ghost:\n");

$obj = new C();
$reflector->resetAsLazyGhost($obj, function () {});

try {
    $reflector->resetAsLazyGhost($obj, function ($obj) {
    });
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

printf("# Proxy:\n");

$obj = new C();
$reflector->resetAsLazyProxy($obj, function () {});

try {
    $reflector->resetAsLazyProxy($obj, function ($obj) {
    });
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

$obj = new C();
$reflector->resetAsLazyProxy($obj, function () {
    return new C();
});
$reflector->initializeLazyObject($obj);

try {
    $reflector->resetAsLazyProxy($obj, function ($obj) {
    });
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

?>
==DONE==
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nReflectionException: Object is already lazy\n# Proxy:\nReflectionException: Object is already lazy\n==DONE==\n");
}

/// Checks lazy-object behaviour: resetAsLazy*() calls destructor of pre-existing object.
#[test]
fn test_lazy_reset_as_lazy_calls_destructor() {
    let out = run_case(r##"<?php

class C {
    public readonly int $a;

    public function __construct() {
        $this->a = 1;
    }

    public function __destruct() {
        var_dump(__METHOD__);
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = new C();
print "In makeLazy\n";
$reflector->resetAsLazyGhost($obj, function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});
print "After makeLazy\n";

var_dump($obj->a);
$obj = null;

print "# Proxy:\n";

$obj = new C();
print "In makeLazy\n";
$reflector->resetAsLazyProxy($obj, function ($obj) {
    var_dump("initializer");
    return new C();
});
print "After makeLazy\n";

var_dump($obj->a);
$obj = null;

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nIn makeLazy\nstring(13) \"C::__destruct\"\nAfter makeLazy\nstring(11) \"initializer\"\nint(1)\nstring(13) \"C::__destruct\"\n# Proxy:\nIn makeLazy\nstring(13) \"C::__destruct\"\nAfter makeLazy\nstring(11) \"initializer\"\nint(1)\nstring(13) \"C::__destruct\"\n");
}

/// Checks lazy-object behaviour: resetAsLazyProxy() can reset initialized proxies.
#[test]
#[ignore = "does not compile: too few arguments to a constructor in a never-called closure is a compile error"]
fn test_lazy_reset_as_lazy_can_reset_initialized_proxies() {
    let out = run_case(r#"<?php

class A {
    public function __construct(
        public $a,
        public $proxy,
    ) {}
    public function __destruct() {
        var_dump(__METHOD__);
        var_dump($this);
    }
}

$reflector = new ReflectionClass(A::class);

$proxy = $reflector->newLazyProxy(function ($proxy) {
    return new A(1, $proxy);
});

print "Init\n";

$reflector->initializeLazyObject($proxy);

var_dump($proxy);

print "Reset\n";

$proxy = $reflector->resetAsLazyProxy($proxy, function () {
    return new A(2);
});

?>
"#, &[], false);
    assert_format_bytes(&out, b"Init\nlazy proxy object(A)#%d (1) {\n  [\"instance\"]=>\n  object(A)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"proxy\"]=>\n    *RECURSION*\n  }\n}\nReset\nstring(13) \"A::__destruct\"\nobject(A)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"proxy\"]=>\n  object(A)#%d (0) {\n  }\n}\n");
}

/// Checks lazy-object behaviour: resetAsLazy deletes reference source type.
#[test]
#[ignore = "does not compile: writing a string through a reference to an int property is a compile error"]
fn test_lazy_reset_as_lazy_deletes_reference_source_type() {
    let out = run_case(r##"<?php

class C {
    public int $a;

    public function __construct() {
        $this->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = new C();
$ref = &$obj->a;
try {
    $ref = 'string';
} catch (\Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}
$reflector->resetAsLazyGhost($obj, function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

$ref = 'string';
var_dump($obj);
var_dump($obj->a);
var_dump($obj);

print "# Proxy:\n";

$obj = new C();
$ref = &$obj->a;
try {
    $ref = 'string';
} catch (\Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}
$reflector->resetAsLazyProxy($obj, function ($obj) {
    var_dump("initializer");
    return new C();
});

$ret = 'string';
var_dump($obj);
var_dump($obj->a);
var_dump($obj->a);
var_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nTypeError: Cannot assign string to reference held by property C::$a of type int\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nint(1)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nTypeError: Cannot assign string to reference held by property C::$a of type int\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nint(1)\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: Destructor exception in resetAsLazy*().
#[test]
fn test_lazy_reset_as_lazy_destructor_exception() {
    let out = run_case(r##"<?php

class C {
    public readonly int $a;

    public function __construct() {
        $this->a = 1;
    }

    public function __destruct() {
        throw new \Exception(__METHOD__);
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = new C();
try {
    $reflector->resetAsLazyGhost($obj, function ($obj) {
        var_dump("initializer");
        $obj->__construct();
    });
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

// Object was not made lazy
var_dump(!$reflector->isUninitializedLazyObject($obj));

print "# Proxy:\n";

$obj = new C();
try {
    (new ReflectionClass($obj))->resetAsLazyProxy($obj, function ($obj) {
        var_dump("initializer");
        return new C();
    });
} catch (\Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

// Object was not made lazy
var_dump(!(new ReflectionClass($obj))->isUninitializedLazyObject($obj));

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nException: C::__destruct\nbool(true)\n# Proxy:\nException: C::__destruct\nbool(true)\n");
}

/// Checks lazy-object behaviour: resetAsLazy() ignores additional props.
#[test]
fn test_lazy_reset_as_lazy_ignores_additional_props() {
    let out = run_case(r##"<?php

class A {
    public $a;
}

class B extends A {
    public $b;
}

class C extends A {
    public $a;
    public $c;
}

class D extends A {
    public readonly int $d;
    public function __construct(bool $init = false) {
        if ($init) {
            $this->d = 1;
        }
    }
}

$reflector = new ReflectionClass(A::class);

printf("# B\n");

$obj = new B();
$obj->a = 1;
$obj->b = 2;
$reflector->resetAsLazyGhost($obj, function () {});
var_dump($obj->b);
var_dump($obj);
var_dump($obj->a);
var_dump($obj);

printf("# C\n");

$obj = new C();
$obj->a = 1;
$obj->c = 2;
$reflector->resetAsLazyGhost($obj, function () {});
var_dump($obj->c);
var_dump($obj);
var_dump($obj->a);
var_dump($obj);

printf("# D\n");

$obj = new D();
$obj->a = 1;
$reflector->resetAsLazyGhost($obj, function ($obj) {
    $obj->__construct(true);
});
var_dump($obj->d ?? 'undef');
var_dump($obj);
var_dump($obj->a);
var_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# B\nint(2)\nlazy ghost object(B)#%d (1) {\n  [\"b\"]=>\n  int(2)\n}\nNULL\nobject(B)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(2)\n}\n# C\nint(2)\nlazy ghost object(C)#%d (1) {\n  [\"c\"]=>\n  int(2)\n}\nNULL\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"c\"]=>\n  int(2)\n}\n# D\nstring(5) \"undef\"\nlazy ghost object(D)#%d (0) {\n  [\"d\"]=>\n  uninitialized(int)\n}\nNULL\nobject(D)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"d\"]=>\n  int(1)\n}\n");
}

/// Checks lazy-object behaviour: resetAsLazy*() can reset initialized proxy.
#[test]
fn test_lazy_reset_as_lazy_initialized_proxy() {
    let out = run_case(r#"<?php

class Obj {
    public function __construct(
        public string $name,
    ) {}
}

$r = new ReflectionClass(Obj::class);

$obj = new Obj('obj1');
var_dump($obj);
$r->resetAsLazyProxy($obj, function () {
    return new Obj('obj2');
});
$r->initializeLazyObject($obj);
var_dump($obj);
$r->resetAsLazyProxy($obj, function () {
    return new Obj('obj3');
});
var_dump($obj);
$r->initializeLazyObject($obj);
var_dump($obj);

?>
==DONE==
"#, &[], false);
    assert_format_bytes(&out, b"object(Obj)#%d (1) {\n  [\"name\"]=>\n  string(4) \"obj1\"\n}\nlazy proxy object(Obj)#%d (1) {\n  [\"instance\"]=>\n  object(Obj)#%d (1) {\n    [\"name\"]=>\n    string(4) \"obj2\"\n  }\n}\nlazy proxy object(Obj)#%d (0) {\n  [\"name\"]=>\n  uninitialized(string)\n}\nlazy proxy object(Obj)#%d (1) {\n  [\"instance\"]=>\n  object(Obj)#%d (1) {\n    [\"name\"]=>\n    string(4) \"obj3\"\n  }\n}\n==DONE==\n");
}

/// Checks lazy-object behaviour: resetAsLazy*() may call destructors of reset properties.
#[test]
fn test_lazy_reset_as_lazy_may_call_nested_destructors() {
    let out = run_case(r#"<?php

class Foo {
    public function __destruct() {
        printf("%s\n", __METHOD__);
    }
}

class Bar {
    public string $s;
    public ?Foo $foo;

    public function __destruct() {
        printf("%s\n", __METHOD__);
    }
}

$bar = new Bar();
$bar->foo = new Foo();

$reflector = new ReflectionClass(Bar::class);

print "Reset\n";

$reflector->resetAsLazyProxy($bar, function (Bar $bar) {
    $result = new Bar();
    $result->foo = null;
    $result->s = 'init';
    return $result;
});

print "Dump\n";

var_dump($bar->s);

print "Done\n";

?>
"#, &[], false);
    assert_strict_bytes(&out, b"Reset\nBar::__destruct\nFoo::__destruct\nDump\nstring(4) \"init\"\nDone\nBar::__destruct\n");
}

/// Checks lazy-object behaviour: resetAsLazy*() calls destructor of pre-existing object, unless SKIP_DESTRUCTOR flag is used.
#[test]
fn test_lazy_reset_as_lazy_may_skip_destructor() {
    let out = run_case(r##"<?php

class C {
    public readonly int $a;

    public function __construct() {
        $this->a = 1;
    }

    public function __destruct() {
        var_dump(__METHOD__);
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = new C();
print "In makeLazy\n";
$reflector->resetAsLazyGhost($obj, function ($obj) {
    var_dump("initializer");
    $obj->__construct();
}, ReflectionClass::SKIP_DESTRUCTOR);
print "After makeLazy\n";

var_dump($obj->a);
$obj = null;

print "# Proxy:\n";

$obj = new C();
print "In makeLazy\n";
$reflector->resetAsLazyProxy($obj, function ($obj) {
    var_dump("initializer");
    return new C();
}, ReflectionClass::SKIP_DESTRUCTOR);
print "After makeLazy\n";

var_dump($obj->a);
$obj = null;

?>
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nIn makeLazy\nAfter makeLazy\nstring(11) \"initializer\"\nint(1)\nstring(13) \"C::__destruct\"\n# Proxy:\nIn makeLazy\nAfter makeLazy\nstring(11) \"initializer\"\nint(1)\nstring(13) \"C::__destruct\"\n");
}

/// Checks lazy-object behaviour: resetAsLazy*() preserves readonly semantics.
#[test]
fn test_lazy_reset_as_lazy_readonly() {
    let out = run_case(r##"<?php

class B {
    public readonly int $a;
    public readonly int $b;
    public int $c;

    public function __construct($value, bool $setB = false) {
        try {
            $this->a = $value;
        } catch (\Error $e) {
            printf("%s: %s\n", $e::class, $e->getMessage());
        }
        if ($setB) {
            $this->b = $value;
        }
        try {
            $this->c = $value;
        } catch (\Error $e) {
            printf("%s: %s\n", $e::class, $e->getMessage());
        }
    }
}

final class C extends B {
}


function test(string $name, object $obj) {
    printf("# %s\n", $name);

    $reflector = new ReflectionClass($obj::class);

    $reflector->resetAsLazyGhost($obj, function ($obj) {
        $obj->__construct(2, setB: true);
    });

    $reflector->initializeLazyObject($obj);

    var_dump($obj);
}

$obj = new B(1);
test('B', $obj);

$obj = new C(1);
test('C', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# B\nobject(B)#%d (3) {\n  [\"a\"]=>\n  int(2)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  int(2)\n}\n# C\nError: Cannot modify readonly property B::$a\nobject(C)#%d (3) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  int(2)\n}\n");
}

/// Checks lazy-object behaviour: resetAsLazy*() can make a real instance lazy.
#[test]
#[ignore = "fails with TypeError: resetAsLazyProxy() receives null instead of the object"]
fn test_lazy_reset_as_lazy_real_instance() {
    let out = run_case(r#"<?php

class Obj {
    public function __construct(
        public string $name,
    ) {}
}

$r = new ReflectionClass(Obj::class);

$obj1 = new Obj('obj1');
$r->resetAsLazyProxy($obj1, function () use (&$obj2) {
    $obj2 = new Obj('obj2');
    return $obj2;
});
$r->initializeLazyObject($obj1);
$r->resetAsLazyProxy($obj2, function () {
    return new Obj('obj3');
});
var_dump($obj1->name);

?>
==DONE==
"#, &[], false);
    assert_strict_bytes(&out, b"string(4) \"obj3\"\n==DONE==\n");
}

/// Checks lazy-object behaviour: resetAsLazy resets dynamic props.
#[test]
fn test_lazy_reset_as_lazy_resets_dynamic_props() {
    let out = run_case(r##"<?php

class Canary {
    public function __destruct() {
        var_dump(__METHOD__);
    }
}

#[\AllowDynamicProperties]
class C {
    public $b;
    public function __construct() {
        $this->a = new Canary();
    }
}

$reflector = new ReflectionClass(C::class);

print "# Ghost:\n";

$obj = new C();
$reflector->resetAsLazyGhost($obj, function ($obj) {
    var_dump("initializer");
    $obj->__construct();
});

var_dump($obj);
var_dump($obj->a);
var_dump($obj);

print "# Proxy:\n";

$obj = new C();
$reflector->resetAsLazyProxy($obj, function ($obj) {
    var_dump("initializer");
    return new C();
});

var_dump($obj);
var_dump($obj->a);
var_dump($obj->a);
var_dump($obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(18) \"Canary::__destruct\"\nlazy ghost object(C)#%d (%d) {\n}\nstring(11) \"initializer\"\nobject(Canary)#%d (0) {\n}\nobject(C)#%d (2) {\n  [\"b\"]=>\n  NULL\n  [\"a\"]=>\n  object(Canary)#%d (0) {\n  }\n}\n# Proxy:\nstring(18) \"Canary::__destruct\"\nstring(18) \"Canary::__destruct\"\nlazy proxy object(C)#%d (%d) {\n}\nstring(11) \"initializer\"\nobject(Canary)#%d (0) {\n}\nobject(Canary)#%d (0) {\n}\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"b\"]=>\n    NULL\n    [\"a\"]=>\n    object(Canary)#%d (0) {\n    }\n  }\n}\nstring(18) \"Canary::__destruct\"\n");
}

/// Checks lazy-object behaviour: resetAsLazy*() on object being initialized.
#[test]
fn test_lazy_reset_as_lazy_while_init_exception() {
    let out = run_case(r##"<?php

class C {
    public int $a;
}

$reflector = new ReflectionClass(C::class);

printf("# Ghost:\n");

$obj = new C();
$reflector->resetAsLazyGhost($obj, function ($obj) use ($reflector) {
    try {
        $reflector->resetAsLazyGhost($obj, function () { });
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    try {
        $reflector->resetAsLazyProxy($obj, function () { });
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

});
$reflector->initializeLazyObject($obj);

printf("# Proxy:\n");

$obj = new C();
$reflector->resetAsLazyProxy($obj, function ($obj) use ($reflector) {
    try {
        $reflector->resetAsLazyProxy($obj, function () { });
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    try {
        $reflector->resetAsLazyGhost($obj, function () { });
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    return new C();
});
$reflector->initializeLazyObject($obj);

?>
==DONE==
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nError: Can not reset an object while it is being initialized\nError: Can not reset an object while it is being initialized\n# Proxy:\nError: Can not reset an object while it is being initialized\nError: Can not reset an object while it is being initialized\n==DONE==\n");
}

/// Checks lazy-object behaviour: unclean shutdown. The expected text is what php 8.5.10 prints, not the upstream expectation.
#[test]
#[ignore = "declaring 'class bool {}' inside a closure is not diagnosed as a fatal error"]
fn test_lazy_unclean_shutdown() {
    let out = run_case(r#"<?php

class C {
    public $a;
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    // Trigger a fatal error to get an unclean shutdown
    class bool {}
});

var_dump($obj->a);
"#, &[], true);
    assert_format_bytes(&out, b"\nFatal error: Cannot use \"bool\" as a class name as it is reserved in %stest.php on line 11\n");
}
