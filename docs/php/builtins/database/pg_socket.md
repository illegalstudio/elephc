---
title: "pg_socket()"
description: "Returns a stream for the connection socket."
---

## pg_socket()

```php
function pg_socket(PgSql\Connection $connection)
```

Returns a stream for the connection socket.

**Parameters**:
- `$connection` (`PgSql\Connection`)

**Return type**: undeclared.

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `pg_socket` is implemented in the compiler, see [the internals page](../../../internals/builtins/database/pg_socket.md).
