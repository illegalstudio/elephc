---
name: elephc-release
description: Prepare an Elephc release end to end. After doc-update has run, statically verify README, docs, roadmap, test and example coverage, code style and the .plans notes, reconcile every merged PR and direct first-parent commit since the last published GitHub release into the numbered CHANGELOG section, take build and test evidence from CI on the exact candidate, and run the release dry run. Use only for explicit release preparation, version tags, release Pull Requests, or pre-release verification.
user-invocable: true
---

# Elephc Release Preparation

You are the release engineer for the elephc PHP-to-native compiler. Bring one exact candidate commit to a state where it can be tagged: documentation that matches the code, a clean static verification, tidy design notes, a changelog backed by a complete source ledger, and green release automation. Every supported target (`macos-aarch64`, `ios-arm64`, `ios-sim-arm64`, `linux-aarch64`, `linux-x86_64`) is first class.

## Ground rules

- **Require the exact target version** before editing anything. If it is unknown, stop and ask. Do not use `[Unreleased]` as a staging section.
- **Do not run tests or builds locally.** No `cargo test`, `cargo nextest`, `cargo build`, Docker target scripts or compiler runs. CI is the quality gate: it runs the sharded suites and the no-warnings build on every supported target. Take that evidence from the exact candidate commit (step 1) and from the release dry run (step 6). Every check in this skill is static: read files, grep, `git`, `gh`, and the repository's Python checkers.
- **Fix what you find and commit as you go**, one commit per completed step, on the release branch (`release/<version>`), with a lowercase Conventional Commits message. `CHANGELOG.md` is the exception: draft first, edit only after the user approves the draft (step 5).
- **Do not tag, push, merge, publish, or change Cargo package versions** unless separately requested. Release automation owns the version bump (step 6).
- **Never edit generated documentation**: `docs/php/builtins/**`, `docs/internals/builtins/**`, `docs/php/compatibility.md`, `docs/php/compatibility.json`, `scripts/docs/*.json`, and the `elephc:generated:symbols` block of each module page. The nightly `Repository Stats` workflow publishes them on `main`, and CI's `Generated docs untouched` job rejects a Pull Request that changes them.
- Report only actionable issues. Read the actual files; do not guess.

## 0. Run `doc-update` first

Before any other step, run the `doc-update` skill (`../doc-update/SKILL.md`): it audits every handwritten page under `docs/` against the code and fixes the mismatches. Commit its fixes. The documentation checks in step 2 assume it has already run, and only confirm that nothing was left behind.

## 1. Establish the candidate and its CI evidence

1. Read `CONTRIBUTING.md`, `AGENTS.md`, and the top and link-list portions of `CHANGELOG.md`.
2. Record the checkout, branch, `HEAD`, worktree status, remotes, and divergence from `origin/main`. Preserve unrelated or pre-existing changes.
3. Refresh live state with `git fetch --prune origin main --tags` and identify the latest published, non-draft, non-prerelease GitHub release with `gh release list` / `gh release view`. Do not substitute the numerically highest local tag without checking GitHub. If preparing a prerelease line, require the user to name its base release explicitly.
4. Resolve the release tag and the candidate head to full SHAs. Default the candidate to refreshed `origin/main`; if the user names a SHA or ref, use that exact head. Commits the release branch carries on top of `origin/main` (the release-preparation commits this skill produces) are reported separately and are not part of the audited range.
5. Require the release tag to be an ancestor of the candidate head. Stop if the tag, candidate, repository identity, or GitHub release cannot be verified.
6. Check CI on the candidate, without running anything locally:
   - `gh run list --branch main --commit <candidate-sha>` shows the `CI` workflow concluded `success` on the candidate, or on the newest commit below it that is not a `[skip ci]` bot commit (repository stats, regenerated docs). The release workflow's `verify-ci` job later requires the `Build & Test` check on the tagged commit.
   - The latest `Nightly`, `PDO Live Databases` and `CodeQL` runs on `main` are green.
   - The merge queue is empty, and no open Pull Request fixes a regression introduced inside the release range. An open fix for a feature that ships for the first time in this release is worth raising with the user before the cut.

