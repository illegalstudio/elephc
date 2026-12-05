---
title: "pg_lowrite()"
description: "Deprecated alias. Use pg_lo_write() instead."
---

## pg_lowrite()

```php
function pg_lowrite(PgSql\Lob $lob, string $data, ?int $length = null): int|false
```

Deprecated alias. Use pg_lo_write() instead.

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

For how `pg_lowrite` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lowrite.md).
