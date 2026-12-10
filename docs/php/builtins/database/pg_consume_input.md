---
title: "pg_consume_input()"
description: "Reads incoming data into libpq's buffer."
---

## pg_consume_input()

```php
function pg_consume_input(PgSql\Connection $connection): bool
```

Reads incoming data into libpq's buffer.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_consume_input` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_consume_input.md).
