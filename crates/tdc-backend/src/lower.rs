//! Direct lowering of the logical program to native operators. No fallback: every value either has a
//! recipe or produces an explicit diagnostic.
mod borders;
mod layout;
mod operators;
mod policy;
mod source;
mod values;

pub use borders::components;
pub use policy::{AssetRule, Assets, Dir, Level, Policy};
pub use source::one_expression;

use layout::arrange;
pub use layout::node_name;
use serde_json::Value;
use std::collections::BTreeMap;
use std::rc::Rc;
use tdc_ir::graph::{Driver, EXTERNAL, FORMAT, Graph, Node, Origin, OriginMap, Wire};
use tdc_ir::ir::{Atom, Binding, Out, Program, Rhs, VId};
use tdc_schema::rules::Rule;
use tdc_schema::schema::Target;
use tdc_syntax::diag::{Diagnostic, Res, Span};
use tdc_types::scalar::Lit;

struct Lower<'a> {
    p: &'a Program,
    t: &'a Target,
    policy: &'a Policy<'a>,
    g: Graph,
    map: OriginMap,
    /// Physical source of each logical value.
    phys: BTreeMap<VId, Wire>,
    /// Values that are another channel than the first one of their source. A parameter can read one, a wire always brings all of them.
    picked: BTreeMap<VId, String>,
}

pub fn lower(p: &Program, t: &Target, policy: &Policy, root: &str, files: BTreeMap<String, String>) -> Res<(Graph, OriginMap)> {
    let g = Graph {
        format: FORMAT.into(),
        target: t.fingerprint(),
        build: t.catalog.build.clone(),
        root: root.into(),
        module: p.module.clone(),
        patch: p.patch.clone(),
        policy: policy.level.name().into(),
        nodes: vec![],
        externals: BTreeMap::new(),
        outputs: vec![],
        unresolved: vec![],
        blockers: vec![],
        pulses: vec![],
        generated: Default::default(),
        edges: Default::default(),
        ordered: Default::default(),
        optimized: None,
    };
    let mut l = Lower { p, t, policy, g, map: OriginMap { files, ..Default::default() }, phys: BTreeMap::new(), picked: BTreeMap::new() };
    for b in &p.bindings {
        l.place(b);
    }
    for b in &p.bindings {
        if let Err(d) = l.binding(b) {
            if d.code != "E460" && d.code != "E451" {
                return Err(d);
            }
            l.map.eliminated.push((b.path.clone(), d.message.clone()));
            l.g.blockers.push(*d);
        }
    }
    for (k, o) in &p.outputs {
        l.output(k, o);
    }
    l.missing_files();
    l.g.unresolved.sort();
    l.g.unresolved.dedup();
    l.finish_origins();
    arrange(&mut l.g.nodes);
    if l.g.blockers.is_empty() {
        l.g.check(t)?;
    }
    Ok((l.g, l.map))
}

impl<'a> Lower<'a> {
    /// The host finds an included file only in an operator.
    fn missing_files(&mut self) {
        let held: Vec<(String, String)> =
            self.g.nodes.iter().filter_map(|n| Some((n.id.clone(), n.content.as_ref()?.asset.clone()?))).collect();
        for (id, path) in &held {
            for x in self.policy.needs(path).into_iter().filter(|x| !held.iter().any(|h| h.1 == *x)) {
                self.note(format!("{id}: {path:?} needs {x:?}, which no operator of the program holds"));
            }
        }
    }

    /// Decides the physical address of a value before any operator is built, so that references may point forward.
    fn place(&mut self, b: &Binding) {
        let src = match &b.rhs {
            Rhs::External(n) => format!("{EXTERNAL}{n}"),
            Rhs::ReadPrev(s) => self.p.states[*s].id.clone(),
            _ => b.path.clone(),
        };
        self.phys.insert(b.id, Wire { src, out: 0 });
    }

