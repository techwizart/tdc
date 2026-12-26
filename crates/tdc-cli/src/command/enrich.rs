//! `tdl schema learn` for operators that the catalog has: asks the running TouchDesigner for what the declarations leave open. The answers are kept in
//! `.tdl/learned/`, shown as a difference, and stand beside the catalog only after `--write`.
use super::context::Ctx;
use super::learn::{LearnArgs, refuse};
use super::output::did_you_mean;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use tdl::client::Client;
use tdl::custom::Learned;
use tdl::diag::{Diagnostic, Res, err};
use tdl::journal::write_atomic;
use tdl::learned::{Answers, SAYS};
use tdl::project::Project;
use tdl::resolve::Creation;
use tdl::schema::{Catalog, Target};

/// Classes in one request. The bridge stops earlier when they take it too long.
const GROUP: usize = 8;
/// So often a class may cost the connection, or TouchDesigner itself, before only its name brings it back.
const LOST: u32 = 2;

/// What is known from earlier questions: accepted beside the catalog, or only kept in the project.
struct Answered {
    file: PathBuf,
    accepted: Option<Answers>,
    kept_file: PathBuf,
    kept: Option<Answers>,
}

impl Answered {
    fn open(p: &Project) -> Res<Answered> {
        let kept_file = p.dir.join(".tdl/learned").join(format!("{}.json", p.target.catalog.key()));
        let kept = if kept_file.is_file() { Some(Answers::load(&kept_file)?) } else { None };
        Ok(Answered { file: Answers::place(&p.catalog), accepted: Answers::beside(&p.catalog)?, kept_file, kept })
    }

    /// How often a class was asked for without an answer.
    fn silent(&self, class: &str) -> u32 {
        self.kept.as_ref().and_then(|k| k.silent.get(class)).copied().unwrap_or(0)
    }

    fn know(&self, class: &str) -> bool {
        [&self.accepted, &self.kept].into_iter().flatten().any(|a| a.knows(class))
    }

    fn keep(&self, kept: &Answers) -> Res<()> {
        write_atomic(&self.kept_file, kept.to_json().as_bytes())
    }
}

/// Why a class is not asked for.
type Skipped = BTreeMap<String, String>;

#[derive(Default)]
struct Sorted {
    ask: Vec<String>,
    /// Those of them that share no request with others.
    alone: BTreeSet<String>,
    known: usize,
    by_name: Skipped,
    risky: Skipped,
}

/// Which of the classes may be asked for. `named` are those that somebody wrote one by one.
fn sort(t: &Target, was: &Answered, wanted: &BTreeSet<String>, named: bool, a: &LearnArgs) -> Sorted {
    let rules = t.creations();
    let mut out = Sorted::default();
    for n in wanted {
        let yes = a.approve.contains(&Creation::approval(n));
        let rule = rules.get(n.as_str());
        match rule {
            _ if !a.again && was.know(n) => out.known += 1,
            _ if was.silent(n) >= LOST && !yes && !named => {
                drop(out.by_name.insert(n.clone(), "TouchDesigner gave no answer, twice".into()))
            }
            Some(Creation::Unknown(why)) if !yes && !named => drop(out.by_name.insert(n.clone(), why.clone())),
            Some(Creation::Risky(why)) if !yes => drop(out.risky.insert(n.clone(), why.join("; "))),
            _ => {
                if rule != Some(&Creation::Harmless) || was.silent(n) > 0 {
                    out.alone.insert(n.clone());
                }
                out.ask.push(n.clone());
            }
        }
    }
    out
}

fn wanted(x: &Ctx, a: &LearnArgs) -> Res<BTreeSet<String>> {
    let t = &x.p.target;
    let own = |n: &str| t.catalog.classes.get(n).is_some_and(|k| !k.is_custom());
    if !a.names.is_empty() {
        if let Some(n) = a.names.iter().find(|n| !own(n)) {
            let near = did_you_mean(n, t.catalog.classes.keys().map(String::as_str));
            let m = format!("{n} is no built-in operator of {}{near}. Learn plugins with a command of their own", t.catalog.target());
            return err("E301", m);
        }
        return Ok(a.names.iter().cloned().collect());
    }
    if a.project_used {
        return Ok(x.native(None)?.graph.nodes.iter().map(|n| n.class.clone()).filter(|n| own(n)).collect());
    }
    if a.missing {
        return Ok(t.learnable().into_keys().map(String::from).collect());
    }
    Ok(t.catalog.classes.keys().filter(|n| own(n)).cloned().collect())
}

