//! Statements: assignments, control flow, definitions and imports.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use rustpython_parser::ast::{self, Constant, Expr, Ranged, Stmt};

use super::decorator::target_names;
use super::types::{Env, FunctionKind, Names, Param, ParamKind, Ty, Var, merge};
use super::{Checker, Class, Context, Function, Scope};

/// Libraries known by the checker: their source code is not read.
const LIBRARIES: [&str; 10] = [
    "builtins",
    "collections",
    "dataclasses",
    "functools",
    "impunity",
    "math",
    "numpy",
    "statistics",
    "typing",
    "typing_extensions",
];

/// Loops are visited until the units are stable.
const MAX_ITERATIONS: usize = 3;

impl Checker {
    /// Returns true if the end of the block is never reached.
    pub(super) fn visit_body(&mut self, body: &[Stmt]) -> bool {
        let mut terminated = false;
        for stmt in body {
            if terminated {
                // dead code is still checked, but it does not change the result
                let env = self.ctx.env.clone();
                self.visit_stmt(stmt);
                self.ctx.env = env;
            } else {
                terminated = self.visit_stmt(stmt);
            }
        }
        terminated
    }

    fn visit_stmt(&mut self, stmt: &Stmt) -> bool {
        match stmt {
            Stmt::FunctionDef(def) => self.define_function(
                def.name.as_str(),
                &def.args,
                def.returns.as_deref(),
                &def.decorator_list,
                &def.body,
                def.start().to_usize(),
            ),
            Stmt::AsyncFunctionDef(def) => self.define_function(
                def.name.as_str(),
                &def.args,
                def.returns.as_deref(),
                &def.decorator_list,
                &def.body,
                def.start().to_usize(),
            ),
            Stmt::ClassDef(def) => self.define_class(def),
            Stmt::TypeAlias(alias) => {
                if let Expr::Name(name) = alias.name.as_ref() {
                    let ty = self.annotation(&alias.value);
                    let ty = Ty::Alias(Box::new(ty));
                    self.ctx.env.set(name.id.as_str(), ty, false);
                }
            }
            Stmt::Import(import) => {
                for alias in &import.names {
                    self.import(alias.name.as_str(), alias.asname.as_deref());
                }
            }
            Stmt::ImportFrom(import) => self.import_from(import),

            Stmt::Assign(assign) => {
                let alias = self.alias(&assign.value);
                let known = self.decorated_value(&assign.value);
                let ty = match alias {
                    Some(ty) => ty,
                    None => self.expr(&assign.value),
                };
                for target in &assign.targets {
                    if let Some(known) = &known {
                        self.decorate_target(target, known, &assign.value);
                    }
                    self.assign(target, &ty, &assign.value);
                    self.replace_imported(target);
                    if let Some(known) = &known {
                        self.decorate_assigned(target, known, &assign.value);
                    }
                }
            }
            Stmt::AnnAssign(assign) => self.visit_ann_assign(assign),
            Stmt::AugAssign(assign) => {
                let target = self.expr(&assign.target);
                let known = self.decorated_value(&assign.value);
                let value = self.expr(&assign.value);
                self.decorate_augmented(&assign.target, assign.op, known.as_ref(), &assign.value);
                let ty = self.binop(
                    assign.op,
                    target,
                    value,
                    &assign.target,
                    &assign.value,
                    &assign.value,
                );
                self.assign(&assign.target, &ty, &assign.value);
                self.forget_truth(&assign.target);
            }
            Stmt::Delete(delete) => {
                for target in &delete.targets {
                    match target {
                        Expr::Name(name) => {
                            self.ctx.env.locals.remove(name.id.as_str());
                        }
                        target => {
                            self.expr(target);
                        }
                    }
                }
            }
            Stmt::Global(global) => self.share_names(&global.names),
            Stmt::Nonlocal(nonlocal) => self.share_names(&nonlocal.names),

            Stmt::Expr(expr) => {
                self.expr(&expr.value);
            }
            Stmt::Assert(assert) => {
                self.expr(&assert.test);
                self.optional(assert.msg.as_deref());
            }
            Stmt::Return(ret) => {
                let ty = match ret.value.as_deref() {
                    Some(value) => {
                        let known = self.decorated_value(value);
                        let ty = self.expr(value);
                        if let Some(expected) = self.ctx.expected_return.clone() {
                            if self.ctx.converted_return {
                                self.expect_converted(known.as_ref(), &expected, value);
                            }
                            self.check(&expected, &ty, value, "return value: ");
                        }
                        ty
                    }
                    None => Ty::Other,
                };
                self.ctx.returns.push(ty);
                return true;
            }
            Stmt::Raise(raise) => {
                self.optional(raise.exc.as_deref());
                self.optional(raise.cause.as_deref());
                return true;
            }
            Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => {}

            Stmt::If(stmt) => {
                self.expr(&stmt.test);
                let before = self.ctx.env.clone();
                let body = self.branch(before.clone(), &stmt.body);
                let orelse = self.branch(before, &stmt.orelse);
                return self.merge_branches([body, orelse]);
            }
            Stmt::For(stmt) => self.visit_for(&stmt.target, &stmt.iter, &stmt.body, &stmt.orelse),
            Stmt::AsyncFor(stmt) => {
                self.visit_for(&stmt.target, &stmt.iter, &stmt.body, &stmt.orelse);
            }
            Stmt::While(stmt) => {
                self.visit_loop(&stmt.orelse, |checker| {
                    checker.expr(&stmt.test);
                    checker.visit_body(&stmt.body)
                });
            }
            Stmt::With(stmt) => return self.visit_with(&stmt.items, &stmt.body),
            Stmt::AsyncWith(stmt) => return self.visit_with(&stmt.items, &stmt.body),
            Stmt::Try(stmt) => {
                return self.visit_try(&stmt.body, &stmt.handlers, &stmt.orelse, &stmt.finalbody);
            }
            Stmt::TryStar(stmt) => {
                return self.visit_try(&stmt.body, &stmt.handlers, &stmt.orelse, &stmt.finalbody);
            }
            Stmt::Match(stmt) => return self.visit_match(stmt),
        }
        false
    }

