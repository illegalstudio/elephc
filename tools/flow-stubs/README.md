# elephc flow-stubs — AOT shims for flow-php/flow's external dependencies

Reusable composer-style stub packages letting an elephc-compiled flow-php/flow
project resolve every **external** symbol its core ETL references at compile
time, with no composer install for those libraries. Built empirically for bead
`elephc-b7o0.5` against flow-php/etl `1.x-dev` (split `8746c01`, identical to
monorepo `1.x`) and PHP 8.5.10 (`/opt/homebrew/bin/php`) as the differential
reference.

**Prime directive: 100% php-src compliance.** Nothing here invents behavior.
Every shim states its compliance contract in its file header; anything that
could not be verified is documented as a known gap instead of being papered
over.

## Layout

Mirror this directory into a project's `vendor/` (elephc scans
`vendor/<vendor>/<pkg>/composer.json`, exactly two levels deep):

```
tools/flow-stubs/                  →  <project>/vendor/
├── psr/clock/                     →  vendor/psr/clock/            (interface mirror, psr/clock 1.0.0)
├── psr/simple-cache/              →  vendor/psr/simple-cache/     (interface mirrors, 3.0.0)
├── ramsey/uuid/                   →  vendor/ramsey/uuid/          (type-resolution stubs, 4.10.0 surface)
├── symfony/uid/                   →  vendor/symfony/uid/          (type-resolution stubs, 8.2.3 surface)
├── symfony/string/                →  vendor/symfony/string/       (type-resolution stubs, 8.2.3 surface)
├── brick/math/                    →  vendor/brick/math/           (type-resolution stubs, 1.0.0 surface)
├── elephc-flow-stubs/dom/         →  vendor/elephc-flow-stubs/dom/            (Dom\\ type-resolution stubs, php-src 8.5 ext-dom surface)
├── elephc-flow-stubs/composer-runtime-api/ → vendor/elephc-flow-stubs/composer-runtime-api/ (DATA-BACKED functional shim, composer-runtime-api 2.2)
├── patches/CompiledMatcher.php    →  project-side patch for vendor/flow-php/telemetry/.../CompiledMatcher.php
└── elephc-flow-stubs/composer-runtime-api/generate-installed-data.php (regenerates InstalledVersionsData per project)
```

Usage:

```bash
rsync -a --exclude README.md tools/flow-stubs/ <project>/vendor/
# one-time, per project state (flow executes InstalledVersions on every data_frame()):
php <project>/vendor/elephc-flow-stubs/composer-runtime-api/generate-installed-data.php <project-root>
# one-time flow-source patch (runtime-dynamic include, see patches/ header):
cp tools/flow-stubs/patches/CompiledMatcher.php <project>/vendor/flow-php/telemetry/src/Flow/Telemetry/Filter/CompiledMatcher.php
# environment prerequisite (elephc's own intl prelude provides Normalizer):
cd <project> && elephc native add icu
```

## The empirical minimal symbol set

Discovered by compiling the basic pipeline
(`data_frame()->read(from_array(...))->filter(...)->withColumn(...)->groupBy(...)->aggregate(sum(...))->collect()->write(to_stdout())->run()`)
and reading elephc's diagnostics iteratively — not by upfront enumeration:

| External symbol | Referenced by (flow source) | Stub |
|---|---|---|
| `Psr\Clock\ClockInterface` | `Runtime/Config.php`, `Runtime/Heartbeat/*`, `Foundation/Clock/*`, DSL `clock()` | verbatim interface mirror |
| `Psr\SimpleCache\CacheInterface` (+`CacheException`, `InvalidArgumentException`) | `Storage/PsrRowsStorage.php` | verbatim interface mirrors |
| `Ramsey\Uuid\UuidInterface`, `Ramsey\Uuid\Uuid` | `types/Value/Uuid.php`, `types/Type/Logical/UuidType.php`, `TypeDetector.php`, `InstanceOfTypeNarrower.php`, `ETL/Functions/Uuid.php` | type-resolution stubs (loud) |
| `Symfony\Component\Uid\Uuid`, `UuidV4`, `UuidV7`, `Ulid` | same files + `ETL/Functions/Ulid.php` | type-resolution stubs (loud) |
| `Brick\Math\BigNumber/BigDecimal/BigInteger/RoundingMode` + `Exception\{MathException,DivisionByZeroException,RoundingNecessaryException}` | `ETL/Foundation/Calculator/Calculator.php` (only file) | type-resolution stubs (loud) + one documented divergence |
| `Symfony\Component\String\{u,s,b}()` + `AbstractString/AbstractUnicodeString/UnicodeString/ByteString/CodePointString/TruncateMode` + `Slugger\{SluggerInterface,AsciiSlugger}` | ~30 scalar function files via `ScalarFunctionChain` return types | type-resolution stubs (loud) |
| `Dom\{Node,Document,Element,HTMLElement,CharacterData,HTMLDocument,XPath,NodeList,NamedNodeMap,Attr}` | 22 files (DOM/HTML scalar functions, schema definitions, physical column types, `types/Type/Native/StringType.php`) | type-resolution stubs (loud), signatures mirrored from php-src 8.5.10 via reflection |
| `Composer\InstalledVersions` | `telemetry/PackageVersion.php` — **executed on every `data_frame()`** via `ConfigBuilder::__construct` | **data-backed functional shim** (see below) |
| `Normalizer::NFC` (ext-intl) | `ScalarFunctionChain::stringNormalize()` default param, `StringNormalize.php` | **NOT stubbed** — elephc's own intl prelude provides it (see Known gaps) |

