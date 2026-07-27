# `impunity` Rust executable

`impunity` is the Rust executable for the future impunity analyzer.

It now has a real parser-backed analysis pass using `rustpython-parser`, plus an optional fixture-marker mode used while the analyzer matures.

Current behavior:

- recursively scans Python files,
- parses Python source in Rust,
- extracts simple unit annotations,
- tracks local annotated variables,
- checks simple assignments, returns, binary arithmetic and known function calls,
- recognizes explicit `convert(value, source, target)` calls,
- accepts typed conversion factors, e.g. `FT_TO_M: Annotated[float, "m/ft"] = 0.3048` then `FT_TO_M * altitude_ft`,
- emits warnings/errors through `tracing`,
- optionally reads fixture comments in `examples/python`.

Example real analysis:

```bash
cargo run --bin impunity -- examples/python
```

Fixture mode, which also reads `# impunity:` comments and exits success:

```bash
cargo run --bin impunity -- --fixtures examples/python
```

With tracing verbosity:

```bash
RUST_LOG=info cargo run --bin impunity -- --fixtures examples/python
```

## Current limitation

The analyzer is still intentionally conservative. Unsupported syntax is reported with `Unsupported` diagnostics unless `--no-unsupported-warnings` is passed. The next engineering step is expanding the AST visitor until fixture markers are no longer needed.
