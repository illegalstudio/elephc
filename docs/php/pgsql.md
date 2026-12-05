---
title: "PostgreSQL"
description: "The procedural PostgreSQL extension, including libpq connections, parameter binding, results, COPY, and large objects."
sidebar:
  order: 31
---

The procedural PostgreSQL extension uses libpq. A connection takes a libpq connection string or URI. Standard libpq environment variables, including `PGHOST`, `PGPORT`, `PGDATABASE`, `PGUSER` and `PGSSLMODE`, supply defaults. Use an empty connection string to connect using those defaults.

## Build and run

Building the managed libpq package requires a C toolchain, GNU Make, Perl, Bison and Flex. Add the package to the project that owns the PHP source.

```sh
elephc native add libpq
elephc build main.php
```

The packaged example includes a lock for libpq 18.7 and OpenSSL 3.5.8. It prints the column names and SQL types of the PostgreSQL system catalog table `pg_catalog.pg_database`. It needs only read access.

```sh
cd examples/pgsql
elephc native install --locked
elephc build main.php
ELEPHC_PGSQL_CONNINFO='dbname=app host=localhost' ./main
```

Direct calls such as `pg_connect()` select the extension automatically. Use `elephc build --with-pgsql main.php` when the calls occur only in source passed to `eval()` at runtime. PDO applications use their own driver configuration and `pgsql:` DSNs.

## Query parameters and results

Pass placeholders and parameter values separately. PostgreSQL text-format results return strings for non-null columns and PHP `null` for SQL `NULL`. A fetch returns `false` when no rows remain.

```php
<?php
$db = pg_connect('dbname=app');
if ($db === false) {
    exit(1);
}
$result = pg_query_params($db, 'SELECT $1::text AS customer', ["O'Brien"]);
if ($result === false) {
    exit(1);
}
$row = pg_fetch_assoc($result);
echo $row['customer'], "\n";
pg_free_result($result);
pg_close($db);
```

A synchronous query produces a buffered `PgSql\Result`. The caller can read it after closing the connection. With asynchronous queries, consume each result with `pg_get_result()` until it returns `false` before issuing another command on the same connection. Work on a PostgreSQL large object within a transaction, close the handle and commit or roll back the transaction.

The example and executable compatibility suite cover parameter binding, results, asynchronous errors, COPY and large objects. The suite records individual PHPT outcomes and skip reasons. [Example](../../examples/pgsql/main.php) · [Compatibility fixtures](../../tests/php_src/pgsql/README.md)

## Operations on unfinished transfers and closed handles

Finish a COPY transfer before sending another synchronous query on that connection. Elephc returns `false` from the new query and leaves the original transfer open. The caller can continue writing rows, call `pg_put_copy_end()` and collect the final result. PHP 8.5.10 can block on the new query in this situation.

After `pg_lo_close()`, Elephc invalidates the `PgSql\Lob` object. Access through that object raises an `Error`, even if PostgreSQL has since reused its descriptor for another open large object. PHP 8.5.10 retains the descriptor number in the closed wrapper.

## PHP profiles

The selected PHP version controls function availability, signatures and handle types. The PHP 8.0 profile uses connection, result and large-object resources. From PHP 8.1 these handles are instances of `PgSql\Connection`, `PgSql\Result` and `PgSql\Lob`. The PHP 8.5 profile exposes 123 functions and 76 constants with the locked libpq client. PHP 8.6 adds the constant `PGSQL_CONNECTION_SSL_STARTUP`, bringing its total to 77. Compile with `--php-version 8.0` when maintaining code that checks these handles with `is_resource()`.

Use `get_extension_funcs('pgsql')` to enumerate functions and `get_defined_constants(true)['pgsql']` to enumerate constants for a PHP profile. Elephc does not implement PHP's general `ReflectionExtension` class.

<!-- elephc:generated:symbols:begin -->

## Functions {#functions}

