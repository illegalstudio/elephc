<?php
function pgsql_client_probe(): int {
    $bytes = pg_unescape_bytea('\\x4142');
    return $bytes === 'AB' ? 1 : 0;
}
echo PGSQL_LIBPQ_VERSION, ' ', pgsql_client_probe(), "\n";
