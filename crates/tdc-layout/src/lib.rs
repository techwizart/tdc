//! Arranges a graph of boxes from left to right, for reading. Knows nothing of TDL or TouchDesigner: boxes have sizes, may stand in groups, and wires join them.
//!
//! The layered method of Sugiyama, as in Graphviz dot and ELK Layered: open the loops, give each box a column, order the columns with few crossings, then
//! give each box a height that keeps chains straight. A column has a greatest height. What does not fit goes into columns further left, whole branches at
//! a time, so a hundred parallel branches become a few bands and no tower. `measure` says how good a layout is, and decides between some heights.
//!
//! `x` grows to the right and `y` downwards. The same graph gives the same layout.
mod draw;
mod layered;
mod measure;
mod rows;

pub use draw::svg;
pub use measure::{Measure, measure};

use std::collections::{BTreeMap, BTreeSet};

/// Space between two boxes in a column, between columns, and between things that nothing connects.
pub const ROW: i64 = 40;
pub const COLUMN: i64 = 70;
pub const APART: i64 = 90;
/// Space between the border of a group and what is in it.
pub const PAD: i64 = 45;
/// A box with more readers than this stands near none of them.
const HUB: usize = 5;
/// Width to height that a network should have, about that of the editor.
const ASPECT: f64 = 1.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Data flows here. Drawn from the right side of a box to the left side of the next.
    Wire,
    /// One box names the other. It should stand near, and never decides against a wire.
    Reference,
    /// `to` hangs under `from`.
    Under,
}

#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub kind: Kind,
    /// Distance of the two ends from the top of their boxes.
    pub ends: [i64; 2],
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub size: [i64; 2],
    pub group: Option<usize>,
    /// Goes with another box, at this distance from its left upper corner.
    pub beside: Option<(usize, [i64; 2])>,
}

#[derive(Clone, Debug, Default)]
pub struct Group {
    /// The group around this one. It has a smaller number.
    pub parent: Option<usize>,
    /// Height of the text above the boxes for a width.
    pub header: Header,
}

/// A title needs a line, and a text more the narrower the group is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Header {
    pub title: i64,
    /// Area of the text.
    pub text: i64,
    pub width: i64,
}

