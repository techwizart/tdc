//! What has to be known before what within one frame.
//!
//! Every operator is a place, and so is every parameter that something drives. An operator needs its own parameters. A read of a parameter needs only
//! that parameter, everything else needs the whole operator. The kernel ranks these places, so two operators may read parameters of each other as
//! long as no value goes in a circle. The program and the finished network are both judged here.
use crate::graph::UNDER;
use crate::kernel::rank::{Dep, accept_temporal};
use crate::validate::find_cycle;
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
