---
title: "getmyuid()"
description: "Gets the user ID of the owner of the running program's executable."
---

## getmyuid()

```php
function getmyuid(): int|false
```

Gets the user ID of the owner of the running program's executable.

**Parameters**: none.

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `getmyuid` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/getmyuid.md).
