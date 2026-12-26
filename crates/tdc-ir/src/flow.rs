//! What has to be known before what within one frame.
//!
//! Every operator is a place, and so is every parameter that something drives. An operator needs its own parameters. A read of a parameter needs only
//! that parameter, everything else needs the whole operator. The kernel ranks these places, so two operators may read parameters of each other as
//! long as no value goes in a circle. The program and the finished network are both judged here.
use crate::graph::UNDER;
use crate::kernel::rank::{Dep, accept_temporal};
use std::collections::BTreeMap;
use tdc_schema::resolve::Reads;
use tdc_schema::schema::Target;

/// What an operator or one of its parameters needs. Operators have numbers.
#[derive(Clone, Debug, PartialEq)]
pub enum Need<'a> {
    /// What an operator gives, by a wire, a channel, a property or an order. `late`: as it was one frame before.
    Data { from: usize, late: bool },
    /// The value of one parameter, for which its operator does not have to cook.
    Value { of: usize, param: &'a str },
    /// An operator that a parameter names, such as the one above it. That is all of it, unless the contracts know better.
    Named { it: usize, late: bool },
}

/// Everything that one operator needs.
#[derive(Clone, Debug, Default)]
pub struct Uses<'a> {
    pub class: &'a str,
    pub data: Vec<Need<'a>>,
    /// Only parameters that need something.
    pub params: Vec<(&'a str, Vec<Need<'a>>)>,
}

impl Uses<'_> {
    /// The first operator that a parameter names.
    fn named(&self, param: &str) -> Option<usize> {
        let (_, needs) = self.params.iter().find(|p| p.0 == param)?;
        needs.iter().find_map(|n| if let Need::Named { it, .. } = n { Some(*it) } else { None })
    }
}

/// An operator, or one of its parameters.
pub type Place<'a> = (usize, Option<&'a str>);

pub struct Flow<'a> {
    /// The operators come first, in their order.
    places: Vec<Place<'a>>,
    operators: usize,
    deps: Vec<Dep>,
}

impl<'a> Flow<'a> {
    pub fn of(all: &[Uses<'a>], t: &Target) -> Flow<'a> {
        let mut places: Vec<Place> = (0..all.len()).map(|i| (i, None)).collect();
        places.extend(all.iter().enumerate().flat_map(|(i, u)| u.params.iter().map(move |p| (i, Some(p.0)))));
        let index: BTreeMap<Place, usize> = places.iter().enumerate().map(|(at, p)| (*p, at)).collect();
        let mut deps = vec![];
        for (i, u) in all.iter().enumerate() {
            let mut needs: Vec<(usize, &str, &Need)> = u.data.iter().map(|n| (i, "", n)).collect();
            for (k, all) in &u.params {
                let to = index[&(i, Some(*k))];
                deps.push(Dep { from: to, to: i, delayed: false });
                needs.extend(all.iter().map(|n| (to, *k, n)));
            }
            for (to, param, need) in needs {
                match *need {
                    Need::Data { from, late } => deps.push(Dep { from, to, delayed: late }),
                    // One that nothing drives does not wait for anything.
                    Need::Value { of, param } => {
                        deps.extend(index.get(&(of, Some(param))).map(|from| Dep { from: *from, to, delayed: false }))
                    }
                    Need::Named { it, late } => match t.reads(u.class, param).filter(|_| !late) {
                        Some(r) => deps.extend(partly(all, &index, u, it, r).into_iter().map(|from| Dep { from, to, delayed: false })),
                        None => deps.push(Dep { from: it, to, delayed: late }),
                    },
                }
            }
        }
        Flow { places, operators: all.len(), deps }
    }

    /// An evaluation order for one frame: the rank of every operator. Nothing if a value depends on itself.
    pub fn ranks(&self) -> Option<Vec<u64>> {
        let mut r = accept_temporal(self.places.len(), &self.deps)?;
        r.truncate(self.operators);
        Some(r)
    }

    /// The shortest circle, for the diagnostic.
    pub fn cycle(&self) -> Option<Vec<Place<'a>>> {
        self.cycle_through(&|_| true)
    }

    /// The shortest circle that leads through one of these operators. There may be others.
    pub fn cycle_through(&self, which: &dyn Fn(usize) -> bool) -> Option<Vec<Place<'a>>> {
        // The search looks from every place, so the kernel answers first.
        if accept_temporal(self.places.len(), &self.deps).is_some() {
            return None;
        }
        let starts = (0..self.places.len()).filter(|i| which(self.places[*i].0));
        Some(find_cycle(self.places.len(), &self.deps, starts)?.into_iter().map(|i| self.places[i]).collect())
    }
}

/// What reads each value within one frame, in the order of `deps`.
pub(crate) fn readers(n: usize, deps: &[Dep]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = vec![vec![]; n];
    for d in deps.iter().filter(|d| !d.delayed && d.from < n && d.to < n) {
        out[d.from].push(d.to);
    }
    out
}

