//! K3. Full 64-bit value domain; two independent slots.
use crate::kernel::merge::*;

fn plain(base: u64, author: u64, live: u64) -> FieldFacts {
    FieldFacts { author_base: base, base, author, live, has_override: false, pinned: false, writable: true }
}

#[kani::proof]
fn k3_one_sided_identical_divergent() {
    let (b, a, l): (u64, u64, u64) = (kani::any(), kani::any(), kani::any());
    let r = resolve_field(&plain(b, a, l));
    if a == b {
        assert!(r == Resolution::Value(l));
    } else if l == b {
        assert!(r == Resolution::Value(a));
    } else if a == l {
        assert!(r == Resolution::Value(a));
    } else {
        assert!(r == Resolution::Divergent);
    }
    kani::cover!(r == Resolution::Divergent, "conflict");
    kani::cover!(a != b && a == l, "identical change");
    kani::cover!(a != b && l == b, "author only");
    kani::cover!(a == b && l != b, "live only");
}

#[kani::proof]
fn k3_independent_slots_merge() {
    let (b0, b1, a0, l1): (u64, u64, u64, u64) = (kani::any(), kani::any(), kani::any(), kani::any());
    kani::assume(a0 != b0 && l1 != b1);
    let s0 = resolve_field(&plain(b0, a0, b0));
    let s1 = resolve_field(&plain(b1, b1, l1));
    assert!(s0 == Resolution::Value(a0) && s1 == Resolution::Value(l1));
    kani::cover!(true, "both slots changed");
}

#[kani::proof]
fn k3_protected_pinned_and_masked() {
    let f = FieldFacts {
        author_base: kani::any(),
        base: kani::any(),
        author: kani::any(),
        live: kani::any(),
        has_override: kani::any(),
        pinned: kani::any(),
        writable: kani::any(),
    };
    let r = resolve_field(&f);
    if let Resolution::Value(v) = r {
        // No accepted value ever discards a live edit.
        assert!(f.live == f.base || v == f.live);
        if !f.writable {
            assert!(v == f.base);
        }
        if f.writable && f.pinned {
            assert!(v == f.base);
        }
    }
    if !f.writable && (f.live != f.base || f.author != f.author_base) {
        assert!(r == Resolution::Protected);
    }
    kani::cover!(r == Resolution::Protected, "protected");
    kani::cover!(r == Resolution::SourceMasked, "masked");
    kani::cover!(r == Resolution::PinEdited, "pin edited");
    kani::cover!(f.pinned && matches!(r, Resolution::Value(_)) && f.author != f.author_base, "pin survives");
}
