//! Purpose:
//! Integration or regression tests for diagnostic coverage of misc classes, including instanceof self outside class scope, undefined class, and undefined property.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Invalid PHP snippets are checked through shared diagnostic helpers for messages, spans, and recovery behavior.

use super::*;

/// Complete declaration checks still reject unrelated interfaces and ordinary invalid writes.
#[test]
fn test_asymmetric_greptile_current_type_controls() {
    for implementation in ["Other", "I"] {
        expect_error(&format!("<?php interface I {{}} interface J extends I {{}} interface Other {{}} class Z implements {implementation} {{}} abstract class A {{ abstract public Z $x {{ set; }} }} abstract class B extends A {{ public public(set) readonly J $x; }}"),
            "Type of B::$x must accept set property contract Z from A");
    }
    expect_error("<?php class Box { public int $x; } $object = new Box(); $object->x = [];",
        "Property Box::$x expects int");
}

/// Abstract readonly storage must still accept every value of the inherited setter type.
#[test]
fn test_asymmetric_eighth_review_readonly_set_type() {
    expect_error("<?php abstract class Base { abstract public int $x { set; } } abstract class Child extends Base { public public(set) readonly string $x; }",
        "Type of Child::$x must accept set property contract int from Base");
    expect_no_error("<?php abstract class Base { abstract public int $x { set; } } abstract class Child extends Base { public public(set) readonly int|string $x; }");
}

/// Setter narrowing reports the normalized inherited setter contract, matching PHP.
#[test]
fn test_asymmetric_fifth_review_setter_diagnostics() {
    for (parent, child, message) in [
        ("public int $x;", "public protected(set) int $x;", "omitted"),
        ("public public(set) int $x;", "public protected(set) int $x;", "omitted"),
        ("protected int $x;", "public private(set) int $x;", "omitted"),
        ("public protected(set) int $x;", "public private(set) int $x;", "protected(set)"),
        ("public readonly int $x;", "public private(set) readonly int $x;", "protected(set)"),
    ] {
        let source = format!("<?php class Base {{ {parent} }} class Child extends Base {{ {child} }}");
        let suffix = if message == "omitted" { "" } else { " or weaker" };
        expect_error(&source, &format!("Set access level of Child::$x must be {message} (as in class Base){suffix}"));
    }
}

/// Adding readonly is rejected before its implicit setter could hide the real diagnostic.
#[test]
fn test_asymmetric_fifth_review_cannot_add_readonly() {
    for (parent, child) in [
        ("public int $x;", "public readonly int $x;"),
        ("protected int $x;", "protected readonly int $x;"),
        ("public int $x;", "public public(set) readonly int $x;"),
        ("public int $x;", "public function __construct(public public(set) readonly int $x) {}"),
        ("public int $x { get => 1; }", "public readonly int $x;"),
        ("public int $x { get => 1; set {} }", "public public(set) readonly int $x;"),
        ("public int $x { get => $this->x; }", "public readonly int $x;"),
    ] {
        expect_error(&format!("<?php class Base {{ {parent} }} class Child extends Base {{ {child} }}"),
            "Cannot redeclare non-readonly property Base::$x as readonly Child::$x");
    }
    expect_no_error("<?php class Base { private int $x; } class Child extends Base { public readonly int $x; }");
}

/// Readonly storage does not implement an abstract setter on a concrete child.
#[test]
fn test_asymmetric_ci_abstract_readonly_contracts() {
    expect_no_error("<?php abstract class Base { abstract public int $x { get; } } class Child extends Base { public readonly int $x; }");
    expect_error("<?php abstract class Base { abstract public int $x { get; set; } } class Child extends Base { public public(set) readonly int $x; }",
        "Class Child contains 1 abstract method and must therefore be declared abstract or implement the remaining method (Base::$x::set)");
    expect_no_error("<?php abstract class Base { abstract public int $x { get; set; } } abstract class Child extends Base { public public(set) readonly int $x; }");
}

/// Abstract parents still enforce setter access before readonly hook requirements.
#[test]
fn test_asymmetric_latest_review_abstract_parent_setter_visibility() {
    for modifier in ["", "abstract "] {
        expect_error(&format!("<?php abstract class Base {{ abstract public int $x {{ get; set; }} }} {modifier}class Child extends Base {{ public readonly int $x; }}"),
            "Set access level of Child::$x must be omitted (as in class Base)");
    }
}

/// An omitted setter on a public readonly declaration is implicitly protected.
#[test]
fn test_asymmetric_review_readonly_override_effective_set_visibility() {
    for source in [
        "<?php class Base { public readonly int $x; } class Child extends Base { public protected(set) readonly int $x; }",
        "<?php readonly class Base { public int $x; } readonly class Child extends Base { public protected(set) int $x; }",
    ] {
        expect_no_error(source);
    }
}

/// A getter-only virtual parent has no setter visibility contract to narrow.
#[test]
fn test_asymmetric_review_virtual_getter_can_gain_restricted_setter() {
    expect_no_error("<?php class Base { public int $x { get => 1; } } class Child extends Base { public protected(set) int $x { get => 2; set { } } }");
    expect_no_error("<?php abstract class Base { abstract public int $x { get; } } class Child extends Base { public protected(set) int $x = 2; }");
}

/// Implicit readonly protected(set) cannot narrow an inherited explicit public setter.
#[test]
fn test_asymmetric_review_readonly_omitted_setter_cannot_narrow_public() {
    expect_error("<?php class Base { public public(set) readonly int $x; } class Child extends Base { public readonly int $x; }",
        "Set access level of Child::$x must be omitted (as in class Base)");
}

/// A restricted private setter makes a publicly readable property implicitly final.
#[test]
fn test_asymmetric_review_private_setter_property_cannot_be_overridden() {
    for source in [
        "<?php class Base { public private(set) int $x = 1; } class Child extends Base { public int $x = 2; }",
        "<?php class Base { public private(set) int $x = 1; } class Child extends Base { public protected(set) int $x = 2; }",
        "<?php class Base { protected private(set) int $x = 1; } class Child extends Base { public int $x = 2; }",
        "<?php class Base { public function __construct(public private(set) int $x) {} } class Child extends Base { public int $x = 2; }",
    ] {
        expect_error(source, "Cannot override final property Base::$x");
    }
    expect_no_error("<?php class Base { private private(set) int $x = 1; } class Child extends Base { public int $x = 2; }");
}

/// A property override cannot narrow inherited write visibility while retaining public reads.
#[test]
fn test_error_asymmetric_property_override_reduces_set_visibility() {
    for (source, message) in [
        ("<?php class Base { public int $x = 0; } class Child extends Base { public protected(set) int $x = 0; }", "omitted (as in class Base)"),
        ("<?php class Base { public protected(set) int $x = 0; } class Child extends Base { public private(set) int $x = 0; }", "protected(set) (as in class Base) or weaker"),
        ("<?php class Base { public public(set) readonly int $x; } class Child extends Base { public protected(set) readonly int $x; }", "omitted (as in class Base)"),
    ] {
        expect_error(source, &format!("Set access level of Child::$x must be {message}"));
    }
    check_source("<?php class Base { public protected(set) int $x = 0; } class Child extends Base { public int $x = 0; }").unwrap();
}

/// Defaults require a backing slot even when virtual hook bodies are concrete.
#[test]
fn test_error_virtual_property_hook_default() {
    expect_error(
        "<?php class Box { public int $value = 1 { get => 42; } }",
        "Virtual properties cannot have a default value",
    );
}

/// Verifies `method_exists()` requires both a class/object and method name.
#[test]
fn test_error_method_exists_wrong_args() {
    expect_error(
        "<?php method_exists(new stdClass());",
        "method_exists() takes exactly 2 arguments",
    );
}

/// Verifies `property_exists()` requires both a class/object and property name.
#[test]
fn test_error_property_exists_wrong_args() {
    expect_error(
        "<?php property_exists(new stdClass());",
        "property_exists() takes exactly 2 arguments",
    );
}

/// Verifies the error diagnostic for instanceof self outside class scope.
#[test]
fn test_error_instanceof_self_outside_class_scope() {
    // instanceof with `self` is illegal when not inside a class method body.
    expect_error(
        "<?php class A {} $a = new A(); echo $a instanceof self;",
        "Cannot use self in instanceof outside of a class context",
    );
}

/// Verifies the error diagnostic for undefined class.
#[test]
fn test_error_undefined_class() {
    // new on an undefined class name reports an undefined class error.
    expect_error("<?php $x = new Missing();", "Undefined class: Missing");
}

