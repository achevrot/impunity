# No `from __future__ import annotations` here: string annotations must be
# understood as units even when they are not stringified a second time.
import asyncio
import os
import subprocess
import sys
import tempfile
import unittest
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Optional

import pint
from typing_extensions import Annotated

from impunity import impunity

meter = Annotated[Any, "m"]
foot = Annotated[Any, "ft"]
second = Annotated[Any, "s"]

celsius = Annotated[Any, "degC"]
fahrenheit = Annotated[Any, "degF"]
kelvin = Annotated[Any, "K"]

dbm = Annotated[Any, "dBm"]
dbw = Annotated[Any, "dBW"]
decibel = Annotated[Any, "dB"]
neper = Annotated[Any, "Np"]
milliwatt = Annotated[Any, "mW"]
ratio = Annotated[Any, "dimensionless"]

ALTITUDE: meter = 304.8


class WithMethod:
    def method(self, x: Any) -> Any:
        return x


GLOBAL_OBJECT = WithMethod()


@impunity
def identity(d: meter) -> meter:
    return d


@impunity
def string_speed(distance: "m", time: "s") -> "m/s":  # type: ignore  # noqa: F821
    return distance / time


@impunity
def no_return_unit(label, d: meter, *, offset: meter = 0):  # type: ignore
    return d + offset


@impunity
def forward_reference(d: "NotImportedAtRuntime") -> "NotImportedAtRuntime":  # type: ignore  # noqa: F821
    return d


