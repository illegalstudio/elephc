---
title: "Classes"
description: "Classes, interfaces, abstract classes, traits, enums, properties, and inheritance."
sidebar:
  order: 10
---

## Class declaration
```php
<?php
class Point {
    public $x;
    public $y;

    public function __construct($x, $y) {
        $this->x = $x;
        $this->y = $y;
    }

    public function magnitude() {
        return sqrt($this->x * $this->x + $this->y * $this->y);
    }

    public static function origin() {
        return new Point(0, 0);
    }
}
```

Class, interface, trait, and method lookup is case-insensitive like PHP:
`new point()`, `POINT::origin()`, and `$p->MAGNITUDE()` resolve to `Point` and
its declared methods. Object properties remain case-sensitive, so `$p->x` and
`$p->X` are distinct property names.

## Interfaces
```php
<?php
interface Named {
    public function name();
}

class Product implements Named {
    public function name() { return "widget"; }
    public function label() { return strtoupper($this->name()); }
}
```
- signature-only instance/static methods and PHP 8.4 property hook contracts; method and hook bodies are not allowed in interfaces
- interface inheritance flattened transitively with cycle detection
- static interface methods must be implemented by public static methods; instance and static methods cannot satisfy each other's contracts

Interfaces may also declare `static` methods (PHP 8.3+). A concrete implementing
class must provide a compatible public static method (an instance method does
not satisfy the contract); an abstract class may defer it to a concrete child.
Dispatch is by class name — static interface methods take no vtable slot.
`#[\Override]` is accepted on a static implementation, matching the interface's
static declaration.

```php
<?php
interface Previewable {
    public static function previews(): array;
}

class Card implements Previewable {
    public static function previews(): array {
        return ["front", "back"];
    }
}

echo implode(",", Card::previews());
```

Interface properties must be hooked contracts. A concrete class can satisfy a `{ get; }` contract with a public readable property, a `{ set; }` contract with a public writable property, or both with an invariant public property. Get-only contracts allow covariant concrete types; set-only contracts allow contravariant concrete types.

```php
<?php
interface HasName {
    public string $name { get; set; }
}

class Product implements HasName {
    public string $name = "widget";
}
```

### Built-in interfaces

The compiler injects the following interfaces, available without any
`implements` declaration on the user side:

| Interface | Methods |
|---|---|
| `Traversable` | (marker) |
| `Iterator` extends `Traversable` | `current(): mixed`, `key(): mixed`, `next(): void`, `valid(): bool`, `rewind(): void` |
| `IteratorAggregate` extends `Traversable` | `getIterator(): Traversable` |
| `OuterIterator` extends `Iterator` | `getInnerIterator(): ?Iterator` |
| `RecursiveIterator` extends `Iterator` | `getChildren(): ?RecursiveIterator`, `hasChildren(): bool` |
| `SeekableIterator` extends `Iterator` | `seek(int $offset): void` |
| `Countable` | `count(): int` |
| `ArrayAccess` | `offsetExists(mixed $offset): bool`, `offsetGet(mixed $offset): mixed`, `offsetSet(mixed $offset, mixed $value): void`, `offsetUnset(mixed $offset): void` |
| `SplObserver` | `update(SplSubject $subject): void` |
| `SplSubject` | `attach(SplObserver $observer): void`, `detach(SplObserver $observer): void`, `notify(): void` |
| `Stringable` | `__toString(): string` |
| `JsonSerializable` | `jsonSerialize(): mixed` |
| `Serializable` | `serialize(): ?string`, `unserialize(string $data): void` |
| `UnitEnum` | Static `cases(): array`, implemented implicitly by enums |
| `BackedEnum` extends `UnitEnum` | Static `from(int|string $value): static`, `tryFrom(int|string $value): ?static` |
| `Throwable` | `getMessage(): string`, `getCode(): int`, `getFile(): string`, `getLine(): int`, `getTrace(): array`, `getTraceAsString(): string`, `getPrevious(): ?Throwable`, `__toString(): string` |

`count($obj)` automatically dispatches to `Countable::count()` when
`$obj` is an instance of a class implementing `Countable`. The runtime class
decides for an `object`, any interface-typed value (`Countable $c`, an
interface extending it, or an `Iterator $it` holding an `ArrayIterator`), and a
non-final class-typed value that is not statically `Countable` (a base-class
parameter holding a `Countable` subclass): it is counted when its runtime class
implements `Countable`, and throws PHP's `TypeError` naming that runtime class
otherwise.

User classes cannot implement `Throwable` directly, matching PHP. Extend
`Exception` or `Error` instead; user interfaces may extend `Throwable`, and
classes that extend `Exception` or `Error` can implement those user interfaces.

Classes implementing `ArrayAccess` can use PHP subscript syntax:
`$obj[$key]` dispatches to `offsetGet()`, `$obj[$key] = $value` dispatches to
`offsetSet()`, `isset($obj[$key])` dispatches to `offsetExists()`, and
`unset($obj[$key])` dispatches to `offsetUnset()`. `empty($obj[$key])` asks
`offsetExists()` first and calls `offsetGet()` to test the value only when the
offset exists, evaluating the object and the key once, so `offsetGet()` runs on
the object `offsetExists()` answered for even if that call replaced the variable
or property holding it. This holds for variables, `$this`, instance and static
properties declared with an `ArrayAccess` class type, and call results; a nullable
receiver holding `null` is empty without either call. A nullable static
property (`static ?Box $box`) is read as a plain value, so `empty()` on it goes
straight to `offsetGet()`. `$obj[$key] ?? $default`, `$obj[$key] ??= $value` and
the inner subscripts of an `isset()`, `empty()` or `??` chain
(`$obj['a']['b'] ?? $default`) read the offset the same way: `offsetExists()`
first, and `offsetGet()` only when it answers `true`, so a missing `WeakMap` key
gives the default instead of throwing.

`Serializable` supports legacy opaque `C:` serialization payloads. Modern
`__serialize` / `__unserialize` hooks take precedence when present. See
[Core classes and constants](core-symbols.md) for enum interfaces, weak
references, weak maps, attribute objects, and additional exceptions.

### Built-in SPL containers and storage iterators

The SPL container and storage iterator classes are built-ins:
`SplDoublyLinkedList`, `SplStack`, `SplQueue`, `SplFixedArray`,
`EmptyIterator`, `InternalIterator`, `ArrayIterator`, `ArrayObject`, `IteratorIterator`,
`LimitIterator`, `NoRewindIterator`, `InfiniteIterator`, `FilterIterator`,
`CallbackFilterIterator`, `CachingIterator`, `AppendIterator`,
`MultipleIterator`, `RecursiveArrayIterator`, `RecursiveFilterIterator`,
`RecursiveCallbackFilterIterator`, `RecursiveIteratorIterator`, and
`ParentIterator`. They participate in `class_exists()`,
`get_declared_classes()`, `instanceof`, inherited class constants, interface
checks, `foreach`, and `ArrayAccess` where PHP expects it. PHP does not include
`InternalIterator` in `spl_classes()`, so elephc keeps it out of that helper too.

| Class | Parent | Interfaces |
|---|---|---|
| `SplDoublyLinkedList` | — | `Iterator`, `Countable`, `ArrayAccess` |
| `SplStack` | `SplDoublyLinkedList` | inherited from parent |
| `SplQueue` | `SplDoublyLinkedList` | inherited from parent |
| `SplFixedArray` | — | `IteratorAggregate`, `ArrayAccess`, `Countable`, `JsonSerializable` |
| `EmptyIterator` | — | `Iterator` |
| `InternalIterator` | — | `Iterator` |
| `ArrayIterator` | — | `Iterator`, `ArrayAccess`, `SeekableIterator`, `Countable` |
| `ArrayObject` | — | `IteratorAggregate`, `ArrayAccess`, `Countable` |
| `IteratorIterator` | — | `OuterIterator` |
| `LimitIterator` | `IteratorIterator` | inherited from parent |
| `NoRewindIterator` | `IteratorIterator` | inherited from parent |
| `InfiniteIterator` | `IteratorIterator` | inherited from parent |
| `FilterIterator` | `IteratorIterator` | inherited from parent |
| `CallbackFilterIterator` | `FilterIterator` | inherited from parent |
| `CachingIterator` | `IteratorIterator` | `ArrayAccess`, `Countable`, `Stringable` |
| `AppendIterator` | `IteratorIterator` | inherited from parent |
| `MultipleIterator` | — | `Iterator` |
| `RecursiveArrayIterator` | `ArrayIterator` | `RecursiveIterator` |
| `RecursiveFilterIterator` | `FilterIterator` | `RecursiveIterator` |
| `RecursiveCallbackFilterIterator` | `CallbackFilterIterator` | `RecursiveIterator` |
| `RecursiveIteratorIterator` | — | `OuterIterator` |
| `ParentIterator` | `RecursiveFilterIterator` | inherited from parent |

See [SPL](spl.md) for the supported method surface, iterator modes, examples,
and current compatibility gaps.

## Type checks with instanceof
```php
<?php
interface Renderable {
    public function render();
}

class Widget {
    public function render() { return "widget"; }
}

class Button extends Widget implements Renderable {}

$item = new Button();
echo ($item instanceof Button) ? "yes" : "no";      // yes
echo ($item instanceof Widget) ? "yes" : "no";      // yes
echo ($item instanceof Renderable) ? "yes" : "no";  // yes

$target = "Button";
echo ($item instanceof $target) ? "yes" : "no";     // yes
```

