from __future__ import annotations

from typing import Annotated

Meter = Annotated[float, "m"]
Second = Annotated[float, "s"]


def lists() -> None:
    distances: list[Meter] = [1.0, 2.0, 3.0]  # impunity: ok homogeneous list
    durations: list[Second] = [1.0, 2.0, 3.0]
    first: Meter = distances[0]  # impunity: ok subscript preserves element unit
    bad: Meter = durations[0]  # impunity: error expected m got s
    assert first == 1.0
    assert bad == 1.0


def tuples() -> None:
    pair: tuple[Meter, Second] = (10.0, 2.0)
    distance, duration = pair  # impunity: ok heterogeneous tuple unpacking
    speed: Annotated[float, "m/s"] = distance / duration
    assert speed == 5.0


def dicts() -> None:
    altitudes: dict[str, Meter] = {"a": 10.0, "b": 20.0}
    x: Meter = altitudes["a"]  # impunity: ok
    assert x == 10.0


def comprehensions() -> None:
    raw = [1.0, 2.0, 3.0]
    distances: list[Meter] = [x for x in raw]  # impunity: ok annotation gives element unit
    doubled: list[Meter] = [d * 2 for d in distances]  # impunity: ok
    bad: list[Second] = [d for d in distances]  # impunity: error expected s got m
    assert doubled == [2.0, 4.0, 6.0]
    assert bad == distances  # impunity: error expected s got m


if __name__ == "__main__":
    lists()
    tuples()
    dicts()
    comprehensions()
