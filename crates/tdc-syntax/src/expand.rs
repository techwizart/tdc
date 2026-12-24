//! Module loading and hygienic `syntax-rules` expansion.
//!
//! Each expansion adds a fresh mark to every symbol its template introduces. A marked symbol is
//! bound only by a binder with the same marks; otherwise it refers to the top level of the module
//! that defines the macro. Macros are defined at module top level only.
use crate::diag::{Diagnostic, Res, Span};
use crate::syntax::{ComponentForm, Cst, Mark, Name, Node, Origin, Syn};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

/// Configurable limits. Reaching one is an error; nothing is silently truncated.
#[derive(Clone, Debug)]
pub struct Budget {
    pub depth: usize,
    pub nodes: usize,
    pub steps: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Budget { depth: 128, nodes: 100_000, steps: 1_000_000 }
    }
}

/// Resolves module names to source text from fixed local roots.
pub trait Sources {
    fn module(&self, name: &str) -> Option<(String, String)>;
}

impl Sources for BTreeMap<String, String> {
    fn module(&self, name: &str) -> Option<(String, String)> {
        self.get(name).map(|t| (format!("{name}.tdl"), t.clone()))
    }
}

#[derive(Clone, Debug)]
struct Macro {
    module: String,
    literals: Vec<Name>,
    rules: Vec<(Syn, Syn)>,
}

#[derive(Clone, Debug)]
pub struct Module {
    pub name: String,
    pub file: String,
    pub text: Rc<str>,
    pub uses: BTreeMap<String, String>,
    /// Fully expanded top-level definitions, in source order.
    pub forms: Vec<Syn>,
    macros: BTreeMap<Name, Rc<Macro>>,
    defined: BTreeSet<Name>,
}

/// Modules in dependency order, the root module last.
#[derive(Clone, Debug, Default)]
pub struct Modules {
    pub order: Vec<String>,
    pub map: BTreeMap<String, Module>,
    /// Number of macro expansions performed.
    pub expansions: u32,
}

pub const SPECIAL: &[&str] = &[
    "let",
    "->",
    "if",
    "for",
    "outputs",
    "get",
    "fn",
    "state",
    "next",
    "prev",
    "rec",
    "iterate",
    "clone",
    "component",
    "module",
    "use",
    "def",
    "defn",
    "defpatch",
    "deftype",
    "extern",
    "define-syntax",
    "begin",
    "td-expr",
    "py-expr",
    "asset",
];

enum Bound {
    One(Syn),
    Many(Vec<BTreeMap<Name, Bound>>),
}

struct Expander<'a> {
    done: &'a mut Modules,
    budget: &'a Budget,
    nodes: usize,
    module: String,
    uses: BTreeMap<String, String>,
    macros: BTreeMap<Name, Rc<Macro>>,
    defined: BTreeSet<Name>,
}

type Env = Vec<Name>;

pub fn load(root_file: &str, text: &str, sources: &dyn Sources, budget: &Budget) -> Res<Modules> {
    let mut done = Modules::default();
    let mut nodes = 0;
    load_one(root_file, text, sources, budget, &mut done, &mut vec![], &mut nodes)?;
    Ok(done)
}

