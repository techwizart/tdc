//! Messages and requests of the editor, and their answers.
use super::suggest::{self, World};
use super::text::{offset, path_of, position, range, uri_of};
use super::tree::{self, Item, Shape};
use super::{Doc, PATIENCE, Server, Waiting, bound, live};
use serde_json::{Value, json};
use std::ops::Range;
use std::time::Instant;

impl Server {
    /// Handles one message. False when the editor is done.
    pub(super) fn message(&mut self, m: Value) -> bool {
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
            "initialize" => self.initialize(p),
            "textDocument/completion" => self.completion(uri, at),
            "textDocument/hover" => return self.hover(uri, at, id),
            "textDocument/signatureHelp" => self.signature(uri, at),
            "textDocument/definition" => self.definition(uri, at),
            "textDocument/documentSymbol" => self.docs.get(uri).map_or(json!([]), |d| symbols(&d.text, utf8)),
            "textDocument/codeAction" => repairs(uri, &p["context"]["diagnostics"]),
            "textDocument/inlayHint" => self.hints(uri, &p["range"]),
            "workspace/executeCommand" => self.execute(p),
            "shutdown" => Value::Null,
            _ => {
                (self.send)(
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("{method} is not supported")}}),
                );
                return None;
            }
        })
    }

    fn initialize(&mut self, p: &Value) -> Value {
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

    fn signature(&mut self, uri: &str, at: usize) -> Value {
        let Some((list, best, i)) = self.world(uri, |w| w.signatures(at)).flatten() else { return Value::Null };
        let rows: Vec<Value> = list
            .iter()
            .map(|(l, args, doc)| json!({"label": l, "documentation": {"kind": "markdown", "value": doc}, "parameters": args.iter().map(|a| json!({"label": a})).collect::<Vec<_>>()}))
            .collect();
        json!({"signatures": rows, "activeSignature": best, "activeParameter": i})
    }

    /// Place of a definition in this file, or in a module that it uses.
    fn definition(&mut self, uri: &str, at: usize) -> Value {
        let here = self.world(uri, |w| w.definition(at)).flatten().map(|r| (self.docs[uri].path.clone(), r));
        let far = || {
            let x = |w: &World| w.word_at(at).and_then(|t| w.imports.iter().find(|m| m.label == t)).map(|m| (m.file.clone(), m.at..m.at));
            self.world(uri, x).flatten()
        };
        let Some((path, r)) = here.or_else(far) else { return Value::Null };
        json!({"uri": uri_of(&path), "range": range(&self.text_of(&path), r, self.utf8)})
    }

    /// Values from TouchDesigner behind the names in a part of a file.
    fn hints(&self, uri: &str, part: &Value) -> Value {
        let utf8 = self.utf8;
        let Some(d) = self.docs.get(uri).filter(|_| self.connected) else { return json!([]) };
        let (from, to) = (offset(&d.text, &part["start"], utf8), offset(&d.text, &part["end"], utf8));
        let hint = |(r, names): (Range<usize>, Vec<String>)| {
            let [one] = &names[..] else { return None };
            let v = live::short(self.rows.get(one)?).filter(|_| from <= r.start && r.end <= to)?;
            Some(json!({"position": position(&d.text, r.end, utf8), "label": format!("= {v}"), "paddingLeft": true}))
        };
        json!(self.named(d).into_iter().filter_map(hint).collect::<Vec<_>>())
    }

    /// Commands about TouchDesigner that the editor offers.
    fn execute(&mut self, p: &Value) -> Value {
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
                let uri = a["textDocument"]["uri"].as_str().unwrap_or_default();
                let at = self.docs.get(uri).map_or(0, |d| offset(&d.text, &a["position"], self.utf8));
                return json!(self.under(uri, at));
            }
            _ => {}
        }
        Value::Null
    }

    fn completion(&mut self, uri: &str, at: usize) -> Value {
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
        json!({"isIncomplete": false, "items": list.unwrap_or_default()})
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
                self.waiting.push(Waiting { token, until: Instant::now() + PATIENCE, id: id.clone(), help, names, range: r });
                return None;
            }
        }
        Some(json!({"contents": {"kind": "markdown", "value": help}, "range": r}))
    }
}

/// Repairs that the messages of the compiler carry.
fn repairs(uri: &str, messages: &Value) -> Value {
    let fix = |d: &Value| {
        let (t, new) = (d["data"]["title"].as_str()?, d["data"]["text"].as_str()?);
        Some(
            json!({"title": t, "kind": "quickfix", "diagnostics": [d], "edit": {"changes": {uri: [{"range": d["range"], "newText": new}]}}}),
        )
    };
    json!(messages.as_array().into_iter().flatten().filter_map(fix).collect::<Vec<_>>())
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
