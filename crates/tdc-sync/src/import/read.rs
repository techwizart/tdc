//! Reads the snapshot into operators with their wires and parameters, and names in the report what has no form in the language.
use super::{Importer, Input, OPAQUE, Op, PASSES, Par, plain_path};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tdc_backend::lower::Level;
use tdc_backend::snapshot::{Ids, Object, local, opaque_bind};
use tdc_ir::graph::{
    CONTROLS, EMPTY, EXTERNAL, FLAG, Fields, INITIAL, LogicalDriver, ROOT_NAME, TOX, UNDER, folder_of, is_custom, valid_path,
};
use tdc_schema::canon::canonical;
use tdc_schema::schema::{Class, ParKind};
use tdc_syntax::syntax::quote;
use tdc_types::scalar::Lit;

/// Names of the entries in data that nothing interprets. The outer level says only which part of the host they come from.
fn opaque_keys(v: &Value) -> impl Iterator<Item = &String> {
    v.as_object().into_iter().flatten().flat_map(|(_, part)| part.as_object().into_iter().flatten()).map(|x| x.0)
}

const UNREAD: &str = "the driver is not interpreted";

/// Whether a logical id leads to one operator. The name of an external one is whatever stood in the parameter.
fn names_one(id: &str) -> bool {
    id.strip_prefix(EXTERNAL).is_none_or(plain_path)
}

/// Prints a constant so that the compiler reads back exactly the observed value.
fn constant(kind: &ParKind, v: &Value) -> Result<Par, &'static str> {
    let text = |v: &Value| match v.as_str() {
        Some(x) => Ok(Par::Text(quote(x))),
        None => Err("the value does not have the declared type"),
    };
    let float = |v: &Value| {
        let x = v.as_f64().ok_or("the value does not have the declared type")?;
        if canonical(&json!(x)) != canonical(v) {
            return Err("the number has no exact form in the language");
        }
        let narrow = Lit::F32(x as f32);
        let exact = narrow.finite() && (x == 0.0 || x as f32 != 0.0) && narrow.json().as_f64() == Some(x);
        Ok(if exact { Par::Text(format!("{x:?}")) } else { Par::Wide(format!("{x:?}")) })
    };
    let int = |v: &Value| {
        let whole = v.as_f64().filter(|x| x.fract() == 0.0 && x.abs() <= 9007199254740992.0).map(|x| x as i64);
        v.as_i64().or(whole).map(|i| Par::Text(i.to_string())).ok_or("the value is not a 64-bit integer")
    };
    let boolean = |v: &Value| v.as_bool().map(|b| Par::Text(b.to_string())).ok_or("the value does not have the declared type");
    match kind {
        ParKind::Float => float(v),
        ParKind::Int => int(v),
        ParKind::Bool => boolean(v),
        ParKind::Str | ParKind::Menu | ParKind::OpenMenu => text(v),
        ParKind::Pulse => Err("a pulse is an event and has no desired state"),
        ParKind::Ref(_) if v.as_str().is_some_and(tdc_schema::resolve::is_pattern) => text(v),
        ParKind::Ref(_) => Err("the reference names no operator"),
        ParKind::Unknown => match v {
            Value::String(_) => text(v),
            Value::Bool(_) => boolean(v),
            Value::Number(n) if n.is_f64() => float(v),
            Value::Number(_) => int(v),
            _ => Err("the value has no literal form"),
        },
    }
}

impl<'a> Importer<'a> {
    /// What a parameter of an operator takes, also one that the program itself gave a component.
    pub(super) fn kind(&self, o: &Object, k: &str) -> ParKind {
        let own = if is_custom(k) { tdc_schema::controls::find(&o.own_params(), k).cloned() } else { None };
        match own {
            _ if k == UNDER => ParKind::Ref(vec!["COMP".into()]),
            Some(p) => self.target.catalog.kind(&p),
            None => self.target.custom(&o.class).get(k).map_or_else(|| self.target.kind(&o.class, k), |p| self.target.catalog.kind(p)),
        }
    }

    /// Facts about the snapshot as a whole.
    pub(super) fn describe(&mut self) {
        let s = self.snapshot;
        if !s.complete {
            self.note("the snapshot is partial: operators that it does not list may exist".into());
        }
        if s.build != self.target.catalog.build {
            self.note(format!("the snapshot comes from build {}, the catalog describes {}", s.build, self.target.catalog.build));
        }
        if s.platform.as_ref().is_some_and(|p| *p != self.target.catalog.platform) {
            self.note(format!("the snapshot comes from another platform than the catalog, {}", self.target.catalog.target()));
        }
        for k in opaque_keys(&s.opaque) {
            self.note(format!("network data `{k}` has no language form; kept in the overlay"));
        }
        let ids = s.ids();
        self.names = s.objects.iter().map(|o| (ids[&o.name].clone(), o.name.as_str())).collect();
        let unowned = ids.values().filter(|i| i.starts_with(EXTERNAL)).count();
        if unowned > 0 && unowned == ids.len() {
            self.note(format!("{unowned} operators have no confirmed identity; the source manages them only after an explicit adoption"));
        }
        for (id, name) in self.names.clone() {
            let ours = self.program_id(name);
            // The compiler names the operators at the border of a component itself.
            if !id.starts_with(EXTERNAL) && id != ours && !self.is_border(name) {
                self.note(format!("{name}: the identity {id} is not expressed; the source calls it {ours}"));
            }
        }
        if s.objects.iter().any(|o| o.position.is_some()) {
            self.note("operator positions have no language form; kept in the overlay".into());
        }
    }

