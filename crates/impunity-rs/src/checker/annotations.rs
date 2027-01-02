//! Units in annotations.

use std::rc::Rc;

use rustpython_parser::Parse;
use rustpython_parser::ast::{self, Constant, Expr, Operator, Ranged};

use super::Checker;
use super::types::{Ty, merge};
use crate::diagnostics::Severity;

/// Types whose first argument is the type of the elements.
const SEQUENCES: [&str; 22] = [
    "list",
    "List",
    "set",
    "Set",
    "frozenset",
    "FrozenSet",
    "deque",
    "Deque",
    "Sequence",
    "MutableSequence",
    "AbstractSet",
    "MutableSet",
    "Collection",
    "Container",
    "Iterable",
    "Iterator",
    "Generator",
    "AsyncIterable",
    "AsyncIterator",
    "AsyncGenerator",
    "KeysView",
    "ValuesView",
];
const MAPPINGS: [&str; 7] = [
    "dict",
    "Dict",
    "Mapping",
    "MutableMapping",
    "defaultdict",
    "DefaultDict",
    "OrderedDict",
];
const WRAPPERS: [&str; 9] = [
    "Optional",
    "Union",
    "Final",
    "ClassVar",
    "Required",
    "NotRequired",
    "ReadOnly",
    "InitVar",
    "Awaitable",
];
const WITHOUT_UNIT: [&str; 6] = ["str", "bool", "bytes", "None", "object", "type"];

pub fn is_typing(module: &str) -> bool {
    matches!(
        module,
        "typing"
            | "typing_extensions"
            | "builtins"
            | "collections"
            | "collections.abc"
            | "dataclasses"
    )
}

impl Checker {
    pub(super) fn annotation(&mut self, node: &Expr) -> Ty {
        self.annotation_at(node, node.start().to_usize())
    }

    fn annotation_at(&mut self, node: &Expr, offset: usize) -> Ty {
        match node {
            Expr::Constant(constant) => match &constant.value {
                Constant::Str(text) => self.string_annotation(text, offset),
                Constant::None => Ty::Other,
                _ => Ty::unknown("no unit in the annotation"),
            },
            Expr::Name(_) | Expr::Attribute(_) => match self.annotation_name(node) {
                Some(Ty::Alias(ty)) => *ty,
                Some(Ty::Class(id)) => Ty::Instance(id),
                Some(Ty::External(name)) => {
                    let short = name.rsplit('.').next().unwrap_or(&name);
                    if name.starts_with("builtins.") && WITHOUT_UNIT.contains(&short) {
                        Ty::Other
                    } else {
                        Ty::unknown("no unit in the annotation")
                    }
                }
                _ => Ty::unknown("no unit in the annotation"),
            },
            Expr::Subscript(subscript) => self.generic_annotation(subscript, offset),
            Expr::BinOp(binop) if binop.op == Operator::BitOr => {
                // float | None
                let left = self.annotation_at(&binop.left, offset);
                let right = self.annotation_at(&binop.right, offset);
                union(vec![left, right])
            }
            _ => Ty::unknown("no unit in the annotation"),
        }
    }

    fn generic_annotation(&mut self, subscript: &ast::ExprSubscript, offset: usize) -> Ty {
        let args: Vec<&Expr> = match subscript.slice.as_ref() {
            Expr::Tuple(tuple) => tuple.elts.iter().collect(),
            arg => vec![arg],
        };
        let name = match self.annotation_name(&subscript.value) {
            Some(Ty::External(name)) => name,
            // generic alias or class
            Some(Ty::Alias(ty)) => return *ty,
            Some(Ty::Class(id)) => return Ty::Instance(id),
            _ => return Ty::unknown("no unit in the annotation"),
        };
        let (module, short) = name.rsplit_once('.').unwrap_or(("", &name));
        if !is_typing(module) {
            return Ty::unknown("no unit in the annotation");
        }

        if short == "Annotated" {
            let unit = args.iter().skip(1).find_map(|arg| match arg {
                Expr::Constant(constant) => match &constant.value {
                    Constant::Str(text) => Some((text, arg.start().to_usize())),
                    _ => None,
                },
                _ => None,
            });
            return match unit {
                Some((text, position)) => self.parse_unit(text, position),
                // the unit may be in a nested alias
                None => args
                    .first()
                    .map_or(Ty::Other, |arg| self.annotation_at(arg, offset)),
            };
        }
        if short == "tuple" || short == "Tuple" {
            if let [item, Expr::Constant(constant)] = args.as_slice()
                && constant.value == Constant::Ellipsis
            {
                return Ty::Seq(Box::new(self.annotation_at(item, offset)));
            }
            let items = args.iter().map(|arg| self.annotation_at(arg, offset));
            return Ty::Tuple(items.collect());
        }
        if SEQUENCES.contains(&short) {
            return Ty::Seq(Box::new(self.annotation_at(args[0], offset)));
        }
        if MAPPINGS.contains(&short) {
            let value = args[args.len() - 1];
            return Ty::Map(Box::new(self.annotation_at(value, offset)));
        }
        if short == "Coroutine" {
            return self.annotation_at(args[args.len() - 1], offset);
        }
        if WRAPPERS.contains(&short) {
            let args = args.iter().map(|arg| self.annotation_at(arg, offset));
            return union(args.collect());
        }
        Ty::unknown("no unit in the annotation")
    }

