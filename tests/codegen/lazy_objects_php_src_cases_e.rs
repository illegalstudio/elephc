//! Purpose:
//! Lazy-object cases migrated from the PHP 8.5.10 test corpus: php-src regression reports, RFC examples and use cases.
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

/// Checks lazy-object behaviour: Wrong expectations in zend_lazy_object_get_properties( (GH-15823).
#[test]
fn test_lazy_gh15823() {
    let out = run_case(r#"<?php

class C {
    public int $a = 1;
}

$reflector = new ReflectionClass(C::class);
$calls = 0;
$obj = $reflector->newLazyGhost(function ($obj) use (&$calls) {
    if ($calls++ === 0) {
        throw new Error("initializer");
    }
    $obj->a = 2;
});

// Builds properties ht without lazy initialization
var_dump($obj);
try {
    // Lazy initialization fails during fetching of properties ht
    json_encode($obj);
} catch (Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

var_dump(json_encode($obj));

?>
"#, &[], false);
    assert_format_bytes(&out, b"lazy ghost object(C)#%d (0) {\n  [\"a\"]=>\n  uninitialized(int)\n}\nError: initializer\nstring(7) \"{\"a\":2}\"\n");
}

/// Checks lazy-object behaviour: Object is released during initialization (GH-15999).
#[test]
#[ignore = "does not compile: the checker rejects reusing a catch variable (Error, then Throwable|null)"]
fn test_lazy_gh15999_001() {
    let out = run_case(r##"<?php

class C {
    public $s;
    public function __destruct() {
        var_dump(__METHOD__);
    }
}

print "# Ghost:\n";

$r = new ReflectionClass(C::class);

$o = $r->newLazyGhost(function ($obj) {
    global $o;
    $o = null;
});
$p = new stdClass;

try {
    $o->s = $p;
} catch (Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

print "# Proxy:\n";

$o = $r->newLazyProxy(function ($obj) {
    global $o;
    $o = null;
    return new C();
});
$p = new stdClass;

try {
    $o->s = $p;
} catch (Error $e) {
    printf("%s: %s\n", $e::class, $e->getMessage());
}

print "# GC cycle:\n";

$o = $r->newLazyGhost(function ($obj) {
    global $o;
    $o->s = $o;
    $o = null;
    gc_collect_cycles();
});
$p = new stdClass;

$o->s = $p;
gc_collect_cycles();

print "# Nested error (ghost):\n";

$r = new ReflectionClass(C::class);

$o = $r->newLazyGhost(function ($obj) {
    global $o;
    $o = null;
    return new stdClass;
});
$p = new stdClass;

try {
    $o->s = $p;
} catch (Error $e) {
    do {
        printf("%s: %s\n", $e::class, $e->getMessage());
    } while ($e = $e->getPrevious());
}

print "# Nested error (proxy):\n";

$r = new ReflectionClass(C::class);

$o = $r->newLazyProxy(function ($obj) {
    global $o;
    $o = null;
    return new stdClass;
});
$p = new stdClass;

try {
    $o->s = $p;
} catch (Error $e) {
    do {
        printf("%s: %s\n", $e::class, $e->getMessage());
    } while ($e = $e->getPrevious());
}

?>
==DONE==
"##, &[], false);
    assert_strict_bytes(&out, b"# Ghost:\nstring(13) \"C::__destruct\"\nError: Lazy object was released during initialization\n# Proxy:\nstring(13) \"C::__destruct\"\nError: Lazy object was released during initialization\n# GC cycle:\nstring(13) \"C::__destruct\"\n# Nested error (ghost):\nError: Lazy object was released during initialization\nTypeError: Lazy object initializer must return NULL or no value\n# Nested error (proxy):\nError: Lazy object was released during initialization\nTypeError: The real instance class stdClass is not compatible with the proxy class C. The proxy must be a instance of the same class as the real instance, or a sub-class with no additional properties, and no overrides of the __destructor or __clone methods.\n==DONE==\n");
}

/// Checks lazy-object behaviour: Assigned value is changed during lazy object initialization (GH-15999).
#[test]
#[ignore = "a value assigned while initialization runs is read back as NULL instead of the stdClass"]
fn test_lazy_gh15999_002() {
    let out = run_case(r##"<?php

class C {
    public $s;
    public function __destruct() {
        var_dump(__METHOD__);
    }
}

print "# Ghost:\n";

$r = new ReflectionClass(C::class);

$o = $r->newLazyGhost(function ($obj) {
    global $p;
    $p = null;
});

$p = new stdClass;
var_dump($o->s = $p);
var_dump($o->s);

print "# Proxy:\n";

$r = new ReflectionClass(C::class);

$o = $r->newLazyProxy(function ($obj) {
    global $p;
    $p = null;
    return new C();
});

$p = new stdClass;
var_dump($o->s = $p);
var_dump($o->s);

?>
==DONE==
"##, &[], false);
    assert_format_bytes(&out, b"# Ghost:\nobject(stdClass)#%d (0) {\n}\nobject(stdClass)#%d (0) {\n}\n# Proxy:\nstring(13) \"C::__destruct\"\nobject(stdClass)#%d (0) {\n}\nobject(stdClass)#%d (0) {\n}\n==DONE==\nstring(13) \"C::__destruct\"\n");
}

/// Checks lazy-object behaviour: Stack-use-after-return with lazy objects and hooks (GH-17941).
#[test]
fn test_lazy_gh17941() {
    let out = run_case(r#"<?php

class SubClass {
    public $prop {get => $this->prop; set($x) => $this->prop = $x;}
}

$rc = new ReflectionClass(SubClass::class);
$obj = $rc->newLazyProxy(function ($object) {
    echo "init\n";
    return new SubClass;
});

function foo(SubClass $x) {
    $x->prop = 1;
    var_dump($x->prop);
}

foo($obj);

?>
"#, &[], false);
    assert_strict_bytes(&out, b"init\nint(1)\n");
}

/// Checks lazy-object behaviour: Skipped lazy init on primed SIMPLE_WRITE (GH-17998).
#[test]
#[ignore = "a write to a skipped lazy property is lost: the later read warns 'Undefined property' and gives NULL"]
fn test_lazy_gh17998() {
    let out = run_case(r#"<?php

class C {
    public $prop {
        set => $value;
    }
}

$nonLazy = new C;

$lazy = (new ReflectionClass(C::class))->newLazyProxy(function () {
    echo "init\n";
    return new C;
});

function foo(C $c) {
    $c->prop = 1;
    var_dump($c->prop);
}

foo($nonLazy);
foo($lazy);

?>
"#, &[], false);
    assert_strict_bytes(&out, b"int(1)\ninit\nint(1)\n");
}

/// Checks lazy-object behaviour: __set() on a lazy proxy runs once when it writes a dynamic property (GH-18038).
#[test]
fn test_lazy_gh18038_001() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class C {
    public $_;
    public function __set($name, $value) {
        var_dump(__METHOD__);
        $this->$name = $value * 2;
    }
}

$rc = new ReflectionClass(C::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new C;
});

$obj->prop = 1;
var_dump($obj->prop);

?>
"#, &[], false);
    assert_strict_bytes(&out, b"string(8) \"C::__set\"\ninit\nint(2)\n");
}

/// Checks lazy-object behaviour: __set() on an initialized proxy and its real instance is not repeated (GH-18038).
#[test]
fn test_lazy_gh18038_002() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class RealInstance {
    public $_;
    public function __set($name, $value) {
        global $obj;
        var_dump(get_class($this)."::".__FUNCTION__);
        $obj->$name = $value * 2;
        unset($this->$name);
        $this->$name = $value * 2;
    }
}

#[AllowDynamicProperties]
class Proxy extends RealInstance {
}

$rc = new ReflectionClass(Proxy::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new RealInstance;
});

$real = $rc->initializeLazyObject($obj);
$real->prop = 1;
var_dump($obj->prop);

?>
"#, &[], false);
    assert_strict_bytes(&out, b"init\nstring(19) \"RealInstance::__set\"\nint(2)\n");
}

/// Checks lazy-object behaviour: __get() on a lazy proxy runs once when it reads the same property (GH-18038).
#[test]
fn test_lazy_gh18038_003() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class C {
    public $_;
    public function __get($name) {
        var_dump(__METHOD__);
        return $this->$name;
    }
}

$rc = new ReflectionClass(C::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new C;
});

var_dump($obj->prop);

?>
"#, &[], false);
    assert_format_bytes(&out, b"string(8) \"C::__get\"\ninit\n\nWarning: Undefined property: C::$prop in %s on line %d\nNULL\n");
}

/// Checks lazy-object behaviour: __get() on an initialized proxy and its real instance is not repeated (GH-18038).
#[test]
fn test_lazy_gh18038_004() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class RealInstance {
    public $_;
    public function __get($name) {
        global $obj;
        var_dump(get_class($this)."::".__FUNCTION__);
        var_dump($obj->$name);
        return $this->$name;
    }
}

#[AllowDynamicProperties]
class Proxy extends RealInstance {
    public function __get($name) {
        var_dump(get_class($this)."::".__FUNCTION__);
        return $this->$name;
    }
}

$rc = new ReflectionClass(Proxy::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new RealInstance;
});

