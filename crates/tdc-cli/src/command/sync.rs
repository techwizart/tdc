//! The confirmed base and what differs from it: `tdl sync`, `status` and `recover`.
use super::args::Common;
use super::context::{Ctx, choice, conflicts, finish};
use super::output::Output;
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;
use tdl::client::{Store, phase_name};
use tdl::diag::{Diagnostic, Res, err};
use tdl::files::write_atomic;
use tdl::plan::Request;
use tdl::project::read_file;
use tdl::sync::{Base, Decisions};

#[derive(Subcommand)]
pub(super) enum SyncCmd {
    /// Show manual changes. Without --dry-run, record them as overrides after the next apply
    Pull(PullArgs),
    /// Store a decision for a conflict, or for something that was deleted by hand. The next plan uses it
    Resolve {
        /// ID#FIELD as the conflict names it, such as main/scale1#par.gain, or the ID alone for an operator that was deleted
        address: String,
        /// `source` takes the program, `live` keeps the network, `pin` keeps it and protects it from later changes of the program
        choice: String,
    },
    /// Protect the current value of a field from program changes
    Pin { id: String, field: String },
    /// Give a field back to the program. What a person set there goes with the next `send`
    Release { id: String, field: String },
    /// Move an override into the source literal it came from
    WriteBack { id: String, field: String },
    /// Carry the base over to a new host session after a person has checked the network
    Adopt {
        #[arg(long)]
        confirm_session: String,
        /// Accept that this operator was replaced within the session. Repeat for each one
        #[arg(long)]
        replaced: Vec<String>,
    },
}

#[derive(Args)]
pub(super) struct PullArgs {
    file: Option<PathBuf>,
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    against: Option<PathBuf>,
}

pub(super) fn sync(c: &Common, cmd: SyncCmd) -> Res<Output> {
    let file = if let SyncCmd::Pull(a) = &cmd { a.file.clone() } else { None };
    let x = Ctx::new(c, file.as_deref())?;
    let mut s = x.p.store()?;
    let base: Base = s.base.clone().ok_or_else(|| Diagnostic::error("E801", "there is no confirmed base; apply a plan first"))?;
    match cmd {
        SyncCmd::Pull(a) => pull(&x, &mut s, &base, &a),
        SyncCmd::Resolve { address, choice: ch } => resolve(&x, &address, &ch),
        SyncCmd::Pin { id, field } => pin(&x, &mut s, base, &id, &field),
        SyncCmd::Release { id, field } => release(&x, &mut s, base, &id, &field),
        SyncCmd::WriteBack { id, field } => write_back(&x, &mut s, base, &id, &field),
        SyncCmd::Adopt { confirm_session, replaced } => adopt(&x, &mut s, &base, &confirm_session, replaced),
    }
}

/// Changing overrides while a write is unresolved would mix two histories.
fn settled(s: &Store) -> Res<()> {
    if s.journal.open_requests().is_empty() { Ok(()) } else { err("E720", "a request has an unknown outcome; run `tdl recover` first") }
}

/// Prepares the change of one override. Returns the key of its field.
fn editable(x: &Ctx, s: &Store, base: &Base, field: &str) -> Res<String> {
    settled(s)?;
    x.p.overrides(Some(base))?;
    Ok(key(x, field))
}

fn key(x: &Ctx, f: &str) -> String {
    // `flags.bypass` is the switch as a program writes it.
    let switch = x.p.target.flags().iter().find(|k| f.strip_prefix("flags.") == Some(&k.name));
    match switch {
        Some(k) => format!("par.{}{}", tdl::graph::FLAG, k.attribute),
        None if f.starts_with('@') => format!("par.{f}"),
        None if f.contains('.') || ["name", "content", "inputs"].contains(&f) => f.to_string(),
        None => format!("par.{f}"),
    }
}

fn save(x: &Ctx, s: &mut Store, base: Base) -> Res<()> {
    s.save_base(base)?;
    finish(x, s)
}

