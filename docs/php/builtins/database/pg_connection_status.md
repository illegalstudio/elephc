---
title: "pg_connection_status()"
description: "Returns the libpq connection status."
---

## pg_connection_status()

```php
function pg_connection_status(PgSql\Connection $connection): int
```

Returns the libpq connection status.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_connection_status` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_connection_status.md).
