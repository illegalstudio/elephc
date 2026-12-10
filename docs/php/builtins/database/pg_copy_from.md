---
title: "pg_copy_from()"
description: "Copies iterable text rows into a table."
---

## pg_copy_from()

```php
function pg_copy_from(PgSql\Connection $connection, string $table_name, Traversable|array $rows, string $separator = "\t", string $null_as = '\\\\N'): bool
```

Copies iterable text rows into a table.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$table_name` (`string`)
- `$rows` (`Traversable|array`)
- `$separator` (`string`), default `"\t"`, optional
- `$null_as` (`string`), default `'\\\\N'`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_copy_from` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_copy_from.md).
