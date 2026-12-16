---
title: "pg_clientencoding()"
description: "Deprecated alias. Use pg_client_encoding() instead."
---

## pg_clientencoding()

```php
function pg_clientencoding(?PgSql\Connection $connection = null): string
```

Deprecated alias. Use pg_client_encoding() instead.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_clientencoding` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_clientencoding.md).
