---
title: "pg_set_client_encoding()"
description: "Changes the connection's client character encoding."
---

## pg_set_client_encoding()

```php
function pg_set_client_encoding($connection, string $encoding = UNKNOWN): int
```

Changes the connection's client character encoding.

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

For how `pg_set_client_encoding` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_set_client_encoding.md).