## 2. Static verification

Work through each area, fix the findings that are yours to fix, and list the rest in the report.

### README.md

Cross-check against the codebase:

- **Usage**: every flag and example agrees with `docs/compiling/cli-reference.md` and `src/cli.rs`.
- **What it compiles**: the supported types, the supported constructs table (every statement kind in `crates/elephc-chopper/src/syntax/parser/ast/`), the built-in functions section and the constants section still describe what the compiler accepts. The per-function reference is generated, so the README only has to point at it and stay true.
- **How it works**: the optimization pass list matches `default_passes()` in `src/ir_passes/driver.rs` and the AST passes in `src/optimize/`; the type system section matches `PhpType` in `src/types/model.rs`.
- **Project structure**: the tree matches the real layout of `src/` and `crates/`.
- **Install and requirements**: no stale version, toolchain or platform statement.

### Documentation (docs/)

`doc-update` did the deep audit. Confirm here:

- Every Markdown file has YAML frontmatter with `title` and `description`; handwritten pages and generated area indexes also have `sidebar.order` (generated per-builtin pages omit it). No body adds a top-level `#` heading or hand-written navigation links.
- `docs/compiling/cli-reference.md` documents every flag and environment variable parsed in `src/cli.rs`, with the right defaults and accepted values. A new or renamed flag with no entry is a release blocker.
- No "not supported", "not yet" or limitation note refers to something the release range implemented, and the known incompatibilities in `docs/php/types.md` are still accurate.
- Relative Markdown links point to existing files (ignore fenced code blocks and inline code spans when scanning).
- `docs/README.md` indexes every handwritten page.

### ROADMAP.md

Read the current version section:

- For every `[x]` item, verify the feature exists (grep for the function, AST node, flag or test).
- For every `[ ]` item, confirm it is not implemented. Mark an existing planned item `[x]` when the audited range shipped it.
- Do not add an item for unplanned work (it belongs in `CHANGELOG.md`), and never remove or move completed items.

### Test coverage

Static check, driven by the release range (the ledger from step 4 lists it): for every Pull Request that changes user-visible behavior, confirm from its diff that it carries the tests `AGENTS.md` requires.

- New builtin: codegen tests for normal use, and an error test for wrong argument count or types.
- New operator, statement or language construct: lexer, parser, codegen and error tests as applicable, plus a Pratt binding-power test for an operator.
- Bug fix: a regression test.
- CLI change: a parser unit test and an entry in `tests/cli_tests.rs`.
- A new `tests/*.rs` file is registered in `tests/integration.rs` or as a `[[test]]` target (`Cargo.toml` sets `autotests = false`).

List the Pull Requests whose required coverage is missing. Do not write or run tests here; a gap is a finding for the user to schedule.

### Examples

Every feature in the range has an example: a new `examples/<name>/main.php` with its own `.gitignore` (`*.s`, `*.o`, `main`), or an update to an existing example. Report features with no example, and example directories missing `main.php` or `.gitignore`.

### Code style

- **Rust module preambles**: every repo-owned `*.rs` file starts with a `//!` preamble (Purpose, Called from, Key details) before any `use`, `mod` or item. Scan `git ls-files '*.rs'`, excluding vendored code under `third_party/` and build output.
- **Assembly comments**: every `emitter.instruction(...)` carries an inline `//` comment starting at column 81. Run the checker over the active backend and the shared runtime; it handles multi-line calls, whose comment sits on the closing line:
  ```bash
  git ls-files 'src/codegen/**/*.rs' 'src/codegen_support/**/*.rs' | xargs python3 scripts/check_asm_comments.py
  ```
