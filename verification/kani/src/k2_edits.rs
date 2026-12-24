//! K2. 0 to 3 fields with arbitrary u64 keys and values.
use crate::kernel::edits::*;

/// `N` fields of which exactly `K` differ. The case split over `K` gives the edit list a
/// concrete length; the harnesses below cover every `K` from 0 to `N`.
fn round_trip<const N: usize, const K: usize>() {
    let mut s = Vec::with_capacity(N);
    let mut t = Vec::with_capacity(N);
    for _ in 0..N {
        let key: u64 = kani::any();
        s.push(Entry { key, value: kani::any() });
        t.push(Entry { key, value: kani::any() });
    }
    kani::assume(is_comparable(&s, &t));
    let found = diff_entries(&s, &t);
    assert!(found.len() <= N);
    kani::assume(found.len() == K);
    let mut e = Vec::with_capacity(K);
    for k in 0..K {
        e.push(found[k]);
    }
    let o = apply_entries(&s, &e).unwrap();
    assert!(o.len() == N);
    let mut changed = 0;
    for i in 0..N {
        assert!(o[i].key == t[i].key && o[i].value == t[i].value);
        let mut edited = false;
        for k in 0..K {
            edited |= e[k].key == s[i].key;
        }
        assert!(edited == (s[i].value != t[i].value));
        changed += usize::from(edited);
    }
    assert!(changed == K);
    assert!(diff_entries(&o, &t).is_empty());
    kani::cover!(true, "reached");
}

#[kani::proof]
#[kani::unwind(5)]
#[kani::solver(cadical)]
fn k2_three_fields_no_edits() {
    round_trip::<3, 0>();
}

#[kani::proof]
#[kani::unwind(5)]
#[kani::solver(cadical)]
fn k2_three_fields_one_edit() {
    round_trip::<3, 1>();
}

#[kani::proof]
#[kani::unwind(5)]
#[kani::solver(cadical)]
fn k2_three_fields_two_edits() {
    round_trip::<3, 2>();
}

#[kani::proof]
#[kani::unwind(5)]
#[kani::solver(cadical)]
fn k2_three_fields_three_edits() {
    round_trip::<3, 3>();
}

#[kani::proof]
#[kani::unwind(5)]
#[kani::solver(cadical)]
fn k2_smaller_domains() {
    round_trip::<0, 0>();
    round_trip::<1, 0>();
    round_trip::<1, 1>();
    round_trip::<2, 0>();
    round_trip::<2, 1>();
    round_trip::<2, 2>();
}

/// The case split is exhaustive: three fields never give more than three edits, and each
/// count from 0 to 3 occurs.
#[kani::proof]
#[kani::unwind(5)]
#[kani::solver(cadical)]
fn k2_case_split_is_exhaustive() {
    let mut s = Vec::with_capacity(3);
    let mut t = Vec::with_capacity(3);
    for key in 0..3 {
        s.push(Entry { key, value: kani::any() });
        t.push(Entry { key, value: kani::any() });
    }
    let n = diff_entries(&s, &t).len();
    assert!(n <= 3);
    kani::cover!(n == 0, "no edit");
    kani::cover!(n == 1, "one edit");
    kani::cover!(n == 2, "two edits");
    kani::cover!(n == 3, "three edits");
}

/// A plan whose old value no longer matches is refused as a whole.
#[kani::proof]
#[kani::unwind(5)]
fn k2_changed_source_is_refused() {
    let a = Entry { key: 1, value: kani::any() };
    let b = Entry { key: 2, value: kani::any() };
    let e = vec![Edit { key: kani::any(), before: kani::any(), after: kani::any() }];
    let s = vec![a, b];
    let r = apply_entries(&s, &e);
    let matches = (e[0].key == 1 && e[0].before == a.value) || (e[0].key == 2 && e[0].before == b.value);
    assert_eq!(r.is_some(), matches);
    kani::cover!(r.is_none() && e[0].key == 2, "stale old value");
    kani::cover!(r.is_some(), "accepted edit");
}
