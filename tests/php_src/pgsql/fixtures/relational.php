<?php
$db = pg_connect((string) getenv('ELEPHC_PGSQL_CONNINFO'));
if ($db === false) {
    exit(1);
}
pg_query($db, 'BEGIN');
pg_query($db, 'CREATE SCHEMA elephc_relational');
$table = 'elephc_relational.items';
pg_query($db, 'CREATE TABLE elephc_relational.items (id integer NOT NULL, label text, enabled boolean DEFAULT true, payload bytea)');
pg_query($db, "COMMENT ON COLUMN elephc_relational.items.label IS 'Display label'");
$meta = pg_meta_data($db, $table, true);
echo $meta['id']['type'], ' ', $meta['id']['num'], ' ', $meta['label']['description'], "\n";
var_dump($meta['id']['not null'], $meta['enabled']['has default']);
echo pg_escape_identifier($db, 'item"code'), ' ', pg_escape_literal($db, "O'Brien"), "\n";
echo pg_escape_string($db, "O'Brien"), "\n";
$bytes = hex2bin('4100ff42');
echo bin2hex(pg_unescape_bytea(pg_escape_bytea($db, $bytes))), "\n";
$converted = pg_convert($db, $table, ['id' => 7, 'enabled' => null, 'label' => "O'Brien"]);
if (!is_array($converted)) {
    exit(2);
}
echo implode(',', array_keys($converted)), "\n";
var_dump($converted['"id"'], $converted['"label"']);
echo pg_insert($db, $table, ['id' => 7, 'label' => 'apple'], PGSQL_DML_STRING), "\n";
echo pg_insert($db, $table, [], PGSQL_DML_STRING), "\n";
echo pg_insert($db, $table, ['id' => '3+4'], PGSQL_DML_NO_CONV | PGSQL_DML_STRING), "\n";
try {
    pg_convert($db, $table, ['apple']);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
$inserted = pg_insert($db, $table, ['id' => 7, 'label' => 'apple', 'payload' => $bytes]);
var_dump($inserted instanceof PgSql\Result);
echo pg_update($db, $table, ['label' => 'pear'], ['id' => 7], PGSQL_DML_STRING), "\n";
var_dump(pg_update($db, $table, ['label' => 'pear'], ['id' => 7]));
$rows = pg_select($db, $table, ['id' => 7]);
echo $rows[0]['label'], ' ', $rows[0]['enabled'], ' ', bin2hex(pg_unescape_bytea($rows[0]['payload'])), "\n";
$both = pg_select($db, $table, ['id' => 7], PGSQL_DML_EXEC, PGSQL_BOTH);
echo implode(',', array_keys($both[0])), "\n";
echo pg_delete($db, $table, ['label' => 'pear'], PGSQL_DML_ESCAPE | PGSQL_DML_STRING), "\n";
var_dump(pg_delete($db, $table, ['id' => 7]));
var_dump(pg_select($db, $table));
pg_insert($db, $table, ['id' => 9], PGSQL_DML_EXEC | PGSQL_DML_ASYNC | PGSQL_DML_ESCAPE);
echo pg_fetch_result(pg_query($db, 'SELECT count(*) FROM elephc_relational.items'), 0, 0), "\n";
pg_query($db, 'ROLLBACK');
pg_close($db);
try {
    pg_num_rows(false);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
try {
    pg_query(false, 'SELECT 42');
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
