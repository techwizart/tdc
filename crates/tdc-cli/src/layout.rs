//! Places the operators of a program for reading, and derives notes from the comments of its source.
//!
//! Each network is read where it is written: in the definition or component whose bindings became its operators, in whatever file that is. A comment
//! or an empty line begins a block there, and the comment is its note. A name with many operators, such as `l1 (leg ...)` or a filled component, is
//! a block of its own. Where no comment stands, the one before the definition speaks, and then the names.
use crate::compiler::Native;
use crate::diag::Span;
use crate::graph::{Node, UNDER, border, container, is_root, leaf};
use crate::lsp::tree::{self, Item, Shape};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use tdc_layout::{Edge, Graph, Group, Header, Kind, Measure, Node as Box, PAD, arrange, insert, measure};

/// Room for a title, and the least width of a note. A letter takes about 11 units and a line 26, at the font size that the host sets.
const TITLE: i64 = 60;
const WIDTH: i64 = 420;
const LETTER: i64 = 11 * 26;
/// Space between an operator and a text that supports it.
const SUPPORT: i64 = 20;
/// An instance with at least this many operators is a block of its own.
const LARGE: usize = 8;
const COLORS: [[f64; 3]; 8] = [
    [0.20, 0.32, 0.45],
    [0.38, 0.27, 0.18],
    [0.20, 0.38, 0.28],
    [0.38, 0.22, 0.34],
    [0.40, 0.36, 0.18],
    [0.24, 0.26, 0.42],
    [0.20, 0.38, 0.40],
    [0.32, 0.32, 0.32],
];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Note {
    /// Stays the same between runs, so that a note is updated and not added again.
    pub key: String,
    pub title: String,
    pub text: String,
    /// Left, bottom, width, height.
    #[serde(rename = "box")]
    pub area: [i64; 4],
    pub color: [f64; 3],
    /// Name of the component that shows it, empty for the root.
    #[serde(rename = "in", skip_serializing_if = "String::is_empty")]
    pub home: String,
    /// The operators in it, by logical id.
    #[serde(skip)]
    members: Vec<String>,
}

/// What TouchDesigner docks at operators, such as the DATs of a shader, by logical id: left and top from that of the operator, width and height.
pub type Docked = BTreeMap<String, Vec<[i64; 4]>>;

/// Left lower corner per logical id.
pub type Places = BTreeMap<String, [i64; 2]>;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Layout {
    /// Lower left corner per logical id.
    pub positions: Places,
    pub notes: Vec<Note>,
}

#[derive(Default)]
struct Block {
    key: String,
    title: String,
    text: String,
    /// Blocks with the same kind have the same color.
    kind: String,
    nodes: Vec<usize>,
    /// A comment speaks here, and not only names.
    said: bool,
}

/// First sentence and the rest. A first sentence that is too long for a title stays in the text.
fn split(comment: &str, fallback: &str) -> (String, String) {
    let end =
        comment.char_indices().find(|(i, c)| (*c == '.' || *c == ':') && comment[i + 1..].chars().next().is_none_or(char::is_whitespace));
    match end.map_or(comment.len(), |e| e.0) {
        0 => (fallback.into(), String::new()),
        n if n <= 64 => (comment[..n].into(), comment[(n + 1).min(comment.len())..].trim().into()),
        _ => (fallback.into(), comment.into()),
    }
}

/// The operators of one network, with their numbers in the program.
type Members<'a> = Vec<(usize, &'a Node)>;

