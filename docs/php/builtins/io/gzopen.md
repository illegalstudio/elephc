---
title: "gzopen()"
description: "Opens a gz-file pointer on the zlib compression wrapper."
---

## gzopen()

```php
function gzopen(string $filename, string $mode, int $use_include_path = 0): mixed
```

Opens a gz-file pointer on the zlib compression wrapper.

**Parameters**:
- `$filename` (`string`)
- `$mode` (`string`)
- `$use_include_path` (`int`), default `0`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `gzopen` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/gzopen.md).
