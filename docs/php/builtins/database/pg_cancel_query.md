---
title: "pg_cancel_query()"
description: "Requests cancellation of the active command."
---

## pg_cancel_query()

```php
function pg_cancel_query(PgSql\Connection $connection): bool
```

Requests cancellation of the active command.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_cancel_query` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_cancel_query.md).
