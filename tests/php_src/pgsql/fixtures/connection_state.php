<?php
$dsn = (string)getenv('ELEPHC_PGSQL_CONNINFO');
$db = pg_connect($dsn);
if ($db === false) { exit(1); }

// Releasing the implicit default leaves the explicit connection usable.
@pg_close();
$result = pg_query($db, 'SELECT generate_series(1, 3) AS n');
echo pg_fetch_assoc($result, 1)['n'], ' ', pg_fetch_assoc($result)['n'], "\n";

// Persistent checkouts share a backend but have distinct PHP wrappers.
$a = pg_pconnect($dsn);
pg_query($a, 'SET search_path TO pg_catalog');
$b = pg_pconnect($dsn);
var_dump($a === $b, pg_get_pid($a) === pg_get_pid($b));
$path = pg_fetch_result(pg_query($b, 'SHOW search_path'), 0, 0);
var_dump($path === 'pg_catalog');
$originalPid = pg_get_pid($a);
pg_query($a, 'BEGIN');
$c = pg_pconnect($dsn, PGSQL_CONNECT_FORCE_NEW);
var_dump($originalPid !== pg_get_pid($c), pg_get_pid($a) === pg_get_pid($c));
var_dump(pg_transaction_status($a) === PGSQL_TRANSACTION_IDLE);

// An unread result prevents a second asynchronous send.
var_dump(pg_send_query($db, 'SELECT 1'), @pg_send_query($db, 'SELECT 2'));
while (pg_get_result($db) !== false) {}

// Unqualified ext/pgsql metadata looks in public. An empty OID requests a new OID.
pg_query($db, 'CREATE TEMP TABLE pgsql_state_probe (id integer)');
var_dump(@pg_meta_data($db, 'pgsql_state_probe'));
pg_query($db, 'BEGIN');
var_dump(is_int(pg_lo_create($db, '')));
pg_query($db, 'ROLLBACK');

// A type lookup fills the request's type cache. Cached names need no query.
$fields = pg_query($db, 'SELECT id, id::text FROM pgsql_state_probe');
echo pg_field_type($fields, 0), ' ', pg_field_table($fields, 0), "\n";
pg_query($db, 'BEGIN');
@pg_query($db, 'SELECT 1 / 0');
echo pg_field_type($fields, 1), ' ', pg_field_table($fields, 0), "\n";
pg_query($db, 'ROLLBACK');

// Reading cached metadata leaves the asynchronous result available to its caller.
pg_send_query($db, 'SELECT 42');
echo pg_field_type($fields, 0), ' ', pg_field_table($fields, 0), "\n";
$pending = pg_get_result($db);
var_dump($pending === false ? false : pg_fetch_result($pending, 0, 0));
