---
title: "pg_numrows()"
description: "Deprecated alias. Use pg_num_rows() instead."
---

## pg_numrows()

```php
function pg_numrows(PgSql\Result $result): int
```

Deprecated alias. Use pg_num_rows() instead.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_numrows` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_numrows.md).
