<?php

// Anonymous functions (closures) and arrow functions

// Basic anonymous function assigned to a variable
$double = function($x) { return $x * 2; };
echo "double(5) = ";
echo $double(5);
echo "\n";

// Arrow function (shorthand syntax)
$triple = fn($x) => $x * 3;
echo "triple(4) = ";
echo $triple(4);
echo "\n";

// Multi-parameter closure
$add = function($a, $b) { return $a + $b; };
echo "add(3, 7) = ";
echo $add(3, 7);
echo "\n";

// Arrow function with expression body
$square_plus_one = fn(int $x): int => $x * $x + 1;
echo "square_plus_one(5) = ";
echo $square_plus_one(5);
echo "\n";

// Closures as callbacks to array_map
$values = [1, 2, 3, 4];
$doubled = array_map(fn($x) => $x * 2, $values);
echo "doubled: ";
echo $doubled[0];
echo " ";
echo $doubled[1];
echo " ";
echo $doubled[2];
echo " ";
echo $doubled[3];
echo "\n";

// Closures as callbacks to array_filter
$numbers = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
$evens = array_filter($numbers, fn($n) => $n % 2 == 0);
echo "Even count: ";
echo count($evens);
echo "\n";

// Closures with array_reduce
$sum = array_reduce([1, 2, 3, 4, 5], function($carry, $item) {
    return $carry + $item;
}, 0);
echo "Sum of 1..5 = ";
echo $sum;
echo "\n";

// Closures capturing variables with use()
$factor = 3;
$multiply = function(int $x) use ($factor): int {
    return $x * $factor;
};
echo "multiply(5) with factor=3: ";
echo $multiply(5);
echo "\n";

// Capturing by reference for recursive anonymous functions
$factorial = null;
$factorial = function($n) use (&$factorial) {
    return $n <= 1 ? 1 : $n * $factorial($n - 1);
};
echo "factorial(5) = ";
echo $factorial(5);
echo "\n";

// Captured closures as callback values
$scaled = array_map($multiply, [2, 4, 6]);
echo "scaled values: ";
foreach ($scaled as $value) {
    echo $value;
    echo " ";
}
echo "\n";

// Multiple captures
$prefix = "Result";
$suffix = "!";
$format = function($val) use ($prefix, $suffix) {
    return $prefix . ": " . $val . $suffix;
};
echo $format("42");
echo "\n";

// Closures defined in an instance method auto-bind $this (no use($this) needed).
// The closure sees the live object, so mutations through $this persist.
class Tally {
    private int $total = 0;

    public function adder(): callable {
        return function (int $n): int {
            $this->total += $n;     // mutates the live object
            return $this->total;
        };
    }

    public function reporter(): callable {
        return fn (): string => "total=" . $this->total;  // arrow binds $this too
    }
}

$tally = new Tally();
$add = $tally->adder();
echo "running total: ";
echo $add(5);
echo " ";
echo $add(3);
echo "\n";
echo ($tally->reporter())();
echo "\n";

// A closure's bound $this can be rebound to another object with bindTo /
// Closure::bind, producing a new closure and leaving the original untouched.
class Box {
    public int $value;
    public function __construct(int $value) { $this->value = $value; }
    public function reader(): callable {
        return function (): int { return $this->value; };
    }
}

$first = new Box(10);
$second = new Box(20);
$read = $first->reader();
$rebound = $read->bindTo($second);
echo "rebound: ";
echo $read();      // 10 — original
echo " ";
echo $rebound();   // 20 — rebound to $second
echo "\n";

// call() binds $this and invokes the closure in one step.
echo "call: ";
echo $read->call($second);   // 20 — bound to $second for this call only
echo "\n";

// Callbacks returned inside a PHP array remain directly invokable after extraction.
function greetingCallbacks(string $prefix): array {
    return [function(string $name) use ($prefix): string { return $prefix . $name; }];
}
$greetings = greetingCallbacks("Hello, ");
$greet = $greetings[0];
unset($greetings);
echo $greet("Elephc"), "\n";

// A copied callback keeps its captures alive after its owning object is released.
class DeferredGreeting {
    public $callback;

    public function __construct(string $name) {
        $this->callback = static fn(): string => "Welcome, " . $name;
    }
}
$deferred = new DeferredGreeting("Elephc");
$savedGreeting = $deferred->callback;
unset($deferred);
echo $savedGreeting(), "\n";
unset($savedGreeting);

// A captured counter can be reset for each batch without replacing its shared reference cell.
for ($batch = 0; $batch < 3; $batch++) {
    $processed = 0;
    $record = function() use (&$processed): void { $processed++; };
    $record();
    $record();
    echo "Batch ", $batch, ": ", $processed, "\n";
    unset($record);
}
unset($processed);

// Repeated scalar calls keep the captured value from closure creation.
$offset = 3;
$step = function($value) use ($offset) { return $value + $offset; };
$offset = 100;
$loopTotal = 0;
$sample = 5;
for ($index = 0; $index < 4; $index++) {
    $loopTotal += $step($sample);
}
echo "Loop total with captured offset=3: ", $loopTotal, "\n";

// Arguments can change type between loop iterations.
$increment = function($value) { return $value + 1; };
$sample = 10;
$last = 0;
for ($index = 0; $index < 2; $index++) {
    $last = $increment($sample);
    $sample = 1.5;
}
echo "Last increment after changing to float: ", $last, "\n";

// A known closure can be called with the loop counter. The counter and the
// accumulator may be boxed after integer overflow; the call still uses them
// as numbers.
$incrementCounter = function ($x) { return $x + 1; };
$counterTotal = 0;
for ($index = 0; $index < 4; $index++) {
    $counterTotal += $incrementCounter($index);
}
echo "Counter total: ", (int) $counterTotal, "\n";

// Normalize a callback to a Closure before saving it for later invocation.
function wrapCallback(callable $method): Closure {
    return $method(...);
}
$wrappedDouble = wrapCallback($double);
echo "Wrapped double(21): ", $wrappedDouble(21), "\n";

// Only a closure passes a `Closure` type: a callable name in an untyped value is
// refused at run time.
function runHook(Closure $hook): string {
    return $hook("ready");
}
foreach ([strtoupper(...), "strtoupper"] as $hook) {
    try {
        echo "Hook: ", runHook($hook), "\n";
    } catch (TypeError $e) {
        echo explode(", called in", $e->getMessage())[0], "\n";
    }
}
