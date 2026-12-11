<?php

@file_get_contents("missing.txt");
echo "continued after suppressed expression statement\n";

echo @file_get_contents("missing.txt");
echo "after missing file\n";

echo strpos("elephc", "php") === false ? "strpos miss\n" : "strpos hit\n";

$names = ["Ada", "Grace"];
echo array_search("Linus", $names) === false ? "array_search miss\n" : "array_search hit\n";

echo define("ERROR_CONTROL_EXAMPLE", true) ? "defined\n" : "duplicate\n";
echo @define("ERROR_CONTROL_EXAMPLE", false) ? "defined again\n" : "duplicate suppressed\n";

// `@` hides a diagnostic, but error_get_last() still reports it.
error_clear_last();
$contents = @file_get_contents("missing.txt");
$error = error_get_last();
if ($contents === false && $error !== null) {
    echo "suppressed: ", $error["message"], " (type ", $error["type"], ", line ", $error["line"], ")\n";
}
error_clear_last();
echo error_get_last() === null ? "cleared\n" : "still set\n";
