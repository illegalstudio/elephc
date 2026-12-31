#!/usr/bin/env bash
#
# Tests for php-upstream-watch.sh.
#
# Runs pure-helper unit checks against in-memory fixtures, then a full
# end-to-end pass with a fake `gh` on PATH (dry-run and real issue creation,
# including dedup/state), so the watcher can be validated without network access.
#
# Called from:
#   .github/workflows/ci.yml, `upstream-watch-tests` job (ubuntu-latest)
#   Locally: bash .github/scripts/test_php-upstream-watch.sh
#
# Key details:
#   - Portable across bash 3.2 (macOS) and bash 5 (Ubuntu); no associative
#     arrays and no ${var,,} case folding.
#   - The watcher is sourced WITHOUT set -e, so individual assertions can fail
#     without aborting the suite; a non-zero exit at the end reports failure.

set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=php-upstream-watch.sh
. "$HERE/php-upstream-watch.sh"

failures=0
pass() { printf 'ok   - %s\n' "$1"; }
fail() { printf 'FAIL - %s\n' "$1" >&2; failures=$(( failures + 1 )); }

assert_eq() { # desc expected actual
  if [ "$2" = "$3" ]; then pass "$1"; else fail "$1 (expected [$2], got [$3])"; fi
}

assert_contains() { # desc needle haystack
  case "$3" in
    *"$2"*) pass "$1" ;;
    *) fail "$1 (missing [$2] in output)" ;;
  esac
}

assert_file_contains() { # desc needle file
  if [ -f "$3" ] && grep -qF -- "$2" "$3"; then
    pass "$1"
  else
    fail "$1 (missing [$2] in $3)"
  fi
}

assert_file_lacks() { # desc needle file
  if [ ! -f "$3" ]; then
    fail "$1 (file $3 does not exist; the assertion would pass vacuously)"
  elif grep -qF -- "$2" "$3"; then
    fail "$1 (unexpected [$2] in $3)"
  else
    pass "$1"
  fi
}

# make_news FILE VER... -> NEWS fixture with one parseable section per version.
# Every version a test opens needs a section: the watcher blocks a branch whose
# NEWS fetch succeeds but parses to no block for that version.
make_news() {
  local file="$1"; shift
  {
    printf 'PHP                                                                        NEWS\n'
    printf '|||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||\n'
    for v in "$@"; do
      printf '24 Sep 2026, PHP %s\n\n' "$v"
      printf -- '- Core:\n  . Fixed a thing in array_first(). (Someone)\n\n'
      printf '|||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||\n'
    done
  } >"$file"
}

WORK="$(mktemp -d "${TMPDIR:-/tmp}/php-watch-test.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
FIX="$WORK/fixtures"
mkdir -p "$FIX" "$WORK/bin"

# ---------------------------------------------------------------------------
# Fixtures
# ---------------------------------------------------------------------------

cat >"$FIX/releases.json" <<'JSON'
[
 {"tag_name":"php-8.5.11","draft":false,"prerelease":false,"html_url":"https://example/8511","published_at":"2026-09-24T12:00:00Z","body":"This is a security release."},
 {"tag_name":"php-8.5.10","draft":false,"prerelease":false,"html_url":"https://example/8510","published_at":"2026-08-28T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.4.26","draft":false,"prerelease":false,"html_url":"https://example/8426","published_at":"2026-09-24T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.4.25","draft":false,"prerelease":false,"html_url":"https://example/8425","published_at":"2026-08-28T12:00:00Z","body":"release"},
 {"tag_name":"php-8.6.0RC3","draft":false,"prerelease":true,"html_url":"https://example/86rc3","published_at":"2026-09-01T12:00:00Z","body":"rc"},
 {"tag_name":"php-8.1.99","draft":false,"prerelease":false,"html_url":"https://example/8199","published_at":"2025-01-01T12:00:00Z","body":"old"}
]
JSON

cat >"$FIX/NEWS" <<'NEWS'
PHP                                                                        NEWS
|||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||
24 Sep 2026, PHP 8.5.11

- Core:
  . Fixed a thing in array_first(). (Someone)

|||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||
28 Aug 2026, PHP 8.5.10

- Core:
  . Fixed an older thing. (Someone)

|||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||
24 Sep 2026, PHP 8.4.26

- GD:
  . Fixed a gd thing. (Someone)

|||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||
28 Aug 2026, PHP 8.4.25

- Core:
  . Fixed an older 8.4.25 thing. (Someone)
NEWS

cat >"$FIX/UPGRADING" <<'UPG'
PHP 8.5 UPGRADE NOTES

1. New Functions
2. New Global Constants

========================================
1. New Functions
========================================

- Core:
  . Added array_first() and array_last().

========================================
2. New Global Constants
========================================

- Core:
  . Added PHP_NEW_CONST.
UPG

cat >"$FIX/compare.json" <<'JSON'
{"files":[
 {"filename":"ext/dom/a.c"},
 {"filename":"ext/dom/b.c"},
 {"filename":"ext/dom/tests/foo.phpt"},
 {"filename":"ext/dom/tests/bar.phpt"},
 {"filename":"ext/standard/tests/strings/baz.phpt"},
 {"filename":"Zend/zend.c"},
 {"filename":"Zend/tests/qux.phpt"},
 {"filename":"main/tests/main.phpt"},
 {"filename":"sapi/cli/tests/cli.phpt"},
 {"filename":"README.md"},
 {"filename":"tests/dom/foo.phpt"}
]}
JSON

cat >"$FIX/baseline.json" <<'JSON'
{"php_version":"8.5.10"}
JSON

cat >"$WORK/bin/gh" <<'GH'
#!/usr/bin/env bash
set -u
fix="${FIXTURE_DIR:?}"
cmd="${1:-}"; shift || true
# Every invocation is logged so tests can assert that no API work happened.
printf '%s\n' "$cmd" >>"$fix/gh_calls.log"
case "$cmd" in
  api)
    # Guard: `gh api` with a field defaults to POST, which 404s on read-only
    # endpoints. The watcher must always pair `-f` with `-X GET`.
    has_field=0; has_post=0; explicit_method=0; prev=""
    for a in "$@"; do
      case "$a" in
        -f|--field|-F|--raw-field|-f=*|--field=*|-F=*|--raw-field=*) has_field=1 ;;
        -X|-X=*|--method|--method=*) explicit_method=1 ;;
        --method=POST|-X=POST) has_post=1 ;;
      esac
      if [ "$prev" = "-X" ] || [ "$prev" = "--method" ]; then
        [ "$a" = "POST" ] && has_post=1
      fi
      prev="$a"
    done
    if [ "$has_field" -eq 1 ] && [ "$explicit_method" -ne 1 ]; then
      printf 'fake gh: `gh api` with a field must set the method explicitly (add -X GET)\n' >&2
      exit 1
    fi
    # Find the endpoint: the first argument that is neither a flag nor a flag value.
    endpoint=""; expect_value=0
    for a in "$@"; do
      if [ "$expect_value" -eq 1 ]; then expect_value=0; continue; fi
      case "$a" in
        -X|--method) expect_value=1; continue ;;
        -X=*|--method=*) continue ;;
        -*) continue ;;
      esac
      endpoint="$a"; break
    done
    case "$endpoint" in
      *"/releases"*) cat "$fix/releases.json" ;;
      *"/contents/NEWS"*)
        printf 'attempt\n' >>"$fix/news_attempts.log"
        if [ "${NEWS_FAILED:-0}" = "1" ]; then
          printf 'fake gh: NEWS unavailable\n' >&2
          exit 1
        fi
        cat "$fix/NEWS" ;;
      *"/contents/UPGRADING"*)
        printf 'attempt\n' >>"$fix/upg_attempts.log"
        if [ "${UPGRADING_FAILED:-0}" = "1" ]; then
          printf 'fake gh: UPGRADING unavailable\n' >&2
          exit 1
        fi
        cat "$fix/UPGRADING" ;;
      *"/compare/"*)
        if [ "${COMPARE_FAILED:-0}" = "1" ]; then
          printf 'fake gh: compare unavailable\n' >&2
          exit 1
        fi
        cat "$fix/compare.json" ;;
      *"/milestones"*)
        if [ "$has_post" -eq 1 ]; then
          if [ "${MILESTONE_FAILED:-0}" = "1" ]; then
            printf 'fake gh: milestone creation unavailable\n' >&2
            exit 1
          fi
          printf '{"number": 1}\n'
        else printf '[]\n'; fi ;;
      *"search/issues"*)
        if [ "${SEARCH_FAILED:-0}" = "1" ]; then
          printf 'fake gh: issue search unavailable\n' >&2
          exit 1
        fi
        printf '%s\n' "${SEARCH_COUNT:-0}" ;;
      *) printf '{}\n' ;;
    esac
    ;;
  label)
    sub="${1:-}"; shift || true
    case "$sub" in
      create)
        # LABELS_MISSING models a token that can neither see nor create labels.
        if [ "${LABELS_MISSING:-0}" = "1" ]; then
          printf 'fake gh: label creation unavailable\n' >&2
          exit 1
        fi
        printf '%s\n' "${1:-}" >>"$fix/created_labels.log"
        printf 'created\n' ;;
      *)
        # LIST: the default fixture has both labels; LABELS_MISSING and
        # LABEL_CREATE_OK start empty and only report what was created.
        if [ "${LABELS_MISSING:-0}" = "1" ] || [ "${LABEL_CREATE_OK:-0}" = "1" ]; then
          if [ -f "$fix/created_labels.log" ]; then cat "$fix/created_labels.log"; else printf '\n'; fi
        else
          printf 'type:chore\ntopic:php-compat\n'
        fi ;;
    esac ;;
  issue)
    sub="${1:-}"; shift || true
    if [ "$sub" = "create" ]; then
      if [ "${ISSUE_CREATE_FAILED:-0}" = "1" ]; then
        printf 'fake gh: issue creation unavailable\n' >&2
        exit 1
      fi
      # ISSUE_CREATE_FAIL_TAG fails only the creation whose arguments mention
      # that tag (via --body-file), to model a mid-run partial failure.
      if [ -n "${ISSUE_CREATE_FAIL_TAG:-}" ]; then
        for a in "$@"; do
          case "$a" in
            *"$ISSUE_CREATE_FAIL_TAG"*)
              printf 'fake gh: issue creation failed for %s\n' "$ISSUE_CREATE_FAIL_TAG" >&2
              exit 1 ;;
          esac
        done
      fi
      printf '%s\n' "$*" >>"$fix/issue_args.log"
      prev=""
      for a in "$@"; do
        if [ "$prev" = "--title" ]; then printf '%s\n' "$a" >>"$fix/titles.log"; fi
        if [ "$prev" = "--body-file" ]; then cp "$a" "$fix/body_$(basename "$a")"; fi
        prev="$a"
      done
      printf 'https://github.com/example/issues/1\n'
    fi
    ;;
  *) printf '{}\n' ;;
