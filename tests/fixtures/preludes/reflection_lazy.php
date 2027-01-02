<?php
/* The PHP form of src/reflection_prelude/lazy/build.rs, which a unit test compares with it. */

/* The state of a lazy object. It sits in the object's own property hash, so it dies with it. */
final class __ElephcLazyState
{
    /* The rows of each class asked about so far, by class id. */
    public static array $rows = [];
    public mixed $initializer = null;
    public bool $proxy = false;
    public int $options = 0;
    /* The rows that are no longer lazy although the object still is, by row number. */
    public array $skipped = [];
}

/* Bodies for these three come from the compiler: see the helpers of the same names. */
function __elephc_refl_op_lazy_word(int $address, int $value, int $mode): int { return 0; }
function __elephc_refl_op_lazy_part(mixed $a, mixed $b, int $selector): mixed { return null; }
function __elephc_refl_op_blank(string $class): mixed { return null; }

/* The address of an object. */
function __elephc_lazy_address(mixed $object): int
{
    return (int) __elephc_refl_op_lazy_part($object, null, 0);
}

/* The bits of an object's kind word: 8192 lazy, 16384 no destructor to call, 32768 proxy. 4096 is
 * an object whose initializer runs or, beside the lazy bit, an initialized proxy. */
function __elephc_lazy_bits(int $address): int
{
    return __elephc_refl_op_lazy_word($address - 8, 0, 0) & 61440;
}

/* Whether another object holds the properties of this one: it is an initialized proxy. */
function __elephc_lazy_delegates(int $address): bool
{
    return (__elephc_lazy_bits($address) & 12288) === 12288;
}

/* Clears some of those bits, then sets others. */
function __elephc_lazy_mark(int $address, int $clear, int $set): void
{
    $word = __elephc_refl_op_lazy_word($address - 8, 0, 0);
    __elephc_refl_op_lazy_word($address - 8, ($word & (-1 ^ $clear)) | $set, 1);
}

/* The address of the slot that holds an object's property hash. */
function __elephc_lazy_slot(int $address): int
{
    return $address + __elephc_refl_op_lazy_word(__elephc_refl_op_lazy_word($address, 0, 0), 0, 3);
}

/* The declared instance properties of a class: mangled name, offset and flags of each. */
function __elephc_lazy_rows(int $id): mixed
{
    if (isset(__ElephcLazyState::$rows[$id])) {
        return __ElephcLazyState::$rows[$id];
    }
    $rows = [];
    $table = __elephc_refl_op_lazy_word($id, 0, 2);
    $count = __elephc_refl_op_lazy_word($table, 0, 0);
    for ($i = 0; $i < $count; $i++) {
        $row = $table + 8 + 32 * $i;
        $name = (string) __elephc_refl_op_lazy_part(
            __elephc_refl_op_lazy_word($row, 0, 0),
            __elephc_refl_op_lazy_word($row + 8, 0, 0),
            2
        );
        $rows[$i] = [$name, __elephc_refl_op_lazy_word($row + 16, 0, 0), __elephc_refl_op_lazy_word($row + 24, 0, 0)];
    }
    __ElephcLazyState::$rows[$id] = $rows;
    return $rows;
}

/* Whether the slot of a row holds no value. */
function __elephc_lazy_undef(int $address, int $offset, int $flags): bool
{
    $slot = ($flags & 256) ? __elephc_refl_op_lazy_word($address + $offset, 0, 0) : $address + $offset + 8;
    return __elephc_refl_op_lazy_word($slot, 0, 0) === 9223372036854775805;
}

/* Exchanges one word of two objects. */
function __elephc_lazy_swap(int $a, int $b): void
{
    $word = __elephc_refl_op_lazy_word($a, 0, 0);
    __elephc_refl_op_lazy_word($a, __elephc_refl_op_lazy_word($b, 0, 0), 1);
    __elephc_refl_op_lazy_word($b, $word, 1);
}

/* Gives the rows that are still lazy their default values. */
function __elephc_lazy_fill(mixed $object, int $address, mixed $skipped): void
{
    $defaults = __elephc_refl_op_alloc(get_class($object));
    $from = __elephc_lazy_address($defaults);
    __elephc_lazy_mark($from, 0, 16384);
    foreach (__elephc_lazy_rows(__elephc_refl_op_lazy_word($address, 0, 0)) as $i => $row) {
        if (!isset($skipped[$i]) && __elephc_lazy_undef($address, $row[1], $row[2])) {
            __elephc_lazy_swap($address + $row[1], $from + $row[1]);
            __elephc_lazy_swap($address + $row[1] + 8, $from + $row[1] + 8);
        }
    }
}

