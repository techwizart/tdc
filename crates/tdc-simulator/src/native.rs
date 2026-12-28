//! Reference model of a native graph, operator by operator. The optimizer is compared with the reference build here,
//! after lowering, where a logical simulation can no longer see a difference.
use crate::sim::{Val, class_model, slots};
use std::collections::{BTreeMap, HashMap};
use tdc_ir::graph::{Driver, Graph, Node};
use tdc_schema::rules::Model;
use tdc_schema::schema::Target;
use tdc_types::scalar::Lit;

pub struct NativeSim<'a> {
    g: &'a Graph,
    t: &'a Target,
    memory: HashMap<&'a str, f32>,
    last: HashMap<&'a str, f32>,
}

impl<'a> NativeSim<'a> {
    pub fn new(g: &'a Graph, t: &'a Target) -> NativeSim<'a> {
        NativeSim { g, t, memory: HashMap::new(), last: HashMap::new() }
    }

    fn model(&self, n: &Node) -> Option<&'a Model> {
        self.t.adapters.classes.get(&n.class)?.model.as_ref()
    }

    /// One tick. `inputs` gives the value of operators without a model, such as interface inputs, by id.
    pub fn step(&mut self, inputs: &BTreeMap<String, f32>, dt: f64) -> BTreeMap<String, Val> {
        let mut done: BTreeMap<String, Val> = BTreeMap::new();
        // The graph has no instantaneous cycle, so every round finishes at least one operator.
        while done.len() < self.g.nodes.len() {
            let before = done.len();
            for n in &self.g.nodes {
                if !done.contains_key(&n.id)
                    && let Some(v) = self.node(n, inputs, &done, dt)
                {
                    done.insert(n.id.clone(), v);
                }
            }
            if done.len() == before {
                break;
            }
        }
        for n in &self.g.nodes {
            if let Some(Model::Delay { source }) = self.model(n)
                && let Some(Driver::Reference { target }) = n.params.get(source)
                && let Some(x) = done.get(target).and_then(Val::f32)
            {
                self.last.insert(&n.id, x);
            }
        }
        done
    }

    fn node(&mut self, n: &'a Node, inputs: &BTreeMap<String, f32>, done: &BTreeMap<String, Val>, dt: f64) -> Option<Val> {
        if let Some(x) = inputs.get(&n.id) {
            return Some(Val::Lit(Lit::F32(*x)));
        }
        let model = self.model(n);
        let mut wires = vec![];
        for w in slots(&n.inputs) {
            let w = match w {
                Ok(w) => w,
                Err(gap) => {
                    wires.push(gap);
                    continue;
                }
            };
            wires.push(if w.out == 0 { done.get(&w.src)?.clone() } else { Val::Unsupported("secondary outputs are not modeled".into()) });
        }
        let mut par = BTreeMap::new();
        for (k, d) in &n.params {
            let v = match d {
                Driver::Constant { value } => match value {
                    serde_json::Value::Bool(b) => Lit::Bool(*b),
                    serde_json::Value::String(s) => Lit::Str(s.clone()),
                    v => Lit::F32(v.as_f64().unwrap_or(f64::NAN) as f32),
                },
                Driver::Reference { .. } if matches!(model, Some(Model::Delay { source }) if source == k) => continue,
                Driver::ResetToDefault => continue,
                d => match d.follows().map(|s| done.get(s)) {
                    Some(None) => return None,
                    Some(Some(Val::Lit(l))) => l.clone(),
                    _ => return Some(Val::Unsupported(format!("{}.{k} is not a modeled value", n.class))),
                },
            };
            par.insert(k.clone(), v);
        }
        let prev = self.last.get(n.id.as_str()).copied().unwrap_or(0.0);
        let memory = self.memory.entry(&n.id).or_insert(0.0);
        Some(class_model(&n.class, model, &wires, &par, prev, dt, memory))
    }
}
