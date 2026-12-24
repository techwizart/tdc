//! K9. With settled facts, the two passes do what the documented recursion does: a requested operator first requests
//! its inputs, and cooks if one of them cooked or if it has another reason. With open facts, two passes in a row
//! cover every way in which the facts can turn out. Three operators and every graph on them that has no cycle.
use crate::kernel::cook::*;

fn sure(b: bool) -> Tri {
    if b { Tri::Yes } else { Tri::No }
}

fn any_tri() -> Tri {
    let k: u8 = kani::any();
    if k == 0 {
        Tri::No
    } else if k == 1 {
        Tri::Maybe
    } else {
        Tri::Yes
    }
}

/// A settled value that the claim allows.
fn settled(claim: Tri) -> Tri {
    match claim {
        Tri::Maybe => sure(kani::any()),
        t => t,
    }
}

const ENDS: [(usize, usize); 3] = [(0, 1), (0, 2), (1, 2)];

/// The rule as the help words it. `cooked[k]` is empty until `k` was requested.
fn request(k: usize, wires: &[bool; 3], reason: &[bool; 3], cooked: &mut [Option<bool>; 3]) -> bool {
    if let Some(c) = cooked[k] {
        return c;
    }
    let mut cook = reason[k];
    let mut i = 0;
    while i < 3 {
        if ENDS[i].1 == k && wires[i] && request(ENDS[i].0, wires, reason, cooked) {
            cook = true;
        }
        i += 1;
    }
    cooked[k] = Some(cook);
    cook
}

#[kani::proof]
#[kani::unwind(5)]
fn k9_passes_follow_the_documented_recursion() {
    let wires: [bool; 3] = kani::any();
    let reason: [bool; 3] = kani::any();
    let shown: [bool; 3] = kani::any();
    let mut cooked = [None; 3];
    let mut k = 0;
    while k < 3 {
        if shown[k] {
            request(k, &wires, &reason, &mut cooked);
        }
        k += 1;
    }
    let link = |i: usize| Link { from: ENDS[i].0, to: ENDS[i].1, asks: sure(wires[i]), tells: sure(wires[i]) };
    let links = vec![link(0), link(1), link(2)];
    assert!(in_order(3, &links));
    let wanted = demand(3, &links, &vec![sure(shown[0]), sure(shown[1]), sure(shown[2])]);
    let point = |k: usize| Point { wanted: wanted[k], runs: Tri::Yes, emits: Tri::Yes, pending: sure(reason[k]), through: false };
    let r = pass(&links, &vec![point(0), point(1), point(2)]);
    let mut k = 0;
    while k < 3 {
        assert!(wanted[k] == sure(cooked[k].is_some()));
        assert!(r.cook[k] == sure(cooked[k] == Some(true)));
        k += 1;
    }
    kani::cover!(r.cook[2] == Tri::Yes && !reason[2], "a cook because of an input");
    kani::cover!(reason[0] && r.cook[0] == Tri::No, "a reason without a request");
    kani::cover!(wanted[0] == Tri::Yes && r.cook[0] == Tri::No, "a request without a reason");
}

/// Two passes with the same open facts and their settled versions.
#[kani::proof]
#[kani::unwind(5)]
fn k9_two_passes_cover_what_can_happen() {
    let (asks, tells) = ([any_tri(), any_tri(), any_tri()], [any_tri(), any_tri(), any_tri()]);
    let (own, runs, emits, first) = (
        [any_tri(), any_tri(), any_tri()],
        [any_tri(), any_tri(), any_tri()],
        [any_tri(), any_tri(), any_tri()],
        [any_tri(), any_tri(), any_tri()],
    );
    let through: [bool; 3] = kani::any();
    let open = |i: usize| Link { from: ENDS[i].0, to: ENDS[i].1, asks: asks[i], tells: tells[i] };
    let la = vec![open(0), open(1), open(2)];
    let (mut pa, mut pc) = (first, [settled(first[0]), settled(first[1]), settled(first[2])]);
    let mut round = 0;
    while round < 2 {
        // Facts may turn out differently in every pass.
        let one = |i: usize| Link { from: ENDS[i].0, to: ENDS[i].1, asks: settled(asks[i]), tells: settled(tells[i]) };
        let lc = vec![one(0), one(1), one(2)];
        let da = demand(3, &la, &vec![own[0], own[1], own[2]]);
        let dc = demand(3, &lc, &vec![settled(own[0]), settled(own[1]), settled(own[2])]);
        let a = |k: usize| Point { wanted: da[k], runs: runs[k], emits: emits[k], pending: pa[k], through: through[k] };
        let c = |k: usize| Point { wanted: dc[k], runs: settled(runs[k]), emits: settled(emits[k]), pending: pc[k], through: through[k] };
        let (va, vc) = (vec![a(0), a(1), a(2)], vec![c(0), c(1), c(2)]);
        let (ra, rc) = (pass(&la, &va), pass(&lc, &vc));
        let mut k = 0;
        while k < 3 {
            assert!(ra.cook[k] == Tri::Maybe || ra.cook[k] == rc.cook[k]);
            // New reasons arrive between two passes.
            let fresh = any_tri();
            pa[k] = either(left(&va[k], ra.due[k], ra.cook[k]), fresh);
            pc[k] = either(left(&vc[k], rc.due[k], rc.cook[k]), settled(fresh));
            k += 1;
        }
        kani::cover!(round == 1 && ra.cook[2] == Tri::Maybe && rc.cook[2] == Tri::Yes, "an open cook happens");
        kani::cover!(round == 1 && ra.cook[2] == Tri::Yes, "a certain cook in the second pass");
        round += 1;
    }
}
