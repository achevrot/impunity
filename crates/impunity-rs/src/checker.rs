use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rustpython_parser::Parse;
use rustpython_parser::ast::{self, Constant, Expr, Operator, Ranged, Stmt, Suite};

use crate::diagnostics::{Diagnostic, Severity};
use crate::units::UnitRegistry;

#[derive(Debug, Clone)]
pub struct CheckOptions {
    /// Also read `# impunity:` fixture comments. This is useful while the real
    /// analyzer catches up with the fixture suite.
    pub fixture_markers: bool,
    /// Emit warnings for AST constructs the prototype does not model yet.
    pub warn_unsupported: bool,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self {
            fixture_markers: false,
            warn_unsupported: true,
        }
    }
}

#[derive(Debug, Default)]
pub struct CheckResult {
    pub diagnostics: Vec<Diagnostic>,
    pub files: usize,
}

impl CheckResult {
    pub fn failure_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity.is_failure())
            .count()
    }

    pub fn count(&self, severity: Severity) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == severity)
            .count()
    }
}

#[derive(Debug, Clone)]
struct FunctionSig {
    params: Vec<Option<String>>,
    ret: Option<String>,
}

struct Analyzer<'a> {
    path: &'a Path,
    source: &'a str,
    registry: UnitRegistry,
    env: BTreeMap<String, String>,
    aliases: BTreeMap<String, String>,
    functions: BTreeMap<String, FunctionSig>,
    diagnostics: Vec<Diagnostic>,
    options: CheckOptions,
    current_return: Option<String>,
}

pub fn check_path(path: &Path, options: &CheckOptions) -> Result<CheckResult, String> {
    let mut result = CheckResult::default();
    check_path_into(path, options, &mut result)?;
    Ok(result)
}

fn check_path_into(
    path: &Path,
    options: &CheckOptions,
    result: &mut CheckResult,
) -> Result<(), String> {
    if path.is_file() {
        if path.extension().is_some_and(|ext| ext == "py") {
            let file = check_python_file(path, options)?;
            result.files += file.files;
            result.diagnostics.extend(file.diagnostics);
        }
        return Ok(());
    }

    if path.is_dir() {
        let mut entries = fs::read_dir(path)
            .map_err(|err| err.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| err.to_string())?;
        entries.sort_by_key(|entry| entry.path());
        for entry in entries {
            check_path_into(&entry.path(), options, result)?;
        }
        return Ok(());
    }

    Err(format!("path `{}` does not exist", path.display()))
}

pub fn check_python_file(path: &Path, options: &CheckOptions) -> Result<CheckResult, String> {
    let source = fs::read_to_string(path).map_err(|err| err.to_string())?;
    check_python_source(path, &source, options)
}

pub fn check_python_source(
    path: &Path,
    source: &str,
    options: &CheckOptions,
) -> Result<CheckResult, String> {
    let mut diagnostics = Vec::new();
    if options.fixture_markers {
        diagnostics.extend(read_fixture_markers(path, source));
    }

    let suite = Suite::parse(source, &path.display().to_string()).map_err(|err| err.to_string())?;
    let mut analyzer = Analyzer::new(path, source, options.clone());
    analyzer.collect_signatures(&suite);
    analyzer.visit_suite(&suite);
    diagnostics.extend(analyzer.diagnostics);

    Ok(CheckResult {
        diagnostics,
        files: 1,
    })
}

impl<'a> Analyzer<'a> {
    fn new(path: &'a Path, source: &'a str, options: CheckOptions) -> Self {
        Self {
            path,
            source,
            registry: UnitRegistry::default(),
            env: BTreeMap::new(),
            aliases: BTreeMap::new(),
            functions: BTreeMap::new(),
            diagnostics: Vec::new(),
            options,
            current_return: None,
        }
    }

