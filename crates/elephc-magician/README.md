# Magician

Magician is Elephc's embedded PHP interpreter. It executes fragments that
require runtime `eval()`, handles includes reached by interpreted code, and
powers `elephc repl`. Elephc links the `elephc-magician` crate into programs
that need runtime evaluation. Eligible literal fragments can compile to native
code on their own.

Magician uses Elephc's shared PHP frontend and lowers fragments into EvalIR.
It executes eligible fragments as bytecode and uses a tree walker for other
supported forms. The native bridge provides access to caller scope, compiled
declarations, runtime values, and exceptions.

- [Eval and Magician](../../docs/php/eval.md) describes the supported PHP
  subset, optional capabilities, and compatibility limits.
- [Interactive REPL](../../docs/compiling/repl.md) describes interactive
  sessions and their persistent state.
- [Eval Runtime Architecture](../../docs/internals/eval-runtime.md) explains
  execution path selection, scope synchronization, and the native bridge ABI.

## Source map

| Path | Role |
|---|---|
| [`src/parser/`](src/parser/) and [`src/lower/`](src/lower/) | Parse PHP fragments with the shared frontend and lower them into EvalIR. |
| [`src/interpreter/`](src/interpreter/) | Execute EvalIR, manage interpreted declarations and includes, and dispatch builtins. |
| [`src/interpreter/bytecode/`](src/interpreter/bytecode/) | Compile, cache, and execute eligible fragments as bytecode. |
| [`src/ffi/`](src/ffi/) | Connect interpreted execution to generated native code. |
| [`src/repl.rs`](src/repl.rs) | Read and assemble submissions for the compiler's REPL host. |