$real = $rc->initializeLazyObject($obj);
var_dump($real->prop);

?>
"#, &[], false);
    assert_format_bytes(&out, b"init\nstring(19) \"RealInstance::__get\"\n\nWarning: Undefined property: RealInstance::$prop in %s on line %d\nNULL\n\nWarning: Undefined property: RealInstance::$prop in %s on line %d\nNULL\n");
}

/// Checks lazy-object behaviour: __isset() on a lazy proxy runs once for a nested offset (GH-18038).
#[test]
fn test_lazy_gh18038_005() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class C {
    public $_;
    public function __isset($name) {
        var_dump(__METHOD__);
        return isset($this->$name['']);
    }
}

$rc = new ReflectionClass(C::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new C;
});

var_dump(isset($obj->prop['']));

?>
"#, &[], false);
    assert_strict_bytes(&out, b"string(10) \"C::__isset\"\ninit\nbool(false)\n");
}

/// Checks lazy-object behaviour: __isset() and __get() on a lazy proxy each run once for a nested offset (GH-18038).
#[test]
fn test_lazy_gh18038_006() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class C {
    public $_;
    public function __isset($name) {
        var_dump(__METHOD__);
        return isset($this->$name['']);
    }
    public function __get($name) {
        var_dump(__METHOD__);
        return $this->$name[''];
    }
}

$rc = new ReflectionClass(C::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new C;
});

var_dump(isset($obj->prop['']));

?>
"#, &[], false);
    assert_format_bytes(&out, b"string(10) \"C::__isset\"\nstring(8) \"C::__get\"\ninit\n\nWarning: Undefined property: C::$prop in %s on line %d\n\nWarning: Trying to access array offset on null in %s on line %d\nbool(false)\n");
}

/// Checks lazy-object behaviour: __isset() on an initialized proxy and its real instance is not repeated for a nested offset (GH-18038).
#[test]
fn test_lazy_gh18038_007() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class RealInstance {
    public $_;
    public function __isset($name) {
        global $obj;
        var_dump(get_class($this)."::".__FUNCTION__);
        var_dump(isset($obj->$name['']));
        return isset($this->$name['']);
    }
}

#[AllowDynamicProperties]
class Proxy extends RealInstance {
    public function __isset($name) {
        var_dump(get_class($this)."::".__FUNCTION__);
        return isset($this->$name['']);
    }
}

$rc = new ReflectionClass(Proxy::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new RealInstance;
});

$real = $rc->initializeLazyObject($obj);
var_dump(isset($real->prop['']));

?>
"#, &[], false);
    assert_strict_bytes(&out, b"init\nstring(21) \"RealInstance::__isset\"\nbool(false)\nbool(false)\n");
}

/// Checks lazy-object behaviour: __isset() on a lazy proxy runs once when it tests the same property (GH-18038).
#[test]
fn test_lazy_gh18038_008() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class C {
    public $_;
    public function __isset($name) {
        var_dump(__METHOD__);
        return isset($this->$name);
    }
}

$rc = new ReflectionClass(C::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new C;
});

var_dump(isset($obj->prop));

?>
"#, &[], false);
    assert_strict_bytes(&out, b"string(10) \"C::__isset\"\ninit\nbool(false)\n");
}

/// Checks lazy-object behaviour: __isset() on an initialized proxy and its real instance is not repeated (GH-18038).
#[test]
fn test_lazy_gh18038_009() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class RealInstance {
    public $_;
    public function __isset($name) {
        global $obj;
        var_dump(get_class($this)."::".__FUNCTION__);
        var_dump(isset($obj->$name));
        return isset($this->$name);
    }
}