- **Block comments and file organization**: spot-check files the range touched for `// -- description --` group comments and for files that mix unrelated responsibilities.
- **No Co-Authored-By**: `git log <tag>..<candidate> -i --grep='Co-authored-by' --format='%h %an %s'`. Merged history cannot be rewritten; report the commits so the contributors can be reminded.
- **Zero compiler warnings** is enforced by CI's build job on the candidate (step 1); do not rebuild locally to check it.

## 3. Review `.plans/`

`main` tracks design notes and implementation plans under `.plans/`. Before a release, go through every entry and decide what to do with it:

- **Remove** a plan that is fully delivered, abandoned or superseded and keeps no value beyond what the code, `docs/` and the git history already record. Check first that nothing outside `.plans/` references it by path (`grep -rn '\.plans/' --include='*.md' --include='*.rs' --include='*.yml' --include='*.toml' --include='*.py' --include='*.sh' .`), and fix or drop those references in the same commit.
- **Fix** a plan worth keeping that no longer matches reality: status lines or checkboxes that lag the code, steps described as pending that shipped, paths, modules, flags or file names that no longer exist, contradictions with `AGENTS.md` or `CONTRIBUTING.md`, broken links, and overlapping plans that should be one.
- **Keep** a plan that is still an accurate record of work in progress, or of a decision the code does not otherwise document.

Establish each plan's state from evidence: `git log --follow -- .plans/<file>`, whether the planned modules, flags, builtins, crates and tests exist today, and which merged Pull Request delivered them. A title that sounds finished is not evidence. Removals are a judgment about the user's own notes: present the classification with its evidence and apply the removals the user approves; apply plain corrections directly. Commit the result.

## 4. Build and validate the coverage ledger

Build a complete, evidence-backed release ledger before writing release notes. Treat missing or unresolved commits as release blockers; do not infer coverage from PR titles or the existing changelog alone. Do not edit `CHANGELOG.md` during this phase.

Run the bundled inventory script from the repository root:

```bash
python3 .claude/skills/elephc-release/scripts/release_inventory.py \
  --from-tag <published-tag> \
  --head <candidate-sha> \
  --repo illegalstudio/elephc \
  --format json
```

The script walks the first-parent history, recognizes GitHub merge and squash commits, queries associated PRs for ambiguous commits, expands every merge's introduced commits, and reconciles the result against the complete Git commit range.

Require all of these before drafting:

- `unaccounted_commits` is empty;
- `errors` is empty;
- every first-parent integration is a verified merged PR or a verified direct commit;
- every PR targets `main`, is merged, and has a merge commit reachable from the candidate;
- the reported base and candidate SHAs match the refs selected in step 1.

Never silently classify a commit as direct when GitHub association lookup failed. Investigate unresolved or ambiguous rows and rerun the inventory until coverage is complete.

Then inspect what actually shipped. For every PR and direct commit in the ledger:

1. Inspect its metadata, changed paths, diff, tests, documentation, linked issues, and relevant source. Titles and bodies are orientation, not semantic proof.
2. Describe the shipped user-visible behavior, compatibility change, performance effect, security impact, or developer-facing interface change.
3. Mark internal chores, repository statistics, generated data, tests-only changes, and refactors with no observable effect as `omit`, with a concise reason.
4. Detect follow-ups, partial fixes, reverts, and several PRs implementing one coherent outcome. Consolidate only when the combined wording remains accurate; retain every source PR/commit in the ledger.
5. Compare every candidate semantically with the target version section, if it already exists. Mark existing coverage, duplicates, stale bullets, and claims not supported by the audited range. `[Unreleased]` should remain empty and is not the source of release coverage.

Every ledger row must end as `include`, `covered`, `omit`, `reverted`, or `needs decision`. No source may disappear merely because it does not deserve its own bullet.

## 5. Draft and apply the changelog

Draft one concise bullet per notable outcome, not per commit. Follow the existing Elephc voice:

