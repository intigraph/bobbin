#!/usr/bin/env python3
"""Report direct forge comparisons in tracked source files.

Adapted from intigraph/.github tools/forge_lint.py for offline checks.
Also cover Gitea, Bitbucket and Rust or-patterns.
"""

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys

SHELL = {".sh", ".bash", ".zsh", ".ksh"}
SOURCE = SHELL | {".py", ".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx",
                  ".mts", ".cts", ".rs", ".go"}
NAME = r"(?:github|forgejo|gitlab|gitea|bitbucket)"
STRING = r"""'(?:\\.|[^'\\\n])*'|"(?:\\.|[^"\\\n])*"|`[^`]*`"""
PYTHON = re.compile(r"(?:'{3}.*?'{3}|\"{3}.*?\"{3})|" + STRING + r"|#[^\n]*", re.S)
HASH = re.compile(STRING + r"|(?<!\S)#[^\n]*")
SLASH = re.compile(STRING + r"|//[^\n]*|/\*.*?\*/", re.S)
LITERAL = "\x01"
OP = r"(?:[!=]==?|=~|\b(?:eq|ne)\b)"
CASE = r"\bcase\s+"
COMPARE = re.compile(
    rf"(?:{OP}\s*|{CASE}){LITERAL}|{LITERAL}\s*(?:{OP}|=>)"
)
RUST_COMPARE = re.compile(COMPARE.pattern + rf"|{LITERAL}\s*\|(?!\|)")
WORD = rf"(?:{LITERAL}|(?<![\w./$-]){NAME}(?![\w./-]))"
TEST = rf"(?:{OP}|\s=\s|-(?:eq|ne)\b)"
SHELL_COMPARE = re.compile(
    rf"{TEST}\s*\^?{WORD}\$?|{WORD}\s*{TEST}"
    rf"|(?:^|\bin\s+|;;|\|)\s*\(?{WORD}\s*[|)]", re.I | re.M
)


def findings(source, suffix):
    """Mask comments and string contents while preserving line numbers."""
    shell = suffix in SHELL
    lexer = PYTHON if suffix == ".py" else HASH if shell else SLASH

    def mask(match):
        token = match.group()
        if token.startswith(("#", "//", "/*")):
            return " " + "\n" * token.count("\n")
        if re.fullmatch(NAME, token[1:-1], re.I):
            return LITERAL
        return "?" + "\n" * token.count("\n")

    code = lexer.sub(mask, source)
    pattern = SHELL_COMPARE if shell else RUST_COMPARE if suffix == ".rs" else COMPARE
    line, offset = 1, 0
    for match in pattern.finditer(code):
        start = match.start() + len(match[0]) - len(match[0].lstrip())
        line += code.count("\n", offset, start)
        offset = start
        yield line


def provider_dir(value):
    path = Path(value)
    if path.is_absolute() or not path.parts or ".." in path.parts or not path.is_dir():
        raise argparse.ArgumentTypeError("expected a repository-relative subdirectory")
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--provider-dir", action="append", type=provider_dir, default=[],
                        help="dedicated provider package relative to root (repeatable)")
    args = parser.parse_args()
    if subprocess.check_output(["git", "rev-parse", "--show-prefix"]).strip():
        parser.error("run from the repository root")
    tracked = subprocess.check_output(["git", "ls-files", "-z"])
    failed = False
    for name in tracked.split(b"\0"):
        if not name:
            continue
        path = Path(os.fsdecode(name))
        if any(directory in path.parents for directory in args.provider_dir):
            continue
        if path.is_symlink() or path.is_dir():
            continue
        suffix = path.suffix.lower()
        if suffix and suffix not in SOURCE:
            continue
        with path.open(encoding="utf-8", errors="replace") as stream:
            if not suffix:
                first = stream.readline(256)
                if not re.match(r"^#!.*\b(?:ba|z|k|da)?sh\b", first):
                    continue
                suffix = ".sh"
                stream.seek(0)
            for line in findings(stream.read(), suffix):
                print(f"{path}:{line}: direct forge comparison; use a provider method")
                failed = True
    return int(failed)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"forge lint failed: {error}")
