//! Durable request journal. Transitions are decided by the verified kernel; this file adds storage.
//! Each line carries its own checksum. A torn last line is dropped, any other damage is an error.
//!
//! A request that ended keeps one line without its plan and program: nothing leads out of these phases, so nobody asks for them again. `open` makes the
//! journal smaller, also an old one, by replacing the whole file.
/// They were part of this module once.
pub use crate::files::{publish, write_atomic};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use tdc_ir::kernel::authz::Prior;
use tdc_ir::kernel::journal::{Entry, Event, Phase, start, step};
use tdc_schema::canon::digest;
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
    /// All that is left of a request that ended, in place of its other lines.
    Settled {
        plan_hash: String,
        phase: End,
        receipt: Value,
    },
    /// A person accepted that the outcome stays unknown. Neither the phase nor the base changes.
    Dismiss {
        reason: String,
    },
}

/// The phases that a request never leaves and in which nothing needs its plan. A partial one is not among them: the next plan goes on from it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum End {
    Confirmed,
    NotApplied,
}

impl End {
    /// A way to this phase through the verified state machine, which alone makes entries.
    fn entry(self) -> Option<Entry> {
        let way: &[Event] = match self {
            End::Confirmed => &[Event::Send, Event::AckAll, Event::ReadBack { matches: true, observable: true }],
            End::NotApplied => &[Event::Send, Event::Refused],
        };
        way.iter().try_fold(start(), |e, ev| step(e, *ev))
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub plan_hash: String,
    pub entry: Entry,
    /// What is needed to advance the base after a restart. Null for a request that ended before the journal was opened.
    pub pending: Value,
    pub receipt: Value,
    pub dismissed: bool,
}

impl Item {
    fn end(&self) -> Option<End> {
        match self.entry.phase {
            Phase::Confirmed => Some(End::Confirmed),
            Phase::NotApplied => Some(End::NotApplied),
            _ => None,
        }
    }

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
    /// Held as long as the journal. A file of its own, because the journal itself is replaced and a lock stays with the file that it was taken on.
    _lock: File,
    file: File,
    pub items: BTreeMap<Key, Item>,
}

fn io(e: std::io::Error) -> Box<Diagnostic> {
    Diagnostic::error("E801", format!("journal: {e}"))
}

/// Opens a file and takes its exclusive lock.
fn locked(path: &Path, journal: &Path) -> Res<File> {
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).map_err(io)?;
    // A process that starts at this moment can hold a copy of the file for some milliseconds.
    let mut tries = 0;
    while file.try_lock().is_err() {
        if tries == 10 {
            return Err(Box::new(*Diagnostic::error("E801", format!("{} is used by another process", journal.display()))));
        }
        tries += 1;
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Ok(file)
}

fn line(key: &Key, s: &Step) -> Vec<u8> {
    let record = json!({"key": key, "step": s});
    let mut line = serde_json::to_vec(&json!({"sum": digest(&record), "record": record})).expect("serializable");
    line.push(b'\n');
    line
}

/// The lock beside a journal.
fn lock_of(path: &Path) -> PathBuf {
    path.with_extension("lock")
}

/// One step as the state machine allows it, in memory only.
fn replay(items: &mut BTreeMap<Key, Item>, key: &Key, s: Step) -> Res<()> {
    let first = match &s {
        Step::Prepare { plan_hash, pending } => Some((plan_hash, Some(start()), pending.clone(), Value::Null)),
        Step::Settled { plan_hash, phase, receipt } => Some((plan_hash, phase.entry(), Value::Null, receipt.clone())),
        _ => None,
    };
    if let Some((plan_hash, entry, pending, receipt)) = first {
        if items.contains_key(key) {
            return err("E711", format!("request {} was already recorded", key.request_id));
        }
        let entry = entry.ok_or_else(|| Diagnostic::error("E720", "no request ends like this"))?;
        items.insert(key.clone(), Item { plan_hash: plan_hash.clone(), entry, pending, receipt, dismissed: false });
        return Ok(());
    }
    let Some(item) = items.get_mut(key) else {
        return err("E801", format!("request {} has no preparation record", key.request_id));
    };
    let ev = match &s {
        Step::Dismiss { .. } if item.entry.phase == Phase::Unknown => {
            item.dismissed = true;
            return Ok(());
        }
        Step::Prepare { .. } | Step::Settled { .. } | Step::Dismiss { .. } => {
            return err("E720", "only a request with an unknown outcome can be dismissed");
        }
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
    item.entry =
        step(item.entry, ev).ok_or_else(|| Diagnostic::error("E720", format!("{ev:?} is not allowed in phase {:?}", item.entry.phase)))?;
    if let Step::AckAll { receipt } | Step::AckPartial { receipt } | Step::Refused { receipt } | Step::StatusApplied { receipt } = s {
        item.receipt = receipt;
    }
    Ok(())
}

impl Journal {
    /// Opens the journal with an exclusive lock, so a second writer cannot run at the same time.
    pub fn open(path: &Path) -> Res<Journal> {
        let lock = locked(&lock_of(path), path)?;
        let (mut file, mut items, smaller) = Journal::load(path)?;
        if let Some(bytes) = smaller {
            // Windows replaces only a file that nobody has open. The lock keeps everybody else away meanwhile.
            drop(file);
            // Without space, for example, the old journal stays and is as good. What counts is what stands there now.
            let _ = write_atomic(path, &bytes);
            (file, items, _) = Journal::load(path)?;
        }
        let mut j = Journal { _lock: lock, file, items };
        // Whoever sent these requests is gone. Without a recorded reply the outcome is unknown.
        let sent: Vec<Key> = j.items.iter().filter(|(_, i)| i.entry.phase == Phase::Sent).map(|(k, _)| k.clone()).collect();
        for k in sent {
            j.record(&k, Step::Restart)?;
        }
        Ok(j)
    }

    /// Reads the file, and says what it should hold instead if requests that ended still have all their lines. Every other line stays as it is.
    #[allow(clippy::type_complexity)]
    fn load(path: &Path) -> Res<(File, BTreeMap<Key, Item>, Option<Vec<u8>>)> {
        // An older program knows only this lock.
        let mut file = locked(path, path)?;
        let mut bytes = vec![];
        file.read_to_end(&mut bytes).map_err(io)?;
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        if whole < bytes.len() {
            file.set_len(whole as u64).map_err(io)?;
        }
        file.seek(std::io::SeekFrom::End(0)).map_err(io)?;
        let (mut items, mut lines, mut long) = (BTreeMap::new(), vec![], false);
        for (n, text) in bytes[..whole].split_inclusive(|b| *b == b'\n').filter(|l| l.len() > 1).enumerate() {
            let bad = |m: &str| Diagnostic::error("E801", format!("journal line {} is damaged: {m}", n + 1));
            let v: Value = serde_json::from_slice(text).map_err(|e| bad(&e.to_string()))?;
            if v["sum"].as_str() != Some(digest(&v["record"]).as_str()) {
                return Err(bad("checksum mismatch"));
            }
            let key: Key = Key::deserialize(&v["record"]["key"]).map_err(|e| bad(&e.to_string()))?;
            let step: Step = Step::deserialize(&v["record"]["step"]).map_err(|e| bad(&e.to_string()))?;
            let first = matches!(step, Step::Prepare { .. } | Step::Settled { .. });
            let short = matches!(step, Step::Settled { .. });
            replay(&mut items, &key, step).map_err(|e| bad(&e.message))?;
            lines.push((key, text, first, short));
        }
        let mut smaller = vec![];
        for (key, text, first, short) in lines {
            match items[&key].end() {
                Some(phase) if !short => {
                    long = true;
                    if first {
                        let i = &items[&key];
                        smaller.extend(line(&key, &Step::Settled { plan_hash: i.plan_hash.clone(), phase, receipt: i.receipt.clone() }));
                    }
                }
                _ => smaller.extend(text),
            }
        }
        Ok((file, items, long.then_some(smaller)))
    }

    /// Validates, writes and syncs one step before the caller acts on it.
    fn record(&mut self, key: &Key, s: Step) -> Res<Phase> {
        let before = self.items.get(key).cloned();
        replay(&mut self.items, key, s.clone())?;
        if let Err(e) = self.file.write_all(&line(key, &s)).and_then(|()| self.file.sync_all()) {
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
