---
title: "pg_loread()"
description: "Deprecated alias. Use pg_lo_read() instead."
---

## pg_loread()

```php
function pg_loread(PgSql\Lob $lob, int $length = 8192): string|false
```

Deprecated alias. Use pg_lo_read() instead.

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

For how `pg_loread` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_loread.md).
