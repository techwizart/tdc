//! Client side of the synchronization protocol: capability discovery, authorization, one durable write
//! attempt, read-back and recovery. Fresh writes need the verified kernel's `Outcome::Fresh`.
use crate::journal::{Journal, Key, write_atomic};
use crate::mcp::{Mcp, Reply};
use crate::plan::{self, Operation, Plan, observed};
use crate::sync::{Base, Decisions, Merged, Overrides, merge};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use tdc_backend::snapshot::{Snapshot, owner_tag};
use tdc_ir::graph::Graph;
use tdc_ir::kernel::authz::{Deny, Outcome, Prior, RequestFacts, TargetFacts, decide};
use tdc_ir::kernel::journal::Phase;
use tdc_schema::canon::{Interner, canonical, digest};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{CODES, Diagnostic, Res, err};

pub const PROTOCOL: &str = "tdl.host/1";

/// Which server tools carry which protocol message. Data, because deployed servers differ.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub kind: Kind,
    /// Where the claims in this file come from.
    pub evidence: String,
    pub tools: Tools,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Speaks the messages of specification section 12.5.
    TdlHost,
    /// Returns TDXN documents. Offers no identity, revision or conditional write.
    TdxnReader,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tools {
    pub hello: Option<String>,
    pub snapshot: Option<String>,
    pub apply: Option<String>,
    pub status: Option<String>,
    /// Read-only look at a few operators.
    #[serde(default)]
    pub observe: Option<String>,
    /// Moves operators of the project in the network editor and keeps its notes.
    #[serde(default)]
    pub layout: Option<String>,
    /// Lists and describes operator classes.
    #[serde(default)]
    pub classes: Option<String>,
    /// Says who made the custom parameters of components.
    #[serde(default)]
    pub ownership: Option<String>,
    /// Takes a file, checks its hash and keeps it for a later request. Runs nothing.
    #[serde(default)]
    pub asset: Option<String>,
    /// Loads such a file into a throw-away place and says what its component looks like from outside.
    #[serde(default)]
    pub component: Option<String>,
    /// Name of the path argument of a TDXN reader. Taken from the input schema when absent.
    pub path_argument: Option<String>,
    /// Further constant arguments of the snapshot tool of a TDXN reader.
    #[serde(default)]
    pub snapshot_arguments: BTreeMap<String, Value>,
}

/// Profiles that are part of the program. Any other name is a path.
pub const PROFILES: &[&str] = &["simulated", "embody", "touchdesigner"];

impl Profile {
    pub fn named(name: &str) -> Res<Profile> {
        let text = match name {
            "simulated" => include_str!("../../../schemas/adapters/hosts/simulated.json").to_string(),
            "embody" => include_str!("../../../schemas/adapters/hosts/embody.json").to_string(),
            "touchdesigner" => include_str!("../../../schemas/adapters/hosts/touchdesigner.json").to_string(),
            path => std::fs::read_to_string(path).map_err(|e| Diagnostic::error("E801", format!("host profile {path}: {e}")))?,
        };
        serde_json::from_str(&text).map_err(|e| Diagnostic::error("E801", format!("host profile {name}: {e}")))
    }
}