    // --- control flow

    /// State after a block, or None if its end is never reached.
    fn branch(&mut self, env: Env, body: &[Stmt]) -> Option<Env> {
        self.ctx.env = env;
        let terminated = self.visit_body(body);
        (!terminated).then(|| self.ctx.env.clone())
    }

    fn merge_branches(&mut self, branches: impl IntoIterator<Item = Option<Env>>) -> bool {
        match branches.into_iter().flatten().reduce(Env::merge) {
            Some(env) => {
                self.ctx.env = env;
                false
            }
            None => true,
        }
    }

    fn visit_for(&mut self, target: &Expr, iter: &Expr, body: &[Stmt], orelse: &[Stmt]) {
        let element = self.expr(iter).element();
        self.visit_loop(orelse, |checker| {
            checker.assign(target, &element, iter);
            checker.decorate_loop_target(target);
            checker.visit_body(body)
        });
    }

    fn visit_loop(&mut self, orelse: &[Stmt], mut body: impl FnMut(&mut Self) -> bool) {
        let before = self.ctx.env.clone();
        let (returns, yields) = (self.ctx.returns.len(), self.ctx.yields.len());
        let mut start = before.clone();
        let decorator = self.ctx.decorator.clone();
        self.muted += 1;
        for _ in 0..MAX_ITERATIONS {
            self.ctx.env = start.clone();
            body(self);
            let next = before.clone().merge(self.ctx.env.clone());
            self.ctx.returns.truncate(returns);
            self.ctx.yields.truncate(yields);
            if next.locals == start.locals {
                break;
            }
            start = next;
            if self.muted > MAX_ITERATIONS {
                break; // deeply nested loops
            }
        }
        self.muted -= 1;
        self.ctx.decorator = decorator;
        self.ctx.env = start.clone();
        let terminated = body(self);
        // the body may not run at all
        self.ctx.env = if terminated {
            start
        } else {
            start.merge(self.ctx.env.clone())
        };
        self.visit_body(orelse);
    }

    fn visit_with(&mut self, items: &[ast::WithItem], body: &[Stmt]) -> bool {
        for item in items {
            self.expr(&item.context_expr);
            if let Some(target) = &item.optional_vars {
                let ty = Ty::unknown("value of a context manager");
                self.assign(target, &ty, &item.context_expr);
            }
        }
        self.visit_body(body)
    }

