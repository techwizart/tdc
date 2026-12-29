//! Places the operators of a program for reading, and derives notes from the comments of its source.
//!
//! Each network is read where it is written: in the definition or component whose bindings became its operators, in whatever file that is. A comment
//! or an empty line begins a block there, and the comment is its note. A name with many operators, such as `l1 (leg ...)` or a filled component, is
//! a block of its own. Where no comment stands, the one before the definition speaks, and then the names.
use crate::compiler::Native;
use crate::diag::Span;
use crate::graph::{Driver, Node, border, container, is_root};
use crate::lsp::tree::{self, Item, Shape};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// Distance of operators in network units. A tile is 130 by 90.
const CELL: [i64; 2] = [200, 130];
const TILE: [i64; 2] = [130, 90];
/// Space around the operators of a block, and between blocks.
const PAD: i64 = 45;
const GAP: i64 = 140;
/// An instance with at least this many operators is a block of its own.
const LARGE: usize = 8;
/// Tallest stack of operators in one column.
const STACK: usize = 7;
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
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Layout {
    /// Lower left corner per logical id.
    pub positions: BTreeMap<String, [i64; 2]>,
    pub notes: Vec<Note>,
}

#[derive(Default)]
struct Block {
    key: String,
    title: String,
    text: String,
    /// Blocks with the same kind look alike and are arranged as a grid.
    kind: String,
    nodes: Vec<usize>,
    cells: Vec<[i64; 2]>,
    size: [i64; 2],
    header: i64,
}

/// Operators whose output or value a node uses.
fn needs(n: &Node) -> Vec<&str> {
    let wires = n.inputs.iter().flatten().map(|w| w.src.as_str());
    let reads = n.params.values().flat_map(Driver::sources);
    wires.chain(reads).collect()
}

/// Longest distance from a start per item. A loop would grow for ever, so the rounds are bounded.
fn ranks(edges: &[BTreeSet<usize>]) -> Vec<usize> {
    let mut rank = vec![0usize; edges.len()];
    for _ in 0..edges.len().min(64) {
        let mut moved = false;
        for i in 0..edges.len() {
            let r = edges[i].iter().filter(|j| **j != i).map(|j| rank[*j] + 1).max().unwrap_or(0).min(63);
            moved |= r > rank[i];
            rank[i] = rank[i].max(r);
        }
        if !moved {
            break;
        }
    }
    let mut users = vec![vec![]; edges.len()];
    for (k, all) in edges.iter().enumerate() {
        all.iter().filter(|i| **i != k).for_each(|i| users[*i].push(k));
    }
    // An item moves to the right until it stands before its first user.
    for i in (0..edges.len()).rev().chain(0..edges.len()) {
        if let Some(first) = users[i].iter().map(|k| rank[*k]).min() {
            rank[i] = rank[i].max(first.saturating_sub(1));
        }
    }
    rank
}

/// Items with the same rank, from left to right.
fn columns(rank: &[usize]) -> Vec<Vec<usize>> {
    let mut columns: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, r) in rank.iter().enumerate() {
        columns.entry(*r).or_default().push(i);
    }
    columns.into_values().collect()
}

/// Column and row for every node of a block. Signals run from left to right.
fn cells(edges: &[BTreeSet<usize>]) -> Vec<[i64; 2]> {
    let mut out = vec![[0i64; 2]; edges.len()];
    let mut x = 0;
    for column in columns(&ranks(edges)) {
        // A node wants to stand at the mean height of what it reads.
        let wish = |i: usize| {
            let v: Vec<i64> = edges[i].iter().filter(|j| **j != i).map(|j| out[*j][1]).collect();
            if v.is_empty() { None } else { Some(v.iter().sum::<i64>() as f64 / v.len() as f64) }
        };
        let mut row: Vec<(f64, usize)> = column.iter().map(|i| (wish(*i).unwrap_or(0.0), *i)).collect();
        row.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if row.len() > STACK {
            for (k, (_, i)) in row.iter().enumerate() {
                out[*i] = [x + (k / STACK) as i64, (k % STACK) as i64];
            }
            x += row.len().div_ceil(STACK) as i64;
            continue;
        }
        let mut y = -1i64;
        for (w, i) in row {
            y = (y + 1).max(w.round() as i64);
            out[i] = [x, y];
        }
        x += 1;
    }
    out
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

/// The item of the network `home` that is, or contains, an operator.
fn item<'x>(home: Option<&str>, mut id: &'x str) -> Option<&'x str> {
    while container(id) != home {
        id = container(id)?;
    }
    Some(id)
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