fn load_one(
    file: &str,
    text: &str,
    sources: &dyn Sources,
    budget: &Budget,
    done: &mut Modules,
    open: &mut Vec<String>,
    nodes: &mut usize,
) -> Res<String> {
    let cst = Cst::parse(file, text)?;
    let Some(first) = cst.forms.first() else {
        return Err(Diagnostic::error("E103", "file is empty; expected `(module name)`").at(&Span::new(file, 0, 0)));
    };
    let name = match first.list() {
        Some([h, n]) if h.sym().is_some_and(|s| s.text == "module") && n.sym().is_some() => n.sym().expect("checked").text.clone(),
        _ => return Err(first.error("E103", "the first form must be `(module name)`")),
    };
    open.push(name.clone());
    let mut uses = BTreeMap::new();
    let mut body = vec![];
    for f in &cst.forms[1..] {
        match f.head().map(|h| h.text.as_str()) {
            Some("module") => return Err(f.error("E103", "a file contains exactly one module")),
            Some("use") => {
                let Some([_, target, kw, alias]) = f.list() else { return Err(f.error("E103", "expected `(use name :as alias)`")) };
                let (Some(t), Some("as"), Some(a)) = (target.sym(), kw.kw(), alias.sym()) else {
                    return Err(f.error("E103", "expected `(use name :as alias)`"));
                };
                if a.text == "td" || a.text.contains('/') || uses.contains_key(&a.text) {
                    return Err(alias.error("E202", format!("alias `{}` is reserved or already used", a.text)));
                }
                if open.contains(&t.text) {
                    return Err(f.error("E104", format!("cyclic module import: {} -> {}", open.join(" -> "), t.text)));
                }
                if !done.map.contains_key(&t.text) {
                    let Some((path, src)) = sources.module(&t.text) else {
                        return Err(target.error("E104", format!("module `{}` was not found in the configured roots", t.text)));
                    };
                    let got = load_one(&path, &src, sources, budget, done, open, nodes)?;
                    if got != t.text {
                        return Err(target.error("E104", format!("file {path} declares module `{got}`, expected `{}`", t.text)));
                    }
                }
                uses.insert(a.text.clone(), t.text.clone());
            }
            _ => body.push(f.clone()),
        }
    }
    let mut x = Expander { done, budget, nodes: *nodes, module: name.clone(), uses, macros: BTreeMap::new(), defined: BTreeSet::new() };
    for f in body.iter().filter(|f| f.head().is_some_and(|h| h.text == "define-syntax")) {
        x.define_syntax(f)?;
    }
    for f in &body {
        x.note_definition(f)?;
    }
    let mut forms = vec![];
    for f in body.iter().filter(|f| f.head().is_none_or(|h| h.text != "define-syntax")) {
        x.top(f, 0, &mut forms)?;
    }
    *nodes = x.nodes;
    let module =
        Module { name: name.clone(), file: file.into(), text: cst.text.clone(), uses: x.uses, forms, macros: x.macros, defined: x.defined };
    done.map.insert(name.clone(), module);
    done.order.push(name.clone());
    open.pop();
    Ok(name)
}

fn binders(items: &[Syn]) -> impl Iterator<Item = &Name> {
    items.iter().filter_map(|p| p.sym().or_else(|| p.vector()?.first()?.sym()))
}

