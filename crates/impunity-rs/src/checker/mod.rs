//! Checker of units in Python source files.
//!
//! The code is never executed: it is interpreted on units instead of values.
//! Each expression has a [`Ty`], and units are compared wherever an annotation
//! tells which unit is expected. When the unit of a value cannot be inferred,
//! an `Unchecked` diagnostic says so: nothing is accepted silently.

mod annotations;
mod calls;
mod decorator;
mod expressions;
mod statements;
mod types;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::{fs, io, thread};

use rustpython_parser::Parse;
use rustpython_parser::ast::{Expr, Ranged, Stmt, Suite};

use crate::diagnostics::{Diagnostic, Severity};
use crate::units::{UnitDef, UnitRegistry};
use decorator::{Decorator, Place};
use types::{Env, FunctionKind, Names, Param, Ty, Var, merge, same_unit};

/// The analysis is recursive: deeply nested code needs a large stack.
const STACK_SIZE: usize = 256 * 1024 * 1024;

/// Folders which do not contain the code of the user.
const SKIPPED: [&str; 4] = ["__pycache__", "node_modules", "site-packages", "target"];

#[derive(Debug, Clone, Default)]
pub struct CheckOptions {
    /// Additional folders where imported modules are looked for.
    pub search_paths: Vec<PathBuf>,
}

#[derive(Debug, Default)]
pub struct CheckResult {
    /// Sorted by file and position.
    pub diagnostics: Vec<Diagnostic>,
    pub files: usize,
}

impl CheckResult {
    pub fn count(&self, severity: Severity) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == severity)
            .count()
    }
}

/// Check files, and all the Python files in folders.
pub fn check_paths(paths: &[PathBuf], options: &CheckOptions) -> io::Result<CheckResult> {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            collect_files(path, &mut files)?;
        } else if path.is_file() {
            files.push(path.clone());
        } else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} does not exist", path.display()),
            ));
        }
    }
    files.sort();
    files.dedup();
    Ok(run(options, move |checker| {
        for file in &files {
            match fs::read_to_string(file) {
                Ok(source) => checker.check_file(file, &source),
                Err(err) => checker.file_error(file, 1, 1, format!("cannot read the file: {err}")),
            }
        }
        files.len()
    }))
}

/// Check the source code of a file, which does not need to exist.
pub fn check_source(path: &Path, source: &str, options: &CheckOptions) -> CheckResult {
    let (path, source) = (path.to_path_buf(), source.to_string());
    run(options, move |checker| {
        checker.check_file(&path, &source);
        1
    })
}

fn run(
    options: &CheckOptions,
    check: impl FnOnce(&mut Checker) -> usize + Send + 'static,
) -> CheckResult {
    let options = options.clone();
    let handle = thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(move || {
            let mut checker = Checker::new(options);
            let files = check(&mut checker);
            let mut diagnostics = checker.diagnostics;
            diagnostics.sort_by(|a, b| {
                (&a.path, a.line, a.column, a.severity, &a.message)
                    .cmp(&(&b.path, b.line, b.column, b.severity, &b.message))
            });
            // loops are visited several times
            diagnostics.dedup();
            CheckResult { diagnostics, files }
        })
        .expect("cannot start the analysis thread");
    handle
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn collect_files(folder: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // do not follow links to folders: they may be circular
        let kind = entry.file_type()?;
        if kind.is_dir() {
            let environment = path.join("pyvenv.cfg").exists();
            if !name.starts_with('.') && !SKIPPED.contains(&name.as_ref()) && !environment {
                collect_files(&path, files)?;
            }
        } else if path.extension().is_some_and(|ext| ext == "py") && path.is_file() {
            files.push(path);
        }
    }
    Ok(())
}

struct Module {
    path: PathBuf,
    source: Rc<str>,
    globals: Rc<Names>,
    /// Variables with a unit, and the position of their annotation.
    annotated: BTreeMap<String, (usize, Rc<UnitDef>)>,
    /// Those which come from another module.
    imported: BTreeSet<String>,
}

struct Class {
    name: String,
    bases: Vec<Ty>,
    attributes: BTreeMap<String, Var>,
    /// Annotated attributes in order: arguments of a dataclass.
    fields: Vec<(String, Ty)>,
    is_dataclass: bool,
    /// The attributes set in `__init__` are known.
    initialized: bool,
    /// Units of the attributes according to the decorator,
    units: BTreeMap<String, Rc<UnitDef>>,
    /// and those which come from an annotation.
    declared_units: BTreeSet<String>,
    /// With the decorator `@impunity`.
    decorated: bool,
}

