---
title: "pg_loreadall()"
description: "Deprecated alias. Use pg_lo_read_all() instead."
---

## pg_loreadall()

```php
function pg_loreadall(PgSql\Lob $lob): int
```

Deprecated alias. Use pg_lo_read_all() instead.

**Parameters**:
- `$lob` (`PgSql\Lob`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_loreadall` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_loreadall.md).