Generated from the shared symbol catalog by `scripts/docs/gen_module_sections.py`; do not edit this section by hand. Each function links to its reference page.

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`pg_affected_rows()`](./builtins/database/pg_affected_rows.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_cancel_query()`](./builtins/database/pg_cancel_query.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_change_password()`](./builtins/database/pg_change_password.md) | `(PgSql\Connection $connection, string $user, string $password): bool` | `bool` | ✓ | ✓ |
| [`pg_client_encoding()`](./builtins/database/pg_client_encoding.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_clientencoding()`](./builtins/database/pg_clientencoding.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_close()`](./builtins/database/pg_close.md) | `(?PgSql\Connection $connection = null): true` | `true` | ✓ | ✓ |
| [`pg_close_stmt()`](./builtins/database/pg_close_stmt.md) | `(Pgsql\Connection $connection, string $statement_name): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_cmdtuples()`](./builtins/database/pg_cmdtuples.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_connect()`](./builtins/database/pg_connect.md) | `(string $connection_string, int $flags = 0): PgSql\Connection|false` | `PgSql\Connection|false` | ✓ | ✓ |
| [`pg_connect_poll()`](./builtins/database/pg_connect_poll.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_connection_busy()`](./builtins/database/pg_connection_busy.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_connection_reset()`](./builtins/database/pg_connection_reset.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_connection_status()`](./builtins/database/pg_connection_status.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_consume_input()`](./builtins/database/pg_consume_input.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_convert()`](./builtins/database/pg_convert.md) | `(PgSql\Connection $connection, string $table_name, array $values, int $flags = 0): array|false` | `array|false` | ✓ | ✓ |
| [`pg_copy_from()`](./builtins/database/pg_copy_from.md) | `(PgSql\Connection $connection, string $table_name, Traversable|array $rows, string $separator = "\t", string $null_as = '\\\\N'): bool` | `bool` | ✓ | ✓ |
| [`pg_copy_to()`](./builtins/database/pg_copy_to.md) | `(PgSql\Connection $connection, string $table_name, string $separator = "\t", string $null_as = '\\\\N'): array|false` | `array|false` | ✓ | ✓ |
| [`pg_dbname()`](./builtins/database/pg_dbname.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_delete()`](./builtins/database/pg_delete.md) | `(PgSql\Connection $connection, string $table_name, array $conditions, int $flags = PGSQL_DML_EXEC): string|bool` | `string|bool` | ✓ | ✓ |
| [`pg_end_copy()`](./builtins/database/pg_end_copy.md) | `(?PgSql\Connection $connection = null): bool` | `bool` | ✓ | ✓ |
| [`pg_errormessage()`](./builtins/database/pg_errormessage.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_escape_bytea()`](./builtins/database/pg_escape_bytea.md) | `($connection, string $string = UNKNOWN): string` | `string` | ✓ | ✓ |
| [`pg_escape_identifier()`](./builtins/database/pg_escape_identifier.md) | `($connection, string $string = UNKNOWN): string|false` | `string|false` | ✓ | ✓ |
| [`pg_escape_literal()`](./builtins/database/pg_escape_literal.md) | `($connection, string $string = UNKNOWN): string|false` | `string|false` | ✓ | ✓ |
| [`pg_escape_string()`](./builtins/database/pg_escape_string.md) | `($connection, string $string = UNKNOWN): string` | `string` | ✓ | ✓ |
| [`pg_exec()`](./builtins/database/pg_exec.md) | `($connection, string $query = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_execute()`](./builtins/database/pg_execute.md) | `($connection, $statement_name, array $params = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_fetch_all()`](./builtins/database/pg_fetch_all.md) | `(PgSql\Result $result, int $mode = PGSQL_ASSOC): array` | `array` | ✓ | ✓ |
| [`pg_fetch_all_columns()`](./builtins/database/pg_fetch_all_columns.md) | `(PgSql\Result $result, int $field = 0): array` | `array` | ✓ | ✓ |
| [`pg_fetch_array()`](./builtins/database/pg_fetch_array.md) | `(PgSql\Result $result, ?int $row = null, int $mode = PGSQL_BOTH): array|false` | `array|false` | ✓ | ✓ |
| [`pg_fetch_assoc()`](./builtins/database/pg_fetch_assoc.md) | `(PgSql\Result $result, ?int $row = null): array|false` | `array|false` | ✓ | ✓ |
| [`pg_fetch_object()`](./builtins/database/pg_fetch_object.md) | `(PgSql\Result $result, ?int $row = null, string $class = 'stdClass', array $constructor_args = []): object|false` | `object|false` | ✓ | ✓ |
| [`pg_fetch_result()`](./builtins/database/pg_fetch_result.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`pg_fetch_row()`](./builtins/database/pg_fetch_row.md) | `(PgSql\Result $result, ?int $row = null, int $mode = PGSQL_NUM): array|false` | `array|false` | ✓ | ✓ |
| [`pg_field_is_null()`](./builtins/database/pg_field_is_null.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_field_name()`](./builtins/database/pg_field_name.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_field_num()`](./builtins/database/pg_field_num.md) | `(PgSql\Result $result, string $field): int` | `int` | ✓ | ✓ |
| [`pg_field_prtlen()`](./builtins/database/pg_field_prtlen.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_field_size()`](./builtins/database/pg_field_size.md) | `(PgSql\Result $result, int $field): int` | `int` | ✓ | ✓ |
| [`pg_field_table()`](./builtins/database/pg_field_table.md) | `(PgSql\Result $result, int $field, bool $oid_only = false): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_field_type()`](./builtins/database/pg_field_type.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_field_type_oid()`](./builtins/database/pg_field_type_oid.md) | `(PgSql\Result $result, int $field): string|int` | `string|int` | ✓ | ✓ |
| [`pg_fieldisnull()`](./builtins/database/pg_fieldisnull.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_fieldname()`](./builtins/database/pg_fieldname.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_fieldnum()`](./builtins/database/pg_fieldnum.md) | `(PgSql\Result $result, string $field): int` | `int` | ✓ | ✓ |
| [`pg_fieldprtlen()`](./builtins/database/pg_fieldprtlen.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_fieldsize()`](./builtins/database/pg_fieldsize.md) | `(PgSql\Result $result, int $field): int` | `int` | ✓ | ✓ |
| [`pg_fieldtype()`](./builtins/database/pg_fieldtype.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_flush()`](./builtins/database/pg_flush.md) | `(PgSql\Connection $connection): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_free_result()`](./builtins/database/pg_free_result.md) | `(PgSql\Result $result): bool` | `bool` | ✓ | ✓ |
| [`pg_freeresult()`](./builtins/database/pg_freeresult.md) | `(PgSql\Result $result): bool` | `bool` | ✓ | ✓ |
| [`pg_get_notify()`](./builtins/database/pg_get_notify.md) | `(PgSql\Connection $connection, int $mode = PGSQL_ASSOC): array|false` | `array|false` | ✓ | ✓ |
| [`pg_get_pid()`](./builtins/database/pg_get_pid.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_get_result()`](./builtins/database/pg_get_result.md) | `(PgSql\Connection $connection): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_getlastoid()`](./builtins/database/pg_getlastoid.md) | `(PgSql\Result $result): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_host()`](./builtins/database/pg_host.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_insert()`](./builtins/database/pg_insert.md) | `(PgSql\Connection $connection, string $table_name, array $values, int $flags = PGSQL_DML_EXEC): PgSql\Result|string|bool` | `PgSql\Result|string|bool` | ✓ | ✓ |
| [`pg_jit()`](./builtins/database/pg_jit.md) | `(?PgSql\Connection $connection = null): array` | `array` | ✓ | ✓ |
| [`pg_last_error()`](./builtins/database/pg_last_error.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_last_notice()`](./builtins/database/pg_last_notice.md) | `(PgSql\Connection $connection, int $mode = PGSQL_NOTICE_LAST): array|string|bool` | `array|string|bool` | ✓ | ✓ |
| [`pg_last_oid()`](./builtins/database/pg_last_oid.md) | `(PgSql\Result $result): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_lo_close()`](./builtins/database/pg_lo_close.md) | `(PgSql\Lob $lob): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_create()`](./builtins/database/pg_lo_create.md) | `($connection = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_lo_export()`](./builtins/database/pg_lo_export.md) | `($connection, $oid = UNKNOWN, $filename = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_import()`](./builtins/database/pg_lo_import.md) | `($connection, $filename = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_lo_open()`](./builtins/database/pg_lo_open.md) | `($connection, $oid = UNKNOWN, string $mode = UNKNOWN): PgSql\Lob|false` | `PgSql\Lob|false` | ✓ | ✓ |
| [`pg_lo_read()`](./builtins/database/pg_lo_read.md) | `(PgSql\Lob $lob, int $length = 8192): string|false` | `string|false` | ✓ | ✓ |
| [`pg_lo_read_all()`](./builtins/database/pg_lo_read_all.md) | `(PgSql\Lob $lob): int` | `int` | ✓ | ✓ |
| [`pg_lo_seek()`](./builtins/database/pg_lo_seek.md) | `(PgSql\Lob $lob, int $offset, int $whence = SEEK_CUR): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_tell()`](./builtins/database/pg_lo_tell.md) | `(PgSql\Lob $lob): int` | `int` | ✓ | ✓ |
| [`pg_lo_truncate()`](./builtins/database/pg_lo_truncate.md) | `(PgSql\Lob $lob, int $size): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_unlink()`](./builtins/database/pg_lo_unlink.md) | `($connection, $oid = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_write()`](./builtins/database/pg_lo_write.md) | `(PgSql\Lob $lob, string $data, ?int $length = null): int|false` | `int|false` | ✓ | ✓ |
| [`pg_loclose()`](./builtins/database/pg_loclose.md) | `(PgSql\Lob $lob): bool` | `bool` | ✓ | ✓ |
| [`pg_locreate()`](./builtins/database/pg_locreate.md) | `($connection = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_loexport()`](./builtins/database/pg_loexport.md) | `($connection, $oid = UNKNOWN, $filename = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_loimport()`](./builtins/database/pg_loimport.md) | `($connection, $filename = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_loopen()`](./builtins/database/pg_loopen.md) | `($connection, $oid = UNKNOWN, string $mode = UNKNOWN): PgSql\Lob|false` | `PgSql\Lob|false` | ✓ | ✓ |
| [`pg_loread()`](./builtins/database/pg_loread.md) | `(PgSql\Lob $lob, int $length = 8192): string|false` | `string|false` | ✓ | ✓ |
| [`pg_loreadall()`](./builtins/database/pg_loreadall.md) | `(PgSql\Lob $lob): int` | `int` | ✓ | ✓ |
| [`pg_lounlink()`](./builtins/database/pg_lounlink.md) | `($connection, $oid = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_lowrite()`](./builtins/database/pg_lowrite.md) | `(PgSql\Lob $lob, string $data, ?int $length = null): int|false` | `int|false` | ✓ | ✓ |
| [`pg_meta_data()`](./builtins/database/pg_meta_data.md) | `(PgSql\Connection $connection, string $table_name, bool $extended = false): array|false` | `array|false` | ✓ | ✓ |
| [`pg_num_fields()`](./builtins/database/pg_num_fields.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_num_rows()`](./builtins/database/pg_num_rows.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_numfields()`](./builtins/database/pg_numfields.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_numrows()`](./builtins/database/pg_numrows.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_options()`](./builtins/database/pg_options.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_parameter_status()`](./builtins/database/pg_parameter_status.md) | `($connection, string $name = UNKNOWN): string|false` | `string|false` | ✓ | ✓ |
| [`pg_pconnect()`](./builtins/database/pg_pconnect.md) | `(string $connection_string, int $flags = 0): PgSql\Connection|false` | `PgSql\Connection|false` | ✓ | ✓ |
| [`pg_ping()`](./builtins/database/pg_ping.md) | `(?PgSql\Connection $connection = null): bool` | `bool` | ✓ | ✓ |
| [`pg_port()`](./builtins/database/pg_port.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_prepare()`](./builtins/database/pg_prepare.md) | `($connection, string $statement_name, string $query = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_put_copy_data()`](./builtins/database/pg_put_copy_data.md) | `(PgSql\Connection $connection, string $cmd): int` | `int` | ✓ | ✓ |
| [`pg_put_copy_end()`](./builtins/database/pg_put_copy_end.md) | `(PgSql\Connection $connection, ?string $error = null): int` | `int` | ✓ | ✓ |
| [`pg_put_line()`](./builtins/database/pg_put_line.md) | `($connection, string $query = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_query()`](./builtins/database/pg_query.md) | `($connection, string $query = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_query_params()`](./builtins/database/pg_query_params.md) | `($connection, $query, array $params = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_result()`](./builtins/database/pg_result.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`pg_result_error()`](./builtins/database/pg_result_error.md) | `(PgSql\Result $result): string|false` | `string|false` | ✓ | ✓ |
| [`pg_result_error_field()`](./builtins/database/pg_result_error_field.md) | `(PgSql\Result $result, int $field_code): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`pg_result_memory_size()`](./builtins/database/pg_result_memory_size.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_result_seek()`](./builtins/database/pg_result_seek.md) | `(PgSql\Result $result, int $row): bool` | `bool` | ✓ | ✓ |
| [`pg_result_status()`](./builtins/database/pg_result_status.md) | `(PgSql\Result $result, int $mode = PGSQL_STATUS_LONG): string|int` | `string|int` | ✓ | ✓ |
| [`pg_select()`](./builtins/database/pg_select.md) | `(PgSql\Connection $connection, string $table_name, array $conditions = [], int $flags = PGSQL_DML_EXEC, int $mode = PGSQL_ASSOC): array|string|false` | `array|string|false` | ✓ | ✓ |
| [`pg_send_execute()`](./builtins/database/pg_send_execute.md) | `(PgSql\Connection $connection, string $statement_name, array $params): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_send_prepare()`](./builtins/database/pg_send_prepare.md) | `(PgSql\Connection $connection, string $statement_name, string $query): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_send_query()`](./builtins/database/pg_send_query.md) | `(PgSql\Connection $connection, string $query): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_send_query_params()`](./builtins/database/pg_send_query_params.md) | `(PgSql\Connection $connection, string $query, array $params): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_set_chunked_rows_size()`](./builtins/database/pg_set_chunked_rows_size.md) | `(PgSql\Connection $connection, int $size): bool` | `bool` | ✓ | ✓ |
| [`pg_set_client_encoding()`](./builtins/database/pg_set_client_encoding.md) | `($connection, string $encoding = UNKNOWN): int` | `int` | ✓ | ✓ |
| [`pg_set_error_context_visibility()`](./builtins/database/pg_set_error_context_visibility.md) | `(PgSql\Connection $connection, int $visibility): int` | `int` | ✓ | ✓ |
| [`pg_set_error_verbosity()`](./builtins/database/pg_set_error_verbosity.md) | `($connection, int $verbosity = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_setclientencoding()`](./builtins/database/pg_setclientencoding.md) | `($connection, string $encoding = UNKNOWN): int` | `int` | ✓ | ✓ |
| [`pg_socket()`](./builtins/database/pg_socket.md) | `(PgSql\Connection $connection)` | undeclared | ✓ | ✓ |
| [`pg_socket_poll()`](./builtins/database/pg_socket_poll.md) | `($socket, int $read, int $write, int $timeout = -1): int` | `int` | ✓ | ✓ |
| [`pg_trace()`](./builtins/database/pg_trace.md) | `(string $filename, string $mode = 'w', ?PgSql\Connection $connection = null, int $trace_mode = 0): bool` | `bool` | ✓ | ✓ |
| [`pg_transaction_status()`](./builtins/database/pg_transaction_status.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_tty()`](./builtins/database/pg_tty.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_unescape_bytea()`](./builtins/database/pg_unescape_bytea.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`pg_untrace()`](./builtins/database/pg_untrace.md) | `(?PgSql\Connection $connection = null): true` | `true` | ✓ | ✓ |
| [`pg_update()`](./builtins/database/pg_update.md) | `(PgSql\Connection $connection, string $table_name, array $values, array $conditions, int $flags = PGSQL_DML_EXEC): string|bool` | `string|bool` | ✓ | ✓ |
| [`pg_version()`](./builtins/database/pg_version.md) | `(?PgSql\Connection $connection = null): array` | `array` | ✓ | ✓ |

Classes: `PgSql\Connection`, `PgSql\Lob`, `PgSql\Result`.

Constants: 77 constants: `PGSQL_*` (77).

<!-- elephc:generated:symbols:end -->
