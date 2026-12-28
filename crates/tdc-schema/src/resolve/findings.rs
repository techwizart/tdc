//! The report of all places where the sources of the catalog disagree.
use super::{Proof, Reference, Style};
use crate::schema::{Cause, Class, Discrepancy, Outcome, Param, Property, Target};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What became of a finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    /// Two ways to say the same.
    Normalized,
    /// By a running TouchDesigner or a contract.
    Confirmed,
    Inferred,
    /// Open: nothing contradicts what is used, and something is still not known.
    Incomplete,
    /// Open: sources contradict each other, and nobody decided.
    Unresolved,
    /// No discrepancy: the sources agree with each other and are both too wide or narrow.
    Corrected,
    /// No discrepancy: only a running TouchDesigner names the parameter.
    Added,
}

impl Resolution {
    pub const ALL: [Resolution; 7] = {
        use Resolution::*;
        [Normalized, Confirmed, Inferred, Incomplete, Unresolved, Corrected, Added]
    };
}

/// One place where the sources of the catalog disagree.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub class: String,
    pub param: String,
    pub resolution: Resolution,
    /// `None` for `Corrected` and `Added`.
    #[serde(skip)]
    pub cause: Option<Cause>,
    /// What the catalog recorded. Empty for `corrected` and `added`.
    pub conflict: String,
    pub why: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepts: Option<Vec<String>>,
}

impl Target {
    /// Everything about one parameter that the sources of the catalog tell in different ways.
    pub fn findings_of(&self, class: &str, name: &str, p: &Param) -> Vec<Finding> {
        use Resolution::*;
        let r = self.reference(class, name).filter(|r| r.evidence != Proof::Unresolved);
        let told = self.catalog.classes.get(class).and_then(|k| k.observed.as_ref());
        let finding = |c: Option<&Discrepancy>, (resolution, why): (Resolution, &str), r: Option<&Reference>| Finding {
            class: class.into(),
            param: name.into(),
            resolution,
            cause: c.map(|c| c.cause),
            conflict: c.map_or(String::new(), |c| c.text.clone()),
            why: why.into(),
            accepts: r.map(|r| r.accepts.clone()),
        };
        let mut out = vec![];
        if told.is_some_and(|o| o.added.iter().any(|n| n == name)) {
            out.push(finding(None, (Added, "no declaration names it; a running TouchDesigner has it"), None));
        }
        if p.conflicts.is_empty() {
            out.extend(r.iter().filter(|r| r.accepts != [r.declared.clone()]).map(|r| finding(None, (Corrected, &r.source), Some(r))));
        }
        let disputed = |of| p.conflicts.iter().any(|c| c.cause == Cause::Told(of, Outcome::Contradicted));
        // Where the help is at odds with itself, a running TouchDesigner decides. Without a list nothing contradicts anything.
        let listed = match &p.menu {
            _ if p.menu_is_observed() && !disputed(Property::Menu) => (Confirmed, "a running TouchDesigner has this list"),
            Some(_) => (Unresolved, "every name of the list is kept; one outside of it is only a warning"),
            None => (Incomplete, "the items of the menu are not known"),
        };
        let both = p.style.as_ref().zip(p.help_style.as_ref());
        let spelling = both.and_then(|(a, b)| self.contracts().styles.iter().find(|s| s.declared == *a && s.help.contains(b)));
        for c in &p.conflicts {
            let r = r.as_ref().filter(|_| c.cause == Cause::Style);
            let verdict = match (c.cause, r, spelling) {
                (Cause::Told(_, Outcome::Settled), ..) => (Confirmed, "what a running TouchDesigner has is used"),
                (Cause::Told(_, Outcome::Incomplete), ..) => (
                    Incomplete,
                    "the items of a new operator are used; nobody knows whether a device, a file or another computer adds the others, so they are a warning",
                ),
                (Cause::Told(_, Outcome::Contradicted), ..) => (Unresolved, "the declaration is used as it is; one of both is wrong"),
                (Cause::Listing, ..) if p.menu.is_some() => (Normalized, "every item is known"),
                (Cause::Listing | Cause::Items | Cause::Other, ..) => listed,
                (Cause::Style, Some(r), _) => (if r.evidence == Proof::Confirmed { Confirmed } else { Inferred }, r.source.as_str()),
                (Cause::Style, _, Some(Style { why: None, .. })) => (Normalized, "two spellings of one style"),
                (Cause::Style, _, Some(Style { why: Some(w), .. })) => (Inferred, w.as_str()),
                (Cause::Style, ..) if told.is_some() && !disputed(Property::Type) => {
                    (Confirmed, "a running TouchDesigner has the declared type")
                }
                (Cause::Style, ..) => (Unresolved, "the declared style is used as it is"),
            };
            out.push(finding(Some(c), verdict, r));
        }
        out
    }

    pub fn findings(&self) -> Vec<Finding> {
        let of = |(n, k): (&String, &Class)| k.params.iter().flat_map(|(p, x)| self.findings_of(n, p, x)).collect::<Vec<_>>();
        self.catalog.classes.iter().flat_map(of).collect()
    }

    /// The report of `tdl schema conflicts`. Rows with the same explanation are joined unless `all` asks for every one.
    pub fn conflicts(&self, all: bool) -> Value {
        let rows = self.findings();
        let mut counts: BTreeMap<Resolution, usize> = Resolution::ALL.into_iter().map(|k| (k, 0)).collect();
        rows.iter().for_each(|r| *counts.entry(r.resolution).or_default() += 1);
        let total: usize = self.catalog.classes.values().flat_map(|k| k.params.values()).map(|p| p.conflicts.len()).sum();
        let mut out = json!({"target": self.catalog.target(), "discrepancies": total, "resolutions": counts});
        if all {
            out["parameters"] = json!(rows);
            return out;
        }
        let group = |keep: &dyn Fn(&Finding) -> bool| {
            // Rows that differ only in the parameter are one entry.
            let mut by: BTreeMap<String, (Value, Vec<String>)> = BTreeMap::new();
            for r in rows.iter().filter(|r| keep(r)) {
                let mut v = json!(r);
                let row = v.as_object_mut().expect("a finding is an object");
                row.retain(|k, x| !["class", "param"].contains(&k.as_str()) && *x != "");
                by.entry(v.to_string()).or_insert((v, vec![])).1.push(format!("{}.{}", r.class, r.param));
            }
            let row = |(mut v, params): (Value, Vec<String>)| {
                v["parameters"] = json!(params);
                v
            };
            by.into_values().map(row).collect::<Vec<Value>>()
        };
        out["unresolved"] = json!(group(&|r| r.resolution == Resolution::Unresolved));
        out["incomplete"] = json!(group(&|r| r.resolution == Resolution::Incomplete));
        let added = rows.iter().filter(|r| r.resolution == Resolution::Added).map(|r| format!("{}.{}", r.class, r.param));
        out["added"] = json!(added.collect::<Vec<_>>());
        out["references"] = json!(group(&|r| r.accepts.is_some()));
        out
    }
}
