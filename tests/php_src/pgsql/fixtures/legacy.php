<?php
$db = pg_connect((string) getenv('ELEPHC_PGSQL_CONNINFO'));
var_dump(is_resource($db), get_resource_type($db), class_exists('PgSql\\Connection'));
$result = pg_query($db, 'SELECT 42 AS answer');
var_dump(is_resource($result), get_resource_type($result));
var_dump(pg_fetch_result($result, 0, 'answer'));
try {
    pg_num_rows($db);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
$id = get_resource_id($result);
$alias = $result;
var_dump(pg_free_result($result), is_resource($alias), get_resource_type($alias));
var_dump($id === get_resource_id($alias), gettype($alias));
try {
    pg_num_rows($alias);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
function fetchOnce($db) {
    $row = pg_query($db, 'SELECT 1');
    return pg_fetch_result($row, 0, 0);
}
echo fetchOnce($db), "\n";
var_dump(count(get_resources('pgsql result')));
pg_query($db, 'BEGIN');
$oid = pg_lo_create($db);
$lob = pg_lo_open($db, $oid, 'w+');
var_dump(is_resource($lob), get_resource_type($lob), pg_lo_close($lob), is_resource($lob));
pg_query($db, 'ROLLBACK');
class LegacyTypedRow {
    private int $value;
    public function __construct() {
        echo "constructor read ", $this->value, "\n";
    }
}
$badRow = pg_query($db, "SELECT 'bad' AS value");
try {
    pg_fetch_object($badRow, 0, 'legacytypedrow');
} catch (Exception $rowError) {
    echo $rowError->getMessage(), "\n";
    echo $rowError->getPrevious()->getMessage(), "\n";
}
try {
    pg_fetch_object($badRow, 0, 'stdClass', ['extra']);
} catch (Exception $noConstructor) {
    echo get_class($noConstructor), ' ', $noConstructor->getMessage(), "\n";
}
$other = pg_connect((string) getenv('ELEPHC_PGSQL_CONNINFO') . ' application_name=legacy_other');
$again = pg_connect((string) getenv('ELEPHC_PGSQL_CONNINFO'));
var_dump($again === $db, pg_close($other));
var_dump($again === $db, pg_close($again), is_resource($db));
$persistent = pg_pconnect((string) getenv('ELEPHC_PGSQL_CONNINFO'));
var_dump(get_resource_type($persistent), pg_close($persistent));
try {
    pg_query(false, 'SELECT 42');
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
