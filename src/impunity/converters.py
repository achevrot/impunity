from __future__ import annotations

from dataclasses import dataclass
from functools import lru_cache
from math import isclose
from typing import Any, Optional

import pint
from pint import UnitRegistry


@dataclass(frozen=True)
class Conversion:
    """A reusable conversion between two compatible units.

    The conversion is represented as an affine transform:

    ``target_value = source_value * scale + offset``

    This covers ordinary linear units such as feet/metres and affine
    temperature conversions such as Celsius/Fahrenheit/Kelvin.
    """

    source_unit: str
    target_unit: str
    scale: float
    offset: float = 0.0

    def apply(self, value: Any) -> Any:
        """Convert ``value`` from ``source_unit`` to ``target_unit``."""

        converted = value * self.scale
        if self.offset != 0:
            converted = converted + self.offset
        return converted

    @property
    def is_identity(self) -> bool:
        return self.scale == 1 and self.offset == 0


def get_conversion(
    source_unit: Optional[str],
    target_unit: Optional[str],
    *,
    registry: Optional[UnitRegistry] = None,
) -> Conversion:
    """Return a reusable conversion from ``source_unit`` to ``target_unit``.

    ``None`` is treated as dimensionless/unknown only when both sides are
    ``None``. In all other cases, Pint will raise for incompatible units.

    The default registry is the application registry of Pint. Conversions are
    computed once for each pair of units and each registry.

    Logarithmic units, e.g. from dBm to mW, raise a ``ValueError``: there is no
    such scale and offset, but ``convert`` works.
    """

    if registry is None:
        # the registry itself: the user may replace it
        registry = pint.get_application_registry().get()
    conversion = _get_conversion(source_unit, target_unit, registry)
    if conversion is None:
        raise ValueError(
            f"the conversion from {source_unit} to {target_unit} is not linear"
        )
    return conversion


def is_linear(
    source_unit: str, target_unit: str, registry: UnitRegistry
) -> bool:
    """Is it a scale and an offset? It is not the case from dBm to mW."""
    # not with 0, which has no logarithm
    one, two, four = (
        float(registry.Quantity(x, source_unit).to(target_unit).magnitude)
        for x in (1.0, 2.0, 4.0)
    )
    return isclose(four - two, 2 * (two - one), rel_tol=1e-6)


@lru_cache(maxsize=1024)
def _get_conversion(
    source_unit: Optional[str],
    target_unit: Optional[str],
    registry: UnitRegistry,
) -> Optional[Conversion]:
    """The conversion, or None if it is not linear"""
    if source_unit == target_unit:
        unit = source_unit or "dimensionless"
        return Conversion(unit, unit, 1.0, 0.0)

    if source_unit is None or target_unit is None:
        raise pint.DimensionalityError(source_unit, target_unit)

    source = registry.Unit(source_unit)
    target = registry.Unit(target_unit)

    if not source.is_compatible_with(target):
        raise pint.DimensionalityError(source_unit, target_unit)

    if not is_linear(source_unit, target_unit, registry):
        return None

    quantity = registry.Quantity
    zero = quantity(0, source_unit).to(target_unit).magnitude
    one = quantity(1, source_unit).to(target_unit).magnitude

    scale = one - zero
    offset = zero
    return Conversion(source_unit, target_unit, float(scale), float(offset))


def convert_value(
    value: Any,
    source_unit: Optional[str],
    target_unit: Optional[str],
    *,
    registry: Optional[UnitRegistry] = None,
) -> Any:
    """Convert ``value`` from ``source_unit`` to ``target_unit``.

    This helper is intended for codebases that use the future analyzer without
    AST rewriting. The analyzer can prove that an explicit conversion is needed;
    user code can then call this function directly.

    Logarithmic units such as dBm are converted by Pint itself.
    """

    if registry is None:
        registry = pint.get_application_registry().get()
    conversion = _get_conversion(source_unit, target_unit, registry)
    if conversion is None:
        quantity = registry.Quantity(value, source_unit)
        return quantity.to(target_unit).magnitude
    return conversion.apply(value)


# Short alias for user code.  This keeps explicit conversions readable:
# ``alt_m = convert(alt_ft, "ft", "m")``.
convert = convert_value
