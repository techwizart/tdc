//! K7: which numeric operations return an operand unchanged, for every value of that operand.
//!
//! "Unchanged" means the same bits, or NaN for NaN. Floating-point code is outside Verus, so Kani checks these
//! functions against IEEE 754 arithmetic for all bit patterns.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arith {
    Add,
    Sub,
    Mul,
    Div,
}

const NEGATIVE_ZERO: u64 = 1 << 63;

/// `x op k` is `x`. `x + 0.0` is not: it turns -0.0 into 0.0. An F32 literal may be passed as F64, which is exact.
pub fn neutral_right(op: Arith, k: f64) -> bool {
    match op {
        Arith::Add => k.to_bits() == NEGATIVE_ZERO,
        Arith::Sub => k.to_bits() == 0,
        Arith::Mul | Arith::Div => k == 1.0,
    }
}

/// `k op x` is `x`.
pub fn neutral_left(op: Arith, k: f64) -> bool {
    match op {
        Arith::Add => k.to_bits() == NEGATIVE_ZERO,
        Arith::Mul => k == 1.0,
        Arith::Sub | Arith::Div => false,
    }
}

/// `x op k` is `x` for 64-bit integers, where division rounds towards the Euclidean quotient.
pub fn neutral_right_int(op: Arith, k: i64) -> bool {
    match op {
        Arith::Add | Arith::Sub => k == 0,
        Arith::Mul | Arith::Div => k == 1,
    }
}

/// `k op x` is `x` for 64-bit integers.
pub fn neutral_left_int(op: Arith, k: i64) -> bool {
    match op {
        Arith::Add => k == 0,
        Arith::Mul => k == 1,
        Arith::Sub | Arith::Div => false,
    }
}

/// Clamping to `outer` after clamping to `inner` changes nothing. Both pairs must be ordered.
pub fn clamp_covers<T: PartialOrd>(inner: (T, T), outer: (T, T)) -> bool {
    outer.0 <= inner.0 && inner.1 <= outer.1
}
