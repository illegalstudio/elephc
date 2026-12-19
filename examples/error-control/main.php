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

// Every diagnostic takes php_error_cb()'s route: with log_errors on, a log copy goes to the
// error_log file (stderr when it is empty), and html_errors picks the display shape.
$log = sys_get_temp_dir() . "/elephc-error-control.log";
@unlink($log);
ini_set("log_errors", "1");
ini_set("error_log", $log);
ini_set("display_errors", "0");
trigger_error("routed <warning>", E_USER_WARNING);
ini_restore("display_errors");
ini_set("log_errors", "0");
$line = trim((string) file_get_contents($log));
echo "logged: ", substr($line, strpos($line, "] ") + 2, 30), "\n";
unlink($log);
