<?php
// System information example
// Demonstrates: PHP_EOL, PHP_OS, DIRECTORY_SEPARATOR, time(), microtime(),
//               getenv() in all three forms, $_ENV, $_SERVER, phpversion(),
//               php_uname(), exec(), shell_exec(), system(), passthru(),
//               escapeshellarg(), escapeshellcmd(), setlocale(), localeconv(),
//               nl_langinfo(), getmyuid(),
//               getmygid(), getmyinode(), getlastmod(), get_current_user(),
//               getrusage(), sys_getloadavg(), time_nanosleep(),
//               time_sleep_until(), cli_set_process_title(),
//               cli_get_process_title(), chroot(), openlog(), syslog(),
//               closelog()

echo "=== System Info ===" . PHP_EOL;
echo "OS: " . PHP_OS . PHP_EOL;
echo "Directory separator: " . DIRECTORY_SEPARATOR . PHP_EOL;
echo "elephc version: " . phpversion() . PHP_EOL;
echo "System name: " . php_uname("s") . PHP_EOL;
echo "Node name: " . php_uname("n") . PHP_EOL;
echo "Release: " . php_uname("r") . PHP_EOL;
echo "Version: " . php_uname("v") . PHP_EOL;
echo "Machine: " . php_uname("m") . PHP_EOL;
echo "Full uname: " . php_uname() . PHP_EOL;

echo PHP_EOL . "=== Environment ===" . PHP_EOL;
$home = getenv("HOME");
echo "HOME: " . $home . PHP_EOL;
$user = getenv("USER");
echo "USER: " . $user . PHP_EOL;
putenv("ELEPHC_SYSTEM_INFO=enabled");
echo "ELEPHC_SYSTEM_INFO: " . getenv("ELEPHC_SYSTEM_INFO") . PHP_EOL;

// A name that is not set answers `false`, not the empty string — which is what
// `!== false` is for. A name set to nothing answers `""`, and the two are
// different answers.
$missing = getenv("ELEPHC_DEFINITELY_NOT_SET");
echo "unset variable is false: " . ($missing === false ? "yes" : "no") . PHP_EOL;
echo "the usual guard: " . (getenv("ELEPHC_SYSTEM_INFO") !== false ? "set" : "unset") . PHP_EOL;

// With no argument, the whole environment as a string-keyed array.
$env = getenv();
echo "getenv() entries: " . (count($env) > 0 ? "many" : "none") . PHP_EOL;
echo "  HOME is among them: " . (array_key_exists("HOME", $env) ? "yes" : "no") . PHP_EOL;

// A nullable name can select the whole environment at runtime too.
function readEnvironment(?string $name = null): mixed {
    return getenv($name, true);
}
echo "nullable name returns an array: " . (is_array(readEnvironment()) ? "yes" : "no") . PHP_EOL;

// The CLI superglobals carry the same environment. $_SERVER adds the keys PHP's
// CLI SAPI puts there — argv, argc, PHP_SELF, SCRIPT_NAME, REQUEST_TIME and the
// rest — so it holds strictly more than $_ENV.
echo "\$_ENV entries: " . (count($_ENV) > 0 ? "many" : "none") . PHP_EOL;
echo "\$_SERVER holds more than \$_ENV: " . (count($_SERVER) > count($_ENV) ? "yes" : "no") . PHP_EOL;
echo "\$_SERVER[argc]: " . $_SERVER["argc"] . PHP_EOL;

// They are snapshots taken before the script ran: a later putenv() reaches
// getenv() and not them. PHP behaves the same way.
putenv("ELEPHC_ADDED_LATE=1");
echo "putenv reaches getenv(): " . (getenv("ELEPHC_ADDED_LATE") !== false ? "yes" : "no") . PHP_EOL;
echo "putenv reaches \$_ENV:   " . (array_key_exists("ELEPHC_ADDED_LATE", $_ENV) ? "yes" : "no") . PHP_EOL;

echo PHP_EOL . "=== Process ===" . PHP_EOL;
// PHP describes the script file it runs. A compiled program's script is its
// executable, so these describe the file PHP_BINARY names.
echo "script owner: " . get_current_user() . " (uid " . getmyuid() . ", gid " . getmygid() . ")" . PHP_EOL;
echo "script inode matches PHP_BINARY: " . (getmyinode() === fileinode(PHP_BINARY) ? "yes" : "no") . PHP_EOL;
echo "script last modified: " . date("Y-m-d H:i:s", getlastmod()) . PHP_EOL;