    fn visit_try(
        &mut self,
        body: &[Stmt],
        handlers: &[ast::ExceptHandler],
        orelse: &[Stmt],
        finalbody: &[Stmt],
    ) -> bool {
        let before = self.ctx.env.clone();
        let terminated = self.visit_body(body);
        // an exception may happen anywhere in the body
        let interrupted = before.merge(self.ctx.env.clone());
        let terminated = self.visit_body(orelse) || terminated;
        let mut branches = vec![(!terminated).then(|| self.ctx.env.clone())];
        for ast::ExceptHandler::ExceptHandler(handler) in handlers {
            self.ctx.env = interrupted.clone();
            self.optional(handler.type_.as_deref());
            if let Some(name) = &handler.name {
                self.ctx.env.set(name.as_str(), Ty::Other, false);
            }
            let env = self.ctx.env.clone();
            branches.push(self.branch(env, &handler.body));
        }
        let terminated = self.merge_branches(branches);
        if terminated {
            self.ctx.env = interrupted;
        }
        self.visit_body(finalbody) || terminated
    }

    fn visit_match(&mut self, stmt: &ast::StmtMatch) -> bool {
        let subject = self.expr(&stmt.subject);
        let before = self.ctx.env.clone();
        let mut branches = Vec::new();
        let mut exhaustive = false;
        for case in &stmt.cases {
            self.ctx.env = before.clone();
            self.bind_pattern(&case.pattern, &subject);
            self.optional(case.guard.as_deref());
            let env = self.ctx.env.clone();
            branches.push(self.branch(env, &case.body));
            exhaustive |= case.guard.is_none() && is_wildcard(&case.pattern);
        }
        if !exhaustive {
            branches.push(Some(before));
        }
        self.merge_branches(branches)
    }

    fn bind_pattern(&mut self, pattern: &ast::Pattern, ty: &Ty) {
        match pattern {
            ast::Pattern::MatchValue(value) => {
                let value_ty = self.expr(&value.value);
                self.compare(ty, &value_ty, &value.value);
            }
            ast::Pattern::MatchSingleton(_) => {}
            ast::Pattern::MatchSequence(sequence) => {
                let patterns = &sequence.patterns;
                let star = patterns
                    .iter()
                    .position(|pattern| matches!(pattern, ast::Pattern::MatchStar(_)));
                let types = unpack(ty, patterns.len(), star);
                for (pattern, ty) in patterns.iter().zip(types) {
                    self.bind_pattern(pattern, &ty);
                }
            }
            ast::Pattern::MatchMapping(mapping) => {
                let value = match ty {
                    Ty::Map(value) => (**value).clone(),
                    _ => Ty::unknown("value matched in a mapping"),
                };
                for pattern in &mapping.patterns {
                    self.bind_pattern(pattern, &value);
                }
                if let Some(rest) = &mapping.rest {
                    let ty = Ty::Map(Box::new(value));
                    self.ctx.env.set(rest.as_str(), ty, false);
                }
            }
            ast::Pattern::MatchClass(class) => {
                let instance = match self.expr(&class.cls) {
                    Ty::Class(id) => Ty::Instance(id),
                    // case float(x)
                    Ty::External(_) => ty.clone(),
                    _ => Ty::unknown("object matched by its class"),
                };
                for (i, pattern) in class.patterns.iter().enumerate() {
                    let ty = match &instance {
                        Ty::Instance(id) => match self.fields(*id).get(i) {
                            Some((_, ty)) => ty.clone(),
                            None => Ty::unknown("object matched by position"),
                        },
                        ty => ty.clone(),
                    };
                    self.bind_pattern(pattern, &ty);
                }
                for (name, pattern) in class.kwd_attrs.iter().zip(&class.kwd_patterns) {
                    let ty = self.attribute(&instance, name.as_str());
                    self.bind_pattern(pattern, &ty);
                }
            }
            ast::Pattern::MatchStar(star) => {
                if let Some(name) = &star.name {
                    self.ctx.env.set(name.as_str(), ty.clone(), false);
                }
            }
            ast::Pattern::MatchAs(pattern) => {
                if let Some(inner) = &pattern.pattern {
                    self.bind_pattern(inner, ty);
                }
                if let Some(name) = &pattern.name {
                    self.ctx.env.set(name.as_str(), ty.clone(), false);
                }
            }
            ast::Pattern::MatchOr(or) => {
                let before = self.ctx.env.clone();
                let mut branches = Vec::new();
                for pattern in &or.patterns {
                    self.ctx.env = before.clone();
                    self.bind_pattern(pattern, ty);
                    branches.push(Some(self.ctx.env.clone()));
                }
                self.merge_branches(branches);
            }
        }
    }

