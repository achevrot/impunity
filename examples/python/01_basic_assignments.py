from __future__ import annotations

from typing import Annotated

Meter = Annotated[float, "m"]
Foot = Annotated[float, "ft"]
Second = Annotated[float, "s"]
Kelvin = Annotated[float, "K"]
MeterPerFoot = Annotated[float, "m/ft"]

FT_TO_M: MeterPerFoot = 0.3048


def ok_assignments() -> None:
    altitude_m: Meter = 1000.0  # impunity: ok
    elapsed: Second = 30.0  # impunity: ok
    temperature: Kelvin = 288.15  # impunity: ok
    copied: Meter = altitude_m  # impunity: ok
    assert altitude_m == copied
    assert elapsed > 0
    assert temperature > 0


def convertible_assignment() -> None:
    altitude_ft: Foot = 3280.84
    altitude_m_bad: Meter = altitude_ft  # impunity: error explicit conversion required ft -> m
    altitude_m: Meter = FT_TO_M * altitude_ft  # impunity: ok explicit conversion factor
    assert abs(altitude_m - 1000.0) < 1e-2
    assert altitude_m_bad > 0


def incompatible_assignment() -> None:
    elapsed: Second = 10.0
    altitude: Meter = elapsed  # impunity: error expected m got s
    assert altitude == elapsed  # impunity: error expected m got s


if __name__ == "__main__":
    ok_assignments()
    convertible_assignment()
    incompatible_assignment()
