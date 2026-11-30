---
title: "pg_dbname()"
description: "Returns the database name."
---

## pg_dbname()

```php
function pg_dbname(?PgSql\Connection $connection = null): string
```

Returns the database name.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_dbname` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_dbname.md).
