<?php

class Animal {
    protected $name = "animal";

    public function label() {
        return $this->name;
    }

    public function speak() {
        return "animal";
    }

    public function run() {
        return $this->speak();
    }
}

class Dog extends Animal {
    public function __construct() {
        $this->name = "dog";
    }

    public function speak() {
        return parent::speak() . "-woof";
    }
}

$dog = new Dog();
echo $dog->label() . "\n";
echo $dog->run() . "\n";

// Named and omitted arguments bind to the method the object's own class provides,
// even when it lists the parameters in another order.
class Walk {
    public function describe(int $steps = 10, int $speed = 2) {
        return "walk steps=" . $steps . " speed=" . $speed;
    }
}

class Sprint extends Walk {
    public function describe(int $speed = 9, int $steps = 30) {
        return "sprint steps=" . $steps . " speed=" . $speed;
    }
}

function describeMove(Walk $move) {
    return $move->describe(steps: 100);
}

echo describeMove(new Walk()) . "\n";
echo describeMove(new Sprint()) . "\n";
