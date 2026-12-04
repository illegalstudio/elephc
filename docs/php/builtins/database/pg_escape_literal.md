---
title: "pg_escape_literal()"
description: "Quotes a string as a PostgreSQL literal."
---

## pg_escape_literal()

```php
function pg_escape_literal($connection, string $string = UNKNOWN): string|false
```

Quotes a string as a PostgreSQL literal.

**Parameters**:
- `$connection`
- `$string` (`string`), default `UNKNOWN`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_escape_literal` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_escape_literal.md).