fn pull(x: &Ctx, s: &mut Store, base: &Base, a: &PullArgs) -> Res<Output> {
    let decisions = x.decisions(&[])?;
    let n = x.native_for_network(a.file.as_deref(), &decisions)?;
    let live = x.live(a.against.as_deref())?;
    if base.lost(&live) {
        return err("E510", "nothing of the network is left, so there is no manual change to record; `tdl plan` creates all of it again");
    }
    let m = tdl::sync::merge(base, &n.graph, &live, &decisions, &x.p.target)?;
    let report = json!({"ok": m.conflicts.is_empty(), "overrides": m.overrides, "conflicts": conflicts(&m.conflicts), "deletes": m.deletes, "notes": m.notes, "dry_run": a.dry_run});
    if !m.conflicts.is_empty() {
        return Ok(Output::Failed(report, 3));
    }
    if a.dry_run {
        return Ok(Output::Json(report));
    }
    settled(s)?;
    // Accepting an observation changes no field on the host. The program side must be unchanged,
    // otherwise a plan and an apply are needed first.
    let none = BTreeSet::new();
    let p = tdl::plan::build(&Request { graph: &m.graph, live: &live, target: &x.p.target, deletes: &m.deletes, approvals: &none })?;
    if !p.operations.is_empty() {
        return err(
            "E510",
            "the program changed as well; run `tdl plan` and `tdl apply`, which record the overrides together with the change",
        );
    }
    let next = Base::confirm(&m.author, &m.overrides, &live, &x.p.target).learn(Some(base), &Default::default());
    x.p.overrides(Some(base))?;
    save(x, s, next)?;
    Ok(Output::Json(report))
}

fn resolve(x: &Ctx, address: &str, ch: &str) -> Res<Output> {
    let mut d = x.decisions(&[])?;
    d.insert(address.into(), choice(ch)?);
    write_atomic(&x.decisions_path(), serde_json::to_string_pretty(&d).expect("serializable").as_bytes())?;
    Ok(Output::Json(json!({"ok": true, "address": address, "choice": ch, "note": "used by the next plan"})))
}

fn pin(x: &Ctx, s: &mut Store, mut base: Base, id: &str, field: &str) -> Res<Output> {
    let k = editable(x, s, &base, field)?;
    let v = base.overrides.get(id, &k).map(|o| o.value.clone()).or_else(|| base.confirmed.get(id)?.get(&k).cloned());
    let v = v.ok_or_else(|| Diagnostic::error("E201", format!("{id}#{k} has no confirmed value to pin")))?;
    if v["mode"] == "opaque" || base.author.node(id).is_none_or(|n| !base.author.has_field(n, &k)) {
        return err("E510", format!("{id}#{k} is not controlled by the program, so there is nothing to pin"));
    }
    base.overrides.set(id, &k, v.clone(), true);
    save(x, s, base)?;
    Ok(Output::Json(json!({"ok": true, "pinned": format!("{id}#{k}"), "value": v})))
}

fn release(x: &Ctx, s: &mut Store, mut base: Base, id: &str, field: &str) -> Res<Output> {
    let k = editable(x, s, &base, field)?;
    if !base.overrides.release(id, &k) {
        return err("E201", format!("{id}#{k} has no override"));
    }
    save(x, s, base)?;
    Ok(Output::Json(json!({"ok": true, "released": format!("{id}#{k}"), "note": "the next plan restores the program value"})))
}