    pub(super) fn collect(&mut self) {
        let ids = self.snapshot.ids();
        for o in &self.snapshot.objects {
            if o.name == ROOT_NAME {
                if o.params.contains_key(CONTROLS) && self.controls(o).is_none() {
                    self.note("the controls of the project component have no language form; kept in the overlay".into());
                }
                continue;
            }
            if self.is_border(&o.name) {
                self.describe_border(o);
                continue;
            }
            if self.of_others(o) {
                self.describe_other(o);
                continue;
            }
            self.describe_extras(o);
            let class = match self.writable_class(o) {
                Ok(c) => c,
                Err(why) => {
                    self.leave_out(&o.name, &why);
                    continue;
                }
            };
            let open = self.open.contains(o.name.as_str());
            self.describe_component(o, open);
            if !valid_path(&o.name) {
                self.leave_out(&o.name, "the name is not valid in the language");
                continue;
            }
            let (wires, trouble) = self.wires(o, &ids);
            let params = self.params(o, class, &self.snapshot.fields(o, &ids, self.target));
            let contract = self.target.adapters.classes.get(&o.class);
            self.ops.push(Op { object: o, open, class, contract, wires, trouble, params });
        }
        self.reindex();
    }

    /// An operator in the network of a program that the program does not manage. The source says so as well: where something reads it, it is `external`.
    fn describe_other(&mut self, o: &Object) {
        let why = crate::sync::made_by(o, self.snapshot).unwrap_or_else(|| match o.opaque["factory"].is_string() {
            true => "TouchDesigner put it there".to_string(),
            false => format!("no program made it; `tdl snapshot --adopt {}` shows it to an import as well", o.name),
        });
        self.note(format!("{}: not managed, so it stays outside of the source; {why}", o.name));
    }

    /// Data of the host for which the language has no form.
    fn describe_extras(&mut self, o: &Object) {
        for k in opaque_keys(&o.opaque) {
            self.note(format!("{}: `{k}` has no language form; kept in the overlay", o.name));
        }
        // Bypass and lock are switches, which the source can say.
        let switches = !o.flags.is_empty() && o.opaque.as_object().is_some_and(|m| m.keys().all(|k| k == "flags"));
        let cells = o.unread().or(o.odd_cells());
        let strange = |(k, v): (&String, &Value)| !v.is_object() && (k != "cells" || cells.is_none());
        let unknown = !o.opaque.is_null() && o.opaque.as_object().is_none_or(|m| m.iter().any(strange));
        if unknown && !switches {
            self.note(format!("{}: uninterpreted host data; kept in the overlay", o.name));
        }
        if let Some(why) = o.unread() {
            self.note(format!("{}: nobody could read its cells ({why}); they are neither in the source nor in the overlay", o.name));
        } else if let Some(why) = o.odd_cells() {
            self.note(format!(
                "{}: its cells hold {why}, so the snapshot does not tell them apart; the source leaves its content out",
                o.name
            ));
            return;
        }
        match (&o.content, self.content(o)) {
            (Some(t), Some(_)) if !t.is_empty() => {
                self.note(format!("{}: the source holds its content; look at it, it may be code", o.name))
            }
            (Some(_), None) => {
                self.note(format!("{}: text content has no language form without a declared asset; kept in the overlay", o.name));
            }
            _ => {}
        }
        if self.level >= Level::Declared && self.target.adapters.code.runs_code(&o.class) {
            self.note(format!("{}: {} runs user code", o.name, o.class));
        }
    }

    /// The content of an operator as the source writes it, where the policy and the operator allow that.
    pub(super) fn content(&self, o: &Object) -> Option<String> {
        let text = o.content.as_deref().filter(|_| self.level == Level::Open && o.odd_cells().is_none())?;
        if !self.target.text(&o.class)?.table {
            return Some(quote(text));
        }
        if text.is_empty() {
            return Some("[]".into());
        }
        let rows: Vec<Vec<&str>> = text.split('\n').map(|r| r.split('\t').collect()).collect();
        let even = rows.iter().all(|r| r.len() == rows[0].len()) && !text.contains('\r');
        let row = |r: &Vec<&str>| format!("[{}]", r.iter().map(|c| quote(c)).collect::<Vec<_>>().join(" "));
        even.then(|| format!("[{}]", rows.iter().map(row).collect::<Vec<_>>().join(" ")))
    }