/// Verifies a genuinely-undefined class inside a generator `yield` operand is still reported,
/// so resolving yield operands does not over-accept unknown names.
#[test]
fn test_error_undefined_class_inside_generator_yield() {
    // A static call on an undefined class within `yield` reports an undefined class error,
    // exactly like the same call outside a generator.
    expect_error(
        "<?php function gen(): \\Generator { yield TotallyMissing::foo(); }",
        "Undefined class: TotallyMissing",
    );
    expect_error(
        "<?php function gen(): \\Generator { yield from [TotallyMissing::foo()]; }",
        "Undefined class: TotallyMissing",
    );
}

/// Verifies a genuinely-undefined class inside `clone <expr>` / `new $cls(<args>)` operands is
/// still reported, so resolving those wrapper operands does not over-accept unknown names.
#[test]
fn test_error_undefined_class_inside_clone_and_dynamic_new_operands() {
    // A static call on an undefined class within `clone` reports an undefined class error.
    expect_error(
        "<?php function f(): \\stdClass { return clone TotallyMissing::factory(); }",
        "Undefined class: TotallyMissing",
    );
    // A static call on an undefined class within a dynamic-`new` argument reports the same.
    expect_error(
        "<?php function f(string $cls): object { return new $cls(TotallyMissing::concat()); }",
        "Undefined class: TotallyMissing",
    );
}

/// Verifies the error diagnostic for undefined property.
#[test]
fn test_error_undefined_property() {
    // accessing an absent property on an object reports undefined property with the class name.
    expect_error(
        "<?php class Box {} $b = new Box(); echo $b->missing;",
        "Undefined property: Box::missing",
    );
}

/// A literal write through `$this` in `__set` can materialize that exact dynamic property when
/// the active accessor invocation has the same name, so a later read must type-check.
#[test]
fn test_magic_set_same_pair_reentry_property_is_readable() {
    expect_no_error(
        r#"<?php
class Box {
    public function __set(string $name, mixed $value): void {
        if ($name === "stored") {
            $this->stored = $value;
        }
    }
}
$box = new Box();
$box->stored = 1;
echo $box->stored;
"#,
    );
}

/// Recording one same-pair `__set` store must not make unrelated missing names readable.
#[test]
fn test_magic_set_same_pair_reentry_does_not_open_other_properties() {
    expect_error(
        r#"<?php
class Box {
    public function __set(string $name, mixed $value): void {
        if ($name === "stored") {
            $this->stored = $value;
        }
    }
}
$box = new Box();
$box->stored = 1;
echo $box->missing;
"#,
        "Undefined property: Box::missing",
    );
}

/// Verifies a STATIC call to an absent method remains a compile-time diagnostic.
///
/// Direct INSTANCE calls on user classes keep PHP's runtime `Error` (covered by
/// `codegen/objects/classes.rs`); the static closed-world dispatch has no runtime
/// fallback and keeps refusing here.
#[test]
fn test_error_undefined_method() {
    expect_error(
        "<?php class Box { public static function make() {} } Box::missing();",
        "Undefined method: Box::missing",
    );
}

/// Verifies an interface call keeps its declared ancestor return type.
#[test]
fn test_error_interface_method_does_not_infer_receiver_from_wither_name() {
    expect_error(
        r#"<?php
interface Message { public function withHeader(): Message; }
interface Request extends Message { public function requestOnly(): string; }
class Plain implements Message { public function withHeader(): Message { return $this; } }
class Req implements Request {
    public function withHeader(): Message { return new Plain(); }
    public function requestOnly(): string { return "req"; }
}
function read(Request $request): string {
    return $request->withHeader()->requestOnly();
}
"#,
        "Undefined method: Message::requestOnly",
    );
}

/// Verifies `::class` rejects a receiver whose static type is not an object.
#[test]
fn test_error_object_class_name_requires_object() {
    expect_error(
        "<?php $value = 1; echo $value::class;",
        "Cannot use \"::class\" on int",
    );
}

/// Verifies `::class` on a `mixed` receiver is accepted at compile time: php-src compiles the
/// dynamic fetch and dispatches on the runtime value (answering an object's class name or
/// throwing a runtime `TypeError` for a non-object), so the checker must not refuse `mixed`.
/// Covers a `mixed` parameter, an untyped parameter, and a `foreach` array element.
#[test]
fn test_object_class_name_accepts_mixed_receiver() {
    for source in [
        "<?php function nameOf(mixed $v): string { return $v::class; }",
        "<?php function nameOf($v): string { return $v::class; }",
        "<?php class Base {} class Child extends Base {} $rules = [new Base(), new Child()]; foreach ($rules as $rule) { echo $rule::class; }",
    ] {
        assert!(check_source(source).is_ok(), "Source: {source}");
    }
}

/// Verifies `::class` still refuses receivers whose static type is a non-object scalar. Those
/// values are not boxed as `mixed`, so the runtime class-name lookup cannot honor them and the
/// compile-time refusal stands (php-src, an interpreter, defers these to a runtime `TypeError`;
/// elephc is AOT and rejects the statically-known non-object).
#[test]
fn test_error_object_class_name_still_rejects_static_scalars() {
    for (source, expected) in [
        ("<?php $value = 1; echo $value::class;", "Cannot use \"::class\" on int"),
        ("<?php $value = 1.5; echo $value::class;", "Cannot use \"::class\" on float"),
        ("<?php $value = \"s\"; echo $value::class;", "Cannot use \"::class\" on string"),
        ("<?php $value = true; echo $value::class;", "Cannot use \"::class\" on bool"),
        ("<?php $value = null; echo $value::class;", "Cannot use \"::class\" on null"),
    ] {
        expect_error(source, expected);
    }
}

/// Verifies that a method call on an object union (`A|B`) is rejected when the
/// method is absent from one of the member classes: every object member must
/// provide the method for the runtime class-id dispatch to be sound.
#[test]
fn test_error_object_union_method_missing_from_member() {
    expect_error(
        "<?php class A { function only_a() {} } class B {} function make(bool $b): A|B { return $b ? new A() : new B(); } make(true)->only_a();",
        "Undefined method: B::only_a",
    );
}

/// Verifies the error diagnostic for object subscript requires array access.
#[test]
fn test_error_object_subscript_requires_array_access() {
    // object subscript access only works on arrays or objects implementing ArrayAccess.
    expect_error(
        "<?php class Box {} $b = new Box(); echo $b[\"k\"];",
        "Cannot index non-array",
    );
}

/// Verifies that parenthesis-free `new Class` rejects immediate postfix access.
#[test]
fn test_error_parenthesis_free_new_rejects_immediate_postfix_access() {
    expect_error(
        "<?php class Box { public $value = \"x\"; } echo new Box->value;",
        "Parentheses are required before accessing a parenthesis-free new expression",
    );
    expect_error(
        "<?php class Box { public $value = \"x\"; } echo new Box?->value;",
        "Parentheses are required before accessing a parenthesis-free new expression",
    );
    expect_error(
        "<?php class Box { public static function value() {} } echo new Box::value();",
        "Parentheses are required before accessing a parenthesis-free new expression",
    );
    expect_error(
        "<?php class Box {} echo new Box[0];",
        "Parentheses are required before accessing a parenthesis-free new expression",
    );
}

/// Verifies unsupported dynamic class-name references after `new` fail instead of miscompiling.
#[test]
fn test_error_dynamic_new_rejects_unsupported_class_name_references() {
    expect_error(
        "<?php class Box { public $className = \"stdClass\"; } $box = new Box(); $object = new $box->className;",
        "Dynamic class-name expressions after 'new' are not supported",
    );
    expect_error(
        "<?php $classes = [\"stdClass\"]; $object = new $classes[0];",
        "Dynamic class-name expressions after 'new' are not supported",
    );
}

/// Verifies the error diagnostic for nullsafe property rejects scalar receiver.
#[test]
fn test_error_nullsafe_property_rejects_scalar_receiver() {
    // `?->` on a scalar (e.g. `?int`) is rejected; nullsafe requires object or null.
    expect_error(
        "<?php ?int $value = null; echo $value?->missing;",
        "Nullsafe property access requires an object or null",
    );
}

/// Verifies the error diagnostic for nullsafe method rejects scalar receiver.
#[test]
fn test_error_nullsafe_method_rejects_scalar_receiver() {
    // `?->` method call on a scalar is rejected; nullsafe requires object or null.
    expect_error(
        "<?php ?int $value = null; $value?->missing();",
        "Nullsafe method call requires an object or null",
    );
}

