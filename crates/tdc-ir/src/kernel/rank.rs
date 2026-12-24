//! V4: rank certificates for the instantaneous dependency graph.
use vstd::prelude::*;

verus! {

pub open spec fn valid_ranks(n: int, edges: Seq<(usize, usize)>, ranks: Seq<u64>) -> bool {
    &&& ranks.len() == n
    &&& forall|i: int| 0 <= i < edges.len() ==> {
        let e = #[trigger] edges[i];
        e.0 < n && e.1 < n && ranks[e.0 as int] < ranks[e.1 as int]
    }
}

pub open spec fn is_edge(edges: Seq<(usize, usize)>, a: int, b: int) -> bool {
    exists|i: int| 0 <= i < edges.len() && (#[trigger] edges[i]).0 == a && edges[i].1 == b
}

/// A nonempty path: at least one step, every step a declared edge.
pub open spec fn is_path(edges: Seq<(usize, usize)>, p: Seq<int>) -> bool {
    &&& p.len() >= 2
    &&& forall|k: int| 0 <= k < p.len() - 1 ==> is_edge(edges, #[trigger] p[k], p[k + 1])
}

/// Checker used by the graph validator. It inspects every edge and node reference.
pub fn check_ranks(n: usize, edges: &Vec<(usize, usize)>, ranks: &Vec<u64>) -> (ok: bool)
    ensures
        ok == valid_ranks(n as int, edges@, ranks@),
{
    if ranks.len() != n {
        return false;
    }
    let mut i: usize = 0;
    while i < edges.len()
        invariant
            ranks@.len() == n,
            i <= edges.len(),
            forall|k: int| 0 <= k < i ==> {
                let e = #[trigger] edges@[k];
                e.0 < n && e.1 < n && ranks@[e.0 as int] < ranks@[e.1 as int]
            },
        decreases edges.len() - i,
    {
        let e = edges[i];
        if e.0 >= n || e.1 >= n {
            assert(edges@[i as int] == e);
            return false;
        }
        if ranks[e.0] >= ranks[e.1] {
            assert(edges@[i as int] == e);
            return false;
        }
        i += 1;
    }
    true
}

/// Rank strictly increases along every nonempty instantaneous path.
pub proof fn rank_increases(n: int, edges: Seq<(usize, usize)>, ranks: Seq<u64>, p: Seq<int>)
    requires
        valid_ranks(n, edges, ranks),
        is_path(edges, p),
    ensures
        0 <= p[0] < n,
        0 <= p.last() < n,
        ranks[p[0]] < ranks[p.last()],
    decreases p.len(),
{
    let k = p.len() - 2;
    assert(is_edge(edges, p[k], p[k + 1]));
    if p.len() > 2 {
        let q = p.drop_last();
        assert forall|j: int| 0 <= j < q.len() - 1 implies is_edge(edges, #[trigger] q[j], q[j + 1]) by {
            assert(is_edge(edges, p[j], p[j + 1]));
        }
        rank_increases(n, edges, ranks, q);
        assert(q.last() == p[k]);
    }
}

/// Theorem V4: an accepted certificate excludes every instantaneous cycle, including
/// self-loops, in any number of components.
pub proof fn accepted_implies_acyclic(n: int, edges: Seq<(usize, usize)>, ranks: Seq<u64>)
    requires
        valid_ranks(n, edges, ranks),
    ensures
        forall|p: Seq<int>| is_path(edges, p) ==> p[0] != p.last(),
{
    assert forall|p: Seq<int>| is_path(edges, p) implies p[0] != p.last() by {
        rank_increases(n, edges, ranks, p);
    }
}

/// The checker is not vacuous: an edgeless graph and a chain are accepted.
pub fn accepts_witness() -> (ok: bool)
    ensures ok
{
    let mut edges: Vec<(usize, usize)> = Vec::new();
    edges.push((0, 1));
    edges.push((1, 2));
    let mut ranks: Vec<u64> = Vec::new();
    ranks.push(0);
    ranks.push(1);
    ranks.push(2);
    ranks.push(0);
    assert(edges@[0] == (0usize, 1usize) && edges@[1] == (1usize, 2usize));
    check_ranks(4, &edges, &ranks)
}

/// One dependency between nodes of the current tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dep {
    pub from: usize,
    pub to: usize,
    /// True only when the adapter certifies a crossing of the time boundary.
    pub delayed: bool,
}

/// Every dependency not certified as delayed is among `edges`, and nothing else is.
pub open spec fn covers_instantaneous(deps: Seq<Dep>, edges: Seq<(usize, usize)>) -> bool {
    &&& forall|i: int| 0 <= i < deps.len() && !(#[trigger] deps[i]).delayed
        ==> is_edge(edges, deps[i].from as int, deps[i].to as int)
    &&& forall|j: int| 0 <= j < edges.len() ==> is_dep(deps, (#[trigger] edges[j]).0 as int, edges[j].1 as int)
}

pub open spec fn is_dep(deps: Seq<Dep>, a: int, b: int) -> bool {
    exists|i: int| 0 <= i < deps.len() && !(#[trigger] deps[i]).delayed && deps[i].from == a && deps[i].to == b
}

/// A nonempty path along declared dependencies of one tick.
pub open spec fn is_tick_path(deps: Seq<Dep>, p: Seq<int>) -> bool {
    &&& p.len() >= 2
    &&& forall|k: int| 0 <= k < p.len() - 1 ==> is_dep(deps, #[trigger] p[k], p[k + 1])
}

/// Edges that must hold within one tick: everything not certified as delayed.
pub fn instantaneous(deps: &[Dep]) -> (v: Vec<(usize, usize)>)
    ensures covers_instantaneous(deps@, v@),
{
    let mut v: Vec<(usize, usize)> = Vec::with_capacity(deps.len());
    let mut i: usize = 0;
    while i < deps.len()
        invariant
            i <= deps@.len(),
            forall|k: int| 0 <= k < i && !(#[trigger] deps@[k]).delayed
                ==> is_edge(v@, deps@[k].from as int, deps@[k].to as int),
            forall|j: int| 0 <= j < v@.len() ==> is_dep(deps@, (#[trigger] v@[j]).0 as int, v@[j].1 as int),
        decreases deps@.len() - i,
    {
        let d = deps[i];
        if !d.delayed {
            let ghost old_v = v@;
            v.push((d.from, d.to));
            proof {
                assert(v@[old_v.len() as int] == (d.from, d.to));
                assert forall|k: int| 0 <= k < i + 1 && !(#[trigger] deps@[k]).delayed
                    implies is_edge(v@, deps@[k].from as int, deps@[k].to as int) by {
                    if k < i {
                        let j = choose|j: int| 0 <= j < old_v.len() && (#[trigger] old_v[j]).0 == deps@[k].from
                            && old_v[j].1 == deps@[k].to;
                        assert(v@[j] == old_v[j]);
                    }
                }
                assert forall|j: int| 0 <= j < v@.len() implies is_dep(deps@, (#[trigger] v@[j]).0 as int, v@[j].1 as int) by {
                    if j < old_v.len() {
                        assert(v@[j] == old_v[j]);
                    } else {
                        assert(deps@[i as int] == d);
                    }
                }
            }
        }
        i += 1;
    }
    v
}

/// Untrusted certificate producer: longest-path relaxation. An acyclic graph on `n` nodes is
/// stable after at most `n` rounds, so a change in round `n + 1` means there is a cycle.
/// Its contract says nothing about the result; only the checker's verdict is used.
pub fn produce_ranks(n: usize, edges: &Vec<(usize, usize)>) -> Option<Vec<u64>> {
    let mut i: usize = 0;
    while i < edges.len()
        invariant
            i <= edges.len(),
            forall|k: int| 0 <= k < i ==> (#[trigger] edges@[k]).0 < n && edges@[k].1 < n,
        decreases edges.len() - i,
    {
        let e = edges[i];
        if e.0 >= n || e.1 >= n || e.0 == e.1 {
            return None;
        }
        i += 1;
    }
    let mut ranks: Vec<u64> = Vec::with_capacity(n);
    while ranks.len() < n
        invariant ranks@.len() <= n,
        decreases n - ranks@.len(),
    {
        ranks.push(0);
    }
    let mut round: usize = 0;
    loop
        invariant
            ranks@.len() == n,
            round <= n,
            forall|k: int| 0 <= k < edges@.len() ==> (#[trigger] edges@[k]).0 < n && edges@[k].1 < n,
        decreases n - round,
    {
        let mut changed = false;
        let mut j: usize = 0;
        while j < edges.len()
            invariant
                j <= edges.len(),
                ranks@.len() == n,
                forall|k: int| 0 <= k < edges@.len() ==> (#[trigger] edges@[k]).0 < n && edges@[k].1 < n,
            decreases edges.len() - j,
        {
            let (a, b) = edges[j];
            assert(edges@[j as int] == (a, b));
            let low = ranks[a];
            if ranks[b] <= low {
                if low == u64::MAX {
                    return None;
                }
                ranks.set(b, low + 1);
                changed = true;
            }
            j += 1;
        }
        if !changed {
            return Some(ranks);
        }
        if round == n {
            return None;
        }
        round += 1;
    }
}

/// Production acceptance of a temporal graph: produce, then check with the verified checker.
/// Theorem V4 stated over the declared dependencies: ranks strictly increase along every
/// nonempty path of non-delayed dependencies, hence no instantaneous cycle is accepted.
pub fn accept_temporal(n: usize, deps: &[Dep]) -> (r: Option<Vec<u64>>)
    ensures
        r matches Some(ranks) ==> {
            &&& ranks@.len() == n
            &&& forall|i: int| 0 <= i < deps@.len() && !(#[trigger] deps@[i]).delayed
                ==> deps@[i].from < n && deps@[i].to < n
                    && ranks@[deps@[i].from as int] < ranks@[deps@[i].to as int]
            &&& forall|p: Seq<int>| #[trigger] is_tick_path(deps@, p) ==> {
                &&& 0 <= p[0] < n && 0 <= p.last() < n
                &&& ranks@[p[0]] < ranks@[p.last()]
                &&& p[0] != p.last()
            }
        },
{
    let edges = instantaneous(deps);
    let ranks = match produce_ranks(n, &edges) {
        Some(r) => r,
        None => return None,
    };
    if check_ranks(n, &edges, &ranks) {
        proof {
            assert forall|i: int| 0 <= i < deps@.len() && !(#[trigger] deps@[i]).delayed
                implies deps@[i].from < n && deps@[i].to < n
                    && ranks@[deps@[i].from as int] < ranks@[deps@[i].to as int] by {
                assert(is_edge(edges@, deps@[i].from as int, deps@[i].to as int));
            }
            assert forall|p: Seq<int>| #[trigger] is_tick_path(deps@, p) implies {
                &&& 0 <= p[0] < n && 0 <= p.last() < n
                &&& ranks@[p[0]] < ranks@[p.last()]
                &&& p[0] != p.last()
            } by {
                assert forall|k: int| 0 <= k < p.len() - 1 implies is_edge(edges@, #[trigger] p[k], p[k + 1]) by {
                    assert(is_dep(deps@, p[k], p[k + 1]));
                }
                rank_increases(n as int, edges@, ranks@, p);
            }
        }
        Some(ranks)
    } else {
        None
    }
}

/// No certificate exists for a self-loop, wherever it sits in the graph.
pub proof fn self_loop_has_no_certificate(n: int, edges: Seq<(usize, usize)>, ranks: Seq<u64>, i: int)
    requires
        0 <= i < edges.len(),
        edges[i].0 == edges[i].1,
    ensures
        !valid_ranks(n, edges, ranks),
{
    if valid_ranks(n, edges, ranks) {
        let e = edges[i];
        assert(ranks[e.0 as int] < ranks[e.1 as int]);
    }
}

} // verus!
