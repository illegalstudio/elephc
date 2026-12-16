<?php
$ordinary = ['rows' => [2, 3], 'enabled' => true];
var_dump(unserialize(serialize($ordinary)) === $ordinary);
var_dump(unserialize(serialize(new stdClass())) instanceof stdClass);

function pg_print_refusal(Throwable $error): void {
    echo get_class($error), ': ', $error->getMessage(), "\n";
}

function pg_check_handle($handle, ReflectionClass $reflection): void {
    echo get_class($handle), ' ', $reflection->isReadOnly() ? 'readonly' : 'mutable', "\n";
    try {
        $reflection->newInstanceWithoutConstructor();
    } catch (Throwable $error) {
        pg_print_refusal($error);
    }
    try {
        $handle->extra = 1;
    } catch (Throwable $error) {
        pg_print_refusal($error);
    }
    try {
        $handle->items[] = 'one';
    } catch (Throwable $error) {
        pg_print_refusal($error);
    }
    try {
        $copy = clone $handle;
    } catch (Throwable $error) {
        pg_print_refusal($error);
    }
    try {
        serialize($handle);
    } catch (Throwable $error) {
        pg_print_refusal($error);
    }
    $name = get_class($handle);
    try {
        unserialize('O:' . strlen($name) . ':"' . $name . '":0:{}');
    } catch (Throwable $error) {
        pg_print_refusal($error);
    }
}

try {
    new PgSql\Connection();
} catch (Throwable $error) {
    pg_print_refusal($error);
}
try {
    new PgSql\Result();
} catch (Throwable $error) {
    pg_print_refusal($error);
}
try {
    new PgSql\Lob();
} catch (Throwable $error) {
    pg_print_refusal($error);
}

$db = pg_connect((string) getenv('ELEPHC_PGSQL_CONNINFO'));
$row = pg_query($db, 'SELECT 1');
pg_query($db, 'BEGIN');
$oid = pg_lo_create($db);
$lob = pg_lo_open($db, $oid, 'r');
pg_check_handle($db, new ReflectionClass('PgSql\Connection'));
pg_check_handle($row, new ReflectionClass('PgSql\Result'));
pg_check_handle($lob, new ReflectionClass('PgSql\Lob'));
try {
    serialize(['result' => $row]);
} catch (Throwable $error) {
    pg_print_refusal($error);
}
try {
    unserialize('a:1:{i:0;O:12:"PgSql\\Result":0:{}}');
} catch (Throwable $error) {
    pg_print_refusal($error);
}
var_dump(unserialize(serialize($ordinary)) === $ordinary);
var_dump(pg_fetch_result($row, 0, 0), pg_lo_tell($lob));
var_dump(pg_lo_close($lob));
var_dump(pg_query($db, 'ROLLBACK') instanceof PgSql\Result);
pg_close($db);