impl Expander<'_> {
    fn note_definition(&mut self, f: &Syn) -> Res<()> {
        if let Some([h, n, ..]) = f.list()
            && let (Some(h), Some(name)) = (h.sym(), n.sym())
            && matches!(h.text.as_str(), "def" | "defn" | "defpatch" | "deftype" | "extern" | "define-syntax")
        {
            if name.text.contains('/') || SPECIAL.contains(&name.text.as_str()) {
                return Err(n.error("E202", format!("`{}` is reserved", name.text)));
            }
            if !self.defined.insert(name.clone()) {
                return Err(n.error("E202", format!("`{}` is defined twice in this module", name.text)));
            }
        }
        Ok(())
    }

    fn define_syntax(&mut self, f: &Syn) -> Res<()> {
        let shape = "expected `(define-syntax name (syntax-rules (literal ...) (pattern template) ...))`";
        let Some([_, name, rules]) = f.list() else { return Err(f.error("E123", shape)) };
        let (Some(name), Some([sr, lits, rules @ ..])) = (name.sym(), rules.list()) else { return Err(f.error("E123", shape)) };
        if sr.sym().is_none_or(|s| s.text != "syntax-rules") {
            return Err(sr.error("E123", "only `syntax-rules` transformers are supported; procedural macros are not available"));
        }
        let Some(lits) = lits.list() else { return Err(lits.error("E123", shape)) };
        let literals: Vec<Name> =
            lits.iter().map(|l| l.sym().cloned().ok_or_else(|| l.error("E123", "literals must be symbols"))).collect::<Res<_>>()?;
        let mut out = vec![];
        for r in rules {
            let Some([p, t]) = r.list() else { return Err(r.error("E123", "each rule is `(pattern template)`")) };
            if p.list().is_none_or(|l| l.first().is_none_or(|h| h.sym().is_none())) {
                return Err(p.error("E123", "a pattern is a list that starts with the macro name or `_`"));
            }
            let mut vars = BTreeMap::new();
            pattern_vars(p, &literals, 0, &mut vars, true)?;
            check_template(t, &vars, 0, true)?;
            out.push((p.clone(), t.clone()));
        }
        self.macros.insert(name.clone(), Rc::new(Macro { module: self.module.clone(), literals, rules: out }));
        Ok(())
    }

    /// Finds a macro unless the head is shadowed by a local binder.
    fn lookup(&self, n: &Name, env: &Env) -> Option<Rc<Macro>> {
        if env.contains(n) {
            return None;
        }
        for k in (1..=n.marks.len()).rev() {
            let key = Name { text: n.text.clone(), marks: n.marks[..k].to_vec() };
            if let Some(m) = self.macros.get(&key) {
                return Some(m.clone());
            }
        }
        let home = n.marks.first().map_or(&self.module, |m| &m.module);
        let (uses, macros) = if *home == self.module {
            (&self.uses, &self.macros)
        } else {
            let m = self.done.map.get(home)?;
            (&m.uses, &m.macros)
        };
        match n.text.split_once('/') {
            Some((alias, rest)) if !rest.is_empty() => self.done.map.get(uses.get(alias)?)?.macros.get(&Name::plain(rest)).cloned(),
            _ => macros.get(&Name::plain(&n.text)).cloned(),
        }
    }

    /// Top-level binding a free symbol denotes, used to compare literals.
    fn denotes(&self, n: &Name) -> (String, String) {
        let home = n.marks.first().map_or(&self.module, |m| &m.module);
        let defined = if *home == self.module { Some(&self.defined) } else { self.done.map.get(home).map(|m| &m.defined) };
        if defined.is_some_and(|d| d.contains(&Name::plain(&n.text))) {
            (home.clone(), n.text.clone())
        } else {
            (String::new(), n.text.clone())
        }
    }

    fn count(&mut self, s: &Syn) -> Res<()> {
        self.nodes += 1;
        if self.nodes > self.budget.nodes {
            return Err(s.error("E121", format!("expansion exceeds the budget of {} nodes", self.budget.nodes)));
        }
        Ok(())
    }

    fn apply(&mut self, m: &Macro, f: &Syn, env: &Env, depth: usize) -> Res<Syn> {
        if depth >= self.budget.depth {
            return Err(f.error("E121", format!("macro expansion is deeper than {}", self.budget.depth)));
        }
        let args = f.list().expect("macro uses are lists");
        for (p, t) in &m.rules {
            let pats = &p.list().expect("validated")[1..];
            let mut b = BTreeMap::new();
            if self.match_seq(m, pats, &args[1..], env, &mut b) {
                self.done.expansions += 1;
                let id = self.done.expansions;
                let mark = Mark { id, module: m.module.clone() };
                let limit = self.budget.nodes;
                let mut counts = HashMap::new();
                let mut first =
                    Fill { mark: &mark, use_site: f, counts: &mut counts, copies: None, paths: HashMap::new(), nodes: self.nodes, limit };
                fill(t, &b, &mut first, false)?;
                let before = std::mem::replace(&mut self.nodes, first.nodes);
                let mut copies = HashMap::new();
                let out = fill(
                    t,
                    &b,
                    &mut Fill {
                        mark: &mark,
                        use_site: f,
                        counts: &mut copies,
                        copies: Some(&counts),
                        paths: HashMap::new(),
                        nodes: before,
                        limit,
                    },
                    false,
                )?;
                return Ok(out);
            }
        }
        let expected: Vec<String> = m.rules.iter().map(|r| r.0.print()).collect();
        Err(Diagnostic::error("E123", "no macro rule matches this use").types(expected.join(" | "), f.print())).map_err(|d| f.locate(d))
    }

    fn match_seq(&self, m: &Macro, pats: &[Syn], args: &[Syn], env: &Env, b: &mut BTreeMap<Name, Bound>) -> bool {
        let Some(i) = pats.iter().position(is_ellipsis) else {
            return pats.len() == args.len() && pats.iter().zip(args).all(|(p, a)| self.matches(m, p, a, env, b));
        };
        let (before, item, after) = (&pats[..i - 1], &pats[i - 1], &pats[i + 1..]);
        if args.len() < before.len() + after.len() {
            return false;
        }
        let tail = args.len() - after.len();
        let mut many = vec![];
        for a in &args[before.len()..tail] {
            let mut one = BTreeMap::new();
            if !self.matches(m, item, a, env, &mut one) {
                return false;
            }
            many.push(one);
        }
        let mut vars = BTreeMap::new();
        if pattern_vars(item, &m.literals, 0, &mut vars, false).is_err() {
            return false;
        }
        // One entry per repetition variable; iterations are stored once under each name.
        let ok = before.iter().zip(args).all(|(p, a)| self.matches(m, p, a, env, b))
            && after.iter().zip(&args[tail..]).all(|(p, a)| self.matches(m, p, a, env, b));
        for v in vars.keys() {
            let column = many.iter_mut().map(|it| it.remove(v).map(|x| BTreeMap::from([(v.clone(), x)])).unwrap_or_default()).collect();
            b.insert(v.clone(), Bound::Many(column));
        }
        ok
    }

    fn matches(&self, m: &Macro, p: &Syn, a: &Syn, env: &Env, b: &mut BTreeMap<Name, Bound>) -> bool {
        match &p.node {
            Node::Sym(n) if n.text == "_" => true,
            Node::Sym(n) if m.literals.contains(n) => a.sym().is_some_and(|x| {
                let home = Name {
                    text: n.text.clone(),
                    marks: if n.marks.is_empty() { vec![Mark { id: 0, module: m.module.clone() }] } else { n.marks.clone() },
                };
                !env.contains(x) && self.denotes(x) == self.denotes(&home)
            }),
            Node::Sym(n) => {
                b.insert(n.clone(), Bound::One(a.clone()));
                true
            }
            Node::List(ps) => a.list().is_some_and(|xs| self.match_seq(m, ps, xs, env, b)),
            Node::Vector(ps) => a.vector().is_some_and(|xs| self.match_seq(m, ps, xs, env, b)),
            other => *other == a.node,
        }
    }

    fn top(&mut self, f: &Syn, depth: usize, out: &mut Vec<Syn>) -> Res<()> {
        let env = vec![];
        self.count(f)?;
        let Some(h) = f.head().cloned() else { return Err(f.error("E103", "expected a top-level definition")) };
        if let Some(m) = self.lookup(&h, &env) {
            let g = self.apply(&m, f, &env, depth)?;
            for d in if g.head().is_some_and(|h| h.text == "begin") { &g.list().expect("list")[1..] } else { std::slice::from_ref(&g) } {
                self.note_definition(d)?;
                self.top(d, depth + 1, out)?;
            }
            return Ok(());
        }
        let items = f.list().expect("has a head");
        match h.text.as_str() {
            "define-syntax" => return self.define_syntax(f),
            "begin" => {
                for d in &items[1..] {
                    self.note_definition(d)?;
                    self.top(d, depth, out)?;
                }
                return Ok(());
            }
            "defn" | "defpatch" => {
                let Some(params) = items.get(2).and_then(Syn::vector) else {
                    return Err(f.error("E103", format!("expected `({} name [[arg Type] ...] ... body)`", h.text)));
                };
                let mut env: Env = binders(params).cloned().collect();
                let skip = if h.text == "defn" { 4 } else { 3 };
                if items.len() <= skip {
                    return Err(f.error("E103", format!("`{}` has no body", h.text)));
                }
                let mut v = items[..skip].to_vec();
                for b in &items[skip..] {
                    if b.head().is_some_and(|h| h.text == "state")
                        && let Some(s) = b.list().and_then(|l| l.get(1)).and_then(Syn::sym)
                    {
                        v.push(self.children(b, 2, &env, depth)?);
                        env.push(s.clone());
                    } else {
                        v.push(self.expr(b, &env, depth)?);
                    }
                }
                out.push(f.with(Node::List(v)));
            }
            "def" | "extern" => out.push(self.children(f, 2, &env, depth)?),
            "deftype" => out.push(f.clone()),
            other => return Err(f.error("E103", format!("`{other}` is not a top-level form"))),
        }
        Ok(())
    }

    fn children(&mut self, f: &Syn, skip: usize, env: &Env, depth: usize) -> Res<Syn> {
        let items = f.list().expect("caller passes lists");
        let v = items
            .iter()
            .enumerate()
            .map(|(i, x)| if i < skip { Ok(x.clone()) } else { self.expr(x, env, depth) })
            .collect::<Res<Vec<_>>>()?;
        Ok(f.with(Node::List(v)))
    }

    /// Expands name/value pairs. Returns them with the names that the body sees.
    fn bindings(&mut self, s: &Syn, head: &str, env: &Env, depth: usize) -> Res<(Syn, Env)> {
        // `(name value)` in binder position groups a pair, so macros can repeat bindings.
        let mut flat = vec![];
        for b in s.vector().expect("the caller passes a vector") {
            match b.list() {
                Some(pair) if flat.len() % 2 == 0 && pair.len() == 2 => flat.extend(pair.iter().cloned()),
                _ => flat.push(b.clone()),
            }
        }
        if flat.len() % 2 != 0 {
            return Err(s.error("E103", "bindings are name/value pairs"));
        }
        let mut inner = env.clone();
        if head == "rec" {
            inner.extend(binders(&flat.iter().step_by(2).cloned().collect::<Vec<_>>()).cloned());
        }
        let mut v = vec![];
        for b in flat.chunks(2) {
            let scope = if head == "iterate" { env } else { &inner };
            let e = self.expr(&b[1], &scope.clone(), depth)?;
            v.extend([b[0].clone(), e]);
            inner.extend(binders(&b[..1]).cloned());
        }
        Ok((s.with(Node::Vector(v)), inner))
    }

    fn expr(&mut self, s: &Syn, env: &Env, depth: usize) -> Res<Syn> {
        self.count(s)?;
        let items = match &s.node {
            Node::Vector(v) => return Ok(s.with(Node::Vector(v.iter().map(|x| self.expr(x, env, depth)).collect::<Res<_>>()?))),
            Node::Record(v) => {
                let v = v.iter().map(|(k, sp, x)| Ok((k.clone(), sp.clone(), self.expr(x, env, depth)?))).collect::<Res<_>>()?;
                return Ok(s.with(Node::Record(v)));
            }
            Node::List(v) => v,
            _ => return Ok(s.clone()),
        };
        let Some(h) = s.head().cloned() else { return self.children(s, 0, env, depth) };
        if env.contains(&h) {
            return self.children(s, 1, env, depth);
        }
        if let Some(m) = self.lookup(&h, env) {
            let g = self.apply(&m, s, env, depth)?;
            return self.expr(&g, env, depth + 1);
        }
        match h.text.as_str() {
            "->" => {
                let Some((first, steps)) = items[1..].split_first() else { return Err(s.error("E103", "`->` needs a source value")) };
                let mut acc = first.clone();
                for st in steps {
                    acc = match &st.node {
                        Node::Sym(_) => st.with(Node::List(vec![st.clone(), acc])),
                        Node::List(l) if !l.is_empty() => {
                            let mut l = l.clone();
                            l.insert(1, acc);
                            st.with(Node::List(l))
                        }
                        _ => return Err(st.error("E103", "a pipeline step is a function name or a call")),
                    };
                }
                self.expr(&acc, env, depth)
            }
            "component" => {
                let f = ComponentForm::read(s)?;
                let (controls, mut inner) = match f.controls {
                    Some(v) => self.bindings(v, "component", env, depth).map(|(v, inner)| (Some(v), inner))?,
                    None => (None, env.clone()),
                };
                inner.extend(f.option("as").and_then(Syn::sym).cloned());
                let mut out = vec![items[0].clone()];
                for (k, at, v) in &f.options {
                    out.push((*at).clone());
                    // These two are a class and a new name, not values.
                    out.push(if matches!(*k, "class" | "as") { (*v).clone() } else { self.expr(v, &inner, depth)? });
                }
                out.extend(controls);
                out.push(self.expr(f.body, &inner, depth)?);
                Ok(s.with(Node::List(out)))
            }
            "let" | "rec" | "iterate" => {
                let Some(bs) = items.get(1).filter(|b| b.vector().is_some()) else {
                    return Err(s.error("E103", format!("`{}` needs a binding vector", h.text)));
                };
                let (bs, inner) = self.bindings(bs, &h.text, env, depth)?;
                let mut out = vec![items[0].clone(), bs];
                for x in &items[2..] {
                    out.push(self.expr(x, &inner, depth)?);
                }
                Ok(s.with(Node::List(out)))
            }
            "for" => {
                let Some([x, xs, rest @ ..]) = items.get(1).and_then(Syn::vector) else {
                    return Err(s.error("E103", "expected `(for [x xs :key k] body)`"));
                };
                let Some(name) = x.sym() else { return Err(x.error("E103", "loop binder must be a symbol")) };
                let mut v = vec![x.clone(), self.expr(xs, env, depth)?];
                let mut inner = env.clone();
                inner.push(name.clone());
                for r in rest {
                    v.push(self.expr(r, &inner, depth)?);
                }
                let mut out = vec![items[0].clone(), items[1].with(Node::Vector(v))];
                for b in &items[2..] {
                    out.push(self.expr(b, &inner, depth)?);
                }
                Ok(s.with(Node::List(out)))
            }
            "fn" => {
                let Some(ps) = items.get(1).and_then(Syn::vector) else { return Err(s.error("E103", "expected `(fn [[x T] ...] body)`")) };
                let mut inner = env.clone();
                inner.extend(binders(ps).cloned());
                let mut out = items[..2].to_vec();
                for b in &items[2..] {
                    out.push(self.expr(b, &inner, depth)?);
                }
                Ok(s.with(Node::List(out)))
            }
            "define-syntax" => Err(s.error("E103", "`define-syntax` is only allowed at module top level")),
            _ => self.children(s, 1, env, depth),
        }
    }
}

