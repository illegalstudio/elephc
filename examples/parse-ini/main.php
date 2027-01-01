<?php
// Reads an application configuration with parse_ini_string().
//
//   APP_ENV=staging ./examples/parse-ini/main
//
// The text uses what PHP's ini parser understands: sections, `name[]` arrays, constants,
// `${VAR}` references to the environment (with a `:-` fallback), bitwise expressions on
// constants, and the typed scanner mode that turns numbers and booleans into PHP values.

const APP_NAME = "inventory";

$config = <<<'INI'
; Settings shared by every environment.
[app]
name = APP_NAME
environment = ${APP_ENV:-development}
debug = off
error_level = E_ALL & ~E_DEPRECATED

[database]
host = "db.internal"
port = 5432
timeout = 2.5
replicas[] = "replica-1"
replicas[] = "replica-2"

[cache]
enabled = yes
ttl = 300
INI;

$settings = parse_ini_string($config, true, INI_SCANNER_TYPED);
if ($settings === false) {
    echo "the configuration does not parse\n";
    exit(1);
}

$app = $settings["app"];
echo "application: ", $app["name"], " (", $app["environment"], ")\n";
echo "debug:       ", var_export($app["debug"], true), "\n";
echo "error level: ", $app["error_level"], " (E_ALL without E_DEPRECATED: ",
    $app["error_level"] === (E_ALL & ~E_DEPRECATED) ? "yes" : "no", ")\n";

$db = $settings["database"];
echo "database:    ", $db["host"], ":", $db["port"], ", timeout ", $db["timeout"], "s\n";
echo "replicas:    ", implode(", ", $db["replicas"]), "\n";

$cache = $settings["cache"];
echo "cache:       ", $cache["enabled"] ? "on" : "off", ", ttl ", $cache["ttl"], "s\n";

// The raw mode keeps every value as written, quotes and all.
$raw = parse_ini_string('greeting = "hello" world', false, INI_SCANNER_RAW);
echo "raw value:   ", $raw["greeting"], "\n";

// A syntax error warns, with the line of the ini text, and answers false.
$broken = @parse_ini_string("[unterminated\nkey = value\n");
echo "broken text: ", var_export($broken, true), "\n";
