<?php
class PgFetchedRow {
    public function __construct() {
        $properties = get_object_vars($this);
        echo "constructor reads ", $properties['label'], "\n";
    }
}

class PgMagicRow {
    public function __set(string $name, mixed $value): void {
        echo "setter ", $name, "\n";
    }
}

class PgUntypedRow {
    private $argument;

    public function __construct() {
        var_dump($this->argument);
    }
}

class PgStoredBase {
    protected int $total;
}

class PgStoredRow extends PgStoredBase {
    private string $label;

    public function __set(string $name, mixed $value): void {
        echo "extra ", $name, "\n";
    }

    public function __construct(string $suffix) {
        echo $this->label, $suffix, "\n";
        var_dump($this->total);
    }
}

$db = pg_connect((string) getenv('ELEPHC_PGSQL_CONNINFO'));
if ($db === false) {
    exit(1);
}
$result = pg_query_params($db, 'SELECT $1::text AS label, $2::text AS missing, 42 AS total', ["O'Brien", null]);
if ($result === false) {
    exit(2);
}
var_dump(pg_num_fields($result), pg_num_rows($result));
$implicit = @pg_query_params('SELECT $1::text AS argument', ['implicit']);
var_dump(pg_fetch_result($implicit, 0, 'argument'));
$invalid = pg_query($db, "SELECT 'bad' AS total");
pg_close($db);
$row = pg_fetch_assoc($result);
var_dump($row['label'], $row['missing'], $row['total']);
var_dump(pg_fetch_assoc($result));
$plain = pg_fetch_object($result, 0, PgFetchedRow::class);
pg_fetch_object($result, 0, PgMagicRow::class);
pg_fetch_object($result, 0, PgStoredRow::class, ['!']);
pg_fetch_object($implicit, 0, PgUntypedRow::class);
try {
    pg_fetch_object($invalid, 0, PgStoredRow::class, ['!']);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
var_dump(pg_free_result($result));
$properties = get_object_vars($plain);
var_dump($properties['label'], $properties['missing'], $properties['total']);
try {
    pg_fetch_object($implicit, 0, 'stdClass', [1]);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}

set_error_handler(function (int $level, string $message): bool {
    if ($level === E_WARNING) {
        $parts = explode(" on PostgreSQL result index ", $message);
        echo $parts[0], " index ";
        var_dump(isset($parts[1]) && (int)$parts[1] > 0 && (string)(int)$parts[1] === $parts[1]);
    }
    return true;
});
var_dump(pg_fetch_assoc($implicit, 4));
var_dump(pg_fetch_array($implicit, 4));
var_dump(pg_fetch_row($implicit, 4));
var_dump(pg_fetch_object($implicit, 4, PgUntypedRow::class));
var_dump(pg_fetch_result($implicit, 4, 0));
var_dump(pg_field_prtlen($implicit, 4, 0));
var_dump(pg_field_is_null($implicit, 4, 0));
var_dump(pg_result($implicit, 4, 0));
try {
    pg_fetch_array($implicit, -1, 0);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
try {
    pg_fetch_array($implicit, 4, 0);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
try {
    pg_fetch_object($implicit, -1, PgUntypedRow::class);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
var_dump(pg_fetch_result($implicit, null, 0), pg_fetch_assoc($implicit), pg_fetch_object($implicit));
restore_error_handler();
