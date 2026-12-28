//! Making a plan: the difference between a program and a snapshot of the network, as ordered steps.
use super::approvals::{check_policy, require_files};
use super::removal::{UNKNOWN, Uses, authorize_removal, companions, companions_of_all, factory, given};
use super::replace::{replace, upgrade};
use super::state::{impact, lost_images, resizes};
use super::{FORMAT, Operation, Plan, Precondition, compatible_host, default_value, observed, split};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{Ids, Object, Snapshot};
use tdc_ir::graph::{Driver, Fields, Graph, INITIAL, Node, TOX, border, folder_of, is_custom, is_state};
use tdc_ir::kernel::edits::{Entry, diff_checked};
use tdc_ir::kernel::own::{Gift, gift};
use tdc_schema::canon::Interner;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

pub struct Request<'a> {
    pub graph: &'a Graph,
    pub live: &'a Snapshot,
    pub target: &'a Target,
    pub deletes: &'a BTreeSet<String>,
    pub approvals: &'a BTreeSet<String>,
}

pub fn build(r: &Request) -> Res<Plan> {
    check(r)?;
    let owned = r.live.owned();
    let mut d = Draft::new(r, &owned);
    d.remove(&owned)?;
    for n in &r.graph.nodes {
        match owned.get(n.id.as_str()) {
            Some(o) => d.update(n, o)?,
            None => d.create(n)?,
        }
    }
    d.note_what_stays();
    lost_images(&mut d.plan, r, &d.resized);
    d.note_moves();
    let mut p = d.finish();
    require_files(&mut p, r.live, r.target);
    check_policy(&p)?;
    Ok(p)
}

/// Program, snapshot and catalog must be sound and belong together.
fn check(r: &Request) -> Res<()> {
    let (g, live, t) = (r.graph, r.live, r.target);
    g.require_applicable()?;
    g.check(t)?;
    g.check_components()?;
    live.validate()?;
    if live.root != g.root {
        return Err(Diagnostic::error("E712", format!("the snapshot shows {}, the program targets {}", live.root, g.root)));
    }
    if g.target != t.fingerprint() {
        return Err(Diagnostic::error(
            "E401",
            format!("the graph was built for another catalog or adapter file than {}", t.catalog.target()),
        )
        .types(t.fingerprint(), &g.target));
    }
    compatible_host(&live.build, live.platform.as_deref(), t)
}

/// Operations by kind, in the order in which the network was compared.
#[derive(Default)]
struct Steps {
    creates: Vec<Operation>,
    params: Vec<Operation>,
    contents: Vec<Operation>,
    inputs: Vec<Operation>,
    renames: Vec<Operation>,
    deletes: Vec<Operation>,
}

/// A plan in the making. Notes stay in the order in which they were found.
struct Draft<'a> {
    r: &'a Request<'a>,
    ids: Ids,
    plan: Plan,
    steps: Steps,
    /// Names of operators that disappear together with a deleted one.
    along: BTreeSet<String>,
    /// Names of operators that leave a component which starts empty.
    emptied: BTreeSet<String>,
    /// Changed fields of the operators that may give an image of another size now.
    resized: BTreeMap<&'a str, Vec<String>>,
}