/* Takes the values of the rows not in $kept away, and every dynamic property. */
function __elephc_lazy_strip(mixed $object, int $address, mixed $kept): void
{
    $blank = __elephc_refl_op_blank(get_class($object));
    $to = __elephc_lazy_address($blank);
    __elephc_lazy_mark($to, 0, 16384);
    foreach (__elephc_lazy_rows(__elephc_refl_op_lazy_word($address, 0, 0)) as $i => $row) {
        if (!isset($kept[$i]) && !__elephc_lazy_undef($address, $row[1], $row[2])) {
            __elephc_lazy_swap($address + $row[1], $to + $row[1]);
            __elephc_lazy_swap($address + $row[1] + 8, $to + $row[1] + 8);
        }
    }
    __elephc_lazy_swap(__elephc_lazy_slot($address), __elephc_lazy_slot($to));
}

/* The record of the class that declares a row, and the number of the property in it. */
function __elephc_lazy_entry(mixed $class, string $name): array
{
    if ($name[0] !== "\0") {
        $entry = __elephc_refl_properties($class)[$name];
        return [__elephc_refl_class($entry[0]), $entry[1]];
    }
    $end = (int) strpos($name, "\0", 1);
    $owner = substr($name, 1, $end - 1);
    $name = substr($name, $end + 1);
    if ($owner === "*") {
        $entry = __elephc_refl_properties($class)[$name];
        return [__elephc_refl_class($entry[0]), $entry[1]];
    }
    $class = __elephc_refl_class($owner);
    foreach ($class["p"] as $i => $p) {
        if ($p["n"] === $name) {
            return [$class, $i];
        }
    }
    return [$class, -1];
}

/* The number of the row a declared property has in an object of class $id, or -1. */
function __elephc_lazy_row_of(int $id, mixed $class, mixed $p): int
{
    $name = $p["n"];
    if ($p["flags"] & 4) {
        $name = "\0" . $class["n"] . "\0" . $name;
    } elseif ($p["flags"] & 2) {
        $name = "\0*\0" . $name;
    }
    foreach (__elephc_lazy_rows($id) as $i => $row) {
        if ($row[0] === $name) {
            return $i;
        }
    }
    return -1;
}

/* Whether a row belongs to a property without storage, which is never lazy. */
function __elephc_lazy_virtual(mixed $class, string $name): bool
{
    $entry = __elephc_lazy_entry($class, $name);
    return $entry[1] >= 0 && ($entry[0]["p"][$entry[1]]["flags"] & 512) !== 0;
}

/* How many rows an initializer still has to fill. */
function __elephc_lazy_left(mixed $object, int $address, mixed $skipped): int
{
    $left = 0;
    $class = __elephc_refl_class(get_class($object));
    foreach (__elephc_lazy_rows(__elephc_refl_op_lazy_word($address, 0, 0)) as $i => $row) {
        if (!isset($skipped[$i]) && !__elephc_lazy_virtual($class, $row[0])) {
            $left++;
        }
    }
    return $left;
}

/* Runs the initializer of a ghost, or puts the object back as it was when that fails. */
function __elephc_lazy_init_ghost(mixed $object, int $address, mixed $state): void
{
    $slot = __elephc_lazy_slot($address);
    $class = __elephc_refl_class(get_class($object));
    $rows = __elephc_lazy_rows(__elephc_refl_op_lazy_word($address, 0, 0));
    $saved = [];
    foreach ($state->skipped as $i => $_) {
        if (!__elephc_lazy_undef($address, $rows[$i][1], $rows[$i][2])) {
            $entry = __elephc_lazy_entry($class, $rows[$i][0]);
            $saved[] = [$entry[0]["id"], -1 - $entry[1], $entry[0]["p"][$entry[1]], $i];
        }
    }
    foreach ($saved as $k => $entry) {
        $hooked = isset($entry[2]["get"]) || isset($entry[2]["set"]);
        $saved[$k][1] = $hooked ? $entry[1] : -1 - $entry[1];
        $saved[$k][2] = __elephc_refl_x_get($entry[0], $saved[$k][1], $object);
    }
    __elephc_lazy_fill($object, $address, $state->skipped);
    __elephc_refl_op_lazy_part($slot, null, 6);
    __elephc_lazy_mark($address, 24576, 4096);
    try {
        $initializer = $state->initializer;
        if ($initializer($object) !== null) {
            throw new TypeError("Lazy object initializer must return NULL or no value");
        }
    } catch (Throwable $e) {
        __elephc_lazy_strip($object, $address, []);
        foreach ($saved as $entry) {
            __elephc_refl_x_set($entry[0], $entry[1], $object, $entry[2]);
        }
        __elephc_refl_op_lazy_part($slot, $state, 5);
        __elephc_lazy_mark($address, 4096, 24576);
        throw $e;
    }
    __elephc_lazy_mark($address, 4096, 0);
}

