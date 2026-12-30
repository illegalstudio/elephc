# Contributing to Elephc

First of all, thank you for considering contributing to Elephc! ❤️

Every contribution matters, whether it's fixing a typo, improving documentation, reporting a bug, or implementing a new feature.

## Before You Start

If you're planning to work on a significant feature or architectural change, please open an issue first so we can discuss the design before implementation.

This helps avoid duplicated work and ensures that the proposed solution aligns with the project's long-term direction.

## AI-Assisted Contributions

Contributions created with the help of AI tools are welcome. What matters to us is the quality and correctness of the result, not how it was produced — so the usual expectations still apply: the code must build, be covered by tests, follow the surrounding style, and come with a clear description. Please review anything an AI helps you write as carefully as you would your own work, since you remain responsible for whatever you submit.

## Planning Larger Work

If you're working toward something bigger than a single, self-contained change, we recommend writing a plan before you dive into the code. Plans live in the `.plans` directory of the repository, and every plan in `.plans` must be written in English.

Start each plan with a checklist of the tasks it involves, then follow it with the detailed implementation notes for each of them. Keeping the task list up front makes the plan's progress easy to verify at a glance — whether it's complete is simply a matter of checking which tasks are marked done.

Leave your plan in the repository until the work it describes is entirely finished. You don't have to land everything in one Pull Request: a plan may be split across several PRs, as long as the test suite stays green at every step. Once a plan is complete, the maintainers will clear it out during periodic cleanups, so there's no need to remove it yourself.

## Reporting Bugs

When reporting a bug, please include as much information as possible:

* Operating system
* CPU architecture
* Elephc version
* Steps to reproduce
* Expected behavior
* Actual behavior
* Relevant code snippets or logs

A minimal reproducible example is always appreciated.

Security vulnerabilities are the exception: do not report them in a public issue. Follow [SECURITY.md](SECURITY.md) instead.

## Working locally

Do your work on a dedicated branch — one branch per feature or fix — and prefer a
separate **git worktree** per branch so your changes stay isolated from `main` and
from any other work in progress. Worktrees let you keep several branches checked
out at once without stashing or switching back and forth in a single checkout.

Name the branch with a short, descriptive slug behind a type prefix that mirrors
the commit-message prefixes used in this project:

- `feat/` — a new feature
- `fix/` — a bug fix
- `docs/` — documentation only
- `refactor/` — internal restructuring with no behavior change
- `chore/` — tooling, CI, or housekeeping
- `test/` — tests only

When the work tracks a GitHub issue, include the issue number, e.g.
`fix/369-tier2-range-analysis`.

