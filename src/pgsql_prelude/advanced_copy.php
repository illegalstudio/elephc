<?php

function pg_put_copy_data(PgSql\Connection $connection, string $cmd): int {
    return elephc_pg_copy_write($connection->__elephc_handle(), bin2hex($cmd), 0);
}

function pg_put_copy_end(PgSql\Connection $connection, ?string $error = null): int {
    return elephc_pg_copy_end($connection->__elephc_handle(), $error, 0);
}

function pg_put_line(mixed $connection, string $query = ""): bool {
    if ($connection instanceof PgSql\Connection) {
        $conn = __elephc_pg_link($connection, __FUNCTION__);
    } else {
        $query = (string)$connection;
        $conn = __elephc_pg_link(null, __FUNCTION__);
    }
    return elephc_pg_copy_write($conn->__elephc_handle(), $query, 1) === 1;
}

function pg_end_copy(?PgSql\Connection $connection = null): bool {
    $conn = __elephc_pg_link($connection, __FUNCTION__);
    return elephc_pg_copy_end($conn->__elephc_handle(), null, 1) === 1;
}

function __elephc_pg_begin_copy(PgSql\Connection $connection, string $table, string $separator, string $null_as, bool $incoming): bool {
    if (strlen($separator) !== 1) { throw new ValueError("COPY separator must be one character"); }
    if (strpos($table, "\0") !== false || strpos($null_as, "\0") !== false || $separator === "\0") {
        throw new ValueError("COPY arguments must not contain any null bytes");
    }
    $direction = $incoming ? " FROM STDIN" : " TO STDOUT";
    $delim = pg_escape_literal($connection, $separator);
    // PHP accepts the null marker in the spelling of a PostgreSQL escape string.
    $decoded = elephc_pg_copy_marker($null_as);
    if ($decoded === null) { return false; }
    $marker = pg_escape_literal($connection, $decoded);
    if ($marker === false || $delim === false) { return false; }
    $sql = "COPY " . $table . $direction . " DELIMITER " . $delim . " NULL AS " . $marker;
    return elephc_pg_copy_start($connection->__elephc_handle(), $sql, (int)$incoming) === 1;
}

function pg_copy_to(PgSql\Connection $connection, string $table_name, string $separator = "\t", string $null_as = "\\\\N"): array|false {
    if (!__elephc_pg_begin_copy($connection, $table_name, $separator, $null_as, false)) { return false; }
    $rows = [];
    $key = $connection->__elephc_handle();
    while (true) {
        $hex = elephc_pg_copy_read($key);
        if ($hex === null) { return false; }
        if ($hex === "") { return $rows; }
        $rows[] = hex2bin($hex);
    }
}

function pg_copy_from(PgSql\Connection $connection, string $table_name, iterable $rows, string $separator = "\t", string $null_as = "\\\\N"): bool {
    if (!__elephc_pg_begin_copy($connection, $table_name, $separator, $null_as, true)) { return false; }
    $key = $connection->__elephc_handle();
    $complete = false;
    try {
        foreach ($rows as $value) {
            $row = (string)$value;
            if ($row !== "" && !str_ends_with($row, "\n")) { $row .= "\n"; }
            if (elephc_pg_copy_write($key, bin2hex($row), 0) !== 1) { return false; }
        }
        $complete = true;
    } finally {
        if (!$complete) { elephc_pg_copy_end($key, "COPY input interrupted", 2); }
    }
    return elephc_pg_copy_end($key, null, 2) === 1;
}
