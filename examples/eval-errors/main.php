<?php
// Mistakes in evaluated code are ordinary PHP exceptions and warnings: the program can catch or
// handle them, and each one names the line of the evaluated text. The snippets are selected at
// run time, so the eval interpreter runs them.
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo "  warning, line ", $line, ": ", $message, "\n";
    return true;
});

$snippets = $argc > 1 ? [$argv[1]] : [
    'wrong type' => 'function area(int $width, int $height): int {
    return $width * $height;
}
echo area(3, "wide");',
    'bad value' => 'echo str_repeat("-", 3), "\n";
echo str_repeat("-", -3);',
    'missing key' => '$user = ["name" => "Ada"];
echo "  ", $user["name"], $user["email"], "\n";',
    'unpacked iterator' => '$box = new ArrayIterator(["times" => 3, "string" => "ab"]);
echo "  ", str_repeat(...$box), "\n";',
];

foreach ($snippets as $name => $code) {
    echo $name, "\n";
    try {
        eval($code);
    } catch (Error $error) {
        echo "  ", get_class($error), ", line ", $error->getLine(), ": ", strtok($error->getMessage(), ","), "\n";
    }
}

// Evaluated code writes to the same streams as the rest of the program.
$log = $argc > 1 ? '' : 'fwrite(STDERR, "done\n");';
eval($log);
