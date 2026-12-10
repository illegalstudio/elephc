<?php
$constants = get_defined_constants(true)['pgsql'];
echo count(get_extension_funcs('pgsql')), ' ', count($constants), ' ';
echo class_exists('PgSql\\Connection') ? 'class' : 'resource', ' ';
echo defined('PGSQL_ERRORS_SQLSTATE') ? 'context' . $constants['PGSQL_ERRORS_SQLSTATE'] : '-', ' ';
echo defined('PGSQL_TUPLES_CHUNK') ? 'chunks' : '-', ' ';
echo function_exists('pg_close_stmt') ? 'close-stmt' : '-', ' ';
echo defined('PGSQL_CONNECTION_SSL_STARTUP') ? 'ssl' . $constants['PGSQL_CONNECTION_SSL_STARTUP'] : '-', ' ';
$connect = new ReflectionFunction('pg_connect');
echo $connect->hasReturnType() ? (string) $connect->getReturnType() : 'untyped', ' ';
$trace = new ReflectionFunction('pg_trace');
$select = new ReflectionFunction('pg_select');
$rows = new ReflectionParameter('pg_copy_from', 'rows');
echo $trace->getNumberOfParameters(), ' ', $select->getNumberOfRequiredParameters(), ' ', (string) $rows->getType(), "\n";
