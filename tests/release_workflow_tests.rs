//! Purpose:
//! Gate tests for the dry run of `.github/workflows/release.yml`: a `workflow_dispatch` run
//! builds, packs, indexes and verifies every release artifact for the dispatched commit, and
//! must never reach a job or step that publishes, pushes, signs or attests.
//!
//! Called from:
//! - `cargo test --test integration release_workflow_tests::`.
//!
//! Key details:
//! - The workflow is read as text and split into jobs by their two-space indented ids, like the
//!   other workflow gates of this repository: no YAML parser is a dependency.
//! - A tag release keeps its behavior: the tag-only jobs keep the tag condition, and the jobs
//!   both runs share take their commit, version and asset name from the `source` job.

use std::path::Path;

/// The workflow under test, relative to the repository root.
const WORKFLOW: &str = ".github/workflows/release.yml";

/// The condition every job that publishes, pushes or reads the tag carries.
const TAG_CONDITION: &str = "    if: github.event.ref_type == 'tag' && startsWith(github.event.ref, 'v')";

/// The jobs that run only for a tag: they verify the tag, push the version bump, create the
/// GitHub release and the Homebrew formula, or publish the crates.
const TAG_ONLY_JOBS: &[&str] = &["verify-ci", "prepare", "release", "publish-crates"];

/// The job that resolves the commit, version and asset name for a tag or a dry run.
const SOURCE_JOB: &str = "source";

/// The condition of every job a dry run reaches after `source`. The status functions replace
/// GitHub's implicit `success()`, which a skipped `prepare` up the `needs:` chain makes false.
const DRY_RUN_JOB_CONDITION: &str =
    "    if: ${{ !cancelled() && !failure() && needs.source.outputs.sha != '' }}\n";

/// Reads the release workflow.
fn workflow() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(WORKFLOW))
        .unwrap_or_else(|error| panic!("read {WORKFLOW}: {error}"))
}

/// Splits the workflow's `jobs:` map into `(id, text)` pairs; a job's text runs to the next
/// job id, so a comment above a job belongs to the job before it.
fn jobs(body: &str) -> Vec<(String, String)> {
    let marker = "\njobs:\n";
    let start = body.find(marker).unwrap_or_else(|| panic!("{WORKFLOW} has no jobs")) + marker.len();
    let mut jobs: Vec<(String, String)> = Vec::new();
    for line in body[start..].lines() {
        let id = line
            .strip_prefix("  ")
            .and_then(|rest| rest.strip_suffix(':'))
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        match id {
            Some(id) => jobs.push((id.to_string(), String::new())),
            None => {
                if let Some((_, text)) = jobs.last_mut() {
                    text.push_str(line);
                    text.push('\n');
                }
            }
        }
    }
    jobs
}

/// Splits a job's text into its steps, each starting at a `      - ` list item.
fn steps(job: &str) -> Vec<String> {
    let mut steps: Vec<String> = Vec::new();
    for line in job.lines() {
        if line.starts_with("      - ") {
            steps.push(String::new());
        }
        if let Some(step) = steps.last_mut() {
            step.push_str(line);
            step.push('\n');
        }
    }
    steps
}

/// The ids a job lists under `needs:`, in the block form or the inline `needs: id` and
/// `needs: [a, b]` forms.
fn needs(job: &str) -> Vec<String> {
    let mut needed: Vec<String> = Vec::new();
    let mut in_block = false;
    for line in job.lines() {
        if let Some(inline) = line.strip_prefix("    needs:") {
            let inline = inline.trim().trim_start_matches('[').trim_end_matches(']');
            needed.extend(inline.split(',').map(str::trim).filter(|id| !id.is_empty()).map(String::from));
            in_block = inline.is_empty();
        } else if in_block {
            match line.strip_prefix("      - ") {
                Some(id) => needed.push(id.trim().to_string()),
                None => in_block = false,
            }
        }
    }
    needed
}

/// Every job up the `needs:` chain of `id`, direct or not.
fn ancestors(all: &[(String, String)], id: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut pending = vec![id.to_string()];
    while let Some(current) = pending.pop() {
        let Some((_, text)) = all.iter().find(|(job, _)| *job == current) else {
            panic!("{WORKFLOW} needs an unknown job `{current}`");
        };
        for needed in needs(text) {
            if !found.contains(&needed) {
                found.push(needed.clone());
                pending.push(needed);
            }
        }
    }
    found
}

/// The jobs a dry run reaches: every job that is not tag-only.
fn dry_run_jobs(body: &str) -> Vec<(String, String)> {
    jobs(body)
        .into_iter()
        .filter(|(id, _)| !TAG_ONLY_JOBS.contains(&id.as_str()))
        .collect()
}

/// The workflow can be started by hand, which is how the dry run is launched before a tag.
#[test]
fn the_release_can_be_dispatched_as_a_dry_run() {
    let body = workflow();
    let triggers = &body[..body.find("\njobs:\n").expect("jobs")];
    assert!(triggers.contains("\n  create:\n"), "{WORKFLOW} must still release from a created tag");
    assert!(triggers.contains("\n  workflow_dispatch:\n"), "{WORKFLOW} must offer the manual dry run");
}

