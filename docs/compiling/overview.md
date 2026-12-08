---
title: "Compiling Overview"
description: "How the elephc command-line compiler turns a PHP file into a standalone native binary, and a map of the compilation documentation."
sidebar:
  order: 1
---

elephc is an ahead-of-time compiler: it reads a tagged `.php` or tagless `.lfc`
file and produces a standalone native binary with no PHP, Zend Engine, or
external virtual-machine dependency. Ordinary source and eligible literal
`eval()` fragments compile to machine code. When an `eval()` call needs runtime
evaluation, the compiler statically links [Magician](../php/eval.md), Elephc's
embedded PHP interpreter, into the binary. Magician also powers
[`elephc repl`](repl.md).

## Basic invocation

```bash
elephc build hello.php
./hello
```

For extension-oriented programs, `.lfc` removes PHP's opening and closing tags:

```text
echo "Hello from tagless source!\n";
```

```bash
elephc build hello.lfc
./hello
```

The compiler writes the output binary next to the source file, using the source
name without its extension (`hello.php` or `hello.lfc` → `hello`). The generated
assembly stays beside it as `hello.s`. Nothing else is produced by default: the
intermediate object file is removed, and no cache is written to your project
directory. See
[LFC source files](../beyond-php/lfc-source-files.md) for tags, mixed-project
includes/autoloading, and `--strict-php`.

```bash
elephc build src/app.php     # produces ./src/app
./src/app
```

## What happens during a compile

A compile runs the source through a fixed sequence of phases — lexing, parsing,
name resolution, type checking, AST optimization, lowering to elephc's
intermediate representation (EIR), EIR optimization, native code generation, and
linking. Each phase is described in
[The compilation pipeline](compilation-pipeline.md), and you can see how long
each one takes with [`--timings`](output-and-diagnostics.md#--timings).

By default the compiler:

- targets the **host** platform (see [Targets and cross-compilation](targets.md)),
- uses the **EIR backend** with the **linear-scan register allocator** and the
  **EIR optimization passes** enabled (see [Optimization and codegen controls](optimization.md)),
- emits a native **executable** (see [Output formats and diagnostics](output-and-diagnostics.md)),
- and uses a **128 MB** heap (see [Linking, heap, and conditional compilation](linking-and-conditional-compilation.md#heap-size)).

Every one of these defaults can be changed with a command-line flag.

## No runtime, one file

The runtime routines the program needs (string formatting, the allocator,
reference-counting GC, hash tables, I/O, exception unwinding, and so on) are
emitted as assembly and linked directly into the binary. The result is a single
self-contained executable you can copy to another machine of the same target and
run. See [The Runtime](../internals/the-runtime.md) for what those routines are.

## Documentation map

| Page | Covers |
|---|---|
| [The compilation pipeline](compilation-pipeline.md) | Every phase from source text to binary, in order |
| [CLI reference](cli-reference.md) | The complete, authoritative list of every flag |
| [Scanner: capability report](scanner.md) | `elephc scan`: the pre-build report, its JSON/HTML payloads and exit codes |
| [Targets and cross-compilation](targets.md) | The supported target matrix and `--target` |
| [Native dependencies](native-dependencies.md) | `elephc native`, project manifests/locks, verified artifacts, cache identity, and toolchain selection |
| [Optimization and codegen controls](optimization.md) | `--regalloc`, `--ir-opt`, `--null-repr`, and what they do |
| [Output formats and diagnostics](output-and-diagnostics.md) | `--emit`, `--emit-asm`, `--emit-ir`, `--check`, `--timings`, `--source-map`, `--gc-stats`, `--heap-debug` |
| [Source maps](source-maps.md) | The JSON schema written by `--source-map` |
| [Linking, heap, and conditional compilation](linking-and-conditional-compilation.md) | `--link`, `--link-path`, `--framework`, `--heap-size`, `--define` |
| [Using elephc from Rust](rust-library.md) | The library API: sources, options, artifacts, diagnostics, and failures |
| [Interactive REPL](repl.md) | `elephc repl`: persistent eval sessions, multiline input, history, and the cached session host |

For the internals behind these phases, see
[The Pipeline](../internals/how-elephc-works.md),
[The Code Generator](../internals/the-codegen.md), and
[The EIR Design](../internals/the-ir.md).
