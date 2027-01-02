from __future__ import annotations

from typing import Annotated

Meter = Annotated[float, "m"]
Second = Annotated[float, "s"]


def branch_ok(flag: bool) -> Meter:
    if flag:
        x: Meter = 10.0
    else:
        x: Meter = 20.0
    return x  # impunity: ok merged branch unit is m


def branch_error(flag: bool):
    if flag:
        value: Meter = 10.0
    else:
        value: Second = 20.0
    return value  # impunity: error branch merge m vs s


def loop_conservative(values: list[float]) -> Meter:
    total: Meter = 0.0
    for raw in values:
        step: Meter = raw  # impunity: unchecked assumed in m
        total += step  # impunity: ok AugAssign m += m
    return total


def while_loop(limit: int) -> Meter:
    total: Meter = 0.0
    i = 0
    while i < limit:
        total += 1.0  # impunity: ok numeric literal in annotated context
        i += 1
    return total


if __name__ == "__main__":
    assert branch_ok(True) == 10.0
    assert branch_error(False) == 20.0
    assert loop_conservative([1, 2, 3]) == 6.0
    assert while_loop(3) == 3.0