struct Function {
    name: String,
    module: usize,
    params: Vec<Param>,
    /// From the annotation, if there is a unit in there.
    declared: Option<Ty>,
    inferred: Option<Ty>,
    in_progress: bool,
    kind: FunctionKind,
    /// Names of the enclosing function, if any.
    closure: Option<Rc<Names>>,
    body: Rc<Vec<Stmt>>,
    /// Position in the file.
    start: usize,
    /// State of the decorator in the enclosing function.
    enclosing: Option<Decorator>,
    /// The decorator `@impunity` converts units in the body,
    decorated: bool,
    /// in the arguments when the function is called,
    registered: bool,
    /// and in the result.
    converted_return: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Module,
    Class(usize),
    Function,
}

/// State of the analysis of the current module, class or function.
struct Context {
    module: usize,
    scope: Scope,
    env: Env,
    /// Names of the enclosing function, for classes.
    closure: Option<Rc<Names>>,
    expected_return: Option<Ty>,
    returns: Vec<Ty>,
    yields: Vec<Ty>,
    /// Functions to check when all the names are known.
    deferred: Vec<usize>,
    /// If the function is decorated with `@impunity`.
    decorator: Option<Decorator>,
    converted_return: bool,
}

impl Context {
    fn new(module: usize, scope: Scope, env: Env) -> Self {
        Self {
            module,
            scope,
            env,
            closure: None,
            expected_return: None,
            returns: Vec::new(),
            yields: Vec::new(),
            deferred: Vec::new(),
            decorator: None,
            converted_return: false,
        }
    }
}

struct Checker {
    registry: UnitRegistry,
    options: CheckOptions,
    diagnostics: Vec<Diagnostic>,
    /// Diagnostics are not emitted while inferring.
    muted: usize,
    modules: Vec<Module>,
    /// None for modules which cannot be parsed.
    loaded: HashMap<PathBuf, Option<usize>>,
    classes: Vec<Class>,
    functions: Vec<Function>,
    ctx: Context,
}

impl Checker {
    fn new(options: CheckOptions) -> Self {
        Self {
            registry: UnitRegistry::default(),
            options,
            diagnostics: Vec::new(),
            muted: 0,
            modules: Vec::new(),
            loaded: HashMap::new(),
            classes: Vec::new(),
            functions: Vec::new(),
            ctx: Context::new(0, Scope::Module, Env::default()),
        }
    }

    fn check_file(&mut self, path: &Path, source: &str) {
        let suite = match Suite::parse(source, &path.display().to_string()) {
            Ok(suite) => suite,
            Err(err) => {
                let (line, column) = position(source, err.offset.to_usize());
                let message = format!("cannot parse the file, nothing is checked: {}", err.error);
                self.file_error(path, line, column, message);
                return;
            }
        };
        let module = self.load_suite(path, source, &suite);
        self.run_module(module, &suite);
    }

    fn file_error(&mut self, path: &Path, line: usize, column: usize, message: String) {
        self.diagnostics.push(Diagnostic {
            path: path.to_path_buf(),
            line,
            column,
            severity: Severity::Error,
            message,
        });
    }

    /// Module imported by another one.
    fn load_module(&mut self, path: &Path) -> Option<usize> {
        let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if let Some(module) = self.loaded.get(&key) {
            return *module;
        }
        self.loaded.insert(key, None);
        let source = fs::read_to_string(path).ok()?;
        let suite = Suite::parse(&source, &path.display().to_string()).ok()?;
        Some(self.load_suite(path, &source, &suite))
    }

    /// Find the names defined in a module, without diagnostics.
    fn load_suite(&mut self, path: &Path, source: &str, suite: &Suite) -> usize {
        let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if let Some(Some(module)) = self.loaded.get(&key) {
            return *module;
        }
        let module = self.modules.len();
        self.modules.push(Module {
            path: path.to_path_buf(),
            source: source.into(),
            globals: Rc::default(),
            annotated: BTreeMap::new(),
            imported: BTreeSet::new(),
        });
        self.loaded.insert(key, Some(module));
        // The second pass knows the names defined later in the file
        self.muted += 1;
        self.run_module(module, suite);
        self.run_module(module, suite);
        self.muted -= 1;
        module
    }

