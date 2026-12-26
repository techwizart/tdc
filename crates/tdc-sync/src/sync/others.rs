//! What flows between the program and the operators of people in the same network. It is put into a graph for the check of loops alone, which nobody
//! plans or writes.
use super::overrides::family;
use crate::import::expression::reads;
use std::collections::{BTreeMap, BTreeSet};
use tdc_backend::snapshot::{HostDriver, Ids, Object, Snapshot, local};
use tdc_ir::graph::{Driver, EXTERNAL, Graph, LogicalDriver, Node, UNDER, Wire, called, way};
use tdc_schema::schema::{ParKind, Target};

/// A loop that surely exists.
pub(super) struct Circle {
    pub(super) message: String,
    /// The operators of the program in it.
    pub(super) ids: Vec<String>,
    /// What closes it and does not belong to the program: operators of people, and code that they put over a value of the program.
    pub(super) closes: Vec<String>,
}

/// Place of a use that the host only reports: in the code of an operator, or in something inside a component.
const CONTENTS: &str = "contents";

/// The graph with all operators of others that something in it reads, near or far. What nobody can be sure of waits in `doubtful`.
struct Mixed<'a> {
    live: &'a Snapshot,
    t: &'a Target,
    ids: Ids,
    objects: BTreeMap<&'a str, &'a Object>,
    graph: Graph,
    /// Operator, parameter and what it may read.
    doubtful: Vec<(usize, String, Driver)>,
    /// Places that read something which their text does not say.
    unknown: BTreeSet<String>,
    /// Places where people put code over a value of the program.
    by_hand: BTreeSet<(String, String)>,
}

/// Looks for loops that lead through the program and through operators or values of people. A certain one is an error. The others are said, because
/// a guess must not stop a network that works. A loop only among operators of people is theirs.
pub(super) fn flow_with_others(g: &Graph, live: &Snapshot, t: &Target) -> Result<Vec<String>, Circle> {
    let objects = live.objects.iter().map(|o| (o.name.as_str(), o)).collect();
    let (doubtful, unknown, by_hand) = Default::default();
    let mut m = Mixed { live, t, ids: live.ids(), objects, graph: g.clone(), doubtful, unknown, by_hand };
    m.values_of_people();
    m.operators_of_people();
    if m.graph.nodes.len() == g.nodes.len() && m.by_hand.is_empty() && m.doubtful.is_empty() && m.unknown.is_empty() {
        return Ok(vec![]);
    }
    let ours = |id: &str| !id.starts_with(EXTERNAL);
    if let Some(path) = m.graph.circle(t, &ours) {
        return Err(m.circle(&path));
    }
    let mut notes = vec![];
    for (i, k, d) in std::mem::take(&mut m.doubtful) {
        m.graph.nodes[i].params.insert(k, d);
    }
    if let Some(path) = m.graph.circle(t, &ours) {
        notes.push(format!("a loop through what the program does not manage cannot be excluded: {}", way(&path)));
    }
    if !m.unknown.is_empty() {
        let all: Vec<String> = m.unknown.into_iter().collect();
        notes.push(format!("nobody can tell everything that is read by {}, so a loop through it cannot be excluded", all.join(", ")));
    }
    Ok(notes)
}

