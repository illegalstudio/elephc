---
title: "pg_errormessage()"
description: "Deprecated alias. Use pg_last_error() instead."
---

## pg_errormessage()

```php
function pg_errormessage(?PgSql\Connection $connection = null): string
```

Deprecated alias. Use pg_last_error() instead.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_errormessage` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_errormessage.md).
