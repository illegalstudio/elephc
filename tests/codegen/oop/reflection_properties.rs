//! Purpose:
//! End-to-end codegen tests for ReflectionProperty value accessors on supported
//! object-property storage.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Covers explicit object arguments for public and non-public instance properties.
//! - Covers runtime-held public instance property reflectors.
//! - Covers static properties where PHP permits omitted or ignored object args.
//! - Covers Reflection visibility bypass for instance and inline static properties.

use super::*;

/// Verifies `ReflectionProperty::getValue()` and `setValue()` read and write
/// public instance properties for inline reflectors with explicit object args,
/// including reflectors returned by `ReflectionClass::getProperty()`.
#[test]
fn test_reflection_property_value_accessors_for_public_instance_properties() {
    let out = compile_and_run(
        r#"<?php
class ReflectValueAccessTarget {
    public int $count = 1;
    public string $label = "old";
}

$target = new ReflectValueAccessTarget();
echo (new ReflectionProperty(ReflectValueAccessTarget::class, "count"))->getValue($target);
(new ReflectionProperty(ReflectValueAccessTarget::class, "count"))->setValue($target, 7);
echo ":" . $target->count;
echo ":" . (new ReflectionProperty(ReflectValueAccessTarget::class, "label"))->getValue($target);
(new ReflectionProperty(ReflectValueAccessTarget::class, "label"))->setValue($target, "new");
echo ":" . $target->label;
echo ":" . (new ReflectionClass(ReflectValueAccessTarget::class))->getProperty("count")->getValue($target);
(new ReflectionClass(ReflectValueAccessTarget::class))->getProperty("count")->setValue($target, 11);
echo ":" . $target->count;
echo ":" . (new ReflectionProperty(ReflectValueAccessTarget::class, "count"))->getValue(object: $target);
(new ReflectionClass(ReflectValueAccessTarget::class))->getProperty("count")->setValue(value: 13, object: $target);
echo ":" . $target->count;
"#,
    );
    assert_eq!(out, "1:7:old:new:7:11:11:13");
}

/// Verifies `ReflectionProperty::getValue()` and `setValue()` read and write
/// public static properties for inline reflectors.
#[test]
fn test_reflection_property_value_accessors_for_public_static_properties() {
    let out = compile_and_run(
        r#"<?php
class ReflectStaticValueAccessTarget {
    public static int $count = 2;
    public static string $label = "old";
}

echo (new ReflectionProperty(ReflectStaticValueAccessTarget::class, "count"))->getValue();
(new ReflectionProperty(ReflectStaticValueAccessTarget::class, "count"))->setValue(null, 17);
echo ":" . ReflectStaticValueAccessTarget::$count;
ReflectStaticValueAccessTarget::$count = 19;
echo ":" . (new ReflectionProperty(ReflectStaticValueAccessTarget::class, "count"))->getValue(object: null);
echo ":" . (new ReflectionClass(ReflectStaticValueAccessTarget::class))->getProperty("label")->getValue(null);
(new ReflectionClass(ReflectStaticValueAccessTarget::class))->getProperty("label")->setValue(null, "new");
echo ":" . ReflectStaticValueAccessTarget::$label;
(new ReflectionClass(ReflectStaticValueAccessTarget::class))->getProperty("count")->setValue(object: null, value: 23);
echo ":" . ReflectStaticValueAccessTarget::$count;
"#,
    );
    assert_eq!(out, "2:17:19:old:new:23");
}

