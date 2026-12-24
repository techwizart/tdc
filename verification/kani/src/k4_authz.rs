//! K4. All request facts symbolic; 0, 1 and 2 targets, each count with a concrete list length.
use crate::kernel::authz::*;

fn any_request() -> RequestFacts {
    RequestFacts {
        session_expected: kani::any(),
        session_live: kani::any(),
        project_expected: kani::any(),
        project_live: kani::any(),
        root_expected: kani::any(),
        root_live: kani::any(),
        build_expected: kani::any(),
        build_live: kani::any(),
        base_revision: kani::any(),
        live_revision: kani::any(),
        plan_hash: kani::any(),
        approved_hash: kani::any(),
        cap_conditional_write: kani::any(),
        cap_object_identity: kani::any(),
        cap_status: kani::any(),
        projection_complete: kani::any(),
        policy_allows: kani::any(),
        mutation_enabled: kani::any(),
    }
}

fn any_target() -> TargetFacts {
    TargetFacts {
        handle_expected: kani::any(),
        handle_live: kani::any(),
        class_expected: kani::any(),
        class_live: kani::any(),
        owner_expected: kani::any(),
        owner_live: kani::any(),
        owner_confirmed: kani::any(),
        value_before: kani::any(),
        value_live: kani::any(),
        in_scope: kani::any(),
    }
}

fn any_prior() -> Prior {
    match kani::any::<u8>() % 4 {
        0 => Prior::None,
        1 => Prior::Acknowledged { hash: kani::any() },
        2 => Prior::Unresolved { hash: kani::any() },
        _ => Prior::Failed { hash: kani::any() },
    }
}

fn fresh_iff_justified<const N: usize>() -> Outcome {
    let f = any_request();
    let mut ts = Vec::with_capacity(N);
    for _ in 0..N {
        ts.push(any_target());
    }
    let prior = any_prior();
    let hash: u64 = kani::any();
    let o = decide(prior, hash, &f, &ts);
    if o == Outcome::Fresh {
        assert!(prior == Prior::None);
        assert!(f.session_expected == f.session_live && f.base_revision == f.live_revision);
        assert!(f.cap_conditional_write && f.cap_object_identity && f.cap_status);
        assert!(f.mutation_enabled && f.policy_allows && f.projection_complete);
        assert!(hash == f.approved_hash);
        for t in ts.iter() {
            assert!(t.handle_expected == t.handle_live && t.class_expected == t.class_live);
            assert!(t.owner_confirmed && t.owner_expected == t.owner_live);
            assert!(t.value_before == t.value_live && t.in_scope);
        }
    }
    // The converse: an unseen request with every fact in order is accepted.
    let mut justified = prior == Prior::None && hash == f.plan_hash && N > 0;
    justified &= f.mutation_enabled && f.cap_conditional_write && f.cap_object_identity && f.cap_status;
    justified &= f.projection_complete && f.policy_allows && hash != 0 && hash == f.approved_hash;
    for (want, have) in [
        (f.session_expected, f.session_live),
        (f.project_expected, f.project_live),
        (f.root_expected, f.root_live),
        (f.build_expected, f.build_live),
        (f.base_revision, f.live_revision),
    ] {
        justified &= want != 0 && want == have;
    }
    for t in ts.iter() {
        justified &= t.in_scope && t.owner_confirmed && t.value_before == t.value_live;
        justified &= t.handle_expected != 0 && t.handle_expected == t.handle_live;
        justified &= t.class_expected != 0 && t.class_expected == t.class_live;
        justified &= t.owner_expected != 0 && t.owner_expected == t.owner_live;
    }
    assert!(justified == (o == Outcome::Fresh));
    o
}

/// Every outcome that does not depend on the number of targets.
fn cover_request_outcomes(o: Outcome) {
    kani::cover!(o == Outcome::Denied(Deny::MutationDisabled), "mutation disabled");
    kani::cover!(o == Outcome::Denied(Deny::MissingCapability), "missing capability");
    kani::cover!(o == Outcome::Denied(Deny::StaleSession), "stale session");
    kani::cover!(o == Outcome::Denied(Deny::WrongTarget), "wrong target");
    kani::cover!(o == Outcome::Denied(Deny::NotApproved), "not approved");
    kani::cover!(o == Outcome::Denied(Deny::IncompleteProjection), "incomplete projection");
    kani::cover!(o == Outcome::Denied(Deny::PolicyDenied), "policy");
    kani::cover!(o == Outcome::Denied(Deny::StaleRevision), "stale base");
    kani::cover!(o == Outcome::Replay, "replay");
    kani::cover!(o == Outcome::ReusedId, "reused id");
    kani::cover!(o == Outcome::ResolveFirst, "unknown outcome is resolved first");
}

#[kani::proof]
#[kani::unwind(7)]
fn k4_empty_plan_is_never_fresh() {
    let o = fresh_iff_justified::<0>();
    assert!(o != Outcome::Fresh);
    kani::cover!(o == Outcome::Denied(Deny::NothingToDo), "nothing to do");
}

#[kani::proof]
#[kani::unwind(7)]
fn k4_one_target() {
    let o = fresh_iff_justified::<1>();
    cover_request_outcomes(o);
    kani::cover!(o == Outcome::Fresh, "authorized");
    kani::cover!(o == Outcome::Denied(Deny::OutOfScope), "out of scope");
    kani::cover!(o == Outcome::Denied(Deny::IdentityUnconfirmed), "substituted handle");
    kani::cover!(o == Outcome::Denied(Deny::OwnerUnconfirmed), "unconfirmed owner");
    kani::cover!(o == Outcome::Denied(Deny::ValueChanged), "manual edit");
}

#[kani::proof]
#[kani::unwind(7)]
fn k4_two_targets() {
    let o = fresh_iff_justified::<2>();
    kani::cover!(o == Outcome::Fresh, "authorized with two targets");
    kani::cover!(matches!(o, Outcome::Denied(_)), "denied");
}

/// Two submissions of one request id: the write counter grows at most once, and an
/// acknowledged replay is answered from the receipt even when the base has moved on.
#[kani::proof]
#[kani::unwind(4)]
fn k4_replay_adds_no_write() {
    let f = any_request();
    let ts = vec![any_target()];
    let h1 = f.plan_hash;
    let mut writes = 0u8;
    if decide(Prior::None, h1, &f, &ts) == Outcome::Fresh {
        writes += 1;
    }
    kani::assume(writes == 1);
    let mut later = f;
    later.live_revision = kani::any();
    let h2: u64 = kani::any();
    let second = decide(Prior::Acknowledged { hash: h1 }, h2, &later, &ts);
    if second == Outcome::Fresh {
        writes += 1;
    }
    assert!(writes == 1);
    if h1 == h2 {
        assert!(second == Outcome::Replay);
    } else {
        assert!(second == Outcome::ReusedId);
    }
    kani::cover!(second == Outcome::Replay && later.live_revision != f.base_revision, "replay after base moved");
    kani::cover!(second == Outcome::ReusedId, "reused id");
}