/// What stands before an item of a form: the comment lines directly above it, or an empty text for an empty line. `None` where neither is.
fn before(text: &str, form: &Item, i: usize) -> Option<String> {
    let from = if i == 0 { form.start + 1 } else { form.items[i - 1].end };
    let mut lines: Vec<&str> = text[from..form.items[i].start].split('\n').collect();
    lines.pop();
    // A comment behind the item before belongs to that one, and the first one of a list may follow its bracket.
    let lines = lines.get(usize::from(i > 0)..).unwrap_or_default();
    let mut said: Vec<&str> = lines.iter().rev().map(|l| l.trim()).take_while(|l| l.starts_with(';')).collect();
    said.reverse();
    let said = said.iter().map(|l| l.trim_start_matches(';').trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    (!said.is_empty() || i > 0 && lines.iter().any(|l| l.trim().is_empty())).then_some(said)
}

/// Where an operator is written, seen from its network.
#[derive(Clone)]
struct Place<'a> {
    /// File, and the start of the definition or the component around it.
    scope: (&'a str, usize),
    /// Start of its section and of itself.
    at: (usize, usize),
    /// Name and comment of the definition.
    name: &'a str,
    doc: String,
    /// The definition is about this network, and not about one around it.
    own: bool,
    /// The comment of the section.
    comment: String,
}

/// Where everything comes from, as the compiler noted it.
struct Source<'a> {
    files: BTreeMap<&'a str, (&'a str, Vec<Item>)>,
    /// The places of each operator, from the patch down to the form that makes it: calls, uses of macros, and the form.
    ways: BTreeMap<&'a str, Vec<&'a Span>>,
    /// Number of operators in and under each part of an id.
    size: BTreeMap<&'a str, usize>,
}

impl<'a> Source<'a> {
    fn new(n: &'a Native) -> Source<'a> {
        let files = n.logical.texts.iter().map(|(f, t)| (f.as_str(), (t.as_str(), tree::read(t)))).collect();
        let (mut ways, mut size) = (BTreeMap::new(), BTreeMap::new());
        for o in n.origins.entries.iter().filter(|o| o.field.is_none()) {
            ways.entry(o.physical.as_str()).or_insert_with(|| o.calls.iter().chain(&o.macros).chain(o.spans.first()).collect());
        }
        for x in &n.graph.nodes {
            let ends = x.id.match_indices('/').map(|m| m.0).chain([x.id.len()]);
            ends.for_each(|e| *size.entry(&x.id[..e]).or_default() += 1);
        }
        Source { files, ways, size }
    }

    fn place(&self, s: &'a Span) -> Option<Place<'a>> {
        let (text, items) = self.files.get(s.file.as_str())?;
        let around = tree::chain(items, s.start);
        let def = around.first()?;
        let component = around.iter().rposition(|x| x.head(text) == Some("component"));
        // The comment of a definition is about the component that it gives, and not about one that it only binds.
        let own = component.is_none_or(|c| around[..c].iter().all(|x| x.shape != Shape::Vector && x.head(text) != Some("component")));
        let (mut section, mut comment) = (0, String::new());
        for form in &around[component.unwrap_or(0)..] {
            let i = form.items.iter().rposition(|x| x.start <= s.start)?;
            if let Some((k, said)) = (0..=i).rev().find_map(|k| Some((k, before(text, form, k)?))) {
                (section, comment) = (form.items[k].start, said);
            }
            // The first vector holds the bindings. What is deeper belongs to one of them.
            if form.shape == Shape::Vector {
                break;
            }
        }
        let name = def.items.get(1).map_or("", |n| n.text(text));
        let doc = tree::comment_before(text, def.start).split_whitespace().collect::<Vec<_>>().join(" ");
        Some(Place { scope: (&s.file, around[component.unwrap_or(0)].start), at: (section, s.start), name, doc, own, comment })
    }
}

/// What one name of the program stands for in a network: an operator, a component, or all operators that a function or macro made.
struct Unit<'a> {
    name: &'a str,
    nodes: Vec<usize>,
    place: Place<'a>,
    /// The definition that made it.
    made: Option<Place<'a>>,
    large: bool,
}

/// Units of one network in the order of the source, and the operators that the compiler added.
fn units<'a>(source: &Source<'a>, members: &Members<'a>, home: Option<&Node>) -> (Vec<Unit<'a>>, Vec<usize>) {
    let from = |id: &str| home.map_or_else(|| id.find('/').map_or(0, |i| i + 1), |h| h.id.len() + 1);
    let (mut by, mut loose): (BTreeMap<&str, Members>, _) = (BTreeMap::new(), vec![]);
    for &(i, x) in members {
        let from = from(&x.id);
        let name = x.id[from..].split('/').next().unwrap_or_default();
        if border(&x.id).is_some() || !source.ways.contains_key(x.id.as_str()) {
            loose.push(i);
        } else {
            by.entry(&x.id[..from + name.len()]).or_default().push((i, x));
        }
    }
    let way = |x: &'a Node| source.ways[x.id.as_str()].as_slice();
    // What all of them have in common leads to this network. The place after that is inside of it.
    let mut all = by.values().flatten().map(|x| way(x.1));
    let first = all.next().unwrap_or_default();
    let common = |a: usize, w: &[&Span]| first[..a].iter().zip(&w[..w.len() - 1]).take_while(|(a, b)| a == b).count();
    let depth = all.fold(first.len().saturating_sub(1), common);
    let mut scopes: BTreeMap<(&str, usize), usize> = BTreeMap::new();
    let mut found = vec![];
    for (id, v) in by {
        let nodes: Vec<usize> = v.iter().map(|x| x.0).collect();
        let places: Vec<Place> = v.iter().filter_map(|x| source.place(way(x.1)[depth])).collect();
        // Each name has one vote, because a function may make any number of operators.
        places.iter().map(|p| p.scope).collect::<BTreeSet<_>>().into_iter().for_each(|s| *scopes.entry(s).or_default() += 1);
        let made = v.iter().find_map(|x| source.place(way(x.1).get(depth + 1)?));
        found.push((id, nodes, places, made));
    }
    // A function that a macro calls is written elsewhere, but its neighbours tell the place.
    let most = scopes.iter().max_by_key(|x| *x.1).map(|x| *x.0);
    let rank = |p: &Place<'a>| (Some(p.scope) != most, p.scope, p.at);
    let mut out = vec![];
    for (id, nodes, places, made) in found {
        match places.into_iter().min_by_key(rank) {
            Some(place) => {
                out.push(Unit { name: id.rsplit('/').next().unwrap_or(id), nodes, place, made, large: source.size[id] >= LARGE })
            }
            None => loose.extend(nodes),
        }
    }
    out.sort_by_key(|u| rank(&u.place));
    (out, loose)
}

