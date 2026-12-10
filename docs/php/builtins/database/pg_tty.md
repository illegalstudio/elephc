---
title: "pg_tty()"
description: "Returns the legacy TTY connection setting."
---

## pg_tty()

```php
function pg_tty(?PgSql\Connection $connection = null): string
```

Returns the legacy TTY connection setting.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_tty` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_tty.md).
