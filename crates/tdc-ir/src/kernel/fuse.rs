//! K8: when one operator computes exactly what two operators in a row compute.
//!
//! An arithmetic operator applies a sign function to each input, combines the inputs, and then applies linear steps
//! (multiply, add). It rounds after combining if the adapter says so, and once after all linear steps. Two operators
//! round after each of them. So at most one linear step fits, and it may follow only a combination that is exact or
//! rounded on its own.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    None,
    /// Selects one operand, such as `min`.
    Exact,
    Rounding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Steps {
    pub sign: bool,
    pub fold: Fold,
    pub linear: u8,
}

/// `outer` reads only `inner`. `fold_rounds`: the operator rounds the combined value before its linear steps.
pub fn fuse(inner: Steps, outer: Steps, fold_rounds: bool) -> bool {
    !outer.sign && outer.fold == Fold::None && outer.linear == 1 && inner.linear == 0 && (inner.fold != Fold::Rounding || fold_rounds)
}