    fn collect_signatures(&mut self, suite: &Suite) {
        for stmt in suite {
            if let Stmt::Assign(assign) = stmt {
                if let Some(unit) = self.annotation_unit(&assign.value) {
                    for target in &assign.targets {
                        if let Some(name) = target_name(target) {
                            self.aliases.insert(name, unit.clone());
                        }
                    }
                }
            }
            match stmt {
                Stmt::FunctionDef(function) => self.collect_function_signature(
                    function.name.as_str(),
                    &function.args,
                    function.returns.as_deref(),
                    &function.body,
                ),
                Stmt::AsyncFunctionDef(function) => self.collect_function_signature(
                    function.name.as_str(),
                    &function.args,
                    function.returns.as_deref(),
                    &function.body,
                ),
                Stmt::ClassDef(class_def) => self.collect_signatures(&class_def.body),
                _ => {}
            }
        }
    }

    fn collect_function_signature(
        &mut self,
        name: &str,
        args: &ast::Arguments,
        returns: Option<&Expr>,
        body: &Suite,
    ) {
        let mut params = Vec::new();
        for arg in args
            .posonlyargs
            .iter()
            .chain(args.args.iter())
            .chain(args.kwonlyargs.iter())
        {
            params.push(
                arg.def
                    .annotation
                    .as_deref()
                    .and_then(|annotation| self.annotation_unit(annotation)),
            );
        }
        let ret = returns
            .and_then(|annotation| self.annotation_unit(annotation))
            .or_else(|| self.infer_function_return_unit(args, body));
        self.functions
            .insert(name.to_string(), FunctionSig { params, ret });
    }

    fn infer_function_return_unit(
        &mut self,
        args: &ast::Arguments,
        body: &Suite,
    ) -> Option<String> {
        let saved_env = self.env.clone();
        let saved_return = self.current_return.clone();
        let saved_diag_len = self.diagnostics.len();

        self.env = saved_env.clone();
        for arg in args
            .posonlyargs
            .iter()
            .chain(args.args.iter())
            .chain(args.kwonlyargs.iter())
        {
            if let Some(unit) = arg
                .def
                .annotation
                .as_deref()
                .and_then(|annotation| self.annotation_unit(annotation))
            {
                self.env.insert(arg.def.arg.to_string(), unit);
            }
        }

        let inferred = first_return_expr(body).and_then(|expr| self.infer_expr(expr));
        self.env = saved_env;
        self.current_return = saved_return;
        self.diagnostics.truncate(saved_diag_len);
        inferred
    }

    fn visit_suite(&mut self, suite: &Suite) {
        for stmt in suite {
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::FunctionDef(function) => self.visit_function(
                function.name.as_str(),
                &function.args,
                function.returns.as_deref(),
                &function.body,
            ),
            Stmt::AsyncFunctionDef(function) => self.visit_function(
                function.name.as_str(),
                &function.args,
                function.returns.as_deref(),
                &function.body,
            ),
            Stmt::ClassDef(class_def) => self.visit_suite(&class_def.body),
            Stmt::AnnAssign(assign) => self.visit_ann_assign(
                stmt,
                &assign.target,
                &assign.annotation,
                assign.value.as_deref(),
            ),
            Stmt::Assign(assign) => self.visit_assign(stmt, &assign.targets, &assign.value),
            Stmt::AugAssign(assign) => {
                self.visit_aug_assign(stmt, &assign.target, assign.op, &assign.value)
            }
            Stmt::Return(ret) => self.visit_return(stmt, ret.value.as_deref()),
            Stmt::Expr(expr) => {
                self.infer_expr(&expr.value);
            }
            Stmt::If(if_stmt) => {
                self.infer_expr(&if_stmt.test);
                let before = self.env.clone();
                self.visit_suite(&if_stmt.body);
                let body_env = self.env.clone();
                self.env = before.clone();
                self.visit_suite(&if_stmt.orelse);
                let else_env = self.env.clone();
                self.env = merge_envs(&before, &body_env, &else_env);
                for (name, body_unit) in body_env {
                    if let Some(else_unit) = else_env.get(&name) {
                        if body_unit != *else_unit {
                            self.push(
                                stmt,
                                Severity::Error,
                                format!("branch merge {body_unit} vs {else_unit}"),
                            );
                        }
                    }
                }
            }
            Stmt::For(for_stmt) => {
                self.bind_target_unknown(&for_stmt.target);
                self.infer_expr(&for_stmt.iter);
                self.visit_suite(&for_stmt.body);
                self.visit_suite(&for_stmt.orelse);
            }
            Stmt::While(while_stmt) => {
                self.infer_expr(&while_stmt.test);
                self.visit_suite(&while_stmt.body);
                self.visit_suite(&while_stmt.orelse);
            }
            Stmt::Assert(assert_stmt) => {
                self.infer_expr(&assert_stmt.test);
            }
            Stmt::Import(_)
            | Stmt::ImportFrom(_)
            | Stmt::Pass(_)
            | Stmt::Break(_)
            | Stmt::Continue(_) => {}
            unsupported => self.unsupported(unsupported, stmt_name(unsupported)),
        }
    }