/// Texts and tables that only one operator reads, such as the code of a shader or a callback, with that operator. They have no wires, so nothing but their
/// reader says where they belong. `text` tells which operators hold one.
fn supports(n: usize, edges: &[Edge], text: impl Fn(usize) -> bool) -> BTreeMap<usize, usize> {
    let (mut wired, mut readers) = (vec![false; n], vec![BTreeSet::new(); n]);
    for e in edges {
        if e.kind == Kind::Reference {
            readers[e.from].insert(e.to);
        } else {
            (wired[e.from], wired[e.to]) = (true, true);
        }
    }
    let one = |i: usize| Some((i, *readers[i].first().filter(|_| readers[i].len() == 1 && !wired[i] && text(i))?));
    // Not in a chain, where nobody could say which one leads.
    (0..n).filter_map(one).filter(|(_, r)| !text(*r)).collect()
}

/// Where such a text stands, seen from the corner of its reader: below it. Several stand one below the other.
fn below(reader: [i64; 2]) -> [i64; 2] {
    [0, reader[1] + SUPPORT]
}

/// The names of units, as many as fit into a title.
fn names(units: &[&Unit]) -> String {
    let mut out = units[0].name.to_string();
    for (k, u) in units.iter().enumerate().skip(1) {
        if out.len() + u.name.len() > 40 {
            return format!("{out} and {} more", units.len() - k);
        }
        out += ", ";
        out += u.name;
    }
    out
}

/// Divides units that no comment holds together, so that data never leaves a part and comes back to it: the first and the last step of a network
/// are not one thing.
fn steps<'u, 'a>(units: Vec<&'u Unit<'a>>, uses: &[BTreeSet<usize>]) -> Vec<Vec<&'u Unit<'a>>> {
    let of = |part: &[&Unit]| part.iter().flat_map(|u| u.nodes.iter().copied()).collect::<BTreeSet<usize>>();
    // Whether something in `to` needs something in `from`, by way of others.
    let around = |from: &BTreeSet<usize>, to: &BTreeSet<usize>| {
        let mut next: Vec<usize> = to.iter().flat_map(|i| &uses[*i]).copied().filter(|i| !from.contains(i) && !to.contains(i)).collect();
        let mut seen: BTreeSet<usize> = next.iter().copied().collect();
        while let Some(i) = next.pop() {
            if uses[i].iter().any(|j| from.contains(j)) {
                return true;
            }
            next.extend(uses[i].iter().copied().filter(|j| !to.contains(j) && seen.insert(*j)));
        }
        false
    };
    let mut out: Vec<Vec<&Unit>> = vec![];
    for u in units {
        let own = of(&[u]);
        match out.iter_mut().find(|p| !around(&of(p), &own) && !around(&own, &of(p))) {
            Some(part) => part.push(u),
            None => out.push(vec![u]),
        }
    }
    out
}

