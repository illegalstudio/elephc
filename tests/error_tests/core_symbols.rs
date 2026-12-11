//! Purpose:
//! Checks PHP Core class, attribute, and interface diagnostics against invalid programs.
//!
//! Called from:
//! - The focused error_tests integration binary.
//!
//! Key details:
//! - Positive counterparts exercise deferred validation and discarded-result warnings.

use super::*;

/// Tentative builtin returns do not weaken a user interface's explicitly redeclared contract.
#[test]
fn test_core_symbols_serializable_user_return_contract() {
    expect_error("<?php interface StrictPacket extends Serializable { public function serialize(): ?string; } class Bad implements StrictPacket { public function serialize() { return 'x'; } public function unserialize($data) {} }", "without declaring a compatible return type");
}

/// Issue #2007: enum interface misuse names the implementer and PHP's offending interface.
#[test]
fn test_core_symbols_enum_interface_misuse() {
    let cases = [
        (
            "<?php class C implements UnitEnum { public static function cases(): array { return []; } }",
            "Non-enum class C cannot implement interface UnitEnum",
        ),
        (
            "<?php class C implements BackedEnum { public static function cases(): array { return []; } public static function from(int|string $value): static { return new static(); } public static function tryFrom(int|string $value): ?static { return null; } }",
            "Non-enum class C cannot implement interface BackedEnum",
        ),
        (
            "<?php interface F extends BackedEnum {} class C implements F {}",
            "Non-enum class C cannot implement interface UnitEnum",
        ),
        (
            "<?php enum E implements UnitEnum { case One; }",
            "Enum E cannot implement previously implemented interface UnitEnum",
        ),
        (
            "<?php enum E: int implements BackedEnum { case One = 1; }",
            "Enum E cannot implement previously implemented interface BackedEnum",
        ),
        (
            "<?php enum E implements BackedEnum { case One; }",
            "Non-backed enum E cannot implement interface BackedEnum",
        ),
        (
            "<?php interface F extends BackedEnum {} enum E implements F { case One; }",
            "Non-backed enum E cannot implement interface BackedEnum",
        ),
        (
            "<?php enum E: int implements UnitEnum { case One = 1; }",
            "Enum E cannot implement previously implemented interface UnitEnum",
        ),
        (
            "<?php enum E: string implements BackedEnum { case One = 'one'; }",
            "Enum E cannot implement previously implemented interface BackedEnum",
        ),
        (
            "<?php interface F extends UnitEnum {} class C implements F {}",
            "Non-enum class C cannot implement interface UnitEnum",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(check_source(source).unwrap_err(), expected, "Source: {source}");
    }
}

/// Non-enum classes name the interface PHP's link order reaches first; expectations are measured.
#[test]
fn test_core_symbols_enum_interface_link_order_for_classes() {
    let cases = [
        ("class C implements UnitEnum, BackedEnum {}", "UnitEnum"),
        ("class C implements BackedEnum, UnitEnum {}", "BackedEnum"),
        ("interface F extends BackedEnum {} class C implements F, BackedEnum {}", "UnitEnum"),
        ("interface F extends BackedEnum {} class C implements BackedEnum, F {}", "BackedEnum"),
        ("interface F extends BackedEnum {} class C implements F, UnitEnum {}", "BackedEnum"),
        ("interface F extends BackedEnum {} class C implements UnitEnum, F {}", "UnitEnum"),
        ("interface F extends UnitEnum {} class C implements F, BackedEnum {}", "UnitEnum"),
        ("interface F extends UnitEnum {} class C implements BackedEnum, F {}", "BackedEnum"),
        ("interface F extends UnitEnum, BackedEnum {} class C implements F {}", "BackedEnum"),
        ("interface F extends BackedEnum, UnitEnum {} class C implements F {}", "UnitEnum"),
        ("interface F extends Countable, BackedEnum {} class C implements F {}", "UnitEnum"),
        ("interface G extends BackedEnum {} interface F extends G {} class C implements F {}", "BackedEnum"),
        ("abstract class C implements Countable, BackedEnum {}", "BackedEnum"),
    ];
    for (source, interface) in cases {
        let source = format!("<?php {source}");
        let expected = format!("Non-enum class C cannot implement interface {interface}");
        assert_eq!(check_source(&source).unwrap_err(), expected, "Source: {source}");
    }
}

/// Enums reject duplicates across `implements` and the implicit interfaces before the backing check.
#[test]
fn test_core_symbols_enum_interface_link_order_for_enums() {
    let cases = [
        (
            "enum E implements UnitEnum, BackedEnum { case One; }",
            "Enum E cannot implement previously implemented interface UnitEnum",
        ),
        (
            "enum E implements BackedEnum, UnitEnum { case One; }",
            "Enum E cannot implement previously implemented interface UnitEnum",
        ),
        (
            "enum E: int implements BackedEnum, UnitEnum { case One = 1; }",
            "Enum E cannot implement previously implemented interface UnitEnum",
        ),
        (
            "interface F extends BackedEnum {} enum E implements F, UnitEnum { case One; }",
            "Enum E cannot implement previously implemented interface UnitEnum",
        ),
        (
            "interface F extends BackedEnum {} enum E implements F, BackedEnum { case One; }",
            "Non-backed enum E cannot implement interface BackedEnum",
        ),
        (
            "interface F extends BackedEnum {} enum E: int implements F, BackedEnum { case One = 1; }",
            "Enum E cannot implement previously implemented interface BackedEnum",
        ),
        (
            "interface G extends BackedEnum {} interface F extends G {} enum E implements F { case One; }",
            "Non-backed enum E cannot implement interface BackedEnum",
        ),
    ];
    for (source, expected) in cases {
        let source = format!("<?php {source}");
        assert_eq!(check_source(&source).unwrap_err(), expected, "Source: {source}");
    }
}

/// Issue #2725: a name repeated in a class, enum or interface list is rejected, before the
/// `Throwable` and enum interface rules. Expectations are PHP 8.2-8.5 output.
#[test]
fn test_core_symbols_repeated_interface_is_rejected() {
    let cases = [
        ("interface I {} class C implements I, I {}", "Class C", "I"),
        ("interface I {} class C implements I, i {}", "Class C", "I"),
        ("interface I {} interface J {} class C implements J, I, J, I {}", "Class C", "J"),
        ("interface I { function f(); } class C implements I, I {}", "Class C", "I"),
        ("class C implements Throwable, Throwable {}", "Class C", "Throwable"),
        ("interface I {} class C implements Throwable, I, I {}", "Class C", "I"),
        ("class C implements UnitEnum, UnitEnum {}", "Class C", "UnitEnum"),
        ("interface I {} enum E implements I, I { case A; }", "Enum E", "I"),
        ("interface I {} enum E: int implements I, I { case A = 1; }", "Enum E", "I"),
        ("interface I {} enum E implements UnitEnum, I, I { case A; }", "Enum E", "I"),
        ("interface I {} interface J extends I, I {}", "Interface J", "I"),
        ("interface I {} interface J extends I, i {}", "Interface J", "I"),
        ("interface J extends Countable, Countable {}", "Interface J", "Countable"),
    ];
    for (source, declaration, interface) in cases {
        let source = format!("<?php {source}");
        let expected =
            format!("{declaration} cannot implement previously implemented interface {interface}");
        assert_eq!(check_source(&source).unwrap_err(), expected, "Source: {source}");
    }
}

/// Issue #2725: only a repeated name is an error. An interface also reached through another one
/// is accepted, as is repeating one the parent class already implements.
#[test]
fn test_core_symbols_indirectly_repeated_interface_is_accepted() {
    for source in [
        "interface I {} interface J extends I {} class C implements I, J {}",
        "interface I {} interface J extends I {} class C implements J, I {}",
        "interface I {} interface J extends I {} enum E implements I, J { case A; }",
        "interface I {} interface J extends I {} interface K extends I, J {}",
        "interface I {} class P implements I {} class C extends P implements I {}",
        "interface I {} class P implements I {} class C extends P implements I, I {}",
    ] {
        let source = format!("<?php {source}");
        assert!(check_source(&source).is_ok(), "Source: {source}");
    }
}

/// An unknown interface is reported ahead of a repeated one, because PHP looks them all up first.
#[test]
fn test_core_symbols_unknown_interface_precedes_repeated_interface() {
    for source in [
        "interface I {} class C implements I, I, Nope {}",
        "class C implements Nope, Nope {}",
        "enum E implements Nope, Nope { case A; }",
        "interface I {} interface J extends I, I, Nope {}",
    ] {
        let source = format!("<?php {source}");
        let error = check_source(&source).unwrap_err();
        assert!(error.contains("Nope") && !error.contains("previously"), "{source}: {error}");
    }
}

/// Issue #2726: every magic method PHP forbids in an enum is rejected, declared or imported.
/// Expectations are PHP 8.2-8.5 output.
#[test]
fn test_core_symbols_enum_forbidden_magic_methods() {
    let methods = [
        ("__construct", "private function __construct() {}"),
        ("__destruct", "function __destruct() {}"),
        ("__clone", "function __clone() {}"),
        ("__get", "function __get($n) { return 1; }"),
        ("__set", "function __set($n, $v) {}"),
        ("__unset", "function __unset($n) {}"),
        ("__isset", "function __isset($n) { return true; }"),
        ("__toString", "function __toString(): string { return ''; }"),
        ("__debugInfo", "function __debugInfo() { return []; }"),
        ("__serialize", "function __serialize(): array { return []; }"),
        ("__unserialize", "function __unserialize(array $d): void {}"),
        ("__sleep", "function __sleep() { return []; }"),
        ("__wakeup", "function __wakeup() {}"),
        ("__set_state", "static function __set_state(array $a) { return self::A; }"),
    ];
    for (method, declaration) in methods {
        let expected = format!("Enum E cannot include magic method {method}");
        for source in [
            format!("<?php enum E {{ case A; {declaration} }}"),
            format!("<?php trait T {{ {declaration} }} enum E {{ use T; case A; }}"),
        ] {
            assert_eq!(check_source(&source).unwrap_err(), expected, "Source: {source}");
        }
    }
}

/// Issue #2726: the forbidden-method check runs after the interface checks and before the case
/// value checks, and names the method PHP looks for first, in PHP's spelling.
#[test]
fn test_core_symbols_enum_forbidden_magic_method_order() {
    let cases = [
        (
            "enum E: string implements Stringable { case A = 'a'; function __TOSTRING(): string { return ''; } }",
            "Enum E cannot include magic method __toString",
        ),
        (
            "enum E { case A; function __toString(): string { return ''; } function __get($n) { return 1; } }",
            "Enum E cannot include magic method __get",
        ),
        (
            "enum E { case A; function __sleep() { return []; } function __debugInfo() { return []; } }",
            "Enum E cannot include magic method __debugInfo",
        ),
        (
            "enum E: int { case A = 1; case B = 1; function __clone() {} }",
            "Enum E cannot include magic method __clone",
        ),
        (
            "enum E implements BackedEnum { case A; function __clone() {} }",
            "Non-backed enum E cannot implement interface BackedEnum",
        ),
        (
            "interface I { function f(); } enum E implements I { case A; function __clone() {} function f() {} }",
            "Enum E cannot include magic method __clone",
        ),
    ];
    for (source, expected) in cases {
        let source = format!("<?php {source}");
        assert_eq!(check_source(&source).unwrap_err(), expected, "Source: {source}");
    }
}

/// A missing interface method is reported ahead of a forbidden magic method, as in PHP.
#[test]
fn test_core_symbols_missing_enum_method_precedes_forbidden_magic_method() {
    let error = check_source(
        "<?php interface I { function f(); } enum E implements I { case A; function __clone() {} }",
    ).unwrap_err();
    assert!(error.contains("::f") && !error.contains("magic method"), "{error}");
}

/// PHP allows `__call`, `__callStatic` and `__invoke` in an enum.
#[test]
fn test_core_symbols_enum_allowed_magic_methods() {
    let source = "<?php enum E { case A; function __call($n, $a) { return 1; } \
        static function __callStatic($n, $a) { return 1; } function __invoke() { return 1; } }";
    assert!(check_source(source).is_ok());
}

/// Case declarations are reported first because PHP compiles them before linking interfaces.
#[test]
fn test_core_symbols_enum_case_errors_precede_interface_errors() {
    let cases = [
        ("enum E implements BackedEnum { case One = 1; }", "Pure enum cases cannot declare a backing value"),
        ("enum E: int implements BackedEnum { case One; }", "Backed enum cases must declare a value"),
        ("enum E implements UnitEnum { case One; case One; }", "Duplicate enum case: E::One"),
    ];
    for (source, expected) in cases {
        let source = format!("<?php {source}");
        assert_eq!(check_source(&source).unwrap_err(), expected, "Source: {source}");
    }
}

/// Case value errors wait for the rest of the declaration: PHP raises them at first use,
/// after every body and interface error; expectations follow PHP 8.6's measured order.
#[test]
fn test_core_symbols_enum_interface_errors_precede_case_value_errors() {
    let cases = [
        (
            "enum E: int implements UnitEnum { case A = 1; case B = 1; }",
            "Enum E cannot implement previously implemented interface UnitEnum",
        ),
        (
            "enum E: int implements BackedEnum { case A = 'x'; }",
            "Enum E cannot implement previously implemented interface BackedEnum",
        ),
        (
            "enum E: string implements UnitEnum { case A = 1; }",
            "Enum E cannot implement previously implemented interface UnitEnum",
        ),
        (
            "interface F extends BackedEnum {} enum E: int implements F, BackedEnum { case A = 1; case B = 1; }",
            "Enum E cannot implement previously implemented interface BackedEnum",
        ),
        ("enum E: int { case A = 'x'; case B; }", "Backed enum cases must declare a value"),
        ("enum E: int { case A = 1; case B = 1; case A = 2; }", "Duplicate enum case: E::A"),
        (
            "enum E: int { case A = 1; case B = 1; const A = 2; }",
            "Enum constant E::A conflicts with enum case",
        ),
        ("enum E: int { case A = 1; case B = 1; }", "Duplicate value in enum E for cases A and B"),
        (
            "enum E: int { case A = 'x'; case B = 1; case C = 1; }",
            "Enum case type string does not match enum backing type int",
        ),
    ];
    for (source, expected) in cases {
        let source = format!("<?php {source}");
        assert_eq!(check_source(&source).unwrap_err(), expected, "Source: {source}");
    }
}

/// Namespaced implementers and imported mixed-case builtin names retain canonical diagnostics.
#[test]
fn test_core_symbols_enum_interface_misuse_namespaced() {
    let cases = [
        (
            r"<?php namespace App; use backedenum as Marker; class C implements Marker {}",
            r"Non-enum class App\C cannot implement interface BackedEnum",
        ),
        (
            r"<?php namespace App; use unitenum as Marker; enum E implements Marker { case One; }",
            r"Enum App\E cannot implement previously implemented interface UnitEnum",
        ),
        (
            r"<?php namespace App; use backedenum as Marker; enum E: int implements Marker { case One = 1; }",
            r"Enum App\E cannot implement previously implemented interface BackedEnum",
        ),
        (
            r"<?php namespace App; interface F extends \backedenum {} enum E implements F { case One; }",
            r"Non-backed enum App\E cannot implement interface BackedEnum",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(check_source(source).unwrap_err(), expected, "Source: {source}");
    }
}

/// Issue #2007's accepted enum keeps its explicit marker and implicit UnitEnum interface.
#[test]
fn test_core_symbols_enum_interface_inheritance() {
    let result = check_source_full(
        "<?php interface F extends UnitEnum {} enum E implements F { case One; }",
    ).unwrap();
    assert_eq!(result.classes["E"].interfaces, ["F", "UnitEnum"]);
    assert!(result.enums["E"].backing_type.is_none());
}

/// Core internal attributes validate declaration targets and repeatability.
#[test]
fn test_core_symbols_attribute_target_errors() {
    expect_error("<?php #[SensitiveParameter] class Bad {}", "cannot target class");
    expect_error(
        "<?php class Bad { public function __construct(#[AllowDynamicProperties] public int $x) {} }",
        "Attribute \"AllowDynamicProperties\" cannot target parameter",
    );
    // A child's plain parameter named like a parent's promoted property is not promoted.
    expect_error(
        "<?php class P { public function __construct(public int $x) {} }
class C extends P { public function __construct(#[Override] int $x) { parent::__construct($x); } }",
        "Attribute \"Override\" cannot target parameter",
    );
    expect_error("<?php #[AllowDynamicProperties] function bad(): void {}", "cannot target function");
    expect_error("<?php #[NoDiscard] class Bad {}", "cannot target class");
    expect_error("<?php #[NoDiscard] #[NoDiscard] function bad(): int { return 1; }", "must not be repeated");
    expect_error("<?php #[DelayedTargetValidation] #[DelayedTargetValidation] function bad(): void {}", "must not be repeated");
    expect_error("<?php #[Deprecated] #[Deprecated] function bad(): int { return 1; }", "must not be repeated");
    expect_error("<?php #[NoDiscard] function bad(): void {}", "NoDiscard cannot apply to a void");
}

/// The PHP 8.5 deferral marker permits an otherwise invalid Core attribute target.
#[test]
fn test_core_symbols_delayed_target_validation() {
    check_source("<?php #[DelayedTargetValidation, SensitiveParameter] class Deferred {}").unwrap();
}

/// Ignored marked returns warn while assigned returns remain accepted.
#[test]
fn test_core_symbols_no_discard_warning() {
    expect_warning("<?php #[NoDiscard] function result(): int { return 7; } result();", "The return value of result()");
    expect_no_warning("<?php #[NoDiscard] function result(): int { return 7; } $_ = result(); echo $_;", "The return value");
}

/// Override on properties requires an inherited property of the same name.
#[test]
fn test_core_symbols_property_override() {
    expect_error("<?php class Bad { #[Override] public int $value = 0; }", "no matching parent property");
    expect_error("<?php class PrivateParent { private int $value = 0; } class Bad extends PrivateParent { #[Override] public int $value = 1; }", "no matching parent property");
    check_source("<?php class ParentProperty { public int $value = 0; } class ChildProperty extends ParentProperty { #[Override] public int $value = 1; }").unwrap();
    check_source("<?php interface PropertyContract { public int $value { get; } } class ChildProperty implements PropertyContract { #[Override] public int $value = 1; }").unwrap();
}

/// New Core constructors retain normal argument-count and type diagnostics.
#[test]
fn test_core_symbols_constructor_diagnostics() {
    expect_error("<?php new SensitiveParameterValue();", "argument");
    expect_error("<?php WeakReference::create(7);", "object");
    expect_error("<?php new Attribute([]);", "int");
}
