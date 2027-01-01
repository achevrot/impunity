# No `from __future__ import annotations` here: string annotations must be
# understood as units even when they are not stringified a second time.
import unittest
from typing import Any, Optional

from typing_extensions import Annotated

from impunity import impunity

meter = Annotated[Any, "m"]
foot = Annotated[Any, "ft"]
second = Annotated[Any, "s"]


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


if __name__ == "__main__":
    unittest.main()
