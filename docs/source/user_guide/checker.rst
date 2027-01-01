Static checker
==============

The decorator converts values when the code runs. The checker is a second,
complementary tool: it reads the code, without running or modifying it, and
finds the mistakes that the decorator cannot fix.

.. contents::
    :local:

Run the checker
---------------

The checker is written in Rust, and is not in the Python package yet. Build it
from the repository:

.. code-block:: bash

    git clone https://github.com/achevrot/impunity
    cd impunity
    cargo build --release

Then run it on files or folders:

.. code-block:: bash

    target/release/impunity path/to/project/src

Useful options:

- ``--strict`` also lists the values with an unknown unit, and fails if there
  are any;
- ``--search-path path/to/other/src`` tells where to find imported packages;
- ``--color never`` removes the colors (``always``, ``auto``).

The exit status is 0 if there are only warnings, 1 if there are errors and 2 if
the arguments are not valid.

Errors and warnings
-------------------

- **error**, in red: the result would be wrong. The units are not compatible, or
  they are but nothing converts the value.
- **warning**, in yellow: the units are different, and ``@impunity`` converts the
  value. The code is right, as long as the decorator is there.
- **unchecked**, in cyan, with ``--strict`` only: the checker does not know the
  unit of a value, and trusts the annotation.

Example: with and without the decorator
---------------------------------------

The same difference between feet and meters is an error or a warning, depending
on the decorator. Meters and seconds are always an error.

.. code-block:: python
    :caption: climb.py

    from typing import Annotated, Any

    from impunity import impunity

    m = Annotated[Any, "m"]
    ft = Annotated[Any, "ft"]
    s = Annotated[Any, "s"]


    def without(height: ft) -> m:
        return height


    @impunity
    def converted(height: ft) -> m:
        return height


    @impunity
    def incompatible(duration: s) -> m:
        return duration

.. code-block:: text

    climb.py:11:12: error: return value: explicit conversion required ft -> m
    climb.py:16:12: warning: return value: implicit conversion ft -> m by @impunity
    climb.py:21:12: error: return value: expected m got s
    1 file(s) checked: 2 error(s), 1 warning(s), 0 value(s) with an unknown unit

Example: what the decorator misses
----------------------------------

The decorator does not convert comparisons, the arguments of NumPy functions,
nor the values taken from lists (see :doc:`examples`). It says nothing, but the
checker does:

.. code-block:: python
    :caption: missed.py

    from typing import Annotated, Any

    import numpy as np

    from impunity import impunity

    m = Annotated[Any, "m"]
    ft = Annotated[Any, "ft"]
    deg = Annotated[Any, "deg"]


    @impunity
    def compared(height: ft, altitude: m) -> Any:
        return height >= altitude


    @impunity
    def compared_in_meters(height: ft, altitude: m) -> Any:
        height_m: m = height
        return height_m >= altitude


    @impunity
    def sine(angle: deg) -> Any:
        return np.sin(angle)


    @impunity
    def from_list(x: m) -> Any:
        values = [x]
        y: ft = 0
        y, *_ = values
        return y

.. code-block:: text

    missed.py:14:12: error: comparison: explicit conversion required m -> ft (not done by @impunity here)
    missed.py:19:19: warning: implicit conversion ft -> m by @impunity
    missed.py:25:19: error: argument of `np.sin`: explicit conversion required deg -> rad (not done by @impunity here)
    missed.py:32:13: error: explicit conversion required m -> ft (not done by @impunity here)
    1 file(s) checked: 3 error(s), 1 warning(s), 0 value(s) with an unknown unit

Assign the value to a variable with the expected unit first, as in
``compared_in_meters``: the error becomes a warning.

Example: imported variables
---------------------------

The checker reads the imported modules too. The decorator converts a variable
imported at the top level, but not in a function:

.. code-block:: python
    :caption: constants.py

    from typing import Annotated, Any

    HEIGHT: Annotated[Any, "ft"] = 1000

.. code-block:: python
    :caption: heights.py

    from typing import Annotated, Any

    from constants import HEIGHT

    from impunity import impunity

    m = Annotated[Any, "m"]


    @impunity
    def top_level() -> m:
        return HEIGHT


    @impunity
    def local_import() -> m:
        from constants import HEIGHT as local

        return local

.. code-block:: text

    heights.py:12:12: warning: return value: implicit conversion ft -> m by @impunity
    heights.py:19:12: error: return value: explicit conversion required ft -> m (not done by @impunity here)
    1 file(s) checked: 1 error(s), 1 warning(s), 0 value(s) with an unknown unit

Example: methods of a class
---------------------------

With ``ignore_methods=True``, only the methods with their own decorator are
converted:

.. code-block:: python
    :caption: aircraft.py

    from typing import Annotated, Any

    from impunity import impunity

    m = Annotated[Any, "m"]
    ft = Annotated[Any, "ft"]


    @impunity(ignore_methods=True)
    class Aircraft:
        altitude: m = 1000

        def ignored(self, height: ft) -> m:
            return self.altitude + height

        @impunity
        def decorated(self, height: ft) -> m:
            return self.altitude + height

.. code-block:: text

    aircraft.py:14:16: error: explicit conversion required ft -> m
    aircraft.py:18:16: warning: implicit conversion ft -> m by @impunity
    1 file(s) checked: 1 error(s), 1 warning(s), 0 value(s) with an unknown unit

Example: unknown units, with ``--strict``
-----------------------------------------

A value without a unit is not an error, but it is never silent:

.. code-block:: python
    :caption: unknown.py

    from typing import Annotated, Any

    import somewhere

    m = Annotated[Any, "m"]


    def altitude() -> m:
        return somewhere.measure()

.. code-block:: text

    unknown.py:9:12: unchecked: return value: unit unknown, assumed in m (call to `somewhere.measure`)
    1 file(s) checked: 0 error(s), 0 warning(s), 1 value(s) with an unknown unit

Without ``--strict``, only the last line is printed, and the exit status is 0.

Without the decorator
---------------------

The checker works alone too. Conversions are then written in the code, either
with ``impunity.convert`` or with a factor which has a unit:

.. code-block:: python
    :caption: explicit.py

    from typing import Annotated

    from impunity import convert

    m = Annotated[float, "m"]
    ft = Annotated[float, "ft"]

    M_PER_FT: Annotated[float, "m/ft"] = 0.3048


    def with_convert(height: ft) -> m:
        return convert(height, "ft", "m")


    def with_factor(height: ft) -> m:
        return height * M_PER_FT

.. code-block:: text

    1 file(s) checked: 0 error(s), 0 warning(s), 0 value(s) with an unknown unit

Ignore a line
-------------

Add the comment ``# impunity: ignore`` at the end of a line to hide its errors
and warnings:

.. code-block:: python
    :caption: ignored.py

    from typing import Annotated

    m = Annotated[float, "m"]
    ft = Annotated[float, "ft"]


    def same_number(height: ft) -> m:
        return height  # impunity: ignore

.. code-block:: text

    1 file(s) checked: 0 error(s), 0 warning(s), 0 value(s) with an unknown unit
