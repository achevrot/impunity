//! What the Python decorator `@impunity` does at runtime.
//!
//! The decorator converts compatible units in some places only, and its own
//! inference is simpler than the one of the checker: it may be wrong about the
//! unit of a value. This module follows both the unit that the decorator
//! believes in and the real one, as the value may have been converted before.
//! A conversion is trusted only if they are the same.
//!
//! It mirrors `get_node_unit` in `src/impunity/visitor.py`.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use rustpython_parser::ast::{self, Constant, Expr, Operator, Ranged};

use super::expressions::constant;
use super::types::{ParamKind, Ty, same_unit};
use super::{Checker, Function};
use crate::units::UnitDef;

type Unit = Rc<UnitDef>;

/// Places where the decorator may convert a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Place {
    /// The right operand of an addition or a subtraction.
    Operand,
    /// A value which is assigned, returned, or an argument.
    Value,
}

#[derive(Debug, Clone)]
pub(super) struct Known {
    /// The unit according to the decorator.
    belief: Option<Unit>,
    /// The real unit, after the conversions. None: the same as in the checker.
    truth: Option<Ty>,
    /// The decorator has already seen this variable.
    tracked: bool,
}

impl Known {
    fn new(belief: Option<Unit>, truth: Ty) -> Self {
        Self {
            belief,
            truth: Some(truth),
            tracked: true,
        }
    }

    fn unit(ty: &Ty) -> Option<Unit> {
        match ty {
            Ty::Quantity(unit) => Some(unit.clone()),
            _ => None,
        }
    }

    fn truth(&self) -> Ty {
        self.truth.clone().unwrap_or_else(|| Ty::unknown(""))
    }

    /// The unit, if the decorator is right.
    fn right(&self) -> Option<&Unit> {
        match (&self.belief, &self.truth) {
            (Some(belief), Some(Ty::Quantity(truth))) if same_unit(belief, truth) => Some(belief),
            _ => None,
        }
    }

    /// Is the value in the expected unit once the decorator has converted it?
    fn converts_to(&self, expected: &Ty) -> bool {
        let Ty::Quantity(expected) = expected else {
            return false;
        };
        let unit = match (self.right(), &self.truth) {
            (Some(unit), _) => unit,
            // left as it is, with the right unit thanks to earlier conversions
            (None, Some(Ty::Quantity(truth))) if self.belief.is_none() => {
                return same_unit(truth, expected);
            }
            _ => return false,
        };
        let literal = |unit: &UnitDef| unit.symbol == "dimensionless";
        same_unit(unit, expected)
            || unit.compatible_with(expected) && !literal(unit) && !literal(expected)
    }
}

/// State of the decorator in the current function.
#[derive(Debug, Clone)]
pub(super) struct Decorator {
    /// The decorator does not know what is defined later in the file.
    start: usize,
    names: BTreeMap<String, Known>,
    converted: HashSet<(usize, usize, Place)>,
}

fn key(node: &Expr, place: Place) -> (usize, usize, Place) {
    (node.start().to_usize(), node.end().to_usize(), place)
}

impl Decorator {
    pub(super) fn new(function: &Function) -> Self {
        let mut names = BTreeMap::new();
        for param in &function.params {
            let belief = match param.kind {
                ParamKind::Regular if param.converted => Known::unit(&param.ty),
                _ => None,
            };
            let known = Known {
                belief,
                truth: None,
                tracked: param.kind == ParamKind::Regular,
            };
            names.insert(param.name.clone(), known);
        }
        Self {
            start: function.start,
            names,
            converted: HashSet::new(),
        }
    }

    pub(super) fn converts(&self, node: &Expr, place: Place) -> bool {
        self.converted.contains(&key(node, place))
    }

    fn mark(&mut self, node: &Expr, place: Place, converted: bool) {
        if converted {
            self.converted.insert(key(node, place));
        } else {
            self.converted.remove(&key(node, place));
        }
    }
}

impl Checker {
    /// Does the decorator of this function convert the units?
    pub(super) fn is_decorated(&mut self, decorators: &[Expr]) -> bool {
        decorators
            .iter()
            .any(|decorator| self.decorator(decorator) == Some(true))
    }

    /// None for other decorators, false if `@impunity` converts nothing.
    pub(super) fn decorator(&mut self, decorator: &Expr) -> Option<bool> {
        let (head, keywords): (&Expr, &[ast::Keyword]) = match decorator {
            Expr::Call(call) => (&call.func, &call.keywords),
            head => (head, &[]),
        };
        match self.silently(|checker| checker.expr(head)) {
            Ty::External(name) if name.as_ref() == "impunity.impunity" => {}
            _ => return None,
        }
        Some(keywords.iter().all(|keyword| {
            let value = match &keyword.value {
                Expr::Constant(constant) => &constant.value,
                _ => return false,
            };
            match keyword.arg.as_ref().map(|name| name.as_str()) {
                Some("ignore" | "ignore_methods") => *value == Constant::Bool(false),
                Some("rewrite") => matches!(value, Constant::Bool(true) | Constant::Str(_)),
                Some("ignore_warnings") => true,
                _ => false,
            }
        }))
    }

