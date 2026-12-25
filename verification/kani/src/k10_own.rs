//! K10. Ownership of custom parameters: whatever the facts are, nothing that a person made is removed or made again,
//! no value and no reader is lost without a yes, and what the program wants is there afterwards or the change is refused.
use crate::kernel::own::*;

fn any_facts() -> Facts {
    let k: u8 = kani::any();
    let origin = if k == 0 {
        Origin::Program
    } else if k == 1 {
        Origin::Adopted
    } else {
        Origin::Person
    };
    Facts { exists: kani::any(), origin, wanted: kani::any(), fits: kani::any(), survives: kani::any(), moved: kani::any(), used: kani::any(), exported: kani::any() }
}

#[kani::proof]
fn k10_nothing_of_a_person_is_lost_without_a_yes() {
    let f = any_facts();
    let (what, asks) = fate(f);
    let destroys = matches!(what, Fate::Remove | Fate::Remake);
    assert!(f.origin == Origin::Program || !destroys);
    if f.moved && !asks {
        assert!(what != Fate::Remove && what != Fate::Reset);
        assert!(what != Fate::Remake || f.survives);
    }
    assert!(!(f.used && destroys) || asks);
    // What the program still wants keeps the export that drives it, or nothing happens.
    assert!(!(f.exported && f.wanted) || !matches!(what, Fate::Remake | Fate::Reset));
    assert!(f.origin != Origin::Person || !f.exists || !f.wanted || asks || what == Fate::Refuse);
    assert_eq!(f.wanted, !matches!(what, Fate::Nothing | Fate::Remove | Fate::Release));
    kani::cover!(what == Fate::Refuse);
    kani::cover!(what == Fate::Release);
    kani::cover!(destroys && asks);
    kani::cover!(what == Fate::Keep);
}

#[kani::proof]
fn k10_only_untouched_gifts_of_the_host_go() {
    let g = Given { fresh: kani::any(), untouched: kani::any(), used: kani::any(), asked: kani::any(), leaves: kani::any() };
    let (what, asks) = gift(g);
    // Somebody may have worked on everything that existed before this step.
    assert!(what != Gift::Goes || g.fresh || g.untouched && !g.used && asks);
    assert_eq!(what == Gift::Stays, !(g.asked || g.leaves));
    kani::cover!(what == Gift::Goes && asks);
    kani::cover!(what == Gift::Goes && !asks);
    kani::cover!(what == Gift::Refuse);
}
