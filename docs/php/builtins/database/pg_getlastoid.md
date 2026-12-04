---
title: "pg_getlastoid()"
description: "Deprecated alias. Use pg_last_oid() instead."
---

## pg_getlastoid()

```php
function pg_getlastoid(PgSql\Result $result): string|int|false
```

Deprecated alias. Use pg_last_oid() instead.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `string|int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_getlastoid` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_getlastoid.md).