/// Verifies `ReflectionProperty::isInitialized()` observes typed instance
/// property initialization without reading the property value.
#[test]
fn test_reflection_property_is_initialized_for_instance_properties() {
    let out = compile_and_run(
        r#"<?php
class ReflectInitializedInstanceTarget {
    public int $typed;
    public ?string $nullable = null;
    public $implicit;
    private int $hidden;

    public function __construct() {
        $this->hidden = 7;
    }
}

$target = new ReflectInitializedInstanceTarget();
$typed = new ReflectionProperty(ReflectInitializedInstanceTarget::class, "typed");
echo $typed->isInitialized($target) ? "bad" : "uninit";
$target->typed = 3;
echo ":" . ($typed->isInitialized(object: $target) ? "typed" : "bad");
echo ":" . ((new ReflectionProperty(ReflectInitializedInstanceTarget::class, "nullable"))->isInitialized($target) ? "nullable" : "bad");
echo ":" . ((new ReflectionClass(ReflectInitializedInstanceTarget::class))->getProperty("implicit")->isInitialized($target) ? "implicit" : "bad");
echo ":" . ((new ReflectionProperty(ReflectInitializedInstanceTarget::class, "hidden"))->isInitialized($target) ? "hidden" : "bad");
"#,
    );
    assert_eq!(out, "uninit:typed:nullable:implicit:hidden");
}

/// Verifies `ReflectionProperty::isInitialized()` observes static-property
/// initialization while bypassing property visibility.
#[test]
fn test_reflection_property_is_initialized_for_static_properties() {
    let out = compile_and_run(
        r#"<?php
class ReflectInitializedStaticTarget {
    public static int $typed;
    public static ?string $nullable = null;
    private static int $hidden;

    public static function initHidden(): void {
        self::$hidden = 7;
    }
}

$typed = new ReflectionProperty(ReflectInitializedStaticTarget::class, "typed");
echo $typed->isInitialized() ? "bad" : "uninit";
ReflectInitializedStaticTarget::$typed = 3;
echo ":" . ($typed->isInitialized(object: null) ? "typed" : "bad");
echo ":" . ((new ReflectionProperty(ReflectInitializedStaticTarget::class, "nullable"))->isInitialized() ? "nullable" : "bad");
$hidden = (new ReflectionClass(ReflectInitializedStaticTarget::class))->getProperty("hidden");
echo ":" . ($hidden->isInitialized() ? "bad" : "hidden-uninit");
ReflectInitializedStaticTarget::initHidden();
echo ":" . ($hidden->isInitialized() ? "hidden" : "bad");
"#,
    );
    assert_eq!(out, "uninit:typed:nullable:hidden-uninit:hidden");
}

/// Verifies ReflectionProperty static value access bypasses visibility for
/// private and protected properties when the reflected target is statically known.
#[test]
fn test_reflection_property_value_accessors_bypass_static_visibility() {
    let out = compile_and_run(
        r#"<?php
class ReflectHiddenStaticValueAccessTarget {
    private static int $count = 4;
    protected static string $label = "old";

    public static function count(): int { return self::$count; }
    public static function label(): string { return self::$label; }
}

echo (new ReflectionProperty(ReflectHiddenStaticValueAccessTarget::class, "count"))->getValue();
(new ReflectionProperty(ReflectHiddenStaticValueAccessTarget::class, "count"))->setValue(null, 8);
echo ":" . ReflectHiddenStaticValueAccessTarget::count();

$label = (new ReflectionClass(ReflectHiddenStaticValueAccessTarget::class))->getProperty("label");
echo ":" . $label->getValue(null);
$label->setValue(object: null, value: "new");
echo ":" . ReflectHiddenStaticValueAccessTarget::label();
"#,
    );
    assert_eq!(out, "4:8:old:new");
}

/// Verifies static ReflectionProperty objects selected from `getProperties()`
/// with known indexes can read and write their reflected static storage.
#[test]
fn test_reflection_property_value_accessors_for_indexed_static_property_lists() {
    let out = compile_and_run(
        r#"<?php
class ReflectListedStaticValueAccessTarget {
    private static int $count = 4;
    protected static string $label = "old";

    public static function count(): int { return self::$count; }
    public static function label(): string { return self::$label; }
}

$count = (new ReflectionClass(ReflectListedStaticValueAccessTarget::class))->getProperties()[0];
echo $count->getName() . ":" . $count->getValue();
$count->setValue(null, 8);
echo ":" . ReflectListedStaticValueAccessTarget::count();

$ref = new ReflectionClass(ReflectListedStaticValueAccessTarget::class);
$label = $ref->getProperties()[1];
echo ":" . $label->getName() . ":" . $label->getValue(null);
$label->setValue(null, "new");
echo ":" . ReflectListedStaticValueAccessTarget::label();
"#,
    );
    assert_eq!(out, "count:4:8:label:old:new");
}

