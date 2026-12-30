<?php

function __elephc_pg_oid(mixed $oid, bool $allow_zero): int {
    if (is_string($oid)) {
        $value = strpos($oid, "\0") === false ? elephc_pg_lob_parse_oid($oid) : -1;
        if ($value < 0) { throw new ValueError("Invalid OID value passed"); }
        return $value;
    } elseif (!is_int($oid)) {
        if (is_object($oid)) { $type = get_class($oid); }
        elseif ($oid === true) { $type = "true"; }
        elseif ($oid === false) { $type = "false"; }
        elseif ($oid === null) { $type = "null"; }
        elseif (is_float($oid)) { $type = "float"; }
        else { $type = gettype($oid); }
        throw new TypeError("OID value must be of type string|int, " . $type . " given");
    }
    $value = (int)$oid;
    if ($value < 0 || (!$allow_zero && $value === 0)) { throw new ValueError("Invalid OID value passed"); }
    return $value;
}

function pg_lo_create(mixed $connection = null, mixed $oid = null): int|string|false {
    if ($connection instanceof PgSql\Connection) {
        $conn = __elephc_pg_link($connection, __FUNCTION__);
    } else {
        $oid = $connection;
        $conn = __elephc_pg_link(null, __FUNCTION__);
    }
    $value = $oid === null ? 0 : __elephc_pg_oid($oid, true);
    $created = elephc_pg_lob_oid($conn->__elephc_handle(), $value, 0);
    if ($created === 0) {
        __elephc_builtin_warning(__FUNCTION__ . "(): Unable to create PostgreSQL large object");
        return false;
    }
    return $created;
}

function pg_lo_unlink(mixed $connection, mixed $oid = null): bool {
    if ($connection instanceof PgSql\Connection) {
        $conn = __elephc_pg_link($connection, __FUNCTION__);
    } else {
        $oid = $connection;
        $conn = __elephc_pg_link(null, __FUNCTION__);
    }
    $value = __elephc_pg_oid($oid, false);
    if (elephc_pg_lob_oid($conn->__elephc_handle(), $value, 1) === 1) { return true; }
    __elephc_builtin_warning(__FUNCTION__ . "(): Unable to delete PostgreSQL large object " . $value);
    return false;
}

function pg_lo_open(mixed $connection, mixed $oid = null, string $mode = ""): PgSql\Lob|false {
    if ($connection instanceof PgSql\Connection) {
        $conn = __elephc_pg_link($connection, __FUNCTION__);
    } else {
        $mode = (string)$oid;
        $oid = $connection;
        $conn = __elephc_pg_link(null, __FUNCTION__);
    }
    $value = __elephc_pg_oid($oid, false);
    if ($mode === "r") { $bits = 1; }
    elseif ($mode === "w") { $bits = 2; }
    elseif ($mode === "r+" || $mode === "w+") { $bits = 3; }
    else { throw new ValueError("Mode must be one of 'r', 'r+', 'w', or 'w+'"); }
    $id = elephc_pg_lob_open($conn->__elephc_handle(), $value, $bits, (int)($mode[0] === "w"));
    if ($id === 0) { return false; }
    return PgSql\Lob::__elephc_from_handle($id);
}

function pg_lo_close(PgSql\Lob $lob): bool {
    $closed = elephc_pg_lob_position($lob->__elephc_handle(), 0, 0, 0) === 0;
    $lob->__elephc_release();
    return $closed;
}

function pg_lo_read(PgSql\Lob $lob, int $length = 8192): string|false {
    if ($length < 0) { throw new ValueError("pg_lo_read(): Argument #2 (\$length) must be greater or equal than 0"); }
    $hex = elephc_pg_lob_read($lob->__elephc_handle(), $length);
    if ($hex === null) { return false; }
    return hex2bin($hex);
}

