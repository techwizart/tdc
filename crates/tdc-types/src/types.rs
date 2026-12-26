//! Types and the typed, fully resolved intermediate representation (HIR).
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;
use tdc_schema::schema::Catalog;
use tdc_syntax::diag::{Res, Span};
use tdc_syntax::syntax::{Name, Node, Origin, Syn};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Dim {
    Seconds,
    Frames,
    Samples,
    Hz,
    Degrees,
    Radians,
    Cycles,
}

impl Dim {
    pub const ALL: [(&'static str, Dim); 7] = [
        ("seconds", Dim::Seconds),
        ("frames", Dim::Frames),
        ("samples", Dim::Samples),
        ("hz", Dim::Hz),
        ("degrees", Dim::Degrees),
        ("radians", Dim::Radians),
        ("cycles", Dim::Cycles),
    ];
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|d| d.1 == self).expect("listed").0
    }
}

/// Custom parameters of a component. Of a sequence only the first block.
pub type Own = std::rc::Rc<BTreeMap<String, tdc_schema::schema::Param>>;

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Bool,
    Int,
    F32,
    F64,
    Str,
    Kw,
    Unit(Dim),
    Vec(u32, Box<Ty>),
    List(Box<Ty>),
    Rec(BTreeMap<String, Ty>),
    /// Per-tick value with its time domain.
    Sig(Box<Ty>, String),
    /// Output of a native family; `OP` stands for any family.
    Fam(String),
    /// A concrete operator. Projects to its family through its only known output.
    Op(String),
    Ref(String),
    Channel(Box<Ty>),
    Stream(Box<Ty>),
    Texture(String, String),
    Menu(String, String),
    OpenMenu,
    Pulse,
    State(Box<Ty>),
    Resource(String),
    Opaque(String),
    /// Parameter driver producing a value of the inner type.
    Driver(Box<Ty>),
    /// A component with its class, which stands for what its body gives. `custom`: it may have parameters that its class does not have. A plain
    /// box of the program has none. `own` are those that the program gives it, by name, as far as they are known without a value.
    Comp {
        class: String,
        custom: bool,
        own: Own,
        value: Box<Ty>,
    },
    /// Explicitly empty input slot.
    Empty,
    Fn(Vec<Ty>, Box<Ty>),
    Outputs,
}

pub const FAMILIES: [&str; 7] = ["CHOP", "TOP", "SOP", "POP", "DAT", "MAT", "COMP"];
pub const FRAME: &str = "frame";

impl Ty {
    pub fn sig(t: Ty) -> Ty {
        Ty::Sig(Box::new(t), FRAME.into())
    }
    pub fn numeric(&self) -> bool {
        matches!(self, Ty::Int | Ty::F32 | Ty::F64)
    }
    /// What a component gives. Every other type is itself.
    pub fn plain(self) -> Ty {
        match self {
            Ty::Comp { value, .. } => value.plain(),
            t => t,
        }
    }
    /// Like `plain`, also inside records, lists and vectors.
    pub fn bare(&self) -> Ty {
        match self {
            Ty::Comp { value, .. } => value.bare(),
            Ty::List(t) => Ty::List(Box::new(t.bare())),
            Ty::Vec(n, t) => Ty::Vec(*n, Box::new(t.bare())),
            Ty::Rec(r) => Ty::Rec(r.iter().map(|(k, t)| (k.clone(), t.bare())).collect()),
            t => t.clone(),
        }
    }
    /// Known when the graph is built, with no per-tick component.
    pub fn is_static(&self) -> bool {
        match self {
            Ty::Sig(..)
            | Ty::Fam(_)
            | Ty::Op(_)
            | Ty::Channel(_)
            | Ty::Stream(_)
            | Ty::Texture(..)
            | Ty::State(_)
            | Ty::Outputs
            | Ty::Driver(_) => false,
            Ty::List(t) | Ty::Vec(_, t) => t.is_static(),
            Ty::Rec(r) => r.values().all(Ty::is_static),
            Ty::Comp { value, .. } => value.is_static(),
            _ => true,
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Unit(d) => {
                let n = d.name();
                write!(f, "{}{}", n[..1].to_uppercase(), &n[1..])
            }
            Ty::Vec(n, t) => write!(f, "(Vec {n} {t})"),
            Ty::List(t) => write!(f, "(List {t})"),
            Ty::Rec(r) => {
                write!(f, "{{")?;
                for (i, (k, t)) in r.iter().enumerate() {
                    write!(f, "{}:{k} {t}", if i > 0 { " " } else { "" })?;
                }
                write!(f, "}}")
            }
            Ty::Sig(t, d) if d == FRAME => write!(f, "(Signal {t})"),
            Ty::Sig(t, d) => write!(f, "(Signal {t} :{d})"),
            Ty::Fam(s) => write!(f, "{s}"),
            Ty::Op(c) => write!(f, "td/{c}"),
            Ty::Ref(t) => write!(f, "(Ref {t})"),
            Ty::Channel(t) => write!(f, "(Channel {t})"),
            Ty::Stream(t) => write!(f, "(Stream {t})"),
            Ty::Texture(d, x) => write!(f, "(Texture {d} {x})"),
            Ty::Menu(c, p) => write!(f, "(Menu {c} {p})"),
            Ty::OpenMenu => write!(f, "(OpenMenu Str)"),
            Ty::State(t) => write!(f, "(State {t})"),
            Ty::Resource(k) => write!(f, "(Resource {k})"),
            Ty::Opaque(k) => write!(f, "(Opaque {k})"),
            Ty::Driver(t) => write!(f, "(Driver {t})"),
            Ty::Comp { value, .. } => write!(f, "{value}"),
            Ty::Kw => write!(f, "Keyword"),
            Ty::Fn(a, r) => {
                write!(f, "(Fn [")?;
                for (i, t) in a.iter().enumerate() {
                    write!(f, "{}{t}", if i > 0 { " " } else { "" })?;
                }
                write!(f, "] {r})")
            }
            other => write!(f, "{other:?}"),
        }
    }
}