/// Verifies `ReflectionClass::getProperties()` applies modifier filters and
/// that filtered static property entries retain direct value accessor support.
#[test]
fn test_reflection_property_value_accessors_for_filtered_static_property_lists() {
    let out = compile_and_run(
        r#"<?php
class ReflectFilteredStaticValueAccessTarget {
    public int $instance = 1;
    private static int $count = 4;
    protected static string $label = "old";

    public static function count(): int { return self::$count; }
    public static function label(): string { return self::$label; }
    public function touch(): void {}
    private function secret(): void {}
    protected static function helper(): void {}
}

$ref = new ReflectionClass(ReflectFilteredStaticValueAccessTarget::class);
$static = $ref->getProperties(ReflectionProperty::IS_STATIC);
echo count($static) . ":" . $static[0]->getName();

$count = $ref->getProperties(ReflectionProperty::IS_STATIC)[0];
echo ":" . $count->getValue();
$count->setValue(null, 8);
echo ":" . ReflectFilteredStaticValueAccessTarget::count();

$label = $ref->getProperties(filter: ReflectionProperty::IS_PROTECTED)[0];
echo ":" . $label->getName() . ":" . $label->getValue(null);
$label->setValue(null, "new");
echo ":" . ReflectFilteredStaticValueAccessTarget::label();

$public = $ref->getProperties(...["filter" => ReflectionProperty::IS_PUBLIC]);
$none = $ref->getProperties(0);
echo ":" . count($public) . ":" . $public[0]->getName() . ":" . count($none);

$staticMethods = $ref->getMethods(ReflectionMethod::IS_STATIC);
$privateMethods = $ref->getMethods(filter: ReflectionMethod::IS_PRIVATE);
$noMethods = $ref->getMethods(0);
echo ":" . count($staticMethods) . ":" . count($privateMethods) . ":" . count($noMethods);
"#,
    );
    assert_eq!(out, "2:count:4:8:label:old:new:1:instance:0:3:1:0");
}

/// Verifies runtime-held `ReflectionClass` objects apply dynamic member filters
/// without degrading returned reflector elements to unusable mixed payloads.
#[test]
fn test_reflection_class_runtime_member_filters_return_usable_reflectors() {
    let out = compile_and_run(
        r#"<?php
class ReflectRuntimeFilteredMemberTarget {
    public int $instance = 1;
    private static int $count = 4;
    protected static string $label = "old";

    public function touch(): void {}
    private function secret(): void {}
    protected static function helper(): void {}
}

function inspect_members(ReflectionClass $ref, int $propertyFilter, int $methodFilter): void {
    $props = $ref->getProperties($propertyFilter);
    echo count($props) . ":" . $props[0]->getName() . ":" . $props[1]->getName();

    $methods = $ref->getMethods($methodFilter);
    echo ":" . count($methods) . ":" . $methods[0]->getName() . ":" . $methods[0]->isPrivate();
}

inspect_members(
    new ReflectionClass(ReflectRuntimeFilteredMemberTarget::class),
    ReflectionProperty::IS_STATIC,
    ReflectionMethod::IS_PRIVATE
);
"#,
    );
    assert_eq!(out, "2:count:label:1:secret:1");
}

/// Verifies ReflectionClass static property value helpers bypass visibility and
/// operate on the same live static storage as direct class methods.
#[test]
fn test_reflection_class_static_value_accessors_bypass_visibility() {
    let out = compile_and_run(
        r#"<?php
class ReflectClassHiddenStaticValueTarget {
    private static int $count = 5;
    protected static string $label = "old";

    public static function count(): int { return self::$count; }
    public static function label(): string { return self::$label; }
}

$ref = new ReflectionClass(ReflectClassHiddenStaticValueTarget::class);
echo $ref->getStaticPropertyValue("count");
$ref->setStaticPropertyValue("count", 9);
echo ":" . ReflectClassHiddenStaticValueTarget::count();
echo ":" . $ref->getStaticPropertyValue("label");
$ref->setStaticPropertyValue(name: "label", value: "new");
echo ":" . ReflectClassHiddenStaticValueTarget::label();

$props = $ref->getStaticProperties();
echo ":" . $props["count"];
echo ":" . $props["label"];
"#,
    );
    assert_eq!(out, "5:9:old:new:9:new");
}

