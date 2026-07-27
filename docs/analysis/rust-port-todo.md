# Rust analyzer roadmap for impunity

This document tracks the planned Rust rewrite/port of `impunity` as a strict, provable unit analyzer. The current Python project rewrites decorated functions at import time. The Rust project should instead start as a pure analyzer, then add optional integrations and rewriting only after analysis is sound.

## Goals

1. Fully understand Python syntax and explicitly track which AST structures are supported.
2. Perform unit/dimension analysis without executing user code.
3. Prefer hard diagnostics over silent fallback to `dimensionless`.
4. Support `typing.Annotated` as the primary annotation format.
5. Keep the core independent from any one frontend such as `ty`, mypy, pyright, Ruff, or a CLI.
6. Eventually support all Python AST structures, even if some are initially classified as unsupported with precise diagnostics.
7. Replace the subset of Pint needed by impunity with a small Rust unit registry and dimensional algebra.

## Non-goals for the first milestone

- Do not mutate Python bytecode.
- Do not execute rewritten Python with `exec()`.
- Do not depend on import-time source introspection.
- Do not implement a complete Pint clone immediately.
- Do not make `ty` the only integration point.

## Proposed architecture

```text
crates/impunity-rs/
  src/lib.rs              # public crate surface
  src/units.rs            # unit algebra and Pint-compatible registry/parser
  src/diagnostics.rs      # shared diagnostic types
  src/checker.rs          # Python parser frontend + prototype analyzer
  src/bin/impunity.rs     # CLI executable

examples/python/          # Python programs used as fixtures

docs/analysis/
  rust-port-todo.md       # this roadmap
  python-ast-support.md   # support matrix
```

## Integration strategy

### Phase 1: core crate

- [x] Create `crates/impunity-rs`.
- [x] Implement rational exponents.
- [x] Implement dimensional formulae.
- [x] Implement a minimal unit registry.
- [x] Support linear conversions such as `ft -> m`.
- [x] Support affine temperature conversions such as `degC -> K`.
- [x] Expose reusable conversion plans for no-rewrite analyzers.
- [x] Add Python runtime converter helpers for explicit conversions.
- [x] Add a parser for compound unit strings such as `kg * m^-3`, `m/s`, `(m/s)^2`.
- [x] Add SI/binary prefixes and many common aliases.
- [ ] Add the full Pint unit definition database.
- [ ] Add user-defined registry loading.
- [ ] Add exact rational conversion factors where practical.

### Phase 2: Python frontend

- [x] Choose parser frontend: `rustpython-parser`.
- [x] Parse Python files without importing them.
- [x] Extract `typing.Annotated[..., "unit"]` in common forms.
- [x] Extract legacy string annotations such as `x: "m"`.
- [x] Preserve source spans/line numbers for diagnostics.
- [ ] Resolve imported type aliases across modules.
- [ ] Build a small internal IR instead of analyzing raw parser nodes everywhere.
- [ ] Spike Ruff parser frontend and compare against `rustpython-parser`; see `docs/analysis/parser-choice.md`.

### Phase 3: analyzer

- [x] Implement initial scoped environments for functions.
- [x] Let function scopes read module-level annotated constants, including conversion factors.
- [x] Implement function signatures.
- [x] Infer function return units from simple return expressions when return annotation is plain `float`/non-unit.
- [x] Implement assignment checking.
- [x] Require explicit conversion for compatible-but-different units such as `ft -> m`.
- [x] Accept zero-cost conversion-factor expressions such as `FT_TO_M * altitude_ft`.
- [x] Implement return checking.
- [x] Implement call checking for known local functions.
- [x] Implement expression inference for names, constants, binary arithmetic, calls, comparisons, boolean expressions, attributes, subscripts and simple conditionals.
- [x] Implement conservative branch merging for simple `if` statements.
- [ ] Implement loop fixed-point or stronger conservative loop analysis.
- [ ] Implement full class and attribute analysis.
- [ ] Implement container element shape tracking for lists/dicts/tuples.
- [x] Emit `unsupported AST` diagnostics for unimplemented syntax nodes.

### Phase 4: CLI

- [x] Add `impunity` binary.
- [x] Accept files/directories.
- [x] Emit diagnostics with `tracing`.
- [x] Check all `examples/python` fixture markers with `--fixtures`.
- [x] Add initial parser-backed Python AST analysis with `rustpython-parser`.
- [ ] Replace remaining fixture-marker expectations with real Python AST analysis.
- [ ] Print human-readable diagnostics independent from tracing formatting.
- [ ] Add JSON diagnostics for editor/CI integrations.
- [ ] Add strict mode by default.
- [ ] Add compatibility mode for current Python impunity behavior.

### Phase 5: plugin/integration layer

- [ ] Investigate `ty` extension/plugin API.
- [ ] If stable enough, add a `ty` adapter.
- [ ] Consider mypy plugin.
- [ ] Consider pyright/Pylance integration.
- [ ] Consider LSP integration directly from the CLI.

### Phase 6: conversions without AST rewriting

Because the analyzer should not rewrite AST by default, conversions must be available as explicit code:

- [x] Add Python `impunity.convert(value, source_unit, target_unit)` helper.
- [x] Support zero-cost typed conversion factors such as `FT_TO_M: Annotated[float, "m/ft"]`.
- [x] Add Python `get_conversion(source_unit, target_unit)` reusable affine plan.
- [x] Add tests for identity, linear, affine and incompatible conversions.
- [x] Add Rust `Conversion` plan in the core crate.
- [x] Teach the analyzer to recognize explicit converter calls.
- [x] Teach the analyzer to recognize typed conversion-factor expressions.
- [ ] Emit suggestions such as `convert(x, "ft", "m")` or `FT_TO_M * x` when conversion is required.
- [ ] Add safe source-to-source rewrite mode only after diagnostics are correct.
- [ ] Avoid bytecode mutation.

## Pint replacement plan

The current Python library uses Pint mostly for:

- parsing unit strings,
- checking dimensional compatibility,
- computing conversion factors,
- handling affine temperature units.

The Rust port starts with a built-in registry. Long term, it needs:

- [x] base dimensions,
- [x] derived dimensions,
- [x] common aliases,
- [x] SI and binary prefixes,
- [x] basic pluralization aliases,
- [x] compound unit parser,
- [x] integer powers with rational internal representation,
- [x] affine units,
- [x] basic offset-safe compound-unit rejection,
- [ ] full Pint definition coverage,
- [ ] custom registry files,
- [ ] richer diagnostics for unknown units.

We should not blindly clone all of Pint before the analyzer is useful. Instead, implement the subset needed by examples and tests, then expand deliberately. Current compatibility is tracked in `docs/analysis/pint-coverage.md`.

## Current risk list

- Python semantics are harder than parsing.
- Name resolution/import resolution may require type-checker integration.
- Full support for dynamic Python is impossible in a purely static checker; unsupported dynamic patterns must be explicit diagnostics.
- `ty` plugin APIs may change, so the core must remain frontend-independent.
- Rewriting should not be allowed to get ahead of proof/checking.

## Definition of done for early prototype

- `cargo test` passes.
- A CLI can analyze at least the fixture programs in `examples/python`.
- Every supported and unsupported AST node is documented in `python-ast-support.md`.
- Unsupported syntax results in a diagnostic, not silent success.
