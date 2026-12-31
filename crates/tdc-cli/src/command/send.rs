//! Commands that write to the host: `tdl apply`, `tdl layout`, and `tdl send`, which does all steps from the program to the host.
use super::args::Common;
use super::context::{Ctx, finish};
use super::output::{Output, exit_code, pretty};
use super::plan::{PlanArgs, Planned, plan_in};
use clap::Args;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use tdl::client::{Approval, Change, Client, Store};
use tdl::diag::{Diagnostic, Res, err};
use tdl::files::write_atomic;
use tdl::layout::{Docked, Places};
use tdl::lower::{Assets, Dir};
use tdl::networks::Network;
use tdl::plan::Plan;
use tdl::project::{read_file, request_id};
use tdl::sync::Conflict;

#[derive(Args)]
pub(super) struct ApplyArgs {
    change: PathBuf,
    /// Revision that was reviewed
    #[arg(long)]
    expect_revision: String,
    /// Plan hash that was reviewed. Default: the hash in the file
    #[arg(long)]
    expect_plan: Option<String>,
    /// Repeat an earlier request instead of making a new one
    #[arg(long)]
    request_id: Option<String>,
}

pub(super) fn apply(c: &Common, args: ApplyArgs) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let ch = Change::parse(&read_file(&args.change)?)?;
    let mut store = x.p.store()?;
    x.p.overrides(store.base.as_ref())?;
    let i = x.p.info();
    let named = args.request_id.is_some();
    let a = Approval {
        plan_hash: args.expect_plan.unwrap_or_else(|| ch.plan_hash.clone()),
        revision: Some(args.expect_revision),
        mutations: i.mutations,
        root: i.root.clone(),
        policy: x.p.manifest.policy.level.name().into(),
        request_id: args.request_id.unwrap_or_else(request_id),
    };
    if a.revision.as_ref() != Some(&ch.plan.base_revision) || a.plan_hash != ch.plan_hash {
        return err("E710", "the reviewed revision or hash does not belong to this change file");
    }
    if ch.plan.operations.is_empty() {
        tdl::client::settle(&mut x.p.connect()?, &mut store, &ch, &x.p.target)?;
        finish(&x, &store)?;
        return Ok(Output::Json(json!({"ok": true, "outcome": "nothing to do", "operations": 0})));
    }
    // Whoever gave the number knows it. `send` keeps it in the journal, where `recover` finds it.
    if !named {
        eprintln!("request {}", a.request_id);
    }
    let mut client = x.p.connect()?;
    // Before the request, and only for a plan that was approved: a file that is too large or missing leaves no open request.
    ch.plan.require_approvals()?;
    give_files(&x, &mut client, &ch.plan)?;
    let r = tdl::client::apply(&mut client, &mut store, &ch, &a, &x.p.target)?;
    finish(&x, &store)?;
    Ok(Output::Json(json!({"ok": true, "receipt": r})))
}

/// Gives the host the files that a plan loads. The host keeps them until the plan itself comes and does not run them before.
fn give_files(x: &Ctx, client: &mut Client, p: &Plan) -> Res<()> {
    let (dir, loads) = (Dir(x.p.dir.clone()), p.loads());
    let limit = |k: &str| client.info.bridge["limits"][k].as_u64().unwrap_or(u64::MAX);
    let (most, bytes, mut sum) = (limit("files"), limit("files_bytes"), 0);
    if loads.len() as u64 > most {
        return err(
            "E702",
            format!("the change loads {} files, the bridge takes at most {most} at once; send a smaller part first", loads.len()),
        );
    }
    for (path, _) in &loads {
        sum += dir.bytes(path)?.map_or(0, |d| d.len() as u64);
    }
    if sum > bytes {
        return err(
            "E702",
            format!(
                "the files of this change have {} MB, the bridge takes at most {} MB at once; send a smaller part first",
                sum >> 20,
                bytes >> 20
            ),
        );
    }
    for (path, sha) in &loads {
        let data = dir.bytes(path)?;
        let data = data.ok_or_else(|| Diagnostic::error("E104", format!("{path:?} does not exist, and TouchDesigner needs it now")))?;
        if tdl::canon::sha256_hex(&data) != *sha {
            return Err(Diagnostic::error("E401", format!("{path:?} changed after its interface was learned"))
                .fix(format!("run `tdl schema learn {path}`, then send again"), None));
        }
        client.asset(path, &data)?;
    }
    Ok(())
}

