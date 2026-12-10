---
title: "pg_escape_identifier()"
description: "Quotes a PostgreSQL identifier."
---

## pg_escape_identifier()

```php
function pg_escape_identifier($connection, string $string = UNKNOWN): string|false
```

Quotes a PostgreSQL identifier.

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

For how `pg_escape_identifier` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_escape_identifier.md).
