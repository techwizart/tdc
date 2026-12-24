//! Direct lowering of the logical program to native operators. No fallback: every value either has a
//! recipe or produces an explicit diagnostic.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::rc::Rc;
use tdc_ir::graph::{
    Content, Driver, ENTER, EXTERNAL, FORMAT, Graph, INSIDE, LEAVE, Node, Origin, OriginMap, ROOT_NAME, Wire, container, is_root, relative,
    valid_name,
};
use tdc_ir::ir::{Atom, Binding, Native, Out, PVal, Program, Rhs, VId};
use tdc_schema::canon::sha256_hex;
use tdc_schema::rules::{ForeignKind, Language, Rule};
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, Span};
use tdc_types::scalar::Lit;
use tdc_types::types::{Extern, Ty};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    Native,
    References,
    Declared,
    /// No restriction: every file of the project, every class, every expression.
    Open,
}

impl Level {
    pub fn name(self) -> &'static str {
        ["native", "references", "declared", "open"][self as usize]
    }
}

/// Manifest entry that permits one foreign file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetRule {
    pub path: String,
    #[serde(default)]
    pub sha256: Option<String>,
    /// Files included by this one. They must be listed too.
    #[serde(default)]
    pub includes: Vec<String>,
}

pub trait Assets {
    fn read(&self, path: &str) -> Res<String>;

    /// A file that is no text, such as a component. `None` if it does not exist.
    fn bytes(&self, path: &str) -> Res<Option<Vec<u8>>> {
        Ok(self.read(path).ok().map(String::into_bytes))
    }
}

impl Assets for BTreeMap<String, String> {
    fn read(&self, path: &str) -> Res<String> {
        self.get(path).cloned().ok_or_else(|| Diagnostic::error("E104", format!("asset {path:?} does not exist")))
    }
}

/// Assets below one directory. Paths stay inside it after symlink resolution.
pub struct Dir(pub std::path::PathBuf);

impl Dir {
    /// Place of a file below the directory.
    fn place(&self, path: &str) -> Res<std::path::PathBuf> {
        let p = std::path::Path::new(path);
        if p.is_absolute() || path.contains('\\') || p.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(Diagnostic::error("E610", format!("asset path {path:?} must be relative and stay inside the project")));
        }
        let io = |e: std::io::Error| Diagnostic::error("E104", format!("cannot read asset {path:?}: {e}"));
        let root = self.0.canonicalize().map_err(io)?;
        let full = root.join(p).canonicalize().map_err(io)?;
        if !full.starts_with(&root) {
            return Err(Diagnostic::error("E610", format!("asset {path:?} resolves outside the project")));
        }
        Ok(full)
    }
}

impl Assets for Dir {
    fn read(&self, path: &str) -> Res<String> {
        let io = |e: std::io::Error| Diagnostic::error("E104", format!("cannot read asset {path:?}: {e}"));
        std::fs::read_to_string(self.place(path)?).map_err(io)
    }

    fn bytes(&self, path: &str) -> Res<Option<Vec<u8>>> {
        match self.place(path) {
            Err(d) if d.code == "E104" && !self.0.join(path).exists() => Ok(None),
            Err(d) => Err(d),
            Ok(p) => std::fs::read(p).map(Some).map_err(|e| Diagnostic::error("E104", format!("cannot read asset {path:?}: {e}"))),
        }
    }
}

pub struct Policy<'a> {
    pub level: Level,
    pub rules: Vec<AssetRule>,
    pub assets: &'a dyn Assets,
}

impl Policy<'_> {
    /// Text of a permitted asset. Checks the manifest and the pinned hash.
    fn asset(&self, path: &str, at: &Span) -> Res<(String, Option<&AssetRule>)> {
        if self.level < Level::Declared {
            return Err(
                Diagnostic::error("E610", format!("policy `{}` does not permit foreign code from {path:?}", self.level.name())).at(at)
            );
        }
        let rule = self.rules.iter().find(|r| r.path == path);
        if rule.is_none() && self.level != Level::Open {
            return Err(Diagnostic::error("E610", format!("{path:?} is not listed in the project manifest")).at(at));
        };
        let text = self.assets.read(path).map_err(|d| d.at(at))?;
        if let Some(h) = rule.and_then(|r| r.sha256.as_ref())
            && *h != sha256_hex(text.as_bytes())
        {
            return Err(Diagnostic::error("E610", format!("{path:?} differs from the hash pinned in the manifest"))
                .at(at)
                .types(h, sha256_hex(text.as_bytes())));
        }
        Ok((text, rule))
    }

    /// Whether the project permits a component from a file, which may hold code. Returns whether the file is there. It must be the one whose
    /// interface was learned.
    fn component(&self, x: &tdc_schema::custom::Tox, at: &Span) -> Res<bool> {
        if self.level < Level::Declared {
            let m = format!("policy `{}` does not permit {:?}, which may hold code", self.level.name(), x.path);
            return Err(Diagnostic::error("E610", m).at(at));
        }
        let rule = self.rules.iter().find(|r| r.path == x.path);
        if rule.is_none() && self.level != Level::Open {
            return Err(Diagnostic::error("E610", format!("{:?} is not listed in the project manifest", x.path)).at(at));
        }
        if let Some(h) = rule.and_then(|r| r.sha256.as_ref()).filter(|h| **h != x.sha256) {
            let m = format!("the interface of {:?} was learned from another file than the one pinned in the manifest", x.path);
            return Err(Diagnostic::error("E610", m).at(at).types(h, &x.sha256));
        }
        let Some(data) = self.assets.bytes(&x.path).map_err(|d| d.at(at))? else { return Ok(false) };
        let now = sha256_hex(&data);
        if now != x.sha256 {
            return Err(Diagnostic::error("E401", format!("{:?} is another file than the one whose interface was learned", x.path))
                .at(at)
                .types(&x.sha256, now)
                .fix(format!("run `tdl schema learn {}`", x.path), None));
        }
        Ok(true)
    }

    /// A shader and everything it includes, main file first. Each file needs its own manifest entry.
    pub fn shader(&self, path: &str, at: &Span) -> Res<Vec<(String, String)>> {
        let mut out: Vec<(String, String)> = vec![];
        let mut open = vec![path.to_string()];
        while let Some(p) = open.pop() {
            if out.iter().any(|x| x.0 == p) {
                continue;
            }
            let (text, rule) = self.asset(&p, at)?;
            for name in includes(&text) {
                if self.level != Level::Open && !rule.is_some_and(|r| r.includes.contains(&name)) {
                    return Err(Diagnostic::error("E610", format!("{p:?} includes undeclared file {name:?}")).at(at));
                }
                open.push(name);
            }
            out.push((p, text));
        }
        Ok(out)
    }
}

/// Files named by `#include` directives. Spaces, comments and line continuations do not hide one.
fn includes(text: &str) -> Vec<String> {
    let text = uncommented(&text.replace("\\\r\n", "").replace("\\\n", ""), false);
    let directive = |l: &str| {
        l.trim()
            .strip_prefix('#')
            .and_then(|l| l.trim_start().strip_prefix("include"))
            .map(|l| l.trim().trim_matches(['"', '<', '>']).to_string())
    };
    text.lines().filter_map(directive).collect()
}

struct Lower<'a> {
    p: &'a Program,
    t: &'a Target,
    policy: &'a Policy<'a>,
    g: Graph,
    map: OriginMap,
    /// Physical source of each logical value.
    phys: BTreeMap<VId, Wire>,
}

