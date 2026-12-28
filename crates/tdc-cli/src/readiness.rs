//! What a successful compilation does and does not show. Each status answers one question.
use crate::client::Info;
use crate::compiler::Native;
use crate::graph::{Driver, EXPORTS, Graph, is_component};
use crate::plan::Plan;
use crate::schema::{Params, Target};
use crate::snapshot::Snapshot;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Readiness {
    /// `passed`. A type error stops the command, so no other value is reported.
    pub typecheck: &'static str,
    /// `complete`: every operation has a native form. `blocked`: see the diagnostics.
    pub lowering: &'static str,
    /// `passed`: ports, families and cycles agree with a contract for every operator. `partial`: some operators
    /// have no contract, or lowering is blocked. `failed`: a known contract is violated.
    pub structural_validation: &'static str,
    /// Result of two ticks of the CPU model: `modeled`, `partial` or `unsupported`. Never evidence about TouchDesigner.
    pub simulation: &'static str,
    /// `unknown`, or `modeled` for a plan against the simulated host. No live conformance exists in this stage.
    pub live_conformance: &'static str,
    pub unresolved_count: usize,
    /// True only for a plan that is complete, fully resolved, approved, permitted by the project and backed by
    /// the conformance above. With `modeled` conformance it refers to the simulated host only.
    pub safe_to_apply: bool,
    /// Why `safe_to_apply` is false.
    pub reasons: Vec<String>,
    #[serde(skip)]
    pub unresolved: Vec<String>,
    /// How many operators of a class the analysis does not know.
    #[serde(skip)]
    pub unmodeled: BTreeMap<String, usize>,
}

/// Most inputs, outputs and operators in one parameter that the bridge takes. The same as `MOST` in `rules.py`.
pub const MOST: usize = 1000;

/// Why a program that compiles cannot be sent, as far as that is known without a host.
pub fn unsendable(g: &Graph, t: &Target) -> Vec<String> {
    let mut out: Vec<String> = g.blockers.iter().map(|b| b.message.clone()).collect();
    for n in &g.nodes {
        if n.inputs.len() > MOST || n.inputs.iter().flatten().any(|w| w.out as usize >= MOST) {
            out.push(format!("{}: a plan holds at most {MOST} inputs and outputs of an operator; join them in several steps", n.id));
        }
        for (k, d) in &n.params {
            if matches!(d, Driver::References { targets } if targets.len() > MOST) {
                out.push(format!("{}.{k}: a plan holds at most {MOST} operators in one parameter", n.id));
            }
            if let Driver::Export { source, .. } = d
                && g.node(source).is_some_and(|s| !s.params.contains_key(EXPORTS))
            {
                out.push(format!(
                    "{}.{k}: a signal needs an expression here, which policy `{}` does not permit; write `(export ...)`",
                    n.id, g.policy
                ));
            }
            let counts = t.catalog.classes.get(&n.class).and_then(|c| c.params.get(k)).is_some_and(|p| p.ty == Params::SEQUENCE);
            if counts && !matches!(d, Driver::KeepObserved | Driver::ResetToDefault) {
                out.push(format!("{}.{k}: the host counts the numbered blocks itself; write only the blocks", n.id));
            }
        }
    }
    out
}

impl Readiness {
    pub fn of(n: &Native, t: &Target) -> Readiness {
        let g = &n.graph;
        let blocked = !g.blockers.is_empty();
        // A component has the connectors that its contents give it.
        let ports = |x: &crate::graph::Node| is_component(&x.id) || !t.unsure(&x.class, x.inputs.len());
        let described = g.nodes.iter().all(|x| t.adapters.classes.contains_key(&x.class) && ports(x));
        let structural = if !blocked && g.check(t).is_err() {
            "failed"
        } else if blocked || !described || !n.logical.certificate.unresolved.is_empty() {
            "partial"
        } else {
            "passed"
        };
        let unresolved: BTreeSet<&String> = g.unresolved.iter().chain(&n.logical.certificate.unresolved).collect();
        let mut r = Readiness {
            typecheck: "passed",
            lowering: if blocked { "blocked" } else { "complete" },
            structural_validation: structural,
            simulation: crate::sim::coverage(&n.logical.program, t),
            live_conformance: "unknown",
            unresolved_count: unresolved.len(),
            safe_to_apply: false,
            reasons: vec![],
            unresolved: unresolved.into_iter().cloned().collect(),
            unmodeled: n.logical.certificate.unmodeled.iter().map(|(class, at)| (class.clone(), at.len())).collect(),
        };
        r.reasons = r.open();
        r.reasons.push("nothing was compared with a host; only a plan can be safe to apply".into());
        r
    }

    fn open(&self) -> Vec<String> {
        let mut v = vec![];
        if self.lowering != "complete" {
            v.push("lowering is blocked".into());
        }
        if self.structural_validation != "passed" {
            v.push(format!("structural validation is {}", self.structural_validation));
        }
        if self.unresolved_count > 0 {
            v.push(format!("{} facts are unresolved", self.unresolved_count));
        }
        v
    }

    /// Adds what a plan and its host contribute. `host` is absent when the observation is a file. `pending`: an
    /// earlier request has no known outcome yet.
    pub fn for_plan(mut self, p: &Plan, live: &Snapshot, host: Option<&Info>, mutations: bool, pending: bool) -> Readiness {
        if host.is_some_and(|h| h.modeled) {
            self.live_conformance = "modeled";
        }
        let mut v = self.open();
        let caps = host.map(|h| h.capabilities).unwrap_or_default();
        for (ok, why) in [
            (self.live_conformance != "unknown", "the behavior of the host is not confirmed"),
            (host.is_some() && !live.synthetic_identity, "the observation is a file, not a host"),
            (live.complete, "the observation is partial"),
            (caps.conditional_write && caps.object_identity && caps.status, "the host does not guarantee safe writes"),
            (mutations, "writes are disabled for this target"),
            (p.missing_approvals().is_empty(), "approvals are missing"),
            (!pending, "an earlier request has no known outcome; run `tdl recover`"),
        ] {
            if !ok {
                v.push(why.into());
            }
        }
        self.safe_to_apply = v.is_empty();
        self.reasons = v;
        self
    }
}