#[AllowDynamicProperties]
class Proxy extends RealInstance {
    public function __isset($name) {
        var_dump(get_class($this)."::".__FUNCTION__);
        return isset($this->$name);
    }
}

$rc = new ReflectionClass(Proxy::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new RealInstance;
});

$real = $rc->initializeLazyObject($obj);
var_dump(isset($real->prop));

?>
"#, &[], false);
    assert_strict_bytes(&out, b"init\nstring(21) \"RealInstance::__isset\"\nbool(false)\nbool(false)\n");
}

/// Checks lazy-object behaviour: __unset() on a lazy proxy runs once when it unsets the same property (GH-18038).
#[test]
fn test_lazy_gh18038_010() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class C {
    public $_;
    public function __unset($name) {
        var_dump(__METHOD__);
        unset($this->$name);
    }
}

$rc = new ReflectionClass(C::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new C;
});

unset($obj->prop);
var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"string(10) \"C::__unset\"\ninit\nlazy proxy object(C)#%d (1) {\n  [\"instance\"]=>\n  object(C)#%d (1) {\n    [\"_\"]=>\n    NULL\n  }\n}\n");
}

/// Checks lazy-object behaviour: __unset() on the real instance of an initialized proxy is not repeated (GH-18038).
#[test]
fn test_lazy_gh18038_011() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class RealInstance {
    public $_;
    public function __unset($name) {
        global $obj;
        var_dump(get_class($this)."::".__FUNCTION__);
        unset($this->$name);
    }
}

#[AllowDynamicProperties]
class Proxy extends RealInstance {
    public function __isset($name) {
        var_dump(get_class($this)."::".__FUNCTION__);
        unset($this->$name);
    }
}

$rc = new ReflectionClass(Proxy::class);

$obj = $rc->newLazyProxy(function () {
    echo "init\n";
    return new RealInstance;
});

$real = $rc->initializeLazyObject($obj);
unset($real->prop);
var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"init\nstring(21) \"RealInstance::__unset\"\nlazy proxy object(Proxy)#%d (1) {\n  [\"instance\"]=>\n  object(RealInstance)#%d (1) {\n    [\"_\"]=>\n    NULL\n  }\n}\n");
}

/// Checks lazy-object behaviour: __set() on a lazy ghost runs once when it writes a dynamic property (GH-18038).
#[test]
fn test_lazy_gh18038_012() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class C {
    public $_;
    public function __set($name, $value) {
        var_dump(__METHOD__);
        $this->$name = $value * 2;
    }
}

$rc = new ReflectionClass(C::class);

$obj = $rc->newLazyGhost(function () {
    echo "init\n";
});

$obj->prop = 1;
var_dump($obj->prop);

?>
"#, &[], false);
    assert_strict_bytes(&out, b"string(8) \"C::__set\"\ninit\nint(2)\n");
}

