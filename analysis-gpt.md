# Repository analysis: impunity

## Summary

`impunity` is a Python library that provides a decorator for static-ish physical unit checking and conversion. Users annotate values with units, for example:

```python
x: "m" = 1000
```

or:

```python
from typing_extensions import Annotated
x: Annotated[float, "m"] = 1000
```

At decoration/import time, `impunity` parses the decorated function or class source code, walks and rewrites its Python AST, inserts numeric conversion factors where it can prove units are compatible, regenerates Python source, executes it, then swaps the original function or method bytecode with the rewritten version.

The design goal is attractive: unit checking and conversion with almost zero runtime overhead. However, the current implementation is fragile because it depends on source introspection, incomplete AST handling, permissive fallbacks, and direct Python code-object mutation.

---

## Main files

- `src/impunity/wrapper.py`
  - Defines the `@impunity` decorator.
  - Reads source with `inspect.getsource()`.
  - Parses source with `ast.parse()`.
  - Applies `Visitor`.
  - Converts AST back to source with `astor.to_source()`.
  - Executes rewritten source with `exec()`.
  - Mutates original function/method `__code__`.

- `src/impunity/visitor.py`
  - Main AST transformer and unit inference engine.
  - Tracks variable units in a mutable environment.
  - Handles annotated assignments, normal assignments, returns, some binary operations, simple function calls, limited classes, and limited tuple unpacking.

- `src/impunity/quantityNode.py`
  - Small wrapper around an AST expression and its inferred unit.

---

## Python version weaknesses

The repository has inconsistent Python-version claims:

- `README.md` says the project supports Python since 3.8.
- `pyproject.toml` says `requires-python = ">=3.10"`.
- `.github/workflows/run-tests.yml` tests Python 3.9 through 3.14 and 3.14t.
- `pyproject.toml` configures Ruff for `py39`.
- `pyproject.toml` configures mypy with `python_version = "3.9"`.

This should be made consistent.

The bigger problem is the use of `types.CodeType(...)` in `wrapper.py`. Code object constructors have changed several times across Python versions. The implementation branches for Python 3.11+, but this remains brittle. Running tests under Python 3.14 emits deprecation warnings around `co_lnotab`.

A safer short-term improvement would be to use `code.replace(...)` instead of constructing `types.CodeType` manually. A stronger improvement would be to stop mutating `__code__` directly.

---

## Core fragility: runtime source rewriting

The decorator depends on:

```python
inspect.getsource(fun)
ast.parse(...)
astor.to_source(...)
exec(...)
```

This can break or behave unexpectedly for:

- REPL-defined functions,
- notebooks,
- dynamically generated functions,
- lambdas,
- nested functions with closures,
- functions loaded from unusual import systems,
- `.pyc`-only distributions,
- complex decorator stacks,
- code relying on exact source layout or type comments.

Because rewritten code is executed with `exec()`, the system is also harder to reason about and harder to secure.

---

## Bytecode mutation weaknesses

After rewriting, the library executes a new function and then mutates the original function’s `__code__`.

This is fragile because:

- defaults are not updated,
- keyword defaults are not updated,
- closures/free variables are risky,
- code-object internals differ between Python versions,
- constants, names and varnames are partially mixed from old and new code,
- class methods are mutated in place,
- nested functions are only partially handled.

This is probably the most fragile part of the repository.

Recommended direction:

1. return the rewritten function object instead of mutating `__code__`, or
2. provide a pure checking mode as the primary mode, or
3. generate rewritten source as a build artifact rather than patching functions at import time.

---

## Unsupported and weak Python structures

The visitor supports only a subset of Python.

Known weak or unsupported areas include:

- lists,
- dicts,
- sets,
- nested or multiple comprehensions,
- generator expressions,
- set comprehensions,
- dict comprehensions,
- augmented assignment, e.g. `x += y`,
- async functions,
- pattern matching,
- walrus operator,
- complex control flow,
- branch-sensitive unit tracking,
- general object attributes,
- dataclasses,
- properties,
- descriptors,
- closures,
- overloaded functions,
- varargs and kw-only arguments.

Lists are explicitly warned as unsupported:

```text
lists are not supported by impunity (but numpy arrays are)
```

Many unsupported cases fall back to `None` or `dimensionless`, which can hide real unit errors.

---

## Unit inference weaknesses

The unit model is mostly string-based. For example, units are represented as strings like:

```text
m
m/s
kg * m^-3
dimensionless
```

This is convenient but weak for proof-like reasoning.

Specific issues:

- `dimensionless` is a magic string.
- Unknown expressions often become `None`.
- Incompatible units usually produce warnings instead of errors.
- Arithmetic inference is incomplete.
- Affine units such as Celsius and Fahrenheit are difficult to handle correctly in all contexts.
- Multiplication and division with unknown or dimensionless values can produce incorrect inferred units.
- Tuple/list/dict unit propagation is partial.

For example, the current model is not a rigorous type system for dimensions. It is closer to a best-effort AST transformer.

