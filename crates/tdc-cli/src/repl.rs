//! Offline REPL. It keeps a draft module, compiles it with the ordinary pipeline, and can plan and
//! apply against an in-process simulated host. A failed input never changes the previous version.
use crate::client::{Approval, Client, Profile, Store, apply, plan_change};
use crate::compiler::Native;
use crate::diag::{Diagnostic, Res, err, line_text};
use crate::ir::Program;
use crate::mcp::Mcp;
use crate::mock::{Host, Local};
use crate::project::{Project, request_id};
use crate::scalar::Lit;
use crate::sim::{Saved, Sim, Val};
use crate::sync::Decisions;
use crate::syntax::{Cst, Syn};
use crate::types::{Gid, Kind, Ty};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

const FILE: &str = "<repl>";
const IT: &str = "repl-value";
const FORMS: &[&str] = &["use", "def", "deftype", "defn", "defpatch", "define-syntax", "extern"];

#[derive(Clone, Default)]
struct Version {
    module: String,
    /// Name and text of each definition, in order of first appearance.
    forms: Vec<(String, String)>,
}

impl Version {
    fn text(&self) -> String {
        let mut s = format!("(module {})\n", self.module);
        for (_, f) in &self.forms {
            s += f;
            s += "\n";
        }
        s
    }

    fn patches(&self) -> Vec<String> {
        self.forms.iter().filter_map(|(n, _)| n.strip_prefix("defpatch ").map(str::to_string)).collect()
    }
}

struct Attached {
    host: Rc<RefCell<Host>>,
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

pub struct Repl<'a> {
    project: &'a Project,
    now: Version,
    history: Vec<Version>,
    /// State of traces per patch, kept across compatible edits.
    states: BTreeMap<String, BTreeMap<String, Saved>>,
    attached: Option<Attached>,
    /// TouchDesigner of the project. Connected by the first `:look`, only read.
    live: Option<Client>,
    pub offline: bool,
    pub done: bool,
}

/// True when brackets are balanced, so that the input can be submitted.
pub fn complete(text: &str) -> bool {
    match Cst::parse(FILE, text) {
        Ok(_) => true,
        Err(d) => {
            let (mut depth, mut string, mut escape, mut comment) = (0i64, false, false, false);
            for c in text.chars() {
                match c {
                    '\n' => comment = false,
                    _ if comment => {}
                    _ if escape => escape = false,
                    '\\' if string => escape = true,
                    '"' => string = !string,
                    _ if string => {}
                    ';' => comment = true,
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => depth -= 1,
                    _ => {}
                }
            }
            // Only an input that is still open can become valid by adding more text.
            !(d.code == "E102" || d.code == "E101") || depth <= 0 && !string
        }
    }
}