$usage = getrusage();
$cpu = $usage["ru_utime.tv_sec"] + $usage["ru_utime.tv_usec"] / 1000000;
echo "user CPU so far: " . number_format($cpu, 3) . " s" . PHP_EOL;
echo "peak resident set: " . $usage["ru_maxrss"] . (PHP_OS === "Darwin" ? " bytes" : " KiB") . PHP_EOL;
$loads = sys_getloadavg();
if ($loads !== false) {
    echo "load averages: " . implode(" ", array_map(fn ($load) => number_format($load, 2), $loads)) . PHP_EOL;
}

// The title is what ps and top show for this process; it fits in the space
// of the program's arguments and environment.
echo "title before: \"" . cli_get_process_title() . "\"" . PHP_EOL;
if (cli_set_process_title("system-info: reporting")) {
    echo "title after: \"" . cli_get_process_title() . "\"" . PHP_EOL;
}
// Only a privileged process may change its root directory; others get a
// warning (silenced here) and false.
echo "chroot(\"/\") allowed: " . (@chroot("/") ? "yes" : "no") . PHP_EOL;
// The entry goes to the system logger; LOG_PERROR also copies it to stderr.
openlog("system-info", LOG_PERROR, LOG_USER);
syslog(LOG_INFO, "report generated");
// The "ascii" filter writes every other byte as \xNN, which keeps the log plain text.
ini_set("syslog.filter", "ascii");
syslog(LOG_INFO, "café report");
ini_restore("syslog.filter");
closelog();

echo PHP_EOL . "=== Time ===" . PHP_EOL;
$t = time();
echo "Unix timestamp: " . $t . PHP_EOL;
$mt = microtime(true);
echo "Microtime: " . $mt . PHP_EOL;
// time_nanosleep() answers true, or the time left when a signal handler cut
// the sleep short; time_sleep_until() wakes at a timestamp with a fraction.
$slept = time_nanosleep(0, 50000000);
echo "time_nanosleep(0, 50000000): " . ($slept === true ? "true" : json_encode($slept)) . PHP_EOL;
echo "time_sleep_until(now + 0.05): " . (time_sleep_until(microtime(true) + 0.05) ? "true" : "false") . PHP_EOL;

echo PHP_EOL . "=== Shell ===" . PHP_EOL;
$lastLine = trim(exec("printf 'first\\nsecond\\n'"));
echo "exec() last line: " . $lastLine . PHP_EOL;
// $output receives every line, and $status how the command ended.
exec("printf 'first\\nsecond\\n'; exit 3", $outputLines, $status);
echo "exec() lines: " . implode(", ", $outputLines) . " (status " . $status . ")" . PHP_EOL;
$hostname = trim(shell_exec("hostname"));
echo "Hostname: " . $hostname . PHP_EOL;
echo "system() says:" . PHP_EOL;
$systemLast = trim(system("printf 'system-line\\n'"));
echo "system() last line: " . $systemLast . PHP_EOL;
echo "passthru() says:" . PHP_EOL;
passthru("printf 'passthru-line\\n'");
ob_start();
passthru("printf captured");
echo "captured by ob_start(): " . ob_get_clean() . PHP_EOL;

// Untrusted text becomes one shell word with escapeshellarg(): quotes, `;` and `$`
// reach the command as plain characters.
$title = "it's \$HOME; rm -rf /";
echo "escapeshellarg(): " . escapeshellarg($title) . PHP_EOL;
echo "printed back: " . trim(shell_exec("printf '%s\\n' " . escapeshellarg($title))) . PHP_EOL;
// escapeshellcmd() backslashes the metacharacters of a whole command line instead.
echo "escapeshellcmd(): " . escapeshellcmd("ls *.txt; cat secret > /tmp/x") . PHP_EOL;
// Like PHP, a program starts with LC_CTYPE=C.UTF-8 (C where the libc lacks it), so
// both keep valid UTF-8 characters.
echo "startup LC_CTYPE: " . setlocale(LC_CTYPE, 0) . PHP_EOL;
echo "UTF-8 kept: " . escapeshellarg("caff\u{e8}") . PHP_EOL;
// localeconv() and nl_langinfo() read the C library's data for the current locale.
echo "codeset: " . nl_langinfo(CODESET) . PHP_EOL;
echo "decimal point: " . localeconv()["decimal_point"] . PHP_EOL;
echo "first month: " . nl_langinfo(MON_1) . PHP_EOL;

echo PHP_EOL . "=== Timing ===" . PHP_EOL;
$start = microtime(true);
usleep(1000);
$end = microtime(true);
$elapsed = $end - $start;
echo "usleep(1000) took ~" . number_format($elapsed * 1000000, 0) . " microseconds" . PHP_EOL;
