//! Purpose:
//! End-to-end regressions for the PHP patterns a framework's compiled code exercises: named
//! attributes read through reflection, metadata mapping arrays handed to typed constructors,
//! repeated Mixed property reads, lazy container factories, object identity, chained service
//! getters keeping a wider override ABI, nullable numeric option coercion and a statically
//! required declaration file.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data` through Rust's test harness.
//!
//! Key details:
//! - Fixtures are standalone PHP and name nothing from a particular framework, so a compiler
//!   fix can be validated in seconds instead of rebuilding an application.
//! - The bundle cases share one program; a failure names the case through the bundle markers.

use crate::support::*;

/// Runs the small framework-shaped fixtures as one compiled program.
#[test]
fn test_framework_patterns_bundle() {
    assert_bundle(&[
        BundleCase {
            name: "attribute_named_property_arguments",
            source: r#"<?php
class PatternItem {}
#[\Attribute(\Attribute::TARGET_PROPERTY)]
class PatternSetting {
    public readonly array $items;
    public function __construct(
        public readonly ?string $name = null,
        public readonly ?string $schema = null,
        array|PatternItem $items = [],
        public readonly array $options = [],
    ) {
        $this->items = $items instanceof PatternItem ? [$items] : $items;
    }
}
class PatternSubject {
    #[PatternSetting(name: 'pattern_value')]
    public array $fields = [];
}
$prop = new ReflectionProperty(PatternSubject::class, 'fields');
$attr = $prop->getAttributes(PatternSetting::class, \ReflectionAttribute::IS_INSTANCEOF)[0];
$inst = $attr->newInstance();
echo $inst->name, '|', get_debug_type($inst->name), '|', json_encode($attr->getArguments()), "\n";
"#,
            expected: "pattern_value|string|{\"name\":\"pattern_value\"}\n",
        },
        BundleCase {
            name: "attribute_reader_metadata_mapping",
            source: r#"<?php
interface PatternMappingAttribute {}
class PatternMappingItem {}
#[\Attribute(\Attribute::TARGET_PROPERTY)]
class PatternMappingTable implements PatternMappingAttribute {
    public function __construct(
        public readonly ?string $table = null,
        public readonly ?string $schema = null,
        array|PatternMappingItem $columns = [],
    ) {}
}
class PatternMappingDriver {
    public function read(\ReflectionProperty $property): array {
        $instances = [];
        foreach ($property->getAttributes() as $attribute) {
            if (!is_subclass_of($attribute->getName(), PatternMappingAttribute::class)) { continue; }
            $instances[$attribute->getName()] = $attribute->newInstance();
        }
        $table = $instances[PatternMappingTable::class] ?? null;
        return ['name' => $table->table, 'schema' => $table->schema];
    }
}
class PatternMapped {
    #[PatternMappingTable(table: 'pattern_table')]
    public array $values = [];
}
class PatternTableMap {
    public function __construct(public string $name) {}
    public static function fromArray(array $mapping): self { return new self($mapping['name']); }
}
$prop = new ReflectionProperty(PatternMapped::class, 'values');
$mapping = (new PatternMappingDriver())->read($prop);
$map = PatternTableMap::fromArray($mapping);
echo $map->name, '|', get_debug_type($map->name), "\n";
"#,
            expected: "pattern_table|string\n",
        },
        BundleCase {
            name: "repeated_mixed_property_reads",
            source: r#"<?php
class PatternReadSubject { public string $name = 'read_name'; public ?string $schema = null; }
function patternReadThree(mixed $o): array { return [$o->name, $o->name, $o->schema]; }
$vals = patternReadThree(new PatternReadSubject());
echo get_debug_type($vals[0]), ':', $vals[0], '|', get_debug_type($vals[1]), ':', $vals[1], '|', get_debug_type($vals[2]), ':', $vals[2] === null ? 'null' : $vals[2], "\n";
"#,
            expected: "string:read_name|string:read_name|null:null\n",
        },
        BundleCase {
            name: "nested_associative_literal",
            source: r#"<?php
class PatternNestedSubject { public string $name = 'nested_name'; }
function patternNested(mixed $o): array { return ['outer' => ['name' => $o->name]]; }
$nested = patternNested(new PatternNestedSubject());
echo $nested['outer']['name'], '|', get_debug_type($nested['outer']['name']), "\n";
"#,
            expected: "nested_name|string\n",
        },
        BundleCase {
            name: "dynamic_class_exists_attribute",
            source: r#"<?php
#[\Attribute(\Attribute::TARGET_PARAMETER)]
class PatternLazyMark { public function __construct(public string $value) {} }
function patternLazyTarget(#[PatternLazyMark('lazy_value')] string $arg): void {}
$name = 'PatternLazyMark';
var_dump(class_exists($name));
$param = (new ReflectionFunction('patternLazyTarget'))->getParameters()[0];
foreach ($param->getAttributes() as $attribute) {
    if (class_exists($attribute->getName())) { echo $attribute->newInstance()->value, "\n"; }
}
"#,
            expected: "bool(true)\nlazy_value\n",
        },
        BundleCase {
            name: "object_identity_hash",
            source: r#"<?php
class PatternIdentity {}
$o = new PatternIdentity();
echo get_debug_type(spl_object_hash($o)), '|', spl_object_id($o) > 0 ? 'id' : 'bad', '|', spl_object_hash($o) === spl_object_hash($o) ? 'stable' : 'unstable', "\n";
"#,
            expected: "string|id|stable\n",
        },
        BundleCase {
            name: "repository_factory_with_custom_name",
            source: r#"<?php
class PatternRepoEntityManager { public string $id = 'em'; }
class PatternRepoMetadata {
    public ?string $customRepositoryClassName = null;
    public function __construct(public string $name) {}
    public function getName(): string {
        gc_collect_cycles();
        return $this->name;
    }
}
class PatternRepoContainer {
    public function has(string $id): bool { return false; }
    public function get(string $id): mixed { return null; }
}
class PatternRepoFactory {
    private array $managedRepositories = [];
    public function __construct(private PatternRepoContainer $container) {}
    public function getRepository(PatternRepoEntityManager $entityManager, string $entityName): string {
        $metadata = new PatternRepoMetadata($entityName);
        $customRepositoryName = $metadata->customRepositoryClassName;
        if ($customRepositoryName !== null) {
            if ($this->container->has($customRepositoryName)) { return 'service'; }
            if (!class_exists($customRepositoryName)) {
                // fall through to the local repository
            }
        }
        return $this->getOrCreateRepository($entityManager, $metadata);
    }
    private function getOrCreateRepository(PatternRepoEntityManager $entityManager, PatternRepoMetadata $metadata): string {
        return $metadata->getName() . '|' . get_debug_type(spl_object_hash($entityManager));
    }
}
$em = new PatternRepoEntityManager();
$factory = new PatternRepoFactory(new PatternRepoContainer());
echo $factory->getRepository($em, 'pattern_table'), "\n";
"#,
            expected: "pattern_table|string\n",
        },
        BundleCase {
            name: "lazy_container_factory",
            source: r#"<?php
class PatternService { public function __construct(public string $id) {} }
class PatternContainer {
    private array $factories = [];
    private array $services = [];
    public function set(string $id, callable $factory): void { $this->factories[$id] = $factory; }
    public function get(string $id): mixed {
        if (!isset($this->services[$id])) { $this->services[$id] = ($this->factories[$id])(); }
        return $this->services[$id];
    }
}
$container = new PatternContainer();
$built = 0;
$container->set('svc', function () use (&$built): PatternService { $built++; return new PatternService('svc'); });
echo $container->get('svc')->id, '|', $built, '|', ($container->get('svc') === $container->get('svc') ? 'same' : 'diff'), "\n";
"#,
            expected: "svc|1|same\n",
        },
        BundleCase {
            name: "chained_service_call_keeps_wider_override",
            source: r#"<?php
class PatternChainBase {
    public function attach(array $events, object $listener): void {
        echo 'base:', get_debug_type($listener), '|';
    }
}
class PatternChainWide extends PatternChainBase {
    public function attach(array $events, object|string $listener): void {
        echo 'wide:', get_debug_type($listener), ':', is_object($listener) ? 'obj' : 'str', '|';
    }
}
class PatternChainTarget {
    public PatternChainBase $dispatcher;
    public function __construct(?PatternChainBase $dispatcher = null) {
        $this->dispatcher = $dispatcher ?? new PatternChainWide();
    }
}
class PatternChainFactory {
    public static function target(): PatternChainTarget { return new PatternChainTarget(); }
    public function instanceTarget(): PatternChainTarget { return new PatternChainTarget(); }
}
class PatternChainHolder {
    public function __construct(public PatternChainTarget $target, private PatternChainFactory $factory) {}
    public function run(): void {
        $this->target->dispatcher->attach(['a'], $this);
        PatternChainFactory::target()->dispatcher->attach(['b'], $this);
        $this->factory->instanceTarget()->dispatcher->attach(['c'], $this);
        (new PatternChainTarget())->dispatcher->attach(['d'], $this);
    }
}
$patternCdata = \FFI\CData::class;
(new PatternChainHolder(new PatternChainTarget(), new PatternChainFactory()))->run();
echo "\n";
"#,
            expected: "wide:PatternChainHolder:obj|wide:PatternChainHolder:obj|wide:PatternChainHolder:obj|wide:PatternChainHolder:obj|\n",
        },
        BundleCase {
            name: "nullable_numeric_options_coercion",
            source: r#"<?php
class PatternThreshold {
    public function __construct(public ?float $threshold = null) {}
    public function min(?float $min): string {
        return gettype($min) . ':' . ($min === null ? 'null' : (string) $min);
    }
    public function limit(?int $limit): string {
        return gettype($limit) . ':' . ($limit === null ? 'null' : (string) $limit);
    }
    public static function from(?float $value): string {
        return gettype($value) . ':' . ($value === null ? 'null' : (string) $value);
    }
}
function patternBoxedValue(mixed $value): mixed { return $value; }
$patternOptions = ['min' => 3, 'limit' => '7', 'nil' => null];
$patternThreshold = new PatternThreshold(2);
echo $patternThreshold->threshold === 2.0 ? 'float' : 'wrong', '|';
echo $patternThreshold->min(min: $patternOptions['min'] ?? null), '|';
echo $patternThreshold->min(min: patternBoxedValue(4)), '|';
echo $patternThreshold->min(min: patternBoxedValue('2.5')), '|';
echo $patternThreshold->min(min: $patternOptions['nil'] ?? null), '|';
echo $patternThreshold->limit(limit: $patternOptions['limit'] ?? null), '|';
echo $patternThreshold->limit(limit: patternBoxedValue(true)), '|';
echo $patternThreshold->limit(limit: patternBoxedValue(2)), '|';
echo $patternThreshold->limit(limit: $patternOptions['nil'] ?? null), '|';
echo PatternThreshold::from(value: patternBoxedValue(5)), '|';
$patternClosure = function (?float $value): string {
    return gettype($value) . ':' . ($value === null ? 'null' : (string) $value);
};
echo $patternClosure(patternBoxedValue(6)), '|';
echo $patternClosure(value: patternBoxedValue('7.5')), '|' . "\n";
"#,
            expected: "float|double:3|double:4|double:2.5|NULL:null|integer:7|integer:1|integer:2|NULL:null|double:5|double:6|double:7.5|\n",
        },
    ]);
}

/// A declaration file required at startup (the shape of a preload) keeps a named attribute's
/// argument readable through the mapping array and a typed constructor.
#[test]
fn test_preloaded_attribute_mapping_reads_the_typed_name() {
    let out = compile_and_run_files(
        &[
            (
                "prelude.php",
                r#"<?php
class PreloadedItem {}
#[\Attribute(\Attribute::TARGET_PROPERTY)]
class PreloadedSetting {
    public function __construct(
        public readonly ?string $table = null,
        public readonly ?string $schema = null,
        array|PreloadedItem $columns = [],
    ) {}
}
class PreloadedSubject {
    #[PreloadedSetting(table: 'preloaded_table')]
    public array $values = [];
}
"#,
            ),
            (
                "main.php",
                r#"<?php
require __DIR__ . '/prelude.php';
class PreloadedTableMap {
    public function __construct(public string $name) {}
    public static function fromArray(array $mapping): self { return new self($mapping['name']); }
}
$prop = new ReflectionProperty(PreloadedSubject::class, 'values');
$attr = $prop->getAttributes(PreloadedSetting::class, \ReflectionAttribute::IS_INSTANCEOF)[0];
$inst = $attr->newInstance();
$mapping = ['name' => $inst->table, 'schema' => $inst->schema];
$map = PreloadedTableMap::fromArray($mapping);
echo $map->name, '|', get_debug_type($map->name), "\n";
"#,
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "preloaded_table|string\n");
}