/// Verifies a nullsafe method call on a receiver whose codegen representation is a boxed
/// `Mixed` cell is accepted: php-src compiles `$value?->method()` on any expression and
/// dispatches at run time (null short-circuits, objects dispatch on the runtime class,
/// non-objects raise `Error: Call to a member function <m>() on <type>`), and elephc's
/// nullsafe chain lowering plus `lower_mixed_method_call` already emit exactly that
/// behavior. Covers the flow-php vendor shapes — a `mixed` parameter, an untyped
/// parameter, a `?? null` array element, a property read on `mixed`, boxed scalar unions,
 /// and chained hops.
#[test]
fn test_error_nullsafe_method_accepts_boxed_dynamic_receivers() {
    for source in [
        "<?php function f(mixed $v) { return $v?->bar(); }",
        "<?php function f($v) { return $v?->bar(); }",
        "<?php class A { private array $acc = []; public function run($i, $c) { return ($this->acc[$i][$c] ?? null)?->value(); } }",
        "<?php function f(mixed $v) { return $v->ownerDocument?->saveHtml(); }",
        "<?php function f(int|string $x) { return $x?->bar(); }",
        "<?php function f(string|null $x) { return $x?->bar(); }",
        "<?php function f(mixed $v) { return $v?->bar()?->baz(); }",
        "<?php function f(array $a) { return $a?->bar(); }",
        "<?php class A { public function label($v): string { return 'a'; } } class B { public function label($v): string { return 'b'; } } function f(A|B|null $x) { return $x?->label('q'); }",
    ] {
        assert!(check_source(source).is_ok(), "Source: {source}");
    }
}

/// Verifies a nullsafe property read on a union of two or more object classes (with
/// optional null) is accepted when the property exists on every member: php-src dispatches
/// on the runtime class, and elephc's chain lowering plus the plain path's class-id
/// dispatch already emit that behavior (the OfferedFailure `$this->last?->cause` shape).
#[test]
fn test_error_nullsafe_property_accepts_multi_object_unions() {
    for source in [
        "<?php class A { public $cause = 1; } class B { public $cause = 2; } function f(A|B $x) { return $x?->cause; }",
        "<?php class A { public $cause = 1; } class B { public $cause = 2; } function f(A|B|null $x) { return $x?->cause; }",
        "<?php class A { public $cause = 1; } class B { public $cause = 2; } class C { public $cause = 3; } function f(A|B|C|null $x) { return $x?->cause; }",
    ] {
        assert!(check_source(source).is_ok(), "Source: {source}");
    }
}

/// Verifies nullsafe access still refuses receivers the runtime cannot honor: statically
/// typed scalars, the `?int` union whose tagged-scalar representation is not a boxed cell
/// (pinned to the default `NullRepr::Tagged`; under the legacy sentinel repr that union
/// boxes and would be accepted), unions carrying non-object non-null members (php answers
 /// those property reads with a warning plus null, which this path does not reproduce), a
/// property missing on one union member, and the dynamic `$v?->{$name}()` form on a boxed
/// receiver, whose unresolved-target dispatch faults instead of raising php-src's
/// `Call to undefined method` (verified by probe).
#[test]
fn test_error_nullsafe_still_rejects_unboxable_and_unsupported_receivers() {
    use elephc::codegen::{set_null_repr, NullRepr};
    struct Restore;
    impl Drop for Restore {
        /// Reinstalls the default representation this suite pins.
        fn drop(&mut self) { set_null_repr(NullRepr::Tagged); }
    }
    let _restore = Restore;
    set_null_repr(NullRepr::Tagged);
    for (source, expected) in [
        ("<?php function f(int $x) { return $x?->bar(); }", "Nullsafe method call requires an object or null"),
        ("<?php function f(string $x) { return $x?->prop; }", "Nullsafe property access requires an object or null"),
        ("<?php function f(?int $x) { return $x?->bar(); }", "Nullsafe method call requires an object or null"),
        ("<?php class A { public $p = 1; } function f(A|false $x) { return $x?->p; }", "Nullsafe property access requires an object or null"),
        ("<?php class A {} class B {} function f(A|B $x) { return $x?->missing; }", "Undefined property: A::missing"),
        ("<?php class A { public function label($v): string { return 'a'; } } class B {} function f(A|B $x) { return $x?->label('q'); }", "Undefined method"),
        ("<?php function f(mixed $v, string $n) { return $v?->{$n}(); }", "Nullsafe method call requires an object or null"),
    ] {
        expect_error(source, expected);
    }
}

/// `unset()` is a write context, so PHP refuses a nullsafe link anywhere in the chain it writes
/// through at compile time: a property, a property array element, and an element reached through
/// a nullsafe method call.
#[test]
fn test_error_nullsafe_in_unset_is_rejected() {
    let class = "class S { public array $items = [\"a\" => 1]; public $p = 1; \
                 public function me(): S { return $this; } }";
    for target in ["$s?->p", "$s?->items[\"a\"]", "$s?->me()->items[\"a\"]", "$s->me()?->items[\"a\"]"] {
        expect_error(
            &format!("<?php {class} $s = $argc > 5 ? null : new S(); unset({target});"),
            "Can't use nullsafe operator in write context",
        );
    }
}

/// Verifies the error diagnostic for nullsafe first class callable is rejected.
#[test]
fn test_error_nullsafe_first_class_callable_is_rejected() {
    // nullsafe cannot be combined with the `...` closure-creation syntax.
    expect_error(
        "<?php class Box { public function run() {} } $b = new Box(); $fn = $b?->run(...);",
        "Cannot combine nullsafe operator with Closure creation",
    );
}

/// Verifies the error diagnostic for nullsafe assignment target is rejected.
#[test]
fn test_error_nullsafe_assignment_target_is_rejected() {
    // nullsafe cannot appear on the left-hand side of an assignment.
    expect_error(
        "<?php class Profile {} class User { public ?Profile $profile; } $user = new User(); $user?->profile = new Profile();",
        "Invalid assignment target",
    );
}

/// Verifies the error diagnostic for private access.
#[test]
fn test_error_private_access() {
    // private property cannot be read from outside the class.
    expect_error(
        "<?php class Secret { private $value = 7; } $s = new Secret(); echo $s->value;",
        "Cannot access private property: Secret::value",
    );
}

/// Verifies the error diagnostic for typed property rejects invalid default.
#[test]
fn test_error_typed_property_rejects_invalid_default() {
    // typed property with a mismatched default value is rejected at declaration time.
    expect_error(
        "<?php class Box { public int $value = \"bad\"; }",
        "Property Box::$value default expects int, got string",
    );
}

/// Verifies the error diagnostic for typed property rejects invalid assignment.
#[test]
fn test_error_typed_property_rejects_invalid_assignment() {
    // assigning a string to an int-typed property is rejected at the assignment site.
    expect_error(
        "<?php class Box { public int $value; } $b = new Box(); $b->value = \"bad\";",
        "Property Box::$value expects int, got string",
    );
}

/// Verifies the error diagnostic for typed property rejects constructor assignment from untyped
/// param.
#[test]
fn test_error_typed_property_rejects_constructor_assignment_from_untyped_param() {
    // an untyped constructor parameter passed to a typed property must still satisfy the property type.
    expect_error(
        r#"<?php
class Box {
    public int $value;
    public function __construct($value) {
        $this->value = $value;
    }
}
$box = new Box("bad");
"#,
        "Property Box::$value expects int, got string",
    );
}

/// Verifies the error diagnostic for constructor promotion outside constructor.
#[test]
fn test_error_constructor_promotion_outside_constructor() {
    // promoted property syntax is only valid inside a constructor.
    expect_error(
        "<?php class Box { public function set(public int $value) {} }",
        "Cannot declare promoted property outside a constructor",
    );
}

/// Verifies the error diagnostic for constructor promotion redeclares property.
#[test]
fn test_error_constructor_promotion_redeclares_property() {
    // declaring a promoted parameter whose name duplicates an explicit property is rejected.
    expect_error(
        "<?php class Box { public int $value; public function __construct(public int $value) {} }",
        "Cannot redeclare promoted property $value",
    );
    expect_error(
        "<?php class Box { public function __construct(public int $value) {} public int $value; }",
        "Cannot redeclare property $value",
    );
}

/// Verifies the error diagnostic for constructor promotion rejects variadic.
#[test]
fn test_error_constructor_promotion_rejects_variadic() {
    // variadic parameters cannot be promoted.
    expect_error(
        "<?php class Box { public function __construct(public ...$values) {} }",
        "Cannot declare variadic promoted property",
    );
}

