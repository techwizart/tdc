//! Durable request journal. Transitions are decided by the verified kernel; this file adds storage.
//! Each line carries its own checksum. A torn last line is dropped, any other damage is an error.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use tdc_ir::kernel::authz::Prior;
use tdc_ir::kernel::journal::{Entry, Event, Phase, start, step};
use tdc_schema::canon::{digest, sha256_hex};
use tdc_syntax::diag::{Diagnostic, Res, err};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Key {
    pub project: String,
    pub root: String,
    pub session: String,
    pub request_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Step {
    Prepare {
        plan_hash: String,
        pending: Value,
    },
    Send,
    AckAll {
        receipt: Value,
    },
    AckPartial {
        receipt: Value,
    },
    Refused {
        receipt: Value,
    },
    TransportLost {
        reason: String,
    },
    StatusApplied {
        receipt: Value,
    },
    StatusNotApplied,
    StatusUnavailable,
    ReadBack {
        matches: bool,
        observable: bool,
    },
    Restart,
    /// A person accepted that the outcome stays unknown. Neither the phase nor the base changes.
    Dismiss {
        reason: String,
    },
}

#[derive(Clone, Debug)]
pub struct Item {
    pub plan_hash: String,
    pub entry: Entry,
    /// What is needed to advance the base after a restart.
    pub pending: Value,
    pub receipt: Value,
    pub dismissed: bool,
}

impl Item {
    /// The outcome still needs a status query or a read-back.
    pub fn open(&self) -> bool {
        !self.dismissed && matches!(self.entry.phase, Phase::Sent | Phase::Unknown | Phase::Acknowledged)
    }

    /// Kernel view of an earlier request, with the hash interned by the caller.
    pub fn prior(&self, hash: u64, same: bool) -> Prior {
        match self.entry.phase {
            Phase::Prepared if same => Prior::None,
            Phase::Prepared | Phase::Sent | Phase::Unknown => Prior::Unresolved { hash },
            Phase::Acknowledged | Phase::Confirmed => Prior::Acknowledged { hash },
            Phase::Partial | Phase::NotApplied => Prior::Failed { hash },
        }
    }
}

pub struct Journal {
    file: File,
    pub items: BTreeMap<Key, Item>,
}

fn io(e: std::io::Error) -> Box<Diagnostic> {
    Diagnostic::error("E801", format!("journal: {e}"))
}

impl Journal {
    /// Opens the journal with an exclusive lock, so a second writer cannot run at the same time.
    pub fn open(path: &Path) -> Res<Journal> {
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).map_err(io)?;
        // A process that starts at this moment can hold a copy of the file for some milliseconds.
        let mut tries = 0;
        while file.try_lock().is_err() {
            if tries == 10 {
                return Err(Box::new(*Diagnostic::error("E801", format!("{} is used by another process", path.display()))));
            }
            tries += 1;
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut bytes = vec![];
        file.read_to_end(&mut bytes).map_err(io)?;
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        if whole < bytes.len() {
            file.set_len(whole as u64).map_err(io)?;
        }
        file.seek(std::io::SeekFrom::End(0)).map_err(io)?;
        let mut j = Journal { file, items: BTreeMap::new() };
        for (n, line) in bytes[..whole].split(|b| *b == b'\n').filter(|l| !l.is_empty()).enumerate() {
            let bad = |m: &str| Diagnostic::error("E801", format!("journal line {} is damaged: {m}", n + 1));
            let v: Value = serde_json::from_slice(line).map_err(|e| bad(&e.to_string()))?;
            if v["sum"].as_str() != Some(digest(&v["record"]).as_str()) {
                return Err(bad("checksum mismatch"));
            }
            let key: Key = serde_json::from_value(v["record"]["key"].clone()).map_err(|e| bad(&e.to_string()))?;
            let step: Step = serde_json::from_value(v["record"]["step"].clone()).map_err(|e| bad(&e.to_string()))?;
            j.replay(&key, step).map_err(|e| bad(&e.message))?;
        }
        // Whoever sent these requests is gone. Without a recorded reply the outcome is unknown.
        let sent: Vec<Key> = j.items.iter().filter(|(_, i)| i.entry.phase == Phase::Sent).map(|(k, _)| k.clone()).collect();
        for k in sent {
            j.record(&k, Step::Restart)?;
        }
        Ok(j)
    }

    fn replay(&mut self, key: &Key, s: Step) -> Res<()> {
        if let Step::Prepare { plan_hash, pending } = s {
            if self.items.contains_key(key) {
                return err("E711", format!("request {} was already recorded", key.request_id));
            }
            self.items.insert(key.clone(), Item { plan_hash, entry: start(), pending, receipt: Value::Null, dismissed: false });
            return Ok(());
        }
        let Some(item) = self.items.get_mut(key) else {
            return err("E801", format!("request {} has no preparation record", key.request_id));
        };
        let ev = match &s {
            Step::Dismiss { .. } if item.entry.phase == Phase::Unknown => {
                item.dismissed = true;
                return Ok(());
            }
            Step::Prepare { .. } | Step::Dismiss { .. } => return err("E720", "only a request with an unknown outcome can be dismissed"),
            Step::Send => Event::Send,
            Step::AckAll { .. } => Event::AckAll,
            Step::AckPartial { .. } => Event::AckPartial,
            Step::Refused { .. } => Event::Refused,
            Step::TransportLost { .. } => Event::TransportLost,
            Step::StatusApplied { .. } => Event::StatusApplied,
            Step::StatusNotApplied => Event::StatusNotApplied,
            Step::StatusUnavailable => Event::StatusUnavailable,
            Step::ReadBack { matches, observable } => Event::ReadBack { matches: *matches, observable: *observable },
            Step::Restart => Event::Restart,
        };
        item.entry = step(item.entry, ev)
            .ok_or_else(|| Diagnostic::error("E720", format!("{ev:?} is not allowed in phase {:?}", item.entry.phase)))?;
        if let Step::AckAll { receipt } | Step::AckPartial { receipt } | Step::Refused { receipt } | Step::StatusApplied { receipt } = s {
            item.receipt = receipt;
        }
        Ok(())
    }

    /// Validates, writes and syncs one step before the caller acts on it.
    fn record(&mut self, key: &Key, s: Step) -> Res<Phase> {
        let before = self.items.get(key).cloned();
        self.replay(key, s.clone())?;
        let record = json!({"key": key, "step": s});
        let mut line = serde_json::to_vec(&json!({"sum": digest(&record), "record": record})).expect("serializable");
        line.push(b'\n');
        if let Err(e) = self.file.write_all(&line).and_then(|()| self.file.sync_all()) {
            match before {
                Some(b) => self.items.insert(key.clone(), b),
                None => self.items.remove(key),
            };
            return Err(io(e));
        }
        Ok(self.items[key].entry.phase)
    }

    pub fn prepare(&mut self, key: &Key, plan_hash: &str, pending: Value) -> Res<Phase> {
        self.record(key, Step::Prepare { plan_hash: plan_hash.into(), pending })
    }
    pub fn send(&mut self, key: &Key) -> Res<Phase> {
        self.record(key, Step::Send)
    }
    pub fn ack(&mut self, key: &Key, all: bool, receipt: Value) -> Res<Phase> {
        self.record(key, if all { Step::AckAll { receipt } } else { Step::AckPartial { receipt } })
    }
    pub fn refused(&mut self, key: &Key, receipt: Value) -> Res<Phase> {
        self.record(key, Step::Refused { receipt })
    }
    pub fn lost(&mut self, key: &Key, reason: &str) -> Res<Phase> {
        self.record(key, Step::TransportLost { reason: reason.into() })
    }
    /// `Some(Some(receipt))` applied, `Some(None)` proven not applied, `None` unavailable.
    pub fn status(&mut self, key: &Key, answer: Option<Option<Value>>) -> Res<Phase> {
        self.record(
            key,
            match answer {
                Some(Some(receipt)) => Step::StatusApplied { receipt },
                Some(None) => Step::StatusNotApplied,
                None => Step::StatusUnavailable,
            },
        )
    }
    pub fn read_back(&mut self, key: &Key, matches: bool, observable: bool) -> Res<Phase> {
        self.record(key, Step::ReadBack { matches, observable })
    }
    pub fn dismiss(&mut self, key: &Key, reason: &str) -> Res<Phase> {
        self.record(key, Step::Dismiss { reason: reason.into() })
    }

    pub fn open_requests(&self) -> Vec<Key> {
        self.items.iter().filter(|(_, i)| i.open()).map(|(k, _)| k.clone()).collect()
    }
}

/// Makes a new name in a directory durable. Only Unix opens a directory like a file; elsewhere the file system does this on its own.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    if cfg!(unix) { File::open(dir)?.sync_all() } else { Ok(()) }
}

