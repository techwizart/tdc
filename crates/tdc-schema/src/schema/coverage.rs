//! How much of a target is known, for people who decide whether a catalog is good enough.
use super::{LABEL, NEIGHBOURS, ParKind, Param, REPEATED, Target};
use crate::learned::{disputes, resolution};
use crate::resolve::{Contents, Fit, Proof};
use crate::rules::OPERATIONS;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

impl Target {
    /// Numbers of facts by how well they are known. A conflicting or incomplete menu is open too, and some of its items may be missing.
    pub fn coverage(&self) -> Value {
        let classes = &self.catalog.classes;
        let all: Vec<(&str, &str, &Param)> =
            classes.iter().flat_map(|(n, k)| k.params.iter().map(move |(p, x)| (n.as_str(), p.as_str(), x))).collect();
        let count = |f: &dyn Fn(&Param) -> bool| all.iter().filter(|(.., x)| f(x)).count();
        let kind = |x: &Param| self.catalog.kind(x);
        let menu = |x: &Param| kind(x) == ParKind::Menu;
        let text = |x: &Param| kind(x) == ParKind::OpenMenu;
        let doubtful = |x: &Param| {
            // What a running TouchDesigner listed settles what the help left open.
            if x.menu_is_observed() {
                return disputes(x, "menu");
            }
            x.conflicts.iter().any(|c| !c.starts_with("declared style") && c != NEIGHBOURS && c != REPEATED) && x.menu.is_some()
        };
        // Nothing contradicts the list that is used, and the help names more.
        let lacking = |x: &Param| x.conflicts.iter().any(|c| resolution(c) == Some("incomplete"));
        let closed = |x: &Param| x.menu.as_ref().is_some_and(|m| m.closed);
        let references = |known: bool| {
            let known = |r: crate::resolve::Reference| (r.evidence != Proof::Unresolved) == known;
            all.iter().filter(|(n, p, _)| self.reference(n, p).is_some_and(known)).count()
        };
        let ports = |f: &dyn Fn(&str) -> bool| classes.keys().filter(|n| f(n)).count();
        let own = |n: &str| self.adapters.classes.contains_key(n);
        let told = |n: &str| !own(n) && self.outputs(n).is_some();
        let asked = |n: &str| self.takes(n).map(|k| k.elsewhere.is_none());
        json!({
            "parameters": all.len(),
            "types": {
                "known": count(&|x| kind(x) != ParKind::Unknown),
                "from_the_help": count(&|x| self.catalog.likely(x).is_some()),
                "unknown": count(&|x| kind(x) == ParKind::Unknown && self.catalog.likely(x).is_none()),
            },
            "menus": {
                "closed": count(&|x| menu(x) && closed(x)),
                "open": count(&|x| menu(x) && x.menu.is_some() && !closed(x) && !doubtful(x) && !lacking(x)),
                "incomplete": count(&|x| menu(x) && !doubtful(x) && lacking(x)),
                "conflicting": count(&|x| menu(x) && doubtful(x)),
                "unknown": count(&|x| menu(x) && x.menu.is_none()),
            },
            "texts_with_a_menu": {"listed": count(&|x| text(x) && x.menu.is_some()), "without_suggestions": count(&|x| text(x) && x.menu.is_none())},
            "defaults": {"known": count(&|x| x.default.is_some()), "unknown": count(&|x| x.default.is_none()), "conflicting": count(&|x| disputes(x, "default"))},
            "ranges": {"known": count(&|x| x.range.is_some()), "conflicting": count(&|x| disputes(x, "range"))},
            "dynamic": count(&|x| !x.dynamic.is_empty()),
            "references": {"reviewed": references(true), "only_declared": references(false)},
            "inputs": {
                "asked_from_this_build": ports(&|n| asked(n) == Some(true)),
                "asked_from_another": ports(&|n| asked(n) == Some(false)),
                "only_in_the_adapter": ports(&|n| asked(n).is_none() && own(n)),
                "unknown": ports(&|n| asked(n).is_none() && !own(n)),
            },
            "outputs": {
                "in_the_adapter": ports(&own),
                "asked_from_this_build": ports(&told),
                "first_one_by_family": ports(&|n| !own(n) && !told(n) && self.gives(n).is_some()),
                "unknown": ports(&|n| self.gives(n).is_none() && !own(n) && !told(n)),
            },
            "gaps": self.gaps(),
        })
    }

