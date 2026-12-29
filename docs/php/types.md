---
title: "Types"
description: "Data types supported by elephc: int, float, string, bool, array, null, mixed, iterable, resource, callable, object, enum, and extension types."
sidebar:
  order: 1
---

## Data Types


| Type             | Supported        | Notes                                                                                                                  |
| ---------------- | ---------------- | ---------------------------------------------------------------------------------------------------------------------- |
| `int`            | Yes              | 64-bit signed integer. Literals: decimal `42` / `1_000_000`, hexadecimal `0xFF` / `0xFF_FF`, legacy octal `0755` / `0_755`, explicit octal `0o755` / `0O755` (PHP 8.1+), binary `0b1010` / `0B1010` (PHP 5.4+). Numeric separators `_` allowed between digits in any base (PHP 7.4+). |
| `string`         | Yes              | Pointer + length pair, double and single quoted                                                                        |
| `null`           | Yes              | Sentinel value, coerces to `0`/`""` in operations                                                                      |
| `bool`           | Yes              | `true`/`false` as distinct type. `echo false` prints nothing, `echo true` prints `1`. Coerces to 0/1 in arithmetic.    |
| `float`          | Yes              | 64-bit double-precision. Literals: `3.14`, `.5`, `1.5e3`, `1.0e-5`, `1_000.5`, `1e1_0`. Constants: `INF`, `NAN`.       |
| `array`          | Yes              | Indexed (`[1, 2, 3]`) and associative (`["key" => "value"]`). Heterogeneous indexed and associative payloads widen to boxed `mixed`. Arrays use copy-on-write semantics. |
| `array<T>`       | Yes (extension)  | Pins the element type so it keeps register-width storage instead of widening to boxed `mixed`. An elephc extension rejected by `--strict-php`; see [Generics](../beyond-php/generics.md). |
| `array<K, V>`    | Yes (extension)  | The associative form: hash storage with both halves typed. `K` must be `int`, `string`, or `mixed`. Not interchangeable with `array<T>`, which is a packed element vector: a list assigned or passed to an `array<K, V>` slot is converted (see [Lists passed to `array<K, V>` parameters](./functions.md#lists-passed-to-arrayk-v-parameters)), while a keyed array is never accepted as an `array<T>`. Also rejected by `--strict-php`. |
| `Box<T>`         | Yes (extension)  | A generic class or interface named with type arguments. Instantiated into one ordinary class per distinct argument list, so `Box<int>` holds a machine integer where `Box<string>` holds a string. An elephc extension rejected by `--strict-php`; see [Generics](../beyond-php/generics.md). |
| `mixed`          | Yes              | Supported in type hints and typed locals. Runtime values are boxed with a per-value tag, including heterogeneous array payloads and union storage. |
| `iterable`       | Yes              | PHP pseudo-type for `array \| Traversable`. Supports indexed arrays, associative arrays, `Iterator`, and `IteratorAggregate`; runtime operations (`foreach`, `echo`, `gettype()`, `var_dump()`, `===`, casts, `is_iterable()`) dispatch on heap-kind, value-type, or interface metadata as needed. |
| `resource`       | Inferred only    | File handles and standard streams are modeled separately from integers. `fopen()` returns `resource\|false`, and `STDIN`, `STDOUT`, and `STDERR` are stream resources. PHP does not allow `resource` as a type declaration, so elephc does not accept `resource` annotations. |
| `callable`       | Yes              | Closures, arrow functions, first-class callables, and FFI callback parameters.                                         |
| `object`         | Yes              | Class instances. Heap-allocated, fixed-layout. `new ClassName(...)`; the generic `object` type hint accepts any class, interface, or enum object. |
| `enum`           | Yes              | Pure and backed enums. Cases are singletons. Backed enums support `->value`, `::from()`, `::tryFrom()`, `::cases()`.   |
| `int|string`     | Yes              | Union type — variable accepts any of the listed types. Lowered to Mixed at runtime.                                    |
| `?int`           | Yes              | Nullable shorthand — sugar for `int|null`. The explicit `T|null` form (e.g. `A|null`) is also accepted.                |
| `string|null`    | Yes              | Union with the `null` literal type. Folds to the nullable shorthand `?string`, so `string|null` and `?string` are identical. |
| `int|false`      | Yes              | Union with the `false` literal subtype (PHP's `strpos`-style return). The checker keeps `false` distinct from `bool`; both use the same boolean runtime representation. |
| `void`           | Return only      | Valid as a function, method, closure, arrow, or extern return type. Internally, `null` is represented as `Void`.        |
| `never`          | Return only      | Marks a function, method, closure, or interface method that **never returns** — it must always `throw`, call `exit()`/`die()`, or loop forever. Returning is rejected at type-check time. |
| `ptr` / `ptr<T>` | elephc extension | Raw 64-bit pointer, optionally carrying a checked compile-time pointee tag. See [Pointers](../beyond-php/pointers.md). |
| `buffer<T>`      | elephc extension | Fixed-size contiguous storage for POD scalars, C widths (`buffer<u8>`, `buffer<f32>`), pointers, or packed records. See [Buffers](../beyond-php/buffers.md). |
| `packed class`   | elephc extension | Flat POD record type with compile-time field offsets. See [Packed Classes](../beyond-php/packed-classes.md).           |

Integer-form numeric literals keep the `int` type only while they fit in PHP's signed 64-bit range. Larger decimal, hexadecimal, octal, or binary literals are promoted to `float`, matching PHP on 64-bit builds.

### Literal pseudo-types in unions

PHP lets `null`, `false`, and `true` appear as type members. elephc accepts them in parameter and return positions, and accepts `null` and `false` as property types, matched case-insensitively like the other built-in type names; a property type containing `true` is rejected (see [Literal property types](#literal-property-types)).

```php
<?php
function find(string $haystack, string $needle): int|false {
    return strpos($haystack, $needle); // a real int, or the literal false
}

function label(?string $name): string|null {
    return $name === '' ? null : $name;
}

class Setting {
    public string|null $value = null;
}
```

Rules:

- `T|null` is exactly equivalent to the nullable shorthand `?T` — both compile to the same type, so `string|null` and `?string` are interchangeable.
- `false` remains a distinct subtype in declarations such as `int|false`, and `bool` accepts it. A union that also contains `bool` absorbs the redundant `false` member. Literal `true` types use `bool`; the runtime representation of `false` is the ordinary boolean representation.
- A multi-member union may mix these with other members (`int|string|null`); the `null` member keeps the whole union nullable.
- The nullable shorthand still may not be combined with a pipe union: write `T|null`, not `?T|U`.

### Intersection types

An intersection type `A&B` (PHP 8.1) declares a value that satisfies every listed class/interface. elephc accepts the syntax in parameter and return positions:

```php
<?php
function render(Renderable&Cacheable $widget): string {
    return $widget->render();
}
```

The `&` is recognized as an intersection only when it is followed by another type; a `&` before a variable (`int &$x`) remains the by-reference marker. The nullable shorthand cannot be combined with an intersection: `?A&B` is rejected, matching PHP.

Current limitation: the value is typed as its **first** listed member, so member access resolves against that member (`$widget->render()` above, from `Renderable`). Methods declared only on later members are not yet resolved, and argument compatibility is checked against the first member. Full structural intersection resolution is planned.

The internal `PhpType` model also includes `TaggedScalar`, which is not PHP
syntax and cannot be written in source code. Codegen uses it only for the
default tagged null representation of `int|null` values, storing an inline
`{payload, tag}` pair instead of a heap-boxed `mixed` cell.

### Never

`never` marks a function, method, closure, or interface method that **must not return normally**. The function body is expected to either `throw`, call `exit()`/`die()`, or loop forever.

```php
<?php
function panic(string $msg): never {
    throw new RuntimeException($msg);
}

class Failer {
    public function fail(): never {
        throw new \Exception("boom");
    }

    public static function bail(int $code): never {
        exit($code);
    }
}

interface Aborts {
    public function abort(): never;
}
```

Rules:

- valid as a return type for functions, closures, instance methods, static methods, and interface methods
- matched case-insensitively like PHP's built-in type names (`never`, `Never`, and `NEVER` are equivalent)
- must be used as a standalone return type; `?never`, `never|null`, and `int|never` are rejected
- not valid as a parameter, property, or typed local
- declaring `: never` and then writing `return $value;` (or even bare `return;`) is rejected at type-check time
- `: never` is the **bottom type** in the type system: it is a subtype of every other type, so a child method may override a parent that returns `void`/`int`/etc. with `: never`
- the reverse is rejected: a parent or interface method declared as `: never` requires the child/implementation to declare a compatible return type
- if execution falls through a `: never` function or method body, elephc emits a runtime fatal error instead of returning to the caller

### Typed local declarations

```php
<?php
int|string $value = 1;
?int $maybe = null;
```

Rules:

- union types are supported in typed local declarations, for example `int|string`
- nullable shorthand `?T` is supported as sugar for `T|null`
- at runtime these values are lowered to the compiler's boxed tagged representation
- `?T|U` is not accepted; write `T|U|null` explicitly instead
- method calls and property access work on object unions — a single object class plus scalars (`A|false`, `A|null`) and unions of two or more distinct object classes (`A|B`, `A|B|false`). The method/property must exist on **every** object member; codegen dispatches on the runtime class id, and a non-object runtime value faults like PHP
- a local declared `int`, `float`, `string` or `bool` binds every store like a [parameter](#parameter-type-coercion) of that type, its declaration and every later `$x = ...`, and keeps its declared type:
  - the conversions a parameter takes apply: `float $f = 7;` stores `7.0`, `string $s = 5;` stores `"5"`, `int $n = "42";` stores `42`, `bool $b = 1;` stores `true`; one a parameter refuses at compile time is refused here too (`int $t = 1.5;`, `int $t = "abc";`, `int $t = $someString;` without a cast, `float $f = null;`)
  - a `mixed` or union value is checked when it is stored: `"42"` converts to `42` and `1.5` to `1` after PHP's precision deprecation, while `"42abc"`, `"abc"`, `null` or an out-of-range float throws `TypeError: Typed local $t expects int` (the message `eval()` raises), leaving the local unchanged
  - under `declare(strict_types=1)` the store takes the exact type only, plus `int` for `float`
- integer arithmetic stored into a declared `int` local stays an `int`, and so does `$t++`/`$t--`: when `+`, `-` or `*` overflows, PHP's promoted float binds like an `int` parameter, so a float inside the int range is stored (`PHP_INT_MIN - 1` rounds to `-2^63`, which is `PHP_INT_MIN`) and any other throws `TypeError: Typed local $total expects int`; under `declare(strict_types=1)` every overflow throws
- `++`/`--` on a declared `string` local binds the result back to `string`: `"9"++` stores `"10"` (under `declare(strict_types=1)` it throws, since the step yields an `int`), `"a"++` stores `"b"`, and the local keeps string storage; a declared `bool` local is left unchanged with PHP 8's warning, like any `bool`
- nullable and union typed locals (`?int`, `int|string`) keep their existing rules

### Property type declarations

```php
<?php
class User {
    public int $id;
    public string $name = "Ada";
    public ?string $email = null;
    public static int $count = 0;
}
```

Rules:

- instance and static properties can use declared property types
- property defaults and assignments must be compatible with the declared type
- constructor assignments through untyped parameters are checked once call sites refine the parameter type
- nullable and union property storage is boxed using the same mixed runtime shape as typed locals; scalar literal defaults (`int|string $v = 1`, `float|int $v = 1.5`, `bool|int $v = true`) are boxed into that shape
- static property redeclarations across inheritance follow PHP-style rules: non-private inherited properties keep invariant declared types, cannot reduce visibility, and cannot override `final` properties
- private inherited static properties can be redeclared as independent subclass slots
- untyped inherited static properties cannot be redeclared with a type, and typed inherited static properties cannot be redeclared without one
- direct element writes to static array properties, such as `ClassName::$items[] = $value` or `ClassName::$items[0] = $value`, require the property to be an `array`
- `void` and `callable` are not valid property types

### Null behavior

```php
<?php
$x = null;
echo $x;              // prints nothing
echo is_null($x);     // prints 1
echo $x + 5;          // prints 5 (null → 0)
echo $x . "hello";    // prints "hello" (null → "")
$x = 42;              // reassignment from null works
```

### Type Casting

```php
$i = (int)3.7;       // 3
$f = (float)42;      // 42.0
$s = (string)42;     // "42"
$b = (bool)0;        // false
$a = (array)42;      // [42]
$l = (array)[1, 2];  // [1, 2] (the same array, unchanged)
$n = (array)null;    // []
$o = (array)$obj;    // property name => value hash, with PHP's visibility-mangled keys
$m = (array)$mixed;  // dispatches on the runtime tag: arrays pass through, scalars wrap, objects project
$p = (object)['k' => 1]; // stdClass with a `k` property
$q = (object)42;         // stdClass with a `scalar` property
```

`(object)` converts an array to a `stdClass` whose property names are the
array's keys rendered as strings (so `(object)['x', 'y']` has the properties
`0` and `1`, reachable as `->{'0'}`), `null` to an empty `stdClass`, and every
other non-object value to a `stdClass` carrying it in a single `scalar`
property. An object source is returned **unchanged** — `(object)$obj === $obj`
— rather than copied.

`(array)` returns an array **unchanged**, turns `null` into an empty array,
and wraps any scalar (`int`, `float`, `bool`, `string`) as a one-element list
`[0 => value]`. The static type follows the source: `(array)"x"` is a list of
strings, `(array)$list` keeps the list's own type, and a runtime-typed source
(`mixed`, a union such as `int|string` or `?array`) is typed as PHP `array`.

`(array)` on an object projects all of its properties into a string-keyed hash
using PHP's exact key mangling — `x` for a public property, `"\0*\0y"` for a
protected one, `"\0Class\0z"` for a private one — including the
`__PHP_Incomplete_Class` payload a restricted `unserialize()` produces. For the
scope-aware, unmangled view use `get_object_vars()`. `(array)` on a boxed
`mixed` value dispatches on the runtime tag at run time.

Cast names and aliases are case-insensitive, matching PHP. For example,
`(INT)`, `(Integer)`, and `(integer)` are equivalent.

`(int)` and `intval()` on a `float` follow PHP's `zend_dval_to_lval` rules on every supported
target: `NAN` and `±INF` become `0`, an in-range value truncates toward zero, and any other
out-of-range value is reduced modulo 2^64 before being read back as a signed 64-bit integer
(so `(int)1e300` is `0` and `(int)1.5e19` is `-3446744073709551616`). The same conversion is
used for float array keys, so `$a[NAN]` and `$a[INF]` both write index `0`.

Aliases: `(integer)`, `(double)`, `(real)`, `(boolean)`.

### Type functions


| Function        | Signature                    | Description                    |
| --------------- | ---------------------------- | ------------------------------ |
| `is_null()`     | `is_null($val): bool`        | Returns true if null           |
| `is_float()`    | `is_float($val): bool`       | Returns true if float          |
| `is_int()`      | `is_int($val): bool`         | Returns true if integer        |
| `is_string()`   | `is_string($val): bool`      | Returns true if string         |
| `is_numeric()`  | `is_numeric($val): bool`     | Returns true if int or float   |
| `is_bool()`     | `is_bool($val): bool`        | Returns true if bool           |
| `is_array()`    | `is_array($val): bool`       | Returns true if indexed or associative array |
| `is_object()`   | `is_object($val): bool`      | Returns true if value is an object |
| `is_scalar()`   | `is_scalar($val): bool`      | Returns true for int, float, string, or bool (not null, array, object, or resource) |
| `is_iterable()` | `is_iterable($val): bool`    | Returns true if array or Traversable-compatible iterable |
| `is_countable()` | `is_countable($val): bool`  | Returns true for an array or an object whose class implements `Countable`; a statically typed object that cannot decide it is checked against its runtime class |
| `is_callable()` | `is_callable($val): bool`    | Returns true for closures, first-class callables, strings case-insensitively naming known builtins or user functions (an optional leading `\` is ignored) or public static methods (`"Class::method"`), `[$obj, "method"]` arrays with public methods, `[ClassName::class, "method"]` static method arrays, and objects with public `__invoke()`. Inside a class, a callable array naming a private or protected method the class may call (`[$this, "helper"]`, `[self::class, "privateStatic"]`, an inherited protected method) is callable too, as PHP checks from the calling scope; outside the class it is not. A declared `callable` parameter is checked the same way, from the class of the function that declares it. |
| `is_resource()` | `is_resource($val): bool`    | Returns true if value is an open resource handle |
| `is_nan()`      | `is_nan($val): bool`         | Returns true if NAN            |
| `is_finite()`   | `is_finite($val): bool`      | Returns true if not INF/NAN    |
| `is_infinite()` | `is_infinite($val): bool`    | Returns true if INF or -INF    |
| `boolval()`     | `boolval($val): bool`        | Convert to bool                |
| `floatval()`    | `floatval($val): float`      | Convert to float               |
| `doubleval()`   | `doubleval($val): float`     | Alias of `floatval()`          |
| `intval()`      | `intval($value, $base = 10): int` | Converts to integer. `$base` applies only to a string `$value`; base `0` auto-detects `0x`/`0b`/a leading octal zero |
| `strval()`      | `strval($val): string`       | Convert to string              |
| `gettype()`     | `gettype($val): string`      | Returns type name              |
| `get_debug_type()` | `get_debug_type($val): string` | Returns the type name PHP uses in type errors: `int`, `float`, `string`, `bool`, `array`, `null`, the class name of an object, `resource (stream)` |
| `empty()`       | `empty($val): bool`          | Returns true if value is falsy |
| `unset()`       | `unset($var, ...$vars): void` | Unbinds one or more variables. On an eligible local a later read follows PHP's undefined-variable path — a runtime warning and `null` in permissive mode, a compile error under `--strict-locals` — see [Local retyping](#local-retyping) |
| `settype()`     | `settype($var, $type): bool` | Changes variable type in place |

PHP's predicate aliases are supported and behave identically to their canonical
forms: `is_integer()` and `is_long()` are aliases of `is_int()`, and
`is_double()` and `is_real()` are aliases of `is_float()`.

`is_countable()` is the guard to use before `count()` on a value that may not be
countable. It is decided at compile time when the declared type settles it, and
against the runtime class otherwise, so a `Countable` subclass behind a base-class
parameter still answers `true`:

```php
function size(mixed $value): int {
    return is_countable($value) ? count($value) : -1;
}
echo size([1, 2, 3]);                  // 3
echo size(new ArrayObject(["a", "b"])); // 2
echo size("text");                     // -1
```

### Type narrowing

Inside an `if` (or `if`/`elseif`*/`else` chain) guarded by a type predicate on a variable, that variable is narrowed to the tested type within the matching branch(es), so it can be used as that type without an explicit cast. `is_int()`, `is_float()`, `is_string()`, and `is_bool()` (and their aliases) narrow to the matching scalar, and `$x instanceof SomeClass` narrows to that class — including calling its methods. Each subsequent `elseif`, and the `else` branch, see the complement of all previous guards. The statements *after* the whole construct also see the complement when the chain is exhaustive by divergence — there is no `else` and *every* clause body always diverges (`return`, `throw`, `exit()`, `die()`, or a call to a `: never` function) — because reaching them means every guard was false. A leading `!` flips the then/else branches.

```php
function describe($x): string {        // $x may be int or a Point across call sites
    if (is_int($x)) {
        return "int " . ($x + 1);      // $x is int here
    }
    return "point " . $x->label();     // $x is the object here
}
```

The arms of a `match (true)` follow the same guard rules: an arm is checked under the condition that selects it (every earlier label is false and one of its own is true), so `match (true) { is_array($v) => $v, default => [] }` yields an array. A `while` loop without `break` ends only when its condition is false, so the variable keeps what that proves after the loop: `while (!is_array($v)) { $v = [$v]; }` leaves `$v` an array.

Compound `&&` and `||` guards combine facts according to short-circuit evaluation. An `&&` body sees both operands as true; after a throwing `||` guard, both operands must have been false. The right operand also sees the facts established by the left operand on the path that evaluates it:

```php
function fallback(?string $raw, ?int $default = null): int {
    if ($raw === null && $default !== null) { return $default; }
    return 0;
}
```

A later operand may call a function or a method by name without losing those facts, as long as it does not assign the guarded local or pass it by reference, and the local has no reference alias (`$alias = &$local`, a by-reference closure capture, or an array element such as `[&$local]`):

```php
function resolve(string $path): string {
    $resolved = realpath($path);                 // string|false
    if ($resolved === false || !is_dir($resolved)) {
        throw new RuntimeException("not a directory");
    }
    return $resolved;                            // string
}
```

Facts about a property (`$this->path`, `$box->value`) do not survive a call in a later operand, because the call may write the property.

Assignments such as `$options = $options ?? new Options()` and `$options ??= new Options()` establish a non-null local receiver when the default excludes null. This also holds inside a branch after the assignment completes. A nullable default keeps the nullable type when the current value may be null. After a retained non-null coalescing fact, another coalescing assignment keeps that fact and skips its default, even when the default is nullable. The skipped expression is still checked for diagnostics. An `unset` invalidates the fact, including inside a conditional branch.

A `null` default keeps a scalar result nullable: `$x = $n ?? null` over `?int $n` is `?int`, as `$n ?: null` is, and `$m[$k] ?? null` over an `array<float>` is `?float` because the read can miss. A guard such as `if ($x !== null)` narrows it back. Arrays, objects and pointers keep their own type beside a `null` default, so `$cfg['items'] ?? null` stays an array, and a default that never yields (`throw`, `exit`) leaves the value type alone.

A nullable local must also be bound on every path reaching its use before its read can exclude null. For example, `if ($choose) { $value = $parameter; $value ??= 5; }` establishes an integer inside that branch, but the following read or closure capture remains nullable because the branch may be skipped. Joins account for loop entry, switch alternatives and exception paths, including an exception before the first assignment. A completed assignment in `finally` can establish the binding for the continuation. These presence checks preserve the existing handling of raw scalar locals and do not enable strict undefined-variable diagnostics globally.

Existing locals assigned inside nullsafe arguments or dynamic member names keep the skipped and evaluated alternatives in following reads. The assignment runs only when the receiver is non-null.

An `instanceof` check against a second interface grants that interface inside the guarded branch. After the branch, the receiver keeps its original interface contract unless an assignment changes it. A receiver whose concrete subclass is already known keeps that subclass when probing a parent class or an implemented interface.

When a compound guard leaves several alternatives for an original `mixed` value, the read remains `mixed`. For example, `is_int($value) || is_string($value)` preserves existing weak conversions at parameters, returns and properties, including values copied into locals or captured by closures. The same applies to nullable alternatives and objects implementing `Stringable`. A single scalar guard still narrows: `is_float($value)` requires an explicit `(int)` cast at an integer parameter because a float conversion can lose precision. Declared union contracts and by-reference storage rules are unchanged. See [Parameter type coercion](#parameter-type-coercion).

A narrowed read keeps the variable's original storage representation. A nullable or union scalar cannot be passed to a concrete scalar parameter by reference when that parameter requires raw scalar storage. Declare the reference parameter nullable or `mixed` to match the variable's storage. Coalescing does not establish a persistent non-null fact for reference-aliased, global or static bindings. Inside a loop, a retained non-null fact must also hold on later iterations: a nullable write on a continuing path restores the nullable view at loop entry. Writes followed by `break` or `return` affect their exit path without changing a reachable guard complement in the loop body.

After a nullable integer receives a non-null fallback, ordinary reads and by-value closure captures use the integer value while reference calls keep the nullable storage. A complete `if ($value === null) { $value = 40; }` fallback also establishes an integer read. A partial assignment or a later reference call does not retain that proof. Integer reads require a stable, definitely bound local: reference aliases and incoming reference parameters keep their nullable representation so writes through another alias remain visible. A by-value capture without that proof preserves the actual value, including null. A declared `int` return checks that snapshot when the closure is invoked. An `unset` on a continuing loop path also removes the proof for reads on later iterations; a fallback inside the body can establish it again.

An incoming `?int &$value` reference keeps the caller's tagged integer/null storage. A guarded `++` or `--` works while its result fits in an integer; overflow raises an explicit runtime storage error. PHP would promote that result to float, which this reference representation cannot hold. Use `mixed &$value` when an update must support float promotion.

Narrowing is not tracked across a reassignment of the variable inside the branch. The assignment itself is checked against the variable's own type, the one it had before the guard, so the standard fallback idiom compiles even though the narrowed view and the assigned value have nothing in common:

```php
$files = glob($dir . "/*.meta");   // string[]|false
if ($files === false) {            // $files reads as false inside the branch
    $files = [];                   // still fine: string[]|false holds an empty array
}
echo count($files);
```

The same applies on the `else` side (`if ($files !== false) { … } else { $files = []; }`) and inside a `while` whose condition narrows. A value the variable's own type cannot hold either — `$files = new stdClass()` above — is still rejected, because re-binding a local to an unrelated type is only allowed in straight-line code; see [Local retyping](#local-retyping). Once the branch has assigned the variable once, later assignments in the same branch are checked against what that first one stored.

Storing a non-null member of a union-typed variable narrows its reads to that member until the next store or join, while the union stays its storage, so the usual normalisation forms compile:

```php
function zone(DateTimeZone|string $tz): DateTimeZone {
    if (is_string($tz)) { $tz = new DateTimeZone($tz); }   // or: $tz = new DateTimeZone('UTC');
    return $tz;                                             // DateTimeZone on both paths
}
```

A single guarded `if` without `else` joins the branch's exit with the guard's complement, so `if (!$now instanceof DateTimeImmutable) { $now = new DateTimeImmutable(); }` leaves `$now` a `DateTimeImmutable`. The branch may store through a nested `if`/`elseif`/`else`: when every arm that falls through stores a `string`, `if ($message === null) { if ($path === null) { $message = '…'; } else { $message = sprintf('…', $path); } }` leaves `$message` a `string`.

An `if`/`elseif` chain without a final `else` joins the same way. Each branch that falls out of the chain contributes what it left in the variable, and the implicit fall-through contributes the variable's type with every guard of the chain excluded, since reaching it means every guard was false:

```php
function wrap(int|string|array $value): array {
    if (is_int($value)) { $value = [$value]; }
    elseif (is_string($value)) { $value = [$value]; }
    return $value;               // neither int nor string is left: an array on every path
}
```

Inside a union, `iterable` counts as `array|Traversable` for these guards: `is_array` keeps the array half and leaves `Traversable`, and a failed `instanceof Traversable` leaves the array half. So `if ($files instanceof Traversable) { $files = iterator_to_array($files, false); } elseif (!is_array($files)) { $files = [$files]; }` leaves a `string|iterable $files` an array. A failed `instanceof` of a narrower class such as `ArrayIterator` leaves the whole `iterable`, because another `Traversable` object can still be there.

The same join carries a lazily initialized nullable local through the rest of its chain: after `if ($layout === null) { $layout = new Layout(); } elseif ($resize) { $layout->resize(); }`, `$layout` is a `Layout`, because the `elseif` and the fall-through both start from the null guard's complement.

The variable keeps its wider type when an exit can still hold a wider member: an arm that skips the store or stores a wider value, a fall-through that no guard narrowed (a guard on another variable, a condition that is not a type guard, a null guard on a later clause), or a condition that reassigns the variable. By-reference parameters, reference-aliased or by-reference-captured locals, globals and statics keep their declared union, because code outside the function's flow may write them. Passing the variable to a by-reference parameter also ends the narrowing.

Narrowing applies to function and method parameters. A parameter whose call sites pass incompatible types (e.g. `int` at one site and a class instance at another) is inferred as a union, and the guard narrows it inside each branch. This is **not** yet supported for closure parameters: a closure invoked with incompatible argument types is rejected at compile time rather than inferred as a union.

A `null` argument is the exception, and never fixes a closure parameter's type. It carries no storage the parameter could adopt — a parameter closed to `null` alone could satisfy no other call — so `$f(null)` leaves the parameter open exactly as omitting the argument does, and both spellings of the call accept anything afterwards:

```php
$f = function ($v = null) { var_dump($v); };
$f(null);      // NULL
$f(5);         // int(5)
```

### Local retyping

A local is monomorphic by default, but three shapes let it change type anyway. `unset($a)` ends the binding, and the next assignment re-binds `$a` at any type with no diagnostic. A plain straight-line reassignment (`$a = 0; $a = "ciao";`) re-binds `$a` to a fresh slot of the new type and warns. A branch-divergent assignment (`if (…) { $a = 0; } else { $a = "ciao"; }`) compiles the local as boxed `mixed` storage for the whole body and warns — a performance signal as much as a correctness one, since every read of it then goes through the box.

A `for` initializer is straight-line code too: it runs exactly once whenever the loop statement does, so `for ($i = 0; …) { … } $i = "done";` re-binds `$i` with the same warning as `$i = 0; for (; …) { … } $i = "done";`.

The same straight-line re-bind also happens silently, with no warning, when a numeric local is reassigned a different numeric type, so a counter name reused by a later loop gets a slot of its own in each loop:

```php
for ($i = 0; $i < $n; $i++) { … }       // $i stays a raw integer counter
for ($i = $n - 1; $i >= 0; $i--) { … }  // $n - 1 may overflow to float: this $i is boxed
```

Nothing PHP can observe changes (the old value is dropped either way, and each loop still promotes to float exactly where PHP does); only the second loop pays for the boxed storage its own initializer needs.

In permissive mode, reading a variable after `unset()` follows PHP's undefined-variable path: a runtime warning and a `null` value. `--strict-locals` turns that read into an `Undefined variable: $a` compile error. Probe the name with `isset()` (or `empty()` / `??`), which stay legal on an unbound name in both modes:

```php
$a = "x";
unset($a);
echo $a;                            // permissive: warning + null; strict locals: compile error
echo isset($a) ? "set" : "unset";   // fine in both modes: prints "unset"
```

A **type-hinted parameter** is retyped by the same three shapes. PHP's parameter type
constrains the *incoming argument*, not the local afterwards, so
`function format(float $v): string { $v = (string) $v; return $v; }` compiles with the ordinary
retype warning. The hint still governs the call boundary; only the local's later type is free.

None of this touches a **declared** type: a typed local (`int $x = 1;`) and a class property never change type in any mode; a store into one is converted to the declared type or refused (see [Typed local declarations](#typed-local-declarations)). `--strict-locals` turns the two warning shapes back into hard errors; see [Strict locals mode](../compiling/cli-reference.md#strict-locals-mode) for the flag and for which names are eligible.

### Parameter type coercion

PHP's default (coercive) mode converts a scalar argument to a declared scalar parameter type when the call runs. elephc applies the same conversions, but only where it can reproduce PHP's result exactly. Everything in this section describes a file **without** `declare(strict_types=1)`; see [Strict types](#strict-types) for what the directive changes.

**Always accepted.** These conversions are total (every value converts), produce no PHP diagnostic, and use the same code as the corresponding explicit cast, so they match PHP byte for byte for both literals and runtime values:

| Declared parameter | Accepts | Example |
|---|---|---|
| `string` | `int`, `float`, `bool` | `f(42)` → `"42"`, `f(4.5)` → `"4.5"`, `f(false)` → `""` |
| `bool` | `int`, `float`, `string` | `f("0")` → `false`, `f(-0.5)` → `true` |
| `float` | `int`, `bool` | `f(5)` → `5.0` |
| `int` | `bool` | `f(true)` → `1` |

**Accepted for compile-time constants.** A `float` or numeric-string *literal* binds to an `int` or `float` parameter when PHP's conversion is exact:

```php
function takesInt(int $i) { return $i; }
function takesFloat(float $f) { return $f; }

echo takesInt(5.0);      // 5
echo takesInt("42");     // 42
echo takesInt(" 42 ");   // 42   — PHP allows surrounding whitespace
echo takesFloat("1e3");  // 1000
```

**Rejected at compile time.** Every remaining `float`/`string` → `int` and `string` → `float` binding is a compile error naming the PHP behaviour, because PHP decides those cases at run time with a channel elephc does not have at a parameter boundary:

- A **lossy** conversion. PHP emits `Deprecated: Implicit conversion from float 5.5 to int loses precision` and passes `5`; elephc has no runtime deprecation channel (the same gap documented for `++`/`--` below), so it refuses rather than dropping the notice.
- A **non-numeric or partially numeric** string. PHP throws `TypeError` — note this differs from the `(int)` cast, where `(int)"42abc"` is `42`.
- A **runtime-valued** `float` or `string`. Which of the three PHP outcomes applies is only knowable at run time.

Add the explicit cast the call site means — `takesInt((int) $f)`, `takesFloat((float) $s)` — or `intval()`/`floatval()`.

**Not covered.** Coercive binding applies to by-value declared parameters of user-declared functions, methods, static methods and constructors:

- **Pass-by-reference parameters** (`function f(string &$s)`) stay strict. PHP converts the caller's variable in place and writes the converted value back; elephc would have to pass a converted temporary, silently dropping the callee's writes, so the call is rejected instead.
- **Builtin functions** keep their own per-builtin argument rules.
- **Classes injected by the compiler** (SPL, `Exception`, reflection) stay strict, because several of their members are lowered by dedicated emitters rather than the shared argument path.
- **Union parameters with a non-scalar member** (`array|string|null`) stay strict; coercing an `int` into the `string` member would accept a call PHP rejects. A union made only of scalar members (`?string $s`, `int|string $v`, `string|false`) binds coercively: the value already matching a member is never converted, otherwise PHP's preference order (int, float, string, bool) picks the member.

#### Runtime-typed arguments

A `mixed` value, or a ternary/`match` that merges types into one, reaches a declared non-nullable `int`, `float`, `string` or `bool` parameter of a user function, method, static method, constructor or closure with a runtime check, as in PHP. In coercive mode any scalar passes and is converted as above; `null`, arrays, resources and objects throw `TypeError` (a `Stringable` object still binds to `string`). Under `strict_types=1` only the exact scalar passes, plus an `int` for `float`:

```php
function t(string $s): string { return $s; }
function f(mixed $v): string { return t($v); }

echo f("ok");  // ok
echo f(null);  // TypeError: t(): Argument #1 ($s) must be of type string, null given, called in … on line 2
```

`?string`, unions containing `null`, `mixed`, and a parameter whose default is `null` keep accepting `null`. Statically typed arguments carry no check. Builtins keep their own argument rules. Spread arguments (`f(...$args)`, `f(...[$x])`, `f(...['s' => $x])`) are checked element by element. Calls dispatched at run time through a callable value (`call_user_func_array()`, an array callable in `call_user_func()`, a callable held in a variable, or a callback invoked by a builtin such as `array_map()` or `usort()`) are checked too; their message names the callee but, unlike PHP for a call made from user code, omits the `called in … on line …` suffix (PHP omits it as well for callbacks a builtin invokes). As in PHP, every argument is evaluated before the parameters are checked in order, and the message reports the line where the call starts. A method call checks the method PHP runs: for `$o->m()` and `static::m()` the one the receiver's class selects at run time (an override with a wider parameter accepts the value, and one that keeps the scalar names its own class and parameter; see the incompatibilities below for a wider override), and for `A::m()`, `self::m()`, `parent::m()` and `new A()` the named one. `new $class($v)` and `new static($v)` check the constructor of the class selected at run time, except for a subclass of a `Reflection*` class, whose constructor binds the value unchecked. A callable bound to a method an override declares differently (`[$o, 'm']`, `$o->m(...)`) is not checked. For `int` and `float` the check also converts as PHP does: a string must be numeric as a whole (surrounding whitespace is allowed), so `"12abc"`, `"0x1A"`, `"INF"` and `""` throw `TypeError`; a lossy float or float-string bound to `int` emits PHP's `Implicit conversion from float … to int loses precision` deprecation, reported at the parameter's declaration line as in PHP (at the call's line when the call goes through a callable value); a float or integer string outside the int range throws.

#### Runtime-typed return values

The same check runs when a `mixed` or merged-union value is returned from a function, method or closure declared `: string`, `: float` or `: bool`: `null`, arrays, resources and objects throw `f(): Return value must be of type T, U returned` (a `Stringable` object still converts to `string`), a numeric string converts to `float`, and a value returned as `bool` converts by truthiness. Under `strict_types=1` (of the file that declares the function) only the exact scalar passes, plus an `int` for `float`. A declared `int` return keeps its existing check, and `?T`, unions, `mixed`, `void`, `never`, class and generator return types are unchanged.

### Class-typed boundaries

A `mixed` value, or an `object|null` value, can reach a return, parameter or typed property declared as a class, an interface, `object`, or a nullable or union of those (`?Timer`, `A|B|null`). Array element reads, `WeakMap` lookups and other untyped containers produce such values. PHP checks the value's class at run time, and elephc emits the same check:

```php
final class TimerQueue {
    /** @var array<int, Timer> */
    private array $timers = [];
    public function extract(): ?Timer {
        return $this->timers[0] ?? null;   // mixed, checked against ?Timer
    }
}
```

A value of the wrong class or type throws `TypeError` with PHP's message for that boundary:

- return: `TimerQueue::extract(): Return value must be of type ?Timer, string returned`
- parameter: `take(): Argument #1 ($t) must be of type Timer, int given, called in … on line N`
- property: `Cannot assign int to property Holder::$timer of type Timer`

A `static` return is checked against the called class, as in PHP. Named arguments (`take(t: $m)`) are checked like positional ones. As in PHP, the parameter checks of a call run in declaration order after every argument was evaluated, by-reference parameters included, so the first invalid parameter is the one reported. After the boundary, the value has the declared type.

**Differences from PHP.** A `Closure` is rejected at a bare `object` return or parameter, and at an `object` or `?object` property, because elephc stores closures apart from class instances. A `?object` return or parameter keeps it.

**Not covered yet.** A `callable` boundary still rejects a `mixed` value at compile time. A call through a dynamic method name (`$obj->$name($m)`) does not check its arguments. A union that mixes classes with scalar types (`Timer|int`) keeps the static rules.

### Array-typed parameters

A `mixed` value can also reach a by-value parameter declared `array`, `?array`, or a union of `array` with classes (`array|Foo`, `array|Foo|null`) of a user function, method, static method or constructor. Decoded JSON, array element reads and untyped constructor parameters produce such values. The call checks at run time that the value is an array (or another declared member):

```php
function total(array $xs): int { return count($xs); }
function relay(mixed $v): int { return total($v); }

echo relay([1, 2, 3]);   // 3
relay("three");          // TypeError
```

Anything else throws PHP's `total(): Argument #1 ($xs) must be of type array, string given, called in … on line N`. Named and unpacked arguments are checked the same way, in declaration order after every argument was evaluated, and the callee receives its own copy-on-write view of the array.

A method of a class the compiler provides (`Exception`, SPL, reflection) accepts a `mixed` argument at a nullable or union class parameter such as `?Throwable $previous`, and at an `array` parameter such as the one of `new ArrayIterator($mixed)`. An untyped constructor parameter, which is `mixed` whether or not it has a default, can therefore be forwarded with `parent::__construct(...)` to a typed parent, user-declared or built in. As in PHP, the `TypeError` of such an internal method has no `called in …` suffix.

**Differences from PHP.** `ArrayIterator` and `ArrayObject` refuse an object with that `TypeError`, where PHP wraps the object's properties (deprecated since PHP 8.5).

**Not covered yet.** A `mixed` value is still rejected at compile time at an `array` return, at a variadic `array ...$xs` parameter, at an `array` parameter of a closure invoked through a `callable` value, at the parameters of an interface method, and at a non-nullable class parameter of a compiler-provided class (`$storage->attach($mixed)`). It is also rejected at the `array` parameter of a method that a subclass overrides when PHP selects the method at run time (`$object->m($mixed)`, `static::m($mixed)`): the check would read the declared signature, while the override may accept more. `parent::m()`, `self::m()` and `ClassName::m()` name the method that runs and are checked. Narrow the value first (`is_array($v)`, `instanceof`) or assign it to a typed local.

### Strict types

A file whose leading `declare` sequence enables `strict_types=1` gets PHP's strict parameter binding: a declared scalar parameter accepts only an argument of exactly that type, plus the single widening of `int` into a declared `float`. Every conversion in the tables above becomes a compile error naming the `TypeError` PHP would throw at run time.

The directive may follow earlier top-level `declare` statements, including a bare
single-statement body such as `declare(ticks=1) echo 0;`. An ordinary statement
between declarations, or a strict directive nested inside a body, is rejected.
The main script uses its final strict flag even for an earlier declare body;
functions, methods and closures defined before the directive retain their original
binding mode. A later `declare(strict_types=0)` does not clear an earlier `1`.


| Argument type → | `int` | `float` | `string` | `bool` |
|---|---|---|---|---|
| **declared `int`** | accepted | rejected | rejected | rejected |
| **declared `float`** | accepted (widened) | accepted | rejected | rejected |
| **declared `string`** | rejected | rejected | accepted | rejected |
| **declared `bool`** | rejected | rejected | rejected | accepted |

```php
<?php

declare(strict_types=1);

function takesInt(int $i) { return $i; }
function takesFloat(float $f) { return $f; }

echo takesFloat(42);       // 42   — the one implicit conversion strict mode keeps
echo takesInt((int) "7");  // 7    — an explicit cast is always accepted
echo takesInt(true);       // compile error: must be of type int, bool given
echo takesInt("42");       // compile error: must be of type int, string given
```

The directive is scoped to the physical file it appears in, exactly as in PHP. It does not propagate into included files, and the file containing the **call site** decides — not the file declaring the callee:

```php
// lib.php  (no declare)
function coerceHere(int $i) { return $i; }
function fromLooseFile() { return coerceHere(true); }   // still coerces to 1

// main.php
declare(strict_types=1);
require __DIR__ . '/lib.php';
echo fromLooseFile();       // 1 — the call above lives in a coercive file
echo coerceHere(true);      // compile error — this call lives in a strict file
```

**What the directive covers.** Declared by-value parameters of user functions, methods, static methods, constructors, closures, arrow functions, first-class callables, declared variadic element types, positional spread arguments (`f(...$args)`: a statically typed element is checked at compile time, a runtime-typed one when the call runs), and `call_user_func`/`call_user_func_array` — which forward the caller's frame in PHP and therefore stay strict.

**What it does not cover.**

- **Callbacks invoked by other internal functions** (`array_map`, `usort`, `array_walk`, `preg_replace_callback`, `forward_static_call`, `forward_static_call_array`, …) keep coercive binding, matching PHP: the engine calls them from its own frame, which never carries the directive. `array_map('g', [true])` still passes `1` to `g(int $i)` in a strict file, and so does `forward_static_call('g', true)`; the arguments themselves are still evaluated in the file's own mode.
- **Builtin function arguments** keep their own per-builtin rules; the directive does not tighten them. PHP throws `TypeError` for `strlen(42)` under `strict_types=1` while elephc still applies each builtin's own argument checking.
- **Typed property assignments and typed constants** are unaffected; PHP also applies `strict_types` to those. Declared scalar return types follow it for runtime-typed values (see [Runtime-typed return values](#runtime-typed-return-values)).
- **Variadic parameters of an inline closure literal** (`function (int ...$xs) {}`) are not checked against the declared parameter type, in strict or coercive mode.
- **Values whose type is only known at run time** (`mixed` and merged-union values) are checked when the call runs, not at compile time. Bound to a declared non-nullable `int`, `float`, `string` or `bool` parameter, the value must hold the exact scalar (or an `int` for `float`), otherwise the call throws PHP's `f(): Argument #N ($name) must be of type T, U given, called in … on line …`; see [Runtime-typed arguments](#runtime-typed-arguments). An **object union** in the exact shape `Class|false` or `Class|null` passed to a `Class` parameter of a user-declared method or constructor is accepted with a runtime `instanceof` guard that throws `TypeError` for the other alternative. A `mixed` or `object|null` value at a class-typed parameter is checked the same way; see [Class-typed boundaries](#class-typed-boundaries). A `mixed` value at an `array` parameter is checked at run time too; see [Array-typed parameters](#array-typed-parameters).

### Callable strings

A declared `callable` is a constraint, as in PHP: the parameter (or a `callable` return) keeps the value the caller passed, whether it is a function name, a `"Class::method"` string, a callable array, an invokable object or a Closure. `gettype()`, `var_dump()`, `is_string()` and `ctype_*()` see that value, and invoking it resolves the target when the call runs:

```php
function apply(callable $f, string $s) { return $f($s); }

echo apply("strtoupper", "abc");            // ABC
echo apply("Formatter::wrap", "abc");       // "Class::method"
echo apply([new Formatter(), "pad"], "abc"); // callable array
$name = $argc > 1 ? "my_helper" : "Formatter::wrap";
echo apply($name, "abc");                   // runtime-selected name
```

Names are matched case-insensitively and a leading `\` is allowed, matching PHP. A literal name that names nothing is a compile error when it is the argument itself (positional or named); inside a spread it binds to a parameter only at run time, so it raises PHP's `TypeError` there. A builtin named only inside a spread that needs a library or a prelude helper (`md5`, `iconv_strlen`, GMP) is not linked by that spread, because the same string may be ordinary text for another parameter; it then stops with the error described below, so name it directly or pass `md5(...)`. The same holds for an XML or GMP builtin handed to a `callable` parameter through a closure variable (`$apply("gmp_abs")`): its prelude is injected only for a target named in the source (a function, a method, `new`, or `apply(...)`), so pass `gmp_abs(...)` there. A literal assigned at the argument binds as the value the assignment yields: `apply($name = "strlen")`, `apply($box->cb = "strlen")` and an element of an array or object local, of an `array` parameter or of a property declared `array` (`apply($list[0] = "strlen")`) bind the name, while a string-offset write binds the one byte it stored. The prelude decision runs before types, so it does not look through an element write: an XML or GMP builtin written that way also needs `gmp_abs(...)`. A value that is not callable at run time raises PHP's `TypeError` (`apply(): Argument #1 ($f) must be of type callable, array given`) when it reaches the parameter, without PHP's trailing `called in FILE on line N`.

Invoking a declared `callable` resolves a runtime-selected name among the program's functions, static methods (`"Class::method"`) and the builtin names written as literals at `callable` arguments, so a binary does not carry a wrapper for every builtin. A builtin named only at run time, never as such a literal, passes `is_callable()` and the parameter check, but invoking it throws a catchable `Error` (`Cannot call strtolower() through a declared callable: a builtin named only at run time is not linked; ...`) where PHP would call it; pass it as a literal or as a first-class callable (`strtolower(...)`). This restriction applies to calling a value typed exactly `callable` and to converting one with `Closure::fromCallable()`: `Closure::fromCallable($f)` throws the same catchable `Error` for such a builtin, where PHP returns a `Closure`, and the same literal or first-class callable workaround applies. Other routes go through elephc's generic dynamic call, which links a wrapper for every builtin that can run from a runtime name: an element read from a `callable ...$fs` variadic, a value typed as a union such as `?callable` or `callable|false`, and a declared `callable` handed to a builtin that takes a callback (`array_map()`, `array_filter()`, `call_user_func()`, `usort()`, `preg_replace_callback()`). There a runtime-selected `strtolower` is called as in PHP; a builtin that elephc lowers only at compile time (such as `ucfirst`) still has to be written as a literal or as `ucfirst(...)`, because the generic dynamic call cannot resolve it from a runtime name (a variadic element reports it as a catchable `TypeError`, `Argument must be a valid callback`). A function or method entered from `eval()` is the exception: the eval frame resolves any builtin, so the call goes through as in PHP.

The same check covers `callable &$c` (the referenced value), each element of `callable ...$fs` (`Argument #2 must be of type callable, string given`; `?callable ...$fs` admits null) and the value returned by a `callable` return type, by value or by reference (`bad(): Return value must be of type callable, string returned`). A union of `callable` with `null`, `false`, arrays or objects behaves like `callable`; a union with a scalar such as `int|callable` keeps elephc's stricter rules for callable strings (a literal string that is not an int is refused at compile time), because PHP would convert a non-callable argument to that scalar. A runtime value reaching such a union is checked against every member and kept as it is: a numeric string accepted by `int` stays a string, where PHP converts it to an int.

Because elephc maps the `Closure` type hint onto its callable descriptor type, a `Closure` parameter still accepts a callable string or array where PHP requires an actual `Closure`.

### Known incompatibilities with PHP

- An element write on a local (`$a[k] = v`) fetches its receiver after the key and the value, as PHP does, whenever those operands can visibly write it: an assignment to the receiver or to an element of it, a by-reference argument or capture, `eval()`/`extract()`/`parse_str()`, or an explicit call when the receiver is a reference, a global or a static. A write made only by an implicit hook (a `__get`, `offsetGet` or `__toString` method, or a destructor) that reaches the receiver through `global`, `$GLOBALS` or a reference is not detected, and the element is written into the array the variable held before that operand ran.

- `stream_get_meta_data()` reports the canonical `uri` `"php://memory"` / `"php://temp"` for those streams; PHP echoes the URL as written (`"php://temp/maxmemory:64"`, `"PHP://MEMORY"`). Ordinary file streams report an empty `uri`, and `tmpfile()` reports mode `"r+"` where PHP reports `"r+b"`.

- `fopen()` of a runtime-built `php://filter/...` URL works in the reading modes only: opened for writing or with `+` it fails to open, while a literal URL opened that way still attaches its first filter at compile time. See [Run-time stream wrappers](./streams.md#run-time-stream-wrappers) for the remaining differences. An unknown `php://` name's second warning is the generic one rather than PHP's `fopen(php://name): Failed to open stream: operation failed`.

- An override or interface implementation may append trailing optional parameters only to an instance method. PHP also accepts them on a static method, and accepts an appended variadic; elephc rejects those overrides at compile time. Making an inherited required parameter optional is supported, except in a static or magic method (such as `__invoke()`) when that parameter is untyped or changes storage type (`int $a` to `?int $a = null`), or when the program uses `eval()`, a backtrace, or `func_get_args()` in that method. A widened method called on a `mixed` or untyped receiver whose candidate classes disagree on the parameter count fails at run time with a member-call-on-`null` error; type the receiver with the parent class or interface instead.

- Appending through `__get()` for a missing or inaccessible ordinary property raises a catchable `Error` in compiled code and opaque `eval()`. This form needs a write fetch that preserves PHP's receiver destruction order. Use a declared array property or an existing dynamic entry instead. SimpleXML native properties use their supported native write-fetch protocol.

- A dimension write to an explicitly unset, accessible typed array property in a class with `__get` or `__set` treats the slot as never initialized and creates an array. PHP can invoke `__get` for the unset slot. Never-initialized declared properties initialize without calling magic methods, matching PHP.

- `+=`, `.=` and `++`/`--` refuse to create an array inside a null typed property whose declaration excludes arrays, raising a `TypeError` before mutation. PHP 8.5 can instead leave an array in a field declared as `?ArrayObject`, `?string` or another incompatible type. Elephc preserves the declared type so later typed reads remain safe. The same guard applies to supported dimension-write syntax in opaque `eval()`. Initialize the object first or declare an array-bearing type, such as `ArrayObject|array|null`.

- A supported plain-local reference alias formed unconditionally publishes later stores to every member. Eligible straight-line generations keep their existing representation unless their exact stores span more than one representation class, a numeric Int/Float span, or a void-on-concrete store — those box whole-frame and read PHP-exact when every member is markable; a conditional ordinary write uses boxed `Mixed` storage when every member of that rebinding generation is frame-owned and all writes were modeled. Rebinding detaches only the target, and each generation is decided independently so a departed frame-owned cell keeps a readable layout without making an external cell eligible. Rebinding onto a non-variable source (an array element, a property or a call result) disqualifies the target and keeps the legacy lowering: the previous source local is untouched, no publication group forms, and the detach branches on those paths are defensive no-ops (review R10 deepseek F-1; pinned by `test_reference_alias_non_variable_rebind_keeps_previous_source_untouched`). Changing the payload type of an existing concrete alias cell remains tracked in #2731/#2734: some stores are refused, and runtime-`mixed` or post-control-flow stores can still be misread. Alias storage owned by a parameter, capture, declared/global/static local or another external owner keeps its legacy diagnostic instead of being retyped. Forming the alias itself inside a conditional (including an include-once guard) also keeps the legacy path until path-sensitive ref-cell merges are implemented; see #2953. An unconditional alias followed by a write inside an include-once guard is supported. Static object publication to the source after a straight-line by-ref call is tracked separately in #2954. A member mentioned by an `unset()` anywhere in the body, or written through a compound shape such as `??=`, disqualifies its whole group from publication and keeps the legacy stale-view behavior even for earlier exactly-typed stores; this pre-existing family is tracked in #3022. Passing a member by value to a method, static-method, constructor or closure call likewise marks its storage external and keeps the generation on the legacy path (a plain function argument does not, unless the callee declares a by-reference parameter — that call still disqualifies the argument root, review R10b deepseek F-1), so a later store through the alias can stay invisible to the source name; this main-identical stale view is tracked in #3049. A store published onto a null-initialized generation can also make a later type-changing store fail the ordinary merge (an array store published to every member, then a string store through one member): the candidate refuses the program where PHP runs it and a build without this feature compiles it with a stale view — this candidate-only acceptance change is tracked in #3050. A plain statement-form store whose value the pre-scan cannot spell exactly (a variable read, a `new` expression, a property read) also keeps the generation on the legacy lowering whenever the generation established a concrete representation — publishing onto that cell printed garbage where a build without this feature runs the program correctly — while a generation whose only concrete evidence is a null-initialized member keeps publishing, because its cell is re-boxed to `Mixed` at the alias site and already carries every store's own representation. Publication is disabled under `--strict-locals`: publication-only programs keep the legacy stale-view behavior there, identical to a build without this feature, but a conditional formation or rebind still force-boxes (the LegacyConditional decision precedes the strict-locals clause), which moves those programs in the PHP-exact direction instead of leaving them byte-identical to a build without this feature (review R10b GLM F-4 / deepseek secondary; pinned by the two --strict-locals fixtures). On every legacy path — `--strict-locals` (publication-only programs), storage owned by a parameter, capture, declared/global/static local or another external owner, conditional formation (#2953), a component holding a typed by-ref rejects-null argument, a static local, or a null-initialized member that rebinds away at a straight-line site, or an inexact/unmodeled store on a generation that established a concrete representation — alias reads keep the pre-alias view instead of the published one, which can differ from PHP. Exact representation-class changes (int/float/string mixes, numeric spans, void-on-concrete) are NOT legacy paths: they box whole-frame and read PHP-exact. A member joining a group after a publication store is declared with the shared cell's physical payload, ref-bound loads of group members read the tagged box when the logical view was published wider than the payload, and participants in a conditional-depth rebind are boxed whole-frame (from function entry for parameters, from their first store for locals) so every path agrees on the representation. These cases can differ from PHP, which shares one dynamically typed cell on every path.
- A guarded `++` or `--` on an incoming `?int &$value` reference raises a runtime storage error on integer overflow, where PHP promotes the value to float. Use `mixed &$value` when the reference must support float promotion.
- A `$GLOBALS` read projects only the globals defined at that point. A literal `$GLOBALS["name"]` write updates the shared program storage from any scope, `unset($GLOBALS["name"])` removes the binding, and `global $name` creates it. A direct read of a never-defined name emits PHP's `Undefined global variable` warning. A fully dynamic key (`$GLOBALS[$name]`) is rejected at compile time. Nested element writes, appends, compound assignments and `unset()` through a literal key (`$GLOBALS["a"][0] = ...`) update the global array in place.
- `$argv[0]` returns the compiled binary path, not the `.php` file path.
- `highlight_string()`, `highlight_file()` and `show_source()` compare colours by their text, where PHP compares the directive strings in memory: two token classes set by `ini_set()` to the same text built at run time share one `<span>` instead of one each. See [Source highlighting](system-and-io.md#source-highlighting).
- `getopt()` always parses the arguments the program was started with. Compiled with an `--ini variables_order=...` override that leaves out `S`, PHP instead parses the global `$argv` as it stands at the call, answering `false` when it is not an array. Its `$rest_index` must be a plain variable, where PHP also accepts an array element or a property. See [`getopt()`](system-and-io.md#getopt).
- Dynamic property names accept statically typed strings, integers, and `mixed` values. A statically typed `Stringable` object is still rejected rather than converted through `__toString()` as PHP does.
- A runtime-name property lookup that misses declared object slots can return `null` without PHP's `Undefined property` warning. This separate diagnostic gap also applies when a later write correctly throws an `Error` for that null result.
- Integer `+`, `-`, and `*` overflow promotes to `float` for both constant-folded and runtime arithmetic, matching PHP on 64-bit builds. `intval()`/`(int)` of an integer-valued string near the 64-bit boundary (e.g. `intval("9223372036854775807")`) is still lossy at the string-conversion boundary.
- The `**` operator is int-preserving like PHP (`2 ** 3` is `int(8)`), but the `pow()` **function** still always returns a `float` (`pow(2, 3)` is `float(8)` where PHP gives `int(8)`). A numeric *string* operand to `**` is always computed on the floating-point path, so an integer-form string stays a `float` (`"2" ** 3` is `float(8)`, PHP gives `int(8)`); the printed value still matches. The other arithmetic operators (`+`, `-`, `*`, `/`, `%`) coerce numeric-string operands with PHP's int-or-float rules — see the numeric-string arithmetic note below.
- Arithmetic (`+ - * / % **`) accepts numeric and leading-numeric string operands and coerces them at runtime with PHP's numeric-string grammar: an integer-form string coerces to `int` (`"123" + 3` is `int(126)`), a float-form string (containing a `.` or exponent) to `float` (`"1.5" + 3` is `float(4.5)`), an integer-form string outside the 64-bit range to `float` (`"99999999999999999999" + 1` is `float(1.0E+20)`), and a leading-numeric string uses its numeric prefix (`"  +12foo" + 3` is `int(15)`). Three gaps remain. A **fully non-numeric** string with no numeric prefix (`"hi"`) is a `TypeError` in PHP; elephc reports it as a compile error when the operand is a constant string literal (`"hi" + 1`), but a non-numeric string whose value is only known at **runtime** is coerced to `0` rather than raising PHP's runtime `TypeError` — so a program that *catches* that `TypeError` does not compile. Likewise the `Warning: A non-numeric value encountered` PHP emits for a leading-numeric operand is reported at compile time for constant literals only, not for runtime string values, and `%` on a float-form string does not emit PHP's `Deprecated: Implicit conversion from float-string ... loses precision` (`"1.9" % 2` is `int(1)` in both). Relational comparisons between two runtime string operands follow PHP numeric-string and byte-wise ordering rules; string-versus-number comparisons remain unsupported.
- The numeric-string coercion is scoped to the binary arithmetic operators. Unary negation still rejects a `string` operand at compile time (`-"5"` is a compile error where PHP gives `int(-5)`), and so do the bitwise operators with one string and one number (`"6" << 1`, `"6" & 3`, `>>`), which PHP 8 coerces under the same "Saner string to number conversions" rules. Two strings under `&`, `|` and `^`, and one under `~`, apply byte by byte.
- Converting an array to a string (via `.` concatenation, `echo`, or string interpolation) yields the literal `"Array"`, matching PHP's value, but elephc does not emit PHP's `E_WARNING` "Array to string conversion".
- Scalar loose comparison (`==`, `!=`) follows PHP-style bool truthiness, null-vs-empty-string, numeric-string, non-numeric string byte-comparison, and numeric `int`-vs-`float` rules for constant-folded literals and non-folded runtime scalar operands. One known gap: when an **untyped (`mixed`) operand holds a `float`** at runtime — e.g. `switch ($x)` over an untyped `$x = 1.5`, or `$x == 1` — the value is truncated to `int` before comparing, so `1.5` wrongly compares equal to `1`. Statically-typed `float` operands compare correctly; only untyped float-bearing values are affected.
- `??=` is checked against typed assignment storage for variables, object properties, static properties, and non-append array elements. For concrete local variable types, the fallback must keep the same type or be a literal `null`.
- Plain array numeric casts (`(int)$array`, `(float)$array`) follow elephc's existing array cast semantics (return the element count rather than PHP's `0`/`1`). Direct `iterable` numeric casts use PHP's empty/non-empty `0`/`1` semantics.
- `__destruct` runs when an object's refcount reaches zero (scope exit, reassignment, `unset`, program end), matching PHP's timing, but **object resurrection is not supported**: re-storing `$this` so the object would outlive the destructor does not keep it alive — the object is still freed once `__destruct` returns.
- Under the compatibility `--null-repr=sentinel` opt-out, the integer `9223372036854775806` (`PHP_INT_MAX - 1`) collides with elephc's internal null marker in unboxed scalar slots and is misread as `null` by `echo`, `var_dump()`, `is_null()`, `??`, and related null checks. The default tagged null representation does not have this collision: the full 64-bit integer range round-trips.
- Inside a namespace that declares its own constant named after a predefined one (`const NAN = …;`, `const PHP_EOL = …;`), an unqualified `NAN` / `PHP_EOL` still reads the global constant, where PHP reads the namespaced one first. Read the namespaced constant through `constant(__NAMESPACE__ . '\NAN')`, or give it a name no predefined constant uses (#1349).
- A `mixed` or union bound passed to `random_int()`, `mt_rand()` or `rand()` is coerced like `(int)`: an int passes through, a float truncates, a numeric string parses. A non-numeric string becomes `0`, where PHP throws a `TypeError` for the `int` parameter.
- A `SplDoublyLinkedList`, `SplStack` or `SplQueue` offset of `null` reads as index `0`, as in PHP, but without PHP's `Passing null to parameter #1 ($index) of type int is deprecated`. `SplFixedArray` offsets follow PHP for an int, bool, float (with PHP's `Implicit conversion from float … to int loses precision` deprecation) or canonical integer string (`"1"`), and any other offset raises `Cannot access offset of type <type> on SplFixedArray` — including a resource offset, where PHP instead warns `Resource ID#N used as offset, casting to integer (N)` and indexes by the handle.
- `forward_static_call()` and `forward_static_call_array()` forward the caller's class only to a static method callback known at compile time; a callback known only at run time, or an object callback whose static method a subclass of the object's declared class redeclares, runs with the callback's own class, as `call_user_func()` would; an object of a class declared in `eval()` is taken for its nearest compiled ancestor (#2820). Outside a class, compiled code throws the `Error` without validating the callback first, where PHP reports an invalid callback's `TypeError` before it. A named argument other than `callback:` is a compile error where PHP throws `ArgumentCountError` at run time, and the string keys of an array spread only at run time reach the callback instead (#2806). See [forward_static_call()](./classes.md#forward_static_call).
- Invoking an object (`$this(...)`, `($this)(...)`, `$obj(...)`) is checked against the static class: the class must declare or inherit `__invoke`. An abstract parent calling `$this()` when only a subclass defines `__invoke` is refused at compile time, where PHP resolves the method at run time.

- A call to an instance method the static class does not declare is accepted on a concrete non-final class (and when a descendant provides it or intercepts it with `__call()`), because PHP resolves the method on the runtime class and raises `Error` only when the call executes. A typo on such a class therefore compiles; a `final` class keeps the compile-time `Undefined method` diagnostic, which also rejects unsupported test assertions early.

- A method call whose receiver selects an override with a wider parameter (`?string`, a scalar union such as `string|int`, `mixed`) does not check the value against that override's type: `$a->m(null)` reaching `B::m(string|int $s)` binds `null` (and an array or object) where PHP throws `TypeError`, and the override receives the value converted for the parameter of the method the call names. The member-by-member union check below applies to a direct call to the union-typed method.
- A runtime- or union-typed (`mixed`) value bound to a scalar-union parameter is checked member by member: a container, or a `null` no member accepts, throws PHP's `TypeError`. A scalar that only another member would accept is passed without conversion, so `function g(int|string $v)` called with a `mixed` holding `true` keeps the boolean where PHP passes `int(1)`, and one holding `1.5` keeps the float where PHP passes `int(1)` with its `Deprecated:` notice. A statically typed scalar argument follows the coercive table above, including its compile-time rejections.
- `usort()` callbacks that do not define a consistent order always terminate and keep every element, but the resulting order can differ from PHP's. `sort()` and `rsort()` over raw float and boxed scalar arrays follow PHP's comparison schedule, including `NAN` placement.
- A `uksort()` comparator that calls `Fiber::suspend()` runs every comparison the sort needs once its fiber resumes. In one interleaving PHP 8.5 behaves differently: when two fibers each run a `uksort()` over a hash with integer and string keys, their comparators suspend, main resumes them in turn, and fiber A's comparator throws on its second call, PHP finishes A's sort after one comparison and reports `A sorted 4,7,q,r`. elephc runs A's second comparison, so the exception reaches A's `catch`, while fiber B still completes its sort.
- Variable variables (`$$name`, `${$expr}`) are not supported yet. Native AOT
  locals use fixed compile-time stack slots; supporting a runtime-computed name
  will require routing the access through Magician's materialized named scope
  and synchronizing the affected native locals. Use an array keyed by the
  dynamic name in portable elephc code for now.
- `array_push()` rejects nested receivers rooted in function, method or closure parameters, and boxed local copies of untyped parameters. Those incoming containers use boxed storage whose nested reference lowering is not yet supported; the compiler reports `array_push() nested parameter storage is not supported`.
- `array_push()` rejects dynamic property receivers, including literal names such as `$object->{"items"}` and indexed children of those properties, because their reads do not provide writable receiver binding. Use `$object->items` instead. Nullsafe member access cannot be passed by reference, so a receiver such as `$object?->items` reports `Argument #1 ($array) could not be passed by reference` during checking.
- An associative or declared-`array` receiver selected beneath a temporary parent, such as `array_push(makeRows()[0], 2)`, requires the parent array to be stored in a local variable first. A statically indexed receiver from a temporary parent remains supported, for example when `makeRows()` returns `array<array<int>>`.
- Native `array_push()` receiver places also accept numeric arithmetic, warning-free casts, POD buffer reads with integer indexes, fresh buffer allocation and integer-buffer factories limited to local computation. Numeric operands must have known numeric types and no external aliases; object/string coercions, globals and unknown `mixed` values do not satisfy this proof. Integer/boolean casts additionally require proven integer operands, including bounded loop arithmetic, because float casts can invoke warning handlers. A factory must take positional integer values without references, use only its parameters and definitely assigned locals, and create, read or write its own integer buffers. Integer intermediates must fit their range. Bounded `for` loops are allowed when their bodies do not rebind existing locals. Globals, static state, object inputs, callbacks, further function calls, deprecation handlers and reference returns remain outside this proof, so those arguments need live declared-`array` receiver storage instead.
- `array_push()` requires its receiver to be passed directly before any unpacked arguments, for example `array_push($a, ...$values)` or `array_push(array: $a)`. Supplying the receiver through unpacking, including `array_push(...["array" => $a])`, is rejected because the unpacked entry has separate storage from `$a`. A named receiver after an unpack is also rejected, even when that unpack is empty. Native receiver places that use copy/write-back, including inferred untyped properties and nested native reference aliases, accept literal/local value trees, the numeric and buffer computations described above, and literal/local indexes. Other computed indexes or values can replace the selected storage during argument evaluation; use a declared `array` property for that live-reference behavior.
- A `null` variable passed to a **non-nullable by-reference parameter** is rejected at compile time (`must be of type int, null given`). That is php-src's own rule for a *userland* `function f(int &$x)`, which throws a `TypeError`, and it applies here to elephc-PHP builtins written with a by-reference parameter too. The one place it bites in practice is `curl_multi_exec($mh, $still_running)`: php.net's examples often seed `$still_running = null`, which php-src accepts only because `curl_multi_exec()` is an *internal* function, where the coercion happens on the way in. Seed it with an `int` — `$still_running = 1;` — which is valid in both. The same applies to any other elephc builtin declared `int &$out`, and to your own by-reference parameters.
- `array_push()` onto a **statically typed associative receiver** requires each pushed value to fit its existing entry type. For example, a `string` cannot be pushed into an `array<string, int>`, although PHP accepts it. A receiver whose entries already use `mixed` accepts heterogeneous values. Generator, `Traversable`, declared-`array`, and other runtime-typed spreads require that mixed entry storage because their element layout is not statically available. Values backed by untyped parameters or globals also require mixed entries. A concrete indexed receiver joined to another local by `=&`, or previously captured by reference, requires plain pushed values with the same element representation in its enclosing body. Mutation of the captured variable itself inside a by-reference closure can widen its boxed storage; a read-only capture keeps its native layout. Nested native indexed receivers rooted in a reference also require matching element representations, including inside a closure. Runtime spreads are rejected for the broader set of reference-aliased indexed receivers even when their inferred elements match. Runtime spreads into inferred native property slots, static locals, or indexed children of globals are rejected until their copy/write-back coordinator is available. Associative static-local receivers are also rejected. Property receivers passed through an untyped parameter require a declared receiver class so their field layout is stable. Use `$arr[] = $v` to widen a non-aliased inferred receiver; broader explicit reference-group widening remains separate work (issue #1508).
- A `static` local holding an associative array refuses a write whose value type differs from its entries at compile time: `static $s = ["a" => "x"]; $s[] = 5;` fails with an unsupported `init_static_local` backend error, where PHP widens the array. An ordinary function local widens like PHP (#1508).
- After `$b = &$a`, a write through `$b` of a value whose type differs from the hash's entries (`$a = ["x" => "s"]; $b = &$a; $b[] = 5;`) widens the shared hash: `var_dump($a)` and reads through `$b` see the new values, but a typed read of the new element through `$a` does not — `echo $a[0]` prints an empty string where PHP prints `5`. Read it through `$b`, or give the hash its widest entry type up front (#1508).
- A **concrete local that is already a reference alias** cannot be passed to a by-reference variadic parameter: `$q = &$p; replace($p);` with `function replace(&...$items)` is rejected at compile time (`requires a variable with mixed/union/nullable storage when passed by reference`). PHP shares one zval, so the callee's `$items[0] = …` writes through to both `$p` and `$q`; elephc would have to widen the shared cell to boxed `mixed`, and that is only safe when the cell is boxed as the alias is created rather than at the call, because every earlier read of the local is typed from the cell's final representation. A local that already holds boxed `mixed` storage works — a `mixed` or union value, for example `$p = $argc > 5 ? 1 : "x"; $q = &$p; replace($p);`. See issue #1285.
- A **variable shared through a boxed reference** (`$a = [&$x]`, `use (&$x)`) or whose type can change (`$x++`) cannot be passed to a by-reference parameter with a scalar, `?int` or written `array<...>` type in the same scope; it is rejected at compile time, in either source order. PHP shares one zval; elephc's callee would read the box as a raw value. See [Pass by reference](./functions.md#pass-by-reference).
- A property passed to a by-reference parameter is bound as a live reference cell for the
  duration of the call. `mixed`/union parameters share an untyped property's boxed cell; a
  typed parameter shares a typed cell only when its representation matches the property's
  declared type, so the callee's writes are visible through every other view of the object
  while the call runs and survive a throw. A property whose type cannot satisfy a declared
  typed parameter is accepted and raises PHP's call-site
  `f(): Argument #N ($x) must be of type T, U given` `TypeError` at runtime, before the
  callee body runs; the property keeps its previous value. A union-typed property is checked
  by its CURRENT value, so an `int|string` property holding an int reaches an `int &$x`
  callee and increments it, while a string value triggers the same `TypeError`. An
  **untyped** property is the exception: its current value follows PHP's weak parameter
  binding, so a numeric string is converted to `int`, a scalar is converted to `string`,
  `bool` or `float`, and the callee's mutation is written back; strict mode and declared
  `mixed` properties keep the non-coercive check. A parameter whose cell
  representation differs from the property's (for example a `mixed` parameter receiving a
  typed property, or a union property receiving a concrete parameter) still uses the
  copy-in/copy-out temporary, so the declared property type is checked after the call and a
  callee throw can drop a compatible write. Typed reference cells that enforce the property's
  declared type on every write remain tracked in #1824. Array elements rooted in typed or
  untyped properties keep their existing live-cell and widening rules.
- Reference aliases to array elements (`$b =& $a[0]`) are limited to **indexed arrays with integer indices**; associative arrays (`$b =& $a['key']`) are rejected at compile time. Referencing an out-of-range index binds the alias to a null cell instead of creating the element (PHP autovivifies it as `null`), and the alias points into the array's storage, so it is only valid while the array is alive and not reallocated by growth.
- Reference *elements* inside array literals (`$r = [&$a, &$b];`, `['k' => &$a]`, `array(&$a)`) share a managed reference cell with the source variable, so `$r[0] = 9` writes through to `$a`; see [Arrays](./arrays.md#reference-elements-in-array-literals). Only variables can be referenced. A typed by-reference variable cannot back an entry because a caller may pass a borrowed raw frame word, so the compiler reports `A typed by-reference variable cannot back an array reference element`; use an untyped (`mixed`) reference for that element. A bare reference after a spread is rejected until its runtime key can be promoted.

- Reference assignment to a plain local array element (`$array[$key] = &$value`) replaces that entry's storage with the source variable's reference cell; an entry that already held a reference is detached without writing through it. A declared object property (`$object->value = &$value`) is supported and replaces an existing reference binding; the source must be a plain local. A static property (`Class::$property = &$value`) is supported only while that property has no prior reference alias; a later rebinding is refused instead of writing through the old cell. `$GLOBALS` elements, property array elements, nested array elements, temporary array bases, and appends (`$GLOBALS["k"] = &$value;`, `$array[0][0] = &$value;`, `$arr[] = &$v;`) are rejected at compile time; use the source direction (`$value =& $object->property`) or bind the source to a local variable first.
- A property reference through a receiver whose class is only known at run time (`function g($o) { $x = &$o->n; }`, a `mixed` value, or a closure's rebound `$this`) shares the property's own storage. Untyped properties accept it, whatever class declares them. A property whose declared type is stored differently from the reference raises a catchable `Error` and keeps its value; this happens when the classes that declare the property disagree about its type. The same `Error` is raised when an untyped parameter is called directly with objects of several unrelated classes, because the first call's class types the parameter; declare it `mixed` to accept them all.
- `parse_str()` replaces an ordinary local with the parsed array, including an initialized scalar, string, object, `null`, or unset variable. A concrete scalar cell shared with a closure capture (`use (&$out)`) or a `=&` alias is rejected at compile time because those aliases keep the original typed read; initialize the shared variable as an array or `mixed` instead.
- Sorting a hash that mixes an object without a comparison adapter and a scalar orders the object last and omits PHP's `Object of class … could not be converted to int` notice.
- An uncaught exception raised inside the filter prelude lists its `__elephc_filter_*` helper frames (with synthetic line numbers) before the user frame; the exception class and message match PHP.
- The same holds for the [FTP](ftp.md) prelude: the stack trace of an exception raised by an `ftp_*` function lists `__elephc_ftp_*` helper frames before the frame of the function the program called; the exception class, message, file and line match PHP.
- The same holds for the [readline](readline.md) prelude: an exception raised by a `readline*` function, or rethrown from a completion or line handler, lists `__elephc_readline_*` helper frames.
- `goto` follows PHP, with a few shapes refused at compile time: a jump into a `catch` block from outside that block, a jump from one `case` of a `switch` to a label in another `case` of the same `switch`, a jump from one braced `namespace` block to another, and a jump that skips or repeats a `namespace`, `use` or top-level `const` declaration. Inside `eval()` an invalid jump (an undefined or duplicate label, a jump into a loop, a `switch` or a `finally` block, or out of a `finally` block) is refused with the generic `Parse error: eval() fragment is invalid` where PHP names the rule. See [Control Structures](./control-structures.md#goto).
- `++` / `--` on a `string` follows PHP exactly, including the perl-style alphanumeric carry (`"az"++` is `"ba"`, `"Zz"++` is `"AAa"`) and the numeric-string retype (`"9"++` is `int(10)`, `"3.5"++` is `float(4.5)`). Because the operator can change the value's type, a `string` local that is a `++`/`--` target is given boxed `mixed` frame storage for its whole lifetime, so its runtime type follows the value rather than the declaration; a local declared `string` instead binds the result back to `string`. The one divergence: PHP raises `E_DEPRECATED` for `++` on a non-alphanumeric string and for `--` on a non-numeric string, and elephc has no runtime deprecation channel, so it produces the same value without the notice. `++` / `--` on an array, ordinary object, buffer, or pointer local is still rejected at compile time.
- String offset writes (`$s[$i] = $v`) follow PHP for string variables, with these gaps (see [Strings](./strings.md#writing-to-a-string-offset)): a write through a property (`$o->s[0] = "x"`, `C::$s[0] = "x"`) is rejected at compile time; the offset must be an integer, a float, or a numeric string literal (PHP also accepts `bool`, `null`, and runtime strings, warning or throwing at run time); compound assignment, `++`/`--`, `$s[] = $v`, which always throw `Error` in PHP, are compile errors instead; and when a warning handler replaces the variable in the middle of the write, PHP abandons the write and the expression is `null`: elephc abandons it too for a string held in `mixed` or `global` storage, but the expression still evaluates to the byte, and a plain `string` local (reachable from a handler only as a `static` or a by-reference parameter) keeps the written string instead of the handler's value. Boxed and nested string writes share runtime offset conversion, including warnings for leading-numeric strings and scalar casts; nested writes retain their existing catchable errors.
- `print_r($value, true)` grows its capture buffer as needed and returns the complete rendered string, including output larger than 64 KiB.
- `json_encode()` of an instance of a declared class (not `stdClass`) encodes its declared public properties only: dynamic properties added to an `#[\AllowDynamicProperties]` class, or created by a PHP 8.5 undeclared write (including a runtime-named write), are not included. `var_dump()`, `print_r()` and `var_export()` do list them, after the declared properties and in insertion order, exactly like PHP.
- `func_num_args()`, `func_get_args()` and `func_get_arg()` are compiled away rather than dispatched as builtin calls, so `function_exists()` reports `false` for the three names where PHP reports `true`. Their supported scopes are also narrower than PHP's: they are rejected in a function with an optional (defaulted) parameter, in a function that already declares its own variadic, and in a method that overrides a parent method or implements an interface method. Everywhere else — functions, methods, static methods, closures, arrow functions, generators — they match PHP, including reporting the current values of the declared parameters. See [Functions](./functions.md#argument-introspection).
- Surplus *positional* arguments (PHP allows any user function to be called with more arguments than it declares, discarding the extras) are only accepted by functions that use one of the three argument-introspection constructs above. Every other user function keeps elephc's compile-time arity check, so `function f($a) {} f(1, 2);` is a compile error where PHP runs it.
- `serialize()`/`unserialize()` cover scalars, arrays, and objects (including the `__serialize`/`__unserialize`/`__sleep`/`__wakeup` magic methods and `r:`/`R:` object back-references) byte-for-byte compatibly with PHP. Objects are registered before property hydration, so self-references resolve correctly; unknown class names materialize as `__PHP_Incomplete_Class` and preserve their original wire name. An undeclared property name in an `O:` payload is kept in the dynamic-property storage of `stdClass` and of every class that reserves it (`#[\AllowDynamicProperties]` classes and the classes a reachable write addresses by name), so the object matches one the program builds; a class without that storage still drops the name, where PHP creates it with a deprecation notice. Remaining gaps include the unsupported deprecated `Serializable` interface (`C:` wire form) and writes to properties of an unserialized object held in a `Mixed` not persisting (a separate `Mixed` property-write limitation). Malformed input emits an offset/length warning before `unserialize()` returns `false`. A hydrated value that does not match a typed property's declaration is rejected with PHP's catchable `TypeError` (`Cannot assign string to property C::$n of type ?int`), spelling the value as PHP does (including the literal `true`/`false` for a bool) and naming the declared type (`?int`, `?float`, `array`, a class name, …). An untyped property takes any payload value, as in PHP: a program that can unserialize stores the untyped instance properties of its own classes as `mixed` (boxed, a few instructions more per access than the inferred `int`/`string`/`array` slot) so the value cannot be misread through a slot type the program's own writes suggested. One gap remains: an object of the wrong class still hydrates an object-typed property, because the slot check verifies only that the value is an object, not that its class is the declared class or a subclass; the class/interface members of an `iterable` or union type are likewise not checked, and two properties of one serialized object that share a reference are hydrated as independent per-slot clones, so a shared raw `int` is widened per property where PHP keeps the shared value. Dynamic properties created by an undeclared write are not included in the serialized property list, matching the `json_encode()` decision above; use `__serialize()` when the wire form must carry them.
- An uninitialized typed property (declared without a default and never assigned) is omitted by `print_r()`, `var_export()`, `get_object_vars()` and `(array)`, like PHP, but `json_encode()` and `serialize()` still emit it (as `0`, `""` or `null` for its type) where PHP leaves it out, and `var_dump()` names a nullable or union type `uninitialized(mixed)` where PHP prints the declared type (`uninitialized(?string)`).
- Under `--strict-locals`, reading a variable after a straight-line `unset()` is a compile error (`Undefined variable: $a`), where PHP warns and evaluates the read as `null`; permissive mode keeps the runtime warning/`null` behavior. See [Local retyping](#local-retyping) above for the full unset/retype/mixed-storage mechanism and the `isset()`/`empty()`/`??` probes that stay legal on the unbound name.
- `defined('Class::CONST')` follows PHP visibility for public, protected, and private members, including lexical `self::`/`parent::`, runtime-called-class `static::`, and constants imported into classes through traits; invalid relative scopes raise a catchable `Error`. The trait name itself is not a valid constant receiver. Eval-mode class-constant names remain unresolved, and dynamic and first-class-callable `defined()` names are still rejected at compile time.
- `is_a()` and `is_subclass_of()` take a class NAME as well as an object, including an interface
  name, and follow PHP's two different `$allow_string` defaults (`is_subclass_of` accepts a name
  unless told otherwise, `is_a` only when told to). The flag itself may be computed at runtime and
  need not be a `bool`: coercive mode admits any scalar there, and an `int`, `string` or `float`
  is converted with PHP's own truthiness, so `"0"` is false while `"0.0"` and `" "` are true.
  Either name may be known only at runtime (`is_a($name, $name, true)`): the subject (a class
  name, an object's runtime class, or a `mixed` value holding either) selects the ancestor list
  of one compiled class or interface, and the target is compared with it. A `mixed` subject
  is dispatched the same way against a literal target, so a `mixed` value holding a class name
  matches by name there too. `Closure` is a class name like any other there
  (`is_a('Closure', 'Closure', true)` is `true`). A closure's only
  ancestor is `Closure`, whether the target is a literal or a runtime name and whether the
  closure was compiled or created inside `eval()` (a function name or method array passed as
  a `callable` is no closure, so it matches no class), and a target holding a NUL byte,
  literal or runtime, names no class. A class
  that only an autoloader could load and that the program never names is not compiled, so a
  runtime name cannot reach it. `class_parents()`, `class_implements()` and `class_exists()` still reject a
  non-literal name at compile time. One gap of its own: an enum declared in the compiled
  program does not carry its implicit `UnitEnum`/`BackedEnum` interfaces, so
  `is_subclass_of("Suit", "UnitEnum")` is `false` where PHP says `true`. This limitation also
  affects compiled `is_a()` and `is_subclass_of()` calls with a class-name string for an enum
  declared only inside `eval()`: those calls consult the AOT class table, which does not contain
  the eval declaration. A case of an enum declared inside `eval()` is an object subject
  instead; compiled `is_a($case, "UnitEnum")` and `is_subclass_of($case, "UnitEnum")` use
  the dynamic object bridge and report its implicit interfaces, including `BackedEnum`
  for a backed case. A compiled enum case returned through `eval()` retains incomplete
  AOT metadata: those object probes still return `false` for its implicit
  `UnitEnum`/`BackedEnum` interfaces, while explicitly declared interfaces remain visible.
  For a compiled enum with an `implements` clause,
  `class_implements()` lists only the directly declared interfaces; it omits their transitive
  parents and the implicit `UnitEnum`/`BackedEnum` interfaces. An enum declared inside `eval()`
  reports transitive parents and its implicit enum interfaces to relation probes executed inside
  `eval()`, like PHP. Compiled `class_implements()` also reports those interfaces for an
  eval-declared enum; it does not share the compiled relation probes' limitation.
- `strtotime()` answers `false` for some strings PHP parses. After an `@<timestamp>` it accepts
  only the one timezone token PHP ignores (`"@123 UTC"`, `"@123abc"`); a relative offset, time,
  zone identifier, UTC offset, or strtotime keyword after the epoch (`"@123 +1 day"`,
  `"@123 12:30"`, `"@123 Europe/Rome"`, `"@123 noon"`) is not evaluated. An ISO date needs a
  four-digit year and two-digit time fields (`"99-01-01"` and `"2020-01-05 9:30"` are `false`),
  and a military zone letter after a time (`"2024-06-15 12:30x"`, which PHP reads as UTC-11) is
  not recognized. Inside `eval()`, `strtotime()` supports only `now` and zero-padded ISO dates,
  and answers `-1` rather than `false` for anything else. See [System & I/O](./system-and-io.md)
  for the forms that are supported.
- `empty($box['k'])` on a **nullable static property** holding an `ArrayAccess` object
  (`public static ?Box $box`) calls `offsetGet()` without asking `offsetExists()` first, where
  PHP asks `offsetExists()` and skips `offsetGet()` for a missing offset. That property reads as
  a plain `mixed` value, so its class is not known when `empty()` is lowered. Variables, `$this`,
  instance properties (nullable or not), non-nullable static properties and call results all go
  through `offsetExists()` first.
- `PDOException::getCode()` returns PDO's SQLSTATE string (`"HY000"`) only when the receiver is
  statically a `PDOException`: a `catch (PDOException $e)` block, or a parameter or property
  declared `PDOException`. Through a `Throwable`, `Exception`, or `RuntimeException` receiver
  (`catch (Exception $e)`, a `getPrevious()` result, a `Throwable` parameter) elephc types
  `getCode()` as `int` and reads the driver's integer code (`errorInfo[1]`), where PHP returns the
  SQLSTATE string; an `instanceof PDOException` check on such a variable does not change that,
  and `$e->errorInfo` does not compile on it (the property is declared on `PDOException` only).
  Catch `PDOException`, or after the `instanceof` check pass the exception to a parameter
  declared `PDOException`: through that receiver both `getCode()` and `$e->errorInfo[0]` give the
  SQLSTATE. See [PDO](./pdo.md#pdoexception-shape).
- A parameter with a type that rejects null and a literal `null` default (`string $s = null`)
  is implicitly nullable, as in PHP, and the compiler reports PHP 8.4's `Implicitly marking
  parameter $s as nullable is deprecated` notice at compile time. Three forms differ from PHP:
  a **by-reference** parameter (`int &$r = null`) keeps its declared type, so calling it without
  the argument does not give `NULL` ([#2421](https://github.com/illegalstudio/elephc/issues/2421));
  an **intersection** type (`A&B $x = null`) is not widened and its null default is refused, where
  PHP accepts it as `(A&B)|null`; and code compiled from `eval()` is widened, but its deprecation
  is not reported. `#[Export]` functions are not widened either: `--emit phpext` asks for an
  explicit `?T` there.

- CSV builtins (`str_getcsv()`, `fgetcsv()`, `fputcsv()`) differ from PHP 8.5 in compiled
  code in these ways. A blank record parses to `[""]`, where PHP returns `[null]`: rows are
  typed `array<string>`. `fputcsv()` accepts only arrays of strings; an array of ints, floats or
  mixed values is refused at compile time. `fputcsv()` on a read-only stream returns the byte
  count instead of `false`, like `fwrite()`. A spread of a run-time array
  (`str_getcsv(...$args)`) never raises the `$escape` deprecation, because the omitted
  arguments are only known at run time; literal spreads and named calls do. `fgetcsv()`'s
  `$length` is refused at compile time only for an array or a non-numeric string literal; any
  other non-integer value is converted at run time. The
  `SplFileObject` CSV methods (`fgetcsv()`, `fputcsv()`, `setCsvControl()`) never raise PHP's
  `$escape` deprecation, and a `READ_CSV` iteration parses each line on its own, so a quoted
  field spanning lines is not joined. A `READ_CSV` iteration also stops before PHP's trailing
  `[null]` row for the empty line after the last newline, and `fgetcsv()` called after
  `current()` in `READ_CSV` mode returns the current line again instead of the next one.
  `SplTempFileObject::fgetcsv()` and `fputcsv()` throw a `TypeError`. Parsing is byte-wise (the C locale): multibyte separators and locale-dependent
  `mblen()` behaviour are not modelled. Opaque `eval()` returns `[null]`, accepts any array in
  `fputcsv()`, reports its CSV `ValueError`s with `getLine()` `0`, and prints the `$escape`
  deprecation without the caller's file and line.

- `html_entity_decode()` decodes only `&amp;`, `&lt;`, `&gt;`, `&quot;` and `&#039;` in compiled
  code; other named entities (`&eacute;`) and numeric references (`&#39;`, `&#60;`, `&#x3C;`)
  stay encoded. The exception is a literal string whose entities are all numeric references,
  decoded at compile time when `$flags` is omitted or the constant `ENT_NOQUOTES`, `ENT_COMPAT`,
  `ENT_QUOTES` or `ENT_QUOTES | ENT_SUBSTITUTE`, and `$encoding` is omitted, `"UTF-8"` or
  `"UTF8"`; the quote flags still apply, so `ENT_NOQUOTES` keeps `&#34;` and `&#39;` encoded and
  `ENT_COMPAT` keeps `&#39;`. `$encoding` must be `null` or a literal `"UTF-8"`, `"UTF8"` or `"CP65001"`. The
  `ENT_HTML5`, `ENT_XML1` and `ENT_XHTML` doctype flags are a compile error in a constant
  `$flags` and throw an `Error` at run time in a variable one.

- `stream_filter_append()` and `stream_filter_prepend()` return `false` on a user-wrapper or
  `phar://` stream and attach nothing, where PHP applies the filter. These streams have no
  per-descriptor filter entry yet; returning `false` replaces an earlier success that dropped
  the filter.

### Filesystem functions not implemented

These standard PHP filesystem functions are intentionally absent from elephc because they have no meaningful semantics in a compiled native binary:

- `move_uploaded_file()`, `is_uploaded_file()` — both rely on the PHP-FPM/SAPI request lifecycle (the `$_FILES` superglobal and a per-request "uploaded files" registry). A standalone compiled binary has no such request scope.
- `fgetss()` — deprecated in PHP 7.3 and removed in PHP 8.0. New code should use `strip_tags()` on the result of `fgets()`.

### Compiler diagnostics

elephc reports errors with the file, line and column they come from. Example:

```text
error[main.php:3:5]: Undefined variable: $name
error[src/Helpers.php:8:1]: Function 'foo' declared return type string but returns int
```

The compiler also emits non-fatal warnings (unused variables, unreachable code).

### Runtime diagnostics

Runtime warnings flow through a suppressible diagnostics channel. The `@` operator hides those warnings for its operand only, while fatal runtime errors and compile-time diagnostics remain visible. Current suppressible warnings include `fopen()` / `file_get_contents()` open failures and duplicate `define()` calls.

The PHP 8.5 profile also warns `unexpected NAN value was coerced to string` when a NaN float becomes a string, including casts, `echo`, concatenation, interpolation, string parameters, and `implode()` elements. PHP 8.2 through 8.4 profiles perform the same conversions silently. `var_dump()`, `var_export()`, and `print_r()` display NaN without this coercion warning.

Discarding a string cast's result still emits the warning and runs any registered error handler. Exceptions thrown by that handler remain catchable.

## Literal property types

Standalone `false` properties and `false` parameters accept the exact boolean
`false`; values such as integer zero, null, and empty strings are rejected before
boolean coercion. Known instance, static, and parent calls retain this check.
Object refusals name the runtime class in their `TypeError`.
Initialize literal `false` properties in a constructor: declaration defaults
such as `public false $ready = false` are currently unsupported.

Ordinary standalone `null` properties accept only null and retain typed-property
initialization checks. The `null` declaration is distinct from a forbidden
`void` property.

Literal `true` property types are currently unsupported. Ordinary and promoted
properties, including nullable and union forms containing `true`, produce an
explicit compile diagnostic instead of silently widening to `bool`.
