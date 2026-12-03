---
title: "pg_untrace()"
description: "Stops libpq protocol tracing."
---

## pg_untrace()

```php
function pg_untrace(?PgSql\Connection $connection = null): true
```

Stops libpq protocol tracing.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `true`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_untrace` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_untrace.md).