/// Verifies runtime-held `ReflectionClass` objects expose materialized AOT
/// static-property values and omit uninitialized typed static properties.
#[test]
fn test_reflection_class_runtime_static_properties_materialize_aot_values() {
    let out = compile_and_run(
        r#"<?php
class ReflectRuntimeStaticPropertiesTarget {
    public static int $count = 2;
    private static string $label = "old";
    public static ?string $nullable = null;
    public static int $unset;

    public static function rename(string $value): void {
        self::$label = $value;
    }
}

function inspect_static_props(ReflectionClass $ref): void {
    $props = $ref->getStaticProperties();
    echo count($props);
    echo ":" . $props["count"];
    echo ":" . $props["label"];
    echo ":" . (array_key_exists("nullable", $props) && $props["nullable"] === null ? "null" : "bad");
    echo ":" . ($props["unset"] ?? "missing");
    echo ":" . $ref->getStaticPropertyValue("count", "fallback");
    echo ":" . ($ref->getStaticPropertyValue("nullable", "fallback") === null ? "null" : "bad");
    echo ":" . $ref->getStaticPropertyValue("missing", "fallback");
}

ReflectRuntimeStaticPropertiesTarget::$count = 5;
ReflectRuntimeStaticPropertiesTarget::rename("new");
inspect_static_props(new ReflectionClass(ReflectRuntimeStaticPropertiesTarget::class));
"#,
    );
    assert_eq!(out, "3:5:new:null:missing:5:null:fallback");
}

/// Verifies runtime-held static `ReflectionProperty` objects can read
/// materialized static values and report initialization from their declaring class.
#[test]
fn test_reflection_property_runtime_static_reflectors_read_materialized_values() {
    let out = compile_and_run(
        r#"<?php
class ReflectRuntimeStaticValuePropertyTarget {
    public static int $count = 2;
    private static string $label = "old";
    public static int $unset;

    public static function rename(string $value): void {
        self::$label = $value;
    }
}

function inspect_static_reflectors(ReflectionProperty $count, ReflectionProperty $label, ReflectionProperty $unset): void {
    echo $count->getValue();
    echo ":" . ($count->isInitialized() ? "count" : "bad");
    echo ":" . $label->getValue(null);
    echo ":" . ($label->isInitialized(object: null) ? "label" : "bad");
    echo ":" . ($unset->isInitialized() ? "bad" : "unset");
}

ReflectRuntimeStaticValuePropertyTarget::$count = 7;
ReflectRuntimeStaticValuePropertyTarget::rename("new");
inspect_static_reflectors(
    new ReflectionProperty(ReflectRuntimeStaticValuePropertyTarget::class, "count"),
    new ReflectionProperty(ReflectRuntimeStaticValuePropertyTarget::class, "label"),
    new ReflectionProperty(ReflectRuntimeStaticValuePropertyTarget::class, "unset")
);
"#,
    );
    assert_eq!(out, "7:count:new:label:unset");
}

/// Verifies runtime-held `ReflectionProperty` objects can read and write public
/// instance properties through their retained property names.
#[test]
fn test_reflection_property_value_accessors_for_runtime_instance_reflectors() {
    let out = compile_and_run(
        r#"<?php
class ReflectRuntimeValueAccessTarget {
    public int $count = 4;
    public string $label = "old";
}

$target = new ReflectRuntimeValueAccessTarget();
$count = new ReflectionProperty(ReflectRuntimeValueAccessTarget::class, "count");
echo $count->getValue($target);
$count->setValue($target, 8);
echo ":" . $target->count;

$listed = (new ReflectionClass(ReflectRuntimeValueAccessTarget::class))->getProperties()[1];
echo ":" . $listed->getName();
echo ":" . $listed->getValue($target);
$listed->setValue($target, "new");
echo ":" . $target->label;
"#,
    );
    assert_eq!(out, "4:8:label:old:new");
}

