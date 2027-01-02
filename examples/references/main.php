<?php

// References: aliasing storage so two names share one value.
//
// A reference (`$x = &<source>`) makes the target an alias of the source. Writing
// through either name is observed through the other. elephc supports aliasing plain
// variables, object properties, and the results of by-reference function/method returns.

// --- Aliasing a plain variable ---
$a = 1;
$b = &$a;
$b = 5;            // writes through to $a
echo $a, "\n";     // 5

// --- Aliasing an object property (write-through both ways) ---
class Counter
{
    public int $value = 0;
}

$counter = new Counter();
$ref = &$counter->value;
$ref = 10;                 // updates the property through the alias
echo $counter->value, "\n"; // 10
$counter->value = 42;       // updates the alias through the property
echo $ref, "\n";            // 42

// --- A reference into an array property ---
class Bag
{
    public array $items = [];
}

$bag = new Bag();
$items = &$bag->items;
$items[] = "apple";
$items[] = "banana";
echo implode(", ", $bag->items), "\n"; // apple, banana

// --- By-reference function return, captured with `$x = &f()` ---
function &firstSlot(Counter $c)
{
    return $c->value; // returns a reference to the property
}

$slot = &firstSlot($counter);
$slot = 99;
echo $counter->value, "\n"; // 99

// --- By-reference method return ---
class Registry
{
    public array $entries = [];

    public function &all()
    {
        return $this->entries;
    }
}

$registry = new Registry();
$entries = &$registry->all();
$entries[] = "first";
$entries[] = "second";
echo implode(", ", $registry->entries), "\n"; // first, second

// --- A by-reference closure bound to an object, capturing a reference to its property ---
// (the shape Symfony's Kernel uses to obtain and later clear a live reference)
class Container
{
    public array $services = [];
}

$container = new Container();
$services = &Closure::bind(fn &() => $this->services, $container, $container)();
$services[] = "logger";
echo implode(", ", $container->services), "\n"; // logger
$services = [];                                  // clears through the reference
echo count($container->services), "\n";          // 0

// --- The bound closure can also be stored and called later ---
$accessor = Closure::bind(fn &() => $this->services, $container, $container);
$later = &$accessor();
$later[] = "router";
echo implode(", ", $container->services), "\n"; // router

// --- A reference to a string property (any scalar type works) ---
class Label
{
    public string $text = "draft";
}

$label = new Label();
$text = &$label->text;
$text = "final";                 // writes through to the property
echo $label->text, "\n";         // final

// Serialization reads the property value through its reference cell.
echo json_encode($label), "\n";  // {"text":"final"}

// Unsetting the property detaches it from an alias that remains usable.
unset($label->text);
$text = "detached";
$label->text = "recreated";
echo $text, ":", $label->text, "\n"; // detached:recreated

// --- Reassigning an array reference to a typed literal keeps it readable ---
$bag = new Bag();
$entries = &$bag->items;
$entries = [10, 20, 30];         // elements are boxed to match the property
echo implode(", ", $bag->items), "\n"; // 10, 20, 30

// --- Aliasing an indexed-array element (write-through both ways) ---
$nums = [1, 2, 3];
$second = &$nums[1];             // $second aliases the array's element 1
$second = 99;                    // writes through to the array
echo implode(", ", $nums), "\n"; // 1, 99, 3
$nums[1] = 42;                   // writes through to the alias
echo $second, "\n";              // 42

// --- Aliasing a string array element ---
$words = ["hello", "world"];
$first = &$words[0];
$first = "HEY";
echo $words[0], "\n";            // HEY

// --- Appending a reference into an array (`$arr[] = &$var`) ---
// The appended element joins the variable's reference set: writing through either
// side is observed through the other.
$arguments = [];
$positions = [3, 1, 2];
$arguments[] = &$positions;     // appends an alias of $positions
$positions[0] = 9;              // visible through the appended element
var_dump($arguments[0][0]);     // int(9)
$arguments[0][1] = 7;            // visible through the original variable
var_dump($positions[1]);        // int(7)

// Native and eval reference parameters share a declared Mixed static property.
class SharedRequestState
{
    public static mixed $status = "draft";
}
$sharedStatus = &SharedRequestState::$status;
eval('function updateSharedStatus(&$status) { $status = "published"; } updateSharedStatus(SharedRequestState::$status);');
echo $sharedStatus, "\n"; // published

// --- A static local is a reference to storage that outlives the call ---
function nextTicket(): int
{
    static $last = 100;
    $counter = &$last;
    $counter++;                  // writes through to the static
    unset($last);                // detaches the name only
    return $counter;
}
echo nextTicket(), ", ", nextTicket(), "\n"; // 101, 102
