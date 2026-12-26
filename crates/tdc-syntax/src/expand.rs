//! Module loading and hygienic `syntax-rules` expansion.
//!
//! Each expansion adds a fresh mark to every symbol its template introduces. A marked symbol is
//! bound only by a binder with the same marks; otherwise it refers to the top level of the module
//! that defines the macro. Macros are defined at module top level only.
use crate::diag::{Diagnostic, Res, Span};
use crate::syntax::{ComponentForm, Cst, Name, Node, Syn};
use rules::Macro;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

mod rules;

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

    /// Name and text of a file with data of the project.
    fn data(&self, path: &str) -> Res<(String, String)> {
        Err(Diagnostic::error("E104", format!("{path:?} cannot be read here")))
    }
}

impl Sources for BTreeMap<String, String> {
    fn module(&self, name: &str) -> Option<(String, String)> {
        self.get(name).map(|t| (format!("{name}.tdl"), t.clone()))
    }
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
    "define-syntax",
    "begin",
    "td-expr",
    "py-expr",
    "asset",
    "asset-data",
];

pub fn load(root_file: &str, text: &str, sources: &dyn Sources, budget: &Budget) -> Res<Modules> {
    let mut l = Loader { sources, budget, done: Modules::default(), open: vec![], nodes: 0 };
    l.load(root_file, text)?;
    Ok(l.done)
}

struct Loader<'a> {
    sources: &'a dyn Sources,
    budget: &'a Budget,
    done: Modules,
    /// Modules whose imports are being loaded, the root first.
    open: Vec<String>,
    nodes: usize,
}

impl Loader<'_> {
    /// Loads a module after everything that it uses. Returns its name.
    fn load(&mut self, file: &str, text: &str) -> Res<String> {
        let cst = Cst::parse(file, text)?;
        let Some(first) = cst.forms.first() else {
            return Err(Diagnostic::error("E103", "file is empty; expected `(module name)`").at(&Span::new(file, 0, 0)));
        };
        let name = match first.list() {
            Some([h, n]) if h.sym().is_some_and(|s| s.text == "module") && n.sym().is_some() => n.sym().expect("checked").text.clone(),
            _ => return Err(first.error("E103", "the first form must be `(module name)`")),
        };
        self.open.push(name.clone());
        let mut uses = BTreeMap::new();
        let mut body = vec![];
        for f in &cst.forms[1..] {
            match f.head().map(|h| h.text.as_str()) {
                Some("module") => return Err(f.error("E103", "a file contains exactly one module")),
                Some("use") => self.import(f, &mut uses)?,
                _ => body.push(f),
            }
        }
        self.open.pop();
        let mut x = Expander {
            sources: self.sources,
            done: &mut self.done,
            budget: self.budget,
            nodes: self.nodes,
            module: name.clone(),
            uses,
            macros: BTreeMap::new(),
            defined: BTreeSet::new(),
        };
        let forms = x.module(&body)?;
        self.nodes = x.nodes;
        let (uses, macros, defined) = (x.uses, x.macros, x.defined);
        let module = Module { name: name.clone(), file: file.into(), text: cst.text.clone(), uses, forms, macros, defined };
        self.done.map.insert(name.clone(), module);
        self.done.order.push(name.clone());
        Ok(name)
    }

    /// `(use name :as alias)`
    fn import(&mut self, f: &Syn, uses: &mut BTreeMap<String, String>) -> Res<()> {
        let shape = || f.error("E103", "expected `(use name :as alias)`");
        let Some([_, target, kw, alias]) = f.list() else { return Err(shape()) };
        let (Some(t), Some("as"), Some(a)) = (target.sym(), kw.kw(), alias.sym()) else { return Err(shape()) };
        if a.text == "td" || a.text.contains('/') || uses.contains_key(&a.text) {
            return Err(alias.error("E202", format!("alias `{}` is reserved or already used", a.text)));
        }
        if self.open.contains(&t.text) {
            return Err(f.error("E104", format!("cyclic module import: {} -> {}", self.open.join(" -> "), t.text)));
        }
        if !self.done.map.contains_key(&t.text) {
            let Some((path, src)) = self.sources.module(&t.text) else {
                return Err(target.error("E104", format!("module `{}` was not found in the configured roots", t.text)));
            };
            let got = self.load(&path, &src)?;
            if got != t.text {
                return Err(target.error("E104", format!("file {path} declares module `{got}`, expected `{}`", t.text)));
            }
        }
        uses.insert(a.text.clone(), t.text.clone());
        Ok(())
    }
}

struct Expander<'a> {
    sources: &'a dyn Sources,
    done: &'a mut Modules,
    budget: &'a Budget,
    nodes: usize,
    module: String,
    uses: BTreeMap<String, String>,
    macros: BTreeMap<Name, Rc<Macro>>,
    defined: BTreeSet<Name>,
}