/// Verifies the error diagnostic for constructor promotion by reference requires variable arg.
#[test]
fn test_error_constructor_promotion_by_reference_requires_variable_arg() {
    // by-reference promoted parameter must receive a variable argument at the call site.
    expect_error(
        "<?php class Box { public function __construct(public int &$value) {} } $box = new Box(1);",
        "Constructor 'Box::__construct' parameter $value must be passed a variable",
    );
}

/// A raw typed reference property cannot retain managed array-entry storage.
#[test]
fn test_error_constructor_promoted_reference_rejects_array_element() {
    for source in [
        "<?php class Box { public function __construct(public stdClass &$value) {} } $items = ['k' => new stdClass()]; $box = new Box($items['k']); $items = []; echo $box->value;",
        "<?php class Box { public function __construct(public stdClass &$value) {} } $items = ['k' => new stdClass()]; $alias =& $items['k']; $box = new Box($alias); unset($alias); $items = []; echo $box->value;",
    ] {
        expect_error(
            source,
            "cannot retain managed or already-reference-bound storage in a promoted property",
        );
    }
}

/// Verifies a promoted parameter with a `null` default on a non-nullable type is refused as
/// php-src refuses it, while explicitly nullable and `mixed` promoted parameters stay valid.
#[test]
fn test_error_constructor_promotion_null_default_on_non_nullable_type() {
    expect_error(
        "<?php class Box { public function __construct(public string $label = null) {} }",
        "Cannot use null as default value for parameter $label of type string",
    );
    expect_no_error(
        "<?php class Box { public function __construct(public ?string $a = null, public mixed $b = null, public int|null $c = null) {} } new Box();",
    );
}

/// Verifies a promoted intersection-typed parameter with a `null` default is refused with
/// php-src's message, like any other promoted type that rejects null.
#[test]
fn test_error_constructor_promotion_null_default_on_intersection_type() {
    expect_error(
        "<?php interface A {} interface B {} class P { public function __construct(public A&B $x = null) {} }",
        "Cannot use null as default value for parameter $x of type A&B",
    );
}

/// Verifies the error diagnostic for constructor promotion rejects abstract constructor.
#[test]
fn test_error_constructor_promotion_rejects_abstract_constructor() {
    // promoted properties cannot appear in an abstract constructor declaration.
    expect_error(
        "<?php abstract class Box { abstract public function __construct(public int $value); }",
        "Cannot declare promoted property in an abstract constructor",
    );
}

/// Verifies the error diagnostic for typed property rejects void type.
#[test]
fn test_error_typed_property_rejects_void_type() {
    // void is not a valid property type.
    expect_error(
        "<?php class Box { public void $value; }",
        "Property Box::$value cannot use type void",
    );
}

/// Verifies the error diagnostic for typed property rejects callable type.
#[test]
fn test_error_typed_property_rejects_callable_type() {
    // callable is not a valid property type.
    expect_error(
        "<?php class Box { public callable $callback; }",
        "Property Box::$callback cannot use type callable",
    );
}

/// Verifies nullable and union spellings do not make PHP's forbidden `callable` property
/// pseudo-type valid.
#[test]
fn test_error_typed_property_rejects_nested_callable_types() {
    expect_error(
        "<?php class Box { public ?callable $callback; }",
        "Property Box::$callback cannot use type callable",
    );
    expect_error(
        "<?php class Box { public callable|null $callback; }",
        "Property Box::$callback cannot use type callable",
    );
}

/// Verifies the error diagnostic for static property rejects readonly.
#[test]
fn test_error_static_property_rejects_readonly() {
    // static properties cannot be marked readonly.
    expect_error(
        "<?php class Box { public static readonly int $count = 1; }",
        "Static properties cannot be readonly",
    );
}

/// Verifies the error diagnostic for readonly class static property with readonly modifier.
#[test]
fn test_error_readonly_class_static_property_with_readonly_modifier() {
    // even inside a readonly class, static properties cannot be readonly.
    expect_error(
        "<?php readonly class Box { public static readonly int $count = 1; }",
        "Static properties cannot be readonly",
    );
}

/// Verifies the error diagnostic for static property undefined.
#[test]
fn test_error_static_property_undefined() {
    // accessing an absent static property reports undefined with the class name.
    expect_error(
        "<?php class Box {} echo Box::$count;",
        "Undefined static property: Box::count",
    );
}

/// Verifies the error diagnostic for static property redeclaration cannot add type to untyped
/// parent.
#[test]
fn test_error_static_property_redeclaration_cannot_add_type_to_untyped_parent() {
    // a child static property cannot acquire a type when the parent has no type.
    expect_error(
        "<?php class Base { public static $count = 1; } class Child extends Base { public static int $count = 2; }",
        "Type of Child::$count must not be defined (as in class Base)",
    );
}

/// Verifies the error diagnostic for static property redeclaration cannot reduce visibility.
#[test]
fn test_error_static_property_redeclaration_cannot_reduce_visibility() {
    // child static property cannot reduce visibility compared to the parent.
    expect_error(
        "<?php class Base { public static int $count = 1; } class Child extends Base { protected static int $count = 2; }",
        "Cannot reduce visibility when overriding static property: Child::count",
    );
}

/// Verifies the error diagnostic for private static property outside class.
#[test]
fn test_error_private_static_property_outside_class() {
    // private static property cannot be accessed from outside the declaring class.
    expect_error(
        "<?php class Box { private static int $count = 1; } echo Box::$count;",
        "Cannot access private static property: Box::count",
    );
}

/// Verifies the error diagnostic for wrong constructor args.
#[test]
fn test_error_wrong_constructor_args() {
    // missing arguments to a constructor produce the expected argument-count error.
    expect_error(
        "<?php class Point { public function __construct($x) {} } $p = new Point();",
        "Constructor 'Point::__construct' expects 1 arguments, got 0",
    );
}

/// Verifies the error diagnostic for parent outside class scope.
#[test]
fn test_error_parent_outside_class_scope() {
    // `parent::` is illegal outside a class method body.
    expect_error(
        "<?php parent::boot();",
        "Cannot use parent:: outside class method scope",
    );
}

/// Verifies the error diagnostic for self outside class scope.
#[test]
fn test_error_self_outside_class_scope() {
    // `self::` is illegal outside a class method body.
    expect_error(
        "<?php self::boot();",
        "Cannot use self:: outside class method scope",
    );
}

/// Verifies the error diagnostic for static outside class scope.
#[test]
fn test_error_static_outside_class_scope() {
    // `static::` is illegal outside a class method body.
    expect_error(
        "<?php static::boot();",
        "Cannot use static:: outside class method scope",
    );
}

/// Verifies the error diagnostic for self instance method from static method.
#[test]
fn test_error_self_instance_method_from_static_method() {
    // `self::` in a static method cannot call an instance method.
    expect_error(
        "<?php class Box { public static function run() { return self::value(); } public function value() { return 1; } } echo Box::run();",
        "Cannot call self instance method from a static method",
    );
}

/// Verifies the error diagnostic for circular inheritance.
#[test]
fn test_error_circular_inheritance() {
    // a class that extends itself is rejected as circular inheritance.
    expect_error(
        "<?php class A extends B {} class B extends A {}",
        "Circular inheritance detected",
    );
}

/// Verifies the error diagnostic for cannot reduce visibility when overriding method.
#[test]
fn test_error_cannot_reduce_visibility_when_overriding_method() {
    // child method cannot reduce visibility when overriding a parent method.
    expect_error(
        "<?php class Base { public function ping() { return 1; } } class Child extends Base { protected function ping() { return 2; } }",
        "Cannot reduce visibility when overriding method: Child::ping",
    );
}

/// Verifies that a subclass reading a parent's private property is NOT a compile error.
///
/// php 7.4 removed shadow properties: `Base::$value` lives under a mangled key, so the child's
/// by-name table does not contain it and the plain name is a DYNAMIC property there. php 8.5.10
/// warns `Undefined property: Child::$value` at run time and answers null, so refusing the
/// program at compile time rejected a program php accepts. The run-time behaviour is pinned by
/// `tests/codegen/objects/property_access/scope_visibility.rs`.
///
/// A private property declared by the receiver's OWN class is still an access error: see
/// `test_error_private_access`.
#[test]
fn test_subclass_read_of_parent_private_property_is_not_an_access_error() {
    expect_no_error(
        "<?php class Base { private $value = 1; } class Child extends Base { public function read() { return $this->value; } } $c = new Child(); echo $c->read();",
    );
}

