//! V7: one scheduling pass of the cook model. Demand runs against the links, cooking runs along them. Every fact is
//! known, impossible or open, and a pass over open facts covers every way in which they can turn out.
//!
//! This is a statement about the model, not about TouchDesigner.
use vstd::prelude::*;

verus! {

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub enum Tri {
    No,
    Maybe,
    Yes,
}

pub open spec fn level(a: Tri) -> int {
    match a {
        Tri::No => 0,
        Tri::Maybe => 1,
        Tri::Yes => 2,
    }
}

pub open spec fn and(a: Tri, b: Tri) -> Tri {
    if level(a) <= level(b) { a } else { b }
}

pub open spec fn or(a: Tri, b: Tri) -> Tri {
    if level(a) >= level(b) { a } else { b }
}

pub open spec fn not(a: Tri) -> Tri {
    match a {
        Tri::No => Tri::Yes,
        Tri::Maybe => Tri::Maybe,
        Tri::Yes => Tri::No,
    }
}

/// `claim` leaves room for `fact`.
pub open spec fn covers(claim: Tri, fact: Tri) -> bool {
    claim == Tri::Maybe || claim == fact
}

pub fn both(a: Tri, b: Tri) -> (r: Tri)
    ensures r == and(a, b),
{
    match (a, b) {
        (Tri::No, _) | (_, Tri::No) => Tri::No,
        (Tri::Yes, Tri::Yes) => Tri::Yes,
        _ => Tri::Maybe,
    }
}

pub fn either(a: Tri, b: Tri) -> (r: Tri)
    ensures r == or(a, b),
{
    match (a, b) {
        (Tri::Yes, _) | (_, Tri::Yes) => Tri::Yes,
        (Tri::No, Tri::No) => Tri::No,
        _ => Tri::Maybe,
    }
}

pub fn negate(a: Tri) -> (r: Tri)
    ensures r == not(a),
{
    match a {
        Tri::No => Tri::Yes,
        Tri::Maybe => Tri::Maybe,
        Tri::Yes => Tri::No,
    }
}

/// `to` depends on `from`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Link {
    pub from: usize,
    pub to: usize,
    /// A request for `to` is passed on to `from`.
    pub asks: Tri,
    /// A new result of `from` gives `to` a reason to cook.
    pub tells: Tri,
}

/// What one operator brings into a pass.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Point {
    /// Something asks for its result.
    pub wanted: Tri,
    /// It is allowed to cook.
    pub runs: Tri,
    /// A cook gives operators that read it a reason to cook.
    pub emits: Tri,
    /// It has had a reason to cook since its last cook.
    pub pending: Tri,
    /// It hands its input on and never cooks.
    pub through: bool,
}

