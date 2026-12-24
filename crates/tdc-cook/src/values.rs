//! Follows values, where that is possible, to tell whether a result changed. Separate from scheduling: without it an
//! operator that reports changes only is simply open.
use crate::contract::State;
use crate::network::Network;
use std::collections::{BTreeMap, HashMap};
use tdc_ir::graph::Graph;
use tdc_ir::kernel::cook::Tri;
use tdc_schema::schema::Target;
use tdc_simulator::native::NativeSim;

/// Values of operators that change only when a parameter is set.
#[derive(Clone, Debug, Default)]
pub struct Values(HashMap<String, u32>);

impl Values {
    /// Looks at the operators that report changes only, and at what they read.
    pub fn of(g: &Graph, t: &Target, n: &Network) -> Values {
        let mut before: Vec<Vec<usize>> = vec![vec![]; n.ops.len()];
        for d in &n.deps {
            before[d.to].push(d.from);
        }
        let mut found = HashMap::new();
        let mut need = vec![false; n.ops.len()];
        let mut ask = vec![];
        for (i, _) in n.ops.iter().enumerate().filter(|(_, o)| o.selective) {
            let (mut stack, mut seen, mut met) = (vec![i], vec![i], vec![false; n.ops.len()]);
            met[i] = true;
            let mut fixed = true;
            while let Some(k) = stack.pop() {
                let o = &n.ops[k];
                fixed &= !o.external
                    && o.flags == Default::default()
                    && o.moving == Tri::No
                    && o.standing == Tri::No
                    && o.state == Some(State::None);
                if !fixed {
                    break;
                }
                for &b in &before[k] {
                    if !std::mem::replace(&mut met[b], true) {
                        seen.push(b);
                        stack.push(b);
                    }
                }
            }
            // The barrier itself has parameters that the numeric model does not know. Its only input has the same value.
            if let (true, [from]) = (fixed, &before[i][..]) {
                seen.iter().filter(|k| **k != i).for_each(|k| need[*k] = true);
                ask.push((i, *from));
            }
        }
        if ask.is_empty() {
            return Values::default();
        }
        let mut part = g.clone();
        part.nodes.retain(|x| need[n.index[&x.id]]);
        let v = NativeSim::new(&part, t).step(&BTreeMap::new(), 1.0 / 60.0);
        for (i, from) in ask {
            if let Some(x) = v.get(&n.ops[from].id).and_then(|v| v.f32()) {
                found.insert(n.ops[i].id.clone(), x.to_bits());
            }
        }
        Values(found)
    }

    pub fn get(&self, id: &str) -> Option<u32> {
        self.0.get(id).copied()
    }
}
