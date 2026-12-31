//! Logical IR: administrative normal form with explicit state, effects and provenance.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use tdc_syntax::diag::Span;
use tdc_syntax::syntax::Origin;
use tdc_types::scalar::Lit;
use tdc_types::types::{PyAst, Ty};

pub type VId = usize;

#[derive(Clone, Debug)]
pub enum Atom {
    Val(VId),
    /// A literal, with its source form when it was written directly at the use.
    Lit(Lit, Option<Rc<Origin>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortRef {
    pub node: VId,
    pub out: u32,
}

/// Desired state of one native parameter.
#[derive(Clone, Debug)]
pub enum PVal {
    Set(Atom),
    Ref(VId),
    /// Several operators in one parameter, in order.
    Refs(Vec<VId>),
    /// The same, one or several, where at least one is `(direct x)`: the parameter names that operator itself, past the borders of components.
    Direct(Vec<(VId, bool)>),
    KeepObserved,
    ResetToDefault,
    TdExpr {
        reads: Vec<(String, VId)>,
        body: PyAst,
    },
    PyExpr {
        asset: String,
        reads: Vec<(VId, String)>,
        reason: String,
    },
    Bind {
        target: VId,
        param: String,
    },
    /// An expression, or with `bind` a bind, as the host writes it. The compiler passes it on and knows nothing about it but the operators that
    /// `reads` declares: `{key}` in the text stands for one of them.
    Opaque {
        bind: bool,
        text: String,
        reads: Vec<(String, VId)>,
    },
    /// A channel that the host exports to the parameter.
    Export(VId),
    Pulse,
}

/// Content of an operator that the program writes itself. A table has a tab between cells and a line for each row.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(String),
    Asset(String),
}

#[derive(Clone, Debug)]
pub struct Native {
    pub class: String,
    pub inputs: Vec<Option<PortRef>>,
    pub params: Vec<(String, PVal, Rc<Origin>)>,
    pub after: Vec<VId>,
    pub resource: Option<String>,
    pub content: Option<Content>,
}

#[derive(Clone, Debug)]
pub enum Rhs {
    Input(String),
    External(String),
    /// A value that the optimizer computed. Elaboration never emits it.
    Const(Lit),
    Prim(String, Vec<Atom>),
    Lag {
        state: usize,
        input: Atom,
        attack: f32,
        release: f32,
    },
    ReadPrev(usize),
    Native(Native),
    /// Bounded in-tick loop with block arguments, condition, carry and yield.
    Region {
        max: u32,
        init: Vec<Atom>,
        params: Vec<VId>,
        body: Vec<Binding>,
        cond: Option<Atom>,
        yields: Vec<Atom>,
    },
    /// Result `index` of a region.
    Project(VId, usize),
    /// Block argument of the enclosing region.
    Argument,
    /// Placeholder of a `rec` binder. Never present in a finished program.
    Forward,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub id: VId,
    pub path: String,
    pub ty: Ty,
    pub effects: Vec<String>,
    pub rhs: Rhs,
    pub origin: Rc<Origin>,
    /// Call sites from the patch down to the defining function.
    pub calls: Vec<Span>,
}

#[derive(Clone, Debug)]
pub struct StateCell {
    pub id: String,
    pub ty: Ty,
    pub init: Atom,
    /// `None` for cells updated by a stateful primitive.
    pub next: Option<Atom>,
    pub implicit: bool,
    pub origin: Rc<Origin>,
}

#[derive(Clone, Debug)]
pub enum Out {
    Atom(Atom),
    Port(PortRef),
    /// Collection without an export strategy: valid logically, not applicable natively.
    List(Vec<Out>),
    /// Collection exported as separate, stably named ports.
    Ports(Vec<VId>),
    Data(Value),
}

#[derive(Clone, Debug)]
pub struct Program {
    pub module: String,
    pub patch: String,
    pub bindings: Vec<Binding>,
    pub states: Vec<StateCell>,
    pub outputs: Vec<(String, Out)>,
    /// External operators that the author declares to read nothing from this program. Not proved.
    pub independent: BTreeSet<String>,
    /// Where each component is written, by its path, and the calls that lead there.
    pub components: BTreeMap<String, (Rc<Origin>, Vec<Span>)>,
    /// Static evaluation steps spent.
    pub steps: usize,
}

/// How a value is read. Decides whether another equal value may take its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseKind {
    /// Operand of a primitive, a lag or a loop: only the value matters.
    Operand,
    /// Drives a parameter or a uniform: the value matters, and it must stay a signal.
    Driver,
    /// Wire into an operator.
    Wire,
    /// The operator itself is named: a reference, bind, expression read or `:after`.
    Operator,
    /// Initial value or next value of a state cell.
    State,
    /// Output of the patch.
    Public,
}

