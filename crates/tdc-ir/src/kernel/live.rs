//! V5: dead value elimination keeps everything that a kept value needs, and renumbering is a bijection.
use vstd::prelude::*;

verus! {

/// `edges[i] = (from, to)`: `to` needs `from`.
pub open spec fn closed(n: int, edges: Seq<(usize, usize)>, roots: Seq<bool>, live: Seq<bool>) -> bool {
    &&& roots.len() == n
    &&& live.len() == n
    &&& forall|i: int| 0 <= i < n && #[trigger] roots[i] ==> live[i]
    &&& forall|i: int| 0 <= i < edges.len() ==> {
        let e = #[trigger] edges[i];
        e.0 < n && e.1 < n && (live[e.1 as int] ==> live[e.0 as int])
    }
}

pub open spec fn is_need(edges: Seq<(usize, usize)>, a: int, b: int) -> bool {
    exists|i: int| 0 <= i < edges.len() && (#[trigger] edges[i]).0 == a && edges[i].1 == b
}

/// Each element is needed by the next one.
pub open spec fn is_chain(edges: Seq<(usize, usize)>, p: Seq<int>) -> bool {
    &&& p.len() >= 1
    &&& forall|k: int| 0 <= k < p.len() - 1 ==> is_need(edges, #[trigger] p[k], p[k + 1])
}

/// Untrusted producer: marks backwards from the roots until nothing changes. Only `check_live` is relied on.
fn mark(n: usize, edges: &Vec<(usize, usize)>, roots: &Vec<bool>) -> (live: Vec<bool>)
    requires roots@.len() == n,
    ensures live@.len() == n,
{
    let mut live: Vec<bool> = Vec::with_capacity(n);
    let mut i: usize = 0;
    while i < n
        invariant roots@.len() == n, i <= n, live@.len() == i,
        decreases n - i,
    {
        live.push(roots[i]);
        i += 1;
    }
    // Every round but the last marks something, so `n` rounds are enough.
    let mut left: usize = n;
    let mut changed = true;
    while changed && left > 0
        invariant live@.len() == n,
        decreases left,
    {
        left -= 1;
        changed = false;
        let mut j: usize = edges.len();
        while j > 0
            invariant live@.len() == n, j <= edges@.len(),
            decreases j,
        {
            j -= 1;
            let e = edges[j];
            if e.0 < n && e.1 < n && live[e.1] && !live[e.0] {
                live.set(e.0, true);
                changed = true;
            }
        }
    }
    live
}

/// Checks every root and every edge.
pub fn check_live(n: usize, edges: &Vec<(usize, usize)>, roots: &Vec<bool>, live: &Vec<bool>) -> (ok: bool)
    ensures ok == closed(n as int, edges@, roots@, live@),
{
    if roots.len() != n || live.len() != n {
        return false;
    }
    let mut i: usize = 0;
    while i < n
        invariant
            roots@.len() == n,
            live@.len() == n,
            i <= n,
            forall|k: int| 0 <= k < i && #[trigger] roots@[k] ==> live@[k],
        decreases n - i,
    {
        if roots[i] && !live[i] {
            return false;
        }
        i += 1;
    }
    let mut j: usize = 0;
    while j < edges.len()
        invariant
            roots@.len() == n,
            live@.len() == n,
            j <= edges@.len(),
            forall|k: int| 0 <= k < n && #[trigger] roots@[k] ==> live@[k],
            forall|k: int| 0 <= k < j ==> {
                let e = #[trigger] edges@[k];
                e.0 < n && e.1 < n && (live@[e.1 as int] ==> live@[e.0 as int])
            },
        decreases edges@.len() - j,
    {
        let e = edges[j];
        assert(edges@[j as int] == e);
        if e.0 >= n || e.1 >= n {
            return false;
        }
        if live[e.1] && !live[e.0] {
            return false;
        }
        j += 1;
    }
    true
}

/// Whatever a kept value needs, directly or through others, is kept.
pub proof fn needs_are_live(n: int, edges: Seq<(usize, usize)>, roots: Seq<bool>, live: Seq<bool>, p: Seq<int>)
    requires
        closed(n, edges, roots, live),
        is_chain(edges, p),
        0 <= p.last() < n,
        live[p.last()],
    ensures
        0 <= p[0] < n,
        live[p[0]],
    decreases p.len(),
{
    if p.len() > 1 {
        let k = p.len() - 2;
        assert(is_need(edges, p[k], p[k + 1]));
        let q = p.drop_last();
        assert forall|j: int| 0 <= j < q.len() - 1 implies is_need(edges, #[trigger] q[j], q[j + 1]) by {
            assert(is_need(edges, p[j], p[j + 1]));
        }
        assert(q.last() == p[k]);
        needs_are_live(n, edges, roots, live, q);
    }
}

/// Values to keep: at least the roots and everything they need. `None`: an edge names no value.
pub fn live_set(n: usize, edges: &Vec<(usize, usize)>, roots: &Vec<bool>) -> (r: Option<Vec<bool>>)
    ensures
        r matches Some(live) ==> {
            &&& closed(n as int, edges@, roots@, live@)
            &&& forall|p: Seq<int>| #[trigger] is_chain(edges@, p) && 0 <= p.last() < n && roots@[p.last()]
                ==> 0 <= p[0] < n && live@[p[0]]
        },
{
    if roots.len() != n {
        return None;
    }
    let live = mark(n, edges, roots);
    if check_live(n, edges, roots, &live) {
        proof {
            assert forall|p: Seq<int>| #[trigger] is_chain(edges@, p) && 0 <= p.last() < n && roots@[p.last()]
                implies 0 <= p[0] < n && live@[p[0]] by {
                needs_are_live(n as int, edges@, roots@, live@, p);
            }
        }
        Some(live)
    } else {
        None
    }
}

/// New index of every kept value, and the old index of every new one. The order stays.
pub fn renumber(live: &[bool]) -> (r: (Vec<usize>, Vec<usize>))
    ensures
        r.0@.len() == live@.len(),
        forall|i: int| 0 <= i < live@.len() && #[trigger] live@[i]
            ==> r.0@[i] < r.1@.len() && r.1@[r.0@[i] as int] == i,
        forall|k: int| 0 <= k < r.1@.len() ==> (#[trigger] r.1@[k]) < live@.len() && live@[r.1@[k] as int]
            && r.0@[r.1@[k] as int] == k,
        forall|a: int, b: int| 0 <= a < b < r.1@.len() ==> r.1@[a] < r.1@[b],
{
    let mut new: Vec<usize> = Vec::with_capacity(live.len());
    let mut kept: Vec<usize> = Vec::with_capacity(live.len());
    let mut i: usize = 0;
    while i < live.len()
        invariant
            i <= live@.len(),
            new@.len() == i,
            kept@.len() <= i,
            forall|j: int| 0 <= j < i && #[trigger] live@[j] ==> new@[j] < kept@.len() && kept@[new@[j] as int] == j,
            forall|k: int| 0 <= k < kept@.len() ==> (#[trigger] kept@[k]) < i && live@[kept@[k] as int]
                && new@[kept@[k] as int] == k,
            forall|a: int, b: int| 0 <= a < b < kept@.len() ==> kept@[a] < kept@[b],
        decreases live@.len() - i,
    {
        let at = kept.len();
        new.push(at);
        if live[i] {
            kept.push(i);
        }
        i += 1;
    }
    (new, kept)
}

} // verus!
