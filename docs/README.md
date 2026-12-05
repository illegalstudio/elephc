---
title: "elephc Documentation"
description: "A PHP-to-native compiler producing standalone host binaries and cross-compiled iOS libraries."
sidebar:
  order: 0
---

elephc compiles PHP to native code for five supported targets without PHP, the Zend Engine, or an external VM. macOS ARM64, Linux ARM64, and Linux x86_64 are standalone-executable targets and the host triples for compiler release archives. From macOS, the compiler also cross-compiles libraries for iOS ARM64 devices and the iOS ARM64 Simulator. Magician, the embedded PHP interpreter, handles runtime evaluation and powers the [interactive REPL](compiling/repl.md).

## Getting Started

- [Installation](getting-started/installation.md) — install and manage elephc versions with elvm, or use Homebrew, a source build, a release download, or an unsupported nightly
- [Your First Program](getting-started/your-first-program.md) — write, compile, and run your first PHP binary
- [Benchmark Suite](https://github.com/illegalstudio/elephc/blob/main/benchmark/README.md): compare elephc against PHP and equivalent C fixtures

## How-To

Task-oriented guides for building real programs with elephc.

- [Build a Fiber Web Server](how-to/fiber-web-server.md) — create a native HTTP server with non-blocking sockets, `poll()`, and one `Fiber` per connection

## Compiling

Everything about driving the compiler: the command-line flags and the full path from a `.php` or `.lfc` file to a native binary.

- [Interactive REPL](compiling/repl.md): persistent eval sessions, multiline input, history, and cached native startup.
- [Compiling Overview](compiling/overview.md) — basic invocation, output naming, defaults, and a map of this section
- [The compilation pipeline](compiling/compilation-pipeline.md) — every phase from source text to binary, in order
- [CLI reference](compiling/cli-reference.md) — the complete, authoritative list of every flag, value, default, and env override
- [Targets and cross-compilation](compiling/targets.md) — the supported target matrix and `--target`
- [Native dependencies](compiling/native-dependencies.md) — declare, lock, build, cache, diagnose, and explicitly prune curated native packages with `elephc native`
- [Optimization and codegen controls](compiling/optimization.md) — `--ir-opt` (EIR identity, peephole, and dead-instruction passes), `--regalloc`, `--null-repr`
- [Output formats and diagnostics](compiling/output-and-diagnostics.md) — `--emit`, `--emit-asm`, `--emit-ir`, `--check`, `--timings`, `--source-map`, `--debug-info`, `--gc-stats`, `--heap-debug`
- [Source maps](compiling/source-maps.md) — the `--source-map` v2 JSON schema (function ranges, labels, opcode/origin-tagged mappings, inverse line index) and `--debug-info` DWARF lines
- [Linking, heap, and conditional compilation](compiling/linking-and-conditional-compilation.md) — `--link`/`-l`, `--link-path`/`-L`, `--framework`, `--heap-size`, `--define`

## PHP Syntax

Standard PHP features supported by elephc. Implemented PHP syntax is intended to match PHP behavior; known compatibility gaps are documented on the relevant reference pages and tracked in the [roadmap](../ROADMAP.md).

- [Types](php/types.md) — int, float, string, bool, array, null, mixed, callable, enum, union types, extension types, type casting
- [Built-in functions](php/builtins.md) — the generated index of every built-in: signature, availability (AOT / `eval()`), and implementation links
- [PHP compatibility](php/compatibility.md) — the generated builtin-coverage report against the pinned reference PHP version
- [PHP 8.6](php/php-8.6.md) — delivered 8.6 classes, builtins, and language changes, plus the deliberately deferred items
- [Operators](php/operators.md) — arithmetic, comparison, `instanceof`, logical, bitwise, string, assignment, ternary, null coalescing, error control
- [Control Structures](php/control-structures.md) — if/else, while, for, foreach, switch, match, multi-level break/continue, try/catch/finally
- [Functions](php/functions.md) — declarations, closures, arrow functions, named arguments, variadic, spread, pass-by-reference, first-class callables, static variables
- [Eval and Magician](php/eval.md) covers native compilation of eligible fragments, runtime evaluation, caller scope, dynamic declarations, and the supported PHP subset.
- [Strings](php/strings.md) — escape sequences, interpolation, heredoc/nowdoc, 70+ built-in string functions
- [Regex](php/regex.md) — PCRE2-backed `preg_*` functions, SPL regex iterators, and the managed `pcre2` package
- [Arrays](php/arrays.md) — indexed, associative, copy-on-write, 50+ built-in array functions
- [Math](php/math.md) — abs, floor, ceil, round, trigonometry, logarithms, random, constants
- [BCMath](php/bcmath.md) — exact arbitrary-precision decimal arithmetic, scale, rounding, and errors
- [Random](php/random.md) — PHP's random engines, `Random\Randomizer`, interval boundaries, serialization, and procedural API
- [GMP](php/gmp.md) — arbitrary-precision integers, the final GMP class, operators, casts, serialization and all 51 functions over a pinned libgmp 6.3.0
- [Sodium](php/sodium.md) — the complete `ext/sodium` surface over a pinned libsodium 1.0.22: 152 functions, 134 constants (including PHP 8.6 SHAKE/TurboSHAKE, IPcrypt and KEM), `SodiumException`, and the eight by-reference state functions
- [Password](php/password.md) — the core `password_*` API: bcrypt without libsodium, sodium-gated Argon2i/Argon2id, `password_get_info()`, `password_needs_rehash()` and `password_algos()`
- [URI](php/uri.md) — PHP 8.5's ext/uri: `Uri\Rfc3986\Uri`, `Uri\WhatWg\Url`, validation errors, and serialization
- [iconv](php/iconv.md) — character-set conversion, `//TRANSLIT`/`//IGNORE`, character-oriented string functions, RFC 2047 MIME headers, and the encoding trio
- [PCNTL](php/pcntl.md) — forking, child waits, signals, process replacement, process groups, sessions, daemonization, and target-specific controls
- [System V IPC](php/sysv.md) covers message queues, semaphores, shared memory and `ftok()` on Linux and macOS.
- [File information](php/fileinfo.md) - MIME types, encodings, custom magic databases and the complete PHP fileinfo surface
- [Filter](php/filter.md) — validation, sanitization, array filtering, request input, callbacks and the complete FILTER_* constant family
- [FTP](php/ftp.md) - FTP and explicit FTPS clients: all 36 `ftp_*` functions, `FTP\Connection`, blocking and non-blocking transfers, passive mode and IPv6
- [Readline](php/readline.md) - interactive line editing: all 13 `readline*` functions, history files, completion, the callback interface and `readline_info()`
- [Zip](php/zip.md) - `ZipArchive` archives, compression, AES encryption, glob/pattern adds, extraction, and the deprecated procedural API on the managed libzip 1.11.4 package
- [Tokenizer](php/tokenizer.md): PHP source inspection, lossless tokens, `PhpToken` and `TOKEN_PARSE`.
- [URI](php/uri.md) — RFC 3986 and WHATWG URL parsing, normalization, mutation, builders, host/URI types, percent encoding, validation errors, and serialization
- [XML](php/xml.md): the `ext/xml` SAX parser (`XMLParser`, handlers, `xml_parse_into_struct()`, error codes), `ext/xmlwriter` (`XMLWriter`, memory and URI output, DTDs, namespaces), and SimpleXML (live child/attribute views, XPath, namespaces, and DOM imports) on a statically pinned libxml2 2.15.3 from the native catalog (`elephc native add libxml2`)
- [Tidy](php/tidy.md) — `ext/tidy`: HTML repair, configuration, diagnostics, the `tidy`/`tidyNode` objects and all 161 `TIDY_*` constants on a statically pinned libtidy 5.8.0 from the native catalog (`elephc native add libtidy`)
- [Classes](php/classes.md) — inheritance, interfaces, abstract/final classes, typed/final/static properties, static property redeclarations, constructor promotion, methods, traits, enums, magic methods
- [SPL](php/spl.md) — SPL interfaces, exceptions, autoload/introspection helpers, and runtime-backed containers
- [Namespaces](php/namespaces.md) — namespace, use, include/require/include_once/require_once, Composer/SPL autoloading, class introspection, constants, superglobals
- [Core classes and constants](php/core-symbols.md) - weak references and maps, attributes, enum interfaces, exceptions, and predefined constants
- [System & I/O](php/system-and-io.md) — system functions, date/time, JSON, filesystem, exec, debugging
- [FFI](php/ffi.md) — C declarations, `FFI\CData`/`FFI\CType`, dynamic calls, memory helpers, preloading, and the supported callback surface
- [Streams](php/streams.md) — stream resources, wrappers, contexts, filters, sockets, TLS, process pipes
- [Sodium](php/sodium.md): `ext/sodium` over the libsodium-backed `elephc-sodium` bridge, with Rust SHAKE128/256, IPcrypt, IP-conversion and KEM modules
- [SOAP](php/soap.md): WSDL-less `SoapClient` calls, `SoapFault`, tracing, Basic auth and the PHP 8.6 `keep_headers` option surface
- [SNMP](php/snmp.md): `ext/snmp` SNMP v1/v2c GET, GETNEXT and WALK over the pure-Rust UDP bridge, with v3/USM and the 8.6 MIB/output API explicitly deferred
- [Zip](php/zip.md): `ZipArchive` in-memory archives, the PHP 8.6 `openString()`/`closeString()` methods, extraction, globbing, and the pure-Rust `elephc-zip` bridge
- [Sessions](php/sessions.md) — `session_start()`, `$_SESSION`, session ID and cookie management, file-based storage under `--web`
- [OPcache](php/opcache.md): the Zend OPcache API over compiled scripts and the runtime cache for dynamic include/require, optional file caching, live statistics, and the `opcache.*` directive matrix
- [Magic Constants](php/magic-constants.md) — `__DIR__`, `__FILE__`, `__LINE__`, `__FUNCTION__`, `__CLASS__`, `__METHOD__`, `__NAMESPACE__`, `__TRAIT__`
- [Fibers](php/fibers.md) — cooperative coroutines (PHP 8.1+ Fiber): start, suspend, resume, FiberError
- [Generators](php/generators.md) — `yield`, `yield from`, `Generator::send` / `throw` / `getReturn`, stackful coroutine codegen
- [PostgreSQL](php/pgsql.md) - procedural queries, parameter binding, results and the managed libpq client
- [PDO (Databases)](php/pdo.md) — PDO connections, prepared statements, fetch modes, transactions, and PDOException for SQLite, PostgreSQL, and MySQL/MariaDB drivers
- [mysqli (MySQL / MariaDB)](php/mysqli.md): connections, TLS, streamed and buffered results, reference-bound prepared statements, asynchronous queries, statistics, and the documented differences from mysqlnd
- [Date and Time](php/datetime.md) — `DateTime`, `DateTimeImmutable`, `DateTimeZone`, `DateInterval`: construct, format, setters, `add`/`sub`, `diff`
- [Intl (ICU)](php/intl.md) — the managed ICU-backed `ext/intl` surface: locale, normalizer, grapheme, date/number/message formatting, collation, timezone, calendar, and the Intl class family
- [Calendar](php/calendar.md) — `ext/calendar`: Julian Day conversions for the Gregorian, Julian, French Republican and Jewish calendars, Easter, day/month names, `cal_*` dispatch
- [Images](php/image.md) — GD image creation, I/O, color, drawing, text, transforms/filters, Exif/IPTC metadata, the Imagick (`Imagick`/`ImagickDraw`/`ImagickPixel`/`ImagickPixelIterator`/`ImagickKernel`) and Gmagick (`Gmagick`/`GmagickDraw`/`GmagickPixel`) object APIs, and Cairo 2D vector drawing (`CairoImageSurface`/`CairoContext`/`CairoMatrix`/patterns/gradients), plus `getimagesize`/`image_type_to_*`, backed by a pure-Rust codec/raster bridge (no system GD/ImageMagick/GraphicsMagick/cairo/libpng/libjpeg/libexif)
- [cURL](php/curl.md) covers easy, multi, and share handles, `CURLFile` and `CURLStringFile` uploads, seven easy-handle callbacks, and compiled HTTP/2 push callbacks. It lists the protocols and options supported by the pinned libcurl 8.21.0 build with OpenSSL 3.5.8 and native Apple SecTrust verification on iOS.
- [DOM HTML (Termwind subset)](php/dom-html.md) — `DOMDocument::loadHTML()` and the node walk Termwind's `HtmlRenderer` needs; not full PHP DOM (see PR #654)

## Beyond PHP

Compiler-specific extensions that go beyond standard PHP. These features have no PHP equivalent and exist to enable use cases PHP was never designed for.

- [LFC Source Files](beyond-php/lfc-source-files.md) — tagless source, mixed PHP/LFC projects, and per-file strict-mode behavior
- [Pointers](beyond-php/pointers.md) — ptr(), ptr_get(), ptr_set(), pointer arithmetic, typed casting
- [Buffers](beyond-php/buffers.md) — buffer&lt;T&gt; for fixed-size contiguous arrays, hot-path data
- [Generics](beyond-php/generics.md) — array&lt;T&gt; pins an element type, and function f&lt;T&gt;(), class Box&lt;T&gt; and interface Repository&lt;T&gt; each monomorphize per type argument; all keep register-width storage instead of collapsing to boxed mixed
- [Packed Classes](beyond-php/packed-classes.md) — flat POD records with compile-time field offsets
- [FFI & Extern](beyond-php/extern.md) — calling C libraries, extern functions/globals/classes, callbacks
- [Conditional Compilation](beyond-php/ifdef.md) — ifdef blocks, compile-time feature flags, CLI flags
- [Shared Libraries (cdylib)](beyond-php/cdylib.md) — --emit cdylib, #[Export] C-ABI functions, dlopen lifecycle
- [PHP extensions](beyond-php/phpext.md): real PHP 8.5 modules, copied values and NTS/ZTS request isolation
- [Web Server (--web)](beyond-php/web.md) — compile a PHP file into a standalone HTTP server with worker, pool, or per-request process isolation
- [Persistent Web Applications](beyond-php/web-application.md): bootstrap a typed application once per worker and prepare fresh HTTP requests
- [Edge Deployment](beyond-php/web-edge.md) — run a `--web` origin behind Caddy, nginx, HAProxy, Traefik, Apache, Ferron, or a cloud load balancer: TLS, static assets, trusted proxies, systemd, and containers
- [Testing](beyond-php/testing.md) — the native test runtime: `Elephc\Testing\TestCase`, the PHPUnit-compatible assertion subset, the `Runner` report and exit code, and the `PHPUnit\Framework\TestCase` alias
- [Hosting PHP Extensions](beyond-php/php-extensions.md) — `elephc extension add` builds a real PECL/PIE or in-house C extension from source and links it, functions and classes included, on Elephc's own Rust implementation of the extension API
- [zval Bridge](beyond-php/zval-bridge.md) — zval_pack/unpack/type/free convert elephc values to/from PHP zval structs
- [Transaction monitoring](beyond-php/apm.md) - `--apm` counts every `--web` request per route from startup, and every run of a script launched through `monitor`; `elephc monitor --apm` shows throughput, latency percentiles and error rates as a table, live terminal trends and histograms, a daily on-disk history, and a Transactions view on the monitor page next to the profile, with Prometheus `/metrics`
- [Profiling](beyond-php/profiling.md) - PHP-level profiling with one command in every environment: a launched program reports exact wall time, allocations, retained objects, database and outgoing-network wait, SQL queries, network operations and calls; a running service is sampled by default and exact only for a requested completed request. Includes per-`--web`-route tags, `elephc.toml` performance budgets, automatic curl trace propagation, W3C distributed traces, and a self-contained interactive call-graph page

## Compiler Internals

How elephc works under the hood — from lexing to code generation and runtime structure.

- [What is a Compiler?](internals/what-is-a-compiler.md) — the big picture of compilation
- [The Pipeline](internals/how-elephc-works.md) — from `<?php` to running binary
- [The Lexer](internals/the-lexer.md) — raw text to tokens
- [The Parser](internals/the-parser.md) — tokens to AST with Pratt parsing
- [The Type Checker](internals/the-type-checker.md) — compile-time type inference and validation
- [The Optimizer](internals/the-optimizer.md) — constant folding, constant propagation, purity / may-throw reasoning, control-flow pruning, normalization, and dead-code elimination on the AST
- [The Code Generator](internals/the-codegen.md) — checked AST to EIR, then target assembly
- [The EIR Design](internals/the-ir.md) — PHP-shaped intermediate representation used by codegen and `--emit-ir`
- [The Runtime](internals/the-runtime.md) — hand-written assembly routines
- [Eval Runtime Architecture](internals/eval-runtime.md) covers Magician's execution engine, literal AOT planning, scope synchronization, and the native bridge ABI.
- [Memory Model](internals/memory-model.md) — stack frames, heap, reference counting
- [Architecture](internals/architecture.md) — module map, calling conventions
- [ARM64 Assembly](internals/arm64-assembly.md) — introduction to ARM64
- [ARM64 Instructions](internals/arm64-instructions.md) — instruction reference
- [Profiling internals](internals/profiling.md) — how the sampler and the exact instrumentation measure a program, and why
- [Transaction monitoring internals](internals/apm.md) — how transaction monitoring counts, stores and serves what it measures, and why

For compile-time instrumentation and debug artifacts, the CLI also supports `--timings` to print per-phase compiler timings, including the optimizer phases, and `--source-map` to emit a sidecar `.map` file next to generated assembly.

## Implementation specifications

- [PHP Session Support](specs/session-support.md): lifecycle, storage, locking and version-dependent behavior of the implemented web session subsystem.
