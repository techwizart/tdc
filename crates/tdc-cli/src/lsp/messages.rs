//! Compiles what is open in the editor and shows what the compiler and TouchDesigner say about it.
use super::text::{range, uri_of};
use super::{Built, Server, live, tree};
use crate::compiler::Job;
use crate::diag::{Diagnostic, Res, Severity, Span};
use crate::expand::{Budget, Sources};
use crate::project::Roots;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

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

    fn data(&self, path: &str) -> Res<(String, String)> {
        self.roots.data(path)
    }
}

impl Server {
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
        let r = p.optimizer().and_then(|o| p.native_job(&job, &crate::optimizer::Options { skip_baseline: true, ..o }));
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

    pub(super) fn text_of(&self, path: &Path) -> String {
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
    pub(super) fn check(&mut self) {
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

    pub(super) fn show(&mut self) {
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
}
