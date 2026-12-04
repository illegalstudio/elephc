<?php
$it = new ArrayIterator(["alpha" => 10, "beta" => 20]);
$it["gamma"] = 30;

foreach ($it as $key => $value) {
    echo $key;
    echo "=";
    echo $value;
    echo "\n";
}

$obj = new ArrayObject(["left" => "L", "right" => "R"]);
foreach ($obj as $key => $value) {
    echo $key;
    echo ":";
    echo $value;
    echo "\n";
}


// A custom iterator class decides how `foreach` walks an ArrayObject.
class LabelIterator extends ArrayIterator
{
    public function current(): mixed
    {
        return "[" . parent::current() . "]";
    }
}

$labels = new ArrayObject(["first" => "a", "second" => "b"], 0, LabelIterator::class);
echo $labels->getIteratorClass(), "\n";
foreach ($labels as $key => $value) {
    echo $key, " -> ", $value, "\n";
}
