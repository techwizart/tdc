//! Controls of a component: sliders, switches and texts that a person moves in the host. `(component [speed (slider 0.5 0.0 2.0)] body)`.
//! The program owns which controls there are; their positions belong to the person and are never compared.
use crate::check::Checker;
use serde_json::{Value as Json, Value, json};
use std::collections::BTreeMap;
use tdc_syntax::diag::Res;
use tdc_syntax::syntax::{Name, Node, Syn};
use tdc_types::scalar::Lit;
use tdc_types::types::{Control, Expr, FAMILIES, PyAst, Ty};

/// Kinds of controls, in brackets of a component only, so a program may use the names for its own macros. Form, kind, parts.
/// A kind with parts gives a record with one number per part.
const KINDS: &[(&str, &str, &[&str])] = &[
    ("slider", "float", &[]),
    ("toggle", "toggle", &[]),
    ("button", "pulse", &[]),
    ("hold", "momentary", &[]),
    ("choice", "choice", &[]),
    ("combo", "combo", &[]),
    ("text", "text", &[]),
    ("file", "file", &[]),
    ("save-file", "savefile", &[]),
    ("folder", "folder", &[]),
    ("pick", "pick", &[]),
    ("color", "color", &["r", "g", "b"]),
    ("rgba", "rgba", &["r", "g", "b", "a"]),
    ("xy", "xy", &["x", "y"]),
    ("xyz", "xyz", &["x", "y", "z"]),
    ("xyzw", "xyzw", &["x", "y", "z", "w"]),
    ("uv", "uv", &["u", "v"]),
    ("uvw", "uvw", &["u", "v", "w"]),
    ("wh", "wh", &["w", "h"]),
];
pub const NAMES: [&str; 19] = [
    "slider",
    "toggle",
    "button",
    "hold",
    "choice",
    "combo",
    "text",
    "file",
    "save-file",
    "folder",
    "pick",
    "color",
    "rgba",
    "xy",
    "xyz",
    "xyzw",
    "uv",
    "uvw",
    "wh",
];
/// What `pick` can hold besides the operator families.
const PICKS: [&str; 4] = ["OP", "Object", "PanelCOMP", "TOPMulti"];
const FORMS: &str =
    "a slider, toggle, button, hold, choice, combo, text, file, save-file, folder, pick, color, rgba, xy, xyz, xyzw, uv, uvw or wh";

/// Names of the parts of a control, empty for a single value.
pub(crate) fn parts(kind: &str) -> &'static [&'static str] {
    KINDS.iter().find(|k| k.1 == kind).map_or(&[], |k| k.2)
}

/// Name of the parameter: the host wants one capital letter and then small letters and digits.
fn host_name(n: &str) -> Option<String> {
    let plain: String = n.chars().filter(|c| !matches!(c, '-' | '_')).collect();
    let ok = plain.starts_with(|c: char| c.is_ascii_alphabetic()) && plain.chars().all(|c| c.is_ascii_alphanumeric());
    ok.then(|| plain[..1].to_uppercase() + &plain[1..].to_lowercase())
}

/// Checks the binding vector and brings its names into scope. The caller removes them again.
/// `:page "Name"` and `:header "Text"` stand between the controls and count for what follows.
pub(crate) fn bind(c: &mut Checker, bs: &[Syn]) -> Res<Vec<Control>> {
    let mut out: Vec<Control> = vec![];
    let mut taken: Vec<String> = vec![];
    let mut page: Option<String> = None;
    let mut take = |at: &Syn, own: Vec<String>| match own.iter().find(|x| taken.contains(x)) {
        Some(x) => Err(at.error("E202", format!("two controls would share the parameter name `{x}`"))),
        None => {
            taken.extend(own);
            Ok(())
        }
    };
    for b in bs.chunks(2) {
        let [n, form] = b else { return Err(b[0].error("E103", "controls are name/form pairs")) };
        if let Some(k) = n.kw() {
            let Node::Str(text) = &form.node else { return Err(form.error("E211", format!("`:{k}` takes a text in quotes"))) };
            if text.trim().is_empty() {
                return Err(form.error("E211", format!("the text of `:{k}` is empty")));
            }
            match k {
                "page" => page = Some(text.clone()),
                "header" => {
                    let plain: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
                    let name = format!("Header{}", plain.to_lowercase());
                    take(n, vec![name.clone()])?;
                    out.push(Control {
                        binder: String::new(),
                        name,
                        label: text.clone(),
                        kind: "header",
                        args: vec![],
                        options: vec![],
                        page: page.clone(),
                        span: form.span().clone(),
                    });
                }
                _ => return Err(n.error("E211", "between controls stand only `:page \"Name\"` and `:header \"Text\"`")),
            }
            continue;
        }
        let name = n.sym().ok_or_else(|| n.error("E103", "a control needs a name"))?;
        let host = host_name(&name.text)
            .ok_or_else(|| n.error("E202", format!("`{}` cannot name a control; use letters, digits and `-`", name.text)))?;
        let (kind, args, options, ty) = form_of(c, form, &out)?;
        let own = if parts(kind).is_empty() { vec![host.clone()] } else { parts(kind).iter().map(|p| format!("{host}{p}")).collect() };
        take(n, own)?;
        let label = name.text.replace(['-', '_'], " ");
        let label = label[..1].to_uppercase() + &label[1..];
        c.scope.push((name.clone(), ty));
        out.push(Control {
            binder: name.text.clone(),
            name: host,
            label,
            kind,
            args,
            options,
            page: page.clone(),
            span: form.span().clone(),
        });
    }
    Ok(out)
}