Bead-listed deps **not needed** by this basic pipeline: `Composer\Semver\VersionParser`
(nothing references it), `Symfony\Component\Uid\UuidV1/V3/V5/V6/V8`, most of
ramsey/uuid and symfony/string (only the referenced surface is mirrored).
`sortBy` is excluded (blocked on by-ref spread, bead `elephc-qynox`).

## Compliance contracts

Three shim classes, each verified differently:

1. **Verbatim interface mirrors** (`psr/clock`, `psr/simple-cache`): interfaces
   declare no behavior; signatures copied from the real packages. Verified:
   implementations compile and run under elephc with outputs identical to
   php-cli + real interfaces (modulo two elephc *engine* gaps reproduced
   without any stubs — see Verification).

2. **Type-resolution stubs with loud-failure bodies** (`ramsey/uuid`,
   `symfony/uid`, `symfony/string`, `brick/math`, `Dom\*`): signatures mirror
   the real libraries (verified against real package sources / php-src 8.5.10
   reflection); every method body throws a documented `LogicException` instead
   of returning a silently-wrong value. Compliance rests on **non-execution**:
   - Reference-side proof: patching the *real* `brick/math` `of()` and
     `symfony/string` `u()/s()/b()` to throw leaves the reference pipeline's
     stdout byte-identical — those libraries provably never execute in this
     pipeline (same flow source runs in both environments).
   - Compiled-side proof: all 20 stub entry points were compiled into a native
     binary and each throws its catchable, documented `LogicException`
     (loud-failure contract verified end-to-end).
   - `ramsey/uuid` and `symfony/uid` are not even installed in the reference
     vendor tree, so no object of those types can exist there; every
     `instanceof`/`is_a` guard involving them answers `false` in both
     environments.

3. **Data-backed functional shim** (`Composer\InstalledVersions`): flow
   *executes* this on every pipeline run (`ConfigBuilder` →
   `PackageVersion::get('flow-php/etl')` — proven by a throw-patch divergence
   experiment), so a loud stub would break compliance. Instead the shim
   mirrors composer's own mechanism: package metadata is embedded at build
   time (`InstalledVersionsData`, generated from the project's
   `vendor/composer/installed.json` by `generate-installed-data.php`) and every
   method is a pure lookup with the real implementation's semantics. **Verified
   byte-identical** against the real composer-runtime-api across 12 query
   outputs (isInstalled incl. dev-requirement variant, getPrettyVersion,
   getVersion incl. composer's `1.9999999.9999999.9999999-dev` normalization,
   getVersionRanges, getReference, getInstalledPackages count,
   getInstalledPackagesByType count, getRootPackage, and the
   OutOfBoundsException message for missing packages).

## Known divergences and gaps (documented, not papered over)

- **`Brick\Math\BigDecimal::hasNonZeroFractionalPart()`** exists in the shim but
  not in real brick/math 1.0.0 (the version in the reference tree *and* flow's
  own composer.lock). elephc cannot compile flow's `method_exists()`-guarded
  call unless the method exists on the type, so the shim declares it — making
  `method_exists()` answer `true` in the compiled binary where the reference
  answers `false`. Both branches express the same predicate per flow's intent,
  and the exact-arithmetic path never executes in this pipeline
  (`sum()` defaults to `exact: false`, which uses native Neumaier-compensated
  arithmetic; `multiply` takes its native int fast path). Any pipeline
  executing exact arithmetic must swap in real brick/math. (Documented in the
  file header.)