/// Verifies the error diagnostic for missing interface method.
#[test]
fn test_error_missing_interface_method() {
    // a class that implements an interface must provide all interface methods.
    expect_error(
        "<?php interface Named { public function name(); } class User implements Named {}",
        "Class User must implement interface method Named::name",
    );
}

/// Verifies the error diagnostic for a missing static interface method.
#[test]
fn test_error_missing_static_interface_method() {
    // a concrete class must implement static methods required by interfaces.
    expect_error(
        "<?php interface Maker { public static function make(): string; } class Box implements Maker {}",
        "Class Box must implement interface static method Maker::make",
    );
}

/// Verifies an instance method cannot satisfy a static interface method contract.
#[test]
fn test_error_instance_method_cannot_satisfy_static_interface_contract() {
    // PHP keeps static and instance interface contracts distinct.
    expect_error(
        "<?php interface Maker { public static function make(): string; } class Box implements Maker { public function make(): string { return \"x\"; } }",
        "Cannot use instance method to satisfy static interface contract: Box::make",
    );
}

/// Verifies a static method cannot satisfy an instance interface method contract.
#[test]
fn test_error_static_method_cannot_satisfy_instance_interface_contract() {
    // PHP keeps static and instance interface contracts distinct in both directions.
    expect_error(
        "<?php interface Named { public function name(): string; } class User implements Named { public static function name(): string { return \"x\"; } }",
        "Cannot use static method to satisfy interface contract: User::name",
    );
}

/// Verifies interface inheritance rejects static/non-static method kind conflicts.
#[test]
fn test_error_interface_parent_static_method_kind_conflict() {
    // A child interface cannot redeclare a static parent method as non-static.
    expect_error(
        "<?php interface ParentMaker { public static function make(): string; } interface ChildMaker extends ParentMaker { public function make(): string; }",
        "Cannot combine static and non-static interface method: ChildMaker::make",
    );
}

/// Verifies the error diagnostic for wrong signature vs interface.
#[test]
fn test_error_wrong_signature_vs_interface() {
    // implementing an interface method with a different parameter count is an error.
    expect_error(
        "<?php interface Named { public function name($x); } class User implements Named { public function name() { return \"x\"; } }",
        "Cannot change parameter count when implementing interface method: User::name",
    );
}

/// Rejects narrowing an untyped interface parameter to a declared implementation type.
#[test]
fn test_error_typed_implementation_of_untyped_interface_parameter() {
    for (interface_param, implementation_param) in [
        ("$abstract", "int $abstract"),
        ("$abstract = null", "int $abstract = null"),
    ] {
        let source = format!(
            "<?php interface BindingContract {{ public function bind({interface_param}); }} class BindingContainer implements BindingContract {{ public function bind({implementation_param}) {{ echo $abstract; }} }}"
        );
        expect_error(
            &source,
            "Cannot narrow untyped parameter $abstract when implementing interface method: BindingContainer::bind",
        );
    }
}

/// Interface parameter errors point at the implementation method declaration.
#[test]
fn test_error_interface_parameter_span_is_concrete_method() {
    let error = check_source_full(
        "<?php\ninterface Sink { public function put($value); }\nclass Box implements Sink {\n    public function put(int $value) {}\n}",
    )
    .unwrap_err();
    assert!(error.message.contains("Cannot narrow untyped parameter $value"));
    assert_eq!(error.span.line, 4);
}

/// Verifies the error diagnostic for user class cannot implement throwable directly.
#[test]
fn test_error_user_class_cannot_implement_throwable_directly() {
    // user classes may not directly implement Throwable; they must extend Exception or Error.
    expect_error(
        r#"<?php
class MyThrowable implements Throwable {
    public function getMessage(): string { return "x"; }
    public function getCode(): int { return 0; }
    public function getFile(): string { return ""; }
    public function getLine(): int { return 0; }
    public function getTrace(): array { return []; }
    public function getTraceAsString(): string { return ""; }
    public function getPrevious(): ?Throwable { return null; }
    public function __toString(): string { return "x"; }
}
"#,
        "Class MyThrowable cannot implement interface Throwable, extend Exception or Error instead",
    );
}

/// Verifies the error diagnostic for user class cannot implement throwable child interface
/// directly.
#[test]
fn test_error_user_class_cannot_implement_throwable_child_interface_directly() {
    // a user class may not directly implement any interface that extends Throwable.
    expect_error(
        r#"<?php
interface MyThrowableInterface extends Throwable {}

class MyThrowable implements MyThrowableInterface {
    public function getMessage(): string { return "x"; }
    public function getCode(): int { return 0; }
    public function getFile(): string { return ""; }
    public function getLine(): int { return 0; }
    public function getTrace(): array { return []; }
    public function getTraceAsString(): string { return ""; }
    public function getPrevious(): ?Throwable { return null; }
    public function __toString(): string { return "x"; }
}
"#,
        "Class MyThrowable cannot implement interface Throwable, extend Exception or Error instead",
    );
}

/// Verifies the error diagnostic for instantiate abstract class.
#[test]
fn test_error_instantiate_abstract_class() {
    // abstract classes cannot be instantiated directly.
    expect_error(
        "<?php abstract class Base { abstract public function run(); } $x = new Base();",
        "Cannot instantiate abstract class: Base",
    );
}

/// Verifies the error diagnostic for abstract method with body.
#[test]
fn test_error_abstract_method_with_body() {
    // abstract methods must not have a body.
    expect_error(
        "<?php abstract class Base { abstract public function run() { return 1; } }",
        "Abstract method cannot have a body: Base::run",
    );
}

/// Verifies the error diagnostic for final class cannot be extended.
#[test]
fn test_error_final_class_cannot_be_extended() {
    // a final class cannot be extended.
    expect_error(
        "<?php final class Base {} class Child extends Base {}",
        "Class Child cannot extend final class Base",
    );
}

/// Verifies the error diagnostic for final method cannot be overridden.
#[test]
fn test_error_final_method_cannot_be_overridden() {
    // a final instance method cannot be overridden in a child class.
    expect_error(
        "<?php class Base { final public function run() { return 1; } } class Child extends Base { public function run() { return 2; } }",
        "Cannot override final method Base::run",
    );
}

/// Verifies the error diagnostic for final static method cannot be overridden.
#[test]
fn test_error_final_static_method_cannot_be_overridden() {
    // a final static method cannot be overridden in a child class.
    expect_error(
        "<?php class Base { final public static function run() { return 1; } } class Child extends Base { public static function run() { return 2; } }",
        "Cannot override final method Base::run",
    );
}

/// Verifies the error diagnostic for final property cannot be overridden.
#[test]
fn test_error_final_property_cannot_be_overridden() {
    // a final property cannot be overridden in a child class.
    expect_error(
        "<?php class Base { final public $value; } class Child extends Base { public $value; }",
        "Cannot override final property Base::$value",
    );
}

/// Verifies the error diagnostic for final abstract class.
#[test]
fn test_error_final_abstract_class() {
    // a class cannot be both final and abstract.
    expect_error(
        "<?php final abstract class Base {}",
        "Cannot use the final modifier on an abstract class",
    );
}

/// Verifies the error diagnostic for abstract final class.
#[test]
fn test_error_abstract_final_class() {
    // a class cannot be both abstract and final (reverse order also rejected).
    expect_error(
        "<?php abstract final class Base {}",
        "Cannot use the final modifier on an abstract class",
    );
}

/// Verifies the error diagnostic for final abstract method.
#[test]
fn test_error_final_abstract_method() {
    // an abstract method cannot also be final.
    expect_error(
        "<?php abstract class Base { final abstract public function run(); }",
        "Cannot use the final modifier on an abstract method",
    );
}

/// Verifies the error diagnostic for interface method cannot be final.
#[test]
fn test_error_interface_method_cannot_be_final() {
    // methods declared in an interface cannot be final.
    expect_error(
        "<?php interface Named { final public function name(); }",
        "Interface method Named::name must not be final",
    );
}

/// Verifies the error diagnostic for final property cannot be private.
#[test]
fn test_error_final_property_cannot_be_private() {
    // a property cannot be marked both final and private.
    expect_error(
        "<?php class Box { final private $value; }",
        "Property cannot be both final and private",
    );
}