/// Blocks of one network: the root, or the inside of the component `home`.
fn blocks<'a>(
    source: &Source<'a>,
    uses: &[BTreeSet<usize>],
    divided: bool,
    texts: &BTreeMap<usize, usize>,
    members: &Members<'a>,
    home: Option<&Node>,
) -> Vec<Block> {
    let (units, loose) = units(source, members, home);
    let mut out: Vec<Block> = vec![];
    // The definition around a block that no comment is about yet.
    let mut silent: Vec<(usize, &Place)> = vec![];
    for section in units.chunk_by(|a, b| (a.place.scope, a.place.at.0) == (b.place.scope, b.place.at.0)) {
        let place = &section[0].place;
        // Components under one comment stay together. Otherwise what is large has a block of its own.
        let together = !place.comment.is_empty() && section.iter().all(|u| u.large && u.nodes.len() == 1);
        let (large, rest): (Vec<&Unit>, Vec<&Unit>) = section.iter().partition(|u| u.large && !together);
        // What a comment is about stays together, unless `divided`. The first part keeps the comment.
        let parts = if divided || place.comment.is_empty() { steps(rest, uses) } else { vec![rest] };
        for (k, rest) in parts.into_iter().filter(|r| !r.is_empty()).enumerate() {
            if place.comment.is_empty() {
                silent.push((out.len(), place));
            }
            let comment = if k == 0 { place.comment.as_str() } else { "" };
            let (title, text) = split(comment, &names(&rest));
            let nodes = rest.iter().flat_map(|u| u.nodes.iter().copied()).collect();
            out.push(Block { key: format!("part:{}", rest[0].name), title, text, nodes, said: !comment.is_empty(), ..Block::default() });
        }
        for u in large {
            let (title, text) = match &u.made {
                // The comment of several is not the title of one of them.
                _ if section.len() == 1 && !place.comment.is_empty() => split(&place.comment, u.name),
                Some(m) if !m.doc.is_empty() => {
                    let (t, text) = split(&m.doc, m.name);
                    (format!("{}: {t}", u.name), text)
                }
                made => {
                    silent.push((out.len(), &u.place));
                    let made = made.as_ref().filter(|m| m.name != u.name);
                    (made.map_or(u.name.into(), |m| format!("{}: {}", u.name, m.name)), String::new())
                }
            };
            let kind = u.made.as_ref().map_or(String::new(), |m| format!("{} {}", m.scope.0, m.name));
            let said = section.len() == 1 && !place.comment.is_empty() || u.made.as_ref().is_some_and(|m| !m.doc.is_empty());
            out.push(Block { key: u.name.into(), title, text, kind, nodes: u.nodes.clone(), said });
        }
    }
    let label = home.map(|h| h.name.rsplit('/').next().unwrap_or(&h.name));
    // A definition speaks for one block, the first. Where several say nothing, it is about all of them, and their names tell them apart.
    if let [(k, place)] = silent[..]
        && k == 0
    {
        let name = label.filter(|_| out.len() == 1).unwrap_or(&out[k].title).to_string();
        (out[k].title, out[k].text) = split(if place.own { &place.doc } else { "" }, &name);
        out[k].said = place.own && !place.doc.is_empty();
    }
    // A text goes where its reader is, unless a comment is about texts alone: then they stay with it.
    let kept: BTreeSet<usize> =
        out.iter().filter(|b| b.said && b.nodes.iter().all(|i| texts.contains_key(i))).flat_map(|b| b.nodes.iter().copied()).collect();
    for (i, r) in texts.iter().filter(|(i, _)| !kept.contains(i)) {
        let [Some(from), Some(to)] = [i, r].map(|x| out.iter().position(|b| b.nodes.contains(x))) else { continue };
        if from != to {
            out[from].nodes.retain(|x| x != i);
            out[to].nodes.push(*i);
        }
    }
    out.retain(|b| !b.nodes.is_empty());
    // An operator of the compiler stands beside the one that it is for.
    for i in loose {
        let near = |b: &Block| b.nodes.iter().any(|j| uses[*j].contains(&i) || uses[i].contains(j));
        if out.is_empty() {
            out.push(Block { key: "other".into(), title: label.unwrap_or("other").into(), ..Block::default() });
        }
        let k = out.iter().position(near).unwrap_or(0);
        out[k].nodes.push(i);
    }
    out
}

