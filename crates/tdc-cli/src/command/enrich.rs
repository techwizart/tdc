//! `tdl schema learn` for operators that the catalog has: asks the running TouchDesigner for what the declarations leave open. The answers are kept in
//! `.tdl/learned/`, shown as a difference, and stand beside the catalog only after `--write`.
use super::context::Ctx;
use super::learn::{LearnArgs, know_approvals, refuse};
use super::output::did_you_mean;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use tdl::client::Client;
use tdl::custom::Learned;
use tdl::diag::{Diagnostic, Res, err};
use tdl::files::{publish, write_atomic};
use tdl::learned::Answers;
use tdl::learning::{Creation, Learning};
use tdl::project::Project;
use tdl::resolve::{Finding, Resolution};
use tdl::schema::{Catalog, Cause, Change, Differences, Param, Target, What};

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
    fn open(p: &Project, accepted: Option<Answers>) -> Res<Answered> {
        let kept_file = p.dir.join(".tdl/learned").join(format!("{}.json", p.target.catalog.key()));
        let kept = if kept_file.is_file() { Some(Answers::load(&kept_file)?) } else { None };
        Ok(Answered { file: Answers::place(&p.catalog), accepted, kept_file, kept })
    }

    /// How often a class was asked for without an answer.
    fn silent(&self, class: &str) -> u32 {
        self.kept.as_ref().and_then(|k| k.silent.get(class)).copied().unwrap_or(0)
    }

    fn know(&self, class: &str) -> bool {
        [&self.accepted, &self.kept].into_iter().flatten().any(|a| a.knows(class))
    }

    /// The accepted answers with `new` in place of earlier ones. The preview shows what follows from them, and `--write` stores them.
    fn with(&self, t: &Target, new: &Answers) -> Res<Answers> {
        let mut all = self.accepted.clone().unwrap_or_else(|| Answers::new(&t.catalog, new.modeled));
        // Numbers of inputs are worth something also where no operator could be made.
        if !new.classes.is_empty() || !new.counted.is_empty() {
            all.take(new, |_| true)?;
        }
        Ok(all)
    }

    /// Writes the catalog and its sources, and then takes the answers `new` out of those that wait in the project, `kept`.
    fn accept(self, files: &[(PathBuf, Vec<u8>)], new: &Answers, mut kept: Answers) -> Res<()> {
        publish(files, true)?;
        // What failed is no fact, so it stays in the project.
        kept.classes.retain(|n, _| !new.classes.contains_key(n));
        if kept.is_empty() {
            let _ = std::fs::remove_file(&self.kept_file);
            return Ok(());
        }
        write_atomic(&self.kept_file, kept.to_json().as_bytes())
    }
}

#[derive(Default)]
struct Sorted {
    ask: Vec<String>,
    /// Those of them that share no request with others.
    alone: BTreeSet<String>,
    known: usize,
    /// Why a class is not asked for.
    by_name: BTreeMap<String, String>,
    risky: BTreeMap<String, String>,
}

