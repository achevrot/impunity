"""Variables with a unit, imported by test_imports.py"""

from typing import Annotated, Any

HEIGHT: Annotated[Any, "ft"] = 1000.5
TEXT: "ft" = 2000.5  # type: ignore  # noqa: F821
REPLACED: Annotated[Any, "ft"] = 3000.5
WITHOUT_UNIT = 4000.5
THERMAL_VOLTAGE: Annotated[Any, "V"] = 0.025
