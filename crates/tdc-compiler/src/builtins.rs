//! Built-in functions: one row per function with its arguments, its typing rule and its evaluation. A group of functions has a module of its
//! own, where the rules of the checker stand next to those of the elaborator.
use crate::check::{Checker, split_args};
use crate::elab::{Elab, V};
use tdc_ir::ir::{Atom, VId};
use tdc_schema::schema::nearest;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::Syn;
use tdc_types::scalar::Lit;
use tdc_types::types::*;

mod lists;
mod numbers;
mod operators;
mod signals;
mod units;

pub(crate) use operators::{component, own_of};

/// Keywords that the function checks itself.
const ANY: &[&str] = &["*"];

type Check = fn(&mut Checker, &Call) -> Res<Expr>;
type Eval = fn(&mut Elab, Use, &mut Vec<V>) -> Res<V>;

pub(crate) struct Builtin {
    name: &'static str,
    /// Least and greatest number of positional arguments.
    arity: (usize, usize),
    keywords: &'static [&'static str],
    check: Check,
    eval: Eval,
    /// Evaluates its operands on its own, from `Use::args`. `Use::v` is empty then, so `eval` must not call the methods of `Use`, which read it.
    lazy: bool,
}

const fn row(name: &'static str, least: usize, most: usize, keywords: &'static [&'static str], check: Check, eval: Eval) -> Builtin {
    Builtin { name, arity: (least, most), keywords, check, eval, lazy: false }
}

const MANY: usize = usize::MAX;

const TABLE: &[Builtin] = &[
    row("+", 2, MANY, &[], numbers::arithmetic, numbers::fold_operands),
    row("-", 1, MANY, &[], numbers::arithmetic, numbers::fold_operands),
    row("*", 2, MANY, &[], numbers::arithmetic, numbers::fold_operands),
    row("/", 2, 2, &[], numbers::arithmetic, numbers::fold_operands),
    row("min", 2, MANY, &[], numbers::arithmetic, numbers::fold_operands),
    row("max", 2, MANY, &[], numbers::arithmetic, numbers::fold_operands),
    row("mod", 2, 2, &[], numbers::arithmetic, numbers::fold_operands),
    row("abs", 1, 1, &[], numbers::number, numbers::primitive),
    row("neg", 1, 1, &[], numbers::number, numbers::primitive),
    row("floor", 1, 1, &[], numbers::floating, numbers::primitive),
    row("sqrt", 1, 1, &[], numbers::floating, numbers::primitive),
    row("clamp", 3, 3, &[], numbers::number, numbers::primitive),
    row("sin-cycle", 1, 1, &[], numbers::trigonometric, numbers::primitive),
    row("cos-cycle", 1, 1, &[], numbers::trigonometric, numbers::primitive),
    row("sin-rad", 1, 1, &[], numbers::trigonometric, numbers::primitive),
    row("cos-rad", 1, 1, &[], numbers::trigonometric, numbers::primitive),
    row("sin-deg", 1, 1, &[], numbers::trigonometric, numbers::primitive),
    row("cos-deg", 1, 1, &[], numbers::trigonometric, numbers::primitive),
    row("<", 2, 2, &[], numbers::order, numbers::primitive),
    row("<=", 2, 2, &[], numbers::order, numbers::primitive),
    row(">", 2, 2, &[], numbers::order, numbers::primitive),
    row(">=", 2, 2, &[], numbers::order, numbers::primitive),
    row("=", 2, 2, &[], numbers::equality, numbers::primitive),
    row("not=", 2, 2, &[], numbers::equality, numbers::primitive),
    row("and", 2, MANY, &[], numbers::logic, numbers::fold_operands),
    row("or", 2, MANY, &[], numbers::logic, numbers::fold_operands),
    row("not", 1, 1, &[], numbers::logic, numbers::primitive),
    row("select", 3, 3, &[], numbers::select, numbers::primitive),
    row("lag", 1, 1, &["key", "attack", "release"], signals::lag, signals::eval_lag),
    row("resample", 1, 1, &["to", "policy"], signals::resample, signals::eval_policy),
    row("f32", 1, 1, &[], numbers::conversion, numbers::primitive),
    row("f64", 1, 1, &[], numbers::conversion, numbers::primitive),
    row("int", 1, 1, &[], numbers::conversion, numbers::primitive),
    row("str", 0, MANY, &[], numbers::text, numbers::eval_text),
    row("range", 1, 2, &[], lists::range, lists::eval_range),
    row("map", 2, 2, &[], lists::map, lists::eval_map),
    row("filter", 2, 2, &[], lists::filter, lists::eval_filter),
    row("fold", 3, 3, &[], lists::fold, lists::eval_fold),
    row("zip", 2, 2, &[], lists::zip, lists::eval_zip),
    row("sort-by", 2, 2, &[], lists::sort_by, lists::eval_sort_by),
    row("concat", 1, MANY, &[], lists::concat, lists::eval_concat),
    row("reverse", 1, 1, &[], lists::reverse, lists::eval_reverse),
    row("count", 1, 1, &[], lists::count, lists::eval_count),
    row("at", 2, 2, &[], lists::at, lists::eval_at),
    row("seconds", 1, 1, &[], units::quantity, units::eval_quantity),
    row("frames", 1, 1, &[], units::quantity, units::eval_quantity),
    row("samples", 1, 1, &[], units::quantity, units::eval_quantity),
    row("hz", 1, 1, &[], units::quantity, units::eval_quantity),
    row("degrees", 1, 1, &[], units::quantity, units::eval_quantity),
    row("radians", 1, 1, &[], units::quantity, units::eval_quantity),
    row("cycles", 1, 1, &[], units::quantity, units::eval_quantity),
    row("to-seconds", 1, 1, &["rate"], units::to_seconds, units::eval_to_seconds),
    row("to-radians", 1, 1, &[], units::to_angle, units::eval_to_angle),
    row("to-degrees", 1, 1, &[], units::to_angle, units::eval_to_angle),
    row("to-cycles", 1, 1, &[], units::to_angle, units::eval_to_angle),
    row("magnitude", 1, 1, &[], units::magnitude, units::eval_magnitude),
    row("port", 2, 2, &[], operators::port, operators::eval_port),
    Builtin { lazy: true, ..row("ref", 1, 1, &[], operators::reference, operators::eval_reference) },
    Builtin { lazy: true, ..row("direct", 1, 1, &[], operators::direct, operators::eval_direct) },
    row("param", 2, 2, &[], operators::param, operators::eval_param),
    Builtin { lazy: true, ..row("with", 1, 1, ANY, operators::with, operators::eval_with) },
    row("channel", 2, 2, &[], signals::channel, signals::eval_channel),
    row("reduce", 1, 1, &["policy"], signals::reduce, signals::eval_policy),
    row("cross", 2, 2, &["amount"], operators::cross, operators::eval_image),
    row("black-like", 1, 1, &[], operators::black_like, operators::eval_image),
    row("external", 2, 2, &["reads"], operators::external, operators::eval_external),
    row("none", 0, 0, &[], operators::none, operators::eval_none),
    row("keep-observed", 0, 0, &[], operators::parameter_state, operators::eval_parameter_state),
    row("reset-to-default", 0, 0, &[], operators::parameter_state, operators::eval_parameter_state),
    row("bind", 1, 1, &[], operators::bind, operators::eval_bind),
    row("opaque", 0, 0, &["expression", "bind", "reads"], operators::opaque, operators::eval_opaque),
    row("export", 1, 1, &[], operators::export, operators::eval_export),
    row("pulse", 0, 0, &[], operators::pulse, operators::eval_pulse),
    row("separate-ports", 1, 1, &[], operators::separate_ports, operators::eval_separate_ports),
    row("op-class", 1, 1, &[], operators::op_text, operators::eval_op_text),
    row("op-family", 1, 1, &[], operators::op_text, operators::eval_op_text),
    row("op-id", 1, 1, &[], operators::op_text, operators::eval_op_text),
    row("class-family", 1, 1, &[], operators::class_family, operators::eval_class_family),
    row("class-params", 1, 1, &[], operators::class_params, operators::eval_class_params),
    row("vec", 1, MANY, &[], lists::vec, lists::eval_vec),
    Builtin { lazy: true, ..row("assert", 3, 3, &[], assert, eval_assert) },
];

pub const NAMES: &[&str] = &{
    let mut names = [""; TABLE.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = TABLE[i].name;
        i += 1;
    }
    names
};

/// Least and greatest number of positional arguments.
pub fn arity(name: &str) -> Option<(usize, usize)> {
    find(name).map(|b| b.arity)
}

/// The keywords of a function, or nothing where it checks them itself.
pub fn keywords(name: &str) -> Option<&'static [&'static str]> {
    find(name).map(|b| b.keywords).filter(|k| *k != ANY)
}

