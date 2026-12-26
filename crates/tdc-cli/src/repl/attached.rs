//! The simulated host of a session: `:attach`, `:edit`, `:restart`, and plans and changes against it.
use super::{FILE, Repl};
use crate::client::{Approval, Client, Profile, Store, apply, plan_change};
use crate::diag::{Diagnostic, Res};
use crate::mcp::Mcp;
use crate::mock::{Host, Local};
use crate::optimizer::Options;
use crate::project::request_id;
use crate::sync::{Decisions, optimizer_options};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

pub(super) struct Attached {
    pub(super) host: Rc<RefCell<Host>>,
    client: Client,
    store: Store,
    _dir: TempDir,
}

/// Session files of the simulated host. Removed when the session ends.
struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `ADDRESS=CHOICE` decides about a conflict. Every other word is an approval.
fn answers(words: &[&str]) -> Res<(Decisions, BTreeSet<String>)> {
    let (mut decisions, mut approvals) = (Decisions::new(), BTreeSet::new());
    for w in words {
        let Some((address, c)) = w.split_once('=') else {
            approvals.insert(w.to_string());
            continue;
        };
        let bad = |_| Diagnostic::error("E103", format!("unknown choice {c}; use source, live or pin"));
        decisions.insert(address.into(), serde_json::from_value(json!(c)).map_err(bad)?);
    }
    Ok((decisions, approvals))
}

impl Repl<'_> {
    pub(super) fn attach(&mut self) -> Res<Value> {
        let dir = std::env::temp_dir().join(request_id());
        let project = &self.project.manifest.project.id;
        let t = Rc::new(self.project.target.clone());
        let host = Rc::new(RefCell::new(Host::new(&self.project.info().root, project, &t.catalog.build, t.clone())));
        let client = Client::connect(Mcp::connect(Box::new(Local(host.clone())))?, Profile::named("simulated")?)?;
        let store = Store::open(&dir)?;
        self.attached = Some(Attached { host, client, store, _dir: TempDir(dir) });
        Ok(json!({"attached": "simulated host in this process", "modeled": true}))
    }

    pub(super) fn restart(&mut self) -> Res<Value> {
        let a = self.host()?;
        a.host.borrow_mut().restart(false);
        a.client = Client::connect(Mcp::connect(Box::new(Local(a.host.clone())))?, Profile::named("simulated")?)?;
        Ok(json!({"session": a.client.info.session}))
    }

    pub(super) fn host(&mut self) -> Res<&mut Attached> {
        self.attached.as_mut().ok_or_else(|| Diagnostic::error("E801", "no host; use :attach for a simulated one"))
    }

    /// `what` is `apply`, or anything else for a plan only.
    pub(super) fn sync(&mut self, what: &str, words: &[&str]) -> Res<Value> {
        let named = words.first().copied().filter(|w| !w.contains(['=', ':'])).unwrap_or("");
        let (project, target) = (self.project, &self.project.target);
        let (decisions, approvals) = answers(&words[usize::from(!named.is_empty())..])?;
        // The network is the simulated one, so its base counts and not that of the project.
        let base = self.host()?.store.base.clone();
        let o = optimizer_options(project.manifest.optimization.level, None, base.as_ref(), &decisions);
        let (text, patch) = (self.now.text(), self.patch(named)?);
        let graph = project.native_job(&project.job(FILE, &text, &patch), &Options { skip_baseline: true, ..o })?.graph;
        let a = self.host()?;
        let live = a.client.snapshot(&project.manifest.project.id, &project.info().root, target)?;
        let p = plan_change(&graph, a.store.base.as_ref(), &live, &Default::default(), &decisions, &approvals, &project.listed(), target)?;
        let conflicts: Vec<Value> = p.merged.iter().flat_map(|m| &m.conflicts).map(|c| json!({"address": c.address(), "reason": c.reason, "base": c.base, "source": c.source, "live": c.live, "choices": c.choices})).collect();
        let Some(c) = p.change else { return Ok(json!({"conflicts": conflicts})) };
        if what != "apply" {
            return Ok(
                json!({"conflicts": [], "overrides": c.overrides, "operations": c.plan.operations, "state": c.plan.state, "approvals_required": c.plan.approvals_required, "plan_hash": c.plan_hash}),
            );
        }
        if c.plan.operations.is_empty() {
            crate::client::settle(&mut a.client, &mut a.store, &c, target)?;
            return Ok(json!({"operations": 0, "outcome": "nothing to do"}));
        }
        let ok = Approval {
            plan_hash: c.plan_hash.clone(),
            revision: None,
            mutations: true,
            root: project.info().root.clone(),
            policy: project.manifest.policy.level.name().into(),
            request_id: request_id(),
        };
        let r = apply(&mut a.client, &mut a.store, &c, &ok, target)?;
        Ok(json!({"outcome": r.outcome, "operations": r.operations, "modeled": r.modeled}))
    }
}