impl Mixed<'_> {
    fn circle(&self, path: &[(&str, Option<&str>)]) -> Circle {
        let mut closes: Vec<String> = vec![];
        for (id, k) in path {
            let hand = |k: &&str| self.by_hand.contains(&(id.to_string(), k.to_string()));
            let one = id.strip_prefix(EXTERNAL).map(String::from).or_else(|| k.filter(hand).map(|k| format!("{id}.{k}")));
            closes.extend(one.filter(|x| !closes.contains(x)));
        }
        let ids = path.iter().map(|p| p.0).filter(|id| !id.starts_with(EXTERNAL)).map(String::from).collect();
        Circle { message: format!("operators form an instantaneous cycle: {}", way(path)), ids, closes }
    }

    /// Code that people put over a value of the program, and what stands in parameters that the program leaves to them. Such a value stays whatever it
    /// leads to, so a loop through it is said and stops nothing.
    fn values_of_people(&mut self) {
        let owned = self.live.owned();
        for i in 0..self.graph.nodes.len() {
            let n = &self.graph.nodes[i];
            let unread = |d: &Driver| match d {
                Driver::Expression { reads, .. } => reads.is_empty(),
                _ => matches!(d, Driver::Opaque { .. }),
            };
            let given: Vec<(String, Driver)> = n.params.iter().filter(|x| unread(x.1)).map(|(k, d)| (k.clone(), d.clone())).collect();
            let kept = |k: &str| n.params.get(k).is_none_or(|d| *d == Driver::KeepObserved);
            // A number names nothing.
            let names = |v: &serde_json::Value| v["mode"] != "constant" || v["value"].is_string();
            let left = owned.get(n.id.as_str()).filter(|o| o.params.iter().any(|(k, v)| kept(k) && names(v)));
            let left: Vec<(String, Driver)> = left.map_or(vec![], |o| self.drivers(o)).into_iter().filter(|x| kept(&x.0)).collect();
            for (k, d) in given {
                // What the program itself does not interpret is said when it is compiled.
                let theirs = matches!(&d, Driver::Expression { source, .. } if source == "observed");
                if theirs {
                    self.by_hand.insert((self.graph.nodes[i].id.clone(), k.clone()));
                }
                self.judge(i, k, d, theirs);
            }
            for (k, d) in left {
                self.graph.nodes[i].params.remove(&k);
                self.judge(i, k.clone(), d, true);
                self.doubtful.extend(self.graph.nodes[i].params.remove(&k).filter(|d| !d.sources().is_empty()).map(|d| (i, k, d)));
            }
        }
    }

    /// The operators of people from which something flows into the program.
    fn operators_of_people(&mut self) {
        let users = self.users();
        let mut open: Vec<String> = self.graph.externals.keys().cloned().collect();
        open.extend(self.graph.nodes.iter().flat_map(outside));
        open.extend(self.doubtful.iter().flat_map(|x| names_outside(&x.2)));
        let mut seen: BTreeSet<String> = BTreeSet::new();
        while let Some(name) = open.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            let (i, from) = (self.graph.nodes.len(), self.doubtful.len());
            self.add(&name);
            let node = &self.graph.nodes[i];
            let mut known: BTreeSet<&str> = node.inputs.iter().flatten().map(|w| w.src.as_str()).collect();
            known.extend(node.params.values().chain(self.doubtful[from..].iter().map(|x| &x.2)).flat_map(Driver::sources));
            // One that its wires and parameters name already is judged there, with the delay that it may have.
            let more = users.get(&name).into_iter().flatten().filter(|id| !known.contains(id.as_str()) && **id != node.id);
            let more: Vec<String> = more.cloned().collect();
            if !more.is_empty() {
                self.doubtful.push((i, CONTENTS.into(), observed(String::new(), more, BTreeMap::new())));
            }
            open.extend(outside(&self.graph.nodes[i]));
            open.extend(self.doubtful[from..].iter().flat_map(|x| names_outside(&x.2)));
        }
        if !seen.is_empty() && self.live.objects.iter().any(|o| o.consumers.is_none()) {
            self.unknown.extend(seen);
        }
    }

    /// What the host found out about uses from outside of the program: the ids that something in or at an operator of others names, by its name.
    fn users(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut all: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for o in &self.live.objects {
            for path in o.consumers.iter().flatten() {
                let name = local(path, &self.live.root);
                // The use may be deep inside of something that is known only as a whole.
                for at in std::iter::successors(Some(name), |n| n.rsplit_once('/').map(|x| x.0)).filter(|n| !n.is_empty()) {
                    all.entry(at.into()).or_default().insert(self.ids[&o.name].clone());
                    if self.objects.contains_key(at) {
                        break;
                    }
                }
            }
        }
        all
    }

    /// Adds an operator of others with its wires and parameters. One outside of the component is known by its name alone.
    fn add(&mut self, name: &str) {
        let o = self.objects.get(name).copied().filter(|o| self.live.by_logical(o).is_none());
        let id = |n: &str| self.ids.get(local(n, &self.live.root)).cloned().unwrap_or_else(|| format!("{EXTERNAL}{n}"));
        let node = Node {
            id: format!("{EXTERNAL}{name}"),
            name: name.into(),
            class: o.map_or(String::new(), |o| o.class.clone()),
            family: o.map_or(String::new(), |o| family(o, self.t)),
            state_id: None,
            position: [0, 0],
            inputs: o.into_iter().flat_map(Object::wires).map(|w| w.map(|w| Wire { src: id(&w.src), ..w })).collect(),
            params: BTreeMap::new(),
            content: None,
            after: vec![],
            effects: vec![],
        };
        let i = self.graph.nodes.len();
        self.graph.nodes.push(node);
        for (k, d) in o.map_or(vec![], |o| self.drivers(o)) {
            self.judge(i, k, d, true);
        }
    }

    /// The parameters of an operator as the host shows them.
    fn drivers(&self, o: &Object) -> Vec<(String, Driver)> {
        let fields = self.live.fields(o, &self.ids, self.t);
        let one = |(k, v): (String, serde_json::Value)| {
            let d = match LogicalDriver::read(&v)? {
                // A driver would forget the text.
                LogicalDriver::Opaque { raw } => Driver::Opaque { raw },
                l => l.into(),
            };
            Some((k.strip_prefix("par.")?.to_string(), d))
        };
        fields.into_iter().filter_map(one).collect()
    }

    /// Puts a parameter where it belongs: into the graph if it is certain what it reads. `theirs`: nobody else says so if it is not known at all.
    fn judge(&mut self, i: usize, k: String, d: Driver, theirs: bool) {
        let n = &self.graph.nodes[i];
        let code = match &d {
            Driver::Expression { expr, .. } => Some(expr.clone()),
            Driver::Opaque { raw } => match HostDriver::read(raw) {
                Some(HostDriver::Expression { expr } | HostDriver::Bind { expr }) => Some(expr),
                _ => None,
            },
            _ => None,
        };
        let place = format!("{}.{k}", n.id.strip_prefix(EXTERNAL).unwrap_or(&n.id));
        let Some(code) = code else {
            match d {
                Driver::Opaque { .. } if theirs => drop(self.unknown.insert(place)),
                Driver::Opaque { .. } => {}
                Driver::Reference { .. } | Driver::References { .. } if !self.passes_on(&n.class, &n.family, &k) => {
                    self.doubtful.push((i, k, d))
                }
                d => drop(self.graph.nodes[i].params.insert(k, d)),
            }
            return;
        };
        let sure = reads(&n.name, &code);
        let (all, open) = match &sure {
            Some(all) => (all.clone(), false),
            None => named_in(&n.name, &code),
        };
        // Reads of parameters count as such only where nothing else of the operator is read.
        let (mut ids, mut values): (Vec<String>, BTreeMap<String, BTreeSet<String>>) = Default::default();
        let mut whole = BTreeSet::new();
        for (name, params, data) in all {
            let name = local(&name, &self.live.root);
            let id = self.ids.get(name).cloned().unwrap_or_else(|| format!("{EXTERNAL}{name}"));
            values.entry(id.clone()).or_default().extend(params);
            if data {
                whole.insert(id.clone());
            }
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        values.retain(|id, _| !whole.contains(id));
        if open && theirs {
            self.unknown.insert(place);
        }
        let d = observed(code, ids, values);
        if sure.is_some() {
            self.graph.nodes[i].params.insert(k, d);
        } else {
            self.doubtful.push((i, k, d));
        }
    }

    /// Whether it is certain that an operator needs what this parameter names within the frame, or known how far. One that takes only its own
    /// family passes on what that gives. Others may look at a name, a state or a picture of the last frame.
    fn passes_on(&self, class: &str, own: &str, k: &str) -> bool {
        if k == UNDER || self.t.delays(class, k) || self.t.reads(class, k).is_some() {
            return true;
        }
        let known = self.t.catalog.classes.get(class).is_some_and(|c| c.params.contains_key(k));
        known && matches!(self.t.kind(class, k), ParKind::Ref(all) if !all.is_empty() && all.iter().all(|f| f == own))
    }
}

