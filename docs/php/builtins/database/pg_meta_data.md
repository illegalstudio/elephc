---
title: "pg_meta_data()"
description: "Reads column metadata for a PostgreSQL table."
---

## pg_meta_data()

```php
function pg_meta_data(PgSql\Connection $connection, string $table_name, bool $extended = false): array|false
```

Reads column metadata for a PostgreSQL table.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$table_name` (`string`)
- `$extended` (`bool`), default `false`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_meta_data` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_meta_data.md).