/// Places for all operators, and notes where there is something to group: more than one paragraph without a comment.
pub fn layout(n: &Native, docked: &Docked) -> Layout {
    let nodes = &n.graph.nodes;
    let mut homes: BTreeMap<&str, Members> = BTreeMap::new();
    let mut top: Members = vec![];
    for (i, x) in nodes.iter().enumerate() {
        match container(&x.id) {
            Some(h) => homes.entry(h).or_default().push((i, x)),
            None if !is_root(&x.id) => top.push((i, x)),
            None => {}
        }
    }
    let index: BTreeMap<&str, usize> = nodes.iter().enumerate().map(|(i, x)| (x.id.as_str(), i)).collect();
    let source = Source::new(n);
    let edges = edges(nodes);
    let mut uses = vec![BTreeSet::new(); nodes.len()];
    for e in &edges {
        uses[e.to].insert(e.from);
    }
    let texts = supports(nodes.len(), &edges, |i| nodes[i].family == "DAT");
    let best = |members: &Members, home: Option<&Node>| {
        let place = |divided| {
            let all = blocks(&source, &uses, divided, &texts, members, home);
            let plain = homes.is_empty() && all.len() == 1 && all[0].text.is_empty();
            network(nodes, &edges, docked, all, home.map_or("", |h| h.name.as_str()), !plain)
        };
        let back = |m: &Measure| m.backward + m.backward_references;
        let (whole, out) = place(false);
        if back(&whole) == 0 {
            return out;
        }
        // A comment holds together what data leaves and comes back to. Its parts stand apart if that looks better.
        let (parts, apart) = place(true);
        if back(&parts) < back(&whole) && parts.cost() < whole.cost() { apart } else { out }
    };
    let mut out = best(&top, None);
    for (h, members) in &homes {
        let more = best(members, index.get(h).map(|i| &nodes[*i]));
        out.positions.extend(more.positions);
        out.notes.extend(more.notes);
    }
    out
}

/// Size of a component and of any other operator in the network editor.
const COMPONENT: [i64; 2] = [160, 130];
const TILE: [i64; 2] = [130, 90];
/// The item of the network `home` that is, or contains, an operator.
fn item<'x>(home: Option<&str>, mut id: &'x str) -> Option<&'x str> {
    while container(id) != home {
        id = container(id)?;
    }
    Some(id)
}

/// Width and height of an operator in the network editor.
fn size(n: &Node) -> [i64; 2] {
    if n.family == "COMP" { COMPONENT } else { TILE }
}

/// What joins the operators of each network. A component names what its contents name, so a reference speaks for an operator and for every component
/// around it.
fn edges(nodes: &[Node]) -> Vec<Edge> {
    let index: BTreeMap<&str, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id.as_str(), i)).collect();
    let mut out = vec![];
    let high = |i: usize| size(&nodes[i])[1];
    for (to, x) in nodes.iter().enumerate() {
        let slots = x.inputs.len() as i64;
        for (k, w) in x.inputs.iter().enumerate().filter_map(|(k, w)| Some((k as i64, w.as_ref()?))) {
            if let Some(from) = index.get(w.src.as_str()).copied().filter(|_| container(&w.src) == container(&x.id)) {
                out.push(Edge { from, to, kind: Kind::Wire, ends: [high(from) / 2, high(to) * (2 * k + 1) / (2 * slots)] });
            }
        }
        let named = x.params.iter().flat_map(|(k, d)| d.sources().into_iter().map(move |y| (k, y)));
        for (param, y) in named.filter(|(_, y)| !is_root(y)) {
            for id in std::iter::successors(Some(x.id.as_str()), |id| container(id)) {
                let near = item(container(id), y).and_then(|y| index.get(y));
                if let (Some(to), Some(from)) = (index.get(id).copied(), near.copied())
                    && from != to
                {
                    let kind = if param == UNDER && id == x.id { Kind::Under } else { Kind::Reference };
                    out.push(Edge { from, to, kind, ends: [high(from) / 2, high(to) / 2] });
                }
            }
        }
    }
    out.sort_by_key(|e| (e.from, e.to, e.kind == Kind::Reference, e.ends));
    out.dedup_by_key(|e| (e.from, e.to, e.ends));
    out
}