pub(crate) fn find(name: &str) -> Option<&'static Builtin> {
    TABLE.iter().find(|b| b.name == name)
}

/// A call for the checker. Names and number of its arguments are right.
struct Call<'s> {
    form: &'s Syn,
    name: &'static str,
    pos: Vec<&'s Syn>,
    kw: Vec<(&'s str, &'s Syn, &'s Syn)>,
    hint: Option<&'s Ty>,
}

impl Call<'_> {
    fn done(&self, c: &Checker, args: Vec<Expr>, ty: Ty) -> Res<Expr> {
        self.with_options(c, args, vec![], ty)
    }

    fn with_options(&self, c: &Checker, args: Vec<Expr>, options: Vec<(String, Expr)>, ty: Ty) -> Res<Expr> {
        Ok(c.expr(self.form, Kind::Builtin(self.name, args, options), ty))
    }
}

/// A checked call for the elaborator.
struct Use<'e> {
    form: &'e Expr,
    name: &'static str,
    args: &'e [Expr],
    kw: &'e [(String, Expr)],
    /// Values of the operands. A lazy function gets none.
    v: Vec<V>,
}

/// Operands by position, for functions that are not lazy: a lazy one has no values here, and asking for one panics.
impl Use<'_> {
    fn list(&self, i: usize) -> Res<Vec<V>> {
        match &self.v[i] {
            V::List(x) => Ok(x.clone()),
            _ => Err(Diagnostic::error("E221", "expected a static collection").at(&self.args[i].origin.span)),
        }
    }

    fn int(&self, e: &Elab, i: usize) -> Res<i64> {
        match e.lit(&self.v[i], &self.args[i])? {
            Lit::Int(n) => Ok(n),
            _ => e.fail("E210", "expected an integer", &self.args[i].origin),
        }
    }

    fn text(&self, e: &Elab, i: usize) -> Res<String> {
        e.text(&self.v[i], &self.args[i])
    }

    fn operator(&self, e: &Elab, i: usize) -> Res<VId> {
        e.op_of(&self.v[i], &self.args[i])
    }

    fn atoms(&self, e: &Elab) -> Res<Vec<Atom>> {
        self.v.iter().zip(self.args).map(|(v, x)| e.atom(v, x)).collect()
    }
}

