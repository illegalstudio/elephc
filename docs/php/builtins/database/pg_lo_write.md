---
title: "pg_lo_write()"
description: "Writes binary data to a large object."
---

## pg_lo_write()

```php
function pg_lo_write(PgSql\Lob $lob, string $data, ?int $length = null): int|false
```

Writes binary data to a large object.

**Parameters**:
- `$lob` (`PgSql\Lob`)
- `$data` (`string`)
- `$length` (`?int`), default `null`, optional

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_write` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_write.md).
