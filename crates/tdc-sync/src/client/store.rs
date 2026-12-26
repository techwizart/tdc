//! Local state of one target on disk.
use super::Change;
use super::receipt::Written;
use crate::files::write_atomic;
use crate::journal::Journal;
use crate::plan::Plan;
use crate::sync::{Base, Known};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tdc_backend::snapshot::Snapshot;
use tdc_ir::kernel::journal::Phase;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, err};

/// Local state of one target: the journal and the confirmed base.
pub struct Store {
    dir: PathBuf,
    pub journal: Journal,
    pub base: Option<Base>,
}

/// Whether the requests that stopped were building the network again, because nothing of the confirmed one was left. Then the base describes
/// operators that are gone, and new ones have their ids.
fn replaced<'a>(b: &Base, live: &Snapshot, mut stopped: impl Iterator<Item = &'a Plan>) -> bool {
    let is_there = |(id, k): (&String, &Known)| k.handle.is_some() && live.by_id(id).is_some_and(|o| o.handle == k.handle);
    // Such a plan found nothing that it could keep.
    let anew = stopped.any(|p| p.preconditions.is_empty());
    anew && !b.objects.is_empty() && !b.objects.iter().any(is_there)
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
            Ok(t) => Base::parse(&t).map(Some).map_err(|mut d| {
                d.message = format!("{}: {}", path.display(), d.message);
                d
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => err("E801", format!("{}: {e}", path.display())),
        }
    }

    /// The base for the next plan, if requests of this session stopped after the host had made operators for them. The receipts say which
    /// objects those are. The confirmed base itself does not move.
    ///
    /// If the network still has the revision with which one of them stopped, nobody has touched it since. Then that request knows best: its program and
    /// overrides hold for all these operators, also for those that an earlier one had made, and what stands there is no edit.
    pub fn resumed(&self, live: &Snapshot, t: &Target) -> Option<Base> {
        let mut stopped = vec![];
        for (key, item) in &self.journal.items {
            let here = key.session == live.session && key.root == live.root && key.project == live.project;
            if !here || live.synthetic_identity || !live.complete || item.entry.phase != Phase::Partial {
                continue;
            }
            let Ok(c) = Change::deserialize(&item.pending) else { continue };
            let written = Written::read(&item.receipt);
            let made = written.created(&c.plan);
            stopped.push((c, made, written.revision));
        }
        let now = live.revision();
        let last = stopped.iter().position(|s| s.2.as_ref() == Some(&now));
        if let Some(i) = last {
            stopped.swap(0, i);
            let there = |(id, h): &(&String, &String)| live.by_id(id).is_some_and(|o| o.handle.as_ref() == Some(*h));
            stopped[0].1 = stopped.iter().flat_map(|s| &s.1).filter(there).map(|(id, h)| (id.clone(), h.clone())).collect();
        }
        let base = self.base.as_ref().filter(|b| !replaced(b, live, stopped.iter().map(|s| &s.0.plan)));
        stopped.iter().enumerate().fold(None, |b: Option<Base>, (i, (c, made, _))| {
            let untouched = i == 0 && last.is_some();
            Base::resume(b.as_ref().or(base), (&c.author, &c.overrides), &c.plan.result, made, live, untouched, t).or(b)
        })
    }

    pub fn save_base(&mut self, b: Base) -> Res<()> {
        write_atomic(&self.dir.join("base.json"), &serde_json::to_vec_pretty(&b).expect("serializable"))?;
        self.base = Some(b);
        Ok(())
    }
}
