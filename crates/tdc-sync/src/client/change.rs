//! Change files: a plan together with the author state that it was made from.
use crate::plan::{self, Operation, Plan};
use crate::sync::{Base, Decisions, Merged, Overrides, merge};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use tdc_backend::snapshot::{Object, Snapshot};
use tdc_ir::graph::Graph;
use tdc_schema::canon::{digest, sha256_hex};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, err};

/// A plan with the author state that becomes the base after confirmation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub format: String,
    pub plan_hash: String,
    pub plan: Plan,
    pub author: Graph,
    pub overrides: Overrides,
}

pub const CHANGE: &str = "tdl.change/1";

/// Optimizer of a graph, `O0` for the reference build.
pub fn ruleset(g: &Graph) -> &str {
    g.optimized.as_ref().map_or("O0", |o| &o.ruleset)
}

fn intent(author: &Graph, o: &Overrides) -> String {
    digest(&json!({"author": author, "overrides": o}))
}

impl Change {
    pub fn parse(text: &str) -> Res<Change> {
        let c: Change = serde_json::from_str(text).map_err(|e| Diagnostic::error("E801", format!("not a change file: {e}")))?;
        c.check()?;
        Ok(c)
    }

    /// The file must be exactly what the planner wrote.
    pub(super) fn check(&self) -> Res<()> {
        if self.format != CHANGE || self.plan.format != plan::FORMAT {
            return err("E801", "unsupported change file version");
        }
        if self.plan.hash() != self.plan_hash || self.plan.intent != intent(&self.author, &self.overrides) {
            return err("E710", "the change file was altered after planning");
        }
        plan::check_policy(&self.plan)
    }

    /// Adds approvals that only the host could tell. The hash covers them, so nothing can be approved for another plan.
    pub fn require(&mut self, approvals: Vec<String>) {
        self.plan.approvals_required.extend(approvals);
        self.plan_hash = self.plan.hash();
    }

    /// Gives the missing approvals for which `yes` says so, and returns them. Asked last, when everything that needs one is known.
    pub fn approve(&mut self, yes: impl Fn(&str) -> bool) -> Vec<String> {
        let given: Vec<String> = self.plan.missing_approvals().into_iter().filter(|a| yes(a)).cloned().collect();
        self.plan.approvals.extend(given.iter().cloned());
        self.plan_hash = self.plan.hash();
        given
    }
}

pub struct Planned {
    pub merged: Option<Merged>,
    /// Absent when conflicts need a decision.
    pub change: Option<Change>,
}

/// The policy, the pins and the learned interface all speak about the file that the program names.
fn keeps_files(o: &Overrides) -> Res<()> {
    let file = format!("par.{}", tdc_ir::graph::TOX);
    let Some((id, _)) = o.fields.iter().find(|f| f.1.contains_key(&file)) else { return Ok(()) };
    let m = format!("an override cannot give {id} another file; learn the file and use it in the program");
    Err(Diagnostic::error("E610", m).path(id))
}

/// Below the policy without limits, code comes from the program or from a file that the project lists, also when an override brings it. `listed` are
/// the hashes of these files. A text that somebody wrote in the network may stay there; only a plan that would write it somewhere is refused.
fn listed_code(p: &Plan, o: &Overrides, author: &Graph, listed: &BTreeSet<String>) -> Res<()> {
    let known = |h: &String| listed.contains(h) || author.nodes.iter().any(|n| n.content.as_ref().is_some_and(|c| c.sha256 == *h));
    for op in p.operations.iter().filter(|_| p.policy != "open") {
        let text = match op {
            Operation::CreateNode { content: Some(c), .. } | Operation::SetContent { after: c, .. } => c,
            _ => continue,
        };
        if o.get(op.id(), "content").is_some() && !known(&sha256_hex(text.as_bytes())) {
            let m = format!("policy `{}` does not allow the text that an override gives {}: no listed file holds it", p.policy, op.id());
            let fix = format!(
                "put it into a file, list that in the manifest and use it in the program, or run `tdl sync release {} content`",
                op.id()
            );
            return Err(Diagnostic::error("E610", m).path(op.id()).fix(fix, None));
        }
    }
    Ok(())
}