fn observed(expr: String, reads: Vec<String>, values: BTreeMap<String, BTreeSet<String>>) -> Driver {
    Driver::Expression { expr, reads, values, source: "observed".into() }
}

fn names_outside(d: &Driver) -> Vec<String> {
    d.sources().into_iter().filter_map(|id| id.strip_prefix(EXTERNAL)).map(String::from).collect()
}

/// Names of the operators of others that an operator reads.
fn outside(n: &Node) -> Vec<String> {
    let wires = n.inputs.iter().flatten().filter_map(|w| w.src.strip_prefix(EXTERNAL)).map(String::from);
    wires.chain(n.params.values().flat_map(names_outside)).collect()
}

/// Words that reach no operator.
const PLAIN: [&str; 21] = [
    "absTime", "math", "tdu", "abs", "min", "max", "int", "float", "bool", "str", "round", "pow", "len", "if", "else", "and", "or", "not",
    "True", "False", "None",
];
/// What an operator says about itself, after `me`.
const OWN: [&str; 4] = ["time", "digits", "name", "par"];
/// Members that lead from one operator to others.
const LEADS: [&str; 14] =
    ["op", "ops", "parent", "inputs", "outputs", "children", "findChildren", "docked", "dock", "owner", "ext", "mod", "fetch", "storage"];

