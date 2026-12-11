<p align="center">
  <img src="assets/logo-mark.png" alt="elephc logo" width="130">
</p>

<h1 align="center">Elephc</h1>

<p align="center">
  <sub><strong>Pronounced</strong> <em>el-ef-see</em> — just spell out &ldquo;LFC&rdquo;.</sub>
</p>

<p align="center">
  <em>Write PHP. Ship a native binary.</em>
</p>

<p align="center">
  <a href="https://github.com/illegalstudio/elephc/stargazers"><img src="https://img.shields.io/github/stars/illegalstudio/elephc?style=flat-square&logo=github&logoColor=white&label=stars&color=FF7A1A" alt="Stars"></a>
  <a href="https://github.com/illegalstudio/elephc/releases"><img src="https://img.shields.io/github/downloads/illegalstudio/elephc/total?style=flat-square&logo=github&logoColor=white&label=downloads&color=FF7A1A" alt="Downloads"></a>
  <a href="https://github.com/illegalstudio/elephc"><img src=".github/traffic/clones-badge.svg" alt="Unique Cloners"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/illegalstudio/elephc?style=flat-square&color=FF7A1A" alt="License: MIT"></a>
  <a href="https://x.com/nahime0"><img src="https://img.shields.io/badge/Follow-%40nahime0-FF7A1A?style=flat-square&logo=x&logoColor=white" alt="Follow @nahime0 on X"></a>
</p>

<p align="center">
  <strong>5 compile targets &middot; 3 release hosts &middot; no Zend Engine &middot; no external PHP runtime</strong>
</p>

<p align="center">
  A PHP-to-native compiler that takes a subset of PHP and compiles it directly to native assembly. Standalone executables and compiler release archives target <strong>macOS ARM64</strong>, <strong>Linux ARM64</strong>, and <strong>Linux x86_64</strong>. A macOS host also cross-compiles libraries for <strong>iOS ARM64</strong> devices and the <strong>iOS ARM64 Simulator</strong>. <strong>Magician</strong>, Elephc's embedded PHP interpreter, powers the REPL and runs PHP fragments that need runtime evaluation.
</p>

<p align="center">
  <a href="https://elephc.dev"><strong>Official Website</strong></a>
</p>

---

PHP file information is available through `finfo`, the six fileinfo functions and
all eleven `FILEINFO_*` constants. Run `elephc native add libmagic` in the project;
use `--with-fileinfo` for opaque dynamic eval. See [fileinfo](docs/php/fileinfo.md).

FTP and explicit FTPS clients are available through all 36 `ftp_*` functions, the
`FTP\Connection` class and the eleven `FTP_*` constants, with no native package to
install; use `--with-ftp` for opaque dynamic eval. See [FTP](docs/php/ftp.md).

Interactive line editing is available through all 13 `readline*` functions and the
`READLINE_LIB` constant: emacs key bindings, history files, completion callbacks and
the callback interface, with no native package to install; use `--with-readline` for
opaque dynamic eval. See [Readline](docs/php/readline.md).

PHP archive handling is available through `ZipArchive` and the deprecated
`zip_*` API, backed by libzip 1.11.4 from the managed native catalog with AES
encryption, extraction, comments, mtimes, external attributes, and glob/pattern
adds. Run `elephc native add libzip` in the project; use `--with-zip` for opaque
dynamic eval. See [Zip](docs/php/zip.md).

## Support the project

elephc is built and maintained independently. You can support the project by either:

