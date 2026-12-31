//! Whether a type fits the place where it is used, and what two types have in common.
use super::Checker;
use tdc_schema::resolve::Fit;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::Syn;
use tdc_types::types::*;

/// Advice where an operator is meant and a reference stands.
pub(crate) const BARE: &str = "write the operator itself, without `ref` or `direct` around it";

/// Advice where a plain value is expected and a control stands.
const LIVE: &str = "a function cannot take a control or another live expression: write a macro, `(define-syntax name (syntax-rules () ((_ x) ...)))`, which puts it where it is used, or give the component in the function a control of its own and set that, `(with (name) :control x)`";

impl Checker<'_> {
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
            let unknown = match (&e.ty, t) {
                // Here the component itself is meant. Only a place that wants something else reads its output.
                (_, Ty::Fam(f)) if f == "COMP" => None,
                (Ty::Op(c), Ty::Fam(_)) if !self.target.gives(c) => Some(c.as_str()),
                (Ty::Fam(f), Ty::Fam(_)) if f == "COMP" => Some("this component"),
                _ => None,
            };
            if let Some(c) = unknown {
                self.warnings
                    .push(*s.locate(Diagnostic::warning("W312", format!("whether {c} has an output is not known; output 0 is assumed"))));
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
        d = match (&e.ty, t) {
            (Ty::Ref(_), Ty::Op(_) | Ty::Fam(_)) => d.fix(BARE, None),
            (Ty::Driver(x), Ty::Bool | Ty::Int | Ty::F32 | Ty::F64 | Ty::Str | Ty::Unit(_) | Ty::Sig(..))
                if !matches!(**x, Ty::Opaque(_)) =>
            {
                d.fix(LIVE, None)
            }
            (Ty::Ref(_), Ty::Opaque(p)) if p == "param" => d.fix("name one parameter of it: `(param (ref x) :Name)`", None),
            _ => d,
        };
        Err(s.locate(d))
    }

    pub(crate) fn fits(&self, a: &Ty, b: &Ty) -> bool {
        let family = |c: &str| self.target.catalog.classes.get(c).map(|k| k.family.clone());
        match (a, b) {
            _ if a == b => true,
            (Ty::Comp { class: c, custom: m, own: p, value: x }, Ty::Comp { class: d, custom: n, own: q, value: y }) => {
                m <= n && q.iter().all(|(k, v)| p.get(k) == Some(v)) && self.target.catalog.is_a(c, d) && self.fits(x, y)
            }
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
            (Ty::Comp { class, value, .. }, Ty::Ref(w)) => matches!(&**value, Ty::Ref(_)) && self.target.catalog.is_a(class, w),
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
        // One of two components is still a component, so a reference to it can still mean either.
        if let (Ty::Comp { class: c, custom: m, own: p, value: x }, Ty::Comp { class: d, custom: n, own: q, value: y }) = (a, b)
            && let Some(value) = self.join(x, y)
        {
            let class = if c == d { c.clone() } else { "COMP".into() };
            // Only what both have can be meant for whichever it is.
            let own = p.iter().filter(|(k, v)| q.get(*k) == Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
            return Some(Ty::Comp { class, custom: *m || *n, own: std::rc::Rc::new(own), value: Box::new(value) });
        }
        // Other values that hold components have only what those give in common.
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
}
