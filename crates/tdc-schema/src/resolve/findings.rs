//! The report of all places where the sources of the catalog disagree.
use super::{Proof, Reference, Style};
use crate::learned::{disputes, resolution};
use crate::schema::{Class, NEIGHBOURS, Param, REPEATED, Target};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// One place where the sources of the catalog disagree.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub class: String,
    pub param: String,
    /// Settled: `normalized`, `confirmed` by a running TouchDesigner or a contract, `inferred`. Open: `incomplete` where nothing contradicts what is
    /// used and something is still not known, `unresolved` where sources contradict each other and nobody decided. Without a discrepancy: `corrected`
    /// where the sources agree with each other and are both too wide or narrow, `added` for a parameter that only a running TouchDesigner names.
    pub resolution: &'static str,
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
        let find = |resolution, conflict: &str, why: String, accepts| Finding {
            class: class.into(),
            param: name.into(),
            resolution,
            conflict: conflict.into(),
            why,
            accepts,
        };
        let corrected = |r: &Reference, c: &str, how: &'static str| find(how, c, r.source.clone(), Some(r.accepts.clone()));
        // Both were compared with a running TouchDesigner, and what it says stands in conflicts of its own.
        let told = self.catalog.classes.get(class).and_then(|k| k.observed.as_ref());
        let asked = told.is_some();
        let mut out = vec![];
        if told.is_some_and(|o| o.added.iter().any(|n| n == name)) {
            out.push(find("added", "", "no declaration names it; a running TouchDesigner has it".into(), None));
        }
        if p.conflicts.is_empty() {
            out.extend(r.iter().filter(|r| r.accepts != [r.declared.clone()]).map(|r| corrected(r, "", "corrected")));
            return out;
        }
        let one = |c: &String| {
            if let Some(how) = resolution(c) {
                let why = match how {
                    "confirmed" => "what a running TouchDesigner has is used",
                    "incomplete" => {
                        "the items of a new operator are used; nobody knows whether a device, a file or another computer adds the others, so they are a warning"
                    }
                    _ => "the declaration is used as it is; one of both is wrong",
                };
                return find(how, c, why.into(), None);
            }
            if [NEIGHBOURS, REPEATED].contains(&c.as_str()) && p.menu.is_some() {
                return find("normalized", c, "every item is known".into(), None);
            }
            // Only the first kind of conflict is about styles; the others are about lists of menus.
            let styles =
                p.style.as_ref().zip(p.help_style.as_ref()).filter(|(a, b)| a != b && c.contains(a.as_str()) && c.contains(b.as_str()));
            // Without a list nothing contradicts anything.
            let (open, why) = if p.menu.is_some() {
                ("unresolved", "every name of the list is kept; one outside of it is only a warning")
            } else {
                ("incomplete", "the items of the menu are not known")
            };
            let agreed = |what: &str| find("confirmed", c, format!("a running TouchDesigner has {what}"), None);
            let Some((a, b)) = styles else {
                return if p.menu_is_observed() && !disputes(p, "menu") { agreed("this list") } else { find(open, c, why.into(), None) };
            };
            if let Some(r) = &r {
                return corrected(r, c, if r.evidence == Proof::Confirmed { "confirmed" } else { "inferred" });
            }
            match self.contracts().styles.iter().find(|s| s.declared == *a && s.help.contains(b)) {
                Some(Style { why: None, .. }) => find("normalized", c, "two spellings of one style".into(), None),
                Some(Style { why: Some(w), .. }) => find("inferred", c, w.clone(), None),
                None if asked && !disputes(p, "type") => agreed("the declared type"),
                None => find("unresolved", c, "the declared style is used as it is".into(), None),
            }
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
        let mut counts: BTreeMap<&str, usize> =
            ["normalized", "confirmed", "inferred", "incomplete", "unresolved", "corrected", "added"].into_iter().map(|k| (k, 0)).collect();
        rows.iter().for_each(|r| *counts.get_mut(r.resolution).expect("listed") += 1);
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
        out["unresolved"] = json!(group(&|r| r.resolution == "unresolved"));
        out["incomplete"] = json!(group(&|r| r.resolution == "incomplete"));
        let added = rows.iter().filter(|r| r.resolution == "added").map(|r| format!("{}.{}", r.class, r.param));
        out["added"] = json!(added.collect::<Vec<_>>());
        out["references"] = json!(group(&|r| r.accepts.is_some()));
        out
    }
}
