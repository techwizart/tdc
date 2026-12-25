//! Declared code boundaries: asset contracts, restricted expressions and foreign calls.
//! Foreign code is never executed here; only its text and declarations are inspected.
use crate::check::{Args, Checker, split_args};
use crate::elab::{Elab, V};
use std::collections::BTreeMap;
pub use tdc_ir::contracts::render;
use tdc_ir::ir::Rhs;
use tdc_schema::rules::Language;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Node, Syn};
use tdc_types::types::*;

mod expression;
pub(crate) use expression::check_driver;

/// Read-only operator properties that generated expressions may use.
pub const PROPERTIES: [&str; 5] = ["width", "height", "numChans", "numSamples", "rate"];

pub(crate) fn parse_extern(c: &mut Checker, f: &Syn) -> Res<Extern> {
    let items = f.list().expect("list");
    let a = split_args(&items[2..])?;
    if let Some(p) = a.pos.first() {
        return Err(p.error("E103", "`extern` takes keyword options only"));
    }
    let (kind, operator) = (required_word(f, &a, "kind")?, required_word(f, &a, "operator")?);
    let present = |k: &str| a.option(k).expect("present");
    let target = c.target;
    let Some(rule) = target.adapters.foreign.get(&kind) else {
        return Err(present("kind").error("E622", format!("unknown foreign code kind `:{kind}`")));
    };
    let Some(class) = target.catalog.classes.get(&operator).filter(|_| rule.classes.contains(&operator)) else {
        return Err(present("operator").locate(
            Diagnostic::error("E622", format!("`:{kind}` code cannot drive {operator}")).types(rule.classes.join(", "), &operator),
        ));
    };
    let asset = a.text("asset").ok_or_else(|| f.error("E622", "`extern` needs `:asset \"relative/path\"`"))?;
    let reason =
        a.text("reason").filter(|r| !r.trim().is_empty()).ok_or_else(|| f.error("E622", "`extern` needs a non-empty `:reason`"))?;
    let (inputs, outputs) = (ports(c, f, &a, "inputs")?, ports(c, f, &a, "outputs")?);
    let family = &class.family;
    if outputs != [Ty::Fam(family.clone())] {
        return Err(present("outputs").locate(
            Diagnostic::error("E622", format!("{operator} has one {family} output")).types(family, format!("{} outputs", outputs.len())),
        ));
    }
    let uniforms = a.option("uniforms").map_or(Ok(vec![]), |u| uniform_types(c, u))?;
    let options = free_options(&a)?;
    if let Some(k) = rule.required_options.iter().find(|k| !options.contains_key(*k)) {
        return Err(f.error("E622", format!("a `:{kind}` contract needs an explicit `:{k}`")));
    }
    let python = rule.language == Language::Python;
    let entry = a.text("entry");
    if python && entry.is_none() {
        return Err(f.error("E622", "Python code needs `:entry` with the callback name"));
    }
    if !rule.callbacks.is_empty()
        && let Some(e) = entry.as_deref().filter(|e| !rule.callbacks.contains_key(*e))
    {
        let names: Vec<&str> = rule.callbacks.keys().map(String::as_str).collect();
        return Err(present("entry").locate(Diagnostic::error("E622", format!("{operator} never calls `{e}`")).types(names.join(", "), e)));
    }
    let mut effects = declared_effects(if python { "HostCode" } else { "GpuCode" }, a.option("effects"))?;
    if python && !options.contains_key("state") {
        effects.push("Unknown".into());
    }
    Ok(Extern { kind, operator, asset, entry, inputs, outputs, uniforms, options, effects, reason, span: f.span().clone() })
}

fn required_word(f: &Syn, a: &Args, k: &str) -> Res<String> {
    let v = a.option(k).ok_or_else(|| f.error("E622", format!("`extern` needs `:{k}`")))?;
    v.kw().map(str::to_string).ok_or_else(|| v.error("E622", format!("`:{k}` is a keyword")))
}

fn ports(c: &mut Checker, f: &Syn, a: &Args, k: &str) -> Res<Vec<Ty>> {
    let v = a.option(k).and_then(Syn::vector).ok_or_else(|| f.error("E622", format!("`extern` needs `:{k} [Type ...]`")))?;
    v.iter()
        .map(|t| match c.ty(t)? {
            x @ Ty::Fam(_) => Ok(x),
            x => Err(t.error("E622", format!("foreign ports are native families, found {x}"))),
        })
        .collect()
}

fn uniform_types(c: &mut Checker, u: &Syn) -> Res<Vec<(String, Ty)>> {
    let Node::Record(r) = &u.node else { return Err(u.error("E622", "`:uniforms` is a record of names and types")) };
    let mut out = vec![];
    for (k, _, t) in r {
        let ty = c.ty(t)?;
        let scalar = matches!(&ty, Ty::F32 | Ty::Int) || matches!(&ty, Ty::Vec(2..=4, t) if **t == Ty::F32);
        if !scalar {
            return Err(t.error("E622", format!("uniform `{k}` has unsupported type {ty}")));
        }
        out.push((k.clone(), ty));
    }
    Ok(out)
}