/// Verifies the error diagnostic for interface inheritance cycle.
#[test]
fn test_error_interface_inheritance_cycle() {
    // two interfaces cannot extend each other (circular interface inheritance).
    expect_error(
        "<?php interface A extends B {} interface B extends A {}",
        "Circular interface inheritance detected",
    );
}

/// Verifies the error diagnostic for class cannot extend interface.
#[test]
fn test_error_class_cannot_extend_interface() {
    // a class uses `extends` for classes and `implements` for interfaces; using `extends` for an interface is an error.
    expect_error(
        "<?php interface Named { public function name(); } class User extends Named {}",
        "Class User cannot extend interface Named; use implements instead",
    );
}

// --- Date/time error tests ---

/// Verifies the error diagnostic for readonly class cannot extend non readonly parent.
#[test]
fn test_error_readonly_class_cannot_extend_non_readonly_parent() {
    // a readonly class cannot extend a non-readonly parent class.
    expect_error(
        "<?php class Base {} readonly class Child extends Base {}",
        "readonly class cannot extend non-readonly parent",
    );
}

/// Verifies the error diagnostic for property redeclaration changes type.
#[test]
fn test_error_property_redeclaration_changes_type() {
    // child property cannot change the declared type from the parent.
    expect_error(
        "<?php class Base { public int $x = 0; } class Child extends Base { public string $x = \"hello\"; }",
        "Type of Child::$x must be int, not string (as in class Base)",
    );
}

/// Verifies the error diagnostic for property redeclaration reduces visibility.
#[test]
fn test_error_property_redeclaration_reduces_visibility() {
    // child property cannot reduce visibility compared to the parent.
    expect_error(
        "<?php class Base { public int $value = 1; } class Child extends Base { protected int $value = 2; }",
        "Cannot reduce visibility when overriding property: Child::$value",
    );
}

/// Verifies the error diagnostic for property redeclaration removes readonly.
#[test]
fn test_error_property_redeclaration_removes_readonly() {
    // child property cannot remove the readonly modifier from the parent.
    expect_error(
        "<?php class Base { public readonly int $value; public function __construct() { $this->value = 1; } } class Child extends Base { public int $value = 5; }",
        "Cannot redeclare readonly property Base::$value as non-readonly Child::$value",
    );
}

/// Verifies the error diagnostic for property redeclaration drops parent type declaration.
#[test]
fn test_error_property_redeclaration_drops_parent_type_declaration() {
    // child property cannot drop a type declaration that the parent declared.
    expect_error(
        "<?php class Base { public int $x = 0; } class Child extends Base { public $x = 5; }",
        "Type of Child::$x must be int (as in class Base)",
    );
}

/// Verifies the error diagnostic for property redeclaration adds type to untyped parent.
#[test]
fn test_error_property_redeclaration_adds_type_to_untyped_parent() {
    // child property cannot add a type when the parent has no type on the property.
    expect_error(
        "<?php class Base { public $x = 0; } class Child extends Base { public int $x = 5; }",
        "Type of Child::$x must not be defined (as in class Base)",
    );
}

/// Verifies the error diagnostic for property redeclaration changes by ref qualifier.
#[test]
fn test_error_property_redeclaration_changes_by_ref_qualifier() {
    // child property cannot change the by-reference qualifier from the parent.
    expect_error(
        "<?php class Base { public function __construct(public int &$ref) {} } class Child extends Base { public int $ref = 0; }",
        "Cannot change by-reference qualifier when redeclaring property: Child::$ref",
    );
}

/// Verifies the error diagnostic for abstract property in non abstract class.
#[test]
fn test_error_abstract_property_in_non_abstract_class() {
    // abstract properties are only allowed in abstract classes.
    expect_error(
        "<?php class Box { abstract public int $value { get; } }",
        "Abstract properties can only be declared in abstract classes",
    );
}

/// Verifies the error diagnostic for unhooked abstract property is rejected.
#[test]
fn test_error_unhooked_abstract_property_is_rejected() {
    // a property marked abstract without hooks is rejected; only hooked properties may be abstract.
    expect_error(
        "<?php abstract class Box { abstract public int $value; }",
        "Only hooked properties may be declared abstract",
    );
}

/// Verifies the error diagnostic for concrete class missing abstract trait property.
#[test]
fn test_error_concrete_class_missing_abstract_trait_property() {
    // a concrete class using a trait that declares an abstract hooked property must implement it.
    expect_error(
        "<?php trait HasValue { abstract public int $value { get; } } class Box { use HasValue; }",
        "Concrete class Box must declare abstract property Box::$value",
    );
}

/// Verifies the error diagnostic for interface property without hooks is rejected.
#[test]
fn test_error_interface_property_without_hooks_is_rejected() {
    // interfaces may only declare hooked properties; plain properties are rejected.
    expect_error(
        "<?php interface HasValue { public int $value; }",
        "Interfaces may only include hooked properties",
    );
}

/// Verifies the error diagnostic for interface set property rejects readonly implementation.
#[test]
fn test_error_interface_set_property_rejects_readonly_implementation() {
    // a readonly property cannot satisfy a set-only contract from an interface.
    expect_error(
        "<?php interface Writable { public int $value { set; } } class Box implements Writable { public readonly int $value; public function __construct(int $value) { $this->value = $value; } }",
        "Readonly property Box::$value cannot satisfy set property contract",
    );
}

/// Verifies that writing a get-only (read-only) hooked property is rejected.
#[test]
fn test_error_write_to_get_only_hooked_property() {
    // a property with a get hook but no set hook is read-only; external writes must be rejected.
    expect_error(
        "<?php class C { public int $x { get => 42; } } $c = new C(); $c->x = 5;",
        "Cannot write to read-only hooked property C::x",
    );
}

/// Verifies that a set hook cannot be declared by reference.
#[test]
fn test_error_set_hook_by_ref_rejected() {
    // only get hooks may be declared by reference; set hooks receive the assigned value.
    expect_error(
        "<?php class C { public int $x { get => $this->x; &set { $this->x = $value; } } }",
        "Set property hook cannot return by reference",
    );
}

/// Verifies that declaring the same hook twice on one property is rejected.
#[test]
fn test_error_duplicate_get_hook_rejected() {
    // a property may declare each hook only once.
    expect_error(
        "<?php class C { public int $x { get => 1; get => 2; } }",
        "Duplicate get property hook",
    );
}

/// Verifies that an unknown hook name (not `get`/`set`) is rejected.
#[test]
fn test_error_unknown_property_hook_rejected() {
    // only `get` and `set` are valid property hooks.
    expect_error(
        "<?php class C { public int $x { peek => 1; } }",
        "Unknown property hook 'peek'",
    );
}

/// Verifies that an interface property hook carrying a body is rejected (interface hooks are
/// abstract declarations only).
#[test]
fn test_error_interface_property_hook_with_body_rejected() {
    // interface hooked properties may only declare the hooks, not implement them.
    expect_error(
        "<?php interface I { public int $x { get => 1; } }",
        "Interface property hooks cannot have a body",
    );
}

/// Verifies the error diagnostic for interface property missing uses contract span.
#[test]
fn test_error_interface_property_missing_uses_contract_span() {
    // when an implementing class misses a hooked property, the span points to the class declaration line.
    let err = check_source_full(
        r#"<?php
interface HasValue {
    public int $value { get; }
}
class Box implements HasValue {}
"#,
    )
    .expect_err("expected missing interface property error");
    assert!(
        err.message
            .contains("Class Box must implement interface property HasValue::$value")
    );
    assert_eq!(err.span.line, 3);
    assert!(err.span.col > 0);
}

/// Verifies the error diagnostic for interface property type mismatch uses implementation span.
#[test]
fn test_error_interface_property_type_mismatch_uses_implementation_span() {
    // when a hooked property type is incompatible, the span points to the implementing property.
    let err = check_source_full(
        r#"<?php
interface HasValue {
    public string $value { get; }
}
class Box implements HasValue {
    public int $value;
}
"#,
    )
    .expect_err("expected interface property type error");
    assert!(
        err.message.contains(
            "Type of Box::$value must be compatible with get property contract string"
        )
    );
    assert_eq!(err.span.line, 6);
    assert!(err.span.col > 0);
}

/// Verifies the error diagnostic for deferred interface property uses contract span.
#[test]
fn test_error_deferred_interface_property_uses_contract_span() {
    // when an intermediate abstract class defers implementation, the final concrete class still gets the error with the contract span.
    let err = check_source_full(
        r#"<?php
interface HasValue {
    public int $value { get; }
}
abstract class Base implements HasValue {}
class Box extends Base {}
"#,
    )
    .expect_err("expected deferred interface property error");
    assert!(
        err.message
            .contains("Concrete class Box must declare abstract property HasValue::$value")
    );
    assert_eq!(err.span.line, 3);
    assert!(err.span.col > 0);
}