The runtime check uses emitted class metadata, so subclasses match parent classes and implemented interfaces. The left-hand side may be a direct object or a boxed `mixed` / nullable / union value; non-object payloads return `false` once any dynamic target has been validated. Supported targets are named classes/interfaces, `self`, `parent`, late-bound `static`, dynamic class/interface strings, and dynamic object expressions. A dynamic target can be any variable expression holding the class name or object, not just a local: `$value instanceof $this->className`, `$value instanceof $map['type']`, `$value instanceof self::$fallback`.

Call expressions used as `instanceof` targets must be parenthesized, including static method calls: `$value instanceof (Factory::className())`. An unparenthesized call receives a targeted syntax diagnostic.

## Abstract classes
```php
<?php
abstract class BaseGreeter {
    abstract public function label();
    public function greet() { return "hi " . $this->label(); }
}
```
- cannot be instantiated
- abstract methods must be bodyless
- non-abstract classes may not have abstract methods

### Abstract properties

An abstract class may declare a PHP 8.4 hooked property contract as `abstract`. The declaration has no default value or hook body, and every concrete subclass must redeclare the property with a compatible public/protected property. Static, final, private, and `readonly` hooked abstract properties are rejected.

```php
<?php
abstract class Shape {
    abstract public int $sides { get; set; }
}

class Square extends Shape {
    public int $sides = 4;
}
```

The concrete redeclaration reuses the parent's slot (offsets are stable across the inheritance chain), so the property is accessible to both parent and child methods. elephc supports hook contracts (`{ get; }`, `{ set; }`, and `{ get; set; }`) in abstract classes, interfaces, and traits, and executable hook bodies on concrete properties (see [Property hooks](#property-hooks-get--set)).

## Final classes, methods, and properties
```php
<?php
final class InvoiceNumber {
    final public $value = 42;

    final public function label() {
        return "invoice:" . $this->value;
    }
}
```
- `final class` cannot be extended
- `final` methods cannot be overridden by subclasses
- `final` properties cannot be redeclared by subclasses
- `final` preserves object layout and PHP call semantics; for non-generic receiver classes, final methods and methods on a statically known final class can call their emitted implementation directly
- Generic instantiations retain virtual dispatch so variance selects the actual instantiation's compiled method and static storage
- `abstract final` classes and methods are rejected
- `final private` methods emit a warning, matching PHP, because private methods are not overridden; `__construct` is the exception
- `final private` properties are rejected, matching PHP

## Properties
- `public`, `protected`, `private` visibility
- Optional default values
- Optional type declarations, for example `public int $id` or `public ?string $email = null`
- `readonly` properties (initialized once from a scope allowed by their setter visibility)
- `final` properties, which can be read normally but cannot be redeclared by subclasses
- Static properties with `public static`, `protected static`, or `private static`, including typed static properties
- `readonly class` makes all instance properties readonly; static properties stay mutable
- Several properties in one declaration, separated by commas: `public int $w = 40, $h = 22;`. The type and every modifier are shared by the whole list, and each name carries its own optional default. A property with a **hook block** needs a declaration of its own, as in PHP.

Statically-known access violations, such as calling a `private`/`protected` method from an inaccessible scope, raise a catchable `Error` exception at runtime. Without a `try`/`catch` handler the exception is a fatal uncaught exit.

A typed readonly property without an explicit setter has an implicit `protected(set)` setter. Its declaring class or a subclass can initialize it once, including outside a constructor. An explicit `public(set)` setter also permits a first assignment from global scope. A denied first assignment reports the setter-access error; an assignment to an initialized readonly property instead reports `Cannot modify readonly property Class::$property` when read visibility permits access. The same rules apply to eval-declared classes and native objects accessed from `eval()`, including writes through factory-style object unions before narrowing. A `??=` write keeps a non-null initialized value without evaluating its fallback; an initialized `null` value still rejects the fallback overwrite.

The right-hand side is evaluated before that initialized-property error, even if
its type is incompatible. An authorized first write still checks the declared
type at runtime: an incompatible value raises `TypeError` without initializing
the slot. Nullable inline storage follows the same ordering and cleanup rules.

elephc also accepts untyped readonly declarations as a legacy extension that PHP rejects. Their implicitly initialized `null` slots retain the declaring constructor's write exemption, rather than the typed one-shot initialization rules above.

```php
<?php
class User {
    public int $id;
    public string $name = "Ada";
    public ?string $email = null;

    public function __construct($id) {
        $this->id = $id;
    }
}
```

Property type declarations are checked at compile time for both instance and static properties. Defaults and later assignments must be compatible with the declared type, including constructor assignments through untyped parameters. Typed properties without an explicit default start in PHP's uninitialized state; reading an instance or static property before the first assignment is a fatal runtime error, while assigning values such as `0`, `false`, `""`, or `null` to compatible nullable storage initializes the slot normally. Nullable shorthand (`?T`) and union storage use the compiler's boxed mixed representation internally, except `?int` / `int|null`, which keeps an inline `{payload, tag}` pair in the property slot under the default tagged null representation; `var_dump()`, `print_r()`, `var_export()`, `json_encode()`, `serialize()`/`unserialize()`, `get_object_vars()` and `(array)` read either form. `void` and `callable` property types are rejected.

An untyped property with no explicit default (`public $x;`, instance or static) is initialized to `null`, exactly like `public $x = null;` — matching PHP, where untyped properties are implicitly nullable. When later assignments give such a property a concrete scalar or array type, the slot keeps nullable storage (the same layout as a typed `?T` property) so the null default stays observable before the first write; heterogeneous assignments widen the slot to `mixed`. A default is a writer like any other: `public $d = 5;` next to a method that only assigns `null` stores `mixed`, so `$d` reads `int(5)` until that method runs, and the same holds for a promoted constructor property (its default when the argument is left out, the argument of each `new` site, and a null write of another method each take part). A program that calls `eval()` stores its untyped static properties as `mixed`, since evaluated code can write any value to them. Assignments made inside the class's own constructor initialize the slot before any observable read, so those keep the precise inferred type. A property that no assignment in the program ever gives a non-null value stays a null-only slot: it holds the null sentinel, owns nothing, and `var_dump()`, `print_r()`, `var_export()`, `json_encode()`, `serialize()`, `get_object_vars()` and `(array)` all render it as `null`. A program that can build objects of its own classes from data (it calls `unserialize()`, names it as a callable string or a first-class callable, decodes `--web` sessions, or uses `eval()`) stores every untyped instance property of those classes as `mixed` instead, null-only ones included, because the payload is a writer whose type no assignment shows: `unserialize()` then stores whatever value PHP stores there (`public $d = 5;` given `s:3:"abc";` holds the string). Declared types are unaffected and keep PHP's `TypeError` check.

A named `Foo::class` is a compile-time string, so it can be a property default anywhere a string literal can: `public static string $handler = JsonHandler::class;`, or as an array value or key, as in `public array $map = [Square::class => 4]`. `self::class` and `parent::class` also work in instance, static, array, and promoted-constructor defaults. They bind to the declaring class and its parent, or to the consuming class for a trait, not to a later subclass or caller. Late-static `static::class` and `static::CONST` defaults are rejected.

A trait consumer without a parent may be declared with a `parent::class` default. Ordinary or static property defaults then raise a catchable `Error` when the class initializes, including construction and static-property access. An imported method or promoted constructor parameter evaluates its default only when omitted, so passing that parameter explicitly remains valid. A directly declared `parent::class` property or method-parameter default with no parent is rejected at compile time. Ordinary `parent::CONST` defaults remain legal declarations even without a parent; materializing them raises `Cannot access "parent" when current class scope has no parent`, rather than the `Cannot use "parent"` diagnostic for class-name defaults.

For static array compound writes, the eager right-hand side runs before an element
read raises a deferred class-initialization `Error`, even with a literal index.
A throwing right-hand side therefore wins over that deferred error. Coalescing
assignment (`??=`) keeps its lazy right-hand side.

Deferred accesses inside default arrays remain part of the surrounding expression.
An untaken literal ternary or coalescing branch does not evaluate the failing access.
For method and constructor parameters, an omitted nested default keeps its
`catch (Error)` handler and releases earlier supplied temporaries on failure.
Callback calls and native `ReflectionParameter` use the same lazy default tree;
reflection reports its presence before `getDefaultValue()` evaluates it.

`ReflectionProperty::hasDefaultValue()` preserves the presence of a deferred default. `getDefaultValue()` raises its catchable `Error` only when that particular default is materialized, without evaluating other properties in the class. This also applies to native property metadata accessed through `eval()`.

Interface method parameters may also declare a lazy `parent::CONST` default:
interfaces have no parent class scope, so `ReflectionParameter::getDefaultValue()`
raises the same catchable missing-parent `Error`. Implementations may supply
their own valid default without evaluating the interface's default.

Property default values are applied both for the normal `new ClassName()` form and for dynamic `new $variable()` instantiation (and therefore for runtime-instantiated stream wrappers and stream filters). When the class name resolves to a known class, dynamic instantiation follows the same allocation path as direct construction, so constructor arguments are evaluated and `__construct` runs normally. As in PHP, a dynamic `new $variable(...)` that passes more positional arguments than a non-variadic user-declared constructor declares still evaluates every argument in source order and runs `__construct` with the declared ones; the surplus is ignored (and remains visible to `func_get_args()`). A builtin constructor (`Exception`, `SplFileInfo`, ..., also when a user subclass inherits it) throws PHP's `ArgumentCountError` instead. A static `new ClassName(...)` with surplus arguments is still rejected at compile time.

An `array`-typed (or untyped) property may take an associative literal default such as `['a' => 1]`. The property is then stored as an associative array, so string-key reads and writes (`$this->data['a']`, `$this->data[$key]`) type-check and run like any other associative array. A positional literal default (`[1, 2, 3]`) keeps integer-keyed list storage.

