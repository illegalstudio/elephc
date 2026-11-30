<?php
$db = pg_connect((string) getenv('ELEPHC_PGSQL_CONNINFO'));
if ($db === false) {
    exit(1);
}
var_dump(pg_send_query_params($db, 'SELECT $1::text', ['asynchronous']));
$result = pg_get_result($db);
var_dump(pg_fetch_result($result, 0, 0), pg_get_result($db));
var_dump(pg_send_query($db, 'SELECT 1 / 0'));
$error = pg_get_result($db);
var_dump(pg_result_error_field($error, PGSQL_DIAG_SQLSTATE));
$socket = pg_socket($db);
if (!is_resource($socket)) { exit(2); }
$meta = stream_get_meta_data($socket);
var_dump($meta['stream_type'], $meta['eof'], $meta['seekable']);
var_dump(pg_socket_poll($socket, 0, 1, 0), stream_set_blocking($socket, false));
$read = [];
$write = [$socket];
$except = [];
var_dump(stream_select($read, $write, $except, 0));
fclose($socket);
var_dump(pg_get_pid($db) > 0);
pg_close($db);