    // --- assignments

    fn visit_ann_assign(&mut self, assign: &ast::StmtAnnAssign) {
        let expected = self.annotation(&assign.annotation);
        if let (Some(value), Expr::Name(target)) = (&assign.value, assign.target.as_ref()) {
            // Meter: TypeAlias = Annotated[float, "m"]
            if let Some(alias) = self.alias(value) {
                self.ctx.env.set(target.id.as_str(), alias, false);
                return;
            }
        }
        let belief = match &expected {
            Ty::Quantity(unit) if self.is_plain_unit(&assign.annotation) => Some(unit.clone()),
            _ => None,
        };
        let ty = match &assign.value {
            Some(value) => {
                let known = self.decorated_value(value);
                let ty = self.expr(value);
                if belief.is_some() {
                    self.expect_converted(known.as_ref(), &expected, value);
                }
                self.check(&expected, &ty, value, "");
                // x: float = altitude is still an altitude
                if expected.is_informative() {
                    expected
                } else {
                    ty
                }
            }
            None => expected,
        };
        let declared = ty.is_informative() && {
            // the unit comes from the annotation, not from the value
            self.muted += 1;
            let declared = self.annotation(&assign.annotation).is_informative();
            self.muted -= 1;
            declared
        };
        if let (Scope::Module, Some(unit), Expr::Name(name)) =
            (self.ctx.scope, &belief, assign.target.as_ref())
        {
            let annotated = &mut self.modules[self.ctx.module].annotated;
            let position = assign.start().to_usize();
            annotated.insert(name.id.to_string(), (position, unit.clone()));
            self.modules[self.ctx.module]
                .imported
                .remove(name.id.as_str());
        }
        self.declare(&assign.target, belief, None);
        match assign.target.as_ref() {
            Expr::Name(name) => {
                let name = name.id.as_str();
                self.ctx.env.set(name, ty.clone(), declared);
                if let Scope::Class(id) = self.ctx.scope {
                    self.classes[id].fields.push((name.to_string(), ty));
                }
            }
            Expr::Attribute(attribute) => {
                if let Ty::Instance(id) = self.expr(&attribute.value) {
                    let name = attribute.attr.to_string();
                    self.classes[id]
                        .attributes
                        .insert(name, Var { ty, declared });
                }
            }
            target => {
                self.expr(target);
            }
        }
    }

