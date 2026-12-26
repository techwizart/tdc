//! Prints the operators that are left as source text.
use super::order::{Group, Groups, cyclic};
use super::{Importer, KEEP, Par, leaf};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use tdc_backend::snapshot::Object;
use tdc_compiler::builtins::NAMES;
use tdc_compiler::native::RESERVED;
use tdc_ir::graph::{CONTROLS, EMPTY, INITIAL, ROOT_NAME, UNDER, folder_of};
use tdc_schema::resolve::Fit;
use tdc_syntax::expand::SPECIAL;
use tdc_syntax::syntax::quote;

/// The innermost network in which both names stand.
fn common<'x>(a: &'x str, b: &str) -> &'x str {
    let (mut home, mut at) = ("", 0);
    for (p, q) in folder_of(a).split('/').zip(folder_of(b).split('/')) {
        if p != q || p.is_empty() {
            break;
        }
        at += p.len();
        home = &a[..at];
        at += 1;
    }
    home
}

/// Local name of an operator. `-` never occurs in operator names, so renamed binders stay unique.
fn binder(name: &str) -> String {
    if is_word(name) { format!("{name}-op") } else { name.to_string() }
}

/// Whether the compiler reads this name as its own, so that a name in the source would hide it.
fn is_word(name: &str) -> bool {
    SPECIAL.contains(&name) || NAMES.contains(&name) || ["true", "false"].contains(&name)
}

/// What the text of every network needs to know about the whole program. Made once, when no operator changes any more.
struct Shape<'a> {
    edges: Vec<BTreeSet<usize>>,
    groups: Groups<'a>,
    /// Results of the program: operators themselves, for a component what it gives.
    shown: Vec<usize>,
    /// Operators in a component that something outside of it names, by component, in the order of the snapshot.
    exposed: BTreeMap<&'a str, BTreeSet<usize>>,
    /// Components that something in them names.
    named: BTreeSet<usize>,
    /// Classes with several external writers.
    writers: BTreeSet<String>,
}

impl Shape<'_> {
    /// Operators of a network that nothing in it reads: its only observable results.
    fn results(&self, home: &str) -> Vec<usize> {
        self.groups.get(home).into_iter().flatten().filter_map(Group::result).collect()
    }
}

/// The components around a name, the inner ones first.
fn around(name: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(folder_of(name)), |n| Some(folder_of(n))).take_while(|n| !n.is_empty())
}