impl<'a> Repl<'a> {
    pub fn new(project: &'a Project) -> Repl<'a> {
        Repl {
            project,
            now: Version { module: "repl".into(), forms: vec![] },
            history: vec![],
            states: BTreeMap::new(),
            attached: None,
            live: None,
            offline: false,
            done: false,
        }
    }

    /// Handles one complete input.
    pub fn input(&mut self, text: &str) -> Res<Value> {
        let text = text.trim();
        if let Some(c) = text.strip_prefix(':') {
            let (name, rest) = c.split_once(char::is_whitespace).unwrap_or((c, ""));
            return self.command(name, rest.trim());
        }
        let cst = Cst::parse(FILE, text)?;
        if cst.forms.is_empty() {
            return Ok(json!({}));
        }
        let heads: Vec<bool> = cst.forms.iter().map(|f| f.head().is_some_and(|h| FORMS.contains(&h.text.as_str()))).collect();
        match (&heads[..], &cst.forms[..]) {
            (h, _) if h.iter().all(|x| *x) => self.define(&cst, text),
            ([false], [f]) => self.eval(&text[f.span().start..f.span().end]),
            _ => err("E103", "enter either definitions or one expression"),
        }
    }

    fn define(&mut self, cst: &Cst, text: &str) -> Res<Value> {
        let mut next = self.now.clone();
        let mut names = vec![];
        for f in &cst.forms {
            let key = key(f)?;
            let body = text[f.span().start..f.span().end].to_string();
            match next.forms.iter_mut().find(|(n, _)| *n == key) {
                Some(x) => x.1 = body,
                None if key.starts_with("use ") => {
                    let at = next.forms.iter().take_while(|(n, _)| n.starts_with("use ")).count();
                    next.forms.insert(at, (key.clone(), body));
                }
                None => next.forms.push((key.clone(), body)),
            }
            names.push(key);
        }
        self.commit(next)?;
        Ok(json!({"defined": names}))
    }

    /// Accepts a version only if the module and all of its patches still compile.
    fn commit(&mut self, next: Version) -> Res<()> {
        let text = next.text();
        let job = self.project.job(FILE, &text, IT);
        let modules = crate::expand::load(FILE, &text, &self.project.roots, &job.budget)?;
        crate::check::check(&modules, &self.project.target)?;
        for p in next.patches() {
            self.project.logical(FILE, &text, &p)?;
        }
        self.history.push(std::mem::replace(&mut self.now, next));
        Ok(())
    }

    /// Adds a patch that returns one expression. The draft does not change.
    fn wrap(&self, e: &str) -> String {
        format!("{}(defpatch {IT} [] (outputs :it {e}\n))\n", self.now.text())
    }

    fn ty(&self, e: &str) -> Res<Ty> {
        let text = self.wrap(e);
        let job = self.project.job(FILE, &text, IT);
        let modules = crate::expand::load(FILE, &text, &self.project.roots, &job.budget)?;
        let (unit, _) = crate::check::check(&modules, &self.project.target)?;
        let id = Gid { module: unit.root.clone(), name: crate::syntax::Name::plain(IT) };
        match &unit.patches[&id].body.kind {
            Kind::Outputs(v) if !v.is_empty() => Ok(v[0].1.ty.clone()),
            _ => err("E103", "expected an expression"),
        }
    }

    fn eval(&mut self, e: &str) -> Res<Value> {
        let ty = self.ty(e)?;
        let text = self.wrap(e);
        let l = self.project.logical(FILE, &text, IT)?;
        let f = Sim::new(&l.program, &self.project.target)?.step(&BTreeMap::new(), None, 1.0 / 60.0)?;
        Ok(
            json!({"type": ty.to_string(), "value": f.output("it").map(Val::json), "unsupported": f.unsupported, "approximated": f.approximated}),
        )
    }

    fn patch(&self, name: &str) -> Res<String> {
        let known = self.now.patches();
        match (name, &known[..]) {
            ("", [one]) => Ok(one.clone()),
            ("", _) => err("E201", format!("name a patch; defined: {}", known.join(", "))),
            (n, k) if k.iter().any(|p| p == n) => Ok(n.into()),
            (n, _) => err("E201", format!("no patch `{n}`")),
        }
    }

    fn program(&self, patch: &str) -> Res<Program> {
        Ok(self.project.logical(FILE, &self.now.text(), &self.patch(patch)?)?.program)
    }

    fn native(&self, v: &Version, patch: &str) -> Res<Native> {
        self.project.native(FILE, &v.text(), &self.patch(patch)?)
    }

    fn command(&mut self, name: &str, rest: &str) -> Res<Value> {
        let words: Vec<&str> = rest.split_whitespace().collect();
        let word = |i: usize| words.get(i).copied().unwrap_or("");
        match name {
            "help" => Ok(json!({"commands": [
                ":type EXPR", ":expand FORM", ":anf [PATCH]", ":graph [PATCH]", ":why ID [FIELD]", ":diff [PATCH]", ":list", ":source",
                ":trace PATCH FRAMES [JSON inputs or list of inputs]", ":drop-state [PATCH]", ":test PATCH OUTPUT EXPECTED [JSON inputs]", ":undo", ":reset", ":load FILE",
                ":look OPERATOR... (reads TouchDesigner)", ":attach", ":edit OPERATOR PARAM JSON", ":pull [PATCH]", ":preview [PATCH]", ":apply [PATCH] [ADDRESS=source|live|pin | state:ID | delete:ID]...", ":restart", ":quit"]})),
            "quit" | "exit" => {
                self.done = true;
                Ok(json!({}))
            }
            "type" => Ok(json!({"type": self.ty(rest)?.to_string()})),
            "expand" => {
                let is_def =
                    Cst::parse(FILE, rest)?.forms.first().and_then(|f| f.head().map(|h| FORMS.contains(&h.text.as_str()))) == Some(true);
                let text = if is_def { format!("{}{rest}\n", self.now.text()) } else { self.wrap(rest) };
                let job = self.project.job(FILE, &text, IT);
                let m = crate::expand::load(FILE, &text, &self.project.roots, &job.budget)?;
                let last = m.map[m.order.last().expect("root module")].forms.last().map(Syn::print).unwrap_or_default();
                Ok(json!({"expanded": last, "expansions": m.expansions}))
            }
            "anf" => Ok(json!({"anf": self.program(word(0))?.listing().lines().collect::<Vec<_>>()})),
            "graph" => {
                let n = self.native(&self.now, word(0))?;
                Ok(json!({"graph": n.graph, "fingerprint": n.graph.fingerprint()}))
            }
            "why" => {
                let n = self.native(&self.now, if self.now.patches().len() > 1 { word(0).split('/').next().unwrap_or("") } else { "" })?;
                let text = self.now.text();
                let field = (!word(1).is_empty()).then(|| word(1));
                let rows: Vec<Value> = n
                    .origins
                    .find(word(0), field)
                    .into_iter()
                    .map(|o| json!({"physical": o.physical, "field": o.field, "logical": o.logical, "passes": o.passes, "inverse": o.inverse,
                        "source": o.spans.iter().map(|s| if s.file == FILE { line_text(&text, s) } else { format!("{}:{}", s.file, s.start) }).collect::<Vec<_>>()}))
                    .collect();
                let gone: Vec<_> = n.origins.eliminated.iter().filter(|e| e.0 == word(0)).collect();
                if rows.is_empty() && gone.is_empty() {
                    err("E201", format!("nothing is known about {}", word(0)))
                } else {
                    Ok(json!({"origins": rows, "eliminated": gone}))
                }
            }
            "diff" => {
                let Some(old) = self.history.last() else { return Ok(json!({"changed": []})) };
                let new = self.native(&self.now, word(0))?.graph.all_fields();
                // The previous version may not have had this patch.
                let old = self.native(old, word(0)).map(|n| n.graph.all_fields()).unwrap_or_default();
                let mut rows = vec![];
                for id in old.keys().chain(new.keys().filter(|k| !old.contains_key(*k))) {
                    let (a, b) = (old.get(id).cloned().unwrap_or_default(), new.get(id).cloned().unwrap_or_default());
                    for f in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))).filter(|k| a.get(*k) != b.get(*k)) {
                        rows.push(json!({"id": id, "field": f, "before": a.get(f), "after": b.get(f)}));
                    }
                }
                Ok(json!({"changed": rows}))
            }
            "list" => Ok(json!({"definitions": self.now.forms.iter().map(|f| &f.0).collect::<Vec<_>>(), "versions": self.history.len()})),
            "source" => Ok(json!({"source": self.now.text()})),
            "undo" => {
                self.now = self.history.pop().ok_or_else(|| Diagnostic::error("E103", "nothing to undo"))?;
                Ok(
                    json!({"definitions": self.now.forms.iter().map(|f| &f.0).collect::<Vec<_>>(), "note": "only the draft changed; host changes need a new plan"}),
                )
            }
            "reset" => {
                self.history.push(std::mem::replace(&mut self.now, Version { module: "repl".into(), forms: vec![] }));
                self.states.clear();
                Ok(json!({"definitions": []}))
            }
            "load" => {
                let text = crate::project::read_file(std::path::Path::new(rest))?;
                let cst = Cst::parse(rest, &text)?;
                let module = cst
                    .forms
                    .first()
                    .and_then(Syn::list)
                    .and_then(|l| l.get(1)?.sym().map(|s| s.text.clone()))
                    .ok_or_else(|| Diagnostic::error("E103", "the file has no module form"))?;
                let mut forms = vec![];
                for f in &cst.forms[1..] {
                    forms.push((key(f)?, text[f.span().start..f.span().end].to_string()));
                }
                self.commit(Version { module, forms })?;
                self.command("list", "")
            }
            "trace" => self.trace(word(0), word(1), rest.splitn(3, char::is_whitespace).nth(2).unwrap_or("")),
            "drop-state" => {
                let p = self.patch(word(0))?;
                Ok(json!({"dropped": self.states.remove(&p).map_or(0, |s| s.len())}))
            }
            "test" => {
                let want: Value = json_of(word(2))?;
                let p = self.program(word(0))?;
                let inputs = inputs(&p, &json_of(rest.splitn(4, char::is_whitespace).nth(3).unwrap_or("{}"))?)?;
                let f = Sim::new(&p, &self.project.target)?.step(&inputs, None, 1.0 / 60.0)?;
                let got = f.output(word(1)).ok_or_else(|| Diagnostic::error("E201", format!("no output `{}`", word(1))))?.json();
                let near = matches!((got.as_f64(), want.as_f64()), (Some(a), Some(b)) if (a - b).abs() <= 1e-6);
                if near || got == want {
                    Ok(json!({"passed": true, "value": got}))
                } else {
                    Err(Diagnostic::error("E461", "the test failed").types(want, got))
                }
            }
            "look" => {
                if self.offline {
                    return err("E801", "this session is offline; start `tdl repl` without --offline");
                }
                if words.is_empty() || words.len() > 16 {
                    return err("E103", "name 1 to 16 operators, such as `:look clock l1/femur`");
                }
                let mut c = match self.live.take() {
                    Some(c) => c,
                    None => self.project.connect()?,
                };
                let names: Vec<String> = words.iter().map(|w| w.to_string()).collect();
                let v = c.observe(&self.project.manifest.project.id, &self.project.info().root, &names, 1, false, false);
                // A failed connection is made again next time.
                self.live = v.is_ok().then_some(c);
                Ok(json!({"operators": v?["operators"]}))
            }
            "attach" => {
                let dir = std::env::temp_dir().join(request_id());
                let project = &self.project.manifest.project.id;
                let t = Rc::new(self.project.target.clone());
                let host = Rc::new(RefCell::new(Host::new(&self.project.info().root, project, &t.catalog.build, t.clone())));
                let client = Client::connect(Mcp::connect(Box::new(Local(host.clone())))?, Profile::named("simulated")?)?;
                let store = Store::open(&dir)?;
                self.attached = Some(Attached { host, client, store, _dir: TempDir(dir) });
                Ok(json!({"attached": "simulated host in this process", "modeled": true}))
            }
            "edit" => {
                let v = json_of(rest.splitn(3, char::is_whitespace).nth(2).unwrap_or(""))?;
                self.host()?.host.borrow_mut().edit(word(0), word(1), v)?;
                Ok(json!({"edited": word(0), "by": "simulated user"}))
            }
            "restart" => {
                let a = self.host()?;
                a.host.borrow_mut().restart(false);
                a.client = Client::connect(Mcp::connect(Box::new(Local(a.host.clone())))?, Profile::named("simulated")?)?;
                Ok(json!({"session": a.client.info.session}))
            }
            "pull" | "preview" | "apply" => self.sync(name, &words),
            _ => err("E201", format!("unknown command :{name}; try :help")),
        }
    }

    fn host(&mut self) -> Res<&mut Attached> {
        self.attached.as_mut().ok_or_else(|| Diagnostic::error("E801", "no host; use :attach for a simulated one"))
    }

    fn sync(&mut self, what: &str, words: &[&str]) -> Res<Value> {
        let named = words.first().copied().filter(|w| !w.contains(['=', ':'])).unwrap_or("");
        let graph = self.native(&self.now, named)?.graph;
        let (project, target) = (self.project, &self.project.target);
        let mut decisions = Decisions::new();
        let mut approvals = BTreeSet::new();
        for w in words.iter().skip(usize::from(!named.is_empty())) {
            match w.split_once('=') {
                Some((a, c)) => {
                    decisions.insert(
                        a.into(),
                        serde_json::from_value(json!(c))
                            .map_err(|_| Diagnostic::error("E103", format!("unknown choice {c}; use source, live or pin")))?,
                    );
                }
                None => {
                    approvals.insert(w.to_string());
                }
            }
        }
        let a = self.host()?;
        let live = a.client.snapshot(&project.manifest.project.id, &project.info().root, target)?;
        let p = plan_change(&graph, a.store.base.as_ref(), &live, &Default::default(), &decisions, &approvals, target)?;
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

    fn trace(&mut self, patch: &str, frames: &str, spec: &str) -> Res<Value> {
        let name = self.patch(patch)?;
        let p = self.program(&name)?;
        let n: usize = frames
            .parse()
            .ok()
            .filter(|n| *n <= 100_000)
            .ok_or_else(|| Diagnostic::error("E103", "expected a number of frames up to 100000"))?;
        let spec = if spec.trim().is_empty() { json!({}) } else { json_of(spec)? };
        let mut sim = Sim::new(&p, &self.project.target)?;
        let kept: Vec<String> = match self.states.get(&name) {
            Some(s) => {
                sim.import(s)?;
                sim.export().into_keys().collect()
            }
            None => vec![],
        };
        let mut rows = vec![];
        for i in 0..n {
            let row = match spec.as_array() {
                Some(a) if a.is_empty() => &Value::Null,
                Some(a) => &a[i.min(a.len() - 1)],
                None => &spec,
            };
            rows.push(sim.step(&inputs(&p, row)?, None, 1.0 / 60.0)?.json());
        }
        self.states.insert(name, sim.export());
        Ok(json!({"frames": rows, "state_kept": kept}))
    }
}

