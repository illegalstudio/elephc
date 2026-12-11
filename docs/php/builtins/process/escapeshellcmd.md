---
title: "escapeshellcmd()"
description: "Escapes shell metacharacters."
---

## escapeshellcmd()

```php
function escapeshellcmd(string $command): string
```

Escapes shell metacharacters.

**Parameters**:
- `$command` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `escapeshellcmd` is implemented in the compiler, see [the internals page](../../../internals/builtins/process/escapeshellcmd.md).
