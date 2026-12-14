---
title: "gzputs()"
description: "Alias of gzwrite()."
---

## gzputs()

```php
function gzputs(mixed $stream, string $data, int $length = null): mixed
```

Alias of gzwrite().

**Parameters**:
- `$stream` (`mixed`)
- `$data` (`string`)
- `$length` (`int`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `gzputs` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/gzputs.md).