/// Replaces a file so that a crash leaves either the old or the new content.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Res<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let run = || -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(
            ".{}.{}.{}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id(),
            &sha256_hex(bytes)[..8]
        ));
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)?;
        sync_dir(dir)
    };
    run().map_err(|e| Diagnostic::error("E801", format!("cannot write {}: {e}", path.display())))
}

/// Creates several files that belong together. An existing file is never changed unless `replace` is set.
///
/// The last file marks a complete set, so list it last. If only some files exist with exactly the wanted
/// content, an interrupted run is completed. Any failure removes what this call created and restores what it
/// replaced. A name that appears between the check and the write counts as existing.
pub fn publish(files: &[(PathBuf, Vec<u8>)], replace: bool) -> Res<()> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let fail = |p: &Path, e: std::io::Error| Diagnostic::error("E801", format!("cannot write {}: {e}", p.display()));
    let taken = |p: &Path| {
        Diagnostic::error("E801", format!("{} already exists and is not overwritten", p.display()))
            .fix("choose another directory, or pass --replace to overwrite it", None)
    };
    let mut old = vec![];
    for (p, _) in files {
        old.push(match std::fs::read(p) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(fail(p, e)),
        });
    }
    if !replace {
        let complete = old.iter().all(Option::is_some);
        if let Some(i) = (0..files.len()).find(|i| old[*i].as_ref().is_some_and(|b| complete || *b != files[*i].1)) {
            return Err(taken(&files[i].0));
        }
    }
    // Everything is written under temporary names first, so a full disk stops before anything is visible.
    let mut staged: Vec<PathBuf> = vec![];
    let mut done: Vec<usize> = vec![];
    let mut run = || -> Res<()> {
        for (p, bytes) in files {
            let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
            std::fs::create_dir_all(dir).map_err(|e| fail(p, e))?;
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let tmp = dir.join(format!(".{}.{}.{n}.tmp", p.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
            staged.push(tmp.clone());
            let mut f = File::create(&tmp).map_err(|e| fail(p, e))?;
            f.write_all(bytes).and_then(|()| f.sync_all()).map_err(|e| fail(p, e))?;
        }
        for (i, (p, bytes)) in files.iter().enumerate() {
            if old[i].as_ref() == Some(bytes) {
                continue;
            }
            if replace && old[i].is_some() {
                std::fs::rename(&staged[i], p).map_err(|e| fail(p, e))?;
                done.push(i);
                continue;
            }
            // A hard link appears at once with full content and refuses an existing name.
            match std::fs::hard_link(&staged[i], p) {
                Ok(()) => done.push(i),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(taken(p)),
                // Some file systems have no hard links. Exclusive creation still never overwrites.
                Err(_) => {
                    let mut f = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(p)
                        .map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { taken(p) } else { fail(p, e) })?;
                    done.push(i);
                    f.write_all(bytes).and_then(|()| f.sync_all()).map_err(|e| fail(p, e))?;
                }
            }
        }
        for (p, _) in files {
            let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
            sync_dir(dir).map_err(|e| fail(p, e))?;
        }
        Ok(())
    };
    let result = run();
    if result.is_err() {
        for i in done.iter().rev() {
            let _ = match &old[*i] {
                Some(b) => write_atomic(&files[*i].0, b).ok(),
                None => std::fs::remove_file(&files[*i].0).ok(),
            };
        }
    }
    staged.iter().for_each(|t| drop(std::fs::remove_file(t)));
    result
}
