//! Simulated host. It models the guarantees of specification section 12.5 so that the client can be
//! tested, and proves nothing about TouchDesigner or about any deployed server.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::rc::Rc;
use tdc_backend::snapshot::{RootObject, Snapshot, owner_tag};
use tdc_schema::schema::Target;
use tdc_sync::client::PROTOCOL;
use tdc_sync::journal::write_atomic;
use tdc_sync::mcp::{Lost, Transport};
use tdc_sync::plan::{self, Plan};
use tdc_syntax::diag::{Diagnostic, Res};

/// Failure injected into the next matching call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "fault", rename_all = "snake_case")]
pub enum Fault {
    /// The write happens, the reply never arrives.
    LoseReply,
    /// The request never reaches the host logic.
    LoseRequest,
    /// The batch stops after this many operations.
    StopAfter {
        count: usize,
    },
    /// The host changes a stored value after acknowledging it.
    Normalize {
        object: String,
        param: String,
        value: Value,
    },
    /// An operator is replaced by an equal one right after the write.
    Replace {
        object: String,
    },
    /// Someone edits a parameter between the client's check and the write.
    Race {
        object: String,
        param: String,
        value: Value,
    },
    Garbage,
    /// The receipt omits its last result.
    ShortReceipt,
    WrongId,
    ToolError,
    /// Status queries cannot be answered.
    NoStatus,
    /// The next snapshot is marked as partial and omits this object.
    Hide {
        object: String,
    },
}

