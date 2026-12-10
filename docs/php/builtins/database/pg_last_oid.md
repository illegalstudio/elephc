---
title: "pg_last_oid()"
description: "Returns the object ID reported by a command."
---

## pg_last_oid()

```php
function pg_last_oid(PgSql\Result $result): string|int|false
```

Returns the object ID reported by a command.

**Parameters**:
- `$result` (`PgSql\Result`)

**Returns**: `string|int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_last_oid` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_last_oid.md).