    pub(super) fn assign(&mut self, target: &Expr, ty: &Ty, node: &Expr) {
        match target {
            Expr::Name(name) => {
                let name = name.id.as_str();
                match self.ctx.env.locals.get(name) {
                    Some(var) if var.declared => {
                        let expected = var.ty.clone();
                        self.check(&expected, ty, node, "");
                    }
                    _ => self.ctx.env.set(name, ty.clone(), false),
                }
            }
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                let star = elts.iter().position(|elt| matches!(elt, Expr::Starred(_)));
                let types = unpack(ty, elts.len(), star);
                for (i, (target, ty)) in elts.iter().zip(types).enumerate() {
                    let node = match node {
                        Expr::Tuple(tuple) if tuple.elts.len() == elts.len() => &tuple.elts[i],
                        _ => node,
                    };
                    self.assign(target, &ty, node);
                }
            }
            Expr::Starred(starred) => self.assign(&starred.value, ty, node),
            Expr::Attribute(attribute) => {
                let name = attribute.attr.as_str();
                let Ty::Instance(id) = self.expr(&attribute.value) else {
                    return;
                };
                match self.class_attribute(id, name) {
                    Some(var) if var.declared => self.check(&var.ty, ty, node, ""),
                    Some(Var {
                        ty: Ty::Function(_),
                        ..
                    }) => {} // property
                    previous => {
                        let ty = match previous {
                            Some(var) => merge(var.ty, ty.clone()),
                            None => ty.clone(),
                        };
                        let var = Var {
                            ty,
                            declared: false,
                        };
                        self.classes[id].attributes.insert(name.to_string(), var);
                    }
                }
            }
            Expr::Subscript(subscript) => {
                self.expr(&subscript.slice);
                let container = self.expr(&subscript.value);
                match (&container, subscript.value.as_ref()) {
                    (Ty::Quantity(_), _) => self.check(&container, ty, node, ""),
                    (Ty::Seq(item) | Ty::Map(item), _) if item.is_informative() => {
                        self.check(item, ty, node, "");
                    }
                    // numpy.zeros(n), [] or {}: the unit comes with the values
                    (Ty::Number, Expr::Name(name)) if ty.is_informative() => {
                        self.ctx.env.set(name.id.as_str(), ty.scalar(), false);
                    }
                    (Ty::Seq(item), Expr::Name(name)) if **item == Ty::Number => {
                        let ty = Ty::Seq(Box::new(ty.clone()));
                        self.ctx.env.set(name.id.as_str(), ty, false);
                    }
                    (Ty::Map(item), Expr::Name(name)) if **item == Ty::Number => {
                        let ty = Ty::Map(Box::new(ty.clone()));
                        self.ctx.env.set(name.id.as_str(), ty, false);
                    }
                    _ => {}
                }
            }
            target => {
                self.expr(target);
            }
        }
    }

    fn share_names(&mut self, names: &[ast::Identifier]) {
        for name in names {
            let name = name.as_str();
            self.share_global(name);
            if let Some(var) = self.ctx.env.outer.get(name).cloned() {
                self.ctx.env.locals.insert(name.to_string(), var);
            }
        }
    }

    // --- definitions

    fn define_function(
        &mut self,
        name: &str,
        args: &ast::Arguments,
        returns: Option<&Expr>,
        decorators: &[Expr],
        body: &[Stmt],
        start: usize,
    ) {
        let class = match self.ctx.scope {
            Scope::Class(id) => Some(id),
            _ => None,
        };
        let mut kind = match class {
            Some(_) if name == "__new__" || name == "__init_subclass__" => {
                FunctionKind::ClassMethod
            }
            Some(_) => FunctionKind::Method,
            None => FunctionKind::Plain,
        };
        for decorator in decorators {
            self.expr(decorator);
            let text = match decorator {
                Expr::Name(name) => name.id.as_str(),
                Expr::Attribute(attribute) => attribute.attr.as_str(),
                _ => "",
            };
            match text {
                "staticmethod" => kind = FunctionKind::Plain,
                "classmethod" => kind = FunctionKind::ClassMethod,
                "property" | "cached_property" => kind = FunctionKind::Property,
                // other methods of a property: the getter tells the unit
                "setter" | "deleter" => kind = FunctionKind::Method,
                _ => {}
            }
        }

        let mut params = self.parameters(args);
        if let (Some(class), Some(first)) = (class, params.first_mut()) {
            match kind {
                FunctionKind::Plain => {}
                FunctionKind::ClassMethod => first.ty = Ty::Class(class),
                _ => first.ty = Ty::Instance(class),
            }
        }

        let mut decorated = self.is_decorated(decorators);
        // @impunity(ignore=True) excludes a method or a nested function
        let excluded = decorators
            .iter()
            .any(|decorator| self.decorator(decorator) == Some(false));
        let mut enclosing = None;
        if let Some(class) = class {
            decorated |= self.classes[class].decorated && !excluded;
        } else if !excluded && self.ctx.scope == Scope::Function {
            enclosing = self.ctx.decorator.clone();
            decorated |= enclosing.is_some();
        }
        let converted_return = returns.is_some_and(|returns| self.is_plain_unit(returns));
        let declared = returns
            .map(|returns| self.annotation(returns))
            .filter(Ty::is_informative);
        let id = self.functions.len();
        self.functions.push(Function {
            name: name.to_string(),
            module: self.ctx.module,
            params,
            declared,
            inferred: None,
            in_progress: false,
            kind,
            closure: match self.ctx.scope {
                Scope::Module => None,
                Scope::Class(_) => self.ctx.closure.clone(),
                Scope::Function => Some(self.ctx.env.flatten()),
            },
            body: Rc::new(body.to_vec()),
            start,
            enclosing,
            decorated,
            registered: decorated && self.ctx.scope == Scope::Module,
            converted_return,
        });
        let is_accessor = decorators.iter().any(|decorator| {
            matches!(decorator, Expr::Attribute(a) if matches!(a.attr.as_str(), "setter" | "deleter"))
        });
        if !is_accessor {
            self.ctx.env.set(name, Ty::Function(id), false);
        }
        if self.muted == 0 {
            self.ctx.deferred.push(id);
        }
    }

    pub(super) fn parameters(&mut self, args: &ast::Arguments) -> Vec<Param> {
        let mut params = Vec::new();
        let regular = [
            (&args.posonlyargs, ParamKind::PositionalOnly),
            (&args.args, ParamKind::Regular),
        ];
        for (args, kind) in regular {
            for arg in args {
                params.push(self.parameter(&arg.def, arg.default.as_deref(), kind));
            }
        }
        if let Some(arg) = &args.vararg {
            params.push(self.parameter(arg, None, ParamKind::VarPositional));
        }
        for arg in &args.kwonlyargs {
            params.push(self.parameter(&arg.def, arg.default.as_deref(), ParamKind::KeywordOnly));
        }
        if let Some(arg) = &args.kwarg {
            params.push(self.parameter(arg, None, ParamKind::VarKeyword));
        }
        params
    }

    fn parameter(&mut self, arg: &ast::Arg, default: Option<&Expr>, kind: ParamKind) -> Param {
        let name = arg.arg.to_string();
        let ty = match arg.annotation.as_deref() {
            Some(annotation) => self.annotation(annotation),
            None => Ty::unknown(""),
        };
        let ty = match ty {
            Ty::Unknown(_) => Ty::unknown(format!("`{name}` has no unit annotation")),
            ty => ty,
        };
        if let Some(default) = default {
            let actual = self.expr(default);
            self.check(
                &ty,
                &actual,
                default,
                &format!("default value of `{name}`: "),
            );
        }
        let converted = match arg.annotation.as_deref() {
            Some(annotation) => self.is_plain_unit(annotation),
            None => false,
        };
        Param {
            name,
            ty,
            kind,
            converted,
            annotated: arg.annotation.is_some(),
        }
    }

    fn define_class(&mut self, def: &ast::StmtClassDef) {
        let bases = def.bases.iter().map(|base| self.expr(base)).collect();
        for keyword in &def.keywords {
            self.expr(&keyword.value);
        }
        let mut is_dataclass = false;
        for decorator in &def.decorator_list {
            self.expr(decorator);
            let head = match decorator {
                Expr::Call(call) => call.func.as_ref(),
                head => head,
            };
            is_dataclass |= match head {
                Expr::Name(name) => name.id.as_str() == "dataclass",
                Expr::Attribute(attribute) => attribute.attr.as_str() == "dataclass",
                _ => false,
            };
        }

        let decorated = self.is_decorated(&def.decorator_list);
        let (units, declared_units) = self.attribute_units(&def.body);
        let id = self.classes.len();
        self.classes.push(Class {
            name: def.name.to_string(),
            bases,
            attributes: Names::new(),
            fields: Vec::new(),
            is_dataclass,
            initialized: false,
            units,
            declared_units,
            decorated,
        });
        self.ctx.env.set(def.name.as_str(), Ty::Class(id), false);
        self.sync_globals();

        let outer = self.ctx.env.flatten();
        let closure = match self.ctx.scope {
            Scope::Module => None,
            Scope::Class(_) => self.ctx.closure.clone(),
            Scope::Function => Some(outer.clone()),
        };
        let env = Env {
            locals: Names::new(),
            outer,
        };
        let mut ctx = Context::new(self.ctx.module, Scope::Class(id), env);
        ctx.closure = closure;
        let saved = std::mem::replace(&mut self.ctx, ctx);
        self.visit_body(&def.body);
        let ctx = std::mem::replace(&mut self.ctx, saved);
        // keep the attributes found by methods called in the body
        for (name, var) in ctx.env.locals {
            self.classes[id].attributes.insert(name, var);
        }
        self.ctx.deferred.extend(ctx.deferred);
    }

    /// Attribute of a class or of one of its bases.
    pub(super) fn class_attribute(&mut self, id: usize, name: &str) -> Option<Var> {
        let mut pending = vec![id];
        let mut visited = Vec::new();
        while let Some(id) = pending.pop() {
            if visited.contains(&id) {
                continue;
            }
            visited.push(id);
            if !self.classes[id].attributes.contains_key(name) {
                self.initialize(id);
            }
            if let Some(var) = self.classes[id].attributes.get(name) {
                return Some(var.clone());
            }
            let bases = self.classes[id].bases.iter().rev();
            pending.extend(bases.filter_map(|base| match base {
                Ty::Class(id) => Some(*id),
                _ => None,
            }));
        }
        None
    }

    /// Find the attributes set by the constructor.
    fn initialize(&mut self, id: usize) {
        if self.classes[id].initialized {
            return;
        }
        self.classes[id].initialized = true;
        for name in ["__init__", "__post_init__"] {
            if let Some(Var {
                ty: Ty::Function(function),
                ..
            }) = self.classes[id].attributes.get(name)
            {
                let function = *function;
                self.muted += 1;
                self.run_function(function);
                self.muted -= 1;
            }
        }
    }

    /// Arguments of the constructor of a dataclass.
    pub(super) fn fields(&self, id: usize) -> Vec<(String, Ty)> {
        let mut fields: Vec<(String, Ty)> = Vec::new();
        self.collect_fields(id, &mut fields, 0);
        fields
    }

    fn collect_fields(&self, id: usize, fields: &mut Vec<(String, Ty)>, depth: usize) {
        if depth > 20 {
            return;
        }
        for base in &self.classes[id].bases {
            if let Ty::Class(base) = base {
                self.collect_fields(*base, fields, depth + 1);
            }
        }
        for (name, ty) in &self.classes[id].fields {
            match fields.iter_mut().find(|(field, _)| field == name) {
                Some(field) => field.1 = ty.clone(),
                None => fields.push((name.clone(), ty.clone())),
            }
        }
    }

    // --- imports

    fn import(&mut self, name: &str, asname: Option<&str>) {
        let first = name.split('.').next().unwrap_or(name);
        let (bound, full) = match asname {
            Some(asname) => (asname, name),
            None => (first, first),
        };
        let ty = self.find_module(0, full);
        self.ctx.env.set(bound, ty, false);
    }

    fn import_from(&mut self, import: &ast::StmtImportFrom) {
        let level = import.level.map_or(0, |level| level.to_usize());
        let name = import.module.as_ref().map_or("", |name| name.as_str());
        let module = self.find_module(level, name);
        let position = import.start().to_usize();
        for alias in &import.names {
            if alias.name.as_str() == "*" {
                if let Ty::Module(id) = module {
                    let names: Vec<String> = self.modules[id].annotated.keys().cloned().collect();
                    for name in names.iter().filter(|name| !name.starts_with('_')) {
                        self.import_unit(id, name, name, position);
                    }
                    for (name, var) in self.modules[id].globals.clone().iter() {
                        if !name.starts_with('_') {
                            self.ctx.env.locals.insert(name.clone(), var.clone());
                        }
                    }
                }
                continue;
            }
            let bound = alias.asname.as_ref().unwrap_or(&alias.name);
            let var = match module {
                // keep track of declared units
                Ty::Module(id) => self.modules[id].globals.get(alias.name.as_str()).cloned(),
                _ => None,
            };
            let var = var.unwrap_or_else(|| Var {
                ty: self.attribute(&module, alias.name.as_str()),
                declared: false,
            });
            self.ctx.env.locals.insert(bound.to_string(), var);
            if let Ty::Module(id) = module {
                self.import_unit(id, alias.name.as_str(), bound.as_str(), position);
            }
        }
    }

    /// The decorator knows the unit of `from module import name`, but only at
    /// the top level of a module.
    fn import_unit(&mut self, from: usize, name: &str, bound: &str, position: usize) {
        if self.ctx.scope != Scope::Module {
            return;
        }
        let Some((_, unit)) = self.modules[from].annotated.get(name).cloned() else {
            return;
        };
        let module = &mut self.modules[self.ctx.module];
        // its own annotations come first
        if !module.annotated.contains_key(bound) || module.imported.contains(bound) {
            module.annotated.insert(bound.to_string(), (position, unit));
            module.imported.insert(bound.to_string());
        }
    }

    /// `name = value` after `from module import name`
    fn replace_imported(&mut self, target: &Expr) {
        if self.ctx.scope != Scope::Module {
            return;
        }
        let mut names = Vec::new();
        target_names(target, &mut names);
        let module = &mut self.modules[self.ctx.module];
        for name in names {
            if module.imported.remove(&name) {
                module.annotated.remove(&name);
            }
        }
    }

    fn find_module(&mut self, level: usize, name: &str) -> Ty {
        let external = Ty::External(name.into());
        let first = name.split('.').next().unwrap_or(name);
        if level == 0 && LIBRARIES.contains(&first) {
            return external;
        }
        let path = self.modules[self.ctx.module].path.clone();
        let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
        let roots: Vec<PathBuf> = if level > 0 {
            folder
                .ancestors()
                .nth(level - 1)
                .map(Path::to_path_buf)
                .into_iter()
                .collect()
        } else {
            // the folder which contains the top level package
            let root = folder
                .ancestors()
                .find(|folder| !folder.join("__init__.py").exists())
                .unwrap_or(&folder)
                .to_path_buf();
            let mut roots = vec![root];
            roots.extend(self.options.search_paths.iter().cloned());
            roots
        };
        for root in roots {
            let target = name.split('.').filter(|part| !part.is_empty());
            let target = target.fold(root, |path, part| path.join(part));
            if let Some(path) = module_file(&target) {
                self.sync_globals();
                return match self.load_module(&path) {
                    Some(id) => Ty::Module(id),
                    None => Ty::unknown(format!("module `{name}` cannot be analyzed")),
                };
            }
        }
        external
    }

    /// A module in a package, e.g. `a.b` after `import a`.
    pub(super) fn submodule(&mut self, id: usize, name: &str) -> Option<Ty> {
        let path = &self.modules[id].path;
        if path.file_stem()? != "__init__" {
            return None;
        }
        let file = module_file(&path.parent()?.join(name))?;
        self.sync_globals();
        self.load_module(&file).map(Ty::Module)
    }
}