/// Options that are only passed on, as they are written.
fn free_options(a: &Args) -> Res<BTreeMap<String, String>> {
    let known = ["kind", "operator", "asset", "entry", "inputs", "outputs", "uniforms", "effects", "reason"];
    let free = ["state", "alpha", "color-space", "resolution", "workgroup", "dispatch", "geometry"];
    let mut options = BTreeMap::new();
    for (k, ks, v) in &a.kw {
        if free.contains(k) {
            options.insert(k.to_string(), v.print());
        } else if !known.contains(k) {
            return Err(ks.error("E622", format!("unknown `extern` option `:{k}`")));
        }
    }
    Ok(options)
}

/// The effect that the language always has, then the declared ones.
fn declared_effects(own: &str, declared: Option<&Syn>) -> Res<Vec<String>> {
    let mut effects = vec![own.to_string()];
    for e in declared.and_then(Syn::vector).unwrap_or(&[]) {
        let name = match e.kw() {
            Some("host-code") => "HostCode",
            Some("gpu-code") => "GpuCode",
            Some("read-input") => "ReadInput",
            Some("read-time") => "ReadTime",
            Some("read-state") => "ReadState",
            Some("write-next") => "WriteNext",
            Some("device-read") => "DeviceRead",
            Some("external-write") => "ExternalWrite",
            Some("nondeterministic") => "Nondeterministic",
            Some("unknown") => "Unknown",
            _ => return Err(e.error("E622", format!("unknown effect `{}`", e.print()))),
        };
        if !effects.iter().any(|x| x == name) {
            effects.push(name.into());
        }
    }
    Ok(effects)
}

pub(crate) fn check_call(c: &mut Checker, s: &Syn, id: &Gid, args: &[Syn]) -> Res<Expr> {
    let e = c.unit.externs.get(id).cloned().ok_or_else(|| s.error("E622", format!("`{id}` is not available here")))?;
    let a = split_args(args)?;
    if a.pos.len() != e.inputs.len() {
        return Err(s.locate(
            Diagnostic::error("E211", format!("`{id}` takes {} inputs, found {}", e.inputs.len(), a.pos.len()))
                .types(e.inputs.len(), a.pos.len()),
        ));
    }
    let inputs = a.pos.iter().zip(&e.inputs).map(|(x, t)| c.want(x, t)).collect::<Res<Vec<_>>>()?;
    let mut key = None;
    let mut uniforms = vec![];
    for (k, ks, v) in &a.kw {
        if *k == "id" {
            key = Some(Box::new(c.want_static(v, &Ty::Str, "an operator id")?));
        } else if let Some((n, t)) = e.uniforms.iter().find(|u| u.0 == *k) {
            uniforms.push((n.clone(), uniform(c, v, t)?));
        } else {
            return Err(ks.error("E211", format!("`{id}` has no uniform `:{k}`")));
        }
    }
    if let Some((n, _)) = e.uniforms.iter().find(|u| !uniforms.iter().any(|x| x.0 == u.0)) {
        return Err(s.error("E621", format!("uniform `{n}` is declared but not bound")));
    }
    let t = e.outputs[0].clone();
    Ok(c.expr(s, Kind::Foreign(id.clone(), inputs, key, uniforms), t))
}

/// A uniform is a parameter of the host, so it takes what a parameter takes: a number, a signal, a control or a `td-expr`.
fn uniform(c: &mut Checker, v: &Syn, t: &Ty) -> Res<Expr> {
    if let (Ty::Vec(n, x), Node::Vector(items)) = (t, &v.node)
        && items.len() == *n as usize
    {
        let items = items.iter().map(|i| uniform(c, i, x)).collect::<Res<Vec<_>>>()?;
        return Ok(c.expr(v, Kind::List(items), t.clone()));
    }
    let e = c.infer(v, Some(t))?;
    let number = |t: &Ty| matches!(t, Ty::F32 | Ty::Int | Ty::Bool);
    if matches!(t, Ty::F32 | Ty::Int) && matches!(&e.ty, Ty::Driver(x) if number(x)) {
        return Ok(e);
    }
    let t = if matches!(t, Ty::F32) { Ty::sig(Ty::F32) } else { t.clone() };
    c.coerce(e, &t, v)
}

impl Elab<'_> {
    pub(crate) fn foreign(
        &mut self,
        id: &Gid,
        inputs: &[Expr],
        key: Option<&Expr>,
        uniforms: &[(String, Expr)],
        e: &Expr,
        env: &mut Vec<V>,
    ) -> Res<V> {
        let x = self.unit.externs[id].clone();
        let mut ports = vec![];
        for (i, p) in inputs.iter().enumerate() {
            let v = self.arg(i, p, env)?;
            ports.push(self.port(&v, p)?);
        }
        let mut us = vec![];
        for (n, u) in uniforms {
            let v = self.at(n.clone(), |s| s.eval(u, env))?.plain();
            let parts = if let V::List(items) = &v { &items[..] } else { std::slice::from_ref(&v) };
            us.push((n.clone(), parts.iter().map(|x| self.pval(x, u)).collect::<Res<Vec<_>>>()?));
        }
        let key = self.text_at("id", key, env)?;
        self.unique_effect("foreign code", &e.origin)?;
        let label = self.named(key.as_deref(), &id.name.text);
        let effects = x.effects.clone();
        self.externs.insert(id.to_string(), x);
        let rhs = Rhs::Foreign { contract: id.to_string(), inputs: ports, uniforms: us };
        Ok(V::Dyn(self.emit(rhs, e.ty.clone(), effects, label, &e.origin)?))
    }
}
