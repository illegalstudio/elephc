---
title: "pg_loclose()"
description: "Deprecated alias. Use pg_lo_close() instead."
---

## pg_loclose()

```php
function pg_loclose(PgSql\Lob $lob): bool
```

Deprecated alias. Use pg_lo_close() instead.

**Parameters**:
- `$lob` (`PgSql\Lob`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_loclose` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_loclose.md).
