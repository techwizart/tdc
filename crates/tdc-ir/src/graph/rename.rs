//! New names of operators and what follows from them: the names of everything inside, and code that names operators.
use super::{Driver, Graph, NAMED, container, folder_of, relative, resolve, valid_name};
use std::collections::BTreeMap;
use tdc_syntax::diag::{Diagnostic, Res};

/// Last part of a name, which is what the host calls the operator.
pub fn leaf(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Prints the operators that code names by `op('NAME')` again, for an operator that was called `from` and is called `to` now. `new` gives the
/// present name of an operator by its earlier one.
pub fn readdress(code: &str, from: &str, to: &str, new: &dyn Fn(&str) -> Option<String>) -> String {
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

/// Name of a channel that the host exports to a parameter of the operator beside it.
pub fn exported(operator: &str, param: &str) -> String {
    format!("{}:{param}", leaf(operator))
}

impl Graph {
    /// After some operators got other names than in `before`: what stands in a renamed component goes along, and generated expressions are printed
    /// again. `texts` says that this holds for opaque code as well, of which nobody knows what it reads.
    pub fn follow_names(&mut self, before: &Graph, texts: bool) {
        let new = self.rename_contents();
        let old: BTreeMap<&str, &str> = before.nodes.iter().map(|n| (n.id.as_str(), n.name.as_str())).collect();
        if !old.iter().any(|(id, a)| new.get(*id).is_some_and(|b| a != b)) {
            return;
        }
        self.follow_exports(&old);
        for n in &mut self.nodes {
            let (from, to) = (old[n.id.as_str()], n.name.as_str());
            for d in n.params.values_mut() {
                let Driver::Expression { expr, reads, source, .. } = d else { continue };
                // An opaque one does not say everything that it reads, so every name in it may be meant.
                let any = |x: &str| old.iter().filter(|_| source == "opaque" && texts).find(|o| *o.1 == x).map(|o| o.0.to_string());
                if source == "opaque" && !texts && reads.is_empty() {
                    continue;
                }
                let at = |x: &str| {
                    reads.iter().find(|r| old.get(r.as_str()) == Some(&x)).cloned().or_else(|| any(x)).and_then(|r| new.get(&r)).cloned()
                };
                *expr = readdress(expr, from, to, &at);
            }
        }
    }

    /// Channels that are exported by name get the new name of their target.
    fn follow_exports(&mut self, old: &BTreeMap<&str, &str>) {
        let mut names: BTreeMap<(String, String), String> = BTreeMap::new();
        for n in &self.nodes {
            for (k, d) in &n.params {
                if let Driver::Export { source, .. } = d {
                    names.insert((source.clone(), exported(old[n.id.as_str()], k)), exported(&n.name, k));
                }
            }
        }
        for n in &mut self.nodes {
            for d in n.params.values_mut() {
                if let Driver::Constant { value: serde_json::Value::String(s) } = d
                    && let Some(new) = names.get(&(n.id.clone(), s.clone()))
                {
                    *s = new.clone();
                }
            }
        }
    }

    /// A component that got another name takes everything in it along. Returns the names of all operators.
    fn rename_contents(&mut self) -> BTreeMap<String, String> {
        let mut new: BTreeMap<String, String> = BTreeMap::new();
        let mut order: Vec<usize> = (0..self.nodes.len()).collect();
        order.sort_by_key(|i| self.nodes[*i].id.matches("/@").count());
        for i in order {
            let n = &mut self.nodes[i];
            if let Some(home) = container(&n.id).and_then(|c| new.get(c)) {
                n.name = format!("{home}/{}", leaf(&n.name));
            }
            new.insert(n.id.clone(), n.name.clone());
        }
        new
    }

    /// Gives operators the names that the program says with `:named`. Their identity stays what it is. True if there was one.
    pub fn settle_names(&mut self) -> Res<bool> {
        let before = self.clone();
        let mut any = false;
        for n in &mut self.nodes {
            let Some(Driver::Constant { value }) = n.params.remove(NAMED) else { continue };
            let own = value.as_str().unwrap_or_default();
            if !valid_name(own) {
                let m =
                    format!("{own:?} cannot be the name of an operator, which has letters, digits and `_` and does not begin with a digit");
                return Err(Diagnostic::error("E202", m).path(&n.id));
            }
            n.name = match folder_of(&n.name) {
                "" => own.to_string(),
                home => format!("{home}/{own}"),
            };
            any = true;
        }
        if any {
            self.follow_names(&before, false);
        }
        Ok(any)
    }
}
