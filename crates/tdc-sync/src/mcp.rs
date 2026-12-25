//! Model Context Protocol client: JSON-RPC 2.0 over a child process, or over plain HTTP to
//! this computer or a private LAN address.
mod http;

pub use http::{Endpoint, Http};

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use tdc_syntax::diag::{Diagnostic, Res};

const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
/// Upper bound for one message in either direction.
pub const MAX_MESSAGE: usize = 64 << 20;

/// Any failure here leaves it open whether the server acted on the request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lost(pub String);

pub trait Transport {
    /// Delivers one message. Returns the messages received in answer; none for a notification.
    fn exchange(&mut self, message: &Value, wants: Option<u64>) -> Result<Vec<Value>, Lost>;

    /// Says whether the next messages only read, so that a transport may send them again after a lost connection.
    fn repeatable(&mut self, _yes: bool) {}
}

/// Newline-delimited JSON with a child process.
pub struct Process {
    child: Child,
    input: Option<ChildStdin>,
    lines: Receiver<Result<String, String>>,
    timeout: Duration,
}

impl Process {
    pub fn spawn(command: &[String], dir: &std::path::Path, timeout: Duration) -> Res<Process> {
        let fail = |m: String| Diagnostic::error("E701", format!("cannot start the MCP server: {m}"));
        let (program, args) = command.split_first().ok_or_else(|| fail("empty command".into()))?;
        #[expect(clippy::disallowed_methods, reason = "the server that the user configured is the only program that tdl starts")]
        let mut child = Command::new(program)
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| fail(e.to_string()))?;
        let input = child.stdin.take();
        let output = child.stdout.take().ok_or_else(|| fail("no output pipe".into()))?;
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(output);
            loop {
                let mut buf = vec![];
                let n = match (&mut r).take(MAX_MESSAGE as u64).read_until(b'\n', &mut buf) {
                    Ok(n) => n,
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                };
                let item = match (n, buf.last()) {
                    (0, _) => return,
                    (_, Some(b'\n')) => String::from_utf8(buf).map_err(|_| "reply is not UTF-8".to_string()),
                    _ => Err("reply ended in the middle of a message".to_string()),
                };
                if tx.send(item).is_err() {
                    return;
                }
            }
        });
        Ok(Process { child, input, lines, timeout })
    }
}

impl Transport for Process {
    fn exchange(&mut self, message: &Value, wants: Option<u64>) -> Result<Vec<Value>, Lost> {
        let input = self.input.as_mut().ok_or_else(|| Lost("connection is closed".into()))?;
        writeln!(input, "{message}").and_then(|()| input.flush()).map_err(|e| Lost(e.to_string()))?;
        let Some(id) = wants else { return Ok(vec![]) };
        let deadline = Instant::now() + self.timeout;
        loop {
            let line = match self.lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Ok(l)) => l,
                Ok(Err(e)) => return Err(Lost(e)),
                Err(RecvTimeoutError::Timeout) => return Err(Lost("no reply before the deadline".into())),
                Err(RecvTimeoutError::Disconnected) => return Err(Lost("the server closed the connection".into())),
            };
            let v: Value = serde_json::from_str(&line).map_err(|e| Lost(format!("reply is not JSON: {e}")))?;
            // Notifications and requests from the server carry a method; late replies carry another id.
            if v.get("method").is_none() && (v["id"] == id || !v["id"].is_u64()) {
                return Ok(vec![v]);
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.input = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A connected server with its advertised tools.
pub struct Mcp {
    transport: Box<dyn Transport>,
    next: u64,
    pub server: Value,
    /// Tool name to input schema.
    pub tools: BTreeMap<String, Value>,
}

/// How a tool call ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Ok(Value),
    /// The server answered with an error at the protocol or at the tool level.
    Error(String),
}

fn lost(l: Lost) -> Box<Diagnostic> {
    Diagnostic::error("E701", l.0)
}

impl Mcp {
    pub fn connect(mut transport: Box<dyn Transport>) -> Res<Mcp> {
        transport.repeatable(true);
        let mut m = Mcp { transport, next: 0, server: Value::Null, tools: BTreeMap::new() };
        let hello = json!({"protocolVersion": VERSIONS[0], "capabilities": {}, "clientInfo": {"name": "tdl", "version": env!("CARGO_PKG_VERSION")}});
        m.server = match m.request("initialize", hello).map_err(lost)? {
            Reply::Ok(v) => v,
            Reply::Error(e) => return Err(Diagnostic::error("E701", format!("initialize failed: {e}"))),
        };
        if !m.server["protocolVersion"].as_str().is_some_and(|v| VERSIONS.contains(&v)) {
            return Err(Diagnostic::error("E702", format!("unsupported MCP version {}", m.server["protocolVersion"])));
        }
        m.transport.exchange(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), None).map_err(lost)?;
        m.list_tools()?;
        m.transport.repeatable(false);
        Ok(m)
    }

