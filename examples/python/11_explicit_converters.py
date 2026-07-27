from __future__ import annotations

from typing import Annotated

from impunity import convert

Meter = Annotated[float, "m"]
Foot = Annotated[float, "ft"]
Second = Annotated[float, "s"]
MeterPerSecond = Annotated[float, "m/s"]


def speed_without_rewrite(distance_ft: Foot, duration: Second) -> MeterPerSecond:
    # The future analyzer should accept this because the conversion is explicit.
    distance_m: Meter = convert(distance_ft, "ft", "m")  # impunity: ok explicit conversion
    return distance_m / duration


def temperature_without_rewrite(temp_c: Annotated[float, "degC"]) -> Annotated[float, "K"]:
    return convert(temp_c, "degC", "K")  # impunity: ok explicit affine conversion


if __name__ == "__main__":
    assert abs(speed_without_rewrite(1000.0, 100.0) - 3.048) < 1e-12
    assert abs(temperature_without_rewrite(0.0) - 273.15) < 1e-12
