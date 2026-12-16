---
title: "pg_host()"
description: "Returns the host used by the connection."
---

## pg_host()

```php
function pg_host(?PgSql\Connection $connection = null): string
```

Returns the host used by the connection.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_host` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_host.md).