function pg_lo_write(PgSql\Lob $lob, string $data, ?int $length = null): int|false {
    if (PHP_VERSION_ID >= 80500 && strpos($data, "\0") !== false) { throw new ValueError("pg_lo_write(): Argument #2 (\$data) must not contain any null bytes"); }
    if ($length !== null) {
        if ($length < 0) { throw new ValueError("pg_lo_write(): Argument #3 (\$length) must be greater than or equal to 0"); }
        if ($length > strlen($data)) { throw new ValueError("pg_lo_write(): Argument #3 (\$length) must be less than or equal to the length of argument #2 (\$buf)"); }
        $data = substr($data, 0, $length);
    }
    $written = elephc_pg_lob_write($lob->__elephc_handle(), bin2hex($data));
    if ($written < 0) { return false; }
    return $written;
}

function pg_lo_read_all(PgSql\Lob $lob): int {
    $total = 0;
    while (true) {
        $chunk = pg_lo_read($lob);
        if ($chunk === false || $chunk === "") { return $total; }
        echo $chunk;
        $total += strlen($chunk);
    }
}

function pg_lo_seek(PgSql\Lob $lob, int $offset, int $whence = SEEK_CUR): bool {
    if ($whence < 0 || $whence > 2) {
        throw new ValueError("pg_lo_seek(): Argument #3 (\$whence) must be one of PGSQL_SEEK_SET, PGSQL_SEEK_CUR, or PGSQL_SEEK_END");
    }
    return elephc_pg_lob_position($lob->__elephc_handle(), 1, $offset, $whence) >= 0;
}

function pg_lo_tell(PgSql\Lob $lob): int {
    return elephc_pg_lob_position($lob->__elephc_handle(), 2, 0, 0);
}

function pg_lo_truncate(PgSql\Lob $lob, int $size): bool {
    return elephc_pg_lob_position($lob->__elephc_handle(), 3, $size, 0) === 0;
}

function pg_lo_import(mixed $connection, mixed $filename = null, mixed $oid = null): int|string|false {
    if ($connection instanceof PgSql\Connection) {
        $conn = __elephc_pg_link($connection, __FUNCTION__);
    } else {
        $oid = $filename;
        $filename = $connection;
        $conn = __elephc_pg_link(null, __FUNCTION__);
    }
    $value = $oid === null ? 0 : __elephc_pg_oid($oid, true);
    $file = fopen((string)$filename, "rb");
    if ($file === false) { return false; }
    try {
        $created = elephc_pg_lob_oid($conn->__elephc_handle(), $value, 0);
        if ($created === 0) { return false; }
        $lob = pg_lo_open($conn, $created, "w");
        if ($lob === false) { pg_lo_unlink($conn, $created); return false; }
        $done = false;
        try {
            while (!feof($file)) {
                $chunk = fread($file, 8192);
                if ($chunk === false || elephc_pg_lob_write($lob->__elephc_handle(), bin2hex($chunk)) !== strlen($chunk)) { return false; }
            }
            $done = true;
        } finally {
            pg_lo_close($lob);
            if (!$done) { pg_lo_unlink($conn, $created); }
        }
        return $created;
    } finally {
        fclose($file);
    }
}

function pg_lo_export(mixed $connection, mixed $oid = null, mixed $filename = null): bool {
    if ($connection instanceof PgSql\Connection) {
        $conn = __elephc_pg_link($connection, __FUNCTION__);
    } else {
        $filename = $oid;
        $oid = $connection;
        $conn = __elephc_pg_link(null, __FUNCTION__);
    }
    $lob = pg_lo_open($conn, $oid, "r");
    if ($lob === false) { return false; }
    try {
        $file = fopen((string)$filename, "wb");
        if ($file === false) { return false; }
        try {
            while (true) {
                $chunk = pg_lo_read($lob);
                if ($chunk === false) { return false; }
                if ($chunk === "") { return true; }
                if (fwrite($file, $chunk) !== strlen($chunk)) { return false; }
            }
        } finally { fclose($file); }
    } finally { pg_lo_close($lob); }
}
