//! Reads an expression that the compiler could have printed back into a `td-expr`, so that it follows its operators. Every other expression stays
//! a text.
use super::{Importer, KEEP, Par, leaf, plain_path};
use std::collections::BTreeMap;
use tdc_backend::lower::{Level, one_expression};
use tdc_backend::snapshot::{HostDriver, Object, local};
use tdc_compiler::controls::Named;
use tdc_compiler::foreign::PROPERTIES;
use tdc_ir::contracts::render;
use tdc_ir::graph::{CONTROLS, EXTERNAL, LogicalDriver, ROOT_NAME, called, relative};
use tdc_schema::schema::ParKind;
use tdc_syntax::syntax::quote;
use tdc_types::types::PyAst;

/// An operator that an expression names.
#[derive(Clone, Debug)]
pub(super) struct Read {
    /// Its name in the `td-expr`.
    key: String,
    /// How `render` gets it: a path, `.` for the operator itself, `^2` for a component around it.
    path: String,
}

/// The parsed text and the operators that it names.
struct Parser<'a> {
    rest: &'a str,
    reads: Vec<Read>,
}

impl<'a> Parser<'a> {
    fn eat(&mut self, s: &str) -> Option<()> {
        self.rest = self.rest.strip_prefix(s)?;
        Some(())
    }

    fn take(&mut self, good: impl Fn(char) -> bool) -> &'a str {
        let (a, b) = self.rest.split_at(self.rest.find(|c| !good(c)).unwrap_or(self.rest.len()));
        self.rest = b;
        a
    }

    fn word(&mut self) -> &'a str {
        self.take(|c| c.is_ascii_alphanumeric() || c == '_')
    }

    fn expression(&mut self, depth: usize) -> Option<PyAst> {
        if depth > 64 {
            return None;
        }
        // `(-1.0)` is the sign of a number, `(-1.0 * x)` begins with a negative one.
        let sign = self.rest.strip_prefix("(-").is_some_and(|r| {
            let after = r.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            after.len() == r.len() || after.starts_with(')')
        });
        if sign {
            self.eat("(-")?;
            let x = self.expression(depth + 1)?;
            self.eat(")")?;
            return Some(PyAst::Neg(Box::new(x)));
        }
        if self.eat("(").is_some() {
            let a = self.expression(depth + 1)?;
            self.eat(" ")?;
            let sign = self.rest.chars().next().filter(|c| "+-*/".contains(*c))?;
            self.rest = &self.rest[1..];
            self.eat(" ")?;
            let b = self.expression(depth + 1)?;
            self.eat(")")?;
            return Some(PyAst::Bin(sign, Box::new(a), Box::new(b)));
        }
        for f in ["abs", "min", "max"] {
            if self.eat(&format!("{f}(")).is_some() {
                let mut all = vec![self.expression(depth + 1)?];
                while self.eat(", ").is_some() {
                    all.push(self.expression(depth + 1)?);
                }
                self.eat(")")?;
                return Some(PyAst::Call(f, all)).filter(|c| matches!(c, PyAst::Call(_, v) if (f == "abs") == (v.len() == 1)));
            }
        }
        if self.rest.trim_start_matches('-').starts_with(|c: char| c.is_ascii_digit()) {
            let digits = self.take(|c| c.is_ascii_alphanumeric() || ".-".contains(c));
            return digits.parse().ok().filter(|x: &f64| x.is_finite()).map(PyAst::Num);
        }
        self.read()
    }

    fn read(&mut self) -> Option<PyAst> {
        let path = if self.eat("op('").is_some() {
            let path = self.take(|c| c != '\'' && c != '\\');
            self.eat("')")?;
            path.to_string()
        } else if self.eat("parent(").is_some() {
            let up = self.take(|c| c.is_ascii_digit());
            self.eat(")")?;
            format!("^{}", if up.is_empty() { "1" } else { up })
        } else {
            self.eat("me")?;
            ".".into()
        };
        let key = self.key(&path);
        if self.eat("['").is_some() {
            let name = self.take(|c| c != '\'' && c != '\\').to_string();
            self.eat("']")?;
            return Some(PyAst::Channel(key, name)).filter(|_| path != "." && !path.starts_with('^'));
        }
        if self.eat("[").is_some() {
            let index = self.take(|c| c.is_ascii_digit()).to_string();
            self.eat("]")?;
            return Some(PyAst::Channel(key, index)).filter(|_| path != "." && !path.starts_with('^'));
        }
        if self.eat(".par.").is_some() {
            let read = PyAst::Param(key, self.word().to_string());
            return Some(if self.eat(".menuIndex").is_some() { PyAst::Call("menu-index", vec![read]) } else { read });
        }
        self.eat(".")?;
        let name = self.word();
        PROPERTIES.contains(&name).then(|| PyAst::Property(key, name.into()))
    }

    /// The name of an operator in the `td-expr`: the last part of its path, with a number where two are alike.
    fn key(&mut self, path: &str) -> String {
        if let Some(r) = self.reads.iter().find(|r| r.path == path) {
            return r.key.clone();
        }
        let base = if path.starts_with(['^', '.']) && !path.contains('/') { "self" } else { leaf(path) };
        let free = |k: &String| self.reads.iter().all(|r| r.key != *k);
        let key = std::iter::once(base.to_string()).chain((2..).map(|i| format!("{base}{i}"))).find(free).expect("endless");
        self.reads.push(Read { key: key.clone(), path: path.into() });
        key
    }
}

