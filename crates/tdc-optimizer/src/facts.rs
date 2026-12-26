//! Facts about the values of one program: who reads them, and what lies behind them.
use tdc_ir::ir::*;
use tdc_ir::kernel::rank::accept_temporal;
use tdc_ir::validate::dependencies;
use tdc_schema::schema::Target;
use tdc_types::types::Ty;

/// How the readers of one value use it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Readers {
    pub count: usize,
    pub drives: bool,
    /// First reader that needs this very operator, with the reason.
    pub needs: Option<&'static str>,
}

impl Readers {
    fn add(&mut self, k: UseKind) {
        self.count += 1;
        let why = match k {
            UseKind::Operand => return,
            UseKind::Driver => {
                self.drives = true;
                return;
            }
            UseKind::Wire => "it is wired into an operator",
            UseKind::Operator => "its operator is referenced by name",
            UseKind::State => "a state cell depends on it",
            UseKind::Public => "it is an output of the patch",
        };
        self.needs.get_or_insert(why);
    }

    /// The readers of a replaced value now read its replacement.
    pub(crate) fn join(&mut self, other: Readers) {
        self.count += other.count;
        self.drives |= other.drives;
        self.needs = self.needs.or(other.needs);
    }
}

pub(crate) struct Facts {
    pub readers: Vec<Readers>,
    /// Pure, defined for every input, and free of operators, state and external values all the way down.
    pub disposable: Vec<bool>,
}

pub(crate) fn scalar(t: &Ty) -> &Ty {
    if let Ty::Sig(t, _) = t { t } else { t }
}

/// Defined for every operand of the right type. Integer arithmetic can overflow, `int` can fail to fit.
fn total(op: &str, a: &[Atom], ty: &Ty) -> bool {
    match op {
        "+" | "-" | "*" | "/" | "mod" | "neg" | "abs" => matches!(scalar(ty), Ty::F32 | Ty::F64 | Ty::Unit(_)),
        "clamp" => matches!(a, [_, Atom::Lit(..), Atom::Lit(..)]),
        "min" | "max" | "floor" | "sqrt" | "select" | "f32" | "f64" | "and" | "or" | "not" => true,
        "<" | "<=" | ">" | ">=" | "=" | "not=" => true,
        "sin-cycle" | "cos-cycle" | "sin-rad" | "cos-rad" | "sin-deg" | "cos-deg" => true,
        _ => false,
    }
}

fn harmless(b: &Binding) -> bool {
    match &b.rhs {
        Rhs::Input(_) | Rhs::Const(_) => true,
        Rhs::Prim(op, a) => b.effects.is_empty() && total(op, a, &b.ty),
        Rhs::Region { body, .. } => body.iter().all(|x| matches!(x.rhs, Rhs::Argument) || harmless(x)),
        Rhs::Project(..) => true,
        _ => false,
    }
}

impl Facts {
    pub(crate) fn of(p: &mut Program, t: &Target) -> Facts {
        let n = p.bindings.len();
        let mut readers = vec![Readers::default(); n];
        p.visit(&mut |k, s| {
            // Values inside a loop body are not listed: the loop is replaced as a whole or not at all.
            if let Some(r) = s.id().and_then(|v| readers.get_mut(v)) {
                r.add(k);
            }
        });
        let deps = dependencies(p, t);
        let mut from = vec![vec![]; n];
        deps.iter().for_each(|d| from[d.to].push(d.from));
        let mut disposable = vec![false; n];
        // A program with a cycle never gets here; without ranks nothing counts as disposable.
        if let Some(ranks) = accept_temporal(n, &deps) {
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by_key(|i| ranks[*i]);
            for i in order {
                disposable[i] = harmless(&p.bindings[i]) && from[i].iter().all(|d| disposable[*d]);
            }
        }
        Facts { readers, disposable }
    }

    pub(crate) fn droppable(&self, a: &Atom) -> bool {
        if let Atom::Val(v) = a { self.disposable.get(*v).copied().unwrap_or(false) } else { true }
    }
}