impl Header {
    pub fn height(&self, width: i64) -> i64 {
        self.title + if self.text > 0 { self.text / width.max(1) + self.title / 2 } else { 0 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub groups: Vec<Group>,
}

/// Left upper corners of the boxes, and left, top, width and height of the groups.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placed {
    pub nodes: Vec<[i64; 2]>,
    pub groups: Vec<[i64; 4]>,
}

/// Boxes that keep their distance to each other: a group with its contents, or a box with what hangs under it and goes with it.
#[derive(Clone, Default)]
struct Part {
    size: [i64; 2],
    nodes: Vec<(usize, [i64; 2])>,
    groups: Vec<(usize, [i64; 4])>,
}

impl Part {
    fn put(&mut self, other: &Part, at: [i64; 2]) {
        self.nodes.extend(other.nodes.iter().map(|(i, p)| (*i, [p[0] + at[0], p[1] + at[1]])));
        self.groups.extend(other.groups.iter().map(|(i, g)| (*i, [g[0] + at[0], g[1] + at[1], g[2], g[3]])));
        self.size = [self.size[0].max(at[0] + other.size[0]), self.size[1].max(at[1] + other.size[1])];
    }
}

/// Arranges everything. Boxes of a group stay together, and no two boxes cover each other.
pub fn arrange(g: &Graph) -> Placed {
    let mut inside: Vec<Vec<Part>> = vec![vec![]; g.groups.len() + 1];
    let home = |i: Option<usize>| i.map_or(0, |i| i + 1);
    for (root, part) in bundles(g) {
        inside[home(g.nodes[root].group)].push(part);
    }
    for k in (0..g.groups.len()).rev() {
        let inner = level(g, std::mem::take(&mut inside[k + 1]));
        if inner.nodes.is_empty() && inner.groups.is_empty() {
            continue;
        }
        let head = &g.groups[k].header;
        let width = inner.size[0].max(head.width);
        let top = head.height(width) + PAD;
        let mut whole = Part { size: [width + 2 * PAD, top + inner.size[1] + PAD], ..Part::default() };
        whole.groups.push((k, [0, 0, whole.size[0], whole.size[1]]));
        whole.put(&inner, [PAD, top]);
        inside[home(g.groups[k].parent)].push(whole);
    }
    let all = level(g, std::mem::take(&mut inside[0]));
    let mut out = Placed { nodes: vec![[0, 0]; g.nodes.len()], groups: vec![[0; 4]; g.groups.len()] };
    all.nodes.iter().for_each(|(i, p)| out.nodes[*i] = *p);
    all.groups.iter().for_each(|(i, b)| out.groups[*i] = *b);
    out
}

/// Places for the boxes that have none, among others that stay where they are: beside what they are joined to, where nothing covers them.
pub fn insert(g: &Graph, at: &[Option<[i64; 2]>]) -> Vec<[i64; 2]> {
    let mut at = at.to_vec();
    let area = |at: &[Option<[i64; 2]>], i: usize| at[i].map(|p| [p[0], p[1], g.nodes[i].size[0], g.nodes[i].size[1]]);
    let mut left: Vec<usize> = (0..at.len()).filter(|i| at[*i].is_none()).collect();
    while !left.is_empty() {
        // One that is joined to something that has a place goes first.
        let near = |i: usize, at: &[Option<[i64; 2]>]| {
            let size = g.nodes[i].size;
            let feeds = g.edges.iter().filter(|e| e.to == i).filter_map(|e| area(at, e.from)).max_by_key(|b| b[0] + b[2]);
            let reads = g.edges.iter().filter(|e| e.from == i).filter_map(|e| area(at, e.to)).min_by_key(|b| b[0]);
            let level = |b: [i64; 4]| b[1] + (b[3] - size[1]) / 2;
            feeds.map(|b| [b[0] + b[2] + COLUMN, level(b)]).or_else(|| reads.map(|b| [b[0] - COLUMN - size[0], level(b)]))
        };
        let next = left.iter().position(|i| near(*i, &at).is_some()).unwrap_or(0);
        let i = left.remove(next);
        let all: Vec<[i64; 4]> = (0..at.len()).filter_map(|j| area(&at, j)).collect();
        let below = [all.iter().map(|b| b[0]).min().unwrap_or(0), all.iter().map(|b| b[1] + b[3]).max().map_or(0, |y| y + APART)];
        let want = near(i, &at).unwrap_or(below);
        let [wide, high] = g.nodes[i].size;
        let room = |y: i64| !all.iter().any(|b| overlap(b, &[want[0] - ROW / 2, y - ROW / 2, wide + ROW, high + ROW]));
        // Up and down in half rows, the nearest first.
        let free = (0..2 * all.len() as i64 + 2).flat_map(|k| [k, -k]).map(|k| want[1] + k * (high + ROW) / 2).find(|y| room(*y));
        at[i] = Some(free.map_or(below, |y| [want[0], y]));
    }
    at.into_iter().map(Option::unwrap_or_default).collect()
}

/// Boxes with what hangs under them and what goes with them, by the box that leads.
fn bundles(g: &Graph) -> Vec<(usize, Part)> {
    let mut parent: Vec<Option<usize>> = vec![None; g.nodes.len()];
    let leads = |parent: &[Option<usize>], a: usize, b: usize| std::iter::successors(Some(a), |i| parent[*i]).any(|i| i == b);
    let under = g.edges.iter().filter(|e| e.kind == Kind::Under).map(|e| (e.to, e.from));
    let beside = g.nodes.iter().enumerate().filter_map(|(i, n)| Some((i, n.beside?.0)));
    for (child, up) in beside.chain(under) {
        // Never in a circle, and never out of a group.
        if parent[child].is_none() && g.nodes[child].group == g.nodes[up].group && !leads(&parent, up, child) {
            parent[child] = Some(up);
        }
    }
    let mut children: Vec<Vec<usize>> = vec![vec![]; g.nodes.len()];
    (0..g.nodes.len()).for_each(|i| parent[i].into_iter().for_each(|p| children[p].push(i)));
    let mut parts: BTreeMap<usize, Part> = BTreeMap::new();
    let mut order: Vec<usize> = (0..g.nodes.len()).filter(|i| parent[*i].is_none()).collect();
    let roots = order.clone();
    let mut k = 0;
    while k < order.len() {
        order.extend(&children[order[k]]);
        k += 1;
    }
    for i in order.into_iter().rev() {
        let mut part = Part { size: g.nodes[i].size, nodes: vec![(i, [0, 0])], groups: vec![] };
        let (near, below): (Vec<usize>, Vec<usize>) = children[i].iter().partition(|c| g.nodes[**c].beside.is_some_and(|b| b.0 == i));
        for c in near {
            let other = &parts[&c];
            let at = g.nodes[c].beside.map_or([0, 0], |b| b.1);
            part.put(other, free(&part, other, at, g));
        }
        // In rows below it.
        let own: Vec<[i64; 2]> = below.iter().map(|c| parts[c].size).collect();
        let top = part.size[1] + ROW + 20;
        for (c, at) in below.iter().zip(shelves(&own, ROW, false)) {
            part.put(&parts[c], [at[0], at[1] + top]);
        }
        // Nothing stands left of or above the corner.
        let low = [0, 1].map(|a| part.nodes.iter().map(|n| n.1[a]).min().unwrap_or(0));
        part.nodes.iter_mut().for_each(|n| n.1 = [n.1[0] - low[0], n.1[1] - low[1]]);
        part.size = [0, 1].map(|a| part.nodes.iter().map(|n| n.1[a] + g.nodes[n.0].size[a]).max().unwrap_or(0));
        parts.insert(i, part);
    }
    roots.into_iter().map(|i| (i, parts.remove(&i).unwrap_or_default())).collect()
}

/// The place that is wanted, or the next one below it that is free.
fn free(part: &Part, other: &Part, mut at: [i64; 2], g: &Graph) -> [i64; 2] {
    let hits = |at: [i64; 2]| {
        part.nodes.iter().find(|(i, p)| {
            let s = g.nodes[*i].size;
            (0..2).all(|a| at[a] < p[a] + s[a] && p[a] < at[a] + other.size[a])
        })
    };
    while let Some((i, p)) = hits(at) {
        at[1] = p[1] + g.nodes[*i].size[1] + ROW / 2;
    }
    at
}

/// Arranges the parts of one group, or of the whole.
fn level(g: &Graph, mut parts: Vec<Part>) -> Part {
    // The order of the boxes decides where nothing else does, and never that of the groups, whose sizes change.
    parts.sort_by_key(|p| p.nodes.iter().map(|n| n.0).min());
    let mut owner: BTreeMap<usize, (usize, i64)> = BTreeMap::new();
    for (k, p) in parts.iter().enumerate() {
        owner.extend(p.nodes.iter().map(|(i, at)| (*i, (k, at[1]))));
    }
    let frames = parts.iter().any(|p| !p.groups.is_empty());
    let mut links = vec![];
    for e in &g.edges {
        if let (Some(a), Some(b)) = (owner.get(&e.from), owner.get(&e.to))
            && a.0 != b.0
        {
            // Boxes line up at their middles, whatever connector a wire takes.
            let line = |i: usize, at: i64| at + g.nodes[i].size[1] / 2;
            let (ends, line) = ([a.1 + e.ends[0], b.1 + e.ends[1]], [line(e.from, a.1), line(e.to, b.1)]);
            links.push(Link { from: a.0, to: b.0, ends, line, strong: e.kind != Kind::Reference });
        }
    }
    let mut sizes: Vec<[i64; 2]> = parts.iter().map(|p| p.size).collect();
    // What a wire from outside joins are parallel branches, and what goes outside together ends together. Boxes without a size stand for the outside.
    let mut outside: BTreeMap<(usize, bool), usize> = BTreeMap::new();
    for e in g.edges.iter().filter(|e| e.kind == Kind::Wire) {
        let (from, to) = (owner.get(&e.from).copied(), owner.get(&e.to).copied());
        let (key, inner, end) = match (from, to) {
            (None, Some(b)) => ((e.from, true), b, 1),
            (Some(a), None) => ((e.to, false), a, 0),
            _ => continue,
        };
        let ghost = *outside.entry(key).or_insert_with(|| {
            sizes.push([0, 0]);
            sizes.len() - 1
        });
        let (at, line) = (inner.1 + e.ends[end], inner.1 + g.nodes[[e.from, e.to][end]].size[1] / 2);
        let (ends, line) = if end == 1 { ([0, at], [0, line]) } else { ([at, 0], [line, 0]) };
        let (from, to) = if end == 1 { (ghost, inner.0) } else { (inner.0, ghost) };
        links.push(Link { from, to, ends, line, strong: true });
    }
    let mut out = Part::default();
    let mut at = flat(&sizes, &links, if frames { APART } else { ROW });
    if frames {
        // Groups look tidy with their tops in line. Where that costs too much, they stand where their wires are level.
        let tops: Vec<Link> = links.iter().map(|l| Link { line: [0, 0], ..*l }).collect();
        let tidy = flat(&sizes, &tops, APART);
        if measure::cost(&sizes, &links, &tidy) <= measure::cost(&sizes, &links, &at) * 11 / 10 {
            at = tidy;
        }
    }
    at.truncate(parts.len());
    let low = [0, 1].map(|a| at.iter().map(|p| p[a]).min().unwrap_or(0));
    for (part, p) in parts.iter().zip(at) {
        out.put(part, [p[0] - low[0], p[1] - low[1]]);
    }
    out
}

/// An edge between two parts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Link {
    pub from: usize,
    pub to: usize,
    /// Where the wire is, from the tops of the boxes.
    pub ends: [i64; 2],
    /// Heights in the two boxes that should be the same in the picture.
    pub line: [i64; 2],
    /// A wire. The other links are only a wish.
    pub strong: bool,
}