esac
exit 0
GH
chmod +x "$WORK/bin/gh"
export FIXTURE_DIR="$FIX"
export PATH="$WORK/bin:$PATH"
export GH_TOKEN=fake-token

# ---------------------------------------------------------------------------
# Pure helpers
# ---------------------------------------------------------------------------

assert_eq "version_gt true" "yes" "$(version_gt 8.5.11 8.5.10 && echo yes || echo no)"
assert_eq "version_gt false" "no" "$(version_gt 8.5.10 8.5.11 && echo yes || echo no)"
assert_eq "baseline newer-patch" "newer-patch" "$(baseline_kind 8.5.11 8.5.10)"
assert_eq "baseline current" "current" "$(baseline_kind 8.5.10 8.5.10)"
assert_eq "baseline older" "current" "$(baseline_kind 8.4.26 8.5.10)"
assert_eq "baseline newer-minor" "newer-minor" "$(baseline_kind 8.6.0 8.5.10)"

news="$(extract_news_section "$FIX/NEWS" 8.5.11)"
assert_contains "news section body" "Fixed a thing in array_first()" "$news"
case "$news" in
  *"older thing"*) fail "news section must stop at the next release" ;;
  *) pass "news section stops at the next release" ;;
esac

titles="$(emit_upgrading_sections "$WORK" "$FIX/UPGRADING")"
assert_contains "upgrading title" "New Functions" "$titles"

# The fixture carries six test files (tests/ segments and .phpt) next to three
# code files; only the code files may be counted.
assert_eq "modules summary" "ext/dom x2, core (Zend) x1" "$(modules_summary "$FIX/compare.json")"

# render_upgrading: embeds the section and reports elephc coverage.
mkdir -p "$WORK/render"
printf '01\tNew Functions\n' >"$WORK/render/titles.tsv"
printf -- '- Core:\n  . Added array_first() and array_unknown().\n' >"$WORK/render/upg_01.txt"
printf 'array_first\n' >"$WORK/covered.txt"
: >"$WORK/upg_body.md"
render_upgrading "$WORK/upg_body.md" "$WORK/render/titles.tsv" "$WORK/render" "$WORK/covered.txt"
assert_file_contains "upgrading embeds section" "**New Functions**" "$WORK/upg_body.md"
assert_file_contains "upgrading reports coverage" "elephc covers 1" "$WORK/upg_body.md"
assert_file_contains "upgrading lists uncovered" "array_unknown" "$WORK/upg_body.md"

normalized="$(normalize_releases "$(min_minor_num 8.2)" <"$FIX/releases.json")"
assert_eq "normalize keeps watched stable" "2" "$(printf '%s' "$normalized" | jq '[.[] | select(.tag == "php-8.5.11" or .tag == "php-8.4.26")] | length')"
assert_eq "normalize drops prerelease" "0" "$(printf '%s' "$normalized" | jq '[.[] | select(.tag == "php-8.6.0RC3")] | length')"
assert_eq "normalize drops below min-minor" "0" "$(printf '%s' "$normalized" | jq '[.[] | select(.tag == "php-8.1.99")] | length')"

assert_eq "plan fresh opens latest per branch" "2" "$(plan_releases "$normalized" '{}' 0 0 | jq 'length')"
assert_eq "plan seed opens nothing" "0" "$(plan_releases "$normalized" '{}' 1 0 | jq 'length')"
assert_eq "plan state current opens nothing" "0" "$(plan_releases "$normalized" '{"8.5":"php-8.5.11","8.4":"php-8.4.26"}' 0 1 | jq 'length')"
assert_eq "plan state behind opens both" "2" "$(plan_releases "$normalized" '{"8.5":"php-8.5.10","8.4":"php-8.4.25"}' 0 1 | jq 'length')"
assert_eq "plan chains compare base" "php-8.5.10" "$(plan_releases "$normalized" '{"8.5":"php-8.5.10","8.4":"php-8.4.26"}' 0 1 | jq -r '.[] | select(.tag == "php-8.5.11") | .prev_tag')"
# Seed mode must plan nothing even when an existing branch pointer is behind:
# --seed-only promises "record pointers, open nothing" (review regression:
# it used to open the backlog between the recorded pointer and the latest).
assert_eq "plan seed with existing state opens nothing" "0" \
  "$(plan_releases "$normalized" '{"8.5":"php-8.5.10","8.4":"php-8.4.25"}' 1 1 | jq 'length')"

# A branch missing from an existing state plans its whole fetched backlog
# (a late-discovered branch must not lose the releases before its newest);
# a true first run (no state file) stays latest-only for the kickoff guard.
newbranch='[{"tag_name":"php-8.6.1","draft":false,"prerelease":false,"html_url":"https://example/861","published_at":"2026-11-19T12:00:00Z","body":"This is a bug fix release."},{"tag_name":"php-8.6.0","draft":false,"prerelease":false,"html_url":"https://example/860","published_at":"2026-10-22T12:00:00Z","body":"This is a security release."}]'
newnorm="$(normalize_releases "$(min_minor_num 8.2)" <<<"$newbranch")"
assert_eq "plan unknown branch opens the fetched backlog" "2" \
  "$(plan_releases "$newnorm" '{"8.4":"php-8.4.26"}' 0 1 | jq 'length')"
assert_eq "plan unknown branch starts at its oldest" "true" \
  "$(plan_releases "$newnorm" '{"8.4":"php-8.4.26"}' 0 1 | jq -r '.[] | select(.tag == "php-8.6.0") | .first | tostring')"
assert_eq "plan unknown branch chains prev" "php-8.6.0" \
  "$(plan_releases "$newnorm" '{"8.4":"php-8.4.26"}' 0 1 | jq -r '.[] | select(.tag == "php-8.6.1") | .prev_tag')"
assert_eq "plan fresh stays latest-only" "1" "$(plan_releases "$newnorm" '{}' 0 0 | jq 'length')"

# ---------------------------------------------------------------------------
# End-to-end: dry run (no writes)
# ---------------------------------------------------------------------------

dry_out="$WORK/dry.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state.json" \
  --baseline "$FIX/baseline.json" --dry-run --kickoff >"$dry_out" 2>&1 || true
assert_file_contains "dry-run plans 8.5.11" "would open: [php-src] PHP 8.5.11 released" "$dry_out"
assert_file_contains "dry-run plans 8.4.26" "would open: [php-src] PHP 8.4.26 released" "$dry_out"
if [ -f "$WORK/state.json" ]; then
  fail "dry-run must not write state"
else
  pass "dry-run writes no state"
fi

# Dry-run must honour the (read-only) dedup search.
SEARCH_COUNT=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-dry2.json" --baseline "$FIX/baseline.json" --dry-run --kickoff \
  >"$WORK/dry2.log" 2>&1 || true
assert_file_contains "dry-run reports an existing issue" "already exists" "$WORK/dry2.log"
if grep -qF "would open:" "$WORK/dry2.log"; then
  fail "dry-run must not claim it would open an existing issue"
else
  pass "dry-run does not claim to open existing issues"
fi

# ---------------------------------------------------------------------------
# End-to-end: silent first run, then a real run with fake gh, then a second run
# ---------------------------------------------------------------------------

# A first run without --kickoff seeds silently (no issue burst).
: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-silent.json" \
  --baseline "$FIX/baseline.json" >"$WORK/silent.log" 2>&1 || fail "silent first run exited non-zero"
if [ -s "$FIX/titles.log" ]; then
  fail "silent first run must open nothing"
else
  pass "silent first run opens nothing"
