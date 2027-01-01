from __future__ import annotations

from typing import Annotated

Meter = Annotated[float, "m"]
Foot = Annotated[float, "ft"]
Second = Annotated[float, "s"]
MeterPerFoot = Annotated[float, "m/ft"]
SecondPerMinute = Annotated[float, "s/min"]

FT_TO_M: MeterPerFoot = 0.3048
MIN_TO_S: SecondPerMinute = 60.0


def conversion_factor_examples() -> None:
    altitude_ft: Foot = 1000.0
    duration_min: Annotated[float, "min"] = 2.0

    altitude_m: Meter = FT_TO_M * altitude_ft  # impunity: ok explicit conversion factor
    duration_s: Second = MIN_TO_S * duration_min  # impunity: ok explicit conversion factor
    bad_altitude_m: Meter = altitude_ft  # impunity: error explicit conversion required ft -> m

    assert abs(altitude_m - 304.8) < 1e-12
    assert duration_s == 120.0
    assert bad_altitude_m == altitude_ft  # impunity: error explicit conversion required ft -> m


if __name__ == "__main__":
    conversion_factor_examples()