impl Builtin {
    pub(crate) fn check(&self, c: &mut Checker, s: &Syn, args: &[Syn], hint: Option<&Ty>) -> Res<Expr> {
        let name = self.name;
        let a = split_args(args)?;
        if let Some((k, at, _)) = a.kw.iter().find(|k| self.keywords != ANY && !self.keywords.contains(&k.0)) {
            let d = Diagnostic::error("E211", format!("`{name}` has no keyword argument `:{k}`"));
            return Err(at.locate(match nearest(k, self.keywords.iter().copied()) {
                Some(x) => d.fix(format!("did you mean `:{x}`?"), Some(format!(":{x}"))),
                None => d,
            }));
        }
        let ((least, most), got) = (self.arity, a.pos.len());
        if !(least..=most).contains(&got) {
            let want = match most {
                _ if least == most => least.to_string(),
                MANY => format!("at least {least}"),
                _ => format!("{least} to {most}"),
            };
            return Err(s.locate(Diagnostic::error("E211", format!("`{name}` takes {want} arguments, found {got}")).types(want, got)));
        }
        (self.check)(c, &Call { form: s, name, pos: a.pos, kw: a.kw, hint })
    }

    pub(crate) fn eval(&self, e: &mut Elab, args: &[Expr], kw: &[(String, Expr)], form: &Expr, env: &mut Vec<V>) -> Res<V> {
        let v = if self.lazy { vec![] } else { args.iter().enumerate().map(|(i, a)| e.arg(i, a, env)).collect::<Res<_>>()? };
        (self.eval)(e, Use { form, name: self.name, args, kw, v }, env)
    }
}

fn assert(c: &mut Checker, x: &Call) -> Res<Expr> {
    let p = c.want_static(x.pos[0], &Ty::Bool, "an assertion")?;
    let m = c.want_static(x.pos[1], &Ty::Str, "an assertion message")?;
    let e = c.infer_raw(x.pos[2], x.hint)?;
    let t = e.ty.clone();
    x.done(c, vec![p, m, e], t)
}

/// Evaluates its condition first and its value only on success.
fn eval_assert(e: &mut Elab, x: Use, env: &mut Vec<V>) -> Res<V> {
    if let V::Lit(Lit::Bool(true)) = e.arg(0, &x.args[0], env)? {
        return e.eval(&x.args[2], env);
    }
    let m = e.arg(1, &x.args[1], env)?;
    let m = e.text(&m, &x.args[1])?;
    e.fail("E313", format!("assertion failed: {m}"), &x.form.origin)
}
