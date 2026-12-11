"""Reject false-green shards and verify the frozen inputs of every recovery job."""

import copy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from artifact_download_outcome import classify
from shard_recovery import attempt_status, prepare, validate
from artifact_retention_policy import keep_ids

ROOT = Path(__file__).resolve().parents[2]


def read_yaml(path):
    """Use the same YAML parser available on the CI metadata runner."""
    return json.loads(subprocess.check_output([
        "ruby", "-ryaml", "-rjson", "-e", "puts JSON.generate(YAML.load_file(ARGV[0]))", str(path),
    ], text=True))


class DownloadClassification(unittest.TestCase):
    """Only three explicit transport failures may defer the required verdict."""

    def test_all_three_transfer_failures_are_required(self):
        self.assertEqual(classify(["failure"] * 3, ["skipped"] * 3, ["true"] * 3), "retryable-transfer")
        for flags in (["true", "", "true"], ["", "", ""], ["false"] * 3):
            self.assertEqual(classify(["failure"] * 3, ["skipped"] * 3, flags), "failure")

    def test_integrity_failure_cannot_trigger_another_runner(self):
        self.assertEqual(classify(["success", "failure", "failure"],
                                 ["failure", "skipped", "skipped"], ["true"] * 3), "failure")
        self.assertEqual(classify(["success"] * 3, ["failure"] * 3, ["true"] * 3), "failure")

    def test_complete_local_retry_still_accepts_valid_bytes(self):
        self.assertEqual(classify(["failure", "success", "skipped"],
                                 ["skipped", "success", "skipped"], ["true", "", ""]), "downloaded")
        self.assertEqual(classify(["success", "skipped", "skipped"], ["skipped"] * 3, [""] * 3), "downloaded")

    def test_unknown_cancelled_or_out_of_order_attempts_are_rejected(self):
        for downloads in (["cancelled", "skipped", "skipped"], ["skipped"] * 3,
                          ["skipped", "success", "skipped"], ["failure"]):
            with self.assertRaises(ValueError):
                classify(downloads, ["skipped"] * 3, ["true"] * 3)

    def test_deferral_is_explicitly_opted_into(self):
        with tempfile.TemporaryDirectory(prefix=".shard-outcome.", dir=ROOT) as tmp:
            for defer, expected in (("false", 1), ("true", 0)):
                env = {**os.environ, "DOWNLOAD_OUTCOMES": json.dumps(["failure"] * 3),
                       "VALIDATION_OUTCOMES": json.dumps(["skipped"] * 3),
                       "TRANSFER_FLAGS": json.dumps(["true"] * 3), "DEFER_TRANSFER_FAILURE": defer,
                       "GITHUB_OUTPUT": str(Path(tmp) / "output")}
                result = subprocess.run(["python3", "-B", "scripts/ci/artifact_download_outcome.py"],
                                        cwd=ROOT, env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, expected, result.stderr)


