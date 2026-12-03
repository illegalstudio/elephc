---
title: "pg_copy_to()"
description: "Copies table rows into an array of text lines."
---

## pg_copy_to()

```php
function pg_copy_to(PgSql\Connection $connection, string $table_name, string $separator = "\t", string $null_as = '\\\\N'): array|false
```

Copies table rows into an array of text lines.

**Parameters**:
- `$connection` (`PgSql\Connection`)
- `$table_name` (`string`)
- `$separator` (`string`), default `"\t"`, optional
- `$null_as` (`string`), default `'\\\\N'`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_copy_to` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_copy_to.md).
