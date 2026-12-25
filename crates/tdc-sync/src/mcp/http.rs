//! The HTTP transport: which addresses it may talk to, and one request with its reply.
use super::{Lost, MAX_MESSAGE, Transport};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use tdc_syntax::diag::{Diagnostic, Res};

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

struct HttpReply {
    status: u16,
    /// By name in lower case.
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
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

    fn post(&self, body: &str) -> std::io::Result<HttpReply> {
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
        read_reply(BufReader::new(Until { stream: s, end: Instant::now() + self.timeout }.take(MAX_MESSAGE as u64)))
    }
}

fn bad(m: &str) -> std::io::Error {
    std::io::Error::other(m.to_string())
}

fn read_reply(mut r: impl BufRead) -> std::io::Result<HttpReply> {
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
    let mut body = vec![];
    if headers.get("transfer-encoding").is_some_and(|e| e.eq_ignore_ascii_case("chunked")) {
        body = read_chunks(r)?;
    } else if let Some(n) = headers.get("content-length") {
        let n: usize = n.parse().ok().filter(|n| *n <= MAX_MESSAGE).ok_or_else(|| bad("malformed length"))?;
        body.resize(n, 0);
        r.read_exact(&mut body)?;
    } else {
        r.read_to_end(&mut body)?;
    }
    Ok(HttpReply { status, headers, body })
}

fn read_chunks(mut r: impl BufRead) -> std::io::Result<Vec<u8>> {
    let (mut out, mut line) = (vec![], String::new());
    loop {
        line.clear();
        r.read_line(&mut line)?;
        let n = usize::from_str_radix(line.trim().split(';').next().unwrap_or_default(), 16).map_err(|_| bad("malformed chunk"))?;
        if n == 0 {
            return Ok(out);
        }
        let at = out.len();
        if n > MAX_MESSAGE - at {
            return Err(bad("reply is too large"));
        }
        out.resize(at + n, 0);
        r.read_exact(&mut out[at..])?;
        r.read_exact(&mut [0; 2])?;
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
        let HttpReply { status, headers, body } = got.map_err(|e| Lost(e.to_string()))?;
        if !(200..300).contains(&status) {
            return Err(failure(status, &body));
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
        events(&text).iter().map(|e| json(e)).collect()
    }
}

/// An answer with another status than success. The host may have said why, in JSON.
fn failure(status: u16, body: &[u8]) -> Lost {
    let said = serde_json::from_slice::<Value>(body).ok().and_then(|v| Some(v["error"].as_str()?.to_string())).unwrap_or_default();
    let said: String = said.chars().filter(|c| !c.is_control()).take(200).collect();
    Lost(match status {
        300..400 => format!("HTTP status {status}: redirects are not followed"),
        _ if said.is_empty() => format!("HTTP status {status}"),
        _ => format!("HTTP status {status}: {said}"),
    })
}

/// The data of every event in a stream that has any.
fn events(text: &str) -> Vec<String> {
    let data = |event: &str| {
        let lines: Vec<&str> = event.lines().filter_map(|l| l.strip_prefix("data:")).map(|d| d.strip_prefix(' ').unwrap_or(d)).collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    };
    text.replace("\r\n", "\n").split("\n\n").filter_map(data).collect()
}