/// The parsed form of a text, if printing it gives exactly this text again.
fn parse(text: &str) -> Option<(PyAst, Vec<Read>)> {
    let mut p = Parser { rest: text, reads: vec![] };
    let e = p.expression(0).filter(|_| p.rest.is_empty())?;
    let path = |k: &str| p.reads.iter().find(|r| r.key == k).map_or(String::new(), |r| r.path.clone());
    (render(&e, &path) == text).then_some((e, p.reads))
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
        self.named_controls(self.snapshot.object(name).filter(|_| usable)?).remove(param)
    }

    /// What the body of a component calls the parameters of its controls.
    pub(super) fn named_controls(&self, o: &Object) -> BTreeMap<String, Named> {
        let Some(text) = o.params.get(CONTROLS).and_then(|v| v["value"].as_str()) else { return BTreeMap::new() };
        tdc_compiler::controls::names(text, &|n| self.hides(n))
    }

    fn typed(&self, o: &Object, k: &str, text: &str) -> Option<Par> {
        let kind = self.target.kind(&o.class, k);
        let (body, reads) = parse(text)?;
        let known = self.snapshot.ids();
        let mut places = vec![];
        for r in reads {
            let name = match r.path.strip_prefix('^') {
                Some(up) => called(&o.name, &format!("parent({up})"))?,
                None if r.path == "." => o.name.clone(),
                None => called(&o.name, &format!("op('{}')", r.path))?,
            };
            let name = local(&name, &self.snapshot.root).to_string();
            // The compiler has one way to name an operator. Another one would come out different.
            let up = o.name.strip_prefix(name.as_str()).filter(|x| x.starts_with('/'));
            let printed = match up {
                _ if name == ROOT_NAME => format!("^{}", o.name.matches('/').count() + 1),
                _ if name == o.name && self.open.contains(name.as_str()) => ".".into(),
                Some(below) => format!("^{}", below.matches('/').count()),
                None => relative(&o.name, &name),
            };
            if printed != r.path || name != ROOT_NAME && !plain_path(&name) {
                return None;
            }
            let id = known.get(&name).cloned().unwrap_or_else(|| format!("{EXTERNAL}{name}"));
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

#[cfg(test)]
#[test]
fn only_what_the_compiler_prints_is_read_back() {
    for text in [
        "op('a')[0]",
        "op('../b/c')['tx']",
        "(op('a').par.gain * (-2.5))",
        "max(0.0, min(1.0, abs(op('a').width)))",
        "(parent().par.Speed + parent(2).par.Speed)",
        "me.par.Speed",
        "(-1.25 * op('a')[0])",
        "(op('a')[0] - -2.0)",
        "(-1.0)",
        "parent().par.Look.menuIndex",
    ] {
        assert!(parse(text).is_some(), "{text}");
    }
    let deep = "(-".repeat(100_000);
    for text in [
        "",
        "op('a')",
        "op('a')[-1]",
        "op('a')[0] ",
        "op(\"a\")[0]",
        "op('a')[0]*2",
        "me.time.frame",
        "__import__('os')",
        "1",
        "abs(1.0, 2.0)",
        "op('a').module",
        &deep,
    ] {
        assert!(parse(text).is_none(), "{text:.40}");
    }
}
