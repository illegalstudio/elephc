---
title: "pg_transaction_status()"
description: "Returns the connection's transaction state."
---

## pg_transaction_status()

```php
function pg_transaction_status(PgSql\Connection $connection): int
```

Returns the connection's transaction state.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_transaction_status` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_transaction_status.md).
