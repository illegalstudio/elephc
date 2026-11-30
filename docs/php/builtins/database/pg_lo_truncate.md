---
title: "pg_lo_truncate()"
description: "Resizes a large object to a byte length."
---

## pg_lo_truncate()

```php
function pg_lo_truncate(PgSql\Lob $lob, int $size): bool
```

Resizes a large object to a byte length.

**Parameters**:
- `$lob` (`PgSql\Lob`)
- `$size` (`int`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_truncate` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_truncate.md).
