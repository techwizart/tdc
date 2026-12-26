//! Dependencies between operators, and the order in which the source can write them.
use super::Importer;
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::graph::folder_of;

/// Operators of one network that need each other; mostly a single one.
pub(super) struct Group {
    pub members: Vec<usize>,
    /// Whether anything else in the network reads it.
    pub read: bool,
}

/// The operators of every network, by the name of its component.
pub(super) type Groups<'a> = BTreeMap<&'a str, Vec<Group>>;

impl Group {
    /// The operator that stands for a group that nothing reads.
    pub(super) fn result(&self) -> Option<usize> {
        (!self.read).then(|| *self.members.last().expect("components are not empty"))
    }
}

/// Strongly connected components. Members and components are ordered by their smallest index.
pub(super) fn components(edges: &[BTreeSet<usize>]) -> Vec<Vec<usize>> {
    let n = edges.len();
    let mut reverse = vec![vec![]; n];
    for (a, out) in edges.iter().enumerate() {
        out.iter().for_each(|b| reverse[*b].push(a));
    }
    let mut seen = vec![false; n];
    let mut finished = vec![];
    for root in 0..n {
        let mut stack = vec![(root, false)];
        while let Some((v, done)) = stack.pop() {
            if done {
                finished.push(v);
            } else if !std::mem::replace(&mut seen[v], true) {
                stack.push((v, true));
                stack.extend(edges[v].iter().filter(|x| !seen[**x]).map(|x| (*x, false)));
            }
        }
    }
    let mut out = vec![];
    let mut placed = vec![false; n];
    for root in finished.into_iter().rev() {
        let (mut stack, mut members) = (vec![root], vec![]);
        while let Some(v) = stack.pop() {
            if !std::mem::replace(&mut placed[v], true) {
                members.push(v);
                stack.extend(&reverse[v]);
            }
        }
        if !members.is_empty() {
            members.sort_unstable();
            out.push(members);
        }
    }
    out.sort();
    out
}

pub(super) fn cyclic(c: &[usize], edges: &[BTreeSet<usize>]) -> bool {
    c.len() > 1 || edges[c[0]].contains(&c[0])
}

pub(super) fn reaches(edges: &[BTreeSet<usize>], from: usize, to: usize) -> bool {
    let mut seen = vec![false; edges.len()];
    let mut stack = vec![from];
    while let Some(v) = stack.pop() {
        if v == to {
            return true;
        }
        if !std::mem::replace(&mut seen[v], true) {
            stack.extend(&edges[v]);
        }
    }
    false
}

impl<'a> Importer<'a> {
    /// The two operators or components in one network through which `b` depends on `a`. `None` between a component and what is in it.
    pub(super) fn meet(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        let (x, y) = (self.ops[a].object.name.as_str(), self.ops[b].object.name.as_str());
        let mut at = 0;
        for (p, q) in x.split('/').zip(y.split('/')) {
            if p != q {
                return Some((*self.index.get(&x[..at + p.len()])?, *self.index.get(&y[..at + q.len()])?));
            }
            at += p.len() + 1;
        }
        (a == b && !self.ops[a].open).then_some((a, b))
    }

    /// Dependencies within each network, source to user: all wires and references. A component stands for everything in it, because the source
    /// writes it as one value.
    pub(super) fn edges(&self) -> Vec<BTreeSet<usize>> {
        self.dependencies(true)
    }

    /// The same for wires alone, without those that bring the last frame.
    pub(super) fn within_frame(&self) -> Vec<BTreeSet<usize>> {
        self.dependencies(false)
    }

    fn dependencies(&self, all: bool) -> Vec<BTreeSet<usize>> {
        let mut out = vec![BTreeSet::new(); self.ops.len()];
        for (i, o) in self.ops.iter().enumerate() {
            let named = o.refs().filter(|_| all).flat_map(|(_, ids)| ids);
            let wires = o.wires.iter().filter(|_| all || !self.target.delays_wires(&o.object.class)).map(|w| &w.id);
            for id in wires.chain(named) {
                if let Some((from, to)) = self.place_index(id).and_then(|from| self.meet(from, i)) {
                    out[from].insert(to);
                }
            }
        }
        out
    }

    /// The members of every network, by the name of its component, in an order in which every operator stands after what it reads.
    pub(super) fn groups(&self, edges: &[BTreeSet<usize>]) -> Groups<'a> {
        let mut parts: BTreeMap<&str, Vec<Vec<usize>>> = BTreeMap::new();
        for m in components(edges) {
            parts.entry(folder_of(&self.ops[m[0]].object.name)).or_default().push(m);
        }
        parts.into_iter().map(|(home, parts)| (home, sorted(&parts, edges))).collect()
    }

    /// All operators in the order of the source.
    pub(super) fn walk(&self, home: &str, groups: &Groups, out: &mut Vec<usize>) {
        for i in groups.get(home).into_iter().flatten().flat_map(|g| &g.members) {
            out.push(*i);
            if self.ops[*i].open {
                self.walk(&self.ops[*i].object.name, groups, out);
            }
        }
    }
}

fn sorted(parts: &[Vec<usize>], edges: &[BTreeSet<usize>]) -> Vec<Group> {
    let part_of: BTreeMap<usize, usize> = parts.iter().enumerate().flat_map(|(c, m)| m.iter().map(move |i| (*i, c))).collect();
    let users: Vec<BTreeSet<usize>> = parts
        .iter()
        .enumerate()
        .map(|(c, m)| m.iter().flat_map(|i| &edges[*i]).filter_map(|j| part_of.get(j).copied()).filter(|d| *d != c).collect())
        .collect();
    let mut waiting = vec![0; parts.len()];
    users.iter().flatten().for_each(|d| waiting[*d] += 1);
    let mut ready: BTreeSet<usize> = (0..parts.len()).filter(|c| waiting[*c] == 0).collect();
    let mut out = vec![];
    while let Some(c) = ready.pop_first() {
        out.push(Group { members: parts[c].clone(), read: !users[c].is_empty() });
        for d in &users[c] {
            waiting[*d] -= 1;
            if waiting[*d] == 0 {
                ready.insert(*d);
            }
        }
    }
    out
}
