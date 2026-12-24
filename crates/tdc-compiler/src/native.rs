//! Checking of native operator constructors against the catalog and adapter contracts.
use crate::check::{Checker, split_args};
use tdc_schema::schema::{ParKind, Param, nearest};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Node, Syn};
use tdc_types::types::*;

pub const RESERVED: [&str; 5] = ["id", "inputs", "pars", "after", "resource"];

impl Checker<'_> {
    pub(crate) fn operator(&mut self, s: &Syn, class: &str, args: &[Syn]) -> Res<Expr> {
        let cat = &self.target.catalog;
        let Some(c) = cat.classes.get(class) else {
            let d = Diagnostic::error("E301", format!("operator class `{class}` is not in the catalog for {}", cat.target()));
            return Err(s.locate(match nearest(class, cat.classes.keys().map(String::as_str)) {
                Some(n) => d.fix(format!("did you mean `td/{n}`?"), Some(format!("td/{n}"))),
                None => d,
            }));
        };
        let a = split_args(args)?;
        if let Some(p) = a.pos.first() {
            return Err(p.error("E211", "operator constructors take keyword arguments only; wires go in `:inputs`"));
        }
        let (mut id, mut inputs, mut after, mut resource) = (None, None, None, None);
        let mut fields: Vec<(&str, &Syn, &Syn)> = vec![];
        for (k, ks, v) in &a.kw {
            match *k {
                "id" => id = Some(self.want_static(v, &Ty::Str, "an operator id")?),
                "inputs" => inputs = Some(self.inputs(v)?),
                "after" => after = Some(self.want(v, &Ty::List(Box::new(Ty::Fam("OP".into()))))?),
                "resource" => resource = Some(self.want_static(v, &Ty::Str, "a resource name")?),
                "pars" => {
                    let Node::Record(r) = &v.node else { return Err(v.error("E103", "`:pars` is a record of parameter values")) };
                    fields.extend(r.iter().map(|(k, _, x)| (k.as_str(), x, x)));
                }
                _ => fields.push((k, ks, v)),
            }
        }
        let mut params: Vec<(String, Expr)> = vec![];
        for (k, at, v) in fields {
            let Some(p) = c.params.get(k) else {
                let mut d =
                    Diagnostic::error("E302", format!("{class} has no parameter `{k}`")).contract(&format!("catalog {}", cat.target()));
                if let Some(n) = nearest(k, c.params.keys().map(String::as_str)) {
                    d = d.fix(format!("did you mean `:{n}`?"), Some(format!(":{n}")));
                }
                return Err(at.locate(d));
            };
            if params.iter().any(|x| x.0 == k) {
                return Err(at.error("E202", format!("parameter `{k}` has two writers")));
            }
            if p.ty == tdc_schema::schema::Params::SEQUENCE {
                let m = format!("`{k}` counts the numbered blocks of {class}, which is done for you; write the blocks, such as `:{k}1...`");
                self.warnings.push(*at.locate(Diagnostic::warning("W312", m)));
            }
            params.push((k.to_string(), self.parameter(class, k, p, v)?));
        }
        let args = OpArgs { id, inputs, params, after, resource };
        Ok(self.expr(s, Kind::Op(class.into(), Box::new(args)), Ty::Op(class.into())))
    }

    fn inputs(&mut self, s: &Syn) -> Res<Expr> {
        let any = Ty::Fam("OP".into());
        if let Node::Vector(v) = &s.node {
            let mut out = vec![];
            for x in v {
                let e = self.infer(x, Some(&any))?;
                if e.ty == Ty::Empty {
                    out.push(e);
                    continue;
                }
                if let Ty::Sig(..) | Ty::F32 | Ty::F64 = e.ty {
                    return Err(x.locate(
                        Diagnostic::error("E210", "a scalar signal is not a wire; bind it to a parameter").types("operator output", &e.ty),
                    ));
                }
                if let Ty::Ref(_) = e.ty {
                    return Err(x.locate(Diagnostic::error("E210", "an operator reference is not a wire").types("operator output", &e.ty)));
                }
                out.push(self.coerce(e, &any, x)?);
            }
            return Ok(self.expr(s, Kind::List(out), Ty::List(Box::new(any))));
        }
        self.want(s, &Ty::List(Box::new(any)))
    }

    pub(crate) fn parameter(&mut self, class: &str, name: &str, p: &Param, v: &Syn) -> Res<Expr> {
        let cat = &self.target.catalog;
        let kind = cat.kind(p);
        let hint = match &kind {
            ParKind::Float => Some(Ty::F32),
            ParKind::Int => Some(Ty::Int),
            _ => None,
        };
        let e = self.infer(v, hint.as_ref())?;
        let scalar = |t: &Ty| match t {
            Ty::Sig(t, d) if d == FRAME => (**t).clone(),
            Ty::Channel(t) | Ty::Driver(t) => (**t).clone(),
            t => t.clone(),
        };
        let t = scalar(&e.ty);
        // The host calculates a live value and turns it into the number that the parameter takes.
        let live = matches!(&e.ty, Ty::Driver(_));
        let any_driver = matches!(&e.ty, Ty::Driver(t) if **t == Ty::Opaque("any".into()));
        let ok = any_driver
            || match &kind {
                ParKind::Float => match &t {
                    Ty::F32 | Ty::F64 => true,
                    Ty::Int => live,
                    Ty::Unit(d) => {
                        let known = self.target.adapters.classes.get(class).and_then(|c| c.units.get(name));
                        if known.map(String::as_str) != Some(d.name()) {
                            return Err(v.locate(
                                Diagnostic::error("E210", format!("the unit of {class}.{name} is not confirmed as {}", d.name()))
                                    .types(known.map_or("unknown unit", String::as_str), d.name())
                                    .contract(&format!("adapter {}", self.target.adapters.name)),
                            ));
                        }
                        true
                    }
                    _ => false,
                },
                ParKind::Int => t == Ty::Int || live && t == Ty::Bool,
                ParKind::Bool => t == Ty::Bool,
                ParKind::Str => t == Ty::Str,
                ParKind::Menu => matches!(t, Ty::Str | Ty::Kw) || t == Ty::Menu(class.into(), name.into()),
                ParKind::OpenMenu => matches!(t, Ty::Str | Ty::Kw | Ty::OpenMenu),
                ParKind::Pulse => t == Ty::Pulse,
                ParKind::Ref(w) => self.fits(&t, &Ty::Ref(w.clone())),
                ParKind::Unknown => {
                    let hint = p.help_style.clone().unwrap_or_else(|| "none".into());
                    self.warnings.push(
                        *v.locate(Diagnostic::warning("W312", format!("the type of {class}.{name} is unresolved (help style: {hint})"))),
                    );
                    matches!(t, Ty::F32 | Ty::F64 | Ty::Int | Ty::Bool | Ty::Str | Ty::Ref(_))
                }
            };
        if ok {
            return Ok(e);
        }
        let want = match &kind {
            ParKind::Ref(w) => format!("(Ref {w})"),
            k => format!("{k:?}"),
        };
        let mut d = Diagnostic::error("E210", format!("{class}.{name} does not accept {}", e.ty))
            .types(want, &e.ty)
            .contract(&format!("declared type {}", p.ty));
        if let (ParKind::Ref(_), Ty::Op(_) | Ty::Fam(_)) = (&kind, &e.ty) {
            d = d.fix("pass a reference, not the output", Some(format!("(ref {})", v.print())));
        }
        Err(v.locate(d))
    }
}
