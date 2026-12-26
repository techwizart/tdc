//! Collects the facts about an approved plan and lets the verified kernel decide whether it may be sent.
use super::{Change, Client, Info};
use crate::plan::{self, Operation, Plan, observed};
use serde_json::{Value, json};
use tdc_backend::snapshot::{Ids, Object, RootObject, Snapshot, owner_tag};
use tdc_ir::kernel::authz::{Deny, Outcome, Prior, RequestFacts, TargetFacts, decide};
use tdc_schema::canon::{Interner, canonical};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Res, err};

/// What a person approved, and the limits set by the project.
pub struct Approval {
    pub plan_hash: String,
    pub revision: Option<String>,
    pub mutations: bool,
    /// Root and policy configured for the target.
    pub root: String,
    pub policy: String,
    pub request_id: String,
}

pub(super) fn deny_code(d: Deny) -> (&'static str, &'static str) {
    match d {
        Deny::MutationDisabled => ("E703", "writes to a host are disabled for this target"),
        Deny::MissingCapability => ("E702", "the host does not guarantee conditional writes, object identity and status queries"),
        Deny::StaleSession => ("E712", "the host session changed after planning"),
        Deny::WrongTarget => ("E712", "the plan was made for another project, root or build"),
        Deny::NotApproved => ("E710", "the approved hash is not the hash of this plan"),
        Deny::StaleRevision => ("E710", "the network changed after planning"),
        Deny::IncompleteProjection => ("E702", "the host did not show the whole network"),
        Deny::PolicyDenied => ("E610", "the policy of the project does not allow this plan"),
        Deny::OutOfScope => ("E731", "the plan leaves the managed root"),
        Deny::IdentityUnconfirmed => ("E712", "an operator is not the object that was planned for"),
        Deny::OwnerUnconfirmed => ("E712", "ownership of an operator is not confirmed"),
        Deny::ValueChanged => ("E710", "a field no longer holds its planned previous value"),
        Deny::NothingToDo => ("E801", "the plan has no operations"),
    }
}

/// Who an operator is.
struct Identity {
    handle: String,
    class: String,
    owner: Option<String>,
}

/// The operator that an operation is planned for, and the one that is there now. A new operator is authorized against the root.
fn identities(op: &Operation, p: &Plan, live: &Snapshot, o: Option<&Object>) -> (Option<Identity>, Option<Identity>) {
    if let Operation::CreateNode { .. } = op {
        let root = |r: &RootObject| Identity { handle: r.handle.clone(), class: "root".into(), owner: r.owner.clone() };
        return (p.root_object.as_ref().map(root), live.root_object.as_ref().map(root));
    }
    let planned = p
        .preconditions
        .get(op.id())
        .and_then(|c| Some(Identity { handle: c.handle.clone()?, class: c.class.clone(), owner: c.owner.clone() }));
    let now = o.and_then(|o| Some(Identity { handle: o.handle.clone()?, class: o.class.clone(), owner: o.owner.clone() }));
    (planned, now)
}

/// What an operation expects to find, and what is there now.
fn values(op: &Operation, live: &Snapshot, o: Option<&Object>, ids: &Ids, t: &Target) -> (Value, Value) {
    if let Operation::CreateNode { name, .. } = op {
        let free = !ids.contains_key(name) && o.is_none();
        return (json!("absent"), json!(if free { "absent" } else { "occupied" }));
    }
    match (op.change(), o) {
        (Some((key, was, _)), Some(o)) => {
            (json!(canonical(&was)), json!(observed(o, &live.fields(o, ids, t), &key).map(|v| canonical(&v))))
        }
        (_, o) => (json!("present"), json!(if o.is_some() { "present" } else { "absent" })),
    }
}

/// Facts about every operation, taken from the plan and from a fresh observation.
fn targets(p: &Plan, live: &Snapshot, t: &Target, pool: &mut Interner) -> Vec<TargetFacts> {
    let (ids, owned) = (live.ids(), live.owned());
    let ours = owner_tag(&p.project);
    let mut one = |op: &Operation| {
        let o = owned.get(op.id()).copied();
        let (planned, now) = identities(op, p, live, o);
        let (before, value) = values(op, live, o, &ids, t);
        let class_ok = planned.as_ref().is_some_and(|e| e.class == "root" || e.class == op.class());
        let mut text = |v: Option<&String>| v.map_or(0, |s| pool.text(s));
        TargetFacts {
            handle_expected: text(planned.as_ref().map(|e| &e.handle)),
            handle_live: text(now.as_ref().map(|n| &n.handle)),
            class_expected: text(planned.as_ref().filter(|_| class_ok).map(|e| &e.class)),
            class_live: text(now.as_ref().map(|n| &n.class)),
            owner_expected: text(planned.as_ref().and_then(|e| e.owner.as_ref())),
            owner_live: text(now.as_ref().and_then(|n| n.owner.as_ref())),
            owner_confirmed: now.as_ref().is_some_and(|n| n.owner.as_ref() == Some(&ours)),
            value_before: pool.value(&before),
            value_live: pool.value(&value),
            in_scope: true,
        }
    };
    p.operations.iter().map(&mut one).collect()
}

