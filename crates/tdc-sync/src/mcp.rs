//! Model Context Protocol client: JSON-RPC 2.0 over a child process, or over plain HTTP to
//! this computer or a private LAN address.
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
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

/// Streamable HTTP without TLS, to this computer or to one explicit address of a private network.
/// Plain HTTP hides nothing and proves nothing about the peer.
pub struct Http {
    host: String,
    path: String,
    addrs: Vec<SocketAddr>,
    timeout: Duration,
    token: Option<String>,
    session: Option<String>,
    version: Option<String>,
    repeatable: bool,
}

/// Where a URL points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// Host and port as they appear in the `Host` header.
    pub authority: String,
    pub path: String,
    pub addrs: Vec<SocketAddr>,
}

impl Endpoint {
    /// Accepts loopback addresses, and private IPv4 literals with a port and the path `/mcp`.
    pub fn parse(url: &str) -> Res<Endpoint> {
        let bad = |m: &str| Diagnostic::error("E801", format!("host url {url:?}: {m}"));
        let rest = url.strip_prefix("http://").ok_or_else(|| bad("only http:// is supported"))?;
        if rest.chars().any(|c| c.is_whitespace() || c.is_control() || !c.is_ascii() || "@?#\\%".contains(c)) {
            return Err(bad("user names, queries, fragments, escapes and spaces are not allowed"));
        }
        let (host, path) = rest.split_once('/').map_or((rest, "/".to_string()), |(h, p)| (h, format!("/{p}")));
        let (name, port) = host.rsplit_once(':').filter(|(_, p)| !p.contains(']')).map_or((host, None), |(n, p)| (n, Some(p)));
        if let Some(p) = port
            && !p.parse::<u16>().is_ok_and(|n| n > 0 && n.to_string() == p)
        {
            return Err(bad("the port is not a number between 1 and 65535"));
        }
        if let Ok(ip) = name.parse::<Ipv4Addr>()
            && !ip.is_loopback()
        {
            if !ip.is_private() {
                return Err(bad("the address is neither on this computer nor in a private network (10/8, 172.16/12, 192.168/16)"));
            }
            let Some(p) = port else { return Err(bad("a LAN address needs an explicit port")) };
            if path != "/mcp" {
                return Err(bad("the path of a LAN host is /mcp"));
            }
            return Ok(Endpoint { authority: host.into(), path, addrs: vec![(ip, p.parse().expect("checked")).into()] });
        }
        let authority = if port.is_some() { host.to_string() } else { format!("{host}:80") };
        let addrs: Vec<_> = authority.to_socket_addrs().map_err(|e| bad(&e.to_string()))?.collect();
        if addrs.is_empty() || !addrs.iter().all(|a| a.ip().is_loopback()) {
            return Err(bad("a name must stand for this computer; write a LAN host as an IPv4 address"));
        }
        Ok(Endpoint { authority, path, addrs })
    }

    pub fn is_loopback(&self) -> bool {
        self.addrs.iter().all(|a| a.ip().is_loopback())
    }
}

/// Reads until a fixed point in time, whatever the size of the single pieces.
struct Until {
    stream: TcpStream,
    end: Instant,
}

impl Read for Until {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

impl Http {
    pub fn new(url: &str, token: Option<String>, timeout: Duration) -> Res<Http> {
        let e = Endpoint::parse(url)?;
        if token.as_ref().is_some_and(|t| t.is_empty() || !t.bytes().all(|b| b.is_ascii_graphic())) {
            return Err(Diagnostic::error("E801", "the token is empty or has characters that a header cannot carry"));
        }
        let (session, version) = (None, None);
        Ok(Http { host: e.authority, path: e.path, addrs: e.addrs, timeout, token, session, version, repeatable: false })
    }

    /// Nothing has been sent while this fails, so trying again is always safe.
    fn open(&self) -> std::io::Result<TcpStream> {
        let wait = self.timeout.min(Duration::from_secs(3));
        let mut last = std::io::Error::other("no address");
        for pause in [0, 200, 600] {
            std::thread::sleep(Duration::from_millis(pause));
            for a in &self.addrs {
                match TcpStream::connect_timeout(a, wait) {
                    Ok(s) => return Ok(s),
                    Err(e) => last = e,
                }
            }
        }
        Err(std::io::Error::new(last.kind(), format!("cannot connect to {}: {last}", self.host)))
    }

