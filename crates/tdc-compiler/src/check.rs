//! Name resolution and bidirectional type checking of expanded modules.
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use tdc_schema::resolve::Fit;
use tdc_schema::schema::{Target, nearest};
use tdc_syntax::diag::{Diagnostic, Res, Span};
use tdc_syntax::expand::{Modules, SPECIAL};
use tdc_syntax::syntax::{Name, Node, Syn};
use tdc_types::types::*;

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
        let all: Vec<(Gid, Global)> = self.globals.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (id, g) in &all {
            self.module = id.module.clone();
            let items = g.form.list().expect("list");
            match g.kind {
                GlobalKind::Fn => {
                    let ps = self.params(&items[2], None)?;
                    let r = self.ty(&items[3])?;
                    self.sigs.insert(id.clone(), (ps.into_iter().map(|p| p.1).collect(), r));
                }
                GlobalKind::Extern => {
                    let e = crate::foreign::parse_extern(self, &g.form)?;
                    self.unit.externs.insert(id.clone(), e);
                }
                _ => {}
            }
        }
        // Bodies are checked in source order so that the first error is the earliest one.
        for m in &self.modules.order.clone() {
            for f in &self.modules.map[m].forms {
                let id = Gid { module: m.clone(), name: f.list().expect("list")[1].sym().expect("checked").clone() };
                match self.globals[&id].kind {
                    GlobalKind::Fn | GlobalKind::Patch => self.function(&id, f)?,
                    GlobalKind::Def => {
                        self.def_type(&id, f)?;
                    }
                    GlobalKind::Type => {
                        self.alias_type(&id, f)?;
                    }
                    GlobalKind::Extern => {}
                }
            }
        }
        self.recursion()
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
        let body = self.want(last, &result)?;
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

    /// Checks `s` against an expected type.
    pub(crate) fn want(&mut self, s: &Syn, t: &Ty) -> Res<Expr> {
        let e = self.infer_raw(s, Some(t))?;
        let e = match t {
            Ty::Ref(w) => {
                let target = self.target;
                self.choose(e, s, &|c| if target.catalog.is_a(c, w) { Fit::Yes } else { Fit::No })?
            }
            _ => self.choose(e, s, &|_| Fit::Yes)?,
        };
        self.coerce(e, t, s)
    }

    /// Like `want`, for contexts that fix the shape of the graph.
    pub(crate) fn want_static(&mut self, s: &Syn, t: &Ty, what: &str) -> Res<Expr> {
        let e = self.infer(s, Some(t))?;
        if !e.ty.is_static() && t.is_static() {
            let code = if *t == Ty::Int { "E221" } else { "E210" };
            return Err(s.locate(Diagnostic::error(code, format!("{what} must be known when the graph is built")).types(t, &e.ty)));
        }
        self.coerce(e, t, s)
    }

    pub(crate) fn coerce(&mut self, mut e: Expr, t: &Ty, s: &Syn) -> Res<Expr> {
        if self.fits(&e.ty, t) {
            if self.undecided(&e.ty, t) {
                let m = "this holds a reference that may mean a component or the operator that it gives";
                return Err(s
                    .error("E210", m)
                    .fix("write `(ref ...)` in the place that uses it, or let the component give a record, such as `{:out x}`", None));
            }
            if let (Ty::Op(c), Ty::Fam(_)) = (&e.ty, t)
                && !self.target.adapters.classes.contains_key(c)
            {
                self.warnings.push(*s.locate(Diagnostic::warning(
                    "W312",
                    format!("the outputs of {c} are not described by the adapter; output 0 is assumed"),
                )));
            }
            // One external operator has one type, whatever its uses expect.
            if !matches!(e.kind, Kind::Builtin("external", ..)) {
                e.ty = t.clone();
            }
            return Ok(e);
        }
        let code = match (&e.ty, t) {
            (Ty::Sig(a, _), b) if **a == *b && matches!(b, Ty::Int | Ty::Bool) => "E221",
            _ => "E210",
        };
        let mut d = Diagnostic::error(code, format!("expected {t}, found {}", e.ty)).types(t, &e.ty);
        if matches!((&e.ty, t), (Ty::Op(_) | Ty::Fam(_), Ty::Ref(_))) {
            d = d.fix("an output and an operator reference are different values", Some(format!("(ref {})", s.print())));
        }
        Err(s.locate(d))
    }

    pub(crate) fn fits(&self, a: &Ty, b: &Ty) -> bool {
        let family = |c: &str| self.target.catalog.classes.get(c).map(|k| k.family.clone());
        match (a, b) {
            _ if a == b => true,
            (Ty::Comp { value, .. }, b) => self.fits(value, b),
            (a, Ty::Sig(t, _)) if a == &**t && !matches!(a, Ty::Sig(..)) => true,
            (Ty::Channel(x), Ty::Sig(y, d)) => x == y && d == FRAME,
            (Ty::Op(c), Ty::Fam(f)) => f == "OP" || family(c).as_deref() == Some(f),
            (Ty::Fam(_), Ty::Fam(f)) => f == "OP",
            (Ty::Texture(..), Ty::Fam(f)) => f == "TOP",
            (Ty::Ref(c), Ty::Ref(w)) => w == "OP" || c == w || self.target.catalog.is_a(c, w),
            (Ty::List(x), Ty::List(y)) => self.fits(x, y),
            (Ty::Vec(n, x), Ty::Vec(m, y)) => n == m && self.fits(x, y),
            (Ty::Rec(x), Ty::Rec(y)) => y.iter().all(|(k, t)| x.get(k).is_some_and(|u| self.fits(u, t))),
            (Ty::Menu(..) | Ty::OpenMenu, Ty::Str) => true,
            _ => false,
        }
    }

    /// Whether a list or record that was made earlier holds references to components for which both meanings fit.
    fn undecided(&self, a: &Ty, b: &Ty) -> bool {
        match (a, b) {
            (Ty::Comp { class, named: true, value }, Ty::Ref(w)) => matches!(&**value, Ty::Ref(_)) && self.target.catalog.is_a(class, w),
            (Ty::List(x), Ty::List(y)) | (Ty::Vec(_, x), Ty::Vec(_, y)) => self.undecided(x, y),
            (Ty::Rec(x), Ty::Rec(y)) => y.iter().any(|(k, t)| x.get(k).is_some_and(|u| self.undecided(u, t))),
            _ => false,
        }
    }

    pub(crate) fn join(&self, a: &Ty, b: &Ty) -> Option<Ty> {
        if self.fits(a, b) {
            return Some(b.clone());
        }
        if self.fits(b, a) {
            return Some(a.clone());
        }
        // Values of different components have only what they give in common.
        let bare = (a.bare(), b.bare());
        if (&bare.0, &bare.1) != (a, b) {
            return self.join(&bare.0, &bare.1);
        }
        let fam = |t: &Ty| match t {
            Ty::Op(c) => self.target.catalog.classes.get(c).map(|k| k.family.clone()),
            Ty::Fam(f) => Some(f.clone()),
            _ => None,
        };
        match (fam(a), fam(b)) {
            (Some(x), Some(y)) => Some(Ty::Fam(if x == y { x } else { "OP".into() })),
            _ => None,
        }
    }

    /// Infers a type. The hint only guides literals and empty collections. A component counts as what its body gives.
    pub(crate) fn infer(&mut self, s: &Syn, hint: Option<&Ty>) -> Res<Expr> {
        let e = self.infer_raw(s, hint)?;
        self.choose(e, s, &|_| Fit::Yes)
    }

    /// Decides what a value that comes from a component means. A wire takes what the body gives. `(ref box)` may name the component or the
    /// operator that it gives: `fit` says which of the two classes the place takes. Components without options always stood for their value.
    pub(crate) fn choose(&mut self, mut e: Expr, s: &Syn, fit: &dyn Fn(&str) -> Fit) -> Res<Expr> {
        let Ty::Comp { class, named, value } = &e.ty else { return Ok(e) };
        if let Ty::Ref(inner) = &**value {
            let rank = |c: &str| match fit(c) {
                Fit::Yes => 2,
                Fit::Open => 1,
                Fit::No => 0,
            };
            let (a, b) = (rank(inner), rank(class));
            if b > a {
                return Ok(self.component_of(e, s));
            }
            if *named && a == b && a > 0 {
                let m = format!("`{}` may mean the component, a {class}, or the {inner} that it gives; both fit here", s.print());
                return Err(s.error("E210", m).fix(
                    "let the component give a record, such as `{:out x}`: then `(ref box)` is the component and `(ref (get box :out))` the operator in it",
                    None,
                ));
            }
        }
        e.ty = e.ty.plain();
        Ok(e)
    }

    /// The component itself instead of what it gives.
    pub(crate) fn component_of(&self, e: Expr, s: &Syn) -> Expr {
        let Ty::Comp { class, .. } = &e.ty else { return e };
        let t = Ty::Ref(class.clone());
        self.expr(s, Kind::Builtin("component", vec![e], vec![]), t)
    }

    /// Like `infer`, but a component stays recognizable. For forms that only pass a value on.
    pub(crate) fn infer_raw(&mut self, s: &Syn, hint: Option<&Ty>) -> Res<Expr> {
        let value = hint.filter(|t| matches!(t, Ty::Comp { .. })).map(|t| t.clone().plain());
        let hint = value.as_ref().or(hint);
        let scalar = hint.map(|t| match t {
            Ty::Sig(t, _) => (**t).clone(),
            t => t.clone(),
        });
        match &s.node {
            Node::Bool(b) => Ok(self.expr(s, Kind::Bool(*b), Ty::Bool)),
            Node::Str(v) => Ok(self.expr(s, Kind::Str(v.clone()), Ty::Str)),
            Node::Kw(k) => Ok(self.expr(s, Kind::Kw(k.clone()), Ty::Kw)),
            Node::Int(i) => match scalar {
                Some(Ty::F32) if (*i as f32) as i128 == *i as i128 => Ok(self.expr(s, Kind::F32(*i as f32), Ty::F32)),
                Some(Ty::F64) if (*i as f64) as i128 == *i as i128 => Ok(self.expr(s, Kind::F64(*i as f64), Ty::F64)),
                Some(t @ (Ty::F32 | Ty::F64)) => Err(s.error("E212", format!("integer {i} is not exactly representable as {t}"))),
                _ => Ok(self.expr(s, Kind::Int(*i), Ty::Int)),
            },
            Node::Dec(d, _) => {
                if scalar == Some(Ty::F64) {
                    return Ok(self.expr(s, Kind::F64(*d), Ty::F64));
                }
                let f = *d as f32;
                if !f.is_finite() || (f == 0.0 && *d != 0.0) {
                    return Err(s.error("E212", format!("{d} is out of range for F32")));
                }
                if f.to_string().parse() != Ok(*d) {
                    self.warnings
                        .push(*s.locate(Diagnostic::warning("W212", format!("the literal is rounded to {f} for F32")).types(d, f)));
                }
                Ok(self.expr(s, Kind::F32(f), Ty::F32))
            }
            Node::Sym(n) => {
                if let Some((i, t)) = self.local(n) {
                    if matches!(t, Ty::State(_)) {
                        return Err(s.error("E420", format!("read state `{}` with `(prev {})`", n.text, n.text)));
                    }
                    return Ok(self.expr(s, Kind::Local(i), t));
                }
                let Some(id) = self.global(n) else { return Err(self.unknown(s, n)) };
                let g = self.globals[&id].clone();
                match g.kind {
                    GlobalKind::Def => {
                        let t = self.def_type(&id, &g.form)?;
                        self.note_call(&id, s);
                        Ok(self.expr(s, Kind::Global(id), t))
                    }
                    GlobalKind::Fn => {
                        self.note_call(&id, s);
                        let (a, r) = self.sigs[&id].clone();
                        Ok(self.expr(s, Kind::FnRef(id), Ty::Fn(a, Box::new(r))))
                    }
                    k => Err(s.error("E210", format!("`{}` is a {k:?}, not a value", n.text))),
                }
            }
            Node::Record(v) => {
                let want = if let Some(Ty::Rec(r)) = hint { Some(r) } else { None };
                let mut out = vec![];
                let mut t = BTreeMap::new();
                for (k, _, x) in v {
                    let e = match want.and_then(|r| r.get(k)) {
                        // A sibling that is a component suggests a value, it does not demand one.
                        Some(w @ Ty::Comp { .. }) => self.infer_raw(x, Some(w))?,
                        Some(w) => self.want(x, w)?,
                        None => self.infer_raw(x, None)?,
                    };
                    t.insert(k.clone(), e.ty.clone());
                    out.push((k.clone(), e));
                }
                Ok(self.expr(s, Kind::Record(out), Ty::Rec(t)))
            }
            Node::Vector(v) => self.sequence(s, v, hint),
            Node::List(v) => self.form(s, v, hint),
        }
    }

    fn sequence(&mut self, s: &Syn, v: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let (item, size) = match hint {
            Some(Ty::List(t)) => (Some((**t).clone()), None),
            Some(Ty::Vec(n, t)) => (Some((**t).clone()), Some(*n)),
            _ => (None, None),
        };
        if let Some(n) = size
            && n as usize != v.len()
        {
            return Err(s.error("E210", format!("expected {n} components, found {}", v.len())));
        }
        let mut out = vec![];
        let mut t: Option<Ty> = None;
        for x in v {
            let e = match &item {
                // The place decides what a reference to a component means.
                Some(w @ Ty::Ref(_)) => self.want(x, w)?,
                _ => self.infer_raw(x, item.as_ref().or(t.as_ref()))?,
            };
            t = Some(match &t {
                None => e.ty.clone(),
                Some(u) => self
                    .join(u, &e.ty)
                    .ok_or_else(|| x.locate(Diagnostic::error("E210", "collection items have different types").types(u, &e.ty)))?,
            });
            out.push(e);
        }
        let Some(t) = t.or(item) else { return Err(s.error("E210", "the item type of an empty collection is unknown here")) };
        let ty = if let Some(n) = size { Ty::Vec(n, Box::new(t)) } else { Ty::List(Box::new(t)) };
        Ok(self.expr(s, Kind::List(out), ty))
    }

    fn unknown(&self, s: &Syn, n: &Name) -> Box<Diagnostic> {
        let mut names: Vec<&str> = self.scope.iter().map(|x| x.0.text.as_str()).collect();
        names.extend(self.globals.keys().filter(|g| g.module == self.module).map(|g| g.name.text.as_str()));
        names.extend(crate::builtins::NAMES.iter().copied());
        names.extend(SPECIAL);
        let d = Diagnostic::error("E201", format!("unknown name `{}`", n.text));
        s.locate(match nearest(&n.text, names.into_iter()) {
            Some(x) => d.fix(format!("did you mean `{x}`?"), Some(x.clone())),
            None => d,
        })
    }

    /// Runs `f` with extra bindings in scope.
    pub(crate) fn scoped<T>(&mut self, names: Vec<(Name, Ty)>, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let n = self.scope.len();
        self.scope.extend(names);
        let r = f(self);
        self.scope.truncate(n);
        r
    }

    fn form(&mut self, s: &Syn, items: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let Some(h) = items.first() else { return Err(s.error("E103", "empty form")) };
        let Some(n) = h.sym() else { return Err(h.error("E103", "a call starts with a name")) };
        if let Some((i, t)) = self.local(n) {
            let Ty::Fn(ps, r) = t.clone() else { return Err(h.error("E210", format!("`{}` has type {t} and cannot be called", n.text))) };
            let args = self.call_args(s, &items[1..], &ps, &n.text)?;
            let f = self.expr(h, Kind::Local(i), t);
            return Ok(self.expr(s, Kind::Apply(Box::new(f), args), *r));
        }
        if let Some(id) = self.global(n) {
            self.note_call(&id, h);
            return match self.globals[&id].kind {
                GlobalKind::Fn => {
                    let (ps, r) = self.sigs[&id].clone();
                    let args = self.call_args(s, &items[1..], &ps, &n.text)?;
                    Ok(self.expr(s, Kind::Call(id, args), r))
                }
                GlobalKind::Extern => crate::foreign::check_call(self, s, &id, &items[1..]),
                k => Err(h.error("E210", format!("`{}` is a {k:?} and cannot be called", n.text))),
            };
        }
        if let Some(c) = n.text.strip_prefix("td/") {
            return self.operator(s, c, &items[1..]);
        }
        match n.text.as_str() {
            "let" => self.let_form(s, items, hint),
            "rec" => self.rec_form(s, items, hint),
            "if" => {
                let [_, c, a, b] = items else { return Err(s.error("E211", "expected `(if condition then else)`")) };
                let c = self.want_static(c, &Ty::Bool, "an `if` condition (use `select` for signals)")?;
                let x = self.infer_raw(a, hint)?;
                let y = self.infer_raw(b, hint.or(Some(&x.ty)))?;
                let t = self
                    .join(&x.ty, &y.ty)
                    .ok_or_else(|| b.locate(Diagnostic::error("E210", "branches have different types").types(&x.ty, &y.ty)))?;
                let (x, y) = (self.coerce(x, &t, a)?, self.coerce(y, &t, b)?);
                Ok(self.expr(s, Kind::If(Box::new(c), Box::new(x), Box::new(y)), t))
            }
            "for" => {
                let [_, b, body] = items else { return Err(s.error("E103", "expected `(for [x xs :key k] body)`")) };
                let Some([x, xs, rest @ ..]) = b.vector() else { return Err(b.error("E103", "expected `[x xs :key k]`")) };
                let list = self.static_list(xs, "a loop collection")?;
                let Ty::List(item) = list.ty.clone() else { unreachable!("static_list returns lists") };
                let name = x.sym().ok_or_else(|| x.error("E103", "loop binder must be a symbol"))?.clone();
                let key = match rest {
                    [k, key] if k.kw() == Some("key") => key,
                    _ => return Err(b.error("E103", "a `for` needs an explicit `:key`")),
                };
                let (key, body) = self.scoped(vec![(name, (*item).clone())], |c| {
                    let k = c.infer(key, None)?;
                    if !matches!(k.ty, Ty::Int | Ty::Str | Ty::Kw) {
                        return Err(key.locate(
                            Diagnostic::error(if k.ty.is_static() { "E210" } else { "E221" }, "a key is a static Int, Str or Keyword")
                                .types("Int, Str or Keyword", &k.ty),
                        ));
                    }
                    Ok((k, c.infer_raw(body, if let Some(Ty::List(t)) = hint { Some(&**t) } else { None })?))
                })?;
                let t = Ty::List(Box::new(body.ty.clone()));
                Ok(self.expr(s, Kind::For { xs: Box::new(list), key: Box::new(key), body: Box::new(body) }, t))
            }
            "outputs" => {
                if hint != Some(&Ty::Outputs) || !self.in_patch {
                    return Err(s.error("E103", "`outputs` is the final form of a `defpatch`"));
                }
                let a = split_args(&items[1..])?;
                if !a.pos.is_empty() || a.kw.is_empty() {
                    return Err(s.error("E103", "expected `(outputs :name expr ...)`"));
                }
                let v = a.kw.iter().map(|(k, _, v)| Ok((k.to_string(), self.infer(v, None)?))).collect::<Res<_>>()?;
                Ok(self.expr(s, Kind::Outputs(v), Ty::Outputs))
            }
            "get" => {
                let [_, r, k] = items else { return Err(s.error("E211", "expected `(get record :field)`")) };
                let e = self.infer(r, None)?;
                let (Ty::Rec(f), Some(k)) = (&e.ty, k.kw()) else {
                    return Err(r.error("E210", format!("`get` needs a record and a field name, found {}", e.ty)));
                };
                let Some(t) = f.get(k).cloned() else {
                    let d = Diagnostic::error("E201", format!("record has no field `:{k}`")).types(&e.ty, k);
                    return Err(items[2].locate(match nearest(k, f.keys().map(String::as_str)) {
                        Some(x) => d.fix(format!("did you mean `:{x}`?"), Some(format!(":{x}"))),
                        None => d,
                    }));
                };
                Ok(self.expr(s, Kind::Get(Box::new(e), k.into()), t))
            }
            "fn" => Err(s.error("E103", "a function literal may only be passed to map, filter, fold or sort-by")),
            "prev" => {
                let [_, c] = items else { return Err(s.error("E211", "expected `(prev state)`")) };
                let (i, t) = self.cell(c)?;
                Ok(self.expr(s, Kind::Prev(i), t))
            }
            "iterate" => self.iterate(s, items),
            "clone" => {
                let [_, k, e] = items else { return Err(s.error("E211", "expected `(clone key expr)`")) };
                let k = self.want_static(k, &Ty::Str, "a clone key")?;
                let e = self.infer_raw(e, hint)?;
                let t = e.ty.clone();
                Ok(self.expr(s, Kind::Clone(Box::new(k), Box::new(e)), t))
            }
            "component" => self.component(s, hint),
            "asset" => match items {
                [_, p] if matches!(p.node, Node::Str(_)) => Ok(self.expr(
                    s,
                    Kind::Str(if let Node::Str(p) = &p.node { p.clone() } else { String::new() }),
                    Ty::Resource("file".into()),
                )),
                _ => Err(s.error("E103", "expected `(asset \"relative/path\")`")),
            },
            "td-expr" | "py-expr" => crate::foreign::check_driver(self, s, items),
            "state" | "next" => Err(s.error("E103", format!("`{}` is not allowed here", n.text))),
            _ => match crate::builtins::NAMES.iter().find(|b| **b == n.text) {
                Some(b) => crate::builtins::check(self, s, b, &items[1..], hint),
                None => Err(self.unknown(h, n)),
            },
        }
    }

    /// A collection whose membership is known at build time. Items may be dynamic.
    pub(crate) fn static_list(&mut self, s: &Syn, what: &str) -> Res<Expr> {
        let e = self.infer(s, None)?;
        match &e.ty {
            Ty::List(_) => Ok(e),
            Ty::Vec(_, t) => {
                let t = Ty::List(t.clone());
                Ok(Expr { ty: t, ..e })
            }
            t => Err(s.locate(
                Diagnostic::error(if t.is_static() { "E210" } else { "E221" }, format!("{what} must be a finite static collection"))
                    .types("(List T)", t),
            )),
        }
    }

    pub(crate) fn call_args(&mut self, s: &Syn, args: &[Syn], ps: &[Ty], name: &str) -> Res<Vec<Expr>> {
        if let Some(k) = args.iter().find(|a| a.kw().is_some())
            && args.len() != ps.len()
        {
            return Err(k.error("E211", format!("`{name}` takes positional arguments only")));
        }
        if args.len() != ps.len() {
            return Err(s.locate(
                Diagnostic::error("E211", format!("`{name}` takes {} arguments, found {}", ps.len(), args.len()))
                    .types(ps.len(), args.len()),
            ));
        }
        args.iter().zip(ps).map(|(a, t)| self.want(a, t)).collect()
    }

    /// Function-valued argument: a `defn` name or a `(fn [x] body)` literal.
    pub(crate) fn callback(&mut self, s: &Syn, params: &[Ty], hint: Option<&Ty>) -> Res<Expr> {
        if s.head().is_some_and(|h| h.text == "fn" && self.local(h).is_none()) {
            let Some([_, ps, body]) = s.list() else { return Err(s.error("E103", "expected `(fn [x] body)`")) };
            let ps = self.params(ps, Some(params))?;
            if ps.len() != params.len() {
                return Err(s.error("E211", format!("expected a function of {} arguments", params.len())));
            }
            for ((_, t), w) in ps.iter().zip(params) {
                if !self.fits(w, t) {
                    return Err(s.locate(Diagnostic::error("E210", "function parameter has the wrong type").types(w, t)));
                }
            }
            let at = self.scope.len();
            let body = self.scoped(ps, |c| c.infer_raw(body, hint))?;
            let t = Ty::Fn(params.to_vec(), Box::new(body.ty.clone()));
            return Ok(self.expr(s, Kind::Lambda(at, Rc::new(body)), t));
        }
        let e = self.infer(s, None)?;
        match &e.ty {
            Ty::Fn(ps, _) if ps.len() == params.len() && params.iter().zip(ps).all(|(a, p)| self.fits(a, p)) => Ok(e),
            t => Err(s.locate(
                Diagnostic::error("E210", "expected a function").types(Ty::Fn(params.to_vec(), Box::new(Ty::Opaque("any".into()))), t),
            )),
        }
    }

    fn let_form(&mut self, s: &Syn, items: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let bs = items.get(1).and_then(Syn::vector).ok_or_else(|| s.error("E103", "`let` needs a binding vector"))?;
        let depth = self.scope.len();
        let mut out = vec![];
        let r = (|| {
            for b in bs.chunks(2) {
                let n = b[0].sym().ok_or_else(|| b[0].error("E103", "a binder must be a symbol"))?;
                if self.scope[depth..].iter().any(|x| x.0 == *n) {
                    return Err(b[0].error("E202", format!("`{}` is bound twice in one `let`", n.text)));
                }
                let e = self.infer_raw(&b[1], None)?;
                self.scope.push((n.clone(), e.ty.clone()));
                out.push((n.text.clone(), e));
            }
            let (nexts, last) = self.nexts(&items[2..], s)?;
            let body = self.infer_raw(last, hint)?;
            Ok((nexts, body))
        })();
        self.scope.truncate(depth);
        let (nexts, body) = r?;
        let t = body.ty.clone();
        Ok(self.expr(s, Kind::Let(out, nexts, Box::new(body)), t))
    }

    fn rec_form(&mut self, s: &Syn, items: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let [_, bs, body] = items else { return Err(s.error("E103", "expected `(rec [[a TOP] expr ...] body)`")) };
        let bs = bs.vector().ok_or_else(|| bs.error("E103", "`rec` needs a binding vector"))?;
        let names = bs.chunks(2).map(|b| {
            let p = self.params(&b[0].with(Node::Vector(vec![b[0].clone()])), None)?;
            if !matches!(p[0].1, Ty::Fam(_)) {
                return Err(b[0].error("E210", "`rec` binds native outputs; annotate each name with a family"));
            }
            Ok(p[0].clone())
        });
        let names = names.collect::<Res<Vec<_>>>()?;
        if let Some(i) = (1..names.len()).find(|i| names[..*i].iter().any(|n| n.0 == names[*i].0)) {
            return Err(bs[2 * i].error("E202", format!("`{}` is bound twice", names[i].0.text)));
        }
        self.scoped(names.clone(), |c| {
            let mut out = vec![];
            for (b, (n, t)) in bs.chunks(2).zip(&names) {
                out.push((n.text.clone(), c.want(&b[1], t)?));
            }
            let body = c.infer_raw(body, hint)?;
            let t = body.ty.clone();
            Ok(c.expr(s, Kind::Letrec(out, Box::new(body)), t))
        })
    }

    fn iterate(&mut self, s: &Syn, items: &[Syn]) -> Res<Expr> {
        let shape = "expected `(iterate [x init ...] :max N :while cond body)`";
        let (Some(bs), Some((body, opts))) = (items.get(1).and_then(Syn::vector), items.get(2..).and_then(|r| r.split_last())) else {
            return Err(s.error("E103", shape));
        };
        let mut init = vec![];
        let mut names = vec![];
        for b in bs.chunks(2) {
            let n = b[0].sym().ok_or_else(|| b[0].error("E103", "a binder must be a symbol"))?;
            let e = self.infer(&b[1], None)?;
            let t = match &e.ty {
                t @ Ty::Sig(..) => t.clone(),
                t if t.numeric() || *t == Ty::Bool => Ty::sig(t.clone()),
                t => return Err(b[1].error("E451", format!("an in-tick loop carries scalar signals, found {t}"))),
            };
            names.push((n.clone(), t.clone()));
            init.push((n.text.clone(), self.coerce(e, &t, &b[1])?));
        }
        let (mut max, mut cond) = (None, None);
        for o in opts.chunks(2) {
            match (o[0].kw(), o.get(1)) {
                (Some("max"), Some(v)) => match v.node {
                    Node::Int(n) if (1..=4096).contains(&n) => max = Some(n as u32),
                    _ => return Err(v.error("E451", "`:max` is a literal between 1 and 4096")),
                },
                (Some("while"), Some(v)) => cond = Some(v),
                _ => return Err(o[0].error("E103", shape)),
            }
        }
        let Some(max) = max else {
            return Err(s.locate(
                Diagnostic::error("E451", "an in-tick loop needs a proven bound")
                    .fix("add `:max N`", None)
                    .fix("use a static `for`, or carry state between frames with `state`", None),
            ));
        };
        let types: Vec<Ty> = names.iter().map(|n| n.1.clone()).collect();
        let labels: Vec<String> = names.iter().map(|n| n.0.text.clone()).collect();
        let bodies: Vec<&Syn> = match body.vector() {
            Some(v) => v.iter().collect(),
            None => vec![body],
        };
        if bodies.len() != types.len() {
            return Err(body.error("E211", format!("the loop carries {} values, its body yields {}", types.len(), bodies.len())));
        }
        let (cond, next) = self.scoped(names, |c| {
            let cond = cond.map(|x| c.want(x, &Ty::sig(Ty::Bool))).transpose()?;
            Ok((cond.map(Box::new), bodies.iter().zip(&types).map(|(b, t)| c.want(b, t)).collect::<Res<Vec<_>>>()?))
        })?;
        let t = if types.len() == 1 { types[0].clone() } else { Ty::Rec(labels.into_iter().zip(types).collect()) };
        Ok(self.expr(s, Kind::Iterate { init, max, cond, next }, t))
    }
}
