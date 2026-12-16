---
title: "pg_send_execute()"
description: "Starts asynchronous execution of a prepared statement."
---

## pg_send_execute()

```php
function pg_send_execute(PgSql\Connection $connection, string $statement_name, array $params): int|bool
```

Starts asynchronous execution of a prepared statement.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$statement_name` (`string`)
- `$params` (`array`)

**Returns**: `int|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_send_execute` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_send_execute.md).