    fn unsupported(&self, b: &Binding, what: &str) -> Box<Diagnostic> {
        Diagnostic::error("E460", format!("no native lowering for {what} at {}", b.path))
            .at(&b.origin.span)
            .path(&b.path)
            .contract(&self.t.adapters.name)
    }

    fn wire(&self, v: VId) -> Wire {
        self.phys[&v].clone()
    }

    fn port(&self, p: &tdc_ir::ir::PortRef) -> Wire {
        Wire { src: self.wire(p.node).src, out: p.out }
    }

    fn note(&mut self, s: String) {
        self.g.unresolved.push(s);
    }

    fn push(&mut self, b: &Binding, id: String, class: &str, inputs: Vec<Option<Wire>>, pass: &str) -> Res<usize> {
        let Some(c) = self.t.catalog.classes.get(class) else {
            return Err(self.unsupported(b, &format!("class {class}, which is absent from the catalog,")));
        };
        let i = self.g.nodes.len();
        let contract = self.t.adapters.classes.get(class);
        self.g.nodes.push(Node {
            name: node_name(&id),
            id: id.clone(),
            class: class.into(),
            family: c.family.clone(),
            state_id: contract.is_some_and(|k| k.stateful).then(|| id.clone()),
            position: [240 * i as i64, 0],
            inputs,
            params: BTreeMap::new(),
            content: None,
            after: vec![],
            effects: b.effects.clone(),
        });
        if !matches!(b.rhs, Rhs::Native(_)) {
            self.g.generated.insert(id.clone());
        }
        self.origin(b, &id, None, &b.origin, pass);
        Ok(i)
    }

    fn origin(&mut self, b: &Binding, id: &str, field: Option<String>, o: &tdc_syntax::syntax::Origin, pass: &str) {
        self.map.entries.push(Origin {
            physical: id.into(),
            field,
            logical: vec![b.path.clone()],
            spans: vec![o.span.clone()],
            calls: b.calls.clone(),
            macros: o.stack.clone(),
            passes: if b.calls.is_empty() { vec![pass.into()] } else { vec!["inline".into(), pass.into()] },
            inverse: None,
        });
    }

    /// Writes a constant and remembers whether a source literal can absorb a later edit.
    fn set(&mut self, b: &Binding, n: usize, param: &str, a: &Lit, src: Option<&Rc<tdc_syntax::syntax::Origin>>, pass: &str) -> Res<()> {
        let id = self.g.nodes[n].id.clone();
        self.g.nodes[n].params.insert(param.into(), Driver::Constant { value: a.json() });
        self.origin(b, &id, Some(format!("par.{param}")), src.unwrap_or(&b.origin), pass);
        if src.is_some_and(|o| o.stack.is_empty()) {
            self.map.entries.last_mut().expect("just pushed").inverse = Some("unique_literal".into());
        }
        Ok(())
    }

    fn derived(&mut self, b: &Binding, n: usize, param: &str, v: Value, pass: &str) {
        let id = self.g.nodes[n].id.clone();
        self.g.nodes[n].params.insert(param.into(), Driver::Constant { value: v });
        self.origin(b, &id, Some(format!("par.{param}")), &b.origin, pass);
    }

    /// Adds the operator that implements a generic operation in this target. The adapter file names it.
    fn operation(&mut self, b: &Binding, id: String, op: &str, inputs: Vec<Option<Wire>>, pass: &str) -> Res<(usize, &'a Rule)> {
        let rule = self.t.adapters.lowering.get(op);
        let rule = rule.ok_or_else(|| self.unsupported(b, &format!("operation `{op}`, for which the adapter file has no rule,")))?;
        let n = self.rule(b, id, rule, inputs, pass)?;
        Ok((n, rule))
    }

