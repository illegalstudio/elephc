---
title: "pg_lo_seek()"
description: "Moves a large object's read or write position."
---

## pg_lo_seek()

```php
function pg_lo_seek(PgSql\Lob $lob, int $offset, int $whence = SEEK_CUR): bool
```

Moves a large object's read or write position.

**Parameters**:
- `$lob` (`PgSql\Lob`)
- `$offset` (`int`)
- `$whence` (`int`), default `SEEK_CUR`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_seek` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_seek.md).