    /// Either a unit or the source code of an annotation.
    fn string_annotation(&mut self, text: &str, offset: usize) -> Ty {
        let parsed = Expr::parse(text.trim(), "<annotation>").ok();
        if let Some(node @ (Expr::Name(_) | Expr::Attribute(_) | Expr::Subscript(_))) = &parsed {
            let head = match node {
                Expr::Subscript(subscript) => subscript.value.as_ref(),
                _ => node,
            };
            let is_unit = self.registry.parse_unit(text).is_ok();
            match self.annotation_name(head) {
                Some(Ty::Alias(_) | Ty::Class(_)) => return self.annotation_at(node, offset),
                // min is a function, and a unit
                Some(_) if !is_unit => return self.annotation_at(node, offset),
                _ => {}
            }
        }
        if let Some(node @ Expr::BinOp(binop)) = &parsed
            && binop.op == Operator::BitOr
        {
            return self.annotation_at(node, offset);
        }
        self.parse_unit(text, offset)
    }

    pub(super) fn parse_unit(&mut self, text: &str, offset: usize) -> Ty {
        match self.registry.parse_unit(text) {
            Ok(mut unit) => {
                unit.symbol = match text.trim() {
                    "" => "dimensionless".to_string(),
                    text => text.to_string(),
                };
                Ty::Quantity(Rc::new(unit))
            }
            Err(err) => {
                self.report(offset, Severity::Error, err.to_string());
                Ty::unknown(err.to_string())
            }
        }
    }

    /// Annotations may refer to names defined later in the file.
    fn annotation_name(&mut self, node: &Expr) -> Option<Ty> {
        match node {
            Expr::Name(name) => {
                let name = name.id.as_str();
                if let Some(var) = self.ctx.env.get(name) {
                    return Some(var.ty.clone());
                }
                let globals = &self.modules[self.ctx.module].globals;
                if let Some(var) = globals.get(name) {
                    return Some(var.ty.clone());
                }
                self.builtin(name)
            }
            Expr::Attribute(attribute) => {
                let base = self.annotation_name(&attribute.value)?;
                Some(self.attribute(&base, attribute.attr.as_str()))
            }
            _ => None,
        }
    }

    /// The alias defined by an assignment such as `Meter = Annotated[float, "m"]`.
    pub(super) fn alias(&mut self, value: &Expr) -> Option<Ty> {
        let Expr::Subscript(subscript) = value else {
            return None;
        };
        match self.annotation_name(&subscript.value)? {
            Ty::External(name) => {
                let (module, _) = name.rsplit_once('.')?;
                is_typing(module).then(|| Ty::Alias(Box::new(self.annotation(value))))
            }
            Ty::Alias(ty) => Some(Ty::Alias(ty)),
            _ => None,
        }
    }
}

/// Only the alternatives with a unit matter: None, strings... have none.
fn union(types: Vec<Ty>) -> Ty {
    let (informative, others): (Vec<_>, Vec<_>) = types.into_iter().partition(Ty::is_informative);
    informative
        .into_iter()
        .reduce(merge)
        .or_else(|| others.into_iter().reduce(merge))
        .unwrap_or(Ty::Other)
}
