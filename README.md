<img src="./impunity.svg" style="width: 500px; padding-bottom: 2ex"></img>

![tests](https://github.com/achevrot/impunity/actions/workflows/run-tests.yml/badge.svg)
![Code Coverage](https://img.shields.io/codecov/c/github/achevrot/impunity.svg)
![License](https://img.shields.io/pypi/l/impunity.svg)
[![ty](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/astral-sh/ty/main/assets/badge/v0.json)](https://github.com/astral-sh/ty)

**impunity** is a Python library consisting of **a single decorator** function designed to ensure consistency of physical quantities. Compared to other libraries (pint, etc.), it has **a minimal overhead on performance** because physical units are only manipulated through static analysis and disappear at runtime.

impunity is based on Python “flexible variable and function annotations” ([PEP 593](https://peps.python.org/pep-0593/)) and checks consistency between variables and arguments of functions. If physical units are consistent, impunity rewrites the code by automatically applying conversions in the code of the function.

impunity is compatible with regular type annotations, and functions decorated with impunity remain compatible with other static analysis tools and type checkers like [mypy](https://mypy.readthedocs.io/).

In most situations, impunity will only perform minimal sanity checks on your code at import time and not edit anything.

## Installation

**impunity** is available on pip (and soon conda):

```sh
pip install impunity
```

For development purposes, clone the repository and use [uv](https://docs.astral.sh/uv/):

```sh
git clone --depth=1 https://github.com/achevrot/impunity
cd impunity
uv sync
```

## Usage

Full documentation available at [achevrot.github.io/impunity](https://achevrot.github.io/impunity/), with [examples](https://achevrot.github.io/impunity/user_guide/examples.html) for classes, imported variables, temperatures, lists, and what is not converted.

- The most simple usage consists of using units placed as annotations: code is checked and rewritten if need be.

  ```python
  import numpy as np
  from impunity import impunity

  @impunity
  def speed(distance: "m", time: "s") -> "m/s":
      return distance / time

  @impunity
  def regular_conversion():
      altitudes: "ft" = np.arange(0, 1000, 100)
      duration: "min" = 100
      result = speed(altitudes, duration)
      print(result)  # results in m/s

      result_imperial: "ft/min" = speed(altitudes, duration)
      print(result_imperial)  # results in ft/min

  if __name__ == "__main__":
      regular_conversion()
  ```

  Functions must be decorated for their signature to be taken into account: calls to functions without the decorator are not checked.

- The check fails if units are inconsistent:

  ```python
  @impunity
  def inconsistent_units():
      temperatures: "K" = np.arange(0, 100, 10)
      duration: "s" = 6000
      return speed(temperatures, duration)

  # Warning: "K" is not compatible with "m"

  ```

- Only check for consistency, do not attempt to rewrite the code:

  ```python
  @impunity(rewrite=False)  # only check for consistency
  def regular_conversion():
      pass

  @impunity(rewrite="output.log")  # check code output in an external file
  def regular_conversion():
      pass
  ```

## Static checker

A second tool reads the code without running it, and finds the mistakes that the decorator cannot fix: comparisons between feet and meters, `np.sin` of degrees, functions without the decorator... It is written in Rust, in the same repository:

```sh
cargo build --release
target/release/impunity path/to/project/src
```

Errors are red. Warnings are yellow, where `@impunity` converts the value. See the [documentation](https://achevrot.github.io/impunity/user_guide/checker.html).

## Compatibility with type checkers

Types can be used with the `Annotated` keyword, which carries the unit next to the type:

```python
from typing import Annotated

import numpy as np
import numpy.typing as npt

feet_array = Annotated[npt.NDArray[np.float64], "ft"]
altitudes: feet_array = np.arange(0, 1000, 100)
```

**impunity** is implemented and typed with `Annotated` keywords.

## Tests

Tests are supported by the unittest package.

Because AST manipulation can be tricky, continuous integration is ensured by Github Actions for:

- Linux, MacOS and Windows;
- all versions of Python since 3.12

## Why impunity?

We were searching for a pun with physical units. Things converged on `im-pun-unit-y`.
