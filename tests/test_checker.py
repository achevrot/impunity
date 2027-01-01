"""Compare the decorator with the static checker written in Rust.

A program is accepted by the checker if it has no error, and no value with an
unknown unit: then the decorator must return the right result. The programs in
REPORTED are those that the decorator does not convert: the checker must say so.

Compile the checker first, with `cargo build --release`.
"""

import asyncio
import itertools
import math
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

import numpy as np

ROOT = Path(__file__).parent.parent
SUFFIX = ".exe" if sys.platform == "win32" else ""
CHECKER = Path(
    os.environ.get(
        "IMPUNITY_CHECKER", ROOT / "target" / "release" / f"impunity{SUFFIX}"
    )
)

HEADER = """\
import math
from dataclasses import dataclass
from typing import Annotated, Any, Optional

import numpy as np

from impunity import impunity
from impunity_constants import FEET, OTHER, REPLACED
from impunity_constants import FEET as RENAMED

m = Annotated[Any, "m"]
ft = Annotated[Any, "ft"]
km = Annotated[Any, "km"]
deg = Annotated[Any, "deg"]
rad = Annotated[Any, "rad"]
K = Annotated[Any, "K"]
degC = Annotated[Any, "degC"]
degF = Annotated[Any, "degF"]
delta = Annotated[Any, "delta_degC"]
ratio = Annotated[Any, "dimensionless"]
GLOBAL: m = 1
REPLACED = OTHER


@impunity
def g(h: m) -> m:
    return h


def undecorated(h: m) -> m:
    return h


class A:
    def __init__(self, k: m = 1):
        self.h: m = 1
        self.k = k

    def method(self, h: m) -> m:
        return h


@impunity
"""

# The module impunity_constants, next to each program
CONSTANTS = """\
from typing import Annotated, Any

FEET: Annotated[Any, "ft"] = 10.5
OTHER: Annotated[Any, "ft"] = 20.5
REPLACED: Annotated[Any, "ft"] = 30.5
"""

FT = 0.3048

# The result of f(1), or f(1, 1) if there are two parameters
CONVERTED: list[tuple[str, Any]] = [
    ("def f(x: ft) -> m:\n    return x", FT),
    ("def f(x: ft) -> m:\n    return -x", -FT),
    ("def f(x: 'ft') -> 'm':\n    return x", FT),
    ("def f(x: ft, /) -> m:\n    return x", FT),
    ("async def f(x: ft) -> m:\n    return x", FT),
    ("def f(x: ft) -> m:\n    y = x\n    return y", FT),
    ("def f(x: ft):\n    y: m = x\n    return y", FT),
    ("def f(x: ft):\n    y: m = 0\n    y = x\n    return y", FT),
    ("def f(x: ft):\n    y: m = 1\n    y += x\n    return y", 1 + FT),
    ("def f(x: ft, z: m):\n    return z + x", 1 + FT),
    ("def f(x: ft, z: m) -> ratio:\n    return x / z", FT),
    ("def f(x: ft, z: m) -> m:\n    return (x * z) ** 0.5", FT**0.5),
    ("def f(x: ft):\n    return g(x)", FT),
    ("def f(x: ft):\n    return g(h=x * 2)", 2 * FT),
    ("def f(x: ft):\n    return g(x) < 0.5", True),
    ("def f(x: deg):\n    y: rad = x\n    return y", math.pi / 180),
    ("def f(x: ft) -> ft:\n    return GLOBAL", 1 / FT),
    (
        "def f(x: ft):\n    for i in range(1):\n        y: m = x\n    return y",
        FT,
    ),
    ("def f(x: m) -> m:\n    return x + FEET", 1 + 10.5 * FT),
    ("def f(x: m):\n    y: m = RENAMED\n    return y", 10.5 * FT),
    # scopes
    ("def f(x: ft):\n    def n() -> m:\n        return x\n    return n()", FT),
    ("def f(x: ft):\n    y = [x for x in (1, 2)]\n    return g(x)", FT),
    ("def f(x: ft):\n    return [g(x) for i in (1, 2)]", [FT, FT]),
    ("def f(x: ft):\n    return (lambda: g(x))()", FT),
    ("def f(x: ft):\n    GLOBAL = x\n    return GLOBAL", 1),
    # attributes
    ("def f(self, x: ft) -> m:\n    return self.h + x", 1 + FT),
    ("def f(self, x: ft) -> m:\n    return self.k + x", 1 + FT),
    ("def f(self, h: ft) -> m:\n    return self.h + h", 1 + FT),
    ("def f(self, x: ft):\n    self.h = x\n    return self.h", FT),
    ("def f(self, x: ft):\n    self.h: m = x\n    return self.h", FT),
    ("def f(self, x: ft):\n    self.h += x\n    return self.h", 1 + FT),
    (
        "@impunity(ignore_methods=True)\nclass B:\n    @impunity\n"
        "    def f(self, x: ft) -> m:\n        return x",
        FT,
    ),
    # temperatures
    ("def f(a: degC) -> K:\n    return a", 274.15),
    ("def f(a: degC, b: degC) -> K:\n    return a - b", 0),
    ("def f(a: degC, b: degF) -> K:\n    return a - b", 1 + 31 / 1.8),
    ("def f(a: degC, b: K) -> degC:\n    return a + b", 2),
    ("def f(a: K, b: degC) -> K:\n    return a - b", -273.15),
    ("def f(a: delta, b: degC) -> K:\n    return a + b", 275.15),
    ("def f(a: degC, b: K):\n    a += b\n    return a", 2),
]

