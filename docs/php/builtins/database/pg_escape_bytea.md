---
title: "pg_escape_bytea()"
description: "Encodes binary bytes for a PostgreSQL bytea value."
---

## pg_escape_bytea()

```php
function pg_escape_bytea($connection, string $string = UNKNOWN): string
```

Encodes binary bytes for a PostgreSQL bytea value.

**Parameters**:
- `$connection`
- `$string` (`string`), default `UNKNOWN`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_escape_bytea` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_escape_bytea.md).
