"""Synthetic checks for the disposable client. Never open a socket."""
import os
from pathlib import Path
import runpy
import unittest
from unittest.mock import patch
import urllib.request

lab = runpy.run_path(str(Path(__file__).with_name("snapshot-batch-lab.py")))


class LabTest(unittest.TestCase):
    def test_environment_proxy_cannot_receive_authenticated_write(self):
        with patch.dict(os.environ, {"http_proxy": "http://sentinel.invalid:8080"}, clear=True), \
                patch.object(urllib.request, "proxy_bypass", return_value=False), \
                patch.object(urllib.request.HTTPHandler, "http_open") as send:
            send.return_value.code = 200
            send.return_value.__enter__.return_value.read.return_value = b"{}"
            client = lab["Lab"](12345, "dummy")
            client.request("/update", {"update": "fixture"}, form=True)
            request = send.call_args.args[0]
            self.assertEqual(request.host, "127.0.0.1:12345")
            self.assertEqual(request.selector, "/update")
            self.assertEqual(request.get_header("Authorization"), "Bearer dummy")

    def test_unqualified_result_refused_by_default(self):
        args = ["lab", "--planner", "dummy", "--shapes", "dummy",
                "--output", "unused-report", "--server", "dummy"]
        with patch("sys.argv", args), patch.dict(lab["main"].__globals__,
                run=lambda _: {"qualified": False}), self.assertRaises(SystemExit) as exit:
            lab["main"]()
        self.assertEqual(exit.exception.code, 3)


if __name__ == "__main__":
    unittest.main()