impl<'a> Draft<'a> {
    fn new(r: &'a Request<'a>, owned: &BTreeMap<&str, &Object>) -> Draft<'a> {
        let (g, live) = (r.graph, r.live);
        let mut plan = Plan {
            format: FORMAT.into(),
            root: g.root.clone(),
            project: live.project.clone(),
            session: live.session.clone(),
            build: live.build.clone(),
            target: g.target.clone(),
            policy: g.policy.clone(),
            base_revision: live.revision(),
            synthetic_identity: live.synthetic_identity,
            root_object: live.root_object.clone(),
            intent: String::new(),
            operations: vec![],
            preconditions: BTreeMap::new(),
            state: BTreeMap::new(),
            approvals_required: BTreeSet::new(),
            approvals: r.approvals.clone(),
            pulses: g.pulses.clone(),
            notes: vec![],
            result: BTreeMap::new(),
            removed: vec![],
            opened: vec![],
        };
        if live.synthetic_identity {
            plan.notes.push("identities were derived from names in a document; this plan is a preview and cannot be applied".into());
        }
        if !live.complete {
            plan.notes.push("the snapshot is partial; absent operators were not treated as deleted".into());
        }
        let along = |o: &Object| [companions(live, o), factory(r, o)].concat();
        Draft {
            r,
            ids: live.ids(),
            plan,
            steps: Steps::default(),
            along: r.deletes.iter().filter_map(|id| owned.get(id.as_str()).copied()).flat_map(along).collect(),
            emptied: BTreeSet::new(),
            resized: BTreeMap::new(),
        }
    }

    /// The operators that the request deletes.
    fn remove(&mut self, owned: &BTreeMap<&str, &Object>) -> Res<()> {
        if self.r.deletes.is_empty() {
            return Ok(());
        }
        let uses = Uses::new(self.r, &self.ids, &self.along);
        let p = &mut self.plan;
        for id in self.r.deletes {
            let Some(o) = owned.get(id.as_str()).copied() else { continue };
            authorize_removal(self.r, &uses, o, id)?;
            let mut before = precondition(o);
            if o.params.contains_key(TOX) {
                before.inside = o.inside.clone();
                p.notes.push(format!("everything that somebody changed inside {} goes with it", o.name));
            }
            p.preconditions.insert(id.clone(), before);
            if o.inside_changed {
                p.notes.push(format!("somebody added or removed operators inside {}; they go with it", o.name));
            }
            p.approvals_required.insert(format!("delete:{id}"));
            p.removed.push(id.clone());
            self.steps.deletes.push(Operation::DeleteNode { id: id.clone(), expected_type: o.class.clone(), name: o.name.clone() });
        }
        Ok(())
    }

    /// An operator that the network does not have yet.
    fn create(&mut self, n: &Node) -> Res<()> {
        let (live, want) = (self.r.live, self.r.graph.fields(n));
        if self.ids.get(&n.name).is_some_and(|id| !self.r.deletes.contains(id)) {
            return Err(
                Diagnostic::error("E731", format!("name {} is taken by an operator that this project does not manage", n.name)).path(&n.id)
            );
        }
        if let Some((m, fix)) = self.r.target.refused(&n.class) {
            return Err(Diagnostic::error("E702", m).path(&n.id).fix(fix, None));
        }
        if !live.complete {
            return Err(Diagnostic::error(
                "E702",
                format!("{} is not visible in a partial snapshot, so it cannot be created safely", n.id),
            )
            .path(&n.id));
        }
        self.steps.creates.push(Operation::CreateNode {
            id: n.id.clone(),
            name: n.name.clone(),
            expected_type: n.class.clone(),
            position: n.position,
            inputs: n.inputs.iter().map(|w| serde_json::to_value(w).expect("serializable")).collect(),
            params: want.iter().filter_map(|(k, v)| Some((k.strip_prefix("par.")?.to_string(), v.clone()))).collect(),
            content: n.content.as_ref().map(|c| c.text.clone()),
        });
        self.plan.result.insert(n.id.clone(), want);
        Ok(())
    }

    /// An operator that stays, with everything in it that has to change.
    fn update(&mut self, n: &'a Node, o: &Object) -> Res<()> {
        let (g, live, t) = (self.r.graph, self.r.live, self.r.target);
        if o.class != n.class {
            return Err(Diagnostic::error(
                "E731",
                format!(
                    "{} is a {} on the host and a {} in the program; replacing it needs an explicit delete first",
                    n.id, o.class, n.class
                ),
            )
            .path(&n.id));
        }
        let have = live.fields(o, &self.ids, t);
        let want = g.fields(n);
        let desired = desired(n, o, &want);
        // Recorded for every retained operator: an untouched one can be replaced just as well.
        self.plan.preconditions.insert(n.id.clone(), precondition(o));
        let initial = format!("par.{INITIAL}");
        if let Some(v) = want.get(&initial) {
            self.start_empty(n, o, observed(o, &have, &initial).as_ref() != Some(v))?;
        }
        if let Some(files) = upgrade(o, want.get(&format!("par.{TOX}"))) {
            replace(&mut self.plan, o, n, t, &files, &desired)?;
        }
        let changes = field_diff(|k| observed(o, &have, k), &desired);
        // Switches do not touch what an operator remembers, and the content is compared itself.
        // Nor do custom parameters: what reads them inside is an operator of its own.
        let lasting = |k: &&String| *k != "content" && !k.strip_prefix("par.").is_some_and(|p| is_state(p) || is_custom(p));
        let touched: Vec<String> = changes.iter().map(|c| &c.0).filter(lasting).cloned().collect();
        for (key, before, after) in changes {
            self.change(n, o, &key, before, after)?;
        }
        if let Some(i) = impact(n, &touched, t)
            && self.plan.state.get(&n.id).is_none_or(|s| s != "reset")
        {
            self.plan.state.insert(n.id.clone(), i.into());
            if i != "keep" {
                self.plan.approvals_required.insert(format!("state:{}", n.id));
            }
        }
        if resizes(n, &touched, t) {
            self.resized.insert(n.id.as_str(), touched);
        }
        self.plan.result.insert(n.id.clone(), desired);
        Ok(())
    }

    /// What the host itself put into a component goes, if the program starts to ask for an empty one and nobody changed or uses it.
    fn start_empty(&mut self, n: &Node, o: &Object, new: bool) -> Res<()> {
        let live = self.r.live;
        let docked = companions_of_all(live);
        for x in live.objects.iter().filter(|x| x.logical_id.is_none() && folder_of(&x.name) == o.name) {
            if !new || !x.opaque["factory"].is_string() {
                // Said in every plan, because the program asks for a component without such things.
                if !docked.contains(&x.name) {
                    self.plan
                        .notes
                        .push(format!("{} is not known to come from TouchDesigner itself, so `:initial :empty` leaves it there", x.name));
                }
                continue;
            }
            if gift(given(self.r, x, true, false)).0 != Gift::Goes {
                let m = match x.opaque["factory"].as_str() {
                    Some("unknown") => format!("{} cannot start empty: it holds {}, and {UNKNOWN}", o.name, x.name),
                    Some("changed") => format!("{} cannot start empty: TouchDesigner made {}, but somebody changed it", o.name, x.name),
                    _ => format!("{} cannot start empty: TouchDesigner made {}, but something uses it", o.name, x.name),
                };
                return Err(Diagnostic::error("E731", m)
                    .path(&n.id)
                    .fix("remove it by hand, or leave `:initial :empty` out of the program", None));
            }
            let own = x.name.rsplit('/').next().unwrap_or(&x.name);
            self.plan.approvals_required.insert(format!("delete:{}/{own}", n.id));
            self.plan.notes.push(format!("{} is removed; TouchDesigner put it there and nobody changed it", x.name));
            self.emptied.insert(x.name.clone());
        }
        Ok(())
    }

    /// One changed field as an operation.
    fn change(&mut self, n: &Node, o: &Object, key: &str, before: Option<Value>, after: Value) -> Res<()> {
        let (id, expected_type) = (n.id.clone(), n.class.clone());
        if let Some(f) = key.strip_prefix("par.") {
            let (mode, after) = split(Some(&after));
            let (bm, before) = split(before.as_ref());
            let before_mode = (bm != mode).then_some(bm);
            self.steps.params.push(Operation::SetParam { id, expected_type, field: f.into(), before, after, before_mode, mode });
        } else if let Some(s) = key.strip_prefix("in.") {
            let (slot, before) = (s.parse().expect("slot"), before.unwrap_or(Value::Null));
            self.steps.inputs.push(Operation::SetInput { id, expected_type, slot, before, after });
        } else if key == "content" {
            require_own_text(n, o)?;
            let after = after.as_str().unwrap_or_default().into();
            self.steps.contents.push(Operation::SetContent { id, expected_type, before: o.content.clone(), after });
        } else {
            let inside = format!("{}/", o.name);
            if folder_of(&o.name) != folder_of(&n.name) || self.r.live.objects.iter().any(|x| x.name.starts_with(&inside)) {
                let m = format!("{} should be {}; rename the component back in the network editor", o.name, n.name);
                return Err(Diagnostic::error("E731", m).path(&n.id));
            }
            self.steps.renames.push(Operation::RenameNode { id, expected_type, before: o.name.clone(), after: n.name.clone() });
        }
        Ok(())
    }

    /// Operators of the host itself that the plan leaves alone.
    fn note_what_stays(&mut self) {
        let (live, t) = (self.r.live, self.r.target);
        let gone = |x: &Object| self.along.contains(&x.name) || self.emptied.contains(&x.name);
        for x in live.objects.iter().filter(|x| x.logical_id.is_none() && x.opaque["factory"].is_string() && !gone(x)) {
            let m = format!("{} was put there by TouchDesigner; the program does not manage it, and it stays", x.name);
            let shown = x.flags.iter().any(|f| *f.1 && t.flags().iter().any(|k| k.attribute == *f.0 && k.name == "render"));
            self.plan.notes.push(if shown { m + "; it is drawn too, `:initial :empty` on the component removes it" } else { m });
        }
    }

    /// TouchDesigner cannot carry an operator into another network, so a new place in the program means a new operator.
    fn note_moves(&mut self) {
        let t = self.r.target;
        let last = |id: &str| id.trim_end_matches("/@").rsplit('/').next().unwrap_or(id).to_string();
        let edge = |o: &Operation| {
            let at = |k: &String| k.starts_with("enter ") || k.starts_with("leave ");
            border(o.id()).is_some() && t.adapters.lowering.iter().any(|(k, r)| at(k) && r.class == o.class())
        };
        for d in self.steps.deletes.iter().filter(|d| !edge(d)) {
            let mut same = self.steps.creates.iter().filter(|c| c.class() == d.class() && last(c.id()) == last(d.id()));
            if let (Some(one), None) = (same.next(), same.next()) {
                self.plan.notes.push(format!(
                    "{} is made again as {}: an operator cannot move to another component, so what it remembers and what was changed in it by hand is lost",
                    d.id(),
                    one.id()
                ));
            }
        }
    }

    /// The plan with all operations in the order in which they run.
    fn finish(self) -> Plan {
        let Steps { mut creates, mut params, contents, inputs, renames, mut deletes } = self.steps;
        // A component is made before its contents and removed after them.
        let depth = |o: &Operation| match o {
            Operation::CreateNode { name, .. } | Operation::DeleteNode { name, .. } => name.matches('/').count(),
            _ => 0,
        };
        creates.sort_by_key(depth);
        deletes.sort_by_key(|o| std::cmp::Reverse(depth(o)));
        // A custom parameter exists after the list that defines it and after the master that a clone follows.
        params.sort_by_key(|o| matches!(o, Operation::SetParam { field, .. } if is_custom(field)));
        // Structure first, then drivers and wires. Renames come late so that previous values still print old names.
        Plan { operations: [creates, params, contents, inputs, renames, deletes].concat(), ..self.plan }
    }
}

