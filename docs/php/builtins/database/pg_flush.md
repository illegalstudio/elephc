---
title: "pg_flush()"
description: "Attempts to send buffered data to the server."
---

## pg_flush()

```php
function pg_flush(PgSql\Connection $connection): int|bool
```

Attempts to send buffered data to the server.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `int|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_flush` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_flush.md).
