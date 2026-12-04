---
title: "pg_ping()"
description: "Checks server availability and attempts to restore a broken connection."
---

## pg_ping()

```php
function pg_ping(?PgSql\Connection $connection = null): bool
```

Checks server availability and attempts to restore a broken connection.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_ping` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_ping.md).