fn is_ellipsis(s: &Syn) -> bool {
    s.sym().is_some_and(|n| n.text == "...")
}

fn pattern_vars(p: &Syn, lits: &[Name], depth: usize, out: &mut BTreeMap<Name, usize>, head: bool) -> Res<()> {
    match &p.node {
        Node::Sym(n) if n.text == "_" || lits.contains(n) => Ok(()),
        Node::Sym(n) if n.text == "..." => Err(p.error("E123", "`...` must follow a pattern")),
        Node::Sym(n) => match out.insert(n.clone(), depth) {
            None => Ok(()),
            Some(_) => Err(p.error("E123", format!("pattern variable `{}` is repeated", n.text))),
        },
        Node::List(v) | Node::Vector(v) => {
            let v = if head { &v[1..] } else { &v[..] };
            if v.iter().filter(|x| is_ellipsis(x)).count() > 1 || v.first().is_some_and(is_ellipsis) {
                return Err(p.error("E123", "a sequence pattern has at most one `...`, after an item"));
            }
            for (i, x) in v.iter().enumerate().filter(|(_, x)| !is_ellipsis(x)) {
                pattern_vars(x, lits, depth + usize::from(v.get(i + 1).is_some_and(is_ellipsis)), out, false)?;
            }
            Ok(())
        }
        Node::Record(_) => Err(p.error("E123", "record patterns are not supported")),
        _ => Ok(()),
    }
}

