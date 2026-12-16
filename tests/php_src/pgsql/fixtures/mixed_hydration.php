<?php
$source = $argc > 0 ? 'class PgRuntimeRow {
    public int $n;
    public function __construct(bool $reject = false) {
        if ($reject) { throw new RuntimeException("Rejected row " . $this->n); }
        echo "Fetched row ", $this->n, "\n";
    }
}' : '';
eval($source);
$db = pg_connect((string)getenv('ELEPHC_PGSQL_CONNINFO'));
$result = pg_query($db, 'SELECT n FROM (VALUES (10), (20)) AS rows(n) ORDER BY n');
try {
    pg_fetch_object($result, null, 'PgAbsentRow');
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
$first = pg_fetch_object($result, null, 'PgRuntimeRow');
var_dump(get_object_vars($first)['n']);
try {
    pg_fetch_object($result, null, 'PgRuntimeRow', [true]);
} catch (RuntimeException $error) {
    echo $error->getMessage(), "\n";
}
var_dump(pg_fetch_object($result, null, 'PgRuntimeRow'));
