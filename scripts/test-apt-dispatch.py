#!/usr/bin/env python3
"""Run the release workflow's apt notification step offline.

curl is replaced by a shell function, so nothing leaves the machine and no real
token is involved. The step must fail loudly on a missing token, a transport
error or any reply other than 204, and must never print the token.
"""

import re
import subprocess
import sys
import unittest
from pathlib import Path

import yaml

WORKFLOW = Path(__file__).resolve().parents[1] / ".github/workflows/release.yml"
TEXT = WORKFLOW.read_text()
JOBS = yaml.safe_load(TEXT)["jobs"]
JOB_TEXT = re.split(r"^  [^ ]", TEXT.split("\n  notify-apt:\n", 1)[1], maxsplit=1, flags=re.MULTILINE)[0]
STEP = JOBS["notify-apt"]["steps"][0]["run"]


class AptDispatch(unittest.TestCase):
    def test_only_after_publication(self):
        job = JOBS["notify-apt"]
        self.assertEqual(job["needs"], "release")
        self.assertEqual(job["if"], "always() && needs.release.result == 'success'")
        self.assertEqual(job["permissions"], {})
        self.assertIn("secrets.APT_DISPATCH_TOKEN", JOB_TEXT)
        self.assertNotIn("continue-on-error", JOB_TEXT)
        self.assertNotIn("|| true", JOB_TEXT)
        # `release` is the job that takes the release out of draft.
        release_steps = "\n".join(s.get("run", "") for s in JOBS["release"]["steps"])
        self.assertIn("--draft=false", release_steps)

    def dispatch(self, status="204", token="test-only", rc=0):
        mock = """
        curl() {
          echo called >&2
          read -r header
          [[ "$header" == "Authorization: Bearer test-only" ]] || return 1
          [[ "$*" != *test-only* ]] || return 1
          [[ "$*" == *'--data {"event_type":"release-published"}'* ]] || return 1
          [[ "$*" == *' https://api.github.com/repos/scbrown/apt/dispatches' ]] || return 1
          printf '%s' "$STATUS"
          return "$RC"
        }
        """
        result = subprocess.run(
            ["/bin/bash", "-c", mock + STEP],
            env={"APT_TOKEN": token, "STATUS": status, "RC": str(rc), "PATH": "/nonexistent"},
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.stderr.count("called"), int(bool(token)))
        self.assertNotIn("test-only", result.stdout + result.stderr)
        return result.returncode

    def test_requires_acknowledgement(self):
        self.assertEqual(self.dispatch(), 0)
        self.assertNotEqual(self.dispatch(token=""), 0)
        self.assertNotEqual(self.dispatch(rc=28), 0)
        for status in ("200", "302", "403", "500"):
            with self.subTest(status=status):
                self.assertNotEqual(self.dispatch(status), 0)


if __name__ == "__main__":
    sys.exit(unittest.main())