/// Name of an operator from the root: one name per component on the way.
fn node_name(id: &str) -> String {
    let Some(home) = container(id) else { return own_name(id, id.split_once('/').map_or(id, |x| x.1)) };
    format!("{}/{}", node_name(home), own_name(id, &id[home.len() + 1..]))
}

fn own_name(id: &str, rel: &str) -> String {
    if is_root(id) {
        return ROOT_NAME.into();
    }
    let rel = rel.strip_suffix("/@").unwrap_or(rel);
    if valid_name(rel) {
        return rel.to_string();
    }
    // Plain segments joined by `_` cannot meet the name of another such path, so they stay readable.
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
    if rel.split('/').all(plain) && !rel.starts_with(|c: char| c.is_ascii_digit()) {
        return rel.replace('/', "_");
    }
    let clean: String = tdc_ir::ir::unescape(rel).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let lead = if clean.starts_with(|c: char| c.is_ascii_digit()) { "n" } else { "" };
    format!("{lead}{clean}_{}", &sha256_hex(id.as_bytes())[..6])
}

/// The operators or components in one network through which `a` reads `b`.
fn siblings<'x>(mut a: &'x str, mut b: &'x str) -> Option<(&'x str, &'x str)> {
    let depth = |x: &str| x.matches("/@/").count();
    while container(a) != container(b) {
        if depth(a) > depth(b) {
            a = container(a)?;
        } else if depth(b) > depth(a) {
            b = container(b)?;
        } else {
            (a, b) = (container(a)?, container(b)?);
        }
    }
    (a != b).then_some((a, b))
}

/// Wires on their way through the borders of components.
#[derive(Default)]
struct Borders {
    /// Per component and side: id of the operator at the border, and what it gets from the other side.
    sides: BTreeMap<(String, &'static str), Vec<(String, Wire)>>,
    /// Family and source of every operator at a border.
    made: BTreeMap<String, (String, Wire)>,
}

impl Borders {
    /// An operator at a border. The same source uses it again.
    fn cross(&mut self, home: &str, side: &'static str, short: &str, kind: &str, from: Wire, at: &str) -> Res<Wire> {
        let id = format!("{home}/{side}/{short}");
        match self.made.get(&id) {
            Some(known) if known.1 == from => {}
            Some(_) => return Err(Diagnostic::error("E202", format!("identifier `{id}` is needed for two connections")).path(at)),
            None => {
                self.made.insert(id.clone(), (kind.into(), from.clone()));
                self.sides.entry((home.into(), side)).or_default().push((id.clone(), from));
            }
        }
        Ok(Wire { src: id, out: 0 })
    }

