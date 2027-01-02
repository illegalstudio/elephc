//! Purpose:
//! Lazy-object cases migrated from the PHP 8.5.10 test corpus: property access that does or does not initialize a lazy object.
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

/// Checks lazy-object behaviour: property fetch coalesce initializes object.
#[test]
fn test_lazy_fetch_coalesce_initializes() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump($obj->a ?? null);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: property fetch coalesce on non existing property initializes object.
#[test]
fn test_lazy_fetch_coalesce_non_existing_initializes() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump($obj->unknown ?? null);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nNULL\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nNULL\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: property fetch initializes object.
#[test]
fn test_lazy_fetch_declared_prop_initializes() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: property fetch of dynamic property initializes object.
#[test]
fn test_lazy_fetch_dynamic_prop_initializes() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a;
    public function __construct() {
        var_dump(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump(@$obj->dynamic);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nNULL\nobject(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nNULL\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (0) {\n    [\"a\"]=>\n    uninitialized(int)\n  }\n}\n");
}

/// Checks lazy-object behaviour: hooked property fetch does not initialize object if hook does not observe object state.
#[test]
fn test_lazy_fetch_hook_may_not_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a {
        get { return $this->a; }
        set($value) { $this->a = $value; }
    }
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: virtual hooked property fetch may initialize object if hook observes object state.
#[test]
fn test_lazy_fetch_hook_virtual_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public $_a;
    public $a {
        &get { return $this->_a; }
    }
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->_a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $a = &$obj->a;
    var_dump($a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nobject(C)#%d (2) {\n  [\"_a\"]=>\n  &int(1)\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"_a\"]=>\n    &int(1)\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: virtual hooked property fetch does not initialize object if hook does not observe object state.
#[test]
fn test_lazy_fetch_hook_virtual_may_not_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a {
        get { return 1; }
    }
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nint(1)\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nint(1)\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: magic property fetch initializes object if magic method observes object state.
#[test]
fn test_lazy_fetch_magic_prop_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
    }
    public function __get($name) {
        return $this->a;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump($obj->magic);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: magic property fetch does not not initialize object if magic method does not observe object state.
#[test]
fn test_lazy_fetch_magic_prop_may_not_initialize() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
    }
    public function __get($name) {
        return $name;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump($obj->magic);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(5) \"magic\"\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(5) \"magic\"\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: recursive magic property fetch initializes object if magic method observes object state.
#[test]
fn test_lazy_fetch_magic_prop_recursive_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
    }
    public function __get($name) {
        return $this->$name;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump($obj->magic);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\n\nWarning: Undefined property: C::$magic in %s on line %d\nNULL\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\n\nWarning: Undefined property: C::$magic in %s on line %d\nNULL\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: dynamic property op error.
#[test]
fn test_lazy_fetch_op_dynamic_error() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    try {
        var_dump(@$obj->dynamic++);
    } catch(Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    throw new Error("initializer");
    $obj->__construct();
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    throw new Error("initializer");
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nError: initializer\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nError: initializer\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: dynamic property op initializes object.
#[test]
fn test_lazy_fetch_op_dynamic_prop_initializes() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump(@$obj->dynamic++);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nNULL\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"dynamic\"]=>\n  int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nNULL\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"dynamic\"]=>\n    int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: property op error.
#[test]
fn test_lazy_fetch_op_error() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);

    try {
        var_dump($obj->a++);
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }

    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    throw new Error("initializer");
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    throw new Error("initializer");
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nError: initializer\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nError: initializer\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: property op initializes object.
#[test]
fn test_lazy_fetch_op_initializes() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump($obj->a++);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(2)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(3)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(2)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%s (1) {\n    [\"a\"]=>\n    int(3)\n  }\n}\n");
}

/// Checks lazy-object behaviour: property op on skipped property does not initialize object.
#[test]
fn test_lazy_fetch_op_skipped_prop_does_not_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;
    public int $c;
    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass($obj);
    $reflector->getProperty('a')->skipLazyInitialization($obj);
    $reflector->getProperty('b')->skipLazyInitialization($obj);
    $reflector->getProperty('c')->skipLazyInitialization($obj);

    var_dump($obj);
    var_dump($obj->a++);
    var_dump($obj->b++);
    try {
        var_dump($obj->c++);
    } catch (Error $e) {
        printf("%s\n", $e->getMessage());
    }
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
    return new c();
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\nNULL\nint(1)\nTyped property C::$c must not be accessed before initialization\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  uninitialized(int)\n}\n# Proxy:\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\nNULL\nint(1)\nTyped property C::$c must not be accessed before initialization\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: property fetch ref initializes object.
#[test]
fn test_lazy_fetch_ref_initializes() {
    let out = run_case(r##"<?php

class C {
    public int $a = 1;
    public function __construct() {
        var_dump(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $ref = &$obj->a;
    var_dump($ref);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nobject(C)#%d (1) {\n  [\"a\"]=>\n  &int(1)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    &int(1)\n  }\n}\n");
}

/// Checks lazy-object behaviour: fetch ref on skipped property does not initialize object.
#[test]
#[ignore = "does not compile: reference to a property of a lazy object (load_prop_ref_cell) is unsupported"]
fn test_lazy_fetch_ref_skipped_prop_does_not_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;
    public int $c;
    public function __construct() {
        var_dump(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $ref = &$obj->a;
    $ref = &$obj->b;
    try {
        $ref = &$obj->c;
    } catch (Error $e) {
        printf("%s\n", $e->getMessage());
    }
    var_dump($ref);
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n  [\"c\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nCannot access uninitialized non-nullable property C::$c by reference\nint(1)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  &int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n  [\"c\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nCannot access uninitialized non-nullable property C::$c by reference\nint(1)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    NULL\n    [\"b\"]=>\n    &int(1)\n    [\"c\"]=>\n    uninitialized(int)\n  }\n}\n");
}

/// Checks lazy-object behaviour: fetch skipped property does not initialize object.
#[test]
fn test_lazy_fetch_skipped_prop_does_not_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;
    public int $c;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass($obj);
    $reflector->getProperty('a')->skipLazyInitialization($obj);
    $reflector->getProperty('b')->skipLazyInitialization($obj);
    $reflector->getProperty('c')->skipLazyInitialization($obj);

    var_dump($obj);
    var_dump($obj->a);
    var_dump($obj->b);
    try {
        var_dump($obj->c);
    } catch (Error $e) {
        printf("%s\n", $e->getMessage());
    }
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\nNULL\nint(1)\nTyped property C::$c must not be accessed before initialization\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\n# Proxy:\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\nNULL\nint(1)\nTyped property C::$c must not be accessed before initialization\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: hooked property isset initializes object if hook observes object state.
#[test]
#[ignore = "isset() on a hooked property does not run the hook, so the object is not initialized"]
fn test_lazy_isset_hooked_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a {
        get { return $this->a; }
        set($value) { $this->a = $value; }
    }
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump(isset($obj->a));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nbool(true)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: hooked property isset may does not initialize object if hook does not observe object state.
#[test]
#[ignore = "isset() on a hooked property gives false instead of true"]
fn test_lazy_isset_hooked_may_not_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a {
        get { return 1; }
        set($value) { }
    }
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump(isset($obj->a));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nbool(true)\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nbool(true)\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: property isset initializes object.
#[test]
fn test_lazy_isset_initializes() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    var_dump(isset($obj->a));
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nbool(true)\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nbool(true)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: JIT: ASSIGN_OBJ with dynamic prop.
#[test]
fn test_lazy_jit_assign_obj_dynamic() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $b = 1;

    public function __construct() {
        var_dump(__METHOD__);
        $this->b = 3;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $obj->a = 2;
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (2) {\n  [\"b\"]=>\n  int(3)\n  [\"a\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"b\"]=>\n    int(3)\n    [\"a\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: JIT: ASSIGN_OBJ_OP with dynamic prop.
#[test]
#[ignore = "compound assignment through a dynamic property name on a lazy object computes the wrong value"]
fn test_lazy_jit_assign_obj_op_dynamic() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $b = 1;

    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
        $this->b = 3;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $obj->a += 1;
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (2) {\n  [\"b\"]=>\n  int(1)\n  [\"a\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"b\"]=>\n    int(3)\n    [\"a\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: JIT: ASSIGN_OBJ_OP with known prop_info.
#[test]
fn test_lazy_jit_assign_obj_op_prop_info() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;

    public function __construct() {
        var_dump(__METHOD__);
        $this->b = 3;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $obj->a += 1;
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(3)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    int(3)\n  }\n}\n");
}

/// Checks lazy-object behaviour: JIT: ASSIGN_OBJ_OP with unknown prop info.
#[test]
fn test_lazy_jit_assign_obj_op_unknown_prop_info() {
    let out = run_case(r#"<?php

class C {
    // Private prop so that prop_info is not inferred
    private int $a;
    public int $b;
    function __construct() {
        $this->a = 1;
        $this->b = 2;
    }
    function test(object $obj) {
        $obj->a += 1;
    }
}

$reflector = new ReflectionClass(C::class);

for ($i = 0; $i < 2; $i++) {
    $obj = $reflector->newLazyGhost(function ($obj) {
        var_dump("initializer");
        $obj->__construct();
    });
    // Call via reflection to avoid inlining.
    // - test() handlers are executed once, and prime the runtime cache
    // - On subsequent calls, the JIT'ed code is used, and we enter the valid runtime cache path
    $reflector->getMethod('test')->invoke($obj, $obj);
    var_dump($obj);
}

"#, &[], false);
    assert_format_bytes(&out, b"string(11) \"initializer\"\nobject(C)#%d (2) {\n  [\"a\":\"C\":private]=>\n  int(2)\n  [\"b\"]=>\n  int(2)\n}\nstring(11) \"initializer\"\nobject(C)#%d (2) {\n  [\"a\":\"C\":private]=>\n  int(2)\n  [\"b\"]=>\n  int(2)\n}\n");
}

/// Checks lazy-object behaviour: JIT: ASSIGN_OBJ_OP with unknown prop info untyped.
#[test]
fn test_lazy_jit_assign_obj_op_unknown_prop_info_untyped() {
    let out = run_case(r#"<?php

class C {
    // Private prop so that prop_info is not inferred
    private int $a;
    public int $b;
    function __construct() {
        $this->a = 1;
        $this->b = 2;
    }
    function test(object $obj) {
        $obj->a += 1;
    }
}

$reflector = new ReflectionClass(C::class);

for ($i = 0; $i < 2; $i++) {
    $obj = $reflector->newLazyGhost(function ($obj) {
        var_dump("initializer");
        $obj->__construct();
    });
    // Call via reflection to avoid inlining.
    // - test() handlers are executed once, and prime the runtime cache
    // - On subsequent calls, the JIT'ed code is used, and we enter the valid runtime cache path
    $reflector->getMethod('test')->invoke($obj, $obj);
    var_dump($obj);
}

?>
"#, &[], false);
    assert_format_bytes(&out, b"string(11) \"initializer\"\nobject(C)#%d (2) {\n  [\"a\":\"C\":private]=>\n  int(2)\n  [\"b\"]=>\n  int(2)\n}\nstring(11) \"initializer\"\nobject(C)#%d (2) {\n  [\"a\":\"C\":private]=>\n  int(2)\n  [\"b\"]=>\n  int(2)\n}\n");
}

/// Checks lazy-object behaviour: JIT: ASSIGN_OBJ with known prop_info.
#[test]
fn test_lazy_jit_assign_obj_prop_info() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;

    public function __construct() {
        var_dump(__METHOD__);
        $this->b = 3;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $obj->a = 2;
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(2)\n  [\"b\"]=>\n  int(3)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(2)\n    [\"b\"]=>\n    int(3)\n  }\n}\n");
}

/// Checks lazy-object behaviour: JIT: ASSIGN_OBJ with unknown prop info.
#[test]
fn test_lazy_jit_assign_obj_unknown_prop_info() {
    let out = run_case(r#"<?php

class C {
    // Private prop so that prop_info is not inferred
    private int $a;
    public int $b;
    function __construct() {
        $this->b = 2;
    }
    function test(object $obj) {
        $obj->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

for ($i = 0; $i < 2; $i++) {
    $obj = $reflector->newLazyGhost(function ($obj) {
        var_dump("initializer");
        $obj->__construct();
    });
    // Call via reflection to avoid inlining.
    // - test() handlers are executed once, and prime the runtime cache
    // - On subsequent calls, the JIT'ed code is used, and we enter the valid runtime cache path
    $reflector->getMethod('test')->invoke($obj, $obj);
    var_dump($obj);
}

"#, &[], false);
    assert_format_bytes(&out, b"string(11) \"initializer\"\nobject(C)#%d (2) {\n  [\"a\":\"C\":private]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\nstring(11) \"initializer\"\nobject(C)#%d (2) {\n  [\"a\":\"C\":private]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\n");
}

/// Checks lazy-object behaviour: JIT: ASSIGN_OBJ with unknown prop info untyped.
#[test]
fn test_lazy_jit_assign_obj_unknown_prop_info_untyped() {
    let out = run_case(r#"<?php

class C {
    // Private prop so that prop_info is not inferred
    private int $a;
    public int $b;
    function __construct() {
        $this->b = 2;
    }
    function test(object $obj) {
        $obj->a = 1;
    }
}

$reflector = new ReflectionClass(C::class);

for ($i = 0; $i < 2; $i++) {
    $obj = $reflector->newLazyGhost(function ($obj) {
        var_dump("initializer");
        $obj->__construct();
    });
    // Call via reflection to avoid inlining.
    // - test() handlers are executed once, and prime the runtime cache
    // - On subsequent calls, the JIT'ed code is used, and we enter the valid runtime cache path
    $reflector->getMethod('test')->invoke($obj, $obj);
    var_dump($obj);
}

?>
"#, &[], false);
    assert_format_bytes(&out, b"string(11) \"initializer\"\nobject(C)#%d (2) {\n  [\"a\":\"C\":private]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\nstring(11) \"initializer\"\nobject(C)#%d (2) {\n  [\"a\":\"C\":private]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n}\n");
}

/// Checks lazy-object behaviour: oss-fuzz #71382.
#[test]
#[ignore = "foreach over a lazy object does not initialize it, so the initializer's exception is never thrown"]
fn test_lazy_oss_fuzz_71382() {
    let out = run_case(r#"<?php

class C {
    public $a;
    public $b {
        get {
        }
    }
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyGhost(function() {
    throw new \Exception('initializer');
});

try {
    foreach($obj as $a) {
    }
} catch (Exception $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

"#, &[], false);
    assert_strict_bytes(&out, b"Exception: initializer\n");
}

/// Checks lazy-object behaviour: oss-fuzz #71407.
#[test]
fn test_lazy_oss_fuzz_71407() {
    let out = run_case(r#"<?php

class C {
    public $x=x;
}

$reflector = new ReflectionClass(C::class);

try {
    $obj = $reflector->newLazyGhost(function() {});
    clone $obj;
} catch (Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}


?>
"#, &[], false);
    assert_strict_bytes(&out, b"Error: Undefined constant \"x\"\n");
}

/// Checks lazy-object behaviour: oss-fuzz #71446.
#[test]
fn test_lazy_oss_fuzz_71446() {
    let out = run_case(r#"<?php

class C {
    public mixed $a;
    function __sleep() {
        return['a'];
    }
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyProxy(function() {
    $c = new C;
    return $c;
});

serialize($obj);
?>
"#, &[], false);
    assert_format_bytes(&out, b"");
}

/// Checks lazy-object behaviour: a typed property of a proxy is assigned by reference through a variable name.
#[test]
#[ignore = "does not parse: reference assignment to a dynamically named property ($obj->$name =& $ref)"]
fn test_lazy_typed_properties_001() {
    let out = run_case(r#"<?php

class Test {
    public int $prop;
}

$name = new class {
    public function __toString() {
        return 'prop';
    }
};

$reflector = new ReflectionClass(Test::class);
$test = $reflector->newLazyProxy(function () {
    return new Test();
});
$ref = "foobar";
try {
    $test->$name =& $ref;
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
var_dump($test);

?>
"#, &[], false);
    assert_format_bytes(&out, b"Cannot assign string to property Test::$prop of type int\nlazy proxy object(Test)#%d (1) {\n  [\"instance\"]=>\n  object(Test)#%d (0) {\n    [\"prop\"]=>\n    uninitialized(int)\n  }\n}\n");
}

/// Checks lazy-object behaviour: a typed property of a proxy is assigned by reference through a variable name (second form).
#[test]
#[ignore = "does not parse: reference assignment to a dynamically named property ($obj->$name =& $ref)"]
fn test_lazy_typed_properties_002() {
    let out = run_case(r#"<?php

interface I {}
interface J {}

class A implements I {}
class B implements J {}
class C implements I, J {}

class Test {
    public function __construct(
        public I $a,
        public J $b,
    ) {
    }
}

function test($obj, $a, $b) {
    $obj->$b =& $obj->$a;
    try {
        $obj->$a = new B;
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    try {
        $obj->$b = new A;
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    $obj->$a = new C;
    unset($obj->$a);
    $obj->$b = new B;
}

$reflector = new ReflectionClass(Test::class);
$obj = $reflector->newLazyProxy(function () {
    return new Test(new C, new C);
});

test($obj, 'a', 'b');

var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"TypeError: Cannot assign B to property Test::$a of type I\nTypeError: Cannot assign A to property Test::$b of type J\nlazy proxy object(Test)#%d (1) {\n  [\"instance\"]=>\n  object(Test)#%d (1) {\n    [\"a\"]=>\n    uninitialized(I)\n    [\"b\"]=>\n    object(B)#%d (0) {\n    }\n  }\n}\n");
}

/// Checks lazy-object behaviour: compound assignment and increments through a proxy reuse the property cache.
#[test]
fn test_lazy_typed_properties_003() {
    let out = run_case(r#"<?php

class Test {
    public int $prop = 0;
}

function op($obj, $prop) {
    $obj->$prop += 1;
}
function pre($obj, $prop) {
    return ++$obj->$prop;
}
function post($obj, $prop) {
    return $obj->$prop++;
}

$reflector = new ReflectionClass(Test::class);
$obj = $reflector->newLazyProxy(function () {
    return new Test();
});

op($obj, 'prop');
op($obj, 'prop');

pre($obj, 'prop');
pre($obj, 'prop');

post($obj, 'prop');
post($obj, 'prop');

var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"lazy proxy object(Test)#%d (1) {\n  [\"instance\"]=>\n  object(Test)#%d (1) {\n    [\"prop\"]=>\n    int(6)\n  }\n}\n");
}

/// Checks lazy-object behaviour: Foreach by ref over typed properties.
#[test]
#[ignore = "foreach by reference over a lazy proxy's typed properties does not initialize it"]
fn test_lazy_typed_properties_004() {
    let out = run_case(r#"<?php

class C {
    public int $a = 1;
    private int $_b = 1;
    public int $b {
        &get { $value = &$this->_b; return $value; }
    }
}

$reflector = new ReflectionClass(C::class);
$obj = $reflector->newLazyProxy(function () {
    return new C();
});

foreach ($obj as $key => &$value) {
    var_dump($key);
    try {
        $value = 'string';
    } catch (Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    $value = 2;
}

var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"string(1) \"a\"\nTypeError: Cannot assign string to reference held by property C::$a of type int\nstring(1) \"b\"\nTypeError: Cannot assign string to reference held by property C::$_b of type int\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(2)\n    [\"_b\":\"C\":private]=>\n    &int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: unset of defined property does not initialize object.
#[test]
fn test_lazy_unset_defined_no_initialize() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $a = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    (new ReflectionProperty($obj, 'a'))->setRawValueWithoutLazyInitialization($obj, 1);

    var_dump($obj);
    unset($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\nobject(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n# Proxy:\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(1)\n}\nobject(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: cannot unset hooked property.
#[test]
fn test_lazy_unset_hook() {
    let out = run_case(r##"<?php

class C {
    public $a {
        get { return $this->a; }
        set($value) { $this->a = $value; }
    }
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    try {
        unset($obj->a);
    } catch (\Error $e) {
        printf("%s: %s\n", $e::class, $e->getMessage());
    }
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nError: Cannot unset hooked property C::$a\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nError: Cannot unset hooked property C::$a\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: circular unset of magic property may initialize object.
#[test]
fn test_lazy_unset_magic_circular_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->b = 2;
    }

    public function __unset($name) {
        unset($this->a);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    unset($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (1) {\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: unset of magic property initializes object if method observes object state.
#[test]
fn test_lazy_unset_magic_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->b = 2;
    }

    public function __unset($name) {
        var_dump($this->b);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    unset($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(2)\nobject(C)#%d (1) {\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nint(2)\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: unset of magic property may not initialize object if method does not observe object state.
#[test]
fn test_lazy_unset_magic_may_not_initialize() {
    let out = run_case(r##"<?php

class C {
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->b = 2;
    }

    public function __unset($name) {
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    unset($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: unset of undefined skipped property initializes object.
#[test]
fn test_lazy_unset_skipped_no_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;
    public int $c;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->skipLazyInitialization($obj);
    $reflector->getProperty('b')->skipLazyInitialization($obj);
    $reflector->getProperty('c')->skipLazyInitialization($obj);

    var_dump($obj);
    unset($obj->a);
    unset($obj->b);
    unset($obj->c);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\nobject(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n  [\"c\"]=>\n  uninitialized(int)\n}\n# Proxy:\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\nobject(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n  [\"c\"]=>\n  uninitialized(int)\n}\n");
}

/// Checks lazy-object behaviour: unset of undefined dynamic property initializes object.
#[test]
fn test_lazy_unset_undefined_dynamic_initializes() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    unset($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (1) {\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: unset of undefined dynamic property initializes object (2).
#[test]
fn test_lazy_unset_undefined_dynamic_initializes_no_props_ht() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    // no var_dump($obj), so that properties ht is not initialized
    var_dump('before unset');
    unset($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nstring(12) \"before unset\"\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (1) {\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nstring(12) \"before unset\"\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: unset of undefined property initializes object.
#[test]
fn test_lazy_unset_undefined_initializes() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;

    public function __construct(int $a) {
        var_dump(__METHOD__);
        $this->a = $a;
        $this->b = 2;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    unset($obj->a);
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    var_dump("initializer");
    $obj->__construct(1);
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    var_dump("initializer");
    return new C(1);
});

test('Proxy', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (1) {\n  [\"b\"]=>\n  int(2)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"b\"]=>\n    int(2)\n  }\n}\n");
}

/// Checks lazy-object behaviour: property write to dynamic property initializes object.
#[test]
fn test_lazy_write_dynamic_initializes() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class C {
    public $a;
    public int $b = 1;

    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
        $this->b = 2;
    }
}
function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $obj->custom = 3;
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (3) {\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  int(2)\n  [\"custom\"]=>\n  int(3)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (3) {\n    [\"a\"]=>\n    int(1)\n    [\"b\"]=>\n    int(2)\n    [\"custom\"]=>\n    int(3)\n  }\n}\n");
}

/// Checks lazy-object behaviour: property write with initializer exception.
#[test]
fn test_lazy_write_initializer_exception() {
    let out = run_case(r##"<?php

class C {
    public $a;
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    try {
        $obj->a = 1;
    } catch (Exception $e) {
        printf("%s\n", $e->getMessage());
    }
    var_dump($obj);
}

$reflector = new ReflectionClass(C::class);

$obj = $reflector->newLazyGhost(function ($obj) {
    throw new \Exception('init exception');
});

test('Ghost', $obj);

$obj = $reflector->newLazyProxy(function ($obj) {
    throw new \Exception('init exception');
});

test('Ghost', $obj);

"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n}\ninit exception\nlazy ghost object(C)#%d (0) {\n}\n# Ghost:\nlazy proxy object(C)#%d (0) {\n}\ninit exception\nlazy proxy object(C)#%d (0) {\n}\n");
}

/// Checks lazy-object behaviour: property write initializes object.
#[test]
fn test_lazy_write_initializes() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;

    public function __construct() {
        var_dump(__METHOD__);
        $this->b = 3;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $obj->a = 2;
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (2) {\n  [\"a\"]=>\n  int(2)\n  [\"b\"]=>\n  int(3)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n  [\"b\"]=>\n  uninitialized(int)\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (2) {\n    [\"a\"]=>\n    int(2)\n    [\"b\"]=>\n    int(3)\n  }\n}\n");
}

/// Checks lazy-object behaviour: circular property write to magic property initializes object.
#[test]
fn test_lazy_write_magic_circular_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a;

    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }

    public function __set($name, $value) {
        $this->a = $value;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $obj->a = 3;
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(3)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(3)\n  }\n}\n");
}

/// Checks lazy-object behaviour: property write to magic property initializes object if method updates object state.
#[test]
#[ignore = "a write handled by __set() does not initialize the object"]
fn test_lazy_write_magic_may_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a;

    public function __construct() {
        var_dump(__METHOD__);
        $this->a = 1;
    }

    public function __set($name, $value) {
        $this->a = $value;
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    var_dump($obj);
    $obj->magic = 3;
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
    assert_format_bytes(&out, b"# Ghost:\nlazy ghost object(C)#%d (0) {\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nobject(C)#%d (1) {\n  [\"a\"]=>\n  int(3)\n}\n# Proxy:\nlazy proxy object(C)#%d (0) {\n}\nstring(11) \"initializer\"\nstring(14) \"C::__construct\"\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"a\"]=>\n    int(3)\n  }\n}\n");
}

/// Checks lazy-object behaviour: write to skipped property does not initialize object.
#[test]
fn test_lazy_write_skipped_no_initialize() {
    let out = run_case(r##"<?php

class C {
    public $a;
    public int $b = 1;
    public int $c;

    public function __construct() {
        var_dump(__METHOD__);
    }
}

function test(string $name, object $obj) {
    printf("# %s:\n", $name);

    $reflector = new ReflectionClass(C::class);
    $reflector->getProperty('a')->skipLazyInitialization($obj);
    $reflector->getProperty('b')->skipLazyInitialization($obj);
    $reflector->getProperty('c')->skipLazyInitialization($obj);

    var_dump($obj);
    $obj->a = 2;
    $obj->b = 2;
    $obj->c = 2;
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
    assert_format_bytes(&out, b"# Ghost:\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\nobject(C)#%d (3) {\n  [\"a\"]=>\n  int(2)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  int(2)\n}\n# Proxy:\nobject(C)#%d (2) {\n  [\"a\"]=>\n  NULL\n  [\"b\"]=>\n  int(1)\n  [\"c\"]=>\n  uninitialized(int)\n}\nobject(C)#%d (3) {\n  [\"a\"]=>\n  int(2)\n  [\"b\"]=>\n  int(2)\n  [\"c\"]=>\n  int(2)\n}\n");
}