---

## Function-call analysis weaknesses

Function calls are analyzed mostly when the callee is known to `Visitor.impunity_func`, a global mutable registry of impunity-decorated functions.

This creates several problems:

- registration is order-dependent,
- state is global across modules,
- name collisions are possible,
- external functions are mostly opaque,
- methods are only partially supported,
- overloads are not modeled,
- import graph resolution is limited.

There is also a likely keyword-call bug in `visit_Call`: the code compares a `QuantityNode` object directly to the expected unit rather than comparing `received.unit`. Rebuilding calls can also drop unchanged keywords in some paths.

---

## Annotation handling weaknesses

The strongest-supported forms are:

```python
x: "m"
x: Annotated[Any, "m"]
```

Fragile areas include:

- local type aliases,
- imported aliases with name collisions,
- postponed annotations,
- nested generic annotations,
- metadata that is not a simple string,
- complex `typing.Annotated` forms,
- annotations requiring `eval()`.

`get_annotations()` evaluates string annotations with `eval()`, which is both fragile and potentially unsafe.

---

## Test gaps

The existing tests cover many happy paths and simple conversions. They pass locally under Python 3.14 via:

```bash
uv run pytest -q
```

But coverage of `visitor.py` is incomplete, and many language features are untested.

Useful additional tests would include:

- Python-version-specific code-object behavior,
- defaults and keyword defaults,
- keyword-only args,
- varargs,
- closures,
- nested functions,
- lambdas,
- async functions,
- generators,
- `AugAssign`,
- `match/case`,
- comprehensions with multiple generators,
- dict/set comprehensions,
- branch-sensitive assignments,
- dataclasses,
- properties,
- affine-unit arithmetic,
- strict failure behavior for unsupported constructs.

---

## Architectural recommendation

The current implementation mixes three concerns:

1. parsing Python,
2. proving unit consistency,
3. rewriting executable code.

For robustness, these should be separated.

### Proposed future architecture

#### 1. Pure analyzer first

Build an analyzer that only reports diagnostics:

```text
file.py:32: expected m, got s
file.py:48: cannot infer unit of expression
file.py:51: unsupported construct: AugAssign
```

This should not execute user code and should not mutate function bytecode.

#### 2. Explicit unit IR

Introduce a real unit intermediate representation, for example:

```python
KnownUnit("m")
Dimensionless
Unknown
Product(left, right)
Quotient(left, right)
Power(base, exponent)
```

This would make unit reasoning testable independently from Python AST rewriting.

#### 3. Strict mode

Unsupported constructs should fail closed:

```python
@impunity(strict=True)
def f(...):
    ...
```

In strict mode:

- incompatible units should raise errors,
- unknown units should raise errors where required,
- unsupported AST constructs should raise errors,
- warnings should not silently allow unsafe code.

#### 4. Optional rewriting

Rewriting should become a secondary mode:

- `check_only=True`,
- `rewrite_to_file="..."`,
- legacy `runtime_patch=True` if really needed.

The analyzer should prove consistency before any code transformation happens.

---

## Rust-based parser or alternative approach

A Rust-based parser could help, especially for a standalone CLI. Possible benefits:

- faster parsing,
- better source spans,
- version-controlled syntax support,
- no reliance on `inspect.getsource()`,
- no import-time mutation,
- easier integration into editors and CI.

However, parsing is not the hardest part. The hard part is Python semantics:

- name resolution,
- imports,
- annotations,
- aliases,
- classes,
- methods,
- dynamic dispatch,
- control flow.

A practical path may be:

- Rust parser/frontend for syntax and spans,
- pure unit-analysis core,
- no execution of user code,
- optional integration with mypy or pyright-style type information.

A mypy or pyright plugin could also be a strong direction because those tools already solve much of the type/name-resolution problem.

---

## Suggested roadmap

1. Make Python version policy consistent across README, CI, pyproject, Ruff and mypy.
2. Replace manual `types.CodeType(...)` construction with `code.replace(...)`, or avoid code mutation entirely.
3. Add strict mode with real errors.
4. Fix keyword argument handling and add tests.
5. Separate analysis from rewriting.
6. Introduce an explicit unit IR instead of raw strings everywhere.
7. Add scoped environments and branch merging.
8. Document unsupported constructs clearly.
9. Expand tests to cover fragile Python structures.
10. Consider a standalone analyzer CLI or mypy/pyright plugin.

---

## Bottom line

`impunity` has a promising idea: zero-runtime-overhead physical units using annotations. But the current implementation is closer to a clever AST-transforming prototype than a robust static analyzer.

The biggest weaknesses are:

- Python code-object mutation,
- source introspection at decoration time,
- incomplete AST support,
- permissive fallback to `None` or `dimensionless`,
- global mutable function registry,
- inconsistent Python-version support,
- absence of a rigorous data-flow/unit proof model.

The best long-term direction is to build a pure analyzer first, make unsupported cases explicit errors, and only perform rewriting after consistency has been proven.