# Silent mistakes of the decorator
REPORTED = [
    "def f(x: m) -> m:\n    return REPLACED",
    "def f(x: m) -> m:\n"
    "    from impunity_constants import OTHER as y\n    return y",
    "def f(x: ft):\n    a = [x]\n    y: m = 0\n    y, *_ = a\n    return y",
    "@impunity(ignore_methods=True)\nclass B:\n"
    "    def f(self, x: ft) -> m:\n        return x",
    "def f(x: ft) -> tuple[m, m]:\n    return x, x",
    "def f(x: ft) -> Optional[m]:\n    return x",
    "def f(x: ft):\n    return undecorated(x)",
    "def f(x: ft):\n    return A().method(x)",
    "def f(x: ft):\n    return A(x).k",
    "def f(x: ft, z: m):\n    return z % x",
    "def f(x: ft, z: m):\n    return z > x",
    "def f(x: ft, z: m) -> m:\n    return x if z else z",
    "def f(x: ft, z: m):\n    return np.maximum(0 * z, x)",
    "def f(x: ft, z: m):\n    return np.abs(z + x)",
    "def f(x: deg):\n    return np.sin(x)",
    "def f(x: ft, z: ft) -> m:\n    return np.sqrt(x * z)",
    "def f(x: ft):\n    y: list[m] = [x]\n    return y[0]",
    "def f(x: ft):\n    a = A()\n    a.h = x\n    return a.h",
    "def f(x: ft):\n    def n(h: m):\n        return h\n    return n(x)",
    "def f(a: degC, b: degC):\n    return a + b",
]

EXPRESSIONS = [
    "x + z",
    "z - x",
    "x * 2 + z",
    "2 * (z - x) + x",
    "-x + z",
    "x / z * z",
    "z * (x / z)",
    "(x * z) ** 0.5",
    "(x * z + z * z) ** (1 / 2)",
    "g(x) + x",
    "x - g(z + x)",
    "np.abs(z) + x",
    "np.sqrt(x * z)",
    "np.sqrt(x * x + z * z)",
    "np.hypot(x, z)",
    "(z if z else z) + x",
    "1 / (1 / x + 1 / z)",
    "x % z",
    "x ** 2 / z",
]
FORMS = [
    "def f(x: {a}, z: {b}) -> {c}:\n    return {e}",
    "def f(x: {a}, z: {b}) -> {c}:\n    y = {e}\n    return y",
    "def f(x: {a}, z: {b}):\n    y: {c} = {e}\n    return y",
    "def f(x: {a}, z: {b}) -> {c}:\n    y = x\n    y = {e}\n    return y",
    "def f(x: {a}, z: {b}):\n    y: {c} = 0\n    y += {e}\n    return y",
]
METERS = {"m": 1.0, "ft": FT, "km": 1000.0}
UNITS = [
    ("ft", "m", "m"),
    ("ft", "m", "km"),
    ("m", "ft", "ft"),
    ("ft", "ft", "m"),
]