/// Parses a type form. `alias` resolves names introduced by `deftype`.
pub fn parse_type(s: &Syn, cat: &Catalog, alias: &dyn Fn(&Name) -> Option<Ty>) -> Res<Ty> {
    let sub = |x: &Syn| parse_type(x, cat, alias);
    let bad = || s.error("E210", format!("`{}` is not a type", s.print()));
    match &s.node {
        Node::Sym(n) => {
            if let Some(t) = alias(n) {
                return Ok(t);
            }
            let t = n.text.as_str();
            if let Some(d) = Dim::ALL.iter().find(|d| Ty::Unit(d.1).to_string() == t) {
                return Ok(Ty::Unit(d.1));
            }
            Ok(match t {
                "Bool" => Ty::Bool,
                "Int" => Ty::Int,
                "F32" => Ty::F32,
                "F64" => Ty::F64,
                "Str" => Ty::Str,
                "Keyword" => Ty::Kw,
                "Pulse" => Ty::Pulse,
                "OP" => Ty::Fam("OP".into()),
                _ if FAMILIES.contains(&t) => Ty::Fam(t.into()),
                _ => match t.strip_prefix("td/") {
                    Some(c) if cat.classes.contains_key(c) => Ty::Op(c.into()),
                    None if cat.classes.contains_key(t) => {
                        return Err(bad().fix(format!("the type of one class is written `td/{t}`"), Some(format!("td/{t}"))));
                    }
                    _ => return Err(bad()),
                },
            })
        }
        Node::Record(v) => Ok(Ty::Rec(v.iter().map(|(k, _, t)| Ok((k.clone(), sub(t)?))).collect::<Res<_>>()?)),
        Node::List(v) => {
            let head = v.first().and_then(Syn::sym).map(|n| n.text.as_str()).unwrap_or("");
            let word = |x: &Syn| x.sym().map(|n| n.text.clone()).ok_or_else(bad);
            Ok(match (head, v.get(1..).unwrap_or_default()) {
                ("Signal", [t]) => Ty::sig(sub(t)?),
                ("Signal", [t, d]) => Ty::Sig(Box::new(sub(t)?), d.kw().ok_or_else(bad)?.into()),
                ("List", [t]) => Ty::List(Box::new(sub(t)?)),
                ("Vec", [n, t]) => match n.node {
                    Node::Int(n) if (1..=4096).contains(&n) => Ty::Vec(n as u32, Box::new(sub(t)?)),
                    _ => return Err(n.error("E210", "vector size must be a literal between 1 and 4096")),
                },
                ("Ref", [t]) => match sub(t)? {
                    Ty::Fam(f) | Ty::Op(f) => Ty::Ref(f),
                    _ => return Err(bad()),
                },
                ("Channel", [t]) => Ty::Channel(Box::new(sub(t)?)),
                ("Stream", [t]) => Ty::Stream(Box::new(sub(t)?)),
                ("Texture", [d, x]) => Ty::Texture(word(d)?, word(x)?),
                ("Menu", [c, p]) => {
                    let (c, p) = (word(c)?, word(p)?);
                    if cat.classes.get(&c).is_none_or(|k| !k.params.contains_key(&p)) {
                        return Err(s.error("E302", format!("no parameter {c}.{p} in the catalog")));
                    }
                    Ty::Menu(c, p)
                }
                ("OpenMenu", [_]) => Ty::OpenMenu,
                ("State", [t]) => Ty::State(Box::new(sub(t)?)),
                ("Resource", [k]) => Ty::Resource(word(k)?),
                ("Opaque", [k]) => Ty::Opaque(word(k)?),
                _ => return Err(bad()),
            })
        }
        _ => Err(bad()),
    }
}

/// Module-qualified definition identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Gid {
    pub module: String,
    pub name: Name,
}

impl fmt::Display for Gid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.module, self.name.text)
    }
}

