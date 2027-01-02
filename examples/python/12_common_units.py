from __future__ import annotations

from typing import Annotated

from impunity import convert


def common_unit_examples() -> None:
    distance: Annotated[float, "km"] = 1.0
    distance_m: Annotated[float, "m"] = convert(distance, "km", "m")
    speed: Annotated[float, "mph"] = 60.0
    speed_si: Annotated[float, "m/s"] = convert(speed, "mph", "m/s")
    pressure: Annotated[float, "psi"] = 14.6959
    pressure_si: Annotated[float, "Pa"] = convert(pressure, "psi", "Pa")

    assert abs(distance_m - 1000.0) < 1e-12
    assert abs(speed_si - 26.8224) < 1e-12
    assert abs(pressure_si - 101324.663634) < 1e-3


if __name__ == "__main__":
    common_unit_examples()