impl Fault {
    fn stage(&self) -> &'static str {
        match self {
            Fault::NoStatus => "status",
            Fault::Hide { .. } => "snapshot",
            _ => "apply",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct State {
    pub snapshot: Snapshot,
    /// Receipts by session and request id.
    pub receipts: BTreeMap<String, Value>,
    pub next_handle: u64,
    pub restarts: u64,
    pub faults: VecDeque<Fault>,
    /// Number of operations that changed the network.
    pub writes: u64,
    /// Tools removed from the advertised list.
    #[serde(default)]
    pub disabled_tools: Vec<String>,
    #[serde(default)]
    pub denied_capabilities: Vec<String>,
}

pub struct Host {
    pub state: State,
    path: Option<PathBuf>,
    target: Rc<Target>,
}

enum Answer {
    Message(Value),
    Raw(String),
    /// Connection closes without a reply.
    Hangup,
    Nothing,
}

/// Name, required arguments, optional arguments.
type Tool = (&'static str, &'static [&'static str], &'static [&'static str]);

const TOOLS: &[Tool] = &[
    ("tdl_sim_hello", &["protocol"], &[]),
    ("tdl_sim_snapshot", &["session", "project", "root"], &[]),
    ("tdl_sim_apply", &["protocol", "request_id", "session", "project", "root", "target", "base_revision", "plan_hash", "plan"], &[]),
    ("tdl_sim_status", &["request_id", "session", "plan_hash"], &[]),
    // Signatures of Embody 1f95240 (dev/embody/Embody/EnvoyExt.py), so that the reader profile can be exercised.
    ("read_tdxn", &[], &["comp_path", "include_dat_content", "max_depth", "embed_all"]),
    ("set_parameter", &["op_path", "par_name"], &["value", "mode", "expr", "bind_expr"]),
];

/// Whether a call asks for a destructive import. No client of this project may ever do that, so every test that reaches the
/// simulated host in a debug build guards it, also through the command line.
fn clears_first(tool: &str, args: &Value) -> bool {
    match args.get("clear_first") {
        Some(v) => *v != false,
        // An import has to say it, whatever the default of the server is.
        None => tool == "import_network",
    }
}

impl Host {
    pub fn new(root: &str, project: &str, build: &str, target: Rc<Target>) -> Host {
        let mut snapshot = Snapshot::empty(root, project, "sim-1", build);
        snapshot.platform = Some(target.catalog.platform.clone());
        snapshot.root_object = Some(RootObject { handle: "sim-1:root".into(), owner: Some(owner_tag(project)) });
        let state = State {
            snapshot,
            receipts: BTreeMap::new(),
            next_handle: 1,
            restarts: 0,
            faults: VecDeque::new(),
            writes: 0,
            disabled_tools: vec![],
            denied_capabilities: vec![],
        };
        Host { state, path: None, target }
    }

    pub fn open(path: PathBuf, target: Rc<Target>) -> Res<Host> {
        let bad = |e: String| Diagnostic::error("E801", format!("{}: {e}", path.display()));
        let text = std::fs::read_to_string(&path).map_err(|e| bad(e.to_string()))?;
        let state = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
        Ok(Host { state, path: Some(path), target })
    }

    pub fn persist_to(mut self, path: PathBuf) -> Host {
        self.path = Some(path);
        self
    }

    pub fn save(&self) -> Res<()> {
        self.path.as_ref().map_or(Ok(()), |p| write_atomic(p, &serde_json::to_vec_pretty(&self.state).expect("serializable")))
    }

    /// A restart starts a new session and gives every object a new handle.
    pub fn restart(&mut self, forget_receipts: bool) {
        self.state.restarts += 1;
        let session = format!("sim-{}", self.state.restarts + 1);
        for (i, o) in self.state.snapshot.objects.iter_mut().enumerate() {
            o.handle = Some(format!("{session}:{i}"));
        }
        if let Some(r) = &mut self.state.snapshot.root_object {
            r.handle = format!("{session}:root");
        }
        self.state.snapshot.session = session;
        if forget_receipts {
            self.state.receipts.clear();
        }
    }

    /// Manual edit of a constant, as a person would make it in the editor.
    pub fn edit(&mut self, object: &str, param: &str, value: Value) -> Res<()> {
        let o = self
            .state
            .snapshot
            .objects
            .iter_mut()
            .find(|o| o.name == object)
            .ok_or_else(|| Diagnostic::error("E201", format!("no operator {object}")))?;
        let driver = if value.get("mode").is_some() { value } else { json!({"mode": "constant", "value": value}) };
        o.params.insert(param.into(), driver);
        Ok(())
    }

    /// Replaces an operator by another object with the same name, class and values.
    pub fn substitute(&mut self, object: &str) -> Res<()> {
        self.state.next_handle += 1;
        let h = format!("{}:new{}", self.state.snapshot.session, self.state.next_handle);
        let o = self
            .state
            .snapshot
            .objects
            .iter_mut()
            .find(|o| o.name == object)
            .ok_or_else(|| Diagnostic::error("E201", format!("no operator {object}")))?;
        o.handle = Some(h);
        Ok(())
    }

    fn fault(&mut self, stage: &str) -> Option<Fault> {
        let i = self.state.faults.iter().position(|f| f.stage() == stage)?;
        self.state.faults.remove(i)
    }

    fn answer(&mut self, m: &Value) -> Answer {
        let id = &m["id"];
        let ok = |r: Value| Answer::Message(json!({"jsonrpc": "2.0", "id": id, "result": r}));
        let fail = |code: i64, t: &str| Answer::Message(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": t}}));
        if id.is_null() {
            return Answer::Nothing;
        }
        match m["method"].as_str() {
            Some("initialize") => ok(
                json!({"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "tdl simulated host", "version": "1"}}),
            ),
            Some("ping") => ok(json!({})),
            Some("tools/list") => {
                // Two pages, so that clients have to follow the cursor.
                let all: Vec<Value> = TOOLS
                    .iter()
                    .filter(|(n, ..)| !self.state.disabled_tools.iter().any(|d| d == n))
                    .map(|(n, required, optional)| {
                        let props: serde_json::Map<String, Value> = required.iter().chain(*optional).map(|a| (a.to_string(), json!({}))).collect();
                        json!({"name": n, "description": "simulated", "inputSchema": {"type": "object", "properties": props, "required": required}})
                    })
                    .collect();
                let (a, b) = all.split_at(all.len().min(3));
                if m["params"]["cursor"].is_null() { ok(json!({"tools": a, "nextCursor": "2"})) } else { ok(json!({"tools": b})) }
            }
            Some("tools/call") => {
                let (name, args) = (m["params"]["name"].as_str().unwrap_or_default().to_string(), m["params"]["arguments"].clone());
                debug_assert!(!clears_first(&name, &args), "a client asks {name} to empty the component first: {args}");
                if !TOOLS.iter().any(|(n, ..)| *n == name) || self.state.disabled_tools.contains(&name) {
                    return fail(-32602, "unknown tool");
                }
                let tool = |v: Value| ok(json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v}));
                match name.as_str() {
                    "tdl_sim_hello" => {
                        let has = |c: &str| !self.state.denied_capabilities.iter().any(|d| d == c);
                        tool(
                            json!({"protocol": PROTOCOL, "session": self.state.snapshot.session, "build": self.state.snapshot.build, "platform": self.state.snapshot.platform, "modeled": true,
                            "capabilities": {"conditional_write": has("conditional_write"), "object_identity": has("object_identity"), "status": has("status")}}),
                        )
                    }
                    "tdl_sim_snapshot" => {
                        let mut s = self.state.snapshot.clone();
                        if let Some(Fault::Hide { object }) = self.fault("snapshot") {
                            s.objects.retain(|o| o.name != object);
                            s.complete = false;
                        }
                        if self.state.denied_capabilities.iter().any(|d| d == "object_identity") {
                            s.objects.iter_mut().for_each(|o| o.handle = None);
                        }
                        tool(serde_json::to_value(s).expect("serializable"))
                    }
                    "tdl_sim_status" => {
                        let unavailable = self.fault("status").is_some();
                        let (rid, session) =
                            (args["request_id"].as_str().unwrap_or_default(), args["session"].as_str().unwrap_or_default());
                        let status = match self.state.receipts.get(&format!("{session}/{rid}")) {
                            _ if unavailable => "unavailable",
                            Some(r) if r["plan_hash"] != args["plan_hash"] => "other_plan",
                            Some(r) if r["outcome"] == "applied" => "applied",
                            Some(_) => "partial",
                            None if session == self.state.snapshot.session => "not_applied",
                            None => "unavailable",
                        };
                        let mut v = json!({"request_id": rid, "plan_hash": args["plan_hash"], "status": status});
                        if status == "applied" {
                            v["receipt"] = self.state.receipts[&format!("{session}/{rid}")].clone();
                        }
                        tool(v)
                    }
                    "tdl_sim_apply" => {
                        let f = self.fault("apply");
                        match &f {
                            Some(Fault::LoseRequest) => return Answer::Hangup,
                            Some(Fault::ToolError) => {
                                return ok(json!({"content": [{"type": "text", "text": "internal error"}], "isError": true}));
                            }
                            Some(Fault::Race { object, param, value }) => {
                                let _ = self.edit(object, param, value.clone());
                            }
                            _ => {}
                        }
                        let mut r = self.apply(&args, f.as_ref());
                        match f {
                            Some(Fault::LoseReply) => Answer::Hangup,
                            Some(Fault::Garbage) => Answer::Raw("{\"jsonrpc\": \"2.0\", \"id\"".into()),
                            Some(Fault::WrongId) => Answer::Message(json!({"jsonrpc": "2.0", "id": "other", "result": {}})),
                            Some(Fault::ShortReceipt) => {
                                r["results"].as_array_mut().map(Vec::pop);
                                tool(r)
                            }
                            _ => tool(r),
                        }
                    }
                    "read_tdxn" => {
                        let path = args["comp_path"].as_str().unwrap_or("/");
                        if path != self.state.snapshot.root {
                            return tool(json!({"error": format!("COMP not found: {path}")}));
                        }
                        let doc = tdc_backend::tdxn::export(&self.state.snapshot, "tdl-simulated-host", Some(&self.target));
                        doc.map_or_else(
                            |e| ok(json!({"content": [{"type": "text", "text": e.to_string()}], "isError": true})),
                            |d| tool(json!({"tdn": d})),
                        )
                    }
                    _ => ok(json!({"content": [{"type": "text", "text": "the simulation has no unconditional writes"}], "isError": true})),
                }
            }
            _ => fail(-32601, "method not found"),
        }
    }

    /// Checks every precondition itself and writes in the same step. Shares no decision code with the client.
    fn apply(&mut self, a: &Value, f: Option<&Fault>) -> Value {
        let text = |k: &str| a[k].as_str().unwrap_or_default().to_string();
        let (rid, hash) = (text("request_id"), text("plan_hash"));
        let slot = format!("{}/{rid}", text("session"));
        let refuse = |code: &str, m: &str| json!({"request_id": rid, "plan_hash": hash, "outcome": "refused", "results": [], "code": code, "message": m});
        if let Some(old) = self.state.receipts.get(&slot) {
            return if old["plan_hash"] == json!(hash) { old.clone() } else { refuse("E711", "request id was used for another plan") };
        }
        let Ok(p) = serde_json::from_value::<Plan>(a["plan"].clone()) else { return refuse("E701", "unreadable plan") };
        let s = &self.state.snapshot;
        if p.hash() != hash {
            return refuse("E710", "the plan does not match its hash");
        }
        if text("session") != s.session || p.session != s.session {
            return refuse("E712", "stale session");
        }
        if p.project != s.project || p.root != s.root || p.build != s.build {
            return refuse("E712", "other project, root or build");
        }
        let owner = owner_tag(&s.project);
        for op in &p.operations {
            let good = match op {
                plan::Operation::CreateNode { name, .. } => {
                    s.root_object.is_some()
                        && p.root_object == s.root_object
                        && s.root_object.as_ref().is_some_and(|r| r.owner.as_ref() == Some(&owner))
                        && s.object(name).is_none()
                }
                _ => s.by_id(op.id()).is_some_and(|o| {
                    p.preconditions.get(op.id()).is_some_and(|c| {
                        c.handle == o.handle && c.class == o.class && c.owner == o.owner && o.owner.as_ref() == Some(&owner)
                    })
                }),
            };
            if !good {
                return refuse("E712", "identity or ownership differs");
            }
        }
        if p.base_revision != s.revision() || text("base_revision") != p.base_revision {
            return refuse("E710", "stale revision");
        }
        let names = plan::names_after(s, &p.operations);
        let limit = if let Some(Fault::StopAfter { count }) = f { *count } else { usize::MAX };
        let mut results = vec![];
        for (i, op) in p.operations.iter().enumerate() {
            let handle = format!("{}:{}", self.state.snapshot.session, self.state.next_handle);
            let r = if i >= limit {
                Err(Diagnostic::error("E721", "injected failure"))
            } else {
                plan::apply_one(&mut self.state.snapshot, op, &names, &handle, &self.target)
            };
            match r {
                Ok(()) => {
                    self.state.next_handle += 1;
                    self.state.writes += 1;
                    let mut r = json!({"index": i, "ok": true});
                    if let plan::Operation::CreateNode { .. } = op {
                        r["handle"] = json!(handle);
                    }
                    results.push(r);
                }
                Err(e) => {
                    results.push(json!({"index": i, "ok": false, "error": e.message}));
                    break;
                }
            }
        }
        let all = results.len() == p.operations.len() && results.iter().all(|r| r["ok"] == true);
        if let Some(Fault::Normalize { object, param, value }) = f {
            let _ = self.edit(object, param, value.clone());
        }
        if let Some(Fault::Replace { object }) = f {
            let _ = self.substitute(object);
        }
        let r = json!({"request_id": rid, "plan_hash": hash, "outcome": if all { "applied" } else { "partial" }, "results": results, "revision": self.state.snapshot.revision()});
        self.state.receipts.insert(slot, r.clone());
        r
    }

    /// Line protocol on standard input and output.
    pub fn serve_stdio(&mut self) -> Res<()> {
        let io = |e: std::io::Error| Diagnostic::error("E701", e.to_string());
        for line in std::io::stdin().lock().lines() {
            let Ok(m) = serde_json::from_str::<Value>(&line.map_err(io)?) else { continue };
            let a = self.answer(&m);
            self.save()?;
            let text = match a {
                Answer::Message(v) => v.to_string(),
                Answer::Raw(t) => t,
                Answer::Nothing => continue,
                Answer::Hangup => return Ok(()),
            };
            let mut out = std::io::stdout().lock();
            writeln!(out, "{text}").and_then(|()| out.flush()).map_err(io)?;
        }
        Ok(())
    }

    /// Serves HTTP requests one at a time. `limit` ends the loop after that many connections.
    pub fn serve_http(&mut self, listener: &std::net::TcpListener, sse: bool, limit: Option<usize>) -> Res<()> {
        let io = |e: std::io::Error| Diagnostic::error("E701", e.to_string());
        for stream in listener.incoming().take(limit.unwrap_or(usize::MAX)) {
            let mut s = stream.map_err(io)?;
            let mut r = std::io::BufReader::new(s.try_clone().map_err(io)?);
            let (mut line, mut len) = (String::new(), 0usize);
            while r.read_line(&mut line).map_err(io)? > 0 && !line.trim().is_empty() {
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0).min(tdc_sync::mcp::MAX_MESSAGE);
                }
                line.clear();
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).map_err(io)?;
            let a = serde_json::from_slice(&body).map_or(Answer::Raw(String::new()), |m| self.answer(&m));
            self.save()?;
            let reply = |status: &str, kind: &str, b: &str| {
                format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nMcp-Session-Id: sim\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                    b.len()
                )
            };
            let text = match a {
                Answer::Message(v) if sse => reply("200 OK", "text/event-stream", &format!("event: message\ndata: {v}\n\n")),
                Answer::Message(v) => reply("200 OK", "application/json", &v.to_string()),
                Answer::Raw(t) => reply("200 OK", "application/json", &t),
                Answer::Nothing => reply("202 Accepted", "application/json", ""),
                Answer::Hangup => continue,
            };
            let _ = s.write_all(text.as_bytes());
        }
        Ok(())
    }
}

/// In-process transport for tests and the offline REPL. Messages still pass through JSON text.
pub struct Local(pub Rc<RefCell<Host>>);

impl Transport for Local {
    fn exchange(&mut self, message: &Value, wants: Option<u64>) -> Result<Vec<Value>, Lost> {
        let m: Value = serde_json::from_str(&message.to_string()).map_err(|e| Lost(e.to_string()))?;
        let mut h = self.0.borrow_mut();
        let a = h.answer(&m);
        h.save().map_err(|e| Lost(e.message))?;
        match a {
            Answer::Message(v) if wants.is_some() => Ok(vec![v]),
            Answer::Raw(t) => serde_json::from_str(&t).map(|v| vec![v]).map_err(|e| Lost(format!("reply is not JSON: {e}"))),
            Answer::Hangup => Err(Lost("the server closed the connection".into())),
            _ => Ok(vec![]),
        }
    }
}
