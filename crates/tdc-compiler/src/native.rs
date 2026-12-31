//! Checking of native operator constructors against the catalog and adapter contracts.
use crate::check::{Checker, split_args};
use crate::elab::{Elab, V};
use tdc_ir::ir::*;
use tdc_schema::resolve::{Fit, any_of};
use tdc_schema::schema::{Class, nearest};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Name, Node, Syn};
use tdc_types::types::*;

mod parameter;

pub const RESERVED: [&str; 9] = ["id", "inputs", "pars", "flags", "after", "resource", "content", "under", "named"];

/// Options of `(component ...)`. The checker takes every other keyword for a parameter.
pub const COMPONENT: [&str; 9] = ["class", "id", "named", "as", "pars", "flags", "inputs", "under", "initial"];

/// Explains how to reach a parameter whose name is a word of the language, after a value did not fit that word.
fn reserved(d: Box<Diagnostic>, class: &str, c: &Class, k: &str) -> Box<Diagnostic> {
    if !c.params.contains_key(k) {
        return d;
    }
    d.fix(format!("`:{k}` belongs to the language here; the parameter `{k}` of {class} is written `:pars {{:{k} VALUE}}`"), None)
}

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
        let (mut id, mut inputs, mut after, mut resource, mut content) = (None, None, None, None, None);
        let (mut fields, mut more): (Vec<(&str, &Syn, &Syn)>, _) = (vec![], vec![]);
        // `:pars` may be any static record, such as a row of data.
        let mut computed: Vec<(String, Syn)> = vec![];
        for (.., v) in a.kw.iter().filter(|o| o.0 == "pars" && !matches!(o.2.node, Node::Record(_))) {
            let e = self.infer(v, None)?;
            let Ty::Rec(r) = e.ty.clone().plain() else {
                return Err(v.locate(Diagnostic::error("E210", "`:pars` is a record of parameter values").types("{:name value}", &e.ty)));
            };
            if !e.ty.is_static() {
                return Err(v.error("E221", "a computed `:pars` holds only values that are known at build time; write live ones out"));
            }
            let part =
                |k: &String| v.with(Node::List(vec![v.with(Node::Sym(Name::plain("get"))), Syn::clone(v), v.with(Node::Kw(k.clone()))]));
            computed.extend(r.keys().map(|k| (k.clone(), part(k))));
        }
        for (k, ks, v) in &a.kw {
            let near = |d| reserved(d, class, c, k);
            match *k {
                "id" => id = Some(self.want_static(v, &Ty::Str, "an operator id").map_err(near)?),
                "inputs" => inputs = Some(self.inputs(v).map_err(near)?),
                "flags" => more.extend(self.flags(class, v).map_err(near)?),
                "under" => more.push(self.under(class, v).map_err(near)?),
                "named" => more.push(self.named(v).map_err(near)?),
                "content" => content = Some(self.content(class, v).map_err(near)?),
                "after" => after = Some(self.want(v, &Ty::List(Box::new(Ty::Fam("OP".into())))).map_err(near)?),
                "resource" => resource = Some(self.want_static(v, &Ty::Str, "a resource name").map_err(near)?),
                "pars" => {
                    if let Node::Record(r) = &v.node {
                        fields.extend(r.iter().map(|(k, _, x)| (k.as_str(), x, x)));
                    }
                    fields.extend(computed.iter().map(|(k, x)| (k.as_str(), x, x)));
                }
                _ => fields.push((k, ks, v)),
            }
        }
        // A clone has the custom parameters of its master, with values of its own.
        let master =
            fields.iter().find(|x| x.0 == tdc_ir::graph::CLONE && c.family == "COMP").map(|x| self.infer_raw(x.2, None)).transpose()?;
        let usual: Own = self.target.custom(class).into();
        let own = master.map_or(usual, |e| if let Ty::Comp { own, .. } = &e.ty { own.clone() } else { crate::builtins::own_of(&e) });
        let mut params = self.settings(class, &own, fields)?;
        params.extend(more);
        let args = OpArgs { id, inputs, params, after, resource, content };
        Ok(self.expr(s, Kind::Op(class.into(), Box::new(args)), Ty::Op(class.into())))
    }

    /// `:named "filter1"`: what TouchDesigner calls the operator, where that differs from its identity.
    pub(crate) fn named(&mut self, v: &Syn) -> Res<(String, Expr)> {
        Ok((tdc_ir::graph::NAMED.into(), self.want_static(v, &Ty::Str, "the name of an operator")?))
    }

    /// `:under (ref above)`: the component whose bottom connector leads to the top of this one. It becomes a field beside the parameters.
    /// `:under (keep-observed)` leaves the wire that is there to the person.
    pub(crate) fn under(&mut self, class: &str, v: &Syn) -> Res<(String, Expr)> {
        let target = self.target;
        if target.stands_under(class, None) == Fit::No {
            let m = format!("{class} has no connector at the top; only 3D objects and panels stand under another component");
            return Err(v.error("E302", m));
        }
        let e = self.infer_raw(v, None)?;
        if let Kind::Builtin("keep-observed", ..) = e.kind {
            return Ok((tdc_ir::graph::UNDER.into(), e));
        }
        let e = self.choose(e, v, &|c| target.stands_under(class, Some(c)))?;
        let fit = if let Ty::Ref(above) = &e.ty { target.stands_under(class, Some(above)) } else { Fit::No };
        match fit {
            Fit::Yes => {}
            Fit::Open => {
                let m = format!("whether this component can stand above a {class} is not known");
                self.warnings.push(*v.locate(Diagnostic::warning("W312", m)));
            }
            Fit::No => {
                let m = format!("{class} stands only under a component of its own kind, a 3D object or a panel");
                let d = Diagnostic::error("E210", m).types("(Ref COMP)", &e.ty);
                let d = match e.ty {
                    Ty::Op(_) => d.fix("pass a reference", Some(format!("(ref {})", v.print()))),
                    Ty::Driver(_) => {
                        d.fix("write `(keep-observed)` to keep the wire that is there; to take it away, leave `:under` out", None)
                    }
                    _ => d,
                };
                return Err(v.locate(d));
            }
        }
        Ok((tdc_ir::graph::UNDER.into(), e))
    }

    /// `:content`: a text, the rows of a table, or a file with either.
    fn content(&mut self, class: &str, v: &Syn) -> Res<Expr> {
        let Some(how) = self.target.text(class) else {
            let m = format!("{class} has no content that a program can write; it comes from its inputs or parameters");
            return Err(v.error("E302", m).fix("write it into an operator for text or a table, and wire or name that one", None));
        };
        if v.head().is_some_and(|h| h.text == "asset") {
            return self.infer(v, None);
        }
        let (ty, what) = match how.table {
            true => (Ty::List(Box::new(Ty::List(Box::new(Ty::Str)))), "the rows of a table"),
            false => (Ty::Str, "the content"),
        };
        self.want_static(v, &ty, what)
    }

    /// `{:render true}`: switches of an operator. They become fields beside its parameters.
    pub(crate) fn flags(&mut self, class: &str, v: &Syn) -> Res<Vec<(String, Expr)>> {
        let Node::Record(r) = &v.node else {
            return Err(
                v.error("E103", "`:flags` is written out as a record of switches, such as `{:render true}`; its values may be calculated")
            );
        };
        let known = self.target.flags();
        if known.is_empty() {
            return Err(v.error("E401", "the schema directory describes no flags; it lacks `contracts.json`"));
        }
        let mut out = vec![];
        for (k, _, x) in r {
            let Some(f) = known.iter().find(|f| f.name == k.as_str()) else {
                let d = Diagnostic::error("E302", format!("there is no flag `{k}`"));
                // The interface of the host spells some of them in another way.
                let near = known.iter().find(|f| f.attribute == k.as_str()).map(|f| f.name.clone());
                return Err(x.locate(match near.or_else(|| nearest(k.as_str(), known.iter().map(|f| f.name.as_str()))) {
                    Some(n) => d.fix(format!("did you mean `:{n}`?"), Some(format!(":{n}"))),
                    None => d,
                }));
            };
            match self.target.has_flag(class, f) {
                Fit::Yes => {}
                Fit::Open => {
                    let m = format!("whether a {class} has the flag `{k}` is not known");
                    self.warnings.push(*x.locate(Diagnostic::warning("W312", m)).contract(&f.source));
                }
                Fit::No => {
                    let d = Diagnostic::error("E302", format!("a {class} has no flag `{k}`")).types(any_of(&f.accepts), class);
                    return Err(x.locate(d).contract(&f.source));
                }
            }
            let ty = if f.text { Ty::Str } else { Ty::Bool };
            let e = self.want_static(x, &ty, &format!("the flag `{k}`")).map_err(|d| {
                d.fix("a flag is switched when the program is sent and then stays, so no control or signal can move it; what changes while it runs is a parameter", None)
            })?;
            out.push((format!("{}{}", tdc_ir::graph::FLAG, f.attribute), e));
        }
        Ok(out)
    }

    pub(crate) fn inputs(&mut self, s: &Syn) -> Res<Expr> {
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
                    let d = Diagnostic::error("E210", "an operator reference is not a wire").types("operator output", &e.ty);
                    return Err(x.locate(d.fix(crate::check::BARE, None)));
                }
                out.push(self.coerce(e, &any, x)?);
            }
            return Ok(self.expr(s, Kind::List(out), Ty::List(Box::new(any))));
        }
        self.want(s, &Ty::List(Box::new(any)))
    }
}