    /// Classes of which a running TouchDesigner could tell something that is only partly known or in conflict, with the number of such facts by
    /// kind. A class that was asked for has nothing more to tell.
    pub fn learnable(&self) -> BTreeMap<&str, BTreeMap<&'static str, usize>> {
        let mut out = BTreeMap::new();
        for (n, k) in self.catalog.classes.iter().filter(|(_, k)| !k.is_custom() && k.observed.is_none()) {
            let mut open: BTreeMap<&str, usize> = BTreeMap::new();
            let mut note = |what, is: bool| *open.entry(what).or_default() += usize::from(is);
            for p in k.params.values() {
                let kind = self.catalog.kind(p);
                note("types", kind == ParKind::Unknown);
                note("menus", kind == ParKind::Menu && p.menu.as_ref().is_none_or(|m| !m.closed));
                note("defaults", kind != ParKind::Pulse && p.default.is_none());
                note("ranges", matches!(kind, ParKind::Float | ParKind::Int) && p.range.is_none());
            }
            let wires = k.family != "COMP";
            note("inputs", wires && self.takes(n).is_none_or(|t| t.elsewhere.is_some()));
            note("outputs", wires && self.outputs(n).is_none());
            open.retain(|_, n| *n > 0);
            if !open.is_empty() {
                out.insert(n.as_str(), open);
            }
        }
        out
    }

    /// The conflicts that nobody settled and what is only partly known, each with a few of its parameters.
    fn open_conflicts(&self) -> Value {
        let full = self.conflicts(false);
        let row = |r: &Value| {
            let params = r["parameters"].as_array().map_or(&[][..], Vec::as_slice);
            json!({"conflict": r["conflict"], "why": r["why"], "parameters": params.len(), "such_as": params.iter().take(3).collect::<Vec<_>>()})
        };
        let short = |how: &str| full[how].as_array().into_iter().flatten().map(row).collect::<Vec<_>>();
        json!({"total": full["discrepancies"], "resolutions": full["resolutions"], "unresolved": short("unresolved"), "incomplete": short("incomplete"),
            "added": full["added"]})
    }

    /// The same numbers by what a program can do with a feature, and every place where the sources disagree. `supported`: known well enough to
    /// check. `partly`: usable, but a mistake may stay unnoticed. `conflicting`: usable, and the sources contradict each other. `unsupported`:
    /// the compiler refuses it.
    pub fn audit(&self, all: bool) -> Value {
        let c = self.coverage();
        let n = |path: &str| c.pointer(path).and_then(Value::as_u64).unwrap_or(0);
        let classes = &self.catalog.classes;
        let row = |[supported, partly, conflicting, unsupported]: [u64; 4], note: String| json!({"supported": supported, "partly": partly, "conflicting": conflicting, "unsupported": unsupported, "note": note});
        let len = |x: usize| x as u64;
        let styles = self.findings().iter().filter(|f| f.resolution == "unresolved" && f.conflict.starts_with("declared style")).count()
            as u64
            + classes.values().flat_map(|k| k.params.values()).filter(|p| disputes(p, "type")).count() as u64;
        let ports = n("/inputs/asked_from_this_build") + n("/inputs/only_in_the_adapter");
        let reviewed = self.contradictions();
        let against = |what: &str| {
            reviewed.iter().filter(|r| r["what"] == what).filter_map(|r| r["class"].as_str()).collect::<BTreeSet<_>>().len() as u64
        };
        let numbers = classes
            .values()
            .flat_map(|k| k.params.values())
            .filter(|p| matches!(self.catalog.kind(p), ParKind::Float | ParKind::Int))
            .count();
        let comps = || classes.keys().filter(|k| self.catalog.is_a(k, "COMP"));
        let filled = |f: &dyn Fn(Option<(Contents, Proof)>) -> bool| {
            len(comps().filter(|k| f(self.contents(k).map(|x| (x.contents, x.evidence)))).count())
        };
        let missing: Vec<&str> = OPERATIONS.iter().map(|o| o.0).filter(|o| !self.adapters.lowering.contains_key(*o)).collect();
        let models = self.adapters.classes.values().filter(|k| k.model.is_some()).count();
        let told = classes
            .iter()
            .flat_map(|(k, x)| x.params.keys().map(move |p| (k, p)))
            .filter(|(k, p)| !self.told(k, p).about.is_empty())
            .count();
        let list = |what: &str, v: &[&str]| if v.is_empty() { String::new() } else { format!("{what}: {}", v.join(", ")) };
        let known = n("/types/known") - styles;
        let mut out = json!({
            "target": self.catalog.target(), "key": self.catalog.key(), "fingerprint": self.fingerprint(),
            "features": {
                "operators": row([len(classes.len()), 0, 0, 0], "every class of the catalog has a constructor".into()),
                "parameters: type": row([known, n("/types/from_the_help") + n("/types/unknown"), styles, 0], "partly: any value is accepted, with a warning unless the help agrees".into()),
                "parameters: menu": row([n("/menus/closed") + n("/menus/open"), n("/menus/unknown") + n("/menus/incomplete"), n("/menus/conflicting"), 0], format!("{} lists are complete; an unknown word is only a warning elsewhere. partly: of {} the help names more items than a new operator has, {} are not known", n("/menus/closed"), n("/menus/incomplete"), n("/menus/unknown"))),
                "parameters: default": row([n("/defaults/known") - n("/defaults/conflicting"), n("/defaults/unknown"), n("/defaults/conflicting"), 0], "partly: a program that relies on a default cannot be checked".into()),
                "parameters: range": row([n("/ranges/known") - n("/ranges/conflicting"), len(numbers).saturating_sub(n("/ranges/known")), n("/ranges/conflicting"), 0], "of numbers; partly: a value outside is not noticed".into()),
                "parameters: description": row([len(told), n("/parameters") - len(told), 0, 0], self.texts().problem.clone().unwrap_or_default()),
                "references: what fits": row([n("/references/reviewed"), n("/references/only_declared"), 0, 0], "partly: only the declaration is known".into()),
                "inputs: number": row([ports - against("inputs"), n("/inputs/asked_from_another") + n("/inputs/unknown"), against("inputs"), 0], format!("partly: {} asked from another build, {} not known", n("/inputs/asked_from_another"), n("/inputs/unknown"))),
                "outputs: number": row([n("/outputs/in_the_adapter") + n("/outputs/asked_from_this_build") - against("outputs"), n("/outputs/first_one_by_family") + n("/outputs/unknown"), against("outputs"), 0], format!("partly: for {} only the first one is known", n("/outputs/first_one_by_family"))),
                "components: own network": row([
                    filled(&|k| k == Some((Contents::Program, Proof::Confirmed))),
                    filled(&|k| k.is_none_or(|k| k.0 == Contents::Program && k.1 != Proof::Confirmed)),
                    0,
                    filled(&|k| k.is_some_and(|k| k.0 == Contents::Own)),
                ], "unsupported: TouchDesigner fills these itself".into()),
                "components: hierarchy": row([len(comps().filter(|k| self.stands_under(k, None) == Fit::Yes).count()), 0, 0, 0], "those that take `:under`".into()),
                "operators: content": row([len(classes.keys().filter(|k| self.text(k).is_some()).count()), 0, 0, 0], "those that take `:content`; all others make it themselves".into()),
                "operators: loops": row([len(classes.iter().filter(|(n, k)| self.delays_wires(n) || k.params.keys().any(|p| self.delays(n, p))).count()), 0, 0, 0], "those that read a loop one frame late".into()),
                "operations of the language": row([len(OPERATIONS.len() - missing.len()), 0, 0, len(missing.len())], list("no operator implements", &missing)),
                "simulation": row([len(models), 0, 0, len(classes.len() - models)], "unsupported: `tdl sim` says so; the network is built all the same".into()),
            },
            "discrepancies": if all { self.conflicts(true) } else { self.open_conflicts() },
            "contradicts_reviewed": reviewed,
            "gaps": c["gaps"],
        });
        out["reviewed_for_this_build"] = json!(self.gaps().is_empty());
        if let Some(says) = self.catalog.provenance.get(LABEL) {
            out["label"] = json!(says);
        }
        out
    }
}