/// Numbers of the pieces that links hold together, by box.
fn pieces(n: usize, links: &[Link]) -> Vec<usize> {
    let mut up: Vec<usize> = (0..n).collect();
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    for l in links {
        let (a, b) = (root(&mut up, l.from), root(&mut up, l.to));
        up[a.max(b)] = a.min(b);
    }
    (0..n).map(|i| root(&mut up, i)).collect()
}

/// Links of each piece, and its boxes.
fn split(n: usize, links: &[Link]) -> Vec<(Vec<usize>, Vec<Link>)> {
    let of = pieces(n, links);
    let mut out: BTreeMap<usize, (Vec<usize>, Vec<Link>)> = BTreeMap::new();
    let mut at = vec![0; n];
    for i in 0..n {
        let members = &mut out.entry(of[i]).or_default().0;
        at[i] = members.len();
        members.push(i);
    }
    links.iter().for_each(|l| out.entry(of[l.from]).or_default().1.push(Link { from: at[l.from], to: at[l.to], ..*l }));
    out.into_values().collect()
}

/// Places for boxes. References hold boxes together like wires, or only pull at them, and what only references join stands in front of its readers or
/// apart from them, whichever looks better.
fn flat(sizes: &[[i64; 2]], links: &[Link], row: i64) -> Vec<[i64; 2]> {
    let first = joined(sizes, links, row, true, false);
    if links.iter().all(|l| l.strong) {
        return first;
    }
    let mut best = (measure::cost(sizes, links, &first), first);
    for (bind, front) in [(false, false), (true, true), (false, true)] {
        let at = joined(sizes, links, row, bind, front);
        let cost = measure::cost(sizes, links, &at);
        if cost < best.0 {
            best = (cost, at);
        }
    }
    best.1
}

