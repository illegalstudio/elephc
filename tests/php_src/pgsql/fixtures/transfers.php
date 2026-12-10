<?php
$db = pg_connect((string) getenv('ELEPHC_PGSQL_CONNINFO'));
if ($db === false) {
    exit(1);
}
pg_query($db, 'BEGIN');
pg_query($db, 'CREATE TEMP TABLE pgsql_transfer_test (id integer, label text)');
var_dump(pg_copy_from($db, 'pgsql_transfer_test', ["1\tone", "2\ttwo"]));
$rows = pg_copy_to($db, 'pgsql_transfer_test');
echo implode('', $rows);
var_dump(pg_copy_from($db, 'pgsql_transfer_test', $rows));
try {
    pg_copy_from($db, 'pgsql_transfer_test', false);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
$oid = pg_lo_create($db);
$handle = pg_lo_open($db, $oid, 'w+');
var_dump(pg_lo_write($handle, 'example'), pg_lo_seek($handle, 2, PGSQL_SEEK_SET));
var_dump(pg_lo_read($handle, 3), pg_lo_close($handle));
pg_query($db, 'ROLLBACK');
pg_close($db);