/// Places of the operators of the program in the network, and what is docked at them.
fn seen(client: &mut Client, root: &str, names: &BTreeMap<&str, &str>) -> Res<(Places, Docked)> {
    let (mut places, mut docked) = (Places::new(), Docked::new());
    let homes: BTreeSet<&str> = names.keys().filter_map(|n| Some(n.rsplit_once('/')?.0)).filter(|h| names.contains_key(h)).collect();
    let paths: Vec<String> = std::iter::once(root.to_string()).chain(homes.iter().map(|h| format!("{root}/{h}"))).collect();
    for v in client.networks(&paths)? {
        let net: Network = serde_json::from_value(v).map_err(|e| Diagnostic::error("E701", format!("unusable network: {e}")))?;
        let own = net.path.strip_prefix(root).unwrap_or_default().trim_start_matches('/');
        let id = |name: &str| names.get(if own.is_empty() { name.to_string() } else { format!("{own}/{name}") }.as_str()).copied();
        let area: BTreeMap<&str, [i64; 4]> = net.operators.iter().map(|o| (o.name.as_str(), o.area)).collect();
        for o in &net.operators {
            let [x, y, wide, high] = o.area;
            if let Some(id) = id(&o.name) {
                places.insert(id.into(), [x, y]);
            } else if let Some((host, at)) = o.dock.as_deref().and_then(|d| Some((id(d)?, area.get(d)?))) {
                docked.entry(host.into()).or_default().push([x - at[0], at[1] + at[3] - y - high, wide, high]);
            }
        }
    }
    Ok((places, docked))
}

/// Sorts the network and writes the notes. With `keep` a network in which a person moved something stays as it is, but for new operators.
pub(super) fn layout(c: &Common, dry_run: bool, keep: bool) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let n = x.native_for_network(None, &x.decisions(&[])?)?;
    if dry_run {
        return Ok(Output::Json(json!({"ok": true, "layout": tdl::layout::layout(&n, &Docked::new())})));
    }
    let i = x.p.info();
    if !i.mutations {
        return err("E703", "writes are disabled for this target; set `mutations = true`");
    }
    let project = &x.p.manifest.project.id;
    let mut client = x.p.connect()?;
    client.compatible(&x.p.target)?;
    let live = client.snapshot(project, &i.root, &x.p.target)?;
    // Where everything was put last, in a file of this computer.
    let file = x.p.session_dir().join("layout.json");
    let last: Places = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let names: BTreeMap<&str, &str> =
        n.graph.nodes.iter().filter_map(|n| Some((live.by_id(&n.id)?.name.as_str(), n.id.as_str()))).collect();
    let (places, docked) = if client.arranges() { seen(&mut client, &i.root, &names)? } else { Default::default() };
    let mut l = tdl::layout::layout(&n, &docked);
    let mut put = if keep { l.keep(&n, &places, &last) } else { l.positions.clone() };
    let at: BTreeMap<&str, [i64; 2]> = l.positions.iter().filter_map(|(id, p)| Some((live.by_id(id)?.name.as_str(), *p))).collect();
    if at.is_empty() {
        return err("E801", "nothing of this program is in the network yet; apply it first");
    }
    // A component that somebody deleted shows no notes, and one with a new name shows them under that.
    let homes: BTreeMap<&str, &str> =
        n.graph.nodes.iter().filter_map(|n| Some((n.name.as_str(), live.by_id(&n.id)?.name.as_str()))).collect();
    l.notes.retain_mut(|note| match homes.get(note.home.as_str()) {
        Some(name) => {
            note.home = name.to_string();
            true
        }
        None => note.home.is_empty(),
    });
    let v = client.layout(project, &i.root, json!(at), json!(l.notes))?;
    put.retain(|id, _| live.by_id(id).is_some());
    write_atomic(&file, pretty(&put).as_bytes())?;
    Ok(Output::Json(json!({"ok": true, "moved": v["moved"], "notes": v["notes"], "not_there": l.positions.len() - at.len()})))
}