    /// The decorator looks at the first level of annotations: it does not
    /// convert to `Optional[...]` for instance.
    pub(super) fn is_plain_unit(&mut self, annotation: &Expr) -> bool {
        match annotation {
            Expr::Name(_) | Expr::Attribute(_) => true,
            Expr::Subscript(subscript) => match subscript.value.as_ref() {
                Expr::Name(name) => name.id.as_str() == "Annotated",
                Expr::Attribute(attribute) => attribute.attr.as_str() == "Annotated",
                _ => false,
            },
            Expr::Constant(constant) => match &constant.value {
                Constant::Str(text) => self.registry.parse_unit(text).is_ok(),
                _ => false,
            },
            _ => false,
        }
    }

    fn silently<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> T {
        let env = self.ctx.env.clone();
        let decorator = self.ctx.decorator.take();
        self.muted += 1;
        let result = run(self);
        self.muted -= 1;
        self.ctx.decorator = decorator;
        self.ctx.env = env;
        result
    }

    /// Unit of an expression, with the variables as they really are.
    fn real_type(&mut self, node: &Expr) -> Ty {
        let names = match &self.ctx.decorator {
            Some(decorator) => decorator.names.clone(),
            None => return self.silently(|checker| checker.expr(node)),
        };
        self.silently(|checker| {
            for (name, known) in names {
                if let Some(ty) = known.truth {
                    checker.ctx.env.set(&name, ty, false);
                }
            }
            checker.expr(node)
        })
    }

    /// The decorator visits a value: conversions in there are marked.
    pub(super) fn decorated_value(&mut self, node: &Expr) -> Option<Known> {
        self.ctx.decorator.as_ref()?;
        Some(self.known(node))
    }

    fn known(&mut self, node: &Expr) -> Known {
        let belief = match node {
            Expr::Name(name) => self.believed_name(name.id.as_str()),
            Expr::Attribute(attribute) => {
                let name = attribute.attr.as_str();
                let base = self.silently(|checker| checker.expr(&attribute.value));
                let local = self.ctx.decorator.as_ref();
                match (local.and_then(|d| d.names.get(name)), base) {
                    // h and self.h are the same for the decorator
                    (Some(known), _) => known.belief.clone(),
                    (None, Ty::Module(id)) => {
                        self.modules[id].annotated.get(name).map(|(_, u)| u.clone())
                    }
                    _ => None,
                }
            }
            Expr::Subscript(subscript) => self.known(&subscript.value).belief,
            Expr::Call(call) => match self.registered(&call.func) {
                Some(id) if self.functions[id].converted_return => {
                    self.functions[id].declared.as_ref().and_then(Known::unit)
                }
                _ => None,
            },
            Expr::IfExp(ifexp) => {
                let (body, orelse) = (self.known(&ifexp.body), self.known(&ifexp.orelse));
                let same = match (&body.belief, &orelse.belief) {
                    (Some(a), Some(b)) => a.symbol == b.symbol,
                    _ => false,
                };
                let real = body.right().is_some() && orelse.right().is_some();
                let belief = body.belief.filter(|_| same);
                return match belief {
                    Some(unit) if real => Known::new(Some(unit.clone()), Ty::Quantity(unit)),
                    belief => Known::new(belief, self.real_type(node)),
                };
            }
            Expr::BinOp(binop) => match binop.op {
                Operator::Add | Operator::Sub => return self.known_sum(binop, node),
                Operator::Mult | Operator::Div => return self.known_product(binop, node),
                Operator::Pow => return self.known_power(binop, node),
                Operator::Mod => {
                    let (left, right) = (self.known(&binop.left), self.known(&binop.right));
                    let truth = self.silent_binop(binop, &left, &right, node);
                    return Known::new(left.belief, truth);
                }
                _ => None,
            },
            _ => None,
        };
        let truth = self.real_type(node).scalar();
        Known::new(belief, truth)
    }

    fn believed_name(&self, name: &str) -> Option<Unit> {
        let decorator = self.ctx.decorator.as_ref()?;
        if let Some(known) = decorator.names.get(name)
            && known.tracked
        {
            return known.belief.clone();
        }
        let annotated = &self.modules[self.ctx.module].annotated;
        annotated
            .get(name)
            .filter(|(offset, _)| *offset < decorator.start)
            .map(|(_, unit)| unit.clone())
    }

