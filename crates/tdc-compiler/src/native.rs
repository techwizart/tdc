//! Checking of native operator constructors against the catalog and adapter contracts.
use crate::check::{Checker, split_args};
use tdc_schema::resolve::{Contents, Fit, Proof, any_of};
use tdc_schema::schema::{Class, ParKind, Param, nearest};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{ComponentForm, Node, Syn};
use tdc_types::types::*;

pub const RESERVED: [&str; 6] = ["id", "inputs", "pars", "flags", "after", "resource"];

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
        let (mut id, mut inputs, mut after, mut resource) = (None, None, None, None);
        let (mut fields, mut flags): (Vec<(&str, &Syn, &Syn)>, _) = (vec![], vec![]);
        for (k, ks, v) in &a.kw {
            let near = |d| reserved(d, class, c, k);
            match *k {
                "id" => id = Some(self.want_static(v, &Ty::Str, "an operator id").map_err(near)?),
                "inputs" => inputs = Some(self.inputs(v).map_err(near)?),
                "flags" => flags = self.flags(class, v).map_err(near)?,
                "after" => after = Some(self.want(v, &Ty::List(Box::new(Ty::Fam("OP".into())))).map_err(near)?),
                "resource" => resource = Some(self.want_static(v, &Ty::Str, "a resource name").map_err(near)?),
                "pars" => {
                    let Node::Record(r) = &v.node else { return Err(near(v.error("E103", "`:pars` is a record of parameter values"))) };
                    fields.extend(r.iter().map(|(k, _, x)| (k.as_str(), x, x)));
                }
                _ => fields.push((k, ks, v)),
            }
        }
        let mut params = self.fields(class, c, fields)?;
        params.extend(flags);
        let args = OpArgs { id, inputs, params, after, resource };
        Ok(self.expr(s, Kind::Op(class.into(), Box::new(args)), Ty::Op(class.into())))
    }

    /// `{:render true}`: switches of an operator. They become fields beside its parameters.
    fn flags(&mut self, class: &str, v: &Syn) -> Res<Vec<(String, Expr)>> {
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
            let e = self.want_static(x, &Ty::Bool, &format!("the flag `{k}`")).map_err(|d| {
                d.fix("a flag is switched when the program is sent and then stays, so no control or signal can move it; what changes while it runs is a parameter", None)
            })?;
            out.push((format!("{}{}", tdc_ir::graph::FLAG, f.attribute), e));
        }
        Ok(out)
    }

    /// Parameters of an operator or a component: name, place of the name, value.
    fn fields(&mut self, class: &str, c: &Class, fields: Vec<(&str, &Syn, &Syn)>) -> Res<Vec<(String, Expr)>> {
        let cat = &self.target.catalog;
        let mut params: Vec<(String, Expr)> = vec![];
        for (k, at, v) in fields {
            let Some(p) = c.params.get(k) else {
                let mut d =
                    Diagnostic::error("E302", format!("{class} has no parameter `{k}`")).contract(&format!("catalog {}", cat.target()));
                if RESERVED.contains(&k) {
                    d = d.fix(format!("`:{k}` is a word of the language and stands outside `:pars`"), None);
                } else if matches!(k, "class" | "as" | "initial") && c.family == "COMP" {
                    d = d.fix(format!("`:{k}` belongs to a component with a network: `(component :class {class} :{k} ... body)`"), None);
                } else if let Some(n) = nearest(k, c.params.keys().map(String::as_str)) {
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
        Ok(params)
    }

    /// `(component :class CLASS :id "name" :as name :initial :empty :inputs [...] :flags {...} :tx 0.0 :pars {...} [controls] body)`.
    pub(crate) fn component(&mut self, s: &Syn, hint: Option<&Ty>) -> Res<Expr> {
        let f = ComponentForm::read(s)?;
        let named = !f.options.is_empty();
        if named && hint == Some(&Ty::Outputs) {
            let m = "the component of the whole project takes only controls in brackets; its class and parameters belong to the project";
            return Err(f.options[0].1.error("E211", m).fix("give a component inside it a `let` name: `[name (component ...)]`", None));
        }
        let base = self.target.adapters.lowering.get("component").map(|r| r.class.clone());
        let class = f.option("class").map(|v| self.component_class(v)).transpose()?;
        // Without a rule for the class nothing can be made; elaboration says so.
        let of = class.clone().or(base).unwrap_or_default();
        let depth = self.scope.len();
        let r = (|| {
            let controls = crate::controls::bind(self, f.controls.and_then(Syn::vector).unwrap_or(&[]))?;
            if let Some(v) = f.option("as") {
                let n = v.sym().ok_or_else(|| v.error("E103", "`:as` gives the component a name for its own body: `:as self`"))?;
                if self.scope[depth..].iter().any(|x| x.0 == *n) {
                    return Err(v.error("E202", format!("`{}` is a control already", n.text)));
                }
                self.scope.push((n.clone(), Ty::Ref(of.clone())));
            }
            let id = f.option("id").map(|v| self.want_static(v, &Ty::Str, "the id of a component")).transpose()?;
            let (mut fields, mut more, mut inputs) = (vec![], vec![], None);
            for (k, at, v) in &f.options {
                match *k {
                    "class" | "as" | "id" => {}
                    "inputs" if v.vector().is_none_or(|v| !v.is_empty()) => {
                        let e = self.inputs(v)?;
                        if let Kind::List(all) = &e.kind
                            && let Some(i) = all.iter().position(|x| x.ty == Ty::Empty)
                        {
                            let m = "a connector of a component always gets something, so `(none)` has no place here";
                            return Err(v.vector().and_then(|v| v.get(i)).unwrap_or(v).error("E211", m));
                        }
                        inputs = Some(e);
                    }
                    "flags" => more.extend(self.flags(&of, v)?),
                    "initial" => {
                        if v.kw() != Some(tdc_ir::graph::EMPTY) {
                            let m =
                                "`:initial :empty` removes what TouchDesigner itself puts into a new component; there is no other value";
                            return Err(v.error("E103", m).fix("leave `:initial` out to keep it", None));
                        }
                        more.push((tdc_ir::graph::INITIAL.into(), self.expr(v, Kind::Str(tdc_ir::graph::EMPTY.into()), Ty::Str)));
                    }
                    "pars" => {
                        let Node::Record(r) = &v.node else { return Err(v.error("E103", "`:pars` is a record of parameter values")) };
                        fields.extend(r.iter().map(|(k, _, x)| (k.as_str(), x, x)));
                    }
                    "inputs" | "after" | "resource" => {
                        let m = match *k {
                            "inputs" => {
                                "an empty `:inputs` says nothing: a component gets its connectors from what the body reads and gives".into()
                            }
                            _ => format!("a component has no `:{k}`: it gets its connectors from what the body reads and gives"),
                        };
                        let d = at.error("E211", m);
                        return Err(
                            d.fix("name the operators in the body; an object that another one carries is a parameter, not a wire", None)
                        );
                    }
                    _ => fields.push((*k, *at, *v)),
                }
            }
            let cat = &self.target.catalog;
            let mut params = match cat.classes.get(&of) {
                Some(c) => self.fields(&of, c, fields)?,
                None => vec![],
            };
            params.extend(more);
            Ok((controls, id, inputs, params, self.infer_raw(f.body, hint)?))
        })();
        self.scope.truncate(depth);
        let (controls, id, inputs, params, body) = r?;
        let value = Box::new(body.ty.clone().plain());
        let ty = if hint == Some(&Ty::Outputs) { body.ty.clone() } else { Ty::Comp { class: of, named, value } };
        let c = Component { class, id, bound: f.option("as").is_some(), inputs, params, controls, named, body };
        Ok(self.expr(s, Kind::Component(Box::new(c)), ty))
    }

    /// The class that `:class` names, if a program can fill components of it.
    fn component_class(&mut self, v: &Syn) -> Res<String> {
        let Some(n) = v.sym() else { return Err(v.error("E103", "`:class` takes the name of a component class, without quotes")) };
        let class = n.text.strip_prefix("td/").unwrap_or(&n.text);
        let cat = &self.target.catalog;
        let comps = || cat.classes.iter().filter(|c| c.1.family == "COMP").map(|c| c.0.as_str());
        let near = |d: Box<Diagnostic>| match nearest(class, comps()) {
            Some(n) => d.fix(format!("did you mean `{n}`?"), Some(n.clone())),
            None => d,
        };
        match cat.classes.get(class) {
            None => {
                let d = Diagnostic::error("E301", format!("component class `{class}` is not in the catalog for {}", cat.target()));
                return Err(v.locate(near(d)));
            }
            Some(k) if k.family != "COMP" => {
                let d = Diagnostic::error("E210", format!("{class} is no component and holds no operators")).types("COMP", &k.family);
                return Err(v.locate(near(d)));
            }
            Some(_) => {}
        }
        match self.target.contents(class) {
            Some(k) if self.target.tox(class).is_some() => {
                let d = Diagnostic::error("E210", format!("a program cannot fill {class}: {}", k.source));
                Err(v.locate(d).fix(format!("make it an operator, `(td/{class} ...)`; its parameters and wires are yours"), None))
            }
            Some(k) if k.contents == Contents::Own => {
                let d = Diagnostic::error("E210", format!("a program cannot fill {class}: TouchDesigner decides what is in it"));
                Err(v.locate(d).contract(&k.source).fix(format!("make it an operator, `(td/{class} ...)`"), None))
            }
            Some(_) => Ok(class.into()),
            None => {
                let m = format!("whether {class} keeps the operators that a program puts into it is not known");
                self.warnings.push(*v.locate(Diagnostic::warning("W312", m)));
                Ok(class.into())
            }
        }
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

    /// `[(ref a) (ref b)]` for a parameter that takes several operators. Each is checked on its own.
    fn references(&mut self, class: &str, name: &str, p: &Param, v: &Syn, items: &[Syn]) -> Res<Expr> {
        if !self.target.several(class, name) {
            return Err(self.single(class, name, v));
        }
        if items.is_empty() {
            return Err(v.error("E210", format!("{class}.{name} is an empty list; leave the parameter out instead")));
        }
        let mut out = vec![];
        for x in items {
            let e = self.parameter(class, name, p, x)?;
            if !matches!(e.ty, Ty::Ref(_)) {
                return Err(
                    x.locate(Diagnostic::error("E210", "a list names operators one by one, each as `(ref x)`").types("(Ref OP)", &e.ty))
                );
            }
            out.push(e);
        }
        Ok(self.expr(v, Kind::List(out), Ty::List(Box::new(Ty::Ref("OP".into())))))
    }

    fn single(&self, class: &str, name: &str, v: &Syn) -> Box<Diagnostic> {
        let d = Diagnostic::error("E210", format!("{class}.{name} takes one operator, not a list")).types("(Ref OP)", "(List (Ref OP))");
        v.locate(d).fix("write `(ref x)` without brackets", None)
    }

    pub(crate) fn parameter(&mut self, class: &str, name: &str, p: &Param, v: &Syn) -> Res<Expr> {
        let kind = self.target.kind(class, name);
        if let (ParKind::Ref(_), Some(items)) = (&kind, v.vector()) {
            return self.references(class, name, p, v, items);
        }
        let hint = match &kind {
            ParKind::Float => Some(Ty::F32),
            ParKind::Int => Some(Ty::Int),
            _ => None,
        };
        let e = self.infer_raw(v, hint.as_ref())?;
        let target = self.target;
        // A list that was made elsewhere, for example by `for`.
        if let (ParKind::Ref(_), Ty::List(item)) = (&kind, &e.ty) {
            let one = self.choose(self.expr(v, e.kind.clone(), (**item).clone()), v, &|c| target.fit(class, name, c))?;
            let fits = matches!(&one.ty, Ty::Ref(c) if target.fit(class, name, c) != Fit::No);
            if fits && target.several(class, name) {
                let whole = matches!(&one.kind, Kind::Builtin("component", ..)) && !matches!(&e.kind, Kind::Builtin("component", ..));
                let ty = Ty::List(Box::new(one.ty));
                return Ok(if whole { self.expr(v, Kind::Builtin("component", vec![e], vec![]), ty) } else { Expr { ty, ..e } });
            }
            if fits {
                return Err(self.single(class, name, v));
            }
        }
        let e = self.choose(e, v, &|c| target.fit(class, name, c))?;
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
                ParKind::Ref(_) => match &t {
                    Ty::Ref(source) => {
                        let fit = self.target.fit(class, name, source);
                        // What a person picks later is not known to be general.
                        if let (Fit::Open, false, Some(r)) = (fit, live, self.target.reference(class, name)) {
                            let m = format!("{class}.{name} takes {}; whether it takes {source} is not known", any_of(&r.accepts));
                            self.warnings.push(*v.locate(Diagnostic::warning("W312", m)).contract(&r.source));
                        }
                        fit != Fit::No
                    }
                    // A pattern of names. Elaboration looks at the text.
                    Ty::Str => self.target.several(class, name),
                    _ => false,
                },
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
            ParKind::Ref(w) => format!("(Ref {})", w.join(" | ")),
            k => format!("{k:?}"),
        };
        let mut d = Diagnostic::error("E210", format!("{class}.{name} does not accept {}", e.ty)).types(want, &e.ty).contract(&match self
            .target
            .reference(class, name)
        {
            Some(r) if r.evidence != Proof::Unresolved => format!("{}; the catalog declares {}", r.source, p.ty),
            _ => format!("declared type {}", p.ty),
        });
        if let (ParKind::Ref(_), Ty::Op(_) | Ty::Fam(_)) = (&kind, &e.ty) {
            d = d.fix("pass a reference, not the output", Some(format!("(ref {})", v.print())));
        }
        Err(v.locate(d))
    }
}