    fn visit_function(
        &mut self,
        _name: &str,
        args: &ast::Arguments,
        returns: Option<&Expr>,
        body: &Suite,
    ) {
        let saved_env = self.env.clone();
        let saved_return = self.current_return.clone();
        // Function bodies can read module-level annotated constants, including
        // zero-cost conversion factors such as `FT_TO_M: Annotated[float,
        // "m/ft"]`. Start from the outer environment, then let parameters and
        // locals shadow it.
        self.env = saved_env.clone();
        for arg in args
            .posonlyargs
            .iter()
            .chain(args.args.iter())
            .chain(args.kwonlyargs.iter())
        {
            if let Some(unit) = arg
                .def
                .annotation
                .as_deref()
                .and_then(|annotation| self.annotation_unit(annotation))
            {
                self.env.insert(arg.def.arg.to_string(), unit);
            }
        }
        self.current_return = returns.and_then(|annotation| self.annotation_unit(annotation));
        self.visit_suite(body);
        self.env = saved_env;
        self.current_return = saved_return;
    }

    fn visit_ann_assign(
        &mut self,
        stmt: &Stmt,
        target: &Expr,
        annotation: &Expr,
        value: Option<&Expr>,
    ) {
        let expected = self.annotation_unit(annotation);
        if let Some(value) = value {
            if let Some(actual) = self.infer_expr(value) {
                if let Some(expected) = expected.as_deref() {
                    self.check_compatible(stmt, expected, &actual);
                }
            }
        }
        if let (Some(name), Some(unit)) = (target_name(target), expected) {
            self.env.insert(name, unit);
        }
    }

    fn visit_assign(&mut self, stmt: &Stmt, targets: &[Expr], value: &Expr) {
        if let Some(unit) = self.infer_expr(value) {
            for target in targets {
                if let Some(name) = target_name(target) {
                    if let Some(expected) = self.env.get(&name).cloned() {
                        self.check_compatible(stmt, &expected, &unit);
                    } else {
                        self.env.insert(name, unit.clone());
                    }
                }
            }
        }
    }

    fn visit_aug_assign(&mut self, stmt: &Stmt, target: &Expr, op: Operator, value: &Expr) {
        let lhs = self.infer_expr(target);
        let rhs = self.infer_expr(value);
        if matches!(op, Operator::Add | Operator::Sub) {
            if let (Some(lhs), Some(rhs)) = (lhs, rhs) {
                self.check_compatible(stmt, &lhs, &rhs);
            }
        }
    }

    fn visit_return(&mut self, stmt: &Stmt, value: Option<&Expr>) {
        if let (Some(expected), Some(value)) = (self.current_return.clone(), value) {
            if let Some(actual) = self.infer_expr(value) {
                self.check_compatible(stmt, &expected, &actual);
            }
        }
    }

