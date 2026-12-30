# Complete PHP ext/standard

- [x] Step 1: catalogue `uniqid` and `get_debug_type` (already implemented by the version prelude) and add the aliases whose target exists: `doubleval`, `fputs`, `pos`, `key_exists`, `strchr`, `set_file_buffer`, `diskfreespace`, `socket_get_status`, `socket_set_blocking`, `socket_set_timeout`, `stream_register_wrapper`.
- [x] Step 2a: math: `acosh`, `asinh`, `atanh`, `expm1`, `log1p`, `fpow` and the ten missing `M_*` constants.
- [x] Step 2b: arrays: `array_change_key_case` (with `CASE_LOWER` / `CASE_UPPER`), `array_find_key`, and the eight callback variants of `array_diff_*` / `array_intersect_*`.
- [x] Step 2c (done; `strpbrk` shipped with PR #2670, and `localeconv` / `crypt` moved to step 4b): strings: `strtok`, `strspn`, `strcspn`, `strpbrk`, `strrchr`, `strcoll`, `strnatcmp`, `strnatcasecmp`, `substr_compare`, `similar_text`, `levenshtein`, `soundex`, `metaphone`, `str_shuffle`, `str_increment`, `str_decrement`, `stripcslashes`, `hebrev`, `quoted_printable_decode`, `convert_uuencode`, `convert_uudecode`, `utf8_encode`, `utf8_decode`, `htmlspecialchars_decode`, `get_html_translation_table`, `localeconv`, `crypt`, `unpack`, `version_compare`, `http_build_query`, with their constants.
- [x] Step 2d: every function of the former `src/standard_prelude/functions.php` is a native runtime routine (decision of 2026-12-06, see "Native port"); the PHP-source prelude is deleted.
- [x] Step 3 (done except the `nl_langinfo()` items and `CRYPT_*`, moved to step 4b): the remaining pure-value constants (langinfo and locale items, `LOG_*`, `STREAM_CRYPTO_*`, `STREAM_PF_INET6`, `PATH_SEPARATOR`, `ENT_DISALLOWED`, `HTML_ENTITIES`, `HTML_SPECIALCHARS`, `FILE_BINARY`, `FILE_TEXT`, `SCANDIR_SORT_*`, `GLOB_AVAILABLE_FLAGS`, `IMAGETYPE_HEIF`, `IMAGETYPE_JPEG2000`, `IMAGETYPE_SVG`, `CHAR_MAX`, `INI_*`, `INFO_*`, `CREDITS_*`).
- [ ] Step 4a (`error_get_last`, `error_clear_last`, `dl`, `register_shutdown_function`, `get_cfg_var`, `get_include_path`, `set_include_path`, `php_ini_loaded_file`, `php_ini_scanned_files`, `ini_parse_quantity`, `ini_alter`, `set_time_limit`, `debug_zval_dump`, `register_tick_function`, `unregister_tick_function`, `getopt`, `forward_static_call`, `forward_static_call_array`, `phpcredits`, `parse_ini_string`, `parse_ini_file` (PR #2966), `assert` and `assert_options` (PR #2775, PR #2784), `highlight_string`, `highlight_file`, `show_source` and `php_strip_whitespace` (PR #3021) done; only `get_browser` remains): engine, ini and CLI: `assert`, `assert_options`, `error_get_last`, `error_clear_last`, `register_shutdown_function`, `register_tick_function`, `unregister_tick_function`, `forward_static_call`, `forward_static_call_array`, `debug_zval_dump`, `set_time_limit`, `dl`, `get_cfg_var`, `get_include_path`, `set_include_path`, `php_ini_loaded_file`, `php_ini_scanned_files`, `ini_parse_quantity`, `ini_alter`, `parse_ini_file`, `parse_ini_string`, `getopt`, `phpcredits`, `highlight_string`, `highlight_file`, `show_source`, `php_strip_whitespace`, `get_browser`.
- [ ] Step 4b (`escapeshellarg` and `escapeshellcmd` done, merged with PR #2695, see "Startup locale"): operating system: `escapeshellarg`, `escapeshellcmd`, `getmyuid`, `getmygid`, `getmyinode`, `getlastmod`, `get_current_user`, `getrusage`, `sys_getloadavg`, `chroot`, `cli_get_process_title`, `cli_set_process_title`, `time_nanosleep`, `time_sleep_until`, `openlog`, `syslog`, `closelog`, `mail`, `dir` with the `Directory` class.
- [ ] Step 4c: network: `checkdnsrr`, `dns_check_record`, `dns_get_record`, `dns_get_mx`, `getmxrr`, `gethostbynamel`, `net_get_interfaces`, `get_headers`, `get_meta_tags`, `http_get_last_response_headers`, `http_clear_last_response_headers`, `stream_context_set_options`.
- [ ] Step 4d (`flush` done, merged with PR #1942): web and SAPI: `header_remove`, `headers_list`, `headers_sent`, `header_register_callback`, `is_uploaded_file`, `move_uploaded_file`, `request_parse_body`, `output_add_rewrite_var`, `output_reset_rewrite_vars`, `ignore_user_abort`, `connection_aborted`, `connection_status`, `flush`.
- [ ] Step 4e: classes `StreamBucket` and `__PHP_Incomplete_Class`.
- [ ] Step 5: `compact` / `extract` and `eval()` parity for the functions and constants that exist only in compiled code.
- [ ] Step 6: signature parity for the functions that already exist. Against PHP 8.5.10 reflection, 34 of them accept fewer parameters than PHP, 14 parameter names differ, and a few required counts or by-reference markers differ (list under "Signature audit").

## Goal

Bring the `standard` row of `docs/php/compatibility.md` to 100% against the
PHP 8.5.10 baseline in `scripts/docs/php_baseline.json`, and close the gap
between compiled code and `eval()`.

Baseline at `main` 5bafa79ed2 (2026-12-05): functions 402 / 545, classes 3 / 6,
constants 183 / 400; inside `eval()` 356 functions and 153 constants.

At candidate `c94c4bd0b9` (2026-12-24) `docs/php/compatibility.md` reports functions
499 / 545, classes 3 / 6 and constants 318 / 400.

## Scope rules

- Work owned by other Pull Requests is not repeated here (all four have merged
  since): `str_rot13` (#2657), `stristr` (#2634), `md5_file` and `sha1_file`
  (#2658), and the five `proc_*` functions (#2287). `ftok` shipped with #2656.
- Every step lands the contract, the compiled implementation on all five
  targets, the `eval()` binding or a typed pending reason, tests, an example
  and regenerated builtin docs together.
- There is no php-src phpt corpus for `ext/standard` in this repository, so a
  full row means the surface inventory is complete. Behaviour is checked per
  function against the PHP 8.5.10 reference binary while writing its tests.

## How the missing list is computed

Join `scripts/docs/php_baseline.json` (entries whose module is `standard`)
against `scripts/docs/builtin_registry.json` (`canonical_name`, non-internal)
for functions and against `scripts/docs/symbol_registry.json` for classes and
constants. Regenerate both registries with the `update-builtin-docs` sequence
before recomputing.

## Step 1 notes

- An alias is a full contract cloned from its target, a compiler home file that
  reuses the target's checker and typed runtime target, and an `eval()` home
  file bound to the shared `Alias` hook
  (`crates/elephc-magician/src/interpreter/builtins/hooks/alias.rs`), which
  re-enters the registry under the target name.
- `socket_set_timeout()` is deprecated since PHP 8.5. A registry builtin has no
  run-time deprecation, so it is a version-prelude wrapper that reports
  `E_DEPRECATED` under the 8.5 profile and forwards to `stream_set_timeout()`;
  inside `eval()` the alias hook raises the same notice from the contract.
- `uniqid("", true)` now appends php-src's `%.8F` suffix (one digit, a dot and
  eight decimals); it used to append eight hexadecimal digits after the dot.
- Differences that belong to the alias targets were left to their owners: the
  `mode` / `uri` stream metadata (#2630, #2604), `stream_set_write_buffer()`
  returning `0` (task `fa488748`), `fwrite()` without `$length` (step 6) and
  `disk_free_space()` raising no warning for a missing directory.
- `ini_alter` moved to step 4a: `ini_set` is declared by four different
  preludes selected by usage, so the alias needs the ini family's injection
  rules rather than a registry binding.

## Step 2a notes

- `acosh`, `asinh`, `atanh`, `expm1`, `log1p` call the libm routine of the same name
  and `fpow` (PHP 8.4) calls libm `pow`, in compiled code and in `eval()`, so both
  return the same bits.
- The eval float coercion (`eval_float_value`) re-parsed the argument's 14-digit PHP
  string form; every eval math builtin lost precision (`eval('return sinh(M_PI);')`)
  and a NAN argument raised the NAN-to-string warning. It now reads the float payload.
- Left to their own tasks: a string-typed argument to a libm builtin does not compile
  (`sinh("2")`, task `fc5d4374`), and the registry does not gate a function on its
  contract `since` version, so `fpow` also compiles under `--php 8.3` (task `6911868c`).

## Step 2b notes

- `array_find_key` is done: it is mode -1 of the keyed predicate runtime
  (`__rt_array_predicate_boxed`) that already serves `array_find`, `array_any` and
  `array_all`, so the callback rules and the ownership boundary are shared. Inside
  `eval()` it runs through the runtime bridge (below).
- `array_change_key_case` with `CASE_LOWER` / `CASE_UPPER` is done on
  `__rt_array_change_key_case`. A `mixed` argument is accepted and validated at run time.
- The eight callback variants are done on `__rt_array_udiff_uintersect`, in the two-array
  form like the existing `array_udiff` / `array_uintersect`. They scan instead of sorting
  as php-src does, so the comparator is called in a different order. One result differs:
  when a key comparator reports two keys of the first array as equal, php-src keeps only
  the first in `array_intersect_ukey` / `array_uintersect_uassoc`; the scan keeps both
  (documented in `docs/php/arrays.md`).
- The functions of steps 2b to 2d are registry builtins without an interpreter
  implementation. Inside `eval()` they run through the runtime bridge (see "Eval runtime
  bridge"), covered by `tests/codegen/eval_runtime_bridge.rs`.

## Step 2c notes

- Done, each fuzzed against PHP 8.5.10 (zero differences): `strrchr`, `strspn`,
  `strcspn`, `substr_compare`, `str_shuffle`, `soundex`, `levenshtein`, `utf8_encode`,
  `utf8_decode`, `strnatcmp`, `strnatcasecmp`, `version_compare`, `str_increment`,
  `str_decrement`, `stripcslashes`, `quoted_printable_decode`, `htmlspecialchars_decode`,
  `similar_text`, `strtok`, `metaphone`, `hebrev`, `convert_uuencode`, `convert_uudecode`.
- `substr_compare` returns the raw byte difference, like PHP 8.5.10.
- The version prelude now ignores a same-named function declared inside a namespace
  (`program_declares_global`): before, `namespace App; function uniqid() {}` removed the
  global `uniqid()` from the program.
- Not done here: `strpbrk` (PR #2670 owns it), `str_rot13` (#2657), `stristr` (#2634).
  All three Pull Requests have merged.
- `doubleval`, `metaphone` and `strcoll` are deprecated under the PHP 8.6 profile, with
  PHP 8.6.0's messages. A registry builtin's deprecation is raised by the direct call and,
  for every dynamic call form, by its callable wrapper (`emit_wrapper_builtin_deprecation`);
  before this, `utf8_encode(...)` or `$name()` called it silently. The other 8.6 deprecations elephc misses (`is_double`, `is_integer`,
  `is_long`, `spl_classes`, `spl_object_hash`, `SORT_LOCALE_STRING`) are task `1b580483`.
- `array_change_key_case` throws PHP 8.6's `ValueError` for a `$case` other than 0 or 1
  under the 8.6 profile; 8.5 folds every non-zero value to upper case.
- `strcoll` is `__rt_strcoll`, which hands both strings NUL-terminated to libc's function,
  so it follows the collation `setlocale()` selected.
- `http_build_query`, `unpack` and `get_html_translation_table` are native too.
  `get_html_translation_table` carries entity tables and charset maps generated from PHP
  8.5.10 as runtime data (about 22 KiB in every binary) and declares
  `array<string, string>` so its result can feed `strtr()`.
- The checker rejects `$i--` in a descending `for` loop (task `ace22c1a`, found while
  writing the PHP `hebrev`).
- Found on the way and fixed: on x86_64 `-$float` compiled to `0.0 - x` and lost the sign
  of zero; it now flips the sign bit like the AArch64 `fneg`. The mixed negation path has
  the same defect on every target and is task `c82c9d78`.
- Found and left as tasks: `htmlentities()` encodes only the `htmlspecialchars` set
  (`0f6bde1b`).
- Still open in this step: `localeconv` (the libc function has the same name as the PHP
  one, so it cannot be an `extern` declaration; it needs a runtime helper that reads
  `struct lconv`) and `crypt` (PHP ships its own DES, MD5, Blowfish and SHA crypt; libc's
  `crypt` differs per platform). Both move to step 4b with the other libc-backed functions.

## Step 3 notes

- 121 platform-independent constants were added as plain catalog values. The `ASSERT_*`
  constants and `FILE_TEXT` / `FILE_BINARY` carry PHP's deprecation: the catalog reason and
  a row in `GLOBAL_CONSTANT_DEPRECATIONS`, the table the backends read
  (`catalog_constant_deprecations_have_runtime_rows` keeps the two in step).
- The new constants live in the general `CONSTANTS` table. They were first placed inside
  `PGSQL_CONSTANTS`, which made `get_defined_constants(true)['pgsql']` report them;
  `pgsql_constant_table_holds_only_pgsql_constants` now guards that table.
- `CHAR_MAX` (255 on Linux AArch64, 127 elsewhere) and `STREAM_PF_INET6` (30 on Apple
  targets, 10 on Linux) are target-dependent.
- Left for step 4b: the 73 `nl_langinfo()` items (they differ between glibc and Apple's
  libc, and several exist only in glibc) and the seven `CRYPT_*` constants, which only make
  sense with `nl_langinfo()` and `crypt()`.

## Step 4a notes

- Split decided on 2026-12-12: 4a.2a is the ini configuration surface (this note), 4a.2b
  `set_time_limit` with the `max_execution_time` CPU timer.
- `ini_parse_quantity` and `get_cfg_var` are native runtime routines (decision of
  2026-12-12, superseding the prelude wording below for these two). `ini_parse_quantity`
  ports `zend_ini_parse_quantity_internal()` with the signed result, warnings included, and
  sends them to the dispatcher as fragments so no heap block is live under an error handler.
  `get_cfg_var` reads a `[name, value]` table the lowering emits from `--ini` /
  `elephc.toml`, seeded outside `--web` with the six entries the PHP CLI configures itself
  (`INI_DEFAULT("display_errors")` and `HARDCODED_INI`); array entries (`name[]=value`) are
  not modeled.
- `include_path` lives in the runtime words `_include_path_ptr/len` (0 means the startup
  value, `.` unless `--ini` sets another). The ini wrappers move it through the internal
  `__elephc_ini_set_include_path`, which accepts a NUL byte as `ini_set()` does, while
  `set_include_path()` throws. It is reset at program exit, at the end of each `--web`
  request and at the start of each application-lifecycle request. `include`/`require` and `$use_include_path` still ignore it.
- `ini_alter` is a wrapper injected with `ini_set` (CLI and `--web`), probed like it, and
  takes the `intl.*` literal rewrite too.
- 4a.2b: `max_execution_time` keeps its text in `_time_limit_ptr/len` (0 means the startup
  value from `--ini`, `0` by default) and the armed seconds in `_time_limit_seconds`, read
  `strtol`-style as php-src's `OnUpdateTimeout` does. The ini wrappers move it through the
  internal `__elephc_ini_time_limit_get/set`; `set_time_limit()` formats its integer and goes
  through the same setter. The timer is `ITIMER_PROF`/`SIGPROF` (decision of 2026-12-10), or
  `ITIMER_VIRTUAL`/`SIGVTALRM` when the monitoring sampler is linked (decision of 2026-12-12),
  chosen by the prologue in `_time_limit_mode`. The signal handler only formats PHP's fatal
  into a frame buffer, writes it once and calls `_exit(255)`, so it touches no heap and runs no
  shutdown function. Libraries and the application lifecycle never arm; a request lifecycle
  arms in the handler prologue and disarms in its epilogue and in the request reset.
- 4a.3b: `forward_static_call()` and `forward_static_call_array()` reuse the
  `call_user_func*()` lowering. A static method callback known at compile time gets a
  `@forward@Class::method` descriptor (`ir_lower::expr::forward_static_calls`) whose operand
  is the called class: the frame's when the lexical class is `Class` or extends it, a compare
  chain over `Class`'s family when `Class` extends the lexical class. An object callback
  naming a static method picks the object's run-time class with an `instanceof` chain over
  its declared class's family, unless a descendant redeclares the method. Any other callback
  is lowered as `call_user_func*()`, so a callback known only at run time does not forward in
  compiled code (documented). The eval home is Magician, like `call_user_func()`: it is a
  callable-dispatch builtin with no native routine for the runtime bridge, and there every
  resolved static method callback forwards.
- 4a.4: `declare(ticks=N)` works (decision of 2026-12-13: the directive is no longer ignored,
  so tick functions fire as in PHP). The parser tracks the value per file and wraps each
  statement php-src follows with a `TICKS` opcode as `Synthetic([stmt, \__elephc_tick(N);])`,
  following `zend_compile_stmt()` and the double-tick check of `zend_emit_tick()` in PHP 8.5
  (8.6.0-dev differs after assignments). The internal `__elephc_tick` lowers to a Core
  operation that counts statements in one shared counter, dispatches pending PCNTL signals
  when the program installs handlers, then runs the list. The list is a runtime linked list
  of `[next, descriptor, arguments, scope, calling]` nodes; `unregister_tick_function()`
  compares descriptors as `zend_fcc_equals()` does (`__rt_callable_same_target`) and throws
  php-src's `Error` for the running entry. Removal and the end-of-script release
  (`__rt_tick_release`, after the main epilogue's static cleanup and on every `--web`
  request) free the node first and release its owners inside a cleanup boundary.
  `eval()` rejects the directive and the two
  functions are pending there, like `register_shutdown_function()`. An AOT `class_alias()`
  name is a separate class for the comparison (#1584).
- 4a.5 is split like 4a.2 and 4a.3: 4a.5a `phpcredits`, 4a.5b `debug_zval_dump`, 4a.5c
  `getopt`. 4a.5a: php-src's credits are static text (`credits_ext.h` lists every bundled
  extension whatever the build links), kept in `src/phpcredits_text.rs` and rendered in the
  CLI's text form, also under `--web` like `phpinfo()`. Constant flags print one string; run-time
  flags print each section through the Core operation `EchoIfFlagSet`. Bit 128 is php-src's
  `PHP_CREDITS_WEB`, which has no PHP constant. Pending in `eval()`.
- 4a.5b `debug_zval_dump`: the var_dump renderers take a `_vd_zval` mode word, so both builtins
  share one walker. The annotations follow PHP 8.5; the counts are elephc's header owner counts
  (a hash minus its pins), read only at exact live allocation bases, and differ from PHP's (no
  by-value parameter owner, strings copied into containers). An empty array prints `interned`,
  a list-shaped hash prints `packed`. Nested resources now render in `var_dump()` too. Pending
  in `eval()`.
- 4a.6a `parse_ini_string`: a native port of php-src's ini engine under
  `src/codegen_support/runtime/system/ini_parse/` (decision of 2026-12-17: one Pull Request
  for the engine and `parse_ini_string`, then `parse_ini_file` on top of it). The scanner
  reproduces `zend_ini_scanner.l` rule by rule (re2c longest match, first rule on a tie, its
  states and `YYFILL` end), the driver is bison's `yyparse()` over the tables of
  `zend_ini_parser.y` with `yysyntax_error()`'s message, and the actions port
  `zend_ini_get_constant()`, `zend_ini_get_var()`, `zend_ini_do_op()`, `normalize_value()` and
  the two callbacks of `basic_functions.c`. A parse owns one heap context (input copy, state
  stack, parser stacks sized `min(YYMAXDEPTH, 4 * len + 16)`, a string arena, the result),
  released in one place, and a cleanup record covers the parse because an array constant's
  warning can run a throwing handler. The constants are a table the lowering emits from
  `Module::global_constants`, so run-time-only `define()`s read as their name (documented);
  `${name}` reads the `get_cfg_var()` table, then the environment. Eval home: the runtime
  bridge.
- 4a.6b `parse_ini_file`: the same engine behind a native port of php's include-style open
  (`php_stream_open_wrapper()` with `USE_PATH | REPORT_ERRORS | STREAM_OPEN_FOR_INCLUDE`),
  `__rt_stream_include_open` in `src/codegen_support/runtime/io/include_open.rs`:
  `php_resolve_path()` over `include_path`, then the executing file's directory, with a
  `phar://` entry serving the names inside its archive; its `url_stat` is asked first, and a
  candidate it finds but that does not open (a directory) ends the search with a failed open,
  as in php (`elephc_phar_url_stat`, from the archive's manifest alone). Every `phar://` path
  is folded as `phar_fix_filepath()` folds it and checked as `phar_path_check()` checks it
  before an open, a write or an unlink (#2965), while `Phar::offsetExists()` looks its name
  up unfolded, in the manifest (outside `.phar`) or among the virtual directories
  (`elephc_phar_has_entry`), as php does; the other ArrayAccess methods, `addFromString()`
  and `delete()` take the name as written too, with php's checks, refusals and exceptions
  (`elephc_phar_entry_op`). The phar bridge loads an
  archive as php does for both reads and `url_stat`: one manifest walk per format, and a zip
  php's loader refuses (an entry in a method other than stored, deflate or bzip2, an empty
  name, a bad local header or extra field, an end record that does not end the archive) is
  refused whole; a tar is walked as `phar_parse_tarfile()` walks it (header checksums, old
  v7 tars, the last record of a name, GNU long names, pax headers, links) and detected as
  `phar_is_tar()` detects it; an entry's first read checks its CRC-32 (zip, unsigned native)
  and a zip entry's local header, as `phar_postprocess_file()` does. The
  wrappers that open themselves
  (`php://`, `phar://`, `compress.*://`, `php://filter/`) are finished by
  `__rt_parse_ini_file`, and the bytes are read as `zend_stream_fixup()` reads them. A
  cleanup record is linked before the first allocation. User wrappers are not called (#2943)
  and a `phar://` entry that does not open lacks php's `phar error` text (#2942). Eval home:
  the runtime bridge.

## Decisions for steps 4a to 5

Answered by the user on 2026-12-07:

- `eval()` for the native functions: a bridge from the interpreter to the compiled runtime
  routines, not one interpreter implementation each. See "Eval runtime bridge" below.
- Script identity: `getmyuid`, `getmygid`, `getmyinode`, `getlastmod` and `get_current_user`
  describe the executable of the compiled program.
- Families that live in preludes on `main` (ini, locale, pack, parse_str, password): keep
  them as preludes and extend them where this plan needs it (`ini_parse_quantity`,
  `get_cfg_var`, `localeconv`, `nl_langinfo` items). Their port to native runtime routines is
  a separate, later plan: Code Journal plan `53be3819`.
- Commits: the work up to the native port was committed on `feat/standard`, which merged
  as PR #2678 on 2026-12-09.

Startup locale (decision of 2026-12-08, branch `feat/startup-locale-escapeshell`, a Pull
Request of its own, merged as #2695 on 2026-12-11):

- A compiled program starts like PHP 8.2+: `__rt_startup_locale` runs
  `setlocale(LC_CTYPE, "C.UTF-8")`, falling back to `"C"`, from the CLI entry and once in the
  `--web` master. Library entries (cdylib, staticlib, PHP extension) leave the host's locale
  alone.
- `escapeshellarg()` / `escapeshellcmd()` are native runtime routines that classify bytes with
  libc `mblen()`, so they keep valid UTF-8 and drop invalid bytes as PHP does, and raise the
  `ValueError`s for a NUL byte and for an argument or result past `sysconf(_SC_ARG_MAX)`.
- The iconv bridge no longer installs a UTF-8 `LC_CTYPE` on its first conversion: the program
  already has one, and the bridge used to undo a user's `setlocale()`.
- The PCRE2 shim keeps PCRE2's built-in tables under `C` and `C.UTF-8`, as php-src does, because
  Darwin's `C.UTF-8` maps Latin-1 and would widen `\w` and `/i` (pcre2 recipe revision 12).
- Not done: php-src resets `LC_CTYPE` at the end of each request that changed it
  (`PHP_RSHUTDOWN(basic)`); `--web` workers do not yet.

No longer open:

- Where to cut the Pull Request. The first Pull Request is #2678 (aliases, constants,
  string and array functions, runnable inside `eval()`); later slices merged as their own
  Pull Requests (for example #2695, #2775, #2784, #2966 and #3021).

## Eval runtime bridge

`elephc_builtin_contract::eval_runtime_bridge_names()` lists the registry builtins Magician
does not implement. Their eval route is `BackendImplementation::RuntimeBridge`: when a
program links eval, the catalog registration
(`src/codegen/lower_inst/builtins/eval/runtime_bridge.rs`) registers each builtin's callable
wrapper as an internal native function, so `eval()` code, compiled code and callable
dispatch all run the same `__rt_*` routine. The host also links the bridge libraries those
wrappers reference (`crate::builtins::registry::eval_runtime_bridge_libraries()`).

A function added in steps 4a to 4e gets its eval home by joining that list, provided its
callable wrapper is supported.

Done on 2026-12-07 for the 37 native functions of steps 2b to 2d:

- Magician binds a bridged builtin like PHP binds an internal function
  (`crates/elephc-magician/src/interpreter/builtins/runtime_bridge.rs`): the contract
  deprecation is raised before the call (`utf8_encode`, `utf8_decode`), `null` passed to a
  non-nullable scalar parameter is deprecated and cast, and `ArgumentCountError` uses the
  internal wording for too few and too many arguments.
- The registry signature drops `?T` from scalar parameters; the bridge restores it from the
  contract so an omitted or `null` `?int` reaches the lowering as `null` (`strspn` length).
- `strtok()` holds its string between calls. `__rt_strtok_release` frees it at program exit
  and between web requests, before the request arena is reset.

Limits, with their owner:

- `similar_text($a, $b, $percent)` inside `eval()` throws `ArgumentCountError`: the callable
  wrapper takes the two strings only (task `decdf6eb`).
- An argument weak mode cannot coerce stops the fragment with "eval() runtime failed" instead
  of a `TypeError`. This is Magician's behavior for every native function, user functions
  included (journal entries `87d444bf`, `e9dd8803`, branch `feat/strict-mode`).
- Arrow functions are not supported by Magician, so a callback inside `eval()` has to be a
  string or a `function () {}` closure. `array_map("name", ...)` inside `eval()` leaves heap
  blocks live for any callee; both predate the bridge.

## Native port

Decision (user, 2026-12-06): minimum PHP code; every ext/standard function is a native
runtime routine in hand-emitted assembly for AArch64 and x86_64, like the existing core
string and array functions. No PHP-source prelude, no builder prelude, no Rust bridge crate
for these. From here on steps 4a to 6 follow the same rule.

What stays from the prelude work: contracts (their kind changes from `PreludeProvided` to
`Function`), codegen tests and fixtures, docs rows, examples, and the plain-PHP sources as
fuzz oracles against PHP 8.5.10. What is replaced per function: the PHP body, the
`standard_prelude::FUNCTIONS` / `version_prelude::PROBED_FUNCTIONS` / parity-list /
`extract.py` entries, by a `builtin!` home, a `RuntimeFnId`, a lowering arm, a `__rt_*`
emitter for both architectures, and an `eval()` home in Magician (which also removes the
"only inside `eval()` when the host program uses it" limit).

Port order (simplest first):

- [x] Byte scans: `strspn`, `strcspn`, `strrchr`, `substr_compare`.
- [x] Byte transforms: `utf8_encode`, `utf8_decode`, `stripcslashes`, `quoted_printable_decode`,
  `htmlspecialchars_decode`, `convert_uuencode`, `convert_uudecode`, `hebrev`, `str_increment`,
  `str_decrement`, `str_shuffle`.
- [x] Comparisons and metrics: `strnatcmp`, `strnatcasecmp`, `version_compare`, `levenshtein`,
  `similar_text`, `soundex`, `metaphone`, `strcoll`.
- [x] Stateful and structured: `strtok`, `unpack`, `http_build_query`,
  `get_html_translation_table`, `array_change_key_case`.
- [x] Callback set operations: `array_diff_ukey`, `array_udiff_assoc`, `array_udiff_uassoc`,
  `array_diff_uassoc`, `array_intersect_ukey`, `array_uintersect_assoc`,
  `array_uintersect_uassoc`, `array_intersect_uassoc`, next to
  `src/codegen_support/runtime/arrays/array_udiff_uintersect.rs`.
- [x] Remove `src/standard_prelude/` and its plumbing.

`unpack`, `http_build_query` and `get_html_translation_table` are written once for both
architectures on `src/codegen_support/runtime/portable.rs`, a macro assembler whose
operations emit the equivalent AArch64 and x86_64 instructions. Use it for the remaining
byte-oriented helpers of steps 4a to 6.

Every group was compared with PHP 8.5.10 on linux-x86_64 and, in bridge-free fixtures (direct
calls and literal closures), on linux-aarch64 under qemu. `str_shuffle` after `mt_srand()` and
the callable-string forms were only run on x86_64: the local aarch64 toolchain cannot link the
Rust bridge crates they pull in. CI covers the other targets.

Limits left as tasks: a dynamic call of `similar_text` takes the two strings only (task
`decdf6eb`, by-reference outputs through callable wrappers); `number_format()` rounds half to
even and prints a negative zero (`cd6b9658`, pre-existing); a runtime string that names a
builtin is not accepted by `usort` and the comparator set operations (`62b43211`,
pre-existing); `sprintf("%g")` exponent form (`2e96fe52`, pre-existing).

## Signature audit

Taken on 2026-12-06 by comparing `ReflectionFunction` parameters from PHP 8.5.10
with `scripts/docs/builtin_registry.json` for the 403 `standard` functions both
sides have. The row in the compatibility table counts names, so none of this
shows there.

Missing trailing parameters: `array_column` (`index_key`), `array_keys`
(`filter_value`, `strict`), `array_unique` (`flags`), `array_walk` and
`array_walk_recursive` (`arg`), `sort`, `rsort`, `asort`, `arsort` (`flags`),
`copy`, `file`, `file_put_contents`, `mkdir`, `opendir`, `rename`, `rmdir`,
`unlink` (`context`), `exec` (`output`, `result_code`), `passthru` and `system`
(`result_code`), `fgets` (`length`), `fwrite` (`length`, which `fputs` inherits),
`getimagesize` and `getimagesizefromstring` (`image_info`), `glob` (`flags`),
`html_entity_decode` (`flags`, `encoding`), `htmlentities` and `htmlspecialchars`
(`double_encode`), `is_callable` (`syntax_only`, `callable_name`), `nl2br`
(`use_xhtml`), `readfile` (`use_include_path`, `context`), `scandir`
(`sorting_order`, `context`), `stream_socket_client` (five parameters) and
`stream_socket_server` (`flags`, `context`).

Variadic shape to recheck (the registry lists more fixed parameters than PHP):
`array_multisort`, `array_replace`, `array_replace_recursive`, `array_udiff`,
`array_uintersect`. `array_map()` with more than one array is rejected.

Parameter names that differ, which breaks named arguments: `array_multisort`,
`array_udiff`, `array_uintersect` (`array1` for `array`),
`getimagesizefromstring` (`data` for `string`), `iptcembed`, `iptcparse`,
`setcookie` and `setrawcookie` (`expires` for `expires_or_options`),
`stream_context_get_options`, `stream_filter_append`, `stream_filter_prepend`.

Required counts: `closedir`, `readdir`, `rewinddir` require a handle that PHP
makes optional; `fsockopen` and `pfsockopen` require the port. By-reference:
`str_replace` and `str_ireplace` do not mark `count`.

The session record lives in Code Journal plan `bd89cb23`.