/// Verifies public ReflectionProperty metadata and raw accessors share the reflected backing slot.
#[test]
fn test_reflection_property_public_metadata_and_raw_value_accessors() {
    let out = compile_and_run(
        r#"<?php
class ReflectRawValueAccessTarget {
    private int $count = 4;

    public function count(): int { return $this->count; }
}

class ReflectRawHookAccessTarget {
    public int $value {
        get => $this->value * 10;
        set { $this->value = $value + 1; }
    }

    public function __construct() { $this->value = 1; }
}

$target = new ReflectRawValueAccessTarget();
$property = new ReflectionProperty(ReflectRawValueAccessTarget::class, "count");
echo $property->class . ":" . $property->name . ":" . $property->getRawValue($target);
$property->setRawValue($target, 8);
echo ":" . $target->count();
$property->setRawValueWithoutLazyInitialization($target, 12);
echo ":" . $target->count();

$hookedTarget = new ReflectRawHookAccessTarget();
$hookedProperty = new ReflectionProperty(ReflectRawHookAccessTarget::class, "value");
echo ":" . $hookedTarget->value . ":" . $hookedProperty->getRawValue($hookedTarget);
$hookedProperty->setRawValue($hookedTarget, 4);
echo ":" . $hookedTarget->value . ":" . $hookedProperty->getRawValue($hookedTarget);
$hookedProperty->setRawValueWithoutLazyInitialization($hookedTarget, 5);
echo ":" . $hookedTarget->value . ":" . $hookedProperty->getRawValue($hookedTarget);
"#,
    );
    assert_eq!(
        out,
        "ReflectRawValueAccessTarget:count:4:8:12:20:2:40:4:50:5"
    );
}

/// A known reflector with a runtime-shaped receiver must use ReflectionProperty's runtime method
/// path instead of attaching a physical slot to a boxed Mixed operand.
#[test]
fn test_reflection_property_known_target_accepts_mixed_receiver() {
    let out = compile_and_run(
        r#"<?php
class ReflectMixedReceiverTarget {
    public int $count = 4;
}

function read_reflected_count(mixed $target): mixed {
    return (new ReflectionProperty(ReflectMixedReceiverTarget::class, "count"))->getValue($target);
}

function write_reflected_count(mixed $target): void {
    (new ReflectionProperty(ReflectMixedReceiverTarget::class, "count"))->setValue($target, 9);
}

$target = new ReflectMixedReceiverTarget();
echo read_reflected_count($target);
write_reflected_count($target);
echo ":" . $target->count;
"#,
    );
    assert_eq!(out, "4:9");
}

/// Verifies ReflectionProperty value access bypasses visibility for private
/// and protected instance properties, matching PHP's Reflection behavior.
#[test]
fn test_reflection_property_value_accessors_bypass_instance_visibility() {
    let out = compile_and_run(
        r#"<?php
class ReflectHiddenValueAccessTarget {
    private int $count = 4;
    protected string $label = "old";
}

$target = new ReflectHiddenValueAccessTarget();
$count = new ReflectionProperty(ReflectHiddenValueAccessTarget::class, "count");
echo $count->getValue($target);
$count->setValue($target, 8);
echo ":" . $count->getValue($target);

$label = (new ReflectionClass(ReflectHiddenValueAccessTarget::class))->getProperty("label");
echo ":" . $label->getValue($target);
$label->setValue($target, "new");
echo ":" . $label->getValue($target);
"#,
    );
    assert_eq!(out, "4:8:old:new");
}