fi
assert_file_contains "silent first run seeds pointers" "recording branch pointers only" "$WORK/silent.log"
assert_eq "silent first run records state" "2" "$(jq '.branches | length' "$WORK/state-silent.json")"

: >"$FIX/titles.log"
: >"$FIX/issue_args.log"
run1="$WORK/run1.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state.json" \
  --baseline "$FIX/baseline.json" --kickoff >"$run1" 2>&1 || fail "first real run exited non-zero"
assert_file_contains "first run opens 8.5.11" "[php-src] PHP 8.5.11 released" "$FIX/titles.log"
assert_file_contains "first run opens 8.4.26" "[php-src] PHP 8.4.26 released" "$FIX/titles.log"
assert_eq "state records both branches" "2" "$(jq '.branches | length' "$WORK/state.json")"
assert_eq "state records 8.5.11" "php-8.5.11" "$(jq -r '.branches["8.5"]' "$WORK/state.json")"
assert_file_contains "issue body carries marker" "<!-- php-src-watch:php-8.5.11 -->" \
  "$FIX/body_body_php-8.5.11.md"
assert_file_contains "issue body links the changelog" "ChangeLog-8.php#8.5.11" \
  "$FIX/body_body_php-8.5.11.md"
assert_file_contains "first run sets the PHP milestone" "--milestone PHP 8.5" "$FIX/issue_args.log"

state_snapshot="$(cat "$WORK/state.json")"
: >"$FIX/titles.log"
run2="$WORK/run2.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state.json" \
  --baseline "$FIX/baseline.json" >"$run2" 2>&1 || fail "second real run exited non-zero"
if [ -s "$FIX/titles.log" ]; then
  fail "second run must not re-open issues"
else
  pass "second run opens nothing (state is current)"
fi
assert_eq "second run does not rewrite state" "$state_snapshot" "$(cat "$WORK/state.json")"

# ---------------------------------------------------------------------------
# End-to-end: flood guard must not advance a pointer past a deferred release
# ---------------------------------------------------------------------------

# With --max-issues 1 on a first --kickoff run, the round-robin cut opens
# 8.4.26 and defers 8.5.11. The deferred branch's pointer is recorded just
# behind its first planned tag (php-8.5.10, the item's prev_tag) instead of
# staying absent: the next run retries the deferred tag through a normal
# chain, without refiling the branch's whole fetched backlog (which is what
# an absent pointer would trigger via chain_all and would cancel the kickoff
# burst guard).
: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-flood.json" \
  --baseline "$FIX/baseline.json" --kickoff --max-issues 1 >"$WORK/flood1.log" 2>&1 \
  || fail "flood-guard run exited non-zero"
assert_file_contains "flood guard opens the oldest planned issue" "PHP 8.4.26 released" "$FIX/titles.log"
assert_file_lacks "flood guard defers the newest issue" "PHP 8.5.11 released" "$FIX/titles.log"
assert_file_contains "flood guard logs the deferral" "deferred to a later run" "$WORK/flood1.log"
assert_eq "flood guard records the opened branch" "php-8.4.26" "$(jq -r '.branches["8.4"]' "$WORK/state-flood.json")"
assert_eq "flood guard holds the deferred branch just behind its planned tag" "php-8.5.10" \
  "$(jq -r '.branches["8.5"] // "absent"' "$WORK/state-flood.json")"

# The deferred branch is retried on the next run through a chain from its
# held pointer: only the deferred 8.5.11 tag is filed, not the whole backlog.
: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-flood.json" \
  --baseline "$FIX/baseline.json" >"$WORK/flood2.log" 2>&1 \
  || fail "flood-guard retry run exited non-zero"
assert_file_contains "flood guard retries the deferred branch" "PHP 8.5.11 released" "$FIX/titles.log"
assert_file_lacks "flood guard keeps the kickoff burst guard on retry" "PHP 8.5.10 released" "$FIX/titles.log"
assert_eq "flood guard records the retried pointer" "php-8.5.11" "$(jq -r '.branches["8.5"]' "$WORK/state-flood.json")"

# ---------------------------------------------------------------------------
# End-to-end: flood guard cuts round-robin without losing a tag
# ---------------------------------------------------------------------------

# State records php-8.4.0 / php-8.5.0 while every stable patch on both branches
# is waiting: 8.4.1..8.4.5 plus 8.5.1. The round-robin cut interleaves the
# branches (oldest patch first within each), so --max-issues 3 makes run one
# open 8.4.1, 8.5.1, 8.4.2 — the young 8.5 branch is NOT starved behind the
# 8.4 backlog (a branch-grouped cut would have filed 8.4.1-8.4.3 and delayed
# the 8.5 security release by weeks). Each branch still files a contiguous
# oldest prefix, so no pointer ever jumps past an unfiled tag; the two runs
# must file all six tags and end with every pointer on the branch's latest.
CHAIN="$WORK/fixtures-chain"
mkdir -p "$CHAIN"
cp "$FIX/UPGRADING" "$FIX/compare.json" "$FIX/baseline.json" "$CHAIN/"
make_news "$CHAIN/NEWS" 8.4.1 8.4.2 8.4.3 8.4.4 8.4.5 8.5.1
cat >"$CHAIN/releases.json" <<'JSON'
[
 {"tag_name":"php-8.5.1","draft":false,"prerelease":false,"html_url":"https://example/85p1","published_at":"2026-01-22T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.4.5","draft":false,"prerelease":false,"html_url":"https://example/84p5","published_at":"2026-01-22T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.4.4","draft":false,"prerelease":false,"html_url":"https://example/84p4","published_at":"2025-12-18T12:00:00Z","body":"This is a security release."},
 {"tag_name":"php-8.4.3","draft":false,"prerelease":false,"html_url":"https://example/84p3","published_at":"2025-11-20T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.4.2","draft":false,"prerelease":false,"html_url":"https://example/84p2","published_at":"2025-10-16T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.4.1","draft":false,"prerelease":false,"html_url":"https://example/84p1","published_at":"2025-09-18T12:00:00Z","body":"This is a bug fix release."}
]
JSON
printf '{"schema":1,"updated_at":"2025-09-01","branches":{"8.4":"php-8.4.0","8.5":"php-8.5.0"}}\n' \
  >"$WORK/state-chain.json"
CHAIN_ARGS=(--repo example/elephc --state "$WORK/state-chain.json" --baseline "$CHAIN/baseline.json")

: >"$CHAIN/titles.log"
FIXTURE_DIR="$CHAIN" bash "$HERE/php-upstream-watch.sh" "${CHAIN_ARGS[@]}" \
  --max-issues 3 >"$WORK/chain1.log" 2>&1 || fail "chain run 1 exited non-zero"
cp "$CHAIN/titles.log" "$WORK/chain1-titles.txt"
assert_eq "chain run 1 opens the flood cap" "3" "$(wc -l <"$WORK/chain1-titles.txt" | tr -d ' ')"
assert_file_contains "chain run 1 opens the chain head" "PHP 8.4.1 released" "$WORK/chain1-titles.txt"
assert_file_contains "chain run 1 does not starve the young branch" "PHP 8.5.1 released" "$WORK/chain1-titles.txt"
assert_file_contains "chain run 1 opens the round-robin third slot" "PHP 8.4.2 released" "$WORK/chain1-titles.txt"
assert_file_lacks "chain run 1 skips the mid-chain tail" "PHP 8.4.3 released" "$WORK/chain1-titles.txt"
assert_file_lacks "chain run 1 skips the newest patch" "PHP 8.4.5 released" "$WORK/chain1-titles.txt"
assert_eq "chain run 1 advances each pointer through opened tags only" "php-8.4.2" \
  "$(jq -r '.branches["8.4"]' "$WORK/state-chain.json")"
assert_eq "chain run 1 advances the young branch too" "php-8.5.1" \
  "$(jq -r '.branches["8.5"]' "$WORK/state-chain.json")"

# Run 2: the mid-chain remainder (8.4.3-8.4.5) fits under the cap; 8.5 is
# current. prev_tag must chain from the new pointer, not restart from the
# branch head.
: >"$CHAIN/titles.log"
FIXTURE_DIR="$CHAIN" bash "$HERE/php-upstream-watch.sh" "${CHAIN_ARGS[@]}" \
  --max-issues 3 >"$WORK/chain2.log" 2>&1 || fail "chain run 2 exited non-zero"
cp "$CHAIN/titles.log" "$WORK/chain2-titles.txt"
assert_eq "chain run 2 opens the remainder" "3" "$(wc -l <"$WORK/chain2-titles.txt" | tr -d ' ')"
assert_file_contains "chain run 2 opens the deferred patch" "PHP 8.4.3 released" "$WORK/chain2-titles.txt"
assert_file_contains "chain run 2 opens the next patch" "PHP 8.4.4 released" "$WORK/chain2-titles.txt"
assert_file_contains "chain run 2 opens the last 8.4 patch" "PHP 8.4.5 released" "$WORK/chain2-titles.txt"
assert_file_lacks "chain run 2 does not re-open filed tags" "PHP 8.4.1 released" "$WORK/chain2-titles.txt"
assert_file_lacks "chain run 2 does not re-open the young branch" "PHP 8.5.1 released" "$WORK/chain2-titles.txt"
assert_eq "chain run 2 ends 8.4 on its latest" "php-8.4.5" \
  "$(jq -r '.branches["8.4"]' "$WORK/state-chain.json")"
