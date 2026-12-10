---
title: "pg_connection_busy()"
description: "Checks whether a result is ready to collect."
---

## pg_connection_busy()

```php
function pg_connection_busy(PgSql\Connection $connection): bool
```

Checks whether a result is ready to collect.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_connection_busy` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_connection_busy.md).