/// Blocks of one network: the root, or the inside of the component `home`.
fn blocks<'a>(source: &Source<'a>, uses: &[BTreeSet<usize>], members: &Members<'a>, home: Option<&Node>) -> Vec<Block> {
    let (units, loose) = units(source, members, home);
    let mut out: Vec<Block> = vec![];
    // The definition around a block that no comment is about yet.
    let mut silent: Vec<(usize, &Place)> = vec![];
    for section in units.chunk_by(|a, b| (a.place.scope, a.place.at.0) == (b.place.scope, b.place.at.0)) {
        let place = &section[0].place;
        // Components under one comment stay together. Otherwise what is large has a block of its own.
        let together = !place.comment.is_empty() && section.iter().all(|u| u.large && u.nodes.len() == 1);
        let (large, rest): (Vec<&Unit>, Vec<&Unit>) = section.iter().partition(|u| u.large && !together);
        if !rest.is_empty() {
            if place.comment.is_empty() {
                silent.push((out.len(), place));
            }
            let (title, text) = split(&place.comment, &names(&rest));
            let nodes = rest.iter().flat_map(|u| u.nodes.iter().copied()).collect();
            out.push(Block { key: format!("part:{}", rest[0].name), title, text, nodes, ..Block::default() });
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
            out.push(Block { key: u.name.into(), title, text, kind, nodes: u.nodes.clone(), ..Block::default() });
        }
    }
    let label = home.map(|h| h.name.rsplit('/').next().unwrap_or(&h.name));
    // A definition speaks for one block. Where several say nothing, it is about all of them, and their names tell them apart.
    if let [(k, place)] = silent[..] {
        let name = label.filter(|_| out.len() == 1).unwrap_or(&out[k].title).to_string();
        (out[k].title, out[k].text) = split(if place.own { &place.doc } else { "" }, &name);
    }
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

/// None when the program has nothing to group: one paragraph without a comment.
pub fn layout(n: &Native) -> Option<Layout> {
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
    let uses = uses(nodes, &index);
    let all = blocks(&source, &uses, &top, None);
    if all.is_empty() || homes.is_empty() && all.len() == 1 && all[0].text.is_empty() {
        return None;
    }
    let mut out = network(nodes, &uses, all, "");
    for (h, members) in homes {
        let home = index.get(h).map(|i| &nodes[*i]);
        let more = network(nodes, &uses, blocks(&source, &uses, &members, home), home.map_or("", |h| h.name.as_str()));
        out.positions.extend(more.positions);
        out.notes.extend(more.notes);
    }
    Some(out)
}

/// For every operator the items of its own network that it needs. A component needs what its contents need, so an operator speaks for itself and for
/// every component around it.
fn uses(nodes: &[Node], index: &BTreeMap<&str, usize>) -> Vec<BTreeSet<usize>> {
    let mut out = vec![BTreeSet::new(); nodes.len()];
    for x in nodes {
        // The project component is not in its own network.
        let needs: Vec<&str> = needs(x).into_iter().filter(|y| !is_root(y)).collect();
        for id in std::iter::successors(Some(x.id.as_str()), |id| container(id)) {
            let Some(a) = index.get(id).copied() else { continue };
            let home = container(id);
            let near = needs.iter().filter_map(|y| index.get(item(home, y)?).copied());
            out[a].extend(near.filter(|b| *b != a));
        }
    }
    out
}

impl Block {
    /// Arranges the operators and finds the size of the block.
    fn arrange(&mut self, uses: &[BTreeSet<usize>]) {
        let inner: BTreeMap<usize, usize> = self.nodes.iter().enumerate().map(|(j, i)| (*i, j)).collect();
        let edges: Vec<BTreeSet<usize>> =
            self.nodes.iter().map(|i| uses[*i].iter().filter_map(|x| inner.get(x).copied()).collect()).collect();
        self.cells = cells(&edges);
        let far = |a: usize| self.cells.iter().map(|c| c[a]).max().unwrap_or(0);
        let width = (far(0) * CELL[0] + TILE[0]).max(420);
        // About 11 units per letter at the font size that the host sets.
        let lines = (self.text.chars().count() as i64 * 11 + width - 1) / width;
        self.header = 60 + if lines > 0 { lines * 26 + 20 } else { 0 };
        self.size = [width + 2 * PAD, far(1) * CELL[1] + TILE[1] + 2 * PAD + self.header];
    }
}

