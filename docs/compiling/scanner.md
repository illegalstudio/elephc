---
title: "Scanner: capability report"
description: "elephc scan reports what a PHP program needs from elephc before any build runs: managed packages, capability flags, and the blockers the frontend proves."
sidebar:
  order: 2.5
---

`elephc scan` analyzes a source file with the compiler's real frontend (tokenize, parse,
include resolution, the autoload prelude probe) and reports what a full `elephc build`
will need, without running codegen, assembling, or linking. It answers "what stands
between this program and a successful build?" before an expensive build attempt, and it
never produces an artifact.

```bash
elephc scan app.php
```

## What the report says

`scan` runs the compiler's full analysis path — tokenize, parse, include resolution, the
autoload prelude probe, every prelude injection decision, and the complete type checker —
without codegen, assembling, or linking. Findings are grouped by severity:

- **blockers** — a full build is proven to fail. The PHP profile floor, the type
  checker's aggregated bundle (every refusal of the checker's own set becomes one
  blocker finding with its `file:line:col` site), and the EIR lowering's refusals:
  lowering records every refused shape across all of its phases, and scan reports each
  one instead of aborting at the first — a single report names both the unsupported
  reference binding in `a()` and the one in `b()`. The report is still printed in full
  and the scan exits by its `--fail-on` threshold (never a stderr-only dump). Validation
  failures carry no span and are reported with the function name when lowering retained
  it.
- **packages** — the program uses a capability that needs a managed native package. The
  capability itself is detected exactly the way `build` detects it (the same prelude
  detectors and the same shared builtin-contract requirements), and `build` refuses to
  link until the project declares the package. A multi-package need is a shell sequence
  (`elephc native add libmagic && elephc native add pcre2`), because `native add` takes
  exactly one package. The typed link plan is also consulted at the end of lowering, so
  runtime features such as `oniguruma` (mbstring regex) and `pcre2` (regex/MIME) are not
  missed. Packages already declared in the project manifest are not repeated; when the
  lock is stale the report names `elephc native install --target <target>` instead.
- **stubs** — constructs that compile and then throw at run time, attributed to the
  referenced member when the program names it (an unsupported `Imagick::distortImage()`
  call on an `Imagick` receiver, for example). A method stub needs a correlated
  `(class, method)` receiver pair: a class seen in one place and a same-named method on
  an unrelated variable are not enough. The manifest is generated from the sources that
  carry the stubs by `scripts/scanner/emit_stub_manifest.py`, and an audit re-derives
  every row — messages included — so it cannot drift. Method-call spans join a later
  version; today method stubs attribute to the manifest message itself. The current
  manifest is image-only: the curl constant extraction is ready but its per-option arm
  no longer exists, so it derives no rows and the audit pins that empty set.
- **unscannable** — files the report could not analyze. An included file that fails to
  parse is recorded with its diagnostic and every file on the include chain above it is
  withheld ("analysis withheld, because … failed to parse"). A withheld file's executable
  statements are skipped and blockers whose span belongs to it are filtered; its parsed
  declarations stay visible so a healthy caller can still resolve them. The rest of the
  closure keeps its full report instead of one diagnostic hiding the other thirty files.
  The entry file itself, and a scan whose entry fails to parse, still abort with the
  compiler's diagnostic (exit 1).

Every finding carries a `kind[site]: message` diagnostic line in the compiler grammar,
with the first attributed call site when the program itself spells the use, and an
`autoload` label when only composer-autoloaded vendor source reached the capability.

```
$ elephc scan app.php
Scan app.php
  5 files in the file closure · 5 scanned · 0 withheld
  PHP 8.5 · macos-aarch64 · strict_php off · schema_version 1
  scope: full analysis (frontend + type checker) · capability sweep

▸ packages · 1
• package[src/Http.php:14:5]: curl_* requires the managed package(s): curl
  help: declare it with 'elephc native add curl'

Result: 1 package · 0 blockers · 0 unscannable · 0 stubs
Compiles as: elephc build app.php
Declare first: elephc native add curl
exit 0 (--fail-on=blocking)
```

The file closure includes the entry, resolved includes and Composer-autoloaded files. A
separate `N composer-autoloaded files analyzed` line appears when the autoload pass loaded
any. Packages declared in the manifest are not repeated by `Declare first`; a manifest
whose lock is stale instead reports `elephc native install --target <target>`. While a
blocker or unscannable finding exists, the verdict line reads `Build after fixes:` rather
than claiming the current tree compiles.

