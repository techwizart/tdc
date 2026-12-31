//! Client side of the synchronization protocol: capability discovery, authorization, one durable write
//! attempt, read-back and recovery. Fresh writes need the verified kernel's `Outcome::Fresh`.
mod authorize;
mod change;
mod profile;
mod receipt;
mod request;
mod store;

pub use authorize::Approval;
pub use change::{CHANGE, Change, Planned, plan_change, ruleset};
pub use profile::{Caps, Info, Kind, PROFILES, Profile, Tools};
pub use request::{Receipt, Recovered, apply, phase_name, recover, settle};
pub use store::Store;

use crate::journal::Key;
use crate::mcp::{Lost, Mcp, Reply};
use crate::plan::{self, Operation, Plan};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdc_backend::snapshot::{Object, Snapshot};
use tdc_schema::canon::canonical;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, err};

/// Changes with every change of the messages. A bridge and a client work together only with the same one.
pub const PROTOCOL: &str = "tdl.host/2";

pub struct Client {
    mcp: Mcp,
    profile: Profile,
    pub info: Info,
}

/// Outcome of a status query.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Applied(Value),
    NotApplied,
    Unavailable,
}

const OLD: &str = "this bridge cannot arrange networks of others; it needs version 3.1.0: copy the bridge that comes with this tdl and run install.install()";

const NO_TRIAL: &str = "this bridge cannot give controls other values for a moment; it needs version 3.3.0: copy the bridge that comes with this tdl and run install.install()";

enum Sent {
    All(Value),
    Partial(Value),
    Refused(Value),
    Lost(String),
}

impl Client {
    pub fn connect(mut mcp: Mcp, profile: Profile) -> Res<Client> {
        let mut info = Info {
            profile: profile.name.clone(),
            evidence: profile.evidence.clone(),
            server: mcp.server["serverInfo"].clone(),
            session: String::new(),
            build: String::new(),
            platform: None,
            capabilities: Caps::default(),
            modeled: false,
            unsupported: vec![],
            bridge: Value::Null,
        };
        if profile.kind == Kind::TdlHost {
            greet(&mut mcp, &profile, &mut info)?;
        }
        if !profile.tools.snapshot.as_ref().is_some_and(|t| mcp.tools.contains_key(t)) {
            info.unsupported.push("snapshot".into());
        }
        for (name, on) in [
            ("conditional_write", info.capabilities.conditional_write),
            ("object_identity", info.capabilities.object_identity),
            ("status", info.capabilities.status),
        ] {
            if !on {
                info.unsupported.push(name.into());
            }
        }
        Ok(Client { mcp, profile, info })
    }

    /// Name of a tool that the profile knows and the server has.
    fn offered(&self, tool: &Option<String>, missing: &str) -> Res<String> {
        let found = tool.clone().filter(|t| self.mcp.tools.contains_key(t));
        found.ok_or_else(|| Diagnostic::error("E702", missing))
    }

    /// Reads the managed root. Never asks the host to evaluate or cook anything.
    pub fn snapshot(&mut self, project: &str, root: &str, t: &Target) -> Res<Snapshot> {
        self.snapshot_opened(project, root, &[], t)
    }

    /// The same for somebody who wants to take over `names`, or everything with `*`: also shows what is in the components of people among them.
    pub fn snapshot_adopting(&mut self, project: &str, root: &str, names: &[String], t: &Target) -> Res<Snapshot> {
        let mut s = self.snapshot(project, root, t)?;
        if names.is_empty() {
            return Ok(s);
        }
        let mut opened: Vec<String> = vec![];
        loop {
            s.adopting = names.to_vec();
            let new = |o: &&Object| s.covers(&o.name) && !opened.contains(&o.name) && crate::sync::openable(o, &s, t);
            let more: Vec<String> = s.objects.iter().filter(new).map(|o| o.name.clone()).collect();
            if more.is_empty() {
                return Ok(s);
            }
            opened.extend(more);
            opened.sort();
            s = self.snapshot_opened(project, root, &opened, t)?;
        }
    }

