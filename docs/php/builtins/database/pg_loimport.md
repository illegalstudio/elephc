---
title: "pg_loimport()"
description: "Deprecated alias. Use pg_lo_import() instead."
---

## pg_loimport()

```php
function pg_loimport($connection, $filename = UNKNOWN, $oid = UNKNOWN): string|int|false
```

Deprecated alias. Use pg_lo_import() instead.

**Parameters**:
- `$connection`
- `$filename`, default `UNKNOWN`, optional
- `$oid`, default `UNKNOWN`, optional

**Returns**: `string|int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_loimport` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_loimport.md).
