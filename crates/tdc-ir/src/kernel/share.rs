//! V6: sharing of equal computations. Every value gets the one representative of its group, values that have to
//! stay keep themselves, and the choice depends on the ranks only.
use vstd::prelude::*;

verus! {

#[derive(Clone, Copy)]
pub struct Candidate {
    /// Interned description of the computation. 0: this value takes no part.
    pub key: u64,
    /// It is a public output or is named by something else, so it cannot go away.
    pub stays: bool,
    /// Preference, smaller first.
    pub rank: u64,
}

pub open spec fn before(c: Seq<Candidate>, a: int, b: int) -> bool {
    ||| c[a].stays && !c[b].stays
    ||| c[a].stays == c[b].stays && (c[a].rank < c[b].rank || c[a].rank == c[b].rank && a <= b)
}

/// `b` represents the group of `i`.
pub open spec fn best(c: Seq<Candidate>, i: int, b: int) -> bool {
    &&& 0 <= b < c.len()
    &&& c[b].key == c[i].key
    &&& forall|k: int| 0 <= k < c.len() && (#[trigger] c[k]).key == c[i].key ==> before(c, b, k)
}

pub open spec fn free(c: Candidate) -> bool { c.key != 0 && !c.stays }

pub proof fn best_is_unique(c: Seq<Candidate>, i: int, j: int, a: int, b: int)
    requires
        0 <= i < c.len(),
        0 <= j < c.len(),
        c[i].key == c[j].key,
        best(c, i, a),
        best(c, j, b),
    ensures
        a == b,
{
    assert(before(c, a, b) && before(c, b, a));
}

fn choose_best(c: &Vec<Candidate>, i: usize) -> (b: usize)
    requires i < c@.len(),
    ensures best(c@, i as int, b as int),
{
    let mut b = i;
    let mut k: usize = 0;
    while k < c.len()
        invariant
            i < c@.len(),
            k <= c@.len(),
            b < c@.len(),
            c@[b as int].key == c@[i as int].key,
            b == i || b < k,
            forall|m: int| 0 <= m < k && (#[trigger] c@[m]).key == c@[i as int].key ==> before(c@, b as int, m),
        decreases c@.len() - k,
    {
        if c[k].key == c[i].key {
            let better = if c[k].stays != c[b].stays {
                c[k].stays
            } else {
                c[k].rank < c[b].rank || c[k].rank == c[b].rank && k < b
            };
            if better {
                b = k;
            }
        }
        k += 1;
    }
    b
}

/// Representative of every value: itself, or the value that takes its readers over.
pub fn share(c: &Vec<Candidate>) -> (r: Vec<usize>)
    ensures
        r@.len() == c@.len(),
        // Only an equal computation takes over, and it stays.
        forall|i: int| 0 <= i < c@.len() ==> (#[trigger] r@[i]) < c@.len() && c@[r@[i] as int].key == c@[i].key
            && r@[r@[i] as int] == r@[i],
        // Whoever has to stay, or takes no part, stays.
        forall|i: int| 0 <= i < c@.len() && !free(#[trigger] c@[i]) ==> r@[i] == i,
        // Equal free values end up together.
        forall|i: int, j: int| 0 <= i < c@.len() && 0 <= j < c@.len() && free(#[trigger] c@[i]) && free(#[trigger] c@[j])
            && c@[i].key == c@[j].key ==> r@[i] == r@[j],
{
    let mut r: Vec<usize> = Vec::with_capacity(c.len());
    let mut i: usize = 0;
    while i < c.len()
        invariant
            i <= c@.len(),
            r@.len() == i,
            forall|k: int| 0 <= k < i ==> if free(#[trigger] c@[k]) { best(c@, k, r@[k] as int) } else { r@[k] == k },
        decreases c@.len() - i,
    {
        let x = c[i];
        if x.key != 0 && !x.stays {
            let b = choose_best(c, i);
            r.push(b);
        } else {
            r.push(i);
        }
        i += 1;
    }
    proof {
        assert forall|k: int| 0 <= k < c@.len() implies (#[trigger] r@[k]) < c@.len() && c@[r@[k] as int].key == c@[k].key
            && r@[r@[k] as int] == r@[k] by {
            let x = c@[k];
            if free(x) {
                let b = r@[k] as int;
                let y = c@[b];
                if free(y) {
                    best_is_unique(c@, k, b, b, r@[b] as int);
                }
            }
        }
        assert forall|a: int, b: int| 0 <= a < c@.len() && 0 <= b < c@.len() && free(#[trigger] c@[a]) && free(#[trigger] c@[b])
            && c@[a].key == c@[b].key implies r@[a] == r@[b] by {
            best_is_unique(c@, a, b, r@[a] as int, r@[b] as int);
        }
    }
    r
}

/// An operator that computes several values was changed by hand in a way that the program does not ask for. Which
/// value was meant is unknown, so a person has to decide.
pub fn ambiguous_edit(base: u64, author: u64, live: u64) -> (r: bool)
    ensures
        r == (live != base && live != author),
        // Without ambiguity the ordinary merge never carries a manual value into the shared operator.
        !r ==> live == base || live == author,
{
    live != base && live != author
}

} // verus!
