---
title: "parse_ini_file()"
description: "Parses a configuration file."
---

## parse_ini_file()

```php
function parse_ini_file(string $filename, bool $process_sections = false, int $scanner_mode = INI_SCANNER_NORMAL): array|false
```

Parses a configuration file.

**Parameters**:
- `$filename` (`string`)
- `$process_sections` (`bool`), default `false`, optional
- `$scanner_mode` (`int`), default `INI_SCANNER_NORMAL`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `parse_ini_file` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/parse_ini_file.md).