/// Source file of a module: the code is preferred to the stubs.
fn module_file(target: &Path) -> Option<PathBuf> {
    let name = target.file_name()?.to_string_lossy().into_owned();
    [
        target.join("__init__.py"),
        target.with_file_name(format!("{name}.py")),
        target.with_file_name(format!("{name}.pyi")),
    ]
    .into_iter()
    .find(|file| file.is_file())
}

fn is_wildcard(pattern: &ast::Pattern) -> bool {
    match pattern {
        ast::Pattern::MatchAs(pattern) => pattern.pattern.as_deref().is_none_or(is_wildcard),
        ast::Pattern::MatchOr(or) => or.patterns.iter().any(is_wildcard),
        _ => false,
    }
}

/// Types of `count` targets, one of them being possibly starred.
fn unpack(ty: &Ty, count: usize, star: Option<usize>) -> Vec<Ty> {
    if let (Ty::Tuple(items), None) = (ty, star)
        && items.len() == count
    {
        return items.clone();
    }
    if let (Ty::Tuple(items), Some(star)) = (ty, star)
        && items.len() + 1 >= count
    {
        let rest = star..items.len() + 1 - (count - star);
        let mut types = items[..star].to_vec();
        let middle = Ty::Tuple(items[rest.clone()].to_vec());
        types.push(Ty::Seq(Box::new(middle.element())));
        types.extend_from_slice(&items[rest.end..]);
        return types;
    }
    let element = ty.element();
    (0..count)
        .map(|i| {
            if Some(i) == star {
                Ty::Seq(Box::new(element.clone()))
            } else {
                element.clone()
            }
        })
        .collect()
}

pub(super) fn string(node: &Expr) -> Option<&str> {
    match node {
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(text) => Some(text),
            _ => None,
        },
        _ => None,
    }
}