/// Presses one pulse that the program declares. Never a part of a plan, because a plan may be sent again.
pub(super) fn pulse(c: &Common, operator: &str, param: &str, earlier: Option<String>) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let i = x.p.info();
    if !i.mutations {
        return err("E703", "writes are disabled for this target; set `mutations = true`");
    }
    let g = x.native_for_network(None, &x.decisions(&[])?)?.graph;
    let named = |id: &str| id == operator || g.node(id).is_some_and(|n| n.name == operator);
    let Some((id, param)) = g.pulses.iter().find(|p| named(&p.0) && p.1 == param) else {
        let all: Vec<String> = g.pulses.iter().map(|(id, k)| format!("{id} {k}")).collect();
        let known = if all.is_empty() { "it declares none".into() } else { format!("it declares: {}", all.join(", ")) };
        let d = Diagnostic::error("E201", format!("the program declares no pulse {operator} {param}; {known}"));
        return Err(d.fix(format!("write `:{param} (pulse)` at the operator"), None));
    };
    let mut client = x.p.connect()?;
    client.compatible(&x.p.target)?;
    let live = client.snapshot(&x.p.manifest.project.id, &i.root, &x.p.target)?;
    let at = live.by_id(id).ok_or_else(|| Diagnostic::error("E201", format!("{id} is not in TouchDesigner yet; run `tdl send` first")))?;
    let request = earlier.unwrap_or_else(request_id);
    let r = client.pulse(&x.p.manifest.project.id, &i.root, &request, at, param).map_err(|d| {
        d.fix(
            format!(
                "whether it was pressed is not certain; `tdl pulse {id} {param} --request-id {request}` asks again and never presses twice"
            ),
            None,
        )
    })?;
    Ok(Output::Json(
        json!({"ok": true, "operator": id, "param": param, "request_id": request, "pressed": r["repeated"] != json!(true), "outcome": r["outcome"]}),
    ))
}

/// The usual way from an edited program to the host. Every step is the command of the same name.
pub(super) fn send(c: &Common, approve: Vec<String>, adopt: Vec<String>, dry_run: bool) -> Res<Output> {
    let x = Ctx::new(c, None)?;
    let dir = x.p.session_dir();
    std::fs::create_dir_all(&dir).map_err(|e| Diagnostic::error("E801", format!("cannot write to {}: {e}", dir.display())))?;
    let change = dir.join("send.json");
    let _ = std::fs::remove_file(&change);
    let (planned, report) = match plan_in(&x, PlanArgs { out: Some(change.clone()), approve, adopt: adopt.clone(), ..Default::default() })?
    {
        Planned::Ready { change, report, .. } => (change, report),
        Planned::Conflicts(all) => {
            let next = after_conflicts(c, &all)?;
            let mut o = Planned::Conflicts(all).output();
            if let Output::Failed(v, _) = &mut o {
                (v["sent"], v["next"]) = (json!(false), json!(next));
            }
            return Ok(o);
        }
    };
    let p = &planned.plan;
    let changes = p.changes();
    let mut v = json!({"ok": true, "sent": false, "changes": changes, "notes": report["notes"], "approved_by_project": report["approved_by_project"]});
    if !p.pulses.is_empty() {
        v["pulses"] = json!(p.pulses.iter().map(|(id, k)| format!("not pressed: tdl pulse {id} {k}")).collect::<Vec<_>>());
    }
    let missing = p.missing_approvals();
    if !missing.is_empty() {
        v["ok"] = json!(false);
        v["approvals_missing"] = json!(missing);
        let all: Vec<String> = missing.iter().map(|a| format!("--approve '{a}'")).collect();
        v["next"] = json!(format!(
            "nothing was sent. `state:` starts an operator again, `delete:` removes something, `reset:` puts a control back to its start value, `adopt:` takes over what was made by hand, `load:` lets the code in a .tox file run in TouchDesigner: tdl send {}",
            adopt.iter().map(|n| format!("--adopt '{n}'")).chain(all).collect::<Vec<_>>().join(" ")
        ));
        return Ok(Output::Failed(v, exit_code("E730")));
    }
    if dry_run {
        return Ok(Output::Json(v));
    }
    let (expect_revision, expect_plan) = (p.base_revision.clone(), Some(planned.plan_hash.clone()));
    let args = ApplyArgs { change, expect_revision, expect_plan, request_id: Some(request_id()) };
    match apply(c, args).map_err(|d| if d.code == "E721" { after_partial(c, d) } else { d })? {
        Output::Json(r) => v["outcome"] = r.get("outcome").or(r["receipt"].get("outcome")).cloned().unwrap_or(json!("applied")),
        o => return Ok(o),
    }
    v["sent"] = json!(!p.operations.is_empty());
    // Whoever takes over a network that people arranged does not want it sorted.
    if ["create", "delete", "rename", "wire"].iter().any(|k| changes[k] != 0)
        && !changes.contains_key("adopt")
        && let Output::Json(l) = layout(c, false, true)?
    {
        v["layout"] = json!({"moved": l["moved"], "notes": l["notes"]});
    }
    Ok(Output::Json(v))
}

