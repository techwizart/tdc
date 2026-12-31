//! Expressions that the host evaluates: `td-expr` with its small grammar, and `py-expr` with declared code.
use crate::check::{Args, Checker, split_args};
use crate::elab::{Elab, V};
use std::collections::BTreeMap;
use tdc_ir::contracts::uses;
use tdc_ir::ir::{PVal, VId};
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Name, Node, Syn};
use tdc_types::types::*;

/// Read-only operator properties that generated expressions may use.
pub const PROPERTIES: [&str; 5] = ["width", "height", "numChans", "numSamples", "rate"];

/// How the body of a `td-expr` treats a word.
enum How {
    /// A part of a live value of the program.
    Live,
    Read,
    MenuIndex,
    Arithmetic,
}

/// Every word that the body takes. No other one gets any further, so this is the list for people as well.
const TABLE: [(&str, How); 12] = [
    ("channel", How::Read),
    ("param", How::Read),
    ("property", How::Read),
    ("get", How::Live),
    ("menu-index", How::MenuIndex),
    ("+", How::Arithmetic),
    ("-", How::Arithmetic),
    ("*", How::Arithmetic),
    ("/", How::Arithmetic),
    ("abs", How::Arithmetic),
    ("min", How::Arithmetic),
    ("max", How::Arithmetic),
];

pub const WORDS: [&str; TABLE.len()] = {
    let mut words = [""; TABLE.len()];
    let mut i = 0;
    while i < words.len() {
        words[i] = TABLE[i].0;
        i += 1;
    }
    words
};

pub(crate) fn check_driver(c: &mut Checker, s: &Syn, items: &[Syn]) -> Res<Expr> {
    let t = c.ty(items.get(1).ok_or_else(|| s.error("E103", "a parameter expression states its result type"))?)?;
    if !matches!(t, Ty::F32 | Ty::Int | Ty::Bool | Ty::Str) {
        return Err(items[1].error("E210", format!("a parameter expression cannot return {t}")));
    }
    let a = split_args(&items[2..])?;
    let kind = match items[0].sym() {
        Some(n) if n.text == "td-expr" => check_td_expr(c, s, &a, &items[1], &t)?,
        _ => check_py_expr(c, s, &a)?,
    };
    Ok(c.expr(s, kind, Ty::Driver(Box::new(t))))
}

fn check_td_expr(c: &mut Checker, s: &Syn, a: &Args, result: &Syn, t: &Ty) -> Res<Kind> {
    let (mut reads, mut places) = (vec![], vec![]);
    if let Some(r) = a.option("reads") {
        let Node::Record(v) = &r.node else { return Err(r.error("E103", "`:reads` names its dependencies: `{:src (ref op)}`")) };
        for (k, _, x) in v {
            reads.push((k.clone(), c.infer_raw(x, None)?));
            places.push(x);
        }
    }
    let source = a.option("body").ok_or_else(|| s.error("E103", "`td-expr` needs `:body`"))?;
    let mut b = Body { c, reads, used: vec![] };
    let body = b.expression(source)?;
    let Body { c, mut reads, used } = b;
    let mut classes = BTreeMap::new();
    // Live values that the body names come after the declared reads and have no place.
    for ((k, e), x) in reads.iter_mut().zip(places) {
        let (mut params, mut data) = (vec![], false);
        uses(&body, k, &mut params, &mut data);
        let read = c.reader(e.clone(), x, &params, data)?;
        classes.insert(k.clone(), (class_of(c, &read), crate::builtins::own_of(&read)));
        *e = c.coerce(read, &Ty::Ref("OP".into()), x)?;
    }
    // Only a parameter or a channel can hold something other than a number.
    if matches!(t, Ty::Str | Ty::Bool) && !matches!(body, PyAst::Param(..) | PyAst::Channel(..)) {
        return Err(source.locate(Diagnostic::error("E210", "this expression is a number").types(result.print(), "number")));
    }
    parameters(c, source, &classes)?;
    if let Some((k, _)) = reads.iter().find(|r| !used.contains(&r.0)) {
        return Err(s.error("E610", format!("read `:{k}` is declared but not used")));
    }
    Ok(Kind::TdExpr { reads, body })
}

fn check_py_expr(c: &mut Checker, s: &Syn, a: &Args) -> Res<Kind> {
    let asset = match a.option("source").map(|x| c.infer(x, None)).transpose()? {
        Some(Expr { kind: Kind::Str(p), ty: Ty::Resource(_), .. }) => p,
        _ => return Err(s.error("E610", "`py-expr` takes its code from `:source (asset \"path\")`")),
    };
    let reason =
        a.text("reason").filter(|r| !r.trim().is_empty()).ok_or_else(|| s.error("E610", "`py-expr` needs a non-empty `:reason`"))?;
    let reads = match a.option("reads") {
        Some(v) => {
            v.vector().ok_or_else(|| v.error("E103", "`:reads` is a vector"))?.iter().map(|x| c.infer(x, None)).collect::<Res<_>>()?
        }
        None => vec![],
    };
    Ok(Kind::PyExpr { asset, reads, reason })
}