/// One place that names a value.
pub enum Slot<'a> {
    Atom(&'a mut Atom),
    Port(&'a mut PortRef),
    Id(&'a mut VId),
}

impl Slot<'_> {
    pub fn id(&self) -> Option<VId> {
        match self {
            Slot::Atom(Atom::Val(v)) => Some(*v),
            Slot::Atom(_) => None,
            Slot::Port(p) => Some(p.node),
            Slot::Id(v) => Some(**v),
        }
    }
}

pub type Visitor<'a> = dyn FnMut(UseKind, Slot<'_>) + 'a;

impl PVal {
    /// The operators that a parameter names, by `ref` or `direct`, in order.
    pub fn references(&self) -> Vec<VId> {
        match self {
            PVal::Ref(v) => vec![*v],
            PVal::Refs(all) => all.clone(),
            PVal::Direct(all) => all.iter().map(|v| v.0).collect(),
            _ => vec![],
        }
    }

    /// The operator of a parameter that names a single one.
    pub fn named(&self) -> Option<VId> {
        if let [one] = self.references()[..] { Some(one) } else { None }
    }

    pub fn visit(&mut self, f: &mut Visitor) {
        use UseKind::*;
        match self {
            PVal::Set(a) => f(Driver, Slot::Atom(a)),
            PVal::Ref(v) | PVal::Bind { target: v, .. } | PVal::Export(v) => f(Operator, Slot::Id(v)),
            PVal::Refs(v) => v.iter_mut().for_each(|v| f(Operator, Slot::Id(v))),
            PVal::Direct(v) => v.iter_mut().for_each(|v| f(Operator, Slot::Id(&mut v.0))),
            PVal::TdExpr { reads, .. } | PVal::Opaque { reads, .. } => reads.iter_mut().for_each(|r| f(Operator, Slot::Id(&mut r.1))),
            PVal::PyExpr { reads, .. } => reads.iter_mut().for_each(|r| f(Operator, Slot::Id(&mut r.0))),
            PVal::KeepObserved | PVal::ResetToDefault | PVal::Pulse => {}
        }
    }
}

impl Rhs {
    /// Visits every use of a value, loop bodies included. Definitions are not uses.
    pub fn visit(&mut self, f: &mut Visitor) {
        use UseKind::*;
        match self {
            Rhs::Prim(_, a) => a.iter_mut().for_each(|a| f(Operand, Slot::Atom(a))),
            Rhs::Lag { input, .. } => f(Operand, Slot::Atom(input)),
            Rhs::Native(n) => {
                n.inputs.iter_mut().flatten().for_each(|p| f(Wire, Slot::Port(p)));
                n.after.iter_mut().for_each(|v| f(Operator, Slot::Id(v)));
                n.params.iter_mut().for_each(|p| p.1.visit(f));
            }
            Rhs::Region { init, body, cond, yields, .. } => {
                init.iter_mut().chain(cond).chain(yields).for_each(|a| f(Operand, Slot::Atom(a)));
                body.iter_mut().for_each(|b| b.rhs.visit(f));
            }
            Rhs::Project(v, _) => f(Operand, Slot::Id(v)),
            Rhs::Input(_) | Rhs::External(_) | Rhs::Const(_) | Rhs::ReadPrev(_) | Rhs::Argument | Rhs::Forward => {}
        }
    }
}

