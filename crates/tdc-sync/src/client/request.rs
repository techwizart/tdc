//! The life of one request: sent at most once, confirmed by reading back, or recovered later.
use super::authorize::{authorize, deny_code, observe};
use super::{Approval, Change, Client, Sent, Status, Store};
use crate::journal::Key;
use crate::plan::{Operation, Plan};
use crate::sync::Base;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use tdc_backend::snapshot::Snapshot;
use tdc_ir::kernel::authz::{Outcome, Prior};
use tdc_ir::kernel::journal::Phase;
use tdc_schema::canon::Interner;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{CODES, Diagnostic, Res, err};

#[derive(Clone, Debug, Serialize)]
pub struct Receipt {
    pub request_id: String,
    pub plan_hash: String,
    pub outcome: String,
    pub operations: usize,
    /// True when an earlier receipt was returned and nothing was sent.
    pub replayed: bool,
    pub modeled: bool,
    pub host_receipt: Value,
    pub revision: Option<String>,
}

/// The change behind a journal entry.
fn pending(store: &Store, key: &Key) -> Res<Change> {
    Change::deserialize(&store.journal.items[key].pending).map_err(|e| Diagnostic::error("E801", format!("journal: {e}")))
}

/// Applies an approved plan at most once and confirms it by reading back.
pub fn apply(client: &mut Client, store: &mut Store, c: &Change, a: &Approval, t: &Target) -> Res<Receipt> {
    c.check()?;
    let p = &c.plan;
    let key = Key { project: p.project.clone(), root: p.root.clone(), session: p.session.clone(), request_id: a.request_id.clone() };
    let mut pool = Interner::default();
    let item = store.journal.items.get(&key).cloned();
    let prior = item.as_ref().map_or(Prior::None, |i| i.prior(pool.text(&i.plan_hash), i.plan_hash == c.plan_hash));
    let receipt = |outcome: &str, replayed: bool, host: Value, revision: Option<String>, modeled: bool| Receipt {
        request_id: key.request_id.clone(),
        plan_hash: c.plan_hash.clone(),
        outcome: outcome.into(),
        operations: if replayed { 0 } else { p.operations.len() },
        replayed,
        modeled,
        host_receipt: host,
        revision,
    };
    if prior == Prior::None
        && let Some(k) = store.journal.open_requests().into_iter().find(|k| k.project == key.project && k.root == key.root)
    {
        return err("E720", format!("request {} still has an unknown outcome; run `tdl recover` first", k.request_id));
    }
    match authorize(client, prior, c, a, t, &mut pool)? {
        Outcome::Replay => {
            let i = item.expect("a replay has a journal entry");
            return Ok(receipt(phase_name(i.entry.phase), true, i.receipt, None, client.info.modeled));
        }
        Outcome::ReusedId => return err("E711", format!("request id {} was used for a different plan", key.request_id)),
        Outcome::ResolveFirst => {
            return err(
                "E720",
                format!(
                    "request {} already ended without a confirmed result; query its status and take a new snapshot before planning again",
                    key.request_id
                ),
            );
        }
        Outcome::Denied(d) => {
            let (code, m) = deny_code(d);
            return err(code, m);
        }
        Outcome::Fresh => {}
    }
    if item.is_none() {
        store.journal.prepare(&key, &c.plan_hash, serde_json::to_value(c).expect("serializable"))?;
    }
    send(client, store, &key, c)?;
    let revision = confirm(client, store, &key, t)?;
    let host = store.journal.items[&key].receipt.clone();
    Ok(receipt("confirmed", false, host, Some(revision), client.info.modeled))
}

/// The one attempt to write. The journal knows of it before the host does, and learns every way in which it can end.
fn send(client: &mut Client, store: &mut Store, key: &Key, c: &Change) -> Res<()> {
    store.journal.send(key)?;
    match client.apply(key, &c.plan, &c.plan_hash) {
        Sent::All(v) => store.journal.ack(key, true, v).map(drop),
        Sent::Partial(v) => {
            let why = v["message"].as_str().map_or(String::new(), |m| format!(" ({m})"));
            store.journal.ack(key, false, v)?;
            err(
                "E721",
                format!("the host applied only a part of the plan{why}; the confirmed base is unchanged. The next plan goes on from there"),
            )
        }
        Sent::Refused(v) => {
            let code = v["code"].as_str().filter(|c| CODES.iter().any(|k| k.0 == *c)).unwrap_or("E710").to_string();
            let m = format!("the host refused before writing: {}", v["message"].as_str().unwrap_or("no reason given"));
            store.journal.refused(key, v)?;
            err(&code, m)
        }
        Sent::Lost(m) => {
            store.journal.lost(key, &m)?;
            err(
                "E720",
                format!(
                    "no usable answer after sending: {m}. The write may have happened. Run `tdl recover`; it asks for the status and reads the network"
                ),
            )
        }
    }
}

pub fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Prepared => "prepared",
        Phase::Sent => "sent",
        Phase::Acknowledged => "acknowledged",
        Phase::Unknown => "unknown",
        Phase::Partial => "partial",
        Phase::Confirmed => "confirmed",
        Phase::NotApplied => "not_applied",
    }
}