/// The jobs that verify the tag, push the version bump, create the release and the Homebrew
/// formula, or publish the crates run only for a tag, and they are the only jobs holding a
/// write token, a bot token, a registry token, or a step that pushes or publishes.
#[test]
fn publishing_jobs_run_only_for_a_tag() {
    let body = workflow();
    let all = jobs(&body);
    for id in TAG_ONLY_JOBS {
        let (_, text) = all
            .iter()
            .find(|(job, _)| job == id)
            .unwrap_or_else(|| panic!("{WORKFLOW} has no `{id}` job"));
        assert!(
            text.lines().any(|line| line.starts_with(TAG_CONDITION)),
            "`{id}` must run only for a tag, or a dry run reaches it"
        );
    }
    let publishing = [
        "contents: write",
        "create-github-app-token",
        "git push",
        "cargo publish",
        "action-gh-release",
        "crates-io-auth-action",
    ];
    for (id, text) in dry_run_jobs(&body) {
        for marker in publishing {
            assert!(
                !text.contains(marker),
                "`{id}` runs in a dry run but contains `{marker}`: move it to a tag-only job"
            );
        }
    }
}

/// Every job a dry run reaches depends on `source` and takes the commit and asset name from
/// it: `GITHUB_REF_NAME` names a branch in a dry run, and `prepare` does not run there.
#[test]
fn dry_run_jobs_take_their_source_from_the_source_job() {
    let body = workflow();
    let reached = dry_run_jobs(&body);
    assert!(
        reached.iter().any(|(id, _)| id == SOURCE_JOB),
        "{WORKFLOW} has no `{SOURCE_JOB}` job"
    );
    for (id, text) in reached.iter().filter(|(id, _)| id != SOURCE_JOB) {
        assert!(
            text.contains("      - source\n"),
            "`{id}` runs in a dry run but does not need `{SOURCE_JOB}`"
        );
        assert!(
            text.contains(DRY_RUN_JOB_CONDITION),
            "`{id}` must run exactly when `{SOURCE_JOB}` resolved a commit and nothing before it failed"
        );
        for tag_reference in ["GITHUB_REF_NAME", "github.ref_name", "needs.prepare"] {
            assert!(
                !text.contains(tag_reference),
                "`{id}` runs in a dry run but reads `{tag_reference}`; use the `{SOURCE_JOB}` outputs"
            );
        }
    }
}

/// A job a dry run reaches whose `needs:` chain holds a tag-only job checks its status itself.
/// GitHub otherwise adds an implicit `success()`, false once any job up that chain was skipped,
/// so the job is skipped in every dry run even when its direct dependencies succeed: the first
/// dry run on main built nothing for that reason.
#[test]
fn dry_run_jobs_after_a_tag_only_job_check_their_status_explicitly() {
    let body = workflow();
    let all = jobs(&body);
    let mut checked = 0;
    for (id, text) in dry_run_jobs(&body) {
        let tag_only: Vec<String> = ancestors(&all, &id)
            .into_iter()
            .filter(|ancestor| TAG_ONLY_JOBS.contains(&ancestor.as_str()))
            .collect();
        if tag_only.is_empty() {
            continue;
        }
        checked += 1;
        let condition = text
            .lines()
            .find(|line| line.starts_with("    if: "))
            .unwrap_or_else(|| panic!("`{id}` follows the tag-only {tag_only:?} but has no `if:`, so a dry run skips it"));
        assert!(
            condition.contains("!cancelled()"),
            "`{id}` follows the tag-only {tag_only:?}, skipped in a dry run, so its `if:` must start from `!cancelled()`: {condition}"
        );
    }
    assert_eq!(checked, 6, "expected `{SOURCE_JOB}` and the five jobs after it to follow a tag-only job");
}

/// `source` runs after a successful `prepare` (a tag) or for a manual run, and nowhere else,
/// so a failed tag release or another created ref builds nothing.
#[test]
fn source_resolves_a_tag_or_a_dispatch_only() {
    let body = workflow();
    let (_, text) = jobs(&body)
        .into_iter()
        .find(|(id, _)| id == SOURCE_JOB)
        .unwrap_or_else(|| panic!("{WORKFLOW} has no `{SOURCE_JOB}` job"));
    assert!(text.contains(
        "    if: ${{ !cancelled() && (needs.prepare.result == 'success' || github.event_name == 'workflow_dispatch') }}\n"
    ));
    assert!(
        text.contains("scripts/ci/set_workspace_version.py --print"),
        "a dry run must build under the version the checkout declares"
    );
    assert!(text.contains("echo \"dry-run=true\""));
    assert!(text.contains("echo \"dry-run=false\""));
}

/// A dry run publishes nothing, so it neither signs and notarizes the macOS binary nor
/// attests the bundles: those steps are skipped when `source` reports a dry run.
#[test]
fn a_dry_run_neither_signs_nor_attests() {
    let body = workflow();
    let guarded = ["notarize-macos", "attest-build-provenance", "codesign --verify"];
    let mut found = 0;
    for (id, text) in dry_run_jobs(&body) {
        for step in steps(&text) {
            if guarded.iter().any(|marker| step.contains(marker)) {
                found += 1;
                assert!(
                    step.lines().any(|line| line.trim_start().starts_with("if: ")
                        && line.contains("needs.source.outputs.dry-run != 'true'")),
                    "a step of `{id}` signs or attests without skipping the dry run:\n{step}"
                );
            }
        }
    }
    assert_eq!(found, 3, "expected the notarize, signature check and attest steps");
}
