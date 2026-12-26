//! Lowering of computed values: inputs, constants, arithmetic and state.
use super::Lower;
use tdc_ir::graph::{Driver, EXTERNAL, Wire};
use tdc_ir::ir::{Atom, Binding, Rhs, StateCell};
use tdc_schema::rules::Rule;
use tdc_syntax::diag::Res;
use tdc_types::scalar::Lit;
use tdc_types::types::Ty;

/// Whether a value is one number per tick, which the scalar operations compute.
fn is_scalar(t: &Ty) -> bool {
    matches!(t, Ty::Sig(t, _) if matches!(**t, Ty::F32 | Ty::Unit(_)))
}

impl<'a> Lower<'a> {
    pub(super) fn input(&mut self, b: &Binding, name: &str) -> Res<()> {
        let fam = match &b.ty {
            Ty::Sig(..) => {
                self.note(format!("{}: `{name}` is assumed to be the first channel with one sample per tick", b.path));
                "CHOP"
            }
            Ty::Fam(f) => f,
            t => return Err(self.unsupported(b, &format!("an input of type {t}"))),
        };
        let rule = self.t.adapters.inputs.get(fam).ok_or_else(|| self.unsupported(b, &format!("an input of family {fam}")))?;
        self.rule(b, b.path.clone(), rule, vec![], "lower.interface.input").map(|_| ())
    }

    pub(super) fn external(&mut self, b: &Binding, name: &str) -> Res<()> {
        let fam = match &b.ty {
            Ty::Fam(f) => f.clone(),
            Ty::Op(c) => self.t.catalog.classes.get(c).map(|c| c.family.clone()).unwrap_or_default(),
            _ => return Err(self.unsupported(b, "this external value")),
        };
        self.g.externals.insert(name.into(), fam);
        self.map.eliminated.push((b.path.clone(), "existing operator outside the managed root; only read".into()));
        Ok(())
    }

    pub(super) fn constant(&mut self, b: &Binding, l: &Lit) -> Res<()> {
        if !is_scalar(&b.ty) {
            return Err(self.unsupported(b, &format!("a constant of type {}", b.ty)));
        }
        let pass = "lower.scalar.constant";
        let (n, r) = self.operation(b, b.path.clone(), "constant", vec![], pass)?;
        self.derived(b, n, &r.operands["value"], l.json(), pass);
        Ok(())
    }

    pub(super) fn primitive(&mut self, b: &Binding, op: &str, args: &[Atom]) -> Res<()> {
        match op {
            "cross" => self.cross(b, args),
            "black-like" => {
                let why = "state initializer; the start value of the delay operator is unconfirmed";
                self.map.eliminated.push((b.path.clone(), why.into()));
                Ok(())
            }
            "channel" => self.channel(b, args),
            _ if is_scalar(&b.ty) => self.scalar(b, op, args),
            _ => Err(self.no_operator(b, &format!("`{op}` of type {}", b.ty))),
        }
    }

    /// No operator of the adapter calculates this, but the host has Python.
    fn no_operator(&self, b: &Binding, what: &str) -> Box<tdc_syntax::diag::Diagnostic> {
        let fix = "let TouchDesigner calculate it where it is used, `:param (opaque :expression \"math.sqrt({x})\" :reads {:x x})`, or name an operator with `td/CLASS` that does it";
        self.unsupported(b, what).fix(fix, None)
    }

    fn cross(&mut self, b: &Binding, args: &[Atom]) -> Res<()> {
        let [Atom::Val(x), Atom::Val(y), k] = args else { return Err(self.unsupported(b, "`cross` of these operands")) };
        let wires = vec![Some(self.wire(*x)), Some(self.wire(*y))];
        let (n, r) = self.operation(b, b.path.clone(), "blend", wires, "lower.top.cross")?;
        let param = &r.operands["amount"];
        match k {
            Atom::Lit(l, o) => self.set(b, n, param, l, o.as_ref(), "lower.top.cross"),
            Atom::Val(v) => self.signal(b, n, param, *v, &b.origin),
        }
    }

    /// The first channel needs no operator: the value is its source. Another one is only a note for the parameter that reads it.
    fn channel(&mut self, b: &Binding, args: &[Atom]) -> Res<()> {
        let (v, other) = match args {
            [Atom::Val(v), Atom::Lit(Lit::Int(0), _)] => (v, None),
            [Atom::Val(v), Atom::Lit(Lit::Int(i), _)] if *i > 0 => (v, Some(i.to_string())),
            // A text of digits would be read as a number.
            [Atom::Val(v), Atom::Lit(Lit::Str(s), _)] if s.contains(|c: char| !c.is_ascii_digit()) => (v, Some(s.clone())),
            _ => return Err(self.unsupported(b, "selection of this channel")),
        };
        let w = self.wire(*v);
        if let Some(other) = other {
            self.picked.insert(b.id, other);
        }
        if !w.src.starts_with(EXTERNAL) {
            self.origin(b, &w.src, None, &b.origin, "lower.alias");
        }
        self.phys.insert(b.id, w);
        self.map.eliminated.push((
            b.path.clone(),
            (if self.picked.contains_key(&b.id) { "read by parameters only" } else { "alias of the first channel" }).into(),
        ));
        Ok(())
    }

    /// `state` is the id of the memory, `x` what is smoothed.
    pub(super) fn lag(&mut self, b: &Binding, state: String, x: Wire, attack: f32, release: f32) -> Res<()> {
        let pass = "lower.state.lag";
        let (n, r) = self.operation(b, b.path.clone(), "lag", vec![Some(x)], pass)?;
        self.g.nodes[n].state_id = Some(state);
        self.derived(b, n, &r.operands["attack"], Lit::F32(attack).json(), pass);
        self.derived(b, n, &r.operands["release"], Lit::F32(release).json(), pass);
        Ok(())
    }