    fn run_module(&mut self, module: usize, suite: &Suite) {
        self.sync_globals();
        let ctx = Context::new(module, Scope::Module, Env::default());
        let saved = std::mem::replace(&mut self.ctx, ctx);
        self.visit_body(suite);
        self.sync_globals();
        for function in std::mem::take(&mut self.ctx.deferred) {
            self.run_function(function);
        }
        self.ctx = saved;
    }

    /// Functions see the module as it is when they are called.
    fn sync_globals(&mut self) {
        if self.ctx.scope == Scope::Module && !self.modules.is_empty() {
            let current = self.ctx.env.flatten();
            let module = &mut self.modules[self.ctx.module];
            if current.len() >= module.globals.len() {
                module.globals = current;
            } else {
                // not complete yet: keep what the previous pass found
                let mut names = (*module.globals).clone();
                names.extend((*current).clone());
                module.globals = Rc::new(names);
            }
        }
    }

    /// Analyze the body of a function. Returns the type of its result.
    fn run_function(&mut self, id: usize) -> Ty {
        self.sync_globals();
        let function = &self.functions[id];
        let body = function.body.clone();
        let outer = match &function.closure {
            Some(names) => names.clone(),
            None => self.modules[function.module].globals.clone(),
        };
        let mut env = Env {
            locals: Names::new(),
            outer,
        };
        for param in &function.params {
            let ty = match param.kind {
                types::ParamKind::VarPositional => Ty::Seq(Box::new(param.ty.clone())),
                types::ParamKind::VarKeyword => Ty::Map(Box::new(param.ty.clone())),
                _ => param.ty.clone(),
            };
            let declared = ty.is_informative();
            env.set(&param.name, ty, declared);
        }
        let mut ctx = Context::new(function.module, Scope::Function, env);
        ctx.expected_return = function.declared.clone();
        ctx.converted_return = function.converted_return;
        ctx.decorator = function.decorated.then(|| Decorator::new(function));

        let saved = std::mem::replace(&mut self.ctx, ctx);
        self.visit_body(&body);
        let nested = std::mem::take(&mut self.ctx.deferred);
        if self.muted == 0 && !nested.is_empty() {
            let names = self.ctx.env.flatten();
            for function in nested {
                self.functions[function].closure = Some(names.clone());
                self.run_function(function);
            }
        }
        let ctx = std::mem::replace(&mut self.ctx, saved);

        if ctx.yields.is_empty() {
            ctx.returns.into_iter().reduce(merge).unwrap_or(Ty::Other)
        } else {
            let item = ctx.yields.into_iter().reduce(merge);
            Ty::Seq(Box::new(item.unwrap_or(Ty::Other)))
        }
    }

    /// Type of the result of a function, inferred if it is not annotated.
    fn return_type(&mut self, id: usize) -> Ty {
        let function = &mut self.functions[id];
        if let Some(ty) = function.declared.as_ref().or(function.inferred.as_ref()) {
            return ty.clone();
        }
        if function.in_progress {
            return Ty::unknown(format!("recursive call to `{}`", function.name));
        }
        function.in_progress = true;
        self.muted += 1;
        let ty = match self.run_function(id) {
            Ty::Unknown(_) => Ty::unknown(format!(
                "the result of `{}` has no unit annotation",
                self.functions[id].name
            )),
            ty => ty,
        };
        self.muted -= 1;
        self.functions[id].in_progress = false;
        self.functions[id].inferred = Some(ty.clone());
        ty
    }

    // --- diagnostics

    fn report(&mut self, offset: usize, severity: Severity, message: impl Into<String>) {
        if self.muted > 0 {
            return;
        }
        let module = &self.modules[self.ctx.module];
        let (line, column) = position(&module.source, offset);
        let ignored = module
            .source
            .lines()
            .nth(line - 1)
            .is_some_and(|text| text.contains("# impunity: ignore"));
        if !ignored {
            self.diagnostics.push(Diagnostic {
                path: module.path.clone(),
                line,
                column,
                severity,
                message: message.into(),
            });
        }
    }

    fn error(&mut self, node: &Expr, message: impl Into<String>) {
        self.report(node.start().to_usize(), Severity::Error, message);
    }