assert_eq "chain run 2 leaves 8.5 on its latest" "php-8.5.1" \
  "$(jq -r '.branches["8.5"]' "$WORK/state-chain.json")"

# Run 3: state is current, so nothing is planned and state is untouched.
state_snapshot="$(cat "$WORK/state-chain.json")"
: >"$CHAIN/titles.log"
FIXTURE_DIR="$CHAIN" bash "$HERE/php-upstream-watch.sh" "${CHAIN_ARGS[@]}" \
  >"$WORK/chain3.log" 2>&1 || fail "chain run 3 exited non-zero"
if [ -s "$CHAIN/titles.log" ]; then
  fail "chain run 3 must open nothing once state is current"
else
  pass "chain run 3 opens nothing once state is current"
fi
assert_eq "chain run 3 does not rewrite state" "$state_snapshot" "$(cat "$WORK/state-chain.json")"

assert_eq "chain files every pending tag exactly once" "6" "$(cat "$WORK/chain1-titles.txt" "$WORK/chain2-titles.txt" | wc -l | tr -d ' ')"

# ---------------------------------------------------------------------------
# End-to-end: --seed-only must open nothing even with outdated state
# ---------------------------------------------------------------------------

# --seed-only with an existing, behind state promises "record pointers, open
# nothing": both branches are recorded as current, and any pending backlog
# (8.4.26, 8.5.11) is skipped deliberately instead of being opened.
printf '{"schema":1,"updated_at":"2026-08-01","branches":{"8.5":"php-8.5.10","8.4":"php-8.4.25"}}\n' \
  >"$WORK/state-seed.json"
: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-seed.json" \
  --baseline "$FIX/baseline.json" --seed-only >"$WORK/seed-existing.log" 2>&1 \
  || fail "seed-only run with existing state exited non-zero"
if [ -s "$FIX/titles.log" ]; then
  fail "seed-only must not open issues with existing state"
else
  pass "seed-only opens no issue with existing state"
fi
assert_file_contains "seed-only logs its silent re-record" "recording branch pointers without opening issues" "$WORK/seed-existing.log"
assert_eq "seed-only re-records the behind 8.5 pointer" "php-8.5.11" "$(jq -r '.branches["8.5"]' "$WORK/state-seed.json")"
assert_eq "seed-only re-records the behind 8.4 pointer" "php-8.4.26" "$(jq -r '.branches["8.4"]' "$WORK/state-seed.json")"

# The re-seeded state makes the next normal run plan nothing.
: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-seed.json" \
  --baseline "$FIX/baseline.json" >"$WORK/seed-after.log" 2>&1 \
  || fail "post-seed run exited non-zero"
if [ -s "$FIX/titles.log" ]; then
  fail "post-seed run must not re-open the skipped backlog"
else
  pass "post-seed run plans nothing after the re-seed"
fi

# ---------------------------------------------------------------------------
# End-to-end: a late-discovered branch files its full backlog, including .0
# ---------------------------------------------------------------------------

# State knows 8.4/8.5 but not 8.6. The fetched releases include BOTH 8.6.0 and
# 8.6.1: the run must file both — 8.6.0 keeps its UPGRADING highlights, its
# coverage count and the new-minor baseline checklist, and 8.6.1 chains from
# it — instead of jumping the pointer straight to 8.6.1 and losing 8.6.0.
NEWB="$WORK/fixtures-new-branch"
mkdir -p "$NEWB"
cp "$FIX/UPGRADING" "$FIX/compare.json" "$FIX/baseline.json" "$NEWB/"
make_news "$NEWB/NEWS" 8.6.0 8.6.1
# Deterministic coverage: the "New Functions" section mentions array_first()
# and array_last(); this synthetic registry covers only array_first().
printf '[{"name":"array_first"}]\n' >"$NEWB/registry.json"
cat >"$NEWB/releases.json" <<'JSON'
[
 {"tag_name":"php-8.6.1","draft":false,"prerelease":false,"html_url":"https://example/new861","published_at":"2026-11-19T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.6.0","draft":false,"prerelease":false,"html_url":"https://example/new860","published_at":"2026-10-22T12:00:00Z","body":"This is a security release."}
]
JSON
printf '{"schema":1,"updated_at":"2026-10-01","branches":{"8.4":"php-8.4.26","8.5":"php-8.5.11"}}\n' \
  >"$WORK/state-newbranch.json"
: >"$NEWB/titles.log"
FIXTURE_DIR="$NEWB" bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-newbranch.json" --baseline "$NEWB/baseline.json" \
  --builtin-registry "$NEWB/registry.json" >"$WORK/newbranch.log" 2>&1 \
  || fail "late-branch run exited non-zero"
assert_eq "late branch files every fetched release" "2" "$(wc -l <"$NEWB/titles.log" | tr -d ' ')"
assert_file_contains "late branch opens the .0 release" "PHP 8.6.0 released" "$NEWB/titles.log"
assert_file_contains "late branch opens the next patch" "PHP 8.6.1 released" "$NEWB/titles.log"
assert_file_contains "late branch .0 body carries marker" "<!-- php-src-watch:php-8.6.0 -->" "$NEWB/body_body_php-8.6.0.md"
assert_file_contains "late branch .0 flags first stable on branch" "first stable release seen on this branch" "$NEWB/body_body_php-8.6.0.md"
assert_file_contains "minor .0 body embeds UPGRADING highlights" "UPGRADING highlights" "$NEWB/body_body_php-8.6.0.md"
assert_file_contains "minor .0 body embeds the New Functions section" "**New Functions**" "$NEWB/body_body_php-8.6.0.md"
assert_file_contains "minor .0 body reports the coverage count" "elephc covers 1" "$NEWB/body_body_php-8.6.0.md"
assert_file_contains "minor .0 body lists uncovered functions" "array_last" "$NEWB/body_body_php-8.6.0.md"
assert_file_contains "minor .0 body carries the new-minor checklist" "opens the **8.6** branch" "$NEWB/body_body_php-8.6.0.md"
assert_file_contains "minor .0 checklist names the profile bump" 'profile to `--php-version`' "$NEWB/body_body_php-8.6.0.md"
assert_file_lacks "checklist never asks to commit regenerated pages" "and the regenerated pages" "$NEWB/body_body_php-8.6.0.md"
assert_file_contains "checklist commits only the baseline snapshot" '6. Commit `scripts/docs/php_baseline.json` only' "$NEWB/body_body_php-8.6.0.md"
assert_file_contains "checklist leaves generated docs to the nightly workflow" "nightly workflow" "$NEWB/body_body_php-8.6.0.md"
assert_eq "late branch ends on its latest" "php-8.6.1" "$(jq -r '.branches["8.6"]' "$WORK/state-newbranch.json")"
assert_eq "late branch run leaves recorded branches untouched" "php-8.5.11" "$(jq -r '.branches["8.5"]' "$WORK/state-newbranch.json")"

# ---------------------------------------------------------------------------
# End-to-end: a failed dedup search aborts instead of risking duplicates
# ---------------------------------------------------------------------------

# A transient search outage must not read as "no duplicates": the run stops
# with a non-zero exit, opens nothing, and leaves state untouched, so the next
# run retries cleanly once the search API answers again.
printf '{"schema":1,"updated_at":"2026-09-01","branches":{"8.5":"php-8.5.10","8.4":"php-8.4.25"}}\n' \
  >"$WORK/state-searchfail.json"
searchfail_snapshot="$(cat "$WORK/state-searchfail.json")"
: >"$FIX/titles.log"
rc=0
SEARCH_FAILED=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-searchfail.json" --baseline "$FIX/baseline.json" \
  >"$WORK/searchfail.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then
  fail "failed dedup search must abort the run (exit non-zero)"
else
  pass "failed dedup search aborts the run"
fi
assert_file_lacks "failed dedup search opens no issue" "PHP 8.5.11 released" "$FIX/titles.log"
assert_file_contains "failed dedup search explains the abort" "duplicate search failed" "$WORK/searchfail.log"
assert_eq "failed dedup search leaves state untouched" "$searchfail_snapshot" "$(cat "$WORK/state-searchfail.json")"

# ---------------------------------------------------------------------------
# End-to-end: a corrupt state file fails closed instead of reseeding
# ---------------------------------------------------------------------------

# A truncated state file must abort the run: falling back to {} would make
# every branch look late-discovered and refile its whole backlog (chain_all)
# on every run. The file must be left for a human to repair.
printf '{"schema":1,"branches":{"8.5":"php-8.5.10",' >"$WORK/state-corrupt.json"
corrupt_snapshot="$(cat "$WORK/state-corrupt.json")"
: >"$FIX/titles.log"
rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-corrupt.json" --baseline "$FIX/baseline.json" \
  >"$WORK/corrupt.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then
  fail "corrupt state file must abort the run (exit non-zero)"
else
  pass "corrupt state file aborts the run"
