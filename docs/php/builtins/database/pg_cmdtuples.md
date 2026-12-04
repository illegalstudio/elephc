---
title: "pg_cmdtuples()"
description: "Deprecated alias. Use pg_affected_rows() instead."
---

## pg_cmdtuples()

```php
function pg_cmdtuples(PgSql\Result $result): int
```

Deprecated alias. Use pg_affected_rows() instead.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_cmdtuples` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_cmdtuples.md).