/// One network with its blocks in place, and how it looks, with or without notes around them. `label` is the name of its component, empty for the root.
fn network(nodes: &[Node], edges: &[Edge], docked: &Docked, all: Vec<Block>, label: &str, notes: bool) -> (Measure, Layout) {
    // A note around one component that only repeats its name says nothing.
    let shown: Vec<bool> = all.iter().map(|b| notes && !repeats(nodes, b)).collect();
    let groups: Vec<usize> = (0..all.len()).filter(|k| shown[*k]).collect();
    let group = |k: usize| groups.binary_search(&k).ok();
    let mut members: Vec<(usize, usize)> = all.iter().enumerate().flat_map(|(k, b)| b.nodes.iter().map(move |i| (*i, k))).collect();
    members.sort_unstable();
    let own: BTreeMap<usize, usize> = members.iter().enumerate().map(|(k, m)| (m.0, k)).collect();
    let inner = edges.iter().filter_map(|e| Some(Edge { from: *own.get(&e.from)?, to: *own.get(&e.to)?, ..*e }));
    let mut boxes: Vec<Box> = members.iter().map(|(i, k)| Box { size: size(&nodes[*i]), group: group(*k), beside: None }).collect();
    for (i, r) in supports(nodes.len(), edges, |i| nodes[i].family == "DAT") {
        if let (Some(a), Some(b)) = (own.get(&i), own.get(&r)) {
            boxes[*a].beside = Some((*b, below(size(&nodes[r]))));
        }
    }
    for (at, (i, k)) in members.iter().enumerate() {
        let near = docked.get(&nodes[*i].id).into_iter().flatten();
        boxes.extend(near.map(|b| Box { size: [b[2], b[3]], group: group(*k), beside: Some((at, [b[0], b[1]])) }));
    }
    let graph = Graph {
        nodes: boxes,
        edges: inner.collect(),
        groups: groups.iter().map(|k| Group { parent: None, header: header(&all[*k].text) }).collect(),
    };
    let placed = arrange(&graph);
    let looks = measure(&tdc_layout::boxes(&graph, &placed), &graph.edges);
    let mut out = Layout::default();
    // The engine counts downwards, network coordinates go upwards. Notes hang below 0, where the operators of people appear. Without them the first row
    // stands there.
    let rise = if notes { 0 } else { TILE[1] };
    for ((i, _), at) in members.iter().zip(&placed.nodes) {
        out.positions.insert(nodes[*i].id.clone(), [at[0], rise - at[1] - size(&nodes[*i])[1]]);
    }
    let mut colors: BTreeMap<String, usize> = BTreeMap::new();
    for (b, [left, top, wide, high]) in groups.iter().map(|k| &all[*k]).zip(placed.groups) {
        let kind = if b.kind.is_empty() { b.key.clone() } else { b.kind.clone() };
        let next = colors.len();
        out.notes.push(Note {
            key: if label.is_empty() { b.key.clone() } else { format!("{label}/{}", b.key) },
            title: b.title.clone(),
            text: b.text.clone(),
            area: [left, -top - high, wide, high],
            color: COLORS[*colors.entry(kind).or_insert(next) % COLORS.len()],
            home: label.into(),
            members: b.nodes.iter().map(|i| nodes[*i].id.clone()).collect(),
        });
    }
    (looks, out)
}

/// Whether a note would hold one component and say nothing but its name.
fn repeats(nodes: &[Node], b: &Block) -> bool {
    let [i] = b.nodes[..] else { return false };
    let own = |c: char| c.is_alphanumeric();
    let plain = |t: &str| t.chars().filter(|c| own(*c)).flat_map(char::to_lowercase).collect::<String>();
    nodes[i].family == "COMP" && !b.said && plain(&b.title) == plain(leaf(&nodes[i].name))
}

