<?php

class User {
    public $name;
    public $log = "";
    private $deleted = false;

    public function __construct($name) {
        $this->name = $name;
    }

    public function __toString() {
        return "@" . $this->name;
    }

    public function __get($name) {
        return "[" . $name . "]";
    }

    public function __set($name, $value) {
        $this->log = $this->log . $name . "=" . $value . ";";
    }

    public function __isset($name) {
        return $name === "active" && !$this->deleted;
    }

    public function __unset($name) {
        if ($name === "active") {
            $this->deleted = true;
        }
    }

    public function __invoke($suffix) {
        return $this->name . ":" . $suffix;
    }

    // `$this(...)` invokes the object from inside its own class.
    public function tagged() {
        return $this("self");
    }

    public function __call($method, $args) {
        return "missing " . $method . "(" . $args[0] . ")";
    }

    public static function __callStatic($method, $args) {
        return "static " . $method . "(" . $args[0] . ")";
    }
}

$user = new User("nahime");
$user->role = "admin";
$user->visits = 3;

echo $user . "\n";
echo $user->missing . "\n";
echo $user->log . "\n";
echo $user("active") . "\n";
echo $user->tagged() . "\n";
echo $user->displayName("short") . "\n";
echo (isset($user->active) ? "active" : "inactive") . "\n";
unset($user->active);
echo (isset($user->active) ? "active" : "inactive") . "\n";
echo User::create("nahime") . "\n";

// __toString() is reached through every string context, not only concatenation.
// A builtin that renders a heterogeneous ("mixed") array element goes through the same
// conversion, so an object sitting beside scalars in one array renders through its own
// __toString() rather than as a class name or an address.
$mixed = ["plain", 42, new User("ada"), 2.5, true];
echo "implode: " . implode(", ", $mixed) . "\n";
echo "interp:  {$mixed[2]}\n";
echo "concat:  " . $mixed[2] . "\n";
echo "cast:    " . (string) $mixed[2] . "\n";

// Comparing with a string uses the converted text too, in either operand order.
$name = "@" . "ada";
echo "equal:   " . ($mixed[2] == $name ? "yes" : "no") . "\n";
echo "ordered: " . ("@abe" <=> new User("ada")) . "\n";
echo "found:   " . (in_array("@ada", [new User("bob"), new User("ada")]) ? "yes" : "no") . "\n";
switch ($user) {
    case "@nahime":
        echo "switch:  matched\n";
        break;
    default:
        echo "switch:  default\n";
}
