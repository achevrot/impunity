from __future__ import annotations

from typing import Annotated

Meter = Annotated[float, "m"]
Second = Annotated[float, "s"]
Kelvin = Annotated[float, "K"]


def arithmetic() -> None:
    x: Meter = 100.0
    y: Meter = 25.0
    t: Second = 5.0
    temp: Kelvin = 2.0

    total: Meter = x + y  # impunity: ok
    diff: Meter = x - y  # impunity: ok
    speed: Annotated[float, "m/s"] = x / t  # impunity: ok
    area: Annotated[float, "m^2"] = x * y  # impunity: ok
    root: Meter = area ** 0.5  # impunity: ok rational exponent

    impossible = x + t  # impunity: error incompatible add m and s
    bad_power = x ** temp  # impunity: error exponent must be dimensionless

    assert total > diff
    assert speed > 0
    assert area > 0
    assert root > 0
    assert impossible > 0
    assert bad_power > 0


if __name__ == "__main__":
    arithmetic()