    pub(crate) fn snapshot_opened(&mut self, project: &str, root: &str, opened: &[String], t: &Target) -> Res<Snapshot> {
        let tool = self.offered(&self.profile.tools.snapshot, "the host offers no way to read the network")?;
        match self.profile.kind {
            Kind::TdlHost => self.host_snapshot(&tool, project, root, opened),
            Kind::TdxnReader => self.document_snapshot(&tool, project, root, t),
        }
    }

    fn host_snapshot(&mut self, tool: &str, project: &str, root: &str, opened: &[String]) -> Res<Snapshot> {
        let mut args = json!({"session": self.info.session, "project": project, "root": root});
        if !opened.is_empty() {
            args["opened"] = json!(opened);
        }
        let v = answer(self.mcp.read(tool, args))?;
        let mut s: Snapshot = serde_json::from_value(v).map_err(|e| Diagnostic::error("E701", format!("unusable snapshot: {e}")))?;
        s.validate()?;
        if s.root != root || s.project != project || s.session != self.info.session {
            return err("E712", "the host answered for another project, root or session");
        }
        s.opened = opened.to_vec();
        Ok(s)
    }

    fn document_snapshot(&mut self, tool: &str, project: &str, root: &str, t: &Target) -> Res<Snapshot> {
        let v = answer(self.mcp.read(tool, self.document_arguments(tool, root)?))?;
        // The reader reports a failure as a normal result with an `error` member.
        if let Some(e) = v["error"].as_str() {
            return err("E701", format!("{tool}: {e}"));
        }
        let doc = ["tdn", "tdxn"].iter().map(|k| &v[*k]).find(|d| d.is_object()).unwrap_or(&v);
        let mut s = crate::tdxn::read(doc, "main", t)?;
        if s.root != root {
            return err("E712", format!("asked for {root}, the server returned {}", s.root));
        }
        s.project = project.into();
        Ok(s)
    }