pub open spec fn ordered(n: int, links: Seq<Link>) -> bool {
    &&& forall|i: int| 0 <= i < links.len() ==> (#[trigger] links[i]).from < links[i].to && links[i].to < n
    &&& forall|i: int, j: int| 0 <= i < j < links.len() ==> (#[trigger] links[i]).to <= (#[trigger] links[j]).to
}

/// Checks what the passes rely on.
pub fn in_order(n: usize, links: &Vec<Link>) -> (r: bool)
    ensures r ==> ordered(n as int, links@),
{
    let mut i: usize = 0;
    while i < links.len()
        invariant
            i <= links@.len(),
            forall|k: int| 0 <= k < i ==> (#[trigger] links@[k]).from < links@[k].to && links@[k].to < n,
            forall|a: int, b: int| 0 <= a < b < i ==> (#[trigger] links@[a]).to <= (#[trigger] links@[b]).to,
        decreases links@.len() - i,
    {
        if links[i].from >= links[i].to || links[i].to >= n {
            return false;
        }
        if i > 0 && links[i - 1].to > links[i].to {
            return false;
        }
        i += 1;
    }
    true
}

pub open spec fn asked(links: Seq<Link>, d: Seq<Tri>, i: int) -> Tri {
    and(d[links[i].to as int], links[i].asks)
}

/// A link from `first` on passes the demand of `k` on to it.
#[verifier::opaque]
pub open spec fn asked_by_some(links: Seq<Link>, d: Seq<Tri>, first: int, k: int) -> bool {
    exists|i: int| 0 <= first <= i < links.len() && (#[trigger] links[i]).from == k && d[k] == asked(links, d, i)
}

/// Demand of every operator is the strongest of its own and what its readers pass on.
#[verifier::opaque]
pub open spec fn is_demand(n: int, links: Seq<Link>, own: Seq<Tri>, d: Seq<Tri>) -> bool {
    &&& own.len() == n
    &&& d.len() == n
    &&& forall|k: int| 0 <= k < n ==> level(own[k]) <= level(#[trigger] d[k])
    &&& forall|i: int| 0 <= i < links.len() ==> level(asked(links, d, i)) <= level(d[(#[trigger] links[i]).from as int])
    &&& forall|k: int| 0 <= k < n ==> #[trigger] d[k] == own[k] || asked_by_some(links, d, 0, k)
}

/// `is_demand` for the links from `from` on.
#[verifier::opaque]
pub open spec fn demand_from(n: int, links: Seq<Link>, own: Seq<Tri>, d: Seq<Tri>, from: int) -> bool {
    &&& own.len() == n
    &&& d.len() == n
    &&& 0 <= from <= links.len()
    &&& forall|k: int| 0 <= k < n ==> level(own[k]) <= level(#[trigger] d[k])
    &&& forall|i: int| from <= i < links.len() ==> level(asked(links, d, i)) <= level(d[(#[trigger] links[i]).from as int])
    &&& forall|k: int| 0 <= k < n ==> #[trigger] d[k] == own[k] || asked_by_some(links, d, from, k)
}

proof fn asked_same(n: int, links: Seq<Link>, d: Seq<Tri>, i: int, v: Tri, j: int)
    requires ordered(n, links), d.len() == n, 0 <= i <= j < links.len(),
    ensures asked(links, d.update(links[i].from as int, v), j) == asked(links, d, j),
{
    if i < j { assert(links[i].to <= links[j].to); }
}

proof fn asked_still(n: int, links: Seq<Link>, d: Seq<Tri>, i: int, v: Tri, k: int)
    requires
        ordered(n, links),
        d.len() == n,
        0 <= i < links.len(),
        0 <= k < n,
        asked_by_some(links, d, i + 1, k),
        d.update(links[i].from as int, v)[k] == d[k],
    ensures asked_by_some(links, d.update(links[i].from as int, v), i, k),
{
    reveal(asked_by_some);
    let j = choose|j: int| 0 <= i + 1 <= j < links.len() && (#[trigger] links[j]).from == k && d[k] == asked(links, d, j);
    asked_same(n, links, d, i, v, j);
    assert(links[j].from == k);
}

/// Links are handled from the last one down. Those handled before end behind the operator that changes now.
proof fn demand_step(n: int, links: Seq<Link>, own: Seq<Tri>, d: Seq<Tri>, i: int)
    requires
        ordered(n, links),
        0 <= i < links.len(),
        demand_from(n, links, own, d, i + 1),
    ensures demand_from(n, links, own, d.update(links[i].from as int, or(d[links[i].from as int], asked(links, d, i))), i),
{
    reveal(demand_from);
    let at = links[i].from as int;
    let v = or(d[at], asked(links, d, i));
    let e = d.update(at, v);
    assert forall|j: int| i <= j < links.len() implies level(asked(links, e, j)) <= level(e[(#[trigger] links[j]).from as int]) by {
        asked_same(n, links, d, i, v, j);
    }
    assert forall|k: int| 0 <= k < n implies #[trigger] e[k] == own[k] || asked_by_some(links, e, i, k) by {
        if e[k] == d[k] {
            if d[k] != own[k] { asked_still(n, links, d, i, v, k); }
        } else {
            asked_same(n, links, d, i, v, i);
            reveal(asked_by_some);
            assert(links[i].from == k && e[k] == asked(links, e, i));
        }
    }
}

pub fn demand(n: usize, links: &Vec<Link>, own: &Vec<Tri>) -> (d: Vec<Tri>)
    requires
        ordered(n as int, links@),
        own@.len() == n,
    ensures is_demand(n as int, links@, own@, d@),
{
    let mut d: Vec<Tri> = Vec::with_capacity(n);
    let mut k: usize = 0;
    while k < n
        invariant
            own@.len() == n,
            k <= n,
            d@.len() == k,
            forall|j: int| 0 <= j < k ==> #[trigger] d@[j] == own@[j],
        decreases n - k,
    {
        d.push(own[k]);
        k += 1;
    }
    let mut i: usize = links.len();
    proof { reveal(demand_from); }
    while i > 0
        invariant
            ordered(n as int, links@),
            i <= links@.len(),
            d@.len() == n,
            demand_from(n as int, links@, own@, d@, i as int),
        decreases i,
    {
        i -= 1;
        let l = links[i];
        assert(links@[i as int] == l);
        proof { demand_step(n as int, links@, own@, d@, i as int); }
        let v = either(d[l.from], both(d[l.to], l.asks));
        d.set(l.from, v);
    }
    proof { reveal(is_demand); reveal(demand_from); }
    d
}

pub open spec fn told(links: Seq<Link>, sent: Seq<Tri>, i: int) -> Tri {
    and(sent[links[i].from as int], links[i].tells)
}

pub open spec fn cook_of(p: Point, due: Tri) -> Tri {
    if p.through { Tri::No } else { and(and(p.wanted, p.runs), due) }
}

pub open spec fn sent_of(p: Point, due: Tri) -> Tri {
    if p.through { due } else { and(cook_of(p, due), p.emits) }
}

pub struct Pass {
    /// Reason to cook, including what arrived in this pass.
    pub due: Vec<Tri>,
    pub cook: Vec<Tri>,
    /// Reason that it gives to its readers.
    pub sent: Vec<Tri>,
}

/// One of the links `first..end` tells `k` exactly `v`.
#[verifier::opaque]
pub open spec fn told_by_some(links: Seq<Link>, sent: Seq<Tri>, first: int, end: int, k: int, v: Tri) -> bool {
    exists|i: int| 0 <= first <= i < end <= links.len() && (#[trigger] links[i]).to == k && v == told(links, sent, i)
}

/// Values of the first `n` operators, for the links that end there.
#[verifier::opaque]
pub open spec fn is_pass(n: int, links: Seq<Link>, points: Seq<Point>, due: Seq<Tri>, cook: Seq<Tri>, sent: Seq<Tri>) -> bool {
    &&& points.len() >= n
    &&& due.len() == n
    &&& cook.len() == n
    &&& sent.len() == n
    &&& forall|k: int| 0 <= k < n ==> level(points[k].pending) <= level(#[trigger] due[k])
    &&& forall|i: int| 0 <= i < links.len() && (#[trigger] links[i]).to < n ==> level(told(links, sent, i)) <= level(due[links[i].to as int])
    &&& forall|k: int| 0 <= k < n ==> #[trigger] due[k] == points[k].pending || told_by_some(links, sent, 0, links.len() as int, k, due[k])
    &&& forall|k: int| 0 <= k < n ==> #[trigger] cook[k] == cook_of(points[k], due[k])
    &&& forall|k: int| 0 <= k < n ==> #[trigger] sent[k] == sent_of(points[k], due[k])
}

/// The strongest reason among the pending one and the links `first..end`, which all end at `k`.
#[verifier::opaque]
pub open spec fn is_due(links: Seq<Link>, sent: Seq<Tri>, pending: Tri, k: int, first: int, end: int, v: Tri) -> bool {
    &&& level(pending) <= level(v)
    &&& forall|j: int| first <= j < end ==> (#[trigger] links[j]).to == k && level(told(links, sent, j)) <= level(v)
    &&& v == pending || told_by_some(links, sent, first, end, k, v)
}

proof fn due_step(links: Seq<Link>, sent: Seq<Tri>, pending: Tri, k: int, first: int, end: int, v: Tri)
    requires
        is_due(links, sent, pending, k, first, end, v),
        0 <= first <= end < links.len(),
        links[end].to == k,
    ensures is_due(links, sent, pending, k, first, end + 1, or(v, told(links, sent, end))),
{
    reveal(is_due);
    reveal(told_by_some);
    let w = or(v, told(links, sent, end));
    if w != v {
        assert(links[end].to == k && w == told(links, sent, end));
    } else if v != pending {
        let j = choose|j: int| 0 <= first <= j < end <= links.len() && (#[trigger] links[j]).to == k && v == told(links, sent, j);
        assert(links[j].to == k && w == told(links, sent, j));
    }
}

proof fn told_still(n: int, links: Seq<Link>, sent: Seq<Tri>, more: Tri, first: int, end: int, k: int, v: Tri)
    requires
        ordered(n, links),
        k <= sent.len(),
        told_by_some(links, sent, first, end, k, v),
    ensures told_by_some(links, sent.push(more), 0, links.len() as int, k, v),
{
    reveal(told_by_some);
    let j = choose|j: int| 0 <= first <= j < end <= links.len() && (#[trigger] links[j]).to == k && v == told(links, sent, j);
    assert(links[j].from < links[j].to);
    assert(links[j].to == k && v == told(links, sent.push(more), j));
}

proof fn pass_step(n: int, links: Seq<Link>, points: Seq<Point>, due: Seq<Tri>, cook: Seq<Tri>, sent: Seq<Tri>, first: int, end: int, v: Tri)
    requires
        n < points.len(),
        ordered(points.len() as int, links),
        is_pass(n, links, points, due, cook, sent),
        0 <= first <= end <= links.len(),
        forall|j: int| 0 <= j < first ==> (#[trigger] links[j]).to < n,
        forall|j: int| end <= j < links.len() ==> (#[trigger] links[j]).to > n,
        is_due(links, sent, points[n].pending, n, first, end, v),
    ensures is_pass(n + 1, links, points, due.push(v), cook.push(cook_of(points[n], v)), sent.push(sent_of(points[n], v))),
{
    reveal(is_pass);
    reveal(is_due);
    let more = sent_of(points[n], v);
    let (d, c, s) = (due.push(v), cook.push(cook_of(points[n], v)), sent.push(more));
    assert forall|j: int| 0 <= j < links.len() && (#[trigger] links[j]).to < n + 1
        implies level(told(links, s, j)) <= level(d[links[j].to as int]) by {
        assert(links[j].from < links[j].to);
        assert(told(links, s, j) == told(links, sent, j));
    }
    assert forall|q: int| 0 <= q < n + 1 implies #[trigger] d[q] == points[q].pending
        || told_by_some(links, s, 0, links.len() as int, q, d[q]) by {
        if q < n {
            assert(d[q] == due[q]);
            if due[q] != points[q].pending { told_still(points.len() as int, links, sent, more, 0, links.len() as int, q, due[q]); }
        } else if v != points[n].pending {
            told_still(points.len() as int, links, sent, more, first, end, n, v);
        }
    }
    assert forall|q: int| 0 <= q < n + 1 implies #[trigger] c[q] == cook_of(points[q], d[q]) by {
        if q < n { assert(c[q] == cook[q] && d[q] == due[q]); }
    }
    assert forall|q: int| 0 <= q < n + 1 implies #[trigger] s[q] == sent_of(points[q], d[q]) by {
        if q < n { assert(s[q] == sent[q] && d[q] == due[q]); }
    }
    assert forall|q: int| 0 <= q < n + 1 implies level(points[q].pending) <= level(#[trigger] d[q]) by {
        if q < n { assert(d[q] == due[q]); }
    }
}

pub fn pass(links: &Vec<Link>, points: &Vec<Point>) -> (r: Pass)
    requires ordered(points@.len() as int, links@),
    ensures is_pass(points@.len() as int, links@, points@, r.due@, r.cook@, r.sent@),
{
    let n = points.len();
    let mut due: Vec<Tri> = Vec::with_capacity(n);
    let mut cook: Vec<Tri> = Vec::with_capacity(n);
    let mut sent: Vec<Tri> = Vec::with_capacity(n);
    let mut i: usize = 0;
    let mut k: usize = 0;
    proof { reveal(is_pass); }
    while k < n
        invariant
            n == points@.len(),
            ordered(n as int, links@),
            k <= n,
            i <= links@.len(),
            sent@.len() == k,
            is_pass(k as int, links@, points@, due@, cook@, sent@),
            forall|j: int| 0 <= j < i ==> (#[trigger] links@[j]).to < k,
            forall|j: int| i <= j < links@.len() ==> (#[trigger] links@[j]).to >= k,
        decreases n - k,
    {
        let p = points[k];
        let mut v = p.pending;
        let ghost first = i as int;
        proof { reveal(is_due); }
        while i < links.len() && links[i].to == k
            invariant
                n == points@.len(),
                ordered(n as int, links@),
                k < n,
                0 <= first <= i <= links@.len(),
                sent@.len() == k,
                forall|j: int| 0 <= j < first ==> (#[trigger] links@[j]).to < k,
                forall|j: int| i <= j < links@.len() ==> (#[trigger] links@[j]).to >= k,
                forall|j: int| first <= j < i ==> (#[trigger] links@[j]).to == k,
                is_due(links@, sent@, p.pending, k as int, first, i as int, v),
            decreases links@.len() - i,
        {
            let l = links[i];
            assert(links@[i as int] == l);
            proof { due_step(links@, sent@, p.pending, k as int, first, i as int, v); }
            v = either(v, both(sent[l.from], l.tells));
            i += 1;
        }
        proof {
            assert forall|j: int| i <= j < links@.len() implies (#[trigger] links@[j]).to > k by {
                assert(links@[i as int].to <= links@[j].to);
            }
            pass_step(k as int, links@, points@, due@, cook@, sent@, first, i as int, v);
        }
        let c = if p.through { Tri::No } else { both(both(p.wanted, p.runs), v) };
        let s = if p.through { v } else { both(c, p.emits) };
        due.push(v);
        cook.push(c);
        sent.push(s);
        k += 1;
    }
    Pass { due, cook, sent }
}

/// Reason that remains for a later pass.
pub fn left(p: &Point, due: Tri, cook: Tri) -> (r: Tri)
    ensures r == if p.through { Tri::No } else { and(due, not(cook)) },
{
    if p.through { Tri::No } else { both(due, negate(cook)) }
}

// ---- properties

/// Nothing cooks without a request, a permission and a reason. An operator that has all three does cook.
pub proof fn cooks_are_justified(n: int, links: Seq<Link>, points: Seq<Point>, r: Pass, k: int)
    requires
        is_pass(n, links, points, r.due@, r.cook@, r.sent@),
        0 <= k < n,
    ensures
        r.cook@[k] != Tri::No ==> points[k].wanted != Tri::No && points[k].runs != Tri::No && r.due@[k] != Tri::No
            && !points[k].through,
        !points[k].through && points[k].wanted == Tri::Yes && points[k].runs == Tri::Yes && r.due@[k] == Tri::Yes
            ==> r.cook@[k] == Tri::Yes,
{
    reveal(is_pass);
    assert(r.cook@[k] == cook_of(points[k], r.due@[k]));
}

pub open spec fn links_cover(a: Seq<Link>, c: Seq<Link>) -> bool {
    &&& a.len() == c.len()
    &&& forall|i: int| 0 <= i < a.len() ==> (#[trigger] a[i]).from == c[i].from && a[i].to == c[i].to && covers(a[i].asks, c[i].asks)
        && covers(a[i].tells, c[i].tells)
}

pub open spec fn points_cover(a: Seq<Point>, c: Seq<Point>) -> bool {
    &&& a.len() == c.len()
    &&& forall|k: int| 0 <= k < a.len() ==> covers((#[trigger] a[k]).wanted, c[k].wanted) && covers(a[k].runs, c[k].runs)
        && covers(a[k].emits, c[k].emits) && covers(a[k].pending, c[k].pending) && a[k].through == c[k].through
}

proof fn demand_at(n: int, links: Seq<Link>, own: Seq<Tri>, d: Seq<Tri>, k: int) -> (i: int)
    requires is_demand(n, links, own, d), 0 <= k < n,
    ensures
        level(own[k]) <= level(d[k]),
        d[k] == own[k] || (0 <= i < links.len() && links[i].from == k && d[k] == asked(links, d, i)),
{
    reveal(is_demand);
    reveal(asked_by_some);
    if d[k] == own[k] { 0 } else {
        choose|i: int| 0 <= i < links.len() && (#[trigger] links[i]).from == k && d[k] == asked(links, d, i)
    }
}

proof fn demand_link(n: int, links: Seq<Link>, own: Seq<Tri>, d: Seq<Tri>, i: int)
    requires is_demand(n, links, own, d), 0 <= i < links.len(),
    ensures level(asked(links, d, i)) <= level(d[links[i].from as int]),
{
    reveal(is_demand);
}

/// Demand found with open facts covers the demand found once they are settled.
pub proof fn demand_covers(n: int, la: Seq<Link>, lc: Seq<Link>, oa: Seq<Tri>, oc: Seq<Tri>, da: Seq<Tri>, dc: Seq<Tri>, k: int)
    requires
        ordered(n, la),
        links_cover(la, lc),
        is_demand(n, la, oa, da),
        is_demand(n, lc, oc, dc),
        forall|j: int| 0 <= j < n ==> covers(#[trigger] oa[j], oc[j]),
        0 <= k < n,
    ensures covers(da[k], dc[k]),
    decreases n - k,
{
    assert(covers(oa[k], oc[k]));
    let i = demand_at(n, la, oa, da, k);
    let j = demand_at(n, lc, oc, dc, k);
    if da[k] == Tri::Yes && oa[k] != Tri::Yes {
        demand_covers(n, la, lc, oa, oc, da, dc, la[i].to as int);
        demand_link(n, lc, oc, dc, i);
    }
    if da[k] == Tri::No && dc[k] != oc[k] {
        assert(la[j].from == lc[j].from);
        demand_covers(n, la, lc, oa, oc, da, dc, la[j].to as int);
        demand_link(n, la, oa, da, j);
    }
}

proof fn pass_at(n: int, links: Seq<Link>, points: Seq<Point>, r: Pass, k: int) -> (i: int)
    requires is_pass(n, links, points, r.due@, r.cook@, r.sent@), 0 <= k < n,
    ensures
        level(points[k].pending) <= level(r.due@[k]),
        r.due@[k] == points[k].pending || (0 <= i < links.len() && links[i].to == k && r.due@[k] == told(links, r.sent@, i)),
        r.cook@[k] == cook_of(points[k], r.due@[k]),
        r.sent@[k] == sent_of(points[k], r.due@[k]),
{
    reveal(is_pass);
    assert(r.cook@[k] == cook_of(points[k], r.due@[k]) && r.sent@[k] == sent_of(points[k], r.due@[k]));
    reveal(told_by_some);
    if r.due@[k] == points[k].pending { 0 } else {
        choose|i: int| 0 <= i < links.len() && (#[trigger] links[i]).to == k && r.due@[k] == told(links, r.sent@, i)
    }
}

proof fn pass_link(n: int, links: Seq<Link>, points: Seq<Point>, r: Pass, i: int)
    requires is_pass(n, links, points, r.due@, r.cook@, r.sent@), 0 <= i < links.len(), links[i].to < n,
    ensures level(told(links, r.sent@, i)) <= level(r.due@[links[i].to as int]),
{
    reveal(is_pass);
}

/// So do the cooks and everything that a pass hands on.
pub proof fn pass_covers(n: int, la: Seq<Link>, lc: Seq<Link>, pa: Seq<Point>, pc: Seq<Point>, a: Pass, c: Pass, k: int)
    requires
        ordered(n, la),
        links_cover(la, lc),
        points_cover(pa, pc),
        pa.len() == n,
        is_pass(n, la, pa, a.due@, a.cook@, a.sent@),
        is_pass(n, lc, pc, c.due@, c.cook@, c.sent@),
        0 <= k < n,
    ensures
        covers(a.due@[k], c.due@[k]),
        covers(a.cook@[k], c.cook@[k]),
        covers(a.sent@[k], c.sent@[k]),
    decreases k,
{
    let (da, dc) = (a.due@, c.due@);
    assert(covers(pa[k].pending, pc[k].pending) && covers(pa[k].wanted, pc[k].wanted));
    let i = pass_at(n, la, pa, a, k);
    let j = pass_at(n, lc, pc, c, k);
    if da[k] == Tri::Yes && pa[k].pending != Tri::Yes {
        pass_covers(n, la, lc, pa, pc, a, c, la[i].from as int);
        pass_link(n, lc, pc, c, i);
    }
    if da[k] == Tri::No && dc[k] != pc[k].pending {
        assert(la[j].to == lc[j].to);
        pass_covers(n, la, lc, pa, pc, a, c, la[j].from as int);
        pass_link(n, la, pa, a, j);
    }
}

/// What remains is covered too, so the statement carries over to the next pass and to any number of frames.
pub proof fn left_covers(da: Tri, dc: Tri, ca: Tri, cc: Tri)
    requires covers(da, dc), covers(ca, cc),
    ensures covers(and(da, not(ca)), and(dc, not(cc))),
{
}

} // verus!