    fn unchecked(&mut self, node: &Expr, message: impl Into<String>) {
        self.report(node.start().to_usize(), Severity::Unchecked, message);
    }

    // --- comparison of units

    /// Check the value of an expression against the annotation of its context,
    /// e.g. "argument `h`".
    fn check(&mut self, expected: &Ty, actual: &Ty, node: &Expr, context: &str) {
        if !expected.is_informative() {
            return;
        }
        match (expected, actual) {
            (_, Ty::Unknown(reason)) => {
                let expected = match expected {
                    Ty::Quantity(unit) => format!("assumed in {}", unit.symbol),
                    _ => "the annotation is trusted".to_string(),
                };
                self.unchecked(
                    node,
                    format!("{context}unit unknown, {expected} ({reason})"),
                );
            }
            (Ty::Quantity(expected), Ty::Quantity(actual)) => {
                self.compare_units(expected, actual, node, Some(Place::Value), context);
            }
            (Ty::Quantity(_), Ty::Seq(_) | Ty::Tuple(_)) => {
                // arrays may be written as lists
                self.check(expected, &actual.element(), node, context);
            }
            (Ty::Tuple(expected), Ty::Tuple(actual)) => {
                if expected.len() == actual.len() {
                    for (i, (expected, actual)) in expected.iter().zip(actual).enumerate() {
                        // point to the right element if possible
                        let item = match node {
                            Expr::Tuple(tuple) => tuple.elts.get(i).unwrap_or(node),
                            _ => node,
                        };
                        self.check(expected, actual, item, context);
                    }
                } else {
                    let (expected, actual) = (expected.len(), actual.len());
                    self.unchecked(
                        node,
                        format!("{context}expected {expected} values, got {actual}"),
                    );
                }
            }
            (Ty::Tuple(items), Ty::Seq(_) | Ty::Quantity(_)) => {
                for item in items {
                    self.check(item, &actual.element(), node, context);
                }
            }
            (Ty::Seq(expected), Ty::Seq(_) | Ty::Tuple(_) | Ty::Quantity(_)) => {
                self.check(expected, &actual.element(), node, context);
            }
            (Ty::Map(expected), Ty::Map(actual)) => self.check(expected, actual, node, context),
            _ => {}
        }
    }

    /// Tell if the units are different. It is only a warning if the decorator
    /// converts the value in this place.
    fn compare_units(
        &mut self,
        expected: &UnitDef,
        actual: &UnitDef,
        node: &Expr,
        place: Option<Place>,
        context: &str,
    ) {
        if same_unit(expected, actual) {
            return;
        }
        let (to, from) = (&expected.symbol, &actual.symbol);
        if !expected.compatible_with(actual) {
            self.error(node, format!("{context}expected {to} got {from}"));
            return;
        }
        let converted = match (&self.ctx.decorator, place) {
            (Some(decorator), Some(place)) => decorator.converts(node, place),
            _ => false,
        };
        if converted {
            let message = format!("{context}implicit conversion {from} -> {to} by @impunity");
            self.report(node.start().to_usize(), Severity::Warning, message);
        } else {
            let hint = match self.ctx.decorator {
                Some(_) => " (not done by @impunity here)",
                None => "",
            };
            let message = format!("{context}explicit conversion required {from} -> {to}{hint}");
            self.error(node, message);
        }
    }

    /// Both values must have the same unit. Returns the common unit.
    fn join(&mut self, left: Ty, right: Ty, node: &Expr) -> Ty {
        match merge(left.clone(), right) {
            Ty::Mixed(a, b) => {
                match (self.registry.parse_unit(&a), self.registry.parse_unit(&b)) {
                    (Ok(a), Ok(b)) => self.compare_units(&a, &b, node, None, ""),
                    _ => self.error(node, format!("expected {a} got {b}")),
                }
                left
            }
            ty => ty,
        }
    }

    fn unit(&self, symbol: &str) -> Ty {
        let unit = self.registry.parse_unit(symbol);
        Ty::Quantity(Rc::new(unit.expect("unit of the standard registry")))
    }

    fn dimensionless(&self) -> Ty {
        self.unit("dimensionless")
    }
}

fn position(source: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(source.len());
    while !source.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &source[..offset];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = before.bytes().filter(|byte| *byte == b'\n').count() + 1;
    (line, before[start..].chars().count() + 1)
}