/// Verifies `ReflectionProperty::setAccessible()` is a no-op for AOT reflectors.
#[test]
fn test_reflection_property_set_accessible_is_noop_for_aot_properties() {
    let out = compile_and_run(
        r#"<?php
class ReflectPropertyAccessTarget {
    private int $count = 4;
    protected string $label = "old";
}

$target = new ReflectPropertyAccessTarget();
$count = new ReflectionProperty(ReflectPropertyAccessTarget::class, "count");
echo is_null($count->setAccessible(false)) ? "P" : "p";
echo ":" . $count->getValue($target);
$count->setValue($target, 9);
echo ":" . $count->getValue($target);
echo ":";
$label = (new ReflectionClass(ReflectPropertyAccessTarget::class))->getProperty("label");
echo is_null($label->setAccessible(accessible: true)) ? "L" : "l";
echo ":" . $label->getValue($target);
"#,
    );
    assert_eq!(out, "P:4:9:L:old");
}

/// Verifies AOT `ReflectionProperty::__toString()` formats retained generated
/// property metadata.
///
/// The union prints as `string|int` although it was DECLARED `int|string`: PHP renders a union
/// from its type mask, which has a fixed order, not from the declaration. Measured on 8.5.10,
/// where this exact class answers `Property [ public string|int $union ]`. This test pinned the
/// declared order until #1080.
#[test]
fn test_reflection_property_to_string_formats_aot_metadata() {
    let out = compile_and_run(
        r#"<?php
class ReflectPropertyStringTarget {
    public int $id = 7;
    protected static string $label = "ok";
    private $implicit;
    public int|string $union;
}

echo (new ReflectionProperty(ReflectPropertyStringTarget::class, "id"))->__toString();
echo "|";
echo (new ReflectionProperty(ReflectPropertyStringTarget::class, "label"))->__toString();
echo "|";
echo (new ReflectionProperty(ReflectPropertyStringTarget::class, "implicit"))->__toString();
echo "|";
echo (new ReflectionProperty(ReflectPropertyStringTarget::class, "union"))->__toString();
echo "|";
echo (new ReflectionClass(ReflectPropertyStringTarget::class))->getProperty("label")->__toString();
"#,
    );
    assert_eq!(
        out,
        "Property [ public int $id = 7 ]|Property [ protected static string $label = 'ok' ]|Property [ private $implicit = NULL ]|Property [ public string|int $union ]|Property [ protected static string $label = 'ok' ]"
    );
}

/// Verifies AOT `ReflectionProperty::hasHooks()` and `getHooks()` expose
/// concrete property hook metadata as ReflectionMethod objects.
#[test]
fn test_reflection_property_get_hooks_formats_aot_hook_metadata() {
    let out = compile_and_run(
        r#"<?php
class ReflectPropertyHookMetadataTarget {
    public int $raw = 2;
    public int $doubled {
        get { return $this->raw * 2; }
        set { $this->raw = $value; }
    }
    public int $readonlyHook {
        get => $this->raw + 1;
    }
    public int $plain = 5;
}

$hooked = new ReflectionProperty(ReflectPropertyHookMetadataTarget::class, "doubled");
$readonly = new ReflectionProperty(ReflectPropertyHookMetadataTarget::class, "readonlyHook");
$plain = new ReflectionProperty(ReflectPropertyHookMetadataTarget::class, "plain");
$getCase = PropertyHookType::Get;
$setCase = PropertyHookType::Set;
$caseList = PropertyHookType::cases();

echo count($caseList) . ":" . $caseList[0]->value . ":";
echo PropertyHookType::from("set")->name . ":";
echo (PropertyHookType::tryFrom("missing") === null ? "T" : "t") . ":";
echo ($hooked->hasHooks() ? "H" : "h") . ":";
$hooks = $hooked->getHooks();
echo count($hooks) . ":" . $hooks["get"]->getName() . ":" . $hooks["set"]->getName() . ":";
echo $hooks["get"]->getDeclaringClass()->getName() . ":";
echo $hooks["get"]->getNumberOfParameters() . ":";
echo $hooks["set"]->getNumberOfParameters() . ":" . $hooks["set"]->getParameters()[0]->getName() . ":";
echo ($hooked->hasHook($getCase) ? "G" : "g") . ":";
echo ($hooked->hasHook(type: $setCase) ? "S" : "s") . ":";
$get = $hooked->getHook($getCase);
$set = $hooked->getHook(type: $setCase);
echo $get->getName() . ":" . $set->getName() . ":";
echo ($readonly->hasHooks() ? "R" : "r") . ":";
$readonlyHooks = $readonly->getHooks();
echo count($readonlyHooks) . ":" . $readonlyHooks["get"]->getName() . ":";
echo ($readonly->hasHook($getCase) ? "RG" : "rg") . ":";
echo ($readonly->hasHook($setCase) ? "bad" : "RS") . ":";
echo ($readonly->getHook($setCase) === null ? "N" : "n") . ":";
echo ($plain->hasHooks() ? "bad" : "plain") . ":" . count($plain->getHooks());
"#,
    );
    assert_eq!(
        out,
        "2:get:Set:T:H:2:$doubled::get:$doubled::set:ReflectPropertyHookMetadataTarget:0:1:value:G:S:$doubled::get:$doubled::set:R:1:$readonlyHook::get:RG:RS:N:plain:0"
    );
}