/// Restricted expression tree for generated parameter expressions.
#[derive(Clone, Debug, PartialEq)]
pub enum PyAst {
    Num(f64),
    Bin(char, Box<PyAst>, Box<PyAst>),
    Neg(Box<PyAst>),
    Call(&'static str, Vec<PyAst>),
    Property(String, String),
    Param(String, String),
    Channel(String, String),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: Kind,
    pub ty: Ty,
    pub origin: Rc<Origin>,
}

#[derive(Clone, Debug)]
pub struct OpArgs {
    pub id: Option<Expr>,
    pub inputs: Option<Expr>,
    pub params: Vec<(String, Expr)>,
    pub after: Option<Expr>,
    pub resource: Option<Expr>,
    pub content: Option<Expr>,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Bool(bool),
    Int(i64),
    F32(f32),
    F64(f64),
    Str(String),
    Kw(String),
    /// Local variable by binding depth.
    Local(usize),
    Global(Gid),
    /// Sequential bindings, state writes, result.
    Let(Vec<(String, Expr)>, Vec<Next>, Box<Expr>),
    /// Mutually visible operator bindings.
    Letrec(Vec<(String, Expr)>, Box<Expr>),
    Call(Gid, Vec<Expr>),
    Apply(Box<Expr>, Vec<Expr>),
    Builtin(&'static str, Vec<Expr>, Vec<(String, Expr)>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    For {
        xs: Box<Expr>,
        key: Box<Expr>,
        body: Box<Expr>,
    },
    Lambda(usize, Rc<Expr>),
    FnRef(Gid),
    Record(Vec<(String, Expr)>),
    List(Vec<Expr>),
    Get(Box<Expr>, String),
    Op(String, Box<OpArgs>),
    Foreign(Gid, Vec<Expr>, Option<Box<Expr>>, Vec<(String, Expr)>),
    Prev(usize),
    Outputs(Vec<(String, Expr)>),
    Iterate {
        init: Vec<(String, Expr)>,
        max: u32,
        cond: Option<Box<Expr>>,
        next: Vec<Expr>,
    },
    /// Intentional duplication with its own key.
    Clone(Box<Expr>, Box<Expr>),
    /// Everything made inside stands in a component of its own.
    Component(Box<Component>),
    TdExpr {
        reads: Vec<(String, Expr)>,
        body: PyAst,
    },
    PyExpr {
        asset: String,
        reads: Vec<Expr>,
        reason: String,
    },
}

/// A component as it is written: what it is, and the network in it.
#[derive(Clone, Debug)]
pub struct Component {
    /// `None` is the class that the target uses where the program names none.
    pub class: Option<String>,
    pub id: Option<Expr>,
    /// The program has a name for the component itself, visible in the body.
    pub bound: bool,
    /// What the component gets connectors for, in this order, whether or not the body reads it.
    pub inputs: Option<Expr>,
    pub params: Vec<(String, Expr)>,
    pub controls: Vec<Control>,
    /// Any option was written out.
    pub named: bool,
    pub body: Expr,
}

/// A custom parameter of a component, moved by a person.
#[derive(Clone, Debug)]
pub struct Control {
    /// Name in the program.
    pub binder: String,
    /// Name of the parameter, for a color without the last letter.
    pub name: String,
    pub label: String,
    pub kind: &'static str,
    pub args: Vec<Expr>,
    /// Checked options such as `help`, as the host gets them.
    pub options: Vec<(String, serde_json::Value)>,
    pub page: Option<String>,
    /// Controls in every block of a sequence.
    pub rows: Vec<Control>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Next {
    pub state: usize,
    pub value: Expr,
    pub origin: Rc<Origin>,
}

#[derive(Clone, Debug)]
pub struct StateDecl {
    pub name: String,
    pub ty: Ty,
    pub init: Expr,
    pub key: Option<String>,
    pub origin: Rc<Origin>,
}

#[derive(Clone, Debug)]
pub struct Func {
    pub params: Vec<(String, Ty)>,
    pub result: Ty,
    pub states: Vec<StateDecl>,
    pub nexts: Vec<Next>,
    pub body: Expr,
    pub span: Span,
}

/// Declared contract of a foreign code resource.
#[derive(Clone, Debug, PartialEq)]
pub struct Extern {
    pub kind: String,
    pub operator: String,
    pub asset: String,
    pub entry: Option<String>,
    pub inputs: Vec<Ty>,
    pub outputs: Vec<Ty>,
    pub uniforms: Vec<(String, Ty)>,
    /// Remaining declared options, printed form by key.
    pub options: BTreeMap<String, String>,
    pub effects: Vec<String>,
    pub reason: String,
    pub span: Span,
}

/// A checked program: every name resolved and every expression typed.
#[derive(Clone, Debug, Default)]
pub struct Unit {
    pub root: String,
    pub fns: BTreeMap<Gid, Func>,
    pub patches: BTreeMap<Gid, Func>,
    pub defs: BTreeMap<Gid, Expr>,
    pub externs: BTreeMap<Gid, Extern>,
}
