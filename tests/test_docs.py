"""Run the examples of the documentation.

The result of `print(...)  # 1.3048` is compared with the comment, and each
comment `# Warning: text` must match a warning of the decorator, in order.

The output of the checker is compared with its documentation too.
"""

import ast
import contextlib
import importlib
import io
import re
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path
from typing import Any

import numpy as np

from .test_checker import CHECKER

DOCS = Path(__file__).parent.parent / "docs" / "source"

BLOCK = re.compile(
    r"^\.\. code-block:: python\n"
    r"(?:    :caption: (?P<caption>\S+)\n)?"
    r"\n(?P<code>(?:(?:    .*)?\n)+)",
    re.MULTILINE,
)
OUTPUT = re.compile(
    r"^\.\. code-block:: text\n\n(?P<text>(?:(?:    .*)?\n)+)", re.MULTILINE
)
TITLE = re.compile(r"^(.+)\n[-=]{3,}$", re.MULTILINE)


def sections(page: Path) -> list[tuple[str, str, dict[str, str]]]:
    """Title, code and other files of each section. The code before the first
    section is common to all of them."""
    text = page.read_text(encoding="utf-8")
    titles = list(TITLE.finditer(text))
    ends = [title.start() for title in titles[1:]] + [len(text)]
    common = ""
    found = []
    for title, end in zip(titles, ends, strict=True):
        code = ""
        files = {}
        for block in BLOCK.finditer(text, title.end(), end):
            source = textwrap.dedent(block["code"])
            if block["caption"]:
                files[block["caption"]] = source
            else:
                code += source + "\n"
        if title is titles[0]:
            common = code
        elif code:
            found.append((title[1], common + code, files))
    return found


def value(text: str) -> Any:
    try:
        return ast.literal_eval(text)
    except (SyntaxError, ValueError):
        return text


class Documentation(unittest.TestCase):
    def same(self, received: Any, expected: Any) -> None:
        if isinstance(expected, (list, tuple)):
            self.assertIs(type(received), type(expected))
            for a, b in zip(received, expected, strict=True):
                self.same(a, b)
        elif isinstance(expected, (bool, str)):
            self.assertEqual(received, expected)
        else:
            np.testing.assert_allclose(received, expected, rtol=1e-5)

    def run_section(self, code: str, files: dict[str, str]) -> None:
        results = re.findall(r"^print\(.*\)  # (.*)$", code, re.MULTILINE)
        self.assertEqual(len(results), len(re.findall(r"\bprint\(", code)))
        warnings = re.findall(r"^ *# Warning: (.*)$", code, re.MULTILINE)

        output = io.StringIO()
        with tempfile.TemporaryDirectory() as folder:
            name = f"docs_{Path(folder).name}"
            files = {**files, f"{name}.py": code}
            for file, source in files.items():
                (Path(folder) / file).write_text(source, encoding="utf-8")
            sys.path.insert(0, folder)
            importlib.invalidate_caches()
            try:
                with contextlib.ExitStack() as stack:
                    if warnings:
                        logs = stack.enter_context(
                            self.assertLogs("impunity", level="WARNING")
                        )
                    else:
                        stack.enter_context(
                            self.assertNoLogs("impunity", level="WARNING")
                        )
                    stack.enter_context(contextlib.redirect_stdout(output))
                    importlib.import_module(name)
            finally:
                sys.path.remove(folder)
                for file in files:
                    sys.modules.pop(Path(file).stem, None)

        if warnings:
            for log, warning in zip(logs.output, warnings, strict=True):
                self.assertIn(warning, log)
        lines = output.getvalue().splitlines()
        for line, result in zip(lines, results, strict=True):
            self.same(value(line), value(result))

    def test_examples(self) -> None:
        examples = sections(DOCS / "user_guide" / "examples.rst")
        self.assertGreater(len(examples), 8)
        for title, code, files in examples:
            with self.subTest(title):
                self.run_section(code, files)

    @unittest.skipUnless(CHECKER.exists(), "the checker is not compiled")
    def test_checker(self) -> None:
        text = (DOCS / "user_guide" / "checker.rst").read_text(encoding="utf-8")
        outputs = list(OUTPUT.finditer(text))
        self.assertGreater(len(outputs), 5)
        start = 0
        for output in outputs:
            # the last file before the output is checked
            blocks = list(BLOCK.finditer(text, start, output.start()))
            title = TITLE.findall(text, start, output.start())[-1]
            start = output.end()
            with self.subTest(title), tempfile.TemporaryDirectory() as folder:
                for block in blocks:
                    path = Path(folder) / block["caption"]
                    path.write_text(
                        textwrap.dedent(block["code"]), encoding="utf-8"
                    )
                options = ["--strict"] if "--strict" in title else []
                process = subprocess.run(
                    [CHECKER, "--color", "never", *options, path.name],
                    cwd=folder,
                    capture_output=True,
                    encoding="utf-8",
                )
                expected = textwrap.dedent(output["text"]).strip()
                received = process.stdout + process.stderr
                self.assertEqual(received.strip(), expected)


if __name__ == "__main__":
    unittest.main()