    fn post(&self, body: &str) -> std::io::Result<(u16, BTreeMap<String, String>, Vec<u8>)> {
        let bad = |m: &str| std::io::Error::other(m.to_string());
        let mut s = self.open()?;
        s.set_write_timeout(Some(self.timeout))?;
        let mut head = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n",
            self.path,
            self.host,
            body.len()
        );
        for (k, v) in [("Mcp-Session-Id", &self.session), ("MCP-Protocol-Version", &self.version)] {
            if let Some(v) = v {
                head += &format!("{k}: {v}\r\n");
            }
        }
        if let Some(t) = &self.token {
            head += &format!("Authorization: Bearer {t}\r\n");
        }
        s.write_all((head + "\r\n" + body).as_bytes())?;
        let mut r = BufReader::new(Until { stream: s, end: Instant::now() + self.timeout }.take(MAX_MESSAGE as u64));
        let mut line = String::new();
        r.read_line(&mut line)?;
        let status = line.split(' ').nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| bad("malformed status line"))?;
        let mut headers = BTreeMap::new();
        loop {
            line.clear();
            if r.read_line(&mut line)? == 0 {
                return Err(bad("reply ended inside the headers"));
            }
            let Some((k, v)) = line.trim_end().split_once(':') else { break };
            headers.insert(k.to_ascii_lowercase(), v.trim().to_string());
        }
        let mut out = vec![];
        if headers.get("transfer-encoding").is_some_and(|e| e.eq_ignore_ascii_case("chunked")) {
            loop {
                line.clear();
                r.read_line(&mut line)?;
                let n = usize::from_str_radix(line.trim().split(';').next().unwrap_or_default(), 16).map_err(|_| bad("malformed chunk"))?;
                if n == 0 {
                    break;
                }
                let at = out.len();
                if n > MAX_MESSAGE - at {
                    return Err(bad("reply is too large"));
                }
                out.resize(at + n, 0);
                r.read_exact(&mut out[at..])?;
                r.read_exact(&mut [0; 2])?;
            }
        } else if let Some(n) = headers.get("content-length") {
            let n: usize = n.parse().ok().filter(|n| *n <= MAX_MESSAGE).ok_or_else(|| bad("malformed length"))?;
            out.resize(n, 0);
            r.read_exact(&mut out)?;
        } else {
            r.read_to_end(&mut out)?;
        }
        Ok((status, headers, out))
    }
}

impl Transport for Http {
    fn repeatable(&mut self, yes: bool) {
        self.repeatable = yes;
    }

    fn exchange(&mut self, message: &Value, wants: Option<u64>) -> Result<Vec<Value>, Lost> {
        let text = message.to_string();
        let mut got = self.post(&text);
        for pause in [300, 900] {
            if got.is_ok() || !self.repeatable {
                break;
            }
            std::thread::sleep(Duration::from_millis(pause));
            got = self.post(&text);
        }
        let (status, headers, body) = got.map_err(|e| Lost(e.to_string()))?;
        if !(200..300).contains(&status) {
            let said = serde_json::from_slice::<Value>(&body).ok().and_then(|v| Some(v["error"].as_str()?.to_string())).unwrap_or_default();
            let said: String = said.chars().filter(|c| !c.is_control()).take(200).collect();
            return Err(Lost(match status {
                300..400 => format!("HTTP status {status}: redirects are not followed"),
                _ if said.is_empty() => format!("HTTP status {status}"),
                _ => format!("HTTP status {status}: {said}"),
            }));
        }
        if let Some(s) = headers.get("mcp-session-id") {
            self.session = Some(s.clone());
        }
        if message["method"] == "initialize" {
            self.version = Some(message["params"]["protocolVersion"].as_str().unwrap_or_default().to_string());
        }
        if wants.is_none() {
            return Ok(vec![]);
        }
        let text = String::from_utf8(body).map_err(|_| Lost("reply is not UTF-8".into()))?;
        let json = |t: &str| serde_json::from_str::<Value>(t).map_err(|e| Lost(format!("reply is not JSON: {e}")));
        if !headers.get("content-type").is_some_and(|c| c.starts_with("text/event-stream")) {
            return Ok(vec![json(&text)?]);
        }
        let mut out = vec![];
        for event in text.replace("\r\n", "\n").split("\n\n") {
            let data: Vec<&str> = event.lines().filter_map(|l| l.strip_prefix("data:")).map(|d| d.strip_prefix(' ').unwrap_or(d)).collect();
            if !data.is_empty() {
                out.push(json(&data.join("\n"))?);
            }
        }
        Ok(out)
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
        let mut cursor = Value::Null;
        for _ in 0..100 {
            let params = if cursor.is_null() { json!({}) } else { json!({"cursor": cursor}) };
            let page = match m.request("tools/list", params).map_err(lost)? {
                Reply::Ok(v) => v,
                Reply::Error(e) => return Err(Diagnostic::error("E701", format!("tools/list failed: {e}"))),
            };
            let tools = page["tools"].as_array().ok_or_else(|| Diagnostic::error("E701", "tools/list returned no tool array"))?;
            for t in tools {
                let name = t["name"].as_str().ok_or_else(|| Diagnostic::error("E701", "a tool has no name"))?;
                if m.tools.insert(name.to_string(), t["inputSchema"].clone()).is_some() {
                    return Err(Diagnostic::error("E701", format!("tool {name} is listed twice")));
                }
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                m.transport.repeatable(false);
                return Ok(m);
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
