//! Lowering of operators that the program names itself, native and foreign, with the drivers of their parameters.
use super::Lower;
use super::layout::node_name;
use super::policy::Level;
use super::source::{interface, one_expression};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use tdc_ir::graph::{CONTROLS, Content, Driver, EXTERNAL, ROOT_NAME, is_root, relative};
use tdc_ir::ir::{self, Atom, Binding, Native, PVal, PortRef, VId};
use tdc_schema::canon::sha256_hex;
use tdc_schema::rules::{ForeignKind, Language};
use tdc_schema::schema::{ParKind, UniformBinding};
use tdc_syntax::diag::{Diagnostic, Res, Span};
use tdc_syntax::syntax::Origin;
use tdc_types::scalar::Lit;
use tdc_types::types::{Extern, PyAst, Ty};

impl<'a> Lower<'a> {
    /// Connects a dynamic scalar to a parameter: an export, or a channel expression when references are permitted.
    pub(super) fn signal(&mut self, b: &Binding, n: usize, param: &str, v: VId, at: &Origin) -> Res<()> {
        let src = self.wire(v).src;
        let picked = self.picked.get(&v).cloned();
        let d = if self.policy.level >= Level::References {
            let read = PyAst::Channel(String::new(), picked.clone().unwrap_or("0".into()));
            Driver::Expression {
                expr: tdc_ir::contracts::render(&read, &|_| self.src_name(&self.g.nodes[n].name, &src)),
                reads: vec![src],
                values: BTreeMap::new(),
                // Only the first channel may come from another operator that computes the same value.
                source: if picked.is_some() { "td-expr" } else { "channel" }.into(),
            }
        } else {
            let Ok(channel) = picked.unwrap_or("0".into()).parse() else {
                let m = format!("policy `native` does not permit a channel by its name on `{param}`, which needs an expression");
                return Err(Diagnostic::error("E610", m).at(&at.span).path(&b.path));
            };
            self.note(format!("{}: exporting a channel to `{param}` is not confirmed on a host", self.g.nodes[n].id));
            Driver::Export { source: src, channel }
        };
        let id = self.g.nodes[n].id.clone();
        self.g.nodes[n].params.insert(param.into(), d);
        self.origin(b, &id, Some(format!("par.{param}")), at, "lower.driver.channel");
        Ok(())
    }

    /// How the operator named `from` calls another one.
    fn src_name(&self, from: &str, id: &str) -> String {
        if is_root(id) {
            return format!("^{}", from.matches('/').count() + 1);
        }
        let to = id.strip_prefix(EXTERNAL).map_or_else(|| node_name(id), str::to_string);
        if to == from && tdc_ir::graph::is_component(id) {
            return ".".into();
        }
        // A component around the operator is its parent under any name, also when somebody renames it or saves it as a file.
        if from.starts_with(&format!("{to}/")) {
            return format!("^{}", from[to.len()..].matches('/').count());
        }
        relative(from, &to)
    }

    /// Refuses operators and parameters that would activate code without a manifest entry.
    fn code(&self, b: &Binding, x: &Native) -> Res<()> {
        let level = self.policy.level;
        let deny = |m: String, at: &Span, fix: &str| Err(Diagnostic::error("E610", m).at(at).path(&b.path).fix(fix, None));
        let declare = "declare the code with `extern` and list its file in the manifest";
        if level < Level::Declared && self.t.adapters.code.runs_code(&x.class) {
            let m = format!("policy `{}` does not permit {}, which runs user code", level.name(), x.class);
            return deny(m, &b.origin.span, declare);
        }
        if !self.t.catalog.classes.contains_key(&x.class) {
            return Ok(());
        }
        let list = x.params.iter().find(|p| p.0 == CONTROLS).map(|p| &p.1);
        let own = match list {
            Some(PVal::Set(Atom::Lit(Lit::Str(list), _))) => tdc_schema::controls::definitions(list),
            _ => BTreeMap::new(),
        };
        for (k, v, at) in &x.params {
            if matches!(v, PVal::KeepObserved | PVal::ResetToDefault) {
                continue;
            }
            let empty = matches!(v, PVal::Set(Atom::Lit(Lit::Str(s), _)) if s.trim().is_empty());
            // The start value of a Python parameter is code, like any other value of it.
            if k == CONTROLS && level < Level::Open && self.holds_python(v) {
                return deny(
                    format!("policy `{}` does not permit the code in a `python` parameter", level.name()),
                    &b.origin.span,
                    "leave its start value empty, or use a parameter of another kind",
                );
            }
            if !empty && level < Level::Open && self.t.loads(&x.class, k) {
                let m = format!(
                    "policy `{}` does not permit {}.{k}: TouchDesigner would load a file of its own computer, which nobody checked",
                    level.name(),
                    x.class
                );
                return deny(m, &at.span, "put the file into the project and run `tdl schema learn FILE.tox`");
            }
            let python = !empty && tdc_schema::controls::find(&own, k).is_some_and(|p| p.ty == "ParPython");
            if level < Level::Open && (python || self.t.adapters.code.carries_code(&x.class, k, &self.t.kind(&x.class, k))) {
                return deny(format!("{}.{k} holds or selects code that no manifest entry covers", x.class), &at.span, declare);
            }
        }
        Ok(())
    }

