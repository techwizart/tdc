//! Parameters of operators: which values the catalog lets them take, and what a build-time value becomes.
use super::RESERVED;
use crate::check::Checker;
use crate::elab::{Elab, V};
use std::rc::Rc;
use tdc_ir::ir::*;
use tdc_schema::resolve::{Fit, Item, Proof, any_of};
use tdc_schema::schema::{Class, Menu, ParKind, Param, Params, nearest};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Node, Origin, Syn};
use tdc_types::scalar::Lit;
use tdc_types::types::*;

/// A value of a known type that is given to a parameter.
struct Given<'a> {
    class: &'a str,
    /// The parameter: its name, its row in the catalog and what it takes.
    name: &'a str,
    p: &'a Param,
    kind: &'a ParKind,
    /// Type of the value, and the value in the source.
    found: &'a Ty,
    v: &'a Syn,
}

/// Whether a number in the source has more digits, or is larger, than single precision holds.
fn wide(v: &Syn) -> bool {
    match &v.node {
        Node::Dec(d, _) => (*d as f32).to_string().parse() != Ok(*d),
        Node::Int(i) => (*i as f32) as i128 != *i as i128,
        _ => false,
    }
}

impl Checker<'_> {
    /// Parameters of an operator or a component: name, place of the name, value.
    pub(crate) fn fields(&mut self, class: &str, c: &Class, fields: Vec<(&str, &Syn, &Syn)>) -> Res<Vec<(String, Expr)>> {
        let cat = &self.target.catalog;
        let mut params: Vec<(String, Expr)> = vec![];
        for (k, at, v) in fields {
            let Some(p) = c.params.get(k) else {
                let mut d =
                    Diagnostic::error("E302", format!("{class} has no parameter `{k}`")).contract(&format!("catalog {}", cat.target()));
                if RESERVED.contains(&k) {
                    d = d.fix(format!("`:{k}` is a word of the language and stands outside `:pars`"), None);
                } else if let Some(members) = c.groups.get(k) {
                    let all: Vec<String> = members.iter().map(|m| format!(":{m}")).collect();
                    d = d.fix(format!("`{k}` is a group; write its parameters one by one: {}", all.join(" ")), None);
                } else if matches!(k, "class" | "as" | "initial") && c.family == "COMP" {
                    d = d.fix(format!("`:{k}` belongs to a component with a network: `(component :class {class} :{k} ... body)`"), None);
                } else if c.hidden.contains_key(k) {
                    d.message = format!(
                        "{class}.{k} is hidden in TouchDesigner, so nobody knows whether it still does anything, and a program cannot set it"
                    );
                    d = d.fix(format!("`tdl schema inspect {class} {k}` shows what is known about it"), None);
                } else if let Some(n) = self.target.meant(class, k) {
                    d = d.fix(self.target.proposal(class, &n), Some(format!(":{n}")));
                }
                return Err(at.locate(d));
            };
            if params.iter().any(|x| x.0 == k) {
                return Err(at.error("E202", format!("parameter `{k}` has two writers")));
            }
            if p.ty == Params::SEQUENCE {
                if self.blocks(class, c, k, v, &mut params)? {
                    continue;
                }
                let m = format!("`{k}` counts the numbered blocks of {class}, which is done for you; write the blocks, such as `:{k}1...`");
                self.warnings.push(*at.locate(Diagnostic::warning("W312", m)));
            }
            params.push((k.to_string(), self.parameter(class, k, p, v)?));
        }
        Ok(params)
    }

    /// `:vec [{:name "uGain" :valuex 1.0} ...]`: one record for each numbered block. The list may be computed. False if `v` is no list.
    fn blocks(&mut self, class: &str, c: &Class, list: &str, v: &Syn, out: &mut Vec<(String, Expr)>) -> Res<bool> {
        let row = |i: usize, key: &str, at: &Syn| {
            let name = format!("{list}{i}{key}");
            c.params.get(&name).cloned().map(|p| (name, p)).ok_or_else(|| {
                let first = format!("{list}0");
                let known = c.params.keys().filter_map(|k| k.strip_prefix(&first));
                let d = Diagnostic::error("E302", format!("a block of {class}.{list} has no `{key}`"));
                at.locate(match nearest(key, known) {
                    Some(n) => d.fix(format!("did you mean `:{n}`?"), Some(format!(":{n}"))),
                    None => d,
                })
            })
        };
        if let Some(items) = v.vector().filter(|v| v.iter().all(|x| matches!(x.node, Node::Record(_)))) {
            for (i, item) in items.iter().enumerate() {
                let Node::Record(r) = &item.node else { unreachable!("every item is a record") };
                for (key, _, x) in r {
                    let (name, p) = row(i, key, x)?;
                    if out.iter().any(|o| o.0 == name) {
                        return Err(x.error("E202", format!("parameter `{name}` has two writers")));
                    }
                    let e = self.parameter(class, &name, &p, x)?;
                    out.push((name, e));
                }
            }
            return Ok(true);
        }
        let e = self.infer_raw(v, None)?;
        let Ty::List(item) = &e.ty else { return Ok(false) };
        let Ty::Rec(fields) = &**item else {
            return Err(v.locate(
                Diagnostic::error("E210", format!("{class}.{list} takes a list of records, one for each block"))
                    .types("(List {...})", &e.ty),
            ));
        };
        for (key, found) in fields {
            let (name, p) = row(0, key, v)?;
            let kind = self.kind_of(class, &name, &p);
            let given = Given { class, name: &name, p: &p, kind: &kind, found, v };
            if !self.accepts(&given)? {
                return Err(self.refused(&given));
            }
        }
        out.push((list.into(), e));
        Ok(true)
    }

    /// Checks a parameter that is read by name. Components may have custom parameters, which the catalog cannot list.
    pub(crate) fn parameter_of(&mut self, s: &Syn, class: &str, own: &Own, name: &str) -> Res<()> {
        if tdc_schema::controls::find(own, name).is_some() {
            return Ok(());
        }
        if let Some(n) = crate::controls::host_name(name).filter(|n| tdc_schema::controls::find(own, n).is_some()) {
            let d = Diagnostic::error("E302", format!("the control is called `{n}` in TouchDesigner"));
            return Err(s.locate(d.fix(format!("write `:{n}`"), Some(format!(":{n}")))));
        }
        if !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(s.error("E302", format!("`{name}` is not a parameter name")));
        }
        match self.target.catalog.classes.get(class) {
            Some(k) if k.params.contains_key(name) => {}
            Some(k) if k.family != "COMP" => {
                let d = Diagnostic::error("E302", format!("{class} has no parameter `{name}`"));
                return Err(s.locate(match self.target.meant(class, name) {
                    Some(n) => d.fix(self.target.proposal(class, &n), Some(format!(":{n}"))),
                    None => d,
                }));
            }
            _ => {
                let d = Diagnostic::warning("W312", format!("parameter `{name}` is not described by the catalog"));
                self.warnings.push(*s.locate(d));
            }
        }
        Ok(())
    }

    /// `[(ref a) (ref b)]` for a parameter that takes several operators. Each is checked on its own.
    fn references(&mut self, class: &str, name: &str, p: &Param, v: &Syn, items: &[Syn]) -> Res<Expr> {
        self.takes_several(class, name, p, v, items.len() > 1)?;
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

    /// An error where a parameter takes one operator, a warning where nobody knows whether it takes `more`.
    fn takes_several(&mut self, class: &str, name: &str, p: &Param, v: &Syn, more: bool) -> Res<()> {
        match self.several(class, name, p) {
            Fit::No => {
                let d = Diagnostic::error("E210", format!("{class}.{name} takes one operator, not a list"))
                    .types("(Ref OP)", "(List (Ref OP))");
                return Err(v.locate(d).fix("write `(ref x)` without brackets", None));
            }
            Fit::Open if more => {
                let m = format!("whether {class}.{name} takes several operators or a pattern is not known");
                self.warnings.push(*v.locate(Diagnostic::warning("W312", m)));
            }
            _ => {}
        }
        Ok(())
    }

    fn several(&self, class: &str, name: &str, p: &Param) -> Fit {
        let known = self.target.catalog.classes.get(class).is_some_and(|c| c.params.contains_key(name));
        if known { self.target.several(class, name) } else { self.target.catalog.several(p) }
    }

    /// What a parameter takes. One that only the program knows is in no class, so its own row says it.
    fn kind_of(&self, class: &str, name: &str, p: &Param) -> ParKind {
        let known = self.target.catalog.classes.get(class).is_some_and(|c| c.params.contains_key(name));
        if known { self.target.kind(class, name) } else { self.target.catalog.kind(p) }
    }

    fn fit_of(&self, class: &str, name: &str, kind: &ParKind, source: &str) -> Fit {
        let cat = &self.target.catalog;
        if cat.classes.get(class).is_some_and(|c| c.params.contains_key(name)) {
            return self.target.fit(class, name, source);
        }
        match kind {
            ParKind::Ref(all) if all.iter().any(|w| cat.is_a(source, w)) => Fit::Yes,
            ParKind::Ref(all) if all.iter().any(|w| cat.is_a(w, source)) => Fit::Open,
            _ => Fit::No,
        }
    }

    pub(crate) fn parameter(&mut self, class: &str, name: &str, p: &Param, v: &Syn) -> Res<Expr> {
        let kind = self.kind_of(class, name, p);
        if let (ParKind::Ref(_), Some(items)) = (&kind, v.vector()) {
            return self.references(class, name, p, v, items);
        }
        let hint = match self.target.catalog.likely(p).as_ref().unwrap_or(&kind) {
            // The host holds more digits than a calculation of the language, so a number that needs them keeps them.
            ParKind::Float if wide(v) => Some(Ty::F64),
            ParKind::Float => Some(Ty::F32),
            ParKind::Int => Some(Ty::Int),
            _ => None,
        };
        let e = self.infer_raw(v, hint.as_ref())?;
        if kind == ParKind::Pulse && matches!(&e.kind, Kind::Builtin("opaque" | "bind", ..)) {
            let d = Diagnostic::error("E610", format!("{class}.{name} is an event, which no expression or bind can hold"));
            return Err(v.locate(d.fix("declare it with `(pulse)` and send it with `tdl pulse`", None)));
        }
        let this: &Self = self;
        let known: Vec<(String, Fit)> =
            this.classes_in(&e.ty).into_iter().map(|c| (c.clone(), this.fit_of(class, name, &kind, &c))).collect();
        let fit = |c: &str| known.iter().find(|k| k.0 == c).map_or(Fit::No, |k| k.1);
        if let (ParKind::Ref(_), Ty::List(item)) = (&kind, &e.ty) {
            let one = self.choose(self.expr(v, e.kind.clone(), (**item).clone()), v, &fit)?;
            if matches!(&one.ty, Ty::Ref(c) if fit(c) != Fit::No) {
                return self.made_list((class, name, p), e, one, v);
            }
        }
        let e = self.choose(e, v, &fit)?;
        let given = Given { class, name, p, kind: &kind, found: &e.ty, v };
        if self.accepts(&given)? { Ok(e) } else { Err(self.refused(&given)) }
    }

    /// A list of references that was made elsewhere, for example by `for`. `item` is what an item of it means here.
    fn made_list(&mut self, (class, name, p): (&str, &str, &Param), e: Expr, item: Expr, v: &Syn) -> Res<Expr> {
        self.takes_several(class, name, p, v, true)?;
        let whole = matches!(&item.kind, Kind::Builtin("component", ..)) && !matches!(&e.kind, Kind::Builtin("component", ..));
        let ty = Ty::List(Box::new(item.ty));
        Ok(if whole { self.expr(v, Kind::Builtin("component", vec![e], vec![]), ty) } else { Expr { ty, ..e } })
    }

    /// Whether the parameter takes the value. Warns where that is not known.
    fn accepts(&mut self, x: &Given) -> Res<bool> {
        let Given { class, name, p, kind, found, v } = *x;
        // The host calculates a live value and turns it into the number that the parameter takes.
        let live = matches!(found, Ty::Driver(_));
        let t = match found {
            Ty::Sig(t, d) if d == FRAME => t,
            Ty::Channel(t) | Ty::Driver(t) => t,
            t => t,
        };
        if live && *t == Ty::Opaque("any".into()) {
            return Ok(true);
        }
        if live && *t == Ty::Opaque("export".into()) {
            use ParKind::*;
            return Ok(matches!(kind, Float | Int | Bool | Menu | OpenMenu | Unknown));
        }
        Ok(match kind {
            ParKind::Float => match t {
                Ty::F32 | Ty::F64 => true,
                Ty::Int => live,
                Ty::Unit(d) => self.unit_of(class, name, *d, v).map(|()| true)?,
                _ => false,
            },
            ParKind::Int => *t == Ty::Int || live && *t == Ty::Bool,
            ParKind::Bool => *t == Ty::Bool,
            ParKind::Str => *t == Ty::Str,
            ParKind::Menu => matches!(t, Ty::Str | Ty::Kw) || *t == Ty::Menu(class.into(), name.into()),
            ParKind::OpenMenu => matches!(t, Ty::Str | Ty::Kw | Ty::OpenMenu),
            ParKind::Pulse => *t == Ty::Pulse,
            ParKind::Ref(_) => match t {
                Ty::Ref(source) => self.accepts_operator(x, source, live),
                // A pattern of names. Elaboration looks at the text.
                Ty::Str if self.several(class, name, p) == Fit::No => false,
                Ty::Str => self.takes_several(class, name, p, v, true).map(|()| true)?,
                _ => false,
            },
            ParKind::Unknown => {
                let agrees = match self.target.catalog.likely(p) {
                    Some(ParKind::Float) => matches!(t, Ty::F32 | Ty::F64),
                    Some(ParKind::Int) => *t == Ty::Int,
                    Some(ParKind::Bool) => *t == Ty::Bool,
                    Some(ParKind::Str | ParKind::Menu | ParKind::OpenMenu) => *t == Ty::Str,
                    _ => false,
                };
                if !agrees {
                    let hint = p.help_style.as_deref().unwrap_or("none");
                    let m = format!("the type of {class}.{name} is unresolved (help style: {hint})");
                    self.warnings.push(*v.locate(Diagnostic::warning("W312", m)));
                }
                matches!(t, Ty::F32 | Ty::F64 | Ty::Int | Ty::Bool | Ty::Str | Ty::Ref(_))
            }
        })
    }

    /// Classes that a reference may mean.
    fn classes_in(&self, t: &Ty) -> Vec<String> {
        match t {
            Ty::Comp { class, value, .. } => [vec![class.clone()], self.classes_in(value)].concat(),
            Ty::List(t) => self.classes_in(t),
            Ty::Ref(c) => vec![c.clone()],
            _ => vec![],
        }
    }

    fn accepts_operator(&mut self, x: &Given, source: &str, live: bool) -> bool {
        let Given { class, name, v, kind, .. } = *x;
        let fit = self.fit_of(class, name, kind, source);
        // What a person picks later is not known to be general.
        if let (Fit::Open, false, Some(r)) = (fit, live, self.target.reference(class, name)) {
            let m = format!("{class}.{name} takes {}; whether it takes {source} is not known", any_of(&r.accepts));
            self.warnings.push(*v.locate(Diagnostic::warning("W312", m)).contract(&r.source));
        }
        fit != Fit::No
    }

    /// Requires that the adapter confirms the unit of a parameter.
    fn unit_of(&self, class: &str, name: &str, d: Dim, v: &Syn) -> Res<()> {
        let adapters = &self.target.adapters;
        let known = adapters.classes.get(class).and_then(|c| c.units.get(name)).map(String::as_str);
        if known == Some(d.name()) {
            return Ok(());
        }
        Err(v.locate(
            Diagnostic::error("E210", format!("the unit of {class}.{name} is not confirmed as {}", d.name()))
                .types(known.unwrap_or("unknown unit"), d.name())
                .contract(&format!("adapter {}", adapters.name)),
        ))
    }

    fn refused(&self, x: &Given) -> Box<Diagnostic> {
        let Given { class, name, p, kind, found, v } = *x;
        let want = match kind {
            ParKind::Ref(w) => format!("(Ref {})", w.join(" | ")),
            k => format!("{k:?}"),
        };
        let contract = match self.target.reference(class, name) {
            Some(r) if r.evidence != Proof::Unresolved => format!("{}; the catalog declares {}", r.source, p.ty),
            _ => format!("declared type {}", p.ty),
        };
        let mut d = Diagnostic::error("E210", format!("{class}.{name} does not accept {found}")).types(want, found).contract(&contract);
        if let (ParKind::Ref(_), Ty::Op(_) | Ty::Fam(_)) = (kind, found) {
            d = d.fix("pass a reference, not the output", Some(format!("(ref {})", v.print())));
        }
        v.locate(d)
    }
}