/* Whether $real may stand behind a proxy of class $class. */
function __elephc_lazy_compatible(mixed $real, mixed $class): bool
{
    $name = get_class($real);
    if ($name === $class["n"]) {
        return true;
    }
    if (!is_a($class["n"], $name, true)) {
        return false;
    }
    $other = __elephc_refl_class($name);
    if (count(__elephc_refl_properties($class)) !== count(__elephc_refl_properties($other))) {
        return false;
    }
    $mine = __elephc_refl_methods($class);
    $theirs = __elephc_refl_methods($other);
    return ($mine["__destruct"][0] ?? null) === ($theirs["__destruct"][0] ?? null)
        && ($mine["__clone"][0] ?? null) === ($theirs["__clone"][0] ?? null);
}

/* Runs the factory of a proxy and keeps what it returns. */
function __elephc_lazy_init_proxy(mixed $object, int $address, mixed $state): void
{
    $slot = __elephc_lazy_slot($address);
    $class = __elephc_refl_class(get_class($object));
    __elephc_refl_op_lazy_part($slot, null, 6);
    __elephc_lazy_mark($address, 57344, 4096);
    try {
        $factory = $state->initializer;
        $real = $factory($object);
        if (!is_object($real)) {
            throw new TypeError("Lazy proxy factory must return an instance of a class compatible with " . $class["n"] . ", " . __elephc_refl_given($real) . " returned");
        }
        if (!__elephc_lazy_compatible($real, $class)) {
            throw new TypeError("The real instance class " . get_class($real) . " is not compatible with the proxy class " . $class["n"] . ". The proxy must be a instance of the same class as the real instance, or a sub-class with no additional properties, and no overrides of the __destructor or __clone methods.");
        }
        if ($real === $object || (__elephc_lazy_bits(__elephc_lazy_address($real)) & 8192)) {
            throw new Error("Lazy proxy factory must return a non-lazy object");
        }
    } catch (Throwable $e) {
        __elephc_refl_op_lazy_part($slot, $state, 5);
        __elephc_lazy_mark($address, 4096, 57344);
        throw $e;
    }
    __elephc_lazy_strip($object, $address, []);
    __elephc_refl_op_lazy_part($slot, $real, 13);
    __elephc_lazy_mark($address, 0, 61440);
}

/* Initializes a lazy object that is not; answers the object that holds its properties. */
function __elephc_lazy_init(mixed $object): mixed
{
    $address = __elephc_lazy_address($object);
    if (!(__elephc_lazy_bits($address) & 8192)) {
        return $object;
    }
    $slot = __elephc_lazy_slot($address);
    if (__elephc_lazy_delegates($address)) {
        return __elephc_lazy_init(__elephc_refl_op_lazy_part($slot, null, 12));
    }
    $state = __elephc_refl_op_lazy_part($slot, null, 4);
    if (!$state->proxy) {
        __elephc_lazy_init_ghost($object, $address, $state);
        return $object;
    }
    __elephc_lazy_init_proxy($object, $address, $state);
    return __elephc_refl_op_lazy_part($slot, null, 12);
}

/* The object a clone copies: the instance behind a proxy. A lazy object is initialized first. */
function __elephc_lazy_cloned(mixed $object): mixed
{
    return is_object($object) ? __elephc_lazy_init($object) : $object;
}

/* The proxies a clone of an initialized proxy consists of, outermost first. */
function __elephc_lazy_shells(mixed $object): array
{
    $shells = [];
    if (is_object($object)) {
        __elephc_lazy_init($object);
        $address = __elephc_lazy_address($object);
        while (__elephc_lazy_delegates($address)) {
            $shells[] = __elephc_refl_op_blank(get_class($object));
            $object = __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), null, 12);
            $address = __elephc_lazy_address($object);
        }
    }
    return $shells;
}

