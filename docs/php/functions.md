---
title: "Functions"
description: "Function declarations, closures, arrow functions, variadic parameters, and more."
sidebar:
  order: 4
---

## Declaration and calls

```php
<?php
function add($a, $b) {
    return $a + $b;
}
echo add(3, 4); // 7
```

Function lookup is case-insensitive like PHP. The declaration keeps its original
name, but calls such as `ADD(3, 4)`, `Add(3, 4)`, and `add(3, 4)` resolve to the
same function. Built-in function names follow the same rule.

## Parameter and return type hints

```php
<?php
function repeat(string $label, int $count): string {
    return $label . $count;
}
```

- Supported types: `int`, `float`, `bool`, `string`, `array`, `mixed`, `iterable`, `callable`, `ptr`, `buffer<T>`, class/interface/enum names, unions, and nullable forms
- `void` is valid only as a return type
- `never` is valid only as a return type and must not return normally
- Typed parameters can use default values
- Function, method, constructor, closure, and arrow-function parameter hints are checked
- Function, method, closure, and arrow-function return type hints are checked
- Arguments are bound to declared scalar parameters using PHP's default (coercive) rules where elephc can reproduce them exactly — `takesString(42)` passes `"42"`, `takesInt(5.0)` passes `5`. Conversions PHP decides at run time with a `Deprecated:` notice or a `TypeError` are compile errors instead. A file that opens with `declare(strict_types=1)` switches to PHP's strict binding, where only an exact type match and the `int`→`float` widening are accepted; see [Types → Parameter type coercion](./types.md#parameter-type-coercion) and [Types → Strict types](./types.md#strict-types) for the full tables
- A `callable` parameter keeps the value it receives (a function or `"Class::method"` name, a callable array, an invokable object or a Closure) and checks on entry that it is callable; see [Types → Callable strings](./types.md#callable-strings)
- Variadic parameters may carry a type hint (`function f(int ...$xs)`), including on methods, closures, and arrow functions; every argument collected into the variadic is checked against the declared element type, just like a regular typed parameter. An untyped variadic accepts heterogeneous arguments.
- A declared non-`void` return type whose body reaches its end raises PHP's catchable `TypeError` at that point (`f(): Return value must be of type T, none returned`); a `never` body uses `f(): never-returning function must not implicitly return`. `throw`, `exit()`/`die()`, and infinite loops never reach that implicit end. An inferred (undeclared) return that falls through returns `null`, as in PHP.
- A function, method or closure without a declared return type returns every value unchanged, even when its `return` statements disagree: with `if ($n > 1) { return 3; } return "none";` the caller gets `int(3)` or `string(4) "none"`. Declaring one scalar return type keeps the result unboxed.
- Bare `return;` is valid only for `void` returns; use `return null;` for nullable return types. A bare `return;` in a value-returning function remains a compile-time fatal diagnostic.
- Named arguments are supported for known-signature calls: user-defined functions, methods, closures, built-ins, and extern functions
- Callable variables and `callable` parameters whose concrete target is known only through a runtime descriptor can also use named arguments, named-after-spread calls, and positional prefixes before indexed spreads; descriptor metadata applies parameter names, defaults, variadics, and by-reference flags at invocation time
- Argument expressions are evaluated in PHP source order, then codegen normalizes the resulting values into ABI parameter order
- Named arguments can follow spread arguments, as in `foo(...$args, suffix: "!")`; positional arguments cannot follow either named arguments or spread arguments
- Argument unpacking cannot follow a named argument: `foo(c: 9, ...$args)` is a compile-time error ("cannot use argument unpacking after named arguments"), matching PHP's fatal. The rule is syntactic, so it applies whatever the unpacked array contains — including a static string-keyed literal such as `foo(c: 9, ...["a" => 1])` — and on every call surface, including calls whose target is only known at run time. Back-to-back spreads (`foo(...$a, ...$b)`) and a string-keyed spread on its own (`foo(...["a" => 1])`) stay legal.
- Associative-array unpacking maps string keys to named arguments (`foo(...["name" => "Ada"])`) and keeps numeric keys positional. Variable associative-array spreads can satisfy any parameter by string key, including parameters after explicit named arguments. Duplicate static string keys use PHP's last-wins behavior before argument planning.
- A positional spread into a variadic function fills regular parameters first; only excess spread elements are collected into the variadic parameter. If a spread is too short to fill required parameters, the call fails instead of reading beyond the array payload.
- User-defined variadic functions collect unknown named arguments into the variadic parameter using string keys
- Built-in variadic functions reject unknown named arguments, matching PHP's internal-function behavior

## Recursion

```php
<?php
function factorial($n) {
    if ($n <= 1) { return 1; }
    return $n * factorial($n - 1);
}
echo factorial(10); // 3628800
```

Recursion depth is bounded by the real call stack, and running off the end is
reported instead of crashing. Every compiled function checks the stack pointer
against the measured stack floor on entry; when it is exhausted the program
writes

```
Fatal error: Maximum call stack size reached. Infinite recursion?
```

to stderr and exits with status 255 — the same class of controlled diagnostic
PHP 8.3+ produces for runaway recursion, and the same exit status PHP uses for
an uncaught fatal error.

The floor comes from `getrlimit(RLIMIT_STACK)` minus a small reserve, so the
usable depth follows the process stack limit: roughly 50 000 frames of a small
function on a default 8 MiB stack. Function bodies that run on a coroutine
stack — generator bodies and `Fiber` callables — get a floor derived from that
coroutine's own 256 KiB stack instead, which is roughly 1 400 frames of the same
function. Deepen `ulimit -s` if a legitimately deep algorithm needs more room on
the main stack.

## Default parameter values

```php
<?php
function greet($name = "world") {
    echo "Hello " . $name . "\n";
}
greet();        // Hello world
greet("PHP");   // Hello PHP
```

Parameters with defaults must come after required parameters.

## Local scope

Variables inside a function are separate from the caller.

## Anonymous functions (closures)

Closure and arrow parameter defaults bind `self::` and `parent::` to the
enclosing lexical class, not the later caller. A missing parent, or a `self::` /
`parent::` default outside class scope, raises a catchable `Error` only when the
argument is omitted and its default is evaluated. Passing an explicit argument
bypasses that default. Ordinary method and property defaults keep their separate
declaration-time validation rules.

```php
<?php
$double = function(int $x): int {
    return $x * 2;
};
echo $double(5); // 10
```

Closures can capture with `use`:

```php
<?php
$factor = 3;
$multiply = function(int $x) use ($factor): int {
    return $x * $factor;
};
echo $multiply(5); // 15
```

Use `&` in the capture list when the closure must share and mutate the outer
variable, including recursive anonymous functions:

```php
<?php
$factorial = null;
$factorial = function($n) use (&$factorial) {
    return $n <= 1 ? 1 : $n * $factorial($n - 1);
};
echo $factorial(5); // 120
```

Captured closures can also be used as callback values:

```php
<?php
$factor = 3;
$values = array_map(function(int $x) use ($factor): int {
    return $x * $factor;
}, [1, 2, 3]);
echo $values[2]; // 9
```

A closure parameter typed `mixed` (or left untyped, which is `mixed`) accepts any value,
and a closure whose body is `return $param;` infers a `mixed` return type. This lets
`array_map()` and the other callback built-ins run over heterogeneous arrays whose elements
have different types:

```php
<?php
$mixed = [1, "two", 3.5, true];
$same = array_map(function(mixed $x) { return $x; }, $mixed);
echo $same[1];                 // two — the string element is preserved, not coerced
$types = array_map(fn($x) => gettype($x), $mixed);
echo $types[0] . " " . $types[2]; // integer double
```

## Binding `$this` in closures

A non-static closure or arrow function defined inside an instance method
automatically binds `$this` — no `use ($this)` is needed (and, as in PHP,
`use ($this)` is not allowed). The closure sees the live object, so reads,
writes, and method calls through `$this` all work and persist on the instance:

```php
<?php
class Counter {
    private int $count = 0;

    public function incrementer(): callable {
        return function (): int {
            $this->count += 1;       // mutates the live object
            return $this->count;
        };
    }

    public function labelled(string $suffix): callable {
        return fn (): string => $this->count . $suffix;  // arrow binds $this too
    }
}

$c = new Counter();
$next = $c->incrementer();
echo $next(), $next();           // 12
echo ($c->labelled("!"))();      // 2!
```

`$this` also flows into nested closures: an inner closure defined inside an
outer one captures `$this` transitively from the enclosing scope.

### Rebinding `$this` with `Closure::bind` / `bindTo`

A closure's bound `$this` can be swapped for another object, producing a new
closure. Both the instance method `$closure->bindTo($newThis)` and the static
`Closure::bind($closure, $newThis)` are supported; the original closure is left
unchanged:

```php
<?php
class Box {
    public int $value;
    public function __construct(int $value) { $this->value = $value; }
    public function reader(): callable {
        return function (): int { return $this->value; };
    }
}

$a = new Box(7);
$b = new Box(99);
$read = $a->reader();
echo $read();              // 7

$rebound = $read->bindTo($b);
echo $rebound();           // 99  (rebound to $b)

$static = Closure::bind($read, $b);
echo $static();            // 99  (static spelling)

echo $read();              // 7   (original is unchanged)
```

An explicit scope may be a known user class name, `Class::class`, an object,
`null` for global visibility, or `"static"` to preserve the closure's current
scope. The same argument is the second parameter of `bindTo()`. An object
supplies its concrete runtime class, including when it is passed through a
base-class parameter.

For standalone accessor closures, explicit scope also works when the closure
is supplied as a callable parameter or selected after a warning handler changes
a global. Binding selects a function compiled for the requested visibility;
the original and earlier bound copies keep their own scopes. Runtime strings
that select a scope are refused by native lowering; use an object or a literal
class scope instead.

`$closure->call($newThis, ...$args)` binds `$this` and invokes the closure in a
single step, returning its result:

```php
<?php
$add = $a->reader();              // reusing Box from above (returns $this->value)
echo $add->call($b);              // 99 — bound to $b for this one call
```

A closure defined outside any class may also reference `$this` and be bound
later — the canonical "scope-stealing" accessor:

```php
<?php
class Account {
    private int $balance = 250;
}

$peek = function() { return $this->balance; };
$read = Closure::bind($peek, new Account(), Account::class);
echo $read();   // 250 — bound access reaches the private property
```

Rebinding supports closures that capture `$this` and nothing else (the typical
accessor closure, whether created inside a method or standalone). Binding a
closure that also has `use(...)` captures is refused rather than producing an
incorrectly bound closure.
Changing the class scope of an accessor originally compiled against a concrete
object layout is also refused when that layout cannot be retargeted safely.

## Static closures

A closure prefixed with `static` does not capture `$this` from its enclosing
scope. This matches PHP's `static function () {}` and `static fn () => ...` —
useful when a closure is meant to be unbound (often paired with
`Closure::bind(..., null, ...)`):

```php
<?php
$add = static function ($a, $b) {
    return $a + $b;
};
echo $add(3, 4);                     // 7

$double = static fn ($x) => $x * 2;
echo $double(5);                     // 10
```

Inside a static closure, referencing `$this` is a compile-time error:

```php
<?php
class C {
    public int $count = 5;
    public function bad() {
        // Error: Cannot use $this inside a static closure
        return static function () { return $this->count; };
    }
}
```

## Arrow functions

```php
<?php
$double = fn(int $x): int => $x * 2;
echo $double(5); // 10

$nums = [1, 2, 3, 4];
$squared = array_map(fn(int $n): int => $n * $n, $nums);
```

## First-class callable syntax

A callable value can be converted to a `Closure` with `$callback(...)`, including
callable parameters, array elements such as `$callbacks[0](...)`, and returned
callables such as `factory()(...)`. The expression is evaluated once when the
closure is created; invocation happens later. Existing captures and bound
receivers remain available through the returned closure. Private and protected method
callables use the class scope where the closure is created; the returned closure can
then be invoked outside that scope.

```php
function wrap(callable $method): Closure {
    return $method(...);
}

$callback = fn(int $value): int => $value * 2;
$wrapped = wrap($callback);
echo $wrapped(21); // 42
```

```php
<?php
$triple = triple(...);
$double = MathBox::double(...);
```

Supported: user-defined function names, extern function names, `ClassName::method(...)`, `self::method(...)`, `parent::method(...)`, and registered builtin wrappers. Builtin wrapper coverage includes common string transforms and searches (`strlen(...)`, `trim(...)`, `substr(...)`, `str_contains(...)`), casts and type checks (`intval(...)`, `floatval(...)`, `gettype(...)`, `is_int(...)`), math helpers (`abs(...)`, `sqrt(...)`, `round(...)`), JSON helpers, and array helpers including `count(...)`, `array_sum(...)`, `array_product(...)`, and by-reference mutators such as `sort(...)`.
Also supported: `static::method(...)` inside class methods, preserving late static binding for direct callable calls, and `$obj->method(...)` / `$this->method(...)` with either a local receiver variable or a non-local receiver expression such as `(new Greeter("Hi "))->greet(...)`.

```php
<?php
class Greeter {
    public function hello($name) {
        return "Hello " . $name;
    }
}

$greeter = new Greeter();
$hello = $greeter->hello(...);
echo $hello("Ada"); // Hello Ada
```

Captured first-class callable targets (`static::method(...)` and `$obj->method(...)`) can be called directly through a local callable variable or as an immediate callable expression such as `($obj->method(...))("Ada")`. Branch-shaped immediate calls and equivalent `call_user_func()` / `call_user_func_array()` calls that select captured callable descriptors at runtime, such as `($ok ? $a->method(...) : $b->method(...))($value)`, `($ok ? $a->method(...) : $b->method(...))(...$args, suffix: "!")`, `call_user_func($ok ? $a->method(...) : $b->method(...), $value)`, or `call_user_func_array($ok ? $a->method(...) : $b->method(...), [$value])`, route through descriptor invokers for positional arguments, named arguments, spread prefixes, defaults, and variadics. As in PHP, `$obj->method(...)` binds the method of the object's runtime class: when `$obj` is declared as a parent class but holds a subclass instance, the callable runs the subclass override. The override's own parameter names, types and defaults apply, also when it takes by-reference parameters. Method first-class callable variables also invoke through the stored descriptor environment, so `$fn = $obj->method(...); $obj = $other; $fn()` still uses the receiver captured when `$fn` was created while descriptor metadata applies names, defaults, variadics, and by-reference flags. A callable variable or array element whose descriptor was selected earlier at runtime also invokes through the descriptor metadata, including by-reference parameter decisions that are only known from the stored descriptor. `callable` parameters with no local signature metadata follow the same descriptor path for named arguments and positional prefixes before indexed spreads, including source-variable mutation for runtime by-reference parameters. Direct captured callable values can also be passed to callback paths that forward captured callable environments, including `array_map()`, `array_filter()`, `array_reduce()`, `array_walk()`, `usort()`, `uksort()`, `uasort()`, `preg_replace_callback()`, `call_user_func()`, and `call_user_func_array()`. When a captured callable is stored in a local variable or received through a `callable` parameter, these callback runtimes retain the descriptor itself rather than rebuilding captures from current source locals. Branch-shaped runtime selection of captured callable descriptors is supported for `array_map()`, `array_filter()`, `array_reduce()`, `array_walk()`, `usort()`, `uksort()`, `uasort()`, `preg_replace_callback()`, `iterator_apply()`, `CallbackFilterIterator`, and `RecursiveCallbackFilterIterator`. Callable descriptors carry signature defaults, by-reference flags, variadic metadata, receiver/capture environments, and the invocation shape for function, builtin, extern, closure, first-class, static-method, instance-method, callable-array, and invokable-object forms. For by-reference callback parameters, `call_user_func()` preserves source-variable mutation even when the visible callback signature is known only through the runtime descriptor. `call_user_func_array()` passes original variable slots from literal argument arrays such as `call_user_func_array($cb, [$value])`; dynamic argument arrays are accepted through temporary reference cells, so callback writes do not mutate the source array or source variable. PHP disallows nullsafe first-class callable syntax (`$obj?->method(...)`), and elephc reports the same error.

`call_user_func()` and `call_user_func_array()` also accept PHP callable arrays (`[$object, "method"]`, `[ClassName::class, "method"]`) and invokable objects. `[$object, "staticMethod"]`, which is also what `$object::staticMethod()` calls, selects the static method of the object's runtime class. Inside a class they also resolve arrays naming the private and protected methods that class may call, such as `call_user_func([$this, "helper"], $x)`, as PHP resolves a callback from the calling scope; the same applies to invoking a value received through a `callable` parameter. Dynamic string callback dispatch resolves user functions, declared extern functions, supported builtin wrappers such as `STRLEN`, and public static method strings such as `"Formatter::wrap"`; the matched descriptor's generated invoker receives a boxed argument container, branches on whether it holds an indexed array or associative hash, applies the resolved descriptor signature, and returns a boxed `mixed`. String variables can also be invoked directly as PHP variable functions, for example `$callback = "STRLEN"; echo $callback("hello");`, and they use the same descriptor invoker path for names, defaults, variadics, and by-reference parameter metadata. Callable-array variables and literals can also be invoked directly, for example `$callback = [$object, "wrap"]; echo $callback(value: "ok");` or `([$object, "wrap"])(value: "ok")`, and direct instance-method callable arrays read the receiver stored in the callable array before invoking the descriptor. Objects with public `__invoke()` can also be called directly through descriptor metadata, so `$runner(suffix: "?")` and `(new Runner())(suffix: "?")` apply defaults, named arguments, variadics, and by-reference flags through the same invoker path. Direct callable-array variables and literals may resolve the method or static receiver from runtime strings, so `$method = "wrap"; $callback = [$object, $method]; $callback(...)`, `([$object, $method])(...)`, `$callback = [$class, $method]; ($callback)(...)`, and `([$class, $method])(...)` select the matching public method descriptor at the call site. Public static-method callable arrays use the same descriptor invoker path for direct variable and literal calls, `call_user_func()`, and `call_user_func_array()`, including associative argument containers and positional prefixes before indexed spreads. Public instance-method callable arrays and invokable objects use descriptor invokers for direct `call_user_func()` calls, including single-spread forwarding such as `call_user_func([$object, "method"], ...$args)` and positional prefixes followed by indexed spreads such as `call_user_func([$object, "method"], "head", ...$args)`. They use the same descriptor path for `call_user_func_array()` calls with literal indexed, literal associative, dynamic indexed, dynamic associative, or runtime-opaque `mixed`/union argument containers. Receiver-bound runtime-opaque containers are unboxed at runtime, dispatch by indexed-array versus associative-hash tag, and prepend the receiver as descriptor slot zero before invoking the descriptor adapter. For `call_user_func_array()`, descriptor invokers operate on a cloned Mixed argument container so the caller's `$args` array keeps its original layout after invocation.

A function reached **only** through a dynamic callable returns what it was given. Untyped
parameters are normally narrowed by the direct call sites the compiler can see; with none, an
un-hinted body that hands one of them straight back is typed `mixed` rather than guessed at, so
the value survives the round trip:

```php
<?php
function passthrough($value, $unused) { return $value; }

$callback = 'passthrough';
var_dump(call_user_func($callback, "probe", 9));   // string(5) "probe"
```

A body that computes its own result keeps its inferred type (`function add($a, $b) { return $a
+ $b; }` still returns `int`), and a declared return type always wins.

### `Closure::fromCallable()`

`Closure::fromCallable($callback)` converts any callable value to a `Closure`, like
`$callback(...)`. It accepts an existing closure or arrow function, a function name, a
`"Class::method"` string, an `[$object, "method"]` or `[ClassName::class, "method"]` array
and an invokable object. The argument may be a literal, a variable or a `callable`
parameter. Passing a `Closure` returns that same closure (`===`); every other conversion
creates a new closure, so two conversions of the same name are not identical. A value that
is not callable throws a catchable `TypeError`. Private and protected methods are resolved from
the class scope where the factory is called.

The result owns its target: an array or method callable keeps its receiver alive, and a
closure keeps its captured variables. This makes a nullable `Closure` property the usual
way to keep a callback for later and to release it again:

```php
<?php
final class Timer {
    private ?Closure $callback;

    public function __construct(callable $callback) {
        $this->callback = Closure::fromCallable($callback);
    }

    public function fire(): void {
        $callback = $this->callback;
        if ($callback !== null) {
            $callback();
        }
    }

    public function cancel(): void {
        $this->callback = null; // releases the receiver or the captured variables
    }
}

$timer = new Timer(function (): void { echo "called\n"; });
$timer->fire();   // called
$timer->cancel();
$timer->fire();   // nothing: the callback is gone
```

`examples/timers/main.php` builds a small timer queue on this pattern.

## Global variables

```php
<?php
$x = 10;
function test() {
    global $x;
    echo $x;    // 10
}
```

## Static variables

```php
<?php
function counter() {
    static $n = 0;
    $n++;
    echo $n . "\n";
}
counter(); // 1
counter(); // 2
```

The initializer is optional: `static $x;` declares the variable with an
implicit `null` initial value, exactly like `static $x = null;`.

As in PHP, the name is a reference to storage that outlives the call. A write through any
other reference to it (`$r = &$n`, a by-reference argument, `use (&$n)`, `[&$n]`, a function
that returns it by reference) is what the next call reads. `unset($n)` and `$n = &$other`
only detach the name for the rest of the call:

```php
<?php
function visits() {
    static $n = 0;
    $alias = &$n;
    $alias++;
    unset($n);          // detaches the name; the stored value stays
    return $alias;
}
echo visits(), visits(), visits(); // 123
```

A static that its function uses as a reference is stored as a boxed `mixed` value. These uses
are rejected at compile time:

- passing it to a by-reference parameter with a raw scalar type such as `int &$x` or `?int &$x`
  (see [Pass by reference](#pass-by-reference));
- rebinding its name to raw typed storage (`$n = &$object->typedProperty`, or to a typed
  by-reference parameter); use another name for that reference;
- binding a `global` name to it (`global $w; $w = &$n;`).

## Pass by reference

```php
<?php
function increment(&$val) {
    $val++;
}
$x = 5;
increment($x);
echo $x; // 6

$a = 1;
$b =& $a;
$b = 2;
echo $a; // 2
```

A parameter with a scalar, `?int`, `iterable` or written `array<...>` type addresses the variable's raw
storage, so the variable must keep that storage in the whole function. Passing a variable that
another statement of the same scope boxes is rejected at compile time
(``$x cannot bind to the `int` by-reference parameter $a``), whichever statement comes first.
A variable is boxed when an array element (`[&$x]`, `$a[0] = &$x`), a closure (`use (&$x)`) or a
`global` statement references it, or when it can change type (`$x++` can overflow to a float, a
loop or branch can run `$x = null`; for `string` and `float` variables, also any other `$x = null`
and an `unset($x)` in a loop or branch).
A direct call to a function that only reads its `string` parameter, before running any other code,
still accepts such a variable as its last argument.
Declare the parameter `mixed &$a`, declare a written array type as plain `array`, or pass a
converted copy:

```php
<?php
function increment(int &$n): void { $n++; }

$x = 5;
$row = [&$x];
$copy = (int) $x;
increment($copy);
$x = $copy;
echo $row[0]; // 6
```

An **object property** can also be passed directly to a by-reference parameter of a user
method or constructor when the parameter and the property are both object-typed:

```php
<?php
class Value { public function __construct(public int $number) {} }
class Box { public function __construct(public Value $value) {} }
class Ops {
    public function replace(Value &$value): void {
        $value = new Value(9);
    }
}

$box = new Box(new Value(1));
(new Ops())->replace($box->value);
echo $box->value->number; // 9
```

elephc lowers the call as `$temporary = $box->value; replace($temporary); $box->value = $temporary;`
through a hidden reference cell, so the callee's replacement is visible on the property
exactly as PHP's shared reference is. The same rewrite accepts scalar, string, array,
`mixed`, union, and nullable properties, static properties, static methods, and free
functions.

A property reference whose declared type has a single raw storage shape (`int`, `float`,
`bool`, `false`, `string`, or `array<T>`) also carries the property's declared type into the
callee's hidden cell. When the callee writes a wider runtime value that the property cannot
accept — for example `function w(int &$x, mixed $v) { $x = $v; }` called with an arbitrary
string — the write raises PHP's reference-form `TypeError` before coercion
(`Cannot assign string to reference held by property C::$n of type int`). Valid weak property
writes (numeric strings, bools, and in-range floats) still convert normally. The write-back
itself remains copy-in/copy-out for object, `mixed`, union (including bare `array`), and
nullable properties.

The same property places also bind to by-reference **variadics**, including array
properties: the variadic collector transports the boxed container, and the write-back
repacks the mutated payload into the declared property slot. Properties whose declared type
needs a runtime type dispatch the rewrite does not implement (`iterable`, pointers, buffers)
still report `must be passed a variable`. The write-back runs after the call
returns; if the callee throws after mutating the reference, the property keeps its previous
value (PHP would already have applied the mutation).

A local passed to a **nullable typed** by-reference parameter (`?array &$items`,
`?Item &$item`, `?float &$f`) takes the parameter's boxed storage, like PHP: the callee may
store `null`, an array of any shape, or any object the parameter admits, and the local holds it
after the call. A local that only ever holds `null` gets the same boxed storage.

An `int` local binds to a `?int &$v` parameter too: the callee reads its value and may write
an `int` or `null` back, and the local reads as `?int` after the call. A local holding an
array or an object is rejected at compile time, where PHP throws `TypeError`. Four shapes PHP
accepts are rejected at compile time as well: a `bool` local (PHP converts it at the bind), a
`foreach` key, a local read earlier in the same loop as the call, and
`call_user_func_array('f', [&$a])`.

A local declared with an explicit type (`array<Item> $items = ...`, `Item $item = ...`,
`float $f = ...`) keeps its declared storage instead: the parameter's boxed cell is written
back into the typed variable when the call returns. An array the callee built from `mixed`
values is converted into the declared element layout on the way back. A callee that leaves a
value the declaration cannot hold (`null`, elements of another kind, an object or object
element of another class, or a nested array of another element kind) stops the program with a
diagnostic, as a direct assignment of that value would be rejected; PHP has no declared local
types. While the declared local keeps its typed slot, the write-back runs when the call
returns: if the callee throws after writing through the reference, the local keeps its
previous value (PHP would already have applied the write), and nothing leaks. A closure
the callee returns with the reference captured (`use (&$x)`) keeps working on that reference
after the call, but no longer reaches the declared local once the call has written it back. Two references to the same declared local (`f($v, $v)`) share one cell. A `mixed`
local bound to a by-reference union of `null`, arrays and objects is checked against that
union when the callee starts, after every argument was evaluated, and anything else raises
`TypeError` like PHP.

Known gaps against PHP for these nullable by-reference parameters:

- A `global` variable passed by reference to an `array`, `mixed` or nullable parameter does
  not receive the callee's write: the variable keeps its previous value.
- A `?Item` property passed to `?Item &$item` is rejected at compile time with the same
  message. An `array`-typed property given `null` raises PHP's `TypeError`, as in PHP.
- Passing the same property twice to two by-reference parameters (`f($box->n, $box->n)`)
  shares one live cell when the property storage can be addressed that way, as in PHP. For a
  declared property that needs the copy-in/copy-out temporary, each argument gets its own
  snapshot, so the second argument sees the value read at its source position rather than the
  first callee write.

An element of a **typed array** can be passed to a wider by-reference parameter such as
`mixed &$slot`. For a plain local (`array<int, int> $ids`), the array's entries are widened
to `mixed` before the element binds, so whatever the callee stores reads back unchanged,
exactly as for an untyped array. An element of a typed instance or static property
(`$holder->items[0]`, `Holder::$shared[0]`), or of a typed local that is itself a reference
(a by-reference parameter or a `&` alias, whose array another scope keeps reading with the
declared type), keeps the declared element type, the way PHP keeps a typed property's type on
a reference to it. A compatible value is converted
like a weak-mode assignment (`"7"` becomes `7` in an `int` element), and anything else raises
a catchable `TypeError` (`Cannot assign Node to reference held by property Holder::$items
element of type int`) and leaves the element unchanged:

```php
<?php
final class Holder { public array<int, int> $items = [1, 2]; }
function seven(mixed &$slot): void { $slot = "7"; }
$h = new Holder();
seven($h->items[0]);
echo $h->items[0] + 1; // 8
```

The element travels through a hidden boxed cell and is written back when the call returns, so
the callee does not see its own writes through `$h->items[0]` until then.

An element that is itself a typed array is written back the way a declared typed local is.
An indexed element (`array<array<int>>`) accepts an array of the declared layout, and one the
callee built from `mixed` values is converted. A typed hash element (`array<array<string,
int>>`) accepts a hash whose entries already carry the declared scalar kind; entries that are
boxed `mixed` values (`$slot = ["k" => $n]` with a `mixed` `$n`) are not converted. A value of
another kind stops the program with `a by-reference argument was replaced by a value its typed
variable cannot hold`, and an array or hash with entries of another kind with `a by-reference
argument was replaced by an array whose elements its typed variable cannot hold`. An indexed
array of such hashes is checked the same way, entry by entry inside each hash. A plain local
hash of raw pointers, buffers or packed records is never widened (that would turn every
pointer into an integer), so its element is rejected at compile time like the other shapes
below. An element holding raw
pointers, or a hash (at any indexed nesting depth) whose own values are arrays, objects or
pointers, cannot be validated that way, so passing it to a wider by-reference parameter is
rejected at compile time; declare the
parameter with the element's exact type instead.

### Lists passed to `array<K, V>` parameters

A list (`[4, 5]`, or a variable holding one) is a valid value for a declared keyed-array
parameter such as `array<int, int> $map`, even though a list is stored as a packed vector and
the parameter as a hash table.

**By value**, the argument is rebuilt as an independent hash for the callee, in functions,
methods, constructors (promoted properties included), closures, default values and variadic
collectors. The caller's list is not changed. The elements must have the parameter's value
storage, or the parameter's values must be `mixed`; anything else (an `int` list for
`array<int, float>`, a list of lists for `array<int, array<int, int>>`) is rejected at compile
time with `the element storage differs`.

**By reference**, the callee writes a hash through the caller's own variable, so the variable
itself becomes that keyed array before the call, exactly as `unset($list[$k])` turns a list
into one, and stays one afterwards:

```php
<?php
function put(array<int, int> &$map, int $key): void { $map[$key] = 7; }
function run(): void
{
    $ids = [4, 5];
    put($ids, 9);
    echo count($ids), " ", $ids[9]; // 3 7
}
run();
```

A list first bound this way inside a loop is converted once, at the loop entry. One variable
may fill two reference slots of the same call; both then name the converted variable.

Only an ordinary local can change representation in place. A variable declared as a list
(`array<int> $ids`), a property, an array element, a `global` or `static` variable, a variable
with a `&` alias, and a variable an earlier `mixed &` slot of the same call is boxing are
rejected at compile time (`a by-reference parameter uses the caller's own storage, and this
list cannot be converted to the parameter's layout there`). Declare the variable with the
parameter's type, or declare the parameter as the list or as plain `array`.

A written `array<mixed> &$items` parameter follows the same rule: it is a storage contract (a
list of boxed values), not a hint that is specialized per caller. A typed list local
(`[4, 5]`, a list of objects, of strings) bound to it has its elements boxed in place before
the call and reads back whatever the callee stored; a variable declared `array<int>` or a
typed list property is rejected with the diagnostic above. Plain `array &$items` accepts every
array without any of this.

Calls made through a callable (`call_user_func()`, a callable array, a first-class callable
chosen at run time) pass their arguments boxed, and a boxed list is rebuilt as the hash the
`array<K, V>` parameter expects in the same way.

Assigning a list to a typed keyed-array property, static property or declared local converts a
copy in the same way and leaves the source list as it was.

## References to array elements

A local can alias an element of an **indexed array** (`$b =& $a[0]`). Writing through
the alias updates the element, and writing the element updates the alias:

```php
<?php
$a = [1, 2, 3];
$b =& $a[0];
$b = 9;
echo $a[0]; // 9
$a[0] = 5;
echo $b;    // 5
```

Current limits (see the incompatibilities list in [types](./types.md)):

- The source must be an indexed array with an integer index. Associative arrays
  (`$b =& $a['key']`) are rejected at compile time.
- Writing a reference into a property or a nested element
  (`$object->value = &$value`, `$array[0][0] = &$value`) is rejected at compile
  time; use `$value =& $object->value` to alias a property, or bind the source to
  a local array element first.
- Referencing an out-of-range index does **not** create the element the way PHP's
  autovivification does; the alias binds to a null cell instead.
- The array must stay alive (and must not grow) while the alias is used: the alias
  points into the array's storage, and operations that reallocate it (such as
  `$a[] = ...`) detach the alias.

## References to object properties

A local can alias an object property. Writing through the alias updates the property,
and writing the property updates the alias — both names share one storage cell:

```php
<?php
class Counter {
    public int $value = 0;
}

$counter = new Counter();
$ref = &$counter->value;
$ref = 10;
echo $counter->value; // 10
$counter->value = 42;
echo $ref;            // 42
```

This works for array properties too, so the alias can be mutated in place:

```php
<?php
class Bag { public array $items = []; }
$bag = new Bag();
$items = &$bag->items;
$items[] = "apple";
echo implode(", ", $bag->items); // apple
```

An untyped property binds its live reference cell when it is passed to a by-reference
parameter, so another view of the object sees the callee's write while the call is still
running. A declared scalar property (and declared `mixed`/union storage whose representation
cannot share the cell) instead uses a boxed copy-in temporary and writes the value back after
the call. The declared property type is enforced on that write-back, so an incompatible value
raises PHP's `Cannot assign … to reference held by property …` `TypeError` and the property
keeps its previous value:

```php
<?php
class Box { public string $text = "old"; }
function replace(mixed &$slot) { $slot = ["not", "text"]; }
$box = new Box();
try {
    replace($box->text);
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
echo $box->text; // old
```

A concretely typed parameter is supported for any property whose storage can be read into
the call and written back, even when the declared type is not statically compatible with the
parameter: the property's CURRENT value is checked at the call boundary. A compatible value,
such as an `int|string` property holding an `int` passed to `int &$slot`, reaches the callee
and is written back. An incompatible value (a `string` property, or the `string` member of a
union) raises PHP's call-site `f(): Argument #N ($x) must be of type T, U given`
`TypeError` before the callee body runs, and the property keeps its previous value. Array
elements of untyped properties are widened and promoted the same way, so
`bump($box->items[0])` writes through to the property array.

An **untyped** property is PHP's ordinary writable zval rather than a declared type: in weak
mode its current value is coerced to the parameter (a numeric string to `int`, an `int` to
`string`, and so on), the callee mutates the converted temporary, and the result is written
back. A value the weak predicate refuses raises the same call-site `TypeError` and leaves the
property unchanged. `declare(strict_types=1)` performs no conversion, and a declared `mixed`
property is not coercible either: both keep the strict current-value check.

Aliasing works for any declared property type, including `string` and `float`. Reassigning
an array alias to a differently-typed literal keeps the property readable, because the new
elements are converted to match the property's element type:

```php
<?php
class Bag { public array $items = []; }
$bag = new Bag();
$items = &$bag->items;
$items = [1, 2, 3];                  // typed literal, boxed to match the property
echo implode(", ", $bag->items);     // 1, 2, 3
```

## Reference returns

A function or method declared with `&` before its name returns a reference to the
returned lvalue rather than a copy. The caller captures it with `$x = &f()`; writing
`$x` then writes through to the original storage:

```php
<?php
class Registry {
    public array $entries = [];
    public function &all() {
        return $this->entries;
    }
}

$registry = new Registry();
$entries = &$registry->all();
$entries[] = "first";
echo implode(", ", $registry->entries); // first

function &slot(Counter $c) {
    return $c->value;
}
```

Closures and arrow functions may also return by reference, including when bound to an
object with `Closure::bind`. The bound closure can be invoked immediately or stored in a
variable and called later:

```php
<?php
class Container { public array $services = []; }
$container = new Container();

// Immediate invocation.
$services = &Closure::bind(fn &() => $this->services, $container, $container)();
$services[] = "logger";          // reaches $container->services
$services = [];                  // clears $container->services through the reference

// Stored and called later.
$accessor = Closure::bind(fn &() => $this->services, $container, $container);
$ref = &$accessor();
$ref[] = "router";               // also reaches $container->services
```

Reference returns are supported for object-property targets of any scalar or container
type: arrays, objects, integers, strings, and floats. A plain local is also supported.
It is promoted to a managed reference cell that keeps the variable's identity and outlives
the call, so the caller's alias and any later write through the same variable agree.

A `finally` clause cannot change which reference a pending `return` hands back. The
reference is captured when the `return` runs, exactly as in PHP, so rebinding the returned
variable inside a `finally` that falls through has no effect on the caller. A second
`return` inside the `finally` does replace it.

The caller's reference is published before any of the caller's own post-call cleanup runs,
so a destructor that throws while the call's argument temporaries, an owning receiver, or
the previous binding of the target are retired cannot lose the returned reference. A
`catch` in the same function still sees the referenced value released exactly once.
When retirement of the previous target throws, the replacement alias is already visible
inside that `catch`. This also holds when a loop re-executes the same reference binding.

An enum implementing a by-value interface method may add a by-reference return, as in
PHP. When an interface call selects among native enums, a reference assignment preserves
the selected method's actual reference; a by-value method instead supplies an independent
cell containing its result. Copied results are widened to the interface's result layout
before their cell is created. This does not make a class interface adapter that returns a
copied value capable of transferring the original reference.

### Reference-return forms this compiler does not support yet

The forms below are valid PHP. They are rejected at compile time because this compiler
cannot yet transfer an owning reference cell for them, not because PHP lacks the
semantics:

- Returning an alias of an array element (`$slot = &$numbers[0]; return $slot;`). That
  alias addresses storage inside the array's payload, which owns no reference cell of its
  own, so there is nothing to hand the caller that would keep the element alive.
- Returning a place that is neither a variable nor a property, such as an array element
  read or the result of another call. PHP returns a reference to those places; this
  lowering has no cell to transfer for them.
- Coercing a fresh local from a different storage representation while returning it by
  reference inside `try`/`finally`, such as a `mixed` local returned as `int` or `string`.
  These conversions can throw before the reference exists, so their handlers need a
  recovery path. Nullable-object staging is the narrow exception: the function must have
  no `catch`, and every `finally` must first rebind the staged local from an independent,
  call-free expression before any other use. Other protected coercion shapes are rejected.
- Outside the native enum interface dispatch described above, capturing a reference with
  `$x = &f()` from a call the compiler cannot resolve to a by-reference return. A named
  function, a method, a static method, and a closure whose
  binding is known (including one produced by `Closure::bind`) are all resolved. A call
  made through a runtime-selected callable, such as a variable holding a function-name
  string, is not: that path is lowered through the dynamic descriptor invoker, which hands
  back a copied value rather than the callee's reference cell.
- Binding a selected enum reference whose payload representation differs from the
  interface's result representation. A compatible copied result can be widened, but an
  existing reference cannot be reshaped behind its other aliases. Such declarations remain
  valid; this reference-assignment form is rejected with `Unsupported reference assignment`.

One case cannot be decided at compile time. A function that returns its own by-reference
parameter has no way to know what the caller bound to it, so a caller that passed an alias
of an array element is caught at run time instead: the return raises a catchable `Error`,
`Cannot return a reference to storage that has no independent reference cell`, rather than
handing back an address the array may free.

The same `Error` is raised when a by-reference function without a declared result type
falls off the end of a path that returned nothing. A by-reference result is an address
the caller dereferences and may alias, so that path fails closed instead of handing back
the null placeholder an ordinary return would use. Declare a result type to have the
missing return reported at compile time instead.

### Payload agreement between the callee and its caller

The caller dereferences the transferred cell with the representation of the callee's
**declared result**, so the returned storage has to hold a payload that can be read that
way.

An ordinary local can be boxed into the declared result's `Mixed` representation before
its reference cell is created, including a typed array local returned as PHP `array`.
Storage that is already shared cannot be re-shaped behind the aliases that hold it, so it
is checked instead of converted. This applies to a by-reference parameter and to an object
property alike:

```php
<?php
class Holder { public int $value = 7; }

// Rejected at compile time: the slot stores a raw int, while a `mixed` result makes the
// caller read the cell as a boxed value.
function &slot(Holder $h): mixed { return $h->value; }
```

Compatible object class types still share the same pointer layout, so returning a property
holding a subclass instance through a base-typed result is accepted. Container element
layouts are part of the payload, so an `array` of one element representation cannot be
returned as an `array` of another.

When the receiver's class is only known at run time (a `mixed` parameter, or the `$this`
of a closure bound with `Closure::bind`), the decision is made per class at the point of
return, never for the whole function. A call that lands on a class whose slot is
compatible gets its reference; a call on a class whose slot is not raises a catchable
`Error`, `Cannot return a reference to a property whose stored representation differs from
the declared by-reference result type`, and publishes no pointer at all, so the object and
every other alias of it are left exactly as they were:

```php
<?php
class GoodHolder { public mixed $value = 7; }
class BadHolder  { public int   $value = 9; }
function &dynamicSlot(mixed $holder): mixed { return $holder->value; }

$good = new GoodHolder();
$bad  = new BadHolder();
$goodAlias = &$good->value;               // makes each property a reference property
$badAlias  = &$bad->value;

$reference = &dynamicSlot($good);         // 7, aliases $good->value
try {
    $refused = &dynamicSlot($bad);
} catch (Error $error) {
    echo $bad->value;                     // 9, untouched
}
```

Both the compile-time rejection and the run-time `Error` are compiler subset limits, not
PHP restrictions on reference returns: PHP's references are untyped and have no equivalent
condition.

`$x = &$this->prop` inside a closure is decided the same way, because `Closure::bind` can
replace `$this`: the alias uses the storage of the class the closure is written in, and
rebinding the closure to a class whose slot differs raises that same `Error` when the
reference is taken.

Runtime-selected callable reference arguments must also match the selected parameter's
physical storage. Fresh local arguments use boxed storage so an untyped reference can change
their value type. A selected inline `?int` reference parameter cannot alias that box and raises
a catchable `Error`: `Unsupported reference argument: caller storage does not match the
selected parameter layout`. Compatible existing nullable-integer aliases remain usable.
The same refusal applies to a runtime-selected `iterable &$items` parameter when its argument
is a fresh array or object local boxed for unknown-signature dispatch, including a runtime-named
method call. An existing alias whose storage is already raw `Iterable` remains supported. This
limit belongs to calls whose signature is unknown at compile time.
Class-typed object reference parameters adapt boxed unknown-signature locals that contain
objects, and callable descriptors that preserve a raw object slot, including closures, also
accept existing object aliases. The callee validates the declared class or interface, including
`self`, `parent`, subclasses, interface implementations and eval-declared objects. A mismatched
object raises the ordinary catchable argument `TypeError` before the function body runs. A
direct alias whose storage does not match the selected descriptor, or a boxed non-object payload
selected into a raw object slot, is refused earlier with the physical-layout `Error`, because it
cannot safely enter that reference slot.
When such an alias reaches a by-reference variadic parameter, writes of `int` and `null` succeed;
other writes raise `Unsupported assignment through a nullable integer reference: value must be
int or null` before changing the slot. These diagnostics describe compiler limits, including
when PHP would allow an ordinary local reference to change type.

## Variadic functions

```php
<?php
function sum(...$nums) {
    $total = 0;
    foreach ($nums as $n) {
        $total += $n;
    }
    return $total;
}
echo sum(1, 2, 3); // 6
```

Variadic parameters can appear on functions, methods, closures, and arrow
functions, and may carry a type hint:

```php
<?php
function join_with(string $sep, string ...$parts): string {
    return implode($sep, $parts);
}
echo join_with("-", "a", "b", "c"); // a-b-c
```

A type hint on the variadic constrains its elements: `function sum(int ...$nums)`
collects integers into `$nums`, and every argument passed to the variadic is checked
against the declared element type, so passing an argument of the wrong type is
rejected. An untyped variadic (`...$nums`) accepts heterogeneous arguments, and each one
keeps its own type:

```php
<?php
function describe(...$values) {
    foreach ($values as $value) {
        echo gettype($value), " ";
    }
}
describe("two", 1.5, null); // string double NULL
```

A closure or arrow function converts the elements of an `int`, `float`, `string` or `bool`
variadic (nullable or not) on entry, whatever route the call took: `function (float ...$r)`
called with `1` collects `1.0`, and an element PHP cannot convert throws a `TypeError`. The
check follows the `strict_types` mode of the file that declares the closure, not the caller's.

Arguments passed by name, or unpacked from an array with string keys, keep those keys in the
collector. A closure's collector then behaves as an ordinary PHP `array` in its body.

## Argument introspection

`func_num_args()`, `func_get_args()` and `func_get_arg($position)` read the arguments the
current call actually received, including the surplus positional arguments PHP allows past
a function's declared parameter list:

```php
<?php
function log_all() {
    echo func_num_args(), ": ";
    foreach (func_get_args() as $arg) {
        echo $arg, " ";
    }
}
log_all("a", "b", "c"); // 3: a b c

function first_extra($label) {
    return func_get_arg(1);
}
echo first_extra("label", "extra"); // extra
```

They work in functions, methods (instance and static), closures and arrow functions, and
report the *current* values of the declared parameters, so a parameter the body reassigned
— or wrote through by reference — is reflected in `func_get_args()`, exactly as in PHP. An
out-of-range or negative position throws `ValueError` with PHP's message.

elephc implements these constructs by giving the function a hidden variadic parameter that
collects the surplus arguments, which constrains where they can be used. They are rejected,
with a diagnostic naming the reason, when:

- the call is outside any function (PHP raises the same "must be called from a function
  context" error at runtime);
- the function declares a parameter with a default value — the hidden variadic cannot tell
  a passed argument from a defaulted one;
- the function already declares its own variadic parameter — read that parameter instead;
- the method overrides a parent method or implements an interface method — the inherited
  signature has no slot for the collected arguments;
- the call is dynamic (`func_num_args(...)`, `$f = "func_num_args"; $f()`,
  `forward_static_call('func_num_args')` in a class), which PHP also rejects with "Cannot call
  func_num_args() dynamically", or with its `ArgumentCountError` when the number of arguments
  does not fit. Only the literal `call_user_func()` and `call_user_func_array()` forms are
  direct calls, in PHP as in elephc.

Surplus *positional* arguments are only accepted by functions that use one of these three
constructs; every other function keeps elephc's compile-time arity check. Surplus *named*
arguments stay rejected either way, matching PHP.

Because the three constructs are rewritten by the compiler rather than dispatched as
builtin calls, `function_exists()` reports `false` for them, where PHP reports `true`.

## Spread operator

```php
<?php
$args = [10, 20, 30];
echo sum(...$args); // 60

$a = [1, 2];
$b = [3, 4];
$c = [...$a, ...$b]; // [1, 2, 3, 4]
```

Call unpacking follows PHP's parameter mapping. Spread values fill regular
positional parameters before any variadic tail is built, and associative-array
spreads treat string keys as named arguments:

```php
<?php
function show($a, $b = 99, ...$rest) {
    echo $a . ":" . $b . ":" . count($rest);
}

show(...[10]);                    // 10:99:0
show(...[10, 20, 30]);            // 10:20:1
show(...[10, "b" => 20]);         // 10:20:0

$args = ["b" => 20, "a" => 10];
show(...$args);                   // 10:20:0

$args = ["b" => 20];
show(...$args, a: 10);            // 10:20:0
```

Functions, methods, static methods and constructors (`new C(...$args)`,
`new static(...$args)`) with fixed by-value parameters share this mapping when
`$args` is a declared `array` whose elements are only known at run time: each
element is converted or checked against its own parameter, omitted optional
parameters take their defaults, surplus positional elements are ignored, and an
array that is too short throws `ArgumentCountError`. When an override runs, that
error names the method of the receiver's declared class, where PHP names the
override.

```php
<?php
class Point {
    public function __construct(public int $x, public int $y = 0) {}
}

function point(array $args): Point {
    return new Point(...$args);
}

echo point(["y" => 2, "x" => "1"])->x;    // 1
```

Variadic builtins that take one value per argument, such as `var_dump()`,
`debug_zval_dump()`, `sprintf()`, `printf()` and `fprintf()`, receive each unpacked
element separately:

```php
<?php
$row = ["Ada", 36];
printf("%s is %d\n", ...$row);    // Ada is 36
var_dump(...$row);                // string(3) "Ada", then int(36)
```

The same mapping applies when the call TARGET is only known at run time — a class
name in a variable, a method name in a variable, or a static call through a
variable class:

```php
<?php
class Point {
    public function __construct(public int $x = 0, public int $y = 0) {}
    public function move(int $x = 0, int $y = 0): string { return "$x,$y"; }
    public static function origin(int $x = 0, int $y = 0): string { return "$x,$y"; }
}

$class  = "Point";
$method = "move";
$named  = ["y" => 7];

$p = new $class(...$named);       // y: 7, x keeps its default
echo $p->y;                       // 7
echo $p->$method(...$named);      // 0,7
echo $class::origin(...$named);   // 0,7
```

The same binding applies to a variadic callee and to a builtin with optional parameters. A
variadic declared `int`, `float`, `string` or `bool` checks each collected value with the rules
of a direct argument (weak coercion, `strict_types`, a `TypeError` naming the value's argument
number), and a builtin reports PHP's arity message:

```php
<?php
function total(int ...$values): int { return array_sum($values); }
function forward(array $values): int { return total(...$values); }
echo forward([2, "4"]);           // 6

function pad(array $args): string { return str_pad(...$args); }
echo pad(["a", 3, "-"]);          // a--
echo pad([]);                     // str_pad() expects at least 2 arguments, 0 given
```

A string key that names no parameter reaches a declared variadic under that key, also when the
key is only known at run time:

```php
<?php
function show(int ...$values) {
    foreach ($values as $name => $value) { echo "$name=$value "; }
}
function forward_all(array $values) { show(...$values); }
forward_all(["width" => 3, "height" => "4"]);   // width=3 height=4
```

A `Traversable` (a generator, an `Iterator`, an `IteratorAggregate`) unpacks like an array. Any
other object throws PHP's `TypeError`:

```php
<?php
function numbers() { yield 1; yield 2; }
function add($a, $b) { return $a + $b; }
echo add(...numbers());           // 3
```

Some limits remain:

- A variadic declared with another type (`?int`, `array`, a class, a union) does not check
  values unpacked from an array known only at run time, and refuses a `Traversable` at compile
  time.
- A `Traversable` cannot be unpacked into a callee with by-reference parameters, nor into a
  builtin whose parameters need separate or typed operands (`str_replace()`); both are
  reported at compile time.
- A variadic whose body does not compile once it may hold string keys (`array_unique($values)`,
  `array_pad($values, …)` and `yield from $values` do not accept such an array yet) throws a
  catchable `Error` when an unpack passes it a string key.
  When it is declared with a class or `iterable`, it throws for any value unpacked from an array
  known only at run time.
  Through `new $class(...$args)`, `new static(...$args)`, `call_user_func_array()` or a callable
  value, such a variadic takes list values and integer keys: a scalar one converts each value as
  a cast does, without PHP's `TypeError` for a value it refuses, and a class one checks each
  object.
- `$object->$name(...$args)`, and a class or object method chosen by a name the program never
  spells as a callback, throw `Unknown named parameter` for a string key a typed variadic would
  collect.
- `$callback(...$args)` with a static method pair stored in `$callback` (`['C', 'm']`) passes the
  array as one argument. Use `call_user_func_array()` or `C::m(...$args)`.

## echo

`echo` is a PHP language construct statement. It writes each operand to stdout
using PHP scalar output rules and accepts PHP-compatible comma-separated
operands:

```php
<?php
echo "Hello", ", ", "World!\n";
```

## print

`print` is a PHP language construct expression. It writes its operand to stdout
using the same scalar output rules as `echo`, then returns `1`.

```php
<?php
$ok = print "ready\n";
echo $ok;             // 1

echo print "nested";  // prints "nested1"
```

As in PHP, `print` can also stand alone as a statement:

```php
<?php
print "hello\n";
```
