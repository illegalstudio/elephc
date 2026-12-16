---
title: "pg_client_encoding()"
description: "Returns the active client character encoding."
---

## pg_client_encoding()

```php
function pg_client_encoding(?PgSql\Connection $connection = null): string
```

Returns the active client character encoding.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_client_encoding` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_client_encoding.md).