    /// An image that is carried to the next frame.
    pub(super) fn feedback(&mut self, b: &Binding, cell: &StateCell) -> Res<()> {
        let pass = "lower.state.feedback";
        if cell.ty != Ty::Fam("TOP".into()) {
            return Err(self.unsupported(b, &format!("explicit state of type {}", cell.ty)));
        }
        if self.g.nodes.iter().any(|n| n.id == cell.id) {
            return Ok(());
        }
        let Some(Atom::Val(next)) = &cell.next else { return Err(self.unsupported(b, "a state without a computed transition")) };
        let init = if let Atom::Val(v) = cell.init { self.p.get(v) } else { None };
        let black = init.and_then(|i| match &i.rhs {
            Rhs::Prim(op, args) if op == "black-like" => Some((i, args)),
            _ => None,
        });
        let Some((init, args)) = black else { return Err(self.unsupported(b, "a state initializer other than `black-like`")) };
        // The image that the state is like gives the size, and is shown while the loop is reset.
        let like = if let Some(Atom::Val(v)) = args.first() { Some(self.wire(*v)) } else { None };
        let start = self.black_start(b, &cell.id, like)?;
        let next = self.wire(*next).src;
        let first = self.map.entries.len();
        let (n, r) = self.operation(b, cell.id.clone(), "frame-delay", vec![start], pass)?;
        self.map.entries[first].logical.push(init.path.clone());
        let param = &r.operands["source"];
        self.g.nodes[n].params.insert(param.clone(), Driver::Reference { target: next });
        self.origin(b, &cell.id, Some(format!("par.{param}")), &b.origin, pass);
        Ok(())
    }

    /// TouchDesigner shows this input in the first frame, so it has to be black itself.
    fn black_start(&mut self, b: &Binding, state: &str, like: Option<Wire>) -> Res<Option<Wire>> {
        let (Some(w), Some(k)) = (&like, self.t.black()) else { return Ok(like) };
        let pass = "lower.state.feedback";
        let id = format!("{state}/start");
        let n = self.push(b, id.clone(), &k.class, vec![Some(w.clone())], pass)?;
        for (p, v) in &k.values {
            self.derived(b, n, p, v.clone(), pass);
        }
        Ok(Some(Wire { src: id, out: 0 }))
    }

    pub(super) fn atom(&mut self, b: &Binding, i: usize, a: &Atom) -> Res<Wire> {
        match a {
            Atom::Val(v) => Ok(self.wire(*v)),
            Atom::Lit(l, src) => {
                let id = format!("{}/const{i}", b.path);
                let pass = "lower.scalar.constant";
                let (n, r) = self.operation(b, id.clone(), "constant", vec![], pass)?;
                self.set(b, n, &r.operands["value"], l, src.as_ref(), pass)?;
                Ok(Wire { src: id, out: 0 })
            }
        }
    }

    fn math(&mut self, b: &Binding, args: &[&Atom], op: &str, pass: &str) -> Res<(usize, &'a Rule)> {
        let inputs = args.iter().enumerate().map(|(i, a)| self.atom(b, i, a).map(Some)).collect::<Res<_>>()?;
        self.operation(b, b.path.clone(), op, inputs, pass)
    }

    pub(super) fn scalar(&mut self, b: &Binding, op: &str, args: &[Atom]) -> Res<()> {
        use Atom::{Lit as L, Val};
        match (op, args) {
            ("*", [x @ Val(_), L(k, o)] | [L(k, o), x @ Val(_)]) => {
                let pass = "lower.scalar.mul_const";
                let (n, r) = self.math(b, &[x], "scale", pass)?;
                self.set(b, n, &r.operands["factor"], k, o.as_ref(), pass)
            }
            ("+", [x @ Val(_), L(k, o)] | [L(k, o), x @ Val(_)]) => {
                let pass = "lower.scalar.add_const";
                let (n, r) = self.math(b, &[x], "offset", pass)?;
                self.set(b, n, &r.operands["amount"], k, o.as_ref(), pass)
            }
            // x - k equals x + (-k) exactly; the edited value is not the literal itself.
            ("-", [x @ Val(_), L(Lit::F32(k), _)]) => {
                let pass = "lower.scalar.sub_const";
                let (n, r) = self.math(b, &[x], "offset", pass)?;
                self.derived(b, n, &r.operands["amount"], Lit::F32(-k).json(), pass);
                Ok(())
            }
            ("clamp", [Val(x), L(lo, lo_at), L(hi, hi_at)]) => {
                let pass = "lower.scalar.clamp";
                let (n, r) = self.operation(b, b.path.clone(), "clamp", vec![Some(self.wire(*x))], pass)?;
                self.set(b, n, &r.operands["low"], lo, lo_at.as_ref(), pass)?;
                self.set(b, n, &r.operands["high"], hi, hi_at.as_ref(), pass)
            }
            _ => {
                let (operation, pass) = match (op, args.len()) {
                    ("+", 2) => ("add", "lower.scalar.add"),
                    ("-", 2) => ("subtract", "lower.scalar.sub"),
                    ("*", 2) => ("multiply", "lower.scalar.mul"),
                    ("/", 2) => ("divide", "lower.scalar.div"),
                    ("min", 2) => ("minimum", "lower.scalar.extremum"),
                    ("max", 2) => ("maximum", "lower.scalar.extremum"),
                    ("abs", 1) => ("absolute", "lower.scalar.abs"),
                    ("neg", 1) => ("negate", "lower.scalar.neg"),
                    _ => return Err(self.no_operator(b, &format!("`{op}` with these operands"))),
                };
                self.math(b, &args.iter().collect::<Vec<_>>(), operation, pass).map(|_| ())
            }
        }
    }
}