/// A result for a person. `None` when only the full form says enough.
pub fn brief(v: &Value) -> Option<String> {
    if let Some(rows) = v["operators"].as_array() {
        return Some(rows.iter().map(|r| crate::lsp::live::line(r).replace("**", "").replace('`', "")).collect::<Vec<_>>().join("\n"));
    }
    if let Some(d) = v["defined"].as_array() {
        return Some(format!("defined {}", d.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")));
    }
    if let Some(s) = v["source"].as_str() {
        return Some(s.trim_end().into());
    }
    let list = |k: &str| v[k].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"));
    if let Some(s) = list("commands").or(list("definitions")).or(list("anf")) {
        return Some(s);
    }
    let ty = v["type"].as_str()?;
    let open = v["unsupported"].as_array().is_some_and(|a| !a.is_empty());
    Some(match &v["value"] {
        Value::Null if open => format!(": {ty}  (cannot be simulated)"),
        Value::Null => format!(": {ty}"),
        x => format!("{x} : {ty}"),
    })
}

fn json_of(s: &str) -> Res<Value> {
    serde_json::from_str(s).map_err(|e| Diagnostic::error("E103", format!("expected JSON: {e}")))
}

/// Converts JSON inputs to the types that the patch declares.
pub fn inputs(p: &Program, row: &Value) -> Res<BTreeMap<String, Lit>> {
    let mut out = BTreeMap::new();
    for (k, v) in row.as_object().into_iter().flatten() {
        let ty = p.bindings.iter().find_map(|b| match &b.rhs {
            crate::ir::Rhs::Input(n) if n == k => Some(&b.ty),
            _ => None,
        });
        let Some(ty) = ty else { return err("E201", format!("patch {} has no input `{k}`", p.patch)) };
        let scalar = match ty {
            Ty::Sig(t, ..) => t.as_ref(),
            t => t,
        };
        let lit = match (scalar, v) {
            (Ty::Bool, Value::Bool(b)) => Some(Lit::Bool(*b)),
            (Ty::Int, _) => v.as_i64().map(Lit::Int),
            (Ty::F64, _) => v.as_f64().map(Lit::F64),
            (Ty::Str, Value::String(s)) => Some(Lit::Str(s.as_str().into())),
            _ => v.as_f64().map(|x| Lit::F32(x as f32)),
        };
        out.insert(k.clone(), lit.ok_or_else(|| Diagnostic::error("E210", format!("input `{k}` does not fit {ty}")))?);
    }
    Ok(out)
}

fn key(f: &Syn) -> Res<String> {
    let (Some(h), Some(l)) = (f.head(), f.list()) else { return Err(f.error("E103", "expected a definition")) };
    let name = match (h.text.as_str(), l) {
        ("use", [_, _, _, alias]) => alias.sym(),
        (_, [_, n, ..]) => n.sym(),
        _ => None,
    };
    let name = name.ok_or_else(|| f.error("E103", "the definition has no name"))?;
    Ok(format!("{} {}", h.text, name.text))
}