/// Everything that something leads to from `a`, and `a` itself. `out` lists what reads each value.
pub(crate) fn reached(out: &[Vec<usize>], a: usize) -> Vec<bool> {
    let mut seen = vec![false; out.len()];
    let mut stack = vec![a];
    while let Some(x) = stack.pop() {
        if !std::mem::replace(&mut seen[x], true) {
            stack.extend(&out[x]);
        }
    }
    seen
}

/// Shortest instantaneous cycle through one of `starts`, for the diagnostic.
pub fn find_cycle(n: usize, deps: &[Dep], starts: impl Iterator<Item = usize>) -> Option<Vec<usize>> {
    let out = readers(n, deps);
    // The first of several that are equally short.
    starts.filter_map(|start| cycle_from(&out, start)).min_by_key(Vec::len)
}

/// Shortest way from a value back to itself. `out` lists what reads each value.
fn cycle_from(out: &[Vec<usize>], start: usize) -> Option<Vec<usize>> {
    let mut prev = vec![usize::MAX; out.len()];
    let mut queue = std::collections::VecDeque::from([start]);
    while let Some(a) = queue.pop_front() {
        for &b in &out[a] {
            if b == start {
                let back = std::iter::successors(Some(a), |x| (*x != start).then(|| prev[*x]));
                let mut path: Vec<usize> = std::iter::once(start).chain(back).collect();
                path.reverse();
                return Some(path);
            }
            if prev[b] == usize::MAX {
                prev[b] = a;
                queue.push_back(b);
            }
        }
    }
    None
}

/// Groups of values that need each other within one frame, each in ascending order, the group with the smallest number first.
pub(crate) fn entangled(n: usize, deps: &[Dep]) -> Vec<Vec<usize>> {
    if accept_temporal(n, deps).is_some() {
        return vec![];
    }
    let back: Vec<Dep> = deps.iter().map(|d| Dep { from: d.to, to: d.from, delayed: d.delayed }).collect();
    let (out, back) = (readers(n, deps), readers(n, &back));
    let mut groups: Vec<Vec<usize>> = vec![];
    for i in 0..n {
        if !groups.iter().any(|g| g.contains(&i)) {
            let (to, from) = (reached(&out, i), reached(&back, i));
            groups.push((i..n).filter(|j| to[*j] && from[*j]).collect());
        }
    }
    groups.retain(|g| g.len() > 1);
    groups
}

/// The places behind an operator that `u` names, where it does not read all of it.
fn partly(all: &[Uses], index: &BTreeMap<Place, usize>, u: &Uses, it: usize, r: &Reads) -> Vec<usize> {
    let above = |i: usize| all[i].named(UNDER);
    let mut chain = vec![it];
    if let Some(end) = r.up_to.as_ref().and_then(|p| u.named(p)) {
        while chain.last() != Some(&end) {
            match above(chain[chain.len() - 1]) {
                Some(up) if !chain.contains(&up) => chain.push(up),
                // Not the chain that the contract speaks of.
                _ => return vec![it],
            }
        }
    }
    let mut out: Vec<usize> = above(chain[chain.len() - 1]).into_iter().collect();
    for i in chain {
        let kept = all[i].params.iter().map(|p| p.0).filter(|p| *p != UNDER && !r.without.iter().any(|w| w == p));
        out.extend(kept.map(|p| index[&(i, Some(p))]));
        out.extend(all[i].data.iter().filter_map(|n| if let Need::Data { from, late: false } = n { Some(*from) } else { None }));
    }
    out
}

#[cfg(test)]
#[test]
fn the_same_cycle_is_reported_every_time() {
    let dep = |(from, to, delayed)| Dep { from, to, delayed };
    // Two of the same length, a longer one, and one that a delay opens.
    let deps: Vec<Dep> =
        [(4, 3, false), (3, 4, false), (2, 1, false), (1, 2, false), (2, 3, false), (3, 1, false), (0, 1, false), (1, 0, true)]
            .map(dep)
            .to_vec();
    assert_eq!(find_cycle(5, &deps, 0..5), Some(vec![1, 2, 1]));
    assert_eq!(find_cycle(5, &deps, [3, 1].into_iter()), Some(vec![3, 4, 3]));
    assert_eq!(find_cycle(5, &deps, 0..1), None);
    assert_eq!(entangled(5, &deps), [vec![1, 2, 3, 4]]);
    assert_eq!(entangled(5, &deps[6..]), Vec::<Vec<usize>>::new());
    // One value that needs itself is a cycle and no group.
    let own = [dep((0, 0, false))];
    assert_eq!((find_cycle(1, &own, 0..1), entangled(1, &own)), (Some(vec![0, 0]), vec![]));
}
