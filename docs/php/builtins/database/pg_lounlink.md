---
title: "pg_lounlink()"
description: "Deprecated alias. Use pg_lo_unlink() instead."
---

## pg_lounlink()

```php
function pg_lounlink($connection, $oid = UNKNOWN): bool
```

Deprecated alias. Use pg_lo_unlink() instead.

**Parameters**:
- `$connection`
- `$oid`, default `UNKNOWN`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lounlink` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lounlink.md).
