from __future__ import annotations

from typing import Annotated, Any

Meter = Annotated[float, "m"]
Second = Annotated[float, "s"]


def dynamic_eval(expr: str) -> Any:
    return eval(expr)  # impunity: ok no unit is expected


def monkey_patch(obj: Any) -> None:
    obj.altitude = 1000.0  # impunity: ok no unit is expected


def dynamic_getattr(obj: Any, name: str) -> Meter:
    value: Meter = getattr(obj, name)  # impunity: unchecked call to `getattr`
    return value


def unknown_decorator(fn):
    def wrapper(*args, **kwargs):
        return fn(*args, **kwargs)

    return wrapper


@unknown_decorator
def decorated(distance: Meter, duration: Second) -> Annotated[float, "m/s"]:
    return distance / duration  # impunity: ok


if __name__ == "__main__":
    assert dynamic_eval("1 + 1") == 2
    assert decorated(10.0, 2.0) == 5.0