- 🐦 **[Following me on X (@nahime0)](https://x.com/nahime0)** for updates, new features, and behind-the-scenes development.
- ⭐ **[Starring the repo](https://github.com/illegalstudio/elephc/stargazers)** — it helps others discover it and keeps the project going.
- 💜 **[Sponsoring on GitHub](https://github.com/sponsors/nahime0)** — every contribution, big or small, makes a real difference.

## Core Contributors

<p>
  <a href="https://github.com/nahime0"><img src="https://github.com/nahime0.png" width="40" alt="Vincenzo Petrucci"></a>
  &nbsp;<a href="https://github.com/nahime0"><b>Vincenzo Petrucci</b></a>
</p>

<p>
  <a href="https://github.com/Guikingone"><img src="https://github.com/Guikingone.png" width="40" alt="Guillaume Loulier"></a>
  &nbsp;<a href="https://github.com/Guikingone"><b>Guillaume Loulier</b></a>
</p>

## An async HTTP server in PHP

An asynchronous HTTP/1.1 server — a non-blocking `poll()` event loop, one Fiber per connection, raw TCP sockets through `extern` FFI, plus an HTTP parser and a router — written entirely in PHP and compiled to a single native binary. No interpreter, no PHP-FPM, no Nginx.

<img src="showcases/http-server/ab100.png" alt="elephc HTTP server — ApacheBench latency" width="600">

See [showcases/http-server/](showcases/http-server/) for full source and build instructions.

## DOOM rendered in PHP

An independently maintained showcase: the shareware episode of DOOM played from the original `DOOM1.WAD`, entirely in PHP compiled to a native binary. A BSP column renderer draws DOOM's own 320x200 frame with textured walls, floors and sky, sprites and sector lighting, and the game runs doors, lifts, switches, pickups and the status bar at 35 tics per second.

https://github.com/user-attachments/assets/ddc1e089-2c38-422c-b3e3-6a8d6b7623da

[Download the walkthrough (MP4)](https://raw.githubusercontent.com/getelephc/static/main/assets/doom/v0.1.3/doom-walk.mp4).

See [getelephc/doom](https://github.com/getelephc/doom) for full source, tests and build instructions. The game is developed in its own repository.

## Benchmarks

CI measures native execution against equivalent C and PHP fixtures, plus
Magician eval and buffer/array workloads. PHP runs with OPcache and the tracing
JIT enabled. The nightly statistics workflow keeps
the histories and graphs current. Times exclude compilation and linking.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="benchmark/assets/native-dark.svg">
  <img src="benchmark/assets/native-light.svg" alt="Native benchmark execution medians and recent trends" width="1000">
</picture>

See [benchmark/](benchmark/README.md) for every suite, generated reports,
measurement methodology, and the interactive dashboard. Shared CI runner
timings are useful for trends.

## Why

My first "serious programming" book was *PHP 4 and MySQL*. After years of experimenting with code, that book turned my passion into a profession. I've worked with many languages over the past 20 years, but PHP is the one that has most consistently put food on the table.

PHP has a simple, approachable, and elegant syntax. Millions of developers worldwide already know it well. That makes it an ideal bridge to bring web developers closer to lower-level programming — systems work, native binaries, understanding what happens under the hood — without forcing them to learn an entirely new language first.

One thing I always missed about PHP was the ability to produce optimized, fast native binaries. While everyone else is busy building the next Facebook, I thought I could try to fill that gap and write a compiler for PHP.

Of course, PHP has its limits when it comes to performance-critical or systems-level work. That's why elephc introduces compiler extensions like `packed class` for flat POD records, `buffer<T>` for contiguous typed arrays, `ptr` for raw memory access, and `extern` for FFI — constructs that give PHP developers the tools they need without abandoning the language they already know.

It's not perfect, but **it works** — and it has grown into a genuinely capable PHP compiler. It also happens to be a great way to understand **how a compiler works** and how assembly language operates under the hood.

I made the project as modular as possible. Every function has its own codegen file, and each one is **commented line by line**, so you can see exactly how a high-level construct gets translated into its low-level equivalent.

## What you can expect

You can write PHP using the constructs documented in the [docs](docs/). Classes with single inheritance, interfaces, `instanceof`, nullsafe access (`?->`), abstract classes, final classes, methods and typed/static properties, PHP-style static property redeclarations, constructor property promotion, traits, constructors, instance/static methods, case-insensitive PHP symbol lookup for functions/classes/methods, `self::` / `parent::` / `static::` with late static binding, `readonly` properties and classes, enums, PHP 8 attributes on declarations, named arguments, first-class callables, typed function and method parameters and returns, `try` / `catch` / `finally` / `throw`, visibility modifiers, union and nullable types, copy-on-write arrays, associative arrays with PHP insertion order and integer/numeric-string key normalization, array union with `+`, closures, generator functions and generator closures with `yield` / `yield from`, namespaces, includes, compile-time Composer/SPL autoloading, class/introspection helpers, `PDO` database access (`PDO` / `PDOStatement` / `PDOException`) with SQLite, PostgreSQL, MySQL/MariaDB, and optional DBLIB, Firebird, ODBC, Informix, IBM, SQLSRV, and Oracle drivers, image creation and manipulation (GD raster I/O, drawing, transforms/filters, Exif/IPTC metadata, and the `Imagick`/`Gmagick`/Cairo object APIs) on a pure-Rust codec/raster bridge, and PHP 8.1-style `Fiber` coroutines on the three executable/release hosts: macOS ARM64, Linux ARM64, and Linux x86_64. The iOS compile targets are library-only and do not run Fibers.

The standard-library surface also includes immutable [`BcMath\Number`](docs/php/bcmath.md)
decimal arithmetic and operators, [`WeakReference` and `WeakMap`](docs/php/core-symbols.md)
for caches that do not retain their keys, and a small
[DOM HTML fragment walker](docs/php/dom-html.md) for Termwind-style rendering.
The DOM surface is an HTML-only subset with explicit limits.

For performance-oriented code, elephc exposes compiler extensions beyond standard PHP — see the Why section above.

Then compile and run:

```bash
elephc build myfile.php
./myfile
```

elephc also accepts tagless `.lfc` source. The whole file is code, so it has no
`<?php` / `?>` tags and never emits plain text implicitly:

```text
echo "Hello from LFC!\n";
```

```bash
elephc build hello.lfc
./hello
```

LFC files always expose elephc extensions. In mixed projects, `--php-only`
still audits every physical `.php` file while included or autoloaded `.lfc`
files keep their extension-enabled profile. See
[LFC source files](docs/beyond-php/lfc-source-files.md).

Compiled programs profile at the PHP level, with **one command that does not
change with the environment**. Build with `--instrument` and `elephc
monitor` reads the binary you ran, or the service already serving traffic at
`https://host:9411`.

A program you *launch* is measured from inside: exact wall time, allocations,
retained objects, database wait, SQL queries, outgoing network operations and
network wait, plus call counts, rooted at `{main}`, so an N+1 is a certainty
rather than a suspicion. Curl requests also propagate the active W3C
`traceparent` unless user code supplied one. File I/O is not yet counted or
timed. A service you *connect to* answers from its sample ring by
default — sampled CPU-time shares, sampled allocation attribution and route
tags, with no blocked wall time or query/wait summary in a combined monitoring
build — and `elephc monitor
<addr> --exact` returns the measured per-function table for one completed request,
which is the same kind of answer a laptop run gives. A `--web` service also
answers a signed `X-Elephc-Query` header, which measures that one request exactly
and leaves the rest untouched. The capability
is dormant until asked, and asking takes the build key — a control channel for a
program you launch, a mutual handshake for one you connect to, a signed
`X-Elephc-Query` header for a single production request. A project's performance
budget lives in a `.elephc` file and fails the build when it is exceeded, and
every profile carries a W3C Trace Context identity, so it joins whatever
distributed trace its caller already belongs to. A service started with `--apm`
also counts every request per route, and `elephc apm <addr>` turns
those counters into rates, latency percentiles, error shares and queries per
request, with the service's CPU and memory, live, stored and charted; a consumer's
messages, a library's export calls and any method named with `--apm-transaction`
are transactions too, sent to a collector by builds made with `--apm`
([Transaction monitoring](docs/beyond-php/apm.md)). See
[Profiling](docs/beyond-php/profiling.md).

The compiler is experimental and evolving. Not everything PHP supports is implemented, and you will find bugs. But as the DOOM showcase demonstrates, you can build real, non-trivial programs with it today.

If you want to contribute, you're welcome. Mi casa es tu casa.

## Magician, the runtime PHP interpreter

Magician runs PHP source supplied at runtime through `eval()` and powers the
stateful `elephc repl`. The compiler statically links Magician when an `eval()`
call needs it. Eligible literal fragments compile to native code without pulling
in the interpreter.

Evaluated code can work with the caller's variables, call native functions and
methods, and define functions, classes and constants at runtime. The
[`eval()` reference](docs/php/eval.md) documents the supported PHP subset,
available builtins and compatibility limits. Start with the
[interactive REPL](docs/compiling/repl.md) or try the runnable examples for
[evaluation](examples/eval/), [globals](examples/eval-globals/),
[throwing an eval-defined exception](examples/eval-throw/) and
[optional regex support](examples/eval_regex/).

## Learn how a compiler works

elephc is designed to be read. The code generation and runtime layers are heavily annotated, so you can see what each lowering step and emitted instruction is doing — from stack frame setup to syscall invocation, from integer-to-string conversion to array memory layout. If you've ever wondered what happens between `echo "hello"` and the CPU executing it, follow the code from `src/codegen/` and read the comments. **No prior assembly knowledge required.**

## How elephc is different

There are several ways to make PHP easier to distribute or faster to run: bundling a PHP runtime into one executable, encrypting bytecode, running through the Zend VM with JIT, or compiling selected hot paths while falling back to opcodes for dynamic code.

elephc takes a narrower but cleaner route: it is a from-scratch compiler for a static subset of PHP. It parses PHP source, type-checks it, lowers it to target-specific assembly, assembles and links it into a native executable, and ships only the runtime routines needed by the generated program. Ordinary supported constructs are native code.

That tradeoff is intentional:

- **Less long-tail compatibility** than a VM-backed PHP implementation.
- **More mechanical transparency**: readable assembly output, source maps, line-by-line commented codegen, and a documented memory model.
- **Standalone executables** ship with their runtime helpers, including Magician when needed, and run without an installed PHP interpreter or Zend Engine.
- **Native-oriented extensions**: `extern`, `ptr`, `buffer<T>`, and `packed class` let PHP-shaped code cross into systems, FFI, game, and performance-sensitive workloads.

That does not mean elephc has to live outside the existing PHP ecosystem. The CLI produces standalone executables, shared libraries (`--emit cdylib`), static libraries (`--emit staticlib`; `--emit lib` is an alias), and PHP 8.5 extensions (`--emit phpext`). That opens a practical middle path: keep a framework such as WordPress, Laravel, or Symfony running on PHP, then compile static, performance-sensitive modules into native libraries or PHP extensions.

So elephc is not a drop-in replacement for an entire dynamic framework today. The longer-term goal is more useful: make it possible to move the parts of PHP code that are static enough to compile into inspectable native code, while the rest of the application can stay in ordinary PHP.

## Requirements

- Rust toolchain (`cargo`) only when building elephc from source
- A native assembler and linker for your host/target
- On macOS: Xcode Command Line Tools (`xcode-select --install`)
- On Linux: a standard native toolchain (`as`, `ld`, libc development files)
- To install curated native packages: a POSIX shell, Make, target `cc`, `ar`, and `ranlib`

Native packages such as PCRE2 are built from Elephc's pinned catalog; a system
PCRE2 package is not a production prerequisite.

## Install

### elvm (recommended)

[`elvm`](https://github.com/getelephc/elvm) installs elephc versions side by
side and selects the right compiler through a project or global version. Install
the version manager first:

```bash
curl -fsSL https://get.elephc.dev | sh
```

The installer prompts to add `~/.elvm/bin` to your `PATH`; start a new shell
after accepting. It installs `elvm` itself, not a compiler version. Install the
latest elephc release and make it the default with:

```bash
elvm install latest
elvm use latest --global
elvm current
```

To pin a project to a specific compiler, install that version and select it in
the project directory:

```bash
elvm install 0.26.5
elvm use 0.26.5
```

The second command writes `.elephc-version`. Commit that file so contributors
and CI can install the same compiler with `elvm install`. See the
[installation guide](docs/getting-started/installation.md) for version
selection and troubleshooting.

### Homebrew (alternative, macOS)

```bash
brew install illegalstudio/tap/elephc
```

### mise (alternative)

```bash
mise use -g github:illegalstudio/elephc@latest
```

See the [installation guide](docs/getting-started/installation.md#mise-alternative)
for per-project pinning with `mise.toml`.

### Nightly builds

`main` is built nightly and published as a pre-release under the rolling
[`nightly`](https://github.com/illegalstudio/elephc/releases/tag/nightly) tag.
Each successful build also receives an immutable `nightly-YYYYMMDD` tag, with
numbered suffixes for same-day rebuilds and retention of the 14 newest dated
builds. Nightlies are unsupported; see the
[installation guide](docs/getting-started/installation.md#nightly-builds-unsupported).

### From source (alternative)

```bash
git clone https://github.com/illegalstudio/elephc.git
cd elephc
cargo build --release
```

The binary is at `./target/release/elephc`.

### Manual download (alternative)

Pre-built compiler binaries are available on the [Releases](https://github.com/illegalstudio/elephc/releases) page. Every release ships per-host-platform tarballs — `elephc-<version>-aarch64-apple-darwin.tar.gz`, `elephc-<version>-x86_64-unknown-linux-gnu.tar.gz`, and `elephc-<version>-aarch64-unknown-linux-gnu.tar.gz` — each bundling the compiler and its bridge staticlibs; the Linux builds target glibc 2.35 or newer. These archives describe where the compiler runs, not its output target matrix: iOS libraries are cross-compiled from the macOS host. If macOS blocks the binary, run:

```bash
xattr -cr elephc
```

## Usage

> **Important:** elephc lowers every build through the EIR pipeline and the
> target-aware assembly emitter.

```bash
# Show the command summary, or the full reference for one command
elephc
elephc help build

# Control presentation explicitly (Ember palette by default on a terminal)
elephc build --color=always app.php
NO_COLOR=1 elephc build --ascii app.php

# Inspect the optional capabilities this binary can link
elephc capabilities

# Compile tagged PHP or tagless LFC source to a native binary
elephc build hello.php
./hello
elephc build hello.lfc

# Build and run immediately, forwarding arguments after `--`
elephc run hello.php -- --verbose

# Inspect the toolchain/project, or create the project manifest
elephc doctor
elephc init

# Download and cache the bridge libraries of another target for this release
elephc bridges fetch --target ios-arm64

# Write the final artifact somewhere else, or inspect an intermediate stage
elephc build -o build/hello hello.php
elephc build --emit ir hello.php

# Start the Magician-powered PHP REPL with multiline input and cached startup
elephc repl
elephc repl --php-version 8.4 --no-history

# Compile the test suite under tests/ to a native binary and run it
elephc test
elephc test tests/Unit --filter CounterTest --php-only
elephc test --junit report.xml --timeout 30

# Print the compiler version
elephc --version
elephc -V

# Custom heap size (default: 128 MB)
elephc build --heap-size=16777216 heavy.php

# Lower the runtime memory ceiling (PHP's memory_limit)
elephc build --ini memory_limit=8M app.php

# Enable runtime heap verification while debugging ownership issues
elephc build --heap-debug heavy.php

# Print allocation/free counters to stderr while debugging GC behavior
elephc build --gc-stats heavy.php

# Profile a program at the PHP level: bar table on stdout (runtime helper time
# translated to causes like heap allocation or Mixed cell boxing), Speedscope
# profile on disk, inlined calls recovered as virtual frames (macOS)
elephc monitor hot.php

# Top-style live view of a running program and its worker children. Reads the
# process from the outside, so build it with --keep-symbols and allow tracing
elephc monitor --attach <pid> --live

# Embed the profiling capability (dormant until asked); the .key sidecar it
# writes lets `elephc monitor <host:port>` profile the service in production
elephc build --instrument app.php
elephc build --instrument='App\Hot::*,{main}' app.php

# Transaction monitoring: a service started with --apm counts every request
# per route; the `apm` command reads the table, keeps a history and serves the
# monitor page with its Transactions view
elephc build --web --instrument shop.php
ELEPHC_PROBE_ADDR=127.0.0.1:9411 ./shop --listen 0.0.0.0:8080 --apm
elephc apm 127.0.0.1:9411 --key shop.key --store /var/lib/shop-apm --serve 127.0.0.1:9000

# Record each run of a script as a transaction in the same history
elephc apm bin/console --store /var/lib/shop-apm -- app:import --force

# Empty a running service's route table (the monitor page has the same action)
elephc apm 127.0.0.1:9411 --reset-routes --key shop.key

# Beyond HTTP: a consumer counts each Messenger message, a named method counts
# each call, a library counts each call its host makes into an export; built
# with --apm, they send their counters to a listening collector
elephc build --apm --apm-collector 10.0.0.5:9412 \
    --apm-transaction 'App\Jobs\Importer::importBatch' bin/console.php
elephc build --emit staticlib --target ios-arm64 --apm --apm-collector 192.168.1.20:9412 Renderer.php
elephc monitor --apm --listen 0.0.0.0:9412 --key console.key --store /var/lib/shop-apm

# Correlate the per-request logs of several services into distributed traces
elephc trace stitch api.log worker.log --html trace.html

# Embed exact per-function call counters (printed to stderr at exit)
elephc build --counters app.php

# Enable compile-time feature branches
elephc build --define DEBUG app.php

# Reject elephc extensions in every physical PHP file (.lfc stays extension-enabled)
elephc build --php-only app.php

# Enable every strict semantic guarantee
elephc build --strict app.php

# Keep the other strict rules while allowing implicit string conversion
elephc build --strict --no-strict-strings app.php

# Make an incompatible local retype a compile error instead of a warning
elephc build --strict-locals app.php

# Check ordinary variable and property reads for initialized storage
elephc build --strict-initialization app.php

# Throw on missing array keys or out-of-range string reads
elephc build --strict-indexing app.php

# Print per-phase compiler timings
elephc build --timings hello.php

# Emit assembly and a simple source-map sidecar
elephc build --emit-asm --source-map hello.php

# Run the front-end checks without writing assembly or a binary
elephc build --check hello.php

# Fall back to stack-only value placement (default is linear-scan registers)
elephc build --regalloc=stack hot.php

# Disable the EIR optimization passes (identity folding, peepholes, dead instruction elimination, …) for A/B comparison
elephc build --no-ir-opt hot.php

# Link extra native libraries or frameworks for FFI
elephc build app.php -l sqlite3 -L /opt/homebrew/lib --framework Cocoa

# List optional capabilities, then force-enable two bridges
elephc --print-capabilities
elephc build app.php --with pdo,crypto
# The one-capability spelling is equivalent
elephc build app.php --with-pdo --with-crypto
# Force-inject the mysqli surface (links the shared elephc_pdo bridge, without the PDO classes)
elephc build app.php --with-mysqli
# --with-eval force-links Magician; normal eval use is detected automatically
elephc build app.php --with-eval

# Build a shared library exporting #[Export] functions instead of an executable
elephc build --emit cdylib module.php

# Build a module loaded by real PHP 8.5, using its matching development SDK
ELEPHC_PHPEXT_PHP_CONFIG=/path/to/php-config elephc build --emit phpext --heap-size=1048576 module.php
php -n -d extension=./module.so app.php
# Export a global constant too; #[Export] final classes expose their public PHP surface
elephc build --emit phpext --export-constant='Demo\VERSION' module.php

# Pin the PHP compatibility profile and suppress progress lines
elephc build --php-version 8.3 --quiet app.php

# Declare, lock, and install the managed PCRE2 package for a regex project
elephc native add pcre2
elephc build regex.php
# Dynamic eval source needs the explicit regex capability
elephc build --with-regex eval_regex.php

# Reproduce committed native state in CI (add --offline when already cached)
elephc native install --locked

# Explicit target selection
# Supported targets today: macos-aarch64, ios-arm64, ios-sim-arm64,
# linux-aarch64, linux-x86_64
elephc build --target ios-arm64 --emit staticlib module.php
elephc build --target ios-sim-arm64 --emit staticlib module.php
elephc build --target linux-aarch64 hello.php
elephc build --target linux-x86_64 hello.php

# Compile a standalone prefork HTTP server binary
elephc build --web app.php                          # fastest; trusted application code
elephc build --web --web-isolation=pool app.php     # crash containment + concurrent handlers
elephc build --web --web-isolation=request app.php  # discard all native state after each request
elephc build --web --web-lifecycle=application bootstrap.php # retain one application per worker
./app --listen 127.0.0.1:8080
./app --listen 0.0.0.0:8080 --workers 4
./app --listen unix:/run/elephc/app.sock  # no TCP port; front it with a proxy
# Add --trusted-proxy unix when the edge overwrites client Forwarded / X-Forwarded-*.
# Edge deployment examples (Caddy, nginx, HAProxy, Traefik, Apache, Ferron):
# docs/beyond-php/web-edge.md

# Bound what one request may cost: bytes, and the time it may take to send them.
# Both apply in every isolation mode. `--body-read-timeout 0` removes the deadline
# everywhere; `--max-body-size 0` removes the cap only in the default worker
# isolation, since `pool` and `request` still refuse a body over the 64 MiB the
# broker protocol carries to the handler process.
./app --listen 0.0.0.0:8080 --max-body-size 1048576 --body-read-timeout 10
```

Project INI defaults can live in the nearest `elephc.toml` above the entry file:

```toml
[ini]
"opcache.enable_cli" = true
"opcache.file_update_protection" = 0
```

Each entry uses the same directive handling as `--ini KEY=VALUE`; command-line
values override project defaults. See the [INI reference](docs/compiling/cli-reference.md#in-the-project-file).

For the smallest regex first run:

```bash
cd examples/hello-preg
elephc native add pcre2
elephc build main.php
./main
```

`elephc native` manages a small, runtime/builtin-oriented catalog of verified C
sources: PCRE2 10.47, zlib 1.3.2, OpenSSL 3.5.8, nghttp2 1.70.0, libssh2 1.11.1,
curl 8.21.0, Oniguruma 6.9.10, libxml2 2.15.3, libtidy 5.8.0, GMP 6.3.0,
libmagic 5.46, the libcrypto-only `openssl-crypto` 3.6.4, libsodium 1.0.22,
ICU 78.3, bzip2 1.0.8, XZ Utils 5.8.1, libzip 1.11.4, and libpq 18.7. Adding
curl declares and links its complete
pinned dependency closure. This is intentionally **not** the mechanism used for
Composer packages, Rust bridge crates, compilers/SDKs, or arbitrary FFI
libraries:

| Need | Mechanism |
|---|---|
| Curated runtime/builtin C package | `elephc native` + `elephc.toml`/`elephc.lock` |
| PHP source dependency | Composer + Elephc's compile-time autoloader |
| Optional Rust implementation | Auto-detected bridge or `--with-<crate>` |
| Compiler, SDK, Make, cross tools | Install and configure the toolchain yourself |

The DOOM and SDL examples are user FFI workflows; SDL is **not** installed,
locked, or satisfied by `elephc native`; they use `extern` plus
`--link`/`--link-path`/`--framework`. Ordinary compilation never downloads or
builds a native package. See [Native
dependencies](docs/compiling/native-dependencies.md).

Or via cargo:

```bash
cargo run -- build hello.php
./hello
```

## Showcases

| Showcase | Description |
|---|---|
| [HTTP server](showcases/http-server/) | Async HTTP/1.1 server with a non-blocking `poll()` event loop, one `Fiber` per connection, POSIX sockets via `extern` FFI, `ptr` buffers, HTTP parser and router |
| [DOOM](https://github.com/getelephc/doom) | DOOM's shareware episode from the original WAD: BSP column renderer, textures, sprites, lighting, doors and lifts, status bar; SDL2 FFI, `packed class` map records, `buffer<T>` storage |
| [SDL framebuffer](examples/sdl_framebuffer/) | Pixel-level rendering with SDL2 via FFI |
| [SDL audio](examples/sdl_audio/) | Audio playback with SDL2 via FFI |
| [Hot-path buffers](examples/hot-path/) | `packed class` + `buffer<T>` for performance-critical data |
| [FFI memory](examples/ffi-memory/) | Raw C memory patterns with `malloc`, `free`, `memcpy` via FFI |
| [FFI callbacks](examples/ffi-callbacks/) | PHP closures called from C through libffi-backed function pointers (`qsort`) |

## FFI

elephc can call native C functions directly through `extern` declarations.

```php
<?php
extern function atoi(string $s): i32;
extern function signal(i32 $sig, callable $handler): ptr;
extern function raise(i32 $sig): i32;
extern global ptr $environ;

function on_signal($sig) {
    echo "signal = " . $sig . "\n";
}

echo atoi("999") . "\n";
echo ptr_is_null($environ) ? "missing\n" : "ok\n";
signal(15, "on_signal");
raise(15);
```

Notes:

- The compiler's `extern` surface is separate from PHP's runtime `ext/ffi`
  surface (`FFI::cdef`, `FFI::load`, `FFI\CData`, callbacks), documented in
  [docs/php/ffi.md](docs/php/ffi.md).
- `extern function`, `extern "lib" { ... }`, `extern global`, and `extern class` are supported.
- `string` arguments are copied to temporary null-terminated C strings for the duration of the native call.
- `string` return values are copied back into owned elephc strings.
- `?string` parameters and returns map PHP `null` to a NULL `char*` and back, for C APIs such as `SDL_CreateRenderer(window, NULL)` or `getenv()`.
- `callable` parameters pass a user-defined elephc function by string name, for example `"on_signal"`.
- Callback functions must stay C-compatible: use `int`, `float`, `bool`, `ptr`, or `void`-shaped values. String callbacks are not supported yet.
- Raw C memory patterns are supported through ordinary extern declarations such as `malloc`, `free`, `memcpy`, and `memset`.
- Pointer helpers include sized buffer access (`ptr_read8`/`ptr_read16`/`ptr_read32`, `ptr_write8`/`ptr_write16`/`ptr_write32`, `ptr_read_string`/`ptr_write_string`) in addition to `ptr_get` / `ptr_set`.

## What it compiles

elephc supports a growing subset of PHP and aims to match PHP behavior for the language features it implements.

```php
<?php
$pi = M_PI;
echo "Pi is approximately " . number_format($pi, 5) . "\n";
echo "2 ** 10 = " . (2 ** 10) . "\n";
echo "10 / 3 = " . (10 / 3) . "\n";
echo "Type: " . gettype($pi) . "\n";

$x = (int)$pi;
echo "Truncated: " . $x . "\n";

if ($x === 3) {
    echo "Correct!\n";
}
```

### Supported types

elephc covers PHP's scalar, compound, and special types, plus compiler-specific types like `pointer`, `buffer<T>`, and `packed class`.

<details>
<summary>Show the full type table</summary>

| Type | Example |
|---|---|
| `int` | `42`, `-7`, `0xFF`, `0755`, `0o755`, `0b1010`, `1_000_000`, `PHP_INT_MAX` |
| `float` | `3.14`, `.5`, `1e-5`, `1_000.5`, `1e1_0`, `INF`, `NAN` |
| `string` | `"hello\n"`, `'raw'` |
| `bool` | `true`, `false` |
| `null` | `null` |
| `void` | `function log_it(): void { echo "ok"; }` |
| `never` | `function fail(): never { throw new Exception("boom"); }` |
| `mixed` | `mixed $x = 42;`, `function show(mixed $x): string { ... }` |
| `iterable` | `function walk(iterable $items): iterable { ... }` (PHP `array \| Traversable` pseudo-type; accepts indexed arrays, associative arrays, `Iterator`, and `IteratorAggregate`) |
| `resource` | Successful `$f = fopen("file.txt", "r")`, `STDIN`, `STDOUT`, `STDERR` |
| `callable` | `function apply(callable $fn): int { return $fn(); }` |
| `array` | `[1, 2, 3]`, `["key" => "value"]`, `[[1,2],[3,4]]` (indexed, associative, multi-dimensional, copy-on-write, union with `+`) |
| `object` | `new Foo()`, `$user->name` |
| `pointer` | `ptr($x)`, `ptr_null()`, `ptr_cast<int>($p)` |
| `enum` | `enum Color: int { case Red = 1; }`, `Color::Red->value`, `Color::from(1)` |
| `int\|string` | `int\|string $x = 42;`, `function show(int\|string $x): string { ... }` |
| `?int` | `?int $x = null;`, `function find(): ?int { ... }` |
| `array<T>` / `array<K, V>` | `function first(array<int> $xs): int { return $xs[0]; }` (extension) |
| `Box<T>` | `new Box<int>(42)` (generic class extension) |
| `callable(T): U` | `function map<T, U>(callable(T): U $f, T $value): U { return $f($value); }` (extension) |
| `buffer<T>` | `buffer<int> $xs = buffer_new<int>(256)` |
| `packed class` | `packed class Vec2 { public float $x; public float $y; }` |

</details>

### Supported constructs

The full list of supported constructs, operators, and control structures is in the [docs](docs/). Highlights:

<details>
<summary>Show the construct highlights</summary>

- **OOP**: classes, abstract/final classes, typed/final/static properties and methods, PHP-style static property redeclarations, direct static array property writes, constructor property promotion, interfaces, `instanceof`, traits, enums, PHP 8 declaration attributes, limited attribute reflection (`ReflectionClass`/`ReflectionMethod`/`ReflectionProperty::getAttributes()`, `ReflectionAttribute::newInstance()`), `readonly`, static/instance methods, case-insensitive class/interface/trait and method lookup, `self::`/`parent::`/`static::`, `::class` reflection (including `$object::class` on object expressions, returning the receiver's runtime class), class constants including PHP 8.3 typed class constants (exposed via `ReflectionClassConstant::hasType()`/`getType()`), `new self()` / `new static()` / `new parent()`, magic methods (`__toString`, `__get`, `__set`, `__isset`, `__unset`, `__call`, `__invoke`, `__clone`, `__destruct`), `clone`, `get_object_vars()`, `(array)` casts on objects, and `(object)` casts (array keys become properties, `null` becomes an empty `stdClass`, a scalar lands on `scalar`, and an object source is returned unchanged)
- **Functions**: case-insensitive user and built-in function calls, default parameters, variadic/spread, pass by reference, named arguments, global variables, static locals, first-class callables, closures, arrow functions, static closures (`static function () { }`, `static fn () => ...`)
- **Generators**: generator functions and closures, `yield`, key/value yields, `yield from`, `Generator::send()`, `throw()`, `getReturn()`, and `foreach` over `Iterator` / `IteratorAggregate`
- **Fibers**: `Fiber`, `FiberError`, `Fiber::suspend()`, `Fiber::getCurrent()`, `start()`, `resume()`, `throw()`, `getReturn()`, state predicates, closure captures, guarded native stacks, and target-aware context switching on the three executable/release hosts (macOS ARM64, Linux ARM64, and Linux x86_64); the iOS compile targets are library-only and do not run Fibers
- **Control flow**: if/elseif/else, while, do-while, for, foreach, switch, match, break/continue including multi-level depths, try/catch/finally/throw, and [labels and `goto`](docs/php/control-structures.md#goto)
- **Statements and literals**: `const` / `define()` constants, `global` declarations, `static` locals (with or without an initializer), `print` expressions, list unpacking, PHP numeric literal forms, heredoc / nowdoc strings, `declare(strict_types=1)` (per-file strict parameter binding, exactly as in PHP) and `declare(ticks=...)` directives
- **Operators**: arithmetic with PHP 8 numeric-string coercion (`"1.5" + 3` is `float(4.5)`), comparison, `instanceof`, logical, bitwise, ternary, null coalescing (`??`), PHP 8.5 pipe (`|>`), assignment expressions for local and stabilized non-local targets, null coalescing assignment (`??=`), error control (`@`), and compound assignments
- **Types**: union types (`int|string`), nullable (`?int`), `never` return type, `iterable` pseudo-type, inferred `resource|false` values for `fopen()` and `resource` values for standard streams, type casting, typed properties, typed function, method, closure, and arrow parameters and returns
- **Modules**: namespaces, use imports, include/require/include_once/require_once, compile-time Composer PSR-4/PSR-0/classmap/files autoloading, `spl_autoload_register()` rule extraction, PHP magic constants
- **FFI**: extern functions, extern blocks, extern globals, extern classes, pointer builtins
- **PHP FFI**: PHP's `ext/ffi` (`FFI::cdef()`, `FFI::new()`, `FFI\CData`, `FFI\CType`, C callbacks) over a bundled libffi bridge, linked only when a program uses it or with `--with-ffi`; iOS targets reject it. See [FFI](docs/php/ffi.md)
- **Database (PDO)**: `PDO`, `PDOStatement`, `PDOException` with SQLite, PostgreSQL, MySQL/MariaDB, optional FreeTDS PDO_DBLIB, pure-Rust PDO_FIREBIRD, system-driver-manager PDO_ODBC, Client SDK PDO_INFORMIX/PDO_IBM, Microsoft ODBC PDO_SQLSRV, Oracle Instant Client PDO_OCI, and official CCI PDO_CUBRID drivers, positional `?` and named `:name` binds, fetch modes, transactions, and `foreach` over result sets
- **Database (mysqli)**: a documented `mysqli` / `mysqli_stmt` / `mysqli_result` subset for MySQL/MariaDB over the same pure-Rust client — buffered independent results, prepared statements, `multi_query`, `mysqli_report` error modes, and the full procedural `mysqli_*` alias surface
- **Database (PostgreSQL)**: procedural `pg_*` functions for connections, queries, results, COPY, and large objects over managed libpq. See the [PostgreSQL guide](docs/php/pgsql.md).
- **Process control (PCNTL)**: `pcntl_fork`, wait/status helpers, `pcntl_exec`, signal handlers and async dispatch, masks, priorities, Linux affinity/namespaces, and macOS QoS; see the [PCNTL guide](docs/php/pcntl.md)
- **Processes**: `proc_open()`, `proc_get_status()`, `proc_close()`, `proc_terminate()` and `proc_nice()` with pipe, file, null, redirect, socket and stream descriptor specs, spawned through `posix_spawn` on Linux and macOS (auto-linked or `--with-proc`); see [Processes with proc_open()](docs/php/streams.md#processes-with-proc_open)
- **System V IPC**: message queues, semaphores, shared memory and `ftok()` on Linux and macOS, natively and inside `eval()` (auto-linked or `--with-sysv`); see the [System V IPC guide](docs/php/sysv.md)
- **Tokenizer**: `token_get_all`, `token_name`, `PhpToken` and all 154 PHP 8.5 constants, including `TOKEN_PARSE`; see the [Tokenizer guide](docs/php/tokenizer.md).
- **Tidy**: `ext/tidy` repairs malformed HTML with a pinned libtidy 5.8.0, exposing all 24 functions, the `tidy` and `tidyNode` objects, and all 161 `TIDY_*` constants from the native catalog (`elephc native add libtidy`, auto-linked or `--with-tidy`), natively and inside `eval()`; the full php-src `ext/tidy` case corpus is migrated into Rust codegen tests; see the [Tidy guide](docs/php/tidy.md)
- **FTP**: `ext/ftp` FTP and explicit FTPS clients through a pure-Rust bridge with no native dependency, exposing all 36 `ftp_*` functions, the `FTP\Connection` class and the 11 `FTP_*` constants: blocking and non-blocking transfers through PHP streams, passive and active mode, IPv6 (`EPSV`/`EPRT`), and TLS session reuse on data connections (auto-linked or `--with-ftp`), natively and inside `eval()`; the full php-src `ext/ftp` case corpus is migrated into Rust codegen tests; see the [FTP guide](docs/php/ftp.md)
- **Readline**: `ext/readline` as a GNU Readline build of PHP exposes it, through a pure-Rust line editor with no native dependency: all 13 `readline*` functions and `READLINE_LIB`, emacs editing keys, history and history files, completion callbacks, the callback interface and `readline_info()` (auto-linked or `--with-readline`), natively and inside `eval()`; terminal sessions are checked screen by screen against PHP with GNU Readline. Redirected input is read without echo; see the [Readline guide](docs/php/readline.md)
- **Intl**: PHP 8.5's `ext/intl` functions and classes (locales, normalization, graphemes, collation, number and message formatting, dates, time zones, calendars) on a pinned ICU 78.3 package from `elephc native add icu`, linked only when a program uses Intl or with `--with-intl`; see [Intl (ICU)](docs/php/intl.md)
- **XML**: the complete function, class and constant inventory of `ext/xml` (the `XMLParser` SAX parser, every handler, incremental `xml_parse()`, `xml_parse_into_struct()`, libxml2's error codes) and `ext/xmlwriter` (`XMLWriter` with memory and URI output), plus SimpleXML (`SimpleXMLElement`, `SimpleXMLIterator`, parsing, mutation, namespaces and XPath), on a statically pinned libxml2 2.15.3 from the native catalog (`elephc native add libxml2`, auto-linked or `--with-xml`), natively and inside `eval()`; see the [XML guide](docs/php/xml.md) for documented behavioral differences and [runtime limits](docs/php/xml.md#runtime-limits)
- **Date/time**: `DateTime`, `DateTimeImmutable`, `DateTimeInterface`, `DateTimeZone`, `DateInterval`, `DatePeriod`, the PHP 8.3 date exception hierarchy, DST-aware formatting via a bundled IANA timezone database, and `ext/calendar` Julian-Day functions
- **Crypto**. `md5()`, `sha1()` and the complete `ext/hash` surface (`hash()`, `hash_hmac()`, incremental and HMAC contexts, `hash_pbkdf2()`, `hash_hkdf()`, file and stream digests, `mhash*()`) use the Rust hashing bridge. `openssl_encrypt()` and `openssl_decrypt()` use the managed `openssl-crypto` package for ciphers including AES CBC, CTR, ECB, and GCM. See [OpenSSL symmetric encryption](docs/php/strings.md#symmetric-encryption-openssl-compatible).
- **Zip**. `ZipArchive`, the deprecated procedural `zip_*` functions, and the `zip://` stream wrapper use the managed libzip package. See the [Zip guide](docs/php/zip.md).
- **Random**: PHP's `ext/random` — `mt_srand`/`srand`/`rand`/`mt_rand`/`mt_getrandmax`/`getrandmax`, `random_bytes`, `random_int`, `lcg_value`, `array_rand()`'s multi-key form, the `Random\Engine\Mt19937`, `PcgOneseq128XslRr64`, `Xoshiro256StarStar` and `Secure` engines, `Random\Randomizer` (`nextInt`, `nextFloat`, `getFloat`, `getInt`, `getBytes`, `getBytesFromString`, `shuffleArray`, `shuffleBytes`, `pickArrayKeys`), `Random\IntervalBoundary` and the `Random\*` exception hierarchy, matching php-src 8.5's streams, serialization and deprecations; see the [Random guide](docs/php/random.md)
- **URI**: PHP 8.5's `ext/uri` — `Uri\Rfc3986\Uri`, `Uri\WhatWg\Url`, `Uri\UriComparisonMode`, `Uri\WhatWg\UrlValidationErrorType`, the `Uri\*` exception hierarchy, and php-src `ext/uri` case parity (the embedded Rust case table emulates the test-only `zend_test` parser helper); see the [URI guide](docs/php/uri.md)
- **Native extensions**: complete PHP 8.5.10 `mbstring` function and constant inventory, complete `iconv` conversion and MIME helpers, the full php-src 8.5 [`GMP`](docs/php/gmp.md) surface over a pinned libgmp 6.3.0, the complete [`ext/sodium`](docs/php/sodium.md) surface over a pinned libsodium 1.0.22, the core `password_*` provider (bcrypt without libsodium; Argon2 gated by the sodium prelude), plus the supported `curl` easy, multi, share, callback, stream, and multipart API through pay-for-use bridges
- **OPcache**: the API reports the compiled script manifest and a live cache for dynamic `include`/`require` through `eval()`, with optional persistent file caching, revalidation, admission limits, blacklists, and preloading; see the [OPcache guide](docs/php/opcache.md)
- **Environment**: `getenv()` answers a single variable or the whole environment, `putenv()` sets and removes, and `$_ENV` / `$_SERVER` carry the process environment plus `$_SERVER['argv']` in ordinary CLI programs
- **Web server (`--web`)**: standalone prefork HTTP server binaries with compile-time `worker` (default), persistent `pool`, or fork-per-`request` isolation; request superglobals and `php://input`; `header()`/`http_response_code()` response control; and PHP-compatible sessions — `$_SESSION`, the complete `session_*()` API, file persistence, custom save handlers, strict mode, cookies and cache limiters, and trans-SID rewriting
- **Generics**: compile-time specialization of functions, classes, interfaces, methods, and traits, with inference, bounds, defaults, variance, typed arrays and callables; native syntax is rejected by `--php-only`, while supported PHPDoc templates affect compilation in both modes. See [Generics](docs/beyond-php/generics.md).
- **Testing**: a native test runtime inside the compiler (`Elephc\Testing\TestCase` with a PHPUnit-compatible assertion subset, `Runner`, and a `PHPUnit\Framework\TestCase` alias so plain-PHP suites compile unchanged) and `elephc test`, which discovers the test classes under a path at compile time, builds the suite into a native binary, and runs it. See [Testing](docs/beyond-php/testing.md).
- **Extensions**: `ifdef`, `packed class`, `buffer<T>`, `buffer_new<T>()`, `buffer_len()`, `buffer_ptr()`, `buffer_free()`

</details>

### Built-in functions

The [built-in function reference](docs/php/builtins.md) is generated from the shared builtin contract. It lists every public entry in the contract with its signature and availability in compiled code and `eval()`.

### Constants

Standard PHP constants are predefined — math, JSON, file/glob/lock flags, the full `STREAM_*` family, and magic constants like `__DIR__` and `__LINE__`.

<details>
<summary>Show the built-in constant highlights</summary>

`INF`, `NAN`, `PHP_INT_MAX`, `PHP_INT_MIN`, `PHP_FLOAT_MAX`, `PHP_FLOAT_MIN`, `PHP_FLOAT_EPSILON`, `M_PI`, `M_E`, `M_SQRT2`, `M_PI_2`, `M_PI_4`, `M_LOG2E`, `M_LOG10E`, `PHP_EOL`, `PHP_OS`, `DIRECTORY_SEPARATOR`, `STDIN`, `STDOUT`, `STDERR`, `PATHINFO_DIRNAME`, `PATHINFO_BASENAME`, `PATHINFO_EXTENSION`, `PATHINFO_FILENAME`, `PATHINFO_ALL`, `PHP_URL_SCHEME`, `PHP_URL_HOST`, `PHP_URL_PORT`, `PHP_URL_USER`, `PHP_URL_PASS`, `PHP_URL_PATH`, `PHP_URL_QUERY`, `PHP_URL_FRAGMENT`, `FNM_NOESCAPE`, `FNM_PATHNAME`, `FNM_PERIOD`, `FNM_CASEFOLD`, `LOCK_SH`, `LOCK_EX`, `LOCK_UN`, `LOCK_NB`, `JSON_HEX_TAG`, `JSON_HEX_AMP`, `JSON_HEX_APOS`, `JSON_HEX_QUOT`, `JSON_FORCE_OBJECT`, `JSON_NUMERIC_CHECK`, `JSON_UNESCAPED_SLASHES`, `JSON_PRETTY_PRINT`, `JSON_UNESCAPED_UNICODE`, `JSON_PARTIAL_OUTPUT_ON_ERROR`, `JSON_PRESERVE_ZERO_FRACTION`, `JSON_INVALID_UTF8_IGNORE`, `JSON_INVALID_UTF8_SUBSTITUTE`, `JSON_THROW_ON_ERROR`, `JSON_OBJECT_AS_ARRAY`, `JSON_BIGINT_AS_STRING`, `JSON_ERROR_NONE`, `JSON_ERROR_DEPTH`, `JSON_ERROR_STATE_MISMATCH`, `JSON_ERROR_CTRL_CHAR`, `JSON_ERROR_SYNTAX`, `JSON_ERROR_UTF8`, `JSON_ERROR_RECURSION`, `JSON_ERROR_INF_OR_NAN`, `JSON_ERROR_UNSUPPORTED_TYPE`, `JSON_ERROR_INVALID_PROPERTY_NAME`, `JSON_ERROR_UTF16`, `ARRAY_FILTER_USE_VALUE`, `ARRAY_FILTER_USE_KEY`, `ARRAY_FILTER_USE_BOTH`, `FILE_USE_INCLUDE_PATH`, `FILE_APPEND`, `FILE_NO_DEFAULT_CONTEXT`, `FILE_IGNORE_NEW_LINES`, `FILE_SKIP_EMPTY_LINES`, `GLOB_BRACE`, `GLOB_ERR`, `GLOB_MARK`, `GLOB_NOCHECK`, `GLOB_NOESCAPE`, `GLOB_NOSORT`, `GLOB_ONLYDIR`, the `STREAM_*` family (`STREAM_CLIENT_*`, `STREAM_SERVER_*`, `STREAM_CRYPTO_METHOD_*`, `STREAM_SHUT_*`, `STREAM_PF_*`, `STREAM_SOCK_*`, `STREAM_IPPROTO_*`, `STREAM_NOTIFY_*`, `STREAM_META_*`, `STREAM_FILTER_*`, `STREAM_OPTION_*`, `STREAM_BUFFER_*`, `STREAM_CAST_*`, `STREAM_URL_STAT_*`, plus `STREAM_USE_PATH` / `STREAM_IGNORE_URL` / `STREAM_IS_URL` / `STREAM_REPORT_ERRORS` / `STREAM_MUST_SEEK` / `STREAM_MKDIR_RECURSIVE` / `STREAM_OOB` / `STREAM_PEEK`), the `PSFS_*` stream-filter constants (`PSFS_PASS_ON`, `PSFS_FEED_ME`, `PSFS_ERR_FATAL`, `PSFS_FLAG_NORMAL`, `PSFS_FLAG_FLUSH_INC`, `PSFS_FLAG_FLUSH_CLOSE`), `__DIR__`, `__FILE__`, `__LINE__`, `__FUNCTION__`, `__CLASS__`, `__METHOD__`, `__NAMESPACE__`, `__TRAIT__` — plus the `E_*`, `ENT_*`, `PREG_*`, `STR_PAD_*`, `COUNT_*`, `PHP_ROUND_HALF_*`, `PHP_SESSION_*`, `OPENSSL_*`, `CAL_*`, `SUNFUNCS_*`, and `MYSQLI_*` families and the `PHP_VERSION` / `PHP_SAPI` version constants

</details>

User-defined constants are also supported via `const NAME = value;` and `define("NAME", value);`. Constants remain case-sensitive, matching PHP.

## How it works

```
Physical source (`.php` or `.lfc`) → source classification → Lexer → Parser (AST) → Magic constants (per-file) → strict-PHP audit (PHP files only) → Conditional (ifdef/--define) → goto lowering (per file) → Autoload registry build (Composer + SPL rules) → Resolver (include declaration discovery, include/require inlining, per-file constants, once guards, function variant marks) → NameResolver (namespaces/use/FQNs) → Autoload run (class-triggered file insertion) → function-argument introspection desugaring → OPcache manifest bake → Optimizer (constant folding) → Type checking + generic specialization → Optimizer (constant propagation) → Optimizer (control-flow pruning) → Optimizer (control-flow normalization) → Optimizer (dead-code elimination) → Optimizer (declaration reachability) → EIR lowering + validation → fixed-point EIR optimization → register allocation → EIR codegen → assembly/source-map write → runtime cache → read-only native requirement resolution → typed link plan → as + ld → native executable
```

The compiler emits human-readable assembly for the selected target. You can inspect the `.s` file to see exactly what your PHP becomes:

```bash
elephc build hello.php
cat hello.s
```

Linked executables are stripped of their symbol table, which is about a quarter of the file and which nothing reads at run time. Pass `--keep-symbols` when a profiler needs the names, or `--debug-info`, which keeps them as well as emitting DWARF:

```bash
elephc build --keep-symbols hello.php
```

If you add `--source-map`, elephc also writes `hello.map`, a compact JSON sidecar that maps emitted assembly lines back to PHP line/column pairs. If you add `--timings`, the compiler prints per-phase durations such as lexing, parsing, early optimization, type checking, constant propagation, post-check pruning, control-flow normalization, dead-code elimination, declaration reachability, runtime-cache preparation, code generation, assembling, and linking. For a program that uses generics, `--report-generics` instead prints how its monomorphized instantiations are distributed across templates, one line per template.

### Current optimization passes

elephc already performs a small but useful AST-level optimization pipeline before emitting assembly:

- **Constant folding before type checking**: folds scalar arithmetic, bitwise ops, comparisons, logical ops, string-literal concatenation, scalar casts, ternaries, null coalescing, known `match` expressions, and scalar indexed/associative array-literal reads when the result is statically known.
- **Constant propagation after type checking**: forwards scalar local values through straight-line code, across agreeing `if` / `switch` / `try` merges, through known-subject `switch` paths, through non-throwing `try` bodies without poisoning the merge with unreachable catches, through uniform local `?:` / `match` assignments, through fixed scalar destructuring like `[$a, $b] = [2, 3]`, and across simple loops when untouched locals or stable `for` init assignments can be proven safe even with conservative nested `switch`, `try/catch/finally`, `foreach`, other simple nested loop writes, local array mutations like `$items[] = $i` / `$items[0] = $i`, local property writes like `$box->last = $i` / `$box->items[] = $i`, or targeted local invalidations like `unset($tmp)`. It also uses local loop path summaries for known `while(false)`, `do...while(false)`, `while(true)` / `for(;;)` break exits, and branch-local loop exits that agree on scalar values, which in turn unlocks more folding in later expressions such as `$x ** $y`.
- **Control-flow pruning after type checking**: removes constant-dead `if` / `elseif` / `while (false)` / `for (...; false; ...)` branches, materializes constant `switch` execution, prunes `match` arms, and trims unreachable statements after terminating constructs such as `return`, `throw`, `break`, and `continue`.
- **Control-flow normalization after pruning**: canonicalizes equivalent residual shapes such as nested `elseif` chains, merged `if` heads/tails, negated two-way `if` branches swapped onto the positive test, single-case or fallthrough-only `switch` shells, canonical multi-catch handlers, folded outer `finally` wrappers, and identical `if` branches so later passes see fewer structurally different but semantically identical trees. Loop shells are canonicalized too: `for` loops without an update clause become `while` loops, `do ... while (true)` becomes `while (true)`, leading `if (...) break;` guards fold into the loop test, an endless loop ending in a break guard rotates into `do ... while`, and redundant trailing `continue` / final-`switch`-body `break` / bare function `return;` terminators are dropped.
- **Dead-code elimination after normalization**: removes empty control shells, simplifies single-path conditionals, and prunes guard contradictions across boolean, strict-scalar, loose-equality, proven-integer range, and cross-variable relational checks. Exact `int` parameters and typed locals seed discrete ranges; strict relational substitution feeds the full exact/truthiness/switch model; and pure, non-throwing `while` / `for` conditions strengthen their body entry. The pass also uses CFG-lite reachability for local `if` / `switch` / `try` shapes, hoists safe non-throwing `try` prefixes, and drops unused pure expression statements and dead pure subexpressions when the surrounding expression already determines the result.
- **Whole-program declaration reachability after DCE**: removes unreachable functions, unused classes, and unused methods from user code and injected preludes before EIR lowering, while keeping `CheckResult` method/vtable metadata aligned. Dynamic calls, builtin callback parameters, `eval`, `unserialize`, and Reflection conservatively retain wider surfaces only when their containing body is executable; inherited and trait-flattened bodies follow checker ownership, while interface-required symbols remain structurally available without activating dormant dynamic branches. Prelude-producing flags such as `--with-pdo`, `--with-mysqli`, `--with-tz`, `--with-image`, `--with-curl`, and `--with-xml` root their injected groups; `--with-crypto` only force-links its bridge, and `--web` remains demand-pruned.
- **Local effect summaries for purity / may-throw reasoning**: tracks known pure and non-throwing builtins, user functions, static methods, private `$this` methods, closures, first-class callables, and merged callable aliases through `if` / `switch` / `try` control flow so the optimizer can simplify `try` regions and prune dead handlers more precisely.

The optimizer is intentionally conservative. It does not yet do full function-level CFG fixed-point propagation, aggressive whole-program optimization, or assembly-level peephole rewriting, but it does compute lightweight effect summaries and local CFG-lite reachability for known call targets and structured control flow so AST rewrites can stay more precise without becoming risky.

At the EIR level, the backend runs a fixed-point **optimization pass driver** (on by default, gated by `--ir-opt`): identity arithmetic folding (`x + 0`, `x * 1`, `x ^ x`, …), local peephole rewrites (box/unbox cancellation, scalar load/store forwarding, paired acquire/release cancellation, string-literal concat folding, and redundant `move` / `borrow` cleanup), scalar local promotion into SSA values across branches and loops, immutable integer-local load refinement, checked-integer sinking, integer range and induction-variable analysis that removes proven-safe overflow checks, numeric-chain fusion, per-block constant folding, dominance-aware common-subexpression elimination, loop-invariant code motion, CFG-aware dead instruction elimination for unused pure results, CFG-aware dead store elimination for scalar local writes that are never read before being overwritten, and branch simplification (folding constant-condition `cond_br` / `switch`, threading empty forwarding blocks, and removing unreachable blocks). A cross-function **small-function inliner** also splices small, non-recursive, destructor-free helpers into their callers, and the whole pipeline runs to a module-level fixed point so inlining and the per-function passes feed each other. Use `--no-ir-opt` to turn the passes off for A/B comparison.

It then runs a **linear-scan register allocator** (Poletto-Sarkar) with liveness analysis, live intervals, and separate integer/float register pools. Hot scalar values live in callee-saved registers across calls instead of being spilled to the stack on every use, which speeds up compute-heavy code substantially. Use `--regalloc=stack` to fall back to the original spill-everything placement.

### Type system

The static type system tracks these runtime shapes at compile time:

- **Int** — 64-bit signed integer
- **Float** — 64-bit double-precision
- **Str** — pointer + length pair
- **Bool** — `true`/`false`, coerces to 0/1
- **Void / null** is used for `null` values and `void` return declarations. Null-capable scalar slots use tagged storage by default.
- **Never** — non-returning function/method/closure return type
- **Iterable** — type-erased array / `Traversable` pseudo-type
- **Array** — indexed arrays with inferred element type; heterogeneous payloads widen to boxed `Mixed`
- **AssocArray** — associative arrays with key/value types
- **Buffer** — fixed-size contiguous `buffer<T>` storage for hot-path values
- **Mixed** — boxed runtime-tagged payload used for heterogeneous array values, union storage, and user-facing `mixed` hints
- **Callable** — closures and callable function references
- **DeclaredCallable** preserves the value passed to a `callable` declaration, including strings, arrays, invokable objects, and closures.
- **Object** — heap-allocated class instances
- **Packed** — nominal packed-record metadata used with pointers and buffers
- **Pointer** — raw 64-bit addresses, optionally tagged via `ptr_cast<T>()`
- **Resource** — stream handles such as successful `fopen()` results and standard streams
- **Union** — declared union types lowered to boxed tagged runtime payloads

The compiler also tracks the `False` subtype, `Narrow` buffer element widths, and the two-word `TaggedScalar` codegen shape used by the default tagged null representation.

A variable's type is set at first assignment. Compatible types (int/float/bool/null) can be reassigned between each other. An untyped local may also change type outright, in three shapes. `unset()` then reassign ENDS the binding — the name is unbound afterwards and the next assignment binds it fresh at any type, with no diagnostic in either mode. A straight-line reassignment and a branch-divergent assignment (boxed as `Mixed` storage) are a warning rather than an error by default, and `--strict-locals` makes those two an error again. A typed local, a type-hinted parameter, or a class property always stays strict. See [`--strict-locals`](docs/compiling/cli-reference.md#strict-locals-mode).

## Error messages

Errors name the file, line and column they come from (the entry file as given on the command line, or the included or autoloaded file that holds the statement), and the compiler tries to recover far enough to report multiple independent syntax / semantic errors in one pass. Successful compilations may also emit non-fatal warnings such as unused variables / parameters or unreachable code:

```
error[main.php:3:1]: Undefined variable: $x
error[main.php:5:7]: Type error: cannot reassign $x from int to string
error[main.php:2:1]: Required file not found: 'missing.php'
warning[main.php:6:1]: $a changes type from int to string; the previous value is discarded (compile with --strict-locals to make this an error)
warning[main.php:9:5]: Unused variable: $tmp
warning[src/Helpers.php:14:9]: Unreachable code
```

A diagnostic with no source position (some whole-program checks) prints `error: message`. See [diagnostic locations](docs/compiling/output-and-diagnostics.md#diagnostic-locations).

## Project structure

High-level map of the source tree. The codebase contains more focused helper submodules than shown here; treat this as an orientation guide rather than a byte-for-byte file listing.

<details>
<summary>Show the source tree</summary>

```
src/
├── lib.rs               # Module tree: compiler API plus crate-private CLI modules
├── main.rs              # CLI binary entry point: calls entry::run, declares no modules
├── entry.rs             # Top-level command dispatch
├── cli.rs               # Command-line argument parsing and options
├── api/                 # Stable Rust library API re-exported at the crate root
├── pipeline.rs          # Frontend/backend compilation pipeline
├── link_plan.rs         # Ordered typed archives/libraries and Linux link mode
├── link_planning.rs     # Compiler inputs to one final ordered link plan
├── linker/              # Assembler/linker rendering, bridges, SDK, archive handling
├── bundles/             # Bridge bundles: `elephc bridges`, fetch, verify, cache, pack, index
├── native_deps/         # Curated native CLI/catalog/cache/recipe/resolver
├── timings.rs           # Phase timing collection/reporting
├── conditional/         # Build-time `ifdef` pass driven by --define
├── docblock.rs          # Per-file generic PHPDoc annotation application
├── docblock/            # Declaration binding and generic member annotations
├── generics.rs          # Type-checking and generic-specialization fixed point
├── generics/            # Class, method, constructor, trait, and variance support
├── magic_constants.rs   # Per-file PHP magic constant lowering
├── magic_constants/     # File/scope/trait magic-constant walkers
├── assertions.rs        # Applies `zend.assertions` to direct `assert()` calls
├── autoload/            # Composer/SPL AOT autoload indexing and file insertion
├── resolver/            # Include/require resolution, declaration discovery, once guards
├── eval_aot.rs          # Compile-time planning for literal eval AOT vs bridge fallback
├── runtime_cache.rs     # Preassembled runtime object cache
├── source_map.rs        # Assembly/source-map sidecar emission
├── monitor/             # Exact, sampled, local, remote, service, and export profiling
├── repl/                # Interactive eval session: parsing, cached native host, and history
├── call_graph.rs        # Profiling call-graph aggregation and DOT/HTML rendering
├── pprof_encode.rs      # Profiling export in pprof protobuf form
├── probe_key.rs         # Monitoring build-key creation and validation
├── termination.rs       # Structured terminal-effect analysis
├── optimize.rs          # Optimizer public entry points and effect context
├── optimize/            # AST optimizer: folding, propagation, DCE, declaration reachability
├── name_resolver/       # Namespace/use resolution to canonical names
├── pdo_prelude.rs       # PDO standard-library prelude (Rust-built AST) injection entry point
├── pdo_prelude/         # PDO driver detection, version gates, and driver subclasses
├── mysqli_prelude.rs    # mysqli surface over the PDO bridge: injection entry point
├── mysqli_prelude/      # mysqli class/procedural surface builders and usage detection
├── tz_prelude.rs        # Timezone-introspection prelude injection entry point
├── tz_prelude/          # Timezone-introspection prelude usage detection
├── list_id_prelude.rs   # DateTimeZone identifier-list prelude injection entry point
├── list_id_prelude/     # Identifier-list prelude detection and baked table data
├── var_export_prelude.rs # var_export prelude injection entry point
├── var_export_prelude/  # var_export prelude usage detection
│
├── types/               # Static type checking
│   ├── mod.rs           # check() entry point and type exports
│   ├── model.rs         # PhpType and TypeEnv
│   ├── result.rs        # CheckResult and semantic metadata
│   ├── signatures.rs    # Built-in and callable signatures
│   ├── call_args/       # Shared named/spread call planner
│   ├── schema.rs        # Class/interface/enum metadata
│   ├── fibers.rs        # Fiber callback validation
│   ├── traits.rs        # Trait flattening and conflict resolution
│   ├── traits/          # Trait expansion, merge, and validation helpers
│   ├── warnings/        # Non-fatal diagnostics (unused vars, unreachable code)
│   └── checker/
│       ├── mod.rs       # Type-checker orchestration
│       ├── builtin_interfaces.rs # Built-in SPL/core interface injection
│       ├── builtin_iterators.rs # Built-in Iterator / IteratorAggregate metadata
│       ├── builtin_json.rs # JsonException / JsonSerializable metadata
│       ├── builtin_spl_exceptions.rs # SPL exception hierarchy metadata
│       ├── builtin_stdclass.rs # stdClass dynamic-property metadata
│       ├── builtin_types/ # Built-in class/interface/enum metadata
│       ├── builtins/    # Checker-resident constructs and contextual builtin validation
│       ├── callables/   # Callable values, first-class callables, and callback checks
│       ├── driver/      # Checker initialization and orchestration helpers
│       ├── functions/   # User function type inference
│       ├── inference/   # Focused inference helpers
│       ├── schema/      # Class/interface/trait/enum schema validation
│       ├── stmt_check/  # Statement-level checking helpers
│       ├── type_compat/ # Type compatibility and assignment rules
│       └── yield_validation/ # Generator/yield placement validation
│
├── builtins/            # AOT builtin semantic home files bound to the shared catalog
├── ir/                  # EIR data model, builder, validator, and printer
├── ir_lower/            # Active AST → EIR lowering
├── ir_passes/           # EIR fixed-point optimization and register allocation
├── codegen/             # Active EIR → target assembly backend
│   ├── frame/           # Function frame analysis and placement
│   ├── lower_inst/      # Instruction, builtin, object, callable, and runtime lowering
│   └── runtime_metadata/ # Runtime feature and symbol metadata collected by codegen
├── codegen_support/     # Shared ABI/runtime/target helpers used by codegen
│   ├── abi/             # Target-aware calling-convention, frame, symbol, and value helpers
│   ├── platform/        # Target definitions and assembler/linker tooling
│   ├── program_usage/   # Required-class and program-usage analysis
│   ├── runtime/         # Shared target-aware __rt_* runtime emitters and data
│   ├── stream_filters/  # zlib/bzip2/iconv stream-filter attachment
│   └── wrappers/        # Callback and Fiber wrapper emitters
│
└── errors/              # Error formatting with line:col

crates/
├── elephc-builtin-contract/ # Dependency-neutral builtin catalog and signatures
├── elephc-chopper/
│   └── src/
│       ├── scanner/     # Shared PHP byte scanner
│       └── syntax/      # Compiler lexer, Pratt parser and AST, names and symbol mangling, source spans, TOKEN_PARSE
├── elephc-bcmath/       # Exact arbitrary-precision decimal bridge
├── elephc-gmp/          # php-src GMP surface over pinned libgmp 6.3.0
├── elephc-sodium/       # php-src Sodium surface over pinned libsodium 1.0.22
├── elephc-password/     # core password_* bcrypt provider
├── elephc-crypto/       # Hashing, HMAC, and OpenSSL-compatible crypto bridge
├── elephc-curl/         # Static libcurl easy, multi, share, callback, and multipart bridge
├── elephc-iconv/        # Character-set conversion and MIME header bridge
├── elephc-image/        # GD/Exif/Imagick/Gmagick/Cairo image bridge
├── elephc-instr/        # Exact profiling instrumentation runtime
├── elephc-magician/     # Embedded PHP interpreter for runtime eval and the REPL
├── elephc-mbstring/     # Shared PHP 8.5.10 mbstring engine and native bridge
├── elephc-memory-contract/ # Charges bridge allocations against the program's memory_limit
├── elephc-monitoring-contract/ # Typed monitoring policy shared by the compiler and bridges
├── elephc-pcntl/        # Unix process control, wait, exec, and signal bridge
├── elephc-pdo/          # Multi-driver PDO bridge
├── elephc-pgsql/        # Procedural PostgreSQL bridge over managed libpq
├── elephc-phar/         # PHAR/tar/zip bridge
├── elephc-zip/          # ext/zip bridge over the catalog's static libzip
├── elephc-probe/        # Sampled profiling and authenticated service endpoint
├── elephc-random/       # PHP ext/random engines, CSPRNG, and global Mt19937 state bridge
├── elephc-tls/          # TLS stream bridge
├── elephc-tz/           # IANA timezone bridge
├── elephc-tidy/         # ext/tidy bridge over the catalog's static libtidy
├── elephc-xml/          # XML parser, writer, and SimpleXML bridge over static libxml2
├── elephc-ffi/          # ext/ffi bridge: C declaration parser, CData/CType model, dynamic C calls
├── elephc-fileinfo/     # fileinfo bridge over the managed libmagic
├── elephc-filter/       # ext/filter validation and sanitization bridge
├── elephc-ftp/          # FTP and FTPS client bridge for ext/ftp
├── elephc-generics/     # Generic type terms, binding, and specialization limits shared with Magician
├── elephc-intl/         # ext/intl bridge over the managed ICU package
├── elephc-openssl/      # libcrypto-backed OpenSSL cipher catalog and EVP bridge
├── elephc-proc/         # posix_spawn-backed proc_open family bridge
├── elephc-process-context/ # Shared signal deferral context for worker callbacks and process creation
├── elephc-readline/     # Line editor and history bridge for ext/readline
├── elephc-reference/    # Native property reference metadata and validation coordination
├── elephc-sysv/         # Host System V IPC bridge
├── elephc-tokenizer/    # Standalone PHP tokenizer bridge
├── elephc-uri/          # PHP 8.5 ext/uri engine: RFC 3986 and WHATWG URL parsing
├── elephc-zend/         # Elephc's implementation of the PHP extension ABI for hosted PECL/PIE extensions
└── elephc-web/          # Prefork HTTP server bridge
```

</details>

## Tests

14,000+ Rust test cases across lexer, parser, codegen, runtime, and error reporting. Each codegen test compiles inline PHP source to a native binary, runs it, and asserts stdout.

```bash
cargo test                      # all tests
cargo test -- --include-ignored # all tests, including ignored integration tests
cargo test test_my_feature      # run specific tests
ELEPHC_PHP_CHECK=1 cargo test   # cross-check output with PHP interpreter
./scripts/test-linux-arm64.sh   # Linux ARM64 suite in Docker
./scripts/test-linux-x86_64.sh  # Linux x86_64 suite in Docker
```

The Docker test scripts limit the test container to one CPU and 8 GiB of memory
without swap. They check its temporary Cargo target volume every 30 seconds and
stop the test if it exceeds 24 GiB or Docker's filesystem has less than 20 GiB
free. These disk checks are periodic, not a filesystem quota. Override the
defaults with `ELEPHC_DOCKER_CPUS`, `ELEPHC_DOCKER_MEMORY`,
`ELEPHC_DOCKER_MAX_TARGET_GIB`, `ELEPHC_DOCKER_MIN_FREE_GIB`, and
`ELEPHC_DOCKER_DISK_CHECK_SECONDS`. The target volume is removed after the run;
the Docker image and build cache remain available for later runs.

## Documentation

The **[docs/](docs/)** directory is a complete wiki covering every aspect of the compiler. Inside you'll find:

- **PHP syntax reference**: types, operators, control structures, functions, classes, namespaces, and the generated built-in function reference with signatures and examples
- **Compiler extensions** — pointers, `buffer<T>`, `packed class`, FFI with `extern`, and conditional compilation with `ifdef` — the features that take PHP beyond the web
- **Rust library API**: compile PHP from a Rust program with the `elephc` crate (sources, options, artifacts, diagnostics, and failures as values); see [Using elephc from Rust](docs/compiling/rust-library.md)
- **Compiler internals** — a step-by-step walkthrough of the full pipeline, from lexing to Pratt parsing to type checking to code generation and runtime structure
- **ARM64 primer** — an introduction to ARM64 assembly for people who've never seen it, plus a quick reference of the ARM64 instruction set used by elephc's AArch64 backend
- **Memory model** — how the stack, heap, concat buffer, and hash tables work under the hood

If you're new to compilers or assembly, start from the top and work your way down. No prior low-level knowledge required.

For runnable language samples, see `examples/`. For the benchmark harness and CI trend artifacts that compare elephc against PHP and equivalent C fixtures, see `benchmark/README.md`. For the buffer and array storage comparison, see `benchmark/cases/hot-path/buffer-vs-arrays/`.

## License

MIT

## Resources

[![Nuno Maduro: PHP Is Getting a Compiler?](https://img.youtube.com/vi/x06307Ui3uY/maxresdefault.jpg)](https://www.youtube.com/watch?v=x06307Ui3uY)

**[Nuno Maduro: PHP Is Getting a Compiler?](https://www.youtube.com/watch?v=x06307Ui3uY)**

## Star History

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/traffic/star-history-dark.svg" />
  <img alt="Elephc star history chart" src=".github/traffic/star-history-light.svg" />
</picture>