impl Elab<'_> {
    /// Values of parameters, each with the place that its messages name.
    pub(crate) fn params(&mut self, class: &str, all: &[(String, Expr)], env: &mut Vec<V>) -> Res<Vec<(String, PVal, Rc<Origin>)>> {
        let known = self.target.catalog.classes.get(class).map(|c| &c.params);
        let mut out: Vec<(String, PVal, Rc<Origin>)> = vec![];
        for (k, x) in all {
            let v = self.at(k.clone(), |s| s.eval(x, env))?;
            let list = if let V::List(v) = v.peel() { Some(v) } else { None };
            let rows: Vec<(String, V)> = match list.filter(|_| known.and_then(|p| p.get(k)).is_some_and(|p| p.ty == Params::SEQUENCE)) {
                Some(blocks) => {
                    let fields = |(i, b): (usize, &V)| {
                        if let V::Rec(r) = b.peel() { r.iter().map(|(f, v)| (format!("{k}{i}{f}"), v.clone())).collect() } else { vec![] }
                    };
                    blocks.iter().enumerate().flat_map(fields).collect()
                }
                None => vec![(k.clone(), v)],
            };
            for (k, v) in rows {
                if out.iter().any(|o| o.0 == k) {
                    return self.fail("E202", format!("parameter `{k}` has two writers"), &x.origin);
                }
                self.menu(class, &k, &v, x)?;
                self.told_apart(class, &k, &v, x)?;
                let p = self.pval(&v, x)?;
                out.push((k, p, x.origin.clone()));
            }
        }
        Ok(out)
    }

    /// Value of a parameter.
    pub(crate) fn pval(&mut self, v: &V, x: &Expr) -> Res<PVal> {
        Ok(match v.peel() {
            V::Ref(i) => PVal::Ref(*i),
            V::Direct(i) => PVal::Direct(vec![(*i, true)]),
            V::List(all) => {
                let one = |v: &V| match v.peel() {
                    V::Ref(i) => Some((*i, false)),
                    V::Direct(i) => Some((*i, true)),
                    _ => None,
                };
                match all.iter().map(one).collect::<Option<Vec<_>>>() {
                    Some(v) if v.is_empty() => {
                        return self.fail("E210", "the list names no operator; leave the parameter out instead", &x.origin);
                    }
                    Some(v) if v.iter().any(|v| v.1) => PVal::Direct(v),
                    Some(v) if v.len() == 1 => PVal::Ref(v[0].0),
                    Some(v) => PVal::Refs(v.into_iter().map(|v| v.0).collect()),
                    None => return self.fail("E210", "a list in a parameter holds only references, `(ref x)`", &x.origin),
                }
            }
            V::Driver(d) => d.clone(),
            v => PVal::Set(self.atom(v, x)?),
        })
    }

    /// Compares a build-time menu key with the catalog. Only a closed menu rejects a value, and a text with a menu takes every text: there the
    /// items are suggestions.
    fn menu(&mut self, class: &str, param: &str, v: &V, x: &Expr) -> Res<()> {
        let (V::Lit(Lit::Str(key)) | V::Kw(key)) = v.peel() else { return Ok(()) };
        let cat = &self.target.catalog;
        let Some(p) = cat.classes.get(class).and_then(|c| c.params.get(param)) else { return Ok(()) };
        if cat.reference(p).is_some() {
            if tdc_schema::resolve::is_pattern(key) {
                return Ok(());
            }
            let m = format!("{key:?} is no pattern of names for {class}.{param}; it has no `*` or another sign of one");
            return self.fail("E210", m, &x.origin).map_err(|d: Box<Diagnostic>| {
                d.fix("name operators with `(ref x)`, several as `[(ref a) (ref b)]`; then they are checked and follow a new name", None)
            });
        }
        let d = match cat.item(p, key) {
            Item::Free | Item::Listed => return Ok(()),
            Item::Refused(Menu { numbers: Some(most), source, .. }) => {
                let such = p.default.as_ref().and_then(|d| d.value.as_str()).unwrap_or("0");
                let what = format!("the items of {class}.{param} have numbers and no names, and TouchDesigner takes {key:?} for \"0\"");
                return self.fail("E313", what, &x.origin).map_err(|d: Box<Diagnostic>| {
                    d.contract(source).fix(format!("write a number from 0 to {most} as text; the default is {such:?}"), None)
                });
            }
            Item::Refused(m) => {
                return self
                    .fail("E313", format!("{class}.{param} has no menu item {key:?}"), &x.origin)
                    .map_err(|d: Box<Diagnostic>| d.contract(&m.source));
            }
            Item::Unlisted(Menu { numbers: Some(most), source, .. }) => {
                let what = format!(
                    "the items of {class}.{param} have the numbers 0 to {most}; TouchDesigner keeps {key:?}, but nobody knows an item with that number"
                );
                Diagnostic::warning("W311", what).contract(source)
            }
            Item::Unlisted(m) => {
                let d = Diagnostic::warning("W311", format!("{key:?} is not among the known items of {class}.{param}")).contract(&m.source);
                match m.named(key).map(String::from).or_else(|| nearest(key, m.values.iter().map(String::as_str))) {
                    Some(n) => d.fix(format!("did you mean {n:?}?"), Some(tdc_syntax::syntax::quote(&n))),
                    None => d,
                }
            }
            Item::NoList => Diagnostic::warning("W312", format!("the menu items of {class}.{param} are unknown")),
        };
        let d = *d.at(&x.origin.span);
        if !self.warnings.contains(&d) {
            self.warnings.push(d);
        }
        Ok(())
    }
}