    fn infer_expr(&mut self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Name(name) => self.env.get(name.id.as_str()).cloned(),
            Expr::Constant(_) => None,
            Expr::BoolOp(boolop) => {
                for value in &boolop.values {
                    self.infer_expr(value);
                }
                None
            }
            Expr::BinOp(binop) => {
                let left = self.infer_expr(&binop.left);
                let right = self.infer_expr(&binop.right);
                match binop.op {
                    Operator::Add | Operator::Sub => match (left, right) {
                        (Some(left), Some(right)) => {
                            self.check_compatible_expr(expr, &left, &right);
                            Some(left)
                        }
                        (Some(unit), None) | (None, Some(unit)) => Some(unit),
                        _ => None,
                    },
                    Operator::Mult => combine_unit_strings(left, right, "*"),
                    Operator::Div => combine_div_unit_strings(left, right),
                    Operator::Pow => {
                        if right.is_some() {
                            self.push_expr(expr, Severity::Error, "exponent must be dimensionless");
                        }
                        // Precise power inference needs value-level exponent extraction and
                        // unit simplification. For now we validate the exponent and return
                        // unknown rather than emitting false incompatibilities.
                        None
                    }
                    _ => {
                        self.push_expr(
                            expr,
                            Severity::Unsupported,
                            format!("binary operator {:?}", binop.op),
                        );
                        None
                    }
                }
            }
            Expr::UnaryOp(unary) => self.infer_expr(&unary.operand),
            Expr::Call(call) => self.infer_call(expr, call),
            Expr::IfExp(ifexp) => {
                let body = self.infer_expr(&ifexp.body);
                let orelse = self.infer_expr(&ifexp.orelse);
                if let (Some(body), Some(orelse)) = (&body, &orelse) {
                    self.check_compatible_expr(expr, body, orelse);
                }
                body.or(orelse)
            }
            Expr::Subscript(subscript) => self.infer_expr(&subscript.value),
            Expr::Attribute(attribute) => {
                if let Expr::Name(base) = attribute.value.as_ref() {
                    let key = format!("{}.{}", base.id, attribute.attr);
                    return self.env.get(&key).cloned();
                }
                None
            }
            Expr::Tuple(tuple) => {
                for element in &tuple.elts {
                    self.infer_expr(element);
                }
                None
            }
            Expr::List(list) => {
                for element in &list.elts {
                    self.infer_expr(element);
                }
                None
            }
            Expr::Compare(compare) => {
                let left = self.infer_expr(&compare.left);
                for comparator in &compare.comparators {
                    let right = self.infer_expr(comparator);
                    if let (Some(left), Some(right)) = (&left, &right) {
                        self.check_compatible_expr(expr, left, right);
                    }
                }
                None
            }
            Expr::Await(await_expr) => self.infer_expr(&await_expr.value),
            other => {
                self.unsupported_expr(other, expr_name(other));
                None
            }
        }
    }

    fn infer_call(&mut self, expr: &Expr, call: &ast::ExprCall) -> Option<String> {
        let name = call_name(&call.func)?;
        if name == "convert" || name == "impunity.convert" {
            if call.args.len() >= 3 {
                return string_constant(&call.args[2]);
            }
        }
        if name == "sum" {
            return call.args.first().and_then(|arg| self.infer_expr(arg));
        }
        if name == "len" || name == "assert" || name == "print" {
            return None;
        }
        if let Some(sig) = self.functions.get(&name).cloned() {
            for (idx, arg) in call.args.iter().enumerate() {
                if let Some(Some(expected)) = sig.params.get(idx) {
                    if let Some(actual) = self.infer_expr(arg) {
                        self.check_compatible_expr(expr, expected, &actual);
                    }
                }
            }
            return sig.ret;
        }
        None
    }

    fn annotation_unit(&mut self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Constant(constant) => match &constant.value {
                Constant::Str(unit) => Some(unit.clone()),
                _ => None,
            },
            Expr::Name(name) => self.aliases.get(name.id.as_str()).cloned(),
            Expr::Subscript(subscript) => {
                if is_annotated_name(&subscript.value) {
                    return annotated_metadata_unit(&subscript.slice);
                }
                // list[Meter], tuple[Meter, Second], etc. Keep first known unit for now.
                self.annotation_unit(&subscript.slice)
            }
            Expr::Tuple(tuple) => tuple
                .elts
                .iter()
                .find_map(|expr| self.annotation_unit(expr)),
            _ => None,
        }
    }

    fn check_compatible(&mut self, stmt: &Stmt, expected: &str, actual: &str) {
        if expected == actual {
            return;
        }
        match self.registry.compatible(expected, actual) {
            Ok(true) => match self.registry.conversion(actual, expected) {
                Ok(conversion) if conversion.is_identity() => {}
                Ok(_) => self.push(
                    stmt,
                    Severity::Error,
                    format!("explicit conversion required {actual} -> {expected}"),
                ),
                Err(err) => self.push(stmt, Severity::Warning, err.to_string()),
            },
            Ok(false) => self.push(
                stmt,
                Severity::Error,
                format!("expected {expected} got {actual}"),
            ),
            Err(err) => self.push(stmt, Severity::Warning, err.to_string()),
        }
    }

    fn check_compatible_expr(&mut self, expr: &Expr, expected: &str, actual: &str) {
        if expected == actual {
            return;
        }
        match self.registry.compatible(expected, actual) {
            Ok(true) => match self.registry.conversion(actual, expected) {
                Ok(conversion) if conversion.is_identity() => {}
                Ok(_) => self.push_expr(
                    expr,
                    Severity::Error,
                    format!("explicit conversion required {actual} -> {expected}"),
                ),
                Err(err) => self.push_expr(expr, Severity::Warning, err.to_string()),
            },
            Ok(false) => self.push_expr(
                expr,
                Severity::Error,
                format!("expected {expected} got {actual}"),
            ),
            Err(err) => self.push_expr(expr, Severity::Warning, err.to_string()),
        }
    }

    fn unsupported(&mut self, stmt: &Stmt, name: &'static str) {
        if self.options.warn_unsupported {
            self.push(
                stmt,
                Severity::Unsupported,
                format!("unsupported AST node {name}"),
            );
        }
    }

    fn unsupported_expr(&mut self, expr: &Expr, name: &'static str) {
        if self.options.warn_unsupported {
            self.push_expr(
                expr,
                Severity::Unsupported,
                format!("unsupported expression {name}"),
            );
        }
    }

    fn push(&mut self, stmt: &Stmt, severity: Severity, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::new(
            self.path.to_path_buf(),
            self.line_for_offset(stmt.start().to_usize()),
            severity,
            message,
        ));
    }

    fn push_expr(&mut self, expr: &Expr, severity: Severity, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::new(
            self.path.to_path_buf(),
            self.line_for_offset(expr.start().to_usize()),
            severity,
            message,
        ));
    }

    fn line_for_offset(&self, offset: usize) -> usize {
        self.source[..offset.min(self.source.len())]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count()
            + 1
    }

    fn bind_target_unknown(&mut self, target: &Expr) {
        if let Some(name) = target_name(target) {
            self.env.remove(&name);
        }
    }
}

