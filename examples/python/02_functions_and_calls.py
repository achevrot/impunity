from __future__ import annotations

from typing import Annotated

Meter = Annotated[float, "m"]
Foot = Annotated[float, "ft"]
Second = Annotated[float, "s"]
MeterPerSecond = Annotated[float, "m/s"]
FootPerMinute = Annotated[float, "ft/min"]
SecondPerMinute = Annotated[float, "s/min"]

S_PER_MIN: SecondPerMinute = 60.0


def speed(distance: Meter, duration: Second) -> MeterPerSecond:
    return distance / duration  # impunity: ok


def climb(distance: Foot, duration: Second) -> Annotated[float, "ft/s"]:
    return distance / duration  # impunity: ok


def climb_inferred(distance: Foot, duration: Second) -> float:
    return distance / duration  # impunity: ok inferred return unit ft/s


def calls() -> None:
    d_m: Meter = 1000.0
    d_ft: Foot = 3280.84
    t: Second = 100.0

    v1: MeterPerSecond = speed(d_m, t)  # impunity: ok
    v2: MeterPerSecond = speed(d_ft, t)  # impunity: error explicit conversion required ft -> m
    v3: Annotated[float, "ft/s"] = climb(d_ft, t)  # impunity: ok
    v4: Annotated[float, "ft/s"] = climb_inferred(d_ft, t)  # impunity: ok inferred callee unit
    v5: FootPerMinute = climb_inferred(d_ft, t)  # impunity: error explicit conversion required ft/s -> ft/min
    v6: FootPerMinute = climb_inferred(d_ft, t) * S_PER_MIN  # impunity: ok explicit conversion factor
    bad = speed(t, d_m)  # impunity: error expected m got s

    assert v1 > 0 and v2 > 0 and v3 > 0 and v4 > 0 and v5 > 0 and v6 > 0 and bad > 0


if __name__ == "__main__":
    calls()