    fn document_arguments(&self, tool: &str, root: &str) -> Res<Value> {
        let s = &self.mcp.tools[tool];
        let required: Vec<&str> = s["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let name = self.profile.tools.path_argument.clone().or_else(|| match required[..] {
            [one] => Some(one.to_string()),
            _ => None,
        });
        let mut args = self.profile.tools.snapshot_arguments.clone();
        if let Some(n) = &name {
            args.insert(n.clone(), json!(root));
        }
        let names: Vec<&str> = args.keys().map(String::as_str).collect();
        if name.is_none() || !self.mcp.accepts(tool, &names) {
            return err(
                "E702",
                format!("the interface of {tool} does not match host profile {}: it takes {}", self.profile.name, s["properties"]),
            );
        }
        Ok(json!(args))
    }

    fn apply(&mut self, key: &Key, p: &Plan, hash: &str) -> Sent {
        let Some(tool) = self.profile.tools.apply.clone() else { return Sent::Lost("no write tool".into()) };
        let args = json!({
            "protocol": PROTOCOL, "request_id": key.request_id, "session": p.session, "project": p.project, "root": p.root, "target": p.target,
            "base_revision": p.base_revision, "plan_hash": hash, "plan": p,
        });
        let v = match self.mcp.call(&tool, args) {
            Ok(Reply::Ok(v)) => v,
            // An error reply does not prove that nothing was written.
            Ok(Reply::Error(e)) => return Sent::Lost(e),
            Err(l) => return Sent::Lost(l.0),
        };
        if v["request_id"] != json!(key.request_id) || v["plan_hash"] != json!(hash) {
            return Sent::Lost("the receipt belongs to another request".into());
        }
        let results = v["results"].as_array();
        let good = results.map(|r| r.iter().enumerate().take_while(|(i, x)| x["index"] == json!(i) && x["ok"] == true).count());
        match (v["outcome"].as_str(), good) {
            (Some("applied"), Some(n)) if n == p.operations.len() && results.map(Vec::len) == Some(n) => Sent::All(v),
            (Some("refused"), Some(0)) if results.is_some_and(Vec::is_empty) => Sent::Refused(v),
            (Some("applied" | "partial"), Some(_)) => Sent::Partial(v),
            _ => Sent::Lost("the receipt has an unknown form".into()),
        }
    }

    /// Looks at a few operators.
    pub fn observe(&mut self, project: &str, root: &str, names: &[String], samples: u32, cook: bool, preview: bool) -> Res<Value> {
        let tool = self.offered(&self.profile.tools.observe, "this host cannot be observed")?;
        let args = json!({"session": self.info.session, "project": project, "root": root, "names": names, "samples": samples, "cook": cook, "preview": preview});
        answer(self.mcp.read(&tool, args))
    }

    /// Gives controls other values for a moment, all or none. The host gives the earlier ones back by itself after `lease_ms` at the latest, so a lost answer
    /// leaves nothing behind. `id` is chosen here: whoever does not get the answer can still end the trial.
    pub fn trial(&mut self, project: &str, root: &str, id: &str, values: &Value, lease_ms: u64) -> Res<Value> {
        let tool = self.offered(&self.profile.tools.trial, NO_TRIAL)?;
        let args =
            json!({"session": self.info.session, "project": project, "root": root, "trial": id, "lease_ms": lease_ms, "values": values});
        answer(self.mcp.call(&tool, args))
    }

    /// Gives the earlier values back and says what became of each. Harmless when repeated.
    pub fn end_trial(&mut self, project: &str, root: &str, id: &str) -> Res<Value> {
        let tool = self.offered(&self.profile.tools.end_trial, NO_TRIAL)?;
        answer(self.mcp.read(&tool, json!({"session": self.info.session, "project": project, "root": root, "trial": id})))
    }

    /// Presses one pulse parameter. Asked once and never repeated; the host refuses to press again for the same `request_id`.
    pub fn pulse(&mut self, project: &str, root: &str, request_id: &str, at: &Object, param: &str) -> Res<Value> {
        let tool = self.offered(&self.profile.tools.pulse, "this host presses no pulses")?;
        let args = json!({"session": self.info.session, "project": project, "root": root, "request_id": request_id, "name": at.name, "handle": at.handle, "param": param});
        answer(self.mcp.call(&tool, args))
    }

    /// Operator classes of the host by family, and the plugins in its project. Makes no operator.
    pub fn classes(&mut self) -> Res<Value> {
        let tool = self.describing()?;
        answer(self.mcp.read(&tool, json!({"session": self.info.session})))
    }

    fn describing(&self) -> Res<String> {
        self.offered(&self.profile.tools.classes, "this host cannot describe its operators")
    }

    /// What the host says about some classes, each from throw-away operators. Whoever calls this has a yes for every one of them. With `detail`
    /// two of each are compared, and `left` in the answer names those for which the time of the request was too short. Making an operator may do
    /// something, so this is asked only once and never repeated.
    pub fn describe(&mut self, names: &[String], detail: bool) -> Res<Value> {
        let tool = self.describing()?;
        let approvals: Vec<String> = names.iter().map(|n| tdc_schema::learning::Creation::approval(n)).collect();
        answer(self.mcp.call(&tool, json!({"session": self.info.session, "names": names, "detail": detail, "approvals": approvals})))
    }

    /// Gives a file to the host, which only keeps it. A request that names its hash can then use it.
    pub fn asset(&mut self, path: &str, data: &[u8]) -> Res<String> {
        let tool = self.offered(&self.profile.tools.asset, NO_FILES)?;
        // The request is JSON with base64 in it, and some room for the rest.
        let most = self.info.bridge["limits"]["body_bytes"].as_u64().unwrap_or(32 << 20).saturating_sub(64 << 10) / 4 * 3;
        if data.len() as u64 > most {
            let mb = |n: u64| format!("{:.1} MB", n as f64 / 1e6);
            let m = format!("{path} has {}, the bridge takes at most {} in one request", mb(data.len() as u64), mb(most));
            return Err(Diagnostic::error("E702", m)
                .fix("keep large images, films and sounds outside of the .tox, or put the component into the project by hand and read it with `external`", None));
        }
        let sha = tdc_schema::canon::sha256_hex(data);
        let v = answer(self.mcp.read(&tool, json!({"session": self.info.session, "sha256": sha, "data": base64(data)})))?;
        if v["sha256"] != json!(sha) {
            return err("E701", format!("the bridge received another file than {path}"));
        }
        Ok(sha)
    }

    /// Interface of a component whose file the host has. Its code may run there, so it is asked only once and never repeated.
    pub fn component(&mut self, path: &str, sha256: &str, approval: &str) -> Res<Value> {
        let tool = self.offered(&self.profile.tools.component, NO_FILES)?;
        answer(self.mcp.call(&tool, json!({"session": self.info.session, "path": path, "sha256": sha256, "approval": approval})))
    }

    /// Approvals that the new lists of controls in a plan need, because a person made or moved a parameter. Reads only.
    pub fn control_approvals(&mut self, project: &str, root: &str, p: &plan::Plan) -> Res<Vec<String>> {
        let lists = p.control_lists();
        if lists.is_empty() || self.profile.tools.ownership.is_none() {
            return Ok(vec![]);
        }
        let tool =
            self.offered(&self.profile.tools.ownership, "this host cannot tell who made a custom parameter, so controls could be lost")?;
        let args = json!({"session": self.info.session, "project": project, "root": root, "controls": lists});
        plan::control_approvals(&answer(self.mcp.read(&tool, args))?["components"], &p.taken_controls())
    }

    /// Positions per operator name and the complete set of notes. Changes nothing that is calculated, so it may be repeated.
    pub fn layout(&mut self, project: &str, root: &str, positions: Value, notes: Value) -> Res<Value> {
        let tool = self.offered(&self.profile.tools.layout, "this host has no layout tool")?;
        let args = json!({"session": self.info.session, "project": project, "root": root, "positions": positions, "notes": notes});
        answer(self.mcp.read(&tool, args))
    }

    /// Whether the host can read and move networks of others.
    pub fn arranges(&self) -> bool {
        self.offered(&self.profile.tools.networks, OLD).is_ok()
    }

    /// The networks in these components, whoever made them. Changes nothing.
    pub fn networks(&mut self, paths: &[String]) -> Res<Vec<Value>> {
        let tool = self.offered(&self.profile.tools.networks, OLD)?;
        let (mut left, mut out) = (json!(paths), vec![]);
        while left.as_array().is_some_and(|l| !l.is_empty()) {
            let mut v = answer(self.mcp.read(&tool, json!({"session": self.info.session, "paths": left})))?;
            let Value::Array(more) = v["networks"].take() else { return err("E701", "the bridge gave no networks") };
            if more.is_empty() {
                return err("E701", "the bridge read none of the networks");
            }
            out.extend(more);
            left = v["left"].take();
        }
        Ok(out)
    }

    /// Moves operators that still stand where they were seen, `{path: {name: [seen, new]}}`. May be repeated, because one that moved is not there any more.
    pub fn relocate(&mut self, moves: Value) -> Res<Value> {
        let tool = self.offered(&self.profile.tools.relocate, OLD)?;
        answer(self.mcp.read(&tool, json!({"session": self.info.session, "moves": moves})))
    }

    /// The connected host must be the one that the catalog describes.
    pub fn compatible(&self, t: &Target) -> Res<()> {
        plan::compatible_host(&self.info.build, self.info.platform.as_deref(), t)
    }

    pub fn status(&mut self, key: &Key, hash: &str) -> Status {
        let Some(tool) = self.profile.tools.status.clone().filter(|_| self.info.capabilities.status) else { return Status::Unavailable };
        match self.mcp.read(&tool, json!({"request_id": key.request_id, "session": key.session, "plan_hash": hash})) {
            Ok(Reply::Ok(v)) if v["request_id"] == json!(key.request_id) && v["plan_hash"] == json!(hash) => match v["status"].as_str() {
                Some("applied") => Status::Applied(v),
                // "Not seen" is evidence only while the same session is alive.
                Some("not_applied") if key.session == self.info.session => Status::NotApplied,
                _ => Status::Unavailable,
            },
            _ => Status::Unavailable,
        }
    }
}

