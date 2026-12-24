//! Language server on standard input and output, for `tdl lsp`. Errors come from the ordinary compiler, suggestions from the
//! catalog of the project. Values from a running TouchDesigner are only read, and only when the editor connects, saves or asks.
pub mod live;
pub mod suggest;
pub mod tree;
pub mod words;

use crate::compiler::{Job, Native};
use crate::diag::{Diagnostic, Res, Severity, Span};
use crate::expand::{Budget, Sources};
use crate::graph::Graph;
use crate::project::{Options, Project, Roots};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime};
use suggest::{Import, World};
use tree::{Item, Shape};

/// Pause in typing after which the program is compiled.
const QUIET: Duration = Duration::from_millis(150);
/// Longest wait of a hover for TouchDesigner.
const PATIENCE: Duration = Duration::from_millis(1500);

struct Doc {
    path: PathBuf,
    text: String,
    built: Option<Built>,
}

/// The last version of a file that compiled.
struct Built {
    text: String,
    graph: Graph,
    /// Places in this file that made an operator: offset and id.
    sites: Vec<(usize, String)>,
}

struct Waiting {
    token: u64,
    until: Instant,
    id: Value,
    help: String,
    range: Value,
}

struct Known {
    changed: Option<SystemTime>,
    project: Rc<Project>,
}

pub struct Server {
    send: Box<dyn FnMut(Value)>,
    ask: Sender<live::Ask>,
    docs: BTreeMap<String, Doc>,
    projects: BTreeMap<PathBuf, Known>,
    utf8: bool,
    dirty: bool,
    /// Files that show messages now.
    shown: BTreeSet<String>,
    faults: BTreeMap<String, Vec<Value>>,
    live: bool,
    connected: bool,
    token: u64,
    whole: u64,
    rows: BTreeMap<String, Value>,
    foreign: Vec<(String, String)>,
    waiting: Vec<Waiting>,
}

/// Modules from open editors first, then from the disk.
struct Overlay<'a> {
    roots: &'a Roots,
    open: BTreeMap<&'a Path, &'a str>,
}

impl Sources for Overlay<'_> {
    fn module(&self, name: &str) -> Option<(String, String)> {
        let (shown, text) = self.roots.module(name)?;
        let path = self.roots.base.join(&shown);
        let own = self.open.get(path.as_path()).map(|t| t.to_string());
        Some((shown, own.unwrap_or(text)))
    }
}