/// Verifies the error diagnostic for abstract property with default.
#[test]
fn test_error_abstract_property_with_default() {
    // abstract hooked properties cannot have a default value.
    expect_error(
        "<?php abstract class Box { abstract public int $value = 1 { get; } }",
        "Abstract property $value cannot have a default value",
    );
}

/// Verifies the error diagnostic for abstract property with static.
#[test]
fn test_error_abstract_property_with_static() {
    // hooked properties cannot be static.
    expect_error(
        "<?php abstract class Box { abstract public static int $value { get; } }",
        "Cannot declare hooks for static property",
    );
}

/// Verifies the error diagnostic for abstract property with final.
#[test]
fn test_error_abstract_property_with_final() {
    // hooked properties cannot also be final.
    expect_error(
        "<?php abstract class Box { abstract final public int $value { get; } }",
        "Cannot use the final modifier on an abstract property",
    );
}

/// Verifies the error diagnostic for abstract property with private.
#[test]
fn test_error_abstract_property_with_private() {
    // private hooked properties are not supported.
    expect_error(
        "<?php abstract class Box { abstract private int $value { get; } }",
        "Private abstract properties are not supported",
    );
}

/// Verifies the error diagnostic for concrete class missing abstract property.
#[test]
fn test_error_concrete_class_missing_abstract_property() {
    // a concrete subclass of an abstract class must implement all abstract hooked properties.
    expect_error(
        "<?php abstract class Shape { abstract public int $sides { get; } } class Triangle extends Shape {}",
        "Concrete class Triangle must declare abstract property Shape::$sides",
    );
}

/// Verifies the error diagnostic for concrete property redeclared as abstract.
#[test]
fn test_error_concrete_property_redeclared_as_abstract() {
    // a property with a concrete implementation in the parent cannot become abstract in the child.
    expect_error(
        "<?php class Base { public int $value = 1; } abstract class Child extends Base { abstract public int $value { get; } }",
        "Cannot make concrete property abstract: Child::$value",
    );
}

/// Verifies that `class` is rejected as a class-constant name, even though other semi-reserved
/// keywords are allowed (PHP reserves `class` for the `Foo::class` name fetch).
#[test]
fn test_error_const_named_class_is_rejected() {
    expect_error(
        "<?php class A { const class = 1; }",
        "Cannot use 'class' as a class constant name",
    );
}

/// Verifies `class` remains reserved for class-name fetching and cannot name an enum case.
#[test]
fn test_error_enum_case_named_class_is_rejected() {
    expect_error(
        "<?php enum E { case class; }",
        "Cannot use 'class' as an enum case name",
    );
}

/// Verifies enum case lookup stays case-sensitive even when the declared name is a keyword.
#[test]
fn test_error_keyword_enum_case_access_with_wrong_case() {
    expect_error(
        "<?php enum E { case Default; } echo E::default;",
        "Undefined enum case: E::default",
    );
}

/// Verifies a read of a self-referencing class constant is refused with PHP's message.
///
/// The compiler followed the cycle until its stack overflowed. Each row names the reference PHP
/// names; typed constants, interfaces, arrays and a typed property default take different paths.
#[test]
fn test_error_self_referencing_class_constant() {
    for (source, reference) in [
        ("class Q { const A = self::B; const B = self::A; } echo Q::A;", "Q::B"),
        ("class Q { const A = true ? self::A : 1; } echo Q::A;", "Q::A"),
        ("class Q { const int A = self::B; const int B = self::A; } echo Q::A;", "Q::B"),
        ("class Q { const int A = self::B; const B = self::A; } echo Q::B;", "Q::A"),
        ("class X { const V = [Y::V]; } class Y { const V = [X::V]; } echo count(X::V);", "Y::V"),
        ("interface I { const A = J::B; } interface J { const B = I::A; } class C implements I {} echo C::A;", "J::B"),
        ("class Q { const A = self::B; const B = self::A; public int $p = self::A; } new Q;", "Q::B"),
    ] {
        expect_error(
            &format!("<?php {source}"),
            &format!("Cannot declare self-referencing constant {reference}"),
        );
    }
}

/// Verifies class constant lookup stays case-sensitive instead of compensating for keyword
/// token folding with a case-insensitive semantic fallback.
#[test]
fn test_error_keyword_class_constant_access_with_wrong_case() {
    expect_error(
        "<?php class C { const Match = 1; } echo C::match;",
        "Undefined class constant: C::match",
    );
}

/// Verifies builtin keyword-named constants also require their exact declared spelling.
#[test]
fn test_error_builtin_keyword_constant_access_with_wrong_case() {
    expect_error(
        "<?php echo RegexIterator::match;",
        "Undefined class constant: RegexIterator::match",
    );
}

/// Verifies that a non-name token (an operator) after `->` is still rejected even though
/// semi-reserved keywords are now accepted as member names.
#[test]
fn test_error_operator_after_arrow_is_rejected() {
    expect_error(
        "<?php $o = 1; echo $o->+;",
        "Expected property or method name after '->'",
    );
}

/// Verifies that writing a `public private(set)` property from outside the class is rejected,
/// while reading it (not shown) is allowed.
#[test]
fn test_error_asymmetric_visibility_external_write() {
    expect_error(
        "<?php class C { public private(set) int $v = 1; } $c = new C(); $c->v = 9;",
        "Cannot access private property: C::v",
    );
}

/// Verifies that pushing onto a `private(set)` array property from outside the class is rejected.
/// Indirect array modification is a write and must honor the `set` visibility (PHP 8.4).
#[test]
fn test_error_asymmetric_visibility_external_array_push() {
    expect_error(
        "<?php class C { public private(set) array $items = []; } $c = new C(); $c->items[] = 1;",
        "Cannot access private property: C::items",
    );
}

/// Verifies that an indexed write to a `private(set)` array property from outside the class is
/// rejected, honoring the `set` visibility (PHP 8.4).
#[test]
fn test_error_asymmetric_visibility_external_array_index_write() {
    expect_error(
        "<?php class C { public private(set) array $items = []; } $c = new C(); $c->items['k'] = 1;",
        "Cannot access private property: C::items",
    );
}

/// Verifies that a `set` visibility weaker than the `get` visibility is rejected.
#[test]
fn test_error_asymmetric_visibility_set_weaker_than_get() {
    expect_error(
        "<?php class C { private public(set) int $v = 1; }",
        "Asymmetric set visibility must not be weaker than the get visibility",
    );
}

/// Verifies that asymmetric visibility on an untyped property is rejected.
#[test]
fn test_error_asymmetric_visibility_requires_type() {
    expect_error(
        "<?php class C { public private(set) $v = 1; }",
        "Property with asymmetric visibility must have a type",
    );
}

/// Verifies that asymmetric visibility on a static property is rejected.
#[test]
fn test_error_asymmetric_visibility_on_static_property() {
    expect_error(
        "<?php class C { public private(set) static int $v = 1; }",
        "Static property may not declare asymmetric visibility",
    );
}

/// Verifies that writing a promoted `public private(set)` constructor property from outside the
/// class is rejected with the same diagnostic as the ordinary declaration (issue #823).
#[test]
fn test_error_promoted_asymmetric_visibility_external_write() {
    expect_error(
        "<?php class C { public function __construct(public private(set) int $v) {} } $c = new C(1); $c->v = 9;",
        "Cannot access private property: C::v",
    );
}

/// Verifies that writing a promoted `protected(set)` constructor property from outside the class
/// hierarchy is rejected, like the ordinary `public protected(set)` declaration.
#[test]
fn test_error_promoted_protected_set_visibility_external_write() {
    expect_error(
        "<?php class C { public function __construct(public protected(set) string $n) {} } $c = new C('a'); $c->n = 'b';",
        "Cannot access protected property: C::n",
    );
}

/// Verifies that a promoted property's `set` visibility may not be weaker than its read
/// visibility, matching the ordinary declaration check.
#[test]
fn test_error_promoted_asymmetric_visibility_set_weaker_than_get() {
    expect_error(
        "<?php class C { public function __construct(private public(set) int $v) {} }",
        "Asymmetric set visibility must not be weaker than the get visibility",
    );
}

