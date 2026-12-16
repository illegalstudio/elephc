---
title: "pg_lo_read()"
description: "Reads bytes from a large object."
---

## pg_lo_read()

```php
function pg_lo_read(PgSql\Lob $lob, int $length = 8192): string|false
```

Reads bytes from a large object.

**Parameters**:
- `$lob` (`PgSql\Lob`)
- `$length` (`int`), default `8192`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_read` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_read.md).
