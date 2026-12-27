//! The report of all places where the sources of the catalog disagree.
use super::{Proof, Reference, Style};
use crate::learned::disputes;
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
        let r = self.reference(class, name).filter(|r| r.evidence != Proof::Unresolved);
        let find = |resolution, of: Option<&Discrepancy>, why: String, accepts| Finding {
            class: class.into(),
            param: name.into(),
            resolution,
            cause: of.map(|d| d.cause),
            conflict: of.map_or(String::new(), |d| d.text.clone()),
            why,
            accepts,
        };
        let corrected = |r: &Reference, c: Option<&Discrepancy>, how| find(how, c, r.source.clone(), Some(r.accepts.clone()));
        // Both were compared with a running TouchDesigner, and what it says stands in conflicts of its own.
        let told = self.catalog.classes.get(class).and_then(|k| k.observed.as_ref());
        let asked = told.is_some();
        let mut out = vec![];
        if told.is_some_and(|o| o.added.iter().any(|n| n == name)) {
            out.push(find(Resolution::Added, None, "no declaration names it; a running TouchDesigner has it".into(), None));
        }
        if p.conflicts.is_empty() {
            out.extend(r.iter().filter(|r| r.accepts != [r.declared.clone()]).map(|r| corrected(r, None, Resolution::Corrected)));
            return out;
        }
        let row = |how, c: &Discrepancy, why: &str| find(how, Some(c), why.into(), None);
        let agreed = |c: &Discrepancy, what: &str| row(Resolution::Confirmed, c, &format!("a running TouchDesigner has {what}"));
        // A conflict about the list of a menu in the help.
        let list = |c: &Discrepancy| match &p.menu {
            _ if p.menu_is_observed() && !disputes(p, Property::Menu) => agreed(c, "this list"),
            Some(_) => row(Resolution::Unresolved, c, "every name of the list is kept; one outside of it is only a warning"),
            // Without a list nothing contradicts anything.
            None => row(Resolution::Incomplete, c, "the items of the menu are not known"),
        };
        let style = |c: &Discrepancy| {
            if let Some(r) = &r {
                return corrected(r, Some(c), if r.evidence == Proof::Confirmed { Resolution::Confirmed } else { Resolution::Inferred });
            }
            let both = p.style.as_ref().zip(p.help_style.as_ref());
            match both.and_then(|(a, b)| self.contracts().styles.iter().find(|s| s.declared == *a && s.help.contains(b))) {
                Some(Style { why: None, .. }) => row(Resolution::Normalized, c, "two spellings of one style"),
                Some(Style { why: Some(w), .. }) => row(Resolution::Inferred, c, w),
                None if asked && !disputes(p, Property::Type) => agreed(c, "the declared type"),
                None => row(Resolution::Unresolved, c, "the declared style is used as it is"),
            }
        };
        let one = |c: &Discrepancy| match c.cause {
            Cause::Told(_, Outcome::Settled) => row(Resolution::Confirmed, c, "what a running TouchDesigner has is used"),
            Cause::Told(_, Outcome::Incomplete) => row(
                Resolution::Incomplete,
                c,
                "the items of a new operator are used; nobody knows whether a device, a file or another computer adds the others, so they are a warning",
            ),
            Cause::Told(_, Outcome::Contradicted) => {
                row(Resolution::Unresolved, c, "the declaration is used as it is; one of both is wrong")
            }
            Cause::Listing if p.menu.is_some() => row(Resolution::Normalized, c, "every item is known"),
            Cause::Style => style(c),
            Cause::Listing | Cause::Items | Cause::Other => list(c),
        };
        out.extend(p.conflicts.iter().map(one));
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
                let mut v = json!({"resolution": r.resolution, "why": r.why});
                if !r.conflict.is_empty() {
                    v["conflict"] = json!(r.conflict);
                }
                if let Some(a) = &r.accepts {
                    v["accepts"] = json!(a);
                }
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