impl Out {
    fn visit(&mut self, f: &mut Visitor) {
        match self {
            Out::Atom(a) => f(UseKind::Public, Slot::Atom(a)),
            Out::Port(p) => f(UseKind::Public, Slot::Port(p)),
            Out::List(v) => v.iter_mut().for_each(|o| o.visit(f)),
            Out::Ports(v) => v.iter_mut().for_each(|v| f(UseKind::Public, Slot::Id(v))),
            Out::Data(_) => {}
        }
    }
}

fn atom(p: &Program, a: &Atom) -> Value {
    match a {
        Atom::Val(v) => json!({"ref": p.path(*v)}),
        Atom::Lit(l, _) => l.json(),
    }
}

impl Program {
    /// Every `(direct x)`: the path of the operator that says it, the parameter, and the place in its list.
    pub fn named_directly(&self) -> BTreeSet<(String, String, usize)> {
        let mut all = BTreeSet::new();
        for b in &self.bindings {
            let Rhs::Native(n) = &b.rhs else { continue };
            for (k, v, _) in &n.params {
                let PVal::Direct(v) = v else { continue };
                all.extend(v.iter().enumerate().filter(|x| x.1.1).map(|(i, _)| (b.path.clone(), k.clone(), i)));
            }
        }
        all
    }

    /// Visits every use of a value in bindings, state cells and outputs.
    pub fn visit(&mut self, f: &mut Visitor) {
        self.bindings.iter_mut().for_each(|b| b.rhs.visit(f));
        for s in &mut self.states {
            std::iter::once(&mut s.init).chain(&mut s.next).for_each(|a| f(UseKind::State, Slot::Atom(a)));
        }
        self.outputs.iter_mut().for_each(|o| o.1.visit(f));
    }

    /// Gives every value a dense identifier again: its index, and loop values after all others.
    /// `at` maps an old top-level identifier to the new one.
    pub fn renumber(&mut self, at: &dyn Fn(VId) -> VId) {
        let mut inner = BTreeMap::new();
        let mut next = self.bindings.len();
        for (i, b) in self.bindings.iter_mut().enumerate() {
            b.id = i;
            if let Rhs::Region { params, body, .. } = &mut b.rhs {
                for x in body.iter_mut() {
                    inner.insert(x.id, next);
                    x.id = next;
                    next += 1;
                }
                params.iter_mut().for_each(|p| *p = inner[p]);
            }
        }
        let map = |v: &mut VId| *v = inner.get(v).copied().unwrap_or_else(|| at(*v));
        self.visit(&mut |_, s| match s {
            Slot::Atom(Atom::Val(v)) | Slot::Id(v) => map(v),
            Slot::Port(p) => map(&mut p.node),
            Slot::Atom(Atom::Lit(..)) => {}
        });
    }

    /// Removes the values that `keep` leaves out. Nothing that stays may still name one of them.
    pub fn retain(&mut self, keep: &[bool]) {
        let (new, kept) = crate::kernel::live::renumber(keep);
        let mut old: Vec<Option<Binding>> = std::mem::take(&mut self.bindings).into_iter().map(Some).collect();
        self.bindings = kept.iter().map(|i| old[*i].take().expect("kept once")).collect();
        self.renumber(&|v| new[v]);
    }

    pub fn get(&self, v: VId) -> Option<&Binding> {
        self.bindings.get(v).filter(|b| b.id == v).or_else(|| {
            self.bindings.iter().find_map(|b| if let Rhs::Region { body, .. } = &b.rhs { body.iter().find(|x| x.id == v) } else { None })
        })
    }

    pub fn path(&self, v: VId) -> String {
        self.get(v).map_or_else(|| format!("%{v}"), |b| b.path.clone())
    }