fn write_back(x: &Ctx, s: &mut Store, mut base: Base, id: &str, field: &str) -> Res<Output> {
    let k = editable(x, s, &base, field)?;
    let v = base.overrides.get(id, &k).map(|o| o.value.clone());
    let v = v.ok_or_else(|| Diagnostic::error("E201", format!("{id}#{k} has no override")))?;
    let (name, text) = x.p.source(None)?;
    let now = x.p.native_for_network(&name, &text, &x.patch, &x.decisions(&[])?)?;
    let place = |f: &str| if f == name { PathBuf::from(f) } else { x.p.dir.join(f) };
    // The value is about to live in the source alone. If its operator then disappears, the write is refused.
    let mut after = base.clone();
    after.overrides.release(id, &k);
    let e = tdl::writeback::write_back(
        &now,
        id,
        &k,
        &v,
        |f| read_file(&place(f)),
        |f, t| {
            let mut o = tdl::sync::optimizer_options(x.p.manifest.optimization.level, None, Some(&after), &Decisions::new());
            o.skip_baseline = true;
            if f == name {
                return x.p.native_job(&x.p.job(&name, t, &x.patch), &o);
            }
            let swap = Swap { inner: &x.p.roots, file: f, text: t };
            let mut job = x.p.job(&name, &text, &x.patch);
            job.sources = &swap;
            x.p.native_job(&job, &o)
        },
    )?;
    write_atomic(&place(&e.file), e.text.as_bytes())?;
    // The program now states the confirmed value itself.
    if let Some(n) = base.author.nodes.iter_mut().find(|n| n.id == id) {
        n.params.insert(k.trim_start_matches("par.").into(), tdl::graph::Driver::from_logical(&v));
    }
    base.overrides.release(id, &k);
    save(x, s, base)?;
    Ok(Output::Json(json!({"ok": true, "file": e.file, "before": e.before, "after": e.after})))
}

fn adopt(x: &Ctx, s: &mut Store, base: &Base, session: &str, replaced: Vec<String>) -> Res<Output> {
    settled(s)?;
    let live = x.live(None)?;
    if live.session != session {
        return err("E712", format!("the host session is {}, not {session}", live.session));
    }
    tdl::plan::compatible_host(&live.build, live.platform.as_deref(), &x.p.target)?;
    s.save_base(base.rebind(&live, &replaced.into_iter().collect())?)?;
    Ok(Output::Json(json!({"ok": true, "session": live.session, "note": "values changed in the meantime still show up as manual edits"})))
}

/// Module sources with one file replaced.
struct Swap<'a> {
    inner: &'a dyn tdl::expand::Sources,
    file: &'a str,
    text: &'a str,
}

impl tdl::expand::Sources for Swap<'_> {
    fn module(&self, name: &str) -> Option<(String, String)> {
        let (f, t) = self.inner.module(name)?;
        Some(if f == self.file { (f, self.text.to_string()) } else { (f, t) })
    }

    fn data(&self, path: &str) -> Res<(String, String)> {
        self.inner.data(path)
    }
}

pub(super) fn status(c: &Common) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let s = x.p.store()?;
    let requests: Vec<Value> = s
        .journal
        .items
        .iter()
        .map(|(k, i)| json!({"request_id": k.request_id, "session": k.session, "plan_hash": i.plan_hash, "phase": phase_name(i.entry.phase), "open": i.open(), "dismissed": i.dismissed}))
        .collect();
    let base = s
        .base
        .as_ref()
        .map(|b| json!({"session": b.session, "revision": b.revision, "operators": b.objects.len(), "overrides": b.overrides}));
    Ok(Output::Json(json!({"ok": true, "requests": requests, "base": base, "mutations": x.p.info().mutations})))
}

pub(super) fn recover(c: &Common, dismiss: Option<String>, reason: Option<String>) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let mut s = x.p.store()?;
    if let Some(id) = dismiss {
        let key = s.journal.open_requests().into_iter().find(|k| k.request_id == id);
        let key = key.ok_or_else(|| Diagnostic::error("E801", format!("no open request {id}")))?;
        let reason = reason.ok_or_else(|| Diagnostic::error("E801", "--dismiss needs --reason"))?;
        s.journal.dismiss(&key, &reason)?;
        return Ok(Output::Json(
            json!({"ok": true, "dismissed": id, "note": "the confirmed base is unchanged; plan again from a fresh snapshot"}),
        ));
    }
    if s.journal.open_requests().is_empty() {
        return Ok(Output::Json(json!({"ok": true, "requests": []})));
    }
    let r = tdl::client::recover(&mut x.p.connect()?, &mut s, &x.p.target)?;
    finish(&x, &s)?;
    let open = !s.journal.open_requests().is_empty() || r.iter().any(|r| r.phase == "partial");
    let v = json!({"ok": !open, "requests": r});
    Ok(if open { Output::Failed(v, 5) } else { Output::Json(v) })
}