fn path_of(uri: &str) -> PathBuf {
    let raw = uri.strip_prefix("file://").unwrap_or(uri).as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < raw.len() {
        let hex = raw.get(i + 1..i + 3).filter(|_| raw[i] == b'%').and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(raw[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    // `/C:/work` names a drive: the first slash belongs to the address.
    let drive = matches!(text.as_bytes(), [b'/', d, b':', ..] if d.is_ascii_alphabetic());
    PathBuf::from(if drive { &text[1..] } else { &text })
}

fn uri_of(p: &Path) -> String {
    let mut s = String::from("file://");
    // Canonical paths of some systems start with this mark, which no editor uses.
    let text = p.to_string_lossy().into_owned();
    let mut text = text.strip_prefix(r"\\?\").unwrap_or(&text).to_string();
    if matches!(text.as_bytes(), [d, b':', ..] if d.is_ascii_alphabetic()) {
        text = format!("/{}", text.replace('\\', "/"));
    }
    for (i, b) in text.bytes().enumerate() {
        if b == b':' && i == 2 {
            s.push(':');
            continue;
        }
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            s.push(b as char);
        } else {
            s += &format!("%{b:02X}");
        }
    }
    s
}

fn offset(text: &str, p: &Value, utf8: bool) -> usize {
    let (line, col) = (p["line"].as_u64().unwrap_or(0) as usize, p["character"].as_u64().unwrap_or(0) as usize);
    let start = if line == 0 { 0 } else { text.match_indices('\n').nth(line - 1).map_or(text.len(), |m| m.0 + 1) };
    let row = text[start..].split('\n').next().unwrap_or("");
    let mut n = 0;
    for (i, c) in row.char_indices() {
        if n >= col {
            return start + i;
        }
        n += if utf8 { c.len_utf8() } else { c.len_utf16() };
    }
    start + row.len()
}

fn position(text: &str, at: usize, utf8: bool) -> Value {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let row = &text[start..at];
    json!({"line": text[..start].matches('\n').count(), "character": if utf8 { row.len() } else { row.encode_utf16().count() }})
}

fn range(text: &str, r: Range<usize>, utf8: bool) -> Value {
    json!({"start": position(text, r.start, utf8), "end": position(text, r.end, utf8)})
}

/// Every name in the file with the form it stands for.
fn bound<'t>(text: &'t str, items: &'t [Item], out: &mut Vec<(tree::Local<'t>, &'t Item)>) {
    for f in items {
        if matches!(f.head(text), Some("let" | "rec")) {
            out.extend(tree::binds(text, f).into_iter().filter_map(|l| l.form.map(|x| (l, x))));
        }
        bound(text, &f.items, out);
    }
}

impl Built {
    fn new(file: &str, text: &str, n: Native) -> Built {
        let mut sites = vec![];
        for e in n.origins.entries.iter().filter(|e| e.field.is_none() && !e.passes.iter().any(|p| p.starts_with("lower.component"))) {
            for s in e.spans.iter().chain(&e.calls).chain(&e.macros).filter(|s| s.file == file) {
                sites.push((s.start, e.physical.clone()));
            }
        }
        sites.sort();
        sites.dedup();
        Built { text: text.into(), graph: n.graph, sites }
    }

    /// Names in the network of the operators that a named form made.
    fn operators(&self, name: &str, form: &Item, text: &str) -> Vec<String> {
        let inside = format!("/{name}/{}", crate::graph::INSIDE);
        let component = self.graph.nodes.iter().filter(|n| n.id.ends_with(&inside)).map(|n| n.name.clone()).collect::<Vec<_>>();
        if !component.is_empty() {
            return component;
        }
        if self.text != text {
            return vec![];
        }
        let own: Vec<&str> = self.sites.iter().filter(|s| s.0 == form.start).map(|s| s.1.as_str()).collect();
        let last = format!("/{name}");
        let exact: Vec<&str> = own.iter().copied().filter(|i| i.ends_with(&last)).collect();
        let pick = if exact.is_empty() { own } else { exact };
        pick.iter().filter_map(|i| Some(self.graph.node(i)?.name.clone())).collect()
    }
}

impl Server {
    fn new(send: Box<dyn FnMut(Value)>, ask: Sender<live::Ask>) -> Server {
        Server {
            send,
            ask,
            docs: BTreeMap::new(),
            projects: BTreeMap::new(),
            utf8: false,
            dirty: false,
            shown: BTreeSet::new(),
            faults: BTreeMap::new(),
            live: false,
            connected: false,
            token: 0,
            whole: 0,
            rows: BTreeMap::new(),
            foreign: vec![],
            waiting: vec![],
        }
    }

    fn tell(&mut self, method: &str, params: Value) {
        (self.send)(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn answer(&mut self, id: Value, result: Value) {
        (self.send)(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    /// Project of a file. It is read again when its settings change.
    fn project(&mut self, path: &Path) -> Res<Rc<Project>> {
        let near = path.parent().unwrap_or(Path::new("/"));
        let own = near.ancestors().find(|d| d.join("tdl.toml").is_file());
        let dir = own.unwrap_or(near).to_path_buf();
        let changed = std::fs::metadata(dir.join("tdl.toml")).and_then(|m| m.modified()).ok();
        if let Some(k) = self.projects.get(&dir).filter(|k| k.changed == changed) {
            return Ok(k.project.clone());
        }
        let mut p = if own.is_some() {
            Project::open(&Options { dir: Some(dir.clone()), ..Default::default() })?
        } else {
            std::env::set_current_dir(&dir).map_err(|e| Diagnostic::error("E801", e.to_string()))?;
            Project::open(&Options::default())?
        };
        (p.dir, p.roots.base) = (dir.clone(), dir.clone());
        let project = Rc::new(p);
        self.projects.insert(dir, Known { changed, project: project.clone() });
        Ok(project)
    }

    /// Compiles one open file. Returns every message with the file it belongs to.
    fn compile(&mut self, uri: &str) -> Vec<(PathBuf, Diagnostic)> {
        let path = self.docs[uri].path.clone();
        let p = match self.project(&path) {
            Ok(p) => p,
            Err(d) => return vec![(path, *d)],
        };
        let doc = &self.docs[uri];
        let open = self.docs.values().map(|d| (d.path.as_path(), d.text.as_str())).collect();
        let sources = Overlay { roots: &p.roots, open };
        let (file, text) = (path.display().to_string(), doc.text.clone());
        let items = tree::read(&text);
        let patches: Vec<String> = tree::defs(&text, &items).iter().filter(|d| d.kind == "defpatch").map(|d| d.name.to_string()).collect();
        let main = &p.manifest.project.patch;
        let patch = patches.iter().find(|n| *n == main).or(patches.first());
        let b = &p.manifest.budget;
        let budget = Budget { depth: b.depth, nodes: b.nodes, steps: b.steps };
        let all = |v: Vec<Diagnostic>| -> Vec<(PathBuf, Diagnostic)> {
            let place = |d: &Diagnostic| d.primary.as_ref().map_or(path.clone(), |s| p.dir.join(&s.file));
            v.into_iter().map(|d| (place(&d), d)).collect()
        };
        let Some(patch) = patch else {
            // A module without a patch is only checked.
            let r = crate::expand::load(&file, &text, &sources, &budget).and_then(|m| crate::check::check(&m, &p.target));
            return all(match r {
                Ok((_, warnings)) => warnings,
                Err(d) => vec![*d],
            });
        };
        let job = Job { file: &file, text: &text, sources: &sources, patch, target: &p.target, budget, strict: p.manifest.policy.strict };
        let r = p.optimizer().and_then(|o| p.native_job(&job, &o));
        let (messages, built) = match r {
            Ok(n) => {
                let v = n.logical.warnings.iter().chain(&n.logical.notes).chain(&n.graph.blockers).cloned().collect();
                (all(v), Some(Built::new(&file, &text, n)))
            }
            Err(d) => (all(vec![*d]), None),
        };
        if built.is_some() {
            self.docs.get_mut(uri).expect("open").built = built;
        }
        messages
    }

    fn text_of(&self, path: &Path) -> String {
        let open = self.docs.values().find(|d| d.path == path).map(|d| d.text.clone());
        open.or_else(|| std::fs::read_to_string(path).ok()).unwrap_or_default()
    }

    fn message_of(&self, path: &Path, d: &Diagnostic) -> Value {
        let text = self.text_of(path);
        let base = path.parent().unwrap_or(Path::new("/"));
        let place = |s: &Span| {
            let p = base.join(&s.file);
            json!({"uri": uri_of(&p), "range": range(&self.text_of(&p), s.start..s.end, self.utf8)})
        };
        let mut message = d.message.clone();
        if let (Some(e), Some(a)) = (&d.expected, &d.actual) {
            message += &format!("\nexpected {e}, found {a}");
        }
        d.fixes.iter().for_each(|f| message += &format!("\n{}", f.message));
        let mut related: Vec<Value> = d.secondary.iter().map(|l| json!({"location": place(&l.span), "message": l.message})).collect();
        related.extend(d.macro_stack.iter().map(|s| json!({"location": place(s), "message": "used here"})));
        let fix = d.fixes.iter().find_map(|f| Some(json!({"title": f.message, "text": f.replacement.as_ref()?})));
        json!({"range": d.primary.as_ref().map_or(json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}), |s| range(&text, s.start..s.end, self.utf8)),
            "severity": match d.severity { Severity::Error => 1, Severity::Warning => 2, Severity::Note => 3 },
            "code": d.code, "source": "tdl", "message": message, "relatedInformation": related, "data": fix})
    }

    /// Compiles everything that is open and shows the result.
    fn check(&mut self) {
        self.dirty = false;
        self.faults.clear();
        for uri in self.docs.keys().cloned().collect::<Vec<_>>() {
            for (path, d) in self.compile(&uri) {
                // A gap in the catalog is nothing that the author can repair. `tdl check` lists them.
                if d.code == "W312" {
                    continue;
                }
                let m = self.message_of(&path, &d);
                let list = self.faults.entry(uri_of(&path)).or_default();
                // Two open files can report the same message.
                if !list.contains(&m) {
                    list.push(m);
                }
            }
        }
        self.show();
    }

    fn show(&mut self) {
        let mut all = self.faults.clone();
        for (uri, d) in &self.docs {
            for (l, names) in self.named(d) {
                for n in names {
                    if let Some(e) = self.rows.get(&n).and_then(live::error) {
                        all.entry(uri.clone()).or_default().push(
                            json!({"range": range(&d.text, l.clone(), self.utf8), "severity": 2, "source": "TouchDesigner", "message": format!("{n}: {e}")}),
                        );
                    }
                }
            }
            all.entry(uri.clone()).or_default();
        }
        let now: BTreeSet<String> = all.keys().cloned().collect();
        for uri in self.shown.difference(&now).cloned().collect::<Vec<_>>() {
            self.tell("textDocument/publishDiagnostics", json!({"uri": uri, "diagnostics": []}));
        }
        for (uri, list) in all {
            self.tell("textDocument/publishDiagnostics", json!({"uri": uri, "diagnostics": list}));
        }
        self.shown = now;
    }

    /// Names of a file with the operators they stand for.
    fn named(&self, d: &Doc) -> Vec<(Range<usize>, Vec<String>)> {
        let Some(b) = &d.built else { return vec![] };
        let items = tree::read(&d.text);
        let mut v = vec![];
        bound(&d.text, &items, &mut v);
        v.into_iter().map(|(l, f)| (l.at, b.operators(l.name, f, &d.text))).filter(|x| !x.1.is_empty()).collect()
    }

    fn world<R>(&mut self, uri: &str, f: impl FnOnce(&World) -> R) -> Option<R> {
        let path = self.docs.get(uri)?.path.clone();
        let p = self.project(&path).ok()?;
        let text = &self.docs[uri].text;
        let items = tree::read(text);
        let mut imports = vec![];
        for u in items.iter().filter(|u| u.head(text) == Some("use")) {
            let [_, module, _, short] = &u.items[..] else { continue };
            let Some((file, body)) = p.roots.module(module.text(text)) else { continue };
            for d in tree::defs(&body, &tree::read(&body)) {
                imports.push(Import {
                    label: format!("{}/{}", short.text(text), d.name),
                    calls: d.calls.clone(),
                    doc: d.doc.clone(),
                    file: p.roots.base.join(&file),
                    at: d.name_at.start,
                });
            }
        }
        let w = World { text, items: &items, target: &p.target, foreign: &self.foreign, modules: modules(&p.roots), imports };
        Some(f(&w))
    }

    // ---- TouchDesigner

    fn look(&mut self, uri: Option<&str>, names: Vec<String>, cook: bool, list: bool) -> Option<u64> {
        let doc = uri.and_then(|u| self.docs.get(u)).or(self.docs.values().next())?;
        let path = doc.path.clone();
        let p = self.project(&path).ok()?;
        p.info().host.as_ref()?;
        self.token += 1;
        self.ask.send(live::Ask { dir: p.dir.clone(), names, cook, list, token: self.token }).ok()?;
        Some(self.token)
    }

    /// Reads the value of every name that stands for one operator.
    fn refresh(&mut self) {
        let mut names: Vec<String> = self.docs.values().flat_map(|d| self.named(d)).filter(|x| x.1.len() == 1).flat_map(|x| x.1).collect();
        names.sort();
        names.dedup();
        match self.look(None, names, false, true) {
            Some(t) => self.whole = t,
            None => self.state("off", "this project has no TouchDesigner in tdl.toml"),
        }
    }

    fn state(&mut self, state: &str, text: &str) {
        self.tell("tdl/live", json!({"state": state, "text": text}));
    }

    fn seen(&mut self, a: live::Answer) {
        let whole = a.token == self.whole;
        let row = |v: &Value| Some((v["name"].as_str()?.to_string(), v.clone()));
        match a.result {
            Ok(s) => {
                self.connected = true;
                if whole {
                    self.rows.clear();
                }
                self.rows.extend(s.rows.iter().filter_map(row));
                if let Some(f) = s.foreign {
                    self.foreign = f;
                }
                if whole {
                    self.state("connected", &format!("{} operators of this program, {} others", s.operators, self.foreign.len()));
                }
            }
            Err(e) => {
                if whole || self.connected {
                    self.state("error", &e);
                }
                self.connected = false;
                self.rows.clear();
            }
        }
        let (now, later) = std::mem::take(&mut self.waiting).into_iter().partition(|w: &Waiting| w.token == a.token);
        self.waiting = later;
        for w in now {
            let lines: Vec<String> = s_rows(&w.help, &self.rows);
            self.hovered(w.id, &w.help, &lines, w.range);
        }
        if whole {
            self.show();
            self.token += 1;
            let id = format!("hints-{}", self.token);
            (self.send)(json!({"jsonrpc": "2.0", "id": id, "method": "workspace/inlayHint/refresh", "params": null}));
        }
    }

    fn hovered(&mut self, id: Value, help: &str, lines: &[String], range: Value) {
        let shown = help.split(MARK).next().unwrap_or(help);
        let live = if lines.is_empty() { String::new() } else { format!("\n\n---\n{}", lines.join("\n\n")) };
        self.answer(id, json!({"contents": {"kind": "markdown", "value": format!("{shown}{live}")}, "range": range}));
    }

    /// Answers that waited long enough for TouchDesigner, and the compiler after a pause in typing.
    fn idle(&mut self) {
        let (late, wait) = std::mem::take(&mut self.waiting).into_iter().partition(|w: &Waiting| w.until <= Instant::now());
        self.waiting = wait;
        for w in late {
            self.hovered(w.id, &w.help, &[], w.range);
        }
        if self.dirty {
            self.check();
            if self.live && self.whole == 0 {
                self.refresh();
            }
        }
    }

    // ---- requests

    /// Handles one message. False when the editor is done.
    fn message(&mut self, m: Value) -> bool {
        let Some(method) = m["method"].as_str() else { return true };
        let (p, id) = (&m["params"], m["id"].clone());
        let uri = p["textDocument"]["uri"].as_str().unwrap_or_default().to_string();
        match method {
            "exit" => return false,
            "textDocument/didOpen" => {
                let text = p["textDocument"]["text"].as_str().unwrap_or_default().to_string();
                self.docs.insert(uri.clone(), Doc { path: path_of(&uri), text, built: None });
                self.dirty = true;
            }
            "textDocument/didChange" => {
                let text = p["contentChanges"].as_array().and_then(|c| c.last()).and_then(|c| c["text"].as_str());
                if let (Some(d), Some(t)) = (self.docs.get_mut(&uri), text) {
                    d.text = t.into();
                    self.dirty = true;
                }
            }
            "textDocument/didClose" => {
                self.docs.remove(&uri);
                self.dirty = true;
            }
            "textDocument/didSave" => {
                self.check();
                if self.live {
                    self.refresh();
                }
            }
            _ if id.is_null() => {}
            _ => {
                let r = self.request(method, &uri, p, &id);
                if let Some(r) = r {
                    self.answer(id, r);
                }
            }
        }
        true
    }

    /// Result of a request, or `None` when it is answered later.
    fn request(&mut self, method: &str, uri: &str, p: &Value, id: &Value) -> Option<Value> {
        let utf8 = self.utf8;
        let at = self.docs.get(uri).map_or(0, |d| offset(&d.text, &p["position"], utf8));
        Some(match method {
            "initialize" => {
                let known = p["capabilities"]["general"]["positionEncodings"].as_array();
                self.utf8 = known.is_some_and(|v| v.contains(&json!("utf-8")));
                self.live = p["initializationOptions"]["live"] == true;
                json!({"serverInfo": {"name": "tdl", "version": env!("CARGO_PKG_VERSION")}, "capabilities": {
                    "positionEncoding": if self.utf8 { "utf-8" } else { "utf-16" },
                    "textDocumentSync": {"openClose": true, "change": 1, "save": true},
                    "completionProvider": {"triggerCharacters": ["(", ":", "/", "\"", "["]},
                    "signatureHelpProvider": {"triggerCharacters": ["(", " "]},
                    "hoverProvider": true, "definitionProvider": true, "documentSymbolProvider": true, "codeActionProvider": true, "inlayHintProvider": true,
                    "executeCommandProvider": {"commands": ["tdl.live.start", "tdl.live.stop", "tdl.live.refresh", "tdl.operators"]},
                }})
            }
            "textDocument/completion" => self.completion(uri, at)?,
            "textDocument/hover" => return self.hover(uri, at, id),
            "textDocument/signatureHelp" => {
                let s = self.world(uri, |w| w.signatures(at)).flatten();
                s.map_or(Value::Null, |(list, best, i)| {
                    let rows: Vec<Value> = list
                        .iter()
                        .map(|(l, args, doc)| json!({"label": l, "documentation": {"kind": "markdown", "value": doc}, "parameters": args.iter().map(|a| json!({"label": a})).collect::<Vec<_>>()}))
                        .collect();
                    json!({"signatures": rows, "activeSignature": best, "activeParameter": i})
                })
            }
            "textDocument/definition" => {
                let here = self.world(uri, |w| w.definition(at)).flatten().map(|r| (self.docs[uri].path.clone(), r));
                let far = || {
                    let x = |w: &World| {
                        w.word_at(at).and_then(|t| w.imports.iter().find(|m| m.label == t)).map(|m| (m.file.clone(), m.at..m.at))
                    };
                    self.world(uri, x).flatten()
                };
                here.or_else(far).map_or(Value::Null, |(p, r)| json!({"uri": uri_of(&p), "range": range(&self.text_of(&p), r, utf8)}))
            }
            "textDocument/documentSymbol" => self.docs.get(uri).map_or(json!([]), |d| symbols(&d.text, utf8)),
            "textDocument/codeAction" => {
                let fix = |d: &Value| {
                    let (t, new) = (d["data"]["title"].as_str()?, d["data"]["text"].as_str()?);
                    Some(
                        json!({"title": t, "kind": "quickfix", "diagnostics": [d], "edit": {"changes": {uri: [{"range": d["range"], "newText": new}]}}}),
                    )
                };
                json!(p["context"]["diagnostics"].as_array().into_iter().flatten().filter_map(fix).collect::<Vec<_>>())
            }
            "textDocument/inlayHint" => {
                let Some(d) = self.docs.get(uri).filter(|_| self.connected) else { return Some(json!([])) };
                let (from, to) = (offset(&d.text, &p["range"]["start"], utf8), offset(&d.text, &p["range"]["end"], utf8));
                let hint = |(r, names): (Range<usize>, Vec<String>)| {
                    let [one] = &names[..] else { return None };
                    let v = live::short(self.rows.get(one)?).filter(|_| from <= r.start && r.end <= to)?;
                    Some(json!({"position": position(&d.text, r.end, utf8), "label": format!("= {v}"), "paddingLeft": true}))
                };
                json!(self.named(d).into_iter().filter_map(hint).collect::<Vec<_>>())
            }
            "workspace/executeCommand" => {
                match p["command"].as_str().unwrap_or_default() {
                    "tdl.live.start" => {
                        self.live = true;
                        self.refresh();
                    }
                    "tdl.live.stop" => {
                        (self.live, self.connected) = (false, false);
                        self.rows.clear();
                        self.show();
                        self.state("off", "");
                    }
                    "tdl.live.refresh" => self.refresh(),
                    "tdl.operators" => {
                        let a = &p["arguments"][0];
                        let uri = a["textDocument"]["uri"].as_str().unwrap_or_default().to_string();
                        let at = self.docs.get(&uri).map_or(0, |d| offset(&d.text, &a["position"], utf8));
                        return Some(json!(self.under(&uri, at)));
                    }
                    _ => {}
                }
                Value::Null
            }
            "shutdown" => Value::Null,
            _ => {
                (self.send)(
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("{method} is not supported")}}),
                );
                return None;
            }
        })
    }

    fn completion(&mut self, uri: &str, at: usize) -> Option<Value> {
        let utf8 = self.utf8;
        let list = self.world(uri, |w| {
            let o = w.complete(at);
            let r = range(w.text, o.from..at, utf8);
            let one = |x: &suggest::Offer| {
                let mut v = json!({"label": x.label, "kind": x.sort as u8, "detail": x.detail, "filterText": x.label, "sortText": format!("{}{}", x.rank, x.label),
                    "textEdit": {"range": r, "newText": x.snippet.as_ref().unwrap_or(&x.label)}, "insertTextFormat": if x.snippet.is_some() { 2 } else { 1 }});
                if !x.doc.is_empty() {
                    v["documentation"] = json!({"kind": "markdown", "value": x.doc});
                }
                v
            };
            o.list.iter().map(one).collect::<Vec<_>>()
        });
        Some(json!({"isIncomplete": false, "items": list.unwrap_or_default()}))
    }

    /// Operators that the name at an offset stands for, in the network.
    fn under(&self, uri: &str, at: usize) -> Vec<String> {
        let Some(d) = self.docs.get(uri) else { return vec![] };
        let items = tree::read(&d.text);
        let around = tree::chain(&items, at);
        let named = self.named(d);
        let exact = |r: &Range<usize>| named.iter().find(|n| n.0 == *r).map(|n| n.1.clone());
        // The word itself, the name it refers to, or the innermost named form around the cursor.
        if let Some(w) = around.last().filter(|w| w.shape == Shape::Atom) {
            let own = tree::locals(&d.text, &around, d.text.len());
            if let Some(v) = own.iter().rfind(|l| l.name == w.text(&d.text)).and_then(|l| exact(&l.at)) {
                return v;
            }
        }
        let mut all = vec![];
        bound(&d.text, &items, &mut all);
        let near = all.into_iter().filter(|(l, f)| l.at.start <= at && at <= f.end).min_by_key(|(l, f)| f.end - l.at.start);
        near.and_then(|(l, _)| exact(&l.at)).unwrap_or_default()
    }

    fn hover(&mut self, uri: &str, at: usize, id: &Value) -> Option<Value> {
        let utf8 = self.utf8;
        let found = self
            .world(uri, |w| w.hover(at).map(|(r, h)| (range(w.text, r, utf8), h, w.word_at(at).is_some_and(|t| t.starts_with(':')))))
            .flatten();
        let Some((r, help, keyword)) = found else { return Some(Value::Null) };
        let names = if keyword { vec![] } else { self.under(uri, at) };
        if self.connected && !names.is_empty() {
            let names: Vec<String> = names.into_iter().take(16).collect();
            if let Some(token) = self.look(Some(uri), names.clone(), false, false) {
                let help = format!("{help}{MARK}{}", names.join(MARK));
                self.waiting.push(Waiting { token, until: Instant::now() + PATIENCE, id: id.clone(), help, range: r });
                return None;
            }
        }
        Some(json!({"contents": {"kind": "markdown", "value": help}, "range": r}))
    }
}

/// Separates the help of a waiting hover from the names of its operators.
const MARK: &str = "\u{1f}";

fn s_rows(help: &str, rows: &BTreeMap<String, Value>) -> Vec<String> {
    help.split(MARK).skip(1).filter_map(|n| rows.get(n)).map(live::line).collect()
}

fn symbols(text: &str, utf8: bool) -> Value {
    fn inner(text: &str, f: &Item, utf8: bool, out: &mut Vec<Value>) {
        if f.head(text) == Some("let") {
            for l in tree::binds(text, f) {
                let Some(x) = l.form else { continue };
                let mut children = vec![];
                inner(text, x, utf8, &mut children);
                let head = x.head(text).unwrap_or_default();
                let kind = if head == "component" { 2 } else { 13 };
                out.push(json!({"name": l.name, "detail": head, "kind": kind, "range": range(text, l.at.start..x.end, utf8),
                    "selectionRange": range(text, l.at.clone(), utf8), "children": children}));
            }
        }
        f.items.iter().filter(|x| x.shape == Shape::List).for_each(|x| inner(text, x, utf8, out));
    }
    let items = tree::read(text);
    let one = |d: &tree::Def| {
        let mut children = vec![];
        if d.kind == "defpatch" {
            d.form.items.iter().for_each(|x| inner(text, x, utf8, &mut children));
        }
        let kind = match d.kind {
            "def" => 14,
            "deftype" => 23,
            "defpatch" => 5,
            _ => 12,
        };
        json!({"name": d.name, "detail": d.kind, "kind": kind, "range": range(text, d.form.span(), utf8), "selectionRange": range(text, d.name_at.clone(), utf8), "children": children})
    };
    json!(tree::defs(text, &items).iter().map(one).collect::<Vec<_>>())
}

/// Names of all modules in the directories of a project.
fn modules(roots: &Roots) -> Vec<String> {
    fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten().take(500) {
            let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if path.is_dir() && depth < 4 && !name.starts_with('.') && name != "target" {
                walk(&path, &format!("{prefix}{name}."), depth + 1, out);
            } else if let Some(n) = name.strip_suffix(".tdl") {
                out.push(format!("{prefix}{n}"));
            }
        }
    }
    let mut out = vec![];
    roots.dirs.iter().for_each(|d| walk(&roots.base.join(d), "", 0, &mut out));
    out.extend(crate::project::LIBRARY.iter().map(|m| m.0.to_string()));
    out.sort();
    out.dedup();
    out
}

