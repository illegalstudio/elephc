---
title: "pg_last_error()"
description: "Returns the connection's latest error message."
---

## pg_last_error()

```php
function pg_last_error(?PgSql\Connection $connection = null): string
```

Returns the connection's latest error message.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_last_error` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_last_error.md).
