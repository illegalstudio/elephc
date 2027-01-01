<?php

function __elephc_pg_ini_index(string $option): int {
    switch ($option) {
        case "pgsql.allow_persistent": return 0;
        case "pgsql.max_links": return 1;
        case "pgsql.max_persistent": return 2;
        case "pgsql.auto_reset_persistent": return 3;
        case "pgsql.ignore_notice": return 4;
        case "pgsql.log_notice": return 5;
    }
    return -1;
}

function __elephc_pg_ini_set(int $index, mixed $value): string|false {
    if ($index < 4) { return false; }
    $old = elephc_pg_ini_value($index, 0);
    elephc_pg_ini_change($index, (string)$value);
    return $old;
}

function __elephc_pg_ini_all(bool $details): array {
    $out = [];
    foreach (["pgsql.allow_persistent", "pgsql.auto_reset_persistent", "pgsql.ignore_notice", "pgsql.log_notice", "pgsql.max_links", "pgsql.max_persistent"] as $name) {
        $index = __elephc_pg_ini_index($name);
        $value = elephc_pg_ini_value($index, 0);
        if ($details) {
            $out[$name] = ["global_value" => elephc_pg_ini_value($index, 1), "local_value" => $value, "access" => $index < 4 ? 4 : 7];
        } else {
            $out[$name] = $value;
        }
    }
    return $out;
}

// Deliver notices after native operations release their handle registry borrow.
// A PHP error handler may itself call pg_query or throw.
function __elephc_pg_emit_notices(string $function): void {
    while (true) {
        $notice = elephc_pg_log_next();
        if ($notice === null) { return; }
        __elephc_builtin_notice($function . "(): " . $notice);
    }
}