/// What a tool answered. No answer and a failure are the same for calls that write nothing.
fn answer(r: Result<Reply, Lost>) -> Res<Value> {
    match r {
        Ok(Reply::Ok(v)) => Ok(v),
        Ok(Reply::Error(e)) => err("E701", e),
        Err(l) => err("E701", l.0),
    }
}

/// Fills in what the host says about itself.
fn greet(mcp: &mut Mcp, profile: &Profile, info: &mut Info) -> Res<()> {
    let tools = &profile.tools;
    let offered = |m: &Mcp, t: &Option<String>, args: &[&str]| t.as_deref().is_some_and(|t| m.accepts(t, args));
    if !offered(mcp, &tools.hello, &["protocol"]) {
        return err("E702", format!("the server has no usable greeting tool for profile {}", profile.name));
    }
    let other = |m: String| Diagnostic::error("E702", m).fix("run install.install() with the bridge that comes with this tdl", None);
    let h = match mcp.read(tools.hello.as_deref().unwrap_or_default(), json!({"protocol": PROTOCOL})) {
        // A bridge of another version says which protocol it speaks. Any other failure says nothing about versions.
        Ok(Reply::Error(e)) if e.contains("speaks tdl.host/") => return Err(other(format!("{e}; this tdl speaks {PROTOCOL}"))),
        r => answer(r)?,
    };
    if h["protocol"] != PROTOCOL {
        return Err(other(format!("the host speaks protocol {}, expected {PROTOCOL}", h["protocol"])));
    }
    for (k, to) in [("session", &mut info.session), ("build", &mut info.build)] {
        *to = h[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Diagnostic::error("E701", format!("the greeting has no {k}")))?
            .to_string();
    }
    info.platform = h["platform"].as_str().map(str::to_string);
    info.modeled = h["modeled"] == true;
    info.bridge = h["bridge"].clone();
    info.capabilities = serde_json::from_value(h["capabilities"].clone()).unwrap_or_default();
    // A claim counts only when the tool that would honor it exists with the expected interface.
    info.capabilities.status &= offered(mcp, &tools.status, &["request_id", "session", "plan_hash"]);
    info.capabilities.conditional_write &= offered(mcp, &tools.apply, APPLY_ARGS);
    Ok(())
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(c.get(1).copied().unwrap_or(0)) << 8 | u32::from(c.get(2).copied().unwrap_or(0));
        for i in 0..4 {
            out.push(if i <= c.len() { LETTERS[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

const NO_FILES: &str = "this host cannot load .tox files for a program";
const APPLY_ARGS: &[&str] = &["protocol", "request_id", "session", "project", "root", "target", "base_revision", "plan_hash", "plan"];

/// Tool calls of the Embody profile for a plan. A preview: the calls carry no preconditions, so
/// this client never sends them.
pub fn embody_calls(p: &Plan, live: &Snapshot, generator: &str, t: &Target) -> Res<Vec<Value>> {
    let creates = p.operations.iter().filter(|o| matches!(o, Operation::CreateNode { .. })).count();
    if creates > 0 {
        if creates != p.operations.len() || !live.objects.is_empty() {
            return err("E731", "import_network is only safe into an empty root; it is not an update and `clear_first` is never used");
        }
        let mut s = plan::apply_model(live, p, t, &mut 0)?;
        s.synthetic_identity = true;
        let doc = crate::tdxn::export(&s, generator, t)?;
        return Ok(vec![json!({"name": "import_network", "arguments": {"target_path": p.root, "tdn": doc, "clear_first": false}})]);
    }
    let name: BTreeMap<String, String> = live.objects.iter().filter_map(|o| Some((o.logical_id.clone()?, o.name.clone()))).collect();
    p.operations
        .iter()
        .map(|o| match o {
            Operation::SetParam { id, field, mode, after, .. } if mode == "constant" && !tdc_ir::graph::is_state(field) => {
                let value = match after {
                    Value::String(s) => s.clone(),
                    v => canonical(v),
                };
                Ok(json!({"name": "set_parameter", "arguments": {"op_path": format!("{}/{}", p.root, name.get(id).unwrap_or(id)), "par_name": field, "mode": mode, "value": value}}))
            }
            o => err("E702", format!("no confirmed Embody call for this change of {}", o.id())),
        })
        .collect()
}
