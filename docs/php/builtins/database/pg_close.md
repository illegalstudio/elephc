---
title: "pg_close()"
description: "Releases a PostgreSQL connection."
---

## pg_close()

```php
function pg_close(?PgSql\Connection $connection = null): true
```

Releases a PostgreSQL connection.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `true`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_close` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_close.md).