class RecoveryStates(unittest.TestCase):
    """Require tests to pass, and bound recovery to the transport-only state."""

    def test_recovery_runs_only_before_tests(self):
        self.assertEqual(prepare("retryable-transfer", "skipped", "curl"), "retryable-transfer")
        self.assertEqual(prepare("downloaded", "retryable-transfer", "curl"), "retryable-transfer")
        self.assertEqual(attempt_status("retryable-transfer", "skipped"), "retryable-transfer")
        self.assertEqual(attempt_status("ready", "success"), "passed")
        self.assertEqual(attempt_status("ready", "success", "native install zip"), "retryable-stall")
        with tempfile.TemporaryDirectory(prefix=".shard-attempt.", dir=ROOT) as tmp:
            output_path = Path(tmp) / "output"
            env = {**os.environ, "PREPARED": "ready", "TESTS_OUTCOME": "failure",
                   "GITHUB_OUTPUT": str(output_path)}
            result = subprocess.run(
                [sys.executable, "-B", "scripts/ci/shard_recovery.py", "attempt"],
                cwd=ROOT, env=env, capture_output=True, text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(output_path.read_text(), "status=failed\n")
            self.assertIn("no successful test execution", result.stderr)
        with tempfile.TemporaryDirectory(prefix=".shard-stall.", dir=ROOT) as tmp:
            output_path = Path(tmp) / "output"
            env = {**os.environ, "PREPARED": "ready", "TESTS_OUTCOME": "success",
                   "STALLED": "native install zip", "GITHUB_OUTPUT": str(output_path)}
            result = subprocess.run(
                [sys.executable, "-B", "scripts/ci/shard_recovery.py", "attempt"],
                cwd=ROOT, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(output_path.read_text(), "status=retryable-stall\n")
        for prepared, tests in (("ready", "skipped"), ("ready", "failure"),
                                ("retryable-transfer", "success"), ("", "success")):
            with self.assertRaises(ValueError):
                attempt_status(prepared, tests)
        # A stall marker is never read as passed, and never accompanies another state.
        for prepared, tests in (("ready", "skipped"), ("ready", "failure"), ("ready", "cancelled"),
                                ("retryable-transfer", "skipped"), ("", "success")):
            with self.assertRaises(ValueError):
                attempt_status(prepared, tests, "test archive extraction")
        with self.assertRaises(ValueError):
            prepare("downloaded", "skipped", "curl")

    def test_setup_failure_publishes_failed_instead_of_transfer_recovery(self):
        """A step that already ran must not leave the empty status that starts recovery.

        The workflow if is not executed here. The action publishes each step outcome,
        and attempt() turns any failure into status=failed before the retryable-transfer
        pair (prepared, tests skipped) can be returned.
        """
        for name in (
            "GUARD_OUTCOME", "VALIDATE_OUTCOME", "ARCHIVE_OUTCOME", "CURL_OUTCOME",
            "PREPARE_OUTCOME", "CMAKE_OUTCOME", "BREW_OUTCOME", "CACHE_OUTCOME",
        ):
            with self.subTest(step=name):
                with tempfile.TemporaryDirectory(prefix=".shard-setup.", dir=ROOT) as tmp:
                    output_path = Path(tmp) / "output"
                    env = {**os.environ, "PREPARED": "retryable-transfer", "TESTS_OUTCOME": "skipped",
                           name: "failure", "GITHUB_OUTPUT": str(output_path)}
                    result = subprocess.run(
                        [sys.executable, "-B", "scripts/ci/shard_recovery.py", "attempt"],
                        cwd=ROOT, env=env, capture_output=True, text=True,
                    )
                    self.assertNotEqual(result.returncode, 0)
                    self.assertEqual(output_path.read_text(), "status=failed\n")
                    self.assertIn(name, result.stderr)
        with tempfile.TemporaryDirectory(prefix=".shard-transfer.", dir=ROOT) as tmp:
            output_path = Path(tmp) / "output"
            env = {**os.environ, "PREPARED": "retryable-transfer", "TESTS_OUTCOME": "skipped",
                   "CMAKE_OUTCOME": "skipped", "BREW_OUTCOME": "skipped", "CACHE_OUTCOME": "skipped",
                   "GITHUB_OUTPUT": str(output_path)}
            result = subprocess.run(
                [sys.executable, "-B", "scripts/ci/shard_recovery.py", "attempt"],
                cwd=ROOT, env=env, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(output_path.read_text(), "status=retryable-transfer\n")
        with tempfile.TemporaryDirectory(prefix=".shard-stall-blocked.", dir=ROOT) as tmp:
            output_path = Path(tmp) / "output"
            env = {**os.environ, "PREPARED": "ready", "TESTS_OUTCOME": "success",
                   "STALLED": "native install zip", "CMAKE_OUTCOME": "failure",
                   "GITHUB_OUTPUT": str(output_path)}
            result = subprocess.run(
                [sys.executable, "-B", "scripts/ci/shard_recovery.py", "attempt"],
                cwd=ROOT, env=env, capture_output=True, text=True,
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(output_path.read_text(), "status=failed\n")

    def test_verdict_accepts_only_passed_or_one_recovery(self):
        """Run the actual checkout-free workflow gate against every result combination."""
        workflow = read_yaml(ROOT / ".github/workflows/ci-test-shard.yml")
        script = workflow["jobs"]["verdict"]["steps"][0]["run"]

        def verdict(primary, recovery):
            """Execute the production gate rather than a second Python implementation."""
            result = subprocess.run(["bash", "-e", "-o", "pipefail", "-c", script],
                                    env={**os.environ, "ATTEMPTS": json.dumps({"primary": primary, "recovery": recovery})},
                                    capture_output=True, text=True)
            return result.returncode == 0

        results = ("success", "failure", "cancelled", "skipped", "")
        statuses = ("passed", "retryable-transfer", "retryable-stall", "failed", "", "ready")
        marks = ("true", "")
        for first in results:
            for state in statuses:
                for mark in marks:
                    for second in results:
                        for recovered in statuses:
                            # The primary job result is deliberately irrelevant: it runs
                            # under continue-on-error, so the verdict must not read it.
                            primary = {"result": first, "outputs": {"status": state, "complete": mark}}
                            recovery = {"result": second, "outputs": {"status": recovered}}
                            expected = (mark == "true" and (
                                (state == "passed" and second == "skipped") or
                                (state in ("retryable-transfer", "retryable-stall")
                                 and second == "success" and recovered == "passed")
                            )) or (state == "" and mark == "" and second == "success" and recovered == "passed")
                            self.assertEqual(verdict(primary, recovery), expected, (primary, recovery))
        # A dead primary has no outputs at all: recovery alone decides.
        self.assertTrue(verdict(
            {"result": "failure", "outputs": {}},
            {"result": "success", "outputs": {"status": "passed"}},
        ))
        self.assertFalse(verdict({"result": "failure", "outputs": {}}, {"result": "failure", "outputs": {}}))
        self.assertFalse(verdict({"result": "failure", "outputs": {}}, {"result": "skipped"}))
        self.assertFalse(verdict({"result": "failure", "outputs": {"status": "failed"}},
                                 {"result": "success", "outputs": {"status": "passed"}}))
        # Passed status but the job still failed later (audit): no complete marker.
        self.assertFalse(verdict({"result": "failure", "outputs": {"status": "passed"}},
                                 {"result": "skipped"}))
        self.assertFalse(verdict({"result": "success"}, {"result": "skipped"}))
        self.assertTrue(verdict(
            {"result": "failure", "outputs": {}},
            {"result": "success", "outputs": {"status": "passed"}},
        ))

    @patch("shard_recovery.subprocess.check_output", return_value="a" * 40 + "\n")
    def test_checkout_and_producer_identity_are_frozen(self, _head):
        inputs = ["linux-x86_64", "codegen", "2", "32", "a" * 40, "123", "1",
                  "ghcr.io/illegalstudio/elephc-ci@sha256:" + "b" * 64]
        validate(*inputs)
        _head.assert_called_once_with(
            ["git", "-c", f"safe.directory={Path.cwd().resolve()}", "rev-parse", "HEAD"], text=True,
        )
        for index, value in ((0, "linux-other"), (2, "0"), (3, "1"), (4, "c" * 40),
                             (5, ""), (6, "0"), (7, "ghcr.io/illegalstudio/elephc-ci:latest")):
            changed = list(inputs)
            changed[index] = value
            with self.assertRaises(ValueError):
                validate(*changed)

    def test_container_ownership_check_accepts_only_the_requested_checkout_sha(self):
        """Force Git's different-owner guard and validate through the real subprocess."""
        head = subprocess.check_output(
            ["git", "-c", f"safe.directory={Path.cwd().resolve()}", "rev-parse", "HEAD"], text=True,
        ).strip()
        image = "ghcr.io/illegalstudio/elephc-ci@sha256:" + "b" * 64
        with patch.dict(os.environ, {"GIT_TEST_ASSUME_DIFFERENT_OWNER": "1",
                                   "GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "safe.directory",
                                   "GIT_CONFIG_VALUE_0": ""}):
            unsafe = subprocess.run(["git", "rev-parse", "HEAD"], capture_output=True, text=True)
            self.assertNotEqual(unsafe.returncode, 0)
            self.assertIn("dubious ownership", unsafe.stderr)
            validate("linux-x86_64", "codegen", "1", "32", head, "123", "1", image)
            wrong = ("0" if head[0] != "0" else "1") + head[1:]
            with self.assertRaisesRegex(ValueError, "does not match"):
                validate("linux-x86_64", "codegen", "1", "32", wrong, "123", "1", image)


class WorkflowRecovery(unittest.TestCase):
    """Check the actual orchestration, including its unchanged required-gate names."""

    @classmethod
    def setUpClass(cls):
        """Load the main coordinator, shared controller and common attempt action."""
        cls.main = read_yaml(ROOT / ".github/workflows/ci.yml")
        cls.workflow = read_yaml(ROOT / ".github/workflows/ci-test-shard.yml")
        cls.action = read_yaml(ROOT / ".github/actions/test-shard-attempt/action.yml")

    def test_primary_and_recovery_use_identical_inputs_and_setup(self):
        primary, recovery = (copy.deepcopy(self.workflow["jobs"][key]) for key in ("primary", "recovery"))
        self.assertEqual(recovery.pop("needs"), "primary")
        condition = recovery.pop("if")
        self.assertIn("!cancelled()", condition)
        self.assertNotIn("needs.primary.result", condition)
        self.assertIn("needs.primary.outputs.status == 'retryable-transfer'", condition)
        self.assertIn("needs.primary.outputs.status == 'retryable-stall'", condition)
        self.assertIn("needs.primary.outputs.status == ''", condition)
        steps = self.action["runs"]["steps"]
        self.assertIn("install-action", steps[0]["run"])
        self.assertEqual(steps[1]["uses"], "./.github/actions/forbid-consumer-builds")
        self.assertEqual(steps[1]["id"], "guard")
        primary.pop("name")
        recovery.pop("name")
        # Only the primary hides its own failure; the extra marker output and step are its own.
        self.assertIs(primary.pop("continue-on-error"), True)
        self.assertEqual(primary["outputs"].pop("complete"), "${{ steps.complete.outputs.complete }}")
        marker = primary["steps"].pop()
        self.assertEqual((marker["id"], marker["if"]), ("complete", "success()"))
        self.assertEqual(primary["steps"][-1]["with"].pop("execution"), "primary")
        self.assertEqual(recovery["steps"][-1]["with"].pop("execution"), "recovery")
        self.assertEqual(primary, recovery)
        self.assertEqual(primary["steps"][0]["with"]["ref"], "${{ inputs.source-sha }}")
        self.assertIn("inputs.ci-image", primary["container"]["image"])
        self.assertEqual(primary["env"]["ELEPHC_CI_IMAGE"], primary["container"]["image"])
        self.assertIn("startsWith(inputs.target, 'linux-')", primary["env"]["ELEPHC_CI_IMAGE"])
        result = next(step for step in self.action["runs"]["steps"] if step.get("id") == "result")
        # !cancelled() is a status function, so this step is not skipped after an
        # earlier failure the way a bare composite step is. failed is not a recovery arm.
        self.assertEqual(result["if"], "${{ !cancelled() }}")
        self.assertNotIn("failed", self.workflow["jobs"]["recovery"]["if"])
        self.assertNotIn('"failed"', self.workflow["jobs"]["verdict"]["steps"][0]["run"])

    def test_all_21_callers_keep_their_partitions_and_producers(self):
        families = {"non-codegen": (16, 16, 8), "cli": (6, 6, 6), "web": (3, 2, 2),
                    "codegen": (32, 32, 16), "pdo": (4, 4, 4), "curl": (4, 4, 4), "eval": (16, 16, 16)}
        targets = ("macos-aarch64", "linux-x86_64", "linux-aarch64")
        callers = [job for job in self.main["jobs"].values()
                   if job.get("uses") == "./.github/workflows/ci-test-shard.yml"]
        self.assertEqual(len(callers), 21)
        for job in callers:
            args = job["with"]
            count = families[args["family"]][targets.index(args["target"])]
            self.assertEqual(args["shards"], count)
            self.assertEqual(job["strategy"]["matrix"]["shard"], list(range(1, count + 1)))
            producer = "build-archive-" + args["target"]
            self.assertIn(producer, job["needs"])
            self.assertEqual(args["artifact-attempt"], "${{ needs." + producer + ".outputs.artifact-attempt }}")
            self.assertEqual(args["source-sha"], "${{ github.sha }}")
            self.assertEqual(args["artifact-run"], "${{ github.run_id }}")
            self.assertEqual(args["ci-image"], "${{ needs.plan.outputs.ci-image }}")
            self.assertIn(args["job-key"], self.main["jobs"]["test"]["needs"])

    def test_verdict_and_audit_cannot_be_skipped_after_a_failure(self):
        gate = self.workflow["jobs"]["verdict"]
        self.assertEqual(gate["if"], "always()")
        self.assertEqual(gate["needs"], ["primary", "recovery"])
        self.assertEqual(len(gate["steps"]), 1)
        self.assertIn("jq -e", gate["steps"][0]["run"])
        self.assertNotIn("uses", gate["steps"][0])
        audit = self.action["runs"]["steps"][-1]
        self.assertEqual(audit["if"], "always()")
        self.assertEqual(audit["uses"], "./.github/actions/assert-consumer-builds")
        # Only the primary job may hide its failure, and the verdict must not read its result.
        jobs = self.workflow["jobs"]
        self.assertIs(jobs["primary"].get("continue-on-error"), True)
        self.assertNotIn("continue-on-error", jobs["recovery"])
        self.assertNotIn("continue-on-error", gate)
        self.assertNotIn("primary.result", gate["steps"][0]["run"])
        self.assertIn("recovery.result", gate["steps"][0]["run"])
        self.assertEqual(jobs["primary"]["steps"][-1]["id"], "complete")
        # The caller gate trusts the called workflow result: nothing but the verdict may fail it
        # when the primary dies, so no caller may override that with its own continue-on-error.
        for job in self.main["jobs"].values():
            if job.get("uses") == "./.github/workflows/ci-test-shard.yml":
                self.assertNotIn("continue-on-error", job)

    def test_diagnostic_uploads_do_not_override_tests_or_audits(self):
        """Reports are optional; test execution, integrity and build audits remain gates."""
        steps = self.action["runs"]["steps"]
        reports = [step for step in steps
                   if step.get("uses", "").startswith("actions/upload-artifact@")]
        self.assertEqual({step["name"] for step in reports},
                         {"Upload JUnit report", "Upload failing fixture assembly"})
        for step in reports:
            self.assertIs(step.get("continue-on-error"), True, step["name"])
        for step in steps:
            if step not in reports:
                self.assertNotIn("continue-on-error", step, step.get("name", step.get("id")))
        self.assertEqual(next(step for step in reports if step["name"] == "Upload JUnit report")["if"],
                         "always()")
        self.assertEqual(next(step for step in reports
                              if step["name"] == "Upload failing fixture assembly")["if"], "failure()")
        for action in ("publish-build-artifact", "build-release-artifacts"):
            producer = read_yaml(ROOT / ".github/actions" / action / "action.yml")
            for step in producer["runs"]["steps"]:
                if step.get("uses", "").startswith("actions/upload-artifact@"):
                    self.assertNotIn("continue-on-error", step)
                    self.assertEqual(step["with"]["if-no-files-found"], "error")

    def test_active_recovery_preserves_inputs_until_the_workflow_finishes(self):
        """The existing janitor must retain every input while the verdict is pending."""
        run = {"id": 123, "path": ".github/workflows/ci.yml", "status": "in_progress",
               "repository": {"full_name": "illegalstudio/elephc"}, "event": "merge_group",
               "head_branch": "gh-readonly-queue/main/pr-1", "conclusion": None}
        artifacts = [{"id": 1}, {"id": 2}]
        args = ([], artifacts, None, "illegalstudio/elephc", [], set(), True, 0)
        self.assertEqual(keep_ids(run, *args), {1, 2})
        run.update(status="completed", conclusion="failure")
        self.assertEqual(keep_ids(run, *args), set())


if __name__ == "__main__":
    unittest.main()
