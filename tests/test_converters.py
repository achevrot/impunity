from __future__ import annotations

import unittest
from unittest import mock

import pint

import numpy as np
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

    def test_conversions_are_computed_once(self) -> None:
        convert(1, "ft", "m")
        registry = pint.get_application_registry().get()
        with mock.patch.object(
            registry, "Quantity", side_effect=AssertionError("computed again")
        ):
            self.assertAlmostEqual(convert(2, "ft", "m"), 0.6096)
            self.assertIs(get_conversion("ft", "m"), get_conversion("ft", "m"))

    def test_errors_are_not_cached(self) -> None:
        registry = pint.UnitRegistry()
        with self.assertRaises(pint.UndefinedUnitError):
            convert(1, "impunity_stride", "m", registry=registry)
        registry.define("impunity_stride = 1.5 * meter")
        self.assertEqual(
            convert(2, "impunity_stride", "m", registry=registry), 3
        )

    def test_registries_are_not_mixed_up(self) -> None:
        first, second = pint.UnitRegistry(), pint.UnitRegistry()
        first.define("impunity_pace = 1 * meter")
        second.define("impunity_pace = 2 * meter")
        for registry, expected in ((first, 1), (second, 2), (first, 1)):
            self.assertEqual(
                convert(1, "impunity_pace", "m", registry=registry), expected
            )

        # the one chosen by the user
        default = pint.get_application_registry().get()
        try:
            for registry, expected in ((first, 1), (second, 2)):
                pint.set_application_registry(registry)
                self.assertEqual(convert(1, "impunity_pace", "m"), expected)
        finally:
            pint.set_application_registry(default)

    def test_logarithmic_units(self) -> None:
        for value, source, target, expected in (
            (10, "dBm", "mW", 10),
            (30, "dBm", "W", 1),
            (1, "W", "dBm", 30),
            (10, "dBW", "dBm", 40),
            (3, "dB", "dimensionless", 1.9952623),
            (2, "dimensionless", "dB", 3.0103),
            (1, "Np", "dB", 8.6858896),
        ):
            with self.subTest(f"{source} -> {target}"):
                self.assertAlmostEqual(
                    convert(value, source, target), expected, places=5
                )
        array = convert(np.array([0.0, 10.0, 20.0]), "dBm", "mW")
        np.testing.assert_allclose(array, [1, 10, 100])

        self.assertAlmostEqual(get_conversion("dBW", "dBm").offset, 30)
        with self.assertRaisesRegex(ValueError, "not linear"):
            get_conversion("dBm", "mW")


if __name__ == "__main__":
    unittest.main()
