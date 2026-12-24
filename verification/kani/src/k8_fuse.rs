//! K8. Whenever two operators are combined, the one operator applies the same steps and rounds at the same places.
//! A value is represented by the history of what was done to it, so the result does not depend on the arithmetic.
//! The harnesses with real numbers justify the two facts about arithmetic that the argument uses.
use crate::kernel::fuse::*;

const SIGN: u64 = 1;
const EXACT: u64 = 2;
const COMBINE: u64 = 3;
const LINEAR: u64 = 4;
const ROUND: u64 = 5;

fn then(history: u64, step: u64) -> u64 {
    history * 8 + step
}

/// Rounding changes nothing after a step whose result is a sample already.
fn round(history: u64) -> u64 {
    if history % 8 == COMBINE || history % 8 == LINEAR { then(history, ROUND) } else { history }
}

/// One operator, as measured on the host: it may round after combining, and rounds once at the end.
fn run(s: Steps, fold_rounds: bool, input: u64) -> u64 {
    let mut h = input;
    if s.sign {
        h = then(h, SIGN);
    }
    match s.fold {
        Fold::None => {}
        Fold::Exact => h = then(h, EXACT),
        Fold::Rounding => {
            h = then(h, COMBINE);
            if fold_rounds {
                h = round(h);
            }
        }
    }
    let mut i = 0;
    while i < s.linear {
        h = then(h, LINEAR);
        i += 1;
    }
    round(h)
}

fn steps() -> Steps {
    let k: u8 = kani::any();
    let fold = if k == 0 { Fold::None } else if k == 1 { Fold::Exact } else { Fold::Rounding };
    let linear: u8 = kani::any();
    kani::assume(linear <= 3);
    Steps { sign: kani::any(), fold, linear }
}

/// Accepted pairs behave the same, and for an outer operator with one linear step every refusal is necessary.
#[kani::proof]
#[kani::unwind(8)]
fn k8_same_steps_same_roundings() {
    let (inner, outer, fold_rounds) = (steps(), steps(), kani::any());
    let chain = run(outer, fold_rounds, run(inner, fold_rounds, 0));
    let one = run(Steps { sign: inner.sign, fold: inner.fold, linear: inner.linear + outer.linear }, fold_rounds, 0);
    let ok = fuse(inner, outer, fold_rounds);
    assert!(!ok || chain == one);
    if !outer.sign && outer.fold == Fold::None && outer.linear == 1 {
        assert!(ok == (chain == one));
    }
    kani::cover!(ok && inner.sign && inner.fold == Fold::Rounding, "a sign and a combination join a factor");
    kani::cover!(ok && !fold_rounds && inner.fold == Fold::Exact, "an exact combination needs no measurement");
    kani::cover!(!ok && inner.linear == 1 && outer.linear == 1, "two linear steps are refused");
    kani::cover!(!ok && !fold_rounds && inner.fold == Fold::Rounding, "an unmeasured rounding is refused");
}

fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan()
}

/// `k - x` is `-x + k`. Kani reports every operation that turns numbers into NaN, so equal infinities, where both forms
/// are NaN, are left to an ordinary test. The same holds below.
#[kani::proof]
fn k8_a_constant_minus_a_value() {
    let (k, x): (f32, f32) = (kani::any(), kani::any());
    kani::assume(!(k.is_infinite() && k == x));
    assert!(same(k - x, -x + k));
    kani::cover!(k == x && k != 0.0, "equal operands give 0.0");
    kani::cover!(k == 0.0 && x == 0.0 && (k - x).is_sign_negative(), "-0.0 minus 0.0");
}

/// One sum in double precision, rounded once, is the single precision sum. So a lone linear step or combination does
/// not depend on the precision of the host.
#[kani::proof]
fn k8_one_sum_in_double() {
    let (a, b): (f32, f32) = (kani::any(), kani::any());
    kani::assume(!(a.is_infinite() && a == -b));
    assert!(same((a as f64 + b as f64) as f32, a + b));
    kani::cover!((a + b).is_infinite() && a.is_finite() && b.is_finite(), "overflow");
}

// The product of two samples has at most 48 significant bits and an exponent far inside the range of f64, so it is exact
// there and rounded once. The solver does not finish on a symbolic product; the regressions compare a million pairs.
