//! Name resolution and bidirectional type checking of expanded modules.
use std::collections::{BTreeMap, BTreeSet};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, Span};
use tdc_syntax::expand::Modules;
use tdc_syntax::syntax::{Name, Node, Syn};
use tdc_types::types::*;

mod fit;
mod forms;

#[derive(Clone)]
pub(crate) struct Global {
    pub kind: GlobalKind,
    pub form: Syn,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum GlobalKind {
    Fn,
    Patch,
    Def,
    Type,
    Extern,
}

pub struct Checker<'a> {
    pub(crate) target: &'a Target,
    pub(crate) modules: &'a Modules,
    pub(crate) globals: BTreeMap<Gid, Global>,
    pub(crate) sigs: BTreeMap<Gid, (Vec<Ty>, Ty)>,
    pub(crate) unit: Unit,
    pub(crate) scope: Vec<(Name, Ty)>,
    pub(crate) module: String,
    pub(crate) current: Option<Gid>,
    calls: BTreeMap<Gid, BTreeMap<Gid, Span>>,
    busy: BTreeSet<Gid>,
    types: BTreeMap<Gid, Ty>,
    pub(crate) in_patch: bool,
    pub warnings: Vec<Diagnostic>,
}

pub fn check(modules: &Modules, target: &Target) -> Res<(Unit, Vec<Diagnostic>)> {
    let mut c = Checker {
        target,
        modules,
        globals: BTreeMap::new(),
        sigs: BTreeMap::new(),
        unit: Unit { root: modules.order.last().cloned().unwrap_or_default(), ..Unit::default() },
        scope: vec![],
        module: String::new(),
        current: None,
        calls: BTreeMap::new(),
        busy: BTreeSet::new(),
        types: BTreeMap::new(),
        in_patch: false,
        warnings: vec![],
    };
    c.run()?;
    // Some operands are typed twice, once without a hint.
    let mut warnings: Vec<Diagnostic> = vec![];
    c.warnings.into_iter().for_each(|w| {
        if !warnings.contains(&w) {
            warnings.push(w)
        }
    });
    Ok((c.unit, warnings))
}

/// Positional arguments followed by keyword arguments.
pub(crate) struct Args<'s> {
    pub pos: Vec<&'s Syn>,
    pub kw: Vec<(&'s str, &'s Syn, &'s Syn)>,
}

impl<'s> Args<'s> {
    /// Value of the keyword argument `:k`.
    pub(crate) fn option(&self, k: &str) -> Option<&'s Syn> {
        self.kw.iter().find(|x| x.0 == k).map(|x| x.2)
    }

    /// Value of the keyword argument `:k` if it is a literal text.
    pub(crate) fn text(&self, k: &str) -> Option<String> {
        if let Node::Str(s) = &self.option(k)?.node { Some(s.clone()) } else { None }
    }
}

pub(crate) fn split_args(items: &[Syn]) -> Res<Args<'_>> {
    let n = items.iter().position(|s| s.kw().is_some()).unwrap_or(items.len());
    // A lone trailing keyword is a value, for example `(= op :add)`.
    if n + 1 == items.len() {
        return Ok(Args { pos: items.iter().collect(), kw: vec![] });
    }
    let mut kw: Vec<(&str, &Syn, &Syn)> = vec![];
    for c in items[n..].chunks(2) {
        let Some(k) = c[0].kw() else { return Err(c[0].error("E211", "positional arguments must precede keyword arguments")) };
        let Some(v) = c.get(1) else { return Err(c[0].error("E211", format!("keyword argument `:{k}` has no value"))) };
        if kw.iter().any(|x| x.0 == k) {
            return Err(c[0].error("E202", format!("keyword argument `:{k}` is given twice")));
        }
        kw.push((k, &c[0], v));
    }
    Ok(Args { pos: items[..n].iter().collect(), kw })
}

pub(crate) fn is_literal(s: &Syn) -> bool {
    matches!(s.node, Node::Int(_) | Node::Dec(..))
}

impl<'a> Checker<'a> {
    fn run(&mut self) -> Res<()> {
        self.collect()?;
        self.signatures()?;
        // Bodies are checked in source order so that the first error is the earliest one.
        for m in &self.modules.order {
            for f in &self.modules.map[m].forms {
                let id = Gid { module: m.clone(), name: f.list().expect("list")[1].sym().expect("checked").clone() };
                match self.globals[&id].kind {
                    // One that gives a component is checked as soon as somebody calls it.
                    GlobalKind::Fn if self.unit.fns.contains_key(&id) => {}
                    GlobalKind::Fn | GlobalKind::Patch => self.function(&id, f)?,
                    GlobalKind::Def => drop(self.def_type(&id, f)?),
                    GlobalKind::Type => drop(self.alias_type(&id, f)?),
                    GlobalKind::Extern => {}
                }
            }
        }
        self.recursion()
    }

