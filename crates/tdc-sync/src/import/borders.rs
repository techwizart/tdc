//! Components that the source takes apart, and the operators at their borders, which the compiler makes itself.
use super::{Importer, Par};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use tdc_backend::lower::Level;
use tdc_backend::snapshot::{Object, local};
use tdc_ir::graph::{CONTROLS, ENTER, EXTERNAL, FLAG, INITIAL, INSIDE, LEAVE, ROOT_NAME, folder_of, valid_path};
use tdc_schema::resolve::Contents;

impl<'a> Importer<'a> {
    /// Decides which components the source writes with their network, and which operators at their borders the compiler makes itself.
    pub(super) fn take_apart(&mut self) {
        self.open_components();
        self.find_borders();
    }

    fn open_components(&mut self) {
        let s = self.snapshot;
        let t = self.target;
        let mut all: Vec<&Object> = s.objects.iter().filter(|o| o.name != ROOT_NAME).collect();
        all.sort_by_key(|o| o.name.matches('/').count());
        let holds: BTreeSet<&str> = all.iter().map(|o| folder_of(&o.name)).collect();
        for o in all {
            let ours =
                o.params.contains_key(CONTROLS) || o.params.contains_key(INITIAL) || s.by_logical(o).is_some_and(|i| i.ends_with("/@"));
            if !holds.contains(o.name.as_str()) && !ours {
                continue;
            }
            let up = folder_of(&o.name);
            if !up.is_empty() && !self.open.contains(up) || !valid_path(&o.name) || self.learned.closed.contains_key(&o.name) {
                continue;
            }
            let why = match t.catalog.classes.get(&o.class) {
                None => continue,
                Some(c) if c.family != "COMP" => "its class is no component",
                Some(_) if self.level < Level::Declared && t.adapters.code.runs_code(&o.class) => continue,
                Some(_) if t.tox(&o.class).is_some() => "its network belongs to a file",
                Some(_) if t.contents(&o.class).is_some_and(|k| k.contents == Contents::Own) => "TouchDesigner decides what is in it",
                Some(_) => {
                    self.open.insert(&o.name);
                    continue;
                }
            };
            self.learned.closed.insert(o.name.clone(), why.into());
        }
    }

    fn find_borders(&mut self) {
        let s = self.snapshot;
        let sides = self.border_classes();
        let mut found: BTreeMap<(&str, &'static str), Vec<(f64, &Object)>> = BTreeMap::new();
        for o in s.objects.iter().filter(|o| self.open.contains(folder_of(&o.name))) {
            let Some((side, order)) = sides.get(o.class.as_str()) else { continue };
            let place = o.params.get(*order).map_or(Some(0.0), |v| v["value"].as_f64()).unwrap_or(-1.0);
            found.entry((folder_of(&o.name), *side)).or_default().push((place, o));
        }
        let read: BTreeSet<(&str, u64)> = s.objects.iter().flat_map(|o| &o.inputs).filter_map(|w| self.origin(w)).collect();
        for ((home, side), mut list) in found {
            // Equal places count by name.
            list.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
            for (k, (_, o)) in list.iter().enumerate() {
                let wired = match side {
                    ENTER => s.object(home).and_then(|h| h.inputs.get(k)).is_some_and(|w| w["src"].is_string()),
                    _ => read.contains(&(home, k as u64)),
                };
                // One that nothing is connected to is an operator like others.
                if wired {
                    self.borders.insert((home, side, k), &o.name);
                }
            }
        }
    }

    /// The class of an In or Out operator, the side it stands at and the parameter with its place.
    fn border_classes(&self) -> BTreeMap<&'a str, (&'static str, &'a str)> {
        let mut sides = BTreeMap::new();
        for (k, r) in &self.target.adapters.lowering {
            let side = [("enter ", ENTER), ("leave ", LEAVE)].into_iter().find(|x| k.starts_with(x.0));
            if let (Some((_, side)), Some(order)) = (side, r.operands.get("order")) {
                sides.insert(r.class.as_str(), (side, order.as_str()));
            }
        }
        sides
    }

    /// Operator and output that a wire of the snapshot names.
    pub(super) fn origin<'w>(&self, wire: &'w Value) -> Option<(&'w str, u64)> {
        Some((local(wire["src"].as_str()?, &self.snapshot.root), wire["out"].as_u64().unwrap_or(0)))
    }

    /// The compiler makes this operator with its place and nothing else, so whatever a person set on it is not in the source.
    pub(super) fn describe_border(&mut self, o: &Object) {
        let order: BTreeSet<&String> =
            self.target.adapters.lowering.values().filter(|r| r.class == o.class).flat_map(|r| r.operands.values()).collect();
        let mut more: Vec<String> =
            o.params.keys().filter(|k| !order.contains(k) && !k.starts_with(FLAG)).map(|k| format!("`{k}`")).collect();
        more.extend(self.flags(o).iter().map(|f| format!("`{f}`")));
        more.extend(o.opaque.as_object().into_iter().flatten().filter(|k| k.0 != "flags").map(|k| format!("`{}`", k.0)));
        if !more.is_empty() {
            let m = format!("{}: the compiler makes this operator without {}; kept in the overlay", o.name, more.join(", "));
            self.note(m);
        }
    }

    pub(super) fn is_border(&self, name: &str) -> bool {
        self.borders.values().any(|b| *b == name)
    }

    pub(super) fn is_enter(&self, name: &str) -> bool {
        self.borders.iter().any(|(k, b)| k.1 == ENTER && *b == name)
    }

    /// Where a wire really comes from, through the borders of the components that are taken apart.
    pub(super) fn real(&self, name: &'a str, out: u64) -> Option<(&'a str, u64)> {
        let (mut name, mut out) = (name, out);
        for _ in 0..=self.snapshot.objects.len() {
            let next = if self.open.contains(name) {
                let b = self.borders.get(&(name, LEAVE, usize::try_from(out).ok()?))?;
                self.snapshot.object(b)?.inputs.first()?
            } else if let Some(((home, _, k), _)) = self.borders.iter().find(|x| x.0.1 == ENTER && *x.1 == name) {
                self.snapshot.object(home)?.inputs.get(*k)?
            } else {
                return Some((name, out));
            };
            (name, out) = self.origin(next)?;
        }
        None
    }

    /// References by what they stand for: an operator at a border leads to its source.
    pub(super) fn reference(&self, ids: Vec<String>) -> Par {
        let known = self.snapshot.ids();
        let seen: Vec<String> = ids.iter().map(|id| self.outer_name(id).to_string()).collect();
        let real = |id: String| {
            let at = self.names.get(&id).filter(|n| self.is_border(n)).and_then(|n| self.real(n, 0)).filter(|x| x.1 == 0);
            at.map_or(id, |(n, _)| known.get(n).cloned().unwrap_or_else(|| format!("{EXTERNAL}{n}")))
        };
        Par::Ref { ids: ids.into_iter().map(real).collect(), seen }
    }

    /// Identity that the source gives to an operator.
    pub(super) fn program_id(&self, name: &str) -> String {
        if name == ROOT_NAME {
            return format!("{}/{INSIDE}", self.patch);
        }
        let mut id = self.patch.to_string();
        let mut at = 0;
        for part in name.split('/') {
            at += part.len();
            let _ = write!(id, "/{part}");
            if self.open.contains(&name[..at]) {
                let _ = write!(id, "/{INSIDE}");
            }
            at += 1;
        }
        id
    }
}