- **`class_exists('Ramsey\Uuid\Uuid')` / `class_exists('Symfony\Component\Uid\Uuid')`**
  answer `true` in the compiled binary (stubs present) where the reference
  environment (packages absent) answers `false`. flow's `Functions/Uuid.php`
  branches on these (file-level guard + `generateV4()/generateV7()`). Pipelines
  executing flow's `uuid()`/`ulid()` DSL functions diverge; the basic pipeline
  never loads that code at runtime (reference proof: the file-level guard
  would throw at load in the reference, and the reference run succeeds).
- **`Normalizer` is deliberately NOT stubbed.** elephc ships a real ICU-backed
  intl prelude (`src/intl/mod.rs` `build_normalizer_class`,
  `src/intl/class_constants.rs`) whose `Normalizer` constants were verified
  identical to PHP 8.5.10 ext-intl (FORM_D=NFD=4, FORM_KD=NFKD=8, FORM_C=NFC=16,
  FORM_KC=NFKC=32, FORM_KC_CF=NFKC_CF=48). Referencing `Normalizer` triggers
  elephc's intl detection, which requires the managed `icu` native package
  (`elephc native add icu` in the project directory) at link time — an
  environment prerequisite, not a stub matter. A userland stub would conflict
  with the builtin prelude (user packages cannot shadow builtins).
- **`Dom\XMLDocument` is deliberately NOT stubbed.** elephc ships it as a
  builtin prelude class (extends legacy `\DOMDocument`); user packages cannot
  shadow builtins. flow's `XmlElementPhysical.php` calls
  `XMLDocument::createEmpty()`, which the prelude declaration does not declare
  — an elephc-side gap (bead `elephc-b7o0.4` territory: add `createEmpty` to
  `modern_dom_declaration()`), not fixable from a stubs package.
- **Mechanical deviations** (reflection-visible only, never executed): stub
  subclasses flatten some real hierarchies (`Ulid` vs `AbstractUid`,
  `UuidV4::v4()` declared on the class instead of the base), abstract methods
  are concrete on `AbstractString`, `InstalledVersions` reads its data from a
  class instead of `include __DIR__.'/installed.php'`, `satisfies()` is absent
  (needs composer/semver), `getRawData()`'s deprecation trigger is not mirrored.
  Each is documented in its file header.

## Verification evidence (summary)

| Check | Result |
|---|---|
| Reference pipeline stdout (php-cli 8.5.10 + real vendor) | baseline captured (`+---------+-----------+ ... 2 rows`) |
| Reference + real brick/math `of()` patched to throw | byte-identical → brick/math never executes |
| Reference + real symfony/string `u()/s()/b()` patched to throw | byte-identical → symfony/string never executes |
| Reference + real `InstalledVersions::isInstalled` patched to throw | **diverges** (stack: `data_frame()` → `ConfigBuilder` → `PackageVersion::get`) → InstalledVersions DOES execute → data-backed shim required |
| InstalledVersions shim vs real composer API (12 query outputs) | **byte-identical** |
| Clock/Cache interface implementations, elephc vs php-cli | identical except 2 elephc engine gaps reproduced without stubs (print_r on `iterable`-typed values; `get_parent_class(string)` not autoloading PSR-4 classes) |
| Dom `instanceof`/`class_exists`/hierarchy, elephc vs php-cli real ext-dom | byte-identical (`false`×5, `true`×2, `Dom\Element`, `Dom\Document`) |
| Loud-throw contract, 20 stub entry points in a compiled binary | all throw catchable documented `LogicException` |
| Basic pipeline compiles under elephc with these stubs | **BLOCKED** — 1304 unique errors remain, all in elephc compiler gaps with flow's own code (see bead `elephc-b7o0.5` notes for the full inventory); zero unresolved external-symbol errors |

## Current compile status (why the pipeline does not build yet)

With this package installed, **every external-symbol diagnostic is resolved**.
The remaining 1304 unique errors are elephc compiler gaps with flow's own
code, dominated by: generics invariance on `Type<T>` parameters (297 root +
87 cascade), generics variance on `Definition::merge` `@template-covariant`
(15 root + 249 cascade), trait-`$this` typed as generic `object` (132),
missing/over-strict builtins (`pack()` 21, `array_merge` arity 13,
`array_keys` 11, `array_combine` 10, `array_unique` 7, `str_replace` array
`$search` 3), `yield from` Generator limitation (21), AOT reflection
literal-only class names (6), `Normalizer::NFC` without the icu package (3),
`Dom\XMLDocument::createEmpty` prelude gap (1), and assorted checker
strictness on `mixed`. A minimal `read()+collect()->run()` pipeline produces
the same count — the blockers live in flow's always-loaded files
(`autoload.files` DSL functions, `array_dot.php`) and core runtime, not in
pipeline operations. Full inventory with file:line evidence: bead
`elephc-b7o0.5` notes.
