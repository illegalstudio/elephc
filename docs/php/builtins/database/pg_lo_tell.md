---
title: "pg_lo_tell()"
description: "Returns the current position in a large object."
---

## pg_lo_tell()

```php
function pg_lo_tell(PgSql\Lob $lob): int
```

Returns the current position in a large object.

**Parameters**:
- `$lob` (`PgSql\Lob`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_tell` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_tell.md).
