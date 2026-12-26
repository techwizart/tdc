//! The report of all places where the sources of the catalog disagree.
use super::{Proof, Reference, Style};
use crate::learned::{SAYS, disputes};
use crate::schema::{Class, NEIGHBOURS, Param, REPEATED, Target};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// One place where the sources of the catalog disagree.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub class: String,
    pub param: String,
    /// `normalized`, `confirmed`, `inferred`, `unresolved`, or `corrected` where the sources agree with each other and are both too wide or narrow.
    pub resolution: &'static str,
    /// What the catalog recorded. Empty for `corrected`.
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
        if p.conflicts.is_empty() {
            return r.iter().filter(|r| r.accepts != [r.declared.clone()]).map(|r| corrected(r, "", "corrected")).collect();
        }
        // Both were compared with a running TouchDesigner, and what it says stands in conflicts of its own.
        let asked = self.catalog.classes.get(class).is_some_and(|k| k.observed.is_some());
        let one = |c: &String| {
            if c.starts_with(SAYS) {
                return find("unresolved", c, "the declaration is used as it is; one of both is wrong".into(), None);
            }
            if [NEIGHBOURS, REPEATED].contains(&c.as_str()) && p.menu.is_some() {
                return find("normalized", c, "every item is known".into(), None);
            }
            // Only the first kind of conflict is about styles; the others are about lists of menus.
            let styles =
                p.style.as_ref().zip(p.help_style.as_ref()).filter(|(a, b)| a != b && c.contains(a.as_str()) && c.contains(b.as_str()));
            let why = if p.menu.is_some() {
                "every name of the list is kept; one outside of it is only a warning"
            } else {
                "the items of the menu are not known"
            };
            let agreed = |what: &str| find("confirmed", c, format!("a running TouchDesigner has {what}"), None);
            let Some((a, b)) = styles else {
                return if p.menu_is_observed() && !disputes(p, "menu") {
                    agreed("this list")
                } else {
                    find("unresolved", c, why.into(), None)
                };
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
        p.conflicts.iter().map(one).collect()
    }

    pub fn findings(&self) -> Vec<Finding> {
        let of = |(n, k): (&String, &Class)| k.params.iter().flat_map(|(p, x)| self.findings_of(n, p, x)).collect::<Vec<_>>();
        self.catalog.classes.iter().flat_map(of).collect()
    }

    /// The report of `tdl schema conflicts`. Rows with the same explanation are joined unless `all` asks for every one.
    pub fn conflicts(&self, all: bool) -> Value {
        let rows = self.findings();
        let mut counts: BTreeMap<&str, usize> =
            ["normalized", "confirmed", "inferred", "unresolved", "corrected"].into_iter().map(|k| (k, 0)).collect();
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
        out["references"] = json!(group(&|r| r.accepts.is_some()));
        out
    }
}