impl Elab<'_> {
    /// Value of `:inputs`.
    pub(crate) fn wires(&mut self, x: &Expr, env: &mut Vec<V>) -> Res<Vec<Option<PortRef>>> {
        let V::List(v) = self.at("in", |s| s.eval(x, env))?.plain() else {
            return self.fail("E320", "`:inputs` must be a static list of wires", &x.origin);
        };
        let mut inputs = vec![];
        for (i, w) in v.iter().enumerate() {
            let src = if let Kind::List(items) = &x.kind { items.get(i).unwrap_or(x) } else { x };
            inputs.push(if matches!(w.peel(), V::Empty) { None } else { Some(self.port(w, src)?) });
        }
        Ok(inputs)
    }

    pub(crate) fn operator(&mut self, class: &str, a: &OpArgs, e: &Expr, env: &mut Vec<V>) -> Res<V> {
        let at = &e.origin;
        let id = self.id(a.id.as_ref(), "an operator id cannot be empty", env)?;
        let inputs = a.inputs.as_ref().map_or(Ok(vec![]), |x| self.wires(x, env))?;
        let mut params = self.params(class, &a.params, env)?;
        // TouchDesigner gives a clone the definitions of its master. Said here, they belong to the program there too, and not to a person.
        if let Some(master) = params.iter().find(|p| p.0 == tdc_ir::graph::CLONE).and_then(|p| p.1.named())
            && let Some(list) = self.controls_of(master)
        {
            params.insert(0, (tdc_ir::graph::CONTROLS.into(), list, at.clone()));
        }
        let after = a.after.as_ref().map_or(Ok(vec![]), |x| self.operators_before(x, env))?;
        let resource = self.text_at("resource", a.resource.as_ref(), env)?;
        let content = a.content.as_ref().map(|x| self.content(x, env)).transpose()?;
        if self.in_region {
            return self.fail("E451", "native operators are not allowed inside an in-tick loop", at);
        }
        let contract = self.target.adapters.classes.get(class);
        let mut effects = contract.map_or(vec!["Unknown".to_string()], |c| c.effects.clone());
        if contract.is_some_and(|c| c.stateful) {
            effects.push("ReadState".into());
        }
        if resource.is_some() && !effects.iter().any(|e| e == "ExternalWrite") {
            effects.push("ExternalWrite".into());
        }
        if !effects.is_empty() {
            self.unique_effect("an operator with state or effects", at)?;
        }
        let label = self.named(id.as_deref(), class);
        let n = Native { class: class.into(), inputs, params, after, resource, content };
        Ok(V::Dyn(self.emit(Rhs::Native(n), e.ty.clone(), effects, label, at)?))
    }

    /// Value of `:content`.
    fn content(&mut self, x: &Expr, env: &mut Vec<V>) -> Res<Content> {
        let v = self.at("content", |s| s.eval(x, env))?.plain();
        let V::List(rows) = &v else {
            let text = self.text(&v, x)?;
            return Ok(if let Ty::Resource(_) = x.ty { Content::Asset(text) } else { Content::Text(text) });
        };
        let mut lines = vec![];
        let mut width = None;
        for row in rows {
            let V::List(cells) = row.peel() else { return self.fail("E210", "a row of a table is a list of texts", &x.origin) };
            let cells = cells.iter().map(|c| self.text(c, x)).collect::<Res<Vec<_>>>()?;
            if cells.is_empty() || *width.get_or_insert(cells.len()) != cells.len() {
                return self.fail("E313", "every row of a table has the same number of cells, at least one", &x.origin);
            }
            if let Some(c) = cells.iter().find(|c| c.contains(['\t', '\n', '\r'])) {
                return self.fail(
                    "E313",
                    format!("the cell {c:?} holds a tab or a new line, which TouchDesigner does not take there"),
                    &x.origin,
                );
            }
            lines.push(cells.join("\t"));
        }
        Ok(Content::Text(lines.join("\n")))
    }

    /// Value of `:after`.
    fn operators_before(&mut self, x: &Expr, env: &mut Vec<V>) -> Res<Vec<VId>> {
        let V::List(v) = self.at("after", |s| s.eval(x, env))?.plain() else {
            return self.fail("E452", "`:after` is a list of operators", &x.origin);
        };
        v.iter().map(|o| self.op_of(o, x)).collect()
    }

    /// Value of `:id`, which may be left out but not empty.
    pub(crate) fn id(&mut self, x: Option<&Expr>, empty: &str, env: &mut Vec<V>) -> Res<Option<String>> {
        let id = self.text_at("id", x, env)?;
        match (x, &id) {
            (Some(x), Some(t)) if t.is_empty() => self.fail("E202", empty, &x.origin),
            (Some(x), Some(t)) if t.starts_with('/') && t[1..].split('/').any(|p| p.is_empty() || p == tdc_ir::graph::INSIDE) => {
                let m = format!("{t:?} is no path of an identity: its parts between `/` are not empty and none of them is `@`");
                self.fail("E202", m, &x.origin)
            }
            _ => Ok(id),
        }
    }
}
