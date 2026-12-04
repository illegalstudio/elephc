<?php
readonly class PgReadOnly {}
$db = pg_connect(getenv("ELEPHC_PGSQL_CONNINFO"));
$r = pg_query($db, "SELECT 'v' AS label, NULL::text AS empty");
$o = pg_fetch_object($r, 0, PgReadOnly::class);
var_dump($o->label);
$o->label = 'literal';
foreach (['label','empty','absent'] as $key) {
    try {
        $o->{$key} = 'updated-' . $key;
        var_dump($o->{$key});
    } catch(Throwable $e) {
        echo $e->getMessage(), "\n";
    }
}
try { $o->absent = 1; } catch (Throwable $e) { echo $e->getMessage(), "\n"; }
$fresh = new PgReadOnly();
try { $fresh->label = 1; } catch (Throwable $e) { echo $e->getMessage(), "\n"; }