/// Class of the operator that a reference names, or nothing where only the family is known.
fn class_of(c: &Checker, e: &Expr) -> String {
    let component = |k: &str| c.target.catalog.classes.get(k).is_some_and(|k| k.family == "COMP");
    if let Kind::Builtin("ref", v, _) = &e.kind
        && let Ty::Op(k) = v[0].ty.clone().plain()
    {
        return k;
    }
    match &e.ty {
        Ty::Ref(k) if component(k) => k.clone(),
        _ => String::new(),
    }
}

/// Checks parameter reads against the class of the operator they name.
fn parameters(c: &mut Checker, s: &Syn, classes: &BTreeMap<String, (String, Own)>) -> Res<()> {
    let Some(items) = s.list() else { return Ok(()) };
    if let [h, src, name] = items
        && h.sym().is_some_and(|h| h.text == "param")
        && let (Some(k), Node::Kw(p) | Node::Str(p)) = (src.kw(), &name.node)
    {
        let (class, own) = classes.get(k).cloned().unwrap_or_default();
        return c.parameter_of(name, &class, &own, p);
    }
    items.iter().try_for_each(|x| parameters(c, x, classes))
}

/// The body of a `td-expr` while it is read.
struct Body<'b, 'a> {
    c: &'b mut Checker<'a>,
    /// Declared reads, then the live values of the program that the body names.
    reads: Vec<(String, Expr)>,
    used: Vec<String>,
}

fn deny<T>(s: &Syn, m: &str) -> Res<T> {
    let d = Diagnostic::error("E610", format!("{m} in a generated expression: `{}`", s.print()));
    Err(s.locate(d.fix("write other Python as text: `(opaque :expression \"{src}[0] % 2\" :reads {:src (ref op)})`", None)))
}

impl Body<'_, '_> {
    /// Accepts only the restricted grammar. Anything else is refused with E610.
    fn expression(&mut self, s: &Syn) -> Res<PyAst> {
        let items = match &s.node {
            Node::Int(i) if (*i as f64) as i128 == *i as i128 => return Ok(PyAst::Num(*i as f64)),
            Node::Dec(d, _) => return Ok(PyAst::Num(*d)),
            // A live value of the program, such as a control. `get` takes a part of it.
            Node::Sym(n) => match self.c.local(n).map(|(i, t)| (i, t.plain())) {
                Some((i, Ty::Driver(_))) => return self.live(s, key_of(n, i)),
                _ => return deny(s, "unsupported value"),
            },
            Node::List(v) if !v.is_empty() => v,
            _ => return deny(s, "unsupported value"),
        };
        let Some(head) = items[0].sym() else { return deny(s, "unsupported call") };
        let Some((word, how)) = TABLE.iter().find(|w| w.0 == head.text) else { return deny(s, "function outside the allowed list") };
        match how {
            How::Live if items.len() == 3 => self.live(s, s.print()),
            How::Live => deny(s, "malformed read"),
            How::Read => self.read(s, word, &items[1..]),
            How::MenuIndex => self.menu_index(s, &items[1..]),
            How::Arithmetic => {
                let v = items[1..].iter().map(|x| self.expression(x)).collect::<Res<Vec<_>>>()?;
                arithmetic(s, word, v)
            }
        }
    }

    /// Reads a value that is itself an expression. Elaboration puts that expression in its place.
    fn live(&mut self, s: &Syn, key: String) -> Res<PyAst> {
        let e = self.c.infer(s, None)?;
        if !matches!(&e.ty, Ty::Driver(t) if matches!(**t, Ty::F32 | Ty::Int | Ty::Bool)) {
            return Err(s.error("E610", format!("`{}` is not a number that an expression can use", s.print())));
        }
        Ok(self.note(key, e))
    }

    fn note(&mut self, key: String, e: Expr) -> PyAst {
        if !self.reads.iter().any(|r| r.0 == key) {
            self.reads.push((key.clone(), e));
        }
        self.used.push(key.clone());
        PyAst::Param(key, String::new())
    }

    /// `(param :src :name)` and its relatives read from a declared dependency.
    fn read(&mut self, s: &Syn, op: &str, args: &[Syn]) -> Res<PyAst> {
        let [src, name] = args else { return deny(s, "malformed read") };
        let Some(src) = src.kw() else { return deny(s, "malformed read") };
        if !self.reads.iter().any(|r| r.0 == src) {
            return deny(s, "undeclared dependency");
        }
        self.used.push(src.into());
        let name = match &name.node {
            Node::Kw(k) | Node::Str(k) => k.clone(),
            Node::Int(i) if *i >= 0 => i.to_string(),
            _ => return deny(s, "malformed read"),
        };
        match op {
            "property" if PROPERTIES.contains(&name.as_str()) => Ok(PyAst::Property(src.into(), name)),
            "property" => deny(s, "property outside the allowed list"),
            "param" if name.chars().all(|c| c.is_ascii_alphanumeric()) => Ok(PyAst::Param(src.into(), name)),
            "param" => deny(s, "malformed parameter name"),
            _ => Ok(PyAst::Channel(src.into(), name)),
        }
    }

