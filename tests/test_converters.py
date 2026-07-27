from __future__ import annotations

import unittest

import pint

from impunity import convert, convert_value, get_conversion


class Converters(unittest.TestCase):
    def test_identity(self) -> None:
        conversion = get_conversion("m", "m")
        self.assertTrue(conversion.is_identity)
        self.assertEqual(conversion.apply(12), 12)

    def test_linear_conversion(self) -> None:
        self.assertAlmostEqual(convert(1000, "ft", "m"), 304.8, delta=1e-12)
        self.assertAlmostEqual(
            convert_value(1000, "m", "ft"),
            3280.839895013123,
            delta=1e-9,
        )

    def test_affine_temperature_conversion(self) -> None:
        self.assertAlmostEqual(convert(0, "degC", "K"), 273.15, delta=1e-12)
        self.assertAlmostEqual(convert(100, "degC", "degF"), 212, delta=1e-12)
        self.assertAlmostEqual(convert(32, "degF", "degC"), 0, delta=1e-12)

    def test_sequence_like_value(self) -> None:
        class Vector(list):
            def __mul__(self, scale: float):  # type: ignore[no-untyped-def]
                return Vector(x * scale for x in self)

            def __add__(self, offset: float):  # type: ignore[no-untyped-def]
                return Vector(x + offset for x in self)

        converted = convert(Vector([0, 100]), "degC", "K")
        self.assertEqual(list(converted), [273.15, 373.15])

    def test_incompatible_units_raise(self) -> None:
        with self.assertRaises(pint.DimensionalityError):
            convert(1, "m", "s")

    def test_none_only_matches_none(self) -> None:
        self.assertEqual(convert(1, None, None), 1)
        with self.assertRaises(pint.DimensionalityError):
            convert(1, None, "m")


if __name__ == "__main__":
    unittest.main()
