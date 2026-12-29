# php-src upstream watch

Tracks stable releases of [`php/php-src`](https://github.com/php/php-src) and
opens one GitHub issue per release tag, so elephc can follow PHP's evolution
between minor releases.

- Workflow: `.github/workflows/php-upstream-watch.yml` (weekly cron + manual
  dispatch).
- Script: `.github/scripts/php-upstream-watch.sh` (bash, `gh` + `jq` + `awk`).
- Tests: `.github/scripts/test_php-upstream-watch.sh` (run in CI by the
  `upstream-watch-tests` job).

## State

`php-src-watch.json` (created by the first run) in this directory records the
last seen stable tag per maintenance branch:

```json
{
  "schema": 1,
  "updated_at": "2026-09-28",
  "branches": { "8.4": "php-8.4.26", "8.5": "php-8.5.11" }
}
```

The watcher only opens an issue for a release newer than its branch's recorded
tag, so re-runs never duplicate. The file is committed by the workflow and only
rewritten when a branch pointer advances — a run that finds nothing new leaves
it untouched. The first run seeds the pointers **silently** (no issue burst);
pass `--kickoff` (or the workflow's `kickoff` input) to also open one issue for
each branch's current latest release. `--seed-only` never opens an issue either:
on a later run it moves a behind branch pointer to the branch's latest release
and skips the backlog in between on purpose. A branch that appears after the
state file was created files its whole fetched backlog on the next run (oldest
first), so a newly discovered branch cannot skip the releases published before
its first recorded pointer.

## What an issue contains

- Release metadata (branch, publish date, security/bug-fix kind) and the
  upstream release link.
- An **elephc baseline** section: whether the vendored
  `scripts/docs/php_baseline.json` snapshot is behind, plus a bump checklist
  (patch vs. new-minor differ).
- A **surface** section: the php-src modules touched, derived from the GitHub
  compare API, with a link to the upstream ChangeLog.
- The `NEWS` block for the release (embedded blocks are capped at 8 KB each,
  with a `… (truncated)` marker), and — for a minor's `.0` release — the
  `UPGRADING` highlights (with a quick "how much does elephc already cover"
  count for the New Functions section).

## Running it by hand

Requires an authenticated `gh` and `jq`:

```bash
# See what would be opened; writes nothing. A fresh checkout has no state
# file yet and a first run seeds silently, so pass --kickoff to preview the
# issues a kickoff would open.
GH_TOKEN=... bash .github/scripts/php-upstream-watch.sh --dry-run --kickoff

# Record the current branch pointers without opening any issue.
GH_TOKEN=... bash .github/scripts/php-upstream-watch.sh --seed-only
```

Useful flags: `--kickoff` (open the current latest per branch on a first run),
`--seed-only` (never open issues this run), `--no-milestone`, `--min-minor 8.2`
(oldest branch to watch), `--max-issues 20` (flood guard), `--state PATH`,
`--repo OWNER/NAME`.

Issues are grouped under a `PHP X.Y` milestone (created on demand; disable with
`--no-milestone`) and labelled `type:chore` and `topic:php-compat`; the body
carries a `<!-- php-src-watch:php-X.Y.Z -->` marker that the dedup search
matches on.

## Failure handling

The watcher fails closed rather than silently dropping releases:

- A corrupt or wrongly-shaped state file aborts the run — reseeding over it
  would refile every branch's whole backlog. Repair the file by hand.
- A failed dedup search or issue creation aborts the run; state still advances
  through the tags whose issues were opened (or already existed), so the next
  run retries only the unfiled tail — a failed `--kickoff` is retried instead
  of being silently re-seeded past its releases.
- Enrichment failures skip the affected **branch** for that run: other
  branches still file their issues and the run exits non-zero at the end. A
  failed NEWS or `.0` UPGRADING fetch is retried three times first; a fetch
  that succeeds but parses to no block / no recognized section blocks the
  branch immediately. The branch pointer stays behind the failed tag, so the
  next run retries it — enrichments are never silently dropped. A tag that
  already has an issue skips enrichment entirely (the dedup search runs
  first).
- The `--max-issues` flood guard cuts round-robin across branches (oldest patch
  first within each branch) so no branch starves behind another's backlog while
  the cap covers the watched branches, and a deferred branch keeps its pointer
  just behind its first planned tag so the next run retries it without
  refiling its backlog.
