<?php
$db = pg_connect((string)getenv('ELEPHC_PGSQL_CONNINFO'));
pg_query($db, 'CREATE TEMP TABLE pgsql_copy_guard (n integer)');
pg_query($db, 'COPY pgsql_copy_guard FROM STDIN');
var_dump(@pg_query($db, 'SELECT 1'));
var_dump(@pg_query_params($db, 'SELECT $1::int', ['1']));
var_dump(@pg_prepare($db, 'blocked', 'SELECT 1'));
var_dump(@pg_meta_data($db, 'pgsql_copy_guard'));
var_dump(@pg_insert($db, 'pgsql_copy_guard', ['n' => 99]));
var_dump(@pg_copy_from($db, 'pgsql_copy_guard', ['99']));
var_dump(pg_put_copy_data($db, "7\n"), pg_put_copy_end($db));
while (pg_get_result($db) !== false) {}
echo pg_fetch_result(pg_query($db, 'SELECT n FROM pgsql_copy_guard'), 0, 0), "\n";

pg_query($db, 'BEGIN');
$oid = pg_lo_create($db);
$first = pg_lo_open($db, $oid, 'w+');
var_dump(pg_lo_close($first));
$second = pg_lo_open($db, $oid, 'w+');
try { pg_lo_tell($first); } catch (Error $error) { echo $error->getMessage(), "\n"; }
try { pg_lo_close($first); } catch (Error $error) { echo $error->getMessage(), "\n"; }
var_dump(pg_lo_write($second, 'data'), pg_lo_close($second));
pg_query($db, 'ROLLBACK');