fi
assert_file_contains "corrupt state file explains the abort" "corrupt" "$WORK/corrupt.log"
assert_file_lacks "corrupt state file opens no issue" "PHP 8.5.11 released" "$FIX/titles.log"
assert_eq "corrupt state file is left untouched" "$corrupt_snapshot" "$(cat "$WORK/state-corrupt.json")"

# A wrongly-shaped branches value (array instead of object) is equally fatal.
printf '{"schema":1,"branches":["php-8.5.10"]}\n' >"$WORK/state-shape.json"
rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-shape.json" --baseline "$FIX/baseline.json" \
  >"$WORK/shape.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then
  fail "wrongly-shaped state file must abort the run (exit non-zero)"
else
  pass "wrongly-shaped state file aborts the run"
fi
assert_file_contains "wrongly-shaped state file explains the abort" "corrupt" "$WORK/shape.log"

# ---------------------------------------------------------------------------
# End-to-end: a failed --kickoff is retried, not silently re-seeded
# ---------------------------------------------------------------------------

# First run with --kickoff but issue creation failing: the run exits non-zero
# yet still records each branch pointer just behind its first planned tag, so
# the next scheduled run (no --kickoff) chains from those pointers and files
# the pending releases. Without this, the next run would see no state file,
# seed silently and lose the releases forever.
: >"$FIX/titles.log"
rc=0
ISSUE_CREATE_FAILED=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-kickfail.json" --baseline "$FIX/baseline.json" --kickoff \
  >"$WORK/kickfail1.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then
  fail "failed issue creation must exit non-zero"
else
  pass "failed issue creation exits non-zero"
fi
if [ -s "$FIX/titles.log" ]; then
  fail "failed issue creation must not open issues"
else
  pass "failed issue creation opens nothing"
fi
assert_eq "failed kickoff holds 8.4 behind its planned tag" "php-8.4.25" \
  "$(jq -r '.branches["8.4"] // "absent"' "$WORK/state-kickfail.json")"
assert_eq "failed kickoff holds 8.5 behind its planned tag" "php-8.5.10" \
  "$(jq -r '.branches["8.5"] // "absent"' "$WORK/state-kickfail.json")"

# The next run (no --kickoff) retries the pending releases through the chain.
: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-kickfail.json" --baseline "$FIX/baseline.json" \
  >"$WORK/kickfail2.log" 2>&1 || fail "kickoff retry run exited non-zero"
assert_file_contains "kickoff retry files the pending 8.4 release" "PHP 8.4.26 released" "$FIX/titles.log"
assert_file_contains "kickoff retry files the pending 8.5 release" "PHP 8.5.11 released" "$FIX/titles.log"
assert_eq "kickoff retry ends 8.4 on its latest" "php-8.4.26" \
  "$(jq -r '.branches["8.4"]' "$WORK/state-kickfail.json")"
assert_eq "kickoff retry ends 8.5 on its latest" "php-8.5.11" \
  "$(jq -r '.branches["8.5"]' "$WORK/state-kickfail.json")"

# ---------------------------------------------------------------------------
# End-to-end: a failing UPGRADING fetch on a .0 aborts before opening
# ---------------------------------------------------------------------------

# A .0 release whose UPGRADING cannot be fetched must not be opened without
# its highlights and recorded as processed: the run retries the fetch, then
# aborts before the issue is created, leaving the branch pointer behind the
# tag so the next run retries it.
UPGF="$WORK/fixtures-upgfail"
mkdir -p "$UPGF"
cp "$FIX/UPGRADING" "$FIX/compare.json" "$FIX/baseline.json" "$UPGF/"
make_news "$UPGF/NEWS" 8.6.0 8.6.1
cat >"$UPGF/releases.json" <<'JSON'
[
 {"tag_name":"php-8.6.1","draft":false,"prerelease":false,"html_url":"https://example/upgf861","published_at":"2026-11-19T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.6.0","draft":false,"prerelease":false,"html_url":"https://example/upgf860","published_at":"2026-10-22T12:00:00Z","body":"This is a security release."}
]
JSON
printf '{"schema":1,"updated_at":"2026-10-01","branches":{"8.4":"php-8.4.26","8.5":"php-8.5.11"}}\n' \
  >"$WORK/state-upgfail.json"
upgf_snapshot="$(cat "$WORK/state-upgfail.json")"
: >"$UPGF/titles.log"
: >"$UPGF/upg_attempts.log"
rc=0
UPGRADING_FAILED=1 FIXTURE_DIR="$UPGF" bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-upgfail.json" --baseline "$UPGF/baseline.json" \
  >"$WORK/upgfail1.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then
  fail "failing UPGRADING fetch must abort the run (exit non-zero)"
else
  pass "failing UPGRADING fetch aborts the run"
fi
assert_eq "failing UPGRADING fetch retries 3 times" "3" \
  "$(wc -l <"$UPGF/upg_attempts.log" | tr -d ' ')"
assert_file_contains "failing UPGRADING fetch explains the abort" "could not fetch UPGRADING" "$WORK/upgfail1.log"
if [ -s "$UPGF/titles.log" ]; then
  fail "failing UPGRADING fetch must not open the .0 issue without highlights"
else
  pass "failing UPGRADING fetch opens nothing"
fi
assert_eq "failing UPGRADING fetch leaves state untouched" "$upgf_snapshot" "$(cat "$WORK/state-upgfail.json")"

# Once UPGRADING answers again, the next run files the .0 with its highlights.
: >"$UPGF/titles.log"
FIXTURE_DIR="$UPGF" bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-upgfail.json" --baseline "$UPGF/baseline.json" \
  >"$WORK/upgfail2.log" 2>&1 || fail "UPGRADING retry run exited non-zero"
assert_file_contains "UPGRADING retry files the .0 release" "PHP 8.6.0 released" "$UPGF/titles.log"
assert_file_contains "UPGRADING retry files the next patch" "PHP 8.6.1 released" "$UPGF/titles.log"
assert_file_contains "UPGRADING retry .0 body embeds the highlights" "UPGRADING highlights" \
  "$UPGF/body_body_php-8.6.0.md"
assert_eq "UPGRADING retry ends on the branch latest" "php-8.6.1" \
  "$(jq -r '.branches["8.6"]' "$WORK/state-upgfail.json")"

# ---------------------------------------------------------------------------
# Option validation: malformed values are rejected before any API work
# ---------------------------------------------------------------------------

rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-opt1.json" \
  --baseline "$FIX/baseline.json" --max-issues abc >"$WORK/opt-max.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--max-issues abc must be rejected"; else pass "--max-issues abc is rejected"; fi
assert_file_contains "max-issues rejection explains itself" "positive integer" "$WORK/opt-max.log"

rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-opt2.json" \
  --baseline "$FIX/baseline.json" --min-minor 8.2.3 >"$WORK/opt-min.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--min-minor 8.2.3 must be rejected"; else pass "--min-minor 8.2.3 is rejected"; fi

rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-opt3.json" \
  --baseline "$FIX/baseline.json" --min-minor 8. >"$WORK/opt-min2.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--min-minor 8. must be rejected"; else pass "--min-minor 8. is rejected"; fi

rc=0
bash "$HERE/php-upstream-watch.sh" --repo >"$WORK/opt-repo.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "a trailing --repo must be rejected"; else pass "a trailing --repo is rejected"; fi
assert_file_contains "missing option value explains itself" "missing value for --repo" "$WORK/opt-repo.log"

# DRY_RUN/SEED_ONLY are environment-configurable like KICKOFF/MILESTONE: the
# script header promises environment configuration and the workflow exports
# them before translating to flags.
rm -f "$WORK/state-envdry.json"
DRY_RUN=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-envdry.json" --baseline "$FIX/baseline.json" --kickoff \
  >"$WORK/envdry.log" 2>&1 || fail "env dry-run exited non-zero"
assert_file_contains "env DRY_RUN=1 renders without opening" "would open:" "$WORK/envdry.log"
if [ -f "$WORK/state-envdry.json" ]; then
  fail "env DRY_RUN=1 must not write state"
else
  pass "env DRY_RUN=1 writes no state"
fi

# ---------------------------------------------------------------------------
# State shape negatives: every malformed shape aborts, none silently refiles
# or freezes a branch
# ---------------------------------------------------------------------------

check_state_rejected() { # desc content
  printf '%s\n' "$2" >"$WORK/state-neg.json"
  : >"$FIX/titles.log"
  rc=0
  bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
    --state "$WORK/state-neg.json" --baseline "$FIX/baseline.json" \
    >"$WORK/state-neg.log" 2>&1 || rc=$?
  if [ "$rc" -eq 0 ]; then
    fail "$1 must abort the run"
  else
    pass "$1 aborts the run"
  fi
  assert_file_contains "$1 explains itself" "corrupt" "$WORK/state-neg.log"
  if [ -s "$FIX/titles.log" ]; then
    fail "$1 must not open issues"
  else
    pass "$1 opens nothing"
  fi
}

check_state_rejected "empty object state" '{}'
check_state_rejected "schema without branches" '{"schema":1}'
check_state_rejected "null branches" '{"schema":1,"branches":null}'
check_state_rejected "numeric pointer" '{"schema":1,"branches":{"8.5":123}}'
check_state_rejected "null pointer" '{"schema":1,"branches":{"8.5":null}}'
check_state_rejected "key/value branch mismatch" '{"schema":1,"branches":{"8.5":"php-8.4.26"}}'
check_state_rejected "malformed tag pointer" '{"schema":1,"branches":{"8.5":"hello"}}'
check_state_rejected "unknown schema version" '{"schema":2,"branches":{}}'