/// The operators that code names in plain sight, `op('NAME')` and `parent()`, with the parameters that it reads there, and whether it may reach
/// others too. It does not understand the code, so nothing of this is certain.
fn named_in(at: &str, code: &str) -> (Vec<(String, Vec<String>, bool)>, bool) {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    let (mut all, mut open, mut rest, mut before) = (vec![], false, code, ' ');
    while let Some(c) = rest.chars().next() {
        let word = &rest[..rest.find(|c| !part(c)).unwrap_or(rest.len())];
        if let Some((name, after)) = plain_call(at, rest).filter(|_| before != '.') {
            let param = after.strip_prefix(".par.").map(|p| &p[..p.find(|c| !part(c)).unwrap_or(p.len())]).filter(|p| !p.is_empty());
            all.push((name, param.into_iter().map(String::from).collect(), param.is_none()));
            (rest, before) = (after, ')');
        } else if c == '\'' || c == '"' {
            // A text alone names nothing that anybody could be sure of.
            rest = rest[1..].split_once(c).map_or("", |x| x.1);
            before = c;
        } else if word.is_empty() {
            rest = &rest[c.len_utf8()..];
            before = if c == ' ' && before == '.' { '.' } else { c };
        } else {
            rest = &rest[word.len()..];
            let member = rest.strip_prefix('.').map_or("", |r| &r[..r.find(|c| !part(c)).unwrap_or(r.len())]);
            open |= match before {
                '.' => LEADS.contains(&word),
                _ if word == "me" => !OWN.contains(&member),
                _ => !c.is_ascii_digit() && !PLAIN.contains(&word),
            };
            before = 'x';
        }
    }
    (all, open)
}

/// A call at the beginning of `code` that names one operator, and what follows it.
fn plain_call<'c>(at: &str, code: &'c str) -> Option<(String, &'c str)> {
    if let Some(r) = code.strip_prefix("op(") {
        let quote = r.chars().next().filter(|c| "'\"".contains(*c))?;
        let (name, after) = r[1..].split_once(quote)?;
        return Some((called(at, &format!("op('{name}')"))?, after.strip_prefix(')')?));
    }
    let end = code.strip_prefix("parent(")?.find(')')? + "parent(".len() + 1;
    Some((called(at, &code[..end])?, &code[end..]))
}

#[cfg(test)]
#[test]
fn code_is_searched_for_names_and_not_understood() {
    let said = |code: &str| {
        let (all, open) = named_in("box/n", code);
        (
            all.iter()
                .map(|(n, p, d)| format!("{n}{}{}", p.iter().map(|p| format!(".{p}")).collect::<String>(), if *d { "*" } else { "" }))
                .collect::<Vec<_>>()
                .join(" "),
            open,
        )
    };
    for (code, names, open) in [
        ("op('a')[0]*2", "box/a*", false),
        ("op(\"../a\").par.tx + 1", "a.tx", false),
        ("parent().par.Speed * absTime.seconds", "box.Speed", false),
        ("math.sin(absTime.seconds * 2.5) + me.time.frame", "", false),
        ("op('/project1/x')['tx'] if me.digits else 0", "/project1/x*", false),
        ("op(me.fetch('x'))[0]", "", true),
        ("op('a' + str(me.digits))[0]", "", true),
        ("me.inputs[0][0]", "", true),
        ("op('a').op('b')[0]", "box/a*", true),
        ("mod.tools.value()", "", true),
        ("'op(1)'", "", false),
        ("'open", "", false),
        ("", "", false),
    ] {
        assert_eq!(said(code), (names.to_string(), open), "{code}");
    }
}