The elements may themselves be array literals, to any depth and in either spelling: `public array $grid = [[1, 2], [3, 4]];`, `public array $conf = ['db' => ['host' => 'localhost']];`, and mixtures such as `[[1], 2]` all initialize without running any code. Each nested container is allocated as part of the object's initialization and owned by the one enclosing it, so the whole tree is released exactly once with the object, and two instances never share storage — writing through `$a->grid[0][] = 9` leaves a second instance's default untouched, as in PHP.

A **nullable or union** array property takes either literal too — `public ?array $x = [1, 2];` and `public ?array $x = ['k' => 1];` both initialize, as do the `mixed` and `array|string` spellings. The value is boxed the way any other `mixed` payload is, so the slot can later hold `null` or a non-array without changing representation.

```php
<?php
class Bag {
    public array $data = ['a' => 1, 'b' => 2];
    public function get(string $key): int {
        return $this->data[$key] ?? 0;
    }
}
echo (new Bag())->get('a'); // 1
```

### Asymmetric visibility (`private(set)`)

PHP 8.4 asymmetric visibility lets a property be read more widely than it can be written. A `(set)` modifier after a visibility keyword sets the write visibility independently of the read visibility:

```php
<?php
class Counter {
    public private(set) int $value = 0;     // read: public, write: private

    public function increment(): void {
        $this->value = $this->value + 1;     // allowed: write from inside the class
    }
}

$c = new Counter();
$c->increment();
echo $c->value;   // 2 — public read
// $c->value = 9; // rejected: write is private
```

Rules:

