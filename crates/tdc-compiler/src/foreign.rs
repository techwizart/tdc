//! Declared code boundaries: asset contracts, restricted expressions and foreign calls.
//! Foreign code is never executed here; only its text and declarations are inspected.
use crate::check::{Checker, split_args};
use std::collections::BTreeMap;
pub use tdc_ir::contracts::render;
use tdc_schema::rules::Language;
use tdc_syntax::diag::{Diagnostic, Res};
use tdc_syntax::syntax::{Node, Syn};
use tdc_types::types::*;

/// Read-only operator properties that generated expressions may use.
pub const PROPERTIES: [&str; 5] = ["width", "height", "numChans", "numSamples", "rate"];

pub(crate) fn parse_extern(c: &mut Checker, f: &Syn) -> Res<Extern> {
    let items = f.list().expect("list");
    let a = split_args(&items[2..])?;
    if let Some(p) = a.pos.first() {
        return Err(p.error("E103", "`extern` takes keyword options only"));
    }
    let find = |k: &str| a.kw.iter().find(|x| x.0 == k).map(|x| x.2);
    let word = |k: &str| match find(k) {
        Some(v) => v.kw().map(str::to_string).ok_or_else(|| v.error("E622", format!("`:{k}` is a keyword"))),
        None => Err(f.error("E622", format!("`extern` needs `:{k}`"))),
    };
    let text = |k: &str| match find(k).map(|v| &v.node) {
        Some(Node::Str(s)) => Some(s.clone()),
        _ => None,
    };
    let kind = word("kind")?;
    let operator = word("operator")?;
    let Some(rule) = c.target.adapters.foreign.get(&kind).cloned() else {
        return Err(find("kind").expect("present").error("E622", format!("unknown foreign code kind `:{kind}`")));
    };
    if !rule.classes.contains(&operator) || !c.target.catalog.classes.contains_key(&operator) {
        return Err(find("operator").expect("present").locate(
            Diagnostic::error("E622", format!("`:{kind}` code cannot drive {operator}")).types(rule.classes.join(", "), &operator),
        ));
    }
    let asset = text("asset").ok_or_else(|| f.error("E622", "`extern` needs `:asset \"relative/path\"`"))?;
    let reason = text("reason").filter(|r| !r.trim().is_empty()).ok_or_else(|| f.error("E622", "`extern` needs a non-empty `:reason`"))?;
    let types = |c: &mut Checker, k: &str| -> Res<Vec<Ty>> {
        let v = find(k).and_then(Syn::vector).ok_or_else(|| f.error("E622", format!("`extern` needs `:{k} [Type ...]`")))?;
        v.iter()
            .map(|t| match c.ty(t)? {
                x @ Ty::Fam(_) => Ok(x),
                x => Err(t.error("E622", format!("foreign ports are native families, found {x}"))),
            })
            .collect()
    };
    let (inputs, outputs) = (types(c, "inputs")?, types(c, "outputs")?);
    let family = c.target.catalog.classes[&operator].family.clone();
    if outputs != [Ty::Fam(family.clone())] {
        return Err(find("outputs").expect("present").locate(
            Diagnostic::error("E622", format!("{operator} has one {family} output")).types(&family, format!("{} outputs", outputs.len())),
        ));
    }
    let mut uniforms = vec![];
    if let Some(u) = find("uniforms") {
        let Node::Record(r) = &u.node else { return Err(u.error("E622", "`:uniforms` is a record of names and types")) };
        for (k, _, t) in r {
            let ty = c.ty(t)?;
            let scalar = matches!(&ty, Ty::F32 | Ty::Int) || matches!(&ty, Ty::Vec(2..=4, t) if **t == Ty::F32);
            if !scalar {
                return Err(t.error("E622", format!("uniform `{k}` has unsupported type {ty}")));
            }
            uniforms.push((k.clone(), ty));
        }
    }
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
    if let Some(k) = rule.required_options.iter().find(|k| !options.contains_key(*k)) {
        return Err(f.error("E622", format!("a `:{kind}` contract needs an explicit `:{k}`")));
    }
    let python = rule.language == Language::Python;
    let entry = text("entry");
    if python && entry.is_none() {
        return Err(f.error("E622", "Python code needs `:entry` with the callback name"));
    }
    if !rule.callbacks.is_empty()
        && let Some(e) = entry.as_deref().filter(|e| !rule.callbacks.contains_key(*e))
    {
        let names: Vec<&str> = rule.callbacks.keys().map(String::as_str).collect();
        return Err(find("entry")
            .expect("present")
            .locate(Diagnostic::error("E622", format!("{operator} never calls `{e}`")).types(names.join(", "), e)));
    }
    let mut effects = vec![if python { "HostCode".to_string() } else { "GpuCode".to_string() }];
    for e in find("effects").and_then(Syn::vector).unwrap_or(&[]) {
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
    if python && !options.contains_key("state") {
        effects.push("Unknown".into());
    }
    Ok(Extern { kind, operator, asset, entry, inputs, outputs, uniforms, options, effects, reason, span: f.span().clone() })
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

pub(crate) fn check_driver(c: &mut Checker, s: &Syn, items: &[Syn]) -> Res<Expr> {
    let td = items[0].sym().is_some_and(|n| n.text == "td-expr");
    let t = c.ty(items.get(1).ok_or_else(|| s.error("E103", "a parameter expression states its result type"))?)?;
    if !matches!(t, Ty::F32 | Ty::Int | Ty::Bool | Ty::Str) {
        return Err(items[1].error("E210", format!("a parameter expression cannot return {t}")));
    }
    let a = split_args(&items[2..])?;
    let find = |k: &str| a.kw.iter().find(|x| x.0 == k).map(|x| x.2);
    let driver = Ty::Driver(Box::new(t));
    if td {
        let (mut reads, mut places) = (vec![], vec![]);
        if let Some(r) = find("reads") {
            let Node::Record(v) = &r.node else { return Err(r.error("E103", "`:reads` names its dependencies: `{:src (ref op)}`")) };
            for (k, _, x) in v {
                reads.push((k.clone(), c.infer_raw(x, None)?));
                places.push(x);
            }
        }
        let source = find("body").ok_or_else(|| s.error("E103", "`td-expr` needs `:body`"))?;
        let mut used = vec![];
        let body = expression(c, source, &mut reads, &mut used)?;
        let mut classes = BTreeMap::new();
        for ((k, e), x) in reads.iter_mut().zip(places) {
            let (mut params, mut data) = (vec![], false);
            uses(&body, k, &mut params, &mut data);
            let read = c.reader(e.clone(), x, &params, data)?;
            classes.insert(k.clone(), class_of(c, &read));
            *e = c.coerce(read, &Ty::Ref("OP".into()), x)?;
        }
        // Only a parameter or a channel can hold something other than a number.
        if matches!(driver, Ty::Driver(ref t) if matches!(**t, Ty::Str | Ty::Bool))
            && !matches!(body, PyAst::Param(..) | PyAst::Channel(..))
        {
            return Err(source.locate(Diagnostic::error("E210", "this expression is a number").types(items[1].print(), "number")));
        }
        parameters(c, source, &classes)?;
        if let Some((k, _)) = reads.iter().find(|r| !used.contains(&r.0)) {
            return Err(s.error("E610", format!("read `:{k}` is declared but not used")));
        }
        return Ok(c.expr(s, Kind::TdExpr { reads, body }, driver));
    }
    let asset = match find("source").map(|x| c.infer(x, None)).transpose()? {
        Some(Expr { kind: Kind::Str(p), ty: Ty::Resource(_), .. }) => p,
        _ => return Err(s.error("E610", "`py-expr` takes its code from `:source (asset \"path\")`")),
    };
    let reason = match find("reason").map(|v| &v.node) {
        Some(Node::Str(r)) if !r.trim().is_empty() => r.clone(),
        _ => return Err(s.error("E610", "`py-expr` needs a non-empty `:reason`")),
    };
    let reads = match find("reads") {
        Some(v) => {
            v.vector().ok_or_else(|| v.error("E103", "`:reads` is a vector"))?.iter().map(|x| c.infer(x, None)).collect::<Res<_>>()?
        }
        None => vec![],
    };
    Ok(c.expr(s, Kind::PyExpr { asset, reads, reason }, driver))
}

/// What a body reads from the operator `key`: names of parameters, and whether it reads channels or properties.
fn uses<'b>(body: &'b PyAst, key: &str, params: &mut Vec<&'b str>, data: &mut bool) {
    match body {
        PyAst::Num(_) => {}
        PyAst::Bin(_, a, b) => {
            uses(a, key, params, data);
            uses(b, key, params, data);
        }
        PyAst::Neg(a) => uses(a, key, params, data),
        PyAst::Call(_, v) => v.iter().for_each(|x| uses(x, key, params, data)),
        PyAst::Param(k, p) if k == key => params.push(p),
        PyAst::Property(k, _) | PyAst::Channel(k, _) if k == key => *data = true,
        PyAst::Param(..) | PyAst::Property(..) | PyAst::Channel(..) => {}
    }
}

/// Class of the operator that a reference names, or nothing where only the family is known.
fn class_of(c: &Checker, e: &Expr) -> String {
    let component = |k: &str| c.target.catalog.classes.get(k).is_some_and(|k| k.family == "COMP");
    if let Kind::Builtin("ref", v, _) = &e.kind
        && let Ty::Op(k) = v[0].ty.clone().plain()
    {
        return k;
    }
    match &e.ty {
        Ty::Ref(k) if component(k) => k.clone(),
        _ => String::new(),
    }
}

/// Checks parameter reads against the class of the operator they name.
fn parameters(c: &mut Checker, s: &Syn, classes: &BTreeMap<String, String>) -> Res<()> {
    let Some(items) = s.list() else { return Ok(()) };
    if let [h, src, name] = items
        && h.sym().is_some_and(|h| h.text == "param")
        && let (Some(k), Node::Kw(p) | Node::Str(p)) = (src.kw(), &name.node)
    {
        return c.parameter_of(name, classes.get(k).map_or("", String::as_str), p);
    }
    items.iter().try_for_each(|x| parameters(c, x, classes))
}

/// Reads a value that is itself an expression. Elaboration puts that expression in its place.
fn live(c: &mut Checker, s: &Syn, key: String, reads: &mut Vec<(String, Expr)>, used: &mut Vec<String>) -> Res<PyAst> {
    let e = c.infer(s, None)?;
    if !matches!(&e.ty, Ty::Driver(t) if matches!(**t, Ty::F32 | Ty::Int | Ty::Bool)) {
        return Err(s.error("E610", format!("`{}` is not a number that an expression can use", s.print())));
    }
    if !reads.iter().any(|r| r.0 == key) {
        reads.push((key.clone(), e));
    }
    used.push(key.clone());
    Ok(PyAst::Param(key, String::new()))
}

/// Accepts only the restricted grammar. Anything else is refused with E610.
fn expression(c: &mut Checker, s: &Syn, reads: &mut Vec<(String, Expr)>, used: &mut Vec<String>) -> Res<PyAst> {
    let deny = |m: &str| s.error("E610", format!("{m} in a generated expression: `{}`", s.print()));
    let items = match &s.node {
        Node::Int(i) if (*i as f64) as i128 == *i as i128 => return Ok(PyAst::Num(*i as f64)),
        Node::Dec(d, _) => return Ok(PyAst::Num(*d)),
        // A live value of the program, such as a control. `get` takes a part of it.
        Node::Sym(n) if c.local(n).is_some_and(|l| matches!(l.1.plain(), Ty::Driver(_))) => {
            let key = crate::controls::key_of(n, c.local(n).expect("checked").0);
            return live(c, s, key, reads, used);
        }
        Node::List(v) if matches!(&v[..], [h, _, _] if h.sym().is_some_and(|h| h.text == "get")) => {
            return live(c, s, s.print(), reads, used);
        }
        Node::List(v) if !v.is_empty() => v,
        _ => return Err(deny("unsupported value")),
    };
    let head = items[0].sym().ok_or_else(|| deny("unsupported call"))?;
    let args = &items[1..];
    if matches!(head.text.as_str(), "property" | "param" | "channel") {
        let [src, name] = args else { return Err(deny("malformed read")) };
        let Some(src) = src.kw() else { return Err(deny("malformed read")) };
        if !reads.iter().any(|r| r.0 == src) {
            return Err(deny("undeclared dependency"));
        }
        used.push(src.into());
        let name = match &name.node {
            Node::Kw(k) | Node::Str(k) => k.clone(),
            Node::Int(i) if *i >= 0 => i.to_string(),
            _ => return Err(deny("malformed read")),
        };
        return Ok(match head.text.as_str() {
            "property" if PROPERTIES.contains(&name.as_str()) => PyAst::Property(src.into(), name),
            "property" => return Err(deny("property outside the allowed list")),
            "param" if name.chars().all(|c| c.is_ascii_alphanumeric()) => PyAst::Param(src.into(), name),
            "param" => return Err(deny("malformed parameter name")),
            _ => PyAst::Channel(src.into(), name),
        });
    }
    // The place of the chosen item of a menu, from 0.
    if head.text == "menu-index" {
        if let [x] = args
            && let Node::Sym(n) = &x.node
            && let Some((i, t)) = c.local(n).map(|l| (l.0, l.1.clone()))
            && matches!(t.plain(), Ty::Driver(t) if *t == Ty::Str)
        {
            let key = crate::controls::key_of(n, i);
            if !reads.iter().any(|r| r.0 == key) {
                let e = c.infer(x, None)?;
                reads.push((key.clone(), e));
            }
            used.push(key.clone());
            return Ok(PyAst::Call("menu-index", vec![PyAst::Param(key, String::new())]));
        }
        return Err(deny("`menu-index` takes the name of a `choice` or `combo`"));
    }
    let mut v = args.iter().map(|x| expression(c, x, reads, used)).collect::<Res<Vec<_>>>()?;
    let op = head.text.as_str();
    match (op, v.len()) {
        ("-", 1) => Ok(PyAst::Neg(Box::new(v.remove(0)))),
        ("+" | "-" | "*" | "/", n) if n >= 2 => {
            let mut it = v.into_iter();
            let first = it.next().expect("two operands");
            Ok(it.fold(first, |a, b| PyAst::Bin(op.chars().next().expect("operator"), Box::new(a), Box::new(b))))
        }
        ("abs", 1) => Ok(PyAst::Call("abs", v)),
        ("min", n) if n >= 2 => Ok(PyAst::Call("min", v)),
        ("max", n) if n >= 2 => Ok(PyAst::Call("max", v)),
        _ => Err(deny("function outside the allowed list")),
    }
}
