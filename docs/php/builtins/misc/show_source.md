---
title: "show_source()"
description: "Alias of highlight_file()."
---

## show_source()

```php
function show_source(string $filename, bool $return = false): string|bool
```

Alias of highlight_file().

**Parameters**:
- `$filename` (`string`)
- `$return` (`bool`), default `false`, optional

**Returns**: `string|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `show_source` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/show_source.md).
