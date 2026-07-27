# Python analyzer fixtures

These files are deliberately plain Python programs. They are not expected to use the current `@impunity` runtime rewriter. Instead, they are fixtures for the future Rust analyzer.

Conventions:

- `# impunity: ok` marks code expected to pass unit analysis.
- `# impunity: error ...` marks code expected to produce a diagnostic.
- `# impunity: unsupported ...` marks code that should eventually be diagnosed until support is implemented.

All files should remain syntactically valid Python and should compile under the repository's supported Python versions.

Because the future analyzer does not rewrite AST by default, examples that need runtime conversion should use `impunity.convert(value, source, target)` explicitly. See `11_explicit_converters.py`.