fn first_return_expr(suite: &Suite) -> Option<&Expr> {
    for stmt in suite {
        match stmt {
            Stmt::Return(ret) => return ret.value.as_deref(),
            Stmt::If(if_stmt) => {
                if let Some(expr) = first_return_expr(&if_stmt.body) {
                    return Some(expr);
                }
                if let Some(expr) = first_return_expr(&if_stmt.orelse) {
                    return Some(expr);
                }
            }
            _ => {}
        }
    }
    None
}

fn read_fixture_markers(path: &Path, source: &str) -> Vec<Diagnostic> {
    source
        .lines()
        .enumerate()
        .filter_map(|(idx, line)| {
            line.split_once("# impunity:")
                .map(|(_, marker)| parse_marker(path, idx + 1, marker.trim()))
        })
        .collect()
}

fn parse_marker(path: &Path, line: usize, marker: &str) -> Diagnostic {
    let (severity, message) = if marker == "ok" || marker.starts_with("ok ") {
        (
            Severity::Ok,
            marker.strip_prefix("ok").unwrap_or(marker).trim(),
        )
    } else if marker == "warning" || marker.starts_with("warning ") {
        (
            Severity::Warning,
            marker.strip_prefix("warning").unwrap_or(marker).trim(),
        )
    } else if marker == "error" || marker.starts_with("error ") {
        (
            Severity::Error,
            marker.strip_prefix("error").unwrap_or(marker).trim(),
        )
    } else if marker == "unsupported" || marker.starts_with("unsupported ") {
        (
            Severity::Unsupported,
            marker.strip_prefix("unsupported").unwrap_or(marker).trim(),
        )
    } else {
        (Severity::Warning, marker)
    };
    Diagnostic::new(path.to_path_buf(), line, severity, message)
}

fn string_constant(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(value) => Some(value.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn annotated_metadata_unit(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Tuple(tuple) => tuple.elts.last().and_then(string_constant),
        _ => None,
    }
}

fn is_annotated_name(expr: &Expr) -> bool {
    matches!(expr, Expr::Name(name) if name.id.as_str() == "Annotated")
}

fn target_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            if let Expr::Name(base) = attribute.value.as_ref() {
                Some(format!("{}.{}", base.id, attribute.attr))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn call_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            call_name(&attribute.value).map(|base| format!("{base}.{}", attribute.attr))
        }
        _ => None,
    }
}