# An empty branches object is a legitimate state (a failed first kickoff can
# write it) and must NOT be rejected: with an existing state file it replans
# each branch's fetched backlog progressively via chain_all, oldest first.
printf '{"schema":1,"updated_at":"2026-10-01","branches":{}}\n' >"$WORK/state-empty-branches.json"
: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-empty-branches.json" --baseline "$FIX/baseline.json" --max-issues 1 \
  >"$WORK/empty-branches.log" 2>&1 || fail "empty branches state exited non-zero"
assert_file_contains "empty branches state plans the oldest backlog tag first" "PHP 8.4.25 released" "$FIX/titles.log"
assert_eq "empty branches run records only the opened branch" "8.4" \
  "$(jq -r '.branches | keys | join(",")' "$WORK/state-empty-branches.json")"
assert_eq "empty branches run holds the pointer at the opened tag" "php-8.4.25" \
  "$(jq -r '.branches["8.4"]' "$WORK/state-empty-branches.json")"

# A second run validates the written state and keeps progressing: the 8.4
# chain continues and the unrecorded 8.5 branch starts its backlog.
: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-empty-branches.json" --baseline "$FIX/baseline.json" \
  >"$WORK/empty-branches2.log" 2>&1 || fail "empty branches second run exited non-zero"
assert_file_contains "empty branches second run continues the 8.4 chain" "PHP 8.4.26 released" "$FIX/titles.log"
assert_file_contains "empty branches second run starts the 8.5 backlog" "PHP 8.5.10 released" "$FIX/titles.log"

# ---------------------------------------------------------------------------
# Renderer and enrichment edge cases
# ---------------------------------------------------------------------------

# The ChangeLog URL derives its major from the release version: a PHP 9
# release must not link the PHP 8 changelog.
: >"$WORK/cl_body.md"
render_surface "$WORK/cl_body.md" /dev/null 9.0.0 no-base
assert_file_contains "changelog URL derives the major" "ChangeLog-9.php#9.0.0" "$WORK/cl_body.md"

# A failed compare call is reported as unavailable, not as "no activity".
: >"$FIX/titles.log"
COMPARE_FAILED=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-compare.json" --baseline "$FIX/baseline.json" --kickoff \
  >"$WORK/compare.log" 2>&1 || fail "compare-failure run exited non-zero"
assert_file_contains "compare failure is reported as unavailable" "Compare API unavailable" "$FIX/body_body_php-8.5.11.md"
assert_file_lacks "compare failure is not reported as no activity" "No comparable upstream file activity" "$FIX/body_body_php-8.5.11.md"

# A missing label is warned about, not silently dropped. LABELS_MISSING models
# a token that can neither list nor create labels, so both warning paths fire.
rm -f "$FIX/created_labels.log"
: >"$FIX/titles.log"
LABELS_MISSING=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-labels.json" --baseline "$FIX/baseline.json" --kickoff \
  >"$WORK/labels.log" 2>&1 || fail "label-missing run exited non-zero"
assert_file_contains "label create failure logs a warning" "could not create label 'type:chore'" "$WORK/labels.log"
assert_file_contains "missing label logs a warning" "warning: label 'type:chore' is missing" "$WORK/labels.log"
assert_file_contains "missing label still opens the issue" "PHP 8.5.11 released" "$FIX/titles.log"

# --no-milestone opens without any milestone argument.
: >"$FIX/titles.log"
: >"$FIX/issue_args.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-noms.json" --baseline "$FIX/baseline.json" --kickoff --no-milestone \
  >"$WORK/noms.log" 2>&1 || fail "no-milestone run exited non-zero"
assert_file_lacks "no-milestone passes no milestone argument" "--milestone" "$FIX/issue_args.log"
assert_file_contains "no-milestone still opens the issue" "PHP 8.5.11 released" "$FIX/titles.log"

# A milestone failure falls back to opening without it, with a warning.
: >"$FIX/titles.log"
: >"$FIX/issue_args.log"
MILESTONE_FAILED=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-msfail.json" --baseline "$FIX/baseline.json" --kickoff \
  >"$WORK/msfail.log" 2>&1 || fail "milestone-failure run exited non-zero"
assert_file_contains "milestone failure logs a warning" "could not ensure milestone" "$WORK/msfail.log"
assert_file_lacks "milestone failure opens without the milestone" "--milestone" "$FIX/issue_args.log"
assert_file_contains "milestone failure still opens the issue" "PHP 8.5.11 released" "$FIX/titles.log"

# A real run that finds an existing issue skips it and still advances the
# branch pointer past that tag: the issue exists and must not be retried.
printf '{"schema":1,"updated_at":"2026-08-01","branches":{"8.5":"php-8.5.10","8.4":"php-8.4.25"}}\n' \
  >"$WORK/state-dedup.json"
: >"$FIX/titles.log"
SEARCH_COUNT=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-dedup.json" --baseline "$FIX/baseline.json" \
  >"$WORK/dedup.log" 2>&1 || fail "dedup-skip run exited non-zero"
assert_file_contains "dedup skip logs the existing issue" "already exists" "$WORK/dedup.log"
if [ -s "$FIX/titles.log" ]; then
  fail "dedup skip must not open issues"
else
  pass "dedup skip opens nothing"
fi
assert_eq "dedup skip advances the pointer past the existing tag" "php-8.5.11" \
  "$(jq -r '.branches["8.5"]' "$WORK/state-dedup.json")"
assert_eq "dedup skip advances the other branch too" "php-8.4.26" \
  "$(jq -r '.branches["8.4"]' "$WORK/state-dedup.json")"

# The UPGRADING fetch is guarded to .0 releases: a .1 release must not even
# attempt it, so an UPGRADING outage cannot abort a patch release.
UPGP="$WORK/fixtures-upgpatch"
mkdir -p "$UPGP"
cp "$FIX/UPGRADING" "$FIX/compare.json" "$FIX/baseline.json" "$UPGP/"
make_news "$UPGP/NEWS" 8.6.1
cat >"$UPGP/releases.json" <<'JSON'
[
 {"tag_name":"php-8.6.1","draft":false,"prerelease":false,"html_url":"https://example/upgp861","published_at":"2026-11-19T12:00:00Z","body":"This is a bug fix release."}
]
JSON
printf '{"schema":1,"updated_at":"2026-10-01","branches":{"8.6":"php-8.6.0"}}\n' \
  >"$WORK/state-upgpatch.json"
: >"$UPGP/titles.log"
: >"$UPGP/upg_attempts.log"
UPGRADING_FAILED=1 FIXTURE_DIR="$UPGP" bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-upgpatch.json" --baseline "$UPGP/baseline.json" \
  >"$WORK/upgpatch.log" 2>&1 || fail "patch release with UPGRADING outage exited non-zero"
assert_file_contains "patch release opens despite the UPGRADING outage" "PHP 8.6.1 released" "$UPGP/titles.log"
if [ -s "$UPGP/upg_attempts.log" ]; then
  fail "a .1 release must not fetch UPGRADING"
else
  pass "a .1 release never fetches UPGRADING"
fi

# ---------------------------------------------------------------------------
# End-to-end: a failing NEWS fetch retries then aborts before opening
# ---------------------------------------------------------------------------

NEWSF="$WORK/fixtures-newsfail"
mkdir -p "$NEWSF"
cp "$FIX/NEWS" "$FIX/UPGRADING" "$FIX/compare.json" "$FIX/baseline.json" "$FIX/releases.json" "$NEWSF/"
printf '{"schema":1,"updated_at":"2026-08-01","branches":{"8.5":"php-8.5.10","8.4":"php-8.4.25"}}\n' \
  >"$WORK/state-newsfail.json"
newsfail_snapshot="$(cat "$WORK/state-newsfail.json")"
: >"$NEWSF/titles.log"
: >"$NEWSF/news_attempts.log"
rc=0
NEWS_FAILED=1 FIXTURE_DIR="$NEWSF" bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-newsfail.json" --baseline "$NEWSF/baseline.json" \
  >"$WORK/newsfail.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "failing NEWS fetch must abort the run"; else pass "failing NEWS fetch aborts the run"; fi
# Both planned tags (8.4.26 and 8.5.11) block their branch after 3 attempts each.
assert_eq "failing NEWS fetch retries 3 times per tag" "6" "$(wc -l <"$NEWSF/news_attempts.log" | tr -d ' ')"
assert_file_contains "failing NEWS fetch explains the abort" "could not fetch NEWS" "$WORK/newsfail.log"
if [ -s "$NEWSF/titles.log" ]; then fail "failing NEWS fetch must not open issues"; else pass "failing NEWS fetch opens nothing"; fi
assert_eq "failing NEWS fetch leaves state untouched" "$newsfail_snapshot" "$(cat "$WORK/state-newsfail.json")"

# ---------------------------------------------------------------------------
# End-to-end: a .0 UPGRADING that parses to no recognized section aborts
# ---------------------------------------------------------------------------

