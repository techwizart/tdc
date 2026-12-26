//! Change files: a plan together with the author state that it was made from.
use crate::plan::{self, Operation, Plan};
use crate::sync::{Base, Decisions, Merged, Overrides, merge};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use tdc_backend::snapshot::Snapshot;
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
    let mut merged = None;
    let author = &crate::sync::steady(author, base.map(|b| &b.author), live);
    let (graph, overrides, deletes) = match base {
        Some(b) => {
            let m = merge(b, author, live, decisions, t)?;
            let parts = (m.graph.clone(), m.overrides.clone(), m.deletes.clone());
            let clean = m.conflicts.is_empty();
            merged = Some(m);
            if !clean {
                return Ok(Planned { merged, change: None });
            }
            parts
        }
        None => {
            // Without a base nothing here is known to be ours, whatever the names suggest.
            if !live.synthetic_identity && !live.objects.is_empty() {
                return err(
                    "E731",
                    format!(
                        "{} is not empty and there is no confirmed base; use an empty component or adopt the network explicitly",
                        live.root
                    ),
                );
            }
            (initial.apply(author), initial.clone(), BTreeSet::new())
        }
    };
    let mut p = plan::build(&plan::Request { graph: &graph, live, target: t, deletes: &deletes, approvals })?;
    listed_code(&p, &overrides, author, listed)?;
    plan::guard_contents(&mut p, live, |id| base.and_then(|b| b.author.node(id)).is_some_and(|n| n.content.is_some()), t);
    plan::reopen(&mut p, author, |id, key| overrides.get(id, key).is_some(), live, t);
    if let Some(m) = &merged {
        p.notes.extend(m.notes.iter().cloned());
    }
    if let Some(b) = base {
        review_optimizer(&mut p, &b.author, author);
    }
    p.intent = intent(author, &overrides);
    Ok(Planned { merged, change: Some(Change { format: CHANGE.into(), plan_hash: p.hash(), plan: p, author: author.clone(), overrides }) })
}