Sections open with the tier a build meets first (`packages`), and the counts follow that
order, singular when one finding carries the tier. Glyphs, section rules and `help:` lines
follow stdout: an interactive stdout gets them, while a piped stdout (or `--quiet`) is
byte-stable and decoration-free. `--color` and `NO_COLOR` control the palette only, and
`--ascii` swaps the glyph set.

In a terminal, the metadata is muted, the tier marker is the Ember orange, the finding and
its `help:` line are blue and grey, and the exit badge is green or red by result:

![The scan report in an interactive terminal: orange tier marker, blue finding and help, muted context, green exit](../images/scan/report-cli.png)

## Report page

`--html PATH` projects the same payload into one self-contained page: styles and script
are inline, the only image is the brand mark embedded as a data URI, and the page makes no
network request. The header carries the entry file, the PHP profile and the scan progress,
followed by the tier view switcher and the overflow menu.

![The scan report page: brand header, tier view switcher, file sidebar and the four finding tables](../images/scan/report-page.png)

The sidebar lists the files carrying findings, plus the entry, sorted by the worst
finding each file carries, and selects one as a filter. Composer-autoloaded findings are
labelled `autoload` and are not turned into a pseudo-file. A finding row expands to the site's source line and
the same `help:` hint the terminal prints; clicking the bold file name opens the full path
in a band under it, so long paths never crowd the finding table. The bottom bar carries
the compile command, the required `elephc native add`, the per-tier counts and the exit
badge.

![The scan report overflow menu: start over, the five views, the Auto/Light/Dark theme and the keyboard shortcuts entry](../images/scan/report-menu.png)

The page follows the system theme by default; Auto, Light and Dark are also selectable from
the menu and remembered per site.

![The scan report page in the Dark theme](../images/scan/report-page-dark.png)

Keyboard shortcuts match the menu: `a` all findings, `b` blockers, `u` unscannable, `s`
stubs, `p` packages, `/` focuses the search box, `r` starts over, `?` toggles the shortcut
dialog, and `Esc` closes the dialog/menu or clears the active filters. The selected view and file are
also written to the URL hash (`#tier=…&file=…`), so a filtered report can be shared as a
link; the search box filters the visible rows live.

## Options

| Option | Description |
|---|---|
| `--json PATH` / `--json=PATH` | Write the machine-readable report to `PATH` (stable `schema_version 1`) instead of only stdout. |
| `--html PATH` / `--html=PATH` | Write the self-contained report page to `PATH`: the same payload as `--json`, rendered inline (no external asset), in the monitor page's conventions — the brand mark, an icon view switcher per tier, an overflow menu (views, Auto/Light/Dark theme, keyboard shortcuts), a findings sidebar sorted by severity, expandable rows carrying the site's source line and its `help:` hint, hash deep links (`#tier=…&file=…`), and the verdict bar with the compile command, the required `elephc native add`, and the exit badge. |
| `--fail-on KIND` / `--fail-on=KIND` | Exit `2` when findings reach this severity: `blocking` (default), `stub`, or `advisory` (any finding). |
| `--target`, `--php-version`, `--with-*`, `--define`, `--ini` | Shared compile options, honored everywhere a capability decision reads them. Scan accepts build flags but refuses artifact and inspection/profiling options (`--web`, `--emit`, `--emit-ir`, `--emit-asm`, `-o/--output`, `--check`, `--timings`, `--report-generics`, `--heap-debug`, `--source-map`, `--debug-info`, `--keep-symbols`, `--counters`, `--gc-stats`, the monitoring flags): a scan produces no artifact. `--json` and `--html` are refused when the destination would overwrite the entry, an included/autoloaded source or each other. |

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Nothing met the `--fail-on` threshold. |
| `1` | The scan aborted on a fatal pipeline diagnostic (bad parse, unresolvable include). The compiler's own error line is printed first. |
| `2` | Findings met the `--fail-on` threshold. |

## Honesty contract

Scan runs the compiler's own analysis path and never invents a support rule. The type
checker's aggregated refusals become blocker findings (one per site), the EIR lowering's
per-function refusals are collected instead of aborting, and the scan exits by its
`--fail-on` threshold. A report without findings is a capability statement ("nothing the
pipeline proves is missing"), not a verdict over everything an artifact could exercise:
`build` remains the artifact author of record.

**Migration** — `elephc check` was folded into `elephc scan`. The token is answered
with a migration hint; the legacy `--check` build flag keeps working for process-level
suites and prints the compiler's own `Checked '…'` line, exactly as before.

Example: `examples/scan/main.php` shows a program the scanner flags.
