---
title: "pg_send_query()"
description: "Sends SQL for asynchronous execution."
---

## pg_send_query()

```php
function pg_send_query(PgSql\Connection $connection, string $query): int|bool
```

Sends SQL for asynchronous execution.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$query` (`string`)

**Returns**: `int|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_send_query` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_send_query.md).