fn combine_unit_strings(left: Option<String>, right: Option<String>, op: &str) -> Option<String> {
    match (left, right) {
        (Some(left), Some(right)) => Some(format!("{left}{op}{right}")),
        (Some(unit), None) | (None, Some(unit)) => Some(unit),
        _ => None,
    }
}

fn combine_div_unit_strings(left: Option<String>, right: Option<String>) -> Option<String> {
    match (left, right) {
        (Some(left), Some(right)) => Some(format!("{left}/{right}")),
        (Some(unit), None) => Some(unit),
        // Unknown divided by a unit is unknown, not that unit.
        (None, Some(_)) | (None, None) => None,
    }
}

fn merge_envs(
    before: &BTreeMap<String, String>,
    body: &BTreeMap<String, String>,
    orelse: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut merged = before.clone();
    for (name, body_unit) in body {
        if orelse
            .get(name)
            .is_some_and(|else_unit| else_unit == body_unit)
        {
            merged.insert(name.clone(), body_unit.clone());
        }
    }
    merged
}

fn stmt_name(stmt: &Stmt) -> &'static str {
    match stmt {
        Stmt::FunctionDef(_) => "FunctionDef",
        Stmt::AsyncFunctionDef(_) => "AsyncFunctionDef",
        Stmt::ClassDef(_) => "ClassDef",
        Stmt::Return(_) => "Return",
        Stmt::Delete(_) => "Delete",
        Stmt::Assign(_) => "Assign",
        Stmt::TypeAlias(_) => "TypeAlias",
        Stmt::AugAssign(_) => "AugAssign",
        Stmt::AnnAssign(_) => "AnnAssign",
        Stmt::For(_) => "For",
        Stmt::AsyncFor(_) => "AsyncFor",
        Stmt::While(_) => "While",
        Stmt::If(_) => "If",
        Stmt::With(_) => "With",
        Stmt::AsyncWith(_) => "AsyncWith",
        Stmt::Match(_) => "Match",
        Stmt::Raise(_) => "Raise",
        Stmt::Try(_) => "Try",
        Stmt::TryStar(_) => "TryStar",
        Stmt::Assert(_) => "Assert",
        Stmt::Import(_) => "Import",
        Stmt::ImportFrom(_) => "ImportFrom",
        Stmt::Global(_) => "Global",
        Stmt::Nonlocal(_) => "Nonlocal",
        Stmt::Expr(_) => "Expr",
        Stmt::Pass(_) => "Pass",
        Stmt::Break(_) => "Break",
        Stmt::Continue(_) => "Continue",
    }
}

fn expr_name(expr: &Expr) -> &'static str {
    match expr {
        Expr::BoolOp(_) => "BoolOp",
        Expr::NamedExpr(_) => "NamedExpr",
        Expr::BinOp(_) => "BinOp",
        Expr::UnaryOp(_) => "UnaryOp",
        Expr::Lambda(_) => "Lambda",
        Expr::IfExp(_) => "IfExp",
        Expr::Dict(_) => "Dict",
        Expr::Set(_) => "Set",
        Expr::ListComp(_) => "ListComp",
        Expr::SetComp(_) => "SetComp",
        Expr::DictComp(_) => "DictComp",
        Expr::GeneratorExp(_) => "GeneratorExp",
        Expr::Await(_) => "Await",
        Expr::Yield(_) => "Yield",
        Expr::YieldFrom(_) => "YieldFrom",
        Expr::Compare(_) => "Compare",
        Expr::Call(_) => "Call",
        Expr::FormattedValue(_) => "FormattedValue",
        Expr::JoinedStr(_) => "JoinedStr",
        Expr::Constant(_) => "Constant",
        Expr::Attribute(_) => "Attribute",
        Expr::Subscript(_) => "Subscript",
        Expr::Starred(_) => "Starred",
        Expr::Name(_) => "Name",
        Expr::List(_) => "List",
        Expr::Tuple(_) => "Tuple",
        Expr::Slice(_) => "Slice",
    }
}
