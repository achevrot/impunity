from __future__ import annotations

from dataclasses import dataclass
from typing import Annotated

Meter = Annotated[float, "m"]
Second = Annotated[float, "s"]
MeterPerSecond = Annotated[float, "m/s"]


@dataclass
class Position:
    x: Meter
    y: Meter

    def norm1(self) -> Meter:
        return self.x + self.y  # impunity: ok


class Vehicle:
    altitude: Meter

    def __init__(self, altitude: Meter) -> None:
        self.altitude = altitude  # impunity: ok

    def climb(self, delta: Meter) -> None:
        self.altitude += delta  # impunity: ok

    def climb_bad(self, delta: Second) -> None:
        self.altitude += delta  # impunity: error expected m got s

    def vertical_speed(self, duration: Second) -> MeterPerSecond:
        return self.altitude / duration  # impunity: ok


def use_classes() -> None:
    p = Position(10.0, 20.0)
    assert p.norm1() == 30.0
    v = Vehicle(1000.0)
    v.climb(100.0)
    assert v.vertical_speed(10.0) == 110.0
    v.climb_bad(1.0)


if __name__ == "__main__":
    use_classes()