/// `ReflectionProperty::getValue()`/`setValue()` reach private and protected properties, as php
/// 8.1+ does without `setAccessible()`, when the reflector was built from a runtime name.
///
/// Those bodies read `$object->{$this->name}` with `ReflectionProperty` as their lexical class,
/// which raised "Cannot access private property". Expected output is `php -n` 8.5's.
#[test]
fn test_reflection_property_runtime_name_reaches_non_public_properties() {
    let out = compile_and_run(
        r#"<?php
class RpBase { private int $hidden = 1; protected string $prot = 'p'; }
class RpKid extends RpBase { private string $secret = 's'; }
function rp(string $c, string $p): ReflectionProperty { return new ReflectionProperty($c, $p); }
$k = new RpKid();
$r = rp('RpKid', 'secret');
echo $r->getValue($k);
$r->setValue($k, 'changed');
echo $r->getValue($k);
$p = rp('RpKid', 'prot');
echo $p->getValue($k);
$p->setValue($k, 'q');
echo $p->getValue($k);
$h = new ReflectionProperty('RpBase', 'hidden');
echo $h->getValue($k);
$h->setValue($k, 5);
echo $h->getValue($k), "\n";
"#,
    );
    assert_eq!(out, "schangedpq15\n");
}

/// `setRawValue()` on a reflector known only at run time stores into the backing slot without
/// running the property's set hook, while `setValue()` and a plain write still run it
/// (Symfony's `Request::initialize()` sets its hooked properties this way). A hook that itself
/// reflects another property, raw or not, neither loses nor leaks the distinction.
#[test]
fn test_reflection_set_raw_value_skips_the_set_hook_for_a_runtime_property() {
    let out = compile_and_run(
        r#"<?php
class RawHooked {
    public int $y { set { echo "hookY "; $this->y = $value; } }
    public int $x { set {
        echo "hookX ";
        $this->x = $value;
        $r = new ReflectionProperty(self::class, 'y');
        $r->setRawValue($this, $value + 1);
        $r->setValue($this, $value + 2);
    } }
    public static function raw(self $o, string $n, mixed $v): void {
        static $c;
        $r = $c[$n] ??= new ReflectionProperty(self::class, $n);
        $r->setRawValue($o, $v);
    }
    public static function hooked(self $o, string $n, mixed $v): void {
        $r = new ReflectionProperty(self::class, $n);
        $r->setValue($o, $v);
    }
}
$b = new RawHooked;
RawHooked::raw($b, 'x', 7); echo $b->x, "\n";
RawHooked::hooked($b, 'x', 8); echo $b->x, ",", $b->y, "\n";
RawHooked::raw($b, 'y', 9); echo $b->y, "\n";
RawHooked::raw($b, 'x', 1); echo $b->x, ",", $b->y, "\n";
$b->x = 10; echo $b->x, ",", $b->y, "\n";
"#,
    );
    assert_eq!(out, "7\nhookX hookY 8,10\n9\n1,9\nhookX hookY 10,12\n");
}
