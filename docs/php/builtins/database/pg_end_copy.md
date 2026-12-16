---
title: "pg_end_copy()"
description: "Completes a COPY operation started by a query."
---

## pg_end_copy()

```php
function pg_end_copy(?PgSql\Connection $connection = null): bool
```

Completes a COPY operation started by a query.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_end_copy` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_end_copy.md).
