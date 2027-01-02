---
title: "Reflection"
description: "The Reflection API over compiled code: classes, members, functions, closures, types, attributes, constants, references, generators and fibers."
sidebar:
  order: 11
---

The `Reflection*` classes work in compiled programs as they do in PHP. A reflector can be built
from any string or object, whether or not the compiler can see its value:

```php
<?php
class Mailer {
    public function __construct(private string $from = "noreply@example.com") {}
    public function send(string $to, int $retries = 3): bool { return true; }
}

$name = $argv[1] ?? 'Mailer';
$class = new ReflectionClass($name);

foreach ($class->getMethods() as $method) {
    echo $method->class, '::', $method->name, "\n";
    foreach ($method->getParameters() as $parameter) {
        echo '  ', $parameter, "\n";
    }
}
```

A name that does not exist raises PHP's catchable `ReflectionException`.

## How it works

A program that uses Reflection carries a description of its classes, functions, constants and
builtin declarations. Each reflector reads its record when it is created, so a program that does not
use Reflection pays nothing for it. Bodies are not interpreted: `invoke()`, `newInstance()`,
`getValue()` and `setValue()` reach the compiled methods and the live storage of the object.

Arguments given to `invoke()`, `newInstance()` and their array forms are checked against the declared
parameter types: they are converted as in a non-strict call, or refused with PHP's `TypeError`.

Defaults, constant values and attribute arguments are evaluated when the reflector is asked for
them, in the scope of the declaration. An expression that cannot be evaluated raises its error at
that point, and only for the value that was read.

Undefined variables, properties and classes, and `$this` outside an object, are reported when the
statement runs in a program that uses Reflection, as PHP does; other programs get a compile error.

Internal functions and classes report the signatures of php-src 8.5, taken from
`shared/reflection/engine.data` (regenerate it with `shared/reflection/generate.php`).

## Classes

| Class | Reflects |
|---|---|
| `ReflectionClass`, `ReflectionObject`, `ReflectionEnum` | Classes, interfaces, traits, enums and objects |
| `ReflectionClassConstant`, `ReflectionEnumUnitCase`, `ReflectionEnumBackedCase` | Class constants and enum cases |
| `ReflectionProperty` | Declared, promoted, hooked, static and dynamic properties |
| `ReflectionFunction`, `ReflectionMethod`, `ReflectionParameter` | Functions, closures, methods and their parameters |
| `ReflectionNamedType`, `ReflectionUnionType`, `ReflectionIntersectionType` | Type declarations |
| `ReflectionAttribute` | Attributes |
| `ReflectionConstant` | Global constants (PHP 8.4) |
| `ReflectionReference` | Reference identity inside arrays |
| `ReflectionGenerator`, `ReflectionFiber` | A generator, started or not, or a started fiber |
| `ReflectionExtension`, `ReflectionZendExtension` | Extensions |

The classes, methods, constants and deprecations are those of the PHP version selected with
`--php-version`: `ReflectionProperty::getHooks()` exists from 8.4 on, for example. The parameter
and return types of the reflectors themselves are always those of PHP 8.5.

## Attributes

`getAttributes(?string $name = null, int $flags = 0)` filters as PHP does: by exact class name, or
with subclasses and implemented interfaces when `$flags` is `ReflectionAttribute::IS_INSTANCEOF`.

```php
<?php
interface Rule {}

#[Attribute(Attribute::TARGET_PROPERTY)]
class Length implements Rule {
    public function __construct(public int $max) {}
}

class User {
    #[Length(max: 40)]
    public string $name = '';
}

$property = new ReflectionProperty(User::class, 'name');
foreach ($property->getAttributes(Rule::class, ReflectionAttribute::IS_INSTANCEOF) as $attribute) {
    echo $attribute->getName(), ' ', $attribute->newInstance()->max, "\n"; // Length 40
}
```

`getArguments()` evaluates the arguments without creating the attribute. `newInstance()` checks that
the class exists, is an attribute, accepts the target and is not repeated without
`Attribute::IS_REPEATABLE`, then runs its constructor.

## Lazy objects