/// What links connect in layers, those pieces in layers by who names whom, and all of that side by side.
fn joined(sizes: &[[i64; 2]], links: &[Link], row: i64, bind: bool, front: bool) -> Vec<[i64; 2]> {
    let n = sizes.len();
    let (mut gives, mut takes, mut readers) = (vec![false; n], vec![false; n], vec![BTreeSet::new(); n]);
    for l in links {
        if l.strong {
            (gives[l.from], takes[l.to]) = (true, true);
        } else {
            readers[l.from].insert(l.to);
        }
    }
    let named: Vec<usize> = readers.iter().map(BTreeSet::len).collect();
    // Data flows through a reference where no wire carries it: out of a box without another reader, or into one without an input. One that half of
    // the network names stands near nobody.
    let near = |l: &&Link| !l.strong && named[l.from] <= HUB;
    let alone = |i: usize| !gives[i] && !takes[i];
    let binds = |l: &&Link| l.strong || near(l) && if bind { !(gives[l.from] && takes[l.to]) } else { alone(l.from) || alone(l.to) };
    let inner: Vec<Link> = links.iter().filter(binds).copied().collect();
    let mut out = vec![[0, 0]; n];
    let mut blocks: Vec<Vec<(usize, [i64; 2])>> = vec![];
    let mut rest: Vec<usize> = vec![];
    for (members, links) in split(n, &inner) {
        if members.len() == 1 {
            rest.push(members[0]);
        } else {
            let own: Vec<[i64; 2]> = members.iter().map(|i| sizes[*i]).collect();
            let at = layered::best(&own, &links, row);
            blocks.push(members.into_iter().zip(at).collect());
        }
    }
    let area = |b: &[(usize, [i64; 2])]| [0, 1].map(|a| b.iter().map(|(i, p)| p[a] + sizes[*i][a]).max().unwrap_or(0));
    let shift = |b: Vec<(usize, [i64; 2])>, by: [i64; 2]| b.into_iter().map(move |(i, p)| (i, [p[0] + by[0], p[1] + by[1]]));
    // Pieces of which one names another.
    let mut of = vec![usize::MAX; n];
    blocks.iter().enumerate().for_each(|(k, b)| b.iter().for_each(|x| of[x.0] = k));
    let outer: Vec<Link> = links
        .iter()
        .filter(near)
        .filter(|l| of[l.from] != of[l.to] && of[l.from].max(of[l.to]) < blocks.len())
        .map(|l| Link { from: of[l.from], to: of[l.to], ends: [0, 0], line: [0, 0], strong: false })
        .collect();
    let mut together = vec![];
    for (members, links) in split(blocks.len(), &outer) {
        let own: Vec<[i64; 2]> = members.iter().map(|k| area(&blocks[*k])).collect();
        let mut at = layered::best(&own, &links, APART);
        let packed = shelves(&own, APART, true);
        if measure::cost(&own, &links, &packed) < measure::cost(&own, &links, &at) {
            at = packed;
        }
        together.push(members.iter().zip(at).flat_map(|(k, at)| shift(std::mem::take(&mut blocks[*k]), at)).collect::<Vec<_>>());
    }
    // One that many read, such as a clock or the controls, comes before all of them.
    let lead: Vec<usize> = rest.iter().copied().filter(|i| front && named[*i] > 0).collect();
    rest.retain(|i| !lead.contains(i));
    // What nothing connects stands together, in the order in which it came.
    if !rest.is_empty() {
        let own: Vec<[i64; 2]> = rest.iter().map(|i| sizes[*i]).collect();
        together.push(rest.into_iter().zip(shelves(&own, row, true)).collect());
    }
    let own: Vec<[i64; 2]> = together.iter().map(|b| area(b)).collect();
    for (b, at) in together.into_iter().zip(shelves(&own, APART, true)) {
        shift(b, at).for_each(|(i, p)| out[i] = p);
    }
    before(sizes, links, row, &lead, &mut out);
    out
}