fn check_template(t: &Syn, vars: &BTreeMap<Name, usize>, depth: usize, ell: bool) -> Res<()> {
    match &t.node {
        Node::Sym(n) => match vars.get(n) {
            Some(d) if *d > depth => Err(t.error("E123", format!("`{}` needs {} more `...` in the template", n.text, d - depth))),
            _ => Ok(()),
        },
        Node::List(v) if ell && v.len() == 2 && is_ellipsis(&v[0]) => check_template(&v[1], vars, depth, false),
        Node::List(v) | Node::Vector(v) => {
            let mut i = 0;
            while i < v.len() {
                let mut n = 0;
                while ell && v.get(i + 1 + n).is_some_and(is_ellipsis) {
                    n += 1;
                }
                if ell && is_ellipsis(&v[i]) {
                    return Err(v[i].error("E123", "`...` must follow a template item"));
                }
                if n > 0 {
                    let mut used = vec![];
                    template_vars(&v[i], vars, &mut used);
                    if !used.iter().any(|d| *d >= depth + n) {
                        return Err(v[i].error("E123", "repeated template item has no repetition variable"));
                    }
                }
                check_template(&v[i], vars, depth + n, ell)?;
                i += 1 + n;
            }
            Ok(())
        }
        Node::Record(v) => v.iter().try_for_each(|(_, _, x)| check_template(x, vars, depth, ell)),
        _ => Ok(()),
    }
}

