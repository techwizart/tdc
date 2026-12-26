//! Places the operators of a program for reading, and derives notes from the comments of its source.
//!
//! A paragraph of the patch (up to an empty line) is a block with one note; the comment lines in it are its text. A named instance
//! with many operators, such as `l1 (leg ...)`, is a block of its own, described by the comment before the macro or function.
use crate::compiler::Native;
use crate::diag::Span;
use crate::graph::{Driver, Node, container, is_root};
use serde::Serialize;
use std::cell::RefCell;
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

struct Block {
    key: String,
    title: String,
    text: String,
    /// Blocks with the same kind look alike and are arranged as a grid.
    kind: String,
    /// Place in the source.
    order: usize,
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

/// Comment lines directly above an offset, without markers.
fn comment_before(text: &str, at: usize) -> String {
    let mut lines: Vec<&str> = text[..at].lines().collect();
    if !text[..at].ends_with('\n') {
        lines.pop();
    }
    let mut out: Vec<&str> = lines.iter().rev().take_while(|l| l.trim_start().starts_with(';')).copied().collect();
    out.reverse();
    joined(&out)
}

fn joined(lines: &[&str]) -> String {
    lines.iter().map(|l| l.trim_start().trim_start_matches(';').trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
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

/// Paragraphs of the patch: byte range and comment.
fn paragraphs(text: &str, start: usize) -> Vec<(usize, usize, String)> {
    let (mut out, mut from, mut at, mut lines) = (vec![], start, start, vec![]);
    for l in text[start..].split_inclusive('\n') {
        if l.trim().is_empty() {
            out.push((from, at, joined(&lines)));
            (from, lines) = (at + l.len(), vec![]);
        } else if l.trim_start().starts_with(';') {
            lines.push(l);
        } else if let Some(i) = l.find("[;") {
            // The first comment of a list may follow its bracket.
            lines.push(&l[i + 1..]);
        }
        at += l.len();
    }
    out.push((from, at, joined(&lines)));
    out
}

/// The head symbol of the form at an offset.
fn head(text: &str, at: usize) -> &str {
    let t = text[at..].trim_start_matches('(');
    &t[..t.find(|c: char| c.is_whitespace() || "()[]".contains(c)).unwrap_or(t.len())]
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

/// What the source says about the whole program, which every network needs.
struct Source<'a> {
    text: &'a str,
    parts: Vec<(usize, usize, String)>,
    /// Where the patch itself mentions each operator.
    place: BTreeMap<&'a str, &'a Span>,
    /// Where the macros and functions begin that somebody asked for.
    begins: RefCell<BTreeMap<String, Option<usize>>>,
}

impl<'a> Source<'a> {
    fn new(n: &'a Native, file: &str, text: &'a str) -> Source<'a> {
        let start = text.find("(defpatch").unwrap_or(0);
        let mut place: BTreeMap<&str, &Span> = BTreeMap::new();
        for o in n.origins.entries.iter().filter(|o| o.field.is_none()) {
            let mine = o.macros.iter().chain(&o.calls).chain(&o.spans).filter(|s| s.file == file && s.start >= start);
            if let Some(s) = mine.min_by_key(|s| (s.start, usize::MAX - s.end)) {
                place.insert(&o.physical, s);
            }
        }
        Source { text, parts: paragraphs(text, start), place, begins: RefCell::default() }
    }

    fn about(&self, name: &str) -> Option<usize> {
        if let Some(known) = self.begins.borrow().get(name) {
            return *known;
        }
        let find = |k: &&str| self.text.find(&format!("{k}{name}\n")).or(self.text.find(&format!("{k}{name} ")));
        let at = ["(define-syntax ", "(defn "].iter().find_map(find);
        self.begins.borrow_mut().insert(name.into(), at);
        at
    }
}

/// Blocks of one network: the root, or the inside of the component `home`.
fn blocks(source: &Source, members: &Members, home: Option<&Node>) -> Vec<Block> {
    let (text, parts) = (source.text, &source.parts);
    let site = |id: &str| source.place.get(id).map_or(usize::MAX, |s| s.start);
    let about = |name: &str| source.about(name);
    // A component that one macro or function made is one block, whatever its parts are.
    let whole = home.filter(|_| {
        let at = members.first().map_or(usize::MAX, |x| site(&x.1.id));
        at < text.len() && about(head(text, at)).is_some() && members.iter().all(|x| site(&x.1.id) == at)
    });
    let (name, home) = (home.map_or("", |h| h.name.as_str()), home.map(|h| h.id.as_str()));
    let group = |id: &str| {
        if whole.is_some() {
            return Some(name.to_string());
        }
        let rest = home.map_or_else(|| id.split_once('/').map_or("", |x| x.1), |h| &id[h.len() + 1..]);
        rest.split_once('/').map(|x| x.0.to_string()).filter(|g| g != "from")
    };
    let mut size: BTreeMap<String, usize> = BTreeMap::new();
    for (_, x) in members {
        if let Some(g) = group(&x.id) {
            *size.entry(g).or_default() += 1;
        }
    }
    let mut out: BTreeMap<String, Block> = BTreeMap::new();
    for &(i, x) in members {
        let at = site(&x.id);
        let instance = group(&x.id).filter(|g| whole.is_some() || size[g] >= LARGE);
        let (key, kind, order, title, note) = if let Some(g) = instance {
            let name = if at < text.len() { head(text, at) } else { "" };
            let (t, rest) = split(&about(name).map_or(String::new(), |a| comment_before(text, a)), name);
            (g.clone(), name.to_string(), at, format!("{g}: {t}"), rest)
        } else {
            let k = parts.iter().position(|p| p.0 <= at && at < p.1);
            let (from, comment) = k.map_or((usize::MAX, ""), |k| (parts[k].0, parts[k].2.as_str()));
            let first = x.name.rsplit('/').next().unwrap_or(&x.name);
            let (t, rest) = split(comment, first);
            (k.map_or("other".into(), |k| format!("part{k}")), String::new(), from, t, rest)
        };
        let b = out.entry(key.clone()).or_insert_with(|| Block {
            key,
            title,
            text: note,
            kind,
            order,
            nodes: vec![],
            cells: vec![],
            size: [0, 0],
            header: 0,
        });
        b.order = b.order.min(order);
        b.nodes.push(i);
    }
    // Titles that come from an operator name are not a key, so equal names cannot clash. Order follows the source.
    let mut v: Vec<Block> = out.into_values().collect();
    v.sort_by(|a, b| (a.order, &a.key).cmp(&(b.order, &b.key)));
    v
}

/// None when the program has nothing to group: one paragraph without a comment.
pub fn layout(n: &Native, file: &str, text: &str) -> Option<Layout> {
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
    let source = Source::new(n, file, text);
    let all = blocks(&source, &top, None);
    if all.is_empty() || homes.is_empty() && all.len() == 1 && all[0].text.is_empty() {
        return None;
    }
    let uses = uses(nodes, &index);
    let mut out = network(nodes, &uses, all, "");
    for (h, members) in homes {
        let home = index.get(h).map(|i| &nodes[*i]);
        let more = network(nodes, &uses, blocks(&source, &members, home), home.map_or("", |h| h.name.as_str()));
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
        let t = "; one\n; two\n(define-syntax leg\n";
        assert_eq!(comment_before(t, t.find('(').unwrap()), "one two");
        assert_eq!(head("(leg a b)", 0), "leg");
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