    /// Location-independent canonical form. Source positions do not affect it.
    pub fn canonical(&self) -> Value {
        let mut v = json!({"module": self.module, "patch": self.patch});
        // Moved in, because the macro would copy every value.
        v["bindings"] = self.bindings.iter().map(|b| self.binding(b)).collect();
        v["states"] = self.canonical_states();
        v["outputs"] = self.canonical_outputs();
        v
    }

    pub fn canonical_states(&self) -> Value {
        self.states.iter().map(|s| json!({"id": s.id, "type": s.ty.to_string(), "init": atom(self, &s.init), "next": s.next.as_ref().map(|n| atom(self, n)), "implicit": s.implicit})).collect()
    }

    pub fn canonical_outputs(&self) -> Value {
        self.outputs.iter().map(|(k, o)| json!([k, self.out(o)])).collect()
    }

    fn out(&self, o: &Out) -> Value {
        match o {
            Out::Atom(a) => atom(self, a),
            Out::Port(p) => json!({"ref": self.path(p.node), "out": p.out}),
            Out::List(v) => json!({"collection": v.iter().map(|x| self.out(x)).collect::<Vec<_>>()}),
            Out::Ports(v) => json!({"ports": v.iter().map(|x| self.path(*x)).collect::<Vec<_>>()}),
            Out::Data(v) => v.clone(),
        }
    }

    pub fn binding(&self, b: &Binding) -> Value {
        let at = |a: &Atom| atom(self, a);
        let port = |p: &PortRef| json!({"ref": self.path(p.node), "out": p.out});
        let rhs = match &b.rhs {
            Rhs::Input(n) => json!({"input": n}),
            Rhs::External(n) => json!({"external": n}),
            Rhs::Const(l) => json!({"const": l.json()}),
            Rhs::Prim(op, a) => json!({"prim": op, "args": a.iter().map(at).collect::<Vec<_>>()}),
            Rhs::Lag { state, input, attack, release } => {
                json!({"lag": at(input), "state": self.states[*state].id, "attack": Lit::F32(*attack).json(), "release": Lit::F32(*release).json()})
            }
            Rhs::ReadPrev(s) => json!({"prev": self.states[*s].id}),
            Rhs::Native(n) => {
                let mut v = json!({
                    "op": n.class,
                    "inputs": n.inputs.iter().map(|i| i.as_ref().map(port)).collect::<Vec<_>>(),
                    "params": n.params.iter().map(|(k, v, _)| json!([k, self.pval(v)])).collect::<Vec<_>>(),
                    "after": n.after.iter().map(|v| self.path(*v)).collect::<Vec<_>>(),
                    "resource": n.resource,
                });
                match &n.content {
                    None => {}
                    Some(Content::Text(t)) => v["content"] = json!(t),
                    Some(Content::Asset(a)) => v["content"] = json!({"asset": a}),
                }
                v
            }
            Rhs::Region { max, init, params, body, cond, yields } => json!({
                "region": {"max": max, "init": init.iter().map(at).collect::<Vec<_>>(), "params": params.iter().map(|p| self.path(*p)).collect::<Vec<_>>(),
                "body": body.iter().filter(|b| !matches!(b.rhs, Rhs::Argument)).map(|b| self.binding(b)).collect::<Vec<_>>(),
                "while": cond.as_ref().map(at), "yield": yields.iter().map(at).collect::<Vec<_>>()},
            }),
            Rhs::Project(v, i) => json!({"result": i, "of": self.path(*v)}),
            Rhs::Argument => json!("argument"),
            Rhs::Forward => json!("forward"),
        };
        let mut v = json!({"id": b.path, "type": b.ty.to_string(), "effects": b.effects});
        v["rhs"] = rhs;
        v
    }

