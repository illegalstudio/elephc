# Repository plans and working specifications

Reviewed on 2026-12-24 against code candidate `c94c4bd0b9` (release 0.27.13).
This index distinguishes remaining work and retained specifications.
Implementation status comes from source, merged Pull Requests and recorded
integration evidence.

## Active follow-up work

| Plan | Remaining scope |
|---|---|
| [Register allocation](eir-06-linear-scan-register-allocator.md) | Position-specific allocation, interval splitting and spill/reload transitions. The default linear-scan allocator is already shipped. |
| [Core ownership and callables](core-final-review-fixes.md) | Dynamic reference-return transfer and retained descriptor/interface reports. Consolidates both former Core logs; PR #893 is merged. |
| [Eval and Magician](elephc-eval-magician-plan.md) | Magician parses with the shared `elephc-chopper` syntax crate since PR #2443, so the grammar-corpus items need their scope re-checked. Dynamic-name boundaries, lexical specialization and further literal AOT families remain. |
| [Eval compile time](eval-compile-time.md) | The reduction shipped in PR #2336. Exact-head CI timing evidence and the reassessment of the raised nextest deadlines remain. |
| [Mbstring qualification](mbstring-extension.md) | Exact probe-to-test mapping and remaining ownership/strictness/host qualification. All 65 baseline function bindings are shipped on both backends. |
| [Native dependencies](native-dependencies-v1.md) | Explicit future providers, cache migration decision and recipe-revision diagnostics. Managed dependencies v1 is shipped with 18 catalogued packages. |
| [Native test runner](elephc-test.md) | The runner, the assertion contract and the testing prelude are shipped (PR #1903). It stays as the design that `docs/beyond-php/testing.md` and `src/testing_prelude.rs` cite, with the deferred assertion specialization. |
| [PDO parity](pdo-full-maintained-php-parity.md) | Broader registry migration, unintended common divergences and proprietary-client/cross-target live qualification. Holds the frozen driver matrix. |
| [PhpStorm plugin](phpstorm-plugin.md) | Unimplemented IDE proposal; SDK choice, language integration and qualification remain open. |
| [proc_open family](proc-open.md) | The family is shipped (PR #2287). `pty` descriptors, eval support, the `get_resources('process')` filter and the `php://memory` descriptor warning remain. |
| [SimpleXML](simplexml.md) | SimpleXML is shipped (PRs #2060 and #2269). The four deferred items of the generalized native-reference follow-up remain. |
| [ext/standard completion](standard-extension.md) | 499 of 545 functions are native. `get_browser`, the rest of the operating system, network and web SAPI groups, the two standard classes, `compact`/`extract`, eval parity and signature parity remain. |
| [Optional-parameter widening](optional-parameter-widening.md) | Instance overrides and interface implementations are shipped (PR #2295); static-method widening, appended variadics, required-to-optional and `mixed`-receiver arity follow-ups remain. |

Detailed execution plans, current task ownership and investigation evidence also
live in Code Journal. The individual files link the relevant plan/task IDs.

## Retained working specification

[iOS target and library ABI](ios-target.md) describes shipped behavior and host
integration. It was deliberately moved into `.plans` and is still referenced by
the SwiftUI examples. Keep its stable path; it is a working specification with
separate host/device qualification and library-boundary follow-ups.

## Retained source reproducers

[Mbstring/eval probe inventory](mbstring-probes/README.md) describes all 12
retained PHP sources and their related permanent coverage. A matching class
name or partial lexer case is insufficient evidence to delete a reproducer.
Keep each source until its exact output, mutations, cleanup and failure behavior
are preserved in a permanent regression or resolved with current evidence.

## Completed-plan history and maintenance

Completed and superseded planning records are removed during release
preparation; their contents stay in Git history:

| Cleanup | Removed | Last commit that holds them |
|---|---|---|
| 2026-10-20 | 46 records; the second Core log was merged into its surviving backlog | `54c5c3332e` |
| 0.27.4 release | The release-preparation records | `3f0b24ad70` |
| 0.27.13 release | 28 records whose work merged or was superseded | `cecbcbaefd` |

```bash
git show <commit>:.plans/<original-filename>.md
```

Use permanent `docs/` pages for shipped contracts and update live references
when retiring a plan. Preserve immutable historical learning records. New or
continued plans should state their source baseline, remaining decisions and
acceptance criteria; move historical terminal transcripts out of the active
backlog by retaining them in Git or Code Journal. Keep generated binaries,
assembly, logs and temporary files out of this directory.