    /// Leads a wire to an operator in the component `dest`: out of every component on the way, then in.
    fn lead(&mut self, w: &Wire, kind: &str, dest: Option<&str>, at: &str) -> Res<Wire> {
        let within = |c: Option<&str>| c.is_none_or(|c| dest.is_some_and(|d| d == c || d.starts_with(&format!("{c}/"))));
        let part = if w.out > 0 { format!("/{}", w.out) } else { String::new() };
        let short = |id: &str| id.split('/').filter(|s| *s != INSIDE && !s.is_empty()).collect::<Vec<_>>().join("/") + &part;
        let (mut now, mut level) = (w.clone(), container(&w.src));
        while let Some(home) = level.filter(|_| !within(level)) {
            now = self.cross(home, LEAVE, &short(&w.src[home.len() + 1..]), kind, now, at)?;
            level = container(home);
        }
        let mut path = vec![];
        let mut c = dest;
        while c != level {
            path.push(c.expect("the level is around the destination"));
            c = container(c.expect("checked"));
        }
        let source = w.src.strip_prefix(EXTERNAL).unwrap_or_else(|| w.src.split_once('/').map_or(&w.src, |x| x.1));
        for home in path.into_iter().rev() {
            now = self.cross(home, ENTER, &short(source), kind, now, at)?;
        }
        Ok(now)
    }
}

/// Makes the components that ids ask for. A wire cannot cross the border of a component, so it goes through an operator on each side,
/// which gives the component a connector. The same holds for operators that a parameter reads, as far as a wire can carry them, so
/// that the network shows what flows where. Runs last: no optimization needs to know about it.
pub fn components(g: &mut Graph, m: &mut OriginMap, t: &Target) -> Res<()> {
    let mut homes: BTreeMap<String, usize> = BTreeMap::new();
    for (i, n) in g.nodes.iter().enumerate() {
        let mut id = n.id.as_str();
        while let Some(c) = container(id) {
            homes.entry(c.into()).or_insert(i);
            id = c;
        }
    }
    let own = |n: &Node| tdc_ir::graph::is_component(&n.id) && !n.inputs.is_empty();
    for (i, n) in g.nodes.iter().enumerate().filter(|x| own(x.1)) {
        homes.entry(n.id.clone()).or_insert(i);
    }
    if homes.is_empty() || !g.blockers.is_empty() {
        return Ok(());
    }
    let rule = |what: &str, id: &str| {
        let r = t.adapters.lowering.get(what).filter(|r| t.catalog.classes.contains_key(&r.class));
        r.ok_or_else(|| Diagnostic::error("E460", format!("no rule for `{what}`")).path(id).contract(&t.adapters.name))
    };
    let make = |id: &str, class: &str| Node {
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
    };
    let mut origin = |like: &str, id: &str, pass: &str| {
        if let Some(mut o) = m.entries.iter().find(|e| e.physical == like && e.field.is_none()).cloned() {
            (o.physical, o.logical, o.passes, o.inverse) = (id.into(), vec![id.into()], vec![pass.into()], None);
            m.entries.push(o);
        }
    };
    let mut first = vec![];
    for (id, i) in &homes {
        // One with controls was made by the program.
        if let Some(n) = g.node(id) {
            first.push(n.clone());
            continue;
        }
        first.push(make(id, &rule("component", id)?.class));
        origin(&g.nodes[*i].id, id, "lower.component");
    }
    let mut known: BTreeMap<String, (String, String)> =
        g.nodes.iter().map(|n| (n.id.clone(), (n.family.clone(), n.name.clone()))).collect();
    known.extend(g.externals.iter().map(|(n, f)| (format!("{EXTERNAL}{n}"), (f.clone(), n.clone()))));
    // What a component from a file gives at a connector has the family of that connector.
    let from: BTreeMap<String, String> =
        g.nodes.iter().filter(|n| t.tox(&n.class).is_some()).map(|n| (n.id.clone(), n.class.clone())).collect();
    let mut b = Borders::default();
    let mut readers: BTreeMap<String, String> = BTreeMap::new();
    let gives = |w: &Wire| match from.get(&w.src) {
        Some(class) => t.outlet(class, w.out as usize).unwrap_or(""),
        None => known.get(&w.src).map_or("", |k| &k.0),
    };
    // Connectors that the program asks for come first and in its order, those of an outer component before those of an inner one.
    let mut asked: Vec<(String, Vec<Wire>)> = vec![];
    for n in g.nodes.iter_mut().filter(|n| own(n)) {
        asked.push((n.id.clone(), std::mem::take(&mut n.inputs).into_iter().flatten().collect()));
    }
    asked.sort_by_key(|x| x.0.matches("/@").count());
    for (home, wires) in &asked {
        // An optimization may have made two of them one, which needs one connector.
        for w in wires {
            let at = b.lead(w, gives(w), Some(home), home)?;
            readers.entry(at.src).or_insert_with(|| home.clone());
        }
        g.ordered.insert(home.clone());
    }
    for n in &mut g.nodes {
        let dest = container(&n.id).map(String::from);
        let dest = dest.as_deref();
        for w in n.inputs.iter_mut().flatten().filter(|w| container(&w.src) != dest) {
            let kind = gives(w);
            *w = b.lead(w, kind, dest, &n.id)?;
            readers.entry(w.src.clone()).or_insert_with(|| n.id.clone());
        }
        let delayed = t.adapters.classes.get(&n.class).map_or(&[][..], |k| &k.delayed_params);
        for (_, d) in n.params.iter_mut().filter(|p| !delayed.contains(p.0)) {
            // Only an operator inside can be named, so a reader needs a connector of its own component.
            let mut inner = |id: &mut String| -> Res<Option<(String, String)>> {
                let Some((kind, name)) = known.get(id.as_str()) else { return Ok(None) };
                let away = dest.is_some_and(|d| !id.starts_with(&format!("{d}/")));
                if !away || !t.adapters.lowering.contains_key(&format!("enter {kind}")) {
                    return Ok(None);
                }
                let w = b.lead(&Wire { src: id.clone(), out: 0 }, kind, dest, &n.id)?;
                readers.entry(w.src.clone()).or_insert_with(|| n.id.clone());
                *id = w.src.clone();
                Ok(Some((name.clone(), w.src)))
            };
            match d {
                Driver::Reference { target } => drop(inner(target)?),
                Driver::References { targets } => {
                    for t in targets {
                        inner(t)?;
                    }
                }
                Driver::Expression { expr, reads, source } if source == "td-expr" || source == "channel" => {
                    for r in reads {
                        if let Some((old, new)) = inner(r)? {
                            let call = |x: &str| format!("op('{}')", relative(&n.name, x));
                            *expr = expr.replace(&call(&old), &format!("op('{}')", border_name(&new)));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // The references of a component itself were led through borders as well.
    for c in &mut first {
        if let Some(n) = g.nodes.iter().find(|n| n.id == c.id) {
            *c = n.clone();
        }
    }
    // Connectors get their numbers in the order in which the program needs them.
    let mut place: BTreeMap<String, Wire> = BTreeMap::new();
    for ((home, side), list) in &b.sides {
        for (k, (id, _)) in list.iter().enumerate().filter(|_| *side == LEAVE) {
            place.insert(id.clone(), Wire { src: home.clone(), out: k as u32 });
        }
    }
    let outside = |w: &Wire| place.get(&w.src).unwrap_or(w).clone();
    let mut last = vec![];
    for ((home, side), list) in &b.sides {
        for (k, (id, from)) in list.iter().enumerate() {
            if known.contains_key(id) {
                return Err(Diagnostic::error("E202", format!("identifier `{id}` is needed for a connection between components")).path(id));
            }
            let r = rule(&format!("{} {}", if *side == ENTER { "enter" } else { "leave" }, b.made[id].0), id)?;
            let mut n = make(id, &r.class);
            n.name = format!("{}/{}", node_name(home), border_name(id));
            n.params.insert(r.operands["order"].clone(), Driver::Constant { value: json!(k as f64) });
            if *side == LEAVE {
                n.inputs = vec![Some(outside(from))];
            }
            // For notes and explanations it belongs to what is in the component: the source of an output, the reader of an input.
            let like = if *side == LEAVE { from.src.as_str() } else { readers.get(id).map_or("", String::as_str) };
            origin(if known.contains_key(like) { like } else { &g.nodes[homes[home]].id }, id, "lower.component.border");
            last.push(n);
        }
        if *side == ENTER {
            let c = first.iter_mut().find(|c| c.id == *home).expect("made above");
            c.inputs = list.iter().map(|x| Some(outside(&x.1))).collect();
        }
    }
    g.nodes.iter_mut().flat_map(|n| n.inputs.iter_mut().flatten()).for_each(|w| *w = outside(w));
    g.generated
        .extend(homes.into_keys().filter(|h| g.node(h).is_none()).collect::<Vec<_>>().into_iter().chain(last.iter().map(|n| n.id.clone())));
    g.edges.extend(last.iter().map(|n| n.id.clone()));
    g.nodes.retain(|n| !first.iter().any(|f| f.id == n.id));
    first.append(&mut g.nodes);
    first.append(&mut last);
    g.nodes = first;
    arrange(&mut g.nodes);
    g.check(t)?;
    g.check_components()
}

/// Name of an operator at a border: the side and the way to its source. Equal names are found by the check of the graph.
fn border_name(id: &str) -> String {
    let rel = container(id).map_or(id, |home| &id[home.len() + 1..]);
    let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    tdc_ir::ir::unescape(rel).chars().map(plain).collect()
}

/// Columns by distance from the sources, rows in program order. Only new operators use these positions.
fn arrange(nodes: &mut [Node]) {
    let index: BTreeMap<String, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id.clone(), i)).collect();
    let mut needs: Vec<Vec<usize>> = vec![vec![]; nodes.len()];
    for n in nodes.iter() {
        let wires = n.inputs.iter().flatten().map(|w| w.src.as_str());
        for k in wires.chain(n.params.values().flat_map(Driver::sources)).filter(|k| !is_root(k)) {
            if let Some((a, b)) = siblings(&n.id, k)
                && let (Some(a), Some(b)) = (index.get(a), index.get(b))
            {
                needs[*a].push(*b);
            }
        }
    }
    // Longest path by relaxation. A feedback loop would grow for ever, so the number of rounds is bounded.
    let mut column = vec![0usize; nodes.len()];
    for _ in 0..nodes.len().min(64) {
        let mut moved = false;
        for i in 0..nodes.len() {
            let c = needs[i].iter().filter(|j| **j != i).map(|j| column[*j] + 1).max().unwrap_or(0).min(63);
            moved |= c > column[i];
            column[i] = column[i].max(c);
        }
        if !moved {
            break;
        }
    }
    let mut rows = BTreeMap::new();
    for (n, c) in nodes.iter_mut().zip(column) {
        let row = rows.entry((container(&n.id).map(String::from), c)).or_insert(0i64);
        n.position = [240 * c as i64, -150 * *row];
        *row += 1;
    }
}

pub fn lower(p: &Program, t: &Target, policy: &Policy, root: &str, files: BTreeMap<String, String>) -> Res<(Graph, OriginMap)> {
    let g = Graph {
        format: FORMAT.into(),
        target: t.fingerprint(),
        build: t.catalog.build.clone(),
        root: root.into(),
        module: p.module.clone(),
        patch: p.patch.clone(),
        policy: policy.level.name().into(),
        nodes: vec![],
        externals: BTreeMap::new(),
        outputs: vec![],
        unresolved: vec![],
        blockers: vec![],
        pulses: vec![],
        generated: Default::default(),
        edges: Default::default(),
        ordered: Default::default(),
        optimized: None,
    };
    let mut l = Lower { p, t, policy, g, map: OriginMap { files, ..Default::default() }, phys: BTreeMap::new() };
    for b in &p.bindings {
        l.place(b);
    }
    for b in &p.bindings {
        if let Err(d) = l.binding(b) {
            if d.code != "E460" && d.code != "E451" {
                return Err(d);
            }
            l.map.eliminated.push((b.path.clone(), d.message.clone()));
            l.g.blockers.push(*d);
        }
    }
    for (k, o) in &p.outputs {
        l.output(k, o);
    }
    l.g.unresolved.sort();
    l.g.unresolved.dedup();
    l.finish_origins();
    arrange(&mut l.g.nodes);
    if l.g.blockers.is_empty() {
        l.g.check(t)?;
    }
    Ok((l.g, l.map))
}

impl Lower<'_> {
    /// Decides the physical address of a value before any operator is built, so that references may point forward.
    fn place(&mut self, b: &Binding) {
        let src = match &b.rhs {
            Rhs::External(n) => format!("{EXTERNAL}{n}"),
            Rhs::ReadPrev(s) => self.p.states[*s].id.clone(),
            _ => b.path.clone(),
        };
        self.phys.insert(b.id, Wire { src, out: 0 });
    }

    fn unsupported(&self, b: &Binding, what: &str) -> Box<Diagnostic> {
        Diagnostic::error("E460", format!("no native lowering for {what} at {}", b.path))
            .at(&b.origin.span)
            .path(&b.path)
            .contract(&self.t.adapters.name)
    }

    fn wire(&self, v: VId) -> Wire {
        self.phys[&v].clone()
    }

    fn port(&self, p: &tdc_ir::ir::PortRef) -> Wire {
        Wire { src: self.wire(p.node).src, out: p.out }
    }

    fn note(&mut self, s: String) {
        self.g.unresolved.push(s);
    }

    fn push(&mut self, b: &Binding, id: String, class: &str, inputs: Vec<Option<Wire>>, pass: &str) -> Res<usize> {
        let Some(c) = self.t.catalog.classes.get(class) else {
            return Err(self.unsupported(b, &format!("class {class}, which is absent from the catalog,")));
        };
        let i = self.g.nodes.len();
        let contract = self.t.adapters.classes.get(class);
        self.g.nodes.push(Node {
            name: node_name(&id),
            id: id.clone(),
            class: class.into(),
            family: c.family.clone(),
            state_id: contract.is_some_and(|k| k.stateful).then(|| id.clone()),
            position: [240 * i as i64, 0],
            inputs,
            params: BTreeMap::new(),
            content: None,
            after: vec![],
            effects: b.effects.clone(),
        });
        if !matches!(b.rhs, Rhs::Native(_) | Rhs::Foreign { .. }) {
            self.g.generated.insert(id.clone());
        }
        self.origin(b, &id, None, &b.origin, pass);
        Ok(i)
    }

    fn origin(&mut self, b: &Binding, id: &str, field: Option<String>, o: &tdc_syntax::syntax::Origin, pass: &str) {
        self.map.entries.push(Origin {
            physical: id.into(),
            field,
            logical: vec![b.path.clone()],
            spans: vec![o.span.clone()],
            calls: b.calls.clone(),
            macros: o.stack.clone(),
            passes: if b.calls.is_empty() { vec![pass.into()] } else { vec!["inline".into(), pass.into()] },
            inverse: None,
        });
    }

    /// Writes a constant and remembers whether a source literal can absorb a later edit.
    fn set(&mut self, b: &Binding, n: usize, param: &str, a: &Lit, src: Option<&Rc<tdc_syntax::syntax::Origin>>, pass: &str) -> Res<()> {
        if let Lit::Str(s) = a
            && s.starts_with(['=', '~'])
        {
            return Err(Diagnostic::error("E610", format!("string {s:?} for `{param}` would become executable code in a TDXN document"))
                .at(&src.unwrap_or(&b.origin).span));
        }
        let id = self.g.nodes[n].id.clone();
        self.g.nodes[n].params.insert(param.into(), Driver::Constant { value: a.json() });
        self.origin(b, &id, Some(format!("par.{param}")), src.unwrap_or(&b.origin), pass);
        if src.is_some_and(|o| o.stack.is_empty()) {
            self.map.entries.last_mut().expect("just pushed").inverse = Some("unique_literal".into());
        }
        Ok(())
    }

    fn derived(&mut self, b: &Binding, n: usize, param: &str, v: Value, pass: &str) {
        let id = self.g.nodes[n].id.clone();
        self.g.nodes[n].params.insert(param.into(), Driver::Constant { value: v });
        self.origin(b, &id, Some(format!("par.{param}")), &b.origin, pass);
    }

    /// Adds the operator that implements a generic operation in this target. The adapter file names it.
    fn operation(&mut self, b: &Binding, id: String, op: &str, inputs: Vec<Option<Wire>>, pass: &str) -> Res<(usize, Rule)> {
        let rule = self.t.adapters.lowering.get(op).cloned();
        let rule = rule.ok_or_else(|| self.unsupported(b, &format!("operation `{op}`, for which the adapter file has no rule,")))?;
        let n = self.rule(b, id, &rule, inputs, pass)?;
        Ok((n, rule))
    }

    fn rule(&mut self, b: &Binding, id: String, rule: &Rule, inputs: Vec<Option<Wire>>, pass: &str) -> Res<usize> {
        let n = self.push(b, id.clone(), &rule.class, inputs, pass)?;
        for (k, v) in &rule.values {
            self.derived(b, n, k, v.clone(), pass);
        }
        rule.notes.iter().for_each(|m| self.note(format!("{id}: {m}")));
        Ok(n)
    }

    fn atom(&mut self, b: &Binding, i: usize, a: &Atom) -> Res<Wire> {
        match a {
            Atom::Val(v) => Ok(self.wire(*v)),
            Atom::Lit(l, src) => {
                let id = format!("{}/const{i}", b.path);
                let pass = "lower.scalar.constant";
                let (n, r) = self.operation(b, id.clone(), "constant", vec![], pass)?;
                self.set(b, n, &r.operands["value"], l, src.as_ref(), pass)?;
                Ok(Wire { src: id, out: 0 })
            }
        }
    }

    fn math(&mut self, b: &Binding, args: &[&Atom], op: &str, pass: &str) -> Res<(usize, Rule)> {
        let inputs = args.iter().enumerate().map(|(i, a)| self.atom(b, i, a).map(Some)).collect::<Res<_>>()?;
        self.operation(b, b.path.clone(), op, inputs, pass)
    }

    fn scalar(&mut self, b: &Binding, op: &str, args: &[Atom]) -> Res<()> {
        use Atom::{Lit as L, Val};
        match (op, args) {
            ("*", [x @ Val(_), L(k, o)] | [L(k, o), x @ Val(_)]) => {
                let pass = "lower.scalar.mul_const";
                let (n, r) = self.math(b, &[x], "scale", pass)?;
                self.set(b, n, &r.operands["factor"], k, o.as_ref(), pass)
            }
            ("+", [x @ Val(_), L(k, o)] | [L(k, o), x @ Val(_)]) => {
                let pass = "lower.scalar.add_const";
                let (n, r) = self.math(b, &[x], "offset", pass)?;
                self.set(b, n, &r.operands["amount"], k, o.as_ref(), pass)
            }
            // x - k equals x + (-k) exactly; the edited value is not the literal itself.
            ("-", [x @ Val(_), L(Lit::F32(k), _)]) => {
                let pass = "lower.scalar.sub_const";
                let (n, r) = self.math(b, &[x], "offset", pass)?;
                self.derived(b, n, &r.operands["amount"], Lit::F32(-k).json(), pass);
                Ok(())
            }
            ("clamp", [Val(x), L(lo, lo_at), L(hi, hi_at)]) => {
                let pass = "lower.scalar.clamp";
                let (n, r) = self.operation(b, b.path.clone(), "clamp", vec![Some(self.wire(*x))], pass)?;
                self.set(b, n, &r.operands["low"], lo, lo_at.as_ref(), pass)?;
                self.set(b, n, &r.operands["high"], hi, hi_at.as_ref(), pass)
            }
            _ => {
                let (operation, pass) = match (op, args.len()) {
                    ("+", 2) => ("add", "lower.scalar.add"),
                    ("-", 2) => ("subtract", "lower.scalar.sub"),
                    ("*", 2) => ("multiply", "lower.scalar.mul"),
                    ("/", 2) => ("divide", "lower.scalar.div"),
                    ("min", 2) => ("minimum", "lower.scalar.extremum"),
                    ("max", 2) => ("maximum", "lower.scalar.extremum"),
                    ("abs", 1) => ("absolute", "lower.scalar.abs"),
                    ("neg", 1) => ("negate", "lower.scalar.neg"),
                    _ => return Err(self.unsupported(b, &format!("`{op}` with these operands"))),
                };
                self.math(b, &args.iter().collect::<Vec<_>>(), operation, pass).map(|_| ())
            }
        }
    }

    fn binding(&mut self, b: &Binding) -> Res<()> {
        match &b.rhs {
            Rhs::Input(name) => {
                let fam = match &b.ty {
                    Ty::Sig(..) => {
                        self.note(format!("{}: `{name}` is assumed to be the first channel with one sample per tick", b.path));
                        "CHOP".to_string()
                    }
                    Ty::Fam(f) => f.clone(),
                    t => return Err(self.unsupported(b, &format!("an input of type {t}"))),
                };
                let rule = self.t.adapters.inputs.get(&fam).cloned();
                let rule = rule.ok_or_else(|| self.unsupported(b, &format!("an input of family {fam}")))?;
                self.rule(b, b.path.clone(), &rule, vec![], "lower.interface.input").map(|_| ())
            }
            Rhs::External(name) => {
                let fam = match &b.ty {
                    Ty::Fam(f) => f.clone(),
                    Ty::Op(c) => self.t.catalog.classes.get(c).map(|c| c.family.clone()).unwrap_or_default(),
                    _ => return Err(self.unsupported(b, "this external value")),
                };
                self.g.externals.insert(name.clone(), fam);
                self.map.eliminated.push((b.path.clone(), "existing operator outside the managed root; only read".into()));
                Ok(())
            }
            Rhs::Const(l) => match &b.ty {
                Ty::Sig(t, _) if matches!(**t, Ty::F32 | Ty::Unit(_)) => {
                    let pass = "lower.scalar.constant";
                    let (n, r) = self.operation(b, b.path.clone(), "constant", vec![], pass)?;
                    self.derived(b, n, &r.operands["value"], l.json(), pass);
                    Ok(())
                }
                t => Err(self.unsupported(b, &format!("a constant of type {t}"))),
            },
            Rhs::Prim(op, args) if op == "cross" => {
                let [Atom::Val(x), Atom::Val(y), k] = &args[..] else { return Err(self.unsupported(b, "`cross` of these operands")) };
                let wires = vec![Some(self.wire(*x)), Some(self.wire(*y))];
                let (n, r) = self.operation(b, b.path.clone(), "blend", wires, "lower.top.cross")?;
                let param = &r.operands["amount"];
                match k {
                    Atom::Lit(l, o) => self.set(b, n, param, l, o.as_ref(), "lower.top.cross"),
                    Atom::Val(v) => self.signal(b, n, param, *v, &b.origin.clone()),
                }
            }
            Rhs::Prim(op, _) if op == "black-like" => {
                self.map
                    .eliminated
                    .push((b.path.clone(), "state initializer; the start value of the delay operator is unconfirmed".into()));
                Ok(())
            }
            Rhs::Prim(op, args) if op == "channel" => match &args[..] {
                [Atom::Val(v), Atom::Lit(Lit::Int(0), _)] => {
                    let w = self.wire(*v);
                    if !w.src.starts_with(EXTERNAL) {
                        self.origin(b, &w.src, None, &b.origin, "lower.alias");
                    }
                    self.phys.insert(b.id, w);
                    self.map.eliminated.push((b.path.clone(), "alias of the first channel".into()));
                    Ok(())
                }
                _ => Err(self.unsupported(b, "selection of this channel")),
            },
            Rhs::Prim(op, args) => match &b.ty {
                Ty::Sig(t, _) if matches!(**t, Ty::F32 | Ty::Unit(_)) => self.scalar(b, op, args),
                t => Err(self.unsupported(b, &format!("`{op}` of type {t}"))),
            },
            Rhs::Lag { state, input, attack, release } => {
                let x = self.atom(b, 0, input)?;
                let (n, r) = self.operation(b, b.path.clone(), "lag", vec![Some(x)], "lower.state.lag")?;
                self.g.nodes[n].state_id = Some(self.p.states[*state].id.clone());
                self.derived(b, n, &r.operands["attack"], Lit::F32(*attack).json(), "lower.state.lag");
                self.derived(b, n, &r.operands["release"], Lit::F32(*release).json(), "lower.state.lag");
                Ok(())
            }
            Rhs::ReadPrev(s) => {
                let cell = &self.p.states[*s];
                if cell.ty != Ty::Fam("TOP".into()) {
                    return Err(self.unsupported(b, &format!("explicit state of type {}", cell.ty)));
                }
                if self.g.nodes.iter().any(|n| n.id == cell.id) {
                    return Ok(());
                }
                let Some(Atom::Val(next)) = &cell.next else { return Err(self.unsupported(b, "a state without a computed transition")) };
                let init = if let Atom::Val(v) = cell.init { self.p.get(v) } else { None };
                let Some(init) = init.filter(|i| matches!(&i.rhs, Rhs::Prim(op, _) if op == "black-like")) else {
                    return Err(self.unsupported(b, "a state initializer other than `black-like`"));
                };
                // The image that the state is like gives the size, and is shown while the loop is reset.
                let like = match &init.rhs {
                    Rhs::Prim(_, a) => a.first().and_then(|a| if let Atom::Val(v) = a { Some(self.wire(*v)) } else { None }),
                    _ => None,
                };
                let (next, id) = (self.wire(*next).src, cell.id.clone());
                // TouchDesigner shows this input in the first frame, so it has to be black itself.
                let start = match (like, self.t.black().cloned()) {
                    (Some(w), Some(k)) => {
                        let at = format!("{id}/start");
                        let n = self.push(b, at.clone(), &k.class, vec![Some(w)], "lower.state.feedback")?;
                        for (p, v) in &k.values {
                            self.derived(b, n, p, v.clone(), "lower.state.feedback");
                        }
                        Some(Wire { src: at, out: 0 })
                    }
                    (w, _) => w,
                };
                let first = self.map.entries.len();
                let (n, r) = self.operation(b, id.clone(), "frame-delay", vec![start], "lower.state.feedback")?;
                self.map.entries[first].logical.push(init.path.clone());
                let param = &r.operands["source"];
                self.g.nodes[n].params.insert(param.clone(), Driver::Reference { target: next });
                self.origin(b, &id, Some(format!("par.{param}")), &b.origin, "lower.state.feedback");
                Ok(())
            }
            Rhs::Native(n) => self.native(b, n),
            Rhs::Foreign { contract, inputs, uniforms } => self.foreign(b, contract, inputs, uniforms),
            Rhs::Region { .. } => {
                Err(Diagnostic::error("E451", format!("in-tick loop at {} has no native backend", b.path)).at(&b.origin.span).path(&b.path))
            }
            Rhs::Project(..) => Err(self.unsupported(b, "the result of an in-tick loop")),
            Rhs::Argument | Rhs::Forward => Err(self.unsupported(b, "an internal placeholder")),
        }
    }

    /// Connects a dynamic scalar to a parameter: an export, or a channel expression when references are permitted.
    fn signal(&mut self, b: &Binding, n: usize, param: &str, v: VId, at: &tdc_syntax::syntax::Origin) -> Res<()> {
        let src = self.wire(v).src;
        let d = if self.policy.level >= Level::References {
            let read = tdc_types::types::PyAst::Channel(String::new(), "0".into());
            Driver::Expression {
                expr: tdc_ir::contracts::render(&read, &|_| self.src_name(&self.g.nodes[n].name, &src)),
                reads: vec![src],
                source: "channel".into(),
            }
        } else {
            self.note(format!("{}: exporting a channel to `{param}` is not confirmed on a host", self.g.nodes[n].id));
            Driver::Export { source: src, channel: 0 }
        };
        let id = self.g.nodes[n].id.clone();
        self.g.nodes[n].params.insert(param.into(), d);
        self.origin(b, &id, Some(format!("par.{param}")), at, "lower.driver.channel");
        Ok(())
    }

    /// How the operator named `from` calls another one.
    fn src_name(&self, from: &str, id: &str) -> String {
        if is_root(id) {
            return format!("^{}", from.matches('/').count() + 1);
        }
        let to = id.strip_prefix(EXTERNAL).map_or_else(|| node_name(id), str::to_string);
        if to == from && tdc_ir::graph::is_component(id) {
            return ".".into();
        }
        // A component around the operator is its parent under any name, also when somebody renames it or saves it as a file.
        if from.starts_with(&format!("{to}/")) {
            return format!("^{}", from[to.len()..].matches('/').count());
        }
        relative(from, &to)
    }

    /// Refuses operators and parameters that would activate code without a manifest entry.
    fn code(&self, b: &Binding, x: &Native) -> Res<()> {
        let deny = |m: String, at: &Span| {
            Err(Diagnostic::error("E610", m)
                .at(at)
                .path(&b.path)
                .fix("declare the code with `extern` and list its file in the manifest", None))
        };
        if self.policy.level < Level::Declared && self.t.adapters.code.runs_code(&x.class) {
            return deny(
                format!("policy `{}` does not permit {}, which runs user code", self.policy.level.name(), x.class),
                &b.origin.span,
            );
        }
        if !self.t.catalog.classes.contains_key(&x.class) {
            return Ok(());
        }
        for (k, v, at) in &x.params {
            let nothing = match v {
                PVal::KeepObserved | PVal::ResetToDefault => true,
                PVal::Set(Atom::Lit(Lit::Str(s), _)) => s.trim().is_empty(),
                _ => false,
            };
            if !nothing && self.t.loads(&x.class, k) && self.policy.level < Level::Open {
                let m = format!(
                    "policy `{}` does not permit {}.{k}: TouchDesigner would load a file of its own computer, which nobody checked",
                    self.policy.level.name(),
                    x.class
                );
                return Err(Diagnostic::error("E610", m)
                    .at(&at.span)
                    .path(&b.path)
                    .fix("put the file into the project and run `tdl schema learn FILE.tox`", None));
            }
            let kind = self.t.kind(&x.class, k);
            if !matches!(v, PVal::KeepObserved | PVal::ResetToDefault) && self.t.adapters.code.carries_code(&x.class, k, &kind) {
                return deny(format!("{}.{k} holds or selects code that no manifest entry covers", x.class), &at.span);
            }
        }
        Ok(())
    }

    fn native(&mut self, b: &Binding, x: &Native) -> Res<()> {
        self.code(b, x)?;
        let inputs = x.inputs.iter().map(|i| i.as_ref().map(|p| self.port(p))).collect();
        let n = self.push(b, b.path.clone(), &x.class, inputs, "lower.native")?;
        self.g.nodes[n].after = x.after.iter().map(|v| self.wire(*v).src).collect();
        if let Some(f) = self.t.tox(&x.class).cloned() {
            if !self.policy.component(&f, &b.origin.span)? {
                self.note(format!("{}: the file {} is not here; its learned interface was used", b.path, f.path));
            }
            self.derived(b, n, tdc_ir::graph::TOX, Value::String(f.field()), "lower.tox");
        }
        let level = self.t.adapters.capability(&x.class);
        if level == tdc_schema::schema::Capability::KnownSchema {
            self.note(format!("{}: only declared fields of {} are known", b.path, x.class));
        }
        let set: Vec<&str> = x.params.iter().map(|p| p.0.as_str()).collect();
        for (k, v, at) in &x.params {
            self.drive(b, n, &x.class, k, v, at, &set)?;
        }
        Ok(())
    }

    /// Writes one parameter of a node. `set` names all parameters that the program gives to this node.
    #[allow(clippy::too_many_arguments)]
    fn drive(&mut self, b: &Binding, n: usize, class: &str, k: &str, v: &PVal, at: &tdc_syntax::syntax::Origin, set: &[&str]) -> Res<()> {
        let need = |l: Level, what: &str| {
            if self.policy.level >= l {
                Ok(())
            } else {
                Err(Diagnostic::error("E610", format!("policy `{}` does not permit {what} on `{k}`", self.policy.level.name()))
                    .at(&at.span)
                    .path(&b.path))
            }
        };
        let d = match v {
            PVal::Set(Atom::Lit(l, o)) => {
                self.set(b, n, k, l, o.as_ref(), "lower.native")?;
                return Ok(());
            }
            PVal::Set(Atom::Val(v)) => {
                self.signal(b, n, k, *v, at)?;
                return Ok(());
            }
            PVal::Ref(v) => Driver::Reference { target: self.wire(*v).src },
            PVal::Refs(v) => Driver::References { targets: v.iter().map(|v| self.wire(*v).src).collect() },
            PVal::KeepObserved => Driver::KeepObserved,
            PVal::ResetToDefault => Driver::ResetToDefault,
            PVal::TdExpr { reads, body } => {
                need(Level::References, "a generated expression")?;
                let names: BTreeMap<&str, String> =
                    reads.iter().map(|(k, v)| (k.as_str(), self.src_name(&self.g.nodes[n].name, &self.wire(*v).src))).collect();
                let expr = tdc_ir::contracts::render(body, &|k| names[k].clone());
                if let Some(u) = self.unit_selector(class, k)
                    && !set.contains(&u.as_str())
                {
                    self.g.blockers.push(
                        *Diagnostic::error("E313", format!("`{k}` depends on the unit selector `{u}`, which is not set"))
                            .at(&at.span)
                            .path(&b.path),
                    );
                }
                Driver::Expression { expr, reads: reads.iter().map(|r| self.wire(r.1).src).collect(), source: "td-expr".into() }
            }
            PVal::PyExpr { asset, reads, .. } => {
                let (text, _) = self.policy.asset(asset, &at.span)?;
                let expr = text.trim().to_string();
                if expr.is_empty() || expr.contains('\n') || expr.starts_with('=') || !balanced(&expr) {
                    return Err(Diagnostic::error("E622", format!("{asset:?} must hold exactly one Python expression")).at(&at.span));
                }
                self.note(format!("{}: dependencies of {asset:?} are declared, not proven", b.path));
                Driver::Expression { expr, reads: reads.iter().map(|r| self.wire(r.0).src).collect(), source: format!("asset:{asset}") }
            }
            PVal::Bind { target, param } => {
                need(Level::References, "a bind, which generates a reference,")?;
                let target = self.wire(*target).src;
                if target == b.path && param == k {
                    return Err(Diagnostic::error("E410", format!("`{k}` is bound to itself")).at(&at.span));
                }
                Driver::Bind { target, param: param.clone() }
            }
            PVal::Pulse => {
                self.g.pulses.push((b.path.clone(), k.into()));
                return Ok(());
            }
        };
        self.g.nodes[n].params.insert(k.into(), d);
        self.origin(b, &b.path, Some(format!("par.{k}")), at, "lower.native");
        Ok(())
    }

    /// Unit menu that accompanies a parameter, by the naming rule of its declared group.
    fn unit_selector(&self, class: &str, param: &str) -> Option<String> {
        let c = &self.t.catalog.classes[class];
        let g = c.params.get(param)?.group.clone()?;
        // A later block of a sequence has a unit menu of its own.
        let g = match c.params.block(param) {
            Some(b) => g.replacen(&format!("{}0", b.sequence), &format!("{}{}", b.sequence, b.index), 1),
            None => g,
        };
        Some(format!("{g}unit")).filter(|u| c.params.contains_key(u))
    }

    fn foreign(&mut self, b: &Binding, contract: &str, inputs: &[tdc_ir::ir::PortRef], uniforms: &[(String, Vec<PVal>)]) -> Res<()> {
        let e = self.p.externs[contract].clone();
        let Some(kind) = self.t.adapters.foreign.get(&e.kind).cloned() else {
            return Err(self.unsupported(b, &format!("foreign kind `{}`", e.kind)));
        };
        let files = if kind.language == Language::Python {
            vec![(e.asset.clone(), self.policy.asset(&e.asset, &e.span)?.0)]
        } else {
            self.policy.shader(&e.asset, &e.span)?
        };
        let open = interface(&e, &kind, &files.iter().map(|f| f.1.as_str()).collect::<Vec<_>>().join("\n"))?;
        open.into_iter().for_each(|m| self.note(format!("{}: {m}", b.path)));
        files[1..]
            .iter()
            .for_each(|f| self.note(format!("{}: the host must resolve the include {:?}; it is not transferred", b.path, f.0)));
        let text = files[0].1.clone();
        let code = format!("{}/code", b.path);
        let Some(field) = kind.code_param.as_deref() else {
            return Err(self.unsupported(b, &format!("foreign kind `{}`", e.kind)));
        };
        if !self.t.catalog.classes[&e.operator].params.contains_key(field) {
            return Err(Diagnostic::error("E621", format!("{} has no `{field}` parameter in this catalog", e.operator)).at(&e.span));
        }
        let rule = self.t.adapters.uniform_bindings.get(&e.operator);
        if !uniforms.is_empty() {
            let Some(rule) = rule else {
                return Err(Diagnostic::error("E621", format!("no confirmed way to bind uniforms of {}", e.operator))
                    .at(&e.span)
                    .path(&b.path));
            };
            if uniforms.len() > rule.max as usize {
                return Err(Diagnostic::error(
                    "E621",
                    format!("only {} uniform bindings of {} are described, found {}", rule.max, e.operator, uniforms.len()),
                )
                .at(&e.span)
                .path(&b.path));
            }
        }
        let (d, _) = self.operation(b, code.clone(), "text", vec![], "lower.foreign.asset")?;
        self.g.nodes[d].effects = vec![];
        self.g.nodes[d].content = Some(Content { sha256: sha256_hex(text.as_bytes()), text, asset: Some(e.asset.clone()) });
        let wires = inputs.iter().map(|p| Some(self.port(p))).collect();
        let n = self.push(b, b.path.clone(), &e.operator, wires, "lower.foreign.operator")?;
        self.g.nodes[n].params.insert(field.into(), Driver::Reference { target: code });
        self.origin(b, &b.path, Some(format!("par.{field}")), &b.origin, "lower.foreign.operator");
        for (k, v) in &kind.values {
            self.derived(b, n, k, v.clone(), "lower.foreign.operator");
        }
        for (i, (name, parts)) in uniforms.iter().enumerate() {
            let rule = rule.expect("checked above").clone();
            let at = |s: &str| s.replace("{n}", &i.to_string());
            self.derived(b, n, &at(&rule.name_param), json!(name), "lower.foreign.uniform");
            for (a, p) in parts.iter().zip(&rule.value_params) {
                match a {
                    PVal::Set(Atom::Lit(l, o)) => self.set(b, n, &at(p), l, o.as_ref(), "lower.foreign.uniform")?,
                    a => self.drive(b, n, &e.operator, &at(p), a, &b.origin.clone(), &[])?,
                }
            }
            self.note(format!("{}: uniform `{name}` uses {}", b.path, rule.evidence));
        }
        self.note(format!("{}: {} has not been compiled or run by TouchDesigner", b.path, e.asset));
        Ok(())
    }

    fn output(&mut self, k: &str, o: &Out) {
        let mut block = |code: &str, m: String| self.g.blockers.push(*Diagnostic::error(code, m).path(&format!("{}:{k}", self.p.patch)));
        let wires = match o {
            Out::Atom(Atom::Val(v)) => vec![self.phys[v].clone()],
            Out::Port(p) => vec![Wire { src: self.phys[&p.node].src.clone(), out: p.out }],
            Out::Ports(v) => v.iter().map(|x| self.phys[x].clone()).collect(),
            Out::List(_) => {
                block("E460", format!("output `{k}` is a collection without an export strategy; use `(separate-ports ...)`"));
                return;
            }
            Out::Atom(Atom::Lit(..)) | Out::Data(_) => {
                self.map.eliminated.push((format!("{}:{k}", self.p.patch), "static value; nothing to build".into()));
                return;
            }
        };
        self.g.outputs.push((k.into(), wires));
    }

    /// A literal used by several physical fields cannot absorb the edit of one of them.
    fn finish_origins(&mut self) {
        let mut uses: BTreeMap<Span, usize> = BTreeMap::new();
        for e in self.map.entries.iter().filter(|e| e.inverse.is_some()) {
            *uses.entry(e.spans[0].clone()).or_default() += 1;
        }
        for e in &mut self.map.entries {
            if e.inverse.is_some() && uses[&e.spans[0]] > 1 {
                e.inverse = None;
            }
        }
    }
}

fn balanced(s: &str) -> bool {
    let (mut stack, mut quote, mut skip) = (vec![], None, false);
    for c in s.chars() {
        if skip {
            skip = false;
        } else if let Some(q) = quote {
            match c {
                '\\' => skip = true,
                c if c == q => quote = None,
                _ => {}
            }
        } else {
            match c {
                '\'' | '"' => quote = Some(c),
                '#' | ';' => return false,
                '(' | '[' | '{' => stack.push(c),
                ')' | ']' | '}' => {
                    let open = [('(', ')'), ('[', ']'), ('{', '}')].iter().find(|p| p.1 == c).expect("listed").0;
                    if stack.pop() != Some(open) {
                        return false;
                    }
                }
                _ => {}
            }
        }
    }
    stack.is_empty() && quote.is_none()
}

/// Text without comments, so that declarations inside comments do not count. Python strings are emptied too.
fn uncommented(text: &str, python: bool) -> String {
    let mut o = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let end = |s: &str, stop: &str| s.find(stop).unwrap_or(s.len());
        if (python && c == '#') || (!python && rest.starts_with("//")) {
            rest = &rest[end(rest, "\n")..];
        } else if !python && rest.starts_with("/*") {
            rest = rest.get(2 + end(&rest[2..], "*/") + 2..).unwrap_or("");
            o.push(' ');
        } else if python && (c == '\'' || c == '"') {
            let long = c.to_string().repeat(3);
            let quote = if rest.starts_with(&long) { long } else { c.to_string() };
            rest = &rest[quote.len()..];
            while !rest.is_empty() && !rest.starts_with(&quote) {
                let skip = if rest.starts_with('\\') { 2 } else { 1 };
                rest = rest.char_indices().nth(skip).map_or("", |(i, _)| &rest[i..]);
            }
            rest = rest.get(quote.len()..).unwrap_or("");
            o.push_str("''");
        } else {
            o.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    o
}

/// Identifiers, numbers and single punctuation characters.
fn tokens(src: &str) -> Vec<&str> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = vec![];
    let mut rest = src.trim_start();
    while let Some(c) = rest.chars().next() {
        let n = if word(c) { rest.find(|c| !word(c)).unwrap_or(rest.len()) } else { c.len_utf8() };
        out.push(&rest[..n]);
        rest = rest[n..].trim_start();
    }
    out
}

/// Name and type of every declared uniform. Arrays have `[]` after the type, blocks have the type `block`.
fn uniforms(t: &[&str]) -> Vec<(String, String)> {
    let mut out = vec![];
    let at = |i: usize| t.get(i).copied().unwrap_or(";");
    let close = |mut i: usize| {
        while !matches!(at(i), "]" | ";") {
            i += 1;
        }
        i + 1
    };
    for start in (0..t.len()).filter(|i| t[*i] == "uniform") {
        let mut i = start + 1;
        while ["highp", "mediump", "lowp", "readonly", "writeonly", "coherent", "restrict", "volatile"].contains(&at(i)) {
            i += 1;
        }
        let mut ty = at(i).to_string();
        i += 1;
        if at(i) == "{" {
            out.push((ty, "block".into()));
            continue;
        }
        if at(i) == "[" {
            ty += "[]";
            i = close(i);
        }
        loop {
            let name = at(i).to_string();
            i += 1;
            let array = at(i) == "[";
            out.push((name, if array { format!("{ty}[]") } else { ty.clone() }));
            // An initializer may contain commas inside brackets.
            let mut depth = 0;
            while at(i) != ";" && !(at(i) == "," && depth == 0) {
                depth += match at(i) {
                    "(" | "[" | "{" => 1,
                    ")" | "]" | "}" => -1,
                    _ => 0,
                };
                i += 1;
            }
            if at(i) == ";" {
                break;
            }
            i += 1;
        }
    }
    out
}

/// Whether `def entry(...)` at the top level accepts exactly one positional argument. `None`: no such function.
fn takes_one_argument(src: &str, entry: &str) -> Option<bool> {
    let mut at = 0;
    let mut found = None;
    for l in src.split_inclusive('\n') {
        let open = l.strip_prefix("def ").and_then(|r| r.trim_start().strip_prefix(entry)).filter(|r| r.trim_start().starts_with('('));
        if let Some(r) = open {
            found = Some(at + l.len() - r.len() + r.find('(').expect("checked") + 1);
        }
        at += l.len();
    }
    let mut depth = 0;
    let mut parts = vec![String::new()];
    for c in src[found?..].chars() {
        match c {
            ')' if depth == 0 => break,
            ',' if depth == 0 => {
                parts.push(String::new());
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        parts.last_mut().expect("never empty").push(c);
    }
    let (mut most, mut least, mut rest, mut named) = (0, 0, false, false);
    for p in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty() && *p != "/" && !p.starts_with("**")) {
        let optional = p.contains('=');
        if p.starts_with('*') {
            named = true;
            rest |= p.len() > 1;
        } else if named {
            // A required keyword-only argument is never supplied by the host.
            least += if optional { 0 } else { 2 };
        } else {
            most += 1;
            least += usize::from(!optional);
        }
    }
    Some(least <= 1 && (most >= 1 || rest))
}

/// Static comparison of a source file with its declared interface. Returns facts that stay open.
/// Compilation stays a host check.
pub fn interface(e: &Extern, kind: &ForeignKind, text: &str) -> Res<Vec<String>> {
    let bad = |m: String| Err(Diagnostic::error("E621", m).at(&e.span).contract(&format!("extern {}", e.asset)));
    let python = kind.language == Language::Python;
    let src = uncommented(text, python);
    if python {
        let entry = e.entry.as_deref().unwrap_or_default();
        let wrong = |m: String| Err(Diagnostic::error("E622", m).at(&e.span).contract(&format!("extern {}", e.asset)));
        let expected = kind.callbacks.get(entry);
        return match (takes_one_argument(&src, entry), expected) {
            (None, _) => wrong(format!("{:?} does not define callback `{entry}`", e.asset)),
            (Some(false), Some(arg)) => wrong(format!("callback `{entry}` of {:?} must accept one argument, `{arg}`", e.asset)),
            _ => Ok(vec![]),
        };
    }
    if !balanced(&src.replace(['#', ';', '\''], " ")) {
        return bad(format!("{:?} has unbalanced brackets", e.asset));
    }
    let words = tokens(&src);
    if !words.windows(2).any(|w| w == ["void", "main"]) {
        return bad(format!("{:?} has no `void main`", e.asset));
    }
    let declared = uniforms(&words);
    let mut open = vec![];
    for (name, ty) in &e.uniforms {
        let want = match ty {
            Ty::F32 => "float".to_string(),
            Ty::Int => "int".to_string(),
            Ty::Vec(n, _) => format!("vec{n}"),
            t => t.to_string(),
        };
        match declared.iter().find(|d| d.0 == *name) {
            Some((_, t)) if *t == want => {}
            Some((_, t)) => return bad(format!("uniform `{name}` is {t} in {:?}, declared as {want}", e.asset)),
            None => return bad(format!("uniform `{name}` is not declared in {:?}", e.asset)),
        }
        if words.iter().filter(|w| *w == name).count() == 1 {
            open.push(format!("uniform `{name}` is never read by {:?}", e.asset));
        }
    }
    if let Some((n, _)) =
        declared.iter().find(|d| !d.0.starts_with("sTD") && !d.0.starts_with("uTD") && !e.uniforms.iter().any(|u| u.0 == d.0))
    {
        return bad(format!("uniform `{n}` of {:?} is missing from the contract", e.asset));
    }
    for w in words.windows(3).filter(|w| w[0].starts_with("sTD") && w[0].ends_with("Inputs") && w[1] == "[") {
        if w[2].trim_end_matches(['u', 'U']).parse::<usize>().is_ok_and(|n| n >= e.inputs.len()) {
            return bad(format!("{:?} samples input {}, but only {} are declared", e.asset, w[2], e.inputs.len()));
        }
    }
    Ok(open)
}