pub(super) fn enrich(x: &Ctx, a: &LearnArgs) -> Res<Value> {
    let t = &x.p.target;
    if let Some(bad) = a.approve.iter().find(|t| !x.p.target.catalog.classes.keys().any(|n| Creation::approval(n) == **t)) {
        return err("E801", format!("{bad:?} approves nothing here; it looks like `create:CLASS`"));
    }
    let wanted = wanted(x, a)?;
    let mut was = Answered::open(&x.p)?;
    let named = !a.names.is_empty();
    let s = sort(t, &was, &wanted, named, a);
    if named && !a.list {
        refuse(&a.names, &s.risky)?;
    }
    let skipped = json!({"by_name": s.by_name, "needs_approval": s.risky});
    if a.list {
        return Ok(json!({"ok": true, "would_ask": s.ask, "answered_before": s.known, "skipped": skipped, "written": null}));
    }
    let asked = s.ask.len();
    if asked > 0 {
        let mut client = x.p.connect()?;
        client.require_detail()?;
        client.compatible(t)?;
        if client.info.platform.is_none() {
            return err("E401", "the host does not say on which platform it runs, so its answers belong to no catalog");
        }
        ask(&mut client, t, &mut was, s.ask, &s.alone)?;
    }
    let kept = was.kept.take().unwrap_or_else(|| Answers::new(&t.catalog, false));
    let mut new = Answers::new(&t.catalog, kept.modeled);
    new.take(&kept, |n| wanted.contains(n))?;
    let failed: BTreeMap<&String, &String> = kept.failed.iter().filter(|x| wanted.contains(x.0)).collect();
    let mut out = json!({"ok": true, "asked": asked, "answered_before": s.known, "learned": new.classes.len(), "failed": failed});
    if !s.by_name.is_empty() || !s.risky.is_empty() {
        out["skipped"] = skipped;
    }
    let after = with(x, &new)?;
    report(t, &after, &new, a.brief, &mut out);
    if new.classes.is_empty() {
        out["next"] = json!("nothing new; `--again` asks once more, also for those that failed");
        return Ok(out);
    }
    if !a.write {
        out["next"] = json!(format!(
            "nothing is in use yet. Review `diff` and `conflicts`; the same command with --write puts the answers into {}",
            was.file.display()
        ));
        return Ok(out);
    }
    let mut all = was.accepted.take().unwrap_or_else(|| Answers::new(&t.catalog, new.modeled));
    all.take(&new, |_| true)?;
    write_atomic(&was.file, all.to_json().as_bytes())?;
    // What failed is no fact, so it stays in the project.
    let mut rest = kept.clone();
    rest.classes.retain(|n, _| !wanted.contains(n));
    if rest.is_empty() {
        let _ = std::fs::remove_file(&was.kept_file);
    } else {
        was.keep(&rest)?;
    }
    out["written"] = json!(was.file);
    out["next"] = json!("`tdl check` shows what the program says now; `tdl lock` pins the new declarations");
    Ok(out)
}

/// Asks for a few classes at a time and keeps every answer at once, so that nothing is asked twice if the connection breaks. Before a question goes
/// out its classes are noted: if TouchDesigner does not survive one of them, the next run finds out which.
fn ask(client: &mut Client, t: &Target, was: &mut Answered, mut left: Vec<String>, alone: &BTreeSet<String>) -> Res<()> {
    let (total, rules) = (left.len(), t.creations());
    let modeled = client.info.modeled;
    if let Some(k) = was.kept.as_ref().or(was.accepted.as_ref()).filter(|k| k.modeled != modeled) {
        let (a, b) = if k.modeled { ("a stand-in", "TouchDesigner") } else { ("TouchDesigner", "a stand-in") };
        let m = format!("the answers so far come from {a}, this host is {b}");
        return Err(Diagnostic::error("E401", m).fix(format!("remove {} and {}", was.kept_file.display(), was.file.display()), None));
    }
    let kept = was.kept.get_or_insert_with(|| Answers::new(&t.catalog, modeled));
    while !left.is_empty() {
        let many = left.iter().take(GROUP).take_while(|n| !alone.contains(*n)).count();
        let group: Vec<String> = left[..many.max(1)].to_vec();
        group.iter().for_each(|n| *kept.silent.entry(n.clone()).or_default() += 1);
        write_atomic(&was.kept_file, kept.to_json().as_bytes())?;
        let stopped = |mut d: Box<Diagnostic>| {
            let done = total - left.len();
            d.message += &format!(". {done} of {total} operators are answered and kept; no answer about {}", group.join(", "));
            d.fix("the same command goes on. It asks for these one by one, and leaves out one that gives no answer again", None)
        };
        let v = client.describe(&group, true).map_err(stopped)?;
        let read = |k: &str| v[k].as_object().cloned().unwrap_or_default().into_iter().filter(|x| group.contains(&x.0));
        let mut done = BTreeSet::new();
        for (n, one) in read("classes") {
            let one: Learned = serde_json::from_value(one)
                .map_err(|e| Diagnostic::error("E701", format!("the host described {n} in an unknown way: {e}")))
                .map_err(stopped)?;
            let harmless = rules.get(n.as_str()) == Some(&Creation::Harmless);
            kept.note(&t.catalog, &n, one, harmless);
            done.insert(n);
        }
        for (n, why) in read("failed") {
            kept.note_failure(&n, why.as_str().unwrap_or("it cannot be created"));
            done.insert(n);
        }
        if done.is_empty() {
            return Err(stopped(Diagnostic::error("E701", "the host sent an empty answer")));
        }
        // For the others the time of the request was too short.
        kept.silent.retain(|n, _| !group.contains(n));
        write_atomic(&was.kept_file, kept.to_json().as_bytes())?;
        left.retain(|n| !done.contains(n));
    }
    Ok(())
}

