---
title: "pg_jit()"
description: "Returns the server's JIT provider and JIT setting."
---

## pg_jit()

```php
function pg_jit(?PgSql\Connection $connection = null): array
```

Returns the server's JIT provider and JIT setting.

**Parameters**:
- `$connection` (`?PgSql\Connection`), default `null`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_jit` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_jit.md).