/// Checks lazy-object behaviour: Assertion failure when combining lazy object get_properties exception with foreach loop (GH-20085).
#[test]
#[ignore = "does not compile: foreach over a plain (non-Traversable) object is rejected"]
fn test_lazy_gh20085() {
    let out = run_case(r#"<?php
class C {
    public int $a;
    public function __construct() {
        $this->a = 1;
    }
}
$obj = new C;
$reflector = new ReflectionClass(C::class);
foreach ($obj as &$value) {
    $obj = $reflector->newLazyGhost(function ($obj) {
        throw new Error;
    });
}
echo !obj;
?>
"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught Error in %s:%d\nStack trace:\n#0 %s(%d): {closure:%s:%d}(Object(C))\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Checks lazy-object behaviour: Assertion failure in zend_get_property_guard() when lazy proxy adds magic method - isset (GH-20504).
#[test]
fn test_lazy_gh20504_001() {
    let out = run_case(r#"<?php

class RealInstance {
    public $_;
}
class Proxy extends RealInstance {
    public function __isset($name) {
        return isset($this->$name['']);
    }
}
$rc = new ReflectionClass(Proxy::class);
$obj = $rc->newLazyProxy(function () {
    return new RealInstance;
});
var_dump(isset($obj->name['']));

?>
"#, &[], false);
    assert_strict_bytes(&out, b"bool(false)\n");
}

/// Checks lazy-object behaviour: Assertion failure in zend_get_property_guard() when lazy proxy adds magic method - get (GH-20504).
#[test]
#[ignore = "missing 'Undefined property' warning for a read forwarded through a lazy proxy's __get()"]
fn test_lazy_gh20504_002() {
    let out = run_case(r#"<?php

class RealInstance {
    public $_;
}
class Proxy extends RealInstance {
    public function __get($name) {
        return $this->$name;
    }
}
$rc = new ReflectionClass(Proxy::class);
$obj = $rc->newLazyProxy(function () {
    return new RealInstance;
});
var_dump($obj->name);

?>
"#, &[], false);
    assert_format_bytes(&out, b"Warning: Undefined property: RealInstance::$name in %s on line %d\nNULL\n");
}

/// Checks lazy-object behaviour: Assertion failure in zend_get_property_guard() when lazy proxy adds magic method - set (GH-20504).
#[test]
fn test_lazy_gh20504_003() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class RealInstance {
    public $_;
}
class Proxy extends RealInstance {
    public function __set($name, $value) {
        $this->$name = $value;
    }
}
$rc = new ReflectionClass(Proxy::class);
$obj = $rc->newLazyProxy(function () {
    return new RealInstance;
});
$obj->name = 0;

var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"lazy proxy object(Proxy)#%d (1) {\n  [\"instance\"]=>\n  object(RealInstance)#%d (2) {\n    [\"_\"]=>\n    NULL\n    [\"name\"]=>\n    int(0)\n  }\n}\n");
}

/// Checks lazy-object behaviour: a lazy proxy defining __isset() over a real instance with __get() keeps both guards (GH-20504).
#[test]
fn test_lazy_gh20504_004() {
    let out = run_case(r#"<?php

class RealInstance {
    public $_;
    public function __get($name) {
        printf("%s::%s\n", static::class, __FUNCTION__);
    }
}
class Proxy extends RealInstance {
    public function __isset($name) {
        printf("%s::%s\n", static::class, __FUNCTION__);
        return isset($this->$name['']);
    }
}
$rc = new ReflectionClass(Proxy::class);
$obj = $rc->newLazyProxy(function () {
    return new RealInstance;
});
var_dump(isset($obj->name['']));

?>
"#, &[], false);
    assert_strict_bytes(&out, b"Proxy::__isset\nProxy::__get\nbool(false)\n");
}

/// Checks lazy-object behaviour: Assertion failure in zend_get_property_guard() when lazy proxy adds magic method - unset (GH-20504).
#[test]
fn test_lazy_gh20504_005() {
    let out = run_case(r#"<?php

class RealInstance {
    public $_;
}
class Proxy extends RealInstance {
    public function __unset($name) {
        unset($this->$name);
    }
}
$rc = new ReflectionClass(Proxy::class);
$obj = $rc->newLazyProxy(function () {
    return new RealInstance;
});
unset($obj->name);

var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"lazy proxy object(Proxy)#%d (1) {\n  [\"instance\"]=>\n  object(RealInstance)#%d (1) {\n    [\"_\"]=>\n    NULL\n  }\n}\n");
}

/// Checks lazy-object behaviour: GC during zend_lazy_object_realize( (GH-20657).
#[test]
fn test_lazy_gh20657_001() {
    let out = run_case(r#"<?php

class C {
    public $a;
}

$reflector = new ReflectionClass(C::class);

for ($i = 0; $i < 10000; $i++) {
    $obj = $reflector->newLazyGhost(function ($obj) {});

    // Add to roots
    $obj2 = $obj;
    unset($obj2);

    // Initialize all props to mark object non-lazy. Also create a cycle.
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, $obj);
}

var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"object(C)#%d (1) {\n  [\"a\"]=>\n  *RECURSION*\n}\n");
}

/// Checks lazy-object behaviour: GC during zend_lazy_object_realize() - reset as lazy during realize( (GH-20657).
#[test]
#[ignore = "throws 'Object is already lazy': a destructor run by the GC during realize() sees the object as lazy"]
fn test_lazy_gh20657_002() {
    let out = run_case(r#"<?php

class C {
    public $a;
}

class D {
    public $self;
    public function __construct() {
        $this->self = $this;
    }
    public function __destruct() {
        global $obj, $reflector;
        $reflector->resetAsLazyGhost($obj, function () {});
    }
}

new D();

$reflector = new ReflectionClass(C::class);

for ($i = 0; $i < 10000; $i++) {
    $obj = $reflector->newLazyGhost(function ($obj) {});

    // Add to roots
    $obj2 = $obj;
    unset($obj2);

    // Initialize all props to mark object non-lazy. Also create a cycle.
    $reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, $obj);
}

var_dump($obj);

?>
"#, &[], false);
    assert_format_bytes(&out, b"object(C)#%d (1) {\n  [\"a\"]=>\n  *RECURSION*\n}\n");
}

/// Checks lazy-object behaviour: Assertion in ZEND_RETURN_BY_REF with lazy proxy and return-by-ref __get (GH-20854).
#[test]
fn test_lazy_gh20854() {
    let out = run_case(r#"<?php
class C {
    public $prop;

    function &__get($name) {
        return $this->x;
    }
}

$rc = new ReflectionClass(C::class);
$obj = $rc->newLazyProxy(function () {
    return new C;
});
$obj->x;
echo "Done\n";
?>
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Creation of dynamic property C::$x is deprecated in %s on line %d\nDone\n");
}

/// Checks lazy-object behaviour: Assertion failure in _zendi_try_convert_scalar_to_number with lazy proxy (GH-20873).
#[test]
#[ignore = "does not compile: reference assignment source must be a variable"]
fn test_lazy_gh20873() {
    let out = run_case(r#"<?php
class A {
    public $_;
    public function __get($n) {
        global $obj;
        $obj->x =& $this->_;
        static $a = $a;
        $e =& $this->_ - $a;
    }
}
$rc = new ReflectionClass(A::class);
$obj = $rc->newLazyProxy(fn() => new A);
$rc->initializeLazyObject($obj);
var_dump($obj->p);
?>
"#, &[], true);
    assert_format_bytes(&out, b"Deprecated: Creation of dynamic property A::$x is deprecated in %s on line %d\n\nWarning: Undefined variable $a in %s on line %d\n\nNotice: Indirect modification of overloaded property A::$x has no effect in %s on line %d\n\nFatal error: Uncaught Error: Cannot assign by reference to overloaded object in %s:%d\nStack trace:\n#0 %s(%d): A->__get('p')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Checks lazy-object behaviour: Assertion failure in _get_zval_ptr_tmp with lazy proxy (GH-20875).
#[test]
#[ignore = "does not compile: reference assignment source must be a variable"]
fn test_lazy_gh20875() {
    let out = run_case(r#"<?php
class A {
    public $_;
    public function __get($name) {
        global $obj;
        $obj->f =& $this->b - $x > $y = new StdClass;
        static $a = $a;
        $t = 'x';
        foreach (get_defined_vars() as $key => $e) {}
        if ($v ==!1) $x = $a ?: $t = "ok";
    }
}
$rc = new ReflectionClass(A::class);
$obj = $rc->newLazyProxy(function () { return new A; });
$real = $rc->initializeLazyObject($obj);
var_dump($real->prop);
?>
"#, &[], true);
    assert_format_bytes(&out, b"Deprecated: Creation of dynamic property A::$b is deprecated in %s on line %d\n\nDeprecated: Creation of dynamic property A::$f is deprecated in %s on line %d\n\nWarning: Undefined variable $x in %s on line %d\n\nNotice: Object of class stdClass could not be converted to int in %s on line %d\n\nWarning: Undefined variable $a in %s on line %d\n\nWarning: Undefined variable $v in %s on line %d\n\nNotice: Indirect modification of overloaded property A::$f has no effect in %s on line %d\n\nFatal error: Uncaught Error: Cannot assign by reference to overloaded object in %s:%d\nStack trace:\n#0 %s(%d): A->__get('b')\n#1 %s(%d): A->__get('prop')\n#2 {main}\n  thrown in %s on line %d\n");
}

/// Checks lazy-object behaviour: Lazy proxy should not initialize when __get handles dynamic property access (GH-20875).
#[test]
fn test_lazy_gh20875_proxy_get_no_init() {
    let out = run_case(r#"<?php

class Foo {
    public $_;

    public function &__get($name) {
        echo "__get\n";
        return $name;
    }
}

$proxy = (new ReflectionClass(Foo::class))->newLazyProxy(function () {
    echo "init\n";
    return new Foo();
});
$x = &$proxy->x;

?>
"#, &[], false);
    assert_strict_bytes(&out, b"__get\n");
}

/// Checks lazy-object behaviour: Lazy proxy bailing __clone assertion (GH-20905).
#[test]
#[ignore = "cloning (new ReflectionClass(...))->newLazyProxy(...) inline throws 'uncloneable object of class ReflectionClass'"]
fn test_lazy_gh20905() {
    let out = run_case(r#"<?php

function test() {
    function f() {}
}

class A {
    public $_;
    public function __clone() {
        test();
    }
}

test();
clone (new ReflectionClass(A::class))->newLazyProxy(fn() => new A);

?>
"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Cannot redeclare function f() (previously declared in %s:%d) in %s on line %d\n");
}

/// Checks lazy-object behaviour: __isset on lazy proxy should not double-invoke when real instance guard is set (GH-21478).
#[test]
fn test_lazy_gh21478_isset() {
    let out = run_case(r#"<?php

class Foo {
    public $_;

    public function __isset($name) {
        global $proxy;
        printf("__isset(\$%s) on %s\n", $name, $this::class);
        return isset($proxy->{$name});
    }
}

class Bar extends Foo {}

$rc = new ReflectionClass(Bar::class);
$proxy = $rc->newLazyProxy(function () {
    echo "Init\n";
    return new Foo();
});

$real = $rc->initializeLazyObject($proxy);
isset($real->x);

?>
"#, &[], false);
    assert_strict_bytes(&out, b"Init\n__isset($x) on Foo\n");
}

/// Checks lazy-object behaviour: Proxy's own __get runs when accessed directly (not from real instance (GH-21478).
#[test]
fn test_lazy_gh21478_proxy_get_override() {
    let out = run_case(r#"<?php

class Foo {
    private $_;

    public function __get($name) {
        echo __CLASS__, " ", $name, "\n";
    }
}

class Bar extends Foo {
    public function __get($name) {
        echo __CLASS__, " ", $name, "\n";
    }
}

$rc = new ReflectionClass(Bar::class);
$proxy = $rc->newLazyProxy(function () {
    return new Foo();
});
$rc->initializeLazyObject($proxy);

$proxy->x;

?>
"#, &[], false);
    assert_strict_bytes(&out, b"Bar x\n");
}

/// Checks lazy-object behaviour: No assertion failure when &__get forwards through initialized lazy proxy (GH-21478).
#[test]
#[ignore = "does not compile: &__get() returning $proxy->{$name} is an unsupported by-reference return"]
fn test_lazy_gh21478_proxy_get_ref_forward() {
    let out = run_case(r#"<?php
class Foo {
    public $_;

    public function &__get($name) {
        global $proxy;
        printf("%s(\$%s) on %s\n", __METHOD__, $name, $this::class);
        return $proxy->{$name};
    }
}

class Bar extends Foo {}

$rc = new ReflectionClass(Bar::class);
$proxy = $rc->newLazyProxy(function () {
    echo "Init\n";
    return new Foo();
});

$real = $rc->initializeLazyObject($proxy);
$a = &$real->x;
var_dump($a);
?>
"#, &[], false);
    assert_format_bytes(&out, b"Init\nFoo::__get($x) on Foo\n\nWarning: Undefined property: Foo::$x in %s on line %d\nNULL\n");
}

/// Checks lazy-object behaviour: __set on lazy proxy should not double-invoke when real instance guard is set (GH-21478).
#[test]
fn test_lazy_gh21478_set() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class Foo {
    public $_;

    public function __set($name, $value) {
        global $proxy;
        printf("__set(\$%s) on %s\n", $name, $this::class);
        $proxy->{$name} = $value;
    }
}

#[AllowDynamicProperties]
class Bar extends Foo {}

$rc = new ReflectionClass(Bar::class);
$proxy = $rc->newLazyProxy(function () {
    echo "Init\n";
    return new Foo();
});

$real = $rc->initializeLazyObject($proxy);
$real->x = 1;

?>
"#, &[], false);
    assert_strict_bytes(&out, b"Init\n__set($x) on Foo\n");
}

/// Checks lazy-object behaviour: __unset on lazy proxy should not double-invoke when real instance guard is set (GH-21478).
#[test]
fn test_lazy_gh21478_unset() {
    let out = run_case(r#"<?php

class Foo {
    public $_;

    public function __unset($name) {
        global $proxy;
        printf("__unset(\$%s) on %s\n", $name, $this::class);
        unset($proxy->{$name});
    }
}

class Bar extends Foo {}

$rc = new ReflectionClass(Bar::class);
$proxy = $rc->newLazyProxy(function () {
    echo "Init\n";
    return new Foo();
});

$real = $rc->initializeLazyObject($proxy);
unset($real->x);

?>
"#, &[], false);
    assert_strict_bytes(&out, b"Init\n__unset($x) on Foo\n");
}

/// Checks lazy-object behaviour: Property access on lazy proxy may invoke magic method despite real instance guards (GH-21478).
#[test]
fn test_lazy_gh21478() {
    let out = run_case(r#"<?php

class Foo {
    public $_;

    public function __get($name) {
        global $proxy;
        printf("__get(\$%s) on %s\n", $name, $this::class);
        return $proxy->{$name};
    }
}

class Bar extends Foo {}

$rc = new ReflectionClass(Bar::class);
$proxy = $rc->newLazyProxy(function () {
    echo "Init\n";
    return new Foo();
});

$real = $rc->initializeLazyObject($proxy);
$real->x;

?>
"#, &[], false);
    assert_format_bytes(&out, b"Init\n__get($x) on Foo\n\nWarning: Undefined property: Foo::$x in %s on line %d\n");
}

/// Checks lazy-object behaviour: RFC example: a lazy ghost runs the constructor on first use.
#[test]
fn test_lazy_rfc_example_001() {
    let out = run_case(r#"<?php

class MyClass
{
    public function __construct(private int $foo)
    {
        // Heavy initialization logic here.
    }

    public function getFoo()
    {
        return $this->foo;
    }
}

$initializer = static function (MyClass $ghost): void {
    $ghost->__construct(123);
};

$reflector = new ReflectionClass(MyClass::class);
$object = $reflector->newLazyGhost($initializer);

var_dump($object);
var_dump($object->getFoo());
var_dump($object);

?>
"#, &[], false);
    assert_format_bytes(&out, b"lazy ghost object(MyClass)#%d (0) {\n  [\"foo\":\"MyClass\":private]=>\n  uninitialized(int)\n}\nint(123)\nobject(MyClass)#%d (1) {\n  [\"foo\":\"MyClass\":private]=>\n  int(123)\n}\n");
}

/// Checks lazy-object behaviour: RFC example: a lazy proxy forwards to the instance its factory returns.
#[test]
fn test_lazy_rfc_example_002() {
    let out = run_case(r#"<?php

class MyClass
{
    public function __construct(private int $foo)
    {
        // Heavy initialization logic here.
    }

    public function getFoo()
    {
        return $this->foo;
    }
}

$reflector = new ReflectionClass(MyClass::class);

$initializer = static function (MyClass $proxy): MyClass {
    return new MyClass(123);
};

$object = $reflector->newLazyProxy($initializer);

var_dump($object);
var_dump($object->getFoo());
var_dump($object);

?>
"#, &[], false);
    assert_format_bytes(&out, b"lazy proxy object(MyClass)#%d (0) {\n  [\"foo\":\"MyClass\":private]=>\n  uninitialized(int)\n}\nint(123)\nlazy proxy object(MyClass)#%d (1) {\n  [\"instance\"]=>\n  object(MyClass)#%d (1) {\n    [\"foo\":\"MyClass\":private]=>\n    int(123)\n  }\n}\n");
}

/// Checks lazy-object behaviour: RFC example: a constructor resets $this as a lazy ghost.
#[test]
fn test_lazy_rfc_example_003() {
    let out = run_case(r#"<?php

class MyLazyClass
{
    private int $foo;

    public function __construct()
    {
        $reflector = new ReflectionClass(self::class);
        $reflector->resetAsLazyGhost($this, $this->initialize(...), ReflectionClass::SKIP_DESTRUCTOR);
    }

    public function initialize()
    {
        $this->foo = 123;
    }

    public function getFoo()
    {
        return $this->foo;
    }

    public function __destruct()
    {
        var_dump(__METHOD__);
    }
}

$object = new MyLazyClass();

var_dump($object);
var_dump($object->getFoo());
var_dump($object);

?>
==DONE==
"#, &[], false);
    assert_format_bytes(&out, b"lazy ghost object(MyLazyClass)#%d (0) {\n  [\"foo\":\"MyLazyClass\":private]=>\n  uninitialized(int)\n}\nint(123)\nobject(MyLazyClass)#%d (1) {\n  [\"foo\":\"MyLazyClass\":private]=>\n  int(123)\n}\n==DONE==\nstring(23) \"MyLazyClass::__destruct\"\n");
}

/// Checks lazy-object behaviour: RFC example: one property of a lazy ghost is set without initializing it.
#[test]
fn test_lazy_rfc_example_004() {
    let out = run_case(r#"<?php

class BlogPost
{
    public function __construct(
        public int $id,
        public string $title,
        public string $content,
    ) {
    }
}

function loadFromDB() {
    return [
        'title' => 'Title',
        'content' => 'Content',
    ];
}

$reflector = new ReflectionClass(BlogPost::class);
// Callable that retrieves the title and content from the database.
$initializer = function ($blogPost) {
    var_dump("initialization");
    $data = loadFromDB();
    $blogPost->title = $data['title'];
    $blogPost->content = $data['content'];
};
$post = $reflector->newLazyGhost($initializer);

// Without this line, the following call to ReflectionProperty::setValue() would trigger initialization.
$reflector->getProperty('id')->skipLazyInitialization($post);
$reflector->getProperty('id')->setValue($post, 123);

// Alternatively, one can use this directly:
$reflector->getProperty('id')->setRawValueWithoutLazyInitialization($post, 123);

var_dump($post);
var_dump($post->id);
var_dump($post->title);
var_dump($post->content);
var_dump($post);

?>
==DONE==
"#, &[], false);
    assert_format_bytes(&out, b"lazy ghost object(BlogPost)#%d (1) {\n  [\"id\"]=>\n  int(123)\n  [\"title\"]=>\n  uninitialized(string)\n  [\"content\"]=>\n  uninitialized(string)\n}\nint(123)\nstring(14) \"initialization\"\nstring(5) \"Title\"\nstring(7) \"Content\"\nobject(BlogPost)#%d (3) {\n  [\"id\"]=>\n  int(123)\n  [\"title\"]=>\n  string(5) \"Title\"\n  [\"content\"]=>\n  string(7) \"Content\"\n}\n==DONE==\n");
}

/// Checks lazy-object behaviour: RFC example: one property of a lazy proxy is set without initializing it.
#[test]
fn test_lazy_rfc_example_005() {
    let out = run_case(r#"<?php

class BlogPost
{
    public function __construct(
        public int $id,
        public string $title,
        public string $content,
    ) {
    }
}

function loadFromDB() {
    return [
        'title' => 'Title',
        'content' => 'Content',
    ];
}

$reflector = new ReflectionClass(BlogPost::class);
// Callable that retrieves the title and content from the database.
$initializer = function ($blogPost) {
    var_dump("initialization");
    $data = loadFromDB();
    return new BlogPost($blogPost->id, $data['title'], $data['content']);
};
$post = $reflector->newLazyProxy($initializer);

// Without this line, the following call to ReflectionProperty::setValue() would trigger initialization.
$reflector->getProperty('id')->skipLazyInitialization($post);
$reflector->getProperty('id')->setValue($post, 123);

// Alternatively, one can use this directly:
$reflector->getProperty('id')->setRawValueWithoutLazyInitialization($post, 123);

var_dump($post);
var_dump($post->id);
var_dump($post->title);
var_dump($post->content);
var_dump($post);

?>
==DONE==
"#, &[], false);
    assert_format_bytes(&out, b"lazy proxy object(BlogPost)#%d (1) {\n  [\"id\"]=>\n  int(123)\n  [\"title\"]=>\n  uninitialized(string)\n  [\"content\"]=>\n  uninitialized(string)\n}\nint(123)\nstring(14) \"initialization\"\nstring(5) \"Title\"\nstring(7) \"Content\"\nlazy proxy object(BlogPost)#%d (1) {\n  [\"instance\"]=>\n  object(BlogPost)#%d (3) {\n    [\"id\"]=>\n    int(123)\n    [\"title\"]=>\n    string(5) \"Title\"\n    [\"content\"]=>\n    string(7) \"Content\"\n  }\n}\n==DONE==\n");
}

/// Checks lazy-object behaviour: RFC example: a failing nested initialization leaves both objects unchanged.
#[test]
fn test_lazy_rfc_example_006() {
    let out = run_case(r#"<?php

class MyClass {
    public $propA;
    public $propB;
}

// Creating two lazy objects. The initializer of $object1 causes the initialization
// of $object2, which fails.

$reflector = new ReflectionClass(MyClass::class);

$object2 = $reflector->newLazyGhost(function ($object2) {
    $object2->propB = 'value';
    throw new \Exception('initializer exception');
});
$reflector->getProperty('propA')->setRawValueWithoutLazyInitialization($object2, 'object-2');

$object1 = $reflector->newLazyGhost(function ($object1) use ($object2) {
    $object1->propB = 'updated';
    $object1->propB = $object2->propB;
});
$reflector->getProperty('propA')->setRawValueWithoutLazyInitialization($object1, 'object-1');

// Both objects are uninitalized at this point

var_dump($object1);
var_dump($object2);

try {
    var_dump($object1->propB);
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}

// The state of both objects is unchanged

var_dump($object1);
var_dump($object2);

?>
==DONE==
"#, &[], false);
    assert_format_bytes(&out, b"lazy ghost object(MyClass)#%d (1) {\n  [\"propA\"]=>\n  string(8) \"object-1\"\n}\nlazy ghost object(MyClass)#%d (1) {\n  [\"propA\"]=>\n  string(8) \"object-2\"\n}\ninitializer exception\nlazy ghost object(MyClass)#%d (1) {\n  [\"propA\"]=>\n  string(8) \"object-1\"\n}\nlazy ghost object(MyClass)#%d (1) {\n  [\"propA\"]=>\n  string(8) \"object-2\"\n}\n==DONE==\n");
}

/// Checks lazy-object behaviour: RFC example: initialization keeps the object identity and weak references.
#[test]
fn test_lazy_rfc_example_007() {
    let out = run_case(r#"<?php

class MyClass {
    public $a;
}

$object = new MyClass();
$ref = WeakReference::create($object);
$id = spl_object_id($object);

$reflector = new ReflectionClass(MyClass::class);

$reflector->resetAsLazyGhost($object, function () {});
var_dump($id === spl_object_id($object));
var_dump($ref->get() === $object);

$reflector->initializeLazyObject($object);
var_dump($id === spl_object_id($object));
var_dump($ref->get() === $object);

?>
==DONE==
"#, &[], false);
    assert_strict_bytes(&out, b"bool(true)\nbool(true)\nbool(true)\nbool(true)\n==DONE==\n");
}

/// Checks lazy-object behaviour: RFC example: a skipped property is read and written without initialization.
#[test]
fn test_lazy_rfc_example_008() {
    let out = run_case(r#"<?php

class MyClass {
    public $id;
    public $b;
}

$reflector = new ReflectionClass(MyClass::class);
$object = $reflector->newLazyGhost(function () {
    throw new \Exception('initialization');
});

$reflector->getProperty('id')->skipLazyInitialization($object);

$object->id = 1;
var_dump($object->id);

?>
==DONE==
"#, &[], false);
    assert_strict_bytes(&out, b"int(1)\n==DONE==\n");
}

/// Checks lazy-object behaviour: RFC example: resetting calls the destructor, releasing the uninitialized object does not.
#[test]
fn test_lazy_rfc_example_009() {
    let out = run_case(r#"<?php

class Connection {
    public $prop;
    public function __construct() {
        $this->connect();
    }
    public function __destruct() {
        var_dump(__METHOD__);
        $this->close();
    }
    public function connect() {
    }
    public function close() {
    }
}

$connection = new Connection();

$reflector = new ReflectionClass(Connection::class);

print "Reset non-lazy\n";
// Calls destructor
$reflector->resetAsLazyGhost($connection, function () {
    var_dump("initialization");
});

print "Release non-initialized\n";
$connection = null; // Does not call destructor (object is not initialized)

?>
==DONE==
"#, &[], false);
    assert_strict_bytes(&out, b"Reset non-lazy\nstring(22) \"Connection::__destruct\"\nRelease non-initialized\n==DONE==\n");
}

/// Checks lazy-object behaviour: RFC example: var_dump() shows a raw-set property of an uninitialized ghost.
#[test]
fn test_lazy_rfc_example_010() {
    let out = run_case(r#"<?php

class MyClass {
    public $a;
    public $b;
}

$reflector = new ReflectionClass(MyClass::class);
$obj = $reflector->newLazyGhost(function () {});

$reflector->getProperty('a')->setRawValueWithoutLazyInitialization($obj, 'value');

var_dump($obj);

?>
==DONE==
"#, &[], false);
    assert_format_bytes(&out, b"lazy ghost object(MyClass)#%d (1) {\n  [\"a\"]=>\n  string(5) \"value\"\n}\n==DONE==\n");
}

/// Checks lazy-object behaviour: RFC example: an entity manager returns a lazy ghost with its id already set.
#[test]
fn test_lazy_rfc_example_011() {
    let out = run_case(r#"<?php

// User code

class BlogPost
{
    private int $id;
    private string $name;
    private string $email;

    public function getName()
    {
        return $this->name;
    }

    public function getEmail()
    {
        return $this->email;
    }
}

// ORM code

class EntityManager
{
    public function getReference(string $class, int $id)
    {
        // The ReflectionClass and ReflectionProperty instances are cached in practice
        $reflector = new ReflectionClass($class);

        $entity = $reflector->newLazyGhost(function ($entity) use ($class, $id, $reflector) {
            $data = $this->loadFromDatabase($class, $id);
            $reflector->getProperty('name')->setValue($entity, $data['name']);
            $reflector->getProperty('email')->setValue($entity, $data['email']);
        });

        // id is already known and can be accessed without triggering initialization
        $reflector->getProperty('id')->setRawValueWithoutLazyInitialization($entity, $id);

        return $entity;
    }

    public function loadFromDatabase($id)
    {
        return [
            'name' => 'Example',
            'email' => 'example@example.com',
        ];
    }
}

$em = new EntityManager();
$blogPost = $em->getReference(BlogPost::class, 123);
var_dump($blogPost);
var_dump($blogPost->getName());
var_dump($blogPost);

?>
==DONE==
"#, &[], false);
    assert_format_bytes(&out, b"lazy ghost object(BlogPost)#%d (1) {\n  [\"id\":\"BlogPost\":private]=>\n  int(123)\n  [\"name\":\"BlogPost\":private]=>\n  uninitialized(string)\n  [\"email\":\"BlogPost\":private]=>\n  uninitialized(string)\n}\nstring(7) \"Example\"\nobject(BlogPost)#%d (3) {\n  [\"id\":\"BlogPost\":private]=>\n  int(123)\n  [\"name\":\"BlogPost\":private]=>\n  string(7) \"Example\"\n  [\"email\":\"BlogPost\":private]=>\n  string(19) \"example@example.com\"\n}\n==DONE==\n");
}

/// Checks lazy-object behaviour: RFC example: a container returns a lazy proxy built by a factory.
#[test]
fn test_lazy_rfc_example_012() {
    let out = run_case(r#"<?php

// User code

class ClientFactory
{
    public function __construct(
        private string $hostname,
        private string $credentials,
    ) {}

    public function createClient() {
        return new Client($this->hostname, $this->credentials);
    }
}

class Client
{
    public function __construct(
        private string $hostname,
        private string $credentials,
    ) {}

    public function doSomething()
    {
        printf("doSomething() (hostname: %s)\n", $this->hostname);
    }
}

// Symfony code

class Container
{
    public function getClientFactoryService(): ClientFactory
    {
        return new ClientFactory('127.0.0.1', 'secret');
    }

    public function getClientService(): Client
    {
        $reflector = new ReflectionClass(Client::class);

        $client = $reflector->newLazyProxy(function () {
            $clientFactory = $this->getClientFactoryService();
            return $clientFactory->createClient();
        });

        return $client;
    }
}

$container = new Container();
$service = $container->getClientService();
var_dump($service);
$service->doSomething();
var_dump($service);

?>
==DONE==
"#, &[], false);
    assert_format_bytes(&out, b"lazy proxy object(Client)#%d (0) {\n  [\"hostname\":\"Client\":private]=>\n  uninitialized(string)\n  [\"credentials\":\"Client\":private]=>\n  uninitialized(string)\n}\ndoSomething() (hostname: 127.0.0.1)\nlazy proxy object(Client)#%d (1) {\n  [\"instance\"]=>\n  object(Client)#%d (2) {\n    [\"hostname\":\"Client\":private]=>\n    string(9) \"127.0.0.1\"\n    [\"credentials\":\"Client\":private]=>\n    string(6) \"secret\"\n  }\n}\n==DONE==\n");
}

/// Checks lazy-object behaviour: Lazy service initialization in dependency injection container.
#[test]
fn test_lazy_use_case_001() {
    let out = run_case(r#"<?php

class EntityManager {
    public function __construct() {
        var_dump(__METHOD__);
    }
}

class Application {
    public function __construct(
        private EntityManager $em,
    ) {
        var_dump(__METHOD__);
    }

    public function doSomethingWithEntityManager()
    {
    }
}

class Container {
    public function getEntityManagerService(): EntityManager {
        $reflector = new ReflectionClass(EntityManager::class);
        $obj = $reflector->newLazyGhost(function ($obj) {
            $obj->__construct();
        });
        return $obj;
    }

    public function getApplicationService(): Application {
        return new Application($this->getEntityManagerService());
    }
}

$container = new Container();

printf("Service can be fetched without initializing dependencies\n");
$application = $container->getApplicationService();
"#, &[], false);
    assert_format_bytes(&out, b"Service can be fetched without initializing dependencies\nstring(24) \"Application::__construct\"\n");
}

/// Checks lazy-object behaviour: Lazy service initialization in dependency injection container via factory.
#[test]
fn test_lazy_use_case_001b() {
    let out = run_case(r#"<?php

class EntityManager {
    public function __construct() {
        var_dump(__METHOD__);
    }
}

class Application {
    public function __construct(
        private EntityManager $em,
    ) {
        var_dump(__METHOD__);
    }

    public function doSomethingWithEntityManager()
    {
    }
}

class Container {
    public function getEntityManagerService(): EntityManager {
        $reflector = new ReflectionClass(EntityManager::class);
        $obj = $reflector->newLazyProxy(function ($obj) {
            return new EntityManager();
        });
        return $obj;
    }

    public function getApplicationService(): Application {
        return new Application($this->getEntityManagerService());
    }
}

$container = new Container();

printf("Service can be fetched without initializing dependencies\n");
$application = $container->getApplicationService();
"#, &[], false);
    assert_format_bytes(&out, b"Service can be fetched without initializing dependencies\nstring(24) \"Application::__construct\"\n");
}

/// Checks lazy-object behaviour: Lazy entity loading.
#[test]
fn test_lazy_use_case_002() {
    let out = run_case(r#"<?php

class User {
    private string $transient;

    public function __construct(
        private int $id,
        private string $name,
    ) {
    }

    public function getId(): int {
        return $this->id;
    }

    public function getName(): string {
        return $this->name;
    }
}

class EntityManager {
    public function lazyLoad(string $fqcn, int $id): object {
        $reflector = new ReflectionClass($fqcn);
        $entity = $reflector->newLazyGhost(function ($obj) {
            var_dump('initializer');
            $prop = new ReflectionProperty($obj::class, 'name');
            $prop->setValue($obj, 'John Doe');
        });

        (new ReflectionProperty($fqcn, 'id'))->setRawValueWithoutLazyInitialization($entity, $id);

        return $entity;
    }
}

$em = new EntityManager();
$user = $em->lazyLoad(User::class, 123);

printf("Fetching identifier does not trigger initializer\n");
var_dump($user->getId());

printf("Fetching anything else triggers initializer\n");
var_dump($user->getName());
"#, &[], false);
    assert_format_bytes(&out, b"Fetching identifier does not trigger initializer\nint(123)\nFetching anything else triggers initializer\nstring(11) \"initializer\"\nstring(8) \"John Doe\"\n");
}