Worktrees can be managed by hand (`git worktree add`), but a small helper makes it
painless. We recommend [`ggw`](https://github.com/illegalstudio/ggw), which
creates and navigates isolated workspaces (git worktrees or copy-on-write snapshots):

```bash
ggw create feat/my-feature      # create the branch and its workspace
cd "$(ggw cd feat/my-feature)"  # enter the workspace
# ... implement your change ...
git commit -m "feat: add my feature"
git push -u origin HEAD         # push the branch and set its upstream
```

To push without entering the workspace, run
`ggw exec feat/my-feature -- git push -u origin HEAD` from outside it. This works
for both kinds of workspace because each retains the `origin` remote. Once the
branch is pushed, open your Pull Request as described below.

### Which assembler the tests use

On macOS AArch64 the compiler assembles in process (the in-tree assembler,
`src/linker/inhouse/`) and hands any listing outside its subset to the system `as`.
The end-to-end test harness goes through the same library entry point
(`elephc::asm_driver`), so `cargo test` exercises it too. Set `ELEPHC_TEST_ASM` to
change that for one run:

- unset: the in-tree assembler with the system assembler as fallback, as the CLI does;
- `ELEPHC_TEST_ASM=system`: the system assembler only (the pre-in-tree behaviour,
  useful to rule the in-tree assembler out of a failure);
- `ELEPHC_TEST_ASM=both`: assemble every listing, runtime object included, with both and
  fail the test if the object bytes differ.

The mode is part of the cached runtime object's file name, so switching it never reuses
an object built the other way. `ELEPHC_ASM_TRACE=<file>` appends one line per in-tree
success or fallback (with the reason) to that file, which is how a whole run is totalled.
CI runs the macOS codegen shards with `ELEPHC_TEST_ASM=both`, so any object the in-tree
assembler writes differently from `as` fails there.
When a change adds an instruction form to `src/linker/inhouse/encode.rs`, add its oracle
case, generated by the real `as`, to `src/linker/inhouse/encode_cases.rs`.

### How the tests link, and where the CPU goes

On macOS arm64 the harness links through the same library entry point as the CLI
(`elephc::libsystem`): the toolchain's real `ld` is called directly and, for links that
need no SDK library besides libSystem, against a cached flat `libSystem.tbd`. See
[Tail: assemble and link](docs/compiling/compilation-pipeline.md#tail-assemble-and-link)
for the rules. Three switches apply to a test run as they do to the CLI:

- `ELEPHC_LIBSYSTEM=sdk`: link against the real SDK only, to rule the stub out of a failure;
- `ELEPHC_LIBSYSTEM_VERIFY=1`: link both ways and fail the test if the outputs differ beyond
  `LC_UUID` and the code-signature blob;
- `ELEPHC_LIBSYSTEM_TRACE=<file>`: append one line per stub link (`stub`) or fallback
  (`fallback`, with the reason) to that file, which is how a whole run is totalled.

`ELEPHC_TEST_CPU_LOG=<file>` appends one line per harness phase of every test:
`cpu <test> <phase> thread_us=<n> child_us=<n>`. `thread_us` is the CPU time of the test's own
thread (the in-process compiler, hashing, cache I/O); `child_us` is the CPU time of the child
processes waited for during the phase (linker, system assembler, the compiled program). Phases
nest (`eir` contains `eir.lower`, `eir.optimize` and `eir.validate`), so add up leaf phases only.
Child time comes from `RUSAGE_CHILDREN`, which covers the whole process, so it is attributable to
one test only when the run is serial: pass `-- --test-threads=1`. Thread time is exact at any
concurrency. For example, the link cost of one module is the sum of the `link` lines' `child_us`:

```bash
ELEPHC_TEST_CPU_LOG=/tmp/cpu.log cargo test --test codegen_tests_data codegen::arrays::indexed -- --test-threads=1
```

Tests are CPU-bound and several sessions often share one machine, so every compile, assemble,
link and run phase first takes a token from a machine-wide pool of lock files
(`tests/support/machine_slots.rs`):

- `ELEPHC_TEST_MACHINE_SLOTS=<n>`: the number of tokens; the default is the CPU count, `0`
  disables the limiter, and it is disabled by default when `CI` is set;
- `ELEPHC_TEST_MACHINE_SLOT_DIR=<dir>`: where the lock files live (default: a per-user
  directory in the temporary directory), to share or isolate a pool;
- `ELEPHC_TEST_MACHINE_SLOT_WAIT_SECS=<n>`: the longest a thread waits for a token before it
  proceeds without one (default 900).

Per-test work directories in the temporary directory (compiled binaries, assembly, objects)
are removed when the test passes (`tests/support/test_dir.rs`); a failing test keeps its
directory and prints the path. `ELEPHC_TEST_KEEP_DIRS=1` keeps every directory.

## Pull Requests

Before opening a Pull Request, please ensure that:

* Your code builds successfully.
* Existing tests continue to pass.
* New functionality includes tests whenever possible.
* Documentation is updated when appropriate.
* Commits are reasonably organized and have meaningful commit messages.
* When the Pull Request addresses an existing issue, reference it in the description.

Please keep Pull Requests focused and self-contained. A Pull Request that solves a single, well-defined problem is far easier to review than a large one that bundles several unrelated changes together.

### Pull Request labels

Pull Requests are classified automatically by the `PR labels` workflow. Its
catalog and matching rules live in `.github/pr-labels.json`, and the classifier
is implemented in `.github/scripts/pr-labels.cjs`.

The workflow runs when a Pull Request is opened, reopened, updated, edited, or
marked ready for review. On each run it recalculates the managed labels and
removes managed labels that no longer match. Contributors therefore do not need
label-management permissions and should not add or remove labels in the
following namespaces by hand:

| Namespace | Meaning | Values |
|---|---|---|
| `type:*` | The intent of the change. Exactly one is assigned from the conventional PR title, falling back to the branch prefix. | `type:feature`, `type:fix`, `type:docs`, `type:refactor`, `type:chore`, `type:test`, `type:triage` |
| `area:*` | The primary compiler or repository components affected by the changed paths. Up to three are assigned. | `area:lexer`, `area:parser`, `area:resolver`, `area:types`, `area:optimizer`, `area:eir`, `area:codegen`, `area:runtime`, `area:memory`, `area:builtins`, `area:web`, `area:magician`, `area:platform`, `area:tooling-ci`, `area:docs`, `area:triage` |
| `target:*` | A target explicitly affected by the title, branch, or changed paths. Target-neutral changes receive no target label. | `target:linux-x86_64`, `target:linux-aarch64`, `target:macos-aarch64`, `target:ios-arm64`, `target:ios-sim-arm64`, `target:windows-x86_64`, `target:wasm32-wasi` |
| `size:*` | Review size derived from the number of changed files and total added plus deleted lines. Exactly one is assigned. | `size:xs`, `size:s`, `size:m`, `size:l`, `size:xl` |
| `scope:*` | Additional review attention for unusually broad changes. | `scope:multi-area` |

Code and package files under `crates/elephc-memoir/` receive `area:memory`.
Memory, web and Magician areas are retained when a PR exceeds the three-area cap.
PRs that change only documentation receive `area:docs`.

The recognized conventional prefixes map directly to type labels: `feat:` and
`feature:` become `type:feature`; `fix:` becomes `type:fix`; `docs:` becomes
`type:docs`; `refactor:` becomes `type:refactor`; `chore:` becomes `type:chore`;
and `test:` or `tests:` becomes `type:test`. A title or branch without a
recognized prefix receives `type:triage`. The title takes precedence over the
branch name, so correcting the title is normally enough to correct the type.

Size labels use the first matching threshold below. Either the file count or
the changed-line count can move a Pull Request into the larger category.

| Label | Threshold |
|---|---|
| `size:xl` | More than 100 files or 10,000 changed lines |
| `size:l` | More than 30 files or 2,000 changed lines |
| `size:m` | More than 10 files or 500 changed lines |
| `size:s` | More than 3 files or 100 changed lines |
| `size:xs` | Everything smaller |

A `target:*` label describes target-specific content; it does not add that
target to the supported-target matrix. The supported-target policy in
`AGENTS.md` remains authoritative.

Some labels require maintainer judgment and are deliberately preserved by the
automation:

- `topic:*` describes cross-cutting semantics. The available labels are
  `topic:php-compat`, `topic:ownership-gc`, `topic:performance`, `topic:abi`,
  `topic:arrays`, `topic:strings`, `topic:closures`, `topic:generators`,
  `topic:fibers`, `topic:regex`, `topic:magic-methods`, `topic:control-flow`,
  `topic:numeric-literals`, `topic:json`, and `topic:errors`.
- `priority:high` is assigned only by maintainers.
- `ci:macos` and `ci:pdo-live` run CI tiers that Pull Requests skip by default; see
  [CI tiers and the merge queue](#ci-tiers-and-the-merge-queue).

The repository-wide labels `bug`, `enhancement`, `duplicate`, `good first
issue`, `help wanted`, `invalid`, `question`, and `wontfix` are reserved for
issue triage. GitHub exposes the same label catalog to issues and Pull Requests,
but these labels should not be used in place of the PR `type:*` labels.

If an automatic label looks wrong, first check the conventional title and the
changed paths. Explain any remaining mismatch in the Pull Request instead of
creating a near-duplicate label; a maintainer can assign an appropriate
`topic:*` label or adjust the classifier rules. Changes to the label catalog or
classification behavior must update `.github/pr-labels.json` and the focused
tests, which can be run with:

```bash
node --test .github/scripts/pr-labels.test.cjs
```

### Draft until it's ready

Open your Pull Request as a **draft** while you are still iterating, and keep it
in draft until you are confident the implementation is complete and correct.

Once you switch it to **ready for review**, please leave the Pull Request
untouched — do not push further changes, and do not rebase or merge `main` into it
to keep it aligned. From that point on the maintainers take over the Pull Request
and will handle reviewing, updating, and integrating it.

### CI tiers and the merge queue

`main` accepts changes through GitHub's merge queue. CI runs in tiers so that Pull Requests
get fast feedback while every supported target is still tested before anything lands. A
`plan` job in `ci.yml` (`scripts/ci/plan_tiers.sh`) selects the tiers and writes its
reason to the run summary. This coordinator owns PR, merge-group and main events,
including the PDO live and PHP SDK suites.

| What | Pull Request | Merge queue | Push to `main` |
|---|---|---|---|
| Host builds, archived tests, doctests and native bridge tests | yes | yes | reuse verified exact-SHA queue outputs, otherwise build and test |
| Repository metadata checks (action pins, audit, ...) | yes | yes | yes |
| Linux x86_64 and ARM64 test matrix, managed native smoke on all three hosts | yes | yes | only if the queue did not test that commit |
| macOS test matrix (non-codegen, CLI, web, codegen, eval, PDO, curl) and the iOS compile and link jobs | with `ci:macos`, or when the PR changes CI scheduling | yes | only if the queue did not test that commit |
| Core live database suites (`ci-test-pdo.yml`: PostgreSQL 16 and MySQL 8.4) | yes | yes | only if the queue did not test that commit |
| Optional-driver live database suites (`ci-test-pdo.yml`: `sqlsrv-oci`, `cubrid-dblib`, `firebird-odbc`, `informix-ibm`) | when the PR changes PDO or mysqli code or `Cargo.lock`, or with `ci:pdo-live` | yes | only if the queue did not test that commit |
| Real PHP 8.5 extension SDK matrix (NTS/ZTS on all three hosts, Valgrind and Apple leaks) | when producer, compiler or SDK inputs change | yes, required by `Build & Test` | only if the queue did not test that commit |
| Benchmark suite | no | no | yes |

The live database suites also run every night. "CI scheduling" means
`.github/workflows/ci.yml`, its `ci-*.yml` reusable workflows, `.config/nextest.toml`,
`scripts/ci/` or `.github/actions/`:
those change how every platform's tests are scheduled, so they run the macOS tier on the PR
itself.

A green `Build & Test` on a Pull Request therefore means the PR tier passed. The macOS tier
and the optional-driver live database suites run when you add the PR to the queue:

1. When the PR tier is green, use **Merge when ready** (or `gh pr merge <number>`), which
   adds the PR to the queue. You do not need to update the branch with `main` first.
2. The queue builds a temporary commit with the latest `main`, the PRs ahead of yours, and
   your PR, and runs every tier on it. That is exactly the commit `main` will point to.
3. When the required checks pass, the queue fast-forwards `main` to that commit. The push
   run that follows on `main` requires all three successful aggregate checks and a
   complete, unexpired artifact set from the same exact SHA and compatible environment.
   It reuses those outputs and skips the already verified build/test families. Missing
   proof selects a fresh build and the full test matrix. The queue can land several PRs at once when the last of them passes, while
   the runs of the ones ahead are still going; `merge-queue-cleanup.yml` cancels those runs on
   the same push, since `main` already contains their commits.
4. If a check fails, the PR leaves the queue and stays open, and the PRs behind it are
   rebuilt without it. Fix the failure, wait for the PR tier, and add it to the queue again.
   A rebuild (after a push to `main` or when an entry ahead leaves the queue) starts a new
   merge-group run for the PR while the run of the replaced group would keep going; the
   cleanup job of `ci.yml` in a merge-group run cancels the earlier runs of
   the same PR (`scripts/ci/cancel_rebuilt_queue_runs.sh`), so they stop holding runners.

#### Labels that run the skipped tiers on a Pull Request

Add one of these labels when a PR needs the tier before it reaches the queue, for example
when it changes Darwin-specific code (Mach-O emission, Apple SDK or `ld64` linking, Darwin
system calls, the iOS targets) or reproduces a failure the queue reported:

| Label | Runs on the Pull Request |
|---|---|
| `ci:macos` | The macOS test matrix and the iOS compile and link jobs of `ci.yml`. |
| `ci:pdo-live` | The optional-driver live database suites coordinated by `ci.yml` (the core PostgreSQL and MySQL suites already run on every PR). |

The `plan` job reads the labels when it runs, so adding a label does not start a run by
itself. After adding it, push a commit or re-run the whole workflow: **Re-run all jobs** in
the Actions tab, or `gh run rerun <run-id>`. Re-running only the failed jobs does not run
`plan` again. Adding labels requires triage access to the repository. Remove the label when
it is no longer needed, so later pushes go back to the PR tier.

#### Shared builds and consumer jobs

`ci-build-host.yml` builds the compiler, complete default bridges, the distinct
curl-enabled Magician bridge, and relocatable nextest archives once per host.
Consumers download explicit producer runs and attempts, validate the full source,
configuration and checksums, then execute the archived tests. They cannot quietly
invoke Cargo to rebuild missing outputs. A `Build` aggregate fails if any selected
producer fails or is cancelled; `Build & Test` requires that aggregate.

The shared downloader uses `actions/download-artifact@v8.0.2` with digest
mismatches treated as errors. Each of its three attempts has a five-minute process
deadline, including streamed ZIP extraction. Progress logs every 15 seconds show
received and expected body bytes, buffered bytes and time since the last body chunk.
`download-and-zip-extraction` means those operations overlap;
`zip-extraction-or-finalization` means the HTTP body has finished. The observer
does not consume the response or print signed URLs. These three local attempts run
on the same runner.

The 21 sharded host test jobs use `ci-test-shard.yml`, which runs the same
`test-shard-attempt` action on the original runner and, when needed, one fresh
runner. Recovery runs when all three downloads positively classified transport
failures, or when the job dies before any step and publishes no status (the
runner's container image pull, or a lost runner). The result step uses
`if: ${{ !cancelled() }}`, so it still runs after an earlier step failure.
Validate, prepare, cmake, brew, cache, a hard download failure, and a real test
failure all publish `failed`. That value does not match the recovery condition
and does not pass the shard verdict. Authentication errors, missing artifacts,
completed-body digest errors, and archive validation errors are in that
`failed` set.
The source SHA, producer run and attempt, partition, worker limits and Linux image
digest stay fixed. Setup and tests are shared by both executions.

A recoverable download returns `retryable-transfer` without running tests; a setup or
test run that stalls before its first test, or that goes silent with no failure in its
output, returns `retryable-stall` (described below). The shard verdict accepts `passed`
from the original execution, `passed` from the one recovery after either of those two
results, or `passed` from the one recovery after a primary that published no status. A
`failed` status does not pass. Unknown, cancelled, skipped and exhausted recovery states
fail. `Build & Test` waits for this verdict under its existing required-check name. The
caller gate reads the result of the whole called workflow, and a called workflow with a
failed job fails, so the `primary` job runs with `continue-on-error: true`: a primary that
died with no status no longer fails the workflow by itself. The verdict never reads
`needs.primary.result`; it judges the primary by its published status and by a `complete`
output that a final `if: success()` step sets only when every step, including the consumer
audit, succeeded. A published `failed`, a missing `complete`, a failed or skipped recovery
and a cancelled run still fail the verdict, and the recovery condition reads only the
status. The recovery job has no `continue-on-error`, so its result stays authoritative. The
workflow remains active until recovery and the verdict finish, so the existing
retention policy preserves its inputs. Other artifact consumers retain the
downloader's normal failure behavior.

A shard whose setup stalls before its first test starts is handed to the same single
recovery runner. `run_test_shard.py` bounds the archive extraction (5 minutes) and each
native install (15 minutes) by wall-clock time, kills the stalled command's process
group, and gives the nextest run 5 minutes to print its run header. The pdo, curl and
eval families run libtest through bash helpers instead, and get the same 5 minutes to print
libtest's `running N tests` line (the eval helper prints its own line once its pass has).
A stall is reported
as `stalled=<step>` in the step's output with exit code 0, and the attempt status becomes
`retryable-stall`, never `passed`. The verdict treats it exactly like `retryable-transfer`:
only a recovery that passes is accepted, and a stall in the recovery runner fails.

Once tests have started, a test is still limited only by nextest's slow-timeout. The
families that run nextest directly (non-codegen, cli, web, codegen) all run with
`--status-level pass`, so every finished test prints a status line and a running one prints
`SLOW` at the end of each slow-timeout period; the longest period in `.config/nextest.toml`
is 600 seconds. A run that prints nothing for twice that (20 minutes) is therefore stuck in
the runner, not in a test, and is reported as `stalled=nextest silent`. It is handed to the
recovery runner only if the output so far holds no failure evidence: a `FAIL`, `TIMEOUT`,
`LEAK-FAIL`, `EXECFAIL`, `FLAKY` or signal status line (also as `TRY n ...`) or a
`Cancelling due to` line, matched as whole status tokens at the start of a line. With
failure evidence the run is killed and the shard fails with a line saying why, so a real
failure is never retried into a pass by the recovery runner. The pdo, curl and eval helpers
get no silence watch: libtest prints nothing while a test runs, and eval compiles take minutes.

Artifact API calls made through `fetch` participate in the same transport-failure
classification as the archive transfer. Explicit transient HTTP responses and
network errors may permit recovery; authentication errors, missing artifacts,
completed archive bodies and integrity failures remain fatal.

JUnit reports and failing fixture assembly are diagnostic uploads. An upload
failure remains visible in the step log but does not override a successful test
execution or mask a failed one. The consumer compilation audit and the required
compiler, bridge and test-archive payloads remain mandatory.

Linux producers and test consumers use the preinstalled environments described
in [Linux CI environments](.github/docker/README.md). The committed
`scripts/ci/images.json` catalog selects immutable role digests. Compiler and
bridge producers and ordinary shards share the `ci` image, including `gdb` and
libclang. Specialized roles provide PHP release/debug SDKs and Valgrind,
reference PHP and PHPUnit, or database clients. These jobs do not reinstall
their system packages. Managed-native smoke uses an image without system PCRE2
development files, and release probes retain the Ubuntu 22.04 baseline.

VM consumer jobs execute their test scripts in the pinned role image while
Actions and database services remain on the VM. The wrapper preserves localhost,
absolute workspace and temporary paths, and the runner account. Artifact source,
checksum and execution ABI validation and the consumer Cargo build guard still
apply. macOS jobs retain their native toolchain and PHP setup.

Image builds and scripts that still need Ubuntu package provisioning use
`scripts/ci/apt_install.sh`. It requires `apt-get --error-on=any update` to finish before
installing packages, so DNS errors cannot leave a successful update with missing
indexes. A recognized transport failure permits one retry using kernel.org's
Ubuntu mirror for amd64 or dotsrc's Ubuntu Ports mirror for arm64. The whole
operation has a five-minute budget, including bounded individual APT commands.
Signature, checksum, permission and missing-package failures remain fatal.

The retry uses private source-file copies, preserving suites, components,
architectures, signing keys and third-party repositories such as Microsoft's PDO
driver feed. Original source files are unchanged and temporary copies are removed.
HTTPS is used when the host has a CA bundle; minimal image bootstrap can use HTTP
with APT archive authentication still mandatory. Changes to the shared installer
also rebuild the CI images. A missing dependency in a pinned test environment
fails the job instead of silently installing packages there.
The strict update option is documented in the
[Ubuntu APT manual](https://manpages.ubuntu.com/manpages/noble/en/man8/apt-get.8.html).

Separate producers retain configurations that are not interchangeable: PDO driver
features, curl-enabled tools and contract tests, release-mode frame tests, iOS device
and Simulator bridges, and the main-only release benchmark. A partial matrix rerun
resolves each variant's original producing attempt. Linux producers and ordinary
shards use one immutable core image digest selected at the start of the run.
Specialized consumer images retain their separate execution identity and undergo
the actual ABI check; manifests also record the native compiler, Rust compiler,
glibc and Apple SDK identities.

The required ruleset check names remain `Build & Test`,
`PDO core live suites (PostgreSQL 16 + MySQL 8.4)` and
`PDO optional-driver live suites`. They are ordinary top-level jobs, not renamed
checks nested under reusable workflows. The event remains
`merge_group: [checks_requested]`, and only the coordinator owns queue cancellation.

Doctests and environment-selected GMP/fileinfo/XML bridge tests run with their
producer, where Cargo state already exists. Compiling PHP programs, native package
recipes, real PHP SDKs and C/link fixtures remains part of testing. These operations
are distinct from rebuilding the Elephc workspace in each consumer.

`pdo-live.yml`, `phpext-host-sdk.yml` and `ios-curl-live.yml` are standalone schedule
or manual wrappers using the same producers. Nightly, release and benchmark builds
share the release producer action while retaining their actual release profile,
version stamping, runner baseline and existing signing/publication steps.

#### Development downloads for main commits

After the three main gates pass, the Actions run publishes three complete
`elephc-dev-<target>-<full-sha>.tar.gz` packages. Retain only the newest complete
main set, ordered by first-parent source history, replacing the previous set only
after all three packages pass verification. Find them in the producing run's
Artifacts section or its summary links. These downloads create no version tags or
GitHub Releases. Compiler, bridge archives, notices, checksums and producer manifests
ship together, and each package passes a compile/link probe outside the checkout.
The debug-profile Linux packages require glibc 2.39 or newer; macOS development
packages are unsigned. Compiling programs still requires the platform assembler and
C linker. Keep the compiler and bridge archives together when installing.

Main artifact production is keyed by source SHA, so a later main push does not cancel
an earlier commit's packages. When HEADGREEN merges multiple entries, the passing
tip's test verdict applies only to that tip. `development-builds.yml` can build and
smoke-test another exact main SHA without assigning it that verdict.

The hourly `reconcile-development.yml` workflow covers skipped or missing push
events and intermediate main commits, starting at rollout. It stores a checkpoint
and pending requests in `development-artifacts.json` on the dedicated
`ci/development-artifact-ledger` branch. Requests are persisted before dispatch,
processed in bounded pages, and retried at most three times. Previously produced
packages are not rebuilt just because their retention elapsed. Exhausted requests
fail the reconciliation job and appear in its summary for manual inspection:

```bash
gh workflow run development-builds.yml --ref main -f source-sha=<full-main-sha>
```

Release preparation explicitly dispatches this path for its `[skip ci]` version
bump. Backfill packages validate their own SHA with the package probe; they do not
claim full-suite verification for a commit whose ordinary CI was skipped. Large
internal build and test artifacts have a three-day expiry as a fallback, but the
`artifact-retention.yml` workflow removes them when their workflow finishes,
including failed or cancelled runs. This also removes downloadable JUnit reports
and fixture diagnostics; Actions logs and job results remain available.

Successful merge-group runs retain only six compiler/bridge payloads plus their
small environment identity until main has consumed them. Active consumers and a
short merge propagation grace period protect that handoff. Abandoned queue entries
release it after the grace period. Main reuse still requires the exact source and
all three successful gates, even after the disposable test executables are gone.
After a concluded run has been cleaned, use **Re-run all jobs**, since a failed-only
rerun cannot restore deleted producer inputs. Retries inside a running workflow
continue to use their original artifacts.

The janitor runs on workflow completion and hourly, using only trusted main code.
It checkpoints exact artifact IDs in `artifact-retention.json` on the same ledger
branch before deletion. Old runs finishing late cannot replace a newer main set.
Scheduled discovery recovers missed completion events. Both ledger writers share
one concurrency group. A manual run defaults to a read-only deletion preview.
Each pass inspects at most 20 queued run records plus the retained download and
deletes at most 500 artifacts. Deferred work stays checkpointed; a successful pass
that makes progress requests the next pass. Active readers alone do not trigger
an endless continuation loop. Job inventories are read only when required to
select a main package set or a successful queue handoff.
The live API quota can reduce the deletion batch, with 200 requests reserved for
status checks, checkpoints and other readers. Mutations are spaced by at least
one second. Low quota or an explicit GitHub rate-limit response defers remaining
checkpointed work to a later scheduled invocation instead of dispatching a loop;
permission failures and unrelated API errors still fail visibly.

Before deleting `benchmark-results` from main CI, the janitor validates and saves
its measurement JSON to `benchmark-results/<artifact-id>.json` on the ledger
branch. The daily benchmark importer reads those durable records and any remaining
Actions artifacts. A failed archive write prevents deletion of the source report.

GitHub still requires an expiry (90 days maximum for this public repository).
Before the retained set expires, the janitor copies and verifies the original
package bytes into three new Actions artifacts, without recompiling or creating a
release. Only a complete successful copy replaces the old IDs. Consequently the
latest download can move to an Artifact retention run; its ledger records the
current run and IDs. If scheduled automation stops long enough for that copy to
expire, cleanup fails visibly and `development-builds.yml` can recreate that SHA.
This is a latest-version policy, not a history of daily builds: storage settles to
the three complete packages (about 1.1 GB in the measured build), plus artifacts of
active workflows, temporary replacement copies and live queue handoffs.

### Generated documentation

A Pull Request does not commit generated documentation. These files belong to the
generators and are refreshed on `main` by a bot:

- `docs/php/builtins.md`, `docs/php/builtins/` and `docs/internals/builtins/`
- `docs/php/compatibility.md` and `docs/php/compatibility.json`
- `scripts/docs/builtin_registry.json` and `scripts/docs/symbol_registry.json`
- the block between the `elephc:generated:symbols` markers in a module page under
  `docs/php/` (the prose around it stays hand-written and is yours to edit)

They hold totals and sorted index rows for the whole builtin surface, so two Pull
Requests that each regenerated them always collided, whatever they touched. Instead:

1. The `Generated docs untouched` job fails a Pull Request or merge group that changes
   any of them. It names the files and the fix, which is one command:

   ```bash
   git fetch origin main
   python3 scripts/docs/generated_docs.py restore --base origin/main --merge-base
   ```

2. The `Builtins docs generation` job still runs every generator, audit and site
   validation on your change, so a builtin the generators cannot document fails on the
   Pull Request. Its summary lists what will change, and the full output is in the
   `generated-builtin-docs` artifact.
3. The nightly `Repository Stats` workflow (`traffic.yml`, 03:00 UTC) regenerates the
   files from `main` and commits them together with the statistics, in one push. The
   pages on `main` can therefore trail the code by up to a day. To publish sooner, run
   that workflow by hand (`gh workflow run traffic.yml --ref main`); the Release workflow
   does so after every version bump.

Publication is nightly, not after each merge, because any push to `main` makes the merge
queue rebuild every queued group. Run the generators locally whenever you want to see the
result (the `update-builtin-docs` skill has the sequence); just do not commit their output.

The same reasoning applies to the catalog tests in `crates/elephc-builtin-contract`: they
assert structure (every contract classifies, sits in the right file, resolves by name and
ID), floors that only a removal moves, and one ceiling on the number of PHP-visible
contracts without an eval implementation. Adding a builtin edits none of them. Raise
`EVAL_PENDING_CEILING` only when a change adds such a contract on purpose.

### Crates published with the compiler

The compiler is published on crates.io together with the workspace crates it builds with
(`docs/compiling/rust-library.md`). When a change makes the compiler, or one of those crates,
depend on another workspace crate, that crate has to be published too:

- declare it in `[workspace.dependencies]` of the root `Cargo.toml` with the exact workspace
  version (`version = "=X.Y.Z"`, as the other published crates), and give its own `Cargo.toml`
  `version.workspace = true` without `publish = false`;
- the `crate-package` job then fails with "is not registered on crates.io yet": registering a
  crate needs a maintainer's crates.io account, so ask a maintainer in the Pull Request.

Bridge crates are linked into compiled programs from release bundles and are never published;
dev-dependencies are not published either.

For maintainers, registering a crate means:

1. Publishing a placeholder `0.0.0` of it, with a short-lived crates.io token limited to that
   name, since crates.io accepts a trusted publisher only for a crate that exists.
2. In the crate's settings on crates.io, adding a GitHub trusted publisher: owner
   `illegalstudio`, repository `elephc`, workflow `release.yml`, no environment.
3. Revoking the token, and adding the name to `registered` in `[workspace.metadata.crates-io]`
   of the root `Cargo.toml`, in the contributor's Pull Request.

The release checks that every crate it publishes exists on crates.io before publishing any.

### Third-party GitHub Actions are pinned to commit SHAs

Every action in `.github/workflows` that is **not** owned by GitHub is referenced
by a full commit SHA, with its version kept as a trailing comment:

```yaml
uses: dtolnay/rust-toolchain@6bed0761d98439e5a578e2877258200ad565ba87 # stable, 2026-09-03
```

A tag or branch name is a ref the upstream maintainer can move, and these run on
every push and pull request — `@stable` and `@nextest` in particular are not
version tags at all. A new third-party action goes in pinned; `.github/dependabot.yml`
opens the bump PRs so the pins do not freeze.

The `actions/*` references stay on version tags. They are GitHub-owned — same
origin as the runner and the workflow token — and their tags are immutable by
convention, so the threat model is much weaker.

### External application projects

Applications such as [DOOM](https://github.com/getelephc/doom) are maintained in
their own repositories. Open gameplay, assets, game tests and application CI
changes there. Compiler and runtime fixes belong in Elephc.

## Coding Style

Try to follow the style already used throughout the codebase.

Consistency is generally more important than personal preference.

### Assembly comment alignment

The assembly elephc emits is meant to be read and understood by someone learning
how compilers work, so **every `emitter.instruction(...)` call must carry an inline
`//` comment** explaining what the instruction does — and those comments are aligned
to a fixed column. A few rules keep them consistent:

1. **Every instruction line gets a comment.** No exceptions: if you add an
   `emitter.instruction(...)`, it gets a `// comment`.
2. **The `//` starts at column 81.** Pad the line with spaces so the `//` sits at the
   81st character (1-indexed). If the code itself already reaches 80 characters or
   more, put exactly one space before the `//`.
3. **Group related instructions under a block comment.** Put a standalone
   `// -- description --` line before a block of related instructions (e.g.
   `// -- set up stack frame --`).
4. **Explain intent, not the mnemonic.** Write "store argc from OS", not "store x0 to
   memory" — the reader can already see the instruction; the comment should say *why*
   it's there.

For example:

```rust
    // -- set up stack frame --
    emitter.instruction("sub sp, sp, #32");                                     // allocate 32 bytes on the stack
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // set new frame pointer
```

To verify alignment, run `./scripts/check_asm_comments.py` against any codegen file you
touch before opening a Pull Request. It flags every `emitter.instruction(...)` whose
`//` comment is misaligned and exits non-zero if it finds any, so it also works in a
pre-commit hook or CI:

```bash
./scripts/check_asm_comments.py src/codegen/lower_inst/your_file.rs
```

It accepts multiple files at once, e.g. `./scripts/check_asm_comments.py src/codegen/lower_inst/*.rs`.

## Adding a new operator

elephc parses expressions with a Pratt parser, so a new binary operator flows
through the whole pipeline — lexer, parser, type checker, optimizer, EIR
lowering, and target-aware codegen. Implement it end-to-end:

1. Add the token to `crates/elephc-chopper/src/syntax/lexer/token.rs`.
2. Add scanning logic to `crates/elephc-chopper/src/syntax/lexer/scan.rs`.
3. Add the `BinOp` variant to `crates/elephc-chopper/src/syntax/parser/ast/`.
4. Add one line to `infix_bp()` in `crates/elephc-chopper/src/syntax/parser/expr/pratt.rs` (the Pratt parser
   binding-power table) so precedence and associativity match PHP.
5. Add type checking/inference in the relevant `src/types/checker/` file, usually
   under `inference/ops.rs` or expression inference.
6. Add optimizer/effect handling when the operator can be folded, propagated,
   pruned, or has side effects (`src/optimize/`). Keep folds PHP-equivalent —
   cross-check edge cases with `php -r`.
7. Add EIR lowering in the relevant `src/ir_lower/expr/` path and target-aware EIR
   codegen under `src/codegen/lower_inst/` when the operator needs a new IR
   instruction or lowering path.
8. Add tests in all four test files (lexer, parser, codegen, error), including a
   Pratt binding-power test that asserts precedence relative to adjacent operators.

## Adding a new statement type

A new statement kind must be threaded through parsing, the frontend passes, the
type checker, the optimizer, and EIR lowering. Missing a pass usually produces
silent miscompilation rather than a compile error, so also audit every
AST-walking pass (see "Adding or changing an AST node" in `CLAUDE.md`):

1. Add the `StmtKind` variant to `crates/elephc-chopper/src/syntax/parser/ast/`.
2. Add parser logic in `crates/elephc-chopper/src/syntax/parser/stmt/mod.rs`.
3. Add resolver/name-resolver handling if the statement can contain names,
   declarations, includes, function variants, or expressions.
4. Add type checking in the relevant `src/types/checker/` module.
5. Add optimizer/effects/warnings handling if the statement can be folded, pruned,
   read variables, write variables, or alter control flow (`src/optimize/`).
6. Add EIR lowering in `src/ir_lower/stmt/` and target-aware EIR codegen under
   `src/codegen/` when the statement needs new instruction or terminator
   support.
7. If it introduces variables or hidden temporaries, update EIR local/temp
   declaration in `src/ir_lower/context.rs` and any frame-layout allocation needed
   before frame sizing.
8. Add tests: at least one codegen test showing correct output, one for edge cases
   (empty body, nested), and one error test for malformed syntax.

## Adding a new EIR optimization pass

IR-level (EIR) transformations run after EIR lowering/validation through a
fixed-point driver, not in the AST optimizer (`src/optimize/`). Folds that need
value identity, basic blocks, or dominance belong here.

1. Implement the `IrPass` trait (`name()`, `run(&mut Function, &mut DataPool) ->
   bool`) in a new `src/ir_passes/<pass>.rs`; `run` mutates the function in place
   and returns whether it changed anything. The `DataPool` is the module's shared
   literal pool for passes that intern new constants (e.g. peephole string-literal
   concat folding); ignore it (`_data`) otherwise.
2. Register the pass in `default_passes()` in `src/ir_passes/driver.rs`. Order
   matters: the driver re-runs the whole set per function until none reports a
   change, capped by `MAX_PASS_ITERATIONS`.
3. Reuse `src/ir_passes/rewrite.rs` for value redirection (`replace_all_uses` for
   RAUW) and the shared fold helpers (`resolve_chains`, `neutralize_to_nop`,
   `defining_instruction`, `count_value_uses`) instead of re-walking
   operands/terminators. Keep rewrites dominance-safe and PHP-equivalent;
   cross-check edge cases (division by zero, signed-zero/`NaN` floats) with `php -r`.
4. The driver re-validates each function with `validate_function` after every pass
   that reports a change, and once more when it leaves the function, in debug/test
   builds and panics (naming the pass) on malformed IR or
   non-convergence; both guards compile out of `--release`. Rely on this during
   development.
5. Add unit tests under `src/ir_passes/tests/` (hand-built EIR via
   `crate::ir::Builder`) and end-to-end tests under `tests/codegen/optimizer/`. In
   e2e fixtures, use runtime-unknown values (e.g. `$argc`) so the targeted IR
   construct survives AST-level folding and actually reaches EIR.
6. Passes are gated by `--ir-opt=on|off` / `--no-ir-opt` (env `ELEPHC_IR_OPT`),
   default on. Behavior must be identical with the flag on or off except for
   performance; verify with `--emit-ir` and `--emit-ir --no-ir-opt`.

## Adding a built-in function

elephc's PHP builtin surface is declared **once** in the dependency-neutral
`crates/elephc-builtin-contract` catalog. The compiler home file at
`src/builtins/<area>/<name>.rs` joins checker/EIR semantics to that contract with
`builtin!`; Magician's matching home file joins eval hooks with `eval_builtin!`.
Both bindings are collected through `inventory`. Name lookup, signatures, defaults,
by-reference/variadic shape, strict-PHP visibility, documentation, backend support,
and optional runtime dispatch therefore come from one stable `BuiltinId` contract.

Do **not** re-add builtin names to the old hand-maintained tables (`catalog.rs`,
`signatures.rs`, per-area `check_builtin` arms). They are superseded by the registry;
a builtin is fully wired only when the shared contract and every declared backend
support route validate together.

### 1. Add the shared contract and home file

Add the neutral PHP surface to the file of its extension under
`crates/elephc-builtin-contract/src/catalog_data/` (or `catalog_surfaces.rs` for
constructs, dedicated syntax, preludes, and eval-only surfaces). A contract goes in the
file named after its `PhpModule` (`mysqli.rs`, `gd.rs`, `zend_opcache.rs`); the two
catch-all modules are split by `Area` as well (`standard_string.rs`,
`elephc_pointers.rs`). Keep each file sorted by name, and mount a new file with one line
in `catalog_data.rs`; the crate's tests reject a misplaced contract or an unmounted file.
The contract owns the canonical name, area/kind, parameters, defaults, passing mode,
arity overrides, return declaration, visibility, requirements, and documentation.
It must not depend on compiler or Magician types.

Then add `src/builtins/<area>/<name>.rs` and register it in `src/builtins/<area>/mod.rs`
with `pub mod <name>;` (keep the list alphabetical). Areas are `string`, `array`,
`math`, `io`, `system`, `types`, `callables`, `spl`, `pointers` (plus `internal` for
compiler-internal builtins). One builtin per home file; the compiler file owns only
its optional checker hook and AOT semantic descriptor. Start with the mandatory `//!`
module preamble.

### 2. Declare it with `builtin!`

```rust
builtin! {
    contract: "strlen",
    semantics: BuiltinSemantics {
        validation: BuiltinValidation::Shared(validate),
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Shared(effects),
        result_ownership: BuiltinResultOwnership::NonHeap,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirGraph,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        argument_lowering: BuiltinArgumentLowering::Standard,
        callable: BuiltinCallablePolicy::Dynamic(callable_accepts_strlen_source),
        lowering: BuiltinLowering::Eir(lower),
    },
}
```

Production fields appear in this order: `contract`, optional `check`, optional
`lazy_check`, `semantics`, optional source-dependent `requirements`.

- **`contract`** — canonical lowercase name from the neutral catalog. PHP names never
  select checker, EIR, or backend emitters after this join.
- **`semantics`** — the complete shared contract for validation, result typing,
  effects, ownership/aliasing, runtime/link requirements, target strategy/support,
  typed runtime-function inventory, argument lowering, callable availability, and
  backend-neutral EIR lowering. For the common case use
  `runtime_fn_semantics(RuntimeFnId::...)`; for type predicates use
  `type_predicate_semantics(...)`; use a custom `BuiltinSemantics` only when the
  builtin composes EIR primitives or needs source/type-dependent contracts.
- **NUL-byte path arguments** — a builtin that hands a string argument to libc as a C
  string (a path, command or host name) is listed in
  `crates/elephc-builtin-contract/src/path_arguments.rs`, not in its `builtin!` block.
  php refuses an embedded NUL byte there instead of truncating, so add one entry per
  such builtin: `PathArgument::throw(0)` for php's `ValueError`
  (`<fn>(): Argument #N ($param) must not contain any null bytes`, built from the
  contract's names) or `PathArgument::false_on_nul(0)` when php answers `false`
  (`file_exists`, `is_file`, `filesize`, ...). Check php's real behaviour first. The
  table is neutral, so both backends read it: the shared registry lowering
  (`lower_registry_call`) guards the argument for every compiled call route and the
  effect model reports `MAY_THROW`, and the eval dispatcher applies the same policy once
  before any implementation runs. Do not add a per-builtin check. A prelude function or
  synthetic class that wraps such a builtin needs `s_reject_nul_byte` (or the SPL
  `with_nul_refusal`) so the error names the public function.
- **`requirements`** — an optional source-dependent resolver layered over the
  descriptor's fixed requirements. Do not rediscover bridges or runtime features from
  PHP names later in the pipeline.
- Signature/default/visibility/documentation fields live only on `BuiltinContract`.
  `extension: true` and `internal: true` are therefore shared by AOT, eval,
  strict-PHP, parity tests, and generated docs without a second pinned list.

A builtin whose return type does not depend on its arguments and needs no extra
validation can omit `check` entirely — the contract's `returns` field is then
authoritative for the checker.

### 3. The `check` hook (type checking)

Add a `check` hook when the return type depends on argument types/values, or when the
call needs validation beyond arity and the parameter list:

```rust
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    if !matches!(ty, PhpType::Str | PhpType::Mixed | PhpType::Union(_)) {
        return Err(CompileError::new(cx.span, "strlen() argument must be string"));
    }
    Ok(PhpType::Int)
}
```

The hook receives `BuiltinCheckCtx { checker, name, args, span, env }` and returns the
call's `PhpType` (or a diagnostic). Its returned type overrides `returns:` for the
checker.

For a normal builtin the registry already checks arity and infers every argument once
(for side effects such as variable narrowing and undefined-variable diagnostics)
before calling the hook. Set **`lazy_check: true`** when the hook must control
inference order — most importantly when it injects element/parameter type hints into
an unannotated closure argument *before* that closure is inferred (e.g. `usort`,
`array_map` with a callback). With `lazy_check: true` the hook is responsible for
inferring each argument itself.

The macro embeds a `check` hook into `semantics.validation` and changes a declared
result contract to `BuiltinResultType::Checked` when needed. EIR lowering consumes the
checked call-site type from that same descriptor. If the backend returns a different
storage representation from the checker-facing type (for example, a boxed dynamic
result), set `BuiltinResultType::Shared(resolve)` and make the resolver return the
actual EIR/backend representation. Do not add PHP-name arms to `call_return_type`.

### 4. Backend-neutral EIR lowering

The descriptor's `lowering` field is mandatory. Most builtins lower to one typed
runtime operation:

```rust
semantics: runtime_fn_semantics(crate::ir::RuntimeFnId::ArrayMap),
```

The backend receives `Op::RuntimeCall` with a typed `RuntimeCallTarget`; PHP names are
not present at that boundary. Add the target to `RuntimeFnId` (or another typed target
enum), implement it under `src/codegen/lower_inst/runtime_functions/` or
`runtime_calls.rs`, and keep every supported ABI in the same path. If it needs a
runtime routine, add it under `src/codegen_support/runtime/<category>/`.

Every bridge-backed `RuntimeFnId` must also return a reviewed
`MonitoringPolicy` from `RuntimeFnId::monitoring_policy()`. Operations marked
with `BLOCKING_IO` or `NETWORK_IO` effects must use an evented I/O policy. The
registry test rejects an unspecified decision, so a new runtime boundary cannot
land until its generic timing, typed events, wait measurement and trace-context
behavior have been reviewed explicitly.

For a builtin that is naturally expressed as reusable EIR operations, use
`BuiltinLowering::Eir(lower)`. The hook receives only `BuiltinLoweringContext` and a
`NormalizedBuiltinCall`; it may emit typed EIR values/runtime calls, but must not
import `crate::codegen`, mention physical registers, choose concrete helper symbols,
or emit assembly. `BuiltinLowering::TypePredicate` is the shared primitive for PHP
type predicates.

### 5. What derives automatically

Once the shared contract and AOT binding compile, all of the following see the builtin
with no further metadata edits: `function_exists()` and case-insensitive/namespaced
lookup, the named-argument `FunctionSig`, checker validation/result typing, optimizer
effects, ownership cleanup, runtime/link requirements, direct and runtime-selected
callable policy, backend-neutral EIR lowering, arity diagnostics, and generated docs.

### 6. Surfaces you still wire by hand

The registry single-sources the semantic compiler contract. These implementation and
user-facing surfaces still need updates when relevant:

- **The typed backend target** and any runtime routine it needs. Every target must
  validate the operand/result contract and support macOS ARM64, iOS device ARM64,
  iOS Simulator ARM64, Linux ARM64, and Linux x86_64. Use
  `BuiltinTargetSupport::HostOnly` only for a builtin that is explicitly refused on
  iOS with a target-specific diagnostic, such as the process-spawning family.
- **The descriptor itself** when effects, ownership, requirements, argument lowering,
  or runtime-callable availability differ from the selected target's defaults. Never
  mark a call pure if it can read/write globals, files, the environment, heap state,
  argument storage, or emit output.
- **Examples and generated docs** for the PHP-visible surface.
- **Magician support**, when dynamic eval must expose the function. Add the matching
  `crates/elephc-magician/src/interpreter/builtins/<area>/<name>.rs` binding:

  ```rust
  eval_builtin! {
      contract: "strlen",
      area: String,
      direct: Strlen,
      values: Strlen,
  }
  ```

  The eval macro contributes only area/home-file and dispatch hooks; signature,
  defaults, by-reference shape, visibility, and docs come from the shared contract.
  If the builtin is intentionally unavailable in eval, add a typed support reason in
  `elephc-builtin-contract::support` rather than an allowlist in a parity test.
- **Shared boxed-runtime dispatch**, when generated runtime helpers already implement
  equivalent dynamic semantics. Add a stable `RuntimeBuiltinId`, target-aware AArch64
  and x86_64 C-ABI wrapper arms, then set the Magician binding hooks to `none`. Keep a
  hybrid hook only when the helper covers a strict signature subset (for example
  `intval` base or `round` mode), and record its adapter reason in the shared support
  contract. By-reference/lvalue, callable, reflection, resource, and eval-declaration
  semantics remain explicit Magician adapters.

### 7. Tests, examples, and docs

- Add codegen tests for normal use (plus at least one case-insensitive or namespaced
  call for a PHP-visible builtin), and error tests for wrong argument count/types.
- Add or update an example under `examples/` when the builtin is a notable user-facing
  feature.
- Document the PHP surface (signature, parameters, return type, a short example) on the
  relevant `docs/php/` page.
- The shared-contract registry, backend support, signature parity, and docs-generation
  gates must stay green. Do not commit the regenerated reference pages or registries:
  see [Generated documentation](#generated-documentation).

### 8. Not every "builtin" is a function

A small set of PHP language constructs — `isset`, `unset`, `empty`, `exit`, `die` — are
l-value/lazy constructs with dedicated EIR paths and are intentionally kept in the
checker (`numeric`/`arrays` `check_builtin`), not in the registry. Do not migrate those
into `builtin!`. `buffer_new` is similar (its call form is dedicated syntax lowered as
`ExprKind::BufferNew`; only its name lives in the catalog), while `buffer_len` and
`buffer_free` are ordinary registry builtins under `src/builtins/pointers/`.

Functions an injected prelude declares (`mysqli_*`, `session_*`, `imagecreate*`,
`opcache_*`, `pdo_drivers`, ...) and functions the name resolver rewrites onto a builtin
class (`date_create`, `cal_days_in_month`, ...) are catalogued too, as
`BuiltinKind::PreludeProvided` and `BuiltinKind::NameResolverRewrite` contracts with no
`builtin!` binding. The prelude parity tests in `src/builtins/parity_tests.rs` read every
prelude's built declarations and fail when a PHP-visible function lacks a contract or
when a contract's parameters, defaults, by-reference markers, or variadic shape drift from
the declaration. To draft the contracts for a new prelude, dump its declarations with
`ELEPHC_CONTRACT_SEED_OUT=/tmp/seed.json cargo test --lib dump_prelude_contract_seed_on_request`
and transcribe them into the matching `catalog_data/` file; the catalog is authoritative from then on.

Every contract also names the PHP module that owns the symbol (`module: PhpModule::...`,
`Elephc` for elephc-only surfaces) and the first PHP minor that ships it (`since`);
`scripts/docs/gen_php_comparison.py` cross-checks both against the vendored PHP baseline.

Builtins that are elephc extensions with no PHP equivalent must declare
`extension: true` on their shared `BuiltinContract` so `--strict-php` hides them from
both AOT and eval.
Injected compiler preludes must never call a PHP-visible extension builtin — use an
`internal: true` `__elephc_*` alias instead (see `src/builtins/pointers/__elephc_ptr_read_string.rs`);
the `preludes_never_call_php_visible_extension_builtins` gate enforces this.

Magician reads that same flag after joining its binding by `BuiltinId`; there is no
second extension-name list.

## Adding a builtin class or a global constant

Classes, interfaces, enums, and global constants elephc provides are catalogued in the
same crate as the functions, and the catalogs are mandatory: the compiler and Magician
derive their class-name lists and constant tables from them, and join tests fail when
either side drifts.

**Classes.** Add a `class!(...)` entry to
`crates/elephc-builtin-contract/src/catalog_classes.rs` with the PHP spelling, its
canonical lowercase key, kind (`Class` / `Interface` / `Enum` / `Trait`), owning
`PhpModule`, and the route the compiler provides it through: `CheckerInjected` for a
synthetic declaration the checker registers (SPL, throwables, date/time, Reflection,
builtin enums), `Prelude` for a class an injected prelude declares in PHP, or
`LanguageIntrinsic` for an engine-level type. Add `since: Php8x` when PHP introduced it
after 8.0, `internal: true` for `__Elephc*` helpers. Then implement it on the route you
declared. `types::builtin_classes::tests::checker_injects_exactly_the_catalogued_checker_classes`
proves the checker injects exactly the catalogued checker-provided set, the prelude
parity tests prove prelude classes are declared, and
`tests/codegen/symbol_catalog.rs` probes every class natively and inside `eval()`.

**Constants.** Add a `constant!(...)` entry to
`crates/elephc-builtin-contract/src/catalog_constants.rs` with the name, owning module,
and value (`ConstValue::Int(...)`, `Float`, `Str`, `Bool`, `StreamResource(fd)`, or
`TargetDependent(ConstType::...)` for a value the backend computes per target or PHP
profile). `route: Prelude` marks a constant an injected prelude declares (`MYSQLI_*`,
`IMG_*`); everything else is registered unconditionally by the checker, prescan and name
resolver from the catalog, and resolved in eval from the same value. A target-dependent
constant needs its arm in `codegen_support::prescan::collect_constants` and in Magician's
`constant_eval::eval_target_dependent_constant`; the tests
`every_target_dependent_constant_is_computed` and
`every_catalogued_constant_has_its_declared_eval_route` fail until both exist. `ext/curl`
constants are generated into `catalog_constants_curl.rs` from `scripts/docs/curl_surface.json`.

In both cases regenerate the docs (see `scripts/docs/README.md`): the compatibility page
counts classes and constants per PHP module and fails when a catalogued symbol's module,
existence, or value disagrees with the PHP baseline.

## Adding functionality via a Rust crate (bridge crates)

elephc compiles a static subset of PHP straight to native code, so most features
are implemented directly in the compiler (lexer → parser → type checker → EIR →
codegen). But some functionality is heavy, well-served by an existing Rust
library, or simply not worth re-implementing by hand — TLS, PDO database drivers,
image codecs, hashing, timezone tables, Phar archives, the `--web` server.

**If the functionality you want to add can be realized through Rust libraries,
implement it as a bridge crate and register a `--with-<crate>` flag** instead of
hand-writing it in the runtime. A *bridge crate* is a `staticlib` under
`crates/elephc-<name>/` that elephc links into compiled PHP programs on demand.
The whole linking model is table-driven from the `BRIDGES` table in
`src/linker/bridges.rs`, so wiring a new bridge is a single table entry plus the PHP-facing
surface.

Follow these technical specifications in full.

### 1. Decide it belongs in a crate

Use a bridge crate when the feature (a) maps cleanly onto a maintained Rust crate,
(b) is optional (programs that do not use it must not pay for it), and (c) exposes
a small, stable C ABI surface. Core language semantics and ownership/GC must stay
on the compiler side. The `codegen` feature of `elephc-memoir` centralizes
assembly generation through the compiler emitter and ABI. Its `runtime` feature
provides Rust eval buffer storage to Magician, which reaches compiled programs
through the existing Magician bridge. Keep emitted assembly readable line by
line, as required by `AGENTS.md`/`CLAUDE.md`.

### 2. Create the crate

Create `crates/elephc-<name>/` as a workspace member:

```toml
# crates/elephc-<name>/Cargo.toml
[package]
name = "elephc-<name>"
version = "0.1.0"
edition = "2021"
license = "MIT"
publish = false

# staticlib: linked into compiled PHP programs. rlib: lets the bridge be
# unit-tested via `cargo test -p elephc-<name>`.
[lib]
crate-type = ["staticlib", "rlib"]

[dependencies]
# Prefer pure-Rust, musl-friendly crates so the Linux Docker test images link.
```

Add the crate to **both** `members` and `default-members` in the root
`Cargo.toml`, and an entry under `[workspace.dependencies]`. Being a default
member is what makes a plain `cargo build` materialize `target/<profile>/libelephc_<name>.a`.

Expose a **stable C ABI**: every entry point is `#[no_mangle] pub extern "C"` and
must be panic-free across the boundary (catch/encode errors, return error codes or
null; never unwind into generated code). Keep the surface small and explicit —
pass pointers + lengths for strings/buffers, return primitive status values. Name
exports `elephc_<name>_*` so they are easy to find and namespace-clean.

**Returned buffers must never live in process-global cells.** A bridge function
that hands back `*const c_char` (or pointer+length) data must keep those bytes
valid until the caller has read them — and a `static` `Mutex<CString>` /
`Mutex<Vec<u8>>` cannot: the next call, from *any* thread, assigns the cell,
which drops the previous contents and frees the exact bytes a previously
handed-out pointer still references. The mutex serializes the write; it does
nothing for the lifetime of the read. This exact shape shipped as an
intermittent use-after-free in the PDO bridge (garbage SQLSTATE whenever two
tests hammered `elephc_pdo_sqlstate` concurrently) and was then swept out of
the tz/image/phar bridges too. Use a `thread_local!` cell — a thread can only
invalidate pointers it was itself handed — or make the caller own the
allocation. Id-keyed handle registries that hand out *owned values* (no
interior pointers escape) may stay process-global. The rule is enforced by
`tests/ffi_buffer_hygiene.rs`; a genuinely justified exception goes on that
test's named allowlist with its reason, not silently past it.

Every supported target must build and link the crate: `macos-aarch64`,
`ios-arm64`, `ios-sim-arm64`, `linux-aarch64`, and `linux-x86_64`. The iOS
artifacts are libraries cross-compiled from macOS. A bridge that only works on
one target is not acceptable (see the supported-target policy in `CLAUDE.md`).

### 3. Register the bridge in `BRIDGES` (`src/linker/bridges.rs`)

Add one `BridgeStaticlib` entry. This is the only linker change required —
discovery, on-demand build, search paths, whole-archiving, and macOS frameworks
are all driven from the table:

```rust
BridgeStaticlib {
    lib_name: "elephc_<name>",          // `-l` name → links lib<name>.a
    env_var: "ELEPHC_<NAME>_LIB_DIR",   // dir override for prebuilt staticlibs
    crate_name: "elephc-<name>",        // cargo package (auto-build + workspace)
    flag_name: "<name>",                // user-facing `--with-<name>` flag
    whole_archive: false,               // true if link-time side effects / owns entry
    macos_frameworks: &[],              // transitive native deps' frameworks
    needs_libdl: true,                  // Rust runtime/unwinder needs -ldl on Linux
    php_extension: None,                // canonical PHP extension, when distinct
    monitoring: MonitoringPolicy::GenericTiming,
},
```

The `env_var` field normally follows the `ELEPHC_<NAME>_LIB_DIR` spelling. The
GMP and OpenSSL bridges are the two documented exceptions
(`ELEPHC_GMP_BRIDGE_DIR` and `ELEPHC_OPENSSL_BRIDGE_LIB_DIR`) because the
conventional spelling would be ambiguous with the native library they wrap; see
[Where bridge archives are found](docs/compiling/linking-and-conditional-compilation.md#where-bridge-archives-are-found).
The `monitoring` field is mandatory. Use `GenericTiming` when function timing
fully describes the bridge, `Io { ... }` when it must publish a distinct I/O
operation or wait dimension, and `Infrastructure { reason }` only for monitor or
runtime plumbing that is not a PHP-visible work boundary. The bridge-catalog
test rejects `Unspecified` and empty infrastructure reasons.

I/O bridges should depend on `elephc-monitoring-contract` and call its
`EventHooks` helper through category-specific runtime slots. Keep database and
network slots separate so query budgets, N+1 analysis and network budgets
cannot contaminate each other. The event consumer owns its capture-window gate,
and must publish an active-window callback when that state is not represented
by the exact-capture word. Bridge-side timing must avoid clock reads outside
either active window, while trace propagation stays scoped to an exact trace
context. Count only actual external operations, not maintenance calls such as
connection upkeep. Measured wait must exclude time spent in user callbacks so
network-bound diagnostics describe the driver boundary rather than PHP work.
Steady-state dormant paths must not allocate per operation.

A bridge allocation whose size comes from PHP input or from a peer (a length
argument, a C type's size, a server reply that is accumulated) must not use a
fixed cap: charge it through `elephc-memory-contract` (`Charge`, `charged_zeroed`,
`charged_with_capacity`) so it is bounded by the program's `memory_limit` and fails
with PHP's memory fatal. Invoke `elephc_memory_contract::test_host!()` under
`#[cfg(test)]` so the crate's own tests link; see
[Bridge allocations and `memory_limit`](docs/internals/memory-model.md#bridge-allocations-and-memory_limit).

Set `whole_archive: true` only when the staticlib has link-time side effects that
must survive (e.g. a provider registration) or owns the program entry point (like
`elephc_web`). Otherwise leave it `false`; `--with-<name>` force-loads it anyway.

### 4. Expose the PHP-visible surface

Pick one of two paths so PHP code can actually call into the crate. Both make the
type checker record `elephc_<name>` as a required library, which is what links the
bridge automatically when the feature is used.

- **Core builtins** — when the feature is a set of PHP built-in functions
  (`md5()`, `hash()`, …). Follow "Adding a built-in function" above (declare each
  builtin in `src/builtins/<area>/` with its semantic descriptor), and declare
  `BuiltinRequirement::Bridge("elephc_<name>")` in its fixed requirements or return
  it from the descriptor's source-dependent `requirements` resolver. The PHP names
  are always available, so no prelude is needed.

- **A prelude** — when the feature is a set of PHP classes/functions that wrap the
  crate (PDO, timezone introspection, image). Add `src/<name>_prelude.rs`:
  - a `build` submodule that constructs the `elephc_<name>` externs and the wrapper
    classes/functions as AST with the `crate::synthetic_class` builders, under
    `prelude_declarations(...)`. The compiler parses no PHP text of its own. When the
    declarations are easier to review as PHP, keep that form under
    `tests/fixtures/preludes/` and compare the two in a unit test with
    `synthetic_class::oracle::assert_matches_php`;
  - `pub fn inject_if_used(program: Program, force: bool) -> Program` that returns
    `program` unchanged when `!force && !detect::program_uses_<name>(&program)`,
    and otherwise builds the declarations and prepends them (declarations are
    hoisted, so prepending does not change execution order);
  - a `detect` submodule that scans the AST for the feature's symbols.
  Wire the call into `src/pipeline.rs` after include resolution, mirroring the PDO
  block. The injected `elephc_<name>` externs are what add the bridge to
  `required_libraries`, so usage auto-links it.

### 5. Register the `--with-<name>` flag

Registering the bridge in `BRIDGES` with a `flag_name` is what enables the flag —
`src/cli.rs` parses `--with-<flag_name>` generically against the table (an unknown
crate is rejected, listing the valid ones), and `src/pipeline.rs` force-links the
bridge (whole-archived via `forced_bridge_libs`) for every crate named in
`with_crates`.

If your crate uses a **prelude**, also thread the force flag into its
`inject_if_used` call in `src/pipeline.rs`, mirroring pdo/tz/image:

```rust
let ast = <name>_prelude::inject_if_used(ast, with_crates.contains("<name>"));
```

so `--with-<name>` declares the PHP surface even when auto-detection would not.
Core-builtin crates need nothing extra here — force-linking the staticlib is
enough because their PHP names are always available.

`--with-<name>` semantics: it guarantees the crate is compiled in (whole-archived,
not dead-stripped) and, for prelude crates, that its API is declared — useful when
detection cannot see indirect usage. It is additive and never disables
auto-detection. Note that it increases binary size by force-including the whole
crate.

The CLI also has an explicit runtime-capability exception, `--with-regex`.
Unlike a bridge flag, it enables `RuntimeFeatures::regex` for opaque dynamic
eval source and requires the project's managed `pcre2` package; it does not add
an entry to `BRIDGES`. Keep any future non-bridge `--with-<name>` capability in
the explicit CLI capability list and document why normal source detection
cannot see it.

### 6. Tests

- Unit-test the `BRIDGES`/flag mapping in `src/linker/bridges.rs` and the CLI parsing in
  `src/cli.rs` (both are fast, no assembler/linker).
- Add codegen/end-to-end tests that exercise the feature, and error tests for
  argument-count/usage diagnostics, per the test-coverage rules in `CLAUDE.md`.
- The crate itself should have `cargo test -p elephc-<name>` unit tests (that is
  what the `rlib` crate-type is for).
- Run focused tests locally; CI runs the full supported-target matrix.

### 7. Documentation

- `docs/compiling/cli-reference.md` — add the `--with-<name>` flag.
- `docs/compiling/linking-and-conditional-compilation.md` — describe the bridge
  and its auto-link trigger.
- The relevant `docs/php/` or `docs/beyond-php/` page — document the PHP surface.
- Update `CLAUDE.md` only if you changed the bridge/flag mechanism itself.

### 8. Packed bridge + managed native package

A bridge crate's `libelephc_<name>.a` is packed next to the compiler in the
release and nightly tarballs. `scripts/verify-release-artifact.sh` unpacks that
tarball into an empty directory (no checkout) and compile-probes every
capability that names a packed archive, using the packaged binary's
`--print-capabilities` list. That is how a missing, truncated, or wrong-arch
archive is caught — the hole that left `libelephc_magician.a` out of every
tarball from 0.26.3 to 0.26.5.

`--with-regex` is not this case. It is a runtime capability; PCRE2 is only a
managed package; there is no packed regex archive; the probe skips it
(`needs no archive from this tarball`). Do not copy that skip for a packed
bridge.

If the new bridge's `.a` also needs a catalog package at PHP-program link time
(curl is the precedent: `NativeRequirement::package("curl")` when `elephc_curl`
is planned; `elephc native add curl` in the user project), then:

1. Add the bridge and its package to `BRIDGE_NATIVE_PACKAGES` in
   `src/linker/native_packages.rs`, at the position the final link needs (the
   table order is the link order). `src/pipeline/backend.rs` turns it into the
   native requirement, and `--print-capabilities` reports it as a
   `native:<package>` field.
2. Pack `-p elephc-<name>` in nightly and release, like curl.
3. Nothing to edit in `scripts/verify-release-artifact.sh`: it runs
   `$ELEPHC native add <package>` for every reported `native:` field in the
   empty probe WORKDIR **before** `--with-<name>`. Never fail-then-retry by
   grepping the compiler recovery text. Never skip the compile probe.
4. The nightly and release `verify-artifact` jobs cache
   `${{ runner.temp }}/verify-native` and export the same location as
   `ELEPHC_NATIVE_CACHE=$RUNNER_TEMP/verify-native`, so the VM and execution
   container share it. The key includes the target, catalog and every recipe;
   give the job a long enough timeout for a cold source build of the C library.

System libraries — phar's zlib/bz2, `libdl`, Apple frameworks — are not
managed native packages. They do not go through `elephc native add` and are
not this rule.

## Contributor Certification

By submitting a contribution to this repository, you represent and warrant that:

* you have the legal right to submit the contribution;
* the contribution is your original work, or you have sufficient rights to submit it;
* to the best of your knowledge, the contribution does not knowingly infringe the intellectual property rights of any third party;
* you agree that your contribution will be distributed under the same license as the Elephc project.

You retain the copyright to your contributions.

## Code of Conduct

Please be respectful and constructive.

Healthy technical discussions are encouraged. Personal attacks, harassment, or disrespectful behavior will not be tolerated.

## Questions

If you're unsure about anything, feel free to open an issue or start a discussion.

Contributions of all sizes are welcome.

Happy hacking! 🐘