enum Event {
    Message(Value),
    Live(live::Answer),
    End,
}

fn read(input: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = n.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

/// Serves one editor until it leaves.
pub fn serve() {
    let (tx, rx) = channel();
    let events = tx.clone();
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        while let Some(m) = read(&mut input) {
            if events.send(Event::Message(m)).is_err() {
                return;
            }
        }
        let _ = events.send(Event::End);
    });
    let ask = live::start(move |a| drop(tx.send(Event::Live(a))));
    let send = Box::new(|v: Value| {
        let (body, mut out) = (v.to_string(), std::io::stdout().lock());
        let _ = write!(out, "Content-Length: {}\r\n\r\n{body}", body.len()).and_then(|()| out.flush());
    });
    let mut s = Server::new(send, ask);
    loop {
        let wait = if s.dirty || !s.waiting.is_empty() { QUIET } else { Duration::from_secs(3600) };
        match rx.recv_timeout(wait) {
            Ok(Event::Message(m)) => {
                if !s.message(m) {
                    return;
                }
            }
            Ok(Event::Live(a)) => s.seen(a),
            Err(RecvTimeoutError::Timeout) => s.idle(),
            Ok(Event::End) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_paths_agree() {
        for (uri, path) in [
            ("file:///home/a%20b/x.tdl", "/home/a b/x.tdl"),
            ("file:///C:/my%20work/x.tdl", "C:/my work/x.tdl"),
            ("file:///c%3A/x.tdl", "c:/x.tdl"),
        ] {
            assert_eq!(path_of(uri), PathBuf::from(path));
            assert_eq!(path_of(&uri_of(Path::new(path))), PathBuf::from(path));
        }
        assert_eq!(uri_of(Path::new(r"\\?\C:\work\x.tdl")), "file:///C:/work/x.tdl");
    }
}
