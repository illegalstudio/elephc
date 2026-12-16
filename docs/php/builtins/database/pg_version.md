---
title: "pg_version()"
description: "Returns client, protocol and server version information."
---

## pg_version()

```php
function pg_version(?PgSql\Connection $connection = null): array
```

Returns client, protocol and server version information.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_version` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_version.md).
