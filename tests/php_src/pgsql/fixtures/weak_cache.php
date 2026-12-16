<?php
$dsn = (string) getenv('ELEPHC_PGSQL_CONNINFO');
$original = pg_connect($dsn . ' application_name=weak_original');
$other = pg_connect($dsn . ' application_name=weak_other');
var_dump($original === pg_connect($dsn . ' application_name=weak_original'));
$oldPid = pg_get_pid($original);
pg_connect($dsn . ' application_name=weak_other');
unset($original);
$replacement = pg_connect($dsn . ' application_name=weak_replacement');
$reopened = pg_connect($dsn . ' application_name=weak_original');
var_dump($replacement !== $reopened, pg_get_pid($reopened) !== $oldPid);
pg_close($reopened);
var_dump($other === pg_connect($dsn . ' application_name=weak_other'));
