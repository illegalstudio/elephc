---
title: "pg_unescape_bytea()"
description: "Decodes a PostgreSQL bytea representation into bytes."
---

## pg_unescape_bytea()

```php
function pg_unescape_bytea(string $string): string
```

Decodes a PostgreSQL bytea representation into bytes.

**Parameters**:
- `$string` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_unescape_bytea` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_unescape_bytea.md).