/* Puts a cloned instance behind those proxies. */
function __elephc_lazy_wrap(array $shells, mixed $clone): mixed
{
    for ($i = count($shells) - 1; $i >= 0; $i--) {
        $shell = $shells[$i];
        $address = __elephc_lazy_address($shell);
        __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), $clone, 13);
        __elephc_lazy_mark($address, 0, 61440);
        $clone = $shell;
    }
    return $clone;
}

/* The address of the cell that holds the object behind an initialized proxy, or zero. */
function __elephc_lazy_cell(int $address): int
{
    if (!__elephc_lazy_delegates($address)) {
        return 0;
    }
    $cell = (int) __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), null, 15);
    $inner = __elephc_lazy_cell(__elephc_refl_op_lazy_word($cell + 8, 0, 0));
    return $inner === 0 ? $cell : $inner;
}

/* Whether an access must initialize the object, by the rules of zend_object_handlers.c.
 *
 * $tag starts with the access: r read, w fetch for write, i isset, s set, u unset. Its second
 * byte is h inside the property's own hook, - elsewhere; the calling class follows. */
function __elephc_lazy_reaches(mixed $object, int $address, string $name, string $tag): bool
{
    $own = get_class($object);
    $class = __elephc_refl_class($own);
    $scope = substr($tag, 2);
    $record = null;
    $p = null;
    if ($scope !== "" && $scope !== $own && is_a($object, $scope)) {
        $record = __elephc_refl_class($scope);
        foreach ($record["p"] ?? [] as $candidate) {
            if ($candidate["n"] === $name && ($candidate["flags"] & 20) === 4) {
                $p = $candidate;
            }
        }
    }
    if ($p === null) {
        $entry = __elephc_refl_properties($class)[$name] ?? null;
        if ($entry !== null) {
            $owner = $entry[0];
            $record = __elephc_refl_class($owner);
            $p = $record["p"][$entry[1]];
            if ($p["flags"] & 4) {
                if ($scope !== $owner) {
                    if ($owner === $own) {
                        return false;
                    }
                    $p = null;
                }
            } elseif (($p["flags"] & 2) && ($scope === "" || (!is_a($scope, $owner, true) && !is_a($owner, $scope, true)))) {
                return false;
            }
        }
    }
    if ($p !== null) {
        if ($p["flags"] & 528) {
            return false;
        }
        if ($tag[1] !== "h" && (isset($p["get"]) || isset($p["set"]))) {
            return false;
        }
        $id = __elephc_refl_op_lazy_word($address, 0, 0);
        $i = __elephc_lazy_row_of($id, $record, $p);
        if ($i < 0) {
            return false;
        }
        $row = __elephc_lazy_rows($id)[$i];
        if (!__elephc_lazy_undef($address, $row[1], $row[2])) {
            return false;
        }
        if (__elephc_lazy_delegates($address)) {
            return true;
        }
        $state = __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), null, 4);
        return !isset($state->skipped[$i]);
    }
    $methods = __elephc_refl_methods($class);
    if ($tag[0] === "p") {
        /* A quiet read asks __isset(), then __get(). */
        if (isset($methods["__isset"])) {
            if (!__elephc_lazy_guarded($address, $name, "i")) {
                return __elephc_lazy_runs($address, $name, "i");
            }
            return !isset($methods["__get"]) || __elephc_lazy_guarded($address, $name, "r");
        }
        $tag[0] = "r";
    }
    $magic = ["r" => "__get", "w" => "__get", "i" => "__isset", "s" => "__set", "u" => "__unset"];
    return !isset($methods[$magic[$tag[0]]]) || __elephc_lazy_runs($address, $name, $tag);
}

/* Whether the magic method for this access runs for the object, or for the one behind a proxy. */
function __elephc_lazy_runs(int $address, string $name, string $tag): bool
{
    return __elephc_lazy_guarded($address, $name, $tag)
        || (__elephc_lazy_delegates($address) && __elephc_lazy_guarded(__elephc_lazy_real($address), $name, $tag));
}

/* The address of the object right behind an initialized proxy. */
function __elephc_lazy_real(int $address): int
{
    $cell = (int) __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), null, 15);
    return __elephc_refl_op_lazy_word($cell + 8, 0, 0);
}