fn header(text: &str) -> Header {
    Header { title: TITLE, text: text.chars().count() as i64 * LETTER, width: WIDTH }
}

impl Layout {
    /// Leaves every network alone in which a person moved an operator: one that is not where it was put last. New operators find a free place there,
    /// and the notes go around what belongs to them. Returns what was put somewhere by this layout and what still counts from earlier ones.
    pub fn keep(&mut self, n: &Native, live: &Places, last: &Places) -> Places {
        let nodes = &n.graph.nodes;
        let index: BTreeMap<&str, usize> = nodes.iter().enumerate().map(|(i, x)| (x.id.as_str(), i)).collect();
        let edges = edges(nodes);
        let mut homes: BTreeMap<Option<&str>, Vec<usize>> = BTreeMap::new();
        nodes.iter().enumerate().filter(|(_, x)| !is_root(&x.id)).for_each(|(i, x)| homes.entry(container(&x.id)).or_default().push(i));
        let mut put = self.positions.clone();
        for members in homes.values() {
            let id = |i: &usize| nodes[*i].id.as_str();
            let moved = |i: &&usize| last.get(id(i)).is_some_and(|p| live.get(id(i)).is_some_and(|q| p != q));
            if !members.iter().any(|i| moved(&i)) {
                continue;
            }
            let own: BTreeMap<usize, usize> = members.iter().enumerate().map(|(k, i)| (*i, k)).collect();
            let g = Graph {
                nodes: members.iter().map(|i| Box { size: size(&nodes[*i]), ..Box::default() }).collect(),
                edges: edges.iter().filter_map(|e| Some(Edge { from: *own.get(&e.from)?, to: *own.get(&e.to)?, ..*e })).collect(),
                groups: vec![],
            };
            let turned = |i: &usize, p: [i64; 2]| [p[0], -p[1] - size(&nodes[*i])[1]];
            let known = |i: &usize| last.contains_key(id(i)).then(|| live.get(id(i)).map(|p| turned(i, *p))).flatten();
            let at = insert(&g, &members.iter().map(known).collect::<Vec<_>>());
            for (i, p) in members.iter().zip(at) {
                self.positions.insert(id(i).into(), turned(i, p));
                // What was moved goes on counting as moved.
                put.insert(id(i).into(), last.get(id(i)).copied().unwrap_or(turned(i, p)));
            }
            for note in self.notes.iter_mut().filter(|m| m.members.iter().any(|x| members.iter().any(|i| id(i) == x))) {
                let all: Vec<[i64; 4]> = note
                    .members
                    .iter()
                    .filter_map(|x| {
                        let (p, s) = (self.positions[x], size(&nodes[*index.get(x.as_str())?]));
                        Some([p[0], p[1], p[0] + s[0], p[1] + s[1]])
                    })
                    .collect();
                let edge = |k: usize, far: bool| all.iter().map(|b| b[k]).reduce(if far { i64::max } else { i64::min }).unwrap_or(0);
                let (left, bottom) = (edge(0, false) - PAD, edge(1, false) - PAD);
                let wide = (edge(2, true) + PAD - left).max(WIDTH);
                note.area = [left, bottom, wide, edge(3, true) + PAD + header(&note.text).height(wide) - bottom];
            }
        }
        put
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_and_texts_come_from_comments() {
        assert_eq!(split("Shapes at rest. All legs share them.", "x"), ("Shapes at rest".into(), "All legs share them.".into()));
        assert_eq!(split("", "clock"), ("clock".into(), String::new()));
        let long = "This first sentence is much too long to stand in the title bar of a small note in a network.";
        assert_eq!(split(long, "clock"), ("clock".into(), long.into()));
        assert_eq!(split("Speed 1.5 is fast", "x").0, "Speed 1.5 is fast");
        let t = "[; One\n ; two.\n a 1 ; behind it\n b 2\n\n c 3]";
        let v = tree::read(t);
        let said: Vec<_> = [0, 2, 4].iter().map(|i| before(t, &v[0], *i)).collect();
        assert_eq!(said, [Some("One two.".to_string()), None, Some(String::new())]);
    }
}
