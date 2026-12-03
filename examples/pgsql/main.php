<?php
// List the columns of a PostgreSQL catalog table in declaration order.
$conninfo = getenv('ELEPHC_PGSQL_CONNINFO');
$db = pg_connect($conninfo === false ? '' : $conninfo);
if ($db === false) {
    exit(1);
}

$result = pg_query_params(
    $db,
    'SELECT column_name, data_type FROM information_schema.columns
     WHERE table_schema = $1 AND table_name = $2 ORDER BY ordinal_position',
    ['pg_catalog', 'pg_database']
);
if ($result === false) {
    exit(1);
}

while (($row = pg_fetch_assoc($result)) !== false) {
    echo $row['column_name'], ' (', $row['data_type'], ")\n";
}
pg_free_result($result);
pg_close($db);
