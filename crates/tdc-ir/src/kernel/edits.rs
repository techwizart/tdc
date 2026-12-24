//! V2: field edits between two key-aligned finite maps, and their modeled application.
use vstd::prelude::*;

verus! {

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    pub key: u64,
    pub value: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Edit {
    pub key: u64,
    pub before: u64,
    pub after: u64,
}

/// Keys strictly increase, hence are unique.
pub open spec fn keys_sorted(s: Seq<Entry>) -> bool {
    forall|i: int, j: int| 0 <= i < j < s.len() ==> (#[trigger] s[i]).key < (#[trigger] s[j]).key
}

pub open spec fn same_domain(s: Seq<Entry>, t: Seq<Entry>) -> bool {
    &&& s.len() == t.len()
    &&& forall|i: int| 0 <= i < s.len() ==> (#[trigger] s[i]).key == t[i].key
}

pub open spec fn comparable(s: Seq<Entry>, t: Seq<Entry>) -> bool {
    keys_sorted(s) && same_domain(s, t)
}

pub open spec fn edits_sorted(e: Seq<Edit>) -> bool {
    forall|i: int, j: int| 0 <= i < j < e.len() ==> (#[trigger] e[i]).key < (#[trigger] e[j]).key
}

/// Mathematical meaning of the finite map represented by a sequence.
pub open spec fn lookup(s: Seq<Entry>, k: u64, v: u64) -> bool {
    exists|i: int| 0 <= i < s.len() && (#[trigger] s[i]).key == k && s[i].value == v
}

/// Every edit names an existing key, records the real old value and the target value,
/// and changes something.
pub open spec fn edits_sound(s: Seq<Entry>, t: Seq<Entry>, e: Seq<Edit>) -> bool {
    forall|j: int| 0 <= j < e.len() ==> {
        let x = #[trigger] e[j];
        &&& lookup(s, x.key, x.before)
        &&& lookup(t, x.key, x.after)
        &&& x.before != x.after
    }
}

pub open spec fn edits_complete(s: Seq<Entry>, t: Seq<Entry>, e: Seq<Edit>) -> bool {
    forall|i: int| 0 <= i < s.len() && (#[trigger] s[i]).value != t[i].value
        ==> exists|j: int| 0 <= j < e.len() && (#[trigger] e[j]).key == s[i].key
}

pub fn is_comparable(s: &Vec<Entry>, t: &Vec<Entry>) -> (r: bool)
    ensures
        r == comparable(s@, t@),
{
    if s.len() != t.len() {
        return false;
    }
    let mut i: usize = 0;
    while i < s.len()
        invariant
            s.len() == t.len(),
            i <= s.len(),
            forall|a: int, b: int| 0 <= a < b < i ==> (#[trigger] s@[a]).key < (#[trigger] s@[b]).key,
            forall|a: int| 0 <= a < i ==> (#[trigger] s@[a]).key == t@[a].key,
        decreases s.len() - i,
    {
        if s[i].key != t[i].key {
            assert(s@[i as int].key != t@[i as int].key);
            return false;
        }
        if i > 0 && s[i - 1].key >= s[i].key {
            assert(!(s@[i - 1].key < s@[i as int].key));
            return false;
        }
        i += 1;
    }
    true
}

/// Field edits turning `s` into `t`. Touches only keys whose value differs.
pub fn diff_entries(s: &Vec<Entry>, t: &Vec<Entry>) -> (e: Vec<Edit>)
    requires
        comparable(s@, t@),
    ensures
        edits_sorted(e@),
        edits_sound(s@, t@, e@),
        edits_complete(s@, t@, e@),
{
    let mut e: Vec<Edit> = Vec::with_capacity(s.len());
    let mut i: usize = 0;
    while i < s.len()
        invariant
            comparable(s@, t@),
            i <= s.len(),
            edits_sorted(e@),
            edits_sound(s@, t@, e@),
            forall|j: int| 0 <= j < e@.len() ==> exists|a: int| 0 <= a < i && s@[a].key == (#[trigger] e@[j]).key,
            forall|a: int| 0 <= a < i && (#[trigger] s@[a]).value != t@[a].value
                ==> exists|j: int| 0 <= j < e@.len() && (#[trigger] e@[j]).key == s@[a].key,
        decreases s.len() - i,
    {
        if s[i].value != t[i].value {
            let ghost old_e = e@;
            let x = Edit { key: s[i].key, before: s[i].value, after: t[i].value };
            e.push(x);
            proof {
                assert(e@ == old_e.push(x));
                assert(lookup(s@, x.key, x.before)) by {
                    assert(s@[i as int].key == x.key);
                }
                assert(lookup(t@, x.key, x.after)) by {
                    assert(s@[i as int].key == t@[i as int].key);
                    assert(t@[i as int].value == x.after);
                }
                assert forall|j: int| 0 <= j < e@.len() implies exists|a: int|
                    0 <= a < i + 1 && s@[a].key == (#[trigger] e@[j]).key by {
                    if j < old_e.len() {
                        assert(e@[j] == old_e[j]);
                        let a = choose|a: int| 0 <= a < i && s@[a].key == old_e[j].key;
                        assert(0 <= a < i + 1 && s@[a].key == e@[j].key);
                    } else {
                        assert(s@[i as int].key == e@[j].key);
                    }
                }
                assert forall|a: int| 0 <= a < i + 1 && (#[trigger] s@[a]).value != t@[a].value implies exists|j: int|
                    0 <= j < e@.len() && (#[trigger] e@[j]).key == s@[a].key by {
                    if a < i {
                        let j = choose|j: int| 0 <= j < old_e.len() && (#[trigger] old_e[j]).key == s@[a].key;
                        assert(e@[j] == old_e[j]);
                    } else {
                        assert(e@[old_e.len() as int].key == s@[a].key);
                    }
                }
                assert forall|a: int, b: int| 0 <= a < b < e@.len() implies (#[trigger] e@[a]).key < (#[trigger] e@[b]).key by {
                    assert(e@[a] == old_e[a]);
                    if b < old_e.len() {
                        assert(e@[b] == old_e[b]);
                    } else {
                        let c = choose|c: int| 0 <= c < i && s@[c].key == old_e[a].key;
                        assert(s@[c].key < s@[i as int].key);
                    }
                }
            }
        }
        i += 1;
    }
    e
}

/// Modeled conditional application. `None` when an edit does not match the source
/// (missing key or different old value), in which case nothing is applied.
pub fn apply_entries(s: &Vec<Entry>, e: &Vec<Edit>) -> (r: Option<Vec<Entry>>)
    requires
        keys_sorted(s@),
        edits_sorted(e@),
    ensures
        match r {
            Some(o) => {
                &&& o@.len() == s@.len()
                &&& forall|i: int| 0 <= i < s@.len() ==> (#[trigger] o@[i]).key == s@[i].key
                // edited keys take the new value
                &&& forall|i: int, j: int| 0 <= i < s@.len() && 0 <= j < e@.len()
                    && (#[trigger] s@[i]).key == (#[trigger] e@[j]).key
                    ==> o@[i].value == e@[j].after && s@[i].value == e@[j].before
                // untouched keys keep theirs
                &&& forall|i: int| 0 <= i < s@.len()
                    && (forall|j: int| 0 <= j < e@.len() ==> (#[trigger] e@[j]).key != s@[i].key)
                    ==> (#[trigger] o@[i]).value == s@[i].value
            },
            None => exists|j: int| 0 <= j < e@.len()
                && !lookup(s@, (#[trigger] e@[j]).key, e@[j].before),
        },
{
    let mut o: Vec<Entry> = Vec::with_capacity(s.len());
    let mut i: usize = 0;
    let mut j: usize = 0;
    while i < s.len()
        invariant
            keys_sorted(s@),
            edits_sorted(e@),
            i <= s.len(),
            j <= e.len(),
            o@.len() == i,
            forall|a: int| 0 <= a < i ==> (#[trigger] o@[a]).key == s@[a].key,
            // edits consumed so far belong to earlier source positions
            forall|b: int| 0 <= b < j ==> exists|a: int| 0 <= a < i && s@[a].key == (#[trigger] e@[b]).key,
            // pending edits are not among already copied keys
            forall|a: int, b: int| 0 <= a < i && j <= b < e@.len() ==> (#[trigger] s@[a]).key != (#[trigger] e@[b]).key,
            forall|a: int, b: int| 0 <= a < i && 0 <= b < j && (#[trigger] s@[a]).key == (#[trigger] e@[b]).key
                ==> o@[a].value == e@[b].after && s@[a].value == e@[b].before,
            forall|a: int| 0 <= a < i && (forall|b: int| 0 <= b < e@.len() ==> (#[trigger] e@[b]).key != s@[a].key)
                ==> (#[trigger] o@[a]).value == s@[a].value,
        decreases s.len() - i,
    {
        let cur = s[i];
        let ghost old_o = o@;
        if j < e.len() && e[j].key == cur.key {
            if e[j].before != cur.value {
                proof {
                    assert(!lookup(s@, e@[j as int].key, e@[j as int].before)) by {
                        assert forall|a: int| 0 <= a < s@.len() && (#[trigger] s@[a]).key == e@[j as int].key
                            implies s@[a].value != e@[j as int].before by {
                            if a < i { assert(s@[a].key < s@[i as int].key); }
                            if a > i { assert(s@[i as int].key < s@[a].key); }
                        }
                    }
                }
                return None;
            }
            o.push(Entry { key: cur.key, value: e[j].after });
            proof {
                assert forall|b: int| 0 <= b < j + 1 implies exists|a: int| 0 <= a < i + 1 && s@[a].key == (#[trigger] e@[b]).key by {
                    if b < j {
                        let a = choose|a: int| 0 <= a < i && s@[a].key == e@[b].key;
                        assert(0 <= a < i + 1 && s@[a].key == e@[b].key);
                    } else {
                        assert(s@[i as int].key == e@[b].key);
                    }
                }
                assert forall|a: int, b: int| 0 <= a < i + 1 && j + 1 <= b < e@.len() implies (#[trigger] s@[a]).key != (#[trigger] e@[b]).key by {
                    assert(e@[j as int].key < e@[b].key);
                }
                assert forall|a: int, b: int| 0 <= a < i + 1 && 0 <= b < j + 1 && (#[trigger] s@[a]).key == (#[trigger] e@[b]).key
                    implies o@[a].value == e@[b].after && s@[a].value == e@[b].before by {
                    if a < i {
                        assert(o@[a] == old_o[a]);
                        assert(s@[a].key < s@[i as int].key);
                    } else if b < j {
                        assert(e@[b].key < e@[j as int].key);
                    }
                }
            }
            j += 1;
        } else {
            if j < e.len() && e[j].key < cur.key {
                proof {
                    assert(!lookup(s@, e@[j as int].key, e@[j as int].before)) by {
                        assert forall|a: int| 0 <= a < s@.len() implies (#[trigger] s@[a]).key != e@[j as int].key by {
                            if a > i { assert(s@[i as int].key < s@[a].key); }
                        }
                    }
                }
                return None;
            }
            o.push(cur);
            proof {
                assert forall|b: int| j <= b < e@.len() implies s@[i as int].key != (#[trigger] e@[b]).key by {
                    if b > j { assert(e@[j as int].key < e@[b].key); }
                }
                assert forall|b: int| 0 <= b < j implies exists|a: int| 0 <= a < i + 1 && s@[a].key == (#[trigger] e@[b]).key by {
                    let a = choose|a: int| 0 <= a < i && s@[a].key == e@[b].key;
                    assert(0 <= a < i + 1 && s@[a].key == e@[b].key);
                }
                assert forall|a: int, b: int| 0 <= a < i + 1 && 0 <= b < j && (#[trigger] s@[a]).key == (#[trigger] e@[b]).key
                    implies o@[a].value == e@[b].after && s@[a].value == e@[b].before by {
                    if a < i {
                        assert(o@[a] == old_o[a]);
                    } else {
                        let c = choose|c: int| 0 <= c < i && s@[c].key == e@[b].key;
                        assert(s@[c].key < s@[i as int].key);
                    }
                }
            }
        }
        proof {
            assert forall|a: int| 0 <= a < i + 1 && (forall|b: int| 0 <= b < e@.len() ==> (#[trigger] e@[b]).key != s@[a].key)
                implies (#[trigger] o@[a]).value == s@[a].value by {
                if a < i { assert(o@[a] == old_o[a]); }
            }
            assert forall|a: int| 0 <= a < i + 1 implies (#[trigger] o@[a]).key == s@[a].key by {
                if a < i { assert(o@[a] == old_o[a]); }
            }
        }
        i += 1;
    }
    if j < e.len() {
        proof {
            assert(!lookup(s@, e@[j as int].key, e@[j as int].before));
        }
        return None;
    }
    Some(o)
}

/// Writing to a key whose value already agrees never happens.
pub open spec fn unchanged_untouched(s: Seq<Entry>, t: Seq<Entry>, e: Seq<Edit>) -> bool {
    forall|i: int, j: int| 0 <= i < s.len() && 0 <= j < e.len() && s[i].value == t[i].value
        ==> (#[trigger] s[i]).key != (#[trigger] e[j]).key
}

pub open spec fn destinations_unique(e: Seq<Edit>) -> bool {
    forall|i: int, j: int| 0 <= i < e.len() && 0 <= j < e.len() && i != j
        ==> (#[trigger] e[i]).key != (#[trigger] e[j]).key
}

pub proof fn sorted_edits_are_unique(e: Seq<Edit>)
    requires edits_sorted(e),
    ensures destinations_unique(e),
{
    assert forall|i: int, j: int| 0 <= i < e.len() && 0 <= j < e.len() && i != j
        implies (#[trigger] e[i]).key != (#[trigger] e[j]).key by {
        if i < j { assert(e[i].key < e[j].key); } else { assert(e[j].key < e[i].key); }
    }
}

pub proof fn sound_edits_skip_unchanged(s: Seq<Entry>, t: Seq<Entry>, e: Seq<Edit>)
    requires comparable(s, t), edits_sound(s, t, e),
    ensures unchanged_untouched(s, t, e),
{
    assert forall|i: int, j: int| 0 <= i < s.len() && 0 <= j < e.len() && s[i].value == t[i].value
        implies (#[trigger] s[i]).key != (#[trigger] e[j]).key by {
        if s[i].key == e[j].key {
            let x = e[j];
            let a = choose|a: int| 0 <= a < s.len() && (#[trigger] s[a]).key == x.key && s[a].value == x.before;
            let b = choose|b: int| 0 <= b < t.len() && (#[trigger] t[b]).key == x.key && t[b].value == x.after;
            assert(s[b].key == t[b].key);
            if a < i { assert(s[a].key < s[i].key); }
            if i < a { assert(s[i].key < s[a].key); }
            if b < i { assert(s[b].key < s[i].key); }
            if i < b { assert(s[i].key < s[b].key); }
            assert(false);
        }
    }
}

/// Generation followed by modeled application; the planner runs this as a self-check.
fn diff_core(s: &Vec<Entry>, t: &Vec<Entry>) -> (r: (Vec<Edit>, Vec<Entry>))
    requires
        comparable(s@, t@),
    ensures
        r.1@ =~= t@,
        edits_sorted(r.0@),
        edits_sound(s@, t@, r.0@),
        edits_complete(s@, t@, r.0@),
        s@ =~= t@ ==> r.0@.len() == 0,
{
    let e = diff_entries(s, t);
    let applied = apply_entries(s, &e);
    proof {
        assert forall|j: int| 0 <= j < e@.len() implies lookup(s@, (#[trigger] e@[j]).key, e@[j].before) by {}
        assert(applied is Some);
        let o = applied->Some_0;
        assert forall|i: int| 0 <= i < s@.len() implies #[trigger] o@[i] == t@[i] by {
            assert(o@[i].key == s@[i].key && s@[i].key == t@[i].key);
            if exists|j: int| 0 <= j < e@.len() && (#[trigger] e@[j]).key == s@[i].key {
                let j = choose|j: int| 0 <= j < e@.len() && (#[trigger] e@[j]).key == s@[i].key;
                assert(o@[i].value == e@[j].after);
                assert(lookup(t@, e@[j].key, e@[j].after));
                let m = choose|m: int| 0 <= m < t@.len() && (#[trigger] t@[m]).key == e@[j].key && t@[m].value == e@[j].after;
                assert(s@[m].key == t@[m].key);
                if m < i { assert(s@[m].key < s@[i].key); }
                if i < m { assert(s@[i].key < s@[m].key); }
                assert(m == i);
            } else {
                assert(s@[i].value == t@[i].value);
                assert(o@[i].value == s@[i].value);
            }
        }
        if s@ =~= t@ && e@.len() > 0 {
            let x = e@[0];
            let a = choose|a: int| 0 <= a < s@.len() && (#[trigger] s@[a]).key == x.key && s@[a].value == x.before;
            let b = choose|b: int| 0 <= b < t@.len() && (#[trigger] t@[b]).key == x.key && t@[b].value == x.after;
            assert(s@[b].key == t@[b].key);
            if a < b { assert(s@[a].key < s@[b].key); }
            if b < a { assert(s@[b].key < s@[a].key); }
            assert(false);
        }
    }
    match applied {
        Some(o) => (e, o),
        None => {
            assert(false);
            (e, Vec::new())
        }
    }
}

/// Theorem V2: applying the generated edits to the source yields the target, for any
/// length, with unique destinations, no write to an unchanged key and an empty self-diff.
pub fn diff_checked(s: &Vec<Entry>, t: &Vec<Entry>) -> (r: (Vec<Edit>, Vec<Entry>))
    requires
        comparable(s@, t@),
    ensures
        r.1@ =~= t@,
        edits_sorted(r.0@),
        destinations_unique(r.0@),
        edits_sound(s@, t@, r.0@),
        edits_complete(s@, t@, r.0@),
        unchanged_untouched(s@, t@, r.0@),
        s@ =~= t@ ==> r.0@.len() == 0,
{
    let r = diff_core(s, t);
    proof {
        sorted_edits_are_unique(r.0@);
        sound_edits_skip_unchanged(s@, t@, r.0@);
    }
    r
}

} // verus!