fn template_vars(t: &Syn, vars: &BTreeMap<Name, usize>, out: &mut Vec<usize>) {
    match &t.node {
        Node::Sym(n) => out.extend(vars.get(n)),
        Node::List(v) | Node::Vector(v) => v.iter().for_each(|x| template_vars(x, vars, out)),
        Node::Record(v) => v.iter().for_each(|(_, _, x)| template_vars(x, vars, out)),
        _ => {}
    }
}

type LeafKey = (Name, Vec<usize>);

struct Fill<'a> {
    mark: &'a Mark,
    use_site: &'a Syn,
    /// Occurrences seen so far for each substituted leaf.
    counts: &'a mut HashMap<LeafKey, u32>,
    /// Totals from the counting pass.
    copies: Option<&'a HashMap<LeafKey, u32>>,
    /// Position of each repetition variable. Other variables have none, so that repeating one
    /// by an ellipsis over another variable counts as a copy.
    paths: HashMap<Name, Vec<usize>>,
    /// Expansion budget spent so far. Generated nodes count even if a later step discards them.
    nodes: usize,
    limit: usize,
}

impl Fill<'_> {
    fn charge(&mut self, n: usize) -> Res<()> {
        self.nodes += n;
        if self.nodes > self.limit {
            return Err(self.use_site.error("E121", format!("expansion exceeds the budget of {} nodes", self.limit)));
        }
        Ok(())
    }
}

