<?php
$db = pg_connect((string) getenv('ELEPHC_PGSQL_CONNINFO'));
$result = pg_query_params($db, 'SELECT $1::text AS monitored_value', ['hello']);
echo pg_fetch_result($result, 0, 0), "\n";