UPGE="$WORK/fixtures-upgempty"
mkdir -p "$UPGE"
cp "$FIX/compare.json" "$FIX/baseline.json" "$UPGE/"
make_news "$UPGE/NEWS" 8.6.0 8.6.1
cat >"$UPGE/UPGRADING" <<'UPG'
PHP 8.6 UPGRADE NOTES

========================================
1. Introduction
========================================

This heading is not one of the watched sections.
UPG
cat >"$UPGE/releases.json" <<'JSON'
[
 {"tag_name":"php-8.6.1","draft":false,"prerelease":false,"html_url":"https://example/upe861","published_at":"2026-11-19T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.6.0","draft":false,"prerelease":false,"html_url":"https://example/upe860","published_at":"2026-10-22T12:00:00Z","body":"This is a security release."}
]
JSON
printf '{"schema":1,"updated_at":"2026-10-01","branches":{"8.4":"php-8.4.26","8.5":"php-8.5.11"}}\n' \
  >"$WORK/state-upgempty.json"
upge_snapshot="$(cat "$WORK/state-upgempty.json")"
: >"$UPGE/titles.log"
rc=0
FIXTURE_DIR="$UPGE" bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-upgempty.json" --baseline "$UPGE/baseline.json" \
  >"$WORK/upgempty.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "unparseable UPGRADING must abort the run"; else pass "unparseable UPGRADING aborts the run"; fi
assert_file_contains "unparseable UPGRADING explains the abort" "no UPGRADING highlights parsed" "$WORK/upgempty.log"
if [ -s "$UPGE/titles.log" ]; then fail "unparseable UPGRADING must not open issues"; else pass "unparseable UPGRADING opens nothing"; fi
assert_eq "unparseable UPGRADING leaves state untouched" "$upge_snapshot" "$(cat "$WORK/state-upgempty.json")"

# ---------------------------------------------------------------------------
# Renderer: deterministic joins and mention classification
# ---------------------------------------------------------------------------

# The uncovered-function list must join with a real comma-space separator:
# `paste -sd ', '` alternates its delimiter characters and renders
# "`a()`,`b()` `c()`" for three or more names.
mkdir -p "$WORK/render3"
printf '01\tNew Functions\n' >"$WORK/render3/titles.tsv"
printf -- '- Core:\n  . Added alpha() beta() gamma() delta().\n' >"$WORK/render3/upg_01.txt"
printf 'alpha\n' >"$WORK/covered3.txt"
: >"$WORK/upg3_body.md"
render_upgrading "$WORK/upg3_body.md" "$WORK/render3/titles.tsv" "$WORK/render3" "$WORK/covered3.txt"
assert_file_contains "uncovered list joins with comma-space" 'Not yet covered: `beta()`, `delta()`, `gamma()`.' "$WORK/upg3_body.md"

# Method forms never count as function mentions, on any grep engine.
printf -- '- Core:\n  . Added alpha() and $obj->beta() plus Foo::gamma().\n' >"$WORK/mentions.txt"
assert_eq "mentions exclude method forms" "alpha" "$(extract_function_mentions "$WORK/mentions.txt")"

# ---------------------------------------------------------------------------
# End-to-end: a mid-run failure advances only the processed tags
# ---------------------------------------------------------------------------

printf '{"schema":1,"updated_at":"2026-08-01","branches":{"8.5":"php-8.5.10","8.4":"php-8.4.25"}}\n' \
  >"$WORK/state-partial.json"
: >"$FIX/titles.log"
rc=0
ISSUE_CREATE_FAIL_TAG=php-8.5.11 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-partial.json" --baseline "$FIX/baseline.json" \
  >"$WORK/partial1.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "mid-run issue failure must exit non-zero"; else pass "mid-run issue failure exits non-zero"; fi
assert_file_contains "partial failure opened the first tag" "PHP 8.4.26 released" "$FIX/titles.log"
assert_file_lacks "partial failure did not open the failed tag" "PHP 8.5.11 released" "$FIX/titles.log"
assert_eq "partial failure advances the opened branch" "php-8.4.26" "$(jq -r '.branches["8.4"]' "$WORK/state-partial.json")"
assert_eq "partial failure holds the failed branch" "php-8.5.10" "$(jq -r '.branches["8.5"]' "$WORK/state-partial.json")"

# The next run retries only the failed tag.
: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-partial.json" --baseline "$FIX/baseline.json" \
  >"$WORK/partial2.log" 2>&1 || fail "partial retry run exited non-zero"
assert_file_contains "partial retry opens the failed tag" "PHP 8.5.11 released" "$FIX/titles.log"
assert_file_lacks "partial retry does not re-open the filed tag" "PHP 8.4.26 released" "$FIX/titles.log"
assert_eq "partial retry ends on the latest" "php-8.5.11" "$(jq -r '.branches["8.5"]' "$WORK/state-partial.json")"

# ---------------------------------------------------------------------------
# SEED_ONLY via environment (no flag) records pointers and opens nothing
# ---------------------------------------------------------------------------

printf '{"schema":1,"updated_at":"2026-08-01","branches":{"8.5":"php-8.5.10","8.4":"php-8.4.25"}}\n' \
  >"$WORK/state-envseed.json"
: >"$FIX/titles.log"
SEED_ONLY=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-envseed.json" --baseline "$FIX/baseline.json" \
  >"$WORK/envseed.log" 2>&1 || fail "env seed-only run exited non-zero"
if [ -s "$FIX/titles.log" ]; then fail "env SEED_ONLY=1 must not open issues"; else pass "env SEED_ONLY=1 opens nothing"; fi
assert_eq "env SEED_ONLY=1 re-records the 8.5 pointer" "php-8.5.11" "$(jq -r '.branches["8.5"]' "$WORK/state-envseed.json")"
assert_eq "env SEED_ONLY=1 re-records the 8.4 pointer" "php-8.4.26" "$(jq -r '.branches["8.4"]' "$WORK/state-envseed.json")"

# ---------------------------------------------------------------------------
# Malformed options are rejected before any API work
# ---------------------------------------------------------------------------

rm -f "$FIX/gh_calls.log"
rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-opt4.json" \
  --baseline "$FIX/baseline.json" --max-issues 0 >"$WORK/opt-zero.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--max-issues 0 must be rejected"; else pass "--max-issues 0 is rejected"; fi
rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-opt5.json" \
  --baseline "$FIX/baseline.json" --max-issues -1 >"$WORK/opt-neg.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--max-issues -1 must be rejected"; else pass "--max-issues -1 is rejected"; fi
if [ -f "$FIX/gh_calls.log" ]; then
  fail "malformed options must be rejected before any gh call"
else
  pass "malformed options are rejected before any gh call"
fi

# ---------------------------------------------------------------------------
# Labels: a label created on the fly is applied to the issue
# ---------------------------------------------------------------------------

rm -f "$FIX/created_labels.log"
: >"$FIX/titles.log"
: >"$FIX/issue_args.log"
LABEL_CREATE_OK=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-labelcreate.json" --baseline "$FIX/baseline.json" --kickoff \
  >"$WORK/labelcreate.log" 2>&1 || fail "label-create run exited non-zero"
assert_file_contains "created label is applied to the issue" "--label type:chore" "$FIX/issue_args.log"
assert_file_lacks "label create-success logs no missing warning" "is missing" "$WORK/labelcreate.log"

# ---------------------------------------------------------------------------
# State: non-canonical (padded) components are rejected, not misfiled
# ---------------------------------------------------------------------------

check_state_rejected "padded branch key" '{"schema":1,"branches":{"8.05":"php-8.5.10"}}'
check_state_rejected "padded tag minor" '{"schema":1,"branches":{"8.5":"php-8.05.10"}}'
check_state_rejected "padded tag patch" '{"schema":1,"branches":{"8.5":"php-8.5.010"}}'

# ---------------------------------------------------------------------------
# Options: leading zeros are rejected before any API work
# ---------------------------------------------------------------------------

rm -f "$FIX/gh_calls.log"
rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-opt6.json" \
  --baseline "$FIX/baseline.json" --min-minor 8.09 >"$WORK/opt-lz1.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--min-minor 8.09 must be rejected"; else pass "--min-minor 8.09 is rejected"; fi
rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-opt7.json" \
  --baseline "$FIX/baseline.json" --min-minor 08.2 >"$WORK/opt-lz2.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--min-minor 08.2 must be rejected"; else pass "--min-minor 08.2 is rejected"; fi
rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state "$WORK/state-opt8.json" \
  --baseline "$FIX/baseline.json" --max-issues 00 >"$WORK/opt-lz3.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--max-issues 00 must be rejected"; else pass "--max-issues 00 is rejected"; fi
if [ -f "$FIX/gh_calls.log" ]; then
  fail "leading-zero options must be rejected before any gh call"
else
  pass "leading-zero options are rejected before any gh call"
fi

# ---------------------------------------------------------------------------
# End-to-end: a NEWS fetch that parses to no block blocks its branch
# ---------------------------------------------------------------------------

