"""Units of the variables imported with `from module import name` (issue 64)

The modules themselves must not be imported here: the names were only found if
their module was there too.
"""

import unittest
from typing import Annotated, Any

from impunity import impunity

from .sample_package import REEXPORTED
from .sample_package.star import *  # noqa: F403
from .sample_package.units import (
    HEIGHT,
    REPLACED,
    TEXT,
    THERMAL_VOLTAGE,
    WITHOUT_UNIT,
)
from .sample_package.units import HEIGHT as RENAMED

meter = Annotated[Any, "m"]

REPLACED = 1.5  # noqa: F811


class Imports(unittest.TestCase):
    def test_imported_names(self) -> None:
        @impunity
        def f() -> Any:
            a: meter = HEIGHT
            b: meter = TEXT
            c: meter = RENAMED
            d: meter = REEXPORTED
            e: meter = STAR  # noqa: F405
            return a, b, c, d, e

        expected = [1000.5, 2000.5, 1000.5, 1000.5, 5000.5]
        for value, feet in zip(f(), expected, strict=True):
            self.assertAlmostEqual(value, feet * 0.3048)

    def test_without_unit(self) -> None:
        @impunity
        def f() -> Any:
            a: meter = REPLACED
            b: meter = WITHOUT_UNIT
            return a, b

        self.assertEqual(f(), (1.5, 4000.5))

    def test_sum(self) -> None:
        @impunity
        def f(x: meter) -> meter:
            return x + HEIGHT

        self.assertAlmostEqual(f(1), 1 + 1000.5 * 0.3048)

    def test_local_names(self) -> None:
        @impunity
        def f(HEIGHT: Any) -> meter:
            return HEIGHT

        self.assertEqual(f(1), 1)

    def test_product(self) -> None:
        with self.assertNoLogs("impunity.visitor", level="WARNING"):

            @impunity
            def f(
                mobility: Annotated[Any, "m^2/V/s"],
            ) -> Annotated[Any, "m^2/s"]:
                res: Annotated[Any, "m^2/s"] = mobility * THERMAL_VOLTAGE
                return res

        self.assertAlmostEqual(f(2), 0.05)


if __name__ == "__main__":
    unittest.main()
