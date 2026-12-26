//! Reads an expression that the compiler could have printed back into a `td-expr`, so that it follows its operators. Every other expression stays
//! a text.
mod parse;

use self::parse::{Read, parse};
use super::{Importer, KEEP, Par, plain_path};
use std::collections::BTreeMap;
use tdc_backend::lower::{Level, one_expression};
use tdc_backend::snapshot::{HostDriver, Object, local};
use tdc_compiler::controls::Named;
use tdc_ir::contracts::uses;
use tdc_ir::graph::{CONTROLS, EXTERNAL, LogicalDriver, ROOT_NAME, called, relative};
use tdc_schema::schema::ParKind;
use tdc_syntax::syntax::quote;
use tdc_types::types::PyAst;

/// What an expression in the operator `at` reads, if it is one that the compiler could have printed: the name of every operator, the parameters
/// that it reads there, and whether it reads what the operator gives.
pub(crate) fn reads(at: &str, text: &str) -> Option<Vec<(String, Vec<String>, bool)>> {
    let (body, reads) = parse(text)?;
    let one = |r: Read| {
        let (mut params, mut data) = (vec![], false);
        uses(&body, &r.key, &mut params, &mut data);
        Some((named(at, &r.path)?, params.into_iter().map(String::from).collect(), data))
    };
    reads.into_iter().map(one).collect()
}

/// The operator that a path means in the operator `at`: a path as in `op('...')`, `^2` for a component around it, `.` for itself.
fn named(at: &str, path: &str) -> Option<String> {
    match path.strip_prefix('^') {
        Some(up) => called(at, &format!("parent({up})")),
        None if path == "." => Some(at.into()),
        None => called(at, &format!("op('{path}')")),
    }
}

/// The type of the value that a parameter takes from an expression.
fn result(kind: &ParKind) -> Option<&'static str> {
    Some(match kind {
        ParKind::Float => "F32",
        ParKind::Int => "Int",
        ParKind::Bool => "Bool",
        ParKind::Str | ParKind::Menu | ParKind::OpenMenu => "Str",
        _ => return None,
    })
}

/// Whether a control of this kind can stand alone where a parameter of the other kind is given.
fn alone(control: &str, kind: &ParKind) -> bool {
    match kind {
        ParKind::Float => ["float", "int"].contains(&control),
        ParKind::Int => control == "int",
        ParKind::Bool => ["toggle", "momentary", "pulse"].contains(&control),
        ParKind::Str | ParKind::Menu | ParKind::OpenMenu => ["text", "file", "savefile", "folder", "choice", "combo"].contains(&control),
        ParKind::Ref(_) => control == "pick",
        _ => false,
    }
}

