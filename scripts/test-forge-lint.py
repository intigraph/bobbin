"""Offline regression checks for direct forge comparisons."""

import unittest

from forge_lint import findings


class ForgeLintTests(unittest.TestCase):
    def test_rust_arms_and_comparisons(self):
        for code in (
            '"GitHub" => true,',
            '"forgejo" | "other" => true,',
            '"other" | "gitea" => true,',
            'name != "bitbucket"',
            '"gitlab" == name',
        ):
            with self.subTest(code=code):
                self.assertEqual(list(findings(code, ".rs")), [1])

    def test_ignore_comments_and_data(self):
        code = '// name == "github"\nlet names = ["forgejo", "gitea"];'
        self.assertEqual(list(findings(code, ".rs")), [])


if __name__ == "__main__":
    unittest.main()
