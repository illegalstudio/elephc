---
title: "Process builtins"
description: "Builtins in the Process category."
sidebar:
  order: 113
---

## Process builtins

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`die()`](./process/die.md) | `(string|int $status = 0): void` | `void` | ✓ | ✓ |
| [`escapeshellarg()`](./process/escapeshellarg.md) | `(string $arg): string` | `string` | ✓ | ✓ |
| [`escapeshellcmd()`](./process/escapeshellcmd.md) | `(string $command): string` | `string` | ✓ | ✓ |
| [`exec()`](./process/exec.md) | `(string $command): string` | `string` | ✓ | ✓ |
| [`exit()`](./process/exit.md) | `(string|int $status = 0): void` | `void` | ✓ | ✓ |
| [`passthru()`](./process/passthru.md) | `(string $command): void` | `void` | ✓ | ✓ |
| [`pclose()`](./process/pclose.md) | `(resource $handle): int` | `int` | ✓ | ✓ |
| [`popen()`](./process/popen.md) | `(string $command, string $mode): resource|false` | `resource|false` | ✓ | ✓ |
| [`shell_exec()`](./process/shell_exec.md) | `(string $command): string` | `string` | ✓ | ✓ |
| [`sleep()`](./process/sleep.md) | `(int $seconds): int` | `int` | ✓ | ✓ |
| [`system()`](./process/system.md) | `(string $command): string` | `string` | ✓ | ✓ |
| [`usleep()`](./process/usleep.md) | `(int $microseconds): void` | `void` | ✓ | ✓ |