    fn silent_binop(
        &mut self,
        binop: &ast::ExprBinOp,
        left: &Known,
        right: &Known,
        node: &Expr,
    ) -> Ty {
        let (a, b) = (left.truth(), right.truth());
        self.silently(|checker| checker.binop(binop.op, a, b, &binop.left, &binop.right, node))
    }

    fn known_sum(&mut self, binop: &ast::ExprBinOp, node: &Expr) -> Known {
        let (left, right) = (self.known(&binop.left), self.known(&binop.right));
        let mut converted = false;
        let known = match (&left.belief, &right.belief) {
            (Some(a), Some(b)) if a.compatible_with(b) => {
                // the factor is wrong if there is an offset
                let linear = a.offset == 0.0 && b.offset == 0.0;
                converted = linear && left.right().is_some() && right.right().is_some();
                let truth = if converted {
                    Ty::Quantity(a.clone())
                } else {
                    Ty::unknown("")
                };
                Known::new(Some(a.clone()), truth)
            }
            (Some(_), Some(_)) => Known::new(self.parsed("dimensionless"), Ty::unknown("")),
            (a, b) => {
                let truth = match (left.truth(), right.truth()) {
                    (Ty::Quantity(a), Ty::Quantity(b)) if !same_unit(&a, &b) => Ty::unknown(""),
                    _ => self.silent_binop(binop, &left, &right, node),
                };
                Known::new(a.clone().or(b.clone()), truth)
            }
        };
        if let Some(decorator) = &mut self.ctx.decorator {
            decorator.mark(node, Place::Operand, converted);
        }
        known
    }

    fn known_product(&mut self, binop: &ast::ExprBinOp, node: &Expr) -> Known {
        let (left, mut right) = (self.known(&binop.left), self.known(&binop.right));
        let divides = binop.op == Operator::Div;
        let belief = match (&left.belief, &right.belief) {
            (Some(a), Some(b)) if a.compatible_with(b) => {
                // the right operand is converted first
                right.truth = match right.right() {
                    Some(_) => Some(Ty::Quantity(a.clone())),
                    None => Some(Ty::unknown("")),
                };
                if divides {
                    self.parsed("dimensionless")
                } else {
                    a.mul(a).ok().map(Rc::new)
                }
            }
            (Some(a), Some(b)) => {
                let unit = if divides { a.div(b) } else { a.mul(b) };
                unit.ok().map(Rc::new)
            }
            (None, Some(b)) if divides => {
                let one = self.parsed("dimensionless");
                one.and_then(|one| one.div(b).ok()).map(Rc::new)
            }
            (a, b) => a.clone().or(b.clone()),
        };
        let truth = self.silent_binop(binop, &left, &right, node);
        // 2 * x / x: a number is the same as a quantity without unit
        Known::new(belief, self.as_ratio(truth))
    }

    fn known_power(&mut self, binop: &ast::ExprBinOp, node: &Expr) -> Known {
        let (base, exponent) = (self.known(&binop.left), self.known(&binop.right));
        let value = constant(&binop.right);
        let simple = match binop.right.as_ref() {
            Expr::Constant(_) => true,
            Expr::BinOp(exponent) => {
                matches!(*exponent.left, Expr::Constant(_))
                    && matches!(*exponent.right, Expr::Constant(_))
            }
            _ => false,
        };
        let belief = match (&base.belief, value) {
            (Some(unit), _) if unit.symbol == "dimensionless" => Some(unit.clone()),
            (Some(unit), Some(value)) if simple && exponent.belief.is_none() => {
                unit.pow(value).ok().map(Rc::new)
            }
            _ => None,
        };
        let (a, b) = (base.truth(), exponent.truth());
        let truth = self.silently(|checker| checker.power(a, b, value, &binop.right, node));
        Known::new(belief, self.as_ratio(truth))
    }

    fn as_ratio(&self, truth: Ty) -> Ty {
        match truth {
            Ty::Quantity(unit) if unit.is_dimensionless() && unit.scale == 1.0 => {
                self.dimensionless()
            }
            truth => truth,
        }
    }

    fn parsed(&self, symbol: &str) -> Option<Unit> {
        self.registry.parse_unit(symbol).ok().map(Rc::new)
    }

