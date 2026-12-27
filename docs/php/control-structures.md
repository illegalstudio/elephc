---
title: "Control Structures"
description: "if/else, while, for, foreach, switch, match, try/catch, and more."
sidebar:
  order: 3
---

## declare

`declare(strict_types=1);` switches the file to PHP's strict parameter binding.
Like PHP, the directive is scoped to the **physical file it appears in**: it does
not propagate into files that file includes, it does not reach back into the file
that included it, and it is the file containing the *call site* — not the file
declaring the callee — that decides which rules apply.

Under the directive, a declared scalar parameter accepts only an argument of
exactly that type, plus PHP's one surviving widening of `int` into a declared
`float`. Every other conversion PHP performs in coercive mode is a compile error
naming the `TypeError` PHP would throw — see
[Types → Strict types](./types.md#strict-types) for the full table and the
surfaces the directive does and does not reach, and
[Types → Parameter type coercion](./types.md#parameter-type-coercion) for what a
file without the directive accepts.

`declare(strict_types=0);` is the explicit spelling of PHP's default and changes
nothing.

The `ticks` directive works as in PHP (see [Ticks](#ticks) below); the
`encoding` directive is accepted and ignored.
Directive values must be PHP literals; `strict_types` must be the first
statement, use the statement form, and have the integer value `0` or `1`.

```php
<?php

declare(strict_types=1);

function takesInt(int $i) { return $i; }

echo takesInt(42);        // 42
echo takesInt((int) "7"); // 7   — an explicit cast is always fine
// echo takesInt(true);   // compile error: must be of type int, bool given
```

The block form runs its body in the enclosing scope:

```php
<?php

declare(ticks=1) {
    echo "ok";
}
```

PHP's single-statement and alternative block forms are also accepted:

```php
<?php

declare(ticks=1) echo "single statement";

declare(ticks=1):
    echo "alternative syntax";
enddeclare;
```

### Ticks

`declare(ticks=N)` makes the statements after it tickable: every N tickable
statements, the program runs the functions registered with
[`register_tick_function()`](./system-and-io.md), in registration order. The
statement form applies to the rest of the file, also past the end of the function
it is written in; the block form applies to its body only; `ticks=0` turns ticks
off. Ticks follow where code is written, not where it runs: a function declared
outside ticking code does not tick when ticking code calls it, and an included
file or an `eval()` fragment starts with ticks off. All `ticks` values share one
statement counter, as in PHP. A string value converts like PHP's integer
conversion (`"2"` is 2). As in php-src, any nonzero value turns ticks on and the
interval is that value narrowed to 32 bits, so `ticks=4294967296` ticks after
every statement.

Which statements tick follows php-src exactly: every statement except labels, `;`,
standalone `{ }` blocks, `use` and `namespace`, and the function and class
declarations of the file or namespace scope. `echo`, `global`, `static` and
`unset()` lists tick once per item. A statement whose generated code already ends
with a tick gets none of its own, which is why `if (false) { echo 1; }` ticks
nothing and an `if` whose branch ran ticks once. Loops and `try`/`finally` always
tick; `for` clauses never do, though a closure written in one ticks like any other.
A repeated `declare(ticks=N);` ticks only where nothing has run yet: right after
ticks were off, or as the first statement of a function, method or closure body.

```php
<?php

function profile(string $label): void { echo "[{$label}]"; }

register_tick_function('profile', 'tick');

declare(ticks=2) {
    $a = 1;
    $b = 2;   // [tick]
    $c = 3;
    $d = 4;   // [tick]
}
```

A tick also dispatches pending [PCNTL](./pcntl.md) signals before the tick
functions run, as PHP does. Tick functions run in methods, closures, generators
and shutdown functions. A tick function whose own statements tick does not run
again until it returns, and an exception it throws skips the rest of the list and
reaches the statement that ticked. The objects that only the list keeps alive, as
a callback's receiver or an extra argument, are destructed when the script ends,
after its own variables. `eval()` fragments reject
`declare(ticks=N)`, and the tick functions cannot be registered from them.

## if / elseif / else

```php
<?php
if ($x > 0) {
    echo "positive";
} elseif ($x < 0) {
    echo "negative";
} else {
    echo "zero";
}
```

PHP's alternative `if ($x): … elseif … else: … endif;` form is also accepted —
see [Alternative syntax](#alternative-syntax).

## while

```php
<?php
$i = 0;
while ($i < 10) {
    echo $i;
    $i++;
}
```

## do...while

```php
<?php
$i = 0;
do {
    $i++;
} while ($i < 10);
```

## for

```php
<?php
for ($i = 0; $i < 10; $i++) {
    echo $i;
}
```

The **init** and **update** clauses take any PHP expression, not just an assignment or an
increment — an array push, an indexed or property assignment, a call — and either may be a
comma-separated list, which PHP evaluates left to right:

```php
<?php
$squares = [];
for ($i = 0, $limit = 4; $i < $limit; $i++, $squares[] = $i * $i) {
    // ...
}

$box = new Box();
for ($i = 0; $i < 4; $box->total = $i) {
    $i++;
}
```

A comma inside a call's argument list, an array literal or a closure body is **not** a clause
separator, so `for ($i = max(0, 1); …)` and a closure with its own `;` both parse as one
member:

```php
<?php
for ($fmt = function (int $n): string { return "#$n"; }, $i = 0; $i < 3; $i++) {
    echo $fmt($i);
}
```

`throw` counts as an expression here, as it does everywhere in PHP 8, so either clause
accepts it:

```php
<?php
for (throw new LogicException("unreachable"); false; ) {
}

for ($i = 0; $i < 3; throw new RuntimeException("one pass only")) {
    echo $i;
}
```

Three limits, the first two matching PHP:

- The clauses accept **expressions only**. `for (echo "x"; …)` is a parse error, as it is in
  PHP; so is a named declaration (`function f() {}`), which PHP rejects because it reads
  `function` in that position as the start of a closure.
- The **condition** clause does not yet accept a comma-separated list. PHP evaluates every
  expression there and uses the last one's value, but elephc has no sequence expression to
  hold the list and the condition re-runs each iteration, so it reports a diagnostic naming
  the limitation rather than mis-parsing.
- `include` / `require` **are** expressions and PHP does run them in a clause, but elephc
  rejects them there: include resolution expands a value-include by rewriting the surrounding
  statement *list*, which a clause is not. Move it above the loop. An include inside a
  **closure** in a clause is fine — it runs when the closure is called, not while the clause
  is evaluated.

## foreach

```php
<?php
$arr = [1, 2, 3];
foreach ($arr as $value) {
    echo $value . "\n";
}

// With key binding (indexed arrays)
foreach ($arr as $i => $value) {
    echo "$i: $value\n";
}

// With key binding (associative arrays)
$map = ["name" => "Alice", "age" => "30"];
foreach ($map as $key => $value) {
    echo "$key = $value\n";
}

// By-reference value binding mutates the source array element.
$nums = [1, 2, 3];
foreach ($nums as &$value) {
    $value *= 2;
}
```

The value target can also be a destructuring pattern, in either spelling, with or
without a key:

```php
$points = [[1, 2], [3, 4]];
foreach ($points as [$x, $y]) {
    echo "$x,$y\n";
}
foreach ($points as list($x, $y)) { /* same thing */ }
foreach ($points as $i => [$x, $y]) {
    echo "$i: $x,$y\n";
}

// Keyed, skipped, and nested patterns work exactly as they do in an assignment.
$rows = [["name" => "Ada", "role" => "admin"]];
foreach ($rows as ["name" => $name, "role" => $role]) {
    echo "$name is $role\n";
}
foreach ([[1, 2, 3]] as [, $second]) { echo $second; }
foreach ([[1, [2, 3]]] as [$a, [$b, $c]]) { echo $a, $b, $c; }
```

A destructuring pattern binds one element per iteration and then unpacks it, so it
follows the rules in [Array destructuring](./arrays.md): keyed and unkeyed entries
cannot be mixed, and an empty pattern (`foreach ($x as [])`) is an error. The `&`
reference marker applies to a variable target, never to a whole pattern, so
`foreach ($x as &[$a, $b])` is rejected.

An object that is not `Traversable` is iterated over the properties visible from the
calling scope, as in php: every property inside the class, only the public ones outside
it, plus the dynamic properties of a `stdClass` (for example a `json_decode()` result).
A by-reference loop writes through to a `stdClass` or an `object`-typed value. Over a value
statically typed as a named class, declared properties live in fixed typed slots that a
reference cannot alias, so the loop walks the visible properties (the `get_object_vars()`
projection of the loop's scope: `private` and `protected` ones only inside the class, dynamic
ones included) by reference and writes every changed value back to the object when its
iteration ends, including through `continue`, `break`, `return` and an exception. The write goes
through the ordinary property assignment, so a typed property coerces a numeric string or throws
`TypeError`, and a read of the property inside the body sees the value of the previous
iteration's end rather than the reference's current one. A by-reference loop over an untyped or
`mixed` value that holds an object other than a `stdClass` still stops with a fatal error at
run time.

Use `foreach ($arr as $key => &$value)` when both the key and a mutable
element reference are needed. The key itself cannot be bound by reference.

The source of a by-reference loop can be any array the program can name, and the
writes land in it: a local, an array element (`$a[0]`), an object property, a
property reached through a runtime name (`$o->$n`), through an object held in an
array element (`$arr[0]->x`), or through a call result (`$o->get()->x`). The loop
holds whatever storage it is iterating for as long as it runs, so replacing the
receiver inside the body does not disturb it. A receiver that turns out to be
`null` — `$arr[5]->x` on a shorter array — raises PHP's
`Attempt to modify property "x" on null` `Error`, because a by-reference source is
a write target rather than a read.

By-reference value binding is currently supported only for array sources;
`foreach ($iterator as &$value)` over `Iterator`, `IteratorAggregate`, or
`iterable`-typed values is rejected at compile time. Use an array source or
iterate by value when consuming Traversable objects.

Untyped, `mixed`, and union-typed sources are dispatched at runtime. If the
runtime value is an indexed or associative array, both by-value and by-reference
value binding are supported. If the runtime value is an `Iterator` or
`IteratorAggregate`, it is iterated by value; by-reference value binding over
Traversable objects is rejected. Non-iterable runtime values produce a fatal
diagnostic.

`foreach` also accepts any object that implements the built-in `Iterator`
interface (`current`, `key`, `next`, `valid`, `rewind`) or the
`IteratorAggregate` interface (`getIterator(): Traversable`):

```php
<?php
class Range implements Iterator {
    private int $current;
    private int $end;
    public function __construct(int $start, int $end) {
        $this->current = $start;
        $this->end = $end;
    }
    public function rewind(): void {}
    public function valid(): bool { return $this->current < $this->end; }
    public function current(): mixed { return $this->current; }
    public function key(): mixed { return $this->current; }
    public function next(): void { $this->current = $this->current + 1; }
}

foreach (new Range(0, 5) as $i) {
    echo $i;
}
```

The loop calls `rewind()` once, then on each iteration: `valid()` to test
continuation, `current()` and `key()` to bind the loop variables, and
`next()` after the body. Method dispatch uses class vtables for concrete
iterator classes and interface metadata for `Iterator`/`IteratorAggregate`
typed values. The `iterable` pseudo-type accepts arrays and these Traversable
objects.

## break / continue

```php
<?php
for ($i = 0; $i < 100; $i++) {
    if ($i == 5) { break; }
    if ($i % 2 == 0) { continue; }
    echo $i . " ";
}
// Output: 1 3
```

Multi-level exits are supported with positive integer literal depths:

```php
<?php
for ($row = 0; $row < 3; $row++) {
    for ($col = 0; $col < 3; $col++) {
        if ($row == 1 && $col == 1) {
            break 2;       // leaves both loops
        }
    }
}
```

The level counts enclosing loops and `switch` statements, matching PHP. `break;`
and `continue;` are equivalent to `break 1;` and `continue 1;`.
Inside a `finally` block, `break` and `continue` may only target loops or
switches created inside that same `finally`; jumping out of `finally` is
rejected, matching PHP.

## switch / case / default

Standard PHP switch with fall-through semantics. Use `break` to prevent fall-through.
Case labels use loose equality (`==`): `true` matches `case 2`, while an array
does not match an integer label, including when passed through `iterable`.

```php
<?php
$x = 2;
switch ($x) {
    case 1:
        echo "one";
        break;
    case 2:
        echo "two";
        break;
    default:
        echo "other";
        break;
}
```

Fall-through example:

```php
<?php
$x = 1;
switch ($x) {
    case 1:
    case 2:
        echo "one or two";
        break;
    default:
        echo "other";
}
```

## Alternative syntax

`if`, `while`, `for`, `foreach`, and `switch` all accept PHP's alternative
syntax: a `:` opens the body instead of `{`, and a matching `endif;`,
`endwhile;`, `endfor;`, `endforeach;`, or `endswitch;` closes it. (`declare`
uses the same shape with `enddeclare;` — see above.)

```php
<?php
if ($x > 0):
    echo "positive";
elseif ($x < 0):
    echo "negative";
else:
    echo "zero";
endif;

while ($i < 3):
    $i++;
endwhile;

for ($i = 0; $i < 3; $i++):
    echo $i;
endfor;

foreach ([1, 2, 3] as $value):
    echo $value;
endforeach;

switch ($x):
    case 1:
        echo "one";
        break;
    default:
        echo "other";
endswitch;
```

The two forms are exactly equivalent — the alternative body compiles to the same
code as the braced one — and they nest freely in either direction, so an
alternative `if` can sit inside a braced `foreach` and vice versa.

Two rules match PHP:

- **One style per `if` chain.** Every branch of a given `if` must use the same
  form. `if ($x) { ... } else: ... endif;` is rejected, as is
  `if ($x): ... else { ... } endif;`. Note that this means `else if` (two words)
  cannot be used in an alternative chain — write `elseif`.
- **The terminator needs its semicolon.** `endif`, `endwhile`, `endfor`,
  `endforeach`, and `endswitch` are each followed by `;`.

The alternative forms can wrap inline HTML exactly as in PHP, so they work as a
templating feature as well as a readability choice.

## Inline HTML and close tags

Text outside a PHP block is emitted verbatim, and `?>` ends the current PHP block
and returns to that inline output. `<?= $value ?>` is shorthand for
`<?php echo $value; ?>`. Closing a block also terminates the preceding statement,
so `echo "x" ?>tail` needs no semicolon before the tag.

```php
<?php if ($show): ?>
  <p><?= htmlspecialchars($name) ?></p>
<?php endif; ?>
```

A file still has to begin with `<?php` in this release; a template whose first
bytes are HTML is rejected. Includes and autoloaded files follow the same rule.

## goto

`goto` jumps to a label in the same function, method, closure, or file. A label
is a name followed by a colon at statement position.

```php
<?php
function fetch(string $url): string {
    $attempt = 0;
    retry:
    try {
        $attempt++;
        return download($url);
    } catch (RuntimeException $e) {
        if ($attempt < 3) goto retry;
        throw $e;
    }
}

foreach ($rows as $row) {
    foreach ($row as $cell) {
        if ($cell === $needle) goto found;
    }
}
echo "not found";
goto done;
found:
echo "found";
done:
```

The rules are PHP's, with PHP's diagnostics:

- The label must be in the same function or file. A function, method, or
  closure body is a scope of its own, and so is each included file:
  `'goto' to undefined label 'name'`. The braced `namespace` blocks of a file
  share the file's scope.
- A label name can be declared once per scope, whether or not a `goto` targets
  it: `Label 'name' already defined`. Label names are case-sensitive; the
  keyword itself is not.
- A jump cannot enter a loop or a `switch` from outside it:
  `'goto' into loop or switch statement is disallowed`. Jumping out of them is
  fine, and so is a jump between two points of the same loop body or `case`.
- A jump cannot enter or leave a `finally` block:
  `jump into a finally block is disallowed`,
  `jump out of a finally block is disallowed`. A jump whose label is in the same
  `finally` block is allowed.

Leaving a `try` block with `goto` runs its `finally` block first, as `break` and
`return` do, and leaving a `foreach` releases its iterator. A `finally` block
that throws on the way cancels the jump, and execution continues from the
`catch` that handles the exception. A jump may land
inside an `if`/`elseif`/`else` branch or inside a `try` body. The branch
condition is not evaluated, and a `try` body entered this way is still covered
by its `catch` and `finally` clauses. A variable whose assignment the jump
skipped keeps the value it had before.

A few shapes that PHP accepts are refused at compile time:

- a jump into a `catch` block from outside that block;
- a jump from one `case` of a `switch` to a label in another `case` of the same
  `switch`;
- a jump from one braced `namespace` block of a file to another;
- a jump that skips or repeats a `namespace`, `use` or top-level `const`
  declaration, that is, one written between the `goto` and its label. A
  `namespace` or `use` applies to the code written after it, and PHP defines a
  `const` only when its statement runs, while elephc binds constants at compile
  time; elephc refuses the jump instead of binding the name on every path.

Move the label out of the `catch` block or the `switch`, or the declaration out
of the range the jump covers, to keep the same flow. A declaration written
between two jumps that do not overlap is fine.

A top-level function or class declared between a `goto` and its label stays
declared: elephc registers the top-level functions and classes of a file for
the whole program, with or without a `goto`. A declaration inside a conditional
or inside another function is not one of those, and a jump does not change that
either. PHP agrees for top-level functions and for the classes it binds early.
Other declarations exist in PHP only once their statement has run, so a jump
over one leaves it undeclared there: for example an enum, a class that
implements an interface, uses a trait or extends a parent that is not bound
yet, an interface that extends another, or a trait that uses a trait.

`goto` is a reserved word, so it cannot be used as a function name. As in PHP,
it remains valid as a method or constant name (`$obj->goto()`).

A label may be named like a type (`int:`, `string:`, `mixed:`), as in PHP. In
compiled code a label cannot be named `true`, `false`, `null`, `self`, `parent`
or `enum`, which PHP and `eval()` accept.

### How it is compiled

elephc reads control flow from the statement tree: reachability, type
narrowing, constant propagation and code generation all work on `if`, loops and
`switch`, without a control-flow graph. Each file's jumps are therefore
rewritten into those statements right after parsing. The statements between the
first and the last one involved in a jump are wrapped in a loop; a `goto`
records which label it wants in a hidden local and restarts that loop, which
skips ahead to the label. Code outside that range is left as written.

A jump costs one store, one branch back, and a comparison per label it skips.
The hidden local is not a PHP variable: its name cannot be written in PHP
source and it does not appear in `get_defined_vars()`. See
[How elephc works](../internals/how-elephc-works.md#phase-4-conditional-compilation)
for the pass itself.

## match expression

PHP 8 style match. No fall-through, returns a value, uses strict comparison (`===`).

```php
<?php
$x = 2;
$result = match($x) {
    1 => "one",
    2 => "two",
    3 => "three",
    default => "other",
};
echo $result; // two
```

If no arm matches and there is no `default`, elephc aborts with a fatal runtime error.
That implicit path does not currently construct a catchable `UnhandledMatchError`;
the builtin class is available for explicit `new`, `throw`, `catch`, and `instanceof`
expressions.

Arms may produce values of different types (objects, arrays, strings, ints, `null`),
and an arm may be a `throw` expression. When the arm types are heterogeneous, the
result is stored as a boxed `mixed` value and each value-producing arm keeps its
own runtime type, matching PHP; a `null` arm keeps the merged result nullable, so
returning such a match from a function with an inferred return type preserves the
null.

## try / catch / finally / throw

```php
<?php
class DivisionByZeroException extends Exception {}

function divide($left, $right) {
    if ($right == 0) {
        throw new DivisionByZeroException();
    }
    return intdiv($left, $right);
}

try {
    echo divide(10, 2) . PHP_EOL;
    echo divide(10, 0) . PHP_EOL;
} catch (DivisionByZeroException $e) {
    echo "caught" . PHP_EOL;
} finally {
    echo "cleanup" . PHP_EOL;
}
```

Supported subset:

- built-in `Error` and `Exception` classes and the `Throwable` interface are available without declaring them
- `Error` and `Exception` provide `$message`, `$code`, `$previous`, `__construct($message = "", $code = 0, $previous = null)`, and the standard `Throwable` methods: `getMessage()`, `getCode()`, `getFile()`, `getLine()`, `getTrace()`, `getTraceAsString()`, `getPrevious()`, and `__toString()`
- the SPL exception hierarchy is built-in: `LogicException`, `BadFunctionCallException`, `BadMethodCallException`, `DomainException`, `InvalidArgumentException`, `LengthException`, `OutOfRangeException`, `RuntimeException`, `OutOfBoundsException`, `OverflowException`, `RangeException`, `UnderflowException`, `UnexpectedValueException`. Each is a marker subclass that inherits the constructor, `$message`, and the standard `Throwable` methods from `Exception`. Catch a specific type (`InvalidArgumentException`), an intermediate parent (`LogicException`), or the root (`Exception`/`Throwable`)
- the built-in `Error` hierarchy is available on the same terms, with PHP's exact parents:

  | class | extends |
  | --- | --- |
  | `Error` | implements `Throwable` |
  | `TypeError` | `Error` |
  | `ArgumentCountError` | `TypeError` |
  | `ValueError` | `Error` |
  | `ArithmeticError` | `Error` |
  | `DivisionByZeroError` | `ArithmeticError` |
  | `AssertionError` | `Error` |
  | `UnhandledMatchError` | `Error` |
  | `FiberError` | `Error` |

  Each is a marker subclass inheriting the constructor, `$message`, `$code`, `$previous`, and the standard `Throwable` methods from `Error`, exactly as the SPL exceptions inherit theirs from `Exception`. Catch matching walks the whole chain, so an `ArgumentCountError` is caught by `catch (ArgumentCountError)`, `catch (TypeError)`, `catch (Error)`, and `catch (Throwable)` — the first matching clause in source order wins. `Error` and `Exception` remain disjoint branches of `Throwable`: neither catches the other.
- `intdiv($a, 0)` raises a catchable `DivisionByZeroError` with PHP's `Division by zero` message. `intdiv(PHP_INT_MIN, -1)` raises the parent `ArithmeticError` with `Division of PHP_INT_MIN by -1 is not an integer`, matching PHP.

Divergences in the `Error` hierarchy:

- **Static rejection instead of a runtime `ArgumentCountError`/`TypeError`.** elephc is an AOT compiler: a call whose arity or argument types are provably wrong is a COMPILE error, not a runtime throw. `opcache_reset(1)` fails the build with `Function 'opcache_reset' expects 0 arguments, got 1`, where PHP 8.5 would compile it and throw `ArgumentCountError: opcache_reset() expects exactly 0 arguments, 1 given` when the line executes. The `catch (\ArgumentCountError $e)` clause itself compiles fine — only the statically provable error is reported earlier and more loudly. Wrap a genuinely dynamic call if you need the runtime behavior.
- `assert()` raises `AssertionError` with code `1` when an assertion fails under the default `zend.assertions=1` and `assert.exception=1`; the message is the description, or the source of the assertion. A compiled program reads no `php.ini`, so it starts from that default, as `php -n` does, and not from the `-1` of PHP's `php.ini-production`: build production binaries with `--ini zend.assertions=-1` to compile the assertions away. See [Assertions](system-and-io.md#assertions).
- `UnhandledMatchError` can be thrown and caught from userland, but an unmatched `match` arm is still a fatal terminator rather than a constructed, catchable `UnhandledMatchError` (see the `match` section above).
- `$a / 0` and `$a % 0` do NOT throw. `/` yields `INF` and `%` yields `0`, where PHP 8 raises `DivisionByZeroError` with `Division by zero` / `Modulo by zero`. Use `intdiv()` when you need the catchable error.
- An UNCAUGHT throwable prints PHP's full report on stdout and exits `255`: `Fatal error: Uncaught <Class>: <message> in <file>:<line>`, `Stack trace:`, one `#<n> <file>(<line>): <call>(<args>)` line per live frame (arguments formatted as in PHP: strings quoted and cut to 15 bytes plus `...`, `Array`, `Object(<Class>)`, `NULL`, floats with `.0`), the closing `#<n> {main}` and `  thrown in <file> on line <n>`. A previous exception is printed first, each outer one after a `Next ` separator, exactly as PHP does. The file and line are the CONSTRUCTION site, as in PHP: an exception built on line 2 and thrown on line 5 reports line 2. `getFile()` and `getLine()` return the same pair.
- The stack trace is recorded when the throwable is CREATED, as in PHP: a rethrow keeps it, and each exception of a `Next` chain has its own. `getTraceAsString()` returns it, and every string conversion of a throwable (`echo $e`, `"$e"`, `(string) $e`, a `Stringable` or `mixed` parameter, `$e->__toString()`) returns PHP's `<Class>: <message> in <file>:<line>`, `Stack trace:` and the trace, with previous exceptions first and `Next ` before each outer one. A `__toString()` declared by a subclass replaces that text everywhere. Differences from PHP:
  - `getTrace()` returns an empty array.
  - Frames of internal functions (`#0 [internal function]: ...`, `intdiv(1, 0)`) are not listed.
  - A parameter the caller left out is listed with its default value (`f(1)` for `f()`) when the program never uses `func_get_args()` or `debug_backtrace()`.
  - Variadic arguments are read from the parameter (`...$rest`): a function that changes it before the throwable is created lists the new contents, where PHP lists the original arguments.
  - A program that neither contains a `throw` nor converts a throwable to a string records only `#0 {main}`.
  - The uncaught report of a program that never converts a throwable to a string may miss the frame of a small function the optimizer inlined, or list a tail-recursive function once (`--no-ir-opt` keeps every frame).
  - A throwable created by code inside a run-time `eval()` has no known file and line, so its text leaves out ` in <file>:<line>`. Its class name and its own `__toString()` are the ones `eval()` declared, as in PHP, but an object that outlives the function whose body ran the `eval()` behaves as its closest compiled parent class.
  - The errors synthesized by a codegen guard (`intdiv($n, 0)`) keep their location-free one-line report.
- A throwable raised by a CODEGEN GUARD (`intdiv()` by zero, the `array_keys()` argument check) names its class and message and exits `255` like any other, but carries NO ` in <file>:<line>` suffix: it is synthesized by the compiler rather than by a user `new`, so there is no construction site to report. `getLine()` returns `0` for these. PHP does report the operation's own line here.
- The file reported for an uncaught throwable is the COMPILED SCRIPT's path. EIR spans carry a line and column but no filename, so code merged in from an `include` reports the including script's path rather than its own.
- Engine-only `Error` subclasses are NOT declared: `ParseError`, `CompileError`, `DateError`/`DateObjectError`/`DateRangeError`, `Random\RandomError`/`Random\BrokenRandomEngineError`, `Uri\UriError`, and `FFI\Exception`. They exist in PHP only to report failures elephc either resolves at compile time (a parse error) or does not implement, so declaring them would add a name that nothing can ever raise.
- `throw <expr>;` where `<expr>` has an object type implementing `Throwable`
- `throw <expr>` can also be used inside expressions such as `??` and ternaries
- `catch (ClassName $e)` and `catch (TypeA | TypeB $e)` for multi-catch
- `catch (Exception)`, `catch (Error)`, or another throwable type without binding the exception variable; the exception is released before the `catch` body runs, as in PHP
- catch types must extend or implement `Throwable`
- user classes cannot implement `Throwable` directly; extend `Exception` or `Error` instead, or implement a user interface that extends `Throwable` from one of those subclasses
- multiple `catch` clauses
- `try { ... } finally { ... }`
- `return`, `break`, and `continue` run enclosing `finally` blocks before leaving
- `break` and `continue` written inside a `finally` block cannot target an outer loop or `switch`