fn size(s: &Syn) -> usize {
    1 + match &s.node {
        Node::List(v) | Node::Vector(v) => v.iter().map(size).sum(),
        Node::Record(v) => v.iter().map(|x| size(&x.2)).sum(),
        _ => 0,
    }
}

fn fill(t: &Syn, b: &BTreeMap<Name, Bound>, f: &mut Fill, literal_ellipsis: bool) -> Res<Syn> {
    f.charge(match t.sym().and_then(|n| b.get(n)) {
        Some(Bound::One(s)) => size(s),
        _ => 1,
    })?;
    let mut stack = f.use_site.origin.stack.clone();
    stack.push(f.use_site.span().clone());
    let origin = Rc::new(Origin { span: t.span().clone(), stack, duplicate: None });
    let node = match &t.node {
        Node::Sym(n) => match b.get(n) {
            Some(Bound::One(s)) => {
                let key = (n.clone(), f.paths.get(n).cloned().unwrap_or_default());
                let seen = f.counts.entry(key.clone()).or_insert(0);
                *seen += 1;
                if matches!(s.node, Node::List(_) | Node::Vector(_) | Node::Record(_)) && f.copies.is_some_and(|c| c[&key] > 1) {
                    let mut o = (*s.origin).clone();
                    o.duplicate = Some((format!("{}:{}:{:?}", f.mark.id, n.text, key.1), *seen));
                    return Ok(Syn { node: s.node.clone(), origin: Rc::new(o) });
                }
                return Ok(s.clone());
            }
            Some(Bound::Many(_)) => return Err(t.error("E123", format!("`{}` is used without `...`", n.text))),
            None => {
                let mut marks = n.marks.clone();
                marks.push(f.mark.clone());
                Node::Sym(Name { text: n.text.clone(), marks })
            }
        },
        Node::List(v) if !literal_ellipsis && v.len() == 2 && is_ellipsis(&v[0]) => return fill(&v[1], b, f, true),
        Node::List(v) => Node::List(fill_seq(v, b, f, literal_ellipsis)?),
        Node::Vector(v) => Node::Vector(fill_seq(v, b, f, literal_ellipsis)?),
        Node::Record(v) => {
            Node::Record(v.iter().map(|(k, s, x)| Ok((k.clone(), s.clone(), fill(x, b, f, literal_ellipsis)?))).collect::<Res<_>>()?)
        }
        other => other.clone(),
    };
    Ok(Syn { node, origin })
}

