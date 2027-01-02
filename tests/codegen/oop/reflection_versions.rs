//! Purpose:
//! The Reflection classes, methods and constants each `--php-version` profile offers.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The expected surface follows `ext/reflection/php_reflection.stub.php` of each php-src branch.

use crate::support::*;
use elephc::php_version::PhpVersion;

/// What a program sees of the members PHP added one minor after another.
const SURFACE: &str = r##"<?php
$members = [
    'ReflectionFunction' => ['isStatic', 'getClosureUsedVariables', 'isAnonymous'],
    'ReflectionMethod' => ['isStatic', 'hasPrototype', 'createFromMethodName'],
    'ReflectionClass' => ['isEnum', 'isReadOnly', 'newLazyGhost'],
    'ReflectionProperty' => ['isReadOnly', 'getHooks', 'getMangledName'],
    'ReflectionClassConstant' => ['isFinal', 'getType', 'isDeprecated'],
];
foreach ($members as $class => $names) {
    $reflector = new ReflectionClass($class);
    foreach ($names as $name) echo $reflector->hasMethod($name) ? 1 : 0;
}
$constants = (new ReflectionClass('ReflectionProperty'))->getConstants();
echo ' ', isset($constants['IS_READONLY']) ? 1 : 0, isset($constants['IS_VIRTUAL']) ? 1 : 0;
$attribute = new ReflectionClass('ReflectionAttribute');
echo ' ', $attribute->hasProperty('name') ? 1 : 0, $attribute->implementsInterface('Reflector') ? 1 : 0;
foreach (['ReflectionEnum', 'ReflectionFiber', 'ReflectionConstant', 'PropertyHookType'] as $class) {
    try {
        echo ' ', (new ReflectionClass($class))->isFinal() ? 'final' : 'open';
    } catch (ReflectionException $e) {
        echo 'none';
    }
}
"##;

/// Every profile lists the members its PHP has and no later one.
#[test]
fn test_reflection_surface_follows_the_php_version() {
    for (version, expected) in [
        (PhpVersion::Php80, "000100000000000 00 00 none none none none"),
        (PhpVersion::Php81, "110100100100100 10 01 open final none none"),
        (PhpVersion::Php82, "111110110100100 10 01 open final none none"),
        (PhpVersion::Php83, "111111110100110 10 01 open final none none"),
        (PhpVersion::Php84, "111111111110111 11 11 open final final open"),
        (PhpVersion::Php85, "111111111111111 11 11 open final open open"),
    ] {
        assert_eq!(compile_and_run_with_php_version(SURFACE, version), expected, "{version:?}");
    }
}

/// A program for an older PHP may declare a class PHP added later, as polyfills do.
#[test]
fn test_older_profile_leaves_later_reflection_names_to_the_program() {
    let source = r##"<?php
class ReflectionConstant { public function hi() { return 'mine'; } }
echo (new ReflectionConstant)->hi(), (new ReflectionClass('ReflectionConstant'))->isUserDefined() ? ' user' : ' internal', "\n";
try {
    (new ReflectionProperty('Exception', 'message'))->getHooks();
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
"##;
    assert_eq!(
        compile_and_run_with_php_version(source, PhpVersion::Php82),
        "mine user\nCall to undefined method ReflectionProperty::getHooks()\n"
    );
}

/// The reflectors that stay work without the members that were removed.
#[test]
fn test_reflectors_of_the_oldest_profile_still_work() {
    let source = r##"<?php
#[Attribute] class Tag { public function __construct(public int $n = 0) {} }
class A { #[Tag(3)] public ?int $p = 1; private static string|int $s = 'a'; static function st(int $a) {} }
$class = new ReflectionClass('A');
echo substr_count((string) $class, 'Method ['), $class->getProperty('s')->getType(), "\n";
$attribute = $class->getProperty('p')->getAttributes()[0];
echo $attribute->getName(), $attribute->newInstance()->n, json_encode($attribute->getArguments()), "\n";
echo json_encode($class->getMethod('st')->isStatic()), "\n";
"##;
    assert_eq!(compile_and_run_with_php_version(source, PhpVersion::Php80), "1string|int\nTag3[3]\ntrue\n");
}