`ReflectionClass` creates PHP 8.4's lazy objects. Their properties are filled by a callback the first
time the program reads, writes, tests or walks one.

```php
<?php
class Report {
    public function __construct(public string $title, public array $rows = []) {}
}

$class = new ReflectionClass(Report::class);

// A ghost is initialized in place.
$ghost = $class->newLazyGhost(function (Report $report) {
    echo "loading\n";
    $report->__construct('Sales', [3, 4]);
});
var_dump($class->isUninitializedLazyObject($ghost)); // bool(true)
echo $ghost->title, "\n";                            // loading, then Sales

// A proxy forwards to the instance its factory returns.
$proxy = $class->newLazyProxy(fn (Report $report) => new Report('Stock'));
echo $proxy->title, "\n";                            // Stock
```

| Method | Effect |
|---|---|
| `newLazyGhost($initializer, $options)`, `newLazyProxy($factory, $options)` | Create a lazy object without running its constructor |
| `resetAsLazyGhost($object, $initializer, $options)`, `resetAsLazyProxy($object, $factory, $options)` | Make an existing object lazy; its destructor runs first unless `SKIP_DESTRUCTOR` is given |
| `initializeLazyObject($object)` | Initialize now; returns the object, or the instance behind a proxy |
| `markLazyObjectAsInitialized($object)` | End the laziness with the default values, without the callback |
| `isUninitializedLazyObject($object)`, `getLazyInitializer($object)` | Inspect the object without initializing it |
| `ReflectionProperty::skipLazyInitialization($object)`, `setRawValueWithoutLazyInitialization($object, $value)` | Make one property accessible without initialization |
| `ReflectionProperty::isLazy($object)` | Whether an access to this property would initialize the object |

When the callback throws, the object goes back to its lazy state and the exception reaches the code
that touched the property. `serialize()` initializes the object unless
`ReflectionClass::SKIP_INITIALIZATION_ON_SERIALIZE` was given. `var_dump()`, `(array)` casts and
method calls that touch no property leave it lazy. An object that was never initialized runs no
destructor. Programs that use none of these methods carry none of this support code.

## Subclassing

User classes may extend the reflectors. They are ordinary classes: their constructor decides what it
passes to `parent::__construct()`, and may do so at any point. A method called on a reflector whose
parent constructor never ran raises
`Error: Internal error: Failed to retrieve the reflection object`.

## Limitations

- **Lazy objects** still differ from PHP in these places: `foreach` over a plain object, lazy or
  not, does not compile; a reference to a typed property of an object whose class is not known at
  compile time raises an `Error` unless the property is `mixed`; `==` and `<=>` do not initialize a
  lazy object; and `var_export()` prints the stored value of a hooked property instead of calling
  its getter. Programs that call `eval()` cannot create lazy objects: `newLazyGhost()`,
  `newLazyProxy()`, `resetAsLazyGhost()` and `resetAsLazyProxy()` raise an `Error` there, and
  `isUninitializedLazyObject()` returns `false`.
- **Programs that call `eval()`** use an earlier implementation, because the interpreter reads
  reflection objects through their own slots. Its constructors need names known at compile time, and
  its dumps leave out the `@@ file start - end` line.
- `new ReflectionClass($name)` with a run-time name finds an internal class only when the program
  names it or calls something that returns an object of it. Otherwise write its name in the source, as
  a string or as `Name::class`, or call `get_declared_classes()`. Internal functions are always found
  by a run-time name.
- `ReflectionFunction::invoke()`, `invokeArgs()` and `getClosure()` run about 270 internal functions,
  among them most string, math, type and date functions, when the source writes the name as a string:
  `new ReflectionFunction('md5')`, or a list of names the program walks. In a list, a function that
  needs an extra library is only found when it is also written in a `new ReflectionFunction('...')`.
  The others, such as `array_map()`, `sprintf()` or `file_get_contents()`, can be described but not
  run this way: `invoke()` throws a `TypeError`.
- `getFileName()` and the dumps report the path of the source file at compile time. The file does not
  need to exist where the program runs.
- An internal class lists only the members elephc implements, with php-src's signatures and order.
- `get_declared_classes()` lists every class of the program from the start, anonymous ones included.