fn fill_seq(v: &[Syn], b: &BTreeMap<Name, Bound>, f: &mut Fill, lit: bool) -> Res<Vec<Syn>> {
    let mut out = vec![];
    let mut i = 0;
    while i < v.len() {
        let mut n = 0;
        while !lit && v.get(i + 1 + n).is_some_and(is_ellipsis) {
            n += 1;
        }
        repeat(&v[i], b, f, n, lit, &mut out)?;
        i += 1 + n;
    }
    Ok(out)
}

fn names_in(t: &Syn, out: &mut BTreeSet<Name>) {
    match &t.node {
        Node::Sym(n) => {
            out.insert(n.clone());
        }
        Node::List(v) | Node::Vector(v) => v.iter().for_each(|x| names_in(x, out)),
        Node::Record(v) => v.iter().for_each(|(_, _, x)| names_in(x, out)),
        _ => {}
    }
}

fn repeat(t: &Syn, b: &BTreeMap<Name, Bound>, f: &mut Fill, n: usize, lit: bool, out: &mut Vec<Syn>) -> Res<()> {
    if n == 0 {
        out.push(fill(t, b, f, lit)?);
        return Ok(());
    }
    let mut names = BTreeSet::new();
    names_in(t, &mut names);
    let columns: Vec<(&Name, &Vec<BTreeMap<Name, Bound>>)> =
        names.iter().filter_map(|v| if let Some(Bound::Many(m)) = b.get(v) { Some((b.get_key_value(v)?.0, m)) } else { None }).collect();
    let Some(len) = columns.first().map(|c| c.1.len()) else { return Err(t.error("E123", "nothing to repeat")) };
    if let Some(c) = columns.iter().find(|c| c.1.len() != len) {
        return Err(f
            .use_site
            .error("E123", format!("repetition lengths differ: `{}` has {len}, `{}` has {}", columns[0].0.text, c.0.text, c.1.len())));
    }
    for i in 0..len {
        let mut inner: BTreeMap<Name, Bound> = BTreeMap::new();
        for (k, x) in b {
            match x {
                Bound::Many(m) if names.contains(k) => {
                    if let Some(y) = m.get(i).and_then(|r| r.get(k)) {
                        inner.insert(k.clone(), y.share());
                    }
                }
                x => {
                    inner.insert(k.clone(), x.share());
                }
            }
        }
        for c in &columns {
            f.paths.entry(c.0.clone()).or_default().push(i);
        }
        repeat(t, &inner, f, n - 1, lit, out)?;
        for c in &columns {
            f.paths.get_mut(c.0).expect("pushed above").pop();
        }
    }
    Ok(())
}

impl Bound {
    fn share(&self) -> Bound {
        match self {
            Bound::One(s) => Bound::One(s.clone()),
            Bound::Many(v) => Bound::Many(v.iter().map(|m| m.iter().map(|(k, b)| (k.clone(), b.share())).collect()).collect()),
        }
    }
}