/// A new operator has no earlier identity. Only the receipt of the host can say which object it made.
fn created(p: &Plan, receipt: &Value, live: &Snapshot, modeled: bool) -> Vec<String> {
    let results = [&receipt["results"], &receipt["receipt"]["results"]].into_iter().find(|r| r.is_array()).unwrap_or(&Value::Null);
    let mut bad = vec![];
    let replaced = p.replaced();
    for (i, op) in p.operations.iter().enumerate() {
        let id = match op {
            Operation::CreateNode { id, .. } => id,
            Operation::SetParam { id, field, .. } if field == tdc_ir::graph::TOX && replaced.contains(id) => id,
            _ => continue,
        };
        let now = live.by_id(id).and_then(|o| o.handle.as_deref());
        match results[i]["handle"].as_str() {
            Some(h) if Some(h) == now => {}
            Some(_) => bad.push(format!("{id} is not the object that the host created")),
            None if modeled => {}
            None => bad.push(format!("the host gave no evidence that it created {id}")),
        }
    }
    bad
}

/// Reads back, compares with the promise and only then replaces the base.
fn confirm(client: &mut Client, store: &mut Store, key: &Key, t: &Target) -> Res<String> {
    let item = store.journal.items[key].clone();
    let c = pending(store, key)?;
    // Fails before the journal changes, so an incompatible catalog leaves the request open.
    let live = observe(client, &c.plan, t)?;
    let mut bad = c.plan.verify(&live, t);
    if live.session != key.session {
        bad.push("the host session changed".into());
    }
    if !live.complete {
        bad.push("the snapshot is partial".into());
    }
    bad.extend(created(&c.plan, &item.receipt, &live, client.info.modeled));
    let revision = live.revision();
    let ok = bad.is_empty();
    if ok {
        // Written first: a crash in between leaves an acknowledged request that can be confirmed again.
        let known = matches!(item.entry.phase, Phase::Acknowledged) || c.plan.pulses.is_empty();
        if known {
            let b = Base::confirm(&c.author, &c.overrides, &live, t).learn(store.base.as_ref(), &c.plan.created());
            store.save_base(b)?;
        }
    }
    let phase = store.journal.read_back(key, ok, c.plan.pulses.is_empty())?;
    match phase {
        Phase::Confirmed => Ok(revision),
        Phase::Partial => err("E721", format!("read-back differs from the plan, the confirmed base is unchanged: {}", bad.join("; "))),
        _ => err("E720", format!("the outcome of {} stays unknown: {}", key.request_id, bad.join("; "))),
    }
}

/// Records a plan without operations: nothing is sent, but the program and the overrides may have changed.
pub fn settle(client: &mut Client, store: &mut Store, c: &Change, t: &Target) -> Res<()> {
    c.check()?;
    let p = &c.plan;
    if !p.operations.is_empty() || p.synthetic_identity {
        return err("E801", "only an empty plan made from a host snapshot can be recorded");
    }
    if !store.journal.open_requests().is_empty() {
        return err("E720", "a request has an unknown outcome; run `tdl recover` first");
    }
    let live = observe(client, p, t)?;
    if live.session != p.session {
        return err("E712", "the host session changed after planning");
    }
    if !live.complete || live.revision() != p.base_revision || !p.verify(&live, t).is_empty() {
        return err("E710", "the network changed after planning");
    }
    let b = Base::confirm(&c.author, &c.overrides, &live, t).learn(store.base.as_ref(), &BTreeSet::new());
    store.save_base(b)
}

#[derive(Clone, Debug, Serialize)]
pub struct Recovered {
    pub request_id: String,
    pub plan_hash: String,
    pub phase: String,
    pub status: String,
    pub problem: Option<Box<Diagnostic>>,
}

/// Resolves requests without a confirmed result. Sends no writes.
pub fn recover(client: &mut Client, store: &mut Store, t: &Target) -> Res<Vec<Recovered>> {
    let mut out = vec![];
    for key in store.journal.open_requests() {
        let (status, problem) = resolve(client, store, &key, t)?;
        let item = &store.journal.items[&key];
        out.push(Recovered {
            request_id: key.request_id.clone(),
            plan_hash: item.plan_hash.clone(),
            phase: phase_name(item.entry.phase).into(),
            status: status.into(),
            problem,
        });
    }
    Ok(out)
}

/// What the host said about one open request, and what still keeps it from being confirmed.
fn resolve(client: &mut Client, store: &mut Store, key: &Key, t: &Target) -> Res<(&'static str, Option<Box<Diagnostic>>)> {
    // A host or catalog that does not belong to the request says nothing about it.
    if let Err(problem) = pending(store, key).and_then(|c| c.plan.compatible(t)).and_then(|()| client.compatible(t)) {
        return Ok(("not asked", Some(problem)));
    }
    let mut status = "not needed";
    if store.journal.items[key].entry.phase == Phase::Unknown {
        let hash = store.journal.items[key].plan_hash.clone();
        let (said, seen) = match client.status(key, &hash) {
            Status::Applied(v) => ("applied", Some(Some(v))),
            Status::NotApplied => ("not_applied", Some(None)),
            Status::Unavailable => ("unavailable", None),
        };
        store.journal.status(key, seen)?;
        status = said;
    }
    let problem = match store.journal.items[key].entry.phase {
        Phase::Acknowledged | Phase::Unknown => confirm(client, store, key, t).err(),
        _ => None,
    };
    Ok((status, problem))
}