- The `set` visibility applies to writes; the ordinary (read) visibility applies to reads.
- A lone `private(set)` / `protected(set)` leaves the read visibility at its `public` default.
- `protected(set)` allows writes from the declaring class and its subclasses; `private(set)` only from the declaring class.
- The write visibility must not be weaker than the read visibility (`private public(set)` is rejected).
- The property must be typed, and the modifier is not allowed on static properties.
- A property may have only one `(set)` modifier. Explicit `public(set)` on a public readonly property suppresses the implicit `protected(set)` reflection flag.
- Indirect writes through an array element (`$obj->items[] = x`, `$obj->items['k'] = x`) are writes too, so they honor the `set` visibility — not the (wider) read visibility.
- Abstract and interface property hook contracts may carry asymmetric write visibility on writable (`{ set; }`) contracts. `private(set)` contracts are final and cannot be implemented or redeclared by a concrete child property.
- Promoted constructor properties accept the same modifiers (`public private(set) int $x`, `protected(set) readonly string $label`), with the same rules, write checks, and Reflection flags as the equivalent declared property. See [Constructor](#constructor).

### Property redeclaration

A child class may redeclare a property inherited from a non-private parent. The redeclaration is checked at compile time and must follow PHP rules:

- Visibility cannot be reduced (`public` → `protected` is rejected; `protected` → `public` is allowed).
- Effective write visibility cannot narrow the inherited setter access. Without a `(set)` modifier, public readonly properties (including properties of readonly classes) have an implicit `protected(set)`; other properties use their read visibility. A getter-only virtual parent has no setter access contract to narrow.
- Declared types are invariant. A typed parent property must be redeclared with the same type. A typed parent property cannot become untyped, and an untyped parent property cannot gain a type in the child.
- The `readonly` modifier is invariant for non-private concrete inherited properties, including virtual getters. A child cannot add or remove `readonly`, even with explicit `public(set)` access. Abstract parent properties are exempt from this flag comparison, but their setter access and hook contracts still apply. Readonly storage can implement an abstract getter; over a getter/setter contract it is allowed on an abstract child, while a concrete child redeclaring the property still lacks the setter implementation. A private parent property is a separate slot and may be shadowed independently.

- The by-reference qualifier on a property cannot change across inheritance.
- `final` parent properties cannot be redeclared. A `private(set)` restriction on a public or protected property makes it implicitly final, including promoted properties. An entirely private property still permits a separate child property with the same name.
- The child shares the parent's slot, so reads of the property from inherited methods see the child's value.

An abstract readonly storage redeclaration must still accept the inherited setter's
type. A setter-only contract permits a broader backing type, such as `int|string`
storage over an `int` setter, in native and eval declarations, including native
parents extended from eval. An inherited getter still constrains the readable
type. Its backing storage implements the getter, but the abstract setter remains a
no-op and Reflection keeps its original declaring class. A concrete descendant
without a redeclaration is legal; writes through that setter still leave the slot
uninitialized, so reading it throws the typed-property initialization `Error`.
`ReflectionProperty::setValue()` also invokes that retained setter, validates its
original parameter type and leaves the backing slot uninitialized.
Setter `self` and `parent` types bind to the original declaring class, not the
caller's scope. A class setter type may use an implemented interface as broader
storage, including inherited interfaces and classes declared later. Reflected
`getHooks()['set']` parameters retain the original setter type rather than the
broader backing-storage type.

Private parent properties are different: they are not overridden. A child may
declare a same-named property, and elephc keeps a separate storage slot for each
declaring class. Methods declared on the parent keep reading/writing the private
parent slot, while child methods and external public access use the child
property.

```php
<?php
class Base {
    private int $value = 1;

    public function parentValue(): int {
        return $this->value;
    }
}

class Child extends Base {
    public int $value = 5;
}

$child = new Child();
echo $child->value . ":" . $child->parentValue(); // 5:1
```

### Property hooks (`get` / `set`)

A property can define **hooks** that run when it is read or written, replacing hand-written getter and setter methods. The hooks live in a `{ ... }` block after the property name. Reading the property runs its `get` hook; assigning to it runs its `set` hook.

A property whose hooks never access its own backing slot is **virtual** and has no stored value. A virtual `get`-only property is read-only. A backed getter without a setter keeps ordinary writes to its stored value. The short form `get => expr;` returns `expr`; the block form `get { ... }` runs statements and returns a value:

```php
<?php
class Person {
    public string $first = "Ada";
    public string $last = "Lovelace";

    public string $full {
        get => $this->first . " " . $this->last;
    }
}

echo (new Person())->full; // Ada Lovelace
```

A property with both `get` and `set` typically reads from and writes to a separate backing field. The value assigned to the property is available inside the `set` hook as `$value` (rename it with `set(Type $other)`):

```php
<?php
class Thermostat {
    private float $c = 0.0;

    public float $celsius {
        get => $this->c;
        set { $this->c = $value; }
    }

    public float $fahrenheit {
        get => $this->c * 9.0 / 5.0 + 32.0;
        set { $this->c = ($value - 32.0) * 5.0 / 9.0; }
    }
}

$t = new Thermostat();
$t->fahrenheit = 212.0;
echo $t->celsius; // 100
```

The short `set => expr;` form stores `expr` into the property's own backing slot:

```php
<?php
class Name {
    public string $value {
        get => $this->value;
        set => trim($value);
    }
}
```

Inside a property's own hook, `$this->prop` accesses the raw stored value rather than re-running the hook, so a hook may read and write the property it belongs to (a *backed* property):

```php
<?php
class Name {
    public string $value {
        get => $this->value;
        set { $this->value = trim($value); }
    }
}

$n = new Name();
$n->value = "  Ada  ";
echo $n->value; // Ada
```

A hook that overrides an inherited one can call the parent's with `parent::$prop::get()` and `parent::$prop::set($value)`. When the parent property has no such hook, they read and write the stored value:

```php
<?php
class Name {
    public string $value = "";
}

class LoudName extends Name {
    public string $value {
        get => strtoupper(parent::$value::get());
        set { parent::$value::set(trim($value)); }
    }
}

$n = new LoudName();
$n->value = "  Ada  ";
echo $n->value; // ADA
```

Rules:

- A virtual property with a `get` hook but no `set` hook is read-only. Writing it is a compile-time error. A backed getter-only property retains its implicit write operation.
- Hooked properties cannot have a default value and cannot be `static`, `final`, or `readonly`.
- Each hook may be declared at most once per property.
- `set => expr;` is equivalent to assigning `expr` to the property's own backing slot.
- Hooks are inherited by subclasses along with the property.

Abstract classes, interfaces, and traits may declare hook *contracts* (`{ get; }`, `{ set; }`, `{ get; set; }`) with no body; see [Abstract properties](#abstract-properties) and [Interfaces](#interfaces).

## Static properties
Static properties use class-scoped storage and are accessed with `::`.

```php
<?php
class Counter {
    public static int $count = 1;

    public static function bump() {
        self::$count = self::$count + 1;
        return self::$count;
    }
}

echo Counter::$count; // 1
Counter::$count = 5;
echo Counter::bump(); // 6
```

Supported receivers are `ClassName::$prop`, `self::$prop`, `parent::$prop`, and `static::$prop`. A runtime-valued receiver (`$class::$prop` or `($expr)::$prop`) is accepted when a preceding compile-time pass resolves it to a literal class name, such as a literal `foreach` that the optimizer unrolls; a receiver that remains dynamic is reported by the checker. Static property visibility and declared types are checked at compile time. Typed static properties without defaults use the same uninitialized-read fatal as typed instance properties. Inherited static properties share the declaring class storage until a subclass redeclares the property. Redeclarations follow PHP rules: non-private inherited properties keep invariant declared types, cannot reduce visibility, and cannot override `final` properties. Private static properties redeclared in subclasses are independent slots; `static::$prop` is still late-bound and reports a fatal runtime error if the current method scope cannot access the matched private slot.

Static properties in elephc, like in PHP, are always mutable — even on a `readonly class`. PHP's `readonly` modifier only constrains instance properties; declaring `public readonly static` is a compile error in both PHP and elephc. `C::$prop = &$local` aliases the static slot to the local in both directions, matching PHP's symmetric reference set; the compiler desugars that form into the value store followed by the local-to-static reference binding.

Instance writes through static properties capture the RHS once before selecting the
current static receiver; computed key expressions keep their PHP evaluation order.
The temporary capture retires at the end of the assignment, not at function exit.
Keeping the assignment result extends its ordinary PHP lifetime. A null receiver
raises a catchable `Error` after RHS evaluation. If an intermediate receiver's
destructor throws, selected child and RHS temporaries retire before the catch runs.
The same rules apply through dynamic property hops such as
`Registry::$object->$name->child->value`, including compound updates.
Computed name expressions run once before the RHS; variable names are read when
the delayed chain is traversed. An intermediate null hop reports a catchable
`Attempt to modify property "name" on null` error.

Static array properties support direct element writes:

```php
<?php
class Registry {
    public static array $items = [];
}

Registry::$items[] = 10;
Registry::$items[0] = 12;
echo Registry::$items[0]; // 12
```

## Constructor
Called automatically with `new`:
```php
$p = new Point(3, 4);
```

Constructor property promotion is supported. Visibility or `readonly` before a constructor parameter declares a property and assigns the incoming argument at the start of `__construct`.

```php
<?php
class User {
    public function __construct(
        public int $id,
        private string $name = "Ada",
        readonly ?int $rank = null
    ) {}

    public function name() {
        return $this->name;
    }
}

$user = new User(7);
echo $user->id;      // 7
echo $user->name();  // Ada
```

Promoted properties support `public`, `protected`, `private`, `readonly`, nullable and union type declarations, constructor parameter defaults, and by-reference parameters. Variadic promotion is rejected, matching PHP.

Promoted properties also accept PHP 8.4 [asymmetric visibility](#asymmetric-visibility-privateset). A `(set)` modifier alone is enough to promote the parameter, and it leaves the read visibility at `public`:

```php
<?php
class Money {
    public function __construct(
        private(set) int $amount,                  // read: public, write: private
        public protected(set) string $currency = "EUR",
    ) {}
}

$m = new Money(5);
echo $m->amount;    // 5
// $m->amount = 9;  // rejected: write is private
```

By-reference promoted properties are supported when the constructor argument is a variable:

```php
<?php
class Counter {
    public function __construct(public int &$value) {}
}

$value = 1;
$counter = new Counter($value);

$value = 2;
echo $counter->value;  // 2

$counter->value = 3;
echo $value;           // 3
```

By-reference promoted parameters may also have defaults. If no argument is passed, elephc creates a private reference cell for the default value; if a variable is passed, the promoted property aliases that variable. Exact `mixed` promoted references own their shared storage, so the object can outlive the caller's local scope. Native and eval aliases of these Mixed properties preserve writes across inherited constructors, clone and unset. A `readonly` by-reference promoted property (declared `readonly` or in a `readonly` class) compiles as in PHP, and constructing the object throws a catchable `Error: Cannot indirectly modify readonly property C::$p` when the constructor reaches that parameter's binding, before the constructor body runs.

## Instance methods and $this
Virtual dispatch for overrides.
Private methods are not virtual.

## Nullsafe access
Use `?->` when a receiver may be `null`:

```php
<?php
echo $user?->profile?->name ?? "anonymous";
echo $user?->profile?->label() ?? "missing";
echo $user?->profile->address?->city ?? "unknown";
$segment = "profile";
echo $user?->{$segment}?->name ?? "anonymous";
```

When a nullsafe receiver is `null`, elephc skips the rest of that postfix chain and returns `null`. This matches PHP for mixed chains such as `$user?->profile->address`: the ordinary `->address` segment is skipped when `$user` is `null`, but still warns or fatals normally if `$user` is non-null and `profile` itself is `null`. Method arguments, array indexes, and callable arguments on the skipped branch are not evaluated.

## parent::method()
Direct parent implementation call.

## self::method()
Binds to lexical class, not runtime child.

## static::method()
Late static binding — resolves against called class at runtime.

When the method is a private static method of the class that contains the call, the
called class's own `method` still decides, as in PHP: a subclass that does not redeclare
it runs the private method, a public or protected redeclaration (or a class inheriting
one) runs instead, and a private redeclaration throws
`Error: Call to private method B::method() from scope A`, unless the called class has
`__call()` (called on `$this` from an instance method) or `__callStatic()`, which then runs.
An instance-method redeclaration runs on `$this` from an instance method and throws
`Error: Non-static method B::method() cannot be called statically` from a static one. A
static call whose called class is abstract and sees an abstract redeclaration throws
`Error: Cannot call abstract method B::method()`. Only
classes that redeclare the method get a runtime check; when none does, the call binds
directly, and when every redeclaration has the private method's signature the check is a
branch inside the one call.

## forward_static_call()

`forward_static_call($callback, ...$args)` and `forward_static_call_array($callback, $args)`
call a callback like `call_user_func()` and `call_user_func_array()`, with the same argument
binding, but a static method keeps the caller's late static binding: when the calling
class is the callback's class or one of its descendants, `static::` inside the method names
the calling class, as `parent::method()` would. Any other callback (a function, a closure,
an object method) is called unchanged. Unlike `call_user_func()`, the callback's parameters
bind coercively even in a file that declared `strict_types=1`, because PHP calls it from the
internal function's frame.

```php
<?php
class Model {
    public static function create() { return static::class; }
}
class User extends Model {
    public static function make() {
        echo call_user_func([Model::class, 'create']), "\n";      // Model
        echo forward_static_call([Model::class, 'create']), "\n"; // User
    }
}
User::make();
```

Outside a class, `forward_static_call()` evaluates its arguments and throws
`Error: Cannot call forward_static_call() when no class scope is active`;
`forward_static_call_array()` has no such check and calls like `call_user_func_array()`.
A `func_get_args()`, `func_get_arg()` or `func_num_args()` callback is a dynamic call: once
the arguments are evaluated, PHP throws an `ArgumentCountError` when their number does not
fit the function (`func_num_args() expects exactly 0 arguments, 1 given`), and otherwise
refuses with `Error: Cannot call func_num_args() dynamically`. `eval()` throws both. Compiled
code refuses such a callback at compile time with PHP's message, the dynamic-call one when the
number of arguments is known only at run time; a `forward_static_call()` outside a class
still throws the class-scope `Error` above (see [Functions](./functions.md)).

Compiled code forwards a static method callback known at compile time: an array of a
literal class name (or `Class::class`, `self::class`) and method name, `Class::method(...)`,
or a local that holds one. An array of an object and the literal name of a static method
forwards too, against the object's run-time class, as in PHP, and an object that is `null`
throws PHP's invalid-callback `TypeError` once the arguments are evaluated. An object of a
class declared in `eval()` is taken for its nearest compiled ancestor (#2820). A callback known only at run
time, or an object callback whose static method a subclass of the object's declared class
redeclares, runs like `call_user_func()` does, with the callback's own class.
Outside a class, compiled code throws the `Error` without validating the callback first,
where PHP reports an invalid callback's `TypeError` before it. Inside `eval()`, a static
method callback forwards in every form, including one known only at run time.

`forward_static_call()` passes no named argument to its callback: PHP throws
`ArgumentCountError: forward_static_call() does not accept unknown named parameters` once
the arguments are evaluated, and so does `eval()`. Compiled code refuses a named argument
other than `callback:` at compile time, like other builtins; the string keys of an array
spread only at run time still reach the callback as named arguments (#2806).

## Static methods
Called with `::`, no `$this`.

## Class name reflection (`::class`)

`::class` returns a fully-qualified class name as a string. Named and scoped
receivers are resolved without constructing an object; an object-valued receiver
reads the concrete class from the object at runtime.

```php
<?php
namespace App;
class Logger {
    public static function tag() {
        return self::class;          // "App\Logger"
    }
}
echo Logger::class;                  // "App\Logger"
echo \App\Logger::class;             // "App\Logger"

$logger = new Logger("audit");
echo $logger::class;                 // "App\Logger"
```

Supported receivers: `Class::class`, `\Vendor\Class::class`, `self::class`,
`parent::class`, `static::class`, and statically known object-valued expressions
such as `$object::class` or `make_object()::class`.

`static::class` follows PHP late static binding and resolves to the called class.
`$object::class` follows the object's concrete runtime class, including when its
static type is a parent class. The receiver expression is evaluated exactly once.
For named receivers, elephc preserves PHP's written/imported spelling for the
`::class` string while still using case-insensitive class lookup for executable
operations such as `new`, `instanceof`, static method calls, and static property
access.

## Late static binding constructors (`new self()`, `new static()`, `new parent()`)

The `new self()`, `new static()`, and `new parent()` factory patterns are supported inside class methods:

```php
<?php
class Box {
    public string $label = "default";
    public static function make(): Box {
        return new self();
    }
}
$b = Box::make();
echo $b->label;                      // "default"

class Base {
    public string $kind = "base";
}

class Child extends Base {
    public static function makeBase(): Base {
        return new parent();
    }
}
```

`new static()` follows PHP late static binding and constructs an instance of the called class.

## Relative class types (`self`, `static`, `parent`)

`self`, `static`, and `parent` may be used as type declarations on method parameters, method return types, and properties. `self` and `parent` resolve lexically; a method return declared as `static` is late-bound to the call-site receiver:

```php
<?php
class Money {
    public function __construct(public int $amount) {}

    // `self` return type: enables fluent chaining.
    public function add(self $other): self {
        return new Money($this->amount + $other->amount);
    }
}

class Node {
    public ?self $next = null;     // a same-class (nullable) property
    public function __construct(public int $value) {}
}

trait Fluent {
    // In a trait, `static` stays late-bound within the using class hierarchy.
    public function self(): static {
        return $this;
    }
}
```

Rules:

- `self` resolves to the class the member is declared in; `parent` resolves to that class's parent.
- A method return declared as `static` binds to the receiver class or interface at each call site, including inherited methods and fluent chains.
- Overrides and interface implementations must preserve a required late-bound `static`; replacing it with the current concrete class is rejected for classes. Enums cannot be subclassed, so an enum's `self` return may satisfy a trait or interface requirement of `static`. Covariant narrowing such as `static|false` to `static` remains valid.
- They are accepted in parameter, return, and property type positions, and may be combined with the nullable shorthand (`?self`) or unions (`self|null`).
- Used inside a trait, `self` resolves to the using class and a return `static` remains late-bound within that class hierarchy.
- Using `self`, `static`, or `parent` as a type outside of a class is rejected.
- PHPDoc return annotations are not parsed for typing. A fluent API that needs late-static refinement must declare the native PHP return type `: static`; `@return static` alone does not change the inferred type.

## Dynamic instantiation (`new $variable()`)

`new $variable()` constructs an instance whose class is selected at runtime from a string variable:

```php
<?php
class Foo {}
class Bar {}

$cls = "Foo";
$obj = new $cls();                       // Foo instance
echo gettype($obj);                      // "object"

$missing = "NoSuchClass";
new $missing();                          // fatal: Class "NoSuchClass" not found
```

elephc resolves the class name case-insensitively against compile-time class metadata, matching PHP class lookup. A match dispatches through the same allocation path as `new ClassName()`, including constructor calls, declared property defaults, and supported built-in/SPL runtime storage initialization. Unknown class strings are fatal, and non-string class expressions are rejected with PHP's invalid class-name fatal.

## Dynamic method and static calls

A method or static method can be called by a name held in a variable:

```php
<?php
class Calculator {
    public function add(int $a, int $b): int { return $a + $b; }
    public static function version(): string { return "1.0"; }
}

$calc = new Calculator();
$method = "add";
echo $calc->$method(2, 3);        // 5 — dynamic instance method
echo $calc->{$method}(2, 3);      // 5 — brace form

$class = "Calculator";
echo $class::version();           // 1.0 — dynamic static call
$static = "version";
echo $class::$static();           // 1.0 — both class and method dynamic
echo $calc::version();            // 1.0 — static call on an object's runtime class
```

`$obj->$name(...)` and `$class::$name(...)` are equivalent to `call_user_func([$obj, $name], ...)` / `call_user_func([$class, $name], ...)`. A dynamic method name on a literal class also works (`ClassName::$name(...)`). Arguments are forwarded positionally. Nullsafe dynamic method calls (`$obj?->$name(...)` and `$obj?->{$expr}(...)`) short-circuit like other `?->` chains: if the receiver is `null`, the method-name expression and arguments are not evaluated and the result is `null`. **Named arguments are rejected** in dynamic calls because the target method — and therefore its parameter names — is not known at compile time.

## Anonymous classes (`new class {}`)

An anonymous class defines and instantiates a class in one expression. It may take constructor arguments, extend a class, and implement interfaces:

```php
<?php
interface Logger {
    public function log(string $message): string;
}

function make_logger(string $prefix): Logger {
    return new class($prefix) implements Logger {
        public function __construct(private string $prefix) {}

        public function log(string $message): string {
            return $this->prefix . ": " . $message;
        }
    };
}

echo make_logger("INFO")->log("started"); // INFO: started
```

Rules:

- Constructor arguments go before any `extends`/`implements` clause: `new class(args) extends P implements I { ... }`.
- Each anonymous class is compiled to its own uniquely-named class, so two `new class {}` expressions produce two independent types.
- Like a named class, an anonymous class does **not** capture variables from the enclosing scope; pass data in through the constructor.
- `new readonly class { ... }` is supported.

## Override rules
An override, an interface implementation, or an interface redeclaring a parent interface's method keeps every inherited parameter position: same pass-by-reference positions and same variadic shape. An inherited optional parameter must stay optional. As in PHP, a required parameter may become optional, and an instance method may append trailing optional parameters:

```php
<?php
interface PsrContainer { public function get(string $id); }
class Container implements PsrContainer {
    public function get(string $id, int $invalidBehavior = 1) { return "$id:$invalidBehavior"; }
}
function fetch(PsrContainer $c) { return $c->get("svc"); }
echo fetch(new Container()); // svc:1

interface Scaler { public function scale(int $by): int; }
class Doubler implements Scaler {
    public function scale(int $by = 2): int { return 10 * $by; }
}
echo (new Doubler())->scale(); // 20
```

An interface extending both the widening interface and the narrower one keeps the wider declaration when the widening parent is listed first (`interface K extends J, I`); PHP rejects the reverse order, and so does elephc. A call through the narrower parent or interface gets the override's defaults, and `func_num_args()` counts only the arguments the caller passed. Not yet supported: a widened override that calls `func_num_args()`/`func_get_args()` when an inherited parameter is optional and the parent method or interface does not count its own arguments, appending optional parameters to a static method, appending a variadic parameter, making a required parameter of a static or magic method optional when it is untyped or changes storage type (`int $a` to `?int $a = null`) or when the program uses `eval()`, a backtrace, or `func_get_args()` in that method, and calling a widened method on a `mixed`/untyped receiver whose candidate classes disagree on the parameter count (the call reports a member call on `null`).

## Traits
Flattened at compile time. Support: `use Trait;`, multiple traits, `insteadof`, `as`, trait properties, static trait methods.

An `as` adaptation takes one modifier, an alias, or both: a visibility (`foo as protected;`, `foo as private bar;`) or, as in PHP 8.3+, `final` (`foo as final;` makes the imported method final, `foo as final bar;` only the alias). A word after the modifier is always the alias, so `foo as public final;` aliases the method as `final`. `as static` and `as abstract` are rejected with PHP's `Cannot use "static" as method modifier in trait alias`, and `as readonly` with `Cannot use the readonly modifier on a method`. An abstract trait method made final stays an abstract final method of an abstract class, so no subclass can implement it, and a method of the same name on the importing class, enum or trait fails with `Cannot override final method T::foo`, while a concrete trait method made final can still be replaced there. `as final` on a method the trait declares private warns like `final private`.

Two traits that bring the same method name collide unless `insteadof` picks one, as in PHP: `Trait method B::foo has not been applied as C::foo, because of collision with A::foo`. The same trait method reached along two paths (`trait A { use T; } trait B { use T; } class C { use A, B; }`) is one method, not a collision. An abstract trait method is a requirement, not a definition: another trait's method or the class's own method satisfies it, and must be compatible with its signature.

Traits may declare abstract hooked property contracts. A concrete class using the trait must satisfy the contract directly or inherit it through an abstract base class that is later completed by a concrete child.

## Property access
`->` for properties and methods.

Writing through a receiver that is `null` at run time throws a catchable `Error`, as in PHP,
including a receiver whose static type is a class, such as a missing element of an
`array<Node>`: `$nodes[5]->count = 2` reports `Attempt to assign property "count" on null`,
and an element write or append (`$nodes[5]->items[] = 1`) reports `Attempt to modify property
"items" on null`. Reading the missing element still emits PHP's `Undefined array key` warning
first, where PHP fetches it for write silently.

### Dynamic property access

The property name can be computed at runtime with the `$obj->{$expr}` syntax,
where `$expr` is any expression that evaluates to a string. The same form works
as an assignment target and combines with the nullsafe operator (`$obj?->{$expr}`).

```php
<?php
class Point {
    public int $x = 1;
    public int $y = 2;
}

$p = new Point();
$field = "x";
echo $p->{$field};        // 1
$p->{$field} = 9;
echo $p->x;               // 9
```

### Undeclared property writes

An assignment to a name the class does not declare is accepted. PHP 8.5 creates the
property and reports `Deprecated: Creation of dynamic property C::$p is deprecated`;
elephc stores the value in the class's per-instance property hash and emits the same
notice when the write creates the entry. The name then participates in reads,
`isset()`, `unset()`, clone/copy, property enumeration, and `var_dump()` / `print_r()` /
`var_export()` exactly like an `#[\AllowDynamicProperties]` property. A stored entry wins
over `__isset()` and `__get()`: `isset($object->name)` answers from the entry, including a
stored `null` (which answers `false`), and only a name the hash does not hold reaches the
accessor. A class that declares `__get()` but no `__isset()` therefore still reports a
stored name as set, and never calls `__get()` for a probe.

```php
<?php
class Box { public int $x = 1; }
$b = new Box();
$b->y = 3;                // Deprecated: Creation of dynamic property Box::$y is deprecated
echo $b->y;               // 3
var_dump(isset($b->y));   // true
unset($b->y);
var_dump(isset($b->y));   // false
```

A `readonly` class carries PHP's no-dynamic-properties flag: the write still compiles,
but it throws `Error: Cannot create dynamic property C::$p` at runtime and creates
nothing. The same applies to php-src's internal readonly classes, including
`Uri\Rfc3986\Uri` and `Uri\WhatWg\Url`. A class marked `#[\AllowDynamicProperties]`
creates the property without the deprecation notice.

## Enums
```php
<?php
enum Color: int {
    case Red = 1;
    case Green = 2;
}
echo Color::Red->name;           // Red
echo Color::Red->value;          // 1
echo Color::from(2) === Color::Green; // 1
```
Pure and backed enums. Every case exposes the read-only `->name` property (the case identifier); backed cases also expose `->value`. Case names are case-sensitive and may use PHP keywords other than the reserved `class` name; their exact declaration spelling is retained, so `case Match` and `case MATCH` are distinct and report `Match` / `MATCH` through `->name`. Plus `::from()`, `::tryFrom()`, `::cases()`. Only `int` and `string` backing types.

As in PHP 8.2+, a backed case value may be a constant expression rather than a literal: a global `const` (also one declared later in the file or in a `require_once`d file), a class or interface constant (including one inherited from a parent class or implemented interface), and concatenation, arithmetic, bitwise shifts, or a constant ternary over them, for example `case Orders = API_PREFIX . "orders";` or `case NotFound = HttpCodes::BASE_ERROR + 4;`. The value is folded at compile time and must produce the backing type: an `int` constant cannot back a `string` enum (`Enum case type int does not match enum backing type string`, as in PHP), and folded duplicates are rejected like literal duplicates (`Duplicate value in enum E for cases A and B`). Not yet folded, and reported as `Enum case value E::A cannot be evaluated at compile time`: the enum's own constants (`self::X`), constants of an enum declared later in the file, runtime `define()` constants, float operands in a concatenation, and enum-case property reads such as `Other::Case->value`.

Like PHP, an `int`-backed enum's `::from()` / `::tryFrom()` accept a numeric string and coerce it to the integer backing value (`Color::from("2")` returns `Color::Green`). A numeric string with no matching case throws `ValueError`; a non-numeric string (e.g. `"x"`, `"1abc"`, `"0x1"`, `"INF"`, or `"NAN"`) throws `TypeError`, matching PHP's coercive typing, and so does a numeric string outside the `int` range (`"9223372036854775808"`, `"1e999"`).

A dynamically-typed (`mixed`) argument — such as a `foreach` value or an untyped parameter — is also accepted and coerced on its runtime type: an integer or numeric string resolves (or throws `ValueError`), a float truncates, a bool/null coerces, and an array/object/resource/closure throws `TypeError` naming the given type (objects report `object` rather than the class name).

### Enum methods, constants, and interfaces

Enums may declare instance methods, static methods, constants, and an `implements` clause. Instance methods dispatch on the case singleton, so `$this` is the case:

Trait constants are imported alongside trait methods. Reflection lists the enum's own cases and constants in declaration order, followed by imported trait constants. Instance and static methods retain their `final` modifiers. Enum methods cannot remain abstract, including abstract requirements imported from traits.

```php
<?php
interface HasLabel {
    public function label(): string;
}

enum Suit: string implements HasLabel {
    case Hearts = "H";
    case Spades = "S";

    const COUNT = 2;

    public function label(): string {
        return match ($this) {
            Suit::Hearts => "Hearts",
            Suit::Spades => "Spades",
        };
    }

    public function code(): string {
        return $this->value;          // backing value
    }

    public static function default(): self {
        return Suit::Hearts;          // static factory
    }
}

echo Suit::Hearts->label();           // Hearts
echo Suit::default()->code();         // H
```

Rules:

- Instance methods may use `$this` (the case), `match ($this)`, the case `$this->name`, the backing `$this->value`, and `self::CONST`.
- Static methods dispatch like class static methods and can act as factories.
- An enum can `implements` one or more interfaces and be used through them.
- Magic methods other than `__call()`, `__callStatic()` and `__invoke()` are rejected in an
  enum, also when a trait provides them, as in PHP.
- Calls through an enum interface bind runtime array unpacks against the selected
  implementation's parameter names and defaults. Supplied values are type-checked
  before later missing arguments, including static unpacks with numeric or named
  keys. Source arrays run once, duplicate named keys keep their last value, and
  binding stops at the first omitted required parameter. Named omissions are
  diagnosed by the selected enum method at runtime rather than rejected before
  argument side effects. Fractional key conversion is diagnosed only while
  constructing the source array, not again when checking its supplied values.
  Literal `false`, `iterable` and `callable` hints are checked before storage
  conversion. Variadic diagnostics report the supplied argument's PHP position,
  not the collector parameter's position or name. Named variadic entries preserve
  their keys without increasing the positional argument count. A method's returned
  reference remains usable after unpacking.
- Enums can `use` traits that provide methods, including `insteadof` and `as`
  adaptations. Traits with properties are rejected because PHP enums cannot have
  properties.
- `self`/`static` type hints in enum methods resolve to the enum.

Enum constants are readable both inside the enum (`self::CONST`) and from outside it (`EnumName::CONST`). Enum method bodies are type-checked like class method bodies, so a mismatched return type or an undefined variable inside an enum method is reported.

### Enum cases as defaults

An enum case is a constant expression, so it may be the default of a property, a static property, a promoted constructor property, or a parameter:

```php
<?php
enum Level {
    case Low;
    case High;
}

class Config {
    public static Level $shared = Level::High;   // static property
    public Level $level = Level::Low;            // declared property

    public function __construct(
        public Level $promoted = Level::High,    // promoted property
    ) {}
}

function log(string $message, Level $at = Level::Low): void {}   // parameter

$config = new Config();
var_dump($config->level === Level::Low);         // bool(true)
```

Every form stores the case's **canonical singleton**, so `===` against the case holds, exactly as it does for a case read anywhere else. Cases are materialized lazily, and a default is resolved through that same materialization rather than by copying the slot, so a default written before the case's first use elsewhere in the program is still the singleton and not `null`.

Instance and static defaults also support nullable (`?Level` or `Level|null`), union,
and `mixed` property types. Class and interface constant aliases resolve to the same
case; `self::` and `parent::` bind to the property's declaring class, including on
inherited properties and properties shadowing a private parent slot. PHP forbids
`static::` in a property default. `ReflectionClass::getDefaultProperties()` and
`ReflectionProperty::getDefaultValue()` return the enum case object for both pure
and backed enums, including when these APIs are called inside `eval()`.

Aliases can also select a case from a constant array, such as
`const DEFAULT = self::CASES[0]`. Evaluated cases retain PHP's materialization
order; cases on an untaken conditional branch remain lazy. The same projections and
branches can be written directly on the property (`public Level $first =
Holder::CASES[0];`, `public Level $level = Level::Low ? Level::High : Level::Low;`),
an offset or key may itself depend on an enum (`self::CASES[Level::Low ? 1 : 0]`),
and a scalar property may be selected by an enum condition (`public int $n =
Level::Low ? 1 : 2;`); all of them initialize and reflect like PHP.

A default naming a case that does not exist is a compile error (`Undefined enum case: Level::Missing`), and a scoped constant that resolves to a scalar is still rejected for an enum-typed slot.

### Built-in `SortDirection`

PHP 8.6's global unit enum is available without a user declaration:

```php
<?php
function sqlSortKeyword(SortDirection $direction): string {
    return match ($direction) {
        SortDirection::Ascending => "ASC",
        SortDirection::Descending => "DESC",
    };
}

echo sqlSortKeyword(SortDirection::Descending); // DESC
```

`SortDirection` has two cases, `Ascending` and `Descending`, no backing value, and works with enum case identity, `SortDirection::cases()`, `enum_exists()`, type declarations, `match`, imports, and fully-qualified `\SortDirection` references.

## Magic methods
- `__construct(...)` — runs at instantiation
- `__destruct()` — runs when the object is released (see below)
- `__clone()` — runs after `clone $object` creates the shallow copy
- `__toString()` — string coercion
- `__get($name)` — reading an undeclared property
- `__set($name, $value)` — writing an undeclared property
- `__isset($name)` — `isset()`/`empty()` on an undeclared or inaccessible property
- `__unset($name)` — `unset()` of an undeclared or inaccessible property
- `__invoke(...$args)` — calling an object directly, including `$this(...)` from inside its own class. The class that contains `$this(...)` must declare or inherit `__invoke`: an abstract parent that relies on a subclass's `__invoke` is refused at compile time, where PHP resolves it at run time
- `__call($name, $args)` — intercepting missing instance methods
- `__callStatic($name, $args)` — intercepting missing static methods

Instance `__call` dispatch also works through `mixed` and bare `object` receivers.
The hook receives the method name as written and an argument array that preserves
named keys, including keys supplied through argument unpacking. Exceptions thrown
by the hook remain catchable, and temporary argument containers are released on
both normal return and exception unwinding.

## Property interception (`__get`, `__set`, `__isset`, `__unset`)

When code reads, writes, tests, or removes a property that the class does not
declare, the matching magic method is invoked. This lets a class expose virtual
properties backed by any internal representation:

```php
<?php
class Config
{
    private bool $debugEnabled = true;

    public function __get(string $name): bool
    {
        return $name === "debug" && $this->debugEnabled;
    }

    public function __isset(string $name): bool
    {
        return $name === "debug" && $this->debugEnabled;
    }

    public function __unset(string $name): void
    {
        if ($name === "debug") {
            $this->debugEnabled = false;
        }
    }
}

$config = new Config();
echo isset($config->debug) ? "on" : "off";  // on  → __isset
unset($config->debug);                        //     → __unset
echo isset($config->debug) ? "on" : "off";  // off → __isset
```

`isset($obj->prop)` returns the boolean result of `__isset`; `unset($obj->prop)`
runs `__unset` for its side effects. Both fire only for properties the class does
not declare *or cannot access from the calling scope* — a property the caller can
see is read, tested, and removed directly, exactly as in PHP.

Contract: `__isset` and `__unset` must be non-static and public, and each takes
exactly one argument (the property name). `__isset` returns `bool`.

### `unset()` on a declared property

`unset($obj->prop)` on a property the caller can see removes it from the instance
without consulting `__unset`. For a **typed** property PHP returns the slot to its
*uninitialized* state, and elephc reproduces that exactly:

```php
<?php
class Row { public int $id = 3; public string $label = "a"; }
$row = new Row();
unset($row->id, $row->label);

var_dump(isset($row->id));  // false
print_r($row);              // Row Object ( )  — both properties are gone
echo $row->id;              // Error: Typed property Row::$id must not be
                            //        accessed before initialization
$row->id = 9;               // assigning again brings the property back
var_dump(isset($row->id));  // true
```

`isset()` on a typed property that was never initialized (or was unset) answers
`false` without raising the uninitialized-read error, matching PHP. The same
suppression applies to `empty()`, `??`, and `??=`: `$row->id ?? "none"` answers
the default instead of raising, on instance and static typed properties alike,
including reads through a nullable receiver (`?Row $r` → `$r->id ?? "none"`). A
plain read still raises the catchable `Error`.

An eval function can retain a reference parameter bound to an ordinary `mixed`
instance property. The alias observes subsequent native and eval writes and can
outlive the object. Cloning preserves shared aliases; unsetting the property
detaches its storage while surviving aliases keep their value.

The same eval reference-parameter binding shares ordinary `mixed` static
properties with native reads, writes and aliases. Inherited static properties
share their declaring class's storage; a redeclaration in a child has separate
storage. Static storage releases its owner during request teardown. PHP rejects
unsetting a static property, so that operation leaves the shared value intact.

### `unset()` on a dynamic property

A property that lives in the object's **dynamic-property hash** — every `stdClass`
property, and any undeclared name on an `#[AllowDynamicProperties]` class — is
genuinely removable, so `unset()` matches PHP exactly: the key disappears, `isset()`
answers `false`, the value renderers stop listing it, unsetting the same name twice
or unsetting a name that was never set are both no-ops, and a later write recreates
the property at the end of the property order.

```php
<?php
$o = new stdClass();
$o->a = 1;
$o->b = "two";
unset($o->a);

var_dump(isset($o->a));   // false
echo json_encode($o);     // {"b":"two"}
unset($o->a);             // no-op
unset($o->never_set);     // no-op
$o->a = 9;
echo json_encode($o);     // {"b":"two","a":9}
```

Declared slots on an `#[AllowDynamicProperties]` class keep the fixed-slot rules
above; only undeclared names go through the hash.

One shape is refused here: a class that declares `__unset()` **and** allows dynamic
properties. PHP calls `__unset()` only when the dynamic name is absent at the unset
site and removes the entry silently when it is present, so the choice depends on
runtime state that elephc resolves statically. It reports an unsupported-feature
diagnostic instead of guessing.

### `unset()` limitations

`unset()` supports fixed declared properties with and without a PHP type. A typed
property becomes uninitialized, so a later read raises `Error: Typed property ... must
not be accessed before initialization`. An untyped fixed property selected by a
reachable `unset()` uses boxed `mixed` storage with an internal removed marker. While
removed, `isset()` answers `false`, object-property renderers omit the property, and a
normal read emits `Warning: Undefined property: C::$foo` and answers `null`. A later
assignment clears the marker and recreates the property with any supported PHP value.

For an object-owned typed property referenced through `$alias = &$object->value`
or a method returning that property by reference, `unset()` installs a fresh
uninitialized cell. Surviving aliases keep the old value, and later writes to the
property leave those aliases detached. Native code and opaque eval use the same
operation, including when the old value's destructor recreates the property.
Borrowed constructor-promoted references (`public function __construct(public int
&$p) {}`) and untyped reference-property slots remain unsupported.

Packed fields are also rejected because their native layout has no room for a removed
marker. A dynamic name on a class that both permits dynamic properties and declares
`__unset()` remains unsupported because PHP chooses between hash removal and the magic
method from runtime property state.

## Static call interception (`__callStatic`)

`__callStatic` is the static counterpart of `__call`: a static call to a method
the class does not define is forwarded to `__callStatic`, which receives the
called method name and an array of the arguments. Subclasses inherit it.

```php
<?php
abstract class Query
{
    public static function __callStatic(string $method, array $args): string
    {
        return $method . "(" . implode(", ", $args) . ")";
    }
}

class User extends Query {}

echo User::where("active", "1");  // where(active, 1)  → __callStatic
echo User::orderBy("name");        // orderBy(name)      → __callStatic
```

Contract: `__callStatic` must be declared `public static` and takes exactly two
arguments — the method name (`string`) and the argument list (`array`).

### Callables of intercepted methods

`__call` and `__callStatic` also answer callables: `$object->anything(...)`,
`User::anything(...)`, `[$object, $name]`, `[User::class, $name]` and `"User::$name"`,
whether they are called, passed to a function or given to `Closure::fromCallable()`.
`is_callable()` accepts them too. A private or protected method the caller cannot reach is
intercepted in the same way.

```php
$where = User::where(...);
echo $where("active", "1");                          // where(active, 1)
echo (new ReflectionFunction($where))->getName();    // where
```

Reflection reports such a closure as an internal method of the class that declares the
magic method: it has the name that was asked for, the magic method's attributes, and one
`mixed ...$arguments` parameter for the `(...)` form (none for `Closure::fromCallable()`).

## Object cloning (`clone`)

`clone $object` creates a shallow copy of a user object or `stdClass` instance:
declared property slots are copied into a new object, dynamic properties are
copied into a separate hash table, and object-valued properties still point at
the same nested object just like PHP.

```php
<?php
class Child {
    public int $x = 1;
}

class Boxed {
    public Child $child;
    public function __construct() {
        $this->child = new Child();
    }
    public function __clone(): void {
        // Runs on the copy after the shallow copy has been created.
        $this->child->x = $this->child->x + 1;
    }
}

$a = new Boxed();
$b = clone $a;
```

`__clone` must be non-static, take no arguments, and if it declares a return
type the return type must be `void`. PHP permits any visibility for `__clone`;
elephc checks that the `clone` expression is allowed to access the hook from the
current scope. A private `__clone` can therefore be used from inside the
declaring class, while cloning that object from unrelated global code is
rejected.

Runtime-managed built-in objects whose storage is not represented as ordinary
declared properties are not cloneable yet. This includes `Fiber`, `Generator`,
Reflection objects, and SPL containers/iterators with native storage such as
`SplFixedArray`, `SplDoublyLinkedList`, `SplStack`, `SplQueue`,
`IteratorIterator`, `CallbackFilterIterator`, and
`RecursiveCallbackFilterIterator`.

## Destructors (`__destruct`)

A class may declare `public function __destruct(): void` to run cleanup when an
object is released. elephc uses reference counting, so the destructor runs as
soon as the last reference goes away — there is no separate garbage-collection
delay. It fires when:

- a local variable holding the object goes out of scope (including on early
  `return` and during exception unwinding);
- the variable is reassigned or `unset()`, releasing the previous object;
- the object was the last element keeping a containing array or object alive;
- the program ends, for objects still referenced by top-level variables.

The destructor runs **before** the object's properties are released, so it can
still read `$this` and its properties. This makes RAII-style cleanup natural:
acquire a resource in `__construct`, release it in `__destruct`.

```php
<?php
class TempFile
{
    private string $path;
    public function __construct(string $path)
    {
        $this->path = $path;
        file_put_contents($this->path, "scratch");
    }
    public function __destruct()
    {
        unlink($this->path);   // runs automatically when the object is released
    }
}
```

Rules and notes:

- `__destruct` must be non-static and take no arguments. Any visibility is
  allowed (PHP calls it regardless), so it may be `public`, `protected`, or
  `private`.
- A subclass without its own `__destruct` inherits its parent's.
- Calling `$obj->__destruct()` explicitly runs it like any other method and
  returns what it returns. When the runtime calls it, that result is discarded.
- Taking a temporary copy of `$this` inside the destructor is safe; the object
  is not freed twice.
- Objects that form a reference cycle (e.g. `$a->next = $b; $b->next = $a;`) are
  reclaimed by the targeted cycle collector, and their destructors still run. The
  collector is eager — it reclaims an unreachable island as soon as the last
  outside reference drops — so for cyclic objects the destructor *timing* can
  differ from PHP's deferred cycle collector, and the order among the cycle's
  members is unspecified.
- **Object resurrection is not supported**: storing `$this` somewhere that
  outlives the destructor (so the object would survive) does not keep it alive —
  the object is still freed once the destructor returns. Avoid retaining `$this`
  past the end of `__destruct`.

## Attributes

PHP 8.0 attributes (`#[Name]`) decorate declarations. elephc parses attributes at every site PHP allows: classes, interfaces, traits, enums, enum cases, top-level functions, methods, properties, function/method/closure parameters (incl. promoted constructor params), closures, and arrow functions. Class, enum, function, method, property, class-constant, enum-case, and function/method-parameter attributes have limited runtime reflection through the helpers below; attributes on other declaration sites are currently validated for syntax and kept only in the AST.

```php
<?php
#[Author("Ada"), Version(1)]
class Greeter {
    #[Slot]
    public string $who;

    public function __construct(#[Required] string $who) {
        $this->who = $who;
    }

    #[Pure]
    public function greet(): void { echo "Hello"; }
}

class LoudGreeter extends Greeter {
    #[\Override]
    public function greet(): void { echo "HELLO"; }
}

$pure = #[Pure] fn (int $x) => $x + 1;

#[Memoized]
function double(int $x): int { return $x * 2; }
```

Supported syntax:
- single attribute: `#[Foo]`
- attribute with arguments: `#[Bar(1, "two")]`
- named attribute arguments: `#[Bar(path: "/home", secure: true)]`
- multiple attributes per group: `#[A, B(1)]`
- stacked groups: `#[A] #[B]`
- fully-qualified names: `#[\Symfony\Contracts\Service\Attribute\Required]`

`#` outside an attribute group introduces a PHP-style line comment, identical to `//`. Attributes before non-declaration statements (`echo`, `if`, assignments) are rejected — PHP's strict rule.

### Compile-time enforced attributes

- **`#[\Override]`** (PHP 8.3) — the type checker verifies that the marked method actually overrides a method declared in a parent class or implemented interface (transitively). A typo in the method name or a missing parent method becomes a compile-time error: `<class>::<method>() has #[\Override] attribute, but no matching parent method was found`. Both the unqualified `#[Override]` and fully-qualified `#[\Override]` forms are recognized.
- **`#[\Deprecated]`** / **`#[\Deprecated("reason")]`** (PHP 8.4) — calls to the marked function, method, or static method emit a compile warning: `Call to deprecated function: name() — reason`. The reason argument (if a string literal) is appended to the message.
- **`#[\AllowDynamicProperties]`** (PHP 8.2) — instances of the marked class accept assignment of undeclared properties at runtime. Each instance carries a per-object hashtable side-table allocated by the constructor (~296 bytes); the type checker accepts undeclared reads as `mixed`. The hashtable is freed automatically with the object.
  `property_exists()` reports declared slots only: a name created dynamically on an instance
  is visible to `isset()`, reads, and `unset()`, but `property_exists($object, "name")`
  answers `false` (PHP answers `true` for an object target and `false` for a class string).

Built-in attributes follow PHP class-name resolution. In a namespace, `#[Deprecated]` means `#[CurrentNamespace\Deprecated]`; use `#[\Deprecated]` or an import alias such as `use Deprecated as Old; #[Old]` to target the global built-in attribute.

```php
<?php
#[\AllowDynamicProperties]
class Bag {
    public int $declared = 1;
}

$b = new Bag();
$b->extra = 42;          // accepted, stored in side-table
$b->name = "elephc";     // heterogeneous values supported
echo $b->declared;        // 1
echo $b->extra;           // 42
echo $b->name;            // "elephc"
echo $b->missing;         // empty (Mixed null)
```

User-defined attributes (e.g. `#[Author]`, `#[Pure]`, `#[Memoized]`) parse and persist in the AST. They have no compile-time semantics, but their **names** and literal positional or named **arguments** are reachable at runtime through lightweight helper builtins and the supported Reflection API:

```php
<?php
#[Author("Ada"), Version(1)]
class Greeter {}

#[\Override]
class Solo {}

#[Route(path: "/api/users", method: "GET", secure: true)]
class UserController {}

foreach (class_attribute_names('Greeter') as $name) {
    echo $name, "\n";
}
// Author
// Version

echo class_attribute_names('Solo')[0]; // "Override" (resolved name)

foreach (class_attribute_args('UserController', 'Route') as $key => $arg) {
    echo $key, "=", $arg, "\n";
}
// path=/api/users
// method=GET
// secure=1     ← `true` echoes as 1 in PHP
```

`class_attribute_args()` returns an `array<int|string, mixed>`: positional arguments keep integer keys, named arguments keep their PHP argument names as string keys, and values preserve their original PHP type — strings stay strings, ints stay ints, floats stay floats, booleans stay booleans, `null` is `null`, and supported nested arrays stay arrays. The args are interned at compile time and boxed into mixed cells on demand at the call site.

For a more PHP-idiomatic API, `class_get_attributes()` and `ReflectionClass::getAttributes()` return the same data wrapped as `ReflectionAttribute` instances:

```php
<?php
#[Author("Ada", 1815), Version("1.0", true)]
class Greeter {}

foreach (class_get_attributes('Greeter') as $attr) {
    echo $attr->getName(), ": ";
    foreach ($attr->getArguments() as $arg) {
        echo "[", $arg, "]";
    }
    echo "\n";
}
// Author: [Ada][1815]
// Version: [1.0][1]
```

`getAttributes()` is available on every reflector: see [Reflection](reflection.md) for the whole
API, its filters, and the difference between `getArguments()` and `newInstance()`.

| Function | Signature | Description |
|---|---|---|
| `class_attribute_names()` | `class_attribute_names($class_name): array` | Return the resolved attribute names decorating the class |
| `class_attribute_args()` | `class_attribute_args($class_name, $attribute_name): array` | Return the supported literal positional/named arguments for the first matching class attribute |
| `class_get_attributes()` | `class_get_attributes($class_name): array` | Return `ReflectionAttribute` objects for the class attributes |

These three elephc functions take a class name known at compile time, a string literal or
`ClassName::class`. When several attributes share a name, `class_attribute_args()` answers for the
first one, and it leaves out an argument that refers to a constant or an enum case; the reflector
returned by `class_get_attributes()` evaluates it.

### Class constants

```php
<?php
class Math {
    const int PI = 314;
    public const int|float E = 271;
    const TAU = self::PI * 2;
}
echo Math::PI;        // 314
echo self::PI;        // inside Math methods

interface Limits {
    const MAX = 100;
}
class Bound implements Limits {
    public function get(): int { return Limits::MAX; }
}
```

A single `const` may declare several constants, separated by commas — `const A = 1, B = 2;` — with the optional declared type and the visibility shared by the whole list and each name carrying its own required value.

Class constants (PHP 7.1+ visibility, PHP 8.1+ `final`, PHP 8.3+ declared types) live on classes, interfaces, traits, and enums. Names are case-sensitive and may use PHP keywords other than the reserved `class` name; exact declaration and access spelling is preserved. Declared types are enforced on initializer values, and an overriding constant must preserve or narrow an inherited class/interface type. PHP-forbidden constant types (`void`, `never`, and `callable`) are rejected. Typed constants expose their declared named, nullable, union, or intersection metadata through `ReflectionClassConstant::hasType()` and `getType()`; untyped constants and enum cases continue to report `false` and `null`. Constant values (scalars, strings, and arrays, including mixed literals whose spreads renumber integer keys the way PHP does) are reflected through `ReflectionClass::getConstant()`, `getConstants()`, and `ReflectionClassConstant::getValue()`. Implicit keys after negative integer keys follow the selected PHP profile: they restart at `0` through PHP 8.2 and continue at the next integer from PHP 8.3 onward.

Constants are inherited from parents and implemented interfaces (transitively). At codegen time elephc inlines the constant's foldable value at every access site — there is no runtime lookup. Class constant expressions may reference other class constants through `ClassName::CONST`, `self::CONST`, or `parent::CONST`; `self::class` and `parent::class` are also accepted. `self::` and `parent::` are early-bound to the declaring class, matching PHP. `static::CONST` is rejected in class constant expressions because PHP does not allow late-static binding in compile-time constants. Attributes on class constants are accepted and retained for reflection.

## Limitations
- A missing instance method on a `final` class is a compile-time `Undefined method` error, where PHP raises a runtime `Error`. A non-final class accepts the call and raises at run time.
- A call to an instance method that the static ancestor does not declare, when descendants declare it only privately or protectedly, raises PHP's catchable `Error` naming one such descendant instead of the runtime class. A public descendant method, or a descendant `__call()`, still dispatches on the runtime class.
- Runtime dispatch on a boxed or ancestor-typed receiver does not check visibility: when one class declares the method publicly and the runtime class declares it private or protected, or when the receiver is `mixed`, the hidden method runs where PHP raises `Error: Call to private method X::m() from global scope`.
- `readonly static` properties are rejected to match PHP. Static properties in a `readonly class` are still mutable.
- Backed property hooks may read and write their own backing slot.
- `unset()` is supported on typed declared properties, including object-owned reference cells (the property becomes uninitialized and surviving aliases keep their detached value), untyped fixed properties selected by reachable removal paths (the slot carries an internal removed marker), and dynamic properties (`stdClass`, undeclared names on `#[AllowDynamicProperties]` classes, where the entry is removed). It is rejected on borrowed or untyped reference-property slots, packed fields, and dynamic names of a class that also declares `__unset()`. See "`unset()` limitations" above.
- Class constants must be literal-or-foldable expressions; cyclic constant references are not supported.
- Class and function attribute names and supported literal args are exposed at runtime through `class_attribute_names()`, `class_attribute_args()`, `class_get_attributes()`, and the supported `ReflectionClass`/`ReflectionObject`/`ReflectionEnum`/`ReflectionFunction`/`ReflectionMethod`/`ReflectionProperty`/`ReflectionParameter`/`ReflectionClassConstant`/`ReflectionEnumUnitCase`/`ReflectionEnumBackedCase::getAttributes()` APIs; function and method parameter names, counts, positions, optional/variadic/by-reference flags, declared-type presence, simple named, union, and intersection type metadata, function and method parameter attributes, supported scalar/null/class-constant/array/object parameter defaults, parameter declaring-class/function metadata, and reflected member/constant declaring-class metadata are exposed through the supported Reflection APIs. `#[\Override]`, `#[\Deprecated]`, and `#[\AllowDynamicProperties]` are enforced/diagnosed/honored at compile time and runtime; `#[\SensitiveParameter]` replaces backtrace arguments with `SensitiveParameterValue` wrappers in native code and eval. Core attribute targets and repeatability are validated, with `#[\DelayedTargetValidation]` deferring target errors to reflection construction. `#[\NoDiscard]` diagnoses discarded direct-call results; assigning a result to `$_` explicitly consumes it.
