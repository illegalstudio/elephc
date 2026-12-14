<?php

// Prints the INI settings this binary was compiled with. A compiled program has no
// php.ini to read at startup, so the values are baked in at compile time, here from the
// [ini] table of the elephc.toml beside this file: elephc reads the nearest elephc.toml
// above the compiled PHP file, the same one native dependencies use.
//
//   elephc build examples/project-ini/main.php
//
// An `--ini` on the command line wins over the file for the same directive:
//
//   elephc build --ini mbstring.language=English examples/project-ini/main.php
//
// Reference PHP prints the same with the values passed as -d flags (or in its php.ini):
//
//   php -n -d mbstring.language=Japanese -d opcache.enable_cli=1 \
//       -d opcache.memory_consumption=64 -d include_path=.:/usr/share/php \
//       -d max_execution_time=30 examples/project-ini/main.php

/** Prints one setting, its name padded so the values line up. */
function show(string $name, string $value): void
{
    echo str_pad($name, 28), $value, "\n";
}

show('mbstring.language', (string) mb_language());
show('opcache.enable_cli', var_export(ini_get('opcache.enable_cli'), true));
show('opcache.memory_consumption', (string) ini_get('opcache.memory_consumption'));
show('include_path', get_include_path());
show('get_cfg_var(include_path)', var_export(get_cfg_var('include_path'), true));
show('php_ini_loaded_file()', var_export(php_ini_loaded_file(), true));

// include_path is the one directive here a script moves at runtime; ini_restore() puts the
// compiled value back.
$previous = set_include_path(get_include_path() . PATH_SEPARATOR . 'lib');
show('set_include_path() returned', $previous);
show('include_path now', (string) ini_get('include_path'));
ini_restore('include_path');
show('after ini_restore()', get_include_path());

// max_execution_time limits the CPU time the program may spend, armed before the first
// statement. set_time_limit() restarts the count with a new limit, and 0 lifts it.
show('max_execution_time', (string) ini_get('max_execution_time'));
set_time_limit(5);
show('after set_time_limit(5)', (string) ini_get('max_execution_time'));
ini_restore('max_execution_time');
show('after ini_restore()', (string) ini_get('max_execution_time'));

// ini_parse_quantity() reads the shorthand byte counts INI values use.
show('memory_limit in bytes', (string) ini_parse_quantity((string) ini_get('memory_limit')));
