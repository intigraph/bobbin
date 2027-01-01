#!/usr/bin/env python3
"""Run the release workflow's apt notification step offline.

curl is replaced by a shell function, so nothing leaves the machine and no real
token is involved. Without a token the step must warn and succeed without
sending anything. With one it must fail loudly on a transport error or any reply
other than 204. It must never print the token.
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
        return result

    def test_requires_acknowledgement(self):
        result = self.dispatch()
        self.assertEqual(result.returncode, 0)
        self.assertNotIn("::warning", result.stdout)
        self.assertNotEqual(self.dispatch(rc=28).returncode, 0)
        for status in ("200", "302", "403", "500"):
            with self.subTest(status=status):
                self.assertNotEqual(self.dispatch(status).returncode, 0)

    def test_missing_token_warns_and_skips(self):
        # dispatch() also asserts that curl was never called.
        result = self.dispatch(token="")
        self.assertEqual(result.returncode, 0)
        self.assertIn("::warning", result.stdout)
        self.assertIn("APT_DISPATCH_TOKEN is not set", result.stdout)
        self.assertNotIn("Notified", result.stdout)


if __name__ == "__main__":
    sys.exit(unittest.main())