/* Whether the magic method for this access already runs for the object and the property. */
function __elephc_lazy_guarded(int $address, string $name, string $tag): bool
{
    if ($tag[0] === "p") {
        return __elephc_lazy_guarded($address, $name, "r") || __elephc_lazy_guarded($address, $name, "i");
    }
    $kind = ["r" => 16, "w" => 16, "i" => 17, "u" => 18, "s" => 19][$tag[0]];
    return __elephc_refl_op_lazy_part($address, $name, $kind) !== 0;
}

/* Prepares an access to a lazy object, or a walk of all its properties: f initializes it, z does
 * unless it was made to be serialized as it is, b does not. The runtime calls this: zero answers
 * that the object itself is the one to use, any other number is the address of the cell that holds
 * the one to use. */
function __elephc_lazy_touch(int $address, string $name, string $tag): int
{
    if ($tag === "b") {
        return __elephc_lazy_cell($address);
    }
    $object = __elephc_refl_op_lazy_part($address, null, 1);
    $walk = $tag === "f" || $tag === "z";
    if (!$walk && !__elephc_lazy_reaches($object, $address, $name, $tag)) {
        return 0;
    }
    if ($tag === "z" && !__elephc_lazy_delegates($address)) {
        $state = __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), null, 4);
        if ($state->options & 8) {
            return 0;
        }
    }
    $guarded = !$walk && __elephc_lazy_guarded($address, $name, $tag);
    __elephc_lazy_init($object);
    $cell = __elephc_lazy_cell($address);
    if ($cell !== 0 && !$walk) {
        $real = __elephc_refl_op_lazy_word($cell + 8, 0, 0);
        if (__elephc_lazy_bits($real) & 8192) {
            $inner = __elephc_lazy_touch($real, $name, $tag);
            return $inner === 0 ? $cell : $inner;
        }
        if ($guarded) {
            /* The method is not called for the instance either: the access reaches its property. */
            __elephc_refl_op_lazy_word($real, 0, 4);
        }
    }
    return $cell;
}

/* Refuses the classes the engine cannot make lazy. */
function __elephc_lazy_refuse_internal(mixed $class): void
{
    if (isset($class["int"])) {
        if ($class["n"] !== "stdClass") {
            throw new Error("Cannot make instance of internal class lazy: " . $class["n"] . " is internal");
        }
        return;
    }
    $parent = isset($class["parent"]) ? __elephc_refl_class($class["parent"]) : null;
    while ($parent !== null) {
        if (isset($parent["int"]) && $parent["n"] !== "stdClass") {
            throw new Error("Cannot make instance of internal class lazy: " . $class["n"] . " inherits internal class " . $parent["n"]);
        }
        $parent = isset($parent["parent"]) ? __elephc_refl_class($parent["parent"]) : null;
    }
}

/* Hands an object whose rows are empty to its initializer. */
function __elephc_lazy_attach(mixed $object, mixed $initializer, int $options, bool $proxy, array $skipped): void
{
    $address = __elephc_lazy_address($object);
    if (__elephc_lazy_left($object, $address, $skipped) === 0) {
        return;
    }
    $state = new __ElephcLazyState();
    $state->initializer = $initializer;
    $state->options = $options;
    $state->proxy = $proxy;
    $state->skipped = $skipped;
    __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), $state, 5);
    __elephc_lazy_mark($address, 0, $proxy ? 57344 : 24576);
    if ($options < 0) {
        /* Never true: the compiler calls these, and this keeps them in the program. */
        __elephc_lazy_touch($address, "", "f");
        __elephc_lazy_wrap(__elephc_lazy_shells($object), __elephc_lazy_cloned($object));
    }
}

/* Checks the options of a method that makes an object lazy. */
function __elephc_lazy_options(int $options, string $method, int $position): void
{
    if ($options & (-1 ^ 24)) {
        throw new ReflectionException("ReflectionClass::" . $method . "(): Argument #" . $position . " (\$options) contains invalid flags");
    }
    if ($position === 2 && ($options & 16)) {
        throw new ReflectionException("ReflectionClass::" . $method . "(): Argument #2 (\$options) does not accept ReflectionClass::SKIP_DESTRUCTOR");
    }
}

/* Creates a lazy instance. */
function __elephc_lazy_create(mixed $class, mixed $initializer, int $options, bool $proxy): mixed
{
    __elephc_lazy_refuse_internal($class);
    $object = __elephc_refl_instance($class["n"]);
    __elephc_lazy_strip($object, __elephc_lazy_address($object), []);
    __elephc_lazy_attach($object, $initializer, $options, $proxy, []);
    return $object;
}