    /// Class of an operator that the source can hold, or the reason why it cannot.
    fn writable_class(&self, o: &Object) -> Result<&'a Class, String> {
        let class = self.target.catalog.classes.get(&o.class).ok_or_else(|| format!("class {} is not in the catalog", o.class))?;
        if self.level < Level::Declared && self.target.adapters.code.runs_code(&o.class) {
            return Err(format!("{} runs user code, which only the `declared` policy accepts", o.class));
        }
        if o.name.contains('/') && !self.open.contains(folder_of(&o.name)) {
            return Err("stands in a component that is not taken apart".into());
        }
        Ok(class)
    }

    /// What the source does not say about a component.
    fn describe_component(&mut self, o: &Object, open: bool) {
        if let Some(why) = self.learned.closed.get(&o.name).cloned() {
            self.note(format!("{}: its network is not taken apart, because {why}", o.name));
        }
        if open && o.params.contains_key(CONTROLS) && self.controls(o).is_none() {
            self.note(format!("{}: its controls have no language form; kept in the overlay", o.name));
        }
        if o.params.get(INITIAL).is_some_and(|v| v["value"] != EMPTY) {
            self.note(format!("{}: `:initial :empty` does not hold there any more; not in the source", o.name));
        }
    }

    /// Filled inputs with their real sources, and what is wrong with one of them.
    fn wires(&self, o: &'a Object, ids: &Ids) -> (Vec<Input>, Option<String>) {
        let (mut wires, mut trouble) = (vec![], vec![]);
        for (slot, w) in o.wires().enumerate() {
            let Some(w) = w else { continue };
            let src = w.src.as_str();
            let near = local(src, &self.snapshot.root);
            let Some((name, out)) = self.real(near, w.out.into()) else {
                trouble.push(format!("input {slot} reads a connector of {src} that has nothing behind it"));
                continue;
            };
            // An operator that the snapshot does not list keeps the path with which it is named.
            let far = if name == near { src } else { name };
            wires.push(Input { slot, id: ids.get(name).cloned().unwrap_or_else(|| format!("{EXTERNAL}{far}")), out });
        }
        (wires, (!trouble.is_empty()).then(|| trouble.join("; ")))
    }

    fn params(&mut self, o: &Object, class: &Class, fields: &Fields) -> BTreeMap<String, Par> {
        let mut out = BTreeMap::new();
        let own = o.own_params();
        for k in o.params.keys().filter(|k| !k.starts_with(FLAG) && ![TOX, CONTROLS, INITIAL].contains(&k.as_str())) {
            let known = class.params.contains_key(k) || self.target.custom(&o.class).contains_key(k);
            if k != UNDER && !known && tdc_schema::controls::find(&own, k).is_none() {
                self.note(format!("{}.{k}: {} declares no such parameter; kept in the overlay", o.name, o.class));
                continue;
            }
            let kept = self.learned.kept.get(&(o.name.clone(), k.clone())).copied();
            let v = &fields[&format!("par.{k}")];
            let par = match (self.parameter(o, k, v), kept) {
                // Only its typed form would come out different.
                (Ok(_), Some(why)) => LogicalDriver::read(v).and_then(|d| self.untouched(&d)).filter(|_| why == PASSES).ok_or(why),
                (read, _) => read,
            };
            let par = par.unwrap_or_else(|why| {
                self.keep(&o.name, k, why);
                Par::Keep
            });
            if let Par::Opaque(_) = par {
                self.note(format!("{}.{k}: {OPAQUE}", o.name));
            }
            out.insert(k.clone(), par);
        }
        out
    }

    /// What the source says for the driver of a parameter, or why it has to keep what is there.
    fn parameter(&self, o: &Object, k: &str, v: &Value) -> Result<Par, &'static str> {
        let class = o.class.as_str();
        let kind = self.kind(o, k);
        let Some(d) = LogicalDriver::read(v) else { return Err(UNREAD) };
        let empty = match &d {
            LogicalDriver::Default => true,
            LogicalDriver::Constant { value } => value.as_str().is_some_and(|x| x.trim().is_empty()),
            _ => false,
        };
        // What stands there stays. A program that names such a file needs an approval and a policy that allows it.
        if !empty && self.target.loads(class, k) {
            return Err("TouchDesigner loads the file that it names");
        }
        let plain = matches!(d, LogicalDriver::Constant { .. } | LogicalDriver::Reference { .. });
        if self.level < Level::Open && plain && self.target.adapters.code.carries_code(class, k, &kind) {
            return Err("the parameter holds or selects code");
        }
        match (d, &kind) {
            (LogicalDriver::Constant { value }, _) => constant(&kind, &value),
            (LogicalDriver::Reference { target }, ParKind::Ref(_)) => {
                if !names_one(&target) {
                    return Err("the value is a pattern, a list or a relative path, not one operator");
                }
                Ok(self.reference(vec![target]))
            }
            (LogicalDriver::References { targets }, ParKind::Ref(_)) => {
                if !targets.iter().all(|id| names_one(id)) {
                    return Err("the list holds a relative path");
                }
                Ok(self.reference(targets))
            }
            (d @ (LogicalDriver::Expression { .. } | LogicalDriver::Bind { .. }), _) => self.live(o, k, &d),
            (d, _) if opaque_bind(&d).is_some() => self.live(o, k, &d),
            (LogicalDriver::Export { .. }, _) => Err("an export belongs to the host"),
            _ => Err(UNREAD),
        }
    }
}
