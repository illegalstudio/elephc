<?php

$dsn = (string)getenv('ELEPHC_PGSQL_CONNINFO');
$first = pg_pconnect($dsn);
if ($first === false) { exit(1); }
var_dump(ini_get('pgsql.max_links'), ini_get('pgsql.max_persistent'), ini_get('pgsql.auto_reset_persistent'));
var_dump(@pg_pconnect($dsn . ' application_name=extra') === false);
$plain = pg_connect($dsn);
if ($plain === false) { exit(2); }
var_dump(@pg_connect($dsn, PGSQL_CONNECT_FORCE_NEW) === false);
$pid = pg_get_pid($first);
pg_query_params($plain, 'SELECT pg_terminate_backend($1::int)', [$pid]);
$recovered = pg_query($first, 'SELECT 1 AS ok');
if ($recovered === false) { exit(3); }
var_dump(pg_fetch_result($recovered, 0, 0), pg_get_pid($first) !== $pid);
pg_close($plain);
pg_close($first);
