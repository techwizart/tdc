//! K7. Every operand that the optimizer treats as neutral leaves the other operand unchanged, for all bit patterns.
//! The operations are written here as the IEEE and integer arithmetic that `tdc_types::scalar::apply` performs.
use crate::kernel::identity::*;

fn same32(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan()
}

fn same64(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan()
}

/// Any F32 literal and any F32 value: `x + k`, `k + x`, `x - k`.
#[kani::proof]
fn k7_add_and_subtract_f32() {
    let (x, k): (f32, f32) = (kani::any(), kani::any());
    let (add, left, sub) = (neutral_right(Arith::Add, k as f64), neutral_left(Arith::Add, k as f64), neutral_right(Arith::Sub, k as f64));
    assert!(!add || same32(x + k, x));
    assert!(!left || same32(k + x, x));
    assert!(!sub || same32(x - k, x));
    assert!(!neutral_left(Arith::Sub, k as f64));
    kani::cover!(add && x.is_nan(), "NaN stays NaN");
    kani::cover!(add && x.to_bits() == 1 << 31, "-0.0 stays -0.0");
    kani::cover!(sub && x.is_infinite(), "infinity stays");
    kani::cover!(!add && k == 0.0, "adding 0.0 is refused");
    kani::cover!(k == 0.0 && !same32(x + k, x), "adding 0.0 would change a value");
}

#[kani::proof]
fn k7_multiply_and_divide_f32() {
    let (x, k): (f32, f32) = (kani::any(), kani::any());
    let (mul, left, div) = (neutral_right(Arith::Mul, k as f64), neutral_left(Arith::Mul, k as f64), neutral_right(Arith::Div, k as f64));
    // The only accepted literal is 1.0, so the arithmetic below is complete.
    assert!(!(mul || left || div) || k.to_bits() == 1.0f32.to_bits());
    assert!(same32(x * 1.0, x) && same32(1.0 * x, x) && same32(x / 1.0, x));
    assert!(!neutral_left(Arith::Div, k as f64));
    kani::cover!(mul && x.is_nan(), "NaN stays NaN");
    kani::cover!(div && x.is_subnormal(), "a subnormal value stays");
    kani::cover!(!mul && k == -1.0, "-1 is refused");
}

#[kani::proof]
fn k7_f64() {
    let (x, k): (f64, f64) = (kani::any(), kani::any());
    assert!(!neutral_right(Arith::Add, k) || same64(x + k, x));
    assert!(!neutral_left(Arith::Add, k) || same64(k + x, x));
    assert!(!neutral_right(Arith::Sub, k) || same64(x - k, x));
    assert!(!(neutral_right(Arith::Mul, k) || neutral_left(Arith::Mul, k) || neutral_right(Arith::Div, k)) || k.to_bits() == 1.0f64.to_bits());
    assert!(same64(x * 1.0, x) && same64(1.0 * x, x) && same64(x / 1.0, x));
    kani::cover!(neutral_right(Arith::Add, k) && x.is_nan(), "NaN stays NaN");
    kani::cover!(neutral_right(Arith::Mul, k), "accepted");
}

/// An accepted integer literal never overflows and never changes the value.
#[kani::proof]
fn k7_i64() {
    let (x, k): (i64, i64) = (kani::any(), kani::any());
    assert!(!neutral_right_int(Arith::Add, k) || x.checked_add(k) == Some(x));
    assert!(!neutral_left_int(Arith::Add, k) || k.checked_add(x) == Some(x));
    assert!(!neutral_right_int(Arith::Sub, k) || x.checked_sub(k) == Some(x));
    assert!(!(neutral_right_int(Arith::Mul, k) || neutral_left_int(Arith::Mul, k) || neutral_right_int(Arith::Div, k)) || k == 1);
    assert!(x.checked_mul(1) == Some(x) && x.checked_div_euclid(1) == Some(x));
    assert!(!neutral_left_int(Arith::Sub, k) && !neutral_left_int(Arith::Div, k));
    kani::cover!(neutral_right_int(Arith::Div, k) && x == i64::MIN, "the smallest integer");
    kani::cover!(neutral_right_int(Arith::Add, k), "accepted");
}

/// `apply("clamp", ...)` for ordered bounds.
fn clamp(x: f32, lo: f32, hi: f32) -> f32 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

#[kani::proof]
fn k7_nested_clamps() {
    let (x, a, b, c, d): (f32, f32, f32, f32, f32) = (kani::any(), kani::any(), kani::any(), kani::any(), kani::any());
    kani::assume(a <= b && c <= d);
    let covers = clamp_covers((a, b), (c, d));
    let once = clamp(x, a, b);
    assert!(!covers || same32(clamp(once, c, d), once));
    kani::cover!(covers && x.is_nan(), "NaN passes both");
    kani::cover!(covers && a == 0.0 && c == 0.0 && a.to_bits() != c.to_bits(), "bounds 0.0 and -0.0");
    kani::cover!(!covers && !same32(clamp(once, c, d), once), "a tighter outer clamp matters");
}

/// The unary rules: double negation, sign, repetition, widening and equal operands.
#[kani::proof]
fn k7_unary_and_equal_operands() {
    let x: f32 = kani::any();
    assert!(same32(-(-x), x));
    assert!(same32((-x).abs(), x.abs()));
    assert!(same32(x.abs().abs(), x.abs()));
    assert!(same32((x as f64) as f32, x));
    // `min` and `max` return the second operand unless the first one is strictly better.
    assert!(same32(if x < x { x } else { x }, x));
    kani::cover!(x.is_nan(), "NaN");
    kani::cover!(x.is_subnormal(), "subnormal");
}

#[kani::proof]
#[kani::unwind(4)]
fn k7_floor_is_idempotent() {
    let x: f32 = kani::any();
    assert!(same32(x.floor().floor(), x.floor()));
    kani::cover!(x.floor() != x, "a fraction was cut");
}
