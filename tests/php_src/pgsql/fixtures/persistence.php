<?php

$dsn = (string)getenv('ELEPHC_PGSQL_CONNINFO');
$settings = ini_get_all('pgsql');
foreach (['allow_persistent', 'max_links', 'max_persistent', 'auto_reset_persistent', 'ignore_notice', 'log_notice'] as $name) {
    $key = 'pgsql.' . $name;
    echo $name, ' ', $settings[$key]['access'], ' ', $settings[$key]['local_value'], "\n";
}
var_dump(ini_set('pgsql.allow_persistent', '0'));

$first = pg_pconnect($dsn);
$second = pg_pconnect($dsn);
if ($first === false || $second === false) { exit(1); }
var_dump($first !== $second, pg_get_pid($first) === pg_get_pid($second));
$messages = [];
set_error_handler(function (int $level, string $message) use (&$messages): bool {
    if ($level === E_NOTICE && str_contains($message, 'test notice')) {
        $messages[] = $message;
    }
    return true;
});
ini_set('pgsql.log_notice', '1');
pg_query($second, "DO $$ BEGIN RAISE NOTICE 'test notice'; END $$");
var_dump(count($messages), count(pg_last_notice($first, PGSQL_NOTICE_ALL)), count(pg_last_notice($second, PGSQL_NOTICE_ALL)));
ini_set('pgsql.ignore_notice', '1');
pg_query($second, "DO $$ BEGIN RAISE NOTICE 'test notice'; END $$");
var_dump(count($messages), count(pg_last_notice($second, PGSQL_NOTICE_ALL)));
ini_restore('pgsql.ignore_notice');
ini_restore('pgsql.log_notice');
restore_error_handler();
var_dump(ini_get('pgsql.ignore_notice'), ini_get('pgsql.log_notice'));

$pid = pg_get_pid($second);
pg_close($first);
pg_close($second);
$again = pg_pconnect($dsn);
if ($again === false) { exit(1); }
var_dump(pg_get_pid($again) === $pid);
pg_close($again);
