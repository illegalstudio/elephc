---
title: "The compilation pipeline"
description: "Every phase a PHP or LFC source file passes through on the way to a native binary, in order, with the timing label each phase reports."
sidebar:
  order: 2
---

A compile is a fixed sequence of phases. Each one transforms the program and
hands it to the next. The phase names below match the labels printed by
[`--timings`](output-and-diagnostics.md#--timings), so you can map a slow compile
directly back to a stage here.

## Phase order

```text
Physical source (.php or .lfc)
  -> read              read the source file from disk
  -> (classify)        select tagged PHP or tagless LFC mode from its path
  -> tokenize          Lexer: text -> tokens
  -> parse             Parser: tokens -> AST (Pratt expression parsing)
  -> magic-constants   lower __FILE__, __DIR__, __LINE__, __FUNCTION__, ...
  -> (strict-audit)    reject elephc-only constructs (with --strict-php)
  -> (conditional)     apply compiler ifdef branches from --define
  -> (goto lowering)   validate jumps and rewrite them into structured control flow
  -> autoload-build    discover autoload rules
  -> resolve           resolve include/require and declarations
  -> autoload-prelude-probe detect preludes needed by autoloaded files
  -> filter-prelude     inject ext/filter declarations and request-input initialization
  -> pdo-prelude        inject the PDO prelude when used
  -> mysqli-prelude     inject the mysqli prelude when used (shares the elephc_pdo bridge)
  -> tz-prelude         inject the timezone-introspection prelude when used
  -> list-id-prelude    inject the DateTimeZone identifier-list prelude when used
  -> var-export-prelude inject the var_export prelude when used
  -> opcache-prelude     inject OPcache declarations and a placeholder script manifest when used
  -> image-prelude      inject the image (GD/Exif/Imagick) prelude when used
  -> hash-prelude       inject the incremental HashContext/hash_* prelude when used
  -> testing-prelude    inject the Elephc\Testing runtime when used (forced by elephc test)
  -> curl-prelude       inject the curl prelude when used
  -> xml-prelude        inject the XML/XMLWriter/SimpleXML prelude when used
  -> tidy-prelude       inject the tidy/tidyNode prelude when used
  -> zip-prelude        inject the ZipArchive and procedural zip prelude when used
  -> fileinfo-prelude   inject the PostgreSQL and finfo preludes when used
  -> ftp-prelude        inject the FTP\Connection class and ftp_* prelude when used
  -> readline-prelude   inject the readline* prelude when used
  -> pack-prelude       inject the pack() prelude when used
  -> locale-prelude     inject the libc-backed setlocale/nl_langinfo prelude when used
  -> intl-prelude       inject the ICU-backed ext/intl surface when used (forced by --with-intl)
  -> ffi-prelude        inject the FFI, FFI\CData and FFI\CType prelude when used (forced by --with-ffi)
  -> dom-html-prelude   inject the DOM HTML fragment-walker prelude when used
  -> web-prelude        inject the web runtime prelude with --web
  -> version-prelude    inject requested PHP version/SAPI surface functions
  -> pcre-prelude       inject the preg_grep() prelude when used
  -> extension-prelude inject declarations for the project's hosted PHP extensions
  -> name-resolve       apply namespace/use rules, canonicalize names
  -> autoload-run       run autoload insertion
  -> (test-discovery)   find test classes and append the runner driver (elephc test)
  -> dom-html-autoload-prelude discover DOM usage in newly autoloaded classes
  -> testing-autoload-prelude discover testing runtime use in newly autoloaded classes
  -> object-cast-prelude inject stdClass declarations when object casts need them
  -> apm-prelude        inject transaction boundaries for --apm-transaction and Messenger
  -> func-args          desugar func_num_args/get_args/get_arg to a hidden variadic
  -> opcache-manifest-bake complete and bake the post-autoload OPcache script manifest
  -> opt-fold           seed CLI superglobals + AST constant folding
  -> typecheck          Type checking, generic specialization, and warnings
  -> exports-scan       collect #[Export] functions (cdylib, staticlib, or phpext)
  -> opt-prop           AST constant propagation
  -> opt-post           prune constant control flow
  -> opt-norm           control-flow normalization
  -> dce                AST dead-code elimination
  -> decl-reach         drop unreachable functions, classes, and methods
  -> ir-lower           AST -> EIR lowering + EIR validation
  -> ir-opt             EIR optimization passes (fixed-point driver)
  -> ir-print           print EIR and stop (with --emit-ir)
  -> codegen            EIR -> target assembly
  -> write-asm          write the generated assembly
  -> source-map         write the .map sidecar (with --source-map)
  -> php-extension-link discover the SDK, compile the adapter, and link a PHP module
                        (with --emit phpext; then stop)
  -> runtime-cache      build/reuse the prebuilt runtime object
  -> assemble           assembler: assembly -> object file
  -> link               linker: object files -> binary
```

## Front end: source to checked AST

- **read / classify / tokenize / parse** — every physical file is classified
  independently. `.lfc` starts in code mode with no tags; every other suffix
  retains tagged-PHP behavior. The [Lexer](../internals/the-lexer.md) turns the
  source into tokens and the [Parser](../internals/the-parser.md) builds the AST.
- **magic-constants** — magic constants such as `__DIR__` and `__LINE__` are
  substituted before any later pass sees them.
- **strict-PHP audit** — with [`--strict-php`](cli-reference.md#strict-php-mode),
  each freshly parsed PHP-mode AST is audited and every elephc-only construct is
  reported before any later pass runs. Included and autoloaded files are
  classified where they are parsed (inside resolve / autoload-run); LFC and
  compiler-injected source are exempt. Supported generic PHPDoc annotations are
  applied per physical file after this audit, so annotated PHP remains accepted
  in strict mode while its templates still drive compilation.
- **conditional compilation** — `ifdef` branches are resolved using the symbols
  passed with [`--define`](linking-and-conditional-compilation.md#conditional-compilation).
- **goto lowering**: each file's `goto` statements and labels are validated and
  rewritten into loops and `continue`, so the passes below only ever see
  structured control flow. Invalid jumps are reported here with PHP's wording.
- **filter-prelude** runs before other PHP preludes are injected. It detects
  [Filter](../php/filter.md) use in the user program, including opaque eval,
  honors `--with-filter`, and installs request-input initialization where needed.
- **resolve / prelude injection / name-resolve** — `include`/`require` are
  resolved, declarations are discovered, and demand-loaded PHP preludes for PDO,
  mysqli, timezone introspection, `DateTimeZone::listIdentifiers()`, `var_export()`,
  OPcache, image processing, incremental hash contexts, curl, XML/XMLWriter/SimpleXML,
  [tidy](../php/tidy.md), [Zip](../php/zip.md), [PostgreSQL](../php/pgsql.md),
  fileinfo, [FTP](../php/ftp.md), [readline](../php/readline.md), `pack()`, libc locale queries, `preg_grep()`,
  the [DOM HTML subset](../php/dom-html.md),
  object-cast `stdClass`, and the PHP version/SAPI surface are injected only
  when referenced. The web runtime
  prelude is injected
  with `--web`, and namespace/`use` rules rewrite references to fully-qualified
  names. After autoload insertion, DOM usage is checked again so newly loaded
  classes receive the same declarations before type checking. Every included
  and autoloaded file is lexed with its own source identity, so statements at
  the same line and column of two files never share a checker result, and a
  diagnostic raised inside such a file names it.
- **extension-prelude**: reads the project's hosted PHP extension declarations,
  resolves their built surfaces and injects wrappers before name resolution.
  Unused wrappers remain eligible for declaration reachability pruning. See
  [Hosting PHP extensions](../beyond-php/php-extensions.md).
- **apm-prelude**: in a build that carries transaction monitoring
  (`--with-apm` or `--with-monitoring`), wraps Symfony Messenger's
  `Worker::handleMessage` and every boundary named by `--apm-transaction` so
  each call counts as a transaction. It runs after autoload insertion because
  those boundaries mostly live in vendor classes. See
  [Transaction monitoring](../beyond-php/apm.md).
- **func-args** — rewrites `func_num_args()`, `func_get_args()`, and
  `func_get_arg()` into a hidden variadic parameter plus ordinary PHP operations.
  This happens after autoloading but before manifest baking, optimization, and
  checking, so those later passes see the desugared callable shape.
- **autoload-prelude-probe**: the autoload pass runs after name resolution, so
  a prelude needed only by an autoloaded file would be missed. When autoload
  rules exist, a probe (`src/autoload/prelude_probe.rs`) first runs name
  resolution and the autoload pass on a copy of the program, checks the PDO,
  mysqli, timezone, image, hash, tokenizer, curl, XML, fileinfo, FTP, readline, `var_export`,
  web-environment, Random, BcMath, GMP, `DateTimeZone::listIdentifiers`,
  `preg_grep()`, and Core `WeakMap`/`WeakReference` detectors against
  the result, and restores the thread-local source IDs
  and anonymous-class counter. Process-global synthetic spans and include
  temporaries stay monotonic, so discarding a probe cannot recycle identities
  allocated by another compilation thread. The real pass injects the detected
  preludes with fresh global identities. The OPcache/INI (`ini_get`, `ini_set`,
  `ini_get_all`, `opcache_*`) and version (`zend_version`, `php_sapi_name`,
  `ini_restore`) preludes decide per function, so the probe reports each of
  those names the autoloaded files reference. Every included and autoloaded
  file gets its own source identity, which is how diagnostics name the file
  they come from. Detectors recognize rewritten helper names such as
  `__elephc_array_rand` and `__elephc_list_identifiers`. Public prelude function
  names also participate in PHP's global namespace fallback through the shared
  builtin contract, even when an autoloaded file is resolved independently of
  the injected declarations. Local declarations and explicit imports retain
  their normal precedence. An unresolved local function candidate is retained
  until the target-folding pass can choose its fallback using the complete
  post-autoload declaration inventory.
- **opcache-manifest-bake** — after autoload insertion and argument-introspection
  desugaring, replaces the placeholder OPcache manifest with the complete
  entry/include/autoload file set before constant folding and emits any preload
  warning against that complete set.
- **typecheck**: the [Type Checker](../internals/the-type-checker.md) runs with
  `src/generics.rs` to a specialization fixed point. Each reachable template
  becomes an ordinary concrete declaration before AST optimization and EIR
  lowering. This work shares the `typecheck` timing label; it has no separate
  backend pass. The checker validates types and emits warnings. By default an
  untyped local may retype
  (with a warning) instead of failing; with
  [`--strict-locals`](cli-reference.md#strict-locals-mode) an incompatible
  local retype is a compile error instead.

### Which classes the compiler takes from a Composer project

Without the interpreter linked, a program cannot load a class it did not compile, and a framework names
classes no code reference shows: it lists a directory and builds the names from
the file names. So in a Composer project the autoload pass starts from more than
the entry program:

- every production class of the project's own `autoload` section (Symfony's
  `FileLoader::findClasses()` registers all of `src/` as services);
- every dependency class matched by a directory registration in the compiled
  code, `load('Vendor\\Ns\\', $dir.'/*Validator.php')` or
  `registerClasses($definition, 'Vendor\\Ns\\', $dir.'/*')`: the namespace
  prefix and the file-name pattern of the glob select the classes;
- the class names the code builds from `static::class` and literals, returned
  ones included (`return static::class.'Validator';`).

The rest of a dependency is compiled only when something reaches it, so an
unused component costs no build time and no binary size. No option is needed.

### Class files left to the runtime autoloader

php parses a class file only when something asks for the class; a native
compile takes every class the program can reach, including ones a request never
touches. So when the program loads PHP at run time (it registers an autoloader,
as every Composer application does), a class file elephc cannot compile yet is
**handed back to the runtime autoloader** instead of failing the build. Its
classes are then included at run time and executed by the embedded interpreter,
exactly as php would load them. Each hand-back is reported:

```text
warning: autoload: '…/vendor/foo/Bar.php':134:26 could not be parsed (…); its classes are not compiled and are loaded at run time by the autoloader instead
warning: autoload: '…/vendor/foo/Baz.php' is not compiled (<first checker error>); its classes are loaded at run time by the autoloader instead
warning: autoload: '…/vendor/foo/Qux.php' is not compiled (the backend cannot lower `Qux::m`: …); …
```

- It applies to files the autoload pass loaded for a class and to classes an
  `opcache.preload` file named; the entry program, its static includes and
  Composer's eager `files` still fail the build.
- A file is handed back when the parser refuses it, when the checker raises an
  error inside one of its classes, or when the backend cannot lower one of its
  bodies. A class extending, implementing or using a handed-back class follows
  it, since a compiled class cannot inherit from one the runtime supplies.
- A backend refusal is found after the checker has accepted the program, so the
  compiler then runs again once with those files handed back from the start
  (`note: recompiling with N class file(s) left to the runtime autoloader`).
- Interpreted classes run slower than compiled ones. The warnings are the list
  of what elephc does not compile yet, ranked by how much of the program sits
  behind each one.

## Middle: AST optimization

The AST optimizer runs PHP-preserving rewrites that are naturally expressed over
syntax: **opt-fold** (CLI superglobal seeding and constant folding), **opt-prop** (constant propagation),
**opt-post** (constant control-flow pruning), **opt-norm** (control-flow
normalization), **dce** (dead-code elimination), and **decl-reach**
(whole-program declaration reachability). The last pass removes unreachable
functions, classes, and methods and reconciles checked method/vtable metadata
before EIR lowering. It remains conservative around `eval`, dynamic calls,
`unserialize`, and Reflection. The forced preludes `--with-pdo`, `--with-mysqli`,
`--with-tz`, and `--with-image` are roots; `--web` keeps only the web surface
reachable from its bootstrap and user program. See
[The Optimizer](../internals/the-optimizer.md). These always run; they are not
behind a flag.

## Back end: EIR and code generation

- **ir-lower** — the checked AST is lowered into EIR, elephc's PHP-shaped
  intermediate representation, then validated once for structural, type,
  dominance, ownership, and effect invariants. See
  [The EIR Design](../internals/the-ir.md).
- **ir-opt** — the [EIR optimization passes](optimization.md#eir-optimization-passes)
  run a fixed-point driver over each function: identity arithmetic folding,
  local peephole rewrites, scalar local promotion, immutable-local load classification, checked-integer
  sinking, canonical loop optimization, integer range and induction-variable analysis, boxed checked-numeric
  chain fusion, constant folding,
  common-subexpression elimination,
  loop-invariant code motion, CFG-aware dead-instruction elimination, dead-store
  elimination, branch simplification, and concat scratch-state optimization.
  After the module fixed point, eligible self/mutual tail recursion becomes EIR
  loops, scalar passes optimize those loops, and fresh numeric assignment
  ownership is finalized without restarting representation-changing passes. In
  debug/test builds the function is re-validated after every pass. This phase
  can be turned off with [`--no-ir-opt`](optimization.md#eir-optimization-passes).
- **ir-print** — only present with [`--emit-ir`](output-and-diagnostics.md#--emit-ir);
  formats the optimized or unoptimized EIR textual form, prints it to stdout,
  and stops before runtime preparation or code generation.
- **codegen** — EIR is lowered to target assembly through the default backend,
  including late target-aware instruction selection and machine peepholes.
  See [The Code Generator](../internals/the-codegen.md).
- **write-asm / source-map** — the generated assembly and optional source-map
  sidecar are materialized before runtime-object preparation.
- **php-extension-link**: for [`--emit phpext`](../beyond-php/phpext.md),
  discovers and probes the selected PHP 8.5 SDK, compiles the Zend adapter, and
  links the loadable module. This producer path stops here instead of using the
  standalone runtime-cache, assemble, and link phases below.
- **runtime-cache** reuses an assembled object for identical runtime assembly
  on the same target. A request alias lets repeated builds skip assembly
  generation too. A compiler rebuild may require regenerating the assembly to
  find the existing object. See
  [The Runtime](../internals/the-runtime.md).

## Tail: assemble and link

The generated assembly is written out and assembled into an object file. Only
on a final-link path, logical [managed native
requirements](native-dependencies.md) are resolved read-only from the project
lock and verified cache receipts. Those exact archives, the cached runtime
object, bridge inputs, and any [extra
libraries](linking-and-conditional-compilation.md) become one typed ordered link
plan for the final binary. This resolution does not install or repair packages
and is folded into the untimed setup immediately before the `assemble`/`link`
timing labels.

## Inspecting intermediate stages

You do not have to run the whole pipeline. Several flags stop early or dump an
intermediate artifact:

- [`elephc check` / `--check`](output-and-diagnostics.md#elephc-check-and---check) normally runs the front end
  only; when `#[Export]` is present it also lowers EIR and runs library and PHP
  extension call-graph safety without emitting code.
- [`--emit-ir`](output-and-diagnostics.md#--emit-ir) prints EIR (after `ir-opt`) and stops.
- [`--emit-asm`](output-and-diagnostics.md#--emit-asm) writes assembly and stops before
  runtime-object preparation, native assembly, or linking.
- [`--timings`](output-and-diagnostics.md#--timings) prints how long each phase took.
