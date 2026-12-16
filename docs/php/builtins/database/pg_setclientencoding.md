---
title: "pg_setclientencoding()"
description: "Deprecated alias. Use pg_set_client_encoding() instead."
---

## pg_setclientencoding()

```php
function pg_setclientencoding($connection, string $encoding = UNKNOWN): int
```

Deprecated alias. Use pg_set_client_encoding() instead.

**Parameters**:
- `$connection`
- `$encoding` (`string`), default `UNKNOWN`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- The compiled wrapper selects the PostgreSQL overload from the supplied arguments. PHP marks an optional argument with no reflected default as `UNKNOWN`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_setclientencoding` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_setclientencoding.md).
