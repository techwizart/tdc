//! Which operators a TouchDesigner may make only to look at them. The answer comes from the declared parameters, the rules for code and the
//! reviewed components, so it also covers operators that nobody heard of when this was written.
use super::{Contents, Proof, Risk};
use crate::schema::{Class, ParKind, Param, Target};
use std::collections::{BTreeMap, BTreeSet};

/// Whether a throw-away operator of a class does any harm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Creation {
    Harmless,
    /// Nothing speaks against it, and nothing shows that somebody made one before.
    Unknown(String),
    /// It may open devices, use the network, read files or run code. Each reason names what shows it.
    Risky(Vec<String>),
}

/// Page that nearly every operator of a family has.
const SHARED: &str = "Common";

impl Creation {
    /// What a person says yes to before such an operator is made.
    pub fn approval(class: &str) -> String {
        format!("create:{class}")
    }
}

impl Risk {
    fn sees(&self, name: &str, ty: &str) -> bool {
        self.types.iter().any(|t| t == ty) || self.params.iter().any(|p| p.strip_prefix('*').map_or(p == name, |end| name.ends_with(end)))
    }
}

impl Target {
    /// The answer for every class of the catalog.
    pub fn creations(&self) -> BTreeMap<&str, Creation> {
        // What every class of a family has, such as the path of an external file, says nothing about one of them.
        let mut shared: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for k in self.catalog.classes.values().filter(|k| !k.is_custom()) {
            let names = || k.params.keys().map(String::as_str);
            shared.entry(&k.family).and_modify(|s| s.retain(|p| k.params.contains_key(p))).or_insert_with(|| names().collect());
        }
        let one = |(n, k): (&'_ String, &'_ Class)| self.creation(n, k, shared.get(k.family.as_str()));
        self.catalog.classes.iter().map(|(n, k)| (n.as_str(), one((n, k)))).collect()
    }

    fn creation(&self, class: &str, k: &Class, shared: Option<&BTreeSet<&str>>) -> Creation {
        let (rules, code) = (&self.contracts().creation, &self.adapters.code);
        if rules.is_empty() {
            return Creation::Unknown("contracts.json of this schema directory does not say which operators are harmless".into());
        }
        let mut why: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        if code.runs_code(class) {
            why.entry("it runs code").or_default();
        }
        let contents = self.contents(class);
        if contents.is_some_and(|c| c.contents == Contents::Own) {
            why.entry("TouchDesigner fills it itself").or_default();
        }
        for r in rules.iter().filter(|r| r.classes.iter().any(|c| c == class)) {
            why.entry(&r.why).or_default();
        }
        // The parameters of plugins begin with a capital.
        let own: Vec<(String, &Param)> = k
            .params
            .iter()
            .filter(|(n, _)| !shared.is_some_and(|s| s.contains(n.as_str())))
            .map(|(n, p)| (n.to_ascii_lowercase(), p))
            .collect();
        for (n, p) in &own {
            let kind = self.catalog.kind(p);
            if code.carries_code(class, n, &kind) {
                why.entry("it may run code").or_default().push(n);
            }
            if self.loads(class, n) {
                why.entry("it loads a component").or_default().push(n);
            }
            // The name of a reference says what the other operator is, not what this one does.
            if !matches!(kind, ParKind::Ref(_)) {
                rules.iter().filter(|r| r.sees(n, &p.ty)).for_each(|r| why.entry(&r.why).or_default().push(n));
            }
        }
        if !why.is_empty() {
            let list = |v: &[&str]| v.iter().take(3).map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ");
            return Creation::Risky(
                why.iter().map(|(w, v)| if v.is_empty() { w.to_string() } else { format!("{w}: {}", list(v)) }).collect(),
            );
        }
        let component = k.family == "COMP";
        let reviewed = contents.is_some_and(|c| c.contents == Contents::Program && c.evidence == Proof::Confirmed)
            || self.contracts().plain.iter().any(|r| r.classes.iter().any(|c| c == class));
        // Without a parameter of its own the declaration hides what the operator does.
        let shows = !component && own.iter().any(|(_, p)| p.page != SHARED);
        if reviewed || shows && self.ports().classes.contains_key(class) {
            return Creation::Harmless;
        }
        Creation::Unknown(
            match (component, shows) {
                (true, _) => "nobody reviewed what TouchDesigner puts into a new one",
                (_, false) => "it declares no parameter of its own, so nobody sees what it does",
                _ => "nobody made a throw-away one before",
            }
            .into(),
        )
    }
}
