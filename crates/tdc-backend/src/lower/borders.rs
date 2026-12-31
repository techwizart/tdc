//! Makes components and leads wires through their borders. Runs after lowering and every optimization.
use super::layout::{arrange, node_name};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::graph::{
    Connectors, Driver, ENTER, EXTERNAL, Graph, INSIDE, LEAVE, NAMED, Node, OriginMap, Wire, container, folder_of, is_component, leaf,
    relative,
};
use tdc_schema::rules::Rule;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res};

/// An operator that a wire or a parameter may read.
struct Known {
    family: String,
    name: String,
    /// Class of a component from a file. What it gives at a connector has the family of that connector.
    file: Option<String>,
}

/// Wires on their way through the borders of components.
struct Borders<'a> {
    t: &'a Target,
    /// Every operator of the program and every external one, by id.
    known: BTreeMap<String, Known>,
    /// The In and Out operators that the program names, per component and side.
    own: BTreeMap<(String, &'static str), (Vec<String>, Connectors)>,
    /// What the program leads to the first connectors of a component, which belong to In operators of its own.
    given: BTreeMap<String, Vec<Option<Wire>>>,
    /// Ids of the operators at the border that are made here, per component and side, in the order of the connectors after those.
    sides: BTreeMap<(String, &'static str), Vec<String>>,
    /// Family of every operator at a border, and what it gets from the other side.
    made: BTreeMap<String, (String, Wire)>,
    /// The first operator that reads each source.
    readers: BTreeMap<String, String>,
    /// Components of the program by the names that they will have, for operators of others in them.
    folders: BTreeMap<String, String>,
    direct: &'a Direct,
}

/// References that no border leads: operator, parameter and place in its list.
type Direct = BTreeSet<(String, String, usize)>;

/// The name that a component of the program gets, with those around it.
fn called(g: &Graph, id: &str) -> String {
    let said = g.node(id).and_then(|n| if let Some(Driver::Constant { value }) = n.params.get(NAMED) { value.as_str() } else { None });
    let own = said.map_or_else(|| leaf(&node_name(id)).to_string(), String::from);
    container(id).map_or(own.clone(), |home| format!("{}/{own}", called(g, home)))
}

/// Replaces an operator in an expression, except where a parameter of it is read. Returns the names of those parameters.
fn lead_data(expr: &mut String, from: &str, to: &str) -> BTreeSet<String> {
    let mut params = BTreeSet::new();
    let mut parts = expr.split(from);
    let mut out = parts.next().unwrap_or_default().to_string();
    for rest in parts {
        match rest.strip_prefix(".par.") {
            Some(p) => {
                params.insert(p.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect());
                out += from;
            }
            None => out += to,
        }
        out += rest;
    }
    *expr = out;
    params
}

impl<'a> Borders<'a> {
    fn new(g: &Graph, t: &'a Target, homes: &BTreeMap<String, usize>, direct: &'a Direct) -> Borders<'a> {
        let file = |class: &String| t.tox(class).map(|_| class.clone());
        let own = |n: &Node| (n.id.clone(), Known { family: n.family.clone(), name: n.name.clone(), file: file(&n.class) });
        let external = |(n, f): (&String, &String)| (format!("{EXTERNAL}{n}"), Known { family: f.clone(), name: n.clone(), file: None });
        let known = g.nodes.iter().map(own).chain(g.externals.iter().map(external)).collect();
        let folders = homes.keys().map(|id| (called(g, id), id.clone())).collect();
        let ids = |c: &Connectors| c.nodes.iter().map(|i| g.nodes[*i].id.clone()).collect();
        let own = g.connectors(t).into_iter().map(|((home, side), c)| ((home.to_string(), side), (ids(&c), c))).collect();
        let (given, sides, made, readers) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        Borders { t, known, own, given, sides, made, readers, folders, direct }
    }

    /// The component in which an operator stands. One of others says that with its name.
    fn home_of(&self, id: &str) -> Option<String> {
        match id.strip_prefix(EXTERNAL) {
            Some(name) => self.folders.get(folder_of(name)).cloned(),
            None => container(id).map(String::from),
        }
    }

    /// The In or Out operators of a component that the program names itself.
    fn owns(&self, home: &str, side: &'static str) -> &[String] {
        self.own.get(&(home.to_string(), side)).map_or(&[], |x| &x.0)
    }

    /// Refuses a wire to a connector that nobody can tell from another one.
    fn told_apart(&self, home: &str, side: &'static str, at: &str) -> Res<()> {
        if self.own.get(&(home.to_string(), side)).is_none_or(|x| x.1.known) { Ok(()) } else { Err(unordered(home, side, at)) }
    }

    /// An operator at a border. The same source uses it again.
    fn cross(&mut self, home: &str, side: &'static str, short: &str, kind: &str, from: Wire, at: &str) -> Res<Wire> {
        let id = format!("{home}/{side}/{short}");
        match self.made.get(&id) {
            Some(known) if known.1 == from => {}
            Some(_) => return Err(Diagnostic::error("E202", format!("identifier `{id}` is needed for two connections")).path(at)),
            // A new one stands after those of the program.
            None if self.own.get(&(home.to_string(), side)).is_some_and(|x| x.1.last.is_none()) => return Err(unordered(home, side, at)),
            None => {
                self.made.insert(id.clone(), (kind.into(), from));
                self.sides.entry((home.into(), side)).or_default().push(id.clone());
            }
        }
        Ok(Wire { src: id, out: 0 })
    }

    /// Leads a wire to the operator `reader` in the component `dest`: out of every component on the way, then in.
    fn lead(&mut self, w: &Wire, kind: &str, dest: Option<&str>, reader: &str) -> Res<Wire> {
        let within = |c: Option<&str>| c.is_none_or(|c| dest.is_some_and(|d| d == c || d.starts_with(&format!("{c}/"))));
        let part = if w.out > 0 { format!("/{}", w.out) } else { String::new() };
        let short = |id: &str| id.split('/').filter(|s| *s != INSIDE && !s.is_empty()).collect::<Vec<_>>().join("/") + &part;
        let first = self.home_of(&w.src);
        let place = match (&first, w.src.strip_prefix(EXTERNAL)) {
            (Some(home), Some(name)) => format!("{home}/{}", leaf(name)),
            _ => w.src.clone(),
        };
        let (mut now, mut level) = (w.clone(), first.as_deref());
        while let Some(home) = level.filter(|_| !within(level)) {
            // An Out operator of the program is the connector already.
            if now.out == 0 && self.owns(home, LEAVE).contains(&now.src) {
                self.told_apart(home, LEAVE, reader)?;
                level = container(home);
                continue;
            }
            now = self.cross(home, LEAVE, &short(&place[home.len() + 1..]), kind, now, reader)?;
            level = container(home);
        }
        // The level is around the destination now.
        let path: Vec<&str> = std::iter::successors(dest, |c| container(c)).take_while(|c| Some(*c) != level).collect();
        let source = w.src.strip_prefix(EXTERNAL).unwrap_or_else(|| w.src.split_once('/').map_or(&w.src, |x| x.1));
        for home in path.into_iter().rev() {
            now = self.cross(home, ENTER, &short(source), kind, now, reader)?;
        }
        self.readers.entry(now.src.clone()).or_insert_with(|| reader.into());
        Ok(now)
    }

    /// Leads the wire of an input. What a component gives at a connector is not known here, unless it comes from a file. Then it has to be what
    /// the reader takes.
    fn lead_input(&mut self, w: &Wire, dest: Option<&str>, reader: &str) -> Res<Wire> {
        let kind = match self.known.get(&w.src) {
            Some(Known { file: Some(class), .. }) => self.t.outlet(class, w.out as usize).unwrap_or("").to_string(),
            Some(k) if k.family == "COMP" => match self.known.get(reader) {
                Some(r) if r.family != "COMP" => r.family.clone(),
                _ => {
                    let m = format!("what {} gives at its output {} is not known, so no connector can be made for it", k.name, w.out);
                    let fix = "put an operator behind it that only passes it on, and name that one";
                    return Err(Diagnostic::error("E460", m).path(reader).fix(fix, None));
                }
            },
            Some(k) => k.family.clone(),
            None => String::new(),
        };
        self.lead(w, &kind, dest, reader)
    }

    /// Leads the operator that a parameter of `reader` names. Returns its name and the id that stands for it now, or nothing if it stays.
    /// Only an operator inside can be named, so a reader needs a connector of its own component.
    fn lead_named(&mut self, id: &mut String, reader: &str) -> Res<Option<(String, String)>> {
        let Some(Known { family, name, .. }) = self.known.get(id.as_str()) else { return Ok(None) };
        let dest = container(reader);
        let home = self.home_of(id);
        let inside = |d: &str| home.as_deref().is_some_and(|h| h == d || h.starts_with(&format!("{d}/")));
        let away = dest.is_some_and(|d| !id.starts_with(&format!("{d}/")) && !inside(d));
        if !away || !self.t.adapters.lowering.contains_key(&format!("enter {family}")) {
            return Ok(None);
        }
        let (kind, name) = (family.clone(), name.clone());
        *id = self.lead(&Wire { src: id.clone(), out: 0 }, &kind, dest, reader)?.src;
        Ok(Some((name, id.clone())))
    }

    /// Leads what the parameter `param` of the operator `reader`, named `at`, reads.
    fn lead_driver(&mut self, param: &str, d: &mut Driver, reader: &str, at: &str) -> Res<()> {
        let direct = |i: usize| self.direct.contains(&(reader.into(), param.into(), i));
        match d {
            Driver::Reference { .. } if direct(0) => {}
            Driver::Reference { target } => drop(self.lead_named(target, reader)?),
            Driver::References { targets } => {
                let led: Vec<&mut String> = targets.iter_mut().enumerate().filter(|x| !direct(x.0)).map(|x| x.1).collect();
                for t in led {
                    self.lead_named(t, reader)?;
                }
            }
            Driver::Expression { expr, reads, values, source } if source == "td-expr" || source == "channel" => {
                // An operator at the border gives the same data, but it has not the same parameters. Those are read where they are.
                let mut also: Vec<(String, BTreeSet<String>)> = vec![];
                for r in reads.iter_mut().filter(|r| !values.contains_key(*r)) {
                    let outside = r.clone();
                    if let Some((old, new)) = self.lead_named(r, reader)? {
                        let (from, to) = (format!("op('{}')", relative(at, &old)), format!("op('{}')", border_name(&new)));
                        let params = lead_data(expr, &from, &to);
                        if !params.is_empty() {
                            also.push((outside, params));
                        }
                    }
                }
                for (id, params) in also {
                    if !reads.contains(&id) {
                        reads.push(id.clone());
                    }
                    values.insert(id, params);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Leads all wires and parameters of the graph that cross a border.
    fn lead_all(&mut self, g: &mut Graph) -> Res<()> {
        // Connectors that the program asks for come first and in its order, those of an outer component before those of an inner one.
        let mut asked: Vec<(String, Vec<Option<Wire>>)> = vec![];
        for n in g.nodes.iter_mut().filter(|n| has_connectors(n)) {
            asked.push((n.id.clone(), std::mem::take(&mut n.inputs)));
        }
        asked.sort_by_key(|x| x.0.matches("/@").count());
        for (home, wires) in asked {
            let first = self.owns(&home, ENTER).to_vec();
            if wires.iter().take(first.len()).any(Option::is_some) {
                self.told_apart(&home, ENTER, &home)?;
            }
            for (k, w) in wires.iter().enumerate() {
                match (first.get(k), w) {
                    (Some(id), Some(w)) => {
                        let kind = self.known[id].family.clone();
                        let w = self.lead(w, &kind, container(&home), &home)?;
                        self.given.entry(home.clone()).or_insert_with(|| vec![None; first.len()])[k] = Some(w);
                    }
                    // An optimization may have made two of them one, which needs one connector.
                    (None, Some(w)) => drop(self.lead_input(w, Some(&home), &home)?),
                    _ => {}
                }
            }
            g.ordered.insert(home);
        }
        for Node { id, name, class, inputs, params, .. } in &mut g.nodes {
            let dest = container(id);
            for w in inputs.iter_mut().flatten() {
                if self.home_of(&w.src).as_deref() != dest {
                    *w = self.lead_input(w, dest, id)?;
                }
            }
            for (p, d) in params.iter_mut().filter(|p| !self.t.delays(class, p.0)) {
                self.lead_driver(p, d, id, name)?;
            }
        }
        Ok(())
    }

    /// The output of a component behind which each operator at its border stands. Connectors get their numbers in the order in which the
    /// program needs them.
    fn outlets(&self) -> BTreeMap<String, Wire> {
        let homes: BTreeSet<&String> = self.own.keys().chain(self.sides.keys()).filter(|x| x.1 == LEAVE).map(|x| &x.0).collect();
        let numbered = |home: &'_ &String| {
            let made = self.sides.get(&(home.to_string(), LEAVE)).into_iter().flatten();
            let all: Vec<String> = self.owns(home, LEAVE).iter().chain(made).cloned().collect();
            let home = home.to_string();
            all.into_iter().enumerate().map(move |(k, id)| (id, Wire { src: home.clone(), out: k as u32 }))
        };
        homes.iter().flat_map(numbered).collect()
    }

    /// The operator with this id at a border, for the connector `k`. Its input is still open.
    fn operator(&self, id: &str, home: &str, side: &str, k: usize) -> Res<Node> {
        if self.known.contains_key(id) {
            return Err(Diagnostic::error("E202", format!("identifier `{id}` is needed for a connection between components")).path(id));
        }
        let r = rule(self.t, &format!("{} {}", if side == ENTER { "enter" } else { "leave" }, self.made[id].0), id)?;
        let mut n = new_node(self.t, id, &r.class);
        n.name = format!("{}/{}", node_name(home), border_name(id));
        let after = self.own.get(&(home.to_string(), if side == ENTER { ENTER } else { LEAVE })).and_then(|x| x.1.last);
        let after = after.map_or(0.0, |last| last.floor() + 1.0);
        n.params.insert(r.operands["order"].clone(), Driver::Constant { value: json!(after + k as f64) });
        Ok(n)
    }
}

/// Whether the program gives this component connectors.
fn has_connectors(n: &Node) -> bool {
    is_component(&n.id) && !n.inputs.is_empty()
}

fn unordered(home: &str, side: &str, at: &str) -> Box<Diagnostic> {
    let kind = if side == ENTER { "In" } else { "Out" };
    let m = format!("the order of the {kind} operators in {home} is not known, so nobody can say which connector belongs to which");
    Diagnostic::error("E320", m).path(at).fix("give each one a constant `:connectorder` of its own, such as 0.0 and 1.0", None)
}

fn rule<'t>(t: &'t Target, what: &str, id: &str) -> Res<&'t Rule> {
    let r = t.adapters.lowering.get(what).filter(|r| t.catalog.classes.contains_key(&r.class));
    r.ok_or_else(|| Diagnostic::error("E460", format!("no rule for `{what}`")).path(id).contract(&t.adapters.name))
}

fn new_node(t: &Target, id: &str, class: &str) -> Node {
    Node {
        id: id.into(),
        name: node_name(id),
        class: class.into(),
        family: t.catalog.classes[class].family.clone(),
        state_id: None,
        position: [0, 0],
        inputs: vec![],
        params: BTreeMap::new(),
        content: None,
        after: vec![],
        effects: vec![],
    }
}

/// Gives a new operator the origin of the operator `like`.
fn copy_origin(m: &mut OriginMap, like: &str, id: &str, pass: &str) {
    if let Some(mut o) = m.entries.iter().find(|e| e.physical == like && e.field.is_none()).cloned() {
        (o.physical, o.logical, o.passes, o.inverse) = (id.into(), vec![id.into()], vec![pass.into()], None);
        m.entries.push(o);
    }
}

/// Every component that ids ask for, with the first operator that needs it.
fn homes(g: &Graph) -> BTreeMap<String, usize> {
    let mut homes = BTreeMap::new();
    for (i, n) in g.nodes.iter().enumerate() {
        for c in std::iter::successors(container(&n.id), |c| container(c)) {
            homes.entry(c.into()).or_insert(i);
        }
    }
    for (i, n) in g.nodes.iter().enumerate().filter(|x| has_connectors(x.1)) {
        homes.entry(n.id.clone()).or_insert(i);
    }
    homes
}

/// Makes the components that ids ask for. A wire cannot cross the border of a component, so it goes through an operator on each side,
/// which gives the component a connector. The same holds for operators that a parameter reads, as far as a wire can carry them, so
/// that the network shows what flows where, unless the program names them in `direct`. Runs last: no optimization needs to know about it.
pub fn components(g: &mut Graph, m: &mut OriginMap, t: &Target, direct: &Direct) -> Res<()> {
    let homes = homes(g);
    if homes.is_empty() || !g.blockers.is_empty() {
        return Ok(());
    }
    // One with controls was made by the program.
    let mut made = BTreeMap::new();
    for (id, i) in homes.iter().filter(|(id, _)| g.node(id).is_none()) {
        made.insert(id.clone(), new_node(t, id, &rule(t, "component", id)?.class));
        copy_origin(m, &g.nodes[*i].id, id, "lower.component");
    }
    let mut b = Borders::new(g, t, &homes, direct);
    b.lead_all(g)?;
    // Those of the program are taken only now, because their references were led through borders as well.
    let mut first: Vec<Node> = homes.keys().map(|id| made.remove(id).or_else(|| g.node(id).cloned()).expect("one of both")).collect();

    let outlets = b.outlets();
    // Only a wire that leaves the component goes through its connector. A neighbour reads the Out operator itself.
    let outside = |w: &Wire, reader: &str| outlets.get(&w.src).filter(|_| container(&w.src) != container(reader)).unwrap_or(w).clone();
    let mut last = vec![];
    for ((home, side), list) in &b.sides {
        for (k, id) in list.iter().enumerate() {
            let mut n = b.operator(id, home, side, k)?;
            let from = &b.made[id].1;
            // For notes and explanations it belongs to what is in the component: the source of an output, the reader of an input.
            let like = if *side == LEAVE {
                n.inputs = vec![Some(outside(from, id))];
                from.src.as_str()
            } else {
                b.readers.get(id).map_or("", String::as_str)
            };
            copy_origin(m, if b.known.contains_key(like) { like } else { &g.nodes[homes[home]].id }, id, "lower.component.border");
            last.push(n);
        }
    }
    for c in &mut first {
        let own = b.given.remove(&c.id).unwrap_or_else(|| vec![None; b.owns(&c.id, ENTER).len()]);
        let made = b.sides.get(&(c.id.clone(), ENTER)).into_iter().flatten().map(|id| Some(b.made[id].1.clone()));
        c.inputs = own.into_iter().chain(made).map(|w| w.map(|w| outside(&w, &c.id))).collect();
        c.inputs.truncate(c.inputs.iter().rposition(Option::is_some).map_or(0, |i| i + 1));
    }
    for Node { id, inputs, .. } in &mut g.nodes {
        inputs.iter_mut().flatten().for_each(|w| *w = outside(w, id));
    }

    let borders = || last.iter().map(|n| n.id.clone());
    g.generated.extend(homes.keys().filter(|h| !b.known.contains_key(*h)).cloned().chain(borders()));
    g.edges.extend(borders());
    g.nodes.retain(|n| !homes.contains_key(&n.id));
    g.nodes = first.into_iter().chain(std::mem::take(&mut g.nodes)).chain(last).collect();
    arrange(&mut g.nodes);
    g.settle_names()?;
    g.check(t)?;
    g.check_components()
}

/// Name of an operator at a border: the side and the way to its source. Equal names are found by the check of the graph.
fn border_name(id: &str) -> String {
    let rel = container(id).map_or(id, |home| &id[home.len() + 1..]);
    let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    tdc_ir::ir::unescape(rel).chars().map(plain).collect()
}