impl<'a> Importer<'a> {
    fn shape(&self) -> Shape<'a> {
        let edges = self.edges();
        let groups = self.groups(&edges);
        let mut s =
            Shape { edges, groups, shown: vec![], exposed: BTreeMap::new(), named: BTreeSet::new(), writers: self.several_writers() };
        s.shown = self.shown("", &s);
        for (i, o) in self.ops.iter().enumerate() {
            let wires = o.wires.iter().filter(|_| self.lists_inputs(o)).map(|w| &w.id);
            for j in wires.chain(o.refs().flat_map(|(_, ids)| ids)).filter_map(|id| self.place_index(id)) {
                let (name, reader) = (self.ops[j].object.name.as_str(), self.ops[i].object.name.as_str());
                let outside = |home: &&str| !reader.strip_prefix(*home).is_some_and(|r| r.starts_with('/'));
                for home in around(name).filter(|_| !self.holds(i, j)).filter(outside) {
                    s.exposed.entry(home).or_default().insert(j);
                }
            }
            for j in o.refs().flat_map(|(_, ids)| ids).filter_map(|id| self.place_index(id)).filter(|j| self.holds(*j, i)) {
                s.named.insert(j);
            }
        }
        for j in &s.shown {
            for home in around(&self.ops[*j].object.name) {
                s.exposed.entry(home).or_default().insert(*j);
            }
        }
        s
    }

    pub(super) fn source(&mut self, module: &str) -> String {
        let shape = self.shape();
        // The host does not record an order between external writers.
        for c in &shape.writers {
            self.note(format!(
                "several {c} operators write outside the network; `:resource` treats their targets as distinct, which is not confirmed"
            ));
        }
        let mut s = format!(
            "(module {module})\n; Imported from an observed network. One form per operator; original abstractions are not recovered.\n"
        );
        for o in &self.ops {
            for (k, p) in &o.params {
                if let Par::Wide(x) = p {
                    let _ = writeln!(s, "(def {} F64 {x})", wide_name(&o.object.name, k));
                }
            }
        }
        let top = self.object(ROOT_NAME).and_then(|o| self.controls(o));
        let _ = write!(s, "(defpatch {} []\n  ", self.patch);
        if let Some(c) = &top {
            let _ = write!(s, "(component {c}\n  ");
        }
        let end = if top.is_some() { "))\n" } else { ")\n" };
        if self.ops.is_empty() {
            self.note("no operator could be expressed; the program is empty".into());
            return s + "(outputs :empty true)" + end;
        }
        let outputs: Vec<String> = shape.shown.iter().map(|i| self.field(*i, "")).collect();
        let outputs = if outputs.is_empty() { ":empty true".into() } else { outputs.join(" ") };
        let _ = write!(s, "(let [{}]\n    (outputs {outputs}))", self.network("", &shape, 8).join("\n        "));
        s + end
    }

    /// Classes with several external writers.
    fn several_writers(&self) -> BTreeSet<String> {
        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for o in self.ops.iter().filter(|o| o.contract.is_some_and(|c| c.effects.iter().any(|e| e == "ExternalWrite"))) {
            *count.entry(&o.object.class).or_default() += 1;
        }
        count.into_iter().filter(|c| c.1 > 1).map(|c| c.0.to_string()).collect()
    }

    /// Bindings of one network.
    fn network(&self, home: &str, shape: &Shape, pad: usize) -> Vec<String> {
        let edges = &shape.edges;
        let form = |i: usize| self.constructor(i, shape, pad);
        let (mut rows, mut cycles) = (vec![], 0);
        for g in shape.groups.get(home).into_iter().flatten() {
            if !cyclic(&g.members, edges) {
                rows.push(format!("{} {}", self.binder(g.members[0]), form(g.members[0])));
                continue;
            }
            // A `rec` form, and bindings for those of its members that are used outside of it.
            cycles += 1;
            // Inside a component the name of the group must differ from one around it.
            let name = match home {
                "" => format!("cycle-{cycles}"),
                h => format!("cycle-{}-{cycles}", h.replace('/', "--")),
            };
            let gap = " ".repeat(pad);
            let ty = |i: usize| match self.needs_class(&g.members, i) {
                true => format!("td/{}", self.ops[i].object.class),
                false => self.ops[i].class.family.clone(),
            };
            let bind = |i: &usize| format!("[{} {}] {}", self.binder(*i), ty(*i), form(*i));
            let bound: Vec<String> = g.members.iter().map(bind).collect();
            let outside = |i: &usize| edges[*i].iter().any(|j| !g.members.contains(j));
            let exposed = |i: &usize| shape.exposed.get(home).is_some_and(|e| e.contains(i));
            let used: Vec<usize> = g.members.iter().copied().filter(|i| Some(*i) == g.result() || outside(i) || exposed(i)).collect();
            let field = |i: &usize| leaf(&self.ops[*i].object.name);
            let fields: Vec<String> = used.iter().map(|i| format!(":{} {}", field(i), self.binder(*i))).collect();
            rows.push(format!("{name} (rec [{}]\n{gap}  {{{}}})", bound.join(&format!("\n{gap}       ")), fields.join(" ")));
            rows.extend(used.iter().map(|i| format!("{} (get {name} :{})", self.binder(*i), field(i))));
        }
        rows
    }

    /// The form of one operator, for a component with everything in it.
    fn constructor(&self, i: usize, shape: &Shape, pad: usize) -> String {
        let o = &self.ops[i];
        let path = self.own_path(&o.object.name);
        let id = quote(&if path.contains(['/', '%', '@', ':']) { format!("/{path}") } else { path });
        let mut s = match o.open {
            false => format!("(td/{} :id {id}", o.object.class),
            true => format!("(component :id {id}"),
        };
        if o.open && self.target.adapters.lowering.get("component").is_none_or(|r| r.class != o.object.class) {
            let _ = write!(s, " :class {}", o.object.class);
        }
        if o.open && shape.named.contains(&i) {
            let _ = write!(s, " :as {}", self.itself(i));
        }
        if let Some(n) = self.other_name(&o.object.name) {
            let _ = write!(s, " :named {}", quote(n));
        }
        s += &self.inputs(i);
        s += &self.params_of(i);
        let filled = self.target.text(&o.object.class).is_some_and(|t| t.filled);
        if let Some(c) = self.content(o.object).filter(|_| filled || o.object.content.as_deref() != Some("")) {
            let _ = write!(s, " :content {c}");
        }
        let flags = self.flags(o.object);
        if !flags.is_empty() {
            let _ = write!(s, " :flags {{{}}}", flags.join(" "));
        }
        if o.open {
            s += &self.inside(i, shape, pad);
        } else if shape.writers.contains(&o.object.class) {
            let _ = write!(s, " :resource {}", quote(&o.object.name));
        }
        s + ")"
    }

    fn inputs(&self, i: usize) -> String {
        let o = &self.ops[i];
        let Some(last) = o.wires.last().filter(|_| self.lists_inputs(o)) else { return String::new() };
        let slots: Vec<String> = (0..=last.slot)
            .map(|slot| match o.wires.iter().find(|w| w.slot == slot) {
                None => "(none)".into(),
                Some(w) if w.out == 0 => self.operand(&w.id, i),
                Some(w) => format!("(port {} {})", self.operand(&w.id, i), w.out),
            })
            .collect();
        format!(" :inputs [{}]", slots.join(" "))
    }

    fn params_of(&self, i: usize) -> String {
        let o = &self.ops[i];
        let (mut plain, mut reserved) = (String::new(), vec![]);
        for (k, p) in &o.params {
            if k == UNDER {
                // Always in the source: a wire that the program made and does not name any more is taken away.
                let above = if let Par::Ref { ids, .. } = p { format!("(ref {})", self.operand(&ids[0], i)) } else { KEEP.into() };
                let _ = write!(plain, " :under {above}");
                continue;
            }
            let v = match p {
                Par::Text(x) | Par::Opaque(x) => x.clone(),
                Par::Bind { id, param, .. } => format!("(bind (param (ref {}) :{param}))", self.operand(id, i)),
                Par::Control { of, param, bind, ty } => self.print_control(o.object, of, param, *bind, *ty),
                Par::Expression { ty, body, names, keys, ids, .. } => {
                    let reads: Vec<String> = keys.iter().zip(ids).map(|(k, id)| format!(":{k} (ref {})", self.operand(id, i))).collect();
                    let reads = if reads.is_empty() { String::new() } else { format!(" :reads {{{}}}", reads.join(" ")) };
                    format!("(td-expr {ty}{reads} :body {})", self.print_body(o.object, body, names))
                }
                Par::Wide(_) => wide_name(&o.object.name, k),
                Par::Ref { ids, .. } => {
                    let all: Vec<String> = ids.iter().map(|id| format!("(ref {})", self.operand(id, i))).collect();
                    if all.len() == 1 { all.concat() } else { format!("[{}]", all.join(" ")) }
                }
                Par::Keep => KEEP.into(),
            };
            if RESERVED.contains(&k.as_str()) || o.open && ["class", "as", "initial", "flags"].contains(&k.as_str()) {
                reserved.push(format!(":{k} {v}"));
            } else {
                let _ = write!(plain, " :{k} {v}");
            }
        }
        if !reserved.is_empty() {
            let _ = write!(plain, " :pars {{{}}}", reserved.join(" "));
        }
        plain
    }

    /// The part of a component that no other operator has: its controls, its network and the record of what it gives.
    fn inside(&self, i: usize, shape: &Shape, pad: usize) -> String {
        let o = self.ops[i].object;
        let mut s = String::new();
        if o.params.get(INITIAL).is_some_and(|v| v["value"] == EMPTY) {
            s += " :initial :empty";
        }
        if let Some(c) = self.controls(o) {
            let _ = write!(s, " {c}");
        }
        let mut given = shape.exposed.get(o.name.as_str()).cloned().unwrap_or_default();
        if given.is_empty() {
            given.extend(shape.results(&o.name).last());
        }
        let record: Vec<String> = given.iter().map(|j| self.field(*j, &o.name)).collect();
        let (record, gap) = (record.join(" "), " ".repeat(pad));
        let rows = self.network(&o.name, shape, pad + 8);
        if rows.is_empty() {
            return format!("{s}\n{gap}  {{{record}}}");
        }
        format!("{s}\n{gap}  (let [{}]\n{gap}    {{{record}}})", rows.join(&format!("\n{gap}        ")))
    }

    /// Switches that a program manages already, and those that change a result.
    pub(super) fn flags(&self, o: &Object) -> Vec<String> {
        let one = |f: &tdc_schema::resolve::Flag| {
            let managed = o.params.get(&format!("{}{}", tdc_ir::graph::FLAG, f.attribute)).map(|v| &v["value"]);
            if let Some(text) = managed.and_then(|v| v.as_str()) {
                return Some(format!(":{} {}", f.name, quote(text)));
            }
            let v = managed
                .and_then(|v| v.as_bool())
                .or_else(|| o.flags.get(&f.attribute).copied().filter(|v| self.target.chosen(&o.class, f, *v)))?;
            (self.target.has_flag(&o.class, f) != Fit::No).then(|| format!(":{} {v}", f.name))
        };
        self.target.flags().iter().filter_map(one).collect()
    }

    /// Controls of a component in the form of the language.
    pub(super) fn controls(&self, o: &Object) -> Option<String> {
        tdc_compiler::controls::print(o.params.get(CONTROLS)?["value"].as_str()?, &|n| self.hides(n))
    }

    /// Whether something else in the source has this name, so that a control needs another one.
    pub(super) fn hides(&self, n: &str) -> bool {
        is_word(n)
            || self.ops.iter().any(|o| leaf(&o.object.name) == n)
            // A binder that is not simply the last part of a name has one of these forms.
            || (n.ends_with("-op") || n.contains("--")) && (0..self.ops.len()).any(|i| self.binder(i) == n)
    }

    fn external(&self, name: &str) -> String {
        format!("(external {} {})", quote(name), self.externals.get(name).map_or("OP", String::as_str))
    }

    /// How the operator `reader` names another one. Names of the networks around are visible; what is in a component comes out of its record.
    fn operand(&self, id: &str, reader: usize) -> String {
        match self.place_index(id) {
            Some(i) if self.ops[i].open && self.holds(i, reader) => self.itself(i),
            Some(i) => {
                let (name, at) = (self.ops[i].object.name.as_str(), self.ops[reader].object.name.as_str());
                self.reach(i, common(name, at))
            }
            None => self.external(self.outer_name(id)),
        }
    }

    /// Results of a network: an operator itself, for a component what it gives.
    fn shown(&self, home: &str, shape: &Shape) -> Vec<usize> {
        let one = |i: usize| if self.ops[i].open { self.shown(&self.ops[i].object.name, shape) } else { vec![i] };
        shape.results(home).into_iter().flat_map(one).collect()
    }

    /// Name of the field with which the network `home` gives an operator that stands deeper in it.
    fn key(&self, i: usize, home: &str) -> String {
        let name = self.ops[i].object.name.as_str();
        let rel = if home.is_empty() { name } else { &name[home.len() + 1..] };
        rel.replace('/', "--")
    }

    fn field(&self, i: usize, home: &str) -> String {
        format!(":{} {}", self.key(i, home), self.reach(i, home))
    }

    /// An operator as the network `home` names it, which stands around or directly at the way to it.
    fn reach(&self, i: usize, home: &str) -> String {
        let name = self.ops[i].object.name.as_str();
        let from = if home.is_empty() { 0 } else { home.len() + 1 };
        match name[from..].find('/').and_then(|k| Some((&name[..from + k], *self.index.get(&name[..from + k])?))) {
            None => self.binder(i),
            Some((c, at)) => format!("(get {} :{})", self.binder(at), self.key(i, c)),
        }
    }

    /// Local name of an operator. The leaf of its name, or the whole path where another operator has the same leaf. `-` never occurs in names
    /// of operators, so none of the forms can meet another one.
    fn binder(&self, i: usize) -> String {
        let name = self.ops[i].object.name.as_str();
        let own = leaf(name);
        // While the operators are still being collected nobody has counted them.
        let twins = || self.leaves.get(own).copied().unwrap_or_else(|| self.ops.iter().filter(|o| leaf(&o.object.name) == own).count());
        if !name.contains('/') || twins() == 1 {
            return binder(own);
        }
        name.replace('/', "--")
    }

    fn itself(&self, i: usize) -> String {
        format!("{}-self", self.binder(i))
    }
}

/// `.` never occurs in operator names, so these definitions cannot meet a local binder.
fn wide_name(op: &str, param: &str) -> String {
    format!("{}.{param}", op.replace('/', "."))
}