/// Puts the steps in front that make operators of people ones of the program. A yes to a component covers everything in it.
fn take_over(p: &mut Plan, seen: &Snapshot, taken: &[(String, String)]) {
    let step = |(id, name): &(String, String)| {
        let o = seen.object(name).expect("it was found there");
        Operation::AdoptNode { id: id.clone(), expected_type: o.class.clone(), name: name.clone(), handle: o.handle.clone() }
    };
    let mut all = vec![];
    for (id, name) in crate::sync::roots(taken) {
        let within = taken.iter().filter(|(_, n)| n.starts_with(&format!("{name}/"))).count();
        all.push(if within > 0 { format!("{name} (with {within} more in it)") } else { name.clone() });
        p.approvals_required.insert(format!("adopt:{id}"));
    }
    if !all.is_empty() {
        p.notes.push(format!("taken over as they are: {}; only the other steps of this plan change something about them", all.join(", ")));
    }
    let left = |o: &&Object| seen.covers(&o.name) && seen.by_logical(o).is_none() && !taken.iter().any(|(_, n)| *n == o.name);
    for o in seen.objects.iter().filter(left) {
        let why = crate::sync::made_by(o, seen).unwrap_or_else(|| "the program does not describe it".into());
        p.notes.push(format!("{} stays with whoever made it: {why}", o.name));
    }
    p.operations.splice(0..0, taken.iter().map(step));
    (p.base_revision, p.opened) = (seen.revision(), seen.opened.clone());
}

/// Another optimizer can change every operator that it made, so a person approves the move.
fn review_optimizer(p: &mut Plan, base: &Graph, author: &Graph) {
    let (from, to) = (ruleset(base), ruleset(author));
    // Without operators in the base nothing exists that could change its shape.
    if from == to || p.operations.is_empty() || base.nodes.is_empty() {
        return;
    }
    p.notes.push(format!(
        "the network was built with optimizer {from} and this plan moves it to {to}; review the operators that appear and disappear"
    ));
    p.approvals_required.insert(format!("optimizer:{to}"));
}

/// Merges the author graph with the confirmed base and the observation, then plans the difference.
/// `initial` holds the overrides kept in Git. They matter only when no base exists yet. `listed` are the hashes of the files that the project permits.
#[allow(clippy::too_many_arguments)]
pub fn plan_change(
    author: &Graph,
    base: Option<&Base>,
    live: &Snapshot,
    initial: &Overrides,
    decisions: &Decisions,
    approvals: &BTreeSet<String>,
    listed: &BTreeSet<String>,
    t: &Target,
) -> Res<Planned> {
    author.require_applicable()?;
    for o in [Some(initial), base.map(|b| &b.overrides)].into_iter().flatten() {
        keeps_files(o)?;
    }
    // What is taken over counts as confirmed, in the state in which it is now.
    let (seen, adoption) = (live, if live.adopting.is_empty() { None } else { Some(crate::sync::adopt(author, base, live, initial, t)?) });
    let (base, live) = adoption.as_ref().map_or((base, live), |a| (Some(&a.base), &a.live));
    let author = &crate::sync::steady(author, base.map(|b| &b.author), live, t);
    let merged = base.map(|b| merge(b, author, live, decisions, t)).transpose()?;
    let mut lost = vec![];
    let (graph, overrides, deletes) = match &merged {
        Some(m) if !m.conflicts.is_empty() => return Ok(Planned { merged, change: None }),
        Some(m) => (m.graph.clone(), m.overrides.clone(), m.deletes.clone()),
        // Without a base nothing here is known to be ours, whatever the names suggest.
        None if !live.synthetic_identity && !live.objects.is_empty() => {
            let m = "is not empty and there is no confirmed base, so nothing in it is known to be of this program";
            let fix = "use an empty component; or `tdl plan --adopt '*'` shows what it means to take over what the program describes";
            return Err(Diagnostic::error("E731", format!("{} {m}", live.root)).fix(fix, None));
        }
        None => {
            let mut own = initial.clone();
            lost = own.drop_lost(author, live);
            (own.apply_in(author, live, t), own, BTreeSet::new())
        }
    };
    let mut p = plan::build(&plan::Request { graph: &graph, live, target: t, deletes: &deletes, approvals })?;
    listed_code(&p, &overrides, author, listed)?;
    plan::guard_contents(&mut p, live, |id| base.and_then(|b| b.author.node(id)).is_some_and(|n| n.content.is_some()), t);
    plan::reopen(&mut p, author, |id, key| overrides.get(id, key).is_some(), live, t);
    p.notes.extend(lost);
    if let Some(m) = &merged {
        p.notes.extend(m.notes.iter().cloned());
    }
    if let Some(b) = base {
        review_optimizer(&mut p, &b.author, author);
    }
    if let Some(a) = &adoption {
        take_over(&mut p, seen, &a.taken);
    }
    p.intent = intent(author, &overrides);
    Ok(Planned { merged, change: Some(Change { format: CHANGE.into(), plan_hash: p.hash(), plan: p, author: author.clone(), overrides }) })
}