impl<'a> Importer<'a> {
    /// The driver of a parameter that is an expression or a bind, or why it has to stay as it is.
    pub(super) fn live(&self, o: &Object, k: &str, v: &LogicalDriver) -> Result<Par, &'static str> {
        let bind = !matches!(v, LogicalDriver::Expression { .. });
        let why = if bind { "a bind is host code" } else { "an expression is host code" };
        if self.level < Level::References {
            return Err(why);
        }
        let plain = !self.learned.untyped.contains(&(o.name.clone(), k.to_string()));
        let typed = match v {
            LogicalDriver::Bind { target, param } if plain => self.bound(o, target, param),
            LogicalDriver::Expression { expr } if plain => self.typed(o, k, expr),
            _ => None,
        };
        typed.map_or_else(|| self.untouched(v).ok_or(why), Ok)
    }

    /// The text of TouchDesigner itself, which only the policy without limits takes.
    pub(super) fn untouched(&self, v: &LogicalDriver) -> Option<Par> {
        let raw = match v {
            LogicalDriver::Expression { expr } => Some(HostDriver::Expression { expr: expr.clone() }),
            LogicalDriver::Opaque { raw } => HostDriver::read(raw),
            _ => None,
        };
        let (how, text) = match raw? {
            HostDriver::Expression { expr } => ("expression", expr),
            HostDriver::Bind { expr } => ("bind", expr),
            _ => return None,
        };
        (self.level == Level::Open && one_expression(&text)).then(|| Par::Opaque(format!("(opaque :{how} {})", quote(&text))))
    }

    fn bound(&self, o: &Object, id: &str, param: &str) -> Option<Par> {
        let name = self.outer_name(id);
        if self.control(o, name, param).is_some() {
            return Some(Par::Control { of: name.into(), param: param.into(), bind: true, ty: None });
        }
        (name != ROOT_NAME).then(|| {
            let raw = LogicalDriver::Bind { target: id.into(), param: param.into() };
            Par::Bind { id: id.into(), param: param.into(), raw }
        })
    }

    /// The control that `param` of the operator `name` is, where a parameter of `o` can name it.
    fn control(&self, o: &Object, name: &str, param: &str) -> Option<Named> {
        let around = name == ROOT_NAME || name == o.name || o.name.strip_prefix(name).is_some_and(|r| r.starts_with('/'));
        let usable = around && (name == ROOT_NAME || self.open.contains(name));
        self.named_controls(self.object(name).filter(|_| usable)?).remove(param)
    }

    /// What the body of a component calls the parameters of its controls.
    pub(super) fn named_controls(&self, o: &Object) -> BTreeMap<String, Named> {
        let Some(text) = o.params.get(CONTROLS).and_then(|v| v["value"].as_str()) else { return BTreeMap::new() };
        tdc_compiler::controls::names(text, &|n| self.hides(n))
    }

    /// Name of the operator that an expression of `o` names by `path`, if the compiler would write the same path for it. Another one would come
    /// out different.
    fn named_by(&self, o: &Object, path: &str) -> Option<String> {
        let name = named(&o.name, path)?;
        let name = local(&name, &self.snapshot.root).to_string();
        let below = o.name.strip_prefix(name.as_str()).filter(|x| x.starts_with('/'));
        let printed = match below {
            _ if name == ROOT_NAME => format!("^{}", o.name.matches('/').count() + 1),
            _ if name == o.name && self.open.contains(name.as_str()) => ".".into(),
            Some(below) => format!("^{}", below.matches('/').count()),
            None => relative(&o.name, &name),
        };
        (printed == path && (name == ROOT_NAME || plain_path(&name))).then_some(name)
    }

    /// The expression as a `td-expr`, or as the control that it reads.
    fn typed(&self, o: &Object, k: &str, text: &str) -> Option<Par> {
        let kind = self.kind(o, k);
        let (body, reads) = parse(text)?;
        let mut places = vec![];
        for r in reads {
            let name = self.named_by(o, &r.path)?;
            let id = self.ids.get(&name).cloned().unwrap_or_else(|| format!("{EXTERNAL}{name}"));
            places.push((r, name, id));
        }
        if let PyAst::Param(key, p) = &body {
            let (_, name, _) = places.iter().find(|x| x.0.key == *key)?;
            if let Some(c) = self.control(o, name, p) {
                let ty = if alone(&c.kind, &kind) { None } else { Some(result(&kind).filter(|t| *t != "Str")?) };
                return Some(Par::Control { of: name.clone(), param: p.clone(), bind: false, ty });
            }
        }
        let ty = result(&kind)?;
        let single = matches!(body, PyAst::Param(..) | PyAst::Channel(..));
        if !single && matches!(ty, "Str" | "Bool") {
            return None;
        }
        // An operator that only gives controls needs no name of its own.
        let mut others = vec![];
        for (r, name, id) in &places {
            if !self.uses(o, &body, r, name)? {
                continue;
            }
            if name == ROOT_NAME || *name == o.name && self.open.contains(name.as_str()) {
                return None;
            }
            others.push((r.key.clone(), id.clone()));
        }
        let (keys, ids): (Vec<String>, Vec<String>) = others.into_iter().unzip();
        let Par::Ref { ids, seen } = self.reference(ids) else { return None };
        let names = places.into_iter().map(|(r, name, _)| (r.key, name)).collect();
        Some(Par::Expression { ty, body, keys, names, ids, seen, raw: LogicalDriver::Expression { expr: text.into() } })
    }

    /// Whether the body needs the operator itself, and not only its controls. Nothing if it reads a menu that is no control.
    fn uses(&self, o: &Object, body: &PyAst, r: &Read, name: &str) -> Option<bool> {
        let each = |v: &[&PyAst]| v.iter().try_fold(false, |a, x| Some(self.uses(o, x, r, name)? | a));
        match body {
            PyAst::Num(_) => Some(false),
            PyAst::Neg(a) => each(&[a]),
            PyAst::Bin(_, a, b) => each(&[a, b]),
            PyAst::Call("menu-index", v) => match &v[..] {
                [PyAst::Param(k, p)] if *k == r.key => self.control(o, name, p).map(|_| false),
                _ => Some(false),
            },
            PyAst::Call(_, v) => each(&v.iter().collect::<Vec<_>>()),
            PyAst::Param(k, p) => Some(*k == r.key && self.control(o, name, p).is_none()),
            PyAst::Property(k, _) | PyAst::Channel(k, _) => Some(*k == r.key),
        }
    }

    /// The body of a `td-expr` as source text. `names` are the operators by their keys.
    pub(super) fn print_body(&self, o: &Object, e: &PyAst, names: &BTreeMap<String, String>) -> String {
        let sub = |x: &PyAst| self.print_body(o, x, names);
        match e {
            PyAst::Num(n) => format!("{n:?}"),
            PyAst::Neg(a) => format!("(- {})", sub(a)),
            PyAst::Bin(s, a, b) => format!("({s} {} {})", sub(a), sub(b)),
            PyAst::Call(f, v) => format!("({f} {})", v.iter().map(sub).collect::<Vec<_>>().join(" ")),
            PyAst::Property(k, p) => format!("(property :{k} :{p})"),
            PyAst::Param(k, p) => self.control(o, &names[k], p).map_or_else(|| format!("(param :{k} :{p})"), |c| c.form),
            PyAst::Channel(k, c) if !c.is_empty() && c.chars().all(|c| c.is_ascii_digit()) => format!("(channel :{k} {c})"),
            PyAst::Channel(k, c) => format!("(channel :{k} {})", quote(c)),
        }
    }

    /// The form of a parameter that a control drives.
    pub(super) fn print_control(&self, o: &Object, of: &str, param: &str, bind: bool, ty: Option<&str>) -> String {
        let Some(c) = self.control(o, of, param) else { return KEEP.into() };
        match ty {
            _ if bind => format!("(bind {})", c.form),
            None => c.form,
            Some(ty) => format!("(td-expr {ty} :body {})", c.form),
        }
    }
}
