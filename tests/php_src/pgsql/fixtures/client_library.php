<?php
#[Export]
function pgsql_client_probe(): int {
    return PGSQL_LIBPQ_VERSION === '18.7' ? 1 : 0;
}
