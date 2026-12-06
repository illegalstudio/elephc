//! Purpose:
//! Rust tests migrated from the PHP 8.5.10 `ext/reflection` case corpus.
//!
//! Called from:
//! - `cargo test` through `tests/codegen/reflection_php_src.rs`.
//!
//! Key details:
//! - Each test carries its PHP source and assertion inline; the test process stores
//!   and parses no `.phpt` file.
//! - Cases php-src only runs with its test-only `zend_test` extension, or that need
//!   `dl()`, are preserved as ignored tests with the original reason.

#![allow(non_snake_case)]

#[allow(unused_imports)]
use super::{assert_bytes, assert_format_bytes, run_case};

/// Replays php-src `ext/reflection/tests/001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_001() {
    let out = run_case(r#"<?php

class ReflectionClassEx extends ReflectionClass
{
    public $bla;

    function getMethodNames()
    {
        $res = array();
        foreach($this->getMethods() as $m)
        {
            $res[] = $m->class . '::' . $m->name;
        }
        return $res;
    }
}

$r = new ReflectionClassEx('ReflectionClassEx');

$exp = array (
  'UMLClass::__clone',
  'UMLClass::__construct',
  'UMLClass::__toString',
  'UMLClass::getName',
  'UMLClass::isInternal',
  'UMLClass::isUserDefined',
  'UMLClass::isInstantiable',
  'UMLClass::getFileName',
  'UMLClass::getStartLine',
  'UMLClass::getEndLine',
  'UMLClass::getDocComment',
  'UMLClass::getConstructor',
  'UMLClass::getMethod',
  'UMLClass::getMethods',
  'UMLClass::getProperty',
  'UMLClass::getProperties',
  'UMLClass::getConstants',
  'UMLClass::getConstant',
  'UMLClass::getInterfaces',
  'UMLClass::isInterface',
  'UMLClass::isAbstract',
  'UMLClass::isFinal',
  'UMLClass::getModifiers',
  'UMLClass::isInstance',
  'UMLClass::newInstance',
  'UMLClass::getParentClass',
  'UMLClass::isSubclassOf',
  'UMLClass::getStaticProperties',
  'UMLClass::getDefaultProperties',
  'UMLClass::isIterateable',
  'UMLClass::implementsInterface',
  'UMLClass::getExtension',
  'UMLClass::getExtensionName');

$miss = array();

$res = $r->getMethodNames();

foreach($exp as $m)
{
    if (!in_array($m, $exp))
    {
        $miss[] = $m;
    }
}

var_dump($miss);

$props = array_keys(get_class_vars('ReflectionClassEx'));
sort($props);
var_dump($props);
var_dump($r->name);
"#, &[], false);
    assert_bytes(&out, b"array(0) {\n}\narray(2) {\n  [0]=>\n  string(3) \"bla\"\n  [1]=>\n  string(4) \"name\"\n}\nstring(17) \"ReflectionClassEx\"\n");
}

/// Replays php-src `ext/reflection/tests/002.phpt`.
#[test]
fn test_php_src_reflection_002() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class ReflectionMethodEx extends ReflectionMethod
{
    public $foo = "xyz";

    function __construct($c,$m)
    {
        echo __METHOD__ . "\n";
        parent::__construct($c,$m);
    }
}

$r = new ReflectionMethodEx('ReflectionMethodEx','getName');

var_dump($r->class);
var_dump($r->name);
var_dump($r->foo);
@var_dump($r->bar);

try
{
    $r->class = 'bullshit';
}
catch(ReflectionException $e)
{
    echo $e->getMessage() . "\n";
}
try
{
$r->name = 'bullshit';
}
catch(ReflectionException $e)
{
    echo $e->getMessage() . "\n";
}

$r->foo = 'bar';
$r->bar = 'baz';

var_dump($r->class);
var_dump($r->name);
var_dump($r->foo);
var_dump($r->bar);

"#, &[], false);
    assert_bytes(&out, b"ReflectionMethodEx::__construct\nstring(26) \"ReflectionFunctionAbstract\"\nstring(7) \"getName\"\nstring(3) \"xyz\"\nNULL\nCannot set read-only property ReflectionMethodEx::$class\nCannot set read-only property ReflectionMethodEx::$name\nstring(26) \"ReflectionFunctionAbstract\"\nstring(7) \"getName\"\nstring(3) \"bar\"\nstring(3) \"baz\"\n");
}

/// Replays php-src `ext/reflection/tests/003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_003() {
    let out = run_case(r#"<?php

class Foo
{
    function Test()
    {
        echo __METHOD__ . "\n";
    }
}

class Bar extends Foo
{
    function Test()
    {
        echo __METHOD__ . "\n";
    }
}

$o = new Bar;
$r = new ReflectionMethod('Foo','Test');

$r->invoke($o);

"#, &[], false);
    assert_bytes(&out, b"Foo::Test\n");
}

/// Replays php-src `ext/reflection/tests/004.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_004() {
    let out = run_case(r#"<?php

class a {
    function __construct(){
    }
}
class b {
}

$b = new b();

$a=new ReflectionClass("a");
$m=$a->getMethod("__construct");

try {
        $m->invoke(null);
} catch (ReflectionException $E) {
        echo $E->getMessage()."\n";
}


try {
        $m->invoke($b);
} catch (ReflectionException $E) {
        echo $E->getMessage()."\n";
}

$b = new a();
try {
        $m->invoke($b);
} catch (ReflectionException $E) {
        echo $E->getMessage()."\n";
}

"#, &[], false);
    assert_bytes(&out, b"Trying to invoke non static method a::__construct() without an object\nGiven object is not an instance of the class this method was declared in\n");
}

/// Replays php-src `ext/reflection/tests/005.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_005() {
    let out = run_case(r#"<?php

function strip_doc_comment($c)
{
    if (!strlen($c) || $c === false) return $c;
    return trim(substr($c, 3, -2));
}

/** Comment for class A */
class A
{
    /** Method A::bla()
     */
    function bla()
    {
    }

    function foo() {
        /**
        * This is a valid comment inside a method
        */
    }

    function bar() {
        // I don't have a doc comment....
    }

    /**
     * Comment for A::baz()
     */
    function baz() {
    }
}

$r = new ReflectionClass('A');
var_dump(strip_doc_comment($r->getDocComment()));

foreach($r->getMethods() as $m)
{
    var_dump(strip_doc_comment($m->getDocComment()));
}

"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_bytes(&out, b"string(19) \"Comment for class A\"\nstring(15) \"Method A::bla()\"\nbool(false)\nbool(false)\nstring(22) \"* Comment for A::baz()\"\n");
}

/// Replays php-src `ext/reflection/tests/006.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_006() {
    let out = run_case(r#"<?php

/* ReflectionClass cannot touch protected or private static properties */

/* ReflectionClass cannot create or delete static properties */

Class Test
{
    static public    $pub = 'pub';
    static protected $pro = 'pro';
    static private   $pri = 'pri';

    static function testing()
    {
        $ref = new ReflectionClass('Test');

        foreach(array('pub', 'pro', 'pri') as $name)
        {
            try
            {
                var_dump($ref->getStaticPropertyValue($name));
                var_dump($ref->getStaticPropertyValue($name));
                $ref->setStaticPropertyValue($name, 'updated');
                var_dump($ref->getStaticPropertyValue($name));
            }
            catch(Exception $e)
            {
                echo "EXCEPTION\n";
            }
        }
    }
}

Class TestDerived extends Test
{
//	static public    $pub = 'pub';
//	static protected $pro = 'pro';
    static private   $pri = 'pri';

    static function testing()
    {
        $ref = new ReflectionClass('Test');

        foreach(array('pub', 'pro', 'pri') as $name)
        {
            try
            {
                var_dump($ref->getStaticPropertyValue($name));
                var_dump($ref->getStaticPropertyValue($name));
                $ref->setStaticPropertyValue($name, 'updated');
                var_dump($ref->getStaticPropertyValue($name));
            }
            catch(Exception $e)
            {
                echo "EXCEPTION\n";
            }
        }
    }
}

$ref = new ReflectionClass('Test');

foreach(array('pub', 'pro', 'pri') as $name)
{
    try
    {
        var_dump($ref->getStaticPropertyValue($name));
        var_dump($ref->getStaticPropertyValue($name));
        $ref->setStaticPropertyValue($name, 'updated');
        var_dump($ref->getStaticPropertyValue($name));
    }
    catch(Exception $e)
    {
        echo "EXCEPTION\n";
    }
}

Test::testing();
TestDerived::testing();

"#, &[], false);
    assert_bytes(&out, b"string(3) \"pub\"\nstring(3) \"pub\"\nstring(7) \"updated\"\nstring(3) \"pro\"\nstring(3) \"pro\"\nstring(7) \"updated\"\nstring(3) \"pri\"\nstring(3) \"pri\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\nstring(7) \"updated\"\n");
}

/// Replays php-src `ext/reflection/tests/007.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_007() {
    let out = run_case(r#"<?php

function test($class)
{
    echo "====>$class\n";
    try
    {
        $ref = new ReflectionClass($class);
    }
    catch (ReflectionException $e)
    {
        var_dump($e->getMessage());
        return; // only here
    }

    echo "====>newInstance()\n";
    try
    {
        var_dump($ref->newInstance());
    }
    catch (ReflectionException $e)
    {
        var_dump($e->getMessage());
    }
    catch (Throwable $e)
    {
        echo "Exception: " . $e->getMessage() . "\n";
    }

    echo "====>newInstance(25)\n";
    try
    {
        var_dump($ref->newInstance(25));
    }
    catch (ReflectionException $e)
    {
        var_dump($e->getMessage());
    }

    echo "====>newInstance(25, 42)\n";
    try
    {
        var_dump($ref->newInstance(25, 42));
    }
    catch (ReflectionException $e)
    {
        var_dump($e->getMessage());
    }

    echo "\n";
}

spl_autoload_register(function ($class) {
    echo __FUNCTION__ . "($class)\n";
});

test('Class_does_not_exist');

Class NoCtor
{
}

test('NoCtor');

Class WithCtor
{
    function __construct()
    {
        echo __METHOD__ . "()\n";
        var_dump(func_get_args());
    }
}

test('WithCtor');

Class WithCtorWithArgs
{
    function __construct($arg)
    {
        echo __METHOD__ . "($arg)\n";
        var_dump(func_get_args());
    }
}

test('WithCtorWithArgs');

"#, &[], false);
    assert_format_bytes(&out, b"====>Class_does_not_exist\n{closure:%s:%d}(Class_does_not_exist)\nstring(43) \"Class \"Class_does_not_exist\" does not exist\"\n====>NoCtor\n====>newInstance()\nobject(NoCtor)#%d (0) {\n}\n====>newInstance(25)\nstring(86) \"Class NoCtor does not have a constructor, so you cannot pass any constructor arguments\"\n====>newInstance(25, 42)\nstring(86) \"Class NoCtor does not have a constructor, so you cannot pass any constructor arguments\"\n\n====>WithCtor\n====>newInstance()\nWithCtor::__construct()\narray(0) {\n}\nobject(WithCtor)#%d (0) {\n}\n====>newInstance(25)\nWithCtor::__construct()\narray(1) {\n  [0]=>\n  int(25)\n}\nobject(WithCtor)#%d (0) {\n}\n====>newInstance(25, 42)\nWithCtor::__construct()\narray(2) {\n  [0]=>\n  int(25)\n  [1]=>\n  int(42)\n}\nobject(WithCtor)#%d (0) {\n}\n\n====>WithCtorWithArgs\n====>newInstance()\nException: Too few arguments to function WithCtorWithArgs::__construct(), 0 passed and exactly 1 expected\n====>newInstance(25)\nWithCtorWithArgs::__construct(25)\narray(1) {\n  [0]=>\n  int(25)\n}\nobject(WithCtorWithArgs)#%d (0) {\n}\n====>newInstance(25, 42)\nWithCtorWithArgs::__construct(25)\narray(2) {\n  [0]=>\n  int(25)\n  [1]=>\n  int(42)\n}\nobject(WithCtorWithArgs)#%d (0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/008.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_008() {
    let out = run_case(r#"<?php

$a = array("", 1, "::", "a::", "::b", "a::b");

foreach ($a as $val) {
    try {
        new ReflectionMethod($val);
    } catch (Exception $e) {
        var_dump($e->getMessage());
    }

    try {
        ReflectionMethod::createFromMethodName($val);
    } catch (Exception $e) {
        var_dump($e->getMessage());
    }
}

$a = array("", 1, "");
$b = array("", "", 1);

foreach ($a as $key=>$val) {
    try {
        new ReflectionMethod($val, $b[$key]);
    } catch (Exception $e) {
        var_dump($e->getMessage());
    }
}

echo "Done\n";
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nstring(90) \"ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be a valid method name\"\nstring(91) \"ReflectionMethod::createFromMethodName(): Argument #1 ($method) must be a valid method name\"\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nstring(90) \"ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be a valid method name\"\nstring(91) \"ReflectionMethod::createFromMethodName(): Argument #1 ($method) must be a valid method name\"\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nstring(23) \"Class \"\" does not exist\"\nstring(23) \"Class \"\" does not exist\"\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nstring(24) \"Class \"a\" does not exist\"\nstring(24) \"Class \"a\" does not exist\"\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nstring(23) \"Class \"\" does not exist\"\nstring(23) \"Class \"\" does not exist\"\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nstring(24) \"Class \"a\" does not exist\"\nstring(24) \"Class \"a\" does not exist\"\nstring(23) \"Class \"\" does not exist\"\nstring(24) \"Class \"1\" does not exist\"\nstring(23) \"Class \"\" does not exist\"\nDone\n");
}

/// Replays php-src `ext/reflection/tests/009.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_009() {
    let out = run_case(r#"<?php

/**
hoho
*/
function test ($a, $b = 1, $c = "") {
    static $var = 1;
}

$func = new ReflectionFunction("test");

echo $func;
echo "--getName--\n";
var_dump($func->getName());
echo "--isInternal--\n";
var_dump($func->isInternal());
echo "--isUserDefined--\n";
var_dump($func->isUserDefined());
echo "--getFilename--\n";
var_dump($func->getFilename());
echo "--getStartline--\n";
var_dump($func->getStartline());
echo "--getEndline--\n";
var_dump($func->getEndline());
echo "--getDocComment--\n";
var_dump($func->getDocComment());
echo "--getStaticVariables--\n";
var_dump($func->getStaticVariables());
echo "--invoke--\n";
var_dump($func->invoke(array(1,2,3)));
echo "--invokeArgs--\n";
var_dump($func->invokeArgs(array(1,2,3)));
echo "--returnsReference--\n";
var_dump($func->returnsReference());
echo "--getParameters--\n";
var_dump($func->getParameters());
echo "--getNumberOfParameters--\n";
var_dump($func->getNumberOfParameters());
echo "--getNumberOfRequiredParameters--\n";
var_dump($func->getNumberOfRequiredParameters());

echo "Done\n";

"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_format_bytes(&out, b"/**\nhoho\n*/\nFunction [ <user> function test ] {\n  @@ %s009.php 6 - 8\n\n  - Parameters [3] {\n    Parameter #0 [ <required> $a ]\n    Parameter #1 [ <optional> $b = 1 ]\n    Parameter #2 [ <optional> $c = '' ]\n  }\n}\n--getName--\nstring(4) \"test\"\n--isInternal--\nbool(false)\n--isUserDefined--\nbool(true)\n--getFilename--\nstring(%d) \"%s009.php\"\n--getStartline--\nint(6)\n--getEndline--\nint(8)\n--getDocComment--\nstring(%d) \"/**\nhoho\n*/\"\n--getStaticVariables--\narray(1) {\n  [\"var\"]=>\n  int(1)\n}\n--invoke--\nNULL\n--invokeArgs--\nNULL\n--returnsReference--\nbool(false)\n--getParameters--\narray(3) {\n  [0]=>\n  object(ReflectionParameter)#2 (1) {\n    [\"name\"]=>\n    string(1) \"a\"\n  }\n  [1]=>\n  object(ReflectionParameter)#3 (1) {\n    [\"name\"]=>\n    string(1) \"b\"\n  }\n  [2]=>\n  object(ReflectionParameter)#4 (1) {\n    [\"name\"]=>\n    string(1) \"c\"\n  }\n}\n--getNumberOfParameters--\nint(3)\n--getNumberOfRequiredParameters--\nint(1)\nDone\n");
}

/// Replays php-src `ext/reflection/tests/010.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_010() {
    let out = run_case(r#"<?php
class Foo {
    function func() {
    }
}
class Bar extends Foo {
    function func() {
    }
}
$m = ReflectionMethod::createFromMethodName("Bar::func");
echo $m;
"#, &[], false);
    assert_format_bytes(&out, b"Method [ <user, overwrites Foo, prototype Foo> public method func ] {\n  @@ %s010.php 7 - 8\n}\n");
}

/// Replays php-src `ext/reflection/tests/011.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_011() {
    let out = run_case(r#"<?php
$ext = new ReflectionExtension("reflection");
$classes = $ext->getClasses();
echo $classes["ReflectionException"]->getName();
"#, &[], false);
    assert_bytes(&out, b"ReflectionException\n");
}

/// Replays php-src `ext/reflection/tests/012.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_012() {
    let out = run_case(r#"<?php
class Foo {
    public $test = "ok";
}
$class = new ReflectionClass("Foo");
$props = $class->getDefaultProperties();
echo $props["test"];
"#, &[], false);
    assert_bytes(&out, b"ok\n");
}

/// Replays php-src `ext/reflection/tests/013.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_013() {
    let out = run_case(r#"<?php
$ext = new ReflectionExtension("standard");
$funcs = $ext->getFunctions();
echo $funcs["sleep"]->getName();
"#, &[], false);
    assert_bytes(&out, b"sleep\n");
}

/// Replays php-src `ext/reflection/tests/014.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_014() {
    let out = run_case(r#"<?php
$ext = new ReflectionExtension("standard");
$consts = $ext->getConstants();
var_dump($consts["CONNECTION_NORMAL"]);
"#, &[], false);
    assert_bytes(&out, b"int(0)\n");
}

/// Replays php-src `ext/reflection/tests/015.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_015() {
    let out = run_case(r#"<?php
$ext = new ReflectionExtension("standard");
$inis = $ext->getINIEntries();
var_dump($inis["user_agent"]);
"#, &[(r#"user_agent"#, r#"php"#)], false);
    assert_bytes(&out, b"string(3) \"php\"\n");
}

/// Replays php-src `ext/reflection/tests/016.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_016() {
    let out = run_case(r#"<?php
$ext = new ReflectionExtension("dom");
$deps = $ext->getDependencies();
var_dump($deps);
"#, &[], false);
    assert_bytes(&out, b"array(3) {\n  [\"libxml\"]=>\n  string(8) \"Required\"\n  [\"lexbor\"]=>\n  string(8) \"Required\"\n  [\"domxml\"]=>\n  string(9) \"Conflicts\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/017.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_017() {
    let out = run_case(r#"<?php
class Foo {
    const test = "ok";
}
$class = new ReflectionClass("Foo");
echo $class;
"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class Foo ] {\n  @@ %s017.php 2-4\n\n  - Constants [1] {\n    Constant [ public string test ] { ok }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/018.phpt`.
#[test]
fn test_php_src_reflection_018() {
    let out = run_case(r#"<?php
var_dump(Reflection::getModifierNames(ReflectionMethod::IS_FINAL | ReflectionMethod::IS_PROTECTED));
"#, &[], false);
    assert_bytes(&out, b"array(2) {\n  [0]=>\n  string(5) \"final\"\n  [1]=>\n  string(9) \"protected\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/019.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_019() {
    let out = run_case(r#"<?php
$f = new ReflectionFunction("sleep");
var_dump($f->getExtensionName());
"#, &[], false);
    assert_bytes(&out, b"string(8) \"standard\"\n");
}

/// Replays php-src `ext/reflection/tests/020.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_020() {
    let out = run_case(r#"<?php
class Foo {
    public    $p1;
    protected $p2;
    private   $p3;

    function __isset($name) {
        var_dump($name);
        return false;
    }
}
$obj = new ReflectionObject(new Foo());
var_dump($obj->hasProperty("p1"));
var_dump($obj->hasProperty("p2"));
var_dump($obj->hasProperty("p3"));
var_dump($obj->hasProperty("p4"));
"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(true)\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/021.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_021() {
    let out = run_case(r#"<?php
class Foo {
    const c1 = 1;
}
$class = new ReflectionClass("Foo");
var_dump($class->hasConstant("c1"));
var_dump($class->hasConstant("c2"));
"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/022.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_022() {
    let out = run_case(r#"<?php
class Foo {
    const c1 = 1;
}
$class = new ReflectionClass("Foo");
var_dump($class->getConstant("c1"));
var_dump($class->getConstant("c2"));
"#, &[], false);
    assert_format_bytes(&out, b"int(1)\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/023.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_023() {
    let out = run_case(r#"<?php
class C1 {
    private   $p1 = 1;
    protected $p2 = 2;
    public    $p3 = 3;
}
class C2 extends C1 {
    private   $p4 = 4;
    protected $p5 = 5;
    public    $p6 = 6;
}
$class = new ReflectionClass("C2");
var_dump($class->getDefaultProperties());
"#, &[], false);
    assert_bytes(&out, b"array(5) {\n  [\"p4\"]=>\n  int(4)\n  [\"p5\"]=>\n  int(5)\n  [\"p6\"]=>\n  int(6)\n  [\"p2\"]=>\n  int(2)\n  [\"p3\"]=>\n  int(3)\n}\n");
}

/// Replays php-src `ext/reflection/tests/024.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_024() {
    let out = run_case(r#"<?php
#[AllowDynamicProperties]
class C1 {
    private   $p1 = 1;
    protected $p2 = 2;
    public    $p3 = 3;
}

$x = new C1();
$x->z = 4;
$x->p3 = 5;

$obj = new ReflectionObject($x);
echo $obj;
"#, &[], false);
    assert_format_bytes(&out, b"Object of class [ <user> class C1 ] {\n  @@ %s\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [3] {\n    Property [ private $p1 = 1 ]\n    Property [ protected $p2 = 2 ]\n    Property [ public $p3 = 3 ]\n  }\n\n  - Dynamic properties [1] {\n    Property [ <dynamic> public $z ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/025.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_025() {
    let out = run_case(r#"<?php

/**
hoho
*/
function test ($a, $b = 1, $c = "") {
    static $var = 1;
}

$func = new ReflectionFunction("test");

echo $func;
echo "--getName--\n";
var_dump($func->getName());
echo "--isInternal--\n";
var_dump($func->isInternal());
echo "--isUserDefined--\n";
var_dump($func->isUserDefined());
echo "--getFilename--\n";
var_dump($func->getFilename());
echo "--getStartline--\n";
var_dump($func->getStartline());
echo "--getEndline--\n";
var_dump($func->getEndline());
echo "--getDocComment--\n";
var_dump($func->getDocComment());
echo "--getStaticVariables--\n";
var_dump($func->getStaticVariables());
echo "--invoke--\n";
var_dump($func->invoke(array(1,2,3)));
echo "--invokeArgs--\n";
var_dump($func->invokeArgs(array(1,2,3)));
echo "--returnsReference--\n";
var_dump($func->returnsReference());
echo "--getParameters--\n";
var_dump($func->getParameters());
echo "--getNumberOfParameters--\n";
var_dump($func->getNumberOfParameters());
echo "--getNumberOfRequiredParameters--\n";
var_dump($func->getNumberOfRequiredParameters());

echo "Done\n";

"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_format_bytes(&out, b"/**\nhoho\n*/\nFunction [ <user> function test ] {\n  @@ %s 6 - 8\n\n  - Parameters [3] {\n    Parameter #0 [ <required> $a ]\n    Parameter #1 [ <optional> $b = 1 ]\n    Parameter #2 [ <optional> $c = '' ]\n  }\n}\n--getName--\nstring(4) \"test\"\n--isInternal--\nbool(false)\n--isUserDefined--\nbool(true)\n--getFilename--\nstring(%d) \"%s025.php\"\n--getStartline--\nint(6)\n--getEndline--\nint(8)\n--getDocComment--\nstring(%d) \"/**\nhoho\n*/\"\n--getStaticVariables--\narray(1) {\n  [\"var\"]=>\n  int(1)\n}\n--invoke--\nNULL\n--invokeArgs--\nNULL\n--returnsReference--\nbool(false)\n--getParameters--\narray(3) {\n  [0]=>\n  object(ReflectionParameter)#2 (1) {\n    [\"name\"]=>\n    string(1) \"a\"\n  }\n  [1]=>\n  object(ReflectionParameter)#3 (1) {\n    [\"name\"]=>\n    string(1) \"b\"\n  }\n  [2]=>\n  object(ReflectionParameter)#4 (1) {\n    [\"name\"]=>\n    string(1) \"c\"\n  }\n}\n--getNumberOfParameters--\nint(3)\n--getNumberOfRequiredParameters--\nint(1)\nDone\n");
}

/// Replays php-src `ext/reflection/tests/026.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_026() {
    let out = run_case(r#"<?php
$r = new ReflectionExtension("reflection");
$r->info();

date_default_timezone_set('Europe/Berlin');
$r = new ReflectionExtension("date");
$r->info();

echo "\nDone!\n";
"#, &[], false);
    assert_format_bytes(&out, b"Reflection\n\nReflection => enabled\n\ndate\n\ndate/time support => enabled\ntimelib version => %s\n\"Olson\" Timezone Database Version => %s\nTimezone Database => %s\nDefault timezone => %s\n\nDirective => %s => %s\ndate.timezone => %s => %s\ndate.default_latitude => %s => %s\ndate.default_longitude => %s => %s\ndate.sunset_zenith => %s => %s\ndate.sunrise_zenith => %s => %s\n\nDone!\n");
}

/// Replays php-src `ext/reflection/tests/027.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_027() {
    let out = run_case(r#"<?php
function foo()
{
    yield 1;
}

$g = foo();
$r = new ReflectionGenerator($g);

$g->next();

try {
    $r->getTrace();
} catch (ReflectionException $e) {
    echo $e->getMessage();
}
"#, &[], false);
    assert_bytes(&out, b"Cannot fetch information from a closed Generator\n");
}

/// Replays php-src `ext/reflection/tests/028.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_028() {
    let out = run_case(r#"<?php
function foo()
{
    yield 1;
}

$g = foo();
$g->next();

$r = new ReflectionGenerator($g);
var_dump($r);
"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionGenerator)#%d (0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionAttribute_constructor_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionattribute_constructor_001() {
    let out = run_case(r#"<?php
#[Attribute]
class A {}

class Foo {
    #[A]
    public function bar() {}
}

$rm = new ReflectionMethod(Foo::class, "bar");
$attribute = $rm->getAttributes()[0];

$rm = new ReflectionMethod($attribute, "__construct");

try {
    var_dump($rm->invoke($attribute, 0, 1, 2));
} catch (ReflectionException $exception) {
    echo $exception->getMessage();
}
"#, &[], false);
    assert_bytes(&out, b"Cannot directly instantiate ReflectionAttribute\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionAttribute_newInstance_deprecated.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionattribute_newinstance_deprecated() {
    let out = run_case(r#"<?php

#[\Deprecated]
function test1() {
}

#[\Deprecated()]
function test2() {
}

#[\Deprecated("use test() instead")]
function test3() {
}

#[\Deprecated(since: "2.0")]
function test4() {
}

$reflection = new ReflectionFunction('test1');
var_dump($reflection->getAttributes()[0]->newInstance());

$reflection = new ReflectionFunction('test2');
var_dump($reflection->getAttributes()[0]->newInstance());

$reflection = new ReflectionFunction('test3');
var_dump($reflection->getAttributes()[0]->newInstance());

$reflection = new ReflectionFunction('test4');
var_dump($reflection->getAttributes()[0]->newInstance());

"#, &[], false);
    assert_format_bytes(&out, b"object(Deprecated)#%d (2) {\n  [\"message\"]=>\n  NULL\n  [\"since\"]=>\n  NULL\n}\nobject(Deprecated)#%d (2) {\n  [\"message\"]=>\n  NULL\n  [\"since\"]=>\n  NULL\n}\nobject(Deprecated)#%d (2) {\n  [\"message\"]=>\n  string(18) \"use test() instead\"\n  [\"since\"]=>\n  NULL\n}\nobject(Deprecated)#%d (2) {\n  [\"message\"]=>\n  NULL\n  [\"since\"]=>\n  string(3) \"2.0\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionAttribute_newInstance_exception.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionattribute_newinstance_exception() {
    let out = run_case(r#"<?php

#[\Attribute]
class A {
    public function __construct() {
        throw new \Exception('Test');
    }
}

class Foo {
    #[A]
    public function bar() {}
}

$rm = new ReflectionMethod(Foo::class, "bar");
$attribute = $rm->getAttributes()[0];

var_dump($attribute->newInstance());
"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught Exception: Test in %s:6\nStack trace:\n#0 %sReflectionAttribute_newInstance_exception.php(11): A->__construct()\n#1 %sReflectionAttribute_newInstance_exception.php(18): ReflectionAttribute->newInstance()\n#2 {main}\n  thrown in %sReflectionAttribute_newInstance_exception.php on line 6\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionAttribute_toString.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionattribute_tostring() {
    let out = run_case(r#"<?php

#[Foo, Bar(a: "foo", b: 1234), Baz("foo", 1234), X(NO_ERROR), Y(new stdClass)]
function foo() {}

$refl = new ReflectionFunction('foo');
echo $refl->getAttributes()[0];
echo $refl->getAttributes()[1];
echo $refl->getAttributes()[2];
echo $refl->getAttributes()[3];
echo $refl->getAttributes()[4];

"#, &[], false);
    assert_bytes(&out, b"Attribute [ Foo ]\nAttribute [ Bar ] {\n  - Arguments [2] {\n    Argument #0 [ a = 'foo' ]\n    Argument #1 [ b = 1234 ]\n  }\n}\nAttribute [ Baz ] {\n  - Arguments [2] {\n    Argument #0 [ 'foo' ]\n    Argument #1 [ 1234 ]\n  }\n}\nAttribute [ X ] {\n  - Arguments [1] {\n    Argument #0 [ NO_ERROR ]\n  }\n}\nAttribute [ Y ] {\n  - Arguments [1] {\n    Argument #0 [ new \\stdClass() ]\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClassConstant_basic1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclassconstant_basic1() {
    let out = run_case(r#"<?php

function reflectClassConstant($base, $constant) {
    $constInfo = new ReflectionClassConstant($base, $constant);
    echo "**********************************\n";
    $class = is_object($base) ? get_class($base) : $base;
    echo "Reflecting on class constant $class::$constant\n\n";
    echo "__toString():\n";
    var_dump($constInfo->__toString());
    echo "getName():\n";
    var_dump($constInfo->getName());
    echo "getValue():\n";
    var_dump($constInfo->getValue());
    echo "isPublic():\n";
    var_dump($constInfo->isPublic());
    echo "isPrivate():\n";
    var_dump($constInfo->isPrivate());
    echo "isProtected():\n";
    var_dump($constInfo->isProtected());
    echo "isFinal():\n";
    var_dump($constInfo->isFinal());
    echo "getModifiers():\n";
    var_dump($constInfo->getModifiers());
    echo "getDeclaringClass():\n";
    var_dump($constInfo->getDeclaringClass());
    echo "getDocComment():\n";
    var_dump($constInfo->getDocComment());
    echo "hasType():\n";
    var_dump($constInfo->hasType());
    echo "getType():\n";
    echo $constInfo->getType() ?? "NULL";
    echo "\n**********************************\n";
}

class TestClass {
    public const bool /** My Doc comment */ PUB = true;
    /** Another doc comment */
    protected const PROT = 4;
    private const PRIV = "keepOut";
    public final const FINAL = "foo";
}
$instance = new TestClass();

reflectClassConstant("TestClass", "PUB");
reflectClassConstant("TestClass", "PROT");
reflectClassConstant("TestClass", "PRIV");
reflectClassConstant("TestClass", "FINAL");
reflectClassConstant($instance, "PRIV");
reflectClassConstant($instance, "BAD_CONST");

"#, &[], false);
    assert_format_bytes(&out, b"**********************************\nReflecting on class constant TestClass::PUB\n\n__toString():\nstring(57) \"/** My Doc comment */\nConstant [ public bool PUB ] { 1 }\n\"\ngetName():\nstring(3) \"PUB\"\ngetValue():\nbool(true)\nisPublic():\nbool(true)\nisPrivate():\nbool(false)\nisProtected():\nbool(false)\nisFinal():\nbool(false)\ngetModifiers():\nint(1)\ngetDeclaringClass():\nobject(ReflectionClass)#3 (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nstring(21) \"/** My Doc comment */\"\nhasType():\nbool(true)\ngetType():\nbool\n**********************************\n**********************************\nReflecting on class constant TestClass::PROT\n\n__toString():\nstring(65) \"/** Another doc comment */\nConstant [ protected int PROT ] { 4 }\n\"\ngetName():\nstring(4) \"PROT\"\ngetValue():\nint(4)\nisPublic():\nbool(false)\nisPrivate():\nbool(false)\nisProtected():\nbool(true)\nisFinal():\nbool(false)\ngetModifiers():\nint(2)\ngetDeclaringClass():\nobject(ReflectionClass)#3 (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nstring(26) \"/** Another doc comment */\"\nhasType():\nbool(false)\ngetType():\nNULL\n**********************************\n**********************************\nReflecting on class constant TestClass::PRIV\n\n__toString():\nstring(45) \"Constant [ private string PRIV ] { keepOut }\n\"\ngetName():\nstring(4) \"PRIV\"\ngetValue():\nstring(7) \"keepOut\"\nisPublic():\nbool(false)\nisPrivate():\nbool(true)\nisProtected():\nbool(false)\nisFinal():\nbool(false)\ngetModifiers():\nint(4)\ngetDeclaringClass():\nobject(ReflectionClass)#3 (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nbool(false)\nhasType():\nbool(false)\ngetType():\nNULL\n**********************************\n**********************************\nReflecting on class constant TestClass::FINAL\n\n__toString():\nstring(47) \"Constant [ final public string FINAL ] { foo }\n\"\ngetName():\nstring(5) \"FINAL\"\ngetValue():\nstring(3) \"foo\"\nisPublic():\nbool(true)\nisPrivate():\nbool(false)\nisProtected():\nbool(false)\nisFinal():\nbool(true)\ngetModifiers():\nint(33)\ngetDeclaringClass():\nobject(ReflectionClass)#3 (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nbool(false)\nhasType():\nbool(false)\ngetType():\nNULL\n**********************************\n**********************************\nReflecting on class constant TestClass::PRIV\n\n__toString():\nstring(45) \"Constant [ private string PRIV ] { keepOut }\n\"\ngetName():\nstring(4) \"PRIV\"\ngetValue():\nstring(7) \"keepOut\"\nisPublic():\nbool(false)\nisPrivate():\nbool(true)\nisProtected():\nbool(false)\nisFinal():\nbool(false)\ngetModifiers():\nint(4)\ngetDeclaringClass():\nobject(ReflectionClass)#3 (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nbool(false)\nhasType():\nbool(false)\ngetType():\nNULL\n**********************************\n\nFatal error: Uncaught ReflectionException: Constant TestClass::BAD_CONST does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClassConstant->__construct(Object(TestClass), 'BAD_CONST')\n#1 %s(%d): reflectClassConstant(Object(TestClass), 'BAD_CONST')\n#2 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClassConstant_double_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclassconstant_double_construct() {
    let out = run_case(r#"<?php

class C {
    const FOO = 1;
}

function test(ReflectionClassConstant $r) {
    /* implode() so that the name is not an interned string. */
    $r->__construct(C::class, implode('', ['F', 'O', 'O']));
}

$r = new ReflectionClassConstant(C::class, 'FOO');
for ($i = 0; $i < 10; $i++) {
    test($r);
}

$before = memory_get_usage();
for ($i = 0; $i < 1000; $i++) {
    test($r);
}
$after = memory_get_usage();

var_dump($before === $after);
var_dump($r->name, $r->class);

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nstring(3) \"FOO\"\nstring(1) \"C\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClassConstant_getValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclassconstant_getvalue() {
    let out = run_case(r#"<?php

/* Use separate classes to make sure that in-place constant updates don't interfere */
class A {
    const X = self::Y * 2;
    const Y = 1;
}
class B {
    const X = self::Y * 2;
    const Y = 1;
}
class C {
    const X = self::Y * 2;
    const Y = 1;
}

var_dump((new ReflectionClassConstant('A', 'X'))->getValue());
echo new ReflectionClassConstant('B', 'X');
echo new ReflectionClass('C');

"#, &[], false);
    assert_format_bytes(&out, b"int(2)\nConstant [ public int X ] { 2 }\nClass [ <user> class C ] {\n  @@ %s 12-15\n\n  - Constants [2] {\n    Constant [ public int X ] { 2 }\n    Constant [ public int Y ] { 1 }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClassConstant_getValue_typed.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclassconstant_getvalue_typed() {
    let out = run_case(r#"<?php

/* Use separate classes to make sure that in-place constant updates don't interfere */
class A {
    const object CONST1 = C;
}
class B {
    const array CONST1 = C;
}

define("C", new stdClass());

$rc = new ReflectionClassConstant(A::class, 'CONST1');
var_dump($rc->getValue());
echo $rc;

$rc = new ReflectionClassConstant(B::class, 'CONST1');
try {
    $rc->getValue();
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}

try {
    echo $rc;
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"object(stdClass)#1 (0) {\n}\nConstant [ public object CONST1 ] { Object }\nCannot assign stdClass to class constant B::CONST1 of type array\nCannot assign stdClass to class constant B::CONST1 of type array\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClassConstant_isDeprecated_userland.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclassconstant_isdeprecated_userland() {
    let out = run_case(r#"<?php

class Clazz {
	#[\Deprecated]
	public const TEST = 'test';
}


$r = new ReflectionClassConstant('Clazz', 'TEST');
var_dump($r->isDeprecated());

"#, &[], false);
    assert_format_bytes(&out, b"bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClassConstant_isEnumCase.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclassconstant_isenumcase() {
    let out = run_case(r#"<?php

enum Foo {
    case Bar;
    const Baz = self::Bar;
}

class Qux {
    const Quux = 0;
}

var_dump((new ReflectionClassConstant(Foo::class, 'Bar'))->isEnumCase());
var_dump((new ReflectionClassConstant(Foo::class, 'Baz'))->isEnumCase());
var_dump((new ReflectionClassConstant(Qux::class, 'Quux'))->isEnumCase());

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClassConstant_toString_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclassconstant_tostring_error() {
    let out = run_case(r#"<?php

class B {
    const X = self::UNKNOWN;
}

try {
    echo new ReflectionClassConstant('B', 'X');
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Undefined constant self::UNKNOWN\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClassConstant_unset_name.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclassconstant_unset_name() {
    let out = run_case(r#"<?php

class Test {
    public const C = 1;
}

// This is unsupported and the actual behavior doesn't matter.
// Just make sure it doesn't crash.
$rc = new ReflectionClassConstant(Test::class, 'C');
unset($rc->name);
try {
    var_dump($rc->getName());
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    echo $rc, "\n";
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Typed property ReflectionClassConstant::$name must not be accessed before initialization\nTyped property ReflectionClassConstant::$name must not be accessed before initialization\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_CannotClone_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_cannotclone_basic() {
    let out = run_case(r#"<?php
$rc = new ReflectionClass("stdClass");
try {
  $rc2 = clone($rc);
} catch (Throwable $e) {
  echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}
"#, &[], false);
    assert_bytes(&out, b"Error: Trying to clone an uncloneable object of class ReflectionClass\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_FileInfo_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_fileinfo_basic() {
    let out = run_case(r#"<?php
//New instance of class C - defined below
$rc = new ReflectionClass("C");

//Get the file name of the PHP script in which C is defined
var_dump($rc->getFileName());

//Get the line number at the start of the definition of class C
var_dump($rc->getStartLine());

//Get the line number at the end of the definition of class C
var_dump($rc->getEndLine());

//Same tests as above but stdclass is internal - so all results should be false.
$rc = new ReflectionClass("stdClass");
var_dump($rc->getFileName());
var_dump($rc->getStartLine());
var_dump($rc->getEndLine());

Class C {

}
"#, &[], false);
    assert_format_bytes(&out, b"string(%d) \"%sReflectionClass_FileInfo_basic.php\"\nint(20)\nint(22)\nbool(false)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_constructor_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_constructor_001() {
    let out = run_case(r#"<?php
$r1 = new ReflectionClass("stdClass");

$myInstance = new stdClass;
$r2 = new ReflectionClass($myInstance);

class TrickClass {
    function __toString() {
        //Return the name of another class
        return "Exception";
    }
}
$myTrickClass = new TrickClass;
$r3 = new ReflectionClass($myTrickClass);

var_dump($r1, $r2, $r3);
"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(8) \"stdClass\"\n}\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(8) \"stdClass\"\n}\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(10) \"TrickClass\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_constructor_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_constructor_002() {
    let out = run_case(r#"<?php
try {
    var_dump(new ReflectionClass());
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}

try {
    var_dump(new ReflectionClass(null));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    var_dump(new ReflectionClass(true));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    var_dump(new ReflectionClass(1));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    var_dump(new ReflectionClass(array(1,2,3)));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}

try {
    var_dump(new ReflectionClass("stdClass", 1));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}

try {
    var_dump(new ReflectionClass("X"));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_format_bytes(&out, b"ReflectionClass::__construct() expects exactly 1 argument, 0 given\n\nDeprecated: ReflectionClass::__construct(): Passing null to parameter #1 ($objectOrClass) of type object|string is deprecated in %s on line %d\nClass \"\" does not exist\nClass \"1\" does not exist\nClass \"1\" does not exist\nReflectionClass::__construct(): Argument #1 ($objectOrClass) must be of type object|string, array given\nReflectionClass::__construct() expects exactly 1 argument, 2 given\nClass \"X\" does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_export_array_bug72222.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_export_array_bug72222() {
    let out = run_case(r#"<?php
Class A {
    const A = 8;
    const B = ["a", "b"];
}
echo new ReflectionClass("A"), "\n";
"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class A ] {\n  @@ %s 2-5\n\n  - Constants [2] {\n    Constant [ public int A ] { 8 }\n    Constant [ public array B ] { Array }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_export_basic1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_export_basic1() {
    let out = run_case(r#"<?php
Class A {
    public function privf(Exception $a) {}
    public function pubf(A $a,
                         $b,
                         ?C $c = null,
                         $d = K,
                         $e = "15 chars long -",
                         $f = null,
                         $g = false,
                         array $h = null) {}
}

Class C extends A { }

define('K', "16 chars long --");
echo new ReflectionClass("C"), "\n";
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: A::pubf(): Implicitly marking parameter $h as nullable is deprecated, the explicit nullable type must be used instead in %s on line %d\nClass [ <user> class C extends A ] {\n  @@ %s 14-14\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [2] {\n    Method [ <user, inherits A> public method privf ] {\n      @@ %s 3 - 3\n\n      - Parameters [1] {\n        Parameter #0 [ <required> Exception $a ]\n      }\n    }\n\n    Method [ <user, inherits A> public method pubf ] {\n      @@ %s 4 - 11\n\n      - Parameters [8] {\n        Parameter #0 [ <required> A $a ]\n        Parameter #1 [ <required> $b ]\n        Parameter #2 [ <optional> ?C $c = NULL ]\n        Parameter #3 [ <optional> $d = K ]\n        Parameter #4 [ <optional> $e = '15 chars long -' ]\n        Parameter #5 [ <optional> $f = NULL ]\n        Parameter #6 [ <optional> $g = false ]\n        Parameter #7 [ <optional> ?array $h = NULL ]\n      }\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_export_basic2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_export_basic2() {
    let out = run_case(r#"<?php
Class c {
    private $a;
    static private $b;
    public ?int $c = 42;
    public Foo $d;
}

class d extends c {}

echo new ReflectionClass("c"), "\n";
echo new ReflectionClass("d"), "\n";
"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class c ] {\n  @@ %s 2-7\n\n  - Constants [0] {\n  }\n\n  - Static properties [1] {\n    Property [ private static $b = NULL ]\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [3] {\n    Property [ private $a = NULL ]\n    Property [ public ?int $c = 42 ]\n    Property [ public Foo $d ]\n  }\n\n  - Methods [0] {\n  }\n}\n\nClass [ <user> class d extends c ] {\n  @@ %s 9-9\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [2] {\n    Property [ public ?int $c = 42 ]\n    Property [ public Foo $d ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getConstant_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getconstant_basic() {
    let out = run_case(r#"<?php
class C {
    const a = 'hello from C';
}
class D extends C {
}
class E extends D {
}
class F extends E {
    const a = 'hello from F';
}
class X {
}

$classes = array("C", "D", "E", "F", "X");
foreach($classes as $class) {
    echo "Reflecting on class $class:\n";
    $rc = new ReflectionClass($class);
    var_dump($rc->getConstant('a'));
    var_dump($rc->getConstant('doesnotexist'));
}
"#, &[], false);
    assert_format_bytes(&out, b"Reflecting on class C:\nstring(12) \"hello from C\"\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\nReflecting on class D:\nstring(12) \"hello from C\"\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\nReflecting on class E:\nstring(12) \"hello from C\"\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\nReflecting on class F:\nstring(12) \"hello from F\"\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\nReflecting on class X:\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getConstant_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getconstant_error() {
    let out = run_case(r#"<?php
class C {
    const myConst = 1;
}

$rc = new ReflectionClass("C");
echo "Check invalid params:\n";
var_dump($rc->getConstant(1));
var_dump($rc->getConstant(1.5));
var_dump($rc->getConstant(true));
"#, &[], false);
    assert_format_bytes(&out, b"Check invalid params:\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getConstant_typed.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getconstant_typed() {
    let out = run_case(r#"<?php
class C {
    const object CONST1 = C;
}

class D {
    const array CONST1 = C;
}

const C = new stdClass();

$rc = new ReflectionClass(C::class);
var_dump($rc->getConstant("CONST1"));

$rc = new ReflectionClass(D::class);
try {
    $rc->getConstant("CONST1");
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"object(stdClass)#1 (0) {\n}\nCannot assign stdClass to class constant D::CONST1 of type array\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getConstants_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getconstants_basic() {
    let out = run_case(r#"<?php
class C {
    const a = 'hello from C';
}
class D extends C {
}
class E extends D {
}
class F extends E {
    const a = 'hello from F';
}
class X {
}

$classes = array('C', 'D', 'E', 'F', 'X');
foreach($classes as $class) {
    echo "Constants from class $class: \n";
    $rc = new ReflectionClass($class);
    var_dump($rc->getConstants());
}
"#, &[], false);
    assert_bytes(&out, b"Constants from class C: \narray(1) {\n  [\"a\"]=>\n  string(12) \"hello from C\"\n}\nConstants from class D: \narray(1) {\n  [\"a\"]=>\n  string(12) \"hello from C\"\n}\nConstants from class E: \narray(1) {\n  [\"a\"]=>\n  string(12) \"hello from C\"\n}\nConstants from class F: \narray(1) {\n  [\"a\"]=>\n  string(12) \"hello from F\"\n}\nConstants from class X: \narray(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getConstants_filter.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getconstants_filter() {
    let out = run_case(r#"<?php
class A {
    public const PUBLIC_CONST = 'BAR';
    public const ANOTHER_PUBLIC_CONST = 'BAZ';
    protected const PROTECTED_CONST = 'FOO';
    private const PRIVATE_CONST = 'QUOZ';
}

class B {
  public const PUBLIC_CONST = 'BAR';
  protected const ANOTHER_PROTECTED_CONST = 'BAZ';
  protected const PROTECTED_CONST = 'FOO';
  private const PRIVATE_CONST = 'QUOZ';
}

class C {
  public const PUBLIC_CONST = 'BAR';
  protected const PROTECTED_CONST = 'FOO';
  private const PRIVATE_CONST = 'QUOZ';
  private const ANOTHER_PRIVATE_CONST = 'BAZ';
}

$reflectionClassA = new ReflectionClass(A::class);
var_dump($reflectionClassA->getConstants(ReflectionClassConstant::IS_PUBLIC));

$reflectionClassB = new ReflectionClass(B::class);
var_dump($reflectionClassB->getConstants(ReflectionClassConstant::IS_PROTECTED));

$reflectionClassC = new ReflectionClass(C::class);
var_dump($reflectionClassC->getConstants(ReflectionClassConstant::IS_PRIVATE));
"#, &[], false);
    assert_format_bytes(&out, b"array(%d) {\n  [\"PUBLIC_CONST\"]=>\n  string(%d) \"BAR\"\n  [\"ANOTHER_PUBLIC_CONST\"]=>\n  string(%d) \"BAZ\"\n}\narray(%d) {\n  [\"ANOTHER_PROTECTED_CONST\"]=>\n  string(%d) \"BAZ\"\n  [\"PROTECTED_CONST\"]=>\n  string(%d) \"FOO\"\n}\narray(%d) {\n  [\"PRIVATE_CONST\"]=>\n  string(%d) \"QUOZ\"\n  [\"ANOTHER_PRIVATE_CONST\"]=>\n  string(%d) \"BAZ\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getConstructor_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getconstructor_basic() {
    let out = run_case(r#"<?php
class NewCtor {
    function __construct() {}
}

class ExtendsNewCtor extends NewCtor {
}

$classes = array('NewCtor', 'ExtendsNewCtor');
foreach ($classes as $class) {
    $rc = new ReflectionClass($class);
    $rm = $rc->getConstructor();
    if ($rm != null) {
        echo "Constructor of $class: " . $rm->getName() . "\n";
    }  else {
        echo "No constructor for $class\n";
    }

}

"#, &[], false);
    assert_bytes(&out, b"Constructor of NewCtor: __construct\nConstructor of ExtendsNewCtor: __construct\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getDefaultProperties_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getdefaultproperties_001() {
    let out = run_case(r#"<?php


class A {
    static public $statPubC = "stat pubC in A";
    static protected $statProtC = "stat protC in A";
    static private $statPrivC = "stat privC in A";

    static public $statPubA = "stat pubA in A";
    static protected $statProtA = "stat protA in A";
    static private $statPrivA = "stat privA in A";

    public $pubC = "pubC in A";
    protected $protC = "protC in A";
    private $privC = "privC in A";

    public $pubA = "pubA in A";
    protected $protA = "protA in A";
    private $privA = "privA in A";
}

class B extends A {
    static public $statPubC = "stat pubC in B";
    static protected $statProtC = "stat protC in B";
    static private $statPrivC = "stat privC in B";

    static public $statPubB = "stat pubB in B";
    static protected $statProtB = "stat protB in B";
    static private $statPrivB = "stat privB in B";

    public $pubC = "pubC in B";
    protected $protC = "protC in B";
    private $privC = "privC in B";

    public $pubB = "pubB in B";
    protected $protB = "protB in B";
    private $privB = "privB in B";
}

class C extends B {
    static public $statPubC = "stat pubC in C";
    static protected $statProtC = "stat protC in C";
    static private $statPrivC = "stat privC in C";

    public $pubC = "pubC in C";
    protected $protC = "protC in C";
    private $privC = "privC in C";
}

class X {
    static public $statPubC = "stat pubC in X";
    static protected $statProtC = "stat protC in X";
    static private $statPrivC = "stat privC in X";

    public $pubC = "pubC in X";
    protected $protC = "protC in X";
    private $privC = "privC in X";
}

$classes = array('A', 'B', 'C', 'X');
foreach ($classes as $class) {
    $rc = new ReflectionClass($class);
    echo "\n\n---- Static properties in $class ----\n";
    print_r($rc->getStaticProperties());
    echo "\n\n---- Default properties in $class ----\n";
    print_r($rc->getDefaultProperties());
}

"#, &[], false);
    assert_bytes(&out, b"---- Static properties in A ----\nArray\n(\n    [statPubC] => stat pubC in A\n    [statProtC] => stat protC in A\n    [statPrivC] => stat privC in A\n    [statPubA] => stat pubA in A\n    [statProtA] => stat protA in A\n    [statPrivA] => stat privA in A\n)\n\n\n---- Default properties in A ----\nArray\n(\n    [statPubC] => stat pubC in A\n    [statProtC] => stat protC in A\n    [statPrivC] => stat privC in A\n    [statPubA] => stat pubA in A\n    [statProtA] => stat protA in A\n    [statPrivA] => stat privA in A\n    [pubC] => pubC in A\n    [protC] => protC in A\n    [privC] => privC in A\n    [pubA] => pubA in A\n    [protA] => protA in A\n    [privA] => privA in A\n)\n\n\n---- Static properties in B ----\nArray\n(\n    [statPubC] => stat pubC in B\n    [statProtC] => stat protC in B\n    [statPrivC] => stat privC in B\n    [statPubB] => stat pubB in B\n    [statProtB] => stat protB in B\n    [statPrivB] => stat privB in B\n    [statPubA] => stat pubA in A\n    [statProtA] => stat protA in A\n)\n\n\n---- Default properties in B ----\nArray\n(\n    [statPubC] => stat pubC in B\n    [statProtC] => stat protC in B\n    [statPrivC] => stat privC in B\n    [statPubB] => stat pubB in B\n    [statProtB] => stat protB in B\n    [statPrivB] => stat privB in B\n    [statPubA] => stat pubA in A\n    [statProtA] => stat protA in A\n    [pubC] => pubC in B\n    [protC] => protC in B\n    [privC] => privC in B\n    [pubB] => pubB in B\n    [protB] => protB in B\n    [privB] => privB in B\n    [pubA] => pubA in A\n    [protA] => protA in A\n)\n\n\n---- Static properties in C ----\nArray\n(\n    [statPubC] => stat pubC in C\n    [statProtC] => stat protC in C\n    [statPrivC] => stat privC in C\n    [statPubB] => stat pubB in B\n    [statProtB] => stat protB in B\n    [statPubA] => stat pubA in A\n    [statProtA] => stat protA in A\n)\n\n\n---- Default properties in C ----\nArray\n(\n    [statPubC] => stat pubC in C\n    [statProtC] => stat protC in C\n    [statPrivC] => stat privC in C\n    [statPubB] => stat pubB in B\n    [statProtB] => stat protB in B\n    [statPubA] => stat pubA in A\n    [statProtA] => stat protA in A\n    [pubC] => pubC in C\n    [protC] => protC in C\n    [privC] => privC in C\n    [pubB] => pubB in B\n    [protB] => protB in B\n    [pubA] => pubA in A\n    [protA] => protA in A\n)\n\n\n---- Static properties in X ----\nArray\n(\n    [statPubC] => stat pubC in X\n    [statProtC] => stat protC in X\n    [statPrivC] => stat privC in X\n)\n\n\n---- Default properties in X ----\nArray\n(\n    [statPubC] => stat pubC in X\n    [statProtC] => stat protC in X\n    [statPrivC] => stat privC in X\n    [pubC] => pubC in X\n    [protC] => protC in X\n    [privC] => privC in X\n)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getDocComment_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getdoccomment_001() {
    let out = run_case(r#"<?php
/**


        My
Doc
        * Comment
for A

* */
class A {}

/** My DocComment for B */
class B extends A { }

class C extends B {}

/**
 * Interface doc comment
 */




interface I {}

/*.*
 * Not a doc comment
 */
class D implements I {}

/**** Not a doc comment */
class E extends C implements I {} {}

/**?** Not a doc comment */
class F extends C implements I {} {}

/**	** Doc comment for G */
final class G extends C implements I {} {}

$classes = array('A', 'B', 'C', 'D', 'E', 'F', 'G', 'I');
foreach ($classes as $class) {
    echo "\n\n---> Doc comment for class $class:\n";
    $rc = new ReflectionClass($class);
    var_dump($rc->getDocComment());
}


"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_format_bytes(&out, b"---> Doc comment for class A:\nstring(%d) \"/**\n\n\n        My\nDoc\n        * Comment\nfor A\n\n* */\"\n\n\n---> Doc comment for class B:\nstring(26) \"/** My DocComment for B */\"\n\n\n---> Doc comment for class C:\nbool(false)\n\n\n---> Doc comment for class D:\nbool(false)\n\n\n---> Doc comment for class E:\nbool(false)\n\n\n---> Doc comment for class F:\nbool(false)\n\n\n---> Doc comment for class G:\nstring(27) \"/**\t** Doc comment for G */\"\n\n\n---> Doc comment for class I:\nstring(%d) \"/**\n * Interface doc comment\n */\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getExtensionName_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getextensionname_basic() {
    let out = run_case(r#"<?php
    $rc=new reflectionClass('domDocument');
    var_dump( $rc->getExtensionName()) ;
"#, &[], false);
    assert_bytes(&out, b"string(3) \"dom\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getExtensionName_variation.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getextensionname_variation() {
    let out = run_case(r#"<?php

    class myClass
    {
        public $varX;
        public $varY;
    }
    $rc=new reflectionClass('myClass');
    var_dump( $rc->getExtensionName()) ;
"#, &[], false);
    assert_bytes(&out, b"bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getExtension_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getextension_basic() {
    let out = run_case(r#"<?php
    $rc=new reflectionClass('domDocument');
    var_dump($rc->getExtension()) ;
"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionExtension)#%d (1) {\n  [\"name\"]=>\n  string(3) \"dom\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getExtension_variation.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getextension_variation() {
    let out = run_case(r#"<?php

    class myClass
    {
        public $varX;
        public $varY;
    }
    $rc=new reflectionClass('myClass');
    var_dump( $rc->getExtension()) ;
"#, &[], false);
    assert_bytes(&out, b"NULL\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getInterfaceNames_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getinterfacenames_basic() {
    let out = run_case(r#"<?php
interface Foo { }

interface Bar { }

class Baz implements Foo, Bar { }

class Qux {}

$rc1 = new ReflectionClass("Baz");
var_dump($rc1->getInterfaceNames());

$rc2 = new ReflectionClass("Qux");
var_dump($rc2->getInterfaceNames());
"#, &[], false);
    assert_bytes(&out, b"array(2) {\n  [0]=>\n  string(3) \"Foo\"\n  [1]=>\n  string(3) \"Bar\"\n}\narray(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getInterfaces_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getinterfaces_001() {
    let out = run_case(r#"<?php
class A0 {}
class B0 extends A0 {}
abstract class A1 {}
class B1 extends A1 {}

interface I0 {}
interface I1 {}
interface I2 {}
interface I3 {}
interface I4 extends I3 {}
interface I5 extends I4 {}
interface I6 extends I5, I1, I2 {}
interface I7 extends I6 {}

class C0 implements I0 {}
class C1 implements I1, I3 {}
class C2 extends C1 {}
class C3 extends C2 implements I1 {}
class C4 extends C3 implements I2 {}
class C5 extends C4 implements I7 {}
class C6 implements I1, I2, I3, I4, I5, I6, I7 {}


$classes = array( 	'A0', 'A1', 'B0', 'B1',
                    'I0', 'I1', 'I2', 'I3', 'I4', 'I5', 'I6', 'I7',
                    'C0', 'C1', 'C2', 'C3', 'C4', 'C5', 'C6'	);

foreach ($classes as $class) {
    echo "---( Interfaces implemented by $class )---\n ";
    $rc = new ReflectionClass($class);
    $interfaces = $rc->getInterfaces();
    // Sort interfaces so that tests do not fail because of wrong order.
    ksort($interfaces);
    print_r($interfaces);
}

"#, &[], false);
    assert_bytes(&out, b"---( Interfaces implemented by A0 )---\n Array\n(\n)\n---( Interfaces implemented by A1 )---\n Array\n(\n)\n---( Interfaces implemented by B0 )---\n Array\n(\n)\n---( Interfaces implemented by B1 )---\n Array\n(\n)\n---( Interfaces implemented by I0 )---\n Array\n(\n)\n---( Interfaces implemented by I1 )---\n Array\n(\n)\n---( Interfaces implemented by I2 )---\n Array\n(\n)\n---( Interfaces implemented by I3 )---\n Array\n(\n)\n---( Interfaces implemented by I4 )---\n Array\n(\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n)\n---( Interfaces implemented by I5 )---\n Array\n(\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n    [I4] => ReflectionClass Object\n        (\n            [name] => I4\n        )\n\n)\n---( Interfaces implemented by I6 )---\n Array\n(\n    [I1] => ReflectionClass Object\n        (\n            [name] => I1\n        )\n\n    [I2] => ReflectionClass Object\n        (\n            [name] => I2\n        )\n\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n    [I4] => ReflectionClass Object\n        (\n            [name] => I4\n        )\n\n    [I5] => ReflectionClass Object\n        (\n            [name] => I5\n        )\n\n)\n---( Interfaces implemented by I7 )---\n Array\n(\n    [I1] => ReflectionClass Object\n        (\n            [name] => I1\n        )\n\n    [I2] => ReflectionClass Object\n        (\n            [name] => I2\n        )\n\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n    [I4] => ReflectionClass Object\n        (\n            [name] => I4\n        )\n\n    [I5] => ReflectionClass Object\n        (\n            [name] => I5\n        )\n\n    [I6] => ReflectionClass Object\n        (\n            [name] => I6\n        )\n\n)\n---( Interfaces implemented by C0 )---\n Array\n(\n    [I0] => ReflectionClass Object\n        (\n            [name] => I0\n        )\n\n)\n---( Interfaces implemented by C1 )---\n Array\n(\n    [I1] => ReflectionClass Object\n        (\n            [name] => I1\n        )\n\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n)\n---( Interfaces implemented by C2 )---\n Array\n(\n    [I1] => ReflectionClass Object\n        (\n            [name] => I1\n        )\n\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n)\n---( Interfaces implemented by C3 )---\n Array\n(\n    [I1] => ReflectionClass Object\n        (\n            [name] => I1\n        )\n\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n)\n---( Interfaces implemented by C4 )---\n Array\n(\n    [I1] => ReflectionClass Object\n        (\n            [name] => I1\n        )\n\n    [I2] => ReflectionClass Object\n        (\n            [name] => I2\n        )\n\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n)\n---( Interfaces implemented by C5 )---\n Array\n(\n    [I1] => ReflectionClass Object\n        (\n            [name] => I1\n        )\n\n    [I2] => ReflectionClass Object\n        (\n            [name] => I2\n        )\n\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n    [I4] => ReflectionClass Object\n        (\n            [name] => I4\n        )\n\n    [I5] => ReflectionClass Object\n        (\n            [name] => I5\n        )\n\n    [I6] => ReflectionClass Object\n        (\n            [name] => I6\n        )\n\n    [I7] => ReflectionClass Object\n        (\n            [name] => I7\n        )\n\n)\n---( Interfaces implemented by C6 )---\n Array\n(\n    [I1] => ReflectionClass Object\n        (\n            [name] => I1\n        )\n\n    [I2] => ReflectionClass Object\n        (\n            [name] => I2\n        )\n\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n    [I4] => ReflectionClass Object\n        (\n            [name] => I4\n        )\n\n    [I5] => ReflectionClass Object\n        (\n            [name] => I5\n        )\n\n    [I6] => ReflectionClass Object\n        (\n            [name] => I6\n        )\n\n    [I7] => ReflectionClass Object\n        (\n            [name] => I7\n        )\n\n)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getInterfaces_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getinterfaces_002() {
    let out = run_case(r#"<?php
interface I1 {}
interface I2 {}
interface I3 {}
interface I4 extends I3 {}
interface I5 extends I4 {}
interface I6 extends I5, I1, I2 {}
interface I7 extends I6 {}

$rc = new ReflectionClass('I7');
$interfaces = $rc->getInterfaces();
print_r($interfaces);
"#, &[], false);
    assert_bytes(&out, b"Array\n(\n    [I6] => ReflectionClass Object\n        (\n            [name] => I6\n        )\n\n    [I4] => ReflectionClass Object\n        (\n            [name] => I4\n        )\n\n    [I3] => ReflectionClass Object\n        (\n            [name] => I3\n        )\n\n    [I2] => ReflectionClass Object\n        (\n            [name] => I2\n        )\n\n    [I1] => ReflectionClass Object\n        (\n            [name] => I1\n        )\n\n    [I5] => ReflectionClass Object\n        (\n            [name] => I5\n        )\n\n)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getInterfaces_003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getinterfaces_003() {
    let out = run_case(r#"<?php

echo "An object is in an array and is referenced. As expected, var_dumping the array shows '&':\n";
$a = array(new stdclass);
$b =& $a[0];
var_dump($a);

echo "Naturally, this remains true if we modify the object:\n";
$a[0]->x = 1;
var_dump($a);


echo "\n\nObtain the array of interfaces implemented by C.\n";
interface I {}
class C implements I {}
$rc = new ReflectionClass('C');
$a = $rc->getInterfaces();
echo "The result is an array in which each element is an object (an instance of ReflectionClass)\n";
echo "Var_dumping this array shows that the elements are referenced. By what?\n";
var_dump($a);

echo "Modify the object, and it is apparently no longer referenced.\n";
$a['I']->x = 1;
var_dump($a);

"#, &[], false);
    assert_format_bytes(&out, b"An object is in an array and is referenced. As expected, var_dumping the array shows '&':\narray(1) {\n  [0]=>\n  &object(stdClass)#%d (0) {\n  }\n}\nNaturally, this remains true if we modify the object:\narray(1) {\n  [0]=>\n  &object(stdClass)#%d (1) {\n    [\"x\"]=>\n    int(1)\n  }\n}\n\n\nObtain the array of interfaces implemented by C.\nThe result is an array in which each element is an object (an instance of ReflectionClass)\nVar_dumping this array shows that the elements are referenced. By what?\narray(1) {\n  [\"I\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(1) \"I\"\n  }\n}\nModify the object, and it is apparently no longer referenced.\n\nDeprecated: Creation of dynamic property ReflectionClass::$x is deprecated in %s on line %d\narray(1) {\n  [\"I\"]=>\n  object(ReflectionClass)#%d (2) {\n    [\"name\"]=>\n    string(1) \"I\"\n    [\"x\"]=>\n    int(1)\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getMethod_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getmethod_001() {
    let out = run_case(r#"<?php
class pubf {
    public function f() {}
    static public function s() {}
}
class subpubf extends pubf {
}

class protf {
    protected function f() {}
    static protected function s() {}
}
class subprotf extends protf {
}

class privf {
    private function f() {}
    static private function s() {}
}
class subprivf extends privf  {
}

$classes = array("pubf", "subpubf", "protf", "subprotf",
                 "privf", "subprivf");
foreach($classes as $class) {
    echo "Reflecting on class $class: \n";
    $rc = new ReflectionClass($class);
    echo "  --> Check for f(): ";
    var_dump($rc->getMethod("f"));
    echo "  --> Check for s(): ";
    var_dump($rc->getMethod("s"));
    echo "  --> Check for F(): ";
    var_dump($rc->getMethod("F"));
    echo "  --> Check for doesNotExist(): ";
    try {
        var_dump($rc->getMethod("doesNotExist"));
    } catch (Exception $e) {
        echo $e->getMessage() . "\n";
    }
}
"#, &[], false);
    assert_format_bytes(&out, b"Reflecting on class pubf: \n  --> Check for f(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for s(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for F(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for doesNotExist(): Method pubf::doesNotExist() does not exist\nReflecting on class subpubf: \n  --> Check for f(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for s(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for F(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for doesNotExist(): Method subpubf::doesNotExist() does not exist\nReflecting on class protf: \n  --> Check for f(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for s(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for F(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for doesNotExist(): Method protf::doesNotExist() does not exist\nReflecting on class subprotf: \n  --> Check for f(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for s(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for F(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for doesNotExist(): Method subprotf::doesNotExist() does not exist\nReflecting on class privf: \n  --> Check for f(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(5) \"privf\"\n}\n  --> Check for s(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(5) \"privf\"\n}\n  --> Check for F(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(5) \"privf\"\n}\n  --> Check for doesNotExist(): Method privf::doesNotExist() does not exist\nReflecting on class subprivf: \n  --> Check for f(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(5) \"privf\"\n}\n  --> Check for s(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(5) \"privf\"\n}\n  --> Check for F(): object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(1) \"f\"\n  [\"class\"]=>\n  string(5) \"privf\"\n}\n  --> Check for doesNotExist(): Method subprivf::doesNotExist() does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getMethod_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getmethod_002() {
    let out = run_case(r#"<?php
class C {
    function f() {}
}

$rc = new ReflectionClass("C");
echo "Check invalid params:\n";
try {
    var_dump($rc->getMethod());
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getMethod("f", "f"));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getMethod(null));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getMethod(1));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getMethod(1.5));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getMethod(true));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getMethod(array(1,2,3)));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getMethod(new C));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}


"#, &[], false);
    assert_format_bytes(&out, b"Check invalid params:\nReflectionClass::getMethod() expects exactly 1 argument, 0 given\nReflectionClass::getMethod() expects exactly 1 argument, 2 given\n\nDeprecated: ReflectionClass::getMethod(): Passing null to parameter #1 ($name) of type string is deprecated in %s on line %d\nMethod C::() does not exist\nMethod C::1() does not exist\nMethod C::1.5() does not exist\nMethod C::1() does not exist\nReflectionClass::getMethod(): Argument #1 ($name) must be of type string, array given\nReflectionClass::getMethod(): Argument #1 ($name) must be of type string, C given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getMethods_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getmethods_001() {
    let out = run_case(r#"<?php
class pubf {
    public function f() {}
    static public function s() {}
}
class subpubf extends pubf {
}

class protf {
    protected function f() {}
    static protected function s() {}
}
class subprotf extends protf {
}

class privf {
    private function f() {}
    static private function s() {}
}
class subprivf extends privf  {
}

$classes = array("pubf", "subpubf", "protf", "subprotf",
                 "privf", "subprivf");
foreach($classes as $class) {
    echo "Reflecting on class $class: \n";
    $rc = new ReflectionClass($class);
    var_dump($rc->getMethods());
}

"#, &[], false);
    assert_format_bytes(&out, b"Reflecting on class pubf: \narray(2) {\n  [0]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"f\"\n    [\"class\"]=>\n    string(4) \"pubf\"\n  }\n  [1]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(4) \"pubf\"\n  }\n}\nReflecting on class subpubf: \narray(2) {\n  [0]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"f\"\n    [\"class\"]=>\n    string(4) \"pubf\"\n  }\n  [1]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(4) \"pubf\"\n  }\n}\nReflecting on class protf: \narray(2) {\n  [0]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"f\"\n    [\"class\"]=>\n    string(5) \"protf\"\n  }\n  [1]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(5) \"protf\"\n  }\n}\nReflecting on class subprotf: \narray(2) {\n  [0]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"f\"\n    [\"class\"]=>\n    string(5) \"protf\"\n  }\n  [1]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(5) \"protf\"\n  }\n}\nReflecting on class privf: \narray(2) {\n  [0]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"f\"\n    [\"class\"]=>\n    string(5) \"privf\"\n  }\n  [1]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(5) \"privf\"\n  }\n}\nReflecting on class subprivf: \narray(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getMethods_003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getmethods_003() {
    let out = run_case(r#"<?php
class C {
    public function pubf1() {}
    public function pubf2() {}
    private function privf1() {}
    private function privf2() {}
    static public function pubsf1() {}
    static public function pubsf2() {}
    static private function privsf1() {}
    static private function privsf2() {}
}

$rc = new ReflectionClass("C");
$StaticFlag = ReflectionMethod::IS_STATIC;
$pubFlag = ReflectionMethod::IS_PUBLIC;
$privFlag = ReflectionMethod::IS_PRIVATE;

echo "No methods:";
var_dump($rc->getMethods(0));

echo "Public methods:";
var_dump($rc->getMethods($pubFlag));

echo "Private methods:";
var_dump($rc->getMethods($privFlag));

echo "Public or static methods:";
var_dump($rc->getMethods($StaticFlag | $pubFlag));

echo "Private or static methods:";
var_dump($rc->getMethods($StaticFlag | $privFlag));


"#, &[], false);
    assert_format_bytes(&out, b"No methods:array(0) {\n}\nPublic methods:array(4) {\n  [0]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(5) \"pubf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [1]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(5) \"pubf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [2]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"pubsf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [3]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"pubsf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n}\nPrivate methods:array(4) {\n  [0]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [1]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [2]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(7) \"privsf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [3]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(7) \"privsf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n}\nPublic or static methods:array(6) {\n  [0]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(5) \"pubf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [1]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(5) \"pubf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [2]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"pubsf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [3]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"pubsf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [4]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(7) \"privsf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [5]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(7) \"privsf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n}\nPrivate or static methods:array(6) {\n  [0]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [1]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [2]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"pubsf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [3]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(6) \"pubsf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [4]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(7) \"privsf1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [5]=>\n  object(ReflectionMethod)#%d (2) {\n    [\"name\"]=>\n    string(7) \"privsf2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getMethods_004.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getmethods_004() {
    let out = run_case(r#"<?php
$l = function() {};
$o=new ReflectionObject($l);
$o->getMethods(2);
echo 'DONE
';"#, &[], false);
    assert_bytes(&out, b"DONE\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getModifierNames_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getmodifiernames_basic() {
    let out = run_case(r#"<?php

class a {}
abstract class b {}
final class c {}

class x
{
    function __construct() {}
    function __destruct() {}
    private function a() {}
    private static function b() {}
    protected function c() {}
    protected static function d() {}
    public function e() {}
    public static function f() {}
    final function g() {}
    function h() {}
}

abstract class y
{
    abstract function a();
    abstract protected function b();
}

function dump_modifierNames($class) {
    $obj = new ReflectionClass($class);
    var_dump($obj->getName(), Reflection::getModifierNames($obj->getModifiers()));
}

function dump_methodModifierNames($class) {
    $obj = new ReflectionClass($class);
    foreach($obj->getMethods() as $method) {
        var_dump($obj->getName() . "::" . $method->getName(), Reflection::getModifierNames($method->getModifiers()));
    }
}

dump_modifierNames('a');
dump_modifierNames('b');
dump_modifierNames('c');

dump_methodModifierNames('x');
dump_methodModifierNames('y');

"#, &[], false);
    assert_bytes(&out, b"string(1) \"a\"\narray(0) {\n}\nstring(1) \"b\"\narray(1) {\n  [0]=>\n  string(8) \"abstract\"\n}\nstring(1) \"c\"\narray(1) {\n  [0]=>\n  string(5) \"final\"\n}\nstring(14) \"x::__construct\"\narray(1) {\n  [0]=>\n  string(6) \"public\"\n}\nstring(13) \"x::__destruct\"\narray(1) {\n  [0]=>\n  string(6) \"public\"\n}\nstring(4) \"x::a\"\narray(1) {\n  [0]=>\n  string(7) \"private\"\n}\nstring(4) \"x::b\"\narray(2) {\n  [0]=>\n  string(7) \"private\"\n  [1]=>\n  string(6) \"static\"\n}\nstring(4) \"x::c\"\narray(1) {\n  [0]=>\n  string(9) \"protected\"\n}\nstring(4) \"x::d\"\narray(2) {\n  [0]=>\n  string(9) \"protected\"\n  [1]=>\n  string(6) \"static\"\n}\nstring(4) \"x::e\"\narray(1) {\n  [0]=>\n  string(6) \"public\"\n}\nstring(4) \"x::f\"\narray(2) {\n  [0]=>\n  string(6) \"public\"\n  [1]=>\n  string(6) \"static\"\n}\nstring(4) \"x::g\"\narray(2) {\n  [0]=>\n  string(5) \"final\"\n  [1]=>\n  string(6) \"public\"\n}\nstring(4) \"x::h\"\narray(1) {\n  [0]=>\n  string(6) \"public\"\n}\nstring(4) \"y::a\"\narray(2) {\n  [0]=>\n  string(8) \"abstract\"\n  [1]=>\n  string(6) \"public\"\n}\nstring(4) \"y::b\"\narray(2) {\n  [0]=>\n  string(8) \"abstract\"\n  [1]=>\n  string(9) \"protected\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getModifiers_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getmodifiers_basic() {
    let out = run_case(r#"<?php

class a {}
abstract class b {}
final class c {}
interface d {}
class e implements d {}
interface f extends d {}
class g extends b {}

function dump_modifiers($class) {
    $obj = new ReflectionClass($class);
    var_dump($obj->getModifiers());
}

dump_modifiers('a');
dump_modifiers('b');
dump_modifiers('c');
dump_modifiers('d');
dump_modifiers('e');
dump_modifiers('f');
dump_modifiers('g');

"#, &[], false);
    assert_bytes(&out, b"int(0)\nint(64)\nint(32)\nint(0)\nint(0)\nint(0)\nint(0)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getName_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getname_basic() {
    let out = run_case(r#"<?php
class TrickClass {
    function __toString() {
        //Return the name of another class
        return "Exception";
    }
}

$r1 = new ReflectionClass("stdClass");

$myInstance = new stdClass;
$r2 = new ReflectionClass($myInstance);

$r3 = new ReflectionClass("TrickClass");

var_dump($r1->getName(), $r2->getName(), $r3->getName());

"#, &[], false);
    assert_bytes(&out, b"string(8) \"stdClass\"\nstring(8) \"stdClass\"\nstring(10) \"TrickClass\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getName_error1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getname_error1() {
    let out = run_case(r#"<?php
ReflectionClass::getName();
"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught Error: Non-static method ReflectionClass::getName() cannot be called statically in %s:2\nStack trace:\n#0 {main}\n  thrown in %s on line 2\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getNamespaceName.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getnamespacename() {
    let out = run_case(r#"<?php
namespace A\B;
class Foo {
}

$function = new \ReflectionClass('stdClass');
var_dump($function->inNamespace());
var_dump($function->getName());
var_dump($function->getNamespaceName());
var_dump($function->getShortName());

$function = new \ReflectionClass('A\\B\\Foo');
var_dump($function->inNamespace());
var_dump($function->getName());
var_dump($function->getNamespaceName());
var_dump($function->getShortName());
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nstring(8) \"stdClass\"\nstring(0) \"\"\nstring(8) \"stdClass\"\nbool(true)\nstring(7) \"A\\B\\Foo\"\nstring(3) \"A\\B\"\nstring(3) \"Foo\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getParentClass.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getparentclass() {
    let out = run_case(r#"<?php

class Foo {}

class Bar extends Foo {}

$rc = new ReflectionClass("Bar");
$parent = $rc->getParentClass();
$grandParent = $parent->getParentClass();
var_dump($parent, $grandParent);
"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(3) \"Foo\"\n}\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getProperties_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getproperties_001() {
    let out = run_case(r#"<?php
class pubf {
    public $a;
    static public $s;
}
class subpubf extends pubf {
}

class protf {
    protected $a;
    static protected $s;
}
class subprotf extends protf {
}

class privf {
    private $a;
    static private $s;
}
class subprivf extends privf  {
}

$classes = array("pubf", "subpubf", "protf", "subprotf",
                 "privf", "subprivf");
foreach($classes as $class) {
    echo "Reflecting on class $class: \n";
    $rc = new ReflectionClass($class);
    var_dump($rc->getProperties());
}

"#, &[], false);
    assert_format_bytes(&out, b"Reflecting on class pubf: \narray(2) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"a\"\n    [\"class\"]=>\n    string(4) \"pubf\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(4) \"pubf\"\n  }\n}\nReflecting on class subpubf: \narray(2) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"a\"\n    [\"class\"]=>\n    string(4) \"pubf\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(4) \"pubf\"\n  }\n}\nReflecting on class protf: \narray(2) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"a\"\n    [\"class\"]=>\n    string(5) \"protf\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(5) \"protf\"\n  }\n}\nReflecting on class subprotf: \narray(2) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"a\"\n    [\"class\"]=>\n    string(5) \"protf\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(5) \"protf\"\n  }\n}\nReflecting on class privf: \narray(2) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"a\"\n    [\"class\"]=>\n    string(5) \"privf\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"s\"\n    [\"class\"]=>\n    string(5) \"privf\"\n  }\n}\nReflecting on class subprivf: \narray(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getProperties_003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getproperties_003() {
    let out = run_case(r#"<?php
class C {
    public  $pub1;
    public  $pub2;
    private  $priv1;
    private  $priv2;
    static public  $pubs;
    static public  $pubs2;
    static private  $privs1;
    static private  $privs2;
    public $hookNoVirt { set { $this->hookNoVirt = strtoupper($value); } }
    public $hookVirt { get { return 42; } }
}

$rc = new ReflectionClass("C");
$StaticFlag = ReflectionProperty::IS_STATIC;
$pubFlag =  ReflectionProperty::IS_PUBLIC;
$privFlag = ReflectionProperty::IS_PRIVATE;
$virtFlag = ReflectionProperty::IS_VIRTUAL;

echo "No properties:";
var_dump($rc->getProperties(0));

echo "Public properties:";
var_dump($rc->getProperties($pubFlag));

echo "Private properties:";
var_dump($rc->getProperties($privFlag));

echo "Public or static properties:";
var_dump($rc->getProperties($StaticFlag | $pubFlag));

echo "Private or static properties:";
var_dump($rc->getProperties($StaticFlag | $privFlag));

echo "Virtual properties:";
var_dump($rc->getProperties($virtFlag));
"#, &[], false);
    assert_format_bytes(&out, b"No properties:array(0) {\n}\nPublic properties:array(6) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(4) \"pub1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(4) \"pub2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [2]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(4) \"pubs\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [3]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"pubs2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [4]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(10) \"hookNoVirt\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [5]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(8) \"hookVirt\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n}\nPrivate properties:array(4) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"priv1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"priv2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [2]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privs1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [3]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privs2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n}\nPublic or static properties:array(8) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(4) \"pub1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(4) \"pub2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [2]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(4) \"pubs\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [3]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"pubs2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [4]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privs1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [5]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privs2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [6]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(10) \"hookNoVirt\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [7]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(8) \"hookVirt\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n}\nPrivate or static properties:array(6) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"priv1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"priv2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [2]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(4) \"pubs\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [3]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"pubs2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [4]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privs1\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n  [5]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(6) \"privs2\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n}\nVirtual properties:array(1) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(8) \"hookVirt\"\n    [\"class\"]=>\n    string(1) \"C\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getProperty_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getproperty_001() {
    let out = run_case(r#"<?php
class pubf {
    public $a;
    static public $s;
}
class subpubf extends pubf {
}

class protf {
    protected $a;
    static protected $s;
}
class subprotf extends protf {
}

class privf {
    private $a;
    static protected $s;
}
class subprivf extends privf  {
}

$classes = array("pubf", "subpubf", "protf", "subprotf",
                 "privf", "subprivf");
foreach($classes as $class) {
    echo "Reflecting on class $class: \n";
    $rc = new ReflectionClass($class);
    try {
        echo "  --> Check for s: ";
        var_dump($rc->getProperty("s"));
    } catch (exception $e) {
        echo $e->getMessage() . "\n";
    }
    try {
        echo "  --> Check for a: ";
        var_dump($rc->getProperty("a"));
    } catch (exception $e) {
        echo $e->getMessage() . "\n";
    }
    try {
        echo "  --> Check for A: ";
        var_dump($rc->getProperty("A"));
    } catch (exception $e) {
        echo $e->getMessage() . "\n";
    }
    try {
        echo "  --> Check for doesNotExist: ";
        var_dump($rc->getProperty("doesNotExist"));
    } catch (exception $e) {
        echo $e->getMessage() . "\n";
    }

}
"#, &[], false);
    assert_format_bytes(&out, b"Reflecting on class pubf: \n  --> Check for s: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for a: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"a\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for A: Property pubf::$A does not exist\n  --> Check for doesNotExist: Property pubf::$doesNotExist does not exist\nReflecting on class subpubf: \n  --> Check for s: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for a: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"a\"\n  [\"class\"]=>\n  string(4) \"pubf\"\n}\n  --> Check for A: Property subpubf::$A does not exist\n  --> Check for doesNotExist: Property subpubf::$doesNotExist does not exist\nReflecting on class protf: \n  --> Check for s: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for a: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"a\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for A: Property protf::$A does not exist\n  --> Check for doesNotExist: Property protf::$doesNotExist does not exist\nReflecting on class subprotf: \n  --> Check for s: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for a: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"a\"\n  [\"class\"]=>\n  string(5) \"protf\"\n}\n  --> Check for A: Property subprotf::$A does not exist\n  --> Check for doesNotExist: Property subprotf::$doesNotExist does not exist\nReflecting on class privf: \n  --> Check for s: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(5) \"privf\"\n}\n  --> Check for a: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"a\"\n  [\"class\"]=>\n  string(5) \"privf\"\n}\n  --> Check for A: Property privf::$A does not exist\n  --> Check for doesNotExist: Property privf::$doesNotExist does not exist\nReflecting on class subprivf: \n  --> Check for s: object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"s\"\n  [\"class\"]=>\n  string(5) \"privf\"\n}\n  --> Check for a: Property subprivf::$a does not exist\n  --> Check for A: Property subprivf::$A does not exist\n  --> Check for doesNotExist: Property subprivf::$doesNotExist does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getProperty_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getproperty_002() {
    let out = run_case(r#"<?php
class C {
    public $a;
}

$rc = new ReflectionClass("C");
echo "Check invalid params:\n";
try {
    var_dump($rc->getProperty());
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getProperty("a", "a"));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getProperty(null));
} catch (exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getProperty(1));
} catch (exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getProperty(1.5));
} catch (exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getProperty(true));
} catch (exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getProperty(array(1,2,3)));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getProperty(new C));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"Check invalid params:\nReflectionClass::getProperty() expects exactly 1 argument, 0 given\nReflectionClass::getProperty() expects exactly 1 argument, 2 given\n\nDeprecated: ReflectionClass::getProperty(): Passing null to parameter #1 ($name) of type string is deprecated in %s on line %d\nProperty C::$ does not exist\nProperty C::$1 does not exist\nProperty C::$1.5 does not exist\nProperty C::$1 does not exist\nReflectionClass::getProperty(): Argument #1 ($name) must be of type string, array given\nReflectionClass::getProperty(): Argument #1 ($name) must be of type string, C given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getProperty_003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getproperty_003() {
    let out = run_case(r#"<?php
class A {
    static public $pubC = "pubC in A";
    static protected $protC = "protC in A";
    static private $privC = "privC in A";

    static public $pubA = "pubA in A";
    static protected $protA = "protA in A";
    static private $privA = "privA in A";
}

class B extends A {
    static public $pubC = "pubC in B";
    static protected $protC = "protC in B";
    static private $privC = "privC in B";

    static public $pubB = "pubB in B";
    static protected $protB = "protB in B";
    static private $privB = "privB in B";
}

class C extends B {
    static public $pubC = "pubC in C";
    static protected $protC = "protC in C";
    static private $privC = "privC in C";
}

class X {
    static public $pubC = "pubC in X";
    static protected $protC = "protC in X";
    static private $privC = "privC in X";
}

$myC = new C;
$rc = new ReflectionClass("C");

function showInfo($name) {
    global $rc, $myC;
    echo "--- (Reflecting on $name) ---\n";
    try {
        $rp = $rc->getProperty($name);
    } catch (Exception $e) {
        echo $e->getMessage() . "\n";
        return;
    }

    var_dump($rp);
    var_dump($rp->getValue($myC));
}


showInfo("pubA");
showInfo("protA");
showInfo("privA");

showInfo("pubB");
showInfo("protB");
showInfo("privB");

showInfo("pubC");
showInfo("protC");
showInfo("privC");
showInfo("doesNotExist");

showInfo("A::pubC");
showInfo("A::protC");
showInfo("A::privC");

showInfo("B::pubC");
showInfo("B::protC");
showInfo("B::privC");

showInfo("c::pubC");
showInfo("c::PUBC");
showInfo("C::pubC");
showInfo("C::protC");
showInfo("C::privC");

showInfo("X::pubC");
showInfo("X::protC");
showInfo("X::privC");
showInfo("X::doesNotExist");

showInfo("doesNotexist::doesNotExist");

"#, &[], false);
    assert_format_bytes(&out, b"--- (Reflecting on pubA) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubA\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(9) \"pubA in A\"\n--- (Reflecting on protA) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protA\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(10) \"protA in A\"\n--- (Reflecting on privA) ---\nProperty C::$privA does not exist\n--- (Reflecting on pubB) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubB\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(9) \"pubB in B\"\n--- (Reflecting on protB) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protB\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(10) \"protB in B\"\n--- (Reflecting on privB) ---\nProperty C::$privB does not exist\n--- (Reflecting on pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(9) \"pubC in C\"\n--- (Reflecting on protC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(10) \"protC in C\"\n--- (Reflecting on privC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"privC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(10) \"privC in C\"\n--- (Reflecting on doesNotExist) ---\nProperty C::$doesNotExist does not exist\n--- (Reflecting on A::pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(9) \"pubC in A\"\n--- (Reflecting on A::protC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protC\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(10) \"protC in A\"\n--- (Reflecting on A::privC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"privC\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(10) \"privC in A\"\n--- (Reflecting on B::pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(9) \"pubC in B\"\n--- (Reflecting on B::protC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protC\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(10) \"protC in B\"\n--- (Reflecting on B::privC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"privC\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(10) \"privC in B\"\n--- (Reflecting on c::pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(9) \"pubC in C\"\n--- (Reflecting on c::PUBC) ---\nProperty C::$PUBC does not exist\n--- (Reflecting on C::pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(9) \"pubC in C\"\n--- (Reflecting on C::protC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(10) \"protC in C\"\n--- (Reflecting on C::privC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"privC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(10) \"privC in C\"\n--- (Reflecting on X::pubC) ---\nFully qualified property name X::$pubC does not specify a base class of C\n--- (Reflecting on X::protC) ---\nFully qualified property name X::$protC does not specify a base class of C\n--- (Reflecting on X::privC) ---\nFully qualified property name X::$privC does not specify a base class of C\n--- (Reflecting on X::doesNotExist) ---\nFully qualified property name X::$doesNotExist does not specify a base class of C\n--- (Reflecting on doesNotexist::doesNotExist) ---\nClass \"doesNotexist\" does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getProperty_004.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getproperty_004() {
    let out = run_case(r#"<?php
class A {
    public $pubC = "pubC in A";
    protected $protC = "protC in A";
    private $privC = "privC in A";

    public $pubA = "pubA in A";
    protected $protA = "protA in A";
    private $privA = "privA in A";
}

class B extends A {
    public $pubC = "pubC in B";
    protected $protC = "protC in B";
    private $privC = "privC in B";

    public $pubB = "pubB in B";
    protected $protB = "protB in B";
    private $privB = "privB in B";
}

class C extends B {
    public $pubC = "pubC in C";
    protected $protC = "protC in C";
    private $privC = "privC in C";
}

class X {
    public $pubC = "pubC in X";
    protected $protC = "protC in X";
    private $privC = "privC in X";
}

$myC = new C;
$rc = new ReflectionClass("C");

function showInfo($name) {
    global $rc, $myC;
    echo "--- (Reflecting on $name) ---\n";
    try {
        $rp = $rc->getProperty($name);
    } catch (Exception $e) {
        echo $e->getMessage() . "\n";
        return;
    }
    try {
        var_dump($rp);
        var_dump($rp->getValue($myC));
    } catch (Exception $e) {
        echo $e->getMessage() . "\n";
        return;
    }
}


showInfo("pubA");
showInfo("protA");
showInfo("privA");

showInfo("pubB");
showInfo("protB");
showInfo("privB");

showInfo("pubC");
showInfo("protC");
showInfo("privC");
showInfo("doesNotExist");

showInfo("A::pubC");
showInfo("A::protC");
showInfo("A::privC");

showInfo("B::pubC");
showInfo("B::protC");
showInfo("B::privC");

showInfo("c::pubC");
showInfo("c::PUBC");
showInfo("C::pubC");
showInfo("C::protC");
showInfo("C::privC");

showInfo("X::pubC");
showInfo("X::protC");
showInfo("X::privC");
showInfo("X::doesNotExist");

showInfo("doesNotexist::doesNotExist");

"#, &[], false);
    assert_format_bytes(&out, b"--- (Reflecting on pubA) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubA\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(9) \"pubA in A\"\n--- (Reflecting on protA) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protA\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(10) \"protA in A\"\n--- (Reflecting on privA) ---\nProperty C::$privA does not exist\n--- (Reflecting on pubB) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubB\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(9) \"pubB in B\"\n--- (Reflecting on protB) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protB\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(10) \"protB in B\"\n--- (Reflecting on privB) ---\nProperty C::$privB does not exist\n--- (Reflecting on pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(9) \"pubC in C\"\n--- (Reflecting on protC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(10) \"protC in C\"\n--- (Reflecting on privC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"privC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(10) \"privC in C\"\n--- (Reflecting on doesNotExist) ---\nProperty C::$doesNotExist does not exist\n--- (Reflecting on A::pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(9) \"pubC in C\"\n--- (Reflecting on A::protC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protC\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(10) \"protC in C\"\n--- (Reflecting on A::privC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"privC\"\n  [\"class\"]=>\n  string(1) \"A\"\n}\nstring(10) \"privC in A\"\n--- (Reflecting on B::pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(9) \"pubC in C\"\n--- (Reflecting on B::protC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protC\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(10) \"protC in C\"\n--- (Reflecting on B::privC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"privC\"\n  [\"class\"]=>\n  string(1) \"B\"\n}\nstring(10) \"privC in B\"\n--- (Reflecting on c::pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(9) \"pubC in C\"\n--- (Reflecting on c::PUBC) ---\nProperty C::$PUBC does not exist\n--- (Reflecting on C::pubC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"pubC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(9) \"pubC in C\"\n--- (Reflecting on C::protC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"protC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(10) \"protC in C\"\n--- (Reflecting on C::privC) ---\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(5) \"privC\"\n  [\"class\"]=>\n  string(1) \"C\"\n}\nstring(10) \"privC in C\"\n--- (Reflecting on X::pubC) ---\nFully qualified property name X::$pubC does not specify a base class of C\n--- (Reflecting on X::protC) ---\nFully qualified property name X::$protC does not specify a base class of C\n--- (Reflecting on X::privC) ---\nFully qualified property name X::$privC does not specify a base class of C\n--- (Reflecting on X::doesNotExist) ---\nFully qualified property name X::$doesNotExist does not specify a base class of C\n--- (Reflecting on doesNotexist::doesNotExist) ---\nClass \"doesNotexist\" does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getProperty_anonymous_class.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getproperty_anonymous_class() {
    let out = run_case(r#"<?php

$obj = new class {
    public $p = 42;
};

$reflector = new ReflectionClass($obj);
$name = $reflector->getName();
var_dump(str_contains($name, "\0"));

$p = $reflector->getProperty($name . '::p');
var_dump($p->getName(), $p->getValue($obj));

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nstring(1) \"p\"\nint(42)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getReflectionConstant.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getreflectionconstant() {
    let out = run_case(r#"<?php
$refleClass = new ReflectionClass(ReflectionClass::class);
var_dump(gettype($refleClass->getReflectionConstant('IS_IMPLICIT_ABSTRACT')));
var_dump($refleClass->getReflectionConstant('FOO_BAR'));
"#, &[], false);
    assert_bytes(&out, b"string(6) \"object\"\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getReflectionConstants_filter.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getreflectionconstants_filter() {
    let out = run_case(r#"<?php
class A {
    public const PUBLIC_CONST = 'BAR';
    public const ANOTHER_PUBLIC_CONST = 'BAZ';
    protected const PROTECTED_CONST = 'FOO';
    private const PRIVATE_CONST = 'QUOZ';
}

class B {
  public const PUBLIC_CONST = 'BAR';
  protected const ANOTHER_PROTECTED_CONST = 'BAZ';
  protected const PROTECTED_CONST = 'FOO';
  private const PRIVATE_CONST = 'QUOZ';
}

class C {
  public const PUBLIC_CONST = 'BAR';
  protected const PROTECTED_CONST = 'FOO';
  private const PRIVATE_CONST = 'QUOZ';
  private const ANOTHER_PRIVATE_CONST = 'BAZ';
}

$reflectionClassA = new ReflectionClass(A::class);
var_dump($reflectionClassA->getReflectionConstants(ReflectionClassConstant::IS_PUBLIC));

$reflectionClassB = new ReflectionClass(B::class);
var_dump($reflectionClassB->getReflectionConstants(ReflectionClassConstant::IS_PROTECTED));

$reflectionClassC = new ReflectionClass(C::class);
var_dump($reflectionClassC->getReflectionConstants(ReflectionClassConstant::IS_PRIVATE));
"#, &[], false);
    assert_format_bytes(&out, b"array(2) {\n  [0]=>\n  object(ReflectionClassConstant)#%d (%d) {\n    [\"name\"]=>\n    string(%d) \"PUBLIC_CONST\"\n    [\"class\"]=>\n    string(%d) \"A\"\n  }\n  [1]=>\n  object(ReflectionClassConstant)#%d (%d) {\n    [\"name\"]=>\n    string(%d) \"ANOTHER_PUBLIC_CONST\"\n    [\"class\"]=>\n    string(%d) \"A\"\n  }\n}\narray(2) {\n  [0]=>\n  object(ReflectionClassConstant)#%d (%d) {\n    [\"name\"]=>\n    string(%d) \"ANOTHER_PROTECTED_CONST\"\n    [\"class\"]=>\n    string(%d) \"B\"\n  }\n  [1]=>\n  object(ReflectionClassConstant)#%d (%d) {\n    [\"name\"]=>\n    string(%d) \"PROTECTED_CONST\"\n    [\"class\"]=>\n    string(%d) \"B\"\n  }\n}\narray(2) {\n  [0]=>\n  object(ReflectionClassConstant)#%d (%d) {\n    [\"name\"]=>\n    string(%d) \"PRIVATE_CONST\"\n    [\"class\"]=>\n    string(%d) \"C\"\n  }\n  [1]=>\n  object(ReflectionClassConstant)#%d (%d) {\n    [\"name\"]=>\n    string(%d) \"ANOTHER_PRIVATE_CONST\"\n    [\"class\"]=>\n    string(%d) \"C\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getStaticPropertyValue_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getstaticpropertyvalue_001() {
    let out = run_case(r#"<?php
class A {
    static private $privateOverridden = "original private";
    static protected $protectedOverridden = "original protected";
    static public $publicOverridden = "original public";
}

class B extends A {
    static private $privateOverridden = "changed private";
    static protected $protectedOverridden = "changed protected";
    static public $publicOverridden = "changed public";
}

echo "Retrieving static values from A:\n";
$rcA = new ReflectionClass('A');
var_dump($rcA->getStaticPropertyValue("privateDoesNotExist", "default value"));
var_dump($rcA->getStaticPropertyValue("privateOverridden"));
var_dump($rcA->getStaticPropertyValue("protectedDoesNotExist", "default value"));
var_dump($rcA->getStaticPropertyValue("protectedOverridden"));
var_dump($rcA->getStaticPropertyValue("publicOverridden"));

echo "\nRetrieving static values from B:\n";
$rcB = new ReflectionClass('B');
var_dump($rcB->getStaticPropertyValue("privateOverridden"));
var_dump($rcB->getStaticPropertyValue("protectedOverridden"));
var_dump($rcB->getStaticPropertyValue("publicOverridden"));

echo "\nRetrieving non-existent values from A with no default value:\n";
try {
    var_dump($rcA->getStaticPropertyValue("protectedDoesNotExist"));
    echo "you should not see this";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    var_dump($rcA->getStaticPropertyValue("privateDoesNotExist"));
    echo "you should not see this";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Retrieving static values from A:\nstring(13) \"default value\"\nstring(16) \"original private\"\nstring(13) \"default value\"\nstring(18) \"original protected\"\nstring(15) \"original public\"\n\nRetrieving static values from B:\nstring(15) \"changed private\"\nstring(17) \"changed protected\"\nstring(14) \"changed public\"\n\nRetrieving non-existent values from A with no default value:\nProperty A::$protectedDoesNotExist does not exist\nProperty A::$privateDoesNotExist does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_getStaticPropertyValue_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_getstaticpropertyvalue_002() {
    let out = run_case(r#"<?php
class C {
    public static $x;
}

$rc = new ReflectionClass('C');
try {
    var_dump($rc->getStaticPropertyValue("x", "default value", 'blah'));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getStaticPropertyValue());
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getStaticPropertyValue(null));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getStaticPropertyValue(1.5, 'def'));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->getStaticPropertyValue(array(1,2,3)));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}


"#, &[], false);
    assert_format_bytes(&out, b"ReflectionClass::getStaticPropertyValue() expects at most 2 arguments, 3 given\nReflectionClass::getStaticPropertyValue() expects at least 1 argument, 0 given\n\nDeprecated: ReflectionClass::getStaticPropertyValue(): Passing null to parameter #1 ($name) of type string is deprecated in %s on line %d\nProperty C::$ does not exist\nstring(3) \"def\"\nReflectionClass::getStaticPropertyValue(): Argument #1 ($name) must be of type string, array given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_hasConstant_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_hasconstant_001() {
    let out = run_case(r#"<?php
class C {
    const myConst = 1;
}

class D extends C {
}


$rc = new ReflectionClass("C");
echo "Check existing constant: ";
var_dump($rc->hasConstant("myConst"));
echo "Check existing constant, different case: ";
var_dump($rc->hasConstant("MyCoNsT"));
echo "Check absent constant: ";
var_dump($rc->hasConstant("doesNotExist"));


$rd = new ReflectionClass("D");
echo "Check inherited constant: ";
var_dump($rd->hasConstant("myConst"));
echo "Check absent constant: ";
var_dump($rd->hasConstant("doesNotExist"));
"#, &[], false);
    assert_bytes(&out, b"Check existing constant: bool(true)\nCheck existing constant, different case: bool(false)\nCheck absent constant: bool(false)\nCheck inherited constant: bool(true)\nCheck absent constant: bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_hasConstant_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_hasconstant_002() {
    let out = run_case(r#"<?php
class C {
    const myConst = 1;
}

$rc = new ReflectionClass("C");
echo "Check invalid params:\n";
var_dump($rc->hasConstant(1));
var_dump($rc->hasConstant(1.5));
var_dump($rc->hasConstant(true));
"#, &[], false);
    assert_bytes(&out, b"Check invalid params:\nbool(false)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_hasConstant_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_hasconstant_basic() {
    let out = run_case(r#"<?php
//New instance of class C - defined below
$rc = new ReflectionClass("C");

//Check if C has constant foo
var_dump($rc->hasConstant('foo'));

//C should not have constant bar
var_dump($rc->hasConstant('bar'));

Class C {
  const foo=1;
}
"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_hasMethod_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_hasmethod_001() {
    let out = run_case(r#"<?php
class pubf {
    public function f() {}
    static public function s() {}
}
class subpubf extends pubf {
}

class protf {
    protected function f() {}
    static protected function s() {}
}
class subprotf extends protf {
}

class privf {
    private function f() {}
    static private function s() {}
}
class subprivf extends privf  {
}

$classes = array("pubf", "subpubf", "protf", "subprotf",
                 "privf", "subprivf");
foreach($classes as $class) {
    echo "Reflecting on class $class: \n";
    $rc = new ReflectionClass($class);
    echo "  --> Check for f(): ";
    var_dump($rc->hasMethod("f"));
    echo "  --> Check for s(): ";
    var_dump($rc->hasMethod("s"));
    echo "  --> Check for F(): ";
    var_dump($rc->hasMethod("F"));
    echo "  --> Check for doesNotExist(): ";
    var_dump($rc->hasMethod("doesNotExist"));
}
"#, &[], false);
    assert_bytes(&out, b"Reflecting on class pubf: \n  --> Check for f(): bool(true)\n  --> Check for s(): bool(true)\n  --> Check for F(): bool(true)\n  --> Check for doesNotExist(): bool(false)\nReflecting on class subpubf: \n  --> Check for f(): bool(true)\n  --> Check for s(): bool(true)\n  --> Check for F(): bool(true)\n  --> Check for doesNotExist(): bool(false)\nReflecting on class protf: \n  --> Check for f(): bool(true)\n  --> Check for s(): bool(true)\n  --> Check for F(): bool(true)\n  --> Check for doesNotExist(): bool(false)\nReflecting on class subprotf: \n  --> Check for f(): bool(true)\n  --> Check for s(): bool(true)\n  --> Check for F(): bool(true)\n  --> Check for doesNotExist(): bool(false)\nReflecting on class privf: \n  --> Check for f(): bool(true)\n  --> Check for s(): bool(true)\n  --> Check for F(): bool(true)\n  --> Check for doesNotExist(): bool(false)\nReflecting on class subprivf: \n  --> Check for f(): bool(true)\n  --> Check for s(): bool(true)\n  --> Check for F(): bool(true)\n  --> Check for doesNotExist(): bool(false)\n  \n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_hasMethod_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_hasmethod_002() {
    let out = run_case(r#"<?php
class C {
    function f() {}
}

$rc = new ReflectionClass("C");
echo "Check invalid params:\n";
var_dump($rc->hasMethod(1));
var_dump($rc->hasMethod(1.5));
var_dump($rc->hasMethod(true));
"#, &[], false);
    assert_bytes(&out, b"Check invalid params:\nbool(false)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_hasMethod_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_hasmethod_basic() {
    let out = run_case(r#"<?php
//New instance of class C - defined below
$rc = new ReflectionClass("C");

//Check if C has public method publicFoo
var_dump($rc->hasMethod('publicFoo'));

//Check if C has protected method protectedFoo
var_dump($rc->hasMethod('protectedFoo'));

//Check if C has private method privateFoo
var_dump($rc->hasMethod('privateFoo'));

//Check if C has static method staticFoo
var_dump($rc->hasMethod('staticFoo'));

//C should not have method bar
var_dump($rc->hasMethod('bar'));

//Method names are case insensitive
var_dump($rc->hasMethod('PUBLICfOO'));

Class C {
  public function publicFoo()
  {
    return true;
  }

  protected function protectedFoo()
  {
    return true;
  }

  private function privateFoo()
  {
    return true;
  }

  static function staticFoo()
  {
    return true;
  }
}
"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_hasProperty_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_hasproperty_001() {
    let out = run_case(r#"<?php
class pubf {
    public $a;
    static public $s;
}
class subpubf extends pubf {
}

class protf {
    protected $a;
    static protected $s;
}
class subprotf extends protf {
}

class privf {
    private $a;
    static protected $s;
}
class subprivf extends privf  {
}

$classes = array("pubf", "subpubf", "protf", "subprotf",
                 "privf", "subprivf");
foreach($classes as $class) {
    echo "Reflecting on class $class: \n";
    $rc = new ReflectionClass($class);
    echo "  --> Check for s: ";
    var_dump($rc->hasProperty("s"));
    echo "  --> Check for a: ";
    var_dump($rc->hasProperty("a"));
    echo "  --> Check for A: ";
    var_dump($rc->hasProperty("A"));
    echo "  --> Check for doesNotExist: ";
    var_dump($rc->hasProperty("doesNotExist"));
}
"#, &[], false);
    assert_bytes(&out, b"Reflecting on class pubf: \n  --> Check for s: bool(true)\n  --> Check for a: bool(true)\n  --> Check for A: bool(false)\n  --> Check for doesNotExist: bool(false)\nReflecting on class subpubf: \n  --> Check for s: bool(true)\n  --> Check for a: bool(true)\n  --> Check for A: bool(false)\n  --> Check for doesNotExist: bool(false)\nReflecting on class protf: \n  --> Check for s: bool(true)\n  --> Check for a: bool(true)\n  --> Check for A: bool(false)\n  --> Check for doesNotExist: bool(false)\nReflecting on class subprotf: \n  --> Check for s: bool(true)\n  --> Check for a: bool(true)\n  --> Check for A: bool(false)\n  --> Check for doesNotExist: bool(false)\nReflecting on class privf: \n  --> Check for s: bool(true)\n  --> Check for a: bool(true)\n  --> Check for A: bool(false)\n  --> Check for doesNotExist: bool(false)\nReflecting on class subprivf: \n  --> Check for s: bool(true)\n  --> Check for a: bool(false)\n  --> Check for A: bool(false)\n  --> Check for doesNotExist: bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_hasProperty_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_hasproperty_002() {
    let out = run_case(r#"<?php
class C {
    public $a;
}

$rc = new ReflectionClass("C");
echo "Check invalid params:\n";
var_dump($rc->hasProperty(1));
var_dump($rc->hasProperty(1.5));
var_dump($rc->hasProperty(true));
"#, &[], false);
    assert_bytes(&out, b"Check invalid params:\nbool(false)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_hasProperty_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_hasproperty_basic() {
    let out = run_case(r#"<?php
//New instance of class C - defined below
$rc = new ReflectionClass("C");

//Check if C has public property publicFoo
var_dump($rc->hasProperty('publicFoo'));

//Check if C has protected property protectedFoo
var_dump($rc->hasProperty('protectedFoo'));

//Check if C has private property privateFoo
var_dump($rc->hasProperty('privateFoo'));

//Check if C has static property staticFoo
var_dump($rc->hasProperty('staticFoo'));

//C should not have property bar
var_dump($rc->hasProperty('bar'));

Class C {
  public $publicFoo;
  protected $protectedFoo;
  private $privateFoo;
  public static $staticFoo;
}
"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_implementsInterface_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_implementsinterface_001() {
    let out = run_case(r#"<?php
interface I1 {}
class A implements I1 {}
class B extends A {}

interface I2 extends I1 {}
class C implements I2 {}

$classNames = array('A', 'B', 'C', 'I1', 'I2');

foreach ($classNames as $className) {
    $rcs[$className] = new ReflectionClass($className);
}

foreach ($rcs as $childName => $child) {
    foreach ($rcs as $parentName => $parent) {
        echo "Does " . $childName . " implement " . $parentName . "?\n";
        echo "   - Using object argument: ";
        try {
            var_dump($child->implementsInterface($parent));
        } catch (Exception|TypeError $e) {
            echo $e->getMessage() . "\n";
        }
        echo "   - Using string argument: ";
        try {
            var_dump($child->implementsInterface($parentName));
        } catch (Exception|TypeError $e) {
            echo $e->getMessage() . "\n";
        }
    }
}



echo "\n\nTest bad arguments:\n";
try {
    $rcs['A']->implementsInterface();
} catch (ArgumentCountError $e) {
    echo $e->getMessage() . "\n";
}
try {
    $rcs['A']->implementsInterface('C', 'C');
} catch (ArgumentCountError $e) {
    echo $e->getMessage() . "\n";
}
try {
    $rcs['A']->implementsInterface(null);
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}
try {
    $rcs['A']->implementsInterface('ThisClassDoesNotExist');
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}
try {
    $rcs['A']->implementsInterface(2);
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"Does A implement A?\n   - Using object argument: A is not an interface\n   - Using string argument: A is not an interface\nDoes A implement B?\n   - Using object argument: B is not an interface\n   - Using string argument: B is not an interface\nDoes A implement C?\n   - Using object argument: C is not an interface\n   - Using string argument: C is not an interface\nDoes A implement I1?\n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nDoes A implement I2?\n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nDoes B implement A?\n   - Using object argument: A is not an interface\n   - Using string argument: A is not an interface\nDoes B implement B?\n   - Using object argument: B is not an interface\n   - Using string argument: B is not an interface\nDoes B implement C?\n   - Using object argument: C is not an interface\n   - Using string argument: C is not an interface\nDoes B implement I1?\n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nDoes B implement I2?\n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nDoes C implement A?\n   - Using object argument: A is not an interface\n   - Using string argument: A is not an interface\nDoes C implement B?\n   - Using object argument: B is not an interface\n   - Using string argument: B is not an interface\nDoes C implement C?\n   - Using object argument: C is not an interface\n   - Using string argument: C is not an interface\nDoes C implement I1?\n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nDoes C implement I2?\n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nDoes I1 implement A?\n   - Using object argument: A is not an interface\n   - Using string argument: A is not an interface\nDoes I1 implement B?\n   - Using object argument: B is not an interface\n   - Using string argument: B is not an interface\nDoes I1 implement C?\n   - Using object argument: C is not an interface\n   - Using string argument: C is not an interface\nDoes I1 implement I1?\n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nDoes I1 implement I2?\n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nDoes I2 implement A?\n   - Using object argument: A is not an interface\n   - Using string argument: A is not an interface\nDoes I2 implement B?\n   - Using object argument: B is not an interface\n   - Using string argument: B is not an interface\nDoes I2 implement C?\n   - Using object argument: C is not an interface\n   - Using string argument: C is not an interface\nDoes I2 implement I1?\n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nDoes I2 implement I2?\n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\n\n\nTest bad arguments:\nReflectionClass::implementsInterface() expects exactly 1 argument, 0 given\nReflectionClass::implementsInterface() expects exactly 1 argument, 2 given\n\nDeprecated: ReflectionClass::implementsInterface(): Passing null to parameter #1 ($interface) of type ReflectionClass|string is deprecated in %s on line %d\nInterface \"\" does not exist\nInterface \"ThisClassDoesNotExist\" does not exist\nInterface \"2\" does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isAbstract_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isabstract_basic() {
    let out = run_case(r#"<?php

class TestClass {}
abstract class TestAbstractClass {}

$testClass = new ReflectionClass('TestClass');
$abstractClass = new ReflectionClass('TestAbstractClass');

var_dump($testClass->isAbstract());
var_dump($abstractClass->isAbstract());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isAnonymous.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isanonymous() {
    let out = run_case(r#"<?php

class TestClass {}

$declaredClass = new ReflectionClass('TestClass');
$anonymousClass = new ReflectionClass(new class {});

var_dump($declaredClass->isAnonymous());
var_dump($anonymousClass->isAnonymous());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isArray.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isarray() {
    let out = run_case(r#"<?php

function testReflectionIsArray(array $a, ?array $b, iterable $c, array|string $d) {}

$reflection = new ReflectionFunction('testReflectionIsArray');

foreach ($reflection->getParameters() as $parameter) {
    var_dump($parameter->isArray());
}
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(true)\n\nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(true)\n\nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\n\nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isCloneable_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_iscloneable_001() {
    let out = run_case(r#"<?php

class foo {
}
$foo = new foo;

print "User class\n";
$obj = new ReflectionClass($foo);
var_dump($obj->isCloneable());
$obj = new ReflectionObject($foo);
var_dump($obj->isCloneable());
$h = clone $foo;

class bar {
    private function __clone() {
    }
}
$bar = new bar;
print "User class - private __clone\n";
$obj = new ReflectionClass($bar);
var_dump($obj->isCloneable());
$obj = new ReflectionObject($bar);
var_dump($obj->isCloneable());
$h = clone $foo;

print "Closure\n";
$closure = function () { };
$obj = new ReflectionClass($closure);
var_dump($obj->isCloneable());
$obj = new ReflectionObject($closure);
var_dump($obj->isCloneable());
$h = clone $closure;

print "Internal class - SimpleXMLElement\n";
$obj = new ReflectionClass('simplexmlelement');
var_dump($obj->isCloneable());
$obj = new ReflectionObject(new simplexmlelement('<test></test>'));
var_dump($obj->isCloneable());
$h = clone new simplexmlelement('<test></test>');

print "Internal class - XMLWriter\n";
$obj = new ReflectionClass('xmlwriter');
var_dump($obj->isCloneable());
$obj = new ReflectionObject(new XMLWriter);
var_dump($obj->isCloneable());
try {
    $h = clone new xmlwriter;
} catch (Throwable $e) {
    echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}

"#, &[], false);
    assert_bytes(&out, b"User class\nbool(true)\nbool(true)\nUser class - private __clone\nbool(false)\nbool(false)\nClosure\nbool(true)\nbool(true)\nInternal class - SimpleXMLElement\nbool(true)\nbool(true)\nInternal class - XMLWriter\nbool(false)\nbool(false)\nError: Trying to clone an uncloneable object of class XMLWriter\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isCloneable_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_iscloneable_002() {
    let out = run_case(r#"<?php

trait foo {
}
$obj = new ReflectionClass('foo');
var_dump($obj->isCloneable());

abstract class bar {
}
$obj = new ReflectionClass('bar');
var_dump($obj->isCloneable());

interface baz {
}
$obj = new ReflectionClass('baz');
var_dump($obj->isCloneable());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isEnum.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isenum() {
    let out = run_case(r#"<?php

class Foo {}
enum Bar {
    case Baz;
}

$fooReflection = new ReflectionClass(Foo::class);
$barReflection = new ReflectionClass(Bar::class);

var_dump($fooReflection->isEnum());
var_dump($barReflection->isEnum());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isFinal_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isfinal_basic() {
    let out = run_case(r#"<?php

class TestClass {}
final class TestFinalClass {}

$normalClass = new ReflectionClass('TestClass');
$finalClass = new ReflectionClass('TestFinalClass');

var_dump($normalClass->isFinal());
var_dump($finalClass->isFinal());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isInstance_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isinstance_basic() {
    let out = run_case(r#"<?php
class A {}
class B extends A {}

interface I {}
class C implements I {}

class X {}

$classes = array("A", "B", "C", "I", "X");

$instances = array(	"myA" => new A,
                    "myB" => new B,
                    "myC" => new C,
                    "myX" => new X );

foreach ($classes as $class) {
    $rc = new ReflectionClass($class);

    foreach ($instances as $name => $instance) {
        echo "is $name a $class? ";
        var_dump($rc->isInstance($instance));
    }

}

"#, &[], false);
    assert_bytes(&out, b"is myA a A? bool(true)\nis myB a A? bool(true)\nis myC a A? bool(false)\nis myX a A? bool(false)\nis myA a B? bool(false)\nis myB a B? bool(true)\nis myC a B? bool(false)\nis myX a B? bool(false)\nis myA a C? bool(false)\nis myB a C? bool(false)\nis myC a C? bool(true)\nis myX a C? bool(false)\nis myA a I? bool(false)\nis myB a I? bool(false)\nis myC a I? bool(true)\nis myX a I? bool(false)\nis myA a X? bool(false)\nis myB a X? bool(false)\nis myC a X? bool(false)\nis myX a X? bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isInstantiable_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isinstantiable_basic() {
    let out = run_case(r#"<?php
class C {
}

interface iface {
    function f1();
}

class ifaceImpl implements iface {
    function f1() {}
}

abstract class abstractClass {
    function f1() {}
    abstract function f2();
}

class D extends abstractClass {
    function f2() {}
}

$classes = array("C", "iface", "ifaceImpl", "abstractClass", "D");

foreach($classes  as $class ) {
    $reflectionClass = new ReflectionClass($class);
    echo "Is $class instantiable?  ";
    var_dump($reflectionClass->IsInstantiable());

}

"#, &[], false);
    assert_bytes(&out, b"Is C instantiable?  bool(true)\nIs iface instantiable?  bool(false)\nIs ifaceImpl instantiable?  bool(true)\nIs abstractClass instantiable?  bool(false)\nIs D instantiable?  bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isInstantiable_variation.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isinstantiable_variation() {
    let out = run_case(r#"<?php
class noCtor {
}

class publicCtorNew {
    public function __construct() {}
}

class protectedCtorNew {
    protected function __construct() {}
}

class privateCtorNew {
    private function __construct() {}
}

$classes = array("noCtor", "publicCtorNew", "protectedCtorNew", "privateCtorNew");
foreach ($classes as $class) {
    $reflectionClass = new ReflectionClass($class);
    echo "Is $class instantiable?  ";
    var_dump($reflectionClass->IsInstantiable());
}

"#, &[], false);
    assert_bytes(&out, b"Is noCtor instantiable?  bool(true)\nIs publicCtorNew instantiable?  bool(true)\nIs protectedCtorNew instantiable?  bool(false)\nIs privateCtorNew instantiable?  bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isInterface_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isinterface_basic() {
    let out = run_case(r#"<?php

interface TestInterface {}
class TestClass {}
interface DerivedInterface extends TestInterface {}

$reflectionClass = new ReflectionClass('TestInterface');
$reflectionClass2 = new ReflectionClass('TestClass');
$reflectionClass3 = new ReflectionClass('DerivedInterface');

var_dump($reflectionClass->isInterface());
var_dump($reflectionClass2->isInterface());
var_dump($reflectionClass3->isInterface());

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isInternal_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isinternal_basic() {
    let out = run_case(r#"<?php
class C {
}

$r1 = new ReflectionClass("stdClass");
$r2 = new ReflectionClass("ReflectionClass");
$r3 = new ReflectionClass("ReflectionProperty");
$r4 = new ReflectionClass("Exception");
$r5 = new ReflectionClass("C");

var_dump($r1->isInternal(), $r2->isInternal(), $r3->isInternal(),
         $r4->isInternal(), $r5->isInternal());
"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isIterable_gh20217.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isiterable_gh20217() {
    let out = run_case(r#"<?php

class ClassWithPropertyHooks
{
    public string $name {
        get => 'virtual';
    }
}

class IterableClassWithPropertyHooks implements IteratorAggregate
{
    public string $name {
        get => 'virtual';
    }

    public function getIterator(): Traversable
    {
        return new ArrayIterator([]);
    }
}

$classes = [
    'ClassWithPropertyHooks' => false,
    'IterableClassWithPropertyHooks' => true,
];

foreach ($classes as $className => $expected) {
    $status = (new ReflectionClass($className)->isIterable() === $expected) ? 'PASS' : 'FAIL';
    echo "$className: $status\n";
}

"#, &[], false);
    assert_bytes(&out, b"ClassWithPropertyHooks: PASS\nIterableClassWithPropertyHooks: PASS\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isIterateable_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isiterateable_001() {
    let out = run_case(r#"<?php
Interface ExtendsIterator extends Iterator {
}
Interface ExtendsIteratorAggregate extends IteratorAggregate {
}
Class IteratorImpl implements Iterator {
    public function next(): void {}
    public function key(): mixed {}
    public function rewind(): void {}
    public function current(): mixed {}
    public function valid(): bool {}
}
Class IteratorAggregateImpl implements IteratorAggregate {
    public function getIterator(): Traversable {}
}
Class ExtendsIteratorImpl extends IteratorImpl {
}
Class ExtendsIteratorAggregateImpl extends IteratorAggregateImpl {
}
Class A {
}

$classes = array('Traversable', 'Iterator', 'IteratorAggregate', 'ExtendsIterator', 'ExtendsIteratorAggregate',
      'IteratorImpl', 'IteratorAggregateImpl', 'ExtendsIteratorImpl', 'ExtendsIteratorAggregateImpl', 'A');

foreach($classes as $class) {
    $rc = new ReflectionClass($class);
    echo "Is $class iterable? ";
    var_dump($rc->isIterateable());
}

echo "\nTest static invocation:\n";
ReflectionClass::isIterateable();

"#, &[], false);
    assert_format_bytes(&out, b"Is Traversable iterable? bool(false)\nIs Iterator iterable? bool(false)\nIs IteratorAggregate iterable? bool(false)\nIs ExtendsIterator iterable? bool(false)\nIs ExtendsIteratorAggregate iterable? bool(false)\nIs IteratorImpl iterable? bool(true)\nIs IteratorAggregateImpl iterable? bool(true)\nIs ExtendsIteratorImpl iterable? bool(true)\nIs ExtendsIteratorAggregateImpl iterable? bool(true)\nIs A iterable? bool(false)\n\nTest static invocation:\n\nFatal error: Uncaught Error: Non-static method ReflectionClass::isIterateable() cannot be called statically in %s:%d\nStack trace:\n#0 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isIterateable_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isiterateable_basic() {
    let out = run_case(r#"<?php

class IteratorClass implements Iterator {
    public function __construct() { }
    public function key(): mixed {}
    public function current(): mixed {}
    function next(): void {}
    function valid(): bool {}
    function rewind(): void {}
}
class DerivedClass extends IteratorClass {}
class NonIterator {}

function dump_iterateable($class) {
    $reflection = new ReflectionClass($class);
    var_dump($reflection->isIterateable());
}

$classes = array("ArrayObject", "IteratorClass", "DerivedClass", "NonIterator");
foreach ($classes as $class) {
    echo "Is $class iterateable? ";
    dump_iterateable($class);
}
"#, &[], false);
    assert_bytes(&out, b"Is ArrayObject iterateable? bool(true)\nIs IteratorClass iterateable? bool(true)\nIs DerivedClass iterateable? bool(true)\nIs NonIterator iterateable? bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isIterateable_variation1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isiterateable_variation1() {
    let out = run_case(r#"<?php

class BasicClass {}

function dump_iterateable($obj)
{
    $reflection = new ReflectionClass($obj);
    var_dump($reflection->isIterateable());
}

$basicClass = new BasicClass();
$stdClass = new StdClass();

dump_iterateable($basicClass);
dump_iterateable($stdClass);

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isSubclassOf_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_issubclassof_002() {
    let out = run_case(r#"<?php
class A {}
$rc = new ReflectionClass('A');

echo "\n\nTest bad arguments:\n";
try {
    $rc->isSubclassOf();
} catch (ArgumentCountError $e) {
    echo $e->getMessage() . "\n";
}
try {
    $rc->isSubclassOf('C', 'C');
} catch (ArgumentCountError $e) {
    echo $e->getMessage() . "\n";
}
try {
    $rc->isSubclassOf(null);
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}
try {
    $rc->isSubclassOf('ThisClassDoesNotExist');
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}
try {
    $rc->isSubclassOf(2);
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"Test bad arguments:\nReflectionClass::isSubclassOf() expects exactly 1 argument, 0 given\nReflectionClass::isSubclassOf() expects exactly 1 argument, 2 given\n\nDeprecated: ReflectionClass::isSubclassOf(): Passing null to parameter #1 ($class) of type ReflectionClass|string is deprecated in %s on line %d\nClass \"\" does not exist\nClass \"ThisClassDoesNotExist\" does not exist\nClass \"2\" does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isSubclassOf_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_issubclassof_basic() {
    let out = run_case(r#"<?php
class A {}
class B extends A {}
class C extends B {}

interface I {}
class X implements I {}

$classNames = array('A', 'B', 'C', 'I', 'X');

foreach ($classNames as $className) {
    $rcs[$className] = new ReflectionClass($className);
}

foreach ($rcs as $childName => $child) {
    foreach ($rcs as $parentName => $parent) {
        echo "Is " . $childName . " a subclass of " . $parentName . "? \n";
        echo "   - Using object argument: ";
        var_dump($child->isSubclassOf($parent));
        echo "   - Using string argument: ";
        var_dump($child->isSubclassOf($parentName));
    }
}
"#, &[], false);
    assert_bytes(&out, b"Is A a subclass of A? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs A a subclass of B? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs A a subclass of C? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs A a subclass of I? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs A a subclass of X? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs B a subclass of A? \n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nIs B a subclass of B? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs B a subclass of C? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs B a subclass of I? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs B a subclass of X? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs C a subclass of A? \n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nIs C a subclass of B? \n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nIs C a subclass of C? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs C a subclass of I? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs C a subclass of X? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs I a subclass of A? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs I a subclass of B? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs I a subclass of C? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs I a subclass of I? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs I a subclass of X? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs X a subclass of A? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs X a subclass of B? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs X a subclass of C? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\nIs X a subclass of I? \n   - Using object argument: bool(true)\n   - Using string argument: bool(true)\nIs X a subclass of X? \n   - Using object argument: bool(false)\n   - Using string argument: bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isSubclassOf_error1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_issubclassof_error1() {
    let out = run_case(r#"<?php
class A {}
$rc = new ReflectionClass('A');

var_dump($rc->isSubclassOf('X'));

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Class \"X\" does not exist in %s:%d\nStack trace:\n#0 %s(5): ReflectionClass->isSubclassOf('X')\n#1 {main}\n  thrown in %s on line 5\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isSubclassOf_error2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_issubclassof_error2() {
    let out = run_case(r#"<?php
class X {
    public static function main() {
        return new class() extends Base {};
    }
}
class Base {}
$check = function () {
    $base = Base::class;
    foreach (get_declared_classes() as $class) {
        if (strpos($class, '@anonymous') === false) {
            continue;
        }
        echo "Checking for $class\n";
        flush();
        $rc = new ReflectionClass($class);
        var_export($rc->isSubclassOf($base));
        echo "\n";
    }
};
// Should not show up in get_declared_classes until the anonymous class is bound.
$check();
echo "After first check\n";
X::main();
$check();
echo "Done\n";
"#, &[], false);
    assert_format_bytes(&out, b"After first check\nChecking for Base@%s\ntrue\nDone\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_isUserDefined_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_isuserdefined_basic() {
    let out = run_case(r#"<?php
class C {
}

$r1 = new ReflectionClass("stdClass");
$r2 = new ReflectionClass("ReflectionClass");
$r3 = new ReflectionClass("ReflectionProperty");
$r4 = new ReflectionClass("Exception");
$r5 = new ReflectionClass("C");

var_dump($r1->isUserDefined(), $r2->isUserDefined(), $r3->isUserDefined(),
         $r4->isUserDefined(), $r5->isUserDefined());
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\nbool(false)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_modifiers_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_modifiers_001() {
    let out = run_case(r#"<?php
abstract class A {}
class B extends A {}
class C {}
final class D {}
readonly class E {}
interface I {}

$classes = array("A", "B", "C", "D", "E", "I");

foreach ($classes as $class) {
    $rc = new ReflectionClass($class);
    var_dump($rc->isFinal());
    var_dump($rc->isInterface());
    var_dump($rc->isAbstract());
    var_dump($rc->isReadOnly());
    var_dump($rc->getModifiers());
}
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\nbool(true)\nbool(false)\nint(64)\nbool(false)\nbool(false)\nbool(false)\nbool(false)\nint(0)\nbool(false)\nbool(false)\nbool(false)\nbool(false)\nint(0)\nbool(true)\nbool(false)\nbool(false)\nbool(false)\nint(32)\nbool(false)\nbool(false)\nbool(false)\nbool(true)\nint(65536)\nbool(false)\nbool(true)\nbool(false)\nbool(false)\nint(0)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_newInstanceArgs_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_newinstanceargs_001() {
    let out = run_case(r#"<?php

class B {
    public function __construct($a, $b) {
        echo "In constructor of class B with args $a, $b\n";
    }
}

class C {
    protected function __construct() {
        echo "In constructor of class C\n";
    }
}

class D {
    private function __construct() {
        echo "In constructor of class D\n";
    }
}
class E {
}


$rcB = new ReflectionClass('B');
$rcC = new ReflectionClass('C');
$rcD = new ReflectionClass('D');
$rcE = new ReflectionClass('E');

try {
    $rcB->newInstanceArgs();
} catch (Throwable $e) {
    echo "Exception: " . $e->getMessage() . "\n";
}

var_dump($rcB->newInstanceArgs(array('x', 123)));

try {
    $rcC->newInstanceArgs();
    echo "you should not see this\n";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    $rcD->newInstanceArgs();
    echo "you should not see this\n";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

$e1 = $rcE->newInstanceArgs();
var_dump($e1);

try {
    $e2 = $rcE->newInstanceArgs(array('x'));
    echo "you should not see this\n";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"Exception: Too few arguments to function B::__construct(), 0 passed and exactly 2 expected\nIn constructor of class B with args x, 123\nobject(B)#%d (0) {\n}\nAccess to non-public constructor of class C\nAccess to non-public constructor of class D\nobject(E)#%d (0) {\n}\nClass E does not have a constructor, so you cannot pass any constructor arguments\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_newInstanceArgs_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_newinstanceargs_002() {
    let out = run_case(r#"<?php
class A {
    public function __construct($a, $b) {
        echo "In constructor of class B with arg $a\n";
    }
}
$rc = new ReflectionClass('A');
$a = $rc->newInstanceArgs('x');
var_dump($a);

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught TypeError: ReflectionClass::newInstanceArgs(): Argument #1 ($args) must be of type array, string given in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->newInstanceArgs('x')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_newInstanceWithoutConstructor.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_newinstancewithoutconstructor() {
    let out = run_case(r#"<?php
class Foo
{
    public function __construct()
    {
        print __METHOD__;
    }
}

$class = new ReflectionClass('Foo');
var_dump($class->newInstanceWithoutConstructor());

$class = new ReflectionClass('StdClass');
var_dump($class->newInstanceWithoutConstructor());

$class = new ReflectionClass('DateTime');
var_dump($class->newInstanceWithoutConstructor());

$class = new ReflectionClass('Generator');
try {
    var_dump($class->newInstanceWithoutConstructor());
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}

final class Bar extends ArrayObject {
}

$class = new ReflectionClass('Bar');
var_dump($class->newInstanceWithoutConstructor());

"#, &[], false);
    assert_format_bytes(&out, b"object(Foo)#%d (0) {\n}\nobject(stdClass)#%d (0) {\n}\nobject(DateTime)#%d (0) {\n}\nClass Generator is an internal class marked as final that cannot be instantiated without invoking its constructor\nobject(Bar)#%d (1) {\n  [\"storage\":\"ArrayObject\":private]=>\n  array(0) {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_newInstance_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_newinstance_001() {
    let out = run_case(r#"<?php

class B {
    public function __construct($a, $b) {
        echo "In constructor of class B with args $a, $b\n";
    }
}

class C {
    protected function __construct() {
        echo "In constructor of class C\n";
    }
}

class D {
    private function __construct() {
        echo "In constructor of class D\n";
    }
}

class E {
}

$rcB = new ReflectionClass('B');
$rcC = new ReflectionClass('C');
$rcD = new ReflectionClass('D');
$rcE = new ReflectionClass('E');

try {
    var_dump($rcB->newInstance());
} catch (Throwable $e) {
    echo "Exception: " . $e->getMessage() . "\n";
}
try {
    var_dump($rcB->newInstance('x', 123));
} catch (Throwable $e) {
    echo "Exception: " . $e->getMessage() . "\n";
}

try {
    $rcC->newInstance();
    echo "you should not see this\n";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    $rcD->newInstance();
    echo "you should not see this\n";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

$e1 = $rcE->newInstance();
var_dump($e1);

try {
    $e2 = $rcE->newInstance('x');
    echo "you should not see this\n";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"Exception: Too few arguments to function B::__construct(), 0 passed and exactly 2 expected\nIn constructor of class B with args x, 123\nobject(B)#%d (0) {\n}\nAccess to non-public constructor of class C\nAccess to non-public constructor of class D\nobject(E)#%d (0) {\n}\nClass E does not have a constructor, so you cannot pass any constructor arguments\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_setStaticPropertyValue_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_setstaticpropertyvalue_001() {
    let out = run_case(r#"<?php
class A {
    static private $privateOverridden = "original private";
    static protected $protectedOverridden = "original protected";
    static public $publicOverridden = "original public";
}

class B extends A {
    static private $privateOverridden = "changed private";
    static protected $protectedOverridden = "changed protected";
    static public $publicOverridden = "changed public";
}

echo "Set static values in A:\n";
$rcA = new ReflectionClass('A');
$rcA->setStaticPropertyValue("privateOverridden", "new value 1");
$rcA->setStaticPropertyValue("protectedOverridden", "new value 2");
$rcA->setStaticPropertyValue("publicOverridden", "new value 3");
print_r($rcA->getStaticProperties());

echo "\nSet static values in B:\n";
$rcB = new ReflectionClass('B');
$rcB->setStaticPropertyValue("privateOverridden", "new value 4");
$rcB->setStaticPropertyValue("privateOverridden", "new value 5");
$rcB->setStaticPropertyValue("protectedOverridden", "new value 6");
$rcB->setStaticPropertyValue("publicOverridden", "new value 7");
print_r($rcA->getStaticProperties());
print_r($rcB->getStaticProperties());

echo "\nSet non-existent values from A with no default value:\n";
try {
    var_dump($rcA->setStaticPropertyValue("protectedDoesNotExist", "new value 8"));
    echo "you should not see this";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    var_dump($rcA->setStaticPropertyValue("privateDoesNotExist", "new value 9"));
    echo "you should not see this";
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Set static values in A:\nArray\n(\n    [privateOverridden] => new value 1\n    [protectedOverridden] => new value 2\n    [publicOverridden] => new value 3\n)\n\nSet static values in B:\nArray\n(\n    [privateOverridden] => new value 1\n    [protectedOverridden] => new value 2\n    [publicOverridden] => new value 3\n)\nArray\n(\n    [privateOverridden] => new value 5\n    [protectedOverridden] => new value 6\n    [publicOverridden] => new value 7\n)\n\nSet non-existent values from A with no default value:\nClass A does not have a property named protectedDoesNotExist\nClass A does not have a property named privateDoesNotExist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_setStaticPropertyValue_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_setstaticpropertyvalue_002() {
    let out = run_case(r#"<?php
class C {
    public static $x;
}

$rc = new ReflectionClass('C');
try {
    var_dump($rc->setStaticPropertyValue("x", "default value", 'blah'));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->setStaticPropertyValue());
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->setStaticPropertyValue(null));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->setStaticPropertyValue(null,null));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->setStaticPropertyValue(1.5, 'def'));
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}
try {
    var_dump($rc->setStaticPropertyValue(array(1,2,3), 'blah'));
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}


"#, &[], false);
    assert_format_bytes(&out, b"ReflectionClass::setStaticPropertyValue() expects exactly 2 arguments, 3 given\nReflectionClass::setStaticPropertyValue() expects exactly 2 arguments, 0 given\nReflectionClass::setStaticPropertyValue() expects exactly 2 arguments, 1 given\n\nDeprecated: ReflectionClass::setStaticPropertyValue(): Passing null to parameter #1 ($name) of type string is deprecated in %s on line %d\nClass C does not have a property named \nClass C does not have a property named 1.5\nReflectionClass::setStaticPropertyValue(): Argument #1 ($name) must be of type string, array given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_setStaticPropertyValue_003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_setstaticpropertyvalue_003() {
    let out = run_case(r#"<?php

class Test {
    public static $x;
    public static int $y = 2;
}

$rc = new ReflectionClass('Test');

try {
    $rc->setStaticPropertyValue("y", "foo");
} catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(Test::$y);

$rc->setStaticPropertyValue("y", "21");
var_dump(Test::$y);


Test::$x =& Test::$y;

try {
    $rc->setStaticPropertyValue("x", "foo");
} catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(Test::$y);

$rc->setStaticPropertyValue("x", "42");
var_dump(Test::$y);

"#, &[], false);
    assert_bytes(&out, b"Cannot assign string to property Test::$y of type int\nint(2)\nint(21)\nCannot assign string to reference held by property Test::$y of type int\nint(21)\nint(42)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_toString_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_tostring_001() {
    let out = run_case(r#"<?php
$rc = new ReflectionClass("ReflectionClass");
echo $rc;
"#, &[], false);
    assert_bytes(&out, b"Class [ <internal:Reflection> class ReflectionClass implements Stringable, Reflector ] {\n\n  - Constants [6] {\n    Constant [ public int IS_IMPLICIT_ABSTRACT ] { 16 }\n    Constant [ public int IS_EXPLICIT_ABSTRACT ] { 64 }\n    Constant [ public int IS_FINAL ] { 32 }\n    Constant [ public int IS_READONLY ] { 65536 }\n    Constant [ public int SKIP_INITIALIZATION_ON_SERIALIZE ] { 8 }\n    Constant [ public int SKIP_DESTRUCTOR ] { 16 }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [1] {\n    Property [ public string $name ]\n  }\n\n  - Methods [64] {\n    Method [ <internal:Reflection> private method __clone ] {\n\n      - Parameters [0] {\n      }\n      - Return [ void ]\n    }\n\n    Method [ <internal:Reflection, ctor> public method __construct ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> object|string $objectOrClass ]\n      }\n    }\n\n    Method [ <internal:Reflection, prototype Stringable> public method __toString ] {\n\n      - Parameters [0] {\n      }\n      - Return [ string ]\n    }\n\n    Method [ <internal:Reflection> public method getName ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ string ]\n    }\n\n    Method [ <internal:Reflection> public method isInternal ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method isUserDefined ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method isAnonymous ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method isInstantiable ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method isCloneable ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method getFileName ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ string|false ]\n    }\n\n    Method [ <internal:Reflection> public method getStartLine ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ int|false ]\n    }\n\n    Method [ <internal:Reflection> public method getEndLine ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ int|false ]\n    }\n\n    Method [ <internal:Reflection> public method getDocComment ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ string|false ]\n    }\n\n    Method [ <internal:Reflection> public method getConstructor ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ ?ReflectionMethod ]\n    }\n\n    Method [ <internal:Reflection> public method hasMethod ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string $name ]\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method getMethod ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string $name ]\n      }\n      - Tentative return [ ReflectionMethod ]\n    }\n\n    Method [ <internal:Reflection> public method getMethods ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> ?int $filter = null ]\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method hasProperty ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string $name ]\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method getProperty ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string $name ]\n      }\n      - Tentative return [ ReflectionProperty ]\n    }\n\n    Method [ <internal:Reflection> public method getProperties ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> ?int $filter = null ]\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method hasConstant ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string $name ]\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method getConstants ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> ?int $filter = null ]\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method getReflectionConstants ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> ?int $filter = null ]\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method getConstant ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string $name ]\n      }\n      - Tentative return [ mixed ]\n    }\n\n    Method [ <internal:Reflection> public method getReflectionConstant ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string $name ]\n      }\n      - Tentative return [ ReflectionClassConstant|false ]\n    }\n\n    Method [ <internal:Reflection> public method getInterfaces ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method getInterfaceNames ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method isInterface ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method getTraits ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method getTraitNames ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method getTraitAliases ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method isTrait ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method isEnum ] {\n\n      - Parameters [0] {\n      }\n      - Return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method isAbstract ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method isFinal ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method isReadOnly ] {\n\n      - Parameters [0] {\n      }\n      - Return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method getModifiers ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ int ]\n    }\n\n    Method [ <internal:Reflection> public method isInstance ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> object $object ]\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method newInstance ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> mixed ...$args ]\n      }\n      - Tentative return [ object ]\n    }\n\n    Method [ <internal:Reflection> public method newInstanceWithoutConstructor ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ object ]\n    }\n\n    Method [ <internal:Reflection> public method newInstanceArgs ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> array $args = [] ]\n      }\n      - Tentative return [ ?object ]\n    }\n\n    Method [ <internal:Reflection> public method newLazyGhost ] {\n\n      - Parameters [2] {\n        Parameter #0 [ <required> callable $initializer ]\n        Parameter #1 [ <optional> int $options = 0 ]\n      }\n      - Return [ object ]\n    }\n\n    Method [ <internal:Reflection> public method newLazyProxy ] {\n\n      - Parameters [2] {\n        Parameter #0 [ <required> callable $factory ]\n        Parameter #1 [ <optional> int $options = 0 ]\n      }\n      - Return [ object ]\n    }\n\n    Method [ <internal:Reflection> public method resetAsLazyGhost ] {\n\n      - Parameters [3] {\n        Parameter #0 [ <required> object $object ]\n        Parameter #1 [ <required> callable $initializer ]\n        Parameter #2 [ <optional> int $options = 0 ]\n      }\n      - Return [ void ]\n    }\n\n    Method [ <internal:Reflection> public method resetAsLazyProxy ] {\n\n      - Parameters [3] {\n        Parameter #0 [ <required> object $object ]\n        Parameter #1 [ <required> callable $factory ]\n        Parameter #2 [ <optional> int $options = 0 ]\n      }\n      - Return [ void ]\n    }\n\n    Method [ <internal:Reflection> public method initializeLazyObject ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> object $object ]\n      }\n      - Return [ object ]\n    }\n\n    Method [ <internal:Reflection> public method isUninitializedLazyObject ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> object $object ]\n      }\n      - Return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method markLazyObjectAsInitialized ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> object $object ]\n      }\n      - Return [ object ]\n    }\n\n    Method [ <internal:Reflection> public method getLazyInitializer ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> object $object ]\n      }\n      - Return [ ?callable ]\n    }\n\n    Method [ <internal:Reflection> public method getParentClass ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ ReflectionClass|false ]\n    }\n\n    Method [ <internal:Reflection> public method isSubclassOf ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> ReflectionClass|string $class ]\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method getStaticProperties ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method getStaticPropertyValue ] {\n\n      - Parameters [2] {\n        Parameter #0 [ <required> string $name ]\n        Parameter #1 [ <optional> mixed $default = <default> ]\n      }\n      - Tentative return [ mixed ]\n    }\n\n    Method [ <internal:Reflection> public method setStaticPropertyValue ] {\n\n      - Parameters [2] {\n        Parameter #0 [ <required> string $name ]\n        Parameter #1 [ <required> mixed $value ]\n      }\n      - Tentative return [ void ]\n    }\n\n    Method [ <internal:Reflection> public method getDefaultProperties ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ array ]\n    }\n\n    Method [ <internal:Reflection> public method isIterable ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method isIterateable ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method implementsInterface ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> ReflectionClass|string $interface ]\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method getExtension ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ ?ReflectionExtension ]\n    }\n\n    Method [ <internal:Reflection> public method getExtensionName ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ string|false ]\n    }\n\n    Method [ <internal:Reflection> public method inNamespace ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ bool ]\n    }\n\n    Method [ <internal:Reflection> public method getNamespaceName ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ string ]\n    }\n\n    Method [ <internal:Reflection> public method getShortName ] {\n\n      - Parameters [0] {\n      }\n      - Tentative return [ string ]\n    }\n\n    Method [ <internal:Reflection> public method getAttributes ] {\n\n      - Parameters [2] {\n        Parameter #0 [ <optional> ?string $name = null ]\n        Parameter #1 [ <optional> int $flags = 0 ]\n      }\n      - Return [ array ]\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_toString_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_tostring_002() {
    let out = run_case(r#"<?php
Class A {
    function f() {}
}
Class B extends A {
    function f() {}
}
Class C extends B {

}
Class D extends C {
    function f() {}
}
foreach (array('A', 'B', 'C', 'D') as $class) {
    echo "\n\n----( Reflection class $class: )----\n";
    $rc = new ReflectionClass($class);
    echo $rc;
}

"#, &[], false);
    assert_format_bytes(&out, b"----( Reflection class A: )----\nClass [ <user> class A ] {\n  @@ %s 2-4\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [1] {\n    Method [ <user> public method f ] {\n      @@ %s 3 - 3\n    }\n  }\n}\n\n\n----( Reflection class B: )----\nClass [ <user> class B extends A ] {\n  @@ %s 5-7\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [1] {\n    Method [ <user, overwrites A, prototype A> public method f ] {\n      @@ %s 6 - 6\n    }\n  }\n}\n\n\n----( Reflection class C: )----\nClass [ <user> class C extends B ] {\n  @@ %s 8-10\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [1] {\n    Method [ <user, inherits B, prototype A> public method f ] {\n      @@ %s 6 - 6\n    }\n  }\n}\n\n\n----( Reflection class D: )----\nClass [ <user> class D extends C ] {\n  @@ %s 11-13\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [1] {\n    Method [ <user, overwrites B, prototype A> public method f ] {\n      @@ %s 12 - 12\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_toString_003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_tostring_003() {
    let out = run_case(r#"<?php
Class A {
    private function f() {}
}
Class B extends A {
    private function f() {}
}
Class C extends B {

}
Class D extends C {
    private function f() {}
}
foreach (array('A', 'B', 'C', 'D') as $class) {
    echo "\n\n----( Reflection class $class: )----\n";
    $rc = new ReflectionClass($class);
    echo $rc;
}

"#, &[], false);
    assert_format_bytes(&out, b"----( Reflection class A: )----\nClass [ <user> class A ] {\n  @@ %s 2-4\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [1] {\n    Method [ <user> private method f ] {\n      @@ %s 3 - 3\n    }\n  }\n}\n\n\n----( Reflection class B: )----\nClass [ <user> class B extends A ] {\n  @@ %s 5-7\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [1] {\n    Method [ <user> private method f ] {\n      @@ %s 6 - 6\n    }\n  }\n}\n\n\n----( Reflection class C: )----\nClass [ <user> class C extends B ] {\n  @@ %s 8-10\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n\n\n----( Reflection class D: )----\nClass [ <user> class D extends C ] {\n  @@ %s 11-13\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [1] {\n    Method [ <user> private method f ] {\n      @@ %s 12 - 12\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_toString_004.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_tostring_004() {
    let out = run_case(r#"<?php

class A {
    const C = self::UNKNOWN;
}
try {
    echo new ReflectionClass(A::class);
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Undefined constant self::UNKNOWN\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_toString_005.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_tostring_005() {
    let out = run_case(r#"<?php

readonly class Foo {
    public int $bar;
    public readonly int $baz;
}

echo new ReflectionClass(Foo::class);

"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> readonly class Foo ] {\n  @@ %s 3-6\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [2] {\n    Property [ public protected(set) readonly int $bar ]\n    Property [ public protected(set) readonly int $baz ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_toString_006.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_tostring_006() {
    let out = run_case(r#"<?php

class Foo {
    const ?int CONST1 = 1;
}

echo new ReflectionClass(Foo::class);

"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class Foo ] {\n  @@ %s 3-5\n\n  - Constants [1] {\n    Constant [ public ?int CONST1 ] { 1 }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_toString_007.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_tostring_007() {
    let out = run_case(r#"<?php

class Foo {
    const array CONST1 = C;
}

define("C", new stdClass());

try {
    (string) new ReflectionClass(Foo::class);
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Cannot assign stdClass to class constant Foo::CONST1 of type array\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionClass_toString_008.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_tostring_008() {
    let out = run_case(r#"<?php

interface IHookedDemo {
	public mixed $getOnly { get; }
	public mixed $setOnly { set; }
	public mixed $both { get; set; }
}
abstract class HookedDemo {
	abstract public mixed $getOnly { get; }
	abstract public mixed $setOnly { set; }
	abstract public mixed $both { get; set; }
}
class WithHooks {
	public mixed $getOnly {
		get => "always this string";
	}
	public mixed $setOnly {
		set => strtolower($value);
	}
	public mixed $both {
		get => $this->prop3;
		set => strtolower($value);
	}
}
class WithFinalHooks {
	public mixed $getOnly {
		final get => "always this string";
	}
	public mixed $setOnly {
		final set => strtolower($value);
	}
	public mixed $both {
		final get => $this->prop3;
		final set => strtolower($value);
	}
}
class WithMixedHooks {
	public mixed $getIsFinal {
		final get => "always this string";
		set => strtolower($value);
	}
	public mixed $setIsFinal {
		get => $this->setIsFinal;
		final set => strtolower($value);
	}
}
$classes = [
	IHookedDemo::class,
	HookedDemo::class,
	WithHooks::class,
	WithFinalHooks::class,
	WithMixedHooks::class,
];
foreach ( $classes as $clazz ) {
	echo new ReflectionClass( $clazz );
}
"#, &[], false);
    assert_format_bytes(&out, b"Interface [ <user> <iterateable> interface IHookedDemo ] {\n  @@ %s %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [3] {\n    Property [ abstract public virtual mixed $getOnly { get; } ]\n    Property [ abstract public virtual mixed $setOnly { set; } ]\n    Property [ abstract public virtual mixed $both { get; set; } ]\n  }\n\n  - Methods [0] {\n  }\n}\nClass [ <user> <iterateable> abstract class HookedDemo ] {\n  @@ %s %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [3] {\n    Property [ abstract public virtual mixed $getOnly { get; } ]\n    Property [ abstract public virtual mixed $setOnly { set; } ]\n    Property [ abstract public virtual mixed $both { get; set; } ]\n  }\n\n  - Methods [0] {\n  }\n}\nClass [ <user> <iterateable> class WithHooks ] {\n  @@ %s %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [3] {\n    Property [ public virtual mixed $getOnly { get; } ]\n    Property [ public mixed $setOnly { set; } ]\n    Property [ public mixed $both { get; set; } ]\n  }\n\n  - Methods [0] {\n  }\n}\nClass [ <user> <iterateable> class WithFinalHooks ] {\n  @@ %s %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [3] {\n    Property [ public virtual mixed $getOnly { final get; } ]\n    Property [ public mixed $setOnly { final set; } ]\n    Property [ public mixed $both { final get; final set; } ]\n  }\n\n  - Methods [0] {\n  }\n}\nClass [ <user> <iterateable> class WithMixedHooks ] {\n  @@ %s %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [2] {\n    Property [ public mixed $getIsFinal { final get; set; } ]\n    Property [ public mixed $setIsFinal { get; final set; } ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_double_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_double_construct() {
    let out = run_case(r#"<?php

const C1 = 42;
const C2 = 43;

$r = new ReflectionConstant('C' . mt_rand(1, 1));
var_dump($r);

$r->__construct('C' . mt_rand(2, 2));
var_dump($r);

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(2) \"C1\"\n}\nobject(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(2) \"C2\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_dump.phpt`.
#[test]
    #[ignore = r#"requires php-src's test-only zend_test extension"#]
fn test_php_src_reflection_reflectionconstant_dump() {
    let out = run_case(r#"<?php

define('RT_CONST', 42);
const CT_CONST = [
    'foo' => 'foo',
    'bar' => ['bar'],
];

function dump($r) {
    var_dump($r);
    echo $r;
}

dump(new ReflectionConstant('ZEND_CONSTANT_A'));
dump(new ReflectionConstant('ZEND_TEST_DEPRECATED'));
dump(new ReflectionConstant('RT_CONST'));
dump(new ReflectionConstant('CT_CONST'));

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(15) \"ZEND_CONSTANT_A\"\n}\nConstant [ <persistent> string ZEND_CONSTANT_A ] { global }\nobject(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(20) \"ZEND_TEST_DEPRECATED\"\n}\nConstant [ <persistent, deprecated> int ZEND_TEST_DEPRECATED ] { 42 }\nobject(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(8) \"RT_CONST\"\n}\nConstant [ int RT_CONST ] { 42 }\nobject(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(8) \"CT_CONST\"\n}\nConstant [ array CT_CONST ] { Array }\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_getAttributes.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_getattributes() {
    let out = run_case(r#"<?php

#[Foo]
const CT_CONST = 42;
$reflectionConstant = new ReflectionConstant('CT_CONST');
var_dump($reflectionConstant->getAttributes());

"#, &[], false);
    assert_format_bytes(&out, b"array(1) {\n  [0]=>\n  object(ReflectionAttribute)#%d (1) {\n    [\"name\"]=>\n    string(3) \"Foo\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_getAttributes_empty.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_getattributes_empty() {
    let out = run_case(r#"<?php

$reflectionConstant = new ReflectionConstant('E_ERROR');
var_dump($reflectionConstant->getAttributes());

define('RT_CONST', 42);
$reflectionConstant = new ReflectionConstant('RT_CONST');
var_dump($reflectionConstant->getAttributes());

const CT_CONST = 43;
$reflectionConstant = new ReflectionConstant('CT_CONST');
var_dump($reflectionConstant->getAttributes());

"#, &[], false);
    assert_bytes(&out, b"array(0) {\n}\narray(0) {\n}\narray(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_getAttributes_internal.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_getattributes_internal() {
    let out = run_case(r#"<?php

$reflectionConstant = new ReflectionConstant('E_STRICT');
var_dump($reflectionConstant->getAttributes());

"#, &[], false);
    assert_format_bytes(&out, b"array(1) {\n  [0]=>\n  object(ReflectionAttribute)#%d (1) {\n    [\"name\"]=>\n    string(10) \"Deprecated\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_getExtension.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_getextension() {
    let out = run_case(r#"<?php

$reflectionConstant = new ReflectionConstant('PHP_VERSION');
var_dump($reflectionConstant->getExtension());

$reflectionConstant = new ReflectionConstant('JSON_ERROR_NONE');
var_dump($reflectionConstant->getExtension());

const CT_CONST = 5;
$reflectionConstant = new ReflectionConstant('CT_CONST');
var_dump($reflectionConstant->getExtension());

define('RT_CONST', 6);
$reflectionConstant = new ReflectionConstant('RT_CONST');
var_dump($reflectionConstant->getExtension());
"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionExtension)#%d (1) {\n  [\"name\"]=>\n  string(4) \"Core\"\n}\nobject(ReflectionExtension)#%d (1) {\n  [\"name\"]=>\n  string(4) \"json\"\n}\nNULL\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_getExtensionName.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_getextensionname() {
    let out = run_case(r#"<?php

$reflectionConstant = new ReflectionConstant('PHP_VERSION');
var_dump($reflectionConstant->getExtensionName());

$reflectionConstant = new ReflectionConstant('JSON_ERROR_NONE');
var_dump($reflectionConstant->getExtensionName());

const CT_CONST = 5;
$reflectionConstant = new ReflectionConstant('CT_CONST');
var_dump($reflectionConstant->getExtensionName());

define('RT_CONST', 6);
$reflectionConstant = new ReflectionConstant('RT_CONST');
var_dump($reflectionConstant->getExtensionName());
"#, &[], false);
    assert_bytes(&out, b"string(4) \"Core\"\nstring(4) \"json\"\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_getFileName.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_getfilename() {
    let out = run_case(r#"<?php

include "included5.inc";

function testConstant(string $name): void {
    $ref = new ReflectionConstant($name);
    echo "$name: ";
    var_dump($ref->getFileName());
}

define('IN_CURRENT_FILE_DEFINED', 42);
const IN_CURRENT_FILE_AST = 123;

echo "From PHP:\n";
testConstant('PHP_VERSION');
testConstant('STDIN');
testConstant('STDOUT');
testConstant('STDERR');

echo "\nFrom the current file:\n";
testConstant('IN_CURRENT_FILE_DEFINED');
testConstant('IN_CURRENT_FILE_AST');

echo "\nFrom an included file:\n";
testConstant('INCLUDED_CONSTANT_DEFINED');
testConstant('INCLUDED_CONSTANT_AST');
"#, &[], false);
    assert_format_bytes(&out, b"From PHP:\nPHP_VERSION: bool(false)\nSTDIN: bool(false)\nSTDOUT: bool(false)\nSTDERR: bool(false)\n\nFrom the current file:\nIN_CURRENT_FILE_DEFINED: string(%d) \"%sReflectionConstant_getFileName.php\"\nIN_CURRENT_FILE_AST: string(%d) \"%sReflectionConstant_getFileName.php\"\n\nFrom an included file:\nINCLUDED_CONSTANT_DEFINED: string(%d) \"%sincluded5.inc\"\nINCLUDED_CONSTANT_AST: string(%d) \"%sincluded5.inc\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_getName.phpt`.
#[test]
    #[ignore = r#"requires php-src's test-only zend_test extension"#]
fn test_php_src_reflection_reflectionconstant_getname() {
    let out = run_case(r#"<?php

$reflectionConstant = new ReflectionConstant('ZEND_CONSTANT_A');
var_dump($reflectionConstant->getName());

$reflectionConstant = new ReflectionConstant('ZEND_TEST_DEPRECATED');
var_dump($reflectionConstant->getName());

define('RT_CONST', 42);
$reflectionConstant = new ReflectionConstant('RT_CONST');
var_dump($reflectionConstant->getName());

define('CT_CONST', 43);
$reflectionConstant = new ReflectionConstant('CT_CONST');
var_dump($reflectionConstant->getName());

"#, &[], false);
    assert_bytes(&out, b"string(15) \"ZEND_CONSTANT_A\"\nstring(20) \"ZEND_TEST_DEPRECATED\"\nstring(8) \"RT_CONST\"\nstring(8) \"CT_CONST\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_getValue.phpt`.
#[test]
    #[ignore = r#"requires php-src's test-only zend_test extension"#]
fn test_php_src_reflection_reflectionconstant_getvalue() {
    let out = run_case(r#"<?php

$reflectionConstant = new ReflectionConstant('ZEND_CONSTANT_A');
var_dump($reflectionConstant->getValue());

$reflectionConstant = new ReflectionConstant('ZEND_TEST_DEPRECATED');
var_dump($reflectionConstant->getValue());

define('RT_CONST', 42);
$reflectionConstant = new ReflectionConstant('RT_CONST');
var_dump($reflectionConstant->getValue());

define('CT_CONST', 43);
$reflectionConstant = new ReflectionConstant('CT_CONST');
var_dump($reflectionConstant->getValue());

"#, &[], false);
    assert_bytes(&out, b"string(6) \"global\"\nint(42)\nint(42)\nint(43)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_inexistent.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_inexistent() {
    let out = run_case(r#"<?php

try {
    new \ReflectionConstant('C');
} catch (Exception $e) {
    echo get_class($e) . ': ' . $e->getMessage() . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"ReflectionException: Constant \"C\" does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_isDeprecated.phpt`.
#[test]
    #[ignore = r#"requires php-src's test-only zend_test extension"#]
fn test_php_src_reflection_reflectionconstant_isdeprecated() {
    let out = run_case(r#"<?php

$reflectionConstant = new ReflectionConstant('ZEND_CONSTANT_A');
var_dump($reflectionConstant->isDeprecated());

$reflectionConstant = new ReflectionConstant('ZEND_TEST_DEPRECATED');
var_dump($reflectionConstant->isDeprecated());

define('RT_CONST', 42);
$reflectionConstant = new ReflectionConstant('RT_CONST');
var_dump($reflectionConstant->isDeprecated());

const CT_CONST = 43;
$reflectionConstant = new ReflectionConstant('CT_CONST');
var_dump($reflectionConstant->isDeprecated());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_isDeprecated_userland.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_isdeprecated_userland() {
    let out = run_case(r#"<?php

#[Deprecated]
const CT_CONST = 42;
$reflectionConstant = new ReflectionConstant('CT_CONST');
var_dump($reflectionConstant->isDeprecated());

"#, &[], false);
    assert_bytes(&out, b"bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_ns.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_ns() {
    let out = run_case(r#"<?php

namespace Foo {
    const C = 42;
}

namespace {
    const C = 43;

    var_dump(new \ReflectionConstant('C'));
    var_dump(new \ReflectionConstant('\\C'));
    var_dump(new \ReflectionConstant('Foo\\C'));
    var_dump(new \ReflectionConstant('\\Foo\\C'));
    var_dump((new \ReflectionConstant('C'))->getNamespaceName());
    var_dump((new \ReflectionConstant('\\C'))->getNamespaceName());
    var_dump((new \ReflectionConstant('Foo\\C'))->getNamespaceName());
    var_dump((new \ReflectionConstant('\\Foo\\C'))->getNamespaceName());
    var_dump((new \ReflectionConstant('C'))->getShortName());
    var_dump((new \ReflectionConstant('\\C'))->getShortName());
    var_dump((new \ReflectionConstant('Foo\\C'))->getShortName());
    var_dump((new \ReflectionConstant('\\Foo\\C'))->getShortName());
}

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(1) \"C\"\n}\nobject(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(2) \"\\C\"\n}\nobject(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(5) \"Foo\\C\"\n}\nobject(ReflectionConstant)#1 (1) {\n  [\"name\"]=>\n  string(6) \"\\Foo\\C\"\n}\nstring(0) \"\"\nstring(0) \"\"\nstring(3) \"Foo\"\nstring(3) \"Foo\"\nstring(1) \"C\"\nstring(1) \"C\"\nstring(1) \"C\"\nstring(1) \"C\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionConstant_null_byte_value.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionconstant_null_byte_value() {
    let out = run_case(r#"<?php

define('DEMO', "f\0oo");
$r = new ReflectionConstant('DEMO');
echo $r;
var_dump( $r->getValue() );

"#, &[], false);
    assert_format_bytes(&out, b"Constant [ string DEMO ] { f%0oo }\nstring(4) \"f%0oo\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnumBackedCase_getBackingValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenumbackedcase_getbackingvalue() {
    let out = run_case(r#"<?php

enum Enum_ {
    case Foo;
}

enum IntEnum: int {
    case Foo = 0;
}

enum StringEnum: string {
    case Foo = 'Foo';
}

try {
    var_dump(new ReflectionEnumBackedCase(Enum_::class, 'Foo'));
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}

try {
    var_dump(new ReflectionEnumBackedCase([], 'Foo'));
} catch (Error $e) {
    echo $e->getMessage() . "\n";
}

var_dump((new ReflectionEnumBackedCase(IntEnum::class, 'Foo'))->getBackingValue());
var_dump((new ReflectionEnumBackedCase(StringEnum::class, 'Foo'))->getBackingValue());

"#, &[], false);
    assert_bytes(&out, b"Enum case Enum_::Foo is not a backed case\nReflectionEnumBackedCase::__construct(): Argument #1 ($class) must be of type object|string, array given\nint(0)\nstring(3) \"Foo\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnumBackedCase_getBackingValue_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenumbackedcase_getbackingvalue_002() {
    let out = run_case(r#"<?php
enum Inm:int {
    case Foo=y;
}
try {
    var_dump((new ReflectionEnumBackedCase(Inm::class,'Foo'))->getBackingValue());
} catch (Error $e) {
    echo $e->getMessage() . "\n";
}
"#, &[], false);
    assert_bytes(&out, b"Undefined constant \"y\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnumUnitCase_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenumunitcase_construct() {
    let out = run_case(r#"<?php

enum Foo {
    case Bar;
    const Baz = self::Bar;
}

$case = new ReflectionEnumUnitCase(Foo::class, 'Bar');
var_dump($case->getName());
var_dump($case->isPublic());
var_dump($case->getModifiers());

try {
    new ReflectionEnumUnitCase(Foo::class, 'Baz');
} catch (\Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    new ReflectionEnumUnitCase(Foo::class, 'Qux');
} catch (\Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    new ReflectionEnumUnitCase([], 'Foo');
} catch (Error $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"string(3) \"Bar\"\nbool(true)\nint(1)\nConstant Foo::Baz is not a case\nConstant Foo::Qux does not exist\nReflectionEnumUnitCase::__construct(): Argument #1 ($class) must be of type object|string, array given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnumUnitCase_getDocComment.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenumunitcase_getdoccomment() {
    let out = run_case(r#"<?php
// enum cases should support doc comments, like class constants.

enum Foo {
    /** Example doc comment */
    case Bar;
    case Baz;
}

var_dump((new ReflectionEnumUnitCase(Foo::class, 'Bar'))->getDocComment());
var_dump((new ReflectionEnumUnitCase(Foo::class, 'Baz'))->getDocComment());
var_dump((new ReflectionClassConstant(Foo::class, 'Bar'))->getDocComment());
var_dump((new ReflectionClassConstant(Foo::class, 'Baz'))->getDocComment());

"#, &[], false);
    assert_bytes(&out, b"string(26) \"/** Example doc comment */\"\nbool(false)\nstring(26) \"/** Example doc comment */\"\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnumUnitCase_getEnum.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenumunitcase_getenum() {
    let out = run_case(r#"<?php

enum Foo {
    case Bar;
}

echo (new ReflectionEnumUnitCase(Foo::class, 'Bar'))->getEnum();

"#, &[], false);
    assert_format_bytes(&out, b"Enum [ <user> enum Foo implements UnitEnum ] {\n  @@ %sReflectionEnumUnitCase_getEnum.php 3-5\n\n  - Enum cases [1] {\n    Case Bar\n  }\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [1] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n  }\n\n  - Properties [1] {\n    Property [ public protected(set) readonly string $name ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnumUnitCase_getValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenumunitcase_getvalue() {
    let out = run_case(r#"<?php

enum Foo {
    case Bar;
    case Baz;
}

$barFromReflection = (new ReflectionEnumUnitCase(Foo::class, 'Bar'))->getValue();
$bazFromReflection = (new ReflectionEnumUnitCase(Foo::class, 'Baz'))->getValue();

var_dump($barFromReflection);
var_dump($bazFromReflection);

var_dump(Foo::Bar === $barFromReflection);
var_dump(Foo::Baz === $barFromReflection);

var_dump(Foo::Bar === $bazFromReflection);
var_dump(Foo::Baz === $bazFromReflection);

"#, &[], false);
    assert_bytes(&out, b"enum(Foo::Bar)\nenum(Foo::Baz)\nbool(true)\nbool(false)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_construct() {
    let out = run_case(r#"<?php

enum Foo {}
class Bar {}

echo (new ReflectionEnum(Foo::class))->getName() . "\n";

try {
    new ReflectionEnum('Bar');
} catch (\Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    new ReflectionEnum('Baz');
} catch (\Exception $e) {
    echo $e->getMessage() . "\n";
}

try {
    new ReflectionEnum([]);
} catch (Error $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Foo\nClass \"Bar\" is not an enum\nClass \"Baz\" does not exist\nReflectionEnum::__construct(): Argument #1 ($objectOrClass) must be of type object|string, array given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_getBackingType.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_getbackingtype() {
    let out = run_case(r#"<?php

enum Enum_ {}
enum IntEnum: int {}
enum StringEnum: string {}

function test(): string {}

var_dump((new ReflectionEnum(Enum_::class))->getBackingType());
echo (new ReflectionEnum(IntEnum::class))->getBackingType() . "\n";
echo (new ReflectionEnum(StringEnum::class))->getBackingType() . "\n";

"#, &[], false);
    assert_bytes(&out, b"NULL\nint\nstring\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_getCase.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_getcase() {
    let out = run_case(r#"<?php

enum Enum_ {
    case Foo;
    const Bar = self::Foo;
}

enum IntEnum: int {
    case Foo = 0;
    const Bar = self::Foo;
}

function test(string $enumName, string $caseName) {
    try {
        $reflectionEnum = new ReflectionEnum($enumName);
        var_dump($reflectionEnum->getCase($caseName));
    } catch (Throwable $e) {
        echo get_class($e) . ': ' . $e->getMessage() . "\n";
    }
}

test(Enum_::class, 'Foo');
test(Enum_::class, 'Bar');
test(Enum_::class, 'Baz');

test(IntEnum::class, 'Foo');
test(IntEnum::class, 'Bar');
test(IntEnum::class, 'Baz');

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionEnumUnitCase)#2 (2) {\n  [\"name\"]=>\n  string(3) \"Foo\"\n  [\"class\"]=>\n  string(5) \"Enum_\"\n}\nReflectionException: Enum_::Bar is not a case\nReflectionException: Case Enum_::Baz does not exist\nobject(ReflectionEnumBackedCase)#2 (2) {\n  [\"name\"]=>\n  string(3) \"Foo\"\n  [\"class\"]=>\n  string(7) \"IntEnum\"\n}\nReflectionException: IntEnum::Bar is not a case\nReflectionException: Case IntEnum::Baz does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_getCases.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_getcases() {
    let out = run_case(r#"<?php

enum Enum_ {
    case Foo;
    case Bar;
    const Baz = self::Bar;
}

enum IntEnum: int {
  case Foo = 0;
  case Bar = 1;
  const Baz = self::Bar;
}

var_dump((new ReflectionEnum(Enum_::class))->getCases());
var_dump((new ReflectionEnum(IntEnum::class))->getCases());

"#, &[], false);
    assert_bytes(&out, b"array(2) {\n  [0]=>\n  object(ReflectionEnumUnitCase)#2 (2) {\n    [\"name\"]=>\n    string(3) \"Foo\"\n    [\"class\"]=>\n    string(5) \"Enum_\"\n  }\n  [1]=>\n  object(ReflectionEnumUnitCase)#3 (2) {\n    [\"name\"]=>\n    string(3) \"Bar\"\n    [\"class\"]=>\n    string(5) \"Enum_\"\n  }\n}\narray(2) {\n  [0]=>\n  object(ReflectionEnumBackedCase)#2 (2) {\n    [\"name\"]=>\n    string(3) \"Foo\"\n    [\"class\"]=>\n    string(7) \"IntEnum\"\n  }\n  [1]=>\n  object(ReflectionEnumBackedCase)#1 (2) {\n    [\"name\"]=>\n    string(3) \"Bar\"\n    [\"class\"]=>\n    string(7) \"IntEnum\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_hasCase.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_hascase() {
    let out = run_case(r#"<?php

enum Foo {
    case Bar;
    const Baz = self::Bar;
}

$reflectionEnum = new ReflectionEnum(Foo::class);
var_dump($reflectionEnum->hasCase('Bar'));
var_dump($reflectionEnum->hasCase('Baz'));
var_dump($reflectionEnum->hasCase('Qux'));

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_isBacked.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_isbacked() {
    let out = run_case(r#"<?php

enum Enum_ {}
enum IntEnum: int {}
enum StringEnum: string {}

function test(): string {}

var_dump((new ReflectionEnum(Enum_::class))->isBacked());
var_dump((new ReflectionEnum(IntEnum::class))->isBacked());
var_dump((new ReflectionEnum(StringEnum::class))->isBacked());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_toString.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_tostring() {
    let out = run_case(r#"<?php

enum Foo {
    case Bar;
}

echo new ReflectionEnum(Foo::class);

"#, &[], false);
    assert_format_bytes(&out, b"Enum [ <user> enum Foo implements UnitEnum ] {\n  @@ %sReflectionEnum_toString.php 3-5\n\n  - Enum cases [1] {\n    Case Bar\n  }\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [1] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n  }\n\n  - Properties [1] {\n    Property [ public protected(set) readonly string $name ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_toString_backed_int.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_tostring_backed_int() {
    let out = run_case(r#"<?php

interface MyStringable {
    public function toString(): string;
}

enum MyBool: int implements MyStringable {
    case MyFalse = 0;
    case MyTrue = 1;
    
    public const MyBool OtherTrue = MyBool::MyTrue;

    public function toString(): string {
        return $this->name . " = " . $this->value;
    }
}

$r = new ReflectionClass( MyBool::class );
echo $r;
echo "\n";
$r = new ReflectionEnum( MyBool::class );
echo $r;

var_export( MyBool::cases() );

"#, &[], false);
    assert_format_bytes(&out, b"Enum [ <user> enum MyBool: int implements MyStringable, UnitEnum, BackedEnum ] {\n  @@ %sReflectionEnum_toString_backed_int.php 7-16\n\n  - Enum cases [2] {\n    Case MyFalse = 0\n    Case MyTrue = 1\n  }\n\n  - Constants [1] {\n    Constant [ public MyBool OtherTrue ] { Object }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [3] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method from ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ static ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method tryFrom ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ ?static ]\n    }\n  }\n\n  - Properties [2] {\n    Property [ public protected(set) readonly string $name ]\n    Property [ public protected(set) readonly int $value ]\n  }\n\n  - Methods [1] {\n    Method [ <user, prototype MyStringable> public method toString ] {\n      @@ %sReflectionEnum_toString_backed_int.php 13 - 15\n\n      - Parameters [0] {\n      }\n      - Return [ string ]\n    }\n  }\n}\n\nEnum [ <user> enum MyBool: int implements MyStringable, UnitEnum, BackedEnum ] {\n  @@ %sReflectionEnum_toString_backed_int.php 7-16\n\n  - Enum cases [2] {\n    Case MyFalse = 0\n    Case MyTrue = 1\n  }\n\n  - Constants [1] {\n    Constant [ public MyBool OtherTrue ] { Object }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [3] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method from ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ static ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method tryFrom ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ ?static ]\n    }\n  }\n\n  - Properties [2] {\n    Property [ public protected(set) readonly string $name ]\n    Property [ public protected(set) readonly int $value ]\n  }\n\n  - Methods [1] {\n    Method [ <user, prototype MyStringable> public method toString ] {\n      @@ %sReflectionEnum_toString_backed_int.php 13 - 15\n\n      - Parameters [0] {\n      }\n      - Return [ string ]\n    }\n  }\n}\narray (\n  0 => \n  \\MyBool::MyFalse,\n  1 => \n  \\MyBool::MyTrue,\n)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_toString_backed_string.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_tostring_backed_string() {
    let out = run_case(r#"<?php

interface MyStringable {
    public function toString(): string;
}

enum MyBool: string implements MyStringable {
    case MyFalse = '~FALSE~';
    case MyTrue = '~TRUE~';
    
    public const MyBool OtherTrue = MyBool::MyTrue;

    public function toString(): string {
        return $this->name . " = " . $this->value;
    }
}

$r = new ReflectionClass( MyBool::class );
echo $r;
echo "\n";
$r = new ReflectionEnum( MyBool::class );
echo $r;

var_export( MyBool::cases() );

"#, &[], false);
    assert_format_bytes(&out, b"Enum [ <user> enum MyBool: string implements MyStringable, UnitEnum, BackedEnum ] {\n  @@ %sReflectionEnum_toString_backed_string.php 7-16\n\n  - Enum cases [2] {\n    Case MyFalse = ~FALSE~\n    Case MyTrue = ~TRUE~\n  }\n\n  - Constants [1] {\n    Constant [ public MyBool OtherTrue ] { Object }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [3] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method from ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ static ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method tryFrom ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ ?static ]\n    }\n  }\n\n  - Properties [2] {\n    Property [ public protected(set) readonly string $name ]\n    Property [ public protected(set) readonly string $value ]\n  }\n\n  - Methods [1] {\n    Method [ <user, prototype MyStringable> public method toString ] {\n      @@ %sReflectionEnum_toString_backed_string.php 13 - 15\n\n      - Parameters [0] {\n      }\n      - Return [ string ]\n    }\n  }\n}\n\nEnum [ <user> enum MyBool: string implements MyStringable, UnitEnum, BackedEnum ] {\n  @@ %sReflectionEnum_toString_backed_string.php 7-16\n\n  - Enum cases [2] {\n    Case MyFalse = ~FALSE~\n    Case MyTrue = ~TRUE~\n  }\n\n  - Constants [1] {\n    Constant [ public MyBool OtherTrue ] { Object }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [3] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method from ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ static ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method tryFrom ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ ?static ]\n    }\n  }\n\n  - Properties [2] {\n    Property [ public protected(set) readonly string $name ]\n    Property [ public protected(set) readonly string $value ]\n  }\n\n  - Methods [1] {\n    Method [ <user, prototype MyStringable> public method toString ] {\n      @@ %sReflectionEnum_toString_backed_string.php 13 - 15\n\n      - Parameters [0] {\n      }\n      - Return [ string ]\n    }\n  }\n}\narray (\n  0 => \n  \\MyBool::MyFalse,\n  1 => \n  \\MyBool::MyTrue,\n)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionEnum_toString_unbacked.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionenum_tostring_unbacked() {
    let out = run_case(r#"<?php

interface MyStringable {
    public function toString(): string;
}

enum Suit implements MyStringable {
    case Hearts;
    case Diamonds;
    case Clubs;
    case Spades;
    
    public const Suit OtherHearts = Suit::Hearts;

    public function toString(): string {
        return $this->name;
    }
}

$r = new ReflectionClass( Suit::class );
echo $r;
echo "\n";
$r = new ReflectionEnum( Suit::class );
echo $r;

var_export( Suit::cases() );

"#, &[], false);
    assert_format_bytes(&out, b"Enum [ <user> enum Suit implements MyStringable, UnitEnum ] {\n  @@ %sReflectionEnum_toString_unbacked.php 7-18\n\n  - Enum cases [4] {\n    Case Hearts\n    Case Diamonds\n    Case Clubs\n    Case Spades\n  }\n\n  - Constants [1] {\n    Constant [ public Suit OtherHearts ] { Object }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [1] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n  }\n\n  - Properties [1] {\n    Property [ public protected(set) readonly string $name ]\n  }\n\n  - Methods [1] {\n    Method [ <user, prototype MyStringable> public method toString ] {\n      @@ %sReflectionEnum_toString_unbacked.php 15 - 17\n\n      - Parameters [0] {\n      }\n      - Return [ string ]\n    }\n  }\n}\n\nEnum [ <user> enum Suit implements MyStringable, UnitEnum ] {\n  @@ %sReflectionEnum_toString_unbacked.php 7-18\n\n  - Enum cases [4] {\n    Case Hearts\n    Case Diamonds\n    Case Clubs\n    Case Spades\n  }\n\n  - Constants [1] {\n    Constant [ public Suit OtherHearts ] { Object }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [1] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n  }\n\n  - Properties [1] {\n    Property [ public protected(set) readonly string $name ]\n  }\n\n  - Methods [1] {\n    Method [ <user, prototype MyStringable> public method toString ] {\n      @@ %sReflectionEnum_toString_unbacked.php 15 - 17\n\n      - Parameters [0] {\n      }\n      - Return [ string ]\n    }\n  }\n}\narray (\n  0 => \n  \\Suit::Hearts,\n  1 => \n  \\Suit::Diamonds,\n  2 => \n  \\Suit::Clubs,\n  3 => \n  \\Suit::Spades,\n)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_bug66218.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_bug66218() {
    let out = run_case(r#"<?php
$r = new ReflectionExtension('standard');
$t = $r->getFunctions();
var_dump($t['dl']);
echo 'Done
';"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionFunction)#%d (1) {\n  [\"name\"]=>\n  string(2) \"dl\"\n}\nDone\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_constructor_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_constructor_basic() {
    let out = run_case(r#"<?php
$obj = new ReflectionExtension('reflection');
$test = $obj instanceof ReflectionExtension;
var_dump($test);
"#, &[], false);
    assert_bytes(&out, b"bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_constructor_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_constructor_error() {
    let out = run_case(r#"<?php
try {
    $obj = new ReflectionExtension();
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}

try {
    $obj = new ReflectionExtension('foo', 'bar');
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}

try {
    $obj = new ReflectionExtension([]);
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}


"#, &[], false);
    assert_bytes(&out, b"Ok - ReflectionExtension::__construct() expects exactly 1 argument, 0 given\nOk - ReflectionExtension::__construct() expects exactly 1 argument, 2 given\nOk - ReflectionExtension::__construct(): Argument #1 ($name) must be of type string, array given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_double_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_double_construct() {
    let out = run_case(r#"<?php

$r = new ReflectionExtension('standard');
var_dump($r);
$r->__construct('standard');
var_dump($r);

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionExtension)#1 (1) {\n  [\"name\"]=>\n  string(8) \"standard\"\n}\nobject(ReflectionExtension)#1 (1) {\n  [\"name\"]=>\n  string(8) \"standard\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_getClassNames_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_getclassnames_basic() {
    let out = run_case(r#"<?php
$standard = new ReflectionExtension('standard');
$classNames = $standard->getClassNames();
sort($classNames);
foreach ($classNames as $className) {
    echo $className, PHP_EOL;
}
"#, &[], false);
    assert_bytes(&out, b"AssertionError\nDirectory\nRoundingMode\nStreamBucket\n__PHP_Incomplete_Class\nphp_user_filter\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_getClassNames_variation1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_getclassnames_variation1() {
    let out = run_case(r#"<?php
$extension = new ReflectionExtension('ctype');
var_dump($extension->getClassNames());
"#, &[], false);
    assert_bytes(&out, b"array(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_getClasses_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_getclasses_basic() {
    let out = run_case(r#"<?php
$ext = new ReflectionExtension('reflection');
var_dump($ext->getClasses());
"#, &[], false);
    assert_format_bytes(&out, b"array(26) {\n  [\"ReflectionException\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(19) \"ReflectionException\"\n  }\n  [\"Reflection\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(10) \"Reflection\"\n  }\n  [\"Reflector\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(9) \"Reflector\"\n  }\n  [\"ReflectionFunctionAbstract\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(26) \"ReflectionFunctionAbstract\"\n  }\n  [\"ReflectionFunction\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(18) \"ReflectionFunction\"\n  }\n  [\"ReflectionGenerator\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(19) \"ReflectionGenerator\"\n  }\n  [\"ReflectionParameter\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(19) \"ReflectionParameter\"\n  }\n  [\"ReflectionType\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(14) \"ReflectionType\"\n  }\n  [\"ReflectionNamedType\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(19) \"ReflectionNamedType\"\n  }\n  [\"ReflectionUnionType\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(19) \"ReflectionUnionType\"\n  }\n  [\"ReflectionIntersectionType\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(26) \"ReflectionIntersectionType\"\n  }\n  [\"ReflectionMethod\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(16) \"ReflectionMethod\"\n  }\n  [\"ReflectionClass\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(15) \"ReflectionClass\"\n  }\n  [\"ReflectionObject\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(16) \"ReflectionObject\"\n  }\n  [\"ReflectionProperty\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(18) \"ReflectionProperty\"\n  }\n  [\"ReflectionClassConstant\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(23) \"ReflectionClassConstant\"\n  }\n  [\"ReflectionExtension\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(19) \"ReflectionExtension\"\n  }\n  [\"ReflectionZendExtension\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(23) \"ReflectionZendExtension\"\n  }\n  [\"ReflectionReference\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(19) \"ReflectionReference\"\n  }\n  [\"ReflectionAttribute\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(19) \"ReflectionAttribute\"\n  }\n  [\"ReflectionEnum\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(14) \"ReflectionEnum\"\n  }\n  [\"ReflectionEnumUnitCase\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(22) \"ReflectionEnumUnitCase\"\n  }\n  [\"ReflectionEnumBackedCase\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(24) \"ReflectionEnumBackedCase\"\n  }\n  [\"ReflectionFiber\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(15) \"ReflectionFiber\"\n  }\n  [\"ReflectionConstant\"]=>\n  object(ReflectionClass)#%d (1) {\n    [\"name\"]=>\n    string(18) \"ReflectionConstant\"\n  }\n  [\"PropertyHookType\"]=>\n  object(ReflectionEnum)#%d (1) {\n    [\"name\"]=>\n    string(16) \"PropertyHookType\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_getDependencies_variation2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_getdependencies_variation2() {
    let out = run_case(r#"<?php
$standard = new ReflectionExtension('standard');
var_dump($standard->getDependencies());
"#, &[], false);
    assert_format_bytes(&out, b"array(%d) {\n  [\"uri\"]=>\n  %s(8) \"Required\"\n  [\"session\"]=>\n  %s(8) \"Optional\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_getName_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_getname_basic() {
    let out = run_case(r#"<?php
$obj = new ReflectionExtension('reflection');
var_dump($obj->getName());
"#, &[], false);
    assert_bytes(&out, b"string(10) \"Reflection\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_getVersion_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_getversion_basic() {
    let out = run_case(r#"<?php
$obj = new ReflectionExtension('reflection');
$var = $obj->getVersion() ? $obj->getVersion() : null;
var_dump($var);
"#, &[], false);
    assert_format_bytes(&out, b"string(%d) \"%d.%d.%s\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_info_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_info_basic() {
    let out = run_case(r#"<?php
$obj = new ReflectionExtension('reflection');
ob_start();
$testa = $obj->info();
$testb = ob_get_clean();
var_dump($testa);
var_dump(strlen($testb) > 24);
"#, &[], false);
    assert_bytes(&out, b"NULL\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_isPersistant.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_ispersistant() {
    let out = run_case(r#"<?php
$obj = new ReflectionExtension('reflection');
var_dump($obj->isPersistent());
"#, &[], false);
    assert_bytes(&out, b"bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionExtension_isTemporary.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionextension_istemporary() {
    let out = run_case(r#"<?php
$obj = new ReflectionExtension('reflection');
var_dump($obj->isTemporary());
"#, &[], false);
    assert_bytes(&out, b"bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFiber_backtrace.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfiber_backtrace() {
    let out = run_case(r#"<?php

function suspend_fiber(): void {
    Fiber::suspend();
}

class Test
{
    public function __invoke(string $arg): void
    {
        suspend_fiber();
    }
}

$fiber = new Fiber(new Test);

$fiber->start('test');

$reflection = new ReflectionFiber($fiber);

var_dump($reflection->getTrace(DEBUG_BACKTRACE_PROVIDE_OBJECT));

"#, &[], false);
    assert_format_bytes(&out, b"array(3) {\n  [0]=>\n  array(6) {\n    [\"file\"]=>\n    string(%d) \"%sReflectionFiber_backtrace.php\"\n    [\"line\"]=>\n    int(4)\n    [\"function\"]=>\n    string(7) \"suspend\"\n    [\"class\"]=>\n    string(5) \"Fiber\"\n    [\"type\"]=>\n    string(2) \"::\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [1]=>\n  array(4) {\n    [\"file\"]=>\n    string(%d) \"%sReflectionFiber_backtrace.php\"\n    [\"line\"]=>\n    int(11)\n    [\"function\"]=>\n    string(13) \"suspend_fiber\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [2]=>\n  array(5) {\n    [\"function\"]=>\n    string(8) \"__invoke\"\n    [\"class\"]=>\n    string(4) \"Test\"\n    [\"object\"]=>\n    object(Test)#2 (0) {\n    }\n    [\"type\"]=>\n    string(2) \"->\"\n    [\"args\"]=>\n    array(1) {\n      [0]=>\n      string(4) \"test\"\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFiber_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfiber_basic() {
    let out = run_case(r#"<?php

$callable = function (): void {
    $reflection = new ReflectionFiber(Fiber::getCurrent());
    echo "\nWithin Fiber:\n";
    var_dump($reflection->getExecutingFile());
    var_dump($reflection->getExecutingLine());
    var_dump($reflection->getTrace());
    Fiber::suspend();
};

$fiber = new Fiber($callable);

$reflection = new ReflectionFiber($fiber);

echo "Before Start:\n";
var_dump($fiber === $reflection->getFiber());
var_dump($callable === $reflection->getCallable());

$fiber->start();

echo "\nAfter Start:\n";
var_dump($reflection->getExecutingFile());
var_dump($reflection->getExecutingLine());
var_dump($callable === $reflection->getCallable());
var_dump($reflection->getTrace());

$fiber->resume();

echo "\nAfter Resume:\n";
$reflection->getTrace();

"#, &[], false);
    assert_format_bytes(&out, b"Before Start:\nbool(true)\nbool(true)\n\nWithin Fiber:\nstring(%d) \"%sReflectionFiber_basic.php\"\nint(7)\narray(2) {\n  [0]=>\n  array(7) {\n    [\"file\"]=>\n    string(%d) \"%sReflectionFiber_basic.php\"\n    [\"line\"]=>\n    int(8)\n    [\"function\"]=>\n    string(8) \"getTrace\"\n    [\"class\"]=>\n    string(15) \"ReflectionFiber\"\n    [\"object\"]=>\n    object(ReflectionFiber)#4 (0) {\n    }\n    [\"type\"]=>\n    string(2) \"->\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [1]=>\n  array(2) {\n    [\"function\"]=>\n    string(%d) \"{closure:%s:%d}\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\n\nAfter Start:\nstring(%d) \"%sReflectionFiber_basic.php\"\nint(9)\nbool(true)\narray(2) {\n  [0]=>\n  array(6) {\n    [\"file\"]=>\n    string(%d) \"%sReflectionFiber_basic.php\"\n    [\"line\"]=>\n    int(9)\n    [\"function\"]=>\n    string(7) \"suspend\"\n    [\"class\"]=>\n    string(5) \"Fiber\"\n    [\"type\"]=>\n    string(2) \"::\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [1]=>\n  array(2) {\n    [\"function\"]=>\n    string(%d) \"{closure:%s:%d}\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\n\nAfter Resume:\n\nFatal error: Uncaught Error: Cannot fetch information from a fiber that has not been started or is terminated in %sReflectionFiber_basic.php:%d\nStack trace:\n#0 %sReflectionFiber_basic.php(%d): ReflectionFiber->getTrace()\n#1 {main}\n  thrown in %sReflectionFiber_basic.php on line %d\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFiber_bug_gh11121_1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfiber_bug_gh11121_1() {
    let out = run_case(r#"<?php
function f() {
    Fiber::suspend();
}

function g() {
    (new Fiber(function() {
        global $f;
        var_dump((new ReflectionFiber($f))->getTrace());
    }))->start();
}

$f = new Fiber(function() { f(); max(...[1,2,3,4,5,6,7,8,9,10,11,12]); g(); });
$f->start();
$f->resume();

"#, &[], false);
    assert_format_bytes(&out, b"array(3) {\n  [0]=>\n  array(7) {\n    [\"file\"]=>\n    string(%d) \"%sReflectionFiber_bug_gh11121_1.php\"\n    [\"line\"]=>\n    int(10)\n    [\"function\"]=>\n    string(5) \"start\"\n    [\"class\"]=>\n    string(5) \"Fiber\"\n    [\"object\"]=>\n    object(Fiber)#3 (0) {\n    }\n    [\"type\"]=>\n    string(2) \"->\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [1]=>\n  array(4) {\n    [\"file\"]=>\n    string(%d) \"%sReflectionFiber_bug_gh11121_1.php\"\n    [\"line\"]=>\n    int(13)\n    [\"function\"]=>\n    string(1) \"g\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [2]=>\n  array(2) {\n    [\"function\"]=>\n    string(%d) \"{closure:%s:%d}\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFiber_bug_gh11121_2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfiber_bug_gh11121_2() {
    let out = run_case(r#"<?php

function f() {
    Fiber::suspend();
}

function g() {
    (new Fiber(function() {
        global $f;
        var_dump((new ReflectionFiber($f))->getTrace());
    }))->start();
}

$f = new Fiber(function() { f(); g(); });
$f->start();
$f->resume();

"#, &[], false);
    assert_format_bytes(&out, b"array(3) {\n  [0]=>\n  array(7) {\n    [\"file\"]=>\n    string(%d) \"%sReflectionFiber_bug_gh11121_2.php\"\n    [\"line\"]=>\n    int(11)\n    [\"function\"]=>\n    string(5) \"start\"\n    [\"class\"]=>\n    string(5) \"Fiber\"\n    [\"object\"]=>\n    object(Fiber)#3 (0) {\n    }\n    [\"type\"]=>\n    string(2) \"->\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [1]=>\n  array(4) {\n    [\"file\"]=>\n    string(%d) \"%sReflectionFiber_bug_gh11121_2.php\"\n    [\"line\"]=>\n    int(14)\n    [\"function\"]=>\n    string(1) \"g\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [2]=>\n  array(2) {\n    [\"function\"]=>\n    string(%d) \"{closure:%s:%d}\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFiber_errors.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfiber_errors() {
    let out = run_case(r#"<?php

$fiber = new Fiber(function (): void {
    Fiber::suspend();
});

$reflection = new ReflectionFiber($fiber);

try {
    $reflection->getTrace();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}

try {
    $reflection->getExecutingFile();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}

try {
    $reflection->getExecutingLine();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}

$fiber->start();

var_dump($reflection->getExecutingFile());
var_dump($reflection->getExecutingLine());

$fiber->resume();

try {
    $reflection->getTrace();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}

try {
    $reflection->getExecutingFile();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}

try {
    $reflection->getExecutingLine();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}

try {
    $reflection->getCallable();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}

"#, &[], false);
    assert_format_bytes(&out, b"Cannot fetch information from a fiber that has not been started or is terminated\nCannot fetch information from a fiber that has not been started or is terminated\nCannot fetch information from a fiber that has not been started or is terminated\nstring(%d) \"%s%eReflectionFiber_errors.php\"\nint(4)\nCannot fetch information from a fiber that has not been started or is terminated\nCannot fetch information from a fiber that has not been started or is terminated\nCannot fetch information from a fiber that has not been started or is terminated\nCannot fetch the callable from a fiber that has terminated\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFiber_notrace_1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfiber_notrace_1() {
    let out = run_case(r#"<?php
$f = new Fiber(Fiber::suspend(...));
$f->start();

$reflection = new ReflectionFiber($f);

var_dump($reflection->getExecutingFile());
var_dump($reflection->getExecutingLine());
var_dump($reflection->getTrace());

"#, &[], false);
    assert_format_bytes(&out, b"NULL\nNULL\narray(1) {\n  [0]=>\n  array(4) {\n    [\"function\"]=>\n    string(7) \"suspend\"\n    [\"class\"]=>\n    string(5) \"Fiber\"\n    [\"type\"]=>\n    string(2) \"::\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFiber_notrace_2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfiber_notrace_2() {
    let out = run_case(r#"<?php

namespace test;

$f = new \Fiber(fn() => call_user_func(["Fiber", "suspend"]));
$f->start();

$reflection = new \ReflectionFiber($f);

var_dump($reflection->getExecutingFile());
var_dump($reflection->getExecutingLine());
var_dump($reflection->getTrace());

"#, &[], false);
    assert_format_bytes(&out, b"string(%d) \"%sReflectionFiber_notrace_2.php\"\nint(5)\narray(3) {\n  [0]=>\n  array(4) {\n    [\"function\"]=>\n    string(7) \"suspend\"\n    [\"class\"]=>\n    string(5) \"Fiber\"\n    [\"type\"]=>\n    string(2) \"::\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [1]=>\n  array(4) {\n    [\"file\"]=>\n    string(%d) \"%sReflectionFiber_notrace_2.php\"\n    [\"line\"]=>\n    int(5)\n    [\"function\"]=>\n    string(14) \"call_user_func\"\n    [\"args\"]=>\n    array(1) {\n      [0]=>\n      array(2) {\n        [0]=>\n        string(5) \"Fiber\"\n        [1]=>\n        string(7) \"suspend\"\n      }\n    }\n  }\n  [2]=>\n  array(2) {\n    [\"function\"]=>\n    string(%d) \"{closure:%s:%d}\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_001() {
    let out = run_case(r#"<?php

/**
 * my doc comment
 */
function foo () {
    static $c;
    static $a = 1;
    static $b = "hello";
    $d = 5;
}

/***
 * not a doc comment
 */
function bar () {}


function dumpFuncInfo($name) {
    $funcInfo = new ReflectionFunction($name);
    var_dump($funcInfo->getName());
    var_dump($funcInfo->isInternal());
    var_dump($funcInfo->isUserDefined());
    var_dump($funcInfo->getStartLine());
    var_dump($funcInfo->getEndLine());
    var_dump($funcInfo->getStaticVariables());
}

dumpFuncInfo('foo');
dumpFuncInfo('bar');
dumpFuncInfo('extract');

"#, &[], false);
    assert_bytes(&out, b"string(3) \"foo\"\nbool(false)\nbool(true)\nint(6)\nint(11)\narray(3) {\n  [\"c\"]=>\n  NULL\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  string(5) \"hello\"\n}\nstring(3) \"bar\"\nbool(false)\nbool(true)\nint(16)\nint(16)\narray(0) {\n}\nstring(7) \"extract\"\nbool(true)\nbool(false)\nbool(false)\nbool(false)\narray(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_construct.001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_construct_001() {
    let out = run_case(r#"<?php

try {
    $a = new ReflectionFunction(array(1, 2, 3));
    echo "exception not thrown.".PHP_EOL;
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}
try {
    $a = new ReflectionFunction('nonExistentFunction');
} catch (ReflectionException $e) {
    echo $e->getMessage().PHP_EOL;
}
try {
    $a = new ReflectionFunction();
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}
try {
    $a = new ReflectionFunction(1, 2);
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}
try {
    $a = new ReflectionFunction([]);
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}

"#, &[], false);
    assert_bytes(&out, b"Ok - ReflectionFunction::__construct(): Argument #1 ($function) must be of type Closure|string, array given\nFunction nonExistentFunction() does not exist\nOk - ReflectionFunction::__construct() expects exactly 1 argument, 0 given\nOk - ReflectionFunction::__construct() expects exactly 1 argument, 2 given\nOk - ReflectionFunction::__construct(): Argument #1 ($function) must be of type Closure|string, array given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getClosureCalledClass.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getclosurecalledclass() {
    let out = run_case(r#"<?php
class A {
    public static function __callStatic($name, $args) {
        echo static::class.'::'.$name, "\n";
    }

    public function __call($name, $args) {
        echo static::class.'->'.$name, "\n";
    }

    public static function b() {
        echo static::class.'::b', "\n";
    }


    public function c() {
        echo static::class.'->c', "\n";
    }

    public function makeClosure() {
        return function () {
            echo static::class.'::{closure}'."\n";
        };
    }
}

class B extends A {}

$c = ['B', 'b'];
$d = \Closure::fromCallable($c);
$r = new \ReflectionFunction($d);
var_dump($r->getClosureCalledClass());
$d();

$c = [new B(), 'c'];
$d = \Closure::fromCallable($c);
$r = new \ReflectionFunction($d);
var_dump($r->getClosureCalledClass());
$d();

$c = ['B', 'd'];
$d = \Closure::fromCallable($c);
$r = new \ReflectionFunction($d);
var_dump($r->getClosureCalledClass());
$d();

$c = [new B(), 'e'];
$d = \Closure::fromCallable($c);
$r = new \ReflectionFunction($d);
var_dump($r->getClosureCalledClass());
$d();

$c = ['A', 'b'];
$d = \Closure::fromCallable($c);
$r = new \ReflectionFunction($d);
var_dump($r->getClosureCalledClass());
$d();

$b = new B();
$d = $b->makeClosure();
$r = new \ReflectionFunction($d);
var_dump($r->getClosureCalledClass());
$d();

$d = function () {
    echo "{closure}\n";
};
$r = new \ReflectionFunction($d);
var_dump($r->getClosureCalledClass());
$d();

"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"B\"\n}\nB::b\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"B\"\n}\nB->c\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"B\"\n}\nB::d\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"B\"\n}\nB->e\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"A\"\n}\nA::b\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"B\"\n}\nB::{closure}\nNULL\n{closure}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getClosureScopeClass.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getclosurescopeclass() {
    let out = run_case(r#"<?php
$closure = function($param) { return "this is a closure"; };
$rf = new ReflectionFunction($closure);
var_dump($rf->getClosureScopeClass());

Class A {
    public static function getClosure() {
        return function($param) { return "this is a closure"; };
    }
}

$closure = A::getClosure();
$rf = new ReflectionFunction($closure);
var_dump($rf->getClosureScopeClass());
echo "Done!\n";
"#, &[], false);
    assert_format_bytes(&out, b"NULL\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"A\"\n}\nDone!\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getClosureThis.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getclosurethis() {
    let out = run_case(r#"<?php
$closure = function($param) { return "this is a closure"; };
$rf = new ReflectionFunction($closure);
var_dump($rf->getClosureThis());
echo "Done!\n";
"#, &[], false);
    assert_bytes(&out, b"NULL\nDone!\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getClosureUsedVariables.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getclosureusedvariables() {
    let out = run_case(r#"<?php
$reflector = new ReflectionFunction("strlen");

var_dump($reflector->getClosureUsedVariables());

$function = function() {
    static $one = 1;
};

$reflector = new ReflectionFunction($function);

var_dump($reflector->getClosureUsedVariables());

$one = 1;
$two = 2;

$function = function() use ($one, $two) {
    static $three = 3;
};

$reflector = new ReflectionFunction($function);

var_dump($reflector->getClosureUsedVariables());

$function = fn() => $three = [$one];

$reflector = new ReflectionFunction($function);

var_dump($reflector->getClosureUsedVariables());

$function = function() use (&$one) {
    static $three = 3;
};

$reflector = new ReflectionFunction($function);

var_dump($reflector->getClosureUsedVariables());
"#, &[], false);
    assert_bytes(&out, b"array(0) {\n}\narray(0) {\n}\narray(2) {\n  [\"one\"]=>\n  int(1)\n  [\"two\"]=>\n  int(2)\n}\narray(1) {\n  [\"one\"]=>\n  int(1)\n}\narray(1) {\n  [\"one\"]=>\n  &int(1)\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getClosure_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getclosure_basic() {
    let out = run_case(r#"<?php
echo "*** Testing ReflectionFunction::getClosure() : basic functionality ***\n";

function foo()
{
    var_dump( "Inside foo function" );
}

function bar( $arg )
{
    var_dump( "Arg is " . $arg );
}

$func = new ReflectionFunction( 'foo' );
$closure = $func->getClosure();
$closure();

$func = new ReflectionFunction( 'bar' );
$closure = $func->getClosure();
$closure( 'succeeded' );

"#, &[], false);
    assert_bytes(&out, b"*** Testing ReflectionFunction::getClosure() : basic functionality ***\nstring(19) \"Inside foo function\"\nstring(16) \"Arg is succeeded\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getDocComment.001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getdoccomment_001() {
    let out = run_case(r#"<?php

/**
 * my doc comment
 */
function foo () {
    static $c;
    static $a = 1;
    static $b = "hello";
    $d = 5;
}

/***
 * not a doc comment
 */
function bar () {}


function dumpFuncInfo($name) {
    $funcInfo = new ReflectionFunction($name);
    var_dump($funcInfo->getDocComment());
}

dumpFuncInfo('foo');
dumpFuncInfo('bar');
dumpFuncInfo('extract');

"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_format_bytes(&out, b"string(%d) \"/**\n * my doc comment\n */\"\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getExtension.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getextension() {
    let out = run_case(r#"<?php
function foo () {}

$function = new ReflectionFunction('sort');
var_dump($function->getExtension());

$function = new ReflectionFunction('foo');
var_dump($function->getExtension());
"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionExtension)#%i (1) {\n  [\"name\"]=>\n  string(8) \"standard\"\n}\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getExtensionName.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getextensionname() {
    let out = run_case(r#"<?php
function foo() {}

$function = new ReflectionFunction('sort');
var_dump($function->getExtensionName());

$function = new ReflectionFunction('foo');
var_dump($function->getExtensionName());
"#, &[], false);
    assert_bytes(&out, b"string(8) \"standard\"\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getFileName.001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getfilename_001() {
    let out = run_case(r#"<?php

include "included4.inc";

$funcInfo = new ReflectionFunction('g');
var_dump($funcInfo->getFileName());

"#, &[], false);
    assert_format_bytes(&out, b"%sincluded4.inc\n%d\nstring(%d) \"%sincluded4.inc\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getFileName.002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getfilename_002() {
    let out = run_case(r#"<?php

/**
 * my doc comment
 */
function foo () {
    static $c;
    static $a = 1;
    static $b = "hello";
    $d = 5;
}

/***
 * not a doc comment
 */
function bar () {}


function dumpFuncInfo($name) {
    $funcInfo = new ReflectionFunction($name);
    var_dump($funcInfo->getFileName());
}

dumpFuncInfo('foo');
dumpFuncInfo('bar');
dumpFuncInfo('extract');

"#, &[], false);
    assert_format_bytes(&out, b"string(%d) \"%sReflectionFunction_getFileName.002.php\"\nstring(%d) \"%sReflectionFunction_getFileName.002.php\"\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_getNamespaceName.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_getnamespacename() {
    let out = run_case(r#"<?php
namespace A\B;
function foo() {}

$function = new \ReflectionFunction('sort');
var_dump($function->inNamespace());
var_dump($function->getName());
var_dump($function->getNamespaceName());
var_dump($function->getShortName());

$function = new \ReflectionFunction('A\\B\\foo');
var_dump($function->inNamespace());
var_dump($function->getName());
var_dump($function->getNamespaceName());
var_dump($function->getShortName());
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nstring(4) \"sort\"\nstring(0) \"\"\nstring(4) \"sort\"\nbool(true)\nstring(7) \"A\\B\\foo\"\nstring(3) \"A\\B\"\nstring(3) \"foo\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_isAnonymous.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_isanonymous() {
    let out = run_case(r#"<?php
$rf = new ReflectionFunction(function() {});
var_dump($rf->isAnonymous());

$rf = new ReflectionFunction('strlen');
var_dump($rf->isAnonymous());

$rf = new ReflectionFunction(strlen(...));
var_dump($rf->isAnonymous());
"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_isClosure_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_isclosure_basic() {
    let out = run_case(r#"<?php
$closure = function($param) { return "this is a closure"; };
$rc = new ReflectionFunction($closure);
var_dump($rc->isClosure());
"#, &[], false);
    assert_bytes(&out, b"bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_isDeprecated_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_isdeprecated_basic() {
    let out = run_case(r#"<?php
// We currently don't have any deprecated functions :/
$rc = new ReflectionFunction('var_dump');
var_dump($rc->isDeprecated());
"#, &[], false);
    assert_bytes(&out, b"bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_isDeprecated_magic_call.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_isdeprecated_magic_call() {
    let out = run_case(r#"<?php

class Clazz {
	#[\Deprecated]
	function __call(string $name, array $params) {
	}

	#[\Deprecated("due to some reason")]
	static function __callStatic(string $name, array $params) {
	}
}

$foo = new Clazz;
$closure = Closure::fromCallable([$foo, 'test']);

$rc = new ReflectionFunction($closure);
var_dump($rc->getAttributes()[0]->newInstance());
var_dump($rc->isDeprecated());

$closure = $foo->test(...);

$rc = new ReflectionFunction($closure);
var_dump($rc->getAttributes()[0]->newInstance());
var_dump($rc->isDeprecated());

$closure = Closure::fromCallable('Clazz::test');

$rc = new ReflectionFunction($closure);
var_dump($rc->getAttributes()[0]->newInstance());
var_dump($rc->isDeprecated());

$closure = Clazz::test(...);

$rc = new ReflectionFunction($closure);
var_dump($rc->getAttributes()[0]->newInstance());
var_dump($rc->isDeprecated());

"#, &[], false);
    assert_format_bytes(&out, b"object(Deprecated)#%d (2) {\n  [\"message\"]=>\n  NULL\n  [\"since\"]=>\n  NULL\n}\nbool(true)\nobject(Deprecated)#%d (2) {\n  [\"message\"]=>\n  NULL\n  [\"since\"]=>\n  NULL\n}\nbool(true)\nobject(Deprecated)#%d (2) {\n  [\"message\"]=>\n  string(18) \"due to some reason\"\n  [\"since\"]=>\n  NULL\n}\nbool(true)\nobject(Deprecated)#%d (2) {\n  [\"message\"]=>\n  string(18) \"due to some reason\"\n  [\"since\"]=>\n  NULL\n}\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_isDeprecated_userland.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_isdeprecated_userland() {
    let out = run_case(r#"<?php

#[\Deprecated]
function test() {
}

$r = new ReflectionFunction('test');

var_dump($r->isDeprecated());

"#, &[], false);
    assert_format_bytes(&out, b"bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_isDisabled_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_isdisabled_basic() {
    let out = run_case(r#"<?php
try {
    $rf = new ReflectionFunction('is_file');
    var_dump($rf->isDisabled());
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}

$rf = new ReflectionFunction('is_string');
var_dump($rf->isDisabled());
"#, &[(r#"disable_functions"#, r#"is_file"#)], false);
    assert_format_bytes(&out, b"Function is_file() does not exist\n\nDeprecated: Method ReflectionFunction::isDisabled() is deprecated since 8.0, as ReflectionFunction can no longer be constructed for disabled functions in %s on line %d\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_isGenerator_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_isgenerator_basic() {
    let out = run_case(r#"<?php

$closure1 = function() {return "this is a closure"; };
$closure2 = function($param) {
    yield $param;
};

$rf1 = new ReflectionFunction($closure1);
var_dump($rf1->isGenerator());

$rf2 = new ReflectionFunction($closure2);
var_dump($rf2->isGenerator());

function func1() {
    return 'func1';
}

function func2() {
    yield 'func2';
}

$rf1 = new ReflectionFunction('func1');
var_dump($rf1->isGenerator());

$rf2 = new ReflectionFunction('func2');
var_dump($rf2->isGenerator());


class Foo {
    public function f1() {
    }

    public function f2() {
        yield;
    }
}

$rc = new ReflectionClass('Foo');
foreach($rc->getMethods() as $m) {
    var_dump($m->isGenerator());
}
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionFunction_isVariadic_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionfunction_isvariadic_basic() {
    let out = run_case(r#"<?php

function test1($args) {}
function test2(...$args) {}
function test3($arg, ...$args) {}

var_dump((new ReflectionFunction('test1'))->isVariadic());
var_dump((new ReflectionFunction('test2'))->isVariadic());
var_dump((new ReflectionFunction('test3'))->isVariadic());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionGenerator_after_termination.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectiongenerator_after_termination() {
    let out = run_case(r#"<?php

function foo() {
    yield;
}

$gens = [
    (new class() {
        function a() {
            yield from foo();
        }
    })->a(),
    (function() {
        yield;
    })(),
    foo(),
];

foreach ($gens as $gen) {
    foreach ($gen as $dummy);

    $ref = new ReflectionGenerator($gen);
    echo $ref->getFunction()->getName(), PHP_EOL;
}

"#, &[], false);
    assert_format_bytes(&out, b"a\n{closure:%s:%d}\nfoo\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionGenerator_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectiongenerator_basic() {
    let out = run_case(r#"<?php

function foo() {
    yield;
}

$gens = [
    (new class() {
        function a() {
            yield from foo();
        }
    })->a(),
    (function() {
        yield;
    })(),
    foo(),
];

foreach ($gens as $gen) {
    var_dump($gen);

    $gen->valid(); // start Generator
    $ref = new ReflectionGenerator($gen);

    var_dump($ref->getTrace());
    var_dump($ref->getExecutingLine());
    var_dump($ref->getExecutingFile());
    var_dump($ref->getExecutingGenerator());
    var_dump($ref->getFunction());
    var_dump($ref->getThis());
}

"#, &[], false);
    assert_format_bytes(&out, b"object(Generator)#%d (1) {\n  [\"function\"]=>\n  string(%d) \"class@anonymous%s::a\"\n}\narray(2) {\n  [0]=>\n  array(4) {\n    [\"file\"]=>\n    string(%d) \"%s\"\n    [\"line\"]=>\n    int(%d)\n    [\"function\"]=>\n    string(3) \"foo\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [1]=>\n  array(5) {\n    [\"function\"]=>\n    string(1) \"a\"\n    [\"class\"]=>\n    string(%d) \"class@anonymous%s\"\n    [\"object\"]=>\n    object(class@anonymous)#%d (0) {\n    }\n    [\"type\"]=>\n    string(2) \"->\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\nint(%d)\nstring(%d) \"%sReflectionGenerator_basic.%s\"\nobject(Generator)#%d (1) {\n  [\"function\"]=>\n  string(3) \"foo\"\n}\nobject(ReflectionMethod)#8 (2) {\n  [\"name\"]=>\n  string(1) \"a\"\n  [\"class\"]=>\n  string(%d) \"class@anonymous%s\"\n}\nobject(class@anonymous)#1 (0) {\n}\nobject(Generator)#%d (1) {\n  [\"function\"]=>\n  string(%d) \"{closure:%s:%d}\"\n}\narray(1) {\n  [0]=>\n  array(2) {\n    [\"function\"]=>\n    string(%d) \"{closure:%s:%d}\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\nint(%d)\nstring(%d) \"%sReflectionGenerator_basic.%s\"\nobject(Generator)#%d (1) {\n  [\"function\"]=>\n  string(%d) \"{closure:%s:%d}\"\n}\nobject(ReflectionFunction)#7 (1) {\n  [\"name\"]=>\n  string(%d) \"{closure:%s:%d}\"\n}\nNULL\nobject(Generator)#%d (1) {\n  [\"function\"]=>\n  string(3) \"foo\"\n}\narray(1) {\n  [0]=>\n  array(2) {\n    [\"function\"]=>\n    string(3) \"foo\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\nint(%d)\nstring(%d) \"%sReflectionGenerator_basic.%s\"\nobject(Generator)#%d (1) {\n  [\"function\"]=>\n  string(3) \"foo\"\n}\nobject(ReflectionFunction)#8 (1) {\n  [\"name\"]=>\n  string(3) \"foo\"\n}\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionGenerator_getFunction.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectiongenerator_getfunction() {
    let out = run_case(r#"<?php

function foo() {
    yield;
}

$gens = [
    (new class() {
        function a() {
            yield from foo();
        }
    })->a(),
    (function() {
        yield;
    })(),
    foo(),
];

foreach ($gens as $gen) {
    $ref = new ReflectionGenerator($gen);

    echo "Before: ", $ref->getFunction()->getName(), PHP_EOL;

    foreach ($gen as $dummy) {
        echo "Inside: ", $ref->getFunction()->getName(), PHP_EOL;
    }

    echo "After: ", $ref->getFunction()->getName(), PHP_EOL;
}

"#, &[], false);
    assert_format_bytes(&out, b"Before: a\nInside: a\nAfter: a\nBefore: {closure:%s:%d}\nInside: {closure:%s:%d}\nAfter: {closure:%s:%d}\nBefore: foo\nInside: foo\nAfter: foo\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionGenerator_getTrace.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectiongenerator_gettrace() {
    let out = run_case(r#"<?php

function foo() {
    yield 1;
    yield 2;
}

function bar()
{
    yield from foo();
}

function baz()
{
    yield from bar();
}

$gen = baz();
$gen->valid();

var_dump((new ReflectionGenerator($gen))->getTrace());

"#, &[], false);
    assert_format_bytes(&out, b"array(3) {\n  [0]=>\n  array(4) {\n    [\"file\"]=>\n    string(%d) \"%s\"\n    [\"line\"]=>\n    int(%d)\n    [\"function\"]=>\n    string(3) \"foo\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [1]=>\n  array(4) {\n    [\"file\"]=>\n    string(%d) \"%s\"\n    [\"line\"]=>\n    int(%d)\n    [\"function\"]=>\n    string(3) \"bar\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [2]=>\n  array(2) {\n    [\"function\"]=>\n    string(3) \"baz\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionGenerator_in_Generator.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectiongenerator_in_generator() {
    let out = run_case(r#"<?php

function call(ReflectionGenerator $ref, $method, $rec = true) {
    if ($rec) {
        call($ref, $method, false);
        return;
    }
    var_dump($ref->$method());
}

function doCalls(ReflectionGenerator $ref) {
    call($ref, "getTrace");
    call($ref, "getExecutingLine");
    call($ref, "getExecutingFile");
    call($ref, "getExecutingGenerator");
    call($ref, "getFunction");
    call($ref, "getThis");
}

($gen = (function() use (&$gen) {
    $ref = new ReflectionGenerator($gen);

    doCalls($ref);

    yield from (function() use ($ref) {
        doCalls($ref);
        yield; // Generator !
    })();
})())->next();

"#, &[], false);
    assert_format_bytes(&out, b"array(1) {\n  [0]=>\n  array(2) {\n    [\"function\"]=>\n    string(%d) \"{closure:%s:%d}\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\nint(%d)\nstring(%d) \"%sReflectionGenerator_in_Generator.%s\"\nobject(Generator)#%d (1) {\n  [\"function\"]=>\n  string(%d) \"{closure:%s:%d}\"\n}\nobject(ReflectionFunction)#4 (1) {\n  [\"name\"]=>\n  string(%d) \"{closure:%s:%d}\"\n}\nNULL\narray(2) {\n  [0]=>\n  array(4) {\n    [\"file\"]=>\n    string(%d) \"%s\"\n    [\"line\"]=>\n    int(%d)\n    [\"function\"]=>\n    string(%d) \"{closure:%s:%d}\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n  [1]=>\n  array(2) {\n    [\"function\"]=>\n    string(%d) \"{closure:%s:%d}\"\n    [\"args\"]=>\n    array(0) {\n    }\n  }\n}\nint(%d)\nstring(%d) \"%sReflectionGenerator_in_Generator.%s\"\nobject(Generator)#%d (1) {\n  [\"function\"]=>\n  string(%d) \"{closure:%s:%d}\"\n}\nobject(ReflectionFunction)#6 (1) {\n  [\"name\"]=>\n  string(%d) \"{closure:%s:%d}\"\n}\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionGenerator_isClosed.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectiongenerator_isclosed() {
    let out = run_case(r#"<?php

function empty_generator() {
    return;
    yield;
}

$gens = [
    (function() {
        yield;
    })(),
    empty_generator(),
];

foreach ($gens as $gen) {
    $ref = new ReflectionGenerator($gen);
    var_dump($ref->getExecutingLine());
    var_dump($ref->isClosed());
    var_dump($ref->getExecutingLine());
    foreach ($gen as $dummy);
    var_dump($ref->isClosed());
    try {
        var_dump($ref->getExecutingLine());
    } catch (\Exception $e) {
        echo $e->getMessage(), PHP_EOL;
    }

    echo PHP_EOL;
}

"#, &[], false);
    assert_bytes(&out, b"int(9)\nbool(false)\nint(9)\nbool(true)\nCannot fetch information from a closed Generator\n\nint(3)\nbool(false)\nint(3)\nbool(true)\nCannot fetch information from a closed Generator\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionGenerator_isClosed_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectiongenerator_isclosed_002() {
    let out = run_case(r#"<?php

function empty_generator() {
    return;
    yield;
}

$gens = [
    (function() {
        yield;
    })(),
    empty_generator(),
];

foreach ($gens as $gen) {
    $ref = new ReflectionGenerator($gen);
    var_dump($ref->isClosed());
    var_dump($gen->valid());
    var_dump($ref->isClosed());
    try {
        var_dump($ref->getExecutingLine());
    } catch (\Exception $e) {
        echo $e->getMessage(), PHP_EOL;
    }

    echo PHP_EOL;
}

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\nbool(false)\nint(10)\n\nbool(false)\nbool(false)\nbool(true)\nCannot fetch information from a closed Generator\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_006.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_006() {
    let out = run_case(r#"<?php

try {
    new ReflectionMethod();
} catch (ArgumentCountError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}
try {
    new ReflectionMethod('a', 'b', 'c');
} catch (ArgumentCountError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}

"#, &[], false);
    assert_bytes(&out, b"Ok - ReflectionMethod::__construct() expects at least 1 argument, 0 given\nOk - ReflectionMethod::__construct() expects at most 2 arguments, 3 given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_basic1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_basic1() {
    let out = run_case(r#"<?php

function reflectMethod($class, $method) {
    $methodInfo = new ReflectionMethod($class, $method);
    echo "**********************************\n";
    echo "Reflecting on method $class::$method()\n\n";
    echo "\nisFinal():\n";
    var_dump($methodInfo->isFinal());
    echo "\nisAbstract():\n";
    var_dump($methodInfo->isAbstract());
    echo "\nisPublic():\n";
    var_dump($methodInfo->isPublic());
    echo "\nisPrivate():\n";
    var_dump($methodInfo->isPrivate());
    echo "\nisProtected():\n";
    var_dump($methodInfo->isProtected());
    echo "\nisStatic():\n";
    var_dump($methodInfo->isStatic());
    echo "\nisConstructor():\n";
    var_dump($methodInfo->isConstructor());
    echo "\nisDestructor():\n";
    var_dump($methodInfo->isDestructor());
    echo "\n**********************************\n";
}

class TestClass
{
    public function foo() {
        echo "Called foo()\n";
    }

    static function stat() {
        echo "Called stat()\n";
    }

    private function priv() {
        echo "Called priv()\n";
    }

    protected function prot() {}

    public function __destruct() {}
}

class DerivedClass extends TestClass {}

interface TestInterface {
    public function int();
    public function __construct($arg);
    public function __destruct();
}

trait TestTrait {
    public abstract function __construct();
    public function __destruct() {
    }
}

reflectMethod("DerivedClass", "foo");
reflectMethod("TestClass", "stat");
reflectMethod("TestClass", "priv");
reflectMethod("TestClass", "prot");
reflectMethod("DerivedClass", "prot");
reflectMethod("TestInterface", "int");
reflectMethod("ReflectionProperty", "__construct");
reflectMethod("TestClass", "__destruct");
reflectMethod("TestInterface", "__construct");
reflectMethod("TestInterface", "__destruct");
reflectMethod("TestTrait", "__construct");
reflectMethod("TestTrait", "__destruct");

"#, &[], false);
    assert_bytes(&out, b"**********************************\nReflecting on method DerivedClass::foo()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(false)\n\nisPublic():\nbool(true)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(false)\n\nisDestructor():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method TestClass::stat()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(false)\n\nisPublic():\nbool(true)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(true)\n\nisConstructor():\nbool(false)\n\nisDestructor():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method TestClass::priv()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(false)\n\nisPublic():\nbool(false)\n\nisPrivate():\nbool(true)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(false)\n\nisDestructor():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method TestClass::prot()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(false)\n\nisPublic():\nbool(false)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(true)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(false)\n\nisDestructor():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method DerivedClass::prot()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(false)\n\nisPublic():\nbool(false)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(true)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(false)\n\nisDestructor():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method TestInterface::int()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(true)\n\nisPublic():\nbool(true)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(false)\n\nisDestructor():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method ReflectionProperty::__construct()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(false)\n\nisPublic():\nbool(true)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(true)\n\nisDestructor():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method TestClass::__destruct()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(false)\n\nisPublic():\nbool(true)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(false)\n\nisDestructor():\nbool(true)\n\n**********************************\n**********************************\nReflecting on method TestInterface::__construct()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(true)\n\nisPublic():\nbool(true)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(true)\n\nisDestructor():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method TestInterface::__destruct()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(true)\n\nisPublic():\nbool(true)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(false)\n\nisDestructor():\nbool(true)\n\n**********************************\n**********************************\nReflecting on method TestTrait::__construct()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(true)\n\nisPublic():\nbool(true)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(true)\n\nisDestructor():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method TestTrait::__destruct()\n\n\nisFinal():\nbool(false)\n\nisAbstract():\nbool(false)\n\nisPublic():\nbool(true)\n\nisPrivate():\nbool(false)\n\nisProtected():\nbool(false)\n\nisStatic():\nbool(false)\n\nisConstructor():\nbool(false)\n\nisDestructor():\nbool(true)\n\n**********************************\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_basic2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_basic2() {
    let out = run_case(r#"<?php

function reflectMethod($class, $method) {
    $methodInfo = new ReflectionMethod($class, $method);
    echo "**********************************\n";
    echo "Reflecting on method $class::$method()\n\n";
    echo "__toString():\n";
    var_dump($methodInfo->__toString());
    echo "\n**********************************\n";
}

class TestClass
{
    public function foo() {
        echo "Called foo()\n";
    }

    static function stat() {
        echo "Called stat()\n";
    }

    private function priv() {
        echo "Called priv()\n";
    }

    protected function prot() {}

    public function __destruct() {}
}

class DerivedClass extends TestClass {}

interface TestInterface {
    public function int();
}

reflectMethod("DerivedClass", "foo");
reflectMethod("TestClass", "stat");
reflectMethod("TestClass", "priv");
reflectMethod("TestClass", "prot");
reflectMethod("DerivedClass", "prot");
reflectMethod("TestInterface", "int");
reflectMethod("ReflectionProperty", "__construct");
reflectMethod("TestClass", "__destruct");

"#, &[], false);
    assert_format_bytes(&out, b"**********************************\nReflecting on method DerivedClass::foo()\n\n__toString():\nstring(%d) \"Method [ <user, inherits TestClass> public method foo ] {\n  @@ %s 14 - 16\n}\n\"\n\n**********************************\n**********************************\nReflecting on method TestClass::stat()\n\n__toString():\nstring(%d) \"Method [ <user> static public method stat ] {\n  @@ %s 18 - 20\n}\n\"\n\n**********************************\n**********************************\nReflecting on method TestClass::priv()\n\n__toString():\nstring(%d) \"Method [ <user> private method priv ] {\n  @@ %s 22 - 24\n}\n\"\n\n**********************************\n**********************************\nReflecting on method TestClass::prot()\n\n__toString():\nstring(%d) \"Method [ <user> protected method prot ] {\n  @@ %s 26 - 26\n}\n\"\n\n**********************************\n**********************************\nReflecting on method DerivedClass::prot()\n\n__toString():\nstring(%d) \"Method [ <user, inherits TestClass> protected method prot ] {\n  @@ %s 26 - 26\n}\n\"\n\n**********************************\n**********************************\nReflecting on method TestInterface::int()\n\n__toString():\nstring(%d) \"Method [ <user> abstract public method int ] {\n  @@ %s 34 - 34\n}\n\"\n\n**********************************\n**********************************\nReflecting on method ReflectionProperty::__construct()\n\n__toString():\nstring(%d) \"Method [ <internal:Reflection, ctor> public method __construct ] {\n\n  - Parameters [2] {\n    Parameter #0 [ <required> object|string $class ]\n    Parameter #1 [ <required> string $property ]\n  }\n}\n\"\n\n**********************************\n**********************************\nReflecting on method TestClass::__destruct()\n\n__toString():\nstring(%d) \"Method [ <user> public method __destruct ] {\n  @@ %s 28 - 28\n}\n\"\n\n**********************************\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_basic3.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_basic3() {
    let out = run_case(r#"<?php

function reflectMethod($class, $method) {
    $methodInfo = new ReflectionMethod($class, $method);
    echo "**********************************\n";
    echo "Reflecting on method $class::$method()\n\n";
    echo "\ngetName():\n";
    var_dump($methodInfo->getName());
    echo "\nisInternal():\n";
    var_dump($methodInfo->isInternal());
    echo "\nisUserDefined():\n";
    var_dump($methodInfo->isUserDefined());
    echo "\n**********************************\n";
}

class TestClass
{
    public function foo() {
        echo "Called foo()\n";
    }

    static function stat() {
        echo "Called stat()\n";
    }

    private function priv() {
        echo "Called priv()\n";
    }

    protected function prot() {}

    public function __destruct() {}
}

class DerivedClass extends TestClass {}

interface TestInterface {
    public function int();
}

reflectMethod("DerivedClass", "foo");
reflectMethod("TestClass", "stat");
reflectMethod("TestClass", "priv");
reflectMethod("TestClass", "prot");
reflectMethod("DerivedClass", "prot");
reflectMethod("TestInterface", "int");
reflectMethod("ReflectionProperty", "__construct");
reflectMethod("TestClass", "__destruct");


"#, &[], false);
    assert_bytes(&out, b"**********************************\nReflecting on method DerivedClass::foo()\n\n\ngetName():\nstring(3) \"foo\"\n\nisInternal():\nbool(false)\n\nisUserDefined():\nbool(true)\n\n**********************************\n**********************************\nReflecting on method TestClass::stat()\n\n\ngetName():\nstring(4) \"stat\"\n\nisInternal():\nbool(false)\n\nisUserDefined():\nbool(true)\n\n**********************************\n**********************************\nReflecting on method TestClass::priv()\n\n\ngetName():\nstring(4) \"priv\"\n\nisInternal():\nbool(false)\n\nisUserDefined():\nbool(true)\n\n**********************************\n**********************************\nReflecting on method TestClass::prot()\n\n\ngetName():\nstring(4) \"prot\"\n\nisInternal():\nbool(false)\n\nisUserDefined():\nbool(true)\n\n**********************************\n**********************************\nReflecting on method DerivedClass::prot()\n\n\ngetName():\nstring(4) \"prot\"\n\nisInternal():\nbool(false)\n\nisUserDefined():\nbool(true)\n\n**********************************\n**********************************\nReflecting on method TestInterface::int()\n\n\ngetName():\nstring(3) \"int\"\n\nisInternal():\nbool(false)\n\nisUserDefined():\nbool(true)\n\n**********************************\n**********************************\nReflecting on method ReflectionProperty::__construct()\n\n\ngetName():\nstring(11) \"__construct\"\n\nisInternal():\nbool(true)\n\nisUserDefined():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method TestClass::__destruct()\n\n\ngetName():\nstring(10) \"__destruct\"\n\nisInternal():\nbool(false)\n\nisUserDefined():\nbool(true)\n\n**********************************\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_basic4.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_basic4() {
    let out = run_case(r#"<?php

function reflectMethod($class, $method) {
    $methodInfo = new ReflectionMethod($class, $method);
    echo "**********************************\n";
    echo "Reflecting on method $class::$method()\n\n";
    echo "\ngetFileName():\n";
    var_dump($methodInfo->getFileName());
    echo "\ngetStartLine():\n";
    var_dump($methodInfo->getStartLine());
    echo "\ngetEndLine():\n";
    var_dump($methodInfo->getEndLine());
    echo "\n**********************************\n";
}

class TestClass
{
    public function foo() {


        echo "Called foo()\n";


    }

    static function stat() {
        echo "Called stat()\n";
    }

    private function priv() {
        echo "Called priv()\n";
    }

    protected function prot() {}

    public function __destruct() {}
}

class DerivedClass extends TestClass {}

interface TestInterface {
    public function int();
}

reflectMethod("DerivedClass", "foo");
reflectMethod("TestClass", "stat");
reflectMethod("TestClass", "priv");
reflectMethod("TestClass", "prot");
reflectMethod("DerivedClass", "prot");
reflectMethod("TestInterface", "int");
reflectMethod("ReflectionProperty", "__construct");
reflectMethod("TestClass", "__destruct");

"#, &[], false);
    assert_format_bytes(&out, b"**********************************\nReflecting on method DerivedClass::foo()\n\n\ngetFileName():\nstring(%d) \"%sReflectionMethod_basic4.php\"\n\ngetStartLine():\nint(18)\n\ngetEndLine():\nint(24)\n\n**********************************\n**********************************\nReflecting on method TestClass::stat()\n\n\ngetFileName():\nstring(%d) \"%sReflectionMethod_basic4.php\"\n\ngetStartLine():\nint(26)\n\ngetEndLine():\nint(28)\n\n**********************************\n**********************************\nReflecting on method TestClass::priv()\n\n\ngetFileName():\nstring(%d) \"%sReflectionMethod_basic4.php\"\n\ngetStartLine():\nint(30)\n\ngetEndLine():\nint(32)\n\n**********************************\n**********************************\nReflecting on method TestClass::prot()\n\n\ngetFileName():\nstring(%d) \"%sReflectionMethod_basic4.php\"\n\ngetStartLine():\nint(34)\n\ngetEndLine():\nint(34)\n\n**********************************\n**********************************\nReflecting on method DerivedClass::prot()\n\n\ngetFileName():\nstring(%d) \"%sReflectionMethod_basic4.php\"\n\ngetStartLine():\nint(34)\n\ngetEndLine():\nint(34)\n\n**********************************\n**********************************\nReflecting on method TestInterface::int()\n\n\ngetFileName():\nstring(%d) \"%sReflectionMethod_basic4.php\"\n\ngetStartLine():\nint(42)\n\ngetEndLine():\nint(42)\n\n**********************************\n**********************************\nReflecting on method ReflectionProperty::__construct()\n\n\ngetFileName():\nbool(false)\n\ngetStartLine():\nbool(false)\n\ngetEndLine():\nbool(false)\n\n**********************************\n**********************************\nReflecting on method TestClass::__destruct()\n\n\ngetFileName():\nstring(%d) \"%sReflectionMethod_basic4.php\"\n\ngetStartLine():\nint(36)\n\ngetEndLine():\nint(36)\n\n**********************************\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_constructor_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_constructor_basic() {
    let out = run_case(r#"<?php

class NewCtor {
    function __construct() {
        echo "In " . __METHOD__ . "\n";
    }

}
echo "New-style constructor:\n";
$methodInfo = new ReflectionMethod("NewCtor", "__construct");
var_dump($methodInfo->isConstructor());

class ExtendsNewCtor extends NewCtor {
}
echo "\nInherited new-style constructor\n";
$methodInfo = ReflectionMethod::createFromMethodName("ExtendsNewCtor::__construct");
var_dump($methodInfo->isConstructor());

class X {
    function Y() {
        echo "In " . __METHOD__ . "\n";
    }
}
echo "\nNot a constructor:\n";
$methodInfo = ReflectionMethod::createFromMethodName("X::Y");
var_dump($methodInfo->isConstructor());

class Y extends X {
}
echo "\nInherited method of the same name as the class:\n";
$methodInfo = ReflectionMethod::createFromMethodName("Y::Y");
var_dump($methodInfo->isConstructor());

"#, &[], false);
    assert_bytes(&out, b"New-style constructor:\nbool(true)\n\nInherited new-style constructor\nbool(true)\n\nNot a constructor:\nbool(false)\n\nInherited method of the same name as the class:\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_constructor_error1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_constructor_error1() {
    let out = run_case(r#"<?php

class TestClass
{
    public function foo() {
    }
}


try {
    echo "\nWrong type of argument (bool):\n";
    $methodInfo = new ReflectionMethod(true);
} catch (Exception $e) {
    print $e->__toString();
}
try {
    echo "\nWrong type of argument (int):\n";
    $methodInfo = new ReflectionMethod(3);
} catch (Exception $e) {
    print $e->__toString();
}
try {
    echo "\nWrong type of argument (bool, string):\n";
    $methodInfo = new ReflectionMethod(true, "foo");
} catch (Exception $e) {
    print $e->__toString();
}
try {
    echo "\nWrong type of argument (string, bool):\n";
    $methodInfo = new ReflectionMethod('TestClass', true);
} catch (Exception $e) {
    print $e->__toString();
}
try {
    echo "\nNo method given:\n";
    $methodInfo = new ReflectionMethod("TestClass");
} catch (Exception $e) {
    print $e->__toString();
}
try {
    echo "\nClass and Method in same string, bad method name:\n";
    $methodInfo = new ReflectionMethod("TestClass::foop::dedoop");
} catch (Exception $e) {
    print $e->__toString();
}
try {
    echo "\nClass and Method in same string, bad class name:\n";
    $methodInfo = new ReflectionMethod("TestCla::foo");
} catch (Exception $e) {
    print $e->__toString();
}
try {
    echo "\nClass and Method in same string (ok):\n";
    $methodInfo = new ReflectionMethod("TestClass::foo");
} catch (Exception $e) {
    print $e->__toString();
}

"#, &[], false);
    assert_format_bytes(&out, b"Wrong type of argument (bool):\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nReflectionException: ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be a valid method name in %s:%d\nStack trace:\n#0 %s ReflectionMethod->__construct('1')\n#1 {main}\nWrong type of argument (int):\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nReflectionException: ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be a valid method name in %s:%d\nStack trace:\n#0 %s ReflectionMethod->__construct('3')\n#1 {main}\nWrong type of argument (bool, string):\nReflectionException: Class \"1\" does not exist in %s:%d\nStack trace:\n#0 %s ReflectionMethod->__construct('1', 'foo')\n#1 {main}\nWrong type of argument (string, bool):\nReflectionException: Method TestClass::1() does not exist in %s:%d\nStack trace:\n#0 %s ReflectionMethod->__construct('TestClass', '1')\n#1 {main}\nNo method given:\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nReflectionException: ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be a valid method name in %s:%d\nStack trace:\n#0 %s ReflectionMethod->__construct('TestClass')\n#1 {main}\nClass and Method in same string, bad method name:\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nReflectionException: Method TestClass::foop::dedoop() does not exist in %s:%d\nStack trace:\n#0 %s ReflectionMethod->__construct('TestClass::foop...')\n#1 {main}\nClass and Method in same string, bad class name:\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\nReflectionException: Class \"TestCla\" does not exist in %s:%d\nStack trace:\n#0 %s ReflectionMethod->__construct('TestCla::foo')\n#1 {main}\nClass and Method in same string (ok):\n\nDeprecated: Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_constructor_error2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_constructor_error2() {
    let out = run_case(r#"<?php

class TestClass
{
    public function foo() {
    }
}


try {
    echo "Too few arguments:\n";
    $methodInfo = new ReflectionMethod();
} catch (ArgumentCountError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}
try {
    echo "\nToo many arguments:\n";
    $methodInfo = new ReflectionMethod("TestClass", "foo", true);
} catch (ArgumentCountError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}


try {
    //invalid class
    $methodInfo = new ReflectionMethod("InvalidClassName", "foo");
} catch (ReflectionException $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}


try {
    //invalid 1st param
    $methodInfo = new ReflectionMethod([], "foo");
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}

try{
    //invalid 2nd param
    $methodInfo = new ReflectionMethod("TestClass", []);
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}

"#, &[], false);
    assert_bytes(&out, b"Too few arguments:\nOk - ReflectionMethod::__construct() expects at least 1 argument, 0 given\n\nToo many arguments:\nOk - ReflectionMethod::__construct() expects at most 2 arguments, 3 given\nOk - Class \"InvalidClassName\" does not exist\nOk - ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be of type object|string, array given\nOk - ReflectionMethod::__construct(): Argument #2 ($method) must be of type ?string, array given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_createFromMethodName.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_createfrommethodname() {
    let out = run_case(r#"<?php

class Foo {
    public function bar() {}
}

class MyReflectionMethod extends ReflectionMethod {}

$m = MyReflectionMethod::createFromMethodName("Foo::bar");

var_dump($m);

try {
    $m = MyReflectionMethod::createFromMethodName("Foo::baz");
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_format_bytes(&out, b"object(MyReflectionMethod)#%d (%d) {\n  [\"name\"]=>\n  string(3) \"bar\"\n  [\"class\"]=>\n  string(3) \"Foo\"\n}\nMethod Foo::baz() does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_createFromMethodName_abstract.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_createfrommethodname_abstract() {
    let out = run_case(r#"<?php

class C {
    public function a() {}
}

abstract class R extends ReflectionMethod {}

try {
    R::createFromMethodName('C::a');
} catch (Throwable $e) {
    echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}

var_dump(ReflectionMethod::createFromMethodName('C::a')->name);

"#, &[], false);
    assert_bytes(&out, b"Error: Cannot instantiate abstract class R\nstring(1) \"a\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_createFromMethodName_anonymous_class.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_createfrommethodname_anonymous_class() {
    let out = run_case(r#"<?php

$obj = new class {
    public function m() { return 42; }
};

$name = (new ReflectionClass($obj))->getName();
var_dump(str_contains($name, "\0"));

$m = ReflectionMethod::createFromMethodName($name . '::m');
var_dump($m->getName(), $m->invoke($obj));

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nstring(1) \"m\"\nint(42)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_defaultArg.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_defaultarg() {
    let out = run_case(r#"<?php
Abstract class F {
    private function bar($a = self::class) {}
}

Trait T
{
    private function bar($a = self::class) {}
}


class B {
    use T;
}

echo new \ReflectionMethod('F', 'bar');
echo new \ReflectionMethod('T', 'bar');
echo new \ReflectionMethod('B', 'bar');
"#, &[], false);
    assert_format_bytes(&out, b"Method [ <user> private method bar ] {\n  @@ %s\n\n  - Parameters [1] {\n    Parameter #0 [ <optional> $a = 'F' ]\n  }\n}\nMethod [ <user> private method bar ] {\n  @@ %s\n\n  - Parameters [1] {\n    Parameter #0 [ <optional> $a = self::class ]\n  }\n}\nMethod [ <user> private method bar ] {\n  @@ %s\n\n  - Parameters [1] {\n    Parameter #0 [ <optional> $a = self::class ]\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_double_construct_closure.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_double_construct_closure() {
    let out = run_case(r#"<?php

function test(ReflectionMethod $r) {
    $r->__construct(function () {}, '__invoke');
}

$r = new ReflectionMethod(function () {}, '__invoke');
for ($i = 0; $i < 10; $i++) {
    test($r);
}

$before = memory_get_usage();
for ($i = 0; $i < 1000; $i++) {
    test($r);
}
$after = memory_get_usage();

var_dump($before === $after);
var_dump($r->name, $r->class);

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nstring(8) \"__invoke\"\nstring(7) \"Closure\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getClosureThis.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getclosurethis() {
    let out = run_case(r#"<?php
class StaticExample
{
    static function foo()
    {
        var_dump( "Static Example class, Hello World!" );
    }
}

class Example
{
    public $bar = 42;
    public function foo()
    {
        var_dump( "Example class, bar: " . $this->bar );
    }
}

// Initialize classes
$class = new ReflectionClass( 'Example' );
$staticclass = new ReflectionClass( 'StaticExample' );
$object = new Example();

$method = $staticclass->getMethod( 'foo' );
$closure = $method->getClosure();
$rf = new ReflectionFunction($closure);

var_dump($rf->getClosureThis());

$method = $class->getMethod( 'foo' );

$closure = $method->getClosure( $object );
$rf = new ReflectionFunction($closure);

var_dump($rf->getClosureThis());

echo "Done!\n";
"#, &[], false);
    assert_format_bytes(&out, b"NULL\nobject(Example)#%d (1) {\n  [\"bar\"]=>\n  int(42)\n}\nDone!\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getClosure_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getclosure_basic() {
    let out = run_case(r#"<?php
echo "*** Testing ReflectionMethod::getClosure() : basic functionality ***\n";

class StaticExample
{
    static function foo()
    {
        var_dump( "Static Example class, Hello World!" );
    }
}

class Example
{
    public $bar = 42;
    public function foo()
    {
        var_dump( "Example class, bar: " . $this->bar );
    }
}

// Initialize classes
$class = new ReflectionClass( 'Example' );
$staticclass = new ReflectionClass( 'StaticExample' );
$object = new Example();
$fakeobj = new StdClass();


$method = $staticclass->getMethod( 'foo' );
$closure = $method->getClosure();
$closure();

$method = $class->getMethod( 'foo' );

$closure = $method->getClosure( $object );
$closure();
$object->bar = 34;
$closure();

"#, &[], false);
    assert_bytes(&out, b"*** Testing ReflectionMethod::getClosure() : basic functionality ***\nstring(34) \"Static Example class, Hello World!\"\nstring(22) \"Example class, bar: 42\"\nstring(22) \"Example class, bar: 34\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getClosure_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getclosure_error() {
    let out = run_case(r#"<?php
echo "*** Testing ReflectionMethod::getClosure() : error conditions ***\n";

class StaticExample
{
    static function foo()
    {
        var_dump( "Static Example class, Hello World!" );
    }
}

class Example
{
    public $bar = 42;
    public function foo()
    {
        var_dump( "Example class, bar: " . $this->bar );
    }
}

// Initialize classes
$class = new ReflectionClass( 'Example' );
$staticclass = new ReflectionClass( 'StaticExample' );
$method = $class->getMethod( 'foo' );
$staticmethod = $staticclass->getMethod( 'foo' );
$object = new Example();
$fakeobj = new StdClass();

echo "\n-- Testing ReflectionMethod::getClosure() function with invalid object --\n";
try {
        var_dump( $method->getClosure( $fakeobj ) );
} catch( Exception $e ) {
        var_dump( $e->getMessage() );
}

"#, &[], false);
    assert_bytes(&out, b"*** Testing ReflectionMethod::getClosure() : error conditions ***\n\n-- Testing ReflectionMethod::getClosure() function with invalid object --\nstring(72) \"Given object is not an instance of the class this method was declared in\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getDeclaringClass_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getdeclaringclass_basic() {
    let out = run_case(r#"<?php

class A {
    function foo() {}
}

class B extends A {
    function bar() {}
}

$methodInfo = new ReflectionMethod('B', 'foo');
var_dump($methodInfo->getDeclaringClass());

$methodInfo = new ReflectionMethod('B', 'bar');
var_dump($methodInfo->getDeclaringClass());

"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"A\"\n}\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"B\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getDocComment_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getdoccomment_basic() {
    let out = run_case(r#"<?php
/**
 * My Doc Comment for A
 */
class A {
    /**
     * My Doc Comment for A::f
     */
    function f() {}

    /**
     * My Doc Comment for A::privf
     */
    private function privf() {}

    /** My Doc Comment for A::protStatf */
    protected static function protStatf() {}

    /**

     * My Doc Comment for A::finalStatPubf
     */
    final static public function finalStatPubf() {}

}


class B extends A {
    /*** Not a doc comment */
    function f() {}

    /** *
     * My Doc Comment for B::privf
     */




    private function privf() {}


    /** My Doc Comment for B::protStatf




    */
    protected static function protStatf() {}

}

foreach (array('A', 'B') as $class) {
    $rc = new ReflectionClass($class);
    $rms = $rc->getMethods();
    foreach ($rms as $rm) {
        echo "\n\n---> Doc comment for $class::" . $rm->getName() . "():\n";
        var_dump($rm->getDocComment());
    }
}
"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_format_bytes(&out, b"---> Doc comment for A::f():\nstring(%d) \"/**\n     * My Doc Comment for A::f\n     */\"\n\n\n---> Doc comment for A::privf():\nstring(%d) \"/**\n     * My Doc Comment for A::privf\n     */\"\n\n\n---> Doc comment for A::protStatf():\nstring(%d) \"/** My Doc Comment for A::protStatf */\"\n\n\n---> Doc comment for A::finalStatPubf():\nstring(%d) \"/**\n\n     * My Doc Comment for A::finalStatPubf\n     */\"\n\n\n---> Doc comment for B::f():\nbool(false)\n\n\n---> Doc comment for B::privf():\nstring(%d) \"/** *\n     * My Doc Comment for B::privf\n     */\"\n\n\n---> Doc comment for B::protStatf():\nstring(%d) \"/** My Doc Comment for B::protStatf\n\n\n\n\n    */\"\n\n\n---> Doc comment for B::finalStatPubf():\nstring(%d) \"/**\n\n     * My Doc Comment for A::finalStatPubf\n     */\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getDocComment_property_list.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getdoccomment_property_list() {
    let out = run_case(r#"<?php

class X {
    /**
     * doc 1
     */
    // Some comment
    public
        $x = "x",
        $y = 'y',
        /** doc 2 */
        $z = 'z'
    ;
}

$reflection = new ReflectionProperty('\X', 'x');
echo 'X::x', PHP_EOL;
var_dump($reflection->getDocComment());

$reflection = new ReflectionProperty('\X', 'y');
echo 'X::y', PHP_EOL;
var_dump($reflection->getDocComment());

$reflection = new ReflectionProperty('\X', 'z');
echo 'X::z', PHP_EOL;
var_dump($reflection->getDocComment());
"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_bytes(&out, b"X::x\nstring(24) \"/**\n     * doc 1\n     */\"\nX::y\nbool(false)\nX::z\nstring(12) \"/** doc 2 */\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getModifiers_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getmodifiers_basic() {
    let out = run_case(r#"<?php

function reflectMethodModifiers($class) {
    $classInfo = new reflectionClass($class);
    $methodArray = $classInfo->getMethods();

    foreach ($methodArray as $method) {
        echo "Modifiers for method $method->class::$method->name():\n";
        printf("0x%08x\n", $method->getModifiers());
        echo "\n\n";
    }
}

class TestClass
{
    public function foo() {
        echo "Called foo()\n";
    }

    static function stat() {
        echo "Called stat()\n";
    }

    private function priv() {
        echo "Called priv()\n";
    }

    protected function prot() {}

    public final function fin() {}

    public function __construct() {}

    public function __destruct() {}

    public function __call($a, $b) {}

    public static function __callStatic($a, $b) {}

    public function __clone() {}

    public function __get($a) {}

    public function __set($a, $b) {}

    public function __unset($a) {}

    public function __invoke() {}

    public function __isset($a) {}

    public function __tostring() {}

    public function __sleep() {}

    public function __wakeup() {}

    public static function __set_state($a) {}

    public function __autoload() {}

    public function __serialize() {}

    public function __unserialize($data) {}

    public function __debugInfo() {}
}

class DerivedClass extends TestClass {}

interface TestInterface {
    public function int();
    public function __clone();
}

abstract class AbstractClass {
    public abstract function foo();
}



reflectMethodModifiers("TestClass");
reflectMethodModifiers("DerivedClass");
reflectMethodModifiers("TestInterface");
reflectMethodModifiers("AbstractClass");

$a = new ReflectionMethod('ReflectionMethod', 'getModifiers');

echo "ReflectionMethod::getModifiers() modifiers:\n";
printf("0x%08x\n", $a->getModifiers());

"#, &[], false);
    assert_bytes(&out, b"Modifiers for method TestClass::foo():\n0x00000001\n\n\nModifiers for method TestClass::stat():\n0x00000011\n\n\nModifiers for method TestClass::priv():\n0x00000004\n\n\nModifiers for method TestClass::prot():\n0x00000002\n\n\nModifiers for method TestClass::fin():\n0x00000021\n\n\nModifiers for method TestClass::__construct():\n0x00000001\n\n\nModifiers for method TestClass::__destruct():\n0x00000001\n\n\nModifiers for method TestClass::__call():\n0x00000001\n\n\nModifiers for method TestClass::__callStatic():\n0x00000011\n\n\nModifiers for method TestClass::__clone():\n0x00000001\n\n\nModifiers for method TestClass::__get():\n0x00000001\n\n\nModifiers for method TestClass::__set():\n0x00000001\n\n\nModifiers for method TestClass::__unset():\n0x00000001\n\n\nModifiers for method TestClass::__invoke():\n0x00000001\n\n\nModifiers for method TestClass::__isset():\n0x00000001\n\n\nModifiers for method TestClass::__tostring():\n0x00000001\n\n\nModifiers for method TestClass::__sleep():\n0x00000001\n\n\nModifiers for method TestClass::__wakeup():\n0x00000001\n\n\nModifiers for method TestClass::__set_state():\n0x00000011\n\n\nModifiers for method TestClass::__autoload():\n0x00000001\n\n\nModifiers for method TestClass::__serialize():\n0x00000001\n\n\nModifiers for method TestClass::__unserialize():\n0x00000001\n\n\nModifiers for method TestClass::__debugInfo():\n0x00000001\n\n\nModifiers for method TestClass::foo():\n0x00000001\n\n\nModifiers for method TestClass::stat():\n0x00000011\n\n\nModifiers for method TestClass::prot():\n0x00000002\n\n\nModifiers for method TestClass::fin():\n0x00000021\n\n\nModifiers for method TestClass::__construct():\n0x00000001\n\n\nModifiers for method TestClass::__destruct():\n0x00000001\n\n\nModifiers for method TestClass::__call():\n0x00000001\n\n\nModifiers for method TestClass::__callStatic():\n0x00000011\n\n\nModifiers for method TestClass::__clone():\n0x00000001\n\n\nModifiers for method TestClass::__get():\n0x00000001\n\n\nModifiers for method TestClass::__set():\n0x00000001\n\n\nModifiers for method TestClass::__unset():\n0x00000001\n\n\nModifiers for method TestClass::__invoke():\n0x00000001\n\n\nModifiers for method TestClass::__isset():\n0x00000001\n\n\nModifiers for method TestClass::__tostring():\n0x00000001\n\n\nModifiers for method TestClass::__sleep():\n0x00000001\n\n\nModifiers for method TestClass::__wakeup():\n0x00000001\n\n\nModifiers for method TestClass::__set_state():\n0x00000011\n\n\nModifiers for method TestClass::__autoload():\n0x00000001\n\n\nModifiers for method TestClass::__serialize():\n0x00000001\n\n\nModifiers for method TestClass::__unserialize():\n0x00000001\n\n\nModifiers for method TestClass::__debugInfo():\n0x00000001\n\n\nModifiers for method TestInterface::int():\n0x00000041\n\n\nModifiers for method TestInterface::__clone():\n0x00000041\n\n\nModifiers for method AbstractClass::foo():\n0x00000041\n\n\nReflectionMethod::getModifiers() modifiers:\n0x00000001\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getPrototype_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getprototype_basic() {
    let out = run_case(r#"<?php
class Hello {
    public function sayHelloTo($name) {
        return 'Hello ' . $name;
    }
}

class HelloWorld extends Hello {
    public function sayHelloTo($name) {
        return 'Hello world: ' . $name;
    }
}

$reflectionMethod = new ReflectionMethod('HelloWorld', 'sayHelloTo');
var_dump($reflectionMethod->getPrototype());

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionMethod)#2 (2) {\n  [\"name\"]=>\n  string(10) \"sayHelloTo\"\n  [\"class\"]=>\n  string(5) \"Hello\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getStaticVariables_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getstaticvariables_basic() {
    let out = run_case(r#"<?php

class TestClass {
    public function foo() {
        static $c;
        static $a = 1;
        static $b = "hello";
        $d = 5;
    }

    private function bar() {
        static $a = 1;
    }

    public function noStatics() {
        $a = 54;
    }
}

echo "Public method:\n";
$methodInfo = new ReflectionMethod('TestClass', 'foo');
var_dump($methodInfo->getStaticVariables());

echo "\nPrivate method:\n";
$methodInfo = new ReflectionMethod('TestClass', 'bar');
var_dump($methodInfo->getStaticVariables());

echo "\nMethod with no static variables:\n";
$methodInfo = new ReflectionMethod('TestClass', 'noStatics');
var_dump($methodInfo->getStaticVariables());

echo "\nInternal Method:\n";
$methodInfo = new ReflectionMethod('ReflectionClass', 'getName');
var_dump($methodInfo->getStaticVariables());

"#, &[], false);
    assert_bytes(&out, b"Public method:\narray(3) {\n  [\"c\"]=>\n  NULL\n  [\"a\"]=>\n  int(1)\n  [\"b\"]=>\n  string(5) \"hello\"\n}\n\nPrivate method:\narray(1) {\n  [\"a\"]=>\n  int(1)\n}\n\nMethod with no static variables:\narray(0) {\n}\n\nInternal Method:\narray(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_getStaticVariables_basic_extra_bleed.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_getstaticvariables_basic_extra_bleed() {
    let out = run_case(r#"<?php

function test() {
    echo "test() called\n";
    return 42;
}

function foo() {
    $methodInfo = new ReflectionFunction(__FUNCTION__);
    $nullWithIsTypeUninitialized = $methodInfo->getStaticVariables()['a'];

    static $a = test();
    var_dump($a);

    // Technically, IS_TYPE_UNINITIALIZED does bleed, but it doesn't matter since there's no way we
    // can assign it to the static variable directly instead of the reference.
    $staticVar = &$methodInfo->getStaticVariables()['a'];
    $staticVar = $nullWithIsTypeUninitialized;
}

foo();
foo();

"#, &[], false);
    assert_bytes(&out, b"test() called\nint(42)\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_hasPrototype_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_hasprototype_basic() {
    let out = run_case(r#"<?php
class Hello {
    public function sayHelloTo($name) {
        return 'Hello ' . $name;
    }
}

class HelloWorld extends Hello {
    public function sayHelloTo($name) {
        return 'Hello world: ' . $name;
    }

    public function sayHiTo($name) {
        return 'Hi: ' . $name;
    }
}

$reflectionMethod1 = new ReflectionMethod('HelloWorld', 'sayHelloTo');
var_dump($reflectionMethod1->hasPrototype());

$reflectionMethod2 = new ReflectionMethod('Hello', 'sayHelloTo');
var_dump($reflectionMethod2->hasPrototype());

$reflectionMethod3 = new ReflectionMethod('HelloWorld', 'sayHiTo');
var_dump($reflectionMethod3->hasPrototype());

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_invokeArgs_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_invokeargs_basic() {
    let out = run_case(r#"<?php

class TestClass {
    public $prop = 2;

    public function foo() {
        echo "Called foo(), property = $this->prop\n";
        var_dump($this);
        return "Return Val";
    }

    public function willThrow() {
        throw new Exception("Called willThrow()");
    }

    public function methodWithArgs($a, $b) {
        echo "Called methodWithArgs($a, $b)\n";
    }
}


$testClassInstance = new TestClass();
$testClassInstance->prop = "Hello";

$foo = new ReflectionMethod($testClassInstance, 'foo');
$methodWithArgs = new ReflectionMethod('TestClass', 'methodWithArgs');
$methodThatThrows = ReflectionMethod::createFromMethodName("TestClass::willThrow");


echo "Public method:\n";

var_dump($foo->invokeArgs($testClassInstance, array()));
var_dump($foo->invokeArgs($testClassInstance, array(true)));

echo "\nMethod with args:\n";

var_dump($methodWithArgs->invokeArgs($testClassInstance, array(1, "arg2")));
var_dump($methodWithArgs->invokeArgs($testClassInstance, array(1, "arg2", 3)));

echo "\nMethod that throws an exception:\n";
try {
    $methodThatThrows->invokeArgs($testClassInstance, array());
} catch (Exception $e) {
    var_dump($e->getMessage());
}

"#, &[], false);
    assert_format_bytes(&out, b"Public method:\nCalled foo(), property = Hello\nobject(TestClass)#%d (1) {\n  [\"prop\"]=>\n  string(5) \"Hello\"\n}\nstring(10) \"Return Val\"\nCalled foo(), property = Hello\nobject(TestClass)#%d (1) {\n  [\"prop\"]=>\n  string(5) \"Hello\"\n}\nstring(10) \"Return Val\"\n\nMethod with args:\nCalled methodWithArgs(1, arg2)\nNULL\nCalled methodWithArgs(1, arg2)\nNULL\n\nMethod that throws an exception:\nstring(18) \"Called willThrow()\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_invokeArgs_error1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_invokeargs_error1() {
    let out = run_case(r#"<?php

class TestClass {

    public function methodWithArgs($a, $b) {
        echo "Called methodWithArgs($a, $b)\n";
    }
}

abstract class AbstractClass {
    abstract function foo();
}

$methodWithArgs = new ReflectionMethod('TestClass', 'methodWithArgs');

$testClassInstance = new TestClass();

echo "\nMethod with args:\n";
var_dump($methodWithArgs->invokeArgs($testClassInstance, array()));

"#, &[], false);
    assert_format_bytes(&out, b"Method with args:\n\nFatal error: Uncaught ArgumentCountError: Too few arguments to function TestClass::methodWithArgs(), 0 passed and exactly 2 expected in %sReflectionMethod_invokeArgs_error1.php:5\nStack trace:\n#0 [internal function]: TestClass->methodWithArgs()\n#1 %sReflectionMethod_invokeArgs_error1.php(19): ReflectionMethod->invokeArgs(Object(TestClass), Array)\n#2 {main}\n  thrown in %sReflectionMethod_invokeArgs_error1.php on line 5\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_invokeArgs_error2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_invokeargs_error2() {
    let out = run_case(r#"<?php

class TestClass {

    public function foo() {
        echo "Called foo()\n";
        var_dump($this);
        return "Return Val";
    }
}

$foo = new ReflectionMethod('TestClass', 'foo');

$testClassInstance = new TestClass();

try {
    var_dump($foo->invokeArgs($testClassInstance, true));
} catch (Error $e) {
    var_dump($e->getMessage());
}

"#, &[], false);
    assert_bytes(&out, b"string(85) \"ReflectionMethod::invokeArgs(): Argument #2 ($args) must be of type array, true given\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_invokeArgs_error3.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_invokeargs_error3() {
    let out = run_case(r#"<?php

class TestClass {
    public $prop = 2;

    public function foo() {
        echo "Called foo(), property = $this->prop\n";
        var_dump($this);
        return "Return Val";
    }

    public static function staticMethod() {
        echo "Called staticMethod()\n";
        try {
            var_dump($this);
        } catch (Throwable $e) {
            echo "Exception: " . $e->getMessage() . "\n";
        }
    }

    private static function privateMethod() {
        echo "Called privateMethod()\n";
    }
}

abstract class AbstractClass {
    abstract function foo();
}

$testClassInstance = new TestClass();
$testClassInstance->prop = "Hello";

$foo = new ReflectionMethod($testClassInstance, 'foo');
$staticMethod = ReflectionMethod::createFromMethodName('TestClass::staticMethod');
$privateMethod = new ReflectionMethod("TestClass", "privateMethod");

echo "\nNon-instance:\n";
try {
    var_dump($foo->invokeArgs(new stdClass(), array()));
} catch (ReflectionException $e) {
    var_dump($e->getMessage());
}

echo "\nStatic method:\n";

var_dump($staticMethod->invokeArgs(null, array()));

echo "\nPrivate method:\n";
var_dump($privateMethod->invokeArgs($testClassInstance, array()));

echo "\nAbstract method:\n";
$abstractMethod = new ReflectionMethod("AbstractClass", "foo");
try {
    $abstractMethod->invokeArgs($testClassInstance, array());
} catch (ReflectionException $e) {
    var_dump($e->getMessage());
}
try {
    $abstractMethod->invokeArgs(true);
} catch (ReflectionException $e) {
    var_dump($e->getMessage());
}

"#, &[], false);
    assert_bytes(&out, b"Non-instance:\nstring(72) \"Given object is not an instance of the class this method was declared in\"\n\nStatic method:\nCalled staticMethod()\nException: Using $this when not in object context\nNULL\n\nPrivate method:\nCalled privateMethod()\nNULL\n\nAbstract method:\nstring(53) \"Trying to invoke abstract method AbstractClass::foo()\"\nstring(53) \"Trying to invoke abstract method AbstractClass::foo()\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_invoke_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_invoke_basic() {
    let out = run_case(r#"<?php

class TestClass {
    public $prop = 2;

    public function foo() {
        echo "Called foo(), property = $this->prop\n";
        var_dump($this);
        return "Return Val";
    }

    public function willThrow() {
        throw new Exception("Called willThrow()");
    }

    public function methodWithArgs($a, $b) {
        echo "Called methodWithArgs($a, $b)\n";
    }

    public static function staticMethod() {
        echo "Called staticMethod()\n";
        try {
            var_dump($this);
        } catch (Throwable $e) {
            echo "Exception: " . $e->getMessage() . "\n";
        }
    }

    private static function privateMethod() {
        echo "Called privateMethod()\n";
    }
}

abstract class AbstractClass {
    abstract function foo();
}

$foo = new ReflectionMethod('TestClass', 'foo');
$methodWithArgs = new ReflectionMethod('TestClass', 'methodWithArgs');
$staticMethod = new ReflectionMethod('TestClass', 'staticMethod');
$privateMethod = new ReflectionMethod('TestClass', 'privateMethod');
$methodThatThrows = new ReflectionMethod('TestClass', 'willThrow');

$testClassInstance = new TestClass();
$testClassInstance->prop = "Hello";

echo "Public method:\n";

var_dump($foo->invoke($testClassInstance));

var_dump($foo->invoke($testClassInstance, true));

echo "\nMethod with args:\n";

var_dump($methodWithArgs->invoke($testClassInstance, 1, "arg2"));
var_dump($methodWithArgs->invoke($testClassInstance, 1, "arg2", 3));

echo "\nStatic method:\n";

try {
    var_dump($staticMethod->invoke());
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump($staticMethod->invoke(true));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
var_dump($staticMethod->invoke(new stdClass()));

echo "\nMethod that throws an exception:\n";
try {
    var_dump($methodThatThrows->invoke($testClassInstance));
} catch (Exception $exc) {
    var_dump($exc->getMessage());
}

"#, &[], false);
    assert_format_bytes(&out, b"Public method:\nCalled foo(), property = Hello\nobject(TestClass)#%d (1) {\n  [\"prop\"]=>\n  string(5) \"Hello\"\n}\nstring(10) \"Return Val\"\nCalled foo(), property = Hello\nobject(TestClass)#%d (1) {\n  [\"prop\"]=>\n  string(5) \"Hello\"\n}\nstring(10) \"Return Val\"\n\nMethod with args:\nCalled methodWithArgs(1, arg2)\nNULL\nCalled methodWithArgs(1, arg2)\nNULL\n\nStatic method:\nReflectionMethod::invoke() expects at least 1 argument, 0 given\nReflectionMethod::invoke(): Argument #1 ($object) must be of type ?object, true given\nCalled staticMethod()\nException: Using $this when not in object context\nNULL\n\nMethod that throws an exception:\nstring(18) \"Called willThrow()\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_invoke_error1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_invoke_error1() {
    let out = run_case(r#"<?php

class TestClass {
    public $prop = 2;

    public function foo() {
        echo "Called foo(), property = $this->prop\n";
        var_dump($this);
        return "Return Val";
    }

    private static function privateMethod() {
        echo "Called privateMethod()\n";
    }
}

abstract class AbstractClass {
    abstract function foo();
}

$foo = new ReflectionMethod('TestClass', 'foo');
$privateMethod = ReflectionMethod::createFromMethodName("TestClass::privateMethod");

$testClassInstance = new TestClass();
$testClassInstance->prop = "Hello";

echo "invoke() on a non-object:\n";
try {
    var_dump($foo->invoke(true));
} catch (TypeError $e) {
    var_dump($e->getMessage());
}

echo "\ninvoke() on a non-instance:\n";
try {
    var_dump($foo->invoke(new stdClass()));
} catch (ReflectionException $e) {
    var_dump($e->getMessage());
}

echo "\nPrivate method:\n";
var_dump($privateMethod->invoke($testClassInstance));

echo "\nAbstract method:\n";
$abstractMethod = ReflectionMethod::createFromMethodName("AbstractClass::foo");
try {
    $abstractMethod->invoke(true);
} catch (ReflectionException $e) {
    var_dump($e->getMessage());
}

"#, &[], false);
    assert_bytes(&out, b"invoke() on a non-object:\nstring(85) \"ReflectionMethod::invoke(): Argument #1 ($object) must be of type ?object, true given\"\n\ninvoke() on a non-instance:\nstring(72) \"Given object is not an instance of the class this method was declared in\"\n\nPrivate method:\nCalled privateMethod()\nNULL\n\nAbstract method:\nstring(53) \"Trying to invoke abstract method AbstractClass::foo()\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_invoke_error2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_invoke_error2() {
    let out = run_case(r#"<?php

class TestClass {

    public function methodWithArgs($a, $b) {
        echo "Called methodWithArgs($a, $b)\n";
    }
}

$methodWithArgs = new ReflectionMethod('TestClass', 'methodWithArgs');

$testClassInstance = new TestClass();

echo "\nMethod with args:\n";
var_dump($methodWithArgs->invoke($testClassInstance));

"#, &[], false);
    assert_format_bytes(&out, b"Method with args:\n\nFatal error: Uncaught ArgumentCountError: Too few arguments to function TestClass::methodWithArgs(), 0 passed and exactly 2 expected in %sReflectionMethod_invoke_error2.php:5\nStack trace:\n#0 [internal function]: TestClass->methodWithArgs()\n#1 %sReflectionMethod_invoke_error2.php(15): ReflectionMethod->invoke(Object(TestClass))\n#2 {main}\n  thrown in %sReflectionMethod_invoke_error2.php on line 5\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_invoke_on_abstract_method_after_setAccessible.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_invoke_on_abstract_method_after_setaccessible() {
    let out = run_case(r#"<?php

abstract class Test {
    abstract static function foo();
}

$rm = new ReflectionMethod('Test', 'foo');
try {
    var_dump($rm->invoke(null));
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Trying to invoke abstract method Test::foo()\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_isDeprecated_interface.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_isdeprecated_interface() {
    let out = run_case(r#"<?php

interface I {
	#[\Deprecated]
	function test();
}

class Clazz implements I {
	function test() {
	}
}


$c = new Clazz();
$c->test();

$r = new ReflectionMethod('I', 'test');
var_dump($r->isDeprecated());

$r = new ReflectionMethod('Clazz', 'test');
var_dump($r->isDeprecated());

"#, &[], false);
    assert_format_bytes(&out, b"bool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_isDeprecated_parent.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_isdeprecated_parent() {
    let out = run_case(r#"<?php

abstract class P {
	#[\Deprecated]
	abstract function test();
}

class Clazz extends P {
	function test() {
	}
}


$c = new Clazz();
$c->test();

$r = new ReflectionMethod('P', 'test');
var_dump($r->isDeprecated());

$r = new ReflectionMethod('Clazz', 'test');
var_dump($r->isDeprecated());

"#, &[], false);
    assert_format_bytes(&out, b"bool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_returnsReference_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_returnsreference_basic() {
    let out = run_case(r#"<?php

class TestClass {
    public function &foo() {
    }

    private function bar() {
    }
}

$methodInfo = ReflectionMethod::createFromMethodName('TestClass::foo');
var_dump($methodInfo->returnsReference());

$methodInfo = ReflectionMethod::createFromMethodName('TestClass::bar');
var_dump($methodInfo->returnsReference());

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_setAccessible.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_setaccessible() {
    let out = run_case(r#"<?php
class A {
    private function aPrivate($a) { print __METHOD__ . "\n"; }
    private static function aPrivateStatic($a) { print __METHOD__ . "\n"; }
    protected function aProtected($a) { print __METHOD__ . "\n"; }
    protected static function aProtectedStatic($a) { print __METHOD__ . "\n"; }
}

$private         = new ReflectionMethod('A', 'aPrivate');
$privateStatic   = new ReflectionMethod('A', 'aPrivateStatic');
$protected       = new ReflectionMethod('A', 'aProtected');
$protectedStatic = new ReflectionMethod('A', 'aProtectedStatic');

$private->invoke(new A, NULL);
$private->invokeArgs(new A, array(NULL));
$privateStatic->invoke(NULL, NULL);
$privateStatic->invokeArgs(NULL, array(NULL));
$protected->invoke(new A, NULL);
$protected->invokeArgs(new A, array(NULL));
$protectedStatic->invoke(NULL, NULL);
$protectedStatic->invokeArgs(NULL, array(NULL));

$private->setAccessible(FALSE);
$privateStatic->setAccessible(FALSE);
$protected->setAccessible(FALSE);
$protectedStatic->setAccessible(FALSE);

$private->invoke(new A, NULL);
$private->invokeArgs(new A, array(NULL));
$privateStatic->invoke(NULL, NULL);
$privateStatic->invokeArgs(NULL, array(NULL));
$protected->invoke(new A, NULL);
$protected->invokeArgs(new A, array(NULL));
$protectedStatic->invoke(NULL, NULL);
$protectedStatic->invokeArgs(NULL, array(NULL));
"#, &[], false);
    assert_format_bytes(&out, b"A::aPrivate\nA::aPrivate\nA::aPrivateStatic\nA::aPrivateStatic\nA::aProtected\nA::aProtected\nA::aProtectedStatic\nA::aProtectedStatic\n\nDeprecated: Method ReflectionMethod::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\n\nDeprecated: Method ReflectionMethod::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\n\nDeprecated: Method ReflectionMethod::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\n\nDeprecated: Method ReflectionMethod::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\nA::aPrivate\nA::aPrivate\nA::aPrivateStatic\nA::aPrivateStatic\nA::aProtected\nA::aProtected\nA::aProtectedStatic\nA::aProtectedStatic\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionMethod_tentative_return_type.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionmethod_tentative_return_type() {
    let out = run_case(r#"<?php

class MyDateTimeZone extends DateTimeZone
{
    #[ReturnTypeWillChange]
    public static function listIdentifiers(int $timezoneGroup = DateTimeZone::ALL, ?string $countryCode = null): string
    {
        return "";
    }
}

function printInfo(ReflectionMethod $methodInfo) {
    var_dump($methodInfo->hasReturnType());
    var_dump($methodInfo->hasTentativeReturnType());
    var_dump((string) $methodInfo->getReturnType());
    var_dump((string) $methodInfo->getTentativeReturnType());
    var_dump((string) $methodInfo);
    echo "\n";
}

printInfo(new ReflectionMethod(DateTimeZone::class, 'listIdentifiers'));
printInfo(new ReflectionMethod(MyDateTimeZone::class, 'listIdentifiers'));
printInfo(new ReflectionMethod(FileSystemIterator::class, 'current'));

"#, &[], false);
    assert_format_bytes(&out, b"bool(false)\nbool(true)\nstring(0) \"\"\nstring(5) \"array\"\nstring(%d) \"Method [ <internal:date> static public method listIdentifiers ] {\n\n  - Parameters [2] {\n    Parameter #0 [ <optional> int $timezoneGroup = DateTimeZone::ALL ]\n    Parameter #1 [ <optional> ?string $countryCode = null ]\n  }\n  - Tentative return [ array ]\n}\n\"\n\nbool(true)\nbool(false)\nstring(6) \"string\"\nstring(0) \"\"\nstring(%d) \"Method [ <user, overwrites DateTimeZone, prototype DateTimeZone> static public method listIdentifiers ] {\n  @@ %s\n\n  - Parameters [2] {\n    Parameter #0 [ <optional> int $timezoneGroup = DateTimeZone::ALL ]\n    Parameter #1 [ <optional> ?string $countryCode = NULL ]\n  }\n  - Return [ string ]\n}\n\"\n\nbool(false)\nbool(true)\nstring(0) \"\"\nstring(37) \"SplFileInfo|FilesystemIterator|string\"\nstring(191) \"Method [ <internal:SPL, overwrites DirectoryIterator, prototype Iterator> public method current ] {\n\n  - Parameters [0] {\n  }\n  - Tentative return [ SplFileInfo|FilesystemIterator|string ]\n}\n\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionNamedType.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionnamedtype() {
    let out = run_case(r#"<?php

function testInternalTypes(?Traversable $traversable): ?string {
    return 'test';
}

function testUserDefinedTypes(?Test $traversable): ?Test {
    return new Test;
}

$function = new ReflectionFunction('testInternalTypes');
$type = $function->getParameters()[0]->getType();
$return = $function->getReturnType();

var_dump($type->getName());
var_dump((string) $type);
var_dump($return->getName());
var_dump((string) $return);

$function = new ReflectionFunction('testUserDefinedTypes');
$type = $function->getParameters()[0]->getType();
$return = $function->getReturnType();

var_dump($type->getName());
var_dump((string) $type);
var_dump($return->getName());
var_dump((string) $return);

"#, &[], false);
    assert_bytes(&out, b"string(11) \"Traversable\"\nstring(12) \"?Traversable\"\nstring(6) \"string\"\nstring(7) \"?string\"\nstring(4) \"Test\"\nstring(5) \"?Test\"\nstring(4) \"Test\"\nstring(5) \"?Test\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_FileInfo_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_fileinfo_basic() {
    let out = run_case(r#"<?php
$rc = new ReflectionObject(new C);
var_dump($rc->getFileName());
var_dump($rc->getStartLine());
var_dump($rc->getEndLine());

$rc = new ReflectionObject(new stdclass);
var_dump($rc->getFileName());
var_dump($rc->getStartLine());
var_dump($rc->getEndLine());

Class C {

}
"#, &[], false);
    assert_format_bytes(&out, b"string(%d) \"%sReflectionObject_FileInfo_basic.php\"\nint(12)\nint(14)\nbool(false)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject___toString_basic1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_tostring_basic1() {
    let out = run_case(r#"<?php

class Foo  {
    public $bar = 1;
}
$f = new foo;

echo new ReflectionObject($f);

"#, &[], false);
    assert_format_bytes(&out, b"Object of class [ <user> class Foo ] {\n  @@ %s 3-5\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [1] {\n    Property [ public $bar = 1 ]\n  }\n\n  - Dynamic properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject___toString_basic2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_tostring_basic2() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class Foo  {
    public $bar = 1;
}
$f = new foo;
$f->dynProp = 'hello';
$f->dynProp2 = 'hello again';
echo new ReflectionObject($f);

"#, &[], false);
    assert_format_bytes(&out, b"Object of class [ <user> class Foo ] {\n  @@ %s\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [1] {\n    Property [ public $bar = 1 ]\n  }\n\n  - Dynamic properties [2] {\n    Property [ <dynamic> public $dynProp ]\n    Property [ <dynamic> public $dynProp2 ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_constructor_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_constructor_basic() {
    let out = run_case(r#"<?php
$r1 = new ReflectionObject(new stdClass);
var_dump($r1);

class C { }
$myInstance = new C;
$r2 = new ReflectionObject($myInstance);
var_dump($r2);

$r3 = new ReflectionObject($r2);
var_dump($r3);
"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionObject)#%d (1) {\n  [\"name\"]=>\n  string(8) \"stdClass\"\n}\nobject(ReflectionObject)#%d (1) {\n  [\"name\"]=>\n  string(1) \"C\"\n}\nobject(ReflectionObject)#%d (1) {\n  [\"name\"]=>\n  string(16) \"ReflectionObject\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_double_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_double_construct() {
    let out = run_case(r#"<?php

$obj = new stdClass;
$r = new ReflectionObject($obj);
var_dump($r);
$r->__construct($obj);
var_dump($r);

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionObject)#2 (1) {\n  [\"name\"]=>\n  string(8) \"stdClass\"\n}\nobject(ReflectionObject)#2 (1) {\n  [\"name\"]=>\n  string(8) \"stdClass\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_export_basic3.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_export_basic3() {
    let out = run_case(r#"<?php
class C {
    private $p = 1;
}

#[AllowDynamicProperties]
class D extends C{
}

$Obj = new D;
$Obj->p = 'value';
echo new ReflectionObject($Obj);
"#, &[], false);
    assert_format_bytes(&out, b"Object of class [ <user> class D extends C ] {\n  @@ %s\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Dynamic properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_getConstant_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_getconstant_basic() {
    let out = run_case(r#"<?php
class C {
    const a = 'hello from C';
}
class D extends C {
}
class E extends D {
}
class F extends E {
    const a = 'hello from F';
}
class X {
}

$classes = array("C", "D", "E", "F", "X");
foreach($classes as $class) {
    echo "Reflecting on instance of class $class: \n";
    $rc = new ReflectionObject(new $class);
    var_dump($rc->getConstant('a'));
    var_dump($rc->getConstant('doesNotexist'));
}
"#, &[], false);
    assert_format_bytes(&out, b"Reflecting on instance of class C: \nstring(12) \"hello from C\"\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\nReflecting on instance of class D: \nstring(12) \"hello from C\"\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\nReflecting on instance of class E: \nstring(12) \"hello from C\"\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\nReflecting on instance of class F: \nstring(12) \"hello from F\"\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\nReflecting on instance of class X: \n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_getConstants_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_getconstants_basic() {
    let out = run_case(r#"<?php
class C {
    const a = 'hello from C';
}
class D extends C {
}
class E extends D {
}
class F extends E {
    const a = 'hello from F';
}
class X {
}

$classes = array("C", "D", "E", "F", "X");
foreach($classes as $class) {
    echo "Reflecting on instance of class $class: \n";
    $rc = new ReflectionObject(new $class);
    var_dump($rc->getConstants());
}

"#, &[], false);
    assert_bytes(&out, b"Reflecting on instance of class C: \narray(1) {\n  [\"a\"]=>\n  string(12) \"hello from C\"\n}\nReflecting on instance of class D: \narray(1) {\n  [\"a\"]=>\n  string(12) \"hello from C\"\n}\nReflecting on instance of class E: \narray(1) {\n  [\"a\"]=>\n  string(12) \"hello from C\"\n}\nReflecting on instance of class F: \narray(1) {\n  [\"a\"]=>\n  string(12) \"hello from F\"\n}\nReflecting on instance of class X: \narray(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_getConstructor_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_getconstructor_basic() {
    let out = run_case(r#"<?php
class NewCtor {
    function __construct() {}
}

class ExtendsNewCtor extends NewCtor {
}

class X {
    function Y() {}
}

class Y extends X {
}

class B {
    function B() {}
}

class C extends B {
    function C() {}
}

class D1 extends C {
    function __construct() {}
}

class D2 extends C {
}

$classes = array('NewCtor', 'ExtendsNewCtor',
                 'B', 'C', 'D1', 'D2', 'X', 'Y');

foreach ($classes as $class) {
    $rc = new ReflectionObject(new $class);
    $rm = $rc->getConstructor();
    if ($rm != null) {
        echo "Constructor of $class: " . $rm->getName() . "\n";
    }  else {
        echo "No constructor for $class\n";
    }

}

"#, &[], false);
    assert_bytes(&out, b"Constructor of NewCtor: __construct\nConstructor of ExtendsNewCtor: __construct\nNo constructor for B\nNo constructor for C\nConstructor of D1: __construct\nNo constructor for D2\nNo constructor for X\nNo constructor for Y\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_getName_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_getname_basic() {
    let out = run_case(r#"<?php

$r1 = new ReflectionObject(new stdClass);
var_dump($r1->getName());

class C { }
$myInstance = new C;
$r2 = new ReflectionObject($myInstance);
var_dump($r2->getName());

$r3 = new ReflectionObject($r2);
var_dump($r3->getName());

"#, &[], false);
    assert_bytes(&out, b"string(8) \"stdClass\"\nstring(1) \"C\"\nstring(16) \"ReflectionObject\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_getName_error1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_getname_error1() {
    let out = run_case(r#"<?php
ReflectionObject::getName();
"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught Error: Non-static method ReflectionClass::getName() cannot be called statically in %s:2\nStack trace:\n#0 {main}\n  thrown in %s on line 2\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_isInstance_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_isinstance_basic() {
    let out = run_case(r#"<?php
class A {}
class B extends A {}
class X {}

$classes = array("A", "B", "X");

$instances = array(	"myA" => new A,
                    "myB" => new B,
                    "myX" => new X );

foreach ($classes as $class) {
    $ro = new ReflectionObject(new $class);
    foreach ($instances as $name => $instance) {
        echo "is $name a $class? ";
        var_dump($ro->isInstance($instance));
    }
}

"#, &[], false);
    assert_bytes(&out, b"is myA a A? bool(true)\nis myB a A? bool(true)\nis myX a A? bool(false)\nis myA a B? bool(false)\nis myB a B? bool(true)\nis myX a B? bool(false)\nis myA a X? bool(false)\nis myB a X? bool(false)\nis myX a X? bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_isInstantiable_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_isinstantiable_basic() {
    let out = run_case(r#"<?php
class C {
}

interface iface {
    function f1();
}

class ifaceImpl implements iface {
    function f1() {}
}

abstract class abstractClass {
    function f1() {}
    abstract function f2();
}

class D extends abstractClass {
    function f2() {}
}

$classes = array("C", "ifaceImpl", "D");

foreach($classes  as $class ) {
    $ro = new ReflectionObject(new $class);
    echo "Is $class instantiable?  ";
    var_dump($ro->IsInstantiable());
}
"#, &[], false);
    assert_bytes(&out, b"Is C instantiable?  bool(true)\nIs ifaceImpl instantiable?  bool(true)\nIs D instantiable?  bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_isInstantiable_variation.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_isinstantiable_variation() {
    let out = run_case(r#"<?php

class noCtor {
    public static function reflectionObjectFactory() {
        return new ReflectionObject(new self);
    }
}

class publicCtorNew {
    public function __construct() {}
    public static function reflectionObjectFactory() {
        return new ReflectionObject(new self);
    }
}

class protectedCtorNew {
    protected function __construct() {}
    public static function reflectionObjectFactory() {
        return new ReflectionObject(new self);
    }
}

class privateCtorNew {
    private function __construct() {}
    public static function reflectionObjectFactory() {
        return new ReflectionObject(new self);
    }
}

$reflectionObjects = array(
        noCtor::reflectionObjectFactory(),
        publicCtorNew::reflectionObjectFactory(),
        protectedCtorNew::reflectionObjectFactory(),
        privateCtorNew::reflectionObjectFactory(),
    );

foreach ($reflectionObjects as $reflectionObject) {
    $name = $reflectionObject->getName();
    echo "Is $name instantiable? ";
    var_dump($reflectionObject->IsInstantiable());
}
"#, &[], false);
    assert_bytes(&out, b"Is noCtor instantiable? bool(true)\nIs publicCtorNew instantiable? bool(true)\nIs protectedCtorNew instantiable? bool(false)\nIs privateCtorNew instantiable? bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_isInternal_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_isinternal_basic() {
    let out = run_case(r#"<?php
class C {
}

$r1 = new ReflectionObject(new stdClass);
$r2 = new ReflectionObject(new ReflectionClass('C'));
$r3 = new ReflectionObject(new ReflectionProperty('Exception', 'message'));
$r4 = new ReflectionObject(new Exception);
$r5 = new ReflectionObject(new C);

var_dump($r1->isInternal(), $r2->isInternal(), $r3->isInternal(),
         $r4->isInternal(), $r5->isInternal());

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_isSubclassOf.002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_issubclassof_002() {
    let out = run_case(r#"<?php
class C {}
$ro = new ReflectionObject(new C);

echo "\n\nTest bad arguments:\n";
try {
    $ro->isSubclassOf();
} catch (ArgumentCountError $e) {
    echo $e->getMessage() . "\n";
}
try {
    $ro->isSubclassOf('C', 'C');
} catch (ArgumentCountError $e) {
    echo $e->getMessage() . "\n";
}
try {
    $ro->isSubclassOf(null);
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}
try {
    $ro->isSubclassOf('ThisClassDoesNotExist');
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}
try {
    $ro->isSubclassOf(2);
} catch (ReflectionException $e) {
    echo $e->getMessage() . "\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"Test bad arguments:\nReflectionClass::isSubclassOf() expects exactly 1 argument, 0 given\nReflectionClass::isSubclassOf() expects exactly 1 argument, 2 given\n\nDeprecated: ReflectionClass::isSubclassOf(): Passing null to parameter #1 ($class) of type ReflectionClass|string is deprecated in %s on line %d\nClass \"\" does not exist\nClass \"ThisClassDoesNotExist\" does not exist\nClass \"2\" does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_isSubclassOf_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_issubclassof_basic() {
    let out = run_case(r#"<?php
class A {}
class B extends A {}
class C extends B {}

interface I {}
class X implements I {}

$classNames = array('A', 'B', 'C', 'I', 'X');

//Create ReflectionClasses
foreach ($classNames as $className) {
    $rcs[$className] = new ReflectionClass($className);
}

//Create ReflectionObjects
foreach ($classNames as $className) {
    if ($rcs[$className]->isInstantiable()) {
        $ros[$className] = new ReflectionObject(new $className);
    }
}

foreach ($ros as $childName => $child) {
    foreach ($rcs as $parentName => $parent) {
        echo "Is " . $childName . " a subclass of " . $parentName . "? \n";
        echo "   - Using ReflectionClass object argument: ";
        var_dump($child->isSubclassOf($parent));
        if ($parent->isInstantiable()) {
            echo "   - Using ReflectionObject object argument: ";
            var_dump($child->isSubclassOf($ros[$parentName]));
        }
        echo "   - Using string argument: ";
        var_dump($child->isSubclassOf($parentName));
    }
}
"#, &[], false);
    assert_bytes(&out, b"Is A a subclass of A? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs A a subclass of B? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs A a subclass of C? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs A a subclass of I? \n   - Using ReflectionClass object argument: bool(false)\n   - Using string argument: bool(false)\nIs A a subclass of X? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs B a subclass of A? \n   - Using ReflectionClass object argument: bool(true)\n   - Using ReflectionObject object argument: bool(true)\n   - Using string argument: bool(true)\nIs B a subclass of B? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs B a subclass of C? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs B a subclass of I? \n   - Using ReflectionClass object argument: bool(false)\n   - Using string argument: bool(false)\nIs B a subclass of X? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs C a subclass of A? \n   - Using ReflectionClass object argument: bool(true)\n   - Using ReflectionObject object argument: bool(true)\n   - Using string argument: bool(true)\nIs C a subclass of B? \n   - Using ReflectionClass object argument: bool(true)\n   - Using ReflectionObject object argument: bool(true)\n   - Using string argument: bool(true)\nIs C a subclass of C? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs C a subclass of I? \n   - Using ReflectionClass object argument: bool(false)\n   - Using string argument: bool(false)\nIs C a subclass of X? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs X a subclass of A? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs X a subclass of B? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs X a subclass of C? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\nIs X a subclass of I? \n   - Using ReflectionClass object argument: bool(true)\n   - Using string argument: bool(true)\nIs X a subclass of X? \n   - Using ReflectionClass object argument: bool(false)\n   - Using ReflectionObject object argument: bool(false)\n   - Using string argument: bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_isSubclassOf_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_issubclassof_error() {
    let out = run_case(r#"<?php
class A {}
$ro = new ReflectionObject(new A);

var_dump($ro->isSubclassOf('X'));

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Class \"X\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->isSubclassOf('X')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionObject_isUserDefined_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionobject_isuserdefined_basic() {
    let out = run_case(r#"<?php
class C {
}

$r1 = new ReflectionObject(new stdClass);
$r2 = new ReflectionObject(new ReflectionClass('C'));
$r3 = new ReflectionObject(new ReflectionProperty('Exception', 'message'));
$r4 = new ReflectionObject(new Exception);
$r5 = new ReflectionObject(new C);

var_dump($r1->isUserDefined(), $r2->isUserDefined(), $r3->isUserDefined(),
         $r4->isUserDefined(), $r5->isUserDefined());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\nbool(false)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_001() {
    let out = run_case(r#"<?php
class ReflectTestClass {
    public static function twoArgFunction($theIncrement, $anotherParam) {
        return ++$theIncrement;
    }

    public function oneArgNonStatic($theParam) {
        $theParam--;
    }

    public function noArgs() {
        echo "No arg function\n";
    }
}

// Create an instance of the Reflection_Method class
$method = new ReflectionMethod('ReflectTestClass', 'twoArgFunction');
// Get the parameters
$parameters = $method->getParameters();
echo "Parameters from twoArgMethod:\n\n";
foreach($parameters as $parameter) {
    var_dump($parameter);
    $name = $parameter->getName();
    echo "\n";
}

$method = new ReflectionMethod('ReflectTestClass', 'oneArgNonStatic');
$parameters = $method->getParameters();
echo "Parameters from oneArgNonStatic:\n\n";
foreach($parameters as $parameter) {
    var_dump($parameter);
    $name = $parameter->getName();
    echo "\n";
}


$method = new ReflectionMethod('ReflectTestClass', 'noArgs');
$parameters = $method->getParameters();
echo "Parameters from noArgs:\n\n";
var_dump($parameters);
foreach($parameters as $parameter) {
    var_dump($parameter);
    $name = $parameter->getName();
    echo "\n";
}

echo "done\n";

"#, &[], false);
    assert_format_bytes(&out, b"Parameters from twoArgMethod:\n\nobject(ReflectionParameter)#%i (1) {\n  [\"name\"]=>\n  string(12) \"theIncrement\"\n}\n\nobject(ReflectionParameter)#%i (1) {\n  [\"name\"]=>\n  string(12) \"anotherParam\"\n}\n\nParameters from oneArgNonStatic:\n\nobject(ReflectionParameter)#%i (1) {\n  [\"name\"]=>\n  string(8) \"theParam\"\n}\n\nParameters from noArgs:\n\narray(0) {\n}\ndone\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_002() {
    let out = run_case(r#"<?php
class ReflectTestClass {
    public static function staticMethod(&$paramOne, $anotherParam) {
        return ++$theIncrement;
    }

    public function instanceMethod($firstParam, &$secondParam) {
      $firstParam = "Hello\n";
    }
}

// Create an instance of the Reflection_Method class
$method = new ReflectionMethod('ReflectTestClass', 'staticMethod');
// Get the parameters
$parameters = $method->getParameters();
echo "Parameters from staticMethod:\n\n";
foreach($parameters as $parameter) {
    var_dump($parameter);
    if($parameter->isPassedByReference()) {
        echo "This param is passed by reference\n";
    } else {
        echo "This param is not passed by reference\n";
    }
    echo "\n";
}

// Create an instance of the Reflection_Method class
$method = new ReflectionMethod('ReflectTestClass', 'instanceMethod');
// Get the parameters
$parameters = $method->getParameters();
echo "Parameters from instanceMethod:\n\n";
foreach($parameters as $parameter) {
    var_dump($parameter);
    if($parameter->isPassedByReference()) {
        echo "This param is passed by reference\n";
    } else {
        echo "This param is not passed by reference\n";
    }
    echo "\n";
}

echo "done\n";

"#, &[], false);
    assert_format_bytes(&out, b"Parameters from staticMethod:\n\nobject(ReflectionParameter)#%i (1) {\n  [\"name\"]=>\n  string(8) \"paramOne\"\n}\nThis param is passed by reference\n\nobject(ReflectionParameter)#%i (1) {\n  [\"name\"]=>\n  string(12) \"anotherParam\"\n}\nThis param is not passed by reference\n\nParameters from instanceMethod:\n\nobject(ReflectionParameter)#%i (1) {\n  [\"name\"]=>\n  string(10) \"firstParam\"\n}\nThis param is not passed by reference\n\nobject(ReflectionParameter)#%i (1) {\n  [\"name\"]=>\n  string(11) \"secondParam\"\n}\nThis param is passed by reference\n\ndone\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_003() {
    let out = run_case(r#"<?php

class ReflectTestClass {
    public static function staticMethod($paramOne, $anotherParam = "bob",
                                        &$thirdParam = "jack", $arrayParam = array('one')) {
        echo "hello from test\n";
        echo "third is $thirdParam\n";
        return ++$theIncrement;
    }

}

$jane = "jane";
ReflectTestClass::staticMethod("bob", "jack");

$refMethod = new ReflectionMethod('ReflectTestClass', 'staticMethod');
$refParameters = $refMethod->getParameters();

echo "parameter names from staticMethod method:\n\n";
foreach($refParameters as $parameter) {
    var_dump($parameter);
    if($parameter->isOptional()) {
      echo "this parameter is optional\n";
    } else {
      echo "this parameter is not optional\n";
    }

    if($parameter->isDefaultValueAvailable()) {
      echo "this parameter has a default value\n";
    } else {
      echo "this parameter has no default value\n";
    }

    /*
    $val = 0;
    try {
        $val = $parameter->getDefaultValue();
        var_dump($val);
    } catch (ReflectionException $e) {
        print $e->getMessage();
        echo "\n";
    }
    */

    echo "\n";
}

"#, &[], false);
    assert_format_bytes(&out, b"hello from test\nthird is jack\n\nWarning: Undefined variable $theIncrement in %s on line %d\nparameter names from staticMethod method:\n\nobject(ReflectionParameter)#%d (1) {\n  [\"name\"]=>\n  string(8) \"paramOne\"\n}\nthis parameter is not optional\nthis parameter has no default value\n\nobject(ReflectionParameter)#%d (1) {\n  [\"name\"]=>\n  string(12) \"anotherParam\"\n}\nthis parameter is optional\nthis parameter has a default value\n\nobject(ReflectionParameter)#%d (1) {\n  [\"name\"]=>\n  string(10) \"thirdParam\"\n}\nthis parameter is optional\nthis parameter has a default value\n\nobject(ReflectionParameter)#%d (1) {\n  [\"name\"]=>\n  string(10) \"arrayParam\"\n}\nthis parameter is optional\nthis parameter has a default value\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_DefaultValueConstant_basic1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_defaultvalueconstant_basic1() {
    let out = run_case(r#"<?php

define("CONST_TEST_1", "const1");

function ReflectionParameterTest($test1=array(), $test2 = CONST_TEST_1, $test3 = CASE_LOWER) {
    echo $test;
}
$reflect = new ReflectionFunction('ReflectionParameterTest');
foreach($reflect->getParameters() as $param) {
    if($param->getName() == 'test1') {
        var_dump(@$param->isDefaultValueConstant());
    }
    if($param->getName() == 'test2') {
        var_dump(@$param->isDefaultValueConstant());
    }
    if($param->isDefaultValueAvailable() && @$param->isDefaultValueConstant()) {
        var_dump(@$param->getDefaultValueConstantName());
    }
}

class Foo2 {
    const bar = 'Foo2::bar';
}

class Foo {
    const bar = 'Foo::bar';

    public function baz($param1 = self::bar, $param2=Foo2::bar, $param3=CONST_TEST_1) {
    }
}

$method = new ReflectionMethod('Foo', 'baz');
$params = $method->getParameters();

foreach ($params as $param) {
    if (@$param->isDefaultValueConstant()) {
        var_dump(@$param->getDefaultValueConstantName());
    }
}
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\nstring(12) \"CONST_TEST_1\"\nstring(10) \"CASE_LOWER\"\nstring(9) \"self::bar\"\nstring(9) \"Foo2::bar\"\nstring(12) \"CONST_TEST_1\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_DefaultValueConstant_basic2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_defaultvalueconstant_basic2() {
    let out = run_case(r#"<?php

namespace ReflectionTestNamespace {
    CONST TEST_CONST_1 = "Test Const 1";

    class TestClass {
        const TEST_CONST_2 = "Test Const 2 in class";
    }
}

namespace {
    function ReflectionParameterTest($test=ReflectionTestNamespace\TestClass::TEST_CONST_2, $test2 = ReflectionTestNamespace\CONST_TEST_1) {
        echo $test;
    }
    $reflect = new ReflectionFunction('ReflectionParameterTest');
    foreach($reflect->getParameters() as $param) {
        if($param->isDefaultValueAvailable() && @$param->isDefaultValueConstant()) {
            echo @$param->getDefaultValueConstantName() . "\n";
        }
    }
}
"#, &[], false);
    assert_bytes(&out, b"ReflectionTestNamespace\\TestClass::TEST_CONST_2\nReflectionTestNamespace\\CONST_TEST_1\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_DefaultValueConstant_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_defaultvalueconstant_error() {
    let out = run_case(r#"<?php

define("CONST_TEST_1", "const1");

function ReflectionParameterTest($test, $test2 = CONST_TEST_1) {
    echo $test;
}
$reflect = new ReflectionFunction('ReflectionParameterTest');
foreach($reflect->getParameters() as $param) {
    try {
        echo $param->getDefaultValueConstantName() . "\n";
    } catch(ReflectionException $e) {
        echo $e->getMessage() . "\n";
    }
}
"#, &[], false);
    assert_bytes(&out, b"Internal error: Failed to retrieve the default value\nCONST_TEST_1\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_canBePassedByValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_canbepassedbyvalue() {
    let out = run_case(r#"<?php

function aux($fun) {

    $func = new ReflectionFunction($fun);
    $parameters = $func->getParameters();
    foreach($parameters as $parameter) {
        echo "Name: ", $parameter->getName(), "\n";
        echo "Is passed by reference: ", $parameter->isPassedByReference()?"yes":"no", "\n";
        echo "Can be passed by value: ", $parameter->canBePassedByValue()?"yes":"no", "\n";
        echo "\n";
    }

}

echo "=> array_multisort:\n\n";

aux('array_multisort');


echo "=> sort:\n\n";

aux('sort');

echo "=> user function:\n\n";

function ufunc(&$array1, $array2) {}

aux('ufunc');

echo "Done.\n";

"#, &[], false);
    assert_bytes(&out, b"=> array_multisort:\n\nName: array\nIs passed by reference: yes\nCan be passed by value: yes\n\nName: rest\nIs passed by reference: yes\nCan be passed by value: yes\n\n=> sort:\n\nName: array\nIs passed by reference: yes\nCan be passed by value: no\n\nName: flags\nIs passed by reference: no\nCan be passed by value: yes\n\n=> user function:\n\nName: array1\nIs passed by reference: yes\nCan be passed by value: no\n\nName: array2\nIs passed by reference: no\nCan be passed by value: yes\n\nDone.\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_ctor_cast.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_ctor_cast() {
    let out = run_case(r#"<?php

class A {}
try {
    new ReflectionParameter([
        A::class,
        new class { public function __toString() { return 'method'; } }
    ], 'param');
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Method A::method() does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_double_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_double_construct() {
    let out = run_case(r#"<?php

$closure = function (int $x): void {};
$r = new ReflectionParameter($closure, 'x');
var_dump($r);
$r->__construct($closure, 'x');
var_dump($r);
$r->__construct('ord', 'character');
var_dump($r);

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionParameter)#2 (1) {\n  [\"name\"]=>\n  string(1) \"x\"\n}\nobject(ReflectionParameter)#2 (1) {\n  [\"name\"]=>\n  string(1) \"x\"\n}\nobject(ReflectionParameter)#2 (1) {\n  [\"name\"]=>\n  string(9) \"character\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_export_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_export_basic() {
    let out = run_case(r#"<?php
function ReflectionParameterTest($test, $test2 = null) {
    echo $test;
}
$reflect = new ReflectionFunction('ReflectionParameterTest');
foreach($reflect->getParameters() as $key => $value) {
    echo new ReflectionParameter('ReflectionParameterTest', $key), "\n";
}
"#, &[], false);
    assert_bytes(&out, b"Parameter #0 [ <required> $test ]\nParameter #1 [ <optional> $test2 = NULL ]\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_getClass_self_parent_closure.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_getclass_self_parent_closure() {
    let out = run_case(r#"<?php

$fn1 = function(self $x) {};
try {
    (new ReflectionFunction($fn1))->getParameters()[0]->getClass();
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}

$fn2 = function(parent $x) {};
try {
    (new ReflectionFunction($fn2))->getParameters()[0]->getClass();
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}

class Test {}
$fn3 = (function(parent $x) {})->bindTo(new Test, Test::class);
try {
    (new ReflectionFunction($fn3))->getParameters()[0]->getClass();
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}

"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nParameter uses \"self\" as type but function is not a class member\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nParameter uses \"parent\" as type but function is not a class member\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nParameter uses \"parent\" as type although class does not have a parent\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_getDeclaringFunction_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_getdeclaringfunction_basic() {
    let out = run_case(r#"<?php
function ReflectionParameterTest($test, $test2 = null) {
    echo $test;
}
$reflect = new ReflectionFunction('ReflectionParameterTest');
$params = $reflect->getParameters();
foreach($params as $key => $value) {
    echo $value->getDeclaringFunction() . "\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"Function [ <user> function ReflectionParameterTest ] {\n  @@ %s.php %d - %d\n\n  - Parameters [2] {\n    Parameter #0 [ <required> $test ]\n    Parameter #1 [ <optional> $test2 = NULL ]\n  }\n}\n\nFunction [ <user> function ReflectionParameterTest ] {\n  @@ %s.php %d - %d\n\n  - Parameters [2] {\n    Parameter #0 [ <required> $test ]\n    Parameter #1 [ <optional> $test2 = NULL ]\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_getPosition_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_getposition_basic() {
    let out = run_case(r#"<?php
function ReflectionParameterTest($test, $test2 = null) {
    echo $test;
}
$reflect = new ReflectionFunction('ReflectionParameterTest');
$params = $reflect->getParameters();
foreach($params as $key => $value) {
    var_dump($value->getPosition());
}
"#, &[], false);
    assert_bytes(&out, b"int(0)\nint(1)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_invalidMethodInConstructor.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_invalidmethodinconstructor() {
    let out = run_case(r#"<?php

// Invalid class name
try {
    new ReflectionParameter (array ('A', 'b'), 0);
} catch (ReflectionException $e) { echo $e->getMessage()."\n"; }

// Invalid class method
try {
    new ReflectionParameter (array ('C', 'b'), 0);
} catch (ReflectionException $e) { echo $e->getMessage ()."\n"; }

// Invalid object method
try {
    new ReflectionParameter (array (new C, 'b'), 0);
} catch (ReflectionException $e) { echo $e->getMessage ()."\n"; }


class C {
}

try {
    new ReflectionParameter(array ('A', 'b'));
}
catch(TypeError $e) {
    printf( "Ok - %s\n", $e->getMessage());
}

try {
    new ReflectionParameter(0, 0);
}
catch(ReflectionException $e) {
    printf( "Ok - %s\n", $e->getMessage());
}

echo "Done.\n";

"#, &[], false);
    assert_bytes(&out, b"Class \"A\" does not exist\nMethod C::b() does not exist\nMethod C::b() does not exist\nOk - ReflectionParameter::__construct() expects exactly 2 arguments, 1 given\nOk - ReflectionParameter::__construct(): Argument #1 ($function) must be a string, an array(class, method), or a callable object, int given\nDone.\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_isDefault.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_isdefault() {
    let out = run_case(r#"<?php
#[AllowDynamicProperties]
class A {
public $defprop;
}
$a = new A;
$a->myprop = null;

$ro = new ReflectionObject($a);
$props = $ro->getProperties();
$prop1 = $props[0];
var_dump($prop1->isDefault());
$prop2 = $props[1];
var_dump($prop2->isDefault());

var_dump($ro->getProperty('defprop')->isDefault());
var_dump($ro->getProperty('myprop')->isDefault());

$prop1 = new ReflectionProperty($a, 'defprop');
$prop2 = new ReflectionProperty($a, 'myprop');
var_dump($prop1->isDefault());
var_dump($prop2->isDefault());
"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_isVariadic_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_isvariadic_basic() {
    let out = run_case(r#"<?php

function test1($args) {}
function test2(...$args) {}
function test3($arg, ...$args) {}

$r1 = new ReflectionFunction('test1');
$r2 = new ReflectionFunction('test2');
$r3 = new ReflectionFunction('test3');

var_dump($r1->getParameters()[0]->isVariadic());
var_dump($r2->getParameters()[0]->isVariadic());
var_dump($r3->getParameters()[0]->isVariadic());
var_dump($r3->getParameters()[1]->isVariadic());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_leading_backslash.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_leading_backslash() {
    let out = run_case(r#"<?php

function demo(string $arg) {}

$p = new ReflectionParameter("\\demo", 0);
var_dump($p->getName());

$p = new ReflectionParameter("demo", 0);
var_dump($p->getName());

"#, &[], false);
    assert_bytes(&out, b"string(3) \"arg\"\nstring(3) \"arg\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_new_initializer.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_new_initializer() {
    let out = run_case(r#"<?php

function test(
    $p1 = new stdClass,
    $p2 = new SomeClass(new With, some: new Parameters)
) {}

echo new ReflectionParameter('test', 'p1'), "\n";
echo new ReflectionParameter('test', 'p2'), "\n";

"#, &[], false);
    assert_bytes(&out, b"Parameter #0 [ <optional> $p1 = new \\stdClass() ]\nParameter #1 [ <optional> $p2 = new \\SomeClass(new \\With(), some: new \\Parameters()) ]\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionParameter_toString_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionparameter_tostring_basic() {
    let out = run_case(r#"<?php
function ReflectionParameterTest($test, $test2 = null, ...$test3) {
    echo $test;
}
$reflect = new ReflectionFunction('ReflectionParameterTest');
$params = $reflect->getParameters();
foreach($params as $key => $value) {
    echo $value->__toString() . "\n";
}
"#, &[], false);
    assert_bytes(&out, b"Parameter #0 [ <required> $test ]\nParameter #1 [ <optional> $test2 = NULL ]\nParameter #2 [ <optional> ...$test3 ]\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_basic1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_basic1() {
    let out = run_case(r#"<?php

function reflectProperty($class, $property) {
    $propInfo = new ReflectionProperty($class, $property);
    echo "**********************************\n";
    echo "Reflecting on property $class::$property\n\n";
    echo "__toString():\n";
    var_dump($propInfo->__toString());
    echo "getName():\n";
    var_dump($propInfo->getName());
    echo "isPublic():\n";
    var_dump($propInfo->isPublic());
    echo "isPrivate():\n";
    var_dump($propInfo->isPrivate());
    echo "isProtected():\n";
    var_dump($propInfo->isProtected());
    echo "isStatic():\n";
    var_dump($propInfo->isStatic());
    $instance = new $class();
    if ($propInfo->isPublic()) {
        echo "getValue():\n";
        var_dump($propInfo->getValue($instance));
        $propInfo->setValue($instance, "NewValue");
        echo "getValue() after a setValue():\n";
        var_dump($propInfo->getValue($instance));
    }
    echo "\n**********************************\n";
}

class TestClass {
    public $pub;
    static public $stat = "static property";
    protected $prot = 4;
    private $priv = "keepOut";
}

reflectProperty("TestClass", "pub");
reflectProperty("TestClass", "stat");
reflectProperty("TestClass", "prot");
reflectProperty("TestClass", "priv");

"#, &[], false);
    assert_bytes(&out, b"**********************************\nReflecting on property TestClass::pub\n\n__toString():\nstring(32) \"Property [ public $pub = NULL ]\n\"\ngetName():\nstring(3) \"pub\"\nisPublic():\nbool(true)\nisPrivate():\nbool(false)\nisProtected():\nbool(false)\nisStatic():\nbool(false)\ngetValue():\nNULL\ngetValue() after a setValue():\nstring(8) \"NewValue\"\n\n**********************************\n**********************************\nReflecting on property TestClass::stat\n\n__toString():\nstring(53) \"Property [ public static $stat = 'static property' ]\n\"\ngetName():\nstring(4) \"stat\"\nisPublic():\nbool(true)\nisPrivate():\nbool(false)\nisProtected():\nbool(false)\nisStatic():\nbool(true)\ngetValue():\nstring(15) \"static property\"\ngetValue() after a setValue():\nstring(8) \"NewValue\"\n\n**********************************\n**********************************\nReflecting on property TestClass::prot\n\n__toString():\nstring(33) \"Property [ protected $prot = 4 ]\n\"\ngetName():\nstring(4) \"prot\"\nisPublic():\nbool(false)\nisPrivate():\nbool(false)\nisProtected():\nbool(true)\nisStatic():\nbool(false)\n\n**********************************\n**********************************\nReflecting on property TestClass::priv\n\n__toString():\nstring(39) \"Property [ private $priv = 'keepOut' ]\n\"\ngetName():\nstring(4) \"priv\"\nisPublic():\nbool(false)\nisPrivate():\nbool(true)\nisProtected():\nbool(false)\nisStatic():\nbool(false)\n\n**********************************\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_basic2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_basic2() {
    let out = run_case(r#"<?php

function reflectProperty($classOrObj, $property, $className = null) {
    $className ??= $classOrObj;
    $propInfo = new ReflectionProperty($classOrObj, $property);
    echo "**********************************\n";
    echo "Reflecting on property $className::$property\n\n";
    echo "isDefault():\n";
    var_dump($propInfo->isDefault());
    echo "isDynamic():\n";
    var_dump($propInfo->isDynamic());
    echo "getModifiers():\n";
    var_dump($propInfo->getModifiers());
    echo "getDeclaringClass():\n";
    var_dump($propInfo->getDeclaringClass());
    echo "getDocComment():\n";
    var_dump($propInfo->getDocComment());
    echo "\n**********************************\n";
}

#[AllowDynamicProperties]
class TestClass {
    public $pub;
    static public $stat = "static property";
    /**
     * This property has a comment.
     */
    protected $prot = 4;
    private $priv = "keepOut";
}

reflectProperty("TestClass", "pub");
reflectProperty("TestClass", "stat");
reflectProperty("TestClass", "prot");
reflectProperty("TestClass", "priv");

$obj = new TestClass();
$obj->dyn = 'dynamic';
reflectProperty($obj, "dyn", "TestClass");

"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_format_bytes(&out, b"**********************************\nReflecting on property TestClass::pub\n\nisDefault():\nbool(true)\nisDynamic():\nbool(false)\ngetModifiers():\nint(1)\ngetDeclaringClass():\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nbool(false)\n\n**********************************\n**********************************\nReflecting on property TestClass::stat\n\nisDefault():\nbool(true)\nisDynamic():\nbool(false)\ngetModifiers():\nint(17)\ngetDeclaringClass():\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nbool(false)\n\n**********************************\n**********************************\nReflecting on property TestClass::prot\n\nisDefault():\nbool(true)\nisDynamic():\nbool(false)\ngetModifiers():\nint(2)\ngetDeclaringClass():\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nstring(%d) \"/**\n     * This property has a comment.\n     */\"\n\n**********************************\n**********************************\nReflecting on property TestClass::priv\n\nisDefault():\nbool(true)\nisDynamic():\nbool(false)\ngetModifiers():\nint(4)\ngetDeclaringClass():\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nbool(false)\n\n**********************************\n**********************************\nReflecting on property TestClass::dyn\n\nisDefault():\nbool(false)\nisDynamic():\nbool(true)\ngetModifiers():\nint(1)\ngetDeclaringClass():\nobject(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(9) \"TestClass\"\n}\ngetDocComment():\nbool(false)\n\n**********************************\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_constructor_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_constructor_error() {
    let out = run_case(r#"<?php

class TestClass {
}

$a = 5;

echo "Non-existent class:\n";
try {
    new ReflectionProperty("NonExistentClass", "prop");
} catch (ReflectionException $e) {
    echo $e->getMessage();
}

echo "\n\nWrong property parameter type:\n";
try {
    new ReflectionProperty($a, 'TestClass');
}
catch(ReflectionException $e) {
    echo $e->getMessage();
}

echo "\n\nNon-existent property:\n";
try {
    new ReflectionProperty('TestClass', "nonExistentProperty");
}
catch(ReflectionException $e) {
    echo $e->getMessage();
}

"#, &[], false);
    assert_bytes(&out, b"Non-existent class:\nClass \"NonExistentClass\" does not exist\n\nWrong property parameter type:\nClass \"5\" does not exist\n\nNon-existent property:\nProperty TestClass::$nonExistentProperty does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_constructor_variation1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_constructor_variation1() {
    let out = run_case(r#"<?php

class C {
    private $p = 1;

    static function testFromC() {
        try {
          $rp = new ReflectionProperty("D", "p");
          var_dump($rp);
        } catch (Exception $e) {
            echo $e->getMessage();
        }
    }
}

class D extends C{
    static function testFromD() {
        try {
          $rp = new ReflectionProperty("D", "p");
          var_dump($rp);
        } catch (Exception $e) {
            echo $e->getMessage();
        }
    }
}

echo "--> Reflect inherited private from global scope:\n";
try {
  $rp = new ReflectionProperty("D", "p");
  var_dump($rp);
} catch (Exception $e) {
    echo $e->getMessage();
}

echo "\n\n--> Reflect inherited private from declaring scope:\n";
C::testFromC();

echo "\n\n--> Reflect inherited private from declaring scope via subclass:\n";
D::testFromC();

echo "\n\n--> Reflect inherited private from subclass:\n";
D::testFromD();
"#, &[], false);
    assert_bytes(&out, b"--> Reflect inherited private from global scope:\nProperty D::$p does not exist\n\n--> Reflect inherited private from declaring scope:\nProperty D::$p does not exist\n\n--> Reflect inherited private from declaring scope via subclass:\nProperty D::$p does not exist\n\n--> Reflect inherited private from subclass:\nProperty D::$p does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_double_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_double_construct() {
    let out = run_case(r#"<?php

$r = new ReflectionProperty(Exception::class, 'message');
var_dump($r);
$r->__construct(Exception::class, 'message');
var_dump($r);

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionProperty)#1 (2) {\n  [\"name\"]=>\n  string(7) \"message\"\n  [\"class\"]=>\n  string(9) \"Exception\"\n}\nobject(ReflectionProperty)#1 (2) {\n  [\"name\"]=>\n  string(7) \"message\"\n  [\"class\"]=>\n  string(9) \"Exception\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_error() {
    let out = run_case(r#"<?php

class C {
    public static $p;
}

try {
    new ReflectionProperty();
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}
try {
    new ReflectionProperty('C::p');
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}

try {
    new ReflectionProperty('C', 'p', 'x');
} catch (TypeError $re) {
    echo "Ok - ".$re->getMessage().PHP_EOL;
}

"#, &[], false);
    assert_bytes(&out, b"Ok - ReflectionProperty::__construct() expects exactly 2 arguments, 0 given\nOk - ReflectionProperty::__construct() expects exactly 2 arguments, 1 given\nOk - ReflectionProperty::__construct() expects exactly 2 arguments, 3 given\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getDeclaringClass_variation1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getdeclaringclass_variation1() {
    let out = run_case(r#"<?php

class A {
    public $prop;
}

class B extends A {
}

$propInfo = new ReflectionProperty('B', 'prop');
var_dump($propInfo->getDeclaringClass());

"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionClass)#%d (1) {\n  [\"name\"]=>\n  string(1) \"A\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getDefaultValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getdefaultvalue() {
    let out = run_case(r#"<?php

define('FOO', 42);

#[AllowDynamicProperties]
class TestClass
{
    public $foo;
    public $bar = 'baz';

    public static $static1;
    public static $static2 = 1234;

    public int $val1;
    public int $val2 = 1234;

    public ?int $nullable;
    public ?int $nullable2 = null;

    public $constantAst = 2 * 2;
    public $constantRuntimeAst = FOO;
}

$property = new ReflectionProperty(TestClass::class, 'foo');
var_dump($property->getDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'bar');
var_dump($property->getDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'static1');
var_dump($property->getDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'static2');
var_dump($property->getDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'val1');
var_dump($property->getDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'val2');
var_dump($property->getDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'nullable');
var_dump($property->getDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'nullable2');
var_dump($property->getDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'constantAst');
var_dump($property->getDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'constantRuntimeAst');
var_dump($property->getDefaultValue());

$test = new TestClass;
$test->dynamic = null;
$property = new ReflectionProperty($test, 'dynamic');
var_dump($property->getDefaultValue());

"#, &[], false);
    assert_format_bytes(&out, b"NULL\nstring(3) \"baz\"\nNULL\nint(1234)\n\nDeprecated: ReflectionProperty::getDefaultValue() for a property without a default value is deprecated, use ReflectionProperty::hasDefaultValue() to check if the default value exists in %s on line %d\nNULL\nint(1234)\n\nDeprecated: ReflectionProperty::getDefaultValue() for a property without a default value is deprecated, use ReflectionProperty::hasDefaultValue() to check if the default value exists in %s on line %d\nNULL\nNULL\nint(4)\nint(42)\n\nDeprecated: ReflectionProperty::getDefaultValue() for a property without a default value is deprecated, use ReflectionProperty::hasDefaultValue() to check if the default value exists in %s on line %d\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getDocComment_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getdoccomment_basic() {
    let out = run_case(r#"<?php

class A {
    /**
     * My Doc Comment for $a
     *
     */
    public $a = 2, $b, $c = 1;
    /**
     * My Doc Comment for $d
     */
    var $d;
    /**Not a doc comment */
    private $e;
    /**
     * Doc comment for $f
     */
    static protected $f;
}

class B extends A {
    public $a = 2;
    /** A doc comment for $b */
    var $b, $c = 1;
    /** A doc comment for $e */
    var $e;
}

foreach(array('A', 'B') as $class) {
    $rc = new ReflectionClass($class);
    $rps = $rc->getProperties();
    foreach($rps as $rp) {
        echo "\n\n---> Doc comment for $class::$" . $rp->getName() . ":\n";
        var_dump($rp->getDocComment());
    }
}

"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_format_bytes(&out, b"---> Doc comment for A::$a:\nstring(%d) \"/**\n     * My Doc Comment for $a\n     *\n     */\"\n\n\n---> Doc comment for A::$b:\nbool(false)\n\n\n---> Doc comment for A::$c:\nbool(false)\n\n\n---> Doc comment for A::$d:\nstring(%d) \"/**\n     * My Doc Comment for $d\n     */\"\n\n\n---> Doc comment for A::$e:\nbool(false)\n\n\n---> Doc comment for A::$f:\nstring(%d) \"/**\n     * Doc comment for $f\n     */\"\n\n\n---> Doc comment for B::$a:\nbool(false)\n\n\n---> Doc comment for B::$b:\nstring(%d) \"/** A doc comment for $b */\"\n\n\n---> Doc comment for B::$c:\nbool(false)\n\n\n---> Doc comment for B::$e:\nstring(%d) \"/** A doc comment for $e */\"\n\n\n---> Doc comment for B::$d:\nstring(%d) \"/**\n     * My Doc Comment for $d\n     */\"\n\n\n---> Doc comment for B::$f:\nstring(%d) \"/**\n     * Doc comment for $f\n     */\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getMangledName_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getmangledname_basic() {
    let out = run_case(r#"<?php

class TestClass {
    public $publicProp = 'public';
    protected $protectedProp = 'protected';
    private $privateProp = 'private';
}

function testMangledName($class, $property) {
    $reflection = new ReflectionProperty($class, $property);
    echo "Property: $property\n";
    echo "getName(): " . $reflection->getName() . "\n";
    echo "getMangledName(): " . $reflection->getMangledName() . "\n";
    
    $obj = new $class();
    $array = (array) $obj;
    echo "In array cast: " . (array_key_exists($reflection->getMangledName(), $array) ? "found" : "not found") . "\n";
    echo "\n";
}

testMangledName('TestClass', 'publicProp');
testMangledName('TestClass', 'protectedProp');  
testMangledName('TestClass', 'privateProp');

"#, &[], false);
    assert_format_bytes(&out, b"Property: publicProp\ngetName(): publicProp\ngetMangledName(): publicProp\nIn array cast: found\n\nProperty: protectedProp\ngetName(): protectedProp\ngetMangledName(): %0*%0protectedProp\nIn array cast: found\n\nProperty: privateProp\ngetName(): privateProp\ngetMangledName(): %0TestClass%0privateProp\nIn array cast: found\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getMangledName_dynamic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getmangledname_dynamic() {
    let out = run_case(r#"<?php

echo "=== Testing stdClass with dynamic properties ===\n";
$stdObj = new stdClass();
$stdObj->prop1 = 'value1';
$stdObj->{'special-name'} = 'special value';
$stdObj->{'123numeric'} = 'numeric start';

function testDynamicProperty($obj, $property, $description) {
    try {
        $reflection = new ReflectionProperty($obj, $property);
        echo "$description:\n";
        echo "  getName(): " . $reflection->getName() . "\n";
        echo "  getMangledName(): " . $reflection->getMangledName() . "\n";
        
        $array = (array) $obj;
        echo "  Found in array cast: " . (array_key_exists($reflection->getMangledName(), $array) ? "yes" : "no") . "\n";
        echo "\n";
    } catch (ReflectionException $e) {
        echo "$description: EXCEPTION - " . $e->getMessage() . "\n\n";
    }
}

testDynamicProperty($stdObj, 'prop1', 'stdClass property prop1');
testDynamicProperty($stdObj, 'special-name', 'stdClass property with special name');
testDynamicProperty($stdObj, '123numeric', 'stdClass property starting with number');

echo "=== Testing edge cases ===\n";
$numericObj = (object)[true];
testDynamicProperty($numericObj, '0', 'Property name as number');

$nullByteObj = (object)["foo\0" => true];
testDynamicProperty($nullByteObj, "foo\0", 'Property name with null byte');

$invalidObj = (object)["::" => true];
testDynamicProperty($invalidObj, '::', 'Invalid property name');

echo "=== Testing regular class with dynamic properties ===\n";
#[AllowDynamicProperties]
class TestClass {
    public $existing = 'existing';
}

$obj = new TestClass();
$obj->dynamic = 'dynamic value';
$obj->anotherDynamic = 'another dynamic';

testDynamicProperty($obj, 'dynamic', 'Regular class dynamic property');
testDynamicProperty($obj, 'anotherDynamic', 'Regular class another dynamic property');

$reflection = new ReflectionProperty($obj, 'existing');
echo "Regular property:\n";
echo "  getName(): " . $reflection->getName() . "\n";
echo "  getMangledName(): " . $reflection->getMangledName() . "\n";

echo "\n=== Testing ReflectionProperty from class vs instance ===\n";
try {
    $reflection = new ReflectionProperty('TestClass', 'dynamic');
    echo "This should not be reached\n";
} catch (ReflectionException $e) {
    echo "Expected exception for class-based reflection: " . $e->getMessage() . "\n";
}

try {
    $reflection = new ReflectionProperty($obj, 'dynamic');
    echo "Instance-based reflection works: " . $reflection->getMangledName() . "\n";
} catch (ReflectionException $e) {
    echo "Unexpected exception: " . $e->getMessage() . "\n";
}

"#, &[], false);
    assert_format_bytes(&out, b"=== Testing stdClass with dynamic properties ===\nstdClass property prop1:\n  getName(): prop1\n  getMangledName(): prop1\n  Found in array cast: yes\n\nstdClass property with special name:\n  getName(): special-name\n  getMangledName(): special-name\n  Found in array cast: yes\n\nstdClass property starting with number:\n  getName(): 123numeric\n  getMangledName(): 123numeric\n  Found in array cast: yes\n\n=== Testing edge cases ===\nProperty name as number:\n  getName(): 0\n  getMangledName(): 0\n  Found in array cast: yes\n\nProperty name with null byte:\n  getName(): foo%0\n  getMangledName(): foo%0\n  Found in array cast: yes\n\nInvalid property name:\n  getName(): ::\n  getMangledName(): ::\n  Found in array cast: yes\n\n=== Testing regular class with dynamic properties ===\nRegular class dynamic property:\n  getName(): dynamic\n  getMangledName(): dynamic\n  Found in array cast: yes\n\nRegular class another dynamic property:\n  getName(): anotherDynamic\n  getMangledName(): anotherDynamic\n  Found in array cast: yes\n\nRegular property:\n  getName(): existing\n  getMangledName(): existing\n\n=== Testing ReflectionProperty from class vs instance ===\nExpected exception for class-based reflection: Property TestClass::$dynamic does not exist\nInstance-based reflection works: dynamic\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getMangledName_hooks.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getmangledname_hooks() {
    let out = run_case(r#"<?php

echo "=== Testing virtual hooked properties ===\n";

class Demo {
    protected string $foo {
        get => "virtual";
    }
    
    public string $bar {
        get => "hooked getter";
        set => throw new Exception("Cannot set bar");
    }
    
    public string $baz = "backed";
}

$d = new Demo();

function testHookedProperty($obj, $property, $description) {
    try {
        $reflection = new ReflectionProperty($obj, $property);
        echo "$description:\n";
        echo "  getName(): " . $reflection->getName() . "\n";
        echo "  getMangledName(): " . $reflection->getMangledName() . "\n";
        
        $array = (array) $obj;
        echo "  Found in array cast: " . (array_key_exists($reflection->getMangledName(), $array) ? "yes" : "no") . "\n";
        echo "  Has hooks: " . ($reflection->hasHooks() ? "yes" : "no") . "\n";
        echo "\n";
    } catch (ReflectionException $e) {
        echo "$description: EXCEPTION - " . $e->getMessage() . "\n\n";
    }
}

testHookedProperty($d, 'foo', 'Virtual hooked property (protected)');
testHookedProperty($d, 'bar', 'Hooked property with getter/setter (public)');
testHookedProperty($d, 'baz', 'Regular backed property');

echo "=== Object dump ===\n";
var_dump($d);

echo "\n=== Array cast ===\n";
var_dump((array)$d);

"#, &[], false);
    assert_format_bytes(&out, b"=== Testing virtual hooked properties ===\nVirtual hooked property (protected):\n  getName(): foo\n  getMangledName(): %0*%0foo\n  Found in array cast: no\n  Has hooks: yes\n\nHooked property with getter/setter (public):\n  getName(): bar\n  getMangledName(): bar\n  Found in array cast: no\n  Has hooks: yes\n\nRegular backed property:\n  getName(): baz\n  getMangledName(): baz\n  Found in array cast: yes\n  Has hooks: no\n\n=== Object dump ===\nobject(Demo)#1 (1) {\n  [\"bar\"]=>\n  uninitialized(string)\n  [\"baz\"]=>\n  string(6) \"backed\"\n}\n\n=== Array cast ===\narray(1) {\n  [\"baz\"]=>\n  string(6) \"backed\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getMangledName_inheritance.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getmangledname_inheritance() {
    let out = run_case(r#"<?php

class ParentClass {
    public $public = 'parent_public';
    protected $protected = 'parent_protected';
    private $private = 'parent_private';
    private $parentOnly = 'parent_only_private';
}

class ChildClass extends ParentClass {
    private $private = 'child_private';
    protected $childProp = 'child_protected';
}

function testProperty($class, $property) {
    $reflection = new ReflectionProperty($class, $property);
    $obj = new $class();
    $array = (array) $obj;
    
    echo "Class: $class, Property: \$$property\n";
    echo "Mangled name: '" . $reflection->getMangledName() . "'\n";
    echo "Key exists in array cast: " . (array_key_exists($reflection->getMangledName(), $array) ? "yes" : "no") . "\n";
    echo "\n";
}

testProperty('ParentClass', 'public');
testProperty('ParentClass', 'protected');
testProperty('ParentClass', 'private');

testProperty('ChildClass', 'public');
testProperty('ChildClass', 'protected');
testProperty('ChildClass', 'childProp');
testProperty('ChildClass', 'private');

echo "Access to parent's private property not in child:\n";

try {
    $reflection = new ReflectionProperty('ChildClass', 'parentOnly');
    echo "ERROR: Should have failed\n";
} catch (ReflectionException $e) {
    echo "Instance-based creation failed as expected: " . $e->getMessage() . "\n";
}

try {
    $obj = new ChildClass();
    $reflection = new ReflectionProperty($obj, 'parentOnly');
    echo "ERROR: Should have failed\n";
} catch (ReflectionException $e) {
    echo "Object-based creation failed as expected: " . $e->getMessage() . "\n";
}

"#, &[], false);
    assert_format_bytes(&out, b"Class: ParentClass, Property: $public\nMangled name: 'public'\nKey exists in array cast: yes\n\nClass: ParentClass, Property: $protected\nMangled name: '%0*%0protected'\nKey exists in array cast: yes\n\nClass: ParentClass, Property: $private\nMangled name: '%0ParentClass%0private'\nKey exists in array cast: yes\n\nClass: ChildClass, Property: $public\nMangled name: 'public'\nKey exists in array cast: yes\n\nClass: ChildClass, Property: $protected\nMangled name: '%0*%0protected'\nKey exists in array cast: yes\n\nClass: ChildClass, Property: $childProp\nMangled name: '%0*%0childProp'\nKey exists in array cast: yes\n\nClass: ChildClass, Property: $private\nMangled name: '%0ChildClass%0private'\nKey exists in array cast: yes\n\nAccess to parent's private property not in child:\nInstance-based creation failed as expected: Property ChildClass::$parentOnly does not exist\nObject-based creation failed as expected: Property ChildClass::$parentOnly does not exist\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getMangledName_instance.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getmangledname_instance() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class TestClass {
    public $public = 'public';
    protected $protected = 'protected';
    private $private = 'private';
}

$obj = new TestClass();
$obj->dynamic = 'dynamic';

echo "=== Testing ReflectionProperty from CLASS ===\n";

function testFromClass($property) {
    try {
        $reflection = new ReflectionProperty('TestClass', $property);
        echo "Property $property from class:\n";
        echo "  getName(): " . $reflection->getName() . "\n";
        echo "  getMangledName(): " . $reflection->getMangledName() . "\n";
        echo "\n";
    } catch (ReflectionException $e) {
        echo "Property $property from class: EXCEPTION - " . $e->getMessage() . "\n\n";
    }
}

testFromClass('public');
testFromClass('protected');
testFromClass('private');
testFromClass('dynamic');

echo "=== Testing ReflectionProperty from INSTANCE ===\n";

function testFromInstance($obj, $property) {
    try {
        $reflection = new ReflectionProperty($obj, $property);
        echo "Property $property from instance:\n";
        echo "  getName(): " . $reflection->getName() . "\n";
        echo "  getMangledName(): " . $reflection->getMangledName() . "\n";
        
        $array = (array) $obj;
        echo "  Found in array cast: " . (array_key_exists($reflection->getMangledName(), $array) ? "yes" : "no") . "\n";
        echo "\n";
    } catch (ReflectionException $e) {
        echo "Property $property from instance: EXCEPTION - " . $e->getMessage() . "\n\n";
    }
}

testFromInstance($obj, 'public');
testFromInstance($obj, 'protected');
testFromInstance($obj, 'private');

echo "=== Instance array keys ===\n";
$array = (array) $obj;
foreach (array_keys($array) as $key) {
    echo "Key: '$key'\n";
}

"#, &[], false);
    assert_format_bytes(&out, b"=== Testing ReflectionProperty from CLASS ===\nProperty public from class:\n  getName(): public\n  getMangledName(): public\n\nProperty protected from class:\n  getName(): protected\n  getMangledName(): %0*%0protected\n\nProperty private from class:\n  getName(): private\n  getMangledName(): %0TestClass%0private\n\nProperty dynamic from class: EXCEPTION - Property TestClass::$dynamic does not exist\n\n=== Testing ReflectionProperty from INSTANCE ===\nProperty public from instance:\n  getName(): public\n  getMangledName(): public\n  Found in array cast: yes\n\nProperty protected from instance:\n  getName(): protected\n  getMangledName(): %0*%0protected\n  Found in array cast: yes\n\nProperty private from instance:\n  getName(): private\n  getMangledName(): %0TestClass%0private\n  Found in array cast: yes\n\n=== Instance array keys ===\nKey: 'public'\nKey: '%0*%0protected'\nKey: '%0TestClass%0private'\nKey: 'dynamic'\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getMangledName_override.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getmangledname_override() {
    let out = run_case(r#"<?php

class Parent1 {
    public $prop = 'parent_public';
    protected $protectedProp = 'parent_protected';
    private $privateProp = 'parent_private';
}

class Child1 extends Parent1 {
    // same visibility
    public $prop = 'child_public';
    
    // overridden visibility
    public $protectedProp = 'child_public_from_protected';
}

class Parent2 {
    protected $visibilityTest = 'parent_protected';
}

class Child2 extends Parent2 {
    // overriden visibility
    public $visibilityTest = 'child_public';
}

function testPropertyOverride($class, $property, $description) {
    echo "$description:\n";
    $reflection = new ReflectionProperty($class, $property);
    echo "  Class: $class\n";
    echo "  Property: $property\n";
    echo "  getName(): " . $reflection->getName() . "\n";
    echo "  getMangledName(): " . $reflection->getMangledName() . "\n";
    echo "  Visibility: " . ($reflection->isPublic() ? 'public' : ($reflection->isProtected() ? 'protected' : 'private')) . "\n";
    
    $obj = new $class();
    $array = (array) $obj;
    echo "  Found in array cast: " . (array_key_exists($reflection->getMangledName(), $array) ? "yes" : "no") . "\n";
    echo "\n";
}

testPropertyOverride('Parent1', 'prop', 'Parent public property');
testPropertyOverride('Child1', 'prop', 'Child public property (overrides parent public)');

testPropertyOverride('Parent1', 'protectedProp', 'Parent protected property');
testPropertyOverride('Child1', 'protectedProp', 'Child public property (overrides parent protected)');

testPropertyOverride('Parent2', 'visibilityTest', 'Parent protected property');
testPropertyOverride('Child2', 'visibilityTest', 'Child public property (overrides parent protected)');

testPropertyOverride('Parent1', 'privateProp', 'Parent private property');

echo "Child1 instance array keys:\n";
$child1 = new Child1();
$array = (array) $child1;
foreach (array_keys($array) as $key) {
    echo "  '$key'\n";
}

"#, &[], false);
    assert_format_bytes(&out, b"Parent public property:\n  Class: Parent1\n  Property: prop\n  getName(): prop\n  getMangledName(): prop\n  Visibility: public\n  Found in array cast: yes\n\nChild public property (overrides parent public):\n  Class: Child1\n  Property: prop\n  getName(): prop\n  getMangledName(): prop\n  Visibility: public\n  Found in array cast: yes\n\nParent protected property:\n  Class: Parent1\n  Property: protectedProp\n  getName(): protectedProp\n  getMangledName(): %0*%0protectedProp\n  Visibility: protected\n  Found in array cast: yes\n\nChild public property (overrides parent protected):\n  Class: Child1\n  Property: protectedProp\n  getName(): protectedProp\n  getMangledName(): protectedProp\n  Visibility: public\n  Found in array cast: yes\n\nParent protected property:\n  Class: Parent2\n  Property: visibilityTest\n  getName(): visibilityTest\n  getMangledName(): %0*%0visibilityTest\n  Visibility: protected\n  Found in array cast: yes\n\nChild public property (overrides parent protected):\n  Class: Child2\n  Property: visibilityTest\n  getName(): visibilityTest\n  getMangledName(): visibilityTest\n  Visibility: public\n  Found in array cast: yes\n\nParent private property:\n  Class: Parent1\n  Property: privateProp\n  getName(): privateProp\n  getMangledName(): %0Parent1%0privateProp\n  Visibility: private\n  Found in array cast: yes\n\nChild1 instance array keys:\n  'prop'\n  'protectedProp'\n  '%0Parent1%0privateProp'\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getModifiers.001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getmodifiers_001() {
    let out = run_case(r#"<?php

function reflectProperty($class, $property) {
    $propInfo = new ReflectionProperty($class, $property);

    echo "**********************************\n";
    echo "Reflecting on property $class::$property\n\n";

    echo "getModifiers():\n";
    var_dump($propInfo->getModifiers());

    echo "\n**********************************\n";
}

class TestClass
{
    public $pub;
    static public $stat = "static property";
    /**
     * This property has a comment.
     */
    protected $prot = 4;
    private $priv = "keepOut";
}

reflectProperty("TestClass", "pub");
reflectProperty("TestClass", "stat");
reflectProperty("TestClass", "prot");
reflectProperty("TestClass", "priv");

"#, &[], false);
    assert_bytes(&out, b"**********************************\nReflecting on property TestClass::pub\n\ngetModifiers():\nint(1)\n\n**********************************\n**********************************\nReflecting on property TestClass::stat\n\ngetModifiers():\nint(17)\n\n**********************************\n**********************************\nReflecting on property TestClass::prot\n\ngetModifiers():\nint(2)\n\n**********************************\n**********************************\nReflecting on property TestClass::priv\n\ngetModifiers():\nint(4)\n\n**********************************\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getModifiers_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getmodifiers_basic() {
    let out = run_case(r#"<?php

class C {
    public $a1;
    protected $a2;
    private $a3;
    static public $a4;
    static protected $a5;
    static private $a6;
    public final $a7;
    public static final $a8;
    public $a9 { set { $this->a9 = strtoupper($value); } }
    public $a10 { get { return 42; } }
}

class D extends C {
    public $a1;
    protected $a2;
    private $a3;
    static public $a4;
    static protected $a5;
    static private $a6;
}

for ($i = 1;$i <= 10;$i++) {
    $rp = new ReflectionProperty("C", "a$i");
    echo "C::a$i: ";
    var_dump($rp->getModifiers());
    $rp = new ReflectionProperty("D", "a$i");
    echo "D::a$i: ";
    var_dump($rp->getModifiers());
}

"#, &[], false);
    assert_bytes(&out, b"C::a1: int(1)\nD::a1: int(1)\nC::a2: int(2)\nD::a2: int(2)\nC::a3: int(4)\nD::a3: int(4)\nC::a4: int(17)\nD::a4: int(17)\nC::a5: int(18)\nD::a5: int(18)\nC::a6: int(20)\nD::a6: int(20)\nC::a7: int(33)\nD::a7: int(33)\nC::a8: int(49)\nD::a8: int(49)\nC::a9: int(1)\nD::a9: int(1)\nC::a10: int(513)\nD::a10: int(513)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getSettableType.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getsettabletype() {
    let out = run_case(r#"<?php

class Test {
    public $plainUntyped;

    public int $plainTyped;

    public $virtualReadOnlyUntyped {
        get => 42;
    }

    public int $virtualReadOnlyTyped {
        get => 42;
    }

    public int $asymmetricVirtualTyped {
        get => 42;
        set(int|string $value) {}
    }

    public $backedUntyped {
        get => $this->backedUntyped;
        set => $value;
    }

    public int $backedTyped {
        get => $this->backedTyped;
        set => $value;
    }

    public int $asymmetricBackedTyped {
        get => $this->backedTyped;
        set(int|string $value) => (int) $value;
    }

    public int $backedTypedGetOnly {
        get => $this->backedTypedGetOnly;
    }
}

$reflectionClass = new ReflectionClass(Test::class);
foreach ($reflectionClass->getProperties() as $reflectionProperty) {
    $type = $reflectionProperty->getSettableType();
    echo ($type ? $type : "NULL") . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"NULL\nint\nnever\nnever\nstring|int\nNULL\nint\nstring|int\nint\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_getValue_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_getvalue_error() {
    let out = run_case(r#"<?php

class TestClass {
    public $pub;
    public $pub2 = 5;
    static public $stat = "static property";
    protected $prot = 4;
    private $priv = "keepOut";
}

class AnotherClass {
}

$instance = new TestClass();
$invalidInstance = new AnotherClass();
$propInfo = new ReflectionProperty('TestClass', 'pub2');

echo "\nInstance without property:\n";
$propInfo = new ReflectionProperty('TestClass', 'stat');

echo "\nStatic property / too many args:\n";
try {
    var_dump($propInfo->getValue($instance, true));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

echo "\nProtected property:\n";
$propInfo = new ReflectionProperty('TestClass', 'prot');
var_dump($propInfo->getValue($instance));

echo "\n\nInvalid instance:\n";
$propInfo = new ReflectionProperty('TestClass', 'pub2');
try {
    var_dump($propInfo->getValue($invalidInstance));
} catch (ReflectionException $e) {
    echo $e->getMessage();
}

echo "\n\nMissing instance:\n";
try {
    var_dump($propInfo->getValue());
} catch (TypeError $e) {
    echo $e->getMessage();
}

"#, &[], false);
    assert_bytes(&out, b"Instance without property:\n\nStatic property / too many args:\nReflectionProperty::getValue() expects at most 1 argument, 2 given\n\nProtected property:\nint(4)\n\n\nInvalid instance:\nGiven object is not an instance of the class this property was declared in\n\nMissing instance:\nReflectionProperty::getValue(): Argument #1 ($object) must be provided for instance properties\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_hasDefaultValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_hasdefaultvalue() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class TestClass
{
    public $foo;
    public $bar = 'baz';

    public static $static1;
    public static $static2 = 1234;

    public int $val1;
    public int $val2 = 1234;

    public ?int $nullable;
    public ?int $nullable2 = null;
}

$property = new ReflectionProperty(TestClass::class, 'foo');
var_dump($property->hasDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'bar');
var_dump($property->hasDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'static1');
var_dump($property->hasDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'static2');
var_dump($property->hasDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'val1');
var_dump($property->hasDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'val2');
var_dump($property->hasDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'nullable');
var_dump($property->hasDefaultValue());

$property = new ReflectionProperty(TestClass::class, 'nullable2');
var_dump($property->hasDefaultValue());

$test = new TestClass;
$test->dynamic = null;
$property = new ReflectionProperty($test, 'dynamic');
var_dump($property->hasDefaultValue());

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_isDefault_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_isdefault_basic() {
    let out = run_case(r#"<?php

function reflectProperty($class, $property) {
    $propInfo = new ReflectionProperty($class, $property);
    echo "**********************************\n";
    echo "Reflecting on property $class::$property\n\n";
    echo "isDefault():\n";
    var_dump($propInfo->isDefault());
    echo "\n**********************************\n";
}

class TestClass {
    public $pub;
    static public $stat = "static property";
    protected $prot = 4;
    private $priv = "keepOut";
}

reflectProperty("TestClass", "pub");
reflectProperty("TestClass", "stat");
reflectProperty("TestClass", "prot");
reflectProperty("TestClass", "priv");

"#, &[], false);
    assert_bytes(&out, b"**********************************\nReflecting on property TestClass::pub\n\nisDefault():\nbool(true)\n\n**********************************\n**********************************\nReflecting on property TestClass::stat\n\nisDefault():\nbool(true)\n\n**********************************\n**********************************\nReflecting on property TestClass::prot\n\nisDefault():\nbool(true)\n\n**********************************\n**********************************\nReflecting on property TestClass::priv\n\nisDefault():\nbool(true)\n\n**********************************\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_isDynamic_basic.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_isdynamic_basic() {
    let out = run_case(r#"<?php

function reflectProperty($classOrObj, $property, $className = null) {
    $className ??= $classOrObj;
    $propInfo = new ReflectionProperty($classOrObj, $property);
    echo "**********************************\n";
    echo "Reflecting on property $className::$property\n\n";
    echo "isDynamic():\n";
    var_dump($propInfo->isDynamic());
    echo "\n**********************************\n";
}

#[AllowDynamicProperties]
class TestClass {
    public $pub;
    static public $stat = "static property";
    protected $prot = 4;
    private $priv = "keepOut";
}

reflectProperty("TestClass", "pub");
reflectProperty("TestClass", "stat");
reflectProperty("TestClass", "prot");
reflectProperty("TestClass", "priv");

$obj = new TestClass();
$obj->dyn = 'dynamic';
reflectProperty($obj, "dyn", "TestClass");

"#, &[], false);
    assert_bytes(&out, b"**********************************\nReflecting on property TestClass::pub\n\nisDynamic():\nbool(false)\n\n**********************************\n**********************************\nReflecting on property TestClass::stat\n\nisDynamic():\nbool(false)\n\n**********************************\n**********************************\nReflecting on property TestClass::prot\n\nisDynamic():\nbool(false)\n\n**********************************\n**********************************\nReflecting on property TestClass::priv\n\nisDynamic():\nbool(false)\n\n**********************************\n**********************************\nReflecting on property TestClass::dyn\n\nisDynamic():\nbool(true)\n\n**********************************\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_isFinal.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_isfinal() {
    let out = run_case(r#"<?php

class C {
    public $p1;
    public final $p2;
    public $p3 { get => 42; }
    public final $p4 { get => 42; }
    public protected(set) mixed $p5;
    public protected(set) final mixed $p6;
    public private(set) mixed $p7;
    public private(set) final mixed $p8;

    public function __construct(final $p9, public $p10) {}
}

$rc = new ReflectionClass(C::class);
foreach ($rc->getProperties() as $rp) {
    echo $rp->getName(), ": ";
    var_dump($rp->isFinal());
}

"#, &[], false);
    assert_bytes(&out, b"p1: bool(false)\np2: bool(true)\np3: bool(false)\np4: bool(true)\np5: bool(false)\np6: bool(true)\np7: bool(true)\np8: bool(true)\np9: bool(true)\np10: bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_isInitialized.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_isinitialized() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class A {
    public static ?string $ssv = null;
    public static ?string $ss;
    public static $s;
    public ?int $iv = null;
    public ?int $i;
    public $n;

    private int $p;
}

class B extends A { }

echo "Static properties:\n";
var_dump((new ReflectionProperty(A::class, 'ssv'))->isInitialized());
var_dump((new ReflectionProperty(A::class, 'ss'))->isInitialized());
var_dump((new ReflectionProperty(A::class, 's'))->isInitialized());

echo "Declared properties:\n";
$a = new A;
var_dump((new ReflectionProperty($a, 'iv'))->isInitialized($a));
var_dump((new ReflectionProperty($a, 'i'))->isInitialized($a));
var_dump((new ReflectionProperty($a, 'n'))->isInitialized($a));

echo "Declared properties after unset:\n";
unset($a->iv);
unset($a->i);
unset($a->n);
var_dump((new ReflectionProperty($a, 'i'))->isInitialized($a));
var_dump((new ReflectionProperty($a, 'iv'))->isInitialized($a));
var_dump((new ReflectionProperty($a, 'n'))->isInitialized($a));

echo "Dynamic properties:\n";
$a->d = null;
$rp = new ReflectionProperty($a, 'd');
var_dump($rp->isInitialized($a));
unset($a->d);
var_dump($rp->isInitialized($a));

echo "Visibility handling:\n";
$rp = new ReflectionProperty('A', 'p');
var_dump($rp->isInitialized($a));
var_dump($rp->isInitialized($a));

echo "Object type:\n";
$rp = new ReflectionProperty('B', 'i');
var_dump($rp->isInitialized($a));

try {
    var_dump($rp->isInitialized(new stdClass));
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}

try {
    var_dump($rp->isInitialized());
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

class WithMagic {
    public $prop;
    public int $intProp;

    public function __isset($name) {
        echo "__isset($name)\n";
        return true;
    }

    public function __get($name) {
        echo "__get($name)\n";
        return "foobar";
    }
}

echo "Class with __isset:\n";
$obj = new WithMagic;
unset($obj->prop);
$rp = new ReflectionProperty('WithMagic', 'prop');
var_dump($rp->isInitialized($obj));
$rp = new ReflectionProperty('WithMagic', 'intProp');
var_dump($rp->isInitialized($obj));

"#, &[], false);
    assert_bytes(&out, b"Static properties:\nbool(true)\nbool(false)\nbool(true)\nDeclared properties:\nbool(true)\nbool(false)\nbool(true)\nDeclared properties after unset:\nbool(false)\nbool(false)\nbool(false)\nDynamic properties:\nbool(true)\nbool(false)\nVisibility handling:\nbool(false)\nbool(false)\nObject type:\nbool(false)\nGiven object is not an instance of the class this property was declared in\nReflectionProperty::isInitialized(): Argument #1 ($object) must be provided for instance properties\nClass with __isset:\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_setAccessible.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_setaccessible() {
    let out = run_case(r#"<?php
class A {
    protected $protected = 'a';
    protected static $protectedStatic = 'b';
    private $private = 'c';
    private static $privateStatic = 'd';
}

class B extends A {}

$a               = new A;
$protected       = new ReflectionProperty($a, 'protected');
$protectedStatic = new ReflectionProperty('A', 'protectedStatic');
$private         = new ReflectionProperty($a, 'private');
$privateStatic   = new ReflectionProperty('A', 'privateStatic');

var_dump($protected->getValue($a));
var_dump($protectedStatic->getValue());
var_dump($private->getValue($a));
var_dump($privateStatic->getValue());

$protected->setValue($a, 'e');
$protectedStatic->setValue(null, 'f');
$private->setValue($a, 'g');
$privateStatic->setValue(null, 'h');

var_dump($protected->getValue($a));
var_dump($protectedStatic->getValue());
var_dump($private->getValue($a));
var_dump($privateStatic->getValue());

$protected->setAccessible(FALSE);
$protectedStatic->setAccessible(FALSE);
$private->setAccessible(FALSE);
$privateStatic->setAccessible(FALSE);

var_dump($protected->getValue($a));
var_dump($protectedStatic->getValue());
var_dump($private->getValue($a));
var_dump($privateStatic->getValue());

$protected->setValue($a, 'i');
$protectedStatic->setValue('j');
$private->setValue($a, 'k');
$privateStatic->setValue(null, 'l');

var_dump($protected->getValue($a));
var_dump($protectedStatic->getValue());
var_dump($private->getValue($a));
var_dump($privateStatic->getValue());

$a               = new A;
$b               = new B;
$protected       = new ReflectionProperty($b, 'protected');
$protectedStatic = new ReflectionProperty('B', 'protectedStatic');
$private         = new ReflectionProperty($a, 'private');

var_dump($protected->getValue($b));
var_dump($protectedStatic->getValue());
var_dump($private->getValue($b));

$protected->setValue($b, 'e');
$protectedStatic->setValue(null, 'f');
$private->setValue($b, 'g');

var_dump($protected->getValue($b));
var_dump($protectedStatic->getValue());
var_dump($private->getValue($b));

$protected->setAccessible(FALSE);
$protectedStatic->setAccessible(FALSE);
$private->setAccessible(FALSE);

var_dump($protected->getValue($b));
var_dump($protectedStatic->getValue());
var_dump($private->getValue($b));

$protected->setValue($b, 'h');
$protectedStatic->setValue(null, 'i');
$private->setValue($b, 'j');

var_dump($protected->getValue($b));
var_dump($protectedStatic->getValue());
var_dump($private->getValue($b));
"#, &[], false);
    assert_format_bytes(&out, b"string(1) \"a\"\nstring(1) \"b\"\nstring(1) \"c\"\nstring(1) \"d\"\nstring(1) \"e\"\nstring(1) \"f\"\nstring(1) \"g\"\nstring(1) \"h\"\n\nDeprecated: Method ReflectionProperty::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\n\nDeprecated: Method ReflectionProperty::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\n\nDeprecated: Method ReflectionProperty::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\n\nDeprecated: Method ReflectionProperty::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\nstring(1) \"e\"\nstring(1) \"f\"\nstring(1) \"g\"\nstring(1) \"h\"\n\nDeprecated: Calling ReflectionProperty::setValue() with a single argument is deprecated in %s on line %d\nstring(1) \"i\"\nstring(1) \"j\"\nstring(1) \"k\"\nstring(1) \"l\"\nstring(1) \"a\"\nstring(1) \"j\"\nstring(1) \"c\"\nstring(1) \"e\"\nstring(1) \"f\"\nstring(1) \"g\"\n\nDeprecated: Method ReflectionProperty::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\n\nDeprecated: Method ReflectionProperty::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\n\nDeprecated: Method ReflectionProperty::setAccessible() is deprecated since 8.5, as it has no effect since PHP 8.1 in %s on line %d\nstring(1) \"e\"\nstring(1) \"f\"\nstring(1) \"g\"\nstring(1) \"h\"\nstring(1) \"i\"\nstring(1) \"j\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_setValue_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_setvalue_error() {
    let out = run_case(r#"<?php

class TestClass {
    public $pub;
    public $pub2 = 5;
    static public $stat = "static property";
    protected $prot = 4;
    private $priv = "keepOut";
}

#[AllowDynamicProperties]
class AnotherClass {
}

$instance = new TestClass();
$instanceWithNoProperties = new AnotherClass();
$propInfo = new ReflectionProperty('TestClass', 'pub2');

echo "\nProtected property:\n";

$propInfo = new ReflectionProperty('TestClass', 'prot');
$propInfo->setValue($instance, "NewValue");
var_dump($propInfo->getValue($instance));

echo "\n\nInstance without property:\n";
$propInfo = new ReflectionProperty('TestClass', 'pub2');
var_dump($propInfo->setValue($instanceWithNoProperties, "NewValue"));
var_dump($instanceWithNoProperties->pub2);
"#, &[], false);
    assert_bytes(&out, b"Protected property:\nstring(8) \"NewValue\"\n\n\nInstance without property:\nNULL\nstring(8) \"NewValue\"\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_setValue_readonly.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_setvalue_readonly() {
    let out = run_case(r#"<?php

enum Foo: int {
    case Bar = 0;
}

$reflection = new ReflectionProperty(Foo::class, 'value');

try {
    $reflection->setValue(Foo::Bar, 1);
} catch (Error $e) {
    echo $e->getMessage() . "\n";
}

var_dump(Foo::Bar->value);

"#, &[], false);
    assert_bytes(&out, b"Cannot modify readonly property Foo::$value\nint(0)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_toString_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_tostring_001() {
    let out = run_case(r#"<?php

interface IHookedDemo {
	public mixed $getOnly { get; }
	public mixed $setOnly { set; }
	public mixed $both { get; set; }
}
abstract class HookedDemo {
	abstract public mixed $getOnly { get; }
	abstract public mixed $setOnly { set; }
	abstract public mixed $both { get; set; }
}
class WithHooks {
	public mixed $getOnly {
		get => "always this string";
	}
	public mixed $setOnly {
		set => strtolower($value);
	}
	public mixed $both {
		get => $this->prop3;
		set => strtolower($value);
	}
}
class WithFinalHooks {
	public mixed $getOnly {
		final get => "always this string";
	}
	public mixed $setOnly {
		final set => strtolower($value);
	}
	public mixed $both {
		final get => $this->prop3;
		final set => strtolower($value);
	}
}
class WithMixedHooks {
	public mixed $getIsFinal {
		final get => "always this string";
		set => strtolower($value);
	}
	public mixed $setIsFinal {
		get => $this->setIsFinal;
		final set => strtolower($value);
	}
}
$classes = [
	IHookedDemo::class,
	HookedDemo::class,
	WithHooks::class,
	WithFinalHooks::class,
	WithMixedHooks::class,
];
foreach ( $classes as $clazz ) {
	echo "$clazz:\n";
	$ref = new ReflectionClass( $clazz );
	foreach ( $ref->getProperties() as $prop ) {
		echo $prop;
	}
	echo "\n";
}
"#, &[], false);
    assert_bytes(&out, b"IHookedDemo:\nProperty [ abstract public virtual mixed $getOnly { get; } ]\nProperty [ abstract public virtual mixed $setOnly { set; } ]\nProperty [ abstract public virtual mixed $both { get; set; } ]\n\nHookedDemo:\nProperty [ abstract public virtual mixed $getOnly { get; } ]\nProperty [ abstract public virtual mixed $setOnly { set; } ]\nProperty [ abstract public virtual mixed $both { get; set; } ]\n\nWithHooks:\nProperty [ public virtual mixed $getOnly { get; } ]\nProperty [ public mixed $setOnly { set; } ]\nProperty [ public mixed $both { get; set; } ]\n\nWithFinalHooks:\nProperty [ public virtual mixed $getOnly { final get; } ]\nProperty [ public mixed $setOnly { final set; } ]\nProperty [ public mixed $both { final get; final set; } ]\n\nWithMixedHooks:\nProperty [ public mixed $getIsFinal { final get; set; } ]\nProperty [ public mixed $setIsFinal { get; final set; } ]\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionProperty_typed_static.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionproperty_typed_static() {
    let out = run_case(r#"<?php

class Test {
    public static int $x = 42;
    public static int $y;
    public static $z;
}

$rp = new ReflectionProperty('Test', 'x');
var_dump($rp->getValue());

$rp = new ReflectionProperty('Test', 'y');
try {
    var_dump($rp->getValue());
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}

$rp->setValue(null, "24");
var_dump($rp->getValue());

try {
    $rp->setValue(null, "foo");
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
var_dump($rp->getValue());

Test::$z =& Test::$y;

$rp = new ReflectionProperty('Test', 'z');
try {
    $rp->setValue(null, "foo");
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
var_dump($rp->getValue());


"#, &[], false);
    assert_bytes(&out, b"int(42)\nTyped static property Test::$y must not be accessed before initialization\nint(24)\nCannot assign string to property Test::$y of type int\nint(24)\nCannot assign string to reference held by property Test::$y of type int\nint(24)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionReference.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionreference() {
    let out = run_case(r#"<?php

$ary = [0, 1, 2, 3];
$ref1 =& $ary[1];
unset($ref1);
$ref2 =& $ary[2];
$ref3 =& $ary[3];

echo "fromArrayElement():\n";
$r0 = ReflectionReference::fromArrayElement($ary, 0);
var_dump($r0 === null);
$r1 = ReflectionReference::fromArrayElement($ary, 1);
var_dump($r1 === null);
$r2 = ReflectionReference::fromArrayElement($ary, 2);
var_dump($r2 instanceof ReflectionReference);
$r3 = ReflectionReference::fromArrayElement($ary, 3);
var_dump($r2 instanceof ReflectionReference);

echo "getId() #1:\n";
var_dump($r2->getId() === $r2->getId());
var_dump($r3->getId() === $r3->getId());
var_dump($r2->getId() !== $r3->getId());

echo "getId() #2:\n";
$ary2 = [&$ary[2], &$ref3];
$r2_2 = ReflectionReference::fromArrayElement($ary2, 0);
$r3_2 = ReflectionReference::fromArrayElement($ary2, 1);
var_dump($r2->getId() === $r2_2->getId());
var_dump($r3->getId() === $r3_2->getId());

echo "getId() #3:\n";
$r2_id = $r2->getId();
$r3_id = $r3->getId();
unset($r0, $r1, $r2, $r3, $r2_2, $r3_2);
$r2 = ReflectionReference::fromArrayElement($ary, 2);
$r3 = ReflectionReference::fromArrayElement($ary, 3);
var_dump($r2_id === $r2->getId());
var_dump($r3_id === $r3->getId());

"#, &[], false);
    assert_bytes(&out, b"fromArrayElement():\nbool(true)\nbool(true)\nbool(true)\nbool(true)\ngetId() #1:\nbool(true)\nbool(true)\nbool(true)\ngetId() #2:\nbool(true)\nbool(true)\ngetId() #3:\nbool(true)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionReference_bug78263.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionreference_bug78263() {
    let out = run_case(r#"<?php

// The case of a directly self-referential array is special and will
// be treated as a proper reference despite rc=1 during array copying.
$a = [&$a];
$b = [$a];
unset($a);

var_dump(ReflectionReference::fromArrayElement($b[0], 0));

"#, &[], false);
    assert_bytes(&out, b"object(ReflectionReference)#1 (0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionReference_errors.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionreference_errors() {
    let out = run_case(r#"<?php

try {
    new ReflectionReference();
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}

try {
    ReflectionReference::fromArrayElement(new stdClass, "test");
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

try {
    ReflectionReference::fromArrayElement([], []);
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

try {
    $ary = [0, 1, 2];
    ReflectionReference::fromArrayElement($ary, 3);
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}

try {
    $ary = [&$ary];
    $ref = ReflectionReference::fromArrayElement($ary, 0);
    var_dump(serialize($ref));
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}

try {
    var_dump(unserialize('O:19:"ReflectionReference":0:{}'));
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"Call to private ReflectionReference::__construct() from global scope\nReflectionReference::fromArrayElement(): Argument #1 ($array) must be of type array, stdClass given\nReflectionReference::fromArrayElement(): Argument #2 ($key) must be of type string|int, array given\nArray key not found\nSerialization of 'ReflectionReference' is not allowed\nUnserialization of 'ReflectionReference' is not allowed\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionZendExtension.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionzendextension() {
    let out = run_case(r#"<?php
$reflection = new ReflectionZendExtension('Zend OPcache');
var_dump($reflection->getAuthor());
var_dump($reflection->getCopyright());
var_dump($reflection->getName());
var_dump($reflection->getURL());
var_dump($reflection->getVersion() === PHP_VERSION);
"#, &[], false);
    assert_bytes(&out, b"string(17) \"Zend Technologies\"\nstring(13) \"Copyright (c)\"\nstring(12) \"Zend OPcache\"\nstring(20) \"http://www.zend.com/\"\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/ReflectionZendExtension_error.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionzendextension_error() {
    let out = run_case(r#"<?php
try {
    new ReflectionZendExtension('zend_opcache');
} catch (ReflectionException $e) {
    echo $e->getMessage();
}

"#, &[], false);
    assert_bytes(&out, b"Zend Extension \"zend_opcache\" does not exist\n");
}

/// Replays php-src `ext/reflection/tests/Reflection_getModifierNames_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflection_getmodifiernames_001() {
    let out = run_case(r#"<?php

function printModifiers($modifiers) {
	echo implode(',', Reflection::getModifierNames($modifiers)), PHP_EOL;
}

printModifiers(ReflectionProperty::IS_PRIVATE);
printModifiers(ReflectionProperty::IS_PROTECTED | ReflectionProperty::IS_STATIC);
printModifiers(ReflectionProperty::IS_PUBLIC | ReflectionProperty::IS_READONLY);
printModifiers(ReflectionClass::IS_EXPLICIT_ABSTRACT);
printModifiers(ReflectionMethod::IS_ABSTRACT | ReflectionMethod::IS_FINAL);
printModifiers(ReflectionProperty::IS_PUBLIC | ReflectionProperty::IS_STATIC | ReflectionProperty::IS_READONLY);
printModifiers(ReflectionClass::IS_READONLY);
printModifiers(ReflectionProperty::IS_VIRTUAL);
printModifiers(ReflectionProperty::IS_PROTECTED_SET);
printModifiers(ReflectionProperty::IS_PRIVATE_SET);
"#, &[], false);
    assert_bytes(&out, b"private\nprotected,static\npublic,readonly\nabstract\nabstract,final\npublic,static,readonly\nreadonly\nvirtual\nprotected(set)\nprivate(set)\n");
}

/// Replays php-src `ext/reflection/tests/abstract_property_indicated.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_abstract_property_indicated() {
    let out = run_case(r#"<?php

abstract class Demo {
    abstract public $a { get; }
    public $b;
}

$class = new ReflectionClass(Demo::class);
echo $class;

$propA = new ReflectionProperty(Demo::class, 'a');
echo $propA;

$propB = new ReflectionProperty(Demo::class, 'b');
echo $propB;
"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> <iterateable> abstract class Demo ] {\n  @@ %s %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [2] {\n    Property [ abstract public virtual $a { get; } ]\n    Property [ public $b = NULL ]\n  }\n\n  - Methods [0] {\n  }\n}\nProperty [ abstract public virtual $a { get; } ]\nProperty [ public $b = NULL ]\n");
}

/// Replays php-src `ext/reflection/tests/asymmetric_visibility_flags.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_asymmetric_visibility_flags() {
    let out = run_case(r#"<?php

class Foo {
    public private(set) int $bar;
    public protected(set) int $baz;
}

function test($property) {
  $reflectionProperty = new ReflectionProperty(Foo::class, $property);
  var_dump($reflectionProperty->isPrivateSet());
  var_dump($reflectionProperty->isProtectedSet());
  var_dump(($reflectionProperty->getModifiers() & ReflectionProperty::IS_PRIVATE_SET) !== 0);
  var_dump(($reflectionProperty->getModifiers() & ReflectionProperty::IS_PROTECTED_SET) !== 0);
  echo $reflectionProperty;
}

test('bar');
test('baz');

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\nbool(true)\nbool(false)\nProperty [ final public private(set) int $bar ]\nbool(false)\nbool(true)\nbool(false)\nbool(true)\nProperty [ public protected(set) int $baz ]\n");
}

/// Replays php-src `ext/reflection/tests/asymmetric_visibility_write.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_asymmetric_visibility_write() {
    let out = run_case(r#"<?php

class Foo {
    public private(set) int $bar = 0;
    public protected(set) int $baz = 0;
}

function test($property) {
    static $i = 0;
    $foo = new Foo();
    $reflectionProperty = new ReflectionProperty(Foo::class, $property);
    $reflectionProperty->setValue($foo, $i++);
    var_dump($reflectionProperty->getValue($foo));
}

test('bar');
test('baz');

"#, &[], false);
    assert_bytes(&out, b"int(0)\nint(1)\n");
}

/// Replays php-src `ext/reflection/tests/bug26640.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug26640() {
    let out = run_case(r#"<?php

spl_autoload_register(function ($c) {
    class autoload_class
    {
        public function __construct()
        {
            print "autoload success\n";
        }
    }
});

$a = new ReflectionClass('autoload_class');

if (is_object($a)) {
    echo "OK\n";
}

"#, &[], false);
    assert_bytes(&out, b"OK\n");
}

/// Replays php-src `ext/reflection/tests/bug26695.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug26695() {
    let out = run_case(r#"<?php

class Foo {
}

class Bar {
  function demo(foo $f) {
  }
}

$class = new ReflectionClass('bar');
$methods = $class->getMethods();
$params = $methods[0]->getParameters();

$class = $params[0]->getClass();

var_dump($class->getName());
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nstring(3) \"Foo\"\n");
}

/// Replays php-src `ext/reflection/tests/bug29268.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug29268() {
    let out = run_case(r#"<?php
spl_autoload_register(function ($classname) {
    echo "__autoload($classname)\n";
    eval("class $classname {}");
});

class B{
    public function doit(A $a){
    }
}

$ref = new reflectionMethod('B','doit');
$parameters = $ref->getParameters();
foreach($parameters as $parameter)
{
    $class = $parameter->getClass();
    echo $class->name."\n";
}
echo "ok\n";
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\n__autoload(A)\nA\nok\n");
}

/// Replays php-src `ext/reflection/tests/bug29523.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug29523() {
    let out = run_case(r#"<?php

class TestClass
{
}

function optionalTest(TestClass $a, TestClass $b, $c = 3)
{
}

$function = new ReflectionFunction('optionalTest');
$numberOfNotOptionalParameters = 0;
$numberOfOptionalParameters = 0;
foreach($function->getParameters() as $parameter)
{
    var_dump($parameter->isOptional());
    if ($parameter->isOptional())
    {
        ++$numberOfOptionalParameters;
    }
    else
    {
        ++$numberOfNotOptionalParameters;
    }
}
var_dump($function->getNumberOfRequiredParameters());
var_dump($numberOfNotOptionalParameters);

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\nbool(true)\nint(2)\nint(2)\n");
}

/// Replays php-src `ext/reflection/tests/bug29828.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug29828() {
    let out = run_case(r#"<?php

interface Bla
{
    function bla();
}

class BlaMore implements Bla
{
    function bla()
    {
        echo "Hello\n";
    }
}

$r = new ReflectionClass('BlaMore');

var_dump(count($r->getMethods()));
var_dump($r->getMethod('bla')->isConstructor());
var_dump($r->getMethod('bla')->isAbstract());

$o=new BlaMore;
$o->bla();

"#, &[], false);
    assert_bytes(&out, b"int(1)\nbool(false)\nbool(false)\nHello\n");
}

/// Replays php-src `ext/reflection/tests/bug29986.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug29986() {
    let out = run_case(r#"<?php
class just_constants
{
    const BOOLEAN_CONSTANT = true;
    const NULL_CONSTANT = null;
    const STRING_CONSTANT = 'This is a string';
    const INTEGER_CONSTANT = 1000;
    const FLOAT_CONSTANT = 3.14159265;
}

echo new ReflectionClass('just_constants');
"#, &[(r#"precision"#, r#"14"#)], false);
    assert_format_bytes(&out, b"Class [ <user> class just_constants ] {\n  @@ %s %d-%d\n\n  - Constants [5] {\n    Constant [ public bool BOOLEAN_CONSTANT ] { 1 }\n    Constant [ public null NULL_CONSTANT ] {  }\n    Constant [ public string STRING_CONSTANT ] { This is a string }\n    Constant [ public int INTEGER_CONSTANT ] { 1000 }\n    Constant [ public float FLOAT_CONSTANT ] { 3.14159265 }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug30146.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug30146() {
    let out = run_case(r#"<?php
class test {
  static public $a = 1;
}

$r = new ReflectionProperty('test', 'a');
var_dump($r->getValue(null));

$r->setValue(NULL, 2);
var_dump($r->getValue());

$r->setValue(3);
var_dump($r->getValue());
"#, &[], false);
    assert_format_bytes(&out, b"int(1)\nint(2)\n\nDeprecated: Calling ReflectionProperty::setValue() with a single argument is deprecated in %s on line %d\nint(3)\n");
}

/// Replays php-src `ext/reflection/tests/bug30209.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug30209() {
    let out = run_case(r#"<?php

class Foo
{
    private $name = 'testBAR';

    public function testBAR()
    {
        try
        {
            $class  = new ReflectionClass($this);
            var_dump($this->name);
            $method = $class->getMethod($this->name);
            var_dump($this->name);
        }

        catch (Exception $e) {}
    }
}

$foo = new Foo;
$foo->testBAR();
"#, &[], false);
    assert_bytes(&out, b"string(7) \"testBAR\"\nstring(7) \"testBAR\"\n");
}

/// Replays php-src `ext/reflection/tests/bug30856.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug30856() {
    let out = run_case(r#"<?php
class bogus {
        const C = 'test';
        static $a = bogus::C;
}

$class = new ReflectionClass('bogus');

var_dump($class->getStaticProperties());
"#, &[], false);
    assert_bytes(&out, b"array(1) {\n  [\"a\"]=>\n  string(4) \"test\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug30961.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug30961() {
    let out = run_case(r#"<?php
    class a
    {
    }

    class b extends a
    {
    }

    $ref1 = new ReflectionClass('a');
    $ref2 = new ReflectionClass('b');
    echo $ref1->getStartLine() . "\n";
    echo $ref2->getStartLine() . "\n";
"#, &[], false);
    assert_bytes(&out, b"2\n6\n");
}

/// Replays php-src `ext/reflection/tests/bug31651.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug31651() {
    let out = run_case(r#"<?php

class Test
{
    public $a = array('a' => 1);
}

$ref = new ReflectionClass('Test');

print_r($ref->getDefaultProperties());

"#, &[], false);
    assert_bytes(&out, b"Array\n(\n    [a] => Array\n        (\n            [a] => 1\n        )\n\n)\n");
}

/// Replays php-src `ext/reflection/tests/bug32981.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug32981() {
    let out = run_case(r#"<?php

class TestClass
{
    static function test()
    {
        static $enabled = true;
    }
}

$class = new ReflectionClass('TestClass');
foreach ($class->getMethods() as $method)
{
    var_dump($method->getName());
    $arr_static_vars[] = $method->getStaticVariables();
}

var_dump($arr_static_vars);

"#, &[], false);
    assert_bytes(&out, b"string(4) \"test\"\narray(1) {\n  [0]=>\n  array(1) {\n    [\"enabled\"]=>\n    bool(true)\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug33312.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug33312() {
    let out = run_case(r#"<?php
class Foo {
    public function bar(Foo $foo, $bar = 'bar') {
    }
}

$class = new ReflectionClass('Foo');
$method = $class->getMethod('bar');

foreach ($method->getParameters() as $parameter) {
    if ($parameter->isDefaultValueAvailable()) {
        print $parameter->getDefaultValue()."\n";
    }
}
"#, &[], false);
    assert_bytes(&out, b"bar\n");
}

/// Replays php-src `ext/reflection/tests/bug33389.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug33389() {
    let out = run_case(r#"<?php
define ('foobar', 1);
class Test {
    function foo1($arg=foobar) {
    }
    function foo2($arg=null) {
    }
    function foo3($arg=false) {
    }
    function foo4($arg='foo') {
    }
    function foo5($arg=1) {
    }
    function bar($arg) {
    }
    function foo() {
    }
}
echo new ReflectionClass('Test');
"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class Test ] {\n  @@ %sbug33389.php 3-18\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [7] {\n    Method [ <user> public method foo1 ] {\n      @@ %sbug33389.php 4 - 5\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $arg = foobar ]\n      }\n    }\n\n    Method [ <user> public method foo2 ] {\n      @@ %sbug33389.php 6 - 7\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $arg = NULL ]\n      }\n    }\n\n    Method [ <user> public method foo3 ] {\n      @@ %sbug33389.php 8 - 9\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $arg = false ]\n      }\n    }\n\n    Method [ <user> public method foo4 ] {\n      @@ %sbug33389.php 10 - 11\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $arg = 'foo' ]\n      }\n    }\n\n    Method [ <user> public method foo5 ] {\n      @@ %sbug33389.php 12 - 13\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $arg = 1 ]\n      }\n    }\n\n    Method [ <user> public method bar ] {\n      @@ %sbug33389.php 14 - 15\n\n      - Parameters [1] {\n        Parameter #0 [ <required> $arg ]\n      }\n    }\n\n    Method [ <user> public method foo ] {\n      @@ %sbug33389.php 16 - 17\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug36308.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug36308() {
    let out = run_case(r#"<?php
class Base {
    /** Base comment block */
    public $foo = 'bar';
}

class Extended extends Base {
    /** Extended commentary */
    public $foo = 'zim';
}

$reflect = new ReflectionClass('Extended');
$props = $reflect->getProperties();
echo $props[0]->getDocComment();
"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_bytes(&out, b"/** Extended commentary */\n");
}

/// Replays php-src `ext/reflection/tests/bug36337.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug36337() {
    let out = run_case(r#"<?php

abstract class enum_ {
    protected $_values;

    public function __construct() {
        $property = new ReflectionProperty(get_class($this),'_values');
        var_dump($property->isProtected());
    }

}

final class myEnum extends enum_ {
    public $_values = array(
           0 => 'No value',
       );
}

$x = new myEnum();

echo "Done\n";
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug36434.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug36434() {
    let out = run_case(r#"<?php
class ancestor
{
    public $ancestor = 0;
    function __construct()
    {
        return $this->ancestor;
    }
}
class foo extends ancestor
{
    public $bar = "1";
    function __construct()
    {
        return $this->bar;
    }
}

$r = new ReflectionClass('foo');
foreach ($r->GetProperties() as $p)
{
    echo $p->getName(). " ". $p->getDeclaringClass()->getName()."\n";
}

"#, &[], false);
    assert_bytes(&out, b"bar foo\nancestor ancestor\n");
}

/// Replays php-src `ext/reflection/tests/bug37816.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug37816() {
    let out = run_case(r#"<?php

class TestClass
{
    protected $p = 2;
}

$o = new TestClass;

$r = new ReflectionProperty($o, 'p');

var_dump($r->getValue($o));

"#, &[], false);
    assert_bytes(&out, b"int(2)\n");
}

/// Replays php-src `ext/reflection/tests/bug37964.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug37964() {
    let out = run_case(r#"<?php

abstract class foobar {
    private function test2() {
    }
}
class foo extends foobar {
    private $foo = 1;
    private function test() {
    }
    protected function test3() {
    }
}
class bar extends foo {
    private function foobar() {
    }
}

echo new ReflectionClass(new bar);

"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class bar extends foo ] {\n  @@ %s %s\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [2] {\n    Method [ <user> private method foobar ] {\n      @@ %s %d - %d\n    }\n\n    Method [ <user, inherits foo> protected method test3 ] {\n      @@ %s %d - %d\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug38132.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug38132() {
    let out = run_case(r#"<?php
class foo {
    static protected $bar = 'baz';
    static public $a = 'a';
}

$class = new ReflectionClass('foo');
$properties = $class->getStaticProperties();
var_dump($properties, array_keys($properties));
var_dump(isset($properties['*bar']));
var_dump(isset($properties["\0*\0bar"]));
var_dump(isset($properties["bar"]));
"#, &[], false);
    assert_bytes(&out, b"array(2) {\n  [\"bar\"]=>\n  string(3) \"baz\"\n  [\"a\"]=>\n  string(1) \"a\"\n}\narray(2) {\n  [0]=>\n  string(3) \"bar\"\n  [1]=>\n  string(1) \"a\"\n}\nbool(false)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/bug38194.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug38194() {
    let out = run_case(r#"<?php
class ObjectOne { }

$objectClass = new ReflectionClass('ObjectOne');
var_dump($objectClass->isSubclassOf($objectClass));
"#, &[], false);
    assert_bytes(&out, b"bool(false)\n");
}

/// Replays php-src `ext/reflection/tests/bug38217.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug38217() {
    let out = run_case(r#"<?php

class ObjectOne {
    public function __construct() {
    }
}

$class= new ReflectionClass('ObjectOne');
var_dump($class->newInstanceArgs());

class ObjectTwo {
    public function __construct($var) {
        var_dump($var);
    }
}

$class= new ReflectionClass('ObjectTwo');
try {
    var_dump($class->newInstanceArgs());
} catch (Throwable $e) {
    echo "Exception: " . $e->getMessage() . "\n";
}
var_dump($class->newInstanceArgs(array('test')));


echo "Done\n";
"#, &[], false);
    assert_format_bytes(&out, b"object(ObjectOne)#%d (0) {\n}\nException: Too few arguments to function ObjectTwo::__construct(), 0 passed and exactly 1 expected\nstring(4) \"test\"\nobject(ObjectTwo)#%d (0) {\n}\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug38465.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug38465() {
    let out = run_case(r#"<?php
class Baz {
    const B = 3;
}

class Foo {
    const X = 1;
    public function x($a = self::X, $b = Baz::B, $c = 99) {}
}

class Bar extends Foo {
    const Y = 2;
    public function y($a = self::Y, $b = Baz::B, $c = 99) {}
}


echo "From global scope:\n";

$clazz = new ReflectionClass('Bar');
foreach ($clazz->getMethods() as $method) {
    foreach ($method->getParameters() as $param) {
        if ($param->isDefaultValueAvailable()) {
            echo $method->getDeclaringClass()->getName(), '::', $method->getName(), '($', $param->getName(), ' = ', $param->getDefaultValue(), ")\n";
        }
    }
}

echo "\nFrom class context:\n";

class Test {
    function __construct() {
        $clazz = new ReflectionClass('Bar');
        foreach ($clazz->getMethods() as $method) {
            foreach ($method->getParameters() as $param) {
                if ($param->isDefaultValueAvailable()) {
                    echo $method->getDeclaringClass()->getName(), '::', $method->getName(), '($', $param->getName(), ' = ', $param->getDefaultValue(), ")\n";
                }
            }
        }
    }
}

new Test();

"#, &[], false);
    assert_bytes(&out, b"From global scope:\nBar::y($a = 2)\nBar::y($b = 3)\nBar::y($c = 99)\nFoo::x($a = 1)\nFoo::x($b = 3)\nFoo::x($c = 99)\n\nFrom class context:\nBar::y($a = 2)\nBar::y($b = 3)\nBar::y($c = 99)\nFoo::x($a = 1)\nFoo::x($b = 3)\nFoo::x($c = 99)\n");
}

/// Replays php-src `ext/reflection/tests/bug38653.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug38653() {
    let out = run_case(r#"<?php

class foo {
        const cons = 10;
        const cons1 = "";
        const cons2 = "test";
}

class bar extends foo {
}

$foo = new ReflectionClass("foo");
var_dump($foo->getConstant("cons"));
var_dump($foo->getConstant("cons1"));
var_dump($foo->getConstant("cons2"));
var_dump($foo->getConstant("no such const"));

echo "Done\n";
"#, &[], false);
    assert_format_bytes(&out, b"int(10)\nstring(0) \"\"\nstring(4) \"test\"\n\nDeprecated: ReflectionClass::getConstant() for a non-existent constant is deprecated, use ReflectionClass::hasConstant() to check if the constant exists in %s on line %d\nbool(false)\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug39001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug39001() {
    let out = run_case(r#"<?php

class Meta {
}

class CParent extends Meta {
    public $publicVar;
    protected $protectedVar;
}

class Child extends CParent {
}

$r = new ReflectionClass('Child');

var_dump($r->getProperty('publicVar')->getDeclaringClass()->getName());
var_dump($r->getProperty('protectedVar')->getDeclaringClass()->getName());

echo "Done\n";
"#, &[], false);
    assert_bytes(&out, b"string(7) \"CParent\"\nstring(7) \"CParent\"\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug39067.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug39067() {
    let out = run_case(r#"<?php

class A {
    private $x;
}

class B extends A {
    private $x;
}

class C extends B {
    private $x;
}

$rc = new ReflectionClass('C');
var_dump($rc->getProperty('x')->getDeclaringClass()->getName());

$rc = new ReflectionClass('B');
var_dump($rc->getProperty('x')->getDeclaringClass()->getName());

$rc = new ReflectionClass('A');
var_dump($rc->getProperty('x')->getDeclaringClass()->getName());

class Test {
    private $x;
}

class Test2 extends Test {
    public $x;
}

$rc = new ReflectionClass('Test2');
var_dump($rc->getProperty('x')->getDeclaringClass()->getName());

echo "Done\n";
"#, &[], false);
    assert_bytes(&out, b"string(1) \"C\"\nstring(1) \"B\"\nstring(1) \"A\"\nstring(5) \"Test2\"\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug39884.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug39884() {
    let out = run_case(r#"<?php
class stubParamTest
{
    function paramTest(self $param)
    {
        // nothing to do
    }
}
$test1 = new stubParamTest();
$test2 = new stubParamTest();
$test1->paramTest($test2);
$refParam = new ReflectionParameter(array('stubParamTest', 'paramTest'), 'param');
var_dump($refParam->getClass());
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nobject(ReflectionClass)#4 (1) {\n  [\"name\"]=>\n  string(13) \"stubParamTest\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug40431.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug40431() {
    let out = run_case(r#"<?php

echo "=== 1st test ===\n";
$Obj = new stdClass;
$Obj->value = 'value';
$RefObj = new ReflectionObject($Obj);

$props = $RefObj->getProperties();

var_dump($props);
var_dump($props[0]->isStatic());
var_dump($props[0]->isPrivate());
var_dump($props[0]->isPublic());
var_dump($props[0]->isProtected());

echo "=== 2nd test ===\n";

class test1 {
}

#[AllowDynamicProperties]
class test2 extends test1{
}

$Obj = new test2;
$Obj->value = 'value';
$RefObj = new ReflectionObject($Obj);

$props = $RefObj->getProperties();

var_dump($props);
var_dump($props[0]->isStatic());
var_dump($props[0]->isPrivate());
var_dump($props[0]->isPublic());
var_dump($props[0]->isProtected());

echo "=== 3rd test ===\n";

#[AllowDynamicProperties]
class test3 {
}

$Obj = new test3;
$Obj->value = 'value';
$RefObj = new ReflectionObject($Obj);

$props = $RefObj->getProperties();

var_dump($props);
var_dump($props[0]->isStatic());
var_dump($props[0]->isPrivate());
var_dump($props[0]->isPublic());
var_dump($props[0]->isProtected());

echo "=== 4th test ===\n";

class test5 {
    private $value = 1;
}

#[AllowDynamicProperties]
class test4 extends test5{
}

$Obj = new test4;
$Obj->value = 'value';
$RefObj = new ReflectionObject($Obj);

$props = $RefObj->getProperties();

var_dump($props);
var_dump($props[0]->isStatic());
var_dump($props[0]->isPrivate());
var_dump($props[0]->isPublic());
var_dump($props[0]->isProtected());

echo "Done\n";
"#, &[], false);
    assert_format_bytes(&out, b"=== 1st test ===\narray(1) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"value\"\n    [\"class\"]=>\n    string(8) \"stdClass\"\n  }\n}\nbool(false)\nbool(false)\nbool(true)\nbool(false)\n=== 2nd test ===\narray(1) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"value\"\n    [\"class\"]=>\n    string(5) \"test2\"\n  }\n}\nbool(false)\nbool(false)\nbool(true)\nbool(false)\n=== 3rd test ===\narray(1) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"value\"\n    [\"class\"]=>\n    string(5) \"test3\"\n  }\n}\nbool(false)\nbool(false)\nbool(true)\nbool(false)\n=== 4th test ===\narray(1) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(5) \"value\"\n    [\"class\"]=>\n    string(5) \"test4\"\n  }\n}\nbool(false)\nbool(false)\nbool(true)\nbool(false)\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug40794.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug40794() {
    let out = run_case(r#"<?php

$obj = new stdClass();
$obj->prop1 = '1';
$obj->prop2 = '2';
$obj->prop3 = '3';

$reflect = new ReflectionObject($obj);

$array = array();
foreach($reflect->getProperties() as $prop)
{
    $array[$prop->getName()] = $prop->getValue($obj);
}

var_dump($array);

echo "Done\n";
"#, &[], false);
    assert_bytes(&out, b"array(3) {\n  [\"prop1\"]=>\n  string(1) \"1\"\n  [\"prop2\"]=>\n  string(1) \"2\"\n  [\"prop3\"]=>\n  string(1) \"3\"\n}\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug41061.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug41061() {
    let out = run_case(r#"<?php

function foo() {
}

class bar {
    private function foo() {
    }
}

echo new ReflectionFunction('foo'), "\n";
echo new ReflectionMethod('bar', 'foo'), "\n";
"#, &[], false);
    assert_format_bytes(&out, b"Function [ <user> function foo ] {\n  @@ %sbug41061.php 3 - 4\n}\n\nMethod [ <user> private method foo ] {\n  @@ %sbug41061.php 7 - 8\n}\n\n");
}

/// Replays php-src `ext/reflection/tests/bug41884.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug41884() {
    let out = run_case(r#"<?php

class Foo
{
    protected static $fooStatic = 'foo';
    protected $foo = 'foo';
}

$class = new ReflectionClass('Foo');

var_dump($class->getDefaultProperties());

echo "Done\n";
"#, &[], false);
    assert_bytes(&out, b"array(2) {\n  [\"fooStatic\"]=>\n  string(3) \"foo\"\n  [\"foo\"]=>\n  string(3) \"foo\"\n}\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug42976.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug42976() {
    let out = run_case(r#"<?php

Class C {
    function __construct(&$x) {
        $x = "x.changed";
    }
}

$x = "x.original";
new C($x); // OK
var_dump($x);

$rc = new ReflectionClass('C');
$x = "x.original";
$rc->newInstance($x); // causes crash
var_dump($x);
$x = "x.original";
$rc->newInstanceArgs(array($x)); // causes crash
var_dump($x);

echo "Done\n";
"#, &[], false);
    assert_format_bytes(&out, b"string(9) \"x.changed\"\n\nWarning: C::__construct(): Argument #1 ($x) must be passed by reference, value given in %s on line %d\nstring(10) \"x.original\"\n\nWarning: C::__construct(): Argument #1 ($x) must be passed by reference, value given in %s on line %d\nstring(10) \"x.original\"\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug43926.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug43926() {
    let out = run_case(r#"<?php

class E {
}
class D extends E {
}

class A extends D {
}

class C extends A {
}

$ra = new ReflectionClass('A');
$rc = new ReflectionClass('C');
$rd = new ReflectionClass('D');
$re = new ReflectionClass('E');

$ca = $ra->newInstance();
$cc = $rc->newInstance();
$cd = $rd->newInstance();
$ce = $re->newInstance();

print("Is? A ". ($ra->isInstance($ca) ? 'true' : 'false') .", instanceof: ". (($ca instanceof A) ? 'true' : 'false') ."\n");
print("Is? C ". ($rc->isInstance($ca) ? 'true' : 'false') .", instanceof: ". (($ca instanceof C) ? 'true' : 'false') ."\n");
print("Is? D ". ($rd->isInstance($ca) ? 'true' : 'false') .", instanceof: ". (($ca instanceof D) ? 'true' : 'false') ."\n");
print("Is? E ". ($re->isInstance($ca) ? 'true' : 'false') .", instanceof: ". (($ca instanceof E) ? 'true' : 'false') ."\n");
print "-\n";
print("Is? A ". ($ra->isInstance($cc) ? 'true' : 'false') .", instanceof: ". (($cc instanceof A) ? 'true' : 'false') ."\n");
print("Is? C ". ($rc->isInstance($cc) ? 'true' : 'false') .", instanceof: ". (($cc instanceof C) ? 'true' : 'false') ."\n");
print("Is? D ". ($rd->isInstance($cc) ? 'true' : 'false') .", instanceof: ". (($cc instanceof D) ? 'true' : 'false') ."\n");
print("Is? E ". ($re->isInstance($cc) ? 'true' : 'false') .", instanceof: ". (($cc instanceof E) ? 'true' : 'false') ."\n");
print "-\n";
print("Is? A ". ($ra->isInstance($cd) ? 'true' : 'false') .", instanceof: ". (($cd instanceof A) ? 'true' : 'false') ."\n");
print("Is? C ". ($rc->isInstance($cd) ? 'true' : 'false') .", instanceof: ". (($cd instanceof C) ? 'true' : 'false') ."\n");
print("Is? D ". ($rd->isInstance($cd) ? 'true' : 'false') .", instanceof: ". (($cd instanceof D) ? 'true' : 'false') ."\n");
print("Is? E ". ($re->isInstance($cd) ? 'true' : 'false') .", instanceof: ". (($cd instanceof E) ? 'true' : 'false') ."\n");
print "-\n";
print("Is? A ". ($ra->isInstance($ce) ? 'true' : 'false') .", instanceof: ". (($ce instanceof A) ? 'true' : 'false') ."\n");
print("Is? C ". ($rc->isInstance($ce) ? 'true' : 'false') .", instanceof: ". (($ce instanceof C) ? 'true' : 'false') ."\n");
print("Is? D ". ($rd->isInstance($ce) ? 'true' : 'false') .", instanceof: ". (($ce instanceof D) ? 'true' : 'false') ."\n");
print("Is? E ". ($re->isInstance($ce) ? 'true' : 'false') .", instanceof: ". (($ce instanceof E) ? 'true' : 'false') ."\n");

"#, &[], false);
    assert_bytes(&out, b"Is? A true, instanceof: true\nIs? C false, instanceof: false\nIs? D true, instanceof: true\nIs? E true, instanceof: true\n-\nIs? A true, instanceof: true\nIs? C true, instanceof: true\nIs? D true, instanceof: true\nIs? E true, instanceof: true\n-\nIs? A false, instanceof: false\nIs? C false, instanceof: false\nIs? D true, instanceof: true\nIs? E true, instanceof: true\n-\nIs? A false, instanceof: false\nIs? C false, instanceof: false\nIs? D false, instanceof: false\nIs? E true, instanceof: true\n");
}

/// Replays php-src `ext/reflection/tests/bug45139.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug45139() {
    let out = run_case(r#"<?php

class A {
    private $foo;
}

class B extends A {
    protected $bar;
    private $baz;
    private $quux;
}

class C extends B {
    public $foo;
    private $baz;
    protected $quux;
}

$rc = new ReflectionClass('C');
$rp = $rc->getProperty('foo');
var_dump($rp->getDeclaringClass()->getName()); // c

$rc = new ReflectionClass('A');
$rp = $rc->getProperty('foo');
var_dump($rp->getDeclaringClass()->getName()); // A

$rc = new ReflectionClass('B');
$rp = $rc->getProperty('bar');
var_dump($rp->getDeclaringClass()->getName()); // B

$rc = new ReflectionClass('C');
$rp = $rc->getProperty('bar');
var_dump($rp->getDeclaringClass()->getName()); // B

$rc = new ReflectionClass('C');
$rp = $rc->getProperty('baz');
var_dump($rp->getDeclaringClass()->getName()); // C

$rc = new ReflectionClass('B');
$rp = $rc->getProperty('baz');
var_dump($rp->getDeclaringClass()->getName()); // B

$rc = new ReflectionClass('C');
$rp = $rc->getProperty('quux');
var_dump($rp->getDeclaringClass()->getName()); // C;"#, &[], false);
    assert_bytes(&out, b"string(1) \"C\"\nstring(1) \"A\"\nstring(1) \"B\"\nstring(1) \"B\"\nstring(1) \"C\"\nstring(1) \"B\"\nstring(1) \"C\"\n");
}

/// Replays php-src `ext/reflection/tests/bug45571.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug45571() {
    let out = run_case(r#"<?php

Class A {
    static private $a 	= 0;
    static protected $b = 1;
    static public $c 	= 2;

    private function f() {}
    private static function sf() {}
}

Class C extends A { }

echo new ReflectionClass("C");

"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class C extends A ] {\n  @@ %s 12-12\n\n  - Constants [0] {\n  }\n\n  - Static properties [2] {\n    Property [ protected static $b = 1 ]\n    Property [ public static $c = 2 ]\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug45765.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug45765() {
    let out = run_case(r#"<?php

class foo2 {
    const BAR = 'foobar';
}

class foo extends foo2 {
    const BAR = "foo's bar";

    function test($a = self::BAR) {
    }

    function test2($a = parent::BAR) {
    }

    function test3($a = foo::BAR) {
    }

    function test4($a = foo2::BAR) {
    }
}

echo new ReflectionObject(new foo);

"#, &[], false);
    assert_format_bytes(&out, b"Object of class [ <user> class foo extends foo2 ] {\n  @@ %s 7-21\n\n  - Constants [1] {\n    Constant [ public string BAR ] { foo's bar }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Dynamic properties [0] {\n  }\n\n  - Methods [4] {\n    Method [ <user> public method test ] {\n      @@ %s 10 - 11\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $a = self::BAR ]\n      }\n    }\n\n    Method [ <user> public method test2 ] {\n      @@ %s 13 - 14\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $a = parent::BAR ]\n      }\n    }\n\n    Method [ <user> public method test3 ] {\n      @@ %s 16 - 17\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $a = foo::BAR ]\n      }\n    }\n\n    Method [ <user> public method test4 ] {\n      @@ %s 19 - 20\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $a = foo2::BAR ]\n      }\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug46064.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug46064() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class x {
    public $zzz = 2;
}

$o = new x;
$o->z = 1000;
$o->zzz = 3;

var_dump($h = new reflectionproperty($o, 'z'));
var_dump($h->isDefault());
var_dump($h->isPublic());
var_dump($h->isStatic());
var_dump($h->getName());
var_dump(Reflection::getModifierNames($h->getModifiers()));
var_dump($h->getValue($o));

print "---------------------------\n";
try {
    var_dump(new reflectionproperty($o, 'zz'));
} catch (Exception $e) {
    var_dump($e->getMessage());
}

var_dump(new reflectionproperty($o, 'zzz'));

class test {
    protected $a = 1;
}

#[AllowDynamicProperties]
class bar extends test {
    public function __construct() {
        $this->foobar = 2;
        $this->a = 200;

        $p = new reflectionproperty($this, 'foobar');
        var_dump($p->getValue($this), $p->isDefault(), $p->isPublic());
    }
}

new bar;

"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"z\"\n  [\"class\"]=>\n  string(1) \"x\"\n}\nbool(false)\nbool(true)\nbool(false)\nstring(1) \"z\"\narray(1) {\n  [0]=>\n  string(6) \"public\"\n}\nint(1000)\n---------------------------\nstring(30) \"Property x::$zz does not exist\"\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(3) \"zzz\"\n  [\"class\"]=>\n  string(1) \"x\"\n}\nint(2)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/bug46064_2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug46064_2() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class foo {
}

$x = new foo;
$x->test = 2000;


$p = new ReflectionObject($x);
var_dump($p->getProperty('test'));


#[AllowDynamicProperties]
class bar {
    public function __construct() {
        $this->a = 1;
    }
}

class test extends bar {
    private $b = 2;

    public function __construct() {
        parent::__construct();

        $p = new reflectionobject($this);
        var_dump($h = $p->getProperty('a'));
        var_dump($h->isDefault(), $h->isProtected(), $h->isPrivate(), $h->isPublic(), $h->isStatic());
        var_dump($p->getProperties());
    }
}

new test;

"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(4) \"test\"\n  [\"class\"]=>\n  string(3) \"foo\"\n}\nobject(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(1) \"a\"\n  [\"class\"]=>\n  string(4) \"test\"\n}\nbool(false)\nbool(false)\nbool(false)\nbool(true)\nbool(false)\narray(2) {\n  [0]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"b\"\n    [\"class\"]=>\n    string(4) \"test\"\n  }\n  [1]=>\n  object(ReflectionProperty)#%d (2) {\n    [\"name\"]=>\n    string(1) \"a\"\n    [\"class\"]=>\n    string(4) \"test\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug46103.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug46103() {
    let out = run_case(r#"<?php

$obj = new stdClass;
$obj->r = new ReflectionObject($obj);
var_dump($obj);

"#, &[], false);
    assert_bytes(&out, b"object(stdClass)#1 (1) {\n  [\"r\"]=>\n  object(ReflectionObject)#2 (1) {\n    [\"name\"]=>\n    string(8) \"stdClass\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug47254.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug47254() {
    let out = run_case(r#"<?php
class A
{
    protected function a() {}

}

class B extends A
{
    public function b() {}
}

$B = new B();
$R = new ReflectionObject($B);
$m = $R->getMethods();
print_r($m);

"#, &[], false);
    assert_bytes(&out, b"Array\n(\n    [0] => ReflectionMethod Object\n        (\n            [name] => b\n            [class] => B\n        )\n\n    [1] => ReflectionMethod Object\n        (\n            [name] => a\n            [class] => A\n        )\n\n)\n");
}

/// Replays php-src `ext/reflection/tests/bug48336.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug48336() {
    let out = run_case(r#"<?php
class A {
}

class B extends A {
  static protected $prop;
}

class C extends B {
  static protected $prop;
}

class D extends C {
}

class E extends D {
}

class F extends E {
  static protected $prop;
}

$classes  = ['A', 'B', 'C', 'D', 'E', 'F'];
foreach ($classes as $class) {
  print($class.' => ');
  try {
    $rp = new ReflectionProperty($class, 'prop');
    print($rp->getDeclaringClass()->getName());
  } catch(Exception $e) {
    print('N/A');
  }
  print("\n");
}
"#, &[], false);
    assert_bytes(&out, b"A => N/A\nB => B\nC => C\nD => C\nE => C\nF => F\n");
}

/// Replays php-src `ext/reflection/tests/bug48757.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug48757() {
    let out = run_case(r#"<?php
function test() {
    echo "Hello World\n";
}

function another_test($parameter) {
    var_dump($parameter);
}

$func = new ReflectionFunction('test');
$func->invoke();

$func = new ReflectionFunction('another_test');
$func->invoke('testing');
"#, &[], false);
    assert_bytes(&out, b"Hello World\nstring(7) \"testing\"\n");
}

/// Replays php-src `ext/reflection/tests/bug49074.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug49074() {
    let out = run_case(r#"<?php
class Test {
    private static $data1 = 1;
    private static $data4 = 4;
}

class Test2 extends Test {
    private static $data2 = 2;
    public static $data3 = 3;
}

$r = new ReflectionClass('Test2');
$m = $r->getStaticProperties();

$m['data1'] = 100;
$m['data2'] = 200;
$m['data3'] = 300;
$m['data4'] = 400;

var_dump($r->getStaticProperties());
"#, &[], false);
    assert_bytes(&out, b"array(2) {\n  [\"data2\"]=>\n  int(2)\n  [\"data3\"]=>\n  int(3)\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug49092.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug49092() {
    let out = run_case(r#"<?php
namespace ns;
function func(){}
new \ReflectionFunction('ns\func');
new \ReflectionFunction('\ns\func');
echo "Ok\n";"#, &[], false);
    assert_bytes(&out, b"Ok\n");
}

/// Replays php-src `ext/reflection/tests/bug49719.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug49719() {
    let out = run_case(r#"<?php

class A {
    private $a;
}
class B extends A {
    private $b;
}

try {
    $b = new B;
    $ref = new ReflectionClass($b);

    var_dump(property_exists('b', 'a'));
    var_dump(property_exists($b, 'a'));
    var_dump($ref->hasProperty('a'));
    var_dump($ref->getProperty('a'));
} catch (Exception $e) {
    var_dump($e->getMessage());
}

class A2 {
    private $a = 1;
}

class B2 extends A2 {
    private $a = 2;
}

$b2 = new ReflectionClass('B2');
$prop = $b2->getProperty('a');
var_dump($prop->getValue(new b2));

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\nbool(false)\nstring(29) \"Property B::$a does not exist\"\nint(2)\n");
}

/// Replays php-src `ext/reflection/tests/bug51905.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug51905() {
    let out = run_case(r#"<?php

class Bar {
    const Y = 20;
}

class Foo extends Bar {
    const X = 12;
    public function x($x = 1, $y = array(self::X), $z = parent::Y) {}
}

$clazz = new ReflectionClass('Foo');
$method = $clazz->getMethod('x');
foreach ($method->getParameters() as $param) {
    if ( $param->isDefaultValueAvailable())
        echo '$', $param->getName(), ' : ', var_export($param->getDefaultValue(), 1), "\n";
}

"#, &[], false);
    assert_bytes(&out, b"$x : 1\n$y : array (\n  0 => 12,\n)\n$z : 20\n");
}

/// Replays php-src `ext/reflection/tests/bug51911.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug51911() {
    let out = run_case(r#"<?php

class Foo {
   const X = 1;
   public function x($x = array(1)) {}
}

$clazz = new ReflectionClass('Foo');
$method = $clazz->getMethod('x');
foreach ($method->getParameters() as $param) {
    if ( $param->isDefaultValueAvailable())
        echo '$', $param->getName(), ' : ', var_export($param->getDefaultValue(), 1), "\n";
}

"#, &[], false);
    assert_bytes(&out, b"$x : array (\n  0 => 1,\n)\n");
}

/// Replays php-src `ext/reflection/tests/bug52057.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug52057() {
    let out = run_case(r#"<?php

$closure = function($a) { echo $a; };

$reflection = new ReflectionClass('closure');
var_dump($reflection->hasMethod('__invoke')); // true

$reflection = new ReflectionClass($closure);
var_dump($reflection->hasMethod('__invoke')); // true

$reflection = new ReflectionObject($closure);
var_dump($reflection->hasMethod('__invoke')); // true

$reflection = new ReflectionClass('closure');
var_dump($h = $reflection->getMethod('__invoke')); // true
var_dump($h->class.'::'.$h->getName());

$reflection = new ReflectionClass($closure);
var_dump($h = $reflection->getMethod('__invoke')); // true
var_dump($h->class.'::'.$h->getName());

$reflection = new ReflectionObject($closure);
var_dump($h = $reflection->getMethod('__invoke')); // true
var_dump($h->class.'::'.$h->getName());

"#, &[], false);
    assert_format_bytes(&out, b"bool(true)\nbool(true)\nbool(true)\nobject(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(8) \"__invoke\"\n  [\"class\"]=>\n  string(7) \"Closure\"\n}\nstring(17) \"Closure::__invoke\"\nobject(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(8) \"__invoke\"\n  [\"class\"]=>\n  string(7) \"Closure\"\n}\nstring(17) \"Closure::__invoke\"\nobject(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(8) \"__invoke\"\n  [\"class\"]=>\n  string(7) \"Closure\"\n}\nstring(17) \"Closure::__invoke\"\n");
}

/// Replays php-src `ext/reflection/tests/bug52854.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug52854() {
    let out = run_case(r#"<?php
class Test {
}
$c = new ReflectionClass('Test');
var_dump(new Test);
var_dump(new Test());
var_dump($c->newInstance());
var_dump($c->newInstanceArgs(array()));

try {
    var_dump($c->newInstanceArgs(array(1)));
} catch(ReflectionException $e) {
    echo $e->getMessage()."\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"object(Test)#%d (0) {\n}\nobject(Test)#%d (0) {\n}\nobject(Test)#%d (0) {\n}\nobject(Test)#%d (0) {\n}\nClass Test does not have a constructor, so you cannot pass any constructor arguments\n");
}

/// Replays php-src `ext/reflection/tests/bug53366.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug53366() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class UserClass {
}

$myClass = new UserClass;
$myClass->id = 1000;

$reflect = new ReflectionObject($myClass);

var_dump($reflect->getProperty('id'));
var_dump($reflect->getProperty('id')->getValue($myClass));

"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionProperty)#%d (2) {\n  [\"name\"]=>\n  string(2) \"id\"\n  [\"class\"]=>\n  string(9) \"UserClass\"\n}\nint(1000)\n");
}

/// Replays php-src `ext/reflection/tests/bug53915.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug53915() {
    let out = run_case(r#"<?php
Class Foo
{
    const A = 1;
    const B = self::A;
}

$rc = new ReflectionClass('Foo');
print_r($rc->getConstants());

Class Foo2
{
        const A = 1;
        const B = self::A;
}

$rc = new ReflectionClass('Foo2');
print_r($rc->getConstant('B'));
"#, &[], false);
    assert_bytes(&out, b"Array\n(\n    [A] => 1\n    [B] => 1\n)\n1\n");
}

/// Replays php-src `ext/reflection/tests/bug60357.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug60357() {
    let out = run_case(r#"<?php
function foo(
    array $x = array('a', 'b'),
    array $y = ['x' => 'y'],
    array $z = [0 => 0, 2 => -2],
    array $a = [[], [1], [2, 3]],
) {}
echo new ReflectionFunction('foo'), "\n";
"#, &[], false);
    assert_format_bytes(&out, b"Function [ <user> function foo ] {\n  @@ %s\n\n  - Parameters [4] {\n    Parameter #0 [ <optional> array $x = ['a', 'b'] ]\n    Parameter #1 [ <optional> array $y = ['x' => 'y'] ]\n    Parameter #2 [ <optional> array $z = [0 => 0, 2 => -2] ]\n    Parameter #3 [ <optional> array $a = [[], [1], [2, 3]] ]\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug60367.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug60367() {
    let out = run_case(r#"<?php
abstract class A {

    const WHAT = 'A';

    public static function call() {
        echo static::WHAT;
    }

}

class B extends A {

    const WHAT = 'B';

}

$method = ReflectionMethod::createFromMethodName("b::call");
$method->invoke(null);
$method->invokeArgs(null, array());
$method = ReflectionMethod::createFromMethodName("A::call");
$method->invoke(null);
$method->invokeArgs(null, array());
"#, &[], false);
    assert_bytes(&out, b"BBAA\n");
}

/// Replays php-src `ext/reflection/tests/bug61388.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug61388() {
    let out = run_case(r#"<?php
$x = new ArrayObject();
$x[0] = 'test string 2';
$x['test'] = 'test string 3';
$reflObj = new ReflectionObject($x);
print_r($reflObj->getProperties(ReflectionProperty::IS_PUBLIC));

$x = (object)array("a", "oo" => "b");
$reflObj = new ReflectionObject($x);
print_r($reflObj->getProperties(ReflectionProperty::IS_PUBLIC));
"#, &[], false);
    assert_bytes(&out, b"Array\n(\n)\nArray\n(\n    [0] => ReflectionProperty Object\n        (\n            [name] => 0\n            [class] => stdClass\n        )\n\n    [1] => ReflectionProperty Object\n        (\n            [name] => oo\n            [class] => stdClass\n        )\n\n)\n");
}

/// Replays php-src `ext/reflection/tests/bug62384.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug62384() {
    let out = run_case(r#"<?php

$closure1   = function($val){ return $val; };
$closure2   = function($val){ return $val; };

$reflection_class   = new ReflectionClass($closure1);
$reflection_method  = $reflection_class->getMethod('__invoke');

$arguments1         = array('hello');
$arguments2         = array('world');

var_dump($reflection_method->invokeArgs($closure1, $arguments1));
var_dump($reflection_method->invokeArgs($closure2, $arguments2));

"#, &[], false);
    assert_bytes(&out, b"string(5) \"hello\"\nstring(5) \"world\"\n");
}

/// Replays php-src `ext/reflection/tests/bug62715.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug62715() {
    let out = run_case(r#"<?php

function test(?PDO $a = null, $b = 0, array $c) {}
$r = new ReflectionFunction('test');

foreach ($r->getParameters() as $p) {
    var_dump($p->isDefaultValueAvailable());
}

foreach ($r->getParameters() as $p) {
    if ($p->isDefaultValueAvailable()) {
        var_dump($p->getDefaultValue());
    }
}
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: test(): Optional parameter $a declared before required parameter $c is implicitly treated as a required parameter in %s on line %d\n\nDeprecated: test(): Optional parameter $b declared before required parameter $c is implicitly treated as a required parameter in %s on line %d\nbool(false)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/bug63399.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug63399() {
    let out = run_case(r#"<?php
trait Trait1 {
        public function run() {}
        public function say() {}
}

trait Trait2 {
        public function run() {}
        public function say() {}
}

class MyClass
{
    use Trait1, Trait2 {
        Trait1::run as execute;
        Trait1::say insteadof Trait2;
        Trait2::run insteadof Trait1;
        Trait2::say as talk;
    }
}

$ref = new ReflectionClass('MyClass');

print_r($ref->getTraitAliases());
print_r($ref->getTraits());

"#, &[], false);
    assert_bytes(&out, b"Array\n(\n    [execute] => Trait1::run\n    [talk] => Trait2::say\n)\nArray\n(\n    [Trait1] => ReflectionClass Object\n        (\n            [name] => Trait1\n        )\n\n    [Trait2] => ReflectionClass Object\n        (\n            [name] => Trait2\n        )\n\n)\n");
}

/// Replays php-src `ext/reflection/tests/bug63614.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug63614() {
    let out = run_case(r#"<?php
function dummy() {
   static $a = array();
}

class Test
{
    const A = 0;

    public function func()
    {
        static $a  = array(
            self::A   => 'a'
        );
    }
}

$reflect = new ReflectionFunction("dummy");
print_r($reflect->getStaticVariables());
$reflect = new ReflectionMethod('Test', 'func');
print_r($reflect->getStaticVariables());
"#, &[], false);
    assert_bytes(&out, b"Array\n(\n    [a] => Array\n        (\n        )\n\n)\nArray\n(\n    [a] => Array\n        (\n            [0] => a\n        )\n\n)\n");
}

/// Replays php-src `ext/reflection/tests/bug64007.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug64007() {
    let out = run_case(r#"<?php
$reflection = new ReflectionClass('Generator');
try {
    $generator = $reflection->newInstanceWithoutConstructor();
    var_dump($generator);
} catch (Exception $e) {
    var_dump($e->getMessage());
}

$generator  = $reflection->newInstance();
var_dump($generator);
"#, &[], false);
    assert_format_bytes(&out, b"string(%d) \"Class Generator is an internal class marked as final that cannot be instantiated without invoking its constructor\"\n\nFatal error: Uncaught Error: The \"Generator\" class is reserved for internal use and cannot be manually instantiated in %sbug64007.php:%d\nStack trace:\n#0 %s(%d): ReflectionClass->newInstance()\n#1 {main}\n  thrown in %sbug64007.php on line %d\n");
}

/// Replays php-src `ext/reflection/tests/bug64239.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug64239() {
    let out = run_case(r#"<?php
class A {
    use T2 { t2method as Bmethod; }
}
trait T2 {
    public function t2method() {
    }
}

class B extends A{
}

$obj = new ReflectionClass("B");
print_r($obj->getMethods());
print_r(($method = $obj->getMethod("Bmethod")));
var_dump($method->getName());
var_dump($method->getShortName());
"#, &[], false);
    assert_bytes(&out, b"Array\n(\n    [0] => ReflectionMethod Object\n        (\n            [name] => Bmethod\n            [class] => A\n        )\n\n    [1] => ReflectionMethod Object\n        (\n            [name] => t2method\n            [class] => A\n        )\n\n)\nReflectionMethod Object\n(\n    [name] => Bmethod\n    [class] => A\n)\nstring(7) \"Bmethod\"\nstring(7) \"Bmethod\"\n");
}

/// Replays php-src `ext/reflection/tests/bug64936.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug64936() {
    let out = run_case(r#"<?php

function strip_doc_comment($c)
{
    if (!strlen($c) || $c === false) return $c;
    return trim(substr($c, 3, -2));
}

token_get_all("<?php\n/**\n * Foo\n */"); // doc_comment compiler global now contains this Foo comment

eval('class A { }'); // Could also be an include of a file containing similar

$ra = new ReflectionClass('A');
var_dump(strip_doc_comment($ra->getDocComment()));

token_get_all("<?php\n/**\n * Foo\n */"); // doc_comment compiler global now contains this Foo comment

include('bug64936.inc');

$rb = new ReflectionClass('B');
var_dump(strip_doc_comment($rb->getDocComment()));

"#, &[(r#"opcache.save_comments"#, r#"1"#)], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/bug66430.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug66430() {
    let out = run_case(r#"<?php

class Alpha {
    public $message = "Valid representation";

    public function bravo() {
        return $this->message;
    }
}

$alpha = new Alpha();

echo "alpha.bravo:                   ", $alpha->bravo().PHP_EOL;

$reflection = new ReflectionObject($alpha);

$method = $reflection->getMethod("bravo");
$closure = $method->getClosure($alpha);

$reflectionC = new ReflectionFunction($closure);

echo "reflection of alpha.bravo:     ", $method->invoke($alpha).PHP_EOL;
echo "closure of alpha.bravo:        ", $closure().PHP_EOL;
echo "call_user_func of closure:     ", call_user_func($closure).PHP_EOL;
echo PHP_EOL;
echo "closure cl of c(alpha.bravo):  ", get_class($reflectionC->getClosureThis()).PHP_EOL;
echo "scope cl of c(alpha.bravo):    ", $reflectionC->getClosureScopeClass()->getName().PHP_EOL;
echo "reflection of c(alpha.bravo):  ", $reflectionC->invoke().PHP_EOL;

"#, &[], false);
    assert_bytes(&out, b"alpha.bravo:                   Valid representation\nreflection of alpha.bravo:     Valid representation\nclosure of alpha.bravo:        Valid representation\ncall_user_func of closure:     Valid representation\n\nclosure cl of c(alpha.bravo):  Alpha\nscope cl of c(alpha.bravo):    Alpha\nreflection of c(alpha.bravo):  Valid representation\n");
}

/// Replays php-src `ext/reflection/tests/bug67068.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug67068() {
    let out = run_case(r#"<?php
class MyClass {
    public function method() {}
}

$object = new MyClass;
$reflector = new \ReflectionMethod($object, 'method');
$closure = $reflector->getClosure($object);

$closureReflector = new \ReflectionFunction($closure);

var_dump($closureReflector->isClosure());
"#, &[], false);
    assert_bytes(&out, b"bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/bug69180.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug69180() {
    let out = run_case(r#"<?php

trait T1
{
    public function foo()
    {
    }
}

trait T2
{
    use T1 { foo as bar; }

    public function foo()
    {
    }
}


class C
{
    use T2;
}

$class = new ReflectionClass('C');

foreach ($class->getMethods() as $method) {
    var_dump($method->getName());
}

"#, &[], false);
    assert_bytes(&out, b"string(3) \"foo\"\nstring(3) \"bar\"\n");
}

/// Replays php-src `ext/reflection/tests/bug69802.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug69802() {
    let out = run_case(r#"<?php
$f = function(stdClass $x): stdClass {};
$r = new ReflectionMethod($f, '__invoke');
var_dump($r->getParameters()[0]->getName());
var_dump($r->getParameters()[0]->getClass());
echo $r->getParameters()[0], "\n";
echo $r->getReturnType()->getName(), "\n";
echo $r,"\n";
"#, &[], false);
    assert_format_bytes(&out, b"string(1) \"x\"\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nobject(ReflectionClass)#4 (1) {\n  [\"name\"]=>\n  string(8) \"stdClass\"\n}\nParameter #0 [ <required> stdClass $x ]\nstdClass\nMethod [ <internal> public method __invoke ] {\n\n  - Parameters [1] {\n    Parameter #0 [ <required> stdClass $x ]\n  }\n  - Return [ stdClass ]\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug70674.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug70674() {
    let out = run_case(r#"<?php
var_dump(((new ReflectionFunction("strlen"))->getClosure())("hello"));
"#, &[], false);
    assert_bytes(&out, b"int(5)\n");
}

/// Replays php-src `ext/reflection/tests/bug70960.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug70960() {
    let out = run_case(r#"<?php

$ref = new ReflectionFunction('array_unique');
var_dump(count($ref->getParameters()));
"#, &[], false);
    assert_bytes(&out, b"int(2)\n");
}

/// Replays php-src `ext/reflection/tests/bug70982.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug70982() {
    let out = run_case(r#"<?php
class Foo {
    static $abc;
    function __construct()
    {
        var_dump(self::$abc);
    }
}

class Bar extends Foo {

}

$rf = new ReflectionClass('Bar');
$rf->setStaticPropertyValue('abc', 'hi');
$foo = $rf->newInstance();
"#, &[], false);
    assert_bytes(&out, b"string(2) \"hi\"\n");
}

/// Replays php-src `ext/reflection/tests/bug71018.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug71018() {
    let out = run_case(r#"<?php
class T1 {
    public static $data;

    public static function getDataBySelf()
    {
        return self::$data;
    }

    public static function getDataByStatic()
    {
        return static::$data;
    }
}

class T2 extends T1 {}

$Prop1 = new ReflectionProperty(T1::class, 'data');
$Prop2 = new ReflectionProperty(T2::class, 'data');

// #1
// prints: hello, hello in PHP5, but world, hello in PHP7 - not OK
$Prop1->setValue(\T1::class, "world");
$Prop2->setValue(\T2::class, 'hello');
var_dump("T2::self = " . T2::getDataBySelf());
var_dump("T2::static = " . T2::getDataByStatic());

set_error_handler(function ($severity, $message, $file, $line) {
    throw new Exception($message);
});
try {
    $Prop2->setValue(\T2::class, 'hi');
} catch (Exception $e) {
    echo $e->getMessage() . "\n";
}

var_dump("T2::self = " . T2::getDataByStatic());

// #2
// prints: hello, hello in both PHP5 and PHP7 - OK
T1::$data = "world";
T2::$data = 'hello';

var_dump("T2::self = " . T2::getDataBySelf());
var_dump("T2::static = " . T2::getDataByStatic());
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Calling ReflectionProperty::setValue() with a 1st argument which is not null or an object is deprecated in %s on line %d\n\nDeprecated: Calling ReflectionProperty::setValue() with a 1st argument which is not null or an object is deprecated in %s on line %d\nstring(16) \"T2::self = hello\"\nstring(18) \"T2::static = hello\"\nCalling ReflectionProperty::setValue() with a 1st argument which is not null or an object is deprecated\nstring(16) \"T2::self = hello\"\nstring(16) \"T2::self = hello\"\nstring(18) \"T2::static = hello\"\n");
}

/// Replays php-src `ext/reflection/tests/bug71767.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug71767() {
    let out = run_case(r#"<?php

/** Correct docblock */
function foo(
    /** wrong docblock */
    $arg
) {
}

class Foo {
    /** Correct docblock */
    public function bar(
        /** wrong docblock */
        $arg
    ) {

    }
}

/** Correct docblock */
$func = function(
    /** wrong docblock */
    $arg
) {
};

/** Correct docblock */
$func2 = fn(
    /** wrong docblock */
    $arg
) => null;

$reflectionFunction = new ReflectionFunction('foo');
$reflectionClass = new ReflectionClass(Foo::class);
$reflectionClosure = new ReflectionFunction($func);
$reflectionArrowFn = new ReflectionFunction($func2);

echo $reflectionFunction->getDocComment() . PHP_EOL;
echo $reflectionClass->getMethod('bar')->getDocComment() . PHP_EOL;
echo $reflectionClosure->getDocComment() . PHP_EOL;
echo $reflectionArrowFn->getDocComment() . PHP_EOL;

echo "Done\n";
"#, &[], false);
    assert_bytes(&out, b"/** Correct docblock */\n/** Correct docblock */\n/** Correct docblock */\n/** Correct docblock */\nDone\n");
}

/// Replays php-src `ext/reflection/tests/bug72174.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug72174() {
    let out = run_case(r#"<?php

class Foo
{
    private $bar;

    public function __construct()
    {
        unset($this->bar);
    }

    public function __isset($name)
    {
        var_dump(__METHOD__);
        return true;
    }

    public function __get($name)
    {
        var_dump(__METHOD__);
        return $name;
    }
}

$instance = new Foo();
$reflectionBar = (new ReflectionProperty(Foo::class, 'bar'));
var_dump($reflectionBar->getValue($instance));

"#, &[], false);
    assert_bytes(&out, b"string(10) \"Foo::__get\"\nstring(3) \"bar\"\n");
}

/// Replays php-src `ext/reflection/tests/bug74454.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug74454() {
    let out = run_case(r#"<?php
spl_autoload_register('load_file');
try {
    $x = new ReflectionMethod('A', 'b');
} catch (\Throwable $e) {
    echo get_class($e), ': ', $e->getMessage(), PHP_EOL;
}

function load_file() {
    require __DIR__ . '/bug74454.inc';
}
"#, &[], false);
    assert_bytes(&out, b"ParseError: syntax error, unexpected token \"if\", expecting \"function\"\n");
}

/// Replays php-src `ext/reflection/tests/bug74673.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug74673() {
    let out = run_case(r#"<?php

class A
{
    public function method($test = PHP_SELF + 1)
    {
    }
}

$class = new ReflectionClass('A');

echo $class;
"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class A ] {\n  @@ %s\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [1] {\n    Method [ <user> public method method ] {\n      @@ %s\n\n      - Parameters [1] {\n        Parameter #0 [ <optional> $test = PHP_SELF + 1 ]\n      }\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug74949.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug74949() {
    let out = run_case(r#"<?php

$f = function () {};

$r = new ReflectionMethod($f, "__invoke");

unset($f);

echo $r, "\n";

try  {
    echo $r->getPrototype();
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
"#, &[], false);
    assert_bytes(&out, b"Method [ <internal> public method __invoke ] {\n}\n\nMethod Closure::__invoke does not have a prototype\n");
}

/// Replays php-src `ext/reflection/tests/bug75186.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug75186() {
    let out = run_case(r#"<?php

$rc = new ReflectionClass(Closure::class);
foreach ($rc->getMethods() as $method) {
    if ($method->name == '__invoke') {
        var_dump($method);
        $method->invoke(
            function($what) { echo "Hello $what!\n"; },
            "World"
        );
    }
}

"#, &[], false);
    assert_format_bytes(&out, b"object(ReflectionMethod)#%d (2) {\n  [\"name\"]=>\n  string(8) \"__invoke\"\n  [\"class\"]=>\n  string(7) \"Closure\"\n}\nHello World!\n");
}

/// Replays php-src `ext/reflection/tests/bug75231.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug75231() {
    let out = run_case(r#"<?php
class A
{
    public $prop;
    public function __construct()
    {
        $this->prop = 'prop';
    }
    public function method()
    {
        return 'method';
    }
}
class B extends A
{
}
print_r((new ReflectionMethod(B::class, 'method'))->invoke(new A()).PHP_EOL);
print_r((new ReflectionProperty(B::class, 'prop'))->getValue(new A()).PHP_EOL);
"#, &[], false);
    assert_bytes(&out, b"method\nprop\n");
}

/// Replays php-src `ext/reflection/tests/bug76536.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug76536() {
    let out = run_case(r#"<?php
class SomeConstants {const SOME_CONSTANT = "0foo" % 5; }

function handleError() {throw new ErrorException();}

set_error_handler('handleError');
set_exception_handler('handleError');

$r = new \ReflectionClass(SomeConstants::class);
$r->getConstants();
"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ErrorException in %sbug76536.php:%d\nStack trace:\n#0 [internal function]: handleError(Object(ErrorException))\n#1 {main}\n  thrown in %sbug76536.php on line %d\n");
}

/// Replays php-src `ext/reflection/tests/bug76737.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug76737() {
    let out = run_case(r#"<?php

try {
    $r = new ReflectionClass('stdClass');
    var_dump(serialize($r));
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
try {
    $s = 'C:15:"ReflectionClass":0:{}';
    var_dump(unserialize($s));
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
try {
    $s = 'O:15:"ReflectionClass":0:{}';
    var_dump(unserialize($s));
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
"#, &[], false);
    assert_format_bytes(&out, b"Serialization of 'ReflectionClass' is not allowed\nUnserialization of 'ReflectionClass' is not allowed\nUnserialization of 'ReflectionClass' is not allowed\n");
}

/// Replays php-src `ext/reflection/tests/bug76936.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug76936() {
    let out = run_case(r#"<?php

class Foo {
    public $dummy1;
    public $dummy2;
}

class ErrorHandler {
    private $private = 'THIS IS PRIVATE'."\n";

    function __construct() {
        set_error_handler(
            function ($errno, $errstr, $errfile, $errline) {
                $this->handleError($errno, $errstr, $errfile, $errline);
            }
        );
    }

    private function handleError($errno, $errstr, $errfile, $errline, $errmodule = null) {
        echo __METHOD__. " dealing with error $errstr\n";

        // This attribute is no longer accessible in this object.  Same for other
        // objects and their private attributes once we reach in this state.
        echo $this->private;
    }
}

$errorHandler = new ErrorHandler();

$f = new Foo;
unset($f->dummy2);

foreach ((new ReflectionObject($f))->getProperties() as $p) {
    echo $p->getName() .' = '. $p->getValue($f) ."\n";
}

"#, &[], false);
    assert_bytes(&out, b"dummy1 = \nErrorHandler::handleError dealing with error Undefined property: Foo::$dummy2\nTHIS IS PRIVATE\ndummy2 =\n");
}

/// Replays php-src `ext/reflection/tests/bug77325.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug77325() {
    let out = run_case(r#"<?php

class Foo {
    const FOO = 'foo';
}

class Bar extends Foo {
}

$barClassReflection = new ReflectionClass(Bar::class);
$constants = $barClassReflection->getReflectionConstants();
foreach ($constants as $constant) {
    var_dump($constant->class);
    var_dump($constant->getDeclaringClass()->getName());
}

$constant = new ReflectionClassConstant(Bar::class, 'FOO');
var_dump($constant->class);
var_dump($constant->getDeclaringClass()->getName());

"#, &[], false);
    assert_bytes(&out, b"string(3) \"Foo\"\nstring(3) \"Foo\"\nstring(3) \"Foo\"\nstring(3) \"Foo\"\n");
}

/// Replays php-src `ext/reflection/tests/bug77772.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug77772() {
    let out = run_case(r#"<?php

class Test {
    public $prop;
    public function method() {}
}

$rc = new ReflectionClass(Test::class);
foreach ($rc->getMethods(null) as $method) {
    var_dump($method->getName());
}
foreach ($rc->getProperties(null) as $prop) {
    var_dump($prop->getName());
}

"#, &[], false);
    assert_bytes(&out, b"string(6) \"method\"\nstring(4) \"prop\"\n");
}

/// Replays php-src `ext/reflection/tests/bug77882.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug77882() {
    let out = run_case(r#"<?php

class Test {
    public function __construct() {
        throw new Exception();
    }

    public function __destruct() {
        echo "__destruct\n";
    }
}

try {
    new Test();
} catch (Exception $e) {
    echo "Exception\n";
}
try {
    $ref = new ReflectionClass('Test');
    $obj = $ref->newInstance();
} catch (Exception $e) {
    echo "Exception\n";
}
try {
    $ref = new ReflectionClass('Test');
    $obj = $ref->newInstanceArgs([]);
} catch (Exception $e) {
    echo "Exception\n";
}

"#, &[], false);
    assert_bytes(&out, b"Exception\nException\nException\n");
}

/// Replays php-src `ext/reflection/tests/bug78697.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug78697() {
    let out = run_case(r#"<?php
trait T {}

try {
    (new ReflectionClass(new stdClass))->implementsInterface(T::class);
} catch (ReflectionException $e) {
    echo $e->getMessage();
}
"#, &[], false);
    assert_bytes(&out, b"T is not an interface\n");
}

/// Replays php-src `ext/reflection/tests/bug78774.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug78774() {
    let out = run_case(r#"<?php

class Test {
    public stdClass $prop;
    public stdClass|Foo $prop2;
}

$rc = new ReflectionClass(Test::class);
$rp = $rc->getProperty('prop');
$rt = $rp->getType();
$rp2 = $rc->getProperty('prop2');
$rt2 = $rp2->getType();

// Force a resolution of the property type
$test = new Test;
$test->prop = new stdClass;
$test->prop2 = new stdClass;

var_dump($rt->getName());
var_dump((string) $rt2);

"#, &[], false);
    assert_bytes(&out, b"string(8) \"stdClass\"\nstring(12) \"stdClass|Foo\"\n");
}

/// Replays php-src `ext/reflection/tests/bug78895.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug78895() {
    let out = run_case(r#"<?php
abstract class Foo {
    abstract public function f1();
}
interface I {
    public function f2();
}
trait T {
    abstract public function f2();
}
class Bar extends Foo implements I {
    use T;
    function f1() {}
    function f2() {}
}
$ref = new ReflectionClass(Foo::class);
var_dump(Reflection::getModifierNames($ref->getModifiers()));
$ref = new ReflectionClass(I::class);
var_dump(Reflection::getModifierNames($ref->getModifiers()));
$ref = new ReflectionClass(T::class);
var_dump(Reflection::getModifierNames($ref->getModifiers()));
$ref = new ReflectionClass(Bar::class);
var_dump(Reflection::getModifierNames($ref->getModifiers()));
"#, &[], false);
    assert_bytes(&out, b"array(1) {\n  [0]=>\n  string(8) \"abstract\"\n}\narray(0) {\n}\narray(0) {\n}\narray(0) {\n}");
}

/// Replays php-src `ext/reflection/tests/bug79062.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug79062() {
    let out = run_case(r#"<?php

class BugReportMailrcConfigTests
{
    /** @var string */
    private $s1 = <<<STRING
I'm a string :(
STRING;
    /** @var string */
    private $s2 = <<<'STRING'
I'm a string :)
STRING;
    /** @var string */
    private $s3 = 'I\'m a string :)';
}

$ref = new \ReflectionClass(BugReportMailrcConfigTests::class);
$s1 = $ref->getProperty('s1');
var_dump($s1->getDocComment());

$s2 = $ref->getProperty('s2');
var_dump($s2->getDocComment());

$s3 = $ref->getProperty('s3');
var_dump($s2->getDocComment());

"#, &[], false);
    assert_bytes(&out, b"string(18) \"/** @var string */\"\nstring(18) \"/** @var string */\"\nstring(18) \"/** @var string */\"\n");
}

/// Replays php-src `ext/reflection/tests/bug79115.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug79115() {
    let out = run_case(r#"<?php

class A {
    function __construct() { echo __FUNCTION__ . "\n"; }
    function __destruct() { echo __FUNCTION__ . "\n"; }
}

$c = new ReflectionClass('A');
var_dump($c->isCloneable());

"#, &[], false);
    assert_bytes(&out, b"bool(true)\n");
}

/// Replays php-src `ext/reflection/tests/bug79487.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug79487() {
    let out = run_case(r#"<?php
class Foo {
    public static $bar = 'orig';
}

Foo::$bar = 'new';
$rc = new ReflectionClass('Foo');
var_dump($rc->getStaticProperties());

class A {
  public static $a = 'A old';
}
class B extends A {
  public static $b = 'B old';
}

$rc = new ReflectionClass(B::class);
A::$a = 'A new';
var_dump($rc->getStaticProperties());
"#, &[], false);
    assert_bytes(&out, b"array(1) {\n  [\"bar\"]=>\n  string(3) \"new\"\n}\narray(2) {\n  [\"b\"]=>\n  string(5) \"B old\"\n  [\"a\"]=>\n  string(5) \"A new\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug79683.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug79683() {
    let out = run_case(r#"<?php

class A
{
    private string $prop1 = '123';

    public function __toString()
    {
        return $this->prop1;
    }
}

class B
{
    private string $prop2;
}

$b = new B();

$reflector = new ReflectionClass($b);
$property = $reflector->getProperty('prop2');
$property->setValue($b, new A());

var_dump($b);

"#, &[], false);
    assert_bytes(&out, b"object(B)#1 (1) {\n  [\"prop2\":\"B\":private]=>\n  string(3) \"123\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug79820.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug79820() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class Test {
    public stdClass $prop;
}

$rp = new ReflectionProperty(Test::class, 'prop');
$test = new Test;
$test->prop = new stdClass;
var_dump($rp->getType()->getName());
$test->dynProp = 42;

$rp = new ReflectionProperty($test, 'dynProp');
var_dump($rp->getType());

"#, &[], false);
    assert_bytes(&out, b"string(8) \"stdClass\"\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/bug80299.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug80299() {
    let out = run_case(r#"<?php

$bar = new DateTime();
$args = [1, &$bar];

$function = function (int &$foo, DateTimeInterface &$bar) {};

(new ReflectionFunction($function))->invokeArgs($args);

"#, &[], false);
    assert_format_bytes(&out, b"Warning: {closure:%s:%d}(): Argument #1 ($foo) must be passed by reference, value given in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/bug80370.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug80370() {
    let out = run_case(r#"<?php
#[AllowDynamicProperties]
class Foobar {

}

$foobar = new Foobar();
$foobar->bar = 42;

$reflectionObject = new ReflectionObject($foobar);
$reflectionProperty = $reflectionObject->getProperty('bar');
var_dump($reflectionProperty->getAttributes());
"#, &[], false);
    assert_bytes(&out, b"array(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug80564.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug80564() {
    let out = run_case(r#"<?php

class A {
	public static $x = 'default';
}

A::$x = new stdClass;

$rp = new ReflectionProperty('A', 'x');
echo $rp;

"#, &[], false);
    assert_bytes(&out, b"Property [ public static $x = 'default' ]\n");
}

/// Replays php-src `ext/reflection/tests/bug80821.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug80821() {
    let out = run_case(r#"<?php

class Statics {
	public static $staticVar = 1;
}

Statics::$staticVar = 2;

$reflect = new \ReflectionClass(Statics::class);
$prop = $reflect->getProperty("staticVar");
var_dump($prop->getDefaultValue());

"#, &[], false);
    assert_bytes(&out, b"int(1)\n");
}

/// Replays php-src `ext/reflection/tests/bug81208.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug81208() {
    let out = run_case(r#"<?php

#[Attribute(Attribute::TARGET_PROPERTY)]
class MyAnnotation
{
    public function __construct(public bool $nullable = false) {}
}

class MyClass {
    #[MyAnnotation(name: "my_name", type: "integer", nullable: asdasdasd)]
    public $property;
}

$z = new ReflectionClass(MyClass::class);
foreach ($z->getProperty("property")->getAttributes() as $attribute) {
    try {
        $attribute->newInstance();
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
}

"#, &[], false);
    assert_bytes(&out, b"Undefined constant \"asdasdasd\"\n");
}

/// Replays php-src `ext/reflection/tests/bug81457.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug81457() {
    let out = run_case(r#"<?php

enum testEnum {
    case A;
    case B;
    
    public function foo () {}
}

$re = new ReflectionEnum(testEnum::class);
$me = $re->getMethod('foo');

echo $me->getDeclaringClass()::class, "\n";

$rc = new ReflectionClass(testEnum::class);
$mc = $re->getMethod('foo');

echo $mc->getDeclaringClass()::class, "\n";

"#, &[], false);
    assert_bytes(&out, b"ReflectionEnum\nReflectionEnum\n");
}

/// Replays php-src `ext/reflection/tests/bug81611.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug81611() {
    let out = run_case(r#"<?php

class Bar
{
}

class Foo extends Bar
{
    public function doFoo(object $test = new self()): object
    {
        return $test;
    }

    public function doBar(object $test = new parent()): object
    {
        return $test;
    }
}

$ref = new \ReflectionClass(Foo::class);

foreach (['doFoo', 'doBar'] as $method) {
    $params = $ref->getMethod($method)->getParameters();

    foreach ($params as $param) {
        echo "isDefaultValueAvailable:\n";
        var_dump($param->isDefaultValueAvailable());

        echo "isDefaultValueConstant:\n";
        var_dump($param->isDefaultValueConstant());

        echo "getDefaultValueConstantName:\n";
        var_dump($param->getDefaultValueConstantName());

        echo "getDefaultValue:\n";
        var_dump($param->getDefaultValue());

        echo "\n";
    }
}
"#, &[], false);
    assert_bytes(&out, b"isDefaultValueAvailable:\nbool(true)\nisDefaultValueConstant:\nbool(false)\ngetDefaultValueConstantName:\nNULL\ngetDefaultValue:\nobject(Foo)#2 (0) {\n}\n\nisDefaultValueAvailable:\nbool(true)\nisDefaultValueConstant:\nbool(false)\ngetDefaultValueConstantName:\nNULL\ngetDefaultValue:\nobject(Bar)#3 (0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/bug81681.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_bug81681() {
    let out = run_case(r#"<?php
enum Status
{
    case Draft;
    case Published;
    case Archived;
}

$reflectionEnum = new \ReflectionEnum('\Status');
var_dump($reflectionEnum->isInstantiable());
var_dump($reflectionEnum->isCloneable());
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/closures_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_closures_001() {
    let out = run_case(r#"<?php

$closure = function($a, $b = 0) { };

$ro = new ReflectionObject($closure);
$rm = $ro->getMethod('__invoke');
var_dump($rm->getNumberOfParameters());
var_dump($rm->getNumberOfRequiredParameters());
$rms = $ro->getMethods();
foreach($rms as $rm) {
    if ($rm->getName() == '__invoke') {
        var_dump($rm->getNumberOfParameters());
        var_dump($rm->getNumberOfRequiredParameters());
    }
}

echo "---\n";

$rm = new ReflectionMethod($closure, '__invoke');
var_dump($rm->getName());
var_dump($rm->getNumberOfParameters());
var_dump($rm->getNumberOfRequiredParameters());

echo "---\n";

$rp = new ReflectionParameter(array($closure, '__invoke'), 0);
var_dump($rp->isOptional());
$rp = new ReflectionParameter(array($closure, '__invoke'), 1);
var_dump($rp->isOptional());
$rp = new ReflectionParameter(array($closure, '__invoke'), 'a');
var_dump($rp->isOptional());
$rp = new ReflectionParameter(array($closure, '__invoke'), 'b');
var_dump($rp->isOptional());

echo "---\n";

$rp = new ReflectionParameter($closure, 0);
var_dump($rp->isOptional());
$rp = new ReflectionParameter($closure, 1);
var_dump($rp->isOptional());
$rp = new ReflectionParameter($closure, 'a');
var_dump($rp->isOptional());
$rp = new ReflectionParameter($closure, 'b');
var_dump($rp->isOptional());

"#, &[], false);
    assert_bytes(&out, b"int(2)\nint(1)\nint(2)\nint(1)\n---\nstring(8) \"__invoke\"\nint(2)\nint(1)\n---\nbool(false)\nbool(true)\nbool(false)\nbool(true)\n---\nbool(false)\nbool(true)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/closures_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_closures_002() {
    let out = run_case(r#"<?php

class Test {
    function __invoke($a, $b = 0) { }
}

$rm = new ReflectionMethod(new Test, '__invoke');
var_dump($rm->getName());
var_dump($rm->getNumberOfParameters());
var_dump($rm->getNumberOfRequiredParameters());

$rp = new ReflectionParameter(array(new Test, '__invoke'), 0);
var_dump($rp->isOptional());

$rp = new ReflectionParameter(array(new Test, '__invoke'), 1);
var_dump($rp->isOptional());

"#, &[], false);
    assert_bytes(&out, b"string(8) \"__invoke\"\nint(2)\nint(1)\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/closures_003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_closures_003() {
    let out = run_case(r#"<?php

$closure = function($a, $b = 0) { };

$method = new ReflectionMethod ($closure, '__invoke');
$params = $method->getParameters ();
unset ($method);
$method = $params[0]->getDeclaringFunction ();
unset ($params);
echo $method->getName ()."\n";

$parameter = new ReflectionParameter (array ($closure, '__invoke'), 'b');
$method = $parameter->getDeclaringFunction ();
unset ($parameter);
echo $method->getName ()."\n";

"#, &[], false);
    assert_bytes(&out, b"__invoke\n__invoke\n");
}

/// Replays php-src `ext/reflection/tests/closures_003_v1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_closures_003_v1() {
    let out = run_case(r#"<?php

$closure = function($a, $b = 0) { };

$method = new ReflectionFunction ($closure);
$params = $method->getParameters ();
unset ($method);
$method = $params[0]->getDeclaringFunction ();
unset ($params);
echo $method->getName ()."\n";

$parameter = new ReflectionParameter ($closure, 'b');
$method = $parameter->getDeclaringFunction ();
unset ($parameter);
echo $method->getName ()."\n";

"#, &[], false);
    assert_format_bytes(&out, b"{closure:%s:%d}\n{closure:%s:%d}\n");
}

/// Replays php-src `ext/reflection/tests/closures_004.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_closures_004() {
    let out = run_case(r#"<?php
$closure = function() { echo "Invoked!\n"; };

$method = new ReflectionFunction ($closure);

$closure2 = $method->getClosure ();

$closure2 ();
$closure2->__invoke ();

unset ($closure);

$closure2 ();
$closure2->__invoke ();

$closure = function() { echo "Invoked!\n"; };

$method = new ReflectionMethod ($closure, '__invoke');
$closure2 = $method->getClosure ($closure);

$closure2 ();
$closure2->__invoke ();

unset ($closure);

$closure2 ();
$closure2->__invoke ();

"#, &[], false);
    assert_bytes(&out, b"Invoked!\nInvoked!\nInvoked!\nInvoked!\nInvoked!\nInvoked!\nInvoked!\nInvoked!\n");
}

/// Replays php-src `ext/reflection/tests/closures_005.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_closures_005() {
    let out = run_case(r#"<?php
class Foo {
    public static function bar(){}
    public function baz() {}
    
    public function qux() {
        return static function(){};
    }
}

$foo = new Foo;

var_dump(
    (new ReflectionFunction(function(){}))->isStatic(),
    (new ReflectionFunction(static function(){}))->isStatic(),
    (new ReflectionFunction($foo->qux()))->isStatic(),
    (new ReflectionMethod($foo, 'bar'))->isStatic(),
    (new ReflectionMethod($foo, 'baz'))->isStatic(),);
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/closures_bound_getDeclaringFunction.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_closures_bound_getdeclaringfunction() {
    let out = run_case(r#"<?php

class A {}
class B extends A {}

$closure = function($op1, $op2 = 0): self { };

$b = new B();
$fn = $closure->bindTo($b, B::class);

const CLOSURE_NAME = '{closure:' . __FILE__ . ':6}';

$rClosure = new ReflectionFunction($fn);
var_dump($rClosure->name == CLOSURE_NAME);

$params = $rClosure->getParameters();
unset ($rClosure);
$closureFromParam = $params[0]->getDeclaringFunction();
var_dump($closureFromParam::class);
var_dump($closureFromParam->name == CLOSURE_NAME);

$rClass = new ReflectionClass($b);
$rMethods = $rClass->getMethods();
var_dump($rMethods);

try {
    $rMethod = new ReflectionMethod($b, CLOSURE_NAME);
    var_dump($rMethod);
} catch (\Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), PHP_EOL;
}

"#, &[], false);
    assert_format_bytes(&out, b"bool(true)\nstring(16) \"ReflectionMethod\"\nbool(true)\narray(0) {\n}\nReflectionException: Method B::{closure:%s:6}() does not exist\n");
}

/// Replays php-src `ext/reflection/tests/constructor_promotion.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_constructor_promotion() {
    let out = run_case(r#"<?php

class Test {
    public $z;
    public function __construct(
        public int $x,
        /** @SomeAnnotation() */
        public string $y = "123",
        string $z = "abc",
    ) {}
}

$rc = new ReflectionClass(Test::class);
echo $rc, "\n";

$y = $rc->getProperty('y');
var_dump($y->isPromoted());
var_dump($y->getDocComment());
$z = $rc->getProperty('z');
var_dump($z->isPromoted());

echo "\n";

$rp = new ReflectionParameter([Test::class, '__construct'], 'y');
var_dump($rp->isPromoted());
$rp = new ReflectionParameter([Test::class, '__construct'], 'z');
var_dump($rp->isPromoted());

"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class Test ] {\n  @@ %s 3-11\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [3] {\n    Property [ public $z = NULL ]\n    Property [ public int $x ]\n    /** @SomeAnnotation() */\n    Property [ public string $y ]\n  }\n\n  - Methods [1] {\n    Method [ <user, ctor> public method __construct ] {\n      @@ %s 5 - 10\n\n      - Parameters [3] {\n        Parameter #0 [ <required> int $x ]\n        Parameter #1 [ <optional> string $y = '123' ]\n        Parameter #2 [ <optional> string $z = 'abc' ]\n      }\n    }\n  }\n}\n\nbool(true)\nstring(24) \"/** @SomeAnnotation() */\"\nbool(false)\n\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/default_value_internal_userland_arginfo.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_default_value_internal_userland_arginfo() {
    let out = run_case(r#"<?php
$closure = function ($b = 0) {};
$ro = new ReflectionObject($closure);
$rm = $ro->getMethod('__invoke');
echo $rm, "\n";

$rp = $rm->getParameters()[0];
var_dump($rp->isDefaultValueAvailable());
try {
    var_dump($rp->getDefaultValue());
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}
"#, &[], false);
    assert_bytes(&out, b"Method [ <internal> public method __invoke ] {\n\n  - Parameters [1] {\n    Parameter #0 [ <optional> $b = <default> ]\n  }\n}\n\nbool(false)\nInternal error: Failed to retrieve the default value\n");
}

/// Replays php-src `ext/reflection/tests/default_value_leak.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_default_value_leak() {
    let out = run_case(r#"<?php

class Test {
    public function method($param = [123]) {}
}

$rp = new ReflectionParameter(['Test', 'method'], 'param');
var_dump($rp->isDefaultValueAvailable());
var_dump($rp->isDefaultValueConstant());
var_dump($rp->getDefaultValue());

"#, &[], false);
    assert_bytes(&out, b"bool(true)\nbool(false)\narray(1) {\n  [0]=>\n  int(123)\n}\n");
}

/// Replays php-src `ext/reflection/tests/final_property_indicated.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_final_property_indicated() {
    let out = run_case(r#"<?php

class Demo {
    final public $a;
    public $b;
}

$class = new ReflectionClass(Demo::class);
echo $class;

$propA = new ReflectionProperty(Demo::class, 'a');
echo $propA;

$propB = new ReflectionProperty(Demo::class, 'b');
echo $propB;
"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class Demo ] {\n  @@ %s %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [2] {\n    Property [ final public $a = NULL ]\n    Property [ public $b = NULL ]\n  }\n\n  - Methods [0] {\n  }\n}\nProperty [ final public $a = NULL ]\nProperty [ public $b = NULL ]\n");
}

/// Replays php-src `ext/reflection/tests/gh10623.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh10623() {
    let out = run_case(r#"<?php

$data1 = 1;
$data2 = 2;
$data3 = 3;

$closure = function($var) use($data1) {};
var_dump((new ReflectionFunction($closure))->getClosureUsedVariables());

$closure = function($var, ...$variadic) {};
var_dump((new ReflectionFunction($closure))->getClosureUsedVariables());

$closure = function($var, ...$variadic) use($data1) {};
var_dump((new ReflectionFunction($closure))->getClosureUsedVariables());

$closure = function($var, ...$variadic) use($data1, $data2, $data3) {};
var_dump((new ReflectionFunction($closure))->getClosureUsedVariables());

$closure = function(...$variadic) use($data1) {};
var_dump((new ReflectionFunction($closure))->getClosureUsedVariables());

$closure = function($var, $var2, ...$variadic) {};
var_dump((new ReflectionFunction($closure))->getClosureUsedVariables());

$closure = function($var, $var2, $var3, ...$variadic) use($data1, $data2, $data3) {};
var_dump((new ReflectionFunction($closure))->getClosureUsedVariables());

"#, &[], false);
    assert_bytes(&out, b"array(1) {\n  [\"data1\"]=>\n  int(1)\n}\narray(0) {\n}\narray(1) {\n  [\"data1\"]=>\n  int(1)\n}\narray(3) {\n  [\"data1\"]=>\n  int(1)\n  [\"data2\"]=>\n  int(2)\n  [\"data3\"]=>\n  int(3)\n}\narray(1) {\n  [\"data1\"]=>\n  int(1)\n}\narray(0) {\n}\narray(3) {\n  [\"data1\"]=>\n  int(1)\n  [\"data2\"]=>\n  int(2)\n  [\"data3\"]=>\n  int(3)\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh11937_1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh11937_1() {
    let out = run_case(r#"<?php

enum TestEnum {
    case One;
    case Two;
    const CASES = [self::One, self::Two];
}

var_dump(TestEnum::CASES);

require __DIR__ . '/gh11937_1.inc';

echo (new ReflectionFunction('test'))->getAttributes('Attr')[0];

"#, &[], false);
    assert_bytes(&out, b"array(2) {\n  [0]=>\n  enum(TestEnum::One)\n  [1]=>\n  enum(TestEnum::Two)\n}\nAttribute [ Attr ] {\n  - Arguments [1] {\n    Argument #0 [ new \\Foo(TestEnum::CASES) ]\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh11937_2.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh11937_2() {
    let out = run_case(r#"<?php

class Foo {}

const FOOS = [new Foo()];

var_dump(FOOS);

require __DIR__ . '/gh11937_2.inc';

echo (new ReflectionFunction('test'))->getAttributes('Attr')[0];

"#, &[], false);
    assert_bytes(&out, b"array(1) {\n  [0]=>\n  object(Foo)#1 (0) {\n  }\n}\nAttribute [ Attr ] {\n  - Arguments [1] {\n    Argument #0 [ FOOS ]\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh12856.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh12856() {
    let out = run_case(r#"<?php

class Bug {
    private static $untyped;
    private static int $typed1;
    private static int $typed2 = 3;
}

$rc = new ReflectionClass(Bug::class);
var_dump($rc->getStaticPropertyValue('untyped'));
try {
    var_dump($rc->getStaticPropertyValue('typed1'));
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
var_dump($rc->getStaticPropertyValue('typed1', 1));
var_dump($rc->getStaticPropertyValue('typed2'));

"#, &[], false);
    assert_bytes(&out, b"NULL\nTyped property Bug::$typed1 must not be accessed before initialization\nint(1)\nint(3)\n");
}

/// Replays php-src `ext/reflection/tests/gh12908.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh12908() {
    let out = run_case(r#"<?php

#[\AllowDynamicProperties, \Foo]
class Test {
}

print_r((new ReflectionClass(Test::class))->getAttributes());

"#, &[], false);
    assert_bytes(&out, b"Array\n(\n    [0] => ReflectionAttribute Object\n        (\n            [name] => AllowDynamicProperties\n        )\n\n    [1] => ReflectionAttribute Object\n        (\n            [name] => Foo\n        )\n\n)\n");
}

/// Replays php-src `ext/reflection/tests/gh15902/ReflectionClass-callable.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh15902_reflectionclass_callable() {
    let out = run_case(r#"<?php

class C {
	public stdClass $a = FOO;
}
define('FOO', new stdClass);

new C;

$reflector = new ReflectionClass(C::class);
echo $reflector;
"#, &[(r#"opcache.enable_cli"#, r#"0"#)], false);
    assert_format_bytes(&out, b"Class [ <user> class C ] {\n  @@ %sReflectionClass-callable.php %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [1] {\n    Property [ public stdClass $a = object(stdClass) ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh15902/ReflectionClass-class.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh15902_reflectionclass_class() {
    let out = run_case(r#"<?php

class C {
	public stdClass $a = FOO;
}
$reflector = new ReflectionClass(C::class);

define('FOO', new stdClass);
new C;

echo $reflector;

"#, &[(r#"opcache.enable_cli"#, r#"0"#)], false);
    assert_format_bytes(&out, b"Class [ <user> class C ] {\n  @@ %sReflectionClass-class.php %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [1] {\n    Property [ public stdClass $a = object(stdClass) ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh15902/ReflectionProperty-callable.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh15902_reflectionproperty_callable() {
    let out = run_case(r#"<?php

class C {
	public stdClass $a = FOO;
}
define('FOO', new stdClass);

new C;

$reflector = new ReflectionProperty(C::class, 'a');
echo $reflector;

"#, &[(r#"opcache.enable_cli"#, r#"0"#)], false);
    assert_format_bytes(&out, b"Property [ public stdClass $a = object(stdClass) ]\n");
}

/// Replays php-src `ext/reflection/tests/gh15902/ReflectionProperty-class.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh15902_reflectionproperty_class() {
    let out = run_case(r#"<?php

class C {
	public stdClass $a = FOO;
}
$reflector = new ReflectionProperty(C::class, 'a');

define('FOO', new stdClass);
new C;

echo $reflector;

"#, &[(r#"opcache.enable_cli"#, r#"0"#)], false);
    assert_format_bytes(&out, b"Property [ public stdClass $a = object(stdClass) ]\n");
}

/// Replays php-src `ext/reflection/tests/gh16187.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh16187() {
    let out = run_case(r#"<?php
$xml = '<form name="test"></form>';
$simplexml = simplexml_load_string($xml);
$reflector = new ReflectionObject($simplexml['name']);
$reflector->__toString();
echo 'DONE
';"#, &[], false);
    assert_bytes(&out, b"DONE\n");
}

/// Replays php-src `ext/reflection/tests/gh18373.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh18373() {
    let out = run_case(r#"<?php

$o = new class() {
    public function test(): self {}
};

echo (new ReflectionClass($o))->getMethod('test')->getReturnType()->getName(), "\n";

"#, &[], false);
    assert_bytes(&out, b"self\n");
}

/// Replays php-src `ext/reflection/tests/gh19187.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh19187() {
    let out = run_case(r#"<?php

class C {
    public string|null $a {
        set => $value;
    }
    public string|null $b {
        set(string|null $value) => $value;
    }
    public string|null $c {
        get => $this->c;
    }
}

foreach ((new ReflectionClass(C::class))->getProperties() as $r) {
    $type = $r->getType();
    echo $type, "\n";
    echo $type->getName(), "\n";
    var_dump($type->allowsNull());
    echo "\n";

    $settableType = $r->getSettableType();
    echo $settableType, "\n";
    echo $settableType->getName(), "\n";
    var_dump($settableType->allowsNull());
    echo "\n";
}

"#, &[], false);
    assert_bytes(&out, b"?string\nstring\nbool(true)\n\n?string\nstring\nbool(true)\n\n?string\nstring\nbool(true)\n\n?string\nstring\nbool(true)\n\n?string\nstring\nbool(true)\n\n?string\nstring\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/gh20895.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh20895() {
    let out = run_case(r#"<?php

/** Foo */
#[Attr(
    /** Closure 1 */
    static function() { },
    /** Closure 2 */
    static function() { },
)]
class Foo {
    /** Foo::$bar */
    #[Attr(
        /** Closure 3 */
        static function() { },
        /** Closure 4 */
        static function() { },
    )]
    #[Attr(
        /** Closure 5 */
        static function() { },
    )]
    public $bar;

    /** Foo::bar() */
    #[Attr(
        /** Closure 6 */
        static function() { },
    )]
    public function bar() { }
}

/** foo() */
#[Attr(
    /** Closure 7 */
    static function() { },
)]
function foo() { }

#[Attr(
    /** Closure 8 */
    static function() { },
)]
/** bar() */
function bar() { }

/** baz() */
#[Attr(
    static function() { },
)]
function baz() { }

var_dump((new ReflectionClass(Foo::class))->getDocComment());
foreach ((new ReflectionClass(Foo::class))->getAttributes() as $attribute) {
    foreach ($attribute->getArguments() as $argument) {
        var_dump((new ReflectionFunction($argument))->getDocComment());
    }
}
var_dump((new ReflectionProperty(Foo::class, 'bar'))->getDocComment());
foreach ((new ReflectionProperty(Foo::class, 'bar'))->getAttributes() as $attribute) {
    foreach ($attribute->getArguments() as $argument) {
        var_dump((new ReflectionFunction($argument))->getDocComment());
    }
}
var_dump((new ReflectionMethod(Foo::class, 'bar'))->getDocComment());
foreach ((new ReflectionMethod(Foo::class, 'bar'))->getAttributes() as $attribute) {
    foreach ($attribute->getArguments() as $argument) {
        var_dump((new ReflectionFunction($argument))->getDocComment());
    }
}
var_dump((new ReflectionFunction('foo'))->getDocComment());
foreach ((new ReflectionFunction('foo'))->getAttributes() as $attribute) {
    foreach ($attribute->getArguments() as $argument) {
        var_dump((new ReflectionFunction($argument))->getDocComment());
    }
}
var_dump((new ReflectionFunction('bar'))->getDocComment());
foreach ((new ReflectionFunction('bar'))->getAttributes() as $attribute) {
    foreach ($attribute->getArguments() as $argument) {
        var_dump((new ReflectionFunction($argument))->getDocComment());
    }
}
var_dump((new ReflectionFunction('baz'))->getDocComment());
foreach ((new ReflectionFunction('baz'))->getAttributes() as $attribute) {
    foreach ($attribute->getArguments() as $argument) {
        var_dump((new ReflectionFunction($argument))->getDocComment());
    }
}

"#, &[], false);
    assert_bytes(&out, b"string(10) \"/** Foo */\"\nstring(16) \"/** Closure 1 */\"\nstring(16) \"/** Closure 2 */\"\nstring(16) \"/** Foo::$bar */\"\nstring(16) \"/** Closure 3 */\"\nstring(16) \"/** Closure 4 */\"\nstring(16) \"/** Closure 5 */\"\nstring(17) \"/** Foo::bar() */\"\nstring(16) \"/** Closure 6 */\"\nstring(12) \"/** foo() */\"\nstring(16) \"/** Closure 7 */\"\nstring(12) \"/** bar() */\"\nstring(16) \"/** Closure 8 */\"\nstring(12) \"/** baz() */\"\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/gh22441.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22441() {
    let out = run_case(r#"<?php

class Base {
    private mixed $shadow;
    private mixed $onlyBase;
}

#[AllowDynamicProperties]
class Child extends Base {}

$o = new Child();
$o->shadow = true;
$o->noShadow = true;

$r = new ReflectionObject($o);

echo "hasProperty:\n";
echo "shadow (dynamic over private parent): ";   var_dump($r->hasProperty('shadow'));
echo "noShadow (plain dynamic): ";               var_dump($r->hasProperty('noShadow'));
echo "onlyBase (private parent, no dynamic): ";  var_dump($r->hasProperty('onlyBase'));

echo "\ngetProperty:\n";
foreach (['shadow', 'noShadow', 'onlyBase'] as $name) {
    try {
        $p = $r->getProperty($name);
        printf("%s: %s::\$%s\n", $name, $p->getDeclaringClass()->getName(), $p->getName());
    } catch (ReflectionException $e) {
        printf("%s: %s\n", $name, $e->getMessage());
    }
}
"#, &[], false);
    assert_bytes(&out, b"hasProperty:\nshadow (dynamic over private parent): bool(true)\nnoShadow (plain dynamic): bool(true)\nonlyBase (private parent, no dynamic): bool(false)\n\ngetProperty:\nshadow: Child::$shadow\nnoShadow: Child::$noShadow\nonlyBase: Property Child::$onlyBase does not exist\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionClassConstant_doc_comment.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionclassconstant_doc_comment() {
    let out = run_case(r#"<?php

eval(<<<END
class Demo {
    /** F\0oo */
    public const DEMO = true;
}
END
);

$r = new ReflectionClassConstant(Demo::class, 'DEMO');
echo $r;
var_dump( $r->getDocComment() );

echo new ReflectionClass(Demo::class);

"#, &[], false);
    assert_format_bytes(&out, b"/** F%0oo */\nConstant [ public bool DEMO ] { 1 }\nstring(11) \"/** F%0oo */\"\nClass [ <user> class Demo ] {\n  @@ %s(%d) : eval()'d code %d-%d\n\n  - Constants [1] {\n    /** F%0oo */\n    Constant [ public bool DEMO ] { 1 }\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionClass_doc_comment.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionclass_doc_comment() {
    let out = run_case(r#"<?php

eval(<<<END
/** F\0oo */
class Demo {}
END
);

$r = new ReflectionClass(Demo::class);
echo $r;
var_dump( $r->getDocComment() );

"#, &[], false);
    assert_format_bytes(&out, b"/** F%0oo */\nClass [ <user> class Demo ] {\n  @@ %s(%d) : eval()'d code %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\nstring(11) \"/** F%0oo */\"\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionClass_name.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionclass_name() {
    let out = run_case(r#"<?php

$obj = new class {};

$r = new ReflectionClass($obj);
echo $r;
var_dump( $r->getName() );

"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> class class@anonymous%0%s ] {\n  @@ %s %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\nstring(%d) \"class@anonymous%0%s\"\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionConstant_name.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionconstant_name() {
    let out = run_case(r#"<?php

define("F\0oo", true);

$r = new ReflectionConstant("F\0oo");
echo $r;
var_dump( $r->getName() );

"#, &[], false);
    assert_format_bytes(&out, b"Constant [ bool F%0oo ] { 1 }\nstring(4) \"F%0oo\"\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionEnum_backed_value.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionenum_backed_value() {
    let out = run_case(r#"<?php

enum Demo: string {
	case DEMO = "F\0oo";
}

$r = new ReflectionEnum(Demo::class);
echo $r;
var_dump( new ReflectionEnumBackedCase(Demo::class, 'DEMO')->getBackingValue() );
"#, &[], false);
    assert_format_bytes(&out, b"Enum [ <user> enum Demo: string implements UnitEnum, BackedEnum ] {\n  @@ %s %d-%d\n\n  - Enum cases [1] {\n    Case DEMO = F%0oo\n  }\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [3] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method from ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ static ]\n    }\n\n    Method [ <internal, prototype BackedEnum> static public method tryFrom ] {\n\n      - Parameters [1] {\n        Parameter #0 [ <required> string|int $value ]\n      }\n      - Return [ ?static ]\n    }\n  }\n\n  - Properties [2] {\n    Property [ public protected(set) readonly string $name ]\n    Property [ public protected(set) readonly string $value ]\n  }\n\n  - Methods [0] {\n  }\n}\nstring(4) \"F%0oo\"\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionEnum_case_doc_comment.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionenum_case_doc_comment() {
    let out = run_case(r#"<?php

eval(<<<END
enum Demo {
    /** F\0oo */
    case C;
}
END
);

$r = new ReflectionEnum(Demo::class);
echo $r;
var_dump( new ReflectionEnumUnitCase(Demo::class, 'C')->getDocComment() );
"#, &[], false);
    assert_format_bytes(&out, b"Enum [ <user> enum Demo implements UnitEnum ] {\n  @@ %s(%d) : eval()'d code %d-%d\n\n  - Enum cases [1] {\n    /** F%0oo */\n    Case C\n  }\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [1] {\n    Method [ <internal, prototype UnitEnum> static public method cases ] {\n\n      - Parameters [0] {\n      }\n      - Return [ array ]\n    }\n  }\n\n  - Properties [1] {\n    Property [ public protected(set) readonly string $name ]\n  }\n\n  - Methods [0] {\n  }\n}\nstring(11) \"/** F%0oo */\"\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionExtension_ini_value.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionextension_ini_value() {
    let out = run_case(r#"<?php

ini_set('arg_separator.output', "f\0oo");
$r = new ReflectionExtension('core');
$str = (string)$r;
$index = strpos($str, 'Entry [ arg_separator.output');
$str = substr($str, $index);
$index = strpos($str, 'Entry', 1);
$str = substr($str, 0, $index);
echo $str . "\n";
var_dump( $r->getINIEntries()['arg_separator.output'] );

"#, &[], false);
    assert_format_bytes(&out, b"Entry [ arg_separator.output <ALL> ]\n      Current = 'f%0oo'\n      Default = '&'\n    }\n    \nstring(4) \"f%0oo\"\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionFunctionAbstract_doc_comment.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionfunctionabstract_doc_comment() {
    let out = run_case(r#"<?php

eval(<<<END
/** F\0oo */
function demo() {}

class Demo {
    /** B\0ar */
    public function demo() {}
}
END
);

$r = new ReflectionFunction('demo');
echo $r;
var_dump( $r->getDocComment() );

$r = new ReflectionMethod(Demo::class, 'demo');
echo $r;
var_dump( $r->getDocComment() );

"#, &[], false);
    assert_format_bytes(&out, b"/** F%0oo */\nFunction [ <user> function demo ] {\n  @@ %s(%d) : eval()'d code %d - %d\n}\nstring(11) \"/** F%0oo */\"\n/** B%0ar */\nMethod [ <user> public method demo ] {\n  @@ %s(%d) : eval()'d code %d - %d\n}\nstring(11) \"/** B%0ar */\"\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionFunctionAbstract_name.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionfunctionabstract_name() {
    let out = run_case(r#"<?php

$obj = new class {
    public function make(): Closure {
        return function () {};
    }
};

$r = new ReflectionFunction($obj->make());
echo $r;
var_dump( $r->getName() );

"#, &[], false);
    assert_format_bytes(&out, b"Closure [ <user> public method {closure:class@anonymous%0%s::make():%d} ] {\n  @@ %s %d - %d\n}\nstring(%d) \"{closure:class@anonymous%0%s::make():%d}\"\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionProperty_doc_comment.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionproperty_doc_comment() {
    let out = run_case(r#"<?php

eval(<<<END
class Demo {
    /** F\0oo */
    public \$prop;
}
END
);

$r = new ReflectionProperty(Demo::class, 'prop');
echo $r;
var_dump( $r->getDocComment() );

echo new ReflectionClass(Demo::class);

"#, &[], false);
    assert_format_bytes(&out, b"/** F%0oo */\nProperty [ public $prop = NULL ]\nstring(11) \"/** F%0oo */\"\nClass [ <user> class Demo ] {\n  @@ %s(%d) : eval()'d code %d-%d\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [1] {\n    /** F%0oo */\n    Property [ public $prop = NULL ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh22681/ReflectionProperty_dynamic_name.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22681_reflectionproperty_dynamic_name() {
    let out = run_case(r#"<?php

$obj = (object)["F\0oo" => true];
$r = new ReflectionProperty($obj, "F\0oo");
echo $r;
var_dump( $r->getDocComment() );

echo new ReflectionObject($obj);

"#, &[], false);
    assert_format_bytes(&out, b"Property [ <dynamic> public $F%0oo ]\nbool(false)\nObject of class [ <internal:Core> class stdClass ] {\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Dynamic properties [1] {\n    Property [ <dynamic> public $F%0oo ]\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh22683.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22683() {
    let out = run_case(r#"<?php

echo new ReflectionConstant('NAN');
echo new ReflectionConstant('INF');

class Demo {
    public const MY_NAN = NAN;
    public const MY_INF = INF;
    public const MY_FLOAT = 1.5;
    public const MY_WHOLE = 2.0;
}

echo new ReflectionClassConstant(Demo::class, 'MY_NAN');
echo new ReflectionClassConstant(Demo::class, 'MY_INF');
echo new ReflectionClassConstant(Demo::class, 'MY_FLOAT');
echo new ReflectionClassConstant(Demo::class, 'MY_WHOLE');

"#, &[], false);
    assert_bytes(&out, b"Constant [ <persistent> float NAN ] { NAN }\nConstant [ <persistent> float INF ] { INF }\nConstant [ public float MY_NAN ] { NAN }\nConstant [ public float MY_INF ] { INF }\nConstant [ public float MY_FLOAT ] { 1.5 }\nConstant [ public float MY_WHOLE ] { 2 }\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClassConstant_construct_class.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclassconstant_construct_class() {
    let out = run_case(r#"<?php

new ReflectionClassConstant("foo\0bar", "");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Class \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClassConstant->__construct('foo\\x00bar', '')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClassConstant_construct_constant.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclassconstant_construct_constant() {
    let out = run_case(r#"<?php

class Demo {}
new ReflectionClassConstant(Demo::class, "foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Constant Demo::foo%0bar does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClassConstant->__construct('Demo', 'foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClass_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclass_construct() {
    let out = run_case(r#"<?php

new ReflectionClass("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Class \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->__construct('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClass_getMethod.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclass_getmethod() {
    let out = run_case(r#"<?php

class Demo {}
$r = new ReflectionClass(Demo::class);
$r->getMethod("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Method Demo::foo%0bar() does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->getMethod('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClass_getProperty.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclass_getproperty() {
    let out = run_case(r#"<?php

class Demo {}
$r = new ReflectionClass(Demo::class);
$r->getProperty("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Property Demo::$foo%0bar does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->getProperty('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClass_getProperty_qualified_base.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclass_getproperty_qualified_base() {
    let out = run_case(r#"<?php

class Base {}
class Demo extends Base {}
$r = new ReflectionClass(Demo::class);
$r->getProperty("Base::foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Property Base::$foo%0bar does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->getProperty('Base::foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClass_getProperty_qualified_nobase.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclass_getproperty_qualified_nobase() {
    let out = run_case(r#"<?php

class Base {}
class Demo {}
$r = new ReflectionClass(Demo::class);
$r->getProperty("Base::foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Fully qualified property name Base::$foo%0bar does not specify a base class of Demo in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->getProperty('Base::foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClass_getStaticPropertyValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclass_getstaticpropertyvalue() {
    let out = run_case(r#"<?php

class Demo {}
$r = new ReflectionClass(Demo::class);
$r->getStaticPropertyValue("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Property Demo::$foo%0bar does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->getStaticPropertyValue('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClass_implementsInterface.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclass_implementsinterface() {
    let out = run_case(r#"<?php

class Demo {}
$r = new ReflectionClass(Demo::class);
$r->implementsInterface("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Interface \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->implementsInterface('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClass_isSubclassOf.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclass_issubclassof() {
    let out = run_case(r#"<?php

class Demo {}
$r = new ReflectionClass(Demo::class);
$r->isSubclassOf("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Class \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->isSubclassOf('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionClass_setStaticPropertyValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionclass_setstaticpropertyvalue() {
    let out = run_case(r#"<?php

class Demo {}
$r = new ReflectionClass(Demo::class);
$r->setStaticPropertyValue("foo\0bar", 123);

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Class Demo does not have a property named foo%0bar in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->setStaticPropertyValue('foo\\x00bar', 123)\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionConstant_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionconstant_construct() {
    let out = run_case(r#"<?php

new ReflectionConstant("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Constant \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionConstant->__construct('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionEnum_getCase.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionenum_getcase() {
    let out = run_case(r#"<?php

enum Demo {}
$r = new ReflectionEnum(Demo::class);
$r->getCase("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Case Demo::foo%0bar does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionEnum->getCase('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionExtension_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionextension_construct() {
    let out = run_case(r#"<?php

new ReflectionExtension("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Extension \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionExtension->__construct('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionFunction_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionfunction_construct() {
    let out = run_case(r#"<?php

new ReflectionFunction("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Function foo%0bar() does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionFunction->__construct('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionMethod_construct_class.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionmethod_construct_class() {
    let out = run_case(r#"<?php

new ReflectionMethod("foo\0bar", "");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Class \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionMethod->__construct('foo\\x00bar', '')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionMethod_construct_method.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionmethod_construct_method() {
    let out = run_case(r#"<?php

class Demo {}
new ReflectionMethod(Demo::class, "foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Method Demo::foo%0bar() does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionMethod->__construct('Demo', 'foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionMethod_create_method.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionmethod_create_method() {
    let out = run_case(r#"<?php

class Demo {}
ReflectionMethod::createFromMethodName("Demo::foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Method Demo::foo%0bar() does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionMethod::createFromMethodName('Demo::foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionParameter_construct_class.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionparameter_construct_class() {
    let out = run_case(r#"<?php

new ReflectionParameter(["foo\0bar", ""], 0);

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Class \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionParameter->__construct(Array, 0)\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionParameter_construct_method.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionparameter_construct_method() {
    let out = run_case(r#"<?php

class Demo {}
new ReflectionParameter([Demo::class, "foo\0bar"], 0);

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Method Demo::foo%0bar() does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionParameter->__construct(Array, 0)\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionParameter_construct_string.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionparameter_construct_string() {
    let out = run_case(r#"<?php

new ReflectionParameter("foo\0bar", 0);

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Function foo%0bar() does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionParameter->__construct('foo\\x00bar', 0)\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionProperty_construct_class.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionproperty_construct_class() {
    let out = run_case(r#"<?php

new ReflectionProperty("foo\0bar", "");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Class \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionProperty->__construct('foo\\x00bar', '')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionProperty_construct_property.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionproperty_construct_property() {
    let out = run_case(r#"<?php

class Demo {}
new ReflectionProperty(Demo::class, "foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Property Demo::$foo%0bar does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionProperty->__construct('Demo', 'foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionProperty_setRawValueWithoutLazyInitialization.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionproperty_setrawvaluewithoutlazyinitialization() {
    let out = run_case(r#"<?php

$o = (object)["foo\0bar" => "baz"];
$r = new ReflectionProperty($o, "foo\0bar");
$r->setRawValueWithoutLazyInitialization($o, 123);

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Can not use setRawValueWithoutLazyInitialization on dynamic property stdClass::$foo%0bar in %s:%d\nStack trace:\n#0 %s(%d): ReflectionProperty->setRawValueWithoutLazyInitialization(Object(stdClass), 123)\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionProperty_skipLazyInitialization.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionproperty_skiplazyinitialization() {
    let out = run_case(r#"<?php

$o = (object)["foo\0bar" => "baz"];
$r = new ReflectionProperty($o, "foo\0bar");
$r->skipLazyInitialization($o);

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Can not use skipLazyInitialization on dynamic property stdClass::$foo%0bar in %s:%d\nStack trace:\n#0 %s(%d): ReflectionProperty->skipLazyInitialization(Object(stdClass))\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/ReflectionZendExtension_construct.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflectionzendextension_construct() {
    let out = run_case(r#"<?php

new ReflectionZendExtension("foo\0bar");

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught ReflectionException: Zend Extension \"foo%0bar\" does not exist in %s:%d\nStack trace:\n#0 %s(%d): ReflectionZendExtension->__construct('foo\\x00bar')\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh22905/Reflection_getAttributes.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh22905_reflection_getattributes() {
    let out = run_case(r#"<?php

class Demo {}
$r = new ReflectionClass(Demo::class);
$r->getAttributes("foo\0bar", ReflectionAttribute::IS_INSTANCEOF);

"#, &[], true);
    assert_format_bytes(&out, b"Fatal error: Uncaught Error: Class \"foo%0bar\" not found in %s:%d\nStack trace:\n#0 %s(%d): ReflectionClass->getAttributes('foo\\x00bar', 2)\n#1 {main}\n  thrown in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/gh8080.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh8080() {
    let out = run_case(r#"<?php
class A {
    const LIST = [
        self::TEST => 'Test',
    ];
    private const TEST = 'test';
}

class B extends A {}

$r = new ReflectionClass(B::class);
var_dump(
    $r->getConstants(),
    $r->getConstant("LIST")
);
"#, &[], false);
    assert_bytes(&out, b"array(1) {\n  [\"LIST\"]=>\n  array(1) {\n    [\"test\"]=>\n    string(4) \"Test\"\n  }\n}\narray(1) {\n  [\"test\"]=>\n  string(4) \"Test\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh8444.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh8444() {
    let out = run_case(r#"<?php

enum Foo
{
    case Bar;
}

class Bar
{
    public Foo $enum = Foo::Bar;
    public $enumInArray = [Foo::Bar];
}

echo new \ReflectionProperty('Bar', 'enum'), "\n";
echo new \ReflectionProperty('Bar', 'enumInArray'), "\n";

echo new \ReflectionProperty(new Bar, 'enum'), "\n";
echo new \ReflectionProperty(new Bar, 'enumInArray'), "\n";

"#, &[], false);
    assert_bytes(&out, b"Property [ public Foo $enum = Foo::Bar ]\n\nProperty [ public $enumInArray = [Foo::Bar] ]\n\nProperty [ public Foo $enum = Foo::Bar ]\n\nProperty [ public $enumInArray = [Foo::Bar] ]\n");
}

/// Replays php-src `ext/reflection/tests/gh8982.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh8982() {
    let out = run_case(r#"<?php

#[Attribute(Attribute::TARGET_FUNCTION)]
class F
{
}

#[Attribute(Attribute::TARGET_METHOD)]
class M
{
}

class C
{
    #[F]
    #[M]
    public function m()
    {
    }
}

#[F]
#[M]
function f() {}

function test(string $attributeClass, $value) {
    try {
        var_dump((new ReflectionFunction($value))->getAttributes($attributeClass)[0]->newInstance());
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
}

$m = [new C(), 'm'](...);
$f = f(...);

test(F::class, $f);
test(M::class, $f);
test(F::class, $m);
test(M::class, $m);

"#, &[], false);
    assert_bytes(&out, b"object(F)#4 (0) {\n}\nAttribute \"M\" cannot target function (allowed targets: method)\nAttribute \"F\" cannot target method (allowed targets: function)\nobject(M)#4 (0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh9409.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh9409() {
    let out = run_case(r#"<?php

class A {
    private function privateMethod() {}
}

class C extends A {
    private function privateMethod() {}
}

echo (new ReflectionClass('A'))->getMethod('privateMethod');
echo (new ReflectionClass('C'))->getMethod('privateMethod');

"#, &[], false);
    assert_format_bytes(&out, b"Method [ <user> private method privateMethod ] {\n  @@ %s %d - %d\n}\nMethod [ <user> private method privateMethod ] {\n  @@ %s %d - %d\n}\n");
}

/// Replays php-src `ext/reflection/tests/gh9447.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh9447() {
    let out = run_case(r#"<?php

namespace App;

use SomewhereElse\Qux;

class Foo
{
    public function bar(
        $a = Bar::BAZ,
        $b = new Bar(),
        $c = new parent(),
        $d = new self(),
        $e = new namespace\Bar(),
        $f = new Qux(),
        $g = new namespace\Qux(),
        $i = new \Qux(),
    ) {}
}

$r = new \ReflectionMethod(Foo::class, 'bar');

foreach ($r->getParameters() as $p) {
    echo $p, "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Parameter #0 [ <optional> $a = \\App\\Bar::BAZ ]\nParameter #1 [ <optional> $b = new \\App\\Bar() ]\nParameter #2 [ <optional> $c = new parent() ]\nParameter #3 [ <optional> $d = new self() ]\nParameter #4 [ <optional> $e = new \\App\\Bar() ]\nParameter #5 [ <optional> $f = new \\SomewhereElse\\Qux() ]\nParameter #6 [ <optional> $g = new \\App\\Qux() ]\nParameter #7 [ <optional> $i = new \\Qux() ]\n");
}

/// Replays php-src `ext/reflection/tests/gh9470.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_gh9470() {
    let out = run_case(r#"<?php

class A
{
    public function publicMethod() {}
    protected function protectedMethod() {}
    private function privateMethod() {}
}
class B extends A {}

echo (string) new ReflectionMethod('B', 'publicMethod');
echo (string) new ReflectionMethod('B', 'protectedMethod');
echo (string) new ReflectionMethod('B', 'privateMethod');

$r = new ReflectionClass('B');
echo (string) $r->getMethod('publicMethod');
echo (string) $r->getMethod('protectedMethod');
echo (string) $r->getMethod('privateMethod');

"#, &[], false);
    assert_format_bytes(&out, b"Method [ <user, inherits A> public method publicMethod ] {\n  @@ %s 5 - 5\n}\nMethod [ <user, inherits A> protected method protectedMethod ] {\n  @@ %s 6 - 6\n}\nMethod [ <user, inherits A> private method privateMethod ] {\n  @@ %s 7 - 7\n}\nMethod [ <user, inherits A> public method publicMethod ] {\n  @@ %s 5 - 5\n}\nMethod [ <user, inherits A> protected method protectedMethod ] {\n  @@ %s 6 - 6\n}\nMethod [ <user, inherits A> private method privateMethod ] {\n  @@ %s 7 - 7\n}\n");
}

/// Replays php-src `ext/reflection/tests/internal_parameter_default_value/ReflectionParameter_getDefaultValueConstantName_Internal.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_internal_parameter_default_value_reflectionparameter_getdefaultvalueconstantname_internal() {
    let out = run_case(r#"<?php
$class = new ReflectionClass('DateTime');
$method = $class->getMethod('setTime');

foreach ($method->getParameters() as $parameter) {
    try {
        var_dump($parameter->getDefaultValueConstantName());
    } catch (ReflectionException $exception) {
        echo $exception->getMessage() . "\n";
    }
}

echo "----------\n";

$class = new ReflectionClass('DateTimeZone');
$method = $class->getMethod('getTransitions');

foreach ($method->getParameters() as $parameter) {
    try {
        var_dump($parameter->getDefaultValueConstantName());
    } catch (ReflectionException $exception) {
        echo $exception->getMessage() . "\n";
    }
}

echo "----------\n";

$class = new ReflectionClass('DateTimeZone');
$method = $class->getMethod('listIdentifiers');

foreach ($method->getParameters() as $parameter) {
    try {
        var_dump($parameter->getDefaultValueConstantName());
    } catch (ReflectionException $exception) {
        echo $exception->getMessage() . "\n";
    }
}

"#, &[], false);
    assert_bytes(&out, b"Internal error: Failed to retrieve the default value\nInternal error: Failed to retrieve the default value\nNULL\nNULL\n----------\nstring(11) \"PHP_INT_MIN\"\nNULL\n----------\nstring(17) \"DateTimeZone::ALL\"\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/internal_parameter_default_value/ReflectionParameter_getDefaultValue_Internal.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_internal_parameter_default_value_reflectionparameter_getdefaultvalue_internal() {
    let out = run_case(r#"<?php
$class = new ReflectionClass('DateTime');
$method = $class->getMethod('setTime');

foreach ($method->getParameters() as $k => $parameter) {
    try {
        var_dump($parameter->getDefaultValue());
    } catch (ReflectionException $exception) {
        echo $exception->getMessage() . "\n";
    }
}

echo "----------\n";

$class = new ReflectionClass('DateTimeZone');
$method = $class->getMethod('listIdentifiers');

foreach ($method->getParameters() as $parameter) {
    try {
        var_dump($parameter->getDefaultValue());
    } catch (ReflectionException $exception) {
        echo $exception->getMessage() . "\n";
    }
}

"#, &[], false);
    assert_bytes(&out, b"Internal error: Failed to retrieve the default value\nInternal error: Failed to retrieve the default value\nint(0)\nint(0)\n----------\nint(2047)\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/internal_parameter_default_value/ReflectionParameter_isDefaultValueAvailable_Internal.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_internal_parameter_default_value_reflectionparameter_isdefaultvalueavailable_internal() {
    let out = run_case(r#"<?php
$class = new ReflectionClass('DateTime');
$method = $class->getMethod('setTime');

foreach ($method->getParameters() as $parameter) {
    var_dump($parameter->isDefaultValueAvailable());
}

echo "----------\n";

$class = new ReflectionClass('DateTimeZone');
$method = $class->getMethod('listIdentifiers');

foreach ($method->getParameters() as $parameter) {
    var_dump($parameter->isDefaultValueAvailable());
}
"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\nbool(true)\nbool(true)\n----------\nbool(true)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/internal_parameter_default_value/ReflectionParameter_isDefaultValueConstant_Internal.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_internal_parameter_default_value_reflectionparameter_isdefaultvalueconstant_internal() {
    let out = run_case(r#"<?php
$class = new ReflectionClass('DateTime');
$method = $class->getMethod('setTime');

foreach ($method->getParameters() as $parameter) {
    try {
        var_dump($parameter->isDefaultValueConstant());
    } catch (ReflectionException $exception) {
        echo $exception->getMessage() . "\n";
    }
}

echo "----------\n";

$class = new ReflectionClass('DateTimeZone');
$method = $class->getMethod('listIdentifiers');

foreach ($method->getParameters() as $parameter) {
    try {
        var_dump($parameter->isDefaultValueConstant());
    } catch (ReflectionException $exception) {
        echo $exception->getMessage() . "\n";
    }
}
"#, &[], false);
    assert_bytes(&out, b"Internal error: Failed to retrieve the default value\nInternal error: Failed to retrieve the default value\nbool(false)\nbool(false)\n----------\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/internal_parameter_default_value/ReflectionParameter_toString_Internal.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_internal_parameter_default_value_reflectionparameter_tostring_internal() {
    let out = run_case(r#"<?php
$class = new ReflectionClass('DateTime');
$method = $class->getMethod('setTime');

foreach ($method->getParameters() as $k => $parameter) {
    echo $parameter . "\n";
}

echo "----------\n";

$class = new ReflectionClass('DateTimeZone');
$method = $class->getMethod('listIdentifiers');

foreach ($method->getParameters() as $parameter) {
    echo $parameter . "\n";
}
"#, &[], false);
    assert_bytes(&out, b"Parameter #0 [ <required> int $hour ]\nParameter #1 [ <required> int $minute ]\nParameter #2 [ <optional> int $second = 0 ]\nParameter #3 [ <optional> int $microsecond = 0 ]\n----------\nParameter #0 [ <optional> int $timezoneGroup = DateTimeZone::ALL ]\nParameter #1 [ <optional> ?string $countryCode = null ]\n");
}

/// Replays php-src `ext/reflection/tests/internal_parameter_default_value/check_all.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_internal_parameter_default_value_check_all() {
    let out = run_case(r#"<?php

function checkDefaults(ReflectionFunctionAbstract $rf) {
    foreach ($rf->getParameters() as $param) {
        if ($param->isDefaultValueAvailable()) {
            try {
                $param->getDefaultValue();
            } catch (Error $e) {
                echo "{$rf->getName()}: {$e->getMessage()}\n";
            }
        }
    }
}

foreach (get_defined_functions()["internal"] as $func) {
    $rf = new ReflectionFunction($func);
    checkDefaults($rf);
}

foreach (get_declared_classes() as $class) {
    $rc = new ReflectionClass($class);
    foreach ($rc->getMethods() as $method) {
        checkDefaults($method);
    }
}

echo '===DONE===
';"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Constant SUNFUNCS_RET_STRING is deprecated since 8.4, as date_sunrise() and date_sunset() were deprecated in 8.1 in %s on line %d\n\nDeprecated: Constant SUNFUNCS_RET_STRING is deprecated since 8.4, as date_sunrise() and date_sunset() were deprecated in 8.1 in %s on line %d\n===DONE===\n");
}

/// Replays php-src `ext/reflection/tests/internal_property_union_type.phpt`.
#[test]
    #[ignore = r#"requires php-src's test-only zend_test extension"#]
fn test_php_src_reflection_internal_property_union_type() {
    let out = run_case(r#"<?php
$rp = new ReflectionProperty(_ZendTestClass::class, 'classUnionProp');
$rt = $rp->getType();
echo $rt, "\n";
"#, &[], false);
    assert_bytes(&out, b"stdClass|Iterator|null\n");
}

/// Replays php-src `ext/reflection/tests/internal_static_property.phpt`.
#[test]
    #[ignore = r#"requires php-src's test-only zend_test extension"#]
fn test_php_src_reflection_internal_static_property() {
    let out = run_case(r#"<?php

$rp = new ReflectionProperty('_ZendTestClass', '_StaticProp');
$rp->setValue(new _ZendTestClass(), 42);
var_dump($rp->getValue());

"#, &[], false);
    assert_bytes(&out, b"int(42)\n");
}

/// Replays php-src `ext/reflection/tests/iterable_Reflection.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_iterable_reflection() {
    let out = run_case(r#"<?php

$function = function(iterable $arg): iterable {};

$paramType = (new ReflectionParameter($function, 0))->getType();
var_dump($paramType::class);
var_dump($paramType);
var_dump($paramType->getName());
var_dump((string) $paramType);
var_dump($paramType->isBuiltin());

$reflectionFunc = new ReflectionFunction($function);
$returnType = $reflectionFunc->getReturnType();
var_dump($returnType::class);
var_dump($returnType);
var_dump($returnType->getName());
var_dump((string) $returnType);
var_dump($returnType->isBuiltin());

class PropIterableTypeTest {
    public iterable $iterable;
    public ?iterable $nullableIterable;
    public array $control;
    public ?array $nullableControl;
}

$reflector = new ReflectionClass(PropIterableTypeTest::class);

[$property, $nullable, $control, $nullableControl] = $reflector->getProperties();
$iterableType = $property->getType();
var_dump($iterableType::class);
var_dump($iterableType);
var_dump($iterableType->getName());
var_dump((string) $iterableType);
var_dump($iterableType->isBuiltin());

$nullableIterableType = $nullable->getType();
var_dump($nullableIterableType::class);
var_dump($nullableIterableType);
var_dump($nullableIterableType->getName());
var_dump((string) $nullableIterableType);
var_dump($nullableIterableType->isBuiltin());

$controlType = $control->getType();
var_dump($controlType::class);
var_dump($controlType);
var_dump($controlType->getName());
var_dump((string) $controlType);
var_dump($controlType->isBuiltin());

$nullableControlType = $nullableControl->getType();
var_dump($nullableControlType::class);
var_dump($nullableControlType);
var_dump($nullableControlType->getName());
var_dump((string) $nullableControlType);
var_dump($nullableControlType->isBuiltin());

"#, &[], false);
    assert_format_bytes(&out, b"string(19) \"ReflectionNamedType\"\nobject(ReflectionNamedType)#%d (0) {\n}\nstring(8) \"iterable\"\nstring(8) \"iterable\"\nbool(true)\nstring(19) \"ReflectionNamedType\"\nobject(ReflectionNamedType)#%d (0) {\n}\nstring(8) \"iterable\"\nstring(8) \"iterable\"\nbool(true)\nstring(19) \"ReflectionNamedType\"\nobject(ReflectionNamedType)#%d (0) {\n}\nstring(8) \"iterable\"\nstring(8) \"iterable\"\nbool(true)\nstring(19) \"ReflectionNamedType\"\nobject(ReflectionNamedType)#%d (0) {\n}\nstring(8) \"iterable\"\nstring(9) \"?iterable\"\nbool(true)\nstring(19) \"ReflectionNamedType\"\nobject(ReflectionNamedType)#%d (0) {\n}\nstring(5) \"array\"\nstring(5) \"array\"\nbool(true)\nstring(19) \"ReflectionNamedType\"\nobject(ReflectionNamedType)#%d (0) {\n}\nstring(5) \"array\"\nstring(6) \"?array\"\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/new_in_attributes.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_new_in_attributes() {
    let out = run_case(r#"<?php

#[Attribute]
class MyAttribute {
    public function __construct(public $x, public $y) {}
}

#[MyAttribute(null, new stdClass)]
class Test1 {
}

$rc = new ReflectionClass(Test1::class);
$ra = $rc->getAttributes()[0];
$args1 = $ra->getArguments();
$obj1 = $ra->newInstance();
var_dump($args1, $obj1);

// Check that we get fresh instances each time:
$args2 = $ra->getArguments();
$obj2 = $ra->newInstance();
var_dump($args1[1] !== $args2[1]);
var_dump($obj1->y !== $obj2->y);

// Check that named args work:
#[MyAttribute(y: new stdClass, x: null)]
class Test2 {
}

$rc = new ReflectionClass(Test2::class);
$ra = $rc->getAttributes()[0];
$args = $ra->getArguments();
$obj = $ra->newInstance();
var_dump($args, $obj);

"#, &[], false);
    assert_format_bytes(&out, b"array(2) {\n  [0]=>\n  NULL\n  [1]=>\n  object(stdClass)#%d (0) {\n  }\n}\nobject(MyAttribute)#%d (2) {\n  [\"x\"]=>\n  NULL\n  [\"y\"]=>\n  object(stdClass)#%d (0) {\n  }\n}\nbool(true)\nbool(true)\narray(2) {\n  [\"y\"]=>\n  object(stdClass)#%d (0) {\n  }\n  [\"x\"]=>\n  NULL\n}\nobject(MyAttribute)#%d (2) {\n  [\"x\"]=>\n  NULL\n  [\"y\"]=>\n  object(stdClass)#%d (0) {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/new_in_constexpr.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_new_in_constexpr() {
    let out = run_case(r#"<?php

function test1() {
    static $x = new stdClass;
    return $x;
}

$rf = new ReflectionFunction('test1');
var_dump($rf->getStaticVariables());
test1();

$s = $rf->getStaticVariables();
var_dump($s['x'] === test1());

function test2($x = new stdClass) {
    return $x;
}

$rf = new ReflectionFunction('test2');
$rp = $rf->getParameters()[0];
// Parameter default should *not* be the same.
var_dump($rp->getDefaultValue() !== test2());

"#, &[], false);
    assert_bytes(&out, b"array(1) {\n  [\"x\"]=>\n  NULL\n}\nbool(true)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/parameters_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_parameters_001() {
    let out = run_case(r#"<?php

class Test {
    function func($x, $y = NULL){
    }
}


$f = new ReflectionMethod('Test', 'func');
var_dump($f->getNumberOfParameters());
var_dump($f->getNumberOfRequiredParameters());

$p = new ReflectionParameter(array('Test', 'func'), 'x');
var_dump($p->isOptional());

$p = new ReflectionParameter(array('Test', 'func'), 'y');
var_dump($p->isOptional());

try {
    $p = new ReflectionParameter(array('Test', 'func'), 'z');
    var_dump($p->isOptional());
} catch (Exception $e) {
    var_dump($e->getMessage());
}
try {
    $p = new ReflectionParameter(array('Test', 'func'), -1);
    var_dump($p->isOptional());
} catch (\ValueError $e) {
    var_dump($e->getMessage());
}

"#, &[], false);
    assert_bytes(&out, b"int(2)\nint(1)\nbool(false)\nbool(true)\nstring(54) \"The parameter specified by its name could not be found\"\nstring(91) \"ReflectionParameter::__construct(): Argument #2 ($param) must be greater than or equal to 0\"\n");
}

/// Replays php-src `ext/reflection/tests/parameters_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_parameters_002() {
    let out = run_case(r######"<?php

function test($nix, Array $ar, &$ref, stdClass $std,
    NonExistingClass $na, stdClass &$opt = NULL, $def = "FooBar")
{
}

class test
{
    function method($nix, Array $ar, &$ref, stdClass $std,
        NonExistingClass $na, ?stdClass $opt = NULL, $def = "FooBar")
    {
    }
}

function check_params_decl_func($r, $f)
{
    $c = $r->$f();
    $sep = $c instanceof ReflectionMethod ? $c->class . '::' : '';
    echo $f . ': ' . ($c ? $sep . $c->name : 'NULL') . "()\n";
}

function check_params_decl_class($r, $f)
{
    $c = $r->$f();
    echo $f . ': ' . ($c ? $c->name : 'NULL') . "\n";
}

function check_params_func($r, $f)
{
    echo $f . ': ';
    $v = $r->$f();
    var_dump($v);
}

function check_params($r)
{
    echo "#####" . ($r instanceof ReflectionMethod ? $r->class . '::' : '') . $r->name . "()#####\n";
    $i = 0;
    foreach($r->getParameters() as $p)
    {
        echo "===" . $i . "===\n";
        $i++;
        check_params_func($p, 'getName');
        check_params_func($p, 'isPassedByReference');
        try
        {
            check_params_decl_class($p, 'getClass');
        }
        catch(ReflectionException $e)
        {
            echo $e->getMessage() . "\n";
        }
        check_params_decl_class($p, 'getDeclaringClass');
//		check_params_decl_func($p, 'getDeclaringFunction');
        check_params_func($p, 'isArray');
        check_params_func($p, 'allowsNull');
        check_params_func($p, 'isOptional');
        check_params_func($p, 'isDefaultValueAvailable');
        if ($p->isOptional())
        {
            check_params_func($p, 'getDefaultValue');
        }
    }
}

check_params(new ReflectionFunction('test'));

check_params(ReflectionMethod::createFromMethodName('test::method'));

"######, &[], false);
    assert_format_bytes(&out, b"Deprecated: test(): Implicitly marking parameter $opt as nullable is deprecated, the explicit nullable type must be used instead in %s on line %d\n#####test()#####\n===0===\ngetName: string(3) \"nix\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: NULL\ngetDeclaringClass: NULL\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(true)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===1===\ngetName: string(2) \"ar\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: NULL\ngetDeclaringClass: NULL\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(true)\nallowsNull: bool(false)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===2===\ngetName: string(3) \"ref\"\nisPassedByReference: bool(true)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: NULL\ngetDeclaringClass: NULL\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(true)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===3===\ngetName: string(3) \"std\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: stdClass\ngetDeclaringClass: NULL\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(false)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===4===\ngetName: string(2) \"na\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nClass \"NonExistingClass\" does not exist\ngetDeclaringClass: NULL\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(false)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===5===\ngetName: string(3) \"opt\"\nisPassedByReference: bool(true)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: stdClass\ngetDeclaringClass: NULL\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(true)\nisOptional: bool(true)\nisDefaultValueAvailable: bool(true)\ngetDefaultValue: NULL\n===6===\ngetName: string(3) \"def\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: NULL\ngetDeclaringClass: NULL\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(true)\nisOptional: bool(true)\nisDefaultValueAvailable: bool(true)\ngetDefaultValue: string(6) \"FooBar\"\n#####test::method()#####\n===0===\ngetName: string(3) \"nix\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: NULL\ngetDeclaringClass: test\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(true)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===1===\ngetName: string(2) \"ar\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: NULL\ngetDeclaringClass: test\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(true)\nallowsNull: bool(false)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===2===\ngetName: string(3) \"ref\"\nisPassedByReference: bool(true)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: NULL\ngetDeclaringClass: test\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(true)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===3===\ngetName: string(3) \"std\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: stdClass\ngetDeclaringClass: test\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(false)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===4===\ngetName: string(2) \"na\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nClass \"NonExistingClass\" does not exist\ngetDeclaringClass: test\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(false)\nisOptional: bool(false)\nisDefaultValueAvailable: bool(false)\n===5===\ngetName: string(3) \"opt\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: stdClass\ngetDeclaringClass: test\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(true)\nisOptional: bool(true)\nisDefaultValueAvailable: bool(true)\ngetDefaultValue: NULL\n===6===\ngetName: string(3) \"def\"\nisPassedByReference: bool(false)\n\nDeprecated: Method ReflectionParameter::getClass() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\ngetClass: NULL\ngetDeclaringClass: test\nisArray: \nDeprecated: Method ReflectionParameter::isArray() is deprecated since 8.0, use ReflectionParameter::getType() instead in %s on line %d\nbool(false)\nallowsNull: bool(true)\nisOptional: bool(true)\nisDefaultValueAvailable: bool(true)\ngetDefaultValue: string(6) \"FooBar\"\n");
}

/// Replays php-src `ext/reflection/tests/property_exists.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_exists() {
    let out = run_case(r#"<?php

#[AllowDynamicProperties]
class A
{
    public    $a = 1;
    protected $b = 2;
    private   $c = 3;

    public    $empty;
    public    $init = 1;

    function __toString()
    {
        return 'obj(' . get_class($this) . ')';
    }

    static function test($oc, $props)
    {
        echo '===' . __CLASS__ . "===\n";
        foreach($props as $p2) {
            echo $oc, '::$' , $p2, "\n";
            var_dump(property_exists($oc, $p2));
        }
    }
}

class B extends A
{
    private   $c = 4;

    static function test($oc, $props)
    {
        echo '===' . __CLASS__ . "===\n";
        foreach($props as $p2) {
            echo $oc, '::$' , $p2, "\n";
            var_dump(property_exists($oc, $p2));
        }
    }
}

class C extends B
{
    private   $d = 5;

    static function test($oc, $props)
    {
        echo '===' . __CLASS__ . "===\n";
        foreach($props as $p2) {
            echo $oc, '::$' , $p2, "\n";
            var_dump(property_exists($oc, $p2));
        }
    }
}

$oA = new A;
$oA->e = 6;

$oC = new C;

$pc = array($oA, 'A', 'B', 'C', $oC);
$pr = array('a', 'b', 'c', 'd', 'e');

foreach($pc as $p1) {
    if (is_object($p1)) {
        $p1->test($p1, $pr);
    } else {
        $r = new ReflectionMethod($p1, 'test');
        $r->invoke(NULL, $p1, $pr);
    }
    echo "===GLOBAL===\n";
    foreach($pr as $p2) {
        echo $p1, '::$' , $p2, "\n";
        var_dump(property_exists($p1, $p2));
    }
}

echo "===PROBLEMS===\n";
try {
    var_dump(property_exists(NULL, 'empty'));
} catch (\TypeError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
try {
    var_dump(property_exists(25,'empty'));
} catch (\TypeError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
var_dump(property_exists('',''));
var_dump(property_exists('A',''));
var_dump(property_exists('A','123'));
var_dump(property_exists('A','init'));
var_dump(property_exists('A','empty'));
var_dump(property_exists(new A, ''));
var_dump(property_exists(new A, '123'));
var_dump(property_exists(new A, 'init'));
var_dump(property_exists(new A, 'empty'));
"#, &[], false);
    assert_bytes(&out, b"===A===\nobj(A)::$a\nbool(true)\nobj(A)::$b\nbool(true)\nobj(A)::$c\nbool(true)\nobj(A)::$d\nbool(false)\nobj(A)::$e\nbool(true)\n===GLOBAL===\nobj(A)::$a\nbool(true)\nobj(A)::$b\nbool(true)\nobj(A)::$c\nbool(true)\nobj(A)::$d\nbool(false)\nobj(A)::$e\nbool(true)\n===A===\nA::$a\nbool(true)\nA::$b\nbool(true)\nA::$c\nbool(true)\nA::$d\nbool(false)\nA::$e\nbool(false)\n===GLOBAL===\nA::$a\nbool(true)\nA::$b\nbool(true)\nA::$c\nbool(true)\nA::$d\nbool(false)\nA::$e\nbool(false)\n===B===\nB::$a\nbool(true)\nB::$b\nbool(true)\nB::$c\nbool(true)\nB::$d\nbool(false)\nB::$e\nbool(false)\n===GLOBAL===\nB::$a\nbool(true)\nB::$b\nbool(true)\nB::$c\nbool(true)\nB::$d\nbool(false)\nB::$e\nbool(false)\n===C===\nC::$a\nbool(true)\nC::$b\nbool(true)\nC::$c\nbool(false)\nC::$d\nbool(true)\nC::$e\nbool(false)\n===GLOBAL===\nC::$a\nbool(true)\nC::$b\nbool(true)\nC::$c\nbool(false)\nC::$d\nbool(true)\nC::$e\nbool(false)\n===C===\nobj(C)::$a\nbool(true)\nobj(C)::$b\nbool(true)\nobj(C)::$c\nbool(false)\nobj(C)::$d\nbool(true)\nobj(C)::$e\nbool(false)\n===GLOBAL===\nobj(C)::$a\nbool(true)\nobj(C)::$b\nbool(true)\nobj(C)::$c\nbool(false)\nobj(C)::$d\nbool(true)\nobj(C)::$e\nbool(false)\n===PROBLEMS===\nproperty_exists(): Argument #1 ($object_or_class) must be of type object|string, null given\nproperty_exists(): Argument #1 ($object_or_class) must be of type object|string, int given\nbool(false)\nbool(false)\nbool(false)\nbool(true)\nbool(true)\nbool(false)\nbool(false)\nbool(true)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/ReflectionClass_getMethods.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_reflectionclass_getmethods() {
    let out = run_case(r#"<?php

class Test {
    public $a { get {} set {} }
}

var_dump((new ReflectionClass(Test::class))->getMethods());

"#, &[], false);
    assert_bytes(&out, b"array(0) {\n}\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/ReflectionProperty_getHook_inheritance.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_reflectionproperty_gethook_inheritance() {
    let out = run_case(r#"<?php

class A {
    public $foo {
        get {
            return 'A::$foo::get';
        }
        set {
            echo "A::\$foo::set\n";
        }
    }
}

class B extends A {
    public $foo {
        get {
            return 'B::$foo';
        }
    }
}

$a = new A();
$b = new B();

echo ((new ReflectionProperty(A::class, 'foo'))->getHook(PropertyHookType::Get)->invoke($a)), "\n";
echo ((new ReflectionProperty(A::class, 'foo'))->getHook(PropertyHookType::Get)->invoke($b)), "\n";
echo ((new ReflectionProperty(B::class, 'foo'))->getHook(PropertyHookType::Get)->invoke($b)), "\n";

((new ReflectionProperty(A::class, 'foo'))->getHook(PropertyHookType::Set)->invoke($a, null));
((new ReflectionProperty(A::class, 'foo'))->getHook(PropertyHookType::Set)->invoke($b, null));
((new ReflectionProperty(B::class, 'foo'))->getHook(PropertyHookType::Set)->invoke($b, null));

"#, &[], false);
    assert_bytes(&out, b"A::$foo::get\nA::$foo::get\nB::$foo\nA::$foo::set\nA::$foo::set\nA::$foo::set\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/ReflectionProperty_getHooks.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_reflectionproperty_gethooks() {
    let out = run_case(r#"<?php

class Test {
    public $prop1;
    public $prop2 { get {} set {} }
    public $prop3 { get {} }
    public $prop4 { set {} }
}

for ($i = 1; $i <= 4; $i++) {
  $rp = new ReflectionProperty(Test::class, 'prop' . $i);
  var_dump($rp->hasHooks());
  var_dump($rp->getHooks());
}

"#, &[], false);
    assert_bytes(&out, b"bool(false)\narray(0) {\n}\nbool(true)\narray(2) {\n  [\"get\"]=>\n  object(ReflectionMethod)#1 (2) {\n    [\"name\"]=>\n    string(11) \"$prop2::get\"\n    [\"class\"]=>\n    string(4) \"Test\"\n  }\n  [\"set\"]=>\n  object(ReflectionMethod)#3 (2) {\n    [\"name\"]=>\n    string(11) \"$prop2::set\"\n    [\"class\"]=>\n    string(4) \"Test\"\n  }\n}\nbool(true)\narray(1) {\n  [\"get\"]=>\n  object(ReflectionMethod)#2 (2) {\n    [\"name\"]=>\n    string(11) \"$prop3::get\"\n    [\"class\"]=>\n    string(4) \"Test\"\n  }\n}\nbool(true)\narray(1) {\n  [\"set\"]=>\n  object(ReflectionMethod)#3 (2) {\n    [\"name\"]=>\n    string(11) \"$prop4::set\"\n    [\"class\"]=>\n    string(4) \"Test\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/ReflectionProperty_getSetRawValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_reflectionproperty_getsetrawvalue() {
    let out = run_case(r#"<?php

class Test {
    public $publicProp {
        get {
            echo __FUNCTION__, "\n";
            return $this->publicProp;
        }
        set {
            echo __FUNCTION__, "\n";
            $field = $value;
        }
    }
    public $privateProp {
        get {
            echo __FUNCTION__, "\n";
            return $this->privateProp;
        }
        set {
            echo __FUNCTION__, "\n";
            $field = $value;
        }
    }
    public $virtualProp {
        get {
            echo __FUNCTION__, "\n";
            return 42;
        }
        set {
            echo __FUNCTION__, "\n";
        }
    }
    private $plainProp;

    public function __get($name) {
        echo __FUNCTION__, "\n";
        return 42;
    }
}

class Unguarded {
    private $plainProp;
}

function test($class, $prop) {
    $propertyReflection = (new ReflectionProperty($class, $prop));
    $object = new $class();
    try {
        $propertyReflection->setRawValue($object, 42);
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
    try {
        var_dump($propertyReflection->getRawValue($object));
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
}

test(Test::class, 'publicProp');
test(Test::class, 'privateProp');
test(Test::class, 'virtualProp');
test(Test::class, 'plainProp');
test(Unguarded::class, 'plainProp');

"#, &[], false);
    assert_bytes(&out, b"int(42)\nint(42)\nMust not write to virtual property Test::$virtualProp\nMust not read from virtual property Test::$virtualProp\nint(42)\nint(42)\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/ReflectionProperty_getSetValue.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_reflectionproperty_getsetvalue() {
    let out = run_case(r#"<?php

class Test {
    public $a {
        get {
            echo "Get called\n";
            return 'Foo';
        }
        set {
            echo "Set called with value $value\n";
        }
    }
}

$propertyReflection = (new ReflectionProperty(Test::class, 'a'));

$test = new Test();
var_dump($propertyReflection->getValue($test));
$propertyReflection->setValue($test, 'Baz');

"#, &[], false);
    assert_bytes(&out, b"Get called\nstring(3) \"Foo\"\nSet called with value Baz\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/ReflectionProperty_isInitialized.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_reflectionproperty_isinitialized() {
    let out = run_case(r#"<?php

class Test {
    // Plain
    public $p1;
    public string $p2;
    // Virtual
    public $v1 { get => throw new Exception(); }
    public $v2 { set { throw new Exception(); } }
    // Backed
    public $b1 { get => throw new Exception($this->b1); }
    public string $b2 { get => throw new Exception($this->b2); }
    public $b3 { set => throw new Exception(); }
    public string $b4 { set => throw new Exception(); }
}

$test = new Test();
$rc = new ReflectionClass(Test::class);
foreach ($rc->getProperties() as $rp) {
    echo $rp->getName(), "\n";
    var_dump($rp->isInitialized($test));
    try {
        $rp->setRawValue($test, 42);
    } catch (Error $e) {}
    var_dump($rp->isInitialized($test));
}

"#, &[], false);
    assert_bytes(&out, b"p1\nbool(true)\nbool(true)\np2\nbool(false)\nbool(true)\nv1\nbool(true)\nbool(true)\nv2\nbool(true)\nbool(true)\nb1\nbool(true)\nbool(true)\nb2\nbool(false)\nbool(true)\nb3\nbool(true)\nbool(true)\nb4\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/basics.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_basics() {
    let out = run_case(r#"<?php

class Test {
    public $prop1;
    public $prop2 { get {} set {} }
    public $prop3 {
        get { echo "get\n"; }
        set { echo "set($value)\n"; }
    }
    public $prop5 { get { echo "get\n"; } }
    public $prop6 { set { echo "set($value)\n"; } }
}
abstract class Test2 {
    abstract public $prop4 { get; set; }
}

function dumpFlags(ReflectionProperty $rp) {
    $modifiers = $rp->getModifiers();
    echo "Abstract: ";
    echo $rp->isAbstract() ? "true" : "false";
    echo " ";
    echo $modifiers & ReflectionProperty::IS_ABSTRACT ? "true" : "false";
    echo "\n";
}

$test = new Test;

$rp1 = new ReflectionProperty(Test::class, 'prop1');
var_dump($rp1->hasHook(PropertyHookType::Get));
var_dump($rp1->getHook(PropertyHookType::Get));
var_dump($rp1->hasHook(PropertyHookType::Set));
var_dump($rp1->getHook(PropertyHookType::Set));
dumpFlags($rp1);
echo "\n";

$rp2 = new ReflectionProperty(Test::class, 'prop2');
var_dump($rp2->hasHook(PropertyHookType::Get));
var_dump($g = $rp2->getHook(PropertyHookType::Get));
var_dump($rp2->hasHook(PropertyHookType::Set));
var_dump($s = $rp2->getHook(PropertyHookType::Set));
var_dump($g->invoke($test));
try {
    $s->invoke($test, 42);
} catch (ReflectionException $e) {
    echo $e->getMessage(), "\n";
}
$s->invoke($test, 42);
var_dump($test->prop2);
dumpFlags($rp2);
echo "\n";

$rp3 = new ReflectionProperty(Test::class, 'prop3');
var_dump($rp3->hasHook(PropertyHookType::Get));
var_dump($g = $rp3->getHook(PropertyHookType::Get));
var_dump($rp3->hasHook(PropertyHookType::Set));
var_dump($s = $rp3->getHook(PropertyHookType::Set));
$g->invoke($test);
$s->invoke($test, 42);
dumpFlags($rp3);
echo "\n";

$rp4 = new ReflectionProperty(Test2::class, 'prop4');
dumpFlags($rp4);
echo "\n";

$rp5 = new ReflectionProperty(Test::class, 'prop5');
var_dump($rp5->hasHook(PropertyHookType::Get));
var_dump($rp5->hasHook(PropertyHookType::Set));
echo "\n";

$rp6 = new ReflectionProperty(Test::class, 'prop6');
var_dump($rp6->hasHook(PropertyHookType::Get));
var_dump($rp6->hasHook(PropertyHookType::Set));
echo "\n";

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nNULL\nbool(false)\nNULL\nAbstract: false false\n\nbool(true)\nobject(ReflectionMethod)#6 (2) {\n  [\"name\"]=>\n  string(11) \"$prop2::get\"\n  [\"class\"]=>\n  string(4) \"Test\"\n}\nbool(true)\nobject(ReflectionMethod)#7 (2) {\n  [\"name\"]=>\n  string(11) \"$prop2::set\"\n  [\"class\"]=>\n  string(4) \"Test\"\n}\nNULL\nNULL\nAbstract: false false\n\nbool(true)\nobject(ReflectionMethod)#9 (2) {\n  [\"name\"]=>\n  string(11) \"$prop3::get\"\n  [\"class\"]=>\n  string(4) \"Test\"\n}\nbool(true)\nobject(ReflectionMethod)#6 (2) {\n  [\"name\"]=>\n  string(11) \"$prop3::set\"\n  [\"class\"]=>\n  string(4) \"Test\"\n}\nget\nset(42)\nAbstract: false false\n\nAbstract: true true\n\nbool(true)\nbool(false)\n\nbool(false)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/bug_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_bug_001() {
    let out = run_case(r#"<?php

class A {
    public $a;
}

$a = new A();
$b = new A();
$b->dyn = 1;

$prop = new ReflectionProperty($b, 'dyn');
var_dump($prop->getRawValue($a));
$prop->setRawValue($a, 1);

"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: Creation of dynamic property A::$dyn is deprecated in %s on line %d\n\nWarning: Undefined property: A::$dyn in %s on line %d\nNULL\n\nDeprecated: Creation of dynamic property A::$dyn is deprecated in %s on line %d\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/gh15718.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_gh15718() {
    let out = run_case(r#"<?php

#[\AllowDynamicProperties]
class MyDynamicClass {

}

class NonDynamicClass {

}

$cases = [ MyDynamicClass::class, stdClass::class, NonDynamicClass::class ];

foreach ( $cases as $c ) {
    echo "$c:" . PHP_EOL;
    $obj = new $c();
    $obj->prop = 'foo';
    $prop = new ReflectionProperty($obj, 'prop');
    var_dump( $prop->getHooks() );
    var_dump( $prop->getHook( PropertyHookType::Get ) );
    var_dump( $prop->getHook( PropertyHookType::Set ) );
    echo PHP_EOL;
}

"#, &[], false);
    assert_format_bytes(&out, b"MyDynamicClass:\narray(0) {\n}\nNULL\nNULL\n\nstdClass:\narray(0) {\n}\nNULL\nNULL\n\nNonDynamicClass:\n\nDeprecated: Creation of dynamic property NonDynamicClass::$prop is deprecated in %sgh15718.php on line %d\narray(0) {\n}\nNULL\nNULL\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/gh17713.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_gh17713() {
    let out = run_case(r##"<?php

#[AllowDynamicProperties]
class Base {
    public $publicProp = 'Base::$publicProp';
    private $privateProp = 'Base::$privateProp';
    public $hookedProp {
        get {
            echo __METHOD__, "\n";
            return $this->hookedProp;
        }
        set {
            echo __METHOD__, "\n";
            $this->hookedProp = $value;
        }
    }
    public $virtualProp {
        get {
            echo __METHOD__, "\n";
            return __METHOD__;
        }
        set {
            echo __METHOD__, "\n";
        }
    }
}

class Test extends Base {
    public $publicProp {
        get {
            echo __FUNCTION__, "\n";
            return $this->publicProp;
        }
        set {
            echo __FUNCTION__, "\n";
            $this->publicProp = $value;
        }
    }
    private $privateProp = 'Test::$privateProp' {
        get {
            echo __FUNCTION__, "\n";
            return $this->privateProp;
        }
        set {
            echo __FUNCTION__, "\n";
            $this->privateProp = $value;
        }
    }
    public $dynamicProp {
        get {
            echo __FUNCTION__, "\n";
            return $this->dynamicProp;
        }
        set {
            echo __FUNCTION__, "\n";
            $this->dynamicProp = $value;
        }
    }
    public $hookedProp {
        get {
            echo __METHOD__, "\n";
            return $this->hookedProp;
        }
        set {
            echo __METHOD__, "\n";
            $this->hookedProp = $value;
        }
    }
    public $virtualProp {
        get {
            echo __METHOD__, "\n";
            return $this->virtualProp;
        }
        set {
            echo __METHOD__, "\n";
            $this->virtualProp = $value;
        }
    }
    public static $changedProp = 'Test::$changedProp';
}

function test($scope, $class, $prop) {
    printf(
        "# Accessing %s->%s from scope %s\n",
        $class,
        $prop,
        is_object($scope) ? get_class($scope) : $scope,
    );

    $propertyReflection = new ReflectionProperty($scope, $prop);
    $object = new $class();
    try {
        $propertyReflection->setRawValue($object, 42);
    } catch (Throwable $e) {
        echo $e->getMessage(), "\n";
    }
    try {
        var_dump($propertyReflection->getRawValue($object));
    } catch (Throwable $e) {
        echo $e->getMessage(), "\n";
    }

    try {
        $propertyReflection->setRawValueWithoutLazyInitialization($object, 43);
    } catch (Throwable $e) {
        echo $e->getMessage(), "\n";
    }
    try {
        var_dump($propertyReflection->getRawValue($object));
    } catch (Throwable $e) {
        echo $e->getMessage(), "\n";
    }
    if ($prop === 'privateProp') {
        printf(
            "# Accessing %s->%s again from scope %s\n",
            $class,
            $prop,
            $class,
        );
        $propertyReflection = new ReflectionProperty($class, $prop);
        var_dump($propertyReflection->getRawValue($object));
    }
}

test(Base::class, Test::class, 'publicProp');
test(Base::class, Test::class, 'privateProp');
test(Base::class, Test::class, 'hookedProp');
test(Base::class, Test::class, 'virtualProp');
test(Base::class, Base::class, 'virtualProp');

$scope = new Base();
$scope->dynamicProp = 'Base::$dynamicProp';
$scope->changedProp = 'Base::$dynamicProp';

test($scope, Test::class, 'dynamicProp');
test($scope, Test::class, 'changedProp');

"##, &[], false);
    assert_bytes(&out, b"# Accessing Test->publicProp from scope Base\nint(42)\nint(43)\n# Accessing Test->privateProp from scope Base\nint(42)\nint(43)\n# Accessing Test->privateProp again from scope Test\nstring(18) \"Test::$privateProp\"\n# Accessing Test->hookedProp from scope Base\nint(42)\nint(43)\n# Accessing Test->virtualProp from scope Base\nint(42)\nint(43)\n# Accessing Base->virtualProp from scope Base\nMust not write to virtual property Base::$virtualProp\nMust not read from virtual property Base::$virtualProp\nCan not use setRawValueWithoutLazyInitialization on virtual property Base::$virtualProp\nMust not read from virtual property Base::$virtualProp\n# Accessing Test->dynamicProp from scope Base\nint(42)\nint(43)\n# Accessing Test->changedProp from scope Base\nMay not use setRawValue on static properties\nMay not use getRawValue on static properties\nCan not use setRawValueWithoutLazyInitialization on static property Test::$changedProp\nMay not use getRawValue on static properties\n");
}

/// Replays php-src `ext/reflection/tests/property_hooks/hook_guard.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_property_hooks_hook_guard() {
    let out = run_case(r#"<?php

class A {
    public $prop;
}

class B extends A {
    public $prop {
        get {
            echo __FUNCTION__, "\n";
            return parent::$prop::get();
        }
        set {
            echo __FUNCTION__, "\n";
            parent::$prop::set($value);
        }
    }
}

$b = new B();
(new ReflectionProperty(B::class, 'prop'))->getHook(PropertyHookType::Set)->invoke($b, 43);
var_dump((new ReflectionProperty(B::class, 'prop'))->getHook(PropertyHookType::Get)->invoke($b));

"#, &[], false);
    assert_bytes(&out, b"$prop::set\n$prop::get\nint(43)\n");
}

/// Replays php-src `ext/reflection/tests/readonly_class.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_readonly_class() {
    let out = run_case(r#"<?php

class Foo {
}

readonly class Bar {
}

$foo = new ReflectionClass(Foo::class);
var_dump($foo->isReadOnly());
var_dump(($foo->getModifiers() & ReflectionClass::IS_READONLY) != 0);

$bar = new ReflectionClass(Bar::class);
var_dump($bar->isReadOnly());
var_dump(($bar->getModifiers() & ReflectionClass::IS_READONLY) != 0);

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\nbool(true)\nbool(true)\n");
}

/// Replays php-src `ext/reflection/tests/readonly_properties.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_readonly_properties() {
    let out = run_case(r#"<?php

class Test {
    public int $rw;
    public readonly int $ro;
}

$rp = new ReflectionProperty(Test::class, 'rw');
var_dump($rp->isReadOnly());
var_dump(($rp->getModifiers() & ReflectionProperty::IS_READONLY) != 0);

$rp = new ReflectionProperty(Test::class, 'ro');
var_dump($rp->isReadOnly());
var_dump(($rp->getModifiers() & ReflectionProperty::IS_READONLY) != 0);

$rp = new ReflectionProperty(Test::class, 'ro');
echo $rp;

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(false)\nbool(true)\nbool(true)\nProperty [ public protected(set) readonly int $ro ]\n");
}

/// Replays php-src `ext/reflection/tests/reflectionclass_for_traits.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_reflectionclass_for_traits() {
    let out = run_case(r#"<?php

trait T {}

$r = new ReflectionClass('T');
var_dump(Reflection::getModifierNames($r->getModifiers()));
var_dump($r->isAbstract());
var_dump($r->isInstantiable());
var_dump($r->isCloneable());

"#, &[], false);
    assert_bytes(&out, b"array(0) {\n}\nbool(false)\nbool(false)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/request38992.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_request38992() {
    let out = run_case(r#"<?php
class MyClass
{
    public static function doSomething()
    {
        echo "Did it!\n";
    }
}

$r = new ReflectionMethod('MyClass', 'doSomething');
try {
    $r->invoke('WTF?');
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    $r->invokeArgs('WTF?', array());
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
"#, &[], false);
    assert_bytes(&out, b"ReflectionMethod::invoke(): Argument #1 ($object) must be of type ?object, string given\nReflectionMethod::invokeArgs(): Argument #1 ($object) must be of type ?object, string given\n");
}

/// Replays php-src `ext/reflection/tests/static_properties_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_static_properties_002() {
    let out = run_case(r#"<?php

class base {
    static protected $prop = 2;

    static function show() {
        echo __METHOD__ . '(' . self::$prop . ")\n";
    }

    static function inc() {
        base::$prop++;
        echo __METHOD__ . "()\n";
    }
}

class derived extends base {
    static public $prop = 2;

    static function show() {
        echo __METHOD__ . '(' . self::$prop . ")\n";
    }

    static function inc() {
        derived::$prop++;
        echo __METHOD__ . "()\n";
    }
}

base::show();
derived::show();

base::inc();

base::show();
derived::show();

derived::inc();

base::show();
derived::show();

$r = new ReflectionClass('derived');
echo 'Number of properties: '. count($r->getStaticProperties()) . "\n";

echo "Done\n";
"#, &[], false);
    assert_bytes(&out, b"base::show(2)\nderived::show(2)\nbase::inc()\nbase::show(3)\nderived::show(2)\nderived::inc()\nbase::show(3)\nderived::show(3)\nNumber of properties: 1\nDone\n");
}

/// Replays php-src `ext/reflection/tests/static_properties_with_typed_class_constants1.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_static_properties_with_typed_class_constants1() {
    let out = run_case(r#"<?php

class Foo {
    const int CONST1 = C;

    public int $prop1 = Foo::CONST1;
}

define("C", "bar");

$foo = new ReflectionClass(Foo::class);

try {
    $foo->getStaticProperties();
} catch (TypeError $e) {
    echo $e->getMessage() . "\n";
}

"#, &[], false);
    assert_bytes(&out, b"Cannot assign string to class constant Foo::CONST1 of type int\n");
}

/// Replays php-src `ext/reflection/tests/static_type.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_static_type() {
    let out = run_case(r#"<?php

class A {
    public function test(): static {
        return new static;
    }
}

$rm = new ReflectionMethod(A::class, 'test');
$rt = $rm->getReturnType();
var_dump($rt->isBuiltin());
var_dump($rt->getName());
var_dump((string) $rt);

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nstring(6) \"static\"\nstring(6) \"static\"\n");
}

/// Replays php-src `ext/reflection/tests/traits001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_traits001() {
    let out = run_case(r#"<?php
trait Foo {
    public function someMethod() { }
}

class Bar {
    use Foo;

    public function someOtherMethod() { }
}

$rFoo = new ReflectionClass('Foo');
$rBar = new ReflectionClass('Bar');

var_dump($rFoo->isTrait());
var_dump($rBar->isTrait());
echo $rFoo;
echo $rBar;
"#, &[], false);
    assert_format_bytes(&out, b"bool(true)\nbool(false)\nTrait [ <user> trait Foo ] {\n  @@ %straits001.php 2-4\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [1] {\n    Method [ <user> public method someMethod ] {\n      @@ %straits001.php 3 - 3\n    }\n  }\n}\nClass [ <user> class Bar ] {\n  @@ %straits001.php 6-10\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [2] {\n    Method [ <user> public method someOtherMethod ] {\n      @@ %straits001.php 9 - 9\n    }\n\n    Method [ <user> public method someMethod ] {\n      @@ %straits001.php 3 - 3\n    }\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/traits002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_traits002() {
    let out = run_case(r#"<?php

abstract class foo {
}

trait bar {

}

echo new ReflectionClass('foo'), "\n";
echo new ReflectionClass('bar'), "\n";

"#, &[], false);
    assert_format_bytes(&out, b"Class [ <user> abstract class foo ] {\n  @@ %s 3-4\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n\nTrait [ <user> trait bar ] {\n  @@ %s 6-8\n\n  - Constants [0] {\n  }\n\n  - Static properties [0] {\n  }\n\n  - Static methods [0] {\n  }\n\n  - Properties [0] {\n  }\n\n  - Methods [0] {\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/traits003.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_traits003() {
    let out = run_case(r#"<?php

abstract class foo {
}

trait bar {

}

final class baz {

}

$x = new ReflectionClass('foo');
var_dump($x->isTrait());

$x = new ReflectionClass('bar');
var_dump($x->isTrait());

$x = new ReflectionClass('baz');
var_dump($x->isTrait());

"#, &[], false);
    assert_bytes(&out, b"bool(false)\nbool(true)\nbool(false)\n");
}

/// Replays php-src `ext/reflection/tests/traits004.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_traits004() {
    let out = run_case(r#"<?php
trait T1 { }
trait T2 { }

class C1 { }
class C2 { use T1; }
class C3 { use T1; use T2; }

$classes  = ['C1', 'C2', 'C3'];
foreach ($classes as $c) {
    echo "class $c:\n";
    $r = new ReflectionClass($c);
    var_dump($r->getTraitNames());
    var_dump($r->getTraits());
    echo "\n";
}
"#, &[], false);
    assert_bytes(&out, b"class C1:\narray(0) {\n}\narray(0) {\n}\n\nclass C2:\narray(1) {\n  [0]=>\n  string(2) \"T1\"\n}\narray(1) {\n  [\"T1\"]=>\n  object(ReflectionClass)#1 (1) {\n    [\"name\"]=>\n    string(2) \"T1\"\n  }\n}\n\nclass C3:\narray(2) {\n  [0]=>\n  string(2) \"T1\"\n  [1]=>\n  string(2) \"T2\"\n}\narray(2) {\n  [\"T1\"]=>\n  object(ReflectionClass)#2 (1) {\n    [\"name\"]=>\n    string(2) \"T1\"\n  }\n  [\"T2\"]=>\n  object(ReflectionClass)#3 (1) {\n    [\"name\"]=>\n    string(2) \"T2\"\n  }\n}\n");
}

/// Replays php-src `ext/reflection/tests/traits005.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_traits005() {
    let out = run_case(r#"<?php
trait T1 { function m1() { } function m2() { } }

class C1 { }
class C2 { use T1; }
class C3 { use T1 { m1 as a1; } }
class C4 { use T1 { m1 as a1; m2 as a2; } }

$classes  = ['C1', 'C2', 'C3', 'C4'];
foreach ($classes as $c) {
    echo "class $c:\n";
    $r = new ReflectionClass($c);
    var_dump($r->getTraitAliases());
    echo "\n";
}
"#, &[], false);
    assert_bytes(&out, b"class C1:\narray(0) {\n}\n\nclass C2:\narray(0) {\n}\n\nclass C3:\narray(1) {\n  [\"a1\"]=>\n  string(6) \"T1::m1\"\n}\n\nclass C4:\narray(2) {\n  [\"a1\"]=>\n  string(6) \"T1::m1\"\n  [\"a2\"]=>\n  string(6) \"T1::m2\"\n}\n");
}

/// Replays php-src `ext/reflection/tests/types/ReflectionType_001.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_reflectiontype_001() {
    let out = run_case(r#"<?php
function foo(stdClass $a, array $b, callable $c, string $f, bool $g, int $h, float $i, NotExisting $j, stdClass $d = null, $e = null) { }

function bar(): stdClass { return new stdClass; }

class c extends stdClass {
  function bar(self $x): int { return 1; }
  function pbar(parent $x): int { return 1; }
  function factory(): self { return new c; }
  function pfactory(): parent { return new stdClass; }
}

$closure = function (Test $a): Test { return $a; };

echo "*** functions\n";

foreach ([
  new ReflectionFunction('foo'),
  new ReflectionFunction($closure),
] as $idx => $rf) {
  foreach ($rf->getParameters() as $idx2 => $rp) {
    echo "** Function $idx - Parameter $idx2\n";
    var_dump($rp->hasType());
    $ra = $rp->getType();
    if ($ra) {
      var_dump($ra->allowsNull());
      var_dump($ra->isBuiltin());
      var_dump($ra->getName());
    }
  }
}

echo "\n*** methods\n";

foreach ([
  new ReflectionMethod('SplObserver', 'update'),
  new ReflectionMethod('c', 'bar'),
  new ReflectionMethod('c', 'pbar'),
  new ReflectionMethod($closure, '__invoke'),
] as $idx => $rm) {
  foreach ($rm->getParameters() as $idx2 => $rp) {
    echo "** Method $idx - parameter $idx2\n";
    var_dump($rp->hasType());
    $ra = $rp->getType();
    if ($ra) {
      var_dump($ra->allowsNull());
      var_dump($ra->isBuiltin());
      var_dump($ra->getName());
    }
  }
}

echo "\n*** return types\n";

foreach ([
  new ReflectionMethod('SplObserver', 'update'),
  new ReflectionFunction('bar'),
  new ReflectionMethod('c', 'bar'),
  new ReflectionMethod('c', 'factory'),
  new ReflectionMethod('c', 'pfactory'),
  new ReflectionFunction($closure),
  new ReflectionMethod($closure, '__invoke'),
] as $idx => $rf) {
  echo "** Function/method return type $idx\n";
  var_dump($rf->hasReturnType());
  $ra = $rf->getReturnType();
  if ($ra) {
    var_dump($ra->allowsNull());
    var_dump($ra->isBuiltin());
    var_dump($ra->getName());
  }
}

echo "\n*** property types\n";

class PropTypeTest {
    public int $int;
    public string $string;
    public array $arr;
    public stdClass $std;
    public OtherThing $other;
    public $mixed;
}

$reflector = new ReflectionClass(PropTypeTest::class);

foreach ($reflector->getProperties() as $name => $property) {
    if ($property->hasType()) {
        printf("public %s $%s;\n",
            $property->getType()->getName(), $property->getName());
    } else printf("public $%s;\n", $property->getName());
}

echo "*** resolved property types\n";
$obj = new PropTypeTest;
$obj->std = new stdClass;
$r = (new ReflectionProperty($obj, 'std'))->getType();
var_dump($r->getName());
"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: foo(): Implicitly marking parameter $d as nullable is deprecated, the explicit nullable type must be used instead in %s on line %d\n*** functions\n** Function 0 - Parameter 0\nbool(true)\nbool(false)\nbool(false)\nstring(8) \"stdClass\"\n** Function 0 - Parameter 1\nbool(true)\nbool(false)\nbool(true)\nstring(5) \"array\"\n** Function 0 - Parameter 2\nbool(true)\nbool(false)\nbool(true)\nstring(8) \"callable\"\n** Function 0 - Parameter 3\nbool(true)\nbool(false)\nbool(true)\nstring(6) \"string\"\n** Function 0 - Parameter 4\nbool(true)\nbool(false)\nbool(true)\nstring(4) \"bool\"\n** Function 0 - Parameter 5\nbool(true)\nbool(false)\nbool(true)\nstring(3) \"int\"\n** Function 0 - Parameter 6\nbool(true)\nbool(false)\nbool(true)\nstring(5) \"float\"\n** Function 0 - Parameter 7\nbool(true)\nbool(false)\nbool(false)\nstring(11) \"NotExisting\"\n** Function 0 - Parameter 8\nbool(true)\nbool(true)\nbool(false)\nstring(8) \"stdClass\"\n** Function 0 - Parameter 9\nbool(false)\n** Function 1 - Parameter 0\nbool(true)\nbool(false)\nbool(false)\nstring(4) \"Test\"\n\n*** methods\n** Method 0 - parameter 0\nbool(true)\nbool(false)\nbool(false)\nstring(10) \"SplSubject\"\n** Method 1 - parameter 0\nbool(true)\nbool(false)\nbool(false)\nstring(1) \"c\"\n** Method 2 - parameter 0\nbool(true)\nbool(false)\nbool(false)\nstring(8) \"stdClass\"\n** Method 3 - parameter 0\nbool(true)\nbool(false)\nbool(false)\nstring(4) \"Test\"\n\n*** return types\n** Function/method return type 0\nbool(false)\n** Function/method return type 1\nbool(true)\nbool(false)\nbool(false)\nstring(8) \"stdClass\"\n** Function/method return type 2\nbool(true)\nbool(false)\nbool(true)\nstring(3) \"int\"\n** Function/method return type 3\nbool(true)\nbool(false)\nbool(false)\nstring(1) \"c\"\n** Function/method return type 4\nbool(true)\nbool(false)\nbool(false)\nstring(8) \"stdClass\"\n** Function/method return type 5\nbool(true)\nbool(false)\nbool(false)\nstring(4) \"Test\"\n** Function/method return type 6\nbool(true)\nbool(false)\nbool(false)\nstring(4) \"Test\"\n\n*** property types\npublic int $int;\npublic string $string;\npublic array $arr;\npublic stdClass $std;\npublic OtherThing $other;\npublic $mixed;\n*** resolved property types\nstring(8) \"stdClass\"\n");
}

/// Replays php-src `ext/reflection/tests/types/ReflectionType_002.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_reflectiontype_002() {
    let out = run_case(r#"<?php

$closure = function(Test $x): Test2 { return new Test2($x); };
$rm = new ReflectionMethod($closure, '__invoke');
$rp = $rm->getParameters()[0];
$rt = $rp->getType();
$rrt = $rm->getReturnType();
unset($rm, $rp);
var_dump($rt->getName(), $rrt->getName());
"#, &[], false);
    assert_bytes(&out, b"string(4) \"Test\"\nstring(5) \"Test2\"\n");
}

/// Replays php-src `ext/reflection/tests/types/ReflectionType_possible_types.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_reflectiontype_possible_types() {
    let out = run_case(r#"<?php

$functions = [
    function(): void {},
    function(): int {},
    function(): float {},
    function(): string {},
    function(): bool {},
    function(): array {},
    function(): callable {},
    function(): null {},
    function(): false {},
    function(): true {},
    function(): StdClass {}
];

foreach ($functions as $function) {
    $reflectionFunc = new ReflectionFunction($function);
    $returnType = $reflectionFunc->getReturnType();
    var_dump($returnType->getName());
}
"#, &[], false);
    assert_bytes(&out, b"string(4) \"void\"\nstring(3) \"int\"\nstring(5) \"float\"\nstring(6) \"string\"\nstring(4) \"bool\"\nstring(5) \"array\"\nstring(8) \"callable\"\nstring(4) \"null\"\nstring(5) \"false\"\nstring(4) \"true\"\nstring(8) \"StdClass\"\n");
}

/// Replays php-src `ext/reflection/tests/types/bug80190.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_bug80190() {
    let out = run_case(r#"<?php

class C
{
    public function a(): self
    {
    }

    public function b(): stdClass|self
    {
    }

    public function c(): static
    {
    }

    public function d(): stdClass|static
    {
    }
}

foreach ((new ReflectionClass(C::class))->getMethods() as $method) {
    print $method->getDeclaringClass()->getName() . '::' . $method->getName() . '()' . PHP_EOL;
    print '    $method->getReturnType() returns ' . get_class($method->getReturnType()) . PHP_EOL;
    print '    $method->getReturnType()->__toString() returns ' . $method->getReturnType() . PHP_EOL;

    if ($method->getReturnType() instanceof ReflectionUnionType) {
        print '    $method->getReturnType()->getTypes() returns an array with ' . count($method->getReturnType()->getTypes()) . ' element(s)' . PHP_EOL;

        print '    type(s) in union: ';
        
        $types = [];

        foreach ($method->getReturnType()->getTypes() as $type) {
            $types[] = get_class($type) . "($type)";
        }
        
        print join(', ', $types) . PHP_EOL;
    }

    print PHP_EOL;
}

"#, &[], false);
    assert_bytes(&out, b"C::a()\n    $method->getReturnType() returns ReflectionNamedType\n    $method->getReturnType()->__toString() returns C\n\nC::b()\n    $method->getReturnType() returns ReflectionUnionType\n    $method->getReturnType()->__toString() returns stdClass|C\n    $method->getReturnType()->getTypes() returns an array with 2 element(s)\n    type(s) in union: ReflectionNamedType(stdClass), ReflectionNamedType(C)\n\nC::c()\n    $method->getReturnType() returns ReflectionNamedType\n    $method->getReturnType()->__toString() returns static\n\nC::d()\n    $method->getReturnType() returns ReflectionUnionType\n    $method->getReturnType()->__toString() returns stdClass|static\n    $method->getReturnType()->getTypes() returns an array with 2 element(s)\n    type(s) in union: ReflectionNamedType(stdClass), ReflectionNamedType(static)\n");
}

/// Replays php-src `ext/reflection/tests/types/dnf_types.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_dnf_types() {
    let out = run_case(r#"<?php

function dumpType(ReflectionType $rt, int $indent = 0) {
    $str_indent = str_repeat(' ', 2 * $indent);
    echo $str_indent . "Type $rt is " . $rt::class . ":\n";
    foreach ($rt->getTypes() as $type) {
        if ($type instanceof ReflectionNamedType) {
            echo $str_indent . "  Name: " . $type->getName() . "\n";
            echo $str_indent . "  String: " . (string) $type . "\n";
            echo $str_indent . "  Allows Null: " . json_encode($type->allowsNull()) . "\n";
        } else {
            dumpType($type, $indent+1);
        }
    }
}

function test1(): (X&Y)|(Z&Traversable)|Countable { }

class Test {
    public (X&Y)|Countable $prop;
}

dumpType((new ReflectionFunction('test1'))->getReturnType());

$rc = new ReflectionClass(Test::class);
$rp = $rc->getProperty('prop');
dumpType($rp->getType());

/* Force CE resolution of the property type */

interface y {}
class x implements Y, Countable {
    public function count(): int { return 0; }
}
$test = new Test;
$test->prop = new x;

$rp = $rc->getProperty('prop');
dumpType($rp->getType());

"#, &[], false);
    assert_bytes(&out, b"Type (X&Y)|(Z&Traversable)|Countable is ReflectionUnionType:\n  Type X&Y is ReflectionIntersectionType:\n    Name: X\n    String: X\n    Allows Null: false\n    Name: Y\n    String: Y\n    Allows Null: false\n  Type Z&Traversable is ReflectionIntersectionType:\n    Name: Z\n    String: Z\n    Allows Null: false\n    Name: Traversable\n    String: Traversable\n    Allows Null: false\n  Name: Countable\n  String: Countable\n  Allows Null: false\nType (X&Y)|Countable is ReflectionUnionType:\n  Type X&Y is ReflectionIntersectionType:\n    Name: X\n    String: X\n    Allows Null: false\n    Name: Y\n    String: Y\n    Allows Null: false\n  Name: Countable\n  String: Countable\n  Allows Null: false\nType (X&Y)|Countable is ReflectionUnionType:\n  Type X&Y is ReflectionIntersectionType:\n    Name: X\n    String: X\n    Allows Null: false\n    Name: Y\n    String: Y\n    Allows Null: false\n  Name: Countable\n  String: Countable\n  Allows Null: false\n");
}

/// Replays php-src `ext/reflection/tests/types/dnf_types_with_null.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_dnf_types_with_null() {
    let out = run_case(r#"<?php

function dumpType(ReflectionType $rt, int $indent = 0) {
    $str_indent = str_repeat(' ', 2 * $indent);
    echo $str_indent . "Type $rt is " . $rt::class . ":\n";
    echo $str_indent . "Allows Null: " . json_encode($rt->allowsNull()) . "\n";
    foreach ($rt->getTypes() as $type) {
        if ($type instanceof ReflectionNamedType) {
            echo $str_indent . "  Name: " . $type->getName() . "\n";
            echo $str_indent . "  String: " . (string) $type . "\n";
        } else {
            dumpType($type, $indent+1);
        }
    }
}

function test1(): (X&Y)|(Z&Traversable)|null { }

class Test {
    public (X&Y)|null $prop;
}

dumpType((new ReflectionFunction('test1'))->getReturnType());

$rc = new ReflectionClass(Test::class);
$rp = $rc->getProperty('prop');
dumpType($rp->getType());

/* Force CE resolution of the property type */

interface y {}
class x implements Y, Countable {
    public function count(): int { return 0; }
}
$test = new Test;
$test->prop = new x;

$rp = $rc->getProperty('prop');
dumpType($rp->getType());

"#, &[], false);
    assert_bytes(&out, b"Type (X&Y)|(Z&Traversable)|null is ReflectionUnionType:\nAllows Null: true\n  Type X&Y is ReflectionIntersectionType:\n  Allows Null: false\n    Name: X\n    String: X\n    Name: Y\n    String: Y\n  Type Z&Traversable is ReflectionIntersectionType:\n  Allows Null: false\n    Name: Z\n    String: Z\n    Name: Traversable\n    String: Traversable\n  Name: null\n  String: null\nType (X&Y)|null is ReflectionUnionType:\nAllows Null: true\n  Type X&Y is ReflectionIntersectionType:\n  Allows Null: false\n    Name: X\n    String: X\n    Name: Y\n    String: Y\n  Name: null\n  String: null\nType (X&Y)|null is ReflectionUnionType:\nAllows Null: true\n  Type X&Y is ReflectionIntersectionType:\n  Allows Null: false\n    Name: X\n    String: X\n    Name: Y\n    String: Y\n  Name: null\n  String: null\n");
}

/// Replays php-src `ext/reflection/tests/types/intersection_types.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_intersection_types() {
    let out = run_case(r#"<?php

function dumpType(ReflectionIntersectionType $rt) {
    echo "Type $rt:\n";
    echo "Allows null: " . json_encode($rt->allowsNull()) . "\n";
    foreach ($rt->getTypes() as $type) {
        echo "  Name: " . $type->getName() . "\n";
        echo "  String: " . (string) $type . "\n";
        echo "  Allows Null: " . json_encode($type->allowsNull()) . "\n";
    }
}

function test1(): X&Y&Z&Traversable&Countable { }

class Test {
    public X&Y&Countable $prop;
}

dumpType((new ReflectionFunction('test1'))->getReturnType());

$rc = new ReflectionClass(Test::class);
$rp = $rc->getProperty('prop');
dumpType($rp->getType());

/* Force CE resolution of the property type */

interface y {}
class x implements Y, Countable {
    public function count(): int { return 0; }
}
$test = new Test;
$test->prop = new x;

$rp = $rc->getProperty('prop');
dumpType($rp->getType());

"#, &[], false);
    assert_bytes(&out, b"Type X&Y&Z&Traversable&Countable:\nAllows null: false\n  Name: X\n  String: X\n  Allows Null: false\n  Name: Y\n  String: Y\n  Allows Null: false\n  Name: Z\n  String: Z\n  Allows Null: false\n  Name: Traversable\n  String: Traversable\n  Allows Null: false\n  Name: Countable\n  String: Countable\n  Allows Null: false\nType X&Y&Countable:\nAllows null: false\n  Name: X\n  String: X\n  Allows Null: false\n  Name: Y\n  String: Y\n  Allows Null: false\n  Name: Countable\n  String: Countable\n  Allows Null: false\nType X&Y&Countable:\nAllows null: false\n  Name: X\n  String: X\n  Allows Null: false\n  Name: Y\n  String: Y\n  Allows Null: false\n  Name: Countable\n  String: Countable\n  Allows Null: false\n");
}

/// Replays php-src `ext/reflection/tests/types/mixed_type.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_mixed_type() {
    let out = run_case(r#"<?php
class A
{
    public mixed $a;

    public function test(mixed ...$a): mixed {}
}

$a = new A();

$object = new ReflectionObject($a);
$method = new ReflectionMethod($a, "test");

var_dump($object->getProperty("a")->getType()->getName());
var_dump($method->getParameters()[0]->getType()->getName());
var_dump($method->getReturnType()->getName());

var_dump((string) $object->getProperty("a")->getType());
var_dump((string) $method->getParameters()[0]->getType());
var_dump((string) $method->getReturnType());

"#, &[], false);
    assert_bytes(&out, b"string(5) \"mixed\"\nstring(5) \"mixed\"\nstring(5) \"mixed\"\nstring(5) \"mixed\"\nstring(5) \"mixed\"\nstring(5) \"mixed\"\n");
}

/// Replays php-src `ext/reflection/tests/types/pure_intersection_type_implicitly_nullable.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_pure_intersection_type_implicitly_nullable() {
    let out = run_case(r#"<?php

function dumpType(ReflectionType $rt, int $indent = 0) {
    $str_indent = str_repeat(' ', 2 * $indent);
    echo $str_indent . "Type $rt is " . $rt::class . ":\n";
    echo $str_indent . "Allows Null: " . json_encode($rt->allowsNull()) . "\n";
    foreach ($rt->getTypes() as $type) {
        if ($type instanceof ReflectionNamedType) {
            echo $str_indent . "  Name: " . $type->getName() . "\n";
            echo $str_indent . "  String: " . (string) $type . "\n";
        } else {
            dumpType($type, $indent+1);
        }
    }
}

function foo(X&Y $foo = null) {
    var_dump($foo);
}

dumpType((new ReflectionFunction('foo'))->getParameters()[0]->getType());

"#, &[], false);
    assert_format_bytes(&out, b"Deprecated: foo(): Implicitly marking parameter $foo as nullable is deprecated, the explicit nullable type must be used instead in %s on line %d\nType (X&Y)|null is ReflectionUnionType:\nAllows Null: true\n  Type X&Y is ReflectionIntersectionType:\n  Allows Null: false\n    Name: X\n    String: X\n    Name: Y\n    String: Y\n  Name: null\n  String: null\n");
}

/// Replays php-src `ext/reflection/tests/types/union_types.phpt`.
#[test]
    #[ignore = "reflection php-src parity pending (elephc-gg6b)"]
fn test_php_src_reflection_types_union_types() {
    let out = run_case(r#"<?php

function dumpType(ReflectionUnionType $rt) {
    echo "Type $rt:\n";
    echo "Allows null: " . ($rt->allowsNull() ? "true" : "false") . "\n";
    foreach ($rt->getTypes() as $type) {
        echo "  Name: " . $type->getName() . "\n";
        echo "  String: " . (string) $type . "\n";
        echo "  Allows Null: " . ($type->allowsNull() ? "true" : "false") . "\n";
    }
}

function dumpBCType(ReflectionNamedType $rt) {
    echo "Type $rt:\n";
    echo "  Name: " . $rt->getName() . "\n";
    echo "  String: " . (string) $rt . "\n";
    echo "  Allows Null: " . ($rt->allowsNull() ? "true" : "false") . "\n";
}

function test1(): X|Y|int|float|false|null { }
function test2(): X|iterable|bool { }
function test3(): null|false { }
function test4(): ?false { }
function test5(): X|iterable|true { }
function test6(): null|true { }
function test7(): ?true { }

class Test {
    public X|Y|int $prop;
}

dumpType((new ReflectionFunction('test1'))->getReturnType());
dumpType((new ReflectionFunction('test2'))->getReturnType());
dumpBCType((new ReflectionFunction('test3'))->getReturnType());
dumpBCType((new ReflectionFunction('test4'))->getReturnType());
dumpType((new ReflectionFunction('test5'))->getReturnType());
dumpBCType((new ReflectionFunction('test6'))->getReturnType());
dumpBCType((new ReflectionFunction('test7'))->getReturnType());

$rc = new ReflectionClass(Test::class);
$rp = $rc->getProperty('prop');
dumpType($rp->getType());

/* Force CE resolution of the property type */

class x {}
$test = new Test;
$test->prop = new x;

$rp = $rc->getProperty('prop');
dumpType($rp->getType());

class y {}
$test->prop = new y;

$rp = $rc->getProperty('prop');
dumpType($rp->getType());

"#, &[], false);
    assert_bytes(&out, b"Type X|Y|int|float|false|null:\nAllows null: true\n  Name: X\n  String: X\n  Allows Null: false\n  Name: Y\n  String: Y\n  Allows Null: false\n  Name: int\n  String: int\n  Allows Null: false\n  Name: float\n  String: float\n  Allows Null: false\n  Name: false\n  String: false\n  Allows Null: false\n  Name: null\n  String: null\n  Allows Null: true\nType X|Traversable|array|bool:\nAllows null: false\n  Name: X\n  String: X\n  Allows Null: false\n  Name: Traversable\n  String: Traversable\n  Allows Null: false\n  Name: array\n  String: array\n  Allows Null: false\n  Name: bool\n  String: bool\n  Allows Null: false\nType ?false:\n  Name: false\n  String: ?false\n  Allows Null: true\nType ?false:\n  Name: false\n  String: ?false\n  Allows Null: true\nType X|Traversable|array|true:\nAllows null: false\n  Name: X\n  String: X\n  Allows Null: false\n  Name: Traversable\n  String: Traversable\n  Allows Null: false\n  Name: array\n  String: array\n  Allows Null: false\n  Name: true\n  String: true\n  Allows Null: false\nType ?true:\n  Name: true\n  String: ?true\n  Allows Null: true\nType ?true:\n  Name: true\n  String: ?true\n  Allows Null: true\nType X|Y|int:\nAllows null: false\n  Name: X\n  String: X\n  Allows Null: false\n  Name: Y\n  String: Y\n  Allows Null: false\n  Name: int\n  String: int\n  Allows Null: false\nType X|Y|int:\nAllows null: false\n  Name: X\n  String: X\n  Allows Null: false\n  Name: Y\n  String: Y\n  Allows Null: false\n  Name: int\n  String: int\n  Allows Null: false\nType X|Y|int:\nAllows null: false\n  Name: X\n  String: X\n  Allows Null: false\n  Name: Y\n  String: Y\n  Allows Null: false\n  Name: int\n  String: int\n  Allows Null: false\n");
}