NEWSE="$WORK/fixtures-newsempty"
mkdir -p "$NEWSE"
cp "$FIX/UPGRADING" "$FIX/compare.json" "$FIX/baseline.json" "$FIX/releases.json" "$NEWSE/"
cat >"$NEWSE/NEWS" <<'NEWS'
PHP                                                                        NEWS
|||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||||
This file has no release headers at all.
NEWS
printf '{"schema":1,"updated_at":"2026-08-01","branches":{"8.5":"php-8.5.10","8.4":"php-8.4.25"}}\n' \
  >"$WORK/state-newsempty.json"
newsempty_snapshot="$(cat "$WORK/state-newsempty.json")"
: >"$NEWSE/titles.log"
rc=0
FIXTURE_DIR="$NEWSE" bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-newsempty.json" --baseline "$NEWSE/baseline.json" \
  >"$WORK/newsempty.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "unparseable NEWS must fail the run"; else pass "unparseable NEWS fails the run"; fi
assert_file_contains "unparseable NEWS explains the block" "no NEWS block parsed" "$WORK/newsempty.log"
if [ -s "$NEWSE/titles.log" ]; then fail "unparseable NEWS must not open issues"; else pass "unparseable NEWS opens nothing"; fi
assert_eq "unparseable NEWS leaves state untouched" "$newsempty_snapshot" "$(cat "$WORK/state-newsempty.json")"

# ---------------------------------------------------------------------------
# End-to-end: a broken .0 blocks only its own branch
# ---------------------------------------------------------------------------

UPG2="$WORK/fixtures-upg2branch"
mkdir -p "$UPG2"
cp "$FIX/compare.json" "$FIX/baseline.json" "$UPG2/"
make_news "$UPG2/NEWS" 8.5.0 8.6.1
cat >"$UPG2/UPGRADING" <<'UPG'
PHP 8.5 UPGRADE NOTES

========================================
1. Introduction
========================================

This heading is not one of the watched sections.
UPG
cat >"$UPG2/releases.json" <<'JSON'
[
 {"tag_name":"php-8.6.1","draft":false,"prerelease":false,"html_url":"https://example/u2-861","published_at":"2026-11-19T12:00:00Z","body":"This is a bug fix release."},
 {"tag_name":"php-8.5.0","draft":false,"prerelease":false,"html_url":"https://example/u2-850","published_at":"2025-11-20T12:00:00Z","body":"This is a security release."}
]
JSON
printf '{"schema":1,"updated_at":"2026-10-01","branches":{"8.6":"php-8.6.0"}}\n' \
  >"$WORK/state-upg2.json"
: >"$UPG2/titles.log"
rc=0
FIXTURE_DIR="$UPG2" bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-upg2.json" --baseline "$UPG2/baseline.json" \
  >"$WORK/upg2.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "a broken .0 must fail the run"; else pass "a broken .0 fails the run"; fi
assert_file_contains "a broken .0 does not stall the other branch" "PHP 8.6.1 released" "$UPG2/titles.log"
assert_file_lacks "the broken .0 branch files nothing" "PHP 8.5.0 released" "$UPG2/titles.log"
assert_file_contains "the broken .0 explains the block" "no UPGRADING highlights parsed" "$WORK/upg2.log"
assert_eq "the broken .0 branch stays unrecorded" "false" "$(jq -r '.branches | has("8.5")' "$WORK/state-upg2.json")"
assert_eq "the other branch pointer advanced" "php-8.6.1" "$(jq -r '.branches["8.6"]' "$WORK/state-upg2.json")"

# ---------------------------------------------------------------------------
# End-to-end: the dedup search runs before enrichment
# ---------------------------------------------------------------------------

# An already-filed tag skips enrichment entirely: a NEWS outage cannot block
# a branch whose pending tags already have issues, and no NEWS is re-fetched.
printf '{"schema":1,"updated_at":"2026-08-01","branches":{"8.5":"php-8.5.10","8.4":"php-8.4.25"}}\n' \
  >"$WORK/state-dedupfirst.json"
: >"$FIX/titles.log"
rm -f "$FIX/news_attempts.log"
SEARCH_COUNT=1 NEWS_FAILED=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-dedupfirst.json" --baseline "$FIX/baseline.json" \
  >"$WORK/dedupfirst.log" 2>&1 || fail "dedup-first run exited non-zero"
assert_eq "dedup-first advances the 8.5 pointer" "php-8.5.11" "$(jq -r '.branches["8.5"]' "$WORK/state-dedupfirst.json")"
assert_eq "dedup-first advances the 8.4 pointer" "php-8.4.26" "$(jq -r '.branches["8.4"]' "$WORK/state-dedupfirst.json")"
if [ -f "$FIX/news_attempts.log" ]; then
  fail "dedup-first must not fetch NEWS for already-filed tags"
else
  pass "dedup-first never fetches NEWS for already-filed tags"
fi

# ---------------------------------------------------------------------------
# Baseline: a missing snapshot renders an honest note, not a placeholder version
# ---------------------------------------------------------------------------

: >"$FIX/titles.log"
bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-nobaseline.json" --baseline "$WORK/does-not-exist.json" --kickoff \
  >"$WORK/nobaseline.log" 2>&1 || fail "no-baseline run exited non-zero"
assert_file_contains "missing baseline renders an honest note" "No usable baseline snapshot" "$FIX/body_body_php-8.5.11.md"
assert_file_lacks "missing baseline never renders a placeholder version" "PHP 0.0.0" "$FIX/body_body_php-8.5.11.md"

# ---------------------------------------------------------------------------
# Options: a flag-shaped token is never swallowed as an option value
# ---------------------------------------------------------------------------

rm -f "$FIX/gh_calls.log"
rm -f "$WORK/--dry-run"
rc=0
bash "$HERE/php-upstream-watch.sh" --repo example/elephc --state --dry-run \
  --baseline "$FIX/baseline.json" --kickoff >"$WORK/opt-swallow1.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--state --dry-run must be rejected"; else pass "--state --dry-run is rejected"; fi
assert_file_contains "swallowed flag explains itself" "missing value for --state" "$WORK/opt-swallow1.log"
rc=0
bash "$HERE/php-upstream-watch.sh" --repo --dry-run --state "$WORK/state-opt9.json" \
  --baseline "$FIX/baseline.json" >"$WORK/opt-swallow2.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "--repo --dry-run must be rejected"; else pass "--repo --dry-run is rejected"; fi
if [ -f "$FIX/gh_calls.log" ]; then
  fail "a swallowed flag must be rejected before any gh call"
else
  pass "a swallowed flag is rejected before any gh call"
fi
if [ -f "$WORK/--dry-run" ] || [ -f "./--dry-run" ]; then
  fail "a swallowed --dry-run must not write a state file"
else
  pass "a swallowed --dry-run writes no state file"
fi

# ---------------------------------------------------------------------------
# Dry-run summary counters count skipped existing issues
# ---------------------------------------------------------------------------

SEARCH_COUNT=1 bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-drycount.json" --baseline "$FIX/baseline.json" --dry-run --kickoff \
  >"$WORK/drycount.log" 2>&1 || fail "dry-run counter run exited non-zero"
assert_file_contains "dry-run summary counts existing issues" "already=2" "$WORK/drycount.log"

# ---------------------------------------------------------------------------
# Dedup search: a non-numeric count aborts instead of reading as zero
# ---------------------------------------------------------------------------

printf '{"schema":1,"updated_at":"2026-08-01","branches":{"8.5":"php-8.5.10","8.4":"php-8.4.25"}}\n' \
  >"$WORK/state-badcount.json"
badcount_snapshot="$(cat "$WORK/state-badcount.json")"
: >"$FIX/titles.log"
rc=0
SEARCH_COUNT=abc bash "$HERE/php-upstream-watch.sh" --repo example/elephc \
  --state "$WORK/state-badcount.json" --baseline "$FIX/baseline.json" \
  >"$WORK/badcount.log" 2>&1 || rc=$?
if [ "$rc" -eq 0 ]; then fail "a non-numeric search count must abort"; else pass "a non-numeric search count aborts"; fi
assert_file_contains "non-numeric count explains the abort" "unusable count" "$WORK/badcount.log"
if [ -s "$FIX/titles.log" ]; then fail "non-numeric count must not open issues"; else pass "non-numeric count opens nothing"; fi
assert_eq "non-numeric count leaves state untouched" "$badcount_snapshot" "$(cat "$WORK/state-badcount.json")"

# ---------------------------------------------------------------------------
# fence_file: oversized blocks are capped with a truncation marker
# ---------------------------------------------------------------------------

python3 -c "print('x' * 9000)" >"$WORK/big_block.txt" 2>/dev/null || { i=0; : >"$WORK/big_block.txt"; while [ $i -lt 9000 ]; do printf 'x' >>"$WORK/big_block.txt"; i=$((i+1)); done; printf '\n' >>"$WORK/big_block.txt"; }
fence_file "$WORK/big_block.txt" >"$WORK/big_fence.txt"
assert_file_contains "oversized block carries the truncation marker" "… (truncated)" "$WORK/big_fence.txt"
assert_eq "oversized block is capped near MAX_EMBED_BYTES" "yes" \
  "$([ "$(wc -c <"$WORK/big_fence.txt" | tr -d ' ')" -lt 8200 ] && echo yes || echo no)"

echo
if [ "$failures" -eq 0 ]; then
  echo "All watcher tests passed."
  exit 0
fi
echo "$failures watcher test(s) failed." >&2
exit 1
