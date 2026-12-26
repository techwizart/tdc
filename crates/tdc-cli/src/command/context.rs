//! The project of a command with its program, an observation of its network and the decisions of the user.
use super::args::Common;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tdl::client::Store;
use tdl::compiler::Native;
use tdl::diag::{Diagnostic, Res};
use tdl::project::{Options, Project, read_file};
use tdl::snapshot::Snapshot;
use tdl::sync::{Choice, Decisions};

pub(super) struct Ctx {
    pub(super) p: Project,
    pub(super) patch: String,
}

impl Ctx {
    /// A project whose learned operators may come from an earlier TouchDesigner.
    pub(super) fn learning(c: &Common) -> Res<Ctx> {
        Ctx::open(c, None, true, true)
    }

    /// A project whose declarations are to be looked at, whether they are those of the lock file or not.
    pub(super) fn unlocked(c: &Common) -> Res<Ctx> {
        Ctx::open(c, None, false, true)
    }

    pub(super) fn new(c: &Common, file: Option<&Path>) -> Res<Ctx> {
        Ctx::open(c, file, false, false)
    }

    fn open(c: &Common, file: Option<&Path>, learning: bool, ignore_lock: bool) -> Res<Ctx> {
        let mut o = Options {
            dir: c.project.clone(),
            schemas: c.schemas.clone(),
            target: c.target.clone(),
            catalog: c.catalog.clone(),
            adapters: c.adapters.clone(),
            ignore_lock,
            learning,
        };
        // A file given from elsewhere belongs to the project around it.
        if o.dir.is_none()
            && let Some(f) = file.and_then(|f| f.canonicalize().ok())
        {
            o.dir = f.ancestors().skip(1).find(|d| d.join("tdl.toml").is_file()).map(Path::to_path_buf);
        }
        let mut p = Project::open(&o)?;
        if let Some(level) = c.opt_level {
            p.manifest.optimization.level = level;
        }
        let patch = c.patch.clone().unwrap_or_else(|| p.manifest.project.patch.clone());
        Ok(Ctx { p, patch })
    }

    /// The program as an ordinary build gives it.
    pub(super) fn native(&self, file: Option<&Path>) -> Res<Native> {
        let (name, text) = self.p.source(file)?;
        self.p.native_without_baseline(&name, &text, &self.patch)
    }

    /// The program for the confirmed network, with the decisions that a person made about it.
    pub(super) fn native_for_network(&self, file: Option<&Path>, decisions: &Decisions) -> Res<Native> {
        let (name, text) = self.p.source(file)?;
        self.p.native_for_network(&name, &text, &self.patch, decisions)
    }

    pub(super) fn layout(&self, n: &Native, file: Option<&Path>) -> Res<Option<tdl::layout::Layout>> {
        let (name, text) = self.p.source(file)?;
        Ok(tdl::layout::layout(n, &name, &text))
    }

    pub(super) fn live(&self, against: Option<&Path>, graph: Option<&tdl::graph::Graph>) -> Res<Snapshot> {
        Ok(self.observe(against, graph)?.0)
    }

    /// Observation, and what is known about the host that gave it.
    pub(super) fn observe(&self, against: Option<&Path>, graph: Option<&tdl::graph::Graph>) -> Res<(Snapshot, Option<tdl::client::Info>)> {
        let Some(path) = against else {
            let i = self.p.info();
            let mut client = self.p.connect()?;
            let s = client.snapshot(&self.p.manifest.project.id, &i.root, &self.p.target)?;
            return Ok((s, Some(client.info)));
        };
        let mut s = self.read_snapshot(path)?;
        if let Some(g) = graph.filter(|_| s.synthetic_identity) {
            tdl::tdxn::assume_identity(&mut s, g);
        }
        Ok((s, None))
    }

    pub(super) fn read_snapshot(&self, path: &Path) -> Res<Snapshot> {
        let text = read_file(path)?;
        let v = tdl::tdxn::parse(&text)?;
        if v["format"] == tdl::snapshot::FORMAT {
            return Snapshot::parse(&text);
        }
        // Tolerant on purpose: this describes an existing network. What is not understood is kept and reported.
        tdl::tdxn::read(&v, &self.patch, &self.p.target)
    }

    pub(super) fn decisions_path(&self) -> PathBuf {
        self.p.session_dir().join("decisions.json")
    }

    /// Decisions of this computer about conflicts, and those of the command line.
    pub(super) fn decisions(&self, extra: &[String]) -> Res<Decisions> {
        let path = self.decisions_path();
        let mut d: Decisions = if path.is_file() {
            serde_json::from_str(&read_file(&path)?).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", path.display())))?
        } else {
            Decisions::new()
        };
        for x in extra {
            let (a, c) = x.rsplit_once('=').ok_or_else(|| Diagnostic::error("E801", format!("{x:?} is not ADDRESS=CHOICE")))?;
            d.insert(a.into(), choice(c)?);
        }
        Ok(d)
    }
}

pub(super) fn choice(c: &str) -> Res<Choice> {
    serde_json::from_value(json!(c)).map_err(|_| Diagnostic::error("E801", format!("unknown choice {c:?}; use source, live or pin")))
}

pub(super) fn conflicts(m: Option<&tdl::sync::Merged>) -> Vec<Value> {
    m.into_iter()
        .flat_map(|m| &m.conflicts)
        .map(|c| {
            let mut v = serde_json::to_value(c).expect("serializable");
            v["address"] = json!(c.address());
            v
        })
        .collect()
}

/// Keeps the Git copy of the overrides equal to the confirmed base and drops used decisions.
pub(super) fn finish(x: &Ctx, s: &Store) -> Res<()> {
    if let Some(b) = &s.base
        && s.journal.open_requests().is_empty()
    {
        x.p.save_overrides(&b.overrides)?;
        let _ = std::fs::remove_file(x.decisions_path());
    }
    Ok(())
}