/// Which of the classes may be asked for. `named` are those that somebody wrote one by one.
fn sort(rules: &Learning, t: &Target, was: &Answered, wanted: &BTreeSet<String>, named: bool, a: &LearnArgs) -> Sorted {
    let rules = rules.creations(t);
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
    know_approvals(&a.approve, t.catalog.classes.keys())?;
    let wanted = wanted(x, a)?;
    let mut was = Answered::open(&x.p, Answers::beside(&x.p.catalog)?)?;
    let named = !a.names.is_empty();
    let mut rules = x.p.learning()?;
    was.accepted.iter().for_each(|a| rules.review(a));
    let s = sort(&rules, t, &was, &wanted, named, a);
    if named && !a.list {
        refuse(&a.names, &s.risky)?;
    }
    let skipped = json!({"by_name": s.by_name, "needs_approval": s.risky});
    if a.list {
        return Ok(json!({"ok": true, "would_ask": s.ask, "answered_before": s.known, "skipped": skipped, "written": null}));
    }
    // Earlier answers are part of the catalog in use, and they are no evidence for the new ones.
    let declared = Catalog::load_declared(&x.p.catalog)?;
    let asked = s.ask.len();
    if asked > 0 {
        let mut client = x.p.connect()?;
        client.compatible(t)?;
        if client.info.platform.is_none() {
            return err("E401", "the host does not say on which platform it runs, so its answers belong to no catalog");
        }
        ask(&mut client, t, &rules, &declared, &mut was, s.ask, &s.alone)?;
    }
    let kept = was.kept.take().unwrap_or_else(|| Answers::new(&t.catalog, false));
    let mut new = Answers::new(&t.catalog, kept.modeled);
    new.take(&kept, |n| wanted.contains(n))?;
    let failed: BTreeMap<&String, &String> = kept.failed.iter().filter(|x| wanted.contains(x.0)).collect();
    let mut out = json!({"ok": true, "asked": asked, "answered_before": s.known, "learned": new.classes.len(), "failed": failed});
    if !s.by_name.is_empty() || !s.risky.is_empty() {
        out["skipped"] = skipped;
    }
    let all = was.with(t, &new)?;
    let after = all.resolve(declared.clone())?;
    report(t, &after, &new, a.brief, &mut out);
    // Without new answers the catalog can still differ from its sources, after an interrupted write or a merge of their files.
    if new.classes.is_empty() && current(&x.p, &after)? {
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
    out["written"] = json!(was.file);
    was.accept(&all.files(&x.p.catalog, &declared, &after), &new, kept)?;
    out["next"] = json!("`tdl check` shows what the program says now; `tdl lock` pins the new declarations");
    Ok(out)
}

/// Asks for a few classes at a time and keeps every answer at once, so that nothing is asked twice if the connection breaks. Before a question goes
/// out its classes are noted: if TouchDesigner does not survive one of them, the next run finds out which.
fn ask(
    client: &mut Client,
    t: &Target,
    rules: &Learning,
    declared: &Catalog,
    was: &mut Answered,
    mut left: Vec<String>,
    alone: &BTreeSet<String>,
) -> Res<()> {
    let total = left.len();
    let modeled = client.info.modeled;
    if let Some(k) = was.kept.as_ref().or(was.accepted.as_ref()).filter(|k| k.modeled != modeled) {
        let (a, b) = if k.modeled { ("a stand-in", "TouchDesigner") } else { ("TouchDesigner", "a stand-in") };
        let m = format!("the answers so far come from {a}, this host is {b}");
        return Err(Diagnostic::error("E401", m).fix(format!("remove {} and {}", was.kept_file.display(), was.file.display()), None));
    }
    let kept = was.kept.get_or_insert_with(|| Answers::new(&t.catalog, modeled));
    // An older bridge does not say it. Which plugins a computer has is its own business, so only the operators of the catalog count.
    let counted: BTreeMap<String, [u32; 2]> = serde_json::from_value(client.classes()?["inputs"].take()).unwrap_or_default();
    kept.counted.extend(counted);
    kept.counted.retain(|n, _| t.catalog.classes.get(n).is_some_and(|k| !k.is_custom()));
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
            kept.note(rules, declared, &n, one);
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

/// Whether the catalog in use is the one that follows from its sources.
fn current(p: &Project, resolved: &Catalog) -> Res<bool> {
    Ok(Catalog::load(&p.catalog)? == *resolved)
}

/// What the answers change, short enough to read, and everything that needs a decision.
fn report(t: &Target, after: &Catalog, new: &Answers, brief: bool, out: &mut Value) {
    let d = Differences::between(&t.catalog, after);
    let short = |v: &Value| match v {
        Value::Object(m) if m.contains_key("values") => json!({"closed": m["closed"], "items": m["values"]}),
        Value::Object(m) if m.contains_key("value") => m["value"].clone(),
        Value::Object(m) => Value::Object(m.iter().filter(|x| *x.0 != "source").map(|(k, v)| (k.clone(), v.clone())).collect()),
        v => v.clone(),
    };
    let row = |c: &Change| {
        let of = c.param.as_ref().or(c.group.as_ref()).map_or(c.class.clone(), |p| format!("{}.{p}", c.class));
        let mut row = json!({"of": of, "change": c.what});
        for (side, v) in [("before", &c.before), ("after", &c.after)] {
            if let Some(v) = v.as_ref().filter(|v| !v.is_null()) {
                row[side] = short(v);
            }
        }
        row
    };
    let params =
        || after.classes.iter().filter(|k| new.classes.contains_key(k.0)).flat_map(|(n, k)| k.params.iter().map(move |(p, x)| (n, p, x)));
    let closed = params().filter(|x| x.2.menu.as_ref().is_some_and(|m| m.closed)).count();
    let by_name = |of: fn(&Param) -> &Vec<String>| {
        let mut out: BTreeMap<&str, usize> = BTreeMap::new();
        params().flat_map(|x| of(x.2)).for_each(|f| *out.entry(f).or_default() += 1);
        json!(out)
    };
    let (dynamic, filtered) = (by_name(|p| &p.dynamic), by_name(|p| &p.filtered));
    let after = t.clone().with_catalog(after.clone());
    let findings: Vec<Finding> = params().flat_map(|(n, p, x)| after.findings_of(n, p, x)).collect();
    let told = |how: Resolution| -> Vec<String> {
        let all = findings.iter().filter(|f| f.resolution == how && matches!(f.cause, Some(Cause::Told(..))));
        all.map(|f| format!("{}.{}: {}", f.class, f.param, f.conflict)).collect()
    };
    let reviewed = after.contradictions();
    out["changes"] = json!(d.counts());
    // A type that only answers define holds for the parameters of other operators too.
    out["type_changes"] = json!(d.type_changes);
    out["counted_inputs"] = json!(new.counted.len());
    out["closed_menus"] = json!(closed);
    out["dynamic"] = dynamic;
    out["filtered"] = filtered;
    out["conflicts"] = json!(told(Resolution::Unresolved));
    out["incomplete"] = json!(told(Resolution::Incomplete));
    out["settled"] = json!(told(Resolution::Confirmed));
    out["added"] = findings.iter().filter(|f| f.resolution == Resolution::Added).map(|f| format!("{}.{}", f.class, f.param)).collect();
    out["contradicts_reviewed"] = json!(reviewed.iter().filter(|r| new.classes.contains_key(&r.class)).collect::<Vec<_>>());
    if !brief {
        // The numbers of inputs come for every class, so of the others only their number is shown.
        let asked = |c: &&Change| c.what != What::Inputs || new.classes.contains_key(&c.class);
        out["diff"] = d.changes.iter().filter(asked).map(row).collect();
    }
}

/// Whether the catalog `own` follows from its sources, for `tdl schema audit`. It works without them, so a problem with them is a report and no error.
fn sources(p: &Project, own: &Catalog, told: &Res<Option<Answers>>) -> Value {
    let mut lost = vec![];
    let made = match told {
        Err(d) => Err(d.clone()),
        Ok(None) => Catalog::load_declared(&p.catalog),
        Ok(Some(told)) => Catalog::load_declared(&p.catalog).and_then(|c| {
            let made = told.resolve(c.clone())?;
            lost = told.unexplained(&c, &made);
            Ok(made)
        }),
    };
    let (state, why, repair) = match made {
        Ok(_) if !own.is_enriched() && matches!(told, Ok(None)) => return json!({"state": "not_needed", "why": "the catalog holds no answers"}),
        Ok(c) if c == *own && lost.is_empty() => return json!({"state": "consistent"}),
        // Something that was said is gone, and nothing in the catalog says why.
        Ok(c) if c == *own => return json!({"state": "consistent", "unexplained": lost}),
        Ok(_) => (
            "differs",
            "the catalog is not what follows from the declarations and the answers beside it. A write stopped early, or one of the files changed".into(),
            "`tdl schema learn CLASS --write` with a class that was answered before makes the catalog again and asks nobody".into(),
        ),
        Err(d) => {
            let there = [Catalog::declared_place(&p.catalog), Answers::place(&p.catalog)].iter().all(|f| f.is_file());
            let repair = d.fixes.first().map_or("bring back the file as it was, for example from version control".into(), |f| f.message.clone());
            (if own.is_enriched() && !there { "missing" } else { "unusable" }, d.message, repair)
        }
    };
    json!({"state": state, "why": why, "repair": repair})
}

/// What learning would add to the declarations, for `tdl schema audit`. Asks nobody.
pub(super) fn outlook(p: &Project) -> Res<Value> {
    let (own, told) = (Catalog::load(&p.catalog)?, Answers::beside(&p.catalog));
    let sources = sources(p, &own, &told);
    let (t, was) = (&p.target, Answered::open(p, told.ok().flatten())?);
    let gaps = t.learnable();
    let open: BTreeSet<String> = gaps.keys().map(|n| n.to_string()).collect();
    let s = sort(&p.learning()?, t, &was, &open, false, &LearnArgs::default());
    let kept = was.kept.as_ref();
    let mut could: BTreeMap<&str, usize> = BTreeMap::new();
    gaps.values().flatten().for_each(|(k, n)| *could.entry(k).or_default() += n);
    let usual = match (open.is_empty(), kept.is_some_and(|k| !k.classes.is_empty())) {
        (true, _) => "nothing is left to ask",
        (_, true) => "`tdl schema learn --missing` shows the answers that wait, `--write` takes them",
        _ => "`tdl schema learn --missing` asks a running TouchDesigner of this build; `--list` first says for which operators",
    };
    Ok(json!({
        "answers_in_use": own.classes.values().filter(|k| k.observed.is_some()).count(), "answers_not_accepted": kept.map_or(0, |a| a.classes.len()),
        "could_not_be_created": kept.map_or(vec![], |a| a.failed.keys().collect()),
        "operators_with_gaps": open.len(), "open_facts": could,
        "to_ask": {"at_once": s.ask.len(), "only_by_name": s.by_name.len(), "only_with_approval": s.risky.len()},
        "next": sources.get("repair").cloned().unwrap_or(json!(usual)), "sources": sources,
    }))
}