/// Guarantees that the host has claimed and that the client may rely on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Caps {
    /// Preconditions are checked by the host in the same step as the write.
    pub conditional_write: bool,
    pub object_identity: bool,
    pub status: bool,
    /// Manages operators inside components that the program made.
    #[serde(default)]
    pub components: bool,
    /// Wires them through their connectors.
    #[serde(default)]
    pub component_wires: bool,
    /// Later blocks of numbered parameters, such as `const1value`.
    #[serde(default)]
    pub blocks: bool,
    /// Tells who made a custom parameter, and refuses to lose what a person made.
    #[serde(default)]
    pub ownership: bool,
    /// Reads and writes the switches of operators, and removes what TouchDesigner puts into a new component.
    #[serde(default)]
    pub flags: bool,
    /// Several operators in one parameter, with names that are read and written relative to the component around it.
    #[serde(default)]
    pub lists: bool,
    /// Switches that are set only on new operators, such as Viewer Active.
    #[serde(default)]
    pub personal: bool,
    /// Components from `.tox` files.
    #[serde(default)]
    pub tox: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Info {
    pub profile: String,
    pub evidence: String,
    pub server: Value,
    pub session: String,
    pub build: String,
    pub platform: Option<String>,
    pub capabilities: Caps,
    /// True when the host says that it is a simulation.
    pub modeled: bool,
    pub unsupported: Vec<String>,
    /// What the host permits now, as it describes it. Capabilities say what it can do.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub authorization: Value,
    /// Facts about the program on the host side.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub bridge: Value,
}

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
            authorization: Value::Null,
            bridge: Value::Null,
        };
        let offered = |m: &Mcp, t: &Option<String>, args: &[&str]| t.as_deref().is_some_and(|t| m.accepts(t, args));
        if profile.kind == Kind::TdlHost {
            if !offered(&mcp, &profile.tools.hello, &["protocol"]) {
                return err("E702", format!("the server has no usable greeting tool for profile {}", profile.name));
            }
            let h = match mcp.read(profile.tools.hello.as_deref().unwrap_or_default(), json!({"protocol": PROTOCOL})) {
                Ok(Reply::Ok(v)) => v,
                Ok(Reply::Error(e)) => return err("E701", e),
                Err(l) => return err("E701", l.0),
            };
            if h["protocol"] != PROTOCOL {
                return err("E702", format!("the host speaks protocol {}, expected {PROTOCOL}", h["protocol"]));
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
            (info.authorization, info.bridge) = (h["authorization"].clone(), h["bridge"].clone());
            info.capabilities = serde_json::from_value(h["capabilities"].clone()).unwrap_or_default();
            // A claim counts only when the tool that would honor it exists with the expected interface.
            info.capabilities.status &= offered(&mcp, &profile.tools.status, &["request_id", "session", "plan_hash"]);
            info.capabilities.conditional_write &= offered(&mcp, &profile.tools.apply, APPLY_ARGS);
            info.capabilities.tox &= offered(&mcp, &profile.tools.asset, &["session", "sha256", "data"])
                && offered(&mcp, &profile.tools.component, &["session", "path", "sha256", "approval"]);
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

    /// Reads the managed root. Never asks the host to evaluate or cook anything.
    pub fn snapshot(&mut self, project: &str, root: &str, t: &Target) -> Res<Snapshot> {
        let tool = self.profile.tools.snapshot.clone().filter(|n| self.mcp.tools.contains_key(n));
        let tool = tool.ok_or_else(|| Diagnostic::error("E702", "the host offers no way to read the network"))?;
        let args = match self.profile.kind {
            Kind::TdlHost => json!({"session": self.info.session, "project": project, "root": root}),
            Kind::TdxnReader => {
                let s = &self.mcp.tools[&tool];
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
                if name.is_none() || !self.mcp.accepts(&tool, &names) {
                    return err(
                        "E702",
                        format!("the interface of {tool} does not match host profile {}: it takes {}", self.profile.name, s["properties"]),
                    );
                }
                json!(args)
            }
        };
        let v = match self.mcp.read(&tool, args) {
            Ok(Reply::Ok(v)) => v,
            Ok(Reply::Error(e)) => return err("E701", e),
            Err(l) => return err("E701", l.0),
        };
        if self.profile.kind == Kind::TdxnReader {
            // The reader reports a failure as a normal result with an `error` member.
            if let Some(e) = v["error"].as_str() {
                return err("E701", format!("{tool}: {e}"));
            }
            let doc = ["tdn", "tdxn"].iter().map(|k| &v[*k]).find(|d| d.is_object()).unwrap_or(&v);
            let mut s = tdc_backend::tdxn::read(doc, "main", t)?;
            if s.root != root {
                return err("E712", format!("asked for {root}, the server returned {}", s.root));
            }
            s.project = project.into();
            return Ok(s);
        }
        let s: Snapshot = serde_json::from_value(v).map_err(|e| Diagnostic::error("E701", format!("unusable snapshot: {e}")))?;
        s.validate()?;
        if s.root != root || s.project != project || s.session != self.info.session {
            return err("E712", "the host answered for another project, root or session");
        }
        Ok(s)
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

    /// Looks at a few operators. `cook` and `preview` need the permission of the host.
    pub fn observe(&mut self, project: &str, root: &str, names: &[String], samples: u32, cook: bool, preview: bool) -> Res<Value> {
        let tool = self.profile.tools.observe.clone().filter(|t| self.mcp.tools.contains_key(t));
        let tool = tool.ok_or_else(|| Diagnostic::error("E702", "this host cannot be observed"))?;
        let args = json!({"session": self.info.session, "project": project, "root": root, "names": names, "samples": samples, "cook": cook, "preview": preview});
        match self.mcp.read(&tool, args) {
            Ok(Reply::Ok(v)) => Ok(v),
            Ok(Reply::Error(e)) => err("E701", e),
            Err(l) => err("E701", l.0),
        }
    }

    /// Operator classes of the host by family, or with names the description of a few.
    pub fn classes(&mut self, names: Option<&[String]>) -> Res<Value> {
        let tool = self.profile.tools.classes.clone().filter(|t| self.mcp.tools.contains_key(t));
        let tool = tool.ok_or_else(|| {
            Diagnostic::error("E702", "this host cannot describe its operators; the bridge needs version 2.4: run install.install()")
        })?;
        let mut args = json!({"session": self.info.session});
        if let Some(n) = names {
            args["names"] = json!(n);
        }
        match self.mcp.read(&tool, args) {
            Ok(Reply::Ok(v)) => Ok(v),
            Ok(Reply::Error(e)) => err("E701", e),
            Err(l) => err("E701", l.0),
        }
    }

    /// Whether this host can handle components from files.
    pub fn require_tox(&self) -> Res<()> {
        if self.info.capabilities.tox {
            return Ok(());
        }
        err("E702", "this bridge cannot load .tox files for a program; it needs version 2.12: run install.install()")
    }

    /// Gives a file to the host, which only keeps it. A request that names its hash can then use it.
    pub fn asset(&mut self, path: &str, data: &[u8]) -> Res<String> {
        self.require_tox()?;
        // The request is JSON with base64 in it, and some room for the rest.
        let most = self.info.bridge["limits"]["body_bytes"].as_u64().unwrap_or(32 << 20).saturating_sub(64 << 10) / 4 * 3;
        if data.len() as u64 > most {
            let mb = |n: u64| format!("{:.1} MB", n as f64 / 1e6);
            let m = format!("{path} has {}, the bridge takes at most {} in one request", mb(data.len() as u64), mb(most));
            return Err(Diagnostic::error("E702", m)
                .fix("keep large images, films and sounds outside of the .tox, or put the component into the project by hand and read it with `external`", None));
        }
        let sha = tdc_schema::canon::sha256_hex(data);
        let tool = self.profile.tools.asset.clone().unwrap_or_default();
        match self.mcp.read(&tool, json!({"session": self.info.session, "sha256": sha, "data": base64(data)})) {
            Ok(Reply::Ok(v)) if v["sha256"] == json!(sha) => Ok(sha),
            Ok(Reply::Ok(_)) => err("E701", format!("the bridge received another file than {path}")),
            Ok(Reply::Error(e)) => err("E701", e),
            Err(l) => err("E701", l.0),
        }
    }

    /// Interface of a component whose file the host has. Its code may run there, so it is asked only once and never repeated.
    pub fn component(&mut self, path: &str, sha256: &str, approval: &str) -> Res<Value> {
        self.require_tox()?;
        let tool = self.profile.tools.component.clone().unwrap_or_default();
        match self.mcp.call(&tool, json!({"session": self.info.session, "path": path, "sha256": sha256, "approval": approval})) {
            Ok(Reply::Ok(v)) => Ok(v),
            Ok(Reply::Error(e)) => err("E701", e),
            Err(l) => err("E701", l.0),
        }
    }

    /// Approvals that the new lists of controls in a plan need, because a person made or moved a parameter. Reads only.
    pub fn control_approvals(&mut self, project: &str, root: &str, p: &plan::Plan) -> Res<Vec<String>> {
        let lists = p.control_lists();
        let Some(tool) = self.profile.tools.ownership.clone().filter(|_| !lists.is_empty()) else { return Ok(vec![]) };
        if !self.mcp.tools.contains_key(&tool) {
            let m = "this bridge cannot tell who made a custom parameter, so controls could be lost; it needs version 2.8: run install.install()";
            return err("E702", m);
        }
        let args = json!({"session": self.info.session, "project": project, "root": root, "controls": lists});
        match self.mcp.read(&tool, args) {
            Ok(Reply::Ok(v)) => plan::control_approvals(&v["components"]),
            Ok(Reply::Error(e)) => err("E701", e),
            Err(l) => err("E701", l.0),
        }
    }

    /// Positions per operator name and the complete set of notes. Changes nothing that is calculated, so it may be repeated.
    pub fn layout(&mut self, project: &str, root: &str, positions: Value, notes: Value) -> Res<Value> {
        let tool = self.profile.tools.layout.clone().filter(|t| self.mcp.tools.contains_key(t));
        let tool = tool.ok_or_else(|| {
            Diagnostic::error("E702", "this host has no layout tool; the bridge needs version 2.3: run install.install()")
        })?;
        match self
            .mcp
            .read(&tool, json!({"session": self.info.session, "project": project, "root": root, "positions": positions, "notes": notes}))
        {
            Ok(Reply::Ok(v)) => Ok(v),
            Ok(Reply::Error(e)) => err("E701", e),
            Err(l) => err("E701", l.0),
        }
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

const APPLY_ARGS: &[&str] = &["protocol", "request_id", "session", "project", "root", "target", "base_revision", "plan_hash", "plan"];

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
    fn check(&self) -> Res<()> {
        if self.format != CHANGE || self.plan.format != plan::FORMAT {
            return err("E801", "unsupported change file version");
        }
        if self.plan.hash() != self.plan_hash || self.plan.intent != intent(&self.author, &self.overrides) {
            return err("E710", "the change file was altered after planning");
        }
        plan::check_policy(&self.plan)
    }
}

pub struct Planned {
    pub merged: Option<Merged>,
    /// Absent when conflicts need a decision.
    pub change: Option<Change>,
}

/// Merges the author graph with the confirmed base and the observation, then plans the difference.
/// `initial` holds the overrides kept in Git. They matter only when no base exists yet.
pub fn plan_change(
    author: &Graph,
    base: Option<&Base>,
    live: &Snapshot,
    initial: &Overrides,
    decisions: &Decisions,
    approvals: &BTreeSet<String>,
    t: &Target,
) -> Res<Planned> {
    author.require_applicable()?;
    let file = format!("par.{}", tdc_ir::graph::TOX);
    for o in [Some(initial), base.map(|b| &b.overrides)].into_iter().flatten() {
        if let Some((id, _)) = o.fields.iter().find(|f| f.1.contains_key(&file)) {
            // The policy, the pins and the learned interface all speak about the file that the program names.
            return Err(Diagnostic::error(
                "E610",
                format!("an override cannot give {id} another file; learn the file and use it in the program"),
            )
            .path(id));
        }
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
    plan::reopen(&mut p, author, |id, key| overrides.get(id, key).is_some(), live, t);
    if let Some(m) = &merged {
        p.notes.extend(m.notes.iter().cloned());
    }
    if let Some(b) = base
        && let (from, to) = (ruleset(&b.author), ruleset(author))
        && from != to
        && !p.operations.is_empty()
        // Nothing exists that could change its shape.
        && !b.author.nodes.is_empty()
    {
        p.notes.push(format!(
            "the network was built with optimizer {from} and this plan moves it to {to}; review the operators that appear and disappear"
        ));
        p.approvals_required.insert(format!("optimizer:{to}"));
    }
    p.intent = intent(author, &overrides);
    Ok(Planned { merged, change: Some(Change { format: CHANGE.into(), plan_hash: p.hash(), plan: p, author: author.clone(), overrides }) })
}

impl Change {
    /// Adds approvals that only the host could tell. The hash covers them, so nothing can be approved for another plan.
    pub fn require(&mut self, approvals: Vec<String>) {
        self.plan.approvals_required.extend(approvals);
        self.plan_hash = self.plan.hash();
    }
}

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

#[derive(Clone, Debug, Serialize)]
pub struct Receipt {
    pub request_id: String,
    pub plan_hash: String,
    pub outcome: String,
    pub operations: usize,
    /// True when an earlier receipt was returned and nothing was sent.
    pub replayed: bool,
    pub modeled: bool,
    pub host_receipt: Value,
    pub revision: Option<String>,
}

/// Local state of one target: the journal and the confirmed base.
pub struct Store {
    dir: PathBuf,
    pub journal: Journal,
    pub base: Option<Base>,
}

impl Store {
    pub fn open(dir: &Path) -> Res<Store> {
        std::fs::create_dir_all(dir).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", dir.display())))?;
        let journal = Journal::open(&dir.join("journal.jsonl"))?;
        Ok(Store { dir: dir.into(), journal, base: Store::read_base(dir)? })
    }

    pub fn read_base(dir: &Path) -> Res<Option<Base>> {
        let path = dir.join("base.json");
        match std::fs::read_to_string(&path) {
            Ok(t) => serde_json::from_str(&t).map(Some).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => err("E801", format!("{}: {e}", path.display())),
        }
    }

    /// The base for the next plan, if requests of this session stopped after the host had made operators for them. The receipts say which
    /// objects those are. The confirmed base itself does not move.
    pub fn resumed(&self, live: &Snapshot, t: &Target) -> Option<Base> {
        let mut b: Option<Base> = None;
        for (key, item) in &self.journal.items {
            let here = key.session == live.session && key.root == live.root && key.project == live.project;
            if !here || live.synthetic_identity || !live.complete || item.entry.phase != Phase::Partial {
                continue;
            }
            let Ok(c) = serde_json::from_value::<Change>(item.pending.clone()) else { continue };
            let mut made: BTreeMap<String, String> = BTreeMap::new();
            for r in [&item.receipt, &item.receipt["receipt"]] {
                for x in r["created"].as_array().into_iter().flatten() {
                    let is = |o: &&Operation| matches!(o, Operation::CreateNode { name, .. } if x["name"] == json!(name));
                    if let (Some(o), Some(h)) = (c.plan.operations.iter().find(is), x["handle"].as_str()) {
                        made.insert(o.id().into(), h.into());
                    }
                }
                for x in r["results"].as_array().into_iter().flatten() {
                    let o = x["index"].as_u64().and_then(|i| c.plan.operations.get(i as usize));
                    if let (Some(o @ Operation::CreateNode { .. }), Some(h)) = (o, x["handle"].as_str()) {
                        made.insert(o.id().into(), h.into());
                    }
                }
            }
            let from = b.as_ref().or(self.base.as_ref());
            b = Base::resume(from, (&c.author, &c.overrides), &c.plan.result, &made, live, t).or(b);
        }
        b
    }

    pub fn save_base(&mut self, b: Base) -> Res<()> {
        write_atomic(&self.dir.join("base.json"), &serde_json::to_vec_pretty(&b).expect("serializable"))?;
        self.base = Some(b);
        Ok(())
    }
}

fn deny_code(d: Deny) -> (&'static str, &'static str) {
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

/// Facts about every operation, taken from the plan and from a fresh observation.
fn targets(p: &Plan, live: &Snapshot, t: &Target, pool: &mut Interner) -> Vec<TargetFacts> {
    let ids = live.ids();
    let owner = owner_tag(&p.project);
    let mut one = |op: &Operation| {
        let id = op.id();
        let (expected, now, before, value);
        if let Operation::CreateNode { name, .. } = op {
            expected = p.root_object.as_ref().map(|r| (r.handle.clone(), "root".to_string(), r.owner.clone()));
            now = live.root_object.as_ref().map(|r| (r.handle.clone(), "root".to_string(), r.owner.clone()));
            before = json!("absent");
            value = json!(if live.object(name).is_none() && live.by_id(id).is_none() { "absent" } else { "occupied" });
        } else {
            let o = live.by_id(id);
            expected = p.preconditions.get(id).and_then(|c| Some((c.handle.clone()?, c.class.clone(), c.owner.clone())));
            now = o.and_then(|o| Some((o.handle.clone()?, o.class.clone(), o.owner.clone())));
            match (op.change(), o) {
                (Some((key, was, _)), Some(o)) => {
                    before = json!(canonical(&was));
                    value = json!(observed(o, &live.fields(o, &ids, t), &key).map(|v| canonical(&v)));
                }
                (_, o) => {
                    before = json!("present");
                    value = json!(if o.is_some() { "present" } else { "absent" });
                }
            }
        }
        let class_ok = expected.as_ref().is_some_and(|e| e.1 == "root" || e.1 == op.class());
        let part = |pool: &mut Interner, v: &Option<(String, String, Option<String>)>, i: usize| {
            let v = v.as_ref().and_then(|v| match i {
                0 => Some(v.0.clone()),
                1 => Some(v.1.clone()),
                _ => v.2.clone(),
            });
            v.map_or(0, |s| pool.text(&s))
        };
        TargetFacts {
            handle_expected: part(pool, &expected, 0),
            handle_live: part(pool, &now, 0),
            class_expected: if class_ok { part(pool, &expected, 1) } else { 0 },
            class_live: part(pool, &now, 1),
            owner_expected: part(pool, &expected, 2),
            owner_live: part(pool, &now, 2),
            owner_confirmed: now.as_ref().is_some_and(|n| n.2.as_ref() == Some(&owner)),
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

fn authorize(client: &mut Client, prior: Prior, c: &Change, a: &Approval, t: &Target, pool: &mut Interner) -> Res<Outcome> {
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
    let live = observe(client, p, t)?;
    let f = facts(pool, c, a, Some(&live), &client.info);
    let mut ts = targets(p, &live, t, pool);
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
fn observe(client: &mut Client, p: &Plan, t: &Target) -> Res<Snapshot> {
    p.compatible(t)?;
    client.compatible(t)?;
    let live = client.snapshot(&p.project, &p.root, t)?;
    plan::compatible_host(&live.build, live.platform.as_deref(), t)?;
    Ok(live)
}

/// The change behind a journal entry.
fn pending(store: &Store, key: &Key) -> Res<Change> {
    serde_json::from_value(store.journal.items[key].pending.clone()).map_err(|e| Diagnostic::error("E801", format!("journal: {e}")))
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

/// Applies an approved plan at most once and confirms it by reading back.
pub fn apply(client: &mut Client, store: &mut Store, c: &Change, a: &Approval, t: &Target) -> Res<Receipt> {
    c.check()?;
    let p = &c.plan;
    let key = Key { project: p.project.clone(), root: p.root.clone(), session: p.session.clone(), request_id: a.request_id.clone() };
    let mut pool = Interner::default();
    let item = store.journal.items.get(&key).cloned();
    let prior = item.as_ref().map_or(Prior::None, |i| i.prior(pool.text(&i.plan_hash), i.plan_hash == c.plan_hash));
    let receipt = |outcome: &str, replayed: bool, host: Value, revision: Option<String>, modeled: bool| Receipt {
        request_id: key.request_id.clone(),
        plan_hash: c.plan_hash.clone(),
        outcome: outcome.into(),
        operations: if replayed { 0 } else { p.operations.len() },
        replayed,
        modeled,
        host_receipt: host,
        revision,
    };
    if prior == Prior::None
        && let Some(k) = store.journal.open_requests().into_iter().find(|k| k.project == key.project && k.root == key.root)
    {
        return err("E720", format!("request {} still has an unknown outcome; run `tdl recover` first", k.request_id));
    }
    match authorize(client, prior, c, a, t, &mut pool)? {
        Outcome::Replay => {
            let i = item.expect("a replay has a journal entry");
            return Ok(receipt(phase_name(i.entry.phase), true, i.receipt, None, client.info.modeled));
        }
        Outcome::ReusedId => return err("E711", format!("request id {} was used for a different plan", key.request_id)),
        Outcome::ResolveFirst => {
            return err(
                "E720",
                format!(
                    "request {} already ended without a confirmed result; query its status and take a new snapshot before planning again",
                    key.request_id
                ),
            );
        }
        Outcome::Denied(d) => {
            let (code, m) = deny_code(d);
            return err(code, m);
        }
        Outcome::Fresh => {}
    }
    if item.is_none() {
        store.journal.prepare(&key, &c.plan_hash, serde_json::to_value(c).expect("serializable"))?;
    }
    store.journal.send(&key)?;
    match client.apply(&key, p, &c.plan_hash) {
        Sent::All(v) => store.journal.ack(&key, true, v)?,
        Sent::Partial(v) => {
            let why = v["message"].as_str().map_or(String::new(), |m| format!(" ({m})"));
            store.journal.ack(&key, false, v)?;
            return err(
                "E721",
                format!("the host applied only a part of the plan{why}; the confirmed base is unchanged. The next plan goes on from there"),
            );
        }
        Sent::Refused(v) => {
            let code = v["code"].as_str().filter(|c| CODES.iter().any(|k| k.0 == *c)).unwrap_or("E710").to_string();
            let m = format!("the host refused before writing: {}", v["message"].as_str().unwrap_or("no reason given"));
            store.journal.refused(&key, v)?;
            return err(&code, m);
        }
        Sent::Lost(m) => {
            store.journal.lost(&key, &m)?;
            return err(
                "E720",
                format!(
                    "no usable answer after sending: {m}. The write may have happened. Run `tdl recover`; it asks for the status and reads the network"
                ),
            );
        }
    };
    let revision = confirm(client, store, &key, t)?;
    let host = store.journal.items[&key].receipt.clone();
    Ok(receipt("confirmed", false, host, Some(revision), client.info.modeled))
}

pub fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Prepared => "prepared",
        Phase::Sent => "sent",
        Phase::Acknowledged => "acknowledged",
        Phase::Unknown => "unknown",
        Phase::Partial => "partial",
        Phase::Confirmed => "confirmed",
        Phase::NotApplied => "not_applied",
    }
}

/// A new operator has no earlier identity. Only the receipt of the host can say which object it made.
fn created(p: &Plan, receipt: &Value, live: &Snapshot, modeled: bool) -> Vec<String> {
    let results = [&receipt["results"], &receipt["receipt"]["results"]].into_iter().find(|r| r.is_array()).unwrap_or(&Value::Null);
    let mut bad = vec![];
    let replaced = p.replaced();
    for (i, op) in p.operations.iter().enumerate() {
        let id = match op {
            Operation::CreateNode { id, .. } => id,
            Operation::SetParam { id, field, .. } if field == tdc_ir::graph::TOX && replaced.contains(id) => id,
            _ => continue,
        };
        let now = live.by_id(id).and_then(|o| o.handle.as_deref());
        match results[i]["handle"].as_str() {
            Some(h) if Some(h) == now => {}
            Some(_) => bad.push(format!("{id} is not the object that the host created")),
            None if modeled => {}
            None => bad.push(format!("the host gave no evidence that it created {id}")),
        }
    }
    bad
}

/// Reads back, compares with the promise and only then replaces the base.
fn confirm(client: &mut Client, store: &mut Store, key: &Key, t: &Target) -> Res<String> {
    let item = store.journal.items[key].clone();
    let c = pending(store, key)?;
    // Fails before the journal changes, so an incompatible catalog leaves the request open.
    let live = observe(client, &c.plan, t)?;
    let mut bad = c.plan.verify(&live, t);
    if live.session != key.session {
        bad.push("the host session changed".into());
    }
    if !live.complete {
        bad.push("the snapshot is partial".into());
    }
    bad.extend(created(&c.plan, &item.receipt, &live, client.info.modeled));
    let revision = live.revision();
    let ok = bad.is_empty();
    if ok {
        // Written first: a crash in between leaves an acknowledged request that can be confirmed again.
        let known = matches!(item.entry.phase, Phase::Acknowledged) || c.plan.pulses.is_empty();
        if known {
            let b = Base::confirm(&c.author, &c.overrides, &live, t).learn(store.base.as_ref(), &c.plan.created());
            store.save_base(b)?;
        }
    }
    let phase = store.journal.read_back(key, ok, c.plan.pulses.is_empty())?;
    match phase {
        Phase::Confirmed => Ok(revision),
        Phase::Partial => err("E721", format!("read-back differs from the plan, the confirmed base is unchanged: {}", bad.join("; "))),
        _ => err("E720", format!("the outcome of {} stays unknown: {}", key.request_id, bad.join("; "))),
    }
}

/// Records a plan without operations: nothing is sent, but the program and the overrides may have changed.
pub fn settle(client: &mut Client, store: &mut Store, c: &Change, t: &Target) -> Res<()> {
    c.check()?;
    let p = &c.plan;
    if !p.operations.is_empty() || p.synthetic_identity {
        return err("E801", "only an empty plan made from a host snapshot can be recorded");
    }
    if !store.journal.open_requests().is_empty() {
        return err("E720", "a request has an unknown outcome; run `tdl recover` first");
    }
    let live = observe(client, p, t)?;
    if live.session != p.session {
        return err("E712", "the host session changed after planning");
    }
    if !live.complete || live.revision() != p.base_revision || !p.verify(&live, t).is_empty() {
        return err("E710", "the network changed after planning");
    }
    let b = Base::confirm(&c.author, &c.overrides, &live, t).learn(store.base.as_ref(), &BTreeSet::new());
    store.save_base(b)
}

#[derive(Clone, Debug, Serialize)]
pub struct Recovered {
    pub request_id: String,
    pub plan_hash: String,
    pub phase: String,
    pub status: String,
    pub problem: Option<Box<Diagnostic>>,
}

/// Resolves requests without a confirmed result. Sends no writes.
pub fn recover(client: &mut Client, store: &mut Store, t: &Target) -> Res<Vec<Recovered>> {
    let mut out = vec![];
    for key in store.journal.open_requests() {
        let hash = store.journal.items[&key].plan_hash.clone();
        let mut status = "not needed";
        // A host or catalog that does not belong to the request says nothing about it.
        if let Err(problem) = pending(store, &key).and_then(|c| c.plan.compatible(t)).and_then(|()| client.compatible(t)) {
            out.push(Recovered {
                request_id: key.request_id.clone(),
                plan_hash: hash,
                phase: phase_name(store.journal.items[&key].entry.phase).into(),
                status: "not asked".into(),
                problem: Some(problem),
            });
            continue;
        }
        if store.journal.items[&key].entry.phase == Phase::Unknown {
            let answer = client.status(&key, &hash);
            status = match &answer {
                Status::Applied(_) => "applied",
                Status::NotApplied => "not_applied",
                Status::Unavailable => "unavailable",
            };
            store.journal.status(
                &key,
                match answer {
                    Status::Applied(v) => Some(Some(v)),
                    Status::NotApplied => Some(None),
                    Status::Unavailable => None,
                },
            )?;
        }
        let problem = match store.journal.items[&key].entry.phase {
            Phase::Acknowledged | Phase::Unknown => confirm(client, store, &key, t).err(),
            _ => None,
        };
        out.push(Recovered {
            request_id: key.request_id.clone(),
            plan_hash: hash,
            phase: phase_name(store.journal.items[&key].entry.phase).into(),
            status: status.into(),
            problem,
        });
    }
    Ok(out)
}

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
        let doc = tdc_backend::tdxn::export(&s, generator, Some(t))?;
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