    fn holds_python(&self, list: &PVal) -> bool {
        let PVal::Set(Atom::Lit(Lit::Str(list), _)) = list else { return false };
        let code =
            |p: &tdc_schema::schema::Param| self.t.catalog.kind(p) == ParKind::Unknown && p.default.as_ref().is_some_and(|d| d.value != "");
        tdc_schema::controls::definitions(list).values().any(code)
    }

    pub(super) fn native(&mut self, b: &Binding, x: &Native) -> Res<()> {
        self.code(b, x)?;
        let inputs = x.inputs.iter().map(|i| i.as_ref().map(|p| self.port(p))).collect();
        let n = self.push(b, b.path.clone(), &x.class, inputs, "lower.native")?;
        self.g.nodes[n].after = x.after.iter().map(|v| self.wire(*v).src).collect();
        if let Some(f) = self.t.tox(&x.class) {
            if !self.policy.component(f, &b.origin.span)? {
                self.note(format!("{}: the file {} is not here; its learned interface was used", b.path, f.path));
            }
            self.derived(b, n, tdc_ir::graph::TOX, Value::String(f.field()), "lower.tox");
        }
        let level = self.t.adapters.capability(&x.class);
        if level == tdc_schema::schema::Capability::KnownSchema {
            self.note(format!("{}: only declared fields of {} are known", b.path, x.class));
        }
        let set: Vec<&str> = x.params.iter().map(|p| p.0.as_str()).collect();
        for (k, v, at) in &x.params {
            self.drive(b, n, k, v, at, &set)?;
        }
        if let Some(c) = &x.content {
            let (text, asset) = self.content(b, &x.class, c)?;
            self.g.nodes[n].content = Some(Content { sha256: sha256_hex(text.as_bytes()), text, asset });
            self.origin(b, &b.path, Some("content".into()), &b.origin, "lower.native");
        }
        Ok(())
    }

    /// Content of an operator, and the file that it comes from. Anything in the project may run it, so it counts as code.
    fn content(&self, b: &Binding, class: &str, c: &ir::Content) -> Res<(String, Option<String>)> {
        let table = self.t.text(class).is_some_and(|t| t.table);
        match c {
            ir::Content::Asset(path) => {
                let (text, _) = self.policy.asset(path, &b.origin.span)?;
                // The last line of a file ends, the last row of a table does not.
                let text = if table { text.replace("\r\n", "\n").trim_end_matches('\n').to_string() } else { text };
                let width = |l: &str| l.matches('\t').count();
                if table && (text.contains('\r') || text.lines().any(|l| width(l) != width(text.lines().next().unwrap_or_default()))) {
                    let m = format!("{path:?} is no table: every line needs the same number of cells, with a tab between them");
                    return Err(Diagnostic::error("E313", m).at(&b.origin.span).path(&b.path));
                }
                Ok((text, Some(path.clone())))
            }
            ir::Content::Text(_) if self.policy.level < Level::Open => {
                let m = format!(
                    "policy `{}` does not permit content of {class} in the program, because it may be used as code",
                    self.policy.level.name()
                );
                let fix = "put it into a file, list that in the manifest and write `:content (asset \"file\")`";
                Err(Diagnostic::error("E610", m).at(&b.origin.span).path(&b.path).fix(fix, None))
            }
            ir::Content::Text(text) => Ok((text.clone(), None)),
        }
    }

