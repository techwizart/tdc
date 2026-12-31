//! `tdl plan`: the difference between the program and an observation, as a change that a person can review.
use super::args::Common;
use super::context::{Ctx, conflicts};
use super::output::{Output, pretty};
use clap::Args;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tdl::client::{Change, Store, embody_calls, plan_change, ruleset};
use tdl::compiler::Native;
use tdl::diag::Res;
use tdl::files::write_atomic;
use tdl::optimizer::Options;
use tdl::project::GENERATOR;
use tdl::readiness::Readiness;
use tdl::snapshot::Snapshot;
use tdl::sync::{Base, Conflict, Overrides, optimizer_options};

#[derive(Args, Default)]
pub(super) struct PlanArgs {
    pub(super) file: Option<PathBuf>,
    /// Snapshot (JSON) or TDXN document. Default: read the host
    #[arg(long)]
    pub(super) against: Option<PathBuf>,
    #[arg(long)]
    pub(super) out: Option<PathBuf>,
    /// Approval listed by an earlier plan, for example state:main/lag1
    #[arg(long)]
    pub(super) approve: Vec<String>,
    /// Take over an operator that people made and that the program describes, with everything in it, or '*'. Repeat for more
    #[arg(long)]
    pub(super) adopt: Vec<String>,
    /// Conflict decision ADDRESS=source|live|pin
    #[arg(long)]
    pub(super) decide: Vec<String>,
    /// Also print the reviewed Embody calls. They are never sent
    #[arg(long)]
    pub(super) embody: bool,
}

pub(super) fn plan(c: &Common, a: PlanArgs) -> Res<Output> {
    Ok(plan_in(&Ctx::new(c, a.file.as_deref())?, a)?.output())
}

/// What planning leads to. `Output` is how a command prints it.
pub(super) enum Planned {
    /// Nothing can be planned before somebody decides these.
    Conflicts(Vec<Conflict>),
    Ready {
        /// The program that was planned.
        program: Box<Native>,
        change: Box<Change>,
        report: Value,
    },
}

impl Planned {
    pub(super) fn output(self) -> Output {
        match self {
            Planned::Conflicts(all) => Output::Failed(json!({"ok": false, "conflicts": conflicts(&all)}), 3),
            Planned::Ready { report, .. } => Output::Json(report),
        }
    }
}

/// Plans in a project that is open already. `x` belongs to the file of `a`.
pub(super) fn plan_in(x: &Ctx, a: PlanArgs) -> Res<Planned> {
    let decisions = x.decisions(&a.decide)?;
    // A program with an error needs no host, so it is compiled first, for the network that was confirmed last.
    let expected = x.p.network_optimizer(&decisions)?;
    let mut n = placed(x, a.file.as_deref(), &expected)?;
    let (mut live, host) = x.observe(a.against.as_deref(), &a.adopt)?;
    let start = Start::find(x, &live, host.is_some())?;
    // The optimizer has to know the same network as the merge.
    let found = optimizer_options(expected.level, Some(&start.overrides), start.base.as_ref(), &decisions);
    if found != expected {
        n = placed(x, a.file.as_deref(), &found)?;
    }
    if live.synthetic_identity {
        tdl::tdxn::assume_identity(&mut live, &n.graph);
    }
    let approved = a.approve.into_iter().collect();
    let p = plan_change(&n.graph, start.base.as_ref(), &live, &start.overrides, &decisions, &approved, &x.p.listed(), &x.p.target)?;
    let Some(mut ch) = p.change else {
        return Ok(Planned::Conflicts(p.merged.map_or(vec![], |m| m.conflicts)));
    };
    if host.is_some() && !ch.plan.control_lists().is_empty() {
        let more = x.p.connect()?.control_approvals(&x.p.manifest.project.id, &x.p.info().root, &ch.plan)?;
        ch.require(more);
    }
    let in_advance = &x.p.manifest.policy.auto_approve;
    let by_project = ch.approve(|token| in_advance.iter().any(|k| k.covers(token)));
    let calls = if a.embody { json!(embody_calls(&ch.plan, &live, GENERATOR, &x.p.target)?) } else { Value::Null };
    if let Some(o) = &a.out {
        write_atomic(o, pretty(&json!(ch)).as_bytes())?;
    }
    let mut v = json!({"ok": true, "plan_hash": ch.plan_hash, "base_revision": ch.plan.base_revision, "operations": ch.plan.operations, "state": ch.plan.state,
        "approvals_missing": ch.plan.missing_approvals(), "approved_by_project": by_project, "overrides": ch.overrides, "pulses_not_executed": ch.plan.pulses, "notes": start.notes(&ch.plan.notes), "written": a.out});
    v["changes"] = json!(ch.plan.changes());
    if start.base.is_some() || n.graph.optimized.is_some() {
        let from = start.base.as_ref().map(|b| ruleset(&b.author));
        v["optimizer"] = json!({"network": from, "program": ruleset(&n.graph)});
    }
    if a.embody {
        v["embody_calls_preview"] = calls;
    }
    let r = Readiness::of(&n, &x.p.target).for_plan(&ch.plan, &live, host.as_ref(), x.p.info().mutations, start.unfinished);
    v["readiness"] = json!(r);
    v["unresolved"] = json!(r.unresolved);
    v["unmodeled"] = json!(r.unmodeled);
    Ok(Planned::Ready { program: Box::new(n), change: Box::new(ch), report: v })
}

/// The compiled program. New operators get their place in the sorted network at once.
fn placed(x: &Ctx, file: Option<&Path>, o: &Options) -> Res<Native> {
    let (name, text) = x.p.source(file)?;
    let mut n = x.p.native_with(&name, &text, &x.patch, o.clone())?;
    let l = tdl::layout::layout(&n, &Default::default());
    for node in &mut n.graph.nodes {
        node.position = l.positions.get(&node.id).copied().unwrap_or(node.position);
    }
    Ok(n)
}

/// What a plan starts from: the network as it was confirmed last.
struct Start {
    base: Option<Base>,
    overrides: Overrides,
    /// The base has the operators of a request that stopped in the middle.
    resumed: bool,
    /// The project had a network, and nothing of it is left.
    lost: bool,
    /// An earlier request has no known outcome. A locked store means that another process is applying something right now.
    unfinished: bool,
}

impl Start {
    fn find(x: &Ctx, live: &Snapshot, host: bool) -> Res<Start> {
        let known = if live.synthetic_identity { None } else { Store::read_base(&x.p.session_dir())? };
        // A missing network is sent again.
        let lost = known.as_ref().is_some_and(|b| b.lost(live));
        let base = known.filter(|_| !lost);
        let overrides = if live.synthetic_identity { Overrides::default() } else { x.p.overrides(base.as_ref())? };
        let store = (host && x.p.session_dir().join("journal.jsonl").exists()).then(|| x.p.store());
        let unfinished = store.as_ref().is_some_and(|s| s.as_ref().map_or(true, |s| !s.journal.open_requests().is_empty()));
        let resumed = store.and_then(Result::ok).and_then(|s| s.resumed(live, &x.p.target));
        let (resumed, base) = (resumed.is_some(), resumed.or(base));
        Ok(Start { base, overrides, resumed, lost, unfinished })
    }

    fn notes(&self, plan: &[String]) -> Vec<String> {
        let mut notes = plan.to_vec();
        if self.resumed {
            notes.push("a request stopped in the middle; this plan goes on with the operators that it had made".into());
        }
        if self.lost {
            notes.push("nothing of the earlier network is left; this plan creates all of it again".into());
        }
        notes
    }
}
