//! V1: field-level three-way merge decision (spec section 12.2).
use vstd::prelude::*;

verus! {

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Decision {
    Keep,
    TakeAuthor,
    TakeLive,
    Converged,
    Conflict,
}

// ---- Independent statement of the truth table, over any type with equality. ----
pub open spec fn row_unchanged<T>(b: T, a: T, l: T) -> bool { a == b && l == b }
pub open spec fn row_author_only<T>(b: T, a: T, l: T) -> bool { a != b && l == b }
pub open spec fn row_live_only<T>(b: T, a: T, l: T) -> bool { a == b && l != b }
pub open spec fn row_same_change<T>(b: T, a: T, l: T) -> bool { a != b && l != b && a == l }
pub open spec fn row_divergent<T>(b: T, a: T, l: T) -> bool { a != b && l != b && a != l }

pub open spec fn decision_matches_table<T>(b: T, a: T, l: T, d: Decision) -> bool {
    &&& (row_unchanged(b, a, l) ==> d == Decision::Keep)
    &&& (row_author_only(b, a, l) ==> d == Decision::TakeAuthor)
    &&& (row_live_only(b, a, l) ==> d == Decision::TakeLive)
    &&& (row_same_change(b, a, l) ==> d == Decision::Converged)
    &&& (row_divergent(b, a, l) ==> d == Decision::Conflict)
}

/// The five rows cover every input and never overlap.
pub proof fn table_is_total_and_exclusive<T>(b: T, a: T, l: T)
    ensures
        row_unchanged(b, a, l) || row_author_only(b, a, l) || row_live_only(b, a, l)
            || row_same_change(b, a, l) || row_divergent(b, a, l),
        !(row_unchanged(b, a, l) && row_author_only(b, a, l)),
        !(row_unchanged(b, a, l) && row_live_only(b, a, l)),
        !(row_author_only(b, a, l) && row_live_only(b, a, l)),
        !(row_same_change(b, a, l) && row_divergent(b, a, l)),
        !(row_same_change(b, a, l) && (row_unchanged(b, a, l) || row_author_only(b, a, l) || row_live_only(b, a, l))),
        !(row_divergent(b, a, l) && (row_unchanged(b, a, l) || row_author_only(b, a, l) || row_live_only(b, a, l))),
{
}

/// Any injective encoding of values into `u64` preserves the decision. This is the
/// refinement argument for the production interner.
pub proof fn encoding_preserves_table<T>(enc: spec_fn(T) -> u64, b: T, a: T, l: T, d: Decision)
    requires
        forall|x: T, y: T| #[trigger] enc(x) == #[trigger] enc(y) ==> x == y,
        decision_matches_table::<u64>(enc(b), enc(a), enc(l), d),
    ensures
        decision_matches_table::<T>(b, a, l, d),
{
    assert(a == b <==> enc(a) == enc(b));
    assert(l == b <==> enc(l) == enc(b));
    assert(a == l <==> enc(a) == enc(l));
}

pub fn merge_field(base: u64, author: u64, live: u64) -> (d: Decision)
    ensures
        decision_matches_table::<u64>(base, author, live, d),
{
    let author_changed = author != base;
    let live_changed = live != base;
    if !author_changed && !live_changed {
        Decision::Keep
    } else if author_changed && !live_changed {
        Decision::TakeAuthor
    } else if !author_changed && live_changed {
        Decision::TakeLive
    } else if author == live {
        Decision::Converged
    } else {
        Decision::Conflict
    }
}

/// Value selected by a decision; `None` means the caller must not write.
pub fn merged_value(base: u64, author: u64, live: u64) -> (r: Option<u64>)
    ensures
        // one-sided preservation
        author == base ==> r == Some(live),
        live == base ==> r == Some(author),
        // convergence
        author == live ==> r == Some(author),
        // mandatory conflict
        (author != base && live != base && author != live) ==> r is None,
{
    match merge_field(base, author, live) {
        Decision::Keep => Some(base),
        Decision::TakeAuthor => Some(author),
        Decision::TakeLive => Some(live),
        Decision::Converged => Some(author),
        Decision::Conflict => None,
    }
}

/// Facts about one field when overrides, pins and write protection are involved.
#[derive(Clone, Copy)]
pub struct FieldFacts {
    /// Author value in the previous build (A0).
    pub author_base: u64,
    /// Confirmed effective value (B), overrides included.
    pub base: u64,
    /// Author value in the new build (A1).
    pub author: u64,
    /// Observed value (L).
    pub live: u64,
    pub has_override: bool,
    pub pinned: bool,
    pub writable: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Resolution {
    /// Effective value for the new graph.
    Value(u64),
    /// Both sides changed the field differently.
    Divergent,
    /// The author changed a field hidden by an unpinned override.
    SourceMasked,
    /// A pinned field was edited in the live graph.
    PinEdited,
    /// A change was requested or observed on a field that may not be written.
    Protected,
}

pub open spec fn plain(f: FieldFacts) -> bool { f.writable && !f.pinned && !f.has_override }

pub fn resolve_field(f: &FieldFacts) -> (r: Resolution)
    ensures
        plain(*f) && f.author == f.base ==> r == Resolution::Value(f.live),
        plain(*f) && f.live == f.base ==> r == Resolution::Value(f.author),
        plain(*f) && f.author == f.live ==> r == Resolution::Value(f.live),
        plain(*f) && f.author != f.base && f.live != f.base && f.author != f.live
            ==> r == Resolution::Divergent,
        // a live edit is never replaced by a different value without a conflict
        f.live != f.base ==> match r { Resolution::Value(v) => v == f.live, _ => true },
        // a pin survives any author change
        f.writable && f.pinned && f.live == f.base ==> r == Resolution::Value(f.base),
        // an author change under an override is never silently dropped
        f.writable && !f.pinned && f.has_override && f.author != f.author_base
            ==> match r { Resolution::Value(v) => v == f.author, _ => true },
        !f.writable ==> (r == Resolution::Value(f.base) || r == Resolution::Protected),
{
    if !f.writable {
        if f.live == f.base && f.author == f.author_base {
            return Resolution::Value(f.base);
        }
        return Resolution::Protected;
    }
    if f.pinned {
        if f.live == f.base {
            return Resolution::Value(f.base);
        }
        return Resolution::PinEdited;
    }
    if f.has_override {
        if f.author == f.author_base {
            // No author change: the override (= base) is the author-side candidate.
            return Resolution::Value(f.live);
        }
        if f.author == f.live {
            return Resolution::Value(f.live);
        }
        if f.live == f.base {
            return Resolution::SourceMasked;
        }
        return Resolution::Divergent;
    }
    match merged_value(f.base, f.author, f.live) {
        Some(v) => Resolution::Value(v),
        None => Resolution::Divergent,
    }
}

} // verus!
