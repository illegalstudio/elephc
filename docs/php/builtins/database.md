---
title: "Database builtins"
description: "Builtins in the Database category."
sidebar:
  order: 119
---

## Database builtins

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`mysqli_affected_rows()`](./database/mysqli_affected_rows.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_autocommit()`](./database/mysqli_autocommit.md) | `(mixed $mysql, bool $enable): bool` | `bool` | ✓ | - |
| [`mysqli_begin_transaction()`](./database/mysqli_begin_transaction.md) | `(mixed $mysql, int $flags = 0, ?string $name = null): bool` | `bool` | ✓ | - |
| [`mysqli_change_user()`](./database/mysqli_change_user.md) | `(mixed $mysql, string $username, string $password, ?string $database): bool` | `bool` | ✓ | - |
| [`mysqli_character_set_name()`](./database/mysqli_character_set_name.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_close()`](./database/mysqli_close.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_commit()`](./database/mysqli_commit.md) | `(mixed $mysql, int $flags = 0, ?string $name = null): bool` | `bool` | ✓ | - |
| [`mysqli_connect()`](./database/mysqli_connect.md) | `(?string $hostname = null, ?string $username = null, ?string $password = null, ?string $database = null, ?int $port = null, ?string $socket = null): mixed` | `mixed` | ✓ | - |
| [`mysqli_connect_errno()`](./database/mysqli_connect_errno.md) | `(): int` | `int` | ✓ | - |
| [`mysqli_connect_error()`](./database/mysqli_connect_error.md) | `(): ?string` | `?string` | ✓ | - |
| [`mysqli_data_seek()`](./database/mysqli_data_seek.md) | `(mixed $result, int $offset): bool` | `bool` | ✓ | - |
| [`mysqli_debug()`](./database/mysqli_debug.md) | `(string $options): bool` | `bool` | ✓ | - |
| [`mysqli_dump_debug_info()`](./database/mysqli_dump_debug_info.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_errno()`](./database/mysqli_errno.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_error()`](./database/mysqli_error.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_error_list()`](./database/mysqli_error_list.md) | `(mixed $mysql): array` | `array` | ✓ | - |
| [`mysqli_escape_string()`](./database/mysqli_escape_string.md) | `(mixed $mysql, string $string): string` | `string` | ✓ | - |
| [`mysqli_execute()`](./database/mysqli_execute.md) | `(mixed $statement, ?array $params = null): bool` | `bool` | ✓ | - |
| [`mysqli_execute_query()`](./database/mysqli_execute_query.md) | `(mixed $mysql, string $query, ?array $params = null): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_all()`](./database/mysqli_fetch_all.md) | `(mixed $result, int $mode = 2): array` | `array` | ✓ | - |
| [`mysqli_fetch_array()`](./database/mysqli_fetch_array.md) | `(mixed $result, int $mode = 3): ?array` | `?array` | ✓ | - |
| [`mysqli_fetch_assoc()`](./database/mysqli_fetch_assoc.md) | `(mixed $result): ?array` | `?array` | ✓ | - |
| [`mysqli_fetch_column()`](./database/mysqli_fetch_column.md) | `(mixed $result, int $column = 0): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_field()`](./database/mysqli_fetch_field.md) | `(mixed $result): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_field_direct()`](./database/mysqli_fetch_field_direct.md) | `(mixed $result, int $index): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_fields()`](./database/mysqli_fetch_fields.md) | `(mixed $result): array` | `array` | ✓ | - |
| [`mysqli_fetch_lengths()`](./database/mysqli_fetch_lengths.md) | `(mixed $result): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_object()`](./database/mysqli_fetch_object.md) | `(mixed $result, string $class = 'stdClass', array $constructor_args = []): mixed` | `mixed` | ✓ | - |
| [`mysqli_fetch_row()`](./database/mysqli_fetch_row.md) | `(mixed $result): ?array` | `?array` | ✓ | - |
| [`mysqli_field_count()`](./database/mysqli_field_count.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_field_seek()`](./database/mysqli_field_seek.md) | `(mixed $result, int $index): bool` | `bool` | ✓ | - |
| [`mysqli_field_tell()`](./database/mysqli_field_tell.md) | `(mixed $result): int` | `int` | ✓ | - |
| [`mysqli_free_result()`](./database/mysqli_free_result.md) | `(mixed $result): void` | `void` | ✓ | - |
| [`mysqli_get_charset()`](./database/mysqli_get_charset.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_get_client_info()`](./database/mysqli_get_client_info.md) | `(mixed $mysql = null): string` | `string` | ✓ | - |
| [`mysqli_get_client_stats()`](./database/mysqli_get_client_stats.md) | `(): array` | `array` | ✓ | - |
| [`mysqli_get_client_version()`](./database/mysqli_get_client_version.md) | `(): int` | `int` | ✓ | - |
| [`mysqli_get_connection_stats()`](./database/mysqli_get_connection_stats.md) | `(mixed $mysql): array` | `array` | ✓ | - |
| [`mysqli_get_host_info()`](./database/mysqli_get_host_info.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_get_links_stats()`](./database/mysqli_get_links_stats.md) | `(): array` | `array` | ✓ | - |
| [`mysqli_get_proto_info()`](./database/mysqli_get_proto_info.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_get_server_info()`](./database/mysqli_get_server_info.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_get_server_version()`](./database/mysqli_get_server_version.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_get_warnings()`](./database/mysqli_get_warnings.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_info()`](./database/mysqli_info.md) | `(mixed $mysql): ?string` | `?string` | ✓ | - |
| [`mysqli_init()`](./database/mysqli_init.md) | `(): mixed` | `mixed` | ✓ | - |
| [`mysqli_insert_id()`](./database/mysqli_insert_id.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_kill()`](./database/mysqli_kill.md) | `(mixed $mysql, int $process_id): bool` | `bool` | ✓ | - |
| [`mysqli_more_results()`](./database/mysqli_more_results.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_multi_query()`](./database/mysqli_multi_query.md) | `(mixed $mysql, string $query): bool` | `bool` | ✓ | - |
| [`mysqli_next_result()`](./database/mysqli_next_result.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_num_fields()`](./database/mysqli_num_fields.md) | `(mixed $result): int` | `int` | ✓ | - |
| [`mysqli_num_rows()`](./database/mysqli_num_rows.md) | `(mixed $result): mixed` | `mixed` | ✓ | - |
| [`mysqli_options()`](./database/mysqli_options.md) | `(mixed $mysql, int $option, mixed $value): bool` | `bool` | ✓ | - |
| [`mysqli_ping()`](./database/mysqli_ping.md) | `(mixed $mysql): bool` | `bool` | ✓ | - |
| [`mysqli_poll()`](./database/mysqli_poll.md) | `(?array &$read, ?array &$error, array &$reject, int $seconds, int $microseconds = 0): mixed` | `mixed` | ✓ | - |
| [`mysqli_prepare()`](./database/mysqli_prepare.md) | `(mixed $mysql, string $query): mixed` | `mixed` | ✓ | - |
| [`mysqli_query()`](./database/mysqli_query.md) | `(mixed $mysql, string $query, int $result_mode = 0): mixed` | `mixed` | ✓ | - |
| [`mysqli_quote_string()`](./database/mysqli_quote_string.md) | `(mixed $mysql, string $string): string` | `string` | ✓ | - |
| [`mysqli_real_connect()`](./database/mysqli_real_connect.md) | `(mixed $mysql, ?string $hostname = null, ?string $username = null, ?string $password = null, ?string $database = null, ?int $port = null, ?string $socket = null, int $flags = 0): bool` | `bool` | ✓ | - |
| [`mysqli_real_escape_string()`](./database/mysqli_real_escape_string.md) | `(mixed $mysql, string $string): string` | `string` | ✓ | - |
| [`mysqli_real_query()`](./database/mysqli_real_query.md) | `(mixed $mysql, string $query): bool` | `bool` | ✓ | - |
| [`mysqli_reap_async_query()`](./database/mysqli_reap_async_query.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_refresh()`](./database/mysqli_refresh.md) | `(mixed $mysql, int $flags): bool` | `bool` | ✓ | - |
| [`mysqli_release_savepoint()`](./database/mysqli_release_savepoint.md) | `(mixed $mysql, string $name): bool` | `bool` | ✓ | - |
| [`mysqli_report()`](./database/mysqli_report.md) | `(int $flags): bool` | `bool` | ✓ | - |
| [`mysqli_rollback()`](./database/mysqli_rollback.md) | `(mixed $mysql, int $flags = 0, ?string $name = null): bool` | `bool` | ✓ | - |
| [`mysqli_savepoint()`](./database/mysqli_savepoint.md) | `(mixed $mysql, string $name): bool` | `bool` | ✓ | - |
| [`mysqli_select_db()`](./database/mysqli_select_db.md) | `(mixed $mysql, string $database): bool` | `bool` | ✓ | - |
| [`mysqli_set_charset()`](./database/mysqli_set_charset.md) | `(mixed $mysql, string $charset): bool` | `bool` | ✓ | - |
| [`mysqli_set_opt()`](./database/mysqli_set_opt.md) | `(mixed $mysql, int $option, mixed $value): bool` | `bool` | ✓ | - |
| [`mysqli_sqlstate()`](./database/mysqli_sqlstate.md) | `(mixed $mysql): string` | `string` | ✓ | - |
| [`mysqli_ssl_set()`](./database/mysqli_ssl_set.md) | `(mixed $mysql, ?string $key, ?string $certificate, ?string $ca_certificate, ?string $ca_path, ?string $cipher_algos): bool` | `bool` | ✓ | - |
| [`mysqli_stat()`](./database/mysqli_stat.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_affected_rows()`](./database/mysqli_stmt_affected_rows.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_attr_get()`](./database/mysqli_stmt_attr_get.md) | `(mixed $statement, int $attribute): int` | `int` | ✓ | - |
| [`mysqli_stmt_attr_set()`](./database/mysqli_stmt_attr_set.md) | `(mixed $statement, int $attribute, int $value): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_bind_param()`](./database/mysqli_stmt_bind_param.md) | `(mixed $statement, string $types, ...$vars): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_bind_result()`](./database/mysqli_stmt_bind_result.md) | `(mixed $statement, ...$vars): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_close()`](./database/mysqli_stmt_close.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_data_seek()`](./database/mysqli_stmt_data_seek.md) | `(mixed $statement, int $offset): void` | `void` | ✓ | - |
| [`mysqli_stmt_errno()`](./database/mysqli_stmt_errno.md) | `(mixed $statement): int` | `int` | ✓ | - |
| [`mysqli_stmt_error()`](./database/mysqli_stmt_error.md) | `(mixed $statement): string` | `string` | ✓ | - |
| [`mysqli_stmt_error_list()`](./database/mysqli_stmt_error_list.md) | `(mixed $statement): array` | `array` | ✓ | - |
| [`mysqli_stmt_execute()`](./database/mysqli_stmt_execute.md) | `(mixed $statement, ?array $params = null): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_fetch()`](./database/mysqli_stmt_fetch.md) | `(mixed $statement): ?bool` | `?bool` | ✓ | - |
| [`mysqli_stmt_field_count()`](./database/mysqli_stmt_field_count.md) | `(mixed $statement): int` | `int` | ✓ | - |
| [`mysqli_stmt_free_result()`](./database/mysqli_stmt_free_result.md) | `(mixed $statement): void` | `void` | ✓ | - |
| [`mysqli_stmt_get_result()`](./database/mysqli_stmt_get_result.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_get_warnings()`](./database/mysqli_stmt_get_warnings.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_init()`](./database/mysqli_stmt_init.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_insert_id()`](./database/mysqli_stmt_insert_id.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_more_results()`](./database/mysqli_stmt_more_results.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_next_result()`](./database/mysqli_stmt_next_result.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_num_rows()`](./database/mysqli_stmt_num_rows.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_param_count()`](./database/mysqli_stmt_param_count.md) | `(mixed $statement): int` | `int` | ✓ | - |
| [`mysqli_stmt_prepare()`](./database/mysqli_stmt_prepare.md) | `(mixed $statement, string $query): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_reset()`](./database/mysqli_stmt_reset.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_result_metadata()`](./database/mysqli_stmt_result_metadata.md) | `(mixed $statement): mixed` | `mixed` | ✓ | - |
| [`mysqli_stmt_send_long_data()`](./database/mysqli_stmt_send_long_data.md) | `(mixed $statement, int $param_num, string $data): bool` | `bool` | ✓ | - |
| [`mysqli_stmt_sqlstate()`](./database/mysqli_stmt_sqlstate.md) | `(mixed $statement): string` | `string` | ✓ | - |
| [`mysqli_stmt_store_result()`](./database/mysqli_stmt_store_result.md) | `(mixed $statement): bool` | `bool` | ✓ | - |
| [`mysqli_store_result()`](./database/mysqli_store_result.md) | `(mixed $mysql, int $mode = 0): mixed` | `mixed` | ✓ | - |
| [`mysqli_thread_id()`](./database/mysqli_thread_id.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`mysqli_thread_safe()`](./database/mysqli_thread_safe.md) | `(): bool` | `bool` | ✓ | - |
| [`mysqli_use_result()`](./database/mysqli_use_result.md) | `(mixed $mysql): mixed` | `mixed` | ✓ | - |
| [`mysqli_warning_count()`](./database/mysqli_warning_count.md) | `(mixed $mysql): int` | `int` | ✓ | - |
| [`pdo_drivers()`](./database/pdo_drivers.md) | `(): array` | `array` | ✓ | - |
| [`pg_affected_rows()`](./database/pg_affected_rows.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_cancel_query()`](./database/pg_cancel_query.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_change_password()`](./database/pg_change_password.md) | `(PgSql\Connection $connection, string $user, string $password): bool` | `bool` | ✓ | ✓ |
| [`pg_client_encoding()`](./database/pg_client_encoding.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_clientencoding()`](./database/pg_clientencoding.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_close()`](./database/pg_close.md) | `(?PgSql\Connection $connection = null): true` | `true` | ✓ | ✓ |
| [`pg_close_stmt()`](./database/pg_close_stmt.md) | `(Pgsql\Connection $connection, string $statement_name): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_cmdtuples()`](./database/pg_cmdtuples.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_connect()`](./database/pg_connect.md) | `(string $connection_string, int $flags = 0): PgSql\Connection|false` | `PgSql\Connection|false` | ✓ | ✓ |
| [`pg_connect_poll()`](./database/pg_connect_poll.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_connection_busy()`](./database/pg_connection_busy.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_connection_reset()`](./database/pg_connection_reset.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_connection_status()`](./database/pg_connection_status.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_consume_input()`](./database/pg_consume_input.md) | `(PgSql\Connection $connection): bool` | `bool` | ✓ | ✓ |
| [`pg_convert()`](./database/pg_convert.md) | `(PgSql\Connection $connection, string $table_name, array $values, int $flags = 0): array|false` | `array|false` | ✓ | ✓ |
| [`pg_copy_from()`](./database/pg_copy_from.md) | `(PgSql\Connection $connection, string $table_name, Traversable|array $rows, string $separator = "\t", string $null_as = '\\\\N'): bool` | `bool` | ✓ | ✓ |
| [`pg_copy_to()`](./database/pg_copy_to.md) | `(PgSql\Connection $connection, string $table_name, string $separator = "\t", string $null_as = '\\\\N'): array|false` | `array|false` | ✓ | ✓ |
| [`pg_dbname()`](./database/pg_dbname.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_delete()`](./database/pg_delete.md) | `(PgSql\Connection $connection, string $table_name, array $conditions, int $flags = PGSQL_DML_EXEC): string|bool` | `string|bool` | ✓ | ✓ |
| [`pg_end_copy()`](./database/pg_end_copy.md) | `(?PgSql\Connection $connection = null): bool` | `bool` | ✓ | ✓ |
| [`pg_errormessage()`](./database/pg_errormessage.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_escape_bytea()`](./database/pg_escape_bytea.md) | `($connection, string $string = UNKNOWN): string` | `string` | ✓ | ✓ |
| [`pg_escape_identifier()`](./database/pg_escape_identifier.md) | `($connection, string $string = UNKNOWN): string|false` | `string|false` | ✓ | ✓ |
| [`pg_escape_literal()`](./database/pg_escape_literal.md) | `($connection, string $string = UNKNOWN): string|false` | `string|false` | ✓ | ✓ |
| [`pg_escape_string()`](./database/pg_escape_string.md) | `($connection, string $string = UNKNOWN): string` | `string` | ✓ | ✓ |
| [`pg_exec()`](./database/pg_exec.md) | `($connection, string $query = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_execute()`](./database/pg_execute.md) | `($connection, $statement_name, array $params = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_fetch_all()`](./database/pg_fetch_all.md) | `(PgSql\Result $result, int $mode = PGSQL_ASSOC): array` | `array` | ✓ | ✓ |
| [`pg_fetch_all_columns()`](./database/pg_fetch_all_columns.md) | `(PgSql\Result $result, int $field = 0): array` | `array` | ✓ | ✓ |
| [`pg_fetch_array()`](./database/pg_fetch_array.md) | `(PgSql\Result $result, ?int $row = null, int $mode = PGSQL_BOTH): array|false` | `array|false` | ✓ | ✓ |
| [`pg_fetch_assoc()`](./database/pg_fetch_assoc.md) | `(PgSql\Result $result, ?int $row = null): array|false` | `array|false` | ✓ | ✓ |
| [`pg_fetch_object()`](./database/pg_fetch_object.md) | `(PgSql\Result $result, ?int $row = null, string $class = 'stdClass', array $constructor_args = []): object|false` | `object|false` | ✓ | ✓ |
| [`pg_fetch_result()`](./database/pg_fetch_result.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`pg_fetch_row()`](./database/pg_fetch_row.md) | `(PgSql\Result $result, ?int $row = null, int $mode = PGSQL_NUM): array|false` | `array|false` | ✓ | ✓ |
| [`pg_field_is_null()`](./database/pg_field_is_null.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_field_name()`](./database/pg_field_name.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_field_num()`](./database/pg_field_num.md) | `(PgSql\Result $result, string $field): int` | `int` | ✓ | ✓ |
| [`pg_field_prtlen()`](./database/pg_field_prtlen.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_field_size()`](./database/pg_field_size.md) | `(PgSql\Result $result, int $field): int` | `int` | ✓ | ✓ |
| [`pg_field_table()`](./database/pg_field_table.md) | `(PgSql\Result $result, int $field, bool $oid_only = false): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_field_type()`](./database/pg_field_type.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_field_type_oid()`](./database/pg_field_type_oid.md) | `(PgSql\Result $result, int $field): string|int` | `string|int` | ✓ | ✓ |
| [`pg_fieldisnull()`](./database/pg_fieldisnull.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_fieldname()`](./database/pg_fieldname.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_fieldnum()`](./database/pg_fieldnum.md) | `(PgSql\Result $result, string $field): int` | `int` | ✓ | ✓ |
| [`pg_fieldprtlen()`](./database/pg_fieldprtlen.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_fieldsize()`](./database/pg_fieldsize.md) | `(PgSql\Result $result, int $field): int` | `int` | ✓ | ✓ |
| [`pg_fieldtype()`](./database/pg_fieldtype.md) | `(PgSql\Result $result, int $field): string` | `string` | ✓ | ✓ |
| [`pg_flush()`](./database/pg_flush.md) | `(PgSql\Connection $connection): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_free_result()`](./database/pg_free_result.md) | `(PgSql\Result $result): bool` | `bool` | ✓ | ✓ |
| [`pg_freeresult()`](./database/pg_freeresult.md) | `(PgSql\Result $result): bool` | `bool` | ✓ | ✓ |
| [`pg_get_notify()`](./database/pg_get_notify.md) | `(PgSql\Connection $connection, int $mode = PGSQL_ASSOC): array|false` | `array|false` | ✓ | ✓ |
| [`pg_get_pid()`](./database/pg_get_pid.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_get_result()`](./database/pg_get_result.md) | `(PgSql\Connection $connection): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_getlastoid()`](./database/pg_getlastoid.md) | `(PgSql\Result $result): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_host()`](./database/pg_host.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_insert()`](./database/pg_insert.md) | `(PgSql\Connection $connection, string $table_name, array $values, int $flags = PGSQL_DML_EXEC): PgSql\Result|string|bool` | `PgSql\Result|string|bool` | ✓ | ✓ |
| [`pg_jit()`](./database/pg_jit.md) | `(?PgSql\Connection $connection = null): array` | `array` | ✓ | ✓ |
| [`pg_last_error()`](./database/pg_last_error.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_last_notice()`](./database/pg_last_notice.md) | `(PgSql\Connection $connection, int $mode = PGSQL_NOTICE_LAST): array|string|bool` | `array|string|bool` | ✓ | ✓ |
| [`pg_last_oid()`](./database/pg_last_oid.md) | `(PgSql\Result $result): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_lo_close()`](./database/pg_lo_close.md) | `(PgSql\Lob $lob): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_create()`](./database/pg_lo_create.md) | `($connection = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_lo_export()`](./database/pg_lo_export.md) | `($connection, $oid = UNKNOWN, $filename = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_import()`](./database/pg_lo_import.md) | `($connection, $filename = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_lo_open()`](./database/pg_lo_open.md) | `($connection, $oid = UNKNOWN, string $mode = UNKNOWN): PgSql\Lob|false` | `PgSql\Lob|false` | ✓ | ✓ |
| [`pg_lo_read()`](./database/pg_lo_read.md) | `(PgSql\Lob $lob, int $length = 8192): string|false` | `string|false` | ✓ | ✓ |
| [`pg_lo_read_all()`](./database/pg_lo_read_all.md) | `(PgSql\Lob $lob): int` | `int` | ✓ | ✓ |
| [`pg_lo_seek()`](./database/pg_lo_seek.md) | `(PgSql\Lob $lob, int $offset, int $whence = SEEK_CUR): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_tell()`](./database/pg_lo_tell.md) | `(PgSql\Lob $lob): int` | `int` | ✓ | ✓ |
| [`pg_lo_truncate()`](./database/pg_lo_truncate.md) | `(PgSql\Lob $lob, int $size): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_unlink()`](./database/pg_lo_unlink.md) | `($connection, $oid = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_lo_write()`](./database/pg_lo_write.md) | `(PgSql\Lob $lob, string $data, ?int $length = null): int|false` | `int|false` | ✓ | ✓ |
| [`pg_loclose()`](./database/pg_loclose.md) | `(PgSql\Lob $lob): bool` | `bool` | ✓ | ✓ |
| [`pg_locreate()`](./database/pg_locreate.md) | `($connection = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_loexport()`](./database/pg_loexport.md) | `($connection, $oid = UNKNOWN, $filename = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_loimport()`](./database/pg_loimport.md) | `($connection, $filename = UNKNOWN, $oid = UNKNOWN): string|int|false` | `string|int|false` | ✓ | ✓ |
| [`pg_loopen()`](./database/pg_loopen.md) | `($connection, $oid = UNKNOWN, string $mode = UNKNOWN): PgSql\Lob|false` | `PgSql\Lob|false` | ✓ | ✓ |
| [`pg_loread()`](./database/pg_loread.md) | `(PgSql\Lob $lob, int $length = 8192): string|false` | `string|false` | ✓ | ✓ |
| [`pg_loreadall()`](./database/pg_loreadall.md) | `(PgSql\Lob $lob): int` | `int` | ✓ | ✓ |
| [`pg_lounlink()`](./database/pg_lounlink.md) | `($connection, $oid = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_lowrite()`](./database/pg_lowrite.md) | `(PgSql\Lob $lob, string $data, ?int $length = null): int|false` | `int|false` | ✓ | ✓ |
| [`pg_meta_data()`](./database/pg_meta_data.md) | `(PgSql\Connection $connection, string $table_name, bool $extended = false): array|false` | `array|false` | ✓ | ✓ |
| [`pg_num_fields()`](./database/pg_num_fields.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_num_rows()`](./database/pg_num_rows.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_numfields()`](./database/pg_numfields.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_numrows()`](./database/pg_numrows.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_options()`](./database/pg_options.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_parameter_status()`](./database/pg_parameter_status.md) | `($connection, string $name = UNKNOWN): string|false` | `string|false` | ✓ | ✓ |
| [`pg_pconnect()`](./database/pg_pconnect.md) | `(string $connection_string, int $flags = 0): PgSql\Connection|false` | `PgSql\Connection|false` | ✓ | ✓ |
| [`pg_ping()`](./database/pg_ping.md) | `(?PgSql\Connection $connection = null): bool` | `bool` | ✓ | ✓ |
| [`pg_port()`](./database/pg_port.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_prepare()`](./database/pg_prepare.md) | `($connection, string $statement_name, string $query = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_put_copy_data()`](./database/pg_put_copy_data.md) | `(PgSql\Connection $connection, string $cmd): int` | `int` | ✓ | ✓ |
| [`pg_put_copy_end()`](./database/pg_put_copy_end.md) | `(PgSql\Connection $connection, ?string $error = null): int` | `int` | ✓ | ✓ |
| [`pg_put_line()`](./database/pg_put_line.md) | `($connection, string $query = UNKNOWN): bool` | `bool` | ✓ | ✓ |
| [`pg_query()`](./database/pg_query.md) | `($connection, string $query = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_query_params()`](./database/pg_query_params.md) | `($connection, $query, array $params = UNKNOWN): PgSql\Result|false` | `PgSql\Result|false` | ✓ | ✓ |
| [`pg_result()`](./database/pg_result.md) | `(PgSql\Result $result, $row, string|int $field = UNKNOWN): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`pg_result_error()`](./database/pg_result_error.md) | `(PgSql\Result $result): string|false` | `string|false` | ✓ | ✓ |
| [`pg_result_error_field()`](./database/pg_result_error_field.md) | `(PgSql\Result $result, int $field_code): string|false|null` | `string|false|null` | ✓ | ✓ |
| [`pg_result_memory_size()`](./database/pg_result_memory_size.md) | `(PgSql\Result $result): int` | `int` | ✓ | ✓ |
| [`pg_result_seek()`](./database/pg_result_seek.md) | `(PgSql\Result $result, int $row): bool` | `bool` | ✓ | ✓ |
| [`pg_result_status()`](./database/pg_result_status.md) | `(PgSql\Result $result, int $mode = PGSQL_STATUS_LONG): string|int` | `string|int` | ✓ | ✓ |
| [`pg_select()`](./database/pg_select.md) | `(PgSql\Connection $connection, string $table_name, array $conditions = [], int $flags = PGSQL_DML_EXEC, int $mode = PGSQL_ASSOC): array|string|false` | `array|string|false` | ✓ | ✓ |
| [`pg_send_execute()`](./database/pg_send_execute.md) | `(PgSql\Connection $connection, string $statement_name, array $params): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_send_prepare()`](./database/pg_send_prepare.md) | `(PgSql\Connection $connection, string $statement_name, string $query): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_send_query()`](./database/pg_send_query.md) | `(PgSql\Connection $connection, string $query): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_send_query_params()`](./database/pg_send_query_params.md) | `(PgSql\Connection $connection, string $query, array $params): int|bool` | `int|bool` | ✓ | ✓ |
| [`pg_set_chunked_rows_size()`](./database/pg_set_chunked_rows_size.md) | `(PgSql\Connection $connection, int $size): bool` | `bool` | ✓ | ✓ |
| [`pg_set_client_encoding()`](./database/pg_set_client_encoding.md) | `($connection, string $encoding = UNKNOWN): int` | `int` | ✓ | ✓ |
| [`pg_set_error_context_visibility()`](./database/pg_set_error_context_visibility.md) | `(PgSql\Connection $connection, int $visibility): int` | `int` | ✓ | ✓ |
| [`pg_set_error_verbosity()`](./database/pg_set_error_verbosity.md) | `($connection, int $verbosity = UNKNOWN): int|false` | `int|false` | ✓ | ✓ |
| [`pg_setclientencoding()`](./database/pg_setclientencoding.md) | `($connection, string $encoding = UNKNOWN): int` | `int` | ✓ | ✓ |
| [`pg_socket()`](./database/pg_socket.md) | `(PgSql\Connection $connection)` | undeclared | ✓ | ✓ |
| [`pg_socket_poll()`](./database/pg_socket_poll.md) | `($socket, int $read, int $write, int $timeout = -1): int` | `int` | ✓ | ✓ |
| [`pg_trace()`](./database/pg_trace.md) | `(string $filename, string $mode = 'w', ?PgSql\Connection $connection = null, int $trace_mode = 0): bool` | `bool` | ✓ | ✓ |
| [`pg_transaction_status()`](./database/pg_transaction_status.md) | `(PgSql\Connection $connection): int` | `int` | ✓ | ✓ |
| [`pg_tty()`](./database/pg_tty.md) | `(?PgSql\Connection $connection = null): string` | `string` | ✓ | ✓ |
| [`pg_unescape_bytea()`](./database/pg_unescape_bytea.md) | `(string $string): string` | `string` | ✓ | ✓ |
| [`pg_untrace()`](./database/pg_untrace.md) | `(?PgSql\Connection $connection = null): true` | `true` | ✓ | ✓ |
| [`pg_update()`](./database/pg_update.md) | `(PgSql\Connection $connection, string $table_name, array $values, array $conditions, int $flags = PGSQL_DML_EXEC): string|bool` | `string|bool` | ✓ | ✓ |
| [`pg_version()`](./database/pg_version.md) | `(?PgSql\Connection $connection = null): array` | `array` | ✓ | ✓ |