class Regressions(unittest.TestCase):
    def test_keyword_argument(self) -> None:
        @impunity
        def f() -> meter:
            a: foot = 1000
            return identity(d=a)

        self.assertAlmostEqual(f(), 304.8)

    def test_calls_in_other_expressions(self) -> None:
        @impunity
        def f() -> Any:
            a: foot = 1000
            x = [identity(d=a)][0]
            y = identity(a) < 400
            z = (lambda: identity)()(a)
            return x, y, z

        x, y, z = f()
        self.assertAlmostEqual(x, 304.8)
        self.assertTrue(y)
        self.assertEqual(z, 1000)  # not static: left as is

    def test_nested_calls_convert_once(self) -> None:
        @impunity
        def f() -> meter:
            a: foot = 1000
            return identity(identity(a))

        self.assertAlmostEqual(f(), 304.8)

    def test_partially_annotated_signature(self) -> None:
        @impunity
        def f() -> Any:
            a: foot = 1000
            res = no_return_unit("x", a, offset=a)
            return res

        self.assertAlmostEqual(f(), 609.6)

    def test_starred_arguments(self) -> None:
        @impunity
        def f(*args: Any, **kwargs: Any) -> Any:
            return identity(*args, **kwargs)

        self.assertEqual(f(1), 1)
        self.assertEqual(f(d=1), 1)

    def test_string_annotations(self) -> None:
        @impunity
        def f() -> Any:
            d: foot = 1000
            t: second = 100
            res = string_speed(d, t)
            return res

        self.assertAlmostEqual(f(), 3.048)

    def test_alias_in_signature(self) -> None:
        @impunity
        def f(h: foot) -> meter:
            return h

        self.assertAlmostEqual(f(1000), 304.8)

    def test_forward_reference(self) -> None:
        self.assertEqual(forward_reference(1), 1)

    def test_augmented_assignment(self) -> None:
        @impunity
        def f() -> meter:
            a: meter = 1
            b: foot = 1000
            a += b
            return a

        self.assertAlmostEqual(f(), 305.8)

        with self.assertLogs("impunity.visitor", level="WARNING") as cm:

            @impunity
            def g() -> meter:
                a: meter = 1
                t: second = 2
                a += t
                return a

        self.assertIn("incompatible unit s", cm.output[0])

        with self.assertLogs("impunity.visitor", level="WARNING"):

            @impunity
            def h() -> meter:
                a: meter = 1
                t: second = 2
                a *= t
                return a

    def test_division_precedence(self) -> None:
        with self.assertNoLogs("impunity.visitor", level="WARNING"):

            @impunity
            def f(
                d: meter, t: second, k: Annotated[Any, "kg"]
            ) -> Annotated[Any, "m/(s*kg)"]:
                return d / (t * k)

            @impunity
            def g(t: second) -> Annotated[Any, "Hz"]:
                return 1 / t

    def test_other_generic_annotations(self) -> None:
        @impunity
        def f(x: list[foot], y: Optional[foot] = None) -> list[foot]:
            z: dict[str, "m"] = {}  # type: ignore  # noqa: F821
            z["a"] = x[0]
            return x

        self.assertEqual(f([1]), [1])

    def test_string_annotation_without_unit(self) -> None:
        @impunity
        def f(h: foot) -> Any:
            x: "np.ndarray" = h  # type: ignore  # noqa: F821
            return x

        self.assertEqual(f(1), 1)

    def test_all_kinds_of_parameters(self) -> None:
        @impunity
        def f(a: foot, /, b: foot, *, c: foot) -> meter:
            return a + b + c

        self.assertAlmostEqual(f(1000, 1000, c=1000), 3 * 304.8)

    def test_variables_of_other_functions(self) -> None:
        @impunity
        def f(h: foot) -> Any:
            def g() -> Any:
                x: meter = 1
                return x

            x = h
            return x, g()

        self.assertEqual(f(1000), (1000, 1))

        @impunity
        class A:
            def f(self) -> Any:
                x: meter = 1
                return x

            def g(self, h: foot) -> Any:
                x = h
                return x

        self.assertEqual(A().g(1000), 1000)

    def test_parameter_hides_global(self) -> None:
        @impunity
        def f(ALTITUDE) -> foot:  # type: ignore
            return ALTITUDE

        self.assertEqual(f(1), 1)

        @impunity
        def g() -> foot:
            return ALTITUDE

        self.assertAlmostEqual(g(), 1000)

    def test_functions_with_the_same_name(self) -> None:
        class A:
            @impunity
            def identity(self, d: foot) -> foot:
                return d

        @impunity
        def f() -> Any:
            def identity(d: Any) -> Any:
                return d

            return identity(1)

        @impunity
        def g(h: foot) -> meter:
            return identity(h)

        self.assertAlmostEqual(g(1000), 304.8)
        self.assertEqual(A().identity(1000), 1000)

    def test_nested_return(self) -> None:
        @impunity
        def f(h: foot) -> Any:
            def g() -> meter:
                return h

            return g()

        self.assertAlmostEqual(f(1000), 304.8)

    def test_methods_of_class(self) -> None:
        @impunity
        class A:
            @property
            def p(self) -> meter:
                h: foot = 1000
                return h

            @staticmethod
            def s(h: foot) -> meter:
                return h

            @classmethod
            def c(cls, h: foot) -> meter:
                return h

        self.assertAlmostEqual(A().p, 304.8)
        self.assertAlmostEqual(A.s(1000), 304.8)
        self.assertAlmostEqual(A.c(1000), 304.8)

    def test_method_of_global_object(self) -> None:
        @impunity
        def f(h: foot) -> Any:
            return GLOBAL_OBJECT.method(h)

        self.assertEqual(f(1), 1)

    def test_attributes_in_method(self) -> None:
        class A:
            def __init__(self, k: meter) -> None:
                self.h: meter = 1
                self.k = k

            @impunity
            def add(self, h: foot) -> meter:
                return self.h + h

            @impunity
            def add_inferred(self, h: foot) -> meter:
                return self.k + h

            @impunity
            def convert(self) -> foot:
                return self.h

            @impunity
            def assign(self, h: foot) -> Any:
                self.h = h
                return self.h

            @impunity
            def annotate(self, h: foot) -> Any:
                self.h: meter = h
                return self.h

            @impunity
            def augment(self, h: foot) -> Any:
                self.h += h
                return self.h

        self.assertAlmostEqual(A(1).add(1000), 305.8)
        self.assertAlmostEqual(A(1).add_inferred(1000), 305.8)
        self.assertAlmostEqual(A(1).convert(), 1 / 0.3048)
        self.assertAlmostEqual(A(1).assign(1000), 304.8)
        self.assertAlmostEqual(A(1).annotate(1000), 304.8)
        self.assertAlmostEqual(A(1).augment(1000), 305.8)

    def test_attributes_in_class(self) -> None:
        @impunity
        @dataclass
        class A:
            h: meter

            def add(self, h: foot) -> meter:
                return self.h + h

            def assign(self, h: foot) -> Any:
                self.h = h
                return self.h

        self.assertAlmostEqual(A(1).add(1000), 305.8)
        self.assertAlmostEqual(A(1).assign(1000), 304.8)

    def test_attribute_of_other_object(self) -> None:
        @impunity
        def f(x: Any, real: foot) -> Any:
            y: meter = x.real  # nothing to do with the parameter
            return y

        self.assertEqual(f(1, 1), 1)

    def test_attribute_without_unit(self) -> None:
        with self.assertLogs("impunity.visitor", level="WARNING") as cm:

            class A:
                @impunity
                def f(self, h: foot) -> meter:
                    return self.unknown + h

        self.assertIn("self.unknown is unknown, assumed in ft", cm.output[0])

    def test_temperatures(self) -> None:
        @impunity
        def minus(a: celsius, b: celsius) -> kelvin:
            return a - b

        @impunity
        def minus_mixed(a: celsius, b: fahrenheit) -> kelvin:
            return a - b

        @impunity
        def plus(a: celsius, b: kelvin) -> kelvin:
            return a + b

        @impunity
        def absolute(a: kelvin, b: celsius) -> kelvin:
            return a - b

        @impunity
        def delta(a: Annotated[Any, "delta_degC"], b: celsius) -> celsius:
            return a + b

        @impunity
        def augmented(a: celsius, b: kelvin) -> celsius:
            a += b
            return a

        self.assertAlmostEqual(minus(20, 15), 5)
        self.assertAlmostEqual(minus_mixed(20, 50), 10)
        self.assertAlmostEqual(plus(20, 5), 298.15)
        self.assertAlmostEqual(absolute(300, 20), 6.85)
        self.assertAlmostEqual(delta(5, 20), 25)
        self.assertAlmostEqual(augmented(20, 5), 25)

    def test_invalid_temperatures(self) -> None:
        with self.assertLogs("impunity.visitor", level="WARNING") as cm:

            @impunity
            def f(a: celsius, b: celsius) -> Any:
                return a + b

            @impunity
            def g(a: celsius, b: kelvin) -> Any:
                return a / b

            @impunity
            def h(a: celsius, b: celsius) -> Any:
                a -= b
                return a

        self.assertEqual(len(cm.output), 3)
        self.assertEqual(f(1, 2), 3)
        self.assertEqual(g(1, 2), 0.5)

    def test_unary_operators(self) -> None:
        @impunity
        def f(h: foot) -> meter:
            return -h

        self.assertAlmostEqual(f(1000), -304.8)

    def test_async_function(self) -> None:
        @impunity
        async def f(h: foot) -> meter:
            return h

        class A:
            @impunity
            async def f(self, h: foot) -> meter:
                return h

        self.assertAlmostEqual(asyncio.run(f(1000)), 304.8)
        self.assertAlmostEqual(asyncio.run(A().f(1000)), 304.8)

    def test_variables_of_comprehensions(self) -> None:
        @impunity
        def f(h: foot) -> meter:
            _ = [h for h in (1, 2)]
            return h

        @impunity
        def g(h: foot) -> Any:
            return [identity(h) for h, _ in ((1, 2),)]

        @impunity
        def k(h: foot) -> Any:
            return {1: identity(h) for _ in (1, 2)}[1]

        @impunity
        def n(h: foot) -> Any:
            return (lambda h: identity(h))(1)

        @impunity
        def first(h: foot) -> Any:
            return [h for h in (identity(h), 0)]

        self.assertAlmostEqual(f(1000), 304.8)
        self.assertAlmostEqual(first(1000)[0], 304.8)
        self.assertEqual(g(1000), [1])
        self.assertAlmostEqual(k(1000), 304.8)
        self.assertEqual(n(1000), 1)

    def test_ignore_methods(self) -> None:
        @impunity(ignore_methods=True)
        class Ignored:
            height: meter = 1

            def without(self, h: foot) -> meter:
                return h

            @impunity
            def decorated(self, h: foot) -> meter:
                return self.height + h

            @property
            @impunity
            def feet(self) -> foot:
                return self.height

        self.assertEqual(Ignored().without(1000), 1000)
        self.assertAlmostEqual(Ignored().decorated(1000), 305.8)
        self.assertAlmostEqual(Ignored().feet, 1 / 0.3048)

    def test_list_warnings(self) -> None:
        with self.assertLogs("impunity.visitor", level="WARNING") as cm:

            @impunity
            def f(x: meter) -> Any:
                a1: Annotated[list[float], "m"]  # noqa: F842
                a2: Annotated[list[float], "m"] = []
                a3: meter = []
                a4 = [x]
                a5: Annotated[list[float], "m"] = [x]
                return a2, a3, a4, a5

        first = f.__code__.co_firstlineno
        lines = [
            int(line.split(" (in f)")[0].split(":")[-1]) for line in cm.output
        ]
        self.assertEqual(lines, [first + i for i in range(2, 7)])
        self.assertEqual(f(1), ([], [], [1], [1]))

        with self.assertNoLogs("impunity.visitor", level="WARNING"):

            @impunity
            def g() -> Any:
                a = []
                b: list[float] = []
                a = []
                return a, b

        self.assertEqual(g(), ([], []))

    def test_single_registry(self) -> None:
        # in a new process: other tests may build their own registry
        code = """
import gc
import pint
from impunity import impunity

def count():
    return sum(isinstance(x, pint.UnitRegistry) for x in gc.get_objects())

assert count() == 0, "a registry is built by the import"

@impunity
def f(h: "ft") -> "m":
    return h

assert abs(f(1) - 0.3048) < 1e-9
assert count() == 1, "there are several registries"
"""
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "single_registry.py"
            path.write_text(code, encoding="utf-8")
            process = subprocess.run(
                [sys.executable, str(path)],
                capture_output=True,
                text=True,
                env={**os.environ, "PYTHONPATH": os.pathsep.join(sys.path)},
            )
        self.assertEqual(process.returncode, 0, process.stderr)

    def test_units_of_the_application_registry(self) -> None:
        pint.get_application_registry().define("impunity_step = 0.75 * meter")

        @impunity
        def f(d: "impunity_step") -> meter:  # type: ignore  # noqa: F821
            return d

        self.assertEqual(f(2), 1.5)

    def test_logarithmic_units(self) -> None:
        with self.assertNoLogs("impunity.visitor", level="WARNING"):

            @impunity
            def level(power: dbw) -> dbm:
                return power

            @impunity
            def budget(power: dbm, gain: decibel, loss: neper) -> dbm:
                return power + gain - loss

            @impunity
            def reverse(gain: neper, power: dbm) -> dbm:
                return gain + power

            @impunity
            def gains(first: decibel, second: neper) -> decibel:
                return first + second

            @impunity
            def difference(first: dbm, second: dbw) -> decibel:
                return first - second

            @impunity
            def in_place(power: dbm, loss: neper) -> dbm:
                power -= loss
                return power

        neper_in_db = 8.685889638
        self.assertAlmostEqual(level(10), 40)
        self.assertAlmostEqual(budget(10, 3, 1), 13 - neper_in_db)
        self.assertAlmostEqual(reverse(1, 10), 10 + neper_in_db)
        self.assertAlmostEqual(gains(3, 1), 3 + neper_in_db)
        self.assertAlmostEqual(difference(40, 1), 9)
        self.assertAlmostEqual(in_place(10, 1), 10 - neper_in_db)

    def test_logarithmic_units_not_converted(self) -> None:
        def to_linear(power: dbm) -> milliwatt:
            return power

        def to_level(power: milliwatt) -> dbm:
            return power

        def to_ratio(gain: decibel) -> ratio:
            return gain

        def from_ratio(first: milliwatt, second: milliwatt) -> decibel:
            return first / second

        def sum_of_levels(first: dbm, second: dbm) -> Any:
            return first + second

        def mixed(first: milliwatt, second: dbm) -> Any:
            return first + second

        def mixed_in_place(first: milliwatt, second: dbm) -> Any:
            first += second
            return first

        for function, message, expected in (
            (to_linear, "from dBm to mW is not linear", 6),
            (to_level, "from mW to dBm is not linear", 6),
            (to_ratio, "from dB to dimensionless is not linear", 6),
            (from_ratio, "from dimensionless to dB is not linear", 3),
            (sum_of_levels, "Values in dBm and dBm cannot be added", 8),
            (mixed, "Values in mW and dBm cannot be added", 8),
            (mixed_in_place, "Values in mW and dBm cannot be added", 8),
        ):
            with self.subTest(function.__name__):
                with self.assertLogs("impunity.visitor", "WARNING") as cm:
                    impunity(function)
                self.assertEqual(len(cm.output), 1)
                self.assertIn(message, cm.output[0])
                args = [6, 2][: function.__code__.co_argcount]
                self.assertEqual(function(*args), expected)


if __name__ == "__main__":
    unittest.main()
