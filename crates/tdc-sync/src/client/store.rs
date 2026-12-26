//! Local state of one target on disk.
use super::Change;
use super::receipt::Written;
use crate::files::write_atomic;
use crate::journal::Journal;
use crate::sync::Base;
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

impl Store {
    pub fn open(dir: &Path) -> Res<Store> {
        std::fs::create_dir_all(dir).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", dir.display())))?;
        let journal = Journal::open(&dir.join("journal.jsonl"))?;
        Ok(Store { dir: dir.into(), journal, base: Store::read_base(dir)? })
    }

    pub fn read_base(dir: &Path) -> Res<Option<Base>> {
        let path = dir.join("base.json");
        match std::fs::read_to_string(&path) {
            Ok(t) => serde_json::from_str(&t).map(Some).map_err(|e| Diagnostic::error("E801", format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => err("E801", format!("{}: {e}", path.display())),
        }
    }

    /// The base for the next plan, if requests of this session stopped after the host had made operators for them. The receipts say which
    /// objects those are. The confirmed base itself does not move.
    pub fn resumed(&self, live: &Snapshot, t: &Target) -> Option<Base> {
        let mut b: Option<Base> = None;
        for (key, item) in &self.journal.items {
            let here = key.session == live.session && key.root == live.root && key.project == live.project;
            if !here || live.synthetic_identity || !live.complete || item.entry.phase != Phase::Partial {
                continue;
            }
            let Ok(c) = Change::deserialize(&item.pending) else { continue };
            let made = Written::read(&item.receipt).created(&c.plan);
            let from = b.as_ref().or(self.base.as_ref());
            b = Base::resume(from, (&c.author, &c.overrides), &c.plan.result, &made, live, t).or(b);
        }
        b
    }

    pub fn save_base(&mut self, b: Base) -> Res<()> {
        write_atomic(&self.dir.join("base.json"), &serde_json::to_vec_pretty(&b).expect("serializable"))?;
        self.base = Some(b);
        Ok(())
    }
}
