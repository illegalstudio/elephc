---
title: "System & I/O"
description: "System functions, date/time, JSON, filesystem utilities, process execution, and debugging utilities."
sidebar:
  order: 13
---

## System functions

| Function | Signature | Description |
|---|---|---|
| `exit()` | `exit(string\|int $status = 0): void` | Terminate the program. A string status prints before exiting successfully; an integer status becomes the exit code. Weak mode coerces bool (`true` → 1, `false` → 0), `null` (deprecation, then 0) and floats (an in-range value truncates with PHP's precision deprecation; out-of-range values, `INF`, `-INF` and `NAN` print their PHP string spelling). A strict call site raises PHP's catchable `TypeError` for those three instead. A `mixed` status dispatches on its runtime tag, and an array, resource, or object raises the same `TypeError` in both modes. |
| `die()` | `die(string\|int $status = 0): void` | Alias for `exit()`; diagnostics name `exit()` like PHP. |
| `time()` | `time(): int` | Unix timestamp |
| `microtime()` | `microtime($as_float = false): string\|float` | Current time with microsecond precision. Returns the `"0.NNNNNNNN SSSSSSSSSS"` string (fractional microseconds as 8 digits, a space, then Unix seconds) by default or when `$as_float` is `false`; returns seconds as a `float` when `$as_float` is `true`. A non-literal flag yields `string\|float` (boxed `Mixed`), resolved at runtime. |
| `hrtime()` | `hrtime($as_number = false): array\|int` | High-resolution monotonic time (`CLOCK_MONOTONIC`). Returns `[seconds, nanoseconds]`, or the total nanoseconds as an int when `$as_number` is true — for benchmarking elapsed time. |
| `sleep()` | `sleep($seconds): int` | Sleep for seconds; a negative value throws `ValueError` (`must be greater than or equal to 0`), as in PHP |
| `usleep()` | `usleep($microseconds): void` | Sleep for microseconds; a negative value throws the same `ValueError` |
| `time_nanosleep()` | `time_nanosleep(int $seconds, int $nanoseconds): array\|bool` | Sleep for seconds and nanoseconds and answer `true`; a signal handler that interrupts the sleep makes it answer the time left as `["seconds" => ..., "nanoseconds" => ...]`. A negative value throws `ValueError` (`must be greater than or equal to 0`), and a nanosecond count past 999999999 throws php-src's `Nanoseconds was not in the range 0 to 999 999 999 or seconds was negative` |
| `time_sleep_until()` | `time_sleep_until(float $timestamp): bool` | Sleep until a Unix timestamp with a fraction of a second and answer `true`, sleeping on after a signal handler interrupts it; a time already past warns (`must be greater than or equal to the current time`) and answers `false`, and NaN, an infinity, a negative value or one past `18446744073` throws `ValueError`. Both bind their arguments by PHP's `int` and `float` rules, `TypeError`, deprecations and `declare(strict_types=1)` included |
| `getenv()` | `getenv($name = null, $local_only = false): string\|array\|false` | Get one environment variable, or — with no argument — the whole environment as a string-keyed array. Answers `false` for a name that is not set, and `""` for one set to the empty string. `$local_only` is accepted and has no effect: there is no environment here separate from the process's |
| `getopt()` | `getopt(string $short_options, array $long_options = [], &$rest_index = null): array\|false` | Parse the program's command-line options the way php-src does: `a` is a flag, `a:` takes a value, `a::` an optional one that must be attached. Answers the options found and sets `$rest_index` to the index of the first argument left unparsed; see [`getopt()`](#getopt) |
| `putenv()` | `putenv($assignment): bool` | Set an environment variable (`KEY=VALUE`), or remove it when the argument has no `=`. Answers the platform's own status, so `false` when libc refuses the change |
| `define()` | `define($name, $value): bool` | Define a compile-time global constant with a string-literal name |
| `defined()` | `defined($name): bool` | Check whether a string-literal global or `Class::CONST` name is defined |
| `constant()` | `constant($name): mixed` | Value of a global constant named by a string literal. AOT has no runtime constant table, so a dynamic name, a `Foo::BAR` class constant, and an unknown name are compile errors |
| `php_uname()` | `php_uname($mode = "a"): string` | Get system information from the target runtime |
| `getmypid()` | `getmypid(): int` | The current process ID, read from `getpid()` on every call, so a `pcntl_fork()` child reports its own id |
| `getmyuid()` | `getmyuid(): int\|false` | The owner of the script. php-src describes the script file it runs; a compiled program's script is its executable, the file `PHP_BINARY` names, which is stat'ed once, on the first call to any of these five functions. When that fails, the process's real user id, as in php-src |
| `getmygid()` | `getmygid(): int\|false` | The group of the script (the executable), with the process's real group id when it cannot be stat'ed |
| `getmyinode()` | `getmyinode(): int\|false` | The inode of the script (the executable), or `false` when it cannot be stat'ed |
| `getlastmod()` | `getlastmod(): int\|false` | The modification time of the script (the executable) as a Unix timestamp, or `false` when it cannot be stat'ed or the time is before 1970, as in php-src |
| `get_current_user()` | `get_current_user(): string` | The name of the script's owner from the user database (`getpwuid_r()`), or `""` when the executable cannot be stat'ed or its owner has no entry. |
| `getrusage()` | `getrusage(int $mode = 0): array\|false` | The resource usage of the process, or of its waited-for children when `$mode` is `1`, as php-src's seventeen `ru_*` integer entries in its order. `$mode` binds by PHP's `int` rules, `TypeError`, deprecations and `declare(strict_types=1)` included |
| `sys_getloadavg()` | `sys_getloadavg(): array\|false` | The system load averages over 1, 5 and 15 minutes as a list of three floats, or `false` when `getloadavg()` fails |
| `chroot()` | `chroot(string $directory): bool` | Change the root directory of the process to `$directory`, then move into it with `chdir("/")`, and answer `true`. When either step fails it warns `chroot(): <reason> (errno <n>)` with the system's error text and answers `false`; only a privileged process may change its root. A NUL byte in the path throws `ValueError`. PHP's CLI offers this function, while its web SAPIs do not |
| `cli_set_process_title()` | `cli_set_process_title(string $title): bool` | Set the process title that `ps` and `top` show, as PHP's CLI does on Linux and macOS: the title overwrites the area of the program's argument and environment strings, and NUL bytes pad the rest. A title that does not fit warns `cli_set_process_title had an error: Too long` and answers `false`; with `--php-version` 8.4 or lower it is shortened to fit, and it ends at a NUL byte, as in those versions. The arguments and the environment move to copies first, so `$argv`, `getopt()` and `getenv()` keep their values. PHP prepares the area at startup; elephc prepares it at the first title call, so a variable that `putenv()` replaced earlier can leave a shorter area |
| `cli_get_process_title()` | `cli_get_process_title(): ?string` | The title set last, or `""` before any. When the program has no argument area (a library build), it warns `cli_get_process_title had an error: Not initialized correctly` and answers `null` |
| `openlog()` | `openlog(string $prefix, int $flags, int $facility): true` | Open the connection to the system logger: `$prefix` starts every entry, `$flags` combines the `LOG_*` options (`LOG_PID`, `LOG_PERROR`, `LOG_NDELAY`, ...), and `$facility` is a `LOG_*` facility (`LOG_USER`, `LOG_LOCAL0`, ...). The C library reads the prefix up to a NUL byte; with `--php-version 8.6` a NUL byte throws `ValueError` |
| `syslog()` | `syslog(int $priority, string $message): true` | Send `$message` to the system logger at a `LOG_*` priority (`LOG_ERR`, `LOG_WARNING`, ...). Each line of the message is one entry, and the other control bytes are written as `\xNN`, unless [`syslog.filter`](#system-logger-directives) says otherwise. When no `openlog()` opened the log, the first `syslog()` opens it with the prefix `syslog.ident` (`php`) and the facility `syslog.facility` (`LOG_USER`), as PHP 8.5.13 and later do; with `--php-version` 8.1 to 8.3 the C library opens it under the name of the program, with the options and facility of the last `openlog()`, and with 8.0 the message ends at a NUL byte, as in those versions |
| `closelog()` | `closelog(): true` | Close the connection to the system logger; the next `syslog()` opens it again as described above. A program, or a `--web` request, that opened the log closes it when it ends; with `--php-version 8.0` the log stays open for the next request of the worker, as in that version |
| `mail()` | `mail(string $to, string $subject, string $message, array\|string $additional_headers = [], string $additional_params = ""): bool` | Send a message by piping it to the `sendmail_path` command. Headers are a string, or an array of names to a value or a list of values. Returns `true` when the command takes the message (exit status 0, or 75 for "queued"), and warns and returns `false` otherwise. A compile error on iOS, whose sandbox forbids spawning a process. See [Sending mail](#sending-mail) |
| `phpcredits()` | `phpcredits(int $flags = CREDITS_ALL): bool` | Print PHP 8.5's credits as the PHP CLI does, and return `true`. The `CREDITS_*` flags select the sections (bit 128 selects the websites team, which has no constant), and `CREDITS_FULLPAGE` adds nothing in text form. The text form is printed under `--web` too, as `phpinfo()` prints its table. Not available inside `eval()` |
| `phpversion()` | `phpversion(?string $extension = null): string\|false` | Get the targeted PHP language version, or one extension's version (`false` if it is not loaded) |
| `zend_version()` | `zend_version(): string` | Get the Zend Engine version for the compile target |
| `php_sapi_name()` | `php_sapi_name(): string` | Get the SAPI name (`"cli"`, or `"cli-server"` under `--web`) |
| `uniqid()` | `uniqid(string $prefix = "", bool $more_entropy = false): string` | Time-based identifier: the prefix, then 13 hexadecimal digits from the current seconds and microseconds; `$more_entropy` appends one random digit, a `.` and 8 decimals |
| `ini_restore()` | `ini_restore(string $option): void` | Restore a directive to its startup value: a no-op except for `memory_limit`, `include_path`, `max_execution_time`, `zend.assertions` and the `assert.*` directives, see below |
| `ini_alter()` | `ini_alter(string $option, string\|int\|float\|bool\|null $value): string\|false` | php-src's alias of `ini_set()`: the injected `ini_set()` answers it |
| `ini_parse_quantity()` | `ini_parse_quantity(string $shorthand): int` | Parse an INI byte quantity (`128M`, `0x10K`, `-1`) exactly as php-src's `zend_ini_parse_quantity()` does: prefixes, signs, whitespace, `k`/`m`/`g` multipliers and the overflow result, with php-src's `Invalid quantity …` warnings for what it reads leniently |
| `parse_ini_string()` | `parse_ini_string(string $ini_string, bool $process_sections = false, int $scanner_mode = INI_SCANNER_NORMAL): array\|false` | Parse ini text with php-src's scanner and grammar: sections, `name[]` and `name[key]` arrays, quoted strings, constants, `${NAME}` references, `\|` `&` `^` `~` `!` expressions, and the `INI_SCANNER_NORMAL`, `INI_SCANNER_RAW` and `INI_SCANNER_TYPED` modes. A syntax error warns with php-src's text and line and answers `false`. `$process_sections` and `$scanner_mode` bind by PHP's parameter rules, also for a value known only at run time: an array, an object or a resource (under `declare(strict_types=1)`, anything but a bool or an int) throws `TypeError`, and a coercive `null` binds after PHP's "Passing null" deprecation; see [`parse_ini_string()`](#parse_ini_string) |
| `parse_ini_file()` | `parse_ini_file(string $filename, bool $process_sections = false, int $scanner_mode = INI_SCANNER_NORMAL): array\|false` | Parse an ini file with the same scanner and grammar as `parse_ini_string()`, after opening it as PHP's `include` opens a file: through `include_path`, then beside the running script, and through the `php://`, `compress.zlib://`, `compress.bzip2://`, `php://filter/` and `phar://` wrappers, while URL wrappers are refused as under `allow_url_include=0`; see [`parse_ini_file()`](#parse_ini_file) |
| `highlight_string()` | `highlight_string(string $string, bool $return = false): string\|true` | Print PHP source as HTML coloured by the `highlight.*` directives, as PHP's `zend_highlight()` writes it, and answer `true`; with `$return`, answer that HTML instead. See [Source highlighting](#source-highlighting) |
| `highlight_file()` | `highlight_file(string $filename, bool $return = false): string\|bool` | `highlight_string()` for a file opened as PHP's `include` opens it, past a leading `#!` line; `false` and a `Failed opening '…' for highlighting` warning when it cannot be opened |
| `show_source()` | `show_source(string $filename, bool $return = false): string\|bool` | Alias of `highlight_file()`, whose diagnostics name `show_source()` |
| `php_strip_whitespace()` | `php_strip_whitespace(string $filename): string` | The file's source without comments, each run of whitespace folded into one space, as PHP's `zend_strip()` writes it; `""` when the file cannot be opened |
| `get_browser()` | `get_browser(?string $user_agent = null, bool $return_array = false): object\|array\|false` | The capabilities of a user agent from the browscap file the `browscap` directive names, loaded when the program starts; see [`get_browser()`](#get_browser) |
| `get_include_path()` | `get_include_path(): string\|false` | The `include_path` directive: `.` unless `--ini include_path=…` set another startup value |
| `set_include_path()` | `set_include_path(string $include_path): string\|false` | Set `include_path` and return the previous value; `false` for an empty path, and a `ValueError` for a NUL byte. `include` and `require` still resolve paths at compile time, and the stream functions' `$use_include_path` is not consulted, so the directive changes only where `parse_ini_file()`, `highlight_file()`, `show_source()` and `php_strip_whitespace()` look for a file |
| `set_time_limit()` | `set_time_limit(int $seconds): bool` | Set `max_execution_time` to `$seconds` and restart the CPU-time limit from zero; `0` (or a negative value) lifts it. Always `true`; a value PHP's `int` parameter refuses (`"abc"`, an array, an object, and under `declare(strict_types=1)` anything but an int) throws `TypeError` and leaves the limit as it was. A coercive `null` sets 0 after PHP's "Passing null" deprecation. See `max_execution_time` below |
| `assert()` | `assert(mixed $assertion, Throwable\|string\|null $description = null): bool` | Check an assertion while `zend.assertions` is above 0: `true` when it holds; otherwise a Throwable description is thrown as it is, and the call throws `AssertionError` (the description, or the source of the assertion), warns `assert(): … failed` and returns `false`, or ends the program, as `assert.exception`, `assert.warning` and `assert.bail` say. The description binds first, so an array, a resource, a Closure or an object without `__toString()` (under `strict_types`, anything but a string, a Throwable or null) throws `TypeError` even when the assertion holds. See the assertion directives below |
| `assert_options()` | `assert_options(int $option, mixed $value = null): mixed` | Deprecated since PHP 8.3. Read an `ASSERT_*` directive as an int (the callback as itself) and, with `$value`, store the new value as the directive's text, without the `ini_set()` deprecation. Any other option throws `ValueError` |
| `get_cfg_var()` | `get_cfg_var(string $option): string\|array\|false` | The configured value of a directive as `--ini` / `elephc.toml` gave it (the last one for a repeated name), or `false`. Outside `--web` it also answers the entries the PHP CLI configures itself (`display_errors` `1`, `html_errors` `0`, `implicit_flush` `1`, `output_buffering` `0`, `max_execution_time` `0`, `max_input_time` `-1`), which `--ini` overrides. Array entries (`name[]=value`) are not modeled and read as `false` |
| `php_ini_loaded_file()` | `php_ini_loaded_file(): string\|false` | `false`: a compiled program loads no php.ini |
| `php_ini_scanned_files()` | `php_ini_scanned_files(): string\|false` | `false`: no additional .ini directory is scanned |
| `error_get_last()` | `error_get_last(): ?array` | The last error that reached PHP's default error path, as `["type", "message", "file", "line"]`, or `null`. As in php-src, an error is recorded under `@` and when `error_reporting()` masks its level, and when a handler from `set_error_handler()` returns `false`, but not when the handler handles it. Diagnostics raised inside `eval()` are recorded too. The record is cleared at the end of every `--web` request |
| `error_clear_last()` | `error_clear_last(): void` | Forget the last error, so `error_get_last()` returns `null` until the next one |
| `register_shutdown_function()` | `register_shutdown_function(callable $callback, mixed ...$args): void` | Queue a callback, with the extra arguments, to run when the script ends: after the last statement, on `exit()`/`die()`, after an uncaught exception and after a fatal error, before destructors and the output-buffer flush, in registration order. A callback registered while the queue runs runs in the same pass; `exit()` inside one skips the rest. An exception escaping a callback is reported as uncaught and ends the queue, unless `set_exception_handler()` installed a handler: the handler receives it and the remaining callbacks still run. The callback is resolved where it is registered, so a private method named from inside its class works; a value that is not callable there raises PHP's `TypeError` with php-src's reason, except that a method that exists but that the registering scope cannot call reports `class C does not have a method "m"` instead of PHP's visibility or static-call reason. Extra arguments are positional; a named one from a string-keyed spread raises PHP's `ArgumentCountError`. Under `--web` the queue runs at the end of every request; with `--web-lifecycle=application` it runs once, when the worker shuts down. Not available inside `eval()`, through a run-time function name or as a first-class callable, and a `--emit phpext` extension never runs the queue |
| `register_tick_function()` | `register_tick_function(callable $callback, mixed ...$args): bool` | Add a callback, with the extra arguments, to the functions [`declare(ticks=N)`](./control-structures.md#ticks) code runs every N statements, and return `true`. The same callback may be registered more than once; one registered while the list runs runs in the same pass. The callback is resolved where it is registered, and a value that is not callable there raises PHP's `TypeError`, as for `register_shutdown_function()`. Extra arguments are positional; a named one from a string-keyed spread raises PHP's `ArgumentCountError`. Under `--web` the list and the tick counter are reset at the end of every request. Not available inside `eval()`, through a run-time function name or as a first-class callable |
| `unregister_tick_function()` | `unregister_tick_function(callable $callback): void` | Remove the first registered tick function that is the same callable, compared as PHP compares them: function and class names in any case, the called class of a static method, the object of an object method, and a Closure or an invokable object only with itself. Removing the tick function that is running raises PHP's `Error` "Registered tick function cannot be unregistered while it is being executed", after removing a later registration of the same callable. Two names of one class made with `class_alias()` count as two classes (#1584). Not available inside `eval()`, through a run-time function name or as a first-class callable |
| `dl()` | `dl(string $extension_filename): bool` | A compiled program has no PHP extension to load at runtime (extensions are linked at build time), so it answers as php-src does with `enable_dl` off: the warning `dl(): Dynamically loaded extensions aren't enabled` and `false` |
| `exec()` | `exec(string $command, &$output = null, &$result_code = null): string\|false` | Run a command and return its last line, without trailing white space. `$output` receives every line, appended to the array it already holds. See [Running commands](#running-commands) |
| `shell_exec()` | `shell_exec($command): string` | Execute via shell, return output |
| `system()` | `system(string $command, &$result_code = null): string\|false` | Run a command, print its output as it arrives and return its last line |
| `passthru()` | `passthru(string $command, &$result_code = null): ?false` | Run a command and print its output unchanged |
| `escapeshellarg()` | `escapeshellarg(string $arg): string` | Wrap a string in single quotes so the shell reads it as one argument, writing each `'` as `'\''` |
| `escapeshellcmd()` | `escapeshellcmd(string $command): string` | Backslash the shell metacharacters of a command line; a quote keeps its backslash unless a matching quote follows it |

### Running commands

`exec()`, `system()` and `passthru()` run a command with `/bin/sh`, wait for it and can report
its exit status:

```php
<?php
$last = exec("ls /etc", $files, $status);
echo count($files), " entries, the last is $last, exit status $status\n";
```

- `$output` keeps what the array already holds and continues from its next key; any other value
  is replaced by a new array. Each line loses its trailing white space.
- `$result_code` is the exit status, `127` when the shell does not find the command, and the
  number of the signal that killed the shell.
- `system()` and `passthru()` print through the output layer: `ob_start()` captures the text,
  and under `--web` it goes to the response. Inside `eval()` it is printed when the command ends.
- When no process can be started they warn, return `false` and set `$result_code` to `-1`.
- An empty command, or one with a NUL byte, throws PHP's `ValueError`.
- `$output` and `$result_code` must be plain variables in compiled code. A callback
  (`array_map('exec', $commands)`) or a first-class callable takes the command alone.

`escapeshellarg()` and `escapeshellcmd()` classify each byte with libc `mblen()` under the
active `LC_CTYPE`, as PHP does: a valid multibyte character is copied as it is, and a byte
that starts no valid character is dropped. A compiled program starts with PHP's
`LC_CTYPE=C.UTF-8` (or `C` where the C library has no such locale), so UTF-8 text survives
and stray bytes such as `"\xFF"` disappear until `setlocale()` selects another locale. On
macOS, as for PHP there, `mblen()` keeps a sequence that a string ends in the middle of and
joins it with the first bytes the next call classifies; glibc starts every call afresh. Both
throw PHP's `ValueError` for a NUL byte, for an argument longer than the platform's
`ARG_MAX` minus 3, and for an escaped result longer than `ARG_MAX` plus 1.

`phpcredits()` prints the text `php -r 'phpcredits();'` prints. Combine the `CREDITS_*`
flags to print only some sections:

```php
<?php
// "PHP Credits", then the PHP Group and the Quality Assurance team.
phpcredits(CREDITS_GROUP | CREDITS_QA);
```

`time_nanosleep()` sleeps once and answers the time left when a signal handler cuts the
sleep short; `time_sleep_until()` sleeps on to its target:

```php
<?php
// A quarter of a second, then true: no signal arrived.
var_dump(time_nanosleep(0, 250000000));
// Wakes half a second from now; a time already past warns and answers false.
var_dump(time_sleep_until(microtime(true) + 0.5));
```

`cli_set_process_title()` renames the process for `ps` and `top`, and `chroot()` confines
it to a directory tree when it runs with the privilege to do so:

```php
<?php
// ps now lists this process as "worker: idle".
if (cli_set_process_title("worker: idle")) {
    echo cli_get_process_title(), "\n"; // worker: idle
}
// Without the privilege, or without the directory, chroot() warns with the system's
// reason (silenced here by @) and answers false.
var_dump(@chroot("/srv/jail"));
```

`openlog()` names the entries `syslog()` sends to the system logger; `LOG_PERROR` also
copies them to stderr:

```php
<?php
openlog("billing", LOG_PID | LOG_PERROR, LOG_LOCAL0);
syslog(LOG_WARNING, "invoice 42 is overdue");
// Two entries: "retrying" and "attempt 2\x09of 3", the tab written as \x09.
syslog(LOG_INFO, "retrying\nattempt 2\tof 3");
closelog();
```

### System logger directives

| Directive | Default | Changeable | Meaning |
|---|---|---|---|
| `syslog.filter` | `no-ctrl` | `ini_set()`, `--ini` | The bytes an entry keeps. `no-ctrl` writes control bytes as `\xNN`, `ascii` also the bytes from `0x80`, `all` keeps both (and still writes `0x7f` as `\x7f`), and `raw` sends the message as it is, newlines included, up to its first NUL byte |
| `syslog.ident` | `php` | `--ini` | The prefix of a log that no `openlog()` opened |
| `syslog.facility` | `LOG_USER` | `--ini` | The facility of such a log, as `LOG_MAIL` or `mail` |

```php
<?php
openlog("import", LOG_PERROR, LOG_USER);
ini_set("syslog.filter", "ascii");
syslog(LOG_INFO, "café"); // import: caf\xc3\xa9
ini_restore("syslog.filter");
```

`ini_set()` answers `false` for an unknown filter and keeps the current one; an unknown filter or
facility in `--ini` keeps the default. A `--web` request starts with the startup filter. The
entries `mail.log=syslog` writes follow the same directives.

With `--php-version 8.0`, PHP also accepts a filter followed by a NUL byte (`"raw\0x"`); elephc
refuses it in every version.

## Sending mail

`mail()` works as on a Unix PHP: it writes the headers and the message to the standard input
of the `sendmail_path` command, which `/bin/sh` runs.

```php
<?php
$sent = mail(
    "ada@example.com",
    "Report ready",
    "The nightly report is ready.\r\n",
    ["From" => "reports@example.com", "X-Tag" => ["nightly", "report"]],
    "-freports@example.com",
);
echo $sent ? "queued" : "not sent", "\n";
```

- A control character in `$to` or `$subject` becomes a space, except in a folded header
  (`\r\n` followed by a space or a tab), and trailing white space is dropped.
- An array of headers is checked before anything runs: `To` and `Subject` are refused, a name
  must be printable ASCII without a colon, and a value may hold line breaks only as folds.
  A header RFC 2822 allows once (`From`, `Cc`, `Reply-To`, ...) takes a string only.
- A header string that starts with anything but a header name, or holds an empty line, warns
  and sends nothing.
- `$additional_params` goes through `escapeshellcmd()` and is appended to the command.

The directives come from [`--ini` or `elephc.toml`](../compiling/cli-reference.md#mail). They
are fixed at compile time, as they are for a running PHP script:

| Directive | Default | Meaning |
|---|---|---|
| `sendmail_path` | `/usr/sbin/sendmail -t -i` | The command that receives the message |
| `mail.force_extra_parameters` | none | Replaces `$additional_params` in every call |
| `mail.log` | none | Logs every call to a file, or to the system logger with the value `syslog` |
| `mail.add_x_header` | `0` | Adds `X-PHP-Originating-Script` with the script owner's user ID and the file name |
| `mail.cr_lf_mode` | `crlf` | The line separator: `crlf`, `lf` (which also converts the message), `mixed`, `os` or empty (all `\n`, message unchanged) |
| `mail.mixed_lf_and_crlf` | `0` | Separates lines with `\n` in `crlf` mode |

`SMTP`, `smtp_port` and `sendmail_from` are readable with `ini_get()` and have no effect, as in
PHP outside Windows.

An empty `sendmail_path` or `mail.force_extra_parameters` counts as unset with
`--php-version 8.6`: `mail()` then returns `false` without a warning, or keeps the call's
`$additional_params`. Up to 8.5 PHP runs the empty command and drops the parameters.

Older profiles keep their own rules. Before 8.5, `mail.cr_lf_mode` has no effect, only exit
status 0 of the command counts as sent (75 does not), and any other end returns `false` without
a warning. Before 8.2, `mail.mixed_lf_and_crlf` has no effect, and a header value may hold a
`\n` on its own.
`ini_get()` still reports both directives in those profiles, where PHP answers `false`.

When a list of header values holds several refused elements, PHP throws the last refusal and
chains the earlier ones as `getPrevious()`; elephc throws the last one alone.

## The environment and the CLI superglobals

`getenv()` reads the process environment live, so a `putenv()` made earlier in the
same program is visible to it:

```php
putenv("APP_MODE=debug");
echo getenv("APP_MODE");        // debug
putenv("APP_MODE");             // a bare name REMOVES the variable
var_dump(getenv("APP_MODE"));   // bool(false)
```

With no name, `getenv()` returns a snapshot of the environment. Elephc infers
`array<string, string>`, so a function can return it as `array` or `?array`.
The optional `$local_only` flag has no effect in the CLI SAPI, which reads
only the process environment.

```php
$env = getenv();
echo count($env), "\n";
echo $env["PATH"], "\n";
```

A value containing `=` is split on the **first** one, as PHP does, so a variable
whose value holds an `=` keeps its name and its whole value.

### `$_ENV` and `$_SERVER`

Both superglobals carry the environment in an ordinary compiled CLI program, and
`$_SERVER` carries PHP's own CLI keys on top of it:

| Key | Value |
|---|---|
| `argv` | the program's arguments, like `$argv` |
| `argc` | the argument count, like `$argc` |
| `PHP_SELF`, `SCRIPT_NAME`, `SCRIPT_FILENAME`, `PATH_TRANSLATED` | `$argv[0]` — a compiled program has no script at run time, so the thing that was actually invoked is the closest true answer |
| `DOCUMENT_ROOT` | `""` |
| `REQUEST_TIME`, `REQUEST_TIME_FLOAT` | the start time, as `time()` and `microtime(true)` |

The five request superglobals (`$_GET`, `$_POST`, `$_COOKIE`, `$_FILES`,
`$_REQUEST`) stay empty arrays, exactly as they are under `php` on the command
line. Under [`--web`](../beyond-php/web.md#request-input) `$_SERVER` describes the
HTTP request instead.

Seeding is pay-for-use: only the superglobals a program actually spells are built,
which is what PHP's `auto_globals_jit` does for the same reason.

`$_ENV` is populated only when `variables_order` contains `E`, and `$_SERVER` only when it
contains `S`; the CLI default `EGPCS` populates both, and an override without `E` leaves
`$_ENV` empty, as PHP does.

`$_ENV` and `$_SERVER` are **snapshots taken before the program ran**, so a later
`putenv()` does not reach them — only `getenv()`. PHP has the same asymmetry:

```php
putenv("LATE=1");
var_dump(getenv("LATE"));        // string(1) "1"
var_dump(isset($_ENV["LATE"]));  // bool(false)
```

Code run by `eval()` sees the same superglobals from every scope. A fragment
that names one the compiled program never spelled gets it created with these
same contents when the fragment starts; see
[Scope behavior](eval.md#scope-behavior) for how such a value is shared.

### `$GLOBALS`

A `$GLOBALS` read projects the global symbol table as a `string => mixed`
associative array. At the top level it contains every initialized top-level
variable; inside a function it contains the `global $name` aliases, the
superglobals spelled in that body, and every literal name the program creates
through `$GLOBALS['name']` or `global`. A name is listed only after the
statement that defines it has run, so a global created by a function appears
once that function executes. This is what lets an ordinary program hand the
global table to a function such as `array_merge_recursive()`:

```php
$root = simplexml_load_string('<root><child/></root>');
var_dump(array_merge_recursive($GLOBALS, $GLOBALS)["root"]);
```

A literal `$GLOBALS['name']` write updates the shared program storage from any
scope, including a name created only by a function. A same-named ordinary local
keeps its own value unless it is declared `global` or bound with a reference:

```php
$x = 1;
function update() {
    $GLOBALS["x"] = 5;          // updates the top-level $x
    $GLOBALS["new"] = 7;       // creates a program global
}
update();
echo $x, "|", $GLOBALS["new"];  // 5|7

$local =& $GLOBALS["x"];       // aliases the same storage
$local = 8;
```

A direct read of a name that was never defined emits PHP's `Warning: Undefined
global variable $name`; `isset()` and `??` remain silent. `unset($GLOBALS['name'])`
removes the binding, and `global $name` creates it with a `null` payload.

A fully dynamic key (`$GLOBALS[$name]`) is rejected at compile time because the
program-global symbols are selected by compile-time name. Nested element writes,
appends, compound assignments and `unset()` through a literal key
(`$GLOBALS['a'][0] = ...`) update the global array in place. `$GLOBALS` is not
listed by `get_defined_vars()`, matching its special engine role rather than a
normal variable.

### `getopt()`

`getopt()` follows php-src's parser rule for rule, quirks included:

```php
// ./tool -v -o out.txt --mode=fast input.txt
$options = getopt("vo:", ["mode:", "dry-run"], $rest);
// ["v" => false, "o" => "out.txt", "mode" => "fast"]
echo $argv[$rest];               // input.txt
```

- A flag answers `false`; an option given more than once answers a list of every value.
- A required value is the rest of the argument (`-oout.txt`, `-o=out.txt`, `--mode=fast`) or
  the next argument, even one that starts with `-`. An optional value (`::`) is only taken
  when it is attached, so `--mode fast` sets `mode` to `false` and stops at `fast`.
- Parsing stops at the first argument that is not an option, at a lone `-`, and after `--`;
  an unknown option is skipped.
- An option name that is an integer, such as `1` or `--42`, is an integer key.
- Each long option is converted to a string as PHP converts it: an array becomes `Array`
  with the `Array to string conversion` warning, an object goes through `__toString()`, and
  an object without one throws PHP's `Error`. The name ends at its first NUL byte, as in
  php-src.
- `$rest_index` is set to 1 before the long options are converted, so an error handler or
  a `__toString()` run by a conversion sees 1. A conversion that throws does not stop the
  call: the later conversions run no PHP code (an object becomes an empty name without its
  `__toString()`, an array becomes `Array` without calling the error handler), the
  arguments are parsed to the end, `$rest_index` gets its final value, and only then is the
  first exception thrown. A `$long_options` that is not an array throws its `TypeError`
  before `$rest_index` is touched.
- Like PHP's by-value parameter, the call's own reference to `$long_options` is released
  after `$rest_index` gets its final value: a destructor it runs sees that value, and if
  it throws, its exception is thrown instead, with a waiting conversion exception as its
  previous one.

It reads the arguments the program was started with, as the PHP CLI does: assigning
`$argv` or `$_SERVER['argv']` does not change what it parses. Under
[`--web`](../beyond-php/web.md) there are no program arguments: `getopt()` answers `false`
and sets `$rest_index` to 1, like PHP-FPM and `php -S`.

**Known incompatibility:** compiled with an `--ini variables_order=...` override that leaves
out `S`, PHP has no startup copy of the arguments and parses the global `$argv` as it stands
at the call (answering `false` when it is not an array). elephc still parses the program's
arguments.

`$rest_index` must be a plain variable, as for `similar_text()`'s `$percent`: an array
element or a property is a compile error. `getopt()` is not yet available inside `eval()`.

### `parse_ini_string()`

`parse_ini_string()` runs php-src's ini scanner and grammar, so a text parses, and fails, as it
does in PHP:

```php
const APP = "inventory";
$ini = <<<'INI'
[app]
name = APP
level = E_ALL & ~E_DEPRECATED
home = ${HOME}
INI;
$config = parse_ini_string($ini, true, INI_SCANNER_TYPED);
// ["app" => ["name" => "inventory", "level" => 22527, "home" => "/home/me"]]
```

- `INI_SCANNER_NORMAL` turns `true`, `on` and `yes` into `"1"` and `false`, `off`, `no`,
  `none` and `null` into `""`. `INI_SCANNER_TYPED` turns the same words into `true`, `false`
  and (for `null`) `null`, and an unquoted plain number (`42`, `-3`, `012`, `1.5`) into an int
  or a float; `1e3`, `0x1A` and an integer past `PHP_INT_MAX` stay strings, as in PHP.
  `INI_SCANNER_RAW` keeps every value as written. Any other mode warns `Invalid scanner mode`
  and answers `false`.
- A constant reads as its value: the program's own constants and PHP's predefined ones, a
  float at `precision` 14, an array as `Array` after the `Array to string conversion`
  warning. A name the compilation does not know stays as text.
- `${NAME}` reads the `get_cfg_var()` configuration first, then the environment, then the
  `:-` fallback, as in PHP.
- A syntax error warns `syntax error, unexpected …, expecting … in Unknown on line N` and
  answers `false`, as does nesting deeper than bison's stack (`memory exhausted`).
- The text ends at its first NUL byte, as in PHP.

**Known incompatibility:** the constants are the ones the compilation knows, so a constant
`define()` gives a value only at run time reads as its name, and a constant defined after the
call is already known before it.

### `parse_ini_file()`

`parse_ini_file()` parses a file with `parse_ini_string()`'s scanner and grammar, so the
sections flag, the scanner modes, constants and `${NAME}` references behave the same. It opens
the file the way PHP's `include` opens one, so a relative name does not depend on the working
directory alone:

```php
// config/app.ini sits beside this script; profiles/ is on the include_path.
$settings = parse_ini_file("config/app.ini", true, INI_SCANNER_TYPED);
set_include_path(__DIR__ . "/profiles" . PATH_SEPARATOR . get_include_path());
$profile = parse_ini_file("staging.ini", true);
```

- A plain name is looked up under each `include_path` entry, then beside the running script
  (inside `eval()`, beside the script that runs it). A `phar://archive.phar` entry serves the
  names inside that archive, as in PHP; a name that is a directory there (or an entry that
  cannot be read) stops the search with a failed open, as PHP's `url_stat` makes it the
  candidate, while an archive PHP's loader refuses is passed over. `./`, `../` and absolute names, and any
  name while `include_path` is empty, resolve against the working directory only. A name that
  resolves nowhere is tried against the working directory and warns `Failed to open stream:
  No such file or directory`, naming the path as PHP does.
- `php://memory` and `php://temp` read as an empty file, `php://stdout` and `php://stderr`
  read the descriptor, and `php://output` answers `false`. `php://stdin`, `php://input`,
  `php://fd/N` and a name PHP does not know warn and answer `false`, as for an include.
- `compress.zlib://`, `compress.bzip2://` and `php://filter/` read their inner resource the
  same way, through `include_path` and with the same refusals (an inner resource found in a
  `phar://` `include_path` entry is a phar stream, which the compress wrappers cannot cast, as
  in PHP); `phar://`, in any letter case, reads an entry of a phar, tar or zip archive.
- `data:`, `http://`, `https://`, `ftp://` and `ftps://` warn `... wrapper is disabled in the
  server configuration by allow_url_include=0`, `glob://` warns that it cannot open streams,
  a `file://` URL with a host warns `Remote host file access not supported`, and an unknown
  scheme warns `Unable to find the wrapper` twice before the name is tried as a path.
- A directory or another file that is not a regular file warns `Failed to open stream` and
  answers `false`. A read that fails raises PHP's `E_NOTICE` (`Read of N bytes failed with
  errno=...`) and answers `false`.
- An empty name or one holding a NUL byte throws `ValueError`, and so does a negative
  `php://temp/maxmemory:` size.

**Known incompatibilities:** a scheme registered with `stream_wrapper_register()` warns
`Failed to open stream: operation failed` without calling the wrapper
([#2943](https://github.com/illegalstudio/elephc/issues/2943)), a `phar://` entry that
does not open warns `operation failed` instead of PHP's `phar error: ...` text
([#2942](https://github.com/illegalstudio/elephc/issues/2942)), and the root of an archive
(`phar://conf.phar`, or a path that folds to it) does not open, where PHP reads the archive's
stub ([#2978](https://github.com/illegalstudio/elephc/issues/2978)). A call through a name
known only at run time (`$f = $name; $f($file)`, `array_map($name, ...)`, code that
`eval()` runs) reads the `phar://`, `compress.zlib://` and `compress.bzip2://` names only
when the program links their readers, as it does once it calls `parse_ini_file()` with a
name that can reach them; in any other program such a name fails to open. Like
`file_get_contents()`, `fopen()` and `include`, `parse_ini_file()` does not apply a
compile-time `open_basedir`, where PHP refuses a file outside it
([#2567](https://github.com/illegalstudio/elephc/issues/2567)).

### Source highlighting

`highlight_string()`, `highlight_file()` and `show_source()` write PHP source as HTML the way
PHP's `zend_highlight()` does, and `php_strip_whitespace()` writes it the way `zend_strip()`
does. Both read the source with PHP's own scanner, so every token gets the class PHP gives it:

```php
highlight_string('<?php echo "Hi"; // greet');
// <pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span>
// <span style="color: #007700">echo </span><span style="color: #DD0000">"Hi"</span>
// <span style="color: #007700">; </span><span style="color: #FF8000">// greet</span></code></pre>
// (one line in the real output)
ini_set("highlight.keyword", "purple");
$html = highlight_file(__DIR__ . "/example.php", true);
echo php_strip_whitespace(__DIR__ . "/example.php");
```

- The colours are the `highlight.comment`, `highlight.default`, `highlight.html`,
  `highlight.keyword` and `highlight.string` directives: PHP's defaults, or the startup values
  `--ini` / `elephc.toml` give. `ini_set()` stores any text and answers the previous one,
  `ini_get_all()` lists them under Core with access `7`, and, as in PHP, `ini_restore()` does
  not change them at run time; they return to their startup values at the end of every `--web`
  request.
- `<`, `>`, `&` and a tab (four spaces) are escaped, and the output is written as PHP writes
  it, one byte at a time, so a chunked output buffer sees the same writes.
- `$return` makes the call answer the HTML instead of printing it, through an output buffer of
  its own above the caller's; a flag known only at run time works too. `highlight_string()`
  runs with `error_reporting()` at `E_ERROR`, as in PHP, and puts the mask back afterwards.
- The arguments bind by PHP's parameter rules, left to right, in direct calls, through
  callables and inside `eval()`: `$string` / `$filename` takes a `Stringable` object through
  its `__toString()` and refuses an array or another object with a `TypeError`, a name with a
  NUL byte is refused before `$return` binds, and `$return` converts a scalar (`null` after
  PHP's deprecation). Under `strict_types=1` only a string and a `bool` bind.
- A file opens as `parse_ini_file()` opens one (see [`parse_ini_file()`](#parse_ini_file)):
  through `include_path`, beside the running script and through the same wrappers. A leading
  `#!` line is skipped through its newline, or the whole file when it has none.
  `highlight_string()` never skips one.
- A file that cannot be opened warns as the open does, then `highlight_file()` and
  `show_source()` warn `Failed opening '…' for highlighting` and answer `false`, and
  `php_strip_whitespace()` answers `""`. Those warnings reach the caller's output even in return
  mode, and like every stream warning they show a URL without its password
  (`http://...@host/x`), as in PHP. An empty name or a negative `php://temp/maxmemory:` size
  throws `ValueError` after the
  "Failed opening" warning, which a user error handler then does not see, as in PHP; a name with
  a NUL byte throws before any open.
- An output callback that throws while the HTML is written does not stop it: as in PHP, the
  call writes the rest and answers its usual result, that buffer and any user handler below it
  pass the bytes through unchanged from then on, and the exception is discarded. In return
  mode and in `php_strip_whitespace()` the text goes to the call's own buffer, which runs no
  callback.
- Return mode and `php_strip_whitespace()` inside a running output handler stop the program
  with PHP's fatal error `highlight_string(): Cannot use output buffering in output buffering
  display handlers` (naming the builtin called), with its location and `Stack trace:`: the open
  buffers are dropped, the shutdown functions run and the exit status is 255. Echo mode works
  there, its output discarded with the rest of the handler's.
- The scanner's one warning in this mode, `Octal escape sequence overflow \400 is greater than
  \377`, is an `E_COMPILE_WARNING`: it goes out between the tokens around it, names the calling
  line, never reaches a user error handler, and is recorded by `error_get_last()`.
- The four builtins work inside `eval()` and through a name known only at run time.

**Known incompatibilities:** PHP opens a new `<span>` whenever a token's colour is a different
string in memory, so two classes set to the same text by `ini_set()` with a value built at run
time get a span each; elephc compares the colours' text and gives them one. The open shares
`parse_ini_file()`'s limits: a scheme registered with `stream_wrapper_register()` is not called
([#2943](https://github.com/illegalstudio/elephc/issues/2943)) and `open_basedir` is not applied
([#2567](https://github.com/illegalstudio/elephc/issues/2567)). A diagnostic raised inside
`eval()` names the line that runs `eval()` rather than PHP's `eval()'d code` location.
Return mode and `php_strip_whitespace()` need an output buffer of their own, so with 64
buffers already open (elephc's `ob_start()` limit, which PHP does not have) they throw `Error`
`Unable to start output handler` instead of answering. The `Stack trace:` of the fatal inside
an output handler lists the frames elephc's traces list: not the builtin's own frame nor the
handler's `[internal function]` frame, and none at all in a program that neither throws nor
reads a backtrace. The source is scanned into a list of four 64-bit words per token before it
is written, charged against `memory_limit` together with the scanner's own list while it is
built (up to 64 bytes per token at the peak). PHP writes each token as it scans it, so a source
of many short tokens can stop with the `Allowed memory size` fatal under a limit PHP stays
within.

### `get_browser()`

`get_browser()` describes a user agent from a [browscap](https://browscap.org/) file. As in
PHP, the file is named by the `browscap` directive and read once, when the program starts,
before any script code runs; it is set at compile time with `--ini` or `elephc.toml`:

```bash
elephc build --ini browscap=/etc/php/browscap.ini app.php
```

```php
<?php
$browser = get_browser("Mozilla/5.0 (X11; Linux x86_64; rv:120.0) Gecko/20100101 Firefox/120.0", true);
echo $browser["browser"], " on ", $browser["platform"], "\n";
```

- The file is opened relative to the working directory of the running program, as PHP opens
  it relative to the working directory of the process. A `--web` server reads it once in its
  master process, before the workers start. A library (`--emit cdylib` or `staticlib`) reads it
  in `elephc_init()`, or at its first export call when the host skips `elephc_init()`. A PHP
  extension (`--emit phpext`) rejects an export that reaches `get_browser()`, like the other
  builtins outside its audited set.
- The file is parsed outside the program's heap, as PHP's persistent startup parse is:
  `--heap-size` and `memory_limit` do not bound its size, and loading it does not count in
  `memory_get_usage()` or `memory_get_peak_usage()`.
- The lookup is PHP's: a section named exactly like the lowercased agent, else the first one
  equal to it case aside, else the wildcard section (`*` and `?`) with the most literal bytes,
  else `Default Browser Capability Settings`, else `false`. The answer holds
  `browser_name_regex`, `browser_name_pattern`, `parent` and the lowercased keys of the section
  and its parents, as a `stdClass` or, with `$return_array`, an array.
- Without an agent, `get_browser()` reads `$_SERVER['HTTP_USER_AGENT']` as it was when the
  program started (the environment variable, when `variables_order` registers `$_SERVER`).
  Under `--web` it reads the current request's `User-Agent` header, in any spelling `$_SERVER`
  files as `HTTP_USER_AGENT` (`user_agent` too), the last one when several do.
- An unset or empty directive makes every call warn `browscap ini directive not set` and answer
  `false`. `ini_get('browscap')` reports the startup value and `ini_set()` refuses it, as PHP
  does for a `PHP_INI_SYSTEM` directive.
- The startup messages are PHP's: a file that cannot be opened, or a section that names itself as
  its parent, ends the program with status 254; a section name longer than 65535 bytes is
  skipped with a warning. They follow `display_errors` and `display_startup_errors`. A library
  prints the same messages but does not end its host: `elephc_init()` and every export then
  answer `ELEPHC_STATUS_RUNTIME_FAILURE`.

**Known incompatibilities:** under `--web` the agent comes only from the request's headers;
a server whose environment holds `HTTP_USER_AGENT` does not fall back to it for a request
without the header, as `php -S` would.

## PHP version surface

elephc targets a PHP **language profile** selected by `--php-version`
(`8.2`/`8.3`/`8.4`/`8.5`, default `8.5`), not a specific upstream patch release.
The whole version surface therefore reports `8.<minor>.0`:

| Symbol | `--php-version 8.5` | `--php-version 8.2` |
|---|---|---|
| `PHP_VERSION` | `"8.5.0"` | `"8.2.0"` |
| `PHP_VERSION_ID` | `80500` | `80200` |
| `PHP_MAJOR_VERSION` | `8` | `8` |
| `PHP_MINOR_VERSION` | `5` | `2` |
| `PHP_RELEASE_VERSION` | `0` | `0` |
| `PHP_EXTRA_VERSION` | `""` | `""` |
| `phpversion()` | `"8.5.0"` | `"8.2.0"` |
| `zend_version()` | `"4.5.0"` | `"4.2.0"` |

`PHP_VERSION_ID` uses PHP's formula, `major * 10000 + minor * 100 + release`
(reference PHP 8.5.6 reports `80506`), so the id and the string always agree.

This is the same rule the OPcache surface already applies:
`opcache_get_configuration()['version']['version']` reports `8.5.0` too, and the
two are guaranteed to match inside one binary.

**Divergence from reference PHP.** Reference PHP 8.5.6 reports `8.5.6`,
`80506`, `PHP_RELEASE_VERSION` `6` and Zend `4.5.6`. elephc has no patch release
to report — there is no PHP runtime inside the compiled binary — so the patch
component is `0`. Feature detection is unaffected: `PHP_VERSION_ID >= 80500`
answers exactly the question `--php-version 8.5` answers. `PHP_EXTRA_VERSION`
and `PHP_MAJOR_VERSION`/`PHP_MINOR_VERSION` match reference exactly.

**Why understate rather than claim the reference patch.** elephc's observable
surface is verified against a specific reference build, but that is not the same
as shipping that build's bug fixes: elephc is a reimplementation, not a PHP
runtime, so "our behavior matches 8.5.6" does not license the claim "we contain
every fix through 8.5.6". The two directions fail differently, and only one of
them fails safely:

| Reported | Code gating `>= 8.5.6` | Consequence |
|---|---|---|
| `8.5.0` | takes the OLD branch, applies a workaround | redundant work, harmless |
| `8.5.6` | takes the NEW branch, assumes a fix is present | breaks if elephc lacks it |

Understating makes callers do unnecessary work; overstating makes them skip
protections. The cost is real and worth knowing: a caller gating on a PATCH
version (`version_compare(PHP_VERSION, '8.5.6', '>=')`) sees this binary as older
than the behavior it actually implements. Gating on a MINOR version — by far the
common case — is unaffected. If elephc ever tracks patch-level fixes explicitly,
this choice should be revisited.

`phpversion($extension)` returns that same version string for a loaded
extension and `false` for anything else, matching reference PHP, where every
bundled extension reports the interpreter's own version. Membership is exactly
`extension_loaded()`'s — the same core set plus the bridges this binary links —
so `phpversion($e) !== false` and `extension_loaded($e)` always agree. Names are
compared case-insensitively, as in reference PHP.

### `PHP_SAPI` / `php_sapi_name()`

| Compile mode | Reported |
|---|---|
| default (CLI binary) | `"cli"` |
| `--web` / `--with-web` | `"cli-server"` |

`cli` matches reference PHP exactly. `cli-server` is elephc's documented choice
for `--web`: the binary embeds its own HTTP listener with no external web
server, no FastCGI channel and no module host, which is precisely what reference
PHP's built-in server is — and it is the only reference SAPI name that describes
a standalone PHP binary speaking HTTP. It matters because library code gates on
`PHP_SAPI === 'cli'` to tell a console run from a request; reporting `cli` under
`--web` would put every such library on the console path inside an HTTP request.

**Known caveat.** In reference PHP, `cli-server` is the *development* server, and
some libraries treat that name as a signal to enable development behavior —
verbose error pages, disabled caching, relaxed static-file handling. A `--web`
binary is not a development server, so a library keying on that connotation may
behave more loosely than intended. The alternative — inventing a SAPI name
outside php-src's vocabulary — trades this for a value no library recognizes at
all, and would break code that validates `PHP_SAPI` against the known set. If a
deployment hits the development-mode reading in practice, that trade is worth
reopening; the console-detection idiom, which is the dominant use by a wide
margin, answers correctly either way.

### `ini_restore()`

`ini_restore()` returns `void` (reference PHP returns `void` too). Every
compiled INI value is baked into the binary at compile time and cannot change at
runtime, so restoring one is an exact no-op rather than an approximation.
`memory_limit` is the exception: it is runtime-mutable through `ini_set()`, and
`ini_restore('memory_limit')` reinstalls the startup raw string and ceiling. A startup or
runtime limit above 1 GiB is reported verbatim, but the reserved arena is capped at 1 GiB,
the largest layout every supported target can address; an attempt to grow past the arena
keeps PHP's `Failed to set memory limit` warning and leaves the previous ceiling in place.
When the reserved arena is smaller than the compiled startup value, restore uses
the arena's actual startup ceiling instead of leaving a lowered limit in place,
and the reported string changes only after that restore succeeds.

`include_path` is runtime-mutable too: `set_include_path()`, `ini_set()` and
`ini_alter()` move it, `ini_restore('include_path')` reinstalls the startup value, and
`ini_get_all()` reports it in the Core rows with access `7`. As in php-src, `ini_set()` stores
a value that holds a NUL byte, which `set_include_path()` refuses with a `ValueError`. The
directive returns to its startup value at the end of every `--web` request.

The `highlight.*` colours are runtime-mutable through `ini_set()` and `ini_alter()`, but, as in
php-src, `ini_restore()` leaves them as they are: php registers them without a handler, which a
run-time restore refuses. See [Source highlighting](#source-highlighting).

`max_execution_time` is runtime-mutable as well, through `set_time_limit()`, `ini_set()` and
`ini_alter()`, and `ini_restore()` reinstalls the startup value (`0` unless `--ini
max_execution_time=…` sets another). As in php-src the directive keeps the text it was given
and reads its seconds as `strtol()` does, so `" 12x"` arms twelve seconds and `"abc"` none; a
value below zero or above 999999999 arms nothing. Setting it restarts the limit from zero. The
limit counts CPU time on `ITIMER_PROF`, like PHP on Linux and macOS, and a program that reaches
it ends with PHP's `Fatal error: Maximum execution time of N seconds exceeded` and status 255,
written where `display_errors` sends errors and only when `error_reporting` includes `E_ERROR`.
As in php-src, child processes (`exec()`, `proc_open()`, `pcntl_fork()`) start without the
timer, but `pcntl_exec()` keeps it: the program that replaces the process still receives the
signal when the remaining time runs out, and ends on it without PHP's error.
The differences from php-src:

- the error reports `in Unknown on line 0`, because the signal that ends the program does not
  know the statement it interrupted, and prints no `Stack trace:` block;
- the program ends at once, so shutdown functions, destructors, the output-buffer flush and
  `error_get_last()` never see the error;
- a `--with-monitoring` build counts user CPU time only (`ITIMER_VIRTUAL`), because its sampler
  owns `ITIMER_PROF`;
- a library (`--emit cdylib`, `staticlib` or `phpext`) and a `--web` application lifecycle never arm the
  limit, and a `--web` request writes the error to the server's stdout or stderr rather than the
  response. A request lifecycle arms the startup limit for each request, counts only the time
  that request runs, and returns the directive to its startup value when the request ends; an
  application lifecycle starts every request at the startup value.

### Assertions

**A compiled program runs its assertions unless it is built with `zend.assertions=-1`.** It
reads no `php.ini`, so `zend.assertions` starts from PHP's built-in default, `1`, as under
`php -n`, and not from the `-1` of PHP's `php.ini-production`. Code that production PHP compiles
without its `assert()` calls, as many libraries expect, runs every one of them in an elephc
binary built without a setting: each costs the time of its arguments, and a failing one throws
`AssertionError`. Build production binaries with
`--ini zend.assertions=-1`, or `"zend.assertions" = -1` in the `[ini]` table of `elephc.toml`
(see [Assertions](../compiling/cli-reference.md#assertions)).

`zend.assertions` and the deprecated `assert.active`, `assert.bail`, `assert.warning`,
`assert.exception` and `assert.callback` are runtime-mutable too, through `ini_set()`,
`ini_alter()`, `ini_restore()` and `assert_options()`, and `ini_get_all()` reports them in the
Core and standard rows with access `7`. As in php-src the switches keep the text they were
given and read it as `zend_ini_parse_bool()` does (`on`, `yes`, `true`, otherwise the
integer prefix), `zend.assertions` is parsed as a quantity, and `ini_set()` raises php-src's
`ini_set(): assert.X INI setting is deprecated` after storing a value that turns a switch away
from its default or sets a callback. `zend.assertions` cannot cross 0 at run time: php-src's
warning `zend.assertions may be completely enabled or disabled only in php.ini` and `false`.
A startup value from `--ini zend.assertions=-1` compiles every `assert()` call away, its
arguments included, as php does for a php.ini value; `0` keeps the calls but skips them and
their arguments. A `--web` request starts from the startup values.

When an assertion fails with a Throwable description, `assert()` throws that Throwable as it
is, with no callback and no bail. On any other failure it first calls the `assert.callback`
callback, as php-src does: with the file, the line, `null` and, when there is one, the whole
description (NUL bytes included), ignoring what it returns. A function name, a `Class::method`
string, an array callable, a closure and a first-class callable all work, and an empty or null
run-time value falls back to the startup callback. A value that cannot be called raises
php-src's `Invalid callback NAME, REASON` `Error`. That `Error`, or an exception the callback
throws, becomes the previous exception of the `AssertionError`; under `assert.exception=0` it
propagates from `assert()`, and the warning is skipped when an error handler would receive it.
Under `assert.bail`, the default `assert.exception=1` reports the `AssertionError`, with that
exception before it, as a fatal uncaught exception, runs the shutdown functions and exits with
status 255. With `assert.exception=0` the callback's exception is reported as
`Warning: Uncaught ...`, which follows `display_errors` (stderr included) and which `@`, an
`error_reporting()` mask without `E_WARNING` and `display_errors=0` hide; then the shutdown
functions run and the program exits with status 0.

The differences from php-src:

- the deprecations of startup values (`--ini assert.exception=0`) are printed by the compiler,
  not by the program at startup;
- the stack trace of an uncaught `AssertionError` has no `#0 … assert(…)` frame, and the trace
  of an exception the callback throws has no `[internal function]` frame for the call;
- `ini_get_all('standard')` lists only the `assert.*` directives;
- `ini_alter()` names `ini_set()` in its deprecation;
- a callback an error handler installs while the `assert.callback` deprecation runs is
  released when `ini_set()` stores its own value; php-src overwrites it without releasing it,
  so its destructor runs only at shutdown. An exception that destructor throws leaves
  `ini_set()` with the handler's exception, if any, as its previous;
- a description given to `assert()` in `eval()` is evaluated even while `zend.assertions` is 0,
  and one given to an `assert()` named only at run time or reached through
  `call_user_func_array()` with a run-time array (#3156) binds coercively under `strict_types`
  (php binds it by the calling file); an object of a class declared in `eval()` is converted
  instead of refused when it has no `__toString()`. `call_user_func('assert', ...)` with
  positional arguments, `call_user_func_array('assert', [...])` with a literal array and
  `$f = 'assert'; $f(...)` are compiled as direct calls and bind like php;
- a direct `assert()` resolves the callback when it fails, in the scope of the code that called
  it, as php-src does: a private method installed as an array callable is called from inside its
  class and refused outside (a `'Class::method'` or `'self::method'` string naming one is refused
  inside the class too, #2504). The forms the compiler binds to `assert()` itself
  (`call_user_func('assert', ...)` with positional arguments, `call_user_func_array('assert',
  [...])` with a literal array, a variable holding `'assert'`) are direct too. An `assert()`
  named only at run time, called from `eval()`, or reached through `call_user_func()` with named
  arguments or a spread or through `call_user_func_array()` with a run-time array (#3156) uses
  the callback as the code that installed it resolved it instead, where php resolves it in the
  caller's scope as well: a direct `assert_options()` call in its own scope, `ini_set()`,
  `ini_alter()` and `ini_restore()` in the global scope (#2824), the startup callback when
  `{main}` starts, and a callback stored by a call named only at run time or by `eval()` in the
  global scope;
- the `Invalid callback` text of a method that exists but cannot be accessed reads
  `class C does not have a method "m"`, and that of `self::`, `parent::` or `static::` outside a
  class `class "self" not found` (#3151);
- a callback object that replaces itself while it runs is released once its call returns, so its
  destructor runs then; php-src releases it inside the `assert_options()` or `ini_set()` call
  that replaces it;
- under `--web`, a callback object that calls `exit()` while `assert()` calls it is not destroyed
  when the request ends; php-src destroys it then (#3155);
- `error_get_last()` does not see that `Warning: Uncaught ...` report, as for every uncaught
  exception report (#2785).

### Availability

`zend_version()`, `php_sapi_name()` and `ini_restore()` are pay-for-use: they
are declared only in binaries whose source mentions them, exactly like
`ini_get()`/`ini_set()`/`ini_get_all()`. A program that declares its own
function of the same name keeps it.

Inside `eval()`, the interpreter has no access to `--php-version` or `--web` and
reports the default profile: `PHP_VERSION` `"8.5.0"`, `PHP_SAPI` `"cli"`. On a
default-profile CLI binary that is identical to the compiled surface.

`define()` returns `true` the first time a constant is defined at runtime. Duplicate attempts keep the first value, return `false`, and emit a suppressible runtime warning. `defined()` currently requires a string literal in AOT mode. The literal may name a global constant or a `Class::CONST` class, interface, trait-imported, or enum member; missing class-like types or members are `false`. Class-constant existence follows PHP visibility: public from any scope, private only from the declaring class, and protected from classes in the same inheritance family (a parent method can see a child's protected constant). Lookup stops at the first inherited declaration, so an inaccessible shadow does not fall through. `self::` and `parent::` use the lexical class, while `static::` dispatches on the runtime called class across the known AOT hierarchy. A trait constant is visible through each class using the trait (including transitive trait uses), but the trait name itself is not a valid `defined()` receiver. Using `self::` or `static::` without a class scope, or `parent::` without a parent scope, raises a catchable `Error`. Eval-mode class-constant names remain unresolved.

`php_uname()` supports PHP's standard one-character modes:

| Mode | Result |
|---|---|
| `"a"` | Full system line: system name, node name, release, version, machine |
| `"s"` | System name, matching `PHP_OS` (`"Darwin"` on macOS targets, `"Linux"` on Linux targets) |
| `"n"` | Network node name |
| `"r"` | Release |
| `"v"` | Version |
| `"m"` | Machine hardware name |

## Date and time

| Function | Signature | Description |
|---|---|---|
| `date()` | `date($format [, $timestamp]): string` | Format a timestamp (or the current time) in the default timezone using the specifiers below. |
| `gmdate()` | `gmdate($format [, $timestamp]): string` | Same as `date()` but formats in UTC, so the result is independent of the configured timezone. |

`date()`, `gmdate()`, `getdate()` and `localtime()` accept every 64-bit timestamp, like PHP: they never depend on libc's `gmtime`/`localtime` succeeding. `date('Y-m-d', PHP_INT_MAX)` is `292277026596-12-04`, years past 9999 print all their digits, negative years print with PHP's widths (`Y` `-0001`, `y` `-1`, `c`/`r` `-001`), and `U` is signed. Passing `-1` formats 1969-12-31 23:59:59 (an omitted or `null` timestamp is the only way to ask for "now"). For local time at timestamps beyond libc's range the UTC offset and DST flag are those of the same calendar date in an equivalent year (the Gregorian calendar repeats every 400 years), which PHP only approximates for timestamps near `PHP_INT_MIN`/`PHP_INT_MAX` in zones other than UTC.

Remaining differences: `idate()` is `(int) date()`, so it does not truncate to 32 bits or return `false` for `-1` as PHP does for years beyond the `int` range, and `mktime()`/`gmmktime()` still normalize through libc's `int` year.
| `idate()` | `idate($format [, $timestamp]): int` | Like `date()` for a single integer-valued specifier, returning an `int` instead of a string (e.g. `idate("Y")`, `idate("U")`). Equivalent to `(int) date($format, $timestamp)`. |
| `date_default_timezone_set()` | `date_default_timezone_set($timezoneId): bool` | Set the default timezone used by `date()` (and `DateTime::format()`). Accepts any IANA identifier (e.g. `"Europe/Paris"`, `"UTC"`); the UTC offset and daylight-saving transitions are resolved from the system timezone database. Returns `true`. |
| `date_default_timezone_get()` | `date_default_timezone_get(): string` | Return the current default timezone identifier (defaults to `"UTC"` when none has been set). |
| `mktime()` | `mktime($h, $m, $s, $mon, $day, $yr): int` | Create a timestamp from components, interpreted in the default timezone. |
| `gmmktime()` | `gmmktime($h, $m, $s, $mon, $day, $yr): int` | Like `mktime()` but interprets the components as UTC (independent of the default timezone). |
| `checkdate()` | `checkdate($month, $day, $year): bool` | Validate a Gregorian date — leap-year aware; month 1–12, day within the month, year 1–32767. |
| `getdate()` | `getdate($timestamp = time()): array` | Decompose a timestamp into an associative array: `seconds`, `minutes`, `hours`, `mday`, `wday`, `mon`, `year`, `yday`, `weekday`, `month`, and `0` (the timestamp). |
| `localtime()` | `localtime($timestamp = time(), $associative = false): array` | Decompose a timestamp into the raw `struct tm` fields — numeric-indexed `0`–`8` by default, or `tm_sec`…`tm_isdst` keys when `$associative` is true (`tm_mon` is 0-based, `tm_year` is years since 1900). |
| `gettimeofday()` | `gettimeofday($as_float = false): array\|float` | Current time as `['sec' => int, 'usec' => int, 'minuteswest' => int, 'dsttime' => int]` (minuteswest/dsttime from the default zone), or a float of seconds when `$as_float` is true. `usec` is derived from `microtime()`. |
| `strftime()` / `gmstrftime()` | `strftime($format [, $timestamp]): string` | Format a timestamp with C `strftime` `%`-specifiers (deprecated in PHP 8.1). Specifiers match PHP exactly, including the week numbers `%U` (Sunday-based), `%W` (Monday-based) and `%V` (ISO), the space-padded `%e`/`%k`/`%l`, `%c` (with its space-padded day), and the two-digit ISO year `%g`. `%x`/`%X` use the default C-locale forms (`%m/%d/%y`, `%H:%M:%S`). One known difference: `%P` yields lowercase `am`/`pm` here, whereas PHP's `strftime` emits a literal `P` (it never implemented the GNU lowercase extension). `gmstrftime()` formats in UTC. |
| `strptime()` | `strptime($timestamp, $format): array\|false` | Inverse of `strftime()`: parse a string against C `strftime` `%`-specifiers (`%Y %y %m %d %e %H %M %S %j %B %b %h %A %a %p %P`, the week specifiers `%u %w %U %W %V` and the timezone specifiers `%z`/`%Z` (consumed but not used to build the instant), plus `%n`/`%t` and `%%`) into a `struct tm` array (`tm_sec`/`tm_min`/`tm_hour`/`tm_mday`/`tm_mon` 0-based/`tm_year` since 1900/`tm_wday`/`tm_yday`/`unparsed`), or `false` on mismatch. Deprecated in PHP 8.1. |
| `strtotime()` | `strtotime($datetime [, $baseTimestamp]): int\|false` | Parse a date/time string into a Unix timestamp. Supports ISO dates (a one-digit month or day, as in `"2020-1-5"`, is accepted like PHP), time-only, relative offsets, named weekdays, bare keywords, and the `@<timestamp>` epoch form. An epoch takes an optional `-`, a fraction of 1 to 6 digits (a negative fractional value floors, so `"@-5.5"` is `-6`), and one trailing timezone token that PHP ignores (`"@123 UTC"`, `"@123abc"`); a relative offset, time, zone identifier, or strtotime keyword after the epoch is not evaluated and returns `false`. When `$baseTimestamp` is given, relative/keyword/time-only forms resolve against it instead of the current time. An ISO field outside its range (month > 12, day > 31, hour > 24, minute > 59, second > 60) returns `false`, matching PHP; in-range calendar overflow such as `"2026-02-30"` is still normalized. Returns `false` on failure (use `=== false`; `-1` is the valid timestamp one second before the epoch). |

When `date_default_timezone_set()` has not been called, the default timezone is **UTC** (matching PHP), so `date()`, `strtotime()`, `mktime()`, and `DateTime` produce host-independent output rather than following the build machine's local zone.

Procedural date/time aliases (`date_create`, `date_create_immutable`, `date_create_from_format`, `date_create_immutable_from_format`, `date_diff`, `date_format`, `date_add`, `date_sub`, `date_modify`, `date_timestamp_get`, `date_timestamp_set`, `date_timezone_get`, `date_timezone_set`, `date_offset_get`, `date_date_set`, `date_isodate_set`, `date_time_set`, `date_interval_format`, `date_interval_create_from_date_string`, `date_parse`, `date_parse_from_format`, `date_get_last_errors`, `date_sun_info`, `date_sunrise`, `date_sunset`, `strptime`, `idate`, `gettimeofday`, `strftime`, `gmstrftime`, `timezone_open`, `timezone_identifiers_list`, `timezone_name_get`, `timezone_offset_get`, `timezone_name_from_abbr`, `timezone_location_get`, `timezone_transitions_get`, `timezone_abbreviations_list`, `timezone_version_get`) are recognized by `function_exists()` even though the name resolver rewrites them into OOP calls or built-in expressions. The comparison is case-insensitive and accepts one leading `\` (`function_exists('\idate')` is `true`), but the aliases live in the global namespace only, so a qualified spelling such as `'\foo\bar\idate'` is `false`, as in PHP. The name may be a variable: a literal const-folds and any other `string` expression is matched at run time against the same set.

`date()` and `gmdate()` support these format specifiers (any other character is copied through verbatim):

| Specifier | Output |
|---|---|
| `Y` / `y` | 4-digit year / 2-digit year |
| `m` / `n` | month 01–12 / 1–12 |
| `d` / `j` | day of month 01–31 / 1–31 |
| `D` / `l` | short weekday name (`Mon`) / full weekday name (`Monday`) |
| `N` / `w` | ISO weekday 1–7 (Mon=1) / numeric weekday 0–6 (Sun=0) |
| `F` / `M` | full month name (`January`) / short month name (`Jan`) |
| `H` / `G` | hour 00–23 / 0–23 |
| `h` / `g` | hour 01–12 / 1–12 |
| `i` / `s` | minutes 00–59 / seconds 00–59 |
| `A` / `a` | `AM`/`PM` / `am`/`pm` |
| `S` | English ordinal suffix for the day of month (`st`, `nd`, `rd`, `th`) |
| `z` | day of year, 0–365 |
| `W` / `o` | ISO-8601 week number (01–53) / ISO-8601 week-numbering year |
| `t` | number of days in the month, 28–31 |
| `L` | leap year flag, `1` or `0` |
| `U` | Unix timestamp |
| `O` / `P` | UTC offset `±hhmm` (`+0200`) / `±hh:mm` (`+02:00`) |
| `p` | like `P`, but the literal `Z` when the offset is zero |
| `Z` | UTC offset in seconds, `-43200`–`50400` (`7200`, `-18000`) |
| `B` | Swatch Internet Time, `000`–`999` beats of the UTC+1 day |
| `T` / `e` | timezone abbreviation (`CEST`) / identifier (`Europe/Paris`); `gmdate()` reports `UTC` |
| `I` | daylight-saving flag, `1` if DST is in effect at the instant, else `0` |
| `c` / `r` | ISO 8601 datetime (`2024-07-01T14:00:00+02:00`) / RFC 2822 datetime (`Mon, 01 Jul 2024 14:00:00 +0200`) |
| `u` / `v` | microseconds / milliseconds; always `000000` / `000` (whole-second timestamps) |
| `X` / `x` | expanded ISO-8601 year — `X` is always signed (`+2024`); `x` is signed only outside `[0, 9999]` (`1970`, `+10000`, `-0005`) |

The predefined `DATE_*` constants (`DATE_ATOM`, `DATE_RFC2822`, `DATE_RFC3339_EXTENDED`, and the rest of PHP's set) hold these format strings. Each value matches the `DateTimeInterface` constant of the same suffix. See [Format constants](datetime.md#format-constants).

A backslash escapes the next character so it is emitted literally instead of being treated as a specifier (e.g. `date('Y-m-d\TH:i:s')` → `2023-11-14T22:13:20`). Use single-quoted format strings so PHP's double-quoted escapes (`\t`, `\n`, …) don't interfere. (A lone trailing backslash emits nothing, rather than PHP's NUL byte.)

`strtotime()` accepts the following shapes (input is case-insensitive for keywords/unit names/weekday names, and leading/trailing ASCII whitespace is trimmed):

- **ISO date / datetime**: `YYYY-MM-DD`, `YYYY-MM-DD HH:MM`, `YYYY-MM-DD HH:MM:SS`, `YYYY-MM-DDTHH:MM`, or `YYYY-MM-DDTHH:MM:SS`. Lowercase `t` is also accepted as the date/time separator, and the month and day may have one digit (`"2020-1-5"`, `"2020-1-5 10:30"`).
- **`@<timestamp>`**: a UNIX timestamp (e.g. `"@1700000000"`), returned verbatim (UTC), independent of the current time. An optional `-` (not `+`) and a fraction of 1 to 6 digits are accepted; the fraction truncates, except that a negative value floors (`"@-5.5"` is `-6`). One trailing timezone token that PHP ignores may follow (`"@123 UTC"`, `"@123abc"`, `"@123 (UTC)"`); anything PHP would evaluate there (an offset, a time, a zone identifier, a keyword) returns `false`. An integer part outside the 64-bit range returns `false`, while a fraction that floors below `PHP_INT_MIN` wraps to `PHP_INT_MAX` (`"@-9223372036854775808.5"`), exactly as PHP 8.5 does.
- **American `M/D/Y`**: `MM/DD/YYYY` or single-digit `M/D/Y`, with an optional `HH:MM[:SS]` time suffix (e.g. `"12/25/2024"`, `"6/15/2024 8:05"`). A 2-digit year windows to 2000–2069 (`0`–`69`) or 1970–1999 (`70`–`99`). Month must be `<= 12` and day `<= 31`.
- **Textual dates**: `D Month Y` (`"25 December 2024"`) or `Month D[,] Y` (`"December 25, 2024"`, `"July 4 2024"`), with full or 3-letter month names (case-insensitive) and an optional `HH:MM[:SS]` time suffix. The day is not range-checked, so `"31 feb 2024"` normalizes to March 2 as in PHP. A 2-digit year follows the same windowing as slash dates.
- **Bare keywords**: `now`, `today`, `tomorrow`, `yesterday`, `midnight`, `noon`. (`midnight` is an alias for `today`.)
- **Time-only**: `H:MM`, `HH:MM`, `H:MM:SS`, `HH:MM:SS`, combined with today's date.
- **Relative offsets**: `[+-]?N unit [N unit ...]`, `a/an unit`, and `N unit ago` / `a/an unit ago` (negates the whole expression). Units: `sec(s)`, `second(s)`, `min(s)`, `minute(s)`, `hour(s)`, `day(s)`, `week(s)`, `month(s)`, `year(s)`. Composite forms like `"+1 day 2 hours"`, `"an hour"`, and `"a day ago"` are supported. Day/week offsets honor DST through libc `mktime` normalization.
- **Relative units**: `this <unit>` (no change), `next <unit>` (+1), and `last <unit>` (-1) for the units `second`, `minute`, `hour`, `day`, `week`, `month`, `year` (e.g. `"next month"`, `"last year"`, `"this hour"`, `"next week"`), preserving the time of day with calendar arithmetic. The `week` unit is Monday-anchored, matching PHP.
- **Named weekdays**: `Monday`..`Sunday` and 3-letter abbreviations `Mon`..`Sun`. Modifiers: `next <weekday>` (next future occurrence; today + 7 if today matches), `last <weekday>` (most recent past; today - 7 if today matches), `this <weekday>` (delta may be zero when today matches). Result is midnight of the target day.
- **`first/last day of <modifier> month`**: `this`, `next`, `last`/`previous`/`prev` select the month; `first day of` sets the 1st and `last day of` the final day. The time of day is preserved (e.g. `"last day of next month"`).
- **`<ordinal> <weekday> of <modifier> month`**: `first`..`fifth` or `last` of a named weekday (e.g. `"first monday of next month"`, `"last friday of this month"`, `"third tuesday of next month"`). A `fifth` occurrence that overflows rolls into the next month; the time resets to midnight.

An ISO 8601 datetime may carry a trailing explicit timezone: a **numeric UTC offset** `+HH:MM`, `-HH:MM`, `+HHMM` (optionally space-separated), `Z`, or the words `UTC`/`GMT` (e.g. `"2024-06-15T12:00:00+02:00"`, `"2024-06-15 12:00:00 +0200"`, `"...Z"`, `"... UTC"`). The wall-clock is then interpreted at that offset (`Z`/`UTC`/`GMT` = UTC offset 0), overriding the configured default zone. A trailing **IANA zone name** is also accepted (e.g. `"2024-06-15 12:00:00 America/New_York"`): the date/time is interpreted in that zone with full daylight-saving handling resolved from the system timezone database (so the example is `12:00` EDT = `16:00` UTC), and the previous default zone is restored afterwards. The zone name is the final space-separated token, distinguished from the time by containing a letter, so a bare `"YYYY-MM-DD HH:MM:SS"` is unaffected. Bare ordinal weekdays without `of <month>` (`"first monday"`) are not accepted (use `next monday` or the `of <month>` form). Malformed input returns `false` (use `=== false` to detect failure). Pre-1900 year handling is described under [Date and Time](datetime.md).

## JSON

| Function | Signature | Description |
|---|---|---|
| `json_encode()` | `json_encode($value, $flags = 0, $depth = 512): string\|false` | Encode as JSON. Supports int, float, string, bool, null, arrays, mixed payloads, and objects (public properties + `JsonSerializable::jsonSerialize()` dispatch). Multibyte UTF-8 characters are escaped to lowercase-hex `\uXXXX` by default (`é` → `\u00e9`, surrogate pairs for codepoints ≥ U+10000), while the `JSON_HEX_*` replacements use PHP's literal uppercase-hex forms (`<` → `\u003C`). `$flags` observes `JSON_UNESCAPED_SLASHES`, `JSON_UNESCAPED_UNICODE`, `JSON_UNESCAPED_LINE_TERMINATORS`, `JSON_PRETTY_PRINT`, `JSON_FORCE_OBJECT`, `JSON_NUMERIC_CHECK`, `JSON_PRESERVE_ZERO_FRACTION`, `JSON_HEX_TAG`, `JSON_HEX_AMP`, `JSON_HEX_APOS`, `JSON_HEX_QUOT`, `JSON_PARTIAL_OUTPUT_ON_ERROR`, and `JSON_THROW_ON_ERROR` (Inf/NaN trigger `JSON_ERROR_INF_OR_NAN`, and `$depth` overrun triggers `JSON_ERROR_DEPTH`; the throw flag promotes both to `JsonException`, while partial-output keeps the substituted JSON string). `$depth` defaults to 512 and is enforced for every container encoder (assoc arrays, indexed arrays, objects). The remaining `JSON_INVALID_UTF8_*` flags are accepted and observed for malformed UTF-8 strings. |
| `json_decode()` | `json_decode($json, $associative = null, $depth = 512, $flags = 0): mixed` | Full structural decoder. Returns a boxed `Mixed` cell whose runtime tag matches the decoded JSON value (null/bool/int/float/string/array/object). For JSON objects, `$associative` selects the shape: the PHP default (`null`/`false`) returns a `stdClass` instance whose properties are accessible with `$obj->name`; `true` returns an associative array indexable with `$obj["name"]`. Property access on the decoded `Mixed` is supported directly — codegen unboxes the cell, checks the stdClass class_id, and routes through the dynamic-property hash. `$depth` is enforced (`JSON_ERROR_DEPTH` on overflow). Failed decodes of nonempty input record Elephc one-based line/column data for `json_last_error_msg()` and `JSON_THROW_ON_ERROR`. `$flags` observes `JSON_THROW_ON_ERROR` (raises `JsonException` on syntax/depth failure) and `JSON_BIGINT_AS_STRING` (integer tokens overflowing PHP_INT return as preserved-digit strings instead of wrapping through `__rt_atoi`). |
| `json_last_error()` | `json_last_error(): int` | Returns the runtime's last JSON error code (`JSON_ERROR_*`). |
| `json_last_error_msg()` | `json_last_error_msg(): string` | Returns the PHP-compatible message for `json_last_error()` (e.g. `"No error"`, `"Syntax error"`). After nonempty `json_decode()` or `json_validate()` failures, Elephc adds a `" near location line:column"` suffix while numeric error codes stay unchanged. Empty input has no suffix. Coordinates follow PHP 8.6 token positions and count Unicode code points rather than bytes; unterminated strings and string control/UTF-8/UTF-16 errors point at the opening quote. PHP 8.2-8.5 itself returns only the base message. |
| `json_validate()` | `json_validate($json, $depth = 512, $flags = 0): bool` | RFC 8259 validator. Returns whether `$json` is syntactically valid, sets `json_last_error()` on failure, and accepts only `0` or `JSON_INVALID_UTF8_IGNORE` for `$flags` (matching PHP 8.3). Nonempty failures include the same Elephc location suffix as decode; empty input returns `"Syntax error"` without a location. |

### Constants

The full PHP `JSON_*` family is exposed and can be combined with the bitwise OR operator to build flag arguments.

| Encoding flags | Value | Decoding flags | Value |
|---|---|---|---|
| `JSON_HEX_TAG` | 1 | `JSON_OBJECT_AS_ARRAY` | 1 |
| `JSON_HEX_AMP` | 2 | `JSON_BIGINT_AS_STRING` | 2 |
| `JSON_HEX_APOS` | 4 | | |
| `JSON_HEX_QUOT` | 8 | | |
| `JSON_FORCE_OBJECT` | 16 | | |
| `JSON_NUMERIC_CHECK` | 32 | | |
| `JSON_UNESCAPED_SLASHES` | 64 | | |
| `JSON_PRETTY_PRINT` | 128 | | |
| `JSON_UNESCAPED_UNICODE` | 256 | | |
| `JSON_PARTIAL_OUTPUT_ON_ERROR` | 512 | | |
| `JSON_PRESERVE_ZERO_FRACTION` | 1024 | | |
| `JSON_UNESCAPED_LINE_TERMINATORS` | 2048 | | |
| `JSON_INVALID_UTF8_IGNORE` | 1048576 | | |
| `JSON_INVALID_UTF8_SUBSTITUTE` | 2097152 | | |
| `JSON_THROW_ON_ERROR` | 4194304 | | |

| Error code | Value | Error code | Value |
|---|---|---|---|
| `JSON_ERROR_NONE` | 0 | `JSON_ERROR_RECURSION` | 6 |
| `JSON_ERROR_DEPTH` | 1 | `JSON_ERROR_INF_OR_NAN` | 7 |
| `JSON_ERROR_STATE_MISMATCH` | 2 | `JSON_ERROR_UNSUPPORTED_TYPE` | 8 |
| `JSON_ERROR_CTRL_CHAR` | 3 | `JSON_ERROR_INVALID_PROPERTY_NAME` | 9 |
| `JSON_ERROR_SYNTAX` | 4 | `JSON_ERROR_UTF16` | 10 |
| `JSON_ERROR_UTF8` | 5 | `JSON_ERROR_NON_BACKED_ENUM` | 11 |

`JSON_UNESCAPED_LINE_TERMINATORS` keeps U+2028 (line separator) and U+2029
(paragraph separator) literal only when combined with `JSON_UNESCAPED_UNICODE`.
Without both flags, those characters use `\u2028` and `\u2029` escapes,
including in object keys and nested values.

Backed enum cases encode as their integer or string backing value, including in
nested containers. An enum implementing `JsonSerializable` uses `jsonSerialize()`
instead, for both unit and backed cases. If it returns the enum receiver itself,
the result exposes `name`, followed by `value` for backed cases. The serializer
runs once and the result consumes one object depth level.

Encoding a unit enum without `JsonSerializable` fails with
`JSON_ERROR_NON_BACKED_ENUM` (11) and the message
`"Non-backed enums have no default serialization"`.
`JSON_PARTIAL_OUTPUT_ON_ERROR` substitutes `0`, including in containers, and
takes precedence over `JSON_THROW_ON_ERROR`. Without partial output, the throw
flag raises `JsonException` with code 11.

### Classes and interfaces

| Symbol | Kind | Description |
|---|---|---|
| `JsonSerializable` | Interface | Implementing classes can override `jsonSerialize(): mixed`; `json_encode()` dispatches to it instead of walking public properties. |
| `Error` | Class | Base PHP error throwable with `message: string`, `code: int`, `previous: ?Throwable`, `__construct(string $message = "", int $code = 0, ?Throwable $previous = null)`, and the standard `Throwable` methods. `FiberError` extends this class. |
| `UnhandledMatchError` | Class | `extends Error` and inherits its constructor and standard `Throwable` API. Explicit instances can be thrown and caught; an implicit unmatched `match` currently remains a fatal runtime error. |
| `Exception` | Class | Base PHP exception with `message: string`, `code: int`, `previous: ?Throwable`, `__construct(string $message = "", int $code = 0, ?Throwable $previous = null)`, and the standard `Throwable` methods. |
| `RuntimeException` | Class | `extends Exception`. Standard PHP "runtime errors" base class. |
| `JsonException` | Class | `extends RuntimeException`. Carries the originating `JSON_ERROR_*` code; `getCode()` returns it (e.g. 4 = SYNTAX, 1 = DEPTH, 10 = UTF16, 7 = INF_OR_NAN). |
| `stdClass` | Class | Dynamic-property container. `$obj = new stdClass(); $obj->name = "x";` works for any property name; storage is a backing hash on the instance. `json_decode($json)` returns stdClass by default (PHP semantics); pass `assoc: true` to get an associative array. |

Encoding rules for objects:

- Classes that **implement `JsonSerializable`** dispatch to `$this->jsonSerialize()` and the returned value is encoded recursively. If the serializer returns its own receiver (`$this`), the receiver's **public** properties are walked once instead of re-entering the serializer; enum self-returns expose `name` and `value` as described above.
- Classes that **do not** implement `JsonSerializable` are encoded as a JSON object whose keys are the **public** properties (private and protected properties are skipped), in declaration order, including inherited public properties.

### Current limitations

- `json_decode()` is a full checked structural decoder: every JSON value type round-trips through a real recursive-descent parser into a boxed `Mixed` cell, and valid input completes without a separate full-buffer validation pass. After a structural syntax failure, the shared validator identifies the failing token in the original source before the location is materialized. Nonempty decode and validate failures also record the source offset and format the Elephc location suffix (`near location line:column`) for `json_last_error_msg()` and `JsonException` messages without changing `json_last_error()` codes. `null` → `Mixed(null)`, `true`/`false` → `Mixed(bool)`, integers → `Mixed(int)`, floats → `Mixed(float)`, strings → `Mixed(str)` with full escape decoding (`\"`, `\\`, `\/`, `\b`, `\f`, `\n`, `\r`, `\t`, `\uXXXX` including surrogate pairs), arrays → `Mixed(array<Mixed>)` with each element recursively decoded, and objects → either a `stdClass` instance (PHP default, `assoc=false`/`null`) or `Mixed(assoc)` (`assoc=true`). The associativity flag is threaded through `_json_decode_assoc` so nested objects share the caller's choice. Container parsing uses a depth-and-string-aware boundary scanner so commas and brackets inside string values never confuse the element/pair detection. Property access (`$obj->name`), `[]` indexing (`$arr["k"]`, `$arr[0]`), and `count()` all work directly on Mixed-typed `json_decode` results: codegen routes through `__rt_mixed_property_get` / `__rt_mixed_array_get` / `__rt_mixed_count` which unbox the cell, dispatch by runtime tag (indexed array / assoc / stdClass), and re-box typed payloads back into a Mixed cell. Missing keys, out-of-bounds indices, and unknown properties all return `Mixed(null)` instead of erroring, mirroring PHP's quiet "undefined index" / "property on non-object" warnings. Use `intval()` / `floatval()` or explicit `(int)` / `(float)` / `(string)` casts to lift a `Mixed` payload back to a typed value before arithmetic since elephc's type system requires numeric operands for `+` and Mixed alone does not satisfy the contract.
- `json_encode()` observes `JSON_UNESCAPED_SLASHES` (default escapes `/` as `\/`), `JSON_UNESCAPED_UNICODE` (default escapes multibyte UTF-8 to lowercase-hex `\uXXXX` — `é` → `\u00e9` — with surrogate pairs for codepoints ≥ U+10000), `JSON_PRETTY_PRINT` (4-space indentation, newlines between elements, single space after `:`), `JSON_FORCE_OBJECT` (indexed arrays encode as `{"0":val,"1":val,...}`), `JSON_NUMERIC_CHECK` (numeric-looking strings encode as raw JSON numbers per RFC 8259 grammar), `JSON_PRESERVE_ZERO_FRACTION` (integer-valued floats stay `1.0` instead of collapsing to `1`), the full `JSON_HEX_TAG/AMP/APOS/QUOT` family (replaces `<`/`>`, `&`, `'`, `"` with PHP's literal uppercase-hex forms, e.g. `<` → `\u003C`), Inf/NaN detection (sets `JSON_ERROR_INF_OR_NAN`; under `JSON_THROW_ON_ERROR` raises `JsonException`, otherwise returns `false` unless `JSON_PARTIAL_OUTPUT_ON_ERROR` is set), and **malformed UTF-8 detection**: every multibyte byte is validated (lead-byte range, continuation bytes, truncated sequences). Without sanitization flags this sets `JSON_ERROR_UTF8` and returns `false`; `JSON_INVALID_UTF8_IGNORE` drops malformed bytes silently without raising the error code; `JSON_INVALID_UTF8_SUBSTITUTE` replaces malformed bytes with `�` (or the U+FFFD UTF-8 bytes when `JSON_UNESCAPED_UNICODE` is also set). `JSON_PARTIAL_OUTPUT_ON_ERROR` keeps the partial output for errors that can be substituted.

- `JSON_THROW_ON_ERROR` is observed by `json_encode()` for non-finite floats (Inf/NaN trigger `JSON_ERROR_INF_OR_NAN`), for malformed UTF-8 input (`JSON_ERROR_UTF8`), and by `json_decode()` (`JSON_ERROR_SYNTAX`, `JSON_ERROR_DEPTH`, `JSON_ERROR_UTF16`). Decode exceptions use the same location-aware message string as `json_last_error_msg()` when the failing byte offset is known. PHP does not allow this flag for `json_validate()`; elephc rejects it at compile time when the flag expression is static. The throw helper records the error code in `_json_last_error` so `json_last_error()` / `json_last_error_msg()` keep working when the flag is clear.
- `JSON_ERROR_UTF16` is set by `json_decode()` and `json_validate()` whenever a `\uXXXX` escape in the high-surrogate range (`0xD800..0xDBFF`) is not immediately followed by a low-surrogate `\uYYYY` (`0xDC00..0xDFFF`), or when a low surrogate appears without a preceding high surrogate. The detector walks the surrogate-pair handshake byte by byte, so any malformed second escape (truncated `\u`, non-hex digit, or out-of-range codepoint) routes to UTF16 instead of SYNTAX, matching PHP's exact behavior.
- The `$depth` argument is observed by all three JSON entry points but with the PHP-faithful split: `json_encode()` allows up to `$depth` levels of nesting (`active <= limit`), while `json_decode()` and `json_validate()` reject when the active nesting depth reaches `$depth` (`active >= limit`). For example, `json_decode("[1]", false, 1)` sets `JSON_ERROR_DEPTH` even though the input only nests one level deep, matching PHP. For `json_encode()` and `json_decode()`, `JSON_THROW_ON_ERROR` promotes the error to `JsonException`.
- `JSON_BIGINT_AS_STRING` is observed by `json_decode()`. When set, integer-grammar JSON tokens (no `.`, no `e`/`E`) whose magnitude exceeds `PHP_INT_MAX` (`9223372036854775807`) are returned as a `Mixed(string)` preserving the original digits; in-range integers and any token containing `.`/`e`/`E` are unaffected. Detection is a length-then-lex compare against the threshold strings `9223372036854775807` (positive) / `-9223372036854775808` (negative), which is safe because the fused number validator rejects RFC 8259 leading zeros — equal-length leading-zero-free decimal strings compare lexicographically the same as numerically. The flag threads through nested arrays and objects via the global `_json_active_flags` slot, so a bigint inside a decoded array is also returned as a string.
- `json_validate()` is a recursive-descent RFC 8259 validator: it matches the literals `null`/`true`/`false`, validates the full number grammar (`-?(0|[1-9][0-9]*)(.[0-9]+)?([eE][+-]?[0-9]+)?`), checks every string escape (`\"`, `\\`, `\/`, `\b`, `\f`, `\n`, `\r`, `\t`, `\uHHHH` with four hex digits), verifies bracket pairing in arrays/objects, requires colons between keys and values, and rejects trailing content after the value. Recursion depth is enforced against the `$depth` argument (default 512); on overflow it records `JSON_ERROR_DEPTH`. Every other malformed token records `JSON_ERROR_SYNTAX`.
- `catch (Throwable $e)` supports dispatch to the standard `Throwable` method surface: `getMessage()`, `getCode()`, `getFile()`, `getLine()`, `getTrace()`, `getTraceAsString()`, `getPrevious()`, and `__toString()`.
- Associative arrays whose keys form a sequential `0..count-1` sequence in insertion order encode as JSON arrays (`[...]`) — matching PHP's runtime detection. `__rt_json_encode_assoc` tracks that shape during the main hash walk, emits a provisional object form, and compacts the finished buffer in-place to array form only when every key matched. `JSON_FORCE_OBJECT` disables compaction so that flag still wins. Empty associative arrays also encode as `[]` (PHP's `json_encode([])` semantics).
- Floats encode at PHP's `serialize_precision = -1` — the shortest decimal that round-trips back to the same `double` (so `json_encode(1.0/3.0)` is `0.3333333333333333`, not the 14-digit `echo`/`(string)` form, and `json_encode(0.1 + 0.2)` is `0.30000000000000004`). The JSON number layout differs from `var_export`: integer-valued floats drop the fraction (`json_encode(100.0)` is `100`, not `100.0`) unless `JSON_PRESERVE_ZERO_FRACTION` is set, and exponential magnitudes use a lowercase `e` with a `d.d` mantissa and a no-leading-zero exponent (`1.0e+17`, `1.0e-6`). The decimal/exponential boundary matches PHP (`zend_gcvt`): exponential when `decpt < -3` or `decpt > 17`. The dedicated `__rt_json_ftoa` runtime helper finds the shortest precision by probing `snprintf("%.*e", p, x)` against a `strtod` re-parse, independent of the default `precision` used elsewhere.
- JSON helpers are emitted through the shared runtime surface on every supported target. Structural decode into `Mixed`, stdClass dynamic-property helpers, JsonSerializable-aware object encoding, validation, pretty-printing, depth tracking, and JSON error-message lookup are all part of that target-aware runtime path.

## Serialization

| Function | Signature | Notes |
|---|---|---|
| `serialize()` | `serialize($value): string` | Produces PHP's `serialize()` wire format, byte-for-byte: `N;` (null), `b:0;`/`b:1;` (bool), `i:<int>;` (int), `d:<float>;` (float, shortest round-trip at `serialize_precision = -1`, with `INF`/`-INF`/`NAN` for non-finite values), `s:<bytelen>:"<raw>";` (string, raw bytes with the exact byte length and no escaping), `a:<count>:{<key><value>...}` (indexed and associative arrays, nested, with int keys as `i:K;` and string keys as `s:N:"...";`, in insertion order), and `O:<len>:"<Class>":<count>:{...}` (objects). |
| `unserialize()` | `unserialize($data, $options = []): mixed` | Parses the `serialize()` wire format back into a boxed `Mixed` value. Scalars, arrays, and objects round-trip exactly. Malformed or unsupported input returns `false`, matching PHP's failure indicator. `$options['allowed_classes']` accepts `true`, `false`, or an array of class names; disallowed objects become `__PHP_Incomplete_Class` instances. Invalid option shapes raise the matching catchable `TypeError`. |

`serialize()`/`unserialize()` round-trip the scalar, array, and object subset exactly,
and the produced bytes are interchangeable with the PHP interpreter. They share the same
runtime walker family as `json_encode`/`json_decode` and reuse the shortest-float
formatter, so float output matches `json_encode`'s precision.

### Objects

Objects serialize as `O:<len>:"<Class>":<count>:{...}` with PHP's exact property-key
mangling: public properties use the bare name, protected use `\0*\0name`, and private
use `\0Class\0name`. Properties are emitted in declaration order (inherited first). A typed
property that was never initialized is left out, and not counted, as in PHP.

Instances of the builtin classes PHP marks not serializable (the Reflection family, `Closure`,
`Generator`, `Fiber`, the `SplFileInfo` family, `Phar`/`PharData`, and the PDO, curl, gd and
XML handles, plus their subclasses) throw `Exception("Serialization of '<Class>' is not
allowed")`. `unserialize()` refuses the same classes with `Unserialization of '<Class>' is not
allowed` as soon as it reads the class name, before it builds anything else in the payload.

Serialization magic methods are honoured:

- **`__serialize(): array`** — when defined, the object body is the returned array's
  `key;value;` pairs instead of the raw properties.
- **`__unserialize(array $data): void`** — when defined, the parsed body is passed to it
  to restore the object (instead of injecting properties by name). Its `$data` parameter
  is treated as a string/int-keyed array so `$data['key']` works (a bare `array` hint
  otherwise resolves to an integer-indexed array).
- **`__sleep(): array`** — serializes only the named properties, in `__sleep()`'s order,
  using their mangled keys. A named typed property that was never initialized is left out and
  not counted, as in PHP; an unknown name is left out too, without PHP's warning.
- **`__wakeup(): void`** — runs after properties are injected (when `__unserialize()` is
  not defined).

Repeated objects within a single `serialize()` call are emitted as `r:<index>;`
back-references (PHP's global value counter: every value consumes the next index, array
keys do not), and `unserialize()` rebuilds them as a single shared instance so `===`
identity is preserved. This is the same machinery used to persist `Phar` global metadata
(see [Streams](streams.md)).

**Limitations:** a cyclic reference *inside an object's own properties* resolves to
`null` on `unserialize()` (serialization itself handles cycles correctly), and the
deprecated `Serializable` interface (`C:` wire form) is not supported.

## Regex

Regex functions and SPL regex iterators are documented in [Regex](regex.md),
including the `elephc native add pcre2` project setup required for their final
native link.

## Streams

Stream resources, standard streams, wrappers (`php://`, `data://`, `phar://`,
`http://`, `https://`, `ftp://`, `ftps://`, compression wrappers, and
`glob://`), stream contexts, filters, sockets, TLS, process pipes, and user
wrappers are documented in [Streams](streams.md).

## File system

| Function | Signature | Description |
|---|---|---|
| `file_get_contents()` | `file_get_contents($filename, $use_include_path = false, $context = null, $offset = 0, $length = null): string\|false` | Read a file, or `false` if it cannot be opened. `$offset` starts the read at a byte position, counting from the end of the data when negative; a negative offset that reaches before the first byte emits `file_get_contents(): Failed to seek to position N in the stream` and returns `false`, while an offset past the end simply returns `""`. `$length` caps the bytes returned and is bounded by what is actually available; `null` reads to the end and a negative `$length` throws `\ValueError` before the file is opened. `$use_include_path` is accepted and behaves as `false`, because elephc resolves paths against the current directory only (the same result an include path of `"."` gives). A non-null `$context` is honored for a literal `zip://` path through elephc's single active context slot (the injected user-space wrapper). Every other literal path uses a built-in reader that does not consume the options, so it is a compile error rather than a silent drop. A non-literal path may resolve to that user wrapper at run time, where the context is honored; it may also resolve to a built-in reader, which currently ignores the context. Use a literal `zip://` path or omit the context when that matters. A literal `phar://` URL is decoded at compile time; non-literal `phar://` is read at runtime. Native PHAR, tar-based PHAR, and zip-based PHAR containers are readable; native gzip/bzip2 entries and ZIP deflate entries are decoded transparently. Literal and runtime-string `http://`, `https://`, `ftp://`, and `ftps://` URLs open the matching wrapper, read the whole body, and return it (`false` on a failed open). Registered userspace wrappers are opened through `stream_open()` and drained through `stream_read()`/`stream_eof()`; a refused open returns `false` after the failed-open warning. |
| `file_put_contents()` | `file_put_contents($filename, $data, $flags = 0): int` | Write a file and return the byte count. `$flags` accepts `FILE_APPEND`, which extends the file instead of truncating it, and `LOCK_EX`, which takes an exclusive `flock` on the descriptor for the duration of the write; the two combine. `LOCK_EX` without `FILE_APPEND` opens the file without truncating it and truncates only once the lock is held, so a writer waiting for the lock cannot have its contents erased first; a lock that cannot be taken is a failed write, not an unlocked one. Every other `FILE_*` flag is ignored. A `phar://` destination rejects a non-zero `$flags`: a phar entry is rewritten whole, so there is nothing for `FILE_APPEND` to append to — a literal `phar://` path is a compile error and a runtime one returns `-1`, rather than silently truncating what the caller asked to extend. |
| `file()` | `file($filename [, $flags]): array\|false` | Read into array of lines, or `false` when the file cannot be read — the only way to tell a failed read from a genuinely empty file, which returns `[]`. `$flags` accepts `FILE_IGNORE_NEW_LINES`, `FILE_SKIP_EMPTY_LINES` and `FILE_USE_INCLUDE_PATH` (accepted, no effect). The stream-context parameter is not supported. |
| `file_exists()` | `file_exists($filename): bool` | Check exists |
| `is_file()` | `is_file($filename): bool` | Is regular file |
| `is_dir()` | `is_dir($filename): bool` | Is directory |
| `is_readable()` | `is_readable($filename): bool` | Is readable |
| `is_writable()` | `is_writable($filename): bool` | Is writable |
| `filesize()` | `filesize($filename): int\|false` | File size in bytes; `false` when the path cannot be stat'ed. An empty file is `0`, not `false` |
| `filemtime()` | `filemtime($filename): int\|false` | Modification time as a Unix timestamp; `false` when the path cannot be stat'ed |
| `disk_free_space()` | `disk_free_space($directory): float\|false` | Free bytes of the filesystem holding `$directory`; `false` when the path cannot be stat'ed. A full filesystem reports `0.0`, which is a success |
| `diskfreespace()` | `diskfreespace($directory): float\|false` | Alias of `disk_free_space()` |
| `disk_total_space()` | `disk_total_space($directory): float\|false` | Total bytes of the filesystem holding `$directory`; `false` when the path cannot be stat'ed |
| `copy()` | `copy($source, $dest): bool` | Copy file |
| `rename()` | `rename($old, $new): bool` | Rename/move |
| `unlink()` | `unlink($filename): bool` | Delete file |
| `mkdir()` | `mkdir($directory, $permissions = 0777, $recursive = false): bool` | Create a directory. `$permissions` is masked by the process umask, as in PHP, so the default still yields `0755` under the usual `umask 022`. `$recursive` creates every missing parent, which receive the same `$permissions`; without it a missing parent fails, as in PHP. A registered stream wrapper's `mkdir()` receives both arguments as PHP passes them — the mode, and an options word carrying `STREAM_REPORT_ERRORS` plus `STREAM_MKDIR_RECURSIVE` when requested. Only the final component decides the result, so creating a directory that already exists returns `false` either way. The stream-context parameter is not supported. |
| `rmdir()` | `rmdir($pathname): bool` | Remove directory |
| `scandir()` | `scandir($directory): array` | List files |
| `opendir()` | `opendir($directory): resource\|false` | Open a directory stream for iteration with `readdir()`; returns a stream resource, or `false` on failure |
| `readdir()` | `readdir($dir_handle): string\|false` | Read the next entry name from a directory handle (including `.` and `..`); returns `false` once every entry has been read |
| `closedir()` | `closedir($dir_handle): void` | Close a directory handle opened by `opendir()` |
| `rewinddir()` | `rewinddir($dir_handle): void` | Rewind a directory handle back to its first entry |
| `dir()` | `dir($directory, $context = null): Directory\|false` | Open a directory like `opendir()` and return a `Directory` object: its readonly `path` holds the path as given and `handle` the directory stream, and `read()`, `rewind()` and `close()` act like `readdir()`, `rewinddir()` and `closedir()` on that handle. A failed open warns `dir(<path>): Failed to open directory: <reason>` (`dir()` without the path with `--php-version 8.6`) at the call's line and returns `false`; an empty path returns `false` without a warning, as in PHP. The reason is always the system's error message: the stream wrapper's own reasons that PHP gives (a failed or missing `dir_opendir()`, `php://`, an unknown scheme) are not reproduced yet ([#3229](https://github.com/illegalstudio/elephc/issues/3229)). `$directory` binds as a `string` by PHP's rules (a `Stringable` object converts), and `$context` must be a stream context or `null` (another resource, such as a file or a directory handle, throws `TypeError` as in PHP, except that any resource made inside `eval()` is still accepted ([#3234](https://github.com/illegalstudio/elephc/issues/3234))); an accepted context is not used, as for `opendir()`. A method called after the handle was closed (by `close()` or `closedir($d->handle)`) throws `TypeError`, and one called on a `Directory` made without `dir()` throws `Error`. `Directory` is final and cannot be built with `new`, cloned or serialized, as in PHP 8.5; these rules hold with an older `--php-version` too, although PHP 8.4 and earlier allow all four |
| `glob()` | `glob($pattern): array` | Find matching files |
| `getcwd()` | `getcwd(): string` | Current working directory |
| `chdir()` | `chdir($directory): bool` | Change directory |
| `tempnam()` | `tempnam($dir, $prefix): string` | Create a temporary file and return its absolute, resolved path. If creation in the supplied directory fails, emit a notice and retry in the system temporary directory. |
| `sys_get_temp_dir()` | `sys_get_temp_dir(): string` | System temp directory |

`dir()` reads a directory through an object:

```php
<?php
$listing = dir("/etc");
if ($listing !== false) {
    while (($entry = $listing->read()) !== false) {
        echo $listing->path, "/", $entry, "\n";
    }
    $listing->close();
}
```

### Null bytes in paths and commands

A PHP string handed to the operating system as a C string would be silently cut at its first NUL byte, so `is_file("/etc/hosts\0.png")` would test `/etc/hosts`. elephc refuses it the way PHP does, before the string reaches libc:

- **`\ValueError`** (`<fn>(): Argument #N ($param) must not contain any null bytes`, with the argument's own position and name): `file_get_contents`, `file_put_contents`, `fopen`, `file`, `readfile`, `unlink`, `mkdir`, `rmdir`, `rename`, `copy` (both arguments, checked in order), `touch`, `chmod`, `chown`, `chgrp`, `lchown`, `lchgrp`, `realpath`, `scandir`, `opendir`, `dir`, `glob`, `tempnam`, `symlink`, `link`, `readlink`, `linkinfo`, `chdir`, `disk_free_space`, `disk_total_space`, `fnmatch`, `clearstatcache` (`$filename`), `stream_resolve_include_path`, `hash_file`, `exec`, `shell_exec`, `system`, `passthru`, `popen`, `gethostbyname`, `gethostbyaddr`, `getprotobyname`, `getservbyname`, `getservbyport`.
- **`false`, no exception**: `file_exists`, `is_file`, `is_dir`, `is_readable`, `is_writable`, `is_writeable`, `is_executable`, `is_link`, `filesize`, `filemtime`, `fileatime`, `filectime`, `fileperms`, `fileowner`, `filegroup`, `fileinode`, `filetype`, `stat`, `lstat`, and the socket openers `fsockopen`, `pfsockopen`, `stream_socket_client`, `stream_socket_server` (for a NUL byte in their host or address). PHP also raises a warning for the metadata readers (`Warning: <fn>(): Filename contains null byte`; everything above except the `file_exists`/`is_*` predicates) and for the socket openers (`Unable to connect to ... (The hostname must not contain null bytes)`); elephc returns the `false` without it, like its other stat and connect failures.
- **Unchanged**: `basename`, `dirname`, `pathinfo` (they return strings), `getenv` (`false`), `putenv`, and a `fopen()` `$mode`, which PHP truncates too.

The policy is declared once per builtin in the neutral builtin contract (`crates/elephc-builtin-contract/src/path_arguments.rs`), and both backends read that table. The compiler guards the arguments in the shared registry lowering, so a direct call, a first-class callable, `call_user_func()` and a string callable all apply it. The `eval()` interpreter applies the same policy once, where it dispatches a builtin call with evaluated arguments, so interpreted code throws the same `ValueError` or answers the same `false` (the by-reference `fsockopen()` route included). Only `string` operands are checked; an `int` or a `Stringable` object keeps its usual conversion. A literal path without a NUL costs nothing at run time. `hash_file()` follows PHP's wording for the active `--php-version`: up to 8.5 the message names `Argument #1 ($algo)` (php/php-src#23534), from 8.6 `Argument #2 ($filename)`.

The built-in classes and prelude functions that take a path refuse it the same way and name themselves, not the inner builtin, matching php: `SplFileInfo`, `SplFileObject`, `DirectoryIterator`, `FilesystemIterator`, `RecursiveDirectoryIterator`, `GlobIterator` (`<Class>::__construct(): Argument #1 ($filename|$directory|$pattern)`), `Phar` and `PharData`, `ZipArchive::open/addFile/replaceFile/extractTo/addGlob` and `zip_open()`, `getimagesize()`, `exif_imagetype()`, `exif_read_data()`, `exif_thumbnail()`, `iptcembed()`, `imagecreatefrom*()`, `mime_content_type()`, `finfo_open()/finfo_file()/finfo::file()`, `tidy_parse_file()/tidy_repair_file()` and the `tidy` methods, `simplexml_load_file()`, `XMLWriter::openUri()/toUri()` and `xmlwriter_open_uri()`, and `DOMDocument::load()`. The `image<format>()` writers raise php's `TypeError` (`Argument #2 ($file) must not contain null bytes`) for a NUL in `$file`.

Still different from php: the missing `Warning` lines (see above) and a few corners outside this table. `new SimpleXMLElement($file, 0, true)` and `PDO("sqlite:...")` with a NUL byte keep their own diagnostics (php truncates the first and words the second `SQLSTATE[HY000] [14]`), `ZipArchive::addFromString()` and the entry name of `addFile()` return `false` for a NUL byte in the entry name where php returns `true`, and the `opcache_*` file functions are not refused.

## Symbolic links

| Function | Signature | Description |
|---|---|---|
| `symlink()` | `symlink($target, $link): bool` | Create a symbolic link at `$link` pointing at `$target`. |
| `link()` | `link($target, $link): bool` | Create a hard link `$link` for an existing path `$target`. |
| `readlink()` | `readlink($path): string\|false` | Read the target of a symbolic link. Returns `false` on failure. |
| `linkinfo()` | `linkinfo($path): int` | Returns the device id (`st_dev`) of the link, or `-1` on failure. |

## File metadata

| Function | Signature | Description |
|---|---|---|
| `fileatime()` | `fileatime($filename): int\|false` | Last access time as Unix timestamp, or `false` on failure |
| `filectime()` | `filectime($filename): int\|false` | Inode-change time as Unix timestamp, or `false` on failure |
| `fileperms()` | `fileperms($filename): int\|false` | Full `st_mode` (file-type bits + permissions), or `false` on failure |
| `fileowner()` | `fileowner($filename): int\|false` | Owner UID, or `false` on failure |
| `filegroup()` | `filegroup($filename): int\|false` | Group GID, or `false` on failure |
| `fileinode()` | `fileinode($filename): int\|false` | Inode number, or `false` on failure |
| `filetype()` | `filetype($filename): string\|false` | One of `"file"`, `"dir"`, `"link"`, `"char"`, `"block"`, `"fifo"`, `"socket"`, `"unknown"` for stated paths, or `false` on `lstat()` failure. Uses `lstat()` semantics. |
| `is_executable()` | `is_executable($filename): bool` | `access(path, X_OK)` |
| `is_link()` | `is_link($filename): bool` | True for symlinks (uses `lstat()`) |
| `is_writeable()` | `is_writeable($filename): bool` | Alias of `is_writable()` |
| `stat()` | `stat($filename): array\|false` | Associative array with both numeric (0..=12) and string keys (`dev`, `ino`, `mode`, `nlink`, `uid`, `gid`, `rdev`, `size`, `atime`, `mtime`, `ctime`, `blksize`, `blocks`), or `false` on failure. |
| `lstat()` | `lstat($filename): array\|false` | Same shape as `stat()` but does not follow symlinks, or `false` on failure |
| `fstat()` | `fstat(resource $handle): array\|false` | Same shape as `stat()` but operates on an open stream resource, or `false` on failure |
| `clearstatcache()` | `clearstatcache($clear_realpath_cache = false, $filename = ""): void` | No-op (elephc does not cache `stat()` results). Arguments are still evaluated. |

> The 13 `stat()` / `lstat()` / `fstat()` fields are inserted in PHP's documented order. Check the return value against `false` before reading fields when the path or stream may be invalid.

> On a registered userspace stream wrapper path (`scheme://…`), the stat family dispatches to the wrapper's `url_stat()` method instead of the filesystem: `stat()`, `lstat()`, `file_exists()`, `filesize()`, `filemtime()`, `fileatime()`, `filectime()`, `fileperms()`, `fileowner()`, `filegroup()`, `fileinode()`, `is_file()`, `is_dir()`, `is_readable()`, `is_writable()`, `is_writeable()`, and `is_executable()` all consult the wrapper, handing it the same `STREAM_URL_STAT_*` flag values PHP passes. The integer getters read the matching `url_stat()` key (`size`, `mtime`, `atime`, `ctime`, `mode`, `uid`, `gid`, `ino`) and return `false` when the wrapper reports the path absent. The permission predicates follow PHP's single-triad rule: the owner bits when the reported `uid` matches the process uid, the group bits when the reported `gid` matches the process gid or a supplementary group, the world bits otherwise. See [Streams](streams.md) for wrapper registration.

## Path manipulation

| Function | Signature | Description |
|---|---|---|
| `basename()` | `basename($path [, $suffix]): string` | Trailing name component. `$suffix` is trimmed when it is a strict suffix of the result. |
| `dirname()` | `dirname($path [, $levels = 1]): string` | Parent directory. Repeats the parent lookup when `$levels` is greater than 1. |
| `pathinfo()` | `pathinfo($path [, $flag]): array\|string` | Without a flag, or with `PATHINFO_ALL`: associative array with keys `dirname`, `basename`, `extension` (when the basename contains a dot), `filename`. With component flags (`DIRNAME`, `BASENAME`, `EXTENSION`, `FILENAME`): the corresponding string. Runtime-computed flags are supported. |
| `realpath()` | `realpath($path): string\|false` | Canonicalized absolute path, or `false` when the path does not exist. |
| `realpath_cache_get()` | `realpath_cache_get(): array` | Empty array; elephc does not maintain a realpath cache. |
| `realpath_cache_size()` | `realpath_cache_size(): int` | `0`; elephc does not maintain a realpath cache. |
| `fnmatch()` | `fnmatch($pattern, $filename [, $flags = 0]): bool` | Shell-glob match. Supports `*`, `?`, `[abc]`, `[a-z]`, `[!abc]`/`[^abc]`, `\\<char>`, and PHP flags. |

> `pathinfo()` accepts `PATHINFO_DIRNAME` (1), `PATHINFO_BASENAME` (2), `PATHINFO_EXTENSION` (4), `PATHINFO_FILENAME` (8), and `PATHINFO_ALL` (15) constants, integer literals, variables, and bitmasks such as `PATHINFO_DIRNAME | PATHINFO_EXTENSION`. Component bitmasks follow PHP priority: dirname, basename, extension, then filename. The component-flag form returns the requested component as a string (or empty string when it is absent, for example `pathinfo("foo", PATHINFO_EXTENSION)` returns `""`). The no-flag and exact `PATHINFO_ALL` forms return an associative array; the `extension` key is omitted only when the basename has no dot, matching PHP's behaviour.

> `fnmatch()` supports PHP's `FNM_NOESCAPE`, `FNM_PATHNAME`, `FNM_PERIOD`, and `FNM_CASEFOLD` flags, including runtime-computed bitmasks such as `FNM_PATHNAME | FNM_CASEFOLD`. The numeric values are target-specific and follow the selected platform's PHP/libc constants.

## File modification

| Function | Signature | Description |
|---|---|---|
| `touch()` | `touch($filename [, $mtime [, $atime]]): bool` | Set access/modification times. Creates the file with permissions `0666 & umask` if missing. With no `$mtime`, or `$mtime = null`, uses the current time; with no `$atime`, or `$atime = null`, defaults to `$mtime`. On a registered `scheme://` path it dispatches to the wrapper's `stream_metadata($path, STREAM_META_TOUCH, [$mtime, $atime])` with a 2-element int array. |
| `chmod()` | `chmod($filename, $mode): bool` | Change file mode. On a registered `scheme://` path it dispatches to the wrapper's `stream_metadata($path, STREAM_META_ACCESS, $mode)` and returns its `bool` result (false when the wrapper does not implement `stream_metadata`). |
| `chown()` | `chown($filename, $user): bool` | Change owner by UID or user name. The group is left unchanged. On a registered `scheme://` path it dispatches to the wrapper's `stream_metadata($path, STREAM_META_OWNER, $uid)` (integer `$user`) or `stream_metadata($path, STREAM_META_OWNER_NAME, $name)` (string `$user`). |
| `chgrp()` | `chgrp($filename, $group): bool` | Change group by GID or group name. The owner is left unchanged. On a registered `scheme://` path it dispatches to the wrapper's `stream_metadata($path, STREAM_META_GROUP, $gid)` (integer `$group`) or `stream_metadata($path, STREAM_META_GROUP_NAME, $name)` (string `$group`). |
| `lchown()` | `lchown($filename, $user): bool` | Change a symlink's owner by UID or user name without following the link. The group is left unchanged. |
| `lchgrp()` | `lchgrp($filename, $group): bool` | Change a symlink's group by GID or group name without following the link. The owner is left unchanged. |
| `umask()` | `umask([$mask]): int` | Set the process umask and return the previous value. With no argument, returns the current umask without changing it (implemented by setting `umask(0)` and immediately restoring the original). |

> Except for `umask()`, file-modification functions return `true` on success and `false` on failure.

> `touch()` accepts integer Unix timestamps or `null` for `$mtime` / `$atime`. Numeric values, including `-1`, are treated as explicit timestamps; `null` and omitted arguments select PHP's default/current-time behaviour.

## Network utilities

| Function | Signature | Description |
|---|---|---|
| `gethostname()` | `gethostname(): string` | Return the host name of the machine running the program |
| `gethostbyname()` | `gethostbyname(string $hostname): string` | Resolve a host name to its IPv4 dotted-quad address through the system resolver; returns the host name unchanged when it cannot be resolved |
| `gethostbyaddr()` | `gethostbyaddr(string $ip): string\|false` | Reverse-resolve an IPv4 dotted-quad address to a host name; returns the address unchanged when no record exists, or `false` when it is malformed |
| `getprotobyname()` | `getprotobyname(string $protocol): int\|false` | Look up an IP protocol number by name or alias in the system protocols database; `false` when no entry matches |
| `getprotobynumber()` | `getprotobynumber(int $protocol): string\|false` | Look up an IP protocol name by number in the system protocols database; `false` when no entry matches |
| `getservbyname()` | `getservbyname(string $service, string $protocol): int\|false` | Look up an internet service port by service name or alias and protocol in the system services database; `false` when no entry matches |
| `getservbyport()` | `getservbyport(int $port, string $protocol): string\|false` | Look up an internet service name by port number and protocol in the system services database; `false` when no entry matches |

## Debugging

| Function | Signature | Description |
|---|---|---|
| `var_dump()` | `var_dump(mixed ...$values): void` | Output the type and value of each argument in source order. Homogeneous indexed arrays of `int`, `string`, `bool`, or `float` and associative arrays (hashes) print full per-element bodies (`[N]=>\n  int(V)\n`, `["key"]=>\n  string(…)\n`, etc.). Objects print `object(C)#N (n) { … }` with PHP's visibility-annotated keys; `DateTime` and `DateTimeImmutable` render PHP's virtual `date`, `timezone_type` and `timezone` fields instead of compiler backing slots. An enum case prints `enum(Enum::Case)` at any depth, for pure and backed enums alike. Nested arrays/objects inside a Mixed-element array or hash print `NULL` (recursive nesting into those layouts is still pending). |
| `debug_zval_dump()` | `debug_zval_dump(mixed $value, mixed ...$values): void` | Prints each argument as `var_dump()` does, with PHP 8.5's reference-count annotations: ` refcount(N)` or ` interned` after a string, `) packed refcount(N){`, `) refcount(N){` or `) interned {` ending an array header, `) refcount(N){` ending an object or `Closure` header, ` refcount(N)` after a resource, and `reference refcount(N) {` around a value held by a reference. An enum case prints as the object it is, with its `name` (and `value`). The counts are elephc's own and can differ from PHP's: PHP's by-value parameter holds the argument too, so PHP usually prints one more, and elephc copies a string stored into an array or property where PHP shares it. An empty array is `interned` and an array with keys `0..n-1` in order is `packed`; PHP also keeps ascending integer keys with gaps packed (`[0 => 'a', 2 => 'b']`), which elephc prints as `refcount(N)`. A string literal written in the call is `interned`; stored in a variable or an array element first, it prints `refcount(N)`, because elephc dumps its own copy where PHP still prints `interned`. Not available in `eval()` yet. |
| `print_r()` | `print_r(mixed $value, bool $return = false): string\|true` | Human-readable output. Indexed arrays, associative arrays, and arbitrarily nested arrays print PHP's recursive `Array\n(\n    [key] => value\n)\n` layout (unquoted keys, 4 spaces of indentation per level, `1`/empty for bool `true`/`false`, empty for `null`, and `Resource id #N` for a resource, open or closed, at any depth). Objects print `ClassName Object\n(\n    [prop] => value\n)\n` with PHP's `[prop:protected]` / `[prop:Class:private]` key annotations, arbitrary array/object nesting, and PHP's ` *RECURSION*` marker for a revisited instance; an enum case prints `Enum Enum`, `Enum Enum:int` or `Enum Enum:string` with its `name` (and `value`). With `$return = true`, the rendering is returned instead of printed. Rendering uses growable heap storage and completes before output is emitted. With `$return = false`, the function prints the rendering and returns `true`. |
| `var_export()` | `var_export($value, $return = false): ?string` | Parsable representation. Renders scalars (`'…'`-quoted strings with `\\`/`\'` escaping, `true`/`false`, `NULL`, integers, and floats — an integer-valued float gains a `.0`) and arbitrarily nested arrays in PHP's `array (\n  key => value,\n)` layout (2 spaces of indentation per level, integer keys bare and string keys quoted, nested arrays on their own line). Objects render as PHP does: `stdClass` as `(object) array(\n   'p' => …,\n)`, any other class as `\Class::__set_state(array(\n   'p' => …,\n))`, and an enum case as `\Enum::Case`. `DateTime` and `DateTimeImmutable` export their virtual `date`, `timezone_type` and `timezone` fields, and a subclass keeps its public properties first. Object property names are printed bare, without a visibility suffix, matching PHP. With `$return = true` the rendering is returned instead of printed. Floats use PHP's `serialize_precision = -1` semantics — the shortest decimal that round-trips back to the same `double` (so `1/3` renders as `0.3333333333333333`, not the 14-digit `(string)` form), with the same scientific layout as PHP (`1.0E+17`, `1.0E-6`), an integer-valued float gaining `.0` (`1.0`, `100.0`), and `-0.0`, `INF`, `-INF`, `NAN` preserved. This is independent of the default `precision` used by `echo`/`(string)`. |

```php
<?php
$arr = [1, 2, 3];
var_dump($arr);
// array(3) {
//   [0]=> int(1)
//   [1]=> int(2)
//   [2]=> int(3)
// }

var_export(['a' => 1, 'b' => [2, 3]]);
// array (
//   'a' => 1,
//   'b' =>
//   array (
//     0 => 2,
//     1 => 3,
//   ),
// )
```

## Output buffering

Output buffering captures everything a piece of code prints — `echo`, `print`,
`printf()`, `print_r()`, `var_dump()`, `readfile()`, `fpassthru()` — into an
in-memory buffer instead of writing it to stdout. Buffers nest: flushing an
inner buffer folds its contents into the enclosing one. Buffers still active at
script end (including `exit()`/`die()`) are flushed to stdout automatically,
matching PHP.

| Function | Signature | Description |
|---|---|---|
| `ob_start()` | `ob_start(?callable $callback = null, int $chunk_size = 0, int $flags = 112): bool` | Start a new output buffer (nesting supported, up to 64 levels). Output-handler callbacks are supported: closures, first-class callables, function-name strings, and boxed callables run on flush/clean with PHP's phase bits (`WRITE`/`CLEAN`/`FLUSH`/`FINAL`, plus `START` on the first run); returning `false` passes the raw contents through, any other return is cast to a string. A non-zero `$chunk_size` auto-flushes the buffer whenever it reaches that many bytes, and `$flags` gate cleanability/flushability/removability exactly like PHP (refusals raise PHP's notices). An unknown function name raises PHP's warning and returns `false`; array-pair callables (`[$obj, 'method']`) are rejected at compile time |
| `ob_get_contents()` | `ob_get_contents(): string\|false` | Return the active buffer's contents without consuming them; `false` when no buffer is active |
| `ob_get_clean()` | `ob_get_clean(): string\|false` | Return the active buffer's contents, then discard the buffer and pop it |
| `ob_get_flush()` | `ob_get_flush(): string\|false` | Return the active buffer's contents, then flush them to the parent sink and pop the buffer |
| `ob_get_length()` | `ob_get_length(): int\|false` | Byte length of the active buffer's contents; `false` when no buffer is active |
| `ob_get_level()` | `ob_get_level(): int` | Current nesting depth (0 = no buffering) |
| `ob_clean()` | `ob_clean(): bool` | Erase the active buffer's contents while keeping the buffer active |
| `ob_end_clean()` | `ob_end_clean(): bool` | Discard the active buffer's contents and pop the buffer |
| `ob_end_flush()` | `ob_end_flush(): bool` | Flush the active buffer's contents to the parent sink (enclosing buffer or stdout) and pop the buffer |
| `ob_flush()` | `ob_flush(): bool` | Flush the active buffer's contents to the parent sink while keeping the buffer active |
| `ob_get_status()` | `ob_get_status(bool $full_status = false): array` | Status of the active buffer (or an empty array without one): `name`, `type`, `flags`, `level`, `chunk_size`, `buffer_size`, `buffer_used`. With `$full_status = true`, one entry per nesting level |
| `flush()` | `flush(): void` | Writes are already unbuffered, so `flush()` does nothing in a CLI program, where a later `header()` is still accepted as in PHP. Under `--web`'s `pool` and `request` models it sends the status and headers to the client before any body, as PHP's built-in server does, and a later `header()` reports headers already sent (the default `worker` model buffers the whole response). Like PHP's, it leaves the `ob_*` buffers alone |
| `ob_implicit_flush()` | `ob_implicit_flush(bool $enable = true): bool` | Stores the flag and returns `true`. Semantically inert: elephc terminal writes are unbuffered syscalls, so implicit flushing is always effectively on |
| `ob_list_handlers()` | `ob_list_handlers(): array` | One entry per active buffer level: the handler's name as `ob_get_status()` reports it (`C::m` for a method-backed closure such as `(new C)->m(...)`), or `"default output handler"` for a buffer started without a callback |

```php
<?php
ob_start();
echo "hello";
$captured = ob_get_clean();
echo strtoupper($captured);   // HELLO

ob_start();
echo "outer:";
ob_start();
echo "inner";
ob_end_flush();               // "inner" flows into the outer buffer
echo ob_get_clean(), "\n";    // outer:inner
```

Output buffering state is shared between statically compiled code and
`eval()`'d code: a buffer started inside `eval()` captures static echoes and
vice versa, and handlers registered inside `eval()` run on flushes triggered
from static code or at script end. Output produced inside a handler is
discarded and calling `ob_start()` from inside a handler is PHP's fatal error
`ob_start(): Cannot use output buffering in output buffering display handlers`, with its
location and `Stack trace:` (the open buffers are dropped, the shutdown functions run and the
exit status is 255), matching PHP; its trace lacks PHP's `ob_start()` and
`[internal function]` frames, as elephc's traces do. `fwrite(STDOUT, ...)` writes to the real file descriptor and
bypasses output buffers, matching PHP. Known divergences: the first-class
callable of a named function reports that function's name (PHP reports
`Closure::__invoke`), and `ob_get_status()` omits PHP's internal 0x2000
disabled bit.

## Broken pipes

A compiled executable ignores `SIGPIPE` at startup, as the PHP CLI does, so a
write to a pipe or socket whose reader has gone away fails with `EPIPE` instead
of killing the program:

- `echo`, `print`, and every other write to the program's standard output that
  fails aborts the script with exit status 255, like php-cli's aborted
  connection. Partial writes are completed, `EINTR` is retried, and a full
  non-blocking stdout is waited on first. `print_r()` output behaves the same.
- `fwrite()` and `fputcsv()` return `false`, `fprintf()`/`vfprintf()` return the
  formatted length, and `stream_copy_to_stream()` stops and returns `false`,
  each after PHP's notice, for example
  `Notice: fwrite(): Write of 2 bytes failed with errno=32 Broken pipe`
  (`Send of` for sockets); the script keeps running. Code run through `eval()`
  reports the same notices for streams it opened itself.
- A write to a full non-blocking stream returns `0` without a notice, as in PHP.
- Commands started with `popen()`, `proc_open()`, `exec()`, and friends
  inherit the ignored disposition, so a `yes | head -1` style pipeline ends
  with `EPIPE` in the writer, exactly as under PHP.

`pcntl_signal(SIGPIPE, SIG_DFL)` restores the default disposition. Libraries
built with `--emit cdylib`, `--emit staticlib`, or `--emit phpext` leave the
host's disposition unchanged, and `--web` servers ignore `SIGPIPE` in the
server bridge. Known divergence: on the aborted-output exit, PHP still runs
`__destruct()` methods of live objects; elephc exits without running them, like
its `exit()` path.
