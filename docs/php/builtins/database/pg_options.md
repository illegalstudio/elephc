---
title: "pg_options()"
description: "Returns the connection's startup options."
---

## pg_options()

```php
function pg_options(?PgSql\Connection $connection = null): string
```

Returns the connection's startup options.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_options` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_options.md).
