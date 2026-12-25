//! Cycles within a frame, and the order in which the rest of the network follows its links.
use super::Network;
use crate::contract::Level;
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::kernel::cook::{Link, Tri, both};

impl Network {
    /// Finds cycles, takes them apart and orders the rest.
    pub(super) fn arrange(&mut self) {
        self.take_cycles_apart();
        self.sort();
        self.link();
    }

    /// Marks the dependencies that close a cycle and the operators in it, about which nothing is certain.
    fn take_cycles_apart(&mut self) {
        let mut next: Vec<Vec<usize>> = vec![vec![]; self.ops.len()];
        for d in self.deps.iter().filter(|d| !d.delayed) {
            next[d.from].push(d.to);
        }
        let group = components(&next);
        let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, c) in group.iter().enumerate() {
            members.entry(*c).or_default().push(i);
        }
        for d in self.deps.iter_mut().filter(|d| !d.delayed && group[d.from] == group[d.to]) {
            d.cyclic = true;
            d.asks = both(d.asks, Tri::Maybe);
            d.tells = both(d.tells, Tri::Maybe);
        }
        let own: BTreeSet<usize> = self.deps.iter().filter(|d| d.cyclic).map(|d| d.to).collect();
        self.cycles = members.into_values().filter(|m| m.iter().any(|i| own.contains(i))).collect();
        self.cycles.sort();
        for i in self.cycles.iter().flatten() {
            let o = &mut self.ops[*i];
            o.moving = o.moving.max(Tri::Maybe);
            o.standing = o.standing.max(Tri::Maybe);
            o.level = Level::Unknown;
            o.unknown.push("cycle within a frame".into());
        }
    }

    /// Orders the operators so that every one comes after those that it reads, the earliest first.
    fn sort(&mut self) {
        let n = self.ops.len();
        let mut missing = vec![0usize; n];
        let mut after: Vec<Vec<usize>> = vec![vec![]; n];
        for d in self.deps.iter().filter(|d| !d.delayed && !d.cyclic) {
            missing[d.to] += 1;
            after[d.from].push(d.to);
        }
        let mut ready: BTreeSet<usize> = (0..n).filter(|i| missing[*i] == 0).collect();
        while let Some(i) = ready.pop_first() {
            self.order.push(i);
            for &t in &after[i] {
                missing[t] -= 1;
                if missing[t] == 0 {
                    ready.insert(t);
                }
            }
        }
        self.position = vec![0; n];
        for (p, i) in self.order.iter().enumerate() {
            self.position[*i] = p;
        }
    }

    /// The dependencies for the kernel, by position.
    fn link(&mut self) {
        let (late, mut now): (Vec<usize>, Vec<usize>) = (0..self.deps.len()).partition(|k| self.deps[*k].delayed || self.deps[*k].cyclic);
        now.sort_by_key(|k| (self.position[self.deps[*k].to], self.position[self.deps[*k].from], *k));
        self.links = now
            .iter()
            .map(|k| {
                let d = &self.deps[*k];
                Link { from: self.position[d.from], to: self.position[d.to], asks: d.asks, tells: d.tells }
            })
            .collect();
        (self.behind, self.late) = (now, late);
    }
}

/// Strongly connected components without recursion. Equal numbers: same component.
fn components(next: &[Vec<usize>]) -> Vec<usize> {
    const NEW: usize = usize::MAX;
    let n = next.len();
    let (mut seen, mut low, mut group) = (vec![NEW; n], vec![0; n], vec![NEW; n]);
    let (mut stack, mut count) = (vec![], 0);
    for start in 0..n {
        if seen[start] != NEW {
            continue;
        }
        let mut work = vec![(start, 0)];
        while let Some((v, at)) = work.pop() {
            if at == 0 {
                (seen[v], low[v]) = (count, count);
                count += 1;
                stack.push(v);
            }
            if let Some(&w) = next[v].get(at) {
                work.push((v, at + 1));
                if seen[w] == NEW {
                    work.push((w, 0));
                } else if group[w] == NEW {
                    low[v] = low[v].min(seen[w]);
                }
                continue;
            }
            if low[v] == seen[v] {
                while let Some(w) = stack.pop() {
                    group[w] = v;
                    if w == v {
                        break;
                    }
                }
            }
            if let Some(&(parent, _)) = work.last() {
                low[parent] = low[parent].min(low[v]);
            }
        }
    }
    group
}
