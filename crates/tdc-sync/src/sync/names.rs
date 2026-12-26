//! What follows from new names of components: names inside of them, and code that names operators.
use super::Base;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdc_backend::snapshot::Snapshot;
use tdc_ir::graph::{Graph, LogicalDriver, container, folder_of, relative, resolve};

pub(super) fn leaf(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Prints the operators that code names by `op('NAME')` again, for an operator that was called `from` and is called `to` now. `new` gives the
/// present name of an operator by its earlier one.
pub(super) fn readdress(code: &str, from: &str, to: &str, new: &dyn Fn(&str) -> Option<String>) -> String {
    const CALL: &str = "op('";
    let (mut out, mut rest) = (String::new(), code);
    while let Some((before, after)) = rest.split_once(CALL) {
        let (name, tail) = after.split_at(after.find('\'').unwrap_or(after.len()));
        out.push_str(before);
        out.push_str(CALL);
        match new(&resolve(from, name)) {
            Some(n) => out.push_str(&relative(to, &n)),
            None => out.push_str(name),
        }
        rest = tail;
    }
    out + rest
}

/// Which names the operators had and have, to tell what follows from a new name of a component.
pub(super) struct Names<'a> {
    pub(super) base: BTreeMap<&'a str, &'a str>,
    pub(super) live: BTreeMap<&'a str, &'a str>,
    /// Names in the program that was confirmed, and in the new one.
    pub(super) before: BTreeMap<&'a str, &'a str>,
    pub(super) program: BTreeMap<&'a str, &'a str>,
    moved: bool,
    /// Whether a program names operators otherwise than the network did. Only then its code does so too.
    other: bool,
}

fn code(v: &Value) -> Option<String> {
    match LogicalDriver::read(v)? {
        LogicalDriver::Expression { expr } => Some(expr),
        _ => None,
    }
}

impl<'a> Names<'a> {
    pub(super) fn new(base: &'a Base, author: &'a Graph, live: &'a Snapshot) -> Names<'a> {
        fn called(g: &Graph) -> BTreeMap<&str, &str> {
            g.nodes.iter().map(|n| (n.id.as_str(), n.name.as_str())).collect()
        }
        let was: BTreeMap<&str, &str> = base.objects.iter().map(|(id, k)| (id.as_str(), k.name.as_str())).collect();
        let is: BTreeMap<&str, &str> = was.keys().filter_map(|id| live.by_id(id).map(|o| (*id, o.name.as_str()))).collect();
        let (before, program) = (called(&base.author), called(author));
        let moved = is.iter().any(|(id, n)| was[id] != *n);
        let other = program.iter().chain(&before).any(|(id, n)| was.get(id).is_some_and(|b| b != n));
        Names { base: was, live: is, before, program, moved, other }
    }

    /// The name of an operator as if its component still had the name `home`.
    pub(super) fn within(names: &BTreeMap<&str, &str>, id: &str, name: &Value, home: Option<&str>) -> Option<Value> {
        let (name, now) = (name.as_str()?, names.get(container(id)?)?);
        let home = home.filter(|_| folder_of(name) == *now)?;
        Some(json!(format!("{home}/{}", leaf(name))))
    }

    /// Code of the program with the names that the network had when it was confirmed. `was` are the names in that program.
    pub(super) fn confirmed(&self, id: &str, v: &Value, was: &BTreeMap<&str, &str>) -> Value {
        let own = self.other.then(|| code(v)).flatten();
        let (Some(code), Some(from), Some(to)) = (own, was.get(id), self.base.get(id)) else {
            return v.clone();
        };
        let at = |x: &str| was.iter().find(|n| *n.1 == x).and_then(|n| self.base.get(n.0)).map(|n| n.to_string());
        LogicalDriver::Expression { expr: readdress(&code, from, to, &at) }.json()
    }

    /// Whether `live` is what `base` says after others got new names.
    pub(super) fn follows(&self, id: &str, base: &Value, live: &Value) -> bool {
        let (Some(b), Some(l), Some(from), Some(to)) = (code(base), code(live), self.base.get(id), self.live.get(id)) else {
            return false;
        };
        let at = |x: &str| self.base.iter().find(|n| *n.1 == x).and_then(|n| self.live.get(n.0)).map(|n| n.to_string());
        self.moved && b != l && readdress(&b, from, to, &at) == l
    }
}
