---
title: "pg_fetch_all_columns()"
description: "Fetches the values of one result column."
---

## pg_fetch_all_columns()

```php
function pg_fetch_all_columns(PgSql\Result $result, int $field = 0): array
```

Fetches the values of one result column.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$field` (`int`), default `0`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_fetch_all_columns` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fetch_all_columns.md).