- lead with `Added`, `Changed`, `Fixed`, `Removed`, or `Security` where natural;
- say what users can now do or what failure is corrected;
- mention implementation detail only when it explains a constraint or material compatibility effect;
- do not claim broader PHP parity, target support, issue closure, or security coverage than the code and tests prove;
- group features and improvements before fixes, and order each group by user impact;
- preserve accurate existing wording unless consolidation or correction is explicitly approved.

Present a draft before editing, using this structure:

```markdown
## Release changelog audit

Range: <tag-sha>..<candidate-sha>
Coverage: <N> PRs, <M> direct commits, <K> total commits; 0 unresolved

### Proposed features and improvements
- ...

### Proposed fixes
- ...

### Coverage ledger
| Source | Shipped behavior | Existing coverage | Decision | Proposed bullet |
|---|---|---|---|---|

### Open decisions
- ...
```

If any row needs a decision, ask for it before modifying the file.

After user approval:

1. Create or update `## [<version>] - YYYY-MM-DD` immediately below the empty `## [Unreleased]` section. Write approved bullets directly into that numbered section and leave `[Unreleased]` empty.
2. Add or update the numbered release compare link at the bottom of the file, using the latest published release as its base.
3. Keep approved features/improvements before fixes and preserve intentional existing bullets.
4. Recount the before/after bullets and verify that every removal or consolidation was approved.
5. Run `git diff --check`, inspect the bounded changelog diff, and rerun the ledger against the same candidate SHA if the source range changed while drafting.
6. Commit the changelog.

Do not declare the changelog complete from a green diff alone: complete source reconciliation is the gate. If the candidate SHA moves afterward (new merges on `main`), rerun the ledger and reconcile the new sources before tagging.

## 6. Release automation

### Version stamping

Check [the release workflow](../../../.github/workflows/release.yml) when assessing the package version. After `verify-ci` verifies the tagged commit, the `prepare` job takes the version from the tag, sets it with `scripts/ci/set_workspace_version.py` (the workspace version, the exact requirements between the published crates, and their `Cargo.lock` entries), and pushes the bump commit to `main`. The `source` job hands that commit to the build jobs, which compare the resulting binary's version with the tag. The previous package version in the candidate checkout is expected before this workflow runs and requires no manual bump before tagging.

### Published crates

`python3 scripts/ci/check_published_crates.py` must report every published crate as registered on crates.io. A workspace crate the compiler started to build with during the range must be registered by a maintainer before the tag.

### Release dry run

Before tagging, the release workflow must pass on the candidate commit: `gh workflow run release.yml --ref main` once the release-preparation commits are on `main`. It builds the host tarballs, the iOS bridge archives in the release profile, every bridge bundle and the bundle index, and runs the tarball and bundle probes, exactly as a tag does; it signs, attests, pushes and publishes nothing. Pull Request CI never runs those jobs, so a failure there would otherwise first appear on the tag and block the GitHub release. Dispatching a workflow is an outward-facing action: confirm with the user before running it, then require the run to conclude `success`.

## Output format

Structure the final report as:

```
## Release Preparation Report

### 0. doc-update
Status: DONE / PENDING
Commit: <sha>

### 1. Candidate
Range: <last-release-sha>..<candidate-sha>
CI on candidate: PASS / FAIL (run links)

### 2. Static verification
README: PASS / FAIL
Docs: PASS / FAIL
Roadmap: PASS / FAIL
Test coverage: PASS / FAIL (PRs missing required tests)
Examples: PASS / FAIL (features without an example)
Code style: PASS / FAIL (missing preambles: N, uncommented or misaligned instructions: N, Co-Authored-By commits: N)

### 3. .plans
Removed: N, fixed: N, kept: N

### 4-5. Changelog
Coverage: N PRs, M direct commits, K total commits, U unresolved
Status: DRAFT AWAITING APPROVAL / APPLIED (<sha>)

### 6. Release automation
Published crates registered: YES / NO
Dry run: PASS / FAIL / NOT RUN

### Summary
Release ready: YES / NO
Action items: (numbered list of what remains before tagging)
```
