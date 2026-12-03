---
title: "pg_lo_close()"
description: "Closes an open large-object descriptor."
---

## pg_lo_close()

```php
function pg_lo_close(PgSql\Lob $lob): bool
```

Closes an open large-object descriptor.

**Parameters**:
- `$lob` (`PgSql\Lob`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_lo_close` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_lo_close.md).