/* Makes an existing object lazy again. */
function __elephc_lazy_reset(mixed $class, mixed $object, mixed $initializer, int $options, bool $proxy): void
{
    $address = __elephc_lazy_address($object);
    $bits = __elephc_lazy_bits($address);
    if (($bits & 12288) === 8192) {
        throw new ReflectionException("Object is already lazy");
    }
    __elephc_lazy_refuse_internal($class);
    if ($bits & 8192) {
        __elephc_lazy_mark($address, 61440, 0);
        __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), null, 14);
    } else {
        if ($bits & 4096) {
            throw new Error("Can not reset an object while it is being initialized");
        }
        if (!($options & 16) && !($bits & 16384)) {
            $own = __elephc_refl_class(get_class($object));
            if (isset(__elephc_refl_methods($own)["__destruct"])) {
                __elephc_lazy_mark($address, 0, 16384);
                $object->__destruct();
            }
        }
        __elephc_lazy_mark($address, 16384, 0);
    }
    $own = __elephc_refl_class(get_class($object));
    $count = count(__elephc_lazy_rows((int) __elephc_refl_op_lazy_part($class["n"], null, 3)));
    $kept = [];
    foreach (__elephc_lazy_rows(__elephc_refl_op_lazy_word($address, 0, 0)) as $i => $row) {
        if ($i >= $count) {
            $kept[$i] = true;
        } elseif (!__elephc_lazy_undef($address, $row[1], $row[2])) {
            $entry = __elephc_lazy_entry($own, $row[0]);
            $flags = $entry[0]["p"][$entry[1]]["flags"];
            if (($flags & 128) && (($flags & 32) || (($own["flags"] ?? 0) & 32))) {
                $kept[$i] = true;
            }
        }
    }
    __elephc_lazy_strip($object, $address, $kept);
    __elephc_lazy_attach($object, $initializer, $options, $proxy, $kept);
}

/* Follows initialized proxies to the object that holds the properties, without initializing. */
function __elephc_lazy_behind(mixed $object): mixed
{
    $address = __elephc_lazy_address($object);
    while (__elephc_lazy_delegates($address)) {
        $object = __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), null, 12);
        $address = __elephc_lazy_address($object);
    }
    return $object;
}

class ReflectionClass
{
    private function __elephc_lazy_argument(mixed $object, string $method): void
    {
        if (!__elephc_refl_is_instance($object, $this->__c)) {
            throw new TypeError("ReflectionClass::" . $method . "(): Argument #1 (\$object) must be of type " . $this->__c["n"] . ", " . __elephc_refl_given($object) . " given");
        }
    }

    public function newLazyGhost(callable $initializer, int $options = 0): mixed
    {
        __elephc_lazy_options($options, "newLazyGhost", 2);
        return __elephc_lazy_create($this->__c, $initializer, $options, false);
    }

    public function newLazyProxy(callable $factory, int $options = 0): mixed
    {
        __elephc_lazy_options($options, "newLazyProxy", 2);
        return __elephc_lazy_create($this->__c, $factory, $options, true);
    }

    public function resetAsLazyGhost(object $object, callable $initializer, int $options = 0): void
    {
        $this->__elephc_lazy_argument($object, "resetAsLazyGhost");
        __elephc_lazy_options($options, "resetAsLazyGhost", 3);
        __elephc_lazy_reset($this->__c, $object, $initializer, $options, false);
    }

    public function resetAsLazyProxy(object $object, callable $factory, int $options = 0): void
    {
        $this->__elephc_lazy_argument($object, "resetAsLazyProxy");
        __elephc_lazy_options($options, "resetAsLazyProxy", 3);
        __elephc_lazy_reset($this->__c, $object, $factory, $options, true);
    }

    public function initializeLazyObject(object $object): mixed
    {
        $this->__elephc_lazy_argument($object, "initializeLazyObject");
        return __elephc_lazy_init($object);
    }

    public function isUninitializedLazyObject(object $object): bool
    {
        $this->__elephc_lazy_argument($object, "isUninitializedLazyObject");
        $address = __elephc_lazy_address($object);
        return (__elephc_lazy_bits($address) & 12288) === 8192;
    }

