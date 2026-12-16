---
title: "pg_port()"
description: "Returns the port used by the connection."
---

## pg_port()

```php
function pg_port(?PgSql\Connection $connection = null): string
```

Returns the port used by the connection.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_port` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_port.md).
