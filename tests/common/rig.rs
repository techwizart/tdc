//! A client, a durable session directory and a simulated host for tests.
use super::*;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use tdl::client::{Approval, Change, Client, Profile, Receipt, Store, apply, plan_change};
use tdl::graph::Graph;
use tdl::mcp::{Lost, Mcp, Transport};
use tdl::mock::{Fault, Host, Local};
use tdl::snapshot::Snapshot;

pub const PROJECT: &str = "5e0f8a52-0000-4000-8000-000000000001";

/// The target of the simulated host. It has no contracts, and every thread has a copy.
pub fn shared() -> Rc<Target> {
    thread_local!(static COPY: Rc<Target> = Rc::new(host_target().clone()));
    COPY.with(Rc::clone)
}

fn host_target() -> &'static Target {
    static T: OnceLock<Target> = OnceLock::new();
    T.get_or_init(|| {
        let t = Target::load(&root().join("schemas/td-2025.33550-windows.json"), &root().join("schemas/adapters/stage-a.json")).unwrap();
        // A copy keeps a fingerprint that is known.
        t.fingerprint();
        t
    })
}

/// Forwards to the simulated host and keeps every tool call as it was sent.
struct Recorder(Local, Rc<RefCell<Vec<Value>>>);

impl Transport for Recorder {
    fn exchange(&mut self, m: &Value, wants: Option<u64>) -> Result<Vec<Value>, Lost> {
        if m["method"] == "tools/call" {
            self.1.borrow_mut().push(m["params"].clone());
        }
        self.0.exchange(m, wants)
    }
}

pub struct Rig {
    pub dir: tempfile::TempDir,
    pub host: Rc<RefCell<Host>>,
    pub store: Option<Store>,
    pub requests: usize,
    /// Name and arguments of every tool call that a client of this rig sent.
    pub calls: Rc<RefCell<Vec<Value>>>,
}

impl Rig {
    pub fn new() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let host = Rc::new(RefCell::new(Host::new(ROOT, PROJECT, "2025.33550", shared())));
        let store = Some(Store::open(&dir.path().join("session")).unwrap());
        Rig { dir, host, store, requests: 0, calls: Default::default() }
    }

    /// A rig whose host already holds the stage example with gain 2.
    pub fn ready() -> Rig {
        let mut r = Rig::new();
        let c = r.change(&stage(2.0));
        ok(r.apply(&c));
        r
    }

    pub fn client(&self) -> Client {
        ok(self.connect("simulated"))
    }

    pub fn connect(&self, profile: &str) -> Res<Client> {
        self.connect_as(Profile::named(profile)?)
    }

    pub fn connect_as(&self, profile: Profile) -> Res<Client> {
        Client::connect(Mcp::connect(Box::new(Recorder(Local(self.host.clone()), self.calls.clone())))?, profile)
    }

    pub fn live(&self) -> Snapshot {
        ok(self.client().snapshot(PROJECT, ROOT, target()))
    }

    pub fn store(&mut self) -> &mut Store {
        self.store.as_mut().unwrap()
    }

    pub fn try_change(&mut self, g: &Graph) -> Res<Change> {
        let live = self.live();
        let first = plan_change(
            g,
            self.store().base.as_ref(),
            &live,
            &Default::default(),
            &Default::default(),
            &BTreeSet::new(),
            &Default::default(),
            target(),
        )?;
        let approvals = first.change.as_ref().map(|c| c.plan.approvals_required.clone()).unwrap_or_default();
        let p = plan_change(
            g,
            self.store().base.as_ref(),
            &live,
            &Default::default(),
            &Default::default(),
            &approvals,
            &Default::default(),
            target(),
        )?;
        match (p.change, p.merged) {
            (Some(c), _) => Ok(c),
            (None, m) => Err(m.unwrap().conflicts[0].diagnostic()),
        }
    }

    #[track_caller]
    pub fn change(&mut self, g: &Graph) -> Change {
        ok(self.try_change(g))
    }

    pub fn approval(&mut self, c: &Change) -> Approval {
        self.requests += 1;
        Approval {
            plan_hash: c.plan_hash.clone(),
            revision: Some(c.plan.base_revision.clone()),
            mutations: true,
            root: ROOT.into(),
            policy: "native".into(),
            request_id: format!("r{}", self.requests),
        }
    }

    pub fn apply(&mut self, c: &Change) -> Res<Receipt> {
        let a = self.approval(c);
        self.apply_as(c, &a)
    }

    pub fn apply_as(&mut self, c: &Change, a: &Approval) -> Res<Receipt> {
        let mut client = self.connect("simulated")?;
        apply(&mut client, self.store(), c, a, target())
    }

    pub fn writes(&self) -> u64 {
        self.host.borrow().state.writes
    }

    pub fn fault(&self, f: Fault) {
        self.host.borrow_mut().state.faults.push_back(f);
    }

    /// Drops the store and reads everything back from disk, as a new process would.
    pub fn reopen(&mut self) {
        self.store = None;
        self.store = Some(ok(Store::open(&self.dir.path().join("session"))));
    }

    pub fn gain(&self) -> Value {
        self.host.borrow().state.snapshot.object("scale1").unwrap().params["gain"]["value"].clone()
    }

    pub fn base_gain(&mut self) -> Value {
        self.store().base.as_ref().unwrap().confirmed["main/scale1"]["par.gain"]["value"].clone()
    }
}

pub fn stage(gain: f64) -> Graph {
    graph(&read("examples/stage.tdl").replace(":gain 2.0", &format!(":gain {gain:?}")))
}
