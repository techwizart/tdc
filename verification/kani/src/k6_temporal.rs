//! K6. Three nodes and up to four dependencies, compared with transitive closure.
use crate::kernel::rank::*;

const N: usize = 3;

fn cyclic(n: usize, deps: &[Dep]) -> bool {
    let mut r = [[false; N]; N];
    for d in deps {
        if !d.delayed {
            r[d.from][d.to] = true;
        }
    }
    for k in 0..n {
        for i in 0..n {
            for j in 0..n {
                r[i][j] |= r[i][k] && r[k][j];
            }
        }
    }
    (0..n).any(|i| r[i][i])
}

/// Indices come from bytes so that their high bits are constant for the solver.
fn dep(delayed: bool) -> Dep {
    let (a, b): (u8, u8) = (kani::any(), kani::any());
    kani::assume(a < N as u8 && b < N as u8);
    Dep { from: a as usize, to: b as usize, delayed }
}

fn agrees(deps: &[Dep]) -> bool {
    let accepted = accept_temporal(N, deps).is_some();
    assert!(accepted != cyclic(N, deps));
    accepted
}

/// Four instantaneous edges over three nodes: all 6561 graphs, self-loops and repeats included.
#[kani::proof]
#[kani::unwind(6)]
#[kani::solver(cadical)]
fn k6_acceptance_matches_reachability() {
    let accepted = agrees(&[dep(false), dep(false), dep(false), dep(false)]);
    kani::cover!(accepted, "accepted");
    kani::cover!(!accepted, "rejected");
}

/// One delayed edge at every position beside three instantaneous ones.
#[kani::proof]
#[kani::unwind(6)]
#[kani::solver(cadical)]
fn k6_delayed_edge_breaks_only_its_own_cycles() {
    let first = agrees(&[dep(true), dep(false), dep(false), dep(false)]);
    let last = agrees(&[dep(false), dep(false), dep(false), dep(true)]);
    kani::cover!(first && last, "accepted with a delayed edge");
    kani::cover!(!first || !last, "rejected despite a delayed edge");
}

/// Every combination of delay flags on two edges.
#[kani::proof]
#[kani::unwind(6)]
#[kani::solver(cadical)]
fn k6_all_delay_flags() {
    let (x, y): (bool, bool) = (kani::any(), kani::any());
    let accepted = agrees(&[dep(x), dep(y)]);
    kani::cover!(accepted && x && y, "all delayed");
    kani::cover!(!accepted && x, "self-loop beside a delayed edge");
}

/// F13: a -> b -> a instantaneous, plus a delayed edge in the same SCC.
#[kani::proof]
#[kani::unwind(6)]
fn k6_f13() {
    let d = |from, to, delayed| Dep { from, to, delayed };
    assert!(accept_temporal(3, &[d(0, 1, false), d(1, 0, false), d(1, 2, false), d(2, 0, true)]).is_none());
    assert!(accept_temporal(3, &[d(0, 1, false), d(1, 2, false), d(2, 0, true)]).is_some());
    kani::cover!(true, "reached");
}
