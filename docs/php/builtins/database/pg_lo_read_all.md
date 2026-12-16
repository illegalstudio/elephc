---
title: "pg_lo_read_all()"
description: "Writes the remaining contents of a large object to output."
---

## pg_lo_read_all()

```php
function pg_lo_read_all(PgSql\Lob $lob): int
```

Writes the remaining contents of a large object to output.

**Parameters**:
- `$lob` (`PgSql\Lob`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_read_all` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_read_all.md).