/// A column in front of all others for boxes that only references join, each as near to the height of its readers as the others let it.
fn before(sizes: &[[i64; 2]], links: &[Link], row: i64, lead: &[usize], out: &mut [[i64; 2]]) {
    let height = |i: &usize| {
        let read: Vec<i64> = links.iter().filter(|l| l.from == *i && !lead.contains(&l.to)).map(|l| out[l.to][1] + l.line[1]).collect();
        read.iter().sum::<i64>() / read.len().max(1) as i64 - sizes[*i][1] / 2
    };
    let mut order: Vec<(i64, usize)> = lead.iter().map(|i| (height(i), *i)).collect();
    order.sort_unstable();
    let total: i64 = order.iter().map(|(_, i)| sizes[*i][1] + row).sum();
    let mean = order.iter().map(|(y, _)| y).sum::<i64>() / order.len().max(1) as i64;
    let mut y = (mean - total / 2 + row).max(0);
    let left = -COLUMN - lead.iter().map(|i| sizes[*i][0]).max().unwrap_or(0);
    for (_, i) in order {
        out[i] = [left, y];
        y += sizes[i][1] + row;
    }
}

/// Boxes in rows, so that the whole has a good shape. With `sorted` the highest come first, which wastes less.
fn shelves(sizes: &[[i64; 2]], gap: i64, sorted: bool) -> Vec<[i64; 2]> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    if sorted {
        order.sort_by_key(|i| (-sizes[*i][1], *i));
    }
    let wide = |s: &[i64; 2]| (s[0] + gap) as f64;
    let widest = sizes.iter().map(wide).fold(0.0, f64::max);
    let area: f64 = sizes.iter().map(|s| wide(s) * (s[1] + gap) as f64).sum();
    let fill = |limit: f64| {
        let (mut at, mut high, mut right, mut out) = ([0, 0], 0, 0, vec![[0, 0]; sizes.len()]);
        for i in &order {
            let s = sizes[*i];
            if at[0] > 0 && (at[0] + s[0]) as f64 > limit {
                at = [0, at[1] + high + gap];
                high = 0;
            }
            out[*i] = at;
            right = right.max(at[0] + s[0]);
            at[0] += s[0] + gap;
            high = high.max(s[1]);
        }
        (out, right, at[1] + high)
    };
    let base = (area * ASPECT).sqrt().max(widest);
    // The smallest picture that has the shape of the editor and holds everything.
    let screen = |w: i64, h: i64| (w as f64).max(h as f64 * ASPECT);
    let tries = [0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 2.0].map(|f| fill((base * f).max(widest)));
    let best = tries.into_iter().min_by(|a, b| screen(a.1, a.2).total_cmp(&screen(b.1, b.2)));
    best.map(|t| t.0).unwrap_or_default()
}

/// Boxes for the drawing and the measure: left, top, width, height.
pub fn boxes(g: &Graph, p: &Placed) -> Vec<[i64; 4]> {
    g.nodes.iter().zip(&p.nodes).map(|(n, at)| [at[0], at[1], n.size[0], n.size[1]]).collect()
}

/// Whether `a` and `b`, both as left, top, width and height, share more than a border.
pub fn overlap(a: &[i64; 4], b: &[i64; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}
