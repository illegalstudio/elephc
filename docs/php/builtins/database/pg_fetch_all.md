---
title: "pg_fetch_all()"
description: "Fetches all result rows in the requested key format."
---

## pg_fetch_all()

```php
function pg_fetch_all(PgSql\Result $result, int $mode = PGSQL_ASSOC): array
```

Fetches all result rows in the requested key format.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$mode` (`int`), default `PGSQL_ASSOC`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_fetch_all` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fetch_all.md).