/// What to do when a plan stopped at conflicts.
fn after_conflicts(c: &Common, conflicts: &[Conflict]) -> Res<String> {
    if let Some(say) = replaced_by_hand(c, conflicts)? {
        return Ok(say);
    }
    let other: Vec<String> =
        conflicts.iter().filter(|c| c.choices.is_empty() && c.field.as_deref() != Some("class")).filter_map(Conflict::help).collect();
    if !other.is_empty() {
        return Ok(other.join("; "));
    }
    let class: Vec<&str> = conflicts.iter().filter(|c| c.field.as_deref() == Some("class")).map(|c| c.id.as_str()).collect();
    if class.is_empty() {
        return Ok("both sides changed; decide with `tdl sync resolve ADDRESS source|live`, then send again".into());
    }
    Ok(format!(
        "an operator cannot become another class. Give {} a new :id in the program; the old one is then deleted, which needs an approval",
        class.join(", ")
    ))
}

/// Adds what to do to the message about a request that stopped in the middle.
fn after_partial(c: &Common, d: Box<Diagnostic>) -> Box<Diagnostic> {
    // The next plan knows which operators are new objects now.
    let say = match Ctx::new(c, None).and_then(|x| plan_in(&x, PlanArgs::default())) {
        Ok(Planned::Conflicts(all)) => replaced_by_hand(c, &all).ok().flatten(),
        _ => None,
    };
    match say {
        Some(s) => d.fix(s, None),
        None => d,
    }
}

/// What to do about operators that are other objects than the confirmed ones, for example after a request that stopped in the middle.
fn replaced_by_hand(c: &Common, conflicts: &[Conflict]) -> Res<Option<String>> {
    let ids: BTreeSet<&str> = conflicts.iter().filter(|c| c.reason == "identity").map(|c| c.id.as_str()).collect();
    let x = Ctx::new(c, None)?;
    let Some(base) = Store::read_base(&x.p.session_dir())?.filter(|_| !ids.is_empty()) else { return Ok(None) };
    let session = x.live(None)?.session;
    let adopt = format!("tdl sync adopt --confirm-session {session}");
    if session != base.session {
        return Ok(Some(format!(
            "TouchDesigner or its bridge started again. If this is still the same network: `{adopt}`, then send again"
        )));
    }
    let (known, new): (Vec<&str>, Vec<&str>) = ids.into_iter().partition(|i| base.objects.contains_key(*i));
    let mut say = vec![];
    if !known.is_empty() {
        let list: Vec<String> = known.iter().map(|i| format!("--replaced '{i}'")).collect();
        say.push(format!("{} became new objects. To go on with them as they are now: `{adopt} {}`", known.join(", "), list.join(" ")));
    }
    if !new.is_empty() {
        let names: Vec<String> = conflicts
            .iter()
            .filter(|c| new.contains(&c.id.as_str()))
            .filter_map(|c| c.live["name"].as_str())
            .map(|n| format!("--adopt '{n}'"))
            .collect();
        say.push(format!(
            "{} carry the mark of this project, but no finished request knows them. Delete them in TouchDesigner, or see with `tdl plan {}` what going on with them means",
            new.join(", "),
            names.join(" ")
        ));
    }
    Ok(Some(say.join(". ") + ", then send again"))
}