    fn collect(&mut self) -> Res<()> {
        for m in &self.modules.order {
            for f in &self.modules.map[m].forms {
                let items = f.list().expect("expander returns lists");
                let kind = match f.head().map(|h| h.text.as_str()) {
                    Some("defn") => GlobalKind::Fn,
                    Some("defpatch") => GlobalKind::Patch,
                    Some("def") => GlobalKind::Def,
                    Some("deftype") => GlobalKind::Type,
                    _ => GlobalKind::Extern,
                };
                let name = items.get(1).and_then(Syn::sym).ok_or_else(|| f.error("E103", "a definition needs a name"))?;
                self.globals.insert(Gid { module: m.clone(), name: name.clone() }, Global { kind, form: f.clone() });
            }
        }
        Ok(())
    }

    /// Types of everything that a body can call.
    fn signatures(&mut self) -> Res<()> {
        for (id, g) in self.globals.clone() {
            self.module = id.module.clone();
            let items = g.form.list().expect("list");
            match g.kind {
                GlobalKind::Fn => {
                    let ps = self.params(&items[2], None)?;
                    let r = if gives_component(&items[3]) { component_result() } else { self.ty(&items[3])? };
                    self.sigs.insert(id, (ps.into_iter().map(|p| p.1).collect(), r));
                }
                GlobalKind::Extern => {
                    let e = crate::foreign::parse_extern(self, &g.form)?;
                    self.unit.externs.insert(id, e);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn recursion(&self) -> Res<()> {
        fn visit(c: &Checker, g: &Gid, path: &mut Vec<Gid>, done: &mut BTreeSet<Gid>) -> Res<()> {
            if done.contains(g) {
                return Ok(());
            }
            path.push(g.clone());
            for (n, span) in c.calls.get(g).into_iter().flatten() {
                if let Some(i) = path.iter().position(|p| p == n) {
                    let ring: Vec<String> = path[i..].iter().chain([n]).map(|g| g.to_string()).collect();
                    return Err(Diagnostic::error("E222", format!("recursive definitions: {}", ring.join(" -> "))).at(span));
                }
                visit(c, n, path, done)?;
            }
            path.pop();
            done.insert(g.clone());
            Ok(())
        }
        let mut done = BTreeSet::new();
        self.calls.keys().try_for_each(|g| visit(self, g, &mut vec![], &mut done))
    }

    pub(crate) fn note_call(&mut self, to: &Gid, at: &Syn) {
        if let Some(from) = &self.current {
            self.calls.entry(from.clone()).or_default().entry(to.clone()).or_insert_with(|| at.span().clone());
        }
    }

    /// Resolves a free name: definitions of this expansion, then the defining module.
    pub(crate) fn global(&self, n: &Name) -> Option<Gid> {
        for k in (1..=n.marks.len()).rev() {
            let id = Gid { module: self.module.clone(), name: Name { text: n.text.clone(), marks: n.marks[..k].to_vec() } };
            if self.globals.contains_key(&id) {
                return Some(id);
            }
        }
        let home = n.marks.first().map_or(self.module.clone(), |m| m.module.clone());
        let id = match n.text.split_once('/') {
            Some((alias, rest)) if !rest.is_empty() => {
                Gid { module: self.modules.map.get(&home)?.uses.get(alias)?.clone(), name: Name::plain(rest) }
            }
            _ => Gid { module: home, name: Name::plain(&n.text) },
        };
        self.globals.contains_key(&id).then_some(id)
    }

    pub(crate) fn ty(&mut self, s: &Syn) -> Res<Ty> {
        // Aliases are resolved first because the type parser borrows the checker immutably.
        let mut names = BTreeSet::new();
        fn collect(s: &Syn, out: &mut BTreeSet<Name>) {
            match &s.node {
                Node::Sym(n) => {
                    out.insert(n.clone());
                }
                Node::List(v) | Node::Vector(v) => v.iter().for_each(|x| collect(x, out)),
                Node::Record(v) => v.iter().for_each(|x| collect(&x.2, out)),
                _ => {}
            }
        }
        collect(s, &mut names);
        let mut found = BTreeMap::new();
        for n in names {
            if let Some(id) = self.global(&n)
                && self.globals[&id].kind == GlobalKind::Type
            {
                let form = self.globals[&id].form.clone();
                found.insert(n, self.alias_type(&id, &form)?);
            }
        }
        parse_type(s, &self.target.catalog, &|n| found.get(n).cloned())
    }

    fn alias_type(&mut self, id: &Gid, f: &Syn) -> Res<Ty> {
        if let Some(t) = self.types.get(id) {
            return Ok(t.clone());
        }
        let Some([_, _, t]) = f.list() else { return Err(f.error("E103", "expected `(deftype Name Type)`")) };
        if !self.busy.insert(id.clone()) {
            return Err(f.error("E222", format!("type `{id}` refers to itself")));
        }
        let home = std::mem::replace(&mut self.module, id.module.clone());
        let r = self.ty(t);
        self.module = home;
        self.busy.remove(id);
        self.types.insert(id.clone(), r.clone()?);
        r
    }

    fn def_type(&mut self, id: &Gid, f: &Syn) -> Res<Ty> {
        if let Some(e) = self.unit.defs.get(id) {
            return Ok(e.ty.clone());
        }
        let (value, want) = match f.list() {
            Some([_, _, v]) => (v, None),
            Some([_, _, t, v]) => (v, Some(t)),
            _ => return Err(f.error("E103", "expected `(def name expr)` or `(def name Type expr)`")),
        };
        if !self.busy.insert(id.clone()) {
            return Err(f.error("E222", format!("definition `{id}` refers to itself")));
        }
        let saved =
            (std::mem::take(&mut self.scope), std::mem::replace(&mut self.module, id.module.clone()), self.current.replace(id.clone()));
        let r = (|| {
            let e = match want {
                Some(t) => {
                    let t = self.ty(t)?;
                    self.want(value, &t)?
                }
                None => self.infer(value, None)?,
            };
            if !e.ty.is_static() {
                return Err(value.error("E221", format!("`def` holds build-time values, found {}", e.ty)));
            }
            Ok(e)
        })();
        (self.scope, self.module, self.current) = saved;
        self.busy.remove(id);
        let e = r?;
        let t = e.ty.clone();
        self.unit.defs.insert(id.clone(), e);
        Ok(t)
    }

    /// Parameter list. `infer` supplies types for unannotated lambda parameters.
    pub(crate) fn params(&mut self, s: &Syn, infer: Option<&[Ty]>) -> Res<Vec<(Name, Ty)>> {
        let v = s.vector().ok_or_else(|| s.error("E103", "expected a parameter vector"))?;
        let mut out: Vec<(Name, Ty)> = vec![];
        for (i, p) in v.iter().enumerate() {
            let (n, t) = match (&p.node, infer) {
                (Node::Vector(x), _) if x.len() == 2 && x[0].sym().is_some() => (x[0].sym().expect("checked"), self.ty(&x[1])?),
                (Node::Sym(n), Some(ts)) if i < ts.len() => (n, ts[i].clone()),
                _ => return Err(p.error("E103", "a parameter is written `[name Type]`")),
            };
            if out.iter().any(|o| o.0 == *n) {
                return Err(p.error("E202", format!("parameter `{}` is repeated", n.text)));
            }
            out.push((n.clone(), t));
        }
        Ok(out)
    }

    /// Parameters and result of a function. A component is as wide as its body makes it, so the body is checked first.
    pub(crate) fn signature(&mut self, id: &Gid, at: &Syn) -> Res<(Vec<Ty>, Ty)> {
        if self.sigs[id].1 == component_result() {
            if !self.busy.insert(id.clone()) || self.current.as_ref() == Some(id) {
                return Err(at.error("E222", format!("recursive definitions: `{id}` makes itself")));
            }
            let form = self.globals[id].form.clone();
            let saved = (std::mem::take(&mut self.scope), self.module.clone(), self.current.clone(), self.in_patch);
            let r = self.function(id, &form);
            (self.scope, self.module, self.current, self.in_patch) = saved;
            self.busy.remove(id);
            r?;
        }
        Ok(self.sigs[id].clone())
    }

    fn function(&mut self, id: &Gid, f: &Syn) -> Res<()> {
        let items = f.list().expect("list");
        self.module = id.module.clone();
        self.current = Some(id.clone());
        self.scope.clear();
        let patch = self.globals[id].kind == GlobalKind::Patch;
        self.in_patch = patch;
        self.calls.entry(id.clone()).or_default();
        self.scope = self.params(&items[2], None)?;
        let params = self.scope.iter().map(|(n, t)| (n.text.clone(), t.clone())).collect();
        let (result, body) = if patch { (Ty::Outputs, &items[3..]) } else { (self.sigs[id].1.clone(), &items[4..]) };
        let mut states = vec![];
        let mut rest = body;
        while let Some(s) = rest.first().filter(|s| s.head().is_some_and(|h| h.text == "state")) {
            let d = self.state(s)?;
            states.push(d);
            rest = &rest[1..];
        }
        let (nexts, last) = self.nexts(rest, f)?;
        let (body, result) = if !patch && result == component_result() {
            let e = self.infer_raw(last, None)?;
            if !matches!(e.ty, Ty::Comp { .. }) {
                let m = "the function has to give a component, `(component ...)`";
                return Err(last.locate(Diagnostic::error("E210", m).types("component", &e.ty)));
            }
            let t = e.ty.clone();
            self.sigs.get_mut(id).expect("collected").1 = t.clone();
            (e, t)
        } else {
            (self.want(last, &result)?, result)
        };
        self.in_patch = false;
        self.current = None;
        let func = Func { params, result, states, nexts, body, span: items[1].span().clone() };
        if patch {
            self.unit.patches.insert(id.clone(), func)
        } else {
            self.unit.fns.insert(id.clone(), func)
        };
        Ok(())
    }

    fn state(&mut self, s: &Syn) -> Res<StateDecl> {
        let items = s.list().expect("list");
        let shape = "expected `(state name Type :init expr :clock :frame :key \"name\")`";
        let (Some(n), Some(t)) = (items.get(1).and_then(Syn::sym), items.get(2)) else { return Err(s.error("E103", shape)) };
        let t = self.ty(t)?;
        let live = match &t {
            Ty::F32 | Ty::F64 | Ty::Bool | Ty::Int => Ty::sig(t.clone()),
            Ty::Sig(..) | Ty::Fam(_) => t.clone(),
            other => return Err(items[2].error("E420", format!("a state cell cannot hold {other}"))),
        };
        if self.scope.iter().any(|x| x.0 == *n) {
            return Err(items[1].error("E202", format!("`{}` is already bound", n.text)));
        }
        let a = split_args(&items[3..])?;
        let (mut init, mut key) = (None, None);
        for (k, ks, v) in &a.kw {
            match *k {
                "init" => init = Some(self.want(v, &live)?),
                "clock" if v.kw() == Some(FRAME) => {}
                "clock" => return Err(v.error("E210", "only the `:frame` clock is supported; other clocks need an explicit adapter")),
                "key" => match &v.node {
                    Node::Str(k) => key = Some(k.clone()),
                    _ => return Err(v.error("E103", "a state key is a string literal")),
                },
                _ => return Err(ks.error("E211", format!("unknown state option `:{k}`"))),
            }
        }
        let Some(init) = init else { return Err(s.error("E420", "a state cell needs exactly one `:init`")) };
        self.scope.push((n.clone(), Ty::State(Box::new(live))));
        Ok(StateDecl { name: n.text.clone(), ty: t, init, key, origin: s.origin.clone() })
    }

    /// Splits `(next ...)` statements from the single final expression.
    fn nexts<'s>(&mut self, body: &'s [Syn], at: &Syn) -> Res<(Vec<Next>, &'s Syn)> {
        let Some((last, stmts)) = body.split_last() else { return Err(at.error("E103", "missing body expression")) };
        let mut out = vec![];
        for s in stmts {
            let Some([h, cell, value]) = s.list().filter(|l| l.len() == 3) else {
                return Err(s.error("E103", "only `(next state value)` may precede the final expression"));
            };
            if h.sym().is_none_or(|n| n.text != "next") {
                return Err(s.error("E103", "only `(next state value)` may precede the final expression"));
            }
            let (i, t) = self.cell(cell)?;
            out.push(Next { state: i, value: self.want(value, &t)?, origin: s.origin.clone() });
        }
        if last.head().is_some_and(|h| h.text == "next" || h.text == "state") {
            return Err(last.error("E103", "a body must end with a value, and `state` comes first"));
        }
        Ok((out, last))
    }

    fn cell(&self, s: &Syn) -> Res<(usize, Ty)> {
        match s.sym().and_then(|n| self.local(n)) {
            Some((i, Ty::State(t))) => Ok((i, *t)),
            _ => Err(s.error("E420", format!("`{}` is not a state cell in scope", s.print()))),
        }
    }

    pub(crate) fn local(&self, n: &Name) -> Option<(usize, Ty)> {
        self.scope.iter().enumerate().rev().find(|(_, x)| x.0 == *n).map(|(i, x)| (i, x.1.clone()))
    }

    pub(crate) fn expr(&self, s: &Syn, kind: Kind, ty: Ty) -> Expr {
        Expr { kind, ty, origin: s.origin.clone() }
    }

    /// Runs `f` with extra bindings in scope.
    pub(crate) fn scoped<T>(&mut self, names: Vec<(Name, Ty)>, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let n = self.scope.len();
        self.scope.extend(names);
        let r = f(self);
        self.scope.truncate(n);
        r
    }
}

/// Whether the result type of a function is the word `component`.
fn gives_component(s: &Syn) -> bool {
    s.sym().is_some_and(|n| n.text == "component")
}

/// Stands for the result until the body is checked. No program can write this type.
fn component_result() -> Ty {
    Ty::Opaque("component".into())
}