    /// An export: an operator beside the target takes the one channel and names it after the parameter, which is how the host finds it.
    fn export(&mut self, b: &Binding, n: usize, k: &str, v: VId, at: &Origin) -> Res<Driver> {
        let (id, name, src) = (self.g.nodes[n].id.clone(), self.g.nodes[n].name.clone(), self.wire(v).src);
        let channel = self.picked.get(&v).cloned().unwrap_or("*".into());
        if channel.chars().all(|c| c.is_ascii_digit()) {
            let d = Diagnostic::error(
                "E460",
                format!("the export to `{k}` takes channel {channel} by its number, and the host selects channels by name"),
            );
            return Err(d.at(&at.span).path(&b.path).fix("name the channel: `(channel op \"tx\")`", None));
        }
        let pass = "lower.driver.export";
        let helper = format!("{}/export/{k}", id.strip_suffix("/@").unwrap_or(&id));
        let (h, rule) = self.operation(b, helper.clone(), "export", vec![], pass)?;
        self.g.nodes[h].effects = vec![];
        self.g.nodes[h].params.insert(rule.operands["source"].clone(), Driver::Reference { target: src });
        self.derived(b, h, tdc_ir::graph::EXPORTS, json!(true), pass);
        self.derived(b, h, &rule.operands["channel"], json!(channel), pass);
        self.derived(b, h, &rule.operands["name"], json!(tdc_ir::graph::exported(&name, k)), pass);
        Ok(Driver::Export { source: helper, channel: 0 })
    }

    /// A driver that the compiler cannot interpret. Nobody reviewed it, so only the policy without limits takes it.
    fn opaque(&mut self, b: &Binding, n: usize, k: &str, (bind, text): (bool, &str), reads: &[(String, VId)], at: &Origin) -> Res<Driver> {
        let bad = |code: &str, m: String| Diagnostic::error(code, m).at(&at.span).path(&b.path);
        if self.policy.level < Level::Open {
            let m = format!(
                "policy `{}` does not permit an opaque value on `{k}`, which is code that nobody checked",
                self.policy.level.name()
            );
            let fix = "use `td-expr` or `bind`, or put the expression into a file and declare it with `py-expr`";
            return Err(bad("E610", m).fix(fix, None));
        }
        if !one_expression(text) {
            return Err(bad("E622", format!("the opaque value of `{k}` must be exactly one Python expression")));
        }
        if !bind {
            let (mut expr, mut ids) = (text.to_string(), vec![]);
            for (key, v) in reads {
                let (hole, id) = (format!("{{{key}}}"), self.wire(*v).src);
                if ['\'', '"'].iter().any(|q| text.contains(&format!("{q}{hole}{q}"))) {
                    return Err(bad("E622", format!("`{hole}` in quotes would stay a text"))
                        .fix(format!("write `{hole}`, which stands for the whole `op('...')`"), None));
                }
                let from = &self.g.nodes[n].name;
                let call = if matches!(self.p.bindings[*v].ty, Ty::Sig(..) | Ty::Channel(_)) {
                    let read = PyAst::Channel(String::new(), self.picked.get(v).cloned().unwrap_or("0".into()));
                    tdc_ir::contracts::render(&read, &|_| self.src_name(from, &id))
                } else {
                    let name = if is_root(&id) {
                        ROOT_NAME.into()
                    } else {
                        id.strip_prefix(EXTERNAL).map_or_else(|| node_name(&id), str::to_string)
                    };
                    tdc_ir::graph::call(from, &name)
                };
                expr = expr.replace(&hole, &call);
                ids.push(id);
            }
            if !reads.is_empty() {
                self.note(format!("{}: what the opaque value of `{k}` reads is declared, not proven", b.path));
            }
            return Ok(Driver::Expression { expr, reads: ids, values: BTreeMap::new(), source: "opaque".into() });
        }
        let raw = crate::snapshot::HostDriver::Bind { expr: text.into() }.json();
        let whole = self.p.bindings.iter().any(|b| is_root(&b.path));
        let known = |n: &str| (whole && n == ROOT_NAME).then(String::new);
        if let Some((_, p)) = crate::snapshot::bound(&self.g.nodes[n].name, text, &known) {
            let fix = format!("write `(bind (param (ref operator) :{p}))`, with `(external ...)` for an operator outside of the program");
            return Err(bad("E210", format!("the bind of `{k}` names one parameter, so it needs no opaque value")).fix(fix, None));
        }
        Ok(Driver::Opaque { raw })
    }