    /// The function called, if the decorator knows its signature.
    pub(super) fn registered(&mut self, func: &Expr) -> Option<usize> {
        let start = self.ctx.decorator.as_ref()?.start;
        let name = match func {
            Expr::Name(name) => name.id.as_str(),
            Expr::Attribute(attribute) => {
                let base = self.silently(|checker| checker.expr(&attribute.value));
                if !matches!(base, Ty::Module(_)) {
                    return None; // methods are not converted
                }
                attribute.attr.as_str()
            }
            _ => return None,
        };
        let Ty::Function(id) = self.silently(|checker| checker.expr(func)) else {
            return None;
        };
        let function = &self.functions[id];
        let defined = function.module != self.ctx.module || function.start < start;
        (function.registered && defined && function.name == name).then_some(id)
    }

    /// The decorator converts this value if it is not in the expected unit.
    pub(super) fn expect_converted(&mut self, known: Option<&Known>, expected: &Ty, node: &Expr) {
        if let (Some(known), Some(decorator)) = (known, &mut self.ctx.decorator) {
            decorator.mark(node, Place::Value, known.converts_to(expected));
        }
    }

    // --- statements

    /// `target = value`, before the assignment.
    pub(super) fn decorate_target(&mut self, target: &Expr, known: &Known, node: &Expr) {
        if let (Expr::Name(name), Some(_)) = (target, &known.belief)
            && let Some(expected) = self.believed_name(name.id.as_str())
        {
            self.expect_converted(Some(known), &Ty::Quantity(expected), node);
        }
    }

    /// `target = value`, after the assignment.
    pub(super) fn decorate_assigned(&mut self, target: &Expr, known: &Known, node: &Expr) {
        match target {
            Expr::Name(name) => {
                let name = name.id.as_str();
                let previous = self.believed_name(name);
                let declared = self.ctx.env.get(name).is_some_and(|var| var.declared);
                let Some(decorator) = &mut self.ctx.decorator else {
                    return;
                };
                let tracked = decorator.names.get(name).is_some_and(|n| n.tracked);
                let mut next = known.clone();
                if declared && known.belief.is_none() && matches!(known.truth, Some(Ty::Unknown(_)))
                {
                    next.truth = None; // the annotation is trusted
                }
                if let (Some(_), Some(unit)) = (&known.belief, &previous) {
                    // converted to the unit of the previous value
                    if known.converts_to(&Ty::Quantity(unit.clone())) {
                        next.truth = Some(Ty::Quantity(unit.clone()));
                    }
                }
                if tracked || previous.is_some() {
                    next.belief = previous;
                }
                next.tracked = tracked || known.belief.is_some();
                decorator.names.insert(name.to_string(), next);
            }
            Expr::Tuple(targets) => {
                let units: Vec<Option<Unit>> = match node {
                    Expr::Tuple(values) => values
                        .elts
                        .iter()
                        .map(|value| self.known(value).belief)
                        .collect(),
                    Expr::Call(call) => match self.registered(&call.func) {
                        Some(id) => match &self.functions[id].declared {
                            Some(Ty::Tuple(items)) => items.iter().map(Known::unit).collect(),
                            _ => Vec::new(),
                        },
                        None => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                for (i, target) in targets.elts.iter().enumerate() {
                    if let Some(unit) = units.get(i) {
                        self.declare(target, unit.clone(), None);
                    } else {
                        self.forget_truth(target);
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn forget_truth(&mut self, target: &Expr) {
        if let (Expr::Name(name), Some(decorator)) = (target, &mut self.ctx.decorator)
            && let Some(known) = decorator.names.get_mut(name.id.as_str())
        {
            known.truth = None;
        }
    }

    /// The decorator gives a unit to a variable, without any conversion.
    pub(super) fn declare(&mut self, target: &Expr, belief: Option<Unit>, truth: Option<Ty>) {
        if let (Expr::Name(name), Some(decorator)) = (target, &mut self.ctx.decorator) {
            let known = Known {
                belief,
                truth,
                tracked: true,
            };
            decorator.names.insert(name.id.to_string(), known);
        }
    }

    /// `target += value`, once the value has been visited.
    pub(super) fn decorate_augmented(
        &mut self,
        target: &Expr,
        op: Operator,
        value: Option<&Known>,
        node: &Expr,
    ) {
        let Some(value) = value else {
            return;
        };
        let target = self.known(target);
        let sum = matches!(op, Operator::Add | Operator::Sub);
        let converted = match target.right() {
            Some(unit) => sum && value.converts_to(&Ty::Quantity(unit.clone())),
            None => false,
        };
        if let Some(decorator) = &mut self.ctx.decorator {
            decorator.mark(node, Place::Operand, converted);
        }
    }

    pub(super) fn decorate_loop_target(&mut self, target: &Expr) {
        match target {
            Expr::Name(_) => self.declare(target, None, None),
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| self.forget_truth(elt)),
            _ => {}
        }
    }
}
