---
title: "pg_numfields()"
description: "Deprecated alias. Use pg_num_fields() instead."
---

## pg_numfields()

```php
function pg_numfields(PgSql\Result $result): int
```

Deprecated alias. Use pg_num_fields() instead.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_numfields` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_numfields.md).