/// Names that a plan creates stay inside the root.
fn in_scope(p: &Plan, a: &Approval) -> bool {
    p.root == a.root
        && p.operations.iter().all(|o| match o {
            Operation::CreateNode { id, name, .. } if tdc_ir::graph::is_root(id) => name == tdc_ir::graph::ROOT_NAME,
            Operation::CreateNode { name, .. } | Operation::RenameNode { after: name, .. } => tdc_ir::graph::valid_path(name),
            _ => true,
        })
}

pub(super) fn authorize(client: &mut Client, prior: Prior, c: &Change, a: &Approval, t: &Target, pool: &mut Interner) -> Res<Outcome> {
    let p = &c.plan;
    let hash = pool.text(&c.plan_hash);
    // The journal answers before the host is asked, so a replay never looks like a stale request.
    if prior != Prior::None {
        let none = facts(pool, c, a, None, &client.info);
        return Ok(decide(prior, hash, &none, &vec![]));
    }
    if p.synthetic_identity {
        return err("E712", "the plan was made from a document; plan again from a snapshot of the host");
    }
    p.require_approvals()?;
    let live = observe_opened(client, p, &p.opened, t)?;
    let f = facts(pool, c, a, Some(&live), &client.info);
    // What the plan takes over counts as ours for the steps after that.
    let mut ts = targets(p, &live.claim(&p.adopted()), t, pool);
    let scope = in_scope(p, a);
    ts.iter_mut().for_each(|x| x.in_scope = scope);
    let o = decide(prior, hash, &f, &ts);
    // A substituted object also changes the revision. The more specific reason is reported.
    if o == Outcome::Denied(Deny::StaleRevision) {
        if ts.iter().any(|x| x.handle_expected == 0 || x.handle_expected != x.handle_live) {
            return Ok(Outcome::Denied(Deny::IdentityUnconfirmed));
        }
        if ts.iter().any(|x| !x.owner_confirmed) {
            return Ok(Outcome::Denied(Deny::OwnerUnconfirmed));
        }
    }
    Ok(o)
}

/// Fresh observation for a plan. The only way to one, so that plan, catalog and host always agree before a
/// write is authorized or the base moves.
pub(super) fn observe(client: &mut Client, p: &Plan, t: &Target) -> Res<Snapshot> {
    observe_opened(client, p, &[], t)
}

fn observe_opened(client: &mut Client, p: &Plan, opened: &[String], t: &Target) -> Res<Snapshot> {
    p.compatible(t)?;
    client.compatible(t)?;
    let live = client.snapshot_opened(&p.project, &p.root, opened, t)?;
    plan::compatible_host(&live.build, live.platform.as_deref(), t)?;
    Ok(live)
}

fn facts(pool: &mut Interner, c: &Change, a: &Approval, live: Option<&Snapshot>, info: &Info) -> RequestFacts {
    let p = &c.plan;
    let mut seen = |f: &dyn Fn(&Snapshot) -> String| live.map_or(0, |l| pool.text(&f(l)));
    let (session_live, project_live, root_live) = (seen(&|l| l.session.clone()), seen(&|l| l.project.clone()), seen(&|l| l.root.clone()));
    let (build_live, live_revision) = (seen(&|l| l.build.clone()), seen(&|l| l.revision()));
    let expected = a.revision.as_ref().is_none_or(|r| *r == p.base_revision);
    RequestFacts {
        session_expected: pool.text(&p.session),
        session_live,
        project_expected: pool.text(&p.project),
        project_live,
        root_expected: pool.text(&p.root),
        root_live,
        build_expected: pool.text(&p.build),
        build_live,
        base_revision: if expected { pool.text(&p.base_revision) } else { 0 },
        live_revision,
        plan_hash: pool.text(&c.plan_hash),
        approved_hash: pool.text(&a.plan_hash),
        cap_conditional_write: info.capabilities.conditional_write,
        cap_object_identity: info.capabilities.object_identity,
        cap_status: info.capabilities.status,
        projection_complete: live.is_some_and(|l| l.complete),
        policy_allows: p.policy == a.policy && plan::check_policy(p).is_ok(),
        mutation_enabled: a.mutations,
    }
}
