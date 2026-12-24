//! V3: authorization of one fresh write, separated from replay and unknown outcomes.
use vstd::prelude::*;

verus! {

/// Request-level facts. Integers are interned identifiers; 0 never denotes a value.
#[derive(Clone, Copy)]
pub struct RequestFacts {
    pub session_expected: u64,
    pub session_live: u64,
    pub project_expected: u64,
    pub project_live: u64,
    pub root_expected: u64,
    pub root_live: u64,
    pub build_expected: u64,
    pub build_live: u64,
    pub base_revision: u64,
    pub live_revision: u64,
    pub plan_hash: u64,
    pub approved_hash: u64,
    /// The host evaluates preconditions and writes in one critical section.
    pub cap_conditional_write: bool,
    /// The host exposes stable object handles for the session.
    pub cap_object_identity: bool,
    /// The host can answer a status query by request id.
    pub cap_status: bool,
    /// The snapshot covers every field named by the plan.
    pub projection_complete: bool,
    /// Every operation passed the policy and allowlist check.
    pub policy_allows: bool,
    /// Mutation was enabled explicitly for this target.
    pub mutation_enabled: bool,
}

/// Facts about one operation target.
#[derive(Clone, Copy)]
pub struct TargetFacts {
    pub handle_expected: u64,
    pub handle_live: u64,
    pub class_expected: u64,
    pub class_live: u64,
    pub owner_expected: u64,
    pub owner_live: u64,
    /// The host confirmed the ownership record (not inferred from path or name).
    pub owner_confirmed: bool,
    pub value_before: u64,
    pub value_live: u64,
    pub in_scope: bool,
}

/// What the durable journal knows about this request id.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prior {
    None,
    Acknowledged { hash: u64 },
    Unresolved { hash: u64 },
    Failed { hash: u64 },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Deny {
    MutationDisabled,
    MissingCapability,
    StaleSession,
    WrongTarget,
    NotApproved,
    StaleRevision,
    IncompleteProjection,
    PolicyDenied,
    OutOfScope,
    IdentityUnconfirmed,
    OwnerUnconfirmed,
    ValueChanged,
    NothingToDo,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Perform the write once.
    Fresh,
    /// Return the stored receipt. Zero additional writes.
    Replay,
    /// Same request id, different content (E711).
    ReusedId,
    /// Earlier outcome unknown: query status and snapshot, never write again.
    ResolveFirst,
    Denied(Deny),
}

pub open spec fn request_ok(f: RequestFacts) -> bool {
    &&& f.mutation_enabled
    &&& f.cap_conditional_write && f.cap_object_identity && f.cap_status
    &&& f.session_expected != 0 && f.session_expected == f.session_live
    &&& f.project_expected != 0 && f.project_expected == f.project_live
    &&& f.root_expected != 0 && f.root_expected == f.root_live
    &&& f.build_expected != 0 && f.build_expected == f.build_live
    &&& f.plan_hash != 0 && f.plan_hash == f.approved_hash
    &&& f.base_revision != 0 && f.base_revision == f.live_revision
    &&& f.projection_complete
    &&& f.policy_allows
}

pub open spec fn target_ok(t: TargetFacts) -> bool {
    &&& t.in_scope
    &&& t.handle_expected != 0 && t.handle_expected == t.handle_live
    &&& t.class_expected != 0 && t.class_expected == t.class_live
    &&& t.owner_confirmed && t.owner_expected != 0 && t.owner_expected == t.owner_live
    &&& t.value_before == t.value_live
}

pub open spec fn all_targets_ok(ts: Seq<TargetFacts>) -> bool {
    forall|i: int| 0 <= i < ts.len() ==> target_ok(#[trigger] ts[i])
}

/// Everything required before a first write.
pub open spec fn write_permitted(f: RequestFacts, ts: Seq<TargetFacts>) -> bool {
    request_ok(f) && ts.len() > 0 && all_targets_ok(ts)
}

fn check_request(f: &RequestFacts) -> (r: Option<Deny>)
    ensures
        r is None <==> request_ok(*f),
{
    if !f.mutation_enabled { return Some(Deny::MutationDisabled); }
    if !(f.cap_conditional_write && f.cap_object_identity && f.cap_status) {
        return Some(Deny::MissingCapability);
    }
    if f.session_expected == 0 || f.session_expected != f.session_live {
        return Some(Deny::StaleSession);
    }
    if f.project_expected == 0 || f.project_expected != f.project_live
        || f.root_expected == 0 || f.root_expected != f.root_live
        || f.build_expected == 0 || f.build_expected != f.build_live {
        return Some(Deny::WrongTarget);
    }
    if f.plan_hash == 0 || f.plan_hash != f.approved_hash { return Some(Deny::NotApproved); }
    if !f.projection_complete { return Some(Deny::IncompleteProjection); }
    if !f.policy_allows { return Some(Deny::PolicyDenied); }
    if f.base_revision == 0 || f.base_revision != f.live_revision {
        return Some(Deny::StaleRevision);
    }
    None
}

fn check_target(t: &TargetFacts) -> (r: Option<Deny>)
    ensures
        r is None <==> target_ok(*t),
{
    if !t.in_scope { return Some(Deny::OutOfScope); }
    if t.handle_expected == 0 || t.handle_expected != t.handle_live
        || t.class_expected == 0 || t.class_expected != t.class_live {
        return Some(Deny::IdentityUnconfirmed);
    }
    if !t.owner_confirmed || t.owner_expected == 0 || t.owner_expected != t.owner_live {
        return Some(Deny::OwnerUnconfirmed);
    }
    if t.value_before != t.value_live { return Some(Deny::ValueChanged); }
    None
}

/// Authorization of a request never seen before.
pub fn authorize_fresh(f: &RequestFacts, ts: &Vec<TargetFacts>) -> (r: Option<Deny>)
    ensures
        r is None <==> write_permitted(*f, ts@),
{
    match check_request(f) {
        Some(d) => return Some(d),
        None => {},
    }
    if ts.len() == 0 { return Some(Deny::NothingToDo); }
    let mut i: usize = 0;
    while i < ts.len()
        invariant
            i <= ts.len(),
            forall|k: int| 0 <= k < i ==> target_ok(#[trigger] ts@[k]),
        decreases ts.len() - i,
    {
        match check_target(&ts[i]) {
            Some(d) => {
                assert(!target_ok(ts@[i as int]));
                return Some(d);
            },
            None => {},
        }
        i += 1;
    }
    None
}

/// Theorem V3. `Fresh` holds exactly for unseen, fully justified requests; replay and
/// unknown outcomes are separate results and are decided before revision checks.
pub fn decide(prior: Prior, request_hash: u64, f: &RequestFacts, ts: &Vec<TargetFacts>) -> (o: Outcome)
    ensures
        o == Outcome::Fresh <==> (prior == Prior::None && request_hash == f.plan_hash
            && write_permitted(*f, ts@)),
        o == Outcome::Replay <==> prior == (Prior::Acknowledged { hash: request_hash }),
        prior == (Prior::Unresolved { hash: request_hash }) ==> o == Outcome::ResolveFirst,
        match prior {
            Prior::Acknowledged { hash } => hash != request_hash ==> o == Outcome::ReusedId,
            Prior::Unresolved { hash } => hash != request_hash ==> o == Outcome::ReusedId,
            Prior::Failed { hash } => o == Outcome::ReusedId || o == Outcome::ResolveFirst,
            Prior::None => true,
        },
{
    match prior {
        Prior::Acknowledged { hash } => {
            if hash == request_hash { Outcome::Replay } else { Outcome::ReusedId }
        },
        Prior::Unresolved { hash } => {
            if hash == request_hash { Outcome::ResolveFirst } else { Outcome::ReusedId }
        },
        Prior::Failed { hash } => {
            // A failed request may have left a partial write: a new id and plan are needed.
            if hash == request_hash { Outcome::ResolveFirst } else { Outcome::ReusedId }
        },
        Prior::None => {
            if request_hash != f.plan_hash {
                return Outcome::Denied(Deny::NotApproved);
            }
            match authorize_fresh(f, ts) {
                Some(d) => Outcome::Denied(d),
                None => Outcome::Fresh,
            }
        },
    }
}

/// Each requirement is necessary on its own: negating any one removes the permission.
/// With `decide`'s contract this is the denial half of V3, clause by clause.
pub proof fn each_missing_predicate_denies(f: RequestFacts, ts: Seq<TargetFacts>, i: int)
    ensures
        !f.mutation_enabled ==> !write_permitted(f, ts),
        !f.cap_conditional_write ==> !write_permitted(f, ts),
        !f.cap_object_identity ==> !write_permitted(f, ts),
        !f.cap_status ==> !write_permitted(f, ts),
        f.session_expected != f.session_live ==> !write_permitted(f, ts),
        f.project_expected != f.project_live ==> !write_permitted(f, ts),
        f.root_expected != f.root_live ==> !write_permitted(f, ts),
        f.build_expected != f.build_live ==> !write_permitted(f, ts),
        f.base_revision != f.live_revision ==> !write_permitted(f, ts),
        f.plan_hash != f.approved_hash ==> !write_permitted(f, ts),
        !f.projection_complete ==> !write_permitted(f, ts),
        !f.policy_allows ==> !write_permitted(f, ts),
        // an identity that was never observed is a missing one
        f.session_expected == 0 || f.project_expected == 0 || f.root_expected == 0 || f.build_expected == 0
            || f.base_revision == 0 || f.plan_hash == 0 ==> !write_permitted(f, ts),
        ts.len() == 0 ==> !write_permitted(f, ts),
        0 <= i < ts.len() ==> {
            let t = ts[i];
            (!t.in_scope || t.handle_expected == 0 || t.handle_expected != t.handle_live
                || t.class_expected == 0 || t.class_expected != t.class_live
                || !t.owner_confirmed || t.owner_expected == 0 || t.owner_expected != t.owner_live
                || t.value_before != t.value_live) ==> !write_permitted(f, ts)
        },
{
    if 0 <= i < ts.len() && all_targets_ok(ts) {
        assert(target_ok(ts[i]));
    }
}

/// Executable witness: a fully justified request is authorized, so `decide` does not
/// meet its contract by refusing everything.
pub fn valid_request_is_accepted(session: u64, revision: u64, hash: u64, handle: u64) -> (o: Outcome)
    requires
        session != 0, revision != 0, hash != 0, handle != 0,
    ensures
        o == Outcome::Fresh,
{
    let f = RequestFacts {
        session_expected: session, session_live: session,
        project_expected: 1, project_live: 1,
        root_expected: 2, root_live: 2,
        build_expected: 3, build_live: 3,
        base_revision: revision, live_revision: revision,
        plan_hash: hash, approved_hash: hash,
        cap_conditional_write: true, cap_object_identity: true, cap_status: true,
        projection_complete: true, policy_allows: true, mutation_enabled: true,
    };
    let t = TargetFacts {
        handle_expected: handle, handle_live: handle,
        class_expected: 4, class_live: 4,
        owner_expected: 5, owner_live: 5, owner_confirmed: true,
        value_before: 6, value_live: 6,
        in_scope: true,
    };
    let mut ts: Vec<TargetFacts> = Vec::with_capacity(1);
    ts.push(t);
    assert(ts@[0] == t);
    assert(target_ok(t));
    assert(all_targets_ok(ts@));
    decide(Prior::None, hash, &f, &ts)
}

} // verus!
