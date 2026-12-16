---
title: "pg_escape_string()"
description: "Escapes the contents of a string for use within SQL quotes."
---

## pg_escape_string()

```php
function pg_escape_string($connection, string $string = UNKNOWN): string
```

Escapes the contents of a string for use within SQL quotes.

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

For how `pg_escape_string` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_escape_string.md).
