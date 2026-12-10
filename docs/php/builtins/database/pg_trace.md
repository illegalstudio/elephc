---
title: "pg_trace()"
description: "Writes libpq protocol traces to a file."
---

## pg_trace()

```php
function pg_trace(string $filename, string $mode = 'w', ?PgSql\Connection $connection = null, int $trace_mode = 0): bool
```

Writes libpq protocol traces to a file.

**Parameters**:
- `$filename` (`string`)
- `$mode` (`string`), default `'w'`, optional
- `$connection` (`?PgSql\Connection`), default `null`, optional
- `$trace_mode` (`int`), default `0`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_trace` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_trace.md).