/// The declarations in use with other answers about some classes, which start again from what is declared.
fn with(x: &Ctx, new: &Answers) -> Res<Catalog> {
    let declared = Catalog::load_declared(&x.p.catalog)?;
    let mut c = x.p.target.catalog.clone();
    for n in new.classes.keys() {
        c.classes.extend(declared.classes.get(n).map(|k| (n.clone(), k.clone())));
    }
    new.extend(&mut c)?;
    Ok(c)
}

/// What the answers change, short enough to read, and everything that needs a decision.
fn report(t: &Target, after: &Catalog, new: &Answers, brief: bool, out: &mut Value) {
    let d = tdl::schema::diff(&t.catalog, after);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let short = |v: &Value| match v {
        Value::Object(m) if m.contains_key("values") => json!({"closed": m["closed"], "items": m["values"]}),
        Value::Object(m) if m.contains_key("value") => m["value"].clone(),
        Value::Object(m) => Value::Object(m.iter().filter(|x| *x.0 != "source").map(|(k, v)| (k.clone(), v.clone())).collect()),
        v => v.clone(),
    };
    let mut rows = vec![];
    for c in d["changes"].as_array().into_iter().flatten() {
        let what = c["change"].as_str().unwrap_or_default();
        *counts.entry(what).or_default() += 1;
        let of = [&c["param"], &c["group"]].into_iter().find_map(Value::as_str);
        let name = c["class"].as_str().unwrap_or_default();
        let mut row = json!({"of": of.map_or(name.to_string(), |p| format!("{name}.{p}")), "change": what});
        for side in ["before", "after"] {
            if !c[side].is_null() {
                row[side] = short(&c[side]);
            }
        }
        rows.push(row);
    }
    let params =
        || after.classes.iter().filter(|k| new.classes.contains_key(k.0)).flat_map(|(n, k)| k.params.iter().map(move |(p, x)| (n, p, x)));
    let closed = params().filter(|x| x.2.menu.as_ref().is_some_and(|m| m.closed)).count();
    let conflicts: Vec<String> =
        params().flat_map(|(n, p, x)| x.conflicts.iter().filter(|c| c.starts_with(SAYS)).map(move |c| format!("{n}.{p}: {c}"))).collect();
    let mut dynamic: BTreeMap<&str, usize> = BTreeMap::new();
    params().flat_map(|x| &x.2.dynamic).for_each(|f| *dynamic.entry(f).or_default() += 1);
    let reviewed = t.clone().with_catalog(after.clone()).contradictions();
    out["changes"] = json!(counts);
    out["closed_menus"] = json!(closed);
    out["dynamic"] = json!(dynamic);
    out["conflicts"] = json!(conflicts);
    out["contradicts_reviewed"] =
        reviewed.into_iter().filter(|r| r["class"].as_str().is_some_and(|n| new.classes.contains_key(n))).collect();
    if !brief {
        out["diff"] = json!(rows);
    }
}

/// What learning would add to the declarations, for `tdl schema audit`. Asks nobody.
pub(super) fn outlook(p: &Project) -> Res<Value> {
    let (t, was) = (&p.target, Answered::open(p)?);
    let gaps = t.learnable();
    let open: BTreeSet<String> = gaps.keys().map(|n| n.to_string()).collect();
    let s = sort(t, &was, &open, false, &LearnArgs::default());
    let (used, kept) = (was.accepted.as_ref(), was.kept.as_ref());
    let mut could: BTreeMap<&str, usize> = BTreeMap::new();
    gaps.values().flatten().for_each(|(k, n)| *could.entry(k).or_default() += n);
    let next = match (open.is_empty(), kept.is_some_and(|k| !k.classes.is_empty())) {
        (true, _) => "nothing is left to ask",
        (_, true) => "`tdl schema learn --missing` shows the answers that wait, `--write` takes them",
        _ => "`tdl schema learn --missing` asks a running TouchDesigner of this build; `--list` first says for which operators",
    };
    Ok(json!({
        "answers_in_use": used.map_or(0, |a| a.classes.len()), "answers_not_accepted": kept.map_or(0, |a| a.classes.len()),
        "could_not_be_created": kept.map_or(vec![], |a| a.failed.keys().collect()),
        "operators_with_gaps": open.len(), "open_facts": could,
        "to_ask": {"at_once": s.ask.len(), "only_by_name": s.by_name.len(), "only_with_approval": s.risky.len()},
        "next": next,
    }))
}