    fn list_tools(&mut self) -> Res<()> {
        let mut cursor = Value::Null;
        for _ in 0..100 {
            let params = if cursor.is_null() { json!({}) } else { json!({"cursor": cursor}) };
            let page = match self.request("tools/list", params).map_err(lost)? {
                Reply::Ok(v) => v,
                Reply::Error(e) => return Err(Diagnostic::error("E701", format!("tools/list failed: {e}"))),
            };
            let tools = page["tools"].as_array().ok_or_else(|| Diagnostic::error("E701", "tools/list returned no tool array"))?;
            for t in tools {
                let name = t["name"].as_str().ok_or_else(|| Diagnostic::error("E701", "a tool has no name"))?;
                if self.tools.insert(name.to_string(), t["inputSchema"].clone()).is_some() {
                    return Err(Diagnostic::error("E701", format!("tool {name} is listed twice")));
                }
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                return Ok(());
            }
        }
        Err(Diagnostic::error("E701", "tools/list never ends"))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Reply, Lost> {
        self.next += 1;
        let id = self.next;
        let got = self.transport.exchange(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}), Some(id))?;
        let v = got.into_iter().find(|v| v.get("method").is_none()).ok_or_else(|| Lost("no reply".into()))?;
        if v["jsonrpc"] != "2.0" || v["id"] != id {
            return Err(Lost("reply does not belong to the request".into()));
        }
        match (v.get("result"), v.get("error")) {
            (Some(r), None) => Ok(Reply::Ok(r.clone())),
            (None, Some(e)) => Ok(Reply::Error(e["message"].as_str().map_or_else(|| e.to_string(), str::to_string))),
            _ => Err(Lost("reply has neither a result nor an error, or both".into())),
        }
    }

    /// True when the server offers a tool that accepts exactly these arguments.
    pub fn accepts(&self, tool: &str, args: &[&str]) -> bool {
        let Some(s) = self.tools.get(tool) else { return false };
        let known = |a: &str| s["properties"].get(a).is_some();
        s.is_object()
            && args.iter().all(|a| known(a))
            && s["required"].as_array().into_iter().flatten().all(|r| r.as_str().is_some_and(|r| args.contains(&r)))
    }

    /// Calls a tool that changes nothing. A lost connection is repaired and the call repeated a few times.
    pub fn read(&mut self, tool: &str, arguments: Value) -> Result<Reply, Lost> {
        self.transport.repeatable(true);
        let r = self.call(tool, arguments);
        self.transport.repeatable(false);
        r
    }

    /// Calls a tool. Structured content wins; otherwise the single text block must hold JSON.
    pub fn call(&mut self, tool: &str, arguments: Value) -> Result<Reply, Lost> {
        let r = match self.request("tools/call", json!({"name": tool, "arguments": arguments}))? {
            Reply::Ok(r) => r,
            e => return Ok(e),
        };
        let text = r["content"].as_array().and_then(|c| c.iter().find(|b| b["type"] == "text")).and_then(|b| b["text"].as_str());
        if r["isError"] == true {
            return Ok(Reply::Error(text.unwrap_or("the tool failed without a message").to_string()));
        }
        let v = match (r.get("structuredContent"), text) {
            (Some(v), _) if v.is_object() => v.clone(),
            (_, Some(t)) => serde_json::from_str(t).map_err(|_| Lost(format!("{tool} returned text that is not JSON")))?,
            _ => return Err(Lost(format!("{tool} returned no usable content"))),
        };
        // Some servers report an operation failure inside a successful tool result.
        match v.get("error").filter(|e| !e.is_null() && **e != json!(false)) {
            Some(e) => Ok(Reply::Error(e.as_str().map_or_else(|| e.to_string(), str::to_string))),
            None => Ok(Reply::Ok(v)),
        }
    }
}