/// Left upper corner of every block.
fn corners(all: &[Block], uses: &[BTreeSet<usize>]) -> Vec<[i64; 2]> {
    let block: BTreeMap<usize, usize> = all.iter().enumerate().flat_map(|(k, b)| b.nodes.iter().map(move |i| (*i, k))).collect();
    let between = |(k, b): (usize, &Block)| b.nodes.iter().flat_map(|i| &uses[*i]).map(|j| block[j]).filter(|j| *j != k).collect();
    let edges: Vec<BTreeSet<usize>> = all.iter().enumerate().map(between).collect();
    let mut corner = vec![[0i64; 2]; all.len()];
    let mut x = 0;
    for column in columns(&ranks(&edges)) {
        for stack in stacks(all, &column) {
            let mut y = 0;
            for k in &stack {
                corner[*k] = [x, y];
                y += all[*k].size[1] + GAP;
            }
            x += stack.iter().map(|k| all[*k].size[0]).max().unwrap_or(0) + GAP;
        }
    }
    corner
}

/// Many equal blocks stand side by side, at most four in a stack.
fn stacks(all: &[Block], column: &[usize]) -> Vec<Vec<usize>> {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for k in column {
        *kinds.entry(&all[*k].kind).or_default() += 1;
    }
    let (same, single): (Vec<usize>, Vec<usize>) =
        column.iter().partition(|k| !all[**k].kind.is_empty() && kinds[all[**k].kind.as_str()] > 4);
    let mut stacks: Vec<Vec<usize>> = same.chunks(4).map(<[usize]>::to_vec).collect();
    if !single.is_empty() {
        stacks.insert(0, single);
    }
    stacks
}

/// One network with its blocks in place. `label` is the name of its component, empty for the root.
fn network(nodes: &[Node], uses: &[BTreeSet<usize>], mut all: Vec<Block>, label: &str) -> Layout {
    all.iter_mut().for_each(|b| b.arrange(uses));
    let mut out = Layout::default();
    let mut colors: BTreeMap<String, usize> = BTreeMap::new();
    for (b, [left, top]) in all.iter().zip(corners(&all, uses)) {
        // Rows are counted downwards, network coordinates upwards.
        for (i, c) in b.nodes.iter().zip(&b.cells) {
            let y = top + b.header + PAD + c[1] * CELL[1] + TILE[1];
            out.positions.insert(nodes[*i].id.clone(), [left + PAD + c[0] * CELL[0], -y]);
        }
        let kind = if b.kind.is_empty() { b.key.clone() } else { b.kind.clone() };
        let next = colors.len();
        let color = COLORS[*colors.entry(kind).or_insert(next) % COLORS.len()];
        out.notes.push(Note {
            key: if label.is_empty() { b.key.clone() } else { format!("{label}/{}", b.key) },
            title: b.title.clone(),
            text: b.text.clone(),
            area: [left, -(top + b.size[1]), b.size[0], b.size[1]],
            color,
            home: label.into(),
        });
    }
    out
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

    #[test]
    fn signals_run_to_the_right_and_nothing_overlaps() {
        let e = |v: &[usize]| v.iter().copied().collect::<BTreeSet<_>>();
        // 0 -> 1 -> 3, 2 -> 3, and a loop 4 <-> 5.
        let edges = [e(&[]), e(&[0]), e(&[]), e(&[1, 2]), e(&[5]), e(&[4])];
        let c = cells(&edges);
        assert!(c[0][0] < c[1][0] && c[1][0] < c[3][0] && c[2][0] < c[3][0]);
        assert_eq!(c.iter().collect::<BTreeSet<_>>().len(), c.len());
        let many: Vec<BTreeSet<usize>> = (0..40).map(|_| e(&[])).collect();
        assert_eq!(cells(&many).iter().collect::<BTreeSet<_>>().len(), 40);
    }
}
