---
title: "pg_result_seek()"
description: "Positions the result cursor at a row."
---

## pg_result_seek()

```php
function pg_result_seek(PgSql\Result $result, int $row): bool
```

Positions the result cursor at a row.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$row` (`int`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_result_seek` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_result_seek.md).
