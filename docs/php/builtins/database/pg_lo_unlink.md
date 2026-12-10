---
title: "pg_lo_unlink()"
description: "Deletes a large object by OID."
---

## pg_lo_unlink()

```php
function pg_lo_unlink($connection, $oid = UNKNOWN): bool
```

Deletes a large object by OID.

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

For how `pg_lo_unlink` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_unlink.md).