    /// Writes one parameter of a node. `set` names all parameters that the program gives to this node.
    fn drive(&mut self, b: &Binding, n: usize, k: &str, v: &PVal, at: &Origin, set: &[&str]) -> Res<()> {
        let d = match v {
            PVal::Set(Atom::Lit(l, o)) => return self.set(b, n, k, l, o.as_ref(), "lower.native"),
            PVal::Set(Atom::Val(v)) => return self.signal(b, n, k, *v, at),
            PVal::Ref(v) => Driver::Reference { target: self.wire(*v).src },
            PVal::Refs(v) => Driver::References { targets: v.iter().map(|v| self.wire(*v).src).collect() },
            PVal::KeepObserved => Driver::KeepObserved,
            PVal::ResetToDefault => Driver::ResetToDefault,
            PVal::TdExpr { reads, body } => {
                self.need_references(b, k, at, "a generated expression")?;
                self.need_unit(b, n, k, at, set);
                self.generated(n, reads, body)
            }
            PVal::PyExpr { asset, reads, .. } => {
                let expr = self.written(asset, at)?;
                self.note(format!("{}: dependencies of {asset:?} are declared, not proven", b.path));
                let reads = reads.iter().map(|r| self.wire(r.0).src).collect();
                Driver::Expression { expr, reads, values: BTreeMap::new(), source: format!("asset:{asset}") }
            }
            PVal::Bind { target, param } => {
                self.need_references(b, k, at, "a bind, which generates a reference,")?;
                let target = self.wire(*target).src;
                if target == b.path && param == k {
                    return Err(Diagnostic::error("E410", format!("`{k}` is bound to itself")).at(&at.span));
                }
                Driver::Bind { target, param: param.clone() }
            }
            PVal::Opaque { bind, text, reads } => self.opaque(b, n, k, (*bind, text), reads, at)?,
            PVal::Export(v) => self.export(b, n, k, *v, at)?,
            PVal::Pulse => {
                self.g.pulses.push((b.path.clone(), k.into()));
                return Ok(());
            }
        };
        self.g.nodes[n].params.insert(k.into(), d);
        self.origin(b, &b.path, Some(format!("par.{k}")), at, "lower.native");
        Ok(())
    }

    fn need_references(&self, b: &Binding, k: &str, at: &Origin, what: &str) -> Res<()> {
        if self.policy.level >= Level::References {
            return Ok(());
        }
        let m = format!("policy `{}` does not permit {what} on `{k}`", self.policy.level.name());
        Err(Diagnostic::error("E610", m).at(&at.span).path(&b.path))
    }

    /// Blocks an expression on a parameter whose unit the program leaves open.
    fn need_unit(&mut self, b: &Binding, n: usize, k: &str, at: &Origin, set: &[&str]) {
        if let Some(u) = self.unit_selector(&self.g.nodes[n].class, k)
            && !set.contains(&u.as_str())
        {
            let m = format!("`{k}` depends on the unit selector `{u}`, which is not set");
            self.g.blockers.push(*Diagnostic::error("E313", m).at(&at.span).path(&b.path));
        }
    }

    /// An expression that the compiler prints.
    fn generated(&self, n: usize, reads: &[(String, VId)], body: &PyAst) -> Driver {
        let from = &self.g.nodes[n].name;
        let names: BTreeMap<&str, String> = reads.iter().map(|(k, v)| (k.as_str(), self.src_name(from, &self.wire(*v).src))).collect();
        let expr = tdc_ir::contracts::render(body, &|k| names[k].clone());
        let (mut values, mut whole): (BTreeMap<String, BTreeSet<String>>, BTreeSet<String>) = Default::default();
        for (k, v) in reads {
            let (mut params, mut data) = (vec![], false);
            tdc_ir::contracts::uses(body, k, &mut params, &mut data);
            let id = self.wire(*v).src;
            values.entry(id.clone()).or_default().extend(params.into_iter().map(String::from));
            whole.extend(data.then_some(id));
        }
        values.retain(|id, _| !whole.contains(id));
        Driver::Expression { expr, reads: reads.iter().map(|r| self.wire(r.1).src).collect(), values, source: "td-expr".into() }
    }

    /// The expression that somebody wrote into a file.
    fn written(&self, asset: &str, at: &Origin) -> Res<String> {
        let (text, _) = self.policy.asset(asset, &at.span)?;
        let expr = text.trim();
        if !one_expression(expr) {
            return Err(Diagnostic::error("E622", format!("{asset:?} must hold exactly one Python expression")).at(&at.span));
        }
        Ok(expr.into())
    }

    /// Unit menu that accompanies a parameter, by the naming rule of its declared group.
    fn unit_selector(&self, class: &str, param: &str) -> Option<String> {
        let c = &self.t.catalog.classes[class];
        let g = c.params.get(param)?.group.clone()?;
        // A later block of a sequence has a unit menu of its own.
        let g = match c.params.block(param) {
            Some(b) => g.replacen(&format!("{}0", b.sequence), &format!("{}{}", b.sequence, b.index), 1),
            None => g,
        };
        Some(format!("{g}unit")).filter(|u| c.params.contains_key(u))
    }