/// Verifies that asymmetric visibility on an untyped promoted property is rejected.
#[test]
fn test_error_promoted_asymmetric_visibility_requires_type() {
    expect_error(
        "<?php class C { public function __construct(private(set) $v) {} }",
        "Property with asymmetric visibility must have a type",
    );
}

/// Verifies that a promoted constructor parameter rejects a second `(set)` visibility.
#[test]
fn test_error_promoted_duplicate_set_visibility() {
    expect_error(
        "<?php class C { public function __construct(private(set) protected(set) int $v) {} }",
        "Duplicate parameter set visibility",
    );
}

/// Verifies incompatible same-named constants from multiple traits reject class composition.
#[test]
fn test_error_incompatible_trait_constant_composition() {
    expect_error(
        "<?php trait Left { public const VALUE = 1; } trait Right { public const VALUE = 2; } class UsesBoth { use Left, Right; }",
        "class UsesBoth has incompatible duplicate trait constant 'VALUE'",
    );
}

/// Verifies a write to a private property the RECEIVER'S OWN class declares is still refused.
///
/// php raises `Cannot access private property Base::$p` here, and step 1 of php's resolution
/// already took the one scope that may reach the slot. Making a strict ancestor's private name
/// writable as a dynamic property must not make this one writable too.
#[test]
fn test_error_write_to_own_class_private_property_from_global_scope() {
    for source in [
        "<?php class Base { private $p = 1; } $b = new Base(); $b->p = 2;",
        "<?php class Base { private readonly int $p; public function __construct() { $this->p = 1; } } $b = new Base(); $b->p = 2;",
    ] {
        expect_error(source, "Cannot access private property: Base::p");
    }
}

/// Verifies a write to a protected property from an unrelated scope is still refused.
#[test]
fn test_error_write_to_protected_property_from_an_unrelated_scope() {
    for source in [
        "<?php class Base { protected $q = 1; } $b = new Base(); $b->q = 2;",
        "<?php class Base { protected readonly int $q; public function __construct() { $this->q = 1; } } $b = new Base(); $b->q = 2;",
    ] {
        expect_error(source, "Cannot access protected property: Base::q");
    }
}

/// Verifies `unset()` on a private property the receiver's own class declares is still refused.
///
/// php raises the same access `Error` for `unset()` as for a write. The scope-dynamic arm added
/// for a strict ancestor's private name must not swallow this one, which is a different
/// resolution entirely.
#[test]
fn test_error_unset_own_class_private_property_from_global_scope() {
    expect_error(
        "<?php class Base { private $p = 1; } $b = new Base(); unset($b->p);",
        "Cannot access private property: Base::p",
    );
}

/// Verifies binding a reference to a private property from an unrelated scope is refused.
///
/// A reference hands the caller the ADDRESS of the storage, which is the widest exposure a
/// property access has, so the refusal has to hold there too.
#[test]
fn test_error_reference_binding_to_a_private_property_from_global_scope() {
    expect_error(
        "<?php class Base { private $p = 1; } $b = new Base(); $r = &$b->p;",
        "Cannot access private property: Base::p",
    );
}

/// Verifies an ARRAY-ELEMENT write through a scope-dynamic name is refused with a precise
/// diagnostic, and without resolving the ancestor's slot.
///
/// `$obj->p[] = v` reads the property's container, mutates it and publishes it back, which needs
/// storage the element write can address for the whole operation. For a name php resolves to a
/// dynamic property that container is not a slot at all, and resolving one anyway would select a
/// strict ancestor's private storage and then refine ITS inferred type from a write that never
/// reaches it.
#[test]
fn test_error_array_element_write_to_a_scope_dynamic_property() {
    expect_error(
        "<?php class Base { private $p = []; } class Child extends Base { \
         public function go() { $this->p[] = 1; } } (new Child())->go();",
        "Cannot write an array element through Child::p from this scope",
    );
}

/// Verifies a `readonly` class COMPILES the write a strict ancestor's private name resolves to.
///
/// A `readonly` class carries php's no-dynamic-properties flag, so php answers this write with
/// `Cannot create dynamic property ROChild::$p`; the throw is a runtime `Error`, not a compile
/// error. `tests/codegen/objects/property_access/mutations.rs` pins the thrown message.
#[test]
fn test_readonly_class_compiles_dynamic_property_creation_for_a_runtime_error() {
    expect_no_error(
        "<?php readonly class ROBase { private string $p; \
         public function __construct() { $this->p = 'base'; } } \
         readonly class ROChild extends ROBase {} \
         $c = new ROChild(); $c->p = 'x';",
    );
}

/// A late-bound constructor cannot promise direct writable storage for an element argument.
#[test]
fn test_error_new_static_rejects_array_element_reference_argument() {
    expect_error(
        "<?php class Factory { public function __construct(mixed &$value) {} public static function make(array &$items): object { return new static($items['k']); } } $items = ['k' => 1]; Factory::make($items);",
        "new static() cannot bind an array element by reference because the runtime constructor target is late-bound",
    );
}

/// A runtime class name has no signature that can safely bind an element reference.
#[test]
fn test_error_dynamic_constructor_rejects_array_element_reference_argument() {
    expect_error(
        "<?php class DynamicRefCtor { public function __construct(mixed &$value) {} } $class = $argc > 1 ? 'DynamicRefCtor' : 'DynamicRefCtor'; $items = ['k' => 1]; new $class($items['k']);",
        "Dynamic constructor cannot bind an array element by reference because its runtime signature is unknown",
    );
}

/// A repeated member modifier is refused with php 8.5's message, on properties, methods and
/// constants alike (#2502). A second read or write visibility is an access type repeat.
#[test]
fn test_error_repeated_member_modifiers_use_php_messages() {
    for (member, message) in [
        ("public public $p;", "Multiple access type modifiers are not allowed"),
        ("protected private $p;", "Multiple access type modifiers are not allowed"),
        ("public public function m() {}", "Multiple access type modifiers are not allowed"),
        ("public public const C = 1;", "Multiple access type modifiers are not allowed"),
        ("public private(set) protected(set) int $p;", "Multiple access type modifiers are not allowed"),
        ("static static $p;", "Multiple static modifiers are not allowed"),
        ("static static function m() {}", "Multiple static modifiers are not allowed"),
        ("public static static function m() {}", "Multiple static modifiers are not allowed"),
        ("public readonly readonly int $p;", "Multiple readonly modifiers are not allowed"),
        ("final final public function m() {}", "Multiple final modifiers are not allowed"),
        ("final final const C = 1;", "Multiple final modifiers are not allowed"),
        ("abstract abstract function m();", "Multiple abstract modifiers are not allowed"),
        ("public public static static $p;", "Multiple access type modifiers are not allowed"),
        ("final static final function m() {}", "Multiple final modifiers are not allowed"),
    ] {
        expect_error(&format!("<?php\nabstract class A {{ {member} }}\necho \"ok\\n\";\n"), message);
    }
    expect_error(
        "<?php\ninterface I { public public function m(); }\n",
        "Multiple access type modifiers are not allowed",
    );
}

/// A modifier a member kind cannot take is named in php 8.5's message, checked in source order
/// before repeats: `static static const` reports the misplaced `static` (#2501).
#[test]
fn test_error_misplaced_member_modifiers_use_php_messages() {
    for (member, message) in [
        ("static const X = 1;", "Cannot use the static modifier on a class constant"),
        ("readonly const X = 1;", "Cannot use the readonly modifier on a class constant"),
        ("abstract const X = 1;", "Cannot use the abstract modifier on a class constant"),
        ("static static const X = 1;", "Cannot use the static modifier on a class constant"),
        ("public static private const X = 1;", "Cannot use the static modifier on a class constant"),
        ("private(set) const X = 1;", "Cannot use the private(set) modifier on a class constant"),
        ("readonly function m() {}", "Cannot use the readonly modifier on a method"),
        ("readonly readonly function m() {}", "Cannot use the readonly modifier on a method"),
        ("private(set) function m() {}", "Cannot use the private(set) modifier on a method"),
    ] {
        expect_error(&format!("<?php\nclass A {{ {member} }}\n"), message);
    }
    expect_error(
        "<?php\ninterface I { static const X = 1; }\n",
        "Cannot use the static modifier on a class constant",
    );
}

/// Members whose modifiers php 8.5 accepts still compile: one visibility with a write
/// visibility, and `final` on a constant.
#[test]
fn test_valid_member_modifier_combinations_still_compile() {
    expect_no_error(
        "<?php\nclass A { public private(set) int $p = 1; final public const C = 1; public static function m() {} }\n",
    );
}
