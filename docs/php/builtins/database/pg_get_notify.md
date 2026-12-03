---
title: "pg_get_notify()"
description: "Retrieves a pending PostgreSQL notification."
---

## pg_get_notify()

```php
function pg_get_notify(PgSql\Connection $connection, int $mode = PGSQL_ASSOC): array|false
```

Retrieves a pending PostgreSQL notification.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$mode` (`int`), default `PGSQL_ASSOC`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_get_notify` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_get_notify.md).