    pub(super) fn foreign(&mut self, b: &Binding, contract: &str, inputs: &[PortRef], uniforms: &[(String, Vec<PVal>)]) -> Res<()> {
        let e = &self.p.externs[contract];
        let unknown = |l: &Self| Err(l.unsupported(b, &format!("foreign kind `{}`", e.kind)));
        let Some(kind) = self.t.adapters.foreign.get(&e.kind) else { return unknown(self) };
        let text = self.foreign_text(b, e, kind)?;
        let Some(field) = kind.code_param.as_deref() else { return unknown(self) };
        if !self.t.catalog.classes[&e.operator].params.contains_key(field) {
            return Err(Diagnostic::error("E621", format!("{} has no `{field}` parameter in this catalog", e.operator)).at(&e.span));
        }
        let layout = if uniforms.is_empty() { None } else { Some(self.uniform_layout(b, e, uniforms.len())?) };

        let code = format!("{}/code", b.path);
        let (d, _) = self.operation(b, code.clone(), "text", vec![], "lower.foreign.asset")?;
        self.g.nodes[d].effects = vec![];
        self.g.nodes[d].content = Some(Content { sha256: sha256_hex(text.as_bytes()), text, asset: Some(e.asset.clone()) });
        let pass = "lower.foreign.operator";
        let wires = inputs.iter().map(|p| Some(self.port(p))).collect();
        let n = self.push(b, b.path.clone(), &e.operator, wires, pass)?;
        self.g.nodes[n].params.insert(field.into(), Driver::Reference { target: code });
        self.origin(b, &b.path, Some(format!("par.{field}")), &b.origin, pass);
        for (k, v) in &kind.values {
            self.derived(b, n, k, v.clone(), pass);
        }
        if let Some(layout) = layout {
            self.uniforms(b, n, layout, uniforms)?;
        }
        self.note(format!("{}: {} has not been compiled or run by TouchDesigner", b.path, e.asset));
        Ok(())
    }

    /// The code of a foreign operator, after the comparison with its declared interface.
    fn foreign_text(&mut self, b: &Binding, e: &Extern, kind: &ForeignKind) -> Res<String> {
        let mut files = if kind.language == Language::Python {
            vec![(e.asset.clone(), self.policy.asset(&e.asset, &e.span)?.0)]
        } else {
            self.policy.shader(&e.asset, &e.span)?
        };
        let open = interface(e, kind, &files.iter().map(|f| f.1.as_str()).collect::<Vec<_>>().join("\n"))?;
        open.into_iter().for_each(|m| self.note(format!("{}: {m}", b.path)));
        for (name, _) in &files[1..] {
            self.note(format!("{}: the host must resolve the include {name:?}; it is not transferred", b.path));
        }
        Ok(files.swap_remove(0).1)
    }

    /// How the operator of a foreign file takes this number of uniforms.
    fn uniform_layout(&self, b: &Binding, e: &Extern, count: usize) -> Res<&'a UniformBinding> {
        let bad = |m: String| Err(Diagnostic::error("E621", m).at(&e.span).path(&b.path));
        match self.t.adapters.uniform_bindings.get(&e.operator) {
            None => bad(format!("no confirmed way to bind uniforms of {}", e.operator)),
            Some(l) if count > l.max as usize => {
                bad(format!("only {} uniform bindings of {} are described, found {count}", l.max, e.operator))
            }
            Some(l) => Ok(l),
        }
    }

    fn uniforms(&mut self, b: &Binding, n: usize, layout: &UniformBinding, uniforms: &[(String, Vec<PVal>)]) -> Res<()> {
        let pass = "lower.foreign.uniform";
        for (i, (name, parts)) in uniforms.iter().enumerate() {
            let at = |s: &str| s.replace("{n}", &i.to_string());
            self.derived(b, n, &at(&layout.name_param), json!(name), pass);
            for (a, p) in parts.iter().zip(&layout.value_params) {
                match a {
                    PVal::Set(Atom::Lit(l, o)) => self.set(b, n, &at(p), l, o.as_ref(), pass)?,
                    a => self.drive(b, n, &at(p), a, &b.origin, &[])?,
                }
            }
            self.note(format!("{}: uniform `{name}` uses {}", b.path, layout.evidence));
        }
        Ok(())
    }
}
