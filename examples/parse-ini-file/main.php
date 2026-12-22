<?php
// Loads an application's settings with parse_ini_file(), which looks a name up the way PHP's
// include does: under each include_path entry, then beside the running script.
//
//   ./examples/parse-ini-file/main
//   APP_ENV=staging ./examples/parse-ini-file/main
//
// defaults.ini sits beside this file, so it is found from any working directory. The
// profiles/ directory joins the include_path, so the profile named by APP_ENV is found there.

$settings = parse_ini_file("defaults.ini", true, INI_SCANNER_TYPED);
if ($settings === false) {
    echo "defaults.ini is missing\n";
    exit(1);
}

set_include_path(__DIR__ . "/profiles" . PATH_SEPARATOR . get_include_path());
$environment = getenv("APP_ENV") ?: "development";
$profile = parse_ini_file("$environment.ini", true, INI_SCANNER_TYPED);
if ($profile === false) {
    echo "no profile for $environment\n";
    exit(1);
}
foreach ($profile as $section => $values) {
    foreach ($values as $key => $value) {
        $settings[$section][$key] = $value;
    }
}

echo "environment: ", $environment, "\n";
echo "application: ", $settings["app"]["name"], ", debug ", $settings["app"]["debug"] ? "on" : "off", "\n";
$db = $settings["database"];
echo "database:    ", $db["host"], ":", $db["port"], ", pool of ", $db["pool"], "\n";
$cache = $settings["cache"];
echo "cache:       ", $cache["enabled"] ? "on, ttl " . $cache["ttl"] . "s" : "off", "\n";

// An include never opens a URL (allow_url_include=0), so a remote file warns and answers false.
$remote = @parse_ini_file("https://config.example.com/app.ini");
echo "remote file: ", var_export($remote, true), "\n";