/// Fields that an operator shall have, with resets of parameters and of connected slots that the program does not use.
fn desired(n: &Node, o: &Object, want: &Fields) -> Fields {
    let mut f = want.clone();
    for (k, _) in n.params.iter().filter(|p| matches!(p.1, Driver::ResetToDefault)) {
        f.insert(format!("par.{k}"), default_value());
    }
    for slot in n.inputs.len()..o.inputs.len() {
        f.insert(format!("in.{slot}"), Value::Null);
    }
    f
}

/// The text of an operator is replaced only where nothing outside of the project reads it.
fn require_own_text(n: &Node, o: &Object) -> Res<()> {
    match &o.consumers {
        None => Err(Diagnostic::error("E610", format!("consumers of {} are unknown; its text cannot be replaced", n.id)).path(&n.id)),
        Some(c) if !c.is_empty() => {
            Err(Diagnostic::error("E731", format!("{} is used outside the project by {}", n.id, c.join(", "))).path(&n.id))
        }
        Some(_) => Ok(()),
    }
}

/// Compares fields through the verified kernel: interned values under a common sorted key set.
fn field_diff(have: impl Fn(&str) -> Option<Value>, want: &Fields) -> Vec<(String, Option<Value>, Value)> {
    let mut pool = Interner::default();
    let keys: Vec<&String> = want.keys().collect();
    let row = |i: usize, value: u64| Entry { key: i as u64, value };
    let before: Vec<Option<Value>> = keys.iter().map(|k| have(k)).collect();
    let s: Vec<Entry> = before.iter().enumerate().map(|(i, v)| row(i, pool.optional(v.as_ref()))).collect();
    let d: Vec<Entry> = want.values().enumerate().map(|(i, v)| row(i, pool.value(v))).collect();
    let (edits, _) = diff_checked(&s, &d);
    edits
        .iter()
        .map(|e| {
            let i = e.key as usize;
            (keys[i].clone(), before[i].clone(), want[keys[i]].clone())
        })
        .collect()
}

fn precondition(o: &Object) -> Precondition {
    Precondition {
        name: o.name.clone(),
        class: o.class.clone(),
        handle: o.handle.clone(),
        owner: o.owner.clone(),
        inside: None,
        content: BTreeMap::new(),
    }
}
