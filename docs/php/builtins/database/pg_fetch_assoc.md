---
title: "pg_fetch_assoc()"
description: "Reads one result row keyed by field name."
---

## pg_fetch_assoc()

```php
function pg_fetch_assoc(PgSql\Result $result, ?int $row = null): array|false
```

Reads one result row keyed by field name.

**Parameters**:
- `$result` (`PgSql\Result`)
- `$row` (`?int`), default `null`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_fetch_assoc` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_fetch_assoc.md).
