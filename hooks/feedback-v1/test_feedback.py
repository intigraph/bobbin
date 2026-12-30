"""Offline tests. Never run a real injection or contact a server."""

import json
from pathlib import Path
import runpy
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
HOOK = HERE / "bobbin-feedback-v1"
API = runpy.run_path(str(HOOK))
INJECTION = "inj-deadbeef"
OUTPUT = ("Bobbin found 1 relevant files (1 direct, 0 coupled, 0 bridged, "
          "5/60 budget lines, 0 held back) [injection_id: inj-deadbeef]:\n/private/secret")
SESSION = "test-session"


class Feedback(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        fake = self.home / "bobbin"
        fake.write_text("#!/bin/sh\ncat >/dev/null\nprintf '%s' \"$OUTPUT\"\n")
        fake.chmod(0o700)
        self.env = dict(HOME=tmp.name, PATH=tmp.name + ":/usr/bin:/bin", OUTPUT=OUTPUT,
                        BOBBIN_FEEDBACK_ALLOWED_SESSION=SESSION,
                        BOBBIN_FEEDBACK_DB=str(self.home / "feedback.db"))
        self.db = sqlite3.connect(self.env["BOBBIN_FEEDBACK_DB"], isolation_level=None)
        self.addCleanup(self.db.close)
        self.db.executescript("""
            CREATE TABLE injections(injection_id, session_id, timestamp, formatted_output, total_chunks);
            CREATE TABLE feedback(injection_id);
        """)
        self.db.execute("INSERT INTO injections VALUES (?,?,datetime('now') || 'Z',?,1)",
                        (INJECTION, SESSION, OUTPUT))

    def hook(self, mode="stop", session=SESSION, active=False):
        event = dict(session_id=session, prompt="prompt-secret", stop_hook_active=active,
                     hook_event_name="Stop" if mode == "stop" else "UserPromptSubmit")
        result = subprocess.run([HOOK, mode], input=json.dumps(event), env=self.env,
                                capture_output=True, text=True, check=True)
        self.assertEqual(result.stderr, "")
        return result.stdout

    def test_concurrent_stop_restart_and_replay(self):
        self.assertEqual(self.hook("inject"), OUTPUT)
        self.assertFalse(self.hook(session="other"))
        with ThreadPoolExecutor(2) as pool:
            answers = list(filter(None, pool.map(lambda _: self.hook(), range(2))))
        self.assertEqual(len(answers), 1)
        response = json.loads(answers[0])
        self.assertEqual(response["decision"], "block")
        reason = response["reason"]
        for word in (INJECTION, "feedback_submit", "useful", "noise", "harmful", "ranking", "240"):
            self.assertIn(word, reason)
        self.assertLess(len(reason), 512)
        self.assertNotIn("prompt-secret", reason)
        self.assertNotIn("/private/secret", reason)
        self.assertNotIn(SESSION, reason)
        self.hook("inject")
        self.assertFalse(self.hook())
        data = (self.home / ".bobbin-feedback-v1/requests.sqlite").read_bytes()
        self.assertNotIn(b"secret", data)
        self.assertNotIn(SESSION.encode(), data)

    def test_active_stop_consumes(self):
        self.hook("inject")
        self.assertFalse(self.hook(active=True))
        self.assertFalse(self.hook())

    def test_permission_lost(self):
        self.hook("inject")
        del self.env["BOBBIN_FEEDBACK_ALLOWED_SESSION"]
        self.assertFalse(self.hook())
        self.env["BOBBIN_FEEDBACK_ALLOWED_SESSION"] = SESSION
        self.assertFalse(self.hook())

    def test_permission_lost_with_unreadable_marker(self):
        self.hook("inject")
        state = self.home / ".bobbin-feedback-v1"
        marker, = state.glob("*.turn")
        marker.chmod(0)
        del self.env["BOBBIN_FEEDBACK_ALLOWED_SESSION"]
        self.assertFalse(self.hook())
        if marker.exists():
            marker.chmod(0o600)
        self.env["BOBBIN_FEEDBACK_ALLOWED_SESSION"] = SESSION
        self.assertFalse(self.hook())
        self.assertFalse(list(state.glob("*.spent")))

    def test_permission_lost_with_busy_ledger(self):
        self.hook("inject")
        lock = sqlite3.connect(self.home / ".bobbin-feedback-v1/requests.sqlite")
        self.addCleanup(lock.close)
        lock.execute("BEGIN IMMEDIATE")
        del self.env["BOBBIN_FEEDBACK_ALLOWED_SESSION"]
        self.assertFalse(self.hook())
        lock.rollback()
        self.env["BOBBIN_FEEDBACK_ALLOWED_SESSION"] = SESSION
        self.assertFalse(self.hook())

    def test_unreadable_ledger_consumes_turn(self):
        self.hook("inject")
        lock = sqlite3.connect(self.home / ".bobbin-feedback-v1/requests.sqlite")
        self.addCleanup(lock.close)
        lock.execute("BEGIN EXCLUSIVE")
        self.assertFalse(self.hook())
        lock.rollback()
        self.assertFalse(self.hook())

    def test_rated(self):
        self.hook("inject")
        self.db.execute("INSERT INTO feedback VALUES (?)", (INJECTION,))
        self.assertFalse(self.hook())

    def test_stale(self):
        self.hook("inject")
        self.db.execute("UPDATE injections SET timestamp='2000-01-01T00:00:00Z'")
        self.assertFalse(self.hook())

    def test_session_mismatch(self):
        self.hook("inject")
        self.db.execute("UPDATE injections SET session_id='other'")
        self.assertFalse(self.hook())

    def test_no_carryover(self):
        self.hook("inject")
        self.env["OUTPUT"] = "quoted [injection_id: inj-deadbeef]"
        self.hook("inject")
        self.assertFalse(self.hook())

    def test_no_carryover_on_launch_error(self):
        self.hook("inject")
        (self.home / "bobbin").unlink()
        self.env["PATH"] = str(self.home)
        (self.home / "python3").symlink_to(sys.executable)
        self.assertFalse(self.hook("inject"))
        self.assertFalse(self.hook())

    def test_headers(self):
        for header in (
            "Bobbin found 1 relevant files (1 source, 0 docs, 2/60 budget lines) "
            "[injection_id: inj-deadbeef]:",
            "# Bobbin context (1 files, 2/60 lines, 0 omitted) [injection_id: inj-deadbeef]",
            '<bobbin-context files="1" source="1" docs="0" lines="2/60" '
            'injection_id="inj-deadbeef">',
        ):
            self.assertEqual(API["header_id"](header), INJECTION)
            self.assertIsNone(API["header_id"](header + "\n" + OUTPUT))
        for bad in (OUTPUT.replace("direct", "fake"), OUTPUT.replace(INJECTION, "inj-123"),
                    OUTPUT.replace("1 relevant", "0 relevant")):
            self.assertIsNone(API["header_id"](bad))

    def test_changed_backend(self):
        self.hook("inject")
        self.env["BOBBIN_FEEDBACK_DB"] += ".missing"
        self.assertFalse(self.hook())
        self.assertFalse(Path(self.env["BOBBIN_FEEDBACK_DB"]).exists())

    def test_unproven_permission(self):
        self.env["BOBBIN_FEEDBACK_ALLOWED_SESSION"] = "other"
        self.assertEqual(self.hook("inject"), OUTPUT)
        self.env["BOBBIN_FEEDBACK_ALLOWED_SESSION"] = SESSION
        self.assertFalse(self.hook())

    def test_unsafe_state(self):
        state = self.home / ".bobbin-feedback-v1"
        state.mkdir()
        state.chmod(0o755)
        self.assertEqual(self.hook("inject"), OUTPUT)
        self.assertFalse(self.hook())
        self.assertFalse(list(state.iterdir()))

    def test_remote(self):
        source = "https://example.invalid/api"
        detail = dict(session_id=SESSION, injection_id=INJECTION, formatted_output=OUTPUT,
                      total_chunks=1, feedback=[], timestamp=datetime.now(timezone.utc)
                      .strftime("%Y-%m-%dT%H:%M:%SZ"))
        with patch("http.client.HTTPSConnection") as client:
            conn = client.return_value
            response = conn.getresponse.return_value
            response.status = 200
            response.read.return_value = json.dumps(detail).encode()
            self.assertTrue(API["unrated"](source, INJECTION, SESSION))
            conn.request.assert_called_once_with("GET", "/api/injections/" + INJECTION)
            for change in (dict(feedback=[{}]), dict(feedback=None), dict(session_id="other"),
                           dict(injection_id="inj-aaaaaaaa"), dict(formatted_output="")):
                response.read.return_value = json.dumps(dict(detail, **change)).encode()
                self.assertFalse(API["unrated"](source, INJECTION, SESSION))
            response.status = 403
            self.assertFalse(API["unrated"](source, INJECTION, SESSION))

    def test_opt_in(self):
        for path, expected in ((HERE / "bobbin-feedback.bundle.json", 1),
                               (HERE.parent / "bobbin.bundle.json", 0)):
            bundle = json.loads(path.read_text())
            self.assertEqual(sum(h["event"] == "Stop" for h in bundle["hooks"]), expected)


if __name__ == "__main__":
    unittest.main()
