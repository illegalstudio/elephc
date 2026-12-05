---
title: "pg_send_query_params()"
description: "Sends a parameterized query for asynchronous execution."
---

## pg_send_query_params()

```php
function pg_send_query_params(PgSql\Connection $connection, string $query, array $params): int|bool
```

Sends a parameterized query for asynchronous execution.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$query` (`string`)
- `$params` (`array`)

**Returns**: `int|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_send_query_params` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_send_query_params.md).