type Env = Vec<Name>;

fn binders(items: &[Syn]) -> impl Iterator<Item = &Name> {
    items.iter().filter_map(|p| p.sym().or_else(|| p.vector()?.first()?.sym()))
}

impl Expander<'_> {
    /// Expands the forms of a module after its `module` and `use`.
    fn module(&mut self, body: &[&Syn]) -> Res<Vec<Syn>> {
        let (macros, others): (Vec<&Syn>, Vec<&Syn>) = body.iter().partition(|f| f.head().is_some_and(|h| h.text == "define-syntax"));
        for f in macros {
            self.define_syntax(f)?;
        }
        for f in body {
            self.note_definition(f)?;
        }
        let mut forms = vec![];
        for f in others {
            self.top(f, 0, &mut forms)?;
        }
        Ok(forms)
    }

    fn note_definition(&mut self, f: &Syn) -> Res<()> {
        if let Some([h, n, ..]) = f.list()
            && let (Some(h), Some(name)) = (h.sym(), n.sym())
            && matches!(h.text.as_str(), "def" | "defn" | "defpatch" | "deftype" | "define-syntax")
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
        let (name, m) = Macro::read(&self.module, f)?;
        self.macros.insert(name, Rc::new(m));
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
        let same = |x: &Name, literal: &Name| !env.contains(x) && self.denotes(x) == self.denotes(literal);
        let mut nodes = self.nodes;
        let out = m.expand(f, self.done.expansions + 1, &same, &mut nodes, self.budget.nodes)?;
        self.nodes = nodes;
        self.done.expansions += 1;
        Ok(out)
    }

    fn top(&mut self, f: &Syn, depth: usize, out: &mut Vec<Syn>) -> Res<()> {
        let env = vec![];
        self.count(f)?;
        let Some(h) = f.head().cloned() else { return Err(f.error("E103", "expected a top-level definition")) };
        if let Some(m) = self.lookup(&h, &env) {
            let g = self.apply(&m, f, &env, depth)?;
            let made = if g.head().is_some_and(|h| h.text == "begin") { &g.list().expect("list")[1..] } else { std::slice::from_ref(&g) };
            return self.top_all(made, depth + 1, out);
        }
        match h.text.as_str() {
            "define-syntax" => self.define_syntax(f)?,
            "begin" => self.top_all(&f.list().expect("has a head")[1..], depth, out)?,
            "defn" | "defpatch" => out.push(self.function(f, &h.text, depth)?),
            "def" => out.push(self.children(f, 2, &env, depth)?),
            "deftype" => out.push(f.clone()),
            "extern" => {
                let fix = "write the operator itself, in a function if it is used often: `(td/CLASS ... :DATPARAMETER (ref (td/CLASS :content (asset \"file\"))))`; docs/USAGE.md, Shaders and scripts";
                return Err(f.locate(Diagnostic::error("E103", "`extern` is no part of the language any more").fix(fix, None)));
            }
            other => return Err(f.error("E103", format!("`{other}` is not a top-level form"))),
        }
        Ok(())
    }

    /// Top-level forms that a macro or a `begin` gives.
    fn top_all(&mut self, forms: &[Syn], depth: usize, out: &mut Vec<Syn>) -> Res<()> {
        for d in forms {
            self.note_definition(d)?;
            self.top(d, depth, out)?;
        }
        Ok(())
    }

    /// `defn` or `defpatch`. The names of its states are bound after their own form.
    fn function(&mut self, f: &Syn, head: &str, depth: usize) -> Res<Syn> {
        let items = f.list().expect("has a head");
        let Some(params) = items.get(2).and_then(Syn::vector) else {
            return Err(f.error("E103", format!("expected `({head} name [[arg Type] ...] ... body)`")));
        };
        let mut env: Env = binders(params).cloned().collect();
        let skip = if head == "defn" { 4 } else { 3 };
        if items.len() <= skip {
            return Err(f.error("E103", format!("`{head}` has no body")));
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
        Ok(f.with(Node::List(v)))
    }

    /// Expands the items of a list after the first `skip`.
    fn children(&mut self, f: &Syn, skip: usize, env: &Env, depth: usize) -> Res<Syn> {
        let items = f.list().expect("caller passes lists");
        let mut v = items[..skip.min(items.len())].to_vec();
        v.extend(self.exprs(&items[v.len()..], env, depth)?);
        Ok(f.with(Node::List(v)))
    }

    fn exprs(&mut self, items: &[Syn], env: &Env, depth: usize) -> Res<Vec<Syn>> {
        items.iter().map(|x| self.expr(x, env, depth)).collect()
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
            let e = self.expr(&b[1], scope, depth)?;
            v.extend([b[0].clone(), e]);
            inner.extend(binders(&b[..1]).cloned());
        }
        Ok((s.with(Node::Vector(v)), inner))
    }

    fn expr(&mut self, s: &Syn, env: &Env, depth: usize) -> Res<Syn> {
        self.count(s)?;
        let items = match &s.node {
            Node::Vector(v) => return Ok(s.with(Node::Vector(self.exprs(v, env, depth)?))),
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
            "->" => self.expr(&pipeline(s, items)?, env, depth),
            "component" => self.component(s, items, env, depth),
            "let" | "rec" | "iterate" => {
                let Some(bs) = items.get(1).filter(|b| b.vector().is_some()) else {
                    return Err(s.error("E103", format!("`{}` needs a binding vector", h.text)));
                };
                let (bs, inner) = self.bindings(bs, &h.text, env, depth)?;
                let mut out = vec![items[0].clone(), bs];
                out.extend(self.exprs(&items[2..], &inner, depth)?);
                Ok(s.with(Node::List(out)))
            }
            "for" => self.keyed_loop(s, items, env, depth),
            "fn" => {
                let Some(ps) = items.get(1).and_then(Syn::vector) else { return Err(s.error("E103", "expected `(fn [[x T] ...] body)`")) };
                let inner = env.iter().chain(binders(ps)).cloned().collect();
                self.children(s, 2, &inner, depth)
            }
            "asset-data" => self.data(s, items),
            "define-syntax" => Err(s.error("E103", "`define-syntax` is only allowed at module top level")),
            _ => self.children(s, 1, env, depth),
        }
    }

    /// `(asset-data "scenes.json")` stands for what the file holds, as if it were written here: JSON as records, lists and values, anything else
    /// as one text.
    fn data(&mut self, s: &Syn, items: &[Syn]) -> Res<Syn> {
        let [_, Syn { node: Node::Str(path), .. }] = items else {
            return Err(s.error("E103", "expected `(asset-data \"relative/path\")`"));
        };
        let (_, text) = self.sources.data(path).map_err(|d| d.at(s.span()))?;
        if !path.ends_with(".json") {
            return Ok(s.with(Node::Str(text)));
        }
        let v = serde_json::from_str(&text).map_err(|e| s.error("E101", format!("{path:?} is no JSON: {e}")))?;
        self.json(s, path, v)
    }

    fn json(&mut self, s: &Syn, path: &str, v: serde_json::Value) -> Res<Syn> {
        use serde_json::Value;
        self.count(s)?;
        Ok(s.with(match v {
            Value::Bool(b) => Node::Bool(b),
            Value::String(t) => Node::Str(t),
            Value::Number(n) => match (n.as_i64(), n.as_f64()) {
                (Some(i), _) => Node::Int(i),
                (_, Some(d)) => Node::Dec(d, n.to_string()),
                _ => return Err(s.error("E212", format!("{path:?} holds the number {n}, which is too large"))),
            },
            Value::Array(v) => Node::Vector(v.into_iter().map(|x| self.json(s, path, x)).collect::<Res<_>>()?),
            Value::Object(m) => {
                Node::Record(m.into_iter().map(|(k, x)| Ok((k, s.span().clone(), self.json(s, path, x)?))).collect::<Res<_>>()?)
            }
            Value::Null => return Err(s.error("E101", format!("{path:?} holds `null`, which is no value of the language"))),
        }))
    }

    fn component(&mut self, s: &Syn, items: &[Syn], env: &Env, depth: usize) -> Res<Syn> {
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

    /// `(for [x xs :key k] body)`
    fn keyed_loop(&mut self, s: &Syn, items: &[Syn], env: &Env, depth: usize) -> Res<Syn> {
        let Some([x, xs, rest @ ..]) = items.get(1).and_then(Syn::vector) else {
            return Err(s.error("E103", "expected `(for [x xs :key k] body)`"));
        };
        let Some(name) = x.sym() else { return Err(x.error("E103", "loop binder must be a symbol")) };
        let mut v = vec![x.clone(), self.expr(xs, env, depth)?];
        let mut inner = env.clone();
        inner.push(name.clone());
        v.extend(self.exprs(rest, &inner, depth)?);
        let mut out = vec![items[0].clone(), items[1].with(Node::Vector(v))];
        out.extend(self.exprs(&items[2..], &inner, depth)?);
        Ok(s.with(Node::List(out)))
    }
}

/// `(-> x (f a) g)` is `(g (f x a))`.
fn pipeline(s: &Syn, items: &[Syn]) -> Res<Syn> {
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
    Ok(acc)
}
