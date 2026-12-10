<?php

$dsn = (string)getenv('ELEPHC_PGSQL_CONNINFO');
$first = pg_connect($dsn);
if ($first === false) { exit(1); }
$fallback = pg_pconnect($dsn);
if ($fallback === false) { exit(2); }
var_dump(ini_get('pgsql.allow_persistent'), $first === $fallback, pg_get_pid($first) === pg_get_pid($fallback));
pg_close($first);
