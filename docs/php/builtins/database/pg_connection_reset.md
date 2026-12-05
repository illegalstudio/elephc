---
title: "pg_connection_reset()"
description: "Reestablishes a connection with its original parameters."
---

## pg_connection_reset()

```php
function pg_connection_reset(PgSql\Connection $connection): bool
```

Reestablishes a connection with its original parameters.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_connection_reset` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_connection_reset.md).
