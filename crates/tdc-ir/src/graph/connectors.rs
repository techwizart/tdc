//! The operators at the borders of components and the connectors that they stand for.
use super::{Driver, ENTER, Graph, LEAVE, NAMED, Node, Wire, border, container, leaf};
use std::collections::{BTreeMap, BTreeSet};
use tdc_schema::schema::Target;

/// A component and one of its sides.
pub type Side<'a> = (&'a str, &'static str);

/// The side of a component at which operators of a class stand, and the parameter that says at which place.
pub fn connector<'t>(t: &'t Target, class: &str) -> Option<(&'static str, &'t str)> {
    t.adapters.lowering.iter().filter(|r| r.1.class == class).find_map(|(k, r)| {
        let side = [("enter ", ENTER), ("leave ", LEAVE)].into_iter().find(|x| k.starts_with(x.0))?.1;
        Some((side, r.operands.get("order")?.as_str()))
    })
}

/// A name as TouchDesigner compares it: digits count as one number.
fn parts(name: &str) -> Vec<(char, usize, &str)> {
    let (mut rest, mut out) = (name, vec![]);
    while let Some(c) = rest.chars().next() {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (head, tail) = rest.split_at(digits.max(c.len_utf8()));
        let number = if digits > 0 { head.trim_start_matches('0') } else { "" };
        out.push((if digits > 0 { '0' } else { c }, number.len(), number));
        rest = tail;
    }
    out
}

/// An In or Out operator: its place, or nothing where that is computed, its name in the component, and what stands for it.
pub type Seat<'a, T> = (Option<f64>, &'a str, T);

/// Puts the In or Out operators of one component, given by place and name, into the order of their connectors. This is the one rule for it: the lowest place first, and equal
/// places by name, `in2` before `in10` (measured in 2025.33230). False if nobody knows the order: a place is computed, or two names differ only in zeros before a number.
pub fn in_order<T>(list: &mut [Seat<T>]) -> bool {
    // Adding zero makes one zero of both.
    let place = |x: &Seat<T>| x.0.unwrap_or(0.0) + 0.0;
    let by = |a: &Seat<T>, b: &Seat<T>| place(a).total_cmp(&place(b)).then_with(|| parts(a.1).cmp(&parts(b.1)));
    list.sort_by(|a, b| by(a, b).then_with(|| a.1.cmp(b.1)));
    list.windows(2).all(|w| w[0].0.is_some() && w[1].0.is_some() && by(&w[0], &w[1]).is_lt())
}

/// The In or Out operators of one component.
pub struct Connectors {
    /// Their indices, in the order of the connectors.
    pub nodes: Vec<usize>,
    /// Whether that order is known.
    pub known: bool,
    /// The last place, if none is computed.
    pub last: Option<f64>,
}

impl Node {
    /// The place of an In or Out operator among those of its component. The first one where the program says none, and nothing where it is computed.
    fn place(&self, t: &Target) -> Option<f64> {
        match connector(t, &self.class).and_then(|(_, order)| self.params.get(order)) {
            None | Some(Driver::ResetToDefault) => Some(0.0),
            Some(Driver::Constant { value }) => value.as_f64(),
            _ => None,
        }
    }

    /// The name in its own network, also before the names of the graph are settled.
    fn called(&self) -> &str {
        let said = if let Some(Driver::Constant { value }) = self.params.get(NAMED) { value.as_str() } else { None };
        said.unwrap_or_else(|| leaf(&self.name))
    }
}

impl Graph {
    /// The In and Out operators of every component: those that the program names, and those that the compiler makes.
    pub fn connectors(&self, t: &Target) -> BTreeMap<Side<'_>, Connectors> {
        let mut sides: BTreeMap<Side, Vec<Seat<usize>>> = BTreeMap::new();
        for (i, n) in self.nodes.iter().enumerate() {
            let (Some(home), Some((side, _))) = (container(&n.id), connector(t, &n.class)) else { continue };
            sides.entry((home, side)).or_default().push((n.place(t), n.called(), i));
        }
        let ordered = |mut list: Vec<Seat<usize>>| {
            let known = in_order(&mut list);
            let last = list.iter().map(|x| x.0).reduce(|a, b| a.and(b)).flatten();
            Connectors { nodes: list.into_iter().map(|x| x.2).collect(), known, last }
        };
        sides.into_iter().map(|(side, list)| (side, ordered(list))).collect()
    }

    /// The same operators by component, side and connector.
    pub fn borders(&self, t: &Target) -> BTreeMap<(&str, &'static str, u32), usize> {
        let mut out = BTreeMap::new();
        for ((home, side), c) in self.connectors(t) {
            out.extend(c.nodes.into_iter().enumerate().map(|(k, i)| ((home, side, k as u32), i)));
        }
        out
    }

    /// The same network without the operators at the borders of components: every reader reads its real source.
    pub fn direct(&self, t: &Target) -> Graph {
        let borders = self.borders(t);
        let made = |i: &usize| self.edges.contains(&self.nodes[*i].id);
        let real = |w: &Wire| {
            let mut w = w.clone();
            for _ in 0..self.nodes.len() {
                let leave = borders.get(&(w.src.as_str(), LEAVE, w.out)).and_then(|i| match made(i) {
                    true => self.nodes[*i].inputs.first()?.clone(),
                    false => Some(Wire { src: self.nodes[*i].id.clone(), out: 0 }),
                });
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
        let gone: BTreeSet<&str> = borders.values().filter(|i| made(i)).map(|i| self.nodes[*i].id.as_str()).collect();
        g.nodes.retain(|n| !gone.contains(n.id.as_str()));
        for n in &mut g.nodes {
            if n.id.ends_with("/@") {
                // What an In operator of the program gets stays.
                let own = |k: usize| borders.get(&(n.id.as_str(), ENTER, k as u32)).is_some_and(|i| !made(i));
                n.inputs = std::mem::take(&mut n.inputs).into_iter().enumerate().map(|(k, w)| w.filter(|_| own(k))).collect();
                n.inputs.truncate(n.inputs.iter().rposition(Option::is_some).map_or(0, |i| i + 1));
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
    pub fn keep_connectors(&mut self, t: &Target, known: &dyn Fn(&Node) -> Option<f64>) {
        let mut sides: BTreeMap<(String, &'static str), Vec<(u32, usize)>> = BTreeMap::new();
        // Those that the program names have the place that it says.
        for ((home, side, k), i) in self.borders(t).into_iter().filter(|x| self.edges.contains(&self.nodes[x.1].id)) {
            if side == LEAVE || !self.ordered.contains(home) {
                sides.entry((home.into(), side)).or_default().push((k, i));
            }
        }
        for ((home, side), list) in sides {
            let place = |x: &(u32, usize)| known(&self.nodes[x.1]).map_or((1, f64::from(x.0)), |v| (0, v));
            let mut want: Vec<((i32, f64), (u32, usize))> = list.iter().map(|x| (place(x), *x)).collect();
            want.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let to: BTreeMap<u32, u32> = want.iter().zip(&list).map(|(x, free)| (x.1.0, free.0)).collect();
            if to.iter().all(|(a, b)| a == b) {
                continue;
            }
            let places: BTreeMap<u32, Driver> =
                list.iter().filter_map(|(k, i)| Some((*k, self.nodes[*i].params.values().next()?.clone()))).collect();
            for (k, i) in &list {
                if let (Some(d), Some(place)) = (self.nodes[*i].params.values_mut().next(), places.get(&to[k])) {
                    *d = place.clone();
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
