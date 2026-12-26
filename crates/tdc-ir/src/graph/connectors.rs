//! The operators at the borders of components and the connectors that they stand for.
use super::{Driver, ENTER, Graph, LEAVE, Node, Wire, border};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

impl Graph {
    /// Operators that lead wires through the border of a component, by component, side and connector.
    pub(super) fn borders(&self) -> BTreeMap<(&str, &str, u32), usize> {
        let mut m = BTreeMap::new();
        for (i, n) in self.nodes.iter().enumerate() {
            let Some((home, side)) = border(&n.id).filter(|_| self.edges.contains(&n.id)) else { continue };
            // Its only setting is the place among the connectors.
            if let Some(Driver::Constant { value }) = n.params.values().next() {
                m.insert((home, side, value.as_f64().unwrap_or(0.0) as u32), i);
            }
        }
        m
    }

    /// The same network without the operators at the borders of components: every reader reads its real source.
    pub fn direct(&self) -> Graph {
        let borders = self.borders();
        let real = |w: &Wire| {
            let mut w = w.clone();
            for _ in 0..self.nodes.len() {
                let leave = borders.get(&(w.src.as_str(), LEAVE, w.out)).and_then(|i| self.nodes[*i].inputs.first()?.clone());
                let enter = || {
                    let (home, _) = border(&w.src).filter(|b| b.1 == ENTER && self.edges.contains(&w.src))?;
                    let slot = borders.iter().find(|(k, i)| k.0 == home && k.1 == ENTER && self.nodes[**i].id == w.src)?.0.2;
                    self.node(home)?.inputs.get(slot as usize)?.clone()
                };
                match leave.or_else(enter) {
                    Some(next) => w = next,
                    None => break,
                }
            }
            w
        };
        let mut g = self.clone();
        let gone: BTreeSet<&str> = borders.values().map(|i| self.nodes[*i].id.as_str()).collect();
        g.nodes.retain(|n| !gone.contains(n.id.as_str()));
        for n in &mut g.nodes {
            if n.id.ends_with("/@") {
                n.inputs.clear();
            }
            n.inputs.iter_mut().flatten().for_each(|w| *w = real(w));
            for d in n.params.values_mut() {
                let id = |x: &mut String| *x = real(&Wire { src: x.clone(), out: 0 }).src;
                match d {
                    Driver::Reference { target } => id(target),
                    Driver::References { targets } => targets.iter_mut().for_each(id),
                    Driver::Expression { reads, values, .. } => {
                        reads.iter_mut().for_each(id);
                        *values = std::mem::take(values)
                            .into_iter()
                            .map(|(mut k, v)| {
                                id(&mut k);
                                (k, v)
                            })
                            .collect();
                    }
                    _ => {}
                }
            }
        }
        g.outputs.iter_mut().flat_map(|o| &mut o.1).for_each(|w| *w = real(w));
        g
    }

    /// Gives connectors that exist already their places back: `known` tells the place of an operator at a border, new ones come after those.
    /// Without it, one more reader in front would push every wire of the component to the next connector. An order that the program wrote stays.
    pub fn keep_connectors(&mut self, known: &dyn Fn(&Node) -> Option<f64>) {
        let mut sides: BTreeMap<(String, &'static str), Vec<(u32, usize)>> = BTreeMap::new();
        for ((home, side, k), i) in self.borders() {
            let side = if side == ENTER { ENTER } else { LEAVE };
            if side == LEAVE || !self.ordered.contains(home) {
                sides.entry((home.into(), side)).or_default().push((k, i));
            }
        }
        for ((home, side), list) in sides {
            let place = |x: &(u32, usize)| known(&self.nodes[x.1]).map_or((1, f64::from(x.0)), |v| (0, v));
            let mut want: Vec<((i32, f64), (u32, usize))> = list.iter().map(|x| (place(x), *x)).collect();
            want.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let to: BTreeMap<u32, u32> = want.iter().enumerate().map(|(n, x)| (x.1.0, n as u32)).collect();
            if to.iter().all(|(a, b)| a == b) {
                continue;
            }
            for (k, i) in &list {
                if let Some(d) = self.nodes[*i].params.values_mut().next() {
                    *d = Driver::Constant { value: json!(f64::from(to[k])) };
                }
            }
            if side == LEAVE {
                for w in self.nodes.iter_mut().flat_map(|n| n.inputs.iter_mut().flatten()).filter(|w| w.src == home) {
                    w.out = to.get(&w.out).copied().unwrap_or(w.out);
                }
            } else if let Some(n) = self.nodes.iter_mut().find(|n| n.id == home) {
                let old = n.inputs.clone();
                for (k, w) in old.into_iter().enumerate() {
                    if let Some(at) = to.get(&(k as u32)) {
                        n.inputs[*at as usize] = w;
                    }
                }
            }
        }
    }
}
