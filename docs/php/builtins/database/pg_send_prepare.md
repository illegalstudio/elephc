---
title: "pg_send_prepare()"
description: "Starts asynchronous preparation of a named statement."
---

## pg_send_prepare()

```php
function pg_send_prepare(PgSql\Connection $connection, string $statement_name, string $query): int|bool
```

Starts asynchronous preparation of a named statement.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$statement_name` (`string`)
- `$query` (`string`)

**Returns**: `int|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_send_prepare` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_send_prepare.md).
