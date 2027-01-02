# Parser choice: `rustpython-parser` vs Ruff parser

## Question

Could the Rust analyzer use Ruff's Python parser instead of `rustpython-parser`? Is it better?

## Short answer

Ruff's parser is probably the better long-term parser for a production static analyzer, but it is not automatically the better dependency today.

The main reason: Ruff's parser is excellent, fast, well-maintained, and designed for static tooling. However, the parser crates available on crates.io are currently not the obvious official stable API surface. The crates found during investigation were:

- `rustpython-ruff_python_parser = 0.15.8`
  - described as an unofficial fork for RustPython,
  - repository points to Astral/Ruff,
  - docs point to Ruff docs.
- `littrs-ruff-python-parser = 0.6.2`
  - described as vendored Ruff parser for another project.

So Ruff is attractive technically, but we need to be careful about dependency stability and API ownership.

## Current parser

The current prototype uses:

```toml
rustpython-parser = "0.4"
```

Benefits:

- published crate with parser + AST,
- simple API,
- easy enough to integrate quickly,
- already wired into `impunity` executable,
- good enough for the current unit-analysis prototype.

Costs:

- AST is not the same as Ruff's ecosystem AST,
- may lag behind Ruff on latest Python syntax/tooling behavior,
- less aligned with modern Python static-analysis infrastructure,
- some AST ergonomics are awkward for source-span-heavy diagnostics.

## Ruff parser benefits

Ruff's parser is compelling because it is built for exactly this style of tool:

- fast parser used by a major Python static-analysis tool,
- strong support for source ranges,
- AST model designed around static tooling,
- closer to Ruff/ty ecosystem,
- likely better path if we later integrate with Astral tools,
- no Python execution/import needed,
- likely better long-term Python syntax support cadence.

For an analyzer that wants to eventually support all Python syntax and precise diagnostics, Ruff's AST is likely a better conceptual fit.

## Ruff parser risks

Current risks:

- The direct parser dependency story is not clearly stable from crates.io.
- Some available crates look vendored or unofficial.
- Ruff internal crates can change APIs quickly.
- A migration would require rewriting the AST visitor/checker.
- If the eventual target is `ty`, it may be better to consume `ty` semantic data rather than independently parse with Ruff.

## Recommendation

Do not switch immediately in the main implementation just because Ruff is technically attractive.

Instead:

1. Keep `rustpython-parser` for the current prototype.
2. Introduce a frontend abstraction before the checker grows too much.
3. Build a small Ruff-parser experiment branch/module.
4. Compare:
   - AST coverage,
   - source-span quality,
   - parse errors on `examples/python`,
   - API stability,
   - dependency ownership,
   - ease of mapping into our internal IR.
5. If Ruff's parser API is stable enough, migrate the frontend to Ruff before investing heavily in full AST support.

## Architecture implication

The checker should not directly encode all logic against parser-specific AST nodes. We should introduce an internal IR:

```text
Python parser AST -> impunity Python IR -> unit checker
```

Then parser choice becomes replaceable:

```text
rustpython-parser frontend -> IR
ruff parser frontend       -> IR
future ty adapter          -> IR or semantic facts
```

This also reduces risk if `ty` becomes the preferred integration point later.

## Decision for now

Status: investigate Ruff parser, but do not hard-switch yet.

Immediate TODO:

- Add a parser-frontend abstraction.
- Create a Ruff parsing spike.
- Decide after measuring against the example fixtures.