type Form = (&'static str, Vec<Expr>, Vec<(String, Json)>, Ty);

fn form_of(c: &mut Checker, s: &Syn, before: &[Control]) -> Res<Form> {
    let bad = |m: &str| s.error("E211", m.to_string());
    let items = s.list().ok_or_else(|| bad(&format!("a control is {FORMS}")))?;
    let head = items.first().and_then(Syn::sym).map_or("", |n| n.text.as_str());
    let Some((_, kind, own)) = KINDS.iter().find(|k| k.0 == head) else { return Err(bad(&format!("a control is {FORMS}"))) };
    let a = crate::check::split_args(&items[1..])?;
    let live = |t: Ty| Ty::Driver(Box::new(t));
    let mut options = vec![];
    for (k, at, v) in &a.kw {
        let value = match (*k, &v.node) {
            ("help" | "label", Node::Str(t)) => Json::from(t.clone()),
            ("line" | "locked", Node::Bool(b)) => Json::from(*b),
            ("clamp", Node::Bool(b)) if *kind == "float" || !own.is_empty() => Json::from(*b),
            ("min" | "max", Node::Int(_) | Node::Dec(..)) if !own.is_empty() => match v.node {
                Node::Int(i) => Json::from(i as f64),
                Node::Dec(d, _) => Json::from(d),
                _ => unreachable!("matched above"),
            },
            ("enable", Node::Sym(n)) => {
                let k = before.iter().rev().find(|k| k.binder == n.text && matches!(k.kind, "toggle" | "momentary"));
                Json::from(k.ok_or_else(|| v.error("E211", "`:enable` names a toggle that stands before this control"))?.name.clone())
            }
            ("page" | "header", _) => {
                return Err(at.error("E211", format!("`:{k} \"Text\"` stands between the controls, in front of those it is for, not inside one")));
            }
            _ => return Err(at.error("E211", "options are :label \"text\" :help \"text\" :line true :locked true :enable a-toggle, and for numbers :clamp false; :min and :max where a control has several numbers")),
        };
        options.push((k.to_string(), value));
    }
    let args = &a.pos;
    let mut all = |t: &Ty| args.iter().map(|a| c.want_static(a, t, "a value of a control")).collect::<Res<Vec<_>>>();
    if !own.is_empty() {
        if args.len() != own.len() {
            return Err(bad(&format!("`{head}` takes {} numbers", own.len())));
        }
        return Ok((kind, all(&Ty::F32)?, options, Ty::Rec(own.iter().map(|p| (p.to_string(), live(Ty::F32))).collect())));
    }
    Ok(match (head, args.len()) {
        ("slider", 3) if args.iter().all(|a| matches!(a.node, Node::Int(_))) => ("int", all(&Ty::Int)?, options, live(Ty::Int)),
        ("slider", 3) => (kind, all(&Ty::F32)?, options, live(Ty::F32)),
        ("slider", _) => return Err(bad("a slider is `(slider start min max)`")),
        ("toggle", 1) => (kind, all(&Ty::Bool)?, options, live(Ty::Bool)),
        ("toggle", _) => return Err(bad("a toggle is `(toggle true)` or `(toggle false)`")),
        ("button" | "hold", 0) => (kind, vec![], options, live(Ty::Bool)),
        ("text" | "file" | "save-file" | "folder", 0 | 1) => (kind, all(&Ty::Str)?, options, live(Ty::Str)),
        ("choice" | "combo", 2) => {
            let start = c.want_static(args[0], &Ty::Str, "the first choice")?;
            let list = c.want_static(args[1], &Ty::List(Box::new(Ty::Str)), "the choices")?;
            (kind, vec![start, list], options, live(Ty::Str))
        }
        ("choice" | "combo", _) => return Err(bad("a choice is `(choice \"a\" [\"a\" \"b\"])`")),
        ("pick", 1 | 2) => {
            let what = args[0].sym().map_or("", |n| n.text.as_str());
            if !FAMILIES.contains(&what) && !PICKS.contains(&what) {
                return Err(bad("`pick` names what it accepts: OP, CHOP, TOP, SOP, POP, DAT, COMP, MAT, Object, PanelCOMP or TOPMulti"));
            }
            options.push(("of".into(), Json::from(what)));
            let start = args[1..].iter().map(|a| c.want_static(a, &Ty::Str, "the path of an operator")).collect::<Res<_>>()?;
            (
                kind,
                start,
                options,
                live(Ty::Ref(if PICKS.contains(&what) && what != "PanelCOMP" { "OP".into() } else { what.replace("Panel", "") })),
            )
        }
        _ => return Err(bad(&format!("`{head}` does not take {} values", args.len()))),
    })
}

/// What the host needs to know about one control. Errors are plain sentences.
pub(crate) fn describe(k: &Control, v: &[Lit], choices: &[String]) -> Result<Value, String> {
    let mut o = json!({"name": k.name, "label": k.label, "kind": k.kind});
    if let Some(p) = &k.page {
        o["page"] = json!(p);
    }
    for (n, x) in &k.options {
        o[n] = x.clone();
    }
    match k.kind {
        "int" | "float" => {
            let n: Vec<f64> = v.iter().filter_map(Lit::f64).collect();
            let free = o["clamp"] == json!(false);
            if n[1] >= n[2] || !free && (n[0] < n[1] || n[0] > n[2]) {
                return Err("a slider is `(slider start min max)` with min < max and the start between them".into());
            }
            (o["default"], o["min"], o["max"]) = (v[0].json(), v[1].json(), v[2].json());
        }
        "header" | "pulse" | "momentary" => {}
        "choice" | "combo" => {
            let start = v[0].json();
            let double = choices.iter().enumerate().any(|(i, x)| x.is_empty() || choices[..i].contains(x));
            if double || choices.is_empty() || k.kind == "choice" && !choices.iter().any(|x| start == json!(x)) {
                return Err("the choices must differ, and the start must be one of them".into());
            }
            (o["default"], o["choices"]) = (start, json!(choices));
        }
        _ if !parts(k.kind).is_empty() => {
            if o["min"].as_f64().zip(o["max"].as_f64()).is_some_and(|(a, b)| a >= b) {
                return Err("`:min` must be below `:max`".into());
            }
            o["default"] = v.iter().map(Lit::json).collect();
        }
        _ => o["default"] = v.first().map_or(json!(""), Lit::json),
    }
    Ok(o)
}

/// Puts what a control or another expression stands for in the place where a body names it.
pub(crate) fn insert(body: &PyAst, with: &BTreeMap<String, PyAst>) -> PyAst {
    let sub = |x: &PyAst| Box::new(insert(x, with));
    match body {
        PyAst::Param(k, p) if p.is_empty() => with[k].clone(),
        PyAst::Bin(o, a, b) => PyAst::Bin(*o, sub(a), sub(b)),
        PyAst::Neg(a) => PyAst::Neg(sub(a)),
        PyAst::Call(f, v) => PyAst::Call(f, v.iter().map(|x| insert(x, with)).collect()),
        x => x.clone(),
    }
}

/// Gives the reads of an expression other names, so that two expressions can be put together.
pub(crate) fn rename(e: &PyAst, prefix: &str) -> PyAst {
    let sub = |x: &PyAst| Box::new(rename(x, prefix));
    let to = |k: &String| format!("{prefix}{k}");
    match e {
        PyAst::Num(n) => PyAst::Num(*n),
        PyAst::Bin(o, a, b) => PyAst::Bin(*o, sub(a), sub(b)),
        PyAst::Neg(a) => PyAst::Neg(sub(a)),
        PyAst::Call(f, v) => PyAst::Call(f, v.iter().map(|x| rename(x, prefix)).collect()),
        PyAst::Property(k, p) => PyAst::Property(to(k), p.clone()),
        PyAst::Param(k, p) => PyAst::Param(to(k), p.clone()),
        PyAst::Channel(k, p) => PyAst::Channel(to(k), p.clone()),
    }
}

/// Key under which a body reads a live value of the program by its name.
pub(crate) fn key_of(n: &Name, depth: usize) -> String {
    format!("{}@{depth}", n.text)
}
