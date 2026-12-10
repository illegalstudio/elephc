---
title: "pg_lo_create()"
description: "Creates a PostgreSQL large object and returns its OID."
---

## pg_lo_create()

```php
function pg_lo_create($connection = UNKNOWN, $oid = UNKNOWN): string|int|false
```

Creates a PostgreSQL large object and returns its OID.

**Parameters**:
- `$connection`, default `UNKNOWN`, optional
- `$oid`, default `UNKNOWN`, optional

**Returns**: `string|int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_create` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_create.md).