    fn rule(&mut self, b: &Binding, id: String, rule: &Rule, inputs: Vec<Option<Wire>>, pass: &str) -> Res<usize> {
        let n = self.push(b, id.clone(), &rule.class, inputs, pass)?;
        for (k, v) in &rule.values {
            self.derived(b, n, k, v.clone(), pass);
        }
        rule.notes.iter().for_each(|m| self.note(format!("{id}: {m}")));
        Ok(n)
    }

    /// Refuses another channel than the first one where a value goes on through a wire.
    fn first_channels(&self, b: &Binding, read: &[Atom]) -> Res<()> {
        let picked = read.iter().any(|a| matches!(a, Atom::Val(v) if self.picked.contains_key(v)));
        if !picked {
            return Ok(());
        }
        let fix = "give it to a parameter, or select it with an operator first and read the first channel of that one";
        Err(self.unsupported(b, "a calculation with another channel than the first").fix(fix, None))
    }

    fn binding(&mut self, b: &Binding) -> Res<()> {
        match &b.rhs {
            Rhs::Prim(_, args) => self.first_channels(b, args)?,
            Rhs::Lag { input, .. } => self.first_channels(b, std::slice::from_ref(input))?,
            _ => {}
        }
        match &b.rhs {
            Rhs::Input(name) => self.input(b, name),
            Rhs::External(name) => self.external(b, name),
            Rhs::Const(l) => self.constant(b, l),
            Rhs::Prim(op, args) => self.primitive(b, op, args),
            Rhs::Lag { state, input, attack, release } => {
                let (id, x) = (self.p.states[*state].id.clone(), self.atom(b, 0, input)?);
                self.lag(b, id, x, *attack, *release)
            }
            Rhs::ReadPrev(s) => self.feedback(b, &self.p.states[*s]),
            Rhs::Native(n) => self.native(b, n),
            Rhs::Region { .. } => {
                Err(Diagnostic::error("E451", format!("in-tick loop at {} has no native backend", b.path)).at(&b.origin.span).path(&b.path))
            }
            Rhs::Project(..) => Err(self.unsupported(b, "the result of an in-tick loop")),
            Rhs::Argument | Rhs::Forward => Err(self.unsupported(b, "an internal placeholder")),
        }
    }

    fn output(&mut self, k: &str, o: &Out) {
        let mut block = |code: &str, m: String| self.g.blockers.push(*Diagnostic::error(code, m).path(&format!("{}:{k}", self.p.patch)));
        let picked = |v: &VId| self.picked.contains_key(v);
        if matches!(o, Out::Atom(Atom::Val(v)) if picked(v)) || matches!(o, Out::Ports(v) if v.iter().any(picked)) {
            return block("E460", format!("output `{k}` is another channel than the first; name the operator, which gives all of them"));
        }
        let wires = match o {
            Out::Atom(Atom::Val(v)) => vec![self.phys[v].clone()],
            Out::Port(p) => vec![Wire { src: self.phys[&p.node].src.clone(), out: p.out }],
            Out::Ports(v) => v.iter().map(|x| self.phys[x].clone()).collect(),
            Out::List(_) => {
                block("E460", format!("output `{k}` is a collection without an export strategy; use `(separate-ports ...)`"));
                return;
            }
            Out::Atom(Atom::Lit(..)) | Out::Data(_) => {
                self.map.eliminated.push((format!("{}:{k}", self.p.patch), "static value; nothing to build".into()));
                return;
            }
        };
        self.g.outputs.push((k.into(), wires));
    }

    /// A literal used by several physical fields cannot absorb the edit of one of them.
    fn finish_origins(&mut self) {
        let mut uses: BTreeMap<Span, usize> = BTreeMap::new();
        for e in self.map.entries.iter().filter(|e| e.inverse.is_some()) {
            *uses.entry(e.spans[0].clone()).or_default() += 1;
        }
        for e in &mut self.map.entries {
            if e.inverse.is_some() && uses[&e.spans[0]] > 1 {
                e.inverse = None;
            }
        }
    }
}