def write(source: str) -> str:
    """Complete source code of a program"""
    if "class B:" in source:
        return HEADER.removesuffix("@impunity\n") + source + "\n\n\nf = B().f\n"
    if not source.startswith("def f(self"):
        return HEADER + source + "\n"
    header, _ = HEADER.rsplit("@impunity\n", 1)
    method = "    @impunity\n" + "".join(
        f"    {line}\n" for line in source.splitlines()
    )
    # a method of A
    end = "        return h\n\n\n"
    assert header.endswith(end)
    return header.rstrip("\n") + "\n\n" + method + "\n\nf = A().f\n"


def run(source: str, *args: float) -> Any:
    names: dict[str, Any] = {}
    with tempfile.TemporaryDirectory() as folder:
        name = f"program_{os.path.basename(folder)}"
        path = Path(folder) / f"{name}.py"
        path.write_text(write(source), encoding="utf-8")
        constants = Path(folder) / "impunity_constants.py"
        constants.write_text(CONSTANTS, encoding="utf-8")
        sys.path.insert(0, folder)
        try:
            names = vars(__import__(name))
        finally:
            sys.path.remove(folder)
    result = names["f"](*args)
    return asyncio.run(result) if asyncio.iscoroutine(result) else result


def check(sources: list[str]) -> list[list[str]]:
    """Errors and values with an unknown unit in each program"""
    with tempfile.TemporaryDirectory() as folder:
        constants = Path(folder) / "impunity_constants.py"
        constants.write_text(CONSTANTS, encoding="utf-8")
        for i, source in enumerate(sources):
            path = Path(folder) / f"{i}.py"
            path.write_text(write(source), encoding="utf-8")
        process = subprocess.run(
            [CHECKER, "--strict", "--color", "never", "."],
            cwd=folder,
            capture_output=True,
            encoding="utf-8",
        )
    assert process.returncode in (0, 1), process.stderr
    found: list[list[str]] = [[] for _ in sources]
    for line in process.stdout.splitlines():
        path_name, *_, severity, message = line.split(":", 4)
        if severity.strip() != "warning":
            found[int(Path(path_name).stem)].append(message)
    return found


@unittest.skipUnless(CHECKER.exists(), "the checker is not compiled")
class Comparison(unittest.TestCase):
    def test_converted(self) -> None:
        reports = check([source for source, _ in CONVERTED])
        for (source, expected), report in zip(CONVERTED, reports, strict=True):
            with self.subTest(source):
                self.assertEqual(report, [])
                args = 2 if " z: " in source or " b: " in source else 1
                result = run(source, *[1.0] * args)
                np.testing.assert_allclose(result, expected, atol=1e-9)

    def test_reported(self) -> None:
        for source, report in zip(REPORTED, check(REPORTED), strict=True):
            with self.subTest(source):
                self.assertNotEqual(report, [])

    def test_accepted_programs_are_right(self) -> None:
        programs = []
        for expression, form, (a, b, c) in itertools.product(
            EXPRESSIONS, FORMS, UNITS
        ):
            source = form.format(a=a, b=b, c=c, e=expression)
            names = {"np": np, "g": lambda h: h}
            values = {"x": 2 * METERS[a], "z": 3 * METERS[b]}
            expected = eval(expression, names, values) / METERS[c]
            programs.append((source, expected))

        accepted = 0
        reports = check([source for source, _ in programs])
        for (source, expected), report in zip(programs, reports, strict=True):
            if report:
                continue
            accepted += 1
            with self.subTest(source):
                self.assertAlmostEqual(run(source, 2.0, 3.0), expected)
        # the checker does not reject everything
        self.assertGreater(accepted, len(programs) / 2)


if __name__ == "__main__":
    unittest.main()