    /// The place of the chosen item of a menu, from 0.
    fn menu_index(&mut self, s: &Syn, args: &[Syn]) -> Res<PyAst> {
        if let [x] = args
            && let Node::Sym(n) = &x.node
            && let Some((i, t)) = self.c.local(n)
            && matches!(t.plain(), Ty::Driver(t) if *t == Ty::Str)
        {
            let e = self.c.infer(x, None)?;
            return Ok(PyAst::Call("menu-index", vec![self.note(key_of(n, i), e)]));
        }
        deny(s, "`menu-index` takes the name of a `choice` or `combo`")
    }
}

fn arithmetic(s: &Syn, op: &str, mut v: Vec<PyAst>) -> Res<PyAst> {
    match (op, v.len()) {
        ("-", 1) => Ok(PyAst::Neg(Box::new(v.remove(0)))),
        ("+" | "-" | "*" | "/", n) if n >= 2 => {
            let sign = op.chars().next().expect("operator");
            Ok(v.into_iter().reduce(|a, b| PyAst::Bin(sign, Box::new(a), Box::new(b))).expect("two operands"))
        }
        ("abs", 1) => Ok(PyAst::Call("abs", v)),
        ("min", n) if n >= 2 => Ok(PyAst::Call("min", v)),
        ("max", n) if n >= 2 => Ok(PyAst::Call("max", v)),
        _ => deny(s, "function outside the allowed list"),
    }
}

/// Puts what a control or another expression stands for in the place where a body names it.
fn insert(body: &PyAst, with: &BTreeMap<String, PyAst>) -> PyAst {
    let sub = |x: &PyAst| Box::new(insert(x, with));
    match body {
        PyAst::Param(k, p) if p.is_empty() => with[k].clone(),
        PyAst::Bin(o, a, b) => PyAst::Bin(*o, sub(a), sub(b)),
        PyAst::Neg(a) => PyAst::Neg(sub(a)),
        PyAst::Call(f, v) => PyAst::Call(f, v.iter().map(|x| insert(x, with)).collect()),
        x => x.clone(),
    }
}

/// Gives the reads of an expression other names, so that two expressions can be put together.
fn rename(e: &PyAst, prefix: &str) -> PyAst {
    let sub = |x: &PyAst| Box::new(rename(x, prefix));
    let to = |k: &String| format!("{prefix}{k}");
    match e {
        PyAst::Num(n) => PyAst::Num(*n),
        PyAst::Bin(o, a, b) => PyAst::Bin(*o, sub(a), sub(b)),
        PyAst::Neg(a) => PyAst::Neg(sub(a)),
        PyAst::Call(f, v) => PyAst::Call(f, v.iter().map(|x| rename(x, prefix)).collect()),
        PyAst::Property(k, p) => PyAst::Property(to(k), p.clone()),
        PyAst::Param(k, p) => PyAst::Param(to(k), p.clone()),
        PyAst::Channel(k, p) => PyAst::Channel(to(k), p.clone()),
    }
}

/// Key under which a body reads a live value of the program by its name.
fn key_of(n: &Name, depth: usize) -> String {
    format!("{}@{depth}", n.text)
}

impl Elab<'_> {
    pub(crate) fn td_expr(&mut self, reads: &[(String, Expr)], body: &PyAst, env: &mut Vec<V>) -> Res<V> {
        let mut out: Vec<(String, VId)> = vec![];
        let mut inner = BTreeMap::new();
        for (i, (k, x)) in reads.iter().enumerate() {
            match self.arg(i, x, env)? {
                V::Driver(PVal::TdExpr { reads, body }) => {
                    let prefix = format!("{k}/");
                    out.extend(reads.into_iter().map(|(k, v)| (format!("{prefix}{k}"), v)));
                    inner.insert(k.clone(), rename(&body, &prefix));
                }
                V::Driver(_) => return self.fail("E610", "an expression can only use another `td-expr` or a control", &x.origin),
                v => out.push((k.clone(), self.op_of(&v, x)?)),
            }
        }
        Ok(V::Driver(PVal::TdExpr { reads: out, body: insert(body, &inner) }))
    }

    pub(crate) fn py_expr(&mut self, asset: &str, reads: &[Expr], reason: &str, env: &mut Vec<V>) -> Res<V> {
        let mut out = vec![];
        for (i, x) in reads.iter().enumerate() {
            match self.arg(i, x, env)? {
                V::Param(o, p) => out.push((o, p)),
                V::Ref(o) => out.push((o, String::new())),
                v @ V::Direct(_) => out.push((self.op_of(&v, x)?, String::new())),
                _ => return self.fail("E610", "a declared read is `(param (ref op) :Name)` or `(ref op)`", &x.origin),
            }
        }
        Ok(V::Driver(PVal::PyExpr { asset: asset.into(), reads: out, reason: reason.into() }))
    }
}
