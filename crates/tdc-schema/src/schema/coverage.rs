//! How much of a target is known, for people who decide whether a catalog is good enough.
use super::{GENERIC, LABEL, ParKind, Param, Property, Target};
use crate::learned::Contradiction;
use crate::resolve::{Contents, Fit, Proof, State};
use crate::rules::OPERATIONS;
use serde_json::{Value, json};
use std::collections::BTreeMap;

impl Target {
    /// Numbers of facts by how well they are known, for all operators and under `facts` for those that a running TouchDesigner told about and the
    /// others. `menus` counts what the compiler does with a list: only a closed one refuses a word.
    pub fn coverage(&self) -> Value {
        self.covered(&self.contradictions())
    }

    fn covered(&self, against: &[Contradiction]) -> Value {
        let total = self.tallies(against, &|_| true);
        let classes = &self.catalog.classes;
        let group = |asked: bool| {
            let these = || classes.values().filter(|k| k.was_asked() == asked);
            let mut v = json!(self.tallies(against, &|k| k.was_asked() == asked));
            v["operators"] = json!(these().count());
            v["parameters"] = json!(these().map(|k| k.params.len()).sum::<usize>());
            // Parameters that TouchDesigner has and the catalog leaves out.
            v["left_out"] = json!(these().filter_map(|k| k.observed.as_ref()).map(|o| o.left_out).sum::<usize>());
            v
        };
        let lists = |state| total["menus"][&state];
        let all: Vec<(&str, &str, &Param)> =
            classes.iter().flat_map(|(n, k)| k.params.iter().map(move |(p, x)| (n.as_str(), p.as_str(), x))).collect();
        let count = |f: &dyn Fn(&Param) -> bool| all.iter().filter(|(.., x)| f(x)).count();
        let kind = |x: &Param| self.catalog.kind(x);
        let menu = |x: &Param| kind(x) == ParKind::Menu;
        let text = |x: &Param| kind(x) == ParKind::OpenMenu;
        let closed = |x: &Param| x.menu.as_ref().is_some_and(|m| m.closed);
        let references = |known: bool| {
            let known = |r: crate::resolve::Reference| (r.evidence != Proof::Unresolved) == known;
            all.iter().filter(|(n, p, _)| self.reference(n, p).is_some_and(known)).count()
        };
        let ports = |f: &dyn Fn(&str) -> bool| classes.keys().filter(|n| f(n)).count();
        let own = |n: &str| self.adapters.classes.contains_key(n);
        let told = |n: &str| !own(n) && self.outputs(n).is_some();
        let asked = |n: &str| classes[n].inputs.as_ref().map(|f| f.evidence.certain());
        json!({
            "parameters": all.len(),
            "types": total["types"],
            "menus": {
                "closed": count(&|x| menu(x) && closed(x)),
                "open": count(&|x| menu(x) && x.menu.is_some() && !closed(x)) - lists(State::Incomplete) - lists(State::Conflicting),
                "incomplete": lists(State::Incomplete),
                "conflicting": lists(State::Conflicting),
                "unknown": count(&|x| menu(x) && x.menu.is_none()),
            },
            "texts_with_a_menu": {"listed": count(&|x| text(x) && x.menu.is_some()), "without_suggestions": count(&|x| text(x) && x.menu.is_none())},
            "defaults": total["defaults"],
            "ranges": total["ranges"],
            "facts": {"observed": group(true), "not_observed": group(false)},
            "dynamic": count(&|x| !x.dynamic.is_empty()),
            "filtered": count(&|x| !x.filtered.is_empty()),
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

    /// Why parameters have no type, with the number of each reason.
    fn untyped(&self) -> String {
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        let all = self.catalog.classes.values().flat_map(|k| k.params.values());
        all.filter(|p| self.catalog.kind(p) == ParKind::Unknown).for_each(|p| *by.entry(&p.ty).or_default() += 1);
        let why = |(ty, n): (&str, usize)| match self.catalog.types.get(ty) {
            _ if ty == GENERIC => format!("; {n} are declared as `{ty}` alone, which names no type"),
            None => format!("; {n} are `{ty}`, which no file defines"),
            Some(value) => format!("; {n} are `{ty}`, which is {value}"),
        };
        by.into_iter().map(why).collect()
    }

    /// Classes of which a running TouchDesigner could tell something that is only partly known or in conflict, with the number of such facts by
    /// kind. A class that was asked for has nothing more to tell.
    pub fn learnable(&self) -> BTreeMap<&str, BTreeMap<&'static str, usize>> {
        let mut out = BTreeMap::new();
        for (n, k) in self.catalog.classes.iter().filter(|(_, k)| !k.is_custom() && k.observed.is_none()) {
            let mut open: BTreeMap<&str, usize> = BTreeMap::new();
            let mut note = |what, is: bool| *open.entry(what).or_default() += usize::from(is);
            for (name, p) in &k.params {
                let kind = self.catalog.kind(p);
                note("types", kind == ParKind::Unknown);
                note("menus", kind == ParKind::Menu && p.menu.as_ref().is_none_or(|m| !m.closed));
                note("defaults", self.state(n, name, p, Property::Default) == State::Missing);
                note("ranges", self.state(n, name, p, Property::Range) == State::Missing);
            }
            let wires = k.family != "COMP";
            note("inputs", wires && k.inputs.as_ref().is_none_or(|f| !f.evidence.certain()));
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
    /// the compiler refuses it. `facts` says the same by operators that a running TouchDesigner told about and others. Both are about what is in use;
    /// `discrepancies` is the record of how the sources differ, and most of those are settled.
    pub fn audit(&self, all: bool) -> Value {
        let reviewed = self.contradictions();
        let c = self.covered(&reviewed);
        let n = |path: &str| c.pointer(path).and_then(Value::as_u64).unwrap_or(0);
        let classes = &self.catalog.classes;
        let row = |[supported, partly, conflicting, unsupported]: [u64; 4], note: String| json!({"supported": supported, "partly": partly, "conflicting": conflicting, "unsupported": unsupported, "note": note});
        let len = |x: usize| x as u64;
        let total = self.tallies(&reviewed, &|_| true);
        let sum = |what: &str, all: &[State]| all.iter().map(|s| len(total[what][s])).sum::<u64>();
        let of = |what: &str, state| total[what][&state];
        // What does not apply is no gap, so it is in no column.
        let by_state = |what: &str, note: String| {
            let partly = sum(what, &[State::Incomplete, State::Dynamic, State::Filtered, State::Missing]);
            row([sum(what, &[State::Known, State::Inferred]), partly, sum(what, &[State::Conflicting]), 0], note)
        };
        // What only the help or another build names is not refused, so it is not known well enough to check.
        let sure = |what: &str, note: String| {
            row([sum(what, &[State::Known]), sum(what, &[State::Inferred, State::Missing]), sum(what, &[State::Conflicting]), 0], note)
        };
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
        let mut out = json!({
            "target": self.catalog.target(), "key": self.catalog.key(), "fingerprint": self.fingerprint(),
            "features": {
                "operators": row([len(classes.len()), 0, 0, 0], "every class of the catalog has a constructor".into()),
                "parameters: type": sure("types", format!("partly: any value is accepted, with a warning unless the help agrees{}", self.untyped())),
                "parameters: menu": row([n("/menus/closed") + n("/menus/open"), n("/menus/unknown") + n("/menus/incomplete"), n("/menus/conflicting"), 0], format!("{} lists are complete; an unknown word is only a warning elsewhere. partly: of {} the help names more items than a new operator has, {} are not known", n("/menus/closed"), n("/menus/incomplete"), n("/menus/unknown"))),
                "parameters: default": by_state("defaults", format!("partly: a program that relies on a default cannot be checked; {} differ between operators, {} were left out because they may name something on a computer. Not counted: {} pulses, which have none", of("defaults", State::Dynamic), of("defaults", State::Filtered), of("defaults", State::NotApplicable))),
                "parameters: range": by_state("ranges", "of numbers; partly: a value outside is not noticed".into()),
                "parameters: description": row([len(told), n("/parameters") - len(told), 0, 0], self.texts().problem.clone().unwrap_or_default()),
                "references: what fits": row([n("/references/reviewed"), n("/references/only_declared"), 0, 0], "partly: only the declaration is known".into()),
                "inputs: number": sure("inputs", format!("partly: {} asked from another build, {} not known. Not counted: {} components, whose contents decide", of("inputs", State::Inferred), of("inputs", State::Missing), of("inputs", State::NotApplicable))),
                "outputs: number": by_state("outputs", format!("partly: for {} only the first one is known. Not counted: {} components, whose contents decide", of("outputs", State::Incomplete), of("outputs", State::NotApplicable))),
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
            "facts": c["facts"],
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