    fn pval(&self, v: &PVal) -> Value {
        match v {
            PVal::Set(a) => json!({"set": atom(self, a)}),
            PVal::Ref(v) => json!({"op": self.path(*v)}),
            PVal::Refs(v) => json!({"ops": v.iter().map(|v| self.path(*v)).collect::<Vec<_>>()}),
            PVal::Direct(v) => {
                json!({"ops": v.iter().map(|v| self.path(v.0)).collect::<Vec<_>>(), "direct": v.iter().map(|v| v.1).collect::<Vec<_>>()})
            }
            PVal::KeepObserved => json!("keep-observed"),
            PVal::ResetToDefault => json!("reset-to-default"),
            PVal::TdExpr { reads, body } => {
                json!({"td-expr": crate::contracts::render(body, &|k| format!("${k}")), "reads": reads.iter().map(|(k, v)| json!([k, self.path(*v)])).collect::<Vec<_>>()})
            }
            PVal::PyExpr { asset, reads, reason } => {
                json!({"py-expr": asset, "reason": reason, "reads": reads.iter().map(|(v, p)| json!([self.path(*v), p])).collect::<Vec<_>>()})
            }
            PVal::Bind { target, param } => json!({"bind": [self.path(*target), param]}),
            PVal::Opaque { bind, text, reads } => {
                let mut v = json!({"opaque": if *bind { "bind" } else { "expression" }, "text": text});
                if !reads.is_empty() {
                    v["reads"] = reads.iter().map(|(k, v)| json!([k, self.path(*v)])).collect();
                }
                v
            }
            PVal::Export(v) => json!({"export": self.path(*v)}),
            PVal::Pulse => json!("pulse"),
        }
    }

    /// Readable ANF listing.
    pub fn listing(&self) -> String {
        let short = |v: &Value| match v {
            Value::Object(o) if o.contains_key("ref") => {
                o["ref"].as_str().unwrap_or("?").to_string()
                    + &o.get("out").and_then(Value::as_u64).filter(|n| *n > 0).map_or(String::new(), |n| format!("#{n}"))
            }
            v => v.to_string(),
        };
        let mut s = String::new();
        for c in &self.states {
            s += &format!("state {} : {} = {}\n", c.id, c.ty, short(&atom(self, &c.init)));
        }
        for b in &self.bindings {
            let rhs = match &b.rhs {
                Rhs::Prim(op, a) => format!("{op}({})", a.iter().map(|x| short(&atom(self, x))).collect::<Vec<_>>().join(", ")),
                Rhs::Lag { state, input, attack, release } => {
                    format!("lag({}, {attack}s, {release}s) [state={}]", short(&atom(self, input)), self.states[*state].id)
                }
                Rhs::ReadPrev(i) => format!("prev({})", self.states[*i].id),
                Rhs::Const(l) => l.to_string(),
                Rhs::Input(n) => format!("input {n}"),
                Rhs::External(n) => format!("external {n:?}"),
                Rhs::Native(n) => format!(
                    "td/{}([{}]; {})",
                    n.class,
                    n.inputs.iter().map(|i| i.as_ref().map_or("none".into(), |p| self.path(p.node))).collect::<Vec<_>>().join(", "),
                    n.params.iter().map(|(k, v, _)| format!("{k}={}", self.pval(v))).collect::<Vec<_>>().join(", ")
                ),
                _ => self.binding(b)["rhs"].to_string(),
            };
            s += &format!("{} : {} = {rhs}\n", b.path, b.ty);
        }
        for c in self.states.iter().filter(|c| c.next.is_some()) {
            s += &format!("next {} = {}\n", c.id, short(&atom(self, c.next.as_ref().expect("filtered"))));
        }
        for (k, o) in &self.outputs {
            s += &format!("output {k} = {}\n", short(&self.out(o)));
        }
        s
    }
}

/// Escapes one path segment so that separators inside names stay unambiguous.
pub fn escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '%' | '/' | ':' | '@' => o.push_str(&format!("%{:02X}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

/// Path of the value with this id in a scope. An id that begins with `/` is a path itself, written like the identities in a plan.
pub fn below(scope: &str, id: &str) -> String {
    match id.strip_prefix('/') {
        Some(path) => format!("{scope}/{path}"),
        None => format!("{scope}/{}", escape(id)),
    }
}

pub fn unescape(s: &str) -> String {
    s.replace("%2F", "/").replace("%3A", ":").replace("%40", "@").replace("%25", "%")
}