    public function markLazyObjectAsInitialized(object $object): mixed
    {
        $this->__elephc_lazy_argument($object, "markLazyObjectAsInitialized");
        $address = __elephc_lazy_address($object);
        if (!(__elephc_lazy_bits($address) & 8192)) {
            return $object;
        }
        $slot = __elephc_lazy_slot($address);
        if (__elephc_lazy_delegates($address)) {
            return __elephc_refl_op_lazy_part($slot, null, 12);
        }
        $state = __elephc_refl_op_lazy_part($slot, null, 4);
        __elephc_lazy_fill($object, $address, $state->skipped);
        __elephc_lazy_mark($address, 57344, 0);
        __elephc_refl_op_lazy_part($slot, null, 6);
        return $object;
    }

    public function getLazyInitializer(object $object): ?callable
    {
        $this->__elephc_lazy_argument($object, "getLazyInitializer");
        $address = __elephc_lazy_address($object);
        if ((__elephc_lazy_bits($address) & 12288) !== 8192) {
            return null;
        }
        $state = __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), null, 4);
        return $state->initializer;
    }
}

class ReflectionProperty
{
    /* The object that holds the property, its address, the row's number and whether it is lazy. */
    protected function __elephc_lazy_row(object $object, mixed $that): array
    {
        $address = __elephc_lazy_address($object);
        $id = __elephc_refl_op_lazy_word($address, 0, 0);
        $i = __elephc_lazy_row_of($id, $that->__c, $that->__p);
        if ($i < 0 || !(__elephc_lazy_bits($address) & 8192)) {
            return [$address, $i, false];
        }
        $row = __elephc_lazy_rows($id)[$i];
        $state = __elephc_refl_op_lazy_part(__elephc_lazy_slot($address), null, 4);
        return [$address, $i, !isset($state->skipped[$i]) && __elephc_lazy_undef($address, $row[1], $row[2])];
    }

    /* Ends the laziness of one row, and of the object with the last one. */
    protected function __elephc_lazy_settle(object $object, int $address, int $row, bool $settled): void
    {
        $slot = __elephc_lazy_slot($address);
        $state = __elephc_refl_op_lazy_part($slot, null, 4);
        $skipped = $state->skipped;
        if ($settled) {
            $skipped[$row] = true;
        } else {
            unset($skipped[$row]);
        }
        $state->skipped = $skipped;
        if ($settled && __elephc_lazy_left($object, $address, $skipped) === 0) {
            __elephc_lazy_mark($address, 57344, 0);
            __elephc_refl_op_lazy_part($slot, null, 6);
        }
    }

    public function setRawValueWithoutLazyInitialization(object $object, mixed $value): void
    {
        $object = __elephc_lazy_behind($object);
        $this->__elephc_lazy($object, "setRawValueWithoutLazyInitialization");
        $that = $this->__elephc_effective($object);
        $row = $this->__elephc_lazy_row($object, $that);
        if (!$row[2]) {
            $that->__elephc_store($object, $value);
            return;
        }
        __elephc_lazy_mark($row[0], 8192, 0);
        try {
            $that->__elephc_store($object, $value);
        } finally {
            __elephc_lazy_mark($row[0], 0, 8192);
        }
        $this->__elephc_lazy_settle($object, $row[0], $row[1], true);
    }

    public function skipLazyInitialization(object $object): void
    {
        $object = __elephc_lazy_behind($object);
        $this->__elephc_lazy($object, "skipLazyInitialization");
        $row = $this->__elephc_lazy_row($object, $this->__elephc_effective($object));
        if (!$row[2]) {
            return;
        }
        $kept = [];
        foreach (__elephc_lazy_rows(__elephc_refl_op_lazy_word($row[0], 0, 0)) as $i => $_) {
            if ($i !== $row[1]) {
                $kept[$i] = true;
            }
        }
        __elephc_lazy_fill($object, $row[0], $kept);
        $this->__elephc_lazy_settle($object, $row[0], $row[1], true);
    }

    public function isLazy(object $object): bool
    {
        if (!__elephc_refl_is_instance($object, $this->__c)) {
            throw new TypeError("ReflectionProperty::isLazy(): Argument #1 (\$object) must be of type " . $this->__c["n"] . ", " . get_class($object) . " given");
        }
        $object = __elephc_lazy_behind($object);
        $that = $this->__elephc_effective($object);
        if ($that->__p === null || ($that->__elephc_flags() & 528)) {
            return false;
        }
        return $this->__elephc_lazy_row($object, $that)[2];
    }
}
